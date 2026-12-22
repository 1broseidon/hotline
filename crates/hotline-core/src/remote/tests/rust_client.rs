use super::*;

#[tokio::test]
async fn rust_client_pairs_pins_and_recovers_subscriptions_without_replaying_commands() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let decoded = PairingPayload::from_link(&invitation.link).unwrap();
    assert_eq!(decoded.secret, invitation.payload.secret);
    assert_eq!(decoded.expires_at, invitation.expires_at);
    assert_eq!(decoded.version, 2);
    let desk = client.pair(&decoded, "Test laptop").await.unwrap();
    assert_eq!(desk.desk_id, h.remote.status_desktop_id());
    assert!(client.pair(&decoded, "Second claim").await.is_err());
    let mut session = client.connect(&desk);
    async fn receive(session: &mut client::Session) -> Value {
        serde_json::from_str(
            &tokio::time::timeout(ANSWER, session.incoming.recv())
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    }
    assert_eq!(receive(&mut session).await["type"], "hello");
    assert_eq!(*session.state.borrow(), client::State::Open);
    session
        .outgoing
        .send(json!({"id":1,"sub":"room"}).to_string())
        .await
        .unwrap();
    assert_eq!(receive(&mut session).await["ok"], true);
    assert!(receive(&mut session).await["snapshot"].is_array());
    session.outgoing.send(json!({"id":2,"cmd":"settings.update","params":{"patch":{"skillsHome":"/tmp/client-test-skills"}}}).to_string()).await.unwrap();
    loop {
        let frame = receive(&mut session).await;
        if frame["id"] == 2 {
            assert_eq!(frame["ok"], true);
            break;
        }
    }
    h.remote.configure(false, network::ALL).await.unwrap();
    tokio::time::timeout(
        ANSWER,
        session
            .state
            .wait_for(|state| *state == client::State::Unreachable),
    )
    .await
    .unwrap()
    .unwrap();
    h.remote.configure(true, network::ALL).await.unwrap();
    loop {
        if receive(&mut session).await["type"] == "hello" {
            break;
        }
    }
    assert_eq!(receive(&mut session).await["ok"], true);
    let snapshot = receive(&mut session).await;
    assert!(
        snapshot["snapshot"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event.to_string().contains("/tmp/client-test-skills"))
    );
    session
        .outgoing
        .send(json!({"id":3,"cmd":"backends.list"}).to_string())
        .await
        .unwrap();
    loop {
        if receive(&mut session).await["id"] == 3 {
            break;
        }
    }
    assert_eq!(
        h.desk
            .log
            .load(&crate::log::StreamId::Room)
            .iter()
            .filter(|event| event.to_string().contains("/tmp/client-test-skills"))
            .count(),
        1,
        "the mutation was not replayed"
    );
    let mut tampered = desk.clone();
    tampered.desk_key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([9u8; 32]);
    assert!(client.open(&tampered, None).await.is_err());
    drop(session);
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn rust_client_and_bridge_learn_and_clear_a_relay_from_an_authenticated_hello() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let desk = client
        .pair(&invitation.payload, "Discovery laptop")
        .await
        .unwrap();
    assert!(desk.relay.is_none());

    // This desk chose a relay after pairing. Its next authenticated hello,
    // rather than an invitation or an unsealed server frame, announces it.
    let relay = format!("https://relay.example/room/relay/{}", desk.desk_id);
    h.remote.state.lock().unwrap().relay.url = Some(relay.clone());
    let mut session = client.connect(&desk);
    tokio::time::timeout(ANSWER, session.relay.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*session.relay.borrow_and_update(), Some(relay.clone()));
    assert_eq!(
        serde_json::from_str::<Value>(&session.incoming.recv().await.unwrap()).unwrap()["type"],
        "hello"
    );

    let mut bridge = bridge::Bridge::with_client(&desk, client.clone())
        .await
        .unwrap();
    let (mut local, _) = tokio_tungstenite::connect_async(format!(
        "{}/ws?token={}",
        bridge.origin.replace("http:", "ws:"),
        bridge.token
    ))
    .await
    .unwrap();
    tokio::time::timeout(ANSWER, bridge.relay.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*bridge.relay.borrow_and_update(), Some(relay.clone()));
    assert!(matches!(local.next().await, Some(Ok(Message::Text(_)))));
    drop(local);
    drop(session);

    // An authenticated hello that no longer advertises a relay clears it.
    h.remote.state.lock().unwrap().relay.url = None;
    let mut previous = desk.clone();
    previous.relay = Some(relay);
    let mut session = client.connect(&previous);
    tokio::time::timeout(ANSWER, session.relay.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*session.relay.borrow(), None);
    let (local, _) = tokio_tungstenite::connect_async(format!(
        "{}/ws?token={}",
        bridge.origin.replace("http:", "ws:"),
        bridge.token
    ))
    .await
    .unwrap();
    tokio::time::timeout(ANSWER, bridge.relay.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*bridge.relay.borrow(), None);
    drop(local);
    drop(bridge);
    drop(session);
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn rust_client_and_bridge_preserve_a_known_relay_when_authenticated_endpoints_are_malformed()
{
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let mut desk = client
        .pair(&invitation.payload, "Endpoint validation")
        .await
        .unwrap();
    let known = Some(format!("https://relay.example/relay/{}", desk.desk_id));
    desk.relay = known.clone();
    // The listener still answers at the paired address, but its authenticated
    // hello has a malformed endpoint list. That is not a relay removal.
    h.remote.state.lock().unwrap().endpoints = vec!["http://invalid.example".into()];
    let mut session = client.connect(&desk);
    let hello = tokio::time::timeout(ANSWER, session.incoming.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&hello).unwrap()["type"],
        "hello"
    );
    assert_eq!(*session.state.borrow(), client::State::Open);
    assert_eq!(*session.relay.borrow(), known);
    assert!(!session.relay.has_changed().unwrap());
    assert!(session.discovery.borrow().is_none());

    let bridge = bridge::Bridge::with_client(&desk, client).await.unwrap();
    let (mut local, _) = tokio_tungstenite::connect_async(format!(
        "{}/ws?token={}",
        bridge.origin.replace("http:", "ws:"),
        bridge.token
    ))
    .await
    .unwrap();
    let hello = tokio::time::timeout(ANSWER, local.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(hello, Message::Text(_)));
    assert_eq!(*bridge.relay.borrow(), known);
    assert!(!bridge.relay.has_changed().unwrap());
    drop(local);
    drop(bridge);
    drop(session);
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn rust_client_companion_cannot_change_settings_or_subscribe_to_room() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Companion).unwrap();
    let desk = client
        .pair(&invitation.payload, "Companion laptop")
        .await
        .unwrap();
    let mut socket = client.open(&desk, None).await.unwrap();
    socket.next().await.unwrap().unwrap();
    for request in [
        json!({"id":1,"sub":"room"}),
        json!({"id":2,"cmd":"settings.update","params":{"patch":{"skillsHome":"/tmp/no"}}}),
    ] {
        socket
            .send(Message::text(request.to_string()))
            .await
            .unwrap();
        let Message::Text(text) = socket.next().await.unwrap().unwrap() else {
            panic!("expected reply");
        };
        let reply: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["code"], "forbidden");
    }
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn pairing_failures_do_not_consume_the_invitation_or_replace_a_pin() {
    struct Locked;
    impl crate::credentials::SecretStore for Locked {
        fn get(&self, _: &str) -> std::io::Result<Option<Vec<u8>>> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &[u8]) -> std::io::Result<()> {
            Err(std::io::Error::other("test store locked"))
        }
        fn delete(&self, _: &str) -> std::io::Result<()> {
            Ok(())
        }
    }
    let h = Harness::new().await;
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let mut invalid = invitation.payload.clone();
    invalid.version = 99;
    assert!(client.pair(&invalid, "Laptop").await.is_err());
    invalid = invitation.payload.clone();
    invalid.expires_at = crate::remote::now() - 1;
    assert!(client.pair(&invalid, "Laptop").await.is_err());
    invalid = invitation.payload.clone();
    invalid.url = invalid.url.replace("https:", "http:");
    assert!(client.pair(&invalid, "Laptop").await.is_err());
    invalid = invitation.payload.clone();
    invalid.desk_key =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sealed::keypair().unwrap().1);
    assert!(client.pair(&invalid, "Laptop").await.is_err());
    assert!(
        client::Client::new(Arc::new(Locked))
            .pair(&invitation.payload, "Laptop")
            .await
            .is_err()
    );
    assert!(h.remote.pairing_result(&invitation.id).unwrap().is_none());
    let paired = client.pair(&invitation.payload, "Laptop").await.unwrap();
    assert_eq!(paired.desk_key, invitation.payload.desk_key);
    assert_eq!(h.remote.devices().len(), 1);
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn rust_client_reports_revoked_only_after_a_pinned_authenticated_rejection() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let desk = client
        .pair(&invitation.payload, "Revocation test")
        .await
        .unwrap();
    let mut session = client.connect(&desk);
    tokio::time::timeout(
        ANSWER,
        session.state.wait_for(|s| *s == client::State::Open),
    )
    .await
    .unwrap()
    .unwrap();
    let mut bridge = bridge::Bridge::with_client(&desk, client.clone())
        .await
        .unwrap();
    let (local, _) = tokio_tungstenite::connect_async(format!(
        "{}/ws?token={}",
        bridge.origin.replace("http:", "ws:"),
        bridge.token
    ))
    .await
    .unwrap();
    tokio::time::timeout(ANSWER, bridge.state.wait_for(|s| *s == client::State::Open))
        .await
        .unwrap()
        .unwrap();
    h.remote.revoke(&h.remote.devices()[0].id).unwrap();
    tokio::time::timeout(
        ANSWER,
        session.state.wait_for(|s| *s == client::State::Revoked),
    )
    .await
    .unwrap()
    .unwrap();
    tokio::time::timeout(
        ANSWER,
        bridge.state.wait_for(|s| *s == client::State::Revoked),
    )
    .await
    .unwrap()
    .unwrap();
    drop(local);
    drop(bridge);
    // Revocation is terminal; a new client session also recognizes an offline revoke.
    tokio::time::timeout(ANSWER, async {
        while session.state.changed().await.is_ok() {}
    })
    .await
    .unwrap();
    assert_eq!(*session.state.borrow(), client::State::Revoked);
    let mut fresh = client.connect(&desk);
    tokio::time::timeout(
        ANSWER,
        fresh.state.wait_for(|s| *s == client::State::Revoked),
    )
    .await
    .unwrap()
    .unwrap();
    drop(fresh);
    drop(session);

    // Pair() saved a device identity for this pin before the handshake failed.
    // Thus connect() actually attempts Noise, rather than failing for a missing key.
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let mut wrong = invitation.payload.clone();
    wrong.desk_key =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sealed::keypair().unwrap().1);
    assert!(client.pair(&wrong, "Wrong pin").await.is_err());
    let mut wrong_desk = desk.clone();
    wrong_desk.desk_key = wrong.desk_key;
    let mut session = client.connect(&wrong_desk);
    tokio::time::timeout(
        ANSWER,
        session.state.wait_for(|s| *s == client::State::Unreachable),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        tokio::time::timeout(
            Duration::from_millis(600),
            session.state.wait_for(|s| *s == client::State::Revoked)
        )
        .await
        .is_err()
    );
    drop(session);
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn rust_client_does_not_trust_a_close_or_an_unsealed_rejection() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let desk = client
        .pair(&invitation.payload, "Network failure test")
        .await
        .unwrap();
    let identity: Identity =
        serde_json::from_slice(&h.remote.identity.read().unwrap().unwrap()).unwrap();
    for forged in [
        None,
        Some(Message::Binary(sealed::DEVICE_REJECTED.to_vec().into())),
        Some(Message::text(
            json!({
                "type":"hello", "protocolVersion":2, "desktopId":desk.desk_id, "mode":"team",
                "endpoints":["https://forged.example/relay/desk"]
            })
            .to_string(),
        )),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut target = desk.clone();
        target.url = format!("https://{}", listener.local_addr().unwrap());
        let tls = server::tls(&identity).unwrap();
        let fake = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let stream = tls.accept(stream).await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            assert!(matches!(socket.next().await, Some(Ok(Message::Binary(_)))));
            if let Some(forged) = forged {
                socket.send(forged).await.unwrap();
            }
            let _ = socket.close(None).await;
        });
        let mut session = client.connect(&target);
        tokio::time::timeout(
            ANSWER,
            session.state.wait_for(|s| *s == client::State::Unreachable),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(*session.relay.borrow(), None);
        assert!(!session.relay.has_changed().unwrap());
        assert!(session.discovery.borrow().is_none());
        assert!(!session.discovery.has_changed().unwrap());
        tokio::time::timeout(ANSWER, fake).await.unwrap().unwrap();
        assert!(
            tokio::time::timeout(
                Duration::from_millis(600),
                session.state.wait_for(|s| *s == client::State::Revoked)
            )
            .await
            .is_err()
        );
        drop(session);
    }
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn a_reconnect_tells_the_desk_the_seat_hello_and_waits_for_its_answer_before_replaying_subscriptions()
 {
    use tokio_tungstenite::tungstenite::protocol::Role;
    let (near, far) = tokio::io::duplex(64 * 1024);
    let mut client_side = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
    let mut desk_side = WebSocketStream::from_raw_socket(far, Role::Server, None).await;
    let hello = (
        7,
        json!({"id":7,"cmd":"client.hello","capabilities":["threads2"]}).to_string(),
    );
    let subs =
        std::collections::BTreeMap::from([(9, json!({"id":9,"sub":{"roster":true}}).to_string())]);
    let (incoming, mut seen) = tokio::sync::mpsc::channel(8);
    let replay = tokio::spawn(async move {
        client::replay(&mut client_side, Some(&hello), &mut false, &subs, &incoming).await
    });
    let first = desk_side
        .next()
        .await
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&first).unwrap()["cmd"],
        "client.hello",
        "the first thing a reconnected seat says is its hello"
    );
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(
        futures_util::FutureExt::now_or_never(desk_side.next()).is_none(),
        "a subscription was replayed before the hello was answered"
    );
    desk_side
        .send(Message::text(json!({"id":7,"ok":true}).to_string()))
        .await
        .unwrap();
    let second = desk_side
        .next()
        .await
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&second).unwrap()["id"], 9);
    assert!(replay.await.unwrap());
    // The app was not told of an answer to a hello it sent long ago.
    assert!(seen.try_recv().is_err());
}

/// Security review L3: a hello the desk had not answered when it dropped is
/// held for its return, not failed; every other command waiting is failed.
#[test]
fn a_hello_caught_by_a_drop_waits_for_the_desk_and_other_commands_fail() {
    let hello = (
        4,
        json!({"id":4,"cmd":"client.hello","params":{}}).to_string(),
    );
    let (failed, waits) =
        client::settle_at_drop(std::collections::BTreeSet::from([3, 4, 5]), Some(&hello));
    assert!(waits);
    let ids: Vec<i64> = failed
        .iter()
        .map(|frame| {
            serde_json::from_str::<Value>(frame).unwrap()["id"]
                .as_i64()
                .unwrap()
        })
        .collect();
    assert_eq!(ids, [3, 5]);
    // Answered already, it is not waited on again.
    let (failed, waits) =
        client::settle_at_drop(std::collections::BTreeSet::from([5]), Some(&hello));
    assert!(!waits);
    assert_eq!(failed.len(), 1);
}

/// Security review L3: a held hello's answer is passed on once, even when
/// replaying the subscriptions after it fails, and not again on the next
/// socket.
#[tokio::test]
async fn a_held_hellos_answer_is_passed_on_once_even_when_the_replay_after_it_fails() {
    use tokio_tungstenite::tungstenite::protocol::Role;
    let hello = (
        7,
        json!({"id":7,"cmd":"client.hello","params":{}}).to_string(),
    );
    let subs =
        std::collections::BTreeMap::from([(9, json!({"id":9,"sub":{"roster":true}}).to_string())]);
    let (incoming, mut seen) = tokio::sync::mpsc::channel(8);
    let mut awaited = true;
    for round in 0..2 {
        let (near, far) = tokio::io::duplex(64 * 1024);
        let mut client_side = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
        let mut desk_side = WebSocketStream::from_raw_socket(far, Role::Server, None).await;
        let desk = tokio::spawn(async move {
            let _ = desk_side.next().await;
            desk_side
                .send(Message::text(
                    json!({"id":7,"ok":true,"result":{}}).to_string(),
                ))
                .await
                .unwrap();
            // The desk drops before the subscriptions are replayed.
            drop(desk_side);
        });
        let _ = client::replay(
            &mut client_side,
            Some(&hello),
            &mut awaited,
            &subs,
            &incoming,
        )
        .await;
        desk.await.unwrap();
        assert!(!awaited, "round {round}");
    }
    let mut answers = 0;
    while let Ok(frame) = seen.try_recv() {
        if serde_json::from_str::<Value>(&frame).unwrap()["id"] == 7 {
            answers += 1;
        }
    }
    assert_eq!(answers, 1);
}

/// The desk's hello, and the longest the runtime was held up while it came.
async fn hello_and_hold_up(session: &mut client::Session) -> (Value, Duration) {
    let start = std::time::Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    let (mut last, mut longest) = (start, Duration::ZERO);
    loop {
        tokio::select! {
            hello = session.incoming.recv() => {
                longest = longest.max(last.elapsed());
                return (serde_json::from_str(&hello.unwrap()).unwrap(), longest);
            }
            _ = tick.tick() => {
                longest = longest.max(last.elapsed());
                last = std::time::Instant::now();
            }
        }
        assert_ne!(
            *session.state.borrow(),
            client::State::Unreachable,
            "gave up after {:?}",
            start.elapsed()
        );
        assert!(start.elapsed() < ANSWER * 2, "no hello");
    }
}

/// A desk that is there but slow says hello late, not never: it opens on the
/// first dial, where it was once hung up on after five seconds, called
/// unreachable, and left minutes before the next.
#[tokio::test]
async fn a_desk_slow_to_say_hello_opens_on_the_first_dial() {
    let (h, room) = Harness::with_computer().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let desk = client.pair(&invitation.payload, "Laptop").await.unwrap();
    *room.slow_hello.lock().unwrap() = Duration::from_secs(6);
    let start = std::time::Instant::now();
    let mut session = client.connect(&desk);
    let (hello, longest) = hello_and_hold_up(&mut session).await;
    assert_eq!(hello["type"], "hello");
    assert!(start.elapsed() >= Duration::from_secs(6));
    assert!(longest < Duration::from_secs(2), "held up for {longest:?}");
}

/// A new connection reads the desk's own key and its providers' from the
/// credential store. While a slow one answers, nothing else on the desk waits.
#[tokio::test]
async fn a_slow_keyring_holds_up_no_other_connection() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let desk = client.pair(&invitation.payload, "Laptop").await.unwrap();
    crate::vault::Vault::open_with_store(h.root.path(), h.desk.log.clone(), h.store.clone())
        .unwrap()
        .create("openai", "OpenAI", "sk-slow")
        .unwrap();
    let (held, holding) = std::sync::mpsc::channel();
    let store = h.store.clone();
    let slow = Duration::from_secs(3);
    let keyring = std::thread::spawn(move || {
        let _keys = store.0.lock().unwrap();
        held.send(()).unwrap();
        std::thread::sleep(slow);
    });
    holding.recv().unwrap();
    let start = std::time::Instant::now();
    let mut session = client.connect(&desk);
    let (hello, longest) = hello_and_hold_up(&mut session).await;
    assert_eq!(hello["type"], "hello");
    assert!(start.elapsed() + Duration::from_millis(500) > slow);
    assert!(longest < Duration::from_secs(1), "held up for {longest:?}");
    keyring.join().unwrap();
}

/// A desk long away is dialled every five minutes. Its link opening says it
/// is back, and the window's own connection dials it then; a link that opens
/// over and over has it dialled no more often than every ten seconds.
#[tokio::test]
async fn a_desk_heard_over_its_link_is_dialled_at_once_and_no_more_often_than_allowed() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let mut desk = client.pair(&invitation.payload, "Laptop").await.unwrap();
    // Something answers there and hangs up: each dial is seen, and fails.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    desk.url = format!("https://{}", listener.local_addr().unwrap());
    desk.relay = None;
    let dials: Arc<std::sync::Mutex<Vec<tokio::time::Instant>>> = Arc::default();
    let seen = dials.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            seen.lock().unwrap().push(tokio::time::Instant::now());
            drop(socket);
        }
    });
    tokio::time::pause();
    let _session = client.connect(&desk);
    let last = || *dials.lock().unwrap().last().unwrap();
    let count = || dials.lock().unwrap().len();
    tokio::time::sleep(Duration::from_hours(1)).await;
    // A minute into one of the long waits.
    let before = count();
    while count() == before {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    tokio::time::sleep(Duration::from_mins(1)).await;
    let waited = count();
    backoff::heard("another-desk");
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(count(), waited, "another desk's link is not this one's");
    let heard = tokio::time::Instant::now();
    backoff::heard(&desk.desk_id);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(count() > waited && last() - heard < Duration::from_secs(2));
    // It opens its link every second for a minute.
    let from = count();
    for _ in 0..60 {
        backoff::heard(&desk.desk_id);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert!((1..=7).contains(&(count() - from)), "{}", count() - from);
}
