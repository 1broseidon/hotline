//! Helpers a live call starts: work threads of the teammate's, for a piece of
//! work beside the main conversation, and what runs for the teammate as a
//! call reads it.
//!
//! A helper is the teammate's, not the call's: it is a work thread like one
//! the person opens, so a hang-up leaves it running, and it is stopped only
//! by name.

use super::*;
use hotline_voice::call_room::{Helper, RunningWork, StopWhat, WorkItem};

/// How many characters of a helper's id the front names it by.
const HELPER_ID_CHARS: usize = 8;

/// The shortest piece of an id a stop is matched by.
const HELPER_ID_MIN: usize = 4;

/// How much of a line or a tool's title says what a piece of work did last.
const LAST_CHARS: usize = 80;

impl Room {
    /// Starts a helper for `persona` from a live call: a work thread titled
    /// `title`, with `text` as its first line. When every place is held by a
    /// thread mid-turn the answer says so in words the call can say.
    pub(crate) async fn start_helper(
        self: &Arc<Self>,
        persona_id: &str,
        title: &str,
        text: &str,
    ) -> Result<Helper, String> {
        let _working = self.working()?;
        let text = text.trim();
        if text.is_empty() || text.len() > super::super::TEAMMATE_MESSAGE_MAX {
            return Err("That request is empty or too long for a helper.".to_string());
        }
        let full = || {
            format!(
                "I can run only {MAX_LIVE} helpers and work threads at once, and all {MAX_LIVE} are working. Tell the person, and offer to stop one or to wait."
            )
        };
        if !self.sides.has_room(persona_id) {
            return Err(full());
        }
        let title = cut(title, TITLE_CHARS);
        let (live, launch) = self
            .bring_up(
                persona_id,
                Start {
                    thread: ThreadId::side(new_id()),
                    title: title.clone(),
                    started: now_ms(),
                    opener: None,
                    fresh: true,
                    saved: None,
                    handoff: None,
                    asked: None,
                    opened_with: None,
                },
            )
            .map_err(|error| {
                if error.contains("threads working") {
                    full()
                } else {
                    error
                }
            })?;
        self.heard_from_person(persona_id);
        self.say_in_side(&live, text, None, None);
        self.launch(launch);
        Ok(Helper {
            id: short_id(&live.id),
            title,
        })
    }

    /// The person's explicit stop, said on a call, and the titles of what
    /// was running and is stopped now.
    pub(crate) fn stop_from_call(
        self: &Arc<Self>,
        persona_id: &str,
        what: &StopWhat,
    ) -> Result<Vec<String>, String> {
        let mut stopped = Vec::new();
        if matches!(what, StopWhat::Main | StopWhat::All)
            && let Some(main) = self.running_work(persona_id).main
            && self.stop_main_from_call(persona_id)?
        {
            stopped.push(main.title);
        }
        let helpers: Vec<Arc<LiveSide>> = match what {
            StopWhat::Main => Vec::new(),
            StopWhat::All => self.running_helpers(persona_id),
            StopWhat::Helper(id) => {
                let id = id.trim();
                if id.chars().count() < HELPER_ID_MIN {
                    Vec::new()
                } else {
                    self.running_helpers(persona_id)
                        .into_iter()
                        .filter(|side| side.id.starts_with(id))
                        .take(1)
                        .collect()
                }
            }
        };
        for side in helpers {
            self.cancel_side(&side.id)?;
            stopped.push(lock(&side.title).clone());
        }
        Ok(stopped)
    }

    /// What runs for the teammate now: the main conversation's turn, with
    /// the line it answers and what it did last, and each work thread with a
    /// turn in flight.
    pub(crate) fn running_work(&self, persona_id: &str) -> RunningWork {
        let main = self
            .session(persona_id)
            .ok()
            .filter(|session| lock(&session.turns).running)
            .map(|_| {
                let tape = self.tape(persona_id);
                let asked = tape.iter().rposition(|event| event["kind"] == "user");
                let (title, started_ms) = asked.map_or_else(
                    || ("its current turn".to_string(), now_ms()),
                    |at| {
                        (
                            title_of(&crate::session::index::asked(
                                tape[at]["text"].as_str().unwrap_or_default(),
                            )),
                            tape[at]["ts"].as_i64().unwrap_or_else(now_ms),
                        )
                    },
                );
                WorkItem {
                    id: "main".into(),
                    title,
                    started_ms,
                    last: last_step(&tape[asked.map_or(0, |at| at + 1)..]),
                }
            });
        let helpers = self
            .running_helpers(persona_id)
            .into_iter()
            .map(|side| WorkItem {
                id: short_id(&side.id),
                title: lock(&side.title).clone(),
                started_ms: side.started,
                last: StreamId::of_thread(&side.thread)
                    .and_then(|stream| last_step(&self.log.load(&stream))),
            })
            .collect();
        RunningWork { main, helpers }
    }

    /// The teammate's work threads with a turn in flight, oldest first.
    fn running_helpers(&self, persona_id: &str) -> Vec<Arc<LiveSide>> {
        self.sides
            .of(persona_id)
            .into_iter()
            .filter(|side| {
                side.thread.kind == ThreadKind::Side && !side.is_ending() && side.working()
            })
            .collect()
    }
}

/// The part of a thread's id the front names it by.
fn short_id(id: &str) -> String {
    id.chars().take(HELPER_ID_CHARS).collect()
}

/// What a piece of work did last: its newest tool's title or the start of
/// its newest line.
fn last_step(events: &[Value]) -> Option<String> {
    events.iter().rev().find_map(|event| {
        let text = match event["kind"].as_str()? {
            "tool" => event["title"].as_str()?,
            "agent" => event["text"].as_str()?,
            _ => return None,
        };
        let text = text.trim();
        (!text.is_empty()).then(|| cut(text, LAST_CHARS))
    })
}
