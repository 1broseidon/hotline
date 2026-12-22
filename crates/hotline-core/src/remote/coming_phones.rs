//! Bringing in the phones of a person who used Hotline before it had Spaces
//! (0.52 and older), with the same yes as their computers
//! ([`super::coming`]).
//!
//! A pairing from then holds the phone's key and does not say it is a
//! phone's. The person says which are (`spaces.phones`), and this desk signs
//! those keys into the Space's list as it does for a phone that scans the
//! Space's code. A phone keeps one key for every desk, so each desk of the
//! Space knows it from the list alone, and the phone takes the Space up the
//! next time it connects.
//!
//! A phone chosen while this desk is alone in its Space waits on its own
//! pairing here until another desk is in. Before then the list would give it
//! nothing new, and a Space that holds anyone is one its desk can no longer
//! leave for another's (`spaces::may_move`). The wish names the Space it was
//! made for, and ends with the pairing or when this desk leaves.
use super::*;
use crate::contract::{SpaceMemberKind, SpaceMemberSubject, SpaceMemberType, SpacePhoneComing};
use crate::linked;
use crate::members::{self as list, Change, Members};

const SPACE_CHANGED: &str = "This desk’s Space changed. Check it again.";
const NOT_A_PHONE: &str = "That phone cannot be added from here. Scan the Space’s code with it.";

impl Remote {
    /// `spaces.phones`: exactly the pairings `chosen` are phones that come
    /// into this desk's Space `id`.
    pub(crate) fn space_phones(
        self: &Arc<Self>,
        id: &str,
        chosen: &[String],
    ) -> Result<Value, String> {
        if self.served.is_some() {
            return Err("A server adds no phone to a Space.".into());
        }
        if crate::spaces::stored(&self.agents()?.log)?.is_none_or(|space| space.id != id) {
            return Err(SPACE_CHANGED.into());
        }
        self.are_phones_here(chosen)?;
        self.phones_come(id, chosen)?;
        let joined = self.admit_waiting_phones();
        self.bump_members_watch();
        joined.map(|()| Value::Null)
    }

    /// Refuses any of `chosen` that is not offered ([`Self::phones_to_bring`]).
    pub(super) fn are_phones_here(&self, chosen: &[String]) -> Result<(), String> {
        let known = self.phones_to_bring()?;
        let here = |id: &String| known.iter().any(|phone| phone.id == *id);
        if chosen.iter().all(here) {
            Ok(())
        } else {
            Err(NOT_A_PHONE.into())
        }
    }

    /// Keeps the person's word that `chosen`, and no other pairing here, are
    /// phones that come into `space`.
    pub(super) fn phones_come(&self, space: &str, chosen: &[String]) -> Result<(), String> {
        let mut state = lock(&self.state);
        let mut saved = state.saved.clone();
        for grant in &mut saved.grants {
            grant.joins_space = chosen.contains(&grant.device.id).then(|| space.to_string());
        }
        self.save(&saved)?;
        state.saved = saved;
        Ok(())
    }

    /// The pairings here that are a phone's, or may be, and that this desk's
    /// Space has never held: `spaces.setup`'s part. One it removed comes back
    /// by scanning the Space's code, and by nothing kept from before.
    pub(super) fn phones_to_bring(&self) -> Result<Vec<SpacePhoneComing>, String> {
        if self.served.is_some() {
            return Ok(Vec::new());
        }
        let log = &self.agents()?.log;
        let here = crate::spaces::stored(log)?.map(|space| space.id);
        let asked_over: Vec<String> = crate::coming::asks(log)
            .into_iter()
            .map(|ask| ask.window)
            .collect();
        let list = self.membership().map(|(_, members, _)| members);
        let state = lock(&self.state);
        Ok(state
            .saved
            .grants
            .iter()
            .filter(|grant| {
                grant.device.role == DeviceRole::Owner
                    && grant.device.kind != Some(PairKind::Desktop)
                    && (grant.device.kind.is_some() || !named_as_old_desktop(&grant.device.name))
                    && grant.member.is_none()
                    && grant.device.public_key.as_ref().is_some_and(|key| {
                        !asked_over.contains(key)
                            && !state.saved.space_phone_revoked.contains(key)
                            && list.as_ref().is_none_or(|list| never_in(list, key))
                    })
            })
            .map(|grant| SpacePhoneComing {
                id: grant.device.id.clone(),
                name: grant.device.name.clone(),
                paired_at: grant.device.paired_at,
                // Only a phone says where it is notified.
                sure: grant.device.kind == Some(PairKind::Phone) || grant.push.is_some(),
                coming: grant.joins_space.is_some() && grant.joins_space == here,
            })
            .collect())
    }

    /// Signs in the phones that wait for this Space, once it holds another
    /// desk.
    pub(super) fn admit_waiting_phones(self: &Arc<Self>) -> Result<(), String> {
        let waiting: Vec<(String, String)> = lock(&self.state)
            .saved
            .grants
            .iter()
            .filter_map(|grant| Some((grant.device.id.clone(), grant.joins_space.clone()?)))
            .collect();
        if waiting.is_empty() || !self.desktop_member() {
            return Ok(());
        }
        let Some((space, members, _)) = self.membership() else {
            return Ok(());
        };
        if members.desks.len() < 2 {
            return Ok(());
        }
        for (id, into) in waiting {
            if into == space.id {
                self.admit_waiting_phone(&id, &into)?;
            }
        }
        Ok(())
    }

    /// Signs the phone paired here as `id` into `space`. The list's writer
    /// and this desk's pairings are held from the last look at both through
    /// the signature, so a phone revoked or removed meanwhile is not brought
    /// back by it.
    fn admit_waiting_phone(self: &Arc<Self>, id: &str, space: &str) -> Result<(), String> {
        let agents = self.agents()?;
        let me = self.member_subject()?;
        let signing_key = self.signing_key()?;
        let change =
            {
                let admission = list::hold_admission(&agents.log);
                let mut state = lock(&self.state);
                let mut saved = state.saved.clone();
                let revoked = saved.space_phone_revoked.clone();
                let Some(grant) = saved.grants.iter_mut().find(|grant| {
                    grant.device.id == id && grant.joins_space.as_deref() == Some(space)
                }) else {
                    return Ok(());
                };
                let Some(key) = grant.device.public_key.clone() else {
                    return Ok(());
                };
                let name = linked::plain(&grant.device.name, 48);
                let (_, change) =
                    list::admit_checked(&admission, &me.key, &super::members::verify, |before| {
                        if revoked.contains(&key) || !never_in(before, &key) {
                            return Ok(None);
                        }
                        let phone = SpaceMemberSubject {
                            id: grant.device.id.clone(),
                            key: key.clone(),
                            sign_key: None,
                            name: (!name.is_empty()).then_some(name),
                            reach: None,
                            kind: Some(SpaceMemberKind::Phone),
                        };
                        Self::sign_member_with_keys(
                            &me,
                            &signing_key,
                            space,
                            before,
                            SpaceMemberType::Device,
                            phone,
                            serde_json::Map::new(),
                            false,
                        )
                        .map(Some)
                    })?;
                grant.joins_space = None;
                // Not saved, it is asked again and found in the list.
                if let Err(error) = self.save(&saved) {
                    eprintln!("[space] a phone that joined was not noted: {error}");
                }
                state.saved = saved;
                change
            };
        if change.stored {
            let _ = self.sync_snapshot_from_members(false);
            self.space_changed(&change);
        }
        Ok(())
    }

    /// What `device` is seated as. An owner's pairing from before kinds is a
    /// phone's where this desk's Space names its key as one, and nothing
    /// else tells it from a computer's.
    pub(super) fn seated_kind(&self, device: &RemoteDevice) -> Option<PairKind> {
        device.kind.or_else(|| {
            let key = device.public_key.as_ref()?;
            (device.role == DeviceRole::Owner && self.member(key)?.kind == SpaceMemberKind::Phone)
                .then_some(PairKind::Phone)
        })
    }

    /// A phone the list now names, paired here from before kinds, was seated
    /// without it ([`Self::seated_kind`]): what it has open ends, and it
    /// connects again as the Space's phone. Its pairing stays.
    pub(super) fn reseat_admitted_phones(&self, change: &Change) {
        let mut state = lock(&self.state);
        let ids: Vec<String> = state
            .saved
            .grants
            .iter()
            .filter(|grant| {
                grant.device.kind.is_none()
                    && change
                        .devices
                        .iter()
                        .any(|device| Some(&device.subject.key) == grant.device.public_key.as_ref())
            })
            .map(|grant| grant.device.id.clone())
            .collect();
        for id in ids {
            let fresh = state.cancel.child_token();
            if let Some(open) = state.devices.get_mut(&id) {
                std::mem::replace(open, fresh).cancel();
            }
        }
    }
}

/// Whether `key` neither is in the list nor was removed from it.
fn never_in(list: &Members, key: &str) -> bool {
    list.trusts(key).is_none()
        && list.removals_of(key).is_empty()
        && !list.removed.iter().any(|removed| removed == key)
}
