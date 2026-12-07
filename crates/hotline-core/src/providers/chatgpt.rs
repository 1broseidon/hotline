//! ChatGPT's model list, read from the same endpoint the Codex CLI reads, and
//! the login's live token for the requests Rig does not build. Rig signs in
//! and refreshes the token, through the login's shared authenticator
//! ([`super::rig_login`]).

use super::discovery::{self, DiscoveryHttp, ListedModel};
use crate::models::Said;
use bytes::Bytes;
use rig::http_client::HttpClientExt;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

pub(crate) mod socket;
pub(crate) mod transport;

const MODELS_URL: &str = "https://chatgpt.com/backend-api/codex/models";

/// The header the Codex CLI names a request's model and speed tier in
/// (`X_CODEX_ROUTING_HINT_HEADER` in openai/codex `codex-rs/core/src/client.rs`).
pub(crate) const ROUTING_HINT: &str = "x-codex-routing-hint";

/// The backend leaves out any model newer than the client that asks, so a
/// listing asks as the Codex CLI installed on the desk, which the person
/// keeps current, and as this release when there is none or it is older.
const CLIENT_VERSION_FLOOR: &str = "0.159.0";

/// How long `codex --version` may take before the floor is used instead.
const VERSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// A live ChatGPT sign-in: the access token and the account it belongs to.
pub(crate) struct AuthRecord {
    pub(crate) access_token: Option<String>,
    pub(crate) account_id: Option<String>,
}

#[derive(Deserialize)]
struct Listing {
    models: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    slug: String,
    display_name: Option<String>,
    visibility: Option<String>,
    supported_in_api: Option<bool>,
    context_window: Option<u64>,
    /// The levels this model takes. The listing's `default_reasoning_level`
    /// is not read: a teammate with no effort stored starts at the desk's
    /// own default (`models::DEFAULT_EFFORT`).
    supported_reasoning_levels: Option<Vec<Level>>,
    /// The speed tiers this model runs at besides Standard. The listing's
    /// `additional_speed_tiers` (`fast`) is not read: Codex marks it
    /// deprecated for this field, whose ids are what a request sends.
    service_tiers: Option<Vec<Tier>>,
}

#[derive(Deserialize)]
struct Level {
    effort: Option<String>,
}

#[derive(Deserialize)]
struct Tier {
    id: Option<String>,
}

/// A model's tiers as the desk keeps them: each once, in the listing's
/// order, and only those [`discovery::effort_id_ok`] lets through.
fn tiers(listed: Option<Vec<Tier>>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for id in listed.into_iter().flatten().filter_map(|tier| tier.id) {
        if discovery::effort_id_ok(&id) && !kept.contains(&id) {
            kept.push(id);
        }
    }
    kept
}

/// Levels ChatGPT lists that only its Codex harness can use, which Hotline
/// Agent neither offers nor sends. `ultra` ("maximum reasoning with automatic
/// task delegation") is Codex handing work to subagents, not a level the
/// model takes: a Hotline Agent request carrying it was rejected by ChatGPT
/// (checked on a desk, 2026-11-17). The kept listing still records it, and
/// the vault drops it as the listing is read ([`offered_by_hotline`]), so a
/// level added here leaves every picker and request without waiting for a
/// refresh.
const HARNESS_ONLY_EFFORTS: &[&str] = &["ultra"];

/// Whether Hotline Agent offers and sends a level a listing names.
pub(crate) fn offered_by_hotline(level: &str) -> bool {
    !HARNESS_ONLY_EFFORTS.contains(&level)
}

/// A model's levels as the desk keeps them: least first, each once, and only
/// those [`discovery::effort_id_ok`] lets through, so one odd level never
/// costs the whole listing.
fn efforts(levels: Option<Vec<Level>>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for effort in levels
        .into_iter()
        .flatten()
        .filter_map(|level| level.effort)
    {
        if discovery::effort_id_ok(&effort) && !kept.contains(&effort) {
            kept.push(effort);
        }
    }
    crate::models::least_first(kept)
}

pub(crate) async fn list_models(token_dir: &Path) -> Result<Vec<ListedModel>, String> {
    let version = client_version(installed_codex_version().await.as_deref());
    list_models_at(token_dir, MODELS_URL, &version).await
}

/// The version a listing asks as: the installed Codex when it is newer than
/// the floor, the floor otherwise.
fn client_version(installed: Option<&str>) -> String {
    installed
        .and_then(release)
        .filter(|found| Some(*found) > release(CLIENT_VERSION_FLOOR))
        .map_or_else(
            || CLIENT_VERSION_FLOOR.to_string(),
            |(major, minor, patch)| format!("{major}.{minor}.{patch}"),
        )
}

/// `major.minor.patch` out of `codex --version`'s line (`codex-cli 0.159.0`),
/// a pre-release suffix dropped.
fn release(line: &str) -> Option<(u64, u64, u64)> {
    let word = line.split_whitespace().last()?.trim_start_matches('v');
    let core = word.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let found = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(found)
}

/// What `codex --version` says, when Codex is on PATH and answers in time.
async fn installed_codex_version() -> Option<String> {
    let codex = crate::driver::acp::registry::which("codex")?;
    let mut command = crate::process::command(codex);
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(VERSION_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub(crate) async fn list_models_at(
    token_dir: &Path,
    url: &str,
    version: &str,
) -> Result<Vec<ListedModel>, String> {
    let record = refreshed_auth(token_dir).await?;
    let token = record.access_token.ok_or("ChatGPT sign-in required.")?;

    let mut request = http::Request::get(format!("{url}?client_version={version}"))
        .header(http::header::AUTHORIZATION, format!("Bearer {token}"))
        .header("originator", "codex_cli_rs");
    if let Some(account_id) = record.account_id.filter(|id| !id.is_empty()) {
        request = request.header("ChatGPT-Account-Id", account_id);
    }
    let request = request
        .body(Bytes::new())
        .map_err(|_| discovery::failed())?;
    let body = discovery::fetch(DiscoveryHttp::new()?.send::<Bytes, Vec<u8>>(request)).await?;
    listing(&body)
}

/// What a session's ChatGPT requests share from one turn to the next, and
/// the keys they route their prompt cache by.
#[derive(Clone, Debug)]
pub(crate) struct Link {
    /// The `session-id` header the session's requests carry: the session's
    /// own key, or a helper's parent's ([`Link::for_session`]).
    pub(crate) route: String,
    /// The `prompt_cache_key` the session's requests carry.
    pub(crate) key: String,
    /// The session's WebSocket, shared by its turns.
    pub(crate) socket: Arc<socket::Socket>,
}

/// The switch for what a helper routes by ([`Link::for_session`]): unset, or
/// `own`, its own session id and cache key; `parent`, its parent's for both;
/// `route`, its parent's `session-id` with its own cache key. Read when a
/// helper's turn starts.
pub(crate) const HELPER_ROUTE_SWITCH: &str = "HOTLINE_CHATGPT_HELPER_ROUTE";

/// What a helper routes its ChatGPT requests by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HelperRoute {
    /// Its own session id and cache key, as any session.
    Own,
    /// Its parent's session id and cache key.
    Parent,
    /// Its parent's session id, its own cache key.
    ParentRouteOwnKey,
}

impl HelperRoute {
    /// The route [`HELPER_ROUTE_SWITCH`] names now.
    pub(crate) fn from_env() -> Self {
        Self::from_switch(std::env::var(HELPER_ROUTE_SWITCH).ok().as_deref())
    }

    fn from_switch(value: Option<&str>) -> Self {
        match value
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("parent") => Self::Parent,
            Some("route") => Self::ParentRouteOwnKey,
            _ => Self::Own,
        }
    }
}

impl Link {
    /// A session that routes by its own key alone, on a connection of its
    /// own.
    pub(crate) fn new(key: impl Into<String>) -> Self {
        let key = key.into();
        Self {
            route: key.clone(),
            key,
            socket: Arc::default(),
        }
    }

    /// This link with its requests over HTTP alone: for tests of the HTTP
    /// route.
    #[cfg(test)]
    pub(crate) fn over_http(mut self) -> Self {
        self.socket = Arc::new(socket::Socket::http_only());
        self
    }

    /// The link of a session whose key is `own`, started by the session
    /// whose route is `parent` when it is a helper.
    ///
    /// A helper routes by its own session by default. Sharing the parent's
    /// `session-id` and `prompt_cache_key` (as opencode's children do) was
    /// measured live on 2026-12-07: a parent and three helpers sent up to 76
    /// requests a minute under one key, ChatGPT spread the overflow to
    /// servers without the cache, and the parent fell to 0-85% cached and
    /// the helpers to 29-75%, against 82-94% for helpers with keys of their
    /// own. [`HELPER_ROUTE_SWITCH`] keeps the shared routes for comparison.
    ///
    /// Its requests stream over `socket`, the session's connection.
    pub(crate) fn for_session(
        own: &str,
        parent: Option<&str>,
        socket: Arc<socket::Socket>,
        route: HelperRoute,
    ) -> Self {
        Self {
            socket,
            ..Self::helper(own, parent, route)
        }
    }

    fn helper(own: &str, parent: Option<&str>, route: HelperRoute) -> Self {
        match (parent, route) {
            (None, _) | (_, HelperRoute::Own) => Self::new(own),
            (Some(parent), HelperRoute::Parent) => Self {
                route: parent.to_string(),
                key: parent.to_string(),
                socket: Arc::default(),
            },
            (Some(parent), HelperRoute::ParentRouteOwnKey) => Self {
                route: parent.to_string(),
                key: own.to_string(),
                socket: Arc::default(),
            },
        }
    }
}

/// `model` on the ChatGPT login in `token_dir`. Rig's ChatGPT dialect writes
/// the request; the transport signs it with the login's live token and
/// account as it goes. At a speed tier each request also carries the
/// routing hint the Codex CLI sends with one (`x-codex-routing-hint`, see
/// `SPEEDS` in `driver/rig/build.rs`); Codex sends the
/// hint with the model alone at Standard, which Hotline leaves out, so a
/// Standard request is the one it always was.
///
/// Built once per turn: the turn's routing token ([`transport`]) lives in
/// what this returns and dies with it. `link` is what the session's turns
/// share; without one (a single answer) requests route by their own key.
pub(crate) fn model(
    token_dir: &Path,
    model: &str,
    tier: Option<&str>,
    link: Option<&Link>,
) -> Result<rig::DynModel<rig::operation::Completion>, String> {
    let mut outgoing =
        super::outgoing::Outgoing::signed(super::rig_login::chatgpt(token_dir), body)?
            .requiring_account();
    if let Some(tier) = tier {
        let hint = http::HeaderValue::from_str(&format!("model={model};tier={tier}"))
            .map_err(|_| format!("{tier} is not a speed tier a request can carry."))?;
        outgoing = outgoing.with_header(ROUTING_HINT, hint);
    }
    let config =
        rig::providers::openai::OpenAIConfig::with_key(&rig::providers::chatgpt::DIALECT, "");
    // A signed request's connection goes to ChatGPT alone; a fixture's
    // origin, on this computer, exists only in a test build.
    let origins = socket::Origins::ChatGpt;
    #[cfg(feature = "test-support")]
    let (config, origins) = match crate::provider_fixture::origin(&token_dir.to_string_lossy()) {
        Some(origin) => (config.with_base_url(origin), socket::Origins::Loopback),
        None => (config, origins),
    };
    let transport = transport::Transport::new(
        outgoing,
        link.map(|link| link.route.as_str()),
        link.map(|link| link.socket.clone()),
        origins,
    )?;
    Ok(connect(config, transport, model))
}

/// A ChatGPT model on `transport`.
fn connect(
    config: rig::providers::openai::OpenAIConfig,
    transport: transport::Transport,
    model: &str,
) -> rig::DynModel<rig::operation::Completion> {
    config
        .with_auth(rig::providers::openai::wire::Auth::OptionalBearer)
        .connect(transport)
        .completion(model)
        .erase()
}

/// A ChatGPT model at `base_url` with no sign-in, its requests finished as
/// a signed one's are: for tests against a stub.
#[cfg(test)]
pub(crate) fn unsigned_model(
    base_url: &str,
    model: &str,
    link: Option<&Link>,
) -> rig::DynModel<rig::operation::Completion> {
    unsigned_model_on(
        base_url,
        model,
        link,
        super::outgoing::Outgoing::mended(body).unwrap(),
    )
}

/// [`unsigned_model`], its requests naming `accounts` in turn, the last one
/// from then on: a sign-in whose account changes part-way.
#[cfg(test)]
pub(crate) fn unsigned_model_as(
    base_url: &str,
    model: &str,
    link: Option<&Link>,
    accounts: &[&'static str],
) -> rig::DynModel<rig::operation::Completion> {
    unsigned_model_on(
        base_url,
        model,
        link,
        super::outgoing::Outgoing::mended(body)
            .unwrap()
            .with_accounts(accounts),
    )
}

/// [`unsigned_model`], its requests finished by `outgoing`.
#[cfg(test)]
pub(crate) fn unsigned_model_on(
    base_url: &str,
    model: &str,
    link: Option<&Link>,
    outgoing: super::outgoing::Outgoing,
) -> rig::DynModel<rig::operation::Completion> {
    let config =
        rig::providers::openai::OpenAIConfig::with_key(&rig::providers::chatgpt::DIALECT, "token")
            .with_base_url(base_url);
    let transport = transport::Transport::new(
        outgoing,
        link.map(|link| link.route.as_str()),
        link.map(|link| link.socket.clone()),
        socket::Origins::Loopback,
    )
    .unwrap();
    connect(config, transport, model)
}

/// A ChatGPT request's body on its way out: [`codex_shaped`], and with the
/// cache lifetime [`CACHE_TTL_SWITCH`] asks for.
fn body(body: Bytes) -> Bytes {
    with_cache_ttl(
        cache_ttl(std::env::var(CACHE_TTL_SWITCH).ok().as_deref()),
        codex_shaped(body),
    )
}

/// The switch for the cache lifetime a ChatGPT request asks for:
/// `30m` or `12h` sends `"prompt_cache_options": {"ttl": …}` as the Codex
/// CLI sends a turn's `prompt_cache_ttl` (`PromptCacheTtl` in openai/codex
/// `codex-rs/protocol/src/turn_input.rs`, sent by `build_responses_request`
/// in `codex-rs/core/src/client.rs`). Unset, or anything else, sends nothing,
/// which is the Codex CLI's own default: the backend may refuse the field for
/// a model, and only a live request can say which. Read on every request.
pub(crate) const CACHE_TTL_SWITCH: &str = "HOTLINE_CHATGPT_CACHE_TTL";

/// The lifetime the switch, set to `setting` or unset, asks for.
fn cache_ttl(setting: Option<&str>) -> Option<&'static str> {
    match setting
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("30m") => Some("30m"),
        Some("12h") => Some("12h"),
        _ => None,
    }
}

/// `body` asking for `ttl` (`prompt_cache_options`, right after its
/// `prompt_cache_key`, where Codex puts it). A body that is not a JSON
/// object, or no `ttl`, passes as it came.
fn with_cache_ttl(ttl: Option<&str>, body: Bytes) -> Bytes {
    let Some(ttl) = ttl else {
        return body;
    };
    let Ok(Value::Object(request)) = serde_json::from_slice::<Value>(&body) else {
        return body;
    };
    let options = serde_json::json!({"ttl": ttl});
    let mut shaped = serde_json::Map::with_capacity(request.len() + 1);
    let mut placed = false;
    for (key, value) in request {
        if key == "prompt_cache_options" {
            continue;
        }
        let after = key == "prompt_cache_key";
        shaped.insert(key, value);
        if after {
            shaped.insert("prompt_cache_options".into(), options.clone());
            placed = true;
        }
    }
    if !placed {
        shaped.insert("prompt_cache_options".into(), options);
    }
    serde_json::to_vec(&shaped).map_or(body, Bytes::from)
}

/// The switch for [`codex_shape`]. Every ChatGPT request is shaped like the
/// Codex CLI's unless this is `0`, `off`, `false` or `no`, which sends the
/// body exactly as Rig wrote it. Read on every request, so a desk started
/// with it set needs no rebuild.
pub(crate) const CODEX_SHAPE_SWITCH: &str = "HOTLINE_CHATGPT_CODEX_SHAPE";

/// Whether the switch, set to `setting` or unset, leaves [`codex_shape`] on.
fn codex_shape_on(setting: Option<&str>) -> bool {
    !setting.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        )
    })
}

/// A ChatGPT request's body on its way out: [`codex_shape`]d unless
/// [`CODEX_SHAPE_SWITCH`] turns it off.
fn codex_shaped(body: Bytes) -> Bytes {
    shaped_when(
        codex_shape_on(std::env::var(CODEX_SHAPE_SWITCH).ok().as_deref()),
        body,
    )
}

fn shaped_when(on: bool, body: Bytes) -> Bytes {
    if on { codex_shape(body) } else { body }
}

/// The id prefix the Codex CLI gives each Responses input item type
/// (`ResponseItem::id_prefix` in openai/codex
/// `codex-rs/protocol/src/models.rs`, its serde names snake_case). A type
/// not here is one Codex gives no id, and gets none.
const ID_PREFIXES: &[(&str, &str)] = &[
    ("message", "msg"),
    ("agent_message", "amsg"),
    ("reasoning", "rs"),
    ("local_shell_call", "lsh"),
    ("function_call", "fc"),
    ("tool_search_call", "tsc"),
    ("function_call_output", "fco"),
    ("custom_tool_call", "ctc"),
    ("custom_tool_call_output", "ctco"),
    ("tool_search_output", "tso"),
    ("web_search_call", "ws"),
    ("image_generation_call", "ig"),
    ("compaction", "cmp"),
    ("compaction_summary", "cmp"),
    ("context_compaction", "cmp"),
    ("additional_tools", "at"),
];

/// A Responses body shaped as the Codex CLI shapes its own, so the ChatGPT
/// backend can cache past the tools: Rig puts the preamble in a top-level
/// `instructions` field and sends user messages and tool results with no
/// id, and every request so far cached the tools and nothing after them.
///
/// - `instructions` leaves the top level and comes first in `input` as the
///   developer message Codex sends its base instructions as
///   (`build_responses_request` in openai/codex `codex-rs/core/src/client.rs`),
///   id'd the way Codex ids it: `msg_` and a v5 uuid of the text, in a
///   namespace that is the v5 uuid of the conversation (Codex's thread id,
///   here the `prompt_cache_key`). Empty instructions send none, as Codex.
/// - Every input item of a type Codex ids that has no id gets one: the
///   type's prefix and a v5 uuid of its position and its JSON in the same
///   namespace. An item keeps its place and its bytes from one request of a
///   conversation to the next, so its id never changes. Ids the backend
///   gave (`rs_…`, `fc_…`, `msg_…`) are kept.
///
/// A body with no `prompt_cache_key`, no `input` array, a non-string
/// `instructions`, or that is not JSON passes as it came.
pub(crate) fn codex_shape(body: Bytes) -> Bytes {
    let Ok(Value::Object(mut request)) = serde_json::from_slice::<Value>(&body) else {
        return body;
    };
    let Some(key) = request.get("prompt_cache_key").and_then(Value::as_str) else {
        return body;
    };
    let conversation = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, key.as_bytes());
    let instructions = match request.get("instructions") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => return body,
    };
    let Some(Value::Array(input)) = request.get_mut("input") else {
        return body;
    };
    let mut shaped = Vec::with_capacity(input.len() + 1);
    if let Some(text) = instructions.filter(|text| !text.is_empty()) {
        shaped.push(developer_message(&conversation, text));
    }
    for item in input.drain(..) {
        let position = shaped.len();
        shaped.push(with_id(&conversation, position, item));
    }
    *input = shaped;
    request.shift_remove("instructions");
    serde_json::to_vec(&request).map_or(body, Bytes::from)
}

/// `instructions` as the item the Codex CLI sends its base instructions as:
/// `BaseInstructionsFragment` made a message, with the content kind Codex
/// passes through on it by default (`content_item_kinds` is a stable
/// feature, on by default, and a ChatGPT sign-in keeps the passthrough).
fn developer_message(conversation: &uuid::Uuid, text: String) -> Value {
    let id = format!("msg_{}", uuid::Uuid::new_v5(conversation, text.as_bytes()));
    serde_json::json!({
        "type": "message",
        "id": id,
        "role": "developer",
        "content": [{"type": "input_text", "text": text}],
        "internal_chat_message_metadata_passthrough": {
            "content_item_kinds": ["model.base_instructions"]
        }
    })
}

/// `item` with an id right after its `type` when it has none and Codex
/// would give its type one; otherwise as it came.
fn with_id(conversation: &uuid::Uuid, position: usize, item: Value) -> Value {
    let Value::Object(fields) = item else {
        return item;
    };
    let has_id = fields
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    let prefix = fields.get("type").and_then(Value::as_str).and_then(|kind| {
        ID_PREFIXES
            .iter()
            .find(|(named, _)| *named == kind)
            .map(|(_, prefix)| *prefix)
    });
    let (false, Some(prefix)) = (has_id, prefix) else {
        return Value::Object(fields);
    };
    let mut seen = fields.clone();
    seen.shift_remove("id");
    let name = format!("{position}:{}", Value::Object(seen));
    let id = format!(
        "{prefix}_{}",
        uuid::Uuid::new_v5(conversation, name.as_bytes())
    );
    let mut shaped = serde_json::Map::with_capacity(fields.len() + 1);
    for (key, value) in fields {
        if key == "id" {
            continue;
        }
        let typed = key == "type";
        shaped.insert(key, value);
        if typed {
            shaped.insert("id".into(), Value::String(id.clone()));
        }
    }
    Value::Object(shaped)
}

/// The login's live token, refreshed first when it has expired. With no
/// sign-in in the record this fails, naming the sign-in, and never starts
/// one. A keychain that would not give the record up says so instead:
/// signing in again would meet the same keychain.
pub(crate) async fn refreshed_auth(token_dir: &Path) -> Result<AuthRecord, String> {
    let context = super::rig_login::chatgpt(token_dir)
        .auth_context(&super::rig_login::http())
        .await
        .map_err(|error| match error {
            rig::providers::chatgpt::auth::AuthError::Store(_) => error.to_string(),
            _ => "The ChatGPT sign-in could not be refreshed. Sign in again.".to_string(),
        })?;
    let token = context.api_key.expose();
    if token.trim().is_empty() {
        return Err("ChatGPT sign-in required. Sign in again under Settings → Providers.".into());
    }
    Ok(AuthRecord {
        access_token: Some(token.to_string()),
        account_id: context.account_id,
    })
}

/// The models a ChatGPT sign-in offers: listed ones only, since the backend
/// also returns hidden models the Codex picker never shows.
fn listing(body: &[u8]) -> Result<Vec<ListedModel>, String> {
    let listed: Listing = serde_json::from_slice(body).map_err(|_| discovery::failed())?;
    let models = listed
        .models
        .into_iter()
        .filter(|entry| {
            entry
                .visibility
                .as_deref()
                .is_none_or(|seen| seen == "list")
        })
        .filter(|entry| entry.supported_in_api != Some(false))
        .map(|entry| {
            let model = ListedModel {
                id: entry.slug,
                name: entry.display_name,
                context_limit: entry.context_window,
                output_limit: None,
                efforts: efforts(entry.supported_reasoning_levels),
                tiers: tiers(entry.service_tiers),
            };
            (model, Said::Nothing)
        })
        .collect();
    discovery::finish("openai-codex", models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, routing::get};
    use serde_json::json;

    #[test]
    fn only_listed_api_models_are_offered_with_their_names_and_windows() {
        let body = json!({"models": [
            {"slug": "gpt-6-sol", "display_name": "GPT-6-Sol", "visibility": "list",
             "supported_in_api": true, "context_window": 272_000, "shell_type": "unified_exec"},
            {"slug": "gpt-reserve", "visibility": "hide", "supported_in_api": true},
            {"slug": "app-only", "visibility": "list", "supported_in_api": false},
            {"slug": "gpt-5.5", "visibility": "list"},
        ]})
        .to_string();
        let models = listing(body.as_bytes()).unwrap();
        assert_eq!(
            models,
            [
                ListedModel {
                    id: "gpt-5.5".into(),
                    name: None,
                    context_limit: None,
                    output_limit: None,
                    efforts: Vec::new(),
                    tiers: Vec::new(),
                },
                ListedModel {
                    id: "gpt-6-sol".into(),
                    name: Some("GPT-6-Sol".into()),
                    context_limit: Some(272_000),
                    output_limit: None,
                    efforts: Vec::new(),
                    tiers: Vec::new(),
                },
            ]
        );
        assert!(listing(b"<html>").is_err());
    }

    /// Each model keeps the levels ChatGPT lists for it, least first, the
    /// listing's own default not taken. An entry the shape of the live
    /// listing (the Codex CLI's cached copy of the same endpoint).
    #[test]
    fn each_listed_model_keeps_its_own_effort_levels_least_first() {
        let level = |effort: &str| json!({"effort": effort, "description": "…"});
        let body = json!({"models": [
            {"slug": "gpt-6.2-sol", "display_name": "GPT-6.2-Sol", "visibility": "list",
             "supported_in_api": true, "context_window": 500_000,
             "default_reasoning_level": "low",
             "supported_reasoning_levels": [level("low"), level("medium"), level("high"),
                 level("xhigh"), level("max"), level("ultra")],
             "supports_reasoning_effort_updates": true},
            // Most first, a level twice, and one no picker could show.
            {"slug": "gpt-shuffled", "visibility": "list",
             "supported_reasoning_levels": [level("high"), level("low"), level("high"),
                 level("Bad Level\n"), {"description": "no effort"}]},
            {"slug": "gpt-unsaid", "visibility": "list"},
            {"slug": "gpt-null", "visibility": "list", "supported_reasoning_levels": null},
        ]})
        .to_string();
        let levels: Vec<(String, Vec<String>)> = listing(body.as_bytes())
            .unwrap()
            .into_iter()
            .map(|model| (model.id, model.efforts))
            .collect();
        let owned = |ids: &[&str]| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            levels,
            [
                (
                    "gpt-6.2-sol".into(),
                    owned(&["low", "medium", "high", "xhigh", "max", "ultra"])
                ),
                ("gpt-null".into(), Vec::new()),
                ("gpt-shuffled".into(), owned(&["low", "high"])),
                ("gpt-unsaid".into(), Vec::new()),
            ]
        );
    }

    /// Each model keeps the speed tiers ChatGPT lists for it, by the ids a
    /// request sends, in the listing's order: Fast and Ultrafast on one,
    /// Fast alone on another, none on a model that lists none or an empty
    /// list. `additional_speed_tiers` is not what is kept. Entries the shape
    /// of the live listing (the Codex CLI's cached copy of the endpoint).
    #[test]
    fn each_listed_model_keeps_its_own_speed_tiers() {
        let fast = || json!({"id": "priority", "name": "Fast", "description": "2x speed, increased usage"});
        let ultrafast = json!({"id": "ultrafast", "name": "Ultrafast",
            "description": "The fastest available responses for latency-sensitive work."});
        let body = json!({"models": [
            {"slug": "gpt-6.2-sol", "visibility": "list",
             "service_tiers": [fast(), ultrafast], "additional_speed_tiers": ["fast", "ultrafast"]},
            {"slug": "gpt-6-sol", "visibility": "list",
             "service_tiers": [fast()], "additional_speed_tiers": ["fast"]},
            {"slug": "gpt-daybreak-blue-latest", "visibility": "list",
             "service_tiers": [], "additional_speed_tiers": []},
            // Said only the old way, a tier twice, and ids no request could carry.
            {"slug": "gpt-odd", "visibility": "list", "additional_speed_tiers": ["fast"],
             "service_tiers": [fast(), fast(), {"id": "Priority Now\n"}, {"name": "no id"}]},
            {"slug": "gpt-unsaid", "visibility": "list"},
        ]})
        .to_string();
        let tiers: Vec<(String, Vec<String>)> = listing(body.as_bytes())
            .unwrap()
            .into_iter()
            .map(|model| (model.id, model.tiers))
            .collect();
        let owned = |ids: &[&str]| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            tiers,
            [
                ("gpt-6-sol".into(), owned(&["priority"])),
                ("gpt-6.2-sol".into(), owned(&["priority", "ultrafast"])),
                ("gpt-daybreak-blue-latest".into(), Vec::new()),
                ("gpt-odd".into(), owned(&["priority"])),
                ("gpt-unsaid".into(), Vec::new()),
            ]
        );
    }

    #[test]
    fn a_listing_asks_as_the_installed_codex_when_it_is_newer_than_the_floor() {
        assert_eq!(client_version(Some("codex-cli 9.1.0")), "9.1.0");
        assert_eq!(client_version(Some("codex-cli 9.2.0-alpha.3")), "9.2.0");
        assert_eq!(
            client_version(Some("codex-cli 0.1.0")),
            CLIENT_VERSION_FLOOR
        );
        assert_eq!(client_version(Some("not a version")), CLIENT_VERSION_FLOOR);
        assert_eq!(client_version(Some("codex-cli 1.2")), CLIENT_VERSION_FLOOR);
        assert_eq!(client_version(None), CLIENT_VERSION_FLOOR);
    }

    #[tokio::test]
    async fn a_listing_sends_the_sign_in_account_and_client_version() {
        let dir = std::env::temp_dir().join(format!("hotline-chatgpt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let far = chrono::Utc::now().timestamp() + 3600;
        std::fs::write(
            dir.join("auth.json"),
            json!({"access_token": "chatgpt-access", "refresh_token": "r",
                   "expires_at": far, "account_id": "acct-1"})
            .to_string(),
        )
        .unwrap();
        let app = Router::new().route(
            "/models",
            get(
                |headers: http::HeaderMap, query: axum::extract::RawQuery| async move {
                    assert_eq!(headers["authorization"], "Bearer chatgpt-access");
                    assert_eq!(headers["chatgpt-account-id"], "acct-1");
                    assert_eq!(query.0.as_deref(), Some("client_version=0.161.2"));
                    (
                        [("content-type", "application/json")],
                        json!({"models": [{"slug": "gpt-6-luna", "visibility": "list"}]})
                            .to_string(),
                    )
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/models", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let models = list_models_at(&dir, &url, "0.161.2").await;
        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            models
                .unwrap()
                .into_iter()
                .map(|m| m.id)
                .collect::<Vec<_>>(),
            ["gpt-6-luna"]
        );
    }

    const LEAD: &str =
        "You are ChatGPT, a helpful AI assistant.\n\nYou are Ada, a teammate in Hotline.";

    /// A body the shape Rig writes for a ChatGPT sign-in (as recorded off a
    /// desk), its input `input`.
    fn rig_body(key: &str, input: &[Value]) -> Bytes {
        Bytes::from(
            json!({"model": "gpt-5.4", "instructions": LEAD,
                "tools": [{"type": "function", "name": "read", "parameters": {"type": "object"}}],
                "prompt_cache_key": key, "reasoning": {"effort": "medium"}, "stream": true,
                "store": false, "include": ["reasoning.encrypted_content"], "input": input})
            .to_string(),
        )
    }

    fn user(text: &str) -> Value {
        json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]})
    }

    /// One tool round's worth of history after `user`: the backend's
    /// reasoning and call, with their ids, and Rig's id-less tool result.
    fn round(text: &str) -> Vec<Value> {
        vec![
            user(text),
            json!({"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "enc-rs_1"}),
            json!({"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "read",
                "arguments": "{\"path\":\"note.txt\"}", "status": "completed"}),
            json!({"type": "function_call_output", "call_id": "call_1", "output": "1|hello",
                "status": "completed"}),
        ]
    }

    fn shaped(body: Bytes) -> Value {
        serde_json::from_slice(&codex_shape(body)).unwrap()
    }

    /// The instructions leave the top level for a developer message first in
    /// `input`, the item Codex sends its base instructions as, with Codex's
    /// id for it; id-less items get Codex's prefix for their type; ids the
    /// backend gave are kept; the rest of the body is as Rig wrote it, in
    /// its order. The ids are pinned: one that moves invalidates every cache.
    #[test]
    fn instructions_become_a_developer_message_and_every_item_an_id() {
        let body = shaped(rig_body("conv-1", &round("Read note.txt.")));
        let keys: Vec<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "model",
                "tools",
                "prompt_cache_key",
                "reasoning",
                "stream",
                "store",
                "include",
                "input"
            ]
        );
        let input = body["input"].as_array().unwrap();
        assert_eq!(
            input[0],
            json!({"type": "message", "id": "msg_90b26b8c-5f63-567b-8ac9-5dac7a3605c9",
                "role": "developer", "content": [{"type": "input_text", "text": LEAD}],
                "internal_chat_message_metadata_passthrough":
                    {"content_item_kinds": ["model.base_instructions"]}})
        );
        assert_eq!(
            input[1].to_string(),
            json!({"type": "message", "id": "msg_5231ff5f-27d4-56da-9d21-81d009091154",
                "role": "user", "content": [{"type": "input_text", "text": "Read note.txt."}]})
            .to_string()
        );
        assert_eq!(input[2]["id"], "rs_1");
        assert_eq!(input[3]["id"], "fc_1");
        assert_eq!(
            input[4].to_string(),
            json!({"type": "function_call_output", "id": "fco_c1b01174-79d3-5339-970f-82fe391651fc",
                "call_id": "call_1", "output": "1|hello", "status": "completed"})
            .to_string()
        );
        assert_eq!(input.len(), 5);
    }

    /// The same item has the same id in every request of a conversation,
    /// and each request begins with the whole of the one before, byte for
    /// byte. The same words said twice are two items with two ids; another
    /// conversation's ids are its own.
    #[test]
    fn an_item_keeps_its_id_from_request_to_request() {
        let mut history = round("Read note.txt.");
        let first = shaped(rig_body("conv-1", &history[..1]));
        let second = shaped(rig_body("conv-1", &history));
        history.push(user("Again."));
        history.push(user("Again."));
        let third = shaped(rig_body("conv-1", &history));
        for (before, after) in [(&first, &second), (&second, &third)] {
            let (earlier, later) = (
                before["input"].as_array().unwrap(),
                after["input"].as_array().unwrap(),
            );
            for (index, item) in earlier.iter().enumerate() {
                assert_eq!(item.to_string(), later[index].to_string(), "item {index}");
            }
        }
        let ids: Vec<&str> = third["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids.len(), 7);
        assert!(ids[5].starts_with("msg_") && ids[6].starts_with("msg_"));
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");

        let other = shaped(rig_body("conv-2", &history));
        assert_ne!(other["input"][0]["id"], third["input"][0]["id"]);
        assert_ne!(other["input"][1]["id"], third["input"][1]["id"]);
        assert_eq!(other["input"][2]["id"], "rs_1");
    }

    /// The switch sends a cache lifetime only for `30m` and `12h`, right
    /// after the cache key, where Codex puts it; otherwise nothing.
    #[test]
    fn the_cache_lifetime_is_sent_only_when_asked() {
        for (setting, ttl) in [
            (Some("30m"), Some("30m")),
            (Some(" 12H "), Some("12h")),
            (Some("24h"), None),
            (Some(""), None),
            (None, None),
        ] {
            assert_eq!(cache_ttl(setting), ttl, "{setting:?}");
        }
        let body = rig_body("conv-1", &[user("Hi.")]);
        assert_eq!(with_cache_ttl(None, body.clone()), body);
        let asked: Value = serde_json::from_slice(&with_cache_ttl(Some("30m"), body)).unwrap();
        assert_eq!(asked["prompt_cache_options"], json!({"ttl": "30m"}));
        let keys: Vec<&str> = asked
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let at = keys
            .iter()
            .position(|key| *key == "prompt_cache_key")
            .unwrap();
        assert_eq!(keys[at + 1], "prompt_cache_options");
        let keyless = Bytes::from(json!({"input": []}).to_string());
        let asked: Value = serde_json::from_slice(&with_cache_ttl(Some("12h"), keyless)).unwrap();
        assert_eq!(asked["prompt_cache_options"]["ttl"], "12h");
        let odd = Bytes::from_static(b"not json");
        assert_eq!(with_cache_ttl(Some("30m"), odd.clone()), odd);
    }

    /// A helper routes by its own session unless the switch says otherwise;
    /// a session with no parent routes by its own key whatever it says.
    #[test]
    fn a_helper_routes_by_its_own_session_unless_switched() {
        let pair = |link: Link| (link.route, link.key);
        for route in [
            HelperRoute::Own,
            HelperRoute::Parent,
            HelperRoute::ParentRouteOwnKey,
        ] {
            assert_eq!(
                pair(Link::helper("own", None, route)),
                ("own".into(), "own".into())
            );
        }
        assert_eq!(
            pair(Link::helper("own", Some("parent"), HelperRoute::Own)),
            ("own".into(), "own".into())
        );
        assert_eq!(
            pair(Link::helper("own", Some("parent"), HelperRoute::Parent)),
            ("parent".into(), "parent".into())
        );
        assert_eq!(
            pair(Link::helper(
                "own",
                Some("parent"),
                HelperRoute::ParentRouteOwnKey
            )),
            ("parent".into(), "own".into())
        );
        assert_eq!(HelperRoute::from_switch(None), HelperRoute::Own);
        assert_eq!(
            HelperRoute::from_switch(Some(" Parent ")),
            HelperRoute::Parent
        );
        assert_eq!(
            HelperRoute::from_switch(Some("route")),
            HelperRoute::ParentRouteOwnKey
        );
        assert_eq!(HelperRoute::from_switch(Some("anything")), HelperRoute::Own);
    }

    /// With the switch off the body goes out byte for byte as Rig wrote it.
    /// Unset, or set to anything else, it is on.
    #[test]
    fn with_the_switch_off_the_body_is_untouched() {
        let body = rig_body("conv-1", &round("Read note.txt."));
        assert_eq!(shaped_when(false, body.clone()), body);
        assert_ne!(shaped_when(true, body.clone()), body);
        for off in ["0", "off", "OFF", "false", "no", " 0 "] {
            assert!(!codex_shape_on(Some(off)), "{off}");
        }
        for on in [None, Some("1"), Some("on"), Some("true"), Some("")] {
            assert!(codex_shape_on(on), "{on:?}");
        }
    }

    /// A body this was not written for passes byte for byte; empty
    /// instructions are dropped and send no message, as Codex sends none.
    #[test]
    fn a_body_it_does_not_know_passes_as_it_came() {
        let unknown = [
            Bytes::from_static(b"not json"),
            Bytes::from(json!({"instructions": LEAD, "input": [user("Hi.")]}).to_string()),
            Bytes::from(json!({"prompt_cache_key": "k", "input": "Hi."}).to_string()),
            Bytes::from(
                json!({"prompt_cache_key": "k", "instructions": ["no"],
                "input": [user("Hi.")]})
                .to_string(),
            ),
        ];
        for body in unknown {
            assert_eq!(codex_shape(body.clone()), body);
        }
        let empty = shaped(Bytes::from(
            json!({"prompt_cache_key": "k", "instructions": "", "input": [user("Hi.")]})
                .to_string(),
        ));
        assert!(empty.get("instructions").is_none());
        assert_eq!(empty["input"].as_array().unwrap().len(), 1);
        assert_eq!(empty["input"][0]["role"], "user");
        let unknown_type = json!({"type": "item_reference", "id": ""});
        assert_eq!(
            with_id(&uuid::Uuid::nil(), 0, unknown_type.clone()),
            unknown_type
        );
    }
}
