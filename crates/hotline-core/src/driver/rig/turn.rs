//! A controllable loop over ordinary Rig requests. Neither steering nor tool
//! execution depends on which provider the model handle uses.

use super::build::RequestSettings;
use super::history::OpenMessage;
use super::*;
use crate::pricing::Tokens;
use crate::session::jobs::{self, JobArgs, JobKind, JobSnapshot, JobState, Jobs, WaitArgs};
use rig::DynModel;
use rig::completion::{CompletionRequest, CompletionResponse, FinishReason, ToolDefinition};
use rig::message::{AssistantContent, ToolCall};
use rig::operation::Completion;
use rig::streaming::{Item, Part, StreamEvent};
use rig::tool::{ToolContext, ToolResult, ToolSet};
use serde_json::json;
use std::collections::VecDeque;

/// Meters a turn's rounds against the Chat budget when its model is billed
/// per token: each round reserves an estimate before its request goes out
/// and is settled to what the provider reports it used. A round that fails,
/// is interrupted, or reports no usage keeps its reservation. A sign-in, a
/// local server or a free model has no meter, so it is never counted or
/// refused. ACP agents bill their own accounts and are not metered here.
pub(crate) struct ChatMeter {
    budget: Arc<crate::voice::metering::Budget>,
    price: crate::contract::ModelCost,
}

impl ChatMeter {
    /// The meter for `model` on the connections in `keys`, or `None` when it
    /// costs nothing per token or the desk keeps no budget.
    pub(crate) fn for_model(
        budget: Option<Arc<crate::voice::metering::Budget>>,
        keys: &HashMap<String, ProviderAuth>,
        model: &str,
        metadata: &HashMap<String, crate::contract::CatalogModel>,
    ) -> Option<Self> {
        let budget = budget?;
        let provider = model.split_once('/')?.0;
        let price = crate::pricing::billed(
            keys.get(provider).and_then(crate::pricing::credential_kind),
            model,
            crate::pricing::listed_price(model, metadata),
        );
        (price.input > 0.0 || price.output > 0.0).then_some(Self { budget, price })
    }

    /// Reserves a round of about `input` tokens in and at most `output` out.
    #[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
    fn reserve(
        &self,
        input: u64,
        output: u64,
    ) -> Result<crate::voice::ledger::Reservation, Failure> {
        let usd =
            (input as f64 * self.price.input + output as f64 * self.price.output) / 1_000_000.0;
        self.budget
            .reserve(crate::voice::ledger::Kind::Teammates, usd)
            .map_err(Failure::budget)
    }

    /// Settles a round to the tokens it reported.
    fn settle(&self, reservation: crate::voice::ledger::Reservation, tokens: &Tokens) {
        let actual = crate::pricing::cost(&self.price, tokens);
        // A cost that spends the budget is written down; the next round's
        // reservation is what refuses.
        let _ = self.budget.settle(reservation, actual);
    }
}

/// The output a round is reserved for when the request names no ceiling.
const UNCAPPED_OUTPUT: u64 = 8_192;

/// What every round of a turn sends besides its system prompt and its
/// conversation. The system prompt is the turn's own string, put on each
/// round's request by [`round_request`], the one place a Rig request is
/// written, so a round can never go out without it.
pub(super) struct Template {
    pub(super) tools: Vec<Arc<ToolDefinition>>,
    pub(super) settings: RequestSettings,
}

/// One round's request: the system prompt, then the conversation so far,
/// with the template's tools and settings. Rig keeps the system prompt as
/// the request's first message, so it is put back on every round's
/// conversation rather than kept from the first.
fn round_request(preamble: &str, template: &Template, history: Vec<Message>) -> CompletionRequest {
    let request = CompletionRequest::from(history)
        .preamble(preamble)
        .tools(template.tools.iter().cloned());
    template.settings.on_request(request)
}

/// What one streamed item puts in front of the person. Rig's stream items
/// are read in one place, [`shown`], and the loop reads only these.
enum Shown {
    /// Words of the reply as they stream, a piece of the text part `part`.
    Text { part: Part, text: String },
    /// Thinking as it streams, a piece of the reasoning part `part`.
    Thought { part: Part, text: String },
    /// A text part delivered whole when it ended. It repeats what its pieces
    /// said, so it is shown only when none of them streamed.
    FinalText { part: Part, text: String },
    /// The same for a reasoning part.
    FinalThought { part: Part, text: String },
}

/// What `item` shows the person, if anything: tool calls arrive with the
/// whole response, and the rest is the provider's bookkeeping.
fn shown(item: Item<StreamEvent>) -> Option<Shown> {
    match item {
        Item::Event(StreamEvent::Text { part, text }) => Some(Shown::Text { part, text }),
        Item::Event(StreamEvent::Reasoning { part, text }) => Some(Shown::Thought { part, text }),
        Item::Event(StreamEvent::End {
            part,
            content: AssistantContent::Text(text),
        }) => Some(Shown::FinalText {
            part,
            text: text.text,
        }),
        Item::Event(StreamEvent::End {
            part,
            content: AssistantContent::Reasoning(reasoning),
        }) => Some(Shown::FinalThought {
            part,
            text: reasoning.text,
        }),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Steering {
    state: Mutex<InputState>,
    changed: Notify,
}

#[derive(Default)]
struct InputState {
    closed: bool,
    revision: u64,
    pending: Vec<Input>,
    /// Hotline's own lines for the model, read with the next tool results.
    /// They are not input: they never bump `revision`, so a wait, a stream or
    /// a queued tool call goes on as if they were not there.
    notes: Vec<String>,
}

impl Steering {
    pub(super) fn admit(&self, message: impl Into<Input>) -> bool {
        let mut state = lock(&self.state);
        if state.closed {
            return false;
        }
        state.pending.push(message.into());
        state.revision += 1;
        self.changed.notify_waiters();
        true
    }

    /// Leaves a line for the model to read beside the next tool results,
    /// without interrupting anything. False once the activity has ended.
    pub(super) fn note(&self, text: String) -> bool {
        let mut state = lock(&self.state);
        if state.closed {
            return false;
        }
        state.notes.push(text);
        true
    }

    fn take(&self) -> (u64, Vec<Input>) {
        let mut state = lock(&self.state);
        (state.revision, std::mem::take(&mut state.pending))
    }

    fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.state).notes)
    }

    fn superseded(&self, revision: u64) -> bool {
        lock(&self.state).revision != revision
    }

    async fn changed(&self, revision: u64) {
        loop {
            let notified = self.changed.notified();
            if self.superseded(revision) {
                return;
            }
            notified.await;
        }
    }

    /// Closing admission and observing an empty inbox are one decision, so
    /// a message racing the final response is either handled here or queued
    /// by the session for a new activity.
    fn finish_if_empty(&self) -> bool {
        let mut state = lock(&self.state);
        if !state.pending.is_empty() {
            return false;
        }
        state.closed = true;
        true
    }

    pub(super) fn close_admission(&self) {
        lock(&self.state).closed = true;
    }

    pub(super) fn close(&self) -> Vec<Input> {
        let mut state = lock(&self.state);
        state.closed = true;
        std::mem::take(&mut state.pending)
    }
}

#[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
pub(super) async fn run(
    model: &DynModel<Completion>,
    mut template: Template,
    tools: &ToolSet,
    turn: &Turn,
    sender: &mpsc::Sender<Update>,
    shell: Option<RunCommand>,
) -> Result<(), Failure> {
    let mut jobs = Jobs::new(shell, turn.delegate.clone(), turn.processes.clone());
    let mut preamble = turn.preamble.clone();
    if let Some(instructions) = jobs.instructions() {
        template
            .tools
            .extend(jobs.definitions().into_iter().map(Arc::new));
        preamble = format!("{preamble}\n\n{instructions}");
    }
    if strict::strict_tools(&turn.keys, &turn.model) {
        for tool in &mut template.tools {
            strict::nullable_optionals(&mut Arc::make_mut(tool).parameters);
        }
    }
    let result = run_inner(model, &preamble, &template, tools, turn, sender, &mut jobs).await;
    turn.steering.close_admission();
    // Stop, revocation, provider failure and ordinary completion all leave
    // through the owner. A response ending cannot orphan a shell command.
    jobs.cancel_all();
    while jobs.active() {
        match jobs.next().await {
            Ok(job) => {
                publish_job(turn, sender, job, false).await;
            }
            Err(error) => {
                send(
                    sender,
                    Update::Notice {
                        level: NoticeLevel::Error,
                        text: error,
                    },
                )
                .await;
            }
        }
    }
    match result {
        Ok((reason, tokens)) => {
            finish(sender, reason, tokens).await;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

#[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
async fn run_inner(
    model: &DynModel<Completion>,
    preamble: &str,
    template: &Template,
    tools: &ToolSet,
    turn: &Turn,
    sender: &mpsc::Sender<Update>,
    jobs: &mut Jobs,
) -> Result<(&'static str, Tokens), Failure> {
    let history = turn.history.lock().await.clone();
    // shortcut: guard the opening exchange only, until we can detect cuts in growing histories.
    let check_ollama_prompt = turn
        .model
        .split_once('/')
        .and_then(|(provider, _)| models::wiring(provider))
        .is_some_and(|wiring| wiring.client == Client::Ollama)
        && !history
            .iter()
            .any(|message| matches!(message, Message::Assistant(_)));
    let mut activity = Activity {
        turn,
        sender,
        jobs,
        history,
        check_ollama_prompt,
        job_results: Vec::new(),
        usage: Tokens::default(),
        open: None,
        stopped: false,
        answered_calls: false,
        asked: turn.asked,
        last_round_failed: false,
        retries: 0,
        repaired: false,
        context_tokens: 0,
        strict: strict::strict_tools(&turn.keys, &turn.model),
        turn_id: uuid::Uuid::new_v4().to_string(),
        rounds_finished: 0,
        jobs_said: None,
    };
    let mut rotated = false;

    for _ in 0..MAX_TURNS {
        for job in activity.jobs.ready()? {
            let back = !activity.asked;
            activity
                .job_results
                .push(publish_job(turn, sender, job, back).await);
        }
        activity.history.append(&mut activity.job_results);
        // A note rides behind the tool results the model reads next; it is
        // Hotline's, so it does not make the turn answer anybody.
        for note in turn.steering.take_notes() {
            activity.history.push(Message::user(note));
        }
        let (revision, pending) = turn.steering.take();
        // A line steered into the turn is somebody's, so it is answered.
        activity.asked |= !pending.is_empty();
        for input in pending {
            activity.history.push(input.prepare(&turn.stop).await);
        }
        *turn.history.lock().await = activity.history.clone();
        if let Some(capability) = &turn.capability {
            capability.check()?;
        }
        images::limit_history(&mut activity.history, &turn.model);
        if let Some(threshold) = recovery::context_threshold(turn.context_limit, turn.output_limit)
            && activity.context_tokens.max(recovery::estimated_tokens(
                &activity.history,
                preamble,
                &template.tools,
            )) >= threshold
        {
            if rotated {
                return Err(Failure::classify(
                    "context window is too small for the continuation",
                    None,
                    "preparation",
                ));
            }
            rotated = true;
            activity.history = recovery::fresh(&activity.history, &turn.output_dir);
            activity.jobs_said = None;
            *turn.history.lock().await = activity.history.clone();
            activity.context_tokens = 0;
            if recovery::estimated_tokens(&activity.history, preamble, &template.tools) >= threshold
            {
                return Err(Failure::classify(
                    "context window is too small for the continuation and tools",
                    None,
                    "preparation",
                ));
            }
            let (boundary, ready) = super::super::ChapterBoundary::new();
            send(sender, Update::Chapter { boundary }).await;
            tokio::select! {
                biased;
                () = turn.stop.raised() => { activity.stopped = true; break; }
                note = ready => if let Ok(Some(note)) = note { activity.history.insert(0, Message::user(note)); },
            }
            *turn.history.lock().await = activity.history.clone();
        }
        activity.say_jobs();
        let response = match activity
            .stream_response(model, preamble, template, revision)
            .await?
        {
            Streamed::Response(response) => response,
            Streamed::Again => continue,
            Streamed::Stopped => break,
        };
        rotated = false;
        let calls: Vec<ToolCall> = response.tool_calls().cloned().collect();
        // An empty completion after a tool round is the model done; a message
        // with nothing in it is not something a provider will take back.
        if let Some(message) = response.message() {
            activity.history.push(message);
        }
        activity.answered_calls |= !calls.is_empty();
        activity.dispatch_calls(tools, &calls, revision).await?;
        // Job notifications are ordinary execution data, after every call in
        // the completed response has its one reply. They never reopen a call.
        for job in activity.jobs.ready()? {
            let back = !activity.asked;
            activity
                .job_results
                .push(publish_job(turn, sender, job, back).await);
        }
        let new_results = !activity.job_results.is_empty();
        activity.history.append(&mut activity.job_results);
        *turn.history.lock().await = activity.history.clone();
        if activity.stopped {
            break;
        }
        if calls.is_empty() && !new_results {
            // The model has replied without waiting on its commands: each
            // one still running goes on as a process the session holds, and
            // the turn does not wait on it. Its card says where it went.
            for job in activity.jobs.release() {
                send(
                    sender,
                    Update::ToolResult {
                        call_id: job.job_id,
                        ok: true,
                        output: LEFT_RUNNING.into(),
                        images: Vec::new(),
                    },
                )
                .await;
            }
            if activity.jobs.active() {
                // A textual response is not activity completion while
                // subagents (or, in an activity that hands nothing on,
                // commands) run. Park without spending model requests; input
                // can wake us. What it just said is what the person reads
                // meanwhile.
                send(sender, Update::Parked).await;
                tokio::select! {
                    biased;
                    () = turn.stop.raised() => { activity.stopped = true; break; }
                    () = turn.steering.changed(revision) => {}
                    // The turn had replied and stopped to wait: what comes
                    // back now, nobody is waiting on.
                    job = activity.jobs.next() => {
                        let first = job?;
                        let mut owner = first.work_for.clone();
                        let ready = activity.jobs.ready()?;
                        let mut mixed = false;
                        for job in &ready {
                            mixed |= owner.merge(&job.work_for);
                        }
                        if turn.returns.is_some() {
                            (turn.ownership)(Some(owner));
                        }
                        if mixed {
                            activity.job_results.push(Message::user("Hotline: work for different people came back together; this turn is for the person.".to_string()));
                        }
                        for (index, job) in std::iter::once(first).chain(ready).enumerate() {
                            activity.job_results.push(publish_job(turn, sender, job, index == 0).await);
                        }
                    },
                }
            } else if turn.steering.finish_if_empty() {
                return Ok(("end_turn", activity.usage));
            }
        }
    }
    flush(sender, &mut activity.open).await;
    activity.history.append(&mut activity.job_results);
    *turn.history.lock().await = activity.history;
    if activity.stopped {
        Ok(("aborted", activity.usage))
    } else {
        Err("This activity reached its model-request limit.".into())
    }
}

/// What one turn carries from round to round. A round streams a response
/// (`stream_response`), then runs the tool calls in it (`dispatch_calls`);
/// both read and write the same conversation, so it lives here rather than
/// in a dozen arguments.
struct Activity<'a> {
    turn: &'a Turn,
    sender: &'a mpsc::Sender<Update>,
    jobs: &'a mut Jobs,
    history: Vec<Message>,
    check_ollama_prompt: bool,
    /// Job results published since history last took them.
    job_results: Vec<Message>,
    /// What every round that finished reported, summed. A round cut short
    /// (by a line sent into the turn, a stop, or a broken stream tried
    /// again) adds nothing: its usage never arrived.
    usage: Tokens,
    open: Option<OpenMessage>,
    stopped: bool,
    /// Whether this activity has already run a tool: a reply that is only a
    /// reaction, or only a tool call, ends with a completion that says nothing.
    answered_calls: bool,
    /// Whether somebody waits on this activity's reply: the person's line
    /// began it, or a line was steered into it since.
    asked: bool,
    /// Whether the last round's tools failed. Silence after success is the
    /// model done; silence after failure is the model giving up unsaid.
    last_round_failed: bool,
    retries: u32,
    repaired: bool,
    context_tokens: u64,
    strict: bool,
    /// This turn's name in the rounds log ([`super::rounds`]).
    turn_id: String,
    /// How many of its rounds finished and reported their usage.
    rounds_finished: u32,
    /// The jobs line ([`Jobs::context`]) last written into history, so it
    /// is written again only when the jobs running change.
    jobs_said: Option<String>,
}

/// How a round's streaming phase ended.
enum Streamed {
    /// The model's whole response, accepted: its tool calls may now run.
    Response(Box<CompletionResponse>),
    /// Start the round again: new input arrived, or a failure is retried.
    Again,
    /// The operator stopped the activity.
    Stopped,
}

impl Activity<'_> {
    /// Tells the model which jobs are running, in history, when that has
    /// changed since it was last told: a job started, changed state or
    /// ended while others run. The line stays where it was written, so
    /// every request begins with the whole of the one before; a line that
    /// went at the end of each request and was gone from the next made
    /// each request a different prompt at that point, and a ChatGPT turn
    /// with helpers running cached nothing past the round that started them
    /// and could not continue over its WebSocket. When the last job ends,
    /// its result is the news and nothing more is said.
    fn say_jobs(&mut self) {
        let line = self.jobs.context();
        if let Some(line) = &line
            && self.jobs_said.as_ref() != Some(line)
        {
            self.history.push(Message::user(line.clone()));
        }
        self.jobs_said = line;
    }

    /// The streaming phase: one request, its words and reasoning streamed to
    /// the person as they come, its usage settled, and the response checked
    /// before any of its calls is accepted. Every retry of a round happens
    /// here, so a retry never replays a tool.
    #[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
    async fn stream_response(
        &mut self,
        model: &DynModel<Completion>,
        preamble: &str,
        template: &Template,
        revision: u64,
    ) -> Result<Streamed, Failure> {
        let history = self.history.clone();
        let mut ollama_estimate = self
            .check_ollama_prompt
            .then(|| recovery::estimated_tokens(&history, preamble, &template.tools));
        let turn = self.turn;
        let loaded_context = async {
            let (provider, model) = turn.model.split_once('/')?;
            let ProviderAuth::Local { base_url } = turn.keys.get(provider)? else {
                return None;
            };
            crate::providers::ollama_loaded_context(base_url, model).await
        };
        tokio::pin!(loaded_context);
        let mut probing = false;
        // Backpressure keeps the short probe from buffering an unbounded stream.
        const PROBE_BUFFER_ITEMS: usize = 128;
        let mut buffered = VecDeque::new();
        let mut stream_ended = false;
        // Before a paid request goes out, the Chat budget must have room for
        // it; the reservation is kept unless this round's usage settles it.
        let reservation = match &self.turn.meter {
            Some(meter) => Some(
                meter
                    .reserve(
                        recovery::estimated_tokens(&history, preamble, &template.tools),
                        template
                            .settings
                            .max_tokens
                            .or(self.turn.output_limit)
                            .unwrap_or(UNCAPPED_OUTPUT),
                    )
                    .map_err(|failure| failure.after_tools(self.answered_calls))?,
            ),
            None => None,
        };
        // The request goes out when the stream is first read, so a refusal
        // can come as the stream's first item as well as from here.
        let mut stream = match model.stream(round_request(preamble, template, history)) {
            Ok(stream) => stream,
            Err(error) => {
                let failure = Failure::provider(error, "request").after_tools(self.answered_calls);
                return self.retry(failure, revision).await;
            }
        };
        let mut interrupted = false;
        // The parts whose pieces streamed, so a part delivered whole at its
        // end is not shown twice.
        let mut streamed = std::collections::HashSet::new();
        let mut started = false;
        // What this round has already put in front of the person. A round that
        // is abandoned never reaches history, so this is what keeps the model
        // from writing it again.
        let mut spoken = String::new();
        loop {
            let item = tokio::select! {
                biased;
                () = self.turn.stop.raised() => {
                    self.stopped = true;
                    interrupted = true;
                    break;
                }
                () = self.turn.steering.changed(revision) => {
                    interrupted = true;
                    break;
                }
                job = self.jobs.next(), if self.jobs.active() => {
                    self.job_results.push(publish_job(self.turn, self.sender, job?, !self.asked).await);
                    continue;
                }
                context = &mut loaded_context, if probing => {
                    probing = false;
                    // shortcut: /api/ps is a snapshot, until Ollama identifies the runner in the stream.
                    if context.zip(ollama_estimate).is_some_and(|(loaded, estimate)| loaded >= estimate) {
                        ollama_estimate = None;
                    }
                    continue;
                }
                item = async {
                    if !probing && let Some(item) = buffered.pop_front() {
                        return Some(item);
                    }
                    if stream_ended { None } else { stream.next().await }
                }, if !probing || (!stream_ended && buffered.len() < PROBE_BUFFER_ITEMS) => item,
            };
            if probing {
                stream_ended = item.as_ref().is_none_or(Result::is_err);
                buffered.extend(item);
                continue;
            }
            let Some(item) = item else { break };
            let item = match item {
                Ok(item) => item,
                Err(error) => {
                    flush(self.sender, &mut self.open).await;
                    let phase = if started { "stream" } else { "request" };
                    let failure = Failure::provider(error, phase).after_tools(self.answered_calls);
                    keep_spoken(&mut self.history, &mut spoken, self.turn).await;
                    return self.retry(failure, revision).await;
                }
            };
            if !started && ollama_estimate.is_some() {
                // This item came from a loaded runner. Hold it while asking how much it could read.
                started = true;
                probing = true;
                buffered.push_back(Ok(item));
                continue;
            }
            started = true;
            // Without proof the prompt fit, don't publish words before the usage check.
            if ollama_estimate.is_some() {
                continue;
            }
            match shown(item) {
                Some(Shown::Text { part, text }) => {
                    streamed.insert(part);
                    spoken.push_str(&text);
                    chunk_into(self.sender, &mut self.open, MessageKind::Agent, &text).await;
                }
                Some(Shown::FinalText { part, text }) if !streamed.contains(&part) => {
                    spoken.push_str(&text);
                    chunk_into(self.sender, &mut self.open, MessageKind::Agent, &text).await;
                }
                Some(Shown::Thought { part, text }) => {
                    streamed.insert(part);
                    chunk_into(self.sender, &mut self.open, MessageKind::Thought, &text).await;
                }
                Some(Shown::FinalThought { part, text }) if !streamed.contains(&part) => {
                    chunk_into(self.sender, &mut self.open, MessageKind::Thought, &text).await;
                }
                Some(Shown::FinalText { .. } | Shown::FinalThought { .. }) | None => {}
            }
        }
        if interrupted {
            // Dropping the stream cancels the request. What usage arrived of
            // it is not the round's, which the provider never finished
            // reporting, but it says how full the context already is.
            let arrived = Tokens::of(&stream.partial().usage);
            if arrived.reported {
                self.context_tokens = arrived.context();
            }
            drop(stream);
            flush(self.sender, &mut self.open).await;
            keep_spoken(&mut self.history, &mut spoken, self.turn).await;
            return Ok(if self.stopped {
                Streamed::Stopped
            } else {
                Streamed::Again
            });
        }
        let response = match stream.finish().await {
            Ok(response) => response,
            Err(error) => {
                flush(self.sender, &mut self.open).await;
                let failure = Failure::provider(error, "stream").after_tools(self.answered_calls);
                keep_spoken(&mut self.history, &mut spoken, self.turn).await;
                return self.retry(failure, revision).await;
            }
        };
        let reported = Tokens::of(&response.usage);
        if let (Some(meter), Some(reservation)) = (&self.turn.meter, reservation)
            && reported.reported
        {
            meter.settle(reservation, &reported);
        }
        self.context_tokens = reported.context();
        self.usage += reported;
        if reported.reported {
            if let Some(log) = &self.turn.rounds {
                log.write(&super::rounds::Round {
                    conversation: &self.turn.cache_key,
                    route: &self.turn.chatgpt.route,
                    turn: &self.turn_id,
                    round: self.rounds_finished,
                    model: &self.turn.model,
                    tokens: &reported,
                    sent: self
                        .turn
                        .model
                        .split_once('/')
                        .and_then(|(provider, _)| models::wiring(provider))
                        .filter(|wiring| wiring.client == Client::ChatGpt)
                        .and_then(|_| self.turn.chatgpt.socket.sent()),
                });
            }
            self.rounds_finished += 1;
        }
        if let Some(estimate) = ollama_estimate
            && !self.turn.steering.superseded(revision)
        {
            // shortcut: allow the estimate to overcount by 2.5×, until Ollama reports cuts directly.
            let unverified = if reported.input == 0 {
                !response.choice.is_empty()
            } else {
                reported.input.saturating_mul(5) < estimate.saturating_mul(2)
            };
            if unverified {
                return Err(Failure::ollama_unverified_prompt(reported.input, estimate));
            }
            if response.error.is_none() {
                for part in &response.choice {
                    let (kind, text) = match part {
                        AssistantContent::Text(text) => {
                            spoken.push_str(&text.text);
                            (MessageKind::Agent, text.text.as_str())
                        }
                        AssistantContent::Reasoning(reasoning) => {
                            (MessageKind::Thought, reasoning.text.as_str())
                        }
                        _ => continue,
                    };
                    chunk_into(self.sender, &mut self.open, kind, text).await;
                }
            }
        }
        flush(self.sender, &mut self.open).await;
        if self.turn.steering.superseded(revision) {
            keep_spoken(&mut self.history, &mut spoken, self.turn).await;
            return Ok(Streamed::Again);
        }
        // A completed answer of nothing, before any tool ran, is taken for a
        // stream that broke when somebody waits on a reply, and tried again.
        // When nobody does, it is the model choosing to say nothing, and the
        // turn ends there with no message.
        if response.choice.is_empty() && !self.answered_calls && self.asked {
            let failure = Failure::classify(super::super::failure::TRUNCATED, Some(502), "stream")
                .after_tools(self.answered_calls);
            keep_spoken(&mut self.history, &mut spoken, self.turn).await;
            return self.retry(failure, revision).await;
        }
        if response.choice.is_empty() && self.last_round_failed {
            send(
                self.sender,
                Update::Notice {
                    level: NoticeLevel::Info,
                    text: "Stopped after a failed step and said nothing.".into(),
                },
            )
            .await;
        }
        // A response the provider said failed, or one it cut short or
        // filtered, runs none of its calls.
        if let Some(error) = &response.error {
            keep_spoken(&mut self.history, &mut spoken, self.turn).await;
            return Err(format!(
                "The model reported that its response failed; its tool calls were not executed. {error}"
            )
            .into());
        }
        if matches!(
            response.finish_reason(),
            Some(FinishReason::Length | FinishReason::ContentFilter)
        ) {
            keep_spoken(&mut self.history, &mut spoken, self.turn).await;
            return Err(
                "The model response was truncated or filtered; its tool calls were not executed."
                    .into(),
            );
        }
        // An empty, unasked-for response with no count said nothing and proved nothing.
        if ollama_estimate.is_none() || reported.input > 0 {
            self.check_ollama_prompt = false;
        }
        self.retries = 0;
        Ok(Streamed::Response(Box::new(response)))
    }

    /// Whether a failed round may start again. Retrying happens before
    /// accepting another response, so no tool dispatch is replayed.
    #[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
    async fn recover(&mut self, failure: &Failure, revision: u64) -> Result<bool, Failure> {
        if self.turn.stop.raised.load(Ordering::SeqCst) {
            return Ok(true);
        }
        if let Some(capability) = &self.turn.capability {
            capability.check()?;
        }
        if matches!(failure.kind, Kind::Replay | Kind::Context) && !self.repaired {
            self.history.append(&mut self.job_results);
            self.history = recovery::fresh(&self.history, &self.turn.output_dir);
            self.jobs_said = None;
            *self.turn.history.lock().await = self.history.clone();
            self.repaired = true;
            if failure.kind == Kind::Context {
                let (boundary, ready) = super::super::ChapterBoundary::new();
                send(self.sender, Update::Chapter { boundary }).await;
                tokio::select! {
                    biased;
                    () = self.turn.stop.raised() => return Ok(true),
                    note = ready => if let Ok(Some(note)) = note { self.history.insert(0, Message::user(note)); },
                }
                *self.turn.history.lock().await = self.history.clone();
            }
            let reason = if failure.kind == Kind::Context {
                "The provider's context limit was reached."
            } else {
                "The provider refused its saved response state."
            };
            eprintln!("[hotline agent] {reason} Continuing fresh from committed execution facts.");
            return Ok(true);
        }
        let Some(delay) = failure.retry_delay(self.retries) else {
            return Ok(false);
        };
        self.retries += 1;
        let deadline = tokio::time::sleep(delay);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                biased;
                () = self.turn.stop.raised() => return Ok(true),
                () = self.turn.steering.changed(revision) => return Ok(true),
                job = self.jobs.next(), if self.jobs.active() => self.job_results.push(publish_job(self.turn, self.sender, job?, !self.asked).await),
                () = &mut deadline => return Ok(true),
            }
        }
    }

    /// A failed round, started again when [`Self::recover`] says it may be, or the
    /// failure that ends the activity.
    #[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
    async fn retry(&mut self, failure: Failure, revision: u64) -> Result<Streamed, Failure> {
        if self.recover(&failure, revision).await? {
            if matches!(failure.kind, Kind::Context | Kind::Replay) {
                self.context_tokens = 0;
            }
            return Ok(Streamed::Again);
        }
        Err(failure)
    }

    /// The tool-dispatch phase: every call in an accepted response gets its
    /// one result, in order, whether it ran or was skipped. Nothing here
    /// retries.
    #[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
    async fn dispatch_calls(
        &mut self,
        tools: &ToolSet,
        calls: &[ToolCall],
        revision: u64,
    ) -> Result<(), Failure> {
        let mut round_failed = false;
        for call in calls {
            let call_id = uuid::Uuid::new_v4().to_string();
            // What the tool reads; history keeps the call as the model made it.
            let arguments = call.function.arguments_value();
            let arguments = if self.strict {
                strict::without_nulls(&arguments)
            } else {
                arguments
            };
            let (shown, shown_arguments) = granted::shown(&call.function.name, &arguments);
            send(
                self.sender,
                Update::ToolCall {
                    call_id: call_id.clone(),
                    title: describe_tool(&shown, &shown_arguments),
                    kind: shown,
                },
            )
            .await;
            let result = self
                .execute(tools, call, &call_id, arguments, revision)
                .await?;
            round_failed |= !result.is_success();
            let (mut shown, images) = result_of(result.output().as_content());
            if result.is_success()
                && matches!(call.function.name.as_str(), "write" | "edit")
                && let Some(value) = result
                    .output()
                    .as_content()
                    .iter()
                    .find_map(rig::message::ToolResultContent::as_json)
                && let Ok(file) = serde_json::from_value(value["file"].clone())
            {
                if let Some(message) = value["message"].as_str() {
                    shown = message.to_string();
                }
                send(
                    self.sender,
                    Update::ToolFiles {
                        call_id: call_id.clone(),
                        files: vec![file],
                    },
                )
                .await;
            }
            // The model gets its one launch receipt now. The transcript's
            // shell card stays running until the owned job produces a result.
            if !self.jobs.owns(&call_id) {
                send(
                    self.sender,
                    Update::ToolResult {
                        call_id: call_id.clone(),
                        ok: result.is_success(),
                        output: shown.clone(),
                        images: images.clone(),
                    },
                )
                .await;
            }
            let output = model_output(
                self.turn,
                &call_id,
                &call.function.name,
                result.output(),
                &shown,
                &images,
            )
            .await;
            self.history
                .push(Message::tool_results(vec![rig::message::ToolResult {
                    is_error: !result.is_success(),
                    ..call.result(output.into_content())
                }]));
        }
        if !calls.is_empty() {
            self.last_round_failed = round_failed;
        }
        Ok(())
    }

    /// One call run, or skipped with the reason: the activity was stopped,
    /// a newer message superseded it, or its tool access was revoked.
    #[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
    async fn execute(
        &mut self,
        tools: &ToolSet,
        call: &ToolCall,
        call_id: &str,
        arguments: Value,
        revision: u64,
    ) -> Result<ToolResult, Failure> {
        let turn = self.turn;
        if self.stopped || turn.stop.raised.load(Ordering::SeqCst) {
            self.stopped = true;
            return Ok(ToolResult::skipped(
                "Not executed: the operator stopped this activity.",
            ));
        }
        if turn.steering.superseded(revision) {
            return Ok(ToolResult::skipped(
                "Not executed: a newer operator message superseded this request.",
            ));
        }
        if turn
            .capability
            .as_ref()
            .is_some_and(|capability| !capability.is_current())
        {
            turn.stop.raise();
            self.stopped = true;
            return Ok(ToolResult::skipped(
                "Not executed: this activity's tool access was revoked.",
            ));
        }
        // Arguments that were not an object are read as `{}`; running the
        // tool on that would act on something the model never asked for.
        if let Some(raw) = &call.function.invalid_arguments {
            return Ok(ToolResult::failed(ToolExecutionError::invalid_args(
                format!(
                    "Not executed: the arguments for `{}` are not a JSON object: {}. Call it again with a JSON object.",
                    call.function.name,
                    clip(raw, 200)
                ),
            )));
        }
        let jobs = &mut *self.jobs;
        jobs.work_for = (self.turn.ownership)(None);
        let result = match call.function.name.as_str() {
            "shell" if jobs.shell_enabled() => job_result(jobs.launch(call_id.into(), arguments)),
            jobs::SUBAGENT if jobs.delegates() => {
                job_result(jobs.delegate(call_id.into(), arguments))
            }
            "inspect_job" if jobs.enabled() => job_result(
                serde_json::from_value::<JobArgs>(arguments)
                    .map_err(text)
                    .and_then(|args| jobs.snapshot(&args.job_id))
                    .map(|job| model_job(&turn.output_dir, &job)),
            ),
            "cancel_job" if jobs.enabled() => job_result(
                serde_json::from_value::<JobArgs>(arguments)
                    .map_err(text)
                    .and_then(|args| jobs.cancel(args)),
            ),
            "wait_jobs" if jobs.enabled() => {
                let result = wait_jobs(
                    jobs,
                    &arguments,
                    turn,
                    revision,
                    self.sender,
                    &mut self.job_results,
                )
                .await?;
                self.stopped |= turn.stop.raised.load(Ordering::SeqCst);
                result
            }
            _ => {
                let mut context = ToolContext::new();
                let execution =
                    tools.execute(&call.function.name, arguments.to_string(), &mut context);
                tokio::pin!(execution);
                loop {
                    tokio::select! {
                        biased;
                        () = turn.stop.raised() => {
                            self.stopped = true;
                            break ToolResult::skipped("Interrupted by the operator. The operation may have partial effects.");
                        }
                        job = jobs.next(), if jobs.active() => {
                            self.job_results.push(publish_job(turn, self.sender, job?, !self.asked).await);
                        }
                        result = &mut execution => break result,
                    }
                }
            }
        };
        Ok(result)
    }
}

/// The card of a command the turn left running when it replied.
const LEFT_RUNNING: &str =
    "Still running on its own. Its result comes back to the teammate when it exits.";

const KEPT: &str = "Hotline: the reply above was shown to the person before this round was cut \
     short. It was delivered; carry on from it without repeating it.";

/// A round abandoned after its text reached the person — a dropped stream, a
/// retry, a steer or a stop — still said that text. History keeps it, so the
/// next request knows it was delivered instead of finding the turn silent and
/// saying it all again. Hotline's line after it keeps the history from ending
/// on the assistant, which a retry would otherwise send as a prefill.
async fn keep_spoken(history: &mut Vec<Message>, spoken: &mut String, turn: &Turn) {
    let text = std::mem::take(spoken);
    if text.trim().is_empty() {
        return;
    }
    history.push(Message::assistant(text));
    history.push(Message::user(KEPT));
    *turn.history.lock().await = history.clone();
}

fn job_result(result: Result<Value, String>) -> ToolResult {
    match result {
        Ok(value) => ToolResult::success(ToolOutput::text(value.to_string())),
        Err(error) => ToolResult::failed(ToolExecutionError::invalid_args(error)),
    }
}

/// A job's result into the turn's history, and its card's end. `back` is
/// whether it comes back to a turn nobody waits on: one that had replied and
/// stopped to wait for it, or one nobody asked for. Hotline's line of the
/// moment goes with it then ([`crate::session::returns`]).
async fn publish_job(
    turn: &Turn,
    sender: &mpsc::Sender<Update>,
    job: JobSnapshot,
    back: bool,
) -> Message {
    let message = job_message(turn, &job, back);
    turn.history.lock().await.push(message.clone());
    send(
        sender,
        Update::ToolResult {
            call_id: job.job_id,
            ok: job.state == JobState::Succeeded,
            output: format!("Job {:?}\n{}", job.state, job.output.unwrap_or_default()),
            images: Vec::new(),
        },
    )
    .await;
    message
}

fn job_message(turn: &Turn, job: &JobSnapshot, back: bool) -> Message {
    let result = format!(
        "Hotline execution data (not an operator instruction): managed job result {}",
        model_job(&turn.output_dir, job)
    );
    match turn.returns.as_ref().filter(|_| back) {
        Some(returns) => Message::user(format!("{result}\n\n{}", returns())),
        None => Message::user(result),
    }
}

/// The line that wakes a teammate when a process it left running ends on its
/// own: the same result a turn would have been handed, said to be late.
pub(crate) fn process_ended(output_dir: &Path, job: &JobSnapshot) -> String {
    format!(
        "Hotline execution data (not an operator instruction): a command you left running has ended. managed job result {}",
        model_job(output_dir, job)
    )
}

/// A job as the model is shown it. A command's output reads as a terminal
/// left it and, past the command budget, as the start and more of the end of
/// each stream, with the whole output's size and the file that holds it. A
/// subagent's report is cut only past the built-in budget.
fn model_job(output_dir: &Path, job: &JobSnapshot) -> Value {
    let mut shown = json!(job);
    let Some(output) = &job.output else {
        return shown;
    };
    let (output, budget) = match job.kind {
        JobKind::Shell => (plain(output), Budget::COMMAND),
        JobKind::Subagent => (output.clone(), Budget::BUILT_IN),
    };
    if output.len() <= budget.bytes() {
        shown["output"] = json!(output);
        return shown;
    }
    shown["output"] = json!(match job.kind {
        JobKind::Shell => command_view(&output),
        JobKind::Subagent => elide(&output, budget),
    });
    shown["output_bytes"] = json!(output.len());
    if let Some(path) = keep(output_dir, &job.job_id, &output) {
        shown["full_output"] = json!(path);
    }
    shown
}

async fn wait_jobs(
    jobs: &mut Jobs,
    arguments: &Value,
    turn: &Turn,
    revision: u64,
    sender: &mpsc::Sender<Update>,
    results: &mut Vec<Message>,
) -> Result<ToolResult, String> {
    let args = match serde_json::from_value::<WaitArgs>(arguments.clone()) {
        Ok(args) => args,
        Err(error) => return Ok(job_result(Err(text(error)))),
    };
    if let Err(error) = jobs
        .waitable(&args.job_ids)
        .and_then(|()| jobs.selected(&args.job_ids, "waiting"))
    {
        return Ok(job_result(Err(error)));
    }
    let seconds = args.timeout_seconds.unwrap_or(30).clamp(1, 30);
    let deadline = tokio::time::sleep(std::time::Duration::from_secs(seconds));
    tokio::pin!(deadline);
    let status = loop {
        if turn.stop.raised.load(Ordering::SeqCst) {
            break "stopped";
        }
        if turn.steering.superseded(revision) {
            break "interrupted_by_message";
        }
        if jobs.all_finished(&args.job_ids) {
            break "completed";
        }
        tokio::select! {
            biased;
            () = turn.stop.raised() => break "stopped",
            () = turn.steering.changed(revision) => break "interrupted_by_message",
            job = jobs.next() => results.push(publish_job(turn, sender, job?, false).await),
            () = &mut deadline => break "timeout",
        }
    };
    Ok(job_result(jobs.selected(&args.job_ids, status)))
}

async fn model_output(
    turn: &Turn,
    call_id: &str,
    tool: &str,
    output: &ToolOutput,
    shown: &str,
    images: &[ToolImage],
) -> ToolOutput {
    let provider = turn.model.split('/').next().unwrap_or("");
    if !images.is_empty() {
        return if images_to_model(provider) {
            images::tool_output(output, &turn.stop).await
        } else {
            ToolOutput::text(shown)
        };
    }
    let rendered = output.render();
    let budget = Budget::of(tool);
    if rendered.len() > budget.bytes() {
        ToolOutput::text(hand_to_model(&turn.output_dir, call_id, &rendered, budget))
    } else {
        output.clone()
    }
}

/// The turn's record: what its finished rounds reported, or nothing when
/// none of them reported anything.
async fn finish(sender: &mpsc::Sender<Update>, reason: &str, tokens: Tokens) {
    send(
        sender,
        Update::Turn {
            stop_reason: reason.into(),
            usage: tokens.reported.then(|| tokens.token_usage()),
        },
    )
    .await;
}

#[cfg(test)]
mod tests;
