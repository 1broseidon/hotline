//! Hotline Agent: the driver that runs the model in this process, on Rig.
//!
//! The shared loop owns each ordinary Rig model request and tool dispatch.
//! Steering replaces an inference attempt while preserving completed context;
//! Stop ends the activity. Provider construction and wire formats remain Rig's.

mod build;
mod granted;
mod history;
mod images;
mod recovery;
pub(crate) mod rounds;
mod strict;
mod tool_output;
mod turn;

use super::failure::{Failure, Kind};
use build::{
    Reuse, agent_builder, completion_model, copilot_responses, effort_config, request_settings,
    speed_config,
};
pub(crate) use build::{choice_of, is_standard, offered_tiers, speed_choices, tier_of};
use history::{chunk_into, elide, flush, hand_to_model, images_to_model, keep, plain, send};
use images::Input;
#[cfg(test)]
use images::user_message;
pub(crate) use tool_output::publish_ledger;
pub(crate) use tool_output::rig_output;
use tool_output::{describe_tool, mcp_dynamic, result_of};
pub(crate) use turn::process_ended;

use super::{CapabilityLease, Driver, DriverInfo, MessageKind, ToolImage, Update, clip};
use crate::contract::{
    Attachment, AttachmentKind, ConfigChoice, FolderGrant, NoticeLevel, Persona, Reach,
};
use crate::mcp::server::TeammateTools;
use crate::mcp::{self, McpServer};
use crate::models::{self, Client};
use crate::session::{ProviderAuth, ProviderKeys};
use crate::tools::{
    self, EditFile, FindFiles, ListDirectory, ReadFile, RunCommand, SearchFiles, Workspace,
    WriteFile,
};
use crate::vault::Vault;
use async_trait::async_trait;
use futures_util::StreamExt;
use rig::message::{
    DocumentSourceKind, Image, ImageMediaType, Message, ToolResultContent, UserContent,
};
use rig::tool::{DynamicTool, ToolExecutionError, ToolOutput};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{Mutex as AsyncMutex, Notify, mpsc};

/// How many rounds of tool calls one prompt may take. High enough that no
/// prompt reaches it: the human's Stop is the cap on a long-running turn, and
/// a ceiling that ends a turn on its own is a teammate that quits mid-job.
const MAX_TURNS: usize = 10_000;

/// The name a teammate on this driver answers to.
const AGENT_NAME: &str = "Hotline Agent";

/// Only the tool's subject, not the whole command, goes in the title line.
const TITLE_CHARS: usize = 120;

/// How much of a result the model is shown, from its start and from its end.
/// Anything longer is kept whole on disk beside the tape, and the model is
/// told where, so it can search or read the rest. What the model is shown
/// stays in the conversation and goes out again with every later request in
/// the chapter, so each kind of result gets only what it needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Budget {
    head: usize,
    tail: usize,
}

impl Budget {
    /// A command's output. A build or a test run says how it went at the
    /// end, so most of this comes from there: a megabyte of log costs the
    /// conversation 16 KiB.
    const COMMAND: Self = Self {
        head: 4 * 1024,
        tail: 12 * 1024,
    };
    /// What a granted server or the computer answers. The computer pages its
    /// own output well inside this; the budget stops a server that doesn't.
    const EXTERNAL: Self = Self {
        head: 32 * 1024,
        tail: 32 * 1024,
    };
    /// Hotline's own tools, and a subagent's report. A file read already
    /// stops at 2000 lines and says where to go on, and cutting it shorter
    /// would only cost more reads.
    const BUILT_IN: Self = Self {
        head: 128 * 1024,
        tail: 128 * 1024,
    };

    /// A tool's budget by its name: a granted server's tools, the
    /// computer's among them, are named `{server}__{tool}`, and a granted
    /// tool may also be reached through `call_tool`.
    fn of(tool: &str) -> Self {
        if tool.contains("__") || tool == granted::CALL {
            Self::EXTERNAL
        } else {
            Self::BUILT_IN
        }
    }

    fn bytes(self) -> usize {
        self.head + self.tail
    }

    /// `bytes` of a command's output, weighted to its end like the whole.
    fn share(bytes: usize) -> Self {
        Self {
            head: bytes / 4,
            tail: bytes - bytes / 4,
        }
    }
}

/// A command's output cut to the command budget. The shell writes stdout,
/// then stderr after a line of its own, and each keeps its own start and
/// end: a test run's failures on stdout outlast a long compile on stderr.
fn command_view(output: &str) -> String {
    let budget = Budget::COMMAND.bytes();
    if output.len() <= budget {
        return output.to_string();
    }
    let Some((stdout, stderr)) = output.split_once(crate::tools::STDERR_LINE) else {
        return elide(output, Budget::COMMAND);
    };
    let half = budget / 2;
    let out = if stderr.len() < half {
        budget - stderr.len()
    } else {
        stdout.len().min(half)
    };
    format!(
        "{}{}{}",
        elide(stdout, Budget::share(out)),
        crate::tools::STDERR_LINE,
        elide(stderr, Budget::share(budget - out))
    )
}

/// One answer, with no tools and no conversation: the note that closes a
/// chapter, and anything else that asks a model a single question.
///
/// This is not a session and does not become one. The system prompt is the
/// agent's preamble, which is how a Rig agent is told the rules for an answer
/// it will give exactly once.
pub async fn complete(
    keys: &HashMap<String, ProviderAuth>,
    model_id: &str,
    system: &str,
    prompt: &str,
    output_limit: Option<u64>,
) -> Result<String, String> {
    let agent = completion_builder(keys, model_id, output_limit)
        .await?
        .preamble(system)
        .build();
    agent
        .prompt(prompt)
        .await
        .map(|response| response.output())
        .map_err(|error| error.to_string())
}

/// Shared provider construction for bounded room services that own no teammate.
pub(crate) async fn completion_builder(
    keys: &HashMap<String, ProviderAuth>,
    model_id: &str,
    output_limit: Option<u64>,
) -> Result<rig::agent::AgentBuilder, String> {
    completion_builder_with_effort(keys, model_id, None, output_limit).await
}

/// The same, at a thinking level the model lists; `None` leaves it to the
/// model.
pub(crate) async fn completion_builder_with_effort(
    keys: &HashMap<String, ProviderAuth>,
    model_id: &str,
    effort: Option<&str>,
    output_limit: Option<u64>,
) -> Result<rig::agent::AgentBuilder, String> {
    agent_builder(keys, model_id, effort, output_limit, Reuse::Once).await
}

/// One line of the conversation the agent is being started back into.
///
/// The session reads these off the tape, because the tape is the record and a
/// driver does not know there is one. Only what was said is seeded: tool calls
/// and their output are the agent's own working memory of a turn, not the
/// conversation, and replaying them would put a stale filesystem in the model's
/// head as if it were current.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    User(String),
    Agent(String),
}

type UnconsumedInputs = Vec<(String, Vec<Attachment>)>;

/// The id of Hotline Agent's speed setting: the Fast row, on a model whose
/// listing gives it a speed tier. The teammate's choice is kept under it in
/// `configChoices`, by the row's id (`on`, `ultrafast`), so a restart puts
/// it back.
pub(crate) const FAST_CONFIG: &str = "fast";

/// The Fast row's Standard: no tier asked for, and nothing sent.
pub(crate) const STANDARD: &str = models::STANDARD_SPEED;

/// Hotline Agent for one teammate.
pub struct InProcess {
    keys: Arc<dyn ProviderKeys>,
    preamble: String,
    /// Learned at `start`, from the persona: where relative paths start and
    /// where commands run.
    cwd: Mutex<PathBuf>,
    /// Learned at `start` with the cwd: the folders the person granted
    /// besides it. A change to them restarts the session, so a handle built
    /// from these never outlives the grant it was built from.
    folders: Mutex<Vec<FolderGrant>>,
    /// Which directory the working directory must be, under workspace
    /// reach: the record's `cwdIdentity`, learned at `start` with the cwd.
    cwd_identity: Mutex<Option<String>>,
    model: Mutex<String>,
    /// The effort the next request will send, when the current model lists it.
    effort: Mutex<Option<String>>,
    /// The speed tier the next request asks for, when the current model's
    /// listing gives it; `None` is Standard.
    tier: Mutex<Option<String>>,
    history: Arc<AsyncMutex<Vec<Message>>>,
    /// This conversation's prompt-cache key, the same on every request.
    cache_key: String,
    history_origin: Arc<Mutex<Option<recovery::Origin>>>,
    /// The stop for the turn in flight. A fresh one per prompt, so a stop
    /// nobody was running is not still standing over the next turn.
    stop: Mutex<Arc<Stop>>,
    steering: Mutex<Option<Arc<turn::Steering>>>,
    unconsumed: Arc<Mutex<UnconsumedInputs>>,
    /// Directory oversized tool results are written into, one `{call id}.txt`
    /// each. Created on first use so a teammate that never overflows never
    /// gets a folder.
    output_dir: PathBuf,
    /// Servers this teammate's policy granted. Connected at `start`, live
    /// until this driver is dropped.
    mcp_servers: Vec<McpServer>,
    /// Policy ids that named a server the room no longer has.
    mcp_missing: Vec<String>,
    mcp: Mutex<Option<mcp::Connections>>,
    /// This teammate's tools over its own conversation. In this process they
    /// are the functions themselves, not a server reached over a transport:
    /// Hotline Agent and Hotline's MCP server are two halves of one program.
    teammate: TeammateTools,
    /// Shared with every tool handle this session created.
    capability: Option<CapabilityLease>,
    /// Protected MCP OAuth registrations and tokens. None is retained for
    /// standalone test drivers, which keep OAuth servers refused.
    mcp_vault: Option<Arc<Vault>>,
    /// Commands this session's turns left running when they replied. They
    /// die with the driver, and with [`Driver::invalidate`].
    processes: Arc<crate::session::jobs::Processes>,
    /// Where each finished round's tokens are written; none in a test that
    /// builds a driver of its own.
    rounds: Option<Arc<rounds::Log>>,
    /// The session this one's model requests route by, when it is a helper
    /// another session started ([`Driver::route_with`]).
    parent: Mutex<Option<super::ParentRoute>>,
    /// The session's ChatGPT connection, which its turns share.
    chatgpt_socket: Arc<crate::providers::chatgpt::socket::Socket>,
}

impl InProcess {
    pub fn new(
        keys: Arc<dyn ProviderKeys>,
        preamble: String,
        said: Vec<Said>,
        output_dir: PathBuf,
        teammate: TeammateTools,
    ) -> Self {
        let history = said
            .into_iter()
            .map(|line| match line {
                Said::User(text) => Message::user(text),
                Said::Agent(text) => Message::assistant(text),
            })
            .collect();
        Self {
            keys,
            preamble,
            cwd: Mutex::new(PathBuf::new()),
            folders: Mutex::new(Vec::new()),
            cwd_identity: Mutex::new(None),
            model: Mutex::new(String::new()),
            effort: Mutex::new(None),
            tier: Mutex::new(None),
            history: Arc::new(AsyncMutex::new(history)),
            cache_key: uuid::Uuid::new_v4().to_string(),
            history_origin: Arc::new(Mutex::new(None)),
            stop: Mutex::new(Arc::new(Stop::default())),
            steering: Mutex::new(None),
            unconsumed: Arc::new(Mutex::new(Vec::new())),
            output_dir: output_dir.clone(),
            mcp_servers: Vec::new(),
            mcp_missing: Vec::new(),
            mcp: Mutex::new(None),
            teammate,
            capability: None,
            mcp_vault: None,
            processes: crate::session::jobs::Processes::new(output_dir),
            rounds: None,
            parent: Mutex::new(None),
            chatgpt_socket: Arc::default(),
        }
    }

    /// Each finished round's tokens written to `log` ([`rounds`]).
    pub(crate) fn with_rounds(mut self, log: rounds::Log) -> Self {
        self.rounds = Some(Arc::new(log));
        self
    }

    /// The MCP servers this teammate may use, selected before the driver
    /// is built so `start` can connect without asking the room again.
    pub fn with_mcp(mut self, servers: Vec<McpServer>, missing: Vec<String>) -> Self {
        self.mcp_servers = servers;
        self.mcp_missing = missing;
        self
    }

    pub(crate) fn with_capability(mut self, capability: CapabilityLease) -> Self {
        self.capability = Some(capability);
        self
    }

    pub(crate) fn with_mcp_vault(mut self, vault: Arc<Vault>) -> Self {
        self.mcp_vault = Some(vault);
        self
    }

    /// Every account's models as the desk lists them; a test double with no
    /// accounts lists its keys' models.
    fn choices(&self, keys: &HashMap<String, ProviderAuth>) -> Vec<ConfigChoice> {
        self.keys.model_choices().unwrap_or_else(|| {
            models::choices(
                keys,
                &self.keys.enabled_models(),
                &self.keys.account_models(),
                &self.keys.model_metadata(),
            )
        })
    }

    /// The Fast row chosen: Standard (`off`, `false` or nothing) asks for
    /// no tier; `on` (or `true`) and `ultrafast` ask for theirs, when the
    /// model's listing gives it.
    fn set_tier(&self, value: &str) -> Result<DriverInfo, String> {
        let keys = self.keys.provider_auth();
        let model = lock(&self.model).clone();
        if is_standard(value) {
            *lock(&self.tier) = None;
            return Ok(self.info(&keys));
        }
        let tiers = self.keys.tiers(&model);
        let Some(tier) = tier_of(value).filter(|tier| tiers.iter().any(|one| one == tier)) else {
            let label = models::label_of(&model).unwrap_or(model);
            return Err(format!("{value} is not a speed {label} offers."));
        };
        *lock(&self.tier) = Some(tier.to_string());
        let levels = self.keys.efforts(&model);
        let choices = self.choices(&keys);
        Ok(self.info_with(model, levels, tiers, choices))
    }

    fn info(&self, keys: &HashMap<String, ProviderAuth>) -> DriverInfo {
        let model = lock(&self.model).clone();
        let levels = self.keys.efforts(&model);
        let tiers = self.keys.tiers(&model);
        let choices = self.choices(keys);
        self.info_with(model, levels, tiers, choices)
    }

    fn info_with(
        &self,
        model: String,
        levels: Vec<String>,
        tiers: Vec<String>,
        choices: Vec<ConfigChoice>,
    ) -> DriverInfo {
        let effort = lock(&self.effort).clone();
        let tier = lock(&self.tier).clone();
        let metadata = self.keys.model_metadata();
        let mut configs = effort_config(levels, effort.as_deref());
        configs.extend(speed_config(&tiers, tier.as_deref()));
        DriverInfo {
            agent_name: AGENT_NAME.to_string(),
            capabilities: crate::contract::SessionCapabilities {
                active_input: true,
                ..Default::default()
            },
            models: choices,
            model_label: metadata
                .get(&*models::base_id(&model))
                .map(|model| model.name.clone())
                .or_else(|| models::label_of(&model)),
            current_model_id: model,
            configs,
            ..DriverInfo::default()
        }
    }
}

#[async_trait]
impl Driver for InProcess {
    fn current_info(&self) -> Option<DriverInfo> {
        Some(self.info(&self.keys.provider_auth()))
    }

    /// A started driver has a model unless the desk had no provider to give
    /// it one.
    fn startup_failure(&self) -> Option<String> {
        lock(&self.model)
            .is_empty()
            .then(|| Failure::no_provider().notice())
    }

    async fn start(&self, persona: &Persona) -> Result<DriverInfo, String> {
        if let Some(capability) = &self.capability {
            capability.check()?;
        }
        let keys = self.keys.provider_auth();
        // With no provider there is nothing to run a model on. The teammate
        // still comes up, with no model, so it can say why before anyone
        // sends it a word: see `startup_failure`.
        if keys.is_empty() {
            return Ok(self.info(&keys));
        }
        let choices = self.choices(&keys);
        let preferred = self.keys.preferred_model();
        let model = model_for(
            persona.model_id.as_deref(),
            preferred.as_deref(),
            &choices,
        )
        .ok_or_else(|| {
            "No model key is available to Hotline Agent. Add a provider key under Settings → Agents."
                .to_string()
        })?;
        *lock(&self.cwd) = PathBuf::from(&persona.cwd);
        *lock(&self.folders) = persona.folders.clone().unwrap_or_default();
        *lock(&self.cwd_identity) = crate::session::bound_identity(persona).map(str::to_string);
        lock(&self.model).clone_from(&model);
        // The stored effort when the model lists it, else the blank's
        // default, so a fresh teammate is never sent without a level the
        // model offers.
        let levels = self.keys.efforts(&model);
        *lock(&self.effort) = persona
            .effort_id
            .clone()
            .filter(|id| levels.contains(id))
            .or_else(|| models::default_effort(&levels));
        // The stored tier when the model's listing still gives it, else
        // Standard, quietly: a tier the account no longer lists is not sent.
        let tiers = self.keys.tiers(&model);
        *lock(&self.tier) = persona
            .config_choices
            .get(FAST_CONFIG)
            .and_then(|chosen| tier_of(chosen))
            .filter(|tier| tiers.iter().any(|one| one == tier))
            .map(str::to_string);
        let connected = mcp::connect_with_capability_and_vault(
            &persona.id,
            &self.mcp_servers,
            self.capability.clone(),
            self.mcp_vault.clone(),
        )
        .await;
        if let Some(capability) = &self.capability {
            capability.check()?;
        }
        // A subagent's start is not the teammate's: the ledger says what the
        // teammate's own session was built with, and a run built without its
        // computer must not rewrite that.
        if !self.teammate.in_run() && !self.teammate.in_work() {
            publish_ledger(
                persona,
                &self.mcp_missing,
                &connected,
                self.teammate.offers_subagents(),
                &self.teammate.tool_names(),
            );
        }
        *lock(&self.mcp) = Some(connected);
        Ok(self.info_with(model, levels, tiers, choices))
    }

    async fn prompt(
        &self,
        text: String,
        attachments: Vec<Attachment>,
        reach: Reach,
    ) -> mpsc::Receiver<Update> {
        self.start(Some(Input::Attachments(text, attachments)), reach, true)
            .await
    }

    async fn prompt_unasked(
        &self,
        text: String,
        attachments: Vec<Attachment>,
        reach: Reach,
    ) -> mpsc::Receiver<Update> {
        self.start(Some(Input::Attachments(text, attachments)), reach, false)
            .await
    }

    /// The failed turn again on the history it left: the person's line is
    /// already its last message (with any reply that was shown before the
    /// failure, and the note saying so), so nothing is added twice. A history
    /// that no longer ends there, after a restart that lost it, is asked the
    /// words again.
    async fn retry(
        &self,
        text: String,
        attachments: Vec<Attachment>,
        reach: Reach,
    ) -> mpsc::Receiver<Update> {
        let resumable = matches!(self.history.lock().await.last(), Some(Message::User { .. }));
        let message = (!resumable).then(|| Input::Attachments(text, attachments));
        self.start(message, reach, true).await
    }

    fn steer(&self, text: String, attachments: Vec<Attachment>) -> bool {
        lock(&self.steering)
            .as_ref()
            .is_some_and(|steering| steering.admit(Input::Attachments(text, attachments)))
    }

    fn note(&self, text: String) -> bool {
        lock(&self.steering)
            .as_ref()
            .is_some_and(|steering| steering.note(text))
    }

    fn take_unconsumed(&self) -> Vec<(String, Vec<Attachment>)> {
        std::mem::take(&mut *lock(&self.unconsumed))
    }

    fn subscribe_wakes(
        &self,
    ) -> Option<mpsc::UnboundedReceiver<crate::session::jobs::ProcessReturn>> {
        Some(self.processes.subscribe())
    }

    fn processes(&self) -> Option<Arc<crate::session::jobs::Processes>> {
        Some(self.processes.clone())
    }

    fn route_with(&self, parent: &super::ParentRoute) {
        *lock(&self.parent) = Some(parent.clone());
    }

    fn cancel(&self) {
        if let Some(steering) = lock(&self.steering).as_ref() {
            steering.close_admission();
        }
        lock(&self.stop).raise();
    }

    fn invalidate(&self) {
        if let Some(capability) = &self.capability {
            capability.revoke();
        }
        self.cancel();
        self.processes.stop_all();
        // Dropping the live connections closes transports and kills granted
        // stdio server groups immediately. Cloned McpTool handles still carry
        // the lease and refuse calls after the room advances it.
        lock(&self.mcp).take();
    }

    async fn set_model(&self, model_id: &str) -> Result<DriverInfo, String> {
        // A model on a named account is set only while that account is
        // there; the switch itself lands on the next turn, never this one.
        let (held, base) = crate::session::account_keys(&*self.keys, model_id)?;
        let provider = base.split('/').next().unwrap_or("");
        if !held.contains_key(provider) {
            return Err(format!(
                "No connection for {provider} is available on this desk."
            ));
        }
        let keys = self.keys.provider_auth();
        *lock(&self.model) = model_id.to_string();
        // A model switch keeps the effort only when the new model lists it;
        // otherwise the new model's blank default stands.
        let levels = self.keys.efforts(model_id);
        {
            let mut effort = lock(&self.effort);
            if !effort
                .as_ref()
                .is_some_and(|current| levels.contains(current))
            {
                *effort = models::default_effort(&levels);
            }
        }
        // And the tier, only when the new model's listing gives it.
        let tiers = self.keys.tiers(model_id);
        {
            let mut tier = lock(&self.tier);
            if tier
                .as_ref()
                .is_some_and(|current| !tiers.contains(current))
            {
                *tier = None;
            }
        }
        let choices = self.choices(&keys);
        Ok(self.info_with(model_id.to_string(), levels, tiers, choices))
    }

    async fn set_config(&self, config_id: &str, value: &str) -> Result<DriverInfo, String> {
        if config_id == FAST_CONFIG {
            return self.set_tier(value);
        }
        if config_id != "effort" {
            return Err("This agent does not offer that setting.".to_string());
        }
        let keys = self.keys.provider_auth();
        let model = lock(&self.model).clone();
        let levels = self.keys.efforts(&model);
        if value.is_empty() {
            *lock(&self.effort) = models::default_effort(&levels);
            let tiers = self.keys.tiers(&model);
            let choices = self.choices(&keys);
            return Ok(self.info_with(model, levels, tiers, choices));
        }
        if !levels.iter().any(|id| id == value) {
            let label = models::label_of(&model).unwrap_or(model);
            return Err(format!("{value} is not an effort {label} offers."));
        }
        *lock(&self.effort) = Some(value.to_string());
        let tiers = self.keys.tiers(&model);
        let choices = self.choices(&keys);
        Ok(self.info_with(model, levels, tiers, choices))
    }
}

/// An explicit model selection survives discovery and picker filtering. If
/// access disappeared, starting that model fails without routing its prompts
/// to a different model. Only a teammate with no preference takes the first.
fn model_for(
    persona_model: Option<&str>,
    preferred: Option<&str>,
    choices: &[ConfigChoice],
) -> Option<String> {
    persona_model
        .or(preferred)
        .map(str::to_string)
        .or_else(|| choices.first().map(|choice| choice.id.clone()))
}

/// How many updates may be in flight before the turn waits for the session to
/// catch up. Deltas arrive faster than anything else on this channel, and a
/// turn that outran its reader would either grow without bound or lose text;
/// waiting is the only answer that keeps the message whole.
const UPDATE_DEPTH: usize = 256;

/// The human's Stop, for one turn.
///
/// A latch and not a wake. `Notify::notify_waiters` reaches only what is
/// registered at that instant, and a turn spends most of itself elsewhere —
/// waiting on the first model round trip, or parked pushing an update into a
/// full channel. Stop pressed in any of those moments used to be discarded
/// and the turn ran on, tools and all. The flag is raised first and the wake
/// second, so a waiter that reads the flag as clear is a waiter the wake has
/// not yet passed.
#[derive(Default)]
struct Stop {
    raised: AtomicBool,
    woken: Notify,
}

impl Stop {
    fn raise(&self) {
        self.raised.store(true, Ordering::SeqCst);
        self.woken.notify_waiters();
    }

    /// Resolves once this turn has been stopped, whether that happened while
    /// something was waiting here or before anything was.
    async fn raised(&self) {
        loop {
            let woken = self.woken.notified();
            if self.raised.load(Ordering::SeqCst) {
                return;
            }
            woken.await;
        }
    }
}

impl InProcess {
    /// One turn: a new message, or none to go again on the history as it is.
    /// `asked` is whether the person is waiting on its reply ([`Turn::asked`]).
    async fn start(
        &self,
        message: Option<Input>,
        reach: Reach,
        asked: bool,
    ) -> mpsc::Receiver<Update> {
        let (sender, receiver) = mpsc::channel(UPDATE_DEPTH);
        if let Some(capability) = &self.capability
            && let Err(error) = capability.check()
        {
            let _ = sender.try_send(Update::Notice {
                level: NoticeLevel::Error,
                text: error,
            });
            let _ = sender.try_send(Update::Turn {
                stop_reason: "revoked".to_string(),
                usage: None,
            });
            return receiver;
        }
        // The stop this turn answers to, installed before the turn is spawned
        // so a Stop pressed the instant the prompt returns still finds it.
        let stop = Arc::new(Stop::default());
        *lock(&self.stop) = stop.clone();
        let steering = Arc::new(turn::Steering::default());
        *lock(&self.steering) = Some(steering.clone());
        let mut mcp_tools: Vec<DynamicTool> = self.teammate.as_dynamic();
        // The computer's tools are definitions; a granted server's are named
        // in the preamble and reached through two fixed tools.
        let (granted, computer): (Vec<_>, Vec<_>) = lock(&self.mcp)
            .as_ref()
            .map(|connected| connected.tools.clone())
            .unwrap_or_default()
            .into_iter()
            .partition(granted::is_granted);
        mcp_tools.extend(computer.into_iter().map(mcp_dynamic));
        let index = granted::index(&granted);
        if !granted.is_empty() {
            mcp_tools.extend(granted::tools(granted));
        }
        // The teammate's account, resolved now and owned by this turn: a
        // switch made while it runs lands on the next one. An account that
        // is gone fails the turn rather than run it on another account.
        let identity = lock(&self.model).clone();
        let (keys, model) = match crate::session::account_keys(&*self.keys, &identity) {
            Ok(resolved) => resolved,
            Err(error) => {
                let _ = sender.try_send(Update::Notice {
                    level: NoticeLevel::Error,
                    text: Failure::account_gone(error, &identity).notice(),
                });
                let _ = sender.try_send(Update::Turn {
                    stop_reason: "failed".to_string(),
                    usage: None,
                });
                return receiver;
            }
        };
        let metadata = self.keys.model_metadata();
        let output_limit = metadata.get(&model).and_then(|model| model.output_limit);
        // A helper routes by its parent only on the parent's own ChatGPT
        // sign-in; on another account or provider it routes by its own key.
        let credential = chatgpt_credential(&keys, &model);
        let chatgpt = chatgpt_link(
            &self.cache_key,
            lock(&self.parent).as_ref(),
            credential.as_deref(),
            self.chatgpt_socket.clone(),
        );
        let meter = turn::ChatMeter::for_model(self.keys.budget(), &keys, &model, &metadata);
        let turn = Turn {
            keys,
            identity,
            model: model.clone(),
            output_limit,
            context_limit: metadata.get(&model).and_then(|m| m.context_limit),
            meter,
            effort: lock(&self.effort).clone(),
            tier: lock(&self.tier).clone(),
            preamble: if index.is_empty() {
                self.preamble.clone()
            } else {
                format!("{}\n\n{index}", self.preamble)
            },
            cwd: lock(&self.cwd).clone(),
            folders: lock(&self.folders).clone(),
            cwd_identity: lock(&self.cwd_identity).clone(),
            reach,
            history: self.history.clone(),
            cache_key: self.cache_key.clone(),
            // A helper this turn starts routes by the same session it does,
            // when this turn is on a ChatGPT sign-in and the helper is too.
            delegate: self
                .teammate
                .delegate(credential.map(|credential| super::ParentRoute {
                    session: chatgpt.route.clone(),
                    credential,
                })),
            chatgpt,
            stop,
            steering,
            output_dir: self.output_dir.clone(),
            mcp_tools,
            capability: self.capability.clone(),
            shell_secrets: self.teammate.shell_secrets(),
            processes: self.processes.clone(),
            asked,
            returns: self.teammate.returns(),
            ownership: self.teammate.ownership(),
            rounds: self.rounds.clone(),
        };
        let history_origin = self.history_origin.clone();
        let unconsumed = self.unconsumed.clone();
        tokio::spawn(async move {
            // A move to another account is a new origin too: what one
            // account's model reasoned is not handed to another's.
            let origin = recovery::Origin::of(&turn.identity, &turn.model, &turn.keys);
            let changed = lock(&history_origin)
                .as_ref()
                .is_some_and(|previous| previous != &origin);
            if changed {
                let mut history = turn.history.lock().await;
                *history = recovery::fresh(&history, &turn.output_dir);
            }
            *lock(&history_origin) = Some(origin);
            let message = match message {
                Some(message) => Some(message.prepare(&turn.stop).await),
                None => None,
            };
            let result = turn.run(&sender, message).await;
            let pending = turn.steering.close();
            if !turn.stop.raised.load(Ordering::SeqCst) {
                for input in pending {
                    if let Input::Attachments(text, attachments) = input {
                        lock(&unconsumed).push((text, attachments));
                    }
                }
            }
            if let Err(error) = result {
                let mut error = error.checked_against_sign_in(&turn.model, &turn.keys).await;
                for auth in turn.keys.values() {
                    match auth {
                        ProviderAuth::ApiKey(key)
                        | ProviderAuth::Custom {
                            api_key: Some(key), ..
                        } => error.redact_value(key),
                        _ => {}
                    }
                }
                let _ = sender
                    .send(Update::Notice {
                        level: NoticeLevel::Error,
                        text: error.notice(),
                    })
                    .await;
                send(
                    &sender,
                    Update::Turn {
                        stop_reason: "failed".into(),
                        usage: None,
                    },
                )
                .await;
            }
        });
        receiver
    }
}

/// Everything one turn needs, taken from the session at the moment it starts
/// so the turn owns it and the driver stays free to answer other calls.
struct Turn {
    keys: HashMap<String, ProviderAuth>,
    /// The teammate's model id as chosen, naming its account when it has one.
    identity: String,
    /// The plain `provider/model` the turn asks for, on `keys`.
    model: String,
    /// The Chat budget this turn's rounds are metered against; `None` for a
    /// model that costs nothing per token, or a desk without budgets.
    meter: Option<turn::ChatMeter>,
    output_limit: Option<u64>,
    context_limit: Option<u64>,
    effort: Option<String>,
    /// The speed tier every round asks for; `None` is Standard.
    tier: Option<String>,
    preamble: String,
    cwd: PathBuf,
    folders: Vec<FolderGrant>,
    cwd_identity: Option<String>,
    reach: Reach,
    history: Arc<AsyncMutex<Vec<Message>>>,
    /// The session's prompt-cache key, sent with every round.
    cache_key: String,
    /// What this session's ChatGPT requests share from turn to turn.
    chatgpt: crate::providers::chatgpt::Link,
    stop: Arc<Stop>,
    steering: Arc<turn::Steering>,
    output_dir: PathBuf,
    mcp_tools: Vec<DynamicTool>,
    capability: Option<CapabilityLease>,
    /// Who runs this teammate's subagents, when this session may start them.
    delegate: Option<Arc<dyn crate::session::jobs::Delegate>>,
    /// What each shell command is handed of the teammate's desk-shell grants.
    shell_secrets: Arc<dyn tools::ShellSecrets>,
    /// Where a command the turn leaves running goes.
    processes: Arc<crate::session::jobs::Processes>,
    /// Whether the person is waiting on this turn's reply: it began on
    /// their line, or a Retry of it. A turn begun on a line of Hotline's own
    /// (work that came back, a wake) may end with the model saying nothing.
    asked: bool,
    /// The line said with a result that comes back when nobody waits on it
    /// ([`crate::session::returns`]); none for a run's turn.
    returns: Option<crate::session::returns::Note>,
    ownership: crate::session::ownership::Track,
    /// Where each round that finishes writes what it used ([`rounds`]).
    rounds: Option<Arc<rounds::Log>>,
}

impl Turn {
    /// A turn on the history, after `message` when there is one; a retry has
    /// none, because the line it answers is already the history's last.
    #[expect(clippy::result_large_err, reason = "Failure is the whole diagnosis")]
    async fn run(
        &self,
        sender: &mpsc::Sender<Update>,
        message: Option<Message>,
    ) -> Result<(), Failure> {
        // Keep admitted input even if workspace or provider construction fails.
        if let Some(message) = message {
            self.history.lock().await.push(message);
        }
        if self.stop.raised.load(Ordering::SeqCst) {
            send(
                sender,
                Update::Turn {
                    stop_reason: "aborted".into(),
                    usage: None,
                },
            )
            .await;
            return Ok(());
        }
        if let Some(capability) = &self.capability {
            capability.check()?;
        }
        let workspace = Workspace::open_with_capability(
            self.cwd.clone(),
            self.reach,
            self.output_dir.clone(),
            &self.folders,
            self.cwd_identity.as_deref(),
            self.capability.clone(),
        )
        .map_err(|error| error.to_string())?;
        let mut tools = rig::tool::ToolSet::default();
        tools.add_tool(ListDirectory::new(workspace.clone()));
        tools.add_tool(ReadFile::new(workspace.clone()));
        tools.add_tool(SearchFiles::new(workspace.clone()));
        tools.add_tool(FindFiles::new(workspace.clone()));
        tools.add_tool(WriteFile::new(workspace.clone()));
        tools.add_tool(EditFile::new(workspace.clone()));
        let shell = tools::shell_available(self.reach)
            .is_ok()
            .then(|| RunCommand::new(workspace).with_secrets(self.shell_secrets.clone()));
        for tool in &self.mcp_tools {
            tools.add_dynamic_tool(tool.clone());
        }
        let model = completion_model(
            &self.keys,
            &self.model,
            self.tier.as_deref(),
            Reuse::Rounds,
            Some(&self.chatgpt),
        )
        .await?;
        let template = turn::Template {
            tools: tools.tool_definitions(),
            settings: self.settings(self.output_limit)?,
        };
        turn::run(&model, template, &tools, self, sender, shell).await
    }
}

impl Turn {
    /// What every round of this turn sends: the model's settings, and the
    /// session's cache key so the rounds find each other's prompt cache. On
    /// a ChatGPT sign-in that is the key its link names (a helper's may be
    /// its parent's); any other provider is sent the session's own.
    fn settings(&self, output_limit: Option<u64>) -> Result<build::RequestSettings, String> {
        let cache_key = if is_chatgpt(&self.model) {
            self.chatgpt.key.clone()
        } else {
            self.cache_key.clone()
        };
        Ok(build::RequestSettings {
            cache_key: Some(cache_key),
            ..request_settings(
                &self.keys,
                &self.model,
                self.effort.as_deref(),
                self.tier.as_deref(),
                output_limit,
                Reuse::Rounds,
            )?
        })
    }
}

/// What a session whose key is `own`, on the ChatGPT sign-in `credential`
/// (none for another provider), routes its requests by: its own session,
/// unless the helper route switch says to follow a parent that went on that
/// same sign-in.
fn chatgpt_link(
    own: &str,
    parent: Option<&super::ParentRoute>,
    credential: Option<&Path>,
    socket: Arc<crate::providers::chatgpt::socket::Socket>,
) -> crate::providers::chatgpt::Link {
    chatgpt_link_with(
        own,
        parent,
        credential,
        socket,
        crate::providers::chatgpt::HelperRoute::from_env(),
    )
}

fn chatgpt_link_with(
    own: &str,
    parent: Option<&super::ParentRoute>,
    credential: Option<&Path>,
    socket: Arc<crate::providers::chatgpt::socket::Socket>,
    route: crate::providers::chatgpt::HelperRoute,
) -> crate::providers::chatgpt::Link {
    let parent = parent.filter(|parent| credential == Some(parent.credential.as_path()));
    crate::providers::chatgpt::Link::for_session(
        own,
        parent.map(|parent| parent.session.as_str()),
        socket,
        route,
    )
}

/// Whether `model` is on ChatGPT's own client.
fn is_chatgpt(model: &str) -> bool {
    model
        .split_once('/')
        .and_then(|(provider, _)| models::wiring(provider))
        .is_some_and(|wiring| wiring.client == Client::ChatGpt)
}

/// The ChatGPT sign-in `model` runs on with `keys`: its login directory, or
/// `None` for any other provider.
fn chatgpt_credential(keys: &HashMap<String, ProviderAuth>, model: &str) -> Option<PathBuf> {
    if !is_chatgpt(model) {
        return None;
    }
    match keys.get(model.split_once('/')?.0)? {
        ProviderAuth::Login { token_dir } => Some(token_dir.clone()),
        _ => None,
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn lock<T>(held: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
