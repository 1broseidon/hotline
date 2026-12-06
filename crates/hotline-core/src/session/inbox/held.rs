//! A `send` whose item needs the person's first-contact card
//! (`docs/design/agent-inbox.md`, The tools): the item is held, a task of its
//! own waits on the card and lets it in or drops it, and the `send` itself
//! waits a little while for that answer, so the teammate's one message about
//! it is true: in their inbox, declined, or not sent yet.
//!
//! The card waits for the person, one per direction: a second item from the
//! same sender to the same receiver joins the card up already, and its
//! answer is each one's. A card taken down by anything but the person's
//! answer (a lease that ended, a restart, the receiver moving) is raised
//! again while the item is still held and both teammates exist. A held item
//! is dropped only by the person's Deny, their Stop of the pair, either
//! teammate deleted, the sender's desk unlinked, or its expiry three days
//! after it was sent (`inbox/clock.rs`). At most [`HELD_MOST`] wait on the
//! person per direction.

use super::{IN_INBOX, Room, SAY_WHAT_YOU_ASKED, lock, moved, topics};
use crate::contract::{InboxItem, InboxOutcome, InboxState, Persona};
use serde_json::{Value, json};
use std::sync::Arc;

/// How long a `send` that raised a first-contact card waits for the
/// person's answer before it returns with the item still held. A teammate
/// told at once that its item waits on a card told the person it was sent
/// anyway, beside the card: one message, and a false one. Waiting lets the
/// result say what happened. Each agent bounds a tool call on its own
/// clock, and the shortest is Codex's, 60 seconds for an MCP server's tool
/// unless its config says otherwise (`tool_timeout_sec`, which Hotline does
/// not set); Claude Code allows hours, and Hotline Agent calls in process
/// with no bound. Under 60 with room for the answer to land is 45.
const HELD_SEND_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

/// The most items from one teammate to another that wait on the person's
/// card at once: past it a `send` is refused at once, nothing staged.
pub(super) const HELD_MOST: usize = 5;

/// How long a held item's task waits before raising its card again after
/// it was taken down, so a teammate whose authority is being replaced has
/// it back first.
const RAISE_AGAIN_AFTER: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(20)
} else {
    std::time::Duration::from_secs(1)
};

/// How long a held item from a linked desk waits without a card, messages
/// from that desk being off or its cards all up, before it asks again by
/// itself. The switch turned on, or one of that desk's items answered,
/// wakes it sooner; this is only the floor for a wake it missed.
const WAIT_ON_DESK: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(2)
} else {
    std::time::Duration::from_secs(30)
};

/// Where one item a send made stands when its result is written.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::session) enum Landed {
    /// In the receiver's inbox.
    In,
    /// Held for the person's first-contact card, still unanswered.
    Held,
    /// For a teammate on the linked desk named: delivered there, and held
    /// for the card of the person at that desk, still unanswered.
    HeldThere(String),
    /// For a teammate on the linked desk named: let in there, and that desk
    /// is fetching its files from this one.
    Fetching(String),
    /// The person answered the card no: closed as dropped, unseen.
    Declined,
    /// Closed as dropped, unseen, for this reason: the card was taken down
    /// unanswered, or the item could not be let in.
    Refused(String),
    /// For a teammate on the linked desk named: kept here, not delivered,
    /// because that desk is away or has not answered yet.
    Away(String),
}

/// What a send's result says of the items held for a card still
/// unanswered when the wait ran out, to `names`: not sent, and what to say
/// of it, which on a call is nothing, as the call says the card itself.
fn held_note(names: &str, on_call: bool) -> String {
    let say = if on_call {
        "This turn is on a call, and the call announces the card itself: do not describe the card or read it out, and say at most that you are waiting for their answer.".to_string()
    } else {
        format!(
            "Say one short line that a card needs their answer before you can do what this was for, such as \"A card needs your answer before I can ask {names}.\", and nothing else about it."
        )
    };
    format!(
        "Nothing was sent to {names} yet: the person has not yet allowed you to reach them, and a card asks them. Do not say it was sent or delivered. {say} It goes to {names} by itself once they allow it, and you are told at the start of your next turn; do not send it again. If the person asks where it stands, `read_inbox` with list `sent` says."
    )
}

/// What a send's result says of an item for `name` held on the linked desk
/// `desk` for the card of the person there. That card is not on this desk,
/// so the person here is not told to answer it.
fn held_there_note(name: &str, desk: &str) -> String {
    format!(
        "{name} has not seen it yet: it is on {desk}, waiting for the person on {desk} to allow it on a card there. That card is not on this desk, so do not tell the person here that a card needs their answer. If you say anything of it, say in one line that it waits on the person on {desk}. It goes to {name} by itself once they allow it, and you are told at the start of a later turn; do not send it again."
    )
}

/// What a send's result says of an item for `name` let in on the linked
/// desk `desk`, which is fetching its files from this desk.
fn fetching_note(name: &str, desk: &str) -> String {
    format!(
        "{name} has not seen it yet: it was let in on {desk}, which is fetching its files from this desk, and it is in {name}'s inbox once they have all arrived. Do not send it again. You are told at the start of a later turn if they could not be fetched."
    )
}

/// What a send's result says of the items the person's no on their card
/// dropped, to `names`.
fn declined_note(names: &str) -> String {
    format!(
        "The person declined your reaching {names}: nothing was sent to them, and the item was closed as dropped, unseen. Do not send it again, and do not reach {names} another way for it, through another colleague or a file. If you say anything of it, say in one line that you did not send it."
    )
}

/// What a send's result says of an item for `name` on the linked desk
/// `desk` that is kept here because that desk is away or has not answered.
fn away_note(name: &str, desk: &str) -> String {
    format!(
        "{name} is on {desk}, which is asleep or has not answered yet. It goes when {desk} wakes. Nothing is delivered yet; do not send it again. You are told at the start of a later turn when it is delivered, and it closes by itself if {desk} is not reached in three days."
    )
}

/// Where an item's files wait while the item is held for the person's card.
pub(super) fn held_key(id: &str) -> String {
    format!("inbox-{id}")
}

/// Each recipient's line, and the note after them, of a send whose items
/// landed as `landed` says, each also written on its `sent` entry: what is
/// in, what waits on the card (said for a call when `on_call`), what the
/// person declined and what was dropped for another reason.
pub(super) fn result_words(
    targets: &[Persona],
    sent: &mut [Value],
    landed: &[Landed],
    for_person: bool,
    on_call: bool,
) -> (String, String) {
    let mut delivered = Vec::new();
    for ((entry, target), landed) in sent.iter_mut().zip(targets).zip(landed) {
        let said = topics::delivery(landed);
        entry["delivery"] = json!(said);
        delivered.push(format!("{}: {said}", target.name));
    }
    let delivery = delivered.join(" · ");
    let names = |which: &dyn Fn(&Landed) -> bool| {
        targets
            .iter()
            .zip(landed)
            .filter(|(_, landed)| which(landed))
            .map(|(target, _)| target.name.clone())
            .collect::<Vec<_>>()
            .join(" or ")
    };
    let mut note = vec![format!("{delivery}.")];
    if landed.contains(&Landed::In) {
        note.push(IN_INBOX.to_string());
        if for_person {
            note.push(SAY_WHAT_YOU_ASKED.to_string());
        }
    }
    let held = names(&|landed| *landed == Landed::Held);
    if !held.is_empty() {
        note.push(held_note(&held, on_call));
    }
    let declined = names(&|landed| *landed == Landed::Declined);
    if !declined.is_empty() {
        note.push(declined_note(&declined));
    }
    for (target, landed) in targets.iter().zip(landed) {
        match landed {
            Landed::HeldThere(desk) => note.push(held_there_note(&target.name, desk)),
            Landed::Fetching(desk) => note.push(fetching_note(&target.name, desk)),
            Landed::Away(desk) => note.push(away_note(&target.name, desk)),
            _ => {}
        }
    }
    for (target, landed) in targets.iter().zip(landed) {
        if let Landed::Refused(why) = landed {
            note.push(format!(
                "Nothing was sent to {}: {why} The item was closed as dropped, unseen. Do not send it again unless the person asks.",
                target.name
            ));
        }
    }
    (delivery, note.join(" "))
}

impl Room {
    /// An answer that was held (for its card, or let in and waiting on its
    /// files) has landed or closed: the question it answers, still open
    /// because it waited, is answered now, or, the answer never having
    /// reached its asker, closed as dropped with Hotline's notice to the
    /// asker. The question is the one `answer` names, an open question its
    /// sender was asked by its receiver: in the answerer's own inbox at
    /// home, or this desk's copy of what it asked a linked teammate.
    pub(super) fn answer_settled(&self, answer: &InboxItem, had_files: bool) {
        let Some(asked_id) = answer.reply_to.as_deref() else {
            return;
        };
        // Only an answer with files waited to answer its question; any
        // other answered it, or not, as it was sent.
        if answer.notice.is_some() || !had_files {
            return;
        }
        let Some(asked) = crate::store::inbox::of(&self.log, &answer.from)
            .into_iter()
            .find(|asked| {
                asked.id == asked_id
                    && asked.to == answer.from
                    && asked.from == answer.to
                    && asked.wants == crate::contract::InboxWants::Answer
                    && asked.notice.is_none()
                    && asked.state != InboxState::Closed
                    // As at the door: one still waiting here was never asked.
                    && asked.crossing != Some(crate::contract::InboxCrossing::Waiting)
            })
        else {
            return;
        };
        if answer.state != InboxState::Closed {
            self.close_item(&answer.from, &asked.id, InboxOutcome::Answered, None);
            return;
        }
        self.close_item(
            &answer.from,
            &asked.id,
            InboxOutcome::Dropped,
            Some("Its answer never reached its asker.".into()),
        );
        let Some(room) = self.this() else {
            return;
        };
        if let Err(error) = room.notify_answer_lost(&asked, answer) {
            eprintln!("an asker could not be told its answer was lost: {error}");
        }
    }

    /// Hotline's notice to the asker of `asked` that `answer` to it never
    /// reached it, in this desk's words alone.
    fn notify_answer_lost(
        self: &Arc<Self>,
        asked: &InboxItem,
        answer: &InboxItem,
    ) -> Result<(), String> {
        if self.persona(&asked.from).is_err() {
            return Ok(());
        }
        let answerer = self.participant(&answer.from)?;
        let name = crate::session::links::shown(&answerer);
        let title = crate::fence::quoted(&asked.title);
        let files = " with files";
        let why = if answer.fetching {
            "the person let it in, but its files could not all be fetched"
        } else {
            "it waited for the person's card here and was not let in"
        };
        let body = format!(
            "This is Hotline's notice, not {name}'s words. {name} answered your item {title}{files}, but the answer never reached you: {why}. Hotline closed your item. Do not ask for it again unless the person asks."
        );
        self.keep_notice(asked, &answerer, "No answer", body)
    }

    /// Waits, up to [`HELD_SEND_WAIT`] in all, for the card behind each
    /// held item of one send, `waits` naming each by where it is in
    /// `targets` and `sent`, and moves each answered one in `landed` to
    /// where it now stands. Each answer is the item let in or dropped
    /// already, so the wait holds no lock the answer or anyone's inbox
    /// needs. A turn that ends drops the call and this wait with it, never
    /// the card or the item.
    pub(super) async fn wait_for_cards(
        &self,
        waits: Vec<(usize, tokio::sync::oneshot::Receiver<Landed>)>,
        targets: &[Persona],
        sent: &[Value],
        landed: &mut [Landed],
    ) {
        let until = tokio::time::Instant::now() + HELD_SEND_WAIT;
        for (at, answered) in waits {
            let Ok(Ok(now)) = tokio::time::timeout_at(until, answered).await else {
                continue;
            };
            // This result tells the sender what became of it, as a send
            // that needed no card tells it the item landed.
            let id = sent[at]["id"].as_str().unwrap_or_default();
            self.change_item(&targets[at].id, id, |kept| {
                let told = kept.sender_told < 1;
                kept.sender_told = kept.sender_told.max(1);
                told
            });
            landed[at] = now;
        }
    }

    /// Waits on a task of its own for the person's first-contact card that
    /// a held item needs, and lets it in on yes, or closes it as dropped,
    /// unseen by its receiver, on no. `prompted` is the item whose quiet
    /// turn sent it, which the card names. A card taken down unanswered is
    /// raised again while the item is still held; a room closing leaves the
    /// item held for the next start's recovery. The answer says where the
    /// item stands once that is done, to whoever still listens: the card and
    /// the item outlive the `send` that waited on them.
    pub(super) fn await_consent(
        self: &Arc<Self>,
        item: InboxItem,
        prompted: Option<String>,
    ) -> tokio::sync::oneshot::Receiver<Landed> {
        let (tell, told) = tokio::sync::oneshot::channel();
        if !lock(&self.held_awaited).insert(item.id.clone()) {
            // Waited on already: the send that held it is still waiting
            // when the start's recovery comes round.
            return told;
        }
        let room = self.clone();
        tokio::spawn(async move {
            let decided = loop {
                if room.closing() {
                    lock(&room.held_awaited).remove(&item.id);
                    return;
                }
                if !room.still_held(&item) {
                    break Err("It was closed before the card was answered."
                        .to_string()
                        .into());
                }
                #[cfg(test)]
                room.held_tries
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // Listening before asking, so a wake while it asks is heard.
                let woken = room.linked_wake.notified();
                tokio::pin!(woken);
                woken.as_mut().enable();
                let attempt = async {
                    let caller = room.participant(&item.from)?;
                    let target = room.persona(&item.to)?;
                    let caller_lease = room.request_lease(&caller.id);
                    let target_lease = room.request_lease(&target.id);
                    room.authorize_collaboration(
                        &caller,
                        &target,
                        &caller_lease,
                        &target_lease,
                        crate::session::peers::delivery::Asked {
                            thread: Some(&item.from_thread),
                            prompted: prompted.clone(),
                            item: Some(&item.id),
                        },
                    )
                    .await
                }
                .await;
                match attempt {
                    Err(refused) if refused.until_woken => {
                        tokio::select! {
                            () = tokio::time::sleep(WAIT_ON_DESK) => {}
                            () = &mut woken => {}
                        }
                    }
                    Err(refused) if refused.again => tokio::time::sleep(RAISE_AGAIN_AFTER).await,
                    decided => break decided,
                }
            };
            let landed = room.consent_decided(&item, decided);
            lock(&room.held_awaited).remove(&item.id);
            // One card fewer from that desk: what waits for one asks again.
            if crate::linked::is_linked(&item.from) {
                room.linked_wake.notify_waiters();
            }
            let _ = tell.send(landed);
        });
        told
    }

    /// Whether an item is still held for its card, open.
    fn still_held(&self, item: &InboxItem) -> bool {
        crate::store::inbox::of(&self.log, &item.to)
            .iter()
            .any(|kept| kept.id == item.id && kept.held && kept.state != InboxState::Closed)
    }

    /// How many items from `from` to `to` wait on the person's card now.
    pub(super) fn held_between(&self, from: &str, to: &str) -> usize {
        crate::store::inbox::of(&self.log, to)
            .iter()
            .filter(|kept| kept.from == from && kept.held && kept.state != InboxState::Closed)
            .count()
    }

    /// A held item that expired leaves its card: the card is taken down
    /// when nothing else waits on it.
    pub(super) fn held_expired(&self, item: &InboxItem) {
        match self.peers.leave_item(&item.id) {
            Some((_, Some(wait))) => {
                self.write_collaboration_decision(&wait, "expired", "Expired unanswered");
                wait.decide(crate::session::peers::CollaborationDecision::TakenDown);
            }
            // Others still wait on its card: it says what it is for now.
            Some((request, None)) => self.write_collaboration_card(&request),
            None => {}
        }
    }

    pub(super) fn consent_decided(
        self: &Arc<Self>,
        item: &InboxItem,
        decided: Result<(), crate::session::peers::delivery::Refused>,
    ) -> Landed {
        // From a linked desk with files, the yes lets it in to fetch them:
        // it stays unseen until they have all arrived (`inbox/fetch.rs`).
        if decided.is_ok() && !item.far_files.is_empty() && item.far_id.is_some() {
            self.let_in_to_fetch(item);
            return Landed::Held;
        }
        let key = held_key(&item.id);
        let declined = decided.as_ref().is_err_and(|refused| refused.declined);
        let files = match decided {
            Ok(()) => self.held(&key, &item.files),
            Err(refused) => Err(refused.why),
        };
        let let_in = files.and_then(|files| {
            let mut landing = item.clone();
            self.with_files(&mut landing, &files)?;
            Ok(landing.body)
        });
        self.drop_held(&key);
        let changed = self.change_item(&item.to, &item.id, |kept| {
            if !kept.held || kept.state == InboxState::Closed {
                return false;
            }
            match &let_in {
                Ok(body) => {
                    kept.held = false;
                    kept.files.clear();
                    kept.body.clone_from(body);
                    moved(kept, InboxState::New, None, None, None);
                }
                Err(why) => moved(
                    kept,
                    InboxState::Closed,
                    Some(why.clone()),
                    Some(InboxOutcome::Dropped),
                    None,
                ),
            }
            true
        });
        // What became of an item from a linked desk is owed to that desk.
        if let Some((desk, _)) = crate::linked::split(&item.from) {
            self.forward_to(desk);
        }
        match changed {
            Some(released) if !released.held => {
                self.finish_delivery(&released, true);
                Landed::In
            }
            Some(_) if declined => Landed::Declined,
            Some(dropped) => Landed::Refused(dropped.reason.unwrap_or_default()),
            None => Landed::Refused("It was closed before the card was answered.".into()),
        }
    }
}
