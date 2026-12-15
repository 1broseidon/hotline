//! A Space computer has one controller and one place its disk lives. The
//! controller is the desk its teammate lives on; a host offers capacity to
//! the whole Space, so any desk's teammate can use any offered desk.
//! Placement is committed on the controller before a start is transmitted.
//! A lost reply, disabled host or missing disk can never send it elsewhere.
//! Only the person moves a computer: a change of desk made by hand starts
//! on the new desk and leaves the disk where it was.
mod host;
mod place;
mod route;
mod screen;
mod view;
pub(crate) use place::Wanted;
pub(crate) use route::Route;
pub(crate) use view::Frame;
#[cfg(all(test, unix))]
pub(in crate::remote) use view::Viewer;

use super::*;
use crate::computer::{Computer, Ready};
use crate::contract::{
    ComputeHost, ComputerPlace, ComputerRuntime, HostPin, HostState, HostedComputer, LinkSide,
    Persona, PersonaComputer, PlaceDesk, SpaceComputers, SpaceMemberKind,
};
use crate::credentials::private_read;
use crate::members::{Member, Members};
use std::collections::{BTreeMap, BTreeSet};

/// How long a host has to say how it is.
const CHECK: Duration = Duration::from_secs(7);
const UNAVAILABLE: &str = "The Space computer is unavailable. Its files stay on the assigned desk.";
const OFFLINE: &str = "Waiting for the assigned desk to reconnect. Its computer will stay there.";
const NO_HOST: &str = "No desk can run this computer yet. A desk needs “Run teammates’ computers here” turned on, a running container runtime, 2 CPUs and 4 GB of memory.";
const INVALID: &str =
    "The Space or its members changed. Open the teammate’s Computer settings again.";
const STORAGE: &str = "The computer’s storage could not be verified. It has been left in place.";
const DENIED: &str = "This desk has not offered a computer to this Space.";
const DISABLED: &str = "This Space computer is turned off.";
const STOPPED: &str =
    "This Space computer is not running. It starts with the teammate’s next turn.";
const UPDATE_HOST: &str = "The desk hosting this computer needs a Hotline update before its screen and files can be reached.";

/// Who may drive one hosted computer. Beta 5 named the controller `home`
/// on disk and on the link; the name is kept so existing books still read.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Authority {
    root: String,
    #[serde(rename = "home")]
    controller: HostPin,
    host: HostPin,
}

/// Capacity offered to a Space, never to one desk in it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    root: String,
    host: HostPin,
    /// An earlier offer named one Home. It is read and no longer kept.
    #[serde(default, skip_serializing)]
    home: Option<HostPin>,
}

impl Offer {
    fn covers(&self, a: &Authority) -> bool {
        self.root == a.root && self.host == a.host
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    root: String,
    #[serde(rename = "home")]
    controller: HostPin,
    who: String,
    id: String,
    pin: Option<HostPin>,
    assigned: Option<HostPin>,
}

impl Plan {
    fn assignment(&self) -> Option<Authority> {
        Some(Authority {
            root: self.root.clone(),
            controller: self.controller.clone(),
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
    offer: Option<Offer>,
    /// Stop also fences a start in flight before the first reservation.
    #[serde(default)]
    fence: u64,
    plans: BTreeMap<String, Plan>,
    disks: BTreeMap<String, Disk>,
    /// Where each teammate's computer ran before its desk was changed by
    /// hand, one plan a desk. Each disk is still on its host, and choosing
    /// that desk again returns to it. Absent until a computer is moved, so
    /// a book nobody moved a computer in reads as it always did.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    earlier: BTreeMap<String, Vec<Plan>>,
    /// Teammates whose own desk was chosen by hand, not by Automatic.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    by_hand: BTreeSet<String>,
}

struct Running {
    generation: u64,
    handle: String,
    endpoint: Ready,
    stop: CancellationToken,
    /// Open screens and file sessions. They end with this entry.
    sessions: screen::Sessions,
    /// Tool answers too large for one packet, until their controller has
    /// taken them. They end with this entry too.
    answers: route::Answers,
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
    /// The running handle each of this desk's teammates last started, for
    /// its viewers and `send_file`. The host checks it on every use.
    routes: Mutex<HashMap<String, Route>>,
    /// When the next screen or file request may leave for a host.
    pace: Mutex<Option<tokio::time::Instant>>,
    /// Tokens this desk's own window opens a Space computer's screen with.
    viewers: Mutex<crate::remote::bridge::ViewerTokens>,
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
            routes: Mutex::default(),
            pace: Mutex::default(),
            viewers: Mutex::default(),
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

    /// A desk of this desk's Space, as a placement names it.
    pub(in crate::remote) fn member_pin(&self, desk: &str) -> HostPin {
        let (_, members, _) = self.membership().unwrap();
        pin(members.desks.iter().find(|m| m.subject.id == desk).unwrap())
    }

    /// What `host` answers this desk's check about its room.
    pub(in crate::remote) async fn check_places(
        self: &Arc<Self>,
        host: &HostPin,
        root: &str,
    ) -> Option<u8> {
        let authority = Authority {
            root: root.into(),
            controller: self.member_pin(&self.status_desktop_id()),
            host: host.clone(),
        };
        let id = Uuid::new_v4().to_string();
        self.host_call(&authority, "space", &id, Action::Check, CHECK)
            .await
            .unwrap()
            .places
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

    /// No new placement or start while Home is moving: the team that
    /// controls a computer may be between desks.
    fn compute_members(&self) -> Result<(Members, HostPin), String> {
        if home_pending(&self.root) {
            return Err(OFFLINE.into());
        }
        let (_, members, key) = self.membership().ok_or(INVALID)?;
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
        Ok((members, me))
    }

    fn here(&self) -> Result<Offer, String> {
        let (members, host) = self.compute_members()?;
        Ok(Offer {
            root: members.root().into(),
            host,
            home: None,
        })
    }

    /// Both ends must be admitted desks of this Space as it stands now, and
    /// this desk must be the end the caller says it is.
    fn authority(&self, expected: &Authority, at_controller: bool) -> Result<(), String> {
        let (members, me) = self.compute_members()?;
        let desk = |p: &HostPin| {
            members
                .desks
                .iter()
                .any(|m| m.kind != SpaceMemberKind::Phone && pin(m) == *p)
        };
        if members.root() != expected.root
            || me
                != *if at_controller {
                    &expected.controller
                } else {
                    &expected.host
                }
            || !desk(&expected.controller)
            || !desk(&expected.host)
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
    /// The next part of an answer whose first part said there is more,
    /// which only a host that keeps answers says.
    Rest {
        handle: String,
        answer: String,
        offset: u64,
    },
    /// Only sent to a host that said `space-screen-v1`.
    Screen {
        handle: String,
        call: screen::Call,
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
    /// Absent from every answer a desk older than screens can be sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    screen: Option<screen::Reply>,
    /// How many more computers this host can keep, in its answer to a
    /// check. Sent only to a controller that said `space-room-v1`, so a
    /// desk from before it is never sent a field it would refuse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    places: Option<u8>,
}

impl Report {
    fn new(state: HostState) -> Self {
        Self {
            state,
            epoch: 0,
            handle: None,
            payload: None,
            screen: None,
            places: None,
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
            || a.controller.desk != desk
            || a.host.desk == desk
            || link.key.as_deref() != Some(&self.key)
            || remote.compute_peer(&a.controller, &a.root)? != self.generation
        {
            return Err(DENIED.into());
        }
        let result = remote
            .host_request(a, who, id, body.action, self.cancel.clone())
            .await?;
        if self.cancel.is_cancelled()
            || self.route.is_cancelled()
            || remote.compute_peer(&a.controller, &a.root)? != self.generation
        {
            return Err(OFFLINE.into());
        }
        Ok(json!({"jsonrpc":"2.0","id":request["id"],"result":result}))
    }
}
