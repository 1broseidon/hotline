//! "Allow cross-desk communications" (George, 2026-12-04): each desk keeps
//! its own side of a link's switch, and a side that is off disables the
//! link's traffic on that desk in both directions. "It essentially disables
//! external comms on the desk it's off on."
//!
//! - **Off sends nothing.** Every delivery this desk sends over a link goes
//!   through [`Room::deliver_over`], which sends none while either side is
//!   off; the roster it publishes there is empty
//!   ([`Room::federation_roster_entries`]); a `send` to a teammate there is
//!   refused before anything is kept (`inbox/across.rs`).
//! - **Off takes nothing.** Every delivery from that desk is refused at the
//!   door with [`linked::COMMS_OFF`] (an item with its `paused` code, as
//!   before), and the teammates in its roster are not read.
//! - **One ask crosses an off side** ([`Room::federation_ask_comms`]): a
//!   desk whose person turns its side on asks the other to turn its side on
//!   too, and the person there answers a card (`desks.answer_comms`). It
//!   carries nothing but the fact of itself, raises at most one card per
//!   link, and after a no is answered with the no for a day.
//! - **Held wins.** A desk held after a restore says no side at all, answers
//!   an ask "not now", and keeps every other hold it had
//!   (`session/restored.rs`).

use super::{Room, now_ms};
use crate::contract::{CommsAnswer, LinkSide, LinkedDelivery};
use crate::linked::{self, CallError, Record};
use serde_json::{Value, json};

/// Which side of a link has "Allow cross-desk communications" off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::session) enum Shut {
    /// The person here turned it off.
    Here,
    /// The other desk said its side is off.
    There,
}

impl Room {
    /// Whether the link with `record`'s desk is shut, and by which side. A
    /// desk that says no side (older, or held after a restore) shuts nothing
    /// by its silence: what it takes is up to its own door.
    pub(in crate::session) fn shut_by(&self, record: &Record) -> Option<Shut> {
        if record.paused {
            return Some(Shut::Here);
        }
        match self.links.theirs(&record.desk_id) {
            None | Some(LinkSide::On) => None,
            Some(LinkSide::Off | LinkSide::Asked | LinkSide::Declined) => Some(Shut::There),
        }
    }

    /// [`Self::shut_by`] for a desk by its id; none for a desk not linked.
    pub(in crate::session) fn comms_shut(&self, desk_id: &str) -> Option<Shut> {
        self.shut_by(&linked::confirmed_record(&self.log, desk_id)?)
    }

    /// This desk's side of the switch, as its roster tells `desk_id`: none
    /// while held after a restore, which keeps its own holds whatever the
    /// switch says.
    pub(crate) fn link_side(&self, desk_id: &str) -> Option<LinkSide> {
        // During a Home transfer the control channel must still carry its
        // signed release. Ordinary work and the roster are held separately.
        if crate::backup::held(self.log.root()) {
            return None;
        }
        Some(linked::confirmed_record(&self.log, desk_id)?.side(now_ms()))
    }

    /// Every delivery this desk sends over a link goes here: an item, a
    /// receipt, the ask for a piece of a file, the result of a request.
    /// Nothing is sent while either side has the switch off.
    pub(in crate::session) async fn deliver_over(
        &self,
        desk_id: &str,
        delivery: &LinkedDelivery,
    ) -> Result<Value, CallError> {
        // No authority to send, even if the channel still looks open.
        // Offline keeps outstanding receipts and results owed.
        let record = linked::confirmed_record(&self.log, desk_id).ok_or(CallError::Offline)?;
        if self.shut_by(&record).is_some() {
            return Err(CallError::Off);
        }
        self.links
            .call(
                desk_id,
                "federation.deliver",
                json!({ "delivery": delivery }),
            )
            .await
    }

    /// A linked desk asks for this side to be turned on: the one frame a
    /// side that is off takes. It names nothing; the asker is the desk the
    /// channel proved, and the card says that desk as this one names it.
    /// A card goes up only when this side is off, no ask from that desk is
    /// open already, the person here has not said no within the day, and
    /// that desk's own roster said its side is on; any other ask is answered
    /// with this side as it stands, and changes nothing.
    pub(crate) fn federation_ask_comms(&self, desk_id: &str) -> Result<Value, String> {
        linked::confirmed_record(&self.log, desk_id)
            .ok_or("This desk is not linked with that one.")?;
        if self.held_after_restore() {
            return Ok(json!(CommsAnswer { side: None }));
        }
        let now = now_ms();
        let asker_on = self.links.theirs(desk_id) == Some(LinkSide::On);
        let mut raised = false;
        linked::update(&self.log, desk_id, |record| {
            if record.side(now) != LinkSide::Off || !asker_on {
                return false;
            }
            record.asked_at = Some(now);
            record.declined_at = None;
            raised = true;
            true
        })?;
        if raised {
            self.links.nudge(desk_id);
        }
        let side = linked::confirmed_record(&self.log, desk_id)
            .map_or(LinkSide::Off, |record| record.side(now));
        Ok(json!(CommsAnswer { side: Some(side) }))
    }

    /// The person's answer to a linked desk's ask, from its card: Allow
    /// turns this side on, Deny keeps it off and answers that desk's asks
    /// with the no for a day. Only an ask still open is answered.
    #[cfg(test)]
    pub(crate) async fn answer_comms(&self, desk_id: &str, allow: bool) -> Result<(), String> {
        self.answer_comms_pinned(desk_id, None, allow).await
    }

    pub(crate) async fn answer_comms_pinned(
        &self,
        desk_id: &str,
        key: Option<&str>,
        allow: bool,
    ) -> Result<(), String> {
        let record = linked::confirmed_record(&self.log, desk_id)
            .ok_or("This desk is not linked with that one.")?;
        if key.is_some() && record.key.as_deref() != key {
            return Err(linked::UNLINK_FIRST.into());
        }
        if record.asked_at.is_none() {
            return Err(format!("{} is not asking now.", record.shown()));
        }
        if allow {
            // The asker's side is on already: nothing to ask back.
            return self.take_messages_pinned(desk_id, key, true, true).await;
        }
        linked::update_pinned(&self.log, desk_id, key, |record| {
            if record.asked_at.is_none() {
                return false;
            }
            record.asked_at = None;
            record.declined_at = Some(now_ms());
            true
        })?;
        self.links.nudge(desk_id);
        Ok(())
    }

    /// Sends this desk's ask when the person turned this side on and the
    /// other side is not: the one frame sent to a desk whose side is off. A
    /// desk that does not speak the switch, or whose side is on already, is
    /// not asked. False when the channel could not carry it.
    /// While that desk's side still says `declined` (its day after a no) the
    /// ask waits, kept, and goes by itself once that side reads `off`.
    pub(in crate::session) async fn ask_if_owed(&self, record: &Record) -> bool {
        if !record.asking || record.paused {
            return true;
        }
        let desk_id = &record.desk_id;
        let speaks = self.links.takes(desk_id, linked::COMMS) == Some(true);
        let theirs = self.links.theirs(desk_id);
        if !speaks || theirs == Some(LinkSide::On) {
            self.done_asking(desk_id);
            return true;
        }
        if theirs == Some(LinkSide::Declined) {
            return true;
        }
        match self
            .links
            .call(desk_id, "federation.ask_comms", json!({}))
            .await
        {
            Ok(answer) => match serde_json::from_value::<CommsAnswer>(answer) {
                // A no still standing there: the ask waits out its day,
                // kept, and this side stays as the person set it.
                Ok(CommsAnswer {
                    side: Some(LinkSide::Declined),
                }) => self.links.heard_side(desk_id, LinkSide::Declined),
                Ok(CommsAnswer { side: Some(side) }) => {
                    self.links.heard_side(desk_id, side);
                    self.asked_there(desk_id, side == LinkSide::Asked);
                }
                // Not now (held, restarting): asked again at the next pass.
                Ok(CommsAnswer { side: None }) => {}
                Err(_) => self.done_asking(desk_id),
            },
            Err(CallError::Offline) => return false,
            Err(CallError::Refused(why)) => {
                eprintln!("[link] {desk_id} refused this desk's ask: {why}");
                self.done_asking(desk_id);
            }
            Err(CallError::Off) => self.done_asking(desk_id),
        }
        true
    }

    /// The other desk's person said no to this desk's open ask (its card's
    /// Deny): this side goes back off, so neither switch says a link is on
    /// that carries nothing. The one way a linked desk's word moves this
    /// side, and only ever off: nothing it says turns it on.
    pub(in crate::session) async fn declined_there(&self, desk_id: &str) {
        if let Err(error) = self.take_messages(desk_id, false, true).await {
            eprintln!("[link] {desk_id}: this side could not be turned off after a no: {error}");
        }
    }

    fn done_asking(&self, desk_id: &str) {
        self.asked_there(desk_id, false);
    }

    /// This desk's ask is answered: no longer to go, and open there when that
    /// desk raised its card for it (`open`).
    fn asked_there(&self, desk_id: &str, open: bool) {
        let done = linked::update(&self.log, desk_id, |record| {
            let moved = record.asking || record.ask_open != open;
            record.asking = false;
            record.ask_open = open;
            moved
        });
        if let Err(error) = done {
            eprintln!("[link] {desk_id}: this desk's ask could not be marked answered: {error}");
        }
    }
}
