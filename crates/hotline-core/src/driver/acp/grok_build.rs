//! Grok Build: the one agent that was two.
//!
//! On 30 November 2026 Cursor became Grok Build, and the Grok Build CLI 2.0
//! merged xAI's Grok CLI with Cursor's agent harness: one program, `grok`
//! (also `agent`, and `cursor-agent` where that name was free), signed in
//! with the account Cursor and Grok now share. Both CLIs it replaced are
//! still published as "legacy" and each has a one-line switch to 2.0
//! (`grok update --channel unified`, `cursor-agent update --channel grok`;
//! docs.grok.com/build/whats-new).
//!
//! Hotline had a backend for each: `cursor` (`cursor-agent acp`) and
//! `grok-build` (`grok agent stdio`). They are one backend now, `grok-build`,
//! and `cursor` is an alias of it that is never listed, so the ACP
//! registry's own `cursor` entry (a download of Cursor's CLI) can never
//! surface for a teammate that was on Cursor. Teammates stored on `cursor`
//! are moved over once (`hotline-store`'s `migrate_grok_build`).
//!
//! Which program runs it is read off this machine, first match wins:
//!
//! 1. `grok` saying 2.x: the merged CLI, `grok agent stdio`.
//! 2. `cursor-agent` saying 2.x (a Cursor CLI switched in place): the same.
//! 3. The legacy CLI the teammate already ran on: the legacy Cursor CLI
//!    (`cursor-agent acp`, as the `cursor` backend ran) for a teammate moved
//!    over from Cursor, the legacy Grok CLI (`grok agent stdio`, as the
//!    `grok-build` backend ran) for any other; each on the other when its
//!    own is not installed. Each legacy CLI has its own sign-in and its own
//!    approval settings, so a teammate is not moved between them while its
//!    own is there.
//!
//! Both legacy rows offer the switch on the Updates screen; nothing is
//! switched without a press.
//!
//! `grok agent stdio` is the launch 2.x and 1.x both document and both
//! answered on 2026-12-08; 2.x also answers to `grok acp`, which 1.x reads
//! as a prompt, so it is not used.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// The backend id, which teammates on either agent now carry.
pub const GROK_BUILD: &str = "grok-build";

/// Ids that name Grok Build without being it: read as it everywhere, listed
/// nowhere. `cursor` was the Cursor CLI's backend through 0.51.
pub const ALIASES: &[&str] = &["cursor"];

/// The id a stored or sent backend id stands for: `cursor` is Grok Build.
pub fn canonical(backend_id: &str) -> &str {
    if ALIASES.contains(&backend_id) {
        GROK_BUILD
    } else {
        backend_id
    }
}

/// Whether this id is an alias rather than an agent of its own.
pub fn is_alias(backend_id: &str) -> bool {
    ALIASES.contains(&backend_id)
}

/// Which CLI a version line says it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Generation {
    /// The merged Grok Build CLI: `grok 2.0.15 (…) [unified]`.
    Unified,
    /// The legacy Grok CLI: `grok 1.0.106 (…) [stable]`.
    LegacyGrok,
    /// The legacy Cursor CLI, versioned by date: `2026.12.01-2cce722`.
    LegacyCursor,
    /// Nothing this reads.
    Unknown,
}

/// What `--version` printed, as a generation.
pub(crate) fn generation(said: &str) -> Generation {
    let said = said.trim();
    let Some(first) = said.lines().next() else {
        return Generation::Unknown;
    };
    let mut words = first.split_whitespace();
    let head = words.next().unwrap_or_default();
    let version = if head == "grok" {
        words.next().unwrap_or_default()
    } else {
        head
    };
    let major = version
        .trim_start_matches('v')
        .split(['.', '-'])
        .next()
        .and_then(|major| major.parse::<u64>().ok());
    match major {
        _ if first.contains("[unified]") => Generation::Unified,
        Some(2) if head == "grok" => Generation::Unified,
        Some(0 | 1) if head == "grok" => Generation::LegacyGrok,
        // Cursor's CLI versions itself by its build date.
        Some(year) if year >= 2000 && head != "grok" => Generation::LegacyCursor,
        _ => Generation::Unknown,
    }
}

/// The program that runs Grok Build on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Install {
    /// The merged CLI, at this path (named `grok` or `cursor-agent`).
    Unified {
        path: PathBuf,
        command: &'static str,
    },
    /// The legacy Cursor CLI.
    LegacyCursor { path: PathBuf },
    /// The legacy Grok CLI.
    LegacyGrok { path: PathBuf },
    /// Neither is installed.
    Missing,
}

const GROK: &str = "grok";
const CURSOR_AGENT: &str = "cursor-agent";

impl Install {
    /// The command as found on PATH, or `grok` when nothing is.
    pub(crate) fn command(&self) -> &'static str {
        match self {
            Self::Unified { command, .. } => command,
            Self::LegacyCursor { .. } => CURSOR_AGENT,
            Self::LegacyGrok { .. } | Self::Missing => GROK,
        }
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::Unified { path, .. }
            | Self::LegacyCursor { path }
            | Self::LegacyGrok { path } => Some(path),
            Self::Missing => None,
        }
    }

    /// The ACP server's arguments.
    pub(crate) fn args(&self) -> &'static [&'static str] {
        match self {
            Self::LegacyCursor { .. } => &["acp"],
            _ => &["agent", "stdio"],
        }
    }
}

/// Which program runs Grok Build, given where commands are, what each says
/// its version is, and whether the teammate came over from Cursor.
pub(crate) fn resolve(
    which: &dyn Fn(&str) -> Option<PathBuf>,
    version: &dyn Fn(&Path) -> Option<String>,
    from_cursor: bool,
) -> Install {
    let said = |path: &Path| version(path).map_or(Generation::Unknown, |said| generation(&said));
    let grok = which(GROK);
    if let Some(path) = &grok
        && said(path) == Generation::Unified
    {
        return Install::Unified {
            path: path.clone(),
            command: GROK,
        };
    }
    let cursor = which(CURSOR_AGENT);
    if let Some(path) = &cursor
        && said(path) == Generation::Unified
    {
        return Install::Unified {
            path: path.clone(),
            command: CURSOR_AGENT,
        };
    }
    match (grok, cursor) {
        (Some(_), Some(path)) if from_cursor => Install::LegacyCursor { path },
        (Some(path), _) => Install::LegacyGrok { path },
        (None, Some(path)) => Install::LegacyCursor { path },
        (None, None) => Install::Missing,
    }
}

/// [`resolve`] on this machine's PATH, for the agent's row: the legacy Grok
/// CLI before the legacy Cursor CLI.
pub(crate) fn here() -> Install {
    resolve(&super::registry::which, &version_of, false)
}

/// [`resolve`] on this machine's PATH, for one teammate.
pub(crate) fn for_teammate(root: &Path, persona_id: &str) -> Install {
    resolve(
        &super::registry::which,
        &version_of,
        from_cursor(root, persona_id),
    )
}

/// The launch the agent's row gives, made the teammate's: the program
/// [`for_teammate`] picks, with its arguments.
pub(crate) fn launch_for_teammate(
    root: &Path,
    persona_id: &str,
    mut launch: super::registry::Launch,
) -> super::registry::Launch {
    let install = for_teammate(root, persona_id);
    if let Some(path) = install.path() {
        launch.command = path.to_string_lossy().into_owned();
        launch.args = install
            .args()
            .iter()
            .map(|arg| (*arg).to_string())
            .collect();
    }
    launch
}

// -- what the desk keeps of a teammate ---------------------------------------

fn mark(root: &Path, fact: &str, persona_id: &str) -> PathBuf {
    hotline_support::paths::grok_build_mark(root, fact, persona_id)
}

/// Whether the teammate was moved over from Cursor (`hotline-store`'s
/// `migrate_grok_build` marks it).
pub(crate) fn from_cursor(root: &Path, persona_id: &str) -> bool {
    mark(root, "from-cursor", persona_id).exists()
}

/// Whether the teammate's first Grok Build session after its move from
/// Cursor is this one, taking the mark so it is so once. Removing a file is
/// done by one caller only, so two starts cannot both take it.
pub(crate) fn take_untold_move(root: &Path, persona_id: &str) -> bool {
    std::fs::remove_file(mark(root, "untold-move", persona_id)).is_ok()
}

/// Whether the teammate has not been told yet that its CLI approves
/// everything by itself, marking it told. The mark is made with
/// `create_new`, which one caller wins, so two starts say it once. A mark
/// that cannot be made says it again next time rather than never.
pub(crate) fn tell_once(root: &Path, persona_id: &str) -> bool {
    let mark = mark(root, "told-approves", persona_id);
    if let Some(folder) = mark.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&mark)
    {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(error) => {
            eprintln!("[acp] {} could not be written: {error}", mark.display());
            true
        }
    }
}

/// Forgets that the teammate was told, so the next time its CLI approves
/// everything by itself it is told again.
pub(crate) fn forget_told(root: &Path, persona_id: &str) {
    let _ = std::fs::remove_file(mark(root, "told-approves", persona_id));
}

/// How long `--version` may take. Both CLIs answer in well under a second.
const VERSION_BOUND: Duration = Duration::from_secs(5);

/// What each program said its version was, by where it really lives and
/// that file's size and age, so a listing does not start it again until it
/// has been replaced.
type Said = HashMap<PathBuf, (u64, Option<SystemTime>, Option<String>)>;
static SAID: Mutex<Option<Said>> = Mutex::new(None);

/// `path --version`, once per build of the program.
pub(crate) fn version_of(path: &Path) -> Option<String> {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let metadata = std::fs::metadata(&real).ok()?;
    let stamp = (metadata.len(), metadata.modified().ok());
    if let Some((len, modified, said)) = SAID
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .get(&real)
        && (*len, *modified) == stamp
    {
        return said.clone();
    }
    let said = run_version(path);
    SAID.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(real, (stamp.0, stamp.1, said.clone()));
    said
}

/// The most `--version` may print that is read.
const VERSION_LIMIT: u64 = 4096;

/// Runs `path --version` with nothing on stdin, in a process group of its
/// own, reading at most [`VERSION_LIMIT`] bytes of what it prints. A child
/// still running after [`VERSION_BOUND`] is killed with its group, and is
/// always reaped. Synchronous, since the agent's row is listed outside any
/// runtime.
fn run_version(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut command = hotline_support::process::std_command(path);
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    // Read on a thread of its own, so a child that prints and never ends
    // does not hold the read past the bound; its pipe closes when its group
    // is killed.
    let reader = std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = stdout.take(VERSION_LIMIT).read_to_end(&mut said);
        said
    });
    let started = Instant::now();
    let exited = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) if started.elapsed() < VERSION_BOUND => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => break false,
        }
    };
    if !exited {
        #[cfg(unix)]
        // Safety: the group is the one this child was spawned into, and the
        // child has not been reaped, so the id is still its.
        unsafe {
            libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let said = reader.join().ok()?;
    let said = String::from_utf8_lossy(&said).trim().to_string();
    (!said.is_empty()).then_some(said)
}

/// What brings a legacy CLI over to 2.0, run as itself: `(program, args)`.
/// `None` for the merged CLI, which updates as any CLI does.
pub(crate) fn switch_for(command: &str, said: &str) -> Option<Vec<String>> {
    let words: &[&str] = match (command, generation(said)) {
        (GROK, Generation::LegacyGrok) => &["update", "--channel", "unified"],
        (CURSOR_AGENT, Generation::LegacyCursor) => &["update", "--channel", "grok"],
        _ => return None,
    };
    Some(words.iter().map(|word| (*word).to_string()).collect())
}

/// What a switch brings, as the Updates row names it: another program, with
/// its own sign-in, not a newer version of the one there.
pub(crate) const SWITCH_TO: &str = "Grok Build 2.0";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cli_is_told_apart_by_what_it_says() {
        // As 2.0.15, 1.0.106 and Cursor's CLI said on 2026-12-08.
        assert_eq!(
            generation("grok 2.0.15 (f5c6f2a85b5a, public 1.0.106) [unified]\n"),
            Generation::Unified
        );
        assert_eq!(
            generation("grok 1.0.106 (f5c6f2a85b5a) [stable]"),
            Generation::LegacyGrok
        );
        assert_eq!(generation("2026.12.01-2cce722"), Generation::LegacyCursor);
        assert_eq!(generation("grok 2.1.0"), Generation::Unified);
        assert_eq!(generation(""), Generation::Unknown);
        assert_eq!(generation("command not found"), Generation::Unknown);
        assert_eq!(generation("grok"), Generation::Unknown);
    }

    fn found(names: &'static [&'static str]) -> impl Fn(&str) -> Option<PathBuf> {
        move |name: &str| {
            names
                .contains(&name)
                .then(|| PathBuf::from(format!("/bin/{name}")))
        }
    }

    fn saying(
        grok: Option<&'static str>,
        cursor: Option<&'static str>,
    ) -> impl Fn(&Path) -> Option<String> {
        move |path: &Path| match path.file_name()?.to_str()? {
            "grok" => grok.map(str::to_string),
            "cursor-agent" => cursor.map(str::to_string),
            _ => None,
        }
    }

    const UNIFIED: &str = "grok 2.0.15 (f5c6f2a85b5a, public 1.0.106) [unified]";
    const LEGACY_GROK: &str = "grok 1.0.106 (f5c6f2a85b5a) [stable]";
    const LEGACY_CURSOR: &str = "2026.12.01-2cce722";

    #[test]
    fn the_merged_cli_wins_wherever_it_is_and_runs_as_agent_stdio() {
        let both = resolve(
            &found(&["grok", "cursor-agent"]),
            &saying(Some(UNIFIED), Some(LEGACY_CURSOR)),
            true,
        );
        assert_eq!(
            both,
            Install::Unified {
                path: "/bin/grok".into(),
                command: "grok"
            }
        );
        assert_eq!(both.args(), ["agent", "stdio"]);
        // A Cursor CLI switched in place is the merged CLI under that name.
        let switched = resolve(
            &found(&["grok", "cursor-agent"]),
            &saying(Some(LEGACY_GROK), Some(UNIFIED)),
            false,
        );
        assert_eq!(
            switched,
            Install::Unified {
                path: "/bin/cursor-agent".into(),
                command: "cursor-agent"
            }
        );
        assert_eq!(switched.args(), ["agent", "stdio"]);
    }

    #[test]
    fn only_the_legacy_cursor_cli_runs_as_cursor_ran_for_anyone() {
        for from_cursor in [true, false] {
            let cursor = resolve(
                &found(&["cursor-agent"]),
                &saying(None, Some(LEGACY_CURSOR)),
                from_cursor,
            );
            assert_eq!(
                cursor,
                Install::LegacyCursor {
                    path: "/bin/cursor-agent".into()
                }
            );
            assert_eq!(cursor.command(), "cursor-agent");
            assert_eq!(cursor.args(), ["acp"]);
        }
    }

    #[test]
    fn only_the_legacy_grok_cli_runs_as_grok_build_ran_for_anyone() {
        for from_cursor in [true, false] {
            let grok = resolve(
                &found(&["grok"]),
                &saying(Some(LEGACY_GROK), None),
                from_cursor,
            );
            assert_eq!(
                grok,
                Install::LegacyGrok {
                    path: "/bin/grok".into()
                }
            );
            assert_eq!(grok.args(), ["agent", "stdio"]);
        }
        // A `grok` whose version cannot be read still runs as it did.
        assert_eq!(
            resolve(&found(&["grok"]), &saying(None, None), false).command(),
            "grok"
        );
    }

    /// With both legacy CLIs installed, each teammate stays on the one it
    /// ran on: its sign-in and its approval settings are that CLI's.
    #[test]
    fn with_both_legacy_clis_each_teammate_keeps_its_own() {
        let both = |from_cursor| {
            resolve(
                &found(&["grok", "cursor-agent"]),
                &saying(Some(LEGACY_GROK), Some(LEGACY_CURSOR)),
                from_cursor,
            )
        };
        assert_eq!(
            both(true),
            Install::LegacyCursor {
                path: "/bin/cursor-agent".into()
            }
        );
        assert_eq!(
            both(false),
            Install::LegacyGrok {
                path: "/bin/grok".into()
            }
        );
    }

    #[test]
    fn a_teammate_moved_from_cursor_is_known_by_its_mark_and_told_once() {
        let root = tempfile::tempdir().unwrap();
        let id = "desk-b/7f1c";
        assert!(!from_cursor(root.path(), id));
        let moved = hotline_support::paths::grok_build_mark(root.path(), "from-cursor", id);
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::write(&moved, b"").unwrap();
        assert!(from_cursor(root.path(), id));
        assert!(!from_cursor(root.path(), "other"));
        // The untold move is taken once.
        assert!(!take_untold_move(root.path(), id));
        let untold = hotline_support::paths::grok_build_mark(root.path(), "untold-move", id);
        std::fs::create_dir_all(untold.parent().unwrap()).unwrap();
        std::fs::write(&untold, b"").unwrap();
        assert!(take_untold_move(root.path(), id));
        assert!(!take_untold_move(root.path(), id));
        // Told once; forgotten, told again.
        assert!(tell_once(root.path(), id));
        assert!(!tell_once(root.path(), id));
        forget_told(root.path(), id);
        assert!(tell_once(root.path(), id));
    }

    /// Two starts of one teammate at once: one of them tells.
    #[test]
    fn two_starts_at_once_tell_once() {
        let root = tempfile::tempdir().unwrap();
        let root = std::sync::Arc::new(root.path().to_path_buf());
        let told: usize = (0..8)
            .map(|_| {
                let root = root.clone();
                std::thread::spawn(move || tell_once(&root, "ada"))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|start| usize::from(start.join().unwrap()))
            .sum();
        assert_eq!(told, 1);
    }

    #[test]
    fn neither_is_missing_and_names_grok() {
        let missing = resolve(&found(&[]), &saying(None, None), true);
        assert_eq!(missing, Install::Missing);
        assert_eq!(missing.command(), "grok");
        assert_eq!(missing.path(), None);
    }

    #[test]
    fn cursor_is_grok_build_and_nothing_else_is() {
        assert_eq!(canonical("cursor"), "grok-build");
        assert_eq!(canonical("grok-build"), "grok-build");
        assert_eq!(canonical("claude-acp"), "claude-acp");
        assert!(is_alias("cursor"));
        assert!(!is_alias("grok-build"));
    }

    #[test]
    fn each_legacy_cli_is_offered_its_own_switch_and_2_x_none() {
        assert_eq!(
            switch_for("grok", LEGACY_GROK).unwrap(),
            ["update", "--channel", "unified"]
        );
        assert_eq!(
            switch_for("cursor-agent", LEGACY_CURSOR).unwrap(),
            ["update", "--channel", "grok"]
        );
        assert_eq!(switch_for("grok", UNIFIED), None);
        assert_eq!(switch_for("cursor-agent", UNIFIED), None);
        assert_eq!(switch_for("claude", "2.1.3 (Claude Code)"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_version_is_asked_once_per_build_and_a_silent_cli_is_unknown() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!(
            "hotline-grok-build-version-{}-{}",
            std::process::id(),
            chrono::Local::now()
                .timestamp_nanos_opt()
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let count = folder.join("count");
        let grok = folder.join("grok");
        std::fs::write(
            &grok,
            format!(
                "#!/bin/sh\necho x >> '{}'\necho '{UNIFIED}'\n",
                count.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&grok, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(version_of(&grok).as_deref(), Some(UNIFIED));
        assert_eq!(version_of(&grok).as_deref(), Some(UNIFIED));
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 1);

        let quiet = folder.join("quiet");
        std::fs::write(&quiet, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&quiet, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(version_of(&quiet), None);
        assert_eq!(version_of(&folder.join("absent")), None);

        // One that prints and never ends, with a child of its own holding
        // the pipe: killed with its group at the bound, read no further.
        let hung = folder.join("hung");
        std::fs::write(
            &hung,
            "#!/bin/sh\necho 'grok 9.9.9'\nsleep 60 &\nsleep 60\n",
        )
        .unwrap();
        std::fs::set_permissions(&hung, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = Instant::now();
        assert_eq!(run_version(&hung), None);
        assert!(started.elapsed() < Duration::from_secs(15));
        let _ = std::fs::remove_dir_all(folder);
    }
}
