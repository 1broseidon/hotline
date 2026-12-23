//! The funnel, driven by a scripted driver.
//!
//! Nothing here talks to a model. What is under test is the part that would
//! be written twice if the session did not own it: what a driver update means
//! on the tape, in what order, and what the room says about the session while
//! it happens.

use super::prompt::said;
use super::*;
use crate::contract::SkillPolicy;
use crate::contract::{
    AttachmentKind, ChapterStatus, DeltaKind, HumanAnswer, McpPolicy, PermissionOption,
    PersonaComputer, PolicyMode, ScheduledJob, SessionCheckpoint,
};
use crate::driver::DriverInfo;
use crate::mcp::server::TeammateTools;
use crate::test_support::until;
use async_trait::async_trait;
use serde_json::json;
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::{Notify, Semaphore, mpsc, watch};

mod accounts;
mod archive;
mod call_turns;
#[cfg(unix)]
mod capture;
mod cards;
mod chapters;
mod chat;
#[cfg(unix)]
mod computer;
mod open_links;
mod plan;
mod posting;
mod preamble;
mod quiet_returns;
mod reactions;
mod reading;
#[cfg(target_os = "macos")]
mod real_computer;
mod restored;
mod run_state;
mod runs;
mod scheduled;
mod sent_files;
mod subagents;
mod switching;
mod turns;
mod voice;
mod warm_calls;

/// A driver that says what it was told to say.
///
/// Each prompt replays the next script, one update at a time, waiting for
/// `gate` between updates when the test asked for a pause it can cancel in.
/// The last script stands for every turn after it, so a test that does not
/// care which turn it is in writes one.
pub(crate) struct Scripted {
    turns: Vec<Vec<Update>>,
    /// How many turns have been asked for, which is how the next script is
    /// chosen.
    asked: Arc<Mutex<usize>>,
    /// One permit lets one update out, so a turn can be caught in the middle.
    /// `None` runs the script straight through.
    gate: Option<Arc<Semaphore>>,
    /// What a cancel produces, in place of the rest of the script.
    on_cancel: Vec<Update>,
    /// An agent that hears a cancel and goes on, as one that does not
    /// answer it does: only ending its process ends the turn.
    deaf: bool,
    /// The turn in flight's stop, made new by each prompt as a real driver's
    /// is: a cancel with no turn running is not carried into the next one.
    cancelled: Mutex<Arc<Notify>>,
    prompts: Arc<Mutex<Vec<String>>>,
    attachments: Arc<Mutex<Vec<Vec<Attachment>>>>,
    reaches: Arc<Mutex<Vec<Reach>>>,
    /// The agent's own id for the conversation, when this script is standing
    /// in for a child that issues one.
    session_id: Arc<Mutex<Option<String>>>,
    /// Whether that child says it reopened the conversation it was handed.
    restored: Arc<Mutex<bool>>,
    /// Permission requests this driver is waiting on, by request id.
    waiting: Arc<Mutex<Vec<String>>>,
    /// How many times the room asked this driver to stop, which is how a
    /// reattach proves the old one was cancelled rather than left running.
    cancels: Arc<Mutex<usize>>,
    info_changes: Option<watch::Sender<DriverInfo>>,
    /// The models the room offers, when this script stands in for Hotline
    /// Agent: its picker is read again from here whenever the room says so.
    room_models: Option<Arc<Mutex<Vec<ConfigChoice>>>>,
    /// Work this agent starts by itself, for the room to take once.
    unprompted: Arc<Mutex<Option<mpsc::UnboundedReceiver<mpsc::Receiver<Update>>>>>,
    /// Rows this agent writes with no turn open, for the room to take once.
    asides: Arc<Mutex<Option<mpsc::UnboundedReceiver<Update>>>>,
    wakes: Mutex<Option<mpsc::UnboundedReceiver<super::jobs::ProcessReturn>>>,
    /// Where each agent built on this script reports its subagents, in the
    /// order they subscribed, when the script stands in for a harness that
    /// reports them. `None` reports none.
    reporters: Option<Reporters>,
    /// Accepted steering returned for replay when the activity ends.
    unconsumed: Option<Unconsumed>,
    /// Steering the agent uses in the turn it joined, so nothing comes back.
    consumes: bool,
    /// Each line steered into a turn in flight, by its words.
    steered: Arc<Mutex<Vec<String>>>,
    /// Each prompt exactly as handed over, stamp and all.
    heard: Arc<Mutex<Vec<String>>>,
    /// Each retry, by its words, apart from the prompts it also counts as.
    retried: Arc<Mutex<Vec<String>>>,
    /// Each line said as one nobody waits on (`prompt_unasked`), by its
    /// words, apart from the prompts it also counts as.
    unasked: Arc<Mutex<Vec<String>>>,
    notes: Arc<Mutex<Vec<String>>>,
    /// One permit lets one start finish, so a start can be caught while the
    /// harness is still coming up. `None` starts at once.
    start_gate: Option<Arc<Semaphore>>,
    /// Why every start is refused, for a harness that cannot come up.
    start_error: Mutex<Option<String>>,
    /// Agents whose start is refused, by backend id, with why: one agent
    /// that cannot come up among others that can.
    refused_backends: Mutex<HashMap<String, String>>,
    /// Agents that come up signed out, by backend id, with the failure
    /// notice they start with, and the agent the last start was for.
    signed_out: Mutex<HashMap<String, String>>,
    last_started: Mutex<String>,
    /// The mode each agent's process takes as a launch flag, by backend id
    /// (Grok Build's Always approve), and the one the last start took.
    launch_modes: Mutex<HashMap<String, String>>,
    launched: Mutex<Option<String>>,
    /// The mode each agent's own settings bar, by backend id, and the one
    /// the last start was barred from.
    bars: Mutex<HashMap<String, String>>,
    barred: Mutex<Option<String>>,
    /// Each line handed over, by its words, with the agent the last start
    /// was for: which agent heard it.
    prompted_on: Arc<Mutex<Vec<(String, String)>>>,
    /// What reading a login's plan answers, how often it was read, and
    /// which logins, in order. The room reads it through [`Fake`].
    pub(super) plan: Arc<Mutex<Option<crate::contract::PlanUsage>>>,
    pub(super) plan_reads: Arc<std::sync::atomic::AtomicUsize>,
    pub(super) plan_logins: Arc<Mutex<Vec<(String, PlanRead)>>>,
    /// The models with their levels the same read answers.
    pub(super) catalog: Arc<Mutex<Option<crate::driver::acp::catalog::Catalog>>>,
    /// Each agent looked at out of band, in order, and whether a look
    /// says its offer changed.
    pub(super) looks: Arc<Mutex<Vec<String>>>,
    pub(super) look_changes: Arc<std::sync::atomic::AtomicBool>,
    /// What each ask says the agent did with Hotline's tools, in order, for
    /// a script standing in for a child; everything once these run out.
    seen: Arc<Mutex<std::collections::VecDeque<crate::driver::ToolsSeen>>>,
    /// How many prompts had been sent at each such ask.
    pub(super) prompts_at_seen: Arc<Mutex<Vec<usize>>>,
    /// Each session id an agent was told to route its requests by.
    pub(super) routes: Arc<Mutex<Vec<String>>>,
}

type Unconsumed = Arc<Mutex<Vec<(String, Vec<Attachment>)>>>;

/// Each subscriber's end of a harness's subagent reports, in the order the
/// room subscribed: one script stands in for every agent a room builds.
pub(super) type Reporters = Arc<Mutex<Vec<mpsc::UnboundedSender<crate::driver::SubagentReport>>>>;

impl Scripted {
    pub(super) fn new(script: Vec<Update>) -> Self {
        Self::turns(vec![script])
    }

    pub(crate) fn turns(turns: Vec<Vec<Update>>) -> Self {
        Self {
            turns,
            asked: Arc::new(Mutex::new(0)),
            gate: None,
            on_cancel: Vec::new(),
            deaf: false,
            cancelled: Mutex::new(Arc::new(Notify::new())),
            prompts: Arc::new(Mutex::new(Vec::new())),
            attachments: Arc::new(Mutex::new(Vec::new())),
            reaches: Arc::new(Mutex::new(Vec::new())),
            session_id: Arc::new(Mutex::new(None)),
            restored: Arc::new(Mutex::new(false)),
            waiting: Arc::new(Mutex::new(Vec::new())),
            cancels: Arc::new(Mutex::new(0)),
            info_changes: None,
            room_models: None,
            unprompted: Arc::new(Mutex::new(None)),
            asides: Arc::default(),
            wakes: Mutex::new(None),
            reporters: None,
            unconsumed: None,
            consumes: false,
            steered: Arc::new(Mutex::new(Vec::new())),
            heard: Arc::new(Mutex::new(Vec::new())),
            retried: Arc::new(Mutex::new(Vec::new())),
            unasked: Arc::default(),
            notes: Arc::default(),
            start_gate: None,
            start_error: Mutex::new(None),
            refused_backends: Mutex::new(HashMap::new()),
            signed_out: Mutex::new(HashMap::new()),
            last_started: Mutex::new(String::new()),
            launch_modes: Mutex::new(HashMap::new()),
            launched: Mutex::new(None),
            bars: Mutex::new(HashMap::new()),
            barred: Mutex::new(None),
            prompted_on: Arc::default(),
            plan: Arc::new(Mutex::new(None)),
            plan_reads: Arc::default(),
            plan_logins: Arc::default(),
            catalog: Arc::default(),
            looks: Arc::default(),
            look_changes: Arc::default(),
            seen: Arc::default(),
            prompts_at_seen: Arc::default(),
            routes: Arc::default(),
        }
    }

    /// A child that says it did this with Hotline's tools, one ask each.
    pub(super) fn seeing(self, seen: &[crate::driver::ToolsSeen]) -> Self {
        lock(&self.seen).extend(seen);
        self
    }

    /// An agent whose start-up waits for a permit, as a child's does while its
    /// process spawns and handshakes.
    pub(crate) fn slow_to_start(mut self, gate: Arc<Semaphore>) -> Self {
        self.start_gate = Some(gate);
        self
    }

    /// An agent that cannot be started, and says why.
    pub(super) fn failing_to_start(self, reason: &str) -> Self {
        *lock(&self.start_error) = Some(reason.to_string());
        self
    }

    /// An agent that can start work by itself: each receiver sent is one such
    /// activity, as the ACP driver hands over what a harness says between turns.
    pub(super) fn with_unprompted(self) -> (Self, mpsc::UnboundedSender<mpsc::Receiver<Update>>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        *lock(&self.unprompted) = Some(receiver);
        (self, sender)
    }

    /// An agent that writes rows with no turn open, as the ACP driver hands
    /// over a compaction its harness runs by itself between turns.
    pub(super) fn with_asides(self) -> (Self, mpsc::UnboundedSender<Update>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        *lock(&self.asides) = Some(receiver);
        (self, sender)
    }

    pub(super) fn with_wakes(self) -> (Self, mpsc::UnboundedSender<super::jobs::ProcessReturn>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        *lock(&self.wakes) = Some(receiver);
        (self, sender)
    }

    /// A harness that reports its own subagents, as Claude's adapter does:
    /// every agent built on this script subscribes, and the test reports as
    /// any one of them.
    pub(super) fn with_subagents(mut self) -> (Self, Reporters) {
        let reporters = Reporters::default();
        self.reporters = Some(reporters.clone());
        (self, reporters)
    }

    /// What a cancel produces, in place of the rest of the script.
    pub(super) fn on_cancel(mut self, updates: Vec<Update>) -> Self {
        self.on_cancel = updates;
        self
    }

    /// An agent that does not answer a cancel ([`Self::deaf`]).
    pub(super) fn ignoring_cancel(mut self) -> Self {
        self.deaf = true;
        self
    }

    pub(crate) fn gated(mut self, gate: Arc<Semaphore>) -> Self {
        self.gate = Some(gate);
        self
    }

    /// An agent that takes lines into the turn in flight, as a driver with
    /// active input does.
    pub(super) fn steerable(mut self) -> Self {
        self.unconsumed = Some(Arc::new(Mutex::new(Vec::new())));
        self
    }

    /// A steerable agent that uses each line in the turn it joined, as one
    /// does when the line arrives before the turn's last request.
    pub(super) fn consuming(mut self) -> Self {
        self.consumes = true;
        self.steerable()
    }

    pub(super) fn with_room_models(mut self) -> (Self, Arc<Mutex<Vec<ConfigChoice>>>) {
        let offered = Arc::new(Mutex::new(self.reported().models));
        self.room_models = Some(offered.clone());
        (self, offered)
    }

    fn reported(&self) -> DriverInfo {
        DriverInfo {
            agent_name: "Scripted".to_string(),
            models: vec![ConfigChoice {
                id: "anthropic/claude".to_string(),
                name: "Claude".to_string(),
                description: None,
                group: None,
                account: None,
                efforts: None,
                default_effort: None,
                fast: None,
                speeds: None,
            }],
            current_model_id: "anthropic/claude".to_string(),
            model_label: Some("Claude".to_string()),
            session_id: lock(&self.session_id).clone(),
            context_restored: *lock(&self.restored),
            ..DriverInfo::default()
        }
    }

    pub(super) fn with_info_changes(mut self) -> (Self, watch::Sender<DriverInfo>) {
        let (sender, _receiver) = watch::channel(DriverInfo::default());
        self.info_changes = Some(sender.clone());
        (self, sender)
    }

    /// The script for the turn now being asked for.
    fn next_script(&self) -> Vec<Update> {
        let mut asked = lock(&self.asked);
        let turn = *asked;
        *asked += 1;
        self.turns[turn.min(self.turns.len() - 1)].clone()
    }
}

#[async_trait]
impl Driver for Scripted {
    fn hotline_tools_seen(&self) -> crate::driver::ToolsSeen {
        lock(&self.prompts_at_seen).push(lock(&self.prompts).len());
        lock(&self.seen)
            .pop_front()
            .unwrap_or(crate::driver::ToolsSeen::IN_PROCESS)
    }

    fn route_with(&self, parent: &crate::driver::ParentRoute) {
        lock(&self.routes).push(parent.session.clone());
    }

    async fn start(&self, persona: &Persona) -> Result<DriverInfo, String> {
        if let Some(gate) = &self.start_gate {
            gate.acquire().await.expect("the gate closed").forget();
        }
        if let Some(reason) = lock(&self.start_error).clone() {
            return Err(reason);
        }
        if let Some(reason) = lock(&self.refused_backends)
            .get(&persona.backend_id)
            .cloned()
        {
            return Err(reason);
        }
        lock(&self.last_started).clone_from(&persona.backend_id);
        let barred = persona
            .mode_id
            .clone()
            .filter(|mode| lock(&self.bars).get(&persona.backend_id) == Some(mode));
        *lock(&self.launched) = persona.mode_id.clone().filter(|mode| {
            barred.is_none() && lock(&self.launch_modes).get(&persona.backend_id) == Some(mode)
        });
        *lock(&self.barred) = barred;
        Ok(self.reported())
    }

    fn launched_mode(&self) -> Option<String> {
        lock(&self.launched).clone()
    }

    fn barred_mode(&self) -> Option<String> {
        lock(&self.barred).clone()
    }

    fn startup_failure(&self) -> Option<String> {
        lock(&self.signed_out)
            .get(&*lock(&self.last_started))
            .cloned()
    }

    fn current_info(&self) -> Option<DriverInfo> {
        let offered = self.room_models.as_ref()?;
        let mut info = self.reported();
        info.models = lock(offered).clone();
        Some(info)
    }

    async fn retry(
        &self,
        text: String,
        attachments: Vec<Attachment>,
        reach: Reach,
    ) -> mpsc::Receiver<Update> {
        lock(&self.retried).push(words_of(&text));
        self.prompt(text, attachments, reach).await
    }

    async fn prompt_unasked(
        &self,
        text: String,
        attachments: Vec<Attachment>,
        reach: Reach,
    ) -> mpsc::Receiver<Update> {
        lock(&self.unasked).push(words_of(&text));
        self.prompt(text, attachments, reach).await
    }

    async fn prompt(
        &self,
        text: String,
        attachments: Vec<Attachment>,
        reach: Reach,
    ) -> mpsc::Receiver<Update> {
        lock(&self.heard).push(text.clone());
        lock(&self.prompted_on).push((lock(&self.last_started).clone(), words_of(&text)));
        lock(&self.prompts).push(words_of(&text));
        lock(&self.attachments).push(attachments);
        lock(&self.reaches).push(reach);
        let (sender, receiver) = mpsc::channel(64);
        let script = self.next_script();
        let on_cancel = self.on_cancel.clone();
        let gate = self.gate.clone();
        let cancelled = Arc::new(Notify::new());
        *lock(&self.cancelled) = cancelled.clone();
        tokio::spawn(async move {
            for update in script {
                if let Some(gate) = &gate {
                    let stop = cancelled.notified();
                    tokio::pin!(stop);
                    // A cancel made before a permit arrived wins over it. Left
                    // unchosen, the notified `stop` passes its wake on to the
                    // next turn to wait, which may be another session's on
                    // this same agent, as a chapter's swap leaves it.
                    tokio::select! {
                        biased;
                        () = &mut stop => {
                            for update in on_cancel {
                                let _ = sender.send(update).await;
                            }
                            return;
                        }
                        permit = gate.acquire() => { permit.expect("the gate closed").forget(); }
                    }
                }
                if sender.send(update).await.is_err() {
                    return;
                }
            }
        });
        receiver
    }

    fn steer(&self, text: String, attachments: Vec<Attachment>) -> bool {
        let Some(unconsumed) = &self.unconsumed else {
            return false;
        };
        lock(&self.steered).push(words_of(&text));
        if !self.consumes {
            lock(unconsumed).push((text, attachments));
        }
        true
    }

    fn note(&self, text: String) -> bool {
        lock(&self.notes).push(text);
        false
    }

    fn take_unconsumed(&self) -> Vec<(String, Vec<Attachment>)> {
        self.unconsumed
            .as_ref()
            .map(|inputs| std::mem::take(&mut *lock(inputs)))
            .unwrap_or_default()
    }

    fn cancel(&self) {
        // A permit, not a wake: the test cancels between updates, and a wake
        // nobody is waiting for yet is a wake that never happened.
        *lock(&self.cancels) += 1;
        if !self.deaf {
            lock(&self.cancelled).notify_one();
        }
    }

    async fn set_model(&self, model_id: &str) -> Result<DriverInfo, String> {
        let mut info = self.start(&persona("x")).await?;
        info.current_model_id = model_id.to_string();
        info.model_label = None;
        Ok(info)
    }

    fn subscribe_info(&self) -> Option<watch::Receiver<DriverInfo>> {
        self.info_changes
            .as_ref()
            .map(tokio::sync::watch::Sender::subscribe)
    }

    fn subscribe_wakes(&self) -> Option<mpsc::UnboundedReceiver<super::jobs::ProcessReturn>> {
        lock(&self.wakes).take()
    }

    fn subscribe_unprompted(&self) -> Option<mpsc::UnboundedReceiver<mpsc::Receiver<Update>>> {
        lock(&self.unprompted).take()
    }

    fn subscribe_asides(&self) -> Option<mpsc::UnboundedReceiver<Update>> {
        lock(&self.asides).take()
    }

    fn subscribe_subagents(
        &self,
    ) -> Option<mpsc::UnboundedReceiver<crate::driver::SubagentReport>> {
        let reporters = self.reporters.as_ref()?;
        let (sender, receiver) = mpsc::unbounded_channel();
        lock(reporters).push(sender);
        Some(receiver)
    }

    /// A card is answerable exactly once, the way a live request is.
    fn answer_permission(&self, request_id: &str, _option_id: &str) -> bool {
        let mut waiting = lock(&self.waiting);
        let Some(at) = waiting.iter().position(|id| id == request_id) else {
            return false;
        };
        waiting.remove(at);
        true
    }

    fn asking(&self) -> bool {
        !lock(&self.waiting).is_empty()
    }
}

/// What a run or a job's firing hands back of
/// [`driven_through_a_streaming_command`].
pub(super) const STREAMED_REPORT: &str =
    "Two tests fail.\n\nThe log is at https://ci.example/runs/7.";

/// A turn nobody watches that starts a streaming command, says its report
/// while the command still runs, and only then hears the command's progress
/// and its end. The line with a web address is said at once, and says the
/// line held before it, so the whole report is written before the command
/// is heard of again.
pub(super) async fn driven_through_a_streaming_command() -> runner::Driven {
    struct Unwatched;
    impl runner::Witness for Unwatched {
        fn write(&mut self, _: TranscriptEvent, _: bool) {}
    }
    let says = |id: &str, text: &str| Update::Message {
        kind: MessageKind::Agent,
        id: id.to_string(),
        text: text.to_string(),
    };
    let command = |title: &str| Update::ToolCall {
        call_id: "cmd".to_string(),
        title: title.to_string(),
        kind: "bash".to_string(),
    };
    let driver = Scripted::new(vec![
        says("m0", "On it."),
        command("cargo test"),
        says("m1", "Two tests fail."),
        says("m2", "The log is at https://ci.example/runs/7."),
        command("cargo test (finishing)"),
        Update::ToolResult {
            call_id: "cmd".to_string(),
            ok: true,
            output: "ok".to_string(),
            images: Vec::new(),
        },
        Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        },
    ]);
    let updates = driver
        .prompt(
            timed(now_ms(), "Run the tests."),
            Vec::new(),
            Reach::Workspace,
        )
        .await;
    runner::drive_updates(&driver, updates, None, None, &mut Unwatched).await
}

/// The words of a line a driver heard, once it is checked for the day and
/// time it was said: every line reaches a driver timed, so every test that
/// reads what a driver heard checks that, and reads the words.
pub(super) fn words_of(heard: &str) -> String {
    let words = stamped(heard);
    match super::index::split(&words) {
        Some((_, rest)) => words_of(rest),
        None => words,
    }
}

/// The words of a line a driver heard, the thread index it opens with kept:
/// what a test of the index or an aside reads.
pub(super) fn stamped(heard: &str) -> String {
    let (stamp, words) = heard
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("] "))
        .unwrap_or_else(|| panic!("a line reached the driver untimed: {heard}"));
    let stamp = stamp
        .strip_suffix(" · desktop")
        .or_else(|| stamp.strip_suffix(" · phone"))
        .or_else(|| {
            stamp
                .strip_suffix("'s window")?
                .split_once(" · desktop, from ")
                .map(|(date, _)| date)
        })
        .unwrap_or(stamp);
    assert!(
        chrono::NaiveDateTime::parse_from_str(stamp, "%a %d %b %Y, %H:%M").is_ok(),
        "not a local day and time: [{stamp}]"
    );
    words.to_string()
}

/// A conversation as a driver is seeded with it, each of the person's lines
/// checked for its time and read as its words.
pub(super) fn words(said: Vec<Said>) -> Vec<Said> {
    said.into_iter()
        .map(|line| match line {
            Said::User(heard) => Said::User(words_of(&heard)),
            agent @ Said::Agent(_) => agent,
        })
        .collect()
}

/// The models this room can reach, all of them scripted.
///
/// One driver for every session the room starts, so a rotation replays the
/// next turn of the same script; the preamble and the seeded conversation are
/// kept because they are what a fresh chapter's context is made of; and the
/// summariser gets whatever answer the test says a model gave.
pub(crate) struct Fake {
    driver: Arc<Scripted>,
    pub(super) preambles: Arc<Mutex<Vec<String>>>,
    /// Each preamble's standing part, in the same order.
    pub(super) standings: Arc<Mutex<Vec<String>>>,
    pub(super) seeds: Arc<Mutex<Vec<Vec<Said>>>>,
    /// Each agent's view of its teammate and the tools it was handed, in the
    /// order the room asked for them.
    views: Arc<Mutex<Vec<Persona>>>,
    tools: Arc<Mutex<Vec<TeammateTools>>>,
    /// The MCP servers each agent was handed beside Hotline's own, in order:
    /// a teammate's computer arrives here as its gate.
    mcps: Arc<Mutex<Vec<Vec<crate::mcp::McpServer>>>>,
    answer: Result<String, String>,
    /// The instructions the summariser was asked each note with, in order.
    pub(super) summarised: Arc<Mutex<Vec<String>>>,
    /// When set, the summariser does not answer until this is notified.
    hold_note: Arc<tokio::sync::Notify>,
    holding: std::sync::atomic::AtomicBool,
}

impl Fake {
    #[cfg(unix)]
    pub(crate) fn cookie_heard(&self) -> String {
        format!(
            "{:?} {:?} {:?}",
            lock(&self.preambles),
            lock(&self.seeds),
            lock(&self.driver.prompts)
        )
    }

    pub(super) fn cancel_count(&self) -> usize {
        *lock(&self.driver.cancels)
    }

    /// From now on every start is refused, for a harness that stops coming up.
    pub(crate) fn fail_starts(&self, reason: &str) {
        *lock(&self.driver.start_error) = Some(reason.to_string());
    }

    /// From now on a start on `backend_id` is refused; the others come up.
    pub(crate) fn refuse_backend(&self, backend_id: &str, reason: &str) {
        lock(&self.driver.refused_backends).insert(backend_id.to_string(), reason.to_string());
    }

    /// From now on a teammate in `mode_id` on `backend_id` has its process
    /// started in it, as Grok Build's Always approve is a launch flag.
    pub(crate) fn launch_in_mode(&self, backend_id: &str, mode_id: &str) {
        lock(&self.driver.launch_modes).insert(backend_id.to_string(), mode_id.to_string());
    }

    /// From now on `backend_id`'s own settings bar `mode_id`: a start in it
    /// is launched without it.
    pub(crate) fn bar_mode(&self, backend_id: &str, mode_id: &str) {
        lock(&self.driver.bars).insert(backend_id.to_string(), mode_id.to_string());
    }

    /// From now on `backend_id` comes up signed out, starting with this notice.
    pub(crate) fn sign_out_backend(&self, backend_id: &str, notice: &str) {
        lock(&self.driver.signed_out).insert(backend_id.to_string(), notice.to_string());
    }

    pub(crate) fn allow_starts(&self) {
        *lock(&self.driver.start_error) = None;
    }

    /// Makes the agents stand in for a child that issues this session id, and
    /// says whether it reopens a conversation it is asked to.
    pub(super) fn reporting(&self, session_id: &str, restored: bool) {
        *lock(&self.driver.session_id) = Some(session_id.to_string());
        *lock(&self.driver.restored) = restored;
    }

    /// The tools each agent was handed, in order.
    pub(crate) fn tools(&self) -> Vec<TeammateTools> {
        lock(&self.tools).clone()
    }

    /// The MCP servers the latest agent was handed beside Hotline's own.
    pub(crate) fn latest_mcps(&self) -> Vec<crate::mcp::McpServer> {
        lock(&self.mcps).last().cloned().unwrap_or_default()
    }

    /// What [`Self::latest_mcps`] answers, of every agent in order.
    pub(crate) fn every_mcps(&self) -> Vec<Vec<crate::mcp::McpServer>> {
        lock(&self.mcps).clone()
    }

    /// Each teammate view an agent was built for, in order.
    pub(super) fn views(&self) -> Vec<Persona> {
        lock(&self.views).clone()
    }

    /// Makes the driver treat this permission request as one it is waiting on.
    pub(super) fn awaiting(&self, request_id: &str) {
        lock(&self.driver.waiting).push(request_id.to_string());
    }

    /// The permission requests the driver is still waiting on.
    pub(super) fn waiting(&self) -> Vec<String> {
        lock(&self.driver.waiting).clone()
    }

    /// Every line any driver in this room has been handed, in order, without
    /// the thread index it opened with.
    pub(super) fn prompts(&self) -> Vec<String> {
        lock(&self.driver.prompts).clone()
    }

    /// Every line handed over, by its words, with the agent that heard it.
    pub(super) fn prompts_on(&self) -> Vec<(String, String)> {
        lock(&self.driver.prompted_on).clone()
    }

    /// The same lines whole: the thread index and its asides, then the words.
    pub(super) fn told(&self) -> Vec<String> {
        lock(&self.driver.heard)
            .iter()
            .map(|heard| stamped(heard))
            .collect()
    }

    /// Every line said as one nobody waits on, in order.
    pub(super) fn unasked(&self) -> Vec<String> {
        lock(&self.driver.unasked).clone()
    }

    /// Every line steered into a turn in flight, in order.
    pub(super) fn steered(&self) -> Vec<String> {
        lock(&self.driver.steered).clone()
    }

    /// A room whose summariser is asked and refused, which is the shape of
    /// every desk with no model set up.
    pub(crate) fn new(driver: Scripted) -> Arc<Fake> {
        Fake::answering(driver, Err("no model answered".to_string()))
    }

    pub(super) fn answering(driver: Scripted, answer: Result<String, String>) -> Arc<Fake> {
        Arc::new(Fake {
            driver: Arc::new(driver),
            preambles: Arc::new(Mutex::new(Vec::new())),
            standings: Arc::new(Mutex::new(Vec::new())),
            seeds: Arc::new(Mutex::new(Vec::new())),
            views: Arc::new(Mutex::new(Vec::new())),
            tools: Arc::new(Mutex::new(Vec::new())),
            mcps: Arc::new(Mutex::new(Vec::new())),
            answer,
            summarised: Arc::new(Mutex::new(Vec::new())),
            hold_note: Arc::new(tokio::sync::Notify::new()),
            holding: std::sync::atomic::AtomicBool::new(false),
        })
    }
}

#[async_trait]
impl Agents for Fake {
    fn agent(
        &self,
        persona: &Persona,
        preamble: String,
        standing: String,
        said: Vec<Said>,
        tools: TeammateTools,
        extra_mcp: Vec<crate::mcp::McpServer>,
    ) -> Result<Arc<dyn Driver>, String> {
        lock(&self.preambles).push(preamble);
        lock(&self.standings).push(standing);
        lock(&self.mcps).push(extra_mcp);
        lock(&self.seeds).push(said);
        lock(&self.views).push(persona.clone());
        lock(&self.tools).push(tools);
        Ok(self.driver.clone())
    }

    async fn complete(
        &self,
        _model_id: &str,
        system: &str,
        _prompt: &str,
    ) -> Result<String, String> {
        lock(&self.summarised).push(system.to_string());
        if self.holding.load(std::sync::atomic::Ordering::SeqCst) {
            self.hold_note.notified().await;
        }
        self.answer.clone()
    }

    async fn read_login(
        &self,
        backend_id: &str,
        how: PlanRead,
    ) -> crate::driver::acp::plan::LoginReading {
        self.driver
            .plan_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        lock(&self.driver.plan_logins).push((backend_id.to_string(), how));
        crate::driver::acp::plan::LoginReading {
            plan: lock(&self.driver.plan).clone(),
            catalog: lock(&self.driver.catalog).clone(),
        }
    }

    async fn look(&self, backend_id: &str) -> bool {
        lock(&self.driver.looks).push(backend_id.to_string());
        self.driver
            .look_changes
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// One provider key, so the room has a model to name the note's completion
/// with. Nothing here reaches a provider: every agent is a script.
pub(crate) struct DeskKeys;

impl ProviderKeys for DeskKeys {
    fn provider_auth(&self) -> HashMap<String, ProviderAuth> {
        HashMap::from([(
            "anthropic".to_string(),
            ProviderAuth::ApiKey("not-a-real-key".to_string()),
        )])
    }
}

/// The JSON a summariser answers with, as a model would write it.
pub(super) fn note_json(title: &str) -> Result<String, String> {
    Ok(format!(
        r#"{{"title": "{title}", "goal": "Get the crane moving", "outcome": "It moved.",
            "open_loops": ["oil the winch"], "decisions": [], "files": ["crane.log"],
            "tags": ["Crane", "harbour"], "status": "in-progress"}}"#
    ))
}

pub(super) fn scratch(name: &str) -> Log {
    let root = std::env::temp_dir().join(format!(
        "hotline-core-session-{name}-{}-{}",
        std::process::id(),
        now_ms()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    Log::open(root)
}

pub(crate) fn persona(id: &str) -> Persona {
    Persona {
        cwd_identity: None,
        node: None,
        id: id.to_string(),
        name: "Ada".to_string(),
        goal: "Keep the harbour running.".to_string(),
        avatar: None,
        team: None,
        bubble: None,
        backend_id: "hotline".to_string(),
        cwd: std::env::temp_dir().to_string_lossy().to_string(),
        reach: Some(Reach::Machine),
        model_id: None,
        mode_id: None,
        effort_id: None,
        config_choices: std::collections::BTreeMap::new(),
        effort_by_model: std::collections::BTreeMap::new(),
        harness_override: None,
        hop_notice: None,
        mcp_policy: McpPolicy {
            mode: PolicyMode::All,
            server_ids: Vec::new(),
        },
        skill_policy: SkillPolicy::default(),
        // Existing scheduler fixtures represent a teammate that has been
        // granted persistent work; revocation tests turn this off explicitly.
        background_work: true,
        web_search_policy: None,
        folders: None,
        computer: None,
        secrets: None,
        secret_grants: None,
        voice: None,
        face_seed: None,
        session_checkpoints: Vec::new(),
        last_session_id: None,
        created_at: 1_700_000_000_000,
        updated_at: 1_700_000_000_000,
        archived_at: None,
    }
}

pub(crate) fn enrol(log: &Log, persona: &Persona) {
    let mut event = serde_json::to_value(persona).unwrap();
    event
        .as_object_mut()
        .unwrap()
        .insert("kind".into(), "persona".into());
    log.append(&StreamId::Room, &event).unwrap();
}

/// `send` as `from` calls it, for a test that answers the first-contact card
/// it raises itself: the call's result when it needs no card, else, once its
/// items are kept, their ids and receivers, the call left waiting on the
/// card in a task of its own as the agent's call would be.
pub(crate) async fn send_past_card(
    room: &Arc<Room>,
    from: &str,
    arguments: Value,
) -> Result<Value, String> {
    let sender = room.teammate_named(from)?.id;
    let receivers = arguments["to"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|to| room.teammate_named(to.as_str()?).ok())
        .collect::<Vec<_>>();
    let mut before = std::collections::HashSet::new();
    for receiver in &receivers {
        for item in crate::store::inbox::of(&room.log, &receiver.id) {
            before.insert(item.id);
        }
    }
    let tools = TeammateTools::new(room, from);
    let sending = tokio::spawn(async move { tools.call("send", &arguments).await });
    loop {
        if sending.is_finished() {
            let sent = sending.await.expect("the send ran")?;
            return Ok(serde_json::from_str(&sent).unwrap());
        }
        let made: Vec<_> = receivers
            .iter()
            .filter_map(|receiver| {
                crate::store::inbox::of(&room.log, &receiver.id)
                    .into_iter()
                    .find(|item| item.from == sender && !before.contains(&item.id))
                    .map(|item| json!({ "id": item.id, "to": receiver.name, "held": item.held }))
            })
            .collect();
        if made.len() == receivers.len() && made.iter().any(|item| item["held"] == true) {
            return Ok(json!({ "sent": made }));
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A room with one teammate enrolled, on scripted agents, no session started.
/// A phone paired with the desk, so a push has somewhere to go.
pub(crate) fn pair_a_phone(room: &Room) {
    std::fs::write(
        room.log.root().join("remote.json"),
        json!({
            "desktopId": "desk-1",
            "host": "desk.local",
            "enabled": true,
            "grants": [{
                "device": {"id": "phone-1", "name": "Phone", "pairedAt": 0, "publicKey": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"},
                "push": {"token": "ExponentPushToken[phone]", "platform": "ios"}
            }]
        })
        .to_string(),
    )
    .unwrap();
}

fn room(name: &str, agents: Arc<Fake>) -> Arc<Room> {
    let log = scratch(name);
    enrol(&log, &persona("ada"));
    // No runtime and no releases endpoint: nothing here reaches the network.
    Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        agents,
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    )
}

/// The tape as a client is sent it: a thread's link is the marker its kind has
/// always had. What is stored is checked where it is the point.
fn tape(room: &Room, persona_id: &str) -> Vec<Value> {
    room.log
        .load(&StreamId::Tape(persona_id.to_string()))
        .into_iter()
        .map(crate::thread::Link::wire)
        .collect()
}

/// The chapter markers on the tape, oldest first.
fn markers(room: &Room, persona_id: &str) -> Vec<Value> {
    tape(room, persona_id)
        .into_iter()
        .filter(|event| event["kind"] == "chapter")
        .collect()
}

/// The event kinds on the tape, in the order they were written.
fn kinds(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|event| event["kind"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Waits for the conversation to hold `count` events, so a test never races
/// the task the turn runs on.
///
/// Chapter markers are left out: every session opens one, and a test about
/// what a turn writes should not have to count the room's bookkeeping. The
/// tests that are about chapters read [`markers`] instead.
async fn settled(room: &Room, persona_id: &str, count: usize) -> Vec<Value> {
    let events = || -> Vec<Value> {
        tape(room, persona_id)
            .into_iter()
            .filter(|event| event["kind"] != "chapter")
            .collect()
    };
    until(&format!("the tape reaches {count} events"), || {
        events().len() >= count
    })
    .await;
    events()
}

fn spoken_turn() -> Vec<Update> {
    vec![
        Update::Delta {
            kind: MessageKind::Thought,
            message_id: "m1".to_string(),
            text: "let me look".to_string(),
        },
        Update::Message {
            kind: MessageKind::Thought,
            id: "m1".to_string(),
            text: "let me look".to_string(),
        },
        Update::ToolCall {
            call_id: "c1".to_string(),
            title: "ls .".to_string(),
            kind: "ls".to_string(),
        },
        Update::ToolResult {
            call_id: "c1".to_string(),
            ok: true,
            output: "AGENTS.md".to_string(),
            images: Vec::new(),
        },
        Update::Delta {
            kind: MessageKind::Agent,
            message_id: "m2".to_string(),
            text: "one file".to_string(),
        },
        Update::Message {
            kind: MessageKind::Agent,
            id: "m2".to_string(),
            text: "one file".to_string(),
        },
        Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        },
    ]
}

/// A turn in which the agent says one thing. `tag` keeps the message id of one
/// turn apart from the next, because a tape folds by id.
fn saying(tag: &str, text: &str) -> Vec<Update> {
    vec![
        Update::Delta {
            kind: MessageKind::Agent,
            message_id: format!("m-{tag}"),
            text: text.to_string(),
        },
        Update::Message {
            kind: MessageKind::Agent,
            id: format!("m-{tag}"),
            text: text.to_string(),
        },
        Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        },
    ]
}

/// Waits for the driver to have been handed `count` lines, so a test never
/// races the task the turn runs on.
async fn heard(prompts: &Arc<Mutex<Vec<String>>>, count: usize) -> Vec<String> {
    until(&format!("the driver is handed {count} lines"), || {
        lock(prompts).len() >= count
    })
    .await;
    lock(prompts).clone()
}

/// A tape event, for a test that needs a conversation older than this run.
fn spoken(kind: &str, id: &str, ts: i64, text: &str) -> Value {
    json!({"kind": kind, "id": id, "ts": ts, "text": text})
}

fn write_tape(log: &Log, persona_id: &str, events: &[Value]) {
    for event in events {
        log.append(&StreamId::Tape(persona_id.to_string()), event)
            .unwrap();
    }
}

async fn until_state(room: &Room, persona_id: &str, want: SessionState) {
    until(&format!("the session reaches {want:?}"), || {
        room.info(persona_id).state == want
    })
    .await;
}

/// A teammate on a computer, the way one is started in a test: a scripted
/// runtime that plays `docker` and reports the port a fake computer serves
/// on. Answers the room, the fake agents (whose preambles say what the
/// teammate heard) and the workspace.
#[cfg(unix)]
pub(crate) struct ComputerRoom {
    pub(crate) room: Arc<Room>,
    pub(crate) agents: Arc<Fake>,
    pub(crate) root: std::path::PathBuf,
    pub(crate) cwd: std::path::PathBuf,
    /// How often the releases endpoint was asked.
    asked: Arc<std::sync::atomic::AtomicUsize>,
    /// Every set of secrets the fake computer was handed, in order.
    pub(crate) taken: crate::computer::guide::fake::Taken,
    /// The store the vault keeps its secrets in, and, for a room made
    /// with [`kept_computer_room`], its computers their attest keys.
    pub(crate) store: Arc<crate::credentials::MemoryStore>,
    /// Where the room asks for releases.
    releases_url: String,
}

/// The desk started again over `fixture`'s data root, store and runtime,
/// as a desk restart finds them: the same container running with the same
/// bearer, and nothing this process held in memory.
#[cfg(unix)]
pub(crate) fn reopened(fixture: &ComputerRoom) -> Arc<Room> {
    let log = Log::open(fixture.room.log.root());
    let vault =
        Arc::new(Vault::open_with_store(log.root(), log.clone(), fixture.store.clone()).unwrap());
    Room::with_agents_computers_and_vault(
        log,
        Arc::new(DeskKeys),
        fixture.agents.clone(),
        crate::computer::Computer::with_path(fixture.root.as_os_str())
            .with_releases(&fixture.releases_url)
            .with_store(fixture.store.clone()),
        Some(vault),
    )
}

/// [`computer_room`], its computers keeping their attest keys in the
/// room's store, as the desk's own do.
#[cfg(unix)]
pub(crate) async fn kept_computer_room(name: &str, release: Option<&str>) -> ComputerRoom {
    computer_room_with(name, release, TWO_RELEASES, true, true).await
}

/// `release` is what the fake computer claims to be (`None`: too old to
/// say); `releases` is the body the releases endpoint answers; `pinned`
/// gives the teammate its own image instead of the desk's choice.
#[cfg(unix)]
async fn computer_room(
    name: &str,
    release: Option<&str>,
    releases: &'static str,
    pinned: bool,
) -> ComputerRoom {
    computer_room_with(name, release, releases, pinned, false).await
}

/// `kept` gives the room's computers the room's store for their attest
/// keys. A pinned image is named for the release when that release splits
/// its users, as the desk makes a computer that splits, and `test` when
/// not.
#[cfg(unix)]
async fn computer_room_with(
    name: &str,
    release: Option<&str>,
    releases: &'static str,
    pinned: bool,
    kept: bool,
) -> ComputerRoom {
    use crate::computer::{Computer, fixtures, guide, releases as published};
    let root = fixtures::scratch(name);
    let cwd = root.join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    let (port, taken) = guide::fake::serve_taking(release).await;
    fixtures::fake_runtime(&root, port);
    std::fs::write(root.join("state"), "absent").unwrap();
    let (url, asked) = published::fake::serve(releases).await;
    let log = scratch(name);
    // A vault of the test's own, so a granted secret has somewhere to be
    // read from on its way to the machine.
    let store = Arc::new(crate::credentials::MemoryStore::default());
    let vault = Arc::new(Vault::open_with_store(log.root(), log.clone(), store.clone()).unwrap());
    let tag = release
        .filter(|release| crate::computer::splits_users(release))
        .unwrap_or("test");
    let mut ada = persona("ada");
    ada.cwd = cwd.to_string_lossy().into_owned();
    ada.computer = Some(PersonaComputer {
        workload: None,
        cpus: None,
        enabled: true,
        image: pinned.then(|| format!("hotline-computer:{tag}")),
        memory: None,
        pids: None,
        mounts: None,
    });
    enrol(&log, &ada);
    let agents = Fake::new(Scripted::new(Vec::new()));
    let mut computers = Computer::with_path(root.as_os_str()).with_releases(&url);
    if kept {
        computers = computers.with_store(store.clone());
    }
    let room = Room::with_agents_computers_and_vault(
        log,
        Arc::new(DeskKeys),
        agents.clone(),
        computers,
        Some(vault),
    );
    ComputerRoom {
        room,
        agents,
        root,
        cwd,
        asked,
        taken,
        store,
        releases_url: url,
    }
}

#[cfg(unix)]
const TWO_RELEASES: &str = r#"[{"tag_name":"v0.11.1"},{"tag_name":"v0.11.0"}]"#;

/// The notices on a teammate's tape, oldest first.
fn notices(room: &Room, persona_id: &str) -> Vec<String> {
    tape(room, persona_id)
        .iter()
        .filter(|event| event["kind"] == "notice")
        .map(|event| event["text"].as_str().unwrap().to_string())
        .collect()
}

#[cfg(unix)]
pub(crate) async fn secret_use_room(
    name: &str,
    release: &str,
    usage: crate::contract::SecretUse,
) -> ComputerRoom {
    let fixture = computer_room(name, Some(release), TWO_RELEASES, true).await;
    let vault = fixture.room.vault.as_ref().unwrap();
    for name in ["GH_PASSKEY", "OTHER_KEY"] {
        vault
            .set_shared(
                name,
                crate::vault::StoredSecret::Passkey {
                    r#use: usage,
                    rp_id: "github.com".into(),
                    credential_id: "aGVsbG8=".into(),
                    private_key: crate::computer::guide::fake::KEY_BASE64.into(),
                    user_handle: None,
                    user_name: None,
                    user_display_name: None,
                },
            )
            .unwrap();
    }
    vault
        .set_shared(
            "HN_LOGIN",
            crate::vault::StoredSecret::Login {
                r#use: usage,
                sites: vec!["https://news.ycombinator.com".into()],
                username: "person".into(),
                password: "private-password".into(),
                totp: None,
            },
        )
        .unwrap();
    let mut persona = fixture.room.persona("ada").unwrap();
    persona.secrets = Some(vec![
        "GH_PASSKEY".into(),
        "OTHER_KEY".into(),
        "HN_LOGIN".into(),
    ]);
    enrol(&fixture.room.log, &persona);
    fixture.room.start("ada").await.unwrap();
    fixture
}

#[cfg(unix)]
pub(crate) async fn cookie_offer_room(
    name: &str,
    firefox: bool,
) -> (ComputerRoom, tempfile::TempDir) {
    let profiles = tempfile::tempdir().unwrap();
    let candidate =
        crate::computer::cookies::lending::tests::candidate_fixture(profiles.path(), firefox);
    let fixture = cookie_offer_room_with_candidates(name, vec![candidate]).await;
    (fixture, profiles)
}

/// A teammate with no computer and the desk's browser, its session live, a
/// vault, and the person's Firefox signed in to porkbun.com. The browser is on no
/// page until the test puts it on one.
#[cfg(unix)]
pub(crate) async fn desk_browser_cookie_room(
    name: &str,
    browser: Arc<dyn crate::browser::DeskBrowser>,
) -> (Arc<Room>, tempfile::TempDir) {
    let profiles = tempfile::tempdir().unwrap();
    let log = scratch(name);
    enrol(&log, &persona("ada"));
    // A vault of the test's own, for a login given on the ask's Sign In.
    let vault = Arc::new(
        Vault::open_with_store(
            log.root(),
            log.clone(),
            Arc::new(crate::credentials::MemoryStore::default()),
        )
        .unwrap(),
    );
    let room = Room::with_agents_computers_and_vault(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(Vec::new())),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
        Some(vault),
    );
    *lock(&room.cookie_candidates) =
        vec![crate::computer::cookies::lending::tests::candidate_fixture(
            profiles.path(),
            true,
        )];
    room.install_browser(browser, &[]);
    room.start("ada").await.unwrap();
    (room, profiles)
}

#[cfg(unix)]
pub(crate) async fn cookie_offer_room_with_candidates(
    name: &str,
    candidates: Vec<crate::computer::cookies::Candidate>,
) -> ComputerRoom {
    let fixture = computer_room(name, Some("0.11.2"), TWO_RELEASES, true).await;
    *lock(&fixture.room.cookie_candidates) = candidates;
    fixture.room.start("ada").await.unwrap();
    *fixture.taken.pages.lock().unwrap() = vec![
        json!({"origin":"https://porkbun.com"}),
        json!({"origin":"https://account.porkbun.com"}),
        json!({"origin":"https://no-cookies.example"}),
    ];
    fixture
}
