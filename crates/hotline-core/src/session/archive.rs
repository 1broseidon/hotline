//! Archiving a teammate, and the desk's own archiving of one left quiet.
//!
//! An archived teammate is its record with `archivedAt` on it
//! ([`crate::room::archived`]). Nothing of it is removed: its conversations,
//! memory, files, settings, picture, grants and the Always it holds stay as
//! they are. What changes is that [`crate::room::roster`] no longer lists
//! it, and everything that asks who is on the team reads the roster: a
//! session does not start, a job does not fire ([`super::schedule`]), a
//! colleague's `send` finds nobody by that name, and no client's roster
//! draws it. So archiving is one write, after the stop a removal makes
//! first, and restoring is one write back.
//!
//! - **Archive.** The teammate's work is revoked as a change to its policy
//!   revokes it, and its authority stays closed until it is restored, so a
//!   lease taken before or after is refused. The record is stamped, the lead is settled as a removal
//!   settles it, its session is stopped and what linked desks sent it is
//!   closed, and a computer it had on is stopped. The container is kept,
//!   not removed, so its disk is there when the teammate is back.
//! - **Restore.** The stamp comes off and the clock of the jobs is woken.
//!   Missed times follow the clock's one rule ([`super::schedule`]): a
//!   loop's run more than two hours late is skipped and waits for its next
//!   time, and a one-shot runs once, however late. Nothing is caught up.
//! - **The sweep.** With `archiveAfterDays` set, the room's clock archives a
//!   teammate nothing has been said to or done by for that long, unless
//!   [`Room::kept_in_view`] says it stays. Nothing announces it.

use super::{Room, lock, now_ms};
use crate::contract::{InboxState, Persona, SessionState};
use crate::room;
use crate::store::inbox as kept;
use crate::store::previews;
use std::sync::Arc;

const DAY_MS: i64 = 24 * 3_600_000;

impl Room {
    /// Archives a teammate. One already archived is left as it is, so a
    /// press repeated after a lost answer is not an error.
    pub async fn archive(self: &Arc<Self>, persona_id: &str) -> Result<(), String> {
        if self.archived_persona(persona_id).is_some() {
            return Ok(());
        }
        let had_computer = {
            let gate = self.policy_update_lock();
            let _held = gate.lock().await;
            self.archive_now(persona_id)?
        };
        // With the policy lock let go, as a change's stop is made.
        if had_computer {
            self.computer_taken_away(persona_id, crate::computer::Taken::Stop)
                .await?;
        }
        Ok(())
    }

    /// The caller holds the policy lock. Answers whether the teammate had
    /// its computer on, which the caller stops once the lock is let go.
    fn archive_now(&self, persona_id: &str) -> Result<bool, String> {
        let mut persona = self.persona(persona_id)?;
        self.invalidate(persona_id)?;
        persona.archived_at = Some(now_ms());
        room::append_persona(&self.log, &persona)?;
        // An archived lead is no lead, and the one teammate left, if one
        // is, leads.
        room::settle_lead(&self.log)?;
        let _ = self.stop(persona_id);
        // What linked desks sent it ends here, and they are told.
        self.close_linked_items_of(persona_id);
        super::ledger::forget(persona_id);
        Ok(persona.computer.is_some_and(|computer| computer.enabled))
    }

    /// Puts an archived teammate back on the roster as it was. One already
    /// on the roster is left as it is.
    pub async fn restore(&self, persona_id: &str) -> Result<(), String> {
        let gate = self.policy_update_lock();
        let _held = gate.lock().await;
        let Some(persona) = self.archived_persona(persona_id) else {
            return self.persona(persona_id).map(drop);
        };
        let _tag = crate::remote::tags::admit_teammate(self.log.root())?;
        self.reopen_archived(persona)
    }

    /// The phone cannot start background work by restoring an old identity.
    /// Persist the pause first, under the scheduler writer, while the
    /// archived flag still prevents dispatch. Never revive a moved copy.
    pub(crate) async fn restore_reviewed(
        &self,
        id: &str,
        at: i64,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(), String> {
        let gate = self.policy_update_lock();
        let _held = gate.lock().await;
        let _tag = crate::remote::tags::admit_teammate(self.log.root())?;
        let _jobs = super::lock(&self.schedule_mutations);
        let changed = "This teammate or desk changed. Open the archive again.";
        let persona = self
            .archived_persona(id)
            .filter(|p| p.archived_at == Some(at))
            .ok_or(changed)?;
        if !self.log.can_restore_teammate(id) || self.held_after_restore() || !current() {
            return Err(changed.into());
        }
        for mut job in room::all_jobs(&self.log)
            .into_iter()
            .filter(|job| job.persona_id == id && job.ended_at.is_none())
        {
            job.paused_on_move = Some(true);
            room::append_schedule(&self.log, &job)?;
        }
        self.reopen_archived(persona)
    }

    fn reopen_archived(&self, mut persona: Persona) -> Result<(), String> {
        let persona_id = persona.id.clone();
        persona.archived_at = None;
        // Restoring it is the latest thing done with it, which is what the
        // sweep counts its quiet from.
        persona.updated_at = now_ms();
        room::append_persona(&self.log, &persona)?;
        // Archiving closed its authority as a policy change does, and
        // nothing reopened it since. With the record back, it is the
        // teammate's again for its next start.
        self.capability_epoch(&persona_id).activate();
        // A desk whose only teammate this is has it as its lead.
        room::settle_lead(&self.log)?;
        self.schedule_changed.notify_one();
        Ok(())
    }

    /// Refuses, by name, what was asked of an archived teammate, ahead of
    /// its closed authority, which would not say why. A teammate with a
    /// session up is not archived, since archiving stops it and nothing
    /// starts it again, so the room is read only for one that is down: a
    /// message to a teammate at work pays nothing for this. It is the stamp
    /// on the record that refuses, not the authority, which a desk that has
    /// restarted holds open again.
    pub(super) fn not_archived(&self, persona_id: &str) -> Result<(), String> {
        if lock(&self.sessions).contains_key(persona_id) {
            return Ok(());
        }
        match self.archived_persona(persona_id) {
            Some(archived) => Err(room::archived_words(&archived.name)),
            None => Ok(()),
        }
    }

    pub(super) fn archived_persona(&self, persona_id: &str) -> Option<Persona> {
        room::archived(&self.log)
            .into_iter()
            .find(|persona| persona.id == persona_id)
    }

    /// Archives every teammate quiet for longer than the room's
    /// `archiveAfterDays`, when the person has set it. A desk held after a
    /// restore does nothing by itself, this included.
    pub(crate) async fn sweep_archive(self: &Arc<Self>, now: i64) {
        if self.held_after_restore() {
            return;
        }
        for persona in room::roster(&self.log) {
            if self.held_for_move(&persona.id) {
                continue;
            }
            let had_computer = {
                let gate = self.policy_update_lock();
                let _held = gate.lock().await;
                // Looked at under the lock the archive is written under, so a
                // change made meanwhile is seen. The period too, for each
                // teammate, since stopping the one before's computer can take
                // a while: nor is anyone archived by a period the Space
                // decides until this desk's copy of it is the Space's.
                if !crate::remote::space_settings::copy_ready(&self.log) {
                    return;
                }
                let Some(days) = room::archive_after_days(&self.log) else {
                    return;
                };
                let quiet_before = now - days * DAY_MS;
                let Ok(persona) = self.persona(&persona.id) else {
                    continue;
                };
                if self.last_active(&persona) >= quiet_before || self.kept_in_view(&persona) {
                    continue;
                }
                match self.archive_now(&persona.id) {
                    Ok(had_computer) => had_computer,
                    Err(error) => {
                        eprintln!("{} could not be archived: {error}", persona.name);
                        continue;
                    }
                }
            };
            if had_computer
                && let Err(error) = self
                    .computer_taken_away(&persona.id, crate::computer::Taken::Stop)
                    .await
            {
                eprintln!("{error}");
            }
        }
    }

    /// When anything was last said to or done by a teammate: the newest line
    /// of its conversation, or when its record was made or last changed,
    /// whichever is later. A restore changes the record, so a teammate just
    /// restored is not archived again at the next look.
    fn last_active(&self, persona: &Persona) -> i64 {
        let spoken = previews::tail(self.log.root(), &persona.id)
            .iter()
            .filter_map(|event| event["ts"].as_i64())
            .max()
            .unwrap_or(0);
        spoken.max(persona.created_at).max(persona.updated_at)
    }

    /// Whether the desk leaves a quiet teammate on the roster: the lead, a
    /// pinned teammate, one with a job still to run, one a card or a held
    /// message waits on the person for, and one that is working.
    fn kept_in_view(&self, persona: &Persona) -> bool {
        let id = persona.id.as_str();
        room::team_lead(&self.log).as_deref() == Some(id)
            || room::pinned_teammates(&self.log)
                .iter()
                .any(|pin| pin == id)
            || room::schedules(&self.log)
                .iter()
                .any(|job| job.persona_id == id)
            || self.waits_on_the_person(id)
            || self.at_work(id)
    }

    /// A card in its conversation or one of its threads has no answer yet,
    /// or a message to or from it waits on the person's card to be let in.
    fn waits_on_the_person(&self, persona_id: &str) -> bool {
        let tail = previews::tail(self.log.root(), persona_id);
        previews::live::State::of(&tail).waiting()
            || self.threads_waiting(persona_id)
            || super::inbox::kept_ids(&self.log).iter().any(|inbox| {
                kept::of(&self.log, inbox).iter().any(|item| {
                    item.held
                        && item.state != InboxState::Closed
                        && (item.to == persona_id || item.from == persona_id)
                })
            })
    }

    /// A turn of its own is running or starting, or one of its threads,
    /// jobs, calls or subagents is.
    fn at_work(&self, persona_id: &str) -> bool {
        let info = self.info(persona_id);
        matches!(info.state, SessionState::Starting | SessionState::Thinking)
            || info.awaiting_subagents
            || self.sides(persona_id).iter().any(|side| side.working)
            || !self.working_jobs(persona_id).is_empty()
            || !self.working_calls(persona_id).is_empty()
            || !self.subagents(persona_id).is_empty()
    }
}
