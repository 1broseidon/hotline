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

/// The longest a line waits on one compaction, however often it says it
/// still runs: an agent that kept saying `in_progress` would otherwise hold
/// a steered line until Stop or the turn's end. Five times the longest
/// compaction seen (see [`COMPACTION_CEILING`]).
pub(super) const COMPACTION_CAP: Duration = Duration::from_mins(10);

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
    /// The desk closed it before the agent said it ended: the person
    /// stopped the agent (`stopped`), it went quiet past the ceiling, or a
    /// newer one began. Nothing waits on it, and a row it wrote aside
    /// (`aside`) is closed failed. The agent may finish it all the same (a
    /// completion that raced the cancel, an adapter that does not abort a
    /// compaction on `session/cancel`, one slower than the ceiling), and a
    /// compaction that completed summarised the briefing away: its
    /// completion still counts, once. One the desk stopped stays closed;
    /// one that lapsed or was replaced has its row written again,
    /// completed. `briefed` is [`Running::briefed`], which Stop clears: the
    /// prompt that carried the briefing is the one Stop cancels, and what
    /// the agent kept of it is not known.
    Closed {
        stopped: bool,
        aside: bool,
        briefed: bool,
    },
}

/// The one compaction running.
struct Running {
    id: String,
    /// When it began, for the cap on what waits on it.
    first: Instant,
    /// When it last said anything.
    last: Instant,
    /// A prompt that carried the briefing went out while it ran. The
    /// adapter queues a prompt behind its compaction, so that prompt is the
    /// first thing the compacted context hears: this compaction completing
    /// does not ask for the briefing again.
    briefed: bool,
}

/// What the desk holds of the conversation's compactions.
pub(super) struct Compactions {
    /// How long one may go without a word before nothing waits on it
    /// ([`COMPACTION_CEILING`] on the desk; a harness shortens it).
    pub(super) ceiling: Duration,
    /// How long from its start one may hold a line at most
    /// ([`COMPACTION_CAP`] on the desk; a harness shortens it).
    pub(super) cap: Duration,
    running: Option<Running>,
    /// The last few that are no longer running, and how each stopped, so a
    /// repeated end counts once and a completion after the desk closed one
    /// still counts.
    past: VecDeque<(String, Past)>,
    /// The last one that began with no turn open, whose rows are written
    /// aside to their end.
    aside: Option<String>,
}

impl Default for Compactions {
    fn default() -> Self {
        Self {
            ceiling: COMPACTION_CEILING,
            cap: COMPACTION_CAP,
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
    /// A compaction it began, which is watched for going quiet.
    pub(super) began: bool,
    /// The row written aside of a compaction it replaced, to be closed
    /// failed.
    pub(super) close: Option<String>,
    /// The compaction that completed had a prompt carry the briefing past
    /// it, so the agent holds the briefing once that prompt is taken.
    pub(super) kept: bool,
}

impl Heard {
    fn routed(route: Route) -> Self {
        Self {
            route,
            ended: None,
            began: false,
            close: None,
            kept: false,
        }
    }
}

impl Compactions {
    /// Takes one signal of the conversation's own; `turn_open` is whether a
    /// turn or an activity of the agent's own has somewhere to write it.
    pub(super) fn hear(&mut self, signal: &Signal, turn_open: bool, now: Instant) -> Heard {
        let id = signal.id.as_str();
        match self.past(id) {
            Some(Past::Ended) => return Heard::routed(Route::Drop),
            Some(Past::Closed {
                stopped,
                aside,
                briefed,
            }) => {
                // Nothing it says holds anything up again. A row the desk
                // closed is not opened again by a word, but one that lapsed
                // or was replaced is written again when it completed; one
                // in a turn goes on writing there, as before it was closed.
                let quiet = stopped || aside;
                let (route, ended) = match signal.phase {
                    Phase::Completed if stopped => (Route::Drop, Some(true)),
                    Phase::Completed if aside => (Route::Aside, Some(true)),
                    Phase::Completed => (Route::Turn, Some(true)),
                    Phase::Ended => (if quiet { Route::Drop } else { Route::Turn }, None),
                    Phase::Running | Phase::Said => {
                        return Heard::routed(if quiet { Route::Drop } else { Route::Turn });
                    }
                };
                self.remember(id, Past::Ended);
                return Heard {
                    ended,
                    kept: briefed && ended == Some(true),
                    ..Heard::routed(route)
                };
            }
            None => {}
        }
        let running = self.running.as_ref().is_some_and(|known| known.id == id);
        let mut close = None;
        if !running && signal.phase != Phase::Said {
            // A new one, or one whose beginning was not seen (a replay, or an
            // agent that reports only its end). The one running before it is
            // over, though it never said so.
            if let Some(old) = self.running.take() {
                let aside = self.aside.as_deref() == Some(old.id.as_str());
                self.remember(
                    &old.id,
                    Past::Closed {
                        stopped: false,
                        aside,
                        briefed: old.briefed,
                    },
                );
                close = aside.then_some(old.id);
            }
            self.aside = (!turn_open).then(|| id.to_string());
        }
        let route = if self.aside.as_deref() == Some(id) {
            Route::Aside
        } else {
            Route::Turn
        };
        let mut began = false;
        let mut kept = false;
        let ended = match signal.phase {
            Phase::Running => {
                match self.running.as_mut() {
                    Some(known) if running => known.last = now,
                    _ => {
                        began = true;
                        self.running = Some(Running {
                            id: id.to_string(),
                            first: now,
                            last: now,
                            briefed: false,
                        });
                    }
                }
                None
            }
            Phase::Said => {
                if let Some(known) = self.running.as_mut().filter(|_| running) {
                    known.last = now;
                }
                None
            }
            Phase::Completed | Phase::Ended => {
                if running && let Some(known) = self.running.take() {
                    kept = known.briefed && signal.phase == Phase::Completed;
                }
                self.remember(id, Past::Ended);
                Some(signal.phase == Phase::Completed)
            }
        };
        Heard {
            route,
            ended,
            began,
            close,
            kept,
        }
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
    /// ceiling and began within the cap, by its id, with how long it may
    /// still hold what waits on it.
    fn current(&self, now: Instant) -> Option<(&str, Duration)> {
        let running = self.running.as_ref()?;
        let quiet = self
            .ceiling
            .checked_sub(now.saturating_duration_since(running.last))?;
        let capped = self
            .cap
            .checked_sub(now.saturating_duration_since(running.first))?;
        let left = quiet.min(capped);
        (!left.is_zero()).then_some((running.id.as_str(), left))
    }

    /// How long `id`, if it still runs, has before it lapses.
    fn quiet_left(&self, id: &str, now: Instant) -> Option<Duration> {
        let running = self.running.as_ref().filter(|known| known.id == id)?;
        Some(
            self.ceiling
                .saturating_sub(now.saturating_duration_since(running.last)),
        )
    }

    /// Closes `id` if it still runs and has said nothing within the
    /// ceiling: whether it did, with whether its row was written aside.
    fn lapse(&mut self, id: &str, now: Instant) -> Option<bool> {
        if !self.quiet_left(id, now)?.is_zero() {
            return None;
        }
        let briefed = self.running.take().is_some_and(|known| known.briefed);
        let aside = self.aside.as_deref() == Some(id);
        self.remember(
            id,
            Past::Closed {
                stopped: false,
                aside,
                briefed,
            },
        );
        Some(aside)
    }

    /// Whether a compaction runs, quiet or not, that a prompt queued behind
    /// it has not yet carried the briefing past.
    fn unbriefed(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| !running.briefed)
    }

    /// A prompt that carries the briefing goes out while the running
    /// compaction runs (see [`Running::briefed`]).
    fn briefed_through(&mut self) {
        if let Some(running) = self.running.as_mut() {
            running.briefed = true;
        }
    }

    /// A prompt was answered while the compaction still runs: the agent did
    /// not queue it behind the compaction, so the briefing it carried is
    /// summarised away with the rest and the completion asks for it again.
    fn answered_before_the_end(&mut self) {
        if let Some(running) = self.running.as_mut() {
            running.briefed = false;
        }
    }

    /// Ends the running one where the desk stopped it, and says which, with
    /// whether its row was written aside. A completion the agent sends for
    /// it after this still counts (see [`Past::Closed`]).
    fn stop(&mut self) -> Option<(String, bool)> {
        let Running { id, .. } = self.running.take()?;
        let aside = self.aside.as_deref() == Some(id.as_str());
        self.remember(
            &id,
            Past::Closed {
                stopped: true,
                aside,
                briefed: false,
            },
        );
        Some((id, aside))
    }
}

impl Live {
    /// One signal of the conversation's own compaction: where its update
    /// goes. One that completed takes the briefing with it, once.
    pub(super) fn hear_compaction(self: &Arc<Self>, signal: &Signal) -> Route {
        if signal.protocol {
            super::briefing::signalled(&self.backend_id);
        }
        let turn_open = lock(&self.updates).is_some();
        let heard = lock(&self.compaction).hear(signal, turn_open, Instant::now());
        if let Some(replaced) = heard.close {
            self.compaction_over.notify_waiters();
            self.close_aside(replaced);
        }
        if heard.began {
            watch(Arc::downgrade(self), signal.id.clone());
        }
        if let Some(completed) = heard.ended {
            self.compaction_over.notify_waiters();
            if heard.kept {
                // The briefing is gone from what the agent held, and back
                // with the prompt queued behind the compaction, whose end
                // writes the record again.
                if let Some(record) = lock(&self.record).as_deref() {
                    super::briefing::forget(record);
                }
            } else if completed {
                self.compacted();
            }
        }
        heard.route
    }

    /// Whether a compaction of the conversation runs, which a prompt sent
    /// now is queued behind and is the first thing after, and no prompt
    /// already carried the briefing past it.
    pub(super) fn compacting_unbriefed(&self) -> bool {
        lock(&self.compaction).unbriefed()
    }

    /// Whether any compaction still runs, quiet or not.
    #[cfg(test)]
    pub(super) fn compaction_runs_for_test(&self) -> bool {
        lock(&self.compaction).running.is_some()
    }

    /// The prompt going out carries the briefing past the running
    /// compaction, whose completion then does not ask for it again.
    pub(super) fn briefed_through_compaction(&self) {
        lock(&self.compaction).briefed_through();
    }

    /// A prompt's answer came while a compaction still runs (see
    /// [`Compactions::answered_before_the_end`]).
    pub(super) fn answered_while_compacting(&self) {
        lock(&self.compaction).answered_before_the_end();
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
            self.close_aside(id);
        }
    }

    /// `id` went quiet past the ceiling: it is taken to be over, and its
    /// row written aside is closed rather than left running.
    fn lapse_compaction(&self, id: &str) {
        let lapsed = lock(&self.compaction).lapse(id, Instant::now());
        let Some(aside) = lapsed else {
            return;
        };
        self.compaction_over.notify_waiters();
        if aside {
            self.close_aside(id.to_string());
        }
    }

    /// Ends the row a compaction wrote aside as failed, and forgets the
    /// call, so the session's record of it ends too and a completion that
    /// comes after can write it again.
    fn close_aside(&self, call_id: String) {
        lock(self.aside_pen().tools).remove(&call_id);
        self.write_aside(Update::ToolResult {
            call_id,
            ok: false,
            output: String::new(),
            images: Vec::new(),
        });
    }

    /// Forgets every compaction: the connection they belonged to is gone.
    pub(super) fn forget_compactions(&self) {
        {
            let mut state = lock(&self.compaction);
            *state = Compactions {
                ceiling: state.ceiling,
                cap: state.cap,
                ..Compactions::default()
            };
        }
        self.compaction_over.notify_waiters();
    }
}

/// Watches the compaction `id` for going quiet past the ceiling, until it
/// ends or the connection goes.
fn watch(live: std::sync::Weak<Live>, id: String) {
    tokio::spawn(async move {
        loop {
            let left = {
                let Some(live) = live.upgrade() else { return };
                let Some(left) = lock(&live.compaction).quiet_left(&id, Instant::now()) else {
                    return;
                };
                if left.is_zero() {
                    live.lapse_compaction(&id);
                    return;
                }
                left
            };
            tokio::time::sleep(left).await;
        }
    });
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
    lock(pen.tools).remove(&call_id);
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

    /// A compaction a newer one replaced, or one quiet past the ceiling, is
    /// over: nothing waits on it and its row written aside is closed. Its
    /// completion, if the agent sends one after all, still takes the
    /// briefing once and writes its row again; a word that is no end goes
    /// nowhere.
    #[test]
    fn a_replaced_or_lapsed_compaction_is_closed_and_still_counts_if_it_completes() {
        let at = |id: &str, phase| Signal {
            id: id.to_string(),
            phase,
            protocol: true,
        };
        let now = Instant::now();
        let mut state = Compactions::default();
        let began = state.hear(&at("a", Phase::Running), false, now);
        assert!(began.began);
        let replaced = state.hear(&at("b", Phase::Running), false, now);
        assert_eq!(replaced.close.as_deref(), Some("a"));
        assert!(replaced.began);
        assert_eq!(state.current(now).map(|(id, _)| id), Some("b"));
        assert_eq!(
            state.hear(&at("a", Phase::Said), false, now),
            Heard::routed(Route::Drop)
        );
        assert_eq!(
            state.hear(&at("a", Phase::Completed), false, now),
            Heard {
                ended: Some(true),
                ..Heard::routed(Route::Aside)
            }
        );
        assert_eq!(
            state.hear(&at("a", Phase::Completed), false, now),
            Heard::routed(Route::Drop)
        );
        // B is still the one running.
        assert_eq!(state.current(now).map(|(id, _)| id), Some("b"));

        // Lapsed: not before the ceiling, then closed once.
        let later = now + COMPACTION_CEILING;
        assert_eq!(state.lapse("b", now), None);
        assert_eq!(state.lapse("b", later), Some(true));
        assert_eq!(state.lapse("b", later), None);
        assert!(state.current(later).is_none());
        assert_eq!(
            state.hear(&at("b", Phase::Running), false, later),
            Heard::routed(Route::Drop)
        );
        assert!(state.current(later).is_none(), "a word reopened the wait");
        assert_eq!(
            state.hear(&at("b", Phase::Completed), false, later),
            Heard {
                ended: Some(true),
                ..Heard::routed(Route::Aside)
            }
        );

        // One that began in a turn and was replaced closes nothing aside,
        // and goes on writing into the turn.
        state.hear(&at("c", Phase::Running), true, later);
        let replaced = state.hear(&at("d", Phase::Running), false, later);
        assert_eq!(replaced.close, None);
        assert_eq!(
            state.hear(&at("c", Phase::Completed), true, later),
            Heard {
                ended: Some(true),
                ..Heard::routed(Route::Turn)
            }
        );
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
        // However often it says it runs, nothing waits on it past the cap.
        let mut said = now;
        while said < now + COMPACTION_CAP {
            assert_eq!(state.current(said).map(|(id, _)| id), Some("b"));
            said += COMPACTION_CEILING / 2;
            state.hear(&at("b", Phase::Running), true, said);
        }
        assert!(state.current(said).is_none(), "held past the cap");
        assert_eq!(state.quiet_left("b", said), Some(COMPACTION_CEILING));
        let ended = state.hear(&at("b", Phase::Ended), true, now);
        assert_eq!(
            ended,
            Heard {
                ended: Some(false),
                ..Heard::routed(Route::Aside)
            }
        );
        assert!(state.current(now).is_none());
    }
}
