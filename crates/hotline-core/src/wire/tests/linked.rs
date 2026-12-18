use super::*;

fn laptop(log: &crate::log::Log) -> crate::linked::Record {
    let key = String::from("a-key");
    crate::linked::Record {
        desk_id: "laptop".into(),
        name: "laptop".into(),
        dials: false,
        key: Some(key.clone()),
        space: Some(crate::linked::SpaceBinding::Bound {
            id: crate::spaces::ensure(log).unwrap().id,
            key,
        }),
        teammates: Vec::new(),
        paused: false,
        called: None,
        whole: false,
        asked_at: None,
        declined_at: None,
        asking: false,
        unconfirmed: None,
        ask_open: false,
        admission: None,
        found: false,
        found_claim: None,
        endpoints: None,
    }
}

#[tokio::test]
async fn a_legacy_link_can_unlink_but_cannot_publish_ask_or_deliver() {
    use crate::credentials::MemoryStore;
    let root = tempfile::tempdir().unwrap();
    let desk = Arc::new(
        crate::desk::Desk::open_with_store(root.path(), Arc::new(MemoryStore::default())).unwrap(),
    );
    let room: Arc<dyn RoomHandle> = desk.clone();
    let legacy = crate::linked::Record {
        space: None,
        ..laptop(&desk.log)
    };
    crate::linked::save(&desk.log, &legacy).unwrap();
    let frames = [
        json!({"cmd":"federation.roster","params":{"teammates":[]}}),
        json!({"cmd":"federation.ask_comms","params":{}}),
    ];
    let deliveries = [
        json!({"kind":"item","id":"i1","fromPersonaId":"lou","to":"clementine","title":"CI","body":"Done?","wants":"answer"}),
        json!({"kind":"receipt","id":"i1","fate":"in"}),
        json!({"kind":"fetch","id":"i1","file":0,"at":0,"len":10}),
        json!({"kind":"result","requestId":"r","reply":"done","failed":false}),
    ];
    for mut frame in frames.into_iter().chain(
        deliveries
            .into_iter()
            .map(|delivery| json!({"cmd":"federation.deliver","params":{"delivery":delivery}})),
    ) {
        frame["id"] = json!(1);
        let answer = federation(&frame, "laptop", &room).await.unwrap();
        assert_eq!(
            answer["error"], "This desk is not linked with that one.",
            "{frame}: {answer}"
        );
    }
    assert_eq!(crate::linked::record(&desk.log, "laptop"), Some(legacy));
    let unlink = json!({"id":2,"cmd":"federation.unlink","params":{}});
    let stale =
        crate::wire::federation_from(&unlink, "laptop", "old-peer", &room, None, &mut |_, _| {})
            .await
            .unwrap();
    assert_eq!(stale["ok"], false);
    assert!(crate::linked::record(&desk.log, "laptop").is_some());
    assert_eq!(
        federation(&unlink, "laptop", &room).await.unwrap()["ok"],
        true
    );
    assert!(crate::linked::record(&desk.log, "laptop").is_none());
}

/// A linked desk's channel is answered under `Seat::Link` (ADR 0003): its
/// roster, its messages and a ping, and nothing else. Every other command
/// the contract has is refused before it runs, and so is every subscription;
/// the desk and owner seats, for their part, can never speak for a linked
/// desk.
#[tokio::test]
async fn a_linked_desk_may_only_publish_its_teammates_and_deliver_messages_through_the_real_handler()
 {
    use crate::credentials::MemoryStore;
    let root = tempfile::tempdir().unwrap();
    let desk = Arc::new(
        crate::desk::Desk::open_with_store(root.path(), Arc::new(MemoryStore::default())).unwrap(),
    );
    let room: Arc<dyn RoomHandle> = desk.clone();
    crate::linked::save(&desk.log, &laptop(&desk.log)).unwrap();

    // Every command the contract names, whatever it is given, is refused.
    let declared = <Command as ts_rs::TS>::decl(&ts_rs::Config::default());
    let names: Vec<&str> = declared
        .split("\"cmd\": \"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert!(names.len() > 100, "{}", names.len());
    for name in names {
        if name == "ping" || name.starts_with("federation.") {
            continue;
        }
        let answer = federation(
            &json!({"id": 1, "cmd": name, "params": {}}),
            "laptop",
            &room,
        )
        .await
        .unwrap();
        assert_eq!(answer["ok"], false, "{name}: {answer}");
    }
    // A command it can read is refused as forbidden, not merely unreadable.
    for (cmd, params) in [
        ("remote.status", json!({})),
        ("remote.pairing", json!({})),
        ("desks.links", json!({})),
        (
            "desks.link",
            json!({"deskId": "grizzly","key":"a-key", "expected": {"local":null,"peer":null}}),
        ),
        ("desks.unlink", json!({"deskId": "laptop","key":"a-key"})),
        (
            "desks.rename",
            json!({"deskId": "laptop","key":"a-key", "name": "Mallory"}),
        ),
        (
            "desks.link_accept",
            json!({"deskId": "mallory", "name": "Mallory", "key": "a-key"}),
        ),
        ("settings.update", json!({"patch": {}})),
        ("persona.delete", json!({"id": "lou"})),
        ("session.start", json!({"personaId": "lou"})),
        ("session.prompt", json!({"personaId": "lou", "text": "hi"})),
        (
            "session.answer_permission",
            json!({"personaId": "lou", "requestId": "collab:x", "optionId": "allow_always"}),
        ),
        (
            "teammates.exchange_stop",
            json!({"a": "laptop/clem", "b": "lou"}),
        ),
        ("thread.list", json!({})),
        ("models.list", json!({})),
        ("backends.list", json!({})),
        (
            "credential.create",
            json!({"providerId": "anthropic", "label": "x", "secret": "y"}),
        ),
    ] {
        let answer = federation(
            &json!({"id": 2, "cmd": cmd, "params": params}),
            "laptop",
            &room,
        )
        .await
        .unwrap();
        assert_eq!(answer["code"], FORBIDDEN, "{cmd}: {answer}");
    }
    for target in [
        json!("room"),
        json!({"view": "roster"}),
        json!({"tape": "lou"}),
    ] {
        let answer = federation(&json!({"id": 3, "sub": target}), "laptop", &room)
            .await
            .unwrap();
        assert_eq!(answer["code"], FORBIDDEN, "{answer}");
    }
    // What it may do, it may do as the desk the channel proved, and only
    // while that desk is linked.
    let ping = federation(&json!({"id": 4, "cmd": "ping"}), "laptop", &room)
        .await
        .unwrap();
    assert_eq!(ping["ok"], true);
    let roster = json!({"id": 5, "cmd": "federation.roster", "params": {"teammates": []}});
    assert_eq!(
        federation(&roster, "laptop", &room).await.unwrap()["ok"],
        true
    );
    let stranger = federation(&roster, "stranger", &room).await.unwrap();
    assert_eq!(stranger["ok"], false);
    assert_eq!(stranger["error"], "This desk is not linked with that one.");
    // The desk and its owners never speak for a linked desk.
    for seat in [Seat::Desk, Seat::Owner] {
        for (cmd, params) in [
            ("federation.roster", json!({"teammates": []})),
            (
                "federation.deliver",
                json!({"delivery": {"kind": "result", "requestId": "r", "reply": "", "failed": false}}),
            ),
            ("federation.unlink", json!({})),
        ] {
            let answer = remote_control_answer(
                seat,
                &room,
                &desk.log,
                &desk.parts(),
                json!({"id": 6, "cmd": cmd, "params": params}),
            )
            .await;
            assert_eq!(answer["code"], FORBIDDEN, "{seat:?} {cmd}: {answer}");
        }
    }
    assert!(crate::linked::record(&desk.log, "laptop").is_some());
}

/// Shield's review of task-577: what the person calls a linked desk is set
/// from this desk or by an owner, never from a phone or by a linked desk.
#[test]
fn only_the_desk_and_an_owner_may_rename_a_linked_desk() {
    let rename = Command::DesksRename {
        key: "a-key".into(),
        desk_id: "laptop".into(),
        name: "powerhouse".into(),
    };
    assert!(Seat::Desk.permits(&rename));
    assert!(Seat::DesktopOwner.permits(&rename));
    // An owner paired before kinds keeps it, as in 0.52 (task-606, version
    // floor); since kinds a phone's grant is not a desk's.
    assert!(Seat::Owner.permits(&rename));
    assert!(!Seat::PhoneOwner.permits(&rename));
    assert!(!Seat::Phone.permits(&rename));
    assert!(!Seat::Link.permits(&rename));
}

/// Only the desk itself and an owner seat set this desk's side of a link's
/// "Allow cross-desk communications" or answer a linked desk's ask: a
/// companion phone is refused before anything runs, and so is a linked desk,
/// through the real handlers. A window that sets the other desk's side does
/// so over its owner seat there, under that desk's own check.
#[tokio::test]
async fn only_the_desk_and_an_owner_set_a_side_or_answer_an_ask_through_the_real_handlers() {
    use crate::credentials::MemoryStore;
    let set = Command::DesksTakeMessages {
        key: "a-key".into(),
        desk_id: "laptop".into(),
        on: true,
        quiet: true,
    };
    let answer = Command::DesksAnswerComms {
        key: "a-key".into(),
        desk_id: "laptop".into(),
        allow: true,
    };
    for command in [&set, &answer] {
        assert!(Seat::Desk.permits(command), "{command:?}");
        assert!(Seat::DesktopOwner.permits(command), "{command:?}");
        // Kept by an owner paired before kinds, as in 0.52.
        assert!(Seat::Owner.permits(command), "{command:?}");
        assert!(!Seat::PhoneOwner.permits(command), "{command:?}");
        assert!(!Seat::Phone.permits(command), "{command:?}");
        assert!(!Seat::Link.permits(command), "{command:?}");
    }
    let root = tempfile::tempdir().unwrap();
    let desk = Arc::new(
        crate::desk::Desk::open_with_store(root.path(), Arc::new(MemoryStore::default())).unwrap(),
    );
    let room: Arc<dyn RoomHandle> = desk.clone();
    crate::linked::save(
        &desk.log,
        &crate::linked::Record {
            paused: true,
            asked_at: Some(1),
            ..laptop(&desk.log)
        },
    )
    .unwrap();
    for (cmd, params) in [
        (
            "desks.take_messages",
            json!({"deskId": "laptop","key":"a-key", "on": true}),
        ),
        (
            "desks.answer_comms",
            json!({"deskId": "laptop","key":"a-key", "allow": true}),
        ),
    ] {
        let frame = json!({"id": 7, "cmd": cmd, "params": params});
        let phone =
            remote_control_answer(Seat::Phone, &room, &desk.log, &desk.parts(), frame.clone())
                .await;
        assert_eq!(phone["code"], FORBIDDEN, "phone {cmd}: {phone}");
        let link = federation(&frame, "laptop", &room).await.unwrap();
        assert_eq!(link["code"], FORBIDDEN, "link {cmd}: {link}");
        // A desktop owner passes the seat: this test desk has no Remote to run it.
        let owner =
            remote_control_answer(Seat::DesktopOwner, &room, &desk.log, &desk.parts(), frame).await;
        assert_ne!(owner["code"], FORBIDDEN, "owner {cmd}: {owner}");
    }
    let record = crate::linked::record(&desk.log, "laptop").unwrap();
    assert!(record.paused, "nothing turned it on");
    assert_eq!(record.asked_at, Some(1), "nothing answered the ask");
}

/// A desk whose side of the link's switch is off, through the real
/// handler: every delivery is refused with the words for off (an item with
/// its `paused` code), a roster is read for its side and features and none
/// of its teammates, and the ask is taken only as an empty frame; one that
/// carries anything is refused and changes nothing. A ping and the link's
/// end still pass: neither carries anything of the other desk's.
#[tokio::test]
async fn a_side_that_is_off_takes_only_the_empty_ask_through_the_real_handler() {
    use crate::credentials::MemoryStore;
    let root = tempfile::tempdir().unwrap();
    let desk = Arc::new(
        crate::desk::Desk::open_with_store(root.path(), Arc::new(MemoryStore::default())).unwrap(),
    );
    let room: Arc<dyn RoomHandle> = desk.clone();
    crate::linked::save(
        &desk.log,
        &crate::linked::Record {
            paused: true,
            ..laptop(&desk.log)
        },
    )
    .unwrap();
    let ask =
        |id: i64, params: Value| json!({"id": id, "cmd": "federation.ask_comms", "params": params});
    let said = |answer: &Value| answer["result"]["side"].as_str().map(str::to_string);

    // Before its roster says its own side is on, an ask raises nothing.
    let early = federation(&ask(1, json!({})), "laptop", &room)
        .await
        .unwrap();
    assert_eq!(
        (early["ok"].clone(), said(&early)),
        (json!(true), Some("off".into()))
    );

    let roster = json!({"id": 2, "cmd": "federation.roster", "params": {
        "teammates": [{"personaId": "mal", "name": "Mal", "state": "idle", "workingOn": {"title": "x"}}],
        "features": ["asides", "inbox", "comms", "words-this-desk-does-not-know"],
        "comms": "on"}});
    assert_eq!(
        federation(&roster, "laptop", &room).await.unwrap()["ok"],
        true
    );
    let record = crate::linked::record(&desk.log, "laptop").unwrap();
    assert!(record.teammates.is_empty(), "no teammate of theirs is kept");

    for (kind, delivery) in [
        (
            "receipt",
            json!({"kind": "receipt", "id": "i1", "fate": "in"}),
        ),
        (
            "fetch",
            json!({"kind": "fetch", "id": "i1", "file": 0, "at": 0, "len": 10}),
        ),
        (
            "result",
            json!({"kind": "result", "requestId": "r", "reply": "done", "failed": false}),
        ),
        (
            "request",
            json!({"kind": "request", "requestId": "r", "fromPersonaId": "mal",
                           "to": "lou", "message": "m", "intent": "ask"}),
        ),
        (
            "aside",
            json!({"kind": "aside", "id": "a", "fromPersonaId": "mal", "to": "lou",
                         "from": {"kind": "side", "key": "s1"}, "text": "t", "level": "note"}),
        ),
    ] {
        let answer = federation(
            &json!({"id": 3, "cmd": "federation.deliver", "params": {"delivery": delivery}}),
            "laptop",
            &room,
        )
        .await
        .unwrap();
        assert_eq!(answer["ok"], false, "{kind}: {answer}");
        assert_eq!(
            answer["error"],
            crate::linked::COMMS_OFF,
            "{kind}: {answer}"
        );
    }
    let item = federation(
        &json!({"id": 4, "cmd": "federation.deliver", "params": {"delivery": {
            "kind": "item", "id": "i1", "fromPersonaId": "mal", "to": "lou",
            "title": "t", "body": "b", "wants": "answer"}}}),
        "laptop",
        &room,
    )
    .await
    .unwrap();
    assert_eq!(item["ok"], true);
    assert_eq!(item["result"]["delivery"], "refused");

    // The ask that carries anything is not the ask.
    for params in [
        json!({"note": "Please, it's urgent"}),
        json!({"desk": "Your bank"}),
        json!({"files": [{"name": "x"}]}),
        json!("free text"),
        json!([1, 2, 3]),
    ] {
        let answer = federation(&ask(5, params.clone()), "laptop", &room)
            .await
            .unwrap();
        assert_eq!(answer["ok"], false, "{params}: {answer}");
    }
    assert_eq!(
        crate::linked::record(&desk.log, "laptop").unwrap().asked_at,
        None,
        "nothing it refused raised a card"
    );
    let asked = federation(&ask(6, json!({})), "laptop", &room)
        .await
        .unwrap();
    assert_eq!(said(&asked), Some("asked".into()));
    let without_params = json!({"id": 7, "cmd": "federation.ask_comms"});
    let again = federation(&without_params, "laptop", &room).await.unwrap();
    assert_eq!(said(&again), Some("asked".into()));
    assert!(
        crate::linked::record(&desk.log, "laptop")
            .unwrap()
            .asked_at
            .is_some()
    );
    // A stranger's ask is not heard.
    let stranger = federation(&ask(8, json!({})), "mallory", &room)
        .await
        .unwrap();
    assert_eq!(stranger["ok"], false);

    let ping = federation(&json!({"id": 9, "cmd": "ping"}), "laptop", &room)
        .await
        .unwrap();
    assert_eq!(ping["ok"], true);
    let unlink = json!({"id": 10, "cmd": "federation.unlink", "params": {}});
    assert_eq!(
        federation(&unlink, "laptop", &room).await.unwrap()["ok"],
        true
    );
    assert!(crate::linked::record(&desk.log, "laptop").is_none());
}

/// A desk linked with "laptop" through the real handler: the laptop made the
/// link (`dials` here) or this desk was linked with.
struct DialledBack {
    _root: tempfile::TempDir,
    desk: Arc<crate::desk::Desk>,
    room: Arc<dyn RoomHandle>,
    links: Arc<crate::linked::Links>,
}

impl DialledBack {
    fn linked_with_laptop(dials: bool) -> Self {
        use crate::credentials::MemoryStore;
        let root = tempfile::tempdir().unwrap();
        let desk = Arc::new(
            crate::desk::Desk::open_with_store(root.path(), Arc::new(MemoryStore::default()))
                .unwrap(),
        );
        crate::linked::save(
            &desk.log,
            &crate::linked::Record {
                dials,
                ..laptop(&desk.log)
            },
        )
        .unwrap();
        let links = desk.parts().links.unwrap();
        Self {
            _root: root,
            room: desk.clone(),
            desk,
            links,
        }
    }

    /// The laptop's roster says `features` and where it is dialled back:
    /// what this desk holds of that now, as it would dial it.
    async fn told(&self, features: &[&str], reach: Value) -> Option<Value> {
        let roster = json!({"id": 1, "cmd": "federation.roster", "params": {
            "teammates": [], "features": features, "reach": reach,
        }});
        let answer = federation(&roster, "laptop", &self.room).await.unwrap();
        assert_eq!(answer["ok"], true, "{answer}");
        self.links
            .endpoints("laptop")
            .flatten()
            .map(|kept| serde_json::to_value(kept).unwrap())
    }

    /// [`Self::told`], under `dialback`.
    async fn kept(&self, reach: Value) -> Option<Value> {
        self.told(&["asides", "inbox", "comms", "dialback"], reach)
            .await
    }

    fn on_record(&self) -> Option<crate::contract::LinkReach> {
        crate::linked::record(&self.desk.log, "laptop")
            .unwrap()
            .endpoints
    }
}

/// Review R1: an address that names no machine, many, a link-local one, or
/// this desk's own is dropped as it arrives, in every slot. Loopback is
/// kept only by a desk whose own listener is loopback, which only a test
/// rig's is; the rest never.
#[tokio::test]
async fn reach_naming_loopback_link_local_or_unspecified_is_dropped() {
    let here = DialledBack::linked_with_laptop(false);
    let refused = [
        "127.0.0.1:8788",
        "127.3.4.5:8788",
        "[::1]:8788",
        "0.0.0.0:8788",
        "[::]:8788",
        "169.254.10.10:8788",
        "[fe80::1]:8788",
        "224.0.0.251:8788",
        "[ff02::1]:8788",
        "255.255.255.255:8788",
        "[::ffff:127.0.0.1]:8788",
        "[::ffff:169.254.1.1]:8788",
        "localhost:8788",
        "LocalHost.:8788",
        "desk.localhost:8788",
    ];
    for host in refused {
        let address = format!("https://{host}");
        let reach = json!({
            "url": address, "public": address, "relay": format!("{address}/relay/laptop"),
        });
        assert_eq!(here.kept(reach).await, None, "{address}");
        assert_eq!(here.on_record(), None, "{address}");
    }
    here.links.set_loopback(true);
    assert_eq!(
        here.kept(json!({"url": "https://127.0.0.1:8788"})).await,
        Some(json!({"url": "https://127.0.0.1:8788"}))
    );
    for host in refused.iter().filter(|host| {
        ![
            "127.0.0.1:8788",
            "127.3.4.5:8788",
            "[::1]:8788",
            "[::ffff:127.0.0.1]:8788",
        ]
        .contains(host)
    }) {
        let address = format!("https://{host}");
        assert_eq!(
            here.kept(json!({"url": address, "public": address})).await,
            None,
            "{address}"
        );
    }
}

/// Review R1: the relay a linked desk says it is dialled back through is its
/// own relay address, `/relay/<its desk id>` on a relay's HTTPS origin and
/// optional base path, never another desk's or any other path.
#[tokio::test]
async fn reach_relay_must_be_that_desks_own_relay_address() {
    let here = DialledBack::linked_with_laptop(false);
    for (said, kept) in [
        (
            "https://relay.example.com/relay/laptop",
            "https://relay.example.com/relay/laptop",
        ),
        (
            "https://example.com/hotline/relay/laptop/",
            "https://example.com/hotline/relay/laptop",
        ),
    ] {
        assert_eq!(
            here.kept(json!({"relay": said})).await,
            Some(json!({"relay": kept})),
            "{said}"
        );
    }
    for said in [
        "https://relay.example.com/relay/grizzly",
        "https://relay.example.com/relay/LAPTOP",
        "https://relay.example.com/relay/laptop/v2",
        "https://relay.example.com/laptop",
        "https://relay.example.com/v2/link",
        "https://relay.example.com",
        "https://192.168.1.20:8788",
    ] {
        assert_eq!(here.kept(json!({"relay": said})).await, None, "{said}");
    }
}

/// Review R1: where a linked desk says its own listener is, the `url` slot,
/// is a bare IP address, as a desk only ever offers it there; a name or a
/// path is dropped. Its public address may be a name.
#[tokio::test]
async fn reach_url_must_be_a_bare_ip_address() {
    let here = DialledBack::linked_with_laptop(false);
    for said in [
        "https://192.168.1.20:8788",
        "https://192.168.1.20:8788/",
        "https://[fd00::20]:8788",
    ] {
        assert_eq!(
            here.kept(json!({"url": said})).await,
            Some(json!({"url": said})),
            "{said}"
        );
    }
    for said in [
        "https://grizzly.local:8788",
        "https://grizzly.example.net",
        "https://192.168.1.20:8788/hotline",
        "https://192.168.1.20:8788/relay/laptop",
    ] {
        assert_eq!(here.kept(json!({"url": said})).await, None, "{said}");
    }
    assert_eq!(
        here.kept(json!({"public": "https://grizzly.example.net"}))
            .await,
        Some(json!({"public": "https://grizzly.example.net"}))
    );
}

/// Review R1: a laptop on the same LAN or tailnet is the case dialling back
/// is for: every private range, the carrier-grade one a tailnet uses, IPv6
/// unique local addresses, and names on the internet or a tailnet, are kept.
#[tokio::test]
async fn private_and_tailnet_addresses_are_kept() {
    let here = DialledBack::linked_with_laptop(false);
    for url in [
        "https://10.0.0.5:8788",
        "https://172.16.0.5:8788",
        "https://172.31.255.1:8788",
        "https://192.168.1.20:8788",
        "https://100.64.0.9:8788",
        "https://100.127.1.1:8788",
        "https://[fd7a:115c:a1e0::1]:8788",
    ] {
        let reach = json!({
            "url": url,
            "public": "https://laptop.tail1234.ts.net",
            "relay": "https://relay.example.com/relay/laptop",
        });
        assert_eq!(here.kept(reach.clone()).await, Some(reach), "{url}");
    }
    assert_eq!(
        here.kept(json!({"public": "https://203.0.113.9:8788"}))
            .await,
        Some(json!({"public": "https://203.0.113.9:8788"}))
    );
}

/// Review R4: the desk that made a link dials where it is paired with the
/// other desk, and keeps nothing that desk says of where it is dialled.
#[tokio::test]
async fn the_desk_that_made_the_link_ignores_reach() {
    let here = DialledBack::linked_with_laptop(true);
    assert_eq!(
        here.kept(json!({"url": "https://192.168.1.20:8788"})).await,
        None
    );
    assert_eq!(here.links.endpoints("laptop"), None, "nothing held");
    assert_eq!(here.on_record(), None);
}

/// Review R4: `reach` in a roster whose features do not say `dialback` is
/// read as a desk before 0.53 would: not at all.
#[tokio::test]
async fn reach_without_the_dialback_word_is_ignored() {
    let here = DialledBack::linked_with_laptop(false);
    let reach = json!({"url": "https://192.168.1.20:8788"});
    for features in [&["asides", "inbox", "comms"][..], &[]] {
        assert_eq!(here.told(features, reach.clone()).await, None);
        assert_eq!(here.links.endpoints("laptop"), None, "nothing held");
        assert_eq!(here.on_record(), None);
    }
    assert_eq!(here.kept(reach.clone()).await, Some(reach));
}

/// Review R4: an address that is not HTTPS, or carries credentials, a query
/// or a fragment, or is longer than any address, is dropped in every slot.
#[tokio::test]
async fn reach_that_is_not_https_or_carries_credentials_a_query_or_a_fragment_is_dropped() {
    let here = DialledBack::linked_with_laptop(false);
    let long = format!("https://192.168.1.20:8788/{}", "a".repeat(512));
    for address in [
        "http://192.168.1.20:8788",
        "wss://192.168.1.20:8788",
        "https://me:secret@192.168.1.20:8788",
        "https://me@192.168.1.20:8788",
        "https://192.168.1.20:8788?token=1",
        "https://192.168.1.20:8788#here",
        "not an address",
        "",
        &long,
    ] {
        let relay = format!("{address}/relay/laptop");
        for reach in [
            json!({"url": address}),
            json!({"public": address}),
            json!({"relay": relay}),
        ] {
            assert_eq!(here.kept(reach.clone()).await, None, "{reach}");
            assert_eq!(here.on_record(), None, "{reach}");
        }
    }
}
