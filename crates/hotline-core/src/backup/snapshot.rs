//! What of a room goes into a backup, read as one moment.
//!
//! The streams are copied while the log holds every writer still, into a
//! private folder beside them, so a turn running meanwhile lands wholly
//! before the copy or wholly after it and no stream is torn or ahead of
//! another. The room stream in that copy is then rewritten as its fold,
//! without what belongs to this desk alone. Sent and received files, faces,
//! skills and default workspaces are read where they are, each file once.

use super::archive::{Source, check_path};
use super::{DESK_KINDS, FILE_DIRS, ROOT_FILES, STREAM_DIRS};
use crate::log::Log;
use serde_json::{Value, json};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// How many things left out are named; the rest are counted.
const LEFT_OUT_NAMED: usize = 200;

/// A room's files, ready to be written: the copied streams live as long as
/// this does.
pub(super) struct Snapshot {
    _streams: TempDir,
    pub sources: Vec<Source>,
    pub left_out: Vec<String>,
}

pub(super) fn take(log: &Log) -> Result<Snapshot, String> {
    let root = log.root().to_path_buf();
    let streams = tempfile::Builder::new()
        .prefix(".backup-")
        .tempdir_in(&root)
        .map_err(|error| format!("{} cannot be written: {error}", root.display()))?;
    let copy = streams.path().to_path_buf();
    log.hold_still(|root| -> io::Result<()> {
        for name in ROOT_FILES {
            copy_file(&root.join(name), &copy.join(name))?;
        }
        for dir in STREAM_DIRS {
            copy_tree(&root.join(dir), &copy.join(dir))?;
        }
        Ok(())
    })
    .map_err(|error| format!("The conversations could not be copied: {error}"))?;
    let room = copy.join("room.jsonl");
    if room.exists() {
        let text = fs::read_to_string(&room)
            .map_err(|error| format!("The room stream could not be read: {error}"))?;
        fs::write(&room, carried_room(&text))
            .map_err(|error| format!("The room stream could not be copied: {error}"))?;
    }

    let mut walk = Walk::default();
    for name in ROOT_FILES {
        walk.file(&copy.join(name), (*name).to_string());
    }
    for dir in STREAM_DIRS {
        walk.dir(&copy.join(dir), dir);
    }
    for dir in FILE_DIRS {
        walk.dir(&root.join(dir), dir);
    }
    walk.sources.sort_by(|a, b| a.path.cmp(&b.path));
    if walk.left_out > LEFT_OUT_NAMED {
        walk.named
            .push(format!("and {} more", walk.left_out - LEFT_OUT_NAMED));
    }
    Ok(Snapshot {
        _streams: streams,
        sources: walk.sources,
        left_out: walk.named,
    })
}

/// The room stream as a backup carries it: each record's latest line, no
/// tombstones, nothing of this desk's own (`DESK_KINDS`), and tool sources
/// with no launch values, which belong in the vault and are only here while
/// a migration waits.
pub(super) fn carried_room(text: &str) -> String {
    let mut out = String::new();
    for mut event in crate::log::fold(crate::log::parse_lines(text)) {
        if event["deleted"] == true || desk_record(&event) {
            continue;
        }
        if event["kind"] == "setting" && event["id"] == "mcpServers" {
            event["value"] = without_launch_values(&event["value"]);
        }
        out.push_str(&event.to_string());
        out.push('\n');
    }
    out
}

pub(super) fn desk_record(event: &Value) -> bool {
    event["kind"]
        .as_str()
        .is_some_and(|kind| DESK_KINDS.contains(&kind))
}

/// Tool sources as the room keeps them, with launch arguments and
/// environment values dropped: a vault reference stays, and names a value
/// only this desk's vault holds.
fn without_launch_values(servers: &Value) -> Value {
    let servers: Vec<Value> = crate::mcp::normalize_servers(servers)
        .into_iter()
        .map(|mut server| {
            if let Some(object) = server.as_object_mut()
                && object.get("type").and_then(Value::as_str) == Some("stdio")
            {
                object.insert("args".into(), json!([]));
                object.remove("env");
            }
            server
        })
        .collect();
    Value::Array(servers)
}

/// A regular file, copied; a missing one is nothing to copy.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    match fs::symlink_metadata(from) {
        Ok(meta) if meta.is_file() => fs::copy(from, to).map(|_| ()),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Every regular file under `from`, copied to the same place under `to`.
/// Links are not followed: nothing the log writes is one.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(from) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    fs::create_dir_all(to)?;
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Walk {
    sources: Vec<Source>,
    named: Vec<String>,
    left_out: usize,
}

impl Walk {
    fn leave_out(&mut self, path: &str, why: &str) {
        self.left_out += 1;
        if self.named.len() < LEFT_OUT_NAMED {
            self.named.push(format!("{path} ({why})"));
        }
    }

    fn file(&mut self, from: &Path, path: String) {
        match fs::symlink_metadata(from) {
            Ok(meta) if meta.is_file() => self.sources.push(Source {
                path,
                from: from.to_path_buf(),
                exec: executable(&meta),
            }),
            Ok(_) => self.leave_out(&path, "not a plain file"),
            Err(_) => {}
        }
    }

    fn dir(&mut self, from: &Path, path: &str) {
        let Ok(entries) = fs::read_dir(from) else {
            return;
        };
        let mut entries: Vec<(PathBuf, String)> = entries
            .filter_map(Result::ok)
            .map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                (entry.path(), name)
            })
            .collect();
        entries.sort_by(|a, b| a.1.cmp(&b.1));
        for (from, name) in entries {
            let inner = format!("{path}/{name}");
            if from.file_name().and_then(|name| name.to_str()).is_none() {
                self.leave_out(&inner, "its name is not text");
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&from) else {
                continue;
            };
            if meta.is_dir() {
                self.dir(&from, &inner);
            } else if !meta.is_file() {
                self.leave_out(&inner, "a link or a device, not a file");
            } else if check_path(&inner).is_err() {
                self.leave_out(&inner, "a name another system cannot hold");
            } else {
                self.sources.push(Source {
                    path: inner,
                    from,
                    exec: executable(&meta),
                });
            }
        }
    }
}

#[cfg(unix)]
fn executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o100 != 0
}

#[cfg(not(unix))]
fn executable(_meta: &fs::Metadata) -> bool {
    false
}
