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
use super::space_sync::{ask, receive};
use super::*;
use crate::contract::{
    SpaceConversion, SpaceConvertible, SpaceJoinOffer, SpaceMemberKind, SpaceMemberNamed,
    SpaceMemberRecord, SpaceMemberType, SpaceMembersAnswer, SpaceRemoval, SpaceTie,
};
use crate::linked;
use crate::members::{self as list, Change, Member, Members, NOT_IN_SPACE};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::time::Duration;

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
fn member_device(key: &str) -> String {
    format!("{MEMBER_DEVICE}{}", hash(key))
}
const MEMBER_DEVICE: &str = "member-";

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
        let kind = match self.member(key)?.kind {
            SpaceMemberKind::Desktop => PairKind::Desktop,
            SpaceMemberKind::Phone => PairKind::Phone,
            SpaceMemberKind::Server => return None,
        };
        let id = member_device(key);
        let cancel = {
            let mut s = lock(&self.state);
            if s.endpoints.is_empty() {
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
    /// desk this computer paired with is opened under that pairing, and a
    /// member desk it never paired with under this desk's own key. Nothing
    /// in the core is handed this client: a teammate's tool, a schedule, an
    /// MCP server or an inbound source reaches only `Client::new`, which
    /// holds no member key, so owner traffic to another member starts only
    /// where a window opened it.
    pub fn window_client(self: &Arc<Self>) -> Client {
        let remote = Arc::downgrade(self);
        Client::for_window(
            self.store.clone(),
            Arc::new(move |desk_key: &str| remote.upgrade()?.member_identity(desk_key)),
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
        members
            .desks
            .iter()
            .filter(|desk| desk.subject.key != me)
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

    /// `spaces.members`, as it is served: every record copy says its own id
    /// (`ext.id`), and a desk's says where this desk knows it to be
    /// (`subject.reach`). Neither is in the record as it is signed, stored
    /// or sent to another desk.
    pub(crate) fn space_members_served(&self) -> Option<SpaceMembersAnswer> {
        let mut answer = self.members_answer_with(&|member| self.member_state(member))?;
        let me = self.noise_key().ok()?;
        for record in &mut answer.records {
            let id = list::record_id(record)?;
            record.ext.insert("id".into(), id.into());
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
        Some(answer)
    }

    /// Whether a seat is told this desk answers `spaces.members`.
    pub(crate) fn has_space_members(&self) -> bool {
        self.members_answer().is_some()
    }

    /// The one member `id` names: a desk's id or a device's. Two members
    /// may share an id, which is a label their admissions chose, and then
    /// the id names neither.
    fn member_named(&self, id: &str) -> Result<Member, String> {
        let members = self.space_list()?;
        let mut found = members
            .desks
            .iter()
            .chain(&members.devices)
            .filter(|member| member.subject.id == id);
        match (found.next(), found.next()) {
            (Some(member), None) => Ok(member.clone()),
            (None, _) => Err(NOT_A_MEMBER.into()),
            (Some(_), Some(_)) => {
                Err("Two members of this Space share that id. Remove it at the desk that added it, after renaming one.".into())
            }
        }
    }

    /// `spaces.remove`: with `dry_run`, who would leave with the member and
    /// who of those it added would stay; otherwise the removal, and
    /// everything of that member's ends here at once.
    pub(crate) fn space_remove(
        self: &Arc<Self>,
        id: &str,
        compromised: bool,
        dry_run: bool,
    ) -> Result<Value, String> {
        if self.served.is_some() {
            return Err(AT_A_DESKTOP.into());
        }
        let member = self.member_named(id)?;
        let key = member.subject.key;
        if key == self.noise_key()? {
            return Err("To take this desk out of the Space, leave the Space here.".into());
        }
        if dry_run {
            let falls = self.removal_falls_out(&key, compromised)?;
            let keeps = self
                .removal_falls_out(&key, true)?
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
            saved.converted.remove(key);
            // No older admission may pair it again by itself.
            saved.space_phone_revoked.insert(key.to_owned());
            s.space_admissions.clear();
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
        saved.converted.clear();
        s.space_admissions.clear();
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
            let (removal, change) = self.remove_member(&me, false)?;
            self.hand_over(&removal).await;
            self.members_changed(&change);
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
    /// key, and is not yet a member whose pairing is tied to it. A link
    /// alone, or a pairing alone, converts to nothing.
    fn convertible(&self) -> Result<Vec<Pair>, String> {
        let log = &self.agents()?.log;
        let Some(space) = crate::spaces::stored(log)? else {
            return Ok(Vec::new());
        };
        let paired = relay::paired(&self.root);
        let converted = lock(&self.state).saved.converted.clone();
        Ok(linked::records(log)
            .into_iter()
            .filter(|link| link.confirmed_in(Some(&space)))
            .filter_map(|link| {
                let key = link.key.clone()?;
                let desk = paired
                    .iter()
                    .find(|desk| desk.desk_id == link.desk_id && desk.desk_key == key)?;
                (!converted.contains(&key) || self.member(&key).is_none()).then(|| Pair {
                    desk: desk.clone(),
                    name: link.shown(),
                })
            })
            .collect())
    }

    /// Opens the pairing with a convertible desk and takes its offer: its
    /// own word, inside the channel sealed to the key its link trusts, of
    /// its Space, its root and itself. None unless all of it agrees with
    /// what this desk stores.
    async fn convert_offer(&self, pair: &Pair) -> Option<(Connection, SpaceJoinOffer)> {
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
            && offer
                .root
                .as_ref()
                .is_none_or(|theirs| Some(theirs) == root.as_ref())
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
        agrees.then_some((owner, offer))
    }

    /// `spaces.convert`: from this desktop's own seat, after the person
    /// said so once. With `dry_run` it lists the desks it would make
    /// members and changes nothing. Otherwise this desk founds the list if
    /// the Space has none, admits each desk under the key its link trusts,
    /// hands it the list, and each side ties the older pairing to the
    /// member, so a removal ends that too.
    pub(crate) async fn space_convert(self: &Arc<Self>, dry_run: bool) -> Result<Value, String> {
        if self.served.is_some() {
            return Err(AT_A_DESKTOP.into());
        }
        let pairs = self.convertible()?;
        if dry_run {
            let mut desks = Vec::new();
            for pair in &pairs {
                let offer = tokio::time::timeout(STEP_WITHIN, self.convert_offer(pair)).await;
                if let Ok(Some((_, offer))) = offer {
                    desks.push(SpaceConvertible {
                        desk_id: pair.desk.desk_id.clone(),
                        name: pair.name.clone(),
                        kind: offer.subject.kind.unwrap_or(SpaceMemberKind::Server),
                    });
                }
            }
            return Ok(json!(SpaceConversion { desks }));
        }
        if pairs.is_empty() {
            return Ok(Value::Null);
        }
        let root = self.found_members()?.root().to_string();
        if !self.desktop_member() {
            return Err(NOT_IN_SPACE.into());
        }
        let mut failed = Vec::new();
        for pair in &pairs {
            let converted = tokio::time::timeout(STEP_WITHIN * 2, self.convert_one(pair, &root));
            if !matches!(converted.await, Ok(Ok(()))) {
                failed.push(pair.name.clone());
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

    async fn convert_one(self: &Arc<Self>, pair: &Pair, root: &str) -> Result<(), String> {
        let unreachable = "That desk did not answer.";
        let (mut owner, offer) = self.convert_offer(pair).await.ok_or(unreachable)?;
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
            .ok_or(unreachable)?;
        let tie: SpaceTie = serde_json::from_value(tie).map_err(message)?;
        let mut s = lock(&self.state);
        let mut saved = s.saved.clone();
        // That desk's own word, in the channel sealed to its member key,
        // of the key its window operates this desk under.
        if let Some(window) = &tie.window_key
            && let Some(grant) = saved.grants.iter_mut().find(|grant| {
                grant.device.public_key.as_ref() == Some(window)
                    && grant.device.kind == Some(PairKind::Desktop)
            })
        {
            grant.member = Some(key.clone());
        }
        saved.converted.insert(key);
        self.save(&saved)?;
        s.saved = saved;
        Ok(())
    }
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
        grant.member = Some(key.clone());
        if window_key.is_some() {
            saved.converted.insert(key);
        }
        remote.save(&saved)?;
        s.saved = saved;
        Ok(json!(SpaceTie { window_key }))
    }
}
