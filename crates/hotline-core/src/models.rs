//! The models Hotline Agent can offer, and the providers that serve them.
//!
//! Provider connections discover current ids through native Rig clients. The
//! checked-in `models.json` snapshot from models.dev supplies exact identity
//! metadata and fallback choices before a successful discovery. Unknown ids
//! remain usable without invented capabilities or limits. Live provider limits,
//! labels and effort levels (only ChatGPT's listing names levels) take
//! precedence; catalogue effort and price metadata is joined only by exact
//! provider and model id.
//!
//! `hotline-models-sync` updates the bundled snapshot. Connection discovery and
//! manual additions live in the vault, so a release cannot replace them.
//! `openai-codex` is synthesized from listed OpenAI models with prices removed:
//! models.dev has no ChatGPT subscription provider. A ChatGPT id the list lacks
//! is read from OpenAI's entry the same way (see [`model_of`]).

use crate::contract::{CatalogModel, ConfigChoice, CredentialKind, EffortChoices, Provider};
use crate::session::ProviderAuth;
use hotline_room::provider_auth::is_custom;
pub use hotline_support::model_kind::{ModelKind, Said};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

pub mod live;

/// Where the snapshot comes from.
pub const SOURCE: &str = "https://models.dev/api.json";

/// The Rig client a provider is spoken to with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Anthropic,
    OpenAi,
    OpenRouter,
    Gemini,
    XAi,
    Groq,
    DeepSeek,
    Mistral,
    ChatGpt,
    Copilot,
    Ollama,
    OllamaCloud,
    Zai,
    ZaiCoding,
    CustomOpenAi,
}

/// One provider Hotline reaches: its models.dev id, how it is spoken to, and
/// what a credential for it is.
pub struct Wiring {
    pub id: &'static str,
    pub client: Client,
    pub credential_kinds: &'static [CredentialKind],
}

/// Model ids ChatGPT's subscription serves, and so what a picker offers before
/// a ChatGPT sign-in lists its own. Copied from openai's catalogue with `cost`
/// cleared, because a subscription has no per-token price. An id openai lacks
/// is an error from the sync, so this list cannot drift silently.
pub const CHATGPT_MODELS: &[&str] = &[
    "gpt-6.1-sol",
    "gpt-daybreak-blue-latest",
    "gpt-6-astra",
    "gpt-6-sol",
    "gpt-6-luna",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
];

/// The providers Hotline reaches, in wired order — which is how the model
/// picker groups them. The key form sorts by name, because mixing two acts
/// in wired order is how a login hid among keys. The sync keeps exactly
/// these out of the catalogue, so adding a provider is one line here, a
/// `Client` arm in the driver, and a sync.
pub const WIRING: &[Wiring] = &[
    Wiring {
        id: "anthropic",
        client: Client::Anthropic,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "openai",
        client: Client::OpenAi,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "openrouter",
        client: Client::OpenRouter,
        credential_kinds: &[CredentialKind::Oauth, CredentialKind::ApiKey],
    },
    Wiring {
        id: "google",
        client: Client::Gemini,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "xai",
        client: Client::XAi,
        credential_kinds: &[CredentialKind::Oauth, CredentialKind::ApiKey],
    },
    Wiring {
        id: "zai",
        client: Client::Zai,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "zai-coding-plan",
        client: Client::ZaiCoding,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "groq",
        client: Client::Groq,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "deepseek",
        client: Client::DeepSeek,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "mistral",
        client: Client::Mistral,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "ollama",
        client: Client::Ollama,
        credential_kinds: &[CredentialKind::Local],
    },
    Wiring {
        id: "ollama-cloud",
        client: Client::OllamaCloud,
        credential_kinds: &[CredentialKind::ApiKey],
    },
    Wiring {
        id: "github-copilot",
        client: Client::Copilot,
        credential_kinds: &[CredentialKind::Oauth],
    },
    // models.dev has no ChatGPT subscription provider. This row is
    // hand-written so the picker can offer the same models billed as a login.
    Wiring {
        id: "openai-codex",
        client: Client::ChatGpt,
        credential_kinds: &[CredentialKind::Oauth],
    },
    Wiring {
        id: "openai-compatible",
        client: Client::CustomOpenAi,
        credential_kinds: &[CredentialKind::ApiKey, CredentialKind::Local],
    },
];

pub fn supports_discovery(client: Client) -> bool {
    matches!(
        client,
        Client::Anthropic
            | Client::OpenAi
            | Client::OpenRouter
            | Client::Gemini
            | Client::XAi
            | Client::Groq
            | Client::DeepSeek
            | Client::Mistral
            | Client::ChatGpt
            | Client::Copilot
            | Client::Ollama
            | Client::OllamaCloud
    )
}

pub fn wiring(provider_id: &str) -> Option<&'static Wiring> {
    let provider_id = if is_custom(provider_id) {
        "openai-compatible"
    } else {
        provider_id
    };
    WIRING.iter().find(|wiring| wiring.id == provider_id)
}

/// The snapshot: `models.json` as written by the sync and read at start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub source: String,
    /// The day the snapshot was taken, `YYYY-MM-DD`.
    pub synced: String,
    pub providers: BTreeMap<String, ProviderEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    /// Keyed by the id the provider's API takes, which for a router such as
    /// OpenRouter has a slash of its own (`anthropic/claude-opus-5`).
    pub models: BTreeMap<String, Model>,
    /// What each of the provider's other catalogued models is for, when it
    /// is not chat: the image, speech and embedding models a live listing
    /// returns beside the chat ones, so [`kind`] can sort a listing that
    /// does not say. A model absent from both maps is chat.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, ModelKind>,
}

/// What Hotline keeps of a models.dev model. The fields are the catalogue's own
/// names, so a field it has and this struct lacks is one line to add and a
/// sync to fill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    pub release_date: String,
    /// `beta` when the catalogue says so. A deprecated model is not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default)]
    pub reasoning: bool,
    /// Effort levels this model offers, from models.dev's `reasoning_options`
    /// entry of type `effort`, in the order the catalogue lists them. Empty
    /// when the model has no such option — only that type is read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    /// Takes files (images, PDFs) alongside text.
    #[serde(default)]
    pub attachment: bool,
    /// Dollars per million tokens. Absent when the catalogue has no price,
    /// as for an open-weights model on a free tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
    pub limit: Limit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub input: f64,
    pub output: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    pub context: u64,
    pub output: u64,
}

/// One catalogue model, with `efforts` taken from the raw `reasoning_options`
/// rather than from a field models.dev already spells the way we store it.
fn take_model(provider: &str, id: &str, raw: &Value) -> Result<Model, String> {
    let mut model: Model =
        serde_json::from_value(raw.clone()).map_err(|error| format!("{provider}/{id}: {error}"))?;
    model.efforts = efforts_of(raw);
    Ok(model)
}

/// The `effort` entry of `reasoning_options`, in catalogue order. A `toggle`
/// or `budget_tokens` option is not an effort list and is ignored.
fn efforts_of(model: &Value) -> Vec<String> {
    model
        .get("reasoning_options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|option| option.get("type").and_then(Value::as_str) == Some("effort"))
        .and_then(|option| option.get("values").and_then(Value::as_array))
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// One model of one provider, as the catalogue describes it.
///
/// A ChatGPT sign-in serves OpenAI's models under OpenAI's ids, so a ChatGPT id
/// that [`CHATGPT_MODELS`] has not caught up with is read from `openai`, with
/// its price cleared as the sync clears it. Without this, a model ChatGPT adds
/// arrives with no efforts, limits or name until the list is edited and shipped.
pub fn model_of(provider_id: &str, model_id: &str) -> Option<Model> {
    let catalog = catalog();
    let providers = &catalog.providers;
    if let Some(model) = providers
        .get(provider_id)
        .and_then(|entry| entry.models.get(model_id))
    {
        return Some(model.clone());
    }
    if provider_id != "openai-codex" {
        return None;
    }
    let mut model = providers.get("openai")?.models.get(model_id)?.clone();
    model.cost = None;
    Some(model)
}

/// The catalogue the desk reads now: the snapshot this build carries, with
/// models.dev's live catalogue layered over it once the desk has read or
/// fetched one ([`live`]). Each call hands out the catalogue as it is at that
/// moment, so one listing reads one catalogue even if a fetch lands midway.
pub fn catalog() -> Arc<Catalog> {
    live::current().unwrap_or_else(|| bundled_arc().clone())
}

/// The snapshot this build carries, and nothing fetched: what the sync
/// compares against, and what a test that checks the shipped file reads.
pub fn bundled() -> &'static Catalog {
    bundled_arc()
}

fn bundled_arc() -> &'static Arc<Catalog> {
    static CATALOG: OnceLock<Arc<Catalog>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        Arc::new(
            serde_json::from_str(include_str!("../models.json"))
                .expect("models.json is written by hotline-models-sync; a test checks it parses"),
        )
    })
}

/// What one listed model is for, the one function every listing goes
/// through: what the provider's own listing said ([`Said::kind`]), else what
/// the snapshot records for this provider's id, else chat, so a model nobody
/// describes stays offered as it always was.
pub fn kind(provider_id: &str, model_id: &str, said: &Said) -> ModelKind {
    said.kind()
        .or_else(|| {
            catalog()
                .providers
                .get(provider_id)?
                .kinds
                .get(model_id)
                .copied()
        })
        .unwrap_or(ModelKind::Chat)
}

/// What models.dev says a model is for: its `type`, absent meaning chat,
/// unless the model answers in no text at all, when its outputs say.
fn catalogued_kind(model: &Value) -> ModelKind {
    let outputs: Vec<String> = model["modalities"]["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|output| output.as_str().map(str::to_string))
        .collect();
    match model["type"].as_str() {
        Some(word) => ModelKind::from_type(word),
        None if !outputs.iter().any(|output| output == "text") => ModelKind::from_outputs(&outputs),
        None => None,
    }
    .unwrap_or(ModelKind::Chat)
}

/// Whether a coding agent can use a model: a chat model that calls tools,
/// answers in text and nothing else, and its provider has not retired it.
fn usable(model: &Value) -> bool {
    let calls_tools = model["tool_call"].as_bool() == Some(true);
    let text_out = model["modalities"]["output"]
        .as_array()
        .is_some_and(|output| output.len() == 1 && output[0] == "text");
    let retired = model["status"].as_str() == Some("deprecated");
    calls_tools && text_out && !retired && catalogued_kind(model) == ModelKind::Chat
}

/// The catalogue cut down to what Hotline ships: each wired provider, the
/// models of it that [`usable`] keeps, and the kind of each of its models
/// that is not chat. A wired provider the catalogue lacks,
/// or one left with no usable model, is an error rather than an absence — a
/// sync that quietly drops a provider is a picker that quietly empties.
/// `openai-codex` is synthesised from openai rather than looked up, because
/// models.dev has no ChatGPT subscription provider.
pub fn snapshot(api: &Value, synced: &str) -> Result<Catalog, String> {
    let providers = WIRING
        .iter()
        .map(|wiring| Ok((wiring.id.to_string(), entry_of(api, wiring, true)?)))
        .collect::<Result<_, String>>()?;
    Ok(Catalog {
        source: SOURCE.to_string(),
        synced: synced.to_string(),
        providers,
    })
}

/// The same cut as [`snapshot`], forgiving: a provider the catalogue lacks
/// or empties, or one ChatGPT cannot be read from, is left out rather than
/// failing the rest, and a model that does not read is skipped rather than
/// failing its provider. This is what a live fetch keeps; what it leaves
/// out is still described by the catalogue it is laid over ([`live`]).
pub(crate) fn snapshot_of_what_reads(api: &Value, synced: &str) -> Catalog {
    let providers = WIRING
        .iter()
        .filter_map(|wiring| match entry_of(api, wiring, false) {
            Ok(entry) => Some((wiring.id.to_string(), entry)),
            Err(error) => {
                eprintln!("[models] models.dev left {} as it was: {error}", wiring.id);
                None
            }
        })
        .collect();
    Catalog {
        source: SOURCE.to_string(),
        synced: synced.to_string(),
        providers,
    }
}

/// One wired provider's row of the cut. `strict` is the sync's rule, where
/// a model that does not read fails the provider; otherwise it is skipped.
fn entry_of(api: &Value, wiring: &Wiring, strict: bool) -> Result<ProviderEntry, String> {
    if wiring.client == Client::CustomOpenAi {
        return Ok(ProviderEntry {
            name: "OpenAI-compatible".into(),
            doc: None,
            models: BTreeMap::new(),
            kinds: BTreeMap::new(),
        });
    }
    if wiring.client == Client::Ollama {
        return Ok(ProviderEntry {
            name: "Ollama Local".into(),
            doc: Some("https://ollama.com/download".into()),
            models: BTreeMap::new(),
            kinds: BTreeMap::new(),
        });
    }
    if wiring.id == "openai-codex" {
        return chatgpt_from_openai(api);
    }
    let provider = api
        .get(wiring.id)
        .ok_or_else(|| format!("models.dev has no provider `{}`", wiring.id))?;
    let name = provider["name"]
        .as_str()
        .ok_or_else(|| format!("provider `{}` has no name", wiring.id))?
        .to_string();
    let doc = provider["doc"].as_str().map(str::to_string);
    let mut models = BTreeMap::new();
    let mut kinds = BTreeMap::new();
    for (id, model) in provider["models"].as_object().into_iter().flatten() {
        let kind = catalogued_kind(model);
        if kind != ModelKind::Chat {
            kinds.insert(id.clone(), kind);
        }
        if !usable(model) {
            continue;
        }
        match take_model(wiring.id, id, model) {
            Ok(model) => {
                models.insert(id.clone(), model);
            }
            Err(error) if strict => return Err(error),
            Err(_) => {}
        }
    }
    if models.is_empty() {
        return Err(format!("provider `{}` has no usable model", wiring.id));
    }
    Ok(ProviderEntry {
        name,
        doc,
        models,
        kinds,
    })
}

/// ChatGPT's catalogue row: openai's listed models with the price taken off.
fn chatgpt_from_openai(api: &Value) -> Result<ProviderEntry, String> {
    let openai = api
        .get("openai")
        .ok_or_else(|| "models.dev has no provider `openai`".to_string())?;
    let mut models = BTreeMap::new();
    for id in CHATGPT_MODELS {
        let model = openai["models"].get(*id).ok_or_else(|| {
            format!("openai-codex needs openai model `{id}`, and models.dev does not have it")
        })?;
        let mut model = take_model("openai-codex", id, model)?;
        model.cost = None;
        models.insert((*id).to_string(), model);
    }
    Ok(ProviderEntry {
        name: "ChatGPT".to_string(),
        doc: Some("https://chatgpt.com".to_string()),
        models,
        kinds: BTreeMap::new(),
    })
}

/// What a provider does once connected: every one Hotline Agent wires chats,
/// and the image and speech tables say who also draws and speaks.
fn does(provider_id: &str) -> Vec<crate::contract::ProviderJob> {
    use crate::contract::ProviderJob;
    let mut jobs = vec![ProviderJob::Chat];
    if crate::imagegen::draws(provider_id) {
        jobs.push(ProviderJob::Images);
    }
    if hotline_voice::speech::speaks(provider_id) {
        jobs.push(ProviderJob::Voice);
    }
    jobs
}

/// Every provider Hotline Agent can hold a credential for, wired order.
pub fn providers() -> Vec<Provider> {
    let catalog = catalog();
    WIRING
        .iter()
        .filter_map(|wiring| {
            let entry = catalog.providers.get(wiring.id)?;
            Some(Provider {
                id: wiring.id.to_string(),
                name: entry.name.clone(),
                doc: entry.doc.clone(),
                credential_kinds: wiring.credential_kinds.to_vec(),
                model_discovery: supports_discovery(wiring.client),
                does: does(wiring.id),
            })
        })
        .collect()
}

/// Why a device-code login cannot start for this provider, when it cannot.
pub fn login_refusal(provider_id: &str) -> Option<String> {
    match wiring(provider_id) {
        None => Some(format!(
            "{provider_id} is not a provider Hotline Agent can use."
        )),
        Some(wiring) if wiring.credential_kinds.contains(&CredentialKind::Oauth) => None,
        Some(wiring) => {
            let catalog = catalog();
            let name = catalog
                .providers
                .get(wiring.id)
                .map_or(wiring.id, |entry| entry.name.as_str());
            Some(if wiring.client == Client::Ollama {
                format!("{name} takes a server URL, not a sign-in.")
            } else {
                format!("{name} takes an API key, not a sign-in.")
            })
        }
    }
}

/// The room's standing model preference: `defaultModelId` when it is a
/// string, else `lastModelId`. A non-string value reads as absent, the same
/// as a key nobody has set — a bad setting costs its own preference, never
/// the picker.
pub fn preferred_model(settings: &Map<String, Value>) -> Option<String> {
    setting_string(settings, "defaultModelId").or_else(|| setting_string(settings, "lastModelId"))
}

fn setting_string(settings: &Map<String, Value>, key: &str) -> Option<String> {
    settings
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The room's `enabledModels` setting, as the picker applies it.
///
/// A provider absent from the object shows every model. A present one shows
/// only the listed ids. A value that is not an object, or an entry that is
/// not an array of strings, reads as absent — a bad setting costs its own
/// filter, never the picker.
pub fn enabled_models(settings: &Map<String, Value>) -> HashMap<String, Vec<String>> {
    let Some(Value::Object(map)) = settings.get("enabledModels") else {
        return HashMap::new();
    };
    map.iter()
        .filter_map(|(provider, value)| {
            let ids: Vec<String> = value
                .as_array()?
                .iter()
                .map(|item| item.as_str().map(str::to_string))
                .collect::<Option<_>>()?;
            Some((provider.clone(), ids))
        })
        .collect()
}

/// Whether this provider's filter lets this catalogue id through. Absent
/// from the map means every model; present means only the listed ids.
fn model_offered(
    enabled: &HashMap<String, Vec<String>>,
    provider_id: &str,
    model_id: &str,
) -> bool {
    enabled
        .get(provider_id)
        .is_none_or(|list| list.iter().any(|wanted| wanted == model_id))
}

/// The models the given provider credentials unlock, as the picker lists
/// them: providers in wired order, and within one the newest model first. An
/// id on the wire is `provider/model`, the shape the room has always stored,
/// so a teammate's saved choice keeps meaning the same thing. A connection
/// unlocks a group; custom connections also supply its name and model ids. `enabled` is the
/// saved filter: a provider absent from it shows every model, a present one
/// only the listed ids. `account` contains connection discovery and permitted
/// manual additions: present means those bare ids, absent the bundled fallback.
/// Both narrow what is offered, never a model already in use.
pub fn choices(
    keys: &HashMap<String, ProviderAuth>,
    enabled: &HashMap<String, Vec<String>>,
    account: &HashMap<String, Vec<String>>,
    metadata: &HashMap<String, CatalogModel>,
) -> Vec<ConfigChoice> {
    let catalog = catalog();
    let mut choices: Vec<_> = WIRING
        .iter()
        .filter(|wiring| keys.contains_key(wiring.id))
        .filter_map(|wiring| Some((wiring, catalog.providers.get(wiring.id)?)))
        .flat_map(|(wiring, entry)| {
            catalog_models(
                wiring.id,
                enabled,
                account.get(wiring.id).map(Vec::as_slice),
            )
            .into_iter()
            .filter(|model| model.enabled)
            .map(|model| ConfigChoice {
                id: format!("{}/{}", wiring.id, model.id),
                name: model.name,
                description: Some(wiring.id.to_string()),
                group: Some(entry.name.clone()),
                account: None,
                efforts: None,
                default_effort: None,
                fast: None,
                speeds: None,
            })
            .collect::<Vec<_>>()
        })
        .collect();
    let mut custom: Vec<_> = keys
        .iter()
        .filter_map(|(id, auth)| match auth {
            ProviderAuth::Custom { name, config, .. } => Some((id, name, config)),
            _ => None,
        })
        .collect();
    custom.sort_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(b.0)));
    for (provider_id, name, config) in custom {
        choices.extend(
            config
                .models
                .iter()
                .filter(|id| model_offered(enabled, provider_id, id))
                .map(|id| ConfigChoice {
                    id: format!("{provider_id}/{id}"),
                    name: id.clone(),
                    description: Some(name.clone()),
                    group: Some(name.clone()),
                    account: None,
                    efforts: None,
                    default_effort: None,
                    fast: None,
                    speeds: None,
                }),
        );
    }
    for choice in &mut choices {
        if let Some(model) = metadata.get(&choice.id) {
            choice.name = model.name.clone();
        }
    }
    choices
}

/// Every model of this provider in the catalogue, newest first, each flagged
/// by the saved filter. All `enabled` when the provider is absent from it.
/// A connection list replaces bundled choices, including when it is empty.
/// Unknown ids stay present and carry no invented metadata. The wire refuses
/// unsupported provider identities before calling this function.
pub fn catalog_models(
    provider_id: &str,
    enabled: &HashMap<String, Vec<String>>,
    account: Option<&[String]>,
) -> Vec<CatalogModel> {
    let catalog = catalog();
    let entry = catalog.providers.get(provider_id);
    let ids: Vec<String> = match account {
        Some(ids) => ids.to_vec(),
        None => entry
            .map(|entry| entry.models.keys().cloned().collect())
            .unwrap_or_default(),
    };
    let mut models: Vec<_> = ids
        .into_iter()
        .map(|id| {
            let metadata = model_of(provider_id, &id);
            let metadata = metadata.as_ref();
            CatalogModel {
                name: metadata.map_or_else(|| id.clone(), |model| model.name.clone()),
                release_date: metadata
                    .map(|model| model.release_date.clone())
                    .unwrap_or_default(),
                enabled: model_offered(enabled, provider_id, &id),
                manual: false,
                metadata_known: metadata.is_some(),
                context_limit: metadata.map(|model| model.limit.context),
                output_limit: metadata.map(|model| model.limit.output),
                reasoning: metadata.map(|model| model.reasoning),
                attachment: metadata.map(|model| model.attachment),
                efforts: metadata.map(|model| model.efforts.clone()),
                cost: metadata.and_then(|model| model.cost.as_ref()).map(|cost| {
                    crate::contract::ModelCost {
                        input: cost.input,
                        output: cost.output,
                        cache_read: cost.cache_read,
                        cache_write: cost.cache_write,
                    }
                }),
                id,
            }
        })
        .collect();
    models.sort_by(|a, b| b.release_date.cmp(&a.release_date).then(a.id.cmp(&b.id)));
    models
}

/// A model id names its account when its provider has more than one:
/// `provider#account/model`, the account being the credential's id. With
/// one account, or none named, it is the plain `provider/model`, which runs
/// on the provider's default account (the first created that still works).
/// This splits the two: the plain id every catalogue, price and limit is
/// keyed by, and the account when there is one.
pub fn split_account(model_id: &str) -> (Cow<'_, str>, Option<&str>) {
    let Some((provider, model)) = model_id.split_once('/') else {
        return (Cow::Borrowed(model_id), None);
    };
    match provider.split_once('#') {
        Some((provider, account)) if !provider.is_empty() && !account.is_empty() => {
            (Cow::Owned(format!("{provider}/{model}")), Some(account))
        }
        _ => (Cow::Borrowed(model_id), None),
    }
}

/// What a teammate on an account that is no longer there is told: it does
/// not run on another of the provider's accounts unless the person moves it.
pub fn account_gone(provider_id: &str) -> String {
    let catalog = catalog();
    let name = catalog
        .providers
        .get(provider_id)
        .map_or(provider_id, |entry| entry.name.as_str());
    format!(
        "This teammate's {name} account is no longer connected. Pick another account in its model menu; it won't move to one on its own."
    )
}

/// The plain `provider/model` of a model id, whichever account it names.
pub fn base_id(model_id: &str) -> Cow<'_, str> {
    split_account(model_id).0
}

/// A plain `provider/model` on one named account.
pub fn on_account(model_id: &str, account: &str) -> String {
    match model_id.split_once('/') {
        Some((provider, model)) => format!("{provider}#{account}/{model}"),
        None => model_id.to_string(),
    }
}

/// The picker's name for a `provider/model` id, when the catalogue has it.
pub fn label_of(model_id: &str) -> Option<String> {
    let model_id = &*base_id(model_id);
    let (provider, model) = model_id.split_once('/')?;
    model_of(provider, model).map(|model| model.name)
}

/// The effort levels the snapshot gives a `provider/model`, empty when the id
/// is unknown or the model has no `effort` option. A provider whose listing
/// names a model's levels (ChatGPT's) is read through the desk instead,
/// `Vault::efforts`, which falls back to this.
pub fn efforts(model_id: &str) -> Vec<String> {
    let model_id = &*base_id(model_id);
    let Some((provider, model)) = model_id.split_once('/') else {
        return Vec::new();
    };
    model_of(provider, model)
        .map(|model| model.efforts)
        .unwrap_or_default()
}

/// The effort a teammate runs at when it has none stored: `high`, which
/// every provider that offers levels lists, so a fresh teammate thinks
/// properly rather than at whatever the provider picks when nothing is sent.
/// A stored effort always wins; this is only the blank. None when the model
/// has no such level, including the models with no effort list at all.
pub const DEFAULT_EFFORT: &str = "high";

/// [`DEFAULT_EFFORT`] when a model's levels hold it. Never the provider's
/// own default (ChatGPT's listing names one): that is the level it picks
/// when nothing is sent, which is what this blank is there to avoid.
pub fn default_effort(levels: &[String]) -> Option<String> {
    levels
        .iter()
        .find(|offered| *offered == DEFAULT_EFFORT)
        .cloned()
}

/// The idle picker's reply for a model's levels: the choices, and which one
/// a teammate with none stored runs at.
pub fn effort_choices_with_default(levels: Vec<String>) -> EffortChoices {
    EffortChoices {
        default_id: default_effort(&levels),
        choices: effort_choices(levels),
    }
}

/// Effort levels by how much they think, least first. `persistent` came
/// with gpt-6.3-astra (2026-12-11), listed by Codex after `ultra`.
pub const EFFORT_LADDER: [&str; 9] = [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];

/// The picker's label for an effort id. One function, so the driver, the
/// idle picker and every harness's levels cannot drift.
pub fn effort_label(id: &str) -> String {
    match id {
        "none" => "None",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        "ultra" => "Ultra",
        "persistent" => "Persistent",
        "default" => "Default",
        other => return other.to_string(),
    }
    .to_string()
}

/// A harness's effort levels as every picker shows them: least thinking
/// first, the agent's own choice ("default", "auto") before all, and each
/// level the desk knows by its one name. Grok Build lists its levels most
/// first and calls Xhigh "Extra High"; Codex and Claude Code least first.
/// A list with a level the desk cannot place keeps the agent's order, and
/// such a level keeps the agent's name.
pub fn tidy_efforts(mut levels: Vec<ConfigChoice>) -> Vec<ConfigChoice> {
    for level in &mut levels {
        if ladder_rank(&level.id).is_some() {
            level.name = effort_label(&level.id);
        }
    }
    if levels.iter().all(|level| ladder_place(&level.id).is_some()) {
        levels.sort_by_key(|level| ladder_place(&level.id));
    }
    levels
}

/// Effort ids least first by the same rule as [`tidy_efforts`], for a
/// provider's listing of them.
pub fn least_first(mut levels: Vec<String>) -> Vec<String> {
    if levels.iter().all(|level| ladder_place(level).is_some()) {
        levels.sort_by_key(|level| ladder_place(level));
    }
    levels
}

/// Where a level sits on [`EFFORT_LADDER`].
fn ladder_rank(id: &str) -> Option<usize> {
    EFFORT_LADDER.iter().position(|one| *one == id)
}

/// Where a level sorts: the agent's own choice ("default", "auto") before
/// all, then the ladder. None for a level the desk cannot place.
fn ladder_place(id: &str) -> Option<usize> {
    if id.eq_ignore_ascii_case("default") || id.eq_ignore_ascii_case("auto") {
        return Some(0);
    }
    ladder_rank(id).map(|at| at + 1)
}

/// The pickers' choices for a model's effort levels.
pub fn effort_choices(levels: Vec<String>) -> Vec<ConfigChoice> {
    levels
        .into_iter()
        .map(|id| ConfigChoice {
            name: effort_label(&id),
            id,
            description: None,
            group: None,
            account: None,
            efforts: None,
            default_effort: None,
            fast: None,
            speeds: None,
        })
        .collect()
}

/// The Fast row's Standard, as every agent's switch says it: no speed asked
/// for.
pub const STANDARD_SPEED: &str = "off";

/// A model's speeds as the Fast row a session on it offers them, by the
/// desk's ids: Standard first, then each faster `(id, name)` in order.
/// `None` when nothing is faster than Standard, as such a model has no row.
pub fn speed_choices<'a>(
    faster: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<Vec<ConfigChoice>> {
    let choice = |id: &str, name: &str| ConfigChoice {
        id: id.to_string(),
        name: name.to_string(),
        description: None,
        group: None,
        account: None,
        efforts: None,
        default_effort: None,
        fast: None,
        speeds: None,
    };
    let faster: Vec<ConfigChoice> = faster
        .into_iter()
        .map(|(id, name)| choice(id, name))
        .collect();
    (!faster.is_empty()).then(|| {
        std::iter::once(choice(STANDARD_SPEED, "Standard"))
            .chain(faster)
            .collect()
    })
}

/// The most tokens one answer from a `provider/model` may hold, when the
/// catalogue has it.
pub fn output_limit(model_id: &str) -> Option<u64> {
    let model_id = &*base_id(model_id);
    let (provider, model) = model_id.split_once('/')?;
    model_of(provider, model).map(|model| model.limit.output)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every harness's levels read alike: least first, the agent's own
    /// choice before all, each by the desk's name. A list with a level the
    /// desk cannot place keeps the agent's order and that level's name.
    #[test]
    fn effort_levels_are_least_first_by_one_name() {
        let level = |id: &str, name: &str| ConfigChoice {
            id: id.into(),
            name: name.into(),
            description: None,
            group: None,
            account: None,
            efforts: None,
            default_effort: None,
            fast: None,
            speeds: None,
        };
        let shown = |levels: Vec<ConfigChoice>| {
            tidy_efforts(levels)
                .into_iter()
                .map(|one| format!("{}:{}", one.id, one.name))
                .collect::<Vec<_>>()
        };
        // Grok Build: most first, "Extra High".
        assert_eq!(
            shown(vec![
                level("xhigh", "Extra High"),
                level("high", "High"),
                level("medium", "Medium"),
                level("low", "Low"),
            ]),
            ["low:Low", "medium:Medium", "high:High", "xhigh:Extra high"]
        );
        // Claude Code: Default first, then least first, Xhigh by its name.
        assert_eq!(
            shown(vec![
                level("max", "Max"),
                level("default", "Default"),
                level("xhigh", "Xhigh"),
                level("low", "Low"),
            ]),
            ["default:Default", "low:Low", "xhigh:Extra high", "max:Max"]
        );
        // A level the desk does not know: the agent's order and words.
        assert_eq!(
            shown(vec![level("deep", "Deep think"), level("low", "LOW")]),
            ["deep:Deep think", "low:Low"]
        );
        // Codex on gpt-6.3-astra: `persistent` is placed, after `ultra`, by
        // its one name, so the list is sorted rather than left as sent.
        assert_eq!(
            shown(vec![
                level("persistent", "persistent"),
                level("ultra", "ultra"),
                level("low", "low"),
                level("max", "max"),
            ]),
            ["low:Low", "max:Max", "ultra:Ultra", "persistent:Persistent"]
        );
    }

    /// A provider's listed levels sort as a harness's do, and a teammate with
    /// none stored starts at high wherever it is offered, whatever the
    /// provider would pick: ChatGPT lists `low` as its own default.
    #[test]
    fn listed_levels_sort_least_first_and_the_blank_is_high() {
        let owned = |ids: &[&str]| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            least_first(owned(&["ultra", "low", "xhigh", "high", "max", "medium"])),
            ["low", "medium", "high", "xhigh", "max", "ultra"]
        );
        assert_eq!(least_first(owned(&["deep", "low"])), ["deep", "low"]);
        assert_eq!(
            least_first(owned(&["persistent", "ultra", "low"])),
            ["low", "ultra", "persistent"]
        );
        let sol = owned(&["low", "medium", "high", "xhigh", "max", "ultra"]);
        assert_eq!(default_effort(&sol).as_deref(), Some("high"));
        assert_eq!(default_effort(&owned(&["low", "medium"])), None);
        let reply = effort_choices_with_default(sol);
        assert_eq!(reply.default_id.as_deref(), Some("high"));
        assert_eq!(
            reply
                .choices
                .iter()
                .map(|one| format!("{}:{}", one.id, one.name))
                .collect::<Vec<_>>(),
            [
                "low:Low",
                "medium:Medium",
                "high:High",
                "xhigh:Extra high",
                "max:Max",
                "ultra:Ultra"
            ]
        );
    }

    #[test]
    fn a_model_id_names_its_account_only_when_it_has_one() {
        assert_eq!(
            split_account("anthropic/claude-x"),
            (Cow::Borrowed("anthropic/claude-x"), None)
        );
        let (base, account) = split_account("anthropic#c-2/claude-x");
        assert_eq!(
            (base.as_ref(), account),
            ("anthropic/claude-x", Some("c-2"))
        );
        // An OpenRouter model keeps its own slash; the account is on the provider.
        let (base, account) = split_account("openrouter#k/google/gemini-4");
        assert_eq!(
            (base.as_ref(), account),
            ("openrouter/google/gemini-4", Some("k"))
        );
        assert_eq!(
            on_account("openrouter/google/gemini-4", "k"),
            "openrouter#k/google/gemini-4"
        );
        // A stray '#' is not an account.
        assert_eq!(split_account("anthropic#/x").1, None);
        assert_eq!(split_account("#a/x").1, None);
        assert_eq!(base_id("ollama/llama3:8b"), "ollama/llama3:8b");
        assert_eq!(
            efforts("anthropic#c-2/claude-x"),
            efforts("anthropic/claude-x")
        );
    }

    #[test]
    fn the_provider_list_says_what_each_one_does() {
        use crate::contract::ProviderJob::{Chat, Images, Voice};
        let does = |id: &str| {
            providers()
                .into_iter()
                .find(|provider| provider.id == id)
                .unwrap_or_else(|| panic!("{id} is listed"))
                .does
        };
        assert_eq!(does("anthropic"), [Chat]);
        assert_eq!(
            does("openai-codex"),
            [Chat, Images, Voice],
            "GPT-Live on the sign-in"
        );
        assert_eq!(does("openai"), [Chat, Images, Voice]);
        assert_eq!(does("xai"), [Chat, Images, Voice]);
        assert_eq!(does("groq"), [Chat, Voice]);
    }
    use serde_json::json;

    #[test]
    fn the_shipped_snapshot_is_exactly_the_wired_providers() {
        let catalog = catalog();
        assert_eq!(catalog.source, SOURCE);
        for wiring in WIRING {
            let entry = catalog
                .providers
                .get(wiring.id)
                .unwrap_or_else(|| panic!("{} is wired but not in models.json", wiring.id));
            assert!(
                matches!(wiring.client, Client::Ollama | Client::CustomOpenAi)
                    || !entry.models.is_empty(),
                "{} has no models",
                wiring.id
            );
        }
        for id in catalog.providers.keys() {
            assert!(wiring(id).is_some(), "{id} is in models.json but not wired");
        }
    }

    fn model(tool_call: bool, output: &[&str], status: Option<&str>) -> Value {
        json!({
            "id": "m", "name": "M", "release_date": "2026-01-01", "status": status,
            "tool_call": tool_call, "reasoning": true, "attachment": false,
            "modalities": {"input": ["text"], "output": output},
            "cost": {"input": 1.0, "output": 2.0}, "limit": {"context": 1000, "output": 100}
        })
    }

    /// Every wired provider, each with one plain usable model, so a test can
    /// vary one provider without the others failing the snapshot.
    /// `openai-codex` is not a models.dev provider: it is synthesised from
    /// openai, so openai also carries the ChatGPT ids.
    fn api() -> Value {
        let mut api = serde_json::Map::new();
        for wiring in WIRING {
            if wiring.id == "openai-codex" {
                continue;
            }
            let mut models = serde_json::Map::new();
            models.insert("plain".into(), model(true, &["text"], None));
            if wiring.id == "openai" {
                for id in CHATGPT_MODELS {
                    models.insert((*id).into(), model(true, &["text"], None));
                }
            }
            api.insert(
                wiring.id.to_string(),
                json!({"name": wiring.id, "models": models}),
            );
        }
        Value::Object(api)
    }

    #[test]
    fn a_snapshot_keeps_tool_calling_text_models_of_wired_providers_only() {
        let mut api = api();
        api["anthropic"]["models"]["no-tools"] = model(false, &["text"], None);
        api["anthropic"]["models"]["draws"] = model(true, &["text", "image"], None);
        api["anthropic"]["models"]["retired"] = model(true, &["text"], Some("deprecated"));
        api["anthropic"]["models"]["beta"] = model(true, &["text"], Some("beta"));
        api["anthropic"]["doc"] = json!("https://example.test/models");
        api["unwired"] = json!({"name": "Nope", "models": {"x": model(true, &["text"], None)}});

        let catalog = snapshot(&api, "2026-09-02").unwrap();
        assert_eq!(catalog.synced, "2026-09-02");
        assert!(!catalog.providers.contains_key("unwired"));
        let anthropic = &catalog.providers["anthropic"];
        assert_eq!(
            anthropic.doc.as_deref(),
            Some("https://example.test/models")
        );
        let kept: Vec<&String> = anthropic.models.keys().collect();
        assert_eq!(kept, ["beta", "plain"]);
        assert_eq!(anthropic.models["beta"].status.as_deref(), Some("beta"));
        assert_eq!(anthropic.models["plain"].cost.as_ref().unwrap().input, 1.0);
    }

    #[test]
    fn a_wired_provider_the_catalogue_lacks_or_empties_fails_the_sync() {
        let mut api = api();
        api["anthropic"]["models"] = json!({"only": model(false, &["text"], None)});
        assert_eq!(
            snapshot(&api, "d").unwrap_err(),
            "provider `anthropic` has no usable model"
        );
        api.as_object_mut().unwrap().remove("anthropic");
        assert_eq!(
            snapshot(&api, "d").unwrap_err(),
            "models.dev has no provider `anthropic`"
        );
    }

    #[test]
    fn a_snapshot_reads_back_as_itself() {
        let catalog = snapshot(&api(), "2026-09-02").unwrap();
        let text = serde_json::to_string_pretty(&catalog).unwrap();
        assert_eq!(serde_json::from_str::<Catalog>(&text).unwrap(), catalog);
    }

    #[test]
    fn a_snapshot_records_the_kind_of_each_model_that_is_not_chat() {
        let mut api = api();
        let typed = |kind: &str, output: &[&str]| {
            let mut model = model(false, output, None);
            model["type"] = json!(kind);
            model
        };
        let openai = &mut api["openai"]["models"];
        openai["gpt-image-1"] = typed("image", &["image"]);
        openai["text-embedding-3-small"] = typed("embedding", &["text"]);
        openai["gpt-audio"] = typed("chat", &["text", "audio"]);
        // A tool-calling text model that models.dev says is not chat is not
        // offered to a coding agent either.
        openai["realtime"] = model(true, &["text"], None);
        openai["realtime"]["type"] = json!("realtime");
        // No type means chat, unless the model answers in no text at all.
        openai["untyped-speaker"] = model(false, &["audio"], None);
        openai["untyped-mixed"] = model(false, &["text", "image"], None);

        let catalog = snapshot(&api, "d").unwrap();
        let kinds = &catalog.providers["openai"].kinds;
        assert_eq!(
            kinds
                .iter()
                .map(|(id, kind)| (id.as_str(), *kind))
                .collect::<Vec<_>>(),
            [
                ("gpt-image-1", ModelKind::Image),
                ("realtime", ModelKind::Realtime),
                ("text-embedding-3-small", ModelKind::Embedding),
                ("untyped-speaker", ModelKind::Speech),
            ]
        );
        assert!(!catalog.providers["openai"].models.contains_key("realtime"));
        assert!(catalog.providers["anthropic"].kinds.is_empty());
        let text = serde_json::to_string_pretty(&catalog).unwrap();
        assert!(text.contains(r#""gpt-image-1": "image""#));
        assert_eq!(serde_json::from_str::<Catalog>(&text).unwrap(), catalog);
    }

    fn said_outputs(outputs: &[&str]) -> Said {
        Said::OutputModalities(outputs.iter().map(ToString::to_string).collect())
    }

    #[test]
    fn ollama_capabilities_decide_a_local_models_kind() {
        let capabilities = |list: &[&str]| {
            Said::OllamaCapabilities(list.iter().map(ToString::to_string).collect())
        };
        // The capabilities a real Ollama server lists.
        assert_eq!(
            kind("ollama", "phonon:latest", &capabilities(&["speech"])),
            ModelKind::Speech
        );
        for chat in [
            &["completion", "vision"][..],
            &["completion", "tools"],
            &["completion", "vision", "tools", "thinking"],
        ] {
            assert_eq!(
                kind("ollama", "llama", &capabilities(chat)),
                ModelKind::Chat
            );
        }
        assert_eq!(
            kind(
                "ollama",
                "nomic-embed-text:latest",
                &capabilities(&["embedding"])
            ),
            ModelKind::Embedding
        );
        assert_eq!(
            kind(
                "ollama-cloud",
                "x",
                &capabilities(&["completion", "speech"])
            ),
            ModelKind::Speech
        );
    }

    #[test]
    fn openrouter_output_modalities_decide_and_defer_to_the_snapshot_when_mixed() {
        assert_eq!(
            kind("openrouter", "anthropic/claude-x", &said_outputs(&["text"])),
            ModelKind::Chat
        );
        assert_eq!(
            kind(
                "openrouter",
                "black-forest-labs/flux-new",
                &said_outputs(&["image"])
            ),
            ModelKind::Image
        );
        assert_eq!(
            kind(
                "openrouter",
                "elevenlabs/eleven-v9",
                &said_outputs(&["speech"])
            ),
            ModelKind::Speech
        );
        assert_eq!(
            kind(
                "openrouter",
                "assemblyai/new",
                &said_outputs(&["transcription"])
            ),
            ModelKind::Transcription
        );
        // Text and pictures is an image model or OpenRouter's own router:
        // the snapshot knows which.
        assert_eq!(
            kind(
                "openrouter",
                "openai/gpt-5-image",
                &said_outputs(&["image", "text"])
            ),
            ModelKind::Image
        );
        assert_eq!(
            kind(
                "openrouter",
                "openrouter/auto",
                &said_outputs(&["text", "image"])
            ),
            ModelKind::Chat
        );
    }

    #[test]
    fn xai_output_modalities_keep_grok_imagine_out_of_chat() {
        assert_eq!(
            kind("xai", "grok-4.7", &said_outputs(&["text"])),
            ModelKind::Chat
        );
        assert_eq!(
            kind("xai", "grok-imagine-image-9", &said_outputs(&["image"])),
            ModelKind::Image
        );
        assert_eq!(
            kind("xai", "grok-imagine-video-9", &said_outputs(&["video"])),
            ModelKind::Video
        );
    }

    #[test]
    fn the_snapshot_sorts_a_model_its_listing_does_not_describe() {
        assert_eq!(
            kind("xai", "grok-imagine-image", &Said::Nothing),
            ModelKind::Image
        );
        assert_eq!(
            kind("openai", "gpt-image-1", &Said::Nothing),
            ModelKind::Image
        );
        assert_eq!(
            kind(
                "openai",
                "text-embedding-3-small",
                &Said::Type("model".into())
            ),
            ModelKind::Embedding
        );
        assert_eq!(
            kind("groq", "whisper-large-v3", &Said::Nothing),
            ModelKind::Transcription
        );
        assert_eq!(
            kind(
                "mistral",
                "voxtral-mini-tts-latest",
                &Said::Type("base".into())
            ),
            ModelKind::Speech
        );
        // What the listing says comes first.
        assert_eq!(
            kind("xai", "grok-imagine-image", &said_outputs(&["text"])),
            ModelKind::Chat
        );
        // The ids are the provider's own: OpenRouter's image id is not xAI's.
        assert_eq!(
            kind("openrouter", "grok-imagine-image", &Said::Nothing),
            ModelKind::Chat
        );
    }

    #[test]
    fn a_model_nobody_describes_is_chat() {
        assert_eq!(
            kind("openai", "gpt-brand-new", &Said::Nothing),
            ModelKind::Chat
        );
        assert_eq!(
            kind(
                "ollama",
                "custom/coder:latest",
                &Said::OllamaCapabilities(Vec::new())
            ),
            ModelKind::Chat
        );
        assert_eq!(
            kind(
                "openai-compatible",
                "served",
                &Said::Type("fine-tuned".into())
            ),
            ModelKind::Chat
        );
        assert_eq!(
            kind("openrouter", "x/decider", &said_outputs(&["decisions"])),
            ModelKind::Chat
        );
    }

    #[test]
    fn choices_follow_the_keys_the_desk_holds_newest_first() {
        let mut keys = HashMap::new();
        let none = HashMap::new();
        assert_eq!(
            choices(&keys, &none, &none, &HashMap::new()),
            [] as [ConfigChoice; 0]
        );
        keys.insert("anthropic".to_string(), ProviderAuth::ApiKey("k".into()));
        let listed = choices(&keys, &none, &none, &HashMap::new());
        assert!(
            listed
                .iter()
                .all(|model| model.id.starts_with("anthropic/"))
        );
        assert_eq!(listed[0].group.as_deref(), Some("Anthropic"));
        let entry = &catalog().providers["anthropic"];
        let dates: Vec<&str> = listed
            .iter()
            .map(|choice| {
                entry.models[choice.id.trim_start_matches("anthropic/")]
                    .release_date
                    .as_str()
            })
            .collect();
        let mut sorted = dates.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(dates, sorted);
        assert_eq!(
            label_of(&listed[0].id).as_deref(),
            Some(listed[0].name.as_str())
        );
        assert_eq!(label_of("anthropic/nope"), None);
        assert_eq!(label_of("bare"), None);
    }

    #[test]
    fn preferred_model_reads_default_then_last_and_ignores_a_non_string() {
        let mut settings = Map::new();
        assert_eq!(preferred_model(&settings), None);

        settings.insert("lastModelId".into(), json!("openai/gpt"));
        assert_eq!(preferred_model(&settings).as_deref(), Some("openai/gpt"));

        settings.insert("defaultModelId".into(), json!("anthropic/claude"));
        assert_eq!(
            preferred_model(&settings).as_deref(),
            Some("anthropic/claude")
        );

        settings.insert("defaultModelId".into(), json!(1));
        assert_eq!(preferred_model(&settings).as_deref(), Some("openai/gpt"));

        settings.insert("lastModelId".into(), json!(true));
        assert_eq!(preferred_model(&settings), None);
    }

    #[test]
    fn enabled_models_reads_an_object_of_string_arrays_and_ignores_the_rest() {
        let mut settings = Map::new();
        assert!(enabled_models(&settings).is_empty());

        settings.insert("enabledModels".into(), json!("nope"));
        assert!(enabled_models(&settings).is_empty());

        settings.insert(
            "enabledModels".into(),
            json!({
                "openrouter": ["anthropic/claude-opus-5", "openai/gpt-5"],
                "anthropic": [1, "claude"],
                "openai": "not-an-array",
                "xai": ["grok-4"],
            }),
        );
        let got = enabled_models(&settings);
        assert_eq!(
            got.get("openrouter"),
            Some(&vec![
                "anthropic/claude-opus-5".to_string(),
                "openai/gpt-5".to_string()
            ])
        );
        assert!(!got.contains_key("anthropic"));
        assert!(!got.contains_key("openai"));
        assert_eq!(got.get("xai"), Some(&vec!["grok-4".to_string()]));
    }

    #[test]
    fn choices_omit_a_model_the_filter_did_not_list() {
        let mut keys = HashMap::new();
        keys.insert("anthropic".to_string(), ProviderAuth::ApiKey("k".into()));
        let none = HashMap::new();
        let all = choices(&keys, &none, &none, &HashMap::new());
        assert!(all.len() > 1, "anthropic must list more than one model");

        let kept = all[0].id.trim_start_matches("anthropic/").to_string();
        let mut filter = HashMap::new();
        filter.insert("anthropic".to_string(), vec![kept.clone()]);
        let listed = choices(&keys, &filter, &none, &HashMap::new());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, format!("anthropic/{kept}"));

        filter.insert("openai".to_string(), vec!["nope".to_string()]);
        assert_eq!(choices(&keys, &filter, &none, &HashMap::new()).len(), 1);
    }

    #[test]
    fn catalog_models_are_newest_first_and_a_filter_flags_them() {
        let none = HashMap::new();
        let all = catalog_models("anthropic", &none, None);
        assert_ne!(all, [] as [CatalogModel; 0]);
        assert!(all.iter().all(|model| model.enabled));
        let dates: Vec<&str> = all
            .iter()
            .map(|model| model.release_date.as_str())
            .collect();
        let mut sorted = dates.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(dates, sorted);

        let mut filter = HashMap::new();
        filter.insert("anthropic".to_string(), vec![all[0].id.clone()]);
        let flagged = catalog_models("anthropic", &filter, None);
        assert_eq!(flagged.len(), all.len());
        assert!(flagged[0].enabled);
        assert!(flagged.iter().skip(1).all(|model| !model.enabled));
        assert_eq!(catalog_models("nope", &none, None), [] as [CatalogModel; 0]);
    }

    #[test]
    fn discovered_ollama_ids_replace_the_catalogue_and_an_empty_list_stays_empty() {
        for provider in ["ollama", "ollama-cloud"] {
            let keys =
                HashMap::from([(provider.to_string(), ProviderAuth::ApiKey("unused".into()))]);
            let none = HashMap::new();
            let ids = vec!["custom/coder:latest".into()];
            let mut account = HashMap::from([(provider.to_string(), ids.clone())]);
            let listed = choices(&keys, &none, &account, &HashMap::new());
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].id, format!("{provider}/custom/coder:latest"));
            assert_eq!(catalog_models(provider, &none, Some(&ids)).len(), 1);
            account.insert(provider.to_string(), vec![]);
            assert_eq!(
                choices(&keys, &none, &account, &HashMap::new()),
                [] as [ConfigChoice; 0]
            );
            assert_eq!(
                catalog_models(provider, &none, Some(&[])),
                [] as [CatalogModel; 0]
            );
        }
    }

    #[test]
    fn providers_are_offered_in_wired_order() {
        let ids: Vec<String> = providers().into_iter().map(|one| one.id).collect();
        let wired: Vec<&str> = WIRING.iter().map(|wiring| wiring.id).collect();
        assert_eq!(ids, wired);
        assert_eq!(providers()[0].name, "Anthropic");
        assert_eq!(
            providers()[0].credential_kinds,
            vec![CredentialKind::ApiKey]
        );
    }

    #[test]
    fn openai_codex_is_openai_models_billed_as_a_login() {
        let mut api = api();
        let catalog = snapshot(&api, "d").unwrap();
        let entry = &catalog.providers["openai-codex"];
        assert_eq!(entry.name, "ChatGPT");
        assert_eq!(entry.doc.as_deref(), Some("https://chatgpt.com"));
        for id in CHATGPT_MODELS {
            assert!(entry.models.contains_key(*id), "{id}");
            assert!(
                entry.models[*id].cost.is_none(),
                "{id} kept a per-token price"
            );
        }
        api["openai"]["models"]
            .as_object_mut()
            .unwrap()
            .remove("gpt-6-sol");
        let err = snapshot(&api, "d").unwrap_err();
        assert!(
            err.contains("gpt-6-sol"),
            "a missing openai id must fail the sync: {err}"
        );
    }

    #[test]
    fn a_snapshot_reads_an_effort_option_and_ignores_toggle_and_budget() {
        let mut api = api();
        api["anthropic"]["models"]["plain"]["reasoning_options"] = json!([
            {"type": "toggle"},
            {"type": "budget_tokens", "min": 1024, "max": 32000},
            {"type": "effort", "values": ["low", "medium", "high"]},
        ]);
        let catalog = snapshot(&api, "d").unwrap();
        assert_eq!(
            catalog.providers["anthropic"].models["plain"].efforts,
            ["low", "medium", "high"]
        );
        assert_eq!(
            catalog.providers["openai"].models["plain"].efforts,
            [] as [String; 0]
        );
    }

    #[test]
    fn openai_codex_inherits_openai_efforts() {
        let mut api = api();
        api["openai"]["models"]["gpt-6-sol"]["reasoning_options"] = json!([
            {"type": "effort", "values": ["none", "low", "medium", "high"]}
        ]);
        let catalog = snapshot(&api, "d").unwrap();
        assert_eq!(
            catalog.providers["openai-codex"].models["gpt-6-sol"].efforts,
            ["none", "low", "medium", "high"]
        );
    }

    /// An OpenAI model with efforts and a price that the bundled ChatGPT list
    /// does not name, as a model ChatGPT added after the last sync would be.
    fn openai_model_chatgpt_has_not_listed() -> (&'static str, &'static Model) {
        bundled().providers["openai"]
            .models
            .iter()
            .find(|(id, model)| {
                !CHATGPT_MODELS.contains(&id.as_str())
                    && !model.efforts.is_empty()
                    && model.cost.is_some()
            })
            .map(|(id, model)| (id.as_str(), model))
            .expect("the snapshot has an unlisted OpenAI model with efforts and a price")
    }

    #[test]
    fn a_chatgpt_id_the_list_lacks_is_read_from_openai_without_its_price() {
        let (id, openai) = openai_model_chatgpt_has_not_listed();
        let chatgpt = model_of("openai-codex", id).expect("read from openai");
        assert_eq!(chatgpt.efforts, openai.efforts);
        assert_eq!(chatgpt.name, openai.name);
        assert!(
            chatgpt.cost.is_none(),
            "a subscription has no per-token price"
        );
        assert_eq!(efforts(&format!("openai-codex/{id}")), openai.efforts);
        let model = format!("openai-codex/{id}");
        assert!(crate::pricing::listed_price(&model, &HashMap::new()).is_none());

        let listed = catalog_models("openai-codex", &HashMap::new(), Some(&[id.to_string()]));
        assert!(listed[0].metadata_known);
        assert!(listed[0].cost.is_none());
        assert_eq!(listed[0].efforts.as_ref(), Some(&openai.efforts));
    }

    #[test]
    fn only_chatgpt_borrows_another_providers_models() {
        let (id, _) = openai_model_chatgpt_has_not_listed();
        assert!(model_of("openai-codex", "no-such-model").is_none());
        assert!(model_of("anthropic", id).is_none());
    }

    #[test]
    fn efforts_lists_a_known_model_and_is_empty_for_an_unknown() {
        let known = catalog()
            .providers
            .iter()
            .find_map(|(provider, entry)| {
                entry.models.iter().find_map(|(id, model)| {
                    (!model.efforts.is_empty())
                        .then(|| (format!("{provider}/{id}"), model.efforts.clone()))
                })
            })
            .expect("the snapshot has at least one model with an effort list");
        assert_eq!(efforts(&known.0), known.1);
        assert_eq!(efforts("nope/nope"), [] as [String; 0]);
        assert_eq!(efforts("bare"), [] as [String; 0]);
    }

    #[test]
    fn the_default_effort_is_high_where_it_is_offered_and_absent_elsewhere() {
        let with_high = catalog()
            .providers
            .iter()
            .find_map(|(provider, entry)| {
                entry.models.iter().find_map(|(id, model)| {
                    model
                        .efforts
                        .iter()
                        .any(|one| one == "high")
                        .then(|| format!("{provider}/{id}"))
                })
            })
            .expect("the snapshot has a model that offers high");
        assert_eq!(
            default_effort(&efforts(&with_high)).as_deref(),
            Some("high")
        );
        let reply = effort_choices_with_default(efforts(&with_high));
        assert_eq!(reply.default_id.as_deref(), Some("high"));
        assert!(reply.choices.iter().any(|one| one.id == "high"));
        assert_eq!(default_effort(&efforts("nope/nope")), None);
        assert_eq!(
            effort_choices_with_default(efforts("nope/nope")).choices,
            [] as [ConfigChoice; 0]
        );
    }

    #[test]
    fn oauth_does_not_change_the_provider_group_name() {
        let mut keys = HashMap::new();
        keys.insert(
            "openai-codex".to_string(),
            ProviderAuth::ApiKey("ignored".into()),
        );
        let listed = choices(&keys, &HashMap::new(), &HashMap::new(), &HashMap::new());
        assert!(
            listed
                .iter()
                .all(|model| model.id.starts_with("openai-codex/"))
        );
        assert_eq!(listed[0].group.as_deref(), Some("ChatGPT"));
    }

    #[test]
    fn every_discovered_list_replaces_the_bundle_and_unknown_ids_stay_available() {
        for provider in [
            "github-copilot",
            "anthropic",
            "openai",
            "openrouter",
            "google",
            "groq",
            "deepseek",
            "mistral",
        ] {
            let keys = HashMap::from([(provider.into(), ProviderAuth::ApiKey("test".into()))]);
            let account = HashMap::from([(provider.into(), vec!["new-coder".into()])]);
            let choices = choices(&keys, &HashMap::new(), &account, &HashMap::new());
            assert_eq!(choices.len(), 1);
            assert_eq!(choices[0].id, format!("{provider}/new-coder"));
            let models = catalog_models(provider, &HashMap::new(), Some(&["new-coder".into()]));
            assert_eq!(models.len(), 1);
            assert!(!models[0].metadata_known);
            assert_eq!(models[0].reasoning, None);
            assert_eq!(models[0].output_limit, None);
            assert_eq!(
                catalog_models(provider, &HashMap::new(), Some(&[])),
                [] as [CatalogModel; 0]
            );
        }
    }

    #[test]
    fn metadata_joins_only_exact_provider_and_model_ids() {
        let (id, model) = bundled().providers["anthropic"]
            .models
            .iter()
            .next()
            .unwrap();
        let exact = catalog_models("anthropic", &HashMap::new(), Some(std::slice::from_ref(id)));
        assert!(exact[0].metadata_known);
        assert_eq!(exact[0].output_limit, Some(model.limit.output));
        assert_eq!(exact[0].efforts.as_ref(), Some(&model.efforts));
        assert_eq!(
            exact[0].cost.as_ref().map(|cost| cost.input),
            model.cost.as_ref().map(|cost| cost.input)
        );
        let other = catalog_models(
            "openrouter",
            &HashMap::new(),
            Some(std::slice::from_ref(id)),
        );
        assert!(!other[0].metadata_known);
        assert_eq!(other[0].output_limit, None);
    }
}
