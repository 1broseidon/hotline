//! A new incarnation on every hop. Only the two endpoints keep the
//! selections, old fences and approvals. The transport has no owner seat.
use super::*;
use crate::contract::{MoveAction, MoveSelection};
use crate::log::StreamId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

const HISTORY: &str = "teammate-moves.json";
/// How long an owner's approval of a reviewed move lasts, and so how long
/// the review holds its teammates' own work (`session::schedule::MoveHold`).
const REVIEWED: Duration = Duration::from_secs(600);

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Finished {
    pub(super) record: Journal,
    pub(super) proof: Certificate,
    // Preserve verification across subsequent membership changes. These
    // archived public keys never authorize a peer or a new transfer.
    source_key: String,
    target_key: String,
}

/// The finished moves this desk keeps, each entry checked once.
#[derive(Default)]
pub(super) struct Moves {
    /// The entries whose signatures and shape check out.
    pub(super) done: BTreeMap<String, Finished>,
    /// The entries that do not, kept as they were stored so that saving
    /// the history never drops one. Every identity one names stays fenced.
    bad: BTreeMap<String, Value>,
}

impl Moves {
    pub(super) fn is_empty(&self) -> bool {
        self.done.is_empty() && self.bad.is_empty()
    }

    /// Whether this move is on record here, checked or not.
    pub(super) fn contains(&self, id: &str) -> bool {
        self.done.contains_key(id) || self.bad.contains_key(id)
    }

    /// Whether every entry checked out. A restore needs them all.
    pub(super) fn all_proved(&self) -> bool {
        self.bad.is_empty()
    }

    /// Every identity an entry that did not check out could stand for, read
    /// as plainly as it can be: the ids its record and selection name, the
    /// fresh ids those became on arrival, and whatever the room marked with
    /// its move. Nothing it says is trusted, so all of them stay fenced.
    pub(super) fn unproved(&self, events: &[Value]) -> Vec<String> {
        let mut ids = BTreeSet::new();
        for (key, entry) in &self.bad {
            let record = &entry["record"];
            let selection = &record["plan"]["selection"];
            let transfers: Vec<&str> = [Some(key.as_str()), record["plan"]["id"].as_str()]
                .into_iter()
                .flatten()
                .collect();
            let named: Vec<String> = [&record["ids"], &selection["ids"]]
                .into_iter()
                .filter_map(Value::as_array)
                .flatten()
                .chain(
                    selection["running"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|job| &job["id"]),
                )
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            for id in &named {
                for transfer in &transfers {
                    ids.insert(memory::arrival(transfer, id));
                }
            }
            ids.extend(named);
            ids.extend(
                events
                    .iter()
                    .filter(|e| {
                        e["homeMove"]
                            .as_str()
                            .is_some_and(|m| transfers.contains(&m))
                    })
                    .filter_map(|e| e["id"].as_str().map(str::to_owned)),
            );
        }
        ids.into_iter().collect()
    }

    /// The history as it is saved: every entry, checked or not.
    fn stored(&self) -> Result<BTreeMap<String, Value>, String> {
        let mut all = self.bad.clone();
        for (id, done) in &self.done {
            all.insert(id.clone(), serde_json::to_value(done).map_err(|_| IO)?);
        }
        Ok(all)
    }
}

pub(super) fn terminal(j: &Journal) -> bool {
    matches!(j.phase, Phase::Done | Phase::Active)
}

/// The entries that checked out, by the digest of the move id with the
/// entry as stored. Each check is two signatures, and the history is read
/// on every move, start, chat redirect and restore. An entry that changed
/// has a new digest and is checked again.
static CHECKED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Reads the finished moves. A file that cannot be read or parsed fails as
/// a whole; one entry that does not check out is set apart, not trusted.
pub(super) fn history(root: &Path) -> Result<Moves, String> {
    let stored: BTreeMap<String, Value> = get(root, HISTORY)?.unwrap_or_default();
    let mut moves = Moves::default();
    for (id, entry) in stored {
        match checked(&id, &entry) {
            Some(done) => {
                moves.done.insert(id, done);
            }
            None => {
                moves.bad.insert(id, entry);
            }
        }
    }
    Ok(moves)
}

fn checked(id: &str, entry: &Value) -> Option<Finished> {
    let done: Finished = serde_json::from_value(entry.clone()).ok()?;
    let seen = digest(&serde_json::to_vec(&json!([id, entry])).ok()?);
    if lock(&CHECKED).contains(&seen) {
        return Some(done);
    }
    if !proves(id, &done) {
        return None;
    }
    lock(&CHECKED).insert(seen);
    Some(done)
}

#[cfg(test)]
static PROOFS_CHECKED: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

/// How many times the proof of this move was checked in this process.
#[cfg(test)]
pub(super) fn proofs_checked(id: &str) -> usize {
    lock(&PROOFS_CHECKED).get(id).copied().unwrap_or_default()
}

fn proves(id: &str, done: &Finished) -> bool {
    #[cfg(test)]
    {
        *lock(&PROOFS_CHECKED).entry(id.to_owned()).or_default() += 1;
    }
    let j = &done.record;
    let a = &done.proof.appointment;
    verify(&done.source_key, &a.bytes("release"), &done.proof.released)
        && verify(&done.target_key, &a.bytes("accept"), &done.proof.accepted)
        && j.plan.selection.as_ref().is_none_or(|s| {
            let people = s
                .ids
                .iter()
                .map(|id| {
                    if retired(j) {
                        id.clone()
                    } else {
                        memory::arrival(&j.plan.id, id)
                    }
                })
                .collect::<Vec<_>>();
            !people.is_empty() && j.ids.starts_with(&people)
        })
        && terminal(j)
        && j.plan.id == id
        && done.proof.appointment == Appointment::from(&j.plan)
        && j.release.as_ref() == Some(&done.proof.released)
}

pub(super) fn archive(
    root: &Path,
    j: &Journal,
    cert: &Certificate,
    members: &Members,
) -> Result<(), String> {
    cert.check(members)?;
    let (source, target) = cert.appointment.check(members)?;
    let mut all = history(root)?;
    if let Some(was) = all.done.get(&j.plan.id) {
        if was.proof != *cert || was.record.phase != j.phase {
            return Err(INVALID.into());
        }
        return Ok(());
    }
    if all.contains(&j.plan.id) {
        return Err(IO.into());
    }
    all.done.insert(
        j.plan.id.clone(),
        Finished {
            record: j.clone(),
            proof: cert.clone(),
            source_key: source.subject.sign_key.clone().ok_or(INVALID)?,
            target_key: target.subject.sign_key.clone().ok_or(INVALID)?,
        },
    );
    save(root, HISTORY, &all.stored()?)?;
    save(root, HISTORY_MARKER, &true)
}

pub(super) fn retired(j: &Journal) -> bool {
    matches!(j.phase, Phase::Done | Phase::Retiring | Phase::Released)
}

pub(super) fn protects(events: &[Value], j: &Journal) -> bool {
    events.contains(&receipt(&j.plan))
        && (!retired(j)
            || j.ids.iter().all(|id| {
                events
                    .iter()
                    .any(|e| e["id"] == *id && e["deleted"] == true && e["homeMove"] == j.plan.id)
            }))
}

pub(super) fn recorded(events: &[Value], all: &Moves, pending: Option<&Journal>) -> bool {
    events
        .iter()
        .filter(|e| e["kind"] == "move_receipt")
        .all(|e| {
            e["id"]
                .as_str()
                .and_then(|id| id.strip_prefix("home-"))
                .is_some_and(|id| {
                    all.contains(id) || pending.is_some_and(|j| j.plan.id == id && !terminal(j))
                })
        })
}

fn parents(log: &crate::log::Log, ids: &[String]) -> Result<Vec<Option<String>>, String> {
    let all = history(log.root())?;
    // A teammate whose arrival cannot be proved here cannot move on.
    if !all.all_proved() {
        let events = log.try_load_strict(&StreamId::Room).map_err(|_| IO)?;
        let unproved = all.unproved(&events);
        if ids.iter().any(|id| unproved.contains(id)) {
            return Err(IO.into());
        }
    }
    Ok(ids
        .iter()
        .map(|id| {
            all.done.values().find_map(|done| {
                let j = &done.record;
                (j.phase == Phase::Active && j.ids.contains(id))
                    .then(|| digest(&serde_json::to_vec(&done.proof).expect("receipt")))
            })
        })
        .collect())
}

/// Held in memory only. A crash before the release requires a fresh
/// decision. Once applying, recovery can finish only this signed release.
pub(super) struct Approval {
    plan: HomePlan,
    caller: Option<(crate::remote::WorkOwner, CancellationToken)>,
    window: ConsentWindow,
}

impl Phone {
    pub(crate) async fn move_teammates(&self, action: MoveAction) -> Result<Value, String> {
        self.remote.move_teammates(action, Some(self)).await
    }
}

impl Remote {
    pub(in crate::remote) fn receiving_teammates(&self) -> Result<bool, String> {
        Ok(self
            .journal()?
            .is_some_and(|j| matches!(j.phase, Phase::Staged | Phase::Applying))
            || lock(&self.home.upload)
                .as_ref()
                .is_some_and(transport::Upload::pending))
    }

    fn move_owner(&self, caller: Option<&Phone>) -> Result<String, String> {
        let (_, members, key) = self.membership().ok_or(INVALID)?;
        if let Some(phone) = caller {
            if !std::ptr::eq(self, phone.remote.as_ref()) || !phone.owns_work() {
                return Err(DENIED.into());
            }
            return Ok(phone.work_owner.as_ref().ok_or(DENIED)?.admission.clone());
        }
        let me = members.trusts(&key).ok_or(INVALID)?;
        if self.served.is_some() || me.kind != SpaceMemberKind::Desktop {
            return Err(DENIED.into());
        }
        Ok(me.admission.clone())
    }

    pub(super) fn consented(&self, plan: &HomePlan) -> Result<(), String> {
        let Some(selection) = &plan.selection else {
            return Ok(());
        };
        let held = lock(&self.home.approval);
        let proof = held
            .as_ref()
            .filter(|a| a.plan == *plan && !a.window.expired())
            .ok_or(DENIED)?;
        if let Some((grant, cancel)) = &proof.caller {
            if cancel.is_cancelled()
                || self.work_binding(&grant.key).as_ref() != Some(grant)
                || grant.admission != selection.owner
            {
                return Err(DENIED.into());
            }
        } else if self.move_owner(None)? != selection.owner {
            return Err(DENIED.into());
        }
        Ok(())
    }

    fn authorize(&self, p: &HomePlan, caller: Option<&Phone>) -> Result<(), String> {
        let owner = self.move_owner(caller)?;
        if p.selection.as_ref().is_none_or(|s| s.owner != owner) {
            return Err(DENIED.into());
        }
        let mut held = lock(&self.home.approval);
        if held
            .as_ref()
            .is_some_and(|a| a.plan != *p && !a.window.expired())
            && self.journal()?.is_some_and(|j| !terminal(&j))
        {
            return Err(BUSY.into());
        }
        *held = Some(Approval {
            plan: p.clone(),
            caller: caller
                .and_then(|p| p.work_owner.clone().map(|proof| (proof, p.cancel.clone()))),
            window: ConsentWindow::new(REVIEWED),
        });
        Ok(())
    }

    pub(super) fn check_selection(
        &self,
        p: &HomePlan,
        s: &MoveSelection,
        members: &Members,
        source: bool,
    ) -> Result<(), String> {
        let (space, _, _) = self.membership().ok_or(INVALID)?;
        let n = s.ids.len();
        if space.id != s.space
            || s.ids.is_empty()
            || s.ids.len() > 200
            || s.ids.len() != s.parents.len()
            || s.ids.len() != s.agents.len()
            || p.teammates.len() != n
            || !s.ids.windows(2).all(|w| w[0] < w[1])
            || s.ids.iter().any(|id| !crate::paths::valid_persona_id(id))
            || !members.desks.iter().chain(&members.devices).any(|m| {
                m.admission == s.owner
                    && matches!(m.kind, SpaceMemberKind::Desktop | SpaceMemberKind::Phone)
            })
            || (source && parents(&self.agents()?.log, &s.ids)? != s.parents)
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    pub(super) fn capable_peer(&self, p: &HomePlan, source: bool) -> Result<(), String> {
        if p.selection.is_none() {
            return Ok(());
        }
        let peer = if source { &p.to } else { &p.from };
        self.home_peer(peer, &p.root)?;
        if self.link_registry()?.takes(&peer.desk, linked::SPACE_MOVE) != Some(true) {
            return Err(UPDATE.into());
        }
        Ok(())
    }

    /// Never rotate away the only copy of a retirement. An older journal
    /// remains authoritative for the old one-way protocol until archived.
    /// A finished selection's journal is never left to rotate: it is
    /// cleared once archived (`complete`, `forget_archived`).
    pub(super) fn rotate(&self, plan: &HomePlan) -> Result<(), String> {
        if plan.selection.is_none() {
            return Ok(());
        }
        if home_pending(&self.root) || history(&self.root)?.contains(&plan.id) {
            return Err(BUSY.into());
        }
        let Some(old) = self.journal()? else {
            return Ok(());
        };
        if !terminal(&old) || old.plan.selection.is_some() {
            return Ok(());
        }
        let cert = self.certificate()?.ok_or(IO)?;
        if cert.appointment != Appointment::from(&old.plan) {
            return Err(IO.into());
        }
        let (_, members, _) = self.membership().ok_or(INVALID)?;
        archive(&self.root, &old, &cert, &members)?;
        clear(&self.root, STATE)
    }

    async fn review_move(
        &self,
        desk: &str,
        mut ids: Vec<String>,
        resume: bool,
        owner: String,
    ) -> Result<HomePlan, String> {
        let _gate = self.home.gate.lock().await;
        if home_pending(&self.root) || self.journal()?.is_some_and(|j| !terminal(&j)) {
            return Err(BUSY.into());
        }
        let (space, members, key) = self.membership().ok_or(INVALID)?;
        let from = pin(members.trusts(&key).ok_or(INVALID)?);
        let to = pin(members
            .desks
            .iter()
            .find(|m| m.subject.id == desk)
            .ok_or(INVALID)?);
        let room = self.home_sessions()?;
        let _policy = room.policy_update_lock().lock_owned().await;
        let _idle = quiet(&room).await?;
        let log = &self.agents()?.log;
        let _sealed = log.begin_move().map_err(|_| BUSY)?;
        ids.sort();
        let pack = memory::selected(log, Some(&ids))?;
        let mut plan = pack.describe(
            Uuid::new_v4().to_string(),
            members.root().to_string(),
            from,
            to,
        )?;
        plan.schedules = u32::try_from(pack.running().len()).map_err(|_| INVALID)?;
        plan.selection = Some(MoveSelection {
            space: space.id,
            owner,
            parents: parents(log, &ids)?,
            ids,
            agents: pack.agents(),
            running: pack.running(),

            resume,
        });
        pack.check(&plan)?;
        self.check_plan(&plan, true)?;
        self.capable_peer(&plan, true)?;
        // Still idle and sealed: nothing of theirs has run since the
        // snapshot, and nothing by itself will until the plan is done with.
        let selection = plan.selection.as_ref().ok_or(INVALID)?;
        room.hold_for_move(&plan.id, &selection.ids, ConsentWindow::new(REVIEWED));
        Ok(plan)
    }

    pub(crate) async fn move_teammates(
        self: &Arc<Self>,
        action: MoveAction,
        caller: Option<&Phone>,
    ) -> Result<Value, String> {
        let owner = self.move_owner(caller)?;
        let cancel = matches!(action, MoveAction::Cancel { .. });
        match action {
            MoveAction::Status => Ok(json!(self.home_status()?)),
            MoveAction::Review { desk, ids, resume } => {
                Ok(json!(self.review_move(&desk, ids, resume, owner).await?))
            }
            MoveAction::Approve { plan } => {
                self.check_plan(&plan, false)?;
                self.capable_peer(&plan, false)?;
                self.authorize(&plan, caller)?;
                let cancel = caller.map(|p| p.cancel.clone()).unwrap_or_default();
                Ok(json!(self.approve_incoming(*plan, owner, cancel).await?))
            }
            MoveAction::Start { plan, permit } => {
                let id = plan.id.clone();
                let started = async {
                    self.check_plan(&plan, true)?;
                    self.capable_peer(&plan, true)?;
                    self.authorize(&plan, caller)?;
                    self.prepare_home(*plan, permit).await?;
                    self.finish_transfer(&id, false, true).await
                }
                .await;
                // Moved teammates have no work left here, and a plan that
                // did not start needs a fresh review: either way the hold
                // has done its part.
                self.home_sessions()?.release_move_hold(&id);
                Ok(json!(started?))
            }
            MoveAction::Resume { transfer } | MoveAction::Cancel { transfer } => {
                if cancel {
                    self.home_sessions()?.release_move_hold(&transfer);
                }
                // A finished move lives in the history alone. Resuming it
                // again changes nothing and says where things stand.
                if !cancel
                    && self.journal()?.is_none_or(|j| j.plan.id != transfer)
                    && history(&self.root)?
                        .done
                        .get(&transfer)
                        .is_some_and(|done| {
                            done.record
                                .plan
                                .selection
                                .as_ref()
                                .is_some_and(|s| s.owner == owner)
                        })
                {
                    return Ok(json!(self.home_status()?));
                }
                let record = self.transfer(&transfer)?;
                if !cancel && !retired(&record) {
                    return Err(INVALID.into());
                }
                self.authorize(&record.plan, caller)?;
                if cancel {
                    Ok(json!(self.cancel_home(&transfer).await?))
                } else {
                    Ok(json!(self.finish_transfer(&transfer, false, true).await?))
                }
            }
        }
    }
}

pub(super) fn restore_fences(log: &crate::log::Log) -> Result<(), String> {
    let all = history(log.root())?;
    if all.is_empty()
        && log
            .root()
            .join(HISTORY_MARKER)
            .try_exists()
            .map_err(|_| IO)?
    {
        return Err(IO.into());
    }
    let current = get::<Journal>(log.root(), STATE)?;
    let events = log.try_load_strict(&StreamId::Room).map_err(|_| IO)?;
    if !recorded(&events, &all, current.as_ref()) || (home_pending(log.root()) && current.is_none())
    {
        return Err(IO.into());
    }
    for done in all.done.values() {
        if !protects(&events, &done.record) {
            return Err(IO.into());
        }
        if retired(&done.record) {
            log.fence_retired(Some(&done.record.ids));
        }
    }
    // An entry that does not check out proves nothing either way: every
    // identity it could stand for stays fenced, and the rest of the desk
    // goes on.
    log.fence_retired(Some(&all.unproved(&events)));
    if let Some(j) = current {
        if retired(&j) {
            log.fence_retired(Some(&j.ids));
        }
        if j.phase == Phase::Applying {
            log.hold_import(true);
        }
    }
    Ok(())
}
