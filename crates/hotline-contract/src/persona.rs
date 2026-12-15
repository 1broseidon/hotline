//! Teammates: their pictures, reach, tool policies and ledger, web search, and the
//! draft the new-teammate form fills in.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use super::*;

// ---------------------------------------------------------------------------
// Avatars
// ---------------------------------------------------------------------------

/// A teammate's picture: a square PNG the desk keeps under
/// `avatars/<teammate>/<hash>.png`, named by the SHA-256 of its bytes, so a
/// picture is never rewritten and a window can cache it by hash for good.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct Avatar {
    /// Lowercase hex SHA-256 of the kept PNG.
    pub hash: String,
    pub by: AvatarBy,
    /// When the picture was set, as an ISO timestamp.
    pub updated_at: String,
    /// What the picture was drawn from, when it is a face the desk drew;
    /// absent for a picture from a file or an image provider, and on a
    /// record older than faces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recipe: Option<AvatarRecipe>,
    /// Other pictures of the same face, each kept beside it under the
    /// SHA-256 of its own PNG and read with `avatar.read` like the picture.
    /// Absent for a picture that is not a face from a style with poses, and
    /// on a record older than poses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub poses: Option<AvatarPoses>,
}

/// The poses a face drawn from a recipe is kept in besides itself, by hash.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct AvatarPoses {
    /// The same face with its eyes shut, at the same size, framing and
    /// ground: a window shows it for a moment, again and again, while the
    /// teammate is working, so the face blinks.
    pub shut: String,
}

/// Who chose the picture. A teammate does not replace one the person chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum AvatarBy {
    #[serde(rename = "self")]
    Own,
    Person,
}

/// A face drawn on the desk from one of DiceBear's styles: what the kept
/// PNG is a rendering of. Every part and colour is the one drawn, resolved
/// when it was made, so the face does not change when the crate's way of
/// filling them from the seed does; the seed still places the small offsets
/// some styles give a part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct AvatarRecipe {
    /// The DiceBear style's id, such as `sprouts` or `pixelbot`.
    pub style: String,
    /// Each of the style's parts by its name: the variant drawn, or `null`
    /// for one left out.
    #[ts(type = "Record<string, string | null>")]
    pub parts: std::collections::BTreeMap<String, Option<String>>,
    /// Each of the style's colour slots by its name, as `#rrggbb`.
    #[ts(type = "Record<string, string>")]
    pub colors: std::collections::BTreeMap<String, String>,
    pub seed: String,
    /// Who chose it: the desk, seeded at setup, or the teammate.
    pub made_by: FaceMaker,
}

/// Who put a face's recipe together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum FaceMaker {
    /// Seeded by the desk at setup.
    Desk,
    Teammate,
}

// ---------------------------------------------------------------------------
// Teammates
// ---------------------------------------------------------------------------

/// The colours a teammate's bubbles may take, by name: the faces' hues
/// (ui/src/ui/Avatar.tsx) but gold, whose tint sits beside the amber of a card
/// waiting on you. ui/src/tokens.css draws each as `--bubble-<name>`.
pub const BUBBLES: [&str; 6] = ["lime", "green", "teal", "blue", "violet", "pink"];

/// A Hotline teammate. Four axes make up an identity:
///   - Identity   : `goal`, materialised as AGENTS.md inside `cwd`
///   - Workspace  : `cwd`, passed to session/new
///   - Capability : `mcpPolicy`, resolved against the app's MCP servers
///   - Disposition: `modelId` / `modeId`, switchable mid-session
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct Persona {
    /// Set on a teammate who lives on a linked desktop: which one. Their id is
    /// node-qualified (`nodeId/personaId`) and every call about them rides the
    /// fleet wire to that desktop. Absent for teammates of this machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<PersonaNode>,
    pub id: String,
    pub name: String,
    pub goal: String,
    /// The teammate's picture. Absent means the initial on its hashed colour.
    /// A record written before pictures existed may still carry a `face`,
    /// which is read past and dropped the next time the record is written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<Avatar>,
    /// The team this teammate sits on — a label, not an entity. Teams are not
    /// agents and never speak: addressing one round-robins to the next
    /// available member, who routes it onward. Distinct labels ARE the teams;
    /// an empty label is the unteamed default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The colour of this teammate's bubbles, one of [`BUBBLES`] or `grey`
    /// by name. Absent is the teammate's own face hue, or grey for a gold
    /// face (decision-43); `grey` is grey by choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bubble: Option<String>,
    /// What the face setup draws for this teammate is seeded from, in place
    /// of its id: the seed `avatar.preview` showed before `persona.create`,
    /// so the teammate gets the face the person saw. Set only by a draft,
    /// never by `persona.update`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_seed: Option<String>,
    pub backend_id: String,
    pub cwd: String,
    /// Which directory `cwd` was when the person chose it: `<volume>:<inode>`,
    /// the volume named so it outlives a restart where the system keeps a
    /// name for it (macOS `uuid:<volume UUID>`; Linux `fsid:` on ext4,
    /// otherwise `dev:<st_dev>`; Windows the volume serial and file
    /// index; `crates/hotline-tools/src/identity.rs`). Set by the desk when `cwd` is
    /// set, or at a teammate's first start under workspace reach when the
    /// record has none and no confined teammate could have replaced the
    /// folder or one above it. A record in a form that does not outlive a
    /// restart (a 0.50 beta's `dev:ino`) is rewritten at a start that finds
    /// the same inode where no teammate could have put another directory.
    /// Under workspace reach every holder of the workspace compares the
    /// directory it actually opened with this and refuses another. Never
    /// taken from a client. Absent on a record whose folder is not made yet,
    /// or not bound yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_identity: Option<String>,
    /// How far Hotline Agent's tools reach. Absent means the working directory.
    /// It also governs any teammate's `desk_` tools on the other desks of
    /// its Space, whatever agent it runs on: absent or `workspace`, a
    /// folder of its own on each desk; `machine`, anywhere there. For a
    /// teammate on another agent that is all it does ("Whole machine on
    /// other desks"), its access here being its harness's mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach: Option<Reach>,
    /// Folders besides the workspace this teammate may read, and change where
    /// a grant is `writable`. Absent means none, including on every record
    /// from before the field: no older reach or mount is translated into a
    /// grant. Set only by the person through `persona.update` or
    /// `persona.create`, which check each path (see [`FolderGrant`]).
    /// Under workspace reach Hotline Agent's file tools and confined shell
    /// enforce it; Hotline's ACP file callbacks honour it for a harness; a
    /// computer mounts it; whole-machine reach makes it moot but keeps it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<FolderGrant>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode_id: Option<String>,
    /// The effort the teammate runs at, when its model offers one: Hotline
    /// Agent's, or a harness's effort picker, whatever that picker is called.
    /// Absent means the model's default. A harness that no longer offers it
    /// at the next start keeps its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort_id: Option<String>,
    /// The harness's other settings as the person chose them, by the
    /// harness's own config id: put back on each session that opens, and
    /// dropped by any that no longer offers the value. Effort is not here;
    /// it is `effortId`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[ts(as = "Option<std::collections::BTreeMap<String, String>>", optional)]
    pub config_choices: std::collections::BTreeMap<String, String>,
    /// The effort last chosen for each model this teammate has run on, by
    /// `backend/model`: what a switch back to that model lands on. Kept
    /// across moves between agents, since the key names the agent.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[ts(as = "Option<std::collections::BTreeMap<String, String>>", optional)]
    pub effort_by_model: std::collections::BTreeMap<String, String>,
    /// A configured fallback harness for a desk that cannot run this
    /// teammate's current one — the matching ladder's middle rung, between
    /// "exactly what it runs now" and the room's default. Absent means no
    /// preference beyond those.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub harness_override: Option<HarnessChoice>,
    /// A hop landed this teammate here and it has not been told yet. Machine-
    /// bound and consumed once: the first message after the move carries this
    /// ahead of the user's words, so the agent knows it changed machines and
    /// must verify its workspace instead of assuming old filesystem state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hop_notice: Option<String>,
    /// Which of the app's MCP servers this teammate is given.
    pub mcp_policy: McpPolicy,
    /// Which of the offered skills this teammate is given: the gateway's,
    /// and the person's own that are switched on. Built-ins are always on
    /// and not part of this. Absent means none, including for older records.
    #[serde(default)]
    pub skill_policy: SkillPolicy,
    /// Whether this teammate may create and receive its own persistent
    /// schedules. Operator-created jobs carry their own provenance and do not
    /// depend on this grant. Absent means off, including for older records.
    #[serde(default)]
    pub background_work: bool,
    /// Absent means inherit the desk's web search entirely.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_search_policy: Option<WebSearchPolicy>,
    /// This teammate's computer: a containerized desktop it drives through MCP
    /// tools. Deliberately not part of `mcpPolicy` — the computer is a
    /// per-teammate capability Hotline manages, not one of the app's
    /// user-configured servers. Absent means off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computer: Option<PersonaComputer>,
    /// The stored secrets this teammate is granted, by name (see
    /// [`SharedSecret`](crate::SharedSecret)): the teammate's, used by
    /// whichever shell and browser it has. The value never leaves the vault
    /// except on its way to that machine, which redacts it from what it
    /// answers the agent. Absent means none: a teammate nobody granted
    /// anything is handed nothing. A record from before secrets were the
    /// teammate's own kept them on its computer; [`Persona::from_record`]
    /// reads them from there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Vec<String>>,
    /// The same grants with how each is given: readable, or protected, and
    /// where. `secrets` is still written in step, for a client from before
    /// these; a name there with no entry here is a protected grant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_grants: Option<Vec<SecretGrant>>,
    /// The voice this teammate speaks in on a direct call, as picked from the
    /// desk's speaking model. It applies only while the desk still speaks
    /// with that provider and model; otherwise the desk's own voice is used.
    /// Absent means the desk's voice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<PersonaVoice>,
    /// The last durable ACP session for each backend this teammate has used.
    ///
    /// ACP session ids are opaque to the agent that issued them. Keeping one
    /// per backend lets a teammate switch harnesses and later return to either
    /// one without sending Cursor's id to Claude (or vice versa).
    pub session_checkpoints: Vec<SessionCheckpoint>,
    /// Legacy v1 field. Read once into `sessionCheckpoints`; no longer
    /// written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_session_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// When this teammate was archived, in milliseconds since the epoch;
    /// absent on a teammate who is not, and on every record from before the
    /// field. An archived teammate keeps its record, conversations, memory,
    /// files and grants, and is on no roster: its session is stopped and
    /// does not start, its jobs do not fire, colleagues cannot send it
    /// anything and it uses no computer, until `persona.restore`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<i64>,
}

/// `allowedSenders` as every client is served it on a teammate: `[]`,
/// always. The list it was is gone: who may hand a teammate work unasked is
/// the person's Always ([`AlwaysGrant`], on the roster row), never a list a
/// client reads or writes. The phone before 0.51 reads `.length` on the key
/// unguarded, so it is served empty until the phone's minimum version has
/// moved off it, which that phone shows as "None" with no Revoke row. Read
/// from a client or an old record, whatever it held is let go; no stored
/// record carries it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoSenders;

impl Serialize for NoSenders {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        serializer.serialize_seq(Some(0))?.end()
    }
}

impl<'de> Deserialize<'de> for NoSenders {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(deserializer)?;
        Ok(Self)
    }
}

/// A teammate as a client is served it: the record, and `allowedSenders`
/// empty ([`NoSenders`]).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Served<'a> {
    #[serde(flatten)]
    persona: &'a Persona,
    allowed_senders: NoSenders,
}

/// Serializes a teammate as a client is served it ([`Persona::served`]),
/// for a field that holds one.
pub fn serve_persona<S: serde::Serializer>(
    persona: &Persona,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    Served {
        persona,
        allowed_senders: NoSenders,
    }
    .serialize(serializer)
}

impl Persona {
    /// The teammate as a client is served it: the record with
    /// `allowedSenders: []` ([`NoSenders`]). What the room stores is the
    /// record alone.
    pub fn served(&self) -> serde_json::Value {
        serde_json::to_value(Served {
            persona: self,
            allowed_senders: NoSenders,
        })
        .expect("a teammate serializes as an object")
    }

    /// The teammate a room record holds. A record written before secrets
    /// were the teammate's own carries them as `computer.secrets`; they were
    /// always this teammate's grant, so they are read as its `secrets`, and
    /// the next write puts them there. A record that already says
    /// `secrets` keeps its own.
    pub fn from_record(record: &serde_json::Value) -> serde_json::Result<Self> {
        let mut persona = Self::deserialize(record)?;
        // A record written before Cursor became Grok Build, or by a client
        // that still says `cursor`, is a Grok Build teammate.
        if let Some((_, now)) = RENAMED_BACKENDS
            .iter()
            .find(|(was, _)| *was == persona.backend_id)
        {
            persona.backend_id = (*now).to_string();
        }
        if persona.secrets.is_none()
            && let Some(names) = record.pointer("/computer/secrets")
        {
            persona.secrets = Option::<Vec<String>>::deserialize(names)?;
        }
        Ok(persona)
    }

    /// Every grant this teammate holds: each name in `secrets`, with its
    /// entry in `secretGrants`, or protected and on its computer when it
    /// has none, as a login or passkey the desk ticked by itself does.
    pub fn grants(&self) -> Vec<SecretGrant> {
        let entries = self.secret_grants.as_deref().unwrap_or_default();
        self.secrets
            .iter()
            .flatten()
            .map(|name| {
                entries
                    .iter()
                    .find(|grant| grant.name == *name)
                    .cloned()
                    .unwrap_or_else(|| SecretGrant {
                        name: name.clone(),
                        readable: false,
                        on: None,
                    })
            })
            .collect()
    }
}

/// Backend ids that were renamed, `(was, is)`. Cursor became Grok Build on
/// 2026-11-30 and its CLI merged into Grok Build's; `hotline-store` rewrites
/// stored records once, and a record read before or after is read as the new
/// id here.
pub const RENAMED_BACKENDS: &[(&str, &str)] = &[("cursor", "grok-build")];

/// The linked desktop a teammate lives on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts")]
pub struct PersonaNode {
    pub id: String,
    pub name: String,
}

/// One backend's durable session id for one teammate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SessionCheckpoint {
    pub backend_id: String,
    pub session_id: String,
}

/// How far a teammate's tools reach. The one policy a teammate has, and it is
/// binary: the working directory is a wall, or the whole machine is open.
/// Neither asks; an agent is there to go and do things.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum Reach {
    #[default]
    Workspace,
    Machine,
}

/// One folder a teammate may reach besides its workspace.
///
/// The path is stored as it was checked when granted: absolute, an existing
/// directory, canonical (so no symlink in it points somewhere else), not the
/// workspace or inside it, not inside another granted folder, and not `/`,
/// the home directory or anything holding it, or Hotline's data directory
/// or anything holding it or inside it, another teammate's workspace there
/// included.
/// A folder that later stops being that same directory is left out when a
/// session opens it rather than followed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts")]
pub struct FolderGrant {
    pub path: String,
    /// Whether the teammate may create, change and delete files in it.
    /// Absent is false: a grant is read-only unless the person said more.
    #[serde(default)]
    pub writable: bool,
    /// Which directory it was when granted, in the form of
    /// [`Persona::cwd_identity`], set by the desk with the grant, or at the
    /// teammate's next start for an older grant no confined teammate could
    /// have replaced, and rewritten there as `cwd_identity` is. A folder
    /// that opens as another directory is left out. Never taken from a
    /// client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub identity: Option<String>,
}

/// Inherit everything, inherit nothing, or name what is inherited. `Some` is
/// read only in the `some` mode; the list is kept in the other two so that
/// toggling does not lose it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum PolicyMode {
    All,
    None,
    Some,
}

/// Which servers from the global MCP gateway a teammate gets.
///
/// New teammates get `none`: configuring a server does not grant its powers
/// to the roster. The operator grants selected servers with `some`, or every
/// current and future server with `all`. These grants are independent of reach;
/// a granted server retains its own permissions outside the shell sandbox.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct McpPolicy {
    pub mode: PolicyMode,
    pub server_ids: Vec<String>,
}

/// Which kind of agent produced a tool ledger.
///
/// `hotline` is Hotline Agent's stored backend id, not a second name: that agent
/// builds its own tool array, so a verified row is a fact. An ACP backend is
/// handed descriptors and does not report what it loaded, so its honest
/// state is declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum AgentKind {
    Hotline,
    Acp,
}

/// Where one of a teammate's tools came from.
///
/// Coarse on purpose: this names the mechanism that supplies the tool,
/// because that is what decides how an absence is fixed. `origin` beside it
/// names the particular supplier — an MCP server's id, `hotline`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum ToolSourceKind {
    Builtin,
    Mcp,
}

/// How sure Hotline is about one tool.
///
/// `verified` — Hotline watched the agent take it: it built the tool array
/// itself. `declared` — Hotline handed it over and cannot see what happened
/// next. `absent` — it is not there, and `reason` says why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum ToolState {
    Verified,
    Declared,
    Absent,
}

/// One line of a teammate's tool ledger.
///
/// `reason` is required in every state, and that is the whole design. Tools
/// vanishing silently is the worst failure this project has shipped, and
/// every one of those bugs was an absence with an optional explanation
/// nobody filled in. A field that cannot be omitted cannot be forgotten.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts")]
pub struct ToolLedgerRow {
    pub name: String,
    pub source: ToolSourceKind,
    /// The particular supplier, named: a server id, or `hotline`.
    pub origin: String,
    pub state: ToolState,
    /// Why this tool is in this state. Never empty.
    pub reason: String,
    /// When Hotline last observed it.
    pub at: i64,
}

/// Everything Hotline knows about one teammate's tools, and how it knows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct TeammateToolLedger {
    pub persona_id: String,
    pub agent_kind: AgentKind,
    pub backend_id: String,
    /// When the session that produced this ledger started.
    pub at: i64,
    pub rows: Vec<ToolLedgerRow>,
}

/// Which of the desk's web search a teammate gets — the same
/// inherit/override question `McpPolicy` answers for servers. Absent on the
/// teammate means `all`: inherit whatever the app's Tools pane has on. `some`
/// intersects with the app's choices — a provider the desk switched off stays
/// off for everyone.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
#[ts(export, export_to = "contract.ts")]
pub struct WebSearchPolicy {
    pub mode: PolicyMode,
    pub providers: Vec<WebSearchProvider>,
}

impl<'de> Deserialize<'de> for WebSearchPolicy {
    /// Reads the providers it knows. One this build does not have is left out
    /// rather than taking the whole teammate with it.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            mode: PolicyMode,
            providers: Vec<Value>,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(Self {
            mode: raw.mode,
            providers: raw
                .providers
                .into_iter()
                .filter_map(|value| serde_json::from_value(value).ok())
                .collect(),
        })
    }
}

/// The providers web search has. The four hosted ones are on until the desk
/// switches one off, and the chain tries them Parallel, Exa, Keenable,
/// Firecrawl before any key promotes one. SearXNG is the person's own
/// instance: off until the desk switches it on, and never searched without
/// the instance's URL. A record may name one this build does not have; it is
/// left out on read rather than taking the whole teammate with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum WebSearchProvider {
    Parallel,
    Exa,
    Firecrawl,
    Keenable,
    Searxng,
}

/// One provider as the Tools pane shows it: whether the desk has it on, and
/// whether a key is saved for it. Never the key. A provider the person runs
/// themselves (SearXNG) also says it takes an instance URL, and the URL the
/// desk holds, which carries no credentials.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct WebSearchProviderStatus {
    pub provider: WebSearchProvider,
    pub name: String,
    pub enabled: bool,
    pub has_key: bool,
    /// Whether this provider is reached at a URL the person sets. Absent is
    /// false: a hosted provider.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub takes_url: bool,
    /// The instance URL, when one is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// What `websearch.status` answers: the providers in the order a search with
/// no keys tries them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct WebSearchStatus {
    pub providers: Vec<WebSearchProviderStatus>,
}

/// One harness, optionally pinned to a model — how the matching ladder names
/// what runs a teammate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct HarnessChoice {
    pub backend_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
}

/// What the new-teammate form fills in. Everything but the name has a default
/// the store supplies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct PersonaDraft {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    /// Initial roster section. Empty and omitted both mean the default team.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach: Option<Reach>,
    /// Extra folders from the start, checked as `persona.update` checks
    /// them. Absent or empty is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<FolderGrant>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computer: Option<PersonaComputer>,
    /// Whether the teammate may keep its own schedules from the start. Absent
    /// is off, as on the pane.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_work: Option<bool>,
    /// The seed of the face `avatar.preview` showed: the teammate's face is
    /// drawn from it, in its bubble colour, rather than from its id. Up to 64
    /// letters, digits, `-` and `_`. Absent is the id, as before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_seed: Option<String>,
}

// ---------------------------------------------------------------------------
// Always: the person's standing consent to hand a teammate work
// ---------------------------------------------------------------------------

/// One sender's Always for a receiver, as the receiver's roster row lists
/// it: who may hand it work without the person's card, the footings that
/// covers, and whether the receiver stands on one of them now. A footing is
/// where the receiver stands: its agent's id, or `hotline` and
/// `hotline+machine` for Hotline Agent with Whole machine off and on. Taken
/// away only by `collaboration.revoke`, or by deleting either teammate or
/// unlinking the sender's desk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct AlwaysGrant {
    /// The sender's id: a teammate of this desk, or of a linked desk by its
    /// qualified id.
    pub from: String,
    /// The receiver's footings the person said Always on, oldest first.
    pub footings: Vec<String>,
    /// The receiver stands on one of `footings` now, so the sender hands it
    /// work unasked. False is a suspended Always: the next request asks once.
    pub in_force: bool,
}

/// What a teammate's access grew by, in a change the person made in its
/// settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum AccessGrowth {
    Workspace,
    Folder,
    Computer,
    Secret,
    McpServer,
}

/// A change that grew what a teammate reaches while senders hand it work
/// under an Always in force: the person is told in one line who those
/// senders are, since that work now reaches what was added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct AlwaysTold {
    /// The senders' ids, as the receiver's `always` lists them.
    pub senders: Vec<String>,
    pub grew: AccessGrowth,
}

/// `persona.update`'s answer: the record as written, and what the person is
/// told of it when it grew access that senders' standing Always now reaches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct PersonaSaved {
    #[serde(flatten)]
    pub persona: Persona,
    /// `[]`, always ([`NoSenders`]).
    #[serde(default)]
    #[ts(type = "[]")]
    pub allowed_senders: NoSenders,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub told: Option<AlwaysTold>,
}
