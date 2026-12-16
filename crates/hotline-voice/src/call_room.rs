//! The room operations a call uses. The room owns sessions, grants and writes;
//! voice owns the call and its sound. Temporary operations name their removal slice.

use crate::{front_tools::FrontReach, speech::Connected};
use async_trait::async_trait;
use hotline_contract::{ConfigChoice, End, ModelCost, Persona, SessionInfo, ThreadId};
use hotline_store::log::Log;
use serde_json::{Map, Value};
use std::sync::Arc;

tokio::task_local! { pub static VOICE_COMMAND: (); }
/// Set by the authenticated socket, carried across spawned calls and sends.
#[derive(Clone)]
pub struct PromptClient {
    pub app: hotline_contract::Client,
    pub desk: Option<String>,
}

tokio::task_local! { pub static PROMPT_CLIENT: PromptClient; }

pub fn prompt_client() -> Option<PromptClient> {
    PROMPT_CLIENT.try_with(Clone::clone).ok()
}

/// Where the person's words went in the teammate's session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handed {
    /// They are the turn the session runs now, or first once its agent is up.
    NewTurn,
    /// They wait behind the teammate's turn in flight, as its next turn: a
    /// Turn by turn call's words are never steered into a turn.
    Waits,
}

impl std::fmt::Display for Handed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Handed::NewTurn => "a new turn for the teammate",
            Handed::Waits => "waits behind the teammate's turn in flight, as its next turn",
        })
    }
}

/// Where the person's words from a live call went in the teammate's main
/// conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    /// They begin a turn of their own.
    Started,
    /// A turn was already running, on what the person said last (`with`,
    /// clipped): the words join it, or wait right behind it, as a typed line
    /// does.
    Busy { with: String },
}

/// A helper a live call started for the teammate: a work thread of its own
/// that belongs to the teammate, not to the call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Helper {
    /// The short id the front names it by when it checks on it or stops it.
    pub id: String,
    pub title: String,
}

/// What the person asked a live call to stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopWhat {
    /// The main conversation's turn.
    Main,
    /// One helper, by the id the front was given.
    Helper(String),
    /// The main conversation's turn and every helper.
    All,
}

/// What runs for a teammate now, read from the room's own state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningWork {
    /// The main conversation's turn, when one runs.
    pub main: Option<WorkItem>,
    /// Each work thread of the teammate's with a turn in flight, or helpers
    /// of its own still running, oldest first.
    pub helpers: Vec<WorkItem>,
}

/// One piece of running work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkItem {
    pub id: String,
    pub title: String,
    /// When it started, in milliseconds since the epoch.
    pub started_ms: i64,
    /// What it did last: a tool's title or the start of a line it said.
    pub last: Option<String>,
}

#[async_trait]
pub trait CallRoom: Send + Sync {
    /// Hold the live room for one operation; calls themselves do not own it.
    /// `first_person` when the voice on the call is the card's own teammate.
    fn card_notice(
        &self,
        card: &crate::cards::Card,
        first_person: bool,
    ) -> Option<crate::cards::Notice>;
    async fn answer_card(
        &self,
        card: &crate::cards::Card,
        call: &str,
        yes: bool,
    ) -> Result<(), String>;
    fn upgrade(&self) -> Option<Arc<dyn CallRoom>>;
    /// The local engine's directory, without opening provider credentials.
    fn speech_root(&self) -> &std::path::Path;
    fn connected(&self) -> Connected;
    fn call_began(&self, call: &ThreadId, persona: Option<&str>, ts: i64);
    fn call_said(&self, call: &ThreadId, persona: Option<&str>, line: &Value);
    /// The person spoke to `persona` on a call, which counts as hearing from
    /// them as a typed line does. Told with the call list let go of: counting
    /// takes the room's own locks.
    fn person_heard(&self, persona: &str);
    /// Mark the current turn synchronously; recording the end may lag behind it.
    fn call_detached(&self, call: &ThreadId);
    fn call_ended(&self, call: &ThreadId, persona: Option<&str>, end: End, outcome: &str, ts: i64);
    fn validate_call_thread(&self, persona: &str, thread: &ThreadId) -> Result<(), String>;
    /// Starts the agent of a call's thread before anything is said on the
    /// call, and answers once it is up. Nothing is sent to the agent.
    async fn prepare_call(&self, persona: &str, thread: &ThreadId) -> Result<(), String>;
    /// Hands the person's words to the teammate's session on the call's
    /// thread, and says where they went.
    async fn call_prompt(
        &self,
        persona: &str,
        thread: &ThreadId,
        text: &str,
    ) -> Result<Handed, String>;
    /// The person's words from a live call, into the teammate's main
    /// conversation through the door a typed line uses: written as the
    /// person's line said on the call (`origin`), steered into a running
    /// turn or queued behind it as typed input is, with `instruction` (how a
    /// reply is said on the call) for the agent only. The turn's replies are
    /// said on the call while it is up, and it keeps running after.
    async fn tell_teammate(
        &self,
        persona: &str,
        text: &str,
        origin: &crate::Origin,
        instruction: &str,
    ) -> Result<Told, String>;
    /// A helper of the teammate's for a separate piece of work the person
    /// asked for on a call: a work thread with `text` as its first line,
    /// titled `title`. It is the teammate's, so a hang-up leaves it running.
    async fn start_helper(&self, persona: &str, title: &str, text: &str) -> Result<Helper, String>;
    /// The person's explicit stop, said on a call: the main conversation's
    /// turn, one helper, or both kinds. Answers the titles of what was
    /// running and is now stopped.
    async fn stop_work(&self, persona: &str, what: &StopWhat) -> Result<Vec<String>, String>;
    /// What runs for the teammate now, from the room's state.
    fn running_work(&self, persona: &str) -> RunningWork;
    /// Nudges a direct call's teammate turn once when it has stayed silent
    /// far beyond a normal tool run after speaking its opening scope.
    fn nudge_overrun(&self, _persona: &str, _thread: &ThreadId) -> bool {
        false
    }
    /// Model information for reply diagnostics.
    fn info(&self, persona: &str) -> Option<SessionInfo>;
    /// Keeps a Turn by turn reply's spoken version on its own thread.
    fn call_spoken(&self, persona: &str, thread: &ThreadId, event: &str, spoken: &str) -> bool;
    fn voice_spoken(&self, persona: &str, event: &str, spoken: &str) -> bool;
    /// A result posted quiet to `persona`'s main chat as `event`, to be said
    /// on a live call, was not said: it is made loud and pushed, once.
    fn voice_unsaid(&self, persona: &str, event: &str);
    /// The no-lead fallback may narrate a completed handoff after hang-up.
    fn voice_push(&self, persona: &str, name: &str, text: &str);
    /// Tools bound to the call and the teammate's authority.
    fn front_reach(&self, persona: &Persona, thread: &ThreadId) -> Result<FrontReach, String>;
    /// The no-lead fallback retains the ordinary scheduling grant.
    fn background_work_allowed(&self, log: &Log, persona: &str) -> bool;
    /// The no-lead fallback's model selection.
    fn model_choices(&self, settings: &Map<String, Value>) -> Vec<ConfigChoice>;
    /// The no-lead fallback's default model lookup.
    fn preferred_model(&self, settings: &Map<String, Value>) -> Option<String>;
    /// The no-lead fallback's model pricing lookup.
    fn model_price(&self, model: &str) -> ModelCost;
    /// The no-lead fallback's effort lookup.
    fn model_efforts(&self, model: &str) -> Vec<String>;
    /// Builds the no-lead assistant and Turn by turn speech rewrites.
    async fn completion_builder(
        &self,
        model: &str,
        effort: Option<&str>,
        limit: u64,
    ) -> Result<rig::agent::AgentBuilder, String>;
    /// The fallback call assistant's per-dispatch credential check.
    fn provider_connected(&self, provider: &str) -> bool;
    /// The fallback call assistant's token accounting.
    fn usage_cost(&self, price: &ModelCost, usage: &rig::completion::Usage) -> Option<f64>;
}
