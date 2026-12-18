//! What a Space's member list grants on this desk, and what ends with it.
//!
//! A member is seated at the handshake by its kind: a desktop as a desktop
//! owner, a phone as a phone owner, a server not at all (a server has the
//! link seat and nothing more). The seat is read from the list each time,
//! and a key that leaves the list loses its sockets, its tokens and every
//! older grant tied to it in the same step, so a removed desk has no 0.52
//! key to come back in on. Leaving is this desk's own removal and the same
//! wipe. Nothing here converts an older pairing by itself: `spaces.convert`
//! runs once, at a desktop's own seat.
use super::client::{Client, Connection, PairedDesk};
use super::members::{JoinProof, verify, verify_join_proof};
use super::*;
use crate::contract::{
    SpaceConversion, SpaceConvertible, SpaceJoinOffer, SpaceMemberKind, SpaceMemberNamed,
    SpaceMemberRecord, SpaceMemberType, SpaceMembersAnswer, SpaceRemoval, SpaceTie,
};
use crate::linked;
use crate::members::{self as list, Change, Member, Members, NOT_IN_SPACE};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const DENIED: &str = "This phone is not linked to this Space.";

const AT_A_DESKTOP: &str = "A server cannot do this. Use a desktop of this Space.";
const NOT_A_MEMBER: &str = "That is not a member of this Space.";
const SPACE_CHANGED: &str = "This desk’s Space changed. Check it again.";
/// The capability of a desktop owner's seat on a desk that takes part in a
/// conversion (`spaces.convert_proof`, `spaces.tie`).
pub(crate) const SPACE_CONVERT: &str = "spaceConvert";
/// How long one step of a conversion or a goodbye may take.
const STEP_WITHIN: Duration = Duration::from_secs(10);

/// The id a member's sessions run under here: it holds no grant, so no
/// grant's id. A hash, because the id names a folder.
pub(super) fn member_device(key: &str) -> String {
    format!("{MEMBER_DEVICE}{}", hash(key))
}
const MEMBER_DEVICE: &str = "member-";

/// The most desk rows and records one `spaces.members` answer carries: what
/// the phone takes.
const SERVED_DESKS: usize = 64;
const SERVED_RECORDS: usize = 1024;

/// Keep the removal and the admission together ahead of unrelated
/// removals. An older phone pin needs both the key and the original id.
/// If even those records do not fit, or a member lost its only sponsor,
/// `retired` carries the missing denial without granting anything.
pub(super) fn served(
    mut records: Vec<(String, SpaceMemberRecord)>,
    standing: &std::collections::HashSet<&str>,
) -> (Vec<SpaceMemberRecord>, Vec<crate::contract::SpaceRetired>) {
    use SpaceMemberType::{Desk, Device, Remove};
    use std::collections::{HashMap, HashSet};
    let admitted: HashSet<_> = records
        .iter()
        .filter(|(_, r)| matches!(r.record_type, Desk | Device))
        .map(|(_, r)| r.subject.key.clone())
        .collect();
    let active: HashSet<_> = records
        .iter()
        .filter(|(id, _)| standing.contains(id.as_str()))
        .map(|(_, r)| r.subject.key.clone())
        .collect();
    let mut marks = HashMap::<String, usize>::new();
    for (_, r) in &records {
        if r.record_type == Remove {
            *marks.entry(r.subject.key.clone()).or_default() += 1;
        }
    }
    records.sort_by_cached_key(|(id, r)| {
        let class = match r.record_type {
            Remove if admitted.contains(&r.subject.key) => 0,
            _ if standing.contains(id.as_str()) => 1,
            Desk | Device if marks.contains_key(&r.subject.key) => 2,
            Remove => 3,
            _ => 4,
        };
        (class, id.clone())
    });
    for (_, r) in records.iter().take(SERVED_RECORDS) {
        if r.record_type == Remove
            && let Some(left) = marks.get_mut(&r.subject.key)
        {
            *left -= 1;
        }
    }
    let mut retired = Vec::new();
    for (index, (_, record)) in records.iter().enumerate() {
        let s = &record.subject;
        if matches!(record.record_type, Desk | Device)
            && !active.contains(&s.key)
            && (index >= SERVED_RECORDS || marks.get(&s.key) != Some(&0))
            && let Some(kind) = s.kind
        {
            retired.push(crate::contract::SpaceRetired {
                id: s.id.clone(),
                key: s.key.clone(),
                kind,
            });
        }
    }
    let kept = records
        .into_iter()
        .take(SERVED_RECORDS)
        .map(|(id, mut record)| {
            record.ext.insert("id".into(), id.into());
            record
        })
        .collect();
    (kept, retired)
}

fn named(member: &Member) -> SpaceMemberNamed {
    SpaceMemberNamed {
        id: member.subject.id.clone(),
        name: member
            .subject
            .name
            .clone()
            .unwrap_or_else(|| member.subject.id.clone()),
        kind: member.kind,
    }
}

/// A linked desk this computer also operates: the pairing the conversion
/// goes over, and the key its link trusts, which is the member key.
struct Pair {
    desk: PairedDesk,
    name: String,
}

impl Remote {
    pub(super) fn noise_key(&self) -> Result<String, String> {
        Ok(URL_SAFE_NO_PAD.encode(self.noise_keys()?.1))
    }

    fn space_list(&self) -> Result<Members, String> {
        list::members(&self.agents()?.log, &verify)?.ok_or_else(|| NOT_IN_SPACE.into())
    }

    /// Whether this desk is a desktop of its Space's list: only such a desk
    /// admits, removes, converts, or operates another member.
    fn desktop_member(&self) -> bool {
        self.served.is_none()
            && self
                .noise_key()
                .ok()
                .and_then(|key| self.member(&key))
                .is_some_and(|me| me.kind == SpaceMemberKind::Desktop)
    }

    /// The seat of a key that holds no grant here, from the member list as
    /// it stands now: a desktop's or a phone's, and none for a server.
    pub(super) fn member_seat(self: &Arc<Self>, key: &str) -> Option<Phone> {
        let admitted = self.member(key)?;
        let kind = match admitted.kind {
            SpaceMemberKind::Desktop => PairKind::Desktop,
            SpaceMemberKind::Phone => PairKind::Phone,
            SpaceMemberKind::Server => return None,
        };
        let id = member_device(key);
        let cancel = {
            let mut s = lock(&self.state);
            // Revoked at this desk: its own no stands whatever the list
            // says, until the key is admitted to the Space afresh.
            if s.endpoints.is_empty() || s.saved.space_phone_revoked.contains(key) {
                return None;
            }
            let fresh = s.cancel.child_token();
            s.devices.entry(id.clone()).or_insert(fresh).child_token()
        };
        // A removal stored between the look above and the token being made
        // found no token to cancel: look again now that there is one.
        if self.member(key).is_none() {
            self.end_member_sessions(key);
            return None;
        }
        Some(Phone {
            work_owner: self
                .work_binding(key)
                .filter(|b| b.admission == admitted.admission),
            remote: self.clone(),
            id,
            role: DeviceRole::Owner,
            kind: Some(kind),
            member: Some(key.into()),
            cancel,
        })
    }

    fn end_member_sessions(&self, key: &str) {
        if let Some(cancel) = lock(&self.state).devices.remove(&member_device(key)) {
            cancel.cancel();
        }
    }

    /// The private key a window of this desk opens the member desk
    /// `desk_key` with when it holds no pairing of its own there: this
    /// desk's own, and only while this desk is a desktop of the list and
    /// that key is a desk of it. Asked again at every dial.
    fn member_identity(&self, desk_key: &str) -> Option<[u8; 32]> {
        let there = self.member(desk_key)?;
        (self.desktop_member() && there.kind != SpaceMemberKind::Phone)
            .then(|| self.noise_keys().ok())?
            .map(|(private, _)| private)
    }

    /// The client a window's bridge dials with (`hotline-app`'s desks): a
    /// desk this computer paired with is opened under that pairing only,
    /// and with [`Client::member_row`] a member desk it lists from the
    /// member list under this desk's own key only. Nothing
    /// in the core is handed this client: a teammate's tool, a schedule, an
    /// MCP server or an inbound source reaches only `Client::new`, which
    /// holds no member key, so owner traffic to another member starts only
    /// where a window opened it.
    pub fn window_client(self: &Arc<Self>) -> Client {
        let (identity, told) = (Arc::downgrade(self), Arc::downgrade(self));
        Client::for_window(
            self.store.clone(),
            Arc::new(move |desk_key: &str| identity.upgrade()?.member_identity(desk_key)),
            Arc::new(move |from: &str, records| {
                if let Some(remote) = told.upgrade() {
                    remote.told_removed(from, records);
                }
            }),
            Arc::downgrade(self),
        )
    }

    /// The other desks of the list as a window opens them: each at the
    /// addresses this desk knows for it, pinned to its member key.
    pub fn member_desks(&self) -> Vec<PairedDesk> {
        if !self.desktop_member() {
            return Vec::new();
        }
        let Ok(members) = self.space_list() else {
            return Vec::new();
        };
        let me = self.noise_key().unwrap_or_default();
        // Count this desk too, before excluding ourselves or a member
        // with no address. A shared id never names a remote window row.
        let shared = |id: &str| {
            members
                .desks
                .iter()
                .filter(|desk| desk.subject.id == id)
                .count()
                > 1
        };
        members
            .desks
            .iter()
            .filter(|desk| desk.subject.key != me && !shared(&desk.subject.id))
            .filter_map(|desk| {
                let mut reach = self.member_reach(&desk.subject.key).into_iter();
                let mut relay = None;
                let mut direct = Vec::new();
                for address in reach.by_ref() {
                    if client::relay_desk_id(&address).is_some() {
                        relay.get_or_insert(address);
                    } else {
                        direct.push(address);
                    }
                }
                let mut direct = direct.into_iter();
                // A desk with no address it can be dialled at is not
                // listed: the window could only fail to open it.
                let url = direct.next().or_else(|| relay.clone())?;
                Some(PairedDesk {
                    desk_id: desk.subject.id.clone(),
                    name: named(desk).name,
                    url,
                    desk_key: desk.subject.key.clone(),
                    relay,
                    public: direct.next(),
                    relay_declined: false,
                })
            })
            .collect()
    }

    /// The keys this desk's Space's list holds removed, while this desk is
    /// in it. A pairing this computer's window still holds with one of them
    /// is retired by the shell, which keeps those (`hotline-app`'s desks):
    /// a removed desk is not left one click from being operated.
    pub fn removed_member_keys(&self) -> Vec<String> {
        let Ok(members) = self.space_list() else {
            return Vec::new();
        };
        if self
            .noise_key()
            .is_ok_and(|me| members.trusts(&me).is_some())
        {
            members.removed
        } else {
            Vec::new()
        }
    }

    /// `spaces.members`, as it is served: every record copy says its own id
    /// (`ext.id`), and a desk's says where this desk knows it to be
    /// (`subject.reach`). Neither is in the record as it is signed, stored
    /// or sent to another desk.
    ///
    /// The copy is never more than a phone takes, which refuses a longer
    /// answer whole (`docs/contract/phone.md`): at most [`SERVED_DESKS`]
    /// desk rows and [`SERVED_RECORDS`] records, chosen by [`served`].
    pub(crate) fn space_members_served(&self) -> Option<SpaceMembersAnswer> {
        let space = crate::spaces::current(&self.agents().ok()?.log)?;
        let list = self.space_list().ok()?;
        let mut answer = self.answer_from(space, &list, &|member| self.member_state(member))?;
        let me = self.noise_key().ok()?;
        let standing: std::collections::HashSet<&str> = list
            .desks
            .iter()
            .chain(&list.devices)
            .map(|member| member.admission.as_str())
            .collect();
        let mut records = Vec::with_capacity(answer.records.len());
        for record in std::mem::take(&mut answer.records) {
            records.push((list::record_id(&record)?, record));
        }
        let (kept, retired) = served(records, &standing);
        answer.records = kept;
        answer.retired = (!retired.is_empty()).then_some(retired);
        for record in &mut answer.records {
            if record.record_type == SpaceMemberType::Desk {
                let mut reach = self.member_reach(&record.subject.key);
                if reach.is_empty() && record.subject.key == me {
                    reach = self.status().endpoints;
                }
                if !reach.is_empty() {
                    record.subject.reach = Some(reach);
                }
            }
        }
        // This desk's own row is kept whatever is cut, and the history
        // names only records the copy carries.
        answer.members.desks.sort_by_key(|desk| !desk.is_self);
        answer.members.desks.truncate(SERVED_DESKS);
        let carried: std::collections::HashSet<&str> = answer
            .records
            .iter()
            .filter_map(|record| record.ext.get("id").and_then(Value::as_str))
            .collect();
        answer
            .members
            .log
            .retain(|entry| carried.contains(entry.id.as_str()));
        Some(answer)
    }

    /// Whether a seat is told this desk answers `spaces.members`.
    pub(crate) fn has_space_members(&self) -> bool {
        self.members_answer().is_some()
    }

    /// The selected key must still have this id. Older callers can name
    /// an id alone only when it identifies a single member.
    fn member_named(&self, id: &str, key: Option<&str>) -> Result<Member, String> {
        let members = self.space_list()?;
        let mut found = members
            .desks
            .iter()
            .chain(&members.devices)
            .filter(|member| {
                member.subject.id == id && key.is_none_or(|key| member.subject.key == key)
            });
        match (found.next(), found.next()) {
            (Some(member), None) => Ok(member.clone()),
            (None, _) => Err(NOT_A_MEMBER.into()),
            (Some(_), Some(_)) => {
                Err("Two members share that id. Choose the member in Settings → Desks.".into())
            }
        }
    }

    /// `spaces.remove`: with `dry_run`, who would leave with the member and
    /// who of those it added would stay; otherwise the removal, and
    /// everything of that member's ends here at once.
    pub(crate) fn space_remove(
        self: &Arc<Self>,
        id: &str,
        key: Option<&str>,
        compromised: bool,
        dry_run: bool,
    ) -> Result<Value, String> {
        if self.served.is_some() {
            return Err(AT_A_DESKTOP.into());
        }
        let member = self.member_named(id, key)?;
        let key = member.subject.key;
        if key == self.noise_key()? {
            return Err("To take this desk out of the Space, leave the Space here.".into());
        }
        if dry_run {
            let falls = self.removal_falls_out(&key, compromised)?;
            let keeps = self
                .list()?
                .added_by(&key)
                .iter()
                .filter(|member| {
                    falls
                        .iter()
                        .all(|gone| gone.subject.key != member.subject.key)
                })
                .map(named)
                .collect();
            return Ok(json!(SpaceRemoval {
                falls: falls.iter().map(named).collect(),
                keeps,
            }));
        }
        self.remove_space_member(&key, compromised)?;
        Ok(Value::Null)
    }

    pub(super) fn remove_space_member(
        self: &Arc<Self>,
        key: &str,
        compromised: bool,
    ) -> Result<(), String> {
        let (_, change) = self.remove_member(key, compromised)?;
        self.space_changed(&change);
        Ok(())
    }

    /// `spaces.set_comms`.
    pub(crate) fn space_set_comms(self: &Arc<Self>, on: bool) -> Result<(), String> {
        if self.served.is_some() {
            return Err(AT_A_DESKTOP.into());
        }
        let (_, change) = self.set_space_comms(on)?;
        self.space_changed(&change);
        Ok(())
    }

    /// What a change this desk made to its list means here, before and
    /// after the links hear of it.
    fn space_changed(self: &Arc<Self>, change: &Change) {
        for key in &change.removed {
            self.revoke_member_key(key);
        }
        if change.removed_self {
            self.end_space_grants();
        }
        self.members_changed(change);
    }

    /// The same ends, for a change this desk did not hear of where it was
    /// made: whoever the list no longer names loses its sessions, its
    /// tokens and the pairing tied to it, and a desk no longer in its own
    /// list keeps nothing the Space gave. Run with the other sweeps, so a
    /// removal that arrived by any road is acted on within seconds.
    pub(super) fn sweep_space_grants(&self) {
        let (seated, tied) = {
            let s = lock(&self.state);
            let seated: Vec<String> = s
                .devices
                .keys()
                .filter(|id| id.starts_with(MEMBER_DEVICE))
                .cloned()
                .collect();
            let tied: std::collections::BTreeSet<String> = s
                .saved
                .all_grants()
                .filter_map(|grant| grant.member.clone())
                .chain(s.saved.member_push.keys().cloned())
                .collect();
            (seated, tied)
        };
        if seated.is_empty() && tied.is_empty() {
            return;
        }
        let list = self.space_list().ok().filter(|members| {
            self.noise_key()
                .is_ok_and(|me| members.trusts(&me).is_some())
        });
        let Some(members) = list else {
            self.end_space_grants();
            return;
        };
        for key in tied.iter().filter(|key| members.trusts(key).is_none()) {
            self.revoke_member_key(key);
        }
        let standing: std::collections::HashSet<String> = members
            .desks
            .iter()
            .chain(&members.devices)
            .map(|member| member_device(&member.subject.key))
            .collect();
        let mut s = lock(&self.state);
        for id in seated.iter().filter(|id| !standing.contains(*id)) {
            if let Some(cancel) = s.devices.remove(id) {
                cancel.cancel();
            }
        }
    }

    /// The Space QR was scanned at this desk: the phone's key is admitted
    /// as a device of the Space, when this desk is a desktop of it. The
    /// first one founds the list. Whether a record was signed.
    pub(super) fn admit_space_phone_member(
        self: &Arc<Self>,
        device: &RemoteDevice,
    ) -> Result<bool, String> {
        let Some(key) = device.public_key.clone() else {
            return Ok(false);
        };
        if self.served.is_some() {
            return Ok(false);
        }
        // A desk alone in its Space starts the list with its first phone.
        // One with links never does here: the desks it is linked with may
        // have a root already, and two roots are two Spaces. Converting
        // those links is what founds or joins the list then.
        if linked::records(&self.agents()?.log).is_empty() {
            self.found_members()?;
        }
        if !self.desktop_member() {
            return Ok(false);
        }
        if self
            .member(&key)
            .is_some_and(|member| member.kind == SpaceMemberKind::Phone)
        {
            return Ok(false);
        }
        let name = linked::plain(&device.name, 48);
        let (_, change) = self.admit_member(crate::contract::SpaceMemberSubject {
            id: device.id.clone(),
            key,
            sign_key: None,
            name: (!name.is_empty()).then_some(name),
            reach: None,
            kind: Some(SpaceMemberKind::Phone),
        })?;
        self.space_changed(&change);
        Ok(true)
    }

    /// Ends everything the member holding `key` had at this desk's device
    /// door, now that the list no longer names it: its sessions and their
    /// tokens, any grant of its own key (a phone paired with this desk
    /// alone), the older pairing of its window that a conversion tied to
    /// it, and where it was notified. Its link, and what that held, ends
    /// in `members_changed`. Safe to call again, and called for every key
    /// a change to the list removed, however this desk came by the change.
    pub(crate) fn revoke_member_key(&self, key: &str) {
        {
            let mut s = lock(&self.state);
            let mut saved = s.saved.clone();
            let ends = |grant: &Grant| {
                grant.device.public_key.as_deref() == Some(key)
                    || grant.member.as_deref() == Some(key)
            };
            let mut ended: Vec<String> = saved
                .all_grants()
                .chain(saved.unconfirmed.iter().map(|(grant, _)| grant))
                .filter(|grant| ends(grant))
                .map(|grant| grant.device.id.clone())
                .collect();
            ended.push(member_device(key));
            // Authority closes first, whether or not the file is written.
            for id in &ended {
                if let Some(cancel) = s.devices.remove(id) {
                    cancel.cancel();
                }
            }
            saved.grants.retain(|grant| !ends(grant));
            saved.relay_grants.retain(|grant| !ends(grant));
            saved.unconfirmed.retain(|(grant, _)| !ends(grant));
            saved.member_push.remove(key);
            // No older admission may pair it again by itself.
            saved.space_phone_revoked.insert(key.to_owned());
            let result = self.save(&saved);
            s.saved = saved;
            if let Err(error) = result {
                // As a failed revoke: nothing serves under a grant that
                // would be back after a restart.
                s.cancel.cancel();
                s.endpoints.clear();
                s.error = Some(error);
            }
        }
    }

    /// A key the list admits afresh is no longer held refused at this
    /// desk: a removal, or this desk's own Revoke, was answered by a new
    /// admission, which only a pairing the person made signs. Called for
    /// every change to the list, however this desk came by it.
    pub(crate) fn admitted_again(&self, change: &Change) {
        let mut s = lock(&self.state);
        let admitted: Vec<&String> = change
            .desks
            .iter()
            .chain(&change.devices)
            .map(|member| &member.subject.key)
            .filter(|key| s.saved.space_phone_revoked.contains(*key))
            .collect();
        if admitted.is_empty() {
            return;
        }
        let mut saved = s.saved.clone();
        for key in admitted {
            saved.space_phone_revoked.remove(key);
        }
        if let Err(error) = self.save(&saved) {
            eprintln!("[remote] a key added to the Space again is still refused here: {error}");
            return;
        }
        s.saved = saved;
    }

    /// Ends what the Space gave at this desk's device door, at once: every
    /// member's sessions, every pairing tied to a member, the phones'
    /// notifications and their Space subscription. The pairings a person
    /// made with this desk alone stay. Called when this desk leaves its
    /// Space or sees its own key removed. Safe to call again.
    pub(crate) fn end_space_grants(&self) {
        let mut s = lock(&self.state);
        let members: Vec<String> = s
            .devices
            .keys()
            .filter(|id| id.starts_with(MEMBER_DEVICE))
            .cloned()
            .collect();
        let mut saved = s.saved.clone();
        let tied: Vec<String> = saved
            .all_grants()
            .filter(|grant| grant.member.is_some())
            .map(|grant| grant.device.id.clone())
            .collect();
        for id in members.iter().chain(&tied) {
            if let Some(cancel) = s.devices.remove(id) {
                cancel.cancel();
            }
        }
        saved.grants.retain(|grant| grant.member.is_none());
        saved.relay_grants.retain(|grant| grant.member.is_none());
        for grant in &mut saved.grants {
            grant.space_phone_root = None;
        }
        saved.member_push.clear();
        if s.sealed_pairing
            .as_ref()
            .is_some_and(|window| window.space_phone.is_some())
        {
            s.sealed_pairing = None;
        }
        let result = self.save(&saved);
        s.saved = saved;
        if let Err(error) = result {
            s.cancel.cancel();
            s.endpoints.clear();
            s.error = Some(error);
        }
    }

    /// Ties the grant this desk holds for the window key `window` to the
    /// member desktop holding `member`, whose own word it is, inside a
    /// channel sealed to that member's key, that the window is its own. The
    /// grant then ends with that member's place in the Space
    /// ([`Self::revoke_member_key`]). Only an owner's pairing that is a
    /// desktop's, or from before pairings said their kind, is tied, never a
    /// phone's; only to a desktop of the list; and never one tied to
    /// another member. A member that names a key that is not its own gains
    /// nothing: that pairing ends when the member is itself removed.
    pub(super) fn tie_window(&self, member: &str, window: &str) -> Result<(), String> {
        let _updates = list::hold_updates();
        let Some(proof) = self.work_binding(member) else {
            return Ok(());
        };
        if self
            .member(member)
            .is_none_or(|there| there.kind != SpaceMemberKind::Desktop)
        {
            return Ok(());
        }
        let mut s = lock(&self.state);
        let mut saved = s.saved.clone();
        let Some(grant) = saved.grants.iter_mut().find(|grant| {
            grant.device.public_key.as_deref() == Some(window)
                && grant.device.role == DeviceRole::Owner
                && grant.device.kind != Some(PairKind::Phone)
                && grant.member.as_deref().is_none_or(|key| key == member)
                && grant.work_proof.is_none()
        }) else {
            return Ok(());
        };
        grant.member = Some(member.to_string());
        grant.work_proof = Some(proof);
        self.save(&saved)?;
        s.saved = saved;
        Ok(())
    }

    /// Ends every link, with the cross-desk grants, held items, rosters and
    /// dial-back addresses it kept, then this desk's membership and its
    /// records of the Space `id`. Its teammates and their history stay.
    async fn wipe_space(&self, id: &str) -> Result<(), String> {
        let Agents { log, room, .. } = self.agents()?;
        // Another wipe of the same Space got there first.
        if crate::spaces::stored(log)?.is_none_or(|space| space.id != id) {
            return Ok(());
        }
        for record in linked::records(log) {
            room.unlinked(&record.desk_id).await?;
        }
        match crate::spaces::leave(log, id) {
            Err(e) if crate::spaces::stored(log)?.is_some_and(|space| space.id == id) => Err(e),
            _ => Ok(()),
        }
    }

    /// `spaces.leave`. In a Space with a member list this desk signs its
    /// own removal, hands it to every member desk it reaches, and wipes
    /// what the Space gave it; nobody else has to agree. A Space with no
    /// list is left as before, once its links are gone.
    pub(crate) async fn space_leave(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let log = &self.agents()?.log;
        if crate::spaces::stored(log)?.is_none_or(|space| space.id != id) {
            return Err(SPACE_CHANGED.into());
        }
        if list::members(log, &verify)?.is_none() {
            return crate::spaces::leave(log, id);
        }
        let me = self.noise_key()?;
        if self.member(&me).is_some() {
            // The wipe below ends every link and grant itself, before this
            // returns. What a removal heard from another desk sets off
            // (`members_changed`) finishes in the background, and would
            // leave the Space a second time if the person joined it again
            // at once.
            let (removal, _) = self.remove_member(&me, false)?;
            self.hand_over(&removal).await;
        }
        self.end_space_grants();
        self.wipe_space(id).await
    }

    /// Says a record to every linked desk whose channel is open now, and
    /// waits a moment for each to take it.
    async fn hand_over(&self, record: &SpaceMemberRecord) {
        let Ok(links) = self.link_registry() else {
            return;
        };
        let Ok(agents) = self.agents() else {
            return;
        };
        let sends = linked::records(&agents.log)
            .into_iter()
            .filter(|link| links.is_open(&link.desk_id))
            .map(|link| {
                let links = links.clone();
                let params = json!({"records": [record]});
                async move {
                    let said = links.call(&link.desk_id, "federation.members", params);
                    let _ = tokio::time::timeout(STEP_WITHIN, said).await;
                }
            });
        futures_util::future::join_all(sends).await;
    }

    /// The desks a conversion is about: each has a confirmed link in this
    /// desk's Space and an owner pairing of this computer under the same
    /// key. A link alone, or a pairing alone, converts to nothing. Which of
    /// them are members already is each desk's own word ([`Offer`]).
    fn convertible(&self) -> Result<Vec<Pair>, String> {
        let log = &self.agents()?.log;
        let Some(space) = crate::spaces::stored(log)? else {
            return Ok(Vec::new());
        };
        let paired = relay::paired(&self.root);
        Ok(linked::records(log)
            .into_iter()
            .filter(|link| link.confirmed_in(Some(&space)))
            .filter_map(|link| {
                let key = link.key.clone()?;
                let desk = paired
                    .iter()
                    .find(|desk| desk.desk_id == link.desk_id && desk.desk_key == key)?;
                Some(Pair {
                    desk: desk.clone(),
                    name: link.shown(),
                })
            })
            .collect())
    }

    /// Opens the pairing with a convertible desk and takes its offer: its
    /// own word, inside the channel sealed to the key its link trusts, of
    /// its Space, its root and itself. None unless all of it but the root
    /// agrees with what this desk stores; the root says which [`Offer`].
    async fn convert_offer(&self, pair: &Pair) -> Option<Offer> {
        let log = &self.agents().ok()?.log;
        let mut owner = Client::new(self.store.clone())
            .open(&pair.desk, None)
            .await
            .ok()?;
        let hello = receive(&mut owner).await?;
        if hello["type"] != "hello"
            || hello["desktopId"] != pair.desk.desk_id
            || !floor::current(floor::said(&hello))
            || !hello["capabilities"]
                .as_array()?
                .iter()
                .any(|c| c == SPACE_CONVERT)
        {
            return None;
        }
        let me = self.status_desktop_id();
        let offer = ask(&mut owner, 1, "spaces.convert_proof", json!({"deskId": me})).await?;
        let offer: SpaceJoinOffer = serde_json::from_value(offer).ok()?;
        let space = crate::spaces::stored(log).ok()??;
        let root = list::members(log, &verify)
            .ok()?
            .map(|members| members.root().to_string());
        let proof = JoinProof {
            sign_key: offer.sign_key.clone(),
            sig: offer.sig.clone(),
        };
        let agrees = offer.space == space.id
            && offer.subject.id == pair.desk.desk_id
            && offer.subject.key == pair.desk.desk_key
            && offer.subject.sign_key.as_ref() == Some(&offer.sign_key)
            && matches!(
                offer.subject.kind,
                Some(SpaceMemberKind::Desktop | SpaceMemberKind::Server)
            )
            && verify_join_proof(
                &proof,
                &space.id,
                &pair.desk.desk_key,
                &self.noise_key().ok()?,
            );
        if !agrees {
            return None;
        }
        Some(match (&offer.root, &root) {
            (None, _) => Offer::Joins(Box::new((owner, offer))),
            // In this desk's list by its own word and by the list's.
            (Some(theirs), Some(ours)) if theirs == ours => {
                if self.member(&pair.desk.desk_key).is_some() {
                    Offer::Member
                } else {
                    Offer::Joins(Box::new((owner, offer)))
                }
            }
            (Some(_), None) => Offer::Rooted,
            // Two roots for one Space id are two Spaces.
            (Some(_), Some(_)) => return None,
        })
    }

    /// `spaces.convert`: from this desktop's own seat, after the person
    /// said so once. With `dry_run` it lists the desks it would make
    /// members and changes nothing. Otherwise this desk founds the list if
    /// the Space has none, admits each desk under the key its link trusts,
    /// hands it the list, and each side ties the older pairing to the
    /// member, so a removal ends that too.
    ///
    /// Every offer is taken before anything is founded. A desk that names
    /// a root while this one has none founded the Space's list already:
    /// this desk founds no second one (two roots for one Space id never
    /// merge), changes nothing, and names the desk to be added from.
    pub(crate) async fn space_convert(
        self: &Arc<Self>,
        dry_run: bool,
        expected: Option<&str>,
    ) -> Result<Value, String> {
        if self.served.is_some() {
            return Err(AT_A_DESKTOP.into());
        }
        let mut joins = Vec::new();
        let mut silent = Vec::new();
        let mut add_from = None;
        for pair in self.convertible()? {
            match tokio::time::timeout(STEP_WITHIN, self.convert_offer(&pair)).await {
                Ok(Some(Offer::Joins(join))) => joins.push((pair, join.0, join.1)),
                Ok(Some(Offer::Member)) => {}
                Ok(Some(Offer::Rooted)) => {
                    add_from.get_or_insert(pair.name);
                }
                // A desk that did not answer and is a member here already
                // has nothing waiting on it; one that is not could not be
                // added this time.
                Ok(None) | Err(_) if self.member(&pair.desk.desk_key).is_none() => {
                    silent.push(pair.name);
                }
                Ok(None) | Err(_) => {}
            }
        }
        // A sleeping desk can answer between the preview and the click.
        // Bind the question to the Space, the identities and the grants,
        // independent of offer order, signatures and dialling addresses.
        let mut reviewed = joins
            .iter()
            .map(|(pair, _, offer)| {
                (
                    &offer.space,
                    &pair.desk.desk_id,
                    &pair.name,
                    &pair.desk.desk_key,
                    &offer.sign_key,
                    &offer.subject.kind,
                    &offer.root,
                )
            })
            .collect::<Vec<_>>();
        reviewed.sort_unstable_by_key(|row| row.1);
        let preview = hash(&serde_json::to_string(&reviewed).map_err(message)?);
        if dry_run {
            let desks = if add_from.is_some() {
                Vec::new()
            } else {
                joins
                    .iter()
                    .map(|(pair, _, offer)| SpaceConvertible {
                        desk_id: pair.desk.desk_id.clone(),
                        name: pair.name.clone(),
                        kind: offer.subject.kind.unwrap_or(SpaceMemberKind::Server),
                    })
                    .collect()
            };
            return Ok(json!(SpaceConversion {
                desks,
                add_from,
                preview
            }));
        }
        if let Some(name) = add_from {
            return Err(format!("Add this desk from {name}."));
        }
        if expected != Some(preview.as_str()) {
            return Err("The desks changed. Review the list again.".into());
        }
        let mut failed = silent;
        if !joins.is_empty() {
            let root = self.found_members()?.root().to_string();
            if !self.desktop_member() {
                return Err(NOT_IN_SPACE.into());
            }
            for (pair, owner, offer) in joins {
                let converted = tokio::time::timeout(
                    STEP_WITHIN * 2,
                    self.convert_one(&pair, owner, offer, &root),
                );
                if !matches!(converted.await, Ok(Ok(()))) {
                    failed.push(pair.name);
                }
            }
        }
        if failed.is_empty() {
            Ok(Value::Null)
        } else {
            Err(format!(
                "Could not add {} to this Space. Check that it is on and up to date, then try again.",
                failed.join(", ")
            ))
        }
    }

    async fn convert_one(
        self: &Arc<Self>,
        pair: &Pair,
        mut owner: Connection,
        offer: SpaceJoinOffer,
        root: &str,
    ) -> Result<(), String> {
        let key = pair.desk.desk_key.clone();
        if self.member(&key).is_none() {
            let (_, change) = self.admit_member(offer.subject)?;
            self.space_changed(&change);
        }
        // As they are stored: what the other desk verifies and keeps.
        let records = self.members_answer().ok_or(NOT_IN_SPACE)?.records;
        let params = json!({"deskId": self.status_desktop_id(), "root": root, "records": records});
        let tie = ask(&mut owner, 2, "spaces.tie", params)
            .await
            .ok_or("That desk did not answer.")?;
        let tie: SpaceTie = serde_json::from_value(tie).map_err(message)?;
        // That desk's own word, in the channel sealed to its member key,
        // of the key its window operates this desk under.
        match &tie.window_key {
            Some(window) => self.tie_window(&key, window),
            None => Ok(()),
        }
    }
}

/// What a convertible desk's own word makes of it.
enum Offer {
    /// Not in this desk's list by its own word: it would be added.
    Joins(Box<(Connection, SpaceJoinOffer)>),
    /// In this desk's list already, by its word and the list's.
    Member,
    /// It names a root and this desk has none: that desk, or one it is
    /// linked with, founded the Space's list, and this desk joins that.
    Rooted,
}

impl Phone {
    /// The link this desktop pairing's conversion goes through: the
    /// pairing is a desktop's own grant here, never a member's seat, and
    /// the desk it names is linked and confirmed in this desk's Space. The
    /// key is the link's, never one the command names.
    fn converting(&self, desk_id: &str) -> Result<String, String> {
        let refused = "This pairing cannot convert that desk.";
        let granted = lock(&self.remote.state).saved.grants.iter().any(|grant| {
            grant.device.id == self.id
                && grant.device.kind == Some(PairKind::Desktop)
                && grant.device.role == DeviceRole::Owner
        });
        if self.member.is_some() || !granted || self.cancel.is_cancelled() {
            return Err(refused.into());
        }
        linked::confirmed_record(&self.remote.agents()?.log, desk_id)
            .and_then(|record| record.key)
            .ok_or_else(|| refused.into())
    }

    /// `spaces.convert_proof`.
    pub(crate) fn convert_proof(&self, desk_id: &str) -> Result<Value, String> {
        let admitter = self.converting(desk_id)?;
        let log = &self.remote.agents()?.log;
        let space = crate::spaces::stored(log)?.ok_or(NOT_IN_SPACE)?;
        let root = list::members(log, &verify)?.map(|members| members.root().to_string());
        let proof = self.remote.join_proof(&space.id, &admitter)?;
        Ok(json!(SpaceJoinOffer {
            space: space.id,
            root,
            subject: self.remote.member_subject()?,
            sign_key: proof.sign_key,
            sig: proof.sig,
        }))
    }

    /// `spaces.tie`.
    pub(crate) fn tie(
        &self,
        desk_id: &str,
        root: Option<&str>,
        records: Option<Vec<SpaceMemberRecord>>,
    ) -> Result<Value, String> {
        let remote = &self.remote;
        let key = self.converting(desk_id)?;
        if let (Some(root), Some(records)) = (root, records)
            && remote
                .noise_key()
                .ok()
                .and_then(|me| remote.member(&me))
                .is_none()
        {
            let change = remote.join_members(root, records)?;
            remote.space_changed(&change);
        }
        if remote
            .member(&key)
            .is_none_or(|member| member.kind != SpaceMemberKind::Desktop)
        {
            return Err("That desk is not a desktop of this Space.".into());
        }
        // The key this desk's own window operates that desk under, when
        // this computer is paired with it: that desk ties it the same way.
        let window_key = relay::paired(&remote.root)
            .iter()
            .any(|desk| desk.desk_id == desk_id && desk.desk_key == key)
            .then(|| Client::new(remote.store.clone()).window_key(&key))
            .flatten();
        let mut s = lock(&remote.state);
        if self.cancel.is_cancelled() {
            return Err("This pairing has ended.".into());
        }
        let mut saved = s.saved.clone();
        let grant = saved
            .grants
            .iter_mut()
            .find(|grant| grant.device.id == self.id)
            .ok_or("This pairing has ended.")?;
        if grant
            .member
            .as_ref()
            .is_some_and(|previous| previous != &key)
        {
            return Err("This window belongs to another desktop.".into());
        }
        // The pairing itself may only request a revocation tie. Its owner
        // must separately authenticate the window over the member link.
        grant.member = Some(key);
        remote.save(&saved)?;
        s.saved = saved;
        Ok(json!(SpaceTie { window_key }))
    }

    /// An owner pairing alone is not a Space admission. Recheck on each
    /// dispatch and snapshot, including after reconnects or a change of root.
    pub(crate) fn owns_work(&self) -> bool {
        let Some(proof) = &self.work_owner else {
            return false;
        };
        self.role == DeviceRole::Owner
            && !self.cancel.is_cancelled()
            && self.remote.work_binding(&proof.key).as_ref() == Some(proof)
            && self.remote.member(&proof.key).is_some_and(|m| {
                m.admission == proof.admission
                    && matches!(
                        (self.kind, m.kind),
                        (Some(PairKind::Phone), SpaceMemberKind::Phone)
                            | (Some(PairKind::Desktop), SpaceMemberKind::Desktop)
                    )
            })
    }

    fn work_setter(&self) -> Result<String, String> {
        if !self.owns_work() {
            return Err(DENIED.into());
        }
        let key = &self.work_owner.as_ref().ok_or(DENIED)?.key;
        Ok(work_device(&self.shown_name(), key))
    }

    /// `desks.answer` from this owner's seat, a phone's or a desktop's,
    /// said to be its answer by the name this desk knows it by.
    pub(crate) fn answer_work(
        &self,
        ask: &str,
        answer: crate::contract::DeskAnswer,
    ) -> Result<(), String> {
        self.remote
            .answer_work_as(ask, answer, &self.work_setter()?, Some(self))
    }

    /// `desks.work` from this owner's seat: the setting, read or set, the
    /// change recorded under this seat's name.
    pub(crate) fn desk_work(
        &self,
        mode: Option<crate::contract::DeskMode>,
    ) -> Result<crate::contract::DeskWork, String> {
        self.remote
            .desk_work_as(mode, &self.work_setter()?, Some(self))
    }

    /// What this desk calls the device behind this seat: a paired one by
    /// the name it paired under; a member of the Space by the person's
    /// name for that desk here, else the name its record gave it.
    pub(crate) fn shown_name(&self) -> String {
        let Some(key) = &self.member else {
            return lock(&self.remote.state)
                .saved
                .all_grants()
                .find(|grant| grant.device.id == self.id)
                .map_or_else(
                    || "A paired device".to_owned(),
                    |grant| grant.device.name.clone(),
                );
        };
        let linked = self.remote.agents().ok().and_then(|agents| {
            crate::linked::records(&agents.log)
                .into_iter()
                .find(|record| record.key.as_deref() == Some(key.as_str()))
                .map(|record| record.shown())
        });
        linked
            .or_else(|| {
                self.remote
                    .member(key)
                    .and_then(|member| member.subject.name)
            })
            .unwrap_or_else(|| "A device of the Space".to_owned())
    }
}

pub(super) async fn receive(owner: &mut Connection) -> Option<Value> {
    let Message::Text(text) = owner.next().await?.ok()? else {
        return None;
    };
    serde_json::from_str(&text).ok()
}

pub(super) async fn ask(
    owner: &mut Connection,
    id: u32,
    cmd: &str,
    params: Value,
) -> Option<Value> {
    let request = json!({"id":id,"cmd":cmd,"params":params});
    owner.send(Message::text(request.to_string())).await.ok()?;
    loop {
        let mut reply = receive(owner).await?;
        if reply["id"] == id {
            return (reply["ok"] == true).then(|| reply["result"].take());
        }
    }
}

/// A stable reference distinguishes equally named devices.
fn work_device(name: &str, key: &str) -> String {
    let short = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, key.as_bytes())
        .simple()
        .to_string();
    format!("{} ({})", crate::linked::plain(name, 64), &short[..12])
}

impl Remote {
    pub(super) fn work_binding(&self, key: &str) -> Option<WorkOwner> {
        let (_, list, me) = self.membership()?;
        Some(WorkOwner {
            key: key.into(),
            root: list.root().into(),
            local: list.trusts(&me)?.admission.clone(),
            target: me,
            admission: list.trusts(key)?.admission.clone(),
        })
    }

    pub(crate) fn local_work_setter(&self) -> String {
        work_device(&desktop_name(), &self.status_desktop_id())
    }
}
