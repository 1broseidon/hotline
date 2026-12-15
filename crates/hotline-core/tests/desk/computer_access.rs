//! A single laptop needs no configuration or partner. The desktop can
//! observe its empty access list without ever starting its remote listener.
use super::*;
use hotline_core::remote::Remote;
use hotline_core::wire::Agents;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn computer_access_is_off_until_an_authenticated_teammate_is_selected() {
    let root = tempfile::tempdir().unwrap();
    let desk = Arc::new(common::open_desk(root.path()).unwrap());
    let remote = Remote::open_on(
        std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
        root.path(),
        Agents {
            log: desk.log.clone(),
            room: desk.clone(),
            parts: desk.parts(),
        },
        common::store(),
    )
    .unwrap();
    let mut parts = desk.parts();
    parts.remote = Arc::downgrade(&remote);
    let door = Door::bind(desk.log.clone(), TOKEN.to_string(), desk, parts).unwrap();
    let port = door.port();
    let running = tokio::spawn(door.run());
    let mut client = Client::connect(port, TOKEN).await;
    let access = client.call("desks.access", json!({})).await;
    assert_eq!(access["ok"], true, "{access}");
    assert_eq!(
        access["result"],
        json!({"allowed":false,"always":[],"active":[],"grants":[],"recent":[]})
    );
    let sub = client.subscribe(json!({"view":"computerAccess"})).await;
    let first = client
        .next_where(Duration::from_secs(8), |frame| {
            is_sub(frame, sub, "snapshot")
        })
        .await;
    assert_eq!(first["snapshot"], json!([]));
    for (cmd, params) in [
        (
            "desks.answer",
            json!({"ask":"not-waiting","answer":"always"}),
        ),
        (
            "desks.decide",
            json!({"operation":"not-waiting","allow":true}),
        ),
        ("desks.stop", json!({"operation":"not-running"})),
        (
            "federation.mcp",
            json!({"teammate":"bob","turn":"fake","target":"here","request":{"method":"tools/list"}}),
        ),
    ] {
        let reply = client.call(cmd, params).await;
        assert_eq!(reply["ok"], false, "{cmd}: {reply}");
    }
    let asks = client.subscribe(json!({"view":"deskAsks"})).await;
    let none = client
        .next_where(Duration::from_secs(8), |frame| {
            is_sub(frame, asks, "snapshot")
        })
        .await;
    assert_eq!(none["snapshot"], json!([]));
    let switch = client.call("desks.work", json!({})).await;
    assert_eq!(switch["result"], json!({"allowed":false}), "{switch}");
    assert!(!root.path().join("desk-work.json").exists());
    assert!(!root.path().join("desk-access.json").exists());
    assert!(!root.path().join("desk-operations.sqlite3").exists());
    running.abort();
}
