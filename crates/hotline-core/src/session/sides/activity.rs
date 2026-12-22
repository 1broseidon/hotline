//! Background commands belong to the thread that launched them.
use super::*;
use crate::session::jobs::Processes;

impl Sides {
    pub(in crate::session) fn processes(&self, persona: &str) -> Vec<Arc<Processes>> {
        lock(&self.inner)
            .live
            .values()
            .filter(|side| side.persona_id == persona && side.capability.is_current())
            .filter_map(|side| side.driver().and_then(|driver| driver.processes()))
            .collect()
    }
}

impl Room {
    pub(super) fn watch_side_activity(
        self: &Arc<Self>,
        side: &Arc<LiveSide>,
        agent: &mut super::super::agent::ThreadAgent,
    ) {
        if let Some(mut wakes) = agent.driver.subscribe_wakes() {
            let room = Arc::downgrade(self);
            let side = Arc::downgrade(side);
            tokio::spawn(async move {
                while let Some(ended) = wakes.recv().await {
                    let (Some(room), Some(side)) = (room.upgrade(), side.upgrade()) else {
                        break;
                    };
                    if side.closed.is_set() || !side.capability.is_current() {
                        break;
                    }
                    side.say(
                        &room,
                        &TranscriptEvent::Notice {
                            id: new_id(),
                            ts: now_ms(),
                            level: NoticeLevel::Info,
                            text: ended.text.clone(),
                        },
                    );
                    room.queue_in_side(
                        &side,
                        Line {
                            call_inbox: false,
                            return_for: Some(ended.work_for),
                            said: None,
                            voice: room.attached_voice(&side.thread),
                            text: ended.text,
                            attachments: Vec::new(),
                            request: None,
                            from: None,
                            delivery: None,
                            wake: false,
                            steer: false,
                        },
                    );
                }
            });
        }
        // The subagents its harness starts are the teammate's runs, listed
        // with the main conversation's, so the main composer counts them.
        // They run inside the agent, so the thread keeps it while any run
        // ([`LiveSide::work_out`]).
        if let Some(reports) = agent.driver.subscribe_subagents() {
            let weak = Arc::downgrade(side);
            self.watch_subagents_then(
                side.persona_id.clone(),
                side.thread.clone(),
                reports,
                move |running| {
                    if let Some(side) = weak.upgrade() {
                        side.helpers_running(running);
                    }
                },
            );
        }
        if let Some(rows) = agent.driver.subscribe_asides() {
            let weak = Arc::downgrade(side);
            self.watch_thread_cards(
                side.persona_id.clone(),
                side.thread.clone(),
                rows,
                move || {
                    weak.upgrade()
                        .is_some_and(|side| !side.closed.is_set() && side.capability.is_current())
                },
            );
        }
        if let Some(processes) = agent.driver.processes() {
            let mut changes = processes.changes();
            let room = Arc::downgrade(self);
            let side = Arc::downgrade(side);
            tokio::spawn(async move {
                while changes.changed().await.is_ok() {
                    let (Some(room), Some(side)) = (room.upgrade(), side.upgrade()) else {
                        break;
                    };
                    if side.closed.is_set() || !side.capability.is_current() {
                        break;
                    }
                    let _ = room.info_changes.send(room.info(&side.persona_id));
                }
            });
        }
    }
}
