//! Bringing in the computers of a person who used Hotline before it had
//! Spaces (0.52 and older).
//!
//! The person says once, on one desktop, which of the computers it is paired
//! with come into its Space (`spaces.bring`). From then on that desktop asks
//! each over the owner seat it already holds there (`spaces.join`), as soon
//! as the computer answers and is on this version:
//!
//! - A server has nobody at it. It agrees to an owner paired before Spaces,
//!   once, and only while nothing else is in the Space its update gave it, or
//!   while it is in none (`spaces::may_move`).
//! - A desktop shows the ask, and its own person answers (`spaces.answer`).
//!
//! Agreeing writes a link record on its way over (`SpaceBinding::Moving`)
//! and nothing more. The computer keeps its own Space until the asking
//! desktop opens that link with its own key, and is then signed into the
//! list as a desk its person just linked is (`link/membership.rs`). The
//! pairing the ask came over must still stand at that moment, and belongs to
//! the new member from then on: ending either ends both.
use super::backoff::Dialled;
use super::client::{Client, PairedDesk};
use super::{Agents, Phone, Remote, Saved, lock, relay};
use crate::coming::{self, Coming};
use crate::contract::{
    DeskRef, DeviceRole, LinkSpaces, PairKind, Space, SpaceAsk, SpaceBring, SpaceComing,
    SpaceComingState, SpaceMemberKind,
};
use crate::linked::{self, Record, SpaceBinding};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

/// How long one step on the other computer's owner seat may take.
const STEP_WITHIN: Duration = Duration::from_secs(10);
/// How often a desktop is asked again while its person has not answered.
const ASK_EVERY: Duration = Duration::from_secs(3);
/// How often a computer on an older version is dialled again, where it was
/// not heard to restart.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// How long a computer that agreed has to appear in the list.
const JOINS_WITHIN: Duration = Duration::from_secs(20);

const SPACE_CHANGED: &str = "This desk’s Space changed. Check it again.";
const NOT_PAIRED: &str = "This computer is not paired with that one any more.";

/// What `spaces.join` answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Joins {
    /// It waits for this desktop to open the link.
    Joining,
    /// Its person has yet to answer.
    Asked,
    /// Its person said no.
    Declined,
    /// It is in a Space with others, or has left the one it was given.
    Elsewhere,
}

impl Remote {
    /// `spaces.bring`.
    pub(crate) fn space_bring(
        self: &Arc<Self>,
        id: &str,
        desks: &[SpaceBring],
    ) -> Result<Value, String> {
        if self.served.is_some() {
            return Err("A server adds no desk to a Space.".into());
        }
        let log = &self.agents()?.log;
        let space = crate::spaces::stored(log)?
            .filter(|space| space.id == id)
            .ok_or(SPACE_CHANGED)?;
        let paired = relay::paired(&self.root);
        let chosen = desks
            .iter()
            .filter(|one| !self.is_desk_member(&one.desk.key))
            .map(|SpaceBring { desk, kind }| {
                let known = paired
                    .iter()
                    .find(|known| known.is(&desk.desk_id, &desk.key))
                    .ok_or(NOT_PAIRED)?;
                if *kind == SpaceMemberKind::Phone {
                    return Err("A phone is not a computer.".into());
                }
                Ok(SpaceComing {
                    desk_id: desk.desk_id.clone(),
                    name: linked::plain(&known.name, 80),
                    key: desk.key.clone(),
                    kind: *kind,
                    state: SpaceComingState::Away,
                    problem: None,
                    version: None,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        // This desk signs the list before anyone is asked into it. Its Space
        // may have none yet where it had links before Spaces; those say
        // nothing of a Space, so no other desk can have signed one for it.
        let list = crate::members::members(log, &super::members::verify)?;
        if !chosen.is_empty()
            && list.is_none()
            && linked::records(log).iter().all(|link| link.space.is_none())
        {
            self.found_members()?;
        }
        coming::choose(log, &space.id, chosen)?;
        if crate::spaces::setup(log, None, None)?["upgraded"] == true {
            crate::spaces::setup(log, None, Some(id))?;
        }
        self.bump_members_watch();
        self.keep_bringing();
        Ok(Value::Null)
    }

    /// The computers on their way into the Space `space`, as its list shows
    /// them beside its members. One that was refused, or is in another Space,
    /// is not on its way.
    pub(super) fn joining(&self, space: &str) -> Vec<DeskRef> {
        let Ok(agents) = self.agents() else {
            return Vec::new();
        };
        coming::coming(&agents.log, space)
            .into_iter()
            .filter(|one| {
                !matches!(
                    one.desk.state,
                    SpaceComingState::Refused | SpaceComingState::Elsewhere
                )
            })
            .map(|one| DeskRef {
                desk_id: one.desk.desk_id,
                key: one.desk.key,
            })
            .collect()
    }

    /// `spaces.setup`'s part: who is still to come, and who asks this desk.
    pub(super) fn coming_and_asks(&self) -> Result<(Vec<SpaceComing>, Vec<SpaceAsk>), String> {
        let log = &self.agents()?.log;
        let coming = crate::spaces::stored(log)?
            .map(|space| coming::coming(log, &space.id))
            .unwrap_or_default();
        // An ask that could not be followed any more is not shown.
        let open = self.served.is_none() && crate::spaces::may_move(log, false)?;
        let asks = coming::asks(log)
            .into_iter()
            .filter(|ask| {
                open && !ask.declined
                    && asker_stands(&lock(&self.state).saved, &ask.window, &ask.from.key)
            })
            .map(|ask| ask.from)
            .collect();
        Ok((coming.into_iter().map(|one| one.desk).collect(), asks))
    }

    fn is_desk_member(&self, key: &str) -> bool {
        self.member(key)
            .is_some_and(|member| member.kind != SpaceMemberKind::Phone)
    }

    /// Looks after each computer still to come, and nothing chosen before.
    pub(super) fn keep_bringing(self: &Arc<Self>) {
        let cancel = CancellationToken::new();
        std::mem::replace(&mut *lock(&self.bringing), cancel.clone()).cancel();
        let Ok(Agents { log, .. }) = self.agents() else {
            return;
        };
        let Ok(Some(space)) = crate::spaces::stored(log) else {
            return;
        };
        for one in coming::coming(log, &space.id) {
            let (remote, cancel) = (self.clone(), cancel.clone());
            tokio::spawn(async move {
                super::backoff::keep_dialing(&one.desk.desk_id, &cancel, || async {
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => Dialled::Stop,
                        dialled = remote.bring(&one) => dialled,
                    }
                })
                .await;
            });
        }
    }

    fn coming_seen(&self, one: &Coming, state: SpaceComingState, version: Option<String>) {
        self.coming_noted(one, state, version, None);
    }

    /// It cannot join as things are, and the person is told why: it is asked
    /// again all the same, since what stood in the way may be gone by then.
    fn coming_refused(&self, one: &Coming, version: Option<String>, problem: &str) -> Dialled {
        eprintln!("[space] {} did not join: {problem}", one.desk.desk_id);
        let problem = Some(linked::plain(problem, 200)).filter(|problem| !problem.is_empty());
        self.coming_noted(one, SpaceComingState::Refused, version, problem);
        Dialled::Failed
    }

    fn coming_noted(
        &self,
        one: &Coming,
        state: SpaceComingState,
        version: Option<String>,
        problem: Option<String>,
    ) {
        let Ok(Agents { log, .. }) = self.agents() else {
            return;
        };
        match coming::seen(log, one, state, version, problem) {
            Ok(true) => self.bump_members_watch(),
            Ok(false) => {}
            Err(error) => eprintln!("[space] {} was not noted: {error}", one.desk.desk_id),
        }
    }

    fn coming_done(self: &Arc<Self>, one: &Coming) -> Dialled {
        if let Ok(Agents { log, .. }) = self.agents()
            && let Err(error) = coming::done(log, one)
        {
            eprintln!(
                "[space] {} was not taken off the list: {error}",
                one.desk.desk_id
            );
        }
        if let Err(error) = self.admit_waiting_phones() {
            eprintln!("[space] a phone did not join: {error}");
        }
        self.bump_members_watch();
        Dialled::Stop
    }

    /// The pairing `one` was chosen by, while it is still wanted: chosen, for
    /// the Space this desk is in, and paired under the same key.
    fn still_wanted(&self, one: &Coming) -> Option<PairedDesk> {
        let log = &self.agents().ok()?.log;
        let space = crate::spaces::stored(log).ok()??;
        let wanted = space.id == one.into
            && coming::coming(log, &one.into)
                .iter()
                .any(|now| now.desk.desk_id == one.desk.desk_id && now.desk.key == one.desk.key);
        relay::paired(&self.root)
            .into_iter()
            .find(|desk| wanted && desk.is(&one.desk.desk_id, &one.desk.key))
    }

    /// One try at bringing `one` in.
    async fn bring(self: &Arc<Self>, one: &Coming) -> Dialled {
        if self.is_desk_member(&one.desk.key) {
            return self.coming_done(one);
        }
        let Some(desk) = self.still_wanted(one) else {
            return self.coming_done(one);
        };
        let Ok(mut owner) = Client::new(self.store.clone()).open(&desk, None).await else {
            // A computer last seen too old, or elsewhere, still is.
            if self.coming_state(one).is_some_and(|state| {
                matches!(
                    state,
                    SpaceComingState::Asked | SpaceComingState::Joining | SpaceComingState::Refused
                )
            }) {
                self.coming_seen(one, SpaceComingState::Away, None);
            }
            return Dialled::Failed;
        };
        let opened = Instant::now();
        let hello = match timeout(STEP_WITHIN, owner.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str(&text).unwrap_or(Value::Null),
            _ => return Dialled::Failed,
        };
        let version = hello["version"]
            .as_str()
            .map(|version| linked::plain(version, 40))
            .filter(|version| !version.is_empty());
        // What it says it is only narrows what the person chose.
        if hello["deskKind"] == "desktop" && one.desk.kind != SpaceMemberKind::Desktop {
            self.coming_seen(one, SpaceComingState::AsDesktop, version);
            return Dialled::Failed;
        }
        if self.floored() && !super::floor::current(super::floor::said(&hello)) {
            self.coming_seen(one, SpaceComingState::Update, version);
            // It restarts to update, which closes this: it is dialled again
            // then. A close is never heard where the network went away first,
            // so it is looked at again now and then all the same.
            let closed = async { while let Some(Ok(_)) = owner.next().await {} };
            let _ = timeout(LOOK_AGAIN, closed).await;
            return Dialled::Stood(opened.elapsed());
        }
        // Known before it leaves its own Space for this one.
        if let Some((_, members, _)) = self.membership()
            && let Err(full) = crate::members::has_room(&members, one.desk.kind)
        {
            return self.coming_refused(one, version, &full);
        }
        for ask in 1u64.. {
            let Some(params) = self.join_params(one) else {
                return Dialled::Failed;
            };
            let frame = json!({"id": ask, "cmd": "spaces.join", "params": params});
            let sent = owner.send(Message::text(frame.to_string()));
            if !matches!(timeout(STEP_WITHIN, sent).await, Ok(Ok(()))) {
                return Dialled::Failed;
            }
            let Some(answer) = answered(&mut owner, ask).await else {
                return Dialled::Failed;
            };
            let joins = match serde_json::from_value::<Joins>(answer["result"].clone()) {
                Ok(joins) if answer["ok"] == true => joins,
                _ => {
                    let why = answer["error"].as_str().unwrap_or_default();
                    return self.coming_refused(one, version, why);
                }
            };
            match joins {
                Joins::Joining => {
                    self.coming_seen(one, SpaceComingState::Joining, version);
                    let _ = timeout(STEP_WITHIN, owner.close()).await;
                    return self.meet(one, &desk).await;
                }
                Joins::Asked => {
                    self.coming_seen(one, SpaceComingState::Asked, version.clone());
                    // Closed meanwhile: it is dialled again.
                    let closed = async { while let Some(Ok(_)) = owner.next().await {} };
                    if timeout(ASK_EVERY, closed).await.is_ok() {
                        return Dialled::Stood(opened.elapsed());
                    }
                }
                Joins::Declined => return self.coming_done(one),
                Joins::Elsewhere => {
                    self.coming_seen(one, SpaceComingState::Elsewhere, version);
                    return Dialled::Failed;
                }
            }
        }
        Dialled::Failed
    }

    fn coming_state(&self, one: &Coming) -> Option<SpaceComingState> {
        coming::coming(&self.agents().ok()?.log, &one.into)
            .into_iter()
            .find(|now| now.desk.desk_id == one.desk.desk_id)
            .map(|now| now.desk.state)
    }

    fn join_params(&self, one: &Coming) -> Option<Value> {
        self.still_wanted(one)?;
        let space = crate::spaces::stored(&self.agents().ok()?.log).ok()??;
        let from = SpaceAsk {
            desk_id: self.status_desktop_id(),
            name: super::desktop_name(),
            key: self.noise_key().ok()?,
            space,
        };
        let mut params = serde_json::to_value(from).ok()?;
        params["generation"] = json!(self.generation());
        Some(params)
    }

    /// Links with a computer that agreed, over the pairing it agreed on, and
    /// waits for the list to hold it.
    async fn meet(self: &Arc<Self>, one: &Coming, desk: &PairedDesk) -> Dialled {
        let mut members = self.watch_members();
        if let Err(error) = self.link_to_bring(one, desk).await {
            return self.coming_refused(one, None, &error);
        }
        self.dial(one.desk.desk_id.clone());
        let joined = async {
            while !self.is_desk_member(&one.desk.key) {
                if members.changed().await.is_err() {
                    return;
                }
            }
        };
        let _ = timeout(JOINS_WITHIN, joined).await;
        if self.is_desk_member(&one.desk.key) {
            return self.coming_done(one);
        }
        Dialled::Failed
    }

    /// This desk's half of the link: a new record, as linking over an owner
    /// seat makes (`link.rs`). One from before Spaces is ended first.
    async fn link_to_bring(&self, one: &Coming, desk: &PairedDesk) -> Result<(), String> {
        let Agents { log, room, .. } = self.agents()?;
        let (id, key) = (one.desk.desk_id.as_str(), desk.desk_key.as_str());
        let owner = SpaceBinding::Owner(LinkSpaces {
            local: Some(one.into.clone()),
            peer: None,
        });
        if let Some(old) = linked::record(log, id) {
            if old.key.as_deref().is_some_and(|kept| kept != key) {
                return Err(linked::UNLINK_FIRST.into());
            }
            let here = crate::spaces::stored(log)?;
            if old.space.is_some() && old.space_error(here.as_ref()).is_none() {
                // An earlier try got part of the way. That computer is not in
                // the list, so this is still the link the person asked for.
                linked::update(log, id, |record| {
                    record.space = Some(owner);
                    record.dials = true;
                    true
                })?;
                return Ok(());
            }
            if old.space.is_some()
                || !room
                    .unlinked_if_still(id, old.key.as_deref(), old.admission.as_deref())
                    .await?
            {
                return Err(linked::UNLINK_FIRST.into());
            }
            self.link_registry()?.forget(id);
        }
        if self.still_wanted(one).is_none() {
            return Err(SPACE_CHANGED.into());
        }
        self.new_link(id, &one.desk.name, key, true, owner)
    }

    fn new_link(
        &self,
        desk_id: &str,
        name: &str,
        key: &str,
        dials: bool,
        space: SpaceBinding,
    ) -> Result<(), String> {
        let log = &self.agents()?.log;
        if linked::records(log).len() >= super::v2::LINKS_MAX {
            return Err("This desk is linked with too many others.".into());
        }
        if linked::key_elsewhere(log, desk_id, key) {
            return Err(linked::UNLINK_FIRST.into());
        }
        linked::insert(
            log,
            &Record {
                desk_id: desk_id.to_string(),
                name: name.to_string(),
                dials,
                key: Some(key.to_string()),
                endpoints: None,
                teammates: Vec::new(),
                called: None,
                whole: false,
                space: Some(space),
                unconfirmed: None,
                admission: None,
                found: false,
                found_claim: None,
            },
        )
    }

    /// `spaces.join`, on the computer being brought in.
    pub(super) async fn asked_to_join(
        self: &Arc<Self>,
        mut from: SpaceAsk,
        window: &str,
        generation: u32,
    ) -> Result<Joins, String> {
        if lock(&self.state).saved.links_relay_only {
            return Err("That desk only takes teammate links through its relay.".into());
        }
        if self.floored() && !super::floor::current(Some(u64::from(generation))) {
            return Err(super::floor::UPDATE_THIS_DESK.into());
        }
        from.name = linked::plain(&from.name, 80);
        from.space = coming::said_space(&from.space).ok_or("That Space has no name.")?;
        if !linked::valid_desk_id(&from.desk_id) || from.desk_id == self.status_desktop_id() {
            return Err("That is not another desk's id.".into());
        }
        if from.name.is_empty() {
            return Err("Name the desk in 1–80 characters.".into());
        }
        if URL_SAFE_NO_PAD
            .decode(&from.key)
            .map_or(true, |key| key.len() != 32)
        {
            return Err("That is not a desk identity key.".into());
        }
        let log = &self.agents()?.log;
        let held = linked::records(log).iter().any(|record| {
            record.desk_id != from.desk_id
                && !matches!(record.space, None | Some(SpaceBinding::Moving { .. }))
                && record.key.as_ref() == Some(&from.key)
        });
        if held || relay::paired_under_another_key(&self.root, &from.desk_id, &from.key) {
            return Err(linked::UNLINK_FIRST.into());
        }
        // On its way already: that desktop has yet to open the link, or did
        // and was cut off, and this is its next try.
        let here = crate::spaces::current(log);
        for record in linked::records(log) {
            let Some(SpaceBinding::Moving {
                from: own,
                into,
                window: by,
                ..
            }) = &record.space
            else {
                continue;
            };
            // The same desktop under an id it no longer goes by: its ask of
            // now takes this one's place (`agree_to_join`).
            if record.key.as_ref() == Some(&from.key) && record.desk_id != from.desk_id {
                continue;
            }
            let at = here.as_ref().map(|here| &here.id);
            let stands = at == own.as_ref() || at == Some(into);
            if stands
                && record.key.as_ref() == Some(&from.key)
                && *into == from.space.id
                && by == window
            {
                linked::update(log, &from.desk_id, |record| {
                    if let Some(SpaceBinding::Moving { asked, .. }) = &mut record.space {
                        *asked = chrono::Utc::now().timestamp_millis();
                    }
                    true
                })?;
                return Ok(Joins::Joining);
            }
            // Another desktop is bringing this one in at this moment.
            if record.space_error(here.as_ref()).is_none() {
                return Ok(Joins::Elsewhere);
            }
        }
        if !crate::spaces::may_move(log, self.served.is_some())? {
            return Ok(Joins::Elsewhere);
        }
        if self.served.is_none() {
            // Each desktop was told to bring the other: one of the two asks,
            // and the other's person answers.
            if self.status_desktop_id() < from.desk_id
                && here.is_some_and(|own| {
                    coming::coming(log, &own.id)
                        .iter()
                        .any(|one| one.desk.key == from.key)
                })
            {
                return Ok(Joins::Asked);
            }
            let known = coming::asks(log).iter().any(|ask| ask.from == from);
            let ask = coming::ask(log, from, window)?;
            if !known {
                self.bump_members_watch();
            }
            return Ok(if ask.declined {
                Joins::Declined
            } else {
                Joins::Asked
            });
        }
        self.agree_to_join(&from, window).await?;
        Ok(Joins::Joining)
    }

    /// `spaces.answer`, by the person at this desktop.
    pub(crate) async fn space_answer(
        self: &Arc<Self>,
        desk: &DeskRef,
        id: &str,
        yes: bool,
        phones: &[String],
    ) -> Result<Value, String> {
        let log = &self.agents()?.log;
        if yes {
            let ask = coming::asked(log, &desk.desk_id, &desk.key, id)?;
            if !asker_stands(&lock(&self.state).saved, &ask.window, &ask.from.key) {
                return Err("That computer is not paired with this one any more.".into());
            }
            // It goes into that Space, and brings nobody into its own: that
            // stops first, and is over once the yes holds.
            let own = crate::spaces::stored(log)?;
            self.are_phones_here(phones)?;
            lock(&self.bringing).cancel();
            if let Err(error) = self.agree_to_join(&ask.from, &ask.window).await {
                self.keep_bringing();
                return Err(error);
            }
            if let Some(own) = own {
                coming::choose(log, &own.id, Vec::new())?;
            }
            coming::settle_asks(log)?;
            // Its phones were said again with this yes, for that Space.
            self.phones_come(id, phones)?;
        } else {
            coming::decline(log, &desk.desk_id, &desk.key, id)?;
        }
        self.bump_members_watch();
        Ok(Value::Null)
    }

    /// Waits for `from` to open the link, and nothing more: this desk is in
    /// its own Space until then (`linked::move_space`).
    async fn agree_to_join(&self, from: &SpaceAsk, window: &str) -> Result<(), String> {
        let Agents { log, room, .. } = self.agents()?;
        let own = crate::spaces::stored(log)?;
        if !crate::spaces::may_move(log, self.served.is_some())? {
            return Err(SPACE_CHANGED.into());
        }
        // This desk goes one way at a time: an ask nobody finished is over,
        // as is what that desktop had here before Spaces, under any id.
        let mut over = linked::from_before_spaces(log, &from.key);
        over.extend(
            linked::records(log)
                .into_iter()
                .filter(|old| matches!(old.space, Some(SpaceBinding::Moving { .. }))),
        );
        for old in over.iter().filter(|old| old.desk_id != from.desk_id) {
            room.unlinked_if_still(&old.desk_id, old.key.as_deref(), old.admission.as_deref())
                .await?;
        }
        if let Some(old) = linked::record(log, &from.desk_id)
            && (old.key.as_ref().is_some_and(|kept| *kept != from.key)
                || !room
                    .unlinked_if_still(&from.desk_id, old.key.as_deref(), old.admission.as_deref())
                    .await?)
        {
            return Err(linked::UNLINK_FIRST.into());
        }
        self.link_registry()?.forget(&from.desk_id);
        self.new_link(
            &from.desk_id,
            &from.name,
            &from.key,
            false,
            SpaceBinding::Moving {
                from: own.map(|own| own.id),
                into: from.space.id.clone(),
                window: window.to_string(),
                asked: chrono::Utc::now().timestamp_millis(),
            },
        )
    }

    /// The step of the sealed exchange in which this desk leaves its own
    /// Space for `there`, its peer's. The pairing it was asked over is
    /// checked in the same step: one ended since asks for nothing.
    pub(super) fn move_over(
        &self,
        desk_id: &str,
        key: &str,
        window: &str,
        there: Option<&Space>,
        ended: &CancellationToken,
    ) -> Result<Space, String> {
        // The documented order: members, Remote.state, links, Space.
        let admission = crate::members::hold_admission(&self.agents()?.log);
        let state = lock(&self.state);
        if !asker_stands(&state.saved, window, key) {
            return Err(linked::RELINK.into());
        }
        linked::move_space(&admission, desk_id, key, there, ended)
    }
}

/// Whether the owner pairing `window` still stands here, made for a computer
/// or before pairings said what for, and is no other desk's than `key`'s.
pub(super) fn asker_stands(saved: &Saved, window: &str, key: &str) -> bool {
    saved.grants.iter().any(|grant| {
        grant.device.public_key.as_deref() == Some(window)
            && grant.device.role == DeviceRole::Owner
            && matches!(grant.device.kind, None | Some(PairKind::Desktop))
            && grant.member.as_deref().is_none_or(|member| member == key)
    })
}

impl Phone {
    /// `spaces.join`: only for an owner's own pairing, made for a computer
    /// or made before pairings said what for. Never for a phone, nor for a
    /// seat the Space's list gave.
    pub(crate) async fn join_space(
        &self,
        from: &SpaceAsk,
        generation: u32,
    ) -> Result<Value, String> {
        if self.role != DeviceRole::Owner
            || self.member.is_some()
            || !matches!(self.kind, None | Some(PairKind::Desktop))
            || self.cancel.is_cancelled()
        {
            return Err("Ask this from a desktop paired with this computer.".into());
        }
        // The ask is named as this desk knows the pairing it came over, not
        // as the asker calls itself now.
        let device = {
            let state = lock(&self.remote.state);
            state
                .saved
                .grants
                .iter()
                .find(|grant| grant.device.id == self.id)
                .map(|grant| (grant.device.name.clone(), grant.device.public_key.clone()))
        };
        let Some((name, Some(window))) = device else {
            return Err("Ask this from a desktop paired with this computer.".into());
        };
        let from = SpaceAsk {
            name: name
                .strip_prefix(super::PAIRED_DESKTOP)
                .filter(|host| !host.trim().is_empty())
                .unwrap_or(&name)
                .to_string(),
            ..from.clone()
        };
        let joins = self.remote.asked_to_join(from, &window, generation).await?;
        Ok(json!(joins))
    }
}

/// The answer to frame `id`, or none once the seat closes or takes too long.
async fn answered(owner: &mut super::client::Connection, id: u64) -> Option<Value> {
    timeout(STEP_WITHIN, async {
        while let Some(Ok(message)) = owner.next().await {
            if let Message::Text(text) = message
                && let Ok(frame) = serde_json::from_str::<Value>(&text)
                && frame["id"] == id
            {
                return Some(frame);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}
