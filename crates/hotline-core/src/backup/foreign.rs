//! A file this desk did not make, restored as data and not authority.
//!
//! Anyone with the file may have made or changed it, and the teammate
//! records in it are what say who may use this desk's vault, folders,
//! programs and browsers. So each record is rebuilt from the fields kept for
//! its kind (`kept`), and anything else, a field a later build adds
//! included, stays out: a teammate comes back on Hotline Agent, the one
//! agent whose wall Hotline holds, confined to its own workspace, with no
//! grant; schedules come back ended; inbound sources muted; settings that
//! send work elsewhere or set limits fall to their defaults; any other kind
//! of record is left out.
//!
//! Then every teammate gets a fresh id (`fresh_ids`), so nothing this desk
//! keeps by a teammate's id (its computer and that computer's home, its
//! desk browser's sign-ins, cookie shares) is found by a teammate the file
//! brings; and a cookie card the file says was answered Use counts for
//! nothing (`inert_card`). The desk opens held (`super::hold`): nothing the
//! file brings starts a turn until the person lets it.

use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

/// The fields a teammate keeps; the rest are set here or left out.
const PERSONA: &[&str] = &[
    "kind",
    "id",
    "name",
    "goal",
    "avatar",
    "team",
    "bubble",
    "voice",
    "createdAt",
    "updatedAt",
];
/// A schedule's own words and times; never who made it or what it waits on.
const SCHEDULE: &[&str] = &[
    "kind",
    "id",
    "personaId",
    "when",
    "every",
    "calendar",
    "prompt",
    "quiet",
    "reminder",
    "goal",
    "until",
    "times",
    "without",
    "nextAt",
    "createdAt",
    "lastPost",
];
const INBOUND: &[&str] = &[
    "kind",
    "id",
    "type",
    "name",
    "teammates",
    "maxLevel",
    "rate",
    "createdAt",
];
/// A pause the inbox put on a teammate: it holds, it never starts.
const QUIET_LIMIT: &[&str] = &["kind", "id", "teammate", "held"];
/// Settings that say how the desk looks and what it defaults to. Where web
/// searches go, what may be spent, how often teammates work unasked, and
/// what the desk fetches by itself fall to their defaults.
const SETTINGS: &[&str] = &[
    "personName",
    "accent",
    "theme",
    "teamOrder",
    "teamLead",
    "pinnedTeammates",
    "chapterIdleHours",
    "inboxKeepDays",
    "voice",
    "images",
    "enabledModels",
    "defaultModelId",
    "lastModelId",
    "defaultBackendId",
    "mcpServers",
];
/// What an http tool source keeps: where it is and how it signs in, never a
/// value. A stdio one starts a program and is left out.
const TOOL_SOURCE: &[&str] = &["id", "type", "name", "url", "auth"];

/// One record of a file this desk did not make, rebuilt from what its kind
/// keeps. None when the record is left out.
pub(super) fn kept(event: &Value, root: &Path, now: i64) -> Option<Value> {
    let object = event.as_object()?;
    let pick = |fields: &[&str]| -> Map<String, Value> {
        fields
            .iter()
            .filter_map(|field| {
                object
                    .get(*field)
                    .map(|value| ((*field).to_string(), value.clone()))
            })
            .collect()
    };
    match object.get("kind")?.as_str()? {
        "persona" => {
            let id = object.get("id")?.as_str()?;
            let mut record = pick(PERSONA);
            let own = crate::paths::default_workspace(root, id);
            record.insert("backendId".into(), json!(crate::driver::HOTLINE_BACKEND_ID));
            record.insert("cwd".into(), json!(own.display().to_string()));
            record.insert("reach".into(), json!("workspace"));
            record.insert(
                "mcpPolicy".into(),
                json!({ "mode": "none", "serverIds": [] }),
            );
            record.insert("backgroundWork".into(), json!(false));
            record.insert("sessionCheckpoints".into(), json!([]));
            Some(Value::Object(record))
        }
        // Ended, as a job that has fired its last is, whatever the file says
        // of its end: never due, and never the person's own.
        "schedule" => {
            let mut record = pick(SCHEDULE);
            record.insert("operatorCreated".into(), json!(false));
            record.insert("endedAt".into(), json!(now));
            Some(Value::Object(record))
        }
        "inbound" => {
            let mut record = pick(INBOUND);
            record.insert("muted".into(), json!(true));
            Some(Value::Object(record))
        }
        "quiet_limit" => Some(Value::Object(pick(QUIET_LIMIT))),
        "setting" => {
            let id = object.get("id")?.as_str()?;
            if !SETTINGS.contains(&id) {
                return None;
            }
            let mut record = pick(&["kind", "id", "value"]);
            if id == "mcpServers" {
                let servers: Vec<Value> = object
                    .get("value")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|server| server["type"] == "http")
                    .filter_map(Value::as_object)
                    .map(|server| {
                        Value::Object(
                            TOOL_SOURCE
                                .iter()
                                .filter_map(|field| {
                                    server
                                        .get(*field)
                                        .map(|value| ((*field).to_string(), value.clone()))
                                })
                                .collect(),
                        )
                    })
                    .collect();
                record.insert("value".into(), Value::Array(servers));
            }
            Some(Value::Object(record))
        }
        _ => None,
    }
}

/// A fresh id for each teammate of a file this desk did not make: its old
/// one with a random tail. Adding a tail keeps every id in the same order
/// against any other, so a thread's key, which is its two ids sorted and
/// says which side is which, still reads the same way.
pub(super) fn fresh_ids(ids: &[String]) -> HashMap<String, String> {
    ids.iter()
        .map(|old| {
            let tail = &uuid::Uuid::new_v4().simple().to_string()[..8];
            let new = format!("{old}-{tail}");
            let new = if crate::paths::valid_persona_id(&new) {
                new
            } else {
                uuid::Uuid::new_v4().to_string()
            };
            (old.clone(), new)
        })
        .collect()
}

/// The incoming room under the fresh ids: every stream's records, and each
/// folder or file named by a teammate's id. Files a teammate keeps (in its
/// workspace, its received files) are names and bytes of its own and are
/// not read.
pub(super) fn rename_teammates(
    incoming: &Path,
    ids: &HashMap<String, String>,
    stream_dirs: &[&str],
    named_dirs: &[&str],
) -> io::Result<()> {
    rewrite_file(&incoming.join("room.jsonl"), ids)?;
    for dir in stream_dirs {
        rewrite_tree(&incoming.join(dir), ids)?;
    }
    for dir in named_dirs {
        rename_children(&incoming.join(dir), ids)?;
        // A received file sits under its sender's folder, named by its id.
        if *dir == "received"
            && let Ok(entries) = fs::read_dir(incoming.join(dir))
        {
            for entry in entries.filter_map(Result::ok) {
                if entry.file_type()?.is_dir() {
                    rename_children(&entry.path(), ids)?;
                }
            }
        }
    }
    Ok(())
}

fn rewrite_tree(dir: &Path, ids: &HashMap<String, String>) -> io::Result<()> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            rewrite_tree(&entry.path(), ids)?;
        } else {
            rewrite_file(&entry.path(), ids)?;
        }
    }
    Ok(())
}

/// A stream file, JSON lines or one JSON value, with each id in it renamed
/// and every cookie card made inert. A file that is not JSON is left as it is.
fn rewrite_file(path: &Path, ids: &HashMap<String, String>) -> io::Result<()> {
    let Ok(text) = fs::read_to_string(path) else {
        return Ok(());
    };
    let rewritten = if path.extension().is_some_and(|ext| ext == "jsonl") {
        let mut out = String::with_capacity(text.len());
        for line in text.lines() {
            match serde_json::from_str::<Value>(line) {
                Ok(mut value) => {
                    renamed(&mut value, ids);
                    inert_card(&mut value);
                    out.push_str(&value.to_string());
                }
                Err(_) => out.push_str(line),
            }
            out.push('\n');
        }
        out
    } else {
        match serde_json::from_str::<Value>(&text) {
            Ok(mut value) => {
                renamed(&mut value, ids);
                value.to_string()
            }
            Err(_) => return Ok(()),
        }
    };
    if rewritten != text {
        fs::write(path, rewritten)?;
    }
    Ok(())
}

/// Each folder or file directly in `dir` named by a teammate's id, renamed.
fn rename_children(dir: &Path, ids: &HashMap<String, String>) -> io::Result<()> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(new) = renamed_str(name, ids) {
            fs::rename(entry.path(), dir.join(new))?;
        }
    }
    Ok(())
}

/// Fields that hold someone's own words, never an id: a name or a message
/// that happens to spell one stays as it was written.
const WORDS: &[&str] = &[
    "name", "goal", "text", "body", "prompt", "title", "about", "reason", "summary", "note",
    "excerpt", "reply", "answer",
];

/// Every string in `value`, and every key, with each id in it renamed; what
/// someone wrote (`WORDS`) left as written.
fn renamed(value: &mut Value, ids: &HashMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(new) = renamed_str(text, ids) {
                *text = new;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| renamed(item, ids)),
        Value::Object(object) => {
            let old = std::mem::take(object);
            for (key, mut item) in old {
                if !WORDS.contains(&key.as_str()) {
                    renamed(&mut item, ids);
                }
                let key = renamed_str(&key, ids).unwrap_or(key);
                object.insert(key, item);
            }
        }
        _ => {}
    }
}

/// `text` with each id it is made of renamed: an id names a teammate as a
/// whole word between `~` (a thread's key), `/` (a path, a linked id), `@`,
/// `:` and `.` (a file's name). None when nothing changed.
fn renamed_str(text: &str, ids: &HashMap<String, String>) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String, changed: &mut bool| {
        match ids.get(word.as_str()) {
            Some(new) => {
                out.push_str(new);
                *changed = true;
            }
            None => out.push_str(word),
        }
        word.clear();
    };
    for c in text.chars() {
        if matches!(c, '~' | '/' | '@' | ':' | '.') {
            flush(&mut word, &mut out, &mut changed);
            out.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut out, &mut changed);
    changed.then_some(out)
}

/// A cookie card the file says was answered Use, or was being, counts as a
/// share of this desk's browser (`cookie_lends::lends_of`). From a file not
/// made here it is nobody's answer: it reads as expired.
fn inert_card(value: &mut Value) {
    if value["kind"] == "cookie_offer"
        && matches!(value["status"].as_str(), Some("lent" | "unconfirmed"))
    {
        value["status"] = json!("expired");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_renamed_only_as_a_whole_word() {
        let ids: HashMap<String, String> = [("ada".to_string(), "ada-1".to_string())].into();
        assert_eq!(renamed_str("ada~bob", &ids).as_deref(), Some("ada-1~bob"));
        assert_eq!(
            renamed_str("/x/files/ada/e1/a.png", &ids).as_deref(),
            Some("/x/files/ada-1/e1/a.png")
        );
        assert_eq!(
            renamed_str("ada.jsonl", &ids).as_deref(),
            Some("ada-1.jsonl")
        );
        assert_eq!(
            renamed_str("quiet-limit:ada", &ids).as_deref(),
            Some("quiet-limit:ada-1")
        );
        assert_eq!(renamed_str("adam", &ids), None);
        assert_eq!(renamed_str("canada", &ids), None);
    }

    #[test]
    fn a_fresh_id_keeps_its_place_among_others() {
        let ids: Vec<String> = ["ada", "adb", "bob", "Z9"]
            .iter()
            .map(ToString::to_string)
            .collect();
        let fresh = fresh_ids(&ids);
        for a in &ids {
            assert_ne!(&fresh[a], a);
            assert!(crate::paths::valid_persona_id(&fresh[a]));
            for b in &ids {
                assert_eq!(a.cmp(b), fresh[a].cmp(&fresh[b]), "{a} {b}");
            }
            for other in ["ad", "ada0", "ada~", "desk/ada", "voice-dispatcher"] {
                assert_eq!(
                    a.as_str().cmp(other),
                    fresh[a].as_str().cmp(other),
                    "{a} {other}"
                );
            }
        }
    }
}
