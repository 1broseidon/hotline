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
