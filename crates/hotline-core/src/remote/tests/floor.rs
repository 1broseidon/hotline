//! The version floor on opening a desk (task-606): a window from 0.53 on
//! neither pairs with nor opens a desk on 0.52 or older, and keeps one it
//! paired with before, shown as needing an update. A desk from before 0.53
//! says no generation; one is stood in for by `Remote::speak_as`.
use super::*;

/// The window's own claim refuses an older desk's invitation before it is
/// spent: the desk keeps no grant, and its window stays open.
#[tokio::test]
async fn a_053_window_does_not_pair_with_an_older_desk() {
    let h = Harness::new().await;
    h.remote.speak_as(52);
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    assert_eq!(invitation.payload.generation, None);
    let payload = PairingPayload::from_link(&invitation.link).unwrap();
    // Refused before the claim, so before any key is made or kept.
    assert_eq!(
        client::invited(&payload, "Laptop").await.unwrap_err(),
        "Update that desk first."
    );
    assert!(h.remote.devices().is_empty());
    assert!(h.remote.pairing_open());

    // A 0.53 desk's invitation says its generation, and is claimed.
    h.remote.speak_as(53);
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let payload = PairingPayload::from_link(&invitation.link).unwrap();
    assert_eq!(payload.generation, Some(53));
    assert!(client::refuse_under_floor(&payload).is_ok());
    // A relay's is not a desk's, and is claimed as before.
    let relay = PairingPayload {
        role: DeviceRole::Relay,
        generation: None,
        ..payload
    };
    assert!(client::refuse_under_floor(&relay).is_ok());
}

/// A desk this window paired with before it went back to 0.52 (or before
/// this window was updated) is kept: its session says it needs an update,
/// passes the window nothing of it, and answers what the window asks with
/// the same words. It is never taken for a revoked one.
#[tokio::test]
async fn a_053_window_does_not_open_an_older_desk_and_keeps_it() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let desk = client.pair(&invitation.payload, "Laptop").await.unwrap();
    h.remote.speak_as(52);
    let mut session = client.connect(&desk);
    tokio::time::timeout(
        ANSWER,
        session
            .state
            .wait_for(|state| *state == client::State::Outdated),
    )
    .await
    .unwrap()
    .unwrap();
    session
        .outgoing
        .send(json!({"id": 1, "cmd": "backends.list"}).to_string())
        .await
        .unwrap();
    let answer: Value = serde_json::from_str(
        &tokio::time::timeout(ANSWER, session.incoming.recv())
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    // The first thing the window hears is that, not the older desk's hello.
    assert_eq!(answer["id"], 1, "{answer}");
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"], "Update that desk first.", "{answer}");
    assert_eq!(*session.state.borrow(), client::State::Outdated);
    // Still paired there: the desk was not told to forget this computer.
    assert_eq!(h.remote.devices().len(), 1);
    // Listed by the shell as `outdated`.
    assert_eq!(
        serde_json::to_value(client::State::Outdated).unwrap(),
        "outdated"
    );
}

/// The same desk on 0.53 is opened as ever.
#[tokio::test]
async fn a_053_window_opens_a_053_desk() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let desk = client.pair(&invitation.payload, "Laptop").await.unwrap();
    let mut session = client.connect(&desk);
    let hello: Value = serde_json::from_str(
        &tokio::time::timeout(ANSWER, session.incoming.recv())
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["generation"], 53);
    assert_eq!(*session.state.borrow(), client::State::Open);
}
