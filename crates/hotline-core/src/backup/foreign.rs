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
/// which models and image models run on this desk's keys (the chapter note's
/// among them) fall to their defaults; whether the desk fetches link
/// previews and models.dev by itself stays as this desk had it
/// (`restore::merge_desk_records`).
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
        // Its id names its teammate, so it is made again from the one it holds.
        "quiet_limit" => {
            let mut record = pick(QUIET_LIMIT);
            let teammate = object.get("teammate")?.as_str()?;
            record.insert("id".into(), json!(format!("quiet-limit:{teammate}")));
            Some(Value::Object(record))
        }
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

/// The room stream of a file not made here as this desk will open it: each
/// record as `kept` rebuilds it. Run after the fresh ids are in, so nothing
/// rewrites what `kept` sets.
pub(super) fn kept_room(text: &str, root: &Path, now: i64) -> String {
    let mut out = String::new();
    for event in crate::log::parse_lines(text) {
        if let Some(kept) = kept(&event, root, now) {
            out.push_str(&kept.to_string());
            out.push('\n');
        }
    }
    out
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
/// folder or file named by a teammate's id. Only where an id is written is it
/// renamed: a whole string, or a side of a thread's key (`renamed_id`); never
/// an object's key, a path, or what someone wrote. Files a teammate keeps (in
/// its workspace, its received files) are names and bytes of its own and are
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
/// and every cookie card made inert. Lines are read exactly as the log reads
/// them (`log::parse_lines`: trimmed, and a line that does not parse is no
/// event), and a line the log would not read is dropped, so nothing passes
/// here unread that the desk would read later. A single JSON value that does
/// not parse is left as it is.
fn rewrite_file(path: &Path, ids: &HashMap<String, String>) -> io::Result<()> {
    let Ok(text) = fs::read_to_string(path) else {
        return Ok(());
    };
    // Without case: on a Mac's disk `s1.JSONL` is the stream `s1.jsonl`.
    let lines = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"));
    let rewritten = if lines {
        let mut out = String::with_capacity(text.len());
        for mut value in crate::log::parse_lines(&text) {
            if !usable_item(&value) {
                continue;
            }
            inert_card(&mut value);
            renamed(&mut value, ids);
            out.push_str(&value.to_string());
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
        let (stem, extension) = match name.rsplit_once('.') {
            Some((stem, extension))
                if extension.eq_ignore_ascii_case("jsonl")
                    || extension.eq_ignore_ascii_case("json") =>
            {
                (stem, format!(".{extension}"))
            }
            _ => (name, String::new()),
        };
        if let Some(new) = renamed_id(stem, ids) {
            fs::rename(entry.path(), dir.join(format!("{new}{extension}")))?;
        }
    }
    Ok(())
}

/// Fields that hold someone's own words, never an id, and a record's kind:
/// a name, a message or a kind that happens to spell an id stays as written.
const WORDS: &[&str] = &[
    "kind", "name", "goal", "text", "body", "prompt", "title", "about", "reason", "summary",
    "note", "excerpt", "reply", "answer",
];

/// Every string in `value` that is an id (`renamed_id`) renamed; an object's
/// keys never, and what someone wrote (`WORDS`) left as written.
fn renamed(value: &mut Value, ids: &HashMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(new) = renamed_id(text, ids) {
                *text = new;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| renamed(item, ids)),
        Value::Object(object) => {
            for (key, item) in object.iter_mut() {
                if !WORDS.contains(&key.as_str()) {
                    renamed(item, ids);
                }
            }
        }
        _ => {}
    }
}

/// `text` renamed when it is a teammate's id, or a thread's key (`a~b`) with
/// one on either side. None otherwise: a word inside other words, a path,
/// a key of an object are never an id here.
fn renamed_id(text: &str, ids: &HashMap<String, String>) -> Option<String> {
    if let Some(new) = ids.get(text) {
        return Some(new.clone());
    }
    let (a, b) = text.split_once('~')?;
    if b.contains('~') || !(ids.contains_key(a) || ids.contains_key(b)) {
        return None;
    }
    let side = |part: &str| ids.get(part).map_or_else(|| part.to_string(), Clone::clone);
    Some(format!("{}~{}", side(a), side(b)))
}

/// A cookie card the file says was answered Use, or was being, counts as a
/// share of this desk's browser (`cookie_lends::lends_of`). From a file not
/// made here it is nobody's answer: it reads as expired.
///
/// A sign-in card's `keptUntil` is when the desk lets go of a secret it saved
/// for that card (`cookie_asks::forget_unsaved_logins`): from a file not made
/// here it would name one of this desk's secrets to delete, so it goes.
///
/// A line the person wrote loses its attachments: each is a whole path the
/// file chose, and the person's Retry on a failed turn hands them to the
/// driver again (`prompt::retry`), which opens them with this desk's reach.
/// None is kept, not even one that names a file inside the room: a path is
/// the file's word wherever it points.
fn inert_card(value: &mut Value) {
    if value["kind"] == "user"
        && let Some(object) = value.as_object_mut()
    {
        object.remove("attachments");
    }
    if value["kind"] == "cookie_offer"
        && matches!(value["status"].as_str(), Some("lent" | "unconfirmed"))
    {
        value["status"] = json!("expired");
    }
    if value["kind"] == "cookie_ask"
        && let Some(object) = value.as_object_mut()
    {
        object.remove("keptUntil");
    }
}

/// An inbox item whose id could not name a folder of its own, or whose files
/// are not each one plain name, is left out: the desk holds an item's files
/// under its id (`files_between::held_dir`), and that is checked there too.
fn usable_item(value: &Value) -> bool {
    if value["kind"] != "inbox_item" {
        return true;
    }
    let id_ok = value["id"]
        .as_str()
        .is_some_and(crate::paths::valid_persona_id);
    let names_ok = value["files"].as_array().is_none_or(|files| {
        files.iter().all(|file| {
            file.as_str()
                .is_some_and(crate::session::files_between::plain_name)
        })
    });
    id_ok && names_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_renamed_only_where_an_id_is_written() {
        let ids: HashMap<String, String> = [("ada".to_string(), "ada-1".to_string())].into();
        assert_eq!(renamed_id("ada", &ids).as_deref(), Some("ada-1"));
        assert_eq!(renamed_id("ada~bob", &ids).as_deref(), Some("ada-1~bob"));
        assert_eq!(renamed_id("bob~ada", &ids).as_deref(), Some("bob~ada-1"));
        assert_eq!(renamed_id("bob~cat", &ids), None);
        assert_eq!(renamed_id("ada~bob~ada", &ids), None);
        assert_eq!(renamed_id("/x/files/ada/e1/a.png", &ids), None);
        assert_eq!(renamed_id("quiet-limit:ada", &ids), None);
        assert_eq!(renamed_id("adam", &ids), None);
        let mut value =
            json!({"ada": "ada", "name": "ada", "to": ["ada", "x"], "thread": {"key": "ada~bob"}});
        renamed(&mut value, &ids);
        assert_eq!(
            value,
            json!({"ada": "ada-1", "name": "ada", "to": ["ada-1", "x"], "thread": {"key": "ada-1~bob"}}),
            "a key stays, and so does a name"
        );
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
