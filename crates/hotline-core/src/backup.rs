//! A desk's backup, and its restore (`docs/backup.md`).
//!
//! A backup is one file, not encrypted: the teammates and their faces, every
//! conversation and thread, the inbox, the settings, skills, schedules, tool
//! sources and inbound sources, and the files teammates sent, received or
//! keep in their default workspaces, as they are. It never holds a key
//! Hotline keeps, a pairing, a link between desks or the desk's identity:
//! those stay with the desk, and a restore leaves this desk's as they are. A
//! desk remembers the backups it wrote, and restores any other file as data,
//! with no grant over this desk (`restore::withheld`).
//!
//! The core does the work, so the app, the window and `hotline backup` and
//! `hotline restore` on a server all make and read the same file.

mod archive;
pub(crate) use archive::free_bytes;
mod foreign;
mod restore;
mod snapshot;
#[cfg(test)]
mod tests;

use crate::contract::{BackupMade, BackupStatus, BackupSummary, RestoreDone, RestoreProblem};
use crate::log::Log;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) use restore::pending;
pub use restore::{Staged, apply, stage};

/// What a backup's file name ends in.
pub const EXTENSION: &str = "hotlinebackup";

/// What the person is told before restoring a file this desk did not make
/// (`restore::withheld`). The window says the same.
pub const NOT_MADE_HERE: &str = "This file was not made on this desk, so Hotline cannot tell who made it or whether it was changed. Its teammates come back on Hotline Agent, confined to their own folders, with no secrets, granted folders, computer or background work, and new ids; its schedules come back ended, tool sources that start programs are left out, inbound sources come back muted, and search and spending settings reset. Nothing it brings starts by itself until you let its teammates work.";

/// What the person is told after restoring a file this desk did not make.
pub const TURN_BACK_ON: &str = "Once you have looked, release them in Settings › Backup, then turn back on what you trust: each teammate's agent, reach, secrets, folders, computer and background work in its pane, schedules again, programs in Settings › Tools, inbound sources in Settings › Inbound, the models in the picker in Settings › Providers, and search and spending settings. A restored teammate's folder is the file's too: whatever you turn back on, the files in it get.";

/// What a backup is, said wherever one is made.
pub const NOT_ENCRYPTED: &str = "A backup is not encrypted. Conversations and teammates' files are in it as they are, including any key written in one. Provider keys, sign-ins, secrets, cookies, paired devices and linked desks are not.";

/// The two files at the top of a room a backup carries.
const ROOT_FILES: &[&str] = &["room.jsonl", ".migrations"];
/// The one-time passes of `.migrations` that are this desk's and not its
/// conversations': a restore keeps this desk's record of them, so a backup
/// from before one ran does not run it again on the Space this desk is in
/// (`remote::space_settings`, the first offer of its values).
const DESK_MIGRATIONS: &[&str] = &["space-settings-published"];
/// The room-record id prefixes of the Space's own records, whatever kind an
/// archive gives a line at one of them.
const DESK_ID_PREFIXES: &[&str] = &["space_member:", "space_root:", "space_snapshot:"];
/// The folders of streams, copied while the log holds still.
const STREAM_DIRS: &[&str] = &[
    "transcripts",
    "threads",
    "runs",
    "sides",
    "calls",
    "jobs",
    "asides",
    "inbox",
    "loops",
];
/// The folders of files, read where they are.
const FILE_DIRS: &[&str] = &[
    "files",
    "files-between",
    "received",
    "avatars",
    "skills",
    "workspaces",
];
/// What a restore clears and a backup never carries: the search index, which
/// is rebuilt from the conversations it would no longer match, and the lines
/// the last stop kept for teammates that are being replaced.
const CLEARED: &[&str] = &[
    "pending.json",
    "index.sqlite",
    "index.sqlite-wal",
    "index.sqlite-shm",
    "index.sqlite-journal",
];
/// Room records that belong to this desk and not to its conversations:
/// which credentials its vault holds, which desks it is linked with, and
/// which of this computer's browsers lend teammates cookies or had them
/// imported. A backup leaves them out, and a restore keeps this desk's. Every
/// other kind of room record is carried, a kind a later build adds included,
/// so a new kind that names something of this desk's belongs here.
///
/// The Space's records among them: its member list (the settings the Space
/// keeps ride in it), the root this desk pinned and its signed snapshot. A
/// restore that put an older one back would roll the Space back on this
/// desk, its settings' counters included, so neither a backup nor a file
/// from another desk carries them, and a restore keeps this desk's own. So
/// too which computers its person chose to bring into the Space, and which
/// desktops asked this one into theirs.
const DESK_KINDS: &[&str] = &[
    "credential",
    "desk_link",
    "desk_space",
    "space_member",
    "space_root",
    "space_snapshot",
    "space_coming",
    "space_ask",
    "cookie_lend",
    "cookie_sources",
    "cookie-imports",
    "browser_local_allowed",
];

/// Where a desk keeps its own backups' record and the backups a restore
/// makes of the desk as it was.
const BACKUPS_DIR: &str = "backups";
const STATE: &str = "state.json";
/// The digests of the backups this desk wrote, its own and the ones a
/// restore made, newest last. In `backups/`, which no backup carries and no
/// restore replaces, so restoring this desk's own data never changes which
/// files it knows it made.
const MADE: &str = "made-here.json";
/// Present while the teammates a file not made here brought are held:
/// nothing they bring starts a turn by itself until the person lets them
/// work. In `backups/`, which no file can write and no restore replaces, so
/// it outlives restarts and is only ever removed by the person.
const HOLD: &str = "held.json";
/// How many of its own backups a desk remembers.
const MADE_KEPT: usize = 50;
/// How many backups made before a restore are kept: each is the whole desk.
const SAFETY_KEPT: usize = 3;
const SAFETY_PREFIX: &str = "Hotline-before-restore-";

/// Writes a backup of the room `log` is the log of to `path`, replacing a
/// file already there, and remembers it as this desk's last backup.
pub fn create(log: &Log, path: &Path) -> Result<BackupMade, String> {
    if path.extension().and_then(|ext| ext.to_str()) != Some(EXTENSION) {
        return Err(format!("A backup's name ends in .{EXTENSION}."));
    }
    if path.is_dir() {
        return Err(format!("{} is a folder.", path.display()));
    }
    let made = write_backup(log, path, false)?;
    let mut state = read_state(log.root());
    state.last_backup = Some(made.clone());
    write_state(log.root(), &state);
    Ok(made)
}

/// Reads the backup at `path` whole and checks it, writing nothing, and says
/// whether the desk at `root` made it and what of that desk a restore of it
/// could not keep.
pub fn inspect(root: &Path, path: &Path) -> Result<BackupSummary, String> {
    let mut summary = archive::read(path, None)?.summary;
    summary.made_here = made_here(root, &summary.digest);
    summary.lost_here = snapshot::lost_here(root);
    Ok(summary)
}

/// When this desk last made a backup, its last restore, and since when it
/// has been held.
pub fn status(root: &Path) -> BackupStatus {
    let mut status = read_state(root);
    status.held_since = held_since(root);
    status
}

/// The name a backup made now of this desk is offered under:
/// `Hotline-backup-<desk>-<date>-<time>.hotlinebackup`.
pub fn file_name() -> String {
    format!(
        "Hotline-backup-{}-{}.{EXTENSION}",
        plain(&crate::remote::desktop_name()),
        chrono::Local::now().format("%Y-%m-%d-%H%M")
    )
}

/// Writes a backup of the room to `path`. `whole` asks for all of it: the
/// backup a restore makes of the desk before replacing it is refused when
/// anything in the room could not be read, since the restore would then
/// remove what it does not hold. One the person asks for is made, and what it
/// could not read is named first in what it left out.
pub(crate) fn write_backup(log: &Log, path: &Path, whole: bool) -> Result<BackupMade, String> {
    let snapshot = snapshot::take(log)?;
    if whole && !snapshot.unreadable.is_empty() {
        const NAMED: usize = 5;
        let count = snapshot.unreadable.len();
        let mut named = snapshot.unreadable[..count.min(NAMED)].join(", ");
        if count > NAMED {
            named = format!("{named} and {} more", count - NAMED);
        }
        return Err(format!(
            "Hotline could not read all of the desk ({named}), so its backup would miss what restoring removes. Let Hotline read them, or move them out of {}, then restore again.",
            log.root().display()
        ));
    }
    let header = archive::Header {
        format: archive::FORMAT.into(),
        format_version: archive::FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        created_at: chrono::Utc::now().timestamp_millis(),
        desk_name: crate::remote::desktop_name(),
        data_dir: absolute(log.root()).display().to_string(),
        size: snapshot.sources.iter().map(|source| source.size).sum(),
    };
    let written = archive::write(path, &header, &snapshot.sources, snapshot.left_out.clone())?;
    drop(snapshot);
    // Read back whole: a backup that cannot be restored is worse than none.
    let mut summary = archive::read(path, None)?.summary;
    if summary.digest != written.digest {
        return Err(format!(
            "{} changed after it was written. Back up again.",
            path.display()
        ));
    }
    remember_made(log.root(), &written.digest);
    summary.made_here = true;
    let size = fs::metadata(path).map_or(0, |meta| meta.len());
    Ok(BackupMade {
        path: path.display().to_string(),
        size: i64::try_from(size).unwrap_or(i64::MAX),
        summary,
        left_out: written.manifest.left_out,
    })
}

/// Where a restore keeps the backup of the desk as it was before it: a name
/// no earlier one has, since two restores can fall in one second.
fn safety_path(root: &Path) -> PathBuf {
    let dir = absolute(root).join(BACKUPS_DIR);
    let stamp = chrono::Local::now().format("%Y-%m-%d-%H%M%S").to_string();
    let mut path = dir.join(format!("{SAFETY_PREFIX}{stamp}.{EXTENSION}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{SAFETY_PREFIX}{stamp}-{n}.{EXTENSION}"));
        n += 1;
    }
    path
}

/// Keeps the newest [`SAFETY_KEPT`] backups made before a restore.
fn prune_safety(root: &Path) {
    keep_newest(&root.join(BACKUPS_DIR), SAFETY_PREFIX, SAFETY_KEPT, &[]);
}

/// Deletes all but the newest `keep` backups in `dir` whose names start
/// with `prefix`, newest by when each was written, since a name need not
/// sort by time. One named in `spare` is never deleted, whatever its age.
pub(crate) fn keep_newest(dir: &Path, prefix: &str, keep: usize, spare: &[PathBuf]) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut made: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                name.starts_with(prefix) && name.ends_with(&format!(".{EXTENSION}"))
            })
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    made.sort();
    let extra = made.len().saturating_sub(keep);
    for (_, path) in made.into_iter().take(extra) {
        if !spare.contains(&path) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Whether the desk at `root` is held after restoring a file it did not
/// make: then nothing restored starts a turn by itself (the room's start-up
/// recovery, job deliveries, schedules, expired asks' hand-overs, the idle
/// chapter sweep). A message the person sends a teammate runs as ever.
pub fn held(root: &Path) -> bool {
    root.join(BACKUPS_DIR).join(HOLD).exists()
}

/// Since when the desk at `root` has been held.
fn held_since(root: &Path) -> Option<i64> {
    let bytes = fs::read(root.join(BACKUPS_DIR).join(HOLD)).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value["since"].as_i64().or(Some(0))
}

/// Holds the desk at `root` for the restore of `file`. Unlike the notes, a
/// hold that cannot be written is an error: the restore is not made.
pub(crate) fn hold(root: &Path, file: &str) -> std::io::Result<()> {
    let dir = root.join(BACKUPS_DIR);
    fs::create_dir_all(&dir)?;
    let staged = dir.join(format!("{HOLD}.partial"));
    let since = chrono::Utc::now().timestamp_millis();
    // Flushed through the handle that wrote it: Windows refuses to flush one
    // opened only to read, and a hold that cannot be written is no restore.
    let mut written = fs::File::create(&staged)?;
    std::io::Write::write_all(
        &mut written,
        serde_json::json!({ "since": since, "file": file })
            .to_string()
            .as_bytes(),
    )?;
    written.sync_all()?;
    drop(written);
    fs::rename(&staged, dir.join(HOLD))
}

/// The person lets the held teammates work. Answers whether they were held.
pub fn release(root: &Path) -> Result<bool, String> {
    match fs::remove_file(root.join(BACKUPS_DIR).join(HOLD)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("The desk could not be let go: {error}")),
    }
}

/// Whether the desk at `root` wrote the backup whose digest this is.
fn made_here(root: &Path, digest: &str) -> bool {
    read_made(root).iter().any(|known| known == digest)
}

fn read_made(root: &Path) -> Vec<String> {
    fs::read(root.join(BACKUPS_DIR).join(MADE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Notes a backup this desk wrote. A note that cannot be written costs only
/// strictness: a restore of that file treats it as not made here.
fn remember_made(root: &Path, digest: &str) {
    let mut made = read_made(root);
    made.retain(|known| known != digest);
    made.push(digest.to_string());
    let extra = made.len().saturating_sub(MADE_KEPT);
    made.drain(..extra);
    write_file(root, MADE, &made);
}

fn note_restore(root: &Path, done: &RestoreDone) {
    let mut state = read_state(root);
    state.last_restore = Some(done.clone());
    state.restore_problem = None;
    write_state(root, &state);
}

/// A restore found waiting that was not made, for Settings › Backup to say.
fn note_problem(root: &Path, message: &str) {
    eprintln!("[startup] {message}");
    let mut state = read_state(root);
    state.restore_problem = Some(RestoreProblem {
        at: chrono::Utc::now().timestamp_millis(),
        message: message.to_string(),
    });
    write_state(root, &state);
}

fn read_state(root: &Path) -> BackupStatus {
    fs::read(root.join(BACKUPS_DIR).join(STATE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The record is a convenience: a backup or a restore that could not note
/// itself still happened.
fn write_state(root: &Path, state: &BackupStatus) {
    write_file(root, STATE, state);
}

fn write_file(root: &Path, name: &str, value: &impl serde::Serialize) {
    let dir = root.join(BACKUPS_DIR);
    let Ok(bytes) = serde_json::to_vec_pretty(value) else {
        return;
    };
    let staged = dir.join(format!("{name}.partial"));
    let _ = fs::create_dir_all(&dir)
        .and_then(|()| fs::write(&staged, bytes))
        .and_then(|()| fs::rename(&staged, dir.join(name)));
}

/// `path` from the root of the disk: a teammate's folder is written that way,
/// so the data directory it is compared with must be too, whatever folder a
/// command naming it with `--data roomA` was started in.
/// Spelled without `.` or `..`, so `roomA` and `x/../roomA` are one folder,
/// and without resolving links, as a teammate's folder is written.
fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                plain.pop();
            }
            other => plain.push(other),
        }
    }
    plain
}

/// A desk's name as a file name can hold it.
fn plain(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let plain = plain.trim_matches('-');
    if plain.is_empty() {
        "desk".into()
    } else {
        plain.chars().take(40).collect()
    }
}
