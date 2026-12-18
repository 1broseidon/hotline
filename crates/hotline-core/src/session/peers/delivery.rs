//! What one teammate needs to ask another to work: nothing when the other
//! has no more access than it, else the person's Always in force for the
//! direction, or the person's card, "Goldie is asking Huck for work",
//! answered Allow (this request), Always (this direction, where the
//! receiver stands: `session/consent.rs`) or Deny. A receiver on another
//! agent sets its own access, which Hotline cannot see, so asking one
//! raises the card too, unless the sender has the whole machine. A held
//! inbox item's card stands until the person answers it or the item
//! expires; a request that is no inbox item waits ten minutes.

use super::*;
use crate::session::{new_id, now_ms};
use std::fmt::Write as _;

/// Where a request up in access was made: the thread it was said in (a
/// call's card is the call's), the inbox item whose quiet turn said it,
/// which its card names, and the held item it is, when it is one, whose
/// card keeps its id each time it is raised on the same footing.
#[derive(Default)]
pub(in crate::session) struct Asked<'a> {
    pub(in crate::session) thread: Option<&'a crate::contract::ThreadId>,
    pub(in crate::session) prompted: Option<String>,
    pub(in crate::session) item: Option<&'a str>,
}

/// Why a request up in access did not go through, in words; whether that
/// was the person's own no on its card, the one refusal a sender is told
/// not to route around; whether the card was only taken down, by a lease
/// that ended, a restart or the receiver moving, which raises it again
/// while a held item still waits on it; and whether it waits on the person
/// or its desk rather than a moment: messages from that desk off, or its
/// cards all up.
#[derive(Debug)]
pub(in crate::session) struct Refused {
    pub(in crate::session) why: String,
    pub(in crate::session) declined: bool,
    pub(in crate::session) again: bool,
    pub(in crate::session) until_woken: bool,
}

impl Refused {
    /// A card taken down by something other than the person's answer.
    fn again(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            declined: false,
            again: true,
            until_woken: false,
        }
    }

    /// No card for now from a linked desk, until the person turns its
    /// messages on or one of its cards is answered.
    fn until_woken(why: impl Into<String>) -> Self {
        Self {
            until_woken: true,
            ..Self::again(why)
        }
    }
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Self {
            why,
            declined: false,
            again: false,
            until_woken: false,
        }
    }
}

impl From<Refused> for String {
    fn from(refused: Refused) -> Self {
        refused.why
    }
}

impl Room {
    /// Checks the directional collaboration policy before anything is handed
    /// to the recipient ([`Room::collaboration_granted`]): a recipient with no
    /// more access than the caller needs nothing; one with more needs the
    /// person's Always in force for this direction, or their answer on a
    /// card raised for this request, or joined when one is up already for
    /// the direction, and tied to the two live capability leases.
    pub(in crate::session) async fn authorize_collaboration(
        self: &Arc<Self>,
        caller: &Persona,
        target: &Persona,
        caller_capability: &CapabilityLease,
        target_capability: &CapabilityLease,
        asked: Asked<'_>,
    ) -> Result<(), Refused> {
        let Asked {
            thread: origin,
            prompted,
            item,
        } = asked;
        caller_capability.check().map_err(Refused::again)?;
        target_capability.check().map_err(Refused::again)?;
        // Discovery ran before these leases were captured. Re-read both
        // policies so an old Whole machine snapshot cannot authorize a
        // request under a newer workspace-only generation.
        let caller = self.participant(&caller.id)?;
        let target = self.persona(&target.id)?;
        caller_capability.check().map_err(Refused::again)?;
        target_capability.check().map_err(Refused::again)?;
        let scope = self.peers.scope(&caller.id, &target.id);
        // While the person takes nothing from a linked desk, nothing of its
        // lets anything in here, an Always included: its items wait, with no
        // card up, until they turn it on again.
        if let Some((desk, _)) = linked::split(&caller.id)
            && self.paused_link(desk)
        {
            return Err(Refused::until_woken(
                "The person is not taking items from that desk right now.",
            ));
        }
        if self.collaboration_granted(&caller, &target) {
            return Ok(());
        }
        // A held item's card keeps one id each time it is raised on the
        // same footing, so a card raised again after a Stop or a restart
        // stands in the same place, pending, as it was. The footing is in
        // the id: a receiver that moved is asked in new words on a new
        // card, and an answer to the old words, which carries only the old
        // id, finds nothing waiting rather than recording on the new footing.
        let footing = crate::session::consent::footing(&target);
        let request_id = format!(
            "{COLLAB_REQUEST_PREFIX}{}",
            item.map_or_else(new_id, |item| format!("{item}@{footing}"))
        );
        let agent = crate::session::consent::another_agent(&target).then(|| {
            crate::driver::acp::registry::name_of(self.log.root(), &target.backend_id)
                .unwrap_or_else(|| target.backend_id.clone())
        });
        let elsewhere = crate::session::consent::allowed_elsewhere(
            &self.log.load(&StreamId::Room),
            &caller.id,
            &target,
        );
        let again = (!elsewhere.is_empty()).then(|| {
            crate::session::consent::asked_again_words(self.log.root(), &target, &elsewhere)
        });
        // The names are the desk's own records of the two teammates; only
        // the title is the sender's.
        let desk = caller.node.as_ref().map(|node| node.name.clone());
        let carried = item.and_then(|item| {
            crate::store::inbox::of(&self.log, &target.id)
                .into_iter()
                .find(|kept| kept.id == item)
        });
        let mut title = collaboration_title(
            &caller.name,
            desk.as_deref(),
            &target,
            agent.as_deref(),
            again.as_deref(),
        );
        // The person is told what the item would bring with it.
        if let Some(carried) = carried.as_ref().filter(|carried| !carried.files.is_empty()) {
            let count = carried.files.len();
            let _ = write!(
                title,
                " The item carries {count} file{}, {}.",
                if count == 1 { "" } else { "s" },
                crate::sent::size_text(carried.files_bytes)
            );
        }
        let ask = TeammateAsk {
            from_id: caller.id.clone(),
            from_name: caller.name.clone(),
            to_id: target.id.clone(),
            to_name: target.name.clone(),
            desk,
            titles: Vec::new(),
            asks: 0,
        };
        // The card is the person's, on the desk whose teammate would do the
        // work: the caller's tape, or the recipient's when the caller lives
        // on a linked desk and has no tape here. A call's card is the call's.
        let card_on = if caller.node.is_some() {
            target.id.clone()
        } else {
            caller.id.clone()
        };
        let home = origin
            .filter(|thread| {
                caller.node.is_none() && thread.kind == crate::contract::ThreadKind::Call
            })
            .cloned()
            .unwrap_or_else(|| crate::contract::ThreadId::dm(&card_on));
        let Some(waiting) = self.peers.wait(CollaborationRequest {
            request_id,
            card_on,
            caller_id: caller.id.clone(),
            target_id: target.id.clone(),
            title,
            ask,
            home,
            footing,
            caller_capability: caller_capability.clone(),
            target_capability: target_capability.clone(),
            scope,
            from_item: prompted,
            item: item.map(str::to_string),
            item_title: carried.and_then(|carried| super::ask_title(&carried.title)),
        }) else {
            return Err(Refused::until_woken(
                "As many cards from that desk as it may have up at once are up already.",
            ));
        };
        let _wait_guard = CollaborationWaitGuard {
            room: Arc::downgrade(self),
            request_id: waiting.request_id.clone(),
            ticket: waiting.ticket,
        };
        // Raised or joined, the card is written as it stands now, every
        // request behind it counted, so its answer never covers an ask it
        // does not say.
        self.write_collaboration_card(&waiting.request_id);
        // A held item waits on its card for as long as it is held, three
        // days at most (`inbox/clock.rs`), and at most five wait between
        // two teammates. A request that is no inbox item has neither bound,
        // so it waits ten minutes, as every card did before held items.
        let answer = if item.is_some() {
            waiting.answer.await
        } else {
            match tokio::time::timeout(crate::session::HUMAN_DEADLINE, waiting.answer).await {
                Ok(answer) => answer,
                Err(_) => {
                    return Err("The collaboration request expired before it was answered."
                        .to_string()
                        .into());
                }
            }
        };
        let Ok(decision) = answer else {
            return Err(Refused::again("The collaboration request was cancelled."));
        };
        caller_capability.check().map_err(Refused::again)?;
        target_capability.check().map_err(Refused::again)?;
        if !self.peers.scope_current(&caller.id, &target.id, scope) {
            return Err(Refused::again(
                "That collaboration approval expired before work started.",
            ));
        }
        match decision {
            // This request only: the next one up in access asks again.
            CollaborationDecision::Once => Ok(()),
            CollaborationDecision::Permanent => {
                let target = self.persona(&target.id)?;
                if !self.collaboration_granted(&caller, &target) {
                    return Err(Refused::again(
                        "That collaboration grant was revoked before work started.",
                    ));
                }
                Ok(())
            }
            CollaborationDecision::Deny => Err(Refused {
                why: format!(
                    "The operator denied {}'s request to ask {} to work.",
                    crate::session::links::shown(&caller),
                    target.name
                ),
                declined: true,
                again: false,
                until_woken: false,
            }),
            CollaborationDecision::TakenDown => Err(Refused::again(
                "The card was taken down before the person answered it.",
            )),
            CollaborationDecision::Stopped => Err(super::STOPPED_BY_THE_PERSON.to_string().into()),
        }
    }

    /// The person's Always for `sender_id` to hand `target_id` work, where
    /// it stands now, as their answer on its card records it: the fixture
    /// for a test that starts from a standing grant.
    #[cfg(test)]
    pub(crate) fn allow_sender(&self, target_id: &str, sender_id: &str) -> Result<(), String> {
        let target = self.persona(target_id)?;
        crate::session::consent::grant(
            &self.log,
            sender_id,
            target_id,
            &crate::session::consent::footing(&target),
        )
    }

    /// The card waiting as `request_id`, written again as it stands: who
    /// asks whom, and every ask its answer is for. Nothing when it is no
    /// longer waiting: its decision is what was written last.
    pub(in crate::session) fn write_collaboration_card(&self, request_id: &str) {
        let _writing = lock(&self.peers.card_writes);
        if let Some((card_on, home, card)) = self.peers.pending_card(request_id) {
            self.write_home(&card_on, &home, &card);
        }
    }

    /// A card written by this room, superseding the pending card with one
    /// operator decision. The event stays on the caller's tape so the owner
    /// of the request can see what authority was delegated.
    pub(in crate::session) fn write_collaboration_decision(
        &self,
        wait: &CollaborationWait,
        decision: &str,
        option_name: &str,
    ) {
        let _writing = lock(&self.peers.card_writes);
        self.write(
            &wait.card_on,
            &TranscriptEvent::Permission {
                from: None,
                id: format!("perm:{}", wait.request_id),
                ts: now_ms(),
                request_id: wait.request_id.clone(),
                title: wait.title.clone(),
                options: collaboration_options(),
                decision: Some(decision.to_string()),
                decided_option_name: Some(option_name.to_string()),
                from_item: wait.from_item.clone(),
                teammate_ask: Some(wait.teammate_ask()),
            },
        );
    }

    /// The wait behind a card, taken by the one whose tape the card is on.
    pub(in crate::session) fn take_collaboration_wait(
        &self,
        request_id: &str,
        card_on: &str,
    ) -> Option<CollaborationWait> {
        self.peers.take_wait(request_id, card_on)
    }

    /// Whether `caller` may ask `target` to work without the person's card:
    /// when `target` has no more access than `caller`, it gains nothing a
    /// card would guard, so nothing asks; up in access, or to a teammate on
    /// another agent from one without the whole machine
    /// ([`crate::session::consent::asks_the_person`]), only the person's
    /// Always in force where `target` stands now lets it through unasked,
    /// a question and work alike.
    /// Whether `desk_id` belongs to the same Space as this desk (confirmed
    /// link bound to the current Space and listed in active `members.desks`).
    pub(in crate::session) fn in_same_space(&self, desk_id: &str) -> bool {
        let Some(record) = crate::linked::confirmed_record(&self.log, desk_id) else {
            return false;
        };
        let Some(space) = crate::spaces::current(&self.log) else {
            return false;
        };
        if !record.confirmed_in(Some(&space)) {
            return false;
        }
        let Some(key) = record.key.as_deref() else {
            return false;
        };
        let verify = &crate::remote::members::verify;
        if let Ok(Some(snap)) = crate::members::load_snapshot(&self.log, verify) {
            return snap.members.iter().any(|member| member.key == key);
        }
        crate::members::members(&self.log, verify)
            .ok()
            .flatten()
            .is_some_and(|members| members.desks.iter().any(|desk| desk.subject.key == key))
    }

    pub(in crate::session) fn collaboration_granted(
        &self,
        caller: &Persona,
        target: &Persona,
    ) -> bool {
        // Same-Space cross-desk pairs use the same escalation check as local
        // teammates (`asks_the_person`). External non-Space links still require
        // a first-contact card.
        let same_space = caller
            .node
            .as_deref()
            .is_none_or(|desk_id| self.in_same_space(desk_id));
        if same_space && !crate::session::consent::asks_the_person(caller, target) {
            return true;
        }
        crate::session::consent::in_force(
            &self.log.load(&StreamId::Room),
            &caller.id,
            &target.id,
            &crate::session::consent::footing(target),
        )
    }

    pub(in crate::session) fn settle_collaboration(&self, persona_id: &str) {
        for wait in self.peers.settle_waits(persona_id) {
            self.write_collaboration_decision(&wait, "expired", "Expired unanswered");
            wait.decide(CollaborationDecision::TakenDown);
        }
        self.settle_invalid_collaboration();
    }

    /// The person stopped two teammates' exchange: a first-contact card up
    /// between them is expired with it, and what waited on it is dropped.
    pub(in crate::session) fn settle_pair_collaboration(&self, a: &str, b: &str) {
        for wait in self.peers.settle_pair_waits(a, b) {
            self.write_collaboration_decision(&wait, "expired", "Expired unanswered");
            wait.decide(CollaborationDecision::Stopped);
        }
    }

    /// The person turned off taking items from a linked desk: each card
    /// its teammates have up is taken down, and what waited on it stays
    /// held, to be asked again once they turn it on.
    pub(in crate::session) fn settle_desk_collaboration(&self, desk: &str) {
        for wait in self.peers.settle_desk_waits(desk) {
            self.write_collaboration_decision(&wait, "expired", "Expired unanswered");
            wait.decide(CollaborationDecision::TakenDown);
        }
    }

    pub(in crate::session) fn settle_invalid_collaboration(&self) {
        for wait in self.peers.settle_invalid_waits() {
            self.write_collaboration_decision(&wait, "expired", "Expired unanswered");
            wait.decide(CollaborationDecision::TakenDown);
        }
    }

    pub(in crate::session) fn settle_all_collaboration(&self) {
        for wait in self.peers.settle_all_waits() {
            self.write_collaboration_decision(&wait, "expired", "Expired unanswered");
            wait.decide(CollaborationDecision::TakenDown);
        }
    }
}
