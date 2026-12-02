//! The Updates screen's harnesses: where each stands, a check, an update
//! (`driver::acp::updates`). The person's action, on the desk's own
//! authority: a companion seat reaches none of it.

use super::*;
use crate::contract::{HarnessUpdate, HarnessUpdates};

impl Room {
    /// Where each harness stands, as last checked. A check six hours old, or
    /// none yet, starts one in the background; this answers at once.
    pub fn harness_updates(self: &Arc<Self>) -> HarnessUpdates {
        if self.harness_updates.due(now_ms()) {
            let room = self.clone();
            tokio::spawn(async move {
                room.harness_updates_check().await;
            });
        }
        self.harness_updates.view()
    }

    /// Checks every harness now.
    pub async fn harness_updates_check(&self) -> HarnessUpdates {
        self.harness_updates
            .check(self.log.root(), &self.backends_in_use(), now_ms())
            .await
    }

    /// Updates one harness. A running session keeps the version it started
    /// with; its teammate gets the new one at its next start. Where a running
    /// program's file cannot be replaced (Windows), the agents that run the
    /// CLI being replaced are let go of first ([`Room::let_go_of_harness`]).
    pub async fn harness_update(&self, backend_id: &str) -> Result<HarnessUpdate, String> {
        self.harness_updates
            .update_letting_go(self.log.root(), backend_id, |name| {
                self.let_go_of_harness(backend_id, name)
            })
            .await
    }

    /// Lets go of every agent on `backend_id` that is between turns, so the
    /// CLI they run can be replaced, and answers whether it stopped any. Each
    /// goes the way the room already lets go of an agent it will start again
    /// later, and starts again on the next line said to it, as after a
    /// restart: a main session as a chapter's swap takes it out
    /// ([`Room::swap_out_unless_claimed`], its teammate's start gate held and
    /// its standing authority left as it is), a work thread as the idle
    /// sweep parks it ([`Room::park_if_idle`]), and a job's agent as the
    /// sweep lets go of it ([`Room::park_job`]). Nothing is interrupted and
    /// nothing waiting is dropped: while any of them is working, starting,
    /// on a call, running a helper or a background command, or owed a
    /// chapter's swap, the update is refused with a sentence naming whose
    /// work it is, and nothing is stopped.
    fn let_go_of_harness(&self, backend_id: &str, harness: &str) -> Result<bool, String> {
        let _working = self.working()?;
        let on_it: Vec<String> = room::roster(&self.log)
            .into_iter()
            .filter(|persona| persona.backend_id == backend_id)
            .map(|persona| persona.id)
            .collect();
        let sessions: Vec<Arc<Session>> = lock(&self.sessions)
            .values()
            .filter(|session| session.backend_id == backend_id)
            .cloned()
            .collect();
        let mut busy: Vec<String> = Vec::new();
        // Held until every session is out: a start, a message or a swap
        // under way holds its teammate's gate, and is waited on by nobody.
        let mut gates = Vec::new();
        for session in &sessions {
            let persona_id = &session.persona_id;
            let Ok(held) = self.start_gate(persona_id).try_lock_owned() else {
                busy.push(persona_id.clone());
                continue;
            };
            gates.push(held);
            let working = lock(&session.turns).running
                || lock(&session.next_chapter).is_some()
                || {
                    let info = lock(&session.info);
                    matches!(info.state, SessionState::Thinking | SessionState::Starting)
                        || info.awaiting_subagents
                        || !info.processes.is_empty()
                }
                || self.on_the_call(&ThreadId::dm(persona_id));
            if working {
                busy.push(persona_id.clone());
            }
        }
        for persona_id in &on_it {
            let starting = !sessions
                .iter()
                .any(|session| &session.persona_id == persona_id)
                && self.info(persona_id).state == SessionState::Starting;
            if starting {
                busy.push(persona_id.clone());
            }
        }
        // A helper or a command the harness left running is that teammate's
        // work, on whichever thread it runs.
        for persona_id in sessions
            .iter()
            .map(|session| &session.persona_id)
            .chain(&on_it)
        {
            if lock(&self.subagents).contains_key(persona_id) {
                busy.push(persona_id.clone());
            }
        }
        let (ending, sides): (Vec<_>, Vec<_>) = self
            .sides
            .all()
            .into_iter()
            .filter(|side| side.backend_id() == backend_id)
            .partition(|side| side.is_ending());
        for side in &sides {
            if side.working() || self.on_the_call(&side.thread) {
                busy.push(side.teammate().to_string());
            }
        }
        let mut jobs = Vec::new();
        for (job_id, persona_id, backend, working) in self.jobs_looked_at() {
            let mine = match &backend {
                Some(backend) => backend == backend_id,
                // An agent still being built is its teammate's harness's.
                None => working && on_it.contains(&persona_id),
            };
            if !mine {
                continue;
            }
            if working {
                busy.push(persona_id);
            } else {
                jobs.push(job_id);
            }
        }
        if !busy.is_empty() {
            return Err(self.working_on(harness, &busy));
        }
        // A thread already being let go of is given the same time to be gone.
        let mut stopped = !ending.is_empty();
        for session in &sessions {
            let persona_id = &session.persona_id;
            match self.swap_out_unless_claimed(persona_id, true, false, Some(session)) {
                Some((_, Some(_))) => {
                    stopped = true;
                    // At rest as after a restart: not running, and started
                    // by the next line said to it.
                    let _lifecycle = lock(&self.lifecycle);
                    if !lock(&self.sessions).contains_key(persona_id) {
                        self.rest_as(persona_id, SessionState::Idle, None, false);
                    }
                }
                Some((_, None)) => {}
                None => busy.push(persona_id.clone()),
            }
        }
        drop(gates);
        for side in &sides {
            if self.park_if_idle(side, None) {
                stopped = true;
            } else {
                busy.push(side.teammate().to_string());
            }
        }
        for job_id in &jobs {
            self.park_job(job_id);
            stopped = true;
        }
        // A line that claimed a turn between the look and the stop: what was
        // let go of starts again at its next line, and the update waits.
        if !busy.is_empty() {
            return Err(self.working_on(harness, &busy));
        }
        Ok(stopped)
    }

    /// "Claude Code is working for Goldie. Update when it is idle.", naming
    /// each teammate once, in the roster's order.
    fn working_on(&self, harness: &str, persona_ids: &[String]) -> String {
        let names: Vec<String> = room::roster(&self.log)
            .into_iter()
            .filter(|persona| persona_ids.contains(&persona.id))
            .map(|persona| persona.name)
            .collect();
        let names = match names.as_slice() {
            [] => "a teammate".to_string(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        format!("{harness} is working for {names}. Update when it is idle.")
    }

    /// The harnesses the roster's teammates are set to.
    fn backends_in_use(&self) -> Vec<String> {
        let mut used: Vec<String> = room::roster(&self.log)
            .into_iter()
            .map(|persona| persona.backend_id)
            .collect();
        used.sort();
        used.dedup();
        used
    }

    /// Checks and updates harnesses on a scripted machine.
    #[cfg(test)]
    pub(crate) fn harness_world(&self, world: Arc<dyn crate::driver::acp::updates::World>) {
        self.harness_updates.use_world(world);
    }
}
