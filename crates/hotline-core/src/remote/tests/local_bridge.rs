use super::*;

#[tokio::test]
async fn bridge_authenticates_locally_and_forwards_files_under_the_remote_seat() {
    use crate::remote::bridge::Bridge;
    use base64::engine::general_purpose::STANDARD;
    let h = Harness::new().await;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("uploaded.txt");
    for role in [DeviceRole::Companion, DeviceRole::Owner] {
        let client = client::Client::new(Arc::new(MemoryStore::default()));
        let payload = h.remote.pairing_v2(role).unwrap().payload;
        let desk = client.pair(&payload, "Bridge test").await.unwrap();
        let bridge = Bridge::with_client(&desk, client).await.unwrap();
        let origin = bridge.origin.replace("http:", "ws:");
        assert!(
            tokio_tungstenite::connect_async(format!("{origin}/ws?token=wrong"))
                .await
                .is_err()
        );
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("{origin}/ws?token={}", bridge.token))
                .await
                .unwrap();
        let hello = socket.next().await.unwrap().unwrap();
        assert!(hello.to_text().unwrap().contains("hello"));
        async fn ask(
            socket: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
            cmd: &str,
            params: Value,
        ) -> Value {
            socket
                .send(Message::text(
                    json!({"id":1,"cmd":cmd,"params":params}).to_string(),
                ))
                .await
                .unwrap();
            let frame = tokio::time::timeout(ANSWER, socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            serde_json::from_str(frame.to_text().unwrap()).unwrap()
        }
        let upload = ask(&mut socket, "files.upload_start", json!({"path":path})).await;
        if role == DeviceRole::Companion {
            assert_eq!(upload["code"], "forbidden");
            assert!(!path.exists());
            assert_eq!(
                ask(
                    &mut socket,
                    "files.upload_start",
                    json!({"name":"refused.txt"})
                )
                .await["code"],
                "forbidden"
            );
            assert!(!h.root.path().join("uploads").exists());
            assert_eq!(
                ask(&mut socket, "files.browse", json!({"path":root.path()})).await["code"],
                "forbidden"
            );
            assert_eq!(
                ask(
                    &mut socket,
                    "files.download",
                    json!({"path":path,"offset":0})
                )
                .await["code"],
                "forbidden"
            );
            continue;
        }
        assert_eq!(upload["ok"], true, "{upload}");
        assert_eq!(upload["result"]["path"], json!(path));
        for params in [
            json!({}),
            json!({"name":"a","path":path}),
            json!({"name":null}),
        ] {
            assert_eq!(
                ask(&mut socket, "files.upload_start", params).await["ok"],
                false
            );
        }
        for name in [
            "",
            ".",
            "..",
            "../escape",
            "/absolute",
            "sub/file",
            "sub\\file",
            "C:drive",
            "bad\0name",
        ] {
            assert_eq!(
                ask(&mut socket, "files.upload_start", json!({"name":name})).await["ok"],
                false,
                "accepted {name:?}"
            );
        }
        let named = ask(
            &mut socket,
            "files.upload_start",
            json!({"name":"notes.txt"}),
        )
        .await;
        assert_eq!(named["ok"], true, "{named}");
        assert_eq!(named["result"]["offset"], 0);
        let staged_path = std::path::PathBuf::from(named["result"]["path"].as_str().unwrap());
        assert_eq!(staged_path.file_name().unwrap(), "notes.txt");
        // The desk names paths resolved, and macOS's temporary folder is
        // behind a symlink (/var is /private/var).
        assert_eq!(
            staged_path.parent().unwrap().parent().unwrap(),
            dunce::canonicalize(h.root.path()).unwrap().join("uploads")
        );
        assert!(!staged_path.exists());
        let named_id = &named["result"]["uploadId"];
        assert_eq!(
            ask(
                &mut socket,
                "files.upload_chunk",
                json!({"uploadId":named_id,"offset":0,"data":STANDARD.encode(b"staged attachment")})
            )
            .await["ok"],
            true
        );
        assert_eq!(
            ask(
                &mut socket,
                "files.upload_finish",
                json!({"uploadId":named_id})
            )
            .await["result"]["path"],
            json!(staged_path)
        );
        assert_eq!(std::fs::read(&staged_path).unwrap(), b"staged attachment");
        let cancelled = ask(
            &mut socket,
            "files.upload_start",
            json!({"name":"notes.txt"}),
        )
        .await;
        let cancelled_path =
            std::path::PathBuf::from(cancelled["result"]["path"].as_str().unwrap());
        assert_ne!(cancelled_path, staged_path);
        assert!(cancelled_path.parent().unwrap().exists());
        assert_eq!(
            ask(
                &mut socket,
                "files.upload_cancel",
                json!({"uploadId":cancelled["result"]["uploadId"]})
            )
            .await["ok"],
            true
        );
        assert!(!cancelled_path.parent().unwrap().exists());
        let unfinished_named = ask(
            &mut socket,
            "files.upload_start",
            json!({"name":"unfinished.txt"}),
        )
        .await;
        let unfinished_named_path =
            std::path::PathBuf::from(unfinished_named["result"]["path"].as_str().unwrap());

        let id = &upload["result"]["uploadId"];
        assert_eq!(
            ask(
                &mut socket,
                "files.upload_chunk",
                json!({"uploadId":id,"offset":0,"data":STANDARD.encode(b"hello laptop")})
            )
            .await["ok"],
            true
        );
        assert!(!path.exists(), "destination stays absent until finish");
        assert_eq!(
            ask(
                &mut socket,
                "files.upload_chunk",
                json!({"uploadId":id,"offset":0,"data":"YQ=="})
            )
            .await["ok"],
            false
        );
        let (mut other, _) =
            tokio_tungstenite::connect_async(format!("{origin}/ws?token={}", bridge.token))
                .await
                .unwrap();
        other.next().await.unwrap().unwrap();
        assert_eq!(
            ask(&mut other, "files.upload_finish", json!({"uploadId":id})).await["ok"],
            false
        );
        assert_eq!(
            ask(&mut socket, "files.upload_finish", json!({"uploadId":id})).await["ok"],
            true
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"hello laptop");
        let downloaded = ask(
            &mut socket,
            "files.download",
            json!({"path":path,"offset":0}),
        )
        .await;
        assert_eq!(
            STANDARD
                .decode(downloaded["result"]["data"].as_str().unwrap())
                .unwrap(),
            b"hello laptop"
        );
        assert_eq!(
            ask(&mut socket, "files.browse", json!({"path":root.path()})).await["result"]["entries"]
                [0]["name"],
            "uploaded.txt"
        );
        assert_eq!(
            ask(&mut socket, "files.upload_start", json!({"path":path})).await["ok"],
            false
        );
        let unfinished = root.path().join("unfinished");
        assert_eq!(
            ask(
                &mut socket,
                "files.upload_start",
                json!({"path":unfinished})
            )
            .await["ok"],
            true
        );
        drop(bridge);
        tokio::time::timeout(ANSWER, async {
            while std::fs::read_dir(root.path()).unwrap().count() != 1
                || unfinished_named_path.parent().unwrap().exists()
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert!(!unfinished.exists());
    }
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn bridge_viewer_preserves_binary_frames_and_takeover_without_exporting_the_bearer() {
    let (port, asked) = fake_computer().await;
    let (h, room) = Harness::with_computer().await;
    *room.viewer.lock().unwrap() = Some(format!("http://127.0.0.1:{port}/#secret-bearer"));
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let payload = h.remote.pairing_v2(DeviceRole::Owner).unwrap().payload;
    let desk = client.pair(&payload, "Viewer laptop").await.unwrap();
    let bridge = bridge::Bridge::with_client(&desk, client).await.unwrap();
    let url = format!("{}/computer/ada/ws", bridge.origin.replace("http:", "ws:"));
    assert!(!url.contains("secret-bearer"));
    assert!(!url.contains(&bridge.token));
    let protocol = format!(
        "hotline-viewer.{}",
        bridge.viewer_token("ada", Viewer::Computer)
    );
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert(
        http::header::SEC_WEBSOCKET_PROTOCOL,
        protocol.parse().unwrap(),
    );
    let (mut socket, response) = tokio_tungstenite::connect_async(request).await.unwrap();
    assert_eq!(
        response.headers()[http::header::SEC_WEBSOCKET_PROTOCOL],
        protocol
    );
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        Message::binary(b"\x89PNG frame".to_vec())
    );
    socket
        .send(Message::text("{\"type\":\"takeover\"}"))
        .await
        .unwrap();
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        Message::text("{\"type\":\"takeover\"}")
    );
    assert_eq!(
        asked.lock().unwrap().as_deref(),
        Some("token=secret-bearer")
    );
    h.remote.revoke(&h.remote.devices()[0].id).unwrap();
    assert!(!matches!(
        tokio::time::timeout(ANSWER, socket.next()).await.unwrap(),
        Some(Ok(Message::Text(_) | Message::Binary(_)))
    ));
    h.remote.configure(false, network::ALL).await.unwrap();
}

/// The window's side of a bridge: its socket, past the bridge's hello.
async fn window_on(
    bridge: &bridge::Bridge,
) -> WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "{}/ws?token={}",
        bridge.origin.replace("http:", "ws:"),
        bridge.token
    ))
    .await
    .unwrap();
    let hello = tokio::time::timeout(ANSWER, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(hello.to_text().unwrap().contains("hello"));
    socket
}

/// The window's frames, read until `done` says it has what it waited for or
/// `within` runs out; every frame read is kept so a failure can say what came.
async fn read_until(
    socket: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    within: Duration,
    mut done: impl FnMut(&[Value]) -> bool,
) -> (Vec<Value>, bool) {
    let mut seen = Vec::new();
    let reached = tokio::time::timeout(within, async {
        loop {
            if done(&seen) {
                return;
            }
            let Some(Ok(frame)) = socket.next().await else {
                return std::future::pending().await;
            };
            if let Ok(text) = frame.to_text()
                && let Ok(value) = serde_json::from_str::<Value>(text)
            {
                seen.push(value);
            }
        }
    })
    .await
    .is_ok();
    (seen, reached)
}

/// The desk's room hears a settings change: a line on the room stream.
fn change(id: i64, home: &str) -> Message {
    Message::text(
        json!({"id":id,"cmd":"settings.update","params":{"patch":{"skillsHome":home}}}).to_string(),
    )
}

/// task-581: the window sent one subscription twice under one id, the desk
/// refused the second as already open, and the bridge forgot the first, so a
/// reconnect to the desk did not ask for it again and the window heard nothing.
#[tokio::test]
async fn a_subscription_whose_duplicate_was_refused_is_still_replayed_after_the_desk_reconnects() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let payload = h.remote.pairing_v2(DeviceRole::Owner).unwrap().payload;
    let desk = client.pair(&payload, "Duplicate watch").await.unwrap();
    let mut bridge = bridge::Bridge::with_client(&desk, client).await.unwrap();
    let mut window = window_on(&bridge).await;

    let watch = Message::text(json!({"id":5,"sub":"room"}).to_string());
    window.send(watch.clone()).await.unwrap();
    window.send(watch).await.unwrap();
    let (seen, reached) = read_until(&mut window, ANSWER, |seen| {
        seen.iter()
            .any(|f| f["sub"] == 5 && f.get("snapshot").is_some())
            && seen.iter().any(|f| f["id"] == 5 && f["ok"] == false)
    })
    .await;
    assert!(
        reached,
        "the desk opened one and refused the other: {seen:?}"
    );
    let refusal = seen
        .iter()
        .find(|f| f["id"] == 5 && f["ok"] == false)
        .unwrap();
    assert!(
        refusal["error"].as_str().unwrap().contains("already open"),
        "{refusal}"
    );

    // The desk goes away and comes back under the still-open window socket.
    h.remote.configure(false, network::ALL).await.unwrap();
    tokio::time::timeout(
        ANSWER,
        bridge.state.wait_for(|s| *s == client::State::Unreachable),
    )
    .await
    .unwrap()
    .unwrap();
    h.remote.configure(true, network::ALL).await.unwrap();
    let (seen, reached) = read_until(&mut window, ANSWER, |seen| {
        seen.iter()
            .any(|f| f["sub"] == 5 && f.get("snapshot").is_some())
    })
    .await;
    assert!(
        reached,
        "the reconnected desk was not asked for the open subscription again: {seen:?}"
    );

    // And what the desk writes after it still reaches the window.
    window
        .send(change(6, "/tmp/duplicate-watch-skills"))
        .await
        .unwrap();
    let (seen, reached) = read_until(&mut window, ANSWER, |seen| {
        seen.iter().any(|f| f["id"] == 6)
            && seen.iter().any(|f| {
                f["sub"] == 5
                    && f.get("event").is_some()
                    && f.to_string().contains("/tmp/duplicate-watch-skills")
            })
    })
    .await;
    assert!(
        reached,
        "the room's new line never reached the window: {seen:?}"
    );
    drop(window);
    drop(bridge);
    h.remote.configure(false, network::ALL).await.unwrap();
}

/// task-581: a subscription asked for while the desk could not be reached was
/// answered "unreachable" and never asked for when the desk came back.
#[tokio::test]
async fn a_subscription_asked_for_while_the_desk_is_unreachable_opens_when_it_returns() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let payload = h.remote.pairing_v2(DeviceRole::Owner).unwrap().payload;
    let desk = client.pair(&payload, "Watch while away").await.unwrap();
    let mut bridge = bridge::Bridge::with_client(&desk, client).await.unwrap();
    let mut window = window_on(&bridge).await;

    h.remote.configure(false, network::ALL).await.unwrap();
    tokio::time::timeout(
        ANSWER,
        bridge.state.wait_for(|s| *s == client::State::Unreachable),
    )
    .await
    .unwrap()
    .unwrap();
    window
        .send(Message::text(json!({"id":7,"sub":"room"}).to_string()))
        .await
        .unwrap();
    // A command behind it is answered as unreachable: the bridge read both
    // while the desk was away, so the watch was not carried by a new socket.
    window
        .send(Message::text(json!({"id":8,"cmd":"ping"}).to_string()))
        .await
        .unwrap();
    let (seen, reached) = read_until(&mut window, ANSWER, |seen| {
        seen.iter().any(|f| f["id"] == 8)
    })
    .await;
    assert!(reached, "{seen:?}");
    let ping = seen.iter().find(|f| f["id"] == 8).unwrap();
    assert!(
        ping["error"]
            .as_str()
            .is_some_and(|e| e.contains("unreachable")),
        "the desk was away when the watch was asked for: {ping}"
    );
    assert!(
        !seen.iter().any(|f| f["id"] == 7 && f["ok"] == false),
        "a watch the bridge will ask for when the desk returns is not refused: {seen:?}"
    );

    h.remote.configure(true, network::ALL).await.unwrap();
    let (seen, reached) = read_until(&mut window, ANSWER, |seen| {
        seen.iter()
            .any(|f| f["sub"] == 7 && f.get("snapshot").is_some())
    })
    .await;
    assert!(
        reached,
        "the returned desk was never asked for the watch: {seen:?}"
    );
    assert_eq!(
        seen.iter()
            .filter(|f| f["id"] == 7 && f["ok"] == true)
            .count(),
        1,
        "{seen:?}"
    );
    window
        .send(change(9, "/tmp/watch-while-away"))
        .await
        .unwrap();
    let (seen, reached) = read_until(&mut window, ANSWER, |seen| {
        seen.iter().any(|f| f["id"] == 9)
            && seen.iter().any(|f| {
                f["sub"] == 7
                    && f.get("event").is_some()
                    && f.to_string().contains("/tmp/watch-while-away")
            })
    })
    .await;
    assert!(
        reached,
        "the room's new line never reached the window: {seen:?}"
    );
    assert!(
        !seen
            .iter()
            .any(|f| f["sub"] == 7 && f.get("snapshot").is_some()),
        "one snapshot, not two: {seen:?}"
    );
    drop(window);
    drop(bridge);
    h.remote.configure(false, network::ALL).await.unwrap();
}

/// Owner, 2026-12-08: a window on a desk that could not be reached was told
/// "unreachable" in answer to its hello, took that for a core too old to talk
/// to, and opened another socket at once. Each socket was a new session
/// dialling from the start of its schedule, and each said Connecting, then
/// Unreachable: a new list for the window a few times a second, for as long
/// as the desk was gone. The hello now waits for the desk, the one session
/// keeps its schedule, and the desk is said unreachable once.
#[tokio::test]
async fn a_windows_hello_while_the_desk_is_away_waits_for_it_and_the_desk_is_said_unreachable_once()
{
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let payload = h.remote.pairing_v2(DeviceRole::Owner).unwrap().payload;
    let desk = client.pair(&payload, "Hello while away").await.unwrap();
    h.remote.configure(false, network::ALL).await.unwrap();
    let mut bridge = bridge::Bridge::with_client(&desk, client).await.unwrap();
    let (mut window, _) = tokio_tungstenite::connect_async(format!(
        "{}/ws?token={}",
        bridge.origin.replace("http:", "ws:"),
        bridge.token
    ))
    .await
    .unwrap();
    let hello = json!({"id":1,"cmd":"client.hello","params":{"capabilities":["threads2"]}});
    window.send(Message::text(hello.to_string())).await.unwrap();
    tokio::time::timeout(
        ANSWER,
        bridge.state.wait_for(|s| *s == client::State::Unreachable),
    )
    .await
    .unwrap()
    .unwrap();
    bridge.state.borrow_and_update();

    // Dialled again at a half, one and two seconds: the hello is not
    // answered, and the shell hears nothing new about the desk.
    let (seen, _) = read_until(&mut window, Duration::from_secs(4), |_| false).await;
    assert!(
        !seen.iter().any(|f| f["id"] == 1),
        "the hello waits for the desk: {seen:?}"
    );
    assert!(!bridge.state.has_changed().unwrap());
    assert_eq!(*bridge.state.borrow(), client::State::Unreachable);

    // A command is still told at once that the desk is away.
    window
        .send(Message::text(json!({"id":2,"cmd":"ping"}).to_string()))
        .await
        .unwrap();
    let (seen, reached) = read_until(&mut window, ANSWER, |seen| {
        seen.iter().any(|f| f["id"] == 2)
    })
    .await;
    assert!(reached, "{seen:?}");
    assert!(
        seen.iter()
            .find(|f| f["id"] == 2)
            .and_then(|f| f["error"].as_str())
            .is_some_and(|e| e.contains("unreachable")),
        "{seen:?}"
    );

    // The desk returns: the window's own hello is answered, once.
    h.remote.configure(true, network::ALL).await.unwrap();
    let (seen, reached) = read_until(&mut window, ANSWER, |seen| {
        seen.iter().any(|f| f["id"] == 1)
    })
    .await;
    assert!(reached, "the returned desk answered the hello: {seen:?}");
    assert!(seen.iter().any(|f| f["type"] == "hello"), "{seen:?}");
    let answer = seen.iter().find(|f| f["id"] == 1).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(*bridge.state.borrow(), client::State::Open);
    let (seen, _) = read_until(&mut window, Duration::from_millis(500), |_| false).await;
    assert!(
        !seen.iter().any(|f| f["id"] == 1),
        "answered once: {seen:?}"
    );
    drop(window);
    drop(bridge);
    h.remote.configure(false, network::ALL).await.unwrap();
}

/// A window that closed on an older desk, and opened once that desk was
/// updated, was still shown it as needing the update: each window's own
/// connection starts as current and said only a change from that.
#[tokio::test]
async fn a_desk_updated_while_the_window_was_closed_is_not_shown_as_outdated() {
    let h = Harness::new().await;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let invitation = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let desk = client.pair(&invitation.payload, "Laptop").await.unwrap();
    h.remote.speak_as(52);
    let mut bridge = bridge::Bridge::with_client(&desk, client).await.unwrap();
    let window = window_on(&bridge).await;
    tokio::time::timeout(ANSWER, bridge.outdated.wait_for(|old| *old))
        .await
        .unwrap()
        .unwrap();
    drop(window);

    h.remote.speak_as(crate::remote::floor::GENERATION);
    let _window = window_on(&bridge).await;
    tokio::time::timeout(ANSWER, bridge.outdated.wait_for(|old| !*old))
        .await
        .expect("the updated desk is still shown as outdated")
        .unwrap();
}
