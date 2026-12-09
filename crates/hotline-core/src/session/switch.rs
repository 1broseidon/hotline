//! Moving a teammate to another agent (`session.set_backend`), once its
//! record names the new one: the teammate brought up on it, and, when it does
//! not start, put back on the agent, model and effort it ran on before, with
//! one quiet line on its conversation (owner's answer 1, 2026-12-08).
//!
//! The record is written first, by the wire, so a desk that restarts mid-switch
//! starts the teammate on the new agent and a failure there is the error card
//! a failed start has always been. What a switch on its way and one that did
//! not land are is the running desk's alone, and lives here.

use super::*;
use crate::contract::AgentSwitch;
use crate::driver::failure::Failure;

/// A teammate's switch, as the room holds it.
pub(super) enum Switch {
    /// On its way: the record names `target`; `previous` is the record the
    /// teammate ran on, which a start that fails goes back to.
    Pending {
        token: u64,
        previous: Box<Persona>,
        target: String,
        waiting: bool,
    },
    /// It did not land, and why: until the next switch, or one that lands.
    Failed {
        target: String,
        kind: String,
        said: String,
    },
}

/// How a start that did not bring the new agent up says why: the failure kind
/// a notice carries, else the one its words classify as.
fn failure_kind(text: &str) -> String {
    let kind = text
        .find("{\"hotlineFailure\":")
        .and_then(|at| serde_json::from_str::<Value>(&text[at..]).ok())
        .and_then(|notice| {
            notice["hotlineFailure"]["kind"]
                .as_str()
                .map(str::to_string)
        });
    kind.unwrap_or_else(|| {
        serde_json::to_value(Failure::classify(text, None, "start").kind)
            .ok()
            .and_then(|kind| kind.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string())
    })
}

/// The words a failure's notice opens with ("Agent did not start: ..."),
/// without the diagnosis after them.
fn first_words(text: &str) -> String {
    text.split("\n\n").next().unwrap_or(text).trim().to_string()
}

impl Room {
    /// A switch begun: the record already names `target`. A switch that
    /// replaces one still on its way keeps the agent the teammate last ran
    /// on to go back to, never the one it was only moving to.
    pub fn agent_switch_begin(
        &self,
        persona_id: &str,
        previous: &Persona,
        target: &str,
        waiting: bool,
    ) -> u64 {
        let token = self
            .switch_tokens
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        {
            let mut switches = lock(&self.agent_switches);
            let previous = match switches.remove(persona_id) {
                Some(Switch::Pending { previous, .. }) => previous,
                _ => Box::new(previous.clone()),
            };
            switches.insert(
                persona_id.to_string(),
                Switch::Pending {
                    token,
                    previous,
                    target: target.to_string(),
                    waiting,
                },
            );
        }
        self.tell_switch(persona_id);
        token
    }

    /// A switch refused before anything changed, said on the agent's row.
    pub fn agent_switch_refused(&self, persona_id: &str, target: &str, kind: &str, said: &str) {
        {
            let mut switches = lock(&self.agent_switches);
            // A refusal while another switch is on its way leaves that one be.
            if matches!(switches.get(persona_id), Some(Switch::Pending { .. })) {
                return;
            }
            switches.insert(
                persona_id.to_string(),
                Switch::Failed {
                    target: target.to_string(),
                    kind: kind.to_string(),
                    said: said.to_string(),
                },
            );
        }
        self.tell_switch(persona_id);
    }

    /// The switch as the teammate's session info says it.
    pub(super) fn agent_switch_view(&self, persona_id: &str) -> Option<AgentSwitch> {
        match lock(&self.agent_switches).get(persona_id)? {
            Switch::Pending {
                target, waiting, ..
            } => Some(AgentSwitch {
                backend_id: target.clone(),
                waiting: *waiting,
                failure: None,
                said: None,
            }),
            Switch::Failed { target, kind, said } => Some(AgentSwitch {
                backend_id: target.clone(),
                waiting: false,
                failure: Some(kind.clone()),
                said: Some(said.clone()),
            }),
        }
    }

    /// Whether a start of this teammate on `backend_id` is a switch finding
    /// out if the agent starts, which a failure takes back: its failure is
    /// then said on the switcher's row and in one quiet line, not as the
    /// error card a failed start puts on the conversation.
    pub(super) fn switch_probing(&self, persona_id: &str, backend_id: &str) -> bool {
        matches!(
            lock(&self.agent_switches).get(persona_id),
            Some(Switch::Pending { previous, target, waiting: false, .. })
                if target == backend_id && previous.backend_id != *target
        )
    }

    fn tell_switch(&self, persona_id: &str) {
        let _ = self.info_changes.send(self.info(persona_id));
    }

    /// [`Self::agent_switch_held`] left running: answers once it is placed
    /// behind the teammate's start gate, so a message sent after the answer
    /// waits for the switch and reaches the agent it settles on.
    pub async fn agent_switch_soon(
        self: &Arc<Self>,
        persona_id: &str,
        token: u64,
    ) -> Result<(), String> {
        let working = self.working()?;
        let gate = self.start_gate(persona_id);
        let (placed, answer) = oneshot::channel::<()>();
        let room = self.clone();
        let persona_id = persona_id.to_string();
        tokio::spawn(async move {
            let _working = working;
            let mut queued = std::pin::pin!(gate.lock_owned());
            // One poll takes the gate or a place in its queue; it must stay
            // the task's first await (see `reattach_soon`).
            let at_once =
                std::future::poll_fn(|cx| std::task::Poll::Ready(queued.as_mut().poll(cx))).await;
            let _held = match at_once {
                std::task::Poll::Ready(held) => {
                    let _ = placed.send(());
                    held
                }
                std::task::Poll::Pending => {
                    let _ = placed.send(());
                    queued.await
                }
            };
            send_trace::holding(&persona_id, "switch agent");
            room.agent_switch_held(&persona_id, token).await;
        });
        let _ = answer.await;
        Ok(())
    }

    /// The switch itself, behind the start gate. A later switch supersedes
    /// this one and does its own work. Otherwise the teammate comes up on
    /// its new agent (restarted when running, started when not, so a failure
    /// is found while the person watches); one that does not start puts the
    /// record back as it was, says so on the row and in one quiet line, and
    /// brings the teammate up on the agent it ran on, whose saved session was
    /// never withdrawn. When that agent does not start either, the teammate
    /// stays on it with its error card, as any failed start.
    pub(super) async fn agent_switch_held(self: &Arc<Self>, persona_id: &str, token: u64) {
        let (previous, target) = {
            let mut switches = lock(&self.agent_switches);
            match switches.get_mut(persona_id) {
                Some(Switch::Pending {
                    token: current,
                    previous,
                    target,
                    waiting,
                }) if *current == token => {
                    *waiting = false;
                    ((**previous).clone(), target.clone())
                }
                _ => return,
            }
        };
        self.tell_switch(persona_id);
        let failure = match self.switch_start(persona_id).await {
            Err(error) => Some((failure_kind(&error), error)),
            Ok(()) => lock(&self.sessions)
                .get(persona_id)
                .and_then(|session| session.driver.startup_failure())
                .map(|text| (failure_kind(&text), text)),
        };
        let current = matches!(
            lock(&self.agent_switches).get(persona_id),
            Some(Switch::Pending { token: now, .. }) if *now == token
        );
        if !current {
            return;
        }
        let Some((kind, text)) = failure.filter(|_| previous.backend_id != target) else {
            lock(&self.agent_switches).remove(persona_id);
            self.tell_switch(persona_id);
            return;
        };
        if let Err(error) = self.switch_back(persona_id, &previous).await {
            eprintln!(
                "{persona_id} could not go back to {}: {error}",
                previous.backend_id
            );
        }
        lock(&self.agent_switches).insert(
            persona_id.to_string(),
            Switch::Failed {
                target: target.clone(),
                kind,
                said: first_words(&text),
            },
        );
        self.tell_switch(persona_id);
        let name = crate::driver::acp::registry::cached_backends(self.log.root())
            .into_iter()
            .find(|backend| backend.id == target)
            .map_or(target, |backend| backend.name);
        self.write(
            persona_id,
            &TranscriptEvent::Notice {
                id: new_id(),
                ts: now_ms(),
                level: NoticeLevel::Info,
                text: format!("{name} didn't start"),
            },
        );
        // The agent it ran on, back as it was; a failure of its own is said as
        // a failed restart is (`say_restart_failed`): on its conversation.
        if let Err(error) = self.switch_start(persona_id).await {
            eprintln!(
                "{persona_id} did not come back on {}: {error}",
                previous.backend_id
            );
            self.say_refused_start(persona_id, error);
        }
    }

    /// Up on the agent the record names, behind the held gate: a running
    /// session restarted, a teammate at rest started.
    async fn switch_start(self: &Arc<Self>, persona_id: &str) -> Result<(), String> {
        self.reattach_held(persona_id).await?;
        let capability = self.capability_lease(persona_id);
        capability.check()?;
        if lock(&self.sessions).contains_key(persona_id) {
            return Ok(());
        }
        self.start_now(persona_id, capability, false)
            .await
            .map(|_| ())
    }

    /// The record back on the agent, model, effort and settings it ran on,
    /// under the policy lock, leaving whatever else changed meanwhile (a new
    /// name, a goal) as it is now.
    async fn switch_back(&self, persona_id: &str, previous: &Persona) -> Result<(), String> {
        let gate = self.policy_update_lock();
        let _held = gate.lock().await;
        let mut back = self.persona(persona_id)?;
        back.backend_id.clone_from(&previous.backend_id);
        back.model_id.clone_from(&previous.model_id);
        back.effort_id.clone_from(&previous.effort_id);
        back.config_choices.clone_from(&previous.config_choices);
        back.updated_at = chrono::Utc::now().timestamp_millis();
        room::append_persona(&self.log, &back)
    }
}
