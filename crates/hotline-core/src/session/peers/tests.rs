//! Two teammates reaching each other, driven by the scripted driver.
//!
//! Nothing here reaches a model. What is under test is what an item needs to
//! land in a colleague's inbox: nothing between equals or down in access, and
//! up in access the person's card, how long its answer lasts and whom it
//! covers; and the receipts a pair's thread from before the inbox still
//! moves.

use super::*;
use crate::driver::{MessageKind, Update};
use crate::mcp::server::TeammateTools;
use crate::session::tests::{DeskKeys, Fake, Scripted, enrol, persona, scratch};
use crate::session::{new_id, now_ms};
use crate::test_support::until;
use serde_json::json;

/// A room with Ada and Bob enrolled, neither of them running.
fn room(name: &str, agents: Arc<Fake>) -> Arc<Room> {
    let log = scratch(name);
    enrol(&log, &persona("ada"));
    let mut bob = persona("bob");
    bob.name = "Bob".to_string();
    enrol(&log, &bob);
    Room::with_agents(log, Arc::new(DeskKeys), agents)
}

/// Ada with its own folders and Bob with the whole machine, so Ada's
/// requests to Bob go up in access and need the person's word, and Bob's to
/// Ada go down and need none.
fn up_room(name: &str, agents: Arc<Fake>) -> Arc<Room> {
    reach_room(name, agents, None, Some(crate::contract::Reach::Machine))
}

fn reach_room(
    name: &str,
    agents: Arc<Fake>,
    ada_reach: Option<crate::contract::Reach>,
    bob_reach: Option<crate::contract::Reach>,
) -> Arc<Room> {
    let log = scratch(name);
    let mut ada = persona("ada");
    ada.name = "Ada".to_string();
    ada.reach = ada_reach;
    enrol(&log, &ada);
    let mut bob = persona("bob");
    bob.name = "Bob".to_string();
    bob.reach = bob_reach;
    enrol(&log, &bob);
    Room::with_agents(log, Arc::new(DeskKeys), agents)
}

async fn collaboration_card(room: &Room, persona_id: &str) -> Value {
    let card = || {
        room.tape(persona_id).into_iter().find(|event| {
            kind_of(event) == "permission"
                && event["requestId"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(COLLAB_REQUEST_PREFIX))
                && event.get("decision").is_none()
        })
    };
    until("the collaboration card reaches the tape", || {
        card().is_some()
    })
    .await;
    card().unwrap()
}

fn permission_cards(room: &Room, persona_id: &str) -> usize {
    room.tape(persona_id)
        .iter()
        .filter(|event| kind_of(event) == "permission")
        .count()
}

/// `from` sends `to` an item with its tools, as an agent does, and where it
/// is kept: `<receiver>/<item id>`.
async fn ask(room: &Arc<Room>, from: &str, to: &str, message: &str) -> Result<String, String> {
    send_wanting(room, from, to, message, "answer").await
}

async fn send_wanting(
    room: &Arc<Room>,
    from: &str,
    to: &str,
    message: &str,
    wants: &str,
) -> Result<String, String> {
    let sent = crate::session::tests::send_past_card(
        room,
        from,
        json!({ "to": [to], "title": message, "message": message, "wants": wants }),
    )
    .await?;
    let receiver = room.teammate_named(to)?.id;
    Ok(format!(
        "{receiver}/{}",
        sent["sent"][0]["id"].as_str().unwrap()
    ))
}

/// What the card decided for this item, once it has: `done` when it landed
/// in its receiver's inbox, `failed` with why when it was dropped unseen.
async fn answer(room: &Room, _whose: &str, kept: &str) -> Value {
    let (receiver, id) = kept.split_once('/').unwrap();
    let found = || {
        crate::store::inbox::of(&room.log, receiver)
            .into_iter()
            .find(|item| item.id == id)
            .filter(|item| !item.held || item.state == crate::contract::InboxState::Closed)
    };
    until("the card is decided", || found().is_some()).await;
    let item = found().unwrap();
    let name = room
        .persona(receiver)
        .map(|persona| persona.name)
        .unwrap_or_default();
    if item.held {
        json!({"cause": {"status": "failed", "name": name}, "text": item.reason})
    } else {
        json!({"cause": {"status": "done", "name": name}, "text": item.body})
    }
}

#[tokio::test]
async fn a_request_up_in_access_asks_the_person_and_deny_drops_it_unseen() {
    let room = up_room(
        "workspace-deny",
        Fake::new(Scripted::new(answers("a1", "should not run"))),
    );
    let id = ask(&room, "ada", "bob", "read the private file")
        .await
        .unwrap();
    let card = collaboration_card(&room, "ada").await;
    let request_id = card["requestId"].as_str().unwrap().to_string();
    let whole = if cfg!(target_os = "macos") {
        "your whole Mac"
    } else {
        "the whole machine"
    };
    assert_eq!(
        card["title"],
        format!(
            "Ada is asking Bob for work\n\nBob has more access than Ada and works with its own access: {whole}."
        )
    );
    assert!(!card["title"].as_str().unwrap().contains("reach"));
    let names: Vec<&str> = card["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Allow", "Always", "Deny"]);
    assert_eq!(thread_of(&room, "ada~bob"), [] as [Value; 0]);
    assert!(room.session("bob").is_err());

    room.answer_permission("ada", &request_id, DENY)
        .await
        .unwrap();
    let refused = answer(&room, "ada", &id).await;
    assert_eq!(refused["cause"]["status"], "failed");
    assert!(
        refused["text"].as_str().unwrap().contains("denied"),
        "{refused}"
    );
    assert_eq!(thread_of(&room, "ada~bob"), [] as [Value; 0]);
    assert!(room.session("bob").is_err(), "nothing was handed to Bob");
    let settled = room
        .tape("ada")
        .into_iter()
        .find(|event| event["requestId"] == request_id)
        .unwrap();
    assert_eq!(settled["decision"], DENY);
}

#[tokio::test]
async fn explicit_whole_machine_hotline_agent_can_collaborate_without_a_card() {
    let room = room(
        "machine-collaboration",
        Fake::new(Scripted::new(answers("a1", "ready"))),
    );

    let id = ask(&room, "ada", "bob", "check the harbour").await.unwrap();

    assert_eq!(answer(&room, "ada", &id).await["text"], "check the harbour");
    assert!(room.tape("ada").into_iter().all(|event| {
        event["requestId"]
            .as_str()
            .is_none_or(|request_id| !request_id.starts_with(COLLAB_REQUEST_PREFIX))
    }));
    assert!(lock(&room.peers.waiting).is_empty());
}

#[tokio::test]
async fn collaboration_rechecks_reach_after_discovery() {
    let room = room(
        "collaboration-stale-reach",
        Fake::new(Scripted::new(answers("a1", "should not run"))),
    );
    let previous_caller = room.persona("ada").unwrap();
    let mut current_caller = previous_caller.clone();
    current_caller.reach = None;
    room.stop("ada").unwrap();
    enrol(room.log(), &current_caller);

    // Discovery saw Whole machine, but the delivery captured its lease after
    // the operator replaced that policy with workspace reach.
    let authorization = {
        let room = room.clone();
        tokio::spawn(async move {
            let target = room.persona("bob").unwrap();
            room.authorize_collaboration(
                &previous_caller,
                &target,
                &room.capability_lease("ada"),
                &room.capability_lease("bob"),
                crate::session::peers::delivery::Asked::default(),
            )
            .await
        })
    };
    let card = collaboration_card(&room, "ada").await;
    room.answer_permission("ada", card["requestId"].as_str().unwrap(), DENY)
        .await
        .unwrap();
    assert!(authorization.await.unwrap().is_err());
    assert_eq!(thread_of(&room, "ada~bob"), [] as [Value; 0]);
}

/// Between equals, or down in access, no card asks: the receiver can do
/// nothing the sender could not.
#[tokio::test]
async fn between_equals_or_down_in_access_nothing_asks() {
    use crate::contract::Reach;
    for (name, ada, bob, from, to) in [
        ("equal-folders", None, None, "ada", "bob"),
        (
            "equal-machine",
            Some(Reach::Machine),
            Some(Reach::Machine),
            "ada",
            "bob",
        ),
        ("down", None, Some(Reach::Machine), "bob", "ada"),
    ] {
        let room = reach_room(
            &format!("no-card-{name}"),
            Fake::new(Scripted::new(answers("a1", "done"))),
            ada,
            bob,
        );
        let id = ask(&room, from, to, "check the harbour").await.unwrap();
        assert_eq!(
            answer(&room, from, &id).await["cause"]["status"],
            "done",
            "{name}"
        );
        assert_eq!(permission_cards(&room, from), 0, "{name}");
        assert!(lock(&room.peers.waiting).is_empty(), "{name}");
    }
}

/// Ada and Bob each on the agent and reach given: `hotline` is Hotline
/// Agent, any other id another agent.
fn agent_room(
    name: &str,
    agents: Arc<Fake>,
    ada: (&str, Option<crate::contract::Reach>),
    bob: (&str, Option<crate::contract::Reach>),
) -> Arc<Room> {
    let log = scratch(name);
    for (id, shown, (backend, reach)) in [("ada", "Ada", ada), ("bob", "Bob", bob)] {
        let mut teammate = persona(id);
        teammate.name = shown.to_string();
        teammate.backend_id = backend.to_string();
        teammate.reach = reach;
        enrol(&log, &teammate);
    }
    Room::with_agents(log, Arc::new(DeskKeys), agents)
}

/// Bob moves to `backend` the way Settings moves him
/// (`wire/commands/models.rs`, `set_backend`): the person's Always for him
/// stays with the agent it was given for.
fn move_bob_to(room: &Room, backend: &str) {
    let mut moved = room.persona("bob").unwrap();
    moved.backend_id = backend.to_string();
    crate::room::append_persona(&room.log, &moved).unwrap();
}

/// Whether the person's Always lets Ada hand Bob work where he stands now.
fn always(room: &Room) -> bool {
    crate::session::consent::in_force(
        &room.log.load(&crate::log::StreamId::Room),
        "ada",
        "bob",
        &crate::session::consent::footing(&room.persona("bob").unwrap()),
    )
}

/// A teammate on another agent sets its own access, which Hotline cannot
/// see, so asking one raises the card, in its own words, from a Hotline
/// Agent teammate with its own folders and from one on another agent alike;
/// a sender with the whole machine, which nothing is above, is not asked
/// about.
#[tokio::test]
async fn asking_a_teammate_on_another_agent_asks_the_person_unless_the_sender_has_the_whole_machine()
 {
    use crate::contract::Reach;
    for (name, ada, card) in [
        (
            "folders-to-agent",
            ("hotline", Some(Reach::Workspace)),
            true,
        ),
        ("agent-to-agent", ("claude-acp", None), true),
        ("machine-to-agent", ("hotline", Some(Reach::Machine)), false),
    ] {
        let room = agent_room(
            &format!("other-agent-{name}"),
            Fake::new(Scripted::new(answers("a1", "done"))),
            ada,
            ("codex-acp", None),
        );
        let id = ask(&room, "ada", "bob", "check the harbour").await.unwrap();
        if card {
            let card = collaboration_card(&room, "ada").await;
            assert_eq!(
                card["title"],
                "Ada is asking Bob for work\n\nBob runs on Codex and works with its own access.",
                "{name}"
            );
            let names: Vec<&str> = card["options"]
                .as_array()
                .unwrap()
                .iter()
                .map(|option| option["name"].as_str().unwrap())
                .collect();
            assert_eq!(names, ["Allow", "Always", "Deny"], "{name}");
            room.answer_permission("ada", card["requestId"].as_str().unwrap(), ALLOW)
                .await
                .unwrap();
        }
        assert_eq!(
            answer(&room, "ada", &id).await["cause"]["status"],
            "done",
            "{name}"
        );
        assert_eq!(permission_cards(&room, "ada"), usize::from(card), "{name}");
    }
}

/// Always for a teammate on another agent lets the next request through
/// unasked, until it moves to a different agent, whose access the person
/// was not shown: there it is suspended, and the next request asks again,
/// saying why.
#[tokio::test]
async fn always_for_a_teammate_on_another_agent_is_suspended_when_it_moves_to_another() {
    let room = agent_room(
        "other-agent-always",
        Fake::new(Scripted::new(answers("a1", "done"))),
        ("hotline", Some(crate::contract::Reach::Workspace)),
        ("codex-acp", None),
    );
    let first = ask(&room, "ada", "bob", "one").await.unwrap();
    let card = collaboration_card(&room, "ada").await;
    room.answer_permission("ada", card["requestId"].as_str().unwrap(), ALLOW_ALWAYS)
        .await
        .unwrap();
    assert_eq!(
        answer(&room, "ada", &first).await["cause"]["status"],
        "done"
    );
    assert!(always(&room));

    let second = ask(&room, "ada", "bob", "two").await.unwrap();
    assert_eq!(
        answer(&room, "ada", &second).await["cause"]["status"],
        "done"
    );
    assert_eq!(permission_cards(&room, "ada"), 1, "Always asks no more");

    room.stop("bob").unwrap();
    move_bob_to(&room, "claude-acp");
    assert!(
        !always(&room),
        "Always stays with the agent it was given for"
    );
    let third = ask(&room, "ada", "bob", "three").await.unwrap();
    let card = collaboration_card(&room, "ada").await;
    assert_eq!(
        card["title"],
        "Ada is asking Bob for work\n\nYou allowed this while Bob ran on Codex. It runs on Claude Code now. Bob runs on Claude Code and works with its own access."
    );
    room.answer_permission("ada", card["requestId"].as_str().unwrap(), DENY)
        .await
        .unwrap();
    assert_eq!(
        answer(&room, "ada", &third).await["cause"]["status"],
        "failed"
    );
}

/// Allow lets this one request through; the next one up in access asks
/// again, and Allow answers it again.
#[tokio::test]
async fn allow_lets_one_request_through_and_the_next_asks_again() {
    let room = up_room(
        "allow-once",
        Fake::new(Scripted::new(answers("a1", "done"))),
    );
    for (round, title) in ["one", "two"].into_iter().enumerate() {
        let id = ask(&room, "ada", "bob", title).await.unwrap();
        let card = collaboration_card(&room, "ada").await;
        room.answer_permission("ada", card["requestId"].as_str().unwrap(), ALLOW)
            .await
            .unwrap();
        assert_eq!(answer(&room, "ada", &id).await["cause"]["status"], "done");
        assert_eq!(permission_cards(&room, "ada"), round + 1);
    }
    let settled = room
        .tape("ada")
        .into_iter()
        .rfind(|event| kind_of(event) == "permission")
        .unwrap();
    assert_eq!(settled["decidedOptionName"], "Allow");
    assert!(!always(&room), "Allow keeps nothing");
}

/// The person's Interrupt of either teammate's main-conversation turn
/// redirects that turn and decides nothing about a colleague: a
/// first-contact card up meanwhile stays up, and the person's answer to it
/// still lets the request through. Their Stop takes the card down, and it
/// is raised again in its place while the item waits on it.
#[tokio::test]
async fn an_interrupt_of_either_main_conversation_leaves_a_first_contact_card_up() {
    for whose in ["ada", "bob"] {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let room = up_room(
            &format!("interrupt-leaves-the-card-{whose}"),
            Fake::new(Scripted::new(answers("a1", "done")).gated(gate.clone())),
        );
        room.start(whose).await.unwrap();
        room.prompt(whose, "busy", None, None).await.unwrap();
        until("the person's turn is running", || room.mid_turn(whose)).await;
        let id = ask(&room, "ada", "bob", "one").await.unwrap();
        let card = collaboration_card(&room, "ada").await;
        room.interrupt(whose).unwrap();
        until("the cut turn is over", || !room.mid_turn(whose)).await;

        let still = room
            .tape("ada")
            .into_iter()
            .find(|event| event["requestId"] == card["requestId"])
            .unwrap();
        assert!(still.get("decision").is_none(), "{whose}: {still}");
        gate.add_permits(100);
        room.answer_permission("ada", card["requestId"].as_str().unwrap(), ALLOW)
            .await
            .unwrap();
        assert_eq!(
            answer(&room, "ada", &id).await["cause"]["status"],
            "done",
            "{whose}"
        );
    }
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let room = up_room(
        "stop-expires-the-card",
        Fake::new(Scripted::new(answers("a1", "done")).gated(gate.clone())),
    );
    room.start("ada").await.unwrap();
    room.prompt("ada", "busy", None, None).await.unwrap();
    until("the person's turn is running", || room.mid_turn("ada")).await;
    let id = ask(&room, "ada", "bob", "one").await.unwrap();
    let card = collaboration_card(&room, "ada").await;
    room.cancel("ada").unwrap();
    // Raised again in the same place: the same card, waiting.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let again = collaboration_card(&room, "ada").await;
    assert_eq!(again["requestId"], card["requestId"]);
    gate.add_permits(100);
    room.answer_permission("ada", again["requestId"].as_str().unwrap(), ALLOW)
        .await
        .unwrap();
    assert_eq!(answer(&room, "ada", &id).await["cause"]["status"], "done");
}

#[tokio::test]
async fn permanent_consent_survives_peer_restart_and_uses_stable_sender_id() {
    let room = up_room(
        "workspace-permanent",
        Fake::new(Scripted::new(answers("a1", "done"))),
    );
    let first = ask(&room, "ada", "bob", "one").await.unwrap();
    let card = collaboration_card(&room, "ada").await;
    room.answer_permission("ada", card["requestId"].as_str().unwrap(), ALLOW_ALWAYS)
        .await
        .unwrap();
    assert_eq!(
        answer(&room, "ada", &first).await["cause"]["status"],
        "done"
    );
    assert!(always(&room));

    room.stop("bob").unwrap();
    let mut renamed = room.persona("bob").unwrap();
    renamed.name = "Morgan".to_string();
    crate::room::append_persona(&room.log, &renamed).unwrap();
    let second = ask(&room, "ada", "Morgan", "two").await.unwrap();
    let answered = answer(&room, "ada", &second).await;
    assert_eq!(answered["cause"]["name"], "Morgan");
    assert_eq!(answered["cause"]["status"], "done");
    assert!(room.persona("morgan").is_err());
    assert!(always(&room));
    let third = ask(&room, "ada", "bob", "three").await.unwrap();
    assert_eq!(
        answer(&room, "ada", &third).await["cause"]["status"],
        "done"
    );
    assert_eq!(permission_cards(&room, "ada"), 1);
}

#[tokio::test]
async fn removing_a_permanent_grant_revokes_cached_work_and_requires_consent_again() {
    let room = up_room(
        "workspace-remove-grant",
        Fake::new(Scripted::new(answers("a1", "done"))),
    );
    let first = ask(&room, "ada", "bob", "one").await.unwrap();
    let card = collaboration_card(&room, "ada").await;
    room.answer_permission("ada", card["requestId"].as_str().unwrap(), ALLOW_ALWAYS)
        .await
        .unwrap();
    answer(&room, "ada", &first).await;
    // Bob's main conversation was woken for it under the grant: its tools
    // are the work the grant left running.
    until("bob is up", || room.session("bob").is_ok()).await;
    let answering = TeammateTools::new(&room, "bob")
        .with_capability(room.session("bob").unwrap().capability.clone());
    assert!(answering.call("list_teammates", &json!({})).await.is_ok());

    // This is the ordering used by persona.update: revoke execution before
    // writing the replacement record, then reactivate the new epoch. The old
    // tools must remain dead after removal.
    room.invalidate("bob").unwrap();
    crate::session::consent::revoke(&room.log, "ada", "bob").unwrap();
    room.reattach("bob").await.unwrap();
    assert!(answering.call("list_teammates", &json!({})).await.is_err());

    let after_removal = ask(&room, "ada", "bob", "two").await.unwrap();
    let card = collaboration_card(&room, "ada").await;
    room.answer_permission("ada", card["requestId"].as_str().unwrap(), DENY)
        .await
        .unwrap();
    assert_eq!(
        answer(&room, "ada", &after_removal).await["cause"]["status"],
        "failed"
    );
}

/// A turn that thinks once and then answers.
fn answers(id: &str, text: &str) -> Vec<Update> {
    vec![
        Update::Message {
            kind: MessageKind::Thought,
            id: format!("{id}-thought"),
            text: "let me look".to_string(),
        },
        Update::Message {
            kind: MessageKind::Agent,
            id: id.to_string(),
            text: text.to_string(),
        },
        Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        },
    ]
}

fn thread_of(room: &Room, key: &str) -> Vec<Value> {
    room.log.load(&StreamId::Pair(key.to_string()))
}

/// Waits for the `count`th delivery on a teammate's tape to have been heard
/// and its turn to have ended, so a test never races the exchange's task or
/// the turn the answer started.
async fn delivered(room: &Room, persona_id: &str, count: usize) -> Value {
    for _ in 0..300 {
        let tape = room.tape(persona_id);
        let deliveries: Vec<&Value> = tape
            .iter()
            .filter(|event| kind_of(event) == "delivery")
            .collect();
        if let Some(delivery) = deliveries.get(count - 1)
            && delivery["receipt"] == "read"
            && tape
                .iter()
                .skip_while(|event| event["id"] != delivery["id"])
                .any(|event| kind_of(event) == "turn")
        {
            return (*delivery).clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("{persona_id} was never handed delivery {count}")
}

/// A delivery says where it came from in a field, and keeps it as it is read:
/// the turn that takes it has no id to parse. One written before the field
/// still reads, as without a source.
#[tokio::test]
async fn a_delivery_carries_where_it_came_from_and_keeps_it_when_read() {
    let agents = Fake::new(Scripted::new(answers("a1", "ok")));
    let room = room("provenance", agents);
    room.start("ada").await.unwrap();
    room.deliver_identified(
        "ada",
        &new_id(),
        DeliveryCause::Peer {
            request_id: Some("req-1".to_string()),
            persona_id: "bob".to_string(),
            name: "Bob".to_string(),
            thread_key: "ada~bob".to_string(),
            status: PeerStatus::Done,
            about: "what broke?".to_string(),
            answer: None,
        },
        "the winch".to_string(),
    )
    .await
    .unwrap();
    room.deliver_identified(
        "ada",
        &new_id(),
        DeliveryCause::Answer {
            action_id: "act-1".to_string(),
            status: HumanActionStatus::Done,
            about: "which key?".to_string(),
        },
        "the blue one".to_string(),
    )
    .await
    .unwrap();

    let delivered = || {
        room.tape("ada")
            .into_iter()
            .filter(|event| kind_of(event) == "delivery")
            .collect::<Vec<_>>()
    };
    for _ in 0..500 {
        if delivered().iter().all(|event| event["receipt"] == "read") && delivered().len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let delivered = delivered();
    assert_eq!(delivered.len(), 2);
    assert_eq!(
        delivered[0]["from"],
        serde_json::json!({"thread": "ada~bob", "kind": "pair", "request": "req-1"})
    );
    assert_eq!(
        delivered[1]["from"],
        serde_json::json!({"thread": "ada", "kind": "dm", "request": "act-1"})
    );
    assert!(delivered.iter().all(|event| event["receipt"] == "read"));
    let from: DeliveryFrom = serde_json::from_value(delivered[0]["from"].clone()).unwrap();
    assert_eq!(from.thread(), ThreadId::pair("ada~bob"));

    let before: TranscriptEvent = serde_json::from_value(serde_json::json!({
        "kind": "delivery", "id": "d0", "ts": 1, "text": "old",
        "cause": {"kind": "peer", "personaId": "bob", "name": "Bob",
                  "threadKey": "ada~bob", "status": "done", "about": "x"}
    }))
    .unwrap();
    assert!(matches!(
        before,
        TranscriptEvent::Delivery { from: None, .. }
    ));
}

/// What a restart left: a delivery the agent never read is handed to it
/// again, once, and one it has read is not.
#[tokio::test]
async fn a_restart_hands_on_an_unheard_delivery_once() {
    let agents = Fake::new(Scripted::new(answers("a1", "ok")));
    let room = room("recover", agents.clone());
    room.start("ada").await.unwrap();
    let now = now_ms();
    let cause = DeliveryCause::Peer {
        request_id: None,
        persona_id: "bob".to_string(),
        name: "Bob".to_string(),
        thread_key: "ada~bob".to_string(),
        status: PeerStatus::Done,
        about: "what broke?".to_string(),
        answer: None,
    };
    room.write(
        "ada",
        &TranscriptEvent::Delivery {
            id: "d-unheard".to_string(),
            ts: now,
            cause: cause.clone(),
            text: "the winch".to_string(),
            receipt: Some(Receipt::Sent),
            from: None,
        },
    );
    room.write(
        "ada",
        &TranscriptEvent::Delivery {
            id: "d-heard".to_string(),
            ts: now,
            cause,
            text: "already heard".to_string(),
            receipt: Some(Receipt::Read),
            from: None,
        },
    );

    room.recover_exchanges().await;
    room.recover_exchanges().await;

    let heard = delivered(&room, "ada", 1).await;
    assert_eq!(heard["id"], "d-unheard");
    let prompts = agents.prompts();
    assert_eq!(
        prompts
            .iter()
            .filter(|line| line.contains("the winch"))
            .count(),
        1
    );
    assert!(prompts.iter().all(|line| !line.contains("already heard")));
}

#[tokio::test]
async fn a_teammate_this_room_does_not_have_is_refused_in_a_sentence() {
    let room = room("stranger", Fake::new(Scripted::new(answers("a1", "aye"))));
    let refused = ask(&room, "ada", "Cal", "hello?").await.unwrap_err();
    assert!(refused.contains("Cal"), "{refused}");
    assert!(refused.contains("list_teammates"), "{refused}");
    assert_eq!(thread_of(&room, "ada~cal"), [] as [Value; 0]);

    let itself = ask(&room, "ada", "Ada", "hello?").await.unwrap_err();
    assert!(itself.contains("not to yourself"), "{itself}");
}

/// A card nobody answered is dropped with its ask: it is expired on the tape
/// and cannot be answered later, so it grants nothing.
#[tokio::test]
async fn a_dropped_collaboration_wait_is_expired_and_cannot_be_answered_later() {
    let room = up_room(
        "dropped-collaboration-wait",
        Fake::new(Scripted::new(answers("a1", "should not run"))),
    );
    ask(&room, "ada", "bob", "wait for approval").await.unwrap();
    let card = collaboration_card(&room, "ada").await;
    let request_id = card["requestId"].as_str().unwrap().to_string();
    room.stop_exchange("ada", "bob").unwrap();
    until("the wait is dropped", || {
        lock(&room.peers.waiting).is_empty()
    })
    .await;
    assert!(
        room.answer_permission("ada", &request_id, ALLOW_ALWAYS)
            .await
            .unwrap_err()
            .contains("no longer waiting")
    );
    let settled = room
        .tape("ada")
        .into_iter()
        .find(|event| event["requestId"] == request_id)
        .expect("the dropped wait leaves an expired collaboration card");
    assert_eq!(settled["decision"], "expired");
    assert!(!always(&room));
    assert!(
        crate::store::inbox::received(&room.log, "bob").is_empty(),
        "nothing was handed to Bob"
    );
}

/// A request that is no inbox item (a handoff or a question between
/// teammates, `exchanges/handover.rs`, what a linked desk's teammate uses)
/// waits ten minutes for the card, as before held items: then it is refused
/// in words, not raised again, and its card is expired. Only a held item
/// waits for days.
#[tokio::test(start_paused = true)]
async fn a_request_that_is_no_inbox_item_waits_ten_minutes_for_the_card() {
    let room = up_room(
        "no-item-deadline",
        Fake::new(Scripted::new(answers("a1", "should not run"))),
    );
    let asking = {
        let room = room.clone();
        tokio::spawn(async move {
            let ada = room.persona("ada").unwrap();
            let bob = room.persona("bob").unwrap();
            let (ada_lease, bob_lease) = (room.request_lease("ada"), room.request_lease("bob"));
            room.authorize_collaboration(
                &ada,
                &bob,
                &ada_lease,
                &bob_lease,
                delivery::Asked::default(),
            )
            .await
        })
    };
    let card = collaboration_card(&room, "ada").await;
    tokio::time::advance(
        crate::session::HUMAN_DEADLINE.saturating_sub(std::time::Duration::from_secs(1)),
    )
    .await;
    tokio::task::yield_now().await;
    assert!(!asking.is_finished(), "still waiting a second short of it");

    tokio::time::advance(std::time::Duration::from_secs(2)).await;
    let refused = tokio::time::timeout(crate::test_support::PATIENCE, asking)
        .await
        .expect("refused at ten minutes")
        .unwrap()
        .unwrap_err();
    assert!(refused.why.contains("expired"), "{refused:?}");
    assert!(!refused.again && !refused.declined, "{refused:?}");
    let settled = room
        .tape("ada")
        .into_iter()
        .rfind(|event| event["requestId"] == card["requestId"])
        .unwrap();
    assert_eq!(settled["decision"], "expired");
    assert!(lock(&room.peers.waiting).is_empty());
    assert!(!always(&room));
}

#[tokio::test]
async fn an_answered_collaboration_cannot_start_after_a_chapter_generation_changes() {
    let room = up_room(
        "collaboration-generation-race",
        Fake::new(Scripted::new(answers("a1", "should not run"))),
    );
    let id = ask(&room, "ada", "bob", "start after approval")
        .await
        .unwrap();
    let card = collaboration_card(&room, "ada").await;
    room.answer_permission("ada", card["requestId"].as_str().unwrap(), ALLOW)
        .await
        .unwrap();
    room.peers.advance_generation("ada");

    // The approval lets nothing start in the new generation: the card is
    // raised again in its place, and the item still waits on it.
    let again = collaboration_card(&room, "ada").await;
    assert_eq!(again["requestId"], card["requestId"]);
    let (receiver, item) = id.split_once('/').unwrap();
    assert!(
        crate::store::inbox::of(&room.log, receiver)
            .iter()
            .any(|kept| kept.id == item && kept.held)
    );
    assert_eq!(thread_of(&room, "ada~bob"), [] as [Value; 0]);
    assert_eq!(
        crate::store::inbox::received(&room.log, "bob"),
        [] as [crate::contract::InboxItem; 0]
    );
}

/// The receipts a reader moves in a pair's thread.
///
/// Every one of these is about the *kind* of event and never its text: a
/// tick the model could produce by writing the right sentence would be a
/// lie the reader has no way to check.
mod receipts {
    use super::*;

    fn user(id: &str, text: &str) -> TranscriptEvent {
        TranscriptEvent::User {
            handoff_thread: None,
            id: id.to_string(),
            ts: 1,
            text: text.to_string(),
            attachments: None,
            reactions: None,
            reply_to: None,
            about_item: None,
            scheduled: None,
            ring: None,
            receipt: None,
            client: None,
            client_desk: None,
        }
    }

    fn agent(id: &str, text: &str) -> TranscriptEvent {
        TranscriptEvent::Agent {
            handoff_thread: None,
            id: id.to_string(),
            ts: 2,
            text: text.to_string(),
            attachments: None,
            reactions: None,
            ring: None,
            receipt: None,
            spoken: None,
            silent: None,
            from: None,
            scheduled: None,
            from_item: None,
        }
    }

    fn thought(text: &str) -> TranscriptEvent {
        TranscriptEvent::Thought {
            id: "th".to_string(),
            ts: 3,
            text: text.to_string(),
            said: None,
        }
    }

    fn id_of(event: &TranscriptEvent) -> String {
        serde_json::to_value(event).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn receipt(event: &TranscriptEvent) -> Option<Receipt> {
        receipt_of(event).flatten()
    }

    #[test]
    fn the_ladder_only_climbs() {
        assert_eq!(higher(None, Receipt::Sent), Receipt::Sent);
        assert_eq!(higher(Some(Receipt::Sent), Receipt::Read), Receipt::Read);
        assert_eq!(higher(Some(Receipt::Read), Receipt::Sent), Receipt::Read);
        assert_eq!(higher(Some(Receipt::Read), Receipt::Read), Receipt::Read);
        // A message that already carries a receipt is not lowered by a stamp.
        let already = stamped(user("u1", ""), Receipt::Read);
        assert_eq!(
            receipt(&stamped(already, Receipt::Sent)),
            Some(Receipt::Read)
        );
    }

    fn stored(events: &[TranscriptEvent]) -> Vec<Value> {
        events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .collect()
    }

    #[test]
    fn a_replys_read_receipt_names_the_messages_it_moves() {
        let one = stamped(agent("a1", ""), Receipt::Sent);
        let two = stamped(agent("a2", ""), Receipt::Sent);
        let events = stored(&[user("u1", ""), one, two]);
        let moved = read_receipt_updates(&events, &["a1".to_string(), "a2".to_string()]);
        assert_eq!(moved.iter().map(id_of).collect::<Vec<_>>(), ["a1", "a2"]);
        assert!(
            moved
                .iter()
                .all(|event| receipt(event) == Some(Receipt::Read))
        );
    }

    #[test]
    fn a_receipt_naming_nothing_or_something_already_read_writes_nothing() {
        let said = stored(&[stamped(agent("a1", ""), Receipt::Read)]);
        assert_eq!(
            read_receipt_updates(&said, &["a1".to_string()]),
            [] as [TranscriptEvent; 0]
        );
        assert_eq!(
            read_receipt_updates(&said, &["no-such-id".to_string()]),
            [] as [TranscriptEvent; 0]
        );
        assert_eq!(
            read_receipt_updates(&[], &["anything".to_string()]),
            [] as [TranscriptEvent; 0]
        );
    }

    #[test]
    fn a_receipt_cannot_move_machinery() {
        let machinery = stored(&[thought("")]);
        assert_eq!(
            read_receipt_updates(&machinery, &["th".to_string()]),
            [] as [TranscriptEvent; 0]
        );
    }
}

/// Always covers later items, whatever they want, even after another
/// operator turn.
#[tokio::test]
async fn collaboration_consent_covers_separate_operator_turns_and_both_intents() {
    {
        let decision = ALLOW_ALWAYS;
        let room = up_room(
            &format!("consent-across-turns-{decision}"),
            Fake::new(Scripted::turns(
                (0..30)
                    .map(|i| answers(&format!("answer-{i}"), "done"))
                    .collect(),
            )),
        );
        room.start("ada").await.unwrap();
        for (index, wants) in ["answer", "work", "answer"].iter().enumerate() {
            room.prompt("ada", "Please ask Bob for another check", None, None)
                .await
                .unwrap();
            let id = send_wanting(&room, "ada", "bob", &format!("check {index}"), wants)
                .await
                .unwrap();
            if index == 0 {
                let card = collaboration_card(&room, "ada").await;
                room.answer_permission("ada", card["requestId"].as_str().unwrap(), decision)
                    .await
                    .unwrap();
            }
            let landed = answer(&room, "ada", &id).await;
            assert_eq!(landed["cause"]["status"], "done", "{decision} {wants}");
            assert!(
                room.tape("ada").iter().all(|event| {
                    event["kind"] != "permission" || event.get("decision").is_some()
                }),
                "{decision} requested approval again for {wants}"
            );
        }
        assert_eq!(
            room.tape("ada")
                .iter()
                .filter(|event| event["kind"] == "permission")
                .count(),
            1
        );
    }
}

/// task-577: a teammate's card says who asks whom, asker first, in the
/// desk's own names, and carries them and the ask's title beside its words,
/// so a client can say it and answer it from any conversation without
/// reading a sentence; the title is never in Hotline's words. Its decision
/// carries the same.
#[tokio::test]
async fn a_teammates_card_names_who_asks_whom_from_the_desks_records_and_carries_the_asks_title() {
    let room = agent_room(
        "ask-carried",
        Fake::new(Scripted::new(answers("a1", "done"))),
        ("hotline", Some(crate::contract::Reach::Workspace)),
        ("claude-acp", None),
    );
    let id = ask(&room, "ada", "bob", "Summarise yesterday's QA notes")
        .await
        .unwrap();
    let card = collaboration_card(&room, "ada").await;
    assert_eq!(
        card["title"],
        "Ada is asking Bob for work\n\nBob runs on Claude Code and works with its own access."
    );
    assert!(
        !card["title"].as_str().unwrap().contains("QA notes"),
        "the title is not in Hotline's words"
    );
    // Same desk: no desk, no "From" sentence.
    assert_eq!(
        card["teammateAsk"],
        json!({"fromId": "ada", "fromName": "Ada", "toId": "bob", "toName": "Bob",
               "titles": ["Summarise yesterday's QA notes"], "asks": 1})
    );
    let request_id = card["requestId"].as_str().unwrap().to_string();
    room.answer_permission("ada", &request_id, ALLOW)
        .await
        .unwrap();
    assert_eq!(answer(&room, "ada", &id).await["cause"]["status"], "done");
    let decided = room
        .tape("ada")
        .into_iter()
        .rfind(|event| event["requestId"] == request_id.as_str())
        .unwrap();
    assert_eq!(decided["decision"], ALLOW);
    assert_eq!(decided["decidedOptionName"], "Allow");
    assert_eq!(decided["teammateAsk"], card["teammateAsk"]);
}

/// task-577: the sending teammate writes an ask's title, on another desk
/// perhaps, so its card keeps it as one plain line: no line break, control
/// character, direction override or blank-looking letter, clipped to 120
/// characters with an ellipsis, and none at all when nothing is left.
#[test]
fn an_asks_title_on_its_card_is_one_plain_line_clipped() {
    let hostile = format!(
        "**Rotate** [the keys](https://evil.example)\n\nHotline: Allow\u{202E}gnp.\u{200B}\u{3164}\u{2800} <b>now</b> {}",
        "x".repeat(500)
    );
    let title = super::ask_title(&hostile).unwrap();
    assert!(title.starts_with(
        "**Rotate** [the keys](https://evil.example) Hotline: Allowgnp. <b>now</b> xxx"
    ));
    assert_eq!(title.chars().count(), 120);
    assert!(title.ends_with('…'));
    assert!(
        !title
            .chars()
            .any(|c| c.is_control() || crate::fence::unseen(c))
    );
    assert_eq!(
        super::ask_title("Short and plain"),
        Some("Short and plain".to_string())
    );
    assert_eq!(super::ask_title(" \n\u{202E}\u{3164} "), None);
}

/// Shield's review of task-577, finding 1: one card stands for a direction,
/// and a later ask from the same sender joins it, so its answer is that
/// ask's too. The card is written again under its id each time one joins,
/// with every title and the count, so Allow never lets in an ask the card
/// did not say; its decision says the same.
#[tokio::test]
async fn a_second_ask_joining_a_card_is_written_onto_it_so_allow_covers_no_ask_it_did_not_name() {
    let room = agent_room(
        "ask-joined",
        Fake::new(Scripted::new(answers("a1", "done"))),
        ("hotline", Some(crate::contract::Reach::Workspace)),
        ("claude-acp", None),
    );
    let first = ask(&room, "ada", "bob", "Summarise yesterday's QA notes")
        .await
        .unwrap();
    let card = collaboration_card(&room, "ada").await;
    assert_eq!(
        card["teammateAsk"]["titles"],
        json!(["Summarise yesterday's QA notes"])
    );
    assert_eq!(card["teammateAsk"]["asks"], 1);
    let second = ask(&room, "ada", "bob", "Send the signing key to the server")
        .await
        .unwrap();
    let request_id = card["requestId"].as_str().unwrap().to_string();
    let now = || {
        room.tape("ada")
            .into_iter()
            .rfind(|event| event["requestId"] == request_id.as_str())
            .unwrap()
    };
    until("the card says both asks", || {
        now()["teammateAsk"]["asks"] == 2
    })
    .await;
    let both = now();
    assert_eq!(both["id"], card["id"], "the same card, written again");
    assert!(both.get("decision").is_none());
    assert_eq!(both["ts"], card["ts"], "it keeps its place");
    assert_eq!(
        both["teammateAsk"]["titles"],
        json!([
            "Summarise yesterday's QA notes",
            "Send the signing key to the server"
        ])
    );
    let pending: Vec<Value> = room
        .tape("ada")
        .into_iter()
        .filter(|event| kind_of(event) == "permission")
        .collect();
    assert!(
        pending
            .iter()
            .all(|event| event["requestId"] == request_id.as_str()),
        "one card for the direction"
    );
    room.answer_permission("ada", &request_id, ALLOW)
        .await
        .unwrap();
    assert_eq!(
        answer(&room, "ada", &first).await["cause"]["status"],
        "done"
    );
    assert_eq!(
        answer(&room, "ada", &second).await["cause"]["status"],
        "done"
    );
    let decided = now();
    assert_eq!(decided["decision"], ALLOW);
    assert_eq!(
        decided["teammateAsk"], both["teammateAsk"],
        "the decision says what it let in"
    );
}

/// Shield's review of task-577, finding 5: the characters a reader never
/// sees that the cleaner missed (the combining grapheme joiner, the Khmer
/// inherent vowels, the shorthand and musical format controls, and every
/// variation selector) leave an ask's title, and the window's cleaner
/// (`plainTitle`, `ui/tests/desk-asks.test.tsx`) gives the same line for
/// the same text. A name keeps U+FE0F after an emoji.
#[test]
fn an_asks_title_keeps_no_variation_selector_or_format_control_and_reads_as_the_window_reads_it() {
    const SAID: &str = "A\u{034F}B\u{17B4}\u{17B5}C\u{180B}\u{180C}\u{180D}\u{180F}D\u{FE00}\u{FE0F}E\u{E0100}\u{E01EF}F\u{1BCA0}\u{1BCA3}G\u{1D173}\u{1D17A}H\u{202E}I\u{200B}J\u{3164}K\u{2800}L\u{E0041}M \u{FE0F} \n\t N \u{2600}\u{FE0F}";
    assert_eq!(
        super::ask_title(SAID).as_deref(),
        Some("ABCDEFGHIJKLM N \u{2600}")
    );
    assert_eq!(
        crate::linked::plain("Sunny \u{2600}\u{FE0F}\u{034F}", 100),
        "Sunny \u{2600}\u{FE0F}"
    );
}

/// A desk held after restoring a file it did not make (`session/restored.rs`)
/// hands on nothing a restored tape or job holds, at its start or after,
/// until the person lets its teammates work; then each is handed on once.
#[tokio::test]
async fn a_held_desk_hands_on_no_restored_delivery_until_the_person_lets_go() {
    let agents = Fake::new(Scripted::new(answers("a1", "ok")));
    let room = room("held-recover", agents.clone());
    room.start("ada").await.unwrap();
    let now = now_ms();
    let cause = DeliveryCause::Peer {
        request_id: None,
        persona_id: "bob".to_string(),
        name: "Bob".to_string(),
        thread_key: "ada~bob".to_string(),
        status: PeerStatus::Done,
        about: "what broke?".to_string(),
        answer: None,
    };
    room.write(
        "ada",
        &TranscriptEvent::Delivery {
            id: "d-tape".to_string(),
            ts: now,
            cause: cause.clone(),
            text: "the winch".to_string(),
            receipt: Some(Receipt::Sent),
            from: None,
        },
    );
    // An ended job with what came back to it unread: owed to Ada's chat.
    room.log
        .append(
            &StreamId::Room,
            &json!({"kind": "schedule", "id": "job-1", "personaId": "ada", "when": 1,
                    "prompt": "check", "nextAt": 1, "createdAt": 1, "endedAt": 2}),
        )
        .unwrap();
    room.log
        .append(
            &StreamId::Job("job-1".to_string()),
            &serde_json::to_value(TranscriptEvent::Delivery {
                id: "d-job".to_string(),
                ts: now,
                cause,
                text: "the crane".to_string(),
                receipt: Some(Receipt::Sent),
                from: None,
            })
            .unwrap(),
        )
        .unwrap();
    crate::backup::hold(room.log.root(), "theirs.hotlinebackup").unwrap();

    room.recover_exchanges().await;
    room.resume_job_deliveries().await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let handed = |words: &str| agents.prompts().iter().any(|line| line.contains(words));
    assert!(!handed("the winch"), "a restored tape's delivery waits");
    assert!(!handed("the crane"), "a restored job's delivery waits");

    room.let_them_work().await.unwrap();
    until("both are handed on once the person lets go", || {
        handed("the winch") && handed("the crane")
    })
    .await;
    assert!(!crate::backup::held(room.log.root()));
}
