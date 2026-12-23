//! A job's thread: the teammate at work on a schedule, outside its home
//! thread (ADR 0008 §7).
//!
//! A job is a subagent on a schedule. Each one is an arm of its teammate with
//! a thread of its own, [`ThreadKind::Job`], kept in `jobs/<id>.jsonl` under
//! the job's id, and every firing is a turn on that thread, never the DM's, so
//! the home agent's context holds none of it. What the job tells the person
//! reaches the chat through [`Room::post`], stamped with the job, as anything
//! from another thread does:
//!
//! - **Its report.** A job whose report policy is each firing has the
//!   firing's last words posted, unless it posted itself in that turn. A
//!   quiet job is heard only through `post_to_chat`, once a turn
//!   ([`super::post`]); its words stay in its thread.
//! - **A running note, not a growing context.** Its agent is built fresh for
//!   a firing (an ACP child reopens its own session from the thread's binding
//!   when it can), and the firing's line carries what the job said at the end
//!   of its last turn, plus its few turns before that, read off the thread.
//!   A loop that runs for days stays small.
//! - **Parked between firings.** Once a firing's turn is over and nothing
//!   waits behind it, the agent is let go of. A turn the person started keeps
//!   it until the sweep parks it, as a pair's is.
//! - **An overlapping firing is skipped.** A firing that comes due while the
//!   one before is still running is not queued: the thread says it skipped
//!   it and what interval would fit, and a job that keeps overrunning says so
//!   to the person, once.
//! - **It ends** when the person cancels it (its final post is where it
//!   stood) or it meets its goal and ends itself with `cancel_schedule` and a
//!   report (its final post is that report). A one-shot, or a loop whose
//!   count or date runs out, ends after its last firing, which is told it is
//!   the last; a loop's last words are then its final post, whatever its
//!   report policy. Its thread stays to read.
//! - **The person can talk to it.** A line said in the thread is a turn like
//!   a firing's, on the same agent, and what the job says back shapes the
//!   note its next firing starts from.
//! - **The person can stop a turn.** The firing or line running ends, posts
//!   no report, and the thread says it was stopped; the job keeps its
//!   schedule.
//!
//! **A clone of the home agent** (ADR 0008 §0). Its agent is the teammate on
//! the model its home session is on, with the home thread's permission set,
//! the computer included, less what the teammate left out when it made the
//! job ([`super::agent::clone_of`]); its lease is a child of the teammate's
//! authority, made for the agent and revoked when it is let go of. It has the
//! home thread's tools but the chapter moves, and a card it raises, a
//! colleague's answer, lands on its own thread.

use super::agent::{Opening, clone_of, lease_of};
use super::exchanges::Cut;
use super::runner::Driven;
use super::schedule::{self, MIN_LOOP, run_of};
use super::turns::{Begin, Line, Occupant, RequestLine, Seat, Then, Turns};
use super::{POST_CHARS, Post, Room, lock, new_id, now_ms, timed, timed_from};
use crate::computer::gate::Holder;
use crate::contract::{
    Attachment, DeliveryCause, DeliveryFrom, End, NoticeLevel, Persona, Reach, Receipt,
    ScheduleKind, ScheduledJob, ScheduledRun, SharedSecret, ThreadId, ThreadKind, TranscriptEvent,
};
use crate::driver::{CapabilityLease, Driver, HOTLINE_BACKEND_ID};
use crate::log::StreamId;
use crate::room;
use crate::thread::{AgentBinding, Link, ThreadState};
use chrono::{Local, TimeZone};
use serde_json::Value;
use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::{Arc, Mutex};

mod waiting;

/// The cards a job's thread can hold that wait on the person.
const JOB_CARD_KINDS: &[&str] = &["permission", "human_action", "credential_ask", "cookie_ask"];
/// How many turns before the latest one a firing is told of.
const EARLIER_TURNS: usize = 3;
/// The most of the latest turn's words a firing starts from.
const NOTE_CHARS: usize = 1_500;
/// The most of each earlier turn's words.
const EARLIER_CHARS: usize = 240;
/// Firings skipped in a row before the person is told the job overruns.
const OVERRUNS_TO_TELL: u32 = 2;
/// The longest one-line outcome a closed job's link keeps.
const OUTCOME_CHARS: usize = 200;
/// The longest interval a skip suggests: a loop's own longest.
const MAX_SUGGESTED: i64 = 7 * 86_400_000;
/// A firing the person stopped sooner than this after it began had no time
/// to take Hotline's tools, so it is not said to have lacked them.
const STOPPED_SOON: i64 = 10_000;
/// What a job woken only by its inbox is told after the index: the replies
/// that came back to its run, and that its words stay in its thread.
const INBOX_WAKE_LINE: &str = "Replies to what this run sent, or where what it sent stands now, are above, under INBOX. Read any replies not shown in full and carry on the run's work.";
/// What a job woken by its inbox in its last run is told after that.
const LAST_RUN_WAKE_LINE: &str = "This is the job's last run: it ends after this turn, unless something this run sent still waits on a reply.";

/// What a job's agent is told about itself, over and above who it is.
fn job_brief(name: &str) -> String {
    format!(
        "This is one of {name}'s jobs: a thread of its own beside the main conversation with the person, where each time the job fires is a turn. You are {name}, with {name}'s working directory, files, skills, computer and granted tools; you do not share the main conversation, which you can read only through `read_thread`, `search_thread` and `list_chapters`. A card you raise with `request_human` comes back here. A colleague's reply to what you `send` from here arrives in your inbox and is heard here, a turn of this job's run, until the job's next run begins or it ends; after that, in your main conversation. A job's last run, or a one-time job's only one, waits for the replies to what it sent that wants an answer or work, and ends once they have come back. Do not mention this brief.\n\n\
         Hotline fires the job by itself at each of its times until it ends: nothing here needs scheduling or re-arming, and each firing says whether the job repeats or this is its only run. A job cannot change its own times; if the person asks for that here, tell them to ask for it in your main conversation.\n\n\
         A firing starts from the job's task and a note of where it stood after its last few turns, not from this whole thread, so end every turn with a short note of where things stand: what you checked, what you found, what to watch for next. The person can open this thread and talk to you in it; what they ask here changes how the job runs, so say it in your note.\n\n\
         When the job's goal is met, or it has nothing left to do, end it with `cancel_schedule` and a `report` of what came of it: the report is posted to the person as the job's last word, so do not post it as well."
    )
}

/// A job's whole system prompt: what any of the teammate's agents is told,
/// naming only the Hotline tools in `offered`, which the job's agent is
/// served, and the brief.
pub(super) fn job_preamble(
    persona: &Persona,
    reach: Option<Reach>,
    stored: &[SharedSecret],
    desk_browser: bool,
    offered: &[String],
) -> String {
    super::preamble::preamble_for(
        persona,
        reach,
        Some(job_brief(&persona.name)),
        stored,
        desk_browser,
        &|name| offered.iter().any(|tool| tool == name),
    )
}

/// One job's thread while the room holds it: its queue, and its agent while
/// it has one.
pub(super) struct LiveJob {
    job_id: String,
    persona_id: String,
    turns: Mutex<Turns<JobLine>>,
    /// The agent, between the turn that built it and the one it is let go of
    /// after.
    up: Mutex<Option<Up>>,
    /// What the agent holds the teammate's computer under.
    holder: Mutex<Holder>,
    /// The session the thread's link keeps for an ACP child to reopen.
    saved: Mutex<Option<AgentBinding>>,
    /// Where the thread is in its life: the one place that says whether a
    /// turn runs, a firing is in flight, the job ended itself, was stopped or
    /// is closed.
    life: Mutex<Life>,
    overruns: Mutex<Overruns>,
    /// When anyone last spoke in the thread, for the sweep.
    last_used: Mutex<i64>,
}

/// A job thread's life while the room holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Life {
    /// No turn is claimed; the thread waits for a line.
    Idle,
    /// The queue is running a turn. `firing_since` is when the firing in
    /// flight began (none for the person's line, and between turns).
    /// `halted`: the person stopped the turn in flight and the job goes on:
    /// the turn posts no report, and its thread says it was stopped.
    Turn {
        firing_since: Option<i64>,
        halted: bool,
    },
    /// The job ended itself on its goal and its thread is already closed with
    /// the report; the turn in flight finishes, posts nothing, and lets go.
    Ending { halted: bool },
    /// The person cancelled the job: nothing more of the turn in flight is
    /// written, and no line is taken.
    Stopped,
    /// The job's last firing is over, or its end is written: the thread is
    /// closed and kept to read.
    Closed,
}

impl Life {
    /// A line was claimed: the queue runs.
    fn claim(&mut self) {
        if *self == Life::Idle {
            *self = Life::Turn {
                firing_since: None,
                halted: false,
            };
        }
    }

    /// A turn begins; a firing is in flight from here.
    fn begin(&mut self, firing: bool, now: i64) {
        self.claim();
        if let Life::Turn { firing_since, .. } = self
            && firing
        {
            *firing_since = Some(now);
        }
    }

    /// The firing in flight is over, or never started.
    fn firing_over(&mut self) {
        if let Life::Turn { firing_since, .. } = self {
            *firing_since = None;
        }
    }

    fn firing_since(&self) -> Option<i64> {
        match self {
            Life::Turn { firing_since, .. } => *firing_since,
            _ => None,
        }
    }

    /// Stops the turn in flight, if there is one; the job goes on.
    fn halt(&mut self) -> bool {
        match self {
            Life::Turn { halted, .. } | Life::Ending { halted } => {
                *halted = true;
                true
            }
            _ => false,
        }
    }

    fn halted(&self) -> bool {
        matches!(
            self,
            Life::Turn { halted: true, .. } | Life::Ending { halted: true }
        )
    }

    /// Whether the turn was stopped, forgetting it.
    fn take_halted(&mut self) -> bool {
        let was = self.halted();
        if let Life::Turn { halted, .. } | Life::Ending { halted } = self {
            *halted = false;
        }
        was
    }

    /// The job ended itself in the turn in flight.
    fn end_self(&mut self) -> bool {
        if let Life::Turn { halted, .. } = *self {
            *self = Life::Ending { halted };
            return true;
        }
        false
    }

    fn stop(&mut self) {
        if *self != Life::Closed {
            *self = Life::Stopped;
        }
    }

    /// The queue is at rest. A stop that landed after the last turn's end has
    /// no turn to stop.
    fn rest(&mut self) {
        if matches!(self, Life::Turn { .. }) {
            *self = Life::Idle;
        }
    }

    /// Closes the thread's life, and says whether its link was already
    /// closed by the end that came before.
    fn close(&mut self) -> bool {
        let closed = self.shut();
        *self = Life::Closed;
        closed
    }

    /// The thread's link is closed, or being closed: nothing may reopen it.
    fn shut(&self) -> bool {
        matches!(self, Life::Ending { .. } | Life::Stopped | Life::Closed)
    }
}

struct Up {
    driver: Arc<dyn Driver>,
    lease: CapabilityLease,
    /// How far the agent's tools reach, as its view was narrowed.
    reach: Reach,
    backend_id: String,
    /// The agent's own id for this conversation, as the driver reports it.
    reported: Option<String>,
}

/// Firings skipped in a row, and whether the person was told.
#[derive(Default)]
struct Overruns {
    skipped: u32,
    told: bool,
}

/// One line for a job's agent.
pub(super) struct JobLine {
    line: Line,
    /// The firing this line is, when it is one rather than the person's.
    firing: Option<ScheduledRun>,
    /// This firing is the job's last: it ends after it.
    last: bool,
}

/// What a job's turn keeps from its door to its end.
pub(super) struct JobTurn {
    line: Option<Line>,
    offered: Vec<String>,
    inline: Option<String>,
    firing: Option<ScheduledRun>,
    last: bool,
    /// The job as its posts are stamped.
    run: ScheduledRun,
    /// The colleague's question this turn answers.
    request: Option<String>,
    /// When the turn began, milliseconds since the epoch.
    began: i64,
}

impl LiveJob {
    fn thread(&self) -> ThreadId {
        ThreadId::job(&self.job_id)
    }

    fn say(&self, room: &Room, event: &impl serde::Serialize) {
        room.threads()
            .write(&self.thread(), &self.persona_id, event);
    }

    fn notice(&self, room: &Room, level: NoticeLevel, text: String) {
        self.say(
            room,
            &TranscriptEvent::Notice {
                id: new_id(),
                ts: now_ms(),
                level,
                text,
            },
        );
    }

    /// Lets go of the agent and parks the thread, unless a line already waits
    /// for it, or it waits on the person: a helper's question outlasts the
    /// turn, and would go with the agent. Then the agent stays, for that line
    /// or until the sweep finds the thread idle.
    fn let_go(&self, room: &Room) {
        let asking = lock(&self.up).as_ref().is_some_and(|up| up.driver.asking());
        if lock(&self.turns).waiting.is_empty() && !asking {
            self.release(room);
        }
    }

    /// The sweep's let-go: the agent goes only if no turn is claimed and no
    /// line waits, decided under the lock a claim takes, so a turn that has
    /// just begun keeps the agent it runs on.
    fn let_go_idle(&self, room: &Room) {
        let turns = lock(&self.turns);
        let asking = lock(&self.up).as_ref().is_some_and(|up| up.driver.asking());
        if turns.running || !turns.waiting.is_empty() || asking {
            return;
        }
        let dropped = self.drop_agent(room);
        drop(turns);
        if dropped {
            self.mark(room, ThreadState::Parked, None);
        }
    }

    #[cfg(test)]
    pub(super) fn has_agent(&self) -> bool {
        lock(&self.up).is_some()
    }

    /// Writes the thread's link, unless the thread is closed or closing: a
    /// late step of a finishing turn cannot reopen it.
    fn mark(&self, room: &Room, state: ThreadState, outcome: Option<String>) {
        let life = lock(&self.life);
        if !life.shut() {
            room.mark_job(self, state, outcome);
        }
    }

    /// Lets go of the agent and parks the thread whatever waits: a line still
    /// waiting gets an agent of its own, under the authority there is then.
    fn release(&self, room: &Room) {
        if self.drop_agent(room) {
            self.mark(room, ThreadState::Parked, None);
        }
    }

    /// Stops the agent, its processes and its lease, if there is one.
    fn drop_agent(&self, room: &Room) -> bool {
        let Some(up) = lock(&self.up).take() else {
            return false;
        };
        up.lease.revoke();
        up.driver.invalidate();
        room.let_go_of_computer(&self.persona_id, &lock(&self.holder));
        true
    }

    /// A delivery's turn has begun: it is read, and is not handed over again.
    fn heard(&self, room: &Room, id: &str) {
        let Some(event) = room
            .log
            .load(&StreamId::Job(self.job_id.clone()))
            .into_iter()
            .rev()
            .find(|event| event["id"] == id)
            .and_then(|event| serde_json::from_value::<TranscriptEvent>(event).ok())
        else {
            return;
        };
        self.say(room, &super::peers::stamped(event, Receipt::Read));
    }

    /// Drops what waits behind the turn in flight: a colleague's question
    /// among it fails to its asker.
    fn drop_waiting(&self, room: &Room) {
        let dropped: Vec<Line> = lock(&self.turns)
            .waiting
            .drain(..)
            .map(|line| line.line)
            .collect();
        room.fail_dropped_lines(&self.persona_id, dropped);
    }

    /// Stops the turn in flight and drops what waited behind it.
    fn interrupt(&self, room: &Room) {
        self.drop_waiting(room);
        if let Some(up) = lock(&self.up).as_ref() {
            up.driver.cancel();
        }
    }

    /// The session a later agent reopens: the one this agent reported, once
    /// a turn has committed on it, when it is a child that can reopen one.
    fn remember_session(&self, room: &Room, driven: &Driven) {
        let next = {
            let up = lock(&self.up);
            let Some(up) = up.as_ref() else {
                return;
            };
            let broken =
                !up.driver.checkpoint_valid() || driven.stop_reason.as_deref() == Some("failed");
            up.reported
                .clone()
                .filter(|_| !broken && up.backend_id != HOTLINE_BACKEND_ID)
                .map(|session_id| AgentBinding {
                    backend_id: up.backend_id.clone(),
                    session_id,
                })
        };
        let changed = {
            let mut saved = lock(&self.saved);
            let changed = *saved != next;
            *saved = next;
            changed
        };
        if changed {
            self.mark(room, ThreadState::Live, None);
        }
    }

    /// Posts `text` to the chat as the job's, or says on the thread why it
    /// could not be.
    fn post_as_job(&self, room: &Room, run: &ScheduledRun, text: &str) {
        let posted = room.post(
            &self.persona_id,
            &self.thread(),
            Post {
                scheduled: Some(run.clone()),
                ..Post::words(&crate::driver::clip(text, POST_CHARS))
            },
        );
        if let Err(error) = posted {
            self.notice(room, NoticeLevel::Warn, error);
        }
    }

    /// After a firing: a child that never listed Hotline's tools on its
    /// endpoint and never called one gets one line on the thread saying
    /// what was seen. One that never connected at all could not have used
    /// them, and the job's next run opens a new session rather than
    /// reopening this one; one that connected keeps its session. A child that listed them, or called one without listing, had
    /// them, whatever the run used; a child that came up failed says why on
    /// its own turn. The firing is not run again: what it did outside could
    /// be done twice.
    fn say_if_without_tools(&self, room: &Room, runs_again: bool) {
        let Some(driver) = lock(&self.up).as_ref().map(|up| up.driver.clone()) else {
            return;
        };
        let seen = driver.hotline_tools_seen();
        if seen.had_tools() || driver.startup_failure().is_some() {
            return;
        }
        if seen.connected {
            // A harness may keep the tools it listed in an earlier run and
            // call one only when its model needs it, so this says what was
            // seen and no more, and keeps the session: a new one would not
            // change how that harness behaves.
            self.notice(
                room,
                NoticeLevel::Info,
                "This run's agent connected to Hotline's tools but never listed or used them."
                    .to_string(),
            );
            return;
        }
        let never =
            "This run's agent never connected to Hotline's tools, so it could not use them.";
        let said = if runs_again {
            format!("{never} Its next run starts a new session.")
        } else {
            never.to_string()
        };
        self.notice(room, NoticeLevel::Info, said);
        // A stale address, or a reopened session that ignored the servers it
        // was handed, is what a new session can cure.
        *lock(&self.saved) = None;
        self.mark(room, ThreadState::Live, None);
    }

    /// What a loop that ran out of its count or date says came of it: its
    /// last turn's words, or where it stood when that turn was stopped.
    fn final_word(&self, room: &Room, driven: &Driven, halted: bool) -> Option<String> {
        if !halted && let Some(report) = report_of(driven) {
            return Some(report);
        }
        last_note(&room.log.load(&StreamId::Job(self.job_id.clone())))
            .map(|note| format!("Done. Where it stood: {note}"))
    }
}

impl Occupant for LiveJob {
    type Line = JobLine;
    type Held = JobTurn;

    fn queue(&self) -> &Mutex<Turns<JobLine>> {
        &self.turns
    }

    fn persona_id(&self) -> &str {
        &self.persona_id
    }

    fn thread(&self) -> ThreadId {
        ThreadId::job(&self.job_id)
    }

    fn holder(&self) -> Holder {
        lock(&self.holder).clone()
    }

    fn answering(self: &Arc<Self>, room: &Room) -> bool {
        !matches!(*lock(&self.life), Life::Stopped | Life::Closed)
            && room.persona(&self.persona_id).is_ok()
    }

    async fn begin(self: &Arc<Self>, room: &Arc<Room>, mut line: JobLine) -> Begin<JobTurn> {
        let Some(job) = room::all_jobs(&room.log)
            .into_iter()
            .find(|job| job.id == self.job_id)
        else {
            return Begin::Stop;
        };
        // A firing's authority travels with it: a grant revoked while it
        // waited stops it here.
        if let Some(firing) = &line.firing
            && !schedule::scheduled_run_allowed(&room.log, &self.persona_id, firing)
        {
            return Begin::Skip;
        }
        // A line that only woke it for its inbox is spent once a turn before
        // it has heard what woke it: no agent is built for nothing.
        let thread = Occupant::thread(&**self);
        if line.line.wake
            && room.unoffered(&self.persona_id, &thread).is_empty()
            && !room.sent_news(&self.persona_id, &thread)
        {
            return Begin::Skip;
        }
        // A firing is running from here, its agent's start included: the
        // next one due meanwhile is skipped, not queued behind it.
        let now = now_ms();
        *lock(&self.last_used) = now;
        lock(&self.life).begin(line.firing.is_some(), now);
        if line.firing.is_some() {
            lock(&self.overruns).skipped = 0;
        }
        let stale = lock(&self.up)
            .as_ref()
            .is_some_and(|up| !up.lease.is_current());
        if stale {
            self.release(room);
        }
        if lock(&self.up).is_none() {
            self.mark(room, ThreadState::Live, None);
            match room.job_agent(self, &job).await {
                Ok(up) => *lock(&self.up) = Some(up),
                Err(error) => {
                    lock(&self.life).firing_over();
                    self.notice(
                        room,
                        NoticeLevel::Error,
                        format!("This job could not start its agent: {error}"),
                    );
                    if line.line.wake {
                        room.defer_inbox_start(
                            &self.persona_id,
                            &room.unoffered(&self.persona_id, &thread),
                            &error,
                        );
                    }
                    self.mark(room, ThreadState::Parked, None);
                    return Begin::Skip;
                }
            }
        }
        // A colleague's question is answered only while its request still
        // runs: one stopped while it waited here is never taken up.
        let request = line.line.request.as_ref().map(|line| line.request.clone());
        if let Some(request) = &request
            && let Err(error) = room.begin_request(request)
        {
            eprintln!("question not taken up: {error}");
            return Begin::Skip;
        }
        if let Some(id) = &line.line.delivery {
            self.heard(room, id);
        }
        // The job's parent thread, what other threads left the teammate about
        // this job, and the replies that came back to its run, open the line:
        // a job hears nothing of the rest.
        let asides = room.hear_asides(&self.persona_id, &thread);
        let inbox = room.inbox_told(&self.persona_id, &thread, false, line.line.wake);
        if let Some(index) = room.thread_index(
            &self.persona_id,
            &thread,
            &asides,
            inbox.text.as_deref(),
            None,
        ) {
            line.line.text = format!("{index}\n\n{}", line.line.text);
        }
        Begin::Go(JobTurn {
            line: Some(line.line),
            offered: inbox.offered,
            inline: inbox.inline,
            firing: line.firing,
            last: line.last,
            run: run_of(&job),
            request,
            began: now,
        })
    }

    async fn turn(self: &Arc<Self>, room: &Arc<Room>, held: &mut JobTurn) -> Driven {
        let thread = Occupant::thread(&**self);
        let line = held.line.take().expect("a turn is taken once");
        // Stopped while its agent was starting: there is nothing to drive.
        if lock(&self.life).halted() {
            return Driven::default();
        }
        let (driver, reach) = lock(&self.up)
            .as_ref()
            .map(|up| (up.driver.clone(), up.reach))
            .expect("a job's turn runs once its agent is up");
        room.threads()
            .turn(
                Seat {
                    work_for: crate::session::ownership::WorkFor::Person,
                    capability: None,
                    thread: &thread,
                    persona_id: &self.persona_id,
                    driver: driver.as_ref(),
                    steer: None,
                },
                line,
                reach,
                None,
                Some(held.run.clone()),
                || *lock(&self.life) != Life::Stopped,
            )
            .await
    }

    fn end(self: &Arc<Self>, room: &Arc<Room>, held: JobTurn, driven: Driven) -> Then {
        *lock(&self.last_used) = now_ms();
        room.settle_inbox_offer(
            &self.persona_id,
            &held.offered,
            held.inline.as_deref(),
            &driven,
            lock(&self.life).halted().then_some(Cut::Stop),
        );
        lock(&self.life).firing_over();
        if let Some(request) = &held.request {
            // The person's cancel of a job's turn is their Stop.
            let halted = lock(&self.life).halted();
            room.finish_request(request, &driven, halted.then_some(Cut::Stop));
        }
        // A card the turn left open is a button nobody is behind.
        room.threads()
            .expire_asked(&Occupant::thread(&**self), &self.persona_id, &driven.asked);
        if *lock(&self.life) == Life::Stopped {
            self.drop_agent(room);
            return Then::Stop;
        }
        self.remember_session(room, &driven);
        let done = matches!(*lock(&self.life), Life::Ending { .. });
        let job = room::all_jobs(&room.log)
            .into_iter()
            .find(|job| job.id == self.job_id);
        // The job ran out of its count or date with this turn, or while it
        // ran, or this turn is of its last run; a firing still waiting is its
        // last, and ends it instead.
        let ended = held.last
            || job
                .as_ref()
                .is_none_or(|job| job.ended_at.is_some() || job.final_firing.is_some());
        let firing_waits = lock(&self.turns)
            .waiting
            .iter()
            .any(|line| line.firing.is_some());
        let ran_out = !done && ended && !firing_waits;
        // A loop that ran out says what came of it, as an end the person or
        // the job made does; a one-shot's one report is its end. A run that
        // waited said it when its firing's turn ended.
        let closing = ran_out && held.run.kind == ScheduleKind::Loop;
        let waited = job.as_ref().is_some_and(|job| job.awaiting.is_some());
        let halted = lock(&self.life).take_halted();
        // A last run that sent a colleague something still waiting on its
        // reply is not over: it waits for it (`job_thread/waiting.rs`),
        // unless the person stopped it.
        let awaits = match &job {
            Some(job) if ran_out && !halted => room.run_awaits(job, now_ms()),
            _ => Vec::new(),
        };
        if halted {
            let said = if ran_out {
                "Stopped. That was the job's last run, so it has ended."
            } else {
                "Stopped. The job keeps its schedule and runs again at its next time."
            };
            self.notice(room, NoticeLevel::Info, said.to_string());
        }
        if held.firing.is_some() && !(halted && now_ms() - held.began < STOPPED_SOON) {
            self.say_if_without_tools(room, !(done || ran_out) || !awaits.is_empty());
        }
        if let Some(firing) = &held.firing
            && !done
            && !halted
            && !closing
            && !driven.posted
            && firing.quiet != Some(true)
            && let Some(report) = report_of(&driven)
        {
            self.post_as_job(room, firing, &report);
        }
        if !awaits.is_empty() {
            if closing
                && !waited
                && let Some(final_word) = self.final_word(room, &driven, halted)
            {
                self.post_as_job(room, &held.run, &final_word);
            }
            room.wait_for_replies(self, &awaits);
            return Then::Next;
        }
        if done || ran_out {
            // Its last firing is over, or it ended itself: nothing more is
            // taken, and the thread is kept to read.
            let final_word = closing
                .then(|| self.final_word(room, &driven, halted))
                .flatten();
            if let Some(final_word) = final_word.as_ref().filter(|_| !waited) {
                self.post_as_job(room, &held.run, final_word);
            }
            self.drop_waiting(room);
            room.end_final_firing(&self.job_id);
            room.close_job(self, End::Done, final_word);
            return Then::Stop;
        }
        if held.firing.is_some() {
            self.let_go(room);
        }
        Then::Next
    }

    fn rest(self: &Arc<Self>, room: &Arc<Room>) {
        lock(&self.turns).running = false;
        lock(&self.life).rest();
        // A last firing that never became a turn (skipped, or its agent did
        // not start) is over too, unless its run waits on a reply.
        room.last_run_rested(&self.job_id);
        let _ = room.info_changes.send(room.info(&self.persona_id));
    }
}

/// What a firing came to, for a job that reports every firing: its last
/// words, or the failure it ended on.
fn report_of(driven: &Driven) -> Option<String> {
    let words = if driven.last_words.is_empty() {
        &driven.replies
    } else {
        &driven.last_words
    };
    let said = words.join("\n\n").trim().to_string();
    if !said.is_empty() {
        return Some(said);
    }
    driven
        .failure
        .as_ref()
        .map(|failure| format!("This run failed: {failure}"))
}

/// One turn of a job's thread, as the next firing is told of it.
struct Turned {
    ts: i64,
    /// What the person said, when the person started it.
    asked: Option<String>,
    /// What the job said after its last tool call: its note.
    said: String,
}

/// The turns of a job's thread that came to something, oldest first.
fn turns_of(events: &[Value]) -> Vec<Turned> {
    let mut turns: Vec<Turned> = Vec::new();
    for event in events {
        let text = event["text"].as_str().unwrap_or_default();
        match event["kind"].as_str() {
            Some("user") => turns.push(Turned {
                ts: event["ts"].as_i64().unwrap_or_default(),
                asked: event.get("scheduled").is_none().then(|| text.to_string()),
                said: String::new(),
            }),
            // What it said before a tool call was on the way, not the note.
            Some("tool") => {
                if let Some(turn) = turns.last_mut() {
                    turn.said.clear();
                }
            }
            Some("agent") => {
                if let Some(turn) = turns.last_mut() {
                    if !turn.said.is_empty() {
                        turn.said.push_str("\n\n");
                    }
                    turn.said.push_str(text.trim());
                }
            }
            _ => {}
        }
    }
    turns.retain(|turn| !turn.said.trim().is_empty());
    turns
}

/// What the job said at the end of its latest turn: its running note.
fn last_note(events: &[Value]) -> Option<String> {
    turns_of(events)
        .pop()
        .map(|turn| crate::driver::clip(&turn.said, NOTE_CHARS))
}

/// Where the job stands, from its own thread: its running note, and its few
/// turns before that. None before its first turn.
fn standing(events: &[Value]) -> Option<String> {
    let turns = turns_of(events);
    let (latest, before) = turns.split_last()?;
    let mut standing = format!(
        "Where this job stood after its last turn, in your own words:\n{}",
        crate::driver::clip(&latest.said, NOTE_CHARS)
    );
    let earlier = &before[before.len().saturating_sub(EARLIER_TURNS)..];
    if !earlier.is_empty() {
        standing.push_str("\n\nIts turns before that, oldest first:");
        for turn in earlier {
            let what = match &turn.asked {
                Some(asked) => format!(
                    "the person said \"{}\"",
                    crate::driver::clip(asked, EARLIER_CHARS)
                ),
                None => "a firing".to_string(),
            };
            let _ = write!(
                standing,
                "\n- {} · {what}: {}",
                clock(turn.ts),
                crate::driver::clip(&turn.said, EARLIER_CHARS)
            );
        }
    }
    Some(standing)
}

/// A moment as a firing line names it: `Mon 14:05`.
fn clock(ts: i64) -> String {
    Local
        .timestamp_millis_opt(ts)
        .single()
        .map(|at| at.format("%a %H:%M").to_string())
        .unwrap_or_default()
}

/// What the job's agent hears when it fires: what woke it and the task, the
/// goal it ends on, that Hotline repeats a loop by itself or that this is
/// its last firing, and where it stood. A quiet firing says `quiet` and asks
/// nothing of it: the preamble says what that means. The last firing is not
/// asked to end the job, which ends after it anyway; a loop's last is told
/// its words are the job's final post.
pub(super) fn firing_text(
    job: &ScheduledJob,
    run: &ScheduledRun,
    last: bool,
    standing: Option<String>,
) -> String {
    let waking = match run.kind {
        ScheduleKind::Loop => "loop",
        ScheduleKind::Schedule => "scheduled",
    };
    let mut text = if run.quiet == Some(true) {
        format!("quiet {waking} · {}", job.prompt)
    } else {
        format!("{waking} · {}", job.prompt)
    };
    if let Some(goal) = &job.goal {
        let _ = write!(text, "\n\nThe job's goal: {goal}.");
        if !last {
            text.push_str(" Once it is met, end the job with `cancel_schedule` and a `report`.");
        }
    }
    if !last && let Some(repeats) = repeats(job) {
        let _ = write!(
            text,
            "\n\nHotline runs this job again by itself until it ends ({repeats}): nothing needs scheduling or re-arming."
        );
    }
    if last {
        text.push_str(match run.kind {
            ScheduleKind::Loop => "\n\nThis is the job's last run: it ends after this turn, or once the replies to what it sends a colleague have come back here, so do not end it with `cancel_schedule`. End your turn with what came of the job across its runs:.",
            ScheduleKind::Schedule => "\n\nThis is the job's only run: it ends after this turn, or once the replies to what it sends a colleague have come back here, so do not end it with `cancel_schedule`.",
        });
    }
    let opening = super::returns::opening(
        super::returns::Starter::Job {
            quiet: run.quiet == Some(true),
            final_run: last && run.kind == ScheduleKind::Loop,
        },
        &crate::session::ownership::WorkFor::Person,
        false,
    );
    let _ = write!(text, "\n\n{opening}");
    if let Some(standing) = standing {
        text.push_str("\n\n");
        text.push_str(&standing);
    }
    text
}

/// When a loop repeats, as its firing says it: `Weekdays at 09:00`, `Every
/// 15m`. None for a one-shot.
fn repeats(job: &ScheduledJob) -> Option<String> {
    if job.kind != ScheduleKind::Loop {
        return None;
    }
    Some(match &job.calendar {
        Some(calendar) => schedule::calendar::describe(calendar),
        None => format!("Every {}", spoken(job.every.unwrap_or(MIN_LOOP))),
    })
}

/// An interval that fits work which takes `took` milliseconds: half as long
/// again, at least twice the one it had, in whole minutes.
fn suggested_every(took: i64, every: i64) -> i64 {
    let wanted = (took.saturating_mul(3) / 2).max(every.saturating_mul(2));
    let minutes = (wanted + 59_999) / 60_000;
    (minutes * 60_000).clamp(MIN_LOOP, MAX_SUGGESTED)
}

/// What a job's thread says of a firing it skipped at `at`: how long the one
/// before had been running, or that it was still waiting its turn, and, for
/// a loop on an interval, the interval that `fits`. A calendar loop's times
/// are the person's, so none is suggested.
fn skipped_text(at: &str, took: Option<i64>, fits: Option<&str>) -> String {
    let before = match took {
        Some(took) => format!("was still going after {}", spoken(took)),
        None => "was still waiting its turn".to_string(),
    };
    match fits {
        Some(fits) => format!(
            "Skipped the {at} run: the one before it {before}. Every {fits} would fit the time this takes."
        ),
        None => format!("Skipped the {at} run: the one before it {before}."),
    }
}

/// A span as a person says it: `45s`, `45m`, `2h`, `1h 30m`. It says what has
/// passed, so a part that has not passed in whole is left out: a minute and a
/// second is `1m`.
fn spoken(ms: i64) -> String {
    let seconds = ms / 1_000;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    match (minutes / 60, minutes % 60) {
        (hours, 0) => format!("{hours}h"),
        (hours, rest) => format!("{hours}h {rest}m"),
    }
}

impl Room {
    /// The job's thread as the room holds it, made the first time it is
    /// needed.
    fn live_job(&self, job: &ScheduledJob) -> Arc<LiveJob> {
        let mut held = lock(&self.job_threads);
        held.entry(job.id.clone())
            .or_insert_with(|| {
                let thread = ThreadId::job(&job.id);
                Arc::new(LiveJob {
                    job_id: job.id.clone(),
                    persona_id: job.persona_id.clone(),
                    turns: Mutex::new(Turns {
                        waiting: VecDeque::new(),
                        running: false,
                    }),
                    up: Mutex::new(None),
                    holder: Mutex::new(Holder::new(
                        super::agent::lease_key(&thread),
                        schedule::entry(job.clone()).name,
                    )),
                    saved: Mutex::new(self.link_of(&thread).and_then(|link| link.binding)),
                    life: Mutex::new(Life::Idle),
                    overruns: Mutex::new(Overruns::default()),
                    last_used: Mutex::new(now_ms()),
                })
            })
            .clone()
    }

    /// The agent for a job's turn: a clone of the home agent, built under the
    /// job kind's policy on a child of the teammate's authority, revoked when
    /// the agent is let go of.
    async fn job_agent(self: &Arc<Self>, live: &LiveJob, job: &ScheduledJob) -> Result<Up, String> {
        let persona = clone_of(
            self.with_received(self.persona(&job.persona_id)?),
            &self.info(&job.persona_id),
            job.without.as_deref().unwrap_or_default(),
        );
        let lease = lease_of(ThreadKind::Job, &self.capability_lease(&job.persona_id));
        lease.check()?;
        let mut agent = self
            .thread_agent(Opening {
                thread: ThreadId::job(&job.id),
                persona,
                title: schedule::entry(job.clone()).name,
                opener: None,
                lease: lease.clone(),
                heard_from: None,
            })
            .await?;
        agent.keep();
        // The subagents its harness starts are the teammate's runs, as the
        // main conversation's and its other threads' are.
        if let Some(reports) = agent.driver.subscribe_subagents() {
            self.watch_subagents(job.persona_id.clone(), ThreadId::job(&job.id), reports);
        }
        if let Some(rows) = agent.driver.subscribe_asides() {
            let lease = lease.clone();
            self.watch_thread_cards(
                job.persona_id.clone(),
                ThreadId::job(&job.id),
                rows,
                move || lease.is_current(),
            );
        }
        *lock(&live.holder) = agent.holder.clone();
        Ok(Up {
            driver: agent.driver.clone(),
            lease,
            reach: agent.view.reach.unwrap_or_default(),
            backend_id: agent.view.backend_id.clone(),
            reported: agent.reported.clone(),
        })
    }

    /// Hands a firing of `job` to its thread, or skips it while the firing
    /// before is still running, and says whether it ran. The firing's prompt
    /// is written to the thread as it is, stamped with the job; the agent
    /// hears it framed, with where the job stood.
    pub(super) fn fire_job(self: &Arc<Self>, job: &ScheduledJob) -> Result<bool, String> {
        let live = self.live_job(job);
        let run = run_of(job);
        let now = now_ms();
        let busy_since = lock(&live.life).firing_since();
        let firing_waits = lock(&live.turns)
            .waiting
            .iter()
            .any(|line| line.firing.is_some());
        if busy_since.is_some() || firing_waits {
            self.skip_firing(&live, job, &run, busy_since.map(|since| now - since));
            return Ok(false);
        }
        let standing = standing(&self.log.load(&StreamId::Job(job.id.clone())));
        let last = schedule::fires_last(job, now);
        live.say(
            self,
            &TranscriptEvent::User {
                handoff_thread: None,
                id: new_id(),
                ts: now,
                text: job.prompt.clone(),
                attachments: None,
                reactions: None,
                reply_to: None,
                about_item: None,
                scheduled: Some(run.clone()),
                ring: None,
                receipt: None,
                client: None,
                client_desk: None,
            },
        );
        // The run before is over: what came back to it and was never heard
        // is the main conversation's now.
        self.inbox_left_job(&job.persona_id);
        self.queue_job(
            &live,
            JobLine {
                line: Line {
                    call_inbox: false,
                    return_for: None,
                    said: None,
                    voice: None,
                    text: timed(now, &firing_text(job, &run, last, standing)),
                    attachments: Vec::new(),
                    request: None,
                    from: None,
                    delivery: None,
                    wake: false,
                    steer: false,
                },
                firing: Some(run),
                last,
            },
        )
        .map(|()| true)
    }

    /// A firing due while the one before is still running: said on the
    /// thread with an interval that fits, and told to the person once when
    /// it keeps happening.
    fn skip_firing(
        &self,
        live: &LiveJob,
        job: &ScheduledJob,
        run: &ScheduledRun,
        took: Option<i64>,
    ) {
        let every = job.every.unwrap_or(MIN_LOOP);
        let fits = job
            .calendar
            .is_none()
            .then(|| spoken(suggested_every(took.unwrap_or(every), every)));
        live.notice(
            self,
            NoticeLevel::Warn,
            skipped_text(&clock(now_ms()), took, fits.as_deref()),
        );
        let tell = {
            let mut overruns = lock(&live.overruns);
            overruns.skipped += 1;
            let tell = overruns.skipped >= OVERRUNS_TO_TELL && !overruns.told;
            overruns.told |= tell;
            tell
        };
        if tell {
            let said = match &fits {
                Some(fits) => format!(
                    "\"{}\" keeps running past its {}: each run takes longer than that, so I have been skipping runs. Every {fits} would fit; ask me to change it.",
                    run.name,
                    spoken(every)
                ),
                None => format!(
                    "\"{}\" keeps running into its next time, so I have been skipping runs; ask me to change when it runs.",
                    run.name
                ),
            };
            if let Err(error) = self.post(
                &job.persona_id,
                &ThreadId::job(&job.id),
                Post {
                    scheduled: Some(run.clone()),
                    ..Post::words(&said)
                },
            ) {
                eprintln!("a job's overrun could not be told: {error}");
            }
        }
    }

    /// Hands a line to the job's agent now, or behind the turn in flight.
    fn queue_job(self: &Arc<Self>, live: &Arc<LiveJob>, line: JobLine) -> Result<(), String> {
        let Some(queued) = lock(&live.turns).claim(line) else {
            return Ok(());
        };
        lock(&live.life).claim();
        let working = match self.lease() {
            Ok(working) => working,
            Err(error) => {
                lock(&live.turns).running = false;
                lock(&live.life).rest();
                return Err(error);
            }
        };
        let _ = self.info_changes.send(self.info(&live.persona_id));
        let room = self.clone();
        let live = live.clone();
        tokio::spawn(async move {
            let _working = working;
            room.run_queue(live, queued).await;
        });
        Ok(())
    }

    /// The person says something in a job's thread: a turn like a firing's,
    /// on the same agent. An agent the job let go of is built afresh, and is
    /// told where the job stands.
    pub async fn prompt_job(
        self: &Arc<Self>,
        job_id: &str,
        text: &str,
        attachments: Option<Vec<Attachment>>,
    ) -> Result<(), String> {
        let _working = self.working()?;
        let job = room::all_jobs(&self.log)
            .into_iter()
            .find(|job| job.id == job_id)
            .ok_or_else(|| "There is no such job.".to_string())?;
        if job.ended_at.is_some() {
            return Err("This job has ended. Its thread is kept to read.".to_string());
        }
        self.capability_lease(&job.persona_id).check()?;
        self.heard_from_person(&job.persona_id);
        let live = self.live_job(&job);
        let fresh = lock(&live.up).is_none();
        let standing = fresh
            .then(|| standing(&self.log.load(&StreamId::Job(job.id.clone()))))
            .flatten();
        let ts = now_ms();
        let client = crate::wire::commands::prompt_client();
        *lock(&live.last_used) = ts;
        live.say(
            self,
            &TranscriptEvent::User {
                handoff_thread: None,
                id: new_id(),
                ts,
                text: text.to_string(),
                attachments: attachments.clone(),
                reactions: None,
                reply_to: None,
                about_item: None,
                scheduled: None,
                ring: None,
                receipt: None,
                client: client.as_ref().map(|c| c.app),
                client_desk: client.as_ref().and_then(|c| c.desk.clone()),
            },
        );
        let heard = match standing {
            Some(standing) => format!("({standing})\n\n{text}"),
            None => text.to_string(),
        };
        self.queue_job(
            &live,
            JobLine {
                line: Line {
                    call_inbox: false,
                    return_for: None,
                    said: None,
                    voice: None,
                    text: timed_from(ts, client.as_ref(), &heard),
                    attachments: attachments.unwrap_or_default(),
                    request: None,
                    from: None,
                    delivery: None,
                    wake: false,
                    steer: false,
                },
                firing: None,
                last: false,
            },
        )
    }

    /// Whether the job's thread has no turn claimed or waiting.
    pub(super) fn job_at_rest(&self, job_id: &str) -> bool {
        lock(&self.job_threads).get(job_id).is_none_or(|live| {
            let turns = lock(&live.turns);
            !turns.running && turns.waiting.is_empty()
        })
    }

    /// Whether the run of a job that was going at `since` still is: the job
    /// lives, and no firing of it has begun since. A reply to an item a run
    /// sent is heard in the job while this holds (`inbox/heard.rs`); a turn
    /// the person or a reply starts in the job between two firings is the
    /// earlier run's, and a job's last run lives on while it waits on a
    /// reply (`job_thread/waiting.rs`).
    pub(in crate::session) fn job_run_open(&self, job_id: &str, since: i64) -> bool {
        self.job_lives(job_id) && self.run_began(job_id).is_none_or(|began| began <= since)
    }

    /// Wakes a job's thread for replies that came into its run, when the
    /// thread is idle; one mid-turn hears them when its turn ends.
    pub(in crate::session) fn wake_job_for_inbox(self: &Arc<Self>, job_id: &str) {
        let Some(job) = room::all_jobs(&self.log)
            .into_iter()
            .find(|job| job.id == job_id && job.ended_at.is_none())
        else {
            return;
        };
        let live = self.live_job(&job);
        if lock(&live.life).shut() || lock(&live.turns).running {
            return;
        }
        let text = if job.final_firing.is_some() {
            format!("{INBOX_WAKE_LINE} {LAST_RUN_WAKE_LINE}")
        } else {
            INBOX_WAKE_LINE.to_string()
        };
        let line = JobLine {
            line: Line {
                call_inbox: false,
                return_for: None,
                said: None,
                voice: None,
                text: timed(now_ms(), &text),
                attachments: Vec::new(),
                request: None,
                from: None,
                delivery: None,
                wake: true,
                steer: false,
            },
            firing: None,
            last: false,
        };
        if let Err(error) = self.queue_job(&live, line) {
            eprintln!("a job could not be woken for its inbox: {error}");
        }
    }

    /// Whether a job is still on the room stream and has not ended: what it
    /// asked can still come back to its thread.
    pub(super) fn job_lives(&self, job_id: &str) -> bool {
        room::all_jobs(&self.log)
            .iter()
            .any(|job| job.id == job_id && job.ended_at.is_none())
    }

    /// Something for the job (the person's answer to its card, a colleague's
    /// answer to its message or question to it): written to its thread and
    /// handed to its agent as a turn, as a line the person says there is.
    /// Handing the same delivery over twice hands it over once. `request` is
    /// the question its turn answers.
    pub(super) fn deliver_into_job(
        self: &Arc<Self>,
        job_id: &str,
        id: &str,
        cause: DeliveryCause,
        from: DeliveryFrom,
        text: String,
        request: Option<RequestLine>,
    ) -> Result<(), String> {
        let job = room::all_jobs(&self.log)
            .into_iter()
            .find(|job| job.id == job_id && job.ended_at.is_none())
            .ok_or_else(|| "This job has ended.".to_string())?;
        let live = self.live_job(&job);
        let existing = self
            .log
            .load(&StreamId::Job(job_id.to_string()))
            .into_iter()
            .find(|event| event["id"] == id);
        let queued = lock(&live.turns)
            .waiting
            .iter()
            .any(|waiting| waiting.line.delivery.as_deref() == Some(id));
        if queued
            || existing
                .as_ref()
                .is_some_and(|event| event["receipt"] == "read")
        {
            return Ok(());
        }
        let ts = existing
            .as_ref()
            .and_then(|event| event["ts"].as_i64())
            .unwrap_or_else(now_ms);
        let wire = super::peers::delivery_wire(&cause, &text);
        *lock(&live.last_used) = now_ms();
        if existing.is_none() {
            live.say(
                self,
                &TranscriptEvent::Delivery {
                    id: id.to_string(),
                    ts,
                    from: Some(from.clone()),
                    cause,
                    text,
                    receipt: Some(Receipt::Sent),
                },
            );
        }
        self.queue_job(
            &live,
            JobLine {
                line: Line {
                    call_inbox: false,
                    return_for: None,
                    said: None,
                    voice: None,
                    text: timed(ts, &wire),
                    attachments: Vec::new(),
                    request,
                    from: Some(from),
                    delivery: Some(id.to_string()),
                    wake: false,
                    steer: false,
                },
                firing: None,
                last: false,
            },
        )
    }

    /// What came back to a job and was written to its thread, but whose turn
    /// had not begun when the last process stopped: the queue it waited in
    /// died with that process, so it is handed over again, once. A job that
    /// has ended since can hear nothing more, so what it was owed goes to its
    /// teammate's DM instead.
    /// Held after a restore of a file this desk did not make
    /// (`session/restored.rs`).
    pub(super) async fn resume_job_deliveries(self: &Arc<Self>) {
        if self.held_after_restore() {
            return;
        }
        for job in room::all_jobs(&self.log) {
            let unread: Vec<(String, DeliveryCause, Option<DeliveryFrom>, String)> = self
                .log
                .load(&StreamId::Job(job.id.clone()))
                .into_iter()
                .filter(|event| event["kind"] == "delivery" && event["receipt"] != "read")
                .filter_map(|event| match serde_json::from_value(event) {
                    // The pair hands a question over again, with its request.
                    Ok(TranscriptEvent::Delivery {
                        cause: DeliveryCause::Question { .. },
                        ..
                    }) => None,
                    Ok(TranscriptEvent::Delivery {
                        id,
                        cause,
                        from,
                        text,
                        ..
                    }) => Some((id, cause, from, text)),
                    _ => None,
                })
                .collect();
            for (id, cause, from, text) in unread {
                let handed = match from {
                    Some(from) if job.ended_at.is_none() => {
                        self.deliver_into_job(&job.id, &id, cause, from, text, None)
                    }
                    _ => {
                        self.deliver_identified(&job.persona_id, &id, cause, text)
                            .await
                    }
                };
                if let Err(error) = handed {
                    eprintln!(
                        "[restart] what came back to job {} was not handed over: {error}",
                        job.id
                    );
                }
            }
        }
    }

    /// Whether a card raised in one of this teammate's jobs still waits on
    /// the person, for the roster row, as a live work thread's does
    /// (`side_cards_waiting`): what counts it there also lights the
    /// conversation's menu key and its Needs you row. A job that has ended
    /// counts while a card it raised is up, since a one-time job that asked
    /// and then ended is still waiting for that answer, which comes to the
    /// main conversation (`hand_over_answer`). No card lives longer than
    /// [`super::ASK_MAX_HOURS`], so a job that ended before that is not read.
    pub(in crate::session) fn job_cards_waiting(&self, persona_id: &str) -> bool {
        let since = now_ms() - i64::from(super::ASK_MAX_HOURS) * 60 * 60_000;
        room::jobs(&self.log.of_kinds(&StreamId::Room, &["schedule"]))
            .into_iter()
            .filter(|job| job.persona_id == persona_id && job.ended_at.is_none_or(|at| at >= since))
            .any(|job| {
                crate::store::previews::live::State::of(
                    &self.log.of_kinds(&StreamId::Job(job.id), JOB_CARD_KINDS),
                )
                .thread_waiting()
            })
    }

    /// The human-action cards raised in this teammate's jobs, with the
    /// thread each is on.
    pub(super) fn cards_in_jobs(&self, persona_id: &str) -> Vec<(Value, ThreadId)> {
        room::all_jobs(&self.log)
            .into_iter()
            .filter(|job| job.persona_id == persona_id)
            .flat_map(|job| {
                let thread = ThreadId::job(&job.id);
                self.log
                    .load(&StreamId::Job(job.id))
                    .into_iter()
                    .filter(|event| {
                        matches!(
                            event["kind"].as_str(),
                            Some("human_action" | "credential_ask" | "cookie_ask")
                        )
                    })
                    .map(move |event| (event, thread.clone()))
            })
            .collect()
    }

    /// Answers a permission card raised inside a job's thread, and writes
    /// the card as decided.
    pub fn answer_job_permission(
        &self,
        job_id: &str,
        request_id: &str,
        option_id: &str,
    ) -> Result<(), String> {
        let live = lock(&self.job_threads).get(job_id).cloned();
        let answered = live.as_ref().is_some_and(|live| {
            lock(&live.up)
                .as_ref()
                .is_some_and(|up| up.driver.answer_permission(request_id, option_id))
        });
        let Some(live) = live.filter(|_| answered) else {
            return Err("That request is no longer waiting for an answer.".to_string());
        };
        let id = Value::from(format!("perm:{request_id}"));
        let card = self
            .log
            .load(&StreamId::Job(job_id.to_string()))
            .into_iter()
            .find(|event| event.get("id") == Some(&id))
            .and_then(|event| serde_json::from_value::<TranscriptEvent>(event).ok());
        if let Some(TranscriptEvent::Permission {
            id,
            request_id,
            title,
            options,
            from_item,
            ..
        }) = card
        {
            let decided_option_name = options
                .iter()
                .find(|option| option.option_id == option_id)
                .map(|option| option.name.clone());
            live.say(
                self,
                &TranscriptEvent::Permission {
                    teammate_ask: None,
                    from: None,
                    id,
                    ts: now_ms(),
                    request_id,
                    title,
                    options,
                    decision: Some(option_id.to_string()),
                    decided_option_name,
                    from_item,
                },
            );
        }
        Ok(())
    }

    /// Stops the turn in flight in a job's thread, a firing's or the
    /// person's, and drops what waited behind it, a colleague's question
    /// included, which fails to its asker. The job goes on firing: its next
    /// time is the one it already had. A last run waiting on a reply has no
    /// turn, and Stop ends it.
    pub fn cancel_job_turn(self: &Arc<Self>, job_id: &str) -> Result<(), String> {
        let live = lock(&self.job_threads)
            .get(job_id)
            .cloned()
            .filter(|live| lock(&live.life).halt());
        if let Some(live) = live {
            live.interrupt(self);
            return Ok(());
        }
        if self.stop_waiting_job(job_id) {
            return Ok(());
        }
        Err("That job has no turn running.".to_string())
    }

    /// The jobs of this teammate with a turn running, by id, for its roster
    /// row.
    pub fn working_jobs(&self, persona_id: &str) -> Vec<String> {
        lock(&self.job_threads)
            .values()
            .filter(|live| live.persona_id == persona_id && lock(&live.turns).running)
            .map(|live| live.job_id.clone())
            .collect()
    }

    /// A job has ended: the person cancelled it, or it met its goal and said
    /// what came of it in `report`. Its final post says so, and its thread is
    /// closed and kept. A job the person cancelled has its turn in flight
    /// stopped; one that ended itself finishes the turn it ended in.
    pub(super) fn job_ended(&self, job: &ScheduledJob, report: Option<&str>) {
        let thread = ThreadId::job(&job.id);
        let live = lock(&self.job_threads).get(&job.id).cloned();
        let ended = if report.is_some() {
            "Done"
        } else {
            "Cancelled"
        };
        let final_word = match report.map(str::trim).filter(|report| !report.is_empty()) {
            Some(report) => Some(report.to_string()),
            None => last_note(&self.log.load(&StreamId::Job(job.id.clone())))
                .map(|note| format!("{ended}. Where it stood: {note}")),
        };
        if let Some(text) = &final_word {
            let posted = self.post(
                &job.persona_id,
                &thread,
                Post {
                    scheduled: Some(run_of(job)),
                    ..Post::words(&crate::driver::clip(text, POST_CHARS))
                },
            );
            if let Err(error) = posted {
                eprintln!("a job's final post could not be written: {error}");
            }
        }
        let by = if report.is_some() {
            End::Agent
        } else {
            End::Person
        };
        match live {
            Some(live) if report.is_some() && lock(&live.life).end_self() => {
                // The turn that ended it lets go when it is over.
                live.drop_waiting(self);
                self.mark_job(&live, ThreadState::Closed(by), final_word);
            }
            Some(live) => {
                lock(&live.life).stop();
                live.interrupt(self);
                live.release(self);
                lock(&self.job_threads).remove(&job.id);
                self.mark_job(&live, ThreadState::Closed(by), final_word);
            }
            None => {
                if let Some(link) = self.link_of(&thread) {
                    self.mark_job_thread(
                        &job.id,
                        ThreadState::Closed(by),
                        final_word,
                        link.binding,
                    );
                }
            }
        }
    }

    /// A job whose last firing is over, or which ended itself, lets go of its
    /// agent and closes its thread with what came of it, unless the end
    /// already closed it.
    fn close_job(self: &Arc<Self>, live: &LiveJob, end: End, outcome: Option<String>) {
        let closed = lock(&live.life).close();
        live.release(self);
        lock(&self.job_threads).remove(&live.job_id);
        if !closed {
            self.mark_job(live, ThreadState::Closed(end), outcome);
        }
        // Its run is over: what came back to it and was never heard is the
        // main conversation's now.
        self.inbox_left_job(&live.persona_id);
    }

    /// The job's link, at the head of its own stream.
    fn mark_job(&self, live: &LiveJob, state: ThreadState, outcome: Option<String>) {
        let binding = lock(&live.saved).clone();
        self.mark_job_thread(&live.job_id, state, outcome, binding);
    }

    fn mark_job_thread(
        &self,
        job_id: &str,
        state: ThreadState,
        outcome: Option<String>,
        binding: Option<AgentBinding>,
    ) {
        let thread = ThreadId::job(job_id);
        let Some(job) = room::all_jobs(&self.log)
            .into_iter()
            .find(|job| job.id == job_id)
        else {
            return;
        };
        self.write_link(&Link {
            id: self.link_id(&thread),
            ts: job.created_at,
            thread,
            persona_id: Some(job.persona_id.clone()),
            title: schedule::entry(job).name,
            state,
            outcome: outcome.map(|outcome| crate::driver::clip(&outcome, OUTCOME_CHARS)),
            at: matches!(state, ThreadState::Closed(_)).then(now_ms),
            note: None,
            binding,
            elapsed_ms: None,
            opener: None,
            handoff_ended: false,
            asked_in: None,
            request: None,
            run_kind: None,
            from_item: None,
        });
    }

    /// The live jobs whose agent the sweep may park: idle, with an agent.
    pub(super) fn idle_jobs(&self) -> Vec<(ThreadId, i64, bool)> {
        lock(&self.job_threads)
            .values()
            .filter(|live| lock(&live.up).is_some())
            .map(|live| {
                (
                    live.thread(),
                    *lock(&live.last_used),
                    lock(&live.turns).running,
                )
            })
            .collect()
    }

    /// Lets go of a job's agent: the sweep found it idle.
    pub(super) fn park_job(&self, job_id: &str) {
        let live = lock(&self.job_threads).get(job_id).cloned();
        if let Some(live) = live {
            live.let_go_idle(self);
        }
    }

    /// Stops every job agent a teammate has, or every one in the room: its
    /// authority changed or it was stopped. What waited behind a job's turn
    /// is dropped with it. The jobs go on firing, each on an agent built
    /// under whatever the teammate has next.
    pub(super) fn let_go_of_jobs(&self, persona_id: Option<&str>) {
        let live: Vec<Arc<LiveJob>> = lock(&self.job_threads)
            .values()
            .filter(|live| persona_id.is_none_or(|id| live.persona_id == id))
            .cloned()
            .collect();
        for live in live {
            live.interrupt(self);
            live.release(self);
        }
    }

    /// What the room does with a job's turn when it is stopping for a
    /// restart and the drain ran out: stop it, and say so in the thread.
    pub(super) fn interrupt_jobs(&self) {
        let live: Vec<Arc<LiveJob>> = lock(&self.job_threads).values().cloned().collect();
        for live in live {
            if !lock(&live.turns).running {
                continue;
            }
            live.interrupt(self);
            live.notice(
                self,
                NoticeLevel::Warn,
                "Hotline restarted while this turn was running, so it was stopped. The job fires again at its next time.".to_string(),
            );
        }
    }

    /// A job thread the last process left live had its agent die with it: it
    /// is parked, and its next firing builds one. A card it left open is a
    /// button nobody is behind.
    pub(super) fn settle_jobs(&self, now: i64) {
        for job in room::all_jobs(&self.log) {
            // Its last firing died with the process: the job is over, unless
            // its run waits on a reply, which can still come.
            if job.final_firing.is_some() && job.ended_at.is_none() {
                self.settle_last_run(&job);
            }
            let thread = ThreadId::job(&job.id);
            let Some(link) = self.link_of(&thread) else {
                continue;
            };
            let stream = StreamId::Job(job.id);
            let mut lines = crate::log::expire_orphaned_permissions(&self.log.load(&stream), now);
            if link.state == ThreadState::Live {
                lines.push(
                    Link {
                        state: ThreadState::Parked,
                        ..link
                    }
                    .event(),
                );
            }
            for line in lines {
                if let Err(error) = self.log.append(&stream, &line) {
                    eprintln!("could not settle the {thread}: {error}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_firing_starts_from_its_last_turn_and_the_few_before() {
        let events = vec![
            json!({"kind":"user","id":"u1","ts":1,"text":"check","scheduled":{"jobId":"j","kind":"loop","name":"check"}}),
            json!({"kind":"agent","id":"a1","ts":2,"text":"Looking."}),
            json!({"kind":"tool","id":"t1","ts":3}),
            json!({"kind":"agent","id":"a2","ts":4,"text":"Order still processing."}),
            json!({"kind":"user","id":"u2","ts":5,"text":"skip the next one"}),
            json!({"kind":"agent","id":"a3","ts":6,"text":"Will skip the next check."}),
        ];
        let standing = standing(&events).unwrap();
        assert!(
            standing.starts_with("Where this job stood after its last turn, in your own words:\nWill skip the next check."),
            "{standing}"
        );
        assert!(
            standing.contains("a firing: Order still processing."),
            "{standing}"
        );
        assert!(
            !standing.contains("Looking."),
            "only what it said after its tools"
        );
        assert_eq!(
            last_note(&events).as_deref(),
            Some("Will skip the next check.")
        );
    }

    /// A streaming command's progress and its end, after the firing said
    /// its report, leave that report the firing's note.
    #[tokio::test]
    async fn a_streaming_commands_progress_cannot_hide_a_jobs_report() {
        use crate::session::tests::{STREAMED_REPORT, driven_through_a_streaming_command};
        let driven = driven_through_a_streaming_command().await;
        assert_eq!(report_of(&driven).as_deref(), Some(STREAMED_REPORT));
    }

    #[test]
    fn a_job_that_never_ran_has_no_standing() {
        assert_eq!(standing(&[]), None);
        let fired = vec![json!({"kind":"user","id":"u1","ts":1,"text":"check"})];
        assert_eq!(standing(&fired), None);
    }

    #[test]
    fn a_skip_suggests_an_interval_that_fits_the_work() {
        assert_eq!(suggested_every(20 * 60_000, 15 * 60_000), 30 * 60_000);
        assert_eq!(suggested_every(50 * 60_000, 15 * 60_000), 75 * 60_000);
        assert_eq!(suggested_every(1_000, 15_000), 60_000);
        assert_eq!(spoken(30 * 60_000), "30m");
        assert_eq!(spoken(75 * 60_000), "1h 15m");
        assert_eq!(spoken(2 * 3_600_000), "2h");
        assert_eq!(spoken(15_000), "15s");
    }

    #[test]
    fn a_skip_says_how_long_the_firing_before_has_run() {
        // A one-minute loop whose firing began a minute and a half second ago.
        let said = skipped_text(
            "Tue 01:13",
            Some(60_500),
            Some(&spoken(suggested_every(60_500, 60_000))),
        );
        assert_eq!(
            said,
            "Skipped the Tue 01:13 run: the one before it was still going after 1m. Every 2m would fit the time this takes."
        );
        assert_eq!(spoken(119_999), "1m");
        assert_eq!(spoken(59_999), "59s");
        let waiting = skipped_text("Tue 01:13", None, Some("2m"));
        assert!(
            waiting.contains("the one before it was still waiting its turn."),
            "{waiting}"
        );
        // A calendar loop's times are the person's: no interval is suggested.
        assert_eq!(
            skipped_text("Mon 09:00", Some(3_600_000), None),
            "Skipped the Mon 09:00 run: the one before it was still going after 1h."
        );
    }

    #[test]
    fn a_quiet_firing_says_quiet_and_names_its_goal() {
        let job = ScheduledJob {
            id: "j".to_string(),
            persona_id: "ada".to_string(),
            kind: ScheduleKind::Loop,
            when: None,
            every: Some(60_000),
            calendar: None,
            prompt: "watch CI".to_string(),
            quiet: Some(true),
            reminder: None,
            goal: Some("CI is green".to_string()),
            until: None,
            times: None,
            without: None,
            dispatching: None,
            paused_on_move: None,
            operator_created: true,
            next_at: 1,
            created_at: 1,
            last_post: None,
            ended_at: None,
            final_firing: None,
            awaiting: None,
            from_item: None,
            skipped: None,
        };
        let text = firing_text(
            &job,
            &run_of(&job),
            false,
            Some("Where it stood".to_string()),
        );
        assert!(text.starts_with("quiet loop · watch CI"), "{text}");
        assert!(text.contains("The job's goal: CI is green."), "{text}");
        assert!(text.ends_with("Where it stood"), "{text}");
        assert!(!text.contains("last run"), "{text}");

        let last = firing_text(&job, &run_of(&job), true, None);
        assert!(
            last.contains("The job's goal: CI is green.\n\nThis is the job's last run"),
            "the last firing is not asked to end the job: {last}"
        );
        assert!(
            last.contains("do not end it with `cancel_schedule`"),
            "{last}"
        );
    }
}
