//! A Muse Code login's plan, read out of band from `muse usage --json`
//! (Muse 1.4.13 and later): run for the purpose, read and ended. Muse reads
//! its own sign-in; it is told not to update itself, an API key in the
//! environment is taken out so the login is the one read, it has no stdin,
//! and nothing it says goes to a person: anything it says that is not a
//! reading is no reading.
//!
//! Meta does not document the output. Muse 1.4.25 prints one object, its
//! allowance `null` with a reason when it has none to show:
//!
//! ```json
//! {"schemaVersion":1,"allowance":null,"reason":"server_sent_no_usage","hint":"…"}
//! ```
//!
//! and otherwise, as far as the binary's own schema says (its
//! `SubscriptionUsage`, the shape of its `usage/read`), the 5-hour-class
//! window and the week, each percent used (an integer, over 100 when over
//! quota) and its reset in epoch milliseconds, and the tier's id:
//!
//! ```json
//! {"schemaVersion":1,"allowance":{"tier":"…","observedAtMs":1796000000000,
//!   "window":{"usedPercent":25,"windowDurationMins":300,"resetsAtMs":1796010000000},
//!   "weekly":{"usedPercent":50,"resetsAtMs":1796400000000}}}
//! ```
//!
//! The tier is an id, often a number; it names the plan only when it reads
//! as a name.

use super::child;
use super::{FIVE_HOUR_MINUTES, WEEK_MINUTES, kind_of_minutes, order, plan_name, status_of};
use crate::contract::{PlanUsage, PlanWindow};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

/// Muse's own launcher checks for and fetches updates before it runs the
/// command unless told not to: a read is not the moment for a download.
const ENV: &[(&str, &str)] = &[("MUSE_NO_AUTO_UPDATE", "1")];

/// A key here makes Muse run on it rather than on its sign-in.
const REMOVED: &[&str] = &["META_API_KEY"];

/// The login's plan, read by running `binary usage --json` in `cwd` with
/// `env`. `None` when it could not be run, did not finish in `bound`, is too
/// old to know the command, or said nothing that reads as a plan.
pub(crate) async fn read(
    binary: &Path,
    env: &[(String, String)],
    cwd: &Path,
    bound: Duration,
    now: i64,
) -> Option<PlanUsage> {
    let out = child::output(binary, &["usage", "--json"], env, ENV, REMOVED, cwd, bound).await?;
    reading(&answer(&String::from_utf8_lossy(&out))?, now)
}

/// The one object Muse printed: the whole of what it wrote, or else its
/// last line that is an object.
fn answer(out: &str) -> Option<Value> {
    serde_json::from_str::<Value>(out.trim())
        .ok()
        .filter(Value::is_object)
        .or_else(|| {
            out.lines()
                .rev()
                .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
                .find(Value::is_object)
        })
}

/// The reading Muse's answer gives: the window and the week, whichever it
/// has, and the plan's name when the tier reads as one. `None` when it has
/// neither window.
pub(crate) fn reading(body: &Value, at: i64) -> Option<PlanUsage> {
    let usage = ["allowance", "usage"]
        .iter()
        .find_map(|key| body.get(*key).filter(|usage| usage.is_object()))
        .unwrap_or(body);
    let mut windows: Vec<PlanWindow> = [("window", FIVE_HOUR_MINUTES), ("weekly", WEEK_MINUTES)]
        .iter()
        .filter_map(|(key, minutes)| window(usage.get(*key)?, *minutes))
        .collect();
    if windows.is_empty() {
        return None;
    }
    windows.sort_by_key(|one| order(&one.kind));
    windows.dedup_by(|a, b| a.kind == b.kind);
    let plan = ["tierName", "tier"]
        .iter()
        .filter_map(|key| usage.get(*key)?.as_str())
        .find(|tier| tier.chars().any(char::is_alphabetic))
        .and_then(plan_name);
    Some(PlanUsage {
        windows,
        at,
        plan,
        banked: None,
        banked_expires_at: None,
    })
}

/// One window, when it says how much of it is used; its length when it
/// says one, else `fallback_minutes`.
fn window(limit: &Value, fallback_minutes: i64) -> Option<PlanWindow> {
    let used = limit
        .get("usedPercent")?
        .as_f64()
        .filter(|used| used.is_finite())?
        .clamp(0.0, 100.0);
    let minutes = limit
        .get("windowDurationMins")
        .and_then(Value::as_i64)
        .filter(|minutes| *minutes > 0)
        .unwrap_or(fallback_minutes);
    Some(PlanWindow {
        kind: kind_of_minutes(minutes),
        used_percent: Some(used),
        resets_at: limit
            .get("resetsAtMs")
            .and_then(Value::as_f64)
            .filter(|at| at.is_finite() && *at > 0.0)
            .map(|at| at as i64),
        window_minutes: Some(minutes),
        label: None,
        status: status_of(used),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::PlanStatus;
    use serde_json::json;

    /// What Muse 1.4.25 printed for a subscriber with nothing used in the
    /// window yet.
    const NOTHING_YET: &str = r#"{"schemaVersion":1,"allowance":null,"reason":"server_sent_no_usage","hint":"the server sent no usage data for this subscription; this can happen before your first use in a new window"}"#;

    /// The allowance in the shape of Muse's own `SubscriptionUsage`, with
    /// invented figures, and a field the desk does not know.
    const ALLOWANCE: &str = r#"{"schemaVersion":1,"allowance":{"tier":"pro","observedAtMs":1796000000000,"window":{"usedPercent":83,"windowDurationMins":300,"resetsAtMs":1796010000000},"weekly":{"usedPercent":112,"resetsAtMs":1796400000000},"extra":{"anything":true}}}"#;

    #[test]
    fn the_window_is_the_five_hour_one_and_the_week_the_weekly_one() {
        let plan = reading(&answer(ALLOWANCE).unwrap(), 7).expect("a reading");
        assert_eq!(plan.at, 7);
        assert_eq!(plan.plan.as_deref(), Some("Pro"));
        assert_eq!(
            plan.windows,
            [
                PlanWindow {
                    kind: "five_hour".into(),
                    used_percent: Some(83.0),
                    resets_at: Some(1_796_010_000_000),
                    window_minutes: Some(300),
                    label: None,
                    status: PlanStatus::Warning,
                },
                PlanWindow {
                    kind: "seven_day".into(),
                    used_percent: Some(100.0),
                    resets_at: Some(1_796_400_000_000),
                    window_minutes: Some(10_080),
                    label: None,
                    status: PlanStatus::Limited,
                },
            ]
        );
    }

    #[test]
    fn no_allowance_a_missing_window_or_garbage_reads_as_no_more_than_it_says() {
        // Nothing used yet, signed out, an API key: no reading.
        assert_eq!(reading(&answer(NOTHING_YET).unwrap(), 1), None);
        for reason in ["no_allowance", "api_key", "not_logged_in"] {
            let body = json!({"schemaVersion": 1, "allowance": null, "reason": reason});
            assert_eq!(reading(&body, 1), None, "{reason}");
        }
        // Only the week: the week alone, with no 5-hour line.
        let body = json!({"allowance": {"tier": "pro", "weekly": {"usedPercent": 4}}});
        let plan = reading(&body, 1).unwrap();
        assert_eq!(plan.windows.len(), 1);
        assert_eq!(plan.windows[0].kind, "seven_day");
        assert_eq!(plan.windows[0].resets_at, None);
        // A window with no figure is no window.
        let body =
            json!({"allowance": {"window": {"resetsAtMs": 5}, "weekly": {"usedPercent": "lots"}}});
        assert_eq!(reading(&body, 1), None);
        // What an older Muse, or something else, says.
        for out in [
            "",
            "error: unrecognized subcommand 'usage'\n",
            "Tier: pro\nWindow: 3% used, resets 18:00\n",
            "[1, 2]",
            "{\"schemaVersion\":1,\"allowance\":",
        ] {
            assert_eq!(
                answer(out).and_then(|body| reading(&body, 1)),
                None,
                "{out:?}"
            );
        }
    }

    #[test]
    fn a_tier_that_is_a_number_names_no_plan() {
        let with_tier = |tier: Value| {
            reading(
                &json!({"allowance": {"tier": tier, "window": {"usedPercent": 1}}}),
                1,
            )
            .unwrap()
            .plan
        };
        assert_eq!(with_tier(json!(3)), None);
        assert_eq!(with_tier(json!("4821")), None);
        assert_eq!(with_tier(json!(null)), None);
        assert_eq!(with_tier(json!("muse_pro")).as_deref(), Some("Muse Pro"));
        // The tier's display name, where Muse gives one, comes first.
        let plan = reading(
            &json!({"usage": {"tier": "7", "tierName": "Muse Plus", "weekly": {"usedPercent": 1}}}),
            1,
        )
        .unwrap();
        assert_eq!(plan.plan.as_deref(), Some("Muse Plus"));
    }

    #[test]
    fn the_answer_is_the_last_object_when_muse_says_more_than_one_thing() {
        let out = format!("Muse Code was updated.\n{ALLOWANCE}\n");
        assert!(reading(&answer(&out).unwrap(), 1).is_some());
    }

    #[cfg(unix)]
    mod run {
        use super::*;
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;

        fn scratch(name: &str) -> PathBuf {
            let folder = std::env::temp_dir().join(format!(
                "hotline-muse-usage-{name}-{}-{}",
                std::process::id(),
                chrono::Local::now()
                    .timestamp_nanos_opt()
                    .unwrap_or_default()
            ));
            std::fs::create_dir_all(&folder).unwrap();
            folder
        }

        /// A stand-in `muse` that writes its process id, its arguments, the
        /// variables the desk sets or takes out, and whether it has a stdin
        /// to `seen`, then runs `body`.
        fn fake_muse(folder: &Path, body: &str) -> PathBuf {
            let script = folder.join("muse");
            let seen = folder.join("seen");
            std::fs::write(
                &script,
                format!(
                    "#!/bin/sh\necho $$ > '{pid}'\n{{ echo \"args=$*\"; echo \"update=${{MUSE_NO_AUTO_UPDATE-unset}}\"; echo \"key=${{META_API_KEY-unset}}\"; echo \"home=${{MUSE_TEST_HOME-unset}}\"; if read -r line; then echo stdin=some; else echo stdin=none; fi; }} > '{seen}'\n{body}\n",
                    pid = folder.join("pid").display(),
                    seen = seen.display(),
                ),
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            script
        }

        /// Whether the process whose id is in `file` is gone, given a
        /// moment for an orphan to be reaped.
        async fn gone(file: &Path) -> bool {
            let pid: i32 = std::fs::read_to_string(file)
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            for _ in 0..40 {
                // Safety: signal 0 only asks whether the process exists.
                if unsafe { libc::kill(pid, 0) != 0 } {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            false
        }

        #[tokio::test]
        async fn muse_is_asked_once_without_updating_or_an_api_key_and_read() {
            let folder = scratch("reading");
            let muse = fake_muse(&folder, &format!("printf '%s\\n' '{ALLOWANCE}'"));
            let env = vec![
                (
                    "META_API_KEY".to_string(),
                    "meta-key-from-the-launch".to_string(),
                ),
                ("MUSE_TEST_HOME".to_string(), "kept".to_string()),
            ];
            let plan = read(&muse, &env, &folder.join("cwd"), Duration::from_secs(10), 7)
                .await
                .expect("a reading");
            assert_eq!(plan.windows.len(), 2);
            assert_eq!(plan.plan.as_deref(), Some("Pro"));
            let seen = std::fs::read_to_string(folder.join("seen")).unwrap();
            assert_eq!(
                seen.lines().collect::<Vec<_>>(),
                [
                    "args=usage --json",
                    "update=1",
                    "key=unset",
                    "home=kept",
                    "stdin=none"
                ]
            );
            let _ = std::fs::remove_dir_all(folder);
        }

        #[tokio::test]
        async fn an_older_muse_garbage_a_missing_one_or_a_slow_one_is_no_reading() {
            let folder = scratch("older");
            let muse = fake_muse(
                &folder,
                "echo \"error: unrecognized subcommand 'usage'\" >&2\nexit 2",
            );
            let cwd = folder.join("cwd");
            assert_eq!(
                read(&muse, &[], &cwd, Duration::from_secs(10), 1).await,
                None
            );
            let muse = fake_muse(&folder, "head -c 100000 /dev/urandom");
            assert_eq!(
                read(&muse, &[], &cwd, Duration::from_secs(10), 1).await,
                None
            );
            assert_eq!(
                read(
                    &folder.join("no-muse-here"),
                    &[],
                    &cwd,
                    Duration::from_secs(10),
                    1
                )
                .await,
                None
            );
            // One that never finishes is killed when its time is up, with
            // what it started.
            let muse = fake_muse(
                &folder,
                "sleep 30 &\necho $! > \"$(dirname \"$0\")/grandchild\"\nsleep 30",
            );
            let started = std::time::Instant::now();
            assert_eq!(
                read(&muse, &[], &cwd, Duration::from_millis(500), 1).await,
                None
            );
            assert!(started.elapsed() < Duration::from_secs(10));
            assert!(
                gone(&folder.join("pid")).await,
                "the slow Muse is killed, not left running"
            );
            assert!(
                gone(&folder.join("grandchild")).await,
                "and what it started with it"
            );
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}
