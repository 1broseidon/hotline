//! Local policy for model-free desk tools. Nothing in a peer's message
//! selects a local folder, changes an approval or starts an agent here.
//! Nor does one change "Teammates on other desks can work here" or answer
//! the card an ask raises: the setting and the answers arrive only over
//! this desk's own wire, from the seats `wire/seat.rs` names, and a
//! link's frame can only ask and wait.
//!
//! That one setting governs everything a teammate on another desk does
//! here. Folder grants saved by earlier builds (`desk-access.json`) are
//! left on disk and never read.

mod dispatch;
mod execute;
mod work;
pub(super) use dispatch::Operations;

use super::*;
use crate::contract::{DeskAccess, DeskOperation, DeskOutcome, LinkSide, SpaceMemberKind};
use crate::hands::{
    self, DENIED, INVALID,
    journal::{Journal, Record as OperationRecord},
};
use crate::tools::capability::{CapabilityEpoch, CapabilityLease};

const MISSING: &str = "This request is no longer waiting.";
const BUSY: &str = "This computer is busy. Check the operation status before continuing.";

/// What an ask is bound to: the Space, its root, both admissions, the
/// other desk's key and this desk. A new admission of either desk is a new
/// binding, so nothing waiting or running under the old one carries over.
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

struct Running {
    view: DeskOperation,
    window: ConsentWindow,
    lease: CapabilityLease,
    stop: CancellationToken,
    /// The asking teammate's id for this desk ([`work::id`]).
    work: String,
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
    active: HashMap<String, Running>,
    watch: tokio::sync::watch::Sender<Vec<DeskOperation>>,
    work: work::Work,
}

impl Access {
    fn visible(&self) -> Vec<DeskOperation> {
        let mut visible: Vec<_> = self.active.values().collect();
        visible.sort_by_key(|op| (op.window.started, &op.view.id));
        visible.into_iter().map(|op| op.view.clone()).collect()
    }

    fn publish(&self) {
        self.watch.send_replace(self.visible());
    }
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

    /// What runs here now for teammates on other desks.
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
        let mode = self.work_mode()?;
        let active = lock(&self.access).visible();
        Ok(DeskAccess {
            mode,
            active,
            recent: self.recent()?,
        })
    }

    /// The last operations, each named as this desk knows its teammate. A
    /// row is shown under the binding this desk has with the asking desk
    /// now.
    fn recent(&self) -> Result<Vec<DeskOutcome>, String> {
        let log = &self.agents()?.log;
        let mut rows = Vec::new();
        // Reading the list writes nothing: no journal, no activity.
        if !self.root.join(hands::journal::FILE).exists() {
            return Ok(rows);
        }
        for row in Journal::open(&self.root)?.recent()? {
            if self
                .standing_binding(&row.peer)
                .is_none_or(|binding| work::id(&binding, &row.teammate) != row.grant)
            {
                continue;
            }
            let (name, desk_name) = work::names(log, &row.peer, &row.teammate);
            rows.push(DeskOutcome {
                id: row.id,
                name,
                desk_name,
                text: row.text,
                directory: row.directory,
                action: row.action,
                state: row.state,
                at: row.at,
                reach: row.reach,
            });
        }
        Ok(rows)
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
