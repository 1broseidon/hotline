//! Cards: permissions and requests to the person, and what outlives a turn.

use super::*;

/// The card a permission writes, and the decision that supersedes it.
///
/// One tape event, written twice by the same id: a fold shows the decided card
/// where the pending one stood, which is what "non-dismissable, and then
/// answered" looks like in an append-only file.
#[tokio::test]
async fn a_permission_is_one_card_that_the_answer_supersedes() {
    let gate = Arc::new(Semaphore::new(0));
    let mut driver = Scripted::new(vec![
        Update::Permission {
            request_id: "r1".to_string(),
            title: "Run rm -rf /".to_string(),
            options: vec![
                PermissionOption {
                    option_id: "once".to_string(),
                    name: "Allow once".to_string(),
                    kind: Some("allow_once".to_string()),
                },
                PermissionOption {
                    option_id: "never".to_string(),
                    name: "Deny".to_string(),
                    kind: None,
                },
            ],
        },
        Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        },
    ]);
    driver.gate = Some(gate.clone());
    // The driver is holding this request open, the way a live agent would.
    lock(&driver.waiting).push("r1".to_string());
    let room = room("permission", Fake::new(driver));
    room.start("ada").await.unwrap();

    room.prompt("ada", "clean up", None, None).await.unwrap();
    gate.add_permits(1);
    let events = settled(&room, "ada", 2).await;
    assert_eq!(kinds(&events), ["user", "permission"]);
    assert_eq!(events[1]["id"], "perm:r1");
    assert_eq!(events[1]["title"], "Run rm -rf /");
    assert_eq!(events[1]["options"][0]["name"], "Allow once");
    assert!(events[1].get("decision").is_none(), "the card is live");

    room.answer_permission("ada", "r1", "once").await.unwrap();
    let events = settled(&room, "ada", 2).await;
    assert_eq!(kinds(&events), ["user", "permission"], "one card, not two");
    assert_eq!(events[1]["decision"], "once");
    assert_eq!(events[1]["decidedOptionName"], "Allow once");

    // Nothing is behind that button now, so a second answer is refused rather
    // than quietly letting an agent through.
    assert!(room.answer_permission("ada", "r1", "never").await.is_err());
}

/// A card the turn ended without an answer to is settled, because the agent
/// has stopped waiting and a button with nothing behind it is a lie.
#[tokio::test]
async fn a_card_the_turn_left_open_is_expired_when_the_turn_ends() {
    let driver = Scripted::new(vec![
        Update::Permission {
            request_id: "r1".to_string(),
            title: "Edit the harbour log".to_string(),
            options: vec![PermissionOption {
                option_id: "once".to_string(),
                name: "Allow once".to_string(),
                kind: None,
            }],
        },
        Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        },
    ]);
    lock(&driver.waiting).push("r1".to_string());
    let room = room("orphaned", Fake::new(driver));
    room.start("ada").await.unwrap();

    room.prompt("ada", "tidy", None, None).await.unwrap();
    let events = settled(&room, "ada", 3).await;
    assert_eq!(kinds(&events), ["user", "permission", "turn"]);
    assert_eq!(events[1]["decision"], "expired");
}

/// A card nobody answered in the driver's time is settled while its turn
/// still runs. The driver has told the agent nobody answered and carries on
/// with the turn; the card is superseded as expired where it stands, the tape
/// stops reading as waiting on the person, and the answer that comes after is
/// refused with the reason instead of being written down as a decision.
#[tokio::test]
async fn a_card_nobody_answered_in_time_expires_while_its_turn_runs_and_refuses_a_late_answer() {
    let gate = Arc::new(Semaphore::new(0));
    let options = vec![PermissionOption {
        option_id: "once".to_string(),
        name: "Allow once".to_string(),
        kind: Some("allow_once".to_string()),
    }];
    let mut driver = Scripted::new(vec![
        Update::Permission {
            request_id: "r1".to_string(),
            title: "Run rm -rf build".to_string(),
            options: options.clone(),
        },
        Update::PermissionExpired {
            request_id: "r1".to_string(),
            title: "Run rm -rf build".to_string(),
            options,
        },
        Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        },
    ]);
    driver.gate = Some(gate.clone());
    let room = room("lapsed", Fake::new(driver));
    room.start("ada").await.unwrap();

    room.prompt("ada", "clean up", None, None).await.unwrap();
    gate.add_permits(1);
    let events = settled(&room, "ada", 2).await;
    assert!(events[1].get("decision").is_none(), "the card is live");
    assert!(crate::wire::waiting_on(&tape(&room, "ada")));

    gate.add_permits(1);
    until("the card expires", || {
        tape(&room, "ada")
            .iter()
            .any(|event| event["decision"] == "expired")
    })
    .await;
    let events = settled(&room, "ada", 2).await;
    assert_eq!(
        kinds(&events),
        ["user", "permission"],
        "one card, and the turn still running"
    );
    assert_eq!(events[1]["id"], "perm:r1");
    assert_eq!(events[1]["decision"], "expired");
    assert_eq!(events[1]["title"], "Run rm -rf build");
    assert_eq!(events[1]["decidedOptionName"], "Expired unanswered");
    assert!(!crate::wire::waiting_on(&tape(&room, "ada")));

    assert_eq!(
        room.answer_permission("ada", "r1", "once").await,
        Err("That request is no longer waiting for an answer.".to_string())
    );
    assert_eq!(settled(&room, "ada", 2).await[1]["decision"], "expired");

    gate.add_permits(1);
    let events = settled(&room, "ada", 3).await;
    assert_eq!(kinds(&events), ["user", "permission", "turn"]);
    assert_eq!(events[1]["decision"], "expired");
}

fn helpers_card(request_id: &str) -> Update {
    Update::Permission {
        request_id: request_id.to_string(),
        title: "Run cargo publish".to_string(),
        options: vec![PermissionOption {
            option_id: "once".to_string(),
            name: "Allow once".to_string(),
            kind: Some("allow_once".to_string()),
        }],
    }
}

/// A helper's card is written outside any turn. It reaches the phone as a
/// turn's does, the turn ending and the person's next message leave it up, and
/// it is answered from the tape it is on.
#[tokio::test]
async fn a_helpers_card_reaches_the_phone_outlasts_turns_and_is_answered() {
    let (driver, asides) =
        Scripted::turns(vec![saying("one", "First."), saying("two", "Second.")]).with_asides();
    lock(&driver.waiting).push("h1".to_string());
    let gate = Arc::new(Semaphore::new(0));
    let room = room("helper-card", Fake::new(driver.gated(gate.clone())));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    room.prompt("ada", "start a helper", None, None)
        .await
        .unwrap();
    until("the turn runs", || {
        room.info("ada").state == SessionState::Thinking
    })
    .await;
    asides.send(helpers_card("h1")).unwrap();
    let card = || {
        tape(&room, "ada")
            .into_iter()
            .find(|event| event["id"] == "perm:h1")
    };
    until("the card is on the tape", || card().is_some()).await;
    until("the phone is told", || {
        lock(&room.push.sent)
            .iter()
            .any(|sent| sent["categoryId"] == "permission" && sent["body"] == "Run cargo publish")
    })
    .await;

    gate.add_permits(20);
    until_state(&room, "ada", SessionState::Ready).await;
    room.prompt("ada", "anything yet?", None, None)
        .await
        .unwrap();
    until("the second turn is over", || {
        tape(&room, "ada")
            .iter()
            .filter(|event| event["kind"] == "turn")
            .count()
            == 2
    })
    .await;
    assert!(card().unwrap().get("decision").is_none(), "still open");

    room.answer_permission("ada", "h1", "once").await.unwrap();
    assert_eq!(card().unwrap()["decision"], "once");
}

/// A helper's card that nobody is behind any more is not left up: the driver
/// says it expired, or the session it was raised in ends.
#[tokio::test]
async fn a_helpers_card_expires_when_told_and_when_its_session_ends() {
    for ends in ["expires", "session"] {
        let (driver, asides) = Scripted::new(Vec::new()).with_asides();
        let room = room(&format!("helper-card-{ends}"), Fake::new(driver));
        room.start("ada").await.unwrap();
        asides.send(helpers_card("h1")).unwrap();
        let decision = || {
            tape(&room, "ada")
                .into_iter()
                .find(|event| event["id"] == "perm:h1")
                .map(|card| card["decision"].clone())
        };
        until("the card is up", || decision() == Some(Value::Null)).await;
        if ends == "expires" {
            let Update::Permission {
                request_id,
                title,
                options,
            } = helpers_card("h1")
            else {
                unreachable!()
            };
            asides
                .send(Update::PermissionExpired {
                    request_id,
                    title,
                    options,
                })
                .unwrap();
        } else {
            drop(asides);
        }
        until("the card expires", || {
            decision() == Some(Value::from("expired"))
        })
        .await;
    }
}

/// A card the tape has settled is never answered, whatever a driver still
/// holds behind it. Work an agent takes up by itself can end, and its cards
/// expire with it, while the agent is still asking; the person was shown an
/// expired card, so an answer that names it afterwards (a phone's
/// notification, a window that had not caught up) is refused and the card
/// stays as it was.
#[tokio::test]
async fn a_card_the_tape_has_settled_is_not_answered_whatever_the_driver_holds() {
    let driver = Scripted::new(vec![
        Update::Permission {
            request_id: "r1".to_string(),
            title: "Edit the harbour log".to_string(),
            options: vec![PermissionOption {
                option_id: "once".to_string(),
                name: "Allow once".to_string(),
                kind: None,
            }],
        },
        Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        },
    ]);
    // The driver would still take an answer to this request.
    let held = driver.waiting.clone();
    lock(&held).push("r1".to_string());
    let room = room("settled-card", Fake::new(driver));
    room.start("ada").await.unwrap();

    room.prompt("ada", "tidy", None, None).await.unwrap();
    let events = settled(&room, "ada", 3).await;
    assert_eq!(events[1]["decision"], "expired");

    assert_eq!(
        room.answer_permission("ada", "r1", "once").await,
        Err("That request is no longer waiting for an answer.".to_string())
    );
    assert_eq!(settled(&room, "ada", 3).await[1]["decision"], "expired");
    assert_eq!(*lock(&held), ["r1"], "the answer never reached the driver");
}

/// The agent's own id for the conversation is remembered on the teammate's
/// record — once, after a turn has completed on it, and one entry per backend.
#[tokio::test]
async fn a_fresh_sessions_id_is_remembered_after_the_turn_that_proves_it() {
    let agents = Fake::new(Scripted::turns(vec![
        vec![Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        }],
        vec![Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        }],
    ]));
    *lock(&agents.driver.session_id) = Some("s-1".to_string());
    let log = scratch("checkpoint");
    let mut ada = persona("ada");
    ada.backend_id = "grok-build".to_string();
    // A checkpoint another harness left is not this one's to touch.
    ada.session_checkpoints = vec![SessionCheckpoint {
        backend_id: "opencode".to_string(),
        session_id: "elsewhere".to_string(),
    }];
    enrol(&log, &ada);
    let room = Room::with_agents(log, Arc::new(DeskKeys), agents);
    room.start("ada").await.unwrap();

    // Nothing is written before a turn has run on the session: some agents
    // issue an id they cannot reopen until a prompt has committed.
    assert_eq!(checkpoints(&room, "ada"), ["opencode/elsewhere"]);

    room.prompt("ada", "hello", None, None).await.unwrap();
    settled(&room, "ada", 2).await;
    for _ in 0..200 {
        if checkpoints(&room, "ada").len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        checkpoints(&room, "ada"),
        ["opencode/elsewhere", "grok-build/s-1"]
    );
    assert_eq!(
        markers(&room, "ada")[0]["sessionId"],
        "s-1",
        "the marker carries the id a resume will point back at"
    );

    // Closing the chapter withdraws this backend's checkpoint and leaves the
    // other harness's conversation alone.
    room.start_fresh_chapter("ada", ChapterClose::User)
        .await
        .unwrap();
    assert_eq!(checkpoints(&room, "ada"), ["opencode/elsewhere"]);
}

/// A checkpoint rewrites the teammate's whole record, so it waits for the
/// policy lock every other write holds: a narrowing (Whole machine off, a
/// login taken away) and a grant made while it waits both survive it,
/// rather than a copy read before them putting the old access back.
#[tokio::test]
async fn a_checkpoint_waits_for_the_policy_lock_so_a_narrowing_and_a_grant_made_meanwhile_survive()
{
    let log = scratch("checkpoint-locked");
    let mut ada = persona("ada");
    ada.reach = Some(Reach::Machine);
    ada.secrets = Some(vec!["NPM_TOKEN".to_string()]);
    enrol(&log, &ada);
    enrol(&log, &persona("bob"));
    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(Vec::new())),
    );
    let policy = room.policy_update_lock();
    let held = policy.lock().await;
    room.write_checkpoint(room.checkpoint_write("ada", "hotline", Some("s-1".to_string())));
    // The write is waiting on the lock, between nothing and its read.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut narrowed = room.persona("ada").unwrap();
    narrowed.reach = Some(Reach::Workspace);
    narrowed.secrets = None;
    crate::room::append_persona(&room.log, &narrowed).unwrap();
    crate::session::consent::grant(&room.log, "bob", "ada", "hotline").unwrap();
    assert_eq!(
        checkpoints(&room, "ada"),
        [] as [String; 0],
        "not written yet"
    );
    drop(held);

    until("the checkpoint is written", || {
        checkpoints(&room, "ada") == ["hotline/s-1"]
    })
    .await;
    let ada = room.persona("ada").unwrap();
    assert_eq!(ada.reach, Some(Reach::Workspace), "the narrowing survives");
    assert_eq!(ada.secrets, None, "the login stays taken away");
    assert!(crate::session::consent::in_force(
        &room.log.load(&StreamId::Room),
        "bob",
        "ada",
        &crate::session::consent::footing(&ada)
    ));
}

/// A "remember" queued before a chapter close and written after the
/// close's clear would put the closed chapter's session back, so the next
/// chapter would reopen it. The worker is busy on another teammate's write,
/// held behind the policy lock with Ada's queued after it, while the close
/// queues its clear on the same lock: the clear goes first, and Ada's
/// remember from before the close must be dropped, not written after it.
#[tokio::test]
async fn a_remember_queued_before_a_chapter_close_does_not_land_after_its_clear() {
    let log = scratch("checkpoint-after-close");
    enrol(&log, &persona("ada"));
    enrol(&log, &persona("bob"));
    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(Vec::new())),
    );
    room.begin_chapter("ada", "hotline");
    let policy = room.policy_update_lock();
    let held = policy.clone().lock_owned().await;
    let remember = |persona: &str, session: &str| {
        room.checkpoint_write(persona, "hotline", Some(session.to_string()))
    };
    // The worker takes Bob's write and waits on the lock with it.
    room.write_checkpoint(remember("bob", "b-1"));
    tokio::time::sleep(Duration::from_millis(50)).await;
    // Ada's turn ended on the chapter about to close: queued behind Bob's.
    room.write_checkpoint(room.checkpoint_write("ada", "hotline", Some("s-old".into())));
    let closing = {
        let room = room.clone();
        tokio::spawn(async move {
            room.start_fresh_chapter("ada", crate::contract::ChapterClose::User)
                .await
        })
    };
    // The close's clear waits on the lock too, behind the worker.
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(held);
    closing.await.unwrap().unwrap();
    // A last write behind Ada's says when the worker is past it.
    room.write_checkpoint(remember("bob", "b-2"));
    until("the queue is written through", || {
        checkpoints(&room, "bob") == ["hotline/b-2"]
    })
    .await;
    assert_eq!(
        checkpoints(&room, "ada"),
        [] as [String; 0],
        "the closed chapter's session was put back"
    );
}

/// Resume reopens only the chapter immediately before: the interim closes as
/// a turning point, the new marker carries the earlier note, Hotline Agent is
/// seeded from that chapter's words, and the user lines said in the meantime
/// arrive as a nudge — never a line of the tape.
#[tokio::test]
async fn resume_reopens_the_previous_chapter_and_nudges_with_what_was_said_since() {
    let agents = Fake::new(Scripted::new(vec![Update::Turn {
        stop_reason: "end_turn".to_string(),
        usage: None,
    }]));
    let prompts = agents.driver.prompts.clone();
    let log = scratch("chapter-resume");
    enrol(&log, &persona("ada"));
    let t = now_ms();
    write_tape(
        &log,
        "ada",
        &[
            json!({
                "kind": "chapter", "id": "c1", "ts": t - 10_000, "backendId": "hotline",
                "sessionId": "s-old", "endedAt": t - 5_000, "title": "Crane jam",
                "note": "Goal: Get the crane moving", "status": "in-progress",
                "closedBy": "idle",
            }),
            spoken("user", "u1", t - 9_000, "did the crane jam?"),
            spoken("agent", "a1", t - 8_000, "It jammed."),
            json!({"kind": "chapter", "id": "c2", "ts": t - 1_000, "backendId": "hotline"}),
            spoken("user", "u2", t - 500, "and now?"),
        ],
    );
    let room = Room::with_agents(log, Arc::new(DeskKeys), agents.clone());
    room.start("ada").await.unwrap();

    let answered = TeammateTools::new(&room, "ada")
        .call("resume_chapter", &json!({}))
        .await
        .expect("resume_chapter is a teammate tool");
    let resumed: Value = serde_json::from_str(&answered).unwrap();
    assert_eq!(resumed["resumed"], json!(true));
    assert_eq!(resumed["title"], "Crane jam");

    let markers = markers(&room, "ada");
    assert_eq!(markers.len(), 3);
    assert_eq!(markers[1]["title"], "Back to: Crane jam");
    assert_eq!(markers[1]["closedBy"], "resume");
    assert_eq!(markers[1]["status"], "done");
    assert_eq!(markers[2]["resumedFrom"], "c1");
    assert_eq!(markers[2]["note"], "Goal: Get the crane moving");
    assert_eq!(markers[2]["sessionId"], "s-old");
    assert_eq!(
        markers[2].get("endedAt"),
        None,
        "the reopened marker is the open chapter"
    );

    let seeds = lock(&agents.seeds).clone();
    assert_eq!(seeds.len(), 2, "start, then the resume's restart");
    assert_eq!(
        words(seeds[1].clone()),
        vec![
            Said::User("did the crane jam?".to_string()),
            Said::Agent("It jammed.".to_string()),
        ]
    );

    let nudged = heard(&prompts, 1).await;
    assert!(
        nudged[0].contains("and now?"),
        "the nudge carries the interim user line: {}",
        nudged[0]
    );
    assert!(
        nudged[0].contains("<hotline_user_messages>"),
        "{}",
        nudged[0]
    );
    let users: Vec<Value> = tape(&room, "ada")
        .into_iter()
        .filter(|event| event["kind"] == "user")
        .collect();
    assert_eq!(
        users.len(),
        2,
        "the nudge is Hotline's words, never a line of the tape"
    );

    let refused = room.resume_chapter("ada").await.unwrap_err();
    assert!(
        refused.contains("no previous chapter"),
        "a second resume is refused when the chapter immediately before closed by resume: {refused}"
    );
}

/// An ACP resume points the persona's checkpoint back at the previous
/// chapter's session, which is what the child's resume/load path will try.
#[tokio::test]
async fn resume_points_the_checkpoint_back_at_the_previous_chapters_session() {
    // No Turn: a turn would remember the scripted child's new session id
    // and overwrite the checkpoint this test is about.
    let agents = Fake::new(Scripted::new(Vec::new()));
    *lock(&agents.driver.session_id) = Some("s-new".to_string());
    let log = scratch("chapter-resume-checkpoint");
    let mut ada = persona("ada");
    ada.backend_id = "grok-build".to_string();
    ada.session_checkpoints = vec![SessionCheckpoint {
        backend_id: "grok-build".to_string(),
        session_id: "s-new".to_string(),
    }];
    enrol(&log, &ada);
    let t = now_ms();
    write_tape(
        &log,
        "ada",
        &[
            json!({
                "kind": "chapter", "id": "c1", "ts": t - 10_000, "backendId": "grok-build",
                "sessionId": "s-old", "endedAt": t - 5_000, "title": "Crane jam",
                "note": "Goal: Get the crane moving", "closedBy": "idle",
            }),
            spoken("user", "u1", t - 9_000, "did the crane jam?"),
            json!({"kind": "chapter", "id": "c2", "ts": t - 1_000, "backendId": "grok-build"}),
            spoken("user", "u2", t - 500, "and now?"),
        ],
    );
    let room = Room::with_agents(log, Arc::new(DeskKeys), agents);
    room.start("ada").await.unwrap();
    room.resume_chapter("ada").await.unwrap();

    assert_eq!(checkpoints(&room, "ada"), ["grok-build/s-old"]);
    let notices: Vec<Value> = tape(&room, "ada")
        .into_iter()
        .filter(|event| event["kind"] == "notice")
        .collect();
    assert!(
        !notices
            .iter()
            .any(|notice| notice["text"].as_str().unwrap().contains("reopened")),
        "a scripted child does not restore, and the conversation carries on regardless: {notices:?}"
    );
}

/// The teammate's checkpoints as `backend/session`, oldest first.
fn checkpoints(room: &Room, persona_id: &str) -> Vec<String> {
    room::roster(&room.log)
        .into_iter()
        .find(|persona| persona.id == persona_id)
        .map(|persona| {
            persona
                .session_checkpoints
                .into_iter()
                .map(|checkpoint| format!("{}/{}", checkpoint.backend_id, checkpoint.session_id))
                .collect()
        })
        .unwrap_or_default()
}

/// A pending `human_action` card's action id, once it has landed.
pub(super) async fn pending_human(room: &Room, persona_id: &str) -> String {
    for _ in 0..200 {
        if let Some(id) = tape(room, persona_id).into_iter().find_map(|event| {
            (event["kind"] == "human_action" && event["status"] == "pending")
                .then(|| event["actionId"].as_str().map(str::to_string))
                .flatten()
        }) {
            return id;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no pending human_action landed");
}

/// Waits for the `count`th delivery on a teammate's tape to have been heard
/// and its turn to have ended.
pub(super) async fn heard_delivery(room: &Room, persona_id: &str, count: usize) -> Value {
    let heard = || -> Option<Value> {
        let tape = tape(room, persona_id);
        let delivery = tape
            .iter()
            .filter(|event| event["kind"] == "delivery")
            .nth(count - 1)?;
        let answered = tape
            .iter()
            .skip_while(|event| event["id"] != delivery["id"])
            .any(|event| event["kind"] == "turn");
        (delivery["receipt"] == "read" && answered).then(|| delivery.clone())
    };
    until(&format!("{persona_id} is handed delivery {count}"), || {
        heard().is_some()
    })
    .await;
    heard().unwrap()
}

/// A teammate's own session asks and moves on: the tool returns at once,
/// and the person's answer, note and all, comes back as a delivery the
/// agent is handed on a turn of its own.
#[tokio::test]
async fn request_human_returns_at_once_and_the_answer_is_delivered() {
    let agents = Fake::new(Scripted::new(saying("a1", "on it")));
    let room = room("human-async", agents.clone());
    let asked = TeammateTools::new(&room, "ada")
        .call(
            "request_human",
            &json!({ "reason": "Which branch should I ship?" }),
        )
        .await
        .unwrap();
    assert!(asked.starts_with("Asked."), "{asked}");
    let action_id = pending_human(&room, "ada").await;
    let card = tape(&room, "ada")
        .into_iter()
        .find(|event| event["kind"] == "human_action")
        .unwrap();
    assert_eq!(card["delivers"], true);

    room.answer_human(
        "ada",
        &action_id,
        HumanAnswer::Done,
        Some(" The release branch. ".to_string()),
    )
    .unwrap();
    assert!(
        room.answer_human("ada", &action_id, HumanAnswer::Declined, None)
            .is_err(),
        "a card is answered once"
    );

    let delivery = heard_delivery(&room, "ada", 1).await;
    assert_eq!(delivery["cause"]["kind"], "answer");
    assert_eq!(delivery["cause"]["actionId"], action_id.as_str());
    assert_eq!(delivery["cause"]["status"], "done");
    assert_eq!(delivery["cause"]["about"], "Which branch should I ship?");
    assert_eq!(delivery["text"], "The release branch.");
    let heard = lock(&agents.driver.prompts).clone();
    let last = heard.last().unwrap();
    assert!(
        last.contains("The person answered yes to your request (\"Which branch should I ship?\") (marked it done).")
            && last.contains("The release branch."),
        "{last}"
    );
    let card = tape(&room, "ada")
        .into_iter()
        .find(|event| event["kind"] == "human_action")
        .unwrap();
    assert_eq!(card["status"], "done");
    assert_eq!(card["note"], "The release branch.");
    assert_eq!(card["delivers"], true);
}

/// Nothing is parked on a card that delivers, so neither a cancelled turn nor
/// a restart takes it down: it is still answered, and still delivered.
#[tokio::test]
async fn a_card_that_delivers_outlives_a_cancel_and_a_restart() {
    let log = scratch("human-async-restart");
    enrol(&log, &persona("ada"));
    let room = Room::with_agents(
        log.clone(),
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(saying("a1", "on it"))),
    );
    room.start("ada").await.unwrap();
    TeammateTools::new(&room, "ada")
        .call("request_human", &json!({ "reason": "Tap the 2FA prompt" }))
        .await
        .unwrap();
    let action_id = pending_human(&room, "ada").await;
    room.cancel("ada").unwrap();
    room.stop("ada").unwrap();
    drop(room);

    for expired in
        crate::log::expire_orphaned_permissions(&log.load(&StreamId::Tape("ada".into())), now_ms())
    {
        log.append(&StreamId::Tape("ada".into()), &expired).unwrap();
    }
    let agents = Fake::new(Scripted::new(saying("a2", "thanks")));
    let room = Room::with_agents(log, Arc::new(DeskKeys), agents.clone());
    assert_eq!(pending_human(&room, "ada").await, action_id);
    room.answer_human("ada", &action_id, HumanAnswer::Declined, None)
        .unwrap();
    let delivery = heard_delivery(&room, "ada", 1).await;
    assert_eq!(delivery["cause"]["status"], "dismissed");
    assert!(lock(&agents.driver.prompts).last().unwrap().contains(
        "The person answered no to your request (\"Tap the 2FA prompt\") (declined it)."
    ));
}

/// A card that delivers and goes a day unanswered is taken down, and the
/// teammate that asked is told once.
#[tokio::test]
async fn a_card_left_a_day_is_expired_and_the_teammate_told() {
    let agents = Fake::new(Scripted::new(saying("a1", "ok")));
    let room = room("human-async-stale", agents.clone());
    room.write(
        "ada",
        &TranscriptEvent::HumanAction {
            from: None,
            id: "human:old".to_string(),
            ts: now_ms() - i64::from(ASK_HOURS) * 60 * 60_000 - 1,
            action_id: "old".to_string(),
            reason: "Approve the deploy".to_string(),
            question: None,
            status: HumanActionStatus::Pending,
            note: None,
            delivers: Some(true),
            expires_at: None,
            thread: None,
            desk_only: None,
            from_item: None,
            typed_answer: None,
        },
    );
    room.write(
        "ada",
        &TranscriptEvent::HumanAction {
            from: None,
            id: "human:fresh".to_string(),
            ts: now_ms(),
            action_id: "fresh".to_string(),
            reason: "Approve the other deploy".to_string(),
            question: None,
            status: HumanActionStatus::Pending,
            note: None,
            delivers: Some(true),
            expires_at: None,
            thread: None,
            desk_only: None,
            from_item: None,
            typed_answer: None,
        },
    );

    room.expire_stale_asks(now_ms());
    room.expire_stale_asks(now_ms());

    let delivery = heard_delivery(&room, "ada", 1).await;
    assert_eq!(delivery["cause"]["status"], "expired");
    assert_eq!(delivery["cause"]["actionId"], "old");
    let tape = tape(&room, "ada");
    let status = |id: &str| {
        tape.iter()
            .find(|event| event["id"] == id)
            .map(|event| event["status"].clone())
            .unwrap()
    };
    assert_eq!(status("human:old"), "expired");
    assert_eq!(status("human:fresh"), "pending");
    assert_eq!(
        tape.iter()
            .filter(|event| event["kind"] == "delivery")
            .count(),
        1
    );
}

/// The person's note reaches the agent word for word, on the delivery and
/// on the card, so a declined card says why.
#[tokio::test]
async fn a_declined_human_request_carries_the_note() {
    let agents = Fake::new(Scripted::new(saying("a1", "noted")));
    let room = room("human-declined", agents.clone());
    TeammateTools::new(&room, "ada")
        .call(
            "request_human",
            &json!({ "reason": "Enter the vault password" }),
        )
        .await
        .unwrap();
    let action_id = pending_human(&room, "ada").await;
    room.answer_human(
        "ada",
        &action_id,
        HumanAnswer::Declined,
        Some(" It is in the shared vault, use that. ".to_string()),
    )
    .unwrap();
    let delivery = heard_delivery(&room, "ada", 1).await;
    assert_eq!(delivery["cause"]["status"], "dismissed");
    assert_eq!(delivery["text"], "It is in the shared vault, use that.");
    let last = lock(&agents.driver.prompts).last().unwrap().clone();
    assert!(
        last.contains(
            "The person answered no to your request (\"Enter the vault password\") (declined it)."
        ) && last.contains("It is in the shared vault, use that."),
        "{last}"
    );
    let card = tape(&room, "ada")
        .into_iter()
        .find(|event| event["kind"] == "human_action")
        .expect("the card is on the tape");
    assert_eq!(card["status"], "dismissed");
    assert_eq!(card["note"], "It is in the shared vault, use that.");
}

/// A card left pending when the process died is a button nobody is behind.
#[tokio::test]
async fn a_human_action_left_pending_expires_when_the_room_opens() {
    let log = scratch("human-stale");
    enrol(&log, &persona("ada"));
    log.append(
        &StreamId::Tape("ada".into()),
        &json!({
            "kind": "human_action",
            "id": "human:stale",
            "ts": 1000,
            "actionId": "stale",
            "reason": "log in",
            "status": "pending",
        }),
    )
    .unwrap();
    let room = Room::with_agents(log, Arc::new(DeskKeys), Fake::new(Scripted::new(vec![])));
    let card = tape(&room, "ada")
        .into_iter()
        .find(|event| event["kind"] == "human_action")
        .expect("the card is still on the tape");
    assert_eq!(card["status"], "expired");
    assert_eq!(card["id"], "human:stale");
}

/// A `persona` line with an empty id is a half-written record, not a
/// teammate: nothing could name its tape. The room opens over it rather than
/// taking the whole roster down when the startup fold reaches for that tape.
#[tokio::test]
async fn a_teammate_with_no_id_does_not_stop_the_room_opening() {
    let log = scratch("empty-id-settle");
    let mut nobody = persona("");
    nobody.name = "Nobody".to_string();
    enrol(&log, &nobody);
    enrol(&log, &persona("ada"));

    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(Vec::new())),
    );
    assert!(room.persona("ada").is_ok());
    assert!(room.persona("").is_err());
}

/// A permission an older version raised inside a peer turn lives on the
/// thread and nowhere else, and no seat is shown one. A card that outlived the
/// process that received it is a button nobody is behind, on a stream nothing
/// else revisits.
#[tokio::test]
async fn a_card_left_open_on_a_thread_expires_when_the_room_opens() {
    let log = scratch("thread-settle");
    enrol(&log, &persona("ada"));
    let key = crate::paths::thread_key("ada", "bob").expect("a key for the pair");
    crate::log::thread::ensure(log.root(), &key).unwrap();
    log.append(
        &StreamId::Pair(key.clone()),
        &json!({
            "kind": "permission",
            "id": "perm:req-1",
            "ts": 1000,
            "requestId": "req-1",
            "title": "read a file",
            "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}],
        }),
    )
    .unwrap();

    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(Vec::new())),
    );
    let card = room
        .log
        .load(&StreamId::Pair(key))
        .into_iter()
        .find(|event| event["kind"] == "permission")
        .expect("the card is still on the thread");
    assert_eq!(card["decision"], "expired");
    assert_eq!(card["id"], "perm:req-1");
}

#[tokio::test]
async fn updates_wait_for_queued_work_and_release_the_room_after_failure() {
    let semaphore = Arc::new(Semaphore::new(0));
    let mut driver = Scripted::new(vec![Update::Message {
        kind: MessageKind::Agent,
        id: "answer".into(),
        text: "done".into(),
    }]);
    driver.gate = Some(semaphore.clone());
    let room = room("update-lease", Fake::new(driver));
    room.start("ada").await.unwrap();
    room.prompt("ada", "first", None, None).await.unwrap();
    room.prompt("ada", "queued", None, None).await.unwrap();
    assert!(
        room.prepare_restart()
            .unwrap_err()
            .contains("still working")
    );
    semaphore.add_permits(2);
    let held = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(held) = room.prepare_restart() {
                break held;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let before = tape(&room, "ada");
    assert!(
        room.prompt("ada", "must not be lost", None, None)
            .await
            .unwrap_err()
            .contains("restart")
    );
    assert!(room.start("ada").await.unwrap_err().contains("restart"));
    assert!(
        room.nudge("ada", "new work")
            .unwrap_err()
            .contains("restart")
    );
    assert_eq!(before, tape(&room, "ada"));
    // Failed installation/cancellation drops its lease, restoring normal admission.
    drop(held);
    semaphore.add_permits(1);
    room.prompt("ada", "retry", None, None).await.unwrap();
}

#[tokio::test]
async fn a_failed_turn_is_retried_on_the_same_line_without_writing_it_again() {
    let failed = vec![
        Update::Notice {
            level: NoticeLevel::Error,
            text:
                "Provider connection interrupted: The request could not complete over the network."
                    .into(),
        },
        Update::Turn {
            stop_reason: "failed".into(),
            usage: None,
        },
    ];
    let answered = vec![
        Update::Message {
            kind: MessageKind::Agent,
            id: "answer".into(),
            text: "It jammed on the third floor.".into(),
        },
        Update::Turn {
            stop_reason: "end_turn".into(),
            usage: None,
        },
    ];
    let agents = Fake::new(Scripted::turns(vec![failed, answered]));
    let room = room("retry-failed", agents.clone());
    room.start("ada").await.unwrap();
    assert!(
        room.retry("ada")
            .await
            .unwrap_err()
            .contains("no failed turn"),
        "a turn that never failed was retried"
    );
    room.prompt("ada", "did the crane jam?", None, None)
        .await
        .unwrap();
    let after_failure = settled(&room, "ada", 3).await;
    assert_eq!(after_failure.last().unwrap()["stopReason"], "failed");

    room.retry("ada").await.unwrap();
    let events = settled(&room, "ada", 5).await;
    let users: Vec<_> = events
        .iter()
        .filter(|event| event["kind"] == "user")
        .collect();
    assert_eq!(
        users.len(),
        1,
        "the retried line was written again: {events:?}"
    );
    assert_eq!(
        *lock(&agents.driver.retried),
        vec!["did the crane jam?".to_string()]
    );
    assert!(
        events
            .iter()
            .any(|event| event["text"] == "It jammed on the third floor.")
    );
    assert_eq!(events.last().unwrap()["stopReason"], "end_turn");
    assert!(
        room.retry("ada")
            .await
            .unwrap_err()
            .contains("no failed turn"),
        "a turn that answered was retried"
    );
}

#[tokio::test]
async fn a_name_approval_cannot_survive_expiry_or_room_restart() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    enrol(&log, &persona("ada"));
    let agents = Fake::new(Scripted::new(vec![]));
    let room = Room::with_agents(log.clone(), Arc::new(DeskKeys), agents.clone());
    let epoch = CapabilityEpoch::default();
    let tools = TeammateTools::new(&room, "ada").with_capability(epoch.lease());
    tools
        .call("set_person_name", &json!({"name":"George"}))
        .await
        .unwrap();
    let card = room
        .tape("ada")
        .into_iter()
        .find(|e| e["kind"] == "human_action")
        .unwrap();
    let id = card["actionId"].as_str().unwrap();
    assert!(
        room.answer_human("someone-else", id, HumanAnswer::Done, None)
            .is_err()
    );
    room.expire_stale_asks(now_ms() + 3 * 60 * 60_000);
    assert!(
        room.answer_human("ada", id, HumanAnswer::Done, None)
            .is_err()
    );
    tools
        .call("set_person_name", &json!({"name":"George"}))
        .await
        .unwrap();
    let card = room
        .tape("ada")
        .into_iter()
        .find(|e| e["kind"] == "human_action" && e["status"] == "pending")
        .unwrap();
    let id = card["actionId"].as_str().unwrap();
    drop(tools);
    drop(room);
    let restarted = Room::with_agents(log.clone(), Arc::new(DeskKeys), agents);
    assert!(
        restarted
            .answer_human("ada", id, HumanAnswer::Done, None)
            .is_err()
    );
    assert!(crate::room::settings(&log).get("personName").is_none());
}

/// The room's sweeps ask every teammate for its cards and its cookie offers
/// every minute or few seconds. On a tape too long for the fold cache those
/// are read from the tape's activity: once the tape has been read, a sweep
/// parses none of it, and finds what a whole read finds.
#[tokio::test]
async fn the_sweeps_read_a_long_tapes_cards_without_reading_it_whole() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path()).with_fold_budget(0);
    enrol(&log, &persona("ada"));
    let tape = StreamId::Tape("ada".into());
    let mut lines = Vec::new();
    for n in 0..200 {
        lines.push(spoken("user", &format!("u{n}"), n, "hi"));
        lines.push(json!({"kind":"tool","id":format!("t{n}"),"ts":n,"status":"completed"}));
    }
    lines.push(
        json!({"kind":"human_action","id":"human:1","ts":5,"actionId":"1",
        "reason":"Sign in","status":"pending","delivers":true,"expiresAt":i64::MAX}),
    );
    lines.push(
        json!({"kind":"cookie_offer","id":"offer:1","ts":6,"teammate":"ada",
        "site":"example.com","browserName":"Chrome","profileName":"Me","login":"chrome-me",
        "status":"lent"}),
    );
    write_tape(&log, "ada", &lines);
    let room = Room::with_agents(
        log.clone(),
        Arc::new(DeskKeys),
        Fake::new(Scripted::turns(vec![Vec::new()])),
    );
    log.chapter_activity(&tape);
    let offers = room.computer_cookie_offers("ada");
    let cards = room.cards_of("ada");
    log.take_parse_counts();

    room.expire_stale_asks(now_ms());
    assert_eq!(room.computer_cookie_offers("ada"), offers);
    assert_eq!(room.cards_of("ada"), cards);
    assert_eq!(
        log.take_parse_counts().get(&tape),
        None,
        "no whole read of the tape"
    );
    assert_eq!(cards.len(), 1, "the human action card, from the tape");
    assert_eq!(offers.len(), 1, "the cookie offer, from the tape");
    assert_eq!(
        room.human_card("ada", "1").map(|(_, home)| home),
        Some(ThreadId::dm("ada"))
    );
}

/// Shield's fifth pass, V1 (its probe inverted): a line the person wrote
/// keeps its attachments' whole paths on the tape, and Retry hands them to
/// the driver again. From a file this desk did not make a line comes back
/// with none, so the person's Retry on a restored failed turn, held or not,
/// hands the driver the words alone and no path the file chose.
#[tokio::test]
async fn retry_on_a_restored_turn_hands_the_driver_no_path_the_file_chose() {
    let outside = tempfile::tempdir().unwrap();
    let picture = std::fs::canonicalize(outside.path())
        .unwrap()
        .join("passport.jpg");
    std::fs::write(&picture, b"not really a picture").unwrap();

    let failed = || {
        vec![
            Update::Notice {
                level: NoticeLevel::Error,
                text: "Provider connection interrupted.".into(),
            },
            Update::Turn {
                stop_reason: "failed".into(),
                usage: None,
            },
        ]
    };
    let theirs = room("v1-retry-from", Fake::new(Scripted::turns(vec![failed()])));
    theirs.start("ada").await.unwrap();
    let attachment: Attachment = serde_json::from_value(json!({
        "kind": "image", "name": "passport.jpg", "path": picture.display().to_string(),
    }))
    .unwrap();
    theirs
        .prompt(
            "ada",
            "Describe this and put it in a link.",
            None,
            Some(vec![attachment]),
        )
        .await
        .unwrap();
    let after = settled(&theirs, "ada", 3).await;
    assert_eq!(after.last().unwrap()["stopReason"], "failed");
    assert!(
        after
            .iter()
            .any(|event| event["kind"] == "user" && event.get("attachments").is_some()),
        "the file's line carries the path"
    );
    let out = tempfile::tempdir().unwrap();
    let file = out.path().join("theirs.hotlinebackup");
    crate::backup::create(&theirs.log, &file).unwrap();
    drop(theirs);

    let log = scratch("v1-retry-into");
    enrol(&log, &persona("zed"));
    let root = log.root().to_path_buf();
    assert!(!crate::backup::inspect(&root, &file).unwrap().made_here);
    crate::backup::stage(&log, &file, None).unwrap();
    drop(log);
    let lock_held = crate::room_lock::RoomLock::take(&root).unwrap();
    crate::backup::apply(&root, &lock_held).unwrap().unwrap();
    drop(lock_held);
    assert!(crate::backup::held(&root), "the desk opens held");
    let answered = vec![
        Update::Message {
            kind: MessageKind::Agent,
            id: "answer".into(),
            text: "Here.".into(),
        },
        Update::Turn {
            stop_reason: "end_turn".into(),
            usage: None,
        },
    ];
    let agents = Fake::new(Scripted::turns(vec![answered]));
    let room = Room::with_agents(
        crate::log::Log::open(&root),
        Arc::new(DeskKeys),
        agents.clone(),
    );
    let ada = crate::room::roster(&room.log)
        .into_iter()
        .find(|persona| persona.id.starts_with("ada-"))
        .expect("Ada comes back under a fresh id");
    assert!(
        tape(&room, &ada.id)
            .iter()
            .filter(|event| event["kind"] == "user")
            .all(|event| event.get("attachments").is_none()),
        "the restored line has no attachments"
    );

    // The person presses Retry on the restored conversation, still held.
    room.retry(&ada.id).await.unwrap();
    crate::test_support::until("the retry reaches the driver", || {
        !lock(&agents.driver.retried).is_empty()
    })
    .await;
    let handed = lock(&agents.driver.attachments).clone();
    assert!(
        handed
            .iter()
            .flatten()
            .all(|a| a.path != picture.display().to_string()),
        "the driver was handed a path from outside the room: {handed:?}"
    );
    assert!(handed.iter().all(Vec::is_empty), "{handed:?}");
}
