//! Membership lives with the desk. A window may open many Spaces, but neither
//! opening a desk nor discovering a neighbour joins their teams.
use crate::linked::plain;
pub use hotline_contract::Space;
use hotline_store::log::{Log, StreamId};
use serde_json::{Value, json};
use std::sync::{Mutex, PoisonError};
use uuid::Uuid;

const KIND: &str = "desk_space";
const INVALID: &str = "This Space has an invalid name or ID.";
// Two new links may finish at once. Only the first can choose this desk's Space.
static WRITE: Mutex<()> = Mutex::new(());

fn validate(space: &Space) -> Result<(), String> {
    let id = Uuid::parse_str(&space.id).map_err(|_| INVALID)?;
    if id.get_version_num() != 4
        || id.get_variant() != uuid::Variant::RFC4122
        || id.to_string() != space.id
        || space.name.is_empty()
        || plain(&space.name, 48) != space.name
    {
        return Err(INVALID.into());
    }
    Ok(())
}

pub(crate) fn read(events: &[Value]) -> Result<Option<Space>, String> {
    let Some(event) = events.iter().find(|e| e["id"] == KIND) else {
        return Ok(None);
    };
    // Room records fold by ID. A different kind at this reserved ID may
    // have displaced a membership; it is not evidence of an ungrouped desk.
    if event["kind"] != KIND {
        return Err(INVALID.into());
    }
    if event["deleted"] == true {
        return Ok(None);
    }
    let space = serde_json::from_value(event["space"].clone()).map_err(|_| INVALID)?;
    validate(&space)?;
    Ok(Some(space))
}

pub fn current(log: &Log) -> Option<Space> {
    log.read(&StreamId::Room, read).ok().flatten()
}

// Never treat an unreadable membership as permission to join another Space.
pub fn stored(log: &Log) -> Result<Option<Space>, String> {
    read(
        &log.try_load_strict(&StreamId::Room)
            .map_err(|e| e.to_string())?,
    )
}

/// Keep a consented Space fixed until the device grant is committed. Never
/// call back into links or acquire the Remote state while holding this guard.
pub fn hold_membership(log: &Log, id: &str) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    let guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    if stored(log)?.is_none_or(|space| space.id != id) {
        return Err("The Space changed. Start pairing again.".into());
    }
    Ok(guard)
}

fn save(log: &Log, space: &Space) -> Result<(), String> {
    validate(space)?;
    let event = json!({"id": KIND, "kind": KIND, "space": space, "ts": chrono::Utc::now().timestamp_millis()});
    log.append(&StreamId::Room, &event)
        .map_err(|e| e.to_string())?;
    log.sync(&StreamId::Room).map_err(|e| e.to_string())
}

/// Only the confirmed link exchange may adopt a peer's identity. Reconnecting
/// cannot rename this desk's Space, even if the peer has an older label.
pub fn join(log: &Log, space: &Space) -> Result<(), String> {
    validate(space)?;
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    match stored(log)? {
        Some(previous) if previous.id != space.id => {
            Err("These desks belong to different Spaces.".into())
        }
        Some(_) => Ok(()),
        None => save(log, space),
    }
}

/// Lock in the same order as choose_space. Even an unconfirmed or malformed
/// link must be removed before this desk can join a different team.
pub fn leave(log: &Log, id: &str) -> Result<(), String> {
    let _links = crate::linked::records_held();
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let events = log
        .try_load_strict(&StreamId::Room)
        .map_err(|e| e.to_string())?;
    if read(&events)?.is_none_or(|space| space.id != id) {
        return Err("This desk’s Space changed. Check it again.".into());
    }
    if events
        .iter()
        .any(|event| event["kind"] == crate::linked::KIND && event["deleted"] != true)
    {
        return Err("Unlink all desks before leaving this Space.".into());
    }
    crate::members::forget(log, &events, id)?;
    let event = json!({"id": KIND, "kind": KIND, "deleted": true, "ts": chrono::Utc::now().timestamp_millis()});
    log.append(&StreamId::Room, &event)
        .map_err(|e| e.to_string())?;
    log.sync(&StreamId::Room).map_err(|e| e.to_string())
}

pub(crate) fn personal() -> Space {
    Space {
        id: Uuid::new_v4().to_string(),
        name: "Personal".into(),
    }
}

pub fn ensure(log: &Log) -> Result<Space, String> {
    set_name(log, None)
}

pub fn rename(log: &Log, name: &str) -> Result<Space, String> {
    let name = name.trim();
    if name.is_empty() || plain(name, 48) != name {
        return Err("Use a Space name of 1 to 48 characters, with single spaces.".into());
    }
    set_name(log, Some(name))
}

fn set_name(log: &Log, name: Option<&str>) -> Result<Space, String> {
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut space = if let Some(space) = stored(log)? {
        if name.is_none_or(|n| n == space.name) {
            return Ok(space);
        }
        space
    } else {
        personal()
    };
    if let Some(name) = name {
        name.clone_into(&mut space.name);
    }
    save(log, &space)?;
    Ok(space)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_not_membership_and_a_reconnect_cannot_rename_or_move_a_desk() {
        let root = tempfile::tempdir().unwrap();
        let studio = Log::open(root.path().join("studio"));
        let mini = Log::open(root.path().join("mini"));
        let work = Log::open(root.path().join("work"));
        assert!(current(&mini).is_none());
        let first = ensure(&studio).unwrap();
        let other = rename(&work, &first.name).unwrap();
        assert_ne!(other.id, first.id);
        join(&mini, &first).unwrap();
        let renamed = rename(&mini, " Home ").unwrap();
        assert_eq!(renamed.id, first.id);
        assert_eq!(renamed.name, "Home");
        join(&mini, &first).unwrap();
        assert!(join(&mini, &other).is_err());
        assert_eq!(current(&Log::open(root.path().join("mini"))), Some(renamed));
    }

    #[test]
    fn an_invalid_space_cannot_claim_a_private_desk() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        let mut space = Space {
            id: "Personal".into(),
            name: "Home".into(),
        };
        assert!(join(&log, &space).is_err());
        space.id = Uuid::new_v4().to_string();
        for name in ["", "A\nB", "\u{202e}Work", &"w".repeat(49)] {
            space.name = name.into();
            assert!(join(&log, &space).is_err());
            assert!(rename(&log, name).is_err());
        }
        assert!(current(&log).is_none());
        log.append(
            &StreamId::Room,
            &json!({"id":KIND,"kind":KIND,"space":null}),
        )
        .unwrap();
        assert!(ensure(&log).is_err());
    }
}
