//! The credits payload of xAI's billing endpoint, as Grok 1.x hands it back
//! from its `_x.ai/billing` ACP method ([`super::grok_cli`]), read into a
//! plan's one window; and the Grok home, where the CLI keeps its files.
//!
//! The desk reads no Grok sign-in. Through 0.51 it read `auth.json` in the
//! Grok home and asked the endpoint itself when the CLI could not say; that
//! read is gone (see docs/security.md, "A harness login's plan, read out of band").
//!
//! ```json
//! {"config":{"creditUsagePercent":3.0,"currentPeriod":{"type":"USAGE_PERIOD_TYPE_WEEKLY",
//!   "start":"2026-10-27T18:30:44.429840+00:00","end":"2026-11-03T18:30:44.429840+00:00"}}}
//! ```

use super::{MONTH_MINUTES, WEEK_MINUTES, kind_of_minutes, status_of};
use crate::contract::{PlanUsage, PlanWindow};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The variable `name`, when set to something.
fn set(env: &(dyn Fn(&str) -> Option<String> + Sync), name: &str) -> Option<String> {
    env(name).filter(|value| !value.trim().is_empty())
}

/// The Grok home: `GROK_HOME`, else `.grok` in the user's home.
pub(crate) fn grok_home(env: &(dyn Fn(&str) -> Option<String> + Sync)) -> Option<PathBuf> {
    set(env, "GROK_HOME")
        .map(|home| PathBuf::from(home.trim()))
        .or_else(|| {
            set(env, "HOME")
                .or_else(|| set(env, "USERPROFILE"))
                .map(|home| Path::new(&home).join(".grok"))
        })
}

/// The reading a billing answer gives: one window, the current period's
/// credits used, weekly or monthly as the period says.
pub(crate) fn reading(body: &Value, at: i64) -> Option<PlanUsage> {
    let config = body.get("config")?;
    let period = config.get("currentPeriod");
    let period_type = period
        .and_then(|period| period.get("type"))
        .and_then(Value::as_str)
        .map(|kind| kind.trim_start_matches("USAGE_PERIOD_TYPE_"));
    let boundary = |name: &str| {
        period
            .and_then(|period| period.get(name))
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
    };
    let (start, end) = (boundary("start"), boundary("end"));
    let minutes = match (period_type, start, end) {
        (_, Some(start), Some(end)) if end > start => Some((end - start) / 60_000),
        (Some("WEEKLY"), ..) => Some(WEEK_MINUTES),
        (Some("MONTHLY"), ..) => Some(MONTH_MINUTES),
        _ => None,
    };
    let used = match config.get("creditUsagePercent").and_then(Value::as_f64) {
        Some(used) if used.is_finite() => used.clamp(0.0, 100.0),
        // Grok leaves out a use of nothing, keeping the period.
        None if minutes.is_some() && start.is_some() => 0.0,
        _ => return None,
    };
    let kind = match period_type {
        Some("WEEKLY") => "seven_day".to_string(),
        Some("MONTHLY") => "monthly".to_string(),
        _ => minutes.map_or_else(|| "period".to_string(), kind_of_minutes),
    };
    Some(PlanUsage {
        windows: vec![PlanWindow {
            kind,
            used_percent: Some(used),
            resets_at: end,
            window_minutes: minutes,
            label: None,
            status: status_of(used),
        }],
        at,
        plan: None,
        banked: None,
        banked_expires_at: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::PlanStatus;

    #[test]
    fn a_weekly_period_is_the_weekly_window_resetting_at_its_end() {
        let plan = reading(
            &serde_json::json!({ "config": {
                "creditUsagePercent": 3.0,
                "currentPeriod": {
                    "type": "USAGE_PERIOD_TYPE_WEEKLY",
                    "start": "2026-10-27T18:30:44.429840+00:00",
                    "end": "2026-11-03T18:30:44.429840+00:00"
                },
                "productUsage": [{ "product": "GrokBuild", "usagePercent": 3.0 }]
            }}),
            5,
        )
        .unwrap();
        assert_eq!(
            plan.windows,
            [PlanWindow {
                kind: "seven_day".into(),
                used_percent: Some(3.0),
                resets_at: Some(1_793_730_644_429),
                window_minutes: Some(10_080),
                label: None,
                status: PlanStatus::Allowed,
            }]
        );
        assert_eq!(plan.at, 5);
        // A period with nothing used yet, which Grok says by leaving the
        // figure out.
        let plan = reading(
            &serde_json::json!({ "config": { "currentPeriod": {
                "type": "USAGE_PERIOD_TYPE_MONTHLY",
                "start": "2026-10-01T00:00:00Z",
                "end": "2026-10-31T00:00:00Z"
            }}}),
            5,
        )
        .unwrap();
        assert_eq!(plan.windows[0].kind, "monthly");
        assert_eq!(plan.windows[0].used_percent, Some(0.0));
        assert_eq!(plan.windows[0].window_minutes, Some(30 * 24 * 60));
        // Nothing to go on is no reading, never an empty one.
        assert_eq!(reading(&serde_json::json!({ "config": {} }), 5), None);
        assert_eq!(reading(&serde_json::json!({}), 5), None);
    }

    #[test]
    fn the_grok_home_is_grok_home_else_dot_grok() {
        let env = |name: &str| match name {
            "GROK_HOME" => Some(" /elsewhere ".to_string()),
            "HOME" => Some("/home/ada".to_string()),
            _ => None,
        };
        assert_eq!(grok_home(&env), Some(PathBuf::from("/elsewhere")));
        let env = |name: &str| (name == "HOME").then(|| "/home/ada".to_string());
        assert_eq!(grok_home(&env), Some(PathBuf::from("/home/ada/.grok")));
        assert_eq!(grok_home(&|_: &str| None), None);
    }
}
