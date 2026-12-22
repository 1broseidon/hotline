//! What a Space's member list means for this desk's links: a desk the list
//! admits is linked with by itself, one it removes is cut off at once, and
//! the list itself crosses only a channel between two of its members.
//!
//! - **Admission happens at pairing** ([`settle`]). In the sealed prelude of
//!   a link the person just made, once both desks said the same Space, each
//!   says where it stands in that Space's list. A desktop that is in the
//!   list, or founds it, signs the other desk in on that desk's proof of
//!   its own keys and hands it the whole list; the other joins it. A server
//!   never signs anyone in, and a link that is bound already admits nobody.
//! - **The list is a union** ([`Remote::members_heard`]). Every channel
//!   between two members carries each one's whole list when it opens and
//!   whenever it grows. What arrives is added, never put in the place of
//!   what is held.
//! - **A member is linked with by itself** ([`Remote::members_changed`]).
//!   Records name no address: a desk says where it is in its own roster,
//!   and members pass on where they reach each other as hints, which every
//!   dial holds to the same rule as a dial back.
use super::space::{INVALID, PRELUDE_MAX, read, send};
use super::*;
use crate::contract::{
    SpaceDeskState, SpaceMemberKind, SpaceMemberRecord, SpaceMemberSubject, SpaceMemberType,
    SpaceSnapshot,
};
use crate::members::{self as list, Change, Member, Members};
use crate::remote::channel::Channel;
use crate::remote::members::{JoinProof, verify, verify_join_proof};
use crate::spaces::Space;
use crate::wire::MemberReach;
use std::collections::{HashSet, VecDeque};
use tokio::io::{AsyncRead, AsyncWrite};

/// Why a desk's link is not linked with as it stands: its record was made
/// under an earlier admission of that desk, and is ended first.
const EARLIER_ADMISSION: &str = "This desk's link was made under an earlier admission.";
/// The most of a list one frame carries, well inside [`FRAME_MAX`].
const LIST_FRAME_BYTES: usize = 256 * 1024;
/// How many frames of records one channel may have merged in a minute. A
/// whole list is a few frames, and it is sent only when it grew.
const MERGES_A_MINUTE: usize = 12;
/// The most records one frame, or one joining, may carry: what a list has
/// room for.
const RECORDS_MOST: usize =
    list::RECORDS_MAX + list::REMOVALS_MAX + list::SPACE_SETTING_RECORDS_MAX;
/// The most addresses kept of what one member says of another.
const ADDRESSES_MOST: usize = 4;
/// The most of a refusal that is removal records: the whole refusal is one
/// Noise message.
const REFUSAL_BYTES: usize = 32 * 1024;
/// Where a desk stands in its Space's member list, as it tells the other
/// desk of a link once both have said the same Space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Standing {
    /// The root it pinned for this Space, if it has.
    root: Option<String>,
    /// Its own list admits it.
    member: bool,
    kind: SpaceMemberKind,
    /// Its person just made this link, and it is not bound yet.
    pairing: bool,
    /// The key this desk's own window operates the other desk under, when
    /// this computer is paired with it. Once both are members that desk
    /// ties its grant for the key to this member, so the older pairing ends
    /// with this desk's place in the Space (`spaces.convert` says the same
    /// in `spaces.tie`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<String>,
    /// Whether this link was already confirmed (`SpaceBinding::Bound`) before
    /// the prelude ran. Only confirmed v2 links may auto-promote.
    #[serde(default)]
    confirmed: bool,
    /// Domain-separated X25519 proof of possession for `window`, required for
    /// auto-promotion on confirmed links (never sent for fresh pairings or
    /// unconfirmed links).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window_proof: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Role {
    /// This desk signs the other in.
    Admit,
    /// The other desk signs this one in.
    Join,
    /// Nobody is added: both are in already, or neither may add the other.
    Neither,
    /// Each pinned another root for the one Space id.
    Conflict,
}

/// Who adds whom, worked out alike on both desks from what each said. Only
/// a desktop adds a desk: one already in the list, or, where neither desk
/// has a list, the one that founds it (`lower` settles two desktops).
/// A confirmed link whose desks already share an owner pairing in
/// `desks.json` / desktop owner grants (`auto_promote`) promotes straight
/// into the signed Space on connect instead of requiring manual conversion.
fn role(mine: &Standing, theirs: &Standing, lower: bool, auto_promote: bool) -> Role {
    if let (Some(here), Some(there)) = (&mine.root, &theirs.root)
        && here != there
    {
        return Role::Conflict;
    }
    let adds = |desk: &Standing, other: &Standing| {
        desk.kind == SpaceMemberKind::Desktop
            && !other.member
            && (desk.member || (desk.root.is_none() && other.root.is_none()))
    };
    let role = match (adds(mine, theirs), adds(theirs, mine)) {
        (true, false) => Role::Admit,
        (false, true) => Role::Join,
        (true, true) if lower => Role::Admit,
        (true, true) => Role::Join,
        (false, false) => Role::Neither,
    };
    // A desk is added only by a link both people just made, or by an
    // existing confirmed link backed by an owner pairing (`desks.json`).
    if (mine.pairing && theirs.pairing) || auto_promote {
        role
    } else {
        Role::Neither
    }
}

/// The prelude's last step between two desks that speak member lists.
/// Answers the root both are in, once they are.
#[expect(
    clippy::too_many_arguments,
    reason = "prelude state carried directly from space::agree"
)]
pub(super) async fn settle<S: AsyncRead + AsyncWrite + Unpin>(
    remote: &Arc<Remote>,
    channel: &mut Channel<S>,
    desk_id: &str,
    key: &str,
    space: &Space,
    pairing: bool,
    confirmed: bool,
    speaks_members_v2: bool,
    asked_by: Option<&str>,
    ended: &CancellationToken,
) -> Result<Option<String>, String> {
    let mine = remote.standing(
        pairing,
        confirmed,
        speaks_members_v2,
        desk_id,
        key,
        &space.id,
    )?;
    send(channel, json!({"members": mine})).await?;
    let theirs: Standing =
        serde_json::from_value(read(channel, PRELUDE_MAX).await?["members"].clone())
            .map_err(|_| INVALID)?;
    if ended.is_cancelled() {
        return Err(linked::RELINK.into());
    }
    let auto_promote_proof = if speaks_members_v2 && !pairing && !theirs.pairing {
        let verified_theirs = confirmed
            && theirs.confirmed
            && remote.verify_desktop_owner_proof(
                desk_id,
                key,
                &space.id,
                theirs.window.as_deref(),
                theirs.window_proof.as_deref(),
            );
        send(channel, json!({"promote": verified_theirs})).await?;
        let peer_verified = read(channel, PRELUDE_MAX).await?["promote"] == true;
        if !(confirmed && theirs.confirmed) {
            None
        } else if verified_theirs {
            Some((theirs.window.clone(), theirs.window_proof.clone(), true))
        } else if mine.window_proof.is_some() && peer_verified {
            Some((mine.window.clone(), mine.window_proof.clone(), false))
        } else {
            None
        }
    } else {
        None
    };
    let auto_promote = auto_promote_proof.is_some();
    let lower = remote.status_desktop_id().as_str() < desk_id;
    let window = theirs.window.as_deref();
    let root = match role(&mine, &theirs, lower, auto_promote) {
        // Two roots for one Space id are two Spaces, and are never merged.
        Role::Conflict if pairing => return Err(linked::DIFFERENT_SPACES.into()),
        Role::Conflict => None,
        Role::Neither => mine
            .root
            .filter(|root| mine.member && theirs.member && theirs.root.as_ref() == Some(root)),
        Role::Admit => {
            remote
                .admit_over(
                    channel,
                    desk_id,
                    key,
                    space,
                    pairing,
                    ended,
                    auto_promote_proof.as_ref(),
                )
                .await?
        }
        Role::Join => {
            remote
                .join_over(
                    channel,
                    desk_id,
                    key,
                    space,
                    pairing,
                    ended,
                    auto_promote_proof.as_ref(),
                    asked_by,
                    window,
                )
                .await?
        }
    };
    // Both are members under one root, however they came to be.
    if root.is_some() {
        remote.tie_pairing(key, asked_by, window)?;
    }
    Ok(root)
}

/// What a joining desk asks the admitting one, inside the sealed channel.
#[derive(Serialize, Deserialize)]
struct Join {
    subject: SpaceMemberSubject,
    proof: JoinProof,
}

/// The records in an order a desk can take them a frame at a time: each
/// after the admission its signer signed it under, and settings after
/// everything else, cut into frames. A desk merges each frame as it comes,
/// and which of a desk's changes to a setting it keeps depends on that
/// desk's removals, so those are held first.
fn in_frames(records: Vec<SpaceMemberRecord>) -> Vec<Vec<SpaceMemberRecord>> {
    let mut waiting: Vec<(Option<String>, SpaceMemberRecord)> = records
        .into_iter()
        .map(|record| (list::record_id(&record), record))
        .collect();
    let mut placed: HashSet<String> = HashSet::new();
    let mut ordered = Vec::with_capacity(waiting.len());
    while !waiting.is_empty() {
        let (ready, later): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|(_, record)| {
            record
                .ext
                .get("signerAdmission")
                .and_then(Value::as_str)
                .is_none_or(|under| placed.contains(under))
        });
        if ready.is_empty() {
            // Nothing they were signed under is held: they go last, as they are.
            ordered.extend(later.into_iter().map(|(_, record)| record));
            break;
        }
        for (id, record) in ready {
            placed.extend(id);
            ordered.push(record);
        }
        waiting = later;
    }
    ordered.sort_by_key(|record| record.record_type == SpaceMemberType::Setting);
    let mut frames = vec![Vec::new()];
    let mut size = 0;
    for record in ordered {
        let bytes = serde_json::to_vec(&record).map_or(0, |bytes| bytes.len());
        if size + bytes > LIST_FRAME_BYTES && size > 0 {
            frames.push(Vec::new());
            size = 0;
        }
        size += bytes;
        if let Some(frame) = frames.last_mut() {
            frame.push(record);
        }
    }
    frames
}

/// The addresses another member named for a desk, as the three a link
/// keeps: its relay address, its own listener (a bare IP address), and
/// anything else as its public address. The first of each is kept.
fn reach_from(addresses: Vec<String>) -> LinkReach {
    let mut reach = LinkReach::default();
    for address in addresses.into_iter().take(ADDRESSES_MOST) {
        let bare = url::Url::parse(&address).is_ok_and(|url| {
            matches!(url.host(), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_)))
                && matches!(url.path(), "" | "/")
        });
        let slot = if client::relay_desk_id(&address).is_some() {
            &mut reach.relay
        } else if bare {
            &mut reach.url
        } else {
            &mut reach.public
        };
        slot.get_or_insert(address);
    }
    reach
}

fn addresses(reach: LinkReach) -> Vec<String> {
    [reach.url, reach.public, reach.relay]
        .into_iter()
        .flatten()
        .collect()
}

impl Remote {
    fn desk_noise_key(&self) -> Result<String, String> {
        Ok(URL_SAFE_NO_PAD.encode(self.noise_keys()?.1))
    }

    /// This desk's Space, its member list and this desk's own key, while
    /// the list admits this desk. A desk that was removed, or never joined,
    /// reads nobody as a member.
    pub(in crate::remote) fn membership(&self) -> Option<(Space, Members, String)> {
        let log = &self.agents().ok()?.log;
        let space = crate::spaces::stored(log).ok()??;
        let members = list::members(log, &verify).ok()??;
        let me = self.desk_noise_key().ok()?;
        members.trusts(&me)?;
        Some((space, members, me))
    }

    /// Whether this desk's list holds `key` removed: its key opens no link
    /// here whatever record is still being taken away.
    pub(super) fn removed_from_space(&self, key: &str) -> bool {
        self.membership()
            .is_some_and(|(_, members, _)| members.removed.iter().any(|removed| removed == key))
    }

    /// Whether the link `record` may open or be dialled under the Space's
    /// list as it stands: the list holds its desk by the record's key and
    /// desk id under the very admission the record was made under. A
    /// record of an earlier admission of that key, one whose key the list
    /// no longer holds, and any record bound to an admission while the
    /// list cannot be read, are not. A record from before records carried
    /// their admission holds only where the list has never admitted its
    /// key under any other: never admitted at all (a link outside the
    /// Space's list), or admitted once and still standing.
    pub(in crate::remote) fn bound_to_admission(&self, record: &Record) -> bool {
        let Some(key) = record.key.as_deref() else {
            return record.admission.is_none();
        };
        let Some((space, members, _)) = self.membership() else {
            return record.admission.is_none();
        };
        // On its way here ([`linked::SpaceBinding::Moving`]) for longer than
        // an ask is good for, though the list holds its desk: it was cut
        // short before it was bound, and nothing else ends it.
        if members.trusts(key).is_some()
            && matches!(record.space, Some(linked::SpaceBinding::Moving { .. }))
            && record.space_error(Some(&space)).is_some()
        {
            return false;
        }
        match (members.trusts(key), record.admission.as_deref()) {
            (Some(member), Some(admission)) => {
                member.admission == admission && member.subject.id == record.desk_id
            }
            (Some(member), None) => {
                member.subject.id == record.desk_id && members.admissions(key) == 1
            }
            (None, Some(_)) => false,
            (None, None) => members.admissions(key) == 0,
        }
    }

    /// Ends the link of `stale`, a record not bound to the admission the
    /// list holds its desk by now ([`Self::bound_to_admission`]), as an
    /// unlink does, with its grants and what waited for it, and then links
    /// with that desk again under its admission of now. Only that exact
    /// record is ended, its key under its admission, so a link made again
    /// meanwhile is kept. Called wherever such a record is refused: at the
    /// door, in a dial, and when the list admits the desk again. That is
    /// how an end cut short, by a restart or a failure, is finished.
    pub(super) fn end_stale_link(self: &Arc<Self>, stale: &Record) {
        let Ok(Agents { room, .. }) = self.agents() else {
            return;
        };
        let (remote, room, key) = (self.clone(), room.clone(), stale.key.clone());
        let (desk_id, admission) = (stale.desk_id.clone(), stale.admission.clone());
        tokio::spawn(async move {
            if let Err(error) = room
                .unlinked_if_still(&desk_id, key.as_deref(), admission.as_deref())
                .await
            {
                eprintln!(
                    "[link] {desk_id} of an earlier admission could not be ended here: {error}"
                );
                return;
            }
            let (Some((space, members, me)), Ok(links)) =
                (remote.membership(), remote.link_registry())
            else {
                return;
            };
            // The same computer may have had another id before Spaces.
            if let Some(desk) = members.desks.iter().find(|desk| {
                desk.subject.key != me
                    && (desk.subject.id == desk_id || key.as_ref() == Some(&desk.subject.key))
            }) {
                remote.link_admitted(desk, &space, &members, &links);
            }
        });
    }

    /// What a key refused at this desk's doors (`/v2`, `/v2/link`) is told,
    /// sealed to that key by the handshake that proved it: that it is not
    /// authorised and, when this desk's list holds that key removed, the
    /// removals of it. A desk removed while it was away is dialled by
    /// nobody and sent no list, so this is how it hears. The records name
    /// only the caller's own key and the ids its removal kept; nothing else
    /// of the list goes to a key that is not in it.
    pub(in crate::remote) fn refusal(&self, key: &str) -> Vec<u8> {
        let removals = self
            .membership()
            .filter(|(_, members, _)| members.removed.iter().any(|removed| removed == key))
            .map(|(_, members, _)| members.removals(key))
            .unwrap_or_default();
        let mut told = Vec::new();
        let mut size = 0usize;
        // In id order, as many as one message holds: any one of them is
        // enough for that desk to leave.
        for record in removals {
            let bytes = serde_json::to_vec(&record).map_or(usize::MAX, |bytes| bytes.len());
            if size.saturating_add(bytes) > REFUSAL_BYTES {
                break;
            }
            size += bytes;
            told.push(record);
        }
        if told.is_empty() {
            return sealed::DEVICE_REJECTED.to_vec();
        }
        json!({"error": "device_not_authorized", "removed": told})
            .to_string()
            .into_bytes()
    }

    /// The desk holding `from` refused this desk's key and handed back
    /// removals of it ([`Self::refusal`]). They are taken only from a desk
    /// this desk's list holds as a member, only if each is a removal of
    /// this desk's own key, and only those whose signer this desk's own
    /// list still holds as a member: a desk this one already holds removed
    /// may have signed this desk out on a desk that has not heard, and
    /// that record is not taken here, where sync would never have brought
    /// it. What is left goes through the same merge as any record. Answers
    /// whether this desk is out of its Space now; it leaves on the spot.
    pub(in crate::remote) fn told_removed(
        self: &Arc<Self>,
        from: &str,
        records: Vec<SpaceMemberRecord>,
    ) -> bool {
        let Some((_, members, me)) = self.membership() else {
            return false;
        };
        let taken = members.desks.iter().any(|desk| desk.subject.key == from)
            && records.len() <= list::REMOVALS_MAX
            && records.iter().all(|record| {
                record.record_type == SpaceMemberType::Remove && record.subject.key == me
            });
        let records: Vec<SpaceMemberRecord> = records
            .into_iter()
            .filter(|record| members.signer_stands(record))
            .collect();
        if !taken || records.is_empty() {
            return false;
        }
        let Ok(change) = self.merge_members(records) else {
            return false;
        };
        self.members_changed(&change);
        change.removed_self
    }

    fn standing(
        &self,
        pairing: bool,
        confirmed: bool,
        speaks_v2: bool,
        desk_id: &str,
        key: &str,
        space_id: &str,
    ) -> Result<Standing, String> {
        let members = list::members(&self.agents()?.log, &verify)?;
        let me = self.desk_noise_key()?;
        let paired_with = relay::paired(&self.root)
            .iter()
            .any(|desk| desk.desk_id == desk_id && desk.desk_key == key);
        let (window, window_proof) = if !pairing && confirmed && speaks_v2 && paired_with {
            match Client::new(self.store.clone()).window_promote_proof(
                key,
                space_id,
                &me,
                &self.status_desktop_id(),
                desk_id,
            ) {
                Some((window, proof)) => (Some(window), Some(proof)),
                None => (None, None),
            }
        } else if pairing && paired_with {
            (Client::new(self.store.clone()).window_key(key), None)
        } else {
            (None, None)
        };
        Ok(Standing {
            window,
            confirmed: !pairing && confirmed,
            window_proof,
            root: members.as_ref().map(|members| members.root().to_string()),
            member: members
                .as_ref()
                .is_some_and(|members| members.trusts(&me).is_some()),
            kind: if self.served.is_some() {
                SpaceMemberKind::Server
            } else {
                SpaceMemberKind::Desktop
            },
            pairing,
        })
    }

    /// Lock-free core of [`Self::verify_desktop_owner_proof`]: reads
    /// `saved.grants` directly so callers already holding `Remote.state`
    /// never re-lock it inside `RECORDS` or `WRITE`.
    #[expect(
        clippy::too_many_arguments,
        reason = "takes pre-loaded saved state and keys to enforce WRITE -> Remote.state -> RECORDS lock order"
    )]
    fn verify_desktop_owner_proof_locked(
        saved: &Saved,
        noise_keys: &([u8; 32], [u8; 32]),
        my_desk_id: &str,
        desk_id: &str,
        key: &str,
        space_id: &str,
        window: Option<&str>,
        proof: Option<&str>,
    ) -> bool {
        let (Some(window), Some(proof)) = (window, proof) else {
            return false;
        };
        let granted = saved.grants.iter().any(|grant| {
            grant.device.public_key.as_deref() == Some(window)
                && grant.device.role == DeviceRole::Owner
                && grant.device.kind == Some(PairKind::Desktop)
                && grant.member.as_deref().is_none_or(|member| member == key)
        });
        if !granted {
            return false;
        }
        let Ok(window_pub) = client::decode_key(window) else {
            return false;
        };
        let (private, public) = *noise_keys;
        let Some(shared) = client::x25519_shared(&private, &window_pub) else {
            return false;
        };
        let my_key = URL_SAFE_NO_PAD.encode(public);
        let expected =
            client::promote_proof_digest(&shared, space_id, key, &my_key, desk_id, my_desk_id);
        let expected_bytes = expected.as_bytes();
        let proof_bytes = proof.as_bytes();
        if expected_bytes.len() != proof_bytes.len() {
            return false;
        }
        let mut diff = 0u8;
        for (a, b) in expected_bytes.iter().zip(proof_bytes.iter()) {
            diff |= a ^ b;
        }
        diff == 0
    }

    /// Verifies that `window` is a typed `PairKind::Desktop` owner grant on
    /// this desk (untied or tied to `key`) and that `proof` matches the
    /// domain-separated X25519 shared secret derived with this desk's static
    /// Noise private key. Untyped (`kind: None`), Phone, and Desk grants never
    /// qualify for auto-promotion.
    fn verify_desktop_owner_proof(
        &self,
        desk_id: &str,
        key: &str,
        space_id: &str,
        window: Option<&str>,
        proof: Option<&str>,
    ) -> bool {
        let Ok(noise_keys) = self.noise_keys() else {
            return false;
        };
        let state = lock(&self.state);
        Self::verify_desktop_owner_proof_locked(
            &state.saved,
            &noise_keys,
            &state.saved.desktop_id,
            desk_id,
            key,
            space_id,
            window,
            proof,
        )
    }

    /// Signs the desk of this link in, on its own proof, and hands it the
    /// list. A desk that cannot be added is told so and stays linked as two
    /// desks were before lists: nothing about the link fails.
    #[expect(
        clippy::too_many_arguments,
        reason = "admit_over rechecks the exact prelude proof at commit"
    )]
    async fn admit_over<S: AsyncRead + AsyncWrite + Unpin>(
        self: &Arc<Self>,
        channel: &mut Channel<S>,
        desk_id: &str,
        key: &str,
        space: &Space,
        pairing: bool,
        ended: &CancellationToken,
        auto_promote_proof: Option<&(Option<String>, Option<String>, bool)>,
    ) -> Result<Option<String>, String> {
        let asked: Join = serde_json::from_value(read(channel, PRELUDE_MAX).await?["join"].clone())
            .map_err(|_| INVALID)?;
        let (root, records, change) = match self.admit_joiner(
            asked,
            desk_id,
            key,
            space,
            pairing,
            ended,
            auto_promote_proof,
        ) {
            Ok(admitted) => admitted,
            Err(error) => {
                eprintln!("[link] {desk_id} was not added to this Space: {error}");
                send(channel, json!({"admitted": null})).await?;
                return Ok(None);
            }
        };
        // Told before the joiner answers: the admission stands here whether
        // or not this channel lives to hear it was taken.
        self.members_changed(&change);
        let snapshot = self.current_snapshot();
        let frames = in_frames(records);
        let last = frames.len() - 1;
        for (index, records) in frames.into_iter().enumerate() {
            let mut frame =
                json!({"admitted": {"root": root, "records": records, "more": index < last}});
            if index == last
                && let Some(snap) = &snapshot
            {
                frame["admitted"]["snapshot"] = json!(snap);
            }
            send(channel, frame).await?;
        }
        if read(channel, PRELUDE_MAX).await?["member"] != true {
            return Err(INVALID.into());
        }
        Ok(Some(root))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "runs lock-free against pre-loaded Remote.state and keys while holding WRITE -> Remote.state -> RECORDS"
    )]
    pub(in crate::remote) fn recheck_join_or_admit(
        &self,
        saved: &Saved,
        noise_keys: &([u8; 32], [u8; 32]),
        my_desk_id: &str,
        desk_id: &str,
        key: &str,
        space: &Space,
        pairing: bool,
        ended: &CancellationToken,
        auto_promote_proof: Option<&(Option<String>, Option<String>, bool)>,
    ) -> Result<(), String> {
        if ended.is_cancelled() {
            return Err(linked::RELINK.into());
        }
        let log = &self.agents()?.log;
        let current = crate::spaces::stored(log)?;
        let record = linked::record(log, desk_id).ok_or(linked::RELINK)?;
        if record.key.as_deref() != Some(key) || current.as_ref().is_none_or(|s| s.id != space.id) {
            return Err(linked::RELINK.into());
        }
        // A desk that was asked in joins only while that ask still stands:
        // the pairing it came over may have ended since this desk moved.
        if let Some(linked::SpaceBinding::Moving { window, .. }) = &record.space
            && (record.space_error(current.as_ref()).is_some()
                || !crate::remote::coming::asker_stands(saved, window, key))
        {
            return Err(linked::RELINK.into());
        }
        if !pairing {
            if !record.confirmed_in(current.as_ref()) {
                return Err("That link is not confirmed for auto-promotion.".into());
            }
            let still_proven = match auto_promote_proof {
                Some((window, proof, true)) => Self::verify_desktop_owner_proof_locked(
                    saved,
                    noise_keys,
                    my_desk_id,
                    desk_id,
                    key,
                    &space.id,
                    window.as_deref(),
                    proof.as_deref(),
                ),
                Some((window, _, false)) => {
                    window.is_some()
                        && relay::paired(&self.root)
                            .iter()
                            .any(|desk| desk.desk_id == desk_id && desk.desk_key == key)
                        && Client::new(self.store.clone()).window_key(key).as_deref()
                            == window.as_deref()
                }
                None => false,
            };
            if !still_proven {
                return Err("That desktop owner proof is no longer valid.".into());
            }
        }
        Ok(())
    }

    /// The checks an admission is signed after: the Noise key is the
    /// channel's own, never one the frame names for another desk; the
    /// signing key is proved by its signature over this Space and both
    /// Noise keys; and this desk is a desktop in the list, founding it
    /// first if its Space has none.
    #[expect(
        clippy::too_many_arguments,
        reason = "admit_joiner rechecks the exact prelude proof at commit"
    )]
    fn admit_joiner(
        &self,
        asked: Join,
        desk_id: &str,
        key: &str,
        space: &Space,
        pairing: bool,
        ended: &CancellationToken,
        auto_promote_proof: Option<&(Option<String>, Option<String>, bool)>,
    ) -> Result<(String, Vec<SpaceMemberRecord>, Change), String> {
        let Join { mut subject, proof } = asked;
        if self.served.is_some() {
            return Err("A server adds no desk to a Space.".into());
        }
        self.keep_desk_id()?;
        let noise_keys = self.noise_keys()?;
        let signing_key = self.signing_key()?;
        let me_subject = self.member_subject()?;
        let my_desk_id = me_subject.id.clone();
        let me = URL_SAFE_NO_PAD.encode(noise_keys.1);
        if subject.key != key
            || subject.id != desk_id
            || subject.sign_key.as_deref() != Some(proof.sign_key.as_str())
            || !matches!(
                subject.kind,
                Some(SpaceMemberKind::Desktop | SpaceMemberKind::Server)
            )
            || !verify_join_proof(&proof, &space.id, key, &me)
        {
            return Err("That desk did not prove its keys.".into());
        }
        {
            let state = lock(&self.state);
            self.recheck_join_or_admit(
                &state.saved,
                &noise_keys,
                &my_desk_id,
                desk_id,
                key,
                space,
                pairing,
                ended,
                auto_promote_proof,
            )?;
        }
        // A record names no address, and a name is plain text.
        subject.reach = None;
        // A kind is a grant, and here the person gave it before the desk was
        // reached: it may turn out to be less than they were shown, never more.
        if subject.kind == Some(SpaceMemberKind::Desktop)
            && crate::coming::coming(&self.agents()?.log, &space.id)
                .iter()
                .any(|one| one.desk.key == key && one.desk.kind != SpaceMemberKind::Desktop)
        {
            return Err("That desk is a desktop, and was chosen as a server.".into());
        }
        subject.name = subject
            .name
            .map(|name| linked::plain(&name, 48))
            .filter(|name| !name.is_empty());
        let agents = self.agents()?;
        if list::members(&agents.log, &verify)?.is_none() {
            self.found_members()?;
        }
        let (after, change) = {
            let admission = list::hold_admission(&agents.log);
            let state = lock(&self.state);
            list::admit_checked(&admission, &me, &verify, |before| {
                self.recheck_join_or_admit(
                    &state.saved,
                    &noise_keys,
                    &my_desk_id,
                    desk_id,
                    key,
                    space,
                    pairing,
                    ended,
                    auto_promote_proof,
                )?;
                if !pairing
                    && (before.removed.iter().any(|removed| removed == key)
                        || !before.removals_of(key).is_empty())
                {
                    return Err("That desk was removed from this Space.".into());
                }
                // Asked again after a channel that died mid-way: the admission it
                // was given then stands, and no second one is signed.
                let admitted = before.trusts(key).is_some_and(|member| {
                    member.subject.id == subject.id
                        && member.subject.sign_key == subject.sign_key
                        && Some(member.kind) == subject.kind
                });
                if admitted {
                    return Ok(None);
                }
                let record_type = if subject.kind == Some(SpaceMemberKind::Phone) {
                    SpaceMemberType::Device
                } else {
                    SpaceMemberType::Desk
                };
                Ok(Some(Self::sign_member_with_keys(
                    &me_subject,
                    &signing_key,
                    &space.id,
                    before,
                    record_type,
                    subject,
                    serde_json::Map::new(),
                    pairing,
                )?))
            })?
        };
        if change.stored {
            let _ = self.sync_snapshot_from_members(false);
        }
        Ok((after.root().to_string(), after.records(), change))
    }

    /// Asks the desk of this link to sign this desk in, and joins the list
    /// it hands over. The only place this desk joins a list it did not
    /// found: a record naming this desk that arrives any other way puts it
    /// in nothing.
    #[expect(
        clippy::too_many_arguments,
        reason = "join_over rechecks the exact prelude link and owner proof under lock"
    )]
    async fn join_over<S: AsyncRead + AsyncWrite + Unpin>(
        self: &Arc<Self>,
        channel: &mut Channel<S>,
        desk_id: &str,
        key: &str,
        space: &Space,
        pairing: bool,
        ended: &CancellationToken,
        auto_promote_proof: Option<&(Option<String>, Option<String>, bool)>,
        asked_by: Option<&str>,
        window: Option<&str>,
    ) -> Result<Option<String>, String> {
        self.keep_desk_id()?;
        let ask = Join {
            subject: self.member_subject()?,
            proof: self.join_proof(&space.id, key)?,
        };
        send(channel, json!({"join": ask})).await?;
        let mut records: Vec<SpaceMemberRecord> = Vec::new();
        let (root, snapshot) = loop {
            let frame = read(channel, FRAME_MAX).await?;
            let admitted = frame.get("admitted").ok_or(INVALID)?;
            // That desk adds nobody: the link stays a link between two desks.
            if admitted.is_null() {
                return Ok(None);
            }
            let more: Vec<SpaceMemberRecord> =
                serde_json::from_value(admitted["records"].clone()).map_err(|_| INVALID)?;
            records.extend(more);
            if records.len() > RECORDS_MOST {
                return Err(INVALID.into());
            }
            if admitted["more"] != true {
                let root = admitted["root"].as_str().ok_or(INVALID)?.to_string();
                let snapshot: Option<SpaceSnapshot> = admitted
                    .get("snapshot")
                    .and_then(|value| serde_json::from_value(value.clone()).ok());
                break (root, snapshot);
            }
        };
        self.keep_desk_id()?;
        let noise_keys = self.noise_keys()?;
        let me_subject = self.member_subject()?;
        let my_desk_id = me_subject.id.clone();
        let agents = self.agents()?;
        let (mut change, snapshot_updated) = {
            let admission = list::hold_admission(&agents.log);
            let state = lock(&self.state);
            list::join_checked(
                &admission,
                &me_subject,
                &root,
                records,
                snapshot.as_ref(),
                &verify,
                || {
                    self.recheck_join_or_admit(
                        &state.saved,
                        &noise_keys,
                        &my_desk_id,
                        desk_id,
                        key,
                        space,
                        pairing,
                        ended,
                        auto_promote_proof,
                    )
                    .map_err(|_| linked::RELINK.to_string())
                },
            )?
        };
        if snapshot_updated {
            change.settings = true;
            change.stored = true;
        }
        // This desk is in the list whatever becomes of the channel, so all
        // that goes with it is done before the other desk is told: one that
        // hung up here would keep a place no pairing ends.
        self.members_changed(&change);
        self.tie_pairing(key, asked_by, window)?;
        if asked_by.is_some() {
            crate::spaces::moved(&agents.log, space)?;
        }
        send(channel, json!({"member": true})).await?;
        Ok(Some(root))
    }

    /// The older pairing of a member's window here is the member's from now
    /// on. Where that desk asked this one in, it is the pairing it asked
    /// over, whatever it names now, so removing either ends both.
    fn tie_pairing(
        &self,
        key: &str,
        asked_by: Option<&str>,
        window: Option<&str>,
    ) -> Result<(), String> {
        if let Some(window) = asked_by.or(window) {
            self.tie_window(key, window)?;
        }
        if let Some(window) = asked_by {
            self.refuse_member_unless_paired(key, window)?;
        }
        Ok(())
    }

    /// Keeps a link record for a desk member of this desk's Space: bound to
    /// the Space under the key its admission names, taking messages as the
    /// Space says. Neither desk made it, so each dials the other where it
    /// is known to be. Answers whether one was made now.
    fn link_member(&self, member: &Member, space: &Space) -> Result<bool, String> {
        let log = &self.agents()?.log;
        let links = self.link_registry()?;
        let (id, key) = (&member.subject.id, &member.subject.key);
        if !linked::valid_desk_id(id) || *id == self.status_desktop_id() {
            return Err("That is not another desk's id.".into());
        }
        let name = member
            .subject
            .name
            .as_deref()
            .map(|name| linked::plain(name, 80))
            .filter(|name| !name.is_empty());
        let records = linked::records(log);
        if let Some(record) = records.iter().find(|record| record.desk_id == *id) {
            // A link from before Spaces, or one this desk meant to move over
            // and did not, opens nothing. The list's word replaces it.
            let unbound = match &record.space {
                None => true,
                Some(linked::SpaceBinding::Moving { .. }) => {
                    record.space_error(Some(space)).is_some()
                }
                _ => false,
            };
            // The desk that dialled an old link kept no key on it, and dialled
            // the one it is paired with.
            let same = match &record.key {
                Some(kept) => kept == key,
                None => relay::paired(&self.root)
                    .iter()
                    .any(|desk| desk.desk_id == *id && desk.desk_key == *key),
            };
            return if unbound && same {
                Err(EARLIER_ADMISSION.into())
            } else if record.key.as_ref() != Some(key) {
                Err(linked::UNLINK_FIRST.into())
            } else if self.bound_to_admission(record) {
                if let Some(name) = name.filter(|_| named_as_old_desktop(&record.name)) {
                    linked::update(log, id, |record| {
                        let changed = record.name != name;
                        record.name.clone_from(&name);
                        changed
                    })?;
                }
                Ok(false)
            } else {
                Err(EARLIER_ADMISSION.into())
            };
        }
        if !linked::from_before_spaces(log, key).is_empty() {
            return Err(EARLIER_ADMISSION.into());
        }
        if linked::key_elsewhere(log, id, key) {
            return Err(linked::UNLINK_FIRST.into());
        }
        if records.len() >= v2::LINKS_MAX {
            return Err(TOO_MANY.into());
        }
        linked::save(
            log,
            &Record {
                desk_id: id.clone(),
                name: name.unwrap_or_else(|| id.clone()),
                dials: false,
                key: Some(key.clone()),
                // Where another member said it is, until it says so itself.
                endpoints: links
                    .hint(id)
                    .and_then(|hint| client::dial_back_at(hint, id, self.loopback_here())),
                teammates: Vec::new(),
                called: None,
                whole: false,
                space: Some(linked::SpaceBinding::Bound {
                    id: space.id.clone(),
                    key: key.clone(),
                }),
                unconfirmed: None,
                admission: Some(member.admission.clone()),
                found: false,
                found_claim: None,
            },
        )?;
        Ok(true)
    }

    /// Space-wide communications are read directly from Space state (`comms`).
    /// Propagates side effects (settling cards, stopping fetches, closing
    /// unsent mail, waking held items, nudging links) after the switch flips.
    pub(super) fn follow_space_comms(self: &Arc<Self>, _only: Option<&str>) {
        let Ok(Agents { room, .. }) = self.agents() else {
            return;
        };
        let room = room.clone();
        tokio::spawn(async move {
            room.apply_space_comms().await;
        });
    }

    /// Applies what a change to the member list means on this desk: publish
    /// to members, link to new desks, drop removed ones, leave if we were
    /// removed.
    pub(crate) fn members_changed(self: &Arc<Self>, change: &Change) {
        self.bump_members_watch();
        let (Ok(links), Ok(Agents { log, room, .. })) = (self.link_registry(), self.agents())
        else {
            return;
        };
        // What the list no longer names ends at this desk's device door
        // in the same step as its link, however this desk heard of it.
        for key in &change.removed {
            self.revoke_member_key(key);
        }
        self.admitted_again(change);
        self.reseat_admitted_phones(change);
        if change.removed_self {
            self.end_space_grants();
        }
        if change.stored {
            self.refresh_space_relay(change.removed_self || !change.removed.is_empty());
        }
        let records = linked::records(log);
        // A removed desk's channel, calls and dialler end before anything
        // else is looked at; what was held for it closes right after. A
        // desk removed itself keeps no link the Space gave it.
        let gone: Vec<String> = records
            .iter()
            .filter(|record| {
                change.removed_self
                    || record
                        .key
                        .as_ref()
                        .is_some_and(|key| change.removed.contains(key))
            })
            .map(|record| record.desk_id.clone())
            .collect();
        for desk_id in &gone {
            links.forget(desk_id);
        }
        // A desk removed and admitted again in the same change is linked
        // with only once its old link has ended: linking first would find
        // the old record still there and dial on it, and the unlink would
        // then take that new channel away with the grants of the old
        // admission.
        let (again, new): (Vec<&Member>, Vec<&Member>) = change
            .desks
            .iter()
            .partition(|desk| !gone.is_empty() && change.removed.contains(&desk.subject.key));
        if change.removed_self || !gone.is_empty() {
            let (remote, room, leave) = (self.clone(), room.clone(), change.removed_self);
            let links = links.clone();
            let again: Vec<String> = again.iter().map(|desk| desk.subject.key.clone()).collect();
            tokio::spawn(async move {
                let mut ended = HashSet::new();
                for desk_id in gone {
                    match room.unlinked(&desk_id).await {
                        Ok(()) => {
                            ended.insert(desk_id);
                        }
                        Err(error) => {
                            eprintln!("[link] {desk_id} could not be ended here: {error}");
                        }
                    }
                }
                if leave {
                    if let Err(error) = remote.leave_removed() {
                        eprintln!("[link] this desk could not leave its Space: {error}");
                    }
                    return;
                }
                // As the list names each one now. A desk whose old link did
                // not end, or that was removed again meanwhile, is not linked.
                let Some((space, members, me)) = remote.membership() else {
                    return;
                };
                for key in again.iter().filter(|key| **key != me) {
                    if let Some(desk) = members.trusts(key)
                        && ended.contains(&desk.subject.id)
                    {
                        remote.link_admitted(desk, &space, &members, &links);
                    }
                }
            });
        }
        if change.removed_self {
            return;
        }
        let Some((space, members, me)) = self.membership() else {
            return;
        };
        for desk in new.into_iter().filter(|desk| desk.subject.key != me) {
            self.link_admitted(desk, &space, &members, &links);
        }
        if change.settings {
            self.follow_space_comms(None);
        }
        if change.stored {
            // The room copy of the settings the Space keeps, before the
            // desks are nudged with what changed.
            if let Err(error) = self.follow_space_settings() {
                eprintln!("[space] this desk's room did not take the Space's settings: {error}");
            }
            for record in linked::records(log) {
                links.nudge(&record.desk_id);
            }
        }
    }

    /// Links with a desk the list admits, and dials it.
    pub(super) fn link_admitted(
        self: &Arc<Self>,
        desk: &Member,
        space: &Space,
        members: &Members,
        links: &linked::Links,
    ) {
        let id = &desk.subject.id;
        match self.link_member(desk, space) {
            Err(error) if error == EARLIER_ADMISSION => {
                let stale = self.agents().ok().and_then(|Agents { log, .. }| {
                    linked::record(log, id)
                        .or_else(|| linked::from_before_spaces(log, &desk.subject.key).pop())
                });
                if let Some(stale) = stale {
                    self.end_stale_link(&stale);
                }
            }
            Ok(_) => {
                // A channel agreed before this desk was in the list
                // carries none of it: its next prelude says so.
                if links.is_open(id) && links.members_root(id).as_deref() != Some(members.root()) {
                    links.reopen(id);
                }
                self.dial(id.clone());
            }
            Err(error) => {
                eprintln!("[link] {id} is in this Space and could not be linked with: {error}");
            }
        }
    }

    /// This desk's own key was removed: it leaves the Space on the spot,
    /// with its teammates and history. Every link went first, as leaving
    /// asks.
    fn leave_removed(&self) -> Result<(), String> {
        let log = &self.agents()?.log;
        let Some(space) = crate::spaces::stored(log)? else {
            return Ok(());
        };
        match crate::spaces::leave(log, &space.id) {
            // This desk's own leave, running beside this, got there first.
            Err(_) if crate::spaces::stored(log)?.is_none() => Ok(()),
            left => left,
        }
    }

    /// Live state of a member desk for `SpaceMembers.desks[].state`.
    pub(crate) fn member_state(&self, member: &Member) -> SpaceDeskState {
        let (Ok(links), Ok(agents)) = (self.link_registry(), self.agents()) else {
            return SpaceDeskState::Offline;
        };
        let id = &member.subject.id;
        let linked = linked::record(&agents.log, id)
            .is_some_and(|record| record.key.as_ref() == Some(&member.subject.key));
        match links.state(id).0 {
            linked::DeskLinkState::Connected if linked => SpaceDeskState::InSpace,
            linked::DeskLinkState::Outdated if linked => SpaceDeskState::NeedsUpdate,
            _ => SpaceDeskState::Offline,
        }
    }

    /// Addresses this desk currently knows for a member: its own
    /// authenticated statement first, then hints from other members. Never
    /// loopback or link-local: each is held to what a dial back may go to.
    pub(crate) fn member_reach(&self, key: &str) -> Vec<String> {
        let Ok(agents) = self.agents() else {
            return Vec::new();
        };
        let record = linked::records(&agents.log)
            .into_iter()
            .find(|record| record.key.as_deref() == Some(key));
        let loopback = self.loopback_here();
        let mut known = Vec::new();
        if let Some(record) = &record {
            let said = self.endpoints_of(record).or_else(|| {
                let desk = self.pairing_of(record)?;
                let paired = LinkReach {
                    url: Some(desk.url),
                    public: desk.public,
                    relay: desk.relay,
                };
                client::invitation_at(paired, &record.desk_id, loopback)
            });
            known.extend(said.map(addresses).unwrap_or_default());
        }
        let desk_id = record
            .map(|record| record.desk_id)
            .or_else(|| Some(self.member(key)?.subject.id));
        let hinted = desk_id.and_then(|id| {
            let hint = self.link_registry().ok()?.hint(&id)?;
            client::dial_back_at(hint, &id, loopback)
        });
        for address in hinted.map(addresses).unwrap_or_default() {
            if !known.contains(&address) {
                known.push(address);
            }
        }
        if let Some(route) = self.member_route(key) {
            known.retain(|raw| client::relay_desk_id(raw).is_none());
            if let Some(url) = route
                && !known.contains(&url)
            {
                known.push(url);
            }
        }
        known
    }

    /// The frames that carry this desk's list to the desk of this channel,
    /// when there is something it has not been sent: nothing unless both
    /// said the same root in this channel's prelude, that desk said it
    /// takes lists, and this desk's list holds both as members now.
    pub(super) fn members_to_send(
        &self,
        desk_id: &str,
        key: &str,
        root: Option<&str>,
        sent: &mut Option<(String, MemberReach)>,
    ) -> Vec<Value> {
        let (Some(root), Ok(links)) = (root, self.link_registry()) else {
            return Vec::new();
        };
        if links.takes(desk_id, linked::MEMBERS) != Some(true) {
            return Vec::new();
        }
        let Some((_, members, me)) = self.membership() else {
            return Vec::new();
        };
        let is_member = |key: &str| members.desks.iter().any(|desk| desk.subject.key == key);
        if members.root() != root || !is_member(key) {
            return Vec::new();
        }
        let Some(digest) = self.members_digest() else {
            return Vec::new();
        };
        let reach: MemberReach = members
            .desks
            .iter()
            .map(|desk| &desk.subject.key)
            .filter(|member| **member != me && *member != key)
            .filter_map(|member| {
                let known = self.member_reach(member);
                (!known.is_empty()).then(|| (member.clone(), known))
            })
            .collect();
        let home = if links.takes(desk_id, linked::SPACE_HOME) == Some(true) {
            self.advertise_home(&members)
        } else {
            None
        };
        let snapshot = if links.takes(desk_id, linked::SPACE_SNAPSHOT) == Some(true) {
            self.current_snapshot()
        } else {
            None
        };
        let snap_id = snapshot.as_ref().and_then(list::snapshot_id);
        let stamp = format!(
            "{digest}:{}:{}",
            if home.is_some() { "moved" } else { "" },
            snap_id.as_deref().unwrap_or("")
        );
        let now = (stamp, reach);
        if sent.as_ref() == Some(&now) {
            return Vec::new();
        }
        let mut frames: Vec<Value> = in_frames(members.records())
            .into_iter()
            .map(|records| json!({"records": records}))
            .collect();
        if frames.is_empty() && snapshot.is_some() {
            frames.push(json!({"records": []}));
        }
        if !now.1.is_empty()
            && let Some(last) = frames.last_mut()
        {
            last["reach"] = json!(now.1);
        }
        if let Some(proof) = home
            && let Some(last) = frames.last_mut()
        {
            last["home"] = proof;
        }
        if let Some(snap) = snapshot {
            // On a live v2 link, do not queue a signed Off behind a large
            // legacy replay. The ordinary last copy still lets a receiver
            // that needed the signer's admission verify it after merging.
            // Both go through the same authority, revision and rate checks.
            if !snap.comms && sent.is_some() && frames.len() > 1 {
                frames.insert(0, json!({"records": [], "snapshot": snap}));
            }
            if let Some(last) = frames.last_mut() {
                last["snapshot"] = json!(snap);
            }
        }
        *sent = Some(now);
        frames
    }

    /// A linked desk sent member records (and optionally a signed
    /// `SpaceSnapshot` v2). They are added to this desk's list only from a
    /// desk that list holds as a member now, over a channel both said that
    /// list's root in, and no faster than [`MERGES_A_MINUTE`]. Anything else
    /// is dropped, counted, and answered as if it were taken.
    #[expect(
        clippy::too_many_arguments,
        reason = "carries optional v2 snapshot alongside existing federation.members payload"
    )]
    pub(super) fn members_heard(
        self: &Arc<Self>,
        key: &str,
        root: Option<&str>,
        records: Vec<SpaceMemberRecord>,
        reach: Option<MemberReach>,
        snapshot: Option<SpaceSnapshot>,
        proof: Option<&Value>,
        heard: &mut VecDeque<tokio::time::Instant>,
    ) {
        let Ok(links) = self.link_registry() else {
            return;
        };
        let offered = records.len().max(1);
        let now = tokio::time::Instant::now();
        while heard
            .front()
            .is_some_and(|at| now.duration_since(*at) >= Duration::from_mins(1))
        {
            heard.pop_front();
        }
        let from_a_member = root.is_some()
            && heard.len() < MERGES_A_MINUTE
            && records.len() <= RECORDS_MOST
            && (!records.is_empty() || snapshot.is_some())
            && self.membership().is_some_and(|(_, members, _)| {
                Some(members.root()) == root
                    && members.desks.iter().any(|desk| desk.subject.key == key)
            });
        if !from_a_member {
            links.members_dropped(offered);
            return;
        }
        heard.push_back(now);
        let mut change = if records.is_empty() {
            Change::default()
        } else {
            let Ok(change) = self.merge_members(records) else {
                links.members_dropped(offered);
                return;
            };
            change
        };
        if let Some(snap) = snapshot
            && self.accept_peer_snapshot(&snap).unwrap_or(false)
        {
            change.settings = true;
            change.stored = true;
        }
        links.members_dropped(change.dropped);
        if let Some(proof) = proof {
            self.accept_home_proof(proof);
        }
        // Before the new desks are linked with, so each has somewhere to
        // be dialled from the start.
        self.take_hints(reach);
        self.members_changed(&change);
        self.notify_owner_devices(&change);
    }

    /// Tells the person's phones that the Space changed by another desk's
    /// hand: someone was added or removed, and no record of it was signed
    /// here. It goes through the room's own notifications, so it is quiet
    /// while the person is at this desk, where the Desks list shows the
    /// same from the list's history (`spaces.members`), and it names no
    /// teammate.
    fn notify_owner_devices(&self, change: &Change) {
        let added: Vec<&str> = change
            .desks
            .iter()
            .chain(&change.devices)
            .map(|member| member.subject.name.as_deref().unwrap_or("A desk"))
            .collect();
        if change.removed_self || (added.is_empty() && change.removed.is_empty()) {
            return;
        }
        let mut said = Vec::new();
        if !added.is_empty() {
            said.push(format!("{} joined.", added.join(", ")));
        }
        match change.removed.len() {
            0 => {}
            1 => said.push("One member was removed.".into()),
            count => said.push(format!("{count} members were removed.")),
        }
        let space = self
            .agents()
            .ok()
            .and_then(|agents| crate::spaces::current(&agents.log))
            .map_or_else(|| "Space".to_string(), |space| space.name);
        if let Ok(agents) = self.agents() {
            agents.room.desk_notice(&space, &said.join(" "));
        }
    }

    /// Keeps where a member said other members are, each held to what a
    /// dial back may go to, under the desk id its own admission names. A
    /// link waiting with nowhere to dial, or between dials, looks again.
    fn take_hints(&self, reach: Option<MemberReach>) {
        let (Some(reach), Ok(links), Some((_, members, me))) =
            (reach, self.link_registry(), self.membership())
        else {
            return;
        };
        for (key, said) in reach.into_iter().take(list::DESKS_MAX) {
            let Some(desk) = members
                .desks
                .iter()
                .find(|desk| desk.subject.key == key && key != me)
            else {
                continue;
            };
            let id = &desk.subject.id;
            if !linked::valid_desk_id(id) {
                continue;
            }
            let hint = client::dial_back_at(reach_from(said), id, self.loopback_here());
            if links.set_hint(id, hint) && !links.is_open(id) {
                links.touch(id);
                super::super::backoff::reached(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standing(root: Option<&str>, member: bool, kind: SpaceMemberKind) -> Standing {
        Standing {
            root: root.map(Into::into),
            member,
            kind,
            pairing: true,
            window: None,
            confirmed: false,
            window_proof: None,
        }
    }

    /// A list too long for one frame is merged a frame at a time, and a
    /// setting is judged by the removals held when it arrives: a removed
    /// desk's kept change that came before its removal would give way to a
    /// later one of that desk's, so every setting comes after all the rest.
    #[test]
    fn a_long_list_sends_its_settings_after_every_removal() {
        let record = |record_type: &str, index: usize, pad: usize| -> SpaceMemberRecord {
            serde_json::from_value(json!({
                "v": 1, "space": "home", "type": record_type, "signer": "studio",
                "subject": {"id": format!("{record_type}-{index}"), "key": ""},
                "seq": index, "ts": 1, "sig": "", "ext": {"pad": "x".repeat(pad)},
            }))
            .unwrap()
        };
        let mut records = vec![record("setting", 0, 0), record("setting", 1, 0)];
        records.extend((0..60).map(|index| record("remove", index, 7_000)));
        records.push(record("setting", 2, 0));
        let frames = in_frames(records);
        assert!(frames.len() > 1, "the list spans frames");
        let settings: Vec<bool> = frames
            .concat()
            .iter()
            .map(|record| record.record_type == SpaceMemberType::Setting)
            .collect();
        assert_eq!(settings.len(), 63);
        assert!(settings.is_sorted(), "{settings:?}");
    }

    #[test]
    fn only_a_desktop_adds_a_desk_and_only_through_a_link_both_people_just_made() {
        use SpaceMemberKind::{Desktop, Server};
        let studio = standing(Some("r"), true, Desktop);
        let fresh_server = standing(None, false, Server);
        let fresh_desktop = standing(None, false, Desktop);
        let server_in = standing(Some("r"), true, Server);
        assert_eq!(role(&studio, &fresh_server, false, false), Role::Admit);
        assert_eq!(role(&fresh_server, &studio, true, false), Role::Join);
        // A server in the list adds nobody, and two servers found nothing.
        assert_eq!(role(&server_in, &fresh_desktop, true, false), Role::Neither);
        assert_eq!(
            role(&fresh_server, &fresh_server, true, false),
            Role::Neither
        );
        // Where neither has a list one desktop founds it, the same one on both.
        assert_eq!(
            role(&fresh_desktop, &fresh_desktop, true, false),
            Role::Admit
        );
        assert_eq!(
            role(&fresh_desktop, &fresh_desktop, false, false),
            Role::Join
        );
        assert_eq!(
            role(&fresh_desktop, &fresh_server, false, false),
            Role::Admit
        );
        // Two members have nobody to add; two roots are two Spaces.
        assert_eq!(role(&studio, &server_in, true, false), Role::Neither);
        let other = standing(Some("q"), true, Desktop);
        assert_eq!(role(&studio, &other, true, false), Role::Conflict);
        // A link that is bound already on either desk adds nobody unless backed
        // by an owner pairing (`auto_promote`).
        let bound = Standing {
            pairing: false,
            ..standing(Some("r"), true, Desktop)
        };
        assert_eq!(role(&bound, &fresh_server, true, false), Role::Neither);
        assert_eq!(role(&fresh_server, &bound, true, false), Role::Neither);
        assert_eq!(role(&bound, &fresh_server, true, true), Role::Admit);
        let bound_fresh = Standing {
            pairing: false,
            ..standing(None, false, Desktop)
        };
        let bound_server = Standing {
            pairing: false,
            ..standing(None, false, Server)
        };
        assert_eq!(role(&bound_fresh, &bound_server, false, true), Role::Admit);
        assert_eq!(role(&bound_server, &bound_fresh, true, true), Role::Join);
    }

    #[test]
    fn what_a_member_says_of_another_becomes_at_most_one_address_of_each_kind() {
        let reach = reach_from(vec![
            "https://203.0.113.7:4455".into(),
            "https://desk.example/base".into(),
            "https://203.0.113.8:4455".into(),
            "https://later.example".into(),
            "https://fifth.example".into(),
        ]);
        assert_eq!(reach.url.as_deref(), Some("https://203.0.113.7:4455"));
        assert_eq!(reach.public.as_deref(), Some("https://desk.example/base"));
        assert_eq!(reach.relay, None);
    }

    #[tokio::test]
    async fn desktop_owner_proof_rejects_untyped_grants_bad_proofs_and_cancelled_commit() {
        let store_a = Arc::new(crate::credentials::MemoryStore::default());
        let store_b = Arc::new(crate::credentials::MemoryStore::default());
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let desk_a =
            Arc::new(crate::desk::Desk::open_with_store(dir_a.path(), store_a.clone()).unwrap());
        let desk_b =
            Arc::new(crate::desk::Desk::open_with_store(dir_b.path(), store_b.clone()).unwrap());
        let log_a = desk_a.log.clone();
        let log_b = desk_b.log.clone();
        let agents_a = crate::wire::Agents {
            log: log_a.clone(),
            room: desk_a.clone(),
            parts: desk_a.parts(),
        };
        let agents_b = crate::wire::Agents {
            log: log_b.clone(),
            room: desk_b.clone(),
            parts: desk_b.parts(),
        };
        let host = Remote::open_with_store(dir_a.path(), agents_a, store_a).unwrap();
        let peer = Remote::open_with_store(dir_b.path(), agents_b, store_b.clone()).unwrap();
        let space = crate::spaces::ensure(&log_a).unwrap();
        crate::spaces::join(&log_b, &space).unwrap();
        let host_id = host.status_desktop_id();
        let peer_id = peer.status_desktop_id();
        let host_key = host.desk_noise_key().unwrap();
        let peer_key = peer.desk_noise_key().unwrap();

        // Create a window X25519 identity on peer paired with host.
        let (window_priv, window_pub_raw) = sealed::keypair().unwrap();
        let window_pub = URL_SAFE_NO_PAD.encode(window_pub_raw);
        let identity = json!({
            "private": window_priv,
            "desk": client::decode_key(&host_key).unwrap(),
        });
        store_b
            .set(
                &format!("remote-client-{}", crate::remote::hash(&host_key)),
                &serde_json::to_vec(&identity).unwrap(),
            )
            .unwrap();
        let paired = vec![client::PairedDesk {
            desk_id: host_id.clone(),
            name: "Host".into(),
            url: "https://host.example".into(),
            desk_key: host_key.clone(),
            relay: None,
            public: None,
            relay_declined: false,
        }];
        fs::write(
            dir_b.path().join("desks.json"),
            serde_json::to_vec(&paired).unwrap(),
        )
        .unwrap();

        let (got_window, proof) = Client::new(store_b)
            .window_promote_proof(&host_key, &space.id, &peer_key, &peer_id, &host_id)
            .unwrap();
        assert_eq!(got_window, window_pub);

        // Untyped legacy owner grant (`kind: None`) MUST NOT verify.
        lock(&host.state).saved.grants.push(Grant {
            device: RemoteDevice {
                id: "g-legacy".into(),
                name: "Legacy".into(),
                paired_at: 1,
                role: DeviceRole::Owner,
                kind: None,
                public_key: Some(window_pub.clone()),
                current: None,
            },
            push: None,
            space_phone_root: None,
            member: None,
            work_proof: None,
            joins_space: None,
        });
        assert!(!host.verify_desktop_owner_proof(
            &peer_id,
            &peer_key,
            &space.id,
            Some(&window_pub),
            Some(&proof),
        ));

        // Typed `PairKind::Desktop` owner grant verifies only with the matching proof.
        lock(&host.state).saved.grants[0].device.kind = Some(PairKind::Desktop);
        assert!(host.verify_desktop_owner_proof(
            &peer_id,
            &peer_key,
            &space.id,
            Some(&window_pub),
            Some(&proof),
        ));
        assert!(!host.verify_desktop_owner_proof(
            &peer_id,
            &peer_key,
            &space.id,
            Some(&window_pub),
            Some(&"0".repeat(proof.len())),
        ));
        assert!(!host.verify_desktop_owner_proof(
            &peer_id,
            &peer_key,
            "other-space",
            Some(&window_pub),
            Some(&proof),
        ));

        // Cancelled token or removed peer fails commit recheck in `admit_joiner`.
        linked::save(
            &log_a,
            &Record {
                desk_id: peer_id.clone(),
                name: "Peer".into(),
                dials: false,
                key: Some(peer_key.clone()),
                space: Some(linked::SpaceBinding::Bound {
                    id: space.id.clone(),
                    key: peer_key.clone(),
                }),
                endpoints: None,
                teammates: Vec::new(),
                called: None,
                whole: false,
                unconfirmed: None,
                found: false,
                found_claim: None,
                admission: None,
            },
        )
        .unwrap();
        let asked = Join {
            subject: peer.member_subject().unwrap(),
            proof: peer.join_proof(&space.id, &host_key).unwrap(),
        };
        let proof_arg = (Some(window_pub.clone()), Some(proof.clone()), true);
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(
            host.admit_joiner(
                Join {
                    subject: asked.subject.clone(),
                    proof: asked.proof.clone(),
                },
                &peer_id,
                &peer_key,
                &space,
                false,
                &cancelled,
                Some(&proof_arg),
            )
            .is_err()
        );
        // Active link with bad proof fails.
        let bad_arg = (Some(window_pub), Some("f".repeat(proof.len())), true);
        assert!(
            host.admit_joiner(
                Join {
                    subject: asked.subject.clone(),
                    proof: asked.proof.clone(),
                },
                &peer_id,
                &peer_key,
                &space,
                false,
                &CancellationToken::new(),
                Some(&bad_arg),
            )
            .is_err()
        );
        // Removed peer fails commit recheck.
        host.found_members().unwrap();
        host.admit_member(asked.subject.clone()).unwrap();
        host.remove_member(&peer_key, false).unwrap();
        assert!(
            host.admit_joiner(
                asked,
                &peer_id,
                &peer_key,
                &space,
                false,
                &CancellationToken::new(),
                Some(&proof_arg),
            )
            .is_err()
        );
    }

    async fn channel_pair() -> (
        Channel<tokio::io::DuplexStream>,
        Channel<tokio::io::DuplexStream>,
    ) {
        use tokio_tungstenite::WebSocketStream;
        use tokio_tungstenite::tungstenite::protocol::Role;
        let (a_priv, a_pub) = sealed::keypair().unwrap();
        let (b_priv, _b_pub) = sealed::keypair().unwrap();
        let mut init = sealed::initiator(&b_priv, &a_pub).unwrap();
        let mut resp = sealed::responder(&a_priv).unwrap();
        let mut buf1 = [0u8; 256];
        let n1 = init.write_message(&[], &mut buf1).unwrap();
        let mut out1 = [0u8; 256];
        resp.read_message(&buf1[..n1], &mut out1).unwrap();
        let mut buf2 = [0u8; 256];
        let n2 = resp.write_message(&[], &mut buf2).unwrap();
        let mut out2 = [0u8; 256];
        init.read_message(&buf2[..n2], &mut out2).unwrap();
        let (s1, s2) = tokio::io::duplex(64 * 1024);
        let client = Channel::new(
            WebSocketStream::from_raw_socket(s1, Role::Client, None).await,
            init.into_transport_mode().unwrap(),
        );
        let server = Channel::new(
            WebSocketStream::from_raw_socket(s2, Role::Server, None).await,
            resp.into_transport_mode().unwrap(),
        );
        (client, server)
    }

    #[tokio::test]
    async fn join_over_refuses_commit_when_unlinked_cancelled_or_revoked_mid_flight() {
        let store_a = Arc::new(crate::credentials::MemoryStore::default());
        let store_b = Arc::new(crate::credentials::MemoryStore::default());
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let desk_a =
            Arc::new(crate::desk::Desk::open_with_store(dir_a.path(), store_a.clone()).unwrap());
        let desk_b =
            Arc::new(crate::desk::Desk::open_with_store(dir_b.path(), store_b.clone()).unwrap());
        let host = Arc::new(
            Remote::open_with_store(
                dir_a.path(),
                crate::wire::Agents {
                    log: desk_a.log.clone(),
                    room: desk_a.clone(),
                    parts: desk_a.parts(),
                },
                store_a,
            )
            .unwrap(),
        );
        let peer = Arc::new(
            Remote::open_with_store(
                dir_b.path(),
                crate::wire::Agents {
                    log: desk_b.log.clone(),
                    room: desk_b.clone(),
                    parts: desk_b.parts(),
                },
                store_b.clone(),
            )
            .unwrap(),
        );
        let space = crate::spaces::ensure(&desk_a.log).unwrap();
        crate::spaces::join(&desk_b.log, &space).unwrap();
        let host_id = host.status_desktop_id();
        let peer_id = peer.status_desktop_id();
        let host_key = host.desk_noise_key().unwrap();
        let peer_key = peer.desk_noise_key().unwrap();

        let (window_priv, window_pub_raw) = sealed::keypair().unwrap();
        let window_pub = URL_SAFE_NO_PAD.encode(window_pub_raw);
        store_b
            .set(
                &format!("remote-client-{}", crate::remote::hash(&host_key)),
                &serde_json::to_vec(&json!({
                    "private": window_priv,
                    "desk": client::decode_key(&host_key).unwrap(),
                }))
                .unwrap(),
            )
            .unwrap();
        fs::write(
            dir_b.path().join("desks.json"),
            serde_json::to_vec(&vec![client::PairedDesk {
                desk_id: host_id.clone(),
                name: "Host".into(),
                url: "https://host.example".into(),
                desk_key: host_key.clone(),
                relay: None,
                public: None,
                relay_declined: false,
            }])
            .unwrap(),
        )
        .unwrap();
        lock(&peer.state).saved.grants.push(Grant {
            device: RemoteDevice {
                id: "g-owner".into(),
                name: "Host Window".into(),
                paired_at: 1,
                role: DeviceRole::Owner,
                kind: Some(PairKind::Desktop),
                public_key: Some(window_pub.clone()),
                current: None,
            },
            push: None,
            space_phone_root: None,
            member: None,
            work_proof: None,
            joins_space: None,
        });
        linked::save(
            &desk_b.log,
            &Record {
                desk_id: host_id.clone(),
                name: "Host".into(),
                dials: false,
                key: Some(host_key.clone()),
                space: Some(linked::SpaceBinding::Bound {
                    id: space.id.clone(),
                    key: host_key.clone(),
                }),
                endpoints: None,
                teammates: Vec::new(),
                called: None,
                whole: false,
                unconfirmed: None,
                found: false,
                found_claim: None,
                admission: None,
            },
        )
        .unwrap();

        let members = host.found_members().unwrap();
        host.admit_member(peer.member_subject().unwrap()).unwrap();
        let snap = host.ensure_snapshot().unwrap().unwrap();
        let records = host.list().unwrap().records();
        let root = members.root().to_string();

        let (mut client_ch, mut server_ch) = channel_pair().await;
        let ended = CancellationToken::new();
        let proof_arg = (Some(window_pub), None, false);
        let join_task = tokio::spawn({
            let peer = peer.clone();
            let host_id = host_id.clone();
            let host_key = host_key.clone();
            let space = space.clone();
            let ended = ended.clone();
            async move {
                peer.join_over(
                    &mut client_ch,
                    &host_id,
                    &host_key,
                    &space,
                    false,
                    &ended,
                    Some(&proof_arg),
                    None,
                    None,
                )
                .await
            }
        });

        let asked = read(&mut server_ch, FRAME_MAX).await.unwrap();
        assert!(asked.get("join").is_some());
        // Race: unlink, cancel, and revoke owner grant while `admitted` is pending.
        linked::remove(&desk_b.log, &host_id).unwrap();
        lock(&peer.state).saved.grants.clear();
        ended.cancel();
        send(
            &mut server_ch,
            json!({"admitted": {"root": root, "records": records, "more": false, "snapshot": snap}}),
        )
        .await
        .unwrap();

        let err = join_task.await.unwrap().unwrap_err();
        assert_eq!(err, linked::RELINK);
        assert!(linked::record(&desk_b.log, &host_id).is_none());
        let events = desk_b.log.load(&crate::log::StreamId::Room);
        assert!(
            !events.iter().any(|e| matches!(
                e["kind"].as_str(),
                Some(list::ROOT_KIND | list::KIND | list::SNAPSHOT_KIND)
            )),
            "failed join_over must write no root, member, or snapshot: {events:?}"
        );
        // Clean join_checked with an invalid snapshot still commits v1 without the bad snapshot.
        linked::save(
            &desk_b.log,
            &Record {
                desk_id: host_id.clone(),
                name: "Host".into(),
                dials: false,
                key: Some(host_key.clone()),
                space: Some(linked::SpaceBinding::Bound {
                    id: space.id,
                    key: host_key.clone(),
                }),
                endpoints: None,
                teammates: Vec::new(),
                called: None,
                whole: false,
                unconfirmed: None,
                found: false,
                found_claim: None,
                admission: None,
            },
        )
        .unwrap();
        let mut forged_snap = snap.clone();
        forged_snap.comms = false;
        let (_change, snap_ok) = peer
            .join_members_checked(
                &root,
                host.list().unwrap().records(),
                Some(&forged_snap),
                || Ok(()),
            )
            .unwrap();
        assert!(!snap_ok);
        assert!(peer.list().unwrap().trusts(&peer_key).is_some());
        assert_eq!(
            peer.list().unwrap().trusts(&peer_key).unwrap().subject.id,
            peer_id
        );
        assert!(peer.current_snapshot().is_none());
    }

    #[tokio::test]
    async fn auto_promote_never_emits_after_and_admit_checked_serializes_with_unlink() {
        let store_a = Arc::new(crate::credentials::MemoryStore::default());
        let store_b = Arc::new(crate::credentials::MemoryStore::default());
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let desk_a =
            Arc::new(crate::desk::Desk::open_with_store(dir_a.path(), store_a.clone()).unwrap());
        let desk_b =
            Arc::new(crate::desk::Desk::open_with_store(dir_b.path(), store_b.clone()).unwrap());
        let host = Remote::open_with_store(
            dir_a.path(),
            crate::wire::Agents {
                log: desk_a.log.clone(),
                room: desk_a.clone(),
                parts: desk_a.parts(),
            },
            store_a,
        )
        .unwrap();
        let peer = Remote::open_with_store(
            dir_b.path(),
            crate::wire::Agents {
                log: desk_b.log.clone(),
                room: desk_b.clone(),
                parts: desk_b.parts(),
            },
            store_b,
        )
        .unwrap();
        let space = crate::spaces::ensure(&desk_a.log).unwrap();
        crate::spaces::join(&desk_b.log, &space).unwrap();
        let peer_id = peer.status_desktop_id();
        let peer_key = peer.desk_noise_key().unwrap();
        let host_key = host.desk_noise_key().unwrap();
        host.found_members().unwrap();
        host.admit_member(peer.member_subject().unwrap()).unwrap();
        host.remove_member(&peer_key, false).unwrap();
        let members = host.list().unwrap();
        assert_ne!(members.removals_of(&peer_key), [] as [String; 0]);

        // Automatic promotion (`allow_readmission = false`) must never generate `ext.after`.
        let err = host
            .sign_member_in(
                &space.id,
                &members,
                SpaceMemberType::Desk,
                peer.member_subject().unwrap(),
                serde_json::Map::new(),
                false,
            )
            .unwrap_err();
        assert_eq!(err, "That desk was removed from this Space.");

        // Confirm `admit_checked` holds `linked::RECORDS` across `prepare`, blocking concurrent unlink.
        linked::save(
            &desk_a.log,
            &Record {
                desk_id: peer_id.clone(),
                name: "Peer".into(),
                dials: false,
                key: Some(peer_key.clone()),
                space: Some(linked::SpaceBinding::Bound {
                    id: space.id,
                    key: peer_key.clone(),
                }),
                endpoints: None,
                teammates: Vec::new(),
                called: None,
                whole: false,
                unconfirmed: None,
                found: false,
                found_claim: None,
                admission: None,
            },
        )
        .unwrap();
        let records_before = members.records();
        let snap_before = host.current_snapshot();
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let finished_unlink = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let log_unlink = desk_a.log.clone();
        let peer_id_unlink = peer_id;
        let entered_t = entered.clone();
        let finished_t = finished_unlink.clone();
        let res = list::admit_checked(
            &list::hold_admission(&desk_a.log),
            &host_key,
            &verify,
            |before| {
                entered_t.store(true, std::sync::atomic::Ordering::SeqCst);
                let handle = std::thread::spawn(move || {
                    linked::remove(&log_unlink, &peer_id_unlink).unwrap();
                    finished_t.store(true, std::sync::atomic::Ordering::SeqCst);
                });
                tx.send(handle).unwrap();
                std::thread::sleep(Duration::from_millis(40));
                assert!(
                    !finished_unlink.load(std::sync::atomic::Ordering::SeqCst),
                    "linked::remove must wait for admit_checked"
                );
                assert!(before.removed.iter().any(|r| r == &peer_key));
                Err("That desk was removed from this Space.".into())
            },
        );
        assert!(entered.load(std::sync::atomic::Ordering::SeqCst));
        assert!(res.is_err());
        rx.recv().unwrap().join().unwrap();
        assert!(finished_unlink.load(std::sync::atomic::Ordering::SeqCst));
        assert!(host.list().unwrap().trusts(&peer_key).is_none());
        assert_eq!(host.list().unwrap().records(), records_before);
        assert_eq!(host.current_snapshot(), snap_before);
    }

    struct AutoPromotePair {
        _dir_a: tempfile::TempDir,
        _dir_b: tempfile::TempDir,
        desk_a: Arc<crate::desk::Desk>,
        desk_b: Arc<crate::desk::Desk>,
        host: Arc<Remote>,
        peer: Arc<Remote>,
        space: Space,
        host_id: String,
        peer_id: String,
        host_key: String,
        peer_key: String,
        window_pub: String,
        proof: String,
    }

    fn setup_auto_promote_pair(owner_on_host: bool) -> AutoPromotePair {
        let store_a = Arc::new(crate::credentials::MemoryStore::default());
        let store_b = Arc::new(crate::credentials::MemoryStore::default());
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let desk_a =
            Arc::new(crate::desk::Desk::open_with_store(dir_a.path(), store_a.clone()).unwrap());
        let desk_b =
            Arc::new(crate::desk::Desk::open_with_store(dir_b.path(), store_b.clone()).unwrap());
        let host = Remote::open_with_store(
            dir_a.path(),
            crate::wire::Agents {
                log: desk_a.log.clone(),
                room: desk_a.clone(),
                parts: desk_a.parts(),
            },
            store_a.clone(),
        )
        .unwrap();
        let peer = Remote::open_with_store(
            dir_b.path(),
            crate::wire::Agents {
                log: desk_b.log.clone(),
                room: desk_b.clone(),
                parts: desk_b.parts(),
            },
            store_b.clone(),
        )
        .unwrap();
        let space = crate::spaces::ensure(&desk_a.log).unwrap();
        crate::spaces::join(&desk_b.log, &space).unwrap();
        let host_id = host.status_desktop_id();
        let peer_id = peer.status_desktop_id();
        let host_key = host.desk_noise_key().unwrap();
        let peer_key = peer.desk_noise_key().unwrap();

        let (window_priv, window_pub_raw) = sealed::keypair().unwrap();
        let window_pub = URL_SAFE_NO_PAD.encode(window_pub_raw);
        let (grantor_store, grantor_dir, grantee, target_id, target_key, self_id, self_key) =
            if owner_on_host {
                (
                    store_b,
                    dir_b.path(),
                    &host,
                    &host_id,
                    &host_key,
                    &peer_id,
                    &peer_key,
                )
            } else {
                (
                    store_a,
                    dir_a.path(),
                    &peer,
                    &peer_id,
                    &peer_key,
                    &host_id,
                    &host_key,
                )
            };
        grantor_store
            .set(
                &format!("remote-client-{}", crate::remote::hash(target_key)),
                &serde_json::to_vec(&json!({
                    "private": window_priv,
                    "desk": client::decode_key(target_key).unwrap(),
                }))
                .unwrap(),
            )
            .unwrap();
        fs::write(
            grantor_dir.join("desks.json"),
            serde_json::to_vec(&vec![client::PairedDesk {
                desk_id: target_id.clone(),
                name: "Target".into(),
                url: "https://target.example".into(),
                desk_key: target_key.clone(),
                relay: None,
                public: None,
                relay_declined: false,
            }])
            .unwrap(),
        )
        .unwrap();
        let (got_window, proof) = Client::new(grantor_store)
            .window_promote_proof(target_key, &space.id, self_key, self_id, target_id)
            .unwrap();
        assert_eq!(got_window, window_pub);
        lock(&grantee.state).saved.grants.push(Grant {
            device: RemoteDevice {
                id: "g-owner".into(),
                name: "Window".into(),
                paired_at: 1,
                role: DeviceRole::Owner,
                kind: Some(PairKind::Desktop),
                public_key: Some(window_pub.clone()),
                current: None,
            },
            push: None,
            space_phone_root: None,
            member: None,
            work_proof: None,
            joins_space: None,
        });
        assert!(grantee.verify_desktop_owner_proof(
            self_id,
            self_key,
            &space.id,
            Some(&window_pub),
            Some(&proof),
        ));
        AutoPromotePair {
            _dir_a: dir_a,
            _dir_b: dir_b,
            desk_a,
            desk_b,
            host,
            peer,
            space,
            host_id,
            peer_id,
            host_key,
            peer_key,
            window_pub,
            proof,
        }
    }

    fn save_bound_link(log: &crate::log::Log, desk_id: &str, key: &str, space_id: &str) {
        linked::save(
            log,
            &Record {
                desk_id: desk_id.into(),
                name: "Peer".into(),
                dials: false,
                key: Some(key.into()),
                space: Some(linked::SpaceBinding::Bound {
                    id: space_id.into(),
                    key: key.into(),
                }),
                endpoints: None,
                teammates: Vec::new(),
                called: None,
                whole: false,
                unconfirmed: None,
                found: false,
                found_claim: None,
                admission: None,
            },
        )
        .unwrap();
    }

    /// The other desk hangs up the moment this one has joined, and its
    /// person here revokes the pairing it asked over some time later: that
    /// still ends its place, as it does after a join that ran to its end.
    #[tokio::test]
    async fn a_desk_that_hangs_up_as_this_one_joins_is_still_held_to_its_pairing() {
        let p = setup_auto_promote_pair(false);
        // As the update from 0.52 left it: alone in a Space of its own.
        let from = Space {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Peer".into(),
        };
        p.desk_b
            .log
            .append(
                &crate::log::StreamId::Room,
                &json!({"id": "desk_space", "kind": "desk_space", "space": from, "source": "upgrade", "ts": 1}),
            )
            .unwrap();
        save_bound_link(&p.desk_b.log, &p.host_id, &p.host_key, &p.space.id);
        linked::update(&p.desk_b.log, &p.host_id, |record| {
            record.space = Some(linked::SpaceBinding::Moving {
                from: Some(from.id.clone()),
                into: p.space.id.clone(),
                window: p.window_pub.clone(),
                asked: crate::remote::now(),
            });
            true
        })
        .unwrap();
        let ended = CancellationToken::new();
        p.peer
            .move_over(
                &p.host_id,
                &p.host_key,
                &p.window_pub,
                Some(&p.space),
                &ended,
            )
            .unwrap();
        assert_eq!(
            crate::spaces::setup(&p.desk_b.log, None, None).unwrap()["upgraded"],
            true
        );
        let members = p.host.found_members().unwrap();
        p.host
            .admit_member(p.peer.member_subject().unwrap())
            .unwrap();
        let records = p.host.list().unwrap().records();
        let snap = p.host.ensure_snapshot().unwrap().unwrap();

        let (mut client_ch, mut server_ch) = channel_pair().await;
        let hangs_up = async {
            read(&mut server_ch, FRAME_MAX).await.unwrap();
            let admitted = json!({"root": members.root(), "records": records, "more": false, "snapshot": snap});
            send(&mut server_ch, json!({"admitted": admitted}))
                .await
                .unwrap();
            drop(server_ch);
        };
        let joins = p.peer.join_over(
            &mut client_ch,
            &p.host_id,
            &p.host_key,
            &p.space,
            true,
            &ended,
            None,
            Some(&p.window_pub),
            None,
        );
        let (joined, ()) = tokio::join!(joins, hangs_up);
        assert!(joined.is_err(), "nobody was left to tell");
        assert!(p.peer.member(&p.host_key).is_some(), "and it joined");
        assert_eq!(
            crate::spaces::setup(&p.desk_b.log, None, None).unwrap()["upgraded"],
            false,
            "its person is not asked about a Space it already moved from"
        );

        p.peer.revoke("g-owner").unwrap();
        assert!(
            lock(&p.peer.state)
                .saved
                .space_phone_revoked
                .contains(&p.host_key)
        );
    }

    #[tokio::test]
    async fn join_over_refuses_commit_on_grant_revocation_only_mid_flight() {
        let p = setup_auto_promote_pair(false);
        save_bound_link(&p.desk_b.log, &p.host_id, &p.host_key, &p.space.id);
        let members = p.host.found_members().unwrap();
        p.host
            .admit_member(p.peer.member_subject().unwrap())
            .unwrap();
        let snap = p.host.ensure_snapshot().unwrap().unwrap();
        let records = p.host.list().unwrap().records();
        let root = members.root().to_string();

        let (mut client_ch, mut server_ch) = channel_pair().await;
        let ended = CancellationToken::new();
        let proof_arg = (Some(p.window_pub), Some(p.proof), true);
        let join_task = tokio::spawn({
            let peer = p.peer.clone();
            let host_id = p.host_id.clone();
            let host_key = p.host_key.clone();
            let space = p.space.clone();
            let ended = ended.clone();
            async move {
                peer.join_over(
                    &mut client_ch,
                    &host_id,
                    &host_key,
                    &space,
                    false,
                    &ended,
                    Some(&proof_arg),
                    None,
                    None,
                )
                .await
            }
        });

        let asked = read(&mut server_ch, FRAME_MAX).await.unwrap();
        assert!(asked.get("join").is_some());
        // Revoke ONLY the typed Desktop owner grant while `admitted` is pending.
        // Keep `ended` uncancelled and the `Bound` link record intact.
        p.peer.revoke("g-owner").unwrap();
        send(
            &mut server_ch,
            json!({"admitted": {"root": root, "records": records, "more": false, "snapshot": snap}}),
        )
        .await
        .unwrap();

        let err = join_task.await.unwrap().unwrap_err();
        assert_eq!(err, linked::RELINK);
        assert!(!ended.is_cancelled());
        assert!(
            linked::record(&p.desk_b.log, &p.host_id)
                .unwrap()
                .confirmed_in(Some(&p.space))
        );
        let events = p.desk_b.log.load(&crate::log::StreamId::Room);
        assert!(
            !events.iter().any(|e| matches!(
                e["kind"].as_str(),
                Some(list::ROOT_KIND | list::KIND | list::SNAPSHOT_KIND)
            )),
            "revoked-grant join_over must write no root, member, or snapshot: {events:?}"
        );
    }

    #[tokio::test]
    async fn admission_waiting_for_a_membership_writer_does_not_block_revocation() {
        let p = setup_auto_promote_pair(true);
        save_bound_link(&p.desk_a.log, &p.peer_id, &p.peer_key, &p.space.id);
        p.host.found_members().unwrap();
        let asked = Join {
            subject: p.peer.member_subject().unwrap(),
            proof: p.peer.join_proof(&p.space.id, &p.host_key).unwrap(),
        };
        let proof = (Some(p.window_pub), Some(p.proof), true);

        // Owner settings and Home need Remote.state while holding this writer.
        // Admission must not hold Remote.state while it waits for that writer.
        let writer = list::hold_updates();
        let (started, ready) = std::sync::mpsc::channel();
        let (result, admitted) = std::sync::mpsc::channel();
        let host = p.host.clone();
        let key = p.peer_key.clone();
        let admitting = std::thread::spawn(move || {
            started.send(()).unwrap();
            result
                .send(host.admit_joiner(
                    asked,
                    &p.peer_id,
                    &key,
                    &p.space,
                    false,
                    &CancellationToken::new(),
                    Some(&proof),
                ))
                .unwrap();
        });
        ready.recv().unwrap();
        assert!(matches!(
            admitted.recv_timeout(Duration::from_millis(100)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        let (result, revoked) = std::sync::mpsc::channel();
        let host = p.host.clone();
        let revoking = std::thread::spawn(move || {
            result.send(host.revoke("g-owner")).unwrap();
        });
        let outcome = revoked.recv_timeout(Duration::from_secs(5));
        drop(writer);
        outcome
            .expect("admission blocked Remote.state while waiting for the writer")
            .unwrap();
        revoking.join().unwrap();
        admitting.join().unwrap();
        assert_eq!(
            admitted.recv().unwrap().unwrap_err(),
            "That desktop owner proof is no longer valid."
        );
        assert!(p.host.list().unwrap().trusts(&p.peer_key).is_none());
    }

    #[tokio::test]
    async fn admit_joiner_and_revoke_serialize_with_independent_barriers() {
        for iter in 0..25 {
            let p = setup_auto_promote_pair(true);
            save_bound_link(&p.desk_a.log, &p.peer_id, &p.peer_key, &p.space.id);
            p.host.found_members().unwrap();
            let asked = Join {
                subject: p.peer.member_subject().unwrap(),
                proof: p.peer.join_proof(&p.space.id, &p.host_key).unwrap(),
            };
            let proof_arg = (Some(p.window_pub.clone()), Some(p.proof.clone()), true);
            let start = Arc::new(std::sync::Barrier::new(2));
            let done = Arc::new(std::sync::Barrier::new(2));
            let (tx_admit, rx_admit) = std::sync::mpsc::channel();
            let (tx_revoke, rx_revoke) = std::sync::mpsc::channel();

            let h_admit = std::thread::spawn({
                let host = p.host.clone();
                let peer_id = p.peer_id.clone();
                let peer_key = p.peer_key.clone();
                let space = p.space.clone();
                let start = start.clone();
                let done = done.clone();
                move || {
                    let ended = CancellationToken::new();
                    start.wait();
                    let res = host.admit_joiner(
                        asked,
                        &peer_id,
                        &peer_key,
                        &space,
                        false,
                        &ended,
                        Some(&proof_arg),
                    );
                    done.wait();
                    tx_admit.send(res).unwrap();
                }
            });
            let h_revoke = std::thread::spawn({
                let host = p.host.clone();
                move || {
                    start.wait();
                    let res = host.revoke("g-owner");
                    done.wait();
                    tx_revoke.send(res).unwrap();
                }
            });

            let admit_res = rx_admit
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("iter {iter}: admit_joiner deadlocked with revoke"));
            let revoke_res = rx_revoke
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("iter {iter}: revoke deadlocked with admit_joiner"));
            h_admit.join().unwrap();
            h_revoke.join().unwrap();
            assert!(revoke_res.is_ok(), "iter {iter}: revoke failed");
            assert!(
                !p.host.verify_desktop_owner_proof(
                    &p.peer_id,
                    &p.peer_key,
                    &p.space.id,
                    Some(&p.window_pub),
                    Some(&p.proof),
                ),
                "iter {iter}: grant must be revoked"
            );
            assert_eq!(
                p.host.list().unwrap().trusts(&p.peer_key).is_some(),
                admit_res.is_ok(),
                "iter {iter}: only a successful admission may leave a membership"
            );
            if admit_res.is_err() {
                assert!(
                    p.host.current_snapshot().is_none(),
                    "iter {iter}: failed admit must leave no snapshot"
                );
            }
        }
    }

    #[tokio::test]
    async fn admit_joiner_and_claim_link_never_deadlock_with_independent_barriers() {
        for iter in 0..25 {
            let p = setup_auto_promote_pair(true);
            save_bound_link(&p.desk_a.log, &p.peer_id, &p.peer_key, &p.space.id);
            p.host.found_members().unwrap();
            lock(&p.host.state).endpoints = vec!["https://127.0.0.1:4455".into()];
            let invite = p
                .host
                .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
                .unwrap();
            let claimant = desk_id_for_claim_test(iter);
            let (_, claimant_pub) = sealed::keypair().unwrap();
            let claim_payload = serde_json::to_vec(&json!({
                "secret": invite.payload.secret,
                "name": "Claimant",
                "purpose": "link",
                "deskId": claimant,
            }))
            .unwrap();
            let asked = Join {
                subject: p.peer.member_subject().unwrap(),
                proof: p.peer.join_proof(&p.space.id, &p.host_key).unwrap(),
            };
            let proof_arg = (Some(p.window_pub.clone()), Some(p.proof.clone()), true);
            let start = Arc::new(std::sync::Barrier::new(2));
            let done = Arc::new(std::sync::Barrier::new(2));
            let (tx_admit, rx_admit) = std::sync::mpsc::channel();
            let (tx_claim, rx_claim) = std::sync::mpsc::channel();

            let h_admit = std::thread::spawn({
                let host = p.host.clone();
                let peer_id = p.peer_id.clone();
                let peer_key = p.peer_key.clone();
                let space = p.space.clone();
                let start = start.clone();
                let done = done.clone();
                move || {
                    let ended = CancellationToken::new();
                    start.wait();
                    let res = host.admit_joiner(
                        asked,
                        &peer_id,
                        &peer_key,
                        &space,
                        false,
                        &ended,
                        Some(&proof_arg),
                    );
                    done.wait();
                    tx_admit.send(res).unwrap();
                }
            });
            let h_claim = std::thread::spawn({
                let host = p.host;
                move || {
                    start.wait();
                    let res = host.claim_v2(&claimant_pub, &claim_payload, None);
                    done.wait();
                    tx_claim.send(res).unwrap();
                }
            });

            let admit_res = rx_admit
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("iter {iter}: admit_joiner deadlocked with claim_link"));
            let claim_res = rx_claim
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("iter {iter}: claim_link deadlocked with admit_joiner"));
            h_admit.join().unwrap();
            h_claim.join().unwrap();
            assert!(
                admit_res.is_ok(),
                "iter {iter}: admit failed: {admit_res:?}"
            );
            assert!(
                matches!(claim_res, Ok(v2::Claimed::Linked(..))),
                "iter {iter}: claim failed or refused"
            );
        }
    }

    fn desk_id_for_claim_test(iter: usize) -> String {
        format!("00000000-0000-4000-8000-{iter:012}")
    }
}
