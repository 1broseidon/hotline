//! Updates to the agent harnesses this desk runs.
//!
//! A harness is one thing to the person and up to three to Hotline: the CLI
//! that signs in and does the work, the npm adapter that speaks ACP for it,
//! and a release Hotline fetched from the ACP registry. Each part is checked
//! the way it was installed — read off where its command really lives, never
//! guessed — and the parts fold into one state per harness, which is all the
//! Updates screen shows.
//!
//! - A CLI under an npm prefix (`…/lib/node_modules/<package>`) is checked
//!   with that prefix's own `npm view` and updated with its `npm install -g`.
//!   One under a Homebrew `Cellar` or `Caskroom` is checked with `brew info`
//!   and updated with `brew upgrade`. One under winget's packages on Windows
//!   is checked with `winget show --versions` and updated with `winget
//!   upgrade`, by the id its folder names: winget's source trails npm, and a
//!   CLI told to update itself there refuses and still exits 0. A mise shim
//!   is followed to the real
//!   command first. Anything else is updated by the CLI's own updater when it
//!   has one (`claude update`, `codex update`, `cursor-agent update`,
//!   `grok update`, `opencode upgrade`), and compared with the npm package it is published
//!   as when there is one. Codex's own updater is not run for a package
//!   under `node_modules` whose npm was not found beside it: it would run
//!   whichever npm, bun or pnpm is first on PATH.
//! - A CLI with no way to update it here (none of these) is still checked,
//!   but offers no Update: it is updated outside Hotline.
//! - An adapter is started by `npx` at the version the registry pins, so it
//!   is behind when today's catalogue pins a newer one than the last start
//!   ran. The next start fetches it whatever happens; an update fetches it
//!   into npm's cache now, so that start does not wait on the download.
//! - A fetched release is behind when the catalogue names one not on disk
//!   while an older one is; an update downloads it ([`registry::install`]).
//!
//! - Grok Build: a legacy Grok CLI (1.x) or a legacy Cursor CLI is offered
//!   Grok Build 2.0 as its update, by its own switch (`grok update --channel
//!   unified`, `cursor-agent update --channel grok`), run only when the
//!   person presses Update ([`super::grok_build::switch_for`]).
//!
//! An update that ran cleanly and left a part at the version it had is said
//! to have changed nothing, not to have updated.
//!
//! A running session keeps the version it started with. Its teammate gets
//! the new one at its next start, and the screen says so.
//!
//! Windows will not replace the file of a program that is running, so there
//! a CLI's step that fails because the file is in use (a desk helper reading
//! the plan, a teammate's session on an agent that runs the installed
//! program, or the person's own terminal) is tried again a few seconds
//! later, three times in all, and then said in a sentence that says what to
//! do. Nothing is stopped for it.
//!
//! A CLI winget installed whose link is not on PATH is found in winget's
//! packages folder instead.

use super::registry;
use crate::contract::{HarnessUpdate, HarnessUpdateState, HarnessUpdates};
use async_trait::async_trait;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// How often the harnesses are looked at on their own.
pub(crate) const CHECK_EVERY_MS: i64 = 6 * 60 * 60_000;

/// A version query answers in well under this; a hung one is not waited on.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// An install can be large and the line slow, but not this slow.
const UPDATE_TIMEOUT: Duration = Duration::from_mins(15);

/// How many times a CLI's step is run on Windows while its file is in use,
/// and how long apart: long enough for a desk helper that runs the CLI for a
/// moment (the plan's read) to be done.
const IN_USE_TRIES: usize = 3;
const IN_USE_WAIT: Duration = Duration::from_secs(5);

/// What a step says, in any case, when Windows would not replace a file that
/// is in use: Windows' own words and codes (access denied, sharing and lock
/// violations), winget's "application is currently running" and "file is
/// being used" codes, and npm's.
const IN_USE: &[&str] = &[
    "access is denied",
    "being used by another process",
    "currently running",
    "file is being used",
    "resource busy or locked",
    "ebusy",
    "0x80070005",
    "0x80070020",
    "0x80070021",
    "0x8a150101",
    "0x8a150103",
];

/// Whether a step's failure is a file it could not replace because it is in
/// use.
fn in_use(said: &str) -> bool {
    let said = said.to_ascii_lowercase();
    IN_USE.iter().any(|words| said.contains(words))
}

/// CLIs that update themselves, and the words that do it. `codex update`
/// (Codex 0.126 and later) reruns Codex's own installer for its standalone
/// install, with no prompt from 0.135; an older Codex reads `update` as a
/// prompt, finds no terminal and exits 1.
const OWN_UPDATERS: &[(&str, &[&str])] = &[
    ("claude", &["update"]),
    ("codex", &["update"]),
    ("cursor-agent", &["update"]),
    ("grok", &["update"]),
    ("opencode", &["upgrade"]),
];

/// CLIs whose own updater, in a package under `node_modules`, runs the
/// package manager by name off PATH (`codex update` runs `npm install -g`,
/// `bun install -g` or `pnpm add -g`): not the npm that installed it, which
/// was not found beside it.
const NOT_FROM_NODE_MODULES: &[&str] = &["codex"];

/// The winget id a CLI is published under, for an install whose link into
/// winget's packages could not be followed to the folder that names it.
pub(super) const WINGET_IDS: &[(&str, &str)] = &[("claude", "Anthropic.ClaudeCode")];

/// The npm package a CLI is published as, to read its newest version from
/// when it was installed some other way.
const PUBLISHED_AS: &[(&str, &str)] = &[
    ("claude", "@anthropic-ai/claude-code"),
    ("codex", "@openai/codex"),
    ("gemini", "@google/gemini-cli"),
    ("opencode", "opencode-ai"),
];

/// What a check and an update need of the machine: one seam, so tests run
/// on a scripted machine with no network and no package manager.
#[async_trait]
pub(crate) trait World: Send + Sync {
    /// Where `command` is found on the PATH Hotline launches harnesses with.
    fn which(&self, command: &str) -> Option<PathBuf>;
    /// `path` with every link followed.
    fn real_path(&self, path: &Path) -> PathBuf;
    fn exists(&self, path: &Path) -> bool;
    /// Runs `program` and answers its standard output, or a sentence saying
    /// why it failed.
    async fn run(
        &self,
        program: &Path,
        args: &[String],
        timeout: Duration,
    ) -> Result<String, String>;
    async fn refresh_catalogue(&self, root: &Path);
    async fn fetch_release(&self, root: &Path, backend_id: &str) -> Result<(), String>;
    /// What `program --version` says, asked as Antigravity's `agy` is
    /// asked: told not to update itself, bounded.
    async fn version_of(&self, program: &Path) -> Option<String> {
        let program = program.to_path_buf();
        tokio::task::spawn_blocking(move || registry::ask_version(&program))
            .await
            .ok()
            .flatten()
    }
    /// Whether a running program's file cannot be replaced here: Windows.
    fn locks_running_programs(&self) -> bool;
    /// `command` in winget's packages folder, for a CLI winget installed
    /// whose link is not on PATH. Nothing off Windows.
    fn winget_program(&self, command: &str) -> Option<PathBuf>;
    /// Lets `how_long` pass.
    async fn wait(&self, how_long: Duration);
}

/// This machine.
pub(crate) struct System;

#[async_trait]
impl World for System {
    fn which(&self, command: &str) -> Option<PathBuf> {
        registry::which(command)
    }

    fn real_path(&self, path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    async fn run(
        &self,
        program: &Path,
        args: &[String],
        timeout: Duration,
    ) -> Result<String, String> {
        // Every check runs `npm view` and `<cli> --version` from the windowed
        // app, and on Windows `npm.cmd` goes through cmd.exe: a command made
        // anywhere but `process` would flash a console window for each one.
        let mut command = crate::process::command(program);
        command
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // `codex update` before 0.135 pipes Codex's installer into `sh`
            // without this, and the installer then asks on `/dev/tty` when
            // the desk has one (a `serve` started from a shell).
            .env("CODEX_NON_INTERACTIVE", "1")
            // A run that times out is dropped, and dropping it ends the one
            // process it started, by that process's handle.
            .kill_on_drop(true);
        let child = command
            .spawn()
            .map_err(|error| format!("{} could not start: {error}", shown(program)))?;
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| format!("{} did not finish in time", shown(program)))?
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        let last = said
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(|line| line.trim().to_string());
        // winget writes everything to standard output, its errors too
        // ("Access is denied."), over a progress bar redrawn with `\r`.
        #[cfg(windows)]
        let last = last.or_else(|| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .rev()
                .map(|line| line.rsplit('\r').next().unwrap_or(line).trim().to_string())
                .find(|line| !line.is_empty())
        });
        Err(match last {
            Some(line) => line,
            None => format!("{} exited with {}", shown(program), output.status),
        })
    }

    async fn refresh_catalogue(&self, root: &Path) {
        registry::refresh_now(root).await;
    }

    async fn fetch_release(&self, root: &Path, backend_id: &str) -> Result<(), String> {
        registry::install(root, backend_id).await
    }

    fn locks_running_programs(&self) -> bool {
        cfg!(windows)
    }

    fn winget_program(&self, command: &str) -> Option<PathBuf> {
        registry::winget_program(command)
    }

    async fn wait(&self, how_long: Duration) {
        tokio::time::sleep(how_long).await;
    }
}

fn shown(program: &Path) -> String {
    program.file_name().map_or_else(
        || program.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

// -- what a harness is made of ----------------------------------------------

/// One harness, as a check sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Harness {
    pub id: String,
    pub name: String,
    /// The CLI it is installed as, for one Hotline knows by name.
    pub cli: Option<String>,
    /// The package `npx` or `uvx` starts it, or its adapter, as.
    pub package: Option<Package>,
    /// A release fetched from the registry.
    pub release: Option<Release>,
    /// The program it runs directly, by path, when it is not a CLI Hotline
    /// knows by name: Antigravity's `agy`, the person's own or Hotline's
    /// copy.
    pub program: Option<Program>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Program {
    pub path: PathBuf,
    /// Whether it is Hotline's own copy ([`super::managed`]), which Hotline
    /// updates when the owner sets it up again; the person's own updates
    /// itself.
    pub managed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Package {
    /// `name@version`, as the launch names it.
    pub spec: String,
    /// The command that starts it: `npx` or `uvx`, as found.
    pub runner: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Release {
    /// The command inside the release the catalogue names today.
    pub command: PathBuf,
    /// The folder that release unpacks into; older releases sit beside it.
    pub dir: PathBuf,
}

/// The harnesses this desk runs: the ones Hotline knows by name that are
/// installed here, and any other a teammate is set to.
pub(crate) fn harnesses(root: &Path, used: &[String]) -> Vec<Harness> {
    registry::cached_backends(root)
        .into_iter()
        .filter(|backend| backend.unavailable.is_none())
        .filter(|backend| registry::named(&backend.id) || used.contains(&backend.id))
        .map(|backend| {
            let package = backend.launch.as_ref().and_then(package_of);
            let release =
                backend
                    .archive
                    .as_ref()
                    .zip(backend.launch.as_ref())
                    .map(|(archive, launch)| Release {
                        command: PathBuf::from(&launch.command),
                        dir: archive.dir.clone(),
                    });
            let program = backend
                .launch
                .as_ref()
                .and_then(|launch| super::plan::agy_usage::sessions_agy(launch))
                .map(|path| Program {
                    path: path.to_path_buf(),
                    managed: super::managed::is_managed(root, path),
                });
            Harness {
                cli: registry::cli_of(&backend.id).map(str::to_string),
                program,
                id: backend.id,
                name: backend.name,
                package,
                release,
            }
        })
        .collect()
}

/// The package a launch runs through `npx` or `uvx`, when it does.
fn package_of(launch: &registry::Launch) -> Option<Package> {
    let runner = Path::new(&launch.command).file_stem()?.to_str()?;
    if runner != "npx" && runner != "uvx" {
        return None;
    }
    let spec = launch.args.iter().find(|arg| !arg.starts_with('-'))?;
    Some(Package {
        spec: spec.clone(),
        runner: launch.command.clone(),
    })
}

/// `@scope/name@1.2.3` as its name and version; a bare name has none.
fn split_spec(spec: &str) -> (&str, Option<&str>) {
    let at = spec
        .char_indices()
        .skip(1)
        .find(|(_, c)| *c == '@')
        .map(|(i, _)| i);
    match at {
        Some(at) => (&spec[..at], Some(&spec[at + 1..])),
        None => (spec, None),
    }
}

// -- versions ---------------------------------------------------------------

/// The first version in what a command said: `2.1.3 (Claude Code)`,
/// `codex-cli 0.5.0`, `v1.4.0`.
pub(crate) fn version_in(said: &str) -> Option<String> {
    said.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | '"'))
        .map(|word| word.trim_start_matches('v'))
        .find(|word| numbers(word).is_some_and(|parts| parts.len() >= 2))
        .map(str::to_string)
}

/// A version's numbers, up to any pre-release or build tag.
fn numbers(version: &str) -> Option<Vec<u64>> {
    let core = version.split(['-', '+']).next()?;
    core.split('.').map(|part| part.parse().ok()).collect()
}

/// Whether `latest` is a newer version than `installed`.
pub(crate) fn newer(latest: &str, installed: &str) -> bool {
    match (numbers(latest), numbers(installed)) {
        (Some(latest), Some(installed)) => latest > installed,
        _ => false,
    }
}

// -- parts --------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Cli,
    Adapter,
    Release,
}

/// One part of a harness, as last checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub kind: Kind,
    pub installed: Option<String>,
    pub latest: Option<String>,
    /// A newer version is published than the one here.
    pub behind: bool,
    /// What brings it up to date, when Hotline can.
    pub step: Option<Step>,
    /// What its step switches it to, when that is another program with its
    /// own sign-in rather than a newer version of this one: a legacy Grok
    /// or Cursor CLI's switch to Grok Build 2.0.
    pub switch_to: Option<String>,
}

impl Part {
    /// Whether this part's standing is known: both versions read, or a
    /// release, which is known by being on disk or not.
    fn known(&self) -> bool {
        self.kind == Kind::Release || (self.installed.is_some() && self.latest.is_some())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Run {
        program: PathBuf,
        args: Vec<String>,
    },
    FetchRelease,
    /// Hotline's own copy of the CLI set up again at the newer version
    /// (`harness.setup`'s path, [`super::managed::Setups::run`]). The
    /// owner's at the desk only.
    SetUp,
}

/// What an Update that would set Hotline's own copy up again says to any
/// seat but the desk's.
pub(crate) const SET_UP_AT_THE_DESK: &str = "Update at the desk";

/// How a CLI was installed, read off where it really lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    Npm {
        npm: PathBuf,
        package: String,
    },
    Brew {
        brew: PathBuf,
        name: String,
        cask: bool,
    },
    /// Installed with Windows' own package manager. A CLI's own updater
    /// refuses there ("managed by winget") and still exits 0, and winget's
    /// source trails npm by a version or two, so both the newest version and
    /// the update are winget's.
    Winget {
        winget: PathBuf,
        id: String,
    },
    Own {
        command: PathBuf,
        args: Vec<String>,
    },
    Unknown,
}

/// The install method of the CLI found at `found`, whose links lead to
/// `real`.
pub(crate) fn method_for(world: &dyn World, command: &str, found: &Path, real: &Path) -> Method {
    let parts: Vec<String> = real
        .components()
        .filter_map(|part| match part {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let base = |upto: usize| -> PathBuf {
        let mut path: PathBuf = real
            .ancestors()
            .last()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        for part in &parts[..upto] {
            path.push(part);
        }
        path
    };
    if let Some(at) = parts.iter().position(|part| part == "node_modules")
        && let Some(first) = parts.get(at + 1)
    {
        let package = if first.starts_with('@') {
            parts.get(at + 2).map(|second| format!("{first}/{second}"))
        } else {
            Some(first.clone())
        };
        // `<prefix>/lib/node_modules` with npm in `<prefix>/bin`; on Windows
        // `<prefix>/node_modules` with `npm.cmd` beside it.
        let prefix = if at > 0 && parts[at - 1] == "lib" {
            base(at - 1)
        } else {
            base(at)
        };
        let npm = [prefix.join("bin").join("npm"), prefix.join("npm.cmd")]
            .into_iter()
            .find(|npm| world.exists(npm));
        if let (Some(package), Some(npm)) = (package, npm) {
            return Method::Npm { npm, package };
        }
    }
    for (folder, cask) in [("Cellar", false), ("Caskroom", true)] {
        if let Some(at) = parts.iter().position(|part| part == folder)
            && let Some(name) = parts.get(at + 1)
        {
            let brew = base(at).join("bin").join("brew");
            if world.exists(&brew) {
                return Method::Brew {
                    brew,
                    name: name.clone(),
                    cask,
                };
            }
        }
    }
    // winget keeps a package under `…/WinGet/Packages/<id>_<source>/`, with
    // a link to its program in `…/WinGet/Links`. The folder names the id; a
    // link that could not be followed still says winget, and the id is then
    // the one the CLI is known to be published under.
    let under_winget = |folder: &str| {
        parts.windows(2).position(|pair| {
            pair[0].eq_ignore_ascii_case("WinGet") && pair[1].eq_ignore_ascii_case(folder)
        })
    };
    let winget_id = under_winget("Packages")
        .and_then(|at| parts.get(at + 2))
        .and_then(|folder| folder.split('_').next())
        .filter(|id| winget_id_ok(id))
        .map(str::to_string)
        .or_else(|| {
            let linked = found
                .components()
                .collect::<Vec<_>>()
                .windows(2)
                .any(|pair| {
                    pair[0].as_os_str().eq_ignore_ascii_case("WinGet")
                        && pair[1].as_os_str().eq_ignore_ascii_case("Links")
                });
            (linked || under_winget("Links").is_some())
                .then(|| WINGET_IDS.iter().find(|(name, _)| *name == command))
                .flatten()
                .map(|(_, id)| (*id).to_string())
        });
    if let Some(id) = winget_id
        && let Some(winget) = world.which("winget")
    {
        return Method::Winget { winget, id };
    }
    if NOT_FROM_NODE_MODULES.contains(&command) && parts.iter().any(|part| part == "node_modules") {
        return Method::Unknown;
    }
    OWN_UPDATERS
        .iter()
        .find(|(name, _)| *name == command)
        .map_or(Method::Unknown, |(_, args)| Method::Own {
            command: found.to_path_buf(),
            args: args.iter().map(|arg| (*arg).to_string()).collect(),
        })
}

/// A winget package id as it may stand on a command line: `Publisher.Name`,
/// letters, digits, dots, dashes and plus signs, never an option.
fn winget_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.contains('.')
        && !id.starts_with('-')
        && id
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '.' | '-' | '+'))
}

/// The newest version `winget show --versions` lists: the first line under
/// the rule of dashes, the same in every language Windows speaks. A build
/// that lists none falls back to a `Version: 1.2.3` line.
fn winget_version(said: &str) -> Option<String> {
    let mut lines = said.lines().map(str::trim);
    if lines.any(|line| line.len() >= 3 && line.chars().all(|letter| letter == '-'))
        && let Some(version) = lines.find(|line| !line.is_empty()).and_then(version_in)
    {
        return Some(version);
    }
    said.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(label, _)| label.trim().eq_ignore_ascii_case("version"))
        .and_then(|(_, version)| version_in(version))
}

/// Whether `path` is a mise shim, which is not the command but mise itself.
fn is_shim(found: &Path, real: &Path) -> bool {
    found.components().any(|part| part.as_os_str() == "shims")
        && found.to_string_lossy().contains("mise")
        || real.file_stem().is_some_and(|stem| stem == "mise")
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_string()).collect()
}

/// The CLI part of a harness.
pub(crate) async fn cli_part(world: &dyn World, command: &str) -> Part {
    let mut part = Part {
        kind: Kind::Cli,
        installed: None,
        latest: None,
        behind: false,
        step: None,
        switch_to: None,
    };
    let Some(found) = world
        .which(command)
        .or_else(|| world.winget_program(command))
    else {
        return part;
    };
    let mut real = world.real_path(&found);
    if is_shim(&found, &real)
        && let Some(mise) = world.which("mise")
        && let Ok(said) = world
            .run(&mise, &args(&["which", command]), CHECK_TIMEOUT)
            .await
    {
        real = world.real_path(Path::new(said.trim()));
    }
    let said = world
        .run(&found, &args(&["--version"]), CHECK_TIMEOUT)
        .await
        .ok();
    part.installed = said.as_deref().and_then(version_in);
    // A legacy Grok or Cursor CLI: what it is offered is the switch to Grok
    // Build 2.0, another program with its own sign-in, by its own updater,
    // offered as a switch and never run unasked. It has no newer version of
    // its own to name.
    if let Some(switch) = said
        .as_deref()
        .and_then(|said| super::grok_build::switch_for(command, said))
    {
        part.switch_to = Some(super::grok_build::SWITCH_TO.to_string());
        part.behind = true;
        part.step = Some(Step::Run {
            program: found,
            args: switch,
        });
        return part;
    }
    let method = method_for(world, command, &found, &real);
    part.latest = match &method {
        Method::Npm { npm, package } => npm_latest(world, npm, package).await,
        Method::Brew { brew, name, cask } => {
            let mut words = vec!["info".to_string(), "--json=v2".to_string()];
            if *cask {
                words.push("--cask".to_string());
            }
            words.push(name.clone());
            world
                .run(brew, &words, CHECK_TIMEOUT)
                .await
                .ok()
                .and_then(|said| brew_version(&said, *cask))
        }
        Method::Winget { winget, id } => world
            .run(
                winget,
                &args(&[
                    "show",
                    "--id",
                    id,
                    "--exact",
                    "--versions",
                    "--accept-source-agreements",
                    "--disable-interactivity",
                ]),
                CHECK_TIMEOUT,
            )
            .await
            .ok()
            .and_then(|said| winget_version(&said)),
        Method::Own { .. } | Method::Unknown => match (
            PUBLISHED_AS.iter().find(|(name, _)| *name == command),
            world.which("npm"),
        ) {
            (Some((_, package)), Some(npm)) => npm_latest(world, &npm, package).await,
            _ => None,
        },
    };
    part.behind = matches!((&part.latest, &part.installed), (Some(latest), Some(installed)) if newer(latest, installed));
    part.step = match method {
        Method::Npm { npm, package } => Some(Step::Run {
            program: npm,
            args: vec!["install".into(), "-g".into(), format!("{package}@latest")],
        }),
        Method::Brew { brew, name, cask } => {
            let mut words = vec!["upgrade".to_string()];
            if cask {
                words.push("--cask".to_string());
            }
            words.push(name);
            Some(Step::Run {
                program: brew,
                args: words,
            })
        }
        Method::Winget { winget, id } => Some(Step::Run {
            program: winget,
            args: args(&[
                "upgrade",
                "--id",
                &id,
                "--exact",
                "--silent",
                "--accept-source-agreements",
                "--accept-package-agreements",
                "--disable-interactivity",
            ]),
        }),
        Method::Own { command, args } => Some(Step::Run {
            program: command,
            args,
        }),
        Method::Unknown => None,
    };
    part
}

async fn npm_latest(world: &dyn World, npm: &Path, package: &str) -> Option<String> {
    world
        .run(npm, &args(&["view", package, "version"]), CHECK_TIMEOUT)
        .await
        .ok()
        .and_then(|said| version_in(&said))
}

/// The newest version `brew info --json=v2` says a formula or cask has.
fn brew_version(said: &str, cask: bool) -> Option<String> {
    let info: serde_json::Value = serde_json::from_str(said).ok()?;
    let version = if cask {
        info["casks"][0]["version"].as_str()
    } else {
        info["formulae"][0]["versions"]["stable"].as_str()
    }?;
    version_in(version).or_else(|| Some(version.to_string()))
}

/// The adapter or runner package part: the version the last start ran
/// against the version today's catalogue pins.
pub(crate) fn package_part(world: &dyn World, root: &Path, package: &Package) -> Part {
    let (name, pinned) = split_spec(&package.spec);
    let ran = registry::started_lines(root).iter().rev().find_map(|line| {
        line.split_whitespace()
            .find_map(|word| match split_spec(word) {
                (word, Some(version)) if word == name => Some(version.to_string()),
                _ => None,
            })
    });
    let latest = pinned.map(str::to_string);
    let installed = ran.or_else(|| latest.clone());
    let behind = matches!((&latest, &installed), (Some(latest), Some(installed)) if newer(latest, installed));
    // npm's cache is what `npx` fetches into; uvx fetches on its own at the
    // next start, and needs nothing now.
    let npx = Path::new(&package.runner)
        .file_stem()
        .is_some_and(|stem| stem == "npx");
    let npm = npx
        .then(|| {
            world
                .which(&package.runner)
                .and_then(|npx| npx.parent().map(|dir| dir.join("npm")))
                .filter(|npm| world.exists(npm))
                .or_else(|| world.which("npm"))
        })
        .flatten();
    Part {
        kind: Kind::Adapter,
        installed,
        latest,
        behind,
        step: npm.filter(|_| behind).map(|npm| Step::Run {
            program: npm,
            args: vec!["cache".into(), "add".into(), package.spec.clone()],
        }),
        switch_to: None,
    }
}

/// The fetched-release part: behind when today's release is not on disk
/// and an older one is.
pub(crate) fn release_part(world: &dyn World, release: &Release) -> Part {
    let fetched = world.exists(&release.command);
    let older = release.dir.parent().is_some_and(|releases| {
        std::fs::read_dir(releases)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| entry.path() != release.dir && entry.path().is_dir())
    });
    let behind = !fetched && older;
    Part {
        kind: Kind::Release,
        installed: None,
        latest: None,
        behind,
        step: behind.then_some(Step::FetchRelease),
        switch_to: None,
    }
}

/// The part of a harness run on a program by path: its version, and for
/// Hotline's own copy the newer one the vendor's manifest named at the last
/// daily check. The person's own updates itself, so it has no step; Hotline's
/// is set up again at the newer version, by the owner at the desk.
pub(crate) async fn program_part(
    world: &dyn World,
    root: &Path,
    harness: &Harness,
    program: &Program,
) -> Part {
    let vendor = program
        .managed
        .then(|| super::managed::vendor_of(&harness.id))
        .flatten();
    // Hotline's copy is read as its newest, which is what the next session
    // starts on, whichever copy this listing named.
    let path = vendor
        .and_then(|vendor| super::managed::newest(root, vendor))
        .map_or_else(|| program.path.clone(), |(_, path)| path);
    let installed = world.version_of(&path).await;
    let latest = vendor.and_then(|vendor| super::managed::latest_seen(root, vendor));
    let behind = matches!((&latest, &installed), (Some(latest), Some(installed)) if newer(latest, installed));
    Part {
        kind: Kind::Cli,
        installed,
        latest,
        behind,
        step: (vendor.is_some() && behind).then_some(Step::SetUp),
        switch_to: None,
    }
}

/// Every part of `harness`, checked.
pub(crate) async fn parts_of(world: &dyn World, root: &Path, harness: &Harness) -> Vec<Part> {
    let mut parts = Vec::new();
    if let Some(cli) = &harness.cli {
        parts.push(cli_part(world, cli).await);
    }
    if let Some(program) = &harness.program {
        parts.push(program_part(world, root, harness, program).await);
    }
    if let Some(package) = &harness.package {
        parts.push(package_part(world, root, package));
    }
    if let Some(release) = &harness.release {
        parts.push(release_part(world, release));
    }
    parts
}

// -- folding ------------------------------------------------------------------

/// What the screen shows of a harness's parts: one state, the version it is
/// known by, the newer version of that same part, and whether Update runs
/// anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Folded {
    pub state: HarnessUpdateState,
    pub version: Option<String>,
    pub latest: Option<String>,
    pub can_update: bool,
    /// What Update switches the harness to, when it is a switch.
    pub switch_to: Option<String>,
}

pub(crate) fn fold(parts: &[Part]) -> Folded {
    let shown = parts
        .iter()
        .find(|part| part.kind == Kind::Cli && part.installed.is_some())
        .or_else(|| parts.iter().find(|part| part.installed.is_some()));
    let version = shown.and_then(|part| part.installed.clone());
    let latest = shown
        .filter(|part| part.behind)
        .and_then(|part| part.latest.clone());
    let behind = parts.iter().any(|part| part.behind);
    let state = if behind {
        HarnessUpdateState::Available
    } else if parts.iter().all(Part::known) {
        HarnessUpdateState::UpToDate
    } else {
        HarnessUpdateState::Unknown
    };
    // A part that is behind is updated by its step, or by the next start
    // when it is an adapter `uvx` fetches. A CLI that is behind with no step
    // is updated outside Hotline: Update could only end in "changed
    // nothing", so there is none. A part whose standing is unknown can still
    // run a CLI's own updater, which knows.
    let can_update = match state {
        HarnessUpdateState::Available => !parts
            .iter()
            .any(|part| part.kind == Kind::Cli && part.behind && part.step.is_none()),
        HarnessUpdateState::Unknown => parts
            .iter()
            .any(|part| !part.known() && part.step.is_some()),
        _ => false,
    };
    let switch_to = parts
        .iter()
        .find(|part| part.behind && part.switch_to.is_some())
        .and_then(|part| part.switch_to.clone());
    Folded {
        state,
        version,
        latest,
        can_update,
        switch_to,
    }
}

// -- the harnesses' state -----------------------------------------------------

/// Where one harness stands: one state, moved only by [`Updates`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Checking,
    Checked(Vec<Part>),
    Updating(Vec<Part>),
    Updated { parts: Vec<Part>, note: String },
    Failed { parts: Vec<Part>, reason: String },
}

impl Entry {
    fn parts(&self) -> &[Part] {
        match self {
            Entry::Checking => &[],
            Entry::Checked(parts) | Entry::Updating(parts) => parts,
            Entry::Updated { parts, .. } | Entry::Failed { parts, .. } => parts,
        }
    }

    fn busy(&self) -> bool {
        matches!(self, Entry::Checking | Entry::Updating(_))
    }
}

#[derive(Default)]
struct State {
    harnesses: Vec<(Harness, Entry)>,
    checked_at: Option<i64>,
    checking: bool,
}

/// The desk's harnesses and where each stands on updates.
pub(crate) struct Updates {
    world: Mutex<Arc<dyn World>>,
    state: Mutex<State>,
    /// Hotline's own copies of CLIs, which an Update sets up again.
    setups: Arc<super::managed::Setups>,
}

impl Default for Updates {
    fn default() -> Self {
        Self::new(Arc::new(System))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Updates {
    pub(crate) fn new(world: Arc<dyn World>) -> Self {
        Self {
            world: Mutex::new(world),
            state: Mutex::default(),
            setups: Arc::default(),
        }
    }

    /// Hotline's own copies of CLIs: `harness.setup`'s, and an Update's.
    pub(crate) fn setups(&self) -> &Arc<super::managed::Setups> {
        &self.setups
    }

    /// Checks and updates on a scripted machine from now on.
    #[cfg(test)]
    pub(crate) fn use_world(&self, world: Arc<dyn World>) {
        *lock(&self.world) = world;
    }

    fn world(&self) -> Arc<dyn World> {
        lock(&self.world).clone()
    }

    /// Where every harness stands, as last checked.
    pub(crate) fn view(&self) -> HarnessUpdates {
        let state = lock(&self.state);
        HarnessUpdates {
            harnesses: state
                .harnesses
                .iter()
                .map(|(harness, entry)| row(harness, entry))
                .collect(),
            checked_at: state.checked_at,
        }
    }

    /// Whether the last check is old enough, or missing, to look again.
    pub(crate) fn due(&self, now: i64) -> bool {
        let state = lock(&self.state);
        !state.checking
            && state
                .checked_at
                .is_none_or(|at| now.saturating_sub(at) >= CHECK_EVERY_MS)
    }

    /// Looks at every harness now. A check already under way is not run
    /// twice: this answers what is known. A harness mid-update is left to
    /// its update.
    pub(crate) async fn check(&self, root: &Path, used: &[String], now: i64) -> HarnessUpdates {
        {
            let mut state = lock(&self.state);
            if state.checking {
                drop(state);
                return self.view();
            }
            state.checking = true;
        }
        let world = self.world();
        world.refresh_catalogue(root).await;
        let found = harnesses(root, used);
        {
            let mut state = lock(&self.state);
            let mut next = Vec::new();
            for harness in found {
                let entry = match state
                    .harnesses
                    .iter()
                    .find(|(known, _)| known.id == harness.id)
                {
                    Some((_, entry @ Entry::Updating(_))) => entry.clone(),
                    _ => Entry::Checking,
                };
                next.push((harness, entry));
            }
            state.harnesses = next;
        }
        let to_check: Vec<Harness> = lock(&self.state)
            .harnesses
            .iter()
            .filter(|(_, entry)| *entry == Entry::Checking)
            .map(|(harness, _)| harness.clone())
            .collect();
        for harness in to_check {
            let parts = parts_of(world.as_ref(), root, &harness).await;
            let mut state = lock(&self.state);
            if let Some((_, entry)) = state
                .harnesses
                .iter_mut()
                .find(|(known, entry)| known.id == harness.id && *entry == Entry::Checking)
            {
                *entry = Entry::Checked(parts);
            }
        }
        {
            let mut state = lock(&self.state);
            state.checking = false;
            state.checked_at = Some(now);
        }
        self.view()
    }

    /// Brings every part of one harness that is behind up to date, then
    /// checks it again. Refused while it is being checked or updated, and
    /// for a harness with nothing to run.
    pub(crate) async fn update(
        &self,
        root: &Path,
        backend_id: &str,
        at_desk: bool,
    ) -> Result<HarnessUpdate, String> {
        let before: Vec<Part>;
        let (harness, steps) = {
            let mut state = lock(&self.state);
            let Some((harness, entry)) = state
                .harnesses
                .iter_mut()
                .find(|(harness, _)| harness.id == backend_id)
            else {
                return Err("That harness is not one this desk runs. Check again.".into());
            };
            if entry.busy() {
                return Err(format!(
                    "{} is already being {}.",
                    harness.name,
                    if *entry == Entry::Checking {
                        "checked"
                    } else {
                        "updated"
                    }
                ));
            }
            let parts = entry.parts().to_vec();
            if !fold(&parts).can_update {
                return Err(format!("{} has nothing to update.", harness.name));
            }
            before = parts.clone();
            let steps: Vec<(Kind, Step)> = parts
                .iter()
                .filter(|part| part.behind || !part.known())
                .filter_map(|part| part.step.clone().map(|step| (part.kind, step)))
                .collect();
            // Setting a copy up fetches a program from the network: the
            // owner's at the desk itself, as `harness.setup` is.
            if !at_desk && steps.iter().any(|(_, step)| *step == Step::SetUp) {
                return Err(SET_UP_AT_THE_DESK.into());
            }
            *entry = Entry::Updating(parts);
            (harness.clone(), steps)
        };
        let world = self.world();
        // Only where a running program's file cannot be replaced, and only
        // for a CLI's step: everywhere else this is the sequence it was.
        let locks = world.locks_running_programs();
        let mut failure = None;
        let mut held = false;
        for (kind, step) in steps {
            let ran = match &step {
                Step::Run { program, args } if locks && kind == Kind::Cli => {
                    let mut tries = 1;
                    loop {
                        match world.run(program, args, UPDATE_TIMEOUT).await {
                            Ok(_) => break Ok(()),
                            Err(error) if in_use(&error) && tries < IN_USE_TRIES => {
                                tries += 1;
                                world.wait(IN_USE_WAIT).await;
                            }
                            Err(error) => {
                                held = in_use(&error);
                                break Err(error);
                            }
                        }
                    }
                }
                Step::Run { program, args } => {
                    world.run(program, args, UPDATE_TIMEOUT).await.map(|_| ())
                }
                Step::FetchRelease => world.fetch_release(root, &harness.id).await,
                Step::SetUp => self.setups.run(root, &harness.id).await.map(|_| ()),
            };
            if let Err(error) = ran {
                failure = Some(error);
                break;
            }
        }
        let parts = parts_of(world.as_ref(), root, &harness).await;
        // A step that exits 0 has not thereby updated anything: a CLI told to
        // update itself under a package manager says so and exits 0 (Claude
        // Code under winget, 2026-12-01). A part that was behind, ran its
        // step and reads the same version as before did not move, and saying
        // "updated" over the old version would be a lie.
        let unmoved = failure.is_none().then(|| {
            before.iter().find_map(|was| {
                let now = parts.iter().find(|part| part.kind == was.kind)?;
                // Only a CLI reads its version from the program itself. An
                // adapter's is the version the last start ran, which its
                // step (fetching the new one into npm's cache) cannot move:
                // the next start does.
                (was.kind == Kind::Cli
                    && was.behind
                    && was.step.is_some()
                    && now.behind
                    && now.installed.is_some()
                    && now.installed == was.installed)
                    .then(|| now.installed.clone())
                    .flatten()
            })
        });
        let entry = if let Some(Some(version)) = unmoved {
            Entry::Failed {
                parts,
                reason: format!(
                    "Updating {} changed nothing: it is still {version}.",
                    harness.name
                ),
            }
        } else if held {
            // Still in use after every try: a teammate's session on an agent
            // that runs the installed program, or something outside Hotline.
            Entry::Failed {
                parts,
                reason: format!(
                    "{} is in use and could not be replaced. Stop the teammates on it and close anything else running it, then update again.",
                    harness.name
                ),
            }
        } else if let Some(error) = failure {
            Entry::Failed {
                parts,
                reason: format!(
                    "Updating {} failed: {}.",
                    harness.name,
                    error.trim_end_matches('.')
                ),
            }
        } else {
            let note = match fold(&parts).version {
                Some(version) => format!(
                    "{} is {version}. A teammate on it gets it at its next start.",
                    harness.name
                ),
                None => format!(
                    "{} is updated. A teammate on it gets it at its next start.",
                    harness.name
                ),
            };
            Entry::Updated { parts, note }
        };
        let mut state = lock(&self.state);
        let Some((harness, slot)) = state
            .harnesses
            .iter_mut()
            .find(|(harness, _)| harness.id == backend_id)
        else {
            return Err("That harness is not one this desk runs any more.".into());
        };
        *slot = entry;
        Ok(row(harness, slot))
    }
}

/// One harness as the screen shows it.
fn row(harness: &Harness, entry: &Entry) -> HarnessUpdate {
    let folded = fold(entry.parts());
    let (state, detail) = match entry {
        Entry::Checking => (HarnessUpdateState::Checking, None),
        Entry::Checked(_) => (folded.state, None),
        Entry::Updating(_) => (HarnessUpdateState::Updating, None),
        Entry::Updated { note, .. } => (HarnessUpdateState::Updated, Some(note.clone())),
        Entry::Failed { reason, .. } => (HarnessUpdateState::Failed, Some(reason.clone())),
    };
    let can_update = match entry {
        Entry::Checked(_) | Entry::Failed { .. } | Entry::Updated { .. } => folded.can_update,
        Entry::Checking | Entry::Updating(_) => false,
    };
    HarnessUpdate {
        backend_id: harness.id.clone(),
        name: harness.name.clone(),
        state,
        version: folded.version,
        latest: folded.latest,
        can_update,
        detail,
        switch_to: folded.switch_to,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::Scripted;

#[cfg(test)]
pub(crate) fn harness_for_tests(id: &str, cli: Option<&str>, package: Option<&str>) -> Harness {
    Harness {
        id: id.into(),
        name: id.into(),
        cli: cli.map(str::to_string),
        package: package.map(|spec| Package {
            spec: spec.into(),
            runner: "npx".into(),
        }),
        release: None,
        program: None,
    }
}

#[cfg(test)]
impl Updates {
    /// Sets the harnesses a test's check looks at, standing for the
    /// registry's listing.
    pub(crate) fn seed(&self, harnesses: Vec<Harness>) {
        lock(&self.state).harnesses = harnesses
            .into_iter()
            .map(|harness| (harness, Entry::Checking))
            .collect();
    }

    /// Checks the seeded harnesses, without the registry's listing.
    pub(crate) async fn check_seeded(&self, root: &Path, now: i64) -> HarnessUpdates {
        let world = self.world();
        let seeded: Vec<Harness> = lock(&self.state)
            .harnesses
            .iter()
            .map(|(harness, _)| harness.clone())
            .collect();
        for harness in seeded {
            let parts = parts_of(world.as_ref(), root, &harness).await;
            let mut state = lock(&self.state);
            if let Some((_, entry)) = state
                .harnesses
                .iter_mut()
                .find(|(known, _)| known.id == harness.id)
            {
                *entry = Entry::Checked(parts);
            }
        }
        lock(&self.state).checked_at = Some(now);
        self.view()
    }
}
