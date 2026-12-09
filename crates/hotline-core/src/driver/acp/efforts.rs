//! An effort a harness has that its ACP session does not list. Muse Code's
//! own `muse acp` session offers a mode and a model and nothing more: its
//! reasoning effort is a setting of the process, read once as it starts
//! (`muse acp -c 'reasoning_effort="high"'`), which no `session/set_config_option`
//! can change. Hotline offers it as an Effort picker beside the session's
//! own, starts Muse with the setting for a teammate that chose a level, and
//! starts the session again when a live teammate changes it, as Grok Build's
//! Always approve does (`modes.rs`). A Muse whose session lists an effort of its
//! own is left with its own, and started with nothing added.

use super::registry::Launch;
use crate::contract::{ConfigChoice, SessionConfig, SessionConfigCategory};

/// The config id Hotline gives Muse's launch effort: its own, so it cannot
/// be taken for a setting the session lists.
pub const LAUNCH_EFFORT: &str = "launch-effort";

/// The level that leaves the effort to Muse: no setting at launch, so Muse's
/// own default for the model applies. The desk shows it as Auto.
pub const AUTO: &str = "default";

const MUSE: &str = "muse-acp";

/// Muse's reasoning tiers, least first, as its help lists them. Only these
/// are ever put in its launch.
const TIERS: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

/// The `-c` key Muse reads its effort from.
const KEY: &str = "reasoning_effort";

/// Adds the effort picker to a Muse session that lists none of its own,
/// once, at `current` when that is one of its levels, else at Auto.
pub(crate) fn add(backend_id: &str, configs: &mut Vec<SessionConfig>, current: Option<&str>) {
    if backend_id != MUSE
        || configs
            .iter()
            .any(|config| config.category == Some(SessionConfigCategory::Effort))
    {
        return;
    }
    let current = current.and_then(tier).unwrap_or(AUTO);
    configs.push(SessionConfig {
        id: LAUNCH_EFFORT.to_string(),
        name: "Effort".to_string(),
        category: Some(SessionConfigCategory::Effort),
        current_id: Some(current.to_string()),
        options: std::iter::once(AUTO)
            .chain(TIERS)
            .map(|id| ConfigChoice {
                id: id.to_string(),
                name: crate::models::effort_label(id),
                description: (id == AUTO).then(|| "Muse's own default for the model.".to_string()),
                group: None,
                account: None,
                efforts: None,
                default_effort: None,
                fast: None,
                speeds: None,
            })
            .collect(),
        note: None,
    });
}

/// A session's settings after the agent sent its whole set again: the
/// launch effort it had stays, unless the agent now lists an effort itself.
pub(crate) fn keep(backend_id: &str, before: &[SessionConfig], after: &mut Vec<SessionConfig>) {
    if let Some(kept) = before
        .iter()
        .find(|config| relaunches(backend_id, &config.id))
    {
        add(backend_id, after, kept.current_id.as_deref());
    }
}

/// Whether changing this setting starts the agent again.
pub fn relaunches(backend_id: &str, config_id: &str) -> bool {
    backend_id == MUSE && config_id == LAUNCH_EFFORT
}

/// The launch for a teammate at `effort_id`: Muse with
/// `-c reasoning_effort="<tier>"` after its subcommand, for a stored effort
/// that is one of its tiers. Nothing is added for any other value, for Auto,
/// for another agent, or when Muse's session lists an effort of its own
/// (`its_own`), which is then set on the session as any agent's is.
pub(crate) fn launch_for(
    backend_id: &str,
    effort_id: Option<&str>,
    its_own: bool,
    mut launch: Launch,
) -> Launch {
    if backend_id != MUSE || its_own {
        return launch;
    }
    let Some(tier) = effort_id.and_then(tier) else {
        return launch;
    };
    if launched_at(backend_id, Some(&launch)).is_none() {
        launch.args.push("-c".to_string());
        launch.args.push(format!("{KEY}=\"{tier}\""));
    }
    launch
}

/// The effort a session started with `launch` runs at, when the launch says.
pub(crate) fn launched_at(backend_id: &str, launch: Option<&Launch>) -> Option<&'static str> {
    if backend_id != MUSE {
        return None;
    }
    let launch = launch?;
    launch.args.windows(2).find_map(|pair| {
        let value = pair[1].strip_prefix(KEY)?.strip_prefix('=')?;
        (pair[0] == "-c")
            .then(|| tier(value.trim_matches('"')))
            .flatten()
    })
}

/// Whether the agent's last offer here lists an effort of its own.
pub(crate) fn listed_by_agent(offer: Option<&crate::contract::BackendOffer>) -> bool {
    offer.is_some_and(|offer| {
        offer.configs.iter().any(|config| {
            config.category == Some(SessionConfigCategory::Effort) && config.id != LAUNCH_EFFORT
        })
    })
}

/// A value as one of Muse's tiers, or none.
fn tier(value: &str) -> Option<&'static str> {
    TIERS.into_iter().find(|tier| *tier == value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn muse() -> Launch {
        Launch {
            command: "/opt/homebrew/bin/muse".into(),
            args: vec!["acp".into()],
            env: Vec::new(),
        }
    }

    fn effort_of(id: &str) -> SessionConfig {
        SessionConfig {
            id: id.into(),
            name: "Thinking".into(),
            category: Some(SessionConfigCategory::Effort),
            current_id: Some("high".into()),
            options: Vec::new(),
            note: None,
        }
    }

    #[test]
    fn muse_is_offered_its_launch_effort_once_and_no_other_agent_is() {
        let mut configs = Vec::new();
        add("muse-acp", &mut configs, None);
        add("muse-acp", &mut configs, Some("low"));
        assert_eq!(configs.len(), 1);
        let effort = &configs[0];
        assert_eq!(effort.id, LAUNCH_EFFORT);
        assert_eq!(effort.category, Some(SessionConfigCategory::Effort));
        assert_eq!(effort.current_id.as_deref(), Some(AUTO));
        let ids: Vec<&str> = effort.options.iter().map(|one| one.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "default", "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"
            ]
        );
        let names: Vec<&str> = effort.options.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Default",
                "None",
                "Minimal",
                "Low",
                "Medium",
                "High",
                "Extra high",
                "Max",
                "Ultra"
            ]
        );
        // As the desk tidies any agent's levels, so a kept offer reads the same.
        assert_eq!(
            crate::models::tidy_efforts(effort.options.clone()),
            effort.options
        );

        let mut at = Vec::new();
        add("muse-acp", &mut at, Some("xhigh"));
        assert_eq!(at[0].current_id.as_deref(), Some("xhigh"));
        let mut junk = Vec::new();
        add("muse-acp", &mut junk, Some("turbo"));
        assert_eq!(junk[0].current_id.as_deref(), Some(AUTO));

        for other in ["claude-acp", "codex-acp", "cursor", "gemini"] {
            let mut none = Vec::new();
            add(other, &mut none, Some("high"));
            assert_eq!(none, [], "{other}");
        }
    }

    #[test]
    fn a_muse_that_lists_an_effort_of_its_own_keeps_its_own() {
        let mut configs = vec![effort_of("reasoning_effort")];
        add("muse-acp", &mut configs, Some("low"));
        assert_eq!(configs, [effort_of("reasoning_effort")]);
        assert_eq!(
            launch_for("muse-acp", Some("low"), true, muse()).args,
            ["acp"]
        );

        let offer = |configs| crate::contract::BackendOffer {
            configs,
            ..Default::default()
        };
        assert!(listed_by_agent(Some(&offer(vec![effort_of("thinking")]))));
        let mut ours = Vec::new();
        add("muse-acp", &mut ours, None);
        assert!(!listed_by_agent(Some(&offer(ours))));
        assert!(!listed_by_agent(None));
    }

    #[test]
    fn a_whole_set_sent_again_keeps_the_launch_effort_until_the_agent_lists_one() {
        let mut before = Vec::new();
        add("muse-acp", &mut before, Some("max"));
        let mut after = Vec::new();
        keep("muse-acp", &before, &mut after);
        assert_eq!(after, before);
        let mut own = vec![effort_of("thinking")];
        keep("muse-acp", &before, &mut own);
        assert_eq!(own, [effort_of("thinking")]);
        let mut never = Vec::new();
        keep("muse-acp", &[], &mut never);
        assert_eq!(never, []);
    }

    #[test]
    fn a_stored_tier_starts_muse_with_it_and_nothing_else_adds_an_argument() {
        let high = launch_for("muse-acp", Some("high"), false, muse());
        assert_eq!(high.args, ["acp", "-c", "reasoning_effort=\"high\""]);
        assert_eq!(launched_at("muse-acp", Some(&high)), Some("high"));
        // Once, however often the launch is made.
        assert_eq!(
            launch_for("muse-acp", Some("high"), false, high.clone()).args,
            high.args
        );
        let ultra = launch_for("muse-acp", Some("ultra"), false, muse());
        assert_eq!(ultra.args, ["acp", "-c", "reasoning_effort=\"ultra\""]);

        // Nothing stored, Auto, junk and anything shaped to escape the
        // argument start Muse as it is, on its own default.
        for stored in [
            None,
            Some(AUTO),
            Some(""),
            Some("High"),
            Some("turbo"),
            Some("high\" -c x=\"y"),
            Some("high --yolo"),
        ] {
            let plain = launch_for("muse-acp", stored, false, muse());
            assert_eq!(plain.args, ["acp"], "{stored:?}");
            assert_eq!(launched_at("muse-acp", Some(&plain)), None);
        }
        // Another agent is never given it.
        assert_eq!(
            launch_for("claude-acp", Some("high"), false, muse()).args,
            ["acp"]
        );
        assert_eq!(launched_at("claude-acp", Some(&high)), None);
        assert_eq!(launched_at("muse-acp", None), None);

        assert!(relaunches("muse-acp", LAUNCH_EFFORT));
        assert!(!relaunches("muse-acp", "model"));
        assert!(!relaunches("claude-acp", LAUNCH_EFFORT));
    }
}
