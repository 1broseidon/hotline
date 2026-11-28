//! The conversation compacting its own context: one state, fed by either of
//! the two ways an agent says it.
//!
//! ACP's own signal is `compaction_update`, which an agent sends only to a
//! client that advertises `clientCapabilities.session.compaction`, and Hotline
//! does. An agent that does not know it reports the compaction as a tool call
//! titled "Compact conversation", told apart by its `_meta`: Codex's 1.x
//! adapter and Claude's up to 0.78 say `contextCompaction`, Claude's from 0.113
//! says only `claudeCode.toolName: "compact"`, and an AIR client's
//! `jetbrains.air.contextCompaction` (`tests/fixtures/acp/`, captured
//! 2026-11-21 and 2026-11-28).
//!
//! Why the state exists: Claude's adapter compacts an idle session by itself
//! shortly before its prompt cache expires. Taken as work the agent started,
//! that compaction opened a quiet turn, and the turn's return note went in
//! through the steering extension, which the adapter answers by aborting
//! what runs: the compaction failed, the note became a model turn, that turn
//! was a new request, and the idle timer armed again, about once an hour for
//! as long as the desk was left alone. So a compaction with no prompt out
//! opens no turn, its row is written aside, nothing is steered into the
//! session while it runs, and a line said meanwhile waits for its end.

use super::*;
use agent_client_protocol::schema::MaybeUndefined;
use std::time::Instant;

/// How long a compaction may go without a word before nothing waits on it.
///
/// The 34 compactions in this machine's Claude Code transcripts on
/// 2026-11-28 took 41 to 115 s past 200k tokens, the longest under two
/// minutes. One quiet for three is taken to be over, and what waited on it
/// goes ahead as it did before there was a wait.
pub(super) const COMPACTION_CEILING: Duration = Duration::from_mins(3);

/// What the row of a compaction said through `compaction_update` is called:
/// the title and kind both adapters give the tool call that reports one, so
/// the desk and the phone draw either the same.
const TITLE: &str = "Compact conversation";
const KIND: &str = "think";

/// What one raw `session/update` says of a compaction, if it is about one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Signal {
    /// The compaction's id: its `compactionId`, or the call's `toolCallId`.
    pub(super) id: String,
    pub(super) phase: Phase,
    /// Said by ACP's own signal rather than by a tool call.
    pub(super) protocol: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    /// It runs: a compaction not yet seen begins.
    Running,
    /// A word from it that changes nothing: a call's update with no status,
    /// such as Claude's token counts after the end.
    Said,
    /// It finished and dropped what it summarised, the briefing with it.
    Completed,
    /// It failed, was cancelled, or ended some way the protocol may add.
    Ended,
}

/// The compaction a raw `session/update` reports, by either signal.
pub(super) fn signal(update: &Value) -> Option<Signal> {
    let text = |key: &str| update.get(key).and_then(Value::as_str);
    let kind = text("sessionUpdate")?;
    let (id, phase) = match kind {
        "compaction_update" => (
            text("compactionId")?,
            match text("status") {
                Some("in_progress") => Phase::Running,
                Some("completed") => Phase::Completed,
                // A status the protocol adds later that does not read as an
                // end is one more word from a compaction still running.
                Some(status) => match outcome(status) {
                    Some(true) => Phase::Completed,
                    Some(false) => Phase::Ended,
                    None => Phase::Running,
                },
                None => Phase::Said,
            },
        ),
        // A chunk of the summary: by the protocol, a first-seen id is a
        // compaction in progress.
        "compaction_summary_chunk" => (text("compactionId")?, Phase::Running),
        "tool_call" | "tool_call_update" if is_compaction_call(update) => (
            text("toolCallId")?,
            match text("status") {
                Some("completed") => Phase::Completed,
                Some("failed") => Phase::Ended,
                Some(_) => Phase::Running,
                // A call announced without a status is pending.
                None if kind == "tool_call" => Phase::Running,
                None => Phase::Said,
            },
        ),
        _ => return None,
    };
    Some(Signal {
        id: id.to_string(),
        phase,
        protocol: kind.starts_with("compaction_"),
    })
}

/// Whether a tool call is an agent's report of its compaction.
fn is_compaction_call(update: &Value) -> bool {
    let Some(meta) = update.get("_meta") else {
        return false;
    };
    meta.get("contextCompaction").is_some_and(Value::is_object)
        || meta
            .pointer("/jetbrains/air/contextCompaction")
            .is_some_and(Value::is_object)
        || meta.pointer("/claudeCode/toolName").and_then(Value::as_str) == Some("compact")
}

/// What a compaction status ACP does not name yet says of its end:
/// `Some(true)` that it completed, `Some(false)` that it stopped some other
/// way, `None` that it still runs. The set is open (`_`-prefixed values are
/// an agent's own), and a status that says it stopped must not keep a line
/// waiting out the ceiling. One that reads as success is taken as completed
/// whatever else it says, failure words included: a compaction wrongly
/// taken as completed costs one extra briefing, one wrongly taken as failed
/// leaves the agent without it.
fn outcome(status: &str) -> Option<bool> {
    let status = status.to_ascii_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| status.contains(word));
    if says(&["complete", "succe", "done", "finish"]) {
        Some(true)
    } else if says(&[
        "fail",
        "error",
        "cancel",
        "abort",
        "interrupt",
        "stop",
        "timeout",
        "timed_out",
        "expire",
        "reject",
    ]) {
        Some(false)
    } else {
        None
    }
}

/// Where an update of a compaction goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// Into the turn or activity open as it began, as any update.
    Turn,
    /// Onto the tape outside any turn: it began with nothing open.
    Aside,
    /// Nowhere: a completion said twice, or a word after the end, which
    /// would write a finished row as running again.
    Drop,
}

/// How many compactions no longer running are remembered, for what they
/// may still say.
const REMEMBERED: usize = 8;

/// What became of a compaction no longer running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Past {
    /// The agent said it ended: a repeated end, or a word after it, goes
    /// nowhere.
    Ended,
    /// The desk stopped it before the agent said it ended. Its row is
    /// closed and nothing waits on it, but the agent may finish it anyway
    /// (the completion raced the cancel, or the adapter does not abort a
    /// compaction on `session/cancel`), and a compaction that completed
    /// summarised the briefing away: its completion still counts, once,
    /// though the row stays closed.
    Stopped,
}

/// What the desk holds of the conversation's compactions.
pub(super) struct Compactions {
    /// How long one may go without a word before nothing waits on it
    /// ([`COMPACTION_CEILING`] on the desk; a harness shortens it).
    pub(super) ceiling: Duration,
    /// The one running now, and when it last said anything.
    running: Option<(String, Instant)>,
    /// The last few that are no longer running, and how each stopped, so a
    /// repeated end counts once and a completion after Stop still counts.
    past: VecDeque<(String, Past)>,
    /// The last one that began with no turn open, whose rows are written
    /// aside to their end.
    aside: Option<String>,
}

impl Default for Compactions {
    fn default() -> Self {
        Self {
            ceiling: COMPACTION_CEILING,
            running: None,
            past: VecDeque::new(),
            aside: None,
        }
    }
}

/// What hearing one signal did.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Heard {
    pub(super) route: Route,
    /// It ended a compaction here: `Some(true)` when that one completed.
    pub(super) ended: Option<bool>,
}

impl Compactions {
    /// Takes one signal of the conversation's own; `turn_open` is whether a
    /// turn or an activity of the agent's own has somewhere to write it.
    pub(super) fn hear(&mut self, signal: &Signal, turn_open: bool, now: Instant) -> Heard {
        let id = signal.id.as_str();
        match self.past(id) {
            Some(Past::Ended) => {
                return Heard {
                    route: Route::Drop,
                    ended: None,
                };
            }
            // Stopped, it holds nothing and its row is closed, so nothing it
            // says opens either again; but it completing is the agent's word
            // that the briefing is gone.
            Some(Past::Stopped) => {
                let ended = match signal.phase {
                    Phase::Completed => Some(true),
                    Phase::Ended => None,
                    Phase::Running | Phase::Said => {
                        return Heard {
                            route: Route::Drop,
                            ended: None,
                        };
                    }
                };
                self.remember(id, Past::Ended);
                return Heard {
                    route: Route::Drop,
                    ended,
                };
            }
            None => {}
        }
        let running = self.running.as_ref().is_some_and(|(known, _)| known == id);
        if !running && signal.phase != Phase::Said {
            // A new one, or one whose beginning was not seen (a replay, or an
            // agent that reports only its end).
            self.aside = (!turn_open).then(|| id.to_string());
        }
        let route = if self.aside.as_deref() == Some(id) {
            Route::Aside
        } else {
            Route::Turn
        };
        let ended = match signal.phase {
            Phase::Running => {
                self.running = Some((id.to_string(), now));
                None
            }
            Phase::Said => {
                if let Some((_, last)) = self.running.as_mut().filter(|_| running) {
                    *last = now;
                }
                None
            }
            Phase::Completed | Phase::Ended => {
                if running {
                    self.running = None;
                }
                self.remember(id, Past::Ended);
                Some(signal.phase == Phase::Completed)
            }
        };
        Heard { route, ended }
    }

    /// What became of `id`, if it ran and no longer does.
    fn past(&self, id: &str) -> Option<Past> {
        self.past
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, past)| *past)
    }

    fn remember(&mut self, id: &str, past: Past) {
        self.past.retain(|(known, _)| known != id);
        if self.past.len() == REMEMBERED {
            self.past.pop_front();
        }
        self.past.push_back((id.to_string(), past));
    }

    /// The compaction running now that has said something within the
    /// ceiling, by its id.
    fn current(&self, now: Instant) -> Option<(&str, Duration)> {
        let (id, last) = self.running.as_ref()?;
        let left = self
            .ceiling
            .checked_sub(now.saturating_duration_since(*last))?;
        (!left.is_zero()).then_some((id.as_str(), left))
    }

    /// Ends the running one where the desk stopped it, and says which, with
    /// whether its row was written aside. A completion the agent sends for
    /// it after this still counts (see [`Past::Stopped`]).
    fn stop(&mut self) -> Option<(String, bool)> {
        let (id, _) = self.running.take()?;
        self.remember(&id, Past::Stopped);
        let aside = self.aside.as_deref() == Some(id.as_str());
        Some((id, aside))
    }
}

impl Live {
    /// One signal of the conversation's own compaction: where its update
    /// goes. One that completed takes the briefing with it, once.
    pub(super) fn hear_compaction(&self, signal: &Signal) -> Route {
        if signal.protocol {
            super::briefing::signalled(&self.backend_id);
        }
        let turn_open = lock(&self.updates).is_some();
        let heard = lock(&self.compaction).hear(signal, turn_open, Instant::now());
        if let Some(completed) = heard.ended {
            self.compaction_over.notify_waiters();
            if completed {
                self.compacted();
            }
        }
        heard.route
    }

    /// Whether the conversation is compacting: nothing may be steered into
    /// it, because a steer pre-empts what runs, the compaction included.
    pub(super) fn compacting(&self) -> bool {
        lock(&self.compaction).current(Instant::now()).is_some()
    }

    /// Waits until the conversation is not compacting: its compaction ended,
    /// or went quiet past the ceiling.
    pub(super) async fn compaction_settled(&self) {
        loop {
            let over = self.compaction_over.notified();
            tokio::pin!(over);
            over.as_mut().enable();
            let Some(left) = lock(&self.compaction)
                .current(Instant::now())
                .map(|(_, left)| left)
            else {
                return;
            };
            tokio::select! {
                () = over => {}
                () = tokio::time::sleep(left) => {}
            }
        }
    }

    /// The person stopped the agent, which ends its compaction with the rest
    /// of what it runs: an adapter that reports one as a tool call leaves the
    /// call running when it is cut short, so its row is closed here.
    pub(super) fn stop_compaction(&self) {
        let stopped = lock(&self.compaction).stop();
        let Some((id, aside)) = stopped else {
            return;
        };
        self.compaction_over.notify_waiters();
        if aside {
            self.write_aside(Update::ToolResult {
                call_id: id,
                ok: false,
                output: String::new(),
                images: Vec::new(),
            });
        }
    }

    /// Forgets every compaction: the connection they belonged to is gone.
    pub(super) fn forget_compactions(&self) {
        {
            let mut state = lock(&self.compaction);
            *state = Compactions {
                ceiling: state.ceiling,
                ..Compactions::default()
            };
        }
        self.compaction_over.notify_waiters();
    }
}

/// The row of a compaction said through `compaction_update`, as a tool call
/// reports one: announced when it is first seen, ended when it ends. Its
/// summary is the agent's, and is not shown.
pub(super) async fn row(pen: &Pen<'_>, update: acp::CompactionUpdate) {
    let ok = match &update.status {
        acp::CompactionStatus::InProgress => None,
        acp::CompactionStatus::Completed => Some(true),
        acp::CompactionStatus::Other(status) => outcome(status),
        _ => Some(false),
    };
    let output = match update.error {
        MaybeUndefined::Value(error) => error,
        _ => String::new(),
    };
    fixed_row(
        pen,
        update.compaction_id.0.to_string(),
        ok.map(|ok| (ok, output)),
    )
    .await;
}

/// The row of a compaction an agent reported as a tool call, written aside:
/// the same row ACP's signal writes, of which the call gives only its status
/// and what it said of a failure (Claude's 0.113 says `Compaction failed:`
/// and the error as the call's text). Anything else the call carries (a
/// title, output, images, a kind, a terminal) would be the agent's whole row
/// written onto the tape with no turn behind it.
pub(super) async fn aside_call(pen: &Pen<'_>, signal: &Signal, update: SessionUpdate) {
    let content = match update {
        SessionUpdate::ToolCall(call) => call.content,
        SessionUpdate::ToolCallUpdate(update) => update.fields.content.unwrap_or_default(),
        _ => Vec::new(),
    };
    let end = match signal.phase {
        Phase::Running | Phase::Said => None,
        Phase::Completed => Some((true, String::new())),
        Phase::Ended => Some((false, said(&content))),
    };
    fixed_row(pen, signal.id.clone(), end).await;
}

/// The words of a tool call's content, without anything else it holds.
fn said(content: &[acp::ToolCallContent]) -> String {
    content
        .iter()
        .filter_map(|item| match item {
            acp::ToolCallContent::Content(inner) => match &inner.content {
                ContentBlock::Text(text) => Some(text.text.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A compaction's one row: "Compact conversation", announced when it is
/// first seen, and ended `ok` or not, with `output`, once `end` says so.
async fn fixed_row(pen: &Pen<'_>, call_id: String, end: Option<(bool, String)>) {
    let announced = lock(pen.tools).contains_key(&call_id);
    if !announced {
        pen.flush().await;
        lock(pen.tools).insert(
            call_id.clone(),
            ToolLine {
                files: Vec::new(),
                title: TITLE.to_string(),
                kind: KIND.to_string(),
                location: None,
            },
        );
        pen.emit(Update::ToolCall {
            call_id: call_id.clone(),
            title: TITLE.to_string(),
            kind: KIND.to_string(),
        })
        .await;
    }
    let Some((ok, output)) = end else {
        return;
    };
    pen.emit(Update::ToolResult {
        call_id,
        ok,
        output,
        images: Vec::new(),
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The updates of one captured compaction, as the adapter sent them.
    fn captured(jsonl: &str) -> Vec<Value> {
        jsonl
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["params"]["update"].clone())
            .collect()
    }

    const CLAUDE_078: &str =
        include_str!("../../../tests/fixtures/acp/claude-acp-0.78.0-compact.jsonl");
    const CLAUDE_0113: &str =
        include_str!("../../../tests/fixtures/acp/claude-acp-0.113.0-compact.jsonl");
    const CLAUDE_0113_CALL: &str =
        include_str!("../../../tests/fixtures/acp/claude-acp-0.113.0-compact-toolcall.jsonl");
    const CLAUDE_0113_IDLE: &str =
        include_str!("../../../tests/fixtures/acp/claude-acp-0.113.0-idle-compact.jsonl");
    const CODEX_112: &str =
        include_str!("../../../tests/fixtures/acp/codex-acp-1.12.0-compact.jsonl");
    const CODEX_2121: &str =
        include_str!("../../../tests/fixtures/acp/codex-acp-2.12.1-compact.jsonl");
    const CODEX_2121_CALL: &str =
        include_str!("../../../tests/fixtures/acp/codex-acp-2.12.1-compact-toolcall.jsonl");

    /// What the desk makes of one captured compaction, heard with no turn
    /// open: each update's route, and the ends it counted.
    fn heard(jsonl: &str) -> (Vec<Route>, Vec<bool>) {
        let mut state = Compactions::default();
        let mut routes = Vec::new();
        let mut ends = Vec::new();
        for update in captured(jsonl) {
            let Some(signal) = signal(&update) else {
                continue;
            };
            let heard = state.hear(&signal, false, Instant::now());
            routes.push(heard.route);
            ends.extend(heard.ended);
        }
        (routes, ends)
    }

    /// Every real compaction ends once, completed, by whichever signal its
    /// adapter sent: ACP's `compaction_update` (Claude's 0.113 with the
    /// capability, Codex's 2.12), or the tool call tagged in `_meta`.
    /// Claude's repeated completion and its token counts after the end go
    /// nowhere, so the row is not written as running again.
    #[test]
    fn a_captured_compaction_ends_once_completed_by_either_signal() {
        use Route::{Aside, Drop};
        for (adapter, jsonl, routes) in [
            (
                "claude-agent-acp 0.78.0",
                CLAUDE_078,
                &[Aside, Aside, Drop][..],
            ),
            (
                "claude-agent-acp 0.113.0",
                CLAUDE_0113,
                &[Aside, Aside, Drop],
            ),
            (
                "claude-agent-acp 0.113.0, no capability",
                CLAUDE_0113_CALL,
                &[Aside, Aside, Drop],
            ),
            (
                "claude-agent-acp 0.113.0, idle",
                CLAUDE_0113_IDLE,
                &[Aside, Aside, Drop],
            ),
            ("codex-acp 1.12.0", CODEX_112, &[Aside, Aside]),
            ("codex-acp 2.12.1", CODEX_2121, &[Aside, Aside]),
        ] {
            assert_eq!(heard(jsonl), (routes.to_vec(), vec![true]), "{adapter}");
        }
    }

    /// The tag the 2026-11-21 detection read is gone from Claude's 0.113
    /// tool call, which a client without the capability gets: only the tool
    /// name says it. Codex's 2.12 tool call says nothing at all, so that
    /// adapter is seen through `compaction_update` alone, which it sends
    /// because Hotline asks for it.
    #[test]
    fn what_each_adapter_tags_its_compaction_call_with() {
        let calls = |jsonl: &str| -> Vec<Value> {
            captured(jsonl)
                .into_iter()
                .filter(|update| update["sessionUpdate"] == "tool_call")
                .collect()
        };
        let claude = &calls(CLAUDE_0113_CALL)[0];
        assert!(claude.pointer("/_meta/contextCompaction").is_none());
        assert_eq!(claude["_meta"]["claudeCode"]["toolName"], "compact");
        assert_eq!(claude["title"], TITLE);
        assert_eq!(claude["kind"], KIND);
        let codex = &calls(CODEX_2121_CALL)[0];
        assert!(codex.get("_meta").is_none());
        assert_eq!(heard(CODEX_2121_CALL), (Vec::new(), Vec::new()));
    }

    /// A status ACP does not name yet that reads as success completed the
    /// compaction, so the briefing goes with it; one that reads as failure
    /// ended it with the briefing kept; one that reads as neither is a word
    /// from a compaction still running.
    #[test]
    fn an_unknown_status_that_reads_as_success_completes() {
        let update = |status: &str| {
            serde_json::json!({
                "sessionUpdate": "compaction_update", "compactionId": "k", "status": status,
            })
        };
        for (status, phase) in [
            ("_succeeded", Phase::Completed),
            ("success", Phase::Completed),
            ("Done", Phase::Completed),
            ("_finished", Phase::Completed),
            ("compacted_complete", Phase::Completed),
            ("completed_with_errors", Phase::Completed),
            ("_errored", Phase::Ended),
            ("rejected", Phase::Ended),
            ("_summarising", Phase::Running),
            ("queued", Phase::Running),
        ] {
            assert_eq!(signal(&update(status)).unwrap().phase, phase, "{status}");
        }
        // Heard, the success completes it: the briefing goes.
        let mut state = Compactions::default();
        let now = Instant::now();
        let running = signal(&update("in_progress")).unwrap();
        assert_eq!(state.hear(&running, false, now).ended, None);
        let done = signal(&update("_succeeded")).unwrap();
        assert_eq!(state.hear(&done, false, now).ended, Some(true));
    }

    #[test]
    fn failed_cancelled_and_unknown_ends_close_without_completing() {
        let update = |status: &str| {
            serde_json::json!({
                "sessionUpdate": "compaction_update", "compactionId": "k", "status": status,
            })
        };
        for (status, phase) in [
            ("failed", Phase::Ended),
            ("cancelled", Phase::Ended),
            ("_aborted", Phase::Ended),
            ("timed_out", Phase::Ended),
            ("_summarising", Phase::Running),
            ("in_progress", Phase::Running),
            ("completed", Phase::Completed),
        ] {
            assert_eq!(signal(&update(status)).unwrap().phase, phase, "{status}");
        }
        let air = serde_json::json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "failed",
            "_meta": {"jetbrains": {"air": {"contextCompaction": {"version": 1}}}},
        });
        assert_eq!(signal(&air).unwrap().phase, Phase::Ended);
        let ordinary = serde_json::json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "completed",
            "_meta": {"claudeCode": {"toolName": "Bash"}},
        });
        assert_eq!(signal(&ordinary), None);
    }

    /// A compaction that began in a turn writes into that turn to its end;
    /// one that began with nothing open writes aside to its end, whatever
    /// opened meanwhile. Quiet past the ceiling, it holds nothing up.
    #[test]
    fn a_compaction_keeps_the_route_it_began_on_and_lapses_at_the_ceiling() {
        let at = |id: &str, phase| Signal {
            id: id.to_string(),
            phase,
            protocol: true,
        };
        let now = Instant::now();
        let mut state = Compactions::default();
        let began = state.hear(&at("a", Phase::Running), true, now);
        assert_eq!(began.route, Route::Turn);
        assert_eq!(
            state.hear(&at("a", Phase::Completed), false, now).route,
            Route::Turn
        );

        let began = state.hear(&at("b", Phase::Running), false, now);
        assert_eq!(began.route, Route::Aside);
        assert_eq!(state.current(now).map(|(id, _)| id), Some("b"));
        assert_eq!(
            state.hear(&at("b", Phase::Said), true, now).route,
            Route::Aside
        );
        assert!(state.current(now + COMPACTION_CEILING).is_none());
        let ended = state.hear(&at("b", Phase::Ended), true, now);
        assert_eq!(
            ended,
            Heard {
                route: Route::Aside,
                ended: Some(false)
            }
        );
        assert!(state.current(now).is_none());
    }
}
