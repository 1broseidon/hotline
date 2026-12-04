//! The reviewer's "when convenient" findings on the cross-desk inbox, and
//! what a real run between two desks found
//! (`reviews/cross-desk-inbox-*-2026-12-03.md`), each pinned by a test.

use super::*;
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
            },
        )
        .unwrap();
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
        tokio::spawn(async move { grizzly.take_messages(LAPTOP, false).await })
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
