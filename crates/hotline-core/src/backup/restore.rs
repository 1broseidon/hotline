//! A restore, in two halves.
//!
//! `stage` runs while the desk is still open but idle: it unpacks and checks
//! the whole archive into `.restore/incoming` in the room (on the same disk,
//! so what follows is renames), rewrites its room stream as this desk will
//! open it, writes a backup of the desk as it is now, reads that back whole,
//! and only then writes `.restore/plan.json`. Nothing the desk uses has
//! changed yet, and any failure leaves it as it was.
//!
//! A file this desk did not make may have been made or changed by anyone,
//! and the teammate records in it are what say who may use this desk's
//! vault, folders and programs. So it is restored as data, not authority:
//! its teammates come back confined to their own workspace with no secret,
//! folder, container folder or background work, its schedules ended, the
//! programs its tool sources would start left out and its inbound sources
//! muted (`withheld`). The person grants again what they trust.
//!
//! `apply` runs with the room's lock held and nothing open on it: from the
//! boot, before the room opens, or from `hotline restore`. It does not trust
//! what it finds in `.restore`: a plan without the room stream `stage`
//! always writes, or without its backup of the desk, is thrown away, and
//! this desk's own kinds of record are dropped from the incoming room stream
//! again before this desk's are added. Then it moves each part of the room a
//! backup replaces out of the way, notes that it has (`moved-out`), moves the
//! incoming parts in, and removes what it moved out. Each step is a rename a
//! crash can repeat, and the plan stays until the last one is done, so a
//! desk killed halfway finishes the restore at its next start. A rename that
//! fails puts the room back as it was. Neither a plan thrown away nor a swap
//! put back stops the desk from starting: it opens as it was, and Settings ›
//! Backup says what happened.

use super::archive::{self, Header};
use super::foreign;
use super::snapshot::{carried_room, desk_record};
use super::{BACKUPS_DIR, CLEARED, FILE_DIRS, ROOT_FILES, STREAM_DIRS};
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
/// The folders whose entries are named by a teammate's id.
const NAMED_DIRS: &[&str] = &[
    "transcripts",
    "threads",
    "inbox",
    "loops",
    "asides",
    "avatars",
    "workspaces",
    "received",
    "files",
    "files-between",
];
/// Written once every part of the room a backup replaces is out of the way:
/// from then on a part in the room is one that came in.
const MOVED_OUT: &str = "moved-out";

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
    /// What of this desk the backup made before restoring could not hold,
    /// and so is gone once the restore is made.
    pub left_out: Vec<String>,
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
    let mut opened = archive::read(archive, Some(&incoming))?;
    if digest.is_some_and(|digest| digest != opened.summary.digest) {
        return Err("The backup file changed after it was read. Choose it again.".into());
    }
    // Decided here, from this desk's own record, whatever the caller says.
    opened.summary.made_here = super::made_here(root, &opened.summary.digest);
    let room = opened.room.as_deref().unwrap_or_default();
    let text = String::from_utf8_lossy(room);
    let now = chrono::Utc::now().timestamp_millis();
    let room_path = incoming.join("room.jsonl");
    let root_here = super::absolute(root);
    fs::write(
        &room_path,
        restored_room(&text, &opened.header, &root_here, opened.summary.made_here),
    )
    .map_err(|error| unwritable(root, &error))?;
    if !opened.summary.made_here {
        // Fresh ids first, then what each record keeps: `kept` has the last
        // word, and nothing rewrites what it sets.
        let room = fs::read_to_string(&room_path).map_err(|error| unwritable(root, &error))?;
        let teammates: Vec<String> = crate::log::parse_lines(&room)
            .filter(|event| event["kind"] == "persona")
            .filter_map(|event| event["id"].as_str().map(str::to_string))
            .collect();
        foreign::rename_teammates(
            &incoming,
            &foreign::fresh_ids(&teammates),
            STREAM_DIRS,
            NAMED_DIRS,
        )
        .map_err(|error| unwritable(root, &error))?;
        let renamed = fs::read_to_string(&room_path).map_err(|error| unwritable(root, &error))?;
        fs::write(&room_path, foreign::kept_room(&renamed, &root_here, now))
            .map_err(|error| unwritable(root, &error))?;
    }

    // The way back: this desk as it is now, written and read back whole
    // before anything is replaced.
    let safety = super::safety_path(root);
    fs::create_dir_all(safety.parent().unwrap_or(root))
        .map_err(|error| unwritable(root, &error))?;
    let kept = super::write_backup(log, &safety).map_err(|error| {
        format!(
            "The backup of this desk as it is could not be made, so nothing was restored: {error}"
        )
    })?;
    super::prune_safety(root);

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
        left_out: kept.left_out,
    })
}

/// The archive's room stream as this desk will open it: what a backup
/// carries of it, read again here because an archive is anybody's file; no
/// teammate whose id could not name a folder of its own; and, from a file
/// made here, each teammate whose folder was in the data directory it was
/// made from moved to the same place in this one, and no longer bound to the
/// directory that was there (the folder is made anew, and is bound again at
/// its first start). A file not made here is rebuilt after this
/// (`foreign::kept_room`), and every teammate's folder with it.
fn restored_room(text: &str, header: &Header, root: &Path, made_here: bool) -> String {
    let from = super::absolute(Path::new(&header.data_dir));
    let mut out = String::new();
    for line in carried_room(text).lines() {
        let Ok(mut event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        // A teammate's id names its folders: `..`, `/` or nothing in one
        // would name another's, or one above them.
        if event["kind"] == "persona"
            && !event["id"]
                .as_str()
                .is_some_and(crate::paths::valid_persona_id)
        {
            continue;
        }
        if made_here
            && event["kind"] == "persona"
            && !header.data_dir.is_empty()
            && let Some(cwd) = event["cwd"].as_str()
            && let Ok(inside) = super::absolute(Path::new(cwd)).strip_prefix(&from)
        {
            event["cwd"] = Value::from(root.join(inside).display().to_string());
            if let Some(object) = event.as_object_mut() {
                object.remove("cwdIdentity");
            }
        }
        out.push_str(&event.to_string());
        out.push('\n');
    }
    out
}

/// Finishes a restore `stage` left, with nothing open on the room. Answers
/// what was restored, or nothing when no restore was waiting or the one
/// waiting was not made; an error only when a swap that failed could not be
/// put back either.
pub fn apply(root: &Path, _held: &RoomLock) -> Result<Option<RestoreDone>, String> {
    clear_stale_copies(root);
    let work = root.join(WORK);
    let plan_path = work.join(PLAN);
    if !plan_path.exists() {
        // A stage that never finished leaves its unpacked files behind.
        let _ = remove(&work);
        return Ok(None);
    }
    let moved_out = work.join(MOVED_OUT).exists();
    let plan = match fs::read(&plan_path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| serde_json::from_slice::<Plan>(&bytes).map_err(|error| error.to_string()))
    {
        Ok(plan) => plan,
        // Mid-swap the room is half restored, and finishing it is the way
        // forward; before it, an unreadable plan is no restore at all.
        Err(error) if !moved_out => {
            return discard(root, &work, &format!("its plan cannot be read ({error})"));
        }
        // The renames do not need the plan, so the swap is finished; with no
        // word on where the file came from, it counts as not made here, and
        // the desk is held.
        Err(error) => {
            eprintln!(
                "[startup] a restore's plan cannot be read ({error}); finishing it as a file not made here"
            );
            Plan {
                file: "a backup whose plan could not be read".into(),
                summary: BackupSummary::default(),
                safety_backup: String::new(),
            }
        }
    };
    if !moved_out && let Err(why) = check_plan(root, &work, &plan) {
        return discard(root, &work, &why);
    }
    // Held before anything of the file is in place, and never after: a
    // desk that dies in between opens held, which is the safe side. A hold
    // this run sets is taken back if the restore is not made after all.
    let held_before = super::held(root);
    if !plan.summary.made_here
        && let Err(error) = super::hold(root, &plan.file)
    {
        return discard(
            root,
            &work,
            &format!("the desk could not be held ({error})"),
        );
    }
    match swap(root, &work, moved_out, !plan.summary.made_here) {
        Ok(()) => {}
        Err(error) => {
            return match put_back(root, &work) {
                Ok(()) => {
                    if !held_before {
                        let _ = super::release(root);
                    }
                    discard(
                        root,
                        &work,
                        &format!(
                            "a part of the room could not be moved ({error}), so the room was put back as it was"
                        ),
                    )
                }
                Err(back) => Err(format!(
                    "The restore could not finish ({error}), and the room could not be put back as it was ({back}). What it was moving is under {}, and Hotline tries again at its next start.",
                    work.display()
                )),
            };
        }
    }
    let done = RestoreDone {
        at: chrono::Utc::now().timestamp_millis(),
        file: plan.file,
        made_here: plan.summary.made_here,
        summary: plan.summary,
        safety_backup: plan.safety_backup,
    };
    super::note_restore(root, &done);
    // Left behind, it is finished again at the next start, which moves
    // nothing and notes the same restore.
    if let Err(error) = remove(&work) {
        eprintln!("[startup] {error}");
    }
    Ok(Some(done))
}

/// What `stage` always leaves: the incoming room stream, and its backup of
/// the desk as it was, under `backups/`.
fn check_plan(root: &Path, work: &Path, plan: &Plan) -> Result<(), String> {
    if !work.join(INCOMING).join("room.jsonl").is_file() {
        return Err("it has no room stream to restore".into());
    }
    let safety = Path::new(&plan.safety_backup);
    let backups = super::absolute(root).join(BACKUPS_DIR);
    if !safety.starts_with(&backups) || !safety.is_file() {
        return Err("the backup of the desk as it was is not there".into());
    }
    Ok(())
}

/// The restore's renames, from wherever a run cut short left them.
fn swap(root: &Path, work: &Path, moved_out: bool, foreign: bool) -> io::Result<()> {
    let incoming = work.join(INCOMING);
    let outgoing = work.join(OUTGOING);
    fs::create_dir_all(&outgoing)?;
    if !work.join(MERGED).exists() {
        merge_desk_records(root, &incoming, &outgoing, foreign)?;
        fs::write(work.join(MERGED), b"")?;
    }
    if !moved_out {
        for name in parts() {
            let here = root.join(name);
            let away = outgoing.join(name);
            if exists(&here) && !exists(&away) {
                fs::rename(&here, &away)?;
            }
        }
        fs::write(work.join(MOVED_OUT), b"")?;
    }
    for name in parts() {
        let new = incoming.join(name);
        if exists(&new) {
            fs::rename(&new, root.join(name))?;
        }
    }
    Ok(())
}

/// Undoes a swap that failed: what came in goes back to `incoming`, what
/// went out comes back.
fn put_back(root: &Path, work: &Path) -> io::Result<()> {
    let incoming = work.join(INCOMING);
    let outgoing = work.join(OUTGOING);
    if work.join(MOVED_OUT).exists() {
        for name in parts() {
            let here = root.join(name);
            if exists(&here) && !exists(&incoming.join(name)) {
                fs::rename(&here, incoming.join(name))?;
            }
        }
    }
    for name in parts() {
        let away = outgoing.join(name);
        if exists(&away) && !exists(&root.join(name)) {
            fs::rename(&away, root.join(name))?;
        }
    }
    Ok(())
}

fn parts() -> impl Iterator<Item = &'static &'static str> {
    ROOT_FILES
        .iter()
        .chain(STREAM_DIRS)
        .chain(FILE_DIRS)
        .chain(CLEARED)
}

/// A restore found waiting that will not be made: thrown away, said, and the
/// desk opens as it is.
/// What the restore already moved out is put back first; when that fails,
/// nothing is removed and the start says where it is.
fn discard(root: &Path, work: &Path, why: &str) -> Result<Option<RestoreDone>, String> {
    if let Err(error) = put_back(root, work) {
        return Err(format!(
            "A restore found waiting was not made ({why}), and what it had moved could not be put back ({error}). It is under {}.",
            work.display()
        ));
    }
    let _ = remove(work);
    super::note_problem(
        root,
        &format!("A restore found waiting was not made: {why}."),
    );
    Ok(None)
}

/// The private copies of the streams a backup that was killed left behind.
fn clear_stale_copies(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let stale = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(".backup-"));
        if stale && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// The incoming room stream with any record of this desk's own kinds dropped
/// (`stage` dropped them, but `apply` does not trust what it finds), then
/// this desk's own records — its credentials, links and cookie grants, as
/// they stand — added after the archive's, so on any id they share this
/// desk's wins. Read from the room stream wherever it is now: still in
/// place, or already moved out by an apply that stopped short.
///
/// For a file this desk did not make, this desk's cookie shares and imports
/// stay out too: they were the person's word for teammates the restore
/// replaces, and the person shares again with the ones it brings. And this
/// desk's `linkPreviews` and `modelsDev` settings are kept in place of the
/// file's (which `foreign::kept` leaves out), so a file turns none of the
/// desk's own fetching on.
fn merge_desk_records(
    root: &Path,
    incoming: &Path,
    outgoing: &Path,
    foreign: bool,
) -> io::Result<()> {
    let current = [root.join("room.jsonl"), outgoing.join("room.jsonl")]
        .into_iter()
        .find(|path| path.exists());
    let text = match current {
        Some(path) => fs::read_to_string(path)?,
        None => String::new(),
    };
    let room = incoming.join("room.jsonl");
    let mut merged = String::new();
    for line in fs::read_to_string(&room)?.lines() {
        match serde_json::from_str::<Value>(line) {
            Ok(event) if !desk_record(&event) => {
                merged.push_str(line);
                merged.push('\n');
            }
            _ => {}
        }
    }
    for event in crate::log::fold(crate::log::parse_lines(&text)) {
        let shared = matches!(
            event["kind"].as_str(),
            Some("cookie_lend" | "cookie-imports")
        );
        // A file not made here turns none of the desk's own fetching on:
        // link previews and models.dev stay as this desk had them.
        let fetching = event["kind"] == "setting"
            && matches!(event["id"].as_str(), Some("modelsDev" | "linkPreviews"));
        let kept = (desk_record(&event) && !(foreign && shared)) || (foreign && fetching);
        if kept && event["deleted"] != true {
            merged.push_str(&event.to_string());
            merged.push('\n');
        }
    }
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
