//! A teammate's computer: its runtime and status, the host's browsers and
//! cookies, shared secrets, passkeys, and the image releases.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A teammate's computer settings.
///
/// Only what the user decides lives here. Everything Hotline derives — the bearer
/// token, container state, last activity — is process state, not config.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct PersonaComputer {
    pub enabled: bool,
    /// The placement record for a Space computer. This marker survives
    /// restores so a missing assignment can never cause a local start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<String>,
    /// Image override. Defaults to the app's version-pinned image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Memory limit for the container as the runtime spells it — `"2g"`,
    /// `"8g"`, `"512m"`. Absent is 4g. Larger builds can request more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    /// CPU limit in cores. Absent leaves the runtime unlimited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Process limit for the container; threads count. Absent is 1024, zero
    /// is unlimited. A parallel build needs more than the default allows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pids: Option<u32>,
    /// Host folders bound into the desktop besides the workspace, so a
    /// teammate can read a checkout it has to test without cloning it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mounts: Option<Vec<ComputerMount>>,
}

/// One host folder bound into a teammate's computer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct ComputerMount {
    /// Absolute host path; `~` expands to the home directory.
    pub host: String,
    /// Absolute path inside the container. `/home/agent/workspace`,
    /// `/home/agent/src` and `/nix` are Hotline's and cannot be taken.
    pub path: String,
    /// Bound read-only. The default: a teammate tests a checkout, it does
    /// not edit it in place.
    #[serde(default)]
    pub readonly: bool,
}

/// The container CLI Hotline will shell out to. `"container"` is Apple's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum ComputerRuntime {
    Docker,
    Podman,
    Container,
}

/// The resources available to a teammate's computer. Runtime limits take
/// precedence over host resources; the source makes fallback explicit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct ComputerCapacity {
    pub runtime: Option<ComputerRuntime>,
    pub cpus: u32,
    #[ts(type = "number")]
    pub memory_bytes: u64,
    pub source: ComputerCapacitySource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum ComputerCapacitySource {
    Runtime,
    Host,
    Default,
}

/// What probing one runtime found, for the window's settings: a state the
/// window can name in two words, and, when the runtime said something on
/// its way to that state, its words kept apart for whoever wants them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct RuntimeReport {
    pub runtime: ComputerRuntime,
    pub state: RuntimeState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub rootless: bool,
}

/// How a probe of a container runtime ended. `Ready` is the only state a
/// computer can start on; the rest are the two words the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "contract.ts")]
pub enum RuntimeState {
    Ready,
    NotInstalled,
    NotRunning,
    NotResponding,
    Failed,
    Unsupported,
}

impl RuntimeState {
    pub fn ready(self) -> bool {
        self == Self::Ready
    }
}

/// Whether a teammate's computer container is up, stopped, or gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum ComputerState {
    Running,
    Stopped,
    Absent,
}

/// A peek at one teammate's computer. `url` and `viewer` are only present
/// while it is running — a drawer that asks must not be what spins it up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct ComputerStatus {
    pub state: ComputerState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The web desktop, `http://127.0.0.1:<host port for 8787>/#<token>`:
    /// the viewer page the computer serves, with its bearer in the fragment.
    /// For a Space computer on another desk it is the window's own page,
    /// `computer.html#desk=local&persona=<id>`, which holds no bearer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewer: Option<String>,
    /// The release the running computer reported with its guide. Absent
    /// until it has, and for an image too old to say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// The release this teammate's computer would be created on now, when
    /// that differs from the one running: the pane's offer to update.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available: Option<String>,
    /// Why the update the person last pressed did not land, until they try
    /// again. Said in the pane that offered it, never in the conversation.
    #[serde(
        rename = "updateFailed",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub update_failed: Option<String>,
    /// The running computer was made with other memory or CPU limits than
    /// the teammate has now, which only a restart makes it take.
    #[serde(
        rename = "limitsChanged",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    #[ts(as = "Option<bool>", optional)]
    pub limits_changed: bool,
    /// What the computer, running or stopped, proved at its last handing
    /// over about running jobs apart from the values it holds. Absent until
    /// it has been handed its set since this desk started or it was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection: Option<ComputerProtection>,
    /// The granted names a protected computer said, at that handing over,
    /// it holds but cannot keep from its programs: a login or passkey for a
    /// site on the computer itself, a key used with an "Other" service. The
    /// pane labels them readable as it labels what the desk knows to be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub readable: Vec<String>,
    /// After a computer's first split boot, while the person has not yet
    /// said what becomes of the snapshots from before it: the one choice
    /// the pane's upgrade notice offers. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migration: Option<ComputerMigration>,
}

/// What a computer's move to split mode left for the person to decide:
/// the snapshots taken before it, which may hold the old sign-ins and are
/// not restored until they are cleaned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct ComputerMigration {
    pub snapshots: Vec<MigrationSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct MigrationSnapshot {
    pub name: String,
    #[ts(type = "number")]
    pub bytes: u64,
}

/// What becomes of the snapshots from before split mode: cleaned of the
/// old sign-ins, deleted, or kept as they are, unrestorable, for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SnapshotAnswer {
    Clean,
    Delete,
    Keep,
}

/// A browser found on the host, offered to the operator as a source of
/// cookies for a teammate's computer. Discovery reads only what names a
/// profile; no cookie store is opened until the operator asks for a preview,
/// and no value ever crosses the wire — only these names and, later, the
/// per-site counts in [`CookieSite`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct HostBrowser {
    /// The stable id the operator's choice names back to the desk, e.g.
    /// `chrome`, `brave`, `chromium-snap`, `firefox`.
    pub id: String,
    pub name: String,
    /// `chromium` or `firefox`: which family, so the desk knows to read it
    /// over the debugging protocol or straight from its cookie file. The UI
    /// does not branch on it; it is there for the preview copy.
    pub family: String,
    pub profiles: Vec<BrowserProfile>,
    /// The browser is installed and has a profile folder, but the host
    /// refused to let the desk read it (macOS keeps other apps' data from an
    /// app without Full Disk Access). It is listed with no profiles so the
    /// window can say what to allow, rather than leaving it out as if absent.
    #[serde(default)]
    pub blocked: bool,
    /// The desk's explanation and remedy, naming the app whose access must
    /// change (including the bare binary when running a development build).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
}

/// One profile within a host browser. Only profiles that have a cookie store
/// on disk are listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct BrowserProfile {
    /// The on-disk directory (Chromium) or the `profiles.ini` path (Firefox);
    /// the id the operator's choice names back.
    pub id: String,
    /// What the browser shows the profile as, e.g. "Personal", "default".
    pub name: String,
}

/// One site the operator can choose to bring over, and how many cookies it
/// holds. A preview is domains and counts only, never a value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct CookieSite {
    pub domain: String,
    pub cookies: u32,
}

/// One browser profile's cookies brought over to a teammate's computer, as
/// the pane lists it afterwards: which browser and profile they came from,
/// when, and the sites, so the person can see what the computer's browser
/// is signed in to and take any of it back. Domains and counts only; no
/// cookie value is ever kept on the desk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieImport {
    pub browser_id: String,
    pub browser_name: String,
    pub profile_id: String,
    pub profile_name: String,
    /// Unix milliseconds of the latest import from this browser and profile.
    pub imported_at: i64,
    pub sites: Vec<CookieSite>,
}

/// What a stored secret is, which says where a granted computer puts it: a
/// variable into the environment of every job; a login typed into a sign-in
/// form on one of its own sites; a passkey into the browser's authenticator,
/// where it signs in by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SharedSecretKind {
    Variable,
    Login,
    Passkey,
}

/// Whether a login or passkey may be used without the person's answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SecretUse {
    #[default]
    Auto,
    Ask,
}

impl From<bool> for SecretUse {
    fn from(ask: bool) -> Self {
        if ask { Self::Ask } else { Self::Auto }
    }
}

/// One use of a login or passkey an Ask-me card is about: what it does,
/// where, and for which account. The answer covers this operation only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct SecretOperation {
    pub kind: SecretOperationKind,
    pub origin: String,
    #[serde(default)]
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rp_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SecretOperationKind {
    Signin,
    Passkey,
    /// Not a use to approve: the computer's own sign-in step could not
    /// finish, and the person finishes it on the site's screen.
    Finish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SecretUseAnswer {
    Approve,
    Allow,
    Deny,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SecretUseStatus {
    Pending,
    Approved,
    Allowed,
    Denied,
    Expired,
}

/// A secret the operator stored for teammates to use, kept in the OS
/// credential store under a name spelled like an environment variable. This
/// is all the window ever sees of one — the value is written once and never
/// answered back; what is listed beside the name is identity, not a secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct SharedSecret {
    /// `[A-Z][A-Z0-9_]*`, not Hotline's own `HOTLINE_*` and not the shell's.
    pub name: String,
    /// When the value was last stored or replaced, ms since the epoch.
    pub updated_at: i64,
    pub kind: SharedSecretKind,
    /// Missing on older records means automatic.
    #[serde(default)]
    pub r#use: SecretUse,
    /// A login's sites: the origins its fields are typed on, and no other.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sites: Option<Vec<String>>,
    /// A login's username.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Whether a login carries a TOTP seed, so `NAME.code` is a code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totp: Option<bool>,
    /// A passkey's site, as a relying party id: `github.com`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rp_id: Option<String>,
    /// The account name the site gave a passkey, when it gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    /// A variable's "Used with": the service a key is sent to, which a
    /// protected computer adds it for and nowhere else. Absent on a plain
    /// variable, which can only be granted as readable. (`use` on this
    /// record is already a login's or passkey's Automatic or Ask me.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_with: Option<VariableUse>,
}

/// Where a key goes and how it rides, as the person's "Used with" choice
/// resolves through `services.json`: the HTTPS origins it is added for, the
/// header it goes in, the schemes that header may carry it under, and the
/// paths at those origins it is never added for. This is the `use` a
/// protected computer is handed beside the value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct VariableUse {
    /// The `services.json` entry chosen, by id. The rest is read from that
    /// entry each time the key is listed or handed on, never from what was
    /// kept when it was stored. None on a record from before ids were kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    pub origins: Vec<String>,
    pub header: String,
    /// Empty: the header's whole value is the key, as Anthropic's `x-api-key`.
    pub schemes: Vec<String>,
    /// Paths a request with the key is refused on: the service's known
    /// key-minting routes. `*` stands for one path segment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub refuse: Vec<String>,
}

/// One entry of `services.json`: a service a key can be used with, the key
/// prefixes that suggest it, and what its "Used with" resolves to. `other`
/// has no origins of its own; the person names the host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SecretService {
    pub id: String,
    pub name: String,
    pub prefixes: Vec<String>,
    pub origins: Vec<String>,
    pub header: String,
    pub schemes: Vec<String>,
    pub refuse: Vec<String>,
}

/// The person's "Used with" choice for a key: a service's id, and for
/// `other` the host they named.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct UsedWith {
    pub service: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

/// One stored secret granted to a teammate, by name. `readable` is today's
/// grant, said plainly: the teammate's programs can read the value. Without
/// it the secret is protected, and goes only where it can stay unread: a
/// computer that proved it keeps values from its jobs, or a confined desk
/// shell's key proxy. `on` absent is its computer alone: a grant reaches the
/// desk shell only when it names it, so no grant made before the desk
/// shell took secrets lands there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct SecretGrant {
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub readable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Vec<GrantPlace>>,
}

impl SecretGrant {
    /// Whether the grant reaches `place`.
    pub fn reaches(&self, place: GrantPlace) -> bool {
        match &self.on {
            None => place == GrantPlace::Computer,
            Some(on) => on.contains(&place),
        }
    }
}

/// A place a teammate's grant can reach: its computer, or the shell it has
/// on the desk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum GrantPlace {
    Computer,
    Desk,
}

/// What a computer proved about running its jobs apart from the values it
/// holds: `protected`, it runs them as another user than its broker, and
/// takes every grant, keys as stand-ins; `legacy`, it does not, and holds
/// readable variables, logins and passkeys where its programs can read
/// them; `needsUpdate`, the same, and keys granted to it wait on the desk
/// until it is updated, or, on a release that splits whose boot's key this
/// desk does not hold, until it is restarted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum ComputerProtection {
    Protected,
    NeedsUpdate,
    Legacy,
}

/// Where the making of a passkey stands. `armed` is the ten minutes in
/// which the teammate's computer may make one for the site; `asked` is the
/// site's request, parked in the browser until the person answers the card
/// on the teammate's tape; `approved` is the moment between that answer and
/// the browser making it; `stored` is answered once, when the computer made
/// it and the desk has stored it and ticked it for that teammate; `idle` is
/// no arming, or one that ran out, or one a denial ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum PasskeyRegistrationState {
    Idle,
    Armed,
    Asked,
    Approved,
    Stored,
}

/// What a site asked for when it called for a passkey under an arming: the
/// site, the origin the page is on, and the account the passkey would be
/// for, as the computer read them off the request. What the card shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct PasskeyAsk {
    /// The computer's id for the request; the answer names it.
    pub id: String,
    pub rp_id: String,
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rp_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_display_name: Option<String>,
    /// When the computer first saw it, ms since the epoch.
    #[serde(default)]
    pub asked_at: i64,
}

/// The answer to `secrets.passkey.register`, `.registration`, `.answer`
/// and `.cancel`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct PasskeyRegistration {
    pub state: PasskeyRegistrationState,
    /// The name the passkey is, or will be, stored under.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rp_id: Option<String>,
    /// When the arming ends, ms since the epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// The site's request, when `asked` or `approved`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<PasskeyAsk>,
    /// The record stored, when `stored`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<SharedSecret>,
}

/// Which Hotline Computer release a new computer is created on: the newest
/// published one the desk has heard of, else the floor it was built
/// against. A pinned image, the teammate's or the room's, overrides both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct ComputerReleases {
    pub floor: String,
    /// The repository every release's image is under; `<repository>:<tag>`
    /// is the pin the Release picker writes.
    pub repository: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<String>,
    /// Every published release from the floor up, newest first: what a room
    /// may be set to. Empty until a lookup has answered.
    pub releases: Vec<String>,
    /// When the desk last asked, ms since the epoch; absent before it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<i64>,
    /// Why the last lookup failed, until one succeeds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Site names only, read when the person opens the settings page.
#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieOfferSites {
    pub sites: Vec<CookieOfferSite>,
    /// A refused or unreadable browser is not an empty inventory.
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieOfferSite {
    pub site: String,
    pub sources: Vec<CookieOfferSource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieOfferSource {
    pub browser_name: String,
    pub profile_name: String,
}

/// A share record: one site's cookies copied into a teammate's browser,
/// metadata only, kept so the share can be listed and removed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieOffer {
    pub id: String,
    pub ts: i64,
    pub teammate: String,
    pub site: String,
    pub browser_name: String,
    pub profile_name: String,
    pub login: String,
    pub status: CookieOfferStatus,
    /// The lend is for the teammate's desk browser, its own web storage on
    /// the desk, rather than its computer; Remove takes it back from there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub desk_browser: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "contract.ts")]
pub enum CookieOfferStatus {
    Pending,
    /// A delivery began; retain Remove even if the desk stopped mid-transfer.
    Unconfirmed,
    Lent,
    Declined,
    Never,
    Expired,
    Removed,
}

/// The person's answer to a teammate's cookie ask, other than Sign In,
/// which goes through `secrets.capture.answer` so its values reach only the
/// vault. Use copies the site's cookies from one of the person's browsers;
/// Open Browser hands the person the teammate's own browser; Not now is the
/// card's close, which tells the teammate no until the person next writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "contract.ts")]
pub enum CookieOfferAnswer {
    Use,
    NotNow,
    OpenBrowser,
}

/// One site's cookies the person shared with a teammate, as its pane lists
/// it: the site, where the cookies came from, and the two choices a share
/// has. The same row whether the teammate's browser is its desk browser or
/// its computer's; metadata only, never a value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieLend {
    pub id: String,
    pub teammate: String,
    /// The registrable site: its cookies and its subdomains' are shared.
    pub site: String,
    pub browser_name: String,
    pub profile_name: String,
    /// Unix milliseconds the share was made.
    pub lent_at: i64,
    /// Copied again whenever the site's cookies in the source change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub keep_fresh: bool,
    /// Unix milliseconds the share is taken back by itself; absent, never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ends_at: Option<i64>,
    /// Not in the teammate's browser yet: its computer has not started
    /// since the share moved there, or its source could not be read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub waiting: bool,
    /// Brought from a laptop's browser to a desk on a server, so this desk
    /// cannot read its source again and Keep fresh is not offered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub from_laptop: bool,
}

/// When a share ends: a day after it is set, or when it is removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "contract.ts")]
pub enum CookieLendEnds {
    Day,
    Never,
}

/// One browser profile on this machine as a cookie source, and whether the
/// person lets Hotline read it. Every profile found starts switched on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieSource {
    pub browser_id: String,
    pub browser_name: String,
    pub profile_id: String,
    pub profile_name: String,
    pub on: bool,
}

/// The cookie sources found, and why any installed browser could not be
/// looked into (macOS without Full Disk Access).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieSources {
    pub sources: Vec<CookieSource>,
    pub blocked: Vec<String>,
    /// This desk shares no cookies at all: a server's (`hotline serve`),
    /// which reads no browser of the machine it runs on. Settings shows no
    /// Cookie Sources for it. Absent where the desk shares them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub off: bool,
}

/// A teammate holding the person's cookies, and for which sites.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct CookieHolder {
    pub teammate: String,
    pub name: String,
    pub sites: Vec<String>,
}

/// Where a teammate's cookie ask stands. Pending is the card; every other
/// status is its one settled line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "contract.ts")]
pub enum CookieAskStatus {
    Pending,
    /// The site's cookies were copied from the browser the card names.
    Cookies,
    /// A login was stored and given to the teammate.
    SignedIn,
    /// The person took the teammate's browser to sign in themselves.
    Opened,
    NotNow,
    Expired,
    Withdrawn,
}
