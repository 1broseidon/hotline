//! A Grok Build login's plan, read out of band from the Grok CLI's own ACP
//! server: `grok agent stdio` started for the purpose, greeted with
//! `initialize`, asked xAI's extension method `_x.ai/billing` with no
//! parameters, and ended. The CLI reads its own sign-in, so the desk touches
//! no token on this path; no session is opened, no model is asked, and
//! `authenticate` is never sent, so no sign-in (and no browser) is started.
//!
//! Grok 1.0.97 answers with the credits payload xAI's billing endpoint gives
//! ([`super::grok_billing::reading`]) and the plan's name beside it:
//!
//! ```json
//! {"jsonrpc":"2.0","id":2,"result":{"config":{"creditUsagePercent":3.0,
//!   "currentPeriod":{"type":"USAGE_PERIOD_TYPE_WEEKLY","start":"…","end":"…"},
//!   "prepaidBalance":{"val":0},"isUnifiedBillingUser":true,
//!   "billingPeriodStart":"…","billingPeriodEnd":"…"},
//!  "subscription_tier":"SuperGrok"}}
//! ```
//!
//! An older CLI answers the method with JSON-RPC's -32601. Whatever keeps
//! this read from giving a reading, the desk reads the endpoint itself
//! (see [`super::read`]).

use super::child::Probe;
use super::{grok_billing, plan_name};
use crate::contract::PlanUsage;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// xAI's ACP extension method for the login's billing.
const BILLING: &str = "_x.ai/billing";

/// JSON-RPC's "method not found": a CLI from before the method.
const METHOD_NOT_FOUND: i64 = -32601;

/// Why the CLI gave no reading.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unread {
    /// It could not be started.
    Unstarted,
    /// It does not know the billing method (-32601).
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
    let result = asked.map_err(|_| Unread::TimedOut)??;
    reading(&result, now).ok_or(Unread::Unreadable)
}

/// The handshake, then the billing request: its result.
async fn ask(probe: &mut Probe) -> Result<Value, Unread> {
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
    probe
        .send(&json!({ "jsonrpc": "2.0", "id": 2, "method": BILLING, "params": {} }))
        .await
        .map_err(|_| Unread::Unreadable)?;
    probe
        .answer(|line| answered(line, 2))
        .await
        .ok_or(Unread::Unreadable)?
        .map_err(|code| {
            if code == Some(METHOD_NOT_FOUND) {
                Unread::OlderCli
            } else {
                Unread::Refused
            }
        })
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

    /// A stand-in `grok`: run as `grok agent stdio`, it writes every line it
    /// is sent to `heard` and its process id to `pid`, answers `initialize`,
    /// says something unasked, and answers the billing request with
    /// `billing` (as given), or never when `billing` is empty.
    pub(crate) fn fake_grok(folder: &Path, billing: &str) -> PathBuf {
        let script = folder.join("grok");
        let heard = folder.join("heard");
        let pid = folder.join("pid");
        let answer = if billing.is_empty() {
            "sleep 30".to_string()
        } else {
            format!("printf '%s\\n' '{billing}'")
        };
        let body = format!(
            "#!/bin/sh\n[ \"$1 $2\" = 'agent stdio' ] || exit 2\necho $$ > '{pid}'\nwhile IFS= read -r line; do\n  printf '%s\\n' \"$line\" >> '{heard}'\n  case \"$line\" in\n    *'\"initialize\"'*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{}},\"authMethods\":[]}}}}' '{{\"jsonrpc\":\"2.0\",\"method\":\"_x.ai/mcp/servers_updated\",\"params\":{{}}}}' ;;\n    *'_x.ai/billing'*) {answer} ;;\n  esac\ndone\n",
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
