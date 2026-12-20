//! The room's live sessions: one conversation per teammate, and the funnel
//! every word of it passes through.
//!
//! A [`Driver`] runs the turn and knows nothing else. Everything that makes a
//! turn part of a room happens here, in one place, for both kinds of agent:
//!
//! - The user's line is on the tape **before** the driver sees it. What was
//!   said is a fact the moment somebody said it, and a turn that fails must
//!   not lose the message that started it.
//! - Every driver update becomes the tape events it is, in the shapes the
//!   previous edition wrote — [`crate::contract::TranscriptEvent`] pins them, and
//!   a tape written here opens in that app unchanged. An agent's message is
//!   split into bubbles ([`pacing`]) here so both kinds of agent and a
//!   peer thread get the same ones.
//! - Every append is offered to the search index. The index is rebuildable, so
//!   a failure there is printed and swallowed; a failure to write the tape is
//!   the record, and is printed too because nothing above can undo it.
//! - Deltas go out on [`Room::subscribe_deltas`] and are never written; the
//!   durable line is the message that lands when it is whole.
//! - A job on the room stream fires when its `nextAt` arrives. That clock is
//!   [`schedule`]; each firing is a turn on the job's own thread
//!   ([`job_thread`]), never the DM, and what the job tells the person comes
//!   into the DM as a post.
//! - A message goes to an agent whose context is the chapter it is in. The
//!   room opens a chapter when a session starts, closes one that has gone
//!   quiet, and replaces the agent whose chapter closed before the next
//!   message reaches it. That is [`chapters`], and it lives here for the same
//!   reason: a chapter is a fact about the room, not about the agent.
//!
//! Drivers and tools capture revocable session authority. Changes to reach,
//! tools, the workspace, or the harness invalidate old handles and queued
//! work before a live session is rebuilt.

mod agent;
mod archive;
mod asides;
mod asking;
pub(crate) mod avatar;
mod call_cards;
mod call_files;
mod chapters;
mod computer;
pub(crate) mod declared;
pub(crate) mod desk_shell;
mod dm;
mod driver_info;
pub(crate) mod exchanges;
pub(crate) mod files;
pub(crate) mod files_between;
mod frames;
pub(crate) mod generate;
pub(crate) mod grants;
mod harness_updates;
mod inbound;
pub(crate) mod inbox;
mod index;
mod job_thread;
pub(crate) mod jobs;
mod loops;
pub(crate) use hotline_room::tool_ledger as ledger;
mod calls;
mod hands;
mod lifecycle;
mod links;
mod marks;
pub(crate) mod narration;
pub(crate) mod new_teammate;
pub(crate) mod ownership;
mod pacing;
mod peers;
mod person_name;
mod plan;
pub(crate) mod post;
mod preamble;
pub(crate) mod returns;
pub(crate) use asides::ASIDE_CHARS;
pub(crate) use asking::INBOUND_SOURCE_CARD;
pub(crate) use post::{POST_CHARS, Post, SUBAGENT};
pub(crate) use preamble::preamble;

/// The tape events a run of driver updates writes, one list per update, for
/// tests outside the session that need what a step is written as.
#[cfg(test)]
pub(crate) fn events_of_updates(
    updates: Vec<crate::driver::Update>,
) -> Vec<Vec<crate::contract::TranscriptEvent>> {
    let mut in_flight = std::collections::HashMap::new();
    updates
        .into_iter()
        .map(|update| prompt::event_of(update, &mut in_flight, false, false))
        .collect()
}
pub(crate) mod capture;
pub(crate) mod consent;
mod cookie_asks;
mod cookie_lends;
mod cookie_offers;
mod prompt;
mod restored;
pub(crate) mod runner;
pub(crate) mod schedule;
mod secret_uses;
mod secrets;
mod send_trace;
mod sides;
mod space_tools;
mod start;
pub(crate) mod switch;
pub(crate) use sides::{newest_line, preview_line};
pub(crate) mod browser;
mod browser_passkeys;
mod stopping;
mod threads;
mod turns;
mod web_search;
mod workspace_root;
use chapters::sweep_idle_chapters;
use computer::ComputerLinks;
use driver_info::follow_model_changes;
pub use hotline_room::provider_auth::ProviderAuth;
use prompt::{NextChapter, PendingTool, stamped};
use secrets::PasskeyArming;
pub use stopping::Stopped;
pub(crate) use workspace_root::{bound_identity, moved_folder, moved_workspace, root_opener};
// What a session start does with a workspace, for the restore's tests.
#[cfg(test)]
pub(crate) use workspace_root::bind_root;

pub use peers::TEAMMATE_MESSAGE_MAX;
pub(crate) use schedule::{Brief, Ends, Report, Trigger};
pub use schedule::{parse_duration, parse_when};

use crate::computer::Computer;
use crate::contract::ThreadId;
use crate::contract::{
    Attachment, ChapterClose, Client, ComputerStatus, ConfigChoice, CookieSite, DeliveryCause,
    DeliveryFrom, HumanActionStatus, HumanAnswer, NoticeLevel, PasskeyRegistration,
    PasskeyRegistrationState, Persona, Reach, Receipt, RuntimeReport, SessionCapabilities,
    SessionInfo, SessionState, SharedSecret, StreamDelta, TeammateToolLedger, ToolOutput,
    ToolSourceKind, ToolState, ToolStatus, TranscriptEvent,
};
use crate::driver::acp::{self, ChildAgent};
use crate::driver::rig;
use crate::driver::rig::{InProcess, Said};
use crate::driver::{
    CapabilityEpoch, CapabilityLease, Driver, DriverInfo, HOTLINE_BACKEND_ID, MessageKind, Update,
    clip,
};
use crate::log::{Log, StreamId, thread};
use crate::mcp;
use crate::mcp::server::TeammateTools;
use crate::room;
use crate::store::chapters as chapter_view;
use crate::store::search::Indexer;
use crate::vault::Vault;
use async_trait::async_trait;
use chrono::{Local, TimeZone};
use jobs::Processes;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::{Mutex as TokioMutex, Notify, broadcast, mpsc, oneshot, watch};
use turns::Turns;

/// How much of a tool's output the transcript keeps. The model was given all
/// of it; this is the size of the bubble.
const TOOL_OUTPUT_CHARS: usize = 4_000;

/// How far behind a listener may fall before it starts missing news. Both
/// channels carry things a slow reader can recover from — a session's state is
/// re-askable, and a lost delta is made good by the message that follows it.
const BROADCAST_DEPTH: usize = 256;

/// How long a stamp left by a prompt may wait for the user line it belongs to.
///
/// A prompt and the line it puts on the tape are one motion here, so the wait
/// is nothing at all. The expiry is checked anyway, because the funnel must
/// not trust that the mark it finds was left for the line it is writing now:
/// in the previous edition a prompt could be refused between leaving the mark and
/// writing the line, and these fifteen seconds are what kept that stamp off
/// somebody's later, unrelated message.
const MARK_TTL_MS: i64 = 15_000;

/// How the idle clock runs. The first look is soon after the room opens,
/// because a chapter that went stale while Hotline was closed should be closed
/// before the person who closed it comes back; after that a minute is finer
/// than any setting the room allows, and the work is a fold nobody is waiting
/// on.
const FIRST_SWEEP: Duration = Duration::from_secs(5);
const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// While a turn is running at the idle mark, look again after this long.
const BUSY_RECHECK_MS: i64 = 10 * 60_000;

/// How long a desk browser card waits for the person before it expires,
/// and a collaboration request that is no inbox item. A held inbox item's
/// card waits as long as the item is held.
pub const HUMAN_DEADLINE: Duration = Duration::from_mins(10);

/// How long a `request_human` card that delivers stays up unanswered before
/// it is expired and the teammate told, unless the teammate asked for longer.
/// Two hours, because a card the teammate has stopped needing keeps the
/// conversation reading "needs you" on every desk and phone until it goes.
const ASK_HOURS: u32 = 2;

/// The longest a teammate may ask a card to wait: a day, for an ask that
/// really waits for the person to come back.
const ASK_MAX_HOURS: u32 = 24;

/// Where the provider credentials come from.
///
/// The room never holds a secret: it asks at the start of every turn, so a
/// key or login added on the desk is in force on the next one and nothing
/// keeps a stale copy. The desk implements this from the vault and the room
/// log; a test hands over a map.
pub trait ProviderKeys: Send + Sync {
    fn provider_auth(&self) -> HashMap<String, ProviderAuth>;

    /// The models each provider may offer in the picker. An empty map shows
    /// every model: a missing filter is not an empty one. The desk reads it
    /// from the room log each time, so a saved filter is in force on the
    /// next turn without a restart. Test doubles leave it empty.
    fn enabled_models(&self) -> HashMap<String, Vec<String>> {
        HashMap::new()
    }

    /// The model a Hotline Agent teammate starts on when it has no choice of
    /// its own: the room's `defaultModelId`, else `lastModelId`. The desk
    /// reads the log each time, like [`Self::enabled_models`]. Test doubles
    /// leave it absent.
    fn preferred_model(&self) -> Option<String> {
        None
    }

    /// Validated live metadata, keyed by exact provider/model identity. Missing
    /// fields fall back to that exact bundled entry; no labels choose routes.
    fn model_metadata(&self) -> HashMap<String, crate::contract::CatalogModel> {
        HashMap::new()
    }

    /// Discovered and permitted manual ids for each active connection. An
    /// absent provider uses bundled fallback choices; a present empty list
    /// remains empty. Test doubles leave the map empty.
    fn account_models(&self) -> HashMap<String, Vec<String>> {
        HashMap::new()
    }

    /// The effort levels a model offers on the account its id names: what
    /// that account's listing gave it, else the snapshot's. The desk reads
    /// the kept listing each time (`Vault::efforts`); test doubles have no
    /// listings, so the snapshot's.
    fn efforts(&self, model_id: &str) -> Vec<String> {
        crate::models::efforts(model_id)
    }

    /// The speed tiers besides Standard a model offers on the account its
    /// id names, by the ids a request sends: what that account's listing
    /// gave it (`Vault::tiers`). Test doubles have no listings, so none.
    fn tiers(&self, _model_id: &str) -> Vec<String> {
        Vec::new()
    }

    /// The API key saved for each web search provider that has one. The desk
    /// reads them from the vault each time, so a key saved in Settings is in
    /// force on the next search. Test doubles have none: every provider keyless.
    fn web_search_keys(&self) -> crate::websearch::Keys {
        HashMap::new()
    }

    /// The desk's spending budgets, which a teammate's turn on a per-token
    /// key is metered against (the Chat budget). Test doubles have none, so
    /// their turns are neither metered nor refused.
    fn budget(&self) -> Option<Arc<crate::voice::metering::Budget>> {
        None
    }

    /// One account's auth by its credential id, with its provider: what a
    /// model id naming that account (`provider#account/model`) runs on.
    /// `None` when the account is revoked, deleted or broken. Test doubles
    /// have no named accounts.
    fn account_auth(&self, _account: &str) -> Option<(String, ProviderAuth)> {
        None
    }

    /// Every account's models, each choice saying which account serves it,
    /// as the desk lists them. `None` leaves the driver to list the default
    /// accounts' models from [`Self::provider_auth`], as test doubles do.
    fn model_choices(&self) -> Option<Vec<crate::contract::ConfigChoice>> {
        None
    }
}

/// The credentials a turn on `model_id` runs with, and the plain
/// `provider/model` it asks for.
///
/// A plain id runs on its provider's default account, as it always has. An
/// id naming an account runs on that account and no other: its auth stands
/// in for the provider's, so everything the turn asks of that provider goes
/// to that account. An account that is gone is an error, never a quiet move
/// to the provider's other account.
pub(crate) fn account_keys(
    keys: &dyn ProviderKeys,
    model_id: &str,
) -> Result<(HashMap<String, ProviderAuth>, String), String> {
    let (base, account) = crate::models::split_account(model_id);
    let mut auth = keys.provider_auth();
    let Some(account) = account else {
        return Ok((auth, base.into_owned()));
    };
    let provider = base.split('/').next().unwrap_or_default().to_string();
    match keys.account_auth(account) {
        Some((owner, held)) if owner == provider => {
            auth.insert(provider, held);
            Ok((auth, base.into_owned()))
        }
        _ => Err(crate::models::account_gone(&provider)),
    }
}

/// What the room asks a model for: an agent to run a teammate's turns, and a
/// single answer to a single question.
///
/// The room builds its agents rather than being handed them, because it is the
/// room that decides when one is needed: a chapter closing means the next
/// message must reach a context that has never seen the chapter before it. The
/// note that closes a chapter is the other thing a model is asked for, and it
/// is asked here too — one seam for everything with a provider behind it, so
/// the room's own rules can be driven end to end without reaching one.
#[async_trait]
pub trait Agents: Send + Sync {
    /// A teammate's agent, chosen by the backend its record names, told the
    /// preamble (of which `standing` is the part that does not describe the
    /// moment it was built: see `ChildAgent::with_standing`), seeded with
    /// what has been said in the chapter it is joining, and given that
    /// teammate's own tools over its conversation. A backend
    /// this desk cannot run is refused here, in a sentence naming what is
    /// missing.
    fn agent(
        &self,
        persona: &Persona,
        preamble: String,
        standing: String,
        said: Vec<Said>,
        tools: TeammateTools,
        extra_mcp: Vec<mcp::McpServer>,
    ) -> Result<Arc<dyn Driver>, String>;

    /// One answer, with no tools and no conversation.
    async fn complete(&self, model_id: &str, system: &str, prompt: &str) -> Result<String, String>;

    /// The plan of the login a backend runs on, and its harness's models
    /// with their effort levels, read out of band, with no teammate's
    /// session and no model asked (`driver/acp/plan.rs`). Each is missing
    /// when the backend's is not one the desk reads, the login has no plan,
    /// or it could not be read.
    async fn read_login(&self, _backend_id: &str, _how: PlanRead) -> acp::plan::LoginReading {
        acp::plan::LoginReading::default()
    }

    /// Looks at a harness's agent out of band when it is due — a session
    /// opened and ended with no prompt — and keeps what it offers, its modes
    /// with its models and settings (`driver/acp/models.rs`). Whether what
    /// the desk offers for the agent changed.
    async fn look(&self, _backend_id: &str) -> bool {
        false
    }
}

/// How a login's plan is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanRead {
    /// Out of band, now: a CLI started for the question, or a request.
    Now,
    /// After a turn, only from what the harness has just written itself,
    /// which costs nothing (Codex's session logs).
    AfterTurn,
}

/// A voice front's reach into the room: see [`Room::front_reach`].
pub(crate) struct FrontReach {
    pub tools: TeammateTools,
    pub capability: CapabilityLease,
}

/// The agents this desk can really run: Hotline Agent on whatever keys the desk
/// holds at the moment it is asked, and any ACP harness the registry knows.
struct DeskAgents {
    keys: Arc<dyn ProviderKeys>,
    /// The data directory, which is where the ACP catalogue's cache lives.
    root: PathBuf,
    log: Log,
    mcp_vault: Option<Arc<Vault>>,
    acp_bounds: acp::Bounds,
}

#[async_trait]
impl Agents for DeskAgents {
    async fn read_login(&self, backend_id: &str, how: PlanRead) -> acp::plan::LoginReading {
        // A test's room never starts a real harness's CLI or reaches its
        // service; the readers are tested on their own.
        if cfg!(test) {
            return acp::plan::LoginReading::default();
        }
        match how {
            PlanRead::Now => acp::plan::read(&self.root, backend_id).await,
            PlanRead::AfterTurn => acp::plan::LoginReading {
                plan: acp::plan::read_after_turn(&self.root, backend_id).await,
                catalog: None,
            },
        }
    }

    async fn look(&self, backend_id: &str) -> bool {
        // A test's room never starts a real harness; the look is tested on
        // its own.
        if cfg!(test) {
            return false;
        }
        acp::models::look_if_due(&self.root, backend_id).await
    }

    fn agent(
        &self,
        persona: &Persona,
        preamble: String,
        standing: String,
        said: Vec<Said>,
        tools: TeammateTools,
        extra_mcp: Vec<mcp::McpServer>,
    ) -> Result<Arc<dyn Driver>, String> {
        let mut grant = mcp::grant(
            &mcp::servers(&room::settings(&self.log)),
            &persona.mcp_policy,
        );
        // The computer has its own grant. Space gateways have already
        // passed the teammate's MCP policy before the session starts.
        grant.attach(extra_mcp);
        let capability = tools.capability();
        if persona.backend_id == HOTLINE_BACKEND_ID {
            let driver = InProcess::new(
                self.keys.clone(),
                preamble,
                said,
                crate::paths::tool_output_dir(&self.root, &persona.id),
                tools,
            )
            .with_mcp(grant.servers, grant.missing)
            .with_rounds(crate::driver::rig::rounds::Log::new(
                crate::paths::rounds_log(&self.root),
                persona.id.clone(),
            ));
            let driver = match &self.mcp_vault {
                Some(vault) => driver.with_mcp_vault(vault.clone()),
                None => driver,
            };
            let driver = match capability {
                Some(capability) => driver.with_capability(capability),
                None => driver,
            };
            return Ok(Arc::new(driver));
        }
        // The registry answers whether this machine can start that harness at
        // all, and says what is missing when it cannot.
        acp::registry::launch(&self.root, &persona.backend_id)?;
        let driver = ChildAgent::new(
            self.root.clone(),
            persona.backend_id.clone(),
            preamble,
            tools,
        )
        .with_standing(standing)
        .with_history(said)
        .with_mcp(grant.servers, grant.missing)
        .with_bounds(self.acp_bounds);
        let driver = match &self.mcp_vault {
            Some(vault) => driver.with_mcp_vault(vault.clone()),
            None => driver,
        };
        let driver = match capability {
            Some(capability) => driver.with_capability(capability),
            None => driver,
        };
        Ok(Arc::new(driver))
    }

    async fn complete(&self, model_id: &str, system: &str, prompt: &str) -> Result<String, String> {
        // On the account the id names, like a turn: a teammate's note is
        // written on its own account and never on another's.
        let (keys, model_id) = account_keys(&*self.keys, model_id)?;
        rig::complete(
            &keys,
            &model_id,
            system,
            prompt,
            self.keys
                .model_metadata()
                .get(&model_id)
                .and_then(|model| model.output_limit),
        )
        .await
    }
}

/// A session that is not running.
///
/// A fresh session and a room with nothing to report need this exact shape,
/// and a capability accidentally reading `true` in one of the two would light
/// up UI for something no agent ever claimed.
pub fn idle_info(persona_id: &str) -> SessionInfo {
    SessionInfo {
        persona_id: persona_id.to_string(),
        state: SessionState::Idle,
        backend_id: None,
        session_id: None,
        agent_name: None,
        agent_version: None,
        context_restored: false,
        restore_note: None,
        models: Vec::new(),
        current_model_id: None,
        model_label: None,
        modes: Vec::new(),
        current_mode_id: None,
        mode_label: None,
        configs: Vec::new(),
        slash_commands: Vec::new(),
        capabilities: SessionCapabilities {
            active_input: false,
            load_session: false,
            resume: false,
            fork: false,
            mcp_http: false,
            image: false,
            additional_directories: false,
        },
        error: None,
        awaiting_subagents: false,
        quiet_inbox: false,
        processes: Vec::new(),
        plan_usage: None,
        browser: None,
        agent_switch: None,
    }
}

/// One teammate's live conversation.
struct Session {
    persona_id: String,
    /// Whether this session was started with the teammate's computer
    /// attached. A session started while the image was still downloading, or
    /// after the computer failed, runs without it.
    computer: bool,
    /// What this session's agent holds the teammate's computer under.
    holder: crate::computer::gate::Holder,
    /// The generation every driver and tool handle for this session shares.
    capability: CapabilityLease,
    /// Which agent is answering, because a checkpoint is kept per backend and
    /// the tape's chapter markers name the one that wrote them.
    backend_id: String,
    driver: Arc<dyn Driver>,
    info: Mutex<SessionInfo>,
    /// Queued lines and the claim on the active driver share one lock.
    turns: Mutex<Turns>,
    /// An MCP sign-in completed while this session ran, and it is rebuilt to
    /// connect with it once its turn is over.
    rebuild_for_sign_in: std::sync::atomic::AtomicBool,
    /// Set while a turn runs on after this session's chapter moved on: the
    /// chapter's swap is owed once the turn is over, and what the session it
    /// brings up is to hear waits here (`session/prompt.rs`). Lines held here
    /// when the session is then revoked go with it unanswered, as its queue does.
    next_chapter: Mutex<Option<NextChapter>>,
    /// The person's Stop or Interrupt of the turn in flight, which decides
    /// what becomes of a colleague's question it was answering.
    cut: Mutex<Option<exchanges::Cut>>,
    /// Whether the turn that ended last may be followed by one quiet wake
    /// for the inbox items the teammate set aside (`session/inbox/pick_up.rs`).
    pick_up: Mutex<inbox::PickUp>,
    input_ready: Notify,
    /// The message the next user line answers.
    pending_reply: Mutex<Option<Mark<String>>>,
    /// What the teammate's other threads posted to the chat since its last
    /// line ([`Room::post`]). A live session's context was read from the tape
    /// when it started, so these ride on its next line; a session that starts
    /// later reads them from the tape.
    pending_posts: Mutex<Vec<String>>,
    /// The person's name as this session's agent was last told it: by its
    /// preamble, then by the one line after each change.
    told_name: Mutex<Option<String>>,
    /// The user lines the driver has taken and not yet shown it read.
    ///
    /// A line is `sent` when it is written and `read` once the agent has
    /// produced anything with it in context — a thought, a tool call, a
    /// word. Taking the wire is not enough: a prompt the model errored on
    /// before it read it is the one case a read tick would lie about.
    unread: Mutex<Vec<String>>,
    voice_origin: Mutex<Option<crate::voice::Origin>>,
    /// On a turn said on a live call, its latest reply (event id and whole
    /// text), said on the call once the turn ends or waits on its helpers:
    /// the front already acknowledged the request, so what the turn says on
    /// its way is not said again ([`Room::say_live_reply`]).
    live_reply: Mutex<Option<(String, String)>>,
    dispatched_deliveries: Mutex<std::collections::HashSet<String>>,
    /// The turn's latest reply, which goes to the phone when the turn ends:
    /// a chatty turn is one notification, not one per bubble.
    glance: Mutex<Option<Glance>>,
    /// The agent's own id for this conversation, waiting for the turn that
    /// makes it worth remembering.
    ///
    /// Some agents issue an id at `session/new` and cannot reopen it until a
    /// prompt has committed, so the checkpoint is written when the first turn
    /// of a fresh session ends and not before. A session that was itself
    /// restored from a checkpoint has nothing to write: the id is already on
    /// the record.
    pending_checkpoint: Mutex<Option<String>>,
    /// The thread index this session's agent was last told
    /// (`session/index.rs`). A new chapter is a new session, told it whole.
    indexed: index::Seen,
    /// The sites this session's agent was last told it holds the person's
    /// cookies for (`session/cookie_lends.rs`).
    told_cookies: Mutex<Option<Vec<String>>>,
}

/// Pacing keeps this ID on the first bubble, while narration needs the full reply.
struct Glance {
    event_id: String,
    text: String,
    /// Said before the turn last waited on its helpers, with nothing said
    /// since: a line that holds the person until the answer, not the answer.
    before_wait: bool,
}

/// Something a prompt wants stamped on the user line it is about to write,
/// and the moment the stamp stops being true.
///
/// The funnel is the only place a user event is made, so a prompt says what it
/// wants stamped by leaving one of these rather than by threading a parameter
/// through everything in between. See [`MARK_TTL_MS`] for the expiry.
struct Mark<T> {
    value: T,
    until: i64,
}

/// Leaves a mark for the next user line.
fn mark<T>(held: &Mutex<Option<Mark<T>>>, value: T) {
    *lock(held) = Some(Mark {
        value,
        until: now_ms() + MARK_TTL_MS,
    });
}

/// Takes the mark, if it is still the one its prompt meant.
fn take_fresh<T>(held: &Mutex<Option<Mark<T>>>, now: i64) -> Option<T> {
    lock(held)
        .take()
        .filter(|mark| now < mark.until)
        .map(|mark| mark.value)
}

/// One message on its way to a teammate: what the tape records, and what the
/// driver is handed, which are not always the same: the driver is told when
/// and from where it was said.
struct Sending {
    shown: String,
    wire: Wired,
    attachments: Option<Vec<Attachment>>,
    /// The inbox item the person's line follows up on, which its bubble
    /// quotes.
    about_item: Option<String>,
}

/// One line as a driver takes it: the words, and the files handed over with
/// them. The two travel together and are never merged here, because how an
/// attachment reaches an agent is the driver's answer and not the room's.
#[derive(Clone)]
struct Wired {
    text: String,
    attachments: Vec<Attachment>,
    /// Operator input can steer. Internal nudges and deliveries queue.
    steer: bool,
    /// The user event this line was written as, so the tape can be told when
    /// the agent has read it. A nudge is never written and has none.
    said: Option<String>,
    /// The thread this line came from, when it came from one: a direct call's
    /// turn is its call thread's. Read in place of the prefix of `said`.
    from: Option<DeliveryFrom>,
    /// The call this line was said on, when it was: a direct call's is also
    /// `from`, and a desk call, which is no thread, is only this.
    voice: Option<crate::voice::Origin>,
    /// Whether it was said by voice, which decides how the reply is told.
    spoken: bool,
    /// Work the agent took up by itself between turns. Nothing is said to
    /// the driver; the turn is these updates.
    unprompted: Option<Unprompted>,
    /// The person's Retry of the turn that failed on this line: the driver
    /// runs it again rather than taking a new line.
    retry: bool,
    /// The line only wakes the agent to hear the asides left for it, and is
    /// skipped at the door when a turn before it has heard them.
    wake: bool,
    /// The line is Hotline's word that work came back, or that something is
    /// waiting to be heard: a command that ended, a line that only wakes the
    /// teammate, a thread's post. Nobody waits on its reply, so the turn it
    /// begins hears what came back with the facts of the moment
    /// ([`returns`]) and may end with nothing said.
    back: bool,
    work_for: ownership::WorkFor,
    starter: returns::Starter<'static>,
    /// The turn this line begins is quiet: the inbox woke the main
    /// conversation, so nobody reads its words and only `post_to_chat`
    /// reaches the person ([`post`]).
    quiet: bool,
    /// The line offers again the items the teammate set aside, once its
    /// main conversation went idle ([`inbox::PickUp`]): the turn it begins
    /// is followed by no other such line, whatever it leaves open.
    pick_up: bool,
    /// The inbox items a pick-up's line offers, by id: what woke its turn.
    woke: Vec<String>,
    /// The colleague's question this line's turn answers.
    request: Option<turns::RequestLine>,
    /// The person's own typed line, and whether it is only emoji: the turn
    /// it begins, or joins, is told so in a line of Hotline's ([`marks`]).
    person: Option<marks::Person>,
}

/// The call a queued line came from, if it came from one: the thread it says
/// it came from, or, for the desk's own calls, which are no thread, the call
/// its producer named.
fn call_origin(wired: &Wired) -> Option<crate::voice::Origin> {
    wired
        .from
        .as_ref()
        .and_then(crate::voice::Origin::from_delivery)
        .or_else(|| wired.voice.clone())
}

impl Wired {
    fn words(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            attachments: Vec::new(),
            steer: false,
            said: None,
            from: None,
            voice: None,
            spoken: false,
            unprompted: None,
            retry: false,
            wake: false,
            back: false,
            work_for: ownership::WorkFor::Person,
            starter: returns::Starter::Person,
            quiet: false,
            pick_up: false,
            woke: Vec::new(),
            request: None,
            person: None,
        }
    }

    /// Hotline's word that work came back ([`Wired::back`]).
    fn back(text: impl Into<String>) -> Self {
        Self {
            back: true,
            starter: returns::Starter::Helpers,
            ..Self::words(text)
        }
    }

    fn unprompted(updates: mpsc::Receiver<Update>) -> Self {
        Self {
            unprompted: Some(Unprompted(Arc::new(Mutex::new(Some(updates))))),
            ..Self::words(String::new())
        }
    }
}

/// The updates of work the agent started itself, taken once by the turn that
/// runs it. Shared only so the line it rides on stays cloneable.
#[derive(Clone)]
struct Unprompted(Arc<Mutex<Option<mpsc::Receiver<Update>>>>);

/// Every session in the room, and the one place their words are written down.
pub struct Room {
    voice: Mutex<std::sync::Weak<crate::voice::Calls>>,
    /// The room itself, for work that outlives the call that began it.
    me: Mutex<Weak<Room>>,
    log: Log,
    spending: crate::spending::SpendLedger,
    #[cfg(test)]
    image_generators: Mutex<Option<crate::imagegen::ImageSet>>,
    /// Where a test holds an owed chapter swap after its look and before its
    /// swap: a permit on the first says it got there, one on the second lets it on.
    #[cfg(test)]
    owed_swap_hold: Mutex<Option<(Arc<tokio::sync::Semaphore>, Arc<tokio::sync::Semaphore>)>>,
    /// Where a test holds a `send` after its files are staged and before
    /// its items are delivered: a permit on the first says it got there,
    /// one on the second lets it on (`session/inbox.rs`).
    #[cfg(test)]
    pub(crate) staged_hold:
        Mutex<Option<(Arc<tokio::sync::Semaphore>, Arc<tokio::sync::Semaphore>)>>,
    /// Where a test points web search: mock servers on localhost.
    #[cfg(test)]
    web_search_endpoints: Mutex<Option<crate::websearch::Endpoints>>,
    /// Which web providers are resting and the answers lately given.
    web_search_state: Arc<crate::websearch::State>,
    /// Pictures `generate_image` posted lately, per teammate, by content and
    /// when: `send_file` of the same picture soon after is a repeat.
    drawn: Mutex<HashMap<String, Vec<files::Drawn>>>,
    /// Where each teammate's computer set-up, update and swap stand: one
    /// phase per teammate (see [`computer::ComputerPhase`]).
    space_controller: Mutex<std::sync::Weak<crate::remote::Remote>>,
    computer_links: ComputerLinks,
    keys: Arc<dyn ProviderKeys>,
    agents: Arc<dyn Agents>,
    /// The one writer of the search index. `None` when it could not be opened,
    /// which costs search and never a record.
    indexer: Mutex<Option<Indexer>>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    /// Authorities are retained across stop so an old lease can never become
    /// valid merely because a new session starts for the same teammate.
    capabilities: Mutex<HashMap<String, CapabilityEpoch>>,
    /// Serializes candidate publication with invalidation.
    lifecycle: Mutex<()>,
    /// One writer at a time to `pending.json`, which is read, added to and
    /// renamed over.
    pending_file: Mutex<()>,
    /// What a teammate with no session in `sessions` is doing, where that is
    /// more than resting: a start under way (`Starting`), or one that ended
    /// stopped, with the reason if it failed. The one answer both [`Room::info`]
    /// and the pushed `info_changes` give for an absent session. Written only
    /// under `lifecycle`, and read with `sessions` held, so a session joining
    /// (which removes the record) is never seen half done.
    resting: Mutex<HashMap<String, SessionInfo>>,
    /// One start at a time, per teammate.
    ///
    /// The wire, a schedule firing and the chapter gate all bring a teammate
    /// up by the same motion, and that motion is long enough — a directory, a
    /// child process, a handshake — that two callers are routinely inside it
    /// at once. Two of them spawn two agents and open two chapter markers on
    /// one tape, and only the session inserted second is the one anything can
    /// stop afterwards. The gate is per teammate because a teammate is what is
    /// being started; two teammates starting together is not a race.
    starts: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Teammates a reattach is bringing back up, until that start settles.
    /// A start that a later policy change revokes leaves its mark, so the
    /// reattach that change queues starts the teammate again instead of
    /// finding nothing running and leaving it stopped; the person's stop
    /// takes the mark away (`session/start.rs`).
    restarts_owed: Mutex<HashSet<String>>,
    /// Each teammate's move to another agent on its way, or the last one
    /// that did not land (`session/switch.rs`), and the tokens that tell a
    /// later switch from an earlier one. The running desk's alone.
    agent_switches: Mutex<HashMap<String, switch::Switch>>,
    switch_tokens: std::sync::atomic::AtomicU64,
    info_changes: broadcast::Sender<SessionInfo>,
    /// Teammates whose picture is being drawn right now. Not session state:
    /// a picture is drawn whether or not a session is running, and nothing
    /// about it survives a restart, so it lives here and not in the room.
    drawing: Mutex<HashSet<String>>,
    /// The turns in flight that `post_to_chat` may post from, by thread, and
    /// whether each has (`session/post.rs`).
    posting: Mutex<HashMap<ThreadId, post::Posting>>,
    call_closings: Mutex<HashMap<String, calls::CallClosing>>,
    /// The job threads the room holds: each job's queue, and its agent while
    /// it has one (`session/job_thread.rs`). Made at a job's first firing and
    /// dropped when it ends.
    job_threads: Mutex<HashMap<String, Arc<job_thread::LiveJob>>>,
    /// Subagents running now, by teammate, for the roster row. Like a
    /// drawing, nothing about a run survives a restart.
    subagents: Mutex<HashMap<String, Vec<runner::Listed>>>,
    deltas: broadcast::Sender<StreamDelta>,
    /// Wakes the scheduler when a job is written, so a create does not wait
    /// for the nearest existing nextAt.
    schedule_changed: Arc<Notify>,
    /// Serializes schedule folds with tombstones and replacement events. A
    /// fire never holds this across its session start or prompt: it takes the
    /// lock only when it is ready to re-fold and append the next durable word.
    schedule_mutations: Mutex<()>,
    /// The teammates a reviewed move names, whose own work waits until it
    /// starts (`schedule::MoveHold`).
    move_hold: Mutex<Option<schedule::MoveHold>>,
    /// The collaboration grants, and the cards waiting to give one.
    peers: peers::Peers,
    /// The side threads that are live: second conversations with a teammate.
    sides: sides::Sides,
    voice_questions: Mutex<HashMap<String, asking::Question>>,
    /// Held while a card that delivers is read and settled, so two answers,
    /// or an answer and the expiry sweep, cannot both deliver.
    answering_later: Mutex<()>,
    /// The live half of this desk's links: open channels, the calls waiting
    /// for them, and linked desks' teammates (ADR 0003).
    links: Arc<crate::linked::Links>,
    /// Serializes each durable exchange queue and its pair-wide brake.
    exchange_lock: Mutex<()>,
    /// Held while asides are heard, so two turns of one teammate starting
    /// together never both take the same one; and while an inbound source's
    /// hour is counted and one more aside kept, or a wake counted on its
    /// brake (`session/inbound.rs`).
    asides_lock: Mutex<()>,
    /// Held while an inbox item is read and written again, so two changes
    /// to one item never lose each other (`session/inbox.rs`).
    inbox_lock: Mutex<()>,
    /// The held inbox items a task waits on the person's card for. The
    /// start's recovery waits on each held item it finds, and a second wait
    /// on one would find the first card up and drop the item.
    held_awaited: Mutex<std::collections::HashSet<String>>,
    /// Held while a linked desk's item is checked at the door and kept, so
    /// the same item delivered twice at once is kept once and a desk's caps
    /// are counted against what is kept (`inbox/across.rs`). Also taken by
    /// the person's switch for a desk and by the link's end, so an item
    /// checked at the door is settled before either; taken before every
    /// lock the `send` it runs takes, and the end's own:
    /// `linked_door -> inbox_lock`, `linked_door -> exchange_lock`, and
    /// `linked_door -> policy_updates` (the end forgets that desk's grants
    /// with the door held). Nothing takes the door under the policy lock.
    linked_door: TokioMutex<()>,
    /// Wakes the held items from linked desks that wait without a card,
    /// messages from their desk being off or its three cards up: the switch
    /// turned on, or one of them answered (`inbox/held.rs`).
    linked_wake: tokio::sync::Notify,
    /// The linked desks whose waiting items and owed receipts a task is
    /// sending now, each with whether it is to look again when it is done
    /// (`inbox/across.rs`). Held only to read and change the map.
    forwarding: Mutex<HashMap<String, bool>>,
    /// Held while a piece of a file fetched from a linked desk is checked
    /// against its item and written, and while what was fetched for an item
    /// is let go of, so a pause, an unlink or a close never leaves a piece
    /// written after it (`inbox/fetch.rs`). Taken last: `inbox_lock ->
    /// fetch_files`, and nothing is taken while it is held.
    fetch_files: Mutex<()>,
    /// Serializes reads and appends to a teammate's open-loop stream (`session/loops.rs`).
    loops_lock: Mutex<()>,
    /// The threads waiting out the inbox's gather delay, by teammate and
    /// thread, so items that land together wake a thread once. A DM gather
    /// holds the receiver's authority until it wakes, not across a Stop.
    inbox_gathers: Mutex<HashMap<String, Option<Arc<CapabilityLease>>>>,
    /// The quiet turns each teammate's main conversation began in the last
    /// hour, by teammate, for its hourly limit (`session/inbox/limit.rs`).
    quiet_turns: Mutex<HashMap<String, inbox::QuietTurns>>,
    /// One rewrite of a person's line in a main conversation at a time: its
    /// read receipt and the teammate's reaction each write the line again
    /// from its newest version, so neither drops the other's
    /// ([`Room::mark_read`], [`Room::react`]).
    person_lines: Mutex<()>,
    /// How long a test's pick-up waits in place of the gather delay, so a
    /// test can act inside the wait (`session/inbox/pick_up.rs`).
    #[cfg(test)]
    pick_up_delay: Mutex<Option<std::time::Duration>>,
    /// How many times a held item's task has asked for its card, so a test
    /// can tell waiting from polling (`session/inbox/held.rs`).
    #[cfg(test)]
    held_tries: std::sync::atomic::AtomicUsize,
    /// Whether the inbox's start has run (`session/inbox/clock.rs`): what
    /// expired while the desk was closed, what was set aside offered once,
    /// and the clock started. Once per room.
    inbox_started: std::sync::atomic::AtomicBool,
    /// When the inbox's clock last looked, and since when it has looked
    /// without a gap: the desk started or woke then (`inbox/clock.rs`).
    inbox_looked: std::sync::atomic::AtomicI64,
    inbox_listening: std::sync::atomic::AtomicI64,
    exchange_workers: Mutex<std::collections::HashSet<String>>,
    exchange_leases: Mutex<HashMap<String, (CapabilityLease, CapabilityLease)>>,
    /// Requests being taken up on a task of their own, by id: each may wait
    /// on the person's first-contact card while its pair's others go on.
    exchange_admitting: Mutex<HashSet<String>>,
    /// Who is driving each teammate's computer: one thread at a time, whichever
    /// of the teammate's threads asked first (`computer/gate.rs`).
    computer_leases: Arc<crate::computer::gate::Leases>,
    /// The phones paired with this desk, told when a reply lands or a card
    /// needs the person.
    push: crate::push::Push,
    /// One container per teammate, tokens in process state.
    computers: Computer,
    /// Where each agent harness this desk runs stands on updates.
    harness_updates: Arc<crate::driver::acp::updates::Updates>,
    /// Where the secrets a computer is granted are read from, on their way
    /// to it. A room without one — a test's — grants none.
    vault: Option<Arc<Vault>>,
    /// What each teammate's desk shell is handed of its grants, and the key
    /// proxy its confined commands use a protected key through.
    desk_shell: desk_shell::DeskShell,
    /// The passkey each teammate's computer is armed to make, by teammate:
    /// the name it will be stored under and the site, until the poll that
    /// finds it made, a cancel, or the computer's own ten minutes run out.
    passkey_armings: Mutex<HashMap<String, PasskeyArming>>,
    /// How far a test has moved the passkey armings' clock on.
    #[cfg(test)]
    passkey_clock_ahead: std::sync::atomic::AtomicI64,
    /// What handing a computer its secrets said, for a test to read.
    #[cfg(test)]
    pub(crate) secret_notices: Mutex<Vec<String>>,
    #[cfg(test)]
    pub(crate) cookie_candidates: Mutex<Vec<crate::computer::cookies::Candidate>>,
    #[cfg(test)]
    pub(crate) cookie_discovery_calls: Arc<std::sync::atomic::AtomicUsize>,
    /// The person's cookies shared with teammates: the sources switched
    /// off, and what the watch over the shares keeps in memory.
    cookie_lending: cookie_lends::Lending,
    secret_uses: Mutex<HashMap<String, Arc<TokioMutex<secret_uses::UseWatch>>>>,
    captures: Mutex<HashMap<String, Arc<tokio::sync::Mutex<capture::Capture>>>>,
    /// Serializes policy changes across sockets, including the interval from
    /// capability invalidation through the durable append and reattach.
    policy_updates: Arc<TokioMutex<()>>,
    /// A teammate's agent session ids to remember or forget, written in
    /// order, each under the policy lock ([`Room::checkpoint`]).
    checkpoints: tokio::sync::mpsc::UnboundedSender<CheckpointWrite>,
    /// How many times each teammate's checkpoint has been set by its
    /// chapters, a close's clear or a resume's pointing back, each under the
    /// policy lock. A "remember" queued before one of those is dropped
    /// ([`write_checkpoints`]): it is the closed chapter's session.
    checkpoint_epochs: Mutex<HashMap<String, u64>>,
    /// Work holds a read lease; an installer can pause an idle room atomically.
    activity: Arc<tokio::sync::RwLock<()>>,
    /// Set once the desk is stopping for a restart: new work is refused while
    /// the turns already running drain (see `stopping`).
    closing: std::sync::atomic::AtomicBool,
    /// How much of each harness login's plan is used, by backend id
    /// (`session/plan.rs`).
    plans: plan::Plans,
    /// The desktop app's web views, one per teammate without a computer,
    /// once the app installs them (`session/browser.rs`).
    browser: std::sync::RwLock<Option<Arc<dyn crate::browser::DeskBrowser>>>,
    /// Which local addresses each teammate's browser may load.
    browser_gate: Arc<crate::browser::Gate>,
    /// Guard cards waiting for the person, by request id.
    browser_waits: Mutex<HashMap<String, browser::BrowserWait>>,
    /// Each teammate's desk browser as the PIP shows it, and its snapshot.
    browser_views: Mutex<HashMap<String, browser::Viewed>>,
    /// Until when an ask-me key may fill on a site without asking again,
    /// by teammate, key and site.
    browser_key_allows: Mutex<HashMap<(String, String, String), i64>>,
    /// The teammates whose desk browser had a password or code typed and
    /// has not loaded another page since, with the address it was typed on:
    /// nothing of the page is read or pictured for them until it has.
    browser_withheld: Mutex<HashMap<String, String>>,
    /// A page's request to make a passkey in a teammate's desk browser,
    /// waiting for the person's answer on its card, by teammate
    /// (`session/browser_passkeys.rs`).
    browser_passkey_asks: Mutex<HashMap<String, tokio::sync::oneshot::Sender<bool>>>,
}

impl Room {
    /// The room on the agents this desk can really run, with no vault: what
    /// tests build. The desk itself builds its room with
    /// [`Room::new_with_mcp`].
    ///
    /// The constructors telescope rather than take an options struct because
    /// each one names the single seam its callers replace, and every one has
    /// callers; an options struct would lengthen each of them by the seams
    /// it leaves alone.
    pub fn new(log: Log, keys: Arc<dyn ProviderKeys>) -> Arc<Self> {
        let agents = Arc::new(DeskAgents {
            keys: keys.clone(),
            root: log.root().to_path_buf(),
            log: log.clone(),
            mcp_vault: None,
            acp_bounds: acp::Bounds::default(),
        });
        Self::with_agents(log, keys, agents)
    }

    /// [`Room::new`] with a vault of the test's own, for secrets a teammate
    /// uses without a computer: its desk browser.
    #[cfg(test)]
    pub(crate) fn new_with_vault(
        log: Log,
        keys: Arc<dyn ProviderKeys>,
        vault: Arc<Vault>,
    ) -> Arc<Self> {
        let agents = Arc::new(DeskAgents {
            keys: keys.clone(),
            root: log.root().to_path_buf(),
            log: log.clone(),
            mcp_vault: None,
            acp_bounds: acp::Bounds::default(),
        });
        let nowhere = log.root().join("no-runtime");
        Self::with_agents_computers_and_vault(
            log,
            keys,
            agents,
            Computer::with_path(nowhere.as_os_str()),
            Some(vault),
        )
    }

    /// The production room passes its protected vault to both drivers, and
    /// the store the desk was opened with to its computers, which keep each
    /// one's attest key there. Tests use new or with_agents and therefore
    /// keep their in-memory seams.
    pub(crate) fn new_with_mcp(
        log: Log,
        keys: Arc<dyn ProviderKeys>,
        vault: Arc<Vault>,
        store: Arc<dyn crate::credentials::SecretStore>,
        acp_bounds: acp::Bounds,
    ) -> Arc<Self> {
        let agents = Arc::new(DeskAgents {
            keys: keys.clone(),
            root: log.root().to_path_buf(),
            log: log.clone(),
            mcp_vault: Some(vault.clone()),
            acp_bounds,
        });
        Self::with_agents_computers_and_vault(
            log,
            keys,
            agents,
            Computer::new().with_store(store),
            Some(vault),
        )
    }

    /// The room, on an agent seam a test can script. [`Room::new`] is this on
    /// the agents this desk can really run.
    pub(crate) fn with_agents(
        log: Log,
        keys: Arc<dyn ProviderKeys>,
        agents: Arc<dyn Agents>,
    ) -> Arc<Self> {
        Self::with_agents_and_computers(log, keys, agents, Computer::new())
    }

    /// The room on a computer runtime a test can script as well.
    pub(crate) fn with_agents_and_computers(
        log: Log,
        keys: Arc<dyn ProviderKeys>,
        agents: Arc<dyn Agents>,
        computers: Computer,
    ) -> Arc<Self> {
        Self::with_agents_computers_and_vault(log, keys, agents, computers, None)
    }

    /// The room with a vault to read a computer's granted secrets from.
    pub(crate) fn with_agents_computers_and_vault(
        log: Log,
        keys: Arc<dyn ProviderKeys>,
        agents: Arc<dyn Agents>,
        computers: Computer,
        vault: Option<Arc<Vault>>,
    ) -> Arc<Self> {
        crate::remote::load_home_fence(&log);
        let push = crate::push::Push::new(log.root());
        let indexer = match Indexer::open(&log) {
            Ok(indexer) => Some(indexer),
            Err(error) => {
                eprintln!("the search index could not be opened: {error}");
                None
            }
        };
        let plans = plan::Plans::load(log.root());
        let (checkpoints, checkpoint_writes) = tokio::sync::mpsc::unbounded_channel();
        let room = Arc::new(Self {
            spending: crate::spending::SpendLedger::new(log.root().to_path_buf()),
            #[cfg(test)]
            image_generators: Mutex::new(None),
            #[cfg(test)]
            owed_swap_hold: Mutex::new(None),
            #[cfg(test)]
            staged_hold: Mutex::new(None),
            #[cfg(test)]
            web_search_endpoints: Mutex::new(None),
            web_search_state: Arc::default(),
            drawn: Mutex::default(),
            voice: Mutex::new(std::sync::Weak::new()),
            me: Mutex::new(Weak::new()),
            log,
            keys,
            agents,
            indexer: Mutex::new(indexer),
            sessions: Mutex::new(HashMap::new()),
            capabilities: Mutex::new(HashMap::new()),
            lifecycle: Mutex::new(()),
            pending_file: Mutex::new(()),
            resting: Mutex::new(HashMap::new()),
            starts: Mutex::new(HashMap::new()),
            restarts_owed: Mutex::new(HashSet::new()),
            agent_switches: Mutex::new(HashMap::new()),
            switch_tokens: std::sync::atomic::AtomicU64::new(0),
            space_controller: Mutex::default(),
            computer_links: ComputerLinks::default(),
            info_changes: broadcast::channel(BROADCAST_DEPTH).0,
            drawing: Mutex::new(HashSet::new()),
            posting: Mutex::new(HashMap::new()),
            call_closings: Mutex::new(HashMap::new()),
            job_threads: Mutex::new(HashMap::new()),
            subagents: Mutex::new(HashMap::new()),
            deltas: broadcast::channel(BROADCAST_DEPTH).0,
            schedule_changed: Arc::new(Notify::new()),
            schedule_mutations: Mutex::new(()),
            move_hold: Mutex::new(None),
            peers: peers::Peers::default(),
            sides: sides::Sides::default(),
            voice_questions: Mutex::new(HashMap::new()),
            answering_later: Mutex::new(()),
            links: Arc::default(),
            exchange_lock: Mutex::new(()),
            asides_lock: Mutex::new(()),
            inbox_lock: Mutex::new(()),
            held_awaited: Mutex::default(),
            linked_door: TokioMutex::new(()),
            linked_wake: tokio::sync::Notify::new(),
            forwarding: Mutex::default(),
            fetch_files: Mutex::new(()),
            loops_lock: Mutex::new(()),
            inbox_gathers: Mutex::default(),
            quiet_turns: Mutex::default(),
            person_lines: Mutex::default(),
            #[cfg(test)]
            pick_up_delay: Mutex::new(None),
            #[cfg(test)]
            held_tries: std::sync::atomic::AtomicUsize::new(0),
            inbox_started: std::sync::atomic::AtomicBool::new(false),
            inbox_looked: std::sync::atomic::AtomicI64::new(0),
            inbox_listening: std::sync::atomic::AtomicI64::new(0),
            exchange_workers: Mutex::new(HashSet::default()),
            exchange_leases: Mutex::new(HashMap::default()),
            exchange_admitting: Mutex::new(HashSet::default()),
            computer_leases: crate::computer::gate::Leases::new(),
            push,
            computers,
            harness_updates: Arc::default(),
            vault,
            desk_shell: desk_shell::DeskShell::default(),
            passkey_armings: Mutex::new(HashMap::new()),
            #[cfg(test)]
            passkey_clock_ahead: std::sync::atomic::AtomicI64::new(0),
            #[cfg(test)]
            secret_notices: Mutex::default(),
            secret_uses: Mutex::default(),
            #[cfg(test)]
            cookie_candidates: Mutex::default(),
            #[cfg(test)]
            cookie_discovery_calls: Arc::default(),
            cookie_lending: cookie_lends::Lending::default(),
            captures: Mutex::new(HashMap::new()),
            policy_updates: Arc::new(TokioMutex::new(())),
            checkpoints,
            checkpoint_epochs: Mutex::default(),
            activity: Arc::new(tokio::sync::RwLock::new(())),
            closing: std::sync::atomic::AtomicBool::new(false),
            plans,
            browser: std::sync::RwLock::new(None),
            browser_gate: Arc::default(),
            browser_waits: Mutex::default(),
            browser_views: Mutex::default(),
            browser_key_allows: Mutex::default(),
            browser_withheld: Mutex::default(),
            browser_passkey_asks: Mutex::default(),
        });
        *lock(&room.me) = Arc::downgrade(&room);
        write_checkpoints(Arc::downgrade(&room), checkpoint_writes);
        // A desk from before footings has its Always records settled before
        // anything reads them. Nothing else runs yet, so the lock is free.
        match room.policy_updates.try_lock() {
            Ok(_held) => {
                if let Err(error) = consent::upgrade(&room.log) {
                    eprintln!("The Always records were not settled: {error}");
                }
            }
            // Cannot happen while nothing else runs; if it ever does, the
            // old lists stay in the raw records and the next start settles
            // them, and meanwhile a record without footings is in force
            // nowhere, so each sender asks once.
            Err(_) => eprintln!(
                "The Always records were not settled at this start: the policy lock was held. The next start settles them."
            ),
        }
        room.settle_secret_grants();
        room.settle();
        secret_uses::watch(Arc::downgrade(&room));
        cookie_lends::start(&room);
        // What the person said that was still waiting when the last desk
        // stopped, and what came back to a job that had not heard it yet, is
        // handed on once, now that the room is up.
        let resuming = Arc::downgrade(&room);
        tokio::spawn(async move {
            if let Some(room) = resuming.upgrade() {
                room.resume_pending().await;
                room.resume_job_deliveries().await;
            }
        });
        follow_model_changes(Arc::downgrade(&room), room.log.subscribe(&StreamId::Room));
        sweep_idle_chapters(Arc::downgrade(&room));
        plan::watch(Arc::downgrade(&room));
        schedule::start(Arc::downgrade(&room), room.schedule_changed.clone());
        room
    }

    /// Import bypasses the ordinary tape writer. Catch the search cache
    /// up before the first connected window asks about a moved teammate.
    pub(crate) fn index_moved(&self, ids: &[String]) {
        if let Some(indexer) = lock(&self.indexer).as_mut() {
            for id in ids {
                if let Err(e) = indexer.reindex(id) {
                    eprintln!("The moved conversation still needs indexing: {e}");
                }
            }
        }
    }

    pub(crate) fn home_changed(&self) {
        self.schedule_changed.notify_one();
    }

    pub(crate) fn working(&self) -> Result<tokio::sync::OwnedRwLockReadGuard<()>, String> {
        if self.log.move_blocked() || crate::remote::home_pending(self.log.root()) {
            return Err("Teammates are moving. Finish the move in Settings → Devices.".into());
        }
        if self.closing() {
            return Err("Hotline is restarting. Try again in a moment.".to_string());
        }
        self.lease()
    }

    /// A work lease even while the room is closing: for work already admitted
    /// that hands a line on, never for anything new.
    fn lease(&self) -> Result<tokio::sync::OwnedRwLockReadGuard<()>, String> {
        self.activity.clone().try_read_owned().map_err(|_| {
            "Hotline is preparing to restart for an update. Try again when it finishes.".to_string()
        })
    }

    /// Refuses while any turn, queued work, session start, peer request or
    /// chapter handoff is running. Dropping the lease resumes the room after
    /// a failed installation; scheduled jobs remain on disk throughout.
    pub fn prepare_restart(&self) -> Result<tokio::sync::OwnedRwLockWriteGuard<()>, String> {
        let held = self
            .activity
            .clone()
            .try_write_owned()
            .map_err(|_| crate::desk::TEAMMATES_WORKING.to_string())?;
        self.log
            .sync(&StreamId::Room)
            .map_err(|error| error.to_string())?;
        for persona in room::roster(&self.log) {
            self.log
                .sync(&StreamId::Tape(persona.id))
                .map_err(|error| error.to_string())?;
        }
        for key in thread::list_all_keys(self.log.root()) {
            self.log
                .sync(&StreamId::Pair(key))
                .map_err(|error| error.to_string())?;
        }
        Ok(held)
    }

    /// The room-wide gate used by the wire around policy updates. A caller
    /// holds it across the invalidate and the durable log append, so another
    /// socket cannot reactivate a generation between those steps, then lets it
    /// go before the reattach or rebuild that starts the new generation: those
    /// take each teammate's start gate, and the one lock order is
    /// `start_gate -> policy_update_lock` (see [`Room::in_this_chapter`], whose
    /// chapter close takes the policy lock while holding the start gate).
    /// [`Room::reattach_held`] runs under the start gate and takes this lock
    /// for its own invalidate and epoch activation, so a reattach cannot start
    /// a change another update is still half-writing.
    pub(crate) fn policy_update_lock(&self) -> Arc<TokioMutex<()>> {
        self.policy_updates.clone()
    }

    pub async fn agent_auth_start(
        &self,
        persona_id: &str,
        method_id: &str,
        owner: tokio_util::sync::CancellationToken,
    ) -> Result<String, String> {
        let _working = self.working()?;
        let session = self.session(persona_id)?;
        if lock(&session.info).state == SessionState::Thinking {
            return Err("Stop this teammate's turn before signing in.".into());
        }
        session.driver.clone().auth_start(method_id, owner).await
    }
    pub fn agent_auth_poll(
        &self,
        persona_id: &str,
        id: &str,
    ) -> Result<crate::wire::AuthStatus, String> {
        self.session(persona_id)?.driver.auth_poll(id)
    }

    pub fn agent_auth_input(&self, persona_id: &str, id: &str, input: &str) -> Result<(), String> {
        self.session(persona_id)?.driver.auth_input(id, input)
    }
    pub fn agent_auth_cancel(&self, persona_id: &str, id: &str) -> Result<(), String> {
        self.session(persona_id)?.driver.auth_cancel(id)
    }

    /// The mode the teammate's running process was started in, when it was
    /// started in one ([`crate::driver::Driver::launched_mode`]).
    pub fn launched_mode(&self, persona_id: &str) -> Option<String> {
        let session = lock(&self.sessions).get(persona_id).cloned()?;
        session.driver.launched_mode()
    }

    /// What the teammate's session is doing. A teammate with no session is
    /// idle, which is a state and not an absence.
    pub fn info(&self, persona_id: &str) -> SessionInfo {
        let mut info = {
            let sessions = lock(&self.sessions);
            match sessions.get(persona_id) {
                Some(session) => lock(&session.info).clone(),
                None => lock(&self.resting)
                    .get(persona_id)
                    .cloned()
                    .unwrap_or_else(|| idle_info(persona_id)),
            }
        };
        for processes in self.sides.processes(persona_id) {
            info.processes.extend(processes.listed());
        }
        info.browser = self.browser_view(persona_id);
        info.agent_switch = self.agent_switch_view(persona_id);
        info
    }

    /// Records and pushes what an absent teammate is doing. The caller holds
    /// `lifecycle` and has seen no session for it in `sessions`.
    pub(super) fn rest_as(
        &self,
        persona_id: &str,
        state: SessionState,
        error: Option<String>,
        quiet_inbox: bool,
    ) {
        let mut info = idle_info(persona_id);
        info.state = state;
        info.error = error;
        info.quiet_inbox = quiet_inbox;
        let mut resting = lock(&self.resting);
        if resting.get(persona_id) == Some(&info) {
            return;
        }
        resting.insert(persona_id.to_string(), info.clone());
        let _ = self.info_changes.send(info);
    }

    /// What a teammate with no session is doing, as the roster is told.
    pub(super) fn absent_info(&self, persona_id: &str) -> SessionInfo {
        lock(&self.resting)
            .get(persona_id)
            .cloned()
            .unwrap_or_else(|| idle_info(persona_id))
    }

    /// Whether a main session exists for this teammate, whatever it is doing.
    pub fn has_session(&self, persona_id: &str) -> bool {
        lock(&self.sessions).contains_key(persona_id)
    }

    /// Whether this teammate's picture is being drawn.
    pub fn drawing(&self, persona_id: &str) -> bool {
        lock(&self.drawing).contains(persona_id)
    }

    /// Marks a picture as being drawn until the guard drops, telling the
    /// roster both times. The roster rebuilds a row on any info change, so
    /// the teammate's own info is the nudge.
    pub(crate) fn start_drawing(&self, persona_id: &str) -> Drawing<'_> {
        lock(&self.drawing).insert(persona_id.to_string());
        let _ = self.info_changes.send(self.info(persona_id));
        Drawing {
            room: self,
            persona_id: persona_id.to_string(),
        }
    }

    /// Every session state change from here on, for the roster view.
    pub fn subscribe_info(&self) -> broadcast::Receiver<SessionInfo> {
        self.info_changes.subscribe()
    }

    /// Text as the agents write it. Never written down; the durable line is
    /// the tape event that lands when the message is whole.
    pub fn subscribe_deltas(&self) -> broadcast::Receiver<StreamDelta> {
        self.deltas.subscribe()
    }

    /// The models this desk's keys unlock, as the picker lists them.
    pub fn models_for_desk(&self) -> Vec<ConfigChoice> {
        self.keys.model_choices().unwrap_or_else(|| {
            crate::models::choices(
                &self.keys.provider_auth(),
                &self.keys.enabled_models(),
                &self.keys.account_models(),
                &self.keys.model_metadata(),
            )
        })
    }

    /// What tools this teammate was given the last time it started, less
    /// the missing rows of any server that no longer exists. `None` when it
    /// has never started under a Hotline that keeps a ledger. Deleting a
    /// server settles it: there is nothing to pick or fix, so nothing is owed
    /// an error, even when an older policy still names its id. A server that
    /// exists and failed stays missing out loud, and so does the teammate's
    /// computer, which settings never list.
    pub fn teammate_tools(&self, persona_id: &str) -> Option<TeammateToolLedger> {
        let mut ledger = ledger::teammate_tools(persona_id)?;
        let servers = mcp::servers(&room::settings(&self.log));
        ledger.rows.retain(|row| {
            row.source != ToolSourceKind::Mcp
                || row.state != ToolState::Absent
                || row.origin == crate::computer::SERVER_ID
                || servers.iter().any(|server| server.id == row.origin)
        });
        Some(ledger)
    }

    /// The room's streams, for the teammate tools that read a tape.
    pub(crate) fn log(&self) -> &Log {
        &self.log
    }

    fn mid_turn(&self, persona_id: &str) -> bool {
        matches!(
            self.info(persona_id).state,
            SessionState::Thinking | SessionState::Starting
        )
    }

    /// The desk window has the person, or has lost them; the phone is quiet
    /// while it has them.
    pub fn desk_looking(&self, looking: bool) {
        self.push.looking(looking);
    }

    pub(crate) fn work_notice(&self, tokens: Vec<String>) {
        self.push.work_notice(tokens);
    }

    /// A notification about the desk itself, from no teammate: sent under
    /// the same rule as any other, so not while the person is at the desk.
    pub fn desk_notice(&self, title: &str, body: &str) {
        self.push.notify(title, body, "", None);
    }

    /// The turn's reply to the phone, one notification however many bubbles
    /// it took, once the turn is over: the report when the agent worked, the
    /// answer that needed no tool, or for a turn that waited on its helpers
    /// and said nothing after, what it said before the wait. A turn that
    /// was cancelled or failed while it waited sends that line nowhere: it
    /// told the person to wait for something that is not coming, and the
    /// conversation already says how the turn ended.
    fn send_glance(&self, session: &Session, from_voice: bool, finished: bool) {
        let Some(Glance {
            event_id,
            text,
            before_wait,
        }) = lock(&session.glance).take()
        else {
            return;
        };
        if before_wait && !finished {
            return;
        }
        let name = self
            .persona(&session.persona_id)
            .map_or_else(|_| "Hotline".to_string(), |persona| persona.name);
        if let Some(voice) = self.calls()
            && voice.delivery(
                &session.persona_id,
                &event_id,
                &name,
                &text,
                from_voice,
                lock(&session.voice_origin).as_ref(),
            )
        {
            return;
        }
        self.push.notify(&name, &text, &session.persona_id, None);
    }

    /// What the teammate said as its turn starts to wait on its helpers: a
    /// call says it now, as it would any reply, but the phone hears a turn
    /// once, when it is over ([`Self::send_glance`]). So the line is offered
    /// to a call alone (`from_voice` false is the one way `delivery` never
    /// turns into a push), and one no call took is kept for the turn's end,
    /// marked as said before the wait, until the teammate says something
    /// newer.
    fn hold_glance(&self, session: &Session) {
        let Some((event_id, text)) = lock(&session.glance)
            .as_ref()
            .map(|glance| (glance.event_id.clone(), glance.text.clone()))
        else {
            return;
        };
        let name = self
            .persona(&session.persona_id)
            .map_or_else(|_| "Hotline".to_string(), |persona| persona.name);
        let origin = lock(&session.voice_origin).clone();
        let said_on_a_call = self.calls().is_some_and(|voice| {
            voice.delivery(
                &session.persona_id,
                &event_id,
                &name,
                &text,
                false,
                origin.as_ref(),
            )
        });
        // The turn's witness is the one writer of the glance, and it is the
        // caller, so the line is still the one just offered.
        let mut glance = lock(&session.glance);
        if said_on_a_call {
            *glance = None;
        } else if let Some(held) = glance.as_mut() {
            held.before_wait = true;
        }
    }

    pub(crate) fn set_voice(&self, voice: &Arc<crate::voice::Calls>) {
        *lock(&self.voice) = Arc::downgrade(voice);
        self.push.set_voice(voice);
    }

    /// The desk's calls, while it has them: the one way the room reads its
    /// `voice` slot. The slot's lock is let go as this returns, before
    /// anything is asked of the calls. The calls write to the room with
    /// their call list held (a line said on a call is kept as it is said),
    /// and any write to the room may read this slot; a caller that held the
    /// slot while asking the calls could leave the two waiting on each other
    /// for good.
    pub(crate) fn calls(&self) -> Option<Arc<crate::voice::Calls>> {
        lock(&self.voice).upgrade()
    }

    /// Keeps `spoken` as what a call to the teammate said for its reply
    /// `event_id`, on the reply's first bubble: the call assistant's rewrite
    /// of a reply that wrote no spoken version ([`crate::voice::spoken`]).
    /// False while the reply is not yet on the tape.
    pub(crate) fn voice_spoken(&self, persona_id: &str, event_id: &str, spoken: &str) -> bool {
        let tape = self.tape(persona_id);
        let Some(reply) = tape
            .iter()
            .rev()
            .find(|event| event["id"] == event_id && event["kind"] == "agent")
        else {
            return false;
        };
        let mut reply = reply.clone();
        reply["spoken"] = Value::from(spoken);
        self.write_value(persona_id, &reply);
        true
    }

    /// A result posted quiet as `event_id` to be said on a live call that
    /// was not said there: the post is made loud and pushed, as one posted
    /// with no call is ([`Room::post`]). Once: a post already loud is left as
    /// it is, so the call dropping it and the post finding the call gone do
    /// not push it twice. Says whether the post was found.
    pub(crate) fn posted_unsaid(&self, persona_id: &str, event_id: &str) -> bool {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _one = lock(&ONE_AT_A_TIME);
        let tape = self.tape(persona_id);
        let Some(post) = tape
            .iter()
            .rev()
            .find(|event| event["id"] == event_id && event["kind"] == "agent")
        else {
            return false;
        };
        if post["silent"] != true {
            return true;
        }
        let mut post = post.clone();
        if let Some(fields) = post.as_object_mut() {
            fields.remove("silent");
        }
        self.write_value(persona_id, &post);
        let name = self
            .persona(persona_id)
            .map_or_else(|_| "Hotline".to_string(), |persona| persona.name);
        self.push
            .notify(&name, &crate::sent::message_text(&post), persona_id, None);
        true
    }

    pub(crate) fn voice_push(&self, persona_id: &str, name: &str, text: &str) {
        self.push.notify(name, text, persona_id, None);
    }

    #[cfg(test)]
    pub(crate) fn sent_voice_pushes(&self) -> Vec<Value> {
        lock(&self.push.sent).clone()
    }

    /// The title of a notification about a card: the teammate needs you.
    fn needs_you(&self, persona_id: &str) -> String {
        match self.persona(persona_id) {
            Ok(persona) => format!("{} needs you", persona.name),
            Err(_) => "Hotline needs you".to_string(),
        }
    }

    /// Remembers the agent's session id, now that a turn on it has completed.
    ///
    /// Written once per fresh session and only after a turn, because some
    /// agents issue an id they cannot reopen until a prompt has committed —
    /// and a checkpoint that fails to load is a teammate that starts cold
    /// believing it did not have to.
    ///
    /// The write is the teammate's whole record, so it is queued for the
    /// policy lock that every other write of it holds: a record read before
    /// a Revoke, a narrowing or a grant and appended after would put back
    /// what that change took away. The lifecycle lock is held here, which
    /// must never wait on the policy lock.
    fn checkpoint(&self, session: &Session) {
        let _lifecycle = lock(&self.lifecycle);
        if !session.capability.is_current() {
            return;
        }
        let Some(session_id) = lock(&session.pending_checkpoint).take() else {
            return;
        };
        self.write_checkpoint(self.checkpoint_write(
            &session.persona_id,
            &session.backend_id,
            Some(session_id.clone()),
        ));
        // The marker keeps the id, which is what makes reopening this
        // chapter possible later. The persona record is what the next
        // start will find; the marker is what a resume points that record
        // back at.
        self.stamp_chapter_session(&session.persona_id, &session_id);
    }

    /// A checkpoint write for the teammate's checkpoint as its chapters
    /// have set it now: a "remember" made here is dropped if a chapter
    /// sets it again before the write.
    pub(super) fn checkpoint_write(
        &self,
        persona_id: &str,
        backend_id: &str,
        remember: Option<String>,
    ) -> CheckpointWrite {
        CheckpointWrite {
            persona_id: persona_id.to_string(),
            backend_id: backend_id.to_string(),
            remember,
            epoch: self.checkpoint_epoch(persona_id),
        }
    }

    fn checkpoint_epoch(&self, persona_id: &str) -> u64 {
        lock(&self.checkpoint_epochs)
            .get(persona_id)
            .copied()
            .unwrap_or_default()
    }

    /// A chapter sets the teammate's checkpoint, by a close's clear or a
    /// resume's pointing back; the caller holds the policy lock and writes
    /// it next. Every "remember" queued before this is the session of the
    /// chapter that ended, and is dropped.
    pub(super) fn chapter_sets_checkpoint(&self, persona_id: &str) {
        let mut epochs = lock(&self.checkpoint_epochs);
        let epoch = epochs.entry(persona_id.to_string()).or_default();
        *epoch = epoch.wrapping_add(1);
    }

    /// Queues a checkpoint write for [`write_checkpoints`].
    pub(super) fn write_checkpoint(&self, write: CheckpointWrite) {
        if self.checkpoints.send(write).is_err() {
            eprintln!("a checkpoint was not written: the room is closing");
        }
    }

    /// Writes the agent's session id onto the open chapter marker, so a
    /// later resume can point the checkpoint back at this stretch.
    fn stamp_chapter_session(&self, persona_id: &str, session_id: &str) {
        let (open, _) = self
            .log
            .chapter_activity(&StreamId::Tape(persona_id.to_string()));
        let Some(open) = open else {
            return;
        };
        if open.get("sessionId").and_then(Value::as_str) == Some(session_id) {
            return;
        }
        let mut stamped = open;
        if let Some(object) = stamped.as_object_mut() {
            object.insert("sessionId".into(), Value::from(session_id));
            self.write_value(persona_id, &stamped);
        }
    }

    fn fail_in_flight(&self, session: &Session, in_flight: &mut HashMap<String, PendingTool>) {
        for (call_id, pending) in in_flight.drain() {
            self.append(session, pending.event(&call_id, ToolStatus::Failed, None));
        }
    }

    /// Writes one event to the teammate's tape and offers it to the index.
    ///
    /// Every line the room writes down passes here, which is what lets the
    /// stamps a prompt left be stated once for both kinds of agent.
    fn append(&self, session: &Session, event: TranscriptEvent) {
        self.write(&session.persona_id, &stamped(session, event, now_ms()));
    }

    /// One event onto the tape and into the index, with nothing stamped on it.
    ///
    /// A chapter marker and the notice that a note is missing come this way:
    /// they are the room writing in its own voice, not a teammate speaking,
    /// and there is no reply for them to be part of.
    /// Where an image pull shows: live progress for the computer's button,
    /// never a line on the tape. A download is the room's business, and the
    /// conversation carries on as if it were not happening.
    fn pull_reporter<'a>(
        &'a self,
        persona_id: &'a str,
    ) -> impl FnMut(crate::computer::PullReport) + 'a {
        use crate::computer::PullOutcome;
        use crate::contract::PullStatus;
        move |report| {
            let status = match report.outcome {
                PullOutcome::Pulling => PullStatus::Pulling,
                PullOutcome::Done { .. } => PullStatus::Done,
                PullOutcome::Failed => PullStatus::Failed,
            };
            let _ = self.deltas.send(StreamDelta::ComputerPull {
                persona_id: persona_id.to_string(),
                layers_done: report.layers_done,
                layers_total: report.layers_total,
                status,
            });
        }
    }

    fn write(&self, persona_id: &str, event: &TranscriptEvent) {
        match serde_json::to_value(event) {
            Ok(event) => self.write_value(persona_id, &event),
            Err(error) => {
                eprintln!("a transcript event for {persona_id} could not be written: {error}");
            }
        }
    }

    /// One line onto the tape and into the index. Everything the room writes
    /// down ends here; the only callers that spell an event as JSON rather
    /// than as a [`TranscriptEvent`] are the ones superseding a line they read
    /// off the tape, which is already JSON.
    fn write_value(&self, persona_id: &str, event: &Value) {
        if let Err(error) = self.try_write_value(persona_id, event) {
            eprintln!("the tape for {persona_id} could not be appended to: {error}");
        }
    }

    /// The same, saying whether the line landed, for a caller about to tell
    /// someone it did.
    fn try_write_value(&self, persona_id: &str, event: &Value) -> std::io::Result<()> {
        // A teammate on a linked desk has no tape here: what it says and is
        // told is on its own desk. A marker meant for its side has nowhere to
        // land, and that is not a failure.
        if crate::linked::is_linked(persona_id) {
            return Ok(());
        }
        let stamped = self.card_with_origin(persona_id, event);
        let event = stamped.as_ref();
        self.log
            .append(&StreamId::Tape(persona_id.to_string()), event)?;
        if call_cards::is_card(event)
            && event["from"]["kind"] == "call"
            && let Some(key) = event["from"]["thread"].as_str()
        {
            let thread = ThreadId::new(crate::contract::ThreadKind::Call, key.to_string());
            let stream = StreamId::of_thread(&thread).expect("a call has a stream");
            self.log.append(&stream, event)?;
        }
        self.index(persona_id, event);
        if persona_id != "voice-dispatcher"
            && let Some(voice) = self.calls()
        {
            voice.card(persona_id, event);
        }
        Ok(())
    }

    /// The index is an index: it is rebuilt from the tape whenever the two
    /// disagree, so a failure here costs a search and never a record.
    fn index(&self, persona_id: &str, event: &Value) {
        let mut indexer = lock(&self.indexer);
        let Some(indexer) = indexer.as_mut() else {
            return;
        };
        if let Err(error) = indexer.index_event(persona_id, event) {
            eprintln!("the search index rejected an event for {persona_id}: {error}");
        }
    }

    fn set_state(&self, session: &Arc<Session>, state: SessionState, quiet_inbox: bool) {
        let _lifecycle = lock(&self.lifecycle);
        if !session.capability.is_current()
            || !lock(&self.sessions)
                .get(&session.persona_id)
                .is_some_and(|current| Arc::ptr_eq(current, session))
            || (state == SessionState::Ready && lock(&session.turns).running)
        {
            return;
        }
        let quiet_inbox = quiet_inbox
            && !lock(&session.turns)
                .waiting
                .iter()
                .any(|line| line.person.is_some());
        let info = {
            let mut info = lock(&session.info);
            info.state = state;
            info.quiet_inbox = quiet_inbox;
            // A turn beginning or ending is the end of any wait on subagents.
            info.awaiting_subagents = false;
            info.clone()
        };
        let _ = self.info_changes.send(info);
    }

    /// Says whether the turn in flight reads as done: the agent has said its
    /// reply and the turn is open only for subagents it started. A display
    /// fact, told to the roster when it changes; the turn is still running,
    /// so `state` stays `thinking` and nothing that waits on a turn's end
    /// (a chapter's close, a computer's swap) stops waiting.
    fn await_subagents(&self, session: &Arc<Session>, awaiting: bool) {
        let _lifecycle = lock(&self.lifecycle);
        if !session.capability.is_current() || !self.current_session(session) {
            return;
        }
        let info = {
            let mut info = lock(&session.info);
            if info.awaiting_subagents == awaiting
                || (awaiting && info.state != SessionState::Thinking)
            {
                return;
            }
            info.awaiting_subagents = awaiting;
            info.clone()
        };
        let _ = self.info_changes.send(info);
    }

    /// Tells the roster which commands the session holds running whenever
    /// that changes. A display fact like `awaiting_subagents`: a process
    /// never makes the session read as working.
    fn watch_processes(self: &Arc<Self>, session: &Arc<Session>, processes: &Arc<Processes>) {
        let room = Arc::downgrade(self);
        let weak_session = Arc::downgrade(session);
        let weak_processes = Arc::downgrade(processes);
        let mut changes = processes.changes();
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                let (Some(room), Some(session), Some(processes)) = (
                    room.upgrade(),
                    weak_session.upgrade(),
                    weak_processes.upgrade(),
                ) else {
                    break;
                };
                let listed = processes.listed();
                let _lifecycle = lock(&room.lifecycle);
                if !session.capability.is_current() || !room.current_session(&session) {
                    break;
                }
                let info = {
                    let mut info = lock(&session.info);
                    if info.processes == listed {
                        continue;
                    }
                    info.processes = listed;
                    info.clone()
                };
                let _ = room.info_changes.send(info);
            }
        });
    }

    /// Find a command only among this teammate's home and work threads.
    fn processes_of(&self, persona_id: &str, id: &str) -> Result<Arc<Processes>, String> {
        let home = lock(&self.sessions)
            .get(persona_id)
            .and_then(|session| session.driver.processes());
        home.into_iter()
            .chain(self.sides.processes(persona_id))
            .find(|processes| processes.output(id).is_some())
            .ok_or_else(|| "That process is not running.".to_string())
    }

    /// Stops one command the teammate left running. It does not wake the
    /// teammate: the person stopped it, and the chip going says so.
    pub fn process_stop(&self, persona_id: &str, id: &str) -> Result<(), String> {
        self.processes_of(persona_id, id)?
            .cancel(jobs::JobArgs {
                job_id: id.to_string(),
                reason: Some("stopped by the person".to_string()),
            })
            .map(|_| ())
            .map_err(|_| "That process is not running.".to_string())
    }

    /// One running command in full, and the latest of its output: one
    /// Hotline Agent left running, by its job id, or one a harness sent to
    /// the background, by its run's id.
    pub fn process_output(
        &self,
        persona_id: &str,
        id: &str,
    ) -> Result<crate::contract::ProcessOutput, String> {
        if let Some(output) = self.shell_output(persona_id, id) {
            return Ok(output);
        }
        let (command, tail) = self
            .processes_of(persona_id, id)?
            .output(id)
            .ok_or_else(|| "That process is not running.".to_string())?;
        Ok(crate::contract::ProcessOutput { command, tail })
    }

    /// A teammate on the team. An archived one is not, and the error says
    /// so by name, since the person can restore it.
    fn persona(&self, persona_id: &str) -> Result<Persona, String> {
        room::roster(&self.log)
            .into_iter()
            .find(|persona| persona.id == persona_id)
            .ok_or_else(|| match self.archived_persona(persona_id) {
                Some(archived) => room::archived_words(&archived.name),
                None => "There is no such teammate on this desk.".to_string(),
            })
    }

    fn reach_of(&self, persona_id: &str) -> Reach {
        self.persona(persona_id)
            .ok()
            .and_then(|persona| persona.reach)
            .unwrap_or_default()
    }

    fn tape(&self, persona_id: &str) -> Vec<Value> {
        self.log.load(&StreamId::Tape(persona_id.to_string()))
    }

    fn session(&self, persona_id: &str) -> Result<Arc<Session>, String> {
        let session = lock(&self.sessions)
            .get(persona_id)
            .cloned()
            .ok_or_else(|| "That teammate is not running.".to_string())?;
        session.capability.check()?;
        Ok(session)
    }
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(crate) fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

/// Opens a link in the person's browser on this computer: their default,
/// by the system's own opener, or the one they named, found among the apps
/// this computer has that open web links (macOS). Answers what it opened.
async fn open_in_browser(link: &str, named: Option<&str>) -> Result<String, String> {
    let named = named.map(str::trim).filter(|name| !name.is_empty());
    // Asked once: the same list names the app it opened.
    #[cfg(target_os = "macos")]
    let mut installed = WebBrowsers::default();
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = crate::process::command("open");
        if let Some(name) = named {
            installed = web_browsers().await;
            let app = pick_browser(name, &installed.all).ok_or_else(|| {
                let names: Vec<&str> = installed.all.iter().map(|app| browser_name(app)).collect();
                if names.is_empty() {
                    format!("No browser called {name} was found on this computer. Open it in their default browser instead, or ask which one.")
                } else {
                    format!(
                        "No browser called {name} is on this computer. It has: {}. Ask which one, or open it in their default.",
                        names.join(", ")
                    )
                }
            })?;
            command.arg("-a").arg(app);
        }
        command
    };
    #[cfg(not(target_os = "macos"))]
    if let Some(name) = named {
        return Err(format!(
            "Only the person's default browser can be chosen on this computer, not {name}. Call open_link again without `browser`, or give them the link."
        ));
    }
    #[cfg(target_os = "windows")]
    let mut command = {
        // Not `cmd /c start`: cmd would read a link's `&` as its own.
        let mut command = crate::process::command("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = crate::process::command("xdg-open");
    command
        .arg(link)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let status = tokio::time::timeout(Duration::from_secs(10), command.status())
        .await
        .map_err(|_| "The browser did not answer in time.".to_string())?
        .map_err(|_| "This computer has no way to open a browser.".to_string())?;
    if !status.success() {
        return Err("This computer could not open its browser.".into());
    }
    #[cfg(target_os = "macos")]
    if let Some(name) = named {
        let app = pick_browser(name, &installed.all).map_or(name, |app| browser_name(app));
        return Ok(format!(
            "Opened in the person's browser on this computer: {app}."
        ));
    }
    Ok("Opened in the person's browser on this computer, their default.".into())
}

/// The apps this computer has that open web links, and which is the default,
/// as Launch Services says; empty when it cannot be asked.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct WebBrowsers {
    all: Vec<String>,
}

#[cfg(target_os = "macos")]
#[expect(
    clippy::disallowed_methods,
    reason = "macOS only: no console window to keep off"
)]
async fn web_browsers() -> WebBrowsers {
    const ASK: &str = "ObjC.import('AppKit'); const u = $.NSURL.URLWithString('https://example.com'); const all = $.NSWorkspace.sharedWorkspace.URLsForApplicationsToOpenURL(u); const out = []; for (let i = 0; i < all.count; i++) out.push(all.objectAtIndex(i).path.js); JSON.stringify(out)";
    let asked = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::process::Command::new("osascript")
            .args(["-l", "JavaScript", "-e", ASK])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await;
    let Ok(Ok(output)) = asked else {
        return WebBrowsers::default();
    };
    let all: Vec<String> = serde_json::from_slice(output.stdout.trim_ascii()).unwrap_or_default();
    WebBrowsers { all }
}

/// An app's name as the person says it: `Brave Browser` for
/// `/Applications/Brave Browser.app`.
#[cfg_attr(
    not(target_os = "macos"),
    allow(dead_code, reason = "only macOS names its browsers by app")
)]
fn browser_name(app: &str) -> &str {
    let file = app.trim_end_matches('/').rsplit('/').next().unwrap_or(app);
    file.strip_suffix(".app").unwrap_or(file)
}

/// The installed browser the person meant by `name`: the one whose name it
/// is, else the shortest whose name holds it ("brave" is Brave Browser,
/// "chrome" Google Chrome), so a Beta or Nightly beside it is never picked
/// over the browser itself.
#[cfg_attr(
    not(target_os = "macos"),
    allow(dead_code, reason = "only macOS names its browsers by app")
)]
fn pick_browser<'a>(name: &str, installed: &'a [String]) -> Option<&'a str> {
    let plain = |words: &str| {
        words
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let asked = plain(name);
    if asked.is_empty() {
        return None;
    }
    let named = |app: &&String| plain(browser_name(app));
    installed
        .iter()
        .find(|app| named(app) == asked)
        .or_else(|| {
            installed
                .iter()
                .filter(|app| named(app).contains(&asked))
                .min_by_key(|app| named(app).len())
        })
        .map(String::as_str)
}

#[cfg(test)]
mod browser_pick_tests {
    use super::{browser_name, pick_browser};

    fn installed() -> Vec<String> {
        [
            "/Applications/Safari.app",
            "/Applications/Brave Browser.app",
            "/Applications/Brave Browser Beta.app",
            "/Applications/Google Chrome.app",
            "/Applications/Firefox.app",
            "/Applications/Microsoft Edge.app",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn a_browser_is_found_by_the_name_the_person_says() {
        let installed = installed();
        let picked = |name| pick_browser(name, &installed).map(browser_name);
        assert_eq!(picked("Brave"), Some("Brave Browser"));
        assert_eq!(picked("brave browser"), Some("Brave Browser"));
        assert_eq!(picked("Brave Browser Beta"), Some("Brave Browser Beta"));
        assert_eq!(picked("chrome"), Some("Google Chrome"));
        assert_eq!(picked("Edge"), Some("Microsoft Edge"));
        assert_eq!(picked("safari"), Some("Safari"));
        assert_eq!(picked("Arc"), None);
        assert_eq!(picked("  "), None);
    }
}

/// A line as the model hears it: the local day and time it was said, then
/// the words. The time rides on the line and never in the preamble, so the
/// preamble reads the same every day and stays a cached prefix, and a
/// chapter that runs past midnight still knows what day it is.
pub(crate) fn timed(ts: i64, text: &str) -> String {
    timed_from(ts, None, text)
}

/// The same, naming which of the person's apps wrote it when the door it came
/// in at knows: `[Fri 2 Oct 2026, 16:20 · phone]`.
/// The line a retry would send again: the person's latest message, when the
/// last turn after it failed and nothing else has been said since.
struct FailedLine {
    ts: i64,
    client: Option<Client>,
    client_desk: Option<String>,
    text: String,
    attachments: Vec<Attachment>,
}

fn failed_line(tape: &[Value]) -> Option<FailedLine> {
    let last_turn = tape.iter().rposition(|event| event["kind"] == "turn")?;
    let last_user = tape.iter().rposition(|event| event["kind"] == "user")?;
    if last_turn < last_user || tape[last_turn]["stopReason"] != "failed" {
        return None;
    }
    let TranscriptEvent::User {
        ts,
        text,
        attachments,
        client,
        client_desk,
        ..
    } = serde_json::from_value(tape[last_user].clone()).ok()?
    else {
        return None;
    };
    Some(FailedLine {
        ts,
        client,
        client_desk,
        text,
        attachments: attachments.unwrap_or_default(),
    })
}

/// A line from the person, stamped with when it was said and which of their
/// apps said it: for a desktop of the Space, by that desk's name.
pub(crate) fn timed_from(
    ts: i64,
    client: Option<&crate::wire::commands::PromptClient>,
    text: &str,
) -> String {
    let at = Local
        .timestamp_millis_opt(ts)
        .single()
        .unwrap_or_else(Local::now);
    let remote;
    let from = match client {
        Some(client) if client.app == Client::Desktop && client.desk.is_some() => {
            // A peer's display name stays inside the timestamp: its words
            // alone, and no bracket that would end the stamp early.
            let name = client.desk.as_deref().unwrap_or_default();
            let name = crate::linked::plain(&name.replace(['[', ']'], " "), 80);
            let name = if name.is_empty() {
                "another desk"
            } else {
                &name
            };
            remote = format!(" · desktop, from {name}'s window");
            &remote
        }
        Some(client) if client.app == Client::Desktop => " · desktop",
        Some(_) => " · phone",
        None => "",
    };
    format!("[{}{from}] {text}", at.format("%a %-d %b %Y, %H:%M"))
}

#[cfg(test)]
pub(crate) mod tests;

/// A picture being drawn: dropping it, on success, refusal or cancellation
/// alike, takes the teammate off the roster's drawing list.
pub(crate) struct Drawing<'a> {
    room: &'a Room,
    persona_id: String,
}

impl Drop for Drawing<'_> {
    fn drop(&mut self) {
        lock(&self.room.drawing).remove(&self.persona_id);
        let _ = self
            .room
            .info_changes
            .send(self.room.info(&self.persona_id));
    }
}

/// One change to a teammate's remembered agent sessions: the id to
/// remember, or none to forget the backend's, and the teammate's checkpoint
/// epoch when it was queued ([`Room::checkpoint_write`]).
pub(super) struct CheckpointWrite {
    pub(super) persona_id: String,
    pub(super) backend_id: String,
    pub(super) remember: Option<String>,
    pub(super) epoch: u64,
}

/// Writes the queued checkpoints in the order they came, each under the
/// policy lock, so none rewrites a teammate's record between another
/// writer's read of it and its append. A "remember" queued before a chapter
/// set the checkpoint since ([`Room::chapter_sets_checkpoint`]) is dropped:
/// written after a close's clear, it would put the closed chapter's session
/// back for the next chapter to reopen.
fn write_checkpoints(
    room: Weak<Room>,
    mut writes: tokio::sync::mpsc::UnboundedReceiver<CheckpointWrite>,
) {
    tokio::spawn(async move {
        while let Some(write) = writes.recv().await {
            let Some(room) = room.upgrade() else {
                return;
            };
            let policy = room.policy_update_lock();
            let _held = policy.lock().await;
            if write.remember.is_some() && write.epoch != room.checkpoint_epoch(&write.persona_id) {
                eprintln!(
                    "a session for {} was not remembered: its chapter has ended since",
                    write.persona_id
                );
                continue;
            }
            let written = match &write.remember {
                Some(session_id) => room::checkpoint_session(
                    &room.log,
                    &write.persona_id,
                    &write.backend_id,
                    session_id,
                ),
                None => room::clear_checkpoint(&room.log, &write.persona_id, &write.backend_id),
            };
            if let Err(error) = written {
                eprintln!(
                    "the session for {} was not remembered: {error}",
                    write.persona_id
                );
            }
        }
    });
}
