//! What this desk has heard other desks share: the last catalog from each
//! host, kept through restarts so a teammate can start while its host
//! sleeps, and the tool lists a host gave each granted teammate.
use super::*;
use crate::contract::{SharedTool, SpaceToolState};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::AtomicU64;

const HEARD: &str = "space-tools-heard.json";
/// A catalog is asked again on each new channel, when its host says it
/// moved, and at least this often besides.
const REFRESH: Duration = Duration::from_secs(60);
/// A host that did not answer, or refused, is asked again this much later,
/// not on every tick: a desk that is asleep, leaving or not yet a member
/// would otherwise be sent a request every two seconds for as long as its
/// channel stays open.
const RETRY: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(15)
};
const ASK_WITHIN: Duration = Duration::from_secs(5);
pub(super) const LIST_WITHIN: Duration = Duration::from_secs(15);
const MOST_GRANTED: usize = 200;

#[derive(Default)]
pub(in crate::remote) struct Seen {
    /// The book revision this desk last told its member desks about.
    pub(super) told: AtomicU64,
    file: Mutex<()>,
    watch: Mutex<Watch>,
}

#[derive(Default)]
struct Watch {
    /// The channel generation each host was last asked on, when, and
    /// whether it answered with a catalog.
    asked: HashMap<String, (u64, std::time::Instant, bool)>,
    stale: HashSet<String>,
    /// The granted servers each teammate's running start was given. Only a
    /// start that has them can be out of date, so only it restarts.
    started: HashMap<String, Vec<Entry>>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Heard {
    root: String,
    hosts: BTreeMap<String, Host>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Host {
    key: String,
    admission: String,
    name: String,
    revision: u64,
    servers: Vec<Offer>,
    /// Tool lists by `server/revision/teammate`, as the host listed them
    /// after checking that teammate's grant.
    tools: BTreeMap<String, Vec<Value>>,
}

/// One shared server a teammate here may use, as last heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) host: String,
    pub(super) key: String,
    pub(super) admission: String,
    pub(super) host_name: String,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) revision: u64,
}

fn tools_key(server: &str, revision: u64, persona: &str) -> String {
    format!("{server}/{revision}/{persona}")
}

/// A catalog another desk sent, refused whole if any part of it is not
/// what this desk would send.
pub(super) fn checked(catalog: Catalog) -> Option<Catalog> {
    let ok = catalog.servers.len() <= MOST_SHARED
        && catalog.servers.iter().all(|s| {
            crate::hands::uuid(&s.id)
                && matches!(s.state, SpaceToolState::Ready | SpaceToolState::SignIn)
                && s.granted.len() <= MOST_GRANTED
                && s.granted.iter().all(|p| crate::paths::valid_persona_id(p))
        });
    ok.then(|| Catalog {
        revision: catalog.revision,
        servers: catalog
            .servers
            .into_iter()
            .map(|s| Offer {
                name: plain(&s.name),
                ..s
            })
            .collect(),
    })
}

impl Remote {
    fn read_heard(&self) -> Heard {
        let _file = lock(&self.shares.seen.file);
        private_read(&self.root.join(HEARD))
            .ok()
            .and_then(|file| serde_json::from_reader(file).ok())
            .unwrap_or_default()
    }

    /// Hosts no longer in this Space, or holding another admission, are
    /// forgotten with all they shared.
    fn edit_heard(&self, standing: &Standing, change: impl FnOnce(&mut Heard)) {
        let _file = lock(&self.shares.seen.file);
        let path = self.root.join(HEARD);
        let mut heard: Heard = private_read(&path)
            .ok()
            .and_then(|file| serde_json::from_reader(file).ok())
            .unwrap_or_default();
        // What is on disk now. A tick that changes nothing writes nothing:
        // this runs every two seconds on every desk for as long as it is up.
        let before = serde_json::to_value(&heard).ok();
        if heard.root != standing.root {
            heard = Heard {
                root: standing.root.clone(),
                hosts: BTreeMap::new(),
            };
        }
        change(&mut heard);
        heard
            .hosts
            .retain(|desk, host| standing.member(&host.key) == Some((&host.admission, desk)));
        if path.exists() && before.is_some() && serde_json::to_value(&heard).ok() == before {
            return;
        }
        if let Ok(bytes) = serde_json::to_vec(&heard)
            && atomic_write(&path, &bytes).is_err()
        {
            eprintln!("[tools] the shared servers heard from other desks could not be saved");
        }
    }

    /// A host said its catalog moved.
    pub(super) fn heard_changed(&self, desk: &str) {
        lock(&self.shares.seen.watch).stale.insert(desk.to_owned());
        self.shares.wake.notify_one();
    }

    /// Asks each connected host whose catalog is due, keeps what it says,
    /// and restarts any teammate whose granted servers moved.
    pub(super) async fn listen_for_tools(self: &Arc<Self>) {
        let Some(standing) = self.tool_standing() else {
            return;
        };
        let due: Vec<_> = {
            let mut watch = lock(&self.shares.seen.watch);
            self.tool_peers()
                .into_iter()
                .filter(|(desk, _, _, generation)| {
                    let stale = watch.stale.remove(desk);
                    stale
                        || watch.asked.get(desk).is_none_or(|(asked, at, answered)| {
                            asked != generation
                                || at.elapsed() >= if *answered { REFRESH } else { RETRY }
                        })
                })
                .collect()
        };
        let heard = futures_util::future::join_all(due.into_iter().map(
            |(desk, key, _, generation)| async move {
                let catalog = self.ask_catalog(&desk, generation).await;
                (desk, key, generation, catalog)
            },
        ))
        .await;
        for (desk, key, generation, catalog) in heard {
            // Every attempt is written down first, so one that fails waits
            // its turn like any other.
            lock(&self.shares.seen.watch)
                .asked
                .insert(desk.clone(), (generation, std::time::Instant::now(), false));
            let Some(catalog) = catalog else { continue };
            let Some((admission, _)) = standing.member(&key) else {
                continue;
            };
            let admission = admission.to_owned();
            // The person's own name for the link, else the desk's.
            let name = self
                .agents()
                .ok()
                .and_then(|agents| linked::record(&agents.log, &desk))
                .map(|record| plain(&record.shown()))
                .or_else(|| {
                    standing
                        .members
                        .iter()
                        .find(|m| m.key == key)
                        .map(|m| m.name.clone())
                })
                .unwrap_or_default();
            self.edit_heard(&standing, |heard| {
                let kept = heard
                    .hosts
                    .get(&desk)
                    .filter(|h| h.key == key && h.admission == admission);
                if kept.is_some_and(|h| h.revision > catalog.revision) {
                    return;
                }
                let tools = kept.map(|h| h.tools.clone()).unwrap_or_default();
                let wanted: HashSet<String> = catalog
                    .servers
                    .iter()
                    .map(|s| tools_key(&s.id, s.revision, "space"))
                    .collect();
                heard.hosts.insert(
                    desk.clone(),
                    Host {
                        key: key.clone(),
                        admission: admission.clone(),
                        name: name.clone(),
                        revision: catalog.revision,
                        servers: catalog.servers.clone(),
                        tools: tools
                            .into_iter()
                            .filter(|(k, _)| wanted.contains(k))
                            .collect(),
                    },
                );
            });
            lock(&self.shares.seen.watch)
                .asked
                .insert(desk.clone(), (generation, std::time::Instant::now(), true));
            // List each shared server's tools once while the host is online.
            let missing: Vec<(String, u64)> = {
                let heard = self.read_heard();
                heard
                    .hosts
                    .get(&desk)
                    .map(|h| {
                        h.servers
                            .iter()
                            .filter(|s| {
                                !h.tools.contains_key(&tools_key(&s.id, s.revision, "space"))
                            })
                            .map(|s| (s.id.clone(), s.revision))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let any_persona = self
                .agents()
                .ok()
                .and_then(|a| crate::room::roster(&a.log).into_iter().next().map(|p| p.id));
            if let Some(persona) = any_persona {
                for (server, revision) in missing {
                    if let Ok(tools) = self
                        .ask_tools(&desk, generation, &persona, &server, revision)
                        .await
                    {
                        self.keep_tools(&standing, &desk, &server, revision, "space", tools);
                    }
                }
            }
        }
        // Forget hosts that left, even when nobody was asked.
        self.edit_heard(&standing, |_| {});
        self.restart_moved();
    }

    async fn ask_catalog(&self, desk: &str, generation: u64) -> Option<Catalog> {
        let id = Uuid::new_v4().to_string();
        let request =
            json!({"jsonrpc":"2.0","id":id,"method":"hotline/tools","params":{"action":"catalog"}});
        let links = self.link_registry().ok()?;
        let ask = links.desk_request(desk, generation, "space", &id, request);
        let mut answer = tokio::time::timeout(ASK_WITHIN, ask).await.ok()?.ok()?;
        if answer["jsonrpc"] != "2.0" || answer["id"] != id.as_str() {
            return None;
        }
        checked(serde_json::from_value(answer["result"].take()).ok()?)
    }

    /// One teammate's tools on one host, asked over the current channel.
    pub(super) async fn ask_tools(
        &self,
        desk: &str,
        generation: u64,
        persona: &str,
        server: &str,
        revision: u64,
    ) -> Result<Vec<Value>, Option<String>> {
        let id = Uuid::new_v4().to_string();
        let request = json!({"jsonrpc":"2.0","id":id,"method":"hotline/tools",
            "params":{"action":"list","server":server,"revision":revision}});
        let links = self.link_registry().map_err(|_| None)?;
        let ask = links.desk_request(desk, generation, persona, &id, request);
        let mut answer = match tokio::time::timeout(LIST_WITHIN, ask).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(linked::CallError::Refused(why))) => return Err(Some(why)),
            _ => return Err(None),
        };
        if answer["jsonrpc"] != "2.0" || answer["id"] != id.as_str() {
            return Err(None);
        }
        let tools = answer["result"]["tools"].take();
        let tools: Vec<Value> = serde_json::from_value(tools).map_err(|_| None)?;
        if tools.len() > 64 || !tools.iter().all(super::gateway::fits) {
            return Err(None);
        }
        Ok(tools)
    }

    pub(super) fn keep_tools(
        &self,
        standing: &Standing,
        desk: &str,
        server: &str,
        revision: u64,
        _persona: &str,
        tools: Vec<Value>,
    ) {
        self.edit_heard(standing, |heard| {
            if let Some(host) = heard.hosts.get_mut(desk)
                && host
                    .servers
                    .iter()
                    .any(|s| s.id == server && s.revision == revision)
            {
                host.tools
                    .insert(tools_key(server, revision, "space"), tools);
            }
        });
    }

    pub(super) fn kept_tools(&self, entry: &Entry, _persona: &str) -> Option<Vec<Value>> {
        self.read_heard()
            .hosts
            .get(&entry.host)
            .filter(|h| h.admission == entry.admission)?
            .tools
            .get(&tools_key(&entry.id, entry.revision, "space"))
            .cloned()
    }

    /// All servers shared by active Space member desks under their current
    /// admission. Local `mcpPolicy` decides which teammates may use them.
    pub(super) fn granted_here(&self, _persona: &str) -> Vec<Entry> {
        let Some(standing) = self.tool_standing() else {
            return Vec::new();
        };
        let heard = self.read_heard();
        if heard.root != standing.root {
            return Vec::new();
        }
        let mut entries = Vec::new();
        for (desk, host) in &heard.hosts {
            if standing.member(&host.key) != Some((&host.admission, desk)) {
                continue;
            }
            for offer in &host.servers {
                entries.push(Entry {
                    host: desk.clone(),
                    key: host.key.clone(),
                    admission: host.admission.clone(),
                    host_name: host.name.clone(),
                    id: offer.id.clone(),
                    name: offer.name.clone(),
                    revision: offer.revision,
                });
            }
        }
        entries
    }

    /// What a start of `persona` was given, to compare with what it is
    /// granted later.
    pub(super) fn started_with(&self, persona: &str, entries: Vec<Entry>) {
        lock(&self.shares.seen.watch)
            .started
            .insert(persona.to_owned(), entries);
    }

    /// Whether `persona` is granted other servers now than `had`, what its
    /// start was given.
    fn grants_moved(&self, persona: &str, had: &[Entry]) -> bool {
        let policy = self.agents().ok().and_then(|agents| {
            crate::room::roster(&agents.log)
                .into_iter()
                .find(|p| p.id == persona)
                .map(|p| p.mcp_policy)
        });
        policy
            .map(|policy| filter_entries(self.granted_here(persona), &policy))
            .unwrap_or_default()
            != had
    }

    /// A teammate whose start was given other servers than it is granted
    /// now is restarted, so its agent lists tools again. A host gone
    /// offline is still granted, and restarts nobody. Nor is a teammate
    /// restarted twice: the change that moved its grants may be restarting
    /// it already, so its turn at the start gate looks at what its newest
    /// start was given.
    pub(in crate::remote) fn restart_moved(self: &Arc<Self>) {
        let started: Vec<(String, Vec<Entry>)> = lock(&self.shares.seen.watch)
            .started
            .iter()
            .map(|(persona, had)| (persona.clone(), had.clone()))
            .collect();
        let moved: Vec<String> = started
            .into_iter()
            .filter(|(persona, had)| self.grants_moved(persona, had))
            .map(|(persona, _)| persona)
            .collect();
        if moved.is_empty() {
            return;
        }
        let Some(room) = self.agents().ok().and_then(|a| a.parts.sessions.upgrade()) else {
            return;
        };
        for persona in moved {
            // Its next start says what it was given; until then nothing
            // is owed, so a failed restart is not retried every tick.
            lock(&self.shares.seen.watch).started.remove(&persona);
            let (room, remote) = (room.clone(), self.clone());
            tokio::spawn(async move {
                let still = || {
                    let had = lock(&remote.shares.seen.watch)
                        .started
                        .get(&persona)
                        .cloned();
                    // A start since says what it was given; with none, the
                    // restart is still owed.
                    had.is_none_or(|had| remote.grants_moved(&persona, &had))
                };
                if let Err(e) = room.reattach_if(&persona, still).await {
                    eprintln!("[tools] {persona} did not restart for a shared server: {e}");
                }
            });
        }
    }

    /// Other desks' shared servers for the window, said as this desk can
    /// see them now.
    pub(super) fn heard_tools(&self, standing: &Standing) -> Result<Vec<SharedTool>, String> {
        let heard = self.read_heard();
        if heard.root != standing.root {
            return Ok(Vec::new());
        }
        let links = self.link_registry()?;
        let roster: HashSet<String> = crate::room::roster(&self.agents()?.log)
            .into_iter()
            .map(|p| p.id)
            .collect();
        let mut shared = Vec::new();
        for (desk, host) in &heard.hosts {
            if standing.member(&host.key) != Some((&host.admission, desk)) {
                continue;
            }
            let connected = links.live_generation(desk).is_some();
            let takes = links.takes(desk, linked::SPACE_MCP);
            for offer in &host.servers {
                let state = match (connected, takes) {
                    (false, _) | (true, None) => SpaceToolState::Offline,
                    (true, Some(false)) => SpaceToolState::NeedsUpdate,
                    (true, Some(true)) => offer.state,
                };
                shared.push(SharedTool {
                    id: offer.id.clone(),
                    name: offer.name.clone(),
                    host: desk.clone(),
                    host_name: host.name.clone(),
                    state,
                    teammates: roster.iter().cloned().collect(),
                    policy_id: Some(shared_server_id(desk, &host.admission, &offer.id)),
                });
            }
        }
        Ok(shared)
    }
}
