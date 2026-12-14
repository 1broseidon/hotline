//! A single approved read on the existing authenticated channel. There is
//! deliberately no wire command to mint approvals. The host must select
//! the file and bind it to one current member before any bytes can leave.

use super::*;
use crate::contract::{LinkSide, SpaceMemberKind};
use crate::tools::desk::{Action, Caller, ProjectGrant, Request, Target};
use std::time::Instant;

const DENIED: &str = "This desk has no matching file approval.";

pub(in crate::remote) struct Approval {
    pub(in crate::remote) project: ProjectGrant,
    path: String,
    peer_key: String,
    admission: String,
    root: String,
    generation: u64,
    until: Instant,
}

/// These values belong to the live Noise session, never the incoming frame.
pub(crate) struct ProjectChannel<'a> {
    pub(super) remote: &'a Remote,
    pub(super) generation: u64,
    pub(super) key: &'a str,
    pub(super) root: &'a str,
    pub(super) cancel: &'a CancellationToken,
    pub(super) route: &'a CancellationToken,
}

impl Remote {
    fn project_caller(
        &self,
        desk: &str,
        teammate: &str,
        key: &str,
        root: &str,
    ) -> Option<(Caller, String)> {
        let agents = self.agents().ok()?;
        let links = agents.parts.links.as_ref()?;
        if agents.room.link_side(desk) != Some(LinkSide::On)
            || links.theirs(desk) != Some(LinkSide::On)
            || links.members_root(desk).as_deref() != Some(root)
            || links.takes(desk, linked::PROJECT_READ) != Some(true)
            || !links
                .roster(desk)?
                .iter()
                .any(|row| row.persona_id == teammate)
        {
            return None;
        }
        let (space, members, me) = self.membership()?;
        let member = members.trusts(key)?;
        if !members.comms
            || members.root() != root
            || members.trusts(&me)?.kind != SpaceMemberKind::Desktop
            || member.kind == SpaceMemberKind::Phone
            || member.subject.id != desk
            || me == key
        {
            return None;
        }
        Some((
            Caller {
                space: space.id,
                home_desk: desk.into(),
                teammate: teammate.into(),
            },
            member.admission.clone(),
        ))
    }

    /// Bootstrap only in the isolated two-desk harness until the trusted
    /// local chooser and direct-person turn binding are in place.
    #[cfg(test)]
    pub(in crate::remote) fn approve_test_read(
        &self,
        desk: &str,
        teammate: &str,
        file: &Path,
    ) -> Option<String> {
        let key = linked::confirmed_record(&self.agents().ok()?.log, desk)?.key?;
        let links = self.link_registry().ok()?;
        let generation = links.live_generation(desk)?;
        let root = links.members_root(desk)?;
        let (caller, admission) = self.project_caller(desk, teammate, &key, &root)?;
        let folder = file.parent()?.to_owned();
        let grant = Uuid::new_v4().to_string();
        let project = ProjectGrant {
            caller,
            target: Target {
                desk: self.status_desktop_id(),
                grant: grant.clone(),
            },
            identity: crate::tools::path_identity(&folder)?,
            root: folder,
            writable: false,
            lease: crate::tools::capability::CapabilityEpoch::default().lease(),
        };
        let approval = Approval {
            project,
            path: file.file_name()?.to_str()?.to_owned(),
            peer_key: key,
            admission,
            root,
            generation,
            until: Instant::now() + Duration::from_secs(60),
        };
        lock(&self.project_reads).insert(grant.clone(), Arc::new(approval));
        Some(grant)
    }
}

impl ProjectChannel<'_> {
    fn check(&self, desk: &str, approval: &Approval) -> Result<(), String> {
        if self.cancel.is_cancelled()
            || self.route.is_cancelled()
            || self.generation != approval.generation
            || self
                .remote
                .link_registry()
                .ok()
                .and_then(|links| links.live_generation(desk))
                != Some(self.generation)
            || self.key != approval.peer_key
            || self.root != approval.root
            || Instant::now() >= approval.until
            || !approval.project.lease.is_current()
            || !self
                .remote
                .project_caller(desk, &approval.project.caller.teammate, self.key, self.root)
                .is_some_and(|(caller, admission)| {
                    caller == approval.project.caller && admission == approval.admission
                })
        {
            return Err(DENIED.into());
        }
        Ok(())
    }

    pub(crate) async fn read(
        self,
        desk: &str,
        teammate: String,
        target: String,
        grant: String,
        path: String,
    ) -> Result<Value, String> {
        let approval = lock(&self.remote.project_reads)
            .get(&grant)
            .cloned()
            .ok_or(DENIED)?;
        if approval.path != path
            || approval.project.caller.teammate != teammate
            || target != self.remote.status_desktop_id()
            || approval.project.caller.home_desk != desk
        {
            return Err(DENIED.into());
        }
        self.check(desk, &approval)?;
        let request = Request {
            target: Target {
                desk: target,
                grant: grant.clone(),
            },
            path,
            action: Action::Read {},
        };
        // Bound the wait on the link. Recheck membership and cancellation
        // before handing out the result, even if the file was slow.
        let held = approval.clone();
        let read =
            tokio::task::spawn_blocking(move || held.project.apply(&held.project.caller, request));
        let receipt = tokio::time::timeout(Duration::from_secs(3), read)
            .await
            .map_err(|_| DENIED)?
            .map_err(|_| DENIED)?
            .map_err(|_| DENIED)?;
        self.check(desk, &approval)?;
        let mut grants = lock(&self.remote.project_reads);
        if !grants
            .get(&grant)
            .is_some_and(|saved| Arc::ptr_eq(saved, &approval))
        {
            return Err(DENIED.into());
        }
        grants.remove(&grant);
        Ok(json!(receipt))
    }
}
