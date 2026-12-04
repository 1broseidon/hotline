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
