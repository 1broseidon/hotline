//! A Space's member list: signed records every desk of the Space holds, and
//! the one function that says who is in the Space from them.
//!
//! The list is a set. Evaluating it reads nothing but the records and the
//! root this desk pinned, so every desk holding the same records reaches the
//! same answer whatever order they came in, and sync is a union: an old list
//! is a subset, and a subset cannot bring anyone back. No decision reads a
//! record's time; it is there to be shown.
//!
//! The rules, each in one place below:
//!
//! - **One root.** A Space's root is its founder's self-signed desktop
//!   record. A desk pins the root's id when it founds or joins and never
//!   takes another for that Space id. Two roots are two Spaces.
//! - **A chain of signatures** ([`authorised`]). Every other record names
//!   the root, the signer's signing key and the id of the signer's own
//!   admission, which must itself be in the chain. Only a desktop's
//!   admission signs for others; a server signs nothing but its own removal
//!   and the four Space settings that are a server's
//!   ([`signs_space_setting`]), and a phone has no signing key. The chain is judged ignoring removals,
//!   or removing the desk that admitted you would void your own removal.
//! - **A removal always counts** once it is in the chain. It is never
//!   deleted and never expires. The way back is a new admission that names
//!   every removal of that key in `ext.after`, which only a fresh pairing
//!   writes.
//! - **What a removed desk signed** ([`standing`]) holds only if every
//!   removal of that desk lists the record's id in `ext.keeps`. What is not
//!   kept falls out, with everything admitted under it.
//!
//! The limits of this, which `docs/security.md` states for the person: a
//! removed desk's own key still signs removals that count (the review's
//! SHOULD 2, a hash chain per signer, is what would end that), so a stolen
//! desk can break a Space up but never stay in it; and the key a record is
//! about is the identity, while `subject.id` and `subject.name` are labels
//! the signer chose.
//!
//! The contract's record is typed, so the bytes a signature covers are
//! rebuilt from the parsed record, not kept as they arrived. To make that
//! safe the canonical form is total and strict: one writer
//! ([`signed_bytes`]), sorted keys, no whitespace, integers only, nothing
//! null, and a record that does not read back from its own canonical bytes
//! unchanged is not a record.

mod snapshot;
pub use snapshot::{
    SNAPSHOT_BYTES_MAX, SNAPSHOT_KIND, SNAPSHOT_VERSION, SnapshotError, SnapshotOutcome,
    compile_snapshot, is_incomparable, load_snapshot, snapshot_id, snapshot_members,
    snapshot_shaped, snapshot_signed_bytes, store_snapshot, verify_conflicting_snapshot,
    verify_snapshot,
};

use crate::{linked::plain, spaces};
use hotline_contract::{
    SpaceLogEntry, SpaceMemberKind, SpaceMemberRecord, SpaceMemberSubject, SpaceMemberType,
    SpaceSetting, SpaceSnapshot,
};
use hotline_store::log::{Log, StreamId};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

/// The room-stream kind of a stored record; its event id is
/// `space_member:<record id>`.
pub const KIND: &str = "space_member";
/// The room-stream kind of a pinned root; its event id is
/// `space_root:<Space id>`, so a Space id keeps its root after a leave.
pub const ROOT_KIND: &str = "space_root";
/// The `subject.id` of the setting that chooses the Space's Relay, one
/// record a choice, each counting one past the last. A choice's record id
/// is also the namespace for the registrations it authorizes.
pub const RELAY: &str = "space-relay-v1";
/// The `subject.id` of the setting that says whether the Space's desks'
/// teammates may reach each other. Its value is `ext.on`.
pub const COMMS: &str = "comms";
pub const DESKS_MAX: usize = 16;
pub const DEVICES_MAX: usize = 16;
/// How many records a desk holds for its Space, removals counted apart so
/// that a list filled with admissions and settings cannot crowd one out,
/// and the settings the Space keeps counted apart from both
/// ([`SPACE_SETTING_RECORDS_MAX`]).
pub const RECORDS_MAX: usize = 1024;
pub const REMOVALS_MAX: usize = 1024;
/// How many records of the settings the Space keeps a desk holds from the
/// desks in the Space now: one for each setting and each desk that signs,
/// the newest of that desk's changes to it, so changing a setting never
/// grows the list. A desk holds at most [`DESKS_MAX`] desks at a time. A
/// removed desk's stay (its removal may keep them) and are counted apart: at
/// most two a setting for each admission the list holds (`superseded`).
pub const SPACE_SETTING_RECORDS_MAX: usize = SpaceSetting::ALL.len() * DESKS_MAX;
/// How far ahead of the clock of the desk it is handed to a Space
/// setting's counter may run, in milliseconds. A record's counter is never
/// more than the time it was signed at, in milliseconds
/// ([`space_setting_shaped`]), which every desk judges alike, and a desk
/// takes a record only once its counter is within this of its own clock.
/// A desk counts one past the newest change it holds, so an honest counter
/// is far below either bound; a member that signs counters far ahead, to
/// leave a value nobody can outrank, climbs no faster than time does, and a
/// desk that was off or joins late takes whatever a desk that was on took,
/// as soon as its own clock has reached it: nothing is refused for ever.
pub const SPACE_SETTING_AHEAD_MS: u64 = 5 * 60 * 1000;
/// The most a record's signed bytes may be.
pub const RECORD_BYTES_MAX: usize = 8192;
pub const NOT_IN_SPACE: &str = "This desk is not in this Space.";
pub const FULL: &str = "This Space is full. Remove a desk or a device first.";
const OTHER_ROOT: &str = "These desks belong to different Spaces.";
const TAG: &[u8] = b"hotline-space-record-v1\0";
const RECORD_VERSION: u32 = 1;
const LOG_MAX: usize = 50;
// Founding, joining and merging each read the list and then add to it.
static WRITE: Mutex<()> = Mutex::new(());

/// Serialize a synchronous authorization decision and its commit with signed
/// membership writes. No membership changes or awaits inside this guard.
pub fn hold_updates() -> std::sync::MutexGuard<'static, ()> {
    WRITE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Checks an Ed25519 signature: the signer's public key and the signature as
/// the record carries them (base64url), over the message. The room has no
/// cryptography of its own; the core hands this in.
pub type Verify<'a> = &'a dyn Fn(&str, &[u8], &str) -> bool;

/// One member of the Space: the admission that stands for it, and what that
/// admission says. `subject.key` is who it is; the kind is the grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The id of the admission record.
    pub admission: String,
    pub kind: SpaceMemberKind,
    pub subject: SpaceMemberSubject,
}

/// A Space's member list, evaluated.
#[derive(Clone, Debug, PartialEq)]
pub struct Members {
    root: String,
    records: BTreeMap<String, SpaceMemberRecord>,
    /// The desktops and servers in the Space, one row a key.
    pub desks: Vec<Member>,
    pub devices: Vec<Member>,
    /// Every key with a removal that no standing admission answers.
    pub removed: Vec<String>,
    pub comms: bool,
    /// What the Space holds for each setting it keeps: a value, or `None`
    /// for one cleared. A setting no desk has set is not here.
    pub settings: BTreeMap<SpaceSetting, Option<Value>>,
}

/// What a merge changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// Desks that are members now and were not, or are now of another kind.
    pub desks: Vec<Member>,
    pub devices: Vec<Member>,
    /// Keys that were members and are not: removed, or admitted by a desk
    /// whose removal did not keep them. Also every key the list now names
    /// under another admission or kind, which is then in `desks` or
    /// `devices` too. Their sockets and grants end now, and a desk among
    /// them is linked with again only after its old link has ended.
    pub removed: Vec<String>,
    /// This desk's own key is among them and the list no longer names it at
    /// all. It leaves the Space on the spot. Its key admitted again in the
    /// same change keeps it in the Space.
    pub removed_self: bool,
    pub settings: bool,
    /// Something new was stored, so there is something to send on.
    pub stored: bool,
    /// How many of the records handed in were not records of this Space's
    /// list: malformed, forged, of another Space or root, or signed by a
    /// desk whose own admission this desk does not hold yet.
    pub dropped: usize,
    /// Valid records were left out because this desk holds [`RECORDS_MAX`]
    /// or [`REMOVALS_MAX`] already.
    pub full: bool,
}

fn write_canonical(value: &Value, out: &mut Vec<u8>) -> bool {
    match value {
        Value::Null => return false,
        Value::Number(number) if number.is_f64() => return false,
        Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            out.extend_from_slice(value.to_string().as_bytes());
        }
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                if !write_canonical(item, out) {
                    return false;
                }
            }
            out.push(b']');
        }
        Value::Object(fields) => {
            // By the keys' UTF-8 bytes, whatever order they were written in.
            let mut names: Vec<&String> = fields.keys().collect();
            names.sort();
            out.push(b'{');
            for (index, name) in names.into_iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(Value::String(name.clone()).to_string().as_bytes());
                out.push(b':');
                if !write_canonical(&fields[name], out) {
                    return false;
                }
            }
            out.push(b'}');
        }
    }
    true
}

/// The bytes a record's signature covers: the domain tag, then the record
/// without `sig` as canonical JSON (keys sorted by their UTF-8 bytes, no
/// whitespace, strings escaped as `serde_json` writes them, integers only).
/// `None` for a record that has no canonical form: one carrying a null or a
/// fraction, one over [`RECORD_BYTES_MAX`], or one that does not read back
/// from these bytes as itself.
pub fn signed_bytes(record: &SpaceMemberRecord) -> Option<Vec<u8>> {
    let mut value = serde_json::to_value(record).ok()?;
    value.as_object_mut()?.remove("sig");
    let mut bytes = TAG.to_vec();
    if !write_canonical(&value, &mut bytes) || bytes.len() > RECORD_BYTES_MAX {
        return None;
    }
    let mut read: Value = serde_json::from_slice(&bytes[TAG.len()..]).ok()?;
    read.as_object_mut()?
        .insert("sig".into(), Value::String(record.sig.clone()));
    let read: SpaceMemberRecord = serde_json::from_value(read).ok()?;
    (read == *record).then_some(bytes)
}

/// A record's id: the SHA-256 of its signed bytes, in hex.
pub fn record_id(record: &SpaceMemberRecord) -> Option<String> {
    signed_bytes(record).map(|bytes| format!("{:x}", Sha256::digest(bytes)))
}

fn base64url(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
/// A 32-byte key, as a record carries it: unpadded base64url in its one
/// canonical spelling. The last character holds four bits of the key and
/// two that must be zero, or the same key could be written four ways and a
/// removal of one spelling would miss the others.
fn key_shaped(text: &str) -> bool {
    base64url(text, 43) && text.ends_with(|last| "AEIMQUYcgkosw048".contains(last))
}
fn id_shaped(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn text<'a>(record: &'a SpaceMemberRecord, name: &str) -> Option<&'a str> {
    record.ext.get(name).and_then(Value::as_str)
}
/// The record ids `ext[name]` lists. `None` if it is there and is anything
/// but a list of record ids.
fn ids<'a>(record: &'a SpaceMemberRecord, name: &str) -> Option<Vec<&'a str>> {
    match record.ext.get(name) {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().filter(|id| id_shaped(id)))
            .collect(),
        Some(_) => None,
    }
}
fn listed<'a>(record: &'a SpaceMemberRecord, name: &str) -> Vec<&'a str> {
    ids(record, name).unwrap_or_default()
}

/// Whether a record is written the way its type is, before any signature is
/// looked at. Addresses are never in a record: a desk says its own inside
/// the channel it is reached on.
fn shaped(record: &SpaceMemberRecord, space: &str) -> bool {
    use SpaceMemberKind::{Desktop, Phone, Server};
    let subject = &record.subject;
    let named = subject
        .name
        .as_ref()
        .is_none_or(|name| !name.is_empty() && plain(name, 48) == *name);
    let every = record.v == RECORD_VERSION
        && record.space == space
        && !record.signer.is_empty()
        && !subject.id.is_empty()
        && subject.reach.is_none()
        && named
        && base64url(&record.sig, 86)
        && text(record, "signerKey").is_some_and(key_shaped)
        && text(record, "nonce").is_some_and(|nonce| base64url(nonce, 22))
        && ["root", "signerAdmission"].iter().all(|name| {
            record
                .ext
                .get(*name)
                .is_none_or(|id| id.as_str().is_some_and(id_shaped))
        })
        && ids(record, "after").is_some()
        && ids(record, "keeps").is_some();
    let signs = subject.sign_key.as_deref().is_some_and(key_shaped);
    every
        && match record.record_type {
            SpaceMemberType::Desk => {
                matches!(subject.kind, Some(Desktop | Server))
                    && key_shaped(&subject.key)
                    && signs
                    && record.seq == 0
            }
            SpaceMemberType::Device => {
                subject.kind == Some(Phone)
                    && key_shaped(&subject.key)
                    && subject.sign_key.is_none()
                    && record.seq == 0
            }
            SpaceMemberType::Remove => {
                key_shaped(&subject.key)
                    && subject.sign_key.is_none()
                    && record.ext.contains_key("keeps")
                    && record.seq == 0
            }
            // The settings there are: any other id would only be a way to
            // fill the list with records that outlast their signer. Every
            // comms change and every Relay choice is a record kept for good,
            // counted against RECORDS_MAX with the admissions; a Space
            // setting keeps only each signer's newest change (`superseded`).
            SpaceMemberType::Setting => {
                (subject.id == COMMS
                    || space_setting_shaped(record)
                    || (subject.id == RELAY
                        && record.seq > 0
                        && record.seq <= SEQ_MAX
                        && record
                            .ext
                            .get("prior")
                            .is_some_and(|v| v.as_str().is_some_and(id_shaped))
                        && record.ext.get("route").is_some_and(|v| {
                            v.as_bool() == Some(false)
                                || serde_json::from_value::<hotline_contract::SpaceRelayOffer>(
                                    v.clone(),
                                )
                                .is_ok()
                        })))
                    && subject.key.is_empty()
                    && subject.sign_key.is_none()
                    && subject.kind.is_none()
                    && subject.name.is_none()
            }
        }
}

/// The highest counter a record carries: the largest integer a JavaScript
/// reader holds exactly.
const SEQ_MAX: u64 = 9_007_199_254_740_991;

/// The Space setting a record sets, if it is one.
pub fn space_setting(record: &SpaceMemberRecord) -> Option<SpaceSetting> {
    (record.record_type == SpaceMemberType::Setting)
        .then(|| SpaceSetting::named(&record.subject.id))
        .flatten()
}

/// A Space setting's record carries its counter and, in `ext.value`, the
/// value exactly as the setting's own check writes it, or no value for a
/// setting cleared. The Space's name is never cleared. Nothing else rides
/// along, so a record stays the size of its value.
fn space_setting_shaped(record: &SpaceMemberRecord) -> bool {
    let Some(setting) = space_setting(record) else {
        return false;
    };
    let only_known = record.ext.keys().all(|name| {
        matches!(
            name.as_str(),
            "value" | "signerKey" | "nonce" | "root" | "signerAdmission"
        )
    });
    let value = match record.ext.get("value") {
        None => setting != SpaceSetting::Name,
        Some(value) => space_value_shaped(setting, value),
    };
    // The counter never runs ahead of the time the record says it was
    // signed at: read from the record alone, so every desk holding it
    // judges it alike.
    let in_time = u64::try_from(record.ts).is_ok_and(|ts| record.seq <= ts);
    (1..=SEQ_MAX).contains(&record.seq) && in_time && only_known && value
}

/// Whether a Space setting's counter may be signed at `ts` (milliseconds):
/// what [`space_setting_shaped`] holds every record to.
pub fn space_seq_in_time(seq: u64, ts: i64) -> bool {
    u64::try_from(ts).is_ok_and(|ts| seq <= ts)
}

/// Whether `value` is one `setting` may hold, written as its check writes it.
pub fn space_value_shaped(setting: SpaceSetting, value: &Value) -> bool {
    match setting {
        SpaceSetting::Name => value
            .as_str()
            .is_some_and(|name| !name.is_empty() && plain(name, 48) == name),
        _ => crate::room::normalize_setting(setting.key(), value)
            .is_ok_and(|normalized| normalized == *value),
    }
}

/// Which signers a Space setting's record is taken from: a desktop's
/// admission for every setting, a server's only for those
/// [`SpaceSetting::server_signs`] names. This is the one rule, and it is
/// read wherever a record is judged, so a server's record of a desktop's
/// setting is no record: refused as it arrives, never stored, never in a
/// fold. A phone has no signing key and writes through a desk.
pub fn signs_space_setting(kind: Option<SpaceMemberKind>, setting: SpaceSetting) -> bool {
    match kind {
        Some(SpaceMemberKind::Desktop) => true,
        Some(SpaceMemberKind::Server) => setting.server_signs(),
        Some(SpaceMemberKind::Phone) | None => false,
    }
}

/// Whether the record `(id, record)` comes before `(other_id, other)` among
/// records of one setting: the higher counter wins, and at the same counter
/// the lower record id. Every desk orders the same records the same way, so
/// two desks that changed a setting apart settle on one value and neither
/// falls back to a default.
fn outranks(
    id: &str,
    record: &SpaceMemberRecord,
    other_id: &str,
    other: &SpaceMemberRecord,
) -> bool {
    (record.seq, std::cmp::Reverse(id)) > (other.seq, std::cmp::Reverse(other_id))
}

type Shaped<'a> = BTreeMap<String, (Vec<u8>, &'a SpaceMemberRecord)>;

/// Whether `record` may be in the chain, given what is in it already: the
/// one place a rule about a single record's authority goes. The signature
/// itself is checked by the caller, under `ext.signerKey`.
fn authorised(
    records: &Shaped,
    chained: &BTreeSet<String>,
    root: &str,
    id: &str,
    record: &SpaceMemberRecord,
) -> bool {
    let signer_key = text(record, "signerKey");
    if id == root {
        // The founder's own word: a desktop, about itself, under the key it
        // says is its own, naming no root and no admission before it.
        return record.record_type == SpaceMemberType::Desk
            && record.subject.kind == Some(SpaceMemberKind::Desktop)
            && record.signer == record.subject.id
            && record.subject.sign_key.as_deref() == signer_key
            && !record.ext.contains_key("root")
            && !record.ext.contains_key("signerAdmission");
    }
    let Some(admission) = text(record, "signerAdmission") else {
        return false;
    };
    let Some((_, signer)) = records.get(admission) else {
        return false;
    };
    let leaving =
        record.record_type == SpaceMemberType::Remove && signer.subject.key == record.subject.key;
    text(record, "root") == Some(root)
        && chained.contains(admission)
        && signer.record_type == SpaceMemberType::Desk
        && signer.subject.id == record.signer
        && signer.subject.sign_key.as_deref() == signer_key
        && (signer.subject.kind == Some(SpaceMemberKind::Desktop)
            || leaving
            || space_setting(record)
                .is_some_and(|setting| signs_space_setting(signer.subject.kind, setting)))
}

/// The ids of the records whose signatures lead back to the root. Adding a
/// record never takes one out, so the order they are tried in cannot matter.
fn chain(records: &Shaped, root: &str, verify: Verify) -> BTreeSet<String> {
    let mut chained = BTreeSet::new();
    let mut forged = BTreeSet::new();
    loop {
        let before = chained.len();
        for (id, (bytes, record)) in records {
            if chained.contains(id)
                || forged.contains(id)
                || !authorised(records, &chained, root, id, record)
            {
                continue;
            }
            if verify(
                text(record, "signerKey").unwrap_or_default(),
                bytes,
                &record.sig,
            ) {
                chained.insert(id.clone());
            } else {
                forged.insert(id.clone());
            }
        }
        if chained.len() == before {
            return chained;
        }
    }
}

type Removals<'a> = BTreeMap<&'a str, Vec<(&'a str, Vec<&'a str>)>>;

/// Every removal of each key, with what it keeps.
fn removals_of_each(records: &BTreeMap<String, SpaceMemberRecord>) -> Removals<'_> {
    let mut removals = Removals::new();
    for (id, record) in records {
        if record.record_type == SpaceMemberType::Remove {
            removals
                .entry(&record.subject.key)
                .or_default()
                .push((id, listed(record, "keeps")));
        }
    }
    removals
}

/// What each removal of `admission`'s key keeps, for the removals the
/// admission does not say it comes after.
fn unanswered<'a>(removals: &'a Removals, admission: &SpaceMemberRecord) -> Vec<&'a Vec<&'a str>> {
    let after = listed(admission, "after");
    removals
        .get(admission.subject.key.as_str())
        .into_iter()
        .flatten()
        .filter(|(removal, _)| !after.contains(removal))
        .map(|(_, keeps)| keeps)
        .collect()
}

/// A removal not yet signed, to ask what it would do.
struct Pending<'a> {
    key: &'a str,
    keeps: &'a [String],
}

/// Which chained records hold, and which admissions make a member.
struct Standing {
    upheld: BTreeSet<String>,
    members: BTreeSet<String>,
}

fn standing(
    records: &BTreeMap<String, SpaceMemberRecord>,
    root: &str,
    pending: Option<&Pending>,
) -> Standing {
    let mut removals = removals_of_each(records);
    // One not yet signed has no id, so no admission can claim to come after
    // it.
    if let Some(pending) = pending {
        let keeps = pending.keeps.iter().map(String::as_str).collect();
        removals.entry(pending.key).or_default().push(("", keeps));
    }
    let mut upheld = BTreeSet::new();
    loop {
        let before = upheld.len();
        for (id, record) in records {
            if record.record_type == SpaceMemberType::Remove || upheld.contains(id) {
                continue;
            }
            let holds = id == root
                || text(record, "signerAdmission").is_some_and(|admission| {
                    upheld.contains(admission)
                        && unanswered(&removals, &records[admission])
                            .iter()
                            .all(|keeps| keeps.contains(&id.as_str()))
                });
            if holds {
                upheld.insert(id.clone());
            }
        }
        if upheld.len() == before {
            break;
        }
    }
    let members = upheld
        .iter()
        .filter(|id| {
            let record = &records[*id];
            record.record_type != SpaceMemberType::Setting
                && unanswered(&removals, record).is_empty()
        })
        .cloned()
        .collect();
    Standing { upheld, members }
}

/// What a kind is granted, to choose the row for a key admitted more than
/// once: each admission is a grant a desktop signed, so the widest stands.
fn rank(kind: SpaceMemberKind) -> u8 {
    match kind {
        SpaceMemberKind::Desktop => 2,
        SpaceMemberKind::Phone => 1,
        SpaceMemberKind::Server => 0,
    }
}

fn member(id: &str, record: &SpaceMemberRecord) -> Option<Member> {
    Some(Member {
        admission: id.to_string(),
        kind: record.subject.kind?,
        subject: record.subject.clone(),
    })
}

/// Evaluates a Space's records against the root this desk pinned. A record
/// of another Space, another root or another format, a forged one, and one
/// whose signer's admission is not among them, are left out as if they were
/// never handed in.
pub fn evaluate(space: &str, root: &str, records: &[SpaceMemberRecord], verify: Verify) -> Members {
    let mut shapely = Shaped::new();
    for record in records.iter().filter(|record| shaped(record, space)) {
        if let Some(bytes) = signed_bytes(record) {
            let id = format!("{:x}", Sha256::digest(&bytes));
            shapely.entry(id).or_insert((bytes, record));
        }
    }
    let chained = chain(&shapely, root, verify);
    let records = shapely
        .into_iter()
        .filter(|(id, _)| chained.contains(id))
        .map(|(id, (_, record))| (id, record.clone()))
        .collect();
    Members::of(root, records)
}

impl Members {
    fn of(root: &str, mut records: BTreeMap<String, SpaceMemberRecord>) -> Self {
        let superseded = superseded(&records);
        records.retain(|id, _| !superseded.contains(id));
        let stands = standing(&records, root, None);
        let (desks, devices) = rows(&records, &stands);
        let removed = records
            .values()
            .filter(|record| record.record_type == SpaceMemberType::Remove)
            .map(|record| record.subject.key.clone())
            .filter(|key| {
                desks
                    .iter()
                    .chain(&devices)
                    .all(|member| member.subject.key != *key)
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let comms = comms(&records, &stands);
        let settings = space_settings(&records, &stands);
        Self {
            root: root.to_string(),
            records,
            desks,
            devices,
            removed,
            comms,
            settings,
        }
    }

    /// The pinned root's id.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Every record of the list, the removed and the fallen-out included:
    /// what `spaces.members` answers with and what a desk sends another.
    pub fn records(&self) -> Vec<SpaceMemberRecord> {
        self.records.values().cloned().collect()
    }

    /// The Space's desks in the order every client lists them: as they came
    /// in, by the time each signed admission carries. It is the same on every
    /// desk, so a list does not reshuffle with the desk that answered.
    pub fn listed_desks(&self) -> Vec<&Member> {
        let mut desks: Vec<&Member> = self.desks.iter().collect();
        desks.sort_by_key(|desk| {
            let since = self.records.get(&desk.admission).map(|record| record.ts);
            (since, &desk.subject.key)
        });
        desks
    }

    /// The member holding this Noise key, if it is in the Space now.
    pub fn trusts(&self, key: &str) -> Option<&Member> {
        self.desks
            .iter()
            .chain(&self.devices)
            .find(|member| member.subject.key == key)
    }

    /// The Space's history, newest first, for the person to read. A
    /// removal names only a key, so its line takes the name an admission of
    /// that key gave; a setting's line says its value.
    pub fn log(&self) -> Vec<SpaceLogEntry> {
        // A Space setting's change is not history of who is in the Space,
        // and a few of them would push that history out of the window.
        let mut records: Vec<_> = self
            .records
            .iter()
            .filter(|(_, record)| space_setting(record).is_none())
            .collect();
        records.sort_by(|(a_id, a), (b_id, b)| b.ts.cmp(&a.ts).then_with(|| a_id.cmp(b_id)));
        let named = |key: &str| {
            self.records
                .values()
                .filter(|record| record.record_type != SpaceMemberType::Remove)
                .find(|record| record.subject.key == key && record.subject.name.is_some())
                .and_then(|record| record.subject.name.clone())
        };
        records
            .into_iter()
            .take(LOG_MAX)
            .map(|(id, record)| {
                let mut subject = record.subject.clone();
                if record.record_type == SpaceMemberType::Remove {
                    subject.name = named(&subject.key);
                }
                SpaceLogEntry {
                    id: id.clone(),
                    ts: record.ts,
                    signer: record.signer.clone(),
                    record_type: record.record_type,
                    subject,
                    on: (record.record_type == SpaceMemberType::Setting)
                        .then(|| record.ext.get("on") == Some(&Value::Bool(true))),
                    left: record.record_type == SpaceMemberType::Remove
                        && record.ext.get("left") == Some(&Value::Bool(true)),
                }
            })
            .collect()
    }

    /// The admission this desk signs under: one of its key and signing key,
    /// a desktop's and a standing one before any other. A desk with none is
    /// not in the list and can sign nothing for it.
    pub fn signs_as(&self, key: &str, sign_key: &str) -> Option<Member> {
        let stands = standing(&self.records, &self.root, None);
        self.records
            .iter()
            .filter(|(_, record)| {
                record.record_type == SpaceMemberType::Desk
                    && record.subject.key == key
                    && record.subject.sign_key.as_deref() == Some(sign_key)
            })
            .filter_map(|(id, record)| member(id, record))
            .max_by_key(|member| {
                (
                    stands.members.contains(&member.admission),
                    rank(member.kind),
                    std::cmp::Reverse(member.admission.clone()),
                )
            })
    }

    /// The ids of every removal of `key`: what a new admission of it lists
    /// in `ext.after`.
    pub fn removals_of(&self, key: &str) -> Vec<String> {
        self.records
            .iter()
            .filter(|(_, record)| {
                record.record_type == SpaceMemberType::Remove && record.subject.key == key
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// How many admissions of `key` as a desk the list holds, standing or
    /// not. A link record from before records carried their admission was
    /// made under the one standing now only if it is the only one there was.
    pub fn admissions(&self, key: &str) -> usize {
        self.records
            .values()
            .filter(|record| {
                record.record_type == SpaceMemberType::Desk && record.subject.key == key
            })
            .count()
    }

    /// Every removal of `key`, whole: what a desk that refuses that key at
    /// its door hands back, so a desk removed while it was away learns of it
    /// from the first member it dials. They name nobody but that key and
    /// what its removal kept.
    pub fn removals(&self, key: &str) -> Vec<SpaceMemberRecord> {
        self.records
            .values()
            .filter(|record| {
                record.record_type == SpaceMemberType::Remove && record.subject.key == key
            })
            .cloned()
            .collect()
    }

    /// Whether the desk that signed `record` is a member now, by the
    /// admission the record says it was signed under. A record handed over
    /// outside sync is taken only from a signer this list still holds.
    pub fn signer_stands(&self, record: &SpaceMemberRecord) -> bool {
        text(record, "signerAdmission")
            .and_then(|admission| self.records.get(admission))
            .is_some_and(|admission| self.trusts(&admission.subject.key).is_some())
    }

    /// The ids of what the desk holding `key` signed that holds now: what a
    /// removal lists in `ext.keeps` to keep what that desk admitted. A lost
    /// or compromised desk's removal keeps nothing.
    pub fn keeps(&self, key: &str) -> Vec<String> {
        let stands = standing(&self.records, &self.root, None);
        self.records
            .iter()
            .filter(|(id, record)| {
                stands.upheld.contains(*id)
                    && text(record, "signerAdmission")
                        .is_some_and(|admission| self.records[admission].subject.key == key)
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// The members the desk holding `key` admitted, whoever else admitted
    /// them since: what a removal's dialog sorts into who leaves and who
    /// stays.
    pub fn added_by(&self, key: &str) -> Vec<Member> {
        let added = |member: &&Member| {
            member.subject.key != key
                && self.records.values().any(|record| {
                    record.record_type != SpaceMemberType::Remove
                        && record.subject.key == member.subject.key
                        && text(record, "signerAdmission")
                            .and_then(|admission| self.records.get(admission))
                            .is_some_and(|admission| admission.subject.key == key)
                })
        };
        self.desks
            .iter()
            .chain(&self.devices)
            .filter(added)
            .cloned()
            .collect()
    }

    /// Who else would stop being a member if `key` were removed keeping
    /// `keeps`: what the dialog lists before the person agrees.
    pub fn falls_out(&self, key: &str, keeps: &[String]) -> Vec<Member> {
        let stands = standing(&self.records, &self.root, Some(&Pending { key, keeps }));
        let (desks, devices) = rows(&self.records, &stands);
        self.desks
            .iter()
            .chain(&self.devices)
            .filter(|member| {
                member.subject.key != key
                    && desks
                        .iter()
                        .chain(&devices)
                        .all(|left| left.subject.key != member.subject.key)
            })
            .cloned()
            .collect()
    }

    /// The counter the next record of the setting `id` carries: one past the
    /// highest in the list, so it wins. `None` when a record already holds
    /// the highest there is.
    pub fn next_seq(&self, id: &str) -> Option<u64> {
        // A Space setting counts past the changes that hold, so a removed
        // desk's counter, which holds nothing, cannot use the counter up.
        let upheld = SpaceSetting::named(id).map(|_| standing(&self.records, &self.root, None));
        self.records
            .iter()
            .filter(|(record_id, record)| {
                record.record_type == SpaceMemberType::Setting
                    && record.subject.id == id
                    && upheld
                        .as_ref()
                        .is_none_or(|stands| stands.upheld.contains(*record_id))
            })
            .map(|(_, record)| record.seq)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .filter(|seq| *seq <= SEQ_MAX)
    }
}

fn rows(
    records: &BTreeMap<String, SpaceMemberRecord>,
    stands: &Standing,
) -> (Vec<Member>, Vec<Member>) {
    let mut by_key: BTreeMap<&str, (Member, SpaceMemberType)> = BTreeMap::new();
    for id in &stands.members {
        let record = &records[id];
        let Some(member) = member(id, record) else {
            continue;
        };
        // In id order, so a later one replaces only by a wider grant.
        let wider = by_key
            .get(record.subject.key.as_str())
            .is_none_or(|(held, _)| rank(member.kind) > rank(held.kind));
        if wider {
            by_key.insert(&record.subject.key, (member, record.record_type));
        }
    }
    let mut desks = Vec::new();
    let mut devices = Vec::new();
    for (member, record_type) in by_key.into_values() {
        if record_type == SpaceMemberType::Desk {
            desks.push(member);
        } else {
            devices.push(member);
        }
    }
    (desks, devices)
}

/// On until a standing record says otherwise. The highest counter wins, and
/// two records at the highest are off: a desk cannot be raced into on.
fn comms(records: &BTreeMap<String, SpaceMemberRecord>, stands: &Standing) -> bool {
    let said: Vec<&SpaceMemberRecord> = stands
        .upheld
        .iter()
        .map(|id| &records[id])
        .filter(|record| {
            record.record_type == SpaceMemberType::Setting && record.subject.id == COMMS
        })
        .collect();
    let Some(highest) = said.iter().map(|record| record.seq).max() else {
        return true;
    };
    let mut at_highest = said.iter().filter(|record| record.seq == highest);
    match (at_highest.next(), at_highest.next()) {
        (Some(only), None) => only.ext.get("on") == Some(&Value::Bool(true)),
        _ => false,
    }
}

/// The Space setting records each signer replaced with a later one: only
/// the newest of one admission's changes to a setting is kept, so changing
/// a setting does not grow the list. Newest among every record in the
/// chain, whether it holds or not, so which record is kept never depends on
/// the order a desk heard of a removal: a desk that heard of a change
/// before the removal of its signer keeps what a desk that heard after does.
///
/// Beside it stays the newest change that every removal of its signer keeps,
/// since that is the one that holds ([`standing`]): no change its signer
/// signs before or after replaces it, so a removed desk can set no value. An older one a removal also names
/// would never decide anything, and one only some of the removals keep holds
/// nothing, so neither stays: a removal, whatever it names, leaves at most
/// two records a setting for each admission. A further removal can only
/// narrow what is kept, and its own list carries what it does keep, so a
/// desk that let that record go takes it back.
fn superseded(records: &BTreeMap<String, SpaceMemberRecord>) -> BTreeSet<String> {
    type Newest<'a> = BTreeMap<(&'a str, &'a str), (&'a str, &'a SpaceMemberRecord)>;
    fn take<'a>(
        newest: &mut Newest<'a>,
        id: &'a str,
        signer: &'a str,
        record: &'a SpaceMemberRecord,
    ) {
        let slot = newest
            .entry((&record.subject.id, signer))
            .or_insert((id, record));
        if outranks(id, record, slot.0, slot.1) {
            *slot = (id, record);
        }
    }
    let removals = removals_of_each(records);
    let mut newest = Newest::new();
    let mut newest_kept = Newest::new();
    let settings: Vec<(&String, &SpaceMemberRecord)> = records
        .iter()
        .filter(|(_, record)| space_setting(record).is_some())
        .collect();
    for (id, record) in &settings {
        let signer = text(record, "signerAdmission").unwrap_or_default();
        take(&mut newest, id, signer, record);
        let removed = records
            .get(signer)
            .map(|admission| unanswered(&removals, admission))
            .unwrap_or_default();
        if !removed.is_empty() && removed.iter().all(|keeps| keeps.contains(&id.as_str())) {
            take(&mut newest_kept, id, signer, record);
        }
    }
    let stays: BTreeSet<&str> = newest
        .values()
        .chain(newest_kept.values())
        .map(|(id, _)| *id)
        .collect();
    settings
        .iter()
        .filter(|(id, _)| !stays.contains(id.as_str()))
        .map(|(id, _)| (*id).clone())
        .collect()
}

/// Each Space setting's value: the standing record that outranks every
/// other of that setting decides it, its `ext.value` or, with none, the
/// setting cleared.
fn space_settings(
    records: &BTreeMap<String, SpaceMemberRecord>,
    stands: &Standing,
) -> BTreeMap<SpaceSetting, Option<Value>> {
    let mut winners: BTreeMap<SpaceSetting, (&str, &SpaceMemberRecord)> = BTreeMap::new();
    for (id, record) in records {
        let Some(setting) = space_setting(record) else {
            continue;
        };
        if !stands.upheld.contains(id) {
            continue;
        }
        let wins = winners
            .get(&setting)
            .is_none_or(|(held_id, held)| outranks(id, record, held_id, held));
        if wins {
            winners.insert(setting, (id, record));
        }
    }
    winners
        .into_iter()
        .map(|(setting, (_, record))| (setting, record.ext.get("value").cloned()))
        .collect()
}

/// Whether a desk at the cap may still admit one more of this kind.
pub fn has_room(members: &Members, kind: SpaceMemberKind) -> Result<(), String> {
    let full = if kind == SpaceMemberKind::Phone {
        members.devices.len() >= DEVICES_MAX
    } else {
        members.desks.len() >= DESKS_MAX
    };
    if full { Err(FULL.into()) } else { Ok(()) }
}

/// This desk's Space, the root pinned for it, and the records kept for it.
struct Held {
    space: String,
    root: Option<String>,
    records: Vec<SpaceMemberRecord>,
}

fn event_id(id: &str) -> String {
    format!("{KIND}:{id}")
}

/// Snapshots need the same pin checks as the v1 list, without decoding and
/// hashing the entire history on every roster tick.
fn pinned_root(events: &[Value], space: &str) -> Result<Option<String>, String> {
    let pin = format!("{ROOT_KIND}:{space}");
    let root = match events.iter().find(|event| event["id"] == pin.as_str()) {
        None => None,
        // Dropped when this desk left a list it alone was ever a desk of
        // (`forget`): it may join another desk's list for this Space id.
        Some(event) if event["kind"] == ROOT_KIND && event["deleted"] == true => None,
        // Room records fold by id: anything else at the pin's id is a pin
        // displaced, never a Space without a root.
        Some(event) => Some(
            event["root"]
                .as_str()
                .filter(|root| {
                    event["kind"] == ROOT_KIND && event["deleted"] != true && id_shaped(root)
                })
                .ok_or("This Space’s member list is unreadable.")?
                .to_string(),
        ),
    };
    Ok(root)
}

/// A record of another Space is not read at all, so nothing of a Space a
/// desk left can be evaluated, served or sent in the one it joined.
fn held(events: &[Value]) -> Result<Option<Held>, String> {
    let Some(space) = spaces::read(events)? else {
        return Ok(None);
    };
    let root = pinned_root(events, &space.id)?;
    let records = events
        .iter()
        .filter(|event| event["kind"] == KIND && event["deleted"] != true)
        .filter_map(|event| {
            let record: SpaceMemberRecord = serde_json::from_value(event["record"].clone()).ok()?;
            // Exactly what was stored: no field dropped, none null.
            let whole = serde_json::to_value(&record).ok()? == event["record"];
            let named = event["id"].as_str() == Some(&event_id(&record_id(&record)?));
            let ours = record.space == space.id;
            (whole && named && ours).then_some(record)
        })
        .collect();
    Ok(Some(Held {
        space: space.id,
        root,
        records,
    }))
}

fn strict(log: &Log) -> Result<Option<Held>, String> {
    held(
        &log.try_load_strict(&StreamId::Room)
            .map_err(|e| e.to_string())?,
    )
}

/// This desk's Space's id and its list, read together from one reading of
/// the room, or `None` as [`members`] is.
pub fn members_of_space(log: &Log, verify: Verify) -> Result<Option<(String, Members)>, String> {
    Ok(log.read(&StreamId::Room, held)?.and_then(|held| {
        let root = held.root?;
        let members = evaluate(&held.space, &root, &held.records, verify);
        Some((held.space, members))
    }))
}

/// This desk's Space's list, or `None` for a desk in no Space or one that
/// has pinned no root for it yet.
pub fn members(log: &Log, verify: Verify) -> Result<Option<Members>, String> {
    Ok(log.read(&StreamId::Room, held)?.and_then(|held| {
        let root = held.root?;
        Some(evaluate(&held.space, &root, &held.records, verify))
    }))
}

/// The member of this desk's Space holding this Noise key, with its kind:
/// what a handshake seats. `me` is this desk's own Noise key: a desk that
/// is not in the list itself, because it never joined or because its key
/// was removed, trusts nobody by it. Nor does one whose list is unreadable.
pub fn trusts(log: &Log, me: &str, key: &str, verify: Verify) -> Option<Member> {
    let members = members(log, verify).ok()??;
    members.trusts(me)?;
    members.trusts(key).cloned()
}

/// A hash of the root and the ids of the records held for it: two desks
/// with the same digest have nothing to send each other.
pub fn digest(log: &Log) -> Option<String> {
    let held = log.read(&StreamId::Room, held).ok()??;
    let mut hash = Sha256::new();
    hash.update(held.root?);
    let ids: BTreeSet<String> = held.records.iter().filter_map(record_id).collect();
    for id in ids {
        hash.update(b"\n");
        hash.update(id);
    }
    Some(format!("{:x}", hash.finalize()))
}

fn append(log: &Log, events: &[Value]) -> Result<(), String> {
    for event in events {
        log.append(&StreamId::Room, event)
            .map_err(|e| e.to_string())?;
    }
    log.sync(&StreamId::Room).map_err(|e| e.to_string())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn stored_event(id: &str, record: &SpaceMemberRecord) -> Value {
    json!({"id": event_id(id), "kind": KIND, "record": record, "ts": now()})
}

fn pin_event(space: &str, root: &str) -> Value {
    json!({"id": format!("{ROOT_KIND}:{space}"), "kind": ROOT_KIND, "root": root, "ts": now()})
}

/// Founds this desk's Space's list on `root`, the desk's own self-signed
/// desktop record, and pins it. Founding again on the same root changes
/// nothing; a Space that has a root never takes another.
pub fn found(log: &Log, root: &SpaceMemberRecord, verify: Verify) -> Result<Members, String> {
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let held = strict(log)?.ok_or(NOT_IN_SPACE)?;
    let id = record_id(root).ok_or("This is not a Space record.")?;
    if held.root.as_ref().is_some_and(|pinned| *pinned != id) {
        return Err(OTHER_ROOT.into());
    }
    let mut records = held.records;
    let kept = records.len();
    if records
        .iter()
        .all(|record| record_id(record).as_ref() != Some(&id))
    {
        records.push(root.clone());
    }
    let members = evaluate(&held.space, &id, &records, verify);
    if !members.records.contains_key(&id) {
        return Err("Only a desktop can start a Space’s member list.".into());
    }
    let mut events = Vec::new();
    if records.len() > kept {
        events.push(stored_event(&id, root));
    }
    if held.root.is_none() {
        events.push(pin_event(&held.space, &id));
    }
    if !events.is_empty() {
        append(log, &events)?;
    }
    Ok(members)
}

/// Membership writers come first. Settings, work cards and Home recheck
/// owner authority under this lock. Admission must therefore take the same
/// order: members::WRITE, Remote.state, linked::RECORDS, spaces::WRITE.
/// Bind the log to the guard so neither joining nor leaving can skip it.
pub struct Admission<'a> {
    log: &'a Log,
    _writer: std::sync::MutexGuard<'static, ()>,
}

impl Admission<'_> {
    pub(crate) fn log(&self) -> &Log {
        self.log
    }
}

pub fn hold_admission(log: &Log) -> Admission<'_> {
    Admission {
        log,
        _writer: hold_updates(),
    }
}

/// Keep the link pinned from authorization through append, so a concurrent
/// unlink cannot revoke the proof between the two.
pub fn admit_checked(
    admission: &Admission<'_>,
    me: &str,
    verify: Verify,
    prepare: impl FnOnce(&Members) -> Result<Option<SpaceMemberRecord>, String>,
) -> Result<(Members, Change), String> {
    let log = admission.log;
    let _links = crate::linked::records_held();
    let held = strict(log)?.ok_or(NOT_IN_SPACE)?;
    let root = held.root.clone().ok_or(NOT_IN_SPACE)?;
    let before = evaluate(&held.space, &root, &held.records, verify);
    if before.trusts(me).is_none() {
        return Err(NOT_IN_SPACE.into());
    }
    let Some(record) = prepare(&before)? else {
        return Ok((before, Change::default()));
    };
    let (after, change, events) = union(&held, &root, &before, vec![record], me, verify);
    if !change.stored && change.full {
        return Err(FULL.into());
    }
    if !change.stored {
        return Err("This desk cannot change this Space.".into());
    }
    append(log, &events)?;
    Ok((after, change))
}

/// Joins this desk to a Space under both the admission and link locks,
/// running `authorize` before any write. If `snapshot` verifies against the current
/// snapshot (or the newly joined `after` members when none exists), it is
/// appended atomically with the root pin and membership records; invalid or
/// unchanged snapshots are skipped without failing the valid v1 join.
pub fn join_checked(
    admission: &Admission<'_>,
    me: &SpaceMemberSubject,
    root: &str,
    records: Vec<SpaceMemberRecord>,
    snapshot: Option<&SpaceSnapshot>,
    verify: Verify,
    authorize: impl FnOnce() -> Result<(), String>,
) -> Result<(Change, bool), String> {
    let log = admission.log;
    let _links = crate::linked::records_held();
    authorize()?;
    let room_events = log
        .try_load_strict(&StreamId::Room)
        .map_err(|e| e.to_string())?;
    let held = held(&room_events)?.ok_or(NOT_IN_SPACE)?;
    if held.root.as_ref().is_some_and(|pinned| pinned != root) {
        return Err(OTHER_ROOT.into());
    }
    let before = evaluate(&held.space, root, &held.records, verify);
    let (after, change, mut events) = union(&held, root, &before, records, &me.key, verify);
    let admitted = after.trusts(&me.key).is_some_and(|member| {
        member.subject.id == me.id
            && member.subject.sign_key == me.sign_key
            && member.subject.kind == me.kind
    });
    if !admitted {
        return Err("This desk was not added to that Space.".into());
    }
    if held.root.is_none() {
        events.push(pin_event(&held.space, root));
    }
    let mut snapshot_updated = false;
    if let Some(snap) = snapshot
        && let Ok(current) = snapshot::read_snapshot(&room_events, verify)
    {
        let bootstrap = if current.is_none() {
            snapshot_members(&after)
        } else {
            Vec::new()
        };
        if verify_snapshot(
            current.as_ref(),
            &bootstrap,
            snap,
            &held.space,
            root,
            verify,
        ) == Ok(SnapshotOutcome::Updated)
        {
            events.push(snapshot::snapshot_event(&held.space, snap));
            snapshot_updated = true;
        }
    }
    if !events.is_empty() {
        append(log, &events)?;
    }
    Ok((change, snapshot_updated))
}

/// The only way this desk becomes a member of a list it did not found, and
/// so only ever called from a pairing this desk took part in: `root` is the
/// root both ends stated inside that pairing's channel, `records` the list
/// the admitting desk handed over with its admission of this desk, and `me`
/// this desk as its own admission must name it. Nothing is pinned or stored
/// unless that admission stands.
pub fn join(
    log: &Log,
    me: &SpaceMemberSubject,
    root: &str,
    records: Vec<SpaceMemberRecord>,
    verify: Verify,
) -> Result<Change, String> {
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let held = strict(log)?.ok_or(NOT_IN_SPACE)?;
    if held.root.as_ref().is_some_and(|pinned| pinned != root) {
        return Err(OTHER_ROOT.into());
    }
    let before = evaluate(&held.space, root, &held.records, verify);
    let (after, change, mut events) = union(&held, root, &before, records, &me.key, verify);
    let admitted = after.trusts(&me.key).is_some_and(|member| {
        member.subject.id == me.id
            && member.subject.sign_key == me.sign_key
            && member.subject.kind == me.kind
    });
    if !admitted {
        return Err("This desk was not added to that Space.".into());
    }
    if held.root.is_none() {
        events.push(pin_event(&held.space, root));
    }
    if !events.is_empty() {
        append(log, &events)?;
    }
    Ok(change)
}

/// Adds records to this desk's list: its own as it signs them, and another
/// member's as sync hands them over. The caller takes them only from a
/// channel whose peer [`trusts`] names. A desk that is not a member already
/// merges nothing, so a record about this desk can never put it in a Space.
/// `me` is this desk's Noise key.
pub fn merge(
    log: &Log,
    me: &str,
    incoming: Vec<SpaceMemberRecord>,
    verify: Verify,
) -> Result<Change, String> {
    merge_if(log, me, incoming, verify, &|_| Ok(()))
}

/// [`merge`], once `may` has said yes to the list the records are merged
/// into, read under the same lock they are written under: what a change
/// made for someone else (a seat from another device) is checked against,
/// so the list it is judged by is the list it is committed to.
pub fn merge_if(
    log: &Log,
    me: &str,
    incoming: Vec<SpaceMemberRecord>,
    verify: Verify,
    may: &dyn Fn(&Members) -> Result<(), String>,
) -> Result<Change, String> {
    let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let held = strict(log)?.ok_or(NOT_IN_SPACE)?;
    let root = held.root.clone().ok_or(NOT_IN_SPACE)?;
    let before = evaluate(&held.space, &root, &held.records, verify);
    if before.trusts(me).is_none() {
        return Err(NOT_IN_SPACE.into());
    }
    may(&before)?;
    let (_, change, events) = union(&held, &root, &before, incoming, me, verify);
    if !events.is_empty() {
        append(log, &events)?;
    }
    Ok(change)
}

/// The list with `incoming` added, what that changes, and the events that
/// store it. A record is stored only if it is in the chain, and a removal
/// is stored before anything else is refused for want of room.
fn union(
    held: &Held,
    root: &str,
    before: &Members,
    incoming: Vec<SpaceMemberRecord>,
    me: &str,
    verify: Verify,
) -> (Members, Change, Vec<Value>) {
    let offered: Vec<Option<String>> = incoming.iter().map(record_id).collect();
    // A Space setting's counter may run only so far ahead of this desk's
    // clock, so no member can leave a value nobody outranks. Judged by the
    // clock, never by what this desk happens to hold, so a desk that was
    // off or joins takes the same record a desk that was on did: one still
    // ahead is taken when a later sync offers it again.
    let reach = u64::try_from(now())
        .unwrap_or(0)
        .saturating_add(SPACE_SETTING_AHEAD_MS);
    let mut all = held.records.clone();
    all.extend(
        incoming
            .into_iter()
            .filter(|record| space_setting(record).is_none() || record.seq <= reach),
    );
    let mut after = evaluate(&held.space, root, &all, verify);
    let is_new = |id: &String| !before.records.contains_key(id);
    let is_removal = |record: &SpaceMemberRecord| record.record_type == SpaceMemberType::Remove;
    // What a record is counted against: removals, the settings the Space
    // keeps, and everything else, each with its own room.
    let quota = |record: &SpaceMemberRecord| {
        if is_removal(record) {
            0
        } else if space_setting(record).is_some() {
            1
        } else {
            2
        }
    };
    // A Space setting counts against its room while its signer is a member:
    // what a removed desk signed is bounded by the admissions it had, and
    // never crowds out a change by a desk still in the Space.
    let signer_in = |members: &Members, record: &SpaceMemberRecord| {
        text(record, "signerAdmission").is_some_and(|admission| {
            members
                .records
                .get(admission)
                .and_then(|signer| members.trusts(&signer.subject.key))
                .is_some_and(|member| member.admission == admission)
        })
    };
    let count = |members: &Members, of: u8| {
        members
            .records
            .values()
            .filter(|record| quota(record) == of && (of != 1 || signer_in(members, record)))
            .count()
    };
    // A removal of someone who is a member now is never refused for room,
    // and is not counted against it as it arrives: otherwise a member could
    // fill the list with removals of keys nobody holds and never be removed
    // itself. Only an admission makes a member, so these are bounded too.
    let of_a_member = |id: &String, record: &SpaceMemberRecord| {
        is_new(id) && is_removal(record) && before.trusts(&record.subject.key).is_some()
    };
    let removals = after
        .records
        .iter()
        .filter(|(id, record)| is_removal(record) && !of_a_member(id, record))
        .count();
    let over = [
        (0, removals > REMOVALS_MAX),
        (1, count(&after, 1) > SPACE_SETTING_RECORDS_MAX),
        (2, count(&after, 2) > RECORDS_MAX),
    ];
    // A previous member removal may already have put the list over
    // quota. Report full only when this merge actually refuses a record.
    let mut full = false;
    if over.iter().any(|(_, over)| *over) {
        // Leave out the new records of the kind there is no room for, then
        // ask again: a record signed under one left out goes with it, and a
        // held one that a refused change would have replaced stays.
        let kept: Vec<SpaceMemberRecord> = before
            .records
            .iter()
            .chain(after.records.iter().filter(|(id, record)| {
                is_new(id) && (of_a_member(id, record) || !over.contains(&(quota(record), true)))
            }))
            .map(|(_, record)| record.clone())
            .collect();
        let wanted = after;
        after = evaluate(&held.space, root, &kept, verify);
        full = wanted
            .records
            .keys()
            .any(|id| !after.records.contains_key(id));
    }
    // A Space setting replaced by its signer's later change leaves the
    // stream too, so two desks holding the same changes hold the same
    // records and their digests agree.
    let events: Vec<Value> = after
        .records
        .iter()
        .filter(|(id, _)| is_new(id))
        .map(|(id, record)| stored_event(id, record))
        .chain(
            before
                .records
                .keys()
                .filter(|id| !after.records.contains_key(*id))
                .map(|id| json!({"id": event_id(id), "kind": KIND, "deleted": true, "ts": now()})),
        )
        .collect();
    let dropped = offered
        .iter()
        .filter(|id| id.as_ref().is_none_or(|id| !after.records.contains_key(id)))
        .count();
    let joined = |now: &[Member], then: &[Member]| -> Vec<Member> {
        now.iter()
            .filter(|member| {
                then.iter().all(|was| {
                    (&was.subject.key, was.kind, &was.admission)
                        != (&member.subject.key, member.kind, &member.admission)
                })
            })
            .cloned()
            .collect()
    };
    let removed: Vec<String> = before
        .desks
        .iter()
        .chain(&before.devices)
        .filter(|was| {
            after
                .trusts(&was.subject.key)
                .is_none_or(|now| now.kind != was.kind || now.admission != was.admission)
        })
        .map(|member| member.subject.key.clone())
        .collect();
    let change = Change {
        desks: joined(&after.desks, &before.desks),
        devices: joined(&after.devices, &before.devices),
        removed_self: removed.iter().any(|key| key == me) && after.trusts(me).is_none(),
        removed,
        settings: after.comms != before.comms,
        stored: after.records.keys().any(is_new),
        dropped,
        full,
    };
    (after, change, events)
}

/// Drops the records this desk holds for the Space it is leaving, so that
/// coming back takes a new pairing. The pinned root stays, and this desk
/// never takes another root for that Space id, with one exception: a list
/// that never admitted a desk but this one was nobody else's, so its pin
/// goes too. That is the way out for a desk that founded a second root for
/// a Space another desk had founded already: it leaves, and is added from
/// that desk. `spaces::leave` holds the writer from the read through the
/// final Space change so a newly admitted member cannot escape this fold.
pub(crate) fn forget(
    admission: &Admission<'_>,
    events: &[Value],
    space: &str,
) -> Result<(), String> {
    let log = admission.log;
    let ours = |event: &&Value| {
        event["kind"] == KIND && event["deleted"] != true && event["record"]["space"] == space
    };
    let mut dropped: Vec<Value> = events
        .iter()
        .filter(ours)
        .map(|event| json!({"id": event["id"], "kind": KIND, "deleted": true, "ts": now()}))
        .collect();
    let desks: BTreeSet<&str> = events
        .iter()
        .filter(ours)
        .filter(|event| event["record"]["type"] == "desk")
        .filter_map(|event| event["record"]["subject"]["key"].as_str())
        .collect();
    let pin = format!("{ROOT_KIND}:{space}");
    let pinned = events
        .iter()
        .any(|event| event["id"] == pin.as_str() && event["deleted"] != true);
    if pinned && desks.len() <= 1 {
        dropped.push(json!({"id": pin, "kind": ROOT_KIND, "deleted": true, "ts": now()}));
    }
    if let Some(snapshot) = snapshot::delete_event(events, space) {
        dropped.push(snapshot);
    }
    for event in &dropped {
        log.append(&StreamId::Room, event)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
