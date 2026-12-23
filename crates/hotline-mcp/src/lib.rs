//! Hotline as an MCP **client**: the servers the room knows, the grant a
//! teammate gets, and the live connections a session holds.
//!
//! Servers are defined once, under the room setting `mcpServers`, and
//! teammates reference them by id. That split is deliberate: a server is a
//! piece of infrastructure with a command in it, while which teammate may
//! use it is a question about that teammate. A granted tool is named
//! `{slug}__{remote}` from the server's human name, because a uuid is not
//! a namespace an agent can read; the ledger origin stays the id. An id
//! that no longer names a server is dropped rather than treated as an
//! error — deleting a server should not break every teammate that
//! referenced it — and the drop is recorded on the ledger so it is not
//! silent.
//!
//! A half-written entry in settings costs that one server, never every
//! teammate's tools. A server whose env is not a map of strings is refused
//! — a non-object env, or a value that is not a string, named on the
//! ledger — rather than started without those variables. OAuth HTTP is
//! connected only after an operator sign-in through the protected vault;
//! static-header HTTP is refused with a sentence saying why, not connected
//! with a dead credential. Bearer HTTP is process state the computer module
//! constructs, never a setting. A server that dies after it was attached is
//! the same honesty later: the next call that hits a dead transport marks
//! that origin's rows absent and says so once on the tape.
//!
//! A crate of its own so the client can be built and tested without the
//! core, and cannot reach the sessions, the drivers or the vault. The vault
//! stays in the core: what it keeps for a server reaches the client as
//! [`Vaulted`], values the core reads and hands in, with rmcp's
//! `CredentialStore` (which the vault implements) for the OAuth tokens and
//! saving a client registration as the one call back. It stands on
//! `hotline-contract`, `hotline-support`, `hotline-tools` (the capability
//! lease a tool checks) and `hotline-room` (the tool ledger and the
//! `mcpServers` setting's reading), and must never depend on `hotline-core`
//! or on Tauri. Hotline's own teammate tools, the other half of MCP, are a
//! server that calls into the live room, so they stay in the core's
//! `mcp::server`; the core re-exports this crate's items at `crate::mcp`.

mod oauth;
mod tool;

#[cfg(feature = "test-support")]
pub use oauth::test_support as oauth_test_support;
pub use oauth::{
    CALLBACK_CONTENT_SECURITY_POLICY, McpOAuthRegistration, McpOAuthService, OAuthVault,
    callback_page, connect_oauth, manager_for_server,
};
use tool::Watch;
pub use tool::{CallContent, CallError, CallImage, McpTool};

use hotline_contract::{McpPolicy, PolicyMode};
use hotline_room::mcp_servers::normalize_servers;
use hotline_tools::capability::CapabilityLease;
use reqwest::header::{AUTHORIZATION, HeaderName, HeaderValue};
use rmcp::ServiceExt;
use rmcp::model::{ClientCapabilities, ClientConfig, Implementation};
use rmcp::service::RunningService;
use rmcp::transport::auth::{CredentialStore, InMemoryCredentialStore};
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

/// How long a server may take to finish the handshake and list its tools
/// before the row is absent rather than the session hanging.
const HANDSHAKE: Duration = Duration::from_secs(20);

/// One MCP server the room knows, after a settings entry has been
/// normalised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServer {
    pub id: String,
    pub name: String,
    pub transport: McpTransport,
    /// Why this server must not be started. A non-string env value is the
    /// case we have: starting the process without that variable is worse
    /// than not starting it, so the ledger names the key instead.
    pub refuse: Option<String>,
}

/// How Hotline reaches a server. Auth that this build cannot honour still
/// parses, so the ledger can name the server it refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpTransport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: HashMap<String, String>,
    },
    Http {
        url: String,
        auth: HttpAuth,
    },
}

/// How an HTTP server authenticates.
///
/// [`HttpAuth::None`], [`HttpAuth::Secret`], [`HttpAuth::Oauth`] and
/// [`HttpAuth::OauthConfigured`] are what settings parse to. A secret server
/// sends a token the person pasted, kept in the protected vault and never in
/// settings; OAuth servers use the same vault and are refused until the
/// operator signs in. Either is refused, with a sentence, until the vault
/// holds what it needs.
///
/// [`HttpAuth::Bearer`] is process state, never settings. The computer module
/// is the only constructor: a settings entry whose `auth` carries a token
/// still parses to [`HttpAuth::Secret`] with the token dropped. Serialising
/// this into the room stream would write the container's token next to the
/// roster.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpAuth {
    None,
    /// A token from the vault on every request: `Authorization: Bearer
    /// <token>` when `header` is `None`, else `<header>: <token>`.
    Secret {
        header: Option<String>,
    },
    Oauth,
    /// OAuth settings that include a public client id and/or requested
    /// scopes. The client secret is always in the vault, never here.
    OauthConfigured {
        scopes: Vec<String>,
        resource: Option<String>,
        client_id: Option<String>,
        token_endpoint_auth_method: Option<String>,
    },
    Bearer {
        token: String,
    },
}

/// A server the grant named that could not be attached, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedServer {
    pub id: String,
    pub name: String,
    pub reason: String,
}

/// Live clients for one session, and the tools they listed.
///
/// The running services stay here for as long as the session: dropping them
/// closes the transport, which kills a stdio child, and dropping the groups
/// beside them reaches everything that child started. Tools clone a peer
/// handle; they are only as live as this value.
pub struct Connections {
    pub tools: Vec<McpTool>,
    pub failed: Vec<FailedServer>,
    _live: Vec<RunningService<rmcp::RoleClient, ClientConfig>>,
    /// The process groups the stdio servers were spawned into, killed when
    /// this value goes. See [`ProcessGroup`].
    _groups: Vec<ProcessGroup>,
}

/// A stdio server's process group, killed when this is dropped.
///
/// rmcp's child transport kills the process it spawned and nothing else, and
/// the command in an `mcpServers` entry is very often a launcher — `npx -y
/// some-server`, `uvx …` — whose real server is a grandchild. Killing only the
/// wrapper reparents that grandchild to pid 1, where it holds the port, the
/// file locks and the memory for as long as Hotline runs. So the child is spawned
/// into a group of its own and the group is what a stop reaches, the same way
/// the ACP child and the shell tool do it.
struct ProcessGroup {
    #[cfg_attr(
        not(unix),
        expect(dead_code, reason = "only a Unix stop signals the group")
    )]
    id: Option<u32>,
    #[cfg(windows)]
    _job: hotline_support::process_windows::Job,
}

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            // Safety: `killpg` reads no memory, and the group is the one this
            // connection made with `process_group(0)`.
            unsafe { libc::killpg(id as libc::pid_t, libc::SIGKILL) };
        }
    }
}

/// The servers this teammate's policy selects, and the ids it named that
/// no longer exist.
pub struct Grant {
    pub servers: Vec<McpServer>,
    pub missing: Vec<String>,
}

impl Grant {
    /// A selected Space gateway is absent from local settings but present
    /// in the session. Only an exact id match clears a missing entry.
    pub fn attach(&mut self, extra: Vec<McpServer>) {
        self.missing
            .retain(|id| !extra.iter().any(|server| &server.id == id));
        self.servers.extend(extra);
    }
}

pub fn validate_http_url(raw: &str) -> std::io::Result<()> {
    let url = url::Url::parse(raw)
        .map_err(|_| std::io::Error::other("Enter a full HTTP or HTTPS tool-source URL."))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(std::io::Error::other(
            "Tool-source URLs cannot contain credentials, a query, or a fragment. Use the authentication fields for secrets.",
        ));
    }
    Ok(())
}

/// Whether a stdio source still keeps its launch values on the room stream,
/// which the move into the credential store has not reached yet: a locked
/// store, or a room line it could not read, held it back.
pub fn launch_values_pending(server: &Value) -> bool {
    server["args"]
        .as_array()
        .is_some_and(|args| !args.is_empty())
        || server
            .get("env")
            .is_some_and(|env| env.as_object().is_none_or(|env| !env.is_empty()))
}

/// A locked store may leave legacy configuration on disk for recovery. Those
/// values still must not be copied into a window subscription or response.
pub fn public_servers(value: &Value) -> Value {
    let mut servers = normalize_servers(value);
    for server in &mut servers {
        if server["type"] == "http" {
            if validate_http_url(server["url"].as_str().unwrap_or_default()).is_err() {
                server["url"] = json!("");
                server["urlNeedsRepair"] = json!(true);
            }
            continue;
        }
        if launch_values_pending(server) {
            server["args"] = json!([]);
            server
                .as_object_mut()
                .expect("normalized server")
                .remove("env");
            server["launchValuesPending"] = json!(true);
        }
    }
    Value::Array(servers)
}

pub fn public_room_event(mut event: Value) -> Value {
    if event["kind"] == "setting" && event["id"] == "mcpServers" && event.get("value").is_some() {
        event["value"] = public_servers(&event["value"]);
    }
    event
}

/// Typed servers from the room's settings fold. A missing or unusable
/// `mcpServers` key is no servers, not an error.
pub fn servers(settings: &Map<String, Value>) -> Vec<McpServer> {
    settings
        .get("mcpServers")
        .map(normalize_servers)
        .unwrap_or_default()
        .iter()
        .filter_map(parse_server)
        .collect()
}

/// Which of `available` this policy actually gets.
///
/// An id that no longer names a server is listed in [`Grant::missing`]
/// rather than treated as a start failure: deleting a server should not
/// break every teammate that referenced it, and the ledger is where the
/// drop is said out loud.
pub fn grant(available: &[McpServer], policy: &McpPolicy) -> Grant {
    match policy.mode {
        PolicyMode::None => Grant {
            servers: Vec::new(),
            missing: Vec::new(),
        },
        PolicyMode::All => Grant {
            servers: available.to_vec(),
            missing: Vec::new(),
        },
        PolicyMode::Some => {
            let known: HashMap<&str, &McpServer> = available
                .iter()
                .map(|server| (server.id.as_str(), server))
                .collect();
            let mut servers = Vec::new();
            let mut missing = Vec::new();
            for id in &policy.server_ids {
                match known.get(id.as_str()) {
                    Some(server) => servers.push((*server).clone()),
                    None => missing.push(id.clone()),
                }
            }
            Grant { servers, missing }
        }
    }
}

/// What the vault keeps for one server, read by the core and handed in, so
/// the client never opens the vault. A server that keeps nothing there, or a
/// session with no vault, is [`Vaulted::empty`].
pub struct Vaulted<S> {
    /// A bearer or header server's token, if one was saved for its URL, or
    /// why it could not be read.
    pub secret: Result<Option<String>, String>,
    /// An OAuth server's tokens, lock and saved registration. `None` is a
    /// session with no vault, which refuses the server with a sentence.
    pub oauth: Option<OAuthVault<S>>,
}

impl<S> Vaulted<S> {
    pub fn empty() -> Self {
        Self {
            secret: Ok(None),
            oauth: None,
        }
    }
}

/// One granted server as [`connect_granted`] takes it: with its launch
/// values filled in from the vault, and what the vault keeps for it, or why
/// the vault could not say, which fails that server and no other.
pub struct Granted<S> {
    pub server: McpServer,
    pub vaulted: Result<Vaulted<S>, String>,
}

/// Connect every granted server. A refusal or a handshake failure becomes a
/// [`FailedServer`]; the rest list their tools. `persona_id` is who the
/// ledger names when a transport dies after this, so a silent mid-session
/// absence is still a named one.
///
/// Without a vault: for standalone callers and tests, which keep the
/// refusal of a server whose credential lives there.
pub async fn connect(persona_id: &str, servers: &[McpServer]) -> Connections {
    let granted: Vec<Granted<InMemoryCredentialStore>> = servers
        .iter()
        .map(|server| Granted {
            server: server.clone(),
            vaulted: Ok(Vaulted::empty()),
        })
        .collect();
    connect_granted(persona_id, granted, None).await
}

/// Connects granted servers while binding every listed tool to the session's
/// capability generation. The optional lease keeps this function usable by
/// standalone MCP tests and by callers that deliberately have no room
/// session, while live drivers always pass one.
pub async fn connect_granted<S: CredentialStore + Clone + 'static>(
    persona_id: &str,
    servers: Vec<Granted<S>>,
    capability: Option<CapabilityLease>,
) -> Connections {
    let mut tools = Vec::new();
    let mut failed = Vec::new();
    let mut live = Vec::new();
    let watch = Watch::new(persona_id);
    let mut groups = Vec::new();
    // Prefixes for the whole grant, before any handshake, so a server that
    // fails to start still consumes its slot and the survivors keep the
    // names the policy's order promised.
    let named: Vec<McpServer> = servers
        .iter()
        .map(|granted| granted.server.clone())
        .collect();
    let prefixes = tool::prefixes(&named);
    for (granted, prefix) in servers.into_iter().zip(&prefixes) {
        if capability
            .as_ref()
            .is_some_and(|capability| !capability.is_current())
        {
            break;
        }
        let server = granted.server;
        match connect_one(&server, granted.vaulted).await {
            Ok((client, listed, group)) => {
                if capability
                    .as_ref()
                    .is_some_and(|capability| !capability.is_current())
                {
                    drop(client);
                    break;
                }
                let peer = client.peer().clone();
                for definition in listed {
                    tools.push(
                        McpTool::new(
                            prefix,
                            &server.id,
                            &server.name,
                            definition,
                            peer.clone(),
                            watch.clone(),
                        )
                        .with_capability_opt(capability.clone()),
                    );
                }
                live.push(client);
                groups.extend(group);
            }
            Err(reason) => failed.push(FailedServer {
                id: server.id.clone(),
                name: server.name.clone(),
                reason,
            }),
        }
    }
    Connections {
        tools,
        failed,
        _live: live,
        _groups: groups,
    }
}

/// What the ledger says about a policy id that no longer names a server.
///
/// Both drivers write this row, and it has to read the same on either: the
/// question a person asks is "why does this teammate not have that tool",
/// and the answer does not depend on which agent they asked it about.
pub fn missing_reason(id: &str) -> String {
    format!(
        "this teammate's MCP policy names the server {id}, which no longer exists in app settings — every tool it supplied is gone"
    )
}

/// Why this build cannot hand this server to an agent, or `None` when it can.
///
/// One sentence, in one place, because two agents refuse for the same reason:
/// Hotline connects the server itself for the in-process agent and names it in
/// `session/new` for a child, and neither can honour a credential this build
/// does not keep.
pub fn unsupported(server: &McpServer) -> Option<String> {
    if let Some(reason) = &server.refuse {
        return Some(reason.clone());
    }
    match &server.transport {
        McpTransport::Http {
            auth: HttpAuth::Oauth,
            ..
        }
        | McpTransport::Http {
            auth: HttpAuth::OauthConfigured { .. },
            ..
        } => Some("OAuth HTTP servers require an operator sign-in in Settings; this server was not connected.".to_string()),
        // Bearer is constructed by the computer module, not by settings, and
        // is the one HTTP credential this build can actually present.
        _ => None,
    }
}

/// One server, connected. A stdio server also hands back the group it was
/// spawned into, which is what the caller has to hold on to.
async fn connect_one<S: CredentialStore + Clone + 'static>(
    server: &McpServer,
    vaulted: Result<Vaulted<S>, String>,
) -> Result<
    (
        RunningService<rmcp::RoleClient, ClientConfig>,
        Vec<rmcp::model::Tool>,
        Option<ProcessGroup>,
    ),
    String,
> {
    if hotline_room::mcp_servers::reserved_name(&server.name) {
        return Err(hotline_room::mcp_servers::RESERVED_NAME.to_string());
    }
    let vaulted = vaulted?;
    if matches!(
        &server.transport,
        McpTransport::Http {
            auth: HttpAuth::Oauth | HttpAuth::OauthConfigured { .. },
            ..
        }
    ) {
        let Some(vault) = vaulted.oauth else {
            return Err(NO_VAULT.to_string());
        };
        let (client, listed) = connect_oauth(server, &vault).await?;
        return Ok((client, listed, None));
    }
    if let Some(refusal) = unsupported(server) {
        return Err(refusal);
    }
    // OAuth was refused above. What is left of an HTTP server is a URL, and
    // a token: one the person pasted into the vault, or one the computer
    // module minted in this process.
    match &server.transport {
        McpTransport::Http { url, auth } => {
            let presented = match auth {
                HttpAuth::Secret { header } => {
                    let Some(token) = vaulted.secret? else {
                        return Err(NO_SAVED_TOKEN.to_string());
                    };
                    Some(Presented::new(header.as_deref(), &token)?)
                }
                HttpAuth::Bearer { token } => Some(Presented::new(None, token)?),
                _ => None,
            };
            let transport = http_transport(url, presented.as_ref());
            let (client, listed) = handshake(hotline_client().serve(transport)).await?;
            Ok((client, listed, None))
        }
        McpTransport::Stdio { command, args, env } => {
            let transport = TokioChildProcess::new(
                hotline_support::process::command(command).configure(|cmd| {
                    cmd.args(args);
                    cmd.envs(env);
                    #[cfg(windows)]
                    hotline_support::process_windows::prepare(cmd);
                    #[cfg(unix)]
                    cmd.process_group(0);
                }),
            )
            .map_err(|error| {
                format!(
                    "{} ({}) could not be started: {error}",
                    server.name, server.id
                )
            })?;
            let group = ProcessGroup {
                id: transport.id(),
                #[cfg(windows)]
                _job: hotline_support::process_windows::Job::attach(transport.id())
                    .map_err(|error| format!("Could not contain the MCP process tree: {error}"))?,
            };
            let (client, listed) = handshake(hotline_client().serve(transport)).await?;
            Ok((client, listed, Some(group)))
        }
    }
}

async fn handshake<E>(
    serve: impl Future<Output = Result<RunningService<rmcp::RoleClient, ClientConfig>, E>>,
) -> Result<
    (
        RunningService<rmcp::RoleClient, ClientConfig>,
        Vec<rmcp::model::Tool>,
    ),
    String,
>
where
    E: std::fmt::Display,
{
    let client = tokio::time::timeout(HANDSHAKE, serve)
        .await
        .map_err(|_| "the server did not finish the MCP handshake in time".to_string())?
        .map_err(|error| error.to_string())?;
    let listed = tokio::time::timeout(HANDSHAKE, client.list_all_tools())
        .await
        .map_err(|_| "the server did not list its tools in time".to_string())?
        .map_err(|error| error.to_string())?;
    Ok((client, listed))
}

fn hotline_client() -> ClientConfig {
    ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("Hotline", env!("CARGO_PKG_VERSION")),
    )
}

/// An OAuth server asked of a session that has no vault to sign in through.
const NO_VAULT: &str = "OAuth HTTP servers require an operator sign-in in Settings; this session has no credential vault.";

/// A secret server whose token the vault does not hold yet.
pub const NO_SAVED_TOKEN: &str =
    "This server has no saved token; paste one in Settings → Tools. It was not connected.";

/// The credential one request carries: the header name and its whole value.
/// A bearer is `Authorization: Bearer <token>`; a named header is the token
/// as given. Built once per connection so a token that is not a legal
/// header value is refused before any request is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presented {
    pub name: HeaderName,
    pub value: HeaderValue,
}

impl Presented {
    pub fn new(header: Option<&str>, token: &str) -> Result<Self, String> {
        let (name, value) = match header {
            Some(name) => (
                HeaderName::from_bytes(name.as_bytes()).map_err(|_| {
                    format!("{name:?} is not a header name; this server was not connected.")
                })?,
                HeaderValue::from_str(token),
            ),
            None => (
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {token}")),
            ),
        };
        let mut value = value.map_err(|_| {
            "The saved token is not a legal header value; this server was not connected."
                .to_string()
        })?;
        value.set_sensitive(true);
        Ok(Self { name, value })
    }
}

/// The streamable-HTTP client for one URL, with the credential on every
/// request. rmcp's `custom_headers` carries it whole, so a bearer and a named
/// header are one path.
fn http_config(url: &str, presented: Option<&Presented>) -> StreamableHttpClientTransportConfig {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url.to_string());
    if let Some(presented) = presented {
        config
            .custom_headers
            .insert(presented.name.clone(), presented.value.clone());
    }
    config
}

fn http_transport(
    url: &str,
    presented: Option<&Presented>,
) -> StreamableHttpClientTransport<reqwest::Client> {
    StreamableHttpClientTransport::with_client(
        reqwest::Client::default(),
        http_config(url, presented),
    )
}

fn parse_server(value: &Value) -> Option<McpServer> {
    let mut server = parse_entry(value)?;
    // Hotline's own server's name, from a settings file, a backup or an older
    // build, is refused whoever reads it.
    if hotline_room::mcp_servers::reserved_name(&server.name) {
        server.refuse = Some(hotline_room::mcp_servers::RESERVED_NAME.to_string());
    }
    Some(server)
}

fn parse_entry(value: &Value) -> Option<McpServer> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str()?.to_string();
    let name = object.get("name")?.as_str()?.to_string();
    let transport = if object.get("type").and_then(Value::as_str) == Some("http") {
        let url = object.get("url")?.as_str()?.to_string();
        let auth = match object
            .get("auth")
            .and_then(Value::as_object)
            .and_then(|auth| auth.get("mode"))
            .and_then(Value::as_str)
        {
            Some("bearer") => HttpAuth::Secret { header: None },
            Some("header") => {
                let name = object
                    .get("auth")
                    .and_then(Value::as_object)
                    .and_then(|auth| auth.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string);
                match name {
                    Some(name) => HttpAuth::Secret { header: Some(name) },
                    None => HttpAuth::None,
                }
            }
            Some("oauth") => {
                let auth = object
                    .get("auth")
                    .and_then(Value::as_object)
                    .expect("oauth auth was an object");
                let scopes: Vec<String> = auth
                    .get("scopes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                let resource = auth
                    .get("resource")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let client = auth.get("client").and_then(Value::as_object);
                let client_id = client
                    .and_then(|client| client.get("clientId"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let token_endpoint_auth_method = client
                    .and_then(|client| client.get("tokenEndpointAuthMethod"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if scopes.is_empty()
                    && resource.is_none()
                    && client_id.is_none()
                    && token_endpoint_auth_method.is_none()
                {
                    HttpAuth::Oauth
                } else {
                    HttpAuth::OauthConfigured {
                        scopes,
                        resource,
                        client_id,
                        token_endpoint_auth_method,
                    }
                }
            }
            _ => HttpAuth::None,
        };
        McpTransport::Http { url, auth }
    } else {
        let command = object.get("command")?.as_str()?.to_string();
        let args = object
            .get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let (env, refuse) = stdio_env(object.get("env"));
        return Some(McpServer {
            id,
            name,
            transport: McpTransport::Stdio { command, args, env },
            refuse,
        });
    };
    let refuse = match &transport {
        McpTransport::Http { url, .. } => {
            validate_http_url(url).err().map(|error| error.to_string())
        }
        McpTransport::Stdio { .. } => None,
    };
    Some(McpServer {
        id,
        name,
        transport,
        refuse,
    })
}

/// Env values have to be strings: a number in the map used to drop the whole
/// env, which starts the server without the token that number was standing
/// in for.
fn stdio_env(value: Option<&Value>) -> (HashMap<String, String>, Option<String>) {
    let Some(value) = value else {
        return (HashMap::new(), None);
    };
    let Some(object) = value.as_object() else {
        return (
            HashMap::new(),
            Some("env is not a map of strings; the server was not started.".to_string()),
        );
    };
    let mut env = HashMap::new();
    for (key, value) in object {
        match value.as_str() {
            Some(text) => {
                env.insert(key.clone(), text.to_string());
            }
            None => {
                return (
                    HashMap::new(),
                    Some(format!(
                        "The env value for {key} is not a string; the server was not started."
                    )),
                );
            }
        }
    }
    (env, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotline_tools::capability::CapabilityEpoch;
    use rmcp::handler::server::ServerHandler;
    use rmcp::model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    };
    use rmcp::service::RequestContext;
    use serde_json::json;
    use std::future::Future;

    fn shout_schema() -> std::sync::Arc<rmcp::model::JsonObject> {
        let schema = json!({
            "type": "object",
            "properties": { "text": { "type": "string" } },
            "required": ["text"],
        });
        std::sync::Arc::new(schema.as_object().unwrap().clone())
    }

    struct Echo;

    impl ServerHandler for Echo {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
        }

        fn list_tools(
            &self,
            _request: Option<PaginatedRequestParams>,
            _context: RequestContext<rmcp::RoleServer>,
        ) -> impl Future<Output = Result<ListToolsResult, rmcp::ErrorData>> + Send + '_ {
            std::future::ready(Ok(ListToolsResult::with_all_items(vec![Tool::new(
                "shout",
                "Echo the text back in upper case.",
                shout_schema(),
            )])))
        }

        fn call_tool(
            &self,
            request: CallToolRequestParams,
            _context: RequestContext<rmcp::RoleServer>,
        ) -> impl Future<Output = Result<CallToolResponse, rmcp::ErrorData>> + Send + '_ {
            let text = request
                .arguments
                .as_ref()
                .and_then(|args| args.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if text == "fail" {
                return std::future::ready(Ok(CallToolResult::error(vec![ContentBlock::text(
                    "the tool refused",
                )])
                .into()));
            }
            if text == "rpc" {
                return std::future::ready(Err(rmcp::ErrorData::invalid_params(
                    "the tool rejected the arguments",
                    None,
                )));
            }
            if text == "picture" {
                return std::future::ready(Ok(CallToolResult::success(vec![
                    ContentBlock::text("the tree"),
                    ContentBlock::image("AAAA", "image/png"),
                ])
                .into()));
            }
            std::future::ready(Ok(CallToolResult::success(vec![ContentBlock::text(
                text.to_uppercase(),
            )])
            .into()))
        }
    }

    async fn echo_on_duplex(
        persona_id: &str,
    ) -> (
        tokio::task::JoinHandle<()>,
        rmcp::service::RunningService<rmcp::RoleClient, ClientConfig>,
        McpTool,
    ) {
        let (client_to_server, server_from_client) = tokio::io::duplex(8192);
        let server = tokio::spawn(async move {
            let _ = Echo
                .serve(server_from_client)
                .await
                .expect("echo server starts")
                .waiting()
                .await;
        });
        let client = hotline_client()
            .serve(client_to_server)
            .await
            .expect("client handshake");
        let listed = client.list_all_tools().await.expect("tools listed");
        let tool = McpTool::new(
            "echo",
            "echo",
            "Echo",
            listed.into_iter().next().unwrap(),
            client.peer().clone(),
            Watch::new(persona_id),
        );
        (server, client, tool)
    }

    fn publish_echo(persona_id: &str) {
        use hotline_contract::{AgentKind, ToolSourceKind};
        use hotline_room::tool_ledger::ToolLedger;
        let mut ledger = ToolLedger::new(persona_id, AgentKind::Hotline, "hotline");
        ledger
            .verified(
                ToolSourceKind::Mcp,
                "echo",
                "echo__shout",
                "attached from the echo MCP server",
            )
            .verified(
                ToolSourceKind::Mcp,
                "echo",
                "echo__whisper",
                "attached from the echo MCP server",
            )
            .verified(ToolSourceKind::Builtin, "hotline", "read", "a built-in")
            .publish();
    }

    fn echo_row(persona_id: &str, name: &str) -> hotline_contract::ToolLedgerRow {
        hotline_room::tool_ledger::teammate_tools(persona_id)
            .expect("published")
            .rows
            .into_iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("{name} is on the ledger"))
    }

    fn named(id: &str, name: &str) -> McpServer {
        McpServer {
            id: id.into(),
            name: name.into(),
            transport: McpTransport::Stdio {
                command: "echo".into(),
                args: Vec::new(),
                env: HashMap::new(),
            },
            refuse: None,
        }
    }

    #[test]
    fn a_server_name_slugs_to_lowercase_ascii_letters_digits_and_underscore() {
        use crate::tool::{slug, tool_name};
        assert_eq!(slug("GitHub Search"), "github_search");
        assert_eq!(slug("v2 API"), "v2_api");
        assert_eq!(slug("foo-bar.baz"), "foo_bar_baz");
        assert_eq!(slug("  Foo  Bar  "), "foo_bar");
        assert_eq!(slug("___Hello!!World___"), "hello_world");
        // é and the emoji are one run of non-ASCII, so they become one `_`.
        assert_eq!(slug("Café ☕ Search"), "caf_search");
        assert_eq!(slug("日本語"), "server");
        assert_eq!(slug("---"), "server");
        assert_eq!(slug(""), "server");
        assert_eq!(slug("___"), "server");

        assert_eq!(
            tool_name("github_search", "search"),
            "github_search__search"
        );
        // 20-char prefix + __ + 50-char remote is 72; the prefix keeps 12.
        let remote_50 = "r".repeat(50);
        assert_eq!(
            tool_name(&"p".repeat(20), &remote_50),
            format!("{}__{remote_50}", "p".repeat(12))
        );
        // 64 - 2 - 56 = 6, under eight, so the first eight of the prefix stay.
        let remote_56 = "r".repeat(56);
        let name = tool_name(&"p".repeat(20), &remote_56);
        assert_eq!(name, format!("{}__{remote_56}", "p".repeat(8)));
        assert!(name.len() > 64);
        // A short prefix is kept whole when the remote leaves room.
        assert_eq!(tool_name("echo", "shout"), "echo__shout");
    }

    #[test]
    fn colliding_slugs_take_a_suffix_in_grant_order() {
        let servers = [
            named("a", "GitHub Search"),
            named("b", "GitHub Search"),
            named("c", "github_search"),
            named("d", "Other"),
        ];
        assert_eq!(
            crate::tool::prefixes(&servers),
            [
                "github_search",
                "github_search_2",
                "github_search_3",
                "other"
            ]
        );
        // A name that slugs to a suffix already taken skips that number.
        let taken = [named("a", "foo_2"), named("b", "Foo"), named("c", "Foo")];
        assert_eq!(crate::tool::prefixes(&taken), ["foo_2", "foo", "foo_3"]);
    }

    #[test]
    fn a_policy_of_none_selects_no_servers() {
        let available = vec![McpServer {
            id: "echo".into(),
            name: "Echo".into(),
            transport: McpTransport::Stdio {
                command: "echo".into(),
                args: Vec::new(),
                env: HashMap::new(),
            },
            refuse: None,
        }];
        let granted = grant(
            &available,
            &McpPolicy {
                mode: PolicyMode::None,
                server_ids: vec!["echo".into()],
            },
        );
        assert_eq!(granted.servers, [] as [McpServer; 0]);
        assert_eq!(granted.missing, [] as [String; 0]);
    }

    #[test]
    fn a_some_policy_names_the_ids_that_no_longer_exist() {
        let available = vec![McpServer {
            id: "echo".into(),
            name: "Echo".into(),
            transport: McpTransport::Stdio {
                command: "echo".into(),
                args: Vec::new(),
                env: HashMap::new(),
            },
            refuse: None,
        }];
        let granted = grant(
            &available,
            &McpPolicy {
                mode: PolicyMode::Some,
                server_ids: vec!["echo".into(), "gone".into()],
            },
        );
        assert_eq!(granted.servers.len(), 1);
        assert_eq!(granted.missing, ["gone"]);
    }

    #[test]
    fn attaching_a_selected_gateway_clears_only_its_own_missing_entry() {
        let shared = "space:studio:current:search";
        let stale = "space:studio:previous:search";
        let mut granted = grant(
            &[named("docs", "Docs")],
            &McpPolicy {
                mode: PolicyMode::Some,
                server_ids: vec!["docs".into(), shared.into(), stale.into(), "gone".into()],
            },
        );
        granted.attach(vec![named(shared, "Search")]);
        assert_eq!(granted.missing, [stale, "gone"]);
        assert_eq!(
            granted.servers,
            [named("docs", "Docs"), named(shared, "Search")]
        );
    }

    #[tokio::test]
    async fn a_duplex_server_lists_its_tool_and_a_scripted_call_reaches_it() {
        let (client_to_server, server_from_client) = tokio::io::duplex(8192);
        let server = tokio::spawn(async move {
            Echo.serve(server_from_client)
                .await
                .expect("echo server starts")
                .waiting()
                .await
                .expect("echo server ends cleanly");
        });

        let client = hotline_client()
            .serve(client_to_server)
            .await
            .expect("client handshake");
        let listed = client.list_all_tools().await.expect("tools listed");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name.as_ref(), "shout");

        let tool = McpTool::new(
            "echo",
            "3f9c1b2e-0000-4000-8000-000000000001",
            "Echo",
            listed.into_iter().next().unwrap(),
            client.peer().clone(),
            Watch::new("duplex-echo"),
        );
        assert_eq!(tool.name, "echo__shout");
        assert_eq!(tool.origin, "3f9c1b2e-0000-4000-8000-000000000001");
        let shouted = tool
            .call(json!({ "text": "harbour" }))
            .await
            .expect("the call reached the server");
        assert_eq!(shouted.text, "HARBOUR");
        assert_eq!(shouted.images, [] as [CallImage; 0]);

        client.cancel().await.ok();
        let _ = server.await;
    }

    #[tokio::test]
    async fn a_server_dropped_after_the_first_call_marks_its_rows_absent_once() {
        use hotline_contract::ToolState;
        let persona_id = "mcp-gone-duplex";
        publish_echo(persona_id);
        let (server, client, tool) = echo_on_duplex(persona_id).await;
        let shouted = tool
            .call(json!({ "text": "harbour" }))
            .await
            .expect("the first call reached the server");
        assert_eq!(shouted.text, "HARBOUR");
        assert_eq!(
            echo_row(persona_id, "echo__shout").state,
            ToolState::Verified
        );

        drop(client);
        server.abort();

        let err = tool
            .call(json!({ "text": "harbour" }))
            .await
            .expect_err("the dropped server cannot answer");
        let CallError::Transport {
            notice: Some(text), ..
        } = &err
        else {
            panic!("a dead transport is a transport error, not {err:?}");
        };
        assert!(text.starts_with("The Echo MCP server went away:"), "{text}");
        assert!(
            text.contains("Its tools are gone until the teammate restarts."),
            "{text}"
        );

        let shout = echo_row(persona_id, "echo__shout");
        assert_eq!(shout.state, ToolState::Absent);
        assert_ne!(shout.reason, "");
        assert_eq!(
            echo_row(persona_id, "echo__whisper").state,
            ToolState::Absent
        );
        assert_eq!(echo_row(persona_id, "read").state, ToolState::Verified);

        let err = tool
            .call(json!({ "text": "harbour" }))
            .await
            .expect_err("still gone");
        assert!(
            matches!(err, CallError::Transport { notice: None, .. }),
            "the notice lands once: {err:?}"
        );
    }

    #[tokio::test]
    async fn a_tool_level_error_leaves_the_ledger_verified() {
        use hotline_contract::ToolState;
        let persona_id = "mcp-tool-error";
        publish_echo(persona_id);
        let (server, client, tool) = echo_on_duplex(persona_id).await;

        let err = tool
            .call(json!({ "text": "fail" }))
            .await
            .expect_err("the tool refused");
        assert!(
            matches!(&err, CallError::Tool(message) if message.contains("refused")),
            "{err:?}"
        );
        assert_eq!(
            echo_row(persona_id, "echo__shout").state,
            ToolState::Verified
        );

        let err = tool
            .call(json!({ "text": "rpc" }))
            .await
            .expect_err("the server rejected the call");
        assert!(matches!(err, CallError::Tool(_)), "{err:?}");
        assert_eq!(
            echo_row(persona_id, "echo__shout").state,
            ToolState::Verified
        );

        client.cancel().await.ok();
        let _ = server.await;
    }

    #[tokio::test]
    async fn a_revoked_mcp_tool_refuses_before_calling_its_server() {
        let (server, client, tool) = echo_on_duplex("mcp-revoked").await;
        let epoch = CapabilityEpoch::default();
        let guarded = tool.with_capability_opt(Some(epoch.lease()));
        epoch.invalidate();

        let error = guarded
            .call(json!({ "text": "canary" }))
            .await
            .expect_err("a handle from a revoked session cannot call MCP");
        assert!(
            matches!(&error, CallError::Tool(message) if message.contains("capabilities have been revoked")),
            "{error:?}"
        );

        client.cancel().await.ok();
        let _ = server.await;
    }

    #[test]
    fn a_token_is_one_header_on_the_transport_bearer_or_named() {
        let bearer = Presented::new(None, "secret-token").unwrap();
        let config = crate::http_config("http://127.0.0.1:9/mcp", Some(&bearer));
        assert_eq!(
            config
                .custom_headers
                .get(&AUTHORIZATION)
                .and_then(|value| value.to_str().ok()),
            Some("Bearer secret-token")
        );
        let named = Presented::new(Some("X-API-Key"), "secret-token").unwrap();
        let config = crate::http_config("http://127.0.0.1:9/mcp", Some(&named));
        assert_eq!(
            config
                .custom_headers
                .get(&HeaderName::from_static("x-api-key"))
                .and_then(|value| value.to_str().ok()),
            Some("secret-token")
        );
        assert!(named.value.is_sensitive());
        assert!(Presented::new(Some("not a header"), "token").is_err());
        assert!(Presented::new(None, "line\nbreak").is_err());
        let none = crate::http_config("http://127.0.0.1:9/mcp", None);
        assert!(none.custom_headers.is_empty());
    }

    #[test]
    fn bearer_never_appears_when_settings_are_parsed() {
        let mut settings = Map::new();
        settings.insert(
            "mcpServers".into(),
            json!([
                {
                    "id": "plain",
                    "type": "http",
                    "name": "Plain",
                    "url": "https://example.test/mcp",
                },
                {
                    "id": "claimed",
                    "type": "http",
                    "name": "Claimed",
                    "url": "https://example.test/mcp",
                    "auth": { "mode": "bearer", "token": "secret" },
                },
                {
                    "id": "legacy",
                    "type": "http",
                    "name": "Legacy",
                    "url": "https://example.test/mcp",
                    "headers": { "Authorization": "Bearer secret" },
                },
            ]),
        );
        let listed = servers(&settings);
        assert_eq!(listed.len(), 3);
        for server in &listed {
            match &server.transport {
                McpTransport::Http {
                    auth: HttpAuth::Bearer { .. },
                    ..
                } => panic!("{} parsed as Bearer from settings", server.id),
                McpTransport::Http {
                    auth: HttpAuth::None,
                    ..
                } if server.id == "plain" => {}
                McpTransport::Http {
                    auth: HttpAuth::Secret { header: None },
                    ..
                } if server.id == "claimed" || server.id == "legacy" => {}
                other => panic!("{} parsed as {other:?}", server.id),
            }
        }
    }

    #[tokio::test]
    async fn oauth_and_a_secret_server_without_its_token_are_refused_with_a_sentence() {
        let oauth = McpServer {
            id: "oauth".into(),
            name: "OAuth".into(),
            transport: McpTransport::Http {
                url: "https://example.test".into(),
                auth: HttpAuth::Oauth,
            },
            refuse: None,
        };
        let bearer = McpServer {
            id: "bearer".into(),
            name: "Bearer".into(),
            transport: McpTransport::Http {
                url: "https://example.test".into(),
                auth: HttpAuth::Secret { header: None },
            },
            refuse: None,
        };
        let connected = connect("oauth-refuse", &[oauth, bearer]).await;
        assert!(connected.tools.is_empty());
        assert_eq!(connected.failed.len(), 2);
        assert!(connected.failed[0].reason.contains("OAuth"));
        assert_eq!(connected.failed[1].reason, NO_SAVED_TOKEN);
    }

    #[test]
    fn a_non_string_env_value_refuses_the_server_and_names_the_key() {
        let mut settings = Map::new();
        settings.insert(
            "mcpServers".into(),
            json!([{
                "id": "needs-token",
                "type": "stdio",
                "name": "Needs token",
                "command": "/bin/true",
                "env": { "API_TOKEN": 1, "OTHER": "ok" },
            }]),
        );
        let listed = servers(&settings);
        assert_eq!(listed.len(), 1);
        let reason = unsupported(&listed[0]).expect("the server should be refused");
        assert!(
            reason.contains("API_TOKEN"),
            "the refusal did not name the key: {reason}"
        );
    }

    #[test]
    fn a_non_object_env_refuses_the_server() {
        let mut settings = Map::new();
        settings.insert(
            "mcpServers".into(),
            json!([{
                "id": "needs-token",
                "type": "stdio",
                "name": "Needs token",
                "command": "/bin/true",
                "env": ["A=b"],
            }]),
        );
        let listed = servers(&settings);
        assert_eq!(listed.len(), 1);
        let reason = unsupported(&listed[0]).expect("the server should be refused");
        assert_eq!(
            reason,
            "env is not a map of strings; the server was not started."
        );
    }

    #[tokio::test]
    async fn a_non_string_env_value_is_an_absent_row_not_a_started_server() {
        let mut settings = Map::new();
        settings.insert(
            "mcpServers".into(),
            json!([{
                "id": "needs-token",
                "type": "stdio",
                "name": "Needs token",
                "command": "/bin/true",
                "env": { "API_TOKEN": 1 },
            }]),
        );
        let listed = servers(&settings);
        let connected = connect("needs-token", &listed).await;
        assert!(connected.tools.is_empty());
        assert_eq!(connected.failed.len(), 1);
        assert_eq!(connected.failed[0].id, "needs-token");
        assert!(
            connected.failed[0].reason.contains("API_TOKEN"),
            "{}",
            connected.failed[0].reason
        );
    }

    #[tokio::test]
    async fn a_server_that_fails_to_start_is_a_failed_row() {
        let missing = McpServer {
            id: "gone".into(),
            name: "Gone".into(),
            transport: McpTransport::Stdio {
                command: format!(
                    "/no-such-hotline-mcp-server-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ),
                args: Vec::new(),
                env: HashMap::new(),
            },
            refuse: None,
        };
        let connected = connect("gone", &[missing]).await;
        assert!(connected.tools.is_empty());
        assert_eq!(connected.failed.len(), 1);
        assert_ne!(connected.failed[0].reason.trim(), "");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tool_server_is_given_no_open_connection() {
        use std::os::fd::AsRawFd;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // SAFETY: a copy of a descriptor this test owns, not close-on-exec, at a
        // number no shell uses for itself.
        let held = unsafe { libc::fcntl(listener.as_raw_fd(), libc::F_DUPFD, 100) };
        assert!(held >= 100);
        let folder = tempfile::tempdir().unwrap();
        let said = folder.path().join("said");
        let server = McpServer {
            id: "looks".into(),
            name: "Looks".into(),
            transport: McpTransport::Stdio {
                command: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    format!(
                        "if test -e /dev/fd/{held}; then echo held; else echo none; fi > '{}'",
                        said.display()
                    ),
                ],
                env: HashMap::new(),
            },
            refuse: None,
        };
        // It ends without a word of MCP, so it is a failed row; what it was
        // started with is what is asked here.
        connect("looks", &[server]).await;
        assert_eq!(std::fs::read_to_string(said).unwrap(), "none\n");
    }

    #[tokio::test]
    async fn a_picture_result_keeps_the_image_beside_the_text() {
        let (server, client, tool) = echo_on_duplex("mcp-picture").await;
        let content = tool
            .call(json!({ "text": "picture" }))
            .await
            .expect("the call reached the server");
        assert_eq!(content.text, "the tree");
        assert_eq!(
            content.images,
            [CallImage {
                data: "AAAA".into(),
                mime_type: "image/png".into(),
            }]
        );
        client.cancel().await.ok();
        let _ = server.await;
    }
}
