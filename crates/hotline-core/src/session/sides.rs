//! Side threads: the same teammate, borrowed for a second conversation beside
//! the main one.
//!
//! The person starts one beside a teammate's main conversation, and it runs
//! in parallel, in a context of its own, about a topic they give it. It is a
//! working session, not an errand: it may run through many requests over an
//! afternoon, and what makes it a side thread is that nothing it says reaches
//! the main conversation's context. They talk with the teammate in it as they
//! would anywhere.
//!
//! A thread is in one of three states. **Live**: an agent is running it.
//! **Parked**: still open, its agent let go of because nobody spoke in it for a
//! few hours, the desk restarted, or a newer thread needed its place; saying
//! something in it brings it back by itself. **Archived**: ended on purpose, by
//! the person pressing Archive or the teammate saying the person is done, and
//! read-only until the person presses Continue. Neither parking nor archiving
//! loses anything: the thread's stream is kept whole, and the agent is reopened
//! from it.
//!
//! Four records come out of one:
//!
//! - **The stream.** [`StreamId::Side`], `sides/<id>.jsonl`: the task, what the
//!   teammate and the person said, its tool calls and cards. Never on the
//!   teammate's tape, so the main conversation is not interrupted by it and
//!   the teammate's main context never reads it unasked: what was said in it
//!   is indexed under the teammate, so `search_thread` can find it, naming the
//!   thread. Written through [`super::threads::Threads::write`], so a card
//!   raised in it reaches the phone and the roster's `waiting`. Live words arrive as
//!   [`StreamDelta::ThreadDelta`], addressed by the thread's id.
//! - **The marker.** One [`TranscriptEvent::Side`] line on the teammate's tape,
//!   written again under the same id as the thread goes: "started a side
//!   thread", then a title and one-line result with Open once it is archived,
//!   with the closing handoff note when a model wrote one. The same line heads
//!   the stream, so the thread says what it is to whoever opens it, and it
//!   holds the agent's session id once a turn has completed. Archived, it is
//!   also what `search_thread` finds of the thread.
//! - **The roster entry.** [`RunningSide`], while it is live, which is what the
//!   conversation header draws its chip from. Like a subagent, nothing about
//!   it survives a restart; the marker does.
//! - **The driver.** A second agent for the teammate, built by
//!   [`Room::thread_agent`] like any thread's: no checkpoint of the teammate's
//!   reopened, so it never lands in the main conversation, on either harness.
//!   Its turns run on the shared [`super::turns::Turns`]. A new thread is told the
//!   person's task, the main conversation's last handoff note and its last few
//!   lines, and that another thread of itself is working in the same folder.
//!   One that is brought back reopens its own saved session when the harness
//!   can; otherwise Hotline Agent is seeded with the thread's stream as its
//!   history and an ACP child is given a compact transcript of it.
//!
//! Authority is the thread's own lease, not the teammate's current session's:
//! a chapter rotating in the main conversation restarts that session without
//! ending the thread. What ends it is what ends the teammate's authority —
//! the person stopping the teammate, a policy change, its removal — and each
//! of those archives its threads here, as `stopped`; whatever grants the
//! teammate has when a thread is brought back are the ones it gets.
//!
//! The computer goes to the main session. Two agents driving one desktop is a
//! fight nobody wins, so a thread never has it and is told so; the working
//! folder is shared, and it is told that too.

use super::agent::{Opening, lease_of};
use super::exchanges::{Cut, Finished, Steer, cut_short};
use super::runner::Driven;
use super::turns::{Begin, Line, Occupant, RequestLine, Seat, Then, Turns};
use super::{Room, lock, new_id, now_ms, timed_from};
use crate::contract::{
    Attachment, DeliveryCause, DeliveryFrom, NoticeLevel, PermissionOption, Persona, Receipt,
    RunningSide, SharedSecret, SideEnd, SideStatus, SideThreadSummary, TranscriptEvent,
};
use crate::contract::{End, ThreadId, ThreadKind};
use crate::driver::{CapabilityLease, Driver};
use crate::log::StreamId;
use crate::thread::{AgentBinding, Link, Opener, SIDE_IDLE_MS, ThreadState};
pub(super) use brief::{OpenedBy, work_preamble};
use input::Steered;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// The most work threads one teammate may have live at once, whoever opened
/// them: the person beside the DM or a colleague handing work over. It caps
/// agents, not threads: parked and archived ones cost nothing and are not
/// counted, and the DM's own session is not one of them.
pub const MAX_LIVE: usize = 3;

/// The label a task is cut to for the chip and the marker.
pub(super) const TITLE_CHARS: usize = 60;

/// The longest one-line result a thread keeps.
const RESULT_CHARS: usize = 200;

/// One live side thread.
pub(super) struct LiveSide {
    roster: Mutex<Option<crate::store::previews::live::Live>>,
    pub(super) id: String,
    pub(super) thread: ThreadId,
    persona_id: String,
    /// Empty until the person first says something in a thread that was
    /// opened without a task; that line names it.
    title: Mutex<String>,
    started: i64,
    /// The harness the agent runs on, which is whose session ids `saved` holds.
    backend_id: String,
    /// The teammate that handed this work over, when one did.
    opener: Option<Opener>,
    /// The pair whose question opened this thread, for one opened to answer
    /// it while the teammate's main conversation was busy.
    asked_in: Option<String>,
    /// The words a colleague's handoff or question opened this thread with,
    /// as its link keeps them ([`crate::thread::request_words`]).
    opened_with: Option<String>,
    from_item: Option<String>,
    /// The request the turn in flight is answering, a handoff or a question,
    /// until what came of it is saved.
    request: Mutex<Option<String>>,
    /// The person's Stop or Interrupt of the turn in flight, which decides
    /// what becomes of the request it was answering.
    cut: Mutex<Option<Cut>>,
    /// A follow-up's cut of the turn in flight, and then what that turn had
    /// said, for the turn that carries its work on (`exchanges/stops.rs`).
    steer: Mutex<Steer>,
    /// The agent, once it is up. The thread is published before its agent is
    /// built, because starting one takes seconds, so until this is set the
    /// thread is starting: lines said in it wait in `turns`, and there is
    /// nothing yet to cancel or answer a card.
    up: OnceLock<Up>,
    /// The thread's own authority. Revoking it ends every tool handle the
    /// agent holds.
    capability: CapabilityLease,
    turns: Mutex<Turns<Line>>,
    /// Lines taken into the turn in flight ([`Turns::steer_into`]), until it
    /// ends: what its driver never used goes back to the queue as it was said.
    steered: Mutex<Steered>,
    /// When the person last said something, or the teammate last finished.
    last_used: Mutex<i64>,
    /// The deliveries this agent has been handed, so that handing one over
    /// again is heard once. A restart or a wake is a new agent, with none.
    dispatched: Mutex<std::collections::HashSet<String>>,
    /// Set once the thread is archived; nothing more is written after it.
    closed: Phase,
    /// Held while the thread's link is written. A live mark reads `closed`
    /// under it and the link that ends the thread is written under it, so a
    /// mark decided on before the end lands before that link, never after.
    marking: Mutex<()>,
    /// What `archive_thread` said, held until the turn it was said in ends.
    archive_note: Mutex<Option<String>>,
    /// The agent's own id for this conversation, as the driver reports it.
    reported: Mutex<Option<String>>,
    /// The id the marker holds, which is what a later start reopens. Written
    /// only once a turn has completed on the session: some agents issue an id
    /// they cannot reopen until a prompt has committed.
    saved: Mutex<Option<String>>,
    /// The thread index this agent was last told (`session/index.rs`).
    indexed: super::index::Seen,
    /// The link the thread had before a call brought its agent up ahead of
    /// anything said on it ([`Room::prepare_call`]), until a turn begins. A
    /// call that ends with it still here puts the link back and lets the
    /// agent go ([`Room::let_go_of_unused_call`]).
    warm: Mutex<Option<Link>>,
    /// Set for a helper a live call started, until its result is posted to
    /// the main chat or the person stops it ([`Room::post_home`]).
    pub(super) home: Mutex<bool>,
    /// Set for a helper a live call started, for as long as this agent runs:
    /// a stop said on a call reaches only these and the main conversation's
    /// turn, never a thread the person opened at the desk or a colleague
    /// handed over ([`Room::stop_from_call`]). Unlike `home`, posting the
    /// result does not clear it.
    pub(super) from_call: std::sync::atomic::AtomicBool,
    /// The helpers and background commands the agent's harness reports still
    /// running, by title: they run inside the agent, so letting go of it ends
    /// them ([`LiveSide::work_out`]).
    helpers: Mutex<Vec<String>>,
}

/// How far a thread has gone from open to ended, which only moves forward and
/// is decided once: the first ending to claim it is the one that happens.
#[derive(Default)]
pub(super) struct Phase(AtomicU8);

impl Phase {
    const OPEN: u8 = 0;
    const PARKING: u8 = 1;
    const CLOSING: u8 = 2;

    /// Whether the thread is ending or ended, either way.
    pub(super) fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst) != Self::OPEN
    }

    /// Whether the thread is being let go of and stays open: a line said to
    /// it is for its next agent, not for nobody.
    fn is_parking(&self) -> bool {
        self.0.load(Ordering::SeqCst) == Self::PARKING
    }

    /// Whether the thread is being archived: nothing more is written to it.
    fn is_closing(&self) -> bool {
        self.0.load(Ordering::SeqCst) == Self::CLOSING
    }

    /// Claims the ending, and says whether this call was the one to. A
    /// thread put back as an open link stays open, as a parked one does.
    fn claim(&self, ending: &Ending) -> bool {
        let to = match ending {
            Ending::Park => Self::PARKING,
            Ending::Restore(prior) if !matches!(prior.state, ThreadState::Closed(_)) => {
                Self::PARKING
            }
            Ending::Close(..) | Ending::Restore(_) => Self::CLOSING,
        };
        self.0
            .compare_exchange(Self::OPEN, to, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

/// What a thread holds once its agent is up.
struct Up {
    driver: Arc<dyn Driver>,
    /// What the agent holds the teammate's computer under.
    holder: crate::computer::gate::Holder,
    /// The person's name as the agent was last told it.
    told_name: Mutex<Option<String>>,
}

impl LiveSide {
    /// The agent, or nothing while the thread is still starting.
    fn driver(&self) -> Option<&Arc<dyn Driver>> {
        self.up.get().map(|up| &up.driver)
    }

    /// The person's words with the news of a name change the running agent
    /// has not heard. An agent still starting reads the name in its preamble.
    fn with_name_news(&self, room: &Room, text: &str) -> String {
        match self.up.get() {
            Some(up) => room.with_name_news(&up.told_name, text),
            None => text.to_string(),
        }
    }

    /// A delivery's or the person's line's turn has begun: it is read, and a
    /// restart does not hand it over again.
    fn heard(&self, room: &Room, id: &str) {
        let stream = StreamId::of_thread(&self.thread).expect("work has a stream");
        let Some(event) = room
            .log
            .load(&stream)
            .into_iter()
            .rev()
            .find(|event| event["id"] == id)
            .and_then(|event| serde_json::from_value::<TranscriptEvent>(event).ok())
        else {
            return;
        };
        self.say(room, &super::peers::stamped(event, Receipt::Read));
    }

    /// The lines waiting behind the turn in flight, taken out of the queue.
    pub(super) fn take_waiting(&self) -> Vec<Line> {
        lock(&self.turns).waiting.drain(..).collect()
    }

    /// The teammate whose thread this is.
    pub(super) fn teammate(&self) -> &str {
        &self.persona_id
    }

    /// Whether the line said as `text` waits behind the turn in flight. A
    /// thread whose agent is still starting has no turn in flight: a line
    /// waiting for the start is its first turn.
    pub(super) fn waits_behind_turn(&self, text: &str) -> bool {
        self.driver().is_some() && {
            let turns = lock(&self.turns);
            turns.running && turns.waiting.iter().any(|line| line.text == text)
        }
    }

    fn call_slot_name(&self) -> String {
        // Identify the holder without sharing another call's title with the front.
        format!("call {}", &self.id[..self.id.floor_char_boundary(8)])
    }

    /// Whether the queue is claimed: a turn is in flight, or the agent is
    /// still starting. Nothing parks the thread meanwhile.
    pub(super) fn working(&self) -> bool {
        lock(&self.turns).running
    }

    /// Whether work the agent sent off between its turns still runs: helpers
    /// or background commands its harness reported, or the processes Hotline
    /// Agent's turns left. They live and die with the agent.
    pub(super) fn work_out(&self) -> bool {
        !self.running_work().is_empty()
    }

    /// Whether the work the agent sent off still holds the thread at `now`:
    /// it runs, and the thread's last turn was less than [`SIDE_IDLE_MS`]
    /// ago. Within that a thread with any is not parked, evicted or swept;
    /// past it, a dev server or a `tail -f` left up does not hold one of the
    /// teammate's places for good, and the thread parks as an idle one does,
    /// saying what that ended ([`Room::park_if_idle`]). An agent waiting on the
    /// person's answer holds it however long that has been.
    pub(super) fn holds_work_out(&self, now: i64) -> bool {
        now - self.last_used() < SIDE_IDLE_MS && self.work_out()
            || self.driver().is_some_and(|driver| driver.asking())
    }

    /// What of [`LiveSide::work_out`] runs, each by its title or command as
    /// one short line ([`helper_name`]).
    pub(super) fn running_work(&self) -> Vec<String> {
        let mut running: Vec<String> = lock(&self.helpers)
            .iter()
            .map(|title| helper_name(title))
            .collect();
        if let Some(processes) = self.driver().and_then(|driver| driver.processes()) {
            running.extend(
                processes
                    .running()
                    .into_iter()
                    .map(|job| helper_name(&job.command.or(job.title).unwrap_or_default())),
            );
        }
        running
    }

    /// Takes in what the harness reports still running.
    pub(super) fn helpers_running(&self, titles: Vec<String>) {
        *lock(&self.helpers) = titles;
    }

    /// Whether letting go of the agent now would cut work short: a turn is in
    /// flight or claimed, or work it sent off still holds it
    /// ([`LiveSide::holds_work_out`]).
    pub(super) fn busy(&self) -> bool {
        self.busy_at(now_ms())
    }

    /// [`LiveSide::busy`] as of `now`, as the sweep reads it.
    pub(super) fn busy_at(&self, now: i64) -> bool {
        self.working() || self.holds_work_out(now)
    }

    /// Whether a turn runs, as the person is shown it: one is in flight, or
    /// a line waits for the agent to start. An agent starting with nothing to
    /// say holds the queue and runs no turn.
    pub(super) fn turn_running(&self) -> bool {
        let turns = lock(&self.turns);
        turns.running && (self.up.get().is_some() || !turns.waiting.is_empty())
    }

    /// Whether the thread is being let go of or archived.
    pub(super) fn is_ending(&self) -> bool {
        self.closed.is_set()
    }

    pub(super) fn last_used(&self) -> i64 {
        *lock(&self.last_used)
    }

    /// The request the turn in flight answers, if it answers one.
    pub(super) fn request(&self) -> Option<String> {
        lock(&self.request).clone()
    }

    /// One event onto the thread, through the room's write path. Once the
    /// thread is archived nothing more lands.
    fn say(&self, room: &Room, event: &impl serde::Serialize) {
        if self.closed.is_closing() {
            return;
        }
        room.threads()
            .write(&self.thread.clone(), &self.persona_id, event);
    }
}

/// What a work thread keeps from the door of a turn to its end: the line, until
/// it is handed to the driver.
pub(super) struct WorkTurn {
    line: Option<Line>,
    offered: Vec<String>,
    inline: Option<String>,
}

impl Occupant for LiveSide {
    type Line = Line;
    type Held = WorkTurn;

    fn queue(&self) -> &Mutex<Turns<Line>> {
        &self.turns
    }

    fn persona_id(&self) -> &str {
        &self.persona_id
    }

    fn thread(&self) -> ThreadId {
        self.thread.clone()
    }

    fn holder(&self) -> crate::computer::gate::Holder {
        self.up
            .get()
            .expect("turns run only once the agent is up")
            .holder
            .clone()
    }

    fn answering(self: &Arc<Self>, _room: &Room) -> bool {
        !self.closed.is_set() && self.capability.check().is_ok()
    }

    /// A request's turn is the exchange's: it begins only while the request
    /// is still running, and what came of it is saved when it ends.
    async fn begin(self: &Arc<Self>, room: &Arc<Room>, mut line: Line) -> Begin<WorkTurn> {
        if !room.can_offer_call_inbox(self, &line) {
            return Begin::Skip;
        }
        // A call's agent that a line has reached is no longer unused.
        lock(&self.warm).take();
        // A result that came back from a colleague is heard once: it is
        // consumed once its turn is certain to run, and one the exchange has
        // since stopped, or whose authority has been revoked, is never heard,
        // however long it waited behind the turn in flight.
        let result = line
            .from
            .as_ref()
            .filter(|from| matches!(from.kind, ThreadKind::Pair | ThreadKind::Side))
            .and_then(|from| from.request.clone())
            .filter(|request| room.is_exchange_request(request));
        if result
            .as_deref()
            .is_some_and(|request| !room.exchange_result_waits(request))
        {
            return Begin::Skip;
        }
        if let Some(RequestLine {
            request,
            answer: Some(answer),
        }) = &line.request
            && let Err(error) = room.resume_handoff_answer(request, answer).await
        {
            // A colleague's answer is still heard once its handoff has
            // stopped waiting on it, as an ordinary turn; a card's is not.
            if !room.is_exchange_request(answer) {
                eprintln!("handoff answer not started: {error}");
                return Begin::Skip;
            }
            line.request = None;
        }
        if let Some(request) = &line.request {
            if let Err(error) = room.begin_request(&request.request) {
                eprintln!("request not taken up: {error}");
                return Begin::Skip;
            }
            *lock(&self.request) = Some(request.request.clone());
            room.fold_carried(&self.id, &request.request);
        }
        if let Some((id, _)) = &line.said {
            self.heard(room, id);
        }
        if let Some(id) = &line.delivery {
            self.heard(room, id);
        }
        // Where the teammate's other threads stand, and what came into its
        // inbox or was left it about this one, open the line. A line that only
        // woke it is spent once a turn before it has heard what woke it.
        let asides = room.hear_asides(&self.persona_id, &self.thread);
        let inbox = room.inbox_told(
            &self.persona_id,
            &self.thread,
            false,
            line.wake && line.text.ends_with(super::inbox::WAKE_LINE),
        );
        if asides.is_empty() && !inbox.news && line.wake {
            return Begin::Skip;
        }
        // What an Interrupt left the thread carrying goes on in the next line
        // said here that answers no request of its own, normally the
        // person's: that turn's end is its result or its answer.
        if line.request.is_none()
            && !line.wake
            && let Some(carried) = room
                .carried_into(&self.id, None)
                .into_iter()
                .find(|carried| room.begin_request(carried).is_ok())
        {
            *lock(&self.request) = Some(carried);
        }
        self.tell_steered(&mut line);
        if let Some(index) = room.thread_index(
            &self.persona_id,
            &self.thread,
            &asides,
            inbox.text.as_deref(),
            Some(&self.indexed),
        ) {
            line.text = format!("{index}\n\n{}", line.text);
        }
        // A line that only wakes the thread: nobody waits on its reply, and
        // Hotline says so with the facts of the moment.
        if line.wake {
            line.text = format!(
                "{}\n\n{}",
                line.text,
                room.return_note(&self.persona_id, &self.thread)
            );
        }
        // Nothing refuses the turn from here: the result it hears is spent.
        if let Some(result) = &result
            && !room.begin_exchange_result(result)
        {
            return Begin::Skip;
        }
        // The person's Stop or Interrupt from here on is this turn's.
        lock(&self.cut).take();
        Begin::Go(WorkTurn {
            line: Some(line),
            offered: inbox.offered,
            inline: inbox.inline,
        })
    }

    async fn turn(self: &Arc<Self>, room: &Arc<Room>, held: &mut WorkTurn) -> Driven {
        let thread = self.thread();
        let mut line = held.line.take().expect("a turn is taken once");
        let driver = self.driver().expect("turns run only once the agent is up");
        let work_for = line.return_for.clone().unwrap_or_else(|| {
            if line.said.is_some() && line.from.is_none() && line.request.is_none() {
                return super::ownership::WorkFor::Person;
            }
            lock(&self.request)
                .as_deref()
                .map_or_else(Default::default, |id| room.inbox_request_owner(id))
        });
        if line.return_for.is_some() {
            let opening = room.opening_note(
                &self.persona_id,
                &thread,
                super::returns::Starter::Command,
                &work_for,
            );
            line.text.push_str("\n\n");
            line.text.push_str(&opening);
        }
        room.threads()
            .turn(
                Seat {
                    work_for,
                    capability: Some(&self.capability),
                    thread: &thread,
                    persona_id: &self.persona_id,
                    driver: driver.as_ref(),
                    steer: Some(self),
                },
                line,
                room.reach_of(&self.persona_id),
                None,
                None,
                || !self.closed.is_set(),
            )
            .await
    }

    fn end(self: &Arc<Self>, room: &Arc<Room>, held: WorkTurn, driven: Driven) -> Then {
        let side = self;
        *lock(&side.last_used) = now_ms();
        room.settle_inbox_offer(
            &side.persona_id,
            &held.offered,
            held.inline.as_deref(),
            &driven,
            *lock(&side.cut),
        );
        if side.closed.is_set() {
            // A thread ended under a turn still settles the request it
            // answered.
            if let Some(request) = lock(&side.request).take() {
                room.finish_request(&request, &driven, None);
            }
            return Then::Stop;
        }
        // Take back unconsumed input under the same queue lock as the
        // one-shot call offer, so it cannot be mistaken for a person's line.
        let mut turns = lock(&side.turns);
        let requested = lock(&side.cut).take();
        let cut = requested.filter(|_| cut_short(&driven));
        let mut steered = std::mem::take(&mut *lock(&side.steered)).lines;
        if let Some(driver) = side.driver() {
            let unconsumed = driver.take_unconsumed();
            // An Interrupt keeps what the person said into the turn it cut, and
            // so does a restart, for the next start.
            let cancelled = requested == Some(Cut::Stop)
                || (cut != Some(Cut::Interrupt)
                    && !room.closing()
                    && driven.stop_reason.as_deref().is_some_and(|reason| {
                        matches!(reason, "cancelled" | "canceled" | "aborted" | "revoked")
                    }));
            let mut handed_back = Vec::new();
            // The overrun note is Hotline's, not the person's: an ACP agent
            // that refused it hands it back, and it is not said as a prompt.
            for (text, attachments) in unconsumed
                .into_iter()
                .rev()
                .filter(|(text, _)| !cancelled && text != crate::voice::spoken::OVERRUN_NUDGE)
            {
                // A line steered in goes back as it was said, with the request
                // it carries; matched from the end, as the driver hands them
                // back last first.
                let line = match steered.iter().rposition(|line| {
                    line.steering_text() == text && line.attachments == attachments
                }) {
                    Some(index) if steered[index].call_inbox => {
                        steered.remove(index);
                        continue;
                    }
                    Some(index) => steered.remove(index),
                    None => Line {
                        call_inbox: false,
                        return_for: None,
                        said: None,
                        voice: room.attached_voice(&side.thread),
                        text,
                        attachments,
                        request: None,
                        from: None,
                        delivery: None,
                        wake: false,
                        steer: false,
                    },
                };
                handed_back.push(line);
            }
            if room.closing() {
                drop(turns);
                // Last first, as the driver handed them back.
                handed_back.reverse();
                room.keep_late_in_thread(side, handed_back);
            } else {
                for line in handed_back {
                    turns.waiting.push_front(line);
                }
                drop(turns);
            }
        } else {
            drop(turns);
        }
        room.remember_session(side, &driven);
        room.post_home(side, &driven, cut);
        // A card the turn left open is a button nobody is behind.
        room.threads()
            .expire_asked(&side.thread(), &side.persona_id, &driven.asked);
        let said_so = lock(&side.archive_note).take();
        let request = lock(&side.request).take();
        if request.is_some() && cut == Some(Cut::Interrupt) {
            // Cut for the person to say something: what the turn was doing
            // stays running on its record, held by no turn, and goes on in
            // the turn their line starts.
            side.steered(&driven);
        } else if let Some(request) = request {
            // A handoff's result is what the teammate said when it was done.
            // The thread closes with it unless the turn stopped to wait for
            // the person or a colleague, in which case it is the answer that
            // carries it on, or another line is already waiting in it, which
            // carries it on now. A question's answer closes only a thread
            // opened for it alone.
            let failed = driven.stop_reason.as_deref().is_none_or(|reason| {
                matches!(
                    reason,
                    "failed" | "cancelled" | "canceled" | "aborted" | "revoked"
                )
            });
            match room.finish_request(&request, &driven, cut) {
                // A turn that stopped to wait on the person is not the
                // result: the result follows the answer.
                Finished::Waiting | Finished::Answered(false) => {}
                // Nor does it close while it still carries other work.
                Finished::Result | Finished::Gone | Finished::Answered(true) => {
                    if lock(&side.turns).waiting.is_empty()
                        && room.carried_into(&side.id, None).is_empty()
                    {
                        let end = match (cut, failed) {
                            (Some(Cut::Stop), _) => End::Stopped,
                            (_, true) => End::Failed,
                            (_, false) => End::Agent,
                        };
                        room.finish_side(side, end, None);
                        return Then::Stop;
                    }
                }
            }
        } else if let Some(summary) = said_so {
            room.finish_side(side, End::Agent, Some(summary));
            return Then::Stop;
        }
        Then::Next
    }

    fn rest(self: &Arc<Self>, room: &Arc<Room>) {
        lock(&self.turns).running = false;
        let _ = room.info_changes.send(room.info(&self.persona_id));
    }
}

#[derive(Default)]
struct Inner {
    live: HashMap<String, Arc<LiveSide>>,
    /// Starts in flight, so two at once cannot both take the last place.
    starting: HashMap<String, usize>,
}

/// What a test runs at a named point of a transition.
#[cfg(test)]
pub(super) type Hook = Arc<dyn Fn(&'static str) + Send + Sync>;

/// Every live side thread the room holds.
#[derive(Default)]
pub(super) struct Sides {
    inner: Mutex<Inner>,
    /// One thread is brought back at a time, so two lines said to the same
    /// parked thread at once start one agent between them.
    pub(super) waking: tokio::sync::Mutex<()>,
    /// Told when a thread has left the map, its ending written, for whoever
    /// found it mid-ending and needs to know what it came to
    /// ([`Room::standing`]).
    ended: tokio::sync::Notify,
    /// Held across every write of a thread's link, and across the read of the
    /// link a change to it is made from, so a change is made to the link as it
    /// is and not as it was.
    pub(super) links: Mutex<()>,
    /// A test's way to stop the room at a named point of a transition, so an
    /// interleaving is driven by a gate and not by a sleep.
    #[cfg(test)]
    pub(super) hook: Mutex<Option<Hook>>,
}

/// Where a work thread stands: with its agent, or with only what it stored.
enum Standing {
    Live(Arc<LiveSide>),
    Stored(Box<Option<Link>>),
}

/// What a start is given when it asks for a place.
enum Place {
    /// A place is taken for the start.
    Granted,
    /// Every place is held: this one is the idlest, to be parked if it still
    /// is, and then the start asks again.
    Evict(Arc<LiveSide>),
}

impl Sides {
    /// A named point in a transition, where a test may be waiting.
    #[cfg(test)]
    pub(super) fn at(&self, point: &'static str) {
        let hook = lock(&self.hook).clone();
        if let Some(hook) = hook {
            hook(point);
        }
    }

    #[cfg(not(test))]
    #[inline]
    pub(super) fn at(&self, _point: &'static str) {}

    /// Takes one of a teammate's places for a start that is under way. When
    /// they are all taken, the thread that has waited longest for the person
    /// is handed back to be parked: parking loses nothing, so it is the
    /// kinder answer than a refusal. Only when every place is mid-turn, with
    /// nothing to let go of, is there no place to be had.
    fn reserve(&self, persona_id: &str, kind: ThreadKind) -> Result<Place, String> {
        let mut inner = lock(&self.inner);
        let limit = if kind == ThreadKind::Call {
            1
        } else {
            MAX_LIVE
        };
        let reservation = format!("{}:{persona_id}", kind.name());
        let live: Vec<Arc<LiveSide>> = inner
            .live
            .values()
            .filter(|side| side.persona_id == persona_id && side.thread.kind == kind)
            .cloned()
            .collect();
        let starting = inner.starting.get(&reservation).copied().unwrap_or(0);
        if live.len() + starting >= limit {
            // Only picked here: whether it is still idle is decided where it
            // is parked ([`Room::park_if_idle`]), and it stays in the map until
            // its link says it is parked.
            let idlest = live
                .iter()
                .filter(|side| !side.closed.is_set() && !side.busy())
                .min_by_key(|side| (*lock(&side.last_used), side.started))
                .cloned()
                .ok_or_else(|| {
                    if kind == ThreadKind::Call {
                        let holder = live.first().map_or_else(|| "a call thread starting up".into(), |side| side.call_slot_name());
                        format!("The teammate's call slot is held by {holder}. Let it finish, then try again.")
                    } else {
                        format!("That teammate already has {limit} threads working. Let one finish, then try again.")
                    }
                })?;
            return Ok(Place::Evict(idlest));
        }
        *inner.starting.entry(reservation).or_default() += 1;
        Ok(Place::Granted)
    }

    /// Whether a thread could be opened for this teammate now: a place is free,
    /// or one is held by a thread that is not mid-turn and can be parked. A
    /// handoff waits in its queue until this is true, rather than being
    /// refused.
    pub(super) fn has_room(&self, persona_id: &str) -> bool {
        let inner = lock(&self.inner);
        let live: Vec<&Arc<LiveSide>> = inner
            .live
            .values()
            .filter(|side| side.persona_id == persona_id && side.thread.kind == ThreadKind::Side)
            .collect();
        let starting = inner
            .starting
            .get(&format!("side:{persona_id}"))
            .copied()
            .unwrap_or(0);
        live.len() + starting < MAX_LIVE || live.iter().any(|side| !side.busy())
    }

    fn release(&self, persona_id: &str) {
        let mut inner = lock(&self.inner);
        if let Some(count) = inner.starting.get_mut(persona_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                inner.starting.remove(persona_id);
            }
        }
    }

    pub(super) fn get(&self, side_id: &str) -> Option<Arc<LiveSide>> {
        lock(&self.inner).live.get(side_id).cloned()
    }

    /// Takes an ended thread out of the map, once its ending is written, and
    /// tells those who waited for it. By pointer: the id may be a newer
    /// thread's already.
    fn leave(&self, side: &Arc<LiveSide>) {
        {
            let mut inner = lock(&self.inner);
            if inner
                .live
                .get(&side.id)
                .is_some_and(|held| Arc::ptr_eq(held, side))
            {
                inner.live.remove(&side.id);
            }
        }
        self.ended.notify_waiters();
    }

    fn of(&self, persona_id: &str) -> Vec<Arc<LiveSide>> {
        let mut sides: Vec<Arc<LiveSide>> = lock(&self.inner)
            .live
            .values()
            .filter(|side| side.persona_id == persona_id)
            .cloned()
            .collect();
        sides.sort_by_key(|side| side.started);
        sides
    }

    pub(super) fn all(&self) -> Vec<Arc<LiveSide>> {
        lock(&self.inner).live.values().cloned().collect()
    }
}

/// Gives back the place a start reserved, however the start ends.
struct Reserved<'a> {
    sides: &'a Sides,
    persona_id: &'a str,
    kind: ThreadKind,
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        self.sides
            .release(&format!("{}:{}", self.kind.name(), self.persona_id));
    }
}

/// A task as a label: its first line, flattened and cut.
pub(super) fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    cut(line, TITLE_CHARS)
}

/// Words flattened to one line and cut to `max` characters at a word, an
/// ellipsis standing for the rest, so a cut never leaves half of one to be
/// read as another ("moving Hotl…" read as a tool called Hotl). A first
/// word longer than the line is the one cut.
pub(super) fn cut(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let kept: String = flat.chars().take(max.saturating_sub(1)).collect();
    let at_a_word = flat.chars().nth(kept.chars().count()) == Some(' ');
    let words = match kept.rsplit_once(' ') {
        Some((words, _)) if !at_a_word => words,
        _ => kept.as_str(),
    }
    .trim_end_matches([',', ';', ':', '.', '—', '-', ' ']);
    format!("{}…", if words.is_empty() { &kept } else { words })
}

/// A helper's title or a command, as Hotline names it to an agent or in a
/// note: one line, without quotes or backticks, and short. A background
/// command's title is the command itself, which may be long, run over lines
/// or be copied from anywhere.
pub(super) fn helper_name(title: &str) -> String {
    let plain: String = title
        .chars()
        .filter(|c| !matches!(c, '"' | '`' | '\u{201c}' | '\u{201d}'))
        .collect();
    cut(&plain, HELPER_NAME_CHARS)
}

/// The longest a helper's name is when Hotline says it.
const HELPER_NAME_CHARS: usize = 80;

/// What a thread is brought up from: a task that has never run, or a thread
/// that ran before and is being reopened. What it said before, and the session
/// it saved, are on its own stream and marker, and the agent's builder reads
/// them there.
pub(super) struct Start {
    pub thread: ThreadId,
    pub title: String,
    pub started: i64,
    /// The teammate that handed this work over, when one did.
    pub opener: Option<Opener>,
    /// Whether the thread has never run. A start that fails closes a new
    /// thread, which has nothing to come back to, and parks one that ran
    /// before, so that saying something in it tries again.
    pub fresh: bool,
    /// The session the thread's marker holds, for a thread being brought
    /// back. It stays on the marker while the agent starts, and is dropped if
    /// the harness will not reopen it.
    pub saved: Option<AgentBinding>,
    /// The exchange a handoff or a question opened this thread for, whose
    /// result is a failure if the thread cannot start.
    pub handoff: Option<HandoffStart>,
    /// The pair whose question this thread was opened to answer.
    pub asked: Option<String>,
    /// The words of the handoff or question that opened it, for its link.
    pub opened_with: Option<String>,
}

/// The exchange request a work thread was opened, or brought back, to answer.
pub(super) struct HandoffStart {
    pub key: String,
    pub request: String,
}

/// A published thread whose agent has not been built yet. [`Room::launch`]
/// builds it, once whoever published the thread has put in it the lines that
/// are to be heard first.
#[must_use = "the thread's agent is not started until it is launched"]
pub(super) struct Launch {
    side: Arc<LiveSide>,
    persona: Persona,
    /// When the thread was published: what is said in it from then on is for
    /// the agent to hear, not to be seeded with.
    requested: i64,
    fresh: bool,
    /// The link an archived thread had before it was continued, which is what
    /// it goes back to if its agent cannot start.
    prior: Option<Link>,
    handoff: Option<HandoffStart>,
}

impl Launch {
    /// How the thread is put away when its start does not happen.
    fn put_away(&self) -> Ending {
        match &self.prior {
            Some(prior) => Ending::Restore(Box::new(prior.clone())),
            None => Ending::Park,
        }
    }
}

/// How a live thread comes to an end.
pub(super) enum Ending {
    /// The agent is let go of and the thread stays open.
    Park,
    /// The thread is over, `by` whom or what, with `outcome` in a line if it
    /// was said.
    Close(End, Option<String>),
    /// The link the thread had before its agent was started is put back: an
    /// archived thread whose continuing could not come up, or a call's thread
    /// whose agent was started ahead of anything said and never used.
    Restore(Box<Link>),
}

impl Room {
    /// Calls and work threads share the same occupant and restoration path.
    pub(super) fn work_thread(&self, id: &str) -> ThreadId {
        self.sides.get(id).map_or_else(
            || {
                let call = ThreadId::call(id);
                if self.link_of(&call).is_some() {
                    call
                } else {
                    ThreadId::side(id)
                }
            },
            |live| live.thread.clone(),
        )
    }

    /// Starts a side thread with this teammate about `text`, and answers its
    /// summary at once. The thread is published, with the task as its first
    /// line, before its agent exists: the agent is brought up on its own task,
    /// which takes seconds, and the first turn begins the moment it is ready.
    /// Without `text` the thread opens untitled and waits for the person's
    /// first line, which names it.
    pub async fn start_side(
        self: &Arc<Self>,
        persona_id: &str,
        text: &str,
    ) -> Result<SideThreadSummary, String> {
        let _working = self.working()?;
        let text = text.trim();
        if text.len() > super::TEAMMATE_MESSAGE_MAX {
            return Err("That task is too long for a side thread.".to_string());
        }
        let (live, launch) = self.bring_up(
            persona_id,
            Start {
                thread: ThreadId::side(new_id()),
                title: title_of(text),
                started: now_ms(),
                opener: None,
                fresh: true,
                saved: None,
                handoff: None,
                asked: None,
                opened_with: None,
            },
        )?;
        if !text.is_empty() {
            self.heard_from_person(persona_id);
            self.say_in_side(&live, text, None, None, None);
        }
        self.launch(launch);
        Ok(self.side_summary(&live))
    }

    /// Brings a parked or archived thread back, and answers its summary. A
    /// thread that is live already is answered as it is.
    pub async fn continue_side(
        self: &Arc<Self>,
        side_id: &str,
    ) -> Result<SideThreadSummary, String> {
        let _working = self.working()?;
        let (side, launch) = self.wake_side(side_id, true, None).await?;
        if let Some(launch) = launch {
            self.launch(launch);
        }
        Ok(self.side_summary(&side))
    }

    /// A thread's place, published: its link and its marker say live, and it
    /// can be said to, before any agent exists for it.
    ///
    /// Building the agent is the slow part (the computer, the skills, reading
    /// the conversation it was started beside, and then the harness's own
    /// start-up), so it is not waited for here: [`Room::launch`] does it on
    /// its own task. The thread holds the claim on its queue until then, so a
    /// line said meanwhile waits behind the start, and the first turn runs
    /// when the agent is up.
    ///
    /// A new thread has a fresh context. One that ran before reopens its own
    /// saved session when the harness can, and when it cannot (or never saved
    /// one) is given the thread's own stream: see [`Room::thread_agent`]. The
    /// main conversation's session is never touched, so it can never land
    /// there.
    pub(super) fn bring_up(
        self: &Arc<Self>,
        persona_id: &str,
        start: Start,
    ) -> Result<(Arc<LiveSide>, Launch), String> {
        let persona = self.with_received(self.persona(persona_id)?);
        let persona = if start.thread.kind == ThreadKind::Call {
            super::agent::clone_of(persona, &self.info(persona_id), &[])
        } else {
            persona
        };
        let requested = now_ms();
        let persona_lease = self.capability_lease(persona_id);
        persona_lease.check()?;
        let _reserved = loop {
            match self.sides.reserve(persona_id, start.thread.kind)? {
                Place::Granted => {
                    break Reserved {
                        sides: &self.sides,
                        persona_id,
                        kind: start.thread.kind,
                    };
                }
                Place::Evict(idlest) => {
                    self.sides.at("evict");
                    // A line that landed in it first keeps it: the next ask
                    // finds it working and picks another, or none.
                    self.park_if_idle(&idlest, None);
                }
            }
        };
        // What the thread was before, for a start that fails: an archived one
        // stays archived.
        let prior = self
            .link_of(&start.thread)
            .filter(|link| matches!(link.state, ThreadState::Closed(_)));

        // The thread is its own authority, not the session's: whatever the
        // teammate is granted now is what it gets, however long ago it began.
        let lease = lease_of(start.thread.kind, &persona_lease);
        // What the marker held stays on it while the agent starts, so that
        // the start can still reopen it, but only if it is one this harness
        // issued.
        let kept = start
            .saved
            .filter(|saved| {
                persona.backend_id != crate::driver::HOTLINE_BACKEND_ID
                    && saved.backend_id == persona.backend_id
            })
            .map(|saved| saved.session_id);
        let live = Arc::new(LiveSide {
            roster: Mutex::default(),
            id: start.thread.key.clone(),
            from_item: self
                .link_of(&start.thread)
                .and_then(|link| link.from_item)
                .or_else(|| {
                    start.handoff.as_ref().and_then(|handoff| {
                        self.inbox_request_owner(&handoff.request)
                            .item()
                            .map(str::to_owned)
                    })
                }),
            thread: start.thread,
            persona_id: persona_id.to_string(),
            title: Mutex::new(start.title),
            started: start.started,
            opener: start.opener,
            asked_in: start.asked,
            opened_with: start.opened_with,
            request: Mutex::new(None),
            cut: Mutex::new(None),
            steer: Mutex::new(Steer::None),
            steered: Mutex::default(),
            backend_id: persona.backend_id.clone(),
            up: OnceLock::new(),
            capability: lease,
            // Claimed for the start: a line said now is queued, not run.
            turns: Mutex::new(Turns {
                waiting: VecDeque::default(),
                running: true,
            }),
            last_used: Mutex::new(now_ms()),
            dispatched: Mutex::new(HashSet::default()),
            closed: Phase::default(),
            marking: Mutex::default(),
            archive_note: Mutex::new(None),
            reported: Mutex::new(None),
            saved: Mutex::new(kept),
            indexed: Mutex::new(None),
            warm: Mutex::new(None),
            home: Mutex::new(false),
            from_call: std::sync::atomic::AtomicBool::new(false),
            helpers: Mutex::new(Vec::new()),
        });
        {
            // Publication and revocation share this lock, so a stop or policy
            // change that lands during the start either refuses it here or
            // finds the thread and archives it.
            let _lifecycle = lock(&self.lifecycle);
            persona_lease.check()?;
            let mut inner = lock(&self.sides.inner);
            inner.live.insert(live.id.clone(), live.clone());
        }

        self.mark_side(&live, ThreadState::Live, None);
        let _ = self.info_changes.send(self.info(persona_id));
        let launch = Launch {
            side: live.clone(),
            persona,
            requested,
            fresh: start.fresh,
            prior,
            handoff: start.handoff,
        };
        Ok((live, launch))
    }

    /// Builds the agent of a published thread on a task of its own, and runs
    /// the lines that waited for it. A start that fails says so in the thread
    /// and puts it away: see [`Room::start_failed`].
    pub(super) fn launch(self: &Arc<Self>, launch: Launch) {
        self.launch_telling(launch, None);
    }

    /// [`Room::launch`], telling `ready` how the start went the moment the
    /// agent is up or could not be, before any line that waited for it runs.
    pub(super) fn launch_telling(
        self: &Arc<Self>,
        launch: Launch,
        ready: Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
    ) {
        let room = self.clone();
        let Ok(working) = self.lease() else {
            // The desk is stopping for an update: the thread keeps its place
            // as a parked one, and saying something in it starts it after.
            room.end_side(&launch.side, launch.put_away());
            return;
        };
        tokio::spawn(async move {
            let _working = working;
            let side = launch.side.clone();
            let started = room
                .start_agent(&side, launch.persona.clone(), launch.requested)
                .await;
            if let Some(ready) = ready {
                let _ = ready.send(started.clone());
            }
            match started {
                Ok(()) => {
                    let first = lock(&side.turns).next_line();
                    match first {
                        Some(line) => room.clone().run_queue(side, line).await,
                        None => {
                            let _ = room.info_changes.send(room.info(&side.persona_id));
                        }
                    }
                }
                Err(error) => room.start_failed(&launch, &error),
            }
        });
    }

    /// The slow half of a start: the agent is built and started for a
    /// published thread, and handed to it. Nothing here is waited for by
    /// whoever opened the thread.
    async fn start_agent(
        self: &Arc<Self>,
        side: &Arc<LiveSide>,
        persona: Persona,
        heard_from: i64,
    ) -> Result<(), String> {
        let title = lock(&side.title).clone();
        let mut agent = self
            .thread_agent(Opening {
                thread: side.thread.clone(),
                persona,
                title,
                opener: side.opener.clone(),
                lease: side.capability.clone(),
                heard_from: Some(heard_from),
            })
            .await?;
        let up = Up {
            driver: agent.driver.clone(),
            holder: agent.holder.clone(),
            told_name: Mutex::new(agent.told_name.clone()),
        };
        let _ = side.up.set(up);
        // The thread may have been ended while its agent was starting. The
        // agent is set before this looks, and `end_side` marks the thread
        // closed before it looks for the agent, so one of the two stops it.
        if side.closed.is_set() {
            self.let_go_of_computer(&side.persona_id, &agent.holder);
            return Err("This thread ended before its agent was ready.".to_string());
        }
        self.watch_side_activity(side, &mut agent);
        agent.keep();
        lock(&side.reported).clone_from(&agent.reported);
        let changed = {
            let mut saved = lock(&side.saved);
            let changed = *saved != agent.resumed;
            saved.clone_from(&agent.resumed);
            changed
        };
        if changed {
            self.mark_side(side, ThreadState::Live, None);
        }
        Ok(())
    }

    /// An agent that could not be started: the thread says so, and is put
    /// away rather than left waiting for one. A thread that had never run is
    /// closed as failed; one that had is parked, since its stream is whole and
    /// the next line said in it tries again, and one that was archived and
    /// being continued is archived again as it was. A handoff's sender is told too,
    /// as a handoff that could not start a thread would be.
    fn start_failed(&self, launch: &Launch, error: &str) {
        let side = &launch.side;
        if side.closed.is_set() {
            // Ended on purpose while it started, and already put away.
            return;
        }
        eprintln!("{} could not start a thread: {error}", launch.persona.name);
        // A call's agent started before anything was said goes back unseen:
        // the first line said starts it again and meets the failure there.
        if self.let_go_of_unused(side) {
            return;
        }
        let reason = format!(
            "{} could not start this thread: {error}",
            launch.persona.name
        );
        side.say(
            self,
            &TranscriptEvent::Notice {
                id: new_id(),
                ts: now_ms(),
                level: NoticeLevel::Error,
                text: reason.clone(),
            },
        );
        if launch.fresh {
            self.end_side(side, Ending::Close(End::Failed, Some(reason)));
        } else {
            self.end_side(side, launch.put_away());
        }
        if let Some(handoff) = &launch.handoff {
            let _ = self.set_exchange_reply(
                &handoff.key,
                &handoff.request,
                format!(
                    "{} could not start a thread for this: {error}",
                    launch.persona.name
                ),
                true,
            );
        }
    }

    /// Brings a thread whose agent is gone back from its marker. A parked
    /// thread is the one a line said to it wakes; an archived one only comes
    /// back when the person asks to continue it.
    ///
    /// The thread is answered as soon as it is published, still starting, with
    /// the [`Launch`] to run once the caller has said what it came back for.
    /// A thread that was live already has none.
    ///
    /// `handoff` is the exchange a colleague's handoff brings it back for,
    /// whose sender is told if the thread cannot start.
    pub(super) async fn wake_side(
        self: &Arc<Self>,
        side_id: &str,
        continuing: bool,
        handoff: Option<HandoffStart>,
    ) -> Result<(Arc<LiveSide>, Option<Launch>), String> {
        let _one_at_a_time = self.sides.waking.lock().await;
        self.wake_work(side_id, continuing, handoff).await
    }

    /// Where a work thread stands, once it has stopped moving: live with its
    /// agent, or with only what it stored. A thread that is ending is waited
    /// for, so a thread that is let go of while this looks is found parked
    /// (or archived), never as a link that says live with nothing behind it.
    async fn standing(&self, side_id: &str) -> Standing {
        loop {
            let ended = self.sides.ended.notified();
            tokio::pin!(ended);
            ended.as_mut().enable();
            match self.sides.get(side_id) {
                Some(side) if side.closed.is_set() => ended.await,
                Some(side) => return Standing::Live(side),
                None => {
                    return Standing::Stored(Box::new(self.link_of(&self.work_thread(side_id))));
                }
            }
        }
    }

    async fn wake_work(
        self: &Arc<Self>,
        side_id: &str,
        continuing: bool,
        handoff: Option<HandoffStart>,
    ) -> Result<(Arc<LiveSide>, Option<Launch>), String> {
        let link = match self.standing(side_id).await {
            Standing::Live(side) if side.capability.check().is_ok() => {
                return Ok((side, None));
            }
            Standing::Live(_) => return Err("That side thread is not live.".to_string()),
            Standing::Stored(link) => {
                (*link).ok_or_else(|| "There is no such side thread.".to_string())?
            }
        };
        match link.state {
            ThreadState::Parked => {}
            ThreadState::Closed(_) if continuing => {}
            ThreadState::Closed(_) => {
                return Err(
                    "That side thread is archived. Continue it to talk in it again.".to_string(),
                );
            }
            ThreadState::Live if link.thread.kind == ThreadKind::Call => {}
            ThreadState::Live => return Err("That side thread is not live.".to_string()),
        }
        let Some(persona_id) = link.persona_id else {
            return Err("That side thread could not be read.".to_string());
        };
        let (side, launch) = self.bring_up(
            &persona_id,
            Start {
                thread: link.thread,
                title: link.title,
                started: link.ts,
                opener: link.opener,
                fresh: false,
                saved: link.binding,
                handoff,
                asked: link.asked_in,
                opened_with: link.request,
            },
        )?;
        Ok((side, Some(launch)))
    }

    /// Archives a side thread, live or parked. Archiving one that is already
    /// archived is answered as done, so a second press is not an error. The
    /// person's End thread on one a teammate handed over ends that handoff
    /// too (`exchanges/ended.rs`).
    pub fn archive_side(
        &self,
        side_id: &str,
        by: SideEnd,
        result: Option<String>,
    ) -> Result<(), String> {
        if self.close_side(side_id, by, result)? && by == SideEnd::Person {
            self.person_ended(side_id);
        }
        Ok(())
    }

    /// Closes a live or parked thread, and says whether it was open.
    fn close_side(
        &self,
        side_id: &str,
        by: SideEnd,
        result: Option<String>,
    ) -> Result<bool, String> {
        // A thread that woke or ended between the look and the archive is
        // looked at again.
        for _ in 0..3 {
            if let Some(side) = self.sides.get(side_id) {
                if side.closed.is_parking() {
                    // Being let go of: it is archived once it is parked.
                    self.archive_once_parked(side_id, by, result);
                } else {
                    self.finish_side(&side, by.into(), result);
                }
                return Ok(true);
            }
            let Some(link) = self.link_of(&self.work_thread(side_id)) else {
                return Err("There is no such side thread.".to_string());
            };
            match link.state {
                ThreadState::Closed(_) => return Ok(false),
                ThreadState::Parked => {
                    if self.archive_parked(link, by.into(), result.clone()) {
                        return Ok(true);
                    }
                }
                ThreadState::Live => return Err("There is no such side thread.".to_string()),
            }
        }
        Err("That side thread kept changing; try again.".to_string())
    }

    fn archive_once_parked(&self, side_id: &str, by: SideEnd, result: Option<String>) {
        let Some(room) = lock(&self.me).upgrade() else {
            return;
        };
        let side_id = side_id.to_string();
        tokio::spawn(async move {
            // The park is done when the thread is no longer the one ending.
            room.standing(&side_id).await;
            let _ = room.close_side(&side_id, by, result);
        });
    }

    /// Lets go of a side thread's agent and keeps the thread open, as the
    /// sweep does for one nobody has spoken in: saying something in it brings
    /// an agent back. Parking one that is parked already is answered as done,
    /// and an archived one is refused, since it is not open.
    pub fn park_side_thread(&self, side_id: &str) -> Result<(), String> {
        if let Some(side) = self.sides.get(side_id) {
            // Parking lets go of the agent mid-thought, which would cut a turn
            // in flight: the person stops it or waits for its turn to end
            // first. Whether one runs is decided where the park is.
            if !self.park_if_idle(&side, None) {
                return Err("That thread is working; stop or wait for its turn first.".into());
            }
            if side.closed.is_closing() {
                return Err("That side thread is archived, so it cannot be parked.".to_string());
            }
            return Ok(());
        }
        match self
            .link_of(&self.work_thread(side_id))
            .map(|link| link.state)
        {
            Some(ThreadState::Parked) => Ok(()),
            Some(ThreadState::Closed(_)) => {
                Err("That side thread is archived, so it cannot be parked.".to_string())
            }
            Some(ThreadState::Live) | None => Err("There is no such side thread.".to_string()),
        }
    }

    /// The teammate saying it is done. The thread is archived when the turn
    /// it said so in ends, so its last message lands first.
    pub(crate) fn request_side_archive(&self, side_id: &str, summary: &str) -> Result<(), String> {
        let side = self.live_side(side_id)?;
        *lock(&side.archive_note) = Some(cut(summary, RESULT_CHARS));
        Ok(())
    }

    /// Answers a permission card raised inside a side thread.
    pub async fn answer_side_permission(
        &self,
        side_id: &str,
        request_id: &str,
        option_id: &str,
    ) -> Result<(), String> {
        let side = self.live_side(side_id)?;
        if !side
            .driver()
            .is_some_and(|driver| driver.answer_permission(request_id, option_id))
        {
            return Err("That request is no longer waiting for an answer.".to_string());
        }
        let id = Value::from(format!("perm:{request_id}"));
        let card = self
            .log
            .load(&StreamId::of_thread(&self.work_thread(side_id)).expect("work has a stream"))
            .into_iter()
            .find(|event| event.get("id") == Some(&id))
            .and_then(|event| serde_json::from_value::<TranscriptEvent>(event).ok());
        let Some(TranscriptEvent::Permission {
            id,
            request_id,
            title,
            options,
            from_item,
            ..
        }) = card
        else {
            return Ok(());
        };
        let decided_option_name = options
            .iter()
            .find(|option: &&PermissionOption| option.option_id == option_id)
            .map(|option| option.name.clone());
        side.say(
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
        Ok(())
    }

    /// The teammate's reaction to what the person last said in this thread.
    pub(crate) fn react_side(&self, side_id: &str, emoji: &str) -> Result<(), String> {
        let emoji = emoji.trim();
        if emoji.is_empty() || emoji.chars().count() > 4 || emoji.chars().any(char::is_alphanumeric)
        {
            return Err("react needs one emoji.".to_string());
        }
        let side = self.live_side(side_id)?;
        let stream = self
            .log
            .load(&StreamId::of_thread(&self.work_thread(side_id)).expect("work has a stream"));
        let line = stream
            .iter()
            .rev()
            .find(|event| event["kind"] == "user")
            .ok_or_else(|| "There is no message from the person to react to.".to_string())?;
        let TranscriptEvent::User {
            handoff_thread,
            id,
            ts,
            text,
            attachments,
            reactions,
            reply_to,
            about_item,
            scheduled,
            ring,
            receipt,
            client,
            client_desk,
        } = serde_json::from_value::<TranscriptEvent>(line.clone())
            .map_err(|error| format!("The last message could not be read: {error}"))?
        else {
            return Err("There is no message from the person to react to.".to_string());
        };
        let mut reactions = reactions.unwrap_or_default();
        if reactions.iter().any(|had| had == emoji) {
            return Ok(());
        }
        reactions.push(emoji.to_string());
        side.say(
            self,
            &TranscriptEvent::User {
                handoff_thread,
                id,
                ts,
                text,
                attachments,
                reactions: Some(reactions),
                reply_to,
                about_item,
                scheduled,
                ring,
                receipt,
                client,
                client_desk,
            },
        );
        Ok(())
    }

    /// Opens a link in the person's browser, only while they are at the
    /// desktop app: their last line in this thread came from it.
    pub(crate) async fn open_link_side(
        &self,
        side_id: &str,
        link: &str,
        browser: Option<&str>,
    ) -> Result<String, String> {
        let link = url::Url::parse(link.trim())
            .ok()
            .filter(|link| matches!(link.scheme(), "http" | "https"))
            .ok_or("open_link needs a full http or https link.")?;
        self.live_side(side_id)?;
        let here = self
            .log
            .load(&StreamId::of_thread(&self.work_thread(side_id)).expect("work has a stream"))
            .iter()
            .rev()
            .find(|event| event["kind"] == "user")
            .is_some_and(|event| {
                event.get("client").and_then(Value::as_str) == Some("desktop")
                    && event.get("clientDesk").is_none()
            });
        if !here {
            return Err("The person is not at this computer, so nothing was opened. Put the link in your reply instead.".into());
        }
        super::open_in_browser(link.as_str(), browser).await
    }

    /// Archives every thread this teammate has: its authority is gone, so
    /// their agents are. The person can continue them under what it has next.
    pub(super) fn drop_sides(&self, persona_id: &str) {
        for side in self.sides.of(persona_id) {
            self.finish_side(&side, End::Stopped, None);
        }
    }

    pub(super) fn drop_all_sides(&self) {
        for side in self.sides.all() {
            self.finish_side(&side, End::Stopped, None);
        }
    }

    /// What the room does with a thread's turn when it is stopping for a
    /// restart and the drain ran out: stop it, and say so in the thread.
    pub(super) fn interrupt_sides(&self) {
        for side in self.sides.all() {
            if !side.working() {
                continue;
            }
            lock(&side.turns).clear();
            if let Some(driver) = side.driver() {
                driver.cancel();
            }
            side.say(self, &TranscriptEvent::Notice {
                    id: new_id(),
                    ts: now_ms(),
                    level: NoticeLevel::Warn,
                    text: "Hotline restarted while this turn was running, so it was stopped. It was not run again: send it again if it still matters.".to_string(),
                },
            );
        }
    }

    fn live_side(&self, side_id: &str) -> Result<Arc<LiveSide>, String> {
        let side = self
            .sides
            .get(side_id)
            .filter(|side| !side.closed.is_set())
            .ok_or_else(|| "That side thread is not live.".to_string())?;
        side.capability.check()?;
        Ok(side)
    }

    /// The person's line, written to the thread and handed to its agent.
    /// Answers whether it waits behind the turn in flight.
    /// `told` is for the agent alone, after the person's words: what a
    /// helper is told of where its result goes.
    fn say_in_side(
        self: &Arc<Self>,
        side: &Arc<LiveSide>,
        text: &str,
        reply_to: Option<String>,
        attachments: Option<Vec<Attachment>>,
        told: Option<&str>,
    ) -> bool {
        let ts = now_ms();
        let client = crate::wire::commands::prompt_client();
        *lock(&side.last_used) = ts;
        self.name_side(side, text);
        let said_id = new_id();
        side.say(
            self,
            &TranscriptEvent::User {
                handoff_thread: None,
                id: said_id.clone(),
                ts,
                text: text.to_string(),
                attachments: attachments.clone(),
                reactions: None,
                reply_to,
                about_item: None,
                scheduled: None,
                ring: None,
                receipt: None,
                client: client.as_ref().map(|c| c.app),
                client_desk: client.as_ref().and_then(|c| c.desk.clone()),
            },
        );
        let person =
            super::marks::person(text, attachments.as_ref().is_some_and(|a| !a.is_empty()));
        let said = side.with_name_news(self, text);
        let said = match told {
            Some(told) => format!("{said}\n\n{told}"),
            None => said,
        };
        let voice = self.attached_voice(&side.thread);
        let interruption = voice
            .as_ref()
            .and_then(|origin| self.calls()?.take_interruption(&origin.call_id))
            .unwrap_or_default();
        let text = if voice.is_some() {
            format!(
                "{}\n\n{}\n\n{}",
                timed_from(ts, client.as_ref(), &said),
                interruption,
                self.call_instruction(&side.thread)
            )
        } else {
            timed_from(ts, client.as_ref(), &said)
        };
        // Speech on a call waits its turn, as it does in the main conversation:
        // the call has its own pace, and words spoken over a turn are not an
        // instruction typed into it.
        let steer = voice.is_none() && self.person_steers(side);
        let spoken = voice.is_some();
        self.queue_in_side(
            side,
            Line {
                call_inbox: false,
                return_for: None,
                said: Some((said_id, person)),
                voice,
                text: text.clone(),
                attachments: attachments.unwrap_or_default(),
                request: None,
                from: None,
                delivery: None,
                wake: false,
                steer,
            },
        );
        // Said while a turn runs: it joins that turn now, or says it waits.
        self.steer_into_work(side);
        let waits = side.waits_behind_turn(&text);
        if waits && !spoken {
            side.say(
                self,
                &TranscriptEvent::Notice {
                    id: new_id(),
                    ts: now_ms(),
                    level: NoticeLevel::Info,
                    text: if steer {
                        "This waits for the turn in flight to end: its agent can't take a message mid-turn.".into()
                    } else {
                        "This waits for the turn in flight to end: that turn is answering a colleague's question.".into()
                    },
                },
            );
        }
        waits
    }

    /// Hands a line to the thread's agent now, or behind the turn in flight.
    ///
    /// A thread that is being let go of when the line reaches it is not run
    /// in, and not refused: the line is carried to the thread's next agent.
    fn queue_in_side(self: &Arc<Self>, side: &Arc<LiveSide>, line: Line) {
        let queued = {
            let mut turns = lock(&side.turns);
            // Past the restart's spill no line starts or waits: the person's is
            // kept for the next start, and a colleague's is handed over again
            // from its exchange.
            if self.closing() {
                drop(turns);
                self.keep_late_in_thread(side, vec![line]);
                return;
            }
            if side.closed.is_parking() {
                drop(turns);
                self.reopen_with(side, line);
                return;
            }
            turns.claim(line)
        };
        let Some(queued) = queued else {
            return;
        };
        let Ok(working) = self.lease() else {
            lock(&side.turns).running = false;
            return;
        };
        let _ = self.info_changes.send(self.info(&side.persona_id));
        let room = self.clone();
        let side = side.clone();
        tokio::spawn(async move {
            let _working = working;
            room.run_queue(side, queued).await;
        });
    }

    /// Brings a thread that was parked under a line back for it, once it is
    /// parked, and hands it the line. A line that cannot be handed over fails
    /// to whoever asked, as one dropped by an ending does.
    fn reopen_with(self: &Arc<Self>, side: &Arc<LiveSide>, line: Line) {
        let room = self.clone();
        let side_id = side.id.clone();
        let persona_id = side.persona_id.clone();
        tokio::spawn(async move {
            let Ok(_working) = room.working() else {
                room.fail_dropped_lines(&persona_id, [line]);
                return;
            };
            let _admission = room.sides.waking.lock().await;
            match room.wake_work(&side_id, false, None).await {
                Ok((next, launch)) => {
                    room.queue_in_side(&next, line);
                    if let Some(launch) = launch {
                        room.launch(launch);
                    }
                }
                Err(error) => {
                    eprintln!("a line said as a thread was let go of was not carried: {error}");
                    room.fail_dropped_lines(&persona_id, [line]);
                }
            }
        });
    }

    /// Something that came back for this thread, in the thread: a colleague's
    /// answer, the person's answer to a card, the handoff that opened it. It is
    /// written to the thread's stream first, so it survives a restart and is
    /// heard once, and then handed to the agent behind the turn in flight.
    /// Delivering the same id twice delivers it once: one the thread's turns
    /// have begun on is not delivered again, but one that was saved and never
    /// reached a turn, because the desk stopped between the two, is handed to
    /// the agent that finds it, as the main conversation's is.
    ///
    /// A parked thread is brought back for it, and so is a closed one: the
    /// person answering a card in it is continuing it. `request` says the
    /// turn it starts answers a colleague's request, a handoff or a question,
    /// so what came of it is saved when the turn ends.
    pub(super) async fn deliver_into_work(
        self: &Arc<Self>,
        side_id: &str,
        id: &str,
        cause: DeliveryCause,
        from: DeliveryFrom,
        text: String,
        request: Option<RequestLine>,
    ) -> Result<(), String> {
        let _working = self.working()?;
        let _admission = self.sides.waking.lock().await;
        let (side, launch) = match self.live_side(side_id) {
            Ok(side) => (side, None),
            Err(_) => self.wake_work(side_id, true, None).await?,
        };
        // What came back is queued before the agent is started, so it is the
        // first thing the agent hears however fast the start goes.
        let delivered = (|| {
            let stream =
                StreamId::of_thread(&self.work_thread(side_id)).expect("work has a stream");
            let existing = self
                .log
                .load(&stream)
                .into_iter()
                .find(|event| event["id"] == id);
            if existing
                .as_ref()
                .is_some_and(|event| event["receipt"] == "read")
            {
                return Ok(());
            }
            if !lock(&side.dispatched).insert(id.to_string()) {
                return Ok(());
            }
            let ts = existing
                .as_ref()
                .and_then(|event| event["ts"].as_i64())
                .unwrap_or_else(now_ms);
            let wire = super::peers::delivery_wire(&cause, &text);
            *lock(&side.last_used) = now_ms();
            if existing.is_none() {
                side.say(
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
            self.queue_in_side(
                &side,
                Line {
                    call_inbox: false,
                    return_for: None,
                    said: None,
                    voice: None,
                    text: super::timed(ts, &wire),
                    attachments: Vec::new(),
                    request,
                    from: Some(from),
                    delivery: Some(id.to_string()),
                    wake: false,
                    steer: false,
                },
            );
            Ok(())
        })();
        if let Some(launch) = launch {
            self.launch(launch);
        }
        delivered
    }

    /// Hands a line kept across a restart back to its thread, bringing the
    /// thread back for it as a delivery does.
    pub(super) async fn resume_in_work(
        self: &Arc<Self>,
        side_id: &str,
        line: Line,
    ) -> Result<(), String> {
        let _admission = self.sides.waking.lock().await;
        let (side, launch) = match self.live_side(side_id) {
            Ok(side) => (side, None),
            Err(_) => self.wake_work(side_id, true, None).await?,
        };
        *lock(&side.last_used) = now_ms();
        self.queue_in_side(&side, line);
        if let Some(launch) = launch {
            self.launch(launch);
        }
        Ok(())
    }

    /// Whether this thread can be talked in without the person pressing
    /// Continue: it is live or parked.
    pub(super) fn work_is_open(&self, side_id: &str) -> bool {
        self.sides.get(side_id).is_some()
            || self
                .link_of(&self.work_thread(side_id))
                .is_some_and(|link| !matches!(link.state, ThreadState::Closed(_)))
    }
}

/// What the teammate last said in a thread, as a line.
fn last_words(events: &[Value]) -> Option<String> {
    events
        .iter()
        .rev()
        .find(|event| event["kind"] == "agent")
        .and_then(|event| event.get("text").and_then(Value::as_str))
        .map(|text| cut(text, RESULT_CHARS))
        .filter(|text| !text.is_empty())
}

/// The newest thing said in a thread, as a line for a list: the teammate's
/// last words, else the person's latest.
pub(crate) fn preview_line(events: &[Value]) -> Option<String> {
    last_words(events).or_else(|| {
        events
            .iter()
            .rev()
            .filter(|event| event["kind"] == "user")
            .find_map(|event| event.get("text").and_then(Value::as_str))
            .map(|text| cut(text, RESULT_CHARS))
            .filter(|text| !text.is_empty())
    })
}

/// The newest line said between two teammates, whichever of them said it,
/// the end of its message rather than its "On it.":
/// a pair's stream holds one as `user`, the other as `agent`, and a colleague's
/// delivery, so the last `agent` line can be far from the latest.
pub(crate) fn newest_line(events: &[Value]) -> Option<String> {
    events
        .iter()
        .rev()
        .filter(|event| matches!(event["kind"].as_str(), Some("user" | "agent" | "delivery")))
        .find_map(|event| event.get("text").and_then(Value::as_str))
        .and_then(|text| text.lines().rfind(|line| !line.trim().is_empty()))
        .map(|line| cut(line, RESULT_CHARS))
        .filter(|line| !line.is_empty())
}

/// The one line a closing note says about how it came out.
pub(super) fn outcome_line(note: &str) -> Option<String> {
    note.lines()
        .find_map(|line| line.strip_prefix("Outcome:"))
        .map(|outcome| cut(outcome, RESULT_CHARS))
        .filter(|outcome| !outcome.is_empty())
}

fn last_at(events: &[Value]) -> i64 {
    events
        .iter()
        .filter_map(|event| event.get("ts").and_then(Value::as_i64))
        .max()
        .unwrap_or_default()
}

/// Whether a card in the thread is waiting on the person: a permission, or a
/// request the teammate parked on them and went on.
pub(super) fn waiting_on(events: &[Value]) -> bool {
    events
        .iter()
        .any(|event| match event.get("kind").and_then(Value::as_str) {
            Some("permission") => event.get("decision").is_none(),
            Some("human_action" | "credential_ask" | "cookie_ask") => {
                event.get("status").and_then(Value::as_str) == Some("pending")
            }
            _ => false,
        })
}

mod activity;
mod brief;
mod ending;
mod helpers;
mod input;
mod listing;

#[cfg(test)]
mod tests;
