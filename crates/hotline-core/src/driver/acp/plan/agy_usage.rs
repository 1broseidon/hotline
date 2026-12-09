//! A Google Antigravity login's quota, read out of band from
//! `agy usage --json` (the `agy` CLI, 1.5.22 and later): run for the
//! purpose, read and ended.
//!
//! It is the `agy` the desk's Antigravity teammates run on (`agy acp`,
//! [`super::registry`]), run with the environment they get: the desk's own,
//! so the same `HOME`, and the catalogue entry's over it. Both use the CLI's
//! own profile, `$HOME/.gemini/antigravity-cli`: `agy usage` has no flag for
//! another and, as 1.5.27 shows, ignores `GEMINI_HOME`,
//! `ANTIGRAVITY_APP_DATA_DIR` and `ANTIGRAVITY_GEMINI_DIR`, which is why the
//! sessions are started with no profile flags. So the quota read is the
//! sessions' sign-in's; the desk reads and copies no token. While the
//! teammates run on the registry's packaged server (no `agy` 1.5.22 or
//! newer) no quota is read: that server has no such command.
//!
//! It is told not to update itself, has no stdin, ten seconds and 256 KB of
//! stdout, and nothing it says goes to a person: a signed-out `agy` (1.5.27
//! says "Error: Please sign in to view account usage." and exits 1), an
//! older one (`unexpected argument "usage"`, as 1.5.21 says it), an API-key
//! sign-in (which has no quota), a slow one or anything that is not a reading
//! is no reading, and one line in the desk's log.
//!
//! As 1.5.22 prints it (the recorded fixture in the tests), the quota comes
//! in groups metered apart, Gemini's and the other models' ("Claude and GPT
//! models"), each with a bucket per window, `5h` or `weekly`, saying the
//! fraction left and when it resets; a window not started yet resets at the
//! Unix epoch.
//!
//! Gemini's group is the plan's main windows, `five_hour` and `seven_day`,
//! as every other agent's. Another group's are windows of their own, kinds
//! `five_hour_<group>` and `seven_day_<group>`, labelled with the group's
//! short name ("Claude/GPT 5h"), as Claude Code's model windows are. Beside
//! another group's, the main windows are labelled by their own group the
//! same way ("Gemini 5h", "Gemini week") with their kinds unchanged; a
//! reading of one group leaves them unlabelled, the plan's "5h" and week.

use super::child::{Ran, Run, Unrun};
use super::{FIVE_HOUR_MINUTES, WEEK_MINUTES, order, status_of};
use crate::contract::{PlanUsage, PlanWindow};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

/// The `agy` launcher fetches and installs updates unless told not to: a
/// read is not the moment for one.
const ENV: &[(&str, &str)] = &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")];

/// How long `agy usage` has to answer.
pub(crate) const BOUND: Duration = Duration::from_secs(10);

/// The most of stdout read: an answer is a few hundred bytes.
const MOST: usize = 256 * 1024;

/// The `agy` a session launch runs, when it is `agy acp`: the binary the
/// quota is read with.
pub(crate) fn sessions_agy(launch: &super::registry::Launch) -> Option<&Path> {
    (launch.args.first().map(String::as_str) == Some("acp")
        && Path::new(&launch.command)
            .file_stem()
            .is_some_and(|stem| stem == "agy"))
    .then(|| Path::new(&launch.command))
}

/// The login's quota, read by running `binary usage --json` in `cwd` with
/// `env`. `None`, with one line in the log, when it could not be run, did
/// not finish in `bound`, failed, or said nothing that reads as a quota.
pub(crate) async fn read(
    binary: &Path,
    env: &[(String, String)],
    cwd: &Path,
    bound: Duration,
    now: i64,
) -> Option<PlanUsage> {
    let run = Run {
        args: &["usage", "--json"],
        env,
        extra: ENV,
        remove: &[],
        cwd,
        bound,
        most: MOST,
        keep_stderr: true,
    };
    let read = match run.run(binary).await {
        Ok(ran) => taken(&ran, now),
        Err(Unrun::Unstarted) => Err("agy could not be started".to_string()),
        Err(Unrun::Overlong) => Err("agy said too much".to_string()),
        Err(Unrun::Late) => Err(format!("agy took over {}s", bound.as_secs())),
    };
    read.inspect_err(|why| eprintln!("[plan] Antigravity's quota was not read: {why}"))
        .ok()
}

/// The quota a finished `agy usage` gave, or why it gave none, in the desk's
/// own words: never what it wrote.
fn taken(ran: &Ran, now: i64) -> Result<PlanUsage, String> {
    if !ran.success {
        let said = String::from_utf8_lossy(&ran.stderr).to_lowercase();
        return Err(if said.contains("please sign in") {
            "agy is not signed in".to_string()
        } else if said.contains("unexpected argument \"usage\"") {
            "agy is older than 1.5.22".to_string()
        } else {
            match ran.code {
                Some(code) => format!("agy exited with {code}"),
                None => "agy was stopped by a signal".to_string(),
            }
        });
    }
    let out = String::from_utf8_lossy(&ran.stdout);
    answer(&out)
        .and_then(|body| reading(&body, now))
        .ok_or_else(|| "agy said no quota".to_string())
}

/// The one object `agy` printed: the whole of what it wrote, or else its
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

/// The reading `agy usage --json`'s answer gives: a window per bucket that
/// says its window and the fraction left. `None` when the command did not
/// succeed or no bucket reads.
pub(crate) fn reading(body: &Value, at: i64) -> Option<PlanUsage> {
    if body.get("status")?.as_str()? != "SUCCESS" {
        return None;
    }
    let command = body.get("command")?;
    if command.get("name")?.as_str()? != "usage" {
        return None;
    }
    let groups = command.get("data")?.get("groups")?.as_array()?;
    let named = |group: &Value| {
        group
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    // Gemini's group is the main one; without one, the first.
    let main = groups
        .iter()
        .position(|group| named(group).to_lowercase().contains("gemini"))
        .unwrap_or(0);
    let mut windows: Vec<PlanWindow> = Vec::new();
    for (place, group) in groups.iter().enumerate() {
        let owner = (place != main).then(|| short_name(&named(group)));
        let buckets = group.get("buckets").and_then(Value::as_array);
        for bucket in buckets.into_iter().flatten() {
            let Some(window) = window(bucket, owner.as_deref()) else {
                continue;
            };
            // Two buckets of one window: the tighter stands for it.
            let room = windows.len() < MOST_WINDOWS;
            match windows.iter_mut().find(|one| one.kind == window.kind) {
                Some(one) if one.used_percent < window.used_percent => *one = window,
                Some(_) => {}
                // A reading holds a few windows at most; past them, none more.
                None if room => windows.push(window),
                None => {}
            }
        }
    }
    if windows.is_empty() {
        return None;
    }
    // Beside another pool's windows, the main pool's are named by it too
    // ("Gemini 5h" beside "Claude/GPT 5h"); alone, they are the plan's.
    let beside_another = windows.iter().any(|one| one.label.is_some());
    let main_name = groups.get(main).map(|group| short_name(&named(group)));
    if let Some(owner) = main_name.filter(|_| beside_another) {
        for one in windows.iter_mut().filter(|one| one.label.is_none()) {
            one.label = period_of(&one.kind).map(|period| clip_label(&format!("{owner} {period}")));
        }
    }
    windows.sort_by_key(|one| order(&one.kind));
    Some(PlanUsage {
        windows,
        at,
        // The tier's name comes with every session Antigravity opens.
        plan: None,
        banked: None,
        banked_expires_at: None,
    })
}

/// `label` cut to [`MOST_LABEL_CHARS`] characters, ending in `…` when cut.
fn clip_label(label: &str) -> String {
    if label.chars().count() <= MOST_LABEL_CHARS {
        return label.to_string();
    }
    let mut cut: String = label.chars().take(MOST_LABEL_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// The most windows one reading keeps: the main two and three groups'.
const MOST_WINDOWS: usize = 8;

/// The longest a window's label may be, in characters.
const MOST_LABEL_CHARS: usize = 40;

/// One bucket's window, when it says which window it is (`5h` or
/// `weekly`) and the fraction of it left. `owner` is the short name of the
/// group it is in, unless that is the main one.
fn window(bucket: &Value, owner: Option<&str>) -> Option<PlanWindow> {
    let (kind, minutes) = match bucket.get("window")?.as_str()? {
        "5h" => ("five_hour", FIVE_HOUR_MINUTES),
        "weekly" => ("seven_day", WEEK_MINUTES),
        _ => return None,
    };
    let period = period_of(kind)?;
    let left = bucket
        .get("remaining_fraction")?
        .as_f64()
        .filter(|left| left.is_finite())?;
    let used = ((1.0 - left) * 100.0).clamp(0.0, 100.0);
    // A window not started yet resets at the Unix epoch: no reset to show.
    let resets_at = bucket
        .get("reset_time")
        .and_then(Value::as_str)
        .and_then(|stamp| chrono::DateTime::parse_from_rfc3339(stamp).ok())
        .map(|stamp| stamp.timestamp_millis())
        .filter(|at| *at > 0);
    let (kind, label) = match owner {
        None => (kind.to_string(), None),
        Some(owner) => (
            format!("{kind}_{}", slug(owner)),
            Some(clip_label(&format!("{owner} {period}"))),
        ),
    };
    Some(PlanWindow {
        kind,
        used_percent: Some(used),
        resets_at,
        window_minutes: Some(minutes),
        label,
        status: status_of(used),
    })
}

/// A main window's length as a label says it after the pool's name:
/// `five_hour` is "5h", `seven_day` is "week".
fn period_of(kind: &str) -> Option<&'static str> {
    match kind {
        "five_hour" => Some("5h"),
        "seven_day" => Some("week"),
        _ => None,
    }
}

/// A group's name as short as a line has room for: "Claude and GPT models"
/// is "Claude/GPT".
fn short_name(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let words = match words.split_last() {
        Some((last, rest)) if last.eq_ignore_ascii_case("models") => rest,
        _ => &words[..],
    };
    let short = words.join(" ").replace(" and ", "/");
    if short.is_empty() {
        "Other".to_string()
    } else {
        short
    }
}

/// A short name as a kind's suffix: "Claude/GPT" is `claude_gpt`.
fn slug(name: &str) -> String {
    name.to_lowercase()
        .split(|letter: char| !letter.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::PlanStatus;
    use serde_json::json;

    /// As `agy usage --json` 1.5.22 printed it (bucket descriptions
    /// trimmed): Gemini's week part used and its 5 hours used up, and the
    /// other models' 5 hours not started yet.
    const RECORDED: &str = r#"{"conversation_id":"","status":"SUCCESS","response":"","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.4327886402606964,"reset_time":"2026-12-08T06:54:52Z"},{"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":0,"reset_time":"2026-12-02T20:37:12Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"}]}]}}}"#;

    fn ms(stamp: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(stamp)
            .unwrap()
            .timestamp_millis()
    }

    fn with_groups(groups: Value) -> Value {
        json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": groups}}})
    }

    /// However many groups and buckets agy lists, a reading keeps eight
    /// windows at most, and a label is forty characters at most.
    #[test]
    fn a_reading_keeps_eight_windows_and_short_labels() {
        let bucket = |window: &str| json!({"window": window, "remaining_fraction": 0.5});
        let groups: Vec<Value> = (0..12)
            .map(|at| {
                json!({
                    "name": format!("Group {at} with a name far longer than any label should ever be"),
                    "buckets": [bucket("5h"), bucket("weekly")],
                })
            })
            .collect();
        let plan = reading(&with_groups(Value::Array(groups)), 1).expect("a reading");
        assert_eq!(plan.windows.len(), 8);
        for window in &plan.windows {
            let chars = window
                .label
                .as_deref()
                .map_or(0, |label| label.chars().count());
            assert!(chars <= 40, "{:?}", window.label);
        }
        assert!(plan.windows.iter().any(|window| {
            window
                .label
                .as_deref()
                .is_some_and(|label| label.ends_with('…'))
        }));
    }

    /// The recorded reading, as the menu names it: "Gemini 5h" beside
    /// "Claude/GPT 5h", then "Gemini week"; the kinds stay the plan's.
    #[test]
    fn geminis_group_is_the_main_windows_and_the_other_models_are_their_own() {
        let plan = reading(&answer(RECORDED).unwrap(), 7).expect("a reading");
        assert_eq!(plan.at, 7);
        assert_eq!(plan.plan, None);
        assert_eq!(plan.windows.len(), 3);
        assert_eq!(
            plan.windows[0],
            PlanWindow {
                kind: "five_hour".into(),
                used_percent: Some(100.0),
                resets_at: Some(ms("2026-12-02T20:37:12Z")),
                window_minutes: Some(300),
                label: Some("Gemini 5h".into()),
                status: PlanStatus::Limited,
            }
        );
        let week = &plan.windows[1];
        assert_eq!(week.kind, "seven_day");
        assert!((week.used_percent.unwrap() - 56.721_135_973_930_36).abs() < 1e-9);
        assert_eq!(week.resets_at, Some(ms("2026-12-08T06:54:52Z")));
        assert_eq!(week.window_minutes, Some(10_080));
        assert_eq!(week.label.as_deref(), Some("Gemini week"));
        assert_eq!(week.status, PlanStatus::Allowed);
        // Not started: nothing used, and no reset to show.
        assert_eq!(
            plan.windows[2],
            PlanWindow {
                kind: "five_hour_claude_gpt".into(),
                used_percent: Some(0.0),
                resets_at: None,
                window_minutes: Some(300),
                label: Some("Claude/GPT 5h".into()),
                status: PlanStatus::Allowed,
            }
        );
    }

    #[test]
    fn another_groups_week_is_labelled_and_gemini_leads_wherever_it_is_listed() {
        let body = with_groups(json!([
            {"name": "Claude and GPT models", "buckets": [
                {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.85, "reset_time": "2026-12-08T06:54:52Z"},
                {"id": "3p-5h", "window": "5h", "remaining_fraction": 0.1, "reset_time": "2026-12-02T20:37:12Z"}
            ]},
            {"name": "Gemini Models", "buckets": [
                {"id": "gemini-5h", "window": "5h", "remaining_fraction": 0.5, "reset_time": "2026-12-02T20:37:12Z"}
            ]}
        ]));
        let plan = reading(&body, 1).unwrap();
        let said: Vec<(&str, Option<&str>, PlanStatus)> = plan
            .windows
            .iter()
            .map(|one| (one.kind.as_str(), one.label.as_deref(), one.status))
            .collect();
        assert_eq!(
            said,
            [
                ("five_hour", Some("Gemini 5h"), PlanStatus::Allowed),
                (
                    "seven_day_claude_gpt",
                    Some("Claude/GPT week"),
                    PlanStatus::Allowed
                ),
                (
                    "five_hour_claude_gpt",
                    Some("Claude/GPT 5h"),
                    PlanStatus::Warning
                ),
            ]
        );
    }

    /// One group read: its windows are the plan's own, "5h" and the week,
    /// with no pool's name, whichever group it is.
    #[test]
    fn a_reading_of_one_group_leaves_its_windows_unlabelled() {
        for name in ["Gemini Models", "Claude and GPT models"] {
            let body = with_groups(json!([{"name": name, "buckets": [
                {"id": "a", "window": "5h", "remaining_fraction": 0.5},
                {"id": "b", "window": "weekly", "remaining_fraction": 0.25}
            ]}]));
            let said: Vec<(String, Option<String>)> = reading(&body, 1)
                .unwrap()
                .windows
                .into_iter()
                .map(|one| (one.kind, one.label))
                .collect();
            assert_eq!(
                said,
                [("five_hour".into(), None), ("seven_day".into(), None)],
                "{name}"
            );
        }
        // A second group with nothing that reads is not beside the first.
        let body = with_groups(json!([
            {"name": "Gemini Models", "buckets": [{"id": "a", "window": "5h", "remaining_fraction": 0.5}]},
            {"name": "Claude and GPT models", "buckets": [{"id": "b", "window": "daily", "remaining_fraction": 0.5}]}
        ]));
        assert_eq!(reading(&body, 1).unwrap().windows[0].label, None);
    }

    #[test]
    fn a_bucket_without_a_fraction_or_a_known_window_is_left_out() {
        let body = with_groups(json!([{"name": "Gemini Models", "buckets": [
            {"id": "a", "window": "weekly", "reset_time": "2026-12-08T06:54:52Z"},
            {"id": "b", "window": "weekly", "remaining_fraction": "half"},
            {"id": "c", "window": "daily", "remaining_fraction": 0.5},
            {"id": "d", "remaining_fraction": 0.5},
            {"id": "e", "window": "5h", "remaining_fraction": 1.4, "reset_time": "not a time"}
        ]}]));
        let plan = reading(&body, 1).unwrap();
        assert_eq!(plan.windows.len(), 1);
        let five = &plan.windows[0];
        assert_eq!(five.kind, "five_hour");
        // More than all left is nothing used; a reset that does not read is none.
        assert_eq!(five.used_percent, Some(0.0));
        assert_eq!(five.resets_at, None);
        // Nothing that reads is no reading.
        let body = with_groups(json!([{"name": "Gemini Models", "buckets": [
            {"id": "a", "window": "weekly"}
        ]}]));
        assert_eq!(reading(&body, 1), None);
        assert_eq!(reading(&with_groups(json!([])), 1), None);
    }

    #[test]
    fn two_buckets_of_one_window_read_as_the_tighter() {
        let body = with_groups(json!([{"name": "Gemini Models", "buckets": [
            {"id": "a", "window": "5h", "remaining_fraction": 0.7},
            {"id": "b", "window": "5h", "remaining_fraction": 0.2},
            {"id": "c", "window": "5h", "remaining_fraction": 0.9}
        ]}]));
        let plan = reading(&body, 1).unwrap();
        assert_eq!(plan.windows.len(), 1);
        assert!((plan.windows[0].used_percent.unwrap() - 80.0).abs() < 1e-9);
    }

    #[test]
    fn a_command_that_did_not_succeed_or_garbage_is_no_reading() {
        let mut failed: Value = serde_json::from_str(RECORDED).unwrap();
        failed["status"] = json!("ERROR");
        assert_eq!(reading(&failed, 1), None);
        let mut other: Value = serde_json::from_str(RECORDED).unwrap();
        other["command"]["name"] = json!("agents");
        assert_eq!(reading(&other, 1), None);
        for out in [
            "",
            "Error: unexpected argument \"usage\".\n",
            "Gemini Models: 43% left\n",
            "[1, 2]",
            "{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\",\"data\":{}}}",
            "{\"status\":\"SUCCESS\",\"command\":",
        ] {
            assert_eq!(
                answer(out).and_then(|body| reading(&body, 1)),
                None,
                "{out:?}"
            );
        }
        // A notice before the answer leaves the answer read.
        let out = format!("An update is available.\n{RECORDED}\n");
        assert!(answer(&out).and_then(|body| reading(&body, 1)).is_some());
    }

    #[test]
    fn why_a_failed_agy_gave_nothing_is_said_in_the_desks_words_never_its_own() {
        let ran = |stderr: &str, code: Option<i32>| Ran {
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
            success: false,
            code,
        };
        assert_eq!(
            taken(
                &ran("Error: Please sign in to view account usage.", Some(1)),
                1
            ),
            Err("agy is not signed in".to_string())
        );
        assert_eq!(
            taken(&ran("Error: unexpected argument \"usage\".", Some(2)), 1),
            Err("agy is older than 1.5.22".to_string())
        );
        assert_eq!(
            taken(&ran("token=abc123 refused", Some(3)), 1),
            Err("agy exited with 3".to_string())
        );
        assert_eq!(
            taken(&ran("", None), 1),
            Err("agy was stopped by a signal".to_string())
        );
        let succeeded = Ran {
            stdout: b"not json".to_vec(),
            stderr: Vec::new(),
            success: true,
            code: Some(0),
        };
        assert_eq!(taken(&succeeded, 1), Err("agy said no quota".to_string()));
    }

    #[test]
    fn a_groups_short_name_drops_models_and_joins_with_a_slash() {
        assert_eq!(short_name("Claude and GPT models"), "Claude/GPT");
        assert_eq!(short_name("Gemini Models"), "Gemini");
        assert_eq!(short_name("  "), "Other");
        assert_eq!(short_name("Models"), "Other");
        assert_eq!(slug("Claude/GPT"), "claude_gpt");
        assert_eq!(slug("Other"), "other");
    }

    #[cfg(unix)]
    mod run {
        use super::*;
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;

        fn scratch(name: &str) -> PathBuf {
            let folder = std::env::temp_dir().join(format!(
                "hotline-agy-usage-{name}-{}-{}",
                std::process::id(),
                chrono::Local::now()
                    .timestamp_nanos_opt()
                    .unwrap_or_default()
            ));
            std::fs::create_dir_all(&folder).unwrap();
            folder
        }

        /// A stand-in `agy` that writes its process id, its arguments, the
        /// variables the desk sets or passes on, and whether it has a stdin
        /// to `seen`, then runs `body`.
        fn fake_agy(folder: &Path, body: &str) -> PathBuf {
            let script = folder.join("agy");
            let seen = folder.join("seen");
            std::fs::write(
                &script,
                format!(
                    "#!/bin/sh\necho $$ > '{pid}'\n{{ echo \"args=$*\"; echo \"update=${{AGY_CLI_DISABLE_AUTO_UPDATE-unset}}\"; echo \"home=${{HOME-unset}}\"; echo \"launch=${{AGY_TEST_LAUNCH-unset}}\"; if read -r line; then echo stdin=some; else echo stdin=none; fi; }} > '{seen}'\n{body}\n",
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
        async fn agy_is_asked_once_without_updating_with_the_teammates_environment() {
            let folder = scratch("reading");
            let agy = fake_agy(&folder, &format!("printf '%s\\n' '{RECORDED}'"));
            let env = vec![("AGY_TEST_LAUNCH".to_string(), "kept".to_string())];
            let plan = read(&agy, &env, &folder.join("cwd"), BOUND, 7)
                .await
                .expect("a reading");
            assert_eq!(plan.windows.len(), 3);
            assert_eq!(plan.at, 7);
            let seen = std::fs::read_to_string(folder.join("seen")).unwrap();
            // The desk's own HOME: the sign-in the teammates' server reads.
            let home = match std::env::var("HOME") {
                Ok(home) => format!("home={home}"),
                Err(_) => "home=unset".to_string(),
            };
            assert_eq!(
                seen.lines().collect::<Vec<_>>(),
                [
                    "args=usage --json",
                    "update=true",
                    home.as_str(),
                    "launch=kept",
                    "stdin=none"
                ]
            );
            let _ = std::fs::remove_dir_all(folder);
        }

        /// A stand-in `agy` that says `version`, and answers `usage --json`
        /// with the recorded fixture after writing what it was asked and
        /// with what HOME to `seen` beside it.
        fn sessions_agy_script(path: &Path, version: &str) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let seen = path.with_extension("seen");
            std::fs::write(
                path,
                format!(
                    "#!/bin/sh\ncase \"$1\" in\n--version) echo {version} ;;\nusage) {{ echo \"args=$*\"; echo \"home=${{HOME-unset}}\"; echo \"update=${{AGY_CLI_DISABLE_AUTO_UPDATE-unset}}\"; }} > '{seen}'; printf '%s\\n' '{RECORDED}' ;;\nesac\n",
                    seen = seen.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        /// The quota is read with the `agy` the sessions run on, started as
        /// they are, so it reads their profile and sign-in; while they run
        /// on the registry's packaged server, no `agy` is asked.
        #[tokio::test]
        async fn the_quota_is_read_with_the_agy_and_home_the_sessions_run_on() {
            use crate::driver::acp::antigravity::ANTIGRAVITY;
            use crate::driver::acp::registry;
            let folder = scratch("sessions");
            let root = folder.join("root");
            let agy = folder.join("bin").join("agy");
            sessions_agy_script(&agy, "1.5.27");
            registry::agy_for_tests(vec![agy.clone()]);

            // The sessions: `agy acp`, no profile flags, nothing added.
            let launch = registry::launch(&root, ANTIGRAVITY).unwrap();
            assert_eq!(Path::new(&launch.command), agy);
            assert_eq!(launch.args, ["acp"]);
            assert_eq!(launch.env, []);
            assert_eq!(sessions_agy(&launch), Some(agy.as_path()));

            let plan = crate::driver::acp::plan::read(&root, ANTIGRAVITY)
                .await
                .plan
                .expect("a reading");
            assert_eq!(plan.windows.len(), 3);
            let seen = std::fs::read_to_string(agy.with_extension("seen")).unwrap();
            let home = match std::env::var("HOME") {
                Ok(home) => format!("home={home}"),
                Err(_) => "home=unset".to_string(),
            };
            assert_eq!(
                seen.lines().collect::<Vec<_>>(),
                ["args=usage --json", home.as_str(), "update=true"]
            );

            // Too old to run the sessions: they stay on the packaged server
            // (here, with no catalogue, nothing), and no quota is asked for.
            let old = folder.join("old").join("agy");
            sessions_agy_script(&old, "1.5.21");
            registry::agy_for_tests(vec![old.clone()]);
            assert_eq!(
                crate::driver::acp::plan::read(&root, ANTIGRAVITY)
                    .await
                    .plan,
                None
            );
            assert!(!old.with_extension("seen").exists());
            registry::agy_for_tests(Vec::new());
            let _ = std::fs::remove_dir_all(folder);
        }

        /// Only `agy acp` is a launch whose binary reads the quota.
        #[test]
        fn only_an_agy_acp_launch_reads_the_quota() {
            let launch = |command: &str, args: &[&str]| crate::driver::acp::registry::Launch {
                command: command.to_string(),
                args: args.iter().map(|arg| (*arg).to_string()).collect(),
                env: Vec::new(),
            };
            assert!(sessions_agy(&launch("/home/me/.local/bin/agy", &["acp"])).is_some());
            assert!(sessions_agy(&launch("/x/agy_acp_server.par", &[])).is_none());
            assert!(sessions_agy(&launch("/x/agy", &["--print"])).is_none());
            assert!(sessions_agy(&launch("/x/muse", &["acp"])).is_none());
        }

        #[tokio::test]
        async fn signed_out_older_failing_or_garbled_agy_is_no_reading() {
            let folder = scratch("refused");
            let cwd = folder.join("cwd");
            for body in [
                // 1.5.22 signed out.
                "echo 'Error: Please sign in to view account usage.' >&2\nexit 1",
                // 1.5.21, as it says it.
                "echo 'Error: unexpected argument \"usage\".' >&2\necho 'Prompts are read only from -p/--print.' >&2\nexit 2",
                // Any other failure, even with an answer on stdout.
                &format!(
                    "printf '%s\\n' '{RECORDED}'\necho 'Error: network unreachable' >&2\nexit 1"
                ),
                // A success that says nothing readable.
                "echo '{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\",\"data\":{}}}'",
                "head -c 300000 /dev/zero | tr '\\0' 'x'",
            ] {
                let agy = fake_agy(&folder, body);
                assert_eq!(read(&agy, &[], &cwd, BOUND, 1).await, None, "{body}");
            }
            assert_eq!(
                read(&folder.join("no-agy-here"), &[], &cwd, BOUND, 1).await,
                None
            );
            let _ = std::fs::remove_dir_all(folder);
        }

        #[tokio::test]
        async fn a_slow_agy_is_killed_when_its_time_is_up_with_what_it_started() {
            let folder = scratch("slow");
            let agy = fake_agy(
                &folder,
                "sleep 30 &\necho $! > \"$(dirname \"$0\")/grandchild\"\nsleep 30",
            );
            let started = std::time::Instant::now();
            assert_eq!(
                read(
                    &agy,
                    &[],
                    &folder.join("cwd"),
                    Duration::from_millis(500),
                    1
                )
                .await,
                None
            );
            assert!(started.elapsed() < Duration::from_secs(10));
            assert!(gone(&folder.join("pid")).await, "the slow agy is killed");
            assert!(
                gone(&folder.join("grandchild")).await,
                "and what it started with it"
            );
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}
