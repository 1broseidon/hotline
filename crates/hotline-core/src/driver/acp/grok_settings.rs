//! What Grok Build's own settings say about approval, read from its settings
//! files with a TOML parser. Nothing here is a credential, and nothing is
//! written.
//!
//! - Whether the CLI approves every tool call by itself: `[ui]
//!   permission_mode` set to `always-approve` (or its other name,
//!   `bypassPermissions`), or the older `[ui] yolo = true`, in the layers
//!   that may set it, lowest first: `/etc/grok/managed_config.toml`, the
//!   Grok home's `managed_config.toml`, then its `config.toml`; the highest
//!   layer that sets it wins (`~/.grok/docs/user-guide/05-configuration.md`,
//!   `22-permissions-and-safety.md`). For the legacy Cursor CLI,
//!   `approvalMode` `unrestricted` in `~/.cursor/cli-config.json`.
//! - Whether always-approve is barred: `[ui] disable_bypass_permissions_mode
//!   = true`, or the older `[ui] yolo = false`, in `requirements.toml` in the
//!   Grok home or `/etc/grok`. A barred CLI approves nothing by itself, and
//!   Hotline does not offer to start it in Always approve.
//!
//! A file that cannot be read or parsed says nothing.

use super::grok_build::Install;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where the settings files are.
#[derive(Clone, Debug)]
pub(crate) struct Homes {
    /// The Grok home: `GROK_HOME`, else `~/.grok`.
    pub grok: PathBuf,
    /// The person's home, for `~/.cursor`.
    pub user: PathBuf,
    /// The machine's own Grok settings, `/etc/grok`, where there is one.
    pub system: Option<PathBuf>,
}

impl Homes {
    /// This machine's.
    pub(crate) fn here() -> Option<Self> {
        let user = super::home()?;
        let grok = std::env::var_os("GROK_HOME")
            .filter(|home| !home.is_empty())
            .map_or_else(|| user.join(".grok"), PathBuf::from);
        Some(Self {
            grok,
            user,
            system: cfg!(unix).then(|| PathBuf::from("/etc/grok")),
        })
    }
}

/// A settings file's `[ui]` table, when the file reads.
fn ui(path: &Path) -> Option<toml::Table> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut table: toml::Table = text.parse().ok()?;
    match table.remove("ui")? {
        toml::Value::Table(ui) => Some(ui),
        _ => None,
    }
}

/// What one layer says of always-approve, when it says anything: its
/// `permission_mode`, else its older `yolo`.
fn says_approves(ui: &toml::Table) -> Option<bool> {
    if let Some(mode) = ui.get("permission_mode").and_then(toml::Value::as_str) {
        return Some(matches!(mode, "always-approve" | "bypassPermissions"));
    }
    ui.get("yolo").and_then(toml::Value::as_bool)
}

/// The `requirements.toml` on this machine that bars always-approve, when
/// one does: what a pick of Always approve and a start in it both ask, for
/// the desk whose data is at `root`.
pub(crate) fn barred_here(root: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    if super::lock(&BARRED_FOR_TESTS).contains(root) {
        return Some(root.join("requirements.toml"));
    }
    #[cfg(not(test))]
    let _ = root;
    Homes::here().as_ref().and_then(bypass_barred)
}

/// The desks a test has barred always-approve for, by data root, so a test
/// never writes the person's own Grok settings or this process's
/// environment.
#[cfg(test)]
static BARRED_FOR_TESTS: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Bars always-approve for the desk at `root`, in tests.
#[cfg(test)]
pub(crate) fn bar_for_tests(root: &Path) {
    super::lock(&BARRED_FOR_TESTS).insert(root.to_path_buf());
}

/// The `requirements.toml` that bars always-approve, when one does.
pub(crate) fn bypass_barred(homes: &Homes) -> Option<PathBuf> {
    [Some(homes.grok.clone()), homes.system.clone()]
        .into_iter()
        .flatten()
        .map(|folder| folder.join("requirements.toml"))
        .find(|path| {
            ui(path).is_some_and(|ui| {
                ui.get("disable_bypass_permissions_mode")
                    .and_then(toml::Value::as_bool)
                    == Some(true)
                    || ui.get("yolo").and_then(toml::Value::as_bool) == Some(false)
            })
        })
}

/// The settings file that makes this install approve everything by itself,
/// when one does.
pub(crate) fn approves_by_itself(install: &Install, homes: &Homes) -> Option<PathBuf> {
    match install {
        Install::LegacyCursor { .. } => {
            let config = homes.user.join(".cursor").join("cli-config.json");
            let parsed: Value = serde_json::from_slice(&std::fs::read(&config).ok()?).ok()?;
            (parsed.get("approvalMode").and_then(Value::as_str) == Some("unrestricted"))
                .then_some(config)
        }
        Install::Unified { .. } | Install::LegacyGrok { .. } => {
            if bypass_barred(homes).is_some() {
                return None;
            }
            let layers = [
                homes
                    .system
                    .as_ref()
                    .map(|etc| etc.join("managed_config.toml")),
                Some(homes.grok.join("managed_config.toml")),
                Some(homes.grok.join("config.toml")),
            ];
            let mut decided = None;
            for path in layers.into_iter().flatten() {
                if let Some(approves) = ui(&path).as_ref().and_then(says_approves) {
                    decided = Some((approves, path));
                }
            }
            decided.and_then(|(approves, path)| approves.then_some(path))
        }
        Install::Missing => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn homes() -> (tempfile::TempDir, Homes) {
        let root = tempfile::tempdir().unwrap();
        for folder in ["grok", "user/.cursor", "etc"] {
            std::fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        let homes = Homes {
            grok: root.path().join("grok"),
            user: root.path().join("user"),
            system: Some(root.path().join("etc")),
        };
        (root, homes)
    }

    fn unified() -> Install {
        Install::Unified {
            path: "/bin/grok".into(),
            command: "grok",
        }
    }

    #[test]
    fn grok_approves_by_itself_by_the_highest_layer_that_says() {
        let (_root, homes) = homes();
        let write = |path: PathBuf, text: &str| std::fs::write(path, text).unwrap();
        assert_eq!(approves_by_itself(&unified(), &homes), None);
        for (text, approves) in [
            ("[ui]\npermission_mode = \"always-approve\"\n", true),
            ("[ui]\npermission_mode = 'bypassPermissions' # mine\n", true),
            ("ui.permission_mode = \"always-approve\"\n", true),
            ("[ui]\nyolo = true\n", true),
            ("[ui]\npermission_mode = \"auto\"\n", false),
            ("[ui]\n# permission_mode = \"always-approve\"\n", false),
            ("[cli]\npermission_mode = \"always-approve\"\n", false),
            ("[ui]\nyolo = false\n", false),
            ("[ui\nnot toml", false),
        ] {
            write(homes.grok.join("config.toml"), text);
            assert_eq!(
                approves_by_itself(&unified(), &homes).is_some(),
                approves,
                "{text}"
            );
        }
        // The organisation's default, under nothing of the person's.
        std::fs::remove_file(homes.grok.join("config.toml")).unwrap();
        write(
            homes.grok.join("managed_config.toml"),
            "[ui]\npermission_mode = \"always-approve\"\n",
        );
        assert_eq!(
            approves_by_itself(&unified(), &homes),
            Some(homes.grok.join("managed_config.toml"))
        );
        // The person's own config.toml is above it.
        write(
            homes.grok.join("config.toml"),
            "[ui]\npermission_mode = \"ask\"\n",
        );
        assert_eq!(approves_by_itself(&unified(), &homes), None);
        // The machine's managed layer is the lowest.
        std::fs::remove_file(homes.grok.join("managed_config.toml")).unwrap();
        std::fs::remove_file(homes.grok.join("config.toml")).unwrap();
        write(
            homes.system.as_ref().unwrap().join("managed_config.toml"),
            "[ui]\nyolo = true\n",
        );
        assert!(approves_by_itself(&unified(), &homes).is_some());
        let legacy = Install::LegacyGrok {
            path: "/bin/grok".into(),
        };
        assert!(approves_by_itself(&legacy, &homes).is_some());
        assert_eq!(approves_by_itself(&Install::Missing, &homes), None);
    }

    #[test]
    fn a_barred_always_approve_is_never_by_itself() {
        let (_root, homes) = homes();
        std::fs::write(
            homes.grok.join("config.toml"),
            "[ui]\npermission_mode = \"always-approve\"\n",
        )
        .unwrap();
        assert!(approves_by_itself(&unified(), &homes).is_some());
        for (folder, text) in [
            (
                homes.grok.clone(),
                "[ui]\ndisable_bypass_permissions_mode = true\n",
            ),
            (
                homes.system.clone().unwrap(),
                "[ui]\ndisable_bypass_permissions_mode = true\n",
            ),
            (homes.grok.clone(), "[ui]\nyolo = false\n"),
        ] {
            std::fs::write(folder.join("requirements.toml"), text).unwrap();
            assert_eq!(
                bypass_barred(&homes),
                Some(folder.join("requirements.toml"))
            );
            assert_eq!(approves_by_itself(&unified(), &homes), None);
            std::fs::remove_file(folder.join("requirements.toml")).unwrap();
        }
        std::fs::write(
            homes.grok.join("requirements.toml"),
            "[ui]\ndisable_bypass_permissions_mode = false\n",
        )
        .unwrap();
        assert_eq!(bypass_barred(&homes), None);
    }

    #[test]
    fn the_legacy_cursor_cli_is_read_from_its_own_file() {
        let (_root, homes) = homes();
        let cursor = Install::LegacyCursor {
            path: "/bin/cursor-agent".into(),
        };
        assert_eq!(approves_by_itself(&cursor, &homes), None);
        let file = homes.user.join(".cursor").join("cli-config.json");
        std::fs::write(&file, r#"{"approvalMode":"unrestricted"}"#).unwrap();
        assert_eq!(approves_by_itself(&cursor, &homes), Some(file.clone()));
        std::fs::write(&file, r#"{"approvalMode":"allowlist"}"#).unwrap();
        assert_eq!(approves_by_itself(&cursor, &homes), None);
    }
}
