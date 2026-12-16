//! One planned change of Home, from the founding desktop to an
//! owner-paired server. A single signed appointment changes the placement
//! authority. The server cannot start until that desktop has stopped.
mod memory;
mod moves;
use moves::{archive, history, terminal};
mod transfer;
mod transport;
use super::compute::pin;
use super::*;
use crate::contract::{HomePhase, HomePlan, HomeStatus, HostPin, SpaceMemberKind};
use crate::credentials::private_read;
use crate::members::{Member, Members};
use crate::remote::members::verify;
use memory::Pack;

const MAX_BYTES: usize = 32 * 1024 * 1024;
const INVALID: &str = "The Space or desk changed. Review the move again.";
const OFFLINE: &str = "Reconnect both desks to continue the move.";
const IO: &str = "The move could not be saved safely. Check storage on both desks.";
const CHANGED: &str = "Work changed after the review. Cancel this move and review it again.";
const BUSY: &str = "Another teammate move is in progress.";
const DENIED: &str = "This desk did not approve the move.";
const UPDATE: &str = "Both desks need a version of Hotline that supports moving teammates.";
const STATE: &str = "home-move.json";
const CONTENT: &str = "home-contents.json";
const ACTIVE: &str = "space-home.json";
const BARRIER: &str = "home-move.pending";

#[derive(Default)]
pub(in crate::remote) struct Handoff {
    gate: AsyncMutex<()>,
    upload: Mutex<Option<transport::Upload>>,
    approval: Mutex<Option<moves::Approval>>,
    #[cfg(test)]
    pub(in crate::remote) cut_install: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(in crate::remote) cut_prepared: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(in crate::remote) cut_backup: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(in crate::remote) cut_retire: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(in crate::remote) cut_ack: std::sync::atomic::AtomicBool,
}

/// A newly connected desk may still hold a brief activity lease while
/// exchanging its roster. Allow that read to drain, then require the
/// exclusive gate. No cancellation, revocation or waiting on a live turn.
async fn quiet(
    room: &crate::session::Room,
) -> Result<tokio::sync::OwnedRwLockWriteGuard<()>, String> {
    for delay in [10, 25, 50, 100] {
        match room.prepare_restart() {
            Err(reason) if reason == crate::desk::TEAMMATES_WORKING => {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            result => return result,
        }
    }
    room.prepare_restart()
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Only these five fields are signed or relayed to a third desk. Names,
/// history, owner approvals and recovery data stay between the two peers.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Appointment {
    root: String,
    from: HostPin,
    to: HostPin,
    id: String,
    digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Certificate {
    appointment: Appointment,
    released: String,
    accepted: String,
}

impl From<&HomePlan> for Appointment {
    fn from(p: &HomePlan) -> Self {
        Self {
            root: p.root.clone(),
            from: p.from.clone(),
            to: p.to.clone(),
            id: p.id.clone(),
            digest: p.digest.clone(),
            selection: p
                .selection
                .as_ref()
                .map(|s| digest(&serde_json::to_vec(s).expect("selection"))),
        }
    }
}

impl Appointment {
    fn bytes(&self, role: &str) -> Vec<u8> {
        let domain = if self.selection.is_some() {
            "hotline-teammate-move-v2"
        } else {
            "hotline-space-home-v1"
        };
        let mut bytes = format!("{domain}/{role}\0").into_bytes();
        bytes.extend(serde_json::to_vec(self).expect("string fields"));
        bytes
    }

    fn check<'a>(&self, members: &'a Members) -> Result<(&'a Member, &'a Member), String> {
        let source = members
            .desks
            .iter()
            .find(|m| pin(m) == self.from)
            .ok_or(INVALID)?;
        let target = members
            .desks
            .iter()
            .find(|m| pin(m) == self.to)
            .ok_or(INVALID)?;
        if members.root() != self.root
            || (self.selection.is_none()
                && (source.kind != SpaceMemberKind::Desktop
                    || source.admission != members.root()
                    || target.kind != SpaceMemberKind::Server))
            || source.subject.key == target.subject.key
            || !crate::hands::uuid(&self.id)
            || self.digest.len() != 64
            || !self.digest.bytes().all(|b| b.is_ascii_hexdigit())
            || self.from.desk == self.to.desk
            || source.subject.sign_key.is_none()
            || target.subject.sign_key.is_none()
        {
            return Err(INVALID.into());
        }
        Ok((source, target))
    }

    fn check_release(&self, members: &Members, sig: &str) -> Result<(), String> {
        let (source, _) = self.check(members)?;
        if !verify(
            source.subject.sign_key.as_deref().ok_or(INVALID)?,
            &self.bytes("release"),
            sig,
        ) {
            return Err(DENIED.into());
        }
        Ok(())
    }
}

impl Certificate {
    fn check(&self, members: &Members) -> Result<(), String> {
        self.appointment.check_release(members, &self.released)?;
        let (_, target) = self.appointment.check(members)?;
        if !verify(
            target.subject.sign_key.as_deref().ok_or(INVALID)?,
            &self.appointment.bytes("accept"),
            &self.accepted,
        ) {
            return Err(DENIED.into());
        }
        Ok(())
    }
}

/// Both endpoints only move forward once retirement starts. An
/// unacknowledged release can only be resent to that same admission.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Sending,
    Prepared,
    Retiring,
    Released,
    Done,
    Staged,
    Applying,
    Active,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    phase: Phase,
    plan: HomePlan,
    backup: Option<String>,
    release: Option<String>,
    owner: Option<String>,
    ids: Vec<String>,
}

impl Journal {
    fn new(plan: HomePlan, phase: Phase) -> Self {
        Self {
            plan,
            phase,
            backup: None,
            release: None,
            owner: None,
            ids: Vec::new(),
        }
    }
}

fn get<T: serde::de::DeserializeOwned>(root: &Path, name: &str) -> Result<Option<T>, String> {
    match private_read(&root.join(name)) {
        Ok(file) => serde_json::from_reader(file)
            .map(Some)
            .map_err(|_| IO.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(IO.into()),
    }
}

fn save(root: &Path, name: &str, value: &impl Serialize) -> Result<(), String> {
    atomic_write(
        &root.join(name),
        &serde_json::to_vec(value).map_err(|_| IO)?,
    )
    .map_err(|_| IO.into())
}

fn clear(root: &Path, name: &str) -> Result<(), String> {
    match fs::remove_file(root.join(name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(IO.into()),
    }
}

impl Remote {
    fn journal(&self) -> Result<Option<Journal>, String> {
        get(&self.root, STATE)
    }
    fn save_move(&self, record: &Journal) -> Result<(), String> {
        save(&self.root, STATE, record)
    }
    fn payload(&self, plan: &HomePlan) -> Result<Pack, String> {
        let pack: Pack = get(&self.root, CONTENT)?.ok_or(IO)?;
        pack.check(plan)?;
        Ok(pack)
    }
    fn certificate(&self) -> Result<Option<Certificate>, String> {
        get(&self.root, ACTIVE)
    }
    fn sign_home(&self, plan: &HomePlan, role: &str) -> Result<String, String> {
        Ok(URL_SAFE_NO_PAD.encode(
            self.signing_key()?
                .sign(&Appointment::from(plan).bytes(role)),
        ))
    }

    pub(in crate::remote) fn move_activity_room(
        &self,
    ) -> Result<Arc<crate::session::Room>, String> {
        self.home_sessions()
    }
    fn home_sessions(&self) -> Result<Arc<crate::session::Room>, String> {
        self.agents()?
            .parts
            .sessions
            .upgrade()
            .ok_or_else(|| INVALID.to_string())
    }

    pub(super) fn home_member(&self, members: &Members) -> Option<HostPin> {
        if home_pending(&self.root) {
            return None;
        }
        if let Some(c) = self.certificate().ok()?
            && c.appointment.root == members.root()
        {
            c.check(members).ok()?;
            return Some(c.appointment.to);
        }
        // A missing certificate after retirement is a storage failure.
        // The original desk cannot use it to appoint itself again.
        if self.journal().ok()?.is_some_and(|j| {
            j.plan.selection.is_none()
                && j.plan.root == members.root()
                && matches!(
                    j.phase,
                    Phase::Retiring
                        | Phase::Released
                        | Phase::Done
                        | Phase::Applying
                        | Phase::Active
                )
        }) {
            return None;
        }
        members
            .desks
            .iter()
            .find(|m| m.admission == members.root())
            .map(pin)
    }

    fn check_plan(&self, plan: &HomePlan, source: bool) -> Result<Members, String> {
        let (_, members, key) = self.membership().ok_or(INVALID)?;
        let me = pin(members.trusts(&key).ok_or(INVALID)?);
        let a = Appointment::from(plan);
        a.check(&members)?;
        if self.agents()?.log.move_blocked()
            || !members.comms
            || me.desk != self.status_desktop_id()
            || plan.bytes as usize > MAX_BYTES
            || plan.bytes == 0
            || plan.teammates.len() > 200
            || plan.teammates.iter().any(|s| s.chars().count() > 64)
            || crate::backup::held(&self.root)
            || crate::backup::pending(&self.root)
            || self.home_sessions()?.closing()
            || me != *if source { &a.from } else { &a.to }
            || (plan.selection.is_none() && source == self.served.is_some())
        {
            return Err(INVALID.into());
        }
        if let Some(selection) = &plan.selection {
            self.check_selection(plan, selection, &members, source)?;
        } else if let Some(c) = self.certificate()?
            && c.appointment != a
        {
            return Err(INVALID.into());
        }
        Ok(members)
    }

    fn home_peer(&self, peer: &HostPin, root: &str) -> Result<u64, String> {
        let generation = self.live_space_peer(peer, root).map_err(|_| OFFLINE)?;
        if self.link_registry()?.takes(&peer.desk, linked::SPACE_HOME) != Some(true) {
            return Err(UPDATE.into());
        }
        Ok(generation)
    }

    /// A roster can report a retirement before the acceptance reply is
    /// back. Let an in-flight move finish, then require a local record on
    /// *each* endpoint. The observer's certificate alone is insufficient.
    pub(crate) async fn chat_move(&self, who: &str) -> Option<crate::contract::HomeChat> {
        if !crate::paths::valid_persona_id(who) {
            return None;
        }
        let _gate = tokio::time::timeout(Duration::from_secs(3), self.home.gate.lock())
            .await
            .ok()?;
        let events = self
            .agents()
            .ok()?
            .log
            .try_load_strict(&crate::log::StreamId::Room)
            .ok()?;
        let marker = events
            .iter()
            .find(|e| e["kind"] == "persona" && e["id"] == who)?;
        let transfer = marker["homeMove"].as_str()?;
        let (record, cert) = if let Some(done) = history(&self.root).ok()?.done.remove(transfer) {
            (done.record, done.proof)
        } else {
            (self.journal().ok()??, self.certificate().ok()??)
        };
        let source = match record.phase {
            Phase::Done => true,
            Phase::Active => false,
            _ => return None,
        };
        if !record.ids.iter().any(|id| id == who) || home_pending(&self.root) {
            return None;
        }
        let (space, members, key) = self.membership()?;
        if !members.comms || cert.appointment != Appointment::from(&record.plan) {
            return None;
        }
        cert.check(&members).ok()?;
        let (from, to) = cert.appointment.check(&members).ok()?;
        let endpoint = if source { from } else { to };
        if key != endpoint.subject.key || self.status_desktop_id() != endpoint.subject.id {
            return None;
        }
        // The room is folded by id. Only follow the imported row while
        // it still holds the original marker. Edits, deletion or reuse
        // of the id all require reopening from the roster.
        if marker["homeMove"] != record.plan.id || (marker["deleted"] == true) != source {
            return None;
        }
        let (persona, arrival) = if let Some(selection) = &record.plan.selection {
            let old = selection.ids.iter().find(|id| {
                if source {
                    id.as_str() == who
                } else {
                    memory::arrival(&record.plan.id, id) == who
                }
            })?;
            (old.clone(), Some(memory::arrival(&record.plan.id, old)))
        } else {
            (who.into(), None)
        };
        Some(crate::contract::HomeChat {
            arrival,
            transfer: record.plan.id,
            space: space.id,
            root: record.plan.root,
            persona_id: persona,
            from: from.subject.id.clone(),
            from_key: from.subject.key.clone(),
            to: to.subject.id.clone(),
            to_key: to.subject.key.clone(),
        })
    }

    pub(crate) fn home_status(&self) -> Result<HomeStatus, String> {
        let (_, members, key) = self.membership().ok_or(INVALID)?;
        let here = pin(members.trusts(&key).ok_or(INVALID)?);
        let home = self.home_member(&members);
        let journal = self.journal()?;
        if journal
            .as_ref()
            .is_some_and(|j| j.plan.root != members.root())
        {
            return Err(INVALID.into());
        }
        let phase = match journal.as_ref().map(|j| j.phase) {
            Some(Phase::Sending | Phase::Staged) => HomePhase::Preparing,
            Some(Phase::Prepared) => HomePhase::Ready,
            Some(Phase::Retiring | Phase::Released | Phase::Applying) => HomePhase::Committed,
            _ if home.is_none() => HomePhase::Unavailable,
            Some(Phase::Done | Phase::Active) => HomePhase::Moved,
            _ if home.as_ref().is_some_and(|h| h.admission != members.root()) => HomePhase::Moved,
            _ => HomePhase::Original,
        };
        let servers = if home.as_ref() == Some(&here) && phase == HomePhase::Original {
            members
                .desks
                .iter()
                .filter(|m| m.kind == SpaceMemberKind::Server)
                .map(pin)
                .filter(|p| self.home_peer(p, members.root()).is_ok())
                .collect()
        } else {
            vec![]
        };
        Ok(HomeStatus {
            root: members.root().into(),
            here: here.desk,
            home: home.map(|h| h.desk),
            phase,
            servers,
            backup: journal.as_ref().and_then(|j| j.backup.clone()),
            plan: journal.map(|j| j.plan),
        })
    }
}

impl Remote {
    fn announce_home(&self) {
        if let Ok(links) = self.link_registry()
            && let Some((_, members, _)) = self.membership()
        {
            for m in &members.desks {
                links.nudge(&m.subject.id);
            }
        }
    }

    pub(super) fn advertise_home(&self, members: &Members) -> Option<Value> {
        if home_pending(&self.root) {
            return None;
        }
        let proof = self.certificate().ok()??;
        proof.check(members).ok()?;
        Some(json!(proof))
    }

    /// An observer learns the two-party appointment, never the data.
    /// Neither endpoint will accept a relayed proof in lieu of its own
    /// transaction, and a duplicate cannot replace an existing decision.
    pub(super) fn accept_home_proof(&self, raw: &Value) {
        let Some((_, members, key)) = self.membership() else {
            return;
        };
        let Some(me) = members.trusts(&key) else {
            return;
        };
        let Ok(proof) = serde_json::from_value::<Certificate>(raw.clone()) else {
            return;
        };
        let a = &proof.appointment;
        if a.selection.is_some()
            || a.to.desk == me.subject.id
            || a.from.desk == me.subject.id
            || !matches!(self.certificate(), Ok(None))
            || proof.check(&members).is_err()
        {
            return;
        }
        if save(&self.root, ACTIVE, &proof).is_ok() {
            self.announce_home();
        }
    }
}

/// A restore can replace the room, but never this desk's private journal.
/// Refuse older archives on either endpoint, even if the user restarts in
/// between staging the restore and promoting the server.
fn receipt(plan: &HomePlan) -> Value {
    if plan.selection.is_some() {
        return json!({"kind":"move_receipt","id":format!("home-{}",plan.id),"digest":digest(&serde_json::to_vec(&Appointment::from(plan)).expect("appointment"))});
    }
    json!({"kind":"home_receipt","id":format!("home-{}",plan.id),"digest":plan.digest})
}

pub(crate) fn guard_home_restore(root: &Path, incoming: &Path) -> Result<(), String> {
    const MOVING: &str = "Finish the teammate move before restoring this desk.";
    if home_pending(root) {
        return Err(MOVING.into());
    }
    let current = get::<Journal>(root, STATE)?;
    let all = history(root)?;
    if current.as_ref().is_some_and(|j| !terminal(j)) {
        return Err(MOVING.into());
    }
    // A restore must keep every fence, and an entry that does not check
    // out cannot say which a backup would need.
    if !all.all_proved() {
        return Err(IO.into());
    }
    if all.is_empty()
        && current.is_none()
        && !root.join(HISTORY_MARKER).try_exists().map_err(|_| IO)?
    {
        return Ok(());
    }
    let text = fs::read_to_string(incoming).map_err(|_| IO)?;
    let events = crate::log::fold(crate::log::parse_lines(&text));
    if (all.is_empty() && root.join(HISTORY_MARKER).try_exists().map_err(|_| IO)?)
        || !moves::recorded(&events, &all, current.as_ref())
        || all
            .done
            .values()
            .any(|done| !moves::protects(&events, &done.record))
        || current
            .as_ref()
            .is_some_and(|j| !moves::protects(&events, j))
    {
        return Err("Choose a backup made on this desk after its latest move. An older copy could restart the same teammate twice.".into());
    }
    Ok(())
}

const HISTORY_MARKER: &str = "teammate-moves.started";

/// An already-open editor may still hold the full old row.
pub(crate) fn load_home_fence(log: &crate::log::Log) {
    if moves::restore_fences(log).is_err() {
        log.fence_retired(None);
        log.hold_import(true);
    }
}
