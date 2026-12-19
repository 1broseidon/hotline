//! Compact signed `SpaceSnapshot` (format v2).
//!
//! Replaces unbounded append-only v1 `space_member` record logs for active Space
//! state and Relay edits while v1 records continue to be projected for older
//! phones during rolling upgrades.
//!
//! Rules:
//! - `root` is immutable once pinned.
//! - `epoch` strictly increases (`candidate.epoch > current.epoch`).
//! - Only an active `Desktop` member in the current snapshot (matching both
//!   `signer` id and `signer_key` Ed25519 public key) may sign a newer epoch.
//!   A `Server` may never sign a snapshot change; it still emits a signed v1
//!   self-leave record which an active desktop compiles into `epoch + 1`.
//! - Conflicting same-epoch snapshots (same `epoch`, different canonical id)
//!   and incomparable `(epoch, relay_seq, comms_seq)` forks are strictly
//!   rejected fail-closed (`SnapshotError::Conflict`): the current snapshot
//!   stays untouched until reconciled strictly above both epochs.

use super::{
    DESKS_MAX, DEVICES_MAX, Members, Verify, base64url, id_shaped, key_shaped, now, write_canonical,
};
use crate::{linked::plain, spaces};
use hotline_contract::{SnapshotMember, SpaceMemberKind, SpaceRelayOffer, SpaceSnapshot};
use hotline_store::log::{Log, StreamId};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::PoisonError;

/// Room-stream kind for the compact signed snapshot; event id is
/// `space_snapshot:<Space id>` so each Space keeps one folded record.
pub const SNAPSHOT_KIND: &str = "space_snapshot";
pub const SNAPSHOT_VERSION: u32 = 2;
pub const SNAPSHOT_BYTES_MAX: usize = 64 * 1024;
const SNAPSHOT_TAG: &[u8] = b"hotline-space-snapshot-v2\0";

/// Result of checking a candidate snapshot against the current snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotOutcome {
    /// Identical canonical snapshot at the same epoch.
    Unchanged,
    /// Valid newer snapshot stored (or initial `epoch: 1` snapshot).
    Updated,
}

/// Why a candidate `SpaceSnapshot` was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnapshotError {
    Invalid,
    OtherSpace,
    OtherRoot,
    Stale,
    /// The snapshots disagree at a shared revision or their counters diverge.
    /// Keep the current snapshot until a desktop reconciles both branches.
    Conflict,
    Unauthorized,
    BadSignature,
    Storage(String),
}

impl std::fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => f.write_str("This Space snapshot is invalid."),
            Self::OtherSpace => f.write_str("This snapshot belongs to another Space."),
            Self::OtherRoot => f.write_str("These desks belong to different Spaces."),
            Self::Stale => f.write_str("This Space snapshot is older than the current state."),
            Self::Conflict => {
                f.write_str("Conflicting Space snapshots; reconcile above both epochs.")
            }
            Self::Unauthorized => {
                f.write_str("Only an active desktop member can sign a Space snapshot.")
            }
            Self::BadSignature => f.write_str("This Space snapshot signature did not verify."),
            Self::Storage(message) => f.write_str(message),
        }
    }
}

impl From<SnapshotError> for String {
    fn from(error: SnapshotError) -> Self {
        error.to_string()
    }
}

/// Canonical bytes covered by a `SpaceSnapshot`'s Ed25519 signature.
///
/// Omits `sig` (and `relay.previous` when null, since `SpaceRelayOffer`
/// serializes `previous: None` as `null` while canonical JSON forbids null).
/// Verifies the canonical bytes round-trip back to the exact same struct.
pub fn snapshot_signed_bytes(snapshot: &SpaceSnapshot) -> Option<Vec<u8>> {
    let mut value = serde_json::to_value(snapshot).ok()?;
    let object = value.as_object_mut()?;
    object.remove("sig");
    if let Some(relay) = object.get_mut("relay").and_then(Value::as_object_mut)
        && relay.get("previous").is_some_and(Value::is_null)
    {
        relay.remove("previous");
    }
    let mut bytes = SNAPSHOT_TAG.to_vec();
    if !write_canonical(&value, &mut bytes) || bytes.len() > SNAPSHOT_BYTES_MAX {
        return None;
    }
    let mut parsed: Value = serde_json::from_slice(&bytes[SNAPSHOT_TAG.len()..]).ok()?;
    parsed
        .as_object_mut()?
        .insert("sig".into(), Value::String(snapshot.sig.clone()));
    let parsed: SpaceSnapshot = serde_json::from_value(parsed).ok()?;
    (parsed == *snapshot).then_some(bytes)
}

/// SHA-256 hex digest of a snapshot's canonical signed bytes.
pub fn snapshot_id(snapshot: &SpaceSnapshot) -> Option<String> {
    snapshot_signed_bytes(snapshot).map(|bytes| format!("{:x}", Sha256::digest(bytes)))
}

fn member_shaped(member: &SnapshotMember) -> bool {
    let named = member
        .name
        .as_ref()
        .is_none_or(|name| !name.is_empty() && plain(name, 48) == *name);
    let keys_ok = match member.kind {
        SpaceMemberKind::Desktop | SpaceMemberKind::Server => {
            member.sign_key.as_deref().is_some_and(key_shaped)
        }
        SpaceMemberKind::Phone => member.sign_key.is_none(),
    };
    !member.id.is_empty()
        && key_shaped(&member.key)
        && id_shaped(&member.admission)
        && named
        && keys_ok
}

/// Structural check before verifying signatures.
pub fn snapshot_shaped(snapshot: &SpaceSnapshot, space: &str, root: &str) -> bool {
    if snapshot.v != SNAPSHOT_VERSION
        || snapshot.space != space
        || snapshot.root != root
        || snapshot.epoch < 1
        || snapshot.signer.is_empty()
        || !key_shaped(&snapshot.signer_key)
        || !base64url(&snapshot.sig, 86)
        || snapshot.members.len() > DESKS_MAX + DEVICES_MAX
    {
        return false;
    }
    if let Some(relay) = &snapshot.relay
        && (relay.space != space
            || relay.root != root
            || relay.seq < 1
            || snapshot.relay_seq < relay.seq)
    {
        return false;
    }
    let mut keys = BTreeSet::new();
    let mut admissions = BTreeSet::new();
    let mut desks = 0usize;
    let mut devices = 0usize;
    for member in &snapshot.members {
        if !member_shaped(member)
            || !keys.insert(member.key.as_str())
            || !admissions.insert(member.admission.as_str())
        {
            return false;
        }
        if member.kind == SpaceMemberKind::Phone {
            devices += 1;
        } else {
            desks += 1;
        }
    }
    desks <= DESKS_MAX && devices <= DEVICES_MAX
}

fn active_desktop(members: &[SnapshotMember], signer: &str, signer_key: &str) -> bool {
    members.iter().any(|member| {
        member.kind == SpaceMemberKind::Desktop
            && member.id == signer
            && member.sign_key.as_deref() == Some(signer_key)
    })
}

/// An unrelated edit may advance the epoch on either branch. Each setting
/// must also advance its own revision to replace the value at that revision.
pub fn is_incomparable(current: &SpaceSnapshot, candidate: &SpaceSnapshot) -> bool {
    let (older, newer) = match current.epoch.cmp(&candidate.epoch) {
        std::cmp::Ordering::Less => (current, candidate),
        std::cmp::Ordering::Greater => (candidate, current),
        std::cmp::Ordering::Equal => {
            return matches!(
                (snapshot_id(current), snapshot_id(candidate)),
                (Some(cur_id), Some(cand_id)) if cur_id != cand_id
            );
        }
    };
    newer.relay_seq < older.relay_seq
        || newer.comms_seq < older.comms_seq
        || (newer.relay_seq == older.relay_seq && newer.relay != older.relay)
        || (newer.comms_seq == older.comms_seq && newer.comms != older.comms)
}

/// Verifies `candidate` against optional `current` state.
///
/// - When `current` is `None`: `candidate.epoch` must be `>= 1` (so
///   late-joining desks can adopt an established Space snapshot), and the
///   signer must be an active `Desktop` in `bootstrap` (never self-attested
///   from `candidate.members`).
/// - When `current` is `Some(cur)`: `space` and `root` must match; same epoch
///   with identical id is `Unchanged`, different id is `Conflict` (fail-closed);
///   incomparable `(epoch, relay_seq, comms_seq)` forks are `Conflict`;
///   dominated lower epoch is `Stale`; strictly higher epoch with
///   non-regressing `relay_seq` and `comms_seq` must be signed by an active
///   `Desktop` in `cur.members`.
pub fn verify_snapshot(
    current: Option<&SpaceSnapshot>,
    bootstrap: &[SnapshotMember],
    candidate: &SpaceSnapshot,
    space: &str,
    root: &str,
    verify: Verify,
) -> Result<SnapshotOutcome, SnapshotError> {
    if candidate.space != space {
        return Err(SnapshotError::OtherSpace);
    }
    if candidate.root != root {
        return Err(SnapshotError::OtherRoot);
    }
    if !snapshot_shaped(candidate, space, root) {
        return Err(SnapshotError::Invalid);
    }
    let bytes = snapshot_signed_bytes(candidate).ok_or(SnapshotError::Invalid)?;
    let authority = if let Some(cur) = current {
        if cur.space != candidate.space {
            return Err(SnapshotError::OtherSpace);
        }
        if cur.root != candidate.root {
            return Err(SnapshotError::OtherRoot);
        }
        if candidate.epoch == cur.epoch {
            let cur_id = snapshot_id(cur).ok_or(SnapshotError::Invalid)?;
            let cand_id = format!("{:x}", Sha256::digest(&bytes));
            return if cand_id == cur_id {
                Ok(SnapshotOutcome::Unchanged)
            } else {
                Err(SnapshotError::Conflict)
            };
        }
        if is_incomparable(cur, candidate) {
            return Err(SnapshotError::Conflict);
        }
        if candidate.epoch < cur.epoch {
            return Err(SnapshotError::Stale);
        }
        &cur.members
    } else {
        bootstrap
    };
    if !active_desktop(authority, &candidate.signer, &candidate.signer_key) {
        return Err(SnapshotError::Unauthorized);
    }
    if !verify(&candidate.signer_key, &bytes, &candidate.sig) {
        return Err(SnapshotError::BadSignature);
    }
    Ok(SnapshotOutcome::Updated)
}

/// Checks whether an incomparable snapshot fork is authentic (same
/// `space`/`root`, valid shape, incomparable `(epoch, relay_seq, comms_seq)`,
/// signed by an active `Desktop` in `current.members`, and valid Ed25519
/// signature). Used solely to gate deterministic reconciliation above all
/// counters — never weakens `verify_snapshot`.
pub fn verify_conflicting_snapshot(
    current: &SpaceSnapshot,
    candidate: &SpaceSnapshot,
    space: &str,
    root: &str,
    verify: Verify,
) -> bool {
    if candidate.space != space
        || candidate.root != root
        || !snapshot_shaped(candidate, space, root)
        || !is_incomparable(current, candidate)
    {
        return false;
    }
    let Some(bytes) = snapshot_signed_bytes(candidate) else {
        return false;
    };
    active_desktop(&current.members, &candidate.signer, &candidate.signer_key)
        && verify(&candidate.signer_key, &bytes, &candidate.sig)
}

/// Converts evaluated v1 `Members` into an unsigned `SpaceSnapshot` at
/// `epoch: 1` (preserving all active desks, phones, relay choice, and `comms`).
pub fn compile_snapshot(
    space: &str,
    members: &Members,
    relay: Option<SpaceRelayOffer>,
    signer: &super::Member,
) -> SpaceSnapshot {
    let mut rows: Vec<SnapshotMember> = members
        .desks
        .iter()
        .chain(&members.devices)
        .map(|member| SnapshotMember {
            id: member.subject.id.clone(),
            key: member.subject.key.clone(),
            sign_key: if member.kind == SpaceMemberKind::Phone {
                None
            } else {
                member.subject.sign_key.clone()
            },
            name: member.subject.name.clone(),
            kind: member.kind,
            admission: member.admission.clone(),
        })
        .collect();
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    let relay_seq = members
        .next_seq(super::RELAY)
        .unwrap_or(1)
        .saturating_sub(1)
        .max(relay.as_ref().map_or(0, |offer| offer.seq));
    let comms_seq = members
        .next_seq(super::COMMS)
        .unwrap_or(1)
        .saturating_sub(1);
    SpaceSnapshot {
        v: SNAPSHOT_VERSION,
        space: space.to_string(),
        root: members.root().to_string(),
        epoch: 1,
        members: rows,
        relay,
        relay_seq,
        comms_seq,
        comms: members.comms,
        signer: signer.subject.id.clone(),
        signer_key: signer.subject.sign_key.clone().unwrap_or_default(),
        sig: String::new(),
    }
}

/// Projects active member rows from evaluated v1 `Members` sorted by key.
pub fn snapshot_members(members: &Members) -> Vec<SnapshotMember> {
    let mut rows: Vec<SnapshotMember> = members
        .desks
        .iter()
        .chain(&members.devices)
        .map(|member| SnapshotMember {
            id: member.subject.id.clone(),
            key: member.subject.key.clone(),
            sign_key: if member.kind == SpaceMemberKind::Phone {
                None
            } else {
                member.subject.sign_key.clone()
            },
            name: member.subject.name.clone(),
            kind: member.kind,
            admission: member.admission.clone(),
        })
        .collect();
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    rows
}

fn event_id(space: &str) -> String {
    format!("{SNAPSHOT_KIND}:{space}")
}

pub(super) fn read_snapshot(
    events: &[Value],
    verify: Verify,
) -> Result<Option<SpaceSnapshot>, String> {
    let Some(space) = spaces::read(events)? else {
        return Ok(None);
    };
    let Some(held) = super::held(events)? else {
        return Ok(None);
    };
    let Some(root) = held.root else {
        return Ok(None);
    };
    let id = event_id(&space.id);
    let Some(event) = events.iter().find(|e| e["id"] == id.as_str()) else {
        return Ok(None);
    };
    if event["kind"] != SNAPSHOT_KIND || event["deleted"] == true {
        return Ok(None);
    }
    let snapshot: SpaceSnapshot = serde_json::from_value(event["snapshot"].clone())
        .map_err(|_| "This Space snapshot is unreadable.")?;
    if !snapshot_shaped(&snapshot, &space.id, &root) {
        return Err("This Space snapshot is invalid.".into());
    }
    let bytes = snapshot_signed_bytes(&snapshot).ok_or("This Space snapshot is invalid.")?;
    if !verify(&snapshot.signer_key, &bytes, &snapshot.sig) {
        return Err("This Space snapshot signature did not verify.".into());
    }
    Ok(Some(snapshot))
}

/// Loads and verifies this desk's stored `SpaceSnapshot`, if any.
pub fn load_snapshot(log: &Log, verify: Verify) -> Result<Option<SpaceSnapshot>, String> {
    log.read(&StreamId::Room, |events| read_snapshot(events, verify))
}

pub(super) fn snapshot_event(space: &str, candidate: &SpaceSnapshot) -> Value {
    json!({
        "id": event_id(space),
        "kind": SNAPSHOT_KIND,
        "snapshot": candidate,
        "ts": now(),
    })
}

/// Verifies and stores `candidate` as the Space's current `SpaceSnapshot`.
/// Enforces immutable `root`, strict `epoch` monotonicity, active desktop
/// signer authorization, and fail-closed conflict rejection.
pub fn store_snapshot(
    log: &Log,
    candidate: &SpaceSnapshot,
    verify: Verify,
) -> Result<SnapshotOutcome, SnapshotError> {
    let _guard = super::WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let events = log
        .try_load_strict(&StreamId::Room)
        .map_err(|e| SnapshotError::Storage(e.to_string()))?;
    let space = spaces::read(&events)
        .map_err(SnapshotError::Storage)?
        .ok_or(SnapshotError::OtherSpace)?;
    let held = super::held(&events)
        .map_err(SnapshotError::Storage)?
        .ok_or(SnapshotError::OtherSpace)?;
    let root = held.root.ok_or(SnapshotError::OtherRoot)?;
    let current = read_snapshot(&events, verify).map_err(SnapshotError::Storage)?;
    let bootstrap = if current.is_none() {
        let v1 = super::evaluate(&space.id, &root, &held.records, verify);
        snapshot_members(&v1)
    } else {
        Vec::new()
    };
    let outcome = verify_snapshot(
        current.as_ref(),
        &bootstrap,
        candidate,
        &space.id,
        &root,
        verify,
    )?;
    if outcome == SnapshotOutcome::Updated {
        let event = snapshot_event(&space.id, candidate);
        super::append(log, &[event]).map_err(SnapshotError::Storage)?;
    }
    Ok(outcome)
}

/// Event that clears a Space's stored snapshot when leaving the Space.
pub(super) fn delete_event(events: &[Value], space: &str) -> Option<Value> {
    let id = event_id(space);
    events
        .iter()
        .any(|event| event["id"] == id.as_str() && event["deleted"] != true)
        .then(|| json!({"id": id, "kind": SNAPSHOT_KIND, "deleted": true, "ts": now()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_A: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const KEY_B: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBg";
    const SIG_OK: &str =
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const HEX_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HEX_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn desktop(id: &str, key: &str, admission: &str) -> SnapshotMember {
        SnapshotMember {
            id: id.into(),
            key: key.into(),
            sign_key: Some(key.into()),
            name: Some(id.into()),
            kind: SpaceMemberKind::Desktop,
            admission: admission.into(),
        }
    }

    fn snap(epoch: u64, root: &str, signer: &str, signer_key: &str) -> SpaceSnapshot {
        SpaceSnapshot {
            v: SNAPSHOT_VERSION,
            space: "space-1".into(),
            root: root.into(),
            epoch,
            members: vec![desktop("studio", KEY_A, HEX_A)],
            relay: Some(SpaceRelayOffer {
                space: "space-1".into(),
                root: root.into(),
                seq: 1,
                previous: None,
                owner: HEX_A.into(),
                desk_id: "studio".into(),
                key: KEY_A.into(),
                admission: HEX_A.into(),
                base: "https://relay.example.com".into(),
                sig: SIG_OK.into(),
            }),
            relay_seq: 1,
            comms_seq: 0,
            comms: true,
            signer: signer.into(),
            signer_key: signer_key.into(),
            sig: SIG_OK.into(),
        }
    }

    #[test]
    fn canonical_bytes_strip_null_relay_previous_and_round_trip() {
        let s = snap(1, HEX_A, "studio", KEY_A);
        let bytes = snapshot_signed_bytes(&s).expect("round trip with previous: None");
        assert!(bytes.starts_with(SNAPSHOT_TAG));
        assert!(!String::from_utf8_lossy(&bytes).contains("null"));
    }

    #[test]
    fn verify_rejects_other_root_bad_sig_non_member_and_same_epoch_conflict() {
        let allow = |key: &str, _msg: &[u8], _sig: &str| key == KEY_A;
        let bootstrap = vec![desktop("studio", KEY_A, HEX_A)];
        let e1 = snap(1, HEX_A, "studio", KEY_A);
        assert_eq!(
            verify_snapshot(None, &bootstrap, &e1, "space-1", HEX_A, &allow).unwrap(),
            SnapshotOutcome::Updated
        );
        // Late-joining desktop can adopt an epoch > 1 snapshot signed by a bootstrap desktop.
        let e5 = snap(5, HEX_A, "studio", KEY_A);
        assert_eq!(
            verify_snapshot(None, &bootstrap, &e5, "space-1", HEX_A, &allow).unwrap(),
            SnapshotOutcome::Updated
        );
        // Initial snapshot cannot self-attest a forged signer absent from bootstrap desktops.
        let mut forged = snap(1, HEX_A, "srv", KEY_B);
        forged.members.push(desktop("srv", KEY_B, HEX_B));
        assert_eq!(
            verify_snapshot(None, &bootstrap, &forged, "space-1", HEX_A, &|_, _, _| true)
                .unwrap_err(),
            SnapshotError::Unauthorized
        );
        assert_eq!(
            verify_snapshot(Some(&e1), &[], &e1, "space-1", HEX_A, &allow).unwrap(),
            SnapshotOutcome::Unchanged
        );
        let other_root = snap(2, HEX_B, "studio", KEY_A);
        assert_eq!(
            verify_snapshot(Some(&e1), &[], &other_root, "space-1", HEX_A, &allow).unwrap_err(),
            SnapshotError::OtherRoot
        );
        let mut bad_epoch = e1.clone();
        bad_epoch.epoch = 2;
        bad_epoch.comms = false;
        bad_epoch.comms_seq += 1;
        assert_eq!(
            verify_snapshot(Some(&e1), &[], &bad_epoch, "space-1", HEX_A, &|_, _, _| {
                false
            })
            .unwrap_err(),
            SnapshotError::BadSignature
        );
        let mut conflict = e1.clone();
        conflict.comms = false;
        assert_eq!(
            verify_snapshot(Some(&e1), &[], &conflict, "space-1", HEX_A, &allow).unwrap_err(),
            SnapshotError::Conflict
        );
        let mut outsider = e1.clone();
        outsider.epoch = 2;
        outsider.signer = "outsider".into();
        outsider.signer_key = KEY_B.into();
        assert_eq!(
            verify_snapshot(Some(&e1), &[], &outsider, "space-1", HEX_A, &|_, _, _| true)
                .unwrap_err(),
            SnapshotError::Unauthorized
        );
        let mut e2_server = e1;
        e2_server.members.push(SnapshotMember {
            id: "srv".into(),
            key: KEY_B.into(),
            sign_key: Some(KEY_B.into()),
            name: Some("srv".into()),
            kind: SpaceMemberKind::Server,
            admission: HEX_B.into(),
        });
        let mut by_server = e2_server.clone();
        by_server.epoch = 2;
        by_server.signer = "srv".into();
        by_server.signer_key = KEY_B.into();
        assert_eq!(
            verify_snapshot(
                Some(&e2_server),
                &[],
                &by_server,
                "space-1",
                HEX_A,
                &|_, _, _| true
            )
            .unwrap_err(),
            SnapshotError::Unauthorized
        );
    }

    #[test]
    fn relay_seq_is_monotonic_and_conflicting_snapshot_requires_authentic_desktop() {
        let allow = |key: &str, _msg: &[u8], _sig: &str| key == KEY_A || key == KEY_B;
        let mut e1 = snap(1, HEX_A, "studio", KEY_A);
        e1.members.push(desktop("mini", KEY_B, HEX_B));
        e1.relay_seq = 3;
        if let Some(relay) = e1.relay.as_mut() {
            relay.seq = 3;
        }
        assert!(snapshot_shaped(&e1, "space-1", HEX_A));

        let mut bad_relay_seq = e1.clone();
        bad_relay_seq.relay_seq = 2;
        assert!(!snapshot_shaped(&bad_relay_seq, "space-1", HEX_A));

        let mut zero_offer_seq = e1.clone();
        zero_offer_seq.relay.as_mut().unwrap().seq = 0;
        assert!(!snapshot_shaped(&zero_offer_seq, "space-1", HEX_A));

        let mut regressed = e1.clone();
        regressed.epoch = 2;
        regressed.relay = None;
        regressed.relay_seq = 2;
        assert!(is_incomparable(&e1, &regressed));
        assert!(is_incomparable(&regressed, &e1));
        assert_eq!(
            verify_snapshot(Some(&e1), &[], &regressed, "space-1", HEX_A, &allow).unwrap_err(),
            SnapshotError::Conflict
        );
        // Reverse direction (lower epoch, higher relay_seq) is also a Conflict.
        assert_eq!(
            verify_snapshot(Some(&regressed), &[], &e1, "space-1", HEX_A, &allow).unwrap_err(),
            SnapshotError::Conflict
        );
        // Dominated rollback (lower epoch, equal or lower relay_seq) remains Stale.
        let mut dominated = e1.clone();
        dominated.epoch = 1;
        dominated.relay = None;
        dominated.relay_seq = 1;
        let mut cur_e2 = e1.clone();
        cur_e2.epoch = 2;
        assert!(!is_incomparable(&cur_e2, &dominated));
        assert_eq!(
            verify_snapshot(Some(&cur_e2), &[], &dominated, "space-1", HEX_A, &allow).unwrap_err(),
            SnapshotError::Stale
        );
        assert!(!verify_conflicting_snapshot(
            &cur_e2, &dominated, "space-1", HEX_A, &allow
        ));

        let mut valid_conflict = e1.clone();
        valid_conflict.comms = false;
        valid_conflict.signer = "mini".into();
        valid_conflict.signer_key = KEY_B.into();
        assert!(verify_conflicting_snapshot(
            &e1,
            &valid_conflict,
            "space-1",
            HEX_A,
            &allow
        ));
        assert!(!verify_conflicting_snapshot(
            &e1, &e1, "space-1", HEX_A, &allow
        ));
        assert!(!verify_conflicting_snapshot(
            &e1,
            &valid_conflict,
            "space-1",
            HEX_A,
            &|_, _, _| false
        ));
        // A roster edit on either fork cannot resolve incompatible setting
        // values at the same setting revision, even at a higher epoch.
        let mut later_off = valid_conflict;
        later_off.epoch = 2;
        let mut later_clear = e1.clone();
        later_clear.epoch = 2;
        later_clear.relay = None;
        for fork in [&later_off, &later_clear] {
            for (held, incoming) in [(&e1, fork), (fork, &e1)] {
                assert_eq!(
                    verify_snapshot(Some(held), &[], incoming, "space-1", HEX_A, &allow),
                    Err(SnapshotError::Conflict)
                );
                assert!(verify_conflicting_snapshot(
                    held, incoming, "space-1", HEX_A, &allow
                ));
            }
        }
        later_off.comms_seq += 1;
        assert!(!verify_conflicting_snapshot(
            &e1, &later_off, "space-1", HEX_A, &allow
        ));

        // Divergent (epoch, comms_seq) is incomparable in both directions,
        // while a dominated lower-epoch snapshot remains Stale.
        let mut comms_ahead = e1.clone();
        comms_ahead.epoch = 1;
        comms_ahead.comms = false;
        comms_ahead.comms_seq = 2;
        let mut epoch_ahead = e1.clone();
        epoch_ahead.epoch = 2;
        epoch_ahead.comms = true;
        epoch_ahead.comms_seq = 1;
        assert!(is_incomparable(&epoch_ahead, &comms_ahead));
        assert!(is_incomparable(&comms_ahead, &epoch_ahead));
        assert_eq!(
            verify_snapshot(
                Some(&epoch_ahead),
                &[],
                &comms_ahead,
                "space-1",
                HEX_A,
                &allow
            )
            .unwrap_err(),
            SnapshotError::Conflict
        );
        assert_eq!(
            verify_snapshot(
                Some(&comms_ahead),
                &[],
                &epoch_ahead,
                "space-1",
                HEX_A,
                &allow
            )
            .unwrap_err(),
            SnapshotError::Conflict
        );
        let mut dominated_comms = e1.clone();
        dominated_comms.epoch = 1;
        dominated_comms.relay = None;
        dominated_comms.relay_seq = 1;
        dominated_comms.comms_seq = 0;
        assert!(!is_incomparable(&epoch_ahead, &dominated_comms));
        assert_eq!(
            verify_snapshot(
                Some(&epoch_ahead),
                &[],
                &dominated_comms,
                "space-1",
                HEX_A,
                &allow
            )
            .unwrap_err(),
            SnapshotError::Stale
        );
        assert!(!verify_conflicting_snapshot(
            &epoch_ahead,
            &dominated_comms,
            "space-1",
            HEX_A,
            &allow
        ));
    }
}
