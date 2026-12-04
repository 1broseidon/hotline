//! A desk's backup, and its restore (`docs/backup.md`).
//!
//! A backup is one file, safe to keep in a cloud folder: the teammates and
//! their faces, every conversation and thread, the inbox, the settings,
//! skills, schedules, tool sources and inbound sources, and the files
//! teammates sent, received or keep in their default workspaces. It never
//! holds a secret, a pairing, a link between desks or the desk's identity:
//! those stay with the desk, and a restore leaves this desk's as they are.
//!
//! The core does the work, so the app, the window and `hotline backup` and
//! `hotline restore` on a server all make and read the same file.

mod archive;
mod restore;
mod snapshot;
#[cfg(test)]
mod tests;

use crate::contract::{BackupMade, BackupStatus, BackupSummary, RestoreDone};
use crate::log::Log;
use std::fs;
use std::path::{Path, PathBuf};

pub use restore::{Staged, apply, stage};

/// What a backup's file name ends in.
pub const EXTENSION: &str = "hotlinebackup";

/// The two files at the top of a room a backup carries.
const ROOT_FILES: &[&str] = &["room.jsonl", ".migrations"];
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
/// which of this computer's browsers lend teammates cookies. A backup leaves
/// them out, and a restore keeps this desk's.
const DESK_KINDS: &[&str] = &[
    "credential",
    "desk_link",
    "cookie_lend",
    "cookie_sources",
    "browser_local_allowed",
];

/// Where a desk keeps its own backups' record and the backups a restore
/// makes of the desk as it was.
const BACKUPS_DIR: &str = "backups";
const STATE: &str = "state.json";

/// Writes a backup of the room `log` is the log of to `path`, replacing a
/// file already there, and remembers it as this desk's last backup.
pub fn create(log: &Log, path: &Path) -> Result<BackupMade, String> {
    if path.extension().and_then(|ext| ext.to_str()) != Some(EXTENSION) {
        return Err(format!("A backup's name ends in .{EXTENSION}."));
    }
    if path.is_dir() {
        return Err(format!("{} is a folder.", path.display()));
    }
    let made = write_backup(log, path)?;
    let mut state = read_state(log.root());
    state.last_backup = Some(made.clone());
    write_state(log.root(), &state);
    Ok(made)
}

/// Reads the backup at `path` whole and checks it, writing nothing.
pub fn inspect(path: &Path) -> Result<BackupSummary, String> {
    archive::read(path, None).map(|opened| opened.summary)
}

/// When this desk last made a backup, and its last restore.
pub fn status(root: &Path) -> BackupStatus {
    read_state(root)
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

fn write_backup(log: &Log, path: &Path) -> Result<BackupMade, String> {
    let snapshot = snapshot::take(log)?;
    let header = archive::Header {
        format: archive::FORMAT.into(),
        format_version: archive::FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        created_at: chrono::Utc::now().timestamp_millis(),
        desk_name: crate::remote::desktop_name(),
        data_dir: absolute(log.root()).display().to_string(),
    };
    let manifest = archive::write(path, &header, &snapshot.sources, snapshot.left_out.clone())?;
    drop(snapshot);
    // Read back whole: a backup that cannot be restored is worse than none.
    let summary = inspect(path)?;
    let size = fs::metadata(path).map_or(0, |meta| meta.len());
    Ok(BackupMade {
        path: path.display().to_string(),
        size: i64::try_from(size).unwrap_or(i64::MAX),
        summary,
        left_out: manifest.left_out,
    })
}

/// Where a restore keeps the backup of the desk as it was before it.
fn safety_path(root: &Path) -> PathBuf {
    absolute(root).join(BACKUPS_DIR).join(format!(
        "Hotline-before-restore-{}.{EXTENSION}",
        chrono::Local::now().format("%Y-%m-%d-%H%M%S")
    ))
}

fn note_restore(root: &Path, done: &RestoreDone) {
    let mut state = read_state(root);
    state.last_restore = Some(done.clone());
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
    let dir = root.join(BACKUPS_DIR);
    let Ok(bytes) = serde_json::to_vec_pretty(state) else {
        return;
    };
    let staged = dir.join(format!("{STATE}.partial"));
    let _ = fs::create_dir_all(&dir)
        .and_then(|()| fs::write(&staged, bytes))
        .and_then(|()| fs::rename(&staged, dir.join(STATE)));
}

/// `path` from the root of the disk: a teammate's folder is written that way,
/// so the data directory it is compared with must be too, whatever folder a
/// command naming it with `--data roomA` was started in.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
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
