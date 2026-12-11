//! A Grok Build login's plan, read out of band from the Grok CLI's own ACP
//! server: `grok agent stdio` started for the purpose, greeted with
//! `initialize`, asked xAI's extension method for the login's use with no
//! parameters, and ended. The CLI reads its own sign-in, so the desk touches
//! no token and no sign-in file on this path; no session is opened, no
//! model is asked, and `authenticate` is never sent, so no sign-in (and no
//! browser) is started.
//!
//! Grok 1.x answers `_x.ai/billing` with the credits payload of xAI's billing
//! endpoint ([`super::grok_billing::reading`]) and the plan's name beside it:
//!
//! ```json
//! {"jsonrpc":"2.0","id":2,"result":{"config":{"creditUsagePercent":3.0,
//!   "currentPeriod":{"type":"USAGE_PERIOD_TYPE_WEEKLY","start":"…","end":"…"},
//!   "prepaidBalance":{"val":0},"isUnifiedBillingUser":true,
//!   "billingPeriodStart":"…","billingPeriodEnd":"…"},
//!  "subscription_tier":"SuperGrok"}}
//! ```
//!
//! Grok Build 2.0 (2.0.15) answers `_x.ai/billing` with -32601 and has
//! `_x.ai/account/usage` instead, which signed out answers "Authentication
//! required". Its signed-in answer has not been seen yet: the build names a
//! plan's use as `usedPercent`, `period` (`weekly` or `monthly`) and
//! `resetsAtMs`, so those are what [`usage_reading`] looks for, wherever in
//! the answer they sit; an answer without them (a team's login, an API key,
//! no billing data) is no reading. So the desk asks `_x.ai/billing` first,
//! which every 1.x answers as before, and `_x.ai/account/usage` only when
//! that is unknown.
//!
//! A CLI that knows neither answers -32601 to both. Whatever keeps this read
//! from giving a reading, there is none: the desk reads no sign-in of its
//! own (see docs/security.md, "A harness login's plan, read out of band").

use super::child::Probe;
use super::{MONTH_MINUTES, WEEK_MINUTES, grok_billing, plan_name, status_of};
use crate::contract::{PlanUsage, PlanWindow};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// xAI's ACP extension method for the login's billing, in Grok 1.x.
const BILLING: &str = "_x.ai/billing";

/// xAI's ACP extension method for the login's use, in Grok Build 2.0.
const ACCOUNT_USAGE: &str = "_x.ai/account/usage";

/// JSON-RPC's "method not found": a CLI from before the method.
const METHOD_NOT_FOUND: i64 = -32601;

/// Why the CLI gave no reading.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unread {
    /// It could not be started.
    Unstarted,
    /// It knows neither method (-32601 to both).
    OlderCli,
    /// It answered a request with an error of another kind.
    Refused,
    /// It did not answer in time.
    TimedOut,
    /// It answered with something that is not a billing answer, or stopped.
    Unreadable,
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unstarted => "it could not be started",
            Self::OlderCli => "it is too old to say it",
            Self::Refused => "it answered with an error",
            Self::TimedOut => "it did not answer in time",
            Self::Unreadable => "its answer could not be read",
        })
    }
}

/// Which method answered.
#[derive(Debug, PartialEq, Eq)]
enum Answered {
    Billing,
    AccountUsage,
}

/// The login's plan, read by starting `binary` with `args` (the CLI and its
/// ACP server's arguments, as teammates are started) in `cwd` with `env`.
pub(crate) async fn read(
    binary: &Path,
    args: &[&str],
    env: &[(String, String)],
    cwd: &Path,
    bound: Duration,
    now: i64,
) -> Result<PlanUsage, Unread> {
    let Ok(mut probe) = Probe::spawn(binary, args, env, &[], cwd) else {
        return Err(Unread::Unstarted);
    };
    let asked = tokio::time::timeout(bound, ask(&mut probe)).await;
    probe.end().await;
    let (method, result) = asked.map_err(|_| Unread::TimedOut)??;
    match method {
        Answered::Billing => reading(&result, now),
        Answered::AccountUsage => usage_reading(&result, now),
    }
    .ok_or(Unread::Unreadable)
}

/// The handshake, then `_x.ai/billing`, then, only when the CLI does not
/// know that, `_x.ai/account/usage`: which answered, and its result.
async fn ask(probe: &mut Probe) -> Result<(Answered, Value), Unread> {
    probe
        .send(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false,
                },
            },
        }))
        .await
        .map_err(|_| Unread::Unreadable)?;
    probe
        .answer(|line| answered(line, 1))
        .await
        .ok_or(Unread::Unreadable)?
        .map_err(|_| Unread::Refused)?;
    match request(probe, 2, BILLING).await? {
        Ok(result) => return Ok((Answered::Billing, result)),
        Err(Some(METHOD_NOT_FOUND)) => {}
        Err(_) => return Err(Unread::Refused),
    }
    match request(probe, 3, ACCOUNT_USAGE).await? {
        Ok(result) => Ok((Answered::AccountUsage, result)),
        Err(Some(METHOD_NOT_FOUND)) => Err(Unread::OlderCli),
        Err(_) => Err(Unread::Refused),
    }
}

/// One request with no parameters: its result, or its error's code.
async fn request(
    probe: &mut Probe,
    id: i64,
    method: &str,
) -> Result<Result<Value, Option<i64>>, Unread> {
    probe
        .send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": {} }))
        .await
        .map_err(|_| Unread::Unreadable)?;
    probe
        .answer(|line| answered(line, id))
        .await
        .ok_or(Unread::Unreadable)
}

/// The answer to request `id`, when this line is it: its result, or its
/// error's code. `None` for any other line: a notification, a request of
/// the CLI's own, another answer.
fn answered(line: &Value, id: i64) -> Option<Result<Value, Option<i64>>> {
    if line.get("id")?.as_i64()? != id || line.get("method").is_some() {
        return None;
    }
    Some(match line.get("error") {
        Some(error) => Err(error.get("code").and_then(Value::as_i64)),
        None => Ok(line.get("result").cloned().unwrap_or(Value::Null)),
    })
}

/// The reading `_x.ai/billing` gives: the endpoint's reading of its
/// `config`, and the plan named by `subscription_tier`.
pub(crate) fn reading(result: &Value, at: i64) -> Option<PlanUsage> {
    let mut plan = grok_billing::reading(result, at)?;
    plan.plan = result
        .get("subscription_tier")
        .and_then(Value::as_str)
        .and_then(plan_name);
    Some(plan)
}

/// The reading `_x.ai/account/usage` gives: the first object in the answer
/// with a `usedPercent`, its `period` and its `resetsAtMs`. An answer with
/// no `usedPercent` anywhere is no reading.
pub(crate) fn usage_reading(result: &Value, at: i64) -> Option<PlanUsage> {
    let usage = used(result, 0)?;
    let used = usage
        .get("usedPercent")
        .and_then(Value::as_f64)
        .filter(|used| used.is_finite())?
        .clamp(0.0, 100.0);
    let (kind, minutes) = match usage.get("period").and_then(Value::as_str) {
        Some("weekly") => ("seven_day", Some(WEEK_MINUTES)),
        Some("monthly") => ("monthly", Some(MONTH_MINUTES)),
        _ => ("period", None),
    };
    Some(PlanUsage {
        windows: vec![PlanWindow {
            kind: kind.to_string(),
            used_percent: Some(used),
            resets_at: usage.get("resetsAtMs").and_then(Value::as_i64),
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

/// The first object, depth first and at most four deep, with a number
/// `usedPercent`.
fn used(value: &Value, depth: usize) -> Option<&Value> {
    let object = value.as_object()?;
    if object.get("usedPercent").is_some_and(Value::is_number) {
        return Some(value);
    }
    if depth >= 4 {
        return None;
    }
    object.values().find_map(|inner| used(inner, depth + 1))
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use crate::contract::{PlanStatus, PlanWindow};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "hotline-grok-cli-{name}-{}-{}",
            std::process::id(),
            chrono::Local::now()
                .timestamp_nanos_opt()
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// The billing answer as Grok 1.0.97 gives it, with invented figures.
    pub(crate) const BILLING_ANSWER: &str = r#"{"jsonrpc":"2.0","id":2,"result":{"config":{"creditUsagePercent":12.5,"currentPeriod":{"type":"USAGE_PERIOD_TYPE_WEEKLY","start":"2026-11-27T18:30:44.429840+00:00","end":"2026-12-04T18:30:44.429840+00:00"},"prepaidBalance":{"val":0},"isUnifiedBillingUser":true,"billingPeriodStart":"2026-11-15T00:00:00+00:00","billingPeriodEnd":"2026-12-15T00:00:00+00:00"},"subscription_tier":"SuperGrok"}}"#;

    /// What an older CLI answers a method it does not know with.
    pub(crate) const NOT_FOUND: &str =
        r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"Method not found"}}"#;

    /// What Grok Build 2.0.15 answers `_x.ai/account/usage` with signed out.
    pub(crate) const SIGNED_OUT: &str = r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32000,"message":"Authentication required","data":"noLogin"}}"#;

    /// A signed-in `_x.ai/account/usage` answer in the shape the 2.0.15
    /// build names (not yet seen from a signed-in CLI), with invented figures.
    pub(crate) const USAGE_ANSWER: &str = r#"{"jsonrpc":"2.0","id":3,"result":{"usage":{"type":"planUsage","period":"weekly","usedPercent":31.5,"resetsAtMs":1796409044429,"partialFailure":false},"onDemand":{"type":"noPersonalLimit"}}}"#;

    /// A stand-in `grok`: run as `grok agent stdio`, it writes every line it
    /// is sent to `heard` and its process id to `pid`, answers `initialize`,
    /// says something unasked, and answers the billing request with
    /// `billing` (as given), or never when `billing` is empty. It knows no
    /// `_x.ai/account/usage`, as Grok 1.x.
    pub(crate) fn fake_grok(folder: &Path, billing: &str) -> PathBuf {
        fake_grok_with(
            folder,
            billing,
            r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32601,"message":"Method not found"}}"#,
        )
    }

    /// The same, answering `_x.ai/account/usage` with `usage` too.
    pub(crate) fn fake_grok_with(folder: &Path, billing: &str, usage: &str) -> PathBuf {
        let script = folder.join("grok");
        let heard = folder.join("heard");
        let pid = folder.join("pid");
        let answer = if billing.is_empty() {
            "sleep 30".to_string()
        } else {
            format!("printf '%s\\n' '{billing}'")
        };
        let body = format!(
            "#!/bin/sh\n[ \"$1 $2\" = 'agent stdio' ] || exit 2\necho $$ > '{pid}'\nwhile IFS= read -r line; do\n  printf '%s\\n' \"$line\" >> '{heard}'\n  case \"$line\" in\n    *'\"initialize\"'*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{}},\"authMethods\":[]}}}}' '{{\"jsonrpc\":\"2.0\",\"method\":\"_x.ai/mcp/servers_updated\",\"params\":{{}}}}' ;;\n    *'_x.ai/billing'*) {answer} ;;\n    *'_x.ai/account/usage'*) printf '%s\\n' '{usage}' ;;\n  esac\ndone\n",
            pid = pid.display(),
            heard = heard.display(),
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    fn heard(folder: &Path) -> Vec<Value> {
        std::fs::read_to_string(folder.join("heard"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn gone(folder: &Path) -> bool {
        let pid: i32 = std::fs::read_to_string(folder.join("pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Safety: signal 0 only asks whether the process exists.
        unsafe { libc::kill(pid, 0) != 0 }
    }

    async fn read_fake(folder: &Path, billing: &str, bound: Duration) -> Result<PlanUsage, Unread> {
        let grok = fake_grok(folder, billing);
        read(
            &grok,
            &["agent", "stdio"],
            &[],
            &folder.join("cwd"),
            bound,
            7,
        )
        .await
    }

    #[tokio::test]
    async fn the_cli_is_greeted_then_asked_its_billing_and_nothing_else() {
        let folder = scratch("reading");
        let plan = read_fake(&folder, BILLING_ANSWER, Duration::from_secs(10))
            .await
            .expect("a reading");
        assert_eq!(plan.at, 7);
        assert_eq!(plan.plan.as_deref(), Some("SuperGrok"));
        assert_eq!(
            plan.windows,
            [PlanWindow {
                kind: "seven_day".into(),
                used_percent: Some(12.5),
                resets_at: Some(1_796_409_044_429),
                window_minutes: Some(10_080),
                label: None,
                status: PlanStatus::Allowed,
            }]
        );
        let said = heard(&folder);
        let methods: Vec<&str> = said
            .iter()
            .map(|line| line["method"].as_str().unwrap())
            .collect();
        assert_eq!(methods, ["initialize", "_x.ai/billing"]);
        assert_eq!(said[1]["params"], json!({}));
        assert_eq!(said[0]["params"]["protocolVersion"], 1);
        assert!(gone(&folder), "the CLI exits once its stdin closes");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn an_older_cli_garbage_or_an_error_is_no_reading_and_says_which() {
        let folder = scratch("older");
        assert_eq!(
            read_fake(&folder, NOT_FOUND, Duration::from_secs(10)).await,
            Err(Unread::OlderCli)
        );
        assert!(gone(&folder));
        let folder = scratch("refused");
        assert_eq!(
            read_fake(
                &folder,
                r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"not signed in"}}"#,
                Duration::from_secs(10)
            )
            .await,
            Err(Unread::Refused)
        );
        // Lines that are not JSON are passed over; the CLI ends, unanswered.
        let folder = scratch("garbage");
        let grok = fake_grok(&folder, "");
        std::fs::write(
            &grok,
            "#!/bin/sh\necho $$ > \"$(dirname \"$0\")/pid\"\necho 'Welcome to Grok!'\necho '{not json'\nexit 0\n",
        )
        .unwrap();
        assert_eq!(
            read(
                &grok,
                &["agent", "stdio"],
                &[],
                &folder.join("cwd"),
                Duration::from_secs(10),
                7
            )
            .await,
            Err(Unread::Unreadable)
        );
        // An answer that is not a billing answer.
        let folder = scratch("unreadable");
        assert_eq!(
            read_fake(
                &folder,
                r#"{"jsonrpc":"2.0","id":2,"result":{"subscription_tier":"SuperGrok","config":{"currentPeriod":"soon"}}}"#,
                Duration::from_secs(10)
            )
            .await,
            Err(Unread::Unreadable)
        );
        // A CLI that is not there.
        assert_eq!(
            read(
                &folder.join("no-grok-here"),
                &["agent", "stdio"],
                &[],
                &folder.join("cwd"),
                Duration::from_secs(10),
                7
            )
            .await,
            Err(Unread::Unstarted)
        );
    }

    #[tokio::test]
    async fn grok_build_2_is_asked_its_account_usage_once_billing_is_unknown() {
        let folder = scratch("unified");
        let grok = fake_grok_with(&folder, NOT_FOUND, USAGE_ANSWER);
        let plan = read(
            &grok,
            &["agent", "stdio"],
            &[],
            &folder.join("cwd"),
            Duration::from_secs(10),
            7,
        )
        .await
        .expect("a reading");
        assert_eq!(
            plan.windows,
            [PlanWindow {
                kind: "seven_day".into(),
                used_percent: Some(31.5),
                resets_at: Some(1_796_409_044_429),
                window_minutes: Some(10_080),
                label: None,
                status: PlanStatus::Allowed,
            }]
        );
        assert_eq!(plan.plan, None);
        let said = heard(&folder);
        let methods: Vec<&str> = said
            .iter()
            .map(|line| line["method"].as_str().unwrap())
            .collect();
        assert_eq!(
            methods,
            ["initialize", "_x.ai/billing", "_x.ai/account/usage"]
        );
        assert_eq!(said[2]["params"], json!({}));
        assert!(gone(&folder));
        // Signed out, as 2.0.15 is until its owner signs in: no reading,
        // and no sign-in is started.
        let folder = scratch("signed-out");
        let grok = fake_grok_with(&folder, NOT_FOUND, SIGNED_OUT);
        assert_eq!(
            read(
                &grok,
                &["agent", "stdio"],
                &[],
                &folder.join("cwd"),
                Duration::from_secs(10),
                7
            )
            .await,
            Err(Unread::Refused)
        );
        assert!(
            heard(&folder)
                .iter()
                .all(|line| line["method"] != "authenticate")
        );
    }

    #[test]
    fn a_use_without_a_percentage_is_no_reading() {
        for answer in [
            json!({ "type": "managedByTeam" }),
            json!({ "type": "apiKey" }),
            json!({ "usage": { "type": "noBillingData" } }),
            json!({ "usage": { "usedPercent": "lots" } }),
            json!(null),
        ] {
            assert_eq!(usage_reading(&answer, 1), None, "{answer}");
        }
        let monthly = usage_reading(
            &json!({ "type": "planUsage", "period": "monthly", "usedPercent": 140.0 }),
            1,
        )
        .unwrap();
        assert_eq!(monthly.windows[0].kind, "monthly");
        assert_eq!(monthly.windows[0].used_percent, Some(100.0));
        assert_eq!(monthly.windows[0].resets_at, None);
        let unnamed = usage_reading(&json!({ "a": { "usedPercent": 2 } }), 1).unwrap();
        assert_eq!(unnamed.windows[0].kind, "period");
        assert_eq!(unnamed.windows[0].window_minutes, None);
    }

    #[tokio::test]
    async fn a_cli_that_never_answers_is_killed_when_its_time_is_up() {
        let folder = scratch("hung");
        let started = std::time::Instant::now();
        assert_eq!(
            read_fake(&folder, "", Duration::from_millis(500)).await,
            Err(Unread::TimedOut)
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(gone(&folder), "the hung CLI is killed, not left running");
    }

    #[test]
    fn a_tier_names_the_plan_and_no_tier_names_none() {
        let result: Value =
            serde_json::from_str::<Value>(BILLING_ANSWER).unwrap()["result"].clone();
        let mut untiered = result.clone();
        untiered
            .as_object_mut()
            .unwrap()
            .remove("subscription_tier");
        assert_eq!(reading(&untiered, 1).unwrap().plan, None);
        assert_eq!(
            reading(&result, 1).unwrap().plan.as_deref(),
            Some("SuperGrok")
        );
        assert_eq!(
            reading(&json!({ "subscription_tier": "SuperGrok" }), 1),
            None
        );
    }
}
