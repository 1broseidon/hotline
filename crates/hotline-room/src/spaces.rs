//! Membership lives with the desk. A window may open many Spaces, but neither
//! opening a desk nor discovering a neighbour joins their teams.
use crate::linked::plain;
pub use hotline_contract::Space;
use hotline_store::log::{Log, StreamId};
use serde_json::{Value, json};
use std::sync::{Mutex, PoisonError};
use uuid::Uuid;

const KIND: &str = "desk_space";
/// How a desk that ran before Spaces came by its own.
const UPGRADE: &str = "upgrade";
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
    persist(log, Some(space), "chosen")
}

fn persist(log: &Log, space: Option<&Space>, source: &str) -> Result<(), String> {
    if let Some(space) = space {
        validate(space)?;
    }
    let event = json!({"id": KIND, "kind": KIND, "space": space, "source": source,
        "deleted": space.is_none(), "ts": chrono::Utc::now().timestamp_millis()});
    log.append(&StreamId::Room, &event)
        .map_err(|e| e.to_string())?;
    log.sync(&StreamId::Room).map_err(|e| e.to_string())
}

fn events(log: &Log) -> Result<Vec<Value>, String> {
    log.try_load_strict(&StreamId::Room)
        .map_err(|e| e.to_string())
}

fn source(events: &[Value]) -> Option<&str> {
    events.iter().find(|event| event["id"] == KIND)?["source"].as_str()
}

/// Only a first install starts Personal. A desk that explicitly left or
/// was already waiting to join must stay available for admission.
///
/// A server that ran before Spaces and never held one is marked `upgrade`,
/// which lets an owner paired back then bring it into their Space, once
/// ([`may_move`]). A desk that has held a Space keeps its record, deleted
/// when it left, so no data folder is marked so twice.
pub fn bootstrap(log: &Log, server: bool, installed: bool, name: &str) -> Result<(), String> {
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let room = events(log)?;
    if read(&room)?.is_some() {
        return Ok(());
    }
    if !server {
        if source(&room) == Some("waiting") {
            return Ok(());
        }
        if !installed && !crate::room::has_had_a_teammate(&room) {
            return persist(log, Some(&personal()), "chosen");
        }
    }
    let mut space = personal();
    let label = plain(name, 48);
    if !label.is_empty() {
        space.name = label;
    }
    let never = !room.iter().any(|event| event["id"] == KIND);
    let updated = !server || (installed && never);
    persist(log, Some(&space), if updated { UPGRADE } else { "server" })
}

/// Starting is a compare-and-set. If a link won the race it must not be
/// renamed by a stale name form. Acknowledgement pins the upgrade too.
pub fn setup(log: &Log, name: Option<&str>, ack: Option<&str>) -> Result<Value, String> {
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let room = events(log)?;
    let mut space = read(&room)?;
    let mut upgraded = source(&room) == Some(UPGRADE);
    match (name, ack) {
        (None, None) => (),
        (Some(name), None) if space.is_none() => {
            let mut new = personal();
            typed_name(name)?.clone_into(&mut new.name);
            save(log, &new)?;
            space = Some(new);
        }
        (None, Some(id)) if upgraded && space.as_ref().is_some_and(|s| s.id == id) => {
            persist(log, space.as_ref(), "chosen")?;
            upgraded = false;
        }
        _ => return Err("This desk’s Space changed. Check it again.".into()),
    }
    Ok(json!({"space": space, "upgraded": upgraded}))
}

fn unused_server(room: &[Value]) -> bool {
    source(room) == Some("server")
        && !crate::room::has_had_a_teammate(room)
        && !room.iter().any(|e| {
            matches!(
                e["kind"].as_str(),
                Some(crate::linked::KIND | crate::members::KIND | crate::members::ROOT_KIND)
            )
        })
}

pub fn server_starter(log: &Log) -> bool {
    log.read(&StreamId::Room, unused_server)
}

/// Whether this desk holds a Space with no pinned root and no external links
/// (a solo Space whose root should be signed immediately on boot or setup).
pub fn unrooted_solo(log: &Log) -> Result<bool, String> {
    let room = events(log)?;
    let Some(space) = read(&room)? else {
        return Ok(false);
    };
    let pin = format!("{}:{}", crate::members::ROOT_KIND, space.id);
    let pinned = room.iter().any(|e| {
        e["id"] == pin.as_str() && e["kind"] == crate::members::ROOT_KIND && e["deleted"] != true
    });
    if pinned {
        return Ok(false);
    }
    let has_links = room
        .iter()
        .any(|e| e["kind"] == crate::linked::KIND && e["deleted"] != true);
    Ok(!has_links)
}

/// Only a paired desktop can ask an unused server to give up the Space
/// assigned at first boot. A real link still goes through the sealed
/// exchange. Never delete records or bypass either desk's ID comparison.
pub fn release_starter(log: &Log, id: &str) -> Result<(), String> {
    // Same order as admission: membership writer before links and Space.
    let _members = crate::members::hold_updates();
    let _links = crate::linked::records_held();
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let room = events(log)?;
    if !unused_server(&room) || read(&room)?.is_none_or(|s| s.id != id) {
        return Err("This server’s Space changed or is already in use.".into());
    }
    persist(log, None, "waiting")
}

/// Whether nothing but this desk is in its Space, by its records alone: no
/// other desk or device was ever admitted to it, and no link is bound to it
/// or on its way to be. A link from before Spaces counts for nothing, as
/// does one this desk is about to move over. In no Space, it is alone.
fn alone(room: &[Value], space: Option<&Space>) -> bool {
    let admitted: std::collections::BTreeSet<&str> = room
        .iter()
        .filter(|event| {
            event["kind"] == crate::members::KIND
                && event["deleted"] != true
                && space.is_some_and(|space| event["record"]["space"] == space.id)
                && matches!(event["record"]["type"].as_str(), Some("desk" | "device"))
        })
        .filter_map(|event| event["record"]["subject"]["key"].as_str())
        .collect();
    admitted.len() <= 1
        && !room.iter().any(|event| {
            event["kind"] == crate::linked::KIND
                && event["deleted"] != true
                && !event["space"].is_null()
                && event["space"].get("moving").is_none()
        })
}

/// Whether this desk may go into an owner's Space: from none, or from its
/// own while nothing else is in it. On a server, where nobody is there to be
/// asked, its own is only the one an update from before Spaces gave it.
pub fn may_move(log: &Log, server: bool) -> Result<bool, String> {
    let room = events(log)?;
    let space = read(&room)?;
    // `waiting` beside a Space is one a desk in none moved to and was never
    // taken into ([`move_into`]): that ask holds it from no other owner.
    let given = !server || space.is_none() || matches!(source(&room), Some(UPGRADE | "waiting"));
    Ok(given && alone(&room, space.as_ref()))
}

/// Trades this desk's own Space `from` for `into`, still under what
/// [`may_move`] asked. The records of the old one go first: a crash between
/// leaves this desk in its own Space with no list, and still on its way.
///
/// Called with the link's record held, so with the members' writer first
/// (`crate::members::Admission`).
pub(crate) fn move_into(
    admission: &crate::members::Admission<'_>,
    from: Option<&str>,
    into: &Space,
) -> Result<(), String> {
    validate(into)?;
    let log = admission.log();
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let room = events(log)?;
    let space = read(&room)?;
    if space.as_ref().map(|space| space.id.as_str()) != from || !alone(&room, space.as_ref()) {
        return Err("This desk’s Space changed. Check it again.".into());
    }
    // How this desk came by its Space is kept until it is in the other's
    // list ([`moved`]): where that desktop never finishes, another may ask.
    let kept = source(&room).unwrap_or("chosen").to_string();
    if let Some(from) = from {
        crate::members::forget(admission, &room, from)?;
    }
    persist(log, Some(into), &kept)
}

/// This desk is in the list of the Space it moved to: nothing moves it again.
pub fn moved(log: &Log, space: &Space) -> Result<(), String> {
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    match stored(log)? {
        Some(here) if here.id == space.id => save(log, &here),
        _ => Err("This desk’s Space changed. Check it again.".into()),
    }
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

/// Take the writer first as in release_starter. Even an unconfirmed or malformed
/// link must be removed before this desk can join a different team.
pub fn leave(log: &Log, id: &str) -> Result<(), String> {
    let admission = crate::members::hold_admission(log);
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
    crate::members::forget(&admission, &events, id)?;
    persist(log, None, "waiting")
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
    set_name(log, Some(typed_name(name)?))
}

/// The Space's name as its list holds it, taken by a desk of that Space.
/// It keeps how the desk came by its Space, so a desk still asked to
/// confirm the Space it was upgraded into is still asked.
pub fn adopt_name(log: &Log, id: &str, name: &str) -> Result<(), String> {
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let room = events(log)?;
    let Some(mut space) = read(&room)? else {
        return Ok(());
    };
    if space.id != id || space.name == name {
        return Ok(());
    }
    name.clone_into(&mut space.name);
    let kept = source(&room).unwrap_or("chosen").to_string();
    persist(log, Some(&space), &kept)
}

/// A Space's name as the person typed it, trimmed, or what to type instead.
pub fn typed_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || plain(name, 48) != name {
        return Err("Use a Space name of 1 to 48 characters, with single spaces.".into());
    }
    Ok(name)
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
    fn first_run_keeps_personal_across_restarts_and_respects_leaving() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        bootstrap(&log, false, false, "Studio").unwrap();
        bootstrap(&log, false, true, "Studio").unwrap();
        let chosen = setup(&log, None, None).unwrap();
        assert_eq!(chosen["space"]["name"], "Personal");
        assert_eq!(chosen["upgraded"], false);
        assert!(unrooted_solo(&log).unwrap());
        assert!(setup(&log, Some("Late"), None).is_err());
        leave(&log, chosen["space"]["id"].as_str().unwrap()).unwrap();
        bootstrap(&log, false, true, "Studio").unwrap();
        join(&log, &personal()).unwrap();
        assert!(setup(&log, Some("Late"), None).is_err());
        assert_eq!(stored(&log).unwrap().unwrap().name, "Personal");
    }

    #[test]
    fn starting_a_space_checks_its_name_as_renaming_does() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        persist(&log, None, "waiting").unwrap();
        for name in [" ", "My  Team", "A\nB", &"w".repeat(49)] {
            assert_eq!(
                setup(&log, Some(name), None),
                Err(rename(&log, name).unwrap_err())
            );
        }
        assert!(stored(&log).unwrap().is_none());
        let chosen = setup(&log, Some(" My Team "), None).unwrap();
        assert_eq!(chosen["space"]["name"], "My Team");
    }

    #[test]
    fn upgrade_names_once_and_keeps_the_roster() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        let teammate = json!({"id":"keep","kind":"persona","name":"Taylor"});
        log.append(&StreamId::Room, &teammate).unwrap();
        bootstrap(&log, false, false, "My  desk").unwrap();
        let space = stored(&log).unwrap().unwrap();
        assert_eq!(space.name, "My desk");
        assert_eq!(setup(&log, None, None).unwrap()["upgraded"], true);
        assert!(setup(&log, None, Some("other")).is_err());
        setup(&log, None, Some(&space.id)).unwrap();
        bootstrap(&log, false, true, "New name").unwrap();
        assert_eq!(stored(&log).unwrap().unwrap(), space);
        assert_eq!(setup(&log, None, None).unwrap()["upgraded"], false);
        assert!(events(&log).unwrap().contains(&teammate));
    }

    #[test]
    fn a_server_can_release_only_its_own_unused_starter() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        bootstrap(&log, true, false, "Server").unwrap();
        let space = stored(&log).unwrap().unwrap();
        assert!(server_starter(&log));
        assert!(release_starter(&log, "other").is_err());
        release_starter(&log, &space.id).unwrap();
        assert!(stored(&log).unwrap().is_none());
        bootstrap(&log, true, true, "Server").unwrap();
        let new = stored(&log).unwrap().unwrap();
        assert_ne!(space.id, new.id);
        log.append(
            &StreamId::Room,
            &json!({"id":"pin","kind":crate::members::ROOT_KIND}),
        )
        .unwrap();
        assert!(!server_starter(&log));
        assert!(release_starter(&log, &new.id).is_err());
        assert_eq!(stored(&log).unwrap().unwrap(), new);
    }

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
