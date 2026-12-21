//! What of a room goes into a backup, read as one moment.
//!
//! The streams are copied while the log holds every writer still, into a
//! private folder beside them, so a turn running meanwhile lands wholly
//! before the copy or wholly after it and no stream is torn or ahead of
//! another. The room stream in that copy is then rewritten as its fold,
//! without what belongs to this desk alone. Sent and received files, faces,
//! skills and default workspaces are read where they are, each file once.

use super::archive::{Source, check_path};
use super::{DESK_ID_PREFIXES, DESK_KINDS, FILE_DIRS, ROOT_FILES, STREAM_DIRS};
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
    /// What was left out, the things that could not be read first.
    pub left_out: Vec<String>,
    /// What was there but could not be read, every one: a folder that cannot
    /// be listed, an entry or its details that cannot be read. Unlike
    /// something absent, it is in the room and not in the backup.
    pub unreadable: Vec<String>,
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
    // Every backup holds a room stream, empty for a desk that has never
    // written one, so a file without one is never a backup.
    let room = copy.join("room.jsonl");
    let text = match fs::read_to_string(&room) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("The room stream could not be read: {error}")),
    };
    fs::write(&room, carried_room(&text))
        .map_err(|error| format!("The room stream could not be copied: {error}"))?;

    let mut walk = Walk::default();
    for name in ROOT_FILES {
        walk.file(&copy.join(name), (*name).to_string());
    }
    walk.base.clone_from(&copy);
    for dir in STREAM_DIRS {
        walk.dir(&copy.join(dir), dir);
    }
    walk.base.clone_from(&root);
    for dir in FILE_DIRS {
        walk.dir(&root.join(dir), dir);
    }
    walk.sources.sort_by(|a, b| a.path.cmp(&b.path));
    let sources = std::mem::take(&mut walk.sources);
    let unreadable = walk.unreadable.clone();
    Ok(Snapshot {
        _streams: streams,
        sources,
        left_out: walk.named_all(),
        unreadable,
    })
}

/// The room stream as a backup carries it: each record's latest line, only signed-move
/// tombstones, nothing of this desk's own (`DESK_KINDS`), and tool sources
/// with no launch values, which belong in the vault and are only here while
/// a migration waits.
pub(super) fn carried_room(text: &str) -> String {
    let mut out = String::new();
    for mut event in crate::log::fold(crate::log::parse_lines(text)) {
        if event["deleted"] == true {
            // A post-retirement backup needs the fences as well as its
            // receipt. Keep no other fields, even on an edited input.
            if matches!(event["kind"].as_str(), Some("persona" | "schedule"))
                && event["homeMove"].as_str().is_some_and(crate::hands::uuid)
                && event["id"].is_string()
            {
                out.push_str(
                    &serde_json::json!({"kind":event["kind"],"id":event["id"],
                    "homeMove":event["homeMove"],"deleted":true})
                    .to_string(),
                );
                out.push('\n');
            }
            continue;
        }
        if desk_record(&event) {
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
    // The room folds on id. An archive cannot replace membership by changing the kind.
    // A linked Always belongs to the link, not the archive. Consent looks
    // up the direction by record id, even if the fields disagree.
    let linked_grant = event["kind"] == "collaboration_informed"
        && ["id", "from", "to"]
            .iter()
            .any(|key| event[*key].as_str().is_some_and(|id| id.contains('/')));
    linked_grant
        || event["id"] == "desk_space"
        || event["id"]
            .as_str()
            .is_some_and(|id| DESK_ID_PREFIXES.iter().any(|prefix| id.starts_with(prefix)))
        || event["kind"]
            .as_str()
            .is_some_and(|kind| DESK_KINDS.contains(&kind))
}

/// Tool sources as the room keeps them, with launch arguments and
/// environment values dropped: a vault reference stays, and names a value
/// only this desk's vault holds. A URL from before keys were kept out of one
/// loses its user, its query and its fragment, where such a key was put.
fn without_launch_values(servers: &Value) -> Value {
    let servers: Vec<Value> = crate::mcp::normalize_servers(servers)
        .into_iter()
        .map(|mut server| {
            if let Some(object) = server.as_object_mut() {
                match object.get("type").and_then(Value::as_str) {
                    Some("stdio") => {
                        object.insert("args".into(), json!([]));
                        object.remove("env");
                    }
                    Some("http") => {
                        let url = object.get("url").and_then(Value::as_str).unwrap_or("");
                        object.insert("url".into(), json!(without_key(url)));
                    }
                    _ => {}
                }
            }
            server
        })
        .collect();
    Value::Array(servers)
}

/// A tool source's URL with no user, password, query or fragment; one that
/// does not read as a URL is nothing.
fn without_key(raw: &str) -> String {
    let Ok(mut url) = url::Url::parse(raw) else {
        return String::new();
    };
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    url.to_string()
}

/// What of the room at `root` a backup of it could not carry, as a backup
/// names it: a restore over this room loses these, since the backup made
/// before it cannot hold them. What cannot be read is named first, and a
/// restore is refused while there is any (`write_backup`).
pub(super) fn lost_here(root: &Path) -> Vec<String> {
    let mut walk = Walk {
        base: root.to_path_buf(),
        ..Walk::default()
    };
    for dir in FILE_DIRS {
        walk.dir(&root.join(dir), dir);
    }
    walk.named_all()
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
    /// The folder the paths being walked are read beneath.
    base: PathBuf,
    sources: Vec<Source>,
    named: Vec<String>,
    left_out: usize,
    unreadable: Vec<String>,
}

impl Walk {
    /// What was left out, the first [`LEFT_OUT_NAMED`] by name, what could
    /// not be read before the rest.
    fn named_all(self) -> Vec<String> {
        let total = self.unreadable.len() + self.left_out;
        let mut named: Vec<String> = self
            .unreadable
            .into_iter()
            .chain(self.named)
            .take(LEFT_OUT_NAMED)
            .collect();
        if total > named.len() {
            named.push(format!("and {} more", total - named.len()));
        }
        named
    }

    /// Something that is there and could not be read: never passed over as
    /// if it were not.
    fn cannot_read(&mut self, path: &str, error: &io::Error) {
        self.unreadable
            .push(format!("{path} (cannot be read: {error})"));
    }

    fn leave_out(&mut self, path: &str, why: &str) {
        self.left_out += 1;
        if self.named.len() < LEFT_OUT_NAMED {
            self.named.push(format!("{path} ({why})"));
        }
    }

    fn file(&mut self, from: &Path, path: String) {
        match fs::symlink_metadata(from) {
            Ok(meta) if meta.is_file() => self.sources.push(Source {
                base: from.parent().map_or_else(PathBuf::new, Path::to_path_buf),
                path,
                exec: executable(&meta),
                size: meta.len(),
            }),
            Ok(_) => self.leave_out(&path, "not a plain file"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => self.cannot_read(&path, &error),
        }
    }

    fn dir(&mut self, from: &Path, path: &str) {
        let entries = match fs::read_dir(from) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(_) if fs::symlink_metadata(from).is_ok_and(|meta| !meta.is_dir()) => {
                self.leave_out(path, "not a folder");
                return;
            }
            Err(error) => {
                self.cannot_read(path, &error);
                return;
            }
        };
        let mut listed = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    listed.push((entry.path(), name));
                }
                Err(error) => self.cannot_read(&format!("{path}/…"), &error),
            }
        }
        let mut entries = listed;
        entries.sort_by(|a, b| a.1.cmp(&b.1));
        for (from, name) in entries {
            let inner = format!("{path}/{name}");
            if from.file_name().and_then(|name| name.to_str()).is_none() {
                self.leave_out(&inner, "its name is not text");
                continue;
            }
            let meta = match fs::symlink_metadata(&from) {
                Ok(meta) => meta,
                // Gone since it was listed: nothing to carry.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    self.cannot_read(&inner, &error);
                    continue;
                }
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
                    base: self.base.clone(),
                    exec: executable(&meta),
                    size: meta.len(),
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
