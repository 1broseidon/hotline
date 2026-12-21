//! The settings a Space keeps once for every desk in it ([`SpaceSetting`]):
//! the Space's name, the person's name and accent, and the conversation
//! rules. Each change is a signed `setting` record of the member list, so
//! it travels wherever the list does, a desk that was off catches up when
//! its next channel opens, and a desk that joins takes them with its
//! admission. Which value holds is the list's rule
//! (`hotline_room::members`), read from the records alone.
//!
//! Every reader of these settings reads the room, and keeps reading it: a
//! desk writes the Space's value into its own room as the ordinary
//! `setting` event ([`Remote::follow_space_settings`]), so the chapter rule,
//! the inbox, the quiet limit, the archive sweep, voice and the phone see
//! the Space's value without knowing there is a Space. While a desk is in a
//! Space its room copy of these keys is a cache of the Space's.

use super::{Phone, Remote, lock};
use crate::contract::{SpaceMemberSubject, SpaceMemberType, SpaceSetting};
use crate::log::{Log, StreamId};
use crate::members::{self as list, Members};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// What a server is told for a setting that is a desktop's to change
/// ([`SpaceSetting::server_signs`]).
pub(crate) const SETTINGS_AT_A_DESKTOP: &str = "Change this on a desktop.";
/// What a seat from another device is told when it is not the person's
/// own phone or a desktop of the Space right now: a companion, a grant
/// from before kinds, or an owner whose device the Space no longer holds.
pub(crate) const SPACE_OWNER_ONLY: &str =
    "Change this from a desktop of the Space or from your own phone.";
/// What a desk is told when it changes these settings faster than
/// [`WRITES_PER_SECOND`] allows.
pub(crate) const TOO_FAST: &str = "Wait a moment, then try again.";
/// What a desk is told when its list does not take a change it signed for
/// the Space: it is not one of the Space's desks any more, say.
pub(crate) const NOT_THIS_SPACE: &str = "This desk cannot change this Space.";

/// Whether `error` is one of the rules a change to the Space's settings is
/// refused by, rather than a failure: the window shows its sentence as it
/// stands (`code: "rule"`, `RefusalCode::Rule`).
pub(crate) fn is_rule(error: &str) -> bool {
    [
        SETTINGS_AT_A_DESKTOP,
        SPACE_OWNER_ONLY,
        TOO_FAST,
        NOT_THIS_SPACE,
        list::FULL,
    ]
    .contains(&error)
}

/// How many changes a desk signs in a burst, and how fast it may go on
/// after one: each desk is one signer, so each has its own allowance, by
/// the room it keeps. Signing the same value again signs nothing.
const WRITES_BURST: f64 = 10.0;
const WRITES_PER_SECOND: f64 = 1.0;
static WRITES: Mutex<BTreeMap<PathBuf, (f64, Instant)>> = Mutex::new(BTreeMap::new());

/// Takes `count` changes from the allowance of the desk at `root`, or
/// refuses them all.
fn allow_writes(root: &Path, count: usize) -> Result<(), String> {
    let mut buckets = lock(&WRITES);
    let bucket = buckets
        .entry(root.to_path_buf())
        .or_insert((WRITES_BURST, Instant::now()));
    let now = Instant::now();
    let (tokens, then) = *bucket;
    let tokens =
        (tokens + now.duration_since(then).as_secs_f64() * WRITES_PER_SECOND).min(WRITES_BURST);
    #[expect(clippy::cast_precision_loss, reason = "a handful of settings")]
    let wanted = count as f64;
    if wanted > tokens {
        *bucket = (tokens, now);
        return Err(TOO_FAST.into());
    }
    *bucket = (tokens - wanted, now);
    Ok(())
}

/// Who is changing a Space's settings through this desk: the desk itself
/// (its own window, its command line, a card answered on it) or a seat
/// from another device. A seat's authority is not its grant: it is checked
/// against the Space as it stands at the moment of signing.
#[derive(Clone)]
pub(crate) enum Writer {
    Here,
    Seat(Option<Phone>),
}

tokio::task_local! {
    static WRITER: Writer;
}

/// Runs `work` as `writer`'s: what it changes of the Space is checked
/// against that writer. Every command a seat from another device sends
/// runs inside one.
pub(crate) async fn as_writer<F: std::future::Future>(writer: Writer, work: F) -> F::Output {
    WRITER.scope(writer, work).await
}

/// The same, for work that does not wait.
pub(crate) fn as_writer_now<R>(writer: Writer, work: impl FnOnce() -> R) -> R {
    WRITER.sync_scope(writer, work)
}

// The seat that started each live call and the device that owns it, so a
// yes said on the call is checked as that seat's. A handful at a time; the
// oldest go first.
static CALLS: Mutex<Vec<(String, String, Writer)>> = Mutex::new(Vec::new());
const CALLS_KEPT: usize = 32;

/// What a start of a call another device owns is told.
const OTHER_OWNER: &str = "Only the device that started this call can resume it.";

/// Remembers `writer` as the seat that started the call `id`, which the
/// device `owner` owns, once the call has taken that device as its owner.
/// A call another device owns keeps its own seat.
pub(crate) fn bind_call(id: &str, owner: &str, writer: Writer) -> Result<(), String> {
    let mut calls = lock(&CALLS);
    if calls
        .iter()
        .any(|(call, held, _)| call == id && held != owner)
    {
        return Err(OTHER_OWNER.into());
    }
    calls.retain(|(call, _, writer)| {
        call != id && !matches!(writer, Writer::Seat(Some(phone)) if phone.cancel.is_cancelled())
    });
    if calls.len() >= CALLS_KEPT {
        calls.remove(0);
    }
    calls.push((id.to_string(), owner.to_string(), writer));
    Ok(())
}

/// The seat that started the call `id`. A call no seat was bound to, by
/// this desk or another, is no one's: a yes said on it changes nothing of
/// the Space.
pub(crate) fn call_writer(id: &str) -> Writer {
    lock(&CALLS)
        .iter()
        .find(|(call, _, _)| call == id)
        .map_or(Writer::Seat(None), |(_, _, writer)| writer.clone())
}

/// The name in `<data>/.migrations` of the one time a desk offers the
/// values it set before its Space kept them.
const PUBLISHED: &str = "space-settings-published";

// Followers read the list and write the room one at a time, the list read
// under this lock, so the last to write read the newest list.
static FOLLOW: Mutex<()> = Mutex::new(());

// The desks, by data folder, whose room copy of their Space's settings
// this process has written from a verified list since the desk opened:
// what destructive work waits for ([`copy_ready`]).
static READY: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// How many times a follower tries to write the room copy before it says
/// it could not: the room is a local file, so a failure is short-lived or
/// lasting, and the gate holds either way.
const FOLLOW_TRIES: usize = 3;

/// Why a follower writes nothing: the list it read is another Space's.
const OTHER_SPACE: &str = "This desk's member list is for another Space.";

#[cfg(test)]
static FAIL: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Makes every follow of the desk at `root` fail until it is called again
/// with `false`, as a room that cannot be written would.
#[cfg(test)]
pub(crate) fn fail_follows(root: &Path, failing: bool) {
    let mut fail = lock(&FAIL);
    if failing {
        fail.insert(root.to_path_buf());
    } else {
        fail.remove(root);
    }
}

/// One change to a Space setting: its value, or `None` to clear it.
pub(crate) type SpaceChange = (SpaceSetting, Option<Value>);

fn subject(setting: SpaceSetting) -> SpaceMemberSubject {
    SpaceMemberSubject {
        id: setting.key().into(),
        key: String::new(),
        sign_key: None,
        name: None,
        reach: None,
        kind: None,
    }
}

impl Remote {
    /// Whether this desk signs `setting` for its Space: a desktop every one,
    /// a server those [`SpaceSetting::server_signs`] names. The member list
    /// holds a record to the same rule as it arrives, so a desk that skipped
    /// this check would only sign records no desk takes.
    fn signs_space_setting(&self, setting: SpaceSetting) -> bool {
        self.served.is_none() || setting.server_signs()
    }

    /// Whether whoever this work runs for may change the Space now: this
    /// desk itself, or a seat whose device the Space holds as the person's
    /// own phone or one of its desktops, rechecked against the live list and
    /// the admission the seat proved when it connected. A companion, a grant
    /// from before kinds and an owner pairing alone never may.
    pub(crate) fn writer_owns_space(self: &Arc<Self>) -> bool {
        match WRITER.try_with(Clone::clone).unwrap_or(Writer::Here) {
            Writer::Here => true,
            Writer::Seat(Some(phone)) => Arc::ptr_eq(&phone.remote, self) && phone.owns_work(),
            Writer::Seat(None) => false,
        }
    }

    /// [`Self::writer_owns_space`], judged by `members`: the list a change
    /// is committed into, so a device the Space lets go between the first
    /// check and the commit changes nothing.
    fn writer_owns_space_in(self: &Arc<Self>, members: &Members) -> bool {
        match WRITER.try_with(Clone::clone).unwrap_or(Writer::Here) {
            Writer::Here => true,
            Writer::Seat(Some(phone)) => {
                Arc::ptr_eq(&phone.remote, self) && phone.owns_work_in(members)
            }
            Writer::Seat(None) => false,
        }
    }

    /// Whether `settings.update` and `spaces.rename` here change the Space:
    /// this desk is in a Space's list now, which is when
    /// [`Self::set_space_settings`] signs.
    pub(crate) fn keeps_space_settings(&self) -> bool {
        self.membership().is_some()
    }

    /// Signs one record for each change that differs from what the Space
    /// holds, each at its own setting's next counter.
    fn sign_space_settings(
        &self,
        space_id: &str,
        members: &Members,
        changes: &[SpaceChange],
    ) -> Result<Vec<crate::contract::SpaceMemberRecord>, String> {
        let mut records = Vec::new();
        for (setting, value) in changes {
            let held = members.settings.get(setting).cloned().flatten();
            if held == *value {
                continue;
            }
            if let Some(value) = value
                && !list::space_value_shaped(*setting, value)
            {
                return Err(format!("{} cannot hold that value.", setting.key()));
            }
            let mut ext = Map::new();
            if let Some(value) = value {
                ext.insert("value".into(), value.clone());
            }
            records.push(self.sign_member_in(
                space_id,
                members,
                SpaceMemberType::Setting,
                subject(*setting),
                ext,
                false,
            )?);
        }
        Ok(records)
    }

    /// Changes settings the Space keeps, for `settings.update`,
    /// `spaces.rename` and the name card: signed for the Space, sent on to
    /// its desks, and written into this desk's room before this answers.
    /// `false` when this desk is in no Space's list, and the caller writes
    /// its own room as it always has. Each value has passed its setting's
    /// own check already.
    pub(crate) fn set_space_settings(
        self: &Arc<Self>,
        changes: &[SpaceChange],
    ) -> Result<bool, String> {
        let Some((space, members, _)) = self.membership() else {
            return Ok(false);
        };
        if !self.writer_owns_space() {
            return Err(SPACE_OWNER_ONLY.into());
        }
        // All or nothing: a change with one setting this desk may not sign
        // signs none of them.
        if changes
            .iter()
            .any(|(setting, _)| !self.signs_space_setting(*setting))
        {
            return Err(SETTINGS_AT_A_DESKTOP.into());
        }
        let records = self.sign_space_settings(&space.id, &members, changes)?;
        if !records.is_empty() {
            allow_writes(self.agents()?.log.root(), records.len())?;
            // Checked again against the list the records are committed
            // into, under the lock they are written under.
            let change = self.merge_members_if(records, &|members| {
                if self.writer_owns_space_in(members) {
                    Ok(())
                } else {
                    Err(SPACE_OWNER_ONLY.into())
                }
            })?;
            if !change.stored {
                return Err(if change.full {
                    list::FULL.into()
                } else {
                    NOT_THIS_SPACE.into()
                });
            }
            self.members_changed(&change);
        }
        // Also when nothing was signed: the room may not have caught up.
        self.follow_space_settings()?;
        Ok(true)
    }

    /// Writes what the Space holds into this desk's room, key by key, where
    /// the room differs: a value as the `setting` event, a setting the Space
    /// cleared or never set as that event deleted, so a desk that joins
    /// drops its own earlier values. The Space's name goes to the desk's
    /// stored Space instead. A desk in no Space's list writes nothing, and a
    /// desk that leaves keeps what it was last written. Nor does a desk that
    /// has not yet offered its own values ([`Self::publish_space_settings`]):
    /// following first would drop the values it was about to offer.
    pub(crate) fn follow_space_settings(&self) -> Result<(), String> {
        let log = &self.agents()?.log;
        if self.membership().is_none() {
            return Ok(());
        }
        follow(log)
    }

    /// Once per desk, the first time it runs with Spaces keeping these
    /// settings: a desk in a Space's list offers the values it set for the
    /// settings that Space holds nothing for yet, and the Space's name as
    /// this desk stores it. Desks that do this apart settle as two desks
    /// that changed a setting apart do. A desk in no Space's list offers
    /// nothing, then or later: it takes the Space's values when it joins.
    /// Then, on every start, the room follows the Space.
    pub fn publish_space_settings(&self) -> Result<(), String> {
        let log = self.agents()?.log.clone();
        if !log.migrated(PUBLISHED) {
            if let Some((space, members, _)) = self.membership() {
                // A server offers only what it may sign (A1): the three that
                // are a desktop's start from a desktop's values, or none.
                let changes: Vec<SpaceChange> = SpaceSetting::ALL
                    .into_iter()
                    .filter(|setting| self.signs_space_setting(*setting))
                    .filter(|setting| !members.settings.contains_key(setting))
                    .filter_map(|setting| {
                        let value = if setting == SpaceSetting::Name {
                            Some(json!(space.name))
                        } else {
                            crate::room::set_value(&log, setting.key())
                        };
                        // A value an older build stored that today's check
                        // refuses is not offered, and the room's default
                        // stands in for it.
                        value
                            .filter(|value| list::space_value_shaped(setting, value))
                            .map(|value| (setting, Some(value)))
                    })
                    .collect();
                let records = self.sign_space_settings(&space.id, &members, &changes)?;
                if !records.is_empty() {
                    // Nothing is linked yet at a start: each link sends the
                    // list when its channel opens.
                    self.merge_members(records)?;
                }
            }
            log.mark_migrated(PUBLISHED)
                .map_err(|error| error.to_string())?;
        }
        self.follow_space_settings()
    }

    /// After a removal that keeps nothing: when the removed desk's record of
    /// the Space's name was the only one, so the Space holds no name now,
    /// this desk signs the name it shows, under its own standing, so every
    /// desk shows one name again rather than whatever each had. Every other
    /// setting falls back to its default, the same on every desk.
    pub(crate) fn keep_space_name(&self) -> Result<(), String> {
        let Some((space, members, _)) = self.membership() else {
            return Ok(());
        };
        if members.settings.contains_key(&SpaceSetting::Name)
            || !self.signs_space_setting(SpaceSetting::Name)
        {
            return Ok(());
        }
        let records = self.sign_space_settings(
            &space.id,
            &members,
            &[(SpaceSetting::Name, Some(json!(space.name)))],
        )?;
        if !records.is_empty() {
            self.merge_members(records)?;
        }
        self.follow_space_settings()
    }

    /// What the Space holds for its settings, for a test to compare desks.
    #[cfg(test)]
    pub(crate) fn space_settings(
        &self,
    ) -> Option<std::collections::BTreeMap<SpaceSetting, Option<Value>>> {
        crate::members::members(&self.agents().ok()?.log, &super::members::verify)
            .ok()
            .flatten()
            .map(|members| members.settings)
    }
}

/// What [`Remote::follow_space_settings`] writes, read from the room alone,
/// for a desk that has just been restored and is opening: the room copy of
/// the settings its Space keeps is rebuilt from the member list it holds,
/// whose signatures are checked here, before any sweep or migration reads
/// the room. A backup carries the room copy but never the list
/// (`backup::DESK_KINDS`), so a restore cannot put an older value back.
/// Until it has been rebuilt, by this or by a later follow, nothing that
/// deletes or archives by those settings runs ([`copy_ready`]).
pub fn rebuild_room_copy(log: &Log) -> Result<(), String> {
    lock(&READY).remove(log.root());
    follow(log)
}

/// Whether work that deletes or archives by the settings a Space keeps may
/// run on the desk at `log`: its room copy was written from its verified
/// list since it opened, or it keeps no copy (it is in no Space's list, or
/// has not offered its own values yet, and its room is its own). When the
/// copy is not ready this tries once more to write it, so a failure that has
/// passed holds nothing up; one that lasts holds the work, never the desk.
pub(crate) fn copy_ready(log: &Log) -> bool {
    if lock(&READY).contains(log.root()) || !keeps_copy(log) {
        return true;
    }
    match follow(log) {
        Ok(()) => true,
        Err(error) => {
            eprintln!(
                "[space] closed items and quiet teammates wait: this desk's copy of its Space's settings is not ready: {error}"
            );
            false
        }
    }
}

/// Whether the room at `log` holds a copy of a Space's settings: it has
/// offered its own values and holds a Space and a list. A list that cannot
/// be read counts as one, so a desk that cannot tell waits.
fn keeps_copy(log: &Log) -> bool {
    log.migrated(PUBLISHED)
        && !matches!(crate::spaces::stored(log), Ok(None))
        && !matches!(list::members(log, &super::members::verify), Ok(None))
}

/// Writes what the desk's member list holds into its room, the list and its
/// Space read under the lock the room is written under, retried a few times;
/// the copy is ready once it has been written, and not ready while a write
/// fails.
fn follow(log: &Log) -> Result<(), String> {
    let _one = lock(&FOLLOW);
    let mut result = Ok(());
    for _ in 0..FOLLOW_TRIES {
        result = follow_once(log);
        if result.is_ok() {
            break;
        }
    }
    let mut ready = lock(&READY);
    match &result {
        Ok(()) => ready.insert(log.root().to_path_buf()),
        Err(_) => ready.remove(log.root()),
    };
    result
}

/// One reading of the Space and its list, and the room written where it
/// differs, key by key. Called under [`FOLLOW`] only.
fn follow_once(log: &Log) -> Result<(), String> {
    #[cfg(test)]
    if lock(&FAIL).contains(log.root()) {
        return Err("The room could not be written.".into());
    }
    if !log.migrated(PUBLISHED) {
        return Ok(());
    }
    let Some(space) = crate::spaces::stored(log)? else {
        return Ok(());
    };
    let Some((listed, members)) = list::members_of_space(log, &super::members::verify)? else {
        return Ok(());
    };
    // The list and the Space it is for are one reading; a list for another
    // Space than the one this desk stores writes nothing here.
    if listed != space.id {
        return Err(OTHER_SPACE.into());
    }
    for setting in SpaceSetting::ALL {
        let held = members.settings.get(&setting).cloned().flatten();
        if setting == SpaceSetting::Name {
            if let Some(name) = held.as_ref().and_then(Value::as_str) {
                crate::spaces::adopt_name(log, &space.id, name)?;
            }
            continue;
        }
        if crate::room::set_value(log, setting.key()) == held {
            continue;
        }
        let event = match held {
            Some(value) => json!({"kind": "setting", "id": setting.key(), "value": value}),
            None => json!({"kind": "setting", "id": setting.key(), "deleted": true}),
        };
        log.append(&StreamId::Room, &event)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}
