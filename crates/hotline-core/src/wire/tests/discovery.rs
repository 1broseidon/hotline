//! Same-network discovery is the local desk's own (task-606, discovery):
//! only its window looks, claims a found desk or settles one, and only a
//! desktop app's own Remote says it can; a desk invitation its window makes
//! is advertised, and the same one from an owner seat is not.
use super::*;
use crate::contract::FoundDesk;
use crate::credentials::MemoryStore;

fn discovery_commands() -> [Command; 3] {
    [
        Command::DesksDiscover {
            id: None,
            stop: false,
        },
        Command::DesksLinkFound {
            desk: FoundDesk {
                name: "Lou".into(),
                key: "a".repeat(43),
                commit: "b".repeat(43),
                at: vec!["https://192.168.1.9:8788".into()],
                generation: 53,
            },
        },
        Command::DesksLinkSettle {
            join_space: true,
            desk_id: "lou".into(),
            key: "key".into(),
            claim_id: "claim".into(),
            yes: Some(true),
        },
    ]
}

/// A desk with a desktop app's own Remote on a loopback listener, and the
/// parts its wire is given.
fn desk_with_remote() -> (
    tempfile::TempDir,
    Arc<crate::desk::Desk>,
    Arc<crate::remote::Remote>,
    Parts,
) {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let desk = Arc::new(crate::desk::Desk::open_with_store(root.path(), store.clone()).unwrap());
    let room: Arc<dyn RoomHandle> = desk.clone();
    let agents = crate::wire::Agents {
        log: desk.log.clone(),
        room,
        parts: desk.parts(),
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let remote = crate::remote::Remote::open_on(listener, root.path(), agents, store).unwrap();
    let parts = Parts {
        remote: Arc::downgrade(&remote),
        ..desk.parts()
    };
    (root, desk, remote, parts)
}

#[tokio::test]
async fn discover_found_and_settle_are_the_local_desks_only() {
    let away = [
        Seat::PhoneOwner,
        Seat::DesktopOwner,
        Seat::Owner,
        Seat::Phone,
        Seat::Link,
    ];
    for command in &discovery_commands() {
        assert!(Seat::Desk.permits(command), "{command:?}");
        for seat in away {
            assert!(!seat.permits(command), "{seat:?} {command:?}");
        }
        for seat in [Seat::PhoneOwner, Seat::DesktopOwner, Seat::Owner] {
            assert_eq!(
                seat.refusal(command),
                super::super::seat::ON_THAT_COMPUTER,
                "{seat:?}"
            );
        }
    }
    // Through the real handler: refused before it, for every seat away.
    let (_root, desk, remote, parts) = desk_with_remote();
    let air = crate::remote::fake::Air::new();
    remote.use_network(air.network());
    let room: Arc<dyn RoomHandle> = desk.clone();
    let asked = |seat: Seat, cmd: &'static str, params: Value| {
        let (room, log, parts) = (room.clone(), desk.log.clone(), parts.clone());
        async move {
            remote_control_answer(
                seat,
                &room,
                &log,
                &parts,
                json!({"id": 1, "cmd": cmd, "params": params}),
            )
            .await
        }
    };
    let row = json!({
        "name": "Lou",
        "key": "a".repeat(43),
        "commit": "b".repeat(43),
        "at": ["https://192.168.1.9:8788"],
        "generation": 53,
    });
    for seat in away {
        for (cmd, params) in [
            ("desks.discover", json!({})),
            ("desks.link_found", json!({"desk": row})),
            (
                "desks.link_settle",
                json!({"deskId": "lou", "key":"key", "claimId":"claim","yes": true}),
            ),
        ] {
            let answer = asked(seat, cmd, params).await;
            assert_eq!(answer["ok"], false, "{seat:?} {cmd}: {answer}");
            assert_eq!(answer["code"], "forbidden", "{seat:?} {cmd}: {answer}");
        }
    }
    assert_eq!(air.looks_started(), 0);
    // The desk's own window looks.
    let enabled = asked(
        Seat::Desk,
        "remote.configure",
        json!({"enabled": true, "host": "all"}),
    )
    .await;
    assert_eq!(enabled["ok"], true, "{enabled}");
    let look = asked(Seat::Desk, "desks.discover", json!({})).await;
    assert_eq!(look["ok"], true, "{look}");
    assert_eq!(look["result"]["desks"], json!([]));
    assert_eq!(look["result"]["listening"], true);
    // A desk invitation from an owner seat is made and never advertised;
    // the same one from the desk's own window is.
    // (A kind-less owner is told to pair again before it gets that far.)
    let made = asked(
        Seat::DesktopOwner,
        "remote.pairing",
        json!({"kind": "desk"}),
    )
    .await;
    assert_eq!(made["ok"], true, "{made}");
    assert_eq!(air.advertised().len(), 0);
    let made = asked(Seat::Desk, "remote.pairing", json!({"kind": "desk"})).await;
    assert_eq!(made["ok"], true, "{made}");
    assert_eq!(air.advertised().len(), 1);
}

#[tokio::test]
async fn a_served_desk_says_no_desk_discovery() {
    let (_root, desk, remote, parts) = desk_with_remote();
    assert!(
        Seat::Desk
            .capabilities_for(&parts)
            .contains(&super::super::seat::DESK_DISCOVERY)
    );
    for seat in [
        Seat::Owner,
        Seat::DesktopOwner,
        Seat::PhoneOwner,
        Seat::Phone,
    ] {
        assert!(
            !seat
                .capabilities_for(&parts)
                .contains(&super::super::seat::DESK_DISCOVERY),
            "{seat:?}"
        );
    }
    drop(remote);
    // A served desk, which runs agents and a relay.
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = listener.local_addr().unwrap();
    let agents = crate::wire::Agents {
        log: desk.log.clone(),
        room: desk.clone(),
        parts: desk.parts(),
    };
    let served = crate::remote::Remote::open_served_on(
        listener,
        root.path(),
        Some(agents),
        store,
        crate::remote::ServeOptions {
            listen,
            public_url: format!("https://{listen}/room"),
            tls_cert: None,
            tls_key: None,
            letsencrypt: None,
            relay: true,
        },
    )
    .unwrap();
    let parts = Parts {
        remote: Arc::downgrade(&served),
        ..desk.parts()
    };
    assert!(
        !Seat::Desk
            .capabilities_for(&parts)
            .contains(&super::super::seat::DESK_DISCOVERY)
    );
    let room: Arc<dyn RoomHandle> = desk.clone();
    let answer = remote_control_answer(
        Seat::Desk,
        &room,
        &desk.log,
        &parts,
        json!({"id": 1, "cmd": "desks.discover", "params": {}}),
    )
    .await;
    assert_eq!(answer["ok"], false, "{answer}");
    // And a desk with no Remote at all says nothing of it.
    assert!(
        !Seat::Desk
            .capabilities_for(&desk.parts())
            .contains(&super::super::seat::DESK_DISCOVERY)
    );
}

#[test]
fn settling_a_found_link_requires_both_key_and_claim() {
    for params in [
        json!({"deskId":"lou","yes":true}),
        json!({"deskId":"lou","key":"key","yes":false}),
        json!({"deskId":"lou","claimId":"claim"}),
    ] {
        assert!(
            serde_json::from_value::<Command>(json!({"cmd":"desks.link_settle","params":params}))
                .is_err()
        );
    }
}
