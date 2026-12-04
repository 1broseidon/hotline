//! A restore, in two halves.
//!
//! `stage` runs while the desk is still open but idle: it unpacks and checks
//! the whole archive into `.restore/incoming` in the room (on the same disk,
//! so what follows is renames), writes a backup of the desk as it is now,
//! reads that back whole, and only then writes `.restore/plan.json`. Nothing
//! the desk uses has changed yet, and any failure leaves it as it was.
//!
//! `apply` runs with the room's lock held and nothing open on it: from the
//! boot, before the room opens, or from `hotline restore`. It adds this
//! desk's own room records to the incoming room stream, moves each part of
//! the room a backup replaces out of the way, moves the incoming parts in,
//! and removes what it moved out. Each step is a rename that a crash can
//! repeat, and the plan stays until the last one is done, so a desk killed
//! halfway finishes the restore at its next start.

use super::archive::{self, Header};
use super::snapshot::{carried_room, desk_record};
use super::{CLEARED, FILE_DIRS, ROOT_FILES, STREAM_DIRS};
use crate::contract::{BackupSummary, RestoreDone};
use crate::log::Log;
use crate::room_lock::RoomLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The restore's own folder in the room.
pub(super) const WORK: &str = ".restore";
const PLAN: &str = "plan.json";
const INCOMING: &str = "incoming";
const OUTGOING: &str = "outgoing";
/// Written once this desk's own records are in the incoming room stream.
const MERGED: &str = "merged";

/// What `stage` leaves for `apply`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    file: String,
    summary: BackupSummary,
    safety_backup: String,
}

/// What a staged restore will do, for the person to be told.
#[derive(Clone, Debug)]
pub struct Staged {
    pub summary: BackupSummary,
    pub safety_backup: PathBuf,
}

/// Unpacks and checks `archive` beside the room, writes a backup of the room
/// as it is, and leaves the restore waiting for the room's next opening.
/// `digest`, when given, is the archive's as the person was shown it, and a
/// file that has changed since is refused.
pub fn stage(log: &Log, archive: &Path, digest: Option<&str>) -> Result<Staged, String> {
    let root = log.root();
    let work = root.join(WORK);
    if work.join(PLAN).exists() {
        return Err(
            "A restore is already waiting for Hotline to restart. Restart it to finish that one."
                .into(),
        );
    }
    remove(&work)?;
    let staged = stage_into(log, archive, digest, &work);
    if staged.is_err() {
        let _ = fs::remove_dir_all(&work);
    }
    staged
}

fn stage_into(
    log: &Log,
    archive: &Path,
    digest: Option<&str>,
    work: &Path,
) -> Result<Staged, String> {
    let root = log.root();
    let incoming = work.join(INCOMING);
    fs::create_dir_all(&incoming).map_err(|error| unwritable(root, &error))?;
    let opened = archive::read(archive, Some(&incoming))?;
    if digest.is_some_and(|digest| digest != opened.summary.digest) {
        return Err("The backup file changed after it was read. Choose it again.".into());
    }
    if let Some(room) = &opened.room {
        let text = String::from_utf8_lossy(room);
        fs::write(
            incoming.join("room.jsonl"),
            restored_room(&text, &opened.header, &super::absolute(root)),
        )
        .map_err(|error| unwritable(root, &error))?;
    }

    // The way back: this desk as it is now, written and read back whole
    // before anything is replaced.
    let safety = super::safety_path(root);
    fs::create_dir_all(safety.parent().unwrap_or(root))
        .map_err(|error| unwritable(root, &error))?;
    super::write_backup(log, &safety).map_err(|error| {
        format!(
            "The backup of this desk as it is could not be made, so nothing was restored: {error}"
        )
    })?;

    let plan = Plan {
        file: archive
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        summary: opened.summary.clone(),
        safety_backup: safety.display().to_string(),
    };
    let staged = work.join(format!("{PLAN}.partial"));
    fs::write(
        &staged,
        serde_json::to_vec_pretty(&plan).map_err(|error| error.to_string())?,
    )
    .and_then(|()| fs::rename(&staged, work.join(PLAN)))
    .map_err(|error| unwritable(root, &error))?;
    Ok(Staged {
        summary: opened.summary,
        safety_backup: safety,
    })
}

/// The archive's room stream as this desk will open it: what a backup
/// carries of it, read again here because an archive is anybody's file, and
/// each teammate whose folder was in the data directory it was made from
/// moved to the same place in this one.
fn restored_room(text: &str, header: &Header, root: &Path) -> String {
    let from = Path::new(&header.data_dir);
    let mut out = String::new();
    for line in carried_room(text).lines() {
        let Ok(mut event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if event["kind"] == "persona"
            && !header.data_dir.is_empty()
            && let Some(cwd) = event["cwd"].as_str()
            && let Ok(inside) = Path::new(cwd).strip_prefix(from)
        {
            event["cwd"] = Value::from(root.join(inside).display().to_string());
        }
        out.push_str(&event.to_string());
        out.push('\n');
    }
    out
}

/// Finishes a restore `stage` left, with nothing open on the room. Answers
/// what was restored, or nothing when no restore was waiting.
pub fn apply(root: &Path, _held: &RoomLock) -> Result<Option<RestoreDone>, String> {
    let work = root.join(WORK);
    let plan: Plan = match fs::read(work.join(PLAN)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("{} cannot be read: {error}", work.join(PLAN).display()))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // A stage that never finished leaves its unpacked files behind.
            remove(&work)?;
            return Ok(None);
        }
        Err(error) => return Err(unfinished(&work, &error)),
    };
    let incoming = work.join(INCOMING);
    let outgoing = work.join(OUTGOING);
    fs::create_dir_all(&outgoing).map_err(|error| unfinished(&work, &error))?;

    if !work.join(MERGED).exists() {
        merge_desk_records(root, &incoming, &outgoing)
            .map_err(|error| unfinished(&work, &error))?;
        fs::write(work.join(MERGED), b"").map_err(|error| unfinished(&work, &error))?;
    }
    let parts = ROOT_FILES
        .iter()
        .chain(STREAM_DIRS)
        .chain(FILE_DIRS)
        .chain(CLEARED);
    for name in parts.clone() {
        let here = root.join(name);
        let away = outgoing.join(name);
        if exists(&here) && !exists(&away) {
            fs::rename(&here, &away).map_err(|error| unfinished(&work, &error))?;
        }
    }
    for name in parts {
        let new = incoming.join(name);
        if exists(&new) {
            fs::rename(&new, root.join(name)).map_err(|error| unfinished(&work, &error))?;
        }
    }
    let done = RestoreDone {
        at: chrono::Utc::now().timestamp_millis(),
        file: plan.file,
        summary: plan.summary,
        safety_backup: plan.safety_backup,
    };
    super::note_restore(root, &done);
    remove(&work)?;
    Ok(Some(done))
}

/// This desk's own records — its credentials, links and cookie grants, as
/// they stand — added after the archive's, so on any id they share this
/// desk's wins. Read from the room stream wherever it is now: still in
/// place, or already moved out by an apply that stopped short.
fn merge_desk_records(root: &Path, incoming: &Path, outgoing: &Path) -> io::Result<()> {
    let current = [root.join("room.jsonl"), outgoing.join("room.jsonl")]
        .into_iter()
        .find(|path| path.exists());
    let text = match current {
        Some(path) => fs::read_to_string(path)?,
        None => String::new(),
    };
    let mut desk = String::new();
    for event in crate::log::fold(crate::log::parse_lines(&text)) {
        if desk_record(&event) && event["deleted"] != true {
            desk.push_str(&event.to_string());
            desk.push('\n');
        }
    }
    if desk.is_empty() {
        return Ok(());
    }
    let room = incoming.join("room.jsonl");
    let mut merged = match fs::read_to_string(&room) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    if !merged.is_empty() && !merged.ends_with('\n') {
        merged.push('\n');
    }
    merged.push_str(&desk);
    let staged = incoming.join("room.jsonl.partial");
    fs::write(&staged, merged)?;
    fs::rename(staged, room)
}

/// Whether anything is at `path`, a link included.
fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn remove(dir: &Path) -> Result<(), String> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{} could not be cleared: {error}", dir.display())),
    }
}

fn unwritable(root: &Path, error: &io::Error) -> String {
    format!("{} cannot be written: {error}", root.display())
}

fn unfinished(work: &Path, error: &io::Error) -> String {
    format!(
        "The restore could not finish: {error}. Nothing was lost: what it was moving is under {}, and Hotline tries again at its next start.",
        work.display()
    )
}
