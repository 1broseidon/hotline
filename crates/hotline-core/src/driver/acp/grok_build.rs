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
//! 3. `cursor-agent` saying anything else: the legacy Cursor CLI,
//!    `cursor-agent acp`, as the `cursor` backend ran.
//! 4. `grok` saying 1.x, or nothing readable: the legacy Grok CLI,
//!    `grok agent stdio`, as the `grok-build` backend ran.
//!
//! The legacy Cursor CLI goes before the legacy Grok CLI because 2.0 signs
//! in with the Cursor side of the shared account (its only sign-in method
//! is "Sign in with Cursor", seen on 2.0.15) and is what that CLI switches
//! to. Both legacy rows offer the switch on the Updates screen; nothing is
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

/// Which program runs Grok Build, given where commands are and what each
/// says its version is.
pub(crate) fn resolve(
    which: &dyn Fn(&str) -> Option<PathBuf>,
    version: &dyn Fn(&Path) -> Option<String>,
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
    if let Some(path) = which(CURSOR_AGENT) {
        return if said(&path) == Generation::Unified {
            Install::Unified {
                path,
                command: CURSOR_AGENT,
            }
        } else {
            Install::LegacyCursor { path }
        };
    }
    grok.map_or(Install::Missing, |path| Install::LegacyGrok { path })
}

/// [`resolve`] on this machine's PATH.
pub(crate) fn here() -> Install {
    resolve(&super::registry::which, &version_of)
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

/// Runs `path --version` with nothing on stdin, bounded; the child is ended
/// if it outlives the bound.
fn run_version(path: &Path) -> Option<String> {
    let mut child = hotline_support::process::std_command(path)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < VERSION_BOUND => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut said = String::new();
    use std::io::Read;
    child.stdout.take()?.read_to_string(&mut said).ok()?;
    let said = said.trim().to_string();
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

/// The version a switch brings, as the Updates row says it.
pub(crate) const SWITCH_TO: &str = "2.0";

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
    fn only_the_legacy_cursor_cli_runs_as_cursor_ran() {
        let cursor = resolve(
            &found(&["cursor-agent"]),
            &saying(None, Some(LEGACY_CURSOR)),
        );
        assert_eq!(
            cursor,
            Install::LegacyCursor {
                path: "/bin/cursor-agent".into()
            }
        );
        assert_eq!(cursor.command(), "cursor-agent");
        assert_eq!(cursor.args(), ["acp"]);
        // Beside a legacy Grok CLI too: 2.0 is the Cursor side's next step.
        let both_legacy = resolve(
            &found(&["grok", "cursor-agent"]),
            &saying(Some(LEGACY_GROK), Some(LEGACY_CURSOR)),
        );
        assert_eq!(both_legacy.command(), "cursor-agent");
    }

    #[test]
    fn only_the_legacy_grok_cli_runs_as_grok_build_ran() {
        let grok = resolve(&found(&["grok"]), &saying(Some(LEGACY_GROK), None));
        assert_eq!(
            grok,
            Install::LegacyGrok {
                path: "/bin/grok".into()
            }
        );
        assert_eq!(grok.args(), ["agent", "stdio"]);
        // A `grok` whose version cannot be read still runs as it did.
        assert_eq!(
            resolve(&found(&["grok"]), &saying(None, None)).command(),
            "grok"
        );
    }

    #[test]
    fn neither_is_missing_and_names_grok() {
        let missing = resolve(&found(&[]), &saying(None, None));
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
        let _ = std::fs::remove_dir_all(folder);
    }
}
