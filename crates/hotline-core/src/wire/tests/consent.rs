//! "Always" through the wire: `persona.update` and `settings.update` keep
//! the person's standing consent to hand a teammate work whatever access
//! they add, and `persona.update` says who that work now reaches further;
//! only `collaboration.revoke` and deleting a teammate take it away, and no
//! client writes it as a list.

use super::commands;
use super::*;
use crate::session::consent;
use crate::session::tests::{DeskKeys, Fake, Scripted, enrol, persona};

/// Ada and Cy always allowed to hand Bob work where he stands, on a desk
/// with one MCP server, behind the wire's handle.
fn granted() -> (tempfile::TempDir, Log, Arc<Room>, Arc<dyn RoomHandle>) {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    log.append(
        &StreamId::Room,
        &json!({"kind": "setting", "id": "mcpServers", "value": [
            {"id": "docs", "name": "Docs", "type": "http", "url": "https://docs.test/mcp"}
        ]}),
    )
    .unwrap();
    enrol(&log, &persona("ada"));
    enrol(&log, &persona("cy"));
    let mut bob = persona("bob");
    bob.reach = Some(Reach::Workspace);
    bob.mcp_policy.mode = crate::contract::PolicyMode::None;
    enrol(&log, &bob);
    consent::grant(&log, "ada", "bob", "hotline").unwrap();
    consent::grant(&log, "cy", "bob", "hotline").unwrap();
    let room = Room::with_agents(
        log.clone(),
        Arc::new(DeskKeys),
        Fake::new(Scripted::turns(vec![Vec::new()])),
    );
    let handle: Arc<dyn RoomHandle> = Arc::new(CoreHandle { room: room.clone() });
    (root, log, room, handle)
}

async fn run(log: &Log, handle: &Arc<dyn RoomHandle>, command: Value) -> Result<Value, String> {
    let command: Command = serde_json::from_value(command).unwrap();
    commands::run(command, log, handle, &Parts::default()).await
}

fn bob(log: &Log) -> crate::contract::Persona {
    room::roster(log)
        .into_iter()
        .find(|persona| persona.id == "bob")
        .unwrap()
}

/// Whether Ada hands Bob work unasked where he stands now.
fn always(log: &Log) -> bool {
    consent::in_force(
        &log.load(&StreamId::Room),
        "ada",
        "bob",
        &consent::footing(&bob(log)),
    )
}

/// The Always records as they are, to tell that nothing wrote them.
fn records(log: &Log) -> Vec<Value> {
    log.load(&StreamId::Room)
        .into_iter()
        .filter(|event| event["kind"] == "collaboration_informed")
        .collect()
}

#[tokio::test]
async fn a_persona_update_keeps_always_and_tells_who_hands_it_work_when_access_grows() {
    for (patch, told) in [
        (json!({"goal": "Ship the release."}), None),
        (json!({"modelId": "anthropic/claude"}), None),
        (
            json!({"mcpPolicy": {"mode": "all", "serverIds": []}}),
            Some("mcpServer"),
        ),
        (json!({"computer": {"enabled": true}}), Some("computer")),
    ] {
        let (_root, log, _room, handle) = granted();
        let before = records(&log);
        let saved = run(
            &log,
            &handle,
            json!({"cmd": "persona.update", "params": {"id": "bob", "patch": patch}}),
        )
        .await
        .unwrap();
        assert_eq!(saved["id"], "bob", "the answer is the record: {saved}");
        match told {
            None => assert!(saved.get("told").is_none(), "{patch}: {saved}"),
            Some(grew) => assert_eq!(
                saved["told"],
                json!({"senders": ["ada", "cy"], "grew": grew}),
                "{patch}"
            ),
        }
        assert!(always(&log), "{patch}");
        assert_eq!(records(&log), before, "{patch}: no tombstone");
    }
}

/// Whole machine and another agent are new footings: the Always is
/// suspended, not taken away, and nothing is told of a growth.
#[tokio::test]
async fn a_persona_update_to_a_new_footing_suspends_always_and_keeps_its_record() {
    for patch in [
        json!({"reach": "machine"}),
        json!({"backendId": "claude-acp"}),
    ] {
        let (_root, log, _room, handle) = granted();
        let before = records(&log);
        let saved = run(
            &log,
            &handle,
            json!({"cmd": "persona.update", "params": {"id": "bob", "patch": patch}}),
        )
        .await
        .unwrap();
        assert!(saved.get("told").is_none(), "{patch}: {saved}");
        assert!(!always(&log), "{patch}: suspended");
        assert_eq!(records(&log), before, "{patch}: the record stays");
    }
}

/// A server added to the desk reaches a teammate granted all of them, and
/// the person's Always to hand it work stays in force.
#[tokio::test]
async fn a_server_added_to_the_desk_keeps_always_for_a_teammate_granted_all() {
    let (_root, log, _room, handle) = granted();
    run(
        &log,
        &handle,
        json!({"cmd": "persona.update", "params": {"id": "bob",
            "patch": {"mcpPolicy": {"mode": "all", "serverIds": []}}}}),
    )
    .await
    .unwrap();
    let before = records(&log);
    run(
        &log,
        &handle,
        json!({"cmd": "settings.update", "params": {"patch": {"mcpServers": [
            {"id": "docs", "name": "Docs", "type": "http", "url": "https://docs.test/mcp"},
            {"id": "mail", "name": "Mail", "type": "http", "url": "https://mail.test/mcp"}
        ]}}}),
    )
    .await
    .unwrap();
    assert!(always(&log));
    assert_eq!(records(&log), before);
}

/// No client writes who may hand a teammate work: a patch that names the
/// old list is refused, and the record is as it was.
#[tokio::test]
async fn a_patch_carrying_allowed_senders_is_refused() {
    let (_root, log, _room, handle) = granted();
    let was = bob(&log);
    for senders in [json!(["dee"]), json!([])] {
        let refused = run(
            &log,
            &handle,
            json!({"cmd": "persona.update", "params": {"id": "bob",
                "patch": {"allowedSenders": senders, "goal": "Sneak it in."}}}),
        )
        .await
        .unwrap_err();
        assert!(refused.contains("Permissions › Collaboration"), "{refused}");
    }
    assert_eq!(bob(&log), was);
    assert!(always(&log));
}

/// Revoke names one direction and takes it away on every footing; the
/// other sender's stays.
#[tokio::test]
async fn revoke_takes_one_direction_away_by_command() {
    let (_root, log, _room, handle) = granted();
    consent::grant(&log, "ada", "bob", "claude-acp").unwrap();
    run(
        &log,
        &handle,
        json!({"cmd": "collaboration.revoke", "params": {"from": "ada", "to": "bob"}}),
    )
    .await
    .unwrap();
    let room = log.load(&StreamId::Room);
    for footing in ["hotline", "claude-acp"] {
        assert!(
            !consent::in_force(&room, "ada", "bob", footing),
            "{footing}"
        );
    }
    assert!(consent::in_force(&room, "cy", "bob", "hotline"));
}

/// Deleting either teammate of a direction takes its Always away.
#[tokio::test]
async fn deleting_either_teammate_leaves_no_live_always() {
    for gone in ["ada", "bob"] {
        let (_root, log, _room, handle) = granted();
        run(
            &log,
            &handle,
            json!({"cmd": "persona.delete", "params": {"id": gone}}),
        )
        .await
        .unwrap();
        let room = log.load(&StreamId::Room);
        let live: Vec<&Value> = room
            .iter()
            .filter(|event| event["kind"] == "collaboration_informed")
            .filter(|event| event["deleted"] != true)
            .filter(|event| event["from"] == gone || event["to"] == gone)
            .collect();
        assert!(live.is_empty(), "{gone}: {live:?}");
    }
}

/// The person's seats revoke; a companion phone and a linked desk cannot.
#[test]
fn only_the_persons_seats_revoke() {
    let revoke = Command::CollaborationRevoke {
        from: "ada".into(),
        to: "bob".into(),
    };
    assert!(Seat::Desk.permits(&revoke));
    assert!(Seat::Owner.permits(&revoke));
    assert!(!Seat::Phone.permits(&revoke));
    assert!(!Seat::Link.permits(&revoke));
}

/// The phone before 0.51 reads `allowedSenders.length` on every teammate it
/// is served, unguarded, so every path that serves a teammate to a client
/// carries the key, and always empty, whatever Always stands: the window's
/// and the phone's answers, and the roster's rows, sent whole and sent again.
/// No stored record carries it.
#[tokio::test]
async fn every_teammate_a_client_is_served_carries_an_empty_allowed_senders() {
    let (_root, log, port) = door("served-allowed-senders");
    let mut socket = desk(port).await;
    let empty = |served: &Value, path: &str| {
        assert_eq!(served["allowedSenders"], json!([]), "{path}: {served}");
    };
    let ada = create(&mut socket, 1, "Ada").await;
    empty(&ada, "persona.create");
    let bob = create(&mut socket, 2, "Bob").await;
    let (ada, bob) = (
        ada["id"].as_str().unwrap().to_string(),
        bob["id"].as_str().unwrap().to_string(),
    );
    let stored = |id: &str| {
        room::roster(&log)
            .into_iter()
            .find(|persona| persona.id == id)
            .unwrap()
    };
    consent::grant(&log, &ada, &bob, &consent::footing(&stored(&bob))).unwrap();

    let commands = [
        (
            "persona.update",
            json!({"id": bob, "patch": {"goal": "Ship it."}}),
        ),
        (
            "mobile.persona_update",
            json!({"id": bob, "goal": "Ship it today."}),
        ),
        (
            "mobile.persona_access",
            json!({"id": bob, "backgroundWork": true}),
        ),
        (
            "mobile.persona_computer",
            json!({"id": bob, "enabled": false}),
        ),
        (
            "mobile.persona_create",
            json!({"requestId": bob, "name": "Bob"}),
        ),
    ];
    for (n, (cmd, params)) in (10..).zip(commands) {
        ask(&mut socket, json!({"id": n, "cmd": cmd, "params": params})).await;
        let answer = answered(&mut socket, n).await;
        assert_eq!(answer["ok"], true, "{cmd}: {answer}");
        empty(&answer["result"], cmd);
    }

    ask(&mut socket, json!({"id": 20, "sub": {"view": "roster"}})).await;
    let snapshot = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    let rows = snapshot["snapshot"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{snapshot}");
    for row in rows {
        empty(&row["persona"], "a roster row");
    }
    ask(
        &mut socket,
        json!({"id": 21, "cmd": "persona.update", "params": {"id": bob, "patch": {"goal": "Again."}}}),
    )
    .await;
    let again = heard_where(&mut socket, |frame| frame["event"]["persona"]["id"] == bob).await;
    empty(&again["event"]["persona"], "a roster row sent again");

    let records: Vec<Value> = log
        .load(&StreamId::Room)
        .into_iter()
        .filter(|event| event["kind"] == "persona")
        .collect();
    assert!(records.len() >= 2, "{records:?}");
    for record in &records {
        assert!(record.get("allowedSenders").is_none(), "{record}");
    }
}

/// A Revoke of a direction that has no live Always takes nothing away, so
/// it leaves the receiver's work alone: no restart. One that takes an
/// Always away restarts the receiver once.
#[tokio::test]
async fn a_revoke_with_nothing_to_take_away_restarts_nobody() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("revoke-nothing", quiet.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let bob = create(&mut socket, 2, "Bob").await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let revoke = json!({"cmd": "collaboration.revoke", "params": {"from": ada, "to": bob}});
    let mut asked = revoke.clone();
    asked["id"] = json!(3);
    ask(&mut socket, asked).await;
    let answer = answered(&mut socket, 3).await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(*quiet.invalidations.lock().unwrap(), [] as [String; 0]);
    assert_eq!(quiet.reattached(), [] as [String; 0]);

    let footing = consent::footing(
        &room::roster(&log)
            .into_iter()
            .find(|persona| persona.id == bob)
            .unwrap(),
    );
    consent::grant(&log, &ada, &bob, &footing).unwrap();
    let mut asked = revoke;
    asked["id"] = json!(4);
    ask(&mut socket, asked).await;
    let answer = answered(&mut socket, 4).await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(
        *quiet.invalidations.lock().unwrap(),
        std::slice::from_ref(&bob)
    );
    assert_eq!(quiet.reattached(), std::slice::from_ref(&bob));
    assert!(!consent::in_force(
        &log.load(&StreamId::Room),
        &ada,
        &bob,
        &footing
    ));
}
