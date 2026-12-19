//! Stopping for a restart without losing what was asked.
//!
//! A line waiting behind a teammate's turn lives only in memory (`Turns`):
//! the tape has the words, but nothing would hand them to the agent again.
//! So a desk that is told to stop does it in this order:
//!
//! 1. It closes admission. New prompts, schedule firings and phone sends are
//!    refused with a sentence that says the desk is restarting; the phone's
//!    outbox and the scheduler both try again later.
//! 2. It takes every person's line still waiting behind a turn, in the main
//!    conversation or a work thread, out of the queue and writes it to
//!    `pending.json`, before anything else can go wrong, so a desk killed
//!    during the drain still has them. A line a work thread's agent had taken
//!    into the turn and not used is kept the same way when the turn is cut.
//! 3. It lets the turns already running finish, for up to the drain.
//! 4. It stops whatever is still running and says so on that teammate's
//!    tape. The turn is not retried: what it had already done may have had
//!    effects, and doing it twice is worse than asking.
//! 5. It syncs every stream and holds the room shut until the process ends.
//!
//! On the next start the room hands each pending line to its teammate once,
//! in the order they were said, and removes the file. A line the agent has
//! meanwhile read is skipped, exactly as the queue would have skipped it.
//!
//! Only the person's lines are kept. A delivery from another teammate is
//! already durable on the tape and reconciled at start, and one to a job is
//! on its thread and handed over again at start; a nudge is Hotline's
//! own words for a moment that has passed. None of this is exactly-once: a
//! process killed outright keeps what was written and nothing more.

use super::sides::LiveSide;
use super::turns::Line;
use super::*;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;

pub(crate) const PENDING_FILE: &str = "pending.json";

/// One of the person's lines that was waiting when the desk stopped.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct PendingLine {
    persona_id: String,
    /// The user event on the tape this line was written as.
    said: String,
    text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<Attachment>,
    #[serde(default)]
    steer: bool,
    /// The work thread it was said in, by its id; none for the main
    /// conversation, which is all a file from before threads kept lines holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thread: Option<String>,
}

/// What a stop did, for the log line the service writes.
pub struct Stopped {
    /// Lines kept for the next start.
    pub kept: usize,
    /// Teammates whose turn was cut off.
    pub interrupted: Vec<String>,
    /// Held until the process ends, so nothing starts after the final sync.
    _shut: Option<tokio::sync::OwnedRwLockWriteGuard<()>>,
}

impl Room {
    pub(crate) fn closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// Stops the room for a restart: see the module comment.
    pub async fn stop_for_restart(&self, drain: Duration) -> Stopped {
        self.closing.store(true, Ordering::SeqCst);

        let sessions: Vec<Arc<Session>> = lock(&self.sessions).values().cloned().collect();
        let mut kept = Vec::new();
        for session in &sessions {
            let waiting: Vec<Wired> = {
                let mut turns = lock(&session.turns);
                let mut waiting: Vec<Wired> = turns.waiting.drain(..).collect();
                waiting.extend(session.take_next_chapter_lines());
                waiting
            };
            kept.extend(self.pending_of(&session.persona_id, waiting));
        }
        for side in self.sides.all() {
            kept.extend(thread_pending(&side, side.take_waiting()));
        }
        let count = kept.len();
        if let Err(error) = self.keep_pending(kept) {
            eprintln!("[stop] the lines waiting behind turns could not be kept: {error}");
        }

        let mut shut = self.shut_within(drain).await;
        let mut interrupted = Vec::new();
        if shut.is_none() {
            self.interrupt_sides();
            self.interrupt_jobs();
            for session in &sessions {
                if !lock(&session.turns).running {
                    continue;
                }
                self.cut_turn(session, exchanges::Cut::Stop);
                self.write(
                    &session.persona_id,
                    &TranscriptEvent::Notice {
                        id: new_id(),
                        ts: now_ms(),
                        level: NoticeLevel::Warn,
                        text: "Hotline restarted while this turn was running, so it was stopped. It was not run again: send it again if it still matters.".to_string(),
                    },
                );
                interrupted.push(session.persona_id.clone());
            }
            shut = self.shut_within(Duration::from_secs(10)).await;
        }
        if shut.is_none() {
            eprintln!(
                "[stop] work was still holding the room after it was stopped; syncing anyway"
            );
        }
        let controller = lock(&self.space_controller).upgrade();
        if let Some(remote) = controller
            && let Err(error) = remote.stop_unwanted().await
        {
            eprintln!("[stop] an isolated computer still needs attention: {error}");
        }
        self.sync_all();
        Stopped {
            kept: count,
            interrupted,
            _shut: shut,
        }
    }

    /// The person's lines among `waiting`, as they are kept for the next start.
    fn pending_of(&self, persona_id: &str, waiting: Vec<Wired>) -> Vec<PendingLine> {
        let tape = self.tape(persona_id);
        let mut kept = Vec::new();
        for wire in waiting {
            let Some(said) = wire.said.clone() else {
                continue;
            };
            let persons = tape
                .iter()
                .rev()
                .find(|event| event["id"] == said.as_str())
                .is_some_and(|event| event["kind"] == "user");
            if persons {
                kept.push(PendingLine {
                    persona_id: persona_id.to_string(),
                    said,
                    text: wire.text,
                    attachments: wire.attachments,
                    steer: wire.steer,
                    thread: None,
                });
            }
        }
        kept
    }

    /// Lines that reached a queue after the stop took the waiting ones (a
    /// message past the door before it closed, or the lines a cut turn hands
    /// back) go the same way the others went: to `pending.json`, never into
    /// a queue the stop has already emptied. `closing` is set before the
    /// stop looks at any queue and the callers look at it with the queue
    /// locked, so a line is in one place or the other, never neither.
    pub(super) fn keep_late(&self, persona_id: &str, lines: Vec<Wired>) {
        let kept = self.pending_of(persona_id, lines);
        if let Err(error) = self.keep_pending(kept) {
            eprintln!("[stop] a line said as the desk stopped could not be kept: {error}");
        }
    }

    /// [`Room::keep_late`] for a work thread: its lines that reach it after the
    /// stop took the waiting ones, or that its cut turn hands back.
    pub(super) fn keep_late_in_thread(&self, side: &LiveSide, lines: Vec<Line>) {
        if let Err(error) = self.keep_pending(thread_pending(side, lines)) {
            eprintln!(
                "[stop] a line said in a thread as the desk stopped could not be kept: {error}"
            );
        }
    }

    /// The room's write lease, once every turn has let go of it.
    async fn shut_within(&self, wait: Duration) -> Option<tokio::sync::OwnedRwLockWriteGuard<()>> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if let Ok(held) = self.activity.clone().try_write_owned() {
                return Some(held);
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn sync_all(&self) {
        let _ = self.log.sync(&StreamId::Room);
        for persona in room::roster(&self.log) {
            let _ = self.log.sync(&StreamId::Tape(persona.id));
        }
    }

    fn pending_path(&self) -> std::path::PathBuf {
        self.log.root().join(PENDING_FILE)
    }

    fn read_pending(&self) -> Vec<PendingLine> {
        match std::fs::read(self.pending_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                eprintln!("[restart] {PENDING_FILE} could not be read, so it is ignored: {error}");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        }
    }

    /// Adds to what is already kept, so lines a previous start could not hand
    /// on are not overwritten by this stop's.
    fn keep_pending(&self, lines: Vec<PendingLine>) -> std::io::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let _writing = lock(&self.pending_file);
        let mut all = self.read_pending();
        for line in lines {
            if !all.iter().any(|kept| kept.said == line.said) {
                all.push(line);
            }
        }
        self.write_pending(&all)
    }

    fn write_pending(&self, lines: &[PendingLine]) -> std::io::Result<()> {
        let path = self.pending_path();
        if lines.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let staged = path.with_extension(format!("json.{}", std::process::id()));
        let mut file = std::fs::File::create(&staged)?;
        std::io::Write::write_all(&mut file, &serde_json::to_vec(lines)?)?;
        file.sync_all()?;
        std::fs::rename(&staged, &path)
    }

    /// Hands each kept line to its teammate once, in order.
    pub(super) async fn resume_pending(self: &Arc<Self>) {
        let lines = self.read_pending();
        if lines.is_empty() {
            return;
        }
        let mut left = Vec::new();
        for line in lines {
            match self.resume_line(&line).await {
                Ok(()) => {}
                // A teammate that cannot start now keeps its line for the
                // next start rather than losing it; one that is gone, or a
                // line already read, is settled.
                Err(Some(error)) => {
                    eprintln!(
                        "[restart] a line for {} is kept for later: {error}",
                        line.persona_id
                    );
                    left.push(line);
                }
                Err(None) => {}
            }
        }
        if let Err(error) = self.write_pending(&left) {
            eprintln!("[restart] {PENDING_FILE} could not be updated: {error}");
        }
    }

    /// `Err(None)` is a line that no longer needs handing on.
    async fn resume_line(self: &Arc<Self>, line: &PendingLine) -> Result<(), Option<String>> {
        if let Some(thread) = &line.thread {
            return self.resume_thread_line(thread, line).await;
        }
        if !room::roster(&self.log)
            .iter()
            .any(|persona| persona.id == line.persona_id)
        {
            return Err(None);
        }
        let read = self
            .tape(&line.persona_id)
            .iter()
            .rev()
            .find(|event| event["id"] == line.said.as_str())
            .is_none_or(|event| event["receipt"] == "read");
        if read {
            return Err(None);
        }
        let _working = self.working().map_err(Some)?;
        self.start(&line.persona_id).await.map_err(Some)?;
        let (session, _held) = self.in_this_chapter(&line.persona_id).await.map_err(Some)?;
        self.dispatch_in_chapter(
            session,
            Wired {
                text: line.text.clone(),
                attachments: line.attachments.clone(),
                steer: line.steer,
                said: Some(line.said.clone()),
                from: None,
                // A line kept across a stop is known by the id it was written
                // under: the one place the id of a spoken line is still read.
                voice: crate::voice::Origin::from_event_id(&line.said),
                spoken: line.said.starts_with("voice:"),
                unprompted: None,
                retry: false,
                wake: false,
                back: false,
                work_for: crate::session::ownership::WorkFor::Person,
                starter: super::returns::Starter::Person,
                quiet: false,
                pick_up: false,
                woke: Vec::new(),
                request: None,
                person: None,
            },
        );
        Ok(())
    }
}

impl Room {
    /// A kept line said in a work thread goes back to that thread, which the
    /// restart parked, as the line it was: not written again, and not handed
    /// over once its turn has begun.
    async fn resume_thread_line(
        self: &Arc<Self>,
        thread: &str,
        line: &PendingLine,
    ) -> Result<(), Option<String>> {
        let Some(stream) = StreamId::of_thread(&self.work_thread(thread)) else {
            return Err(None);
        };
        let event = self
            .log
            .load(&stream)
            .into_iter()
            .rev()
            .find(|event| event["id"] == line.said.as_str())
            .filter(|event| event["receipt"] != "read")
            .ok_or(None)?;
        let person = super::marks::person(
            event["text"].as_str().unwrap_or_default(),
            !line.attachments.is_empty(),
        );
        let _working = self.working().map_err(Some)?;
        self.resume_in_work(
            thread,
            Line {
                call_inbox: false,
                return_for: None,
                voice: None,
                text: line.text.clone(),
                attachments: line.attachments.clone(),
                request: None,
                from: None,
                delivery: None,
                wake: false,
                steer: line.steer,
                said: Some((line.said.clone(), person)),
            },
        )
        .await
        .map_err(Some)
    }
}

/// The person's lines among a thread's `lines`, as they are kept for the next
/// start. What a colleague sent is not among them: a delivery is on the
/// thread's stream unread and its exchange hands it over again at start.
fn thread_pending(side: &LiveSide, lines: Vec<Line>) -> Vec<PendingLine> {
    lines
        .into_iter()
        .filter_map(|line| {
            Some(PendingLine {
                persona_id: side.teammate().to_string(),
                said: line.said?.0,
                text: line.text,
                attachments: line.attachments,
                steer: line.steer,
                thread: Some(side.id.clone()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file written before threads kept lines holds main-conversation lines
    /// only, without `thread`: it loads as that, and is written back the same.
    #[test]
    fn a_pending_file_from_before_threads_kept_lines_loads_as_the_main_conversations() {
        let old = r#"[{"personaId":"ada","said":"u1","text":"hello","steer":true}]"#;
        let lines: Vec<PendingLine> = serde_json::from_str(old).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].thread, None);
        assert_eq!(lines[0].said, "u1");
        let written = serde_json::to_value(&lines).unwrap();
        assert!(written[0].get("thread").is_none(), "{written}");
    }
}
