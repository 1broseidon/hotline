//! A teammate's door to one shared server: an MCP server on a loopback
//! port, behind a bearer token only its session holds, ended with that
//! session's lease. Hotline Agent and an ACP agent both connect to it the
//! way they connect to any HTTP server, so both see the same tools. Each
//! list and call goes to the host over the link; this desk adds no
//! credential and sees none.
use super::seen::Entry;
use super::*;
use crate::driver::CapabilityLease;
use crate::hands::journal::{Journal, Record};
use crate::linked::CallError as LinkError;
use crate::mcp::{HttpAuth, McpTransport};
use rmcp::ErrorData;
use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, JsonObject,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use std::sync::Weak;

const CALL_WITHIN: Duration = Duration::from_secs(120);
const PATH: &str = "/mcp";
const NO_LONGER: &str = "This shared server is no longer available to you. Nothing was run.";
/// Refusals a host gives before anything reaches its server.
const NOT_RUN: [&str; 7] = [
    DENIED,
    STALE,
    SIGN_IN,
    NOT_STARTED,
    BUSY,
    NO_TOOL,
    linked::COMMS_OFF,
];

/// The most of a shared tool's description a link carries: the host cuts it
/// there. A schema past `SCHEMA` leaves its tool out instead.
pub(super) const DESCRIPTION: usize = 1024;
const SCHEMA: usize = 16 * 1024;

/// What a tool from another desk may look like before an agent sees it. The
/// host offers no other, and the asking desk takes no other.
pub(super) fn fits(tool: &Value) -> bool {
    let name = tool["name"].as_str().unwrap_or_default();
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && tool["description"]
            .as_str()
            .is_some_and(|d| d.len() <= DESCRIPTION)
        && tool["inputSchema"].is_object()
        && tool["inputSchema"].to_string().len() <= SCHEMA
}

#[derive(Clone)]
struct Gateway {
    remote: Weak<Remote>,
    entry: Entry,
    persona: String,
    lease: CapabilityLease,
}

impl Remote {
    /// The live channel to the entry's host, under the admission it was
    /// heard with; none while it sleeps, has left or has not updated.
    fn reach(&self, entry: &Entry) -> Option<u64> {
        let links = self.link_registry().ok()?;
        let root = links.members_root(&entry.host)?;
        let (binding, _) =
            self.member_binding(&entry.host, &entry.key, &root, linked::SPACE_MCP)?;
        if binding.admission != entry.admission {
            return None;
        }
        links.live_generation(&entry.host)
    }

    fn offline(entry: &Entry) -> String {
        format!(
            "{} is offline on {}. Nothing was run. Try again when that desk is connected.",
            entry.name, entry.host_name
        )
    }

    fn still_granted(&self, gate: &Gateway) -> Result<(), String> {
        gate.lease.check()?;
        let policy = self
            .agents()
            .ok()
            .and_then(|agents| {
                crate::room::roster(&agents.log)
                    .into_iter()
                    .find(|p| p.id == gate.persona)
                    .map(|p| p.mcp_policy)
            })
            .ok_or_else(|| NO_LONGER.to_string())?;
        if !filter_entries(self.granted_here(&gate.persona), &policy).contains(&gate.entry) {
            return Err(NO_LONGER.into());
        }
        Ok(())
    }

    /// Doors for the servers other desks share with this teammate, open for
    /// as long as `lease`. Filtered against `policy` before capping or
    /// starting gateways. A name another of its servers has takes its host's
    /// name too, so two hosts' Search read apart. `main` says this is the
    /// teammate's own agent: what that one was given is what a later change
    /// restarts it for, and a thread's or a job's agent never stands for it.
    pub(crate) async fn space_tool_servers(
        self: &Arc<Self>,
        persona: &str,
        policy: &crate::contract::McpPolicy,
        lease: &CapabilityLease,
        local: &[String],
        main: bool,
    ) -> Vec<McpServer> {
        let entries = filter_entries(self.granted_here(persona), policy);
        if main {
            self.started_with(persona, entries.clone());
        }
        let same = |name: &str| {
            local
                .iter()
                .filter(|n| n.eq_ignore_ascii_case(name))
                .count()
                + entries
                    .iter()
                    .filter(|e| e.name.eq_ignore_ascii_case(name))
                    .count()
        };
        let mut servers = Vec::new();
        for entry in entries.iter().take(MOST_SHARED) {
            let name = if same(&entry.name) > 1 {
                format!("{} ({})", entry.name, entry.host_name)
            } else {
                entry.name.clone()
            };
            let gate = Gateway {
                remote: Arc::downgrade(self),
                entry: entry.clone(),
                persona: persona.to_owned(),
                lease: lease.clone(),
            };
            let id = shared_server_id(&entry.host, &entry.admission, &entry.id);
            match serve(gate).await {
                Ok((url, token)) => servers.push(McpServer {
                    id,
                    name,
                    transport: McpTransport::Http {
                        url,
                        auth: HttpAuth::Bearer { token },
                    },
                    refuse: None,
                }),
                Err(e) => eprintln!("[tools] a shared server's door did not open: {e}"),
            }
        }
        servers
    }

    async fn gateway_list(&self, gate: &Gateway) -> Result<Vec<Tool>, String> {
        self.still_granted(gate)?;
        let entry = &gate.entry;
        let tools = match self.reach(entry) {
            Some(generation) => {
                match self
                    .ask_tools(
                        &entry.host,
                        generation,
                        &gate.persona,
                        &entry.id,
                        entry.revision,
                    )
                    .await
                {
                    Ok(tools) => {
                        if let Some(standing) = self.tool_standing() {
                            self.keep_tools(
                                &standing,
                                &entry.host,
                                &entry.id,
                                entry.revision,
                                &gate.persona,
                                tools.clone(),
                            );
                        }
                        Some(tools)
                    }
                    Err(Some(why)) if NOT_RUN.contains(&why.as_str()) => return Err(why),
                    Err(_) => None,
                }
            }
            None => None,
        };
        let tools = tools
            .or_else(|| self.kept_tools(entry, &gate.persona))
            .ok_or_else(|| Self::offline(entry))?;
        self.still_granted(gate)?;
        Ok(tools
            .iter()
            .filter(|t| fits(t))
            .map(|t| {
                let schema: JsonObject = t["inputSchema"].as_object().cloned().unwrap_or_default();
                Tool::new(
                    t["name"].as_str().unwrap_or_default().to_owned(),
                    t["description"].as_str().unwrap_or_default().to_owned(),
                    Arc::new(schema),
                )
            })
            .collect())
    }

    /// One call, sent once. Its id is recorded here before it leaves; only
    /// the host's answer settles it, and without one it stays uncertain.
    async fn gateway_call(
        &self,
        gate: &Gateway,
        tool: &str,
        arguments: serde_json::Map<String, Value>,
        cancelled: &CancellationToken,
    ) -> Result<CallToolResult, String> {
        self.still_granted(gate)?;
        let entry = &gate.entry;
        let generation = self.reach(entry).ok_or_else(|| Self::offline(entry))?;
        let call = Uuid::new_v4().to_string();
        let journal = Journal::at(&self.root, JOURNAL)?;
        journal.reserve(&Record {
            id: &call,
            grant: &entry.id,
            peer: &entry.host,
            teammate: &gate.persona,
            turn: &call,
            action: &tool.chars().take(64).collect::<String>(),
            incoming: false,
        })?;
        let unknown = || {
            format!(
                "Outcome unknown. The call to {} on {} left this desk, but no answer came back. It was not repeated. Check what it did before trying again. Call {call}.",
                entry.name, entry.host_name
            )
        };
        let request = json!({"jsonrpc":"2.0","id":call,"method":"hotline/tools","params":{
            "action":"call","server":entry.id,"revision":entry.revision,"tool":tool,"arguments":arguments}});
        let links = self.link_registry()?;
        let ask = links.desk_request(&entry.host, generation, &gate.persona, &call, request);
        let lease_ended = async {
            while gate.lease.is_current() {
                tokio::time::sleep(Duration::from_millis(75)).await;
            }
        };
        let answer = tokio::select! {
            biased;
            () = cancelled.cancelled() => return Err(unknown()),
            () = lease_ended => return Err(unknown()),
            answer = tokio::time::timeout(CALL_WITHIN, ask) => answer,
        };
        let mut answer = match answer {
            Ok(Ok(answer)) => answer,
            Ok(Err(LinkError::Refused(why))) if NOT_RUN.contains(&why.as_str()) => {
                journal.finish(&call, "denied")?;
                return Err(why);
            }
            _ => return Err(unknown()),
        };
        let result = answer["result"].take();
        let (Some(text), Some(images), Some(error)) = (
            result["text"].as_str(),
            result["images"].as_array(),
            result["isError"].as_bool(),
        ) else {
            return Err(unknown());
        };
        if answer["id"] != call.as_str() || answer["jsonrpc"] != "2.0" {
            return Err(unknown());
        }
        journal.finish(&call, if error { "failed" } else { "done" })?;
        let mut blocks: Vec<ContentBlock> = images
            .iter()
            .filter_map(|i| {
                Some(ContentBlock::image(
                    i["data"].as_str()?,
                    i["mimeType"].as_str()?,
                ))
            })
            .collect();
        blocks.push(ContentBlock::text(text));
        Ok(if error {
            CallToolResult::error(blocks)
        } else {
            CallToolResult::success(blocks)
        })
    }
}

impl ServerHandler for Gateway {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<rmcp::RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let remote = self
            .remote
            .upgrade()
            .ok_or_else(|| ErrorData::internal_error(NO_LONGER, None))?;
        remote
            .gateway_list(self)
            .await
            .map(ListToolsResult::with_all_items)
            .map_err(|why| ErrorData::internal_error(why, None))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<rmcp::RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(remote) = self.remote.upgrade() else {
            return Ok(CallToolResult::error(vec![ContentBlock::text(NO_LONGER)]).into());
        };
        let arguments = request.arguments.unwrap_or_default();
        // A refusal is the agent's to read and work around, never a
        // protocol failure that ends its turn.
        let result = remote
            .gateway_call(self, &request.name, arguments, &context.ct)
            .await
            .unwrap_or_else(|why| CallToolResult::error(vec![ContentBlock::text(why)]));
        Ok(result.into())
    }
}

/// Binds a loopback port for one door, ended when its lease is.
async fn serve(gate: Gateway) -> std::io::Result<(String, String)> {
    let token = Uuid::new_v4().to_string();
    let lease = gate.lease.clone();
    let mut sessions = LocalSessionManager::default();
    sessions.session_config.keep_alive = None;
    let ended = CancellationToken::new();
    let service: StreamableHttpService<Gateway, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(gate.clone()),
        Arc::new(sessions),
        StreamableHttpServerConfig::default().with_cancellation_token(ended.clone()),
    );
    let expected = token.clone();
    let router = axum::Router::new()
        .nest_service(PATH, service)
        .layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let expected = expected.clone();
                async move {
                    let presented = request
                        .headers()
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|value| value.to_str().ok())
                        .and_then(|value| value.strip_prefix("Bearer "))
                        .unwrap_or("");
                    if !crate::wire::same_secret(presented, &expected) {
                        return axum::response::IntoResponse::into_response(
                            axum::http::StatusCode::UNAUTHORIZED,
                        );
                    }
                    next.run(request).await
                }
            },
        ));
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let held = crate::listening::hold(port);
    tokio::spawn(async move {
        let _held = held;
        // Its sessions end with the lease too, so a stream left open by
        // the agent cannot hold the port.
        let over = async move {
            while lease.is_current() {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            ended.cancel();
        };
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(over)
            .await;
    });
    Ok((format!("http://127.0.0.1:{port}{PATH}"), token))
}
