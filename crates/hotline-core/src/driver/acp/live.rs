//! What one connection to the child holds, and the pen that writes the agent's
//! words onto the tape. Every handler on the connection shares one [`Live`].

use super::*;

/// Everything one connection owns, shared with the handlers running on it.
#[derive(Default)]
pub(super) struct Live {
    pub(super) auth_succeeded: AtomicBool,
    pub(super) auth_methods: Mutex<Vec<acp::AuthMethod>>,
    pub(super) auth: Mutex<Option<Arc<crate::driver::auth::Attempt>>>,
    pub(super) terminal_done: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub(super) connection: Mutex<Option<ConnectionTo<Agent>>>,
    pub(super) connection_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Hotline's own tools for this child, on a loopback endpoint of their
    /// own. They live as long as the connection: a child that dies takes
    /// them with it, ending every MCP session it opened on them.
    pub(super) served: Mutex<Option<Served>>,
    /// What the child did on the endpoint it was last handed, kept past the
    /// endpoint so a turn that ends with the child can still be read.
    pub(super) hotline_use: Mutex<Option<Arc<crate::mcp::server::EndpointUse>>>,
    pub(super) session: Mutex<Session>,
    /// The latest picker metadata the harness advertised. A watch keeps
    /// notifications separate from the transcript update stream; the room
    /// decides whether the snapshot still belongs to its current session.
    pub(super) info_changes: Mutex<Option<watch::Sender<DriverInfo>>>,
    /// Where the running turn's updates go. `None` between turns.
    pub(super) updates: Mutex<Option<mpsc::Sender<Update>>>,
    /// Where the session takes work the agent starts by itself between
    /// turns, once it has asked to (see [`Driver::subscribe_unprompted`]).
    unprompted: Mutex<Option<mpsc::UnboundedSender<mpsc::Receiver<Update>>>>,
    /// Set while `updates` belongs to such work rather than to a prompt.
    pub(super) unprompted_open: Mutex<Option<Unprompted>>,
    /// The message being streamed, buffered so the tape gets whole messages.
    pub(super) open: Mutex<Option<OpenMessage>>,
    /// The last state written for each tool call. An update carries only what
    /// changed, so without somewhere to merge into, a status change arrives as
    /// a payload of blanks and erases the title.
    pub(super) tools: Mutex<HashMap<String, ToolLine>>,
    /// Where the agent's subagents are reported, once the session has asked
    /// (see [`Driver::subscribe_subagents`]).
    subagent_reports: Mutex<Option<mpsc::UnboundedSender<SubagentReport>>>,
    /// The subagent sessions the agent has announced and not yet ended, by
    /// their session id, each with its own open message and tool calls.
    pub(super) children: Mutex<HashMap<String, Arc<Scribe>>>,
    /// The commands the agent sent to the background and that have not yet
    /// ended, by their tool call id: each is reported as a run until its
    /// terminal closes (see [`Live::backgrounded`]).
    tasks: Mutex<std::collections::HashSet<String>>,
    /// The commands an Antigravity turn has announced and not yet closed, by
    /// their tool call id (see [`Live::end_commands`]).
    commands: Mutex<std::collections::HashSet<String>>,
    /// The last title each subagent was announced under, by its session:
    /// one resumed later is announced again, often with no title.
    titles: Mutex<HashMap<String, String>>,
    /// The helpers Antigravity's steps say its session started, which it
    /// never announces ([`super::antigravity`]).
    pub(super) helpers: Mutex<super::antigravity::Helpers>,
    /// What the running turn has said, while the agent is Antigravity.
    pub(super) said: Mutex<super::antigravity::Said>,
    /// The desk tools' calls this session let Antigravity run without a
    /// card, and whether it still may (see [`super::antigravity::DeskApprovals`]).
    pub(super) desk_approvals: Mutex<super::antigravity::DeskApprovals>,
    /// What the start found worth a warning on the tape, each said once
    /// ([`super::antigravity::environment_notice`]).
    pub(super) start_notices: Mutex<Vec<String>>,
    /// What the start says quietly on the tape, once each.
    pub(super) start_infos: Mutex<Vec<String>>,
    /// The mode the teammate's record names that the start did not launch
    /// in, because the agent's own settings bar it.
    pub(super) barred_mode: Mutex<Option<String>>,
    /// Permission requests waiting on a person, by the id their card carries.
    pub(super) pending: Mutex<HashMap<String, Asked>>,
    /// `session/load` replays the whole history, and `session/resume` may
    /// speak while it reopens; nothing is written while either runs, or every
    /// restart would duplicate the conversation onto the tape, or open an
    /// activity of the agent's own that nothing ends.
    pub(super) replaying: AtomicBool,
    /// Whether this connection has been told what kind of room it is in, or
    /// found the session it reopened already holds it. Per-connection, so a
    /// restarted backend hears it again unless its session is known to hold
    /// it, and a resumed one does not hear it twice in the same conversation.
    pub(super) briefed: AtomicBool,
    /// Whether the agent compacted its context after it was briefed: the
    /// briefing went with the rest, and the next prompt says its standing
    /// part again (see [`Live::compacted`]).
    pub(super) compacted: AtomicBool,
    /// Where whether the open session holds its briefing is kept, for a
    /// backend whose compaction Hotline sees (see `briefing::record`).
    pub(super) record: Mutex<Option<PathBuf>>,
    /// The backend this connection runs, for the compaction it signals.
    pub(super) backend_id: String,
    /// Whether the agent's process was started in Always approve (Grok
    /// Build's flag): the mode it reports goes through `modes::current`
    /// with it, and a permission request that still comes is logged by its
    /// shape (`translate::ask_permission`) and raised as a card all the same.
    pub(super) launched_always_approve: AtomicBool,
    /// The conversation's own compactions (see `compaction`).
    pub(super) compaction: Mutex<super::compaction::Compactions>,
    /// Told when a compaction ends, for whatever waits to be steered in.
    pub(super) compaction_over: tokio::sync::Notify,
    /// Where the session writes a row the agent sends with no turn open (see
    /// [`Driver::subscribe_asides`]).
    asides: Mutex<Option<mpsc::UnboundedSender<Update>>>,
    /// The message and tool calls of what is written aside.
    aside: Scribe,
    /// Where this connection is in its life; see [`Lifecycle`].
    pub(super) state: Mutex<Lifecycle>,
    pub(super) cancelled: AtomicBool,
    /// The agent has answered the prompt whose turn is still being closed. What
    /// it asks from here on is no turn's. Read and written under `updates`.
    turn_answered: AtomicBool,
    /// Whether the start under way has reached the child: its process could
    /// not be spawned, or the first request was written to it. A start that
    /// fails before this failed on Hotline's side (a workspace or capability
    /// check), as it would on any Codex, so it never falls back
    /// (`codex_path::start_falling_back`). Cleared as each start begins.
    pub(super) reached_child: AtomicBool,
    /// Whether the agent says for itself if it is signed in (`auth/status`).
    pub(super) says_who: AtomicBool,
    /// Whether the agent takes a line into a running turn. Offered at
    /// `initialize`, and withdrawn if the agent then refuses the method.
    pub(super) steerable: Mutex<Option<Steering>>,
    /// Where a line sent during the running turn goes. Open only while a
    /// `session/prompt` is out and not stopped; the rest of the time `steer`
    /// says no and the session keeps the line queued.
    pub(super) steering: Mutex<Option<Lane>>,
    /// Stop closed a Grok session to discard its queued correction. Reopen
    /// that session on the next prompt, never as an unsolicited turn.
    pub(super) grok_closed: AtomicBool,
    /// Lines let into a turn that the agent did not take, handed back to the
    /// session to be said as prompts of their own.
    pub(super) unconsumed: Mutex<Vec<Line>>,
    pub(super) history: Mutex<Vec<String>>,
    pub(super) stderr: Mutex<VecDeque<String>>,
}

/// Where one connection to the child is in its life.
///
/// One state, moved only by the named methods on [`Live`], so no combination
/// of flags can say a connection is both healthy and gone. Anything that is
/// not `SessionOpen` and not mid-start is a state the next prompt restarts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Lifecycle {
    /// Nothing has been started.
    #[default]
    Unstarted,
    /// The child exists and the handshake is running.
    Spawning,
    /// The agent answered `initialize`; no session is open yet.
    Initialized,
    /// A session is open: prompts go through.
    SessionOpen,
    /// The connection cannot take a prompt. `notice` is the sentence a person
    /// reads when the start itself failed (a stalled start, a sign-in the
    /// agent wants); `None` is a failure found while running.
    Failed { notice: Option<String> },
}

/// Clears the replay flag when dropped, so a `session/load` whose future is
/// dropped (the start bound, a cancelled sign-in) cannot leave the connection
/// deaf to everything the agent says afterwards.
pub(super) struct Replay<'a>(&'a AtomicBool);

impl<'a> Replay<'a> {
    pub(super) fn begin(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self(flag)
    }
}

impl Drop for Replay<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Work the agent took up without being prompted: which one, and when it
/// last said anything.
pub(super) struct Unprompted {
    pub(super) generation: u64,
    pub(super) last: std::time::Instant,
}

/// What the agent said about the conversation it opened.
#[derive(Default)]
pub(super) struct Session {
    pub(super) id: Option<SessionId>,
    pub(super) info: DriverInfo,
    /// The config option ids the model and mode pickers came from, when they
    /// arrived as generic config options rather than as ACP's dedicated
    /// `modes` field. Switching then goes through `session/set_config_option`.
    pub(super) model_config: Option<String>,
    pub(super) mode_config: Option<String>,
    /// Whether the current mode came from ACP's dedicated `modes` field.
    /// Generic config updates must not let a ThoughtLevel or hidden Mode
    /// selector replace that identity.
    pub(super) dedicated_modes: bool,
}

pub(super) struct OpenMessage {
    id: String,
    kind: MessageKind,
    text: String,
    /// The agent's own id for the message, when it sends one.
    from: Option<String>,
}

/// A tool call as the transcript last saw it.
pub(super) struct ToolLine {
    pub(super) files: Vec<crate::contract::ChangedFile>,
    pub(super) title: String,
    pub(super) kind: String,
    /// The first path the call named, which is the detail a permission answer
    /// usually turns on.
    pub(super) location: Option<String>,
}

/// One permission request waiting on a person.
pub(super) struct Asked {
    pub(super) answer: oneshot::Sender<Option<String>>,
    pub(super) asker: Asker,
}

/// What a permission request waits with, which is what ends it unanswered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Asker {
    /// The turn in flight, and the request goes with it.
    Turn,
    /// One of the agent's helpers, by its session: it works on past the turn
    /// that started it, so only its own end takes the request with it.
    Helper(String),
    /// The conversation, with no prompt out.
    BetweenTurns,
}

/// What a subagent's session has open: the conversation's own lives on
/// [`Live`].
#[derive(Default)]
pub(super) struct Scribe {
    open: Mutex<Option<OpenMessage>>,
    pub(super) tools: Mutex<HashMap<String, ToolLine>>,
}

/// Where translated updates are written: the conversation's running turn, or
/// one of the agent's subagents, each with the message and tool calls it has
/// open.
pub(super) struct Pen<'a> {
    pub(super) live: &'a Live,
    pub(super) open: &'a Mutex<Option<OpenMessage>>,
    pub(super) tools: &'a Mutex<HashMap<String, ToolLine>>,
    pub(super) child: Option<&'a str>,
    /// Writes onto the tape outside any turn (see [`Live::write_aside`]).
    aside: bool,
}

impl Live {
    pub(super) fn for_backend(backend_id: &str) -> Self {
        Self {
            backend_id: backend_id.to_string(),
            ..Self::default()
        }
    }

    /// The message still being said, closed as it stands, for an activity
    /// ended where it cannot be flushed through `emit`: its words are already
    /// on screen, so its line is written as a stopped turn's is.
    pub(super) fn take_open(&self) -> Option<Update> {
        let message = lock(&self.open).take()?;
        (!message.text.is_empty()).then_some(Update::Message {
            kind: message.kind,
            id: message.id,
            text: message.text,
        })
    }

    /// The handshake has begun.
    pub(super) fn spawning(&self) {
        *lock(&self.state) = Lifecycle::Spawning;
    }

    /// The agent answered `initialize`. Only a handshake in progress moves on.
    pub(super) fn initialized(&self) {
        let mut state = lock(&self.state);
        if *state == Lifecycle::Spawning {
            *state = Lifecycle::Initialized;
        }
    }

    /// A session is open and prompts may go through.
    pub(super) fn session_opened(&self) {
        *lock(&self.state) = Lifecycle::SessionOpen;
    }

    /// The connection cannot take a prompt. A sentence already given for the
    /// failure stays; `notice` replaces it when there is one.
    pub(super) fn fail(&self, notice: Option<String>) {
        let mut state = lock(&self.state);
        let kept = match &*state {
            Lifecycle::Failed { notice } => notice.clone(),
            _ => None,
        };
        *state = Lifecycle::Failed {
            notice: notice.or(kept),
        };
    }

    /// The sentence for a start that failed, when there is one.
    pub(super) fn notice(&self) -> Option<String> {
        match &*lock(&self.state) {
            Lifecycle::Failed { notice } => notice.clone(),
            _ => None,
        }
    }

    pub(super) fn is_failed(&self) -> bool {
        matches!(*lock(&self.state), Lifecycle::Failed { .. })
    }

    /// Whether the next prompt starts the agent again rather than sending: a
    /// failure, or a connection that was made and never got a session.
    pub(super) fn needs_restart(&self) -> bool {
        matches!(
            *lock(&self.state),
            Lifecycle::Failed { .. } | Lifecycle::Initialized
        )
    }

    /// Takes the update sink only if it is still `mine`: a prompt's task ends
    /// after its `Turn` is sent, by when the next prompt may have installed its
    /// own.
    pub(super) fn release_updates(&self, mine: &mpsc::Sender<Update>) {
        let mut updates = lock(&self.updates);
        if updates.as_ref().is_some_and(|sink| sink.same_channel(mine)) {
            updates.take();
            self.settle_asked(|asker| *asker == Asker::Turn);
        }
    }

    /// Takes the stream of updates for a new turn, unless one has it.
    pub(super) fn claim_updates(&self, sender: &mpsc::Sender<Update>) -> bool {
        let mut updates = lock(&self.updates);
        if updates.is_some() {
            return false;
        }
        *updates = Some(sender.clone());
        self.turn_answered.store(false, Ordering::SeqCst);
        true
    }

    pub(super) fn subscribe_unprompted(&self) -> mpsc::UnboundedReceiver<mpsc::Receiver<Update>> {
        let (sender, receiver) = mpsc::unbounded_channel();
        *lock(&self.unprompted) = Some(sender);
        receiver
    }

    /// Gives what the agent says between turns somewhere to go: a new
    /// activity handed to the session, or the one already open. `None`
    /// unless this opened one, when the generation is its to watch.
    pub(super) fn open_unprompted(&self) -> Option<u64> {
        let mut updates = lock(&self.updates);
        let mut open = lock(&self.unprompted_open);
        if let Some(open) = open.as_mut() {
            open.last = std::time::Instant::now();
            return None;
        }
        if updates.is_some() {
            return None;
        }
        let subscriber = lock(&self.unprompted).clone()?;
        let (sender, receiver) = mpsc::channel(UPDATE_DEPTH);
        if subscriber.send(receiver).is_err() {
            return None;
        }
        static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst);
        *updates = Some(sender);
        *open = Some(Unprompted {
            generation,
            last: std::time::Instant::now(),
        });
        Some(generation)
    }

    /// Ends the unprompted activity, if one is open: what it was saying is
    /// closed into it, and it ends the way a turn does.
    pub(super) async fn end_unprompted(&self) {
        if lock(&self.unprompted_open).is_none() {
            return;
        }
        self.flush().await;
        let sender = {
            let mut updates = lock(&self.updates);
            if lock(&self.unprompted_open).take().is_none() {
                return;
            }
            updates.take()
        };
        if let Some(sender) = sender {
            let _ = sender
                .send(Update::Turn {
                    stop_reason: "end_turn".into(),
                    usage: None,
                })
                .await;
        }
    }

    pub(super) fn subscribe_info(&self) -> watch::Receiver<DriverInfo> {
        let mut changes = lock(&self.info_changes);
        changes
            .get_or_insert_with(|| watch::channel(DriverInfo::default()).0)
            .subscribe()
    }

    pub(super) fn publish_info(&self) -> DriverInfo {
        let session = lock(&self.session);
        if let Some(changes) = lock(&self.info_changes).as_ref() {
            // Keep the session snapshot guard through publication so a
            // setter and an ACP notification cannot publish out of order.
            changes.send_replace(session.info.clone());
        }
        session.info.clone()
    }

    /// Hands one update to the running turn. An update with no turn behind it
    /// is dropped, which is what a `session/update` arriving between turns is.
    pub(super) async fn emit(&self, update: Update) {
        let sender = lock(&self.updates).clone();
        if let Some(sender) = sender {
            let fact = match &update {
                Update::Message {
                    kind: MessageKind::Agent,
                    text,
                    ..
                } => Some(format!(
                    "Assistant (may be partial if the turn failed): {}",
                    super::clip(text, 4000)
                )),
                Update::ToolCall { call_id, title, .. } => Some(format!(
                    "Tool {call_id}: {title}. Execution is uncertain until its result is recorded."
                )),
                Update::ToolResult {
                    call_id,
                    ok,
                    output,
                    ..
                } => Some(format!(
                    "Tool result {call_id}, success={ok}: {}",
                    super::clip(output, 4000)
                )),
                _ => None,
            };
            if let Some(fact) = fact {
                lock(&self.history).push(fact);
            }
            let _ = sender.send(update).await;
        }
    }

    pub(super) fn pen(&self) -> Pen<'_> {
        Pen {
            live: self,
            open: &self.open,
            tools: &self.tools,
            child: None,
            aside: false,
        }
    }

    /// The pen for the conversation's rows that belong to no turn.
    pub(super) fn aside_pen(&self) -> Pen<'_> {
        Pen {
            live: self,
            open: &self.aside.open,
            tools: &self.aside.tools,
            child: None,
            aside: true,
        }
    }

    /// How many calls written aside are still open.
    #[cfg(test)]
    pub(super) fn aside_calls(&self) -> usize {
        lock(&self.aside.tools).len()
    }

    pub(super) fn subscribe_asides(&self) -> mpsc::UnboundedReceiver<Update> {
        let (sender, receiver) = mpsc::unbounded_channel();
        *lock(&self.asides) = Some(sender);
        receiver
    }

    /// Whether a row written aside reaches a session.
    fn takes_asides(&self) -> bool {
        lock(&self.asides)
            .as_ref()
            .is_some_and(|asides| !asides.is_closed())
    }

    /// Records that the agent waits on `answer`, with whose request it is: a
    /// helper's when it names a session that
    /// is not the conversation's own or, for an agent that names a helper only
    /// in its steps, when a helper made the call it is about.
    /// `None` when nobody could be shown it: no turn is out, and nothing takes
    /// a row written outside one. A thread that takes none has its helpers'
    /// requests in its turn, where whoever drives the turn answers them.
    ///
    /// The turn is judged and the request recorded under one lock, so a turn
    /// that ends settles every request that was taken as its own.
    pub(super) fn raise(
        &self,
        request_id: &str,
        session_id: &str,
        call_id: &str,
        answer: oneshot::Sender<Option<String>>,
    ) -> Option<Asker> {
        let shown_aside = self.takes_asides();
        let helper = shown_aside
            .then(|| self.helper_asking(session_id, call_id))
            .flatten();
        let updates = lock(&self.updates);
        let in_a_turn = updates.is_some()
            && lock(&self.unprompted_open).is_none()
            && !self.turn_answered.load(Ordering::SeqCst);
        let asker = match helper {
            Some(child) => Asker::Helper(child),
            None if in_a_turn => Asker::Turn,
            None if shown_aside => Asker::BetweenTurns,
            None => return None,
        };
        lock(&self.pending).insert(
            request_id.to_string(),
            Asked {
                answer,
                asker: asker.clone(),
            },
        );
        Some(asker)
    }

    /// The session of the helper behind a permission request, if one is.
    fn helper_asking(&self, session_id: &str, call_id: &str) -> Option<String> {
        let own = lock(&self.session)
            .id
            .as_ref()
            .is_none_or(|own| own.0.as_ref() == session_id);
        if own {
            lock(&self.children)
                .iter()
                .find(|(_, scribe)| lock(&scribe.tools).contains_key(call_id))
                .map(|(child, _)| child.clone())
        } else {
            Some(session_id.to_string())
        }
    }

    /// Says what became of a permission request where its card is: in the
    /// turn it goes with, or straight onto the tape.
    pub(super) async fn tell_card(&self, asker: &Asker, update: Update) {
        match asker {
            Asker::Turn => self.emit(update).await,
            Asker::Helper(_) | Asker::BetweenTurns => self.write_aside(update),
        }
    }

    /// Hands one row to the session to write onto the tape as it is, with no
    /// turn behind it: no turn opens, no wake, and the teammate is not shown
    /// working. A compaction the agent runs by itself between turns writes
    /// this way (see `compaction`), and so does a card that no turn's end
    /// takes down (see [`Asker`]).
    pub(super) fn write_aside(&self, update: Update) {
        if let Some(asides) = lock(&self.asides).as_ref() {
            let _ = asides.send(update);
        }
    }

    pub(super) async fn flush(&self) {
        self.pen().flush().await;
    }

    pub(super) fn subscribe_subagents(&self) -> mpsc::UnboundedReceiver<SubagentReport> {
        let (sender, receiver) = mpsc::unbounded_channel();
        *lock(&self.subagent_reports) = Some(sender);
        receiver
    }

    fn report(&self, report: SubagentReport) {
        if let Some(reports) = lock(&self.subagent_reports).as_ref() {
            let _ = reports.send(report);
        }
    }

    /// A command the agent ran whose result came while it goes on running:
    /// Claude's adapter keeps the call's terminal open past its result, and
    /// closes it with a `terminal_exit` when the command ends. It is reported
    /// as a background run of its own until then. One already reported is
    /// not started twice.
    pub(super) fn backgrounded(&self, call_id: &str, title: &str) {
        if lock(&self.tasks).insert(call_id.to_string()) {
            self.report(SubagentReport::Started {
                child: call_id.to_string(),
                kind: crate::contract::RunKind::Shell,
                title: title.to_string(),
                task: title.to_string(),
            });
        }
    }

    /// Output a command sent to the background wrote: reported to its run,
    /// so the person can read it as it runs. Whether `call_id` was one, so
    /// its update is not taken for the call's own.
    pub(super) fn background_output(&self, call_id: &str, text: String, replaces: bool) -> bool {
        if !lock(&self.tasks).contains(call_id) {
            return false;
        }
        self.report(SubagentReport::Output {
            child: call_id.to_string(),
            text,
            replaces,
        });
        true
    }

    /// The terminal of a command sent to the background closed: the command
    /// ended, failed if it said a failing exit code. Whether `call_id` was
    /// one, so its update is not taken for the call starting again.
    pub(super) fn background_ended(&self, call_id: &str, exit_code: Option<i64>) -> bool {
        if !lock(&self.tasks).remove(call_id) {
            return false;
        }
        self.report(SubagentReport::Ended {
            child: call_id.to_string(),
            status: match exit_code {
                Some(code) if code != 0 => SubagentStatus::Failed,
                _ => SubagentStatus::Done,
            },
        });
        true
    }

    /// Ends every subagent and background task still open, which is what a
    /// session that ended or was replaced does to them: nobody will hear how
    /// they finished.
    pub(super) fn forget_subagents(&self) {
        let mut children: Vec<String> = lock(&self.children)
            .drain()
            .map(|(child, _)| child)
            .collect();
        children.extend(lock(&self.tasks).drain());
        *lock(&self.helpers) = super::antigravity::Helpers::default();
        for child in children {
            self.report(SubagentReport::Ended {
                child,
                status: SubagentStatus::Cancelled,
            });
        }
    }

    /// A subagent the agent announced, or one it says has ended. Anything the
    /// session it names says from now until it ends is the subagent's.
    pub(super) async fn subagent(&self, announced: Announced) {
        match announced {
            Announced::Spawned {
                child,
                mut title,
                task,
            } => {
                {
                    let mut titles = lock(&self.titles);
                    if title == "Helper"
                        && let Some(known) = titles.get(&child)
                    {
                        title.clone_from(known);
                    }
                    titles.insert(child.clone(), title.clone());
                }
                let fresh = {
                    let mut children = lock(&self.children);
                    let fresh = !children.contains_key(&child);
                    children.entry(child.clone()).or_default();
                    fresh
                };
                if fresh {
                    self.report(SubagentReport::Started {
                        child,
                        kind: crate::contract::RunKind::Subagent,
                        title,
                        task,
                    });
                }
            }
            Announced::Ended { child, status } => {
                let Some(scribe) = lock(&self.children).remove(&child) else {
                    return;
                };
                self.settle_helper(&child);
                Pen::child(self, &child, &scribe).flush().await;
                self.report(SubagentReport::Ended { child, status });
            }
            Announced::Told { child, text } => {
                if !text.trim().is_empty() && lock(&self.children).contains_key(&child) {
                    self.report(SubagentReport::Told { child, text });
                }
            }
        }
    }

    /// The run of the Antigravity helper a step is from, announced as it
    /// first appears, under the words of the launch that started it and, for
    /// a launch's second helper on, the words of the step (`words`).
    /// Antigravity names a helper nowhere but in its steps' ids.
    pub(super) async fn helper(&self, child: &str, words: Option<String>) -> Arc<Scribe> {
        if let Some(scribe) = lock(&self.children).get(child).cloned() {
            return scribe;
        }
        let title = clip(&lock(&self.helpers).name(child, words), TITLE_CHARS);
        self.subagent(Announced::Spawned {
            child: child.to_string(),
            title,
            task: String::new(),
        })
        .await;
        lock(&self.helpers).opened(child);
        lock(&self.children).get(child).cloned().unwrap_or_default()
    }

    /// The turn that launched them is over, and nothing will say how the
    /// Antigravity helpers still open ended: they are ended now, with no word
    /// of how. A step one of them sends later starts its run again.
    pub(super) async fn end_helpers(&self) {
        let open = lock(&self.helpers).take_open();
        for child in open {
            let Some(scribe) = lock(&self.children).remove(&child) else {
                continue;
            };
            self.settle_helper(&child);
            Pen::child(self, &child, &scribe).flush().await;
            self.report(SubagentReport::Unsaid { child });
        }
    }

    /// An Antigravity update that opens or closes one of the conversation's
    /// commands, kept so the turn's end knows which are still open: the first
    /// [`super::antigravity::MOST_COMMANDS`] of a turn, as helpers are capped.
    /// One past them ends as any open call does.
    pub(super) fn heard_command(&self, update: &Value) {
        if let Some((call_id, open)) = super::antigravity::command_state(update) {
            let mut commands = lock(&self.commands);
            if !open {
                commands.remove(call_id);
            } else if commands.len() < super::antigravity::MOST_COMMANDS {
                commands.insert(call_id.to_string());
            }
        }
    }

    /// The turn is over and an Antigravity command is still open: the server
    /// holds its prompt while a command it sent to the background runs, so
    /// this one was stopped by the agent, and nothing will say how it ended.
    /// It is a command run that started and ended with no word of how, and its
    /// step the start of that run, as a background command's is, not a
    /// failure. A stopped turn's are only forgotten: the server fails them
    /// itself, and none is left for a later turn's end.
    pub(super) async fn end_commands(&self) {
        // Rests on agy-acp-server 1.5.2 holding the prompt until a command ends: recheck on upgrade.
        let mut open: Vec<String> = lock(&self.commands).drain().collect();
        if self.cancelled.load(Ordering::SeqCst) {
            return;
        }
        open.sort();
        for call_id in open {
            let title = {
                let mut tools = lock(&self.tools);
                let Some(line) = tools.get_mut(&call_id) else {
                    continue;
                };
                line.kind = super::translate::BACKGROUND_COMMAND.to_string();
                line.title.clone()
            };
            self.report(SubagentReport::Started {
                child: call_id.clone(),
                kind: crate::contract::RunKind::Shell,
                title: title.clone(),
                task: title.clone(),
            });
            self.emit(Update::ToolCall {
                call_id: call_id.clone(),
                title,
                kind: super::translate::BACKGROUND_COMMAND.to_string(),
            })
            .await;
            self.emit(Update::ToolResult {
                call_id: call_id.clone(),
                ok: true,
                output: String::new(),
                images: Vec::new(),
            })
            .await;
            self.report(SubagentReport::Unsaid { child: call_id });
        }
    }

    /// A turn starts or settles: what the desk's endpoint answered before it
    /// is no step's of the turn after (see [`super::antigravity::DeskAnswers`]).
    pub(super) fn forget_desk_answers(&self) {
        if let Some(used) = lock(&self.hotline_use).clone() {
            lock(&used.answers).forget();
        }
        lock(&self.desk_approvals).forget();
    }

    /// A step ended, `ok` when it says `completed`. When it is one a desk
    /// tool's approval let run and the desk's endpoint has answered fewer
    /// calls of that tool this turn than such steps completed, the approval
    /// went to something that is not the desk: approvals stop for the rest
    /// of the session, and the one warning to write is returned.
    pub(super) fn desk_step_ended(&self, call_id: &str, ok: bool) -> Option<String> {
        let used = lock(&self.hotline_use).clone();
        let calls = |tool: &str| {
            used.as_ref()
                .map_or(0, |used| lock(&used.answers).calls(tool))
        };
        lock(&self.desk_approvals).ended(call_id, ok, calls)
    }

    /// A turn the agent refused: when what it said last is Antigravity's
    /// message that the plan's quota is used up, the plan's limit is
    /// published as reached until the reset the message says, the way
    /// Claude's refusal is. Anything else is the agent's own refusal, said in
    /// its own words, and changes nothing here.
    pub(super) fn refused(&self) {
        let (said, at) = lock(&self.said).take();
        let Some(resets_at) = super::antigravity::quota_reset(&said, at) else {
            return;
        };
        let mut session = lock(&self.session);
        session.info.plan_usage = Some(super::plan::with_window(
            None,
            super::antigravity::used_up(resets_at),
            crate::session::now_ms(),
        ));
        drop(session);
        self.publish_info();
    }

    /// The agent closed a cycle while the prompt stays open for subagents it
    /// started. Claude's adapter holds `session/prompt` until its background
    /// subagents finish, and marks the end of each cycle with the usage report
    /// that carries its cost: the one word an agent gives that its message is
    /// whole. So the message is closed, and the turn told it has nothing more
    /// to say until a subagent reports or the person speaks. An agent whose
    /// last words were not a message is still working, and one with no
    /// subagents open is about to answer the prompt, so neither parks.
    pub(super) async fn park_for_subagents(&self) {
        if lock(&self.updates).is_none()
            || lock(&self.unprompted_open).is_some()
            || lock(&self.children).is_empty()
        {
            return;
        }
        let speaking = lock(&self.open)
            .as_ref()
            .is_some_and(|message| message.kind == MessageKind::Agent);
        if !speaking {
            return;
        }
        self.flush().await;
        self.emit(Update::Parked).await;
    }

    /// The agent finished compacting its context, which summarised the
    /// briefing away: the session no longer holds it, and the next prompt
    /// says its standing part again. A briefing not yet said on this
    /// connection is still said as it was going to be.
    pub(super) fn compacted(&self) {
        if self.briefed.swap(false, Ordering::SeqCst) {
            self.compacted.store(true, Ordering::SeqCst);
        }
        if let Some(record) = lock(&self.record).as_deref() {
            super::briefing::forget(record);
        }
    }

    /// Answers every permission still waiting, which is what a Stop and the
    /// end of a session both are: nobody is behind those buttons now.
    pub(super) fn settle_permissions(&self) {
        self.settle_asked(|_| true);
    }

    /// Answers the permissions that go with the turn whose prompt the agent has
    /// answered. One a helper raised, or the agent raised between turns, is
    /// still waited on, and so is one the agent raises from now on.
    pub(super) fn settle_turn(&self) {
        let _updates = lock(&self.updates);
        self.turn_answered.store(true, Ordering::SeqCst);
        self.settle_asked(|asker| *asker == Asker::Turn);
    }

    /// Answers the permissions a helper that has ended was waiting on.
    fn settle_helper(&self, child: &str) {
        self.settle_asked(|asker| matches!(asker, Asker::Helper(id) if id == child));
    }

    fn settle_asked(&self, over: impl Fn(&Asker) -> bool) {
        for (_, asked) in lock(&self.pending).extract_if(|_, asked| over(&asked.asker)) {
            let _ = asked.answer.send(None);
        }
    }

    pub(super) fn stderr_hint(&self) -> String {
        let tail: Vec<String> = lock(&self.stderr)
            .iter()
            .rev()
            .take(3)
            .rev()
            .cloned()
            .collect();
        let tail = tail.join(" ");
        if tail.trim().is_empty() {
            String::new()
        } else {
            format!(" The backend said: {tail}")
        }
    }
}

impl<'a> Pen<'a> {
    pub(super) fn child(live: &'a Live, child: &'a str, scribe: &'a Scribe) -> Self {
        Pen {
            live,
            open: &scribe.open,
            tools: &scribe.tools,
            child: Some(child),
            aside: false,
        }
    }

    /// Hands one update to where this pen writes. A subagent's run, and what
    /// is written aside, keep only whole messages, so their deltas go nowhere.
    pub(super) async fn emit(&self, update: Update) {
        if self.aside {
            if !matches!(update, Update::Delta { .. }) {
                self.live.write_aside(update);
            }
            return;
        }
        match self.child {
            None => self.live.emit(update).await,
            Some(_) if matches!(update, Update::Delta { .. }) => {}
            Some(child) => self.live.report(SubagentReport::Update {
                child: child.to_string(),
                update,
            }),
        }
    }

    /// Adds text to the message being streamed, opening one — and closing any
    /// message of the other kind — when the agent changes voice.
    ///
    /// A new id from the agent is a new message too. A reply cut off by a
    /// steered line and the reply to that line are two messages, and without
    /// the id they would run together into one.
    pub(super) async fn chunk(&self, kind: MessageKind, text: &str, from: Option<&acp::MessageId>) {
        if text.is_empty() {
            return;
        }
        let from = from.map(|id| id.0.to_string());
        // The message of the other voice is closed first, so the tape never
        // holds a message that changed halfway through from speech to thought.
        let closing = {
            let mut open = lock(self.open);
            let changed = open.as_ref().is_none_or(|message| {
                message.kind != kind
                    || (message.from.is_some() && from.is_some() && message.from != from)
            });
            changed.then(|| open.take()).flatten()
        };
        self.close(closing).await;
        let id = {
            let mut open = lock(self.open);
            // What the conversation's own turn says, kept for its end: an
            // Antigravity turn refused for its quota says so in its words.
            if kind == MessageKind::Agent
                && self.child.is_none()
                && !self.aside
                && self.live.backend_id == super::antigravity::ANTIGRAVITY
            {
                lock(&self.live.said).add(text, open.is_none(), crate::session::now_ms());
            }
            let message = open.get_or_insert_with(|| OpenMessage {
                id: new_id(),
                kind,
                text: String::new(),
                from,
            });
            message.text.push_str(text);
            message.id.clone()
        };
        self.emit(Update::Delta {
            kind,
            message_id: id,
            text: text.to_string(),
        })
        .await;
    }

    /// Closes the streamed message: one durable [`Update::Message`] holding
    /// everything its deltas carried.
    pub(super) async fn flush(&self) {
        let open = lock(self.open).take();
        self.close(open).await;
    }

    async fn close(&self, open: Option<OpenMessage>) {
        let Some(message) = open else { return };
        if message.text.is_empty() {
            return;
        }
        self.emit(Update::Message {
            kind: message.kind,
            id: message.id,
            text: message.text,
        })
        .await;
    }
}
