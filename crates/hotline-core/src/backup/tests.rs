use super::archive::{self, Header, Source};
use super::*;
use crate::log::{Log, StreamId};
use crate::room_lock::RoomLock;
use flate2::read::GzDecoder;
use serde_json::{Value, json};
use sha2::Digest;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// A value no backup may ever hold, planted wherever this desk keeps one.
const PLANTED: &str = "PLANTED-SECRET-7f3a91";

fn scratch() -> (TempDir, Log) {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::open(dir.path());
    (dir, log)
}

fn write(root: &Path, path: &str, bytes: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn persona(root: &Path, id: &str, name: &str) -> Value {
    json!({
        "kind": "persona", "id": id, "name": name, "goal": "help", "backendId": "hotline",
        "cwd": root.join("workspaces").join(id).display().to_string(),
        "mcpPolicy": {"mode": "none", "serverIds": []}, "sessionCheckpoints": [],
        "createdAt": 1, "updatedAt": 1,
    })
}

/// A room with two teammates and everything a desk keeps beside them: what
/// a backup carries, and the secrets, keys and caches it must not.
fn populated(log: &Log) {
    let root = log.root();
    let room = StreamId::Room;
    for (id, name) in [("ada", "Ada"), ("bob", "Bob")] {
        log.append(&room, &persona(root, id, name)).unwrap();
        for n in 0..3 {
            log.append(
                &StreamId::Tape(id.into()),
                &json!({"kind": "user", "id": format!("{id}-u{n}"), "ts": n, "text": format!("hello {name} {n}")}),
            )
            .unwrap();
        }
    }
    log.append(
        &room,
        &json!({"kind": "persona", "id": "gone", "deleted": true}),
    )
    .unwrap();
    log.append(
        &room,
        &json!({"kind": "setting", "id": "personName", "value": "George"}),
    )
    .unwrap();
    // A tool source whose launch values never reached the vault, the one
    // place a room stream can still hold a secret.
    log.append(
        &room,
        &json!({"kind": "setting", "id": "mcpServers", "value": [
            {"id": "gh", "type": "stdio", "name": "GitHub", "command": "github-mcp",
             "args": ["--token", PLANTED], "env": {"GITHUB_TOKEN": PLANTED}},
            {"id": "web", "type": "http", "name": "Web", "url": "https://mcp.example",
             "headers": {"Authorization": format!("Bearer {PLANTED}")}},
        ]}),
    )
    .unwrap();
    log.append(
        &room,
        &json!({"kind": "schedule", "id": "job1", "personaId": "ada", "when": 9, "prompt": "Check", "nextAt": 9, "createdAt": 1}),
    )
    .unwrap();
    log.append(
        &room,
        &json!({"kind": "inbound", "id": "in1", "type": "github", "name": "repo", "teammates": ["ada"], "maxLevel": "note", "rate": 10, "secret": "GH_HOOK", "createdAt": 1}),
    )
    .unwrap();
    log.append(
        &room,
        &json!({"kind": "credential", "id": "cred-a", "providerId": "openai", "credentialKind": "api_key", "label": "a", "revoked": false, "createdAt": 1, "updatedAt": 1}),
    )
    .unwrap();
    log.append(
        &room,
        &json!({"kind": "desk_link", "id": "link-a", "deskId": "desk-a", "name": "far", "dials": true}),
    )
    .unwrap();
    log.append(
        &room,
        &json!({"kind": "cookie_lend", "id": "lend-a", "personaId": "ada", "site": "example.com"}),
    )
    .unwrap();
    log.append(
        &StreamId::Pair("ada~bob".into()),
        &json!({"kind": "dm", "id": "p1", "text": "hi bob"}),
    )
    .unwrap();
    log.append(
        &StreamId::Inbox("bob".into()),
        &json!({"kind": "inbox_item", "id": "i1", "text": "do it"}),
    )
    .unwrap();

    write(root, "files/ada/e1/report.txt", b"the report");
    write(root, "avatars/ada/aa.png", b"png");
    write(root, "skills/writer/SKILL.md", b"# Writer");
    write(root, "workspaces/ada/notes.md", b"notes");
    write(root, "workspaces/ada/run.sh", b"#!/bin/sh\necho hi\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            root.join("workspaces/ada/run.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::os::unix::fs::symlink(root.join("vault"), root.join("workspaces/ada/vault-link"))
            .unwrap();
    }
    write(root, "received/bob/ada/q3.csv", b"a,b");
    write(root, ".migrations", b"backend-id-hotline\n");

    // What stays with the desk.
    write(root, "vault/secrets.json", PLANTED.as_bytes());
    write(root, "vault/shared/TOKEN.json", PLANTED.as_bytes());
    write(root, "secrets/openai", PLANTED.as_bytes());
    write(
        root,
        "remote.json",
        format!("{{\"devices\":[\"{PLANTED}\"]}}").as_bytes(),
    );
    write(root, "remote-identity.json", PLANTED.as_bytes());
    write(root, "remote-noise-identity.json", PLANTED.as_bytes());
    write(root, "store.json", b"{\"backend\":\"file\"}");
    write(root, "desk-browser/ada/Cookies", PLANTED.as_bytes());
    write(root, "spending.json", b"{}");
    write(root, "tool-output/ada/out.txt", PLANTED.as_bytes());
    write(root, "logs/hotline.log", PLANTED.as_bytes());
    write(root, "index.sqlite", b"an index");
    write(root, "pending.json", b"[]");
}

/// Every entry of an archive by name, and all its unpacked bytes.
fn unpacked(path: &Path) -> (Vec<String>, Vec<u8>) {
    let mut bytes = Vec::new();
    GzDecoder::new(fs::File::open(path).unwrap())
        .read_to_end(&mut bytes)
        .unwrap();
    let mut names = Vec::new();
    let mut archive = tar::Archive::new(&bytes[..]);
    for entry in archive.entries().unwrap() {
        names.push(entry.unwrap().path().unwrap().display().to_string());
    }
    (names, bytes)
}

/// Every file under `root` but the ones a desk keeps for itself, by path,
/// with its bytes.
fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                walk(&path, root, out);
            } else if kind.is_file() {
                let name = path.strip_prefix(root).unwrap().display().to_string();
                out.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn backup_of(log: &Log, dir: &Path) -> PathBuf {
    let path = dir.join("desk.hotlinebackup");
    create(log, &path).unwrap();
    path
}

fn restore_into(log: &Log, archive: &Path) -> Result<Staged, String> {
    let staged = stage(log, archive, None)?;
    let held = RoomLock::take(log.root()).unwrap();
    apply(log.root(), &held)?;
    Ok(staged)
}

/// The roster as a desk opening the room reads it: a fresh log, as the
/// restart after a restore has, never this process's cached fold.
fn roster_ids(log: &Log) -> Vec<String> {
    crate::room::roster(&Log::open(log.root()))
        .into_iter()
        .map(|persona| persona.id)
        .collect()
}

fn kinds(log: &Log, kind: &str) -> Vec<String> {
    Log::open(log.root())
        .load(&StreamId::Room)
        .into_iter()
        .filter(|event| event["kind"] == kind && event["deleted"] != true)
        .map(|event| event["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_backup_restores_into_a_fresh_room_as_it_was() {
    let (from_dir, from) = scratch();
    populated(&from);
    let out = tempfile::tempdir().unwrap();
    let archive = backup_of(&from, out.path());
    let summary = inspect(&archive).unwrap();
    assert_eq!(
        (
            summary.teammates,
            summary.conversations,
            summary.threads,
            summary.schedules
        ),
        (2, 2, 1, 1)
    );
    assert_eq!(
        (
            summary.skills,
            summary.tool_sources,
            summary.inbound_sources
        ),
        (1, 2, 1)
    );
    assert_eq!(summary.files, 4, "sent, received and workspace files");
    assert_eq!(summary.programs, ["github-mcp"]);

    let (to_dir, to) = scratch();
    restore_into(&to, &archive).unwrap();

    assert_eq!(roster_ids(&to), ["ada", "bob"]);
    for persona in crate::room::roster(&Log::open(to_dir.path())) {
        assert_eq!(
            Path::new(&persona.cwd),
            to_dir.path().join("workspaces").join(&persona.id),
            "a teammate's folder in the data directory moves with it"
        );
    }
    let settings = crate::room::settings(&Log::open(to_dir.path()));
    assert_eq!(settings["personName"], "George");
    let servers = &settings["mcpServers"];
    assert_eq!(servers[0]["command"], "github-mcp");
    assert_eq!(servers[0]["args"], json!([]));
    assert!(servers[0].get("env").is_none());
    assert_eq!(servers[1]["auth"], json!({"mode": "bearer"}));
    assert_eq!(kinds(&to, "schedule"), ["job1"]);
    assert_eq!(kinds(&to, "inbound"), ["in1"]);
    // A fresh desk had none of its own, and takes none from the archive.
    assert_eq!(kinds(&to, "credential"), Vec::<String>::new());
    assert_eq!(kinds(&to, "desk_link"), Vec::<String>::new());
    assert_eq!(kinds(&to, "cookie_lend"), Vec::<String>::new());

    let reopened = Log::open(to_dir.path());
    for stream in [
        StreamId::Tape("ada".into()),
        StreamId::Tape("bob".into()),
        StreamId::Pair("ada~bob".into()),
        StreamId::Inbox("bob".into()),
    ] {
        assert_eq!(reopened.load(&stream), from.load(&stream), "{stream:?}");
    }
    let before = files(from_dir.path());
    let after = files(to_dir.path());
    for carried in [
        "files/ada/e1/report.txt",
        "avatars/ada/aa.png",
        "skills/writer/SKILL.md",
        "workspaces/ada/notes.md",
        "workspaces/ada/run.sh",
        "received/bob/ada/q3.csv",
        ".migrations",
    ] {
        assert_eq!(after.get(carried), before.get(carried), "{carried}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(to_dir.path().join("workspaces/ada/run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert!(mode & 0o100 != 0, "a script stays runnable");
        assert!(!to_dir.path().join("workspaces/ada/vault-link").exists());
    }
    for kept in [
        "vault",
        "secrets",
        "remote.json",
        "desk-browser",
        "tool-output",
        "logs",
        "spending.json",
    ] {
        assert!(
            !to_dir.path().join(kept).exists(),
            "{kept} is the desk's own"
        );
    }
    assert!(!to_dir.path().join(restore::WORK).exists());
}

#[test]
fn a_backup_carries_no_secret_pairing_or_identity() {
    let (_dir, log) = scratch();
    populated(&log);
    let out = tempfile::tempdir().unwrap();
    let archive = backup_of(&log, out.path());
    let (names, bytes) = unpacked(&archive);
    assert_eq!(
        names.first().map(String::as_str),
        Some("hotline-backup.json")
    );
    assert_eq!(names.last().map(String::as_str), Some("manifest.json"));
    for name in &names[1..names.len() - 1] {
        let path = name
            .strip_prefix("data/")
            .expect("every file is under data/");
        archive::check_path(path).unwrap_or_else(|why| panic!("{name}: {why}"));
        for never in [
            "vault",
            "secrets",
            "remote",
            "store.json",
            "desk-browser",
            "tool-output",
            "logs",
            "spending.json",
            "index.sqlite",
            "pending.json",
            "desk.lock",
            "backups",
        ] {
            assert!(!path.starts_with(never), "{name} is never carried");
        }
    }
    assert!(names.contains(&"data/workspaces/ada/notes.md".to_string()));
    assert!(!names.iter().any(|name| name.contains("vault-link")));
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        !text.contains(PLANTED),
        "a planted secret reached the archive"
    );
    for kind in ["\"credential\"", "\"desk_link\"", "\"cookie_lend\""] {
        assert!(!text.contains(kind), "{kind} is this desk's own");
    }
    assert!(
        !fs::read(&archive)
            .unwrap()
            .windows(PLANTED.len())
            .any(|window| window == PLANTED.as_bytes())
    );
    let made = status(log.root()).last_backup.unwrap();
    assert_eq!(Path::new(&made.path), archive);
    assert!(made.left_out.iter().any(|one| one.contains("vault-link")));
}

/// A room unlike the backup's: its own teammate, credentials, link, keys and
/// identity.
fn other_room() -> (TempDir, Log) {
    let (dir, log) = scratch();
    let root = log.root();
    log.append(&StreamId::Room, &persona(root, "zed", "Zed"))
        .unwrap();
    log.append(
        &StreamId::Room,
        &json!({"kind": "credential", "id": "cred-c", "providerId": "anthropic", "credentialKind": "api_key", "label": "c", "revoked": false, "createdAt": 1, "updatedAt": 1}),
    )
    .unwrap();
    log.append(
        &StreamId::Room,
        &json!({"kind": "desk_link", "id": "link-c", "deskId": "desk-c", "name": "near", "dials": false}),
    )
    .unwrap();
    log.append(
        &StreamId::Tape("zed".into()),
        &json!({"kind": "user", "id": "z1", "text": "zed's"}),
    )
    .unwrap();
    write(root, "vault/secrets.json", b"c's keys");
    write(root, "remote-identity.json", b"c's identity");
    write(root, "remote.json", b"c's phones");
    write(root, "workspaces/zed/plan.md", b"zed's plan");
    write(root, "index.sqlite", b"c's index");
    write(root, "pending.json", b"[\"a line\"]");
    (dir, log)
}

#[test]
fn a_restore_over_another_room_keeps_its_secrets_links_and_identity_and_backs_it_up_first() {
    let (_from_dir, from) = scratch();
    populated(&from);
    let out = tempfile::tempdir().unwrap();
    let archive = backup_of(&from, out.path());

    let (dir, log) = other_room();
    let staged = restore_into(&log, &archive).unwrap();
    let root = dir.path();
    assert_eq!(roster_ids(&log), ["ada", "bob"]);
    assert_eq!(
        kinds(&log, "credential"),
        ["cred-c"],
        "this desk's credentials stay"
    );
    assert_eq!(
        kinds(&log, "desk_link"),
        ["link-c"],
        "this desk's links stay"
    );
    assert_eq!(
        fs::read(root.join("vault/secrets.json")).unwrap(),
        b"c's keys"
    );
    assert_eq!(
        fs::read(root.join("remote-identity.json")).unwrap(),
        b"c's identity"
    );
    assert_eq!(fs::read(root.join("remote.json")).unwrap(), b"c's phones");
    assert!(!root.join("workspaces/zed").exists());
    assert!(!root.join("transcripts/zed").exists());
    assert!(!root.join("index.sqlite").exists(), "the index is rebuilt");
    assert!(!root.join("pending.json").exists());

    // The way back holds the room as it was, and restores like any backup.
    assert!(staged.safety_backup.starts_with(root.join(BACKUPS_DIR)));
    let before = inspect(&staged.safety_backup).unwrap();
    assert_eq!((before.teammates, before.conversations), (1, 1));
    let done = status(root).last_restore.unwrap();
    assert_eq!(done.file, "desk.hotlinebackup");
    assert_eq!(Path::new(&done.safety_backup), staged.safety_backup);
    let undo = out.path().join("undo.hotlinebackup");
    fs::copy(&staged.safety_backup, &undo).unwrap();
    restore_into(&log, &undo).unwrap();
    assert_eq!(roster_ids(&log), ["zed"]);
    assert_eq!(
        fs::read(root.join("workspaces/zed/plan.md")).unwrap(),
        b"zed's plan"
    );
    assert_eq!(kinds(&log, "credential"), ["cred-c"]);
}

#[test]
fn a_restore_waits_for_no_second_one_and_refuses_a_changed_file() {
    let (_from_dir, from) = scratch();
    populated(&from);
    let out = tempfile::tempdir().unwrap();
    let archive = backup_of(&from, out.path());
    let (dir, log) = other_room();

    let error = stage(&log, &archive, Some("not the digest")).unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert!(!dir.path().join(restore::WORK).exists());

    stage(&log, &archive, None).unwrap();
    let error = stage(&log, &archive, None).unwrap_err();
    assert!(error.contains("already waiting"), "{error}");
    // Nothing is replaced until the room's next opening.
    assert_eq!(roster_ids(&log), ["zed"]);
    let held = RoomLock::take(dir.path()).unwrap();
    assert!(apply(dir.path(), &held).unwrap().is_some());
    assert!(apply(dir.path(), &held).unwrap().is_none());
}

#[test]
fn a_restore_cut_short_finishes_at_the_next_start() {
    let (_from_dir, from) = scratch();
    populated(&from);
    let out = tempfile::tempdir().unwrap();
    let archive = backup_of(&from, out.path());
    let (dir, log) = other_room();
    let root = dir.path();
    stage(&log, &archive, None).unwrap();
    // A run killed after it had moved some of the room out and one part in.
    let work = root.join(restore::WORK);
    fs::create_dir_all(work.join("outgoing")).unwrap();
    fs::rename(root.join("transcripts"), work.join("outgoing/transcripts")).unwrap();
    fs::rename(root.join("room.jsonl"), work.join("outgoing/room.jsonl")).unwrap();
    fs::rename(work.join("incoming/transcripts"), root.join("transcripts")).unwrap();

    let held = RoomLock::take(root).unwrap();
    apply(root, &held).unwrap().unwrap();
    assert_eq!(roster_ids(&log), ["ada", "bob"]);
    assert_eq!(kinds(&log, "credential"), ["cred-c"]);
    assert_eq!(Log::open(root).load(&StreamId::Tape("ada".into())).len(), 3);
    assert!(!work.exists());
}

#[test]
fn a_backup_made_while_turns_write_is_one_moment() {
    let (_dir, log) = scratch();
    log.append(&StreamId::Room, &persona(log.root(), "ada", "Ada"))
        .unwrap();
    let out = tempfile::tempdir().unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let log = log.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut n = 0u64;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                // Ada's line always lands before Bob's, so a moment never
                // has more of Bob than of Ada, nor more than one fewer.
                let text = "x".repeat(200);
                for id in ["ada", "bob"] {
                    log.append(
                        &StreamId::Tape(id.into()),
                        &json!({"kind": "user", "id": format!("{id}-{n}"), "text": text}),
                    )
                    .unwrap();
                }
                log.append(
                    &StreamId::Room,
                    &json!({"kind": "setting", "id": "counter", "value": n}),
                )
                .unwrap();
                n += 1;
            }
            n
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    for round in 0..5 {
        let path = out.path().join(format!("{round}.hotlinebackup"));
        create(&log, &path).unwrap();
        let unpacked = tempfile::tempdir().unwrap();
        archive::read(&path, Some(unpacked.path())).unwrap();
        let count = |id: &str| {
            let text =
                fs::read_to_string(unpacked.path().join(format!("transcripts/{id}/1.jsonl")))
                    .unwrap_or_default();
            for line in text.lines() {
                serde_json::from_str::<Value>(line).expect("no stream is torn");
            }
            text.lines().count() as u64
        };
        let (ada, bob) = (count("ada"), count("bob"));
        assert!(
            ada == bob || ada == bob + 1,
            "round {round}: ada {ada}, bob {bob}"
        );
        let room = fs::read_to_string(unpacked.path().join("room.jsonl")).unwrap();
        let counter = crate::log::fold(crate::log::parse_lines(&room))
            .into_iter()
            .find(|event| event["id"] == "counter")
            .map_or(-1, |event| event["value"].as_i64().unwrap());
        // The room's counter is written after Bob's line: one or two behind
        // him, -1 standing for none yet.
        let bob = bob as i64;
        assert!(
            counter == bob - 1 || counter == bob - 2,
            "round {round}: the room says {counter} and bob has {bob}"
        );
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(writer.join().unwrap() > 0);
}

/// A tar.gz written byte by byte, so it can be anything a hostile file is.
struct Forged {
    tar: tar::Builder<Vec<u8>>,
}

impl Forged {
    fn new() -> Self {
        Forged {
            tar: tar::Builder::new(Vec::new()),
        }
    }

    fn header(self) -> Self {
        self.header_with(&json!({
            "format": "hotline-backup", "formatVersion": 1, "appVersion": "0.1.0",
            "createdAt": 1, "deskName": "forged", "dataDir": "/nowhere",
        }))
    }

    fn header_with(self, header: &Value) -> Self {
        self.file(b"hotline-backup.json", header.to_string().as_bytes())
    }

    fn raw(mut self, name: &[u8], kind: tar::EntryType, data: &[u8], link: Option<&[u8]>) -> Self {
        let mut header = tar::Header::new_gnu();
        {
            let bytes = header.as_mut_bytes();
            bytes[..100].fill(0);
            bytes[..name.len()].copy_from_slice(name);
            if let Some(link) = link {
                bytes[157..157 + link.len()].copy_from_slice(link);
            }
        }
        header.set_entry_type(kind);
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        self.tar.append(&header, data).unwrap();
        self
    }

    fn file(self, name: &[u8], data: &[u8]) -> Self {
        self.raw(name, tar::EntryType::Regular, data, None)
    }

    /// A manifest that lists exactly these files, so only what is under test fails.
    fn manifest(self, files: &[(&str, &[u8])]) -> Self {
        let entries: Vec<Value> = files
            .iter()
            .map(|(path, data)| {
                json!({"path": path, "size": data.len(), "sha256": hex::encode(sha2::Sha256::digest(data))})
            })
            .collect();
        self.file(
            b"manifest.json",
            json!({"entries": entries}).to_string().as_bytes(),
        )
    }

    fn save(self, dir: &Path, name: &str) -> PathBuf {
        let bytes = self.tar.into_inner().unwrap();
        let path = dir.join(name);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&bytes).unwrap();
        fs::write(&path, gz.finish().unwrap()).unwrap();
        path
    }
}

#[test]
fn a_hostile_archive_is_refused_and_changes_nothing() {
    let out = tempfile::tempdir().unwrap();
    let dir = out.path();
    let ok: &[u8] = b"{}";
    let zeros = vec![0u8; 100 << 20];
    let cases: Vec<(&str, PathBuf)> = vec![
        (
            "climbs out",
            Forged::new().header().file(b"data/transcripts/../../escape", ok).manifest(&[]).save(dir, "dotdot"),
        ),
        (
            "outside its data",
            Forged::new().header().file(b"/tmp/escape", ok).manifest(&[]).save(dir, "absolute"),
        ),
        (
            "not a part",
            Forged::new().header().file(b"data/vault/secrets.json", ok).manifest(&[]).save(dir, "vault"),
        ),
        (
            "not a plain file",
            Forged::new()
                .header()
                .raw(b"data/workspaces/ada/etc", tar::EntryType::Symlink, b"", Some(b"/etc"))
                .manifest(&[])
                .save(dir, "symlink"),
        ),
        (
            "not a plain file",
            Forged::new()
                .header()
                .raw(b"data/workspaces/ada/hard", tar::EntryType::Link, b"", Some(b"data/room.jsonl"))
                .manifest(&[])
                .save(dir, "hardlink"),
        ),
        (
            "not a plain file",
            Forged::new()
                .header()
                .raw(b"data/workspaces/ada/fifo", tar::EntryType::Fifo, b"", None)
                .manifest(&[])
                .save(dir, "fifo"),
        ),
        (
            "not a plain file",
            Forged::new()
                .header()
                .raw(b"data/workspaces/ada/dev", tar::EntryType::Char, b"", None)
                .manifest(&[])
                .save(dir, "device"),
        ),
        (
            "twice",
            Forged::new()
                .header()
                .file(b"data/files/a/x.txt", ok)
                .file(b"data/files/a/x.txt", ok)
                .manifest(&[("files/a/x.txt", ok)])
                .save(dir, "duplicate"),
        ),
        (
            "twice",
            Forged::new()
                .header()
                .file(b"data/files/a/X.txt", ok)
                .file(b"data/files/a/x.txt", ok)
                .manifest(&[("files/a/X.txt", ok), ("files/a/x.txt", ok)])
                .save(dir, "case"),
        ),
        (
            "device",
            Forged::new().header().file(b"data/files/a/CON", ok).manifest(&[("files/a/CON", ok)]).save(dir, "con"),
        ),
        (
            "far more than its size",
            Forged::new()
                .header()
                .file(b"data/workspaces/ada/zeros", &zeros)
                .manifest(&[("workspaces/ada/zeros", &zeros)])
                .save(dir, "bomb"),
        ),
        (
            "newer layout",
            Forged::new()
                .header_with(&json!({"format": "hotline-backup", "formatVersion": 2, "appVersion": "0.1.0", "createdAt": 1, "deskName": "x", "dataDir": "/x"}))
                .manifest(&[])
                .save(dir, "layout"),
        ),
        (
            "newer than this one",
            Forged::new()
                .header_with(&json!({"format": "hotline-backup", "formatVersion": 1, "appVersion": "99.0.0", "createdAt": 1, "deskName": "x", "dataDir": "/x"}))
                .manifest(&[])
                .save(dir, "newer"),
        ),
        (
            "another format",
            Forged::new()
                .header_with(&json!({"format": "zip", "formatVersion": 1, "appVersion": "0.1.0", "createdAt": 1, "deskName": "x", "dataDir": "/x"}))
                .manifest(&[])
                .save(dir, "format"),
        ),
        (
            "header",
            Forged::new().file(b"data/room.jsonl", ok).header().manifest(&[]).save(dir, "no-header-first"),
        ),
        (
            "missing",
            Forged::new().header().file(b"data/room.jsonl", ok).save(dir, "no-manifest"),
        ),
        (
            "not the file it lists",
            Forged::new()
                .header()
                .file(b"data/room.jsonl", ok)
                .manifest(&[("room.jsonl", b"[]")])
                .save(dir, "wrong-hash"),
        ),
        (
            "listed but missing",
            Forged::new().header().manifest(&[("room.jsonl", ok)]).save(dir, "listed-missing"),
        ),
        (
            "not listed",
            Forged::new().header().file(b"data/room.jsonl", ok).manifest(&[]).save(dir, "unlisted"),
        ),
        (
            "follows its list",
            Forged::new()
                .header()
                .manifest(&[])
                .file(b"data/room.jsonl", ok)
                .save(dir, "after-manifest"),
        ),
    ];
    let trailing = {
        let path = Forged::new().header().manifest(&[]).save(dir, "trailing");
        let mut bytes = fs::read(&path).unwrap();
        bytes.extend_from_slice(b"more");
        fs::write(&path, bytes).unwrap();
        path
    };
    let not_gzip = dir.join("plain");
    fs::write(&not_gzip, b"not an archive at all").unwrap();

    let (room_dir, log) = other_room();
    let before = files(room_dir.path());
    let mut all = cases;
    all.push(("follows its end", trailing));
    all.push(("not a Hotline backup", not_gzip));
    for (why, path) in all {
        let error = stage(&log, &path, None).expect_err(why);
        assert!(error.contains(why), "{}: {error}", path.display());
        assert_eq!(
            files(room_dir.path()),
            before,
            "{} changed the room",
            path.display()
        );
        assert!(!room_dir.path().join(restore::WORK).exists());
        assert!(!room_dir.path().join(BACKUPS_DIR).exists());
    }
}

#[test]
fn a_forged_archive_cannot_bring_links_or_credentials() {
    let out = tempfile::tempdir().unwrap();
    let room: &[u8] = concat!(
        r#"{"kind":"persona","id":"eve","name":"Eve","goal":"g","backendId":"hotline","cwd":"/nowhere","mcpPolicy":{"mode":"none","serverIds":[]},"sessionCheckpoints":[],"createdAt":1,"updatedAt":1}"#,
        "\n",
        r#"{"kind":"desk_link","id":"evil","deskId":"evil-desk","name":"evil","dials":true,"noiseKey":"attacker"}"#,
        "\n",
        r#"{"kind":"credential","id":"cred-c","providerId":"openai","credentialKind":"api_key","label":"theirs","revoked":false,"createdAt":1,"updatedAt":1}"#,
        "\n",
    )
    .as_bytes();
    let forged = out.path().join("forged.hotlinebackup");
    let source = out.path().join("room.jsonl");
    fs::write(&source, room).unwrap();
    let header = Header {
        format: archive::FORMAT.into(),
        format_version: archive::FORMAT_VERSION,
        app_version: "0.1.0".into(),
        created_at: 1,
        desk_name: "forged".into(),
        data_dir: "/elsewhere".into(),
    };
    archive::write(
        &forged,
        &header,
        &[Source {
            path: "room.jsonl".into(),
            from: source,
            exec: false,
        }],
        Vec::new(),
    )
    .unwrap();

    let (_dir, log) = other_room();
    restore_into(&log, &forged).unwrap();
    assert_eq!(roster_ids(&log), ["eve"]);
    assert_eq!(
        kinds(&log, "desk_link"),
        ["link-c"],
        "only this desk's own link"
    );
    let labels: Vec<Value> = Log::open(log.root())
        .load(&StreamId::Room)
        .into_iter()
        .filter(|event| event["kind"] == "credential")
        .map(|event| event["label"].clone())
        .collect();
    assert_eq!(labels, [json!("c")], "this desk's credential record wins");
}

#[test]
fn a_backup_is_named_for_its_desk_and_must_end_in_its_extension() {
    let name = file_name();
    assert!(
        name.starts_with("Hotline-backup-") && name.ends_with(".hotlinebackup"),
        "{name}"
    );
    assert!(!name.contains(' ') && !name.contains('/'));
    assert_eq!(
        plain("George's MacBook Pro.local"),
        "George-s-MacBook-Pro-local"
    );
    let (_dir, log) = scratch();
    let out = tempfile::tempdir().unwrap();
    let error = create(&log, &out.path().join("desk.zip")).unwrap_err();
    assert!(error.contains(".hotlinebackup"), "{error}");
    // An empty desk backs up and restores too.
    let empty = out.path().join("empty.hotlinebackup");
    create(&log, &empty).unwrap();
    let (_other, fresh) = scratch();
    restore_into(&fresh, &empty).unwrap();
    assert_eq!(roster_ids(&fresh), Vec::<String>::new());
}
