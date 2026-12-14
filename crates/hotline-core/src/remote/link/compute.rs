//! A Space computer has one controller and one place its disk lives.
//! Placement is committed on Home before a start is transmitted. A lost
//! reply, disabled host or missing disk can never send it somewhere else.
mod host;
mod place;
mod route;
pub(crate) use route::Route;

use super::*;
use crate::computer::{Computer, Ready};
use crate::contract::{
    ComputeHost, ComputerChoice, ComputerRuntime, HostPin, HostState, HostedComputer, LinkSide,
    Persona, PersonaComputer, SpaceComputers, SpaceMemberKind,
};
use crate::credentials::private_read;
use crate::members::{Member, Members};
use std::collections::BTreeMap;

const UNAVAILABLE: &str = "The Space computer is unavailable. Its files stay on the assigned desk.";
const OFFLINE: &str = "Waiting for the assigned desk to reconnect. Its computer will stay there.";
const NO_HOST: &str = "No desk can host this computer yet. Offer a desk with a running container runtime, 2 CPUs and 4 GB of memory.";
const INVALID: &str = "The Space or its members changed. Open Space computers again.";
const STORAGE: &str = "The computer’s storage could not be verified. It has been left in place.";
const DENIED: &str = "This desk has not offered a computer to this Home.";
const NO_CONTROLLER: &str = "Manage Space computers on Home.";
const HELD: &str = "This computer already has files on another desk. Its storage stays there.";
const DISABLED: &str = "This Space computer is turned off.";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Authority {
    root: String,
    home: HostPin,
    host: HostPin,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    root: String,
    home: HostPin,
    who: String,
    id: String,
    pin: Option<HostPin>,
    assigned: Option<HostPin>,
}

impl Plan {
    fn assignment(&self) -> Option<Authority> {
        Some(Authority {
            root: self.root.clone(),
            home: self.home.clone(),
            host: self.assigned.clone()?,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Disk {
    authority: Authority,
    who: String,
    name: String,
    runtime: ComputerRuntime,
    container: String,
    proof: String,
    created: bool,
    /// Set on disk BEFORE launch. An unclean exit means it might be running.
    started: bool,
    /// Fences a delayed start from before the most recent stop.
    epoch: u64,
    paused: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    offer: Option<Authority>,
    /// Stop also fences a start in flight before the first reservation.
    #[serde(default)]
    fence: u64,
    plans: BTreeMap<String, Plan>,
    disks: BTreeMap<String, Disk>,
}

struct Running {
    generation: u64,
    handle: String,
    endpoint: Ready,
    stop: CancellationToken,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

pub(in crate::remote) struct Compute {
    file: Mutex<()>,
    hosting: AsyncMutex<()>,
    placing: AsyncMutex<()>,
    machines: std::sync::OnceLock<Computer>,
    running: Mutex<HashMap<String, Running>>,
    client: std::sync::OnceLock<reqwest::Client>,
}

impl Default for Compute {
    fn default() -> Self {
        Self {
            file: Mutex::default(),
            hosting: AsyncMutex::default(),
            placing: AsyncMutex::default(),
            machines: std::sync::OnceLock::new(),
            running: Mutex::default(),
            client: std::sync::OnceLock::new(),
        }
    }
}

impl Compute {
    fn machines(&self) -> &Computer {
        self.machines.get_or_init(Computer::new)
    }
}

#[cfg(all(test, unix))]
impl Remote {
    pub(in crate::remote) fn install_host_runtime(&self, runtime: Computer) {
        assert!(self.compute.machines.set(runtime).is_ok());
    }
    #[cfg(target_os = "macos")]
    pub(in crate::remote) fn fixture_stopped(&self, workload: &str) -> bool {
        self.catalogue()
            .unwrap()
            .disks
            .get(workload)
            .is_some_and(|disk| disk.created && !disk.started)
    }

    #[cfg(target_os = "macos")]
    pub(in crate::remote) async fn discard_fixture(&self, workload: &str) {
        let Some(disk) = self.catalogue().unwrap().disks.remove(workload) else {
            return;
        };
        eprintln!("Reclaiming disposable test disk {}", disk.container);
        assert!(!disk.started);
        self.compute
            .machines()
            .discard_test_disk(disk.runtime, &disk.container, &disk.proof)
            .await;
    }
}

pub(super) fn pin(m: &Member) -> HostPin {
    HostPin {
        desk: m.subject.id.clone(),
        admission: m.admission.clone(),
    }
}

fn label(m: &Member) -> String {
    let name = m.subject.name.as_deref().unwrap_or_default();
    if name.trim().is_empty() {
        format!("Desk {}", m.subject.id.chars().take(6).collect::<String>())
    } else {
        linked::plain(name, 64)
    }
}

fn load(root: &Path) -> Result<Book, String> {
    match private_read(&root.join("space-computers.json")) {
        Ok(f) => serde_json::from_reader(f).map_err(|_| STORAGE.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Book::default()),
        Err(_) => Err(STORAGE.into()),
    }
}

impl Remote {
    /// Re-read at every commit. An error after the rename must never
    /// convince a retry that a reservation is still free.
    fn edit_book<T>(
        &self,
        update: impl FnOnce(&mut Book) -> Result<T, String>,
    ) -> Result<T, String> {
        let _file = lock(&self.compute.file);
        let mut book = load(&self.root)?;
        let out = update(&mut book)?;
        atomic_write(
            &self.root.join("space-computers.json"),
            &serde_json::to_vec(&book).map_err(|_| STORAGE)?,
        )
        .map_err(|_| STORAGE)?;
        Ok(out)
    }

    fn catalogue(&self) -> Result<Book, String> {
        let _file = lock(&self.compute.file);
        load(&self.root)
    }

    fn compute_members(&self) -> Result<(Members, HostPin, HostPin), String> {
        let (_, members, key) = self.membership().ok_or(INVALID)?;
        let home = self.home_member(&members).ok_or(NO_CONTROLLER)?;
        let me = pin(members.trusts(&key).ok_or(INVALID)?);
        if me.desk != self.status_desktop_id()
            || !members.comms
            || self
                .agents()?
                .parts
                .sessions
                .upgrade()
                .is_none_or(|r| r.held_after_restore() || r.closing())
        {
            return Err(INVALID.into());
        }
        Ok((members, home, me))
    }

    fn here(&self) -> Result<Authority, String> {
        let (members, home, host) = self.compute_members()?;
        Ok(Authority {
            root: members.root().into(),
            home,
            host,
        })
    }

    fn authority(&self, expected: &Authority, at_home: bool) -> Result<(), String> {
        let (members, home, me) = self.compute_members()?;
        if members.root() != expected.root
            || home != expected.home
            || me != *if at_home { &home } else { &expected.host }
            || !members.desks.iter().any(|m| pin(m) == expected.host)
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    pub(super) fn compute_peer(&self, peer: &HostPin, root: &str) -> Result<u64, String> {
        if home_pending(&self.root) {
            return Err(OFFLINE.into());
        }
        self.live_space_peer(peer, root)
    }

    pub(super) fn live_space_peer(&self, peer: &HostPin, root: &str) -> Result<u64, String> {
        let links = self.link_registry()?;
        let desk = &peer.desk;
        let (_, members, _) = self.membership().ok_or(INVALID)?;
        let record = linked::confirmed_record(&self.agents()?.log, desk).ok_or(OFFLINE)?;
        let key = record.key.ok_or(INVALID)?;
        if members.root() != root
            || members
                .trusts(&key)
                .is_none_or(|m| m.kind == SpaceMemberKind::Phone || pin(m) != *peer)
            || self.agents()?.room.link_side(desk) != Some(LinkSide::On)
            || links.theirs(desk) != Some(LinkSide::On)
            || links.members_root(desk).as_deref() != Some(root)
            || links.takes(desk, linked::SPACE_COMPUTE) != Some(true)
        {
            return Err(OFFLINE.into());
        }
        links.live_generation(desk).ok_or_else(|| OFFLINE.into())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    Check,
    Inspect,
    Start {
        epoch: u64,
        name: String,
    },
    Stop {
        epoch: u64,
    },
    Request {
        handle: String,
        packet: route::Packet,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Demand {
    authority: Authority,
    action: Action,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    state: HostState,
    #[serde(default)]
    epoch: u64,
    #[serde(default)]
    handle: Option<String>,
    #[serde(default)]
    payload: Option<route::Response>,
}

impl Report {
    fn new(state: HostState) -> Self {
        Self {
            state,
            epoch: 0,
            handle: None,
            payload: None,
        }
    }
}

impl ProjectChannel {
    pub(super) async fn space_computer(
        self,
        desk: &str,
        who: &str,
        id: &str,
        request: Value,
    ) -> Result<Value, String> {
        if request["jsonrpc"] != "2.0"
            || !crate::hands::uuid(id)
            || self.cancel.is_cancelled()
            || self.route.is_cancelled()
            || !crate::paths::valid_persona_id(who)
        {
            return Err(DENIED.into());
        }
        let body: Demand = serde_json::from_value(request["params"].clone()).map_err(|_| DENIED)?;
        let a = &body.authority;
        let remote = &self.remote;
        remote.authority(a, false)?;
        let link = linked::confirmed_record(&remote.agents()?.log, desk).ok_or(INVALID)?;
        if a.root != self.root
            || a.home.desk != desk
            || a.host.desk == desk
            || link.key.as_deref() != Some(&self.key)
            || remote.compute_peer(&a.home, &a.root)? != self.generation
        {
            return Err(DENIED.into());
        }
        let result = remote
            .host_request(a, who, id, body.action, self.cancel.clone())
            .await?;
        if self.cancel.is_cancelled()
            || self.route.is_cancelled()
            || remote.compute_peer(&a.home, &a.root)? != self.generation
        {
            return Err(OFFLINE.into());
        }
        Ok(json!({"jsonrpc":"2.0","id":request["id"],"result":result}))
    }
}
