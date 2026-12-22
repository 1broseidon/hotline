//! Starting a teammate's session and ending it: the start gate, the
//! capability lease a start runs under, and invalidating, stopping and
//! reattaching what is running.

use super::*;
use crate::driver::acp::plan::Extent;

impl Room {
    /// Brings a teammate up, on the driver its backend names. One caller at a
    /// time per teammate; see [`Room::starts`]. A teammate that is already up
    /// is the answer: the second caller — a schedule firing as the window
    /// starts the same teammate — gets the session that exists, not a second
    /// agent on the same tape that only one of them could ever stop.
    pub async fn start(self: &Arc<Self>, persona_id: &str) -> Result<SessionInfo, String> {
        self.start_saying(persona_id, false).await
    }

    /// [`Room::start`] for a person waiting on the teammate: a message sent
    /// from the window, a phone or a call, or Start pressed. A start that is
    /// refused is also said in the teammate's conversation
    /// ([`Room::say_refused_start`]), because the band that shows the reason
    /// is the window's alone, and a phone, whose words simply come back,
    /// reads only the conversation.
    pub async fn start_for_person(
        self: &Arc<Self>,
        persona_id: &str,
    ) -> Result<SessionInfo, String> {
        self.start_saying(persona_id, true).await
    }

    async fn start_saying(
        self: &Arc<Self>,
        persona_id: &str,
        say: bool,
    ) -> Result<SessionInfo, String> {
        let _working = self.working()?;
        self.not_archived(persona_id)?;
        let capability = self.capability_lease(persona_id);
        let gate = self.start_gate(persona_id);
        let _held = gate.lock().await;
        send_trace::holding(persona_id, "start");
        capability.check()?;
        if lock(&self.sessions).contains_key(persona_id) {
            self.session(persona_id)?;
            return Ok(self.info(persona_id));
        }
        let started = self.start_now(persona_id, capability, false).await;
        if say {
            started.map_err(|error| self.say_refused_start(persona_id, error))
        } else {
            started
        }
    }

    /// Says why a teammate did not start, as an error notice on its
    /// conversation, when that refusal is what it rests with now: stopped,
    /// with this reason on its band (see [`Room::end_starting`]). A stop
    /// that came first, or the room closing, is not a refusal to explain.
    /// The same words as the line before are not said again, so sending
    /// again to a teammate that still cannot start adds nothing. Returns the
    /// refusal, for the caller to hand back as it was. The caller holds the
    /// teammate's start gate, so two refusals cannot both find the
    /// conversation without it.
    pub(super) fn say_refused_start(&self, persona_id: &str, error: String) -> String {
        let resting = {
            let _lifecycle = lock(&self.lifecycle);
            !lock(&self.sessions).contains_key(persona_id)
                && lock(&self.resting).get(persona_id).is_some_and(|info| {
                    info.state == SessionState::Stopped
                        && info.error.as_deref() == Some(error.as_str())
                })
        };
        if !resting {
            return error;
        }
        let text = match self.persona(persona_id) {
            Ok(persona) => format!("{} did not start: {error}", persona.name),
            Err(_) => error.clone(),
        };
        let said = self
            .tape(persona_id)
            .last()
            .is_some_and(|last| last["kind"] == "notice" && last["text"] == text.as_str());
        if !said {
            self.write(
                persona_id,
                &TranscriptEvent::Notice {
                    id: new_id(),
                    ts: now_ms(),
                    level: NoticeLevel::Error,
                    text,
                },
            );
        }
        error
    }

    /// This teammate's start gate, made the first time anyone starts it.
    pub(crate) fn start_gate(&self, persona_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.starts)
            .entry(persona_id.to_string())
            .or_default()
            .clone()
    }

    pub(super) fn capability_epoch(&self, persona_id: &str) -> CapabilityEpoch {
        lock(&self.capabilities)
            .entry(persona_id.to_string())
            .or_default()
            .clone()
    }

    pub(super) fn capability_lease(&self, persona_id: &str) -> CapabilityLease {
        self.capability_epoch(persona_id).lease()
    }

    /// What a request between two teammates holds of one of them: its
    /// lasting authority, which a chapter's swap or a rebuild leaves alone
    /// and a stop or a policy change ends, scoped so that ending the request
    /// ends it alone.
    pub(super) fn request_lease(&self, persona_id: &str) -> CapabilityLease {
        self.capability_epoch(persona_id).lasting().scoped()
    }

    /// Read-only tools bound to the call under the teammate's authority.
    /// The lease is the teammate's own, so changing its grants on the card
    /// refuses the front's next call.
    pub(crate) fn front_reach(
        self: &Arc<Self>,
        persona: &Persona,
        thread: &ThreadId,
    ) -> Result<FrontReach, String> {
        self.validate_call_thread(&persona.id, thread)?;
        let capability = self.capability_lease(&persona.id);
        Ok(FrontReach {
            tools: TeammateTools::new(self, persona.id.clone())
                .with_capability(capability.clone())
                .for_call(thread.clone())
                .for_front(),
            capability,
        })
    }

    pub(super) fn current_session(&self, candidate: &Arc<Session>) -> bool {
        lock(&self.sessions)
            .get(&candidate.persona_id)
            .is_some_and(|current| Arc::ptr_eq(current, candidate))
    }

    /// The start itself. The caller is holding this teammate's gate.
    ///
    /// The agent is the DM thread's, built and started by
    /// [`Room::thread_agent`] under the Dm policy. What is left here is the
    /// room's part: the session it publishes, the watches it hands the driver's
    /// streams to, and the chapter the conversation is in.
    pub(super) async fn start_now(
        self: &Arc<Self>,
        persona_id: &str,
        capability: CapabilityLease,
        quiet_inbox: bool,
    ) -> Result<SessionInfo, String> {
        {
            let _lifecycle = lock(&self.lifecycle);
            if !lock(&self.sessions).contains_key(persona_id) {
                self.rest_as(persona_id, SessionState::Starting, None, quiet_inbox);
            }
        }
        // However this ends, `Starting` does not outlive it: a start dropped
        // mid-await is a teammate stopped, not one forever starting.
        let ending = Ending {
            room: self.clone(),
            persona_id: persona_id.to_string(),
        };
        // Traced on the heap, so the start's future is no larger untraced.
        let started = if send_trace::on() {
            Box::pin(send_trace::start(
                persona_id,
                self.start_now_inner(persona_id, capability),
            ))
            .await
        } else {
            self.start_now_inner(persona_id, capability).await
        };
        if let Err(error) = &started {
            self.end_starting(persona_id, Some(error.clone()));
        }
        drop(ending);
        started
    }

    /// Ends a start under way that did not bring a session up: the teammate
    /// is stopped, with the reason when there is one. A stop that came first
    /// has already said so, and is left as it said.
    fn end_starting(&self, persona_id: &str, error: Option<String>) {
        let _lifecycle = lock(&self.lifecycle);
        let starting = lock(&self.resting)
            .get(persona_id)
            .is_some_and(|info| info.state == SessionState::Starting);
        if starting && !lock(&self.sessions).contains_key(persona_id) {
            self.rest_as(persona_id, SessionState::Stopped, error, false);
        }
    }

    async fn start_now_inner(
        self: &Arc<Self>,
        persona_id: &str,
        capability: CapabilityLease,
    ) -> Result<SessionInfo, String> {
        let _working = self.working()?;
        capability.check()?;
        let persona = self.with_received(self.persona(persona_id)?);
        capability.check()?;
        let mut agent = self
            .thread_agent(agent::Opening {
                thread: ThreadId::dm(&persona.id),
                persona,
                title: "the main conversation".to_string(),
                opener: None,
                lease: capability.clone(),
                heard_from: None,
            })
            .await?;
        let persona = agent.view.clone();
        let driver = agent.driver.clone();
        let has_computer = agent.computer;
        let reported = agent.started.clone();
        let (info_updates, unprompted, asides, subagents, wakes) = match agent.watches.take() {
            Some(watches) => (
                watches.info,
                watches.unprompted,
                watches.asides,
                watches.subagents,
                watches.wakes,
            ),
            None => (None, None, None, None, None),
        };
        let mut info = idle_info(&persona.id);
        info.state = if driver.startup_failure().is_some() {
            SessionState::Error
        } else {
            SessionState::Ready
        };
        // A switch finding out whether the agent starts says its failure on the
        // switcher's row and in one quiet line, and goes back (`session/switch.rs`).
        if let Some(text) = driver.startup_failure()
            && !self.switch_probing(&persona.id, &persona.backend_id)
        {
            self.write(
                &persona.id,
                &TranscriptEvent::Notice {
                    id: new_id(),
                    ts: now_ms(),
                    level: NoticeLevel::Error,
                    text,
                },
            );
        }
        info.backend_id = Some(persona.backend_id.clone());
        info.agent_name = Some(reported.agent_name);
        info.agent_version = reported.agent_version;
        info.session_id.clone_from(&reported.session_id);
        info.context_restored = reported.context_restored;
        info.models = reported.models;
        info.current_model_id = Some(reported.current_model_id);
        info.model_label = reported.model_label;
        info.modes = reported.modes;
        info.current_mode_id = reported.current_mode_id;
        info.mode_label = reported.mode_label;
        info.configs = reported.configs;
        info.capabilities = reported.capabilities;
        // The account's reading, kept by the room across teammates and
        // restarts, with whatever the agent reported as it started.
        if let Some(reading) = reported.plan_usage {
            self.take_plan(&persona.backend_id, reading, Extent::Part);
        }
        info.plan_usage = self.plan_of(&persona.backend_id);
        let session = Arc::new(Session {
            persona_id: persona.id.clone(),
            computer: has_computer,
            holder: agent.holder.clone(),
            capability: capability.clone(),
            backend_id: persona.backend_id.clone(),
            driver,
            info: Mutex::new(info.clone()),
            turns: Mutex::new(Turns::default()),
            rebuild_for_sign_in: std::sync::atomic::AtomicBool::new(false),
            next_chapter: Mutex::new(None),
            cut: Mutex::new(None),
            pick_up: Mutex::default(),
            input_ready: Notify::new(),
            pending_reply: Mutex::new(None),
            pending_posts: Mutex::new(Vec::new()),
            told_name: Mutex::new(agent.told_name.clone()),
            unread: Mutex::new(Vec::new()),
            voice_origin: Mutex::new(None),
            live_reply: Mutex::new(None),
            dispatched_deliveries: Mutex::new(HashSet::default()),
            glance: Mutex::new(None),
            pending_checkpoint: Mutex::new(
                reported.session_id.filter(|_| !reported.context_restored),
            ),
            indexed: Mutex::new(None),
            told_cookies: Mutex::new(None),
        });
        {
            let _lifecycle = lock(&self.lifecycle);
            // Dropped, the agent is stopped: the session never joined the room.
            capability.check()?;
            lock(&self.sessions).insert(persona.id.clone(), session.clone());
            lock(&self.resting).remove(&persona.id);
            agent.keep();
            let _ = self.info_changes.send(info.clone());
        }
        // What the agent offered as it opened is the offer now: the
        // teammates on it that are not running show it.
        if persona.backend_id != crate::driver::HOTLINE_BACKEND_ID {
            self.redraw_resting(&persona.backend_id);
        }
        if let Some(info_updates) = info_updates {
            self.watch_driver_info(&session, info_updates);
        }
        if let Some(unprompted) = unprompted {
            self.watch_unprompted(&session, unprompted);
        }
        if let Some(asides) = asides {
            self.watch_asides(&session, asides);
        }
        if let Some(subagents) = subagents {
            self.watch_subagents(persona.id.clone(), ThreadId::dm(&persona.id), subagents);
        }
        if let Some(wakes) = wakes {
            self.watch_wakes(&session, wakes);
        }
        if let Some(processes) = session.driver.processes() {
            self.watch_processes(&session, &processes);
        }
        self.read_plan_on_start(&session);
        // Nothing said is outside a chapter: a session that starts on a tape
        // whose last chapter is closed — or that has none at all — opens one.
        self.begin_chapter(&persona.id, &persona.backend_id);
        // Hotline draws the permission cards but does not decide whether the
        // agent sends the requests, and somebody who believes they are behind
        // a gate that is not there should be told.
        let notices = acp::containment_notice(self.log.root(), &persona)
            .into_iter()
            .chain(session.driver.start_notices());
        for text in notices {
            self.write(
                &persona.id,
                &TranscriptEvent::Notice {
                    id: new_id(),
                    ts: now_ms(),
                    level: NoticeLevel::Warn,
                    text,
                },
            );
        }
        // A newer version of the agent, and the like: said quietly, once.
        for text in session.driver.start_infos() {
            self.write(
                &persona.id,
                &TranscriptEvent::Notice {
                    id: new_id(),
                    ts: now_ms(),
                    level: NoticeLevel::Info,
                    text,
                },
            );
        }
        // A mode the agent's own settings bar was not launched; the record
        // stops naming it, so the picker and the next start agree with the
        // process, and the person is told once.
        let barred = session.driver.barred_mode();
        if let Some(barred) = &barred {
            self.forget_barred_mode(&persona.id, &persona.backend_id, barred)
                .await;
        }
        // A teammate moved from Cursor says where it is now, and what of
        // its model and effort Grok Build did not take: once, quietly.
        for text in acp::moved_notes(self.log.root(), &persona, &info)
            .into_iter()
            // Not in Always approve after all: the line above said why.
            .filter(|text| barred.is_none() || *text != acp::MOVED_ALWAYS_APPROVE)
        {
            self.write(
                &persona.id,
                &TranscriptEvent::Notice {
                    id: new_id(),
                    ts: now_ms(),
                    level: NoticeLevel::Info,
                    text: text.to_string(),
                },
            );
        }
        send_trace::step("started");
        Ok(info)
    }

    /// The record no longer names a mode the agent's settings barred at its
    /// start, nor is it kept as the person's pick to restore; said once on
    /// the conversation. A record that moved on meanwhile is left alone.
    async fn forget_barred_mode(&self, persona_id: &str, backend_id: &str, barred: &str) {
        let forgot = {
            let gate = self.policy_update_lock();
            let _held = gate.lock().await;
            match self.persona(persona_id) {
                Ok(mut now)
                    if now.backend_id == backend_id && now.mode_id.as_deref() == Some(barred) =>
                {
                    now.mode_id = None;
                    now.updated_at = chrono::Utc::now().timestamp_millis();
                    room::append_persona(&self.log, &now)
                        .inspect_err(|error| {
                            eprintln!("{persona_id}'s barred mode was not cleared: {error}");
                        })
                        .is_ok()
                }
                _ => false,
            }
        };
        if !forgot {
            return;
        }
        super::switch::mode_unchosen(self.log.root(), persona_id, backend_id, barred);
        self.write(
            persona_id,
            &TranscriptEvent::Notice {
                id: new_id(),
                ts: now_ms(),
                level: NoticeLevel::Info,
                text: acp::ALWAYS_APPROVE_BLOCKED.to_string(),
            },
        );
    }

    /// Revokes a teammate's current generation before its replacement policy
    /// is written. Keeping the session record until reattach lets a live
    /// caller restart it, while the inactive epoch blocks starts that race
    /// inside the wire's invalidate-to-append window. The person's standing
    /// consent to collaborate is not authority this ends: only the person
    /// takes it away (see [`super::consent`]).
    pub fn invalidate(&self, persona_id: &str) -> Result<(), String> {
        // An archived teammate is closed already and is closed again here
        // when it is removed; only a teammate the room does not keep is refused.
        if let Err(unknown) = self.persona(persona_id)
            && self.archived_persona(persona_id).is_none()
        {
            return Err(unknown);
        }
        {
            let _lifecycle = lock(&self.lifecycle);
            self.capability_epoch(persona_id).invalidate();
            let session = lock(&self.sessions).get(persona_id).cloned();
            if let Some(session) = &session {
                self.revoke_session(session);
            }
        }
        self.drop_sides(persona_id);
        self.let_go_of_jobs(Some(persona_id));
        self.revoke_exchanges(persona_id);
        self.settle_collaboration(persona_id);
        self.settle_permissions(persona_id);
        self.computers.mark_idle(persona_id, now_ms());
        Ok(())
    }

    /// The caller holds the lifecycle lock and has closed the epoch. Keep
    /// the record for reattachment, but never present revoked execution as
    /// ready if persisting its replacement policy fails.
    fn revoke_session(&self, session: &Arc<Session>) {
        lock(&session.turns).waiting.clear();
        session.driver.invalidate();
        let info = {
            let mut info = lock(&session.info);
            info.state = SessionState::Stopped;
            info.awaiting_subagents = false;
            // `invalidate` killed them.
            info.processes.clear();
            info.clone()
        };
        let _ = self.info_changes.send(info);
    }

    /// Revokes every live and cached session when room-wide infrastructure
    /// changes. All authorities remain quarantined until `reattach_all`
    /// activates the generations against the new settings.
    pub fn invalidate_all(&self) -> Result<(), String> {
        let roster_ids: Vec<String> = room::roster(&self.log)
            .into_iter()
            .map(|persona| persona.id)
            .collect();
        let sessions = {
            let _lifecycle = lock(&self.lifecycle);
            for persona_id in &roster_ids {
                self.capability_epoch(persona_id).invalidate();
            }
            let sessions: Vec<Arc<Session>> = lock(&self.sessions).values().cloned().collect();
            for session in &sessions {
                self.revoke_session(session);
            }
            sessions
        };
        for persona_id in &roster_ids {
            self.revoke_exchanges(persona_id);
        }
        self.drop_all_sides();
        self.let_go_of_jobs(None);
        self.settle_all_collaboration();
        for session in sessions {
            self.settle_permissions(&session.persona_id);
            self.computers.mark_idle(&session.persona_id, now_ms());
        }
        Ok(())
    }

    /// A deleted teammate: its own session stopped, with the collaboration
    /// grants it held or was given, its start gate let go, its desk shell's
    /// grants taken back, and its desk browser closed with its web storage
    /// wiped, because nothing should wait behind — or be kept for — an id
    /// that names nobody any more.
    pub fn forget(&self, persona_id: &str) {
        let _ = self.stop(persona_id);
        // What linked desks sent it ends here, and they are told.
        self.close_linked_items_of(persona_id);
        self.browser_forget(persona_id);
        self.forget_desk_shell(persona_id);
        super::consent::forget(&self.log, persona_id);
        lock(&self.capabilities).remove(persona_id);
        lock(&self.starts).remove(persona_id);
        let computers = self.computers.clone();
        let id = persona_id.to_string();
        tokio::spawn(async move {
            let _ = computers.remove(&id, None).await;
        });
    }

    /// Ends the session. The teammate keeps its tape; what stops is the agent.
    ///
    /// The person stopping a teammate ends its side threads with it: they are
    /// its agent, and nothing is left to answer in them. Its jobs' agents are
    /// let go of too; the jobs go on firing.
    pub fn stop(&self, persona_id: &str) -> Result<(), String> {
        self.stop_session(persona_id);
        self.drop_sides(persona_id);
        self.let_go_of_jobs(Some(persona_id));
        Ok(())
    }

    /// The person's stop of the main session alone. It ends what the
    /// teammate's requests hold of it as well, which a chapter's swap leaves
    /// standing.
    fn stop_session(&self, persona_id: &str) {
        // A restart a change owed it is called off with it, where the
        // session is taken out (see `swap_out_unless_claimed`).
        self.swap_out_unless_claimed(persona_id, false, true, None)
            .expect("a swap that waits for no one is made");
        self.capability_epoch(persona_id).stop();
        self.revoke_exchanges(persona_id);
    }

    /// Replaces the main session, for a chapter swap: its handles end, and
    /// the requests the teammate sent or was given, which hold its lasting
    /// authority, go on. A side thread has a conversation of its own and
    /// goes on through one.
    ///
    /// The replacement authority is captured in the same critical section as
    /// stopping the old session, so a later stop also cancels a replacement
    /// that has not reached its first await yet.
    pub(super) fn stop_with_capability(&self, persona_id: &str) -> CapabilityLease {
        self.swap_out_unless_claimed(persona_id, false, false, None)
            .expect("a swap that waits for no one is made")
            .0
    }

    /// [`Self::stop_with_capability`], and the session taken out, if one was
    /// running. With `unless_claimed`, refused (`None`, nothing touched)
    /// while a message has claimed the session's turn. The claim is looked at
    /// where the session is taken out of the map, with its turns locked, so
    /// none can be claimed between the look and the swap. With `only`,
    /// refused the same way unless that session is the one running: a swap
    /// owed to one session is never made on another, or on none.
    ///
    /// With `stopped`, the person's stop: a restart a change owed the
    /// teammate ([`Self::reattach_open`]) is called off in the same critical
    /// section that takes the session out. That reattach reads the session
    /// and sets its mark under this lock too, so it either ran before, and
    /// its mark is cleared here with its lease ended, or runs after, and
    /// finds no session and no mark. Cleared anywhere else, a stop landing
    /// between its two steps would leave a mark behind, and the next
    /// unrelated change would start a teammate the person stopped.
    pub(super) fn swap_out_unless_claimed(
        &self,
        persona_id: &str,
        unless_claimed: bool,
        stopped: bool,
        only: Option<&Arc<Session>>,
    ) -> Option<(CapabilityLease, Option<Arc<Session>>)> {
        let (session, capability) = {
            let _lifecycle = lock(&self.lifecycle);
            let mut sessions = lock(&self.sessions);
            if only.is_some_and(|only| {
                !sessions
                    .get(persona_id)
                    .is_some_and(|running| Arc::ptr_eq(running, only))
            }) {
                return None;
            }
            if unless_claimed
                && sessions
                    .get(persona_id)
                    .is_some_and(|session| lock(&session.turns).running)
            {
                return None;
            }
            // A quarantined epoch stays closed, so a concurrent policy update
            // is not reopened by the swap.
            let epoch = self.capability_epoch(persona_id);
            epoch.replace_session();
            if stopped {
                lock(&self.restarts_owed).remove(persona_id);
            }
            (sessions.remove(persona_id), epoch.lease())
        };
        let Some(session) = session else {
            self.settle_collaboration(persona_id);
            self.settle_permissions(persona_id);
            self.computers.mark_idle(persona_id, now_ms());
            // A stop that finds a start under way ends it.
            let _lifecycle = lock(&self.lifecycle);
            let starting = lock(&self.resting)
                .get(persona_id)
                .is_some_and(|info| info.state == SessionState::Starting);
            if starting && !lock(&self.sessions).contains_key(persona_id) {
                self.rest_as(persona_id, SessionState::Stopped, None, false);
            }
            return Some((capability, None));
        };
        lock(&session.turns).waiting.clear();
        session.driver.invalidate();
        self.settle_collaboration(persona_id);
        self.settle_permissions(persona_id);
        self.computers.mark_idle(persona_id, now_ms());
        let _lifecycle = lock(&self.lifecycle);
        if !lock(&self.sessions).contains_key(persona_id) {
            self.rest_as(persona_id, SessionState::Stopped, None, false);
        }
        Some((capability, Some(session)))
    }

    /// Rebuilds a live session from the teammate's current record, so a change
    /// to what it can use takes effect without waiting for the next start.
    ///
    /// Behind the start gate: two reattaches, or a reattach racing a chapter
    /// swap, would otherwise stop the session the other had just brought up.
    /// An old turn cannot delay the change: its handles are revoked before
    /// replacement, and its remaining updates cannot change the new session.
    pub async fn reattach(self: &Arc<Self>, persona_id: &str) -> Result<(), String> {
        let _working = self.working()?;
        let gate = self.start_gate(persona_id);
        let _held = gate.lock().await;
        send_trace::holding(persona_id, "reattach");
        self.reattach_held(persona_id).await
    }

    /// [`Self::reattach`] for a caller already holding the start gate.
    pub(super) async fn reattach_held(self: &Arc<Self>, persona_id: &str) -> Result<(), String> {
        let capability = self.reattach_open(persona_id).await?;
        self.reattach_finish(persona_id, capability)
            .await
            .map_err(|not_back| not_back.error)
    }

    /// [`Self::reattach`] on a task of its own, for the wire, which tells the
    /// person their change is saved without waiting for the teammate to come
    /// back: a computer turned on is made, started and checked inside the
    /// restart, and a harness can take a minute to answer, far past what a
    /// phone waits for. The caller has already revoked and written the change
    /// (`wire/commands/persona.rs`), which is what the answer stands on.
    ///
    /// Answers once the restart is placed behind the teammate's start gate.
    /// Found free, the gate is taken and the epoch the change closed is
    /// opened again before this answers, so a start asked for after the
    /// answer is not refused as revoked; found held, the restart waits in the
    /// gate's queue. The gate is fair either way, so whatever takes it after
    /// the answer (a message, a start, the next change's restart) comes after
    /// this restart and finds the session it brought up. The work lease is
    /// taken here, so a room preparing to restart refuses the change's
    /// restart now, in the answer, and the task holds the room's restart off
    /// until it is done.
    ///
    /// A restart that does not bring the teammate back is told on the
    /// teammate itself ([`Self::say_restart_failed`]), never only here.
    pub async fn reattach_soon(self: &Arc<Self>, persona_id: &str) -> Result<(), String> {
        let working = self.working()?;
        let gate = self.start_gate(persona_id);
        let (placed, answer) = oneshot::channel::<()>();
        let room = self.clone();
        let persona_id = persona_id.to_string();
        tokio::spawn(async move {
            let _working = working;
            let mut queued = std::pin::pin!(gate.lock_owned());
            // One poll takes the gate or a place in its queue. This must
            // stay the task's first await: tokio's acquire checks the
            // task's cooperative budget before it queues, and with the
            // budget spent it answers Pending with no place in line.
            let at_once =
                std::future::poll_fn(|cx| std::task::Poll::Ready(queued.as_mut().poll(cx))).await;
            let (_held, opened) = match at_once {
                std::task::Poll::Ready(held) => {
                    send_trace::holding(&persona_id, "restart after a change");
                    let opened = room.reattach_open(&persona_id).await;
                    let _ = placed.send(());
                    (held, opened)
                }
                std::task::Poll::Pending => {
                    let _ = placed.send(());
                    let held = queued.await;
                    send_trace::holding(&persona_id, "restart after a change");
                    (held, room.reattach_open(&persona_id).await)
                }
            };
            let settled = match opened {
                Ok(capability) => room.reattach_finish(&persona_id, capability).await,
                Err(error) => Err(NotBack {
                    error,
                    superseded: false,
                }),
            };
            if let Err(not_back) = settled {
                room.say_restart_failed(&persona_id, &not_back);
            }
        });
        // The task's end, before it placed itself, is the runtime shutting
        // down, and there is nobody left to answer.
        let _ = answer.await;
        Ok(())
    }

    /// [`Self::reattach`] for a restart nobody asked for by name, made only
    /// if `still` says it is wanted once the start gate is held: the change
    /// that called for it may have restarted the teammate itself while this
    /// waited, and a second restart would cut off what it has begun since.
    /// A restart that fails is told where [`Self::reattach_soon`]'s is.
    pub(crate) async fn reattach_if(
        self: &Arc<Self>,
        persona_id: &str,
        still: impl FnOnce() -> bool + Send,
    ) -> Result<(), String> {
        let _working = self.working()?;
        let gate = self.start_gate(persona_id);
        let _held = gate.lock().await;
        if !still() {
            return Ok(());
        }
        send_trace::holding(persona_id, "restart after a change elsewhere");
        let settled = match self.reattach_open(persona_id).await {
            Ok(capability) => self.reattach_finish(persona_id, capability).await,
            Err(error) => Err(NotBack {
                error,
                superseded: false,
            }),
        };
        if let Err(not_back) = settled {
            self.say_restart_failed(persona_id, &not_back);
        }
        Ok(())
    }

    /// The first half of a reattach, behind the start gate: the old session
    /// out and the teammate's authority opened again on the record as it is
    /// now. Answers the authority to start the teammate again on, when it was
    /// running or a reattach before this one was bringing it up.
    async fn reattach_open(
        self: &Arc<Self>,
        persona_id: &str,
    ) -> Result<Option<CapabilityLease>, String> {
        // Already behind the start gate, so taking the policy lock here
        // keeps the one order `start_gate -> policy_update_lock`. It also
        // makes this wait for any policy update in flight to finish its
        // own invalidate and durable append before the epoch is activated
        // and the log is read to start: a change half-written cannot be
        // started on. A second policy update arriving while this waits
        // invalidates under the lock and quarantines the epoch again, for
        // the reattach that update will run.
        let policy_gate = self.policy_update_lock();
        let _policy_held = policy_gate.lock().await;
        // The wire invalidates before appending. Repeating it also gives
        // direct callers the same stale-driver boundary.
        self.invalidate(persona_id)?;
        let _lifecycle = lock(&self.lifecycle);
        let was_running = lock(&self.sessions).remove(persona_id).is_some();
        if was_running {
            self.rest_as(persona_id, SessionState::Stopped, None, false);
        }
        // A reattach before this one whose start this change revoked: the
        // teammate was coming back up, and still should.
        let owed = lock(&self.restarts_owed).remove(persona_id);
        let restart = was_running || owed;
        if restart {
            lock(&self.restarts_owed).insert(persona_id.to_string());
        }
        let epoch = self.capability_epoch(persona_id);
        epoch.activate();
        self.schedule_changed.notify_one();
        Ok(restart.then(|| epoch.lease()))
    }

    /// The second half, still behind the start gate: the browser and the
    /// shared cookies follow the computer, and the teammate is started again
    /// when it was up.
    async fn reattach_finish(
        self: &Arc<Self>,
        persona_id: &str,
        capability: Option<CapabilityLease>,
    ) -> Result<(), NotBack> {
        // A computer turned on takes its browser's place: the desk browser
        // closes, keeping its storage for when the computer is turned off.
        if self
            .persona(persona_id)
            .is_ok_and(|persona| persona.computer.is_some_and(|computer| computer.enabled))
        {
            self.browser_retire(persona_id).await;
        }
        // The person's shared cookies follow it into the browser it has now.
        self.cookie_lends_follow(persona_id).await;
        let Some(capability) = capability else {
            return Ok(());
        };
        match self.start_again(persona_id, capability.clone()).await {
            Ok(()) => {
                lock(&self.restarts_owed).remove(persona_id);
                Ok(())
            }
            // Ended by someone else: the person's stop, which took the mark
            // away, or a later change, whose reattach finds it and starts
            // the teammate again. Either way the mark is theirs to settle.
            Err(error) if !capability.is_current() => Err(NotBack {
                error,
                superseded: true,
            }),
            Err(error) => {
                lock(&self.restarts_owed).remove(persona_id);
                Err(NotBack {
                    error,
                    superseded: false,
                })
            }
        }
    }

    /// A restart nobody waits on did not bring the teammate back, and the
    /// person is told where a failed start is told: the teammate's session
    /// says it stopped, and why. A start that failed has said so already
    /// (`start_now`); anything before the start is said here. A restart a
    /// stop or a later change ended is not a failure: the person stopped it,
    /// or the next restart is under way.
    ///
    /// This is the one place a detached restart's failure lands, so a notice
    /// on the teammate's conversation (the refused-start notice) is written
    /// from here when that lands.
    fn say_restart_failed(&self, persona_id: &str, not_back: &NotBack) {
        if not_back.superseded || self.persona(persona_id).is_err() {
            return;
        }
        eprintln!(
            "{persona_id} did not come back after its change: {}",
            not_back.error
        );
        {
            let _lifecycle = lock(&self.lifecycle);
            let told = lock(&self.resting)
                .get(persona_id)
                .is_some_and(|info| info.error.is_some());
            if !told && !lock(&self.sessions).contains_key(persona_id) {
                self.rest_as(
                    persona_id,
                    SessionState::Stopped,
                    Some(not_back.error.clone()),
                    false,
                );
            }
        }
        // The person was told the change is saved and is not watching a
        // band, least of all on a phone: said on the conversation too, when
        // this is what the teammate rests with.
        self.say_refused_start(persona_id, not_back.error.clone());
    }

    /// Rebuilds a running main session from the teammate's current record
    /// the way a chapter's swap does: the old session's handles end, and the
    /// teammate's threads, its requests and its authority stand. For what
    /// changes the session and not what the teammate may do: its computer
    /// joining or made again, or a sign-in to a server its policy grants.
    /// What narrows reach goes through [`Self::reattach`].
    pub(super) async fn rebuild(self: &Arc<Self>, persona_id: &str) -> Result<(), String> {
        let _working = self.working()?;
        let gate = self.start_gate(persona_id);
        let _held = gate.lock().await;
        send_trace::holding(persona_id, "rebuild");
        self.rebuild_held(persona_id).await
    }

    /// [`Self::rebuild`] for a caller already holding the start gate.
    ///
    /// A turn a message has claimed is never cut for it: the claim is looked
    /// at where the session is swapped out, so a caller that checked "idle"
    /// a moment ago and a message admitted in the gap cannot both win. A
    /// rebuild that finds one does nothing and says `Ok`; a caller that must
    /// know whether it happened uses [`Self::rebuild_unless_claimed`].
    pub(super) async fn rebuild_held(self: &Arc<Self>, persona_id: &str) -> Result<(), String> {
        self.rebuild_unless_claimed(persona_id).await.map(|_| ())
    }

    /// [`Self::rebuild_held`], saying what became of the session.
    pub(super) async fn rebuild_unless_claimed(
        self: &Arc<Self>,
        persona_id: &str,
    ) -> Result<Rebuilt, String> {
        let Some((capability, taken)) = self.swap_out_unless_claimed(persona_id, true, false, None)
        else {
            return Ok(Rebuilt::Claimed);
        };
        let Some(taken) = taken else {
            return Ok(Rebuilt::Absent);
        };
        // A rebuild that comes first makes the chapter swap the session was owed.
        let next = lock(&taken.next_chapter).take().unwrap_or_default();
        self.start_in_next_chapter(persona_id, capability, next)
            .await?;
        Ok(Rebuilt::Done)
    }

    /// Starts the main session again on `capability`. A start that fails (a
    /// key gone, a harness missing) leaves the teammate stopped, and the band
    /// has to say why, because nobody pressed Start to be handed the error.
    pub(super) async fn start_again(
        self: &Arc<Self>,
        persona_id: &str,
        capability: CapabilityLease,
    ) -> Result<(), String> {
        // `start_now` leaves the teammate stopped with the reason on a failure.
        self.start_now(persona_id, capability, false)
            .await
            .map(|_| ())
    }

    /// A sign-in to an MCP server has completed. It adds reach the policies
    /// already grant and narrows none, so each running main session is
    /// rebuilt to connect with it once its turn is over, and nothing a
    /// teammate holds or was given ends; a sign-out, a server removed or a
    /// policy change ends all of it, through [`Self::invalidate_all`].
    pub(crate) async fn signed_in_to_mcp(self: &Arc<Self>) {
        let running: Vec<Arc<Session>> = {
            let gate = self.policy_update_lock();
            let _held = gate.lock().await;
            lock(&self.sessions).values().cloned().collect()
        };
        // Never under the policy lock: a rebuild takes the start gate, and a
        // message holds that gate while closing a chapter takes the lock.
        for session in running {
            session
                .rebuild_for_sign_in
                .store(true, std::sync::atomic::Ordering::SeqCst);
            self.rebuild_for_sign_in_when_idle(&session);
        }
    }

    /// Rebuilds a main session a sign-in completed under, between turns: a
    /// turn in flight is never cut for it, and its end calls this again (see
    /// [`Room::run_queue`]). Behind the start gate a message has claimed its
    /// turn already, or waits and lands on the session this brings up. A
    /// session stopped, revoked or replaced meanwhile is left alone: what
    /// starts its teammate again connects with the sign-in.
    pub(super) fn rebuild_for_sign_in_when_idle(self: &Arc<Self>, session: &Arc<Session>) {
        use std::sync::atomic::Ordering::SeqCst;
        if !session.rebuild_for_sign_in.load(SeqCst) || lock(&session.turns).running {
            return;
        }
        let room = self.clone();
        let session = session.clone();
        tokio::spawn(async move { room.rebuild_for_sign_in_now(&session).await });
    }

    /// Makes the chapter swap a session was owed while its turn ran, now that
    /// it is between turns (see [`Room::swap_chapter`]). Behind the start gate
    /// like every swap; a session stopped, revoked or replaced meanwhile is
    /// left alone, and one claimed again keeps the mark for its next rest.
    pub(super) fn next_chapter_when_idle(self: &Arc<Self>, session: &Arc<Session>) {
        if lock(&session.turns).running || lock(&session.next_chapter).is_none() {
            return;
        }
        let Ok(working) = self.working() else {
            return;
        };
        let room = self.clone();
        let session = session.clone();
        tokio::spawn(async move {
            let _working = working;
            let persona_id = session.persona_id.as_str();
            let gate = room.start_gate(persona_id);
            let _held = gate.lock().await;
            send_trace::holding(persona_id, "chapter swap after a turn");
            if lock(&session.next_chapter).is_none()
                || !session.capability.is_current()
                || !room.current_session(&session)
            {
                return;
            }
            #[cfg(test)]
            let hold = lock(&room.owed_swap_hold).clone();
            #[cfg(test)]
            if let Some((reached, release)) = hold {
                reached.add_permits(1);
                release.acquire().await.expect("the hold closed").forget();
            }
            // This session's own swap: one stopped, replaced or claimed since the look is left alone.
            let Some((capability, Some(taken))) =
                room.swap_out_unless_claimed(persona_id, true, false, Some(&session))
            else {
                return;
            };
            let next = lock(&taken.next_chapter).take().unwrap_or_default();
            // Lines are waiting on this start, so a refusal is said where they were said.
            if let Err(error) = room
                .start_in_next_chapter(persona_id, capability, next)
                .await
            {
                room.say_refused_start(persona_id, error);
            }
        });
    }

    /// The mark is spent only once the rebuild is done, or the session is one
    /// a rebuild is no use to (stopped, revoked, replaced, or failed to come
    /// back, in which case the start that follows connects with the sign-in).
    /// A refusal that may pass (the room preparing to restart) or a turn
    /// claimed meanwhile keeps it, for the next turn's end to find.
    pub(super) async fn rebuild_for_sign_in_now(self: &Arc<Self>, session: &Arc<Session>) {
        use std::sync::atomic::Ordering::SeqCst;
        let room = self;
        let gate = room.start_gate(&session.persona_id);
        let _held = gate.lock().await;
        send_trace::holding(&session.persona_id, "rebuild for a sign-in");
        if !session.rebuild_for_sign_in.load(SeqCst) || lock(&session.turns).running {
            return;
        }
        if !session.capability.is_current() || !room.current_session(session) {
            session.rebuild_for_sign_in.store(false, SeqCst);
            return;
        }
        let Ok(_working) = room.working() else {
            return;
        };
        // A rebuild that fails says why on the teammate's band itself.
        match room.rebuild_unless_claimed(&session.persona_id).await {
            Ok(Rebuilt::Claimed) => {}
            Ok(Rebuilt::Done | Rebuilt::Absent) | Err(_) => {
                session.rebuild_for_sign_in.store(false, SeqCst);
            }
        }
    }

    /// Every live session, because a policy of "all" includes every server
    /// and a narrower one is cheap to restart anyway.
    pub async fn reattach_all(self: &Arc<Self>) -> Result<(), String> {
        let mut ids: HashSet<String> = room::roster(&self.log)
            .into_iter()
            .map(|persona| persona.id)
            .collect();
        ids.extend(lock(&self.sessions).keys().cloned());
        let mut first_error = None;
        for id in ids {
            if let Err(error) = self.reattach(&id).await {
                first_error.get_or_insert(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

/// A reattach that did not bring its teammate back up.
struct NotBack {
    error: String,
    /// Its start was ended by someone else: the person's stop, or a later
    /// change whose own restart follows. Nothing for the person to be told.
    superseded: bool,
}

/// What a rebuild did.
pub(super) enum Rebuilt {
    /// The session was replaced.
    Done,
    /// There was no session to replace.
    Absent,
    /// A message had claimed the session's turn, so it was left as it was.
    Claimed,
}

/// Held by a start for as long as it is under way.
struct Ending {
    room: Arc<Room>,
    persona_id: String,
}

impl Drop for Ending {
    fn drop(&mut self) {
        self.room.end_starting(&self.persona_id, None);
    }
}
