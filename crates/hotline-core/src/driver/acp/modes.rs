//! Modes a harness has that its ACP session does not list.
//!
//! Grok Build approves every tool call by itself ("always-approve") when it
//! is started that way, which is a choice of launch rather than one
//! `session/set_mode` makes: the 2.x CLI and the legacy Grok CLI read
//! `grok agent --always-approve stdio` (both list the flag in their help,
//! 2.0.15 and 1.0.106) and take `_meta.yoloMode` on a session they open
//! (`~/.grok/docs/user-guide/15-agent-mode.md`); the legacy Cursor CLI reads
//! `cursor-agent --force acp` ("Run Everything"). Hotline offers it as a mode
//! of its own, Always approve, beside whatever modes the session lists,
//! starts the agent that way for a teammate in it, and starts the session
//! again when a live teammate moves into it or out of it, and whenever a
//! teammate started in it picks any other mode, so the process never keeps
//! the flag while the picker shows something else. A session that lists no
//! modes at all is given Ask first beside it, so there is a way back. The
//! agent still keeps to its deny rules, ask rules and hooks, and asks what
//! it keeps asking on purpose; such a request is a card, as any other. A
//! CLI whose `requirements.toml` bars always-approve is never started with
//! it (`grok_settings::bypass_barred`).
//!
//! The mode id is the one Cursor's Run Everything had, so a teammate that
//! was on Cursor in it is in Always approve on Grok Build with nothing moved.

use super::antigravity::ANTIGRAVITY;
use super::grok_build::GROK_BUILD;
use super::plan::agy_usage::sessions_agy;
use super::registry::Launch;
use crate::contract::ConfigChoice;

/// Native agy 1.5.27 accepts this flag after acp but reports the same
/// default, accept-edits and plan modes either way. Reserve a separate ID
/// so an existing choice on Grok or the packaged adapter cannot opt in.
pub(crate) const AGY_APPROVE: &str = "agy-always-approve";
const AGY_FLAG: &str = "--dangerously-skip-permissions";

pub(super) fn agy_choices(modes: &mut Vec<ConfigChoice>, native: bool) {
    modes.retain(|choice| choice.id != AGY_APPROVE);
    if native && !modes.is_empty() {
        modes.push(launch_mode(
            AGY_APPROVE,
            "Always approve",
            "Antigravity approves all tool requests without asking",
        ));
    }
}

/// The mode id Hotline gives Grok Build's always-approve.
pub const RUN_EVERYTHING: &str = "run-everything";

/// Its counterpart, for a session that lists no modes of its own: the agent
/// started as it starts by default, asking.
pub const ASK_FIRST: &str = "ask-first";

/// The flag each CLI reads always-approve from, and where it goes.
const ALWAYS_APPROVE: &str = "--always-approve";
const FORCE: &str = "--force";

/// Modes a session reports that keep the agent from acting at all, which a
/// launch in always-approve does not override.
const READ_ONLY: &[&str] = &["plan", "ask"];

fn launch_mode(id: &str, name: &str, description: &str) -> ConfigChoice {
    ConfigChoice {
        id: id.to_string(),
        name: name.to_string(),
        description: Some(description.to_string()),
        group: None,
        account: None,
        efforts: None,
        default_effort: None,
        fast: None,
        speeds: None,
    }
}

/// Adds the modes the agent has outside its session to the ones it listed,
/// once each.
pub(crate) fn add(backend_id: &str, modes: &mut Vec<ConfigChoice>) {
    if backend_id != GROK_BUILD || modes.iter().any(|mode| mode.id == RUN_EVERYTHING) {
        return;
    }
    if modes.is_empty() {
        modes.push(launch_mode(ASK_FIRST, "Ask first", "Asks before it acts"));
    }
    modes.push(launch_mode(
        RUN_EVERYTHING,
        "Always approve",
        "Runs every tool without asking",
    ));
}

/// Whether moving into or out of this mode starts the agent again.
pub fn relaunches(backend_id: &str, mode_id: &str) -> bool {
    (backend_id == GROK_BUILD && (mode_id == RUN_EVERYTHING || mode_id == ASK_FIRST))
        || (backend_id == ANTIGRAVITY && mode_id == AGY_APPROVE)
}

/// The legacy Cursor CLI's ACP server, which reads `--force` before `acp`.
fn cursor_cli(launch: &Launch) -> bool {
    launch.args.iter().any(|arg| arg == "acp")
}

/// The launch for a teammate in `mode_id`: Grok Build in Always approve has
/// `agent --always-approve stdio`, or the legacy Cursor CLI `--force acp`.
pub(crate) fn launch_for(backend_id: &str, mode_id: Option<&str>, mut launch: Launch) -> Launch {
    if backend_id == ANTIGRAVITY {
        if sessions_agy(&launch).is_some() {
            launch.args.retain(|arg| arg != AGY_FLAG);
            if mode_id == Some(AGY_APPROVE) {
                launch.args.push(AGY_FLAG.to_string());
            }
        }
        return launch;
    }
    if backend_id != GROK_BUILD
        || mode_id != Some(RUN_EVERYTHING)
        || launched_in(backend_id, Some(&launch)).is_some()
    {
        return launch;
    }
    if cursor_cli(&launch) {
        launch.args.insert(0, FORCE.to_string());
    } else if let Some(at) = launch.args.iter().position(|arg| arg == "agent") {
        launch.args.insert(at + 1, ALWAYS_APPROVE.to_string());
    }
    launch
}

/// The mode a session started with `launch` is in, when the launch says it
/// rather than the session.
pub(crate) fn launched_in(backend_id: &str, launch: Option<&Launch>) -> Option<&'static str> {
    if backend_id == ANTIGRAVITY {
        return launch
            .filter(|l| sessions_agy(l).is_some() && l.args.iter().any(|arg| arg == AGY_FLAG))
            .map(|_| AGY_APPROVE);
    }
    (backend_id == GROK_BUILD
        && launch.is_some_and(|launch| {
            launch
                .args
                .iter()
                .any(|arg| arg == ALWAYS_APPROVE || arg == FORCE)
        }))
    .then_some(RUN_EVERYTHING)
}

/// The `_meta` a session Grok Build opens, loads or resumes is asked with:
/// `yoloMode` for one launched in always-approve, so a session reopened
/// in a process that took the flag is in it too. The legacy Cursor CLI is
/// not sent it.
pub(crate) fn session_meta(
    backend_id: &str,
    launch: Option<&Launch>,
) -> Option<agent_client_protocol::v1::schema::Meta> {
    let launch = launch?;
    if backend_id != GROK_BUILD
        || launched_in(backend_id, Some(launch)).is_none()
        || cursor_cli(launch)
    {
        return None;
    }
    let mut meta = agent_client_protocol::v1::schema::Meta::new();
    meta.insert("yoloMode".into(), serde_json::Value::Bool(true));
    Some(meta)
}

/// The mode to show for a session, from what the launch put it in
/// (`launched`, [`launched_in`]) and what it reported: the launch's, unless
/// the session itself says it is in a mode that does not act; else what it
/// reported, when that is not a launch mode the process was not started in;
/// else Ask first, when Hotline gave it that. Every mode a session reports,
/// as it opens or later, goes through this.
pub(crate) fn current(
    backend_id: &str,
    launched: Option<&str>,
    reported: Option<String>,
    listed: &[ConfigChoice],
) -> Option<String> {
    // A mode notification cannot switch off a process-wide agy flag.
    if backend_id == ANTIGRAVITY && launched == Some(AGY_APPROVE) {
        return Some(AGY_APPROVE.into());
    }
    if let Some(launched) = launched
        && !reported
            .as_deref()
            .is_some_and(|mode| READ_ONLY.contains(&mode))
    {
        return Some(launched.to_string());
    }
    reported
        .filter(|mode| launched.is_some() || !relaunches(backend_id, mode))
        .or_else(|| {
            (backend_id == GROK_BUILD && listed.iter().any(|mode| mode.id == ASK_FIRST))
                .then(|| ASK_FIRST.to_string())
        })
}

/// The mode a session that failed is started again in: the teammate's own
/// (`kept`) when the process was launched in a mode, since a teammate in one
/// chose it; else the mode the session last reported, when the session
/// listed it and it is not a launch mode; else the teammate's own. A value
/// the CLI reported is never taken unchecked.
pub(crate) fn after_failure(
    backend_id: &str,
    launched: Option<&str>,
    kept: Option<String>,
    reported: Option<&str>,
    listed: &[ConfigChoice],
) -> Option<String> {
    if launched.is_some() {
        return kept;
    }
    reported
        .filter(|mode| listed.iter().any(|one| one.id == *mode) && !relaunches(backend_id, mode))
        .map(str::to_string)
        .or(kept)
}

/// Whether a live teammate picking `chosen` is started again for it: a move
/// into or out of a launch mode, or any pick other than the launch's own by
/// a teammate whose process carries one (`launched`), whatever mode its
/// session reports meanwhile.
pub fn relaunch_for(
    backend_id: &str,
    launched: Option<&str>,
    current: Option<&str>,
    chosen: &str,
) -> bool {
    if current == Some(chosen) && launched.is_none_or(|launched| launched == chosen) {
        return false;
    }
    relaunches(backend_id, chosen)
        || current.is_some_and(|mode| relaunches(backend_id, mode))
        || launched.is_some_and(|launched| launched != chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(id: &str) -> ConfigChoice {
        ConfigChoice {
            id: id.into(),
            name: id.into(),
            description: None,
            group: None,
            account: None,
            efforts: None,
            default_effort: None,
            fast: None,
            speeds: None,
        }
    }

    fn grok() -> Launch {
        Launch {
            command: "/Users/me/.grok/bin/grok".into(),
            args: vec!["agent".into(), "stdio".into()],
            env: Vec::new(),
        }
    }

    fn cursor() -> Launch {
        Launch {
            command: "/usr/local/bin/cursor-agent".into(),
            args: vec!["acp".into()],
            env: Vec::new(),
        }
    }

    fn ids(modes: &[ConfigChoice]) -> Vec<&str> {
        modes.iter().map(|one| one.id.as_str()).collect()
    }

    #[test]
    fn agy_approval_is_opt_in_and_only_on_the_native_cli() {
        let mut native = cursor();
        native.command = "/opt/bin/agy".into();
        for mode in [
            None,
            Some("default"),
            Some("accept-edits"),
            Some("plan"),
            Some(RUN_EVERYTHING),
        ] {
            assert_eq!(launch_for(ANTIGRAVITY, mode, native.clone()).args, ["acp"]);
        }
        let approved = launch_for(ANTIGRAVITY, Some(AGY_APPROVE), native);
        assert_eq!(approved.args, ["acp", AGY_FLAG]);
        assert_eq!(launched_in(ANTIGRAVITY, Some(&approved)), Some(AGY_APPROVE));
        assert!(session_meta(ANTIGRAVITY, Some(&approved)).is_none());
        let again = launch_for(ANTIGRAVITY, Some(AGY_APPROVE), approved);
        assert_eq!(again.args, ["acp", AGY_FLAG]);
        assert_eq!(
            launch_for(ANTIGRAVITY, Some("default"), again).args,
            ["acp"]
        );
        let mut adapter = cursor();
        adapter.command = "agy-acp-server".into();
        assert_eq!(
            launch_for(ANTIGRAVITY, Some(AGY_APPROVE), adapter).args,
            ["acp"]
        );
        assert_eq!(
            launch_for(GROK_BUILD, Some(AGY_APPROVE), grok()).args,
            grok().args
        );
    }

    #[test]
    fn agy_default_report_cannot_hide_the_flag_or_enable_it() {
        let mut modes = vec![mode("default"), mode("accept-edits"), mode("plan")];
        agy_choices(&mut modes, true);
        agy_choices(&mut modes, true);
        assert_eq!(
            ids(&modes),
            ["default", "accept-edits", "plan", AGY_APPROVE]
        );
        for reported in ["default", "plan", "accept-edits"] {
            let shown = current(
                ANTIGRAVITY,
                Some(AGY_APPROVE),
                Some(reported.into()),
                &modes,
            );
            assert_eq!(shown.as_deref(), Some(AGY_APPROVE));
            assert!(relaunch_for(
                ANTIGRAVITY,
                Some(AGY_APPROVE),
                shown.as_deref(),
                reported
            ));
            assert!(relaunch_for(ANTIGRAVITY, None, Some(reported), AGY_APPROVE));
        }
        assert_eq!(
            current(ANTIGRAVITY, None, Some(AGY_APPROVE.into()), &modes),
            None
        );
        assert_eq!(
            after_failure(ANTIGRAVITY, None, None, Some(AGY_APPROVE), &modes),
            None
        );
        agy_choices(&mut modes, false);
        assert_eq!(ids(&modes), ["default", "accept-edits", "plan"]);
    }

    #[test]
    fn grok_build_offers_always_approve_beside_its_own_modes_once() {
        let mut modes = vec![mode("agent"), mode("plan"), mode("ask")];
        add("grok-build", &mut modes);
        add("grok-build", &mut modes);
        assert_eq!(ids(&modes), ["agent", "plan", "ask", RUN_EVERYTHING]);
        assert_eq!(modes[3].name, "Always approve");
        // With no modes of its own, Ask first comes with it.
        let mut none = Vec::new();
        add("grok-build", &mut none);
        assert_eq!(ids(&none), [ASK_FIRST, RUN_EVERYTHING]);
        // Every label is a few plain words.
        for one in &none {
            let words = one.description.as_deref().unwrap().split(' ').count();
            assert!((3..=5).contains(&words), "{one:?}");
        }
        // Another agent gets nothing.
        let mut claude = vec![mode("default")];
        add("claude-acp", &mut claude);
        assert_eq!(ids(&claude), ["default"]);
    }

    #[test]
    fn always_approve_is_the_flag_each_cli_reads() {
        let forced = launch_for("grok-build", Some(RUN_EVERYTHING), grok());
        assert_eq!(forced.args, ["agent", "--always-approve", "stdio"]);
        assert_eq!(
            launch_for("grok-build", Some(RUN_EVERYTHING), forced.clone()).args,
            forced.args,
            "once"
        );
        let legacy = launch_for("grok-build", Some(RUN_EVERYTHING), cursor());
        assert_eq!(legacy.args, ["--force", "acp"]);
        assert_eq!(
            launch_for("grok-build", Some(ASK_FIRST), grok()).args,
            ["agent", "stdio"]
        );
        assert_eq!(
            launch_for("grok-build", Some("plan"), cursor()).args,
            ["acp"]
        );
        assert_eq!(
            launch_for("claude-acp", Some(RUN_EVERYTHING), grok()).args,
            ["agent", "stdio"]
        );
        for launched in [&forced, &legacy] {
            assert_eq!(
                launched_in("grok-build", Some(launched)),
                Some(RUN_EVERYTHING)
            );
        }
        assert_eq!(launched_in("grok-build", Some(&grok())), None);
        assert_eq!(launched_in("claude-acp", Some(&forced)), None);
        assert!(relaunches("grok-build", RUN_EVERYTHING));
        assert!(relaunches("grok-build", ASK_FIRST));
        assert!(!relaunches("grok-build", "agent"));
        assert!(!relaunches("claude-acp", RUN_EVERYTHING));
    }

    #[test]
    fn a_session_in_always_approve_is_asked_with_yolo_mode_and_cursor_s_is_not() {
        let forced = launch_for("grok-build", Some(RUN_EVERYTHING), grok());
        let meta = session_meta("grok-build", Some(&forced)).unwrap();
        assert_eq!(meta.get("yoloMode"), Some(&serde_json::Value::Bool(true)));
        assert_eq!(session_meta("grok-build", Some(&grok())), None);
        let legacy = launch_for("grok-build", Some(RUN_EVERYTHING), cursor());
        assert_eq!(session_meta("grok-build", Some(&legacy)), None);
        assert_eq!(session_meta("grok-build", None), None);
    }

    #[test]
    fn the_mode_shown_is_the_launch_s_unless_the_session_is_read_only() {
        let forced = launched_in(
            "grok-build",
            Some(&launch_for("grok-build", Some(RUN_EVERYTHING), grok())),
        );
        let listed = vec![mode(ASK_FIRST), mode(RUN_EVERYTHING)];
        assert_eq!(
            current("grok-build", forced, Some("agent".into()), &listed).as_deref(),
            Some(RUN_EVERYTHING)
        );
        assert_eq!(
            current("grok-build", forced, None, &listed).as_deref(),
            Some(RUN_EVERYTHING)
        );
        assert_eq!(
            current("grok-build", forced, Some("plan".into()), &listed).as_deref(),
            Some("plan")
        );
        assert_eq!(
            current("grok-build", None, None, &listed).as_deref(),
            Some(ASK_FIRST)
        );
        assert_eq!(
            current("grok-build", None, Some("agent".into()), &listed).as_deref(),
            Some("agent")
        );
        // A process not started in Always approve is never shown in it,
        // whatever its session says.
        assert_eq!(
            current("grok-build", None, Some(RUN_EVERYTHING.into()), &listed).as_deref(),
            Some(ASK_FIRST)
        );
        assert_eq!(current("claude-acp", None, None, &listed), None);
    }

    /// Launched in Always approve, the session reports `plan`, the person
    /// picks `agent`: started again, and the new launch has no flag.
    #[test]
    fn a_pick_away_from_the_launch_mode_starts_the_agent_again_without_the_flag() {
        let launched = Some(RUN_EVERYTHING);
        assert!(relaunch_for("grok-build", launched, Some("plan"), "agent"));
        assert!(relaunch_for("grok-build", launched, Some("plan"), "plan"));
        assert!(relaunch_for(
            "grok-build",
            launched,
            Some(RUN_EVERYTHING),
            "agent"
        ));
        assert!(!relaunch_for(
            "grok-build",
            launched,
            Some(RUN_EVERYTHING),
            RUN_EVERYTHING
        ));
        let again = launch_for("grok-build", Some("agent"), grok());
        assert_eq!(again.args, ["agent", "stdio"]);
        assert_eq!(launched_in("grok-build", Some(&again)), None);
        // Not launched in one: only moves into or out of a launch mode.
        assert!(!relaunch_for("grok-build", None, Some("plan"), "agent"));
        assert!(relaunch_for(
            "grok-build",
            None,
            Some("agent"),
            RUN_EVERYTHING
        ));
        assert!(relaunch_for("grok-build", None, Some(ASK_FIRST), "agent"));
        assert!(!relaunch_for("grok-build", None, Some("agent"), "agent"));
        assert!(!relaunch_for("claude-acp", None, Some("a"), "b"));
    }

    /// A failed session starts again in the teammate's own mode, or in one
    /// its session listed and reported that is not a launch mode; never in
    /// a value the CLI made up.
    #[test]
    fn a_failed_session_starts_again_in_a_mode_that_was_checked() {
        let listed = vec![mode("agent"), mode("plan"), mode(RUN_EVERYTHING)];
        let kept = || Some(RUN_EVERYTHING.to_string());
        assert_eq!(
            after_failure(
                "grok-build",
                Some(RUN_EVERYTHING),
                kept(),
                Some("plan"),
                &listed
            ),
            kept()
        );
        assert_eq!(
            after_failure(
                "grok-build",
                None,
                Some("agent".into()),
                Some("plan"),
                &listed
            )
            .as_deref(),
            Some("plan")
        );
        assert_eq!(
            after_failure(
                "grok-build",
                None,
                Some("agent".into()),
                Some("made-up"),
                &listed
            )
            .as_deref(),
            Some("agent")
        );
        assert_eq!(
            after_failure(
                "grok-build",
                None,
                Some("agent".into()),
                Some(RUN_EVERYTHING),
                &listed
            )
            .as_deref(),
            Some("agent")
        );
        assert_eq!(after_failure("grok-build", None, None, None, &listed), None);
    }
}
