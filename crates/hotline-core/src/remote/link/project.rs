//! Local policy for model-free desk tools. Nothing in a peer's message
//! selects a local folder, changes an approval or starts an agent here.
//! Nor does one turn on "Let teammates on other desks work here", answer
//! the card a first ask raises, or add a teammate to Always allowed: the
//! switch and the answers arrive only over this desk's own wire, from the
//! seats `wire/seat.rs` names, and a link's frame can only ask and wait.

mod dispatch;
mod execute;
mod work;
pub(super) use dispatch::Operations;

use super::*;
#[cfg(test)]
use crate::contract::DeskTeammate;
use crate::contract::{
    DeskAccess, DeskGrant, DeskOperation, DeskOutcome, DeskPolicy, LinkSide, SpaceMemberKind,
};
use crate::hands::{
    self, DENIED, INVALID, Input,
    journal::{Journal, Record as OperationRecord},
};
use crate::tools::{
    capability::{CapabilityEpoch, CapabilityLease},
    desk::{Caller, ProjectGrant, Request, Target},
};

const MISSING: &str = "This request is no longer waiting.";
const BUSY: &str = "This computer is busy. Check the operation status before continuing.";

/// Stored locally outside backups and the peer-visible room log. Both
/// admissions are bound, so even re-adding the same keys grants nothing.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    pub(super) space: String,
    pub(super) root: String,
    pub(super) local: String,
    pub(super) admission: String,
    pub(super) key: String,
    pub(super) target: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedGrant {
    binding: Binding,
    view: DeskGrant,
    identity: String,
}

struct Running {
    view: DeskOperation,
    window: ConsentWindow,
    answer: Option<oneshot::Sender<bool>>,
    lease: CapabilityLease,
    stop: CancellationToken,
    /// Runs under the desk's switch, not a saved folder grant.
    work: bool,
}

impl Running {
    fn cancel(&self) {
        self.lease.revoke();
        self.stop.cancel();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Default)]
pub(in crate::remote) struct Access {
    grants: Option<Vec<SavedGrant>>,
    active: HashMap<String, Running>,
    watch: tokio::sync::watch::Sender<Vec<DeskOperation>>,
    mutations: Arc<Mutex<()>>,
    work: work::Work,
}

impl Access {
    fn visible(&self) -> Vec<DeskOperation> {
        let mut visible: Vec<_> = self.active.values().collect();
        // A second question must not jump in front of the one the
        // person is about to answer. IDs are unrelated to arrival order.
        visible.sort_by_key(|op| (!op.view.pending, op.window.started, &op.view.id));
        visible.into_iter().map(|op| op.view.clone()).collect()
    }

    fn publish(&self) {
        self.watch.send_replace(self.visible());
    }

    fn load(&mut self, root: &Path) -> Result<&[SavedGrant], String> {
        if self.grants.is_none() {
            let path = root.join("desk-access.json");
            let grants = match crate::credentials::private_read(&path) {
                Ok(file) => serde_json::from_reader(file)
                    .map_err(|_| "Computer access settings could not be read.")?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
                Err(_) => return Err("Computer access settings are unavailable.".into()),
            };
            self.grants = Some(grants);
        }
        Ok(self.grants.as_deref().unwrap_or_default())
    }

    fn save(&mut self, root: &Path, grants: Vec<SavedGrant>) -> Result<(), String> {
        let contents = serde_json::to_vec(&grants).map_err(message)?;
        atomic_write(&root.join("desk-access.json"), &contents).map_err(message)?;
        self.active
            .retain(|_, op| op.work || grants.iter().any(|g| g.view.id == op.view.grant));
        self.grants = Some(grants);
        self.publish();
        Ok(())
    }
}

#[cfg(test)]
fn folder(path: &str, data: &Path) -> Result<(String, String), String> {
    let path = Path::new(path);
    let invalid =
        "Choose a project folder outside Hotline’s data and separate from your home folder.";
    if !path.is_absolute() || crate::tools::linked_root(path).is_some() {
        return Err(invalid.into());
    }
    let path = dunce::canonicalize(path).map_err(|_| invalid)?;
    let data = dunce::canonicalize(data).map_err(|_| invalid)?;
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .and_then(|h| dunce::canonicalize(h).ok())
        .ok_or(invalid)?;
    if !path.is_dir()
        || path.parent().is_none()
        || data.starts_with(&path)
        || path.starts_with(&data)
        || home.starts_with(&path)
        || path
            .file_name()
            .is_none_or(|name| name.to_string_lossy().starts_with('.'))
    {
        return Err(invalid.into());
    }
    // A hidden parent (such as .ssh) is just as private as a hidden
    // basename. A project may live on another volume.
    if path.strip_prefix(&home).is_ok_and(|suffix| {
        suffix
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    }) || ["Library/Keychains", "AppData/Roaming/Microsoft/Credentials"]
        .iter()
        .any(|private| path.starts_with(home.join(private)))
    {
        return Err(invalid.into());
    }
    let identity = crate::tools::path_identity(&path).ok_or(invalid)?;
    Ok((path.to_str().ok_or(invalid)?.to_string(), identity))
}

impl Remote {
    /// Only a desktop lends its folders.
    fn desk_binding(&self, desk: &str, key: &str, root: &str) -> Option<Binding> {
        let (binding, here) = self.member_binding(desk, key, root, linked::DESK_MCP)?;
        (here == SpaceMemberKind::Desktop).then_some(binding)
    }

    /// Return only peers with a live, signed Space channel that takes
    /// `feature`, with this desk's own kind of member. A legacy invitation
    /// or a phone owner pairing is insufficient.
    pub(super) fn member_binding(
        &self,
        desk: &str,
        key: &str,
        root: &str,
        feature: &str,
    ) -> Option<(Binding, SpaceMemberKind)> {
        let agents = self.agents().ok()?;
        let links = agents.parts.links.as_ref()?;
        if agents.room.link_side(desk) != Some(LinkSide::On)
            || links.theirs(desk) != Some(LinkSide::On)
            || links.members_root(desk).as_deref() != Some(root)
            || links.takes(desk, feature) != Some(true)
            || linked::confirmed_record(&agents.log, desk)?.key.as_deref() != Some(key)
        {
            return None;
        }
        let (space, members, me) = self.membership()?;
        let member = members.trusts(key)?;
        let local = members.trusts(&me)?;
        if !members.comms
            || members.root() != root
            || local.kind == SpaceMemberKind::Phone
            || member.kind == SpaceMemberKind::Phone
            || member.subject.id != desk
            || key == me
            || local.subject.id != self.status_desktop_id()
        {
            return None;
        }
        Some((
            Binding {
                space: space.id,
                root: root.into(),
                local: local.admission.clone(),
                admission: member.admission.clone(),
                key: key.into(),
                target: local.subject.id.clone(),
            },
            local.kind,
        ))
    }

    /// The teammates a folder grant could be made for. Grants are no
    /// longer made in the window; the tests make them as 0.53 did, to prove
    /// a saved one still works.
    #[cfg(test)]
    pub(in crate::remote) fn desk_teammates(&self) -> Vec<DeskTeammate> {
        let choices = self.desk_choices().unwrap_or_default();
        choices.into_iter().map(|(choice, _)| choice).collect()
    }

    #[cfg(test)]
    fn desk_choices(&self) -> Result<Vec<(DeskTeammate, Binding)>, String> {
        let links = self.link_registry()?;
        let mut choices = Vec::new();
        for peer in linked::records(&self.agents()?.log) {
            let desk = &peer.desk_id;
            let Some(key) = &peer.key else { continue };
            let Some(root) = links.members_root(desk) else {
                continue;
            };
            let Some(binding) = self.desk_binding(desk, key, &root) else {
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

    pub(crate) fn watch_access(&self) -> tokio::sync::watch::Receiver<Vec<DeskOperation>> {
        lock(&self.access).watch.subscribe()
    }

    /// This desk's binding with `desk` as the member list has both now,
    /// whether or not their link is up: what a saved answer or a journal
    /// row is compared with to be shown.
    fn standing_binding(&self, desk: &str) -> Option<Binding> {
        let key = linked::confirmed_record(&self.agents().ok()?.log, desk)?.key?;
        let (space, members, me) = self.membership()?;
        let member = members.trusts(&key)?;
        let local = members.trusts(&me)?;
        (member.subject.id == desk && local.subject.id == self.status_desktop_id()).then(|| {
            Binding {
                space: space.id,
                root: members.root().to_string(),
                local: local.admission.clone(),
                admission: member.admission.clone(),
                key,
                target: local.subject.id.clone(),
            }
        })
    }

    pub(crate) fn desk_access(&self) -> Result<DeskAccess, String> {
        // Retain what was saved for an offline desk, but never surface a
        // previous Space, an expelled member, or the preceding admission of
        // a rejoined desk.
        let current =
            |binding: &Binding, desk: &str| self.standing_binding(desk).as_ref() == Some(binding);
        let (allowed, always, grants, active) = {
            let mut access = lock(&self.access);
            let grants: Vec<_> = access
                .load(&self.root)?
                .iter()
                .filter(|g| current(&g.binding, &g.view.desk_id))
                .map(|g| g.view.clone())
                .collect();
            let (allowed, always) = access.work.shown(&self.root, current)?;
            let active = access
                .visible()
                .into_iter()
                .filter(|op| op.folder.is_empty() || grants.iter().any(|g| g.id == op.grant))
                .collect();
            (allowed, always, grants, active)
        };
        let recent = if grants.is_empty() && !allowed && always.is_empty() {
            vec![]
        } else {
            self.recent(&grants)?
        };
        Ok(DeskAccess {
            allowed,
            always,
            grants,
            active,
            recent,
        })
    }

    /// The last operations, each named as this desk knows its teammate. A
    /// row is shown under a saved folder grant, or under the binding this
    /// desk has with the asking desk now.
    fn recent(&self, grants: &[DeskGrant]) -> Result<Vec<DeskOutcome>, String> {
        let log = &self.agents()?.log;
        let mut rows = Vec::new();
        for row in Journal::open(&self.root)?.recent()? {
            let folder = grants.iter().find(|g| g.id == row.grant);
            let work = self
                .standing_binding(&row.peer)
                .is_some_and(|binding| work::id(&binding, &row.teammate) == row.grant);
            if folder.is_none() && !work {
                continue;
            }
            let (name, desk_name) = match folder {
                Some(g) => (g.name.clone(), g.desk_name.clone()),
                None => work::names(log, &row.peer, &row.teammate),
            };
            rows.push(DeskOutcome {
                id: row.id,
                name,
                desk_name,
                folder: folder.map(|g| g.folder.clone()),
                text: row.text.filter(|_| work),
                directory: row.directory.filter(|_| work),
                action: row.action,
                state: row.state,
                at: row.at,
            });
        }
        Ok(rows)
    }

    #[cfg(test)]
    pub(crate) fn grant_project(
        &self,
        choice: &DeskTeammate,
        path: &str,
        writable: bool,
        preview: bool,
        policy: DeskPolicy,
    ) -> Result<DeskGrant, String> {
        if preview && !hands::preview::available() {
            return Err("SwiftUI previews require a Mac with Xcode.".to_owned());
        }
        let (_, binding) = self
            .desk_choices()?
            .into_iter()
            .find(|(c, _)| c == choice)
            .ok_or("That teammate is unavailable or changed. Choose them again.")?;
        let (folder, identity) = folder(path, &self.root)?;
        let view = DeskGrant {
            id: Uuid::new_v4().to_string(),
            desk_id: choice.desk_id.clone(),
            persona_id: choice.persona_id.clone(),
            name: choice.name.clone(),
            desk_name: choice.desk_name.clone(),
            folder,
            writable,
            preview,
            policy,
        };
        let mut access = lock(&self.access);
        let mut grants = access.load(&self.root)?.to_vec();
        grants
            .retain(|g| g.view.desk_id != choice.desk_id || g.view.persona_id != choice.persona_id);
        if grants.len() >= 128 {
            return Err("Remove a grant before adding another.".into());
        }
        grants.push(SavedGrant {
            view: view.clone(),
            binding,
            identity,
        });
        access.save(&self.root, grants)?;
        Ok(view)
    }

    /// Removes a saved folder grant or an Always allowed teammate, and
    /// ends what was running under it.
    pub(crate) fn revoke_project(&self, id: &str) -> Result<(), String> {
        let mut access = lock(&self.access);
        if access.forget_always(&self.root, id)? {
            return Ok(());
        }
        let mut grants = access.load(&self.root)?.to_vec();
        grants.retain(|g| g.view.id != id);
        access.save(&self.root, grants)
    }

    pub(crate) fn decide_project(&self, id: &str, allow: bool) -> Result<(), String> {
        let mut access = lock(&self.access);
        let op = access.active.get_mut(id).ok_or(MISSING)?;
        let answer = op.answer.take().ok_or(MISSING)?;
        if op.window.expired() {
            op.cancel();
            return Err(MISSING.into());
        }
        op.view.pending = false;
        access.publish();
        answer.send(allow).map_err(|_| MISSING.into())
    }

    #[cfg(test)]
    pub(in crate::remote) fn sleep_through_decision(&self, id: &str) {
        lock(&self.access)
            .active
            .get_mut(id)
            .unwrap()
            .window
            .simulate_sleep();
    }

    pub(crate) fn stop_project(&self, id: &str) -> Result<(), String> {
        lock(&self.access).active.get(id).ok_or(MISSING)?.cancel();
        Ok(())
    }
}

/// Supplied by the socket task, outside the caller's JSON.
#[derive(Clone)]
pub(crate) struct ProjectChannel {
    pub(super) remote: Arc<Remote>,
    pub(super) generation: u64,
    pub(super) key: String,
    pub(super) root: String,
    pub(super) cancel: CancellationToken,
    pub(super) route: CancellationToken,
}
