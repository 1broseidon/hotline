use super::*;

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
    crate::linked::save(
        &desk.log,
        &crate::linked::Record {
            desk_id: "laptop".into(),
            name: "laptop".into(),
            dials: false,
            key: Some("a-key".into()),
            teammates: Vec::new(),
            paused: false,
            called: None,
            whole: false,
            asked_at: None,
            declined_at: None,
            asking: false,
            ask_open: false,
            endpoints: None,
        },
    )
    .unwrap();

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
        ("desks.link", json!({"deskId": "grizzly"})),
        ("desks.unlink", json!({"deskId": "laptop"})),
        (
            "desks.rename",
            json!({"deskId": "laptop", "name": "Mallory"}),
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
        desk_id: "laptop".into(),
        name: "powerhouse".into(),
    };
    assert!(Seat::Desk.permits(&rename));
    assert!(Seat::Owner.permits(&rename));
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
        desk_id: "laptop".into(),
        on: true,
        quiet: true,
    };
    let answer = Command::DesksAnswerComms {
        desk_id: "laptop".into(),
        allow: true,
    };
    for command in [&set, &answer] {
        assert!(Seat::Desk.permits(command), "{command:?}");
        assert!(Seat::Owner.permits(command), "{command:?}");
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
            desk_id: "laptop".into(),
            name: "laptop".into(),
            dials: false,
            key: Some("a-key".into()),
            teammates: Vec::new(),
            paused: true,
            called: None,
            whole: false,
            asked_at: Some(1),
            declined_at: None,
            asking: false,
            ask_open: false,
            endpoints: None,
        },
    )
    .unwrap();
    for (cmd, params) in [
        (
            "desks.take_messages",
            json!({"deskId": "laptop", "on": true}),
        ),
        (
            "desks.answer_comms",
            json!({"deskId": "laptop", "allow": true}),
        ),
    ] {
        let frame = json!({"id": 7, "cmd": cmd, "params": params});
        let phone =
            remote_control_answer(Seat::Phone, &room, &desk.log, &desk.parts(), frame.clone())
                .await;
        assert_eq!(phone["code"], FORBIDDEN, "phone {cmd}: {phone}");
        let link = federation(&frame, "laptop", &room).await.unwrap();
        assert_eq!(link["code"], FORBIDDEN, "link {cmd}: {link}");
        // An owner passes the seat: this test desk has no Remote to run it.
        let owner =
            remote_control_answer(Seat::Owner, &room, &desk.log, &desk.parts(), frame).await;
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
            desk_id: "laptop".into(),
            name: "laptop".into(),
            dials: false,
            key: Some("a-key".into()),
            teammates: Vec::new(),
            paused: true,
            called: None,
            whole: false,
            asked_at: None,
            declined_at: None,
            asking: false,
            ask_open: false,
            endpoints: None,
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
