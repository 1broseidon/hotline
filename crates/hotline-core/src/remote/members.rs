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
    SpaceDesk, SpaceDeskState, SpaceDevice, SpaceMemberKind, SpaceMemberRecord, SpaceMemberSubject,
    SpaceMemberType, SpaceMembers, SpaceMembersAnswer,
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

    fn signed(&self, mut record: SpaceMemberRecord) -> Result<SpaceMemberRecord, String> {
        self.keep_desk_id()?;
        let key = self.signing_key()?;
        let mut nonce = [0u8; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| "Could not sign this record.")?;
        record
            .ext
            .insert("nonce".into(), URL_SAFE_NO_PAD.encode(nonce).into());
        record.ext.insert(
            "signerKey".into(),
            URL_SAFE_NO_PAD.encode(key.public_key()).into(),
        );
        let bytes = list::signed_bytes(&record).ok_or("This record cannot be signed.")?;
        record.sig = URL_SAFE_NO_PAD.encode(key.sign(&bytes));
        Ok(record)
    }

    pub(super) fn list(&self) -> Result<Members, String> {
        list::members(&self.agents()?.log, &verify)?.ok_or_else(|| NOT_IN_SPACE.into())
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
        mut ext: Map<String, Value>,
    ) -> Result<SpaceMemberRecord, String> {
        let agents = self.agents()?;
        let space = crate::spaces::stored(&agents.log)?.ok_or(NOT_IN_SPACE)?;
        let members = self.list()?;
        let me = self.member_subject()?;
        let signer = members
            .signs_as(&me.key, me.sign_key.as_deref().unwrap_or_default())
            .ok_or(NOT_IN_SPACE)?;
        let admits = matches!(record_type, SpaceMemberType::Desk | SpaceMemberType::Device);
        if admits {
            if members.trusts(&subject.key).is_none() {
                list::has_room(&members, subject.kind.ok_or("This record names no kind.")?)?;
            }
            let after = members.removals_of(&subject.key);
            if !after.is_empty() {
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
        self.signed(SpaceMemberRecord {
            v: 1,
            space: space.id,
            record_type,
            subject,
            // As its admission names this desk, which is what a reader checks.
            signer: signer.subject.id,
            seq,
            ts: now(),
            ext,
            sig: String::new(),
        })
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

    /// `spaces.setup` on a live desk: immediately signs the root record for a
    /// newly created solo Space so no Space ever exists without a root.
    pub(crate) fn space_setup(&self, name: Option<&str>, ack: Option<&str>) -> Result<Value, String> {
        let log = &self.agents()?.log;
        let out = crate::spaces::setup(log, name, ack)?;
        self.ensure_solo_root()?;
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

    /// Adds records to the list: this desk's own, or another member's from
    /// a channel whose peer `member` named.
    pub fn merge_members(&self, incoming: Vec<SpaceMemberRecord>) -> Result<Change, String> {
        list::merge(&self.agents()?.log, &self.member_key()?, incoming, &verify)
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
            return Err("This desk cannot change this Space.".into());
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
        self.apply(self.sign_member(record_type, subject, Map::new())?)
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
        let mut ext = Map::new();
        ext.insert("keeps".into(), json!(self.keeps(key, compromised)?));
        self.apply(self.sign_member(SpaceMemberType::Remove, subject, ext)?)
    }

    /// Says whether the Space's desks' teammates may reach each other.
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
        self.apply(self.sign_member(SpaceMemberType::Setting, subject, ext)?)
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
        Some(SpaceMembersAnswer {
            retired: None,
            members: SpaceMembers {
                space,
                desks,
                devices,
                log: members.log(),
                comms: members.comms,
            },
            records: members.records(),
        })
    }
}

#[cfg(test)]
mod tests;
