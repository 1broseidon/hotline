//! What the room answers with: thread answers and summaries, targets, schedules,
//! the roster, and what an import did.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::*;

/// The answer to a card in a thread, by the kind of card it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub enum ThreadAnswer {
    Credential(CredentialAnswer),
    /// An option on a permission card.
    Permission {
        request_id: String,
        option_id: String,
    },
    /// A `request_human` card: done, or declined with a note the teammate
    /// hears word for word.
    Human {
        action_id: String,
        status: HumanAnswer,
        #[serde(default)]
        note: Option<String>,
    },
}

/// One thread as a list of every kind reads: what a person scanning them
/// needs, whichever kind each is. The kind is `thread.kind`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct ThreadSummary {
    pub thread: ThreadId,
    /// The teammate whose thread it is. A pair is listed with the first of its
    /// two, and `with` names the other; a pair with a teammate on a linked
    /// desk is listed with this desk's teammate.
    pub persona_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_persona_id: Option<String>,
    /// What to call `with`, when it is a teammate on a linked desk ("Lou on
    /// grizzly"): it is in no roster here for the window to read its name in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_name: Option<String>,
    /// What the thread is called: a work thread's or run's task, a call's
    /// title. A DM and a pair have none, and are named by who is in them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub state: LinkState,
    /// How a closed thread ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<End>,
    /// The teammate that opened it, when one did: "from Mack" on the row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opener: Option<SideOpener>,
    /// The handoff it serves no longer stands, as its link records: Stop
    /// exchange, a revocation or an unlink ended it. Absent while it stands.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub handoff_ended: bool,
    pub started_at: i64,
    /// The newest thing in the thread: what the window counts unread against.
    pub updated_at: i64,
    /// A turn of the thread is running right now.
    pub working: bool,
    /// A card in the thread is waiting for an answer.
    pub waiting: bool,
    /// The newest thing said in the thread, in a line: the teammate's last
    /// words, or what was asked when it has said none yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// What a closed thread came to, in a line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// What a run runs, when it is a command a harness left running rather
    /// than a subagent, as its link records: so a list says Command after
    /// the roster has let it go. Absent for a subagent and every other kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_kind: Option<RunKind>,
    /// For a job's thread that has fired: whether its latest firing posted
    /// to the chat. A quiet job's firing that found nothing says nothing
    /// there, and a list takes it for routine. Absent for every other
    /// thread, and for a job that has not fired.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub posted: Option<bool>,
}

/// What a subscription is a subscription to: a stream, or a view the core
/// maintains and nobody logs.
///
/// Externally tagged, so a stream reads as the word or the pair naming it —
/// `"room"`, `{"tape": "<personaId>"}`, `{"thread": "<key>"}`, `{"run":
/// "<runId>"}`, `{"view": "roster"}`, `{"schedules": "<personaId>"}` — which
/// is the shape the window would have written by hand. `{"thread": "<key>"}`
/// is a pair's, and stays so; any thread of any kind is `{"threadId": {"kind",
/// "key"}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum Target {
    Call(String),
    Room,
    Tape(String),
    /// A thread between two teammates, by its pair key. The name predates
    /// threads of every kind and means this for clients that know no other.
    Thread(String),
    /// Any thread, by kind and key: its own transcript and live words. For a
    /// DM it is the teammate's tape, and for a work thread, a run and a call
    /// the stream of that name.
    #[serde(rename = "threadId")]
    ThreadId(ThreadId),
    /// One subagent run's own transcript, by run id.
    Run(String),
    /// One side thread's own transcript and live words, by side id.
    Side(String),
    View(ViewName),
    /// One teammate's scheduled jobs and loops, by persona id, as
    /// `ScheduleEntry`s: the whole list on opening and the whole list again
    /// whenever it changes. The way a phone reads them, since the room stream
    /// that holds them is the desk's alone.
    Schedules(String),
    /// One teammate's inbox, by persona id, as an `InboxView`: the whole of
    /// it on opening and again whenever an item it holds or sent changes.
    Inbox(String),
    /// One teammate's living open loops, by persona id, as `OpenLoop`s: the
    /// whole list on opening and again whenever it changes.
    Loops(String),
}

/// One of a teammate's jobs as the schedules view shows it: what a person
/// reading the list needs, and nothing that decides what the job may do.
///
/// `name` is the job's label, the first breath of its prompt. `kind` is
/// `schedule` for once and `loop` for every `every` milliseconds, or at the
/// times its `calendar` names when it has one. `when` is a one-shot's
/// original time, milliseconds since the epoch. `nextAt` is when the desk
/// next means to fire it, also milliseconds since the epoch, and a plan
/// rather than a promise: a desk that is closed or asleep then fires it once
/// when it can, a fire that could not start tries again a minute later, a
/// loop on an interval counts its next interval from when a firing starts,
/// and a calendar loop's next is its next time on the desk's clock. A job's
/// firings are turns on its own thread, `{"kind": "job", "key": id}`.
/// `lastPost` is what it last posted to the chat. A job that has fired for
/// the last time, been cancelled or met its goal is still listed, with
/// `endedAt`, because its thread stays readable; `schedule.cancel` on an
/// ended job takes it off the list. `without` is what the teammate left out
/// of the job's permission set when it made it, so a person can see a job
/// is a narrowed clone; it is read here, and decided on the job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct ScheduleEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_on_move: Option<bool>,
    /// A durable slot claim. If interrupted, leave this job paused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatching: Option<i64>,
    pub id: String,
    pub persona_id: String,
    pub name: String,
    pub kind: ScheduleKind,
    /// What the teammate is asked when the job fires.
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<i64>,
    /// A calendar loop's time of day and days, on the desk's clock. Such a
    /// loop also carries a day as `every`, for a reader that knows only that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar: Option<Calendar>,
    pub next_at: i64,
    /// Present and true when the job was asked to say nothing in the chat
    /// unless it finds something worth saying.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet: Option<bool>,
    /// Present and true for a plain reminder, which posts its prompt and
    /// does no work.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reminder: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_post: Option<JobPost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub without: Option<Vec<Ability>>,
    /// The latest run of a loop skipped for starting more than two hours
    /// after its time, which moved the loop on to its next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<SkippedRun>,
    /// Whom the job's last run is waiting on for a reply, by name, as a list
    /// says it: "Waiting on Huck". Absent while it is not waiting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaiting: Option<Vec<String>>,
    /// The inbox item whose quiet turn made the job, when one alone woke it
    /// (`ScheduledJob::from_item`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_item: Option<String>,
}

/// The views the core maintains. One so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum ViewName {
    Roster,
    /// Pending and running operations on this computer. Local desktop only.
    #[serde(rename = "computerAccess")]
    ComputerAccess,
    /// The cards of teammates on other desks asking to work on this
    /// desk. Its own window, the owner's phone and a desktop of the Space.
    #[serde(rename = "deskAsks")]
    DeskAsks,
    /// The cards answered lately here, with who answered each
    /// (`DeskAnswered`). The same seats as `deskAsks`, on a desk whose
    /// hello says `deskWork`.
    #[serde(rename = "deskAnswers")]
    DeskAnswers,
    /// Live `SpaceMembersAnswer` (including `SpaceSnapshot` v2) pushed on
    /// every membership change (`spaceMembersPush`).
    #[serde(rename = "spaceMembers")]
    SpaceMembers,
}

/// One row of the roster view: who the teammate is, the last thing either
/// side said, and what its session is doing.
///
/// Three sources — the room stream, the tape's tail, the live session — that
/// the window would otherwise have to join for itself on every change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct RosterEntry {
    /// The teammate, with `allowedSenders: []` for the phone before 0.51
    /// ([`crate::persona::NoSenders`]); the window reads `always`.
    #[serde(serialize_with = "crate::persona::serve_persona")]
    #[ts(type = "Persona & { allowedSenders?: [] }")]
    pub persona: Persona,
    /// Absent for a teammate that has never spoken.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<Preview>,
    /// The preview's `at`, kept beside it so the window can count unread
    /// without opening every tape.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<i64>,
    /// The words beside the teammate's mark: its own from `activity`, else
    /// the desk's plain account of the turn ("Getting started", "Thinking",
    /// "Working on it"), and while it waits on its helpers what it said it
    /// waits on or how many are working. Absent, not null, when it neither
    /// works nor has a helper running.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// A card on this tape is still waiting on the person: a permission with
    /// no decision, or a `request_human` or passkey card still pending.
    ///
    /// On the row so a phone can say "Needs you" for every teammate on
    /// every desk from one roster, without opening each tape. Always
    /// written, so a phone can tell `false` from a desk that predates it.
    pub waiting: bool,
    /// Its picture is being drawn: the face shows it is on its way rather
    /// than leaving the initial looking final.
    #[serde(default)]
    pub drawing: bool,
    /// Where this teammate is pinned on the desk, 0-based, absent when it is
    /// not. On the row so a companion phone, which cannot read settings, sees
    /// the same pins as the desk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<u8>,
    /// Where this teammate stands in the desk's own order of its team
    /// (`teamOrder`), 0-based, absent when the desk has not placed it. A
    /// teammate with no place is listed after those with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<u32>,
    /// This teammate is the desk's lead. Absent when it is not, so a client
    /// that predates the role reads the row as it always did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub lead: bool,
    /// Each sender's Always to hand this teammate work, in force now or
    /// suspended, oldest first: what Permissions › Collaboration lists.
    /// Absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<AlwaysGrant>>", optional)]
    pub always: Vec<AlwaysGrant>,
    /// Subagents this teammate has running, oldest first, so the
    /// conversation can show them without scrolling back to their lines.
    /// Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<RunningSubagent>>", optional)]
    pub subagents: Vec<RunningSubagent>,
    /// Side threads this teammate has live, oldest first. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<RunningSide>>", optional)]
    pub sides: Vec<RunningSide>,
    /// The jobs of this teammate with a turn running right now, by id: a
    /// firing, or a line the person said in the job's thread. Absent when
    /// there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub working_jobs: Vec<String>,
    /// Call threads with a turn in flight. An open call between turns is
    /// not working. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub working_calls: Vec<String>,
    /// How many asides this teammate has been left that no turn of its has
    /// heard yet (`aside.list` lists them). Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asides: Option<u32>,
    /// How many of them the person has not read among its notes yet
    /// (`aside.seen` marks them). Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asides_new: Option<u32>,
    /// How many open items in this teammate's inbox it has not read yet
    /// (`inbox.list` lists them). Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbox: Option<u32>,
    pub session: SessionInfo,
}

/// A subagent, or a command its harness left running in the background,
/// still running, as its teammate's roster row lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct RunningSubagent {
    pub run_id: String,
    /// The short label the teammate gave the task.
    pub title: String,
    pub started_at: i64,
    /// What runs: a subagent, or a command its harness sent to the
    /// background. Absent for a subagent, so a client that predates it reads
    /// the row as it did.
    #[serde(default, skip_serializing_if = "RunKind::is_subagent")]
    #[ts(as = "Option<RunKind>", optional)]
    pub kind: RunKind,
    /// What the run did last, in one short line: its latest step as a
    /// glance says it ("Read Dock.tsx"), or the first clause of its latest
    /// words in quotes. Kept as the run's stream is written, so every
    /// surface that lists the run can say what it is doing without opening
    /// it. Absent until it has done or said anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_step: Option<String>,
    /// How many steps (tool calls) the run has taken so far. Absent before
    /// its first, so a row from a desk that predates it reads as none.
    #[serde(default, skip_serializing_if = "crate::inbound::is_zero")]
    #[ts(as = "Option<u32>", optional)]
    pub steps: u32,
    /// The command a shell run runs, as its harness titled it. Absent for a
    /// subagent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub command: Option<String>,
    /// The model the run works on, as its teammate's picker names it, when
    /// the desk knows it: a run of Hotline's own is on the model its
    /// teammate was on when it started. Absent for a harness's subagent,
    /// whose harness does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    /// The person can stop the run (`thread.cancel` on it). A run of
    /// Hotline's own can be; a harness's subagent cannot, since its harness
    /// has no way to stop one run. Absent when it cannot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub stoppable: bool,
}

/// What a run is. A subagent works the task with a model of its own; a
/// shell run is a command its harness sent to the background, running past
/// the turn that started it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum RunKind {
    #[default]
    Subagent,
    Shell,
}

impl RunKind {
    pub fn is_subagent(&self) -> bool {
        *self == RunKind::Subagent
    }
}

/// A side thread still live, as its teammate's roster row lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct RunningSide {
    pub side_id: String,
    pub title: String,
    pub started_at: i64,
    /// A turn of the thread is running right now.
    pub working: bool,
}
