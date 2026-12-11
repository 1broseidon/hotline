//! The reviewer's "when convenient" findings on the cross-desk inbox, and
//! what a real run between two desks found
//! (`reviews/cross-desk-inbox-*-2026-12-03.md`), each pinned by a test.

use super::*;
use crate::contract::InboxWants;
use std::time::Duration;

/// Whether `condition` holds within `patience`, looking every 10 ms: for a
/// test that proves something does not happen, without waiting a minute.
async fn within(patience: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + patience;
    loop {
        if condition() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Both desks keep the link again, as a link made again records it.
fn relink(laptop: &Room, grizzly: &Room) {
    for (room, other, name, dials) in [
        (laptop, GRIZZLY, "grizzly", true),
        (grizzly, LAPTOP, "laptop", false),
    ] {
        linked::save(
            &room.log,
            &Record {
                desk_id: other.into(),
                name: name.into(),
                dials,
                key: (!dials).then(|| "a-key".to_string()),
                teammates: Vec::new(),
                paused: false,
                called: None,
                whole: false,
                asked_at: None,
                declined_at: None,
                asking: false,
                unconfirmed: None,
                ask_open: false,
                found: false,
                endpoints: None,
            },
        )
        .unwrap();
    }
}

/// Clementine sends Lou work across the link, and it is in Lou's inbox.
async fn work_is_in(laptop: &Arc<Room>, grizzly: &Arc<Room>) -> InboxItem {
    tool(
        laptop,
        "clementine",
        "send",
        json!({"to": ["Lou on grizzly"], "title": "Fix runner 3", "message": "Please fix it.", "wants": "work"}),
    )
    .await
    .unwrap();
    until("in", || lous(grizzly).len() == 1).await;
    lous(grizzly).remove(0)
}

async fn lou_takes(grizzly: &Arc<Room>, id: &str) {
    tool(
        grizzly,
        "lou",
        "update_inbox",
        json!({"items": [{"id": id, "state": "taken"}]}),
    )
    .await
    .unwrap();
}

/// Lou's note about the work, wanting nothing, naming the work item.
async fn lou_notes(grizzly: &Arc<Room>, work: &str) {
    tool(
        grizzly,
        "lou",
        "send",
        json!({"to": ["Clementine on laptop"], "message": "Started on it.", "reply_to": work, "wants": "nothing"}),
    )
    .await
    .unwrap();
}

/// The clock looks at `from` and then once a second for longer than the
/// margin a desk listens for after it wakes.
async fn listen_from(room: &Arc<Room>, from: i64) {
    let looks = crate::session::inbox::send_margin() / 1_000 + 2;
    for look in 0..=looks {
        room.inbox_due(from + look * 1_000).await;
    }
}

// ---------------------------------------------------------------------------
// Real run: a link made again
// ---------------------------------------------------------------------------

/// An unlink ends the leases of that desk's teammates here; a link made
/// again in the same run of the desk starts them afresh, so an item held
/// from that desk raises its card as on a new link, without a restart.
#[tokio::test]
async fn a_link_made_again_raises_the_card_for_that_desks_senders_without_a_restart() {
    let (laptop, grizzly) = pair("relink-card");
    let channel = Channel::open(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Before")
        .await
        .unwrap();
    until("its card", || cards(&grizzly, "lou").len() == 1).await;
    channel.close(&laptop, &grizzly);
    laptop.unlinked(GRIZZLY).await.unwrap();
    grizzly.unlinked(LAPTOP).await.unwrap();
    assert!(cards(&grizzly, "lou").is_empty(), "unlink took it down");

    relink(&laptop, &grizzly);
    let _channel = Channel::open(&laptop, &grizzly);
    let said = send_to(&laptop, "clementine", "Lou on grizzly", "After")
        .await
        .unwrap();
    assert_eq!(
        said["delivery"], "Lou: held on grizzly, waiting on the person's card",
        "{said}"
    );
    assert!(
        within(Duration::from_secs(5), || cards(&grizzly, "lou").len() == 1).await,
        "the item is held on grizzly with no card"
    );
}

// ---------------------------------------------------------------------------
// F6: the switch and unlink take the door's lock
// ---------------------------------------------------------------------------

/// An item at the door when the person turns messages off, or the link
/// ends, is settled first: the switch and the unlink wait for the door, so
/// nothing checked before them lands after them.
#[tokio::test]
async fn turning_messages_off_and_unlinking_wait_for_an_item_at_the_door() {
    let (_laptop, grizzly) = pair("door-lock");
    let door = grizzly.linked_door.lock().await;
    let switching = {
        let grizzly = grizzly.clone();
        tokio::spawn(async move { grizzly.take_messages(LAPTOP, false, false).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !grizzly.paused_link(LAPTOP),
        "the switch waits while an item is at the door"
    );
    drop(door);
    switching.await.unwrap().unwrap();
    assert!(grizzly.paused_link(LAPTOP));

    let door = grizzly.linked_door.lock().await;
    let ending = {
        let grizzly = grizzly.clone();
        tokio::spawn(async move { grizzly.unlinked(LAPTOP).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        linked::record(&grizzly.log, LAPTOP).is_some(),
        "the unlink waits while an item is at the door"
    );
    drop(door);
    ending.await.unwrap().unwrap();
    assert!(linked::record(&grizzly.log, LAPTOP).is_none());
}

// ---------------------------------------------------------------------------
// R3: the backstop waits until the desk has listened
// ---------------------------------------------------------------------------

/// A sending desk that was itself away past the backstop does not close an
/// item held on the other desk at its first look: it listens first, so the
/// person's yes there and the answer, waiting for it, land, and the answer
/// closes it with no card and no notice.
#[tokio::test]
async fn a_desk_back_after_the_backstop_listens_before_it_closes_an_item_held_there() {
    let (laptop, grizzly) = pair("backstop-wake");
    let channel = Channel::open(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Held there")
        .await
        .unwrap();
    let sent = sent_there(&laptop).remove(0);
    assert_eq!(sent.crossing, Some(InboxCrossing::Held));
    // The laptop goes away. On grizzly the person allows it, and Lou answers.
    channel.close(&laptop, &grizzly);
    let request = cards(&grizzly, "lou")[0]["requestId"]
        .as_str()
        .unwrap()
        .to_string();
    grizzly
        .answer_permission("lou", &request, "allow")
        .await
        .unwrap();
    until("in Lou's inbox", || {
        lous(&grizzly)
            .iter()
            .any(|item| !item.held && item.state != InboxState::Closed)
    })
    .await;
    let asked = lous(&grizzly).remove(0);
    tool(
        &grizzly,
        "lou",
        "update_inbox",
        json!({"items": [{"id": asked.id, "answer": "Yes, runner 3."}]}),
    )
    .await
    .unwrap();

    // The laptop wakes past the backstop: its clock looks before the channel
    // is up, and again a second later.
    let woke = crate::session::now_ms() + crate::session::inbox::held_there_backstop() + 1_000;
    laptop.inbox_due(woke).await;
    laptop.inbox_due(woke + 1_000).await;
    let here = sent_there(&laptop).remove(0);
    assert_ne!(here.state, InboxState::Closed, "{:?}", here.reason);

    let _channel = Channel::open(&laptop, &grizzly);
    grizzly.forward_to(LAPTOP);
    until("the answer is on the laptop", || {
        kept::of(&laptop.log, "clementine")
            .iter()
            .any(|item| item.from == LOU_THERE && item.notice.is_none())
    })
    .await;
    let answer = kept::of(&laptop.log, "clementine")
        .into_iter()
        .find(|item| item.from == LOU_THERE && item.notice.is_none())
        .unwrap();
    assert!(!answer.held, "the answer rides, as to any open question");
    assert_eq!(sent_there(&laptop)[0].outcome, Some(InboxOutcome::Answered));
    assert!(
        notices_about(&laptop, &sent.id).is_empty(),
        "no word notice"
    );
}

// ---------------------------------------------------------------------------
// R4: a reply that never arrived is not the reply
// ---------------------------------------------------------------------------

/// A note about open work that the asking desk's door refused never
/// arrived, so it does not stand for the result: when the work is done its
/// result is still sent, and closes the work there as done.
#[tokio::test]
async fn a_note_the_asking_desk_refused_does_not_stand_for_the_result() {
    let (laptop, grizzly) = pair("refused-note");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let _channel = Channel::open(&laptop, &grizzly);
    let asked = work_is_in(&laptop, &grizzly).await;
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    lou_notes(&grizzly, &asked.id).await;
    until("the note was refused", || {
        kept::of(&grizzly.log, CLEM_THERE)
            .iter()
            .any(|reply| reply.state == InboxState::Closed)
    })
    .await;
    assert_ne!(sent_there(&laptop)[0].state, InboxState::Closed);

    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    lou_takes(&grizzly, &asked.id).await;
    until("the laptop's item is done", || {
        sent_there(&laptop)[0].outcome == Some(InboxOutcome::Done)
    })
    .await;
    assert_eq!(
        kept::of(&grizzly.log, CLEM_THERE).len(),
        2,
        "the note and the result"
    );
    let result = kept::of(&laptop.log, "clementine")
        .into_iter()
        .find(|item| item.from == LOU_THERE && item.notice.is_none())
        .expect("the result reached Clementine");
    assert!(!result.held);
}

/// The same for a note that waited unsent for three days and expired, the
/// asking desk asleep: the work's result still goes when that desk is back.
#[tokio::test]
async fn a_note_that_expired_unsent_does_not_stand_for_the_result() {
    let (laptop, grizzly) = pair("expired-note");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let channel = Channel::open(&laptop, &grizzly);
    let asked = work_is_in(&laptop, &grizzly).await;
    channel.close(&laptop, &grizzly);
    lou_notes(&grizzly, &asked.id).await;
    let note = kept::of(&grizzly.log, CLEM_THERE).remove(0);
    assert_eq!(note.crossing, Some(InboxCrossing::Waiting));
    grizzly.change_item(CLEM_THERE, &note.id, |kept| {
        kept.ts -= crate::session::inbox::expire_after() + 1_000;
        true
    });
    grizzly.inbox_due(crate::session::now_ms()).await;
    assert_eq!(
        kept::of(&grizzly.log, CLEM_THERE)[0].outcome,
        Some(InboxOutcome::Expired)
    );

    lou_takes(&grizzly, &asked.id).await;
    until("grizzly's item is done", || {
        lous(&grizzly)[0].outcome == Some(InboxOutcome::Done)
    })
    .await;
    let _channel = Channel::open(&laptop, &grizzly);
    grizzly.forward_to(LAPTOP);
    until("the laptop's item is done", || {
        sent_there(&laptop)[0].outcome == Some(InboxOutcome::Done)
    })
    .await;
}

/// A refused note marks the work as owing `closed`; the person's Stop of
/// that work there is still told as their Stop, not as `closed`.
#[tokio::test]
async fn the_persons_stop_there_is_told_as_their_stop_after_a_refused_note() {
    let (laptop, grizzly) = pair("stop-after-note");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let _channel = Channel::open(&laptop, &grizzly);
    let asked = work_is_in(&laptop, &grizzly).await;
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    lou_notes(&grizzly, &asked.id).await;
    until("the note was refused", || {
        kept::of(&grizzly.log, CLEM_THERE)
            .iter()
            .any(|reply| reply.state == InboxState::Closed)
    })
    .await;
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();

    grizzly.close_item(
        "lou",
        &asked.id,
        InboxOutcome::Dropped,
        Some(crate::session::peers::HANDOFF_STOPPED_BY_THE_PERSON.to_string()),
    );
    grizzly.forward_to(LAPTOP);
    until("closed on the laptop", || {
        sent_there(&laptop)[0].state == InboxState::Closed
    })
    .await;
    assert_eq!(lous(&grizzly)[0].far_told, Some(LinkedFate::Stopped));
    let work = sent_there(&laptop).remove(0);
    assert_eq!(work.outcome, Some(InboxOutcome::Dropped));
    assert!(
        work.reason.as_deref().unwrap().contains("stopped the work"),
        "{:?}",
        work.reason
    );
}

// ---------------------------------------------------------------------------
// R5 and F8: what this desk says of the other desk's receipts
// ---------------------------------------------------------------------------

/// `closed`, `dropped` and `combined` name the desk once and the teammate by
/// its name, and a `closed` for an item that wanted something blames nobody:
/// all this desk knows is that no answer reached it.
#[tokio::test]
async fn a_closed_dropped_or_combined_receipt_names_the_desk_once_and_blames_nobody() {
    let (laptop, grizzly) = pair("receipt-words");
    let _channel = Channel::open(&laptop, &grizzly);
    for (title, wants) in [
        ("Which runner?", "answer"),
        ("FYI", "nothing"),
        ("Gone", "answer"),
        ("Folded", "work"),
    ] {
        tool(
            &laptop,
            "clementine",
            "send",
            json!({"to": ["Lou on grizzly"], "title": title, "message": "Words.", "wants": wants}),
        )
        .await
        .unwrap();
    }
    let here = |title: &str| {
        sent_there(&laptop)
            .into_iter()
            .find(|item| item.title == title)
            .unwrap()
    };
    for (title, fate) in [
        ("Which runner?", LinkedFate::Closed),
        ("FYI", LinkedFate::Closed),
        ("Gone", LinkedFate::Dropped),
        ("Folded", LinkedFate::Combined),
    ] {
        let receipt = LinkedReceipt {
            id: here(title).id,
            fate,
        };
        laptop.linked_receipt(GRIZZLY, &receipt).unwrap();
    }
    let reason = |title: &str| here(title).reason.unwrap_or_default();
    assert_eq!(
        reason("Which runner?"),
        "It was closed on grizzly, and no answer to it reached this desk."
    );
    assert_eq!(reason("FYI"), "Lou closed it on grizzly.");
    assert_eq!(
        reason("Gone"),
        "It was dropped on grizzly before Lou saw it."
    );
    assert_eq!(
        reason("Folded"),
        "Lou combined it with another item on grizzly: what comes of that one answers it."
    );
}

/// The person's no and the person's Stop on the other desk are that desk's
/// report, and said as one.
#[tokio::test]
async fn a_decline_or_a_stop_there_is_told_as_that_desks_report() {
    let (laptop, grizzly) = pair("report-words");
    let _channel = Channel::open(&laptop, &grizzly);
    for title in ["Asked", "Worked"] {
        send_to(&laptop, "clementine", "Lou on grizzly", title)
            .await
            .unwrap();
    }
    let here = |title: &str| {
        sent_there(&laptop)
            .into_iter()
            .find(|item| item.title == title)
            .unwrap()
    };
    for (title, fate) in [
        ("Asked", LinkedFate::Declined),
        ("Worked", LinkedFate::Stopped),
    ] {
        let receipt = LinkedReceipt {
            id: here(title).id,
            fate,
        };
        laptop.linked_receipt(GRIZZLY, &receipt).unwrap();
    }
    assert_eq!(
        here("Asked").reason.as_deref(),
        Some("grizzly reports that the person there declined it: Lou never saw it.")
    );
    assert_eq!(
        here("Worked").reason.as_deref(),
        Some(
            "grizzly reports that the person there stopped the work it was taken into: their decision on their desk. Do not send it again unless the person asks."
        )
    );
}

// ---------------------------------------------------------------------------
// F4: an item let in waits on that desk
// ---------------------------------------------------------------------------

/// An item the other desk let in waits there as a taken item at home does,
/// which never expires: this desk keeps no backstop for it, so a desk that
/// never comes back leaves it open here, past the five days a held item
/// gets (`docs/design/agent-inbox.md`, Across a link).
#[tokio::test]
async fn an_item_let_in_on_a_desk_that_never_returns_stays_open_here() {
    let (laptop, grizzly) = pair("in-gone");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let channel = Channel::open(&laptop, &grizzly);
    let said = send_to(&laptop, "clementine", "Lou on grizzly", "In there")
        .await
        .unwrap();
    assert_eq!(said["delivery"], "Lou: in inbox", "{said}");
    channel.close(&laptop, &grizzly);
    let later = crate::session::now_ms() + crate::session::inbox::held_there_backstop() + 1_000;
    listen_from(&laptop, later).await;
    let item = sent_there(&laptop).remove(0);
    assert_eq!(item.crossing, Some(InboxCrossing::In));
    assert_ne!(item.state, InboxState::Closed, "{:?}", item.reason);
    assert!(
        notices_about(&laptop, &item.id).is_empty(),
        "no word notice"
    );
}

// ---------------------------------------------------------------------------
// F7: a held item from a paused desk waits for the switch
// ---------------------------------------------------------------------------

/// While the person takes nothing from a desk, an item held from it waits
/// for their switch rather than trying again every second, and its card is
/// back at once when they turn messages on.
#[tokio::test]
async fn a_held_item_from_a_paused_desk_waits_for_the_switch_not_a_clock() {
    let (laptop, grizzly) = pair("paused-wait");
    let _channel = Channel::open(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Held")
        .await
        .unwrap();
    until("its card", || cards(&grizzly, "lou").len() == 1).await;
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    until("its card is down", || cards(&grizzly, "lou").is_empty()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let before = grizzly.held_tries.load(std::sync::atomic::Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let tries = grizzly.held_tries.load(std::sync::atomic::Ordering::SeqCst) - before;
    assert!(tries <= 2, "{tries} tries in 600 ms while messages are off");
    grizzly.take_messages(LAPTOP, true, false).await.unwrap();
    assert!(
        within(Duration::from_millis(500), || cards(&grizzly, "lou").len()
            == 1)
        .await,
        "the card is back when messages are on"
    );
}

// ---------------------------------------------------------------------------
// F9: the answer that rides answers a question that crossed
// ---------------------------------------------------------------------------

/// An answer or a result naming an item this desk has not delivered yet
/// answers nothing that crossed, so it does not ride the grant: it is held
/// for the card like any new item, and the item stays waiting.
#[tokio::test]
async fn an_answer_or_result_naming_an_item_still_waiting_here_meets_the_card() {
    let (laptop, grizzly) = pair("never-crossed");
    Channel::open(&laptop, &grizzly).close(&laptop, &grizzly);
    for (title, wants) in [("Which runner?", "answer"), ("Fix it", "work")] {
        tool(
            &laptop,
            "clementine",
            "send",
            json!({"to": ["Lou on grizzly"], "title": title, "message": "Words.", "wants": wants}),
        )
        .await
        .unwrap();
    }
    // In their last minutes, so never sent while the channel is open.
    let margin = crate::session::inbox::send_margin();
    for item in sent_there(&laptop) {
        laptop.change_item(LOU_THERE, &item.id, |kept| {
            kept.ts -= crate::session::inbox::expire_after() - margin / 2;
            true
        });
    }
    let _channel = Channel::open(&laptop, &grizzly);
    for (at, asked) in sent_there(&laptop).into_iter().enumerate() {
        assert_eq!(asked.crossing, Some(InboxCrossing::Waiting));
        let frame = json!({"kind": "item", "id": format!("reply-{at}"), "fromPersonaId": "lou",
                           "to": "clementine", "title": "Done", "body": "It is done.",
                           "wants": "nothing", "replyTo": asked.id});
        let answer = deliver(&laptop, GRIZZLY, frame).await.unwrap();
        assert_eq!(landed(&answer), "held", "{}: {answer}", asked.title);
    }
    assert!(
        sent_there(&laptop)
            .iter()
            .all(|item| item.state != InboxState::Closed)
    );
}

// ---------------------------------------------------------------------------
// The notices' words for an item sent for the person
// ---------------------------------------------------------------------------

/// A `closed` receipt for an item sent for something the person asked tells
/// its sender, in Hotline's notice, to tell the person that no answer
/// reached this desk, never that the teammate there failed to answer.
#[tokio::test]
async fn a_closed_receipt_for_an_item_sent_for_the_person_tells_its_sender_to_tell_them() {
    let (laptop, grizzly) = pair("closed-for-person");
    let _channel = Channel::open(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Which runner?")
        .await
        .unwrap();
    let item = sent_there(&laptop).remove(0);
    laptop.change_item(LOU_THERE, &item.id, |kept| {
        kept.for_person = true;
        true
    });
    let receipt = LinkedReceipt {
        id: item.id.clone(),
        fate: LinkedFate::Closed,
    };
    laptop.linked_receipt(GRIZZLY, &receipt).unwrap();
    let notices = notices_about(&laptop, &item.id);
    assert_eq!(notices.len(), 1, "{notices:?}");
    let body = &notices[0].body;
    assert_eq!(notices[0].wants, InboxWants::Nothing);
    assert!(
        body.ends_with(
            "You sent it for something the person asked of you: once everything you sent for it is finished, Hotline gives you a turn they read, and you tell them then, in one line, that no answer to it reached this desk."
        ),
        "{body}"
    );
    assert!(!body.contains("never answered"), "{body}");
    assert!(!body.contains("only if it is theirs to know"), "{body}");
}

/// An item sent for the person that is never delivered, or held there with
/// no word, gives a notice that tells its sender to tell the person, as
/// every other notice about an item sent for them does.
#[tokio::test]
async fn an_unsent_or_unheard_item_sent_for_the_person_tells_its_sender_to_tell_them() {
    let (laptop, grizzly) = pair("unsent-for-person");
    Channel::open(&laptop, &grizzly).close(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Never there")
        .await
        .unwrap();
    let item = sent_there(&laptop).remove(0);
    laptop.change_item(LOU_THERE, &item.id, |kept| {
        kept.for_person = true;
        true
    });
    let later = crate::session::now_ms() + crate::session::inbox::expire_after() + 1_000;
    laptop.inbox_due(later).await;
    let notices = notices_about(&laptop, &item.id);
    assert_eq!(notices.len(), 1, "{notices:?}");
    let body = &notices[0].body;
    assert!(
        body.ends_with(
            "You sent it for something the person asked of you: once everything you sent for it is finished, Hotline gives you a turn they read, and you tell them then, in one line, that it was never delivered to Lou on grizzly."
        ),
        "{body}"
    );
    assert!(!body.contains("only if it is theirs to know"), "{body}");

    // Held there, and no word from that desk by the backstop.
    let (laptop, grizzly) = pair("unheard-for-person");
    let channel = Channel::open(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Held there")
        .await
        .unwrap();
    let item = sent_there(&laptop).remove(0);
    assert_eq!(item.crossing, Some(InboxCrossing::Held));
    laptop.change_item(LOU_THERE, &item.id, |kept| {
        kept.for_person = true;
        true
    });
    channel.close(&laptop, &grizzly);
    let later = crate::session::now_ms() + crate::session::inbox::held_there_backstop() + 1_000;
    listen_from(&laptop, later).await;
    let notices = notices_about(&laptop, &item.id);
    assert_eq!(notices.len(), 1, "{notices:?}");
    let body = &notices[0].body;
    assert!(
        body.ends_with(
            "You sent it for something the person asked of you: once everything you sent for it is finished, Hotline gives you a turn they read, and you tell them then, in one line, that there was no word from grizzly about it."
        ),
        "{body}"
    );
}

/// L1. A note sent for the person (it wants nothing) never finishes an ask,
/// so it is never promised the turn the person reads: never delivered, held
/// there with no word, or expired there, its notice says to tell the person
/// only if it is theirs to know. At home the same.
#[tokio::test]
async fn a_note_sent_for_the_person_is_never_promised_a_turn_it_does_not_get() {
    let promise = "Hotline gives you a turn they read";
    let note_for_person = |laptop: &Room, id: &str| {
        laptop.change_item(LOU_THERE, id, |kept| {
            kept.for_person = true;
            kept.wants = crate::contract::InboxWants::Nothing;
            true
        });
    };
    // Never delivered.
    let (laptop, grizzly) = pair("note-unsent-for-person");
    Channel::open(&laptop, &grizzly).close(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "FYI")
        .await
        .unwrap();
    let item = sent_there(&laptop).remove(0);
    note_for_person(&laptop, &item.id);
    let later = crate::session::now_ms() + crate::session::inbox::expire_after() + 1_000;
    laptop.inbox_due(later).await;
    let notices = notices_about(&laptop, &item.id);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(!notices[0].body.contains(promise), "{}", notices[0].body);
    assert!(
        notices[0]
            .body
            .ends_with("Tell the person only if it is theirs to know.")
    );

    // Held there, no word by the backstop.
    let (laptop, grizzly) = pair("note-unheard-for-person");
    let channel = Channel::open(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "FYI")
        .await
        .unwrap();
    let item = sent_there(&laptop).remove(0);
    note_for_person(&laptop, &item.id);
    channel.close(&laptop, &grizzly);
    let later = crate::session::now_ms() + crate::session::inbox::held_there_backstop() + 1_000;
    listen_from(&laptop, later).await;
    let notices = notices_about(&laptop, &item.id);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(!notices[0].body.contains(promise), "{}", notices[0].body);

    // Expired there, told by its receipt.
    let (laptop, grizzly) = pair("note-expired-there-for-person");
    let _channel = Channel::open(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "FYI")
        .await
        .unwrap();
    let item = sent_there(&laptop).remove(0);
    note_for_person(&laptop, &item.id);
    laptop
        .linked_receipt(
            GRIZZLY,
            &LinkedReceipt {
                id: item.id.clone(),
                fate: LinkedFate::Expired,
            },
        )
        .unwrap();
    let notices = notices_about(&laptop, &item.id);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(!notices[0].body.contains(promise), "{}", notices[0].body);

    // At home: a note for the person that expires unread.
    let home = grizzly.clone();
    enrol_on(&home, "mo", "Mo");
    send_to(&home, "lou", "mo", "FYI here").await.unwrap();
    let note = kept::of(&home.log, "mo")
        .into_iter()
        .find(|item| item.title == "FYI here")
        .unwrap();
    home.change_item("mo", &note.id, |kept| {
        kept.for_person = true;
        kept.wants = crate::contract::InboxWants::Nothing;
        true
    });
    let later = crate::session::now_ms() + crate::session::inbox::expire_after() + 60_000;
    home.inbox_due(later).await;
    let notice = kept::of(&home.log, "lou")
        .into_iter()
        .find(|item| item.notice.is_some() && item.reply_to.as_deref() == Some(note.id.as_str()))
        .expect("the home notice");
    assert!(!notice.body.contains(promise), "{}", notice.body);
}

/// L2. An unlink forgets the Always grants before the link's record goes,
/// with the door held: while it waits for the policy lock the record is
/// still there and an item at the door waits, so a link made again
/// meanwhile can never be saved beside a grant not yet forgotten.
#[tokio::test]
async fn an_unlink_forgets_the_grants_before_the_record_goes_with_the_door_held() {
    let (laptop, grizzly) = pair("unlink-grants-first");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let _channel = Channel::open(&laptop, &grizzly);
    let lou = grizzly.persona("lou").unwrap();
    let in_force = |grizzly: &Room| {
        crate::session::consent::in_force(
            &grizzly.log.load(&StreamId::Room),
            CLEM_THERE,
            "lou",
            &crate::session::consent::footing(&lou),
        )
    };
    assert!(in_force(&grizzly));
    let policy = grizzly.policy_updates.lock().await;
    let unlinking = {
        let grizzly = grizzly.clone();
        tokio::spawn(async move { grizzly.unlinked(LAPTOP).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!unlinking.is_finished(), "it waits for the policy lock");
    assert!(
        linked::record(&grizzly.log, LAPTOP).is_some(),
        "the record stays until the grants are gone"
    );
    let door = {
        let grizzly = grizzly.clone();
        tokio::spawn(
            async move { deliver(&grizzly, LAPTOP, wire("l2", "clementine", "Racing")).await },
        )
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!door.is_finished(), "and the door is held");

    drop(policy);
    unlinking.await.unwrap().unwrap();
    assert!(!in_force(&grizzly), "the Always is gone");
    assert!(linked::record(&grizzly.log, LAPTOP).is_none());
    let at_door = door.await.unwrap();
    assert!(
        at_door
            .as_ref()
            .map_or(true, |answer| landed(answer) == "refused"),
        "the item at the door meets no link: {at_door:?}"
    );
    assert_eq!(lous(&grizzly), []);
}
