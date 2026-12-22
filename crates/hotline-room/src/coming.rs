//! Computers on their way into this desk's Space after the update from 0.52,
//! which had no Spaces.
//!
//! On the desktop whose person said which to bring, one `space_coming` event
//! a computer, until it is in ([`Coming`]). On a desktop that was asked, one
//! `space_ask` event for each desktop asking, until its person answers
//! ([`Ask`]). Neither grants anything: a computer joins by the sealed link
//! exchange (`remote/link/space.rs`), as any other does.
use hotline_contract::{Space, SpaceAsk, SpaceComing, SpaceComingState};
use hotline_store::log::{Log, StreamId};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub const COMING: &str = "space_coming";
pub const ASK: &str = "space_ask";
/// How many desktops' asks a desk keeps at once.
const ASKS_MAX: usize = 8;

// Read, decide and append as one step.
static WRITE: Mutex<()> = Mutex::new(());

fn held() -> MutexGuard<'static, ()> {
    WRITE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One computer to bring in, and the Space it was chosen for: a choice made
/// for one Space never counts for another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coming {
    pub desk: SpaceComing,
    pub into: String,
}

/// One desktop's ask, with the person's no once they gave it: it is kept so
/// that desktop hears it, however late it asks again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub from: SpaceAsk,
    /// The owner pairing it came over, which must still stand to be answered.
    pub window: String,
    #[serde(default)]
    pub declined: bool,
}

fn read<T: DeserializeOwned>(log: &Log, kind: &str) -> Vec<T> {
    log.read(&StreamId::Room, |events| {
        events
            .iter()
            .filter(|event| event["kind"] == kind && event["deleted"] != true)
            .filter_map(|event| serde_json::from_value(event.clone()).ok())
            .collect()
    })
}

fn put(log: &Log, kind: &str, desk_id: &str, what: Option<Value>) -> Result<(), String> {
    let mut event = what.unwrap_or_else(|| json!({"deleted": true}));
    event["id"] = json!(format!("{kind}:{desk_id}"));
    event["kind"] = json!(kind);
    event["ts"] = json!(chrono::Utc::now().timestamp_millis());
    log.append(&StreamId::Room, &event)
        .map(drop)
        .map_err(|error| error.to_string())
}

fn value(what: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(what).map_err(|error| error.to_string())
}

/// The computers still to come into the Space `space`.
pub fn coming(log: &Log, space: &str) -> Vec<Coming> {
    let mut all: Vec<Coming> = read(log, COMING);
    all.retain(|one| one.into == space);
    all
}

/// Sets which computers come into the Space `space`: exactly `desks`. One
/// chosen already keeps what is known of it.
pub fn choose(log: &Log, space: &str, desks: Vec<SpaceComing>) -> Result<(), String> {
    let _held = held();
    let before: Vec<Coming> = read(log, COMING);
    for gone in before.iter().filter(|old| {
        !desks
            .iter()
            .any(|new| new.desk_id == old.desk.desk_id && new.key == old.desk.key)
    }) {
        put(log, COMING, &gone.desk.desk_id, None)?;
    }
    for desk in desks {
        let known = before.iter().any(|old| {
            old.into == space
                && old.desk.desk_id == desk.desk_id
                && old.desk.key == desk.key
                && old.desk.kind == desk.kind
        });
        if !known {
            let into = space.to_string();
            let id = desk.desk_id.clone();
            put(log, COMING, &id, Some(value(Coming { desk, into })?))?;
        }
    }
    Ok(())
}

/// What was last seen of a computer still to come, with the `problem` it was
/// refused for. Answers whether that is new; one no longer wanted stays gone.
pub fn seen(
    log: &Log,
    one: &Coming,
    state: SpaceComingState,
    version: Option<String>,
    problem: Option<String>,
) -> Result<bool, String> {
    let _held = held();
    let all: Vec<Coming> = read(log, COMING);
    let Some(mut now) = all.into_iter().find(|now| {
        now.into == one.into && now.desk.desk_id == one.desk.desk_id && now.desk.key == one.desk.key
    }) else {
        return Ok(false);
    };
    let version = version.or_else(|| now.desk.version.clone());
    if now.desk.state == state && now.desk.version == version && now.desk.problem == problem {
        return Ok(false);
    }
    now.desk.state = state;
    now.desk.problem = problem;
    now.desk.version = version;
    put(log, COMING, &one.desk.desk_id, Some(value(&now)?))?;
    Ok(true)
}

/// The computer is in the Space, or its person said no: it is not waited for.
pub fn done(log: &Log, one: &Coming) -> Result<(), String> {
    let _held = held();
    let all: Vec<Coming> = read(log, COMING);
    if all.iter().any(|now| {
        now.into == one.into && now.desk.desk_id == one.desk.desk_id && now.desk.key == one.desk.key
    }) {
        put(log, COMING, &one.desk.desk_id, None)?;
    }
    Ok(())
}

pub fn asks(log: &Log) -> Vec<Ask> {
    read(log, ASK)
}

/// Keeps a desktop's ask for its person. The same ask again changes nothing.
/// A no is said back once and is then over: that desktop stops at it, and its
/// person choosing this one again is a new ask. A pairing has one ask, so
/// none can crowd out another's.
pub fn ask(log: &Log, from: SpaceAsk, window: &str) -> Result<Ask, String> {
    let _held = held();
    let all: Vec<Ask> = read(log, ASK);
    if let Some(old) = all.iter().find(|old| old.from.desk_id == from.desk_id) {
        if old.from.key != from.key || old.window != window {
            return Err("Another computer already asked under that ID.".into());
        }
        if old.from.space.id == from.space.id {
            if old.declined {
                put(log, ASK, &old.from.desk_id, None)?;
            }
            return Ok(old.clone());
        }
    } else if let Some(old) = all.iter().find(|old| old.window == window) {
        put(log, ASK, &old.from.desk_id, None)?;
    } else if all.len() >= ASKS_MAX {
        return Err("This computer has too many requests to join a Space.".into());
    }
    let ask = Ask {
        from,
        window: window.to_string(),
        declined: false,
    };
    put(log, ASK, &ask.from.desk_id, Some(value(&ask)?))?;
    Ok(ask)
}

/// The ask the person is answering, as they were shown it.
pub fn asked(log: &Log, desk_id: &str, key: &str, space: &str) -> Result<Ask, String> {
    asks(log)
        .into_iter()
        .find(|ask| {
            !ask.declined
                && ask.from.desk_id == desk_id
                && ask.from.key == key
                && ask.from.space.id == space
        })
        .ok_or_else(|| "That request changed. Check it again.".to_string())
}

pub fn decline(log: &Log, desk_id: &str, key: &str, space: &str) -> Result<(), String> {
    let _held = held();
    let ask = Ask {
        declined: true,
        ..asked(log, desk_id, key, space)?
    };
    put(log, ASK, desk_id, Some(value(ask)?))
}

/// This desk is in a Space with others now, or its person said yes: no ask
/// is left to answer.
pub fn settle_asks(log: &Log) -> Result<(), String> {
    let _held = held();
    for ask in read::<Ask>(log, ASK) {
        put(log, ASK, &ask.from.desk_id, None)?;
    }
    Ok(())
}

/// Plain text a person can be shown, from another desk.
pub fn said_space(space: &Space) -> Option<Space> {
    let name = crate::linked::plain(&space.name, 48);
    (!name.is_empty() && uuid::Uuid::parse_str(&space.id).is_ok()).then(|| Space {
        id: space.id.clone(),
        name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk(id: &str) -> SpaceComing {
        SpaceComing {
            desk_id: id.into(),
            name: id.into(),
            key: format!("key-{id}"),
            kind: hotline_contract::SpaceMemberKind::Server,
            state: SpaceComingState::Away,
            problem: None,
            version: None,
        }
    }

    #[test]
    fn a_choice_is_exact_keeps_what_is_known_and_counts_for_one_space() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        choose(&log, "one", vec![desk("a"), desk("b")]).unwrap();
        let a = coming(&log, "one").remove(0);
        assert!(
            seen(
                &log,
                &a,
                SpaceComingState::Update,
                Some("0.52.1".into()),
                None
            )
            .unwrap()
        );
        assert!(!seen(&log, &a, SpaceComingState::Update, None, None).unwrap());
        choose(&log, "one", vec![desk("a")]).unwrap();
        let left = coming(&log, "one");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].desk.version.as_deref(), Some("0.52.1"));
        assert_eq!(coming(&log, "two"), [] as [Coming; 0]);
        done(&log, &left[0]).unwrap();
        assert!(!seen(&log, &left[0], SpaceComingState::Away, None, None).unwrap());
        assert_eq!(coming(&log, "one"), [] as [Coming; 0]);
    }

    #[test]
    fn a_no_is_said_back_once_and_ends_that_ask() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        let from = |space: &str| SpaceAsk {
            desk_id: "a".into(),
            name: "Studio".into(),
            key: "key-a".into(),
            space: Space {
                id: space.into(),
                name: "Home".into(),
            },
        };
        assert!(!ask(&log, from("one"), "w").unwrap().declined);
        assert!(decline(&log, "a", "key-a", "two").is_err());
        decline(&log, "a", "key-a", "one").unwrap();
        assert!(ask(&log, from("one"), "w").unwrap().declined);
        assert!(asked(&log, "a", "key-a", "one").is_err());
        assert!(!ask(&log, from("one"), "w").unwrap().declined, "a new ask");
        assert!(!ask(&log, from("two"), "w").unwrap().declined);
        let other = SpaceAsk {
            key: "another".into(),
            ..from("two")
        };
        assert!(ask(&log, other, "w").is_err(), "one ID is one key");
        let elsewhere = SpaceAsk {
            desk_id: "b".into(),
            ..from("two")
        };
        ask(&log, elsewhere, "w").unwrap();
        assert_eq!(asks(&log).len(), 1, "one pairing has one ask");
        settle_asks(&log).unwrap();
        assert_eq!(asks(&log), [] as [Ask; 0]);
    }
}
