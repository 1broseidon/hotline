//! The desk that runs a shared server: its one connection to the server,
//! with the vault's values filled in here and nowhere else, and what it
//! answers a member desk.
use super::*;
use crate::contract::SpaceToolState;
use crate::hands::journal::{Journal, Record};
use crate::mcp::{CallError, Connections, HttpAuth, McpTransport};
use rmcp::transport::auth::CredentialStore;

/// The most tools one shared server lists across the link.
const MOST_TOOLS: usize = 64;
/// What one answer may carry, inside a link's one-mebibyte frame.
const TEXT: usize = 256 * 1024;
const IMAGES: usize = 512 * 1024;
const MOST_IMAGES: usize = 4;
const CUT: &str = "\n[The rest of this result was cut to fit between desks.]";
/// Calls this desk runs for others at once, and how long one may take.
const RUNNING: usize = 16;
const CALL_WITHIN: Duration = Duration::from_secs(110);

/// One live connection per shared server, made on first use and dropped
/// when its server stops answering, stops being shared or changes, or when
/// what it signs in with is replaced or removed.
#[derive(Default)]
pub(super) struct Upstreams {
    slots: Mutex<HashMap<String, Arc<AsyncMutex<Option<Live>>>>>,
}

struct Live {
    server: String,
    revision: u64,
    /// Which sign-in it was made with ([`crate::vault::Vault::mcp_sign_in_changes`]).
    sign_in: u64,
    connections: Arc<Connections>,
}

impl Upstreams {
    fn slot(&self, share: &str) -> Arc<AsyncMutex<Option<Live>>> {
        lock(&self.slots)
            .entry(share.to_owned())
            .or_default()
            .clone()
    }

    /// Drops every connection made for this settings id.
    pub(super) fn forget(&self, server: &str) {
        for slot in lock(&self.slots).values() {
            if let Ok(mut held) = slot.try_lock()
                && held.as_ref().is_some_and(|live| live.server == server)
            {
                *held = None;
            }
        }
    }
}

impl Remote {
    fn vault(&self) -> Option<Arc<crate::vault::Vault>> {
        self.agents().ok()?.parts.sessions.upgrade()?.mcp_vault()
    }

    /// Whether this desk holds what the server signs in with. Asks no
    /// server and reads no network.
    pub(super) async fn host_state(&self, server: &McpServer) -> SpaceToolState {
        let McpTransport::Http { url, auth } = &server.transport else {
            return SpaceToolState::Ready;
        };
        let vault = self.vault();
        let signed_in = match auth {
            HttpAuth::None | HttpAuth::Bearer { .. } => true,
            HttpAuth::Secret { .. } => {
                vault.is_some_and(|v| v.mcp_secret(&server.id, url).ok().flatten().is_some())
            }
            HttpAuth::Oauth | HttpAuth::OauthConfigured { .. } => match vault {
                Some(v) => v
                    .mcp_credential_store(&server.id, url)
                    .load()
                    .await
                    .ok()
                    .flatten()
                    .is_some(),
                None => false,
            },
        };
        if signed_in {
            SpaceToolState::Ready
        } else {
            SpaceToolState::SignIn
        }
    }

    pub(super) async fn catalog_for(
        &self,
        desk: &str,
        _binding: &Binding,
    ) -> Result<Catalog, String> {
        let standing = self.tool_standing().ok_or(DENIED)?;
        let book = self.settle_tools()?;
        let takes_policy = self
            .link_registry()
            .is_ok_and(|links| links.takes(desk, linked::SPACE_MCP_POLICY) == Some(true));
        if !takes_policy {
            return Ok(Catalog {
                revision: book.revision,
                servers: Vec::new(),
            });
        }
        let servers = self.local_servers()?;
        let mut offers = Vec::new();
        for share in book
            .shared
            .iter()
            .filter(|s| standing.holds(s) && s.scope == ShareScope::Space)
        {
            let Some((server, _)) = servers.iter().find(|(s, _)| s.id == share.server) else {
                continue;
            };
            offers.push(Offer {
                id: share.id.clone(),
                name: share.name.clone(),
                revision: share.revision,
                state: self.host_state(server).await,
                granted: Vec::new(),
            });
        }
        Ok(Catalog {
            revision: book.revision,
            servers: offers,
        })
    }

    /// Checks that `server` is currently shared Space-wide at `revision` and
    /// that the asking desk advertises `space-mcp-v2`. Each teammate's own
    /// desk enforces its local `mcpPolicy`.
    fn granted(&self, who: &Teammate, server: &str, revision: u64) -> Result<Shared, String> {
        let standing = self.tool_standing().ok_or(DENIED)?;
        let takes_policy = self
            .link_registry()
            .is_ok_and(|links| links.takes(&who.desk, linked::SPACE_MCP_POLICY) == Some(true));
        if !takes_policy {
            return Err(DENIED.into());
        }
        let book = self.settle_tools()?;
        let share = book
            .shared
            .into_iter()
            .find(|s| s.id == server && standing.holds(s) && s.scope == ShareScope::Space)
            .ok_or(DENIED)?;
        if share.revision != revision {
            return Err(STALE.into());
        }
        Ok(share)
    }

    /// The live connection for a share, made now if there is none. Its
    /// failure is said as a fixed sentence: the server's own words can name
    /// its command or address.
    async fn upstream(&self, share: &Shared) -> Result<Arc<Connections>, String> {
        let slot = self.shares.upstream.slot(&share.id);
        let mut held = slot.lock().await;
        // Read before connecting: a sign-in changed meanwhile is another one.
        let sign_in = self
            .vault()
            .map_or(0, |vault| vault.mcp_sign_in_changes(&share.server));
        if let Some(live) = held.as_ref()
            && live.revision == share.revision
            && live.sign_in == sign_in
        {
            return Ok(live.connections.clone());
        }
        *held = None;
        let server = self
            .local_servers()?
            .into_iter()
            .map(|(s, _)| s)
            .find(|s| s.id == share.server)
            .ok_or(DENIED)?;
        if self.host_state(&server).await == SpaceToolState::SignIn {
            return Err(SIGN_IN.into());
        }
        let connections = crate::mcp::connect_with_capability_and_vault(
            "space-tools",
            std::slice::from_ref(&server),
            None,
            self.vault(),
        )
        .await;
        if !connections.failed.is_empty() {
            return Err(NOT_STARTED.into());
        }
        let connections = Arc::new(connections);
        *held = Some(Live {
            server: share.server.clone(),
            revision: share.revision,
            sign_in,
            connections: connections.clone(),
        });
        Ok(connections)
    }

    fn drop_upstream(&self, share: &str) {
        if let Ok(mut held) = self.shares.upstream.slot(share).try_lock() {
            *held = None;
        }
    }

    pub(super) async fn list_for(
        &self,
        who: &Teammate,
        server: &str,
        revision: u64,
    ) -> Result<Value, String> {
        let share = self.granted(who, server, revision)?;
        let connections = self.upstream(&share).await?;
        let tools: Vec<Value> = connections
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.remote_name(),
                    "description": clip(&tool.description, super::gateway::DESCRIPTION),
                    "inputSchema": tool.parameters,
                })
            })
            // The asking desk refuses the whole answer for one tool it
            // cannot show an agent, so that tool is left out here.
            .filter(super::gateway::fits)
            .take(MOST_TOOLS)
            .collect();
        // Checked again after the connection, which can take a while.
        self.granted(who, server, revision)?;
        Ok(json!({ "tools": tools }))
    }

    /// Runs one call for a teammate on another desk, once. Its id is
    /// recorded before anything is sent to the server, so the same id
    /// never runs twice, and a lost answer leaves `uncertain` for review.
    #[expect(
        clippy::too_many_arguments,
        reason = "one call, as the link carries it"
    )]
    pub(super) async fn call_for(
        &self,
        who: &Teammate,
        call: &str,
        server: &str,
        revision: u64,
        tool: &str,
        arguments: serde_json::Map<String, Value>,
        stop: &CancellationToken,
    ) -> Result<Value, String> {
        let share = self.granted(who, server, revision)?;
        if tool.is_empty() || tool.len() > 64 {
            return Err(DENIED.into());
        }
        let stop = stop.child_token();
        {
            let mut running = lock(&self.shares.running);
            if running.len() >= RUNNING || running.contains_key(call) {
                return Err(BUSY.into());
            }
            running.insert(call.to_owned(), (share.id.clone(), stop.clone()));
        }
        let _running = Running {
            remote: self,
            call: call.to_owned(),
        };
        let journal = Journal::at(&self.root, JOURNAL)?;
        journal.reserve(&Record {
            id: call,
            grant: &share.id,
            peer: &who.desk,
            teammate: &who.persona,
            turn: call,
            action: tool,
            incoming: true,
        })?;
        let connections = match self.upstream(&share).await {
            Ok(connections) => connections,
            Err(why) => {
                journal.finish(call, "failed")?;
                return Err(why);
            }
        };
        let Some(upstream) = connections.tools.iter().find(|t| t.remote_name() == tool) else {
            journal.finish(call, "denied")?;
            return Err(NO_TOOL.into());
        };
        // The grant could have been withdrawn while the connection was made.
        if stop.is_cancelled() || self.granted(who, server, revision).is_err() {
            journal.finish(call, "cancelled")?;
            return Err(DENIED.into());
        }
        let answered = tokio::select! {
            biased;
            () = stop.cancelled() => None,
            answered = tokio::time::timeout(CALL_WITHIN, upstream.call(Value::Object(arguments))) => answered.ok(),
        };
        let content = match answered {
            Some(Ok(content)) => {
                journal.finish(call, "done")?;
                bounded(&content.text, &content.images, false)
            }
            Some(Err(CallError::Tool(text))) => {
                journal.finish(call, "failed")?;
                bounded(&text, &[], true)
            }
            // The server went away or never answered: it may have acted.
            Some(Err(CallError::Transport { .. })) => {
                self.drop_upstream(&share.id);
                return Err(UNKNOWN.into());
            }
            None => return Err(UNKNOWN.into()),
        };
        Ok(content)
    }

    /// Tells each connected member desk that what this desk shares moved,
    /// once per revision. The desk asks for the catalog itself.
    pub(super) fn tell_members(self: &Arc<Self>, revision: u64) {
        let told = &self.shares.seen.told;
        if told.swap(revision, std::sync::atomic::Ordering::SeqCst) == revision {
            return;
        }
        let Ok(links) = self.link_registry() else {
            return;
        };
        for (desk, _, _, generation) in self.tool_peers() {
            let links = links.clone();
            let id = Uuid::new_v4().to_string();
            let request = json!({"jsonrpc":"2.0","id":id,"method":"hotline/tools","params":{"action":"changed"}});
            tokio::spawn(async move {
                let ask = links.desk_request(&desk, generation, "space", &id, request);
                let _ = tokio::time::timeout(Duration::from_secs(5), ask).await;
            });
        }
    }
}

/// Clears this desk's record of a call when its answer leaves.
struct Running<'a> {
    remote: &'a Remote,
    call: String,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        lock(&self.remote.shares.running).remove(&self.call);
    }
}

fn clip(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_owned();
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// A result cut to what one link frame carries.
fn bounded(text: &str, images: &[crate::mcp::CallImage], error: bool) -> Value {
    let mut said = clip(text, TEXT);
    if said.len() < text.len() {
        said.push_str(CUT);
    }
    let mut room = IMAGES;
    let mut kept = Vec::new();
    for image in images.iter().take(MOST_IMAGES) {
        if image.data.len() > room {
            said.push_str(CUT);
            break;
        }
        room -= image.data.len();
        kept.push(json!({"data": image.data, "mimeType": clip(&image.mime_type, 64)}));
    }
    json!({"text": said, "images": kept, "isError": error})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_fits_one_link_frame_whatever_the_server_returns() {
        let image = crate::mcp::CallImage {
            data: "A".repeat(200 * 1024),
            mime_type: "image/png".into(),
        };
        let text = "é".repeat(TEXT);
        let value = bounded(&text, &vec![image; 6], false);
        let frame = value.to_string();
        assert!(frame.len() < 900 * 1024, "{}", frame.len());
        assert_eq!(value["images"].as_array().unwrap().len(), 2);
        assert!(value["text"].as_str().unwrap().ends_with(CUT));
        assert_eq!(bounded("small", &[], true)["isError"], true);
    }
}
