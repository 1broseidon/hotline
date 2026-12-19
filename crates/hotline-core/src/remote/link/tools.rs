//! MCP servers shared with a Space. The desk that runs a server keeps its
//! command, address, headers, environment, vault entries and sign-ins, and
//! runs every call. Another desk learns only a stable id, a name, the
//! host's admission, a revision and whether it can answer.
//!
//! Sharing makes a server visible to every desk in the Space that advertises
//! `space-mcp-v2`. Each teammate's own desk enforces its local `mcpPolicy`
//! before exposing the server's loopback door, while the host checks Space
//! membership, admission, `space-mcp-v2`, `ShareScope::Space`, and revision
//! on every list and call over the same encrypted link under `space-mcp-v1`,
//! apart from project tools and Space computers. Legacy Beta 5-8 shares (no
//! `scope` field) are disabled on upgrade rather than expanded Space-wide.
//!
//! The requesting desk keeps the last catalog it heard from each host, so
//! a teammate's session can start while that host sleeps and its tools say
//! Offline until it wakes. Only a change to what a teammate was granted (a
//! grant, an unshare, a removal or a new revision) restarts its session. A
//! call is never repeated: a reply lost after the request left reads
//! Outcome unknown, and both desks keep the call id.

mod gateway;
mod host;
mod seen;
pub(super) use seen::Seen;

use super::project::Binding;
use super::*;
use crate::contract::{DeskTeammate, LocalTool, SpaceMemberKind, SpaceToolState, SpaceTools};
use crate::credentials::private_read;
use crate::mcp::McpServer;

/// Canonical policy and MCP server id for a Space-shared server, binding the
/// offer UUID to its exact host desk and admission record.
pub(crate) fn shared_server_id(host: &str, admission: &str, id: &str) -> String {
    format!("space:{host}:{admission}:{id}")
}

/// Whether `raw` is a canonical `space:<host>:<admission>:<uuid>` shared server id.
pub(crate) fn is_shared_server_id(raw: &str) -> bool {
    let mut parts = raw.splitn(4, ':');
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some("space"), Some(host), Some(admission), Some(id))
            if crate::linked::valid_desk_id(host)
                && admission.len() == 64
                && admission.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                && crate::hands::uuid(id)
    )
}

/// Filters heard Space-shared entries against a teammate's local `mcpPolicy`
/// before capping or starting loopback gateways. Only the canonical
/// host+admission+id binding matches in `PolicyMode::Some`.
fn filter_entries(
    entries: Vec<seen::Entry>,
    policy: &crate::contract::McpPolicy,
) -> Vec<seen::Entry> {
    match policy.mode {
        crate::contract::PolicyMode::None => Vec::new(),
        crate::contract::PolicyMode::All => entries,
        crate::contract::PolicyMode::Some => entries
            .into_iter()
            .filter(|entry| {
                let bound = shared_server_id(&entry.host, &entry.admission, &entry.id);
                policy.server_ids.iter().any(|id| id == &bound)
            })
            .collect(),
    }
}

/// Fixed sentences cross the link, never a server's own error text, which
/// can name a command, a path or an address.
pub(super) const DENIED: &str = "This shared server is not available to this teammate.";
pub(super) const STALE: &str =
    "This shared server changed on its desk. Its tools refresh when the teammate restarts.";
pub(super) const SIGN_IN: &str =
    "This shared server needs a sign-in on the desk that runs it. Nothing was run.";
pub(super) const NOT_STARTED: &str =
    "This shared server could not start on the desk that runs it. Nothing was run.";
pub(super) const BUSY: &str = "The desk that runs this server is busy. Nothing was run.";
pub(super) const NO_TOOL: &str = "This shared server has no tool by that name. Nothing was run.";
/// The host sent the call on and had no answer to give back.
pub(super) const UNKNOWN: &str = "The shared server stopped before it answered.";
const STORAGE: &str = "Shared server settings could not be read.";
const NO_SPACE: &str = "Join a Space to share tools.";

/// The private book of what this desk shares, outside backups and the room log.
const BOOK: &str = "space-tools.json";
/// Both desks record each call here, apart from project operations.
pub(super) const JOURNAL: &str = "space-tool-calls.sqlite3";
const MOST_SHARED: usize = 64;

/// How often each desk settles its own book and looks for catalogs it has
/// not heard on the current channel. A change wakes it at once.
const TICK: Duration = if cfg!(test) {
    Duration::from_millis(150)
} else {
    Duration::from_secs(2)
};

#[derive(Default)]
pub(in crate::remote) struct Shares {
    file: Mutex<()>,
    upstream: host::Upstreams,
    /// Calls this desk runs for others now, by call id: the share id and the
    /// cancellation token that stops it when unshared.
    running: Mutex<HashMap<String, (String, CancellationToken)>>,
    seen: Seen,
    wake: Arc<tokio::sync::Notify>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ShareScope {
    #[default]
    Legacy,
    Space,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    /// The server's id in the Space. It never changes while shared.
    id: String,
    /// Its id in this desk's `mcpServers`.
    server: String,
    name: String,
    revision: u64,
    /// The public definition it was shared with; a change advances the
    /// revision so no desk calls it on an older list.
    fingerprint: String,
    space: String,
    root: String,
    admission: String,
    #[serde(default)]
    scope: ShareScope,
}

/// Book of servers this desk shares with the whole Space. Unknown legacy
/// fields (such as removed per-teammate `grants`) are accepted on load so
/// legacy Beta 5-8 entries deserialize as `ShareScope::Legacy` and are
/// disabled by `settle_tools` rather than silently expanded Space-wide.
#[derive(Default, Serialize, Deserialize)]
struct Book {
    /// Advances with every change another desk could see.
    revision: u64,
    shared: Vec<Shared>,
}

/// What one host says it shares, as the asking desk receives it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Offer {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) revision: u64,
    pub(super) state: SpaceToolState,
    /// The asking desk's teammates this host has chosen.
    pub(super) granted: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Catalog {
    pub(super) revision: u64,
    pub(super) servers: Vec<Offer>,
}

/// One question over the link, under `hotline/tools`.
#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Ask {
    Catalog,
    /// The host's catalog moved; ask again.
    Changed,
    List {
        server: String,
        revision: u64,
    },
    Call {
        server: String,
        revision: u64,
        tool: String,
        arguments: serde_json::Map<String, Value>,
    },
}

impl Ask {
    /// The question exactly as written: a field it does not name is
    /// refused, whatever serde would let through for a unit action.
    pub(super) fn parse(params: &Value) -> Option<Self> {
        let ask: Self = serde_json::from_value(params.clone()).ok()?;
        (serde_json::to_value(&ask).ok()? == *params).then_some(ask)
    }
}

fn load(root: &Path) -> Result<Book, String> {
    match private_read(&root.join(BOOK)) {
        Ok(file) => serde_json::from_reader(file).map_err(|_| STORAGE.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Book::default()),
        Err(_) => Err(STORAGE.into()),
    }
}

/// A name another desk sent, made safe to show.
pub(super) fn plain(name: &str) -> String {
    let name = linked::plain(name, 64);
    if name.trim().is_empty() {
        "Server".into()
    } else {
        name
    }
}

/// One desk of the Space as its current admission says it.
#[derive(Clone, PartialEq, Eq)]
struct MemberDesk {
    key: String,
    admission: String,
    id: String,
    name: String,
}

/// Where this desk stands in its Space now: the Space id, the root,
/// this desk's own admission and the other desks.
#[derive(Clone, PartialEq, Eq)]
struct Standing {
    space: String,
    root: String,
    local: String,
    members: Vec<MemberDesk>,
}

impl Standing {
    /// The admission a key holds now, with the desk it names.
    fn member(&self, key: &str) -> Option<(&str, &str)> {
        self.members
            .iter()
            .find(|m| m.key == key)
            .map(|m| (m.admission.as_str(), m.id.as_str()))
    }

    fn holds(&self, share: &Shared) -> bool {
        (&share.space, &share.root, &share.admission) == (&self.space, &self.root, &self.local)
    }
}

impl Remote {
    fn tool_standing(&self) -> Option<Standing> {
        let (space, members, me) = self.membership()?;
        let here = members.trusts(&me)?;
        if here.kind == SpaceMemberKind::Phone || here.subject.id != self.status_desktop_id() {
            return None;
        }
        Some(Standing {
            space: space.id,
            root: members.root().to_owned(),
            local: here.admission.clone(),
            members: members
                .desks
                .iter()
                .map(|m| MemberDesk {
                    key: m.subject.key.clone(),
                    admission: m.admission.clone(),
                    id: m.subject.id.clone(),
                    name: plain(m.subject.name.as_deref().unwrap_or("Desk")),
                })
                .collect(),
        })
    }

    fn local_servers(&self) -> Result<Vec<(McpServer, String)>, String> {
        let settings = crate::room::settings(&self.agents()?.log);
        let public = settings
            .get("mcpServers")
            .map(crate::mcp::public_servers)
            .unwrap_or_default();
        let fingerprint = |id: &str| {
            public
                .as_array()
                .and_then(|all| all.iter().find(|s| s["id"] == id))
                .map(|s| hash(&s.to_string()))
                .unwrap_or_default()
        };
        Ok(crate::mcp::servers(&settings)
            .into_iter()
            .map(|s| {
                let print = fingerprint(&s.id);
                (s, print)
            })
            .collect())
    }

    /// Brings the book in line with this desk's settings: legacy Beta 5-8
    /// shares and removed servers are dropped, and a changed one takes a new
    /// revision. Answers the book as it stands.
    fn settle_tools(&self) -> Result<Book, String> {
        let servers = self.local_servers()?;
        let _file = lock(&self.shares.file);
        let mut book = load(&self.root)?;
        let mut moved = false;
        book.shared.retain(|share| {
            let kept = share.scope == ShareScope::Space
                && servers.iter().any(|(s, _)| s.id == share.server);
            moved |= !kept;
            kept
        });
        let next = book.revision + 1;
        for share in &mut book.shared {
            if let Some((server, print)) = servers.iter().find(|(s, _)| s.id == share.server)
                && (share.fingerprint != *print || share.name != server.name)
            {
                share.fingerprint.clone_from(print);
                share.name.clone_from(&server.name);
                share.revision = next;
                moved = true;
            }
        }
        if moved {
            book.revision = next;
            self.save_book(&book)?;
            self.stop_withdrawn(&book);
        }
        Ok(book)
    }

    fn save_book(&self, book: &Book) -> Result<(), String> {
        let bytes = serde_json::to_vec(book).map_err(|_| STORAGE)?;
        atomic_write(&self.root.join(BOOK), &bytes).map_err(|_| STORAGE.into())
    }

    /// Re-read at every change. Ends the calls a change withdrew.
    fn edit_tools<T>(
        &self,
        change: impl FnOnce(&mut Book) -> Result<T, String>,
    ) -> Result<T, String> {
        self.settle_tools()?;
        let out = {
            let _file = lock(&self.shares.file);
            let mut book = load(&self.root)?;
            let out = change(&mut book)?;
            book.revision += 1;
            self.save_book(&book)?;
            self.stop_withdrawn(&book);
            out
        };
        self.shares.wake.notify_one();
        Ok(out)
    }

    /// Calls running under a share the book no longer holds stop now.
    fn stop_withdrawn(&self, book: &Book) {
        for (share, stop) in lock(&self.shares.running).values() {
            if !book.shared.iter().any(|s| s.id == *share) {
                stop.cancel();
            }
        }
    }

    fn tool_choices(&self) -> Result<Vec<(DeskTeammate, Binding)>, String> {
        let links = self.link_registry()?;
        let mut choices = Vec::new();
        for peer in linked::records(&self.agents()?.log) {
            let desk = &peer.desk_id;
            let (Some(key), Some(root)) = (&peer.key, links.members_root(desk)) else {
                continue;
            };
            let Some((binding, _)) = self.member_binding(desk, key, &root, linked::SPACE_MCP)
            else {
                continue;
            };
            let stamp = hash(&json!(binding).to_string());
            for row in links.roster(desk).unwrap_or_default() {
                choices.push((
                    DeskTeammate {
                        desk_id: desk.clone(),
                        persona_id: row.persona_id,
                        name: row.name,
                        desk_name: peer.shown(),
                        stamp: stamp.clone(),
                    },
                    binding.clone(),
                ));
            }
        }
        Ok(choices)
    }

    /// Settings → Tools → the Space on this desk.
    pub(crate) async fn space_tools(&self) -> Result<SpaceTools, String> {
        let standing = self.tool_standing().ok_or(NO_SPACE)?;
        let (space, _, _) = self.membership().ok_or(NO_SPACE)?;
        let book = self.settle_tools()?;
        let choices = self.tool_choices()?;
        let mut local = Vec::new();
        for (server, _) in self.local_servers()? {
            let share = book
                .shared
                .iter()
                .find(|s| s.server == server.id && standing.holds(s));
            local.push(LocalTool {
                state: self.host_state(&server).await,
                id: share.map(|s| s.id.clone()),
                server: server.id,
                name: server.name,
                grants: Vec::new(),
            });
        }
        Ok(SpaceTools {
            space: space.name,
            root: standing.root.clone(),
            here: self.status_desktop_id(),
            local,
            shared: self.heard_tools(&standing)?,
            choices: choices.into_iter().map(|(c, _)| c).collect(),
        })
    }

    /// Sharing exposes the server to every desk in the Space; each teammate's
    /// local `mcpPolicy` decides whether it can use the server.
    pub(crate) fn share_tool(&self, server: &str, shared: bool) -> Result<(), String> {
        let standing = self.tool_standing().ok_or(NO_SPACE)?;
        let (named, print) = self
            .local_servers()?
            .into_iter()
            .find(|(s, _)| s.id == server)
            .ok_or("That server is no longer in Settings.")?;
        self.edit_tools(|book| {
            let current = book.shared.iter().position(|s| s.server == server);
            match (current, shared) {
                (Some(at), true) if standing.holds(&book.shared[at]) => {}
                (current, true) => {
                    if let Some(at) = current {
                        book.shared.remove(at);
                    }
                    if book.shared.len() >= MOST_SHARED {
                        return Err("Stop sharing a server before adding another.".into());
                    }
                    book.shared.push(Shared {
                        id: Uuid::new_v4().to_string(),
                        server: server.to_owned(),
                        name: named.name.clone(),
                        revision: book.revision + 1,
                        fingerprint: print,
                        space: standing.space.clone(),
                        root: standing.root.clone(),
                        admission: standing.local.clone(),
                        scope: ShareScope::Space,
                    });
                }
                (Some(at), false) => {
                    book.shared.remove(at);
                }
                (None, false) => {}
            }
            Ok(())
        })?;
        if !shared {
            self.shares.upstream.forget(server);
        }
        Ok(())
    }

    /// Starts the loop that keeps this desk's book settled, tells member
    /// desks when it moves, and keeps the catalogs this desk has heard.
    pub(in crate::remote) fn keep_sharing_tools(self: &Arc<Self>) {
        let remote = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let Some(here) = remote.upgrade() else {
                    return;
                };
                let wake = here.shares.wake.clone();
                let mut woken = std::pin::pin!(wake.notified());
                woken.as_mut().enable();
                here.tools_tick().await;
                drop(here);
                tokio::select! {
                    () = woken => {}
                    () = tokio::time::sleep(TICK) => {}
                }
            }
        });
    }

    async fn tools_tick(self: &Arc<Self>) {
        if self.agents().is_err() {
            return;
        }
        if let Ok(book) = self.settle_tools() {
            self.tell_members(book.revision);
        }
        self.listen_for_tools().await;
    }

    /// The member desks connected now that take shared servers, with their
    /// keys and channel generations.
    fn tool_peers(&self) -> Vec<(String, String, String, u64)> {
        let (Ok(links), Ok(agents)) = (self.link_registry(), self.agents()) else {
            return Vec::new();
        };
        linked::records(&agents.log)
            .into_iter()
            .filter_map(|peer| {
                let key = peer.key.clone()?;
                let root = links.members_root(&peer.desk_id)?;
                let generation = links.live_generation(&peer.desk_id)?;
                self.member_binding(&peer.desk_id, &key, &root, linked::SPACE_MCP)?;
                Some((peer.desk_id, key, root, generation))
            })
            .collect()
    }
}

impl ProjectChannel {
    /// A shared server's catalog, tools or call, asked by a member desk.
    /// Every question is checked against this channel and the host's own
    /// book; nothing in it selects a local server by its settings id.
    pub(super) async fn space_tools(
        self,
        desk: &str,
        who: &str,
        request: Value,
    ) -> Result<Value, String> {
        let id = request["id"]
            .as_str()
            .filter(|s| crate::hands::uuid(s))
            .ok_or(DENIED)?;
        if request["jsonrpc"] != "2.0" || self.cancel.is_cancelled() || self.route.is_cancelled() {
            return Err(DENIED.into());
        }
        let ask = Ask::parse(&request["params"]).ok_or(DENIED)?;
        let remote = &self.remote;
        let current = || {
            if remote.link_registry()?.live_generation(desk) != Some(self.generation) {
                return Err(DENIED.to_owned());
            }
            remote
                .member_binding(desk, &self.key, &self.root, linked::SPACE_MCP)
                .map(|(binding, _)| binding)
                .ok_or_else(|| DENIED.to_owned())
        };
        let binding = current()?;
        let result = match ask {
            Ask::Changed => {
                remote.heard_changed(desk);
                json!({})
            }
            Ask::Catalog => json!(remote.catalog_for(desk, &binding).await?),
            Ask::List { server, revision } => {
                let teammate = Teammate::of(remote, desk, who)?;
                remote.list_for(&teammate, &server, revision).await?
            }
            Ask::Call {
                server,
                revision,
                tool,
                arguments,
            } => {
                let teammate = Teammate::of(remote, desk, who)?;
                remote
                    .call_for(
                        &teammate,
                        id,
                        &server,
                        revision,
                        &tool,
                        arguments,
                        &self.cancel,
                    )
                    .await?
            }
        };
        current()?;
        Ok(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

/// A teammate on a member desk, as one channel proved it.
pub(super) struct Teammate {
    desk: String,
    persona: String,
}

impl Teammate {
    fn of(remote: &Remote, desk: &str, who: &str) -> Result<Self, String> {
        let listed = remote
            .link_registry()?
            .roster(desk)
            .is_some_and(|rows| rows.iter().any(|row| row.persona_id == who));
        if !crate::paths::valid_persona_id(who) || !listed {
            return Err(DENIED.into());
        }
        Ok(Self {
            desk: desk.to_owned(),
            persona: who.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests;
