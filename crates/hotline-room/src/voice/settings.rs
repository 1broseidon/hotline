//! What the owner has said about voice, read from the room's `voice` setting:
//!
//! ```json
//! { "stt": { "provider": "groq", "model": "whisper-large-v3-turbo" },
//!   "tts": { "provider": "openai", "model": "gpt-4o-mini-tts", "voice": "marin" },
//!   "fallbackTts": { "provider": "google" },
//!   "dispatcher": { "provider": "openai", "model": "gpt-5-mini", "effort": "low" },
//!   "listenFor": ["Ophelia", "Groq"],
//!   "acknowledge": true,
//!   "front": { "provider": "grok", "credential": "xai-subscription",
//!              "voices": { "grok": "eve", "openai": "marin" } } }
//! ```
//!
//! `front` is the call's model, Settings › Calls › Model. A live model hears,
//! talks and uses tools in one stream: Grok Voice (`grok`) on an xAI login
//! or key, GPT Realtime (`openai`) on an OpenAI key, GPT-Live (`gpt-live`)
//! on a ChatGPT login, or Gemini Live (`gemini`) on a Google API key, with
//! the voice picked for each kept
//! under its provider. Without `front`, calls are fronted by Grok Voice on
//! the first connected xAI login or key. `{"provider": "turn-by-turn"}`,
//! Turn by turn in Settings, runs the transcribe, answer and speak
//! pipeline with `stt` and `tts`; so does `"legacy"`, the value desks up to
//! 0.43 wrote for the same choice and phones of their time still write, and
//! a provider this build has no adapter for.
//! `{"provider": "off"}` offers no calls at all, to the desk or to a
//! teammate.
//!
//! `acknowledge` has the desk say a short line in a teammate's voice while
//! the teammate starts on a Turn by turn turn (the voice crate's
//! `acknowledgement`). It is on unless it is `false`: a room that never set
//! it gets it, and an owner who switched it off keeps it off, so Settings
//! writes `false` for off rather than taking the key away.
//!
//! Every key is optional. A value that cannot be read costs its own
//! preference and nothing else, like the other room settings.
//!
//! What voice may spend comes from the room's `spending` setting: the Voice
//! budget covers transcription and speech, and the Chat budget the call
//! assistant. Neither has a limit unless the owner set one. A room that never
//! set `spending` but kept the voice-only `dayUsd` and `monthUsd` of early
//! versions here has those as its Voice limits.

use hotline_contract::{BudgetLimits, SpendingSettings};
use hotline_store::log::Log;
use serde_json::{Map, Value};

/// The owner's pick for one job: a connected provider, and optionally the
/// model and voice to use there instead of that provider's defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub provider_id: String,
    pub model_id: Option<String>,
    pub voice: Option<String>,
    /// A thinking level for a chat model, as its Effort picker names it.
    pub effort: Option<String>,
}

/// A live model that can front a call: a realtime model with an adapter in
/// the voice crate's `realtime/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontProvider {
    Grok,
    OpenAi,
    /// GPT-Live on a ChatGPT login.
    GptLive,
    /// Gemini Live on a Google API key.
    Gemini,
}

/// The prebuilt voices of Gemini's native audio, the desk's Google voice
/// first: the 30 that Gemini speech and the Live API document
/// (https://aistudio.google.com/docs/speech-generation#voices). Gemini Live
/// and the desk's Gemini speech speak in the same ones.
pub const GEMINI_VOICES: &[&str] = &[
    "Sulafat",
    "Zephyr",
    "Puck",
    "Charon",
    "Kore",
    "Fenrir",
    "Leda",
    "Orus",
    "Aoede",
    "Callirrhoe",
    "Autonoe",
    "Enceladus",
    "Iapetus",
    "Umbriel",
    "Algieba",
    "Despina",
    "Erinome",
    "Algenib",
    "Rasalgethi",
    "Laomedeia",
    "Achernar",
    "Alnilam",
    "Schedar",
    "Gacrux",
    "Pulcherrima",
    "Achird",
    "Zubenelgenubi",
    "Vindemiatrix",
    "Sadachbia",
    "Sadaltager",
];

impl FrontProvider {
    /// Every live model, in the order Settings lists them.
    pub const ALL: [FrontProvider; 4] = [Self::Grok, Self::GptLive, Self::OpenAi, Self::Gemini];

    /// Its name for a person.
    pub fn name(self) -> &'static str {
        match self {
            Self::Grok => "Grok Voice",
            Self::OpenAi => "GPT Realtime",
            Self::GptLive => "GPT-Live",
            Self::Gemini => "Gemini Live",
        }
    }

    /// Its name in the `front` setting, and its key under `voices`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Grok => "grok",
            Self::OpenAi => "openai",
            Self::GptLive => "gpt-live",
            Self::Gemini => "gemini",
        }
    }

    /// The voice it speaks in when none is picked.
    pub fn default_voice(self) -> &'static str {
        self.voices()[0]
    }

    /// Every voice it speaks in, the default first.
    pub fn voices(self) -> &'static [&'static str] {
        match self {
            Self::Grok => &["eve", "ara", "rex", "sal", "leo"],
            Self::OpenAi => &[
                "marin", "cedar", "alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer",
                "verse",
            ],
            Self::GptLive => &[
                "cove", "juniper", "maple", "spruce", "ember", "vale", "breeze", "sol",
            ],
            Self::Gemini => GEMINI_VOICES,
        }
    }

    /// `voice` when this front speaks in it, else its default.
    pub fn voice_or_default(self, voice: Option<&str>) -> &'static str {
        voice
            .and_then(|voice| self.voices().iter().find(|known| **known == voice))
            .copied()
            .unwrap_or_else(|| self.default_voice())
    }
}

/// The owner's voice front: who fronts calls, the login or key it uses
/// (`xai` or `xai-subscription` for Grok, `openai` for GPT Realtime,
/// `openai-codex` for GPT-Live, `google` for Gemini Live; `None` lets the
/// desk choose), and the voice
/// picked for that provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontChoice {
    pub provider: FrontProvider,
    pub credential: Option<String>,
    pub voice: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoiceSettings {
    /// The live model calls run on; `None` is Turn by turn, the pipeline.
    pub front: Option<FrontChoice>,
    /// Live calls are Off in Settings: the desk offers no call of any kind.
    pub calls_off: bool,
    /// The Chat budget's limits, which the call assistant spends against.
    pub chat: BudgetLimits,
    /// The Voice budget's limits, for transcription and speech.
    pub voice: BudgetLimits,
    pub stt: Option<Choice>,
    pub tts: Option<Choice>,
    pub fallback_tts: Option<Choice>,
    /// The chat model that routes what was said. `provider` alone lets the
    /// desk pick that provider's quickest model; without this the desk uses
    /// the room's default provider.
    pub dispatcher: Option<Choice>,
    /// Words the desk's own model listens for, as the person wrote them
    /// under Transcription (`listenFor`).
    pub listen_for: Vec<String>,
    /// Teammates' names, which it listens for too. From the roster, so only
    /// `from_log` fills them.
    pub teammates: Vec<String>,
    /// Whether the desk acknowledges, in the teammate's voice, what the
    /// person asked while the teammate thinks on a Turn by turn call
    /// (`acknowledge`). On unless the owner switched it off.
    pub acknowledge: bool,
}

impl VoiceSettings {
    /// The voice preferences of the room behind `log`. `room::settings` always
    /// carries a default `spending`, which says nothing the owner chose, so it
    /// counts only once the owner has set it.
    pub fn from_log(log: &Log) -> VoiceSettings {
        let mut settings = crate::room::settings(log);
        if !crate::room::is_set(log, "spending") {
            settings.remove("spending");
        }
        VoiceSettings {
            teammates: crate::room::roster(log)
                .into_iter()
                .map(|persona| persona.name)
                .collect(),
            ..VoiceSettings::from_room(&settings)
        }
    }

    /// The voice preferences in the room's settings, as `room::settings`
    /// returns them.
    pub fn from_room(settings: &Map<String, Value>) -> VoiceSettings {
        let empty = Map::new();
        let voice = settings
            .get("voice")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let (chat, voice_limits) = match settings.get("spending") {
            Some(spending) => {
                if let Some(spending) = serde_json::from_value::<SpendingSettings>(spending.clone())
                    .ok()
                    .filter(|spending| spending.validate().is_ok())
                {
                    (spending.chat, spending.voice)
                } else {
                    // A spending setting that cannot be read turns paid chat and
                    // voice off rather than leaving them without limits.
                    let off = BudgetLimits::new(Some(0.0), Some(0.0));
                    (off, off)
                }
            }
            None => (
                BudgetLimits::default(),
                BudgetLimits::new(cap(voice, "dayUsd"), cap(voice, "monthUsd")),
            ),
        };
        VoiceSettings {
            chat,
            voice: voice_limits,
            front: front(voice),
            calls_off: calls_off(voice),
            stt: choice(voice, "stt"),
            tts: choice(voice, "tts"),
            fallback_tts: choice(voice, "fallbackTts"),
            dispatcher: choice(voice, "dispatcher"),
            listen_for: words(voice, "listenFor"),
            teammates: Vec::new(),
            acknowledge: voice.get("acknowledge").and_then(Value::as_bool) != Some(false),
        }
    }
}

/// A list of words, each trimmed; anything else in it is skipped.
fn words(source: &Map<String, Value>, key: &str) -> Vec<String> {
    source
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// An early version's voice-only cap. Zero is a cap (paid voice is off); a
/// negative or non-numeric one is none.
fn cap(source: &Map<String, Value>, key: &str) -> Option<f64> {
    source
        .get(key)
        .and_then(Value::as_f64)
        .filter(|usd| usd.is_finite() && *usd >= 0.0)
}

fn calls_off(voice: &Map<String, Value>) -> bool {
    voice
        .get("front")
        .and_then(Value::as_object)
        .and_then(|pick| pick.get("provider"))
        .and_then(Value::as_str)
        == Some("off")
}

fn front(voice: &Map<String, Value>) -> Option<FrontChoice> {
    let grok = FrontChoice {
        provider: FrontProvider::Grok,
        credential: None,
        voice: None,
    };
    let Some(pick) = voice.get("front").and_then(Value::as_object) else {
        return Some(grok);
    };
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let provider = match pick.get("provider").and_then(Value::as_str) {
        None | Some("grok") => FrontProvider::Grok,
        Some("openai") => FrontProvider::OpenAi,
        Some("gpt-live") => FrontProvider::GptLive,
        Some("gemini") => FrontProvider::Gemini,
        // Turn by turn, under its own name or the one earlier desks wrote,
        // and any model this build cannot run.
        Some(_) => return None,
    };
    let voice = text(
        pick.get("voices")
            .and_then(Value::as_object)
            .and_then(|voices| voices.get(provider.key())),
    );
    Some(FrontChoice {
        provider,
        credential: text(pick.get("credential")),
        voice,
    })
}

fn choice(voice: &Map<String, Value>, key: &str) -> Option<Choice> {
    let pick = voice.get(key)?.as_object()?;
    let text = |field: &str| {
        pick.get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    Some(Choice {
        provider_id: text("provider")?,
        model_id: text("model"),
        voice: text("voice"),
        effort: text("effort"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn room(voice: Value) -> Map<String, Value> {
        let mut settings = Map::new();
        settings.insert("voice".into(), voice);
        settings
    }

    /// What a room that never set voice reads as: no limits or picks, Grok
    /// Voice fronting calls on whatever xAI login is connected, and the
    /// desk acknowledging while a teammate thinks.
    fn untouched() -> VoiceSettings {
        VoiceSettings {
            front: Some(FrontChoice {
                provider: FrontProvider::Grok,
                credential: None,
                voice: None,
            }),
            acknowledge: true,
            ..VoiceSettings::default()
        }
    }

    #[test]
    fn a_room_that_never_set_voice_or_spending_has_no_limits_and_no_picks() {
        let settings = VoiceSettings::from_room(&Map::new());
        assert_eq!(settings, untouched());
        assert_eq!(settings.chat, BudgetLimits::default());
        assert_eq!(settings.voice, BudgetLimits::default());
    }

    #[test]
    fn the_owners_caps_and_picks_are_read() {
        let settings = VoiceSettings::from_room(&room(json!({
            "dayUsd": 0.5,
            "monthUsd": 7,
            "stt": {"provider": "groq"},
            "tts": {"provider": "openai", "model": " gpt-4o-mini-tts ", "voice": "cedar"},
            "fallbackTts": {"provider": "google", "voice": ""},
        })));
        assert_eq!(settings.voice, BudgetLimits::new(Some(0.5), Some(7.0)));
        assert_eq!(settings.chat, BudgetLimits::default());
        assert_eq!(
            settings.stt,
            Some(Choice {
                provider_id: "groq".into(),
                model_id: None,
                voice: None,
                effort: None
            })
        );
        assert_eq!(
            settings.tts,
            Some(Choice {
                provider_id: "openai".into(),
                model_id: Some("gpt-4o-mini-tts".into()),
                voice: Some("cedar".into()),
                effort: None
            })
        );
        assert_eq!(
            settings.fallback_tts.unwrap().voice,
            None,
            "an empty voice is not a voice"
        );
    }

    /// Never set is on; only the owner's `false` is off, and it stays off.
    /// A value that cannot be read costs only itself: it reads as never set.
    #[test]
    fn acknowledging_is_on_unless_the_owner_switched_it_off() {
        assert!(VoiceSettings::from_room(&Map::new()).acknowledge);
        assert!(VoiceSettings::from_room(&room(json!({}))).acknowledge);
        assert!(!VoiceSettings::from_room(&room(json!({"acknowledge": false}))).acknowledge);
        for value in [json!(true), json!("false"), json!(0), Value::Null] {
            assert!(
                VoiceSettings::from_room(&room(json!({"acknowledge": value}))).acknowledge,
                "{value}"
            );
        }
    }

    #[test]
    fn the_dispatcher_can_be_named_by_provider_and_model() {
        let settings = VoiceSettings::from_room(&room(json!({
            "dispatcher": {"provider": "openai", "model": " gpt-5-mini "},
        })));
        assert_eq!(
            settings.dispatcher,
            Some(Choice {
                provider_id: "openai".into(),
                model_id: Some("gpt-5-mini".into()),
                voice: None,
                effort: None
            })
        );
        let by_provider =
            VoiceSettings::from_room(&room(json!({"dispatcher": {"provider": "groq"}})));
        assert_eq!(by_provider.dispatcher.unwrap().model_id, None);
        let thinking = VoiceSettings::from_room(&room(json!({
            "dispatcher": {"provider": "anthropic", "model": "claude-sonnet-4-6", "effort": "low"},
        })));
        assert_eq!(thinking.dispatcher.unwrap().effort.as_deref(), Some("low"));
        // A model with no provider is not a choice.
        assert_eq!(
            VoiceSettings::from_room(&room(json!({"dispatcher": {"model": "gpt-5-mini"}})))
                .dispatcher,
            None
        );
    }

    #[test]
    fn the_spending_setting_replaces_voices_own_caps() {
        let mut settings = room(json!({"dayUsd": 5, "monthUsd": 50}));
        settings.insert(
            "spending".into(),
            json!({"chat": {"dayUsd": 1}, "voice": {"monthUsd": 3}, "images": {}}),
        );
        let voice = VoiceSettings::from_room(&settings);
        assert_eq!(voice.chat, BudgetLimits::new(Some(1.0), None));
        assert_eq!(voice.voice, BudgetLimits::new(None, Some(3.0)));
        // The shared limits of earlier versions are voice's, and chat's none.
        settings.insert("spending".into(), json!({"dayUsd": 0.25, "monthUsd": 3}));
        let voice = VoiceSettings::from_room(&settings);
        assert_eq!(voice.voice, BudgetLimits::new(Some(0.25), Some(3.0)));
        assert_eq!(voice.chat, BudgetLimits::default());
        // One that cannot be read turns paid use off.
        settings.insert("spending".into(), json!({"dayUsd": -1, "monthUsd": 3}));
        let voice = VoiceSettings::from_room(&settings);
        assert!(voice.voice.off() && voice.chat.off());
        // With no spending setting at all, voice's own caps stand.
        settings.remove("spending");
        let voice = VoiceSettings::from_room(&settings);
        assert_eq!(voice.voice, BudgetLimits::new(Some(5.0), Some(50.0)));
        assert_eq!(voice.chat, BudgetLimits::default());
    }

    #[test]
    fn a_zero_cap_is_kept_and_a_bad_one_costs_only_itself() {
        let settings = VoiceSettings::from_room(&room(json!({
            "dayUsd": 0,
            "monthUsd": -5,
            "stt": "groq",
            "tts": {"model": "gpt-4o-mini-tts"},
        })));
        assert_eq!(settings.voice, BudgetLimits::new(Some(0.0), None));
        assert_eq!(settings.stt, None);
        assert_eq!(settings.tts, None);
        assert_eq!(
            VoiceSettings::from_room(&room(json!("nonsense"))),
            untouched()
        );
        assert_eq!(
            VoiceSettings::from_room(&room(json!({"dayUsd": "2"}))).voice,
            BudgetLimits::default()
        );
    }

    #[test]
    fn grok_fronts_calls_unless_the_owner_picked_another_live_model_or_turn_by_turn() {
        let default = Some(FrontChoice {
            provider: FrontProvider::Grok,
            credential: None,
            voice: None,
        });
        assert_eq!(VoiceSettings::from_room(&Map::new()).front, default);
        for unreadable in [json!("grok"), json!(null), json!({"voices": {}})] {
            assert_eq!(
                VoiceSettings::from_room(&room(json!({ "front": unreadable }))).front,
                default
            );
        }
        let grok = VoiceSettings::from_room(&room(json!({
            "front": {"provider": "grok", "credential": "xai", "voices": {"grok": " ara ", "gpt-live": "x"}},
        })));
        assert_eq!(
            grok.front,
            Some(FrontChoice {
                provider: FrontProvider::Grok,
                credential: Some("xai".into()),
                voice: Some("ara".into())
            })
        );
        let openai = VoiceSettings::from_room(&room(json!({
            "front": {"provider": "openai", "credential": "openai", "voices": {"grok": "ara", "openai": "cedar"}},
        })));
        assert_eq!(
            openai.front,
            Some(FrontChoice {
                provider: FrontProvider::OpenAi,
                credential: Some("openai".into()),
                voice: Some("cedar".into())
            })
        );
        assert_eq!(
            VoiceSettings::from_room(&room(
                json!({"front": {"provider": "gpt-live", "voices": {"gpt-live": "maple"}}})
            ))
            .front,
            Some(FrontChoice {
                provider: FrontProvider::GptLive,
                credential: None,
                voice: Some("maple".into())
            })
        );
        assert_eq!(
            VoiceSettings::from_room(&room(json!({"front": {
                "provider": "gemini", "credential": "google", "voices": {"gemini": " Kore "},
            }})))
            .front,
            Some(FrontChoice {
                provider: FrontProvider::Gemini,
                credential: Some("google".into()),
                voice: Some("Kore".into())
            })
        );
        for turn_by_turn in [
            json!({"provider": "turn-by-turn", "voices": {"grok": "ara"}}),
            json!({"provider": "gemini-live"}),
        ] {
            assert_eq!(
                VoiceSettings::from_room(&room(json!({ "front": turn_by_turn }))).front,
                None
            );
        }
    }

    #[test]
    fn a_saved_legacy_choice_reads_as_turn_by_turn_with_its_transcription_and_speech() {
        let saved = |provider: &str| {
            VoiceSettings::from_room(&room(json!({
                "front": {"provider": provider, "voices": {"grok": "ara"}},
                "stt": {"provider": "local", "model": "parakeet-tdt-0.6b-v3"},
                "tts": {"provider": "ollama", "model": "phonon", "voice": "zoey"},
            })))
        };
        let legacy = saved("legacy");
        assert_eq!(legacy, saved("turn-by-turn"));
        assert_eq!(legacy.front, None);
        assert!(!legacy.calls_off);
        assert_eq!(
            legacy.stt.unwrap().model_id.as_deref(),
            Some("parakeet-tdt-0.6b-v3")
        );
        let tts = legacy.tts.unwrap();
        assert_eq!(
            (tts.provider_id.as_str(), tts.voice.as_deref()),
            ("ollama", Some("zoey"))
        );
    }

    #[test]
    fn a_front_speaks_only_in_its_own_voices() {
        assert_eq!(FrontProvider::Grok.voice_or_default(Some("rex")), "rex");
        assert_eq!(FrontProvider::Grok.voice_or_default(Some("marin")), "eve");
        assert_eq!(FrontProvider::GptLive.voice_or_default(None), "cove");
        assert_eq!(FrontProvider::Gemini.voice_or_default(None), "Sulafat");
        assert_eq!(FrontProvider::Gemini.voice_or_default(Some("Puck")), "Puck");
        assert_eq!(
            FrontProvider::Gemini.voice_or_default(Some("eve")),
            "Sulafat"
        );
        assert_eq!(FrontProvider::Gemini.name(), "Gemini Live");
        assert_eq!(
            FrontProvider::OpenAi.voice_or_default(Some("cedar")),
            "cedar"
        );
    }

    #[test]
    fn the_words_to_listen_for_are_read_and_whatever_is_not_a_word_is_skipped() {
        let settings = VoiceSettings::from_room(&room(json!({
            "listenFor": [" Ophelia ", "", 7, "Groq", null],
        })));
        assert_eq!(settings.listen_for, ["Ophelia", "Groq"]);
        assert_eq!(
            VoiceSettings::from_room(&room(json!({"listenFor": "Ophelia"}))).listen_for,
            Vec::<String>::new()
        );
    }
}
