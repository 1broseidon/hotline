//! The inbox across a link (0.51, `docs/design/agent-inbox.md`, Across a
//! link): a teammate here `send`s a teammate on a linked desk an item, and
//! that desk's person decides on their own desk whether it is let in.
//!
//! - **The sending desk holds the mail.** An item for a linked teammate is
//!   kept here, on that teammate's stream (`inbox/<deskId>@<personaId>`),
//!   as this desk's own sent item with how far it has got
//!   (`InboxItem::crossing`): `waiting` until the other desk answers its
//!   delivery, then `held` there for the person's card, or `in`. One task
//!   per linked desk ([`Room::forward_to`]) sends what waits, oldest first,
//!   one delivery at a time, whenever the channel is open and that desk has
//!   said it takes items; it is started when an item is kept, when the
//!   other desk's roster opens a channel, and by the inbox's clock. Waiting
//!   three days unsent, an item closes as expired with Hotline's notice and
//!   is never sent after, nor in its last minutes before. Once that desk
//!   holds it for its card, that desk's clock closes it (three days after it
//!   arrived there, told here by its `expired` receipt); this desk closes it
//!   only five days after it was told `held`, having had no word. Nothing is
//!   parked anywhere else.
//! - **One door on the receiving desk** ([`Room::receive_linked_item`]):
//!   the desk the channel proved, never one a frame names; refused while
//!   the person has turned off taking items from it, for a sender not on
//!   the roster it last published, a receiver that is not here, past the
//!   desk's caps or at the pair's brake; the item it sends again is the
//!   item it sent, by its own id, and answered as it stands. Past the door
//!   the item is a `send` from a participant with nothing granted, through
//!   [`Room::send_core`], so the card, Always, the held items' rules and
//!   the brake are the local ones. Its id there is never a key here: this
//!   desk mints its own and keeps that one beside it (`far_id`).
//! - **What comes back is codes**, never the other desk's sentences: the
//!   answer to a delivery (`in`, `held`, `refused` with why), and a
//!   receipt for what later became of a held or open item. Each moves an
//!   item this desk sent there forward once, and nothing else; the receipt
//!   that closes one as `expired`, or as `closed` when it wanted something,
//!   also gives its sender Hotline's notice, as an expiry at home does.
//! - **Files** are named by the item and fetched by the receiving desk once
//!   it is let in there (`inbox/fetch.rs`): `fetching` until they have all
//!   arrived, then `in`.

use super::{Origin, Room, Sending, kept, lock, moved, now_ms, title_of};
use crate::contract::{
    InboxCrossing, InboxItem, InboxNotice, InboxOutcome, InboxState, InboxWants, LinkSide,
    LinkedAnswer, LinkedDelivery, LinkedFate, LinkedItem, LinkedLanded, LinkedReceipt,
    LinkedRefusal, Persona, ThreadId,
};
use crate::linked::{self, CallError, Record};
use crate::session::links::{Shut, comms_off_words};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// The most items from one linked desk held or unread here at once.
pub(in crate::session) const DESK_MOST: usize = 48;

/// The most items from one linked desk held for the person's card for one
/// receiver here at once, whichever of that desk's teammates sent them: a
/// desk names its own senders, so a cap per sender would be no cap.
pub(in crate::session) const HELD_FROM_DESK_MOST: usize = super::held::HELD_MOST;

/// The most first-contact cards one linked desk's teammates have up here at
/// once. Further held items wait without one until one is answered.
pub(in crate::session) const CARDS_FROM_DESK_MOST: usize = 3;

/// How long a `send` to a linked teammate waits for the other desk's
/// answer while the channel is open, so its result can say where it landed.
const CROSSING_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(3)
} else {
    Duration::from_secs(10)
};

/// What the person's no on a card says, which is how an item closed by it
/// is known from one dropped for another reason (`peers/delivery.rs`).
const DENIED: &str = "The operator denied";

/// The order a crossing moves in: it only ever moves forward.
fn rank(crossing: InboxCrossing) -> u8 {
    match crossing {
        InboxCrossing::Waiting => 0,
        InboxCrossing::Held => 1,
        InboxCrossing::Fetching => 2,
        InboxCrossing::In => 3,
    }
}

/// What became of an item a linked desk sent here, as that desk is told it.
/// An answer, and the result of work, go back as items of their own, so an
/// item closed by one has nothing more to tell.
pub(in crate::session) fn fate_of(item: &InboxItem) -> LinkedFate {
    if item.state != InboxState::Closed {
        return if item.fetching {
            LinkedFate::Fetching
        } else if item.held {
            LinkedFate::Held
        } else {
            LinkedFate::In
        };
    }
    let reason = item.reason.as_deref().unwrap_or_default();
    let fate = match item.outcome {
        Some(InboxOutcome::Expired) => LinkedFate::Expired,
        Some(InboxOutcome::Answered) => LinkedFate::In,
        Some(InboxOutcome::Done) if item.request.is_some() => LinkedFate::In,
        Some(InboxOutcome::Dropped) if item.held && reason.starts_with(DENIED) => {
            LinkedFate::Declined
        }
        Some(InboxOutcome::Dropped) if item.held => LinkedFate::Dropped,
        Some(InboxOutcome::Dropped) if crate::session::peers::the_persons_word(reason) => {
            LinkedFate::Stopped
        }
        Some(InboxOutcome::Combined) => LinkedFate::Combined,
        _ => LinkedFate::Closed,
    };
    // Its answer or result never got through that desk's door: what reads
    // as in, answered or done, is `closed` there. The person's own word
    // here, a no or a Stop, is still told as theirs.
    if item.far_closed && fate == LinkedFate::In {
        return LinkedFate::Closed;
    }
    fate
}

/// Whether a fate is news to a desk last told `told`.
fn owed(fate: LinkedFate, told: Option<LinkedFate>) -> bool {
    let weight = |fate: LinkedFate| match fate {
        LinkedFate::Held => 0,
        LinkedFate::Fetching => 1,
        LinkedFate::In => 2,
        _ => 3,
    };
    weight(fate) > told.map_or(0, weight)
}

fn answer(delivery: LinkedLanded, why: Option<LinkedRefusal>) -> Value {
    json!(LinkedAnswer { delivery, why })
}

/// Whether an item came across a link from `desk_id`.
pub(super) fn from_desk(item: &InboxItem, desk_id: &str) -> bool {
    item.far_id.is_some() && linked::split(&item.from).is_some_and(|(desk, _)| desk == desk_id)
}

impl Room {
    // -----------------------------------------------------------------
    // The sending desk
    // -----------------------------------------------------------------

    /// Whether a teammate here may send `target`, a teammate on a linked
    /// desk, an item: its desk is still linked, neither side has "Allow
    /// cross-desk communications" off, and it has not said it does not take
    /// them. While the channel is down nobody knows; the item waits, and is
    /// closed with why if that desk turns out not to.
    pub(super) fn reaches_linked(&self, target: &Persona) -> Result<(), String> {
        let (desk_id, _) =
            linked::split(&target.id).ok_or("That teammate is not on a linked desk.")?;
        let record = linked::confirmed_record(&self.log, desk_id).ok_or(
            "That teammate's desk is not linked with this one any more. Nothing was sent.",
        )?;
        if let Some(shut) = self.shut_by(&record) {
            return Err(format!(
                "{} is on {}. {} Nothing was sent.",
                target.name,
                record.shown(),
                comms_off_words(shut, &record.shown())
            ));
        }
        if self.links.takes(desk_id, linked::INBOX) == Some(false) {
            return Err(format!(
                "{} is on {}, whose Hotline is older and takes no items from teammates on other desks. Nothing was sent.",
                target.name,
                record.shown()
            ));
        }
        Ok(())
    }

    /// An item for a linked teammate, about to be kept here as waiting.
    pub(super) fn going_out(&self, item: &mut InboxItem) -> Result<(), String> {
        let (desk_id, _) =
            linked::split(&item.to).ok_or("That teammate is not on a linked desk.")?;
        if !linked::confirmed(&self.log, desk_id) {
            return Err(format!(
                "{}'s desk is not linked with this one any more. Nothing was sent.",
                self.name_of(&item.to)
            ));
        }
        // Kept even while either side's switch is off: a `send` was refused
        // before this (`reaches_linked`), and an answer or a result made
        // here meanwhile is closed by the next pass (`close_unsent`), which
        // leaves what it answers owing `closed` there.
        item.crossing = Some(InboxCrossing::Waiting);
        Ok(())
    }

    /// Starts sending what waits for the desk `item` is for.
    pub(super) fn forward_linked(self: &Arc<Self>, item: &InboxItem) {
        if let Some((desk_id, _)) = linked::split(&item.to) {
            self.forward_to(desk_id);
        }
    }

    /// Sends what waits for `desk_id` and what it is owed, on a task of its
    /// own: one per desk, which looks again once more when asked while it
    /// runs. It holds no lock across a call over the link.
    pub(in crate::session) fn forward_to(self: &Arc<Self>, desk_id: &str) {
        {
            let mut forwarding = lock(&self.forwarding);
            if let Some(again) = forwarding.get_mut(desk_id) {
                *again = true;
                return;
            }
            forwarding.insert(desk_id.to_string(), false);
        }
        let room = Arc::downgrade(self);
        let desk_id = desk_id.to_string();
        tokio::spawn(async move {
            loop {
                let Some(here) = room.upgrade() else {
                    return;
                };
                here.forward_pass(&desk_id).await;
                let mut forwarding = lock(&here.forwarding);
                match forwarding.get_mut(&desk_id) {
                    Some(again) if *again => *again = false,
                    _ => {
                        forwarding.remove(&desk_id);
                        return;
                    }
                }
            }
        });
    }

    /// Everything this desk keeps for teammates on `desk_id`: what its own
    /// teammates sent there, oldest first.
    pub(super) fn outbox(&self, desk_id: &str) -> Vec<InboxItem> {
        let mut items: Vec<InboxItem> = crate::paths::linked_inboxes(self.log.root())
            .into_iter()
            .filter(|id| linked::split(id).is_some_and(|(desk, _)| desk == desk_id))
            .flat_map(|id| kept::of(&self.log, &id))
            .collect();
        items.sort_by_key(|item| item.ts);
        items
    }

    /// One pass for `desk_id`: each waiting item sent in the order it was
    /// sent, then each receipt owed, then the files of each item from it
    /// that was let in fetched (`inbox/fetch.rs`), and what that changed
    /// told. Stops at the first call the channel cannot carry; the next
    /// channel starts it again.
    /// Held after a restore of a file this desk did not make, it sends and
    /// takes nothing: the outbox and the items fetching are the file's
    /// (`session/restored.rs`). The inbox clock forwards every open link at
    /// its first look once the person lets go.
    /// While either side of "Allow cross-desk communications" is off it
    /// sends nothing but this desk's ask for the other side to be turned on
    /// (`links/comms.rs`): what was waiting to go closes, and receipts and
    /// fetches wait, kept, until both sides are on.
    async fn forward_pass(self: &Arc<Self>, desk_id: &str) {
        if self.closing() || self.held_after_restore() {
            return;
        }
        // A legacy link is not a switch turned off. Do not close waiting
        // mail, ask to enable communications or retry it on a stale channel.
        let Some(record) = linked::confirmed_record(&self.log, desk_id) else {
            return;
        };
        if record.paused {
            self.close_unsent(&record, Shut::Here);
            return;
        }
        let Some(takes) = self.links.takes(desk_id, linked::INBOX) else {
            return;
        };
        if !self.ask_if_owed(&record).await {
            return;
        }
        if let Some(shut) = self.comms_shut(desk_id) {
            if let Some(record) = linked::confirmed_record(&self.log, desk_id) {
                self.close_unsent(&record, shut);
            }
            return;
        }
        let waiting = self.outbox(desk_id).into_iter().filter(|item| {
            item.crossing == Some(InboxCrossing::Waiting) && item.state != InboxState::Closed
        });
        for item in waiting {
            if !takes {
                let to = self.name_of(&item.to);
                self.close_item(
                    &item.to,
                    &item.id,
                    InboxOutcome::Dropped,
                    Some(format!(
                        "{to} is on {}, whose Hotline is older and takes no items from teammates on other desks.",
                        record.shown()
                    )),
                );
                continue;
            }
            // In the last minutes of its three days it is the clock's to
            // close, and is never sent: a delivery then could land there as
            // this desk gives up on it.
            if item.ts + super::expire_after() - super::send_margin() <= now_ms() {
                continue;
            }
            let delivery = LinkedDelivery::Item(self.wire_item(&item));
            match self.deliver_over(desk_id, &delivery).await {
                Ok(said) => {
                    let said =
                        serde_json::from_value::<LinkedAnswer>(said).unwrap_or(LinkedAnswer {
                            delivery: LinkedLanded::Refused,
                            why: None,
                        });
                    if said.delivery == LinkedLanded::Later {
                        return;
                    }
                    self.crossed(&item, &said, &record.shown());
                }
                // Either side's switch went off meanwhile: the next pass closes it.
                Err(CallError::Offline | CallError::Off) => return,
                Err(CallError::Refused(why)) => {
                    eprintln!("[link] {desk_id} refused item {}: {why}", item.id);
                    let refused = LinkedAnswer {
                        delivery: LinkedLanded::Refused,
                        why: None,
                    };
                    self.crossed(&item, &refused, &record.shown());
                }
            }
        }
        if !self.send_receipts(desk_id).await || !self.fetch_pass(desk_id).await {
            return;
        }
        self.send_receipts(desk_id).await;
    }

    /// Sends `desk_id` each receipt it is owed for the items it sent here.
    /// False when the channel could not carry one.
    /// Deleted teammates' inboxes too: an item closed by a deletion is owed.
    async fn send_receipts(&self, desk_id: &str) -> bool {
        for persona in crate::paths::local_inboxes(self.log.root()) {
            for item in kept::of(&self.log, &persona) {
                if !from_desk(&item, desk_id) || !owed(fate_of(&item), item.far_told) {
                    continue;
                }
                let fate = fate_of(&item);
                let receipt = LinkedDelivery::Receipt(LinkedReceipt {
                    id: item.far_id.clone().unwrap_or_default(),
                    fate,
                });
                match self.deliver_over(desk_id, &receipt).await {
                    // Turned away by a switch that went off before this desk
                    // heard: still owed, and sent once both sides are on.
                    Err(CallError::Refused(why)) if why == linked::COMMS_OFF => return false,
                    Ok(_) | Err(CallError::Refused(_)) => {
                        self.change_item(&persona, &item.id, |kept| {
                            kept.far_told = Some(fate);
                            true
                        });
                    }
                    Err(CallError::Offline | CallError::Off) => return false,
                }
            }
        }
        true
    }

    /// Either side's "Allow cross-desk communications" is off: each item this
    /// desk's teammates sent `record`'s desk that has not been delivered
    /// there closes, saying so, as a link's end closes them, so nothing goes
    /// unexpectedly once the switch is on again. What was delivered already
    /// waits on that desk, and what it answers is told when both are on.
    pub(in crate::session) fn close_unsent(&self, record: &Record, shut: Shut) {
        let desk = record.shown();
        let why = match shut {
            Shut::Here => format!(
                "Cross-desk communications with {desk} were turned off on this desk before {desk} said it arrived."
            ),
            Shut::There => format!(
                "{desk} turned cross-desk communications with this desk off before it said it arrived."
            ),
        };
        for item in self.outbox(&record.desk_id) {
            if item.crossing != Some(InboxCrossing::Waiting) || item.state == InboxState::Closed {
                continue;
            }
            self.close_item(&item.to, &item.id, InboxOutcome::Dropped, Some(why.clone()));
            self.answer_refused(&item);
        }
    }

    /// An item kept here as it crosses: its allow-list and nothing else.
    /// What it answers is named by the other desk's own id for it, when it
    /// is one that desk sent; any other `reply_to` stays here.
    fn wire_item(&self, item: &InboxItem) -> LinkedItem {
        let reply_to = item.reply_to.as_ref().and_then(|id| {
            kept::of(&self.log, &item.from)
                .into_iter()
                .find(|kept| kept.id == *id && kept.from == item.to)
                .and_then(|kept| kept.far_id)
        });
        LinkedItem {
            id: item.id.clone(),
            from_persona_id: item.from.clone(),
            to: linked::split(&item.to)
                .map(|(_, persona)| persona.to_string())
                .unwrap_or_default(),
            title: item.title.clone(),
            body: item.body.clone(),
            wants: item.wants,
            waiting: item.waiting,
            reply_to,
            files: item.far_files.clone(),
        }
    }

    /// Moves an item this desk sent forward by the other desk's answer or
    /// receipt, never back, and never once it is closed.
    fn advance(&self, item: &InboxItem, to: InboxCrossing) -> bool {
        self.change_item(&item.to, &item.id, |kept| {
            let now = kept.crossing.map_or(0, rank);
            if kept.state == InboxState::Closed || kept.crossing.is_none() || rank(to) <= now {
                return false;
            }
            kept.crossing = Some(to);
            match to {
                InboxCrossing::In => moved(kept, InboxState::New, None, None, None),
                InboxCrossing::Held => kept.held_there_at = Some(now_ms()),
                // Let in there at once: the backstop counts from now.
                InboxCrossing::Fetching => {
                    kept.held_there_at.get_or_insert_with(now_ms);
                }
                InboxCrossing::Waiting => {}
            }
            true
        })
        .is_some()
    }

    /// The other desk's answer to an item's delivery.
    fn crossed(self: &Arc<Self>, item: &InboxItem, said: &LinkedAnswer, desk: &str) {
        match said.delivery {
            LinkedLanded::In => {
                self.advance(item, InboxCrossing::In);
            }
            LinkedLanded::Held => {
                self.advance(item, InboxCrossing::Held);
            }
            LinkedLanded::Fetching => {
                self.advance(item, InboxCrossing::Fetching);
            }
            LinkedLanded::Refused => {
                let why = self.refusal_words(item, said.why, desk);
                self.close_item(&item.to, &item.id, InboxOutcome::Dropped, Some(why));
                self.answer_refused(item);
            }
            LinkedLanded::Later => {}
        }
    }

    /// An answer, or the result of work, refused at the other desk's door or
    /// expired here unsent: the item it answers, which that desk sent, is
    /// owed `closed` once it is closed here, so that desk's copy closes too
    /// instead of waiting for ever on what will not come. A question back
    /// answers nothing.
    fn answer_refused(&self, refused: &InboxItem) {
        if refused.wants != InboxWants::Nothing {
            return;
        }
        let Some(answered) = refused.reply_to.as_deref() else {
            return;
        };
        self.change_item(&refused.from, answered, |kept| {
            if kept.from != refused.to || kept.far_id.is_none() || kept.far_closed {
                return false;
            }
            kept.far_closed = true;
            true
        });
    }

    /// Why the other desk refused an item, in this desk's words.
    fn refusal_words(&self, item: &InboxItem, why: Option<LinkedRefusal>, desk: &str) -> String {
        let to = self.name_of(&item.to);
        match why {
            Some(LinkedRefusal::Paused) => {
                format!("{desk} is not taking items from this desk right now.")
            }
            Some(LinkedRefusal::Sender) => {
                format!("{desk} does not know its sender as a teammate of this desk yet.")
            }
            Some(LinkedRefusal::Receiver) => format!("{to} is not on {desk} any more."),
            Some(LinkedRefusal::Full) => {
                format!("{desk} already holds as many items from this desk as it takes at once.")
            }
            Some(LinkedRefusal::Brake) => {
                format!("The two of you are paused or stopped at your brake on {desk}.")
            }
            Some(LinkedRefusal::Invalid) => format!("{desk} could not take it as it was."),
            Some(LinkedRefusal::Refused) | None => format!("{desk} refused it."),
        }
    }

    /// Waits, up to [`CROSSING_WAIT`] in all, for the other desk's answer to
    /// each item of one send for a linked teammate whose channel is open, and
    /// moves each answered one in `landed` to where it now stands, told to
    /// its sender by this result.
    pub(super) async fn wait_for_crossings(
        &self,
        targets: &[Persona],
        sent: &[Value],
        landed: &mut [super::held::Landed],
    ) {
        use super::held::Landed;
        let until = tokio::time::Instant::now() + CROSSING_WAIT;
        loop {
            let mut waiting = false;
            for (at, target) in targets.iter().enumerate() {
                if !matches!(landed[at], Landed::Away(_)) {
                    continue;
                }
                let Some((desk_id, _)) = linked::split(&target.id) else {
                    continue;
                };
                if !self.links.is_open(desk_id) {
                    continue;
                }
                let id = sent[at]["id"].as_str().unwrap_or_default();
                let Some(now) = kept::of(&self.log, &target.id)
                    .into_iter()
                    .find(|item| item.id == id)
                else {
                    continue;
                };
                let told = match (now.state, now.crossing) {
                    (InboxState::Closed, _) => {
                        Some(Landed::Refused(now.reason.clone().unwrap_or_default()))
                    }
                    (_, Some(InboxCrossing::In)) => Some(Landed::In),
                    // The card is on that desk, for the person there.
                    (_, Some(InboxCrossing::Held)) => Some(Landed::HeldThere(
                        target
                            .node
                            .as_ref()
                            .map_or_else(String::new, |node| node.name.clone()),
                    )),
                    (_, Some(InboxCrossing::Fetching)) => Some(Landed::Fetching(
                        target
                            .node
                            .as_ref()
                            .map_or_else(String::new, |node| node.name.clone()),
                    )),
                    _ => None,
                };
                match told {
                    Some(told) => {
                        let count = u32::try_from(now.receipts.len()).unwrap_or(u32::MAX);
                        self.change_item(&target.id, id, |kept| {
                            let moved = kept.sender_told < count;
                            kept.sender_told = kept.sender_told.max(count);
                            moved
                        });
                        landed[at] = told;
                    }
                    None => waiting = true,
                }
            }
            if !waiting || tokio::time::Instant::now() >= until {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Closes as expired each item for a teammate on a linked desk that has
    /// waited unsent for [`super::expire_after`], with Hotline's notice to
    /// its sender: it is never sent after. One held there for the person's
    /// card is that desk's to close, three days after it arrived there, by
    /// its `expired` receipt; this desk closes it only at
    /// [`super::held_there_backstop`] after that desk said it holds it, with
    /// a notice that says no word came, and never before this desk has
    /// listened a while since it started or woke ([`Room::listened`]): a
    /// desk back from a long sleep hears first what that desk has to say.
    /// So a desk that never comes back holds nothing waiting or held here
    /// for ever. One already in there waits on that desk, with no backstop:
    /// it may be taken there, and a taken item never expires. An answer or
    /// result closed so leaves the item it answered owing that desk
    /// `closed`.
    pub(super) fn expire_unsent(self: &Arc<Self>, now: i64) {
        let awaiting_space = self.awaiting_space();
        for id in crate::paths::linked_inboxes(self.log.root()) {
            if awaiting_space(&id) {
                continue;
            }
            for item in kept::of(&self.log, &id) {
                let due = match item.crossing {
                    Some(InboxCrossing::Waiting) => item.ts + super::expire_after(),
                    // Not before this desk has listened a while since it
                    // started or woke: that desk's word may be on its way.
                    Some(InboxCrossing::Held | InboxCrossing::Fetching) if !self.listened(now) => {
                        continue;
                    }
                    Some(InboxCrossing::Held | InboxCrossing::Fetching) => {
                        item.held_there_at.unwrap_or(item.ts) + super::held_there_backstop()
                    }
                    Some(InboxCrossing::In) | None => continue,
                };
                if item.state == InboxState::Closed || due > now {
                    continue;
                }
                let held = matches!(
                    item.crossing,
                    Some(InboxCrossing::Held | InboxCrossing::Fetching)
                );
                let desk = linked::split(&id)
                    .and_then(|(desk, _)| linked::confirmed_record(&self.log, desk))
                    .map_or_else(|| "Its desk".to_string(), |record| record.shown());
                let expired = self.change_item(&id, &item.id, |kept| {
                    if kept.state == InboxState::Closed || kept.crossing != item.crossing {
                        return false;
                    }
                    let why = if held {
                        format!("No word from {desk} in five days.")
                    } else {
                        format!("{desk} was not reached in three days.")
                    };
                    moved(
                        kept,
                        InboxState::Closed,
                        Some(why),
                        Some(InboxOutcome::Expired),
                        None,
                    );
                    true
                });
                let Some(expired) = expired else {
                    continue;
                };
                // An answer or result that never got there leaves the item
                // it answered owing `closed`, as one refused there does. One
                // held there, at the backstop, is a reply that did not ride
                // the grant. Most often the item it names was already closed
                // there, or wanted nothing (`send_core`'s `answer`), and the
                // `closed` that follows meets a closed item, or closes a note
                // as noted, and tells nobody. But an answer with files is
                // held there while the question it answers stays open there
                // (`held.rs`, `answer_settled`): then the `closed` closes that
                // question and tells its asker, once.
                self.answer_refused(&expired);
                if let Err(error) = self.notify_unsent(&expired, &desk, held) {
                    eprintln!("an unsent item's sender could not be told: {error}");
                }
            }
        }
    }

    /// Hotline's notice to the sender of an item its linked desk was never
    /// reached for, or that desk held and then said nothing more of: one
    /// item in its inbox that answers it and wants nothing. It says only
    /// what this desk knows.
    fn notify_unsent(
        self: &Arc<Self>,
        expired: &InboxItem,
        desk: &str,
        held: bool,
    ) -> Result<(), String> {
        if self.persona(&expired.from).is_err() {
            return Ok(());
        }
        // From the teammate it was for, as a notice is from whom it is about.
        let Ok(receiver) = self.participant(&expired.to) else {
            return Ok(());
        };
        let name = crate::session::links::shown(&receiver);
        let title = crate::fence::quoted(&expired.title);
        let (said, heading) = if expired.crossing == Some(InboxCrossing::Fetching) {
            (
                format!(
                    "Your item {title} to {name} was let in on {desk}, which was fetching its files from this desk, and there has been no word from {desk} in five days. Hotline closed it here."
                ),
                "No word",
            )
        } else if held {
            (
                format!(
                    "Your item {title} to {name} was held on {desk} for the person there to allow, and there has been no word from {desk} in five days. Hotline closed it here."
                ),
                "No word",
            )
        } else {
            (
                format!(
                    "Your item {title} to {name} was never delivered: {desk} was not reached in three days. Hotline closed it here, and it will not be sent again."
                ),
                "Not delivered",
            )
        };
        // Only an item that wanted something finishes an ask, and so only
        // it gets the turn the person reads (`inbox/asked.rs`).
        let tell = if super::asked::may_finish_ask(expired) {
            let what = if held {
                format!("that there was no word from {desk} about it")
            } else {
                format!("that it was never delivered to {name}")
            };
            format!(
                " You sent it for something the person asked of you: once everything you sent for it is finished, Hotline gives you a turn they read, and you tell them then, in one line, {what}."
            )
        } else {
            " Tell the person only if it is theirs to know.".to_string()
        };
        let body = format!(
            "This is Hotline's notice, not {name}'s words. {said} Nothing more comes of it unless you send it again.{tell}"
        );
        self.keep_notice(expired, &receiver, heading, body)
    }

    /// Hotline's notice to the sender of an item the other desk's receipt
    /// closed here as `expired`, or as `closed` when it wanted something:
    /// what an expiry at home tells, so a work thread, job or turn that
    /// stopped to wait on it is told. Worded from the code alone, in this
    /// desk's words; nothing of that desk's own is in it.
    fn notify_closed_there(
        self: &Arc<Self>,
        closed: &InboxItem,
        desk: &str,
        fate: LinkedFate,
    ) -> Result<(), String> {
        if self.persona(&closed.from).is_err() {
            return Ok(());
        }
        let Ok(receiver) = self.participant(&closed.to) else {
            return Ok(());
        };
        let name = crate::session::links::shown(&receiver);
        let title = crate::fence::quoted(&closed.title);
        let (said, heading) = if fate == LinkedFate::Expired
            && closed.crossing == Some(InboxCrossing::Fetching)
        {
            (
                format!(
                    "Your item {title} to {name} was let in on {desk}, but it expired there before its files had all arrived. Hotline closed it here."
                ),
                "Expired",
            )
        } else if fate == LinkedFate::Expired {
            (
                format!(
                    "Your item {title} to {name} was not let in or picked up on {desk} in three days, and expired there. Hotline closed it here."
                ),
                "Expired",
            )
        } else {
            (
                format!(
                    "Your item {title} to {name} was closed on {desk}, and no answer to it reached this desk. Hotline closed it here."
                ),
                "No answer",
            )
        };
        let tell = if super::asked::may_finish_ask(closed) {
            " You sent it for something the person asked of you: once everything you sent for it is finished, Hotline gives you a turn they read, and you tell them then, in one line, that no answer to it reached this desk.".to_string()
        } else {
            " Tell the person only if it is theirs to know.".to_string()
        };
        let body = format!(
            "This is Hotline's notice, not {name}'s words. {said} Nothing more comes of it unless you send it again.{tell}"
        );
        self.keep_notice(closed, &receiver, heading, body)
    }

    /// Keeps Hotline's notice `body` about `closed` in its sender's inbox
    /// and wakes it: one item that answers it, wants nothing and is marked
    /// as the desk's, from the teammate it was for, heard where an answer to
    /// it would have been. It is no teammate's message, so it counts on no
    /// brake.
    pub(super) fn keep_notice(
        self: &Arc<Self>,
        closed: &InboxItem,
        receiver: &Persona,
        heading: &str,
        body: String,
    ) -> Result<(), String> {
        let mut notice = super::item(
            receiver,
            &ThreadId::dm(&closed.from),
            &closed.from,
            title_of(&format!("{heading}: {}", closed.title))?,
            body,
            InboxWants::Nothing,
        );
        notice.notice = Some(InboxNotice::Expired);
        notice.reply_to = Some(closed.id.clone());
        notice.about = self.reply_about(closed);
        moved(&mut notice, InboxState::New, None, None, None);
        notice.sender_told = 1;
        self.keep_item(&notice)?;
        self.arrived(&notice);
        Ok(())
    }

    // -----------------------------------------------------------------
    // The receiving desk
    // -----------------------------------------------------------------

    /// A linked desk's item for one of this desk's teammates, at the one
    /// door: `desk_id` is the desk the channel proved. Answered `in`,
    /// `held` for the person's card here, or `refused` with why.
    pub(crate) async fn receive_linked_item(
        self: &Arc<Self>,
        desk_id: &str,
        wire: LinkedItem,
    ) -> Result<Value, String> {
        let refused = |why| Ok(answer(LinkedLanded::Refused, Some(why)));
        linked::confirmed_record(&self.log, desk_id)
            .ok_or("This desk is not linked with that one.")?;
        // Held after a restore of a file this desk did not make, an item
        // waits on the desk that sent it, which keeps it and sends it again.
        if self.held_after_restore() {
            return Ok(answer(LinkedLanded::Later, None));
        }
        // An item at the door is settled before the switch moves, so none
        // checked before it lands after it.
        let _door = self.linked_door.lock().await;
        // This side's switch off answers `paused` before anything here is
        // looked at: whether a receiver exists, where an item sent before
        // stands. Off tells that desk nothing but that it is off.
        if linked::confirmed_record(&self.log, desk_id).is_none_or(|record| record.paused) {
            return refused(LinkedRefusal::Paused);
        }
        let plain_title = crate::fence::one_line(&wire.title);
        if !linked::valid_persona_id(&wire.id)
            || !linked::valid_persona_id(&wire.from_persona_id)
            || !linked::valid_persona_id(&wire.to)
            || plain_title.is_empty()
            || wire.title.chars().count() > super::TITLE_CHARS
            || wire.body.chars().count() > super::super::TEAMMATE_MESSAGE_MAX
        {
            return refused(LinkedRefusal::Invalid);
        }
        // Its files as this desk's caps allow, each name made plain here;
        // more than that, and the item is refused whole.
        let Some(files) = super::fetch::declared(&wire.files) else {
            return refused(LinkedRefusal::Invalid);
        };
        let from = linked::qualified(desk_id, &wire.from_persona_id);
        let Ok(receiver) = self.persona(&wire.to) else {
            return refused(LinkedRefusal::Receiver);
        };
        // A desk restarting takes nothing new, and says not now rather than
        // no, so the sending desk keeps the item and sends it again.
        let Ok(_working) = self.working() else {
            return Ok(answer(LinkedLanded::Later, None));
        };
        // The same item sent again, its answer lost: as it stands, kept
        // once, whatever has changed here since, so the two desks never
        // disagree about whether it arrived.
        if let Some(kept) = kept::of(&self.log, &receiver.id)
            .into_iter()
            .find(|kept| kept.from == from && kept.far_id.as_deref() == Some(wire.id.as_str()))
        {
            return Ok(answer(
                if kept.fetching && kept.state != InboxState::Closed {
                    LinkedLanded::Fetching
                } else if kept.held {
                    LinkedLanded::Held
                } else {
                    LinkedLanded::In
                },
                None,
            ));
        }
        let on_roster = self.links.roster(desk_id).is_some_and(|roster| {
            roster
                .iter()
                .any(|teammate| teammate.persona_id == wire.from_persona_id)
        });
        if !on_roster {
            return refused(LinkedRefusal::Sender);
        }
        let open_from_desk: usize = crate::room::roster(&self.log)
            .iter()
            .flat_map(|persona| kept::of(&self.log, &persona.id))
            .filter(|kept| {
                from_desk(kept, desk_id)
                    && kept.state != InboxState::Closed
                    && (kept.held || kept.state.unread())
            })
            .count();
        let held_for_receiver = kept::of(&self.log, &receiver.id)
            .iter()
            .filter(|kept| {
                from_desk(kept, desk_id) && kept.held && kept.state != InboxState::Closed
            })
            .count();
        if open_from_desk >= DESK_MOST || held_for_receiver >= HELD_FROM_DESK_MOST {
            return refused(LinkedRefusal::Full);
        }
        if crate::paths::thread_key(&from, &receiver.id)
            .and_then(|key| self.brake(&key))
            .is_some()
        {
            return refused(LinkedRefusal::Brake);
        }
        // What it answers or follows up on is an item this desk sent that
        // teammate; any other id makes it a new item, which meets the card.
        let reply_to = wire.reply_to.filter(|id| {
            kept::of(&self.log, &from)
                .iter()
                .any(|sent| sent.id == *id && sent.from == receiver.id && sent.notice.is_none())
        });
        let sending = Sending {
            to: vec![receiver.id.clone()],
            title: Some(wire.title),
            message: wire.body,
            wants: Some(wire.wants),
            waiting: wire.waiting,
            about: None,
            reply_to,
            files: Vec::new(),
        };
        let origin = Origin::Linked {
            far_id: wire.id.clone(),
            files,
        };
        let made = match self
            .send_core(&from, &ThreadId::dm(&from), &sending, None, &origin)
            .await
        {
            Ok(made) => made,
            Err(why) => {
                eprintln!("[link] an item from {desk_id} was refused: {why}");
                return refused(LinkedRefusal::Refused);
            }
        };
        let id = made.sent[0]["id"].as_str().unwrap_or_default().to_string();
        // Let in by an Always with files to fetch, it is not in yet.
        let fetching = kept::of(&self.log, &receiver.id)
            .iter()
            .any(|kept| kept.id == id && kept.fetching);
        let (landed, told) = if fetching {
            (LinkedLanded::Fetching, LinkedFate::Fetching)
        } else if made.landed[0] == super::held::Landed::Held {
            (LinkedLanded::Held, LinkedFate::Held)
        } else {
            (LinkedLanded::In, LinkedFate::In)
        };
        self.change_item(&receiver.id, &id, |kept| {
            kept.far_told = Some(told);
            true
        });
        Ok(answer(landed, None))
    }

    /// A linked desk's receipt for an item this desk sent there: moves it
    /// forward once, and tells its sender when it closes it unanswered. One
    /// for an item this desk never sent that desk changes nothing.
    pub(crate) fn linked_receipt(
        self: &Arc<Self>,
        desk_id: &str,
        receipt: &LinkedReceipt,
    ) -> Result<Value, String> {
        let item = self
            .outbox(desk_id)
            .into_iter()
            .find(|item| item.id == receipt.id && item.crossing.is_some())
            .ok_or("This desk sent no such item.")?;
        let desk = linked::confirmed_record(&self.log, desk_id)
            .map_or_else(String::new, |record| record.shown());
        // The teammate there by its own name: each sentence names the desk.
        let to = self
            .participant(&item.to)
            .map_or_else(|_| self.name_of(&item.to), |there| there.name);
        // The item as this receipt closed it; none when it was closed before.
        let close = |outcome, why: String| {
            self.change_item(&item.to, &item.id, |kept| {
                if kept.state == InboxState::Closed {
                    return false;
                }
                moved(kept, InboxState::Closed, Some(why), Some(outcome), None);
                true
            })
        };
        let closed = match receipt.fate {
            LinkedFate::In => {
                self.advance(&item, InboxCrossing::In);
                None
            }
            LinkedFate::Held => {
                self.advance(&item, InboxCrossing::Held);
                None
            }
            LinkedFate::Fetching => {
                self.advance(&item, InboxCrossing::Fetching);
                None
            }
            LinkedFate::Declined => close(
                InboxOutcome::Dropped,
                format!("{desk} reports that the person there declined it: {to} never saw it."),
            ),
            // Let in there, and dropped before its files had all arrived.
            LinkedFate::Dropped if item.crossing == Some(InboxCrossing::Fetching) => close(
                InboxOutcome::Dropped,
                format!(
                    "It was dropped on {desk} while its files were being fetched from here, before {} saw it.",
                    self.participant(&item.to)
                        .map_or_else(|_| to.clone(), |persona| persona.name)
                ),
            ),
            LinkedFate::Dropped => close(
                InboxOutcome::Dropped,
                format!("It was dropped on {desk} before {to} saw it."),
            ),
            // A note closed there once read: the end it wanted.
            LinkedFate::Closed if item.wants == InboxWants::Nothing => {
                close(InboxOutcome::Noted, format!("{to} closed it on {desk}."))
            }
            // Closed with what it wanted never come: this desk knows only
            // that no answer reached it, which may be its own door's doing.
            LinkedFate::Closed => close(
                InboxOutcome::Noted,
                format!("It was closed on {desk}, and no answer to it reached this desk."),
            ),
            LinkedFate::Expired if item.crossing == Some(InboxCrossing::Fetching) => close(
                InboxOutcome::Expired,
                format!(
                    "It was let in on {desk}, and expired there before its files had all arrived."
                ),
            ),
            LinkedFate::Expired => close(
                InboxOutcome::Expired,
                format!("Nobody let it in or picked it up on {desk} in three days."),
            ),
            LinkedFate::Combined => close(
                InboxOutcome::Combined,
                format!(
                    "{to} combined it with another item on {desk}: what comes of that one answers it."
                ),
            ),
            LinkedFate::Stopped => close(
                InboxOutcome::Dropped,
                format!(
                    "{desk} reports that the person there stopped the work it was taken into: their decision on their desk. Do not send it again unless the person asks."
                ),
            ),
        };
        // Expired there, or closed there with what it wanted never come, its
        // sender hears Hotline's notice as an expiry at home tells it: once,
        // by the receipt that closed it here. A note closed there once read
        // is the end it wanted, and one combined there into another is
        // answered by what comes of that one: neither tells anybody.
        let tells = match receipt.fate {
            LinkedFate::Expired => true,
            LinkedFate::Closed => closed
                .as_ref()
                .is_some_and(|closed| closed.wants != InboxWants::Nothing),
            _ => false,
        };
        if let Some(closed) = closed.filter(|_| tells)
            && let Err(error) = self.notify_closed_there(&closed, &desk, receipt.fate)
        {
            eprintln!("a linked item's sender could not be told: {error}");
        }
        Ok(Value::Null)
    }

    // -----------------------------------------------------------------
    // The person's switch, and the link's end
    // -----------------------------------------------------------------

    /// Turns this desk's side of "Allow cross-desk communications" with
    /// `desk_id` off or on. Off takes that desk's teammates' cards down;
    /// what is held stays held, and every Always stays; it stops each fetch
    /// of an item let in here and lets go of what was fetched; and what this
    /// desk had not yet delivered there closes. On wakes what is held, so
    /// its cards are back at once, starts each fetch again, and, unless
    /// `quiet` or that side is on already, asks that desk to turn its side
    /// on too (`links/comms.rs`). On also settles an ask from that desk:
    /// the person said yes by turning it on. An item at the door is settled
    /// before the switch moves, so none checked before it lands after it;
    /// the door is held only while the record is written, never while
    /// anything is fetched or let go of.
    pub(crate) async fn take_messages(
        &self,
        desk_id: &str,
        on: bool,
        quiet: bool,
    ) -> Result<(), String> {
        self.take_messages_pinned(desk_id, None, on, quiet).await
    }

    pub(crate) async fn take_messages_pinned(
        &self,
        desk_id: &str,
        key: Option<&str>,
        on: bool,
        quiet: bool,
    ) -> Result<(), String> {
        // Nothing to ask of a side that is on. One whose no still stands
        // there (its day) is asked once that day is over (`ask_if_owed`
        // waits); the person's own side turns on all the same.
        let ask = self.links.theirs(desk_id) != Some(LinkSide::On);
        {
            let _door = self.linked_door.lock().await;
            linked::confirmed_record(&self.log, desk_id)
                .ok_or("This desk is not linked with that one.")?;
            linked::update_pinned(&self.log, desk_id, key, |record| {
                let before = record.clone();
                if on && record.paused {
                    record.asking = !quiet && ask;
                }
                if on {
                    record.asked_at = None;
                    record.declined_at = None;
                } else {
                    record.asking = false;
                    record.ask_open = false;
                }
                record.paused = !on;
                *record != before
            })?;
        }
        self.links.nudge(desk_id);
        if on {
            self.linked_wake.notify_waiters();
        } else {
            self.settle_desk_collaboration(desk_id);
            self.stop_fetches(desk_id);
            if let Some(record) = linked::confirmed_record(&self.log, desk_id) {
                self.close_unsent(&record, Shut::Here);
            }
        }
        if let Some(room) = self.this() {
            room.forward_to(desk_id);
        }
        Ok(())
    }

    /// Whether the person turned off taking items from `desk_id` here.
    pub(in crate::session) fn paused_link(&self, desk_id: &str) -> bool {
        linked::confirmed_record(&self.log, desk_id).is_some_and(|record| record.paused)
    }

    /// A teammate here was deleted: every open item linked desks sent it,
    /// held, fetching or in its inbox, closes as dropped, what was fetched
    /// for it is let go of, and each desk is owed its receipt.
    pub(in crate::session) fn close_linked_items_of(&self, persona_id: &str) {
        let mut desks = Vec::new();
        for item in kept::of(&self.log, persona_id) {
            let Some((desk, _)) = linked::split(&item.from) else {
                continue;
            };
            if item.far_id.is_none() || item.state == InboxState::Closed {
                continue;
            }
            self.close_item(
                persona_id,
                &item.id,
                InboxOutcome::Dropped,
                Some("Its receiver was deleted from this desk.".into()),
            );
            self.let_go_of_files(&item.id);
            if item.held {
                self.held_expired(&item);
            }
            if !desks.iter().any(|known| known == desk) {
                desks.push(desk.to_string());
            }
        }
        if let Some(room) = self.this() {
            for desk in desks {
                room.forward_to(&desk);
            }
        }
    }

    /// The link with `desk_id` ended: every item this desk kept for its
    /// teammates, still open, closes as dropped, its sender told why at its
    /// next turn.
    pub(in crate::session) fn close_linked_outbox(&self, desk_id: &str, desk_name: &str) -> bool {
        let why = format!("{desk_name} isn't linked any more.");
        let mut closed = true;
        for item in self.outbox(desk_id) {
            if item.state != InboxState::Closed {
                closed &=
                    self.close_item(&item.to, &item.id, InboxOutcome::Dropped, Some(why.clone()));
            }
        }
        closed
    }

    /// The link with `desk_id` ended: every item this desk kept for its
    /// teammates closes, and every open item from them here closes, held
    /// ones included, unseen. A new binding must wait if any write failed.
    pub(in crate::session) fn close_linked_inbox(&self, desk_id: &str, desk_name: &str) -> bool {
        let mut closed = self.close_linked_outbox(desk_id, desk_name);
        let why = format!("{desk_name} isn't linked any more.");
        for persona in crate::room::roster(&self.log) {
            for item in kept::of(&self.log, &persona.id) {
                if from_desk(&item, desk_id) && item.state != InboxState::Closed {
                    closed &= self.close_item(
                        &persona.id,
                        &item.id,
                        InboxOutcome::Dropped,
                        Some(why.clone()),
                    );
                    if item.held {
                        self.held_expired(&item);
                    }
                }
            }
        }
        closed
    }
}
