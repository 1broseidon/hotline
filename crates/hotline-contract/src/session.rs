//! Sessions, their configuration and the model catalog; the backends a
//! teammate can run on; skills.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::*;

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

/// Capabilities and options a live session reported, used to drive the UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct SessionInfo {
    pub persona_id: String,
    pub state: SessionState,
    /// The agent the live session runs on; absent while none is up. While
    /// a move to another agent is on its way the record already names the
    /// new one, and this one's models, modes and settings are not its.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
    /// Whether Hotline's transcript is showing history the agent no longer
    /// remembers.
    pub context_restored: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restore_note: Option<String>,
    pub models: Vec<ConfigChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_label: Option<String>,
    pub modes: Vec<ConfigChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_mode_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode_label: Option<String>,
    /// Select config options that are not the model or mode picker (e.g.
    /// Claude effort).
    pub configs: Vec<SessionConfig>,
    pub slash_commands: Vec<SlashCommand>,
    pub capabilities: SessionCapabilities,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The turn in flight is open only for subagents it started: the agent
    /// has said its reply and is doing nothing else, so the turn reads as
    /// done while they work. Only ever set while `state` is `thinking`.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub awaiting_subagents: bool,
    /// The desk can hide activity for a main conversation started only to
    /// hear the inbox. This does not change whether the session is busy.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub quiet_inbox: bool,
    /// Commands the teammate left running past the turns that started them:
    /// a server, a watcher. They do not change `state`: a teammate with a
    /// server up and nothing to do reads idle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<SessionProcess>>", optional)]
    pub processes: Vec<SessionProcess>,
    /// How much of the account's plan is used, as the agent last reported
    /// it after a reply. Absent until it reports, and for an agent that never
    /// does; a reading is as of `at`, not live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plan_usage: Option<PlanUsage>,
    /// The teammate's desk browser, once it has opened a page this run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub browser: Option<BrowserView>,
    /// A move to another agent on its way, or the last one that did not
    /// land, for the switcher's row. Held by the running desk only: a desk
    /// that restarts mid-switch has the record it wrote, and nothing here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_switch: Option<AgentSwitch>,
}

/// A teammate's move to another agent (`session.set_backend`), as the
/// switcher shows it on that agent's row: on its way, or why it did not
/// land. A turn in progress is stopped first, as the person's Stop stops
/// it. A start that fails puts the teammate back on the agent, model and
/// effort it ran on before, so a failed switch is said here and not by
/// moving the tick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct AgentSwitch {
    /// The agent being moved to.
    pub backend_id: String,
    /// Why it did not land: a failure kind of the desk's
    /// (`startup`, `agent_auth`, `no_provider`, ...) or a refusal before
    /// anything changed (`not_ready`, `no_agent`). Absent while on its way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// The desk's own words for it, for the row's tooltip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}

/// Who is driving a teammate's desk browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum BrowserPhase {
    /// The teammate, or nobody since it last did.
    Teammate,
    /// The person took it over; the teammate's acts wait for Hand back.
    Person,
}

/// Where a teammate's desk browser is, for the PIP and the phone: the page,
/// who drives it, and when it last moved. Its picture is `browser.snapshot`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct BrowserView {
    pub phase: BrowserPhase,
    pub url: String,
    pub title: String,
    /// When the teammate last loaded or acted on a page, in milliseconds.
    pub active_at: i64,
    /// When the snapshot `browser.snapshot` answers was taken; absent before
    /// the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub snapshot_at: Option<i64>,
    /// What the browser waits on the person for, in a few words
    /// ("Certificate expired"): the PIP marks it and stays up until it
    /// clears. Absent while nothing does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub needs: Option<String>,
    /// The size the teammate set its page to (`viewport`), when not the
    /// desk's own: the PIP takes its shape and names it (Phone, Tablet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub viewport: Option<Viewport>,
}

/// A page's size in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts")]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
}

/// A teammate's desk browser as a picture: a JPEG of the visible page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct BrowserSnapshot {
    /// Base64 JPEG.
    pub jpeg: String,
    pub at: i64,
    pub url: String,
    pub title: String,
    /// The visible page's size in CSS pixels, which the picture shows
    /// scaled and a `browser.input` point is given in. Absent when the
    /// browser could not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub size: Option<Viewport>,
}

/// The person's own input to a teammate's desk browser from a seat away
/// from the desk (`browser.input`), while they have taken it over. A point
/// is in the visible page's CSS pixels from its top left: the snapshot's
/// `size` maps its picture onto them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export, export_to = "contract.ts")]
pub enum BrowserInput {
    /// A click where the person tapped, as the platform's own mouse event.
    Tap { x: f64, y: f64 },
    /// Scrolls by `dx` and `dy` CSS pixels (down and right when positive):
    /// what scrolls under `x`, `y` when given, else the page.
    Scroll {
        dx: f64,
        dy: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        x: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        y: Option<f64>,
    },
    /// Types `text` where the focus is, as if it were typed there.
    Text { text: String },
    /// One key, by name (`Enter`, `Backspace`, `Tab`, `Shift+Tab`,
    /// `Escape`, `Delete`, `Space`, `ArrowUp`, `ArrowDown`, `ArrowLeft`,
    /// `ArrowRight`, `Home`, `End`, `PageUp`, `PageDown`) or one character.
    Key { key: String },
}

/// A move through a teammate's desk browser's history, or the same page
/// again (`browser.step`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum BrowserStep {
    Back,
    Forward,
    Reload,
}

/// An account's plan limits as its agent reported them: one line per window
/// (the 5-hour limit, the weekly one, a model's own), each with how much of
/// it is used and when it resets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct PlanUsage {
    pub windows: Vec<PlanWindow>,
    /// When the agent last reported, in milliseconds since the epoch.
    pub at: i64,
    /// The plan's name, as the agent's account says it: "Max", "Pro",
    /// "ChatGPT Pro". Absent when the reading did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plan: Option<String>,
    /// How many banked resets the account holds (Codex's reset credits),
    /// when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub banked: Option<u32>,
    /// When the first of those resets expires, in milliseconds since the
    /// epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub banked_expires_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct PlanWindow {
    /// The agent's name for the window: `five_hour`, `seven_day`,
    /// `seven_day_opus`, `seven_day_sonnet`, a model's own
    /// `seven_day_<model>`, `monthly`; Claude Code's
    /// `seven_day_overage_included` (a model's own allowance, kept under that
    /// model's window once the plan has one) and `overage` (extra usage);
    /// or a kind the desk does not know yet.
    pub kind: String,
    /// How much of it is used, 0 to 100, when the agent said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
    /// When it resets, in milliseconds since the epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<i64>,
    /// How long the window is, in minutes: 300 for the 5-hour one, 10080
    /// for a week. With `resets_at` it says how far into the window now is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<i64>,
    /// What to call the window when its kind does not say it: a model's
    /// own weekly window, "Weekly · Fable".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether the account may use it: allowed, nearing the limit, or limited.
    pub status: PlanStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "contract.ts")]
pub enum PlanStatus {
    Allowed,
    Warning,
    Limited,
}

/// One command a session holds running, as the desk's chip shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SessionProcess {
    /// The job id the teammate knows it by, and `process.stop` takes.
    pub id: String,
    /// The command's first line, clipped.
    pub title: String,
    /// Milliseconds since the epoch.
    pub started_at: i64,
    pub state: ProcessState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum ProcessState {
    Running,
    /// Asked to stop, and not yet gone.
    Stopping,
}

/// What `process.output` answers: the whole command, and the latest of what
/// it has written, stdout and stderr together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct ProcessOutput {
    pub command: String,
    pub tail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SessionState {
    Idle,
    Starting,
    Ready,
    Thinking,
    Error,
    Stopped,
}

/// One picker the agent offers beyond the model and the mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SessionConfigCategory {
    /// A model's reasoning or thought level.
    Effort,
    /// Fast mode, on or off: the model served faster, for more of the plan
    /// or of paid usage, on the models that offer it.
    Fast,
    /// How much context the model may hold (Cursor's 300K or 1M).
    Context,
}

/// The idle effort picker's reply for one catalogue model: the levels it
/// offers and the one a teammate with none stored runs at, so the strip
/// shows before a session what the session will do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct EffortChoices {
    pub choices: Vec<ConfigChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_id: Option<String>,
}

/// One picker the agent offers beyond the model and the mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct SessionConfig {
    pub id: String,
    pub name: String,
    /// The small set of generic selectors Hotline may place in the conversation
    /// header. Unknown ACP selectors stay out of the UI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<SessionConfigCategory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_id: Option<String>,
    pub options: Vec<ConfigChoice>,
    /// Why the agent cannot turn this on now, in its words, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What the agent behind a session can be asked to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SessionCapabilities {
    /// The driver admits operator input during its active conversation.
    #[serde(default)]
    pub active_input: bool,
    pub load_session: bool,
    pub resume: bool,
    pub fork: bool,
    pub mcp_http: bool,
    pub image: bool,
    /// The harness takes ACP's `additionalDirectories`, so a teammate's extra
    /// folders are handed to it when a session opens. False means the
    /// harness was not told of them; its own reach is still its own.
    #[serde(default)]
    pub additional_directories: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct ConfigChoice {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Picker section header: the name of the provider serving this choice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The account serving this choice, for a Hotline Agent model. A
    /// provider with two or more accounts offers its models once per
    /// account, each id naming its account (`provider#account/model`); with
    /// one, the id is the plain `provider/model` it always was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<ChoiceAccount>,
    /// A harness model's own effort levels, as its harness lists them out
    /// of band or its session reports them for the model in use, so a
    /// model not in use can be chosen with its effort. Absent where the
    /// levels are not known here, and for anything that is not a model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<ConfigChoice>>,
    /// The level of `efforts` a session on this model starts at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// Whether a harness model can run in fast mode, as its harness lists
    /// it out of band. Absent where that is not known here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast: Option<bool>,
    /// The speeds a model runs at, as the Fast row a session on it would
    /// offer them, by the desk's ids: Standard (`off`) first, then Fast
    /// (`on`) and Ultrafast (`ultrafast`) where the model has them, each
    /// with its name. So a model at rest shows the row its session would:
    /// Fast alone is a switch, Fast and Ultrafast a choice of speeds. Only
    /// speeds the model's agent can be told are listed. Absent for a model
    /// with no speed beyond Standard, and where that is not known here;
    /// `fast` still says whether it has one, for a client that knows only
    /// the switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speeds: Option<Vec<ConfigChoice>>,
}

/// Which of the person's accounts serves a model choice: a credential, by
/// its id and the name the person gave it. Never anything secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct ChoiceAccount {
    pub id: String,
    pub label: String,
    pub kind: crate::credentials::CredentialKind,
    /// Another account of the same provider is connected too, so the picker
    /// names this one ("Anthropic · Work") rather than the provider alone.
    pub shared: bool,
}

/// One model in a provider's catalogue, as the filter panel lists them.
///
/// `id` is the catalogue key (bare, so OpenRouter keeps its own slash).
/// `enabled` is the room's `enabledModels` filter: every model is enabled
/// when that provider is absent from the setting. A subscription with an
/// account list omits models the account cannot run, so they never appear
/// here to be flagged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    pub release_date: String,
    pub enabled: bool,
    pub manual: bool,
    /// An exact provider/model match exists in the bundled metadata.
    pub metadata_known: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<ModelCost>,
}

/// Dollars per million tokens, when exact catalogue metadata has a price.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct ModelCost {
    pub input: f64,
    pub output: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct SlashCommand {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

// ---------------------------------------------------------------------------
// Backends
// ---------------------------------------------------------------------------

/// One agent harness as the new-teammate sheet offers it: Hotline Agent, or an
/// ACP harness the registry knows. `unavailable` is absent when this machine
/// can start it and a sentence naming what is missing when it cannot.
/// `models` is the list it last reported on this desk, from a teammate's
/// session or the daily look; absent until it has reported one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct BackendChoice {
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<ConfigChoice>>,
    /// Permission modes this agent last offered here, for the owner to
    /// choose before a first teammate runs. No current grant is implied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<Vec<ConfigChoice>>,
    /// The agent last asked to be signed in before it would open a session:
    /// new on this desk, or its sign-in expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<bool>,
    /// Installed and never looked at on this desk, and being looked at now:
    /// whether it wants a sign-in first is not known yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checking: Option<bool>,
    /// The agent's own program is on this computer, as opposed to one the
    /// catalogue would fetch at its first start. True even while something
    /// else it needs is missing, which `unavailable` says. Absent for one
    /// that is not installed, and from older desks, which a client reads as
    /// not saying.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<bool>,
    /// The agent's own site, else its repository, for a link beside its
    /// name: an `https` address to a named host, checked by the desk, which
    /// the window opens in the person's browser. Absent when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// What a harness offered the last time a session of it opened on this
/// desk, or the daily look asked it: its models, modes and effort pickers,
/// each with the value it opened on. The desk keeps one per agent, so a
/// teammate that is not running offers the same choices its next session
/// will, with its own as the current ones.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct BackendOffer {
    #[serde(default)]
    pub models: Vec<ConfigChoice>,
    /// The model a session opens on before anyone chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_label: Option<String>,
    #[serde(default)]
    pub modes: Vec<ConfigChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_mode_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode_label: Option<String>,
    /// Each with the value a session opens on as `currentId`.
    #[serde(default)]
    pub configs: Vec<SessionConfig>,
}

impl BackendOffer {
    /// Nothing to choose from: no models, modes or settings.
    pub fn is_empty(&self) -> bool {
        self.models.is_empty() && self.modes.is_empty() && self.configs.is_empty()
    }
}

/// Where a fresh room stands on its way to a first turn, as the welcome
/// pane reads it. Derived from what the room already knows — its credentials,
/// the harnesses this machine can start, its default backend and its roster,
/// tombstones included — never from a stored "seen" flag: the pane is on
/// screen exactly while no teammate has ever been made here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct Welcome {
    /// The providers with a live credential, by name. A revoked one is not
    /// a way to run anything.
    pub providers: Vec<String>,
    /// The ACP harnesses this machine can start right now, Hotline Agent aside.
    pub harnesses: Vec<BackendChoice>,
    /// The room's default backend, which the first teammate form lands on.
    pub default_backend_id: String,
    /// Step one is done: a teammate could run, on a provider or on a harness
    /// that is the room's default.
    pub can_run: bool,
    /// How many teammates the room has. Past zero the pane is gone.
    pub teammates: usize,
    /// A teammate has been made in this room, whether or not one is left.
    /// A room that is set up and empty opens on New teammate, not on the
    /// welcome: it has been through setup once already.
    pub set_up: bool,
}

// ---------------------------------------------------------------------------
// Skills
// ---------------------------------------------------------------------------

/// Where a skill came from. `builtin` is bundled with Hotline and always on;
/// `gateway` is the operator's folder in the data directory, granted per
/// teammate; `home` is the person's own folder, `~/.agents/skills` unless
/// the room's `skillsHome` says otherwise, the standard place other agents
/// read too, whose entries are offered to teammates by switch and read from
/// where they are; `workspace` is the teammate's own `.agents/skills`,
/// written by the person or the teammate; `computer` is the guide the
/// running computer serves, at its release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SkillSource {
    Builtin,
    Gateway,
    Home,
    Workspace,
    Computer,
}

/// Which of the offered skills — the gateway's, and the person's own that
/// are switched on — a teammate gets, the way [`McpPolicy`] says which
/// servers: `none` for a new teammate, `some` by name, or `all` including
/// skills offered later. Built-in skills are not governed here; they are
/// always in the workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SkillPolicy {
    pub mode: PolicyMode,
    pub names: Vec<String>,
}

impl Default for SkillPolicy {
    fn default() -> Self {
        SkillPolicy {
            mode: PolicyMode::None,
            names: Vec::new(),
        }
    }
}

/// One skill as the catalog lists it. `invalid` is absent when the folder is
/// a skill and a sentence saying what is wrong when it is not; an invalid
/// entry is listed so the person can fix it, never silently skipped. `path`
/// is where the folder is: inside the workspace for what a teammate sees,
/// on disk for the gateway and the person's own folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct SkillEntry {
    pub source: SkillSource,
    pub name: String,
    pub description: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invalid: Option<String>,
    /// Whether a `home` entry is offered to teammates. Only a `home` entry
    /// has it: the gateway offers everything valid in it, and the rest are
    /// not the person's to offer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offered: Option<bool>,
    /// The release a computer's guide came from. Only a `computer` entry has
    /// one: the desk's own skills are the desk's version, a gateway folder is
    /// whatever the person put there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}
