//! The channel between two linked desks (ADR 0003).
//!
//! The desk that made a link dials the other one's `/v2/link`, directly or
//! through its relay, with its own desk identity: the key the other desk's
//! link record names, never a device key, so a link is a grant of its own,
//! narrower than the owner pairing it was made over. Once the two Noise
//! messages have passed, the channel is symmetric. Either side sends
//! `{id, cmd, params}` and answers the other's by id; a linked desk's
//! commands are answered by `wire::federation` under `Seat::Link`, which
//! admits only ping and federation commands. Desk tools require an
//! additional local grant for this peer and teammate.
//!
//! The channel is durable by being dialed again: a dial that fails waits
//! with jittered backoff and tries again, for as long as the link exists,
//! every five minutes once the other desk has been away five (`backoff.rs`).
//! Since 0.53 (task-607) either side dials: the desk that made the link at
//! the address it is paired with the other at, and the other desk back at
//! the addresses the first said it can be dialled at (`dialback`, kept on
//! its record), so a dialler asleep or slow to come back does not strand the
//! link. Neither dials while a channel is open, whoever dialled it, and two
//! opened at once settle on one (`linked::Links::opened_while`). A desk that
//! cannot be dialled — its Remote off, or reached only on a network the
//! other desk is not on — says nowhere, and the other only waits for it.
//! Messages meanwhile wait in each desk's exchange queue. An authenticated
//! refusal from the desk that was linked with means it ended the link, and
//! the desk that made it ends it too; the other way it only stops dialling
//! back, as a desk too old to know its key would refuse it too.
mod consent;
pub(crate) use consent::ConsentWindow;
mod home;
pub(super) use home::Handoff;
pub(crate) use home::{guard_home_restore, load_home_fence};
mod compute;
pub(super) use compute::Compute;
#[cfg(all(test, unix))]
pub(super) use compute::Viewer as ScreenViewer;
pub(crate) use compute::{Frame as ScreenFrame, Route as ComputeRoute, Wanted};
mod membership;
mod project;
pub(super) use project::Access;
#[cfg(test)]
pub(crate) use project::Answering;
pub(crate) use project::ProjectChannel;
mod space;
mod tools;
pub(super) use tools::Shares;
pub(crate) use tools::is_shared_server_id;

use super::backoff::Dialled;
use super::client::{Client, OpenError};
use super::floor;
use super::server::Seat;
use super::*;
use crate::contract::{LinkInvited, LinkReach, LinkSpaces, LinkedTeammate, PairKind};
use crate::linked::{self, Call, CallError, DeskLink, Record};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

/// How often each side looks at its own roster, and publishes it if it moved.
const ROSTER_EVERY: Duration = Duration::from_secs(2);
/// A quiet channel is pinged this often, and given up after three.
const PING_EVERY: Duration = Duration::from_secs(25);
/// The handshake, and each step of making or ending a link, is bounded.
const STEP_WITHIN: Duration = Duration::from_secs(10);
/// The largest frame either desk reads or sends over a link, as for a phone.
/// A roster of 200 rows, a whole message or a whole answer fits in it.
const FRAME_MAX: usize = 1024 * 1024;

impl Live {
    /// Only a callback under the current standing generation proves this
    /// socket came through our chosen relay. Changing it cancels old visits
    /// under this same lock. An absent TCP peer is not proof of a callback.
    pub(super) fn allows_link(&self, visit: Option<&CancellationToken>) -> bool {
        !self.saved.links_relay_only
            || (self.relay.url.is_some() && visit.is_some_and(|token| !token.is_cancelled()))
    }
}

const INVITE_HERE: &str = "This desk only takes teammate links through its relay. Make an invitation here and open it on the other desk.";

impl Remote {
    /// A relay stands in for this desk, not for arbitrary outgoing dials.
    /// Cancel a claim or last goodbye in flight too if the policy changes.
    pub(super) fn link_out<T, E: From<String>>(
        &self,
        action: impl Future<Output = Result<T, E>>,
    ) -> impl Future<Output = Result<T, E>> {
        // Box before capture so every wire command need not carry the
        // largest link handshake on the socket task's stack.
        let action = Box::pin(action);
        async move {
            let route = {
                let s = lock(&self.state);
                if s.saved.links_relay_only {
                    return Err(E::from(INVITE_HERE.to_owned()));
                }
                s.link_route.clone()
            };
            tokio::select! {
                biased;
                () = route.cancelled() => Err(E::from("The link route changed. Try again.".to_owned())),
                result = action => result,
            }
        }
    }

    pub(super) fn link_registry(&self) -> Result<Arc<linked::Links>, String> {
        self.agents()?
            .parts
            .links
            .clone()
            .ok_or_else(|| "This desk cannot link with another.".to_string())
    }

    /// Every desk this one is linked with, and how each link is doing.
    pub fn desk_links(&self) -> Result<Vec<DeskLink>, String> {
        let links = self.link_registry()?;
        let log = &self.agents()?.log;
        let current = crate::spaces::current(log);
        let relay_only = lock(&self.state).saved.links_relay_only;
        let me = self.noise_key().ok();
        Ok(linked::records(log)
            .into_iter()
            // A link made by invitation is listed once it is confirmed.
            .filter(|record| record.unconfirmed.is_none())
            .map(|record| {
                let confirmed = record.confirmed_in(current.as_ref());
                let (state, error) = match record.space_error(current.as_ref()) {
                    Some(reason) => (linked::DeskLinkState::Offline, Some(reason.into())),
                    None => links.state(&record.desk_id),
                };
                let teammates = if !confirmed {
                    Vec::new()
                } else {
                    links.roster(&record.desk_id).unwrap_or_else(|| {
                        record
                            .teammates
                            .iter()
                            .map(|known| LinkedTeammate {
                                persona_id: known.persona_id.clone(),
                                name: known.name.clone(),
                                state: "offline".into(),
                                ..Default::default()
                            })
                            .collect()
                    })
                };
                DeskLink {
                    own_name: (record.shown() != record.name).then(|| record.name.clone()),
                    name: record.shown(),
                    their_side: links.theirs(&record.desk_id),
                    this_desk_id: self.status_desktop_id(),
                    this_desk_key: me.clone(),
                    key: record.key.clone(),
                    asking: false,
                    asked: false,
                    dials: !relay_only && (record.dials || self.endpoints_of(&record).is_some()),
                    takes_messages: confirmed
                        && self.agents().is_ok_and(|a| {
                            a.room.link_side(&record.desk_id) == Some(crate::contract::LinkSide::On)
                        }),
                    desk_id: record.desk_id,
                    state,
                    error,
                    teammates,
                }
            })
            .collect())
    }

    pub(super) fn desk_link(&self, desk_id: &str) -> Result<DeskLink, String> {
        self.desk_links()?
            .into_iter()
            .find(|link| link.desk_id == desk_id)
            .ok_or_else(|| "This desk is not linked with that one.".to_string())
    }

    /// Links this desk with `desk_id`, a desk this computer is paired with as
    /// an owner. The other desk records the link over that owner seat, both
    /// sides keep it as a room event, and this side dials from then on.
    pub async fn link_confirmed(
        self: &Arc<Self>,
        desk_id: &str,
        key: &str,
        expected: LinkSpaces,
    ) -> Result<DeskLink, String> {
        self.link_out(self.link_paired(desk_id, key, expected))
            .await
    }

    async fn link_paired(
        self: &Arc<Self>,
        desk_id: &str,
        key: &str,
        expected: LinkSpaces,
    ) -> Result<DeskLink, String> {
        let links = self.link_registry()?;
        let log = &self.agents()?.log;
        space::check_owner(log, &expected)?;
        if let Some(record) = linked::record(log, desk_id) {
            if let Some(reason) = record.space_error(crate::spaces::current(log).as_ref()) {
                return Err(reason.into());
            }
            // A pairing under the same id must not inherit this link.
            if record.key.as_deref() != Some(key)
                || relay::paired_under_another_key(&self.root, desk_id, key)
            {
                return Err(linked::UNLINK_FIRST.into());
            }
            return self.desk_link(desk_id);
        }
        let me = self.status_desktop_id();
        if desk_id == me {
            return Err("A desk cannot link with itself.".into());
        }
        if linked::records(log).len() >= v2::LINKS_MAX {
            return Err(TOO_MANY.into());
        }
        let desk = relay::paired(&self.root)
            .into_iter()
            .find(|desk| desk.desk_id == desk_id)
            .ok_or("Connect to that desk first, then link with it.")?;
        let still_paired = || {
            if !key.is_empty()
                && desk.desk_key == key
                && relay::paired(&self.root)
                    .iter()
                    .any(|d| d.desk_id == desk_id && d.desk_key == key)
            {
                Ok(())
            } else {
                Err(linked::UNLINK_FIRST.to_string())
            }
        };
        still_paired()?;
        // One record per key: a desk paired here under a key another link
        // holds is that link's desk.
        if linked::key_elsewhere(log, desk_id, &desk.desk_key) {
            return Err(linked::UNLINK_FIRST.into());
        }
        let (_, public) = self.noise_keys()?;
        let mut owner = Client::new(self.store.clone())
            .open(&desk, None)
            .await
            .map_err(|error| error.to_string())?;
        // A desk under the version floor is not linked with (task-606): its
        // sealed hello, the first frame of the seat, says what it is.
        if self.floored() {
            let hello = tokio::time::timeout(STEP_WITHIN, owner.next()).await;
            let said = match hello {
                Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str::<Value>(&text)
                    .ok()
                    .as_ref()
                    .and_then(floor::said),
                _ => None,
            };
            if !floor::current(said) {
                let _ = tokio::time::timeout(STEP_WITHIN, owner.close()).await;
                return Err(floor::UPDATE_THAT_DESK.into());
            }
        }
        space::check_owner(log, &expected)?;
        still_paired()?;
        let mut params = json!({
            "deskId": me, "name": desktop_name(), "key": URL_SAFE_NO_PAD.encode(public),
            "expected": expected,
        });
        if self.floored() {
            params["generation"] = json!(self.generation());
        }
        let ask = json!({"id": 1, "cmd": "desks.link_accept", "params": params});
        tokio::time::timeout(STEP_WITHIN, owner.send(Message::text(ask.to_string())))
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or("The desk disconnected.")?;
        let answer = tokio::time::timeout(STEP_WITHIN, async {
            while let Some(Ok(message)) = owner.next().await {
                if let Message::Text(text) = message
                    && let Ok(frame) = serde_json::from_str::<Value>(&text)
                    && frame["id"] == 1
                {
                    return Some(frame);
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        let _ = tokio::time::timeout(STEP_WITHIN, owner.close()).await;
        // An ask that reached the other desk and went unanswered may have
        // been accepted there, so the link is kept and dialed: the other
        // desk's key either opens the channel, or refuses this desk's,
        // which ends the link here as any refusal does.
        let mut name = linked::plain(&desk.name, 80);
        if let Some(answer) = answer {
            if answer["ok"] != true {
                return Err(refusal(&answer));
            }
            if answer["result"]["deskId"] != desk_id {
                return Err("That desk answered as another desk.".into());
            }
            let named = linked::plain(answer["result"]["name"].as_str().unwrap_or(""), 80);
            if !named.is_empty() {
                name = named;
            }
        }
        space::check_owner(log, &expected)?;
        still_paired()?;
        linked::insert(
            log,
            &Record {
                desk_id: desk_id.to_string(),
                name,
                dials: true,
                // The key this computer paired with that desk under, which
                // every dial to it pins: what that desk dials back with.
                key: Some(desk.desk_key.clone()),
                teammates: Vec::new(),
                called: None,
                whole: false,
                space: Some(linked::SpaceBinding::Owner(expected)),
                unconfirmed: None,
                admission: None,
                found: false,
                found_claim: None,
                endpoints: None,
            },
        )?;
        // A link made again after an unlink starts from nothing.
        links.forget(desk_id);
        // Let a sequence of owner links see the Space the first just chose.
        // As before, an unreachable desk is kept offline and dialled again.
        let changes = links.changes(desk_id);
        let changed = changes.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        self.dial(desk_id.to_string());
        let _ = tokio::time::timeout(STEP_WITHIN, changed).await;
        self.desk_link(desk_id)
    }

    /// The other half of [`Self::link_confirmed`]: trust `key`, the other desk's own
    /// identity, for `/v2/link`. Asked over an owner seat here, so it is the
    /// owner's decision on this desk too.
    ///
    /// A desk that says no `generation`, or one under the floor, is on 0.52
    /// or older and is not linked with (task-606): its person is told to
    /// update their desk, in words a desk of theirs shows as they are.
    pub async fn accept_link(
        &self,
        desk_id: &str,
        name: &str,
        key: &str,
        generation: Option<u32>,
        expected: Option<LinkSpaces>,
    ) -> Result<Value, String> {
        if lock(&self.state).saved.links_relay_only {
            return Err("That desk only takes teammate links through its relay. Make an invitation there and open it here.".into());
        }
        if self.floored() && !floor::current(generation.map(u64::from)) {
            return Err(floor::UPDATE_THIS_DESK.into());
        }
        let Agents { log, room, .. } = self.agents()?;
        // Store each grant in that desk's own orientation, independent of
        // which side dials the sealed channel or retries it after a restart.
        let LinkSpaces { local, peer } = expected.ok_or(linked::RELINK)?;
        let expected = LinkSpaces {
            local: peer,
            peer: local,
        };
        space::check_owner(log, &expected)?;
        let current = crate::spaces::current(log);
        if let Some(reason) =
            linked::record(log, desk_id).and_then(|r| r.space_error(current.as_ref()))
        {
            return Err(reason.into());
        }
        let name = linked::plain(name, 80);
        if linked::record(log, desk_id).is_none() && linked::records(log).len() >= v2::LINKS_MAX {
            return Err(TOO_MANY.into());
        }
        if !linked::valid_desk_id(desk_id) || desk_id == self.status_desktop_id() {
            return Err("That is not another desk's id.".into());
        }
        if name.is_empty() || name.chars().count() > 80 {
            return Err("Name the desk in 1–80 characters.".into());
        }
        if URL_SAFE_NO_PAD
            .decode(key)
            .map_or(true, |key| key.len() != 32)
        {
            return Err("That is not a desk identity key.".into());
        }
        // One record per desk id and per key (task-613): a key another link
        // here holds proves that link's desk, not this one.
        if linked::key_elsewhere(log, desk_id, key) {
            return Err(linked::UNLINK_FIRST.into());
        }
        // A link this desk made with that desk already: the ask is folded
        // into it, never stored twice (task-613). Both desks made the link
        // at once, or that desk lost it unheard and makes it again: this
        // desk keeps its record and both dial (`linked::Links::opened_while`).
        // The key its door takes for the link is the one this desk pinned,
        // never one the ask names (review R3): the key it is paired with
        // that desk under, else the one its record holds. An ask naming
        // another, or one this desk has no pinned key to check against, is
        // refused.
        if let Some(record) = linked::record(log, desk_id).filter(|record| record.dials) {
            let paired = relay::paired(&self.root)
                .into_iter()
                .find(|desk| desk.desk_id == desk_id)
                .map(|desk| desk.desk_key);
            let pinned = paired.or_else(|| record.key.clone());
            if pinned.as_deref() != Some(key)
                || record.key.as_deref().is_some_and(|kept| kept != key)
            {
                return Err(linked::UNLINK_FIRST.into());
            }
            linked::update(log, desk_id, |record| {
                if record.key.is_some() {
                    return false;
                }
                record.key.clone_from(&pinned);
                true
            })?;
            return Ok(json!({"deskId": self.status_desktop_id(), "name": desktop_name()}));
        }
        // A link accepted again — the other desk ended it while this one
        // could not hear, and linked again — ends the old one first, with
        // everything it held, so the new one starts from nothing.
        if let Some(old) = linked::record(log, desk_id)
            && !room
                .unlinked_if_still(desk_id, old.key.as_deref(), old.admission.as_deref())
                .await?
        {
            return Err(linked::UNLINK_FIRST.into());
        }
        // Nor does anything a frame of an earlier link left behind here.
        if let Ok(links) = self.link_registry() {
            links.forget(desk_id);
        }
        space::check_owner(log, &expected)?;
        linked::insert(
            log,
            &Record {
                desk_id: desk_id.to_string(),
                name,
                dials: false,
                key: Some(key.to_string()),
                teammates: Vec::new(),
                called: None,
                whole: false,
                space: Some(linked::SpaceBinding::Owner(expected)),
                unconfirmed: None,
                admission: None,
                found: false,
                found_claim: None,
                endpoints: None,
            },
        )?;
        Ok(json!({"deskId": self.status_desktop_id(), "name": desktop_name()}))
    }

    /// `desks.link_with` (A.4): links this desk with the desk that made
    /// `link`, a desk invitation, with no owner seat on either. The claim
    /// goes to that desk's `/v2/pair` under this desk's own identity key,
    /// pinned to the key in the invitation; that desk keeps the key the
    /// handshake proved. Each keeps a link record and nothing else, and this
    /// one's waits unconfirmed until its first dial is let in, which is once
    /// that desk's person confirms the code.
    pub async fn link_with(self: &Arc<Self>, link: &str) -> Result<LinkInvited, String> {
        self.link_out(self.link_invited(link)).await
    }

    async fn link_invited(self: &Arc<Self>, link: &str) -> Result<LinkInvited, String> {
        let links = self.link_registry()?;
        let log = &self.agents()?.log;
        let binding = linked::SpaceBinding::invited(log)?;
        let payload = PairingPayload::from_link(link.trim())?;
        if payload.kind != Some(PairKind::Desk) {
            return Err("That is not a desk invitation.".into());
        }
        // Only a desk from 0.53 makes a desk invitation; one that says no
        // generation is not claimed (task-606, version floor).
        if self.floored() && !floor::current(payload.generation.map(u64::from)) {
            return Err(floor::UPDATE_THAT_DESK.into());
        }
        let (private, public) = self.noise_keys()?;
        let me = self.status_desktop_id();
        if payload.desk_key == URL_SAFE_NO_PAD.encode(public) {
            return Err(THIS_DESK.into());
        }
        let records = linked::records(log);
        if !records
            .iter()
            .any(|record| record.key.as_deref() == Some(payload.desk_key.as_str()))
            && records.len() >= v2::LINKS_MAX
        {
            return Err(TOO_MANY.into());
        }
        // Only the invitation's addresses this desk may dial are claimed at
        // and kept (review R2). Before the claim the relay's own id stands
        // for the desk's; after it, the id the desk answered with.
        let loopback = self.loopback_here();
        let invitation = LinkReach {
            // A relay-only invitation repeats the relay in the required
            // address slot. It is neither a second dial nor a shared LAN.
            url: Some(payload.url.clone()).filter(|url| Some(url) != payload.relay.as_ref()),
            public: payload.public.clone(),
            relay: payload.relay.clone(),
        };
        let named = payload.relay.as_deref().and_then(client::relay_desk_id);
        let at = client::invitation_at(invitation, named.as_deref().unwrap_or_default(), loopback)
            .ok_or(NOWHERE)?;
        // What this desk says of where it can be dialled, as it says it in
        // every roster of the link: its own listener only on a network the
        // two share, judged by the address it reaches that desk at.
        let reach = self.link_reach(at.url.as_deref());
        let (desk_id, name, code) =
            Client::claim_link(&payload, &at, &private, &me, &desktop_name(), &reach).await?;
        if desk_id == me {
            return Err(THIS_DESK.into());
        }
        // The same checks that desk made, the other way round: one record
        // per desk id and per key, and (review R1) no desk id this computer
        // is paired with, as a desk or a relay, under another key.
        let records = linked::records(log);
        if records.iter().any(|record| {
            (record.desk_id == desk_id)
                != (record.key.as_deref() == Some(payload.desk_key.as_str()))
        }) || relay::paired_under_another_key(&self.root, &desk_id, &payload.desk_key)
        {
            return Err(v2::UNLINK_FIRST.into());
        }
        if let Some(reason) = records
            .iter()
            .find(|r| r.desk_id == desk_id)
            .and_then(|r| r.space_error(crate::spaces::current(log).as_ref()))
        {
            return Err(reason.into());
        }
        let endpoints = client::invitation_at(at, &desk_id, loopback).ok_or(NOWHERE)?;
        match records.iter().find(|record| record.desk_id == desk_id) {
            // Linked already under this key: its record is refreshed.
            Some(kept) if kept.unconfirmed.is_none() => {
                linked::update(log, &desk_id, |record| {
                    record.name.clone_from(&name);
                    record.endpoints = Some(endpoints.clone());
                    true
                })?;
                // The invitation can replace a stale address remembered from
                // a roster, including when the other desk now requires a relay.
                links.set_endpoints(&desk_id, Some(endpoints));
                links.touch(&desk_id);
                super::backoff::reached(&desk_id);
            }
            _ => {
                linked::save(
                    log,
                    &Record {
                        desk_id: desk_id.clone(),
                        name: name.clone(),
                        // This desk made the link, by the other's invitation:
                        // it dials, at the addresses the invitation carried,
                        // under the key the claim's handshake proved.
                        dials: true,
                        key: Some(payload.desk_key.clone()),
                        endpoints: Some(endpoints),
                        teammates: Vec::new(),
                        called: None,
                        whole: false,
                        space: Some(binding),
                        unconfirmed: Some(now()),
                        admission: None,
                        found: false,
                        found_claim: None,
                    },
                )?;
                links.forget(&desk_id);
            }
        }
        self.dial(desk_id.clone());
        Ok(LinkInvited {
            desk_id,
            name,
            code,
        })
    }

    /// Keeps dialing a link once the person confirmed it here: a dialler
    /// already waiting on it, with nowhere it could dial, looks again.
    pub(super) fn dial_link(self: &Arc<Self>, desk_id: String) {
        if let Ok(links) = self.link_registry() {
            links.touch(&desk_id);
        }
        self.dial(desk_id);
    }

    /// Ends a link: the other desk is told when it can be, and this one
    /// ends it now whatever the other says.
    pub async fn unlink_confirmed(
        self: &Arc<Self>,
        desk_id: &str,
        key: &str,
    ) -> Result<(), String> {
        let links = self.link_registry()?;
        let Agents { log, room, .. } = self.agents()?;
        let record =
            linked::record(log, desk_id).ok_or("This desk is not linked with that one.")?;
        let expected = (!key.is_empty()).then_some(key);
        if record.key.as_deref() != expected {
            return Err(linked::UNLINK_FIRST.into());
        }
        // No authenticated destination for a legacy record. Discard it here only.
        if expected.is_some() && links.is_open(desk_id) {
            let _ = tokio::time::timeout(
                STEP_WITHIN,
                links.call_pinned(desk_id, expected, "federation.unlink", json!({})),
            )
            .await;
        } else if expected.is_some() && (record.dials || self.endpoints_of(&record).is_some()) {
            // The other desk only hears from this one by being dialed, so
            // one last dial says goodbye. If it is away it will refuse this
            // desk's key when it next answers, and is told then: no, it
            // keeps a link that never dials again, and the person ends it
            // there too.
            let _ = tokio::time::timeout(STEP_WITHIN * 2, self.say_goodbye(&record)).await;
        }
        if !room
            .unlinked_if_still(desk_id, expected, record.admission.as_deref())
            .await?
            && linked::record(log, desk_id).is_some()
        {
            return Err(linked::UNLINK_FIRST.into());
        }
        Ok(())
    }

    /// The person's own name for a linked desk here (`linked::rename`).
    pub fn rename_link(&self, desk_id: &str, key: &str, name: &str) -> Result<DeskLink, String> {
        linked::rename_pinned(
            &self.agents()?.log,
            desk_id,
            Some(key),
            name,
            &desktop_name(),
        )?;
        self.desk_link(desk_id)
    }

    pub(super) async fn say_goodbye(&self, record: &Record) -> Result<(), OpenError> {
        self.link_out(self.goodbye(record)).await
    }

    async fn goodbye(&self, record: &Record) -> Result<(), OpenError> {
        let desk = self
            .dial_target(record)
            .map_err(OpenError::Unreachable)?
            .ok_or("That desk cannot be dialled from here.")?;
        // Said to a desk under the floor too: ending a link keeps nothing up.
        let (mut channel, _) = self.open_link(record, &desk).await?;
        let goodbye = json!({"id": 1, "cmd": "federation.unlink", "params": {}});
        channel
            .send(Message::text(goodbye.to_string()))
            .await
            .map_err(|_| OpenError::Unreachable("The desk disconnected.".into()))?;
        while let Some(Ok(message)) = channel.next().await {
            // Its answer, not its own first command, which may share the id.
            if let Message::Text(text) = message
                && serde_json::from_str::<Value>(&text)
                    .is_ok_and(|frame| frame["id"] == 1 && frame.get("ok").is_some())
            {
                break;
            }
        }
        let _ = channel.close().await;
        Ok(())
    }

    /// Keeps every link up from this side. Called once the desk is up.
    pub(super) fn restore_links(self: &Arc<Self>) {
        let Ok(agents) = self.agents() else {
            return;
        };
        for record in linked::records(&agents.log) {
            self.dial(record.desk_id);
        }
        // Every desk of the Space is linked with. One whose old link could
        // not be ended when it joined, or was cut short in that, is now.
        if let (Some((space, members, me)), Ok(links)) = (self.membership(), self.link_registry()) {
            for desk in members.desks.iter().filter(|desk| desk.subject.key != me) {
                self.link_admitted(desk, &space, &members, &links);
            }
        }
    }

    /// An invitation can reach the desk through a relay the owner pairing
    /// doesn't know about. Keep the whole verified route in claim order for
    /// teammate dials, without changing the owner's addresses. Links made
    /// over an owner seat have no invitation and use the pairing itself.
    pub(super) fn dial_target(
        &self,
        record: &Record,
    ) -> Result<Option<client::PairedDesk>, String> {
        let private = lock(&self.state).saved.links_relay_only;
        if let Some(route) = record.key.as_deref().and_then(|key| self.member_route(key)) {
            let base = route
                .as_ref()
                .filter(|v| client::relay_desk_id(v).is_none())
                .cloned();
            // A relay-only policy forbids a direct fallback, even to
            // a host whose listener is otherwise public.
            let mut reach = if private {
                LinkReach::default()
            } else {
                self.endpoints_of(record)
                    .or_else(|| {
                        self.pairing_of(record).map(|d| LinkReach {
                            url: Some(d.url),
                            public: d.public,
                            relay: None,
                        })
                    })
                    .unwrap_or_default()
            };
            reach.url = reach.url.filter(|v| client::relay_desk_id(v).is_none());
            reach.public = reach.public.filter(|v| client::relay_desk_id(v).is_none());
            if !private && base.is_some() {
                reach.public = base;
            }
            reach.relay = route.filter(|v| client::relay_desk_id(v).is_some());
            return Ok(Self::target(record, reach));
        }
        if private {
            return Ok(None);
        }
        let Some(reach) = self.endpoints_of(record) else {
            if let Some(desk) = self.pairing_of(record) {
                return Ok(Some(desk));
            }
            return if record.dials {
                Err("This computer no longer pairs with that desk. Connect to it again.".into())
            } else {
                Ok(None)
            };
        };
        Ok(Self::target(record, reach))
    }

    /// The desk of `record` as a dial goes to it at `reach`, sealed to the
    /// key the record holds: its own listener first, then its public
    /// address, then its relay.
    fn target(record: &Record, reach: LinkReach) -> Option<client::PairedDesk> {
        let key = record.key.as_ref()?;
        let url = reach
            .url
            .or_else(|| reach.public.clone())
            .or_else(|| reach.relay.clone())?;
        Some(client::PairedDesk {
            desk_id: record.desk_id.clone(),
            name: record.name.clone(),
            public: reach.public.filter(|public| *public != url),
            relay: reach.relay.filter(|relay| *relay != url),
            url,
            desk_key: key.clone(),
            relay_declined: false,
        })
    }

    /// The desk this computer is paired with as the other desk of `record`,
    /// on the desk that made the link: one desk id is one key (task-606
    /// review R1), so a pairing under a key other than the one the record
    /// holds is another desk naming that id, and never dialled for the link.
    fn pairing_of(&self, record: &Record) -> Option<client::PairedDesk> {
        if !record.dials {
            return None;
        }
        relay::paired(&self.root).into_iter().find(|desk| {
            desk.desk_id == record.desk_id && record.key.as_ref() == Some(&desk.desk_key)
        })
    }

    /// Where the other desk of `record` can be dialled: what it last said
    /// over the link in this run, else what its record kept, each held again
    /// to what a dial back may go to (review R1), so a record kept from
    /// before, or edited, is dialled nowhere the link could not say. On the
    /// desk that made the link, the only endpoints are a desk invitation's
    /// (nothing the other desk says over the link is kept there), held to
    /// what the claim was (task-606 review R2). A desk that has said
    /// nowhere, on the desk that did not make the link, is dialled where
    /// another member of the Space said it is ([`Self::hinted`]).
    /// Confirmed links are bidirectional: consult what the peer said, then
    /// invitation endpoints if we initiated, then hints from other members.
    fn endpoints_of(&self, record: &Record) -> Option<LinkReach> {
        let said = self
            .link_registry()
            .ok()
            .and_then(|links| links.endpoints(&record.desk_id))
            .unwrap_or_else(|| record.endpoints.clone());
        let direct = said.and_then(|said| {
            client::dial_back_at(said.clone(), &record.desk_id, self.loopback_here()).or_else(
                || {
                    record
                        .dials
                        .then(|| client::invitation_at(said, &record.desk_id, self.loopback_here()))
                        .flatten()
                },
            )
        });
        direct.or_else(|| self.hinted(record))
    }

    /// Where another member of the Space said the desk of `record` is,
    /// held to what a dial back may go to. A hint: second to what that desk
    /// says of itself, and the dial is sealed to the record's key whatever
    /// it names.
    fn hinted(&self, record: &Record) -> Option<LinkReach> {
        let hint = self.link_registry().ok()?.hint(&record.desk_id)?;
        client::dial_back_at(hint, &record.desk_id, self.loopback_here())
    }

    /// Whether this desk's own listener is on loopback: only a test rig's
    /// is, a socket the test bound (`Remote::open_on`), as Remote refuses a
    /// loopback host (`configure_local`). Judged by that socket, not by
    /// what Remote serves now, so it holds while Remote is off, and nothing
    /// a person can set, a served desk's public address included, makes it
    /// true.
    pub(super) fn loopback_here(&self) -> bool {
        self.bound
            .as_ref()
            .is_some_and(|bound| bound.address.ip().is_loopback())
    }

    /// The channel to the other desk of a link, and the generation it said
    /// (none: it is on 0.52 or older).
    async fn open_link(
        &self,
        record: &Record,
        desk: &client::PairedDesk,
    ) -> Result<(client::Connection, Option<u64>), OpenError> {
        let private = self.noise_private().await?;
        #[cfg(test)]
        lock(&self.link_dials).push("dial");
        let client = Client::new(self.store.clone());
        let me = self.status_desktop_id();
        let opened = client.link(desk, &private, &me, self.generation()).await;
        // A signed choice (including clear) already supplied all legal routes.
        // A failure never gives a legacy hint or pairing another chance.
        if record
            .key
            .as_deref()
            .is_some_and(|key| self.member_route(key).is_some())
        {
            return opened;
        }
        // A later owner pairing may know where the desk moved. Try it only
        // after an unreachable Automatic route, never after a sealed refusal
        // or when the invitation offered only a relay.
        if matches!(opened, Err(OpenError::Unreachable(_)))
            && self
                .endpoints_of(record)
                .is_some_and(|reach| reach.url.is_some() || reach.public.is_some())
            && let Some(owner) = self.pairing_of(record)
            && (owner.url != desk.url || owner.public != desk.public || owner.relay != desk.relay)
        {
            return client.link(&owner, &private, &me, self.generation()).await;
        }
        // Where that desk said it is did not answer: where another member
        // reaches it may.
        if matches!(opened, Err(OpenError::Unreachable(_)))
            && let Some(hinted) = self
                .hinted(record)
                .and_then(|hint| Self::target(record, hint))
            && (hinted.url != desk.url
                || hinted.public != desk.public
                || hinted.relay != desk.relay)
        {
            return client.link(&hinted, &private, &me, self.generation()).await;
        }
        opened
    }

    /// Where the desk with `desk_id` can dial this one back, as this desk
    /// says it in its roster there: a pairing code's addresses, as far as
    /// that desk can use them. Nowhere while Remote is off here. This
    /// desk's own listener only on a network the two share (`near`, an
    /// address of this desk's in the same private range as the address it
    /// is paired with that desk at); its public address and relay are made
    /// to be reached from anywhere.
    pub(super) fn link_reach(&self, near: Option<&str>) -> LinkReach {
        self.refresh_endpoints();
        let s = lock(&self.state);
        if s.endpoints.is_empty() {
            return LinkReach::default();
        }
        if s.saved.links_relay_only {
            return LinkReach {
                relay: s.relay.url.clone(),
                ..Default::default()
            };
        }
        let url = near.and_then(|there| near_endpoint(&s.endpoints, there));
        LinkReach {
            public: self
                .public_endpoint_of(&s)
                .filter(|public| Some(public) != url.as_ref()),
            relay: s.relay.url.clone(),
            url,
        }
    }

    /// Keeps a link up from this side for as long as it exists (task-607):
    /// the desk that made it dials where it is paired with the other; the
    /// other dials it back where it said it can be, and while it has said
    /// nowhere only waits to be dialled. Neither dials while a channel is
    /// open, whoever dialled it.
    pub(super) fn dial(self: &Arc<Self>, desk_id: String) {
        let Ok(links) = self.link_registry() else {
            return;
        };
        // One dialer per link, however many times it is asked for.
        let Some(cancel) = links.dialer(&desk_id) else {
            return;
        };
        let remote = self.clone();
        tokio::spawn(async move {
            let Ok(Agents { log, room, .. }) = remote.agents() else {
                return;
            };
            // Waits out the schedule between dials, or until this computer's
            // owner session reaches that desk, which says it is back.
            super::backoff::keep_dialing(&desk_id, &cancel, || {
                // Each dial borrows what the task owns.
                let (remote, desk_id, cancel, links) = (&remote, &desk_id, &cancel, &links);
                async move {
                // Taken before anything is looked at, so a change after it counts.
                let changes = links.changes(desk_id);
                let mut changed = std::pin::pin!(changes.notified());
                changed.as_mut().enable();
                let Some(record) = linked::record(log, desk_id) else {
                    return Dialled::Stop;
                };
                // Legacy keys cannot opt themselves in. A conflicting join is
                // terminal until the person ends that link.
                if record.space_error(crate::spaces::current(log).as_ref()).is_some() {
                    return Dialled::Stop;
                }
                // A link made under an earlier admission of its desk is never
                // dialled: it is ended, and made again under the one of now.
                if !remote.bound_to_admission(&record) {
                    remote.end_stale_link(&record);
                    return Dialled::Stop;
                }
                // A found link the other desk took waits on the person's
                // Done here (discovery, D.4): nothing is dialled meanwhile.
                if Self::found_unsettled(&record) && record.found_claim.as_deref().is_some_and(|id| remote.found_was_taken(desk_id, id)) {
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => return Dialled::Stop,
                        () = changed => {}
                    }
                    return Dialled::Waited;
                }
                let stood = |open_for| stood(&record, open_for);
                // Open already, whoever dialled it: nothing to dial until it closes.
                if links.is_open(desk_id) {
                    let since = tokio::time::Instant::now();
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => return Dialled::Stop,
                        () = links.until_closed(desk_id) => {}
                    }
                    return stood(since.elapsed());
                }
                let route = lock(&remote.state).link_route.clone();
                let desk = match remote.dial_target(&record) {
                    Ok(Some(desk)) => desk,
                    // Nowhere to dial: this side waits, to be dialled or told where.
                    Ok(None) => {
                        tokio::select! {
                            biased;
                            () = cancel.cancelled() => return Dialled::Stop,
                            () = route.cancelled() => {},
                            () = changed => {}
                        }
                        return Dialled::Waited;
                    }
                    Err(error) => {
                        links.closed(desk_id, None, Some(error));
                        return Dialled::Failed;
                    }
                };
                let opened = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Dialled::Stop,
                    () = route.cancelled() => return Dialled::Waited,
                    opened = remote.open_link(&record, &desk) => opened,
                };
                // Refused, and handed this desk's own removal from the
                // Space: once its list takes it this desk has left, with
                // every link the Space gave it, and dials nobody. Records
                // it cannot take leave it refused as any key is.
                let opened = match opened {
                    Err(OpenError::Removed(records)) => {
                        if remote.told_removed(&desk.desk_key, records) {
                            return Dialled::Stop;
                        }
                        Err(OpenError::Revoked)
                    }
                    other => other,
                };
                match opened {
                    // Unlinked while this dial was opening: the channel is
                    // dropped unused, and nothing of the link is made again.
                    Ok(_) if cancel.is_cancelled() => Dialled::Stop,
                    // The other desk let the dial in and is on 0.52 or older
                    // (task-606, version floor): the channel is closed
                    // unused, the link and every address it holds are kept,
                    // and it is looked at again only on the slow schedule,
                    // so it opens by itself once that desk is updated. A
                    // link this desk claimed stays unconfirmed meanwhile.
                    Ok((mut channel, said)) if remote.floored() && !floor::current(said) => {
                        let _ = tokio::time::timeout(STEP_WITHIN, channel.close()).await;
                        links.outdated(desk_id);
                        #[cfg(test)]
                        lock(&remote.link_dials).push("outdated");
                        Dialled::Outdated
                    }
                    // A found link let in there: that desk took the code. It
                    // is noted and nothing is said over the channel, not
                    // even a roster; the link opens only on the person's
                    // Done here, never on an accepted dial (D.4).
                    Ok((mut channel, _)) if Self::found_unsettled(&record) => {
                        remote.found_taken(&record);
                        let _ = tokio::time::timeout(STEP_WITHIN, channel.close()).await;
                        Dialled::Waited
                    }
                    Ok((channel, _)) => {
                        let agreed = tokio::select! {
                            biased;
                            () = cancel.cancelled() => return Dialled::Stop,
                            () = route.cancelled() => return Dialled::Waited,
                            result = tokio::time::timeout(STEP_WITHIN, space::agree(remote, channel, desk_id, &desk.desk_key, cancel, true)) => result,
                        };
                        let (channel, members_root) = match agreed.unwrap_or_else(|_| Err("The desk didn’t confirm its Space in time.".into())) {
                            Ok(agreed) => agreed,
                            Err(error) => {
                                links.closed(desk_id, None, Some(error));
                                links.touch(desk_id);
                                return Dialled::Failed;
                            }
                        };
                        let opened = tokio::time::Instant::now();
                        let peer = Peer { desk_id: desk_id.clone(), key: desk.desk_key.clone(), members_root };
                        session(remote.clone(), channel, peer, cancel.clone(), &route, true).await;
                        stood(opened.elapsed())
                    }
                    // Dialling back, refused: that desk does not take this
                    // one's key (it ended the link unheard, or is too old to
                    // know it). This side stops dialling back and waits, as
                    // before 0.53, until that desk says where again. A member
                    // of the Space that has not been handed the list this
                    // desk is in yet refuses it the same way: it is dialled
                    // on where another member said it is (`endpoints_of`).
                    Err(OpenError::Revoked) if !record.dials => {
                        links.set_endpoints(desk_id, None);
                        let _ = linked::update(log, desk_id, |record| record.endpoints.take().is_some());
                        links.closed(desk_id, None, None);
                        Dialled::Failed
                    }
                    // Only the pinned desk can say this, and it says it when
                    // its link record is gone: it ended the link.
                    // Ending it here can fail, writing the room stream; the
                    // loop goes on, and the next refusal tries again.
                    Err(OpenError::Revoked) => {
                        if cancel.is_cancelled() {
                            return Dialled::Stop;
                        }
                        match room.unlinked_if_still(desk_id, record.key.as_deref(), record.admission.as_deref()).await {
                            Ok(_) => Dialled::Stop,
                            Err(error) => {
                                eprintln!("[link] {desk_id} could not be ended here: {error}");
                                links.closed(
                                    desk_id,
                                    None,
                                    Some(format!(
                                        "That desk ended the link, and this desk could not end it too: {error}"
                                    )),
                                );
                                Dialled::Failed
                            }
                        }
                    }
                    Err(error) => {
                        links.closed(desk_id, None, Some(error.to_string()));
                        Dialled::Failed
                    }
                }
                }
            })
            .await;
        });
    }

    /// The token a dialing desk's channel runs under, if `public` is the key
    /// this desk's link record for `desk_id` trusts. Nothing is written:
    /// agreeing on a Space still precedes opening the federation seat.
    fn authenticate_link(
        self: &Arc<Self>,
        desk_id: &str,
        public: &[u8],
    ) -> Option<CancellationToken> {
        if lock(&self.state).endpoints.is_empty() {
            return None;
        }
        let public = URL_SAFE_NO_PAD.encode(public);
        let Agents { log, parts, .. } = self.agents().ok()?;
        // Either desk of a link may dial it: the key its record names opens
        // it, once the link is confirmed here. A link this desk claimed by
        // invitation is confirmed by that desk dialling it under the key
        // the invitation pinned: it dials only once its person said yes.
        //
        // The Space's member list decides beside it (0.53.0-beta.4): a key
        // the list holds removed opens nothing, whatever record is still
        // being taken away. A desk the list admits is let in by the record
        // this desk made for it when it took that admission
        // (`members_changed`), as a linked desk and nothing more; until
        // then it is refused, and dials again.
        //
        // And the record must be of the admission the list holds that desk
        // by now: one made under an earlier admission of the same key opens
        // nothing, and is ended so that the link is made again under this
        // one, never reused with what the old one was given.
        let record = linked::record(log, desk_id).filter(|record| {
            (record.unconfirmed.is_none() || record.dials)
                && !Self::found_unsettled(record)
                && record.key.as_deref() == Some(public.as_str())
                && !self.removed_from_space(&public)
        })?;
        if !self.bound_to_admission(&record) {
            self.end_stale_link(&record);
            return None;
        }
        Some(parts.links.as_ref()?.token(desk_id).child_token())
    }

    /// Whether `public` is the key of a link with `desk_id` that waits on
    /// a confirmation: it is told so, not refused as unknown.
    fn link_unconfirmed(&self, desk_id: &str, public: &[u8]) -> bool {
        let public = URL_SAFE_NO_PAD.encode(public);
        self.agents().is_ok_and(|agents| {
            linked::record(&agents.log, desk_id).is_some_and(|record| {
                let waiting = record.unconfirmed.is_some() && !record.dials;
                let found = Self::found_unsettled(&record);
                let ours = record.key.as_deref() == Some(public.as_str());
                // The other desk of a found link dialling here took the code
                // there (it dials only once confirmed): noted, and told it
                // waits on this desk (discovery, D.4).
                if found && ours {
                    self.found_taken(&record);
                }
                (waiting || found) && ours
            })
        })
    }
}

/// How a channel of the link `record` keeps that stood `open_for` counts:
/// on the desk that did not make the link — the desk that dials back, an
/// inviting desk included (task-606 review R3) — the other desk opens and
/// closes channels at will, so only one that stood long starts the
/// schedule over (R2). Keyed on who made the link, never on whether the
/// record holds addresses.
pub(super) fn stood(record: &Record, open_for: Duration) -> Dialled {
    if record.dials {
        Dialled::Stood(open_for)
    } else {
        Dialled::StoodBack(open_for)
    }
}

/// What a link past [`v2::LINKS_MAX`] is told.
const TOO_MANY: &str = "Too many linked desks.";
/// What a desk is told of its own invitation.
const THIS_DESK: &str = "That invitation is this desk's.";
/// What a desk is told of an invitation naming nowhere it may dial.
const NOWHERE: &str = "That invitation can't be reached.";

/// The private range an address is in, if it is in one: loopback, 10/8,
/// 172.16/12, 192.168/16, 100.64/10 (carrier grade, a tailnet's), or an IPv6
/// unique local one. None for an address on the internet.
fn private_range(ip: std::net::IpAddr) -> Option<u8> {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(ip) if ip.is_loopback() => Some(0),
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            match (a, b) {
                (10, _) => Some(1),
                (172, 16..=31) => Some(2),
                (192, 168) => Some(3),
                (100, 64..=127) => Some(4),
                _ => None,
            }
        }
        IpAddr::V6(ip) if ip.is_loopback() => Some(0),
        IpAddr::V6(ip) if ip.is_unique_local() => Some(5),
        IpAddr::V6(_) => None,
    }
}

/// This desk's own address among `endpoints` that a desk this one is paired
/// with at `there` can reach too: one in the same private range as
/// `there`'s address, or, for a `.local` name, this desk's first address in
/// any private range but loopback. None for a desk reached over the
/// internet or by any other name: this desk's own listener is not reached
/// from there, and saying it would only have that desk dial it for nothing.
pub(super) fn near_endpoint(endpoints: &[String], there: &str) -> Option<String> {
    let range_of = |url: &str| match url::Url::parse(url).ok()?.host()? {
        url::Host::Ipv4(ip) => private_range(ip.into()),
        url::Host::Ipv6(ip) => private_range(ip.into()),
        url::Host::Domain(_) => None,
    };
    let wanted = match url::Url::parse(there).ok()?.host()? {
        url::Host::Domain(name) if name.eq_ignore_ascii_case("localhost") => Some(0),
        url::Host::Domain(name) if name.to_ascii_lowercase().ends_with(".local") => None,
        url::Host::Domain(_) => return None,
        url::Host::Ipv4(ip) => Some(private_range(ip.into())?),
        url::Host::Ipv6(ip) => Some(private_range(ip.into())?),
    };
    endpoints
        .iter()
        .find(|endpoint| {
            range_of(endpoint).is_some_and(|range| match wanted {
                Some(wanted) => range == wanted,
                None => range != 0,
            })
        })
        .cloned()
}

/// What a desk's refusal to link says to the person. A desk from before
/// links cannot read the command, and answers with every one it can.
pub(super) fn refusal(answer: &Value) -> String {
    let error = answer["error"]
        .as_str()
        .unwrap_or("That desk would not link.");
    if error.contains("unknown variant `desks.link_accept`") {
        return "Update that desk to link with it.".into();
    }
    error.to_string()
}

/// `/v2/link` on the desk being dialed: both Noise messages, then the
/// channel, for a desk whose key this desk's link record names. Any other
/// key is told so under this desk's identity, which is how the dialer learns
/// the link has ended.
pub(super) async fn answer<S>(remote: Arc<Remote>, mut socket: WebSocketStream<S>, seat: Seat)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Binding {
        purpose: String,
        desk_id: String,
    }
    let (cancel, route) = {
        let s = lock(&remote.state);
        // End a forbidden dial unanswered, before Noise. An authenticated
        // rejection would tell the peer to delete its link, not try the relay.
        if !s.allows_link(seat.visit()) {
            return;
        }
        (s.cancel.clone(), s.link_route.clone())
    };
    let deadline = tokio::time::Instant::now() + STEP_WITHIN;
    let handshake = async {
        let private = remote.noise_private().await.ok()?;
        let mut noise = sealed::responder(&private).ok()?;
        let Message::Binary(first) = socket.next().await?.ok()? else {
            return None;
        };
        if first.len() > 4096 {
            return None;
        }
        let mut payload = [0u8; 4096];
        let size = noise.read_message(&first, &mut payload).ok()?;
        let binding: Binding = serde_json::from_slice(&payload[..size]).ok()?;
        if binding.purpose != "link" || !linked::valid_desk_id(&binding.desk_id) {
            return None;
        }
        let public = noise.get_remote_static()?.to_vec();
        let link = remote.authenticate_link(&binding.desk_id, &public);
        // Turning Remote off refuses every key; that is not the link ending.
        if link.is_none() && cancel.is_cancelled() {
            return None;
        }
        // A relay grant is told its role does not open this door, so its
        // desktop does not take a working relay pairing for a revoked one.
        let relay_grant = || {
            remote
                .authenticate_v2(&public)
                .is_some_and(|phone| phone.role == DeviceRole::Relay)
        };
        // Let in, a desk from 0.53 on says its generation (task-606, version
        // floor), sealed under its own key as this message is. A desk from
        // 0.52 takes any answer but an empty one as a refusal it does not
        // know: it says "The desk refused this session.", keeps its link,
        // and dials again on its slow schedule. Nothing more is needed to
        // refuse it, and nothing it reads ends the link there.
        let floored = remote.floored();
        let answer = if link.is_some() && floored {
            json!({"generation": remote.generation()})
                .to_string()
                .into_bytes()
        } else if link.is_some() {
            Vec::new()
        } else if remote.link_unconfirmed(&binding.desk_id, &public) {
            sealed::UNCONFIRMED.to_vec()
        } else if relay_grant() {
            sealed::ROLE_REFUSED.to_vec()
        } else {
            // With its own removal from this desk's Space, if it was removed.
            remote.refusal(&URL_SAFE_NO_PAD.encode(&public))
        };
        let mut response = vec![0u8; answer.len() + 128];
        let size = noise.write_message(&answer, &mut response).ok()?;
        socket
            .send(Message::Binary(response[..size].to_vec().into()))
            .await
            .ok()?;
        let link = link?;
        let state = noise.into_transport_mode().ok()?;
        let mut channel = super::channel::Channel::new(socket, state).limited(FRAME_MAX);
        // The dialler's first frame says its generation. A desk from 0.52
        // took this desk's answer as a refusal and says nothing: it is shown
        // as needing an update, its link kept, and no channel stands.
        if floored {
            let said = match channel.next().await {
                Some(Ok(Message::Text(text))) => serde_json::from_str::<Value>(&text)
                    .ok()
                    .as_ref()
                    .and_then(floor::said),
                _ => None,
            };
            if !floor::current(said) {
                if let Ok(links) = remote.link_registry() {
                    links.outdated(&binding.desk_id);
                }
                return None;
            }
        }
        // A linked desk takes an authenticated seat like a device does, under
        // a name no device can have, so the same limits bound it.
        let admitted = format!("link:{}", binding.desk_id);
        let seated = match &seat {
            Seat::Direct(slot) => {
                if !slot.authenticate(&admitted) {
                    return None;
                }
                None
            }
            Seat::Relayed { .. } => Some(remote.admission.seat(&admitted)?),
        };
        let key = URL_SAFE_NO_PAD.encode(&public);
        // As long as the desk that dials gives it: one that stops half-way
        // holds nothing open here.
        let agreed = space::agree(&remote, channel, &binding.desk_id, &key, &link, false);
        let (channel, members_root) = tokio::time::timeout(STEP_WITHIN, agreed).await.ok()?.ok()?;
        let peer = Peer {
            desk_id: binding.desk_id,
            key,
            members_root,
        };
        Some((channel, peer, link, seated))
    };
    let established = tokio::select! {
        biased;
        () = cancel.cancelled() => return,
        () = route.cancelled() => return,
        () = seat.expired(deadline) => return,
        result = handshake => result,
    };
    let Some((channel, peer, link, _seated)) = established else {
        return;
    };
    // That desk is heard from: this side keeps the link up too from now on,
    // dialling back once it says where (one dialler per link, however often
    // this is asked).
    remote.dial(peer.desk_id.clone());
    // Remote going off, or the relay that carried this, ends it too.
    let ended = link.clone();
    let relayed = match &seat {
        Seat::Relayed { cancel, .. } => cancel.clone(),
        Seat::Direct(_) => CancellationToken::new(),
    };
    let watch = tokio::spawn(async move {
        tokio::select! {
            () = cancel.cancelled() => {},
            () = relayed.cancelled() => {},
            () = ended.cancelled() => {},
        }
        ended.cancel();
    });
    session(remote, channel, peer, link, &route, false).await;
    watch.abort();
    drop(seat);
}

/// The desk at the other end of a channel, as its handshake and prelude
/// proved it: the key is the channel's own, and `members_root` the root of
/// the member list both desks said they are in, if they are.
struct Peer {
    desk_id: String,
    key: String,
    members_root: Option<String>,
}

/// How many looks at the roster pass between looks at the member list.
const LIST_EVERY: u32 = 15;

/// One open channel between two linked desks, from either end (`ours`:
/// this desk dialled it), until it closes, the link ends, or the pair
/// settles on another channel.
async fn session<S>(
    remote: Arc<Remote>,
    channel: super::channel::Channel<S>,
    peer: Peer,
    ended: CancellationToken,
    route: &CancellationToken,
    ours: bool,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let Ok(Agents {
        room, parts, log, ..
    }) = remote.agents()
    else {
        return;
    };
    let Some(links) = parts.links.clone() else {
        return;
    };
    let Peer {
        desk_id,
        key,
        members_root,
    } = peer;
    // Before any frame is read: whether a loopback address the other desk
    // names may be kept (review R1).
    links.set_loopback(remote.loopback_here());
    let room = room.clone();
    let began_on = lock(&remote.state).relay.revision.clone();
    let mut channel = channel.limited(FRAME_MAX);
    let mut throttled = false;
    let (calls, mut waiting) = mpsc::channel::<Call>(32);
    let cancel = ended.child_token();
    if route.is_cancelled() {
        return;
    }
    let mut opening =
        linked::Opening::new(&remote.status_desktop_id(), &desk_id, ours, cancel.clone())
            .under(members_root.clone());
    opening.key = Some(key.clone());
    // A link ended while this channel was opening is not registered again,
    // nor is one the pair does not keep while another stands.
    let Some(generation) = links.opened_while(&desk_id, &ended, calls, opening) else {
        let _ = tokio::time::timeout(STEP_WITHIN, channel.close()).await;
        return;
    };
    // The window's own connection to this desk, waiting to dial again, dials now.
    super::backoff::heard(&desk_id);
    // The desk that made the link says where it can be dialled back, to a
    // desk that said it dials back: the address it reaches that desk at —
    // where it is paired with it, or, for a link it made by invitation, the
    // invitation's own address — says which network they share.
    // Two members of one Space each say it: neither made their link.
    // Confirmed links are bidirectional: advertise where we can be reached
    // whenever the link is confirmed (not only on the initiating side).
    let near = linked::record(log, &desk_id)
        .filter(|record| record.unconfirmed.is_none() || record.dials || members_root.is_some())
        .map(|record| match remote.endpoints_of(&record) {
            Some(reach) => reach.url,
            None => remote.pairing_of(&record).map(|desk| desk.url),
        });
    let mut answers: HashMap<i64, oneshot::Sender<Result<Value, CallError>>> = HashMap::new();
    let mut next = 0i64;
    let mut published: Option<(
        Vec<LinkedTeammate>,
        Option<crate::contract::LinkSide>,
        Option<LinkReach>,
    )> = None;
    let mut roster = tokio::time::interval(ROSTER_EVERY);
    // Each tick reads the latest state. Replaying missed ticks ahead of
    // incoming frames can starve those frames after a large member merge.
    roster.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let mut heard = tokio::time::Instant::now();
    // The frame whose answer is being timed, for the link's round trip:
    // this channel's first roster, then each ping. Both are sent anyway, so
    // measuring adds no frame, and the figure is kept in memory only.
    let mut timed: Option<(i64, tokio::time::Instant)> = None;
    let mut measured = false;
    // The roster goes before anything else that crosses: a message names its
    // sender, and the other desk takes only senders it has been shown. It is
    // the channel's hello too: its `features` say what this desk takes, and
    // `comms` this desk's side of the link's switch. While either side is
    // off it names nobody. `reach` goes once the other desk's hello has
    // said `dialback`, never to a desk that has not.
    let nudge = links.nudger(&desk_id);
    let mut publish = |next: &mut i64| {
        let reach = near
            .as_ref()
            .filter(|_| links.takes(&desk_id, linked::DIALS_BACK) == Some(true))
            .map(|near| remote.link_reach(near.as_deref()));
        let now = (
            room.federation_roster_entries(&desk_id),
            room.link_side(&desk_id),
            reach,
        );
        if published.as_ref() == Some(&now) {
            return None;
        }
        *next += 1;
        let mut params = json!({"teammates": now.0, "features": linked::FEATURES});
        if let Some(side) = now.1 {
            params["comms"] = json!(side);
        }
        if let Some(reach) = &now.2 {
            params["reach"] = json!(reach);
        }
        let frame = json!({"id": *next, "cmd": "federation.roster", "params": params});
        published = Some(now);
        Some(frame)
    };
    // The Space's member list, to a member and from one (`membership.rs`):
    // what this channel last sent of it, when it last took any, and how
    // many times it has looked at its own roster.
    let mut members_sent = None;
    let mut members_heard = std::collections::VecDeque::new();
    let mut looks = 0u32;
    // A permission prompt must never hold up the roster, cancellations,
    // pings or tool calls in the opposite direction. Dropping the set when
    // this channel closes drops outstanding approvals with it.
    let mut operations = project::Operations::default();
    let why = 'session: loop {
        let mut frames = Vec::new();
        // Whether to look at what of the list this desk has to send: when
        // the other desk's hello has said it takes one, when the list or an
        // address moved (a nudge), and every thirty seconds besides.
        let mut list_moved = false;
        tokio::select! {
            biased;
            () = cancel.cancelled() => break None,
            () = route.cancelled() => break None,
            done = operations.next(), if operations.busy() => {
                frames.extend(done);
            }
            _ = roster.tick() => {
                frames.extend(publish(&mut next));
                if !measured && !frames.is_empty() {
                    measured = true;
                    timed = Some((next, tokio::time::Instant::now()));
                }
                looks += 1;
                list_moved = looks.is_multiple_of(LIST_EVERY);
            }
            () = nudge.notified() => {
                frames.extend(publish(&mut next));
                list_moved = true;
            }
            call = waiting.recv() => {
                let Some(call) = call else { break None };
                frames.extend(publish(&mut next));
                next += 1;
                answers.retain(|_, answer| !answer.is_closed());
                if !call.answer.is_closed() {
                    answers.insert(next, call.answer);
                } else if call.cmd == "federation.mcp" && call.params["request"]["method"] != "notifications/cancelled" {
                    continue;
                }
                frames.push(json!({"id": next, "cmd": call.cmd, "params": call.params}));
            }
            _ = ping.tick() => {
                if heard.elapsed() > PING_EVERY * 3 {
                    break Some("The other desk stopped answering.".to_string());
                }
                next += 1;
                timed = Some((next, tokio::time::Instant::now()));
                frames.push(json!({"id": next, "cmd": "ping"}));
            }
            message = channel.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    // A desk sending faster than its budget is read more
                    // slowly, which holds it back through the socket.
                    if let Some(wait) = links.frame_wait(&desk_id) {
                        if !throttled {
                            eprintln!(
                                "[link] {desk_id} is sending more than {} frames a second; reading it no faster",
                                linked::FRAMES_EVERY_SECOND
                            );
                            throttled = true;
                        }
                        tokio::select! {
                            () = cancel.cancelled() => break None,
                            () = route.cancelled() => break None,
                            () = tokio::time::sleep(wait) => {}
                        }
                    } else {
                        throttled = false;
                    }
                    heard = tokio::time::Instant::now();
                    let Ok(received) = serde_json::from_str::<Value>(&text) else { continue };
                    if received.get("ok").is_none() {
                        if received["cmd"] == "federation.mcp" && let Some(root) = &members_root {
                            let peer = ProjectChannel {
                                remote: remote.clone(), generation, key: key.clone(), root: root.clone(),
                                cancel: cancel.clone(), route: route.clone(),
                            };
                            frames.extend(operations.receive(received, &desk_id, room.clone(), peer));
                        } else {
                            let mut list = None;
                            frames.extend(
                                crate::wire::federation_from(&received, &desk_id, &key, &room, None, &mut |records, reach, snapshot| {
                                    list = Some((records, reach, snapshot));
                                })
                                .await,
                            );
                            if let Some((records, reach, snapshot)) = list {
                                remote.members_heard(&key, members_root.as_deref(), records, reach, snapshot, received["params"].get("home"), &mut members_heard);
                            }
                            list_moved |= members_sent.is_none() && received["cmd"] == "federation.roster";
                            if received["cmd"] == "federation.roster" && let Some(root) = &members_root {
                                remote.work_roster(&desk_id, &key, root);
                            }
                        }
                    } else if let Some((_, sent)) = timed.take_if(|(id, _)| received["id"].as_i64() == Some(*id)) {
                        links.heard_back(&desk_id, generation, sent.elapsed());
                    } else if let Some(answer) = received["id"].as_i64().and_then(|id| answers.remove(&id)) {
                        let _ = answer.send(if received["ok"] == true {
                            Ok(received.get("result").cloned().unwrap_or(Value::Null))
                        } else {
                            Err(CallError::Refused(
                                received["error"].as_str().unwrap_or("The other desk refused.").to_string(),
                            ))
                        });
                    }
                }
                Some(Ok(Message::Close(_))) | None => break Some("The other desk closed the link's channel.".to_string()),
                Some(Ok(_)) => {}
                Some(Err(_)) => break Some("The link's channel failed.".to_string()),
            },
        }
        if list_moved {
            for params in
                remote.members_to_send(&desk_id, &key, members_root.as_deref(), &mut members_sent)
            {
                next += 1;
                frames.push(json!({"id": next, "cmd": "federation.members", "params": params}));
            }
        }
        let mut stalled = false;
        for frame in frames {
            let sent = tokio::select! {
                biased;
                () = route.cancelled() => break 'session None,
                sent = tokio::time::timeout(STEP_WITHIN, channel.send(Message::text(frame.to_string()))) => sent,
            };
            if !matches!(sent, Ok(Ok(()))) {
                stalled = true;
                break;
            }
        }
        if stalled {
            break Some("The other desk stopped reading.".to_string());
        }
    };
    // A peer behind the old Relay may have no other path to learn
    // the successor. Finish with just that signed record on the already
    // authenticated member channel. Never open another connection for it.
    if route.is_cancelled()
        && !cancel.is_cancelled()
        && !ended.is_cancelled()
        && links.takes(&desk_id, linked::MEMBERS) == Some(true)
        && let Some(record) = remote.successor(&key, members_root.as_deref(), began_on.as_deref())
    {
        let last = json!({"id":next+1,"cmd":"federation.members","params":{"records":[record]}});
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            channel.send(Message::text(last.to_string())),
        )
        .await;
    }
    cancel.cancel();
    drop(operations);
    links.closed(&desk_id, Some(generation), why);
    for (_, answer) in answers {
        let _ = answer.send(Err(CallError::Offline));
    }
    let _ = tokio::time::timeout(STEP_WITHIN, channel.close()).await;
}
