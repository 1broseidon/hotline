//! This desk's part in its Space's member list: the Ed25519 key it signs
//! with, the records it signs, and the list as a window or a phone reads it.
//! The rules that say who is in the Space are `hotline_room::members`; this
//! file gives them the signature check and this desk's keys.
//!
//! Nothing here opens a socket or seats anyone. Pairing calls `join_proof`
//! and `admit_member`, sync calls `merge_members`, and a handshake asks
//! `member` whom it is talking to.

use super::{Remote, desktop_name, lock, message, now};
use crate::contract::{
    SnapshotMember, SpaceDesk, SpaceDeskState, SpaceDevice, SpaceMemberKind, SpaceMemberRecord,
    SpaceMemberSubject, SpaceMemberType, SpaceMembers, SpaceMembersAnswer, SpaceSnapshot,
};
use crate::members::{self as list, Change, Member, Members, NOT_IN_SPACE};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

const JOIN_TAG: &[u8] = b"hotline-space-join-v1\0";

#[derive(Serialize, Deserialize)]
struct SigningKey {
    pkcs8: Vec<u8>,
}

/// Whether `sig` is `sign_key`'s Ed25519 signature over `message`, both as
/// a record carries them. This is the check the member list is read with.
pub fn verify(sign_key: &str, message: &[u8], sig: &str) -> bool {
    let (Ok(key), Ok(sig)) = (
        URL_SAFE_NO_PAD.decode(sign_key),
        URL_SAFE_NO_PAD.decode(sig),
    ) else {
        return false;
    };
    UnparsedPublicKey::new(&ED25519, key)
        .verify(message, &sig)
        .is_ok()
}

/// A joining desk's word, given inside the pairing channel, that the signing
/// key it names is its own and that it is joining this Space through this
/// admitter: its signature over the tag, the Space id and both Noise keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinProof {
    pub sign_key: String,
    pub sig: String,
}

// A Space id and a base64url key hold no zero byte, so the parts cannot run
// into each other.
fn join_message(space: &str, joiner_key: &str, admitter_key: &str) -> Vec<u8> {
    let mut message = JOIN_TAG.to_vec();
    for part in [space, joiner_key, admitter_key] {
        message.extend_from_slice(part.as_bytes());
        message.push(0);
    }
    message
}

/// What the admitting desk checks before it signs an admission carrying the
/// joiner's signing key. The two Noise keys are the channel's own, never
/// ones a message names.
pub fn verify_join_proof(
    proof: &JoinProof,
    space: &str,
    joiner_key: &str,
    admitter_key: &str,
) -> bool {
    verify(
        &proof.sign_key,
        &join_message(space, joiner_key, admitter_key),
        &proof.sig,
    )
}

impl Remote {
    /// This desk's signing key, made the first time it is needed. Never
    /// replaced: an unreadable one is an error, and a desk that has pinned a
    /// Space's root and lost the key must have its secret store restored,
    /// because every desk of that Space knows it by the old one.
    pub(super) fn signing_key(&self) -> Result<Ed25519KeyPair, String> {
        // First use is serialized as the Noise identity's is.
        let _state = lock(&self.state);
        let bytes = if let Some(bytes) = self.sign_identity.read().map_err(message)? {
            serde_json::from_slice::<SigningKey>(&bytes)
                .map_err(message)?
                .pkcs8
        } else {
            let pinned = self.agents().is_ok_and(|agents| {
                !agents
                    .log
                    .of_kinds(&crate::log::StreamId::Room, &[list::ROOT_KIND])
                    .is_empty()
            });
            if pinned {
                return Err(
                    "The signing identity is missing; restore its secret store before changing this Space."
                        .into(),
                );
            }
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .map_err(|_| "Could not make a signing key.")?
                .as_ref()
                .to_vec();
            self.sign_identity
                .write(
                    &serde_json::to_vec(&SigningKey {
                        pkcs8: pkcs8.clone(),
                    })
                    .map_err(message)?,
                )
                .map_err(message)?;
            pkcs8
        };
        Ok(
            Ed25519KeyPair::from_pkcs8(&bytes)
                .map_err(|_| "The signing identity is unreadable.")?,
        )
    }

    fn member_key(&self) -> Result<String, String> {
        Ok(URL_SAFE_NO_PAD.encode(self.noise_keys()?.1))
    }

    /// This desk as a record about it says: what it hands an admitting desk,
    /// and what its own admission must name for it to join. A served desk
    /// is a server, which the kind makes a link seat and nothing more.
    pub fn member_subject(&self) -> Result<SpaceMemberSubject, String> {
        let name = crate::linked::plain(&desktop_name(), 48);
        Ok(SpaceMemberSubject {
            id: self.status_desktop_id(),
            key: self.member_key()?,
            sign_key: Some(URL_SAFE_NO_PAD.encode(self.signing_key()?.public_key())),
            name: (!name.is_empty()).then_some(name),
            reach: None,
            kind: Some(if self.served.is_some() {
                SpaceMemberKind::Server
            } else {
                SpaceMemberKind::Desktop
            }),
        })
    }

    /// This desk's proof for the desk admitting it to `space`, whose Noise
    /// key the pairing channel gave.
    pub fn join_proof(&self, space: &str, admitter_key: &str) -> Result<JoinProof, String> {
        let key = self.signing_key()?;
        let message = join_message(space, &self.member_key()?, admitter_key);
        Ok(JoinProof {
            sign_key: URL_SAFE_NO_PAD.encode(key.public_key()),
            sig: URL_SAFE_NO_PAD.encode(key.sign(&message)),
        })
    }

    /// A desk id made when this Remote first opened is written down before
    /// a record names it, as signer or as subject: a record outlives the run
    /// that made it. Every record this desk signs passes through here
    /// ([`Self::signed`]), and a joining desk calls it before it says who
    /// it is.
    pub(super) fn keep_desk_id(&self) -> Result<(), String> {
        let state = lock(&self.state);
        if self.root.join("remote.json").exists() {
            return Ok(());
        }
        self.save(&state.saved)
    }

    fn signed_with_key(
        signing_key: &Ed25519KeyPair,
        mut record: SpaceMemberRecord,
    ) -> Result<SpaceMemberRecord, String> {
        let mut nonce = [0u8; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| "Could not sign this record.")?;
        record
            .ext
            .insert("nonce".into(), URL_SAFE_NO_PAD.encode(nonce).into());
        record.ext.insert(
            "signerKey".into(),
            URL_SAFE_NO_PAD.encode(signing_key.public_key()).into(),
        );
        let bytes = list::signed_bytes(&record).ok_or("This record cannot be signed.")?;
        record.sig = URL_SAFE_NO_PAD.encode(signing_key.sign(&bytes));
        Ok(record)
    }

    pub(in crate::remote) fn signed(
        &self,
        record: SpaceMemberRecord,
    ) -> Result<SpaceMemberRecord, String> {
        self.keep_desk_id()?;
        let key = self.signing_key()?;
        Self::signed_with_key(&key, record)
    }

    pub(super) fn list(&self) -> Result<Members, String> {
        list::members(&self.agents()?.log, &verify)?.ok_or_else(|| NOT_IN_SPACE.into())
    }

    /// Lock-free record signing using pre-loaded identity and signing key so
    /// callers holding `members::WRITE`, `Remote.state`, and `linked::RECORDS`
    /// never re-lock `Remote.state`.
    #[expect(
        clippy::too_many_arguments,
        reason = "takes pre-loaded subject and signing key to preserve WRITE -> Remote.state -> RECORDS lock order"
    )]
    pub(super) fn sign_member_with_keys(
        me: &SpaceMemberSubject,
        signing_key: &Ed25519KeyPair,
        space_id: &str,
        members: &Members,
        record_type: SpaceMemberType,
        subject: SpaceMemberSubject,
        mut ext: Map<String, Value>,
        allow_readmission: bool,
    ) -> Result<SpaceMemberRecord, String> {
        let signer = members
            .signs_as(&me.key, me.sign_key.as_deref().unwrap_or_default())
            .ok_or(NOT_IN_SPACE)?;
        let admits = matches!(record_type, SpaceMemberType::Desk | SpaceMemberType::Device);
        if admits {
            if members.trusts(&subject.key).is_none() {
                list::has_room(members, subject.kind.ok_or("This record names no kind.")?)?;
            }
            let after = members.removals_of(&subject.key);
            if !after.is_empty() {
                if !allow_readmission {
                    return Err("That desk was removed from this Space.".into());
                }
                ext.insert("after".into(), json!(after));
            }
        }
        let seq = if record_type == SpaceMemberType::Setting {
            members
                .next_seq(&subject.id)
                .ok_or("This setting can no longer be changed.")?
        } else {
            0
        };
        ext.insert("root".into(), members.root().into());
        ext.insert("signerAdmission".into(), signer.admission.into());
        Self::signed_with_key(
            signing_key,
            SpaceMemberRecord {
                v: 1,
                space: space_id.to_string(),
                record_type,
                subject,
                // As its admission names this desk, which is what a reader checks.
                signer: signer.subject.id,
                seq,
                ts: now(),
                ext,
                sig: String::new(),
            },
        )
    }

    /// Signs one record against the already-loaded `members` snapshot without
    /// re-reading from disk. When `allow_readmission` is `false` (automatic
    /// promotion), any existing removal for the subject fails closed instead
    /// of emitting `ext.after`.
    pub(super) fn sign_member_in(
        &self,
        space_id: &str,
        members: &Members,
        record_type: SpaceMemberType,
        subject: SpaceMemberSubject,
        ext: Map<String, Value>,
        allow_readmission: bool,
    ) -> Result<SpaceMemberRecord, String> {
        self.keep_desk_id()?;
        let me = self.member_subject()?;
        let signing_key = self.signing_key()?;
        Self::sign_member_with_keys(
            &me,
            &signing_key,
            space_id,
            members,
            record_type,
            subject,
            ext,
            allow_readmission,
        )
    }

    /// Signs one record of this desk's Space's list, under this desk's own
    /// admission. An admission names every removal of its subject's key this
    /// desk holds, so it must only ever be signed for a pairing the person
    /// just confirmed; a removal's `ext` carries its `keeps`. The record is
    /// not stored: `merge_members` does that.
    pub fn sign_member(
        &self,
        record_type: SpaceMemberType,
        subject: SpaceMemberSubject,
        ext: Map<String, Value>,
    ) -> Result<SpaceMemberRecord, String> {
        let agents = self.agents()?;
        let space = crate::spaces::stored(&agents.log)?.ok_or(NOT_IN_SPACE)?;
        let members = self.list()?;
        self.sign_member_in(&space.id, &members, record_type, subject, ext, true)
    }

    /// Starts this desk's Space's list if it has none: this desk's own
    /// self-signed record becomes the root, pinned from then on. Only a
    /// desktop founds. A desk whose Space has a root already gets its list.
    pub fn found_members(&self) -> Result<Members, String> {
        let agents = self.agents()?;
        if let Some(members) = list::members(&agents.log, &verify)? {
            return Ok(members);
        }
        let space = crate::spaces::stored(&agents.log)?.ok_or(NOT_IN_SPACE)?;
        let subject = self.member_subject()?;
        let root = self.signed(SpaceMemberRecord {
            v: 1,
            space: space.id,
            record_type: SpaceMemberType::Desk,
            signer: subject.id.clone(),
            subject,
            seq: 0,
            ts: now(),
            ext: Map::new(),
            sig: String::new(),
        })?;
        list::found(&agents.log, &root, &verify)
    }

    /// Ensures a desktop holding a solo Space (no pinned root and no external
    /// links) signs its root record immediately so no solo Space ever exists
    /// unrooted. Servers never sign roots.
    pub fn ensure_solo_root(&self) -> Result<(), String> {
        if self.served.is_some() {
            return Ok(());
        }
        let Ok(agents) = self.agents() else {
            return Ok(());
        };
        if crate::spaces::unrooted_solo(&agents.log)? {
            self.found_members()?;
        }
        Ok(())
    }

    /// Migration (Q1): if an upgrading desk has no `SpaceSnapshot` yet and
    /// every confirmed Space member link previously had `paused: true`, keep
    /// Space-wide `comms = false`.
    pub fn migrate_legacy_comms(&self) -> Result<(), String> {
        if self.served.is_some() {
            return Ok(());
        }
        let Ok(agents) = self.agents() else {
            return Ok(());
        };
        if list::load_snapshot(&agents.log, &verify)?.is_some() {
            return Ok(());
        }
        let events = agents
            .log
            .try_load_strict(&crate::log::StreamId::Room)
            .map_err(message)?;
        if crate::linked::legacy_all_paused(&events) == Some(true) {
            self.set_space_comms(false)?;
        }
        Ok(())
    }

    /// `spaces.setup` on a live desk: immediately signs the root record for a
    /// newly created solo Space so no Space ever exists without a root.
    pub(crate) fn space_setup(
        &self,
        name: Option<&str>,
        ack: Option<&str>,
    ) -> Result<Value, String> {
        let log = &self.agents()?.log;
        let mut out = crate::spaces::setup(log, name, ack)?;
        self.ensure_solo_root()?;
        let (coming, asks) = self.coming_and_asks()?;
        out["coming"] = json!(coming);
        out["asks"] = json!(asks);
        out["phones"] = json!(self.phones_to_bring()?);
        Ok(out)
    }

    /// Joins the list of the Space this desk just paired into: `root` as
    /// both ends stated it in that pairing's channel, `records` as the
    /// admitting desk handed them over. The only way this desk becomes a
    /// member of a list it did not found.
    pub fn join_members(
        &self,
        root: &str,
        records: Vec<SpaceMemberRecord>,
    ) -> Result<Change, String> {
        let me = self.member_subject()?;
        list::join(&self.agents()?.log, &me, root, records, &verify)
    }

    #[cfg(test)]
    pub(super) fn join_members_checked(
        &self,
        root: &str,
        records: Vec<SpaceMemberRecord>,
        snapshot: Option<&SpaceSnapshot>,
        authorize: impl FnOnce() -> Result<(), String>,
    ) -> Result<(Change, bool), String> {
        let me = self.member_subject()?;
        list::join_checked(
            &list::hold_admission(&self.agents()?.log),
            &me,
            root,
            records,
            snapshot,
            &verify,
            authorize,
        )
    }

    /// Adds records to the list: this desk's own, or another member's from
    /// a channel whose peer `member` named.
    pub fn merge_members(&self, incoming: Vec<SpaceMemberRecord>) -> Result<Change, String> {
        self.merge_members_if(incoming, &|_| Ok(()))
    }

    /// [`Self::merge_members`], once `may` has said yes to the list the
    /// records are committed into, read under the lock they are written
    /// under: a change made for a seat is checked against that list.
    pub(crate) fn merge_members_if(
        &self,
        incoming: Vec<SpaceMemberRecord>,
        may: &dyn Fn(&list::Members) -> Result<(), String>,
    ) -> Result<Change, String> {
        let change = list::merge_if(
            &self.agents()?.log,
            &self.member_key()?,
            incoming,
            &verify,
            may,
        )?;
        if !change.removed_self
            && self.current_snapshot().is_some()
            && (!change.desks.is_empty()
                || !change.devices.is_empty()
                || !change.removed.is_empty()
                || change.settings)
        {
            let _ = self.sync_snapshot_from_members(change.settings);
        }
        Ok(change)
    }

    /// Stores a record this desk just signed, or says why its list did not
    /// take it: a server's word about another member, say.
    pub(super) fn apply(
        &self,
        record: SpaceMemberRecord,
    ) -> Result<(SpaceMemberRecord, Change), String> {
        let change = self.merge_members(vec![record.clone()])?;
        if !change.stored && change.full {
            return Err(list::FULL.into());
        }
        if !change.stored {
            return Err(super::space_settings::NOT_THIS_SPACE.into());
        }
        Ok((record, change))
    }

    /// Admits the desk or device a pairing on this desk just confirmed.
    pub fn admit_member(
        &self,
        subject: SpaceMemberSubject,
    ) -> Result<(SpaceMemberRecord, Change), String> {
        let record_type = if subject.kind == Some(SpaceMemberKind::Phone) {
            SpaceMemberType::Device
        } else {
            SpaceMemberType::Desk
        };
        let out = self.apply(self.sign_member(record_type, subject, Map::new())?)?;
        let _ = self.sync_snapshot_from_members(false);
        Ok(out)
    }

    fn keeps(&self, key: &str, compromised: bool) -> Result<Vec<String>, String> {
        Ok(if compromised {
            Vec::new()
        } else {
            self.list()?.keeps(key)
        })
    }

    /// Who else leaves the Space if the member holding `key` is removed:
    /// nobody when what it admitted is kept, and everything it admitted,
    /// with what those admitted, when it is lost or compromised.
    pub fn removal_falls_out(&self, key: &str, compromised: bool) -> Result<Vec<Member>, String> {
        Ok(self.list()?.falls_out(key, &self.keeps(key, compromised)?))
    }

    /// Removes the member holding `key`, this desk itself to leave. Kept
    /// are the records it signed that hold now, or none of them.
    pub fn remove_member(
        &self,
        key: &str,
        compromised: bool,
    ) -> Result<(SpaceMemberRecord, Change), String> {
        self.remove_member_saying(key, compromised, Map::new())
    }

    /// The removal of a phone that asked to go, said as its leaving.
    pub(super) fn phone_left(&self, key: &str) -> Result<Change, String> {
        let left = Map::from_iter([("left".to_owned(), json!(true))]);
        Ok(self.remove_member_saying(key, false, left)?.1)
    }

    fn remove_member_saying(
        &self,
        key: &str,
        compromised: bool,
        mut ext: Map<String, Value>,
    ) -> Result<(SpaceMemberRecord, Change), String> {
        let members = self.list()?;
        let subject = SpaceMemberSubject {
            id: members
                .trusts(key)
                .map_or_else(|| key.to_string(), |member| member.subject.id.clone()),
            key: key.into(),
            sign_key: None,
            name: None,
            reach: None,
            kind: None,
        };
        ext.insert("keeps".into(), json!(self.keeps(key, compromised)?));
        let out = self.apply(self.sign_member(SpaceMemberType::Remove, subject, ext)?)?;
        if !out.1.removed_self {
            let _ = self.sync_snapshot_from_members(false);
            if compromised && let Err(error) = self.keep_space_name() {
                eprintln!("[space] the Space's name was not signed again: {error}");
            }
        }
        Ok(out)
    }

    /// Says whether the Space's desks' teammates may reach each other.
    /// Updates the signed `SpaceSnapshot` without blocking on v1 `RECORDS_MAX`,
    /// and best-effort appends the legacy v1 setting record for older phones.
    pub fn set_space_comms(&self, on: bool) -> Result<(SpaceMemberRecord, Change), String> {
        let subject = SpaceMemberSubject {
            id: list::COMMS.into(),
            key: String::new(),
            sign_key: None,
            name: None,
            reach: None,
            kind: None,
        };
        let mut ext = Map::new();
        ext.insert("on".into(), on.into());
        let record = self.sign_member(SpaceMemberType::Setting, subject, ext)?;
        let (record, mut change, v1_full) = match self.apply(record.clone()) {
            Ok((rec, ch)) => (rec, ch, false),
            Err(error) if error == list::FULL => (
                record,
                Change {
                    settings: true,
                    stored: true,
                    ..Change::default()
                },
                true,
            ),
            Err(error) => return Err(error),
        };
        let needs_snapshot = v1_full || self.current_snapshot().is_none_or(|snap| snap.comms != on);
        if needs_snapshot {
            let updated = self.update_snapshot(|snap, _| {
                snap.comms = on;
                snap.comms_seq = snap
                    .comms_seq
                    .checked_add(1)
                    .ok_or("Comms sequence overflowed.")?;
                Ok(())
            })?;
            if v1_full {
                updated.ok_or("Could not update Space snapshot.")?;
            }
            change.settings = true;
            change.stored = true;
        }
        Ok((record, change))
    }

    /// The member of this desk's Space holding this Noise key, and its
    /// kind: a desktop is seated as an owner, a phone as the phone owner, a
    /// server as a link. Nobody, when this desk is not in the list itself.
    pub fn member(&self, key: &str) -> Option<Member> {
        list::trusts(
            &self.agents().ok()?.log,
            &self.member_key().ok()?,
            key,
            &verify,
        )
    }

    /// What two desks compare to learn whether either has records to send.
    pub fn members_digest(&self) -> Option<String> {
        list::digest(&self.agents().ok()?.log)
    }

    /// Signs a `SpaceSnapshot` (v2) with this desktop's Ed25519 key.
    pub(super) fn sign_snapshot(
        &self,
        mut snapshot: SpaceSnapshot,
    ) -> Result<SpaceSnapshot, String> {
        self.keep_desk_id()?;
        let key = self.signing_key()?;
        snapshot.v = list::SNAPSHOT_VERSION;
        snapshot.members.sort_by(|a, b| a.key.cmp(&b.key));
        snapshot.signer_key = URL_SAFE_NO_PAD.encode(key.public_key());
        snapshot.sig.clear();
        // Write canonical bytes with a dummy-length sig stripped by snapshot_signed_bytes.
        let bytes =
            list::snapshot_signed_bytes(&snapshot).ok_or("This snapshot cannot be signed.")?;
        snapshot.sig = URL_SAFE_NO_PAD.encode(key.sign(&bytes));
        Ok(snapshot)
    }

    /// Reads and verifies this Space's current `SpaceSnapshot` (v2), if stored.
    pub fn current_snapshot(&self) -> Option<SpaceSnapshot> {
        let log = &self.agents().ok()?.log;
        list::load_snapshot(log, &verify).ok().flatten()
    }

    /// On startup, compiles v1 records into `SpaceSnapshot { epoch: 1 }` only
    /// on the canonical leader (lowest active `Desktop` `subject.id`) so
    /// desktops upgrading together elect a single signer for `epoch: 1`.
    pub fn ensure_snapshot_for_boot(&self) -> Result<Option<SpaceSnapshot>, String> {
        if self.served.is_some() {
            return Ok(None);
        }
        let Ok(agents) = self.agents() else {
            return Ok(None);
        };
        if let Some(existing) = list::load_snapshot(&agents.log, &verify)? {
            return Ok(Some(existing));
        }
        let Some(members) = list::members(&agents.log, &verify)? else {
            return Ok(None);
        };
        let Some(leader) = members
            .desks
            .iter()
            .filter(|m| m.kind == SpaceMemberKind::Desktop)
            .map(|m| m.subject.id.as_str())
            .min()
        else {
            return Ok(None);
        };
        if self.status_desktop_id() != leader {
            return Ok(None);
        }
        self.ensure_snapshot()
    }

    /// Compiles existing v1 `space_member` records into `SpaceSnapshot { epoch: 1 }`
    /// when this desktop is actively making an edit (or elected on boot).
    pub fn ensure_snapshot(&self) -> Result<Option<SpaceSnapshot>, String> {
        if self.served.is_some() {
            return Ok(None);
        }
        let Ok(agents) = self.agents() else {
            return Ok(None);
        };
        if let Some(existing) = list::load_snapshot(&agents.log, &verify)? {
            return Ok(Some(existing));
        }
        let Some(space) = crate::spaces::stored(&agents.log)? else {
            return Ok(None);
        };
        let Some(members) = list::members(&agents.log, &verify)? else {
            return Ok(None);
        };
        let me = self.member_subject()?;
        let Some(signer) = members
            .signs_as(&me.key, me.sign_key.as_deref().unwrap_or_default())
            .filter(|m| {
                m.kind == SpaceMemberKind::Desktop && members.trusts(&m.subject.key).is_some()
            })
        else {
            return Ok(None);
        };
        let relay = self.v1_relay_offer(&members);
        let snapshot =
            self.sign_snapshot(list::compile_snapshot(&space.id, &members, relay, &signer))?;
        list::store_snapshot(&agents.log, &snapshot, &verify)?;
        self.bump_members_watch();
        Ok(Some(snapshot))
    }

    /// Signs and stores a strictly newer `SpaceSnapshot` (`epoch + 1`) edited
    /// from the current snapshot (compiling `epoch: 1` first if none exists).
    pub(super) fn update_snapshot(
        &self,
        edit: impl FnOnce(&mut SpaceSnapshot, &Members) -> Result<(), String>,
    ) -> Result<Option<SpaceSnapshot>, String> {
        let Some(mut snapshot) = self.ensure_snapshot()? else {
            return Ok(None);
        };
        let agents = self.agents()?;
        let members = self.list()?;
        let me = self.member_subject()?;
        let Some(signer) = members
            .signs_as(&me.key, me.sign_key.as_deref().unwrap_or_default())
            .filter(|m| {
                m.kind == SpaceMemberKind::Desktop && members.trusts(&m.subject.key).is_some()
            })
        else {
            return Ok(None);
        };
        edit(&mut snapshot, &members)?;
        snapshot.epoch = snapshot
            .epoch
            .checked_add(1)
            .ok_or("Space snapshot epoch overflowed.")?;
        snapshot.signer = signer.subject.id;
        let signed = self.sign_snapshot(snapshot)?;
        list::store_snapshot(&agents.log, &signed, &verify)?;
        self.bump_members_watch();
        Ok(Some(signed))
    }

    /// Re-syncs the stored snapshot's active member list and `comms` flag from
    /// evaluated v1 records (preserving a valid relay offer whose host and
    /// owner remain active). Bumps `epoch` only when state actually changed.
    pub(super) fn sync_snapshot_from_members(
        &self,
        comms_changed: bool,
    ) -> Result<Option<SpaceSnapshot>, String> {
        let Some(current) = self.ensure_snapshot()? else {
            return Ok(None);
        };
        let members = self.list()?;
        let rows: Vec<SnapshotMember> = list::snapshot_members(&members);
        let v1_comms_seq = members.next_seq(list::COMMS).unwrap_or(1).saturating_sub(1);
        let (comms, comms_seq) = if comms_changed && v1_comms_seq > current.comms_seq {
            (members.comms, v1_comms_seq)
        } else {
            (current.comms, current.comms_seq)
        };
        let relay = current.relay.clone().filter(|offer| {
            members.root() == offer.root
                && members.desks.iter().any(|d| {
                    d.subject.key == offer.key
                        && d.subject.id == offer.desk_id
                        && d.admission == offer.admission
                })
                && members
                    .desks
                    .iter()
                    .any(|d| d.admission == offer.owner && d.kind == SpaceMemberKind::Desktop)
        });
        let relay_cleared = current.relay.is_some() && relay.is_none();
        if current.members == rows
            && current.comms == comms
            && current.comms_seq == comms_seq
            && current.relay == relay
        {
            return Ok(Some(current));
        }
        let next_relay_seq = if relay_cleared {
            current
                .relay_seq
                .checked_add(1)
                .ok_or("Relay sequence overflowed.")?
        } else {
            current.relay_seq
        };
        self.update_snapshot(|snap, _| {
            snap.members = rows;
            snap.comms = comms;
            snap.comms_seq = comms_seq;
            snap.relay = relay;
            snap.relay_seq = next_relay_seq;
            Ok(())
        })
    }

    /// Accepts a signed snapshot received from a peer (works on both Desktops
    /// and Servers). A desktop reconciles authentic forks above both epochs.
    /// The latest revision of each setting wins independently. A tied revision
    /// with conflicting values resolves to Off or a cleared Relay at a new revision.
    /// Returns `true` when the stored snapshot moved.
    pub(super) fn accept_peer_snapshot(&self, candidate: &SpaceSnapshot) -> Result<bool, String> {
        let log = &self.agents()?.log;
        match list::store_snapshot(log, candidate, &verify) {
            Ok(list::SnapshotOutcome::Updated) => {
                self.bump_members_watch();
                Ok(true)
            }
            Ok(list::SnapshotOutcome::Unchanged) => Ok(false),
            Err(list::SnapshotError::Conflict) if self.served.is_none() => {
                self.reconcile_snapshot_conflict(candidate)
            }
            Err(_) => Ok(false),
        }
    }

    fn reconcile_snapshot_conflict(&self, candidate: &SpaceSnapshot) -> Result<bool, String> {
        let log = &self.agents()?.log;
        let (Some(space), Some(members), Some(cur)) = (
            crate::spaces::stored(log)?,
            list::members(log, &verify)?,
            list::load_snapshot(log, &verify)?,
        ) else {
            return Ok(false);
        };
        if !list::verify_conflicting_snapshot(&cur, candidate, &space.id, members.root(), &verify) {
            return Ok(false);
        }
        let is_active_desktop = |id: &str| {
            cur.members
                .iter()
                .any(|m| m.kind == SpaceMemberKind::Desktop && m.id == id)
        };
        let leader = if is_active_desktop(&cur.signer) || is_active_desktop(&candidate.signer) {
            if !is_active_desktop(&cur.signer) {
                candidate.signer.as_str()
            } else if !is_active_desktop(&candidate.signer) {
                cur.signer.as_str()
            } else {
                cur.signer.as_str().min(candidate.signer.as_str())
            }
        } else {
            let Some(lowest) = cur
                .members
                .iter()
                .filter(|m| m.kind == SpaceMemberKind::Desktop)
                .map(|m| m.id.as_str())
                .min()
            else {
                return Ok(false);
            };
            lowest
        };
        let me_id = self.status_desktop_id();
        let leader_online = leader == me_id
            || self
                .link_registry()
                .is_ok_and(|links| links.live_generation(leader).is_some());
        if me_id != leader && leader_online {
            return Ok(false);
        }
        let v1_rows = list::snapshot_members(&members);
        let merged_members = if cur.members == candidate.members {
            v1_rows
        } else {
            let cur_keys: std::collections::HashSet<&str> =
                cur.members.iter().map(|m| m.key.as_str()).collect();
            let cand_keys: std::collections::HashSet<&str> =
                candidate.members.iter().map(|m| m.key.as_str()).collect();
            v1_rows
                .into_iter()
                .filter(|m| {
                    if members.removed.iter().any(|r| r == &m.key) {
                        return false;
                    }
                    let in_cur = cur_keys.contains(m.key.as_str());
                    let in_cand = cand_keys.contains(m.key.as_str());
                    (in_cur && in_cand) || (!in_cur && !in_cand)
                })
                .collect()
        };
        let (relay, relay_seq) = match cur.relay_seq.cmp(&candidate.relay_seq) {
            std::cmp::Ordering::Greater => (cur.relay.clone(), cur.relay_seq),
            std::cmp::Ordering::Less => (candidate.relay.clone(), candidate.relay_seq),
            std::cmp::Ordering::Equal if cur.relay == candidate.relay => {
                (cur.relay.clone(), cur.relay_seq)
            }
            std::cmp::Ordering::Equal => (
                None,
                cur.relay_seq
                    .checked_add(1)
                    .ok_or("Relay sequence overflowed.")?,
            ),
        };
        let (comms, comms_seq) = match cur.comms_seq.cmp(&candidate.comms_seq) {
            std::cmp::Ordering::Greater => (cur.comms, cur.comms_seq),
            std::cmp::Ordering::Less => (candidate.comms, candidate.comms_seq),
            std::cmp::Ordering::Equal if cur.comms == candidate.comms => (cur.comms, cur.comms_seq),
            std::cmp::Ordering::Equal => (
                false,
                cur.comms_seq
                    .checked_add(1)
                    .ok_or("Comms sequence overflowed.")?,
            ),
        };
        let epoch = cur
            .epoch
            .max(candidate.epoch)
            .checked_add(1)
            .ok_or("Space snapshot epoch overflowed.")?;
        let signed = self.sign_snapshot(SpaceSnapshot {
            v: list::SNAPSHOT_VERSION,
            space: space.id,
            root: members.root().to_string(),
            epoch,
            members: merged_members,
            relay,
            relay_seq,
            comms_seq,
            comms,
            signer: me_id,
            signer_key: String::new(),
            sig: String::new(),
        })?;
        match list::store_snapshot(log, &signed, &verify) {
            Ok(list::SnapshotOutcome::Updated) => {
                self.bump_members_watch();
                Ok(true)
            }
            Ok(list::SnapshotOutcome::Unchanged) | Err(_) => Ok(false),
        }
    }

    /// Stores a signed snapshot from another desktop (enforcing immutable root,
    /// strict epoch monotonicity, active desktop signer, and fail-closed
    /// conflict rejection).
    #[cfg(test)]
    pub(super) fn accept_snapshot(
        &self,
        candidate: &SpaceSnapshot,
    ) -> Result<list::SnapshotOutcome, list::SnapshotError> {
        let log = &self.agents().map_err(list::SnapshotError::Storage)?.log;
        list::store_snapshot(log, candidate, &verify)
    }

    /// `spaces.members`: the list as a window or a phone reads it, with the
    /// signed records beside it. Every desk is `inSpace` here.
    pub fn members_answer(&self) -> Option<SpaceMembersAnswer> {
        self.members_answer_with(&|_| SpaceDeskState::InSpace)
    }

    /// The same, with `live_state` saying how each other desk stands right
    /// now: sync knows which it reaches and which need an update.
    pub fn members_answer_with(
        &self,
        live_state: &dyn Fn(&Member) -> SpaceDeskState,
    ) -> Option<SpaceMembersAnswer> {
        let log = &self.agents().ok()?.log;
        let space = crate::spaces::current(log)?;
        let members = list::members(log, &verify).ok()??;
        self.answer_from(space, &members, live_state)
    }

    pub(super) fn answer_from(
        &self,
        space: crate::contract::Space,
        members: &Members,
        live_state: &dyn Fn(&Member) -> SpaceDeskState,
    ) -> Option<SpaceMembersAnswer> {
        let me = self.member_key().ok()?;
        // A desk removed from the list has no list to show.
        members.trusts(&me)?;
        let desks = members
            .desks
            .iter()
            .map(|desk| {
                let is_self = desk.subject.key == me;
                SpaceDesk {
                    desk_id: desk.subject.id.clone(),
                    name: desk
                        .subject
                        .name
                        .clone()
                        .unwrap_or_else(|| desk.subject.id.clone()),
                    key: desk.subject.key.clone(),
                    state: if is_self {
                        SpaceDeskState::InSpace
                    } else {
                        live_state(desk)
                    },
                    is_self,
                    kind: Some(desk.kind),
                }
            })
            .collect();
        let devices = members
            .devices
            .iter()
            .map(|device| SpaceDevice {
                key: device.subject.key.clone(),
                id: device.subject.id.clone(),
                name: device.subject.name.clone().unwrap_or_default(),
                kind: device.kind,
            })
            .collect();
        let snapshot = self.current_snapshot();
        let comms = snapshot.as_ref().map_or(members.comms, |snap| snap.comms);
        Some(SpaceMembersAnswer {
            retired: None,
            members: SpaceMembers {
                space,
                desks,
                devices,
                log: members.log(),
                comms,
            },
            records: members.records(),
            snapshot,
        })
    }
}

#[cfg(test)]
mod tests;
