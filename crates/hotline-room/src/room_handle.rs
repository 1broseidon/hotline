//! The seam between the wire and the live half of the room.

use async_trait::async_trait;
use hotline_contract::{SessionInfo, StreamDelta};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::broadcast;

/// A room that keeps no links answers a linked desk with this.
const NOT_LINKED: &str = "This desk is not linked with that one.";
const NO_COOKIES: &str = "Sharing cookies is unavailable on this desk.";
/// What a room with no desk browser answers anything asked of one.
const NO_BROWSER: &str = "This desk keeps no browser.";

/// One viewer's live screen of a teammate's desk browser, in the computer
/// viewer's protocol: what it shows, a frame (the 12-byte header and a PNG)
/// or a JSON message at a time, at most one waiting, and where the viewer's
/// input for the browser's hands goes. Dropping it ends the viewer.
pub struct BrowserScreen {
    pub shown: tokio::sync::mpsc::Receiver<ScreenShown>,
    pub input: tokio::sync::mpsc::Sender<String>,
}

/// What a teammate's browser screen shows a viewer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenShown {
    Frame(Vec<u8>),
    Text(String),
}

/// How far a harness sign-in has got, as `agent.auth.poll` answers it: the
/// state, the sign-in's output so far, and why it failed when it did.
#[derive(Clone, Serialize)]
pub struct AuthStatus {
    pub state: &'static str,
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// How an agent's sign-in from the switcher goes once it is chosen:
    /// `agent` (the agent opens its own login, in the browser), `api-key`
    /// (the agent signs in with an API key that is set, which bills the key)
    /// or `terminal` (its login runs in the private terminal). Absent
    /// before, and for a teammate's sign-in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<&'static str>,
    /// An address the login asked a browser to open, said once, for the
    /// window's own computer to open. Only in a sign-in asked for from
    /// another computer than the desk's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// The code to type on the page at `open`, for a login that goes by one:
    /// said with it, and nothing comes back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The login's terminal is over and took its last input; what is left is
    /// the desk's look that confirms it, which can take a while. Nothing is
    /// wanted of the person.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub confirming: bool,
}

/// Where the person signing an agent in is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigningFrom {
    TheDesk,
    /// Another computer, whose browser the login must use: by a `code` typed
    /// there where the agent has such a login, unless the person asked for
    /// the other.
    Away {
        code: bool,
    },
}

/// The live half of the room, which the wire calls but does not own: the
/// sessions and the vault.
///
/// The log is the wire's own — a teammate and a setting are events it appends
/// itself — but a session is a running agent and a credential is a secret,
/// and neither is a thing to reimplement behind a door. This is the seam:
/// exactly the methods the commands and the roster view call, nothing more.
///
/// Every method answers promptly. `prompt` starts a turn and returns; what
/// the turn produces reaches the client as tape events and ephemeral deltas,
/// not as the answer to the command. The async ones wait on something short:
/// a driver coming up, or, for `prompt`, the agent whose chapter closed being
/// replaced before it hears the message. The read loop awaits them, so a
/// socket's commands are still answered one at a time, in order. Remote-seat
/// calls can be dropped at any await when the device is revoked or Remote is
/// disabled. Implementations must release guards on drop; dropping a call does
/// not roll back already dispatched side effects. Desk-seat mutations instead
/// run to completion.
#[async_trait]
pub trait RoomHandle: Send + Sync + 'static {
    fn images_status(&self) -> hotline_contract::ImagesStatus {
        hotline_contract::ImagesStatus {
            available: false,
            unavailable: Some("This room cannot make images.".into()),
            provider: None,
            model: None,
            spending: None,
            spending_unavailable: None,
        }
    }

    /// The providers the owner can pick for each job, the choice made and what
    /// automatic would pick now.
    async fn capability_options(&self) -> Result<hotline_contract::CapabilityOptions, String> {
        Err("This room cannot list what its providers can do.".into())
    }

    async fn generate_avatar(&self, _persona_id: &str) -> Result<(), String> {
        Err("This room cannot make images.".into())
    }

    /// This desk's teammates as the linked desk `desk_id` is shown them: the
    /// rows `list_teammates` gives a local colleague, and nothing more; none
    /// while either side of that link's switch is off.
    fn federation_roster_entries(&self, _desk_id: &str) -> Vec<hotline_contract::LinkedTeammate> {
        Vec::new()
    }
    /// This desk's side of "Allow cross-desk communications" with `desk_id`,
    /// as its roster says it there; none while it says nothing of it.
    fn link_side(&self, _desk_id: &str) -> Option<hotline_contract::LinkSide> {
        None
    }
    /// A linked desk published its teammates, what it takes and its side.
    fn federation_roster(
        &self,
        _desk_id: &str,
        _teammates: Vec<hotline_contract::LinkedTeammate>,
        _features: Vec<String>,
        _comms: Option<hotline_contract::LinkSide>,
    ) -> Result<(), String> {
        Err(NOT_LINKED.into())
    }
    /// The desk that made the link with `desk_id` said where it can be
    /// dialled back (`dialback`); kept on the link's record here.
    fn federation_reach(
        &self,
        _desk_id: &str,
        _reach: hotline_contract::LinkReach,
    ) -> Result<(), String> {
        Ok(())
    }
    /// Applies Space-wide `comms` side effects (settle cards, stop fetches,
    /// close unsent mail, wake held items, nudge links).
    async fn apply_space_comms(&self) {}
    /// A linked desk sent a message for one of this desk's teammates, or the
    /// answer to one of theirs.
    async fn federation_deliver(
        &self,
        _desk_id: &str,
        _delivery: hotline_contract::LinkedDelivery,
    ) -> Result<Value, String> {
        Err(NOT_LINKED.into())
    }
    /// Save the first confirmed binding only after retiring any orphaned mail.
    async fn bind_link(
        &self,
        _desk_id: &str,
        _key: &str,
        _space: &crate::spaces::Space,
        _ended: &tokio_util::sync::CancellationToken,
    ) -> Result<(), String> {
        Err(NOT_LINKED.into())
    }
    /// Ends a link on this desk, whichever side ended it: the record goes,
    /// the channel closes, and every message waiting on it fails with a
    /// sentence.
    async fn unlinked(&self, _desk_id: &str) -> Result<(), String> {
        Err(NOT_LINKED.into())
    }
    /// A goodbye belongs to the authenticated channel's peer.
    async fn unlinked_by(&self, _desk_id: &str, _key: &str) -> Result<(), String> {
        Err(NOT_LINKED.into())
    }

    /// [`Self::unlinked`], only while the link's record still holds `key`
    /// under `admission` when its turn to end comes: a record made again
    /// meanwhile is kept. Answers whether the link was ended.
    async fn unlinked_if_still(
        &self,
        _desk_id: &str,
        _key: Option<&str>,
        _admission: Option<&str>,
    ) -> Result<bool, String> {
        Err(NOT_LINKED.into())
    }

    /// Move confidential launch configuration into the credential vault before
    /// settings or subscriptions can retain it.
    fn protect_mcp_settings(&self, value: &Value) -> Result<Value, String> {
        if value.as_array().is_none_or(Vec::is_empty) {
            return Ok(value.clone());
        }
        Err("This room has no credential vault for saving tool sources.".into())
    }
    /// A teammate's computer settings changed without turning it on or off.
    /// Nothing restarts for it: limits, mounts and a pinned image take
    /// effect when the container is next made, and a running computer is
    /// handed the secrets it is granted now.
    async fn computer_settings_changed(&self, _persona_id: &str) {}
    /// A teammate's change, already durable, took something away from its
    /// computer: turned it off, took a folder, mount or secret from it, or
    /// removed the teammate. Its container is stopped (`remake`: removed,
    /// for what a container records nowhere and for a teammate who is gone)
    /// before the change is answered, waiting a short while at most; the
    /// error is for a stop that failed or is still going, in words for the
    /// person. A room with no computers under it has nothing to stop.
    async fn computer_taken_away(&self, _persona_id: &str, _remake: bool) -> Result<(), String> {
        Ok(())
    }
    /// The error a change to a teammate's computer, folders or secrets
    /// answers while a stop an earlier change asked for has failed and no
    /// later try has done it: the container may still have what was taken.
    fn computer_still_up(&self, _persona_id: &str) -> Result<(), String> {
        Ok(())
    }
    /// Serializes policy persistence and reattachment across client sockets.
    fn policy_update_lock(&self) -> Arc<tokio::sync::Mutex<()>>;
    async fn agent_auth_start(
        &self,
        _persona_id: &str,
        _method_id: &str,
        _owner: tokio_util::sync::CancellationToken,
    ) -> Result<String, String> {
        Err("This room does not offer agent sign-in.".into())
    }
    fn agent_auth_poll(&self, _persona_id: &str, _id: &str) -> Result<AuthStatus, String> {
        Err("That sign-in is no longer available.".into())
    }
    fn agent_auth_input(&self, _persona_id: &str, _id: &str, _input: &str) -> Result<(), String> {
        Err("That sign-in is no longer available.".into())
    }
    fn agent_auth_cancel(&self, _persona_id: &str, _id: &str) -> Result<(), String> {
        Err("That sign-in is no longer available.".into())
    }
    /// Signs an agent in from the switcher with no teammate on it; the
    /// attempt's id. `owner` is the asking socket's, and it closing ends the
    /// attempt. A room with no agents of its own to sign in refuses.
    fn backend_auth_start(
        &self,
        _backend_id: &str,
        _size: (Option<u16>, Option<u16>),
        _from: SigningFrom,
        _owner: tokio_util::sync::CancellationToken,
    ) -> Result<String, String> {
        Err("This room does not offer agent sign-in.".into())
    }
    fn backend_auth_poll(&self, _backend_id: &str, _id: &str) -> Result<AuthStatus, String> {
        Err("That sign-in is no longer available.".into())
    }
    fn backend_auth_input(&self, _backend_id: &str, _id: &str, _input: &str) -> Result<(), String> {
        Err("That sign-in is no longer available.".into())
    }
    /// Hands the login the address the person's browser came back to.
    fn backend_auth_return(
        &self,
        _backend_id: &str,
        _id: &str,
        _callback_url: &str,
    ) -> Result<(), String> {
        Err("That sign-in is no longer available.".into())
    }
    fn backend_auth_cancel(&self, _backend_id: &str, _id: &str) -> Result<(), String> {
        Err("That sign-in is no longer available.".into())
    }
    async fn start(&self, persona_id: &str) -> Result<SessionInfo, String>;
    fn stop(&self, persona_id: &str) -> Result<(), String>;
    /// Reads the plan of the teammate's login again when its reading is
    /// stale (`Room::refresh_plan`). A desk that keeps no readings does
    /// nothing.
    fn plan_refresh(&self, _persona_id: &str) -> Result<(), String> {
        Ok(())
    }
    /// Stops one command a teammate left running (`Room::process_stop`).
    fn process_stop(&self, _persona_id: &str, _id: &str) -> Result<(), String> {
        Err("This desk runs no processes.".into())
    }
    /// One running command and its output tail (`Room::process_output`).
    fn process_output(
        &self,
        _persona_id: &str,
        _id: &str,
    ) -> Result<hotline_contract::ProcessOutput, String> {
        Err("This desk runs no processes.".into())
    }
    /// Runs the last turn again when it failed (`Room::retry`).
    async fn retry(&self, _persona_id: &str) -> Result<(), String> {
        Err("This desk cannot retry a turn.".into())
    }
    /// Revokes existing execution before a new policy is written to the log.
    fn invalidate(&self, persona_id: &str) -> Result<(), String>;
    /// A gateway change revokes every session, with every teammate's threads,
    /// job agents and exchanges.
    fn invalidate_all(&self) -> Result<(), String>;
    /// Rebuilds a live session from the teammate's current record.
    async fn reattach(&self, persona_id: &str) -> Result<(), String>;
    /// [`Self::reattach`] left running, for a command that answers once its
    /// change is saved: answers when the restart is placed behind the
    /// teammate's start gate, not when the teammate is back, and a restart
    /// that fails says so on the teammate's session. A room with no session
    /// to bring back answers as `reattach` does.
    async fn reattach_soon(&self, persona_id: &str) -> Result<(), String> {
        self.reattach(persona_id).await
    }
    /// Every live session: a change to the room's servers reaches all of them.
    async fn reattach_all(&self) -> Result<(), String>;
    /// A move to another agent is on its way: the teammate's record already
    /// names `backend_id`, and `previous` is the record it ran on, which a
    /// switch that does not start goes back to. Answers the switch's token,
    /// which a later switch supersedes. A room that keeps no switches
    /// answers 0.
    fn agent_switch_begin(
        &self,
        _persona_id: &str,
        _previous: &hotline_contract::Persona,
        _backend_id: &str,
    ) -> u64 {
        0
    }
    /// The switch `token` named, behind the teammate's start gate: a run in
    /// progress stopped as the person's Stop stops it, then the teammate up
    /// on its new agent, or, when that does not start, back on the one it
    /// ran on. Answers once the work is placed behind the gate,
    /// as [`Self::reattach_soon`] does. A room that keeps no switches
    /// restarts the teammate on its record.
    async fn agent_switch(&self, persona_id: &str, _token: u64) -> Result<(), String> {
        self.reattach_soon(persona_id).await
    }
    /// A move refused before anything changed, for the switcher's row to say
    /// why: `kind` is the refusal (`not_ready`, `no_agent`), `said` its words.
    fn agent_switch_refused(&self, _persona_id: &str, _backend_id: &str, _kind: &str, _said: &str) {
    }
    async fn prompt(
        &self,
        persona_id: &str,
        text: &str,
        reply_to: Option<String>,
        attachments: Option<Vec<hotline_contract::Attachment>>,
    ) -> Result<(), String>;
    /// [`Self::prompt`], for a line that follows up on an inbox item: the
    /// teammate is told which of its conversations with a colleague it is
    /// about. A room that keeps no inbox hears the words alone.
    async fn prompt_about(
        &self,
        persona_id: &str,
        text: &str,
        reply_to: Option<String>,
        about_item: Option<String>,
        attachments: Option<Vec<hotline_contract::Attachment>>,
    ) -> Result<(), String> {
        let _ = about_item;
        self.prompt(persona_id, text, reply_to, attachments).await
    }
    fn cancel(&self, persona_id: &str) -> Result<(), String>;
    /// Cuts the main conversation's turn for the person to say something
    /// instead: an answer it was giving a colleague ends as interrupted,
    /// never as their stop. A room that tells no Interrupt apart stops it.
    fn interrupt(&self, persona_id: &str) -> Result<(), String> {
        self.cancel(persona_id)
    }
    async fn set_model(&self, persona_id: &str, model_id: &str) -> Result<SessionInfo, String>;
    async fn set_mode(&self, persona_id: &str, mode_id: &str) -> Result<SessionInfo, String>;
    async fn set_config(
        &self,
        persona_id: &str,
        config_id: &str,
        value: &str,
    ) -> Result<SessionInfo, String>;

    /// The effort levels a catalogue model offers, as picker choices, and
    /// the one a teammate with none stored runs at.
    fn models_efforts(&self, model_id: &str) -> hotline_contract::EffortChoices;

    /// The speed tiers besides Standard a Hotline Agent model offers, by
    /// the ids a request sends (ChatGPT's listing names them). A room with
    /// no listings has none.
    fn models_tiers(&self, _model_id: &str) -> Vec<String> {
        Vec::new()
    }

    /// Answers a permission the agent is waiting behind, refusing when there
    /// is nothing left to answer.
    async fn answer_permission(
        &self,
        persona_id: &str,
        request_id: &str,
        option_id: &str,
    ) -> Result<(), String>;

    /// Stops a pair’s queued automatic exchange.
    fn stop_exchange(&self, a: &str, b: &str) -> Result<(), String>;

    /// Resumes a pair its message cap paused.
    fn resume_exchange(&self, a: &str, b: &str) -> Result<(), String>;

    /// Answers the card of a teammate paused at its hourly limit on quiet
    /// turns: Keep going, or Stop until the person next writes to it.
    fn answer_quiet_pause(&self, persona_id: &str, keep_going: bool) -> Result<(), String>;

    /// Answers a `request_human` card, refusing when nothing is waiting.
    fn answer_human(
        &self,
        persona_id: &str,
        action_id: &str,
        status: hotline_contract::HumanAnswer,
        note: Option<String>,
    ) -> Result<(), String>;

    /// Closes the teammate's open chapter, answering with what it became.
    async fn start_fresh_chapter(
        &self,
        persona_id: &str,
    ) -> Result<hotline_contract::ChapterSummary, String>;

    /// Reopens the previous chapter's context in place of the current one.
    async fn resume_chapter(
        &self,
        persona_id: &str,
    ) -> Result<hotline_contract::ChapterSummary, String>;

    /// What this teammate's session is doing, idle when it has none.
    fn info(&self, persona_id: &str) -> SessionInfo;

    /// The mode this teammate's running process was started in, when its
    /// agent has modes that are launches (Grok Build's Always approve), so a
    /// pick of any other mode starts it again: the session's reported mode
    /// can differ from it. `None` with no session, or none launched so.
    fn launched_mode(&self, _persona_id: &str) -> Option<String> {
        None
    }

    /// Every session's info as it changes, for the roster view.
    fn subscribe_info(&self) -> broadcast::Receiver<SessionInfo>;

    /// Whether this teammate's picture is being drawn, for the roster row.
    fn drawing(&self, _persona_id: &str) -> bool {
        false
    }

    /// The plan reading of a harness login, for the roster rows of every
    /// teammate on it, running or not.
    fn plan_of(&self, _backend_id: &str) -> Option<hotline_contract::PlanUsage> {
        None
    }

    /// What a harness last offered on this desk — its models, modes and
    /// effort — for the roster row of a teammate on it that is not running.
    fn backend_offer(&self, _backend_id: &str) -> Option<hotline_contract::BackendOffer> {
        None
    }

    /// The subagents this teammate has running, for the roster row.
    fn subagents(&self, _persona_id: &str) -> Vec<hotline_contract::RunningSubagent> {
        Vec::new()
    }

    /// Whether a work thread or pair has a turn in flight; no history is needed.
    fn thread_working(&self, _thread: &hotline_contract::ThreadId) -> bool {
        false
    }

    fn sides(&self, _persona_id: &str) -> Vec<hotline_contract::RunningSide> {
        Vec::new()
    }

    /// The jobs of this teammate with a turn running, by id, for the roster
    /// row.
    fn working_jobs(&self, _persona_id: &str) -> Vec<String> {
        Vec::new()
    }

    /// Call threads with a turn in flight, by id, for the roster row.
    fn working_calls(&self, _persona_id: &str) -> Vec<String> {
        Vec::new()
    }

    /// Whether one of this teammate's threads other than its DM has a card
    /// waiting on the person, for the roster row.
    fn threads_waiting(&self, _persona_id: &str) -> bool {
        false
    }

    /// How many asides this teammate has been left that it has not heard,
    /// for the roster row.
    fn asides_unheard(&self, _persona_id: &str) -> usize {
        0
    }

    /// How many of this teammate's asides the person has not seen on its
    /// Noted page, for the roster row.
    fn asides_unseen(&self, _persona_id: &str) -> usize {
        0
    }

    /// How many open items in this teammate's inbox it has not read, for
    /// the roster row.
    fn inbox_unread(&self, _persona_id: &str) -> usize {
        0
    }

    /// The person has seen this teammate's asides.
    fn asides_seen(&self, _persona_id: &str) -> Result<(), String> {
        Err("Asides are unavailable on this desk.".to_string())
    }

    /// Marks one open loop archived from the person's UI.
    fn loops_dismiss(
        &self,
        _persona_id: &str,
        _id: &str,
    ) -> Result<hotline_contract::OpenLoop, String> {
        Err("Open loops are unavailable on this desk.".to_string())
    }

    /// Loops a colleague into a work thread: an item in its inbox, whose
    /// answer is heard in the thread.
    async fn side_loop_in(&self, _side_id: &str, _persona_id: &str) -> Result<(), String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    /// Starts a side thread: a second conversation with this teammate.
    async fn side_start(
        &self,
        _persona_id: &str,
        _text: &str,
    ) -> Result<hotline_contract::SideThreadSummary, String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    /// Says something in a live side thread, in answer to `reply_to` when it
    /// names one of the thread's lines.
    async fn side_prompt(
        &self,
        _side_id: &str,
        _text: &str,
        _reply_to: Option<String>,
        _attachments: Option<Vec<hotline_contract::Attachment>>,
    ) -> Result<(), String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    fn side_cancel(&self, _side_id: &str) -> Result<(), String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    /// Cuts a work thread's turn for the person to say something instead:
    /// the work the turn was doing goes on in the next one.
    fn side_interrupt(&self, _side_id: &str) -> Result<(), String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    fn side_archive(&self, _side_id: &str) -> Result<(), String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    /// Says something in a job's thread: a turn on the job's agent.
    async fn job_prompt(
        &self,
        _job_id: &str,
        _text: &str,
        _attachments: Option<Vec<hotline_contract::Attachment>>,
    ) -> Result<(), String> {
        Err("Jobs are unavailable on this desk.".to_string())
    }

    /// Stops the turn in flight in a job's thread; the job goes on firing.
    fn job_cancel(&self, _job_id: &str) -> Result<(), String> {
        Err("Jobs are unavailable on this desk.".to_string())
    }

    /// The person's Stop on a subagent's run: it ends cancelled and says so
    /// to its teammate.
    fn run_cancel(&self, _run_id: &str) -> Result<(), String> {
        Err("Subagents are unavailable on this desk.".to_string())
    }

    /// Answers a permission card raised inside a job's thread.
    async fn job_answer_permission(
        &self,
        _job_id: &str,
        _request_id: &str,
        _option_id: &str,
    ) -> Result<(), String> {
        Err("Jobs are unavailable on this desk.".to_string())
    }

    /// Lets go of a side thread's agent and keeps the thread open.
    fn side_park(&self, _side_id: &str) -> Result<(), String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    /// Brings a parked or archived side thread back.
    async fn side_continue(
        &self,
        _side_id: &str,
    ) -> Result<hotline_contract::SideThreadSummary, String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    fn side_list(&self, _persona_id: &str) -> Vec<hotline_contract::SideThreadSummary> {
        Vec::new()
    }

    async fn side_answer_permission(
        &self,
        _side_id: &str,
        _request_id: &str,
        _option_id: &str,
    ) -> Result<(), String> {
        Err("Side threads are unavailable on this desk.".to_string())
    }

    /// Text as an agent writes it, for a tape subscription to forward. Never
    /// written to a tape: the durable line lands when the message is whole.
    fn subscribe_deltas(&self) -> broadcast::Receiver<StreamDelta>;

    async fn credential_create(
        &self,
        provider_id: &str,
        label: &str,
        secret: &str,
    ) -> Result<hotline_contract::Credential, String>;
    fn credential_revoke(&self, id: &str) -> Result<(), String>;
    /// Renames an account. A room with no vault cannot.
    fn credential_rename(
        &self,
        _id: &str,
        _label: &str,
    ) -> Result<hotline_contract::Credential, String> {
        Err("Accounts can only be renamed on a desk with a vault.".to_string())
    }
    async fn credential_delete(&self, id: &str) -> Result<(), String>;
    /// Starts provider sign-in. Returns the prompt as soon as the provider
    /// issues a code; the login keeps running until the person signs in.
    async fn credential_login(
        &self,
        provider_id: &str,
    ) -> Result<hotline_contract::LoginPrompt, String>;
    fn credential_login_cancel(&self, _login_id: &str) -> Result<(), String> {
        Err("Login cancellation is unavailable.".into())
    }
    async fn credential_connect_local(
        &self,
        _base_url: &str,
    ) -> Result<hotline_contract::Credential, String> {
        Err("Local providers are unavailable.".into())
    }
    fn credential_custom_save(
        &self,
        _id: Option<&str>,
        _draft: hotline_contract::CustomProviderDraft,
    ) -> Result<hotline_contract::Credential, String> {
        Err("Custom connections are unavailable.".into())
    }
    async fn credential_custom_models(
        &self,
        _id: Option<&str>,
        _base_url: &str,
        _secret: Option<&str>,
    ) -> Result<Vec<String>, String> {
        Err("Custom model discovery is unavailable.".into())
    }
    /// How far a login started by [`Self::credential_login`] has got.
    fn login_status(&self, login_id: &str) -> Result<hotline_contract::LoginStatus, String>;
    /// What the room knows of every credential, the secrets left in the vault.
    fn credentials(&self) -> Vec<hotline_contract::Credential>;

    /// Every harness a teammate could run on here, the built-in one first.
    async fn backends(&self) -> Vec<hotline_contract::BackendChoice>;
    /// One backend by id, avoiding a full catalogue scan when validating a
    /// single choice.
    async fn backend(&self, backend_id: &str) -> Option<hotline_contract::BackendChoice> {
        self.backends()
            .await
            .into_iter()
            .find(|backend| backend.id == backend_id)
    }

    /// Where each harness this desk runs stands on updates, as last checked.
    /// A room that runs no harnesses has none.
    fn harness_updates(&self) -> hotline_contract::HarnessUpdates {
        hotline_contract::HarnessUpdates::default()
    }
    /// Checks every harness now.
    async fn harness_updates_check(&self) -> hotline_contract::HarnessUpdates {
        hotline_contract::HarnessUpdates::default()
    }
    /// Updates one harness, every part of it that is behind.
    async fn harness_update(
        &self,
        _backend_id: &str,
    ) -> Result<hotline_contract::HarnessUpdate, String> {
        Err("This desk runs no agent harnesses to update.".into())
    }

    /// The skills catalog: built-ins, then the gateway folder and the
    /// person's own, then — for a named teammate — what is in its own
    /// workspace.
    fn skills(&self, persona_id: Option<&str>)
    -> Result<Vec<hotline_contract::SkillEntry>, String>;

    /// Every model the desk's keys can reach, for the model picker.
    fn models(&self) -> Vec<hotline_contract::ConfigChoice>;

    /// Every model the catalogue lists for this provider, flagged by the
    /// saved filter. An unwired provider is an error; a credential is not
    /// required, because a filter is about the catalogue.
    fn models_catalog(
        &self,
        provider_id: &str,
    ) -> Result<Vec<hotline_contract::CatalogModel>, String>;

    /// What tools this teammate was given the last time it started.
    fn teammate_tools(&self, persona_id: &str) -> Option<hotline_contract::TeammateToolLedger>;

    /// Lets the teammates a restored file brought work: the hold on what
    /// starts by itself is let go, and what the desk does unasked at its
    /// start runs now. A room with no such hold has nothing to do.
    async fn let_them_work(&self) -> Result<(), String> {
        Ok(())
    }

    /// Writes a job onto the room stream and wakes the clock. Times are
    /// milliseconds; `when` is a one-shot's fire, `every` a loop's interval,
    /// and `at` with `days` a loop's time of day and the days it runs. A
    /// reminder posts its prompt when it fires and does no work.
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument for each field of the wire's schedule.create"
    )]
    fn schedule_create(
        &self,
        persona_id: &str,
        kind: hotline_contract::ScheduleKind,
        when: Option<i64>,
        every: Option<i64>,
        at: Option<&str>,
        days: Option<&[String]>,
        prompt: &str,
        quiet: bool,
        reminder: bool,
    ) -> Result<hotline_contract::ScheduledJob, String>;

    fn schedule_list(&self) -> Vec<hotline_contract::ScheduledJob>;

    fn schedule_cancel(&self, id: &str) -> Result<(), String>;

    fn schedule_set_quiet(&self, id: &str, quiet: bool) -> Result<(), String>;

    /// Every thread this teammate has with another teammate, newest first.
    /// The events of one are a `{"thread": key}` subscription, which is a
    /// stream like any other.
    fn peer_threads(&self, persona_id: &str) -> Vec<hotline_contract::PeerThreadSummary>;

    /// Marks messages in a peer thread read, answering how many moved.
    fn mark_peer_read(&self, key: &str, event_ids: &[String]) -> usize;

    /// Whether the person is at the desk's window, which keeps the phone
    /// quiet while they are.
    fn desk_looking(&self, _looking: bool) {}

    /// Tells the person's phones something about the desk itself that no
    /// teammate said, a change to who is in its Space, say. Quiet while the
    /// person is at the desk, as every notification is.
    fn desk_notice(&self, _title: &str, _body: &str) {}

    /// A work hint goes only to eligible owners, never to every registered phone.
    fn work_notice(&self, _tokens: Vec<String>) {}

    /// Discovers models through the connection's native Rig client and answers
    /// with the provider's catalogue as [`Self::models_catalog`] would.
    async fn credential_refresh_models(
        &self,
        provider_id: &str,
    ) -> Result<Vec<hotline_contract::CatalogModel>, String>;

    fn models_manual_set(
        &self,
        _provider_id: &str,
        _model_ids: &[String],
    ) -> Result<Vec<hotline_contract::CatalogModel>, String> {
        Err("Manual model IDs are unavailable on this desk.".into())
    }

    /// A teammate is gone: its agent, its threads and its jobs' agents are
    /// stopped, every exchange it was a side of is stopped, and nothing is
    /// kept for its id.
    fn forget(&self, persona_id: &str);

    /// Archives a teammate: stopped and off the roster, with everything it
    /// has kept (`Room::archive`).
    async fn archive(&self, _persona_id: &str) -> Result<(), String> {
        Err("This room cannot archive a teammate.".into())
    }
    /// Puts an archived teammate back on the roster (`Room::restore`).
    async fn restore_reviewed(
        &self,
        _id: &str,
        _at: i64,
        _current: Box<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), String> {
        Err("This room cannot restore a teammate.".into())
    }
    async fn restore(&self, _persona_id: &str) -> Result<(), String> {
        Err("This room cannot restore a teammate.".into())
    }

    /// Test harnesses without a runtime return conservative, explicit defaults.
    async fn computer_capacity(&self) -> hotline_contract::ComputerCapacity {
        hotline_contract::ComputerCapacity {
            runtime: None,
            cpus: 4,
            memory_bytes: 8 * 1024 * 1024 * 1024,
            source: hotline_contract::ComputerCapacitySource::Default,
        }
    }
    async fn computer_runtimes(&self) -> Vec<hotline_contract::RuntimeReport>;
    fn computer_releases(&self) -> hotline_contract::ComputerReleases;
    async fn computer_releases_check(&self) -> hotline_contract::ComputerReleases;
    async fn computer_status(
        &self,
        persona_id: &str,
    ) -> Result<hotline_contract::ComputerStatus, String>;
    /// The last picture of a teammate's desk browser, when it has one.
    fn browser_snapshot(&self, _persona_id: &str) -> Option<hotline_contract::BrowserSnapshot> {
        None
    }
    /// The picture a seat driving the browser polls: taken again while the
    /// person has it, the last one otherwise.
    async fn browser_snapshot_fresh(
        &self,
        persona_id: &str,
    ) -> Option<hotline_contract::BrowserSnapshot> {
        self.browser_snapshot(persona_id)
    }
    /// The teammate's desk browser as its session carries it: who drives,
    /// where it is, what it waits on the person for.
    fn browser_view(&self, _persona_id: &str) -> Option<hotline_contract::BrowserView> {
        None
    }
    /// Whether this desk's browser is a live screen (`browser_screen`), which
    /// its hello says as `browserStream`.
    fn browser_streams(&self) -> bool {
        false
    }
    /// One viewer's live screen of a teammate's desk browser. The person's
    /// input reaches the page only while they have it taken over, as the
    /// remote door passes it on only from the seat that took it.
    async fn browser_screen(&self, _persona_id: &str) -> Result<BrowserScreen, String> {
        Err(NO_BROWSER.into())
    }
    /// The person takes a teammate's desk browser over (`taken`) or hands it
    /// back, and the browser as it is then.
    async fn browser_take(
        &self,
        _persona_id: &str,
        _taken: bool,
    ) -> Result<Option<hotline_contract::BrowserView>, String> {
        Err(NO_BROWSER.into())
    }
    /// The person's input on a desk browser they have taken over.
    async fn browser_input(
        &self,
        _persona_id: &str,
        _input: &hotline_contract::BrowserInput,
    ) -> Result<Option<hotline_contract::BrowserSnapshot>, String> {
        Err(NO_BROWSER.into())
    }
    /// Back, forward or reload on a desk browser the person has taken over.
    async fn browser_step(
        &self,
        _persona_id: &str,
        _step: hotline_contract::BrowserStep,
    ) -> Result<Option<hotline_contract::BrowserSnapshot>, String> {
        Err(NO_BROWSER.into())
    }
    /// An address the person typed, on a desk browser they have taken over.
    async fn browser_go(
        &self,
        _persona_id: &str,
        _url: &str,
    ) -> Result<Option<hotline_contract::BrowserSnapshot>, String> {
        Err(NO_BROWSER.into())
    }
    /// Visit anyway, on a desk browser the person has taken over whose last
    /// load was refused for its certificate.
    async fn browser_visit_anyway(
        &self,
        _persona_id: &str,
    ) -> Result<Option<hotline_contract::BrowserSnapshot>, String> {
        Err(NO_BROWSER.into())
    }
    /// Brings a teammate's computer up with its session. A room with no
    /// computers under it has nothing to start.
    async fn computer_start(&self, _persona_id: &str) -> Result<(), String> {
        Err("This room has no computers to start.".to_string())
    }
    async fn computer_stop(&self, persona_id: &str) -> Result<(), String>;
    async fn computer_remove(&self, persona_id: &str) -> Result<(), String>;
    async fn computer_update(&self, persona_id: &str) -> Result<(), String>;
    async fn computer_restart(&self, persona_id: &str) -> Result<(), String>;
    /// What becomes of the snapshots a computer's move to split mode left.
    async fn computer_migration_answer(
        &self,
        _persona_id: &str,
        _snapshots: hotline_contract::SnapshotAnswer,
    ) -> Result<(), String> {
        Err("This room has no computers.".to_string())
    }

    /// The person's cookies shared with a teammate, a row a site.
    async fn cookie_lends(
        &self,
        _persona_id: &str,
    ) -> Result<Vec<hotline_contract::CookieLend>, String> {
        Err(NO_COOKIES.into())
    }
    /// The sites the person is signed into across the switched-on sources.
    /// Site names only, read when asked.
    async fn cookie_lendable(&self) -> Result<hotline_contract::CookieOfferSites, String> {
        Err(NO_COOKIES.into())
    }
    async fn cookie_lend(
        &self,
        _persona_id: &str,
        _site: &str,
    ) -> Result<hotline_contract::CookieLend, String> {
        Err(NO_COOKIES.into())
    }
    async fn cookie_lend_set(
        &self,
        _persona_id: &str,
        _id: &str,
        _keep_fresh: Option<bool>,
        _ends: Option<hotline_contract::CookieLendEnds>,
    ) -> Result<hotline_contract::CookieLend, String> {
        Err(NO_COOKIES.into())
    }
    /// The browser profiles found here, each switched on or off as a
    /// cookie source. Reads no cookie store.
    async fn cookie_sources(&self) -> Result<hotline_contract::CookieSources, String> {
        Err(NO_COOKIES.into())
    }
    async fn cookie_source_set(
        &self,
        _browser_id: &str,
        _profile_id: &str,
        _on: bool,
    ) -> Result<hotline_contract::CookieSources, String> {
        Err(NO_COOKIES.into())
    }
    async fn cookie_holders(&self) -> Result<Vec<hotline_contract::CookieHolder>, String> {
        Err(NO_COOKIES.into())
    }
    /// The local addresses a teammate's desk browser may always open.
    async fn browser_local_list(&self, _persona_id: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Takes an "Always allow" back.
    async fn browser_local_remove(&self, _persona_id: &str, _origin: &str) -> Result<(), String> {
        Err(NO_BROWSER.into())
    }
    async fn computer_cookies_push(
        &self,
        _persona_id: &str,
        _transfer: hotline_contract::CookieTransfer,
    ) -> Result<Vec<hotline_contract::CookieSite>, String> {
        Err("Cookie transfer is unavailable on this desk.".into())
    }
    /// The web search providers that have a key saved. Never a key.
    fn websearch_keyed(&self) -> std::collections::HashSet<hotline_contract::WebSearchProvider> {
        std::collections::HashSet::new()
    }
    /// Saves a web search provider's key in the vault, or forgets it.
    fn websearch_set_key(
        &self,
        _provider: hotline_contract::WebSearchProvider,
        _key: Option<&str>,
    ) -> Result<(), String> {
        Err("Web search keys are unavailable on this desk.".to_string())
    }

    /// The secrets the operator keeps for teammates: names and when each
    /// changed, never a value. Defaults to none: a room without a vault
    /// under it stores nothing.
    fn secrets_list(&self) -> Result<Vec<hotline_contract::SharedSecret>, String> {
        Ok(Vec::new())
    }
    /// Stores or replaces a secret and hands the new value to every running
    /// computer granted its name. Answers the record, never the value.
    async fn secrets_set(
        &self,
        _name: &str,
        _value: &str,
        _used_with: Option<&hotline_contract::UsedWith>,
    ) -> Result<hotline_contract::SharedSecret, String> {
        Err("Stored secrets are unavailable on this desk.".to_string())
    }
    /// Sets or clears a variable's "Used with", and hands every running
    /// computer granted it the new set.
    async fn secrets_used_with_set(
        &self,
        _name: &str,
        _used_with: Option<&hotline_contract::UsedWith>,
    ) -> Result<hotline_contract::SharedSecret, String> {
        Err("Stored secrets are unavailable on this desk.".to_string())
    }
    /// Takes a secret away, and out of every running computer it was
    /// granted to.
    async fn secrets_delete(&self, _name: &str) -> Result<(), String> {
        Err("Stored secrets are unavailable on this desk.".to_string())
    }
    /// Stores or replaces a login: sites, username, password, and a TOTP
    /// seed when there is one. Answers the record, never a value.
    async fn secrets_login_set(
        &self,
        _name: &str,
        _sites: &[String],
        _username: &str,
        _password: &str,
        _totp: Option<&str>,
        _use: Option<hotline_contract::SecretUse>,
    ) -> Result<hotline_contract::SharedSecret, String> {
        Err("Stored secrets are unavailable on this desk.".to_string())
    }
    /// Arms a teammate's computer to make one passkey, to be stored under
    /// `name` and ticked for that teammate.
    async fn secrets_capture_answer(
        &self,
        _answer: hotline_contract::CredentialAnswer,
    ) -> Result<(), String> {
        Err("Credential capture is unavailable on this desk.".into())
    }
    /// A companion phone's answer to a credential card: as
    /// `secrets_capture_answer`, but it never grants a key the desk already
    /// holds, only declines, stores a new login or names a new passkey.
    async fn secrets_capture_answer_from_companion(
        &self,
        _answer: hotline_contract::CredentialAnswer,
    ) -> Result<(), String> {
        Err("Credential capture is unavailable on this desk.".into())
    }
    async fn secrets_use_set(
        &self,
        _name: &str,
        _use: hotline_contract::SecretUse,
    ) -> Result<hotline_contract::SharedSecret, String> {
        Err("Stored secrets are unavailable on this desk.".into())
    }
    async fn computer_cookie_offers(&self, _persona: &str) -> Vec<hotline_contract::CookieOffer> {
        Vec::new()
    }
    async fn computer_cookie_sites(&self) -> Result<hotline_contract::CookieOfferSites, String> {
        Err("Cookie discovery unavailable.".into())
    }
    /// Answers a teammate's cookie ask: Use Cookies, Open Browser or Not now.
    async fn computer_cookie_answer(
        &self,
        _persona: &str,
        _id: &str,
        _answer: hotline_contract::CookieOfferAnswer,
        _source: Option<hotline_contract::CookieOfferSource>,
    ) -> Result<(), String> {
        Err("Cookie asks unavailable.".into())
    }
    async fn computer_cookie_remove(&self, _persona: &str, _id: &str) -> Result<(), String> {
        Err("Cookie offers unavailable.".into())
    }

    async fn secrets_use_answer(
        &self,
        _persona: &str,
        _id: &str,
        _answer: hotline_contract::SecretUseAnswer,
    ) -> Result<(), String> {
        Err("No secret use is waiting on this desk.".into())
    }
    async fn secrets_passkey_register(
        &self,
        _name: &str,
        _persona_id: &str,
        _rp_id: &str,
    ) -> Result<hotline_contract::PasskeyRegistration, String> {
        Err("Stored secrets are unavailable on this desk.".to_string())
    }
    /// Where the making of that passkey stands; the poll that finds it made
    /// stores it and answers `stored`.
    async fn secrets_passkey_registration(
        &self,
        _persona_id: &str,
    ) -> Result<hotline_contract::PasskeyRegistration, String> {
        Err("Stored secrets are unavailable on this desk.".to_string())
    }
    /// Answers the passkey card on a teammate's tape: approved, the
    /// browser makes it and the room stores it; denied, the arming ends.
    async fn secrets_passkey_answer(
        &self,
        _persona_id: &str,
        _ask_id: &str,
        _approved: bool,
    ) -> Result<hotline_contract::PasskeyRegistration, String> {
        Err("Stored secrets are unavailable on this desk.".to_string())
    }
    /// Ends an arming without a passkey.
    async fn secrets_passkey_cancel(&self, _persona_id: &str) -> Result<(), String> {
        Err("Stored secrets are unavailable on this desk.".to_string())
    }

    /// Starts OAuth discovery and a native browser callback for one HTTP MCP
    /// server. The result contains only a login id, URL and status.
    async fn mcp_auth_start(&self, _server_id: &str) -> Result<Value, String> {
        Err("MCP OAuth sign-in is unavailable on this desk.".to_string())
    }

    /// Delivers an OAuth callback to a pending native login. The callback URL
    /// is validated against the listener that created it.
    async fn mcp_auth_callback(
        &self,
        _login_id: &str,
        _callback_url: &str,
    ) -> Result<Value, String> {
        Err("MCP OAuth sign-in is unavailable on this desk.".to_string())
    }

    /// Answers a secret-free OAuth status snapshot.
    async fn mcp_auth_status(&self, _server_id: &str) -> Result<Value, String> {
        Err("MCP OAuth sign-in is unavailable on this desk.".to_string())
    }

    /// Clears protected MCP OAuth registrations and tokens.
    fn mcp_secret_set(&self, _server_id: &str, _url: &str, _secret: &str) -> Result<(), String> {
        Err("This room keeps no MCP credentials.".to_string())
    }

    async fn mcp_auth_sign_out(&self, _server_id: &str) -> Result<(), String> {
        Err("MCP OAuth sign-out is unavailable on this desk.".to_string())
    }
}
