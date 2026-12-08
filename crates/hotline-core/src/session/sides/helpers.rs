//! Helpers a live call starts: work threads of the teammate's, for a piece of
//! work beside the main conversation, and what runs for the teammate as a
//! call reads it.
//!
//! A helper is the teammate's, not the call's: it is a work thread like one
//! the person opens, so a hang-up leaves it running, and it is stopped only
//! by name. Unlike a thread the person opens, it reports home: the written
//! result of its first finished turn is posted to the main chat, once
//! ([`Room::post_home`]). Nothing parks it while a turn or a helper of its
//! own runs ([`LiveSide::busy`]).

use super::super::Post;
use super::*;
use hotline_voice::call_room::{Helper, RunningWork, StopWhat, WorkItem};

/// How many characters of a helper's id the front names it by.
const HELPER_ID_CHARS: usize = 8;

/// The shortest piece of an id a stop is matched by: as much as the front
/// is given ([`HELPER_ID_CHARS`]).
const HELPER_ID_MIN: usize = HELPER_ID_CHARS;

/// How much of a line or a tool's title says what a piece of work did last.
const LAST_CHARS: usize = 80;

/// What a helper's agent is told after the person's words, and they are not
/// shown: whose words are whose ([`hotline_voice::BRIEF_RULE`]), where its
/// result goes, and how to write it.
fn helper_note() -> String {
    format!(
        "[You are a helper your main conversation started from a call with the person, for this piece of work alone. {} When you finish, end your turn with the result: your last message is posted to the person's main chat as it is, and if they are still on the call it is said there. Open it with <spoken>{}</spoken>, then <written>the result in full</written>. Do not post it yourself and do not call archive_thread.]",
        hotline_voice::BRIEF_RULE,
        HELPER_SPOKEN
    )
}

/// What a helper's spoken result is to say. Other results, from helpers
/// started beside it, may be said on the call just before it, each written
/// without seeing the others: a result that opens by naming its work ("I
/// checked how short sleep affects thinking.") makes every one of them open
/// the same way. So it leads with what came of it, and names its topic only
/// when the finding alone would not show which work it answers.
const HELPER_SPOKEN: &str = "one or two plain sentences that go straight to what came of it, failures and uncertainty included. Other results may be said on the call just before yours, so if the finding alone would not show which piece of work it answers, open with its topic in a few words, as in \"On shift schedules: ...\", then the finding. Never open with I checked, I looked at, I looked into, I researched or any other account of what you did";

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
        *lock(&live.home) = true;
        live.from_call.store(true, Ordering::SeqCst);
        self.call_started_helper(persona_id, &live.thread);
        self.heard_from_person(persona_id);
        self.say_in_side(&live, text, None, None, Some(&helper_note()));
        self.launch(launch);
        Ok(Helper {
            id: short_id(&live.id),
            title,
        })
    }

    /// The person's explicit stop, said on a call, and the titles of what
    /// was running and is stopped now. It reaches the main conversation's
    /// turn and the helpers a call started, never a thread the person opened
    /// at the desk or one a colleague handed over: those are stopped there.
    /// An id names a helper by its whole id or a piece of at least
    /// [`HELPER_ID_MIN`] characters that fits no other.
    pub(crate) fn stop_from_call(
        self: &Arc<Self>,
        persona_id: &str,
        what: &StopWhat,
    ) -> Result<Vec<String>, String> {
        let helpers: Vec<Arc<LiveSide>> = match what {
            StopWhat::Main => Vec::new(),
            StopWhat::All => self.call_helpers(persona_id),
            StopWhat::Helper(id) => {
                let id = id.trim();
                let fits = |side: &Arc<LiveSide>| {
                    side.id == id
                        || (id.chars().count() >= HELPER_ID_MIN && side.id.starts_with(id))
                };
                let named: Vec<_> = self
                    .call_helpers(persona_id)
                    .into_iter()
                    .filter(|side| fits(side))
                    .collect();
                if named.len() > 1 {
                    return Err(format!(
                        "{id:?} fits more than one helper. Check the running work and name one by its id."
                    ));
                }
                if named.is_empty() && self.running_helpers(persona_id).iter().any(fits) {
                    return Err(
                        "That work was not started from a call: the person stops it in its thread at the desk."
                            .into(),
                    );
                }
                named
            }
        };
        let mut stopped = Vec::new();
        if matches!(what, StopWhat::Main | StopWhat::All)
            && let Some(main) = self.running_work(persona_id).main
            && self.stop_main_from_call(persona_id)?
        {
            stopped.push(main.title);
        }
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
                            // A line from a call is titled by the person's
                            // words, not the head over the voice's reading.
                            title_of(crate::session::index::asked(hotline_voice::briefed(
                                tape[at]["text"].as_str().unwrap_or_default(),
                            ))),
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
            .map(|side| {
                let helpers = side.running_work();
                WorkItem {
                    id: short_id(&side.id),
                    title: lock(&side.title).clone(),
                    started_ms: side.started,
                    last: if helpers.is_empty() {
                        StreamId::of_thread(&side.thread)
                            .and_then(|stream| last_step(&self.log.load(&stream)))
                    } else {
                        Some(format!("its own helpers running: {}", helpers.join(", ")))
                    },
                }
            })
            .collect();
        RunningWork { main, helpers }
    }

    /// The running helpers a call started ([`LiveSide::from_call`]), oldest
    /// first.
    fn call_helpers(&self, persona_id: &str) -> Vec<Arc<LiveSide>> {
        self.running_helpers(persona_id)
            .into_iter()
            .filter(|side| side.from_call.load(Ordering::SeqCst))
            .collect()
    }

    /// The teammate's work threads with a turn in flight or helpers of their
    /// own running, oldest first.
    fn running_helpers(&self, persona_id: &str) -> Vec<Arc<LiveSide>> {
        self.sides
            .of(persona_id)
            .into_iter()
            .filter(|side| side.thread.kind == ThreadKind::Side && !side.is_ending() && side.busy())
            .collect()
    }

    /// A helper's turn has ended: its written result goes to the main chat,
    /// once. A turn the person stopped posts nothing and the helper no longer
    /// reports home; one they cut to say something carries the work into the
    /// turn their line starts, which reports instead.
    pub(super) fn post_home(&self, side: &LiveSide, driven: &Driven, cut: Option<Cut>) {
        if cut == Some(Cut::Interrupt) {
            return;
        }
        if !std::mem::take(&mut *lock(&side.home)) {
            return;
        }
        let stopped = cut == Some(Cut::Stop)
            || driven.cancelled
            || driven.stop_reason.as_deref().is_some_and(|reason| {
                matches!(reason, "cancelled" | "canceled" | "aborted" | "revoked")
            });
        if stopped {
            return;
        }
        let title = lock(&side.title).clone();
        let said = if driven.last_words.is_empty() {
            driven.replies.last().cloned().unwrap_or_default()
        } else {
            driven.last_words.join("\n\n")
        };
        let (text, spoken) = match &driven.failure {
            Some(failure) => {
                let text = format!("{title} failed: {}", cut_line(failure));
                (text.clone(), text)
            }
            None if said.trim().is_empty() => {
                let text = format!("{title}: finished, with nothing written.");
                (text.clone(), text)
            }
            None => {
                let written = crate::voice::spoken::versions(&said).written;
                let spoken = if driven.last_spoken.is_empty() {
                    written.clone()
                } else {
                    format!(
                        "<spoken>{}</spoken><written>{written}</written>",
                        driven.last_spoken.join(" ")
                    )
                };
                (written, spoken)
            }
        };
        // On a live call it is said there, its spoken version, and not
        // pushed; after the hang-up it is pushed and nothing is said.
        let post = Post {
            said: Some(spoken),
            ..Post::words(&text)
        };
        if let Err(error) = self.post(&side.persona_id, &side.thread, post) {
            eprintln!("[voice] a helper's result was not posted: {error}");
        }
    }
}

/// A failure as one line of a post.
fn cut_line(text: &str) -> String {
    cut(text, RESULT_CHARS)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Three helpers' results said one after another on a call (the
    /// 2026-12-08 Gemini call) all opened "I checked..." or "I looked at...":
    /// each helper is told to name its work. A helper's spoken result leads
    /// with the finding, names its topic only to tell it from the others, and
    /// never opens with an account of what it did.
    #[test]
    fn a_helpers_spoken_result_leads_with_the_finding_not_with_what_it_checked() {
        let note = helper_note();
        let spoken = &note[note.find("<spoken>").unwrap()..note.find("</spoken>").unwrap()];
        assert!(!spoken.contains("naming the work"), "{spoken}");
        assert!(
            spoken.contains("go straight to what came of it"),
            "{spoken}"
        );
        assert!(spoken.contains("failures and uncertainty"), "{spoken}");
        assert!(spoken.contains("Other results may be said on the call just before yours"));
        assert!(spoken.contains("\"On shift schedules: ...\""), "{spoken}");
        for frame in ["I checked", "I looked at", "I looked into"] {
            assert!(
                spoken.contains(frame),
                "{frame} is named as a frame to avoid"
            );
        }
        assert!(note.contains("<written>the result in full</written>"));
    }
}
