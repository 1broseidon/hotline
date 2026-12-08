//! Which of the owner's connected providers can hear and speak, and with what
//! by default. There is never a new key: a provider counts only if the owner
//! has already connected it. The desk's own models (`local.rs`) hear beside
//! them once the owner has downloaded one, and a connected Ollama server
//! (`ollama.rs`) speaks once the owner has pulled a speech model into it and
//! chosen one of its voices. The desk's own voice (`local/voice.rs`) speaks
//! once the owner has downloaded it and chosen it; like Ollama's, it is
//! never what Automatic picks.

use super::catalog::{self, Found};
use super::google::{self, Google};
use super::local::{self, Installed, Local, LocalVoice};
use super::ollama;
use super::xai::{self, Xai};
use super::{AudioFormat, Endpoint, OpenAiShape, Speech, SpeechOutput, SpeechSet, TurnClock};
use crate::realtime::{GeminiLive, GptLive, Realtime, RealtimeSocket, live};
use hotline_contract::{CapabilityLiveModel, CapabilityModel, CapabilityPick, CapabilityProvider};
use hotline_room::provider_auth::ProviderAuth;
use hotline_room::voice::ledger;
use hotline_room::voice::settings::{Choice, FrontChoice, FrontProvider, VoiceSettings};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the vault keeps that voice reads, read by the core and handed in:
/// the room's data root, where the desk's own models are installed and what
/// each provider offers is cached, and each connected provider's auth, one
/// each, in the order the owner connected them. OpenRouter's sign-in is a
/// key by then, which the core reads out of it.
pub struct Connected {
    pub root: PathBuf,
    pub providers: Vec<(String, ProviderAuth)>,
    pub sign_ins: SignIns,
}

/// The two logins voice speaks through whose tokens the core refreshes: the
/// refresh belongs to each provider's sign-in, which model discovery and the
/// teammates' clients use too.
#[derive(Clone, Copy)]
pub struct SignIns {
    /// A Grok login's bearer.
    pub xai: xai::Bearer,
    /// The ChatGPT login GPT-Live calls are placed as.
    pub chatgpt: live::SignIn,
}

/// A voice and the model that speaks it.
#[derive(Clone)]
struct Speaking {
    model: String,
    voice: String,
    format: AudioFormat,
    /// Some voices take only so many characters a request.
    max_chars: usize,
}

struct Row {
    provider_id: &'static str,
    name: &'static str,
    /// The root the OpenAI-shaped `/audio` routes hang from; for Google, the API host.
    base_url: &'static str,
    /// The default model to listen with.
    listen: &'static str,
    /// The default model, voice and format to speak with, if the provider speaks
    /// in a shape we can ask for.
    speak: Option<(&'static str, &'static str, AudioFormat, usize)>,
    /// The voices the owner can pick to speak with, the default first.
    voices: &'static [&'static str],
}

/// OpenAI's provider id, whose key also runs GPT Realtime as a call's front.
const OPENAI: &str = "openai";

/// The one table of what each provider hears and says by default, chosen for
/// a short first sound. xAI has its own `/v1/stt` and `/v1/tts` adapter.
/// Mistral's voice answers with base64 in JSON, so Mistral only listens.
const ROWS: &[Row] = &[
    Row {
        provider_id: OPENAI,
        name: "OpenAI",
        base_url: "https://api.openai.com/v1",
        listen: "gpt-4o-mini-transcribe",
        speak: Some(("gpt-4o-mini-tts", "marin", AudioFormat::Wav, 4096)),
        voices: &["marin", "cedar", "alloy", "ash", "coral", "sage", "verse"],
    },
    Row {
        provider_id: google::PROVIDER_ID,
        name: "Google",
        base_url: google::BASE_URL,
        listen: "gemini-3.5-flash-lite",
        speak: Some(("gemini-3.8-flash-tts", "Sulafat", AudioFormat::Wav, 4096)),
        voices: &["Sulafat", "Kore", "Puck", "Charon", "Aoede"],
    },
    Row {
        provider_id: "openrouter",
        name: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        listen: "openai/whisper-large-v3-turbo",
        speak: Some(("x-ai/grok-voice-tts-1.0", "eve", AudioFormat::Mp3, 4096)),
        voices: &["eve", "ara", "rex", "sal", "leo"],
    },
    Row {
        provider_id: "groq",
        name: "Groq",
        base_url: "https://api.groq.com/openai/v1",
        listen: "whisper-large-v3-turbo",
        // Orpheus takes 200 characters a request.
        speak: Some((
            "canopylabs/orpheus-v1-english",
            "hannah",
            AudioFormat::Wav,
            200,
        )),
        voices: &["hannah", "autumn", "diana", "troy", "austin", "daniel"],
    },
    Row {
        provider_id: "mistral",
        name: "Mistral",
        base_url: "https://api.mistral.ai/v1",
        listen: "voxtral-mini-latest",
        speak: None,
        voices: &[],
    },
    Row {
        provider_id: xai::PROVIDER_ID,
        name: "xAI",
        base_url: xai::BASE_URL,
        listen: xai::LISTEN_MODEL,
        speak: Some((xai::SPEAK_MODEL, "eve", AudioFormat::Wav, 15_000)),
        voices: &["eve", "ara", "rex", "sal", "leo"],
    },
    Row {
        provider_id: xai::SUBSCRIPTION_PROVIDER_ID,
        name: "Grok subscription",
        base_url: xai::BASE_URL,
        listen: xai::LISTEN_MODEL,
        speak: Some((xai::SPEAK_MODEL, "eve", AudioFormat::Wav, 15_000)),
        voices: &["eve", "ara", "rex", "sal", "leo"],
    },
];

/// Whether a connection to this provider can do voice: hear or speak on a
/// call, or front one (the ChatGPT sign-in runs GPT-Live).
pub fn speaks(provider_id: &str) -> bool {
    provider_id == crate::realtime::live::PROVIDER_ID
        || provider_id == ollama::PROVIDER_ID
        || row(provider_id).is_some()
}

fn row(provider_id: &str) -> Option<&'static Row> {
    ROWS.iter().find(|row| row.provider_id == provider_id)
}

/// What a sentence for the person calls a voice provider. A custom
/// connection's id is a random one nobody would recognise, so it and any
/// other provider without a known name is "Your voice provider".
pub fn name(provider_id: &str) -> &'static str {
    match row(provider_id) {
        Some(row) => row.name,
        None if provider_id == ollama::PROVIDER_ID => ollama::NAME,
        None => "Your voice provider",
    }
}

/// A provider the owner has connected, with what it takes to call it.
#[derive(Clone)]
struct Connection {
    provider_id: String,
    name: String,
    base_url: String,
    key: Option<String>,
    login: Option<xai::Login>,
    /// A custom connection's model ids, which are all we know of what it serves.
    models: Vec<String>,
    /// The room's data root, where what the provider offers is cached.
    root: Option<PathBuf>,
}

impl Connection {
    fn custom(&self) -> bool {
        hotline_room::provider_auth::is_custom(&self.provider_id)
    }

    /// An Ollama server on this machine's loopback: the sound it is sent
    /// never leaves the desk's machine.
    fn on_device(&self) -> bool {
        self.provider_id == ollama::PROVIDER_ID
            && url::Url::parse(&self.base_url).is_ok_and(|url| match url.host() {
                Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
                Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                None => false,
            })
    }

    /// The custom connection's first model whose id says it does this job.
    fn model_named(&self, words: &[&str]) -> Option<String> {
        self.models
            .iter()
            .find(|model| {
                let model = model.to_ascii_lowercase();
                words.iter().any(|word| model.contains(word))
            })
            .cloned()
    }

    fn endpoint(&self) -> Endpoint {
        Endpoint {
            provider_id: self.provider_id.clone(),
            base_url: self.base_url.clone(),
            key: self.key.clone(),
        }
    }
}

/// The model this connection listens with: the owner's if they named one, else
/// the provider's default. A custom connection with neither has no ears.
fn listening(connection: &Connection, pick: Option<&Choice>) -> Option<String> {
    let named = pick.and_then(|pick| pick.model_id.clone());
    match row(&connection.provider_id) {
        Some(row) => Some(named.unwrap_or_else(|| row.listen.to_string())),
        None if connection.custom() => {
            named.or_else(|| connection.model_named(&["whisper", "transcribe"]))
        }
        None => None,
    }
}

/// The voice this connection speaks with, the owner's changes laid over its
/// default. A custom connection with neither has no voice.
fn speaking(connection: &Connection, pick: Option<&Choice>) -> Option<Speaking> {
    if connection.provider_id == ollama::PROVIDER_ID {
        return ollama_speaking(connection, pick?);
    }
    let named_model = pick.and_then(|pick| pick.model_id.clone());
    // The native TTS route chooses a voice, not a model. Never report a
    // different model as selected when the provider cannot honor that pick.
    if matches!(
        connection.provider_id.as_str(),
        xai::PROVIDER_ID | xai::SUBSCRIPTION_PROVIDER_ID
    ) && named_model
        .as_deref()
        .is_some_and(|model| model != xai::SPEAK_MODEL)
    {
        return None;
    }
    let named_voice = pick.and_then(|pick| pick.voice.clone());
    let default = match row(&connection.provider_id) {
        Some(row) => {
            let (model, voice, format, max_chars) = row.speak?;
            Some(Speaking {
                model: model.to_string(),
                voice: voice.to_string(),
                format,
                max_chars,
            })
        }
        None if connection.custom() => {
            // A server we know nothing of gets the most widely served format
            // and the voice every OpenAI-shaped server has.
            let model = named_model
                .clone()
                .or_else(|| connection.model_named(&["tts", "speech"]))?;
            Some(Speaking {
                model,
                voice: "alloy".to_string(),
                format: AudioFormat::Mp3,
                max_chars: 4096,
            })
        }
        None => None,
    }?;
    // A model the owner picked that is not the default may not know the
    // default's voice, so it speaks in its own first voice unless told.
    let voice = named_voice.or_else(|| {
        let model = named_model
            .as_deref()
            .filter(|model| *model != default.model)?;
        catalog::default_voice(connection.root.as_deref(), &connection.provider_id, model)
    });
    let model = named_model.unwrap_or(default.model);
    Some(Speaking {
        format: format_for(&connection.provider_id, &model, default.format),
        model,
        voice: voice.unwrap_or(default.voice),
        ..default
    })
}

/// The Ollama voice the owner chose. Ollama speaks only when chosen, never as
/// automatic or as an unnamed fallback: whether it can is a fact of the
/// moment that starting a call does not ask, and pulling a model is not
/// choosing to be spoken to by it. A choice of the provider alone speaks with
/// the first speech model it listed when last asked. Its PCM is asked for
/// because its WAV is streamed with no lengths in the header.
fn ollama_speaking(connection: &Connection, pick: &Choice) -> Option<Speaking> {
    let root = connection.root.as_deref();
    let model = pick
        .model_id
        .clone()
        .or_else(|| catalog::first_speaker(root, ollama::PROVIDER_ID))?;
    let voice = pick
        .voice
        .clone()
        .or_else(|| catalog::default_voice(root, ollama::PROVIDER_ID, &model))
        .unwrap_or_else(|| ollama::DEFAULT_VOICE.to_string());
    Some(Speaking {
        model,
        voice,
        format: AudioFormat::Pcm,
        max_chars: 4096,
    })
}

/// The format a model will actually answer in. Gemini's voices through
/// OpenRouter refuse everything but raw PCM; the rest take the provider's.
fn format_for(provider_id: &str, model: &str, default: AudioFormat) -> AudioFormat {
    if provider_id == "openrouter" && model.starts_with("google/") {
        AudioFormat::Pcm
    } else {
        default
    }
}

/// What the owner can pick for hearing and for speaking, and what each
/// resolves to when they pick nothing.
pub struct Options {
    pub stt: Vec<CapabilityProvider>,
    pub tts: Vec<CapabilityProvider>,
    pub automatic_stt: Option<CapabilityPick>,
    pub automatic_tts: Option<CapabilityPick>,
}

/// Every connected provider's models for each speech job, from the same
/// connections `resolve` reads. A built-in provider is asked what it offers
/// (or answers from a day-old copy); if it cannot be asked and nothing is
/// cached, it offers its default. A custom connection offers the models its
/// own ids say do the job, because those ids are all we know.
pub async fn options(connected: &Connected) -> Options {
    let connections = connections(connected);
    let endpoints: Vec<_> = connections
        .iter()
        .filter(|connection| {
            connection.login.is_none()
                && (row(&connection.provider_id).is_some()
                    || connection.provider_id == ollama::PROVIDER_ID)
        })
        .map(Connection::endpoint)
        .collect();
    let found: HashMap<String, Found> = catalog::discover_all(Some(&connected.root), &endpoints)
        .await
        .into_iter()
        .collect();
    options_from(&local::installed(&connected.root), &connections, &found)
}

/// The default first, so the picker leads with what automatic would use.
fn default_first<T>(mut models: Vec<T>, default: &str, id: impl Fn(&T) -> &str) -> Vec<T> {
    if let Some(at) = models.iter().position(|model| id(model) == default) {
        let model = models.remove(at);
        models.insert(0, model);
    }
    models
}

/// The desk's models that hear, and its voice if that is installed too.
fn hears_and_speaks(local: &[Installed]) -> (Vec<Installed>, Option<Installed>) {
    let (speaks, hears): (Vec<Installed>, Vec<Installed>) = local
        .iter()
        .cloned()
        .partition(|model| model.engine.speaks());
    (hears, speaks.into_iter().next())
}

fn options_from(
    local: &[Installed],
    connections: &[Connection],
    found: &HashMap<String, Found>,
) -> Options {
    let (local, voice) = hears_and_speaks(local);
    let provider =
        |connection: &Connection, models: Vec<CapabilityModel>, cost: String| CapabilityProvider {
            provider_id: connection.provider_id.clone(),
            provider_name: connection.name.clone(),
            models,
            on_device: connection.on_device(),
            cost: Some(cost),
        };
    let plain = |id: String| CapabilityModel {
        id,
        label: None,
        voices: None,
        efforts: None,
    };
    let discovered = |found: &Found| -> Vec<CapabilityModel> {
        found
            .speak
            .iter()
            .map(|model| CapabilityModel {
                id: model.id.clone(),
                label: model.label.clone(),
                voices: Some(model.voices.clone()),
                efforts: None,
            })
            .collect()
    };
    let mut stt = Vec::new();
    let mut tts = Vec::new();
    if let Some(voice) = &voice {
        tts.push(CapabilityProvider {
            provider_id: local::PROVIDER_ID.into(),
            provider_name: local::PROVIDER_NAME.into(),
            on_device: true,
            cost: Some(ledger::tts_cost(local::PROVIDER_ID)),
            models: vec![CapabilityModel {
                id: voice.id.clone(),
                label: Some(voice.name.clone()),
                voices: Some(
                    local::VOICES
                        .iter()
                        .map(|one| one.name.to_string())
                        .collect(),
                ),
                efforts: None,
            }],
        });
    }
    if !local.is_empty() {
        stt.push(CapabilityProvider {
            provider_id: local::PROVIDER_ID.into(),
            provider_name: local::PROVIDER_NAME.into(),
            on_device: true,
            cost: Some(ledger::stt_cost(local::PROVIDER_ID)),
            models: local
                .iter()
                .map(|model| CapabilityModel {
                    id: model.id.clone(),
                    label: Some(model.name.clone()),
                    voices: None,
                    efforts: None,
                })
                .collect(),
        });
    }
    for connection in connections {
        let offered = found.get(&connection.provider_id);
        let hears: Vec<CapabilityModel> = match row(&connection.provider_id) {
            Some(row) => {
                let models: Vec<CapabilityModel> = match offered {
                    Some(found) if !found.listen.is_empty() => found
                        .listen
                        .iter()
                        .map(|model| CapabilityModel {
                            id: model.id.clone(),
                            label: model.label.clone(),
                            voices: None,
                            efforts: None,
                        })
                        .collect(),
                    _ => vec![plain(row.listen.to_string())],
                };
                default_first(models, row.listen, |model| &model.id)
            }
            None => connection
                .models
                .iter()
                .filter(|id| {
                    let id = id.to_ascii_lowercase();
                    ["whisper", "transcribe"]
                        .iter()
                        .any(|word| id.contains(word))
                })
                .cloned()
                .map(plain)
                .collect(),
        };
        if !hears.is_empty() {
            stt.push(provider(
                connection,
                hears,
                ledger::stt_cost(&connection.provider_id),
            ));
        }
        let speaks: Vec<CapabilityModel> = match row(&connection.provider_id) {
            Some(Row {
                speak: Some((default, _, _, _)),
                voices,
                ..
            }) => {
                let models: Vec<CapabilityModel> = match offered {
                    Some(found) if !found.speak.is_empty() => discovered(found),
                    _ => vec![CapabilityModel {
                        id: default.to_string(),
                        label: None,
                        voices: Some(voices.iter().map(ToString::to_string).collect()),
                        efforts: None,
                    }],
                };
                default_first(models, default, |model| &model.id)
            }
            Some(_) => Vec::new(),
            // Only what the server said just now: no default stands in.
            None if connection.provider_id == ollama::PROVIDER_ID => {
                offered.map(discovered).unwrap_or_default()
            }
            None => connection
                .models
                .iter()
                .filter(|id| {
                    let id = id.to_ascii_lowercase();
                    ["tts", "speech"].iter().any(|word| id.contains(word))
                })
                .cloned()
                .map(plain)
                .collect(),
        };
        if !speaks.is_empty() {
            tts.push(provider(
                connection,
                speaks,
                ledger::tts_cost(&connection.provider_id),
            ));
        }
    }
    let automatic_local = local.first().map(|model| CapabilityPick {
        provider_id: local::PROVIDER_ID.into(),
        provider_name: local::PROVIDER_NAME.into(),
        model_id: Some(model.id.clone()),
        voice: None,
        effort: None,
    });
    Options {
        stt,
        tts,
        automatic_stt: automatic_local.or_else(|| {
            connections.iter().find_map(|connection| {
                if connection.login.is_some() {
                    return None;
                }
                let model = listening(connection, None)?;
                Some(CapabilityPick {
                    provider_id: connection.provider_id.clone(),
                    provider_name: connection.name.clone(),
                    model_id: Some(model),
                    voice: None,
                    effort: None,
                })
            })
        }),
        automatic_tts: connections.iter().find_map(|connection| {
            if connection.login.is_some() {
                return None;
            }
            let voice = speaking(connection, None)?;
            Some(CapabilityPick {
                provider_id: connection.provider_id.clone(),
                provider_name: connection.name.clone(),
                model_id: Some(voice.model),
                voice: Some(voice.voice),
                effort: None,
            })
        }),
    }
}

/// The connected providers that can do voice, in the order the owner connected them.
fn connections(connected: &Connected) -> Vec<Connection> {
    connected
        .providers
        .iter()
        .filter_map(|(provider_id, auth)| {
            connection(provider_id, auth, &connected.root, connected.sign_ins.xai)
        })
        .collect()
}

fn connection(
    provider_id: &str,
    auth: &ProviderAuth,
    root: &Path,
    bearer: xai::Bearer,
) -> Option<Connection> {
    // This row is derived only from the real xAI stored login, never a key
    // someone saved under the subscription's display/configuration id.
    if provider_id == xai::SUBSCRIPTION_PROVIDER_ID {
        return None;
    }
    if provider_id == xai::PROVIDER_ID
        && let ProviderAuth::StoredLogin { tokens } = auth
    {
        let row = row(xai::SUBSCRIPTION_PROVIDER_ID)?;
        return Some(Connection {
            provider_id: row.provider_id.into(),
            name: row.name.into(),
            base_url: row.base_url.into(),
            key: None,
            login: Some(xai::Login {
                tokens: tokens.clone(),
                bearer,
            }),
            models: Vec::new(),
            root: Some(root.to_path_buf()),
        });
    }
    if provider_id == ollama::PROVIDER_ID
        && let ProviderAuth::Local { base_url } = auth
    {
        return Some(Connection {
            provider_id: provider_id.to_string(),
            name: ollama::NAME.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            key: None,
            login: None,
            models: Vec::new(),
            root: Some(root.to_path_buf()),
        });
    }
    if let Some(row) = row(provider_id) {
        let ProviderAuth::ApiKey(key) = auth else {
            return None;
        };
        return Some(Connection {
            provider_id: provider_id.to_string(),
            name: row.name.to_string(),
            base_url: row.base_url.to_string(),
            key: Some(key.clone()),
            login: None,
            models: Vec::new(),
            root: Some(root.to_path_buf()),
        });
    }
    match auth {
        ProviderAuth::Custom {
            name,
            base_url,
            api_key,
            config,
        } => Some(Connection {
            provider_id: provider_id.to_string(),
            name: name.clone(),
            base_url: base_url.clone(),
            key: api_key.clone(),
            login: None,
            models: config.models.clone(),
            root: None,
        }),
        _ => None,
    }
}

/// The realtime model that fronts a live call, when the owner turned one on
/// and the login or key it names is still connected. With no login named,
/// the first connected one runs it. `None` keeps calls on the pipeline.
pub fn resolve_front(connected: &Connected, settings: &VoiceSettings) -> Option<Arc<dyn Realtime>> {
    if settings.front.as_ref()?.provider == FrontProvider::GptLive {
        // The ChatGPT login is a token directory, not a speech connection.
        let (_, ProviderAuth::Login { token_dir }) = connected
            .providers
            .iter()
            .find(|(provider_id, _)| provider_id == live::PROVIDER_ID)?
        else {
            return None;
        };
        return Some(Arc::new(GptLive::new(
            token_dir.clone(),
            connected.sign_ins.chatgpt,
        )));
    }
    front_from(&connections(connected), settings)
}

/// The live models the desk can run on what the owner has connected: each
/// once for every connected login or key it runs on, which is exactly what
/// [`resolve_front`] would open, so Settings never offers a live model a
/// call could not run on.
pub fn live_models(connected: &Connected) -> Vec<CapabilityLiveModel> {
    let mut models = Vec::new();
    for front in FrontProvider::ALL {
        for (credential, through) in logins(front) {
            let settings = VoiceSettings {
                front: Some(FrontChoice {
                    provider: front,
                    credential: Some((*credential).into()),
                    voice: None,
                }),
                ..VoiceSettings::default()
            };
            let Some(realtime) = resolve_front(connected, &settings) else {
                continue;
            };
            models.push(CapabilityLiveModel {
                front: front.key().into(),
                credential: (*credential).into(),
                model_id: realtime.id().model_id,
                name: front.name().into(),
                provider_name: (*through).into(),
                voices: front.voices().iter().map(ToString::to_string).collect(),
            });
        }
    }
    models
}

/// The logins and keys a live model runs on, each with the name Settings
/// gives it, the one paid for by a plan first.
fn logins(front: FrontProvider) -> &'static [(&'static str, &'static str)] {
    match front {
        FrontProvider::Grok => &[
            (xai::SUBSCRIPTION_PROVIDER_ID, "Grok subscription"),
            (xai::PROVIDER_ID, "xAI"),
        ],
        FrontProvider::GptLive => &[(live::PROVIDER_ID, "ChatGPT")],
        FrontProvider::OpenAi => &[(OPENAI, "OpenAI")],
        FrontProvider::Gemini => &[(google::PROVIDER_ID, "Google")],
    }
}

fn front_from(connections: &[Connection], settings: &VoiceSettings) -> Option<Arc<dyn Realtime>> {
    let front = settings.front.as_ref()?;
    if front.provider == FrontProvider::GptLive {
        return None;
    }
    let connection = connections.iter().find(|connection| {
        logins(front.provider)
            .iter()
            .any(|(login, _)| *login == connection.provider_id)
            && front
                .credential
                .as_ref()
                .is_none_or(|named| *named == connection.provider_id)
    })?;
    if front.provider == FrontProvider::OpenAi {
        // A ChatGPT sign-in is a different provider id; only a key runs it.
        connection.key.as_ref()?;
        return Some(Arc::new(RealtimeSocket::openai(connection.endpoint())));
    }
    if front.provider == FrontProvider::Gemini {
        // The Live API takes a Gemini API key, nothing else.
        connection.key.as_ref()?;
        return Some(Arc::new(GeminiLive::new(connection.endpoint())));
    }
    let voice = RealtimeSocket::grok(connection.endpoint());
    Some(Arc::new(match &connection.login {
        Some(login) => voice.with_subscription(login.clone()).ok()?,
        None => voice,
    }))
}

/// STT, TTS and a fallback TTS from what the owner has connected.
///
/// Each job goes to the first connected provider that can do it, unless
/// `settings.voice` names another. A named provider that is not connected, or
/// cannot do the job, is an error rather than a quiet switch to a provider the
/// owner did not choose, because the audio would go there. The error is a
/// sentence for a person.
pub fn resolve(connected: &Connected, settings: &VoiceSettings) -> Result<SpeechSet, String> {
    resolve_from(
        &local::installed(&connected.root),
        &connections(connected),
        settings,
    )
}

/// What the desk's own model is asked to listen for when it hears with
/// `settings`, for a clip heard outside a call.
pub fn listens_for(connected: &Connected, settings: &VoiceSettings) -> Vec<String> {
    words_for(
        &local::installed(&connected.root),
        &connections(connected),
        settings,
    )
}

/// The words a small model would otherwise spell as the nearest common
/// word, most wanted first, since only so many are kept (`local::hotwords`):
/// the person's own, teammates' names, the desk's name and its models', and
/// the providers it is connected to.
fn words_for(
    local: &[Installed],
    connections: &[Connection],
    settings: &VoiceSettings,
) -> Vec<String> {
    let desk = ["Hotline", "Parakeet"].map(String::from);
    let models = local
        .iter()
        .filter(|model| !model.engine.speaks())
        .map(|model| model.name.clone());
    let providers = connections.iter().map(|connection| connection.name.clone());
    settings
        .listen_for
        .iter()
        .chain(&settings.teammates)
        .cloned()
        .chain(desk)
        .chain(models)
        .chain(providers)
        .collect()
}

/// A text call needs a voice, with no speech-input provider or credential.
pub fn resolve_output(
    connected: &Connected,
    settings: &VoiceSettings,
) -> Result<SpeechOutput, String> {
    output_from(
        &local::installed(&connected.root),
        &connections(connected),
        settings,
        &TurnClock::default(),
    )
}

/// What speaks: the desk's own voice in the voice named, or a connected
/// provider's.
enum Voicing<'a> {
    Local(Installed, Option<String>),
    Provider(&'a Connection, Speaking),
}

/// The owner's pick for speaking, or else the first connected provider that
/// can. The desk's own voice speaks only when picked.
fn chosen_voice<'a>(
    voice: Option<&Installed>,
    connections: &'a [Connection],
    settings: &VoiceSettings,
) -> Result<Option<Voicing<'a>>, String> {
    match &settings.tts {
        Some(pick) if pick.provider_id == local::PROVIDER_ID => {
            let model = voice
                .filter(|model| pick.model_id.as_ref().is_none_or(|id| *id == model.id))
                .ok_or("Voice is set to speak with the desk's own voice, which is not installed. Download it in Settings, or pick another.")?;
            Ok(Some(Voicing::Local(model.clone(), pick.voice.clone())))
        }
        Some(pick) => {
            let connection = named(connections, pick)?;
            let voice =
                speaking(connection, Some(pick)).ok_or_else(|| cannot(connection, "speak"))?;
            Ok(Some(Voicing::Provider(connection, voice)))
        }
        None => Ok(connections
            .iter()
            .filter(|connection| connection.login.is_none())
            .find_map(|connection| {
                Some(Voicing::Provider(connection, speaking(connection, None)?))
            })),
    }
}

fn output_from(
    local: &[Installed],
    connections: &[Connection],
    settings: &VoiceSettings,
    clock: &TurnClock,
) -> Result<SpeechOutput, String> {
    let (_, voice) = hears_and_speaks(local);
    let Some(voicing) = chosen_voice(voice.as_ref(), connections, settings)? else {
        return Err(nothing_can(true, false));
    };
    output_for(connections, settings, &voicing, clock)
}

fn output_for(
    connections: &[Connection],
    settings: &VoiceSettings,
    voicing: &Voicing,
    clock: &TurnClock,
) -> Result<SpeechOutput, String> {
    let (speaks_from, login) = match voicing {
        Voicing::Local(..) => (local::PROVIDER_ID, false),
        Voicing::Provider(connection, _) => {
            (connection.provider_id.as_str(), connection.login.is_some())
        }
    };
    // A fallback that cannot be used never prevents a call from starting.
    let fallback = if login {
        // Choosing the subscription never authorizes a paid API fallback.
        None
    } else {
        match &settings.fallback_tts {
            Some(pick) => named(connections, pick)
                .ok()
                .filter(|connection| connection.login.is_none())
                .and_then(|connection| Some((connection, speaking(connection, Some(pick))?))),
            None => connections
                .iter()
                .filter(|connection| connection.provider_id != speaks_from)
                .filter(|connection| connection.login.is_none())
                .find_map(|connection| Some((connection, speaking(connection, None)?))),
        }
    };
    let tts: Arc<dyn Speech> = match voicing {
        Voicing::Local(model, voice) => {
            Arc::new(LocalVoice::new(model.clone(), voice.as_deref()).with_clock(clock))
        }
        Voicing::Provider(connection, voice) => speaker(connection, voice, clock)?,
    };
    Ok(SpeechOutput {
        tts,
        fallback_tts: fallback
            .map(|(connection, voice)| speaker(connection, &voice, clock))
            .transpose()?,
    })
}

/// What hears: a model installed on the desk, or a connected provider's.
enum Hearing<'a> {
    Local(&'a Installed),
    Provider(&'a Connection, String),
}

/// The owner's pick for hearing, or else the first that can: an installed
/// model before any provider, because it is free, nothing said leaves the
/// machine, and installing it was the owner's own act.
fn hearing<'a>(
    local: &'a [Installed],
    connections: &'a [Connection],
    settings: &VoiceSettings,
) -> Result<Option<Hearing<'a>>, String> {
    Ok(match &settings.stt {
        Some(pick) if pick.provider_id == local::PROVIDER_ID => {
            let model = match &pick.model_id {
                Some(id) => local.iter().find(|model| model.id == *id),
                None => local.first(),
            };
            Some(Hearing::Local(model.ok_or(
                "Voice is set to hear with a speech model on the desk that is not installed. Download it in Settings, or pick another.",
            )?))
        }
        Some(pick) => {
            let connection = named(connections, pick)?;
            let model = listening(connection, Some(pick))
                .ok_or_else(|| cannot(connection, "turn speech into text"))?;
            Some(Hearing::Provider(connection, model))
        }
        None => local.first().map(Hearing::Local).or_else(|| {
            connections
                .iter()
                .filter(|connection| connection.login.is_none())
                .find_map(|connection| {
                    Some(Hearing::Provider(connection, listening(connection, None)?))
                })
        }),
    })
}

fn resolve_from(
    local: &[Installed],
    connections: &[Connection],
    settings: &VoiceSettings,
) -> Result<SpeechSet, String> {
    let (hears, voice) = hears_and_speaks(local);
    let hearing = hearing(&hears, connections, settings)?;
    let voicing = chosen_voice(voice.as_ref(), connections, settings)?;
    let (Some(hear_from), Some(voicing)) = (&hearing, &voicing) else {
        return Err(nothing_can(hearing.is_some(), voicing.is_some()));
    };

    // One stopwatch for the set: the ears start it and the voices stop it.
    let clock = TurnClock::default();
    let output = output_for(connections, settings, voicing, &clock)?;
    let stt: Arc<dyn Speech> = match hear_from {
        Hearing::Local(model) => {
            let words = words_for(&hears, connections, settings);
            Arc::new(
                Local::new((*model).clone())
                    .listening_for(&words)
                    .with_clock(&clock),
            )
        }
        Hearing::Provider(connection, model) => listener(connection, model, &clock)?,
    };
    Ok(SpeechSet {
        stt,
        tts: output.tts,
        fallback_tts: output.fallback_tts,
    })
}

fn listener(
    connection: &Connection,
    model: &str,
    clock: &TurnClock,
) -> Result<Arc<dyn Speech>, String> {
    if matches!(
        connection.provider_id.as_str(),
        xai::PROVIDER_ID | xai::SUBSCRIPTION_PROVIDER_ID
    ) {
        let adapter = Xai::listener(connection.endpoint(), model)?.with_clock(clock);
        return Ok(Arc::new(match &connection.login {
            Some(login) => adapter.with_subscription(login.clone())?,
            None => adapter,
        }));
    }
    if connection.provider_id == google::PROVIDER_ID {
        let key = connection.key.as_deref().unwrap_or_default();
        return Ok(Arc::new(
            Google::listener(&connection.base_url, key, model)?.with_clock(clock),
        ));
    }
    Ok(Arc::new(
        OpenAiShape::listener(connection.endpoint(), model)?.with_clock(clock),
    ))
}

fn speaker(
    connection: &Connection,
    voice: &Speaking,
    clock: &TurnClock,
) -> Result<Arc<dyn Speech>, String> {
    if matches!(
        connection.provider_id.as_str(),
        xai::PROVIDER_ID | xai::SUBSCRIPTION_PROVIDER_ID
    ) {
        let adapter =
            Xai::speaker(connection.endpoint(), &voice.model, &voice.voice)?.with_clock(clock);
        return Ok(Arc::new(match &connection.login {
            Some(login) => adapter.with_subscription(login.clone())?,
            None => adapter,
        }));
    }
    if connection.provider_id == google::PROVIDER_ID {
        let key = connection.key.as_deref().unwrap_or_default();
        return Ok(Arc::new(
            Google::speaker(&connection.base_url, key, &voice.model, &voice.voice)?
                .with_clock(clock),
        ));
    }
    let mut endpoint = connection.endpoint();
    if connection.provider_id == ollama::PROVIDER_ID {
        endpoint.base_url = ollama::speech_base(&connection.base_url);
    }
    Ok(Arc::new(
        OpenAiShape::speaker(
            endpoint,
            &voice.model,
            &voice.voice,
            voice.format,
            voice.max_chars,
        )?
        .with_clock(clock),
    ))
}

fn named<'a>(connections: &'a [Connection], pick: &Choice) -> Result<&'a Connection, String> {
    connections
        .iter()
        .find(|connection| connection.provider_id == pick.provider_id)
        .ok_or_else(|| {
            let name = match row(&pick.provider_id) {
                Some(row) => row.name,
                None if pick.provider_id == ollama::PROVIDER_ID => ollama::NAME,
                None => pick.provider_id.as_str(),
            };
            format!(
                "Voice is set to use {name}, which is not connected. Connect it in Settings, or clear that choice."
            )
        })
}

fn cannot(connection: &Connection, job: &str) -> String {
    format!(
        "Voice is set to use {} to {job}, and it cannot. Pick another provider in Settings.",
        connection.name
    )
}

/// The sentence when a call cannot start for want of a provider.
fn nothing_can(hears: bool, speaks: bool) -> String {
    match (hears, speaks) {
        (false, false) => "None of your connected providers can hear or speak yet. Connect OpenAI, Google, Groq, OpenRouter or xAI in Settings and voice will use it, with no new key.".into(),
        (false, true) => "Nothing can turn speech into text yet. Download a speech model for the desk in Settings, or connect OpenAI, Google, Groq, OpenRouter, xAI or Mistral.".into(),
        _ => "Your connected providers can hear but not speak. Connect OpenAI, Google, Groq, OpenRouter or xAI in Settings.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::SpeechId;

    fn connected(provider_id: &str) -> Connection {
        Connection {
            provider_id: provider_id.to_string(),
            name: row(provider_id)
                .map_or("Custom", |row| row.name)
                .to_string(),
            base_url: row(provider_id)
                .map_or("http://localhost:9000/v1", |row| row.base_url)
                .to_string(),
            key: Some("test-key".to_string()),
            login: None,
            models: Vec::new(),
            root: None,
        }
    }

    fn custom(models: &[&str]) -> Connection {
        Connection {
            provider_id: format!("custom-{}", uuid::Uuid::new_v4()),
            name: "Cloudflare".to_string(),
            base_url: "https://gateway.example/v1/openai".to_string(),
            key: None,
            models: models.iter().map(ToString::to_string).collect(),
            login: None,
            root: None,
        }
    }

    fn ids(set: &SpeechSet) -> (SpeechId, SpeechId, Option<SpeechId>) {
        (
            set.stt.id(),
            set.tts.id(),
            set.fallback_tts.as_ref().map(|fallback| fallback.id()),
        )
    }

    fn id(provider: &str, model: &str, voice: Option<&str>) -> SpeechId {
        SpeechId {
            provider_id: provider.into(),
            model_id: model.into(),
            voice: voice.map(str::to_string),
        }
    }

    fn pick(provider: &str, model: Option<&str>, voice: Option<&str>) -> Choice {
        Choice {
            provider_id: provider.into(),
            model_id: model.map(str::to_string),
            voice: voice.map(str::to_string),
            effort: None,
        }
    }

    #[test]
    fn the_first_connected_provider_speaks_and_the_next_is_the_fallback() {
        let set = resolve_from(
            &[],
            &[connected("groq"), connected("openai"), connected("google")],
            &VoiceSettings::default(),
        )
        .unwrap();
        assert_eq!(
            ids(&set),
            (
                id("groq", "whisper-large-v3-turbo", None),
                id("groq", "canopylabs/orpheus-v1-english", Some("hannah")),
                Some(id("openai", "gpt-4o-mini-tts", Some("marin"))),
            )
        );
    }

    #[test]
    fn a_provider_that_only_listens_hears_and_the_next_one_speaks() {
        let set = resolve_from(
            &[],
            &[connected("mistral"), connected("google")],
            &VoiceSettings::default(),
        )
        .unwrap();
        assert_eq!(
            ids(&set),
            (
                id("mistral", "voxtral-mini-latest", None),
                id("google", "gemini-3.8-flash-tts", Some("Sulafat")),
                None,
            )
        );
    }

    #[test]
    fn one_connected_provider_has_no_fallback() {
        let set = resolve_from(&[], &[connected("openai")], &VoiceSettings::default()).unwrap();
        assert!(set.fallback_tts.is_none());
        assert_eq!(set.stt.id().model_id, "gpt-4o-mini-transcribe");
    }

    #[test]
    fn native_xai_listens_live_and_speaks_wav_with_the_connected_api_key() {
        let set = resolve_from(&[], &[connected("xai")], &VoiceSettings::default()).unwrap();
        assert_eq!(
            ids(&set),
            (
                id("xai", xai::LISTEN_MODEL, None),
                id("xai", xai::SPEAK_MODEL, Some("eve")),
                None,
            )
        );
        assert!(set.stt.supports_live_input());
        assert!(!set.tts.supports_live_input());
        assert_eq!(set.tts.output_mime(), "audio/wav");
    }

    #[test]
    fn native_xai_speech_does_not_treat_subscription_login_as_a_paid_api_key() {
        let dir = tempfile::tempdir().unwrap();
        let auth = ProviderAuth::Login {
            token_dir: dir.path().into(),
        };
        assert!(connection("xai", &auth, dir.path(), xai::test_bearer).is_none());
        assert!(
            connection(
                "xai",
                &ProviderAuth::ApiKey("test-key".into()),
                dir.path(),
                xai::test_bearer
            )
            .is_some()
        );
        assert!(
            connection(
                xai::SUBSCRIPTION_PROVIDER_ID,
                &ProviderAuth::ApiKey("test-key".into()),
                dir.path(),
                xai::test_bearer
            )
            .is_none()
        );
    }

    fn subscription(root: &Path) -> Connection {
        let tokens = hotline_support::credentials::CredentialFiles::new(
            root.into(),
            Arc::new(hotline_support::credentials::MemoryStore::default()),
        )
        .file(root.join("auth.json"));
        connection(
            "xai",
            &ProviderAuth::StoredLogin { tokens },
            root,
            xai::test_bearer,
        )
        .unwrap()
    }

    #[test]
    fn a_front_runs_on_the_named_grok_login_or_the_first_connected() {
        use hotline_room::voice::settings::{FrontChoice, FrontProvider};
        let dir = tempfile::tempdir().unwrap();
        let connections = [
            connected("openai"),
            connected("xai"),
            subscription(dir.path()),
        ];
        let front = |credential: Option<&str>| VoiceSettings {
            front: Some(FrontChoice {
                provider: FrontProvider::Grok,
                credential: credential.map(str::to_string),
                voice: None,
            }),
            ..VoiceSettings::default()
        };
        assert!(front_from(&connections, &VoiceSettings::default()).is_none());
        let login = front_from(&connections, &front(Some(xai::SUBSCRIPTION_PROVIDER_ID))).unwrap();
        assert!(login.is_subscription());
        let key = front_from(&connections, &front(None)).unwrap();
        assert_eq!(key.id().provider_id, xai::PROVIDER_ID);
        assert!(!key.is_subscription());
        // A login that is no longer connected leaves the call on the pipeline.
        assert!(
            front_from(
                &[connected("xai")],
                &front(Some(xai::SUBSCRIPTION_PROVIDER_ID))
            )
            .is_none()
        );
    }

    #[test]
    fn gpt_realtime_runs_on_an_openai_key_and_nothing_else() {
        use hotline_room::voice::settings::{FrontChoice, FrontProvider};
        let openai = VoiceSettings {
            front: Some(FrontChoice {
                provider: FrontProvider::OpenAi,
                credential: None,
                voice: None,
            }),
            ..VoiceSettings::default()
        };
        let front = front_from(&[connected("xai"), connected("openai")], &openai).unwrap();
        assert_eq!(front.id().provider_id, "openai");
        assert_eq!(front.id().model_id, crate::realtime::socket::OPENAI_MODEL);
        assert!(!front.is_subscription());
        // An xAI login is not an OpenAI key, and an OpenAI row with no key
        // runs nothing: the call stays on the pipeline.
        assert!(front_from(&[connected("xai")], &openai).is_none());
        let mut keyless = connected("openai");
        keyless.key = None;
        assert!(front_from(&[keyless], &openai).is_none());
    }

    #[test]
    fn gemini_live_runs_on_a_google_key_and_nothing_else() {
        use hotline_room::voice::settings::{FrontChoice, FrontProvider};
        let gemini = VoiceSettings {
            front: Some(FrontChoice {
                provider: FrontProvider::Gemini,
                credential: None,
                voice: None,
            }),
            ..VoiceSettings::default()
        };
        let front = front_from(&[connected("openai"), connected("google")], &gemini).unwrap();
        assert_eq!(front.id().provider_id, "google");
        assert_eq!(front.id().model_id, crate::realtime::gemini::MODEL);
        assert!(!front.is_subscription());
        assert_eq!(front.input_rate(), 16_000);
        assert!(front_from(&[connected("openai")], &gemini).is_none());
        let mut keyless = connected("google");
        keyless.key = None;
        assert!(front_from(&[keyless], &gemini).is_none());
    }

    #[test]
    fn subscription_voice_is_offered_but_requires_an_explicit_choice() {
        let dir = tempfile::tempdir().unwrap();
        let connections = [subscription(dir.path())];
        let options = options_from(&[], &connections, &HashMap::new());
        assert_eq!(options.stt[0].provider_id, xai::SUBSCRIPTION_PROVIDER_ID);
        assert_eq!(options.tts[0].provider_name, "Grok subscription");
        assert!(options.automatic_stt.is_none());
        assert!(options.automatic_tts.is_none());
        assert!(resolve_from(&[], &connections, &VoiceSettings::default()).is_err());
        assert!(
            output_from(
                &[],
                &connections,
                &VoiceSettings::default(),
                &TurnClock::default()
            )
            .is_err()
        );
        let settings = VoiceSettings {
            stt: Some(pick(xai::SUBSCRIPTION_PROVIDER_ID, None, None)),
            tts: Some(pick(xai::SUBSCRIPTION_PROVIDER_ID, None, Some("ara"))),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&[], &connections, &settings).unwrap();
        assert!(set.stt.is_subscription());
        assert!(set.stt.supports_live_input());
        assert!(set.tts.is_subscription());
        assert_eq!(set.tts.id().voice.as_deref(), Some("ara"));
        assert!(set.fallback_tts.is_none());
    }

    #[test]
    fn explicit_subscription_never_uses_a_paid_fallback_or_changes_automatic() {
        let dir = tempfile::tempdir().unwrap();
        let connections = [subscription(dir.path()), connected("openai")];
        let options = options_from(&[], &connections, &HashMap::new());
        assert_eq!(options.automatic_tts.unwrap().provider_id, "openai");
        let automatic = resolve_from(&[], &connections, &VoiceSettings::default()).unwrap();
        assert_eq!(automatic.tts.id().provider_id, "openai");
        assert!(automatic.fallback_tts.is_none());
        let settings = VoiceSettings {
            tts: Some(pick(xai::SUBSCRIPTION_PROVIDER_ID, None, None)),
            fallback_tts: Some(pick("openai", None, None)),
            // A text call must not consult a selected STT provider at all.
            stt: Some(pick("disconnected", None, None)),
            ..VoiceSettings::default()
        };
        let output = output_from(&[], &connections, &settings, &TurnClock::default()).unwrap();
        assert!(output.tts.is_subscription());
        assert!(output.fallback_tts.is_none());
        assert!(resolve_from(&[], &connections, &settings).is_err());
    }

    #[test]
    fn native_xai_tts_never_claims_an_unsupported_model_pick() {
        let settings = VoiceSettings {
            tts: Some(pick("xai", Some("another-model"), None)),
            ..VoiceSettings::default()
        };
        assert!(resolve_from(&[], &[connected("xai")], &settings).is_err());
    }

    #[test]
    fn the_owner_can_name_a_provider_and_change_its_model_and_voice() {
        let settings = VoiceSettings {
            stt: Some(pick("google", None, None)),
            tts: Some(pick("openai", Some("tts-1-hd"), Some("nova"))),
            fallback_tts: Some(pick("groq", None, Some("troy"))),
            ..VoiceSettings::default()
        };
        let set = resolve_from(
            &[],
            &[connected("openai"), connected("google"), connected("groq")],
            &settings,
        )
        .unwrap();
        assert_eq!(
            ids(&set),
            (
                id("google", "gemini-3.5-flash-lite", None),
                id("openai", "tts-1-hd", Some("nova")),
                Some(id("groq", "canopylabs/orpheus-v1-english", Some("troy"))),
            )
        );
    }

    #[test]
    fn a_named_provider_that_is_not_connected_is_an_error_not_a_switch() {
        let settings = VoiceSettings {
            tts: Some(pick("groq", None, None)),
            ..VoiceSettings::default()
        };
        let Err(error) = resolve_from(&[], &[connected("openai")], &settings) else {
            panic!("resolved to something else")
        };
        assert_eq!(
            error,
            "Voice is set to use Groq, which is not connected. Connect it in Settings, or clear that choice."
        );
        let settings = VoiceSettings {
            tts: Some(pick("mistral", None, None)),
            ..VoiceSettings::default()
        };
        let Err(error) = resolve_from(&[], &[connected("openai"), connected("mistral")], &settings)
        else {
            panic!("mistral cannot speak")
        };
        assert!(error.contains("Mistral to speak, and it cannot"), "{error}");
    }

    #[test]
    fn a_fallback_the_owner_named_but_cannot_be_used_is_no_fallback() {
        let settings = VoiceSettings {
            fallback_tts: Some(pick("groq", None, None)),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&[], &[connected("openai")], &settings).unwrap();
        assert!(set.fallback_tts.is_none());
    }

    #[test]
    fn nothing_connected_says_so_in_a_sentence() {
        let Err(error) = resolve_from(&[], &[], &VoiceSettings::default()) else {
            panic!("resolved with nothing connected")
        };
        assert!(error.starts_with("None of your connected providers can hear or speak yet."));
        let Err(error) = resolve_from(&[], &[connected("mistral")], &VoiceSettings::default())
        else {
            panic!("resolved with no voice")
        };
        assert!(error.starts_with("Your connected providers can hear but not speak."));
        let Err(error) = resolve_from(
            &[],
            &[custom(&["some-chat-model"])],
            &VoiceSettings::default(),
        ) else {
            panic!("resolved with a chat-only custom connection")
        };
        assert!(error.starts_with("None of your connected providers can hear or speak yet."));
    }

    #[test]
    fn a_custom_connection_counts_only_for_the_speech_models_it_lists() {
        let cloudflare = custom(&["llama-chat", "whisper-large-v3-turbo", "aura-tts"]);
        let set = resolve_from(
            &[],
            std::slice::from_ref(&cloudflare),
            &VoiceSettings::default(),
        )
        .unwrap();
        assert_eq!(
            ids(&set),
            (
                id(&cloudflare.provider_id, "whisper-large-v3-turbo", None),
                id(&cloudflare.provider_id, "aura-tts", Some("alloy")),
                None,
            )
        );
    }

    #[test]
    fn a_custom_connection_the_owner_names_speaks_the_model_they_give() {
        let cloudflare = custom(&["llama-chat"]);
        let settings = VoiceSettings {
            stt: Some(pick(&cloudflare.provider_id, Some("whisper-1"), None)),
            tts: Some(pick(&cloudflare.provider_id, Some("tts-1"), Some("echo"))),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&[], std::slice::from_ref(&cloudflare), &settings).unwrap();
        assert_eq!(set.stt.id(), id(&cloudflare.provider_id, "whisper-1", None));
        assert_eq!(
            set.tts.id(),
            id(&cloudflare.provider_id, "tts-1", Some("echo"))
        );
    }

    #[test]
    fn every_voice_list_starts_with_the_voice_the_provider_speaks_with() {
        for row in ROWS {
            match row.speak {
                Some((_, voice, ..)) => assert_eq!(row.voices.first(), Some(&voice)),
                None => assert_eq!(row.voices, [] as [&str; 0]),
            }
        }
    }

    #[test]
    fn the_options_are_what_the_connected_providers_can_do() {
        let options = options_from(
            &[],
            &[
                connected("mistral"),
                connected("openai"),
                custom(&["llama-3", "whisper-1", "my-tts"]),
            ],
            &HashMap::new(),
        );
        let names = |providers: &[CapabilityProvider]| {
            providers
                .iter()
                .map(|p| p.provider_name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&options.stt), ["Mistral", "OpenAI", "Cloudflare"]);
        assert_eq!(names(&options.tts), ["OpenAI", "Cloudflare"]);
        assert_eq!(options.stt[2].models[0].id, "whisper-1");
        let openai = &options.tts[0].models[0];
        assert_eq!(openai.id, "gpt-4o-mini-tts");
        assert_eq!(openai.voices.as_ref().unwrap()[0], "marin");
        let stt = options.automatic_stt.unwrap();
        assert_eq!(
            (stt.provider_name.as_str(), stt.model_id.as_deref()),
            ("Mistral", Some("voxtral-mini-latest"))
        );
        let tts = options.automatic_tts.unwrap();
        assert_eq!(
            (
                tts.provider_id.as_str(),
                tts.model_id.as_deref(),
                tts.voice.as_deref()
            ),
            ("openai", Some("gpt-4o-mini-tts"), Some("marin"))
        );
        let none = options_from(&[], &[], &HashMap::new());
        assert!(none.stt.is_empty() && none.tts.is_empty());
        assert!(none.automatic_stt.is_none() && none.automatic_tts.is_none());
    }

    #[test]
    fn each_option_says_where_it_runs_and_what_the_ledger_charges() {
        let ollama = |base_url: &str| Connection {
            provider_id: ollama::PROVIDER_ID.into(),
            name: ollama::NAME.into(),
            base_url: base_url.into(),
            key: None,
            login: None,
            models: Vec::new(),
            root: None,
        };
        assert!(ollama("http://localhost:11434").on_device());
        assert!(ollama("http://127.0.0.1:11434").on_device());
        assert!(ollama("http://[::1]:11434").on_device());
        assert!(!ollama("http://studio.lan:11434").on_device());
        assert!(!connected("openai").on_device());
        let options = options_from(
            &[local::listed("parakeet-tdt-0.6b-v3", "Parakeet TDT 0.6B")],
            &[connected("groq")],
            &HashMap::new(),
        );
        let said = |provider: &CapabilityProvider| (provider.on_device, provider.cost.clone());
        assert_eq!(said(&options.stt[0]), (true, Some("free".into())));
        assert_eq!(
            said(&options.stt[1]),
            (false, Some("$0.001 a minute".into()))
        );
        assert_eq!(
            said(&options.tts[0]),
            (false, Some("$0.022 per 1,000 characters".into()))
        );
    }

    fn no_chatgpt(_: &Path) -> futures_util::future::BoxFuture<'_, Result<live::Login, String>> {
        Box::pin(async { Err("No ChatGPT login in this test.".to_string()) })
    }

    #[test]
    fn the_live_group_is_the_realtime_models_of_connected_providers_only() {
        let dir = tempfile::tempdir().unwrap();
        let tokens = hotline_support::credentials::CredentialFiles::new(
            dir.path().into(),
            Arc::new(hotline_support::credentials::MemoryStore::default()),
        )
        .file(dir.path().join("auth.json"));
        let connected = |providers: Vec<(&str, ProviderAuth)>| Connected {
            root: dir.path().into(),
            providers: providers
                .into_iter()
                .map(|(id, auth)| (id.to_string(), auth))
                .collect(),
            sign_ins: SignIns {
                xai: xai::test_bearer,
                chatgpt: no_chatgpt,
            },
        };
        let key = |key: &str| ProviderAuth::ApiKey(key.into());
        let listed = |connected: &Connected| {
            live_models(connected)
                .into_iter()
                .map(|model| {
                    (
                        model.front,
                        model.credential,
                        model.model_id,
                        model.provider_name,
                    )
                })
                .collect::<Vec<_>>()
        };
        let row = |front: &str, credential: &str, model: &str, through: &str| {
            (
                front.into(),
                credential.into(),
                model.into(),
                through.into(),
            )
        };

        // Chat and speech providers run no live model, and none is listed.
        assert_eq!(
            listed(&connected(vec![
                ("anthropic", key("sk-ant")),
                ("groq", key("gsk")),
                (
                    "ollama",
                    ProviderAuth::Local {
                        base_url: "http://localhost:11434".into()
                    }
                ),
            ])),
            Vec::<(String, String, String, String)>::new()
        );
        let everything = listed(&connected(vec![
            ("openai", key("sk")),
            ("google", key("AIza")),
            ("xai", ProviderAuth::StoredLogin { tokens }),
            (
                "openai-codex",
                ProviderAuth::Login {
                    token_dir: dir.path().into(),
                },
            ),
        ]));
        assert_eq!(
            everything,
            [
                row(
                    "grok",
                    "xai-subscription",
                    crate::realtime::socket::GROK_MODEL,
                    "Grok subscription"
                ),
                row("gpt-live", "openai-codex", live::MODEL, "ChatGPT"),
                row(
                    "openai",
                    "openai",
                    crate::realtime::socket::OPENAI_MODEL,
                    "OpenAI"
                ),
                row("gemini", "google", crate::realtime::gemini::MODEL, "Google"),
            ]
        );
        // Grok Voice on an xAI key is listed as that key; a key under the
        // subscription's id is no login, and no front runs on it.
        assert_eq!(
            listed(&connected(vec![
                ("xai", key("xai-key")),
                ("xai-subscription", key("x"))
            ])),
            [row(
                "grok",
                "xai",
                crate::realtime::socket::GROK_MODEL,
                "xAI"
            )]
        );
        let grok = live_models(&connected(vec![("xai", key("xai-key"))])).remove(0);
        assert_eq!(grok.name, "Grok Voice");
        assert_eq!(grok.voices[0], "eve");
        let gemini = live_models(&connected(vec![("google", key("AIza"))])).remove(0);
        assert_eq!(gemini.name, "Gemini Live");
        assert_eq!(gemini.voices.len(), 30);
    }

    #[test]
    fn the_desks_model_listens_for_the_persons_words_then_teammates_then_its_own() {
        let settings = VoiceSettings {
            listen_for: vec!["Ophelia".into(), "Groq".into()],
            teammates: vec!["Mack".into(), "Brix".into(), "ophelia".into()],
            ..VoiceSettings::default()
        };
        let models = [local::listed("parakeet-tdt-110m-en", "Parakeet English")];
        let connections = [connected("openai"), connected("groq")];
        assert_eq!(
            words_for(&models, &connections, &settings),
            [
                "Ophelia",
                "Groq",
                "Mack",
                "Brix",
                "ophelia",
                "Hotline",
                "Parakeet",
                "Parakeet English",
                connections[0].name.as_str(),
                connections[1].name.as_str(),
            ]
        );
        // With nothing said, nobody on the team and nothing connected, the desk's own words remain.
        assert_eq!(
            words_for(&[], &[], &VoiceSettings::default()),
            ["Hotline", "Parakeet"]
        );
    }

    #[test]
    fn an_installed_model_hears_first_and_a_connected_provider_still_speaks() {
        let models = [
            local::listed("parakeet-tdt-0.6b-v3", "Parakeet"),
            local::listed("parakeet-tdt-110m-en", "Parakeet English"),
        ];
        let set = resolve_from(&models, &[connected("openai")], &VoiceSettings::default()).unwrap();
        assert_eq!(
            ids(&set),
            (
                id(local::PROVIDER_ID, "parakeet-tdt-0.6b-v3", None),
                id("openai", "gpt-4o-mini-tts", Some("marin")),
                None,
            )
        );
        assert!(set.stt.supports_live_input());

        let options = options_from(&models, &[connected("openai")], &HashMap::new());
        assert_eq!(options.stt[0].provider_name, local::PROVIDER_NAME);
        assert_eq!(
            options.stt[0]
                .models
                .iter()
                .map(|model| (model.id.as_str(), model.label.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("parakeet-tdt-0.6b-v3", Some("Parakeet")),
                ("parakeet-tdt-110m-en", Some("Parakeet English"))
            ]
        );
        assert_eq!(options.stt[1].provider_id, "openai");
        let automatic = options.automatic_stt.unwrap();
        assert_eq!(
            (
                automatic.provider_id.as_str(),
                automatic.model_id.as_deref()
            ),
            (local::PROVIDER_ID, Some("parakeet-tdt-0.6b-v3"))
        );

        // The owner can still pick a provider, or the smaller model.
        let settings = VoiceSettings {
            stt: Some(pick("openai", None, None)),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&models, &[connected("openai")], &settings).unwrap();
        assert_eq!(set.stt.id().provider_id, "openai");
        let settings = VoiceSettings {
            stt: Some(pick(local::PROVIDER_ID, Some("parakeet-tdt-110m-en"), None)),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&models, &[connected("openai")], &settings).unwrap();
        assert_eq!(set.stt.id().model_id, "parakeet-tdt-110m-en");
    }

    #[test]
    fn the_desks_voice_is_one_more_speech_choice_and_speaks_only_when_picked() {
        let mut voice = local::listed("phonon-31m-en", "Phonon");
        voice.engine = local::Engine::Phonon;
        let models = [
            local::listed("parakeet-tdt-110m-en", "Parakeet English"),
            voice,
        ];

        let options = options_from(&models, &[connected("openai")], &HashMap::new());
        assert_eq!(options.stt[0].models.len(), 1, "the voice never hears");
        let offered = &options.tts[0];
        assert_eq!(
            (
                offered.provider_id.as_str(),
                offered.on_device,
                offered.cost.as_deref()
            ),
            (local::PROVIDER_ID, true, Some("free"))
        );
        assert_eq!(offered.models[0].label.as_deref(), Some("Phonon"));
        let voices = offered.models[0].voices.clone().unwrap();
        assert_eq!(voices[0], "Hadley");
        assert_eq!(voices.len(), local::VOICES.len());
        // Automatic stays on the connected provider; installing is not choosing.
        assert_eq!(options.automatic_tts.unwrap().provider_id, "openai");
        let set = resolve_from(&models, &[connected("openai")], &VoiceSettings::default()).unwrap();
        assert_eq!(set.tts.id().provider_id, "openai");
        assert_eq!(set.stt.id().model_id, "parakeet-tdt-110m-en");

        // Picked, it speaks, in the voice picked, with a connected provider to fall back on.
        let settings = VoiceSettings {
            tts: Some(pick(
                local::PROVIDER_ID,
                Some("phonon-31m-en"),
                Some("Edwin"),
            )),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&models, &[connected("openai")], &settings).unwrap();
        assert_eq!(
            set.tts.id(),
            id(local::PROVIDER_ID, "phonon-31m-en", Some("Edwin"))
        );
        assert!(set.tts.streams_chunks());
        assert_eq!(set.fallback_tts.unwrap().id().provider_id, "openai");
        // A text call needs no ears, and nothing connected at all.
        let output = output_from(&models, &[], &settings, &TurnClock::default()).unwrap();
        assert_eq!(output.tts.id().voice.as_deref(), Some("Edwin"));
        assert!(output.fallback_tts.is_none());

        // Picked but not installed, it is an error, never another provider's voice.
        let Err(error) = resolve_from(&models[..1], &[connected("openai")], &settings) else {
            panic!("a voice that is not installed cannot speak");
        };
        assert!(error.contains("not installed"), "{error}");
    }

    #[test]
    fn nothing_installed_offers_no_desk_model_and_a_pick_of_one_is_an_error_not_a_switch() {
        let options = options_from(&[], &[connected("openai")], &HashMap::new());
        assert!(
            options
                .stt
                .iter()
                .all(|one| one.provider_id != local::PROVIDER_ID)
        );
        assert_eq!(options.automatic_stt.unwrap().provider_id, "openai");

        let settings = VoiceSettings {
            stt: Some(pick(local::PROVIDER_ID, Some("parakeet-tdt-0.6b-v3"), None)),
            ..VoiceSettings::default()
        };
        let installed_other = [local::listed("parakeet-tdt-110m-en", "Parakeet English")];
        for models in [&[][..], &installed_other[..]] {
            let Err(error) = resolve_from(models, &[connected("openai")], &settings) else {
                panic!("heard with something the owner did not pick")
            };
            assert!(error.contains("not installed"), "{error}");
        }
        // Hearing on the desk with nothing to speak says what to connect.
        let Err(error) = resolve_from(&installed_other, &[], &VoiceSettings::default()) else {
            panic!("spoke with nothing connected")
        };
        assert!(
            error.starts_with("Your connected providers can hear but not speak."),
            "{error}"
        );
    }

    fn found(listen: &[&str], speak: &[(&str, &[&str])]) -> Found {
        Found {
            fetched_at: 0,
            listen: listen
                .iter()
                .map(|id| catalog::Heard {
                    id: id.to_string(),
                    label: None,
                })
                .collect(),
            speak: speak
                .iter()
                .map(|(id, voices)| catalog::Spoken {
                    id: id.to_string(),
                    label: Some(format!("Label of {id}")),
                    voices: voices.iter().map(ToString::to_string).collect(),
                })
                .collect(),
        }
    }

    #[test]
    fn discovered_models_fill_the_options_with_the_default_first() {
        let discovered = HashMap::from([(
            "openrouter".to_string(),
            found(
                &["deepgram/nova-3", "openai/whisper-large-v3-turbo"],
                &[
                    ("hexgrad/kokoro-82m", &["af_heart", "af_bella"]),
                    ("x-ai/grok-voice-tts-1.0", &["eve", "ara"]),
                ],
            ),
        )]);
        // Groq is connected too but nothing was discovered for it.
        let options = options_from(
            &[],
            &[connected("openrouter"), connected("groq")],
            &discovered,
        );
        let stt: Vec<_> = options.stt[0]
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(stt, ["openai/whisper-large-v3-turbo", "deepgram/nova-3"]);
        let tts = &options.tts[0].models;
        assert_eq!(tts[0].id, "x-ai/grok-voice-tts-1.0");
        assert_eq!(
            tts[0].label.as_deref(),
            Some("Label of x-ai/grok-voice-tts-1.0")
        );
        assert_eq!(tts[1].voices.as_ref().unwrap(), &["af_heart", "af_bella"]);
        assert_eq!(options.stt[1].models[0].id, "whisper-large-v3-turbo");
        assert_eq!(options.tts[1].models[0].id, "canopylabs/orpheus-v1-english");
    }

    #[test]
    fn only_connected_providers_are_offered_even_if_more_were_discovered() {
        let discovered = HashMap::from([
            (
                "openai".to_string(),
                found(&["whisper-1"], &[("tts-1", &["alloy"])]),
            ),
            ("groq".to_string(), found(&["whisper-large-v3"], &[])),
        ]);
        let options = options_from(&[], &[connected("groq")], &discovered);
        assert_eq!(options.stt.len(), 1);
        assert_eq!(options.stt[0].provider_id, "groq");
        assert_eq!(options.tts[0].provider_id, "groq");
    }

    #[test]
    fn a_picked_openrouter_model_and_voice_is_what_speaks() {
        let settings = VoiceSettings {
            stt: Some(pick("openrouter", Some("deepgram/nova-3"), None)),
            tts: Some(pick(
                "openrouter",
                Some("hexgrad/kokoro-82m"),
                Some("af_bella"),
            )),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&[], &[connected("openrouter")], &settings).unwrap();
        assert_eq!(
            ids(&set),
            (
                id("openrouter", "deepgram/nova-3", None),
                id("openrouter", "hexgrad/kokoro-82m", Some("af_bella")),
                None,
            )
        );
        assert_eq!(set.tts.output_mime(), "audio/mpeg");
    }

    #[test]
    fn a_picked_model_without_a_voice_speaks_in_its_own_first_voice() {
        let root = tempfile::tempdir().unwrap();
        catalog::write(
            root.path(),
            "openrouter",
            &found(&[], &[("hexgrad/kokoro-82m", &["af_heart"])]),
        );
        let mut openrouter = connected("openrouter");
        openrouter.root = Some(root.path().to_path_buf());
        let settings = VoiceSettings {
            tts: Some(pick("openrouter", Some("hexgrad/kokoro-82m"), None)),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&[], &[openrouter], &settings).unwrap();
        assert_eq!(
            set.tts.id(),
            id("openrouter", "hexgrad/kokoro-82m", Some("af_heart"))
        );
        // Groq's Arabic model cannot speak the English default voice.
        let settings = VoiceSettings {
            tts: Some(pick("groq", Some("canopylabs/orpheus-arabic-saudi"), None)),
            ..VoiceSettings::default()
        };
        let set = resolve_from(&[], &[connected("groq")], &settings).unwrap();
        assert_eq!(set.tts.id().voice.as_deref(), Some("abdullah"));
    }
}
