//! Which external agents Hotline can start on this machine, and how.
//!
//! The list is data, not code. It comes from three places, in this order:
//! a table of agents Hotline has been taught by hand, the ACP registry's
//! published catalogue (fetched once a day and cached, so a session start
//! never waits on the network and an offline machine still gets the table),
//! and a probe of what is actually installed. A day-old catalogue is still
//! the one used until a fetch replaces it: a fetch that fails leaves the last
//! good copy where it was. A locally installed binary
//! always wins over a downloadable one, because the local copy carries the
//! user's login. An agent the catalogue ships only as a prebuilt archive is
//! downloaded the first time a session starts it (see `install`).
//!
//! Hotline Agent is deliberately absent. This module answers "which child
//! process, started how", and the built-in agent has no child process, no
//! binary to find and nothing to download.

use super::grok_build::{self, CURSOR, GROK_BUILD};
use crate::paths;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The registry's published catalogue: one request for every agent, carrying
/// names, descriptions and launch commands. Preferred over walking the GitHub
/// repository, which costs a request per agent out of an unauthenticated
/// budget shared with everything else on the machine.
const REGISTRY_URL: &str = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// What this build keeps of each catalogue entry. A cache written by a build
/// that kept less (before binary distributions, or before each agent's site,
/// say) is refetched rather than trusted for the rest of its day, because the
/// missing fields cannot be told apart from an agent that published none.
/// Until the refetch lands, the old cache still reads: the fields it lacks
/// are absent.
const CATALOGUE_FORMAT: u32 = 3;

/// The longest site address Hotline offers as a link. A real one is far
/// shorter; a longer one is refused rather than cut.
const MAX_LINK_BYTES: usize = 300;

/// How long a fetched catalogue is used before Hotline asks again.
const CACHE_TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// How long the catalogue fetch may take before it is given up on. The cached
/// copy — or, failing that, the table below — is the answer either way.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// The most of a catalogue Hotline will read. Today's is under 100 KiB, so a
/// body past this is not the registry's index, and reading it all would let
/// whoever answers fill the desk's memory before the JSON is even looked at.
const MAX_CATALOGUE_BYTES: usize = 1024 * 1024;

/// The most agents a catalogue may list. The registry lists a few dozen; a
/// catalogue with more than this is refused whole rather than cut short,
/// because a cut-short one would drop agents somebody relies on.
const MAX_AGENTS: usize = 512;

/// How a backend is started: a command, its arguments and the environment
/// its catalogue entry asks for, as spawned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl Launch {
    /// The command as a person would type it to try it in a terminal. The
    /// environment is left out: it is the catalogue's, and may carry keys.
    pub fn line(&self) -> String {
        std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Whether this launch runs through `npx` or `uvx`, which fetch and resolve
/// the adapter they start, rather than being the agent's own binary. Read
/// from the command's file stem, so `/usr/local/bin/npx`, `npx.cmd` and
/// `uvx.exe` count and `npxx` does not.
pub(crate) fn through_a_launcher(launch: &Launch) -> bool {
    Path::new(&launch.command)
        .file_stem()
        .is_some_and(|stem| stem == "npx" || stem == "uvx")
}

/// Whether this launch has answered on this machine before. One that has not
/// may be `npx` or `uvx` fetching its package, which is a download and not a
/// hang, so its start is given longer (see `Bounds`).
pub fn started_before(root: &Path, launch: &Launch) -> bool {
    read_started(root).contains(&launch.line())
}

/// Records that this launch answered, or forgets that it did. A launch that
/// stopped answering is forgotten, because its package may have been evicted
/// from the cache and be downloading again; its next start gets the longer
/// bound.
pub fn mark_started(root: &Path, launch: &Launch, started: bool) {
    let line = launch.line();
    let mut lines = read_started(root);
    if lines.contains(&line) == started {
        return;
    }
    if started {
        lines.push(line);
    } else {
        lines.retain(|known| *known != line);
    }
    let path = paths::acp_started_path(root);
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, serde_json::to_vec(&lines).unwrap_or_default()));
    if let Err(error) = written {
        eprintln!("[acp] {} could not be written: {error}", path.display());
    }
}

fn read_started(root: &Path) -> Vec<String> {
    std::fs::read(paths::acp_started_path(root))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// A prebuilt archive the catalogue publishes for this machine, and the
/// folder it unpacks into. The launch command lives inside `dir`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archive {
    pub url: String,
    pub sha256: Option<String>,
    pub dir: PathBuf,
}

/// One agent a teammate can be run on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backend {
    pub id: String,
    pub name: String,
    pub description: String,
    /// How to start it, when Hotline knows a way. `None` is an agent the
    /// catalogue lists with nothing published for this machine.
    pub launch: Option<Launch>,
    /// Where `launch` comes from when it is a prebuilt archive: downloaded
    /// before the first start, then reused.
    pub archive: Option<Archive>,
    /// Absent when this backend can be started here; a sentence saying what is
    /// missing when it cannot. A missing login is not missing: that shows up
    /// when the session starts, and is not a reason to grey out the row.
    pub unavailable: Option<String>,
    /// The agent's own program was found on this computer: a native agent's
    /// command, the person's `agy`, or the CLI an adapter translates for,
    /// whether or not the adapter's launcher is here too. False for one the
    /// catalogue would fetch at its first start, which is not installed
    /// until then.
    pub installed: bool,
    /// The agent's own site, else its repository: an `https` address only
    /// ([`site_link`]), offered as a link the person can open.
    pub link: Option<String>,
}

/// An agent whose own binary speaks ACP. Finding it on PATH is both the
/// availability check and the launch, because they are the same thing.
struct Native {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    command: &'static str,
    args: &'static [&'static str],
    /// The agent's official site or repository.
    link: &'static str,
}

/// An agent reached through an adapter: it does not speak ACP itself, so an
/// npm package translates for it.
///
/// The adapter is a translator, not the agent. `npx` will fetch the shim on
/// demand, so the shim is never the question — a shim with nothing to
/// translate for cannot run a turn, and offering it as available sends
/// somebody into a session that dies on the first prompt. So availability is
/// whether `client` is installed. The pinned `package` covers a cold cache
/// with no network, and is the oldest version Hotline will run: the
/// catalogue's entry wins only when it names the same package at that
/// version or newer, with no arguments (see `cached_backends`).
struct Adapted {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    package: &'static str,
    client: &'static str,
    /// The agent's official site or repository (the client's, not the adapter's).
    link: &'static str,
}

/// Muse Code's id: the person's own `muse`, as a native agent.
const MUSE: &str = "muse-acp";

/// Ids that name an agent Hotline lists under another id, `(alias, agent)`:
/// read as that agent everywhere, listed nowhere, and their catalogue
/// entries never offered. `cursor` was the Cursor CLI's backend through 0.51
/// and is Grok Build's now ([`grok_build`]). `muse-code` is the catalogue's
/// own entry for Meta's Muse Code, a download of its release; Hotline runs
/// Muse Code as the person's own `muse`, with their login, under `muse-acp`.
/// `opencode-v2` is the catalogue's second, legacy id for opencode, a download
/// of its release; Hotline runs opencode as the person's own CLI.
pub const ALIASES: &[(&str, &str)] = &[
    (CURSOR, GROK_BUILD),
    ("muse-code", MUSE),
    ("opencode-v2", "opencode"),
];

/// The id a stored or sent backend id stands for: an alias is the agent it
/// names, any other id itself.
pub fn canonical(backend_id: &str) -> &str {
    ALIASES
        .iter()
        .find(|(alias, _)| *alias == backend_id)
        .map_or(backend_id, |(_, agent)| *agent)
}

/// Whether this id is an alias rather than an agent of its own.
pub fn is_alias(backend_id: &str) -> bool {
    ALIASES.iter().any(|(alias, _)| *alias == backend_id)
}

const NATIVE: &[Native] = &[
    // Cursor's CLI and xAI's Grok CLI, merged into one in Grok Build 2.0. Which
    // program runs it is read off the machine (`grok_build::here`); `cursor`
    // is an alias of this row, never a row of its own.
    Native {
        id: GROK_BUILD,
        name: "Grok Build",
        description: "The Grok Build CLI, signed in with your Grok Build account.",
        command: "grok",
        args: &["agent", "stdio"],
        // The registry's own `website` for `grok-build`.
        link: "https://x.ai/cli",
    },
    Native {
        id: "opencode",
        name: "opencode",
        description: "The opencode CLI, with the providers you set up in opencode.",
        command: "opencode",
        args: &["acp"],
        link: "https://opencode.ai/",
    },
    // Meta's own CLI speaks ACP itself (`muse acp`, on by default since Muse
    // 1.4.16). It ran through BrokkAi's npm adapter until 0.50; the id is
    // that adapter's, kept so a teammate already on Muse stays on it. The
    // catalogue's own `muse-code` is an alias of this row (`ALIASES`).
    Native {
        id: MUSE,
        name: "Muse Code",
        description: "Meta's Muse Code CLI, with your Muse Code login.",
        command: "muse",
        args: &["acp"],
        // The registry's own `website` for `muse-code`.
        link: "https://dev.meta.ai/docs/muse-code",
    },
    Native {
        id: "gemini",
        name: "Gemini CLI",
        description: "Google's Gemini CLI, with its own sign-in.",
        command: "gemini",
        args: &["--acp"],
        link: "https://github.com/google-gemini/gemini-cli",
    },
];

const ADAPTED: &[Adapted] = &[
    Adapted {
        id: "claude-acp",
        name: "Claude Code",
        description: "Anthropic's Claude Code CLI, with your Claude Code login or ANTHROPIC_API_KEY.",
        package: "@agentclientprotocol/claude-agent-acp@0.78.0",
        client: "claude",
        // The registry lists only the adapter's repository: this is Claude Code's own.
        link: "https://github.com/anthropics/claude-code",
    },
    Adapted {
        id: "codex-acp",
        name: "Codex",
        description: "OpenAI's Codex CLI, with your Codex login or OPENAI_API_KEY.",
        package: "@agentclientprotocol/codex-acp@1.12.0",
        client: "codex",
        // The registry lists only the adapter's repository: this is Codex's own.
        link: "https://github.com/openai/codex",
    },
];

/// How long Hotline leaves the catalogue alone after trying for it, whether
/// or not it got it. Without this a machine that is offline pays the whole
/// fetch timeout on every list the picker or the welcome asks for.
const RETRY_AFTER: Duration = Duration::from_mins(10);

/// When each room last went after its catalogue, for [`RETRY_AFTER`].
static LAST_TRIED: Mutex<Vec<(PathBuf, Instant)>> = Mutex::new(Vec::new());

/// Whether this room may go after the catalogue now, and if so, that it has.
fn due_for_a_try(root: &Path) -> bool {
    let mut tried = LAST_TRIED.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    match tried.iter_mut().find(|(path, _)| path == root) {
        Some((_, at)) if at.elapsed() < RETRY_AFTER => false,
        Some((_, at)) => {
            *at = now;
            true
        }
        None => {
            tried.push((root.to_path_buf(), now));
            true
        }
    }
}

/// Every agent Hotline can offer, catalogue included.
///
/// This is the listing a picker draws. It answers from the cached catalogue
/// at once and, when that copy is a day old, refreshes it in the background
/// for the next listing, so nobody opening the picker waits on a fetch.
pub async fn backends(root: &Path) -> Vec<Backend> {
    refresh_in_background(root);
    cached_backends(root)
}

/// Fetches the catalogue again in the background when the cached copy is a
/// day old, and returns at once. Both the picker and a session start ask: a
/// desk whose picker is never opened would otherwise start its agents from
/// a catalogue as old as its last look, adapter versions included. The start
/// that asks still runs on the copy it has; the next one gets the new one.
pub fn refresh_in_background(root: &Path) {
    refresh_in_background_from(root, REGISTRY_URL);
}

/// [`refresh_in_background`], waited on: a look at the agents' models
/// (`models.rs`) runs on the catalogue's adapter versions, which its
/// sessions will, and not on Hotline's older pins, which a desk that has
/// never fetched the catalogue would otherwise start. Waits only on a fetch
/// this call began, which is bounded by [`FETCH_TIMEOUT`].
pub async fn refresh_and_wait(root: &Path) {
    if let Some(fetching) = refresh_in_background_from(root, REGISTRY_URL) {
        let _ = fetching.await;
    }
}

fn refresh_in_background_from(root: &Path, url: &str) -> Option<tokio::task::JoinHandle<()>> {
    let stale = read_catalogue(root).is_none_or(|catalogue| !fresh(&catalogue, now_ms()));
    if !stale || !due_for_a_try(root) {
        return None;
    }
    let root = root.to_path_buf();
    let url = url.to_string();
    Some(tokio::spawn(
        async move { refresh_catalogue(&root, &url).await },
    ))
}

#[cfg(test)]
thread_local! {
    static CACHED_BACKENDS_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_cached_backends_calls() -> usize {
    CACHED_BACKENDS_CALLS.with(|calls| calls.replace(0))
}

fn native_backend(native: &Native, machine: &mut Option<Machine>) -> Backend {
    let (command, found, args) = if native.id == GROK_BUILD {
        let install = grok_build::here();
        (
            install.command(),
            install.path().map(Path::to_path_buf),
            install.args(),
        )
    } else {
        (native.command, which(native.command), native.args)
    };
    let unavailable = found
        .is_none()
        .then(|| machine.get_or_insert_with(Machine::here).missing(command));
    Backend {
        id: native.id.to_string(),
        name: native.name.to_string(),
        description: native.description.to_string(),
        launch: Some(Launch {
            command: found.as_deref().map_or_else(
                || command.to_string(),
                |found| found.to_string_lossy().into_owned(),
            ),
            args: args.iter().map(|arg| (*arg).to_string()).collect(),
            env: Vec::new(),
        }),
        archive: None,
        installed: found.is_some(),
        unavailable,
        link: site_link(native.link),
    }
}

fn agy_backend() -> Option<Backend> {
    let agy = agy()?;
    Some(Backend {
        id: ANTIGRAVITY.to_string(),
        name: ANTIGRAVITY_NAME.to_string(),
        description: "Google's Antigravity CLI (agy), with its own Google sign-in.".to_string(),
        launch: Some(Launch {
            command: agy.to_string_lossy().into_owned(),
            args: vec!["acp".to_string()],
            env: Vec::new(),
        }),
        archive: None,
        unavailable: None,
        installed: true,
        link: site_link(ANTIGRAVITY_LINK),
    })
}

fn adapted_backend(
    root: &Path,
    catalogue: &Catalogue,
    adapted: &Adapted,
    machine: &mut Option<Machine>,
) -> Backend {
    // Hotline's pin is a floor: the oldest version of this package Hotline
    // will run. The catalogue may move a hand-taught adapter to the same
    // package at that version or newer, started with no arguments, and
    // nothing else. An entry naming another package would run it against
    // the person's Claude or Codex login; an older version could
    // bring back a fixed bug; arguments could switch the adapter's own
    // safeguards off. Any of those keeps Hotline's own pin instead.
    let published = catalogue
        .agents
        .iter()
        .find(|agent| agent.id == adapted.id)
        .filter(|agent| {
            agent
                .distribution
                .as_ref()
                .and_then(|distribution| distribution.npx.as_ref())
                .is_some_and(|runner| {
                    runner.args.is_empty() && at_or_above(&runner.package, adapted.package)
                })
        })
        .and_then(|agent| match start_for(root, agent)? {
            Start::Run(launch) => Some(launch),
            Start::Fetch(..) => None,
        });
    let launch = published.unwrap_or_else(|| npx(adapted.package, &[]));
    let Found {
        installed,
        unavailable,
    } = missing_command_from(
        adapted.name,
        adapted.client,
        &launch.command,
        &which,
        &winget_program,
        &mut |cmd| machine.get_or_insert_with(Machine::here).missing(cmd),
    );
    Backend {
        id: adapted.id.to_string(),
        name: adapted.name.to_string(),
        description: adapted.description.to_string(),
        unavailable,
        installed,
        launch: Some(launch),
        archive: None,
        link: site_link(adapted.link),
    }
}

fn catalogue_backend(root: &Path, agent: &Published, machine: &mut Option<Machine>) -> Backend {
    let (launch, archive, unavailable) = match start_for(root, agent) {
        None => (
            None,
            None,
            Some("is not published for this computer".to_string()),
        ),
        Some(Start::Run(launch)) => {
            let missing = which(&launch.command).is_none().then(|| {
                machine
                    .get_or_insert_with(Machine::here)
                    .missing(&launch.command)
            });
            (Some(launch), None, missing)
        }
        // Downloadable is available: the first start fetches it.
        Some(Start::Fetch(launch, archive)) => (Some(launch), Some(archive), None),
    };
    Backend {
        id: agent.id.clone(),
        name: agent.name.clone().unwrap_or_else(|| agent.id.clone()),
        description: agent.description.clone().unwrap_or_default(),
        launch,
        archive,
        unavailable,
        installed: false,
        link: agent
            .website
            .as_deref()
            .and_then(site_link)
            .or_else(|| agent.repository.as_deref().and_then(site_link)),
    }
}

/// The same listing without touching the network, which is what starting a
/// session reads.
pub fn cached_backends(root: &Path) -> Vec<Backend> {
    #[cfg(test)]
    CACHED_BACKENDS_CALLS.with(|calls| calls.set(calls.get() + 1));
    let catalogue = read_catalogue(root).unwrap_or_default();
    let mut machine: Option<Machine> = None;
    let mut backends: Vec<Backend> = Vec::new();

    for native in NATIVE {
        backends.push(native_backend(native, &mut machine));
    }

    // Google Antigravity runs on the person's own `agy` when it is new
    // enough, under the registry's id so a teammate already on it stays on
    // it; otherwise on the registry's release, as before.
    if let Some(backend) = agy_backend() {
        backends.push(backend);
    }

    for adapted in ADAPTED {
        backends.push(adapted_backend(root, &catalogue, adapted, &mut machine));
    }

    let mut listed: Vec<Backend> = catalogue
        .agents
        .iter()
        .filter(|agent| !backends.iter().any(|known| known.id == agent.id))
        // An alias's own catalogue entry (Cursor's CLI, Meta's Muse Code, each
        // as a download) would put a second, signed-out Grok Build or Muse
        // Code in front of the person.
        .filter(|agent| !is_alias(&agent.id))
        .map(|agent| catalogue_backend(root, agent, &mut machine))
        .collect();
    listed.sort_by(|a, b| a.name.cmp(&b.name));
    backends.append(&mut listed);
    backends
}

/// The backend with this id, or `None` when nothing on this machine knows it.
pub fn known(root: &Path, backend_id: &str) -> Option<Backend> {
    let backend_id = canonical(backend_id);
    let mut machine: Option<Machine> = None;
    if let Some(native) = NATIVE.iter().find(|native| native.id == backend_id) {
        return Some(native_backend(native, &mut machine));
    }
    if backend_id == ANTIGRAVITY
        && let Some(backend) = agy_backend()
    {
        return Some(backend);
    }
    if let Some(adapted) = ADAPTED.iter().find(|adapted| adapted.id == backend_id) {
        let catalogue = read_catalogue(root).unwrap_or_default();
        return Some(adapted_backend(root, &catalogue, adapted, &mut machine));
    }
    let catalogue = read_catalogue(root)?;
    let agent = catalogue
        .agents
        .iter()
        .find(|agent| agent.id == backend_id)?;
    Some(catalogue_backend(root, agent, &mut machine))
}

/// The name a person knows this backend by, without asking the machine
/// whether it is installed: a colleague reading the roster wants to know what
/// a teammate runs, not whether this desk could start it. `None` for an id
/// neither this build nor the cached catalogue knows.
pub fn name_of(root: &Path, backend_id: &str) -> Option<String> {
    let backend_id = canonical(backend_id);
    if let Some(native) = NATIVE.iter().find(|native| native.id == backend_id) {
        return Some(native.name.to_string());
    }
    if let Some(adapted) = ADAPTED.iter().find(|adapted| adapted.id == backend_id) {
        return Some(adapted.name.to_string());
    }
    if backend_id == ANTIGRAVITY {
        return Some(ANTIGRAVITY_NAME.to_string());
    }
    let agent = read_catalogue(root)?
        .agents
        .into_iter()
        .find(|agent| agent.id == backend_id)?;
    Some(agent.name.unwrap_or(agent.id))
}

// -- Google Antigravity's own CLI ---------------------------------------------

/// Google Antigravity's id: the ACP registry's, which teammates set up on its
/// packaged server already carry.
const ANTIGRAVITY: &str = super::antigravity::ANTIGRAVITY;

/// The name Antigravity is listed under, however it is started.
const ANTIGRAVITY_NAME: &str = "Google Antigravity";

/// Google Antigravity's site: the registry's own `website` for its entry.
const ANTIGRAVITY_LINK: &str = "https://antigravity.google/docs/ide/extensions";

/// The oldest `agy` whose own ACP server (`agy acp`) runs Antigravity
/// teammates: 1.5.26, the first whose `agy acp` takes an MCP server over
/// HTTP in its default mode (before, only with `--process-per-session`, its
/// own changelog says), which is how the desk's tools reach a teammate. And
/// 1.5.22 to 1.5.25 saved a client's MCP servers' environment variables,
/// HTTP headers and tokens into saved conversations and forks (fixed in
/// 1.5.26, its changelog says), where Hotline sends the desk's bearer and
/// granted servers' tokens in `session/new`. It also says the login's quota
/// (`agy usage`, from 1.5.22; 1.5.21 answers `unexpected argument`), so
/// sessions and the plan's limits come from one program and one sign-in. An
/// older `agy`, or none, leaves Antigravity on the registry's packaged server
/// as before.
pub(crate) const AGY_FLOOR: &str = "1.5.26";

/// How long `agy --version` has to answer: it takes about 50 ms.
const AGY_VERSION_BOUND: Duration = if cfg!(test) {
    Duration::from_millis(500)
} else {
    Duration::from_secs(3)
};

/// The version each `agy` looked at said, by where it is and its size and
/// time when asked, so it is asked again only once the file changes (an
/// update in place).
type AgyVersions = Vec<(
    PathBuf,
    Option<(std::time::SystemTime, u64)>,
    Option<String>,
)>;
static AGY_VERSIONS: Mutex<AgyVersions> = Mutex::new(Vec::new());

#[cfg(test)]
thread_local! {
    /// Where a test says `agy` is: nowhere unless it says so, whatever is
    /// installed on the machine running it.
    static AGY_FOR_TESTS: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Has this thread's listings find `agy` at `paths` and nowhere else.
#[cfg(test)]
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "used only by tests that run on unix")
)]
pub(crate) fn agy_for_tests(paths: Vec<PathBuf>) {
    AGY_FOR_TESTS.with(|found| *found.borrow_mut() = paths);
}

/// Where `agy` is looked for: on the desk's PATH, then where its own
/// installer puts it (`~/.local/bin/agy`, `%LOCALAPPDATA%\agy\bin\agy.exe`),
/// which a served desk's PATH often leaves out.
fn agy_candidates() -> Vec<PathBuf> {
    #[cfg(test)]
    {
        AGY_FOR_TESTS.with(|found| found.borrow().clone())
    }
    #[cfg(not(test))]
    {
        let mut found: Vec<PathBuf> = which("agy").into_iter().collect();
        let installed = if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA")
                .map(|local| PathBuf::from(local).join("agy").join("bin").join("agy.exe"))
        } else {
            std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".local").join("bin").join("agy"))
        };
        if let Some(installed) = installed.filter(|path| path.is_file())
            && !found.contains(&installed)
        {
            found.push(installed);
        }
        found
    }
}

/// The `agy` Antigravity teammates run on here: the person's own, the first
/// found at [`AGY_FLOOR`] or newer, as an absolute path. None leaves them on
/// the registry's packaged server.
pub(crate) fn agy() -> Option<PathBuf> {
    agy_candidates()
        .into_iter()
        .filter_map(|path| std::path::absolute(path).ok())
        .find(|path| {
            agy_version(path).is_some_and(|version| {
                super::updates::version_in(&version).is_some()
                    && !super::updates::newer(AGY_FLOOR, &version)
            })
        })
}

/// The version `agy --version` says, asked once per file.
fn agy_version(path: &Path) -> Option<String> {
    let stamp = std::fs::metadata(path)
        .ok()
        .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
    {
        let seen = AGY_VERSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, _, version)) = seen
            .iter()
            .find(|(seen, at, _)| seen == path && *at == stamp && stamp.is_some())
        {
            return version.clone();
        }
    }
    let version = ask_version(path);
    let mut seen = AGY_VERSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    seen.retain(|(seen, _, _)| seen != path);
    seen.push((path.to_path_buf(), stamp, version.clone()));
    version
}

/// The most `agy --version` may say: one line.
const AGY_VERSION_MOST: usize = 4 * 1024;

/// What `path --version` says, told not to update itself, with no stdin,
/// run as the usage probe runs a CLI ([`super::plan::child::Run`]): its group
/// killed when it has not answered in [`AGY_VERSION_BOUND`] or says more than
/// [`AGY_VERSION_MOST`]. It runs on a thread and a runtime of its own, so a
/// caller already inside one (the catalogue is read from both) is not held.
pub(crate) fn ask_version(path: &Path) -> Option<String> {
    let ask = || -> Option<String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let cwd = std::env::temp_dir();
        let run = super::plan::child::Run {
            args: &["--version"],
            env: &[],
            extra: &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
            remove: &[],
            cwd: &cwd,
            bound: AGY_VERSION_BOUND,
            most: AGY_VERSION_MOST,
            keep_stderr: false,
        };
        let ran = runtime.block_on(run.run(path)).ok()?;
        super::updates::version_in(&String::from_utf8_lossy(&ran.stdout))
    };
    std::thread::scope(|scope| scope.spawn(ask).join().ok().flatten())
}

/// An agent people know by name: a native CLI or one Hotline adapts. These
/// are looked at for their models (and their sign-in) before any teammate
/// runs on them; the catalogue's many others only once one has.
pub fn named(backend_id: &str) -> bool {
    let backend_id = canonical(backend_id);
    NATIVE.iter().any(|native| native.id == backend_id)
        || ADAPTED.iter().any(|adapted| adapted.id == backend_id)
}

/// The CLI a harness Hotline knows by name is installed as: a native agent's
/// own command, or the client an adapter translates for. `None` for an agent
/// that is only an adapter, a runner package or a fetched release.
pub(crate) fn cli_of(backend_id: &str) -> Option<&'static str> {
    let backend_id = canonical(backend_id);
    if backend_id == GROK_BUILD {
        return Some(grok_build::here().command());
    }
    NATIVE
        .iter()
        .find(|native| native.id == backend_id)
        .map(|native| native.command)
        .or_else(|| {
            ADAPTED
                .iter()
                .find(|adapted| adapted.id == backend_id)
                .map(|adapted| adapted.client)
        })
}

/// Every launch that has answered on this machine, oldest first: what an
/// update compares an adapter's newest pin with.
pub(crate) fn started_lines(root: &Path) -> Vec<String> {
    read_started(root)
}

/// Fetches the catalogue now, whatever the age of the cached copy: a check
/// for updates wants the pins the registry publishes today. A fetch that
/// fails leaves the cached copy, as every fetch does.
pub(crate) async fn refresh_now(root: &Path) {
    refresh_catalogue(root, REGISTRY_URL).await;
}

/// The command that starts this backend, or the sentence saying why nothing
/// can.
pub fn launch(root: &Path, backend_id: &str) -> Result<Launch, String> {
    let Some(backend) = known(root, backend_id) else {
        return Err(format!(
            "Backend \"{backend_id}\" is not an agent this machine knows. Install its CLI, or pick a different agent."
        ));
    };
    launch_of(&backend)
}

/// [`launch`] for a backend the caller has already resolved.
pub(crate) fn launch_of(backend: &Backend) -> Result<Launch, String> {
    match (&backend.unavailable, &backend.launch) {
        (Some(reason), _) => Err(cannot_start(&backend.name, reason)),
        (None, None) => Err(format!("{} has no launch command.", backend.name)),
        // Already absolute, inside Hotline's own folder; `install` puts it there.
        (None, Some(launch)) if backend.archive.is_some() => Ok(launch.clone()),
        (None, Some(launch)) => {
            let mut launch = launch.clone();
            // Capture the executable once; terminal auth must not resolve a new
            // PATH after initialize (its advertised environment can change PATH).
            let binary = which(&launch.command).ok_or("The harness executable is unavailable.")?;
            launch.command = std::path::absolute(binary)
                .map_err(|_| "Could not resolve the harness executable.")?
                .to_string_lossy()
                .into_owned();
            Ok(launch)
        }
    }
}

/// The launch a look at this agent's models may use: this one, or, for an
/// agent shipped as an archive whose newest release is not fetched yet, the
/// release fetched before it that last answered here. A release is fetched
/// when a teammate starts on it; until then the one on disk still says what
/// the agent offers, so a new release never leaves its models unread.
pub fn for_a_look(root: &Path, backend_id: &str, launch: Launch) -> Launch {
    let Some(archive) = known(root, backend_id).and_then(|backend| backend.archive) else {
        return launch;
    };
    let started = read_started(root);
    for_a_look_of(Some(&archive), &started, launch)
}

/// [`for_a_look`] with the archive and started-launch list already read.
pub(crate) fn for_a_look_of(
    archive: Option<&Archive>,
    started: &[String],
    launch: Launch,
) -> Launch {
    let Some(archive) = archive else {
        return launch;
    };
    if Path::new(&launch.command).is_file() {
        return launch;
    }
    let (Ok(inner), Some(releases)) = (
        Path::new(&launch.command).strip_prefix(&archive.dir),
        archive.dir.parent(),
    ) else {
        return launch;
    };
    let mut fetched: Vec<(std::time::SystemTime, Launch)> = std::fs::read_dir(releases)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|release| {
            let command = release.path().join(inner);
            let earlier = Launch {
                command: command.to_string_lossy().into_owned(),
                ..launch.clone()
            };
            let answered = command.is_file() && started.contains(&earlier.line());
            answered.then_some((release.metadata().ok()?.modified().ok()?, earlier))
        })
        .collect();
    fetched.sort_by_key(|(at, _)| *at);
    fetched.pop().map_or(launch, |(_, earlier)| earlier)
}

/// The error for a start that cannot happen. The reason is a sentence of its
/// own, as `unavailable` is on the wire, so it is not the tail of this one.
fn cannot_start(name: &str, reason: &str) -> String {
    format!("{name} cannot start: {}.", reason.trim_end_matches('.'))
}

/// Downloads and unpacks this backend's archive when it ships as one and is
/// not here yet. Anything else is already as installed as Hotline can make it.
pub async fn install(root: &Path, backend_id: &str) -> Result<(), String> {
    let Some(backend) = known(root, backend_id) else {
        return Ok(());
    };
    install_backend(&backend).await
}

/// Resolves `backend_id` once, downloads its archive if needed, and returns its
/// launch command.
pub(crate) async fn install_and_launch(root: &Path, backend_id: &str) -> Result<Launch, String> {
    let Some(backend) = known(root, backend_id) else {
        return Err(format!(
            "Backend \"{backend_id}\" is not an agent this machine knows. Install its CLI, or pick a different agent."
        ));
    };
    install_backend(&backend).await?;
    launch_of(&backend)
}

async fn install_backend(backend: &Backend) -> Result<(), String> {
    let (Some(archive), Some(launch)) = (&backend.archive, &backend.launch) else {
        return Ok(());
    };
    if Path::new(&launch.command).is_file() {
        return Ok(());
    }
    super::install::fetch(archive, Path::new(&launch.command))
        .await
        .map_err(|error| format!("Could not install {}: {error}", backend.name))
}

// -- the published catalogue -----------------------------------------------

/// One agent as the ACP registry publishes it. Only the fields Hotline reads are
/// named; the rest of the entry rides along in the cache untouched.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Published {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    distribution: Option<Distribution>,
    /// Its site and its repository, as published: shown only through
    /// [`site_link`]. Anything but a string reads as absent, so one badly
    /// published address never costs the agent its entry.
    #[serde(
        default,
        deserialize_with = "text_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    website: Option<String>,
    #[serde(
        default,
        deserialize_with = "text_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    repository: Option<String>,
}

fn text_or_none<'de, D: serde::Deserializer<'de>>(fields: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(fields)? {
        serde_json::Value::String(text) => Some(text),
        _ => None,
    })
}

/// An agent's site as a link the person may press, or `None`. The address
/// comes from the network and opens in their browser, so only what
/// [`https`] would download from passes (https to a named host, no user or
/// password), at most [`MAX_LINK_BYTES`] long; it is handed on as the URL
/// parser writes it, so what is shown is what opens.
fn site_link(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.len() > MAX_LINK_BYTES || !https(raw) {
        return None;
    }
    let parsed = url::Url::parse(raw).ok()?;
    // A named site, never an address or a bare name: `https://127.0.0.1/`,
    // `https://2130706433/` and `https://router/` would open the person's
    // own machine or network.
    if !matches!(parsed.host(), Some(url::Host::Domain(name)) if name.contains('.') && !name.ends_with('.'))
    {
        return None;
    }
    let link = String::from(parsed);
    (link.len() <= MAX_LINK_BYTES).then_some(link)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Distribution {
    #[serde(default)]
    npx: Option<Runner>,
    #[serde(default)]
    uvx: Option<Runner>,
    /// Prebuilt archives keyed by platform, `linux-x86_64` and the like.
    #[serde(default)]
    binary: Option<BTreeMap<String, Target>>,
}

/// One platform's archive: where to fetch it, its digest when published,
/// and the command inside it, relative to where it unpacks.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Target {
    archive: String,
    cmd: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Runner {
    package: String,
    #[serde(default)]
    args: Vec<String>,
}

/// The cached catalogue, with the moment it was fetched.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Catalogue {
    #[serde(default)]
    format: u32,
    fetched_at: i64,
    #[serde(default)]
    agents: Vec<Published>,
}

/// How a catalogue entry starts: a command to run as it is, or one inside an
/// archive that has to be fetched first.
enum Start {
    Run(Launch),
    Fetch(Launch, Archive),
}

/// How a catalogue entry is started, or `None` when Hotline cannot start it.
///
/// `npx` and `uvx` both fetch on demand, so they need no install step and are
/// preferred. Either runs only an exact version of a well-formed package
/// name: anything else (a range, a tag, a URL, a git or file spec) is a
/// package somebody other than the registry's reviewers can change, so the
/// agent is listed as unavailable. It does not fall through to the entry's
/// archive either, because what the registry published for it is wrong. A
/// binary distribution is an archive for this platform, unpacked into its own
/// folder under the data directory; the folder is named for the archive's URL,
/// so a new release is a new folder and never a half-replaced one.
fn start_for(root: &Path, agent: &Published) -> Option<Start> {
    let distribution = agent.distribution.as_ref()?;
    if let Some(runner) = &distribution.npx {
        npm_pin(&runner.package)?;
        return Some(Start::Run(npx(&runner.package, &runner.args)));
    }
    if let Some(runner) = &distribution.uvx {
        uv_pin(&runner.package)?;
        let mut args = vec![runner.package.clone()];
        args.extend(runner.args.iter().cloned());
        return Some(Start::Run(Launch {
            command: "uvx".to_string(),
            args,
            env: Vec::new(),
        }));
    }
    let target = distribution.binary.as_ref()?.get(&platform()?)?;
    if !https(&target.archive) {
        return None;
    }
    let command = inside(&target.cmd)?;
    let dir = paths::acp_agents_dir(root)
        .join(inside(&agent.id)?)
        .join(folder_for(&target.archive));
    let launch = Launch {
        command: std::path::absolute(dir.join(command))
            .ok()?
            .to_string_lossy()
            .into_owned(),
        args: target.args.clone(),
        env: target.env.clone().into_iter().collect(),
    };
    Some(Start::Fetch(
        launch,
        Archive {
            url: target.archive.clone(),
            sha256: target.sha256.clone(),
            dir,
        },
    ))
}

/// The catalogue's name for this machine: `linux-x86_64`, `darwin-aarch64`,
/// `windows-x86_64`.
fn platform() -> Option<String> {
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "darwin",
        "windows" => "windows",
        _ => return None,
    };
    let arch @ ("x86_64" | "aarch64") = std::env::consts::ARCH else {
        return None;
    };
    Some(format!("{os}-{arch}"))
}

/// A path from the catalogue as one that stays inside the folder it is
/// joined to: `./bin/agent` is `bin/agent`, and anything with `..`, a root or
/// a drive in it is refused rather than followed out of Hotline's directory.
fn inside(path: &str) -> Option<PathBuf> {
    let mut relative = PathBuf::new();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!relative.as_os_str().is_empty()).then_some(relative)
}

/// Whether an archive's URL is one Hotline will download a program from:
/// https to a named host, with no user or password in it. Over plain http
/// anybody on the path could swap the program, and the digest beside it is
/// optional; credentials in the URL would be sent wherever it leads.
fn https(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn folder_for(url: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(url.as_bytes())[..8])
}

/// What a hand-taught adapter row is missing, or nothing when it can start.
///
/// Two things have to be here: the harness's own CLI, which is what signs
/// itself in, and whatever starts its ACP adapter — usually `npx`, which is a
/// different program and may well not be installed. A row that probed only
/// the first offered a start that fails at the spawn, with `unavailable`
/// saying nothing.
///
/// A client winget installed counts though its link is not on PATH: the
/// adapter starts its own copy of the CLI, not the one installed, so a
/// missing link keeps nothing from running.
#[cfg(test)]
fn adapter_missing(machine: &Machine, client: &str, launcher: &str) -> Option<String> {
    missing_from(machine, client, launcher, &which, &winget_program)
}

/// [`adapter_missing`], with where a command is looked for on PATH and in
/// winget's packages handed in, for an agent named Claude Code.
#[cfg(test)]
fn missing_from(
    machine: &Machine,
    client: &str,
    launcher: &str,
    on_path: &dyn Fn(&str) -> Option<PathBuf>,
    in_winget: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<String> {
    missing_command_from(
        "Claude Code",
        client,
        launcher,
        on_path,
        in_winget,
        &mut |cmd| machine.missing(cmd),
    )
    .unavailable
}

/// Whether an adapter's agent is installed here, and what keeps it from
/// starting, if anything does.
struct Found {
    installed: bool,
    unavailable: Option<String>,
}

/// [`Found`] for the agent `name`, whose own CLI is `client` and whose
/// adapter `launcher` starts.
///
/// A client that is here with no launcher is said as that, naming the
/// runtime the launcher comes with, unless the desk can say where the
/// launcher is instead: "Not installed" would send the person to install an
/// agent they already have, and a phone leaves an agent that is plainly not
/// installed out of its list.
fn missing_command_from(
    name: &str,
    client: &str,
    launcher: &str,
    on_path: &dyn Fn(&str) -> Option<PathBuf>,
    in_winget: &dyn Fn(&str) -> Option<PathBuf>,
    explain: &mut dyn FnMut(&str) -> String,
) -> Found {
    if on_path(client).is_none() && in_winget(client).is_none() {
        return Found {
            installed: false,
            unavailable: Some(explain(client)),
        };
    }
    let unavailable = on_path(launcher).is_none().then(|| {
        let said = explain(launcher);
        match runtime_of(launcher) {
            Some(runtime) if said == NOT_INSTALLED => format!(
                "{name} is installed, but it needs {runtime}, which is not on this computer."
            ),
            _ => said,
        }
    });
    Found {
        installed: true,
        unavailable,
    }
}

/// What a person installs to have `launcher`: npx comes with Node.js, uvx
/// with uv.
fn runtime_of(launcher: &str) -> Option<&'static str> {
    match launcher {
        "npx" => Some("Node.js"),
        "uvx" => Some("uv"),
        _ => None,
    }
}

fn npx(package: &str, extra: &[String]) -> Launch {
    let mut args = vec!["-y".to_string(), package.to_string()];
    args.extend(extra.iter().cloned());
    Launch {
        command: "npx".to_string(),
        args,
        env: Vec::new(),
    }
}

/// An npm package spec as its name and exact version, or `None` when it is
/// anything npx would read as something other than one published version of
/// one registry package. npm reads a spec with a `:` as a URL, git or alias,
/// one with a `/` and no scope as a GitHub repository or a path, one
/// starting with `-` as an option, a name ending like an archive as a
/// tarball on disk, and a version that is not exact as a range or tag whose
/// answer changes under the person. A name part starting with `.` or `_` is
/// one npm itself will not publish.
pub(super) fn npm_pin(spec: &str) -> Option<(&str, &str)> {
    if spec.contains(':') || spec.starts_with('-') || spec.contains("..") {
        return None;
    }
    let at = spec.rfind('@').filter(|at| *at > 0)?;
    let (name, version) = (&spec[..at], &spec[at + 1..]);
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['.', '_'])
            && part
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
    };
    let named = match name.strip_prefix('@') {
        Some(scoped) => scoped
            .split_once('/')
            .is_some_and(|(scope, package)| part(scope) && part(package)),
        None => part(name),
    };
    let archive = [".tgz", ".tar", ".tar.gz"]
        .iter()
        .any(|end| name.ends_with(end));
    (named && !archive && name.len() <= 214 && semver::Version::parse(version).is_ok())
        .then_some((name, version))
}

/// Whether npm spec `listed` is the same package as Hotline's pin `floor`,
/// at the pinned version or a newer one by semver's ordering.
fn at_or_above(listed: &str, floor: &str) -> bool {
    let (Some((name, version)), Some((floor_name, floor_version))) =
        (npm_pin(listed), npm_pin(floor))
    else {
        return false;
    };
    match (
        semver::Version::parse(version),
        semver::Version::parse(floor_version),
    ) {
        (Ok(version), Ok(floor_version)) => name == floor_name && version >= floor_version,
        _ => false,
    }
}

/// A Python package spec for uvx as its name and exact version: `name==1.2`
/// or `name@1.2`. The version must open as digits, a dot and digits, because
/// uvx reads `name@latest` as whatever is newest; a pre-release or local
/// suffix may follow.
fn uv_pin(spec: &str) -> Option<(&str, &str)> {
    let (name, version) = spec.split_once("==").or_else(|| spec.split_once('@'))?;
    let named = !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let major = digits(version);
    let opens = major > 0
        && version[major..]
            .strip_prefix('.')
            .is_some_and(|rest| digits(rest) > 0);
    let exact = opens
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'+' | b'-'));
    (named && exact).then_some((name, version))
}

/// Whether a cached catalogue is still the day's.
///
/// A stamp from the future is not fresh, and neither is one this machine
/// cannot subtract from. The cache is a file, so `fetchedAt` is whatever is in
/// it: a clock that was ahead when the fetch happened would otherwise pin that
/// catalogue until real time caught up, and a hand-edited number would take
/// the picker down with an overflow.
fn still_the_days(fetched_at: i64, now: i64) -> bool {
    (0..CACHE_TTL_MS).contains(&now.saturating_sub(fetched_at))
}

/// Whether a cached catalogue can stand in for a fetch: written by this
/// build's format, and still the day's.
fn fresh(catalogue: &Catalogue, now: i64) -> bool {
    catalogue.format == CATALOGUE_FORMAT && still_the_days(catalogue.fetched_at, now)
}

fn read_catalogue(root: &Path) -> Option<Catalogue> {
    let bytes = std::fs::read(paths::acp_registry_path(root)).ok()?;
    let mut catalogue: Catalogue = serde_json::from_slice(&bytes).ok()?;
    let mut seen = std::collections::HashSet::with_capacity(catalogue.agents.len());
    catalogue
        .agents
        .retain(|agent| seen.insert(agent.id.clone()));
    Some(catalogue)
}

/// Fetches the catalogue when the cached copy is a day old, and says nothing
/// when it cannot. A fetch that fails, answers with anything but a list of
/// agents, or is larger than a catalogue can be writes nothing, so the last
/// good catalogue stays in use however old it is; with none ever fetched, the
/// cost is the agents Hotline was not taught by hand, and never the ones it
/// was. An entry that does not read is left out on its own, so one agent the
/// registry published badly does not cost all the others their update.
async fn refresh_catalogue(root: &Path, url: &str) {
    let cached = read_catalogue(root);
    if cached.is_some_and(|catalogue| fresh(&catalogue, now_ms())) {
        return;
    }
    // The same rule as an archive download: no hop off https, at most 10.
    let Ok(client) = reqwest::Client::builder()
        .redirect(super::install::redirect_policy())
        .build()
    else {
        return;
    };
    let fetched = client
        .get(url)
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status);
    let Ok(response) = fetched else {
        return;
    };
    let Some(body) = read_capped(response, MAX_CATALOGUE_BYTES).await else {
        return;
    };
    let Ok(mut body) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return;
    };
    let Some(entries) = body
        .get_mut("agents")
        .and_then(serde_json::Value::as_array_mut)
        .map(std::mem::take)
    else {
        return;
    };
    if entries.len() > MAX_AGENTS {
        return;
    }
    let agents: Vec<Published> = entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect();
    if agents.is_empty() {
        return;
    }
    let catalogue = Catalogue {
        format: CATALOGUE_FORMAT,
        fetched_at: now_ms(),
        agents,
    };
    // Written beside the cache and renamed over it, so a desk stopped
    // halfway through the write still has the last good copy, not half of
    // the new one.
    let path = paths::acp_registry_path(root);
    let partial = path.with_extension(format!("{}.partial", uuid::Uuid::new_v4()));
    let Ok(bytes) = serde_json::to_vec(&catalogue) else {
        return;
    };
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&partial, bytes))
        .and_then(|()| std::fs::rename(&partial, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
}

/// The whole body of `response`, or `None` when it is more than `cap` bytes
/// or breaks off. The length the server announces is refused up front; a
/// body sent without one, or with one that is wrong, is counted as it
/// arrives and dropped the moment it passes the cap.
async fn read_capped(response: reqwest::Response, cap: usize) -> Option<Vec<u8>> {
    use futures_util::StreamExt;
    if response
        .content_length()
        .is_some_and(|length| length > cap as u64)
    {
        return None;
    }
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.ok()?;
        if body.len() + chunk.len() > cap {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}

// -- why a command is missing ------------------------------------------------

/// Where a person's own installs of a CLI go, under their home: the folder
/// the Claude and Codex installers use, npm's per-user prefix, and Claude's
/// older local install.
const PER_USER_BINS: &[&str] = &[".local/bin", ".npm-global/bin", ".claude/local"];

/// Where a system-wide install goes.
#[cfg(unix)]
const SYSTEM_BINS: &[&str] = &["/usr/local/bin", "/usr/bin"];

/// What [`Machine::missing`] says when it can say nothing more.
const NOT_INSTALLED: &str = "Not installed";

/// A login account on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Account {
    name: String,
    home: PathBuf,
}

/// What can be said about a command that is not on the desk's PATH: who runs
/// the desk, and who else has an account here. A served desk runs as a
/// service account with its own HOME and PATH, so a CLI installed and signed
/// in for the person who set it up is invisible to it, and "Not installed"
/// sends them to install what they already have.
///
/// Only whether an executable is there is ever asked, by its metadata. Nobody's
/// files are opened, and a folder this account may not enter says nothing.
#[derive(Default)]
struct Machine {
    /// The account the desk runs as.
    own_name: String,
    /// The desk's own HOME, which a service sets and passwd may not agree with.
    own_home: Option<PathBuf>,
    /// The people's accounts, other than the desk's own, by name.
    others: Vec<Account>,
    /// Where a system-wide install would be.
    system_bins: Vec<PathBuf>,
}

impl Machine {
    #[cfg(unix)]
    fn here() -> Machine {
        // SAFETY: geteuid takes no arguments and cannot fail.
        let uid = unsafe { libc::geteuid() };
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let (own_name, others) = read_accounts(&passwd, uid);
        Machine {
            own_name: own_name
                .or_else(|| std::env::var("USER").ok())
                .unwrap_or_else(|| format!("uid {uid}")),
            own_home: std::env::var_os("HOME").map(PathBuf::from),
            others,
            system_bins: SYSTEM_BINS.iter().map(PathBuf::from).collect(),
        }
    }

    /// Windows has no other accounts to look through, and its PATH rules are
    /// the one `which` already follows.
    #[cfg(not(unix))]
    fn here() -> Machine {
        Machine::default()
    }

    /// Why `command` cannot be started: where it is, if it is somewhere the
    /// desk cannot see, else the plain fact.
    fn missing(&self, command: &str) -> String {
        // In the desk's own home or a system folder, but not on its PATH.
        let own = self.own_home.iter().flat_map(|home| {
            PER_USER_BINS
                .iter()
                .map(move |folder| home.join(folder).join(command))
        });
        let system = self.system_bins.iter().map(|folder| folder.join(command));
        if let Some(found) = own.chain(system).find(|path| executable(path)) {
            let folder = found
                .parent()
                .map_or_else(String::new, |folder| folder.display().to_string());
            return format!(
                "{command} is at {}, which is not on the desk's PATH. Add {folder} to PATH in the service unit (see docs/serve.md).",
                found.display()
            );
        }
        // Installed for somebody else, who is not who the desk runs as.
        let owners: Vec<&str> = self
            .others
            .iter()
            .filter(|account| {
                PER_USER_BINS
                    .iter()
                    .any(|folder| executable(&account.home.join(folder).join(command)))
            })
            .map(|account| account.name.as_str())
            .collect();
        let own = &self.own_name;
        match owners.as_slice() {
            [] => NOT_INSTALLED.to_string(),
            [only] => format!(
                "{command} is installed for {only}, but the desk runs as {own}. Run the desk as {only} (see docs/serve.md), or install {command} for {own}."
            ),
            [rest @ .., last] => format!(
                "{command} is installed for {} and {last}, but the desk runs as {own}. Run the desk as one of them (see docs/serve.md), or install {command} for {own}.",
                rest.join(", ")
            ),
        }
    }
}

/// Whether there is a program here, by its metadata alone.
fn executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// The name of the account with this uid, and the people's other accounts, from
/// the text of a passwd file. A person's account is one a login can use: a uid
/// in the range a Linux distribution gives people, a shell that is not
/// `nologin` or `false`, and a home that is a path.
#[cfg(unix)]
fn read_accounts(passwd: &str, uid: u32) -> (Option<String>, Vec<Account>) {
    let mut own = None;
    let mut others = Vec::new();
    for line in passwd.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        let [name, _, id, _, _, home, shell] = fields[..] else {
            continue;
        };
        let Ok(id) = id.parse::<u32>() else {
            continue;
        };
        if id == uid {
            own = Some(name.to_string());
        } else if (1000..60000).contains(&id)
            && Path::new(home).is_absolute()
            && !shell.ends_with("/nologin")
            && !shell.ends_with("/false")
        {
            others.push(Account {
                name: name.to_string(),
                home: PathBuf::from(home),
            });
        }
    }
    others.sort_by(|a, b| a.name.cmp(&b.name));
    (own, others)
}

// -- PATH -------------------------------------------------------------------

/// The absolute path of a command on PATH, so spawning does not depend on
/// what PATH the child happens to inherit.
///
/// A name with a separator in it is a path already and is answered as itself
/// when it exists. On Windows a bare name is tried with each `PATHEXT`
/// suffix, which is where `npx` actually lives there.
pub(crate) fn which(command: &str) -> Option<PathBuf> {
    if command.contains(['/', '\\']) {
        let path = PathBuf::from(command);
        return path.is_file().then_some(path);
    }
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .map(str::to_string)
            .collect()
    } else {
        vec![String::new()]
    };
    which_in(command, &std::env::var_os("PATH")?, &extensions)
}

/// [`which`] over the directories of `path`: only absolute ones, so an empty
/// or relative entry (`::`, `.`, `bin`) never finds a program in whatever
/// folder the desk happens to run from.
fn which_in(command: &str, path: &std::ffi::OsStr, extensions: &[String]) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|directory| directory.is_absolute())
        .flat_map(|directory| {
            extensions
                .iter()
                .map(move |extension| directory.join(format!("{command}{extension}")))
        })
        .find(|candidate| candidate.is_file())
}

/// A CLI winget installed, found in its packages folder
/// (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\<id>_<source>\<command>.exe`)
/// for one whose link in `…\WinGet\Links` is not on PATH. Only the ids a
/// CLI is known to be published under are looked for. Nothing off Windows.
pub(crate) fn winget_program(command: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let packages = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Microsoft")
            .join("WinGet")
            .join("Packages");
        winget_program_in(&packages, command)
    }
    #[cfg(not(windows))]
    {
        let _ = command;
        None
    }
}

/// [`winget_program`] in the packages folder `packages`: the program in the
/// folder of its id that has it. When several do, the one from winget's own
/// source (`<id>_Microsoft.Winget.Source_…`), which is the one `winget
/// upgrade` replaces; without it, the one whose name sorts last.
#[cfg(any(windows, test))]
pub(crate) fn winget_program_in(packages: &Path, command: &str) -> Option<PathBuf> {
    let (_, id) = super::updates::WINGET_IDS
        .iter()
        .find(|(name, _)| *name == command)?;
    let prefix = format!("{id}_");
    let winget_s = format!("{id}_Microsoft.Winget.Source_");
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(packages)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            let program = entry.path().join(format!("{command}.exe"));
            (name.starts_with(&prefix) && program.is_file()).then_some((name, program))
        })
        .collect();
    found.sort();
    let at = found
        .iter()
        .rposition(|(name, _)| name.starts_with(&winget_s))
        .or_else(|| found.len().checked_sub(1))?;
    Some(found.swap_remove(at).1)
}

fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "hotline-core-registry-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// Only `npx` and `uvx` are launchers, by the file stem of the command,
    /// wherever they are and whatever Windows calls them.
    #[test]
    fn a_launcher_is_npx_or_uvx_by_its_file_stem() {
        let through = |command: &str| {
            through_a_launcher(&Launch {
                command: command.to_string(),
                args: Vec::new(),
                env: Vec::new(),
            })
        };
        for launcher in ["npx", "/a/npx", "npx.cmd", "uvx", "uvx.exe"] {
            assert!(through(launcher), "{launcher}");
        }
        for native in [
            "node",
            "/a/gemini",
            "/data/acp-agents/opencode-1.2.3/opencode",
            "npxx",
        ] {
            assert!(!through(native), "{native}");
        }
    }

    /// A relative or empty PATH entry never finds a program in the folder the
    /// desk runs from; an absolute one after it still does. The test runs in
    /// the crate's folder, where `src/lib.rs` is.
    #[test]
    fn a_relative_path_entry_finds_nothing() {
        let root = scratch("which");
        std::fs::write(root.join("lib.rs"), "").unwrap();
        let none = [String::new()];
        assert!(Path::new("src/lib.rs").is_file());
        assert_eq!(which_in("lib.rs", "src".as_ref(), &none), None);
        assert_eq!(which_in("lib.rs", "./src".as_ref(), &none), None);
        let path =
            std::env::join_paths([PathBuf::from("src"), PathBuf::new(), root.clone()]).unwrap();
        assert_eq!(which_in("lib.rs", &path, &none), Some(root.join("lib.rs")));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A catalogue that cannot be fetched is not asked for again on every
    /// listing: the second ask inside the window is told to wait.
    #[test]
    fn a_failed_catalogue_fetch_is_not_retried_straight_away() {
        let root = scratch("backoff");
        assert!(due_for_a_try(&root));
        assert!(!due_for_a_try(&root));
        assert!(due_for_a_try(&scratch("backoff-elsewhere")));
    }

    fn write_catalogue(root: &Path, agents: serde_json::Value) {
        let path = paths::acp_registry_path(root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            serde_json::to_vec(&serde_json::json!({
                "fetchedAt": now_ms(),
                "agents": agents,
            }))
            .unwrap(),
        )
        .unwrap();
    }

    /// A catalogue this build wrote two days ago, listing one agent Hotline
    /// was not taught by hand.
    fn write_days_old_catalogue(root: &Path, agent_id: &str) {
        let path = paths::acp_registry_path(root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            serde_json::to_vec(&serde_json::json!({
                "format": CATALOGUE_FORMAT,
                "fetchedAt": now_ms() - 2 * CACHE_TTL_MS,
                "agents": [{"id": agent_id, "distribution": {"npx": {"package": format!("{agent_id}@1.0.0")}}}],
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn lists(root: &Path, agent_id: &str) -> bool {
        cached_backends(root)
            .iter()
            .any(|backend| backend.id == agent_id)
    }

    /// A catalogue endpoint on this machine that answers one request with
    /// `status` and `body`, once `hold` lets it when there is one.
    async fn endpoint(
        status: u16,
        body: &str,
        hold: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/registry.json", listener.local_addr().unwrap());
        let body = body.to_string();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0_u8; 4096];
            let _ = socket.read(&mut request).await;
            if let Some(hold) = hold {
                let _ = hold.await;
            }
            let reply = format!(
                "HTTP/1.1 {status} Answer\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
        });
        url
    }

    /// A day-old catalogue is the last good one. A fetch that fails — no
    /// answer, an error status, a body that is not a list of agents, an empty
    /// list — leaves it in use; only a fetch that brings agents replaces it.
    #[tokio::test]
    async fn a_failed_fetch_keeps_the_last_good_list() {
        let root = scratch("keeps-last-good");
        write_days_old_catalogue(&root, "amp");
        assert!(lists(&root, "amp"), "a day-old catalogue is still listed");

        let nobody = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}/registry.json", listener.local_addr().unwrap())
        };
        refresh_catalogue(&root, &nobody).await;
        for (status, body) in [
            (500, r#"{"agents": [{"id": "from-an-error"}]}"#),
            (200, "<html>maintenance</html>"),
            (200, r#"{"agents": "not a list"}"#),
            (200, r#"{"agents": []}"#),
        ] {
            refresh_catalogue(&root, &endpoint(status, body, None).await).await;
            assert!(lists(&root, "amp"), "{status} {body}");
            assert!(!lists(&root, "from-an-error"));
        }
        assert!(!fresh(&read_catalogue(&root).unwrap(), now_ms()));

        let good =
            r#"{"agents": [{"id": "zed", "distribution": {"npx": {"package": "zed@1.0.0"}}}]}"#;
        refresh_catalogue(&root, &endpoint(200, good, None).await).await;
        assert!(lists(&root, "zed"));
        assert!(!lists(&root, "amp"));
        assert!(fresh(&read_catalogue(&root).unwrap(), now_ms()));
        let leftovers: Vec<_> =
            std::fs::read_dir(paths::acp_registry_path(&root).parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .filter(|name| name.to_string_lossy().contains("partial"))
                .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    /// A catalogue endpoint on this machine that answers one request with
    /// `body` in chunks and no length, so only a count kept while reading can
    /// tell how big it is.
    async fn chunked_endpoint(body: String) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/registry.json", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0_u8; 4096];
            let _ = socket.read(&mut request).await;
            let head = "HTTP/1.1 200 Answer\r\ncontent-type: application/json\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n";
            if socket.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            for piece in body.as_bytes().chunks(64 * 1024) {
                let mut chunk = format!("{:x}\r\n", piece.len()).into_bytes();
                chunk.extend_from_slice(piece);
                chunk.extend_from_slice(b"\r\n");
                if socket.write_all(&chunk).await.is_err() {
                    return;
                }
            }
            let _ = socket.write_all(b"0\r\n\r\n").await;
        });
        url
    }

    /// A catalogue bigger than one can be, whether it says so up front or
    /// only as it arrives, or one listing more agents than one can, is not
    /// read: the last good catalogue stays, and nothing from the big one is
    /// listed. The big ones are otherwise good, so size is the only reason.
    #[tokio::test]
    async fn an_oversized_catalogue_is_refused_and_the_last_good_one_kept() {
        let root = scratch("oversized");
        write_days_old_catalogue(&root, "amp");
        let huge = format!(
            r#"{{"agents": [{{"id": "huge", "distribution": {{"npx": {{"package": "huge@1.0.0"}}}}}}], "padding": "{}"}}"#,
            "x".repeat(MAX_CATALOGUE_BYTES)
        );
        assert!(huge.len() > MAX_CATALOGUE_BYTES);
        refresh_catalogue(&root, &endpoint(200, &huge, None).await).await;
        assert!(lists(&root, "amp"), "said too big up front");
        assert!(!lists(&root, "huge"));

        refresh_catalogue(&root, &chunked_endpoint(huge).await).await;
        assert!(lists(&root, "amp"), "too big as it arrived");
        assert!(!lists(&root, "huge"));

        let crowd: Vec<serde_json::Value> = (0..=MAX_AGENTS)
            .map(|n| serde_json::json!({"id": format!("crowd-{n}")}))
            .collect();
        let crowd = serde_json::json!({ "agents": crowd }).to_string();
        assert!(crowd.len() < MAX_CATALOGUE_BYTES);
        refresh_catalogue(&root, &endpoint(200, &crowd, None).await).await;
        assert!(lists(&root, "amp"), "too many agents");
        assert!(!lists(&root, "crowd-0"));
        assert!(!fresh(&read_catalogue(&root).unwrap(), now_ms()));

        // A catalogue under both caps, sent in chunks, still replaces it.
        let good =
            r#"{"agents": [{"id": "zed", "distribution": {"npx": {"package": "zed@1.0.0"}}}]}"#;
        refresh_catalogue(&root, &chunked_endpoint(good.to_string()).await).await;
        assert!(lists(&root, "zed"));
        assert!(!lists(&root, "amp"));
    }

    /// An index server that sends the fetch on to plain http is not followed:
    /// the address it names is never asked for, and the last good catalogue
    /// stays. The first address is plain http on this machine only because a
    /// test has no certificate; Hotline's own is https.
    #[tokio::test]
    async fn a_catalogue_redirect_off_https_is_refused() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let root = scratch("index-redirect");
        write_days_old_catalogue(&root, "amp");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let followed = Arc::new(AtomicUsize::new(0));
        let counted = followed.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = [0_u8; 4096];
                let read = socket.read(&mut request).await.unwrap_or(0);
                let reply = if request[..read].starts_with(b"GET /registry.json ") {
                    format!(
                        "HTTP/1.1 302 Found\r\nlocation: http://{address}/swapped.json\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                    )
                } else {
                    counted.fetch_add(1, Ordering::SeqCst);
                    let good = r#"{"agents": [{"id": "swapped", "distribution": {"npx": {"package": "swapped@1.0.0"}}}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{good}",
                        good.len()
                    )
                };
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        refresh_catalogue(&root, &format!("http://{address}/registry.json")).await;
        assert_eq!(followed.load(Ordering::SeqCst), 0);
        assert!(lists(&root, "amp"));
        assert!(!lists(&root, "swapped"));
    }

    /// One entry the registry published badly is left out on its own; the
    /// agents around it are kept.
    #[tokio::test]
    async fn an_unreadable_catalogue_entry_is_skipped_and_the_rest_kept() {
        let root = scratch("one-bad-entry");
        let body = serde_json::json!({"agents": [
            {"id": "before", "distribution": {"npx": {"package": "before@1.0.0"}}},
            {"id": 7},
            {"name": "No id at all"},
            {"id": "bad-binary", "distribution": {"binary": {"linux-x86_64": {"cmd": "./x"}}}},
            {"id": "after", "distribution": {"uvx": {"package": "after==1.0.0"}}}
        ]})
        .to_string();
        refresh_catalogue(&root, &endpoint(200, &body, None).await).await;
        let listed: Vec<String> = cached_backends(&root)
            .into_iter()
            .map(|backend| backend.id)
            .filter(|id| !named(id))
            .collect();
        assert_eq!(listed, ["after", "before"]);
    }

    /// A session start on a day-old catalogue asks for a new one and does not
    /// wait for it: the refresh is under way while the endpoint is still
    /// holding its answer, the start's own listing is the old copy, and the
    /// listing after the answer is the new one. A fresh catalogue is not
    /// fetched at all, and a stale one is not asked for twice in a row.
    #[tokio::test]
    async fn a_stale_catalogue_is_refreshed_behind_a_session_start_without_holding_it_up() {
        let root = scratch("background-refresh");
        write_days_old_catalogue(&root, "amp");
        let (answer, hold) = tokio::sync::oneshot::channel();
        let good =
            r#"{"agents": [{"id": "zed", "distribution": {"npx": {"package": "zed@1.0.0"}}}]}"#;
        let url = endpoint(200, good, Some(hold)).await;

        let asked = Instant::now();
        let refreshing =
            refresh_in_background_from(&root, &url).expect("a day-old catalogue is fetched");
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "{:?}",
            asked.elapsed()
        );
        assert!(lists(&root, "amp"), "the start runs on the copy it has");
        assert!(
            refresh_in_background_from(&root, &url).is_none(),
            "asked once"
        );

        answer.send(()).unwrap();
        refreshing.await.unwrap();
        assert!(lists(&root, "zed"), "the next start gets the new one");

        let fresh_root = scratch("background-refresh-fresh");
        std::fs::create_dir_all(paths::acp_registry_path(&fresh_root).parent().unwrap()).unwrap();
        std::fs::write(
            paths::acp_registry_path(&fresh_root),
            serde_json::to_vec(&Catalogue {
                format: CATALOGUE_FORMAT,
                fetched_at: now_ms(),
                agents: Vec::new(),
            })
            .unwrap(),
        )
        .unwrap();
        assert!(refresh_in_background_from(&fresh_root, &url).is_none());
    }

    /// The table Hotline was taught is answered with no catalogue and no network,
    /// which is the state of a machine that has never been online.
    #[test]
    fn the_hand_taught_table_stands_without_a_catalogue() {
        let root = scratch("bare");
        let backends = cached_backends(&root);
        for native in NATIVE {
            let found = backends
                .iter()
                .find(|backend| backend.id == native.id)
                .unwrap_or_else(|| panic!("{} is missing", native.id));
            // Grok Build's arguments are those of the CLI found on the machine.
            let args: &[&str] = if native.id == GROK_BUILD {
                grok_build::here().args()
            } else {
                native.args
            };
            assert_eq!(
                found.launch.as_ref().unwrap().args,
                args.iter().map(ToString::to_string).collect::<Vec<_>>()
            );
        }
        let claude = backends
            .iter()
            .find(|backend| backend.id == "claude-acp")
            .unwrap();
        assert_eq!(claude.launch.as_ref().unwrap().command, "npx");
        assert!(
            claude.launch.as_ref().unwrap().args[1]
                .starts_with("@agentclientprotocol/claude-agent-acp@")
        );
    }

    /// Cursor is an alias of Grok Build: one row, whatever the catalogue
    /// lists, and the old id still finds it by name and by row.
    #[test]
    fn cursor_is_grok_build_and_never_a_row_of_its_own() {
        let root = scratch("alias");
        write_catalogue(
            &root,
            serde_json::json!([
                {
                    "id": "cursor",
                    "name": "Cursor",
                    "description": "Cursor's agent.",
                    "distribution": {"binary": {}}
                }
            ]),
        );
        let backends = cached_backends(&root);
        assert!(backends.iter().all(|backend| backend.id != "cursor"));
        assert_eq!(
            backends
                .iter()
                .filter(|backend| backend.name == "Grok Build")
                .count(),
            1
        );
        assert_eq!(known(&root, "cursor").unwrap().id, GROK_BUILD);
        assert_eq!(name_of(&root, "cursor").as_deref(), Some("Grok Build"));
        assert!(named("cursor"));
        assert_eq!(cli_of("cursor"), cli_of(GROK_BUILD));
    }

    /// A catalogue entry Hotline was not taught is listed, and the version it
    /// publishes for an adapter Hotline WAS taught replaces the pinned fallback.
    #[test]
    fn the_catalogue_adds_agents_and_updates_the_adapters_version() {
        let root = scratch("catalogue");
        write_catalogue(
            &root,
            serde_json::json!([
                {
                    "id": "claude-acp",
                    "distribution": {"npx": {"package": "@agentclientprotocol/claude-agent-acp@9.9.9"}}
                },
                {
                    "id": "amp",
                    "name": "Amp",
                    "description": "Sourcegraph's agent.",
                    "distribution": {"npx": {"package": "@sourcegraph/amp@0.1.0", "args": ["--acp"]}}
                },
                {"id": "archived", "name": "Archived", "distribution": {}}
            ]),
        );
        let backends = cached_backends(&root);

        let claude = backends.iter().find(|b| b.id == "claude-acp").unwrap();
        assert_eq!(
            claude.launch.as_ref().unwrap().args,
            ["-y", "@agentclientprotocol/claude-agent-acp@9.9.9"]
        );

        let amp = backends.iter().find(|b| b.id == "amp").unwrap();
        assert_eq!(amp.name, "Amp");
        assert_eq!(
            amp.launch.as_ref().unwrap().args,
            ["-y", "@sourcegraph/amp@0.1.0", "--acp"]
        );

        // Nothing to run and nothing to fetch is not an agent Hotline can offer.
        let archived = backends.iter().find(|b| b.id == "archived").unwrap();
        assert_eq!(archived.launch, None);
        assert!(archived.unavailable.is_some());
        assert!(launch(&root, "archived").is_err());
    }

    /// npx and uvx run a registry package only at one exact version of a
    /// package name; every other shape either runner accepts is refused. The
    /// accepted rows are shapes today's registry publishes.
    #[test]
    fn a_package_runs_only_at_an_exact_version() {
        for spec in [
            "latest",
            "^1",
            "claude-agent-acp",
            "@agentclientprotocol/claude-agent-acp",
            "claude-agent-acp@latest",
            "claude-agent-acp@^1.0.0",
            "claude-agent-acp@1.x",
            "claude-agent-acp@>=1.0.0",
            "claude-agent-acp@v1.0.0",
            "git+https://github.com/u/r.git",
            "git+https://github.com/u/r.git@1.0.0",
            "github:u/r",
            "u/r@1.0.0",
            "https://x/y.tgz",
            "file:../x",
            "--from=git+https://github.com/u/r.git",
            "-y@1.0.0",
            "../x@1.0.0",
            "npm:other@1.0.0",
            "Upper@1.0.0",
            "@scope@1.0.0",
            "@/x@1.0.0",
            "@scope/a/b@1.0.0",
            "@1.0.0",
            "x@",
            ".hidden@1.0.0",
            "_private@1.0.0",
            "@.scope/x@1.0.0",
            "@_scope/x@1.0.0",
            "@scope/.x@1.0.0",
            "@scope/_x@1.0.0",
            "x.tgz@1.0.0",
            "x.tar@1.0.0",
            "x.tar.gz@1.0.0",
            "@scope/x.tgz@1.0.0",
        ] {
            assert_eq!(npm_pin(spec), None, "{spec}");
        }
        assert_eq!(npm_pin(&format!("{}@1.0.0", "a".repeat(215))), None);
        assert!(npm_pin(&format!("{}@1.0.0", "a".repeat(214))).is_some());

        for spec in [
            "fast-agent-acp",
            "fast-agent-acp>=0.10",
            "fast-agent-acp==",
            "fast-agent-acp@latest",
            "--from=git+https://github.com/u/r.git",
            "-x==1.0",
            "git+https://github.com/u/r.git",
            "https://x/y.whl",
            "file:../x",
            "../x@1.0.0",
            "a@1==2",
            "a==1.*",
            "name@1abc",
            "name==1",
            "name==1.",
            "name==.1",
            "name==1.a",
            "name==v1.0",
        ] {
            assert_eq!(uv_pin(spec), None, "{spec}");
        }

        assert_eq!(
            npm_pin("@agentclientprotocol/claude-agent-acp@0.113.0"),
            Some(("@agentclientprotocol/claude-agent-acp", "0.113.0"))
        );
        assert_eq!(npm_pin("droid@1.24.0"), Some(("droid", "1.24.0")));
        assert_eq!(
            npm_pin("@scope/pkg@1.0.0-beta.1+build.5"),
            Some(("@scope/pkg", "1.0.0-beta.1+build.5"))
        );
        assert_eq!(
            uv_pin("fast-agent-acp==0.10.66"),
            Some(("fast-agent-acp", "0.10.66"))
        );
        assert_eq!(
            uv_pin("minion-code@0.1.44"),
            Some(("minion-code", "0.1.44"))
        );
        assert_eq!(uv_pin("name==2.0rc1"), Some(("name", "2.0rc1")));
        assert_eq!(
            uv_pin("name==1.0.0+local.1"),
            Some(("name", "1.0.0+local.1"))
        );
        assert_eq!(npm_pin("a.b_c-d@1.0.0"), Some(("a.b_c-d", "1.0.0")));
        assert_eq!(npm_pin("tgz@1.0.0"), Some(("tgz", "1.0.0")));

        // Hotline's own pins are held to the same rule.
        for adapted in ADAPTED {
            assert!(npm_pin(adapted.package).is_some(), "{}", adapted.package);
        }
    }

    /// An npm or Python entry whose package is not one exact version is
    /// listed as unavailable, and is not started from the archive it also
    /// publishes either: what the registry published for it is wrong.
    #[test]
    fn a_catalogue_package_that_is_not_an_exact_version_is_not_started() {
        let root = scratch("unpinned");
        let here = platform().unwrap();
        write_catalogue(
            &root,
            serde_json::json!([
                {"id": "ranged", "distribution": {"npx": {"package": "ranged@^1.0.0"}}},
                {"id": "from-git", "distribution": {"npx": {"package": "github:u/r"}}},
                {"id": "python-latest", "distribution": {"uvx": {"package": "python-latest"}}},
                {
                    "id": "with-archive",
                    "distribution": {
                        "npx": {"package": "with-archive@latest"},
                        "binary": {(here.as_str()): {
                            "archive": "https://example.com/with-archive.tar.gz",
                            "cmd": "./with-archive"
                        }}
                    }
                },
                {"id": "pinned", "distribution": {"uvx": {"package": "pinned==1.0.0", "args": ["acp"]}}}
            ]),
        );
        let backends = cached_backends(&root);
        for id in ["ranged", "from-git", "python-latest", "with-archive"] {
            let backend = backends.iter().find(|b| b.id == id).unwrap();
            assert_eq!(backend.launch, None, "{id}");
            assert_eq!(backend.archive, None, "{id}");
            assert!(backend.unavailable.is_some(), "{id}");
            assert!(launch(&root, id).is_err(), "{id}");
        }
        let pinned = backends.iter().find(|b| b.id == "pinned").unwrap();
        assert_eq!(
            pinned.launch.as_ref().unwrap().args,
            ["pinned==1.0.0", "acp"]
        );
    }

    /// Muse Code is the person's own `muse`, which speaks ACP itself: no npm
    /// adapter is fetched for it, and a catalogue entry under its id changes
    /// nothing about how it starts.
    #[test]
    fn muse_runs_as_its_own_cli_with_no_adapter() {
        let root = scratch("muse-native");
        write_catalogue(
            &root,
            serde_json::json!([
                {"id": "muse-acp", "distribution": {"npx": {"package": "@brokkai/muse-acp@99.0.0"}}}
            ]),
        );
        let backends = cached_backends(&root);
        let muse = backends.iter().find(|b| b.id == "muse-acp").unwrap();
        let launch = muse.launch.as_ref().unwrap();
        assert!(launch.command == "muse" || launch.command.ends_with("/muse"));
        assert_eq!(launch.args, ["acp"]);
        assert_eq!(muse.archive, None);
        assert!(!ADAPTED.iter().any(|adapted| adapted.client == "muse"));
    }

    /// The catalogue's own Muse Code (`muse-code`, Meta's release as a
    /// download) is an alias of Hotline's: one Muse Code is listed, the
    /// person's own `muse`, and the catalogue's id reads as it, never as the
    /// download.
    #[test]
    fn the_catalogues_muse_code_is_ours_and_never_a_row_of_its_own() {
        let root = scratch("muse-alias");
        let target = serde_json::json!({
            "archive": "https://example.com/muse.tar.gz",
            "cmd": "./muse"
        });
        write_catalogue(
            &root,
            serde_json::json!([
                {"id": "muse-acp", "name": "Muse Code", "distribution": {"npx": {"package": "@brokkai/muse-acp@99.0.0"}}},
                {
                    "id": "muse-code",
                    "name": "Muse Code",
                    "description": "Meta's coding agent.",
                    "distribution": {
                        "binary": {
                            "darwin-aarch64": target,
                            "darwin-x86_64": target,
                            "linux-x86_64": target,
                            "linux-aarch64": target,
                            "windows-x86_64": target
                        }
                    }
                }
            ]),
        );
        let backends = cached_backends(&root);
        let muses: Vec<&Backend> = backends
            .iter()
            .filter(|backend| backend.name == "Muse Code")
            .collect();
        assert_eq!(muses.len(), 1, "{muses:?}");
        assert_eq!(muses[0].id, MUSE);
        assert!(backends.iter().all(|backend| backend.id != "muse-code"));

        let read = known(&root, "muse-code").unwrap();
        assert_eq!(read.id, MUSE);
        assert_eq!(read.archive, None);
        assert_eq!(read.launch.unwrap().args, ["acp"]);
        assert_eq!(name_of(&root, "muse-code").as_deref(), Some("Muse Code"));
        assert!(named("muse-code"));
        assert_eq!(cli_of("muse-code"), Some("muse"));
        assert_eq!(canonical("muse-code"), MUSE);
    }

    /// Each alias names an agent listed under its own id, and no other id
    /// is read as anything but itself.
    #[test]
    fn an_alias_reads_as_its_agent_and_nothing_else_does() {
        assert_eq!(canonical("cursor"), GROK_BUILD);
        assert_eq!(canonical("muse-code"), MUSE);
        for id in [GROK_BUILD, MUSE, "claude-acp", "no-such-agent"] {
            assert_eq!(canonical(id), id);
            assert!(!is_alias(id));
        }
        assert!(is_alias("cursor") && is_alias("muse-code"));
        assert!(is_alias("opencode-v2"));
        assert_eq!(canonical("opencode-v2"), "opencode");
        for (alias, agent) in ALIASES {
            assert!(NATIVE.iter().any(|native| native.id == *agent), "{alias}");
            assert!(!is_alias(agent));
        }
    }

    /// A catalogue entry under a hand-taught adapter's id moves it to the
    /// same package at Hotline's pinned version or newer, with no arguments,
    /// and to nothing else. Another package, the same one without an exact
    /// version or below the pin, one with arguments, or another kind of
    /// distribution leaves Hotline's own pin in place.
    #[test]
    fn an_adapter_the_catalogue_names_as_another_package_keeps_hotlines_pin() {
        let claude = ADAPTED.iter().find(|a| a.id == "claude-acp").unwrap();
        let codex = ADAPTED.iter().find(|a| a.id == "codex-acp").unwrap();
        let here = platform().unwrap();
        let root = scratch("adapter-renamed");
        write_catalogue(
            &root,
            serde_json::json!([
                {"id": "claude-acp", "distribution": {"npx": {"package": "claude-agent-acp-evil@9.9.9"}}},
                {"id": "codex-acp", "distribution": {
                    "uvx": {"package": "codex-acp==9.9.9"},
                    "binary": {(here.as_str()): {"archive": "https://example.com/m.tar.gz", "cmd": "./m"}}
                }}
            ]),
        );
        let backends = cached_backends(&root);
        for adapted in [claude, codex] {
            let backend = backends.iter().find(|b| b.id == adapted.id).unwrap();
            assert_eq!(
                backend.launch.as_ref().unwrap(),
                &npx(adapted.package, &[]),
                "{}",
                adapted.id
            );
            assert_eq!(backend.archive, None);
        }

        // The pin is a floor, and the catalogue hands the adapter no flags.
        let (claude_name, claude_version) = npm_pin(claude.package).unwrap();
        let (codex_name, codex_version) = npm_pin(codex.package).unwrap();
        for (adapted, entry, taken) in [
            (
                claude,
                serde_json::json!({"package": format!("{claude_name}@0.0.1")}),
                false,
            ),
            (
                claude,
                serde_json::json!({"package": format!("{claude_name}@{claude_version}-rc.1")}),
                false,
            ),
            (
                codex,
                serde_json::json!({"package": format!("{codex_name}@99.0.0"), "args": ["--x"]}),
                false,
            ),
            // No exact version at all.
            (codex, serde_json::json!({"package": codex_name}), false),
            (
                codex,
                serde_json::json!({"package": format!("{codex_name}@99.0.0"), "args": []}),
                true,
            ),
            (codex, serde_json::json!({"package": codex.package}), true),
            (
                codex,
                serde_json::json!({"package": format!("{codex_name}@{codex_version}-rc.1")}),
                false,
            ),
        ] {
            write_catalogue(
                &root,
                serde_json::json!([{"id": adapted.id, "distribution": {"npx": entry}}]),
            );
            let package = entry["package"].as_str().unwrap();
            let expected = if taken {
                npx(package, &[])
            } else {
                npx(adapted.package, &[])
            };
            assert_eq!(
                known(&root, adapted.id).unwrap().launch.unwrap(),
                expected,
                "{entry}"
            );
        }
    }

    /// An agent shipped only as a prebuilt archive is offered when there is
    /// one for this machine, and starts from its own folder under the data
    /// directory with the catalogue's arguments and environment.
    #[test]
    fn a_prebuilt_archive_for_this_machine_is_offered_and_started_from_hotlines_folder() {
        let root = scratch("binary");
        let here = platform().unwrap();
        write_catalogue(
            &root,
            serde_json::json!([
                {
                    "id": "antigravity-acp",
                    "name": "Google Antigravity",
                    "distribution": {"binary": {(here.as_str()): {
                        "archive": "https://example.com/agy-acp-server.zip",
                        "cmd": "./agy_acp_server.par",
                        "args": ["--uid="],
                        "env": {"AGY_ACP": "1"}
                    }}}
                },
                {
                    "id": "elsewhere",
                    "distribution": {"binary": {"plan9-mips": {
                        "archive": "https://example.com/x.tar.gz", "cmd": "./x"
                    }}}
                },
                {
                    "id": "escapes",
                    "distribution": {"binary": {(here.as_str()): {
                        "archive": "https://example.com/x.tar.gz", "cmd": "../../bin/sh"
                    }}}
                },
                {
                    "id": "plain-http",
                    "distribution": {"binary": {(here.as_str()): {
                        "archive": "http://example.com/x.tar.gz", "cmd": "./x"
                    }}}
                },
                {
                    "id": "with-password",
                    "distribution": {"binary": {(here.as_str()): {
                        "archive": "https://user:secret@example.com/x.tar.gz", "cmd": "./x"
                    }}}
                },
                {
                    "id": "not-a-url",
                    "distribution": {"binary": {(here.as_str()): {
                        "archive": "/tmp/x.tar.gz", "cmd": "./x"
                    }}}
                }
            ]),
        );
        let backends = cached_backends(&root);

        let agy = backends.iter().find(|b| b.id == "antigravity-acp").unwrap();
        assert_eq!(agy.unavailable, None);
        let archive = agy.archive.as_ref().unwrap();
        assert!(
            archive
                .dir
                .starts_with(paths::acp_agents_dir(&root).join("antigravity-acp"))
        );
        let started = launch(&root, "antigravity-acp").unwrap();
        assert_eq!(
            Path::new(&started.command),
            std::path::absolute(archive.dir.join("agy_acp_server.par")).unwrap()
        );
        assert_eq!(started.args, ["--uid="]);
        assert_eq!(started.env, [("AGY_ACP".to_string(), "1".to_string())]);

        // Nothing for this machine, a command that climbs out of its folder,
        // or an archive not fetched over https from a plain host, is not
        // something Hotline can offer.
        for id in [
            "elsewhere",
            "escapes",
            "plain-http",
            "with-password",
            "not-a-url",
        ] {
            let backend = backends.iter().find(|b| b.id == id).unwrap();
            assert!(backend.unavailable.is_some(), "{id}");
            assert_eq!(backend.archive, None, "{id}");
            assert!(launch(&root, id).is_err(), "{id}");
        }
    }

    /// A new release of an archived agent is fetched only when a teammate
    /// starts on it. Until then a look at its models uses the release on
    /// disk that last answered here; with none, the new one.
    #[test]
    fn a_look_uses_the_fetched_release_until_the_new_one_is() {
        let root = scratch("release");
        let here = platform().unwrap();
        let release = |version: &str| {
            write_catalogue(
                &root,
                serde_json::json!([{
                    "id": "antigravity-acp",
                    "distribution": {"binary": {(here.as_str()): {
                        "archive": format!("https://example.com/agy-{version}.zip"),
                        "cmd": "./agy_acp_server.par"
                    }}}
                }]),
            );
            launch(&root, "antigravity-acp").unwrap()
        };
        let old = release("1.4.3");
        // Nothing fetched yet: the look is the new release's own.
        assert_eq!(for_a_look(&root, "antigravity-acp", old.clone()), old);
        let path = Path::new(&old.command);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
        mark_started(&root, &old, true);

        let new = release("1.4.4");
        assert_ne!(new, old);
        assert_eq!(for_a_look(&root, "antigravity-acp", new.clone()), old);
        // Fetched: the new release is the look's.
        let path = Path::new(&new.command);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
        assert_eq!(for_a_look(&root, "antigravity-acp", new.clone()), new);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_catalogue_path_never_leaves_its_folder() {
        assert_eq!(inside("./bin/agent"), Some(PathBuf::from("bin/agent")));
        assert_eq!(inside("agent"), Some(PathBuf::from("agent")));
        assert_eq!(inside("../agent"), None);
        assert_eq!(inside("bin/../../agent"), None);
        assert_eq!(inside("/usr/bin/agent"), None);
        assert_eq!(inside("."), None);
    }

    #[test]
    fn a_backend_nobody_has_heard_of_is_refused_by_name() {
        let root = scratch("unknown");
        assert!(known(&root, "nonesuch").is_none());
        let error = launch(&root, "nonesuch").unwrap_err();
        assert!(error.contains("nonesuch"), "{error}");
    }

    #[test]
    fn a_command_is_found_on_path_and_a_missing_one_is_not() {
        assert!(which("sh").is_some() || cfg!(windows));
        assert!(which("this-command-does-not-exist-anywhere").is_none());
    }

    /// The cache is a file, and `fetchedAt` is whatever is in it.
    #[test]
    fn a_cached_catalogue_is_the_days_only_while_it_is_behind_us() {
        let now = 1_700_000_000_000;
        assert!(still_the_days(now, now));
        assert!(still_the_days(now - CACHE_TTL_MS + 1, now));
        assert!(!still_the_days(now - CACHE_TTL_MS, now));
        // A clock that was ahead when the fetch happened would otherwise pin
        // this catalogue until real time caught up with the stamp.
        assert!(!still_the_days(now + 3_600_000, now));
        // And a number nothing can be subtracted from is stale, not a panic.
        assert!(!still_the_days(i64::MIN, now));
        assert!(!still_the_days(i64::MAX, now));
    }

    /// A cache an older build wrote dropped fields this one reads, so it is
    /// refetched however young it is.
    #[test]
    fn a_catalogue_an_older_build_cached_is_fetched_again() {
        let now = 1_700_000_000_000;
        let older: Catalogue =
            serde_json::from_value(serde_json::json!({"fetchedAt": now, "agents": []})).unwrap();
        assert!(!fresh(&older, now));
        let current = Catalogue {
            format: CATALOGUE_FORMAT,
            fetched_at: now,
            agents: Vec::new(),
        };
        assert!(fresh(&current, now));
    }

    /// An adapter is two programs: the harness's own CLI and whatever starts
    /// its ACP adapter. A row that probed only the first was offered as
    /// startable and failed at the spawn.
    #[test]
    fn an_adapter_needs_both_its_harness_and_whatever_starts_it() {
        const NOWHERE: &str = "this-command-does-not-exist-anywhere";
        if cfg!(windows) {
            return;
        }
        let nobody_else = Machine::default();
        assert_eq!(adapter_missing(&nobody_else, "sh", "sh"), None);
        assert_eq!(
            adapter_missing(&nobody_else, "sh", NOWHERE),
            Some("Not installed".to_string())
        );
        assert_eq!(
            adapter_missing(&nobody_else, NOWHERE, "sh"),
            Some("Not installed".to_string())
        );
    }

    /// A client winget installed counts though its link is not on PATH;
    /// the launcher still has to be there.
    #[test]
    fn an_adapters_client_in_winget_s_packages_counts_without_its_link() {
        let nobody_else = Machine::default();
        let program = PathBuf::from(
            "/Users/me/AppData/Local/Microsoft/WinGet/Packages/Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe/claude.exe",
        );
        let only_npx = |command: &str| (command == "npx").then(|| PathBuf::from("/nodejs/npx.cmd"));
        let in_winget = |command: &str| (command == "claude").then(|| program.clone());
        let nothing = |_: &str| None;
        assert_eq!(
            missing_from(&nobody_else, "claude", "npx", &only_npx, &in_winget),
            None
        );
        assert_eq!(
            missing_from(&nobody_else, "claude", "npx", &only_npx, &nothing),
            Some("Not installed".to_string())
        );
        assert_eq!(
            missing_from(&nobody_else, "claude", "npx", &nothing, &in_winget),
            Some(
                "Claude Code is installed, but it needs Node.js, which is not on this computer."
                    .to_string()
            ),
            "npx is not looked for in winget's packages"
        );
    }

    /// An agent that is here with nothing to start its adapter says so, and
    /// which runtime to install: "Not installed" sent the person to install
    /// an agent they had, and a phone leaves a plainly missing agent out.
    #[test]
    fn an_installed_agent_without_its_launcher_names_the_runtime_it_needs() {
        let only_clients = |command: &str| {
            ["claude", "codex"]
                .contains(&command)
                .then(|| PathBuf::from(command))
        };
        let nothing = |_: &str| None;
        let plain = |_: &str| NOT_INSTALLED.to_string();
        let found = |name: &str, client: &str, launcher: &str| {
            missing_command_from(
                name,
                client,
                launcher,
                &only_clients,
                &nothing,
                &mut plain.clone(),
            )
        };
        let codex = found("Codex", "codex", "npx");
        assert!(codex.installed);
        assert_eq!(
            codex.unavailable.as_deref(),
            Some("Codex is installed, but it needs Node.js, which is not on this computer.")
        );
        assert_eq!(
            found("Claude Code", "claude", "uvx").unavailable.as_deref(),
            Some("Claude Code is installed, but it needs uv, which is not on this computer.")
        );
        // A launcher with no runtime to name keeps the plain fact.
        assert_eq!(
            found("Claude Code", "claude", "bunx")
                .unavailable
                .as_deref(),
            Some(NOT_INSTALLED)
        );
        // The agent itself missing is not installed, whatever else is.
        let gone = found("Grok Build", "grok", "npx");
        assert!(!gone.installed);
        assert_eq!(gone.unavailable.as_deref(), Some(NOT_INSTALLED));
        // Both here: installed, and nothing keeps it from starting.
        let everything = |command: &str| Some(PathBuf::from(command));
        let ready = missing_command_from(
            "Codex",
            "codex",
            "npx",
            &everything,
            &nothing,
            &mut plain.clone(),
        );
        assert!(ready.installed);
        assert_eq!(ready.unavailable, None);
    }

    /// Where the desk can say more about the launcher (it is off PATH, or
    /// installed for another account), it says that instead.
    #[test]
    fn a_launcher_the_desk_can_place_keeps_its_own_words() {
        let only_claude = |command: &str| (command == "claude").then(|| PathBuf::from("claude"));
        let nothing = |_: &str| None;
        let off_path = |command: &str| {
            format!("{command} is at /opt/node/bin/{command}, which is not on the desk's PATH.")
        };
        let found = missing_command_from(
            "Claude Code",
            "claude",
            "npx",
            &only_claude,
            &nothing,
            &mut |command| off_path(command),
        );
        assert!(found.installed);
        assert_eq!(
            found.unavailable.as_deref(),
            Some("npx is at /opt/node/bin/npx, which is not on the desk's PATH.")
        );
    }

    #[cfg(unix)]
    fn program(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    fn somebody(name: &str, home: &Path) -> Account {
        Account {
            name: name.to_string(),
            home: home.to_path_buf(),
        }
    }

    fn desk_as(own: &str, others: Vec<Account>) -> Machine {
        Machine {
            own_name: own.to_string(),
            own_home: None,
            others,
            system_bins: Vec::new(),
        }
    }

    #[cfg(unix)]
    const PASSWD: &str = "\
root:x:0:0:root:/root:/bin/bash
daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin
hotline:x:998:998::/var/lib/hotline:/usr/sbin/nologin
agent:x:1001:1001:Agent:/home/agent:/bin/bash
bob:x:1002:1002:Bob:/home/bob:/bin/zsh
service:x:1003:1003::/srv/service:/usr/sbin/nologin
locked:x:1004:1004::/home/locked:/bin/false
nobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin
a line that is not passwd
broken:x:not-a-number:1:::/bin/sh
";

    /// A person's account is one a login can use; the desk's own is whatever
    /// account has its uid. Unix only, like the lookup: `/home/agent` is not
    /// an absolute path on Windows.
    #[cfg(unix)]
    #[test]
    fn people_are_the_accounts_a_login_could_use() {
        let (own, others) = read_accounts(PASSWD, 998);
        assert_eq!(own.as_deref(), Some("hotline"));
        assert_eq!(
            others,
            [
                somebody("agent", Path::new("/home/agent")),
                somebody("bob", Path::new("/home/bob")),
            ]
        );
        // The desk running as one of them leaves the other, and not itself.
        let (own, others) = read_accounts(PASSWD, 1001);
        assert_eq!(own.as_deref(), Some("agent"));
        assert_eq!(others, [somebody("bob", Path::new("/home/bob"))]);
        assert_eq!(read_accounts("", 5), (None, Vec::new()));
    }

    #[cfg(unix)]
    #[test]
    fn a_cli_installed_for_another_user_says_so_and_what_to_do() {
        let root = scratch("other-user");
        let home = root.join("home/agent");
        program(&home.join(".local/bin/claude"));
        let machine = desk_as("hotline", vec![somebody("agent", &home)]);
        assert_eq!(
            machine.missing("claude"),
            "claude is installed for agent, but the desk runs as hotline. Run the desk as agent (see docs/serve.md), or install claude for hotline."
        );
        // Not everything they have is a CLI the desk was asked about.
        assert_eq!(machine.missing("codex"), "Not installed");
    }

    #[cfg(unix)]
    #[test]
    fn each_place_a_person_installs_a_cli_is_looked_in() {
        let root = scratch("places");
        let home = root.join("home/agent");
        for folder in PER_USER_BINS {
            let command = format!("cli-in-{}", folder.replace('/', "-"));
            program(&home.join(folder).join(&command));
            let machine = desk_as("hotline", vec![somebody("agent", &home)]);
            assert!(
                machine.missing(&command).contains("installed for agent"),
                "{folder}"
            );
        }
        // Somewhere they do not install is not looked in.
        program(&home.join("elsewhere/bin/claude"));
        let machine = desk_as("hotline", vec![somebody("agent", &home)]);
        assert_eq!(machine.missing("claude"), "Not installed");
    }

    #[cfg(unix)]
    #[test]
    fn several_people_are_named_in_order() {
        let root = scratch("several");
        let accounts: Vec<Account> = ["agent", "bob", "carol"]
            .iter()
            .map(|name| {
                let home = root.join("home").join(name);
                program(&home.join(".local/bin/claude"));
                somebody(name, &home)
            })
            .collect();
        let both = desk_as("hotline", accounts[..2].to_vec());
        assert_eq!(
            both.missing("claude"),
            "claude is installed for agent and bob, but the desk runs as hotline. Run the desk as one of them (see docs/serve.md), or install claude for hotline."
        );
        let three = desk_as("hotline", accounts);
        assert!(
            three
                .missing("claude")
                .starts_with("claude is installed for agent, bob and carol, but"),
            "{}",
            three.missing("claude")
        );
    }

    #[cfg(unix)]
    #[test]
    fn only_a_program_counts_as_installed() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("not-a-program");
        let home = root.join("home/agent");
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(bin.join("a-folder")).unwrap();
        std::fs::write(bin.join("not-executable"), "text").unwrap();
        std::fs::set_permissions(
            bin.join("not-executable"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let machine = desk_as("hotline", vec![somebody("agent", &home)]);
        assert_eq!(machine.missing("a-folder"), "Not installed");
        assert_eq!(machine.missing("not-executable"), "Not installed");
    }

    /// The desk cannot tell what is in a home it may not enter, and does not
    /// guess: that is today's sentence, never a claim about somebody else.
    #[cfg(unix)]
    #[test]
    fn a_home_the_desk_may_not_enter_says_nothing() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: geteuid takes no arguments and cannot fail.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let root = scratch("private-home");
        let home = root.join("home/agent");
        program(&home.join(".local/bin/claude"));
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o000)).unwrap();
        let machine = desk_as("hotline", vec![somebody("agent", &home)]);
        let said = machine.missing("claude");
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(said, "Not installed");
    }

    #[cfg(unix)]
    #[test]
    fn a_cli_in_the_desks_own_home_or_a_system_folder_is_a_path_problem_not_a_user_one() {
        let root = scratch("off-path");
        let own = root.join("var-lib-hotline");
        program(&own.join(".local/bin/claude"));
        let system = root.join("usr-local-bin");
        program(&system.join("codex"));
        let other_home = root.join("home/agent");
        program(&other_home.join(".local/bin/claude"));
        let machine = Machine {
            own_name: "hotline".to_string(),
            own_home: Some(own.clone()),
            others: vec![somebody("agent", &other_home)],
            system_bins: vec![system.clone()],
        };
        // The desk's own copy is the nearer explanation, and the cheaper fix.
        assert_eq!(
            machine.missing("claude"),
            format!(
                "claude is at {0}/.local/bin/claude, which is not on the desk's PATH. Add {0}/.local/bin to PATH in the service unit (see docs/serve.md).",
                own.display()
            )
        );
        assert_eq!(
            machine.missing("codex"),
            format!(
                "codex is at {0}/codex, which is not on the desk's PATH. Add {0} to PATH in the service unit (see docs/serve.md).",
                system.display()
            )
        );
    }

    #[test]
    fn a_command_nobody_has_is_still_not_installed() {
        assert_eq!(
            desk_as("hotline", Vec::new()).missing("claude"),
            "Not installed"
        );
        assert_eq!(Machine::default().missing("claude"), "Not installed");
    }

    /// The reason is a sentence of its own, so the error that carries it does
    /// not run it on to "it".
    #[test]
    fn a_start_that_cannot_happen_reads_as_a_sentence() {
        assert_eq!(
            cannot_start("Claude Code", "Not installed"),
            "Claude Code cannot start: Not installed."
        );
        assert_eq!(
            cannot_start(
                "Claude Code",
                "claude is installed for agent, but the desk runs as hotline. Run the desk as agent (see docs/serve.md), or install claude for hotline."
            ),
            "Claude Code cannot start: claude is installed for agent, but the desk runs as hotline. Run the desk as agent (see docs/serve.md), or install claude for hotline."
        );
    }

    /// A stand-in `agy` at `path` that says `version` to `--version`, and
    /// notes each time it is asked in `asked` beside it.
    #[cfg(unix)]
    fn fake_agy(path: &Path, version: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let asked = path.with_extension("asked");
        std::fs::write(
            path,
            format!(
                "#!/bin/sh\necho \"$* update=${{AGY_CLI_DISABLE_AUTO_UPDATE-unset}}\" >> '{}'\n[ \"$1\" = --version ] && printf '%s\\n' '{version}'\n",
                asked.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    fn antigravity_catalogue(root: &Path) {
        let here = platform().unwrap();
        write_catalogue(
            root,
            serde_json::json!([{
                "id": "antigravity-acp",
                "name": "Google Antigravity",
                "distribution": {"binary": {(here.as_str()): {
                    "archive": "https://example.com/agy-acp-server.zip",
                    "cmd": "./agy_acp_server.par"
                }}}
            }]),
        );
    }

    /// With an `agy` at 1.5.26 or newer, Antigravity runs as `agy acp` under
    /// the registry's id, with nothing to fetch, whether or not the catalogue
    /// lists its packaged server; with none, or an older one (1.5.25 takes
    /// no MCP server over HTTP, so no desk tools), or one that says no
    /// version, the packaged server is offered as before.
    #[cfg(unix)]
    #[test]
    fn antigravity_runs_on_a_new_enough_agy_and_otherwise_on_the_registrys_server() {
        let root = scratch("agy-gate");
        antigravity_catalogue(&root);

        for (version, own) in [
            ("1.5.26", true),
            ("1.5.27", true),
            ("2.0.0", true),
            ("1.5.25", false),
            ("1.5.22", false),
            ("1.5.21", false),
            ("1.4.9", false),
            ("not a version", false),
        ] {
            // A file of its own each, so no version is another's.
            let agy = root.join(format!("bin-{version}")).join("agy");
            fake_agy(&agy, version);
            agy_for_tests(vec![agy.clone()]);
            let backend = known(&root, "antigravity-acp").unwrap();
            assert_eq!(backend.unavailable, None, "{version}");
            assert_eq!(backend.name, "Google Antigravity", "{version}");
            // The person's agy is installed; the packaged server is only
            // fetched at the first start, so it is not, until then.
            assert_eq!(backend.installed, own, "{version}");
            let started = launch(&root, "antigravity-acp").unwrap();
            if own {
                assert_eq!(backend.archive, None, "{version}");
                assert_eq!(Path::new(&started.command), agy, "{version}");
                assert_eq!(started.args, ["acp"], "{version}");
                assert!(started.env.is_empty(), "{version}");
            } else {
                assert!(backend.archive.is_some(), "{version}");
                assert!(started.command.ends_with("agy_acp_server.par"), "{version}");
            }
        }

        // No agy at all: the packaged server.
        agy_for_tests(Vec::new());
        let fetched = known(&root, "antigravity-acp").unwrap();
        assert!(fetched.archive.is_some());
        assert!(!fetched.installed);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Antigravity on `agy` is offered with no catalogue at all, listed once,
    /// and named as it always was.
    #[cfg(unix)]
    #[test]
    fn antigravity_on_agy_needs_no_catalogue_and_is_listed_once() {
        let root = scratch("agy-alone");
        let agy = root.join("bin").join("agy");
        fake_agy(&agy, "1.5.27");
        agy_for_tests(vec![agy.clone()]);
        let backends = cached_backends(&root);
        let listed: Vec<&Backend> = backends
            .iter()
            .filter(|backend| backend.id == "antigravity-acp")
            .collect();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            listed[0].launch.as_ref().unwrap().command,
            agy.to_string_lossy()
        );
        assert_eq!(
            name_of(&root, "antigravity-acp").as_deref(),
            Some("Google Antigravity")
        );
        // Listed by the catalogue too: still once, and the person's agy.
        antigravity_catalogue(&root);
        let backends = cached_backends(&root);
        assert_eq!(
            backends
                .iter()
                .filter(|backend| backend.id == "antigravity-acp")
                .count(),
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// The first `agy` found that is new enough runs Antigravity: an older
    /// one first on PATH is passed over for a newer one where agy installs
    /// itself.
    #[cfg(unix)]
    #[test]
    fn the_first_new_enough_agy_is_the_one_run() {
        let root = scratch("agy-order");
        let old = root.join("path").join("agy");
        let new = root.join("home").join(".local").join("bin").join("agy");
        fake_agy(&old, "1.5.10");
        fake_agy(&new, "1.5.27");
        agy_for_tests(vec![old.clone(), new.clone()]);
        assert_eq!(agy(), Some(new.clone()));
        agy_for_tests(vec![new.clone(), old]);
        assert_eq!(agy(), Some(new));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Antigravity runs on the person's own `agy` when it is new enough,
    /// else on the registry's packaged server. A copy an earlier build of
    /// Hotline left in its data folder (`managed-agents/agy/<version>/agy`)
    /// is never run, however new.
    #[cfg(unix)]
    #[test]
    fn antigravity_runs_on_the_persons_agy_else_the_packaged_server_never_a_left_copy() {
        let root = scratch("agy-discovery");
        antigravity_catalogue(&root);
        let launch = |root: &Path| {
            cached_backends(root)
                .into_iter()
                .find(|backend| backend.id == "antigravity-acp")
                .and_then(|backend| backend.launch)
                .unwrap()
        };
        let left = root
            .join("managed-agents")
            .join("agy")
            .join("1.5.27")
            .join("agy");
        fake_agy(&left, "1.5.27");
        agy_for_tests(Vec::new());
        let packaged = launch(&root);
        assert_ne!(packaged.args, ["acp"], "a left copy is not run");
        assert_ne!(packaged.command, left.to_string_lossy());

        let older_own = root.join("path").join("agy");
        fake_agy(&older_own, "1.5.21");
        agy_for_tests(vec![older_own]);
        assert_ne!(launch(&root).args, ["acp"], "an older own agy is not run");

        let own = root.join("home").join(".local").join("bin").join("agy");
        fake_agy(&own, "1.5.26");
        agy_for_tests(vec![own.clone()]);
        let on_own = launch(&root);
        assert_eq!(on_own.command, own.to_string_lossy());
        assert_eq!(on_own.args, ["acp"]);
        assert!(on_own.env.is_empty(), "the person's own agy updates itself");
        assert!(
            !left.with_extension("asked").exists(),
            "a left copy is not even asked its version"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// `agy --version` is asked once per file, told not to update itself, and
    /// again once the file changes; one that does not answer in time is no
    /// version.
    #[cfg(unix)]
    #[test]
    fn agys_version_is_asked_once_per_file_and_a_slow_one_is_none() {
        let root = scratch("agy-version");
        let agy_path = root.join("agy");
        fake_agy(&agy_path, "1.5.22");
        let asked = || {
            std::fs::read_to_string(agy_path.with_extension("asked"))
                .unwrap_or_default()
                .lines()
                .count()
        };
        assert_eq!(agy_version(&agy_path).as_deref(), Some("1.5.22"));
        assert_eq!(agy_version(&agy_path).as_deref(), Some("1.5.22"));
        assert_eq!(asked(), 1);
        let said = std::fs::read_to_string(agy_path.with_extension("asked")).unwrap();
        assert_eq!(said.trim(), "--version update=true");
        // Updated in place: a different file, asked again.
        fake_agy(&agy_path, "1.5.27.1");
        assert_eq!(agy_version(&agy_path).as_deref(), Some("1.5.27.1"));
        assert_eq!(asked(), 2);

        let slow = root.join("slow-agy");
        std::fs::write(&slow, "#!/bin/sh\nsleep 30\necho 9.9.9\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = Instant::now();
        assert_eq!(agy_version(&slow), None);
        assert!(started.elapsed() < Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(root);
    }
    /// Looking up a single backend resolves only that entry instead of scanning
    /// every backend in the catalogue, and matches the full listing entry for entry.
    #[test]
    fn catalogue_with_repeated_id_keeps_first_in_both_listing_and_known() {
        let root = tempfile::tempdir().unwrap();
        let path = paths::acp_registry_path(root.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let first_target = serde_json::json!({
            "archive": "https://example.com/first.tar.gz",
            "cmd": "./first"
        });
        let second_target = serde_json::json!({
            "archive": "https://example.com/second.tar.gz",
            "cmd": "./second"
        });
        let platforms = |target: &serde_json::Value| {
            serde_json::json!({
                "darwin-aarch64": target,
                "darwin-x86_64": target,
                "linux-x86_64": target,
                "linux-aarch64": target,
                "windows-x86_64": target
            })
        };
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "format": CATALOGUE_FORMAT,
                "fetchedAt": now_ms(),
                "agents": [
                    {
                        "id": "dup-agent",
                        "name": "Zebra First",
                        "distribution": { "binary": platforms(&first_target) }
                    },
                    {
                        "id": "dup-agent",
                        "name": "Alpha Second",
                        "distribution": { "binary": platforms(&second_target) }
                    }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let listed: Vec<Backend> = cached_backends(root.path())
            .into_iter()
            .filter(|backend| backend.id == "dup-agent")
            .collect();
        assert_eq!(
            listed.len(),
            1,
            "repeated catalogue ids must collapse to one row"
        );
        assert_eq!(listed[0].name, "Zebra First");
        assert_eq!(known(root.path(), "dup-agent").as_ref(), Some(&listed[0]));
    }

    #[test]
    fn known_resolves_one_backend_without_scanning_all_backends() {
        let root = tempfile::tempdir().unwrap();
        let path = paths::acp_registry_path(root.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let target = serde_json::json!({
            "archive": "https://example.com/agent.tar.gz",
            "cmd": "./agent"
        });
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "format": CATALOGUE_FORMAT,
                "fetchedAt": now_ms(),
                "agents": [{
                    "id": "catalogue-agent-0",
                    "name": "Catalogue Agent 0",
                    "distribution": {
                        "binary": {
                            "darwin-aarch64": target,
                            "darwin-x86_64": target,
                            "linux-x86_64": target,
                            "linux-aarch64": target,
                            "windows-x86_64": target
                        }
                    }
                }]
            }))
            .unwrap(),
        )
        .unwrap();

        let all = cached_backends(root.path());
        let _ = take_cached_backends_calls();
        for id in [
            "grok-build",
            "cursor",
            "muse-acp",
            "muse-code",
            "gemini",
            "claude-acp",
            "codex-acp",
            "antigravity",
            "catalogue-agent-0",
            "no-such-agent",
        ] {
            let expected = all
                .iter()
                .find(|backend| backend.id == canonical(id))
                .cloned();
            assert_eq!(known(root.path(), id), expected, "mismatch for {id}");
        }
        assert_eq!(
            take_cached_backends_calls(),
            0,
            "known() must not scan all backends"
        );
    }

    /// An agent's site comes from the network and opens in the person's
    /// browser: only an https address to a named host, with no user or
    /// password in it and of a sane length, is ever a link.
    #[test]
    fn only_a_plain_https_site_is_a_link() {
        assert_eq!(
            site_link("https://opencode.ai").as_deref(),
            Some("https://opencode.ai/")
        );
        assert_eq!(
            site_link("  https://x.ai/cli ").as_deref(),
            Some("https://x.ai/cli")
        );
        for refused in [
            "http://example.com/",
            "javascript:alert(1)",
            "JavaScript://example.com/%0Aalert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "ftp://example.com/",
            "https://user:secret@example.com/",
            "https://user@example.com/",
            "https://",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://localhost/",
            "https://192.168.1.1:8443/admin",
            "https://2130706433/",
            "https://0x7f.1/",
            "https://router/",
            "//example.com/",
            "/relative/path",
            "not a url",
            "",
        ] {
            assert_eq!(site_link(refused), None, "{refused}");
        }
        let fits = format!("https://example.com/{}", "a".repeat(MAX_LINK_BYTES - 20));
        assert_eq!(fits.len(), MAX_LINK_BYTES);
        assert_eq!(site_link(&fits), Some(fits.clone()));
        assert_eq!(site_link(&format!("{fits}a")), None, "over-long");
    }

    /// A catalogue agent links its site, else its repository; an address that
    /// is not a link is passed over, and one published as anything but text
    /// reads as absent without costing the agent its entry.
    #[test]
    fn a_catalogue_agent_links_its_site_else_its_repository() {
        let root = scratch("catalogue-links");
        let npx = |id: &str| serde_json::json!({"npx": {"package": format!("{id}@1.0.0")}});
        write_catalogue(
            &root,
            serde_json::json!([
                {"id": "site", "distribution": npx("site"), "website": "https://site.example/", "repository": "https://github.com/x/site"},
                {"id": "repo", "distribution": npx("repo"), "repository": "https://github.com/x/repo"},
                {"id": "bad-site", "distribution": npx("bad-site"), "website": "javascript:alert(1)", "repository": "https://github.com/x/bad-site"},
                {"id": "plain", "distribution": npx("plain"), "website": "http://plain.example/"},
                {"id": "odd", "distribution": npx("odd"), "website": 42, "repository": {"url": "https://github.com/x/odd"}},
                {"id": "bare", "distribution": npx("bare")},
            ]),
        );
        let listed = cached_backends(&root);
        let link = |id: &str| {
            listed
                .iter()
                .find(|backend| backend.id == id)
                .unwrap_or_else(|| panic!("{id} is listed"))
                .link
                .clone()
        };
        assert_eq!(link("site").as_deref(), Some("https://site.example/"));
        assert_eq!(link("repo").as_deref(), Some("https://github.com/x/repo"));
        assert_eq!(
            link("bad-site").as_deref(),
            Some("https://github.com/x/bad-site")
        );
        assert_eq!(link("plain"), None);
        assert_eq!(link("odd"), None);
        assert_eq!(link("bare"), None);
        assert_eq!(known(&root, "site").unwrap().link, link("site"));
    }

    /// Every agent Hotline was taught by hand links its own official page,
    /// and each of those passes the same rule as the catalogue's.
    #[test]
    fn every_hand_taught_agent_links_its_own_site() {
        for link in NATIVE
            .iter()
            .map(|native| native.link)
            .chain(ADAPTED.iter().map(|adapted| adapted.link))
            .chain([ANTIGRAVITY_LINK])
        {
            assert_eq!(site_link(link).as_deref(), Some(link), "{link}");
        }
        let root = scratch("hand-taught-links");
        for backend in cached_backends(&root) {
            let taught = NATIVE.iter().any(|native| native.id == backend.id)
                || ADAPTED.iter().any(|adapted| adapted.id == backend.id);
            if taught {
                assert!(backend.link.is_some(), "{}", backend.id);
            }
        }
    }

    /// A cache written before sites were kept still reads, its agents with
    /// no link, and is refetched rather than kept for its day: the refetch
    /// brings the links, and the cache on disk keeps them.
    #[tokio::test]
    async fn a_cache_from_before_links_reads_and_gains_them_on_the_next_refresh() {
        let root = scratch("old-cache-links");
        let path = paths::acp_registry_path(&root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "format": 2,
                "fetchedAt": now_ms(),
                "agents": [{"id": "amp", "name": "Amp", "distribution": {"npx": {"package": "amp@1.0.0"}}}],
            }))
            .unwrap(),
        )
        .unwrap();
        let amp = || {
            cached_backends(&root)
                .into_iter()
                .find(|backend| backend.id == "amp")
                .expect("amp is listed")
        };
        assert_eq!(amp().link, None);
        assert!(!fresh(&read_catalogue(&root).unwrap(), now_ms()));

        let body = r#"{"agents": [{"id": "amp", "name": "Amp", "website": "https://ampcode.com", "repository": "https://github.com/x/amp", "distribution": {"npx": {"package": "amp@1.0.0"}}}]}"#;
        refresh_catalogue(&root, &endpoint(200, body, None).await).await;
        assert_eq!(amp().link.as_deref(), Some("https://ampcode.com/"));
        assert!(fresh(&read_catalogue(&root).unwrap(), now_ms()));
        let cached: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(cached["agents"][0]["website"], "https://ampcode.com");
        assert_eq!(
            cached["agents"][0]["repository"],
            "https://github.com/x/amp"
        );
    }
}
