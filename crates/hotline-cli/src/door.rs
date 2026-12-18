//! `door.json`, and the commands that knock on the running desk's Door.
//!
//! `serve` writes `door.json` beside `desk.lock` once its Door is up: the
//! loopback port, a token made for this process alone, and a little about the
//! process, written 0600 and renamed into place so a reader never sees half
//! of it. It is removed when the desk stops cleanly. One left behind by a
//! desk that crashed names a process that is gone, and is read as "not
//! running". The token is the desk seat's, so the file is exactly as secret
//! as the account that owns the data directory; it never leaves loopback.

use crate::room::Room;
use futures_util::{SinkExt, StreamExt};
use hotline_core::remote::letsencrypt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

pub const DOOR_FILE: &str = "door.json";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoorFile {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub version: String,
    pub started_at: String,
    pub data_dir: String,
    pub store: String,
    /// What the server runs (ADR 0006). Absent from a door written before
    /// there was a choice, which ran both.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// The PEM certificate `serve` was given with --tls-cert, or the one it
    /// gets itself with --tls letsencrypt, so `status` can say when it runs
    /// out. Absent for the server's own certificate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_cert: Option<String>,
    /// Whether the server gets and renews its certificate itself
    /// (--tls letsencrypt), so `status` reads how renewing goes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub letsencrypt: bool,
}

pub fn path(root: &Path) -> PathBuf {
    root.join(DOOR_FILE)
}

pub fn write(root: &Path, door: &DoorFile) -> io::Result<()> {
    let staged = root.join(format!("{DOOR_FILE}.{}", std::process::id()));
    let _ = fs::remove_file(&staged);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?;
    file.write_all(&serde_json::to_vec_pretty(door)?)?;
    file.sync_all()?;
    fs::rename(&staged, path(root))
}

/// Removes `door.json` if it is still this process's.
pub fn remove(root: &Path) {
    if read(root).is_ok_and(|door| door.pid == std::process::id()) {
        let _ = fs::remove_file(path(root));
    }
}

fn read(root: &Path) -> io::Result<DoorFile> {
    let bytes = fs::read(path(root))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 checks for the process without sending anything.
    let answer = unsafe { libc::kill(pid as libc::pid_t, 0) };
    answer == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// What a data folder holds for a client that wants to knock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Presence {
    /// A `door.json` naming a process that is running.
    Live,
    /// A `door.json` with no desk behind it, or one that cannot be understood.
    Stale,
    /// A folder or file this account may not enter.
    Unreadable,
    /// No `door.json`.
    Missing,
}

pub(crate) fn presence(root: &Path) -> Presence {
    match read(root) {
        Ok(door) if alive(door.pid) => Presence::Live,
        Ok(_) => Presence::Stale,
        Err(error) => match error.kind() {
            io::ErrorKind::PermissionDenied => Presence::Unreadable,
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Presence::Missing,
            _ => Presence::Stale,
        },
    }
}

/// The running desk's Door, or why there is none.
pub(crate) fn running(room: &Room) -> Result<DoorFile, String> {
    let root = &room.root;
    match read(root) {
        Ok(door) if alive(door.pid) => Ok(door),
        Ok(door) => Err(format!(
            "Hotline is not running on {} (door.json names process {}, which is gone).",
            root.display(),
            door.pid
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(format!(
            "Hotline is not running on {} (no door.json). Is the service started? Try `systemctl status hotline`.{}",
            root.display(),
            room.served_hint()
        )),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Err(room.refused(&error)),
        Err(error) => Err(format!(
            "{} could not be read: {error}",
            path(root).display()
        )),
    }
}

/// Sends one command on the desk seat and returns its result.
pub async fn ask(door: &DoorFile, cmd: &str, params: Value) -> Result<Value, String> {
    ask_within(door, cmd, params, Duration::from_secs(30)).await
}

/// [`ask`], waiting up to `wait` for the answer.
pub async fn ask_within(
    door: &DoorFile,
    cmd: &str,
    params: Value,
    wait: Duration,
) -> Result<Value, String> {
    let url = format!("ws://127.0.0.1:{}/ws?token={}", door.port, door.token);
    let (mut socket, _) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async(url),
    )
    .await
    .map_err(|_| "The desk did not answer its door within 5 seconds.".to_string())?
    .map_err(|error| format!("The desk's door refused the connection: {error}"))?;
    let frame = json!({ "id": 1, "cmd": cmd, "params": params });
    socket
        .send(Message::Text(frame.to_string().into()))
        .await
        .map_err(|error| error.to_string())?;
    let answer = tokio::time::timeout(wait, async {
        while let Some(message) = socket.next().await {
            let Ok(Message::Text(text)) = message else {
                continue;
            };
            let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if frame.get("id").and_then(Value::as_i64) == Some(1) {
                return Some(frame);
            }
        }
        None
    })
    .await
    .map_err(|_| {
        format!(
            "The desk did not answer {cmd} within {} seconds.",
            wait.as_secs()
        )
    })?
    .ok_or_else(|| "The desk closed the door before answering.".to_string())?;
    let _ = socket.close(None).await;
    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(answer.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(answer
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("The desk refused that command.")
            .to_string())
    }
}

/// A runtime for one client command. The OS can refuse one (no threads or
/// descriptors left), and that is the command's failure, said in a sentence.
pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("the async runtime did not start: {error}"))
}

pub fn status(room: &Room) -> ExitCode {
    let door = match running(room) {
        Ok(door) => door,
        Err(problem) => {
            println!("{problem}");
            return ExitCode::from(3);
        }
    };
    let since = chrono::DateTime::parse_from_rfc3339(&door.started_at).map_or_else(
        |_| "unknown".into(),
        |at| describe(chrono::Utc::now().signed_duration_since(at)),
    );
    println!(
        "Hotline {} · running · pid {} · up {since}",
        door.version, door.pid
    );
    println!("  data    {}", door.data_dir);
    println!("  store   {}", door.store);
    if !door.capabilities.is_empty() {
        println!("  runs    {}", door.capabilities.join(", "));
    }
    if let Some(path) = &door.tls_cert {
        let renewing = door
            .letsencrypt
            .then(|| (Path::new(&door.data_dir), door.pid));
        for line in certificate_lines(Path::new(path), renewing, std::time::SystemTime::now()) {
            println!("{line}");
        }
    }
    if !door.capabilities.is_empty() && !door.capabilities.iter().any(|name| name == "agents") {
        return relay_status(&door);
    }
    // A server is ready only once it says it holds its listener. One that
    // cannot have its port yet (another program holds it), or that does not
    // say, is up but not known to be reachable: said, and exit 4, so the
    // installer waits for it and never calls it done on welcome alone.
    if let Some(waiting) = not_listening_after(
        runtime().and_then(|runtime| runtime.block_on(ask(&door, "remote.status", json!({})))),
    ) {
        println!("{waiting}");
        return ExitCode::from(NOT_LISTENING);
    }
    match runtime().and_then(|runtime| runtime.block_on(ask(&door, "welcome", json!({})))) {
        Ok(welcome) => {
            let providers = welcome["providers"]
                .as_array()
                .map(|all| {
                    all.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            println!(
                "  teammates  {}",
                welcome["teammates"].as_u64().unwrap_or(0)
            );
            println!(
                "  models     {}",
                if providers.is_empty() {
                    "none connected".to_string()
                } else {
                    providers
                }
            );
            if welcome["canRun"].as_bool() == Some(false) {
                println!("  ! No teammate can run yet: connect a model provider.");
            }
            ExitCode::SUCCESS
        }
        Err(problem) => {
            println!("  ! The desk did not answer: {problem}");
            ExitCode::from(1)
        }
    }
}

/// A relay-only server has no teammates or models to report: where it is
/// reached, and how many desktops may stand in on it.
fn relay_status(door: &DoorFile) -> ExitCode {
    match runtime().and_then(|runtime| runtime.block_on(ask(door, "remote.status", json!({})))) {
        Ok(status) => {
            println!(
                "  address {}",
                status["endpoint"].as_str().unwrap_or("not listening yet")
            );
            println!(
                "  devices {}",
                status["devices"].as_array().map_or(0, Vec::len)
            );
            if let Some(waiting) = not_listening(&status) {
                println!("{waiting}");
                return ExitCode::from(NOT_LISTENING);
            }
            if let Some(error) = status["error"].as_str() {
                println!("  ! {error}");
            }
            ExitCode::SUCCESS
        }
        Err(problem) => {
            println!("  ! The server did not answer: {problem}");
            ExitCode::from(1)
        }
    }
}

/// `hotline status`'s exit while the server runs but does not hold its
/// listener yet.
const NOT_LISTENING: u8 = 4;

/// The line for a served desk not known to hold its listener, from the
/// answer to `remote.status`: none only when it names an endpoint.
fn not_listening_after(answer: Result<Value, String>) -> Option<String> {
    match answer {
        Ok(status) => not_listening(&status),
        Err(problem) => Some(format!(
            "  ! The server did not say whether it listens: {problem}"
        )),
    }
}

/// The line for a served desk that does not hold its listener yet, from
/// `remote.status`: none once it has an endpoint.
fn not_listening(status: &Value) -> Option<String> {
    if status["endpoint"].is_string() {
        return None;
    }
    Some(format!(
        "  ! Not listening yet: {}",
        status["error"]
            .as_str()
            .unwrap_or("the server has not started its listener")
    ))
}

/// Within this much of its end a certificate is a warning: Let's Encrypt's
/// six-day certificates are renewed with about three days left, so a
/// certificate this close has missed at least one renewal.
const CERTIFICATE_WARNING: Duration = Duration::from_hours(48);

/// The certificate's lines in `hotline status`. `renewing` is the data
/// directory and process of a server that gets its own certificate from
/// Let's Encrypt: what that process says it serves (its own one included)
/// is reported, not only what is on disk, and its renewer says there when a
/// try failed and what to check.
fn certificate_lines(
    path: &Path,
    renewing: Option<(&Path, u32)>,
    now: std::time::SystemTime,
) -> Vec<String> {
    let served = renewing
        .and_then(|(root, _)| letsencrypt::served(root))
        .filter(|served| renewing.is_some_and(|(_, pid)| served.pid == pid));
    let mut lines = match &served {
        Some(served) => {
            let mut lines = if served.own {
                vec![OWN.to_string()]
            } else {
                let expires = chrono::DateTime::parse_from_rfc3339(&served.expires)
                    .map_or(std::time::UNIX_EPOCH, std::time::SystemTime::from);
                certificate_dates(
                    path,
                    hotline_core::remote::certificate::CertificateSummary {
                        issuer: served.issuer.clone(),
                        expires,
                    },
                    true,
                    now,
                )
            };
            if let Some(why) = &served.refused {
                lines.push(format!(
                    "  ! The certificate in {} is not the one served, because it {why}.",
                    path.display()
                ));
            }
            lines
        }
        None => match hotline_core::remote::certificate::describe(path) {
            Ok(summary) => certificate_dates(path, summary, renewing.is_some(), now),
            Err(_) if renewing.is_some() && !path.exists() => vec![OWN.into()],
            Err(why) => vec![format!(
                "  ! The certificate in {} could not be read: {why}",
                path.display()
            )],
        },
    };
    if let Some(renewal) = renewing.and_then(|(root, _)| letsencrypt::renewal(root)) {
        let retry =
            chrono::DateTime::parse_from_rfc3339(&renewal.retry).map_or(renewal.retry, |at| {
                at.with_timezone(&chrono::Utc)
                    .format("%Y-%m-%d %H:%M UTC")
                    .to_string()
            });
        lines.push(format!(
            "  ! {}. {} Next try: {retry}.",
            renewal.problem, renewal.check
        ));
    }
    lines
}

const OWN: &str = "  tls     the server's own, until Let's Encrypt's arrives";

fn certificate_dates(
    path: &Path,
    summary: hotline_core::remote::certificate::CertificateSummary,
    renews_itself: bool,
    now: std::time::SystemTime,
) -> Vec<String> {
    let check = if renews_itself {
        "The server renews it itself; the line below or its log (journalctl -u hotline) says why it has not"
    } else {
        "Check its renewal: sudo certbot renew --dry-run"
    };
    let Ok(left) = summary.expires.duration_since(now) else {
        return vec![
            format!("  tls     {} · expired", summary.issuer),
            format!(
                "  ! The certificate in {} has expired, so phones refuse this server. {check}.",
                path.display()
            ),
        ];
    };
    let hours = left.as_secs() / 3600;
    let within = if hours < 48 {
        format!("{hours} hours")
    } else {
        format!("{} days", hours / 24)
    };
    let mut lines = vec![format!(
        "  tls     {} · expires in {within}",
        summary.issuer
    )];
    if left < CERTIFICATE_WARNING {
        lines.push(format!(
            "  ! The certificate in {} expires in {within}. {check}.",
            path.display()
        ));
    }
    lines
}

fn describe(elapsed: chrono::TimeDelta) -> String {
    let minutes = elapsed.num_minutes().max(0);
    match minutes {
        0 => format!("{}s", elapsed.num_seconds().max(0)),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d {}h", minutes / 1440, (minutes % 1440) / 60),
    }
}

pub fn wire(room: &Room, cmd: &str) -> ExitCode {
    let door = match running(room) {
        Ok(door) => door,
        Err(problem) => {
            eprintln!("{problem}");
            return ExitCode::from(3);
        }
    };
    let mut input = String::new();
    if !io::stdin().is_terminal() && io::stdin().read_to_string(&mut input).is_err() {
        eprintln!("stdin could not be read");
        return ExitCode::from(2);
    }
    let params = if input.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str::<Value>(&input) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("stdin is not JSON: {error}");
                return ExitCode::from(2);
            }
        }
    };
    match runtime().and_then(|runtime| runtime.block_on(ask(&door, cmd, params))) {
        Ok(result) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&result).unwrap_or_default()
            );
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn status_says_when_a_file_certificate_runs_out_and_warns_two_days_before() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fullchain.pem");
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec!["127.0.0.1".into()]).unwrap();
        let expires = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        params.not_after = expires.into();
        fs::write(&path, params.self_signed(&key).unwrap().pem()).unwrap();
        let before = |hours: u64| expires - Duration::from_hours(hours);
        let lines = certificate_lines(&path, None, before(5 * 24 + 3));
        assert_eq!(lines, ["  tls     self-signed · expires in 5 days"]);
        let lines = certificate_lines(&path, None, before(47));
        assert_eq!(lines[0], "  tls     self-signed · expires in 47 hours");
        assert!(lines[1].starts_with("  ! The certificate in "), "{lines:?}");
        assert!(lines[1].contains("expires in 47 hours"), "{lines:?}");
        let lines = certificate_lines(&path, None, expires + Duration::from_secs(1));
        assert_eq!(lines[0], "  tls     self-signed · expired");
        assert!(lines[1].contains("has expired"), "{lines:?}");
        let lines = certificate_lines(&dir.path().join("missing.pem"), None, SystemTime::now());
        assert!(lines[0].contains("could not be read"), "{lines:?}");
        assert!(
            certificate_lines(&path, None, before(47))[1].contains("sudo certbot renew --dry-run")
        );
    }

    #[test]
    fn status_says_how_a_server_that_renews_its_own_certificate_is_doing() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(letsencrypt::DIRECTORY);
        fs::create_dir(&dir).unwrap();
        let path = dir.join(letsencrypt::CERTIFICATE);
        // Before the first certificate arrives the server serves its own.
        let lines = certificate_lines(&path, Some((root.path(), 1)), SystemTime::now());
        assert_eq!(
            lines,
            ["  tls     the server's own, until Let's Encrypt's arrives"]
        );
        // A try that failed is said with what to check, until one succeeds.
        let failing = letsencrypt::Renewal {
            problem: "Let's Encrypt could not check this server on port 443".into(),
            check: "Check that TCP port 443 is open to the internet.".into(),
            retry: "2026-12-17T15:04:05+00:00".into(),
            failures: 2,
            setup: false,
            order_retry: None,
            setup_retry: None,
        };
        fs::write(
            dir.join("renewal.json"),
            serde_json::to_vec(&failing).unwrap(),
        )
        .unwrap();
        let lines = certificate_lines(&path, Some((root.path(), 1)), SystemTime::now());
        assert_eq!(
            lines[1],
            "  ! Let's Encrypt could not check this server on port 443. Check that TCP port 443 is open to the internet. Next try: 2026-12-17 15:04 UTC."
        );
        // Two days from its end, it points at the server and its log, not certbot.
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec!["203.0.113.5".into()]).unwrap();
        let expires = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
        params.not_after = expires.into();
        fs::write(&path, params.self_signed(&key).unwrap().pem()).unwrap();
        let lines = certificate_lines(
            &path,
            Some((root.path(), 1)),
            expires - Duration::from_hours(30),
        );
        assert_eq!(lines[0], "  tls     self-signed · expires in 30 hours");
        assert!(lines[1].contains("renews it itself"), "{lines:?}");
        assert!(!lines[1].contains("certbot"), "{lines:?}");
        assert!(lines[2].contains("Next try"), "{lines:?}");
        fs::remove_file(dir.join("renewal.json")).unwrap();
        assert_eq!(
            certificate_lines(
                &path,
                Some((root.path(), 1)),
                expires - Duration::from_hours(30)
            )
            .len(),
            2
        );

        // What the running server says it serves wins over the file: its own
        // certificate, because the one on disk was refused, is said as such.
        let served = |pid: u32, own: bool, refused: Option<&str>| {
            let served = letsencrypt::Served {
                pid,
                own,
                issuer: "Let's Encrypt".into(),
                expires: "2033-05-18T03:33:20+00:00".into(),
                refused: refused.map(str::to_owned),
            };
            fs::write(
                dir.join("served.json"),
                serde_json::to_vec(&served).unwrap(),
            )
            .unwrap();
        };
        let at = expires - Duration::from_hours(30);
        served(1, true, Some("is for 198.51.100.7, not 203.0.113.5 alone"));
        let lines = certificate_lines(&path, Some((root.path(), 1)), at);
        assert_eq!(lines[0], OWN);
        assert!(
            lines[1].contains("is not the one served, because it is for 198.51.100.7"),
            "{lines:?}"
        );
        // Let's Encrypt's, as served, with its own dates.
        served(1, false, None);
        let lines = certificate_lines(&path, Some((root.path(), 1)), at);
        assert!(
            lines[0].starts_with("  tls     Let's Encrypt · expires in"),
            "{lines:?}"
        );
        // Another process's word is stale: the file on disk is read instead.
        served(7, true, None);
        let lines = certificate_lines(&path, Some((root.path(), 1)), at);
        assert_eq!(lines[0], "  tls     self-signed · expires in 30 hours");
    }

    #[test]
    fn a_server_without_its_listener_yet_is_said_to_be_not_listening() {
        let waiting = json!({"endpoint": null, "error": "Waiting for 10.0.0.5:443: Address already in use (os error 98)"});
        assert_eq!(
            not_listening(&waiting).unwrap(),
            "  ! Not listening yet: Waiting for 10.0.0.5:443: Address already in use (os error 98)"
        );
        assert!(not_listening(&json!({"endpoint": null})).is_some());
        assert_eq!(
            not_listening(&json!({"endpoint": "https://203.0.113.5", "error": null})),
            None
        );
        // No answer is no evidence: a desk whose welcome works but whose
        // remote.status fails is not called ready.
        let unsaid = not_listening_after(Err("The desk refused that command.".into())).unwrap();
        assert!(
            unsaid.contains("did not say whether it listens"),
            "{unsaid}"
        );
        assert!(not_listening_after(Ok(json!({"devices": []}))).is_some());
        assert!(not_listening_after(Ok(json!({"endpoint": 443}))).is_some());
        assert_eq!(
            not_listening_after(Ok(json!({"endpoint": "https://203.0.113.5"}))),
            None
        );
    }
}
