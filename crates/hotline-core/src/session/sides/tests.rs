use super::*;
use crate::contract::{DeltaKind, SessionCheckpoint, StreamDelta};
use crate::driver::rig::Said;
use crate::driver::{MessageKind, Update};
use crate::mcp::server::TeammateTools;
use crate::session::marks::{MID_TURN, REACTION};
use crate::session::tests::{Fake, Scripted, enrol, persona, scratch};
use crate::test_support::until;
use crate::thread::SIDE_IDLE_MS;
use std::time::Duration;
use tokio::sync::Semaphore;

fn say(id: &str, text: &str) -> Update {
    Update::Message {
        kind: MessageKind::Agent,
        id: id.to_string(),
        text: text.to_string(),
    }
}

#[test]
fn a_list_previews_the_teammates_last_words_else_what_was_asked() {
    let asked = serde_json::json!({"kind": "user", "text": "  fix the\nCI badge "});
    let said = serde_json::json!({"kind": "agent", "text": "Done, it was the cache."});
    assert_eq!(preview_line(&[]), None);
    assert_eq!(
        preview_line(std::slice::from_ref(&asked)).as_deref(),
        Some("fix the CI badge")
    );
    assert_eq!(
        preview_line(&[asked, said]).as_deref(),
        Some("Done, it was the cache.")
    );
}

#[test]
fn a_pair_previews_its_newest_line_whichever_teammate_said_it() {
    let said = serde_json::json!({"kind": "agent", "text": "Which button goes first?"});
    let answered = serde_json::json!({"kind": "user", "text": "Open Browser."});
    assert_eq!(newest_line(&[]), None);
    let long = serde_json::json!({"kind": "agent", "text": "On it.\n\nAll four changes are in.\n"});
    assert_eq!(
        newest_line(std::slice::from_ref(&long)).as_deref(),
        Some("All four changes are in.")
    );
    assert_eq!(
        newest_line(&[said.clone(), answered.clone()]).as_deref(),
        Some("Open Browser.")
    );
    assert_eq!(
        preview_line(&[said, answered]).as_deref(),
        Some("Which button goes first?"),
        "a teammate's own thread still previews its last words"
    );
}

fn turn() -> Update {
    Update::Turn {
        stop_reason: "end_turn".to_string(),
        usage: None,
    }
}

fn room(name: &str, agents: Arc<Fake>) -> Arc<Room> {
    let log = scratch(name);
    enrol(&log, &persona("ada"));
    Room::with_agents_and_computers(
        log,
        Arc::new(crate::session::tests::DeskKeys),
        agents,
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    )
}

/// What a client is sent of a thread's stream: its link as the marker the
/// kind has always had. The stored line is checked where it is the point.
fn side_stream(room: &Room, side_id: &str) -> Vec<Value> {
    room.log
        .load(&StreamId::Side(side_id.to_string()))
        .into_iter()
        .map(Link::wire)
        .collect()
}

fn tape(room: &Room) -> Vec<Value> {
    room.log
        .load(&StreamId::Tape("ada".to_string()))
        .into_iter()
        .map(Link::wire)
        .collect()
}

fn kinds(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|event| event["kind"].as_str().unwrap_or_default().to_string())
        .collect()
}

async fn settled(room: &Arc<Room>, side_id: &str) {
    until("the side thread finishes its turn", || {
        room.sides.get(side_id).is_none_or(|side| !side.working())
    })
    .await;
}

/// Waits until the room's millisecond clock has moved on, so what happens
/// next has a later timestamp than what happened before.
async fn a_millisecond_passes() {
    let before = now_ms();
    until("the clock moves on", || now_ms() > before).await;
}

/// The person talks in a handoff, ends it with End thread, and brings it back.
/// What ending it does to the handoff is `exchanges/tests/loop_in.rs`'s.
#[tokio::test]
async fn a_handed_over_thread_takes_the_persons_words_and_their_end_and_continues() {
    let agents = Fake::new(Scripted::new(vec![say("m1", "On it."), turn()]));
    let room = room("side-handed-over", agents.clone());
    let (live, launch) = room
        .bring_up(
            "ada",
            Start {
                thread: ThreadId::side(new_id()),
                title: "Wire the gateway".to_string(),
                started: now_ms(),
                opener: Some(Opener {
                    persona_id: "mack".to_string(),
                    name: "Mack".to_string(),
                }),
                fresh: true,
                saved: None,
                handoff: None,
                asked: None,
                opened_with: None,
            },
        )
        .unwrap();
    room.launch(launch);
    room.prompt_side(&live.id, "do it my way", None)
        .await
        .unwrap();
    assert!(kinds(&side_stream(&room, &live.id)).contains(&"user".to_string()));

    room.archive_side(&live.id, SideEnd::Person, None).unwrap();
    assert_eq!(
        room.link_of(&ThreadId::side(&live.id)).unwrap().state,
        ThreadState::Closed(End::Person),
        "the person's End thread closes it"
    );
    let back = room.continue_side(&live.id).await.unwrap();
    assert_eq!(back.status, SideStatus::Live);
    assert!(room.sides.get(&live.id).is_some());
}

/// What the teammate is told in a thread it was handed: the person can talk
/// to it there, and only the reply that ends a turn of the handoff goes to
/// whoever handed it over.
#[test]
fn a_handed_over_threads_brief_says_the_persons_words_stay_in_it() {
    let mut mack = persona("mack");
    mack.name = "Mack".to_string();
    let brief = work_preamble(
        &persona("ada"),
        None,
        &[],
        false,
        OpenedBy::Handoff(&mack),
        None,
        None,
    );
    assert!(
        brief.contains("The person can read this thread and talk in it at any time"),
        "{brief}"
    );
    assert!(
        brief.contains("what you answer them stays here and does not go to Mack"),
        "{brief}"
    );
}

#[tokio::test]
async fn a_side_thread_opened_empty_waits_and_is_named_by_the_first_line() {
    let agents = Fake::new(Scripted::new(vec![say("m1", "On it."), turn()]));
    let room = room("side-empty", agents.clone());
    let summary = room.start_side("ada", "  ").await.unwrap();
    assert_eq!(summary.title, "");
    assert_eq!(summary.status, SideStatus::Live);
    // Its agent is still being brought up with nothing to say: no turn runs.
    assert!(!summary.working);
    assert_eq!(kinds(&side_stream(&room, &summary.side_id)), ["side"]);
    settled(&room, &summary.side_id).await;
    assert!(!room.sides("ada")[0].working);

    room.prompt_side(&summary.side_id, "Fix the CI badge\nit is red", None)
        .await
        .unwrap();
    settled(&room, &summary.side_id).await;
    assert_eq!(room.sides("ada")[0].title, "Fix the CI badge");
    let stored = room.log.load(&StreamId::Tape("ada".to_string()));
    assert_eq!(stored.last().unwrap()["title"], "Fix the CI badge");

    // A later line does not rename it, and a reply keeps what it answers.
    room.prompt_side_replying(&summary.side_id, "Also the README", Some("m1".into()), None)
        .await
        .unwrap();
    assert_eq!(room.sides("ada")[0].title, "Fix the CI badge");
    let stream = side_stream(&room, &summary.side_id);
    let said = stream
        .iter()
        .rfind(|event| event["kind"] == "user")
        .unwrap();
    assert_eq!(said["text"], "Also the README");
    assert_eq!(said["replyTo"], "m1");
}

/// A thread brought back with nothing to say holds its queue while its agent
/// starts, and runs no turn: the roster and the lists say it is not working
/// until a line is said in it.
#[tokio::test]
async fn a_thread_brought_back_runs_no_turn_until_a_line_is_said() {
    let starts = Arc::new(Semaphore::new(1));
    let agents =
        Fake::new(Scripted::new(vec![say("m1", "Done."), turn()]).slow_to_start(starts.clone()));
    let room = room("side-continued-starting", agents.clone());
    let id = room.start_side("ada", "Task").await.unwrap().side_id;
    settled(&room, &id).await;
    room.archive_side(&id, SideEnd::Person, None).unwrap();

    let back = room.continue_side(&id).await.unwrap();
    assert!(!back.working, "its agent is only starting");
    assert!(!room.sides("ada")[0].working);
    assert!(room.side_threads("ada").iter().all(|side| !side.working));
    assert!(room.sides.get(&id).unwrap().working(), "it holds its queue");

    room.prompt_side(&id, "One more thing", None).await.unwrap();
    assert!(room.sides("ada")[0].working, "a line waits for the start");
    starts.add_permits(1);
    until("the line is answered", || agents.prompts().len() == 2).await;
    settled(&room, &id).await;
    assert!(!room.sides("ada")[0].working);
}

#[tokio::test]
async fn a_side_thread_runs_on_its_own_stream_and_leaves_one_marker_on_the_tape() {
    let agents = Fake::new(Scripted::new(vec![say("m1", "On it."), turn()]));
    let room = room("side-start", agents.clone());
    let summary = room
        .start_side("ada", "Fix the CI badge\nit is red")
        .await
        .unwrap();
    assert_eq!(summary.title, "Fix the CI badge");
    assert_eq!(summary.status, SideStatus::Live);
    settled(&room, &summary.side_id).await;

    let stream = side_stream(&room, &summary.side_id);
    assert_eq!(kinds(&stream), ["side", "user", "agent", "turn"]);
    assert_eq!(stream[1]["text"], "Fix the CI badge\nit is red");
    assert_eq!(stream[2]["text"], "On it.");

    // The main tape holds the marker and none of the thread's words.
    let tape = tape(&room);
    assert_eq!(kinds(&tape), ["side"]);
    assert_eq!(tape[0]["id"], format!("link:side:{}", summary.side_id));
    assert_eq!(tape[0]["status"], "live");
    assert_eq!(tape[0]["personaId"], "ada");
    // Stored, it is a link; a client is sent the marker.
    let stored = room.log.load(&StreamId::Tape("ada".to_string()));
    assert_eq!(stored[0]["kind"], "link");
    assert_eq!(stored[0]["threadKind"], "side");
    assert_eq!(stored[0]["thread"], summary.side_id);
    assert_eq!(stored[0]["state"], "live");

    let sides = room.sides("ada");
    assert_eq!(sides.len(), 1);
    assert_eq!(sides[0].title, "Fix the CI badge");
    assert!(!sides[0].working);

    // Its own context: no seed, no checkpoint, no computer, and the brief.
    assert_eq!(lock(&agents.seeds).last().unwrap().as_slice(), []);
    let preamble = lock(&agents.preambles).last().cloned().unwrap();
    assert!(preamble.contains("This is a work thread"), "{preamble}");
    assert!(preamble.contains("Another thread of"), "{preamble}");
    assert_eq!(agents.prompts()[0], "Fix the CI badge\nit is red");
}

#[tokio::test]
async fn the_brief_makes_a_thread_a_working_session_that_does_not_close_itself() {
    let agents = Fake::new(Scripted::new(vec![turn()]));
    let room = room("side-brief", agents.clone());
    let summary = room.start_side("ada", "Triage the repos").await.unwrap();
    settled(&room, &summary.side_id).await;
    let preamble = lock(&agents.preambles).last().cloned().unwrap();
    assert!(!preamble.contains("When the task is done"), "{preamble}");
    assert!(preamble.contains("many requests"), "{preamble}");
    assert!(preamble.contains("do not suggest closing"), "{preamble}");
    assert!(preamble.contains("they said yes"), "{preamble}");
}

#[tokio::test]
async fn the_person_can_talk_in_a_side_thread_and_what_they_say_queues_behind_a_turn() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![
            vec![say("m1", "First."), turn()],
            vec![say("m2", "Second."), turn()],
        ])
        .gated(gate.clone()),
    );
    let room = room("side-prompt", agents.clone());
    let summary = room.start_side("ada", "Task").await.unwrap();
    let id = summary.side_id;
    assert!(room.sides("ada")[0].working);
    room.prompt_side(&id, "And another thing", None)
        .await
        .unwrap();
    gate.add_permits(10);
    until("the second prompt is heard and answered", || {
        agents.prompts().len() == 2 && !room.sides("ada")[0].working
    })
    .await;
    let stream = side_stream(&room, &id);
    let said: Vec<&str> = stream
        .iter()
        .filter(|event| event["kind"] == "user" || event["kind"] == "agent")
        .map(|event| event["text"].as_str().unwrap())
        .collect();
    assert_eq!(said, ["Task", "And another thing", "First.", "Second."]);
    assert_eq!(agents.prompts().len(), 2);
    assert_eq!(agents.prompts()[1], "And another thing");
    assert_eq!(kinds(&tape(&room)), ["side"], "nothing of it on the tape");
}

#[tokio::test]
async fn live_words_are_addressed_by_side_id_and_never_by_teammate() {
    let agents = Fake::new(Scripted::new(vec![
        Update::Delta {
            kind: MessageKind::Agent,
            message_id: "m1".to_string(),
            text: "Hel".to_string(),
        },
        say("m1", "Hello."),
        turn(),
    ]));
    let room = room("side-deltas", agents);
    let mut deltas = room.subscribe_deltas();
    let summary = room.start_side("ada", "Task").await.unwrap();
    settled(&room, &summary.side_id).await;
    let mut seen = Vec::new();
    while let Ok(delta) = deltas.try_recv() {
        seen.push(delta);
    }
    assert_eq!(
        seen,
        [StreamDelta::ThreadDelta {
            thread: ThreadId::side(summary.side_id),
            message_id: "m1".to_string(),
            kind: DeltaKind::Text,
            text: "Hel".to_string(),
        }]
    );
}

/// A side thread's agent may write a call's tags in a typed reply: it
/// streams and is kept as its written version, without a tag.
#[tokio::test]
async fn a_reply_in_a_side_thread_is_shown_and_kept_as_its_written_version() {
    let delta = |text: &str| Update::Delta {
        kind: MessageKind::Agent,
        message_id: "m1".to_string(),
        text: text.to_string(),
    };
    let agents = Fake::new(Scripted::new(vec![
        delta("<spoken>Fixed.</spoken> <written"),
        delta(">Fixed. See the diff.</written>"),
        say(
            "m1",
            "<spoken>Fixed.</spoken> <written>Fixed. See the diff.</written>",
        ),
        turn(),
    ]));
    let room = room("side-tags", agents);
    let mut deltas = room.subscribe_deltas();
    let summary = room.start_side("ada", "Task").await.unwrap();
    settled(&room, &summary.side_id).await;
    let mut streamed = String::new();
    while let Ok(delta) = deltas.try_recv() {
        if let StreamDelta::ThreadDelta { text, .. } = delta {
            streamed.push_str(&text);
        }
    }
    assert_eq!(streamed, "Fixed. See the diff.");
    let said: Vec<String> = side_stream(&room, &summary.side_id)
        .iter()
        .filter(|event| event["kind"] == "agent")
        .map(|event| event["text"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(said, ["Fixed. See the diff."]);
}

#[tokio::test]
async fn archiving_turns_the_marker_into_a_one_line_result_and_ends_the_agent() {
    let agents = Fake::new(Scripted::new(vec![
        say("m1", "The badge is green now."),
        turn(),
    ]));
    let room = room("side-archive", agents.clone());
    let summary = room.start_side("ada", "Fix the badge").await.unwrap();
    let id = summary.side_id;
    settled(&room, &id).await;
    room.archive_side(&id, SideEnd::Person, None).unwrap();
    assert!(room.sides("ada").is_empty(), "the chip goes");
    assert!(room.archive_side(&id, SideEnd::Person, None).is_ok());

    let tape = tape(&room);
    assert_eq!(tape.len(), 1);
    assert_eq!(tape[0]["status"], "archived");
    assert_eq!(tape[0]["archivedBy"], "person");
    assert_eq!(tape[0]["result"], "The badge is green now.");
    assert!(tape[0]["archivedAt"].as_i64().is_some());
    assert_eq!(tape[0]["ts"], summary.started_at, "it keeps its place");

    // Read-only from here on.
    assert!(room.prompt_side(&id, "more", None).await.is_err());
    let listed = room.side_threads("ada");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].status, SideStatus::Archived);
    assert_eq!(listed[0].result.as_deref(), Some("The badge is green now."));
    assert_eq!(
        room.side_threads("someone-else"),
        [] as [SideThreadSummary; 0]
    );
}

#[tokio::test]
async fn the_teammate_can_say_it_is_done_and_its_last_words_land_first() {
    let agents = Fake::new(Scripted::new(vec![say("m1", "All done."), turn()]));
    let room = room("side-agent-archive", agents);
    let summary = room.start_side("ada", "Task").await.unwrap();
    let id = summary.side_id;
    let tools = TeammateTools::new(&room, "ada").for_work(id.clone());
    let said = tools
        .call(
            "archive_thread",
            &serde_json::json!({ "summary": "Badge fixed." }),
        )
        .await
        .unwrap();
    assert!(said.contains("Archiving"), "{said}");
    until("ada has no side threads", || room.sides("ada").is_empty()).await;
    assert_eq!(room.sides("ada"), [] as [RunningSide; 0]);
    let stream = side_stream(&room, &id);
    assert!(stream.iter().any(|event| event["text"] == "All done."));
    assert_eq!(tape(&room)[0]["archivedBy"], "agent");
    assert_eq!(tape(&room)[0]["result"], "Badge fixed.");
}

#[tokio::test]
async fn a_side_threads_tools_are_its_own_set() {
    let agents = Fake::new(Scripted::new(vec![turn()]));
    let room = room("side-tools", agents);
    let summary = room.start_side("ada", "Task").await.unwrap();
    let tools = TeammateTools::new(&room, "ada").for_work(summary.side_id.clone());
    // Chapters belong to the main conversation; everything else a
    // teammate can do, a work thread can too.
    for refused in ["new_chapter", "resume_chapter"] {
        let error = tools
            .call(refused, &serde_json::json!({}))
            .await
            .unwrap_err();
        assert!(error.contains("chapters belong"), "{refused}: {error}");
    }
    let names: Vec<String> = tools
        .as_dynamic()
        .iter()
        .map(|tool| tool.name().to_string())
        .collect();
    assert!(names.contains(&"archive_thread".to_string()), "{names:?}");
    assert!(!names.contains(&"new_chapter".to_string()), "{names:?}");
    for full in [
        "schedule",
        "send_file",
        "send",
        "update_inbox",
        "request_human",
    ] {
        assert!(names.contains(&full.to_string()), "{full}: {names:?}");
    }
    // The main session's tools never offer it.
    let main = TeammateTools::new(&room, "ada");
    assert!(
        main.call("archive_thread", &serde_json::json!({ "summary": "x" }))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_limit_counts_running_agents_and_lets_go_of_the_idlest_for_a_new_one() {
    let agents = Fake::new(Scripted::new(vec![turn()]));
    let room = room("side-limit", agents);
    let first = room.start_side("ada", "One").await.unwrap();
    settled(&room, &first.side_id).await;
    a_millisecond_passes().await;
    let second = room.start_side("ada", "Two").await.unwrap();
    settled(&room, &second.side_id).await;
    a_millisecond_passes().await;
    let third = room.start_side("ada", "Three").await.unwrap();
    settled(&room, &third.side_id).await;
    assert_eq!(room.sides("ada").len(), MAX_LIVE);

    // One more parks the one that has waited longest; nothing is lost.
    a_millisecond_passes().await;
    let fourth = room.start_side("ada", "Four").await.unwrap();
    settled(&room, &fourth.side_id).await;
    let live: Vec<String> = room
        .sides("ada")
        .into_iter()
        .map(|side| side.title)
        .collect();
    assert_eq!(live, ["Two", "Three", "Four"]);
    let listed = room.side_threads("ada");
    let states: Vec<(&str, SideStatus)> = listed
        .iter()
        .map(|summary| (summary.title.as_str(), summary.status))
        .collect();
    assert_eq!(
        states,
        [
            ("Two", SideStatus::Live),
            ("Three", SideStatus::Live),
            ("Four", SideStatus::Live),
            ("One", SideStatus::Parked)
        ]
    );
    assert_eq!(tape(&room)[0]["status"], "parked");

    // Parked and archived threads are not agents: archiving one live
    // thread leaves room, and the parked one still does not count.
    room.archive_side(&second.side_id, SideEnd::Person, None)
        .unwrap();
    room.start_side("ada", "Five").await.unwrap();
    assert_eq!(room.sides("ada").len(), MAX_LIVE);
    assert!(room.start_side("nobody", "x").await.is_err());
}

#[tokio::test]
async fn a_third_thread_is_refused_only_while_both_places_are_mid_turn() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(Scripted::new(vec![say("m1", "Working."), turn()]).gated(gate.clone()));
    let room = room("side-busy", agents);
    room.start_side("ada", "One").await.unwrap();
    room.start_side("ada", "Two").await.unwrap();
    room.start_side("ada", "Three").await.unwrap();
    let refused = room.start_side("ada", "Four").await.unwrap_err();
    assert!(refused.contains("already has 3"), "{refused}");
    assert!(refused.contains("working"), "{refused}");
    assert_eq!(room.sides("ada").len(), 3, "none was touched");
    gate.add_permits(100);
}

#[tokio::test]
async fn stopping_the_teammate_archives_its_side_threads_as_stopped() {
    let agents = Fake::new(Scripted::new(vec![say("m1", "Working."), turn()]));
    let room = room("side-stop", agents.clone());
    let summary = room.start_side("ada", "Task").await.unwrap();
    settled(&room, &summary.side_id).await;
    let lease = room.sides.get(&summary.side_id).unwrap().capability.clone();
    let tools = TeammateTools::new(&room, "ada")
        .for_work(summary.side_id.clone())
        .with_capability(lease);
    let read = serde_json::json!({"thread": format!("side:{}", summary.side_id)});
    assert!(tools.call("read_thread", &read).await.is_ok());
    room.stop("ada").unwrap();
    assert_eq!(room.sides("ada"), [] as [RunningSide; 0]);
    assert_eq!(tape(&room)[0]["archivedBy"], "stopped");
    assert!(
        room.prompt_side(&summary.side_id, "hi", None)
            .await
            .is_err()
    );
    assert!(
        tools
            .call("search_thread", &serde_json::json!({ "query": "anything" }))
            .await
            .is_err(),
        "the thread's tool handles are dead"
    );
    assert!(
        tools.call("read_thread", &read).await.is_err(),
        "the reader dies with the thread's lease"
    );
    assert!(agents.cancel_count() >= 1, "its agent was stopped");
}

#[tokio::test]
async fn a_policy_change_and_a_removal_revoke_side_threads_too() {
    let agents = Fake::new(Scripted::new(vec![turn()]));
    let room = room("side-revoke", agents);
    room.start_side("ada", "One").await.unwrap();
    room.invalidate("ada").unwrap();
    assert_eq!(room.sides("ada"), [] as [RunningSide; 0]);
    // Refused while the policy is being rewritten; fine again afterwards.
    assert!(room.start_side("ada", "Two").await.is_err());
    room.capability_epoch("ada").activate();
    room.start_side("ada", "Three").await.unwrap();
    room.invalidate_all().unwrap();
    assert_eq!(room.sides("ada"), [] as [RunningSide; 0]);
    room.capability_epoch("ada").activate();
    room.start_side("ada", "Four").await.unwrap();
    room.forget("ada");
    assert_eq!(room.sides("ada"), [] as [RunningSide; 0]);
}

#[tokio::test]
async fn a_chapter_changing_in_the_main_conversation_leaves_a_side_thread_alone() {
    let agents = Fake::new(Scripted::new(vec![turn()]));
    let room = room("side-chapter", agents);
    let summary = room.start_side("ada", "Task").await.unwrap();
    room.stop_with_capability("ada");
    assert_eq!(room.sides("ada").len(), 1);
    room.prompt_side(&summary.side_id, "still here?", None)
        .await
        .unwrap();
}

/// A live mark decided on before a thread ended (a turn's end, the thread's
/// name, a delegation that ended) lands before the end or not at all, so a
/// thread that was parked or archived is never written back as live.
#[tokio::test]
async fn a_live_mark_that_comes_after_a_thread_ended_leaves_it_ended() {
    let agents = Fake::new(Scripted::new(vec![turn()]));
    let room = room("side-mark-after-end", agents);
    for ending in [Ending::Park, Ending::Close(End::Agent, None)] {
        let summary = room.start_side("ada", "Task").await.unwrap();
        settled(&room, &summary.side_id).await;
        let side = room.sides.get(&summary.side_id).unwrap();
        room.end_side(&side, ending);
        let ended = room
            .link_of(&ThreadId::side(&summary.side_id))
            .unwrap()
            .state;

        room.mark_side(&side, ThreadState::Live, None);
        assert_eq!(
            room.link_of(&ThreadId::side(&summary.side_id))
                .unwrap()
                .state,
            ended
        );
    }
}

#[tokio::test]
async fn an_idle_side_thread_is_parked_after_a_few_hours_but_not_a_working_one() {
    let agents = Fake::new(Scripted::new(vec![say("m1", "Done for now."), turn()]));
    let room = room("side-idle", agents.clone());
    let summary = room.start_side("ada", "Task").await.unwrap();
    settled(&room, &summary.side_id).await;
    room.sweep_threads(now_ms() + SIDE_IDLE_MS - 60_000);
    assert_eq!(room.sides("ada").len(), 1, "not yet");
    room.sweep_threads(now_ms() + SIDE_IDLE_MS + 60_000);
    assert!(room.sides("ada").is_empty(), "the agent is let go of");
    assert!(agents.cancel_count() >= 1);

    // Still open: parked, not archived, with nothing made of an ending.
    let tape = tape(&room);
    assert_eq!(tape.len(), 1);
    assert_eq!(tape[0]["status"], "parked");
    assert!(tape[0].get("archivedBy").is_none());
    assert!(tape[0].get("result").is_none());
    let listed = room.side_threads("ada");
    assert_eq!(listed[0].status, SideStatus::Parked);
    assert!(
        room.archive_side(&summary.side_id, SideEnd::Person, None)
            .is_ok()
    );
}

#[tokio::test]
async fn the_person_parks_a_live_thread_and_only_an_open_one() {
    let agents = Fake::new(Scripted::new(vec![say("m1", "Done for now."), turn()]));
    let room = room("side-park", agents.clone());
    let summary = room.start_side("ada", "Task").await.unwrap();
    let id = summary.side_id;
    settled(&room, &id).await;

    room.park_side_thread(&id).unwrap();
    assert!(room.sides("ada").is_empty(), "the agent is let go of");
    assert_eq!(tape(&room)[0]["status"], "parked");
    assert!(tape(&room)[0].get("archivedBy").is_none());
    room.park_side_thread(&id)
        .expect("parking a parked thread is not an error");

    room.archive_side(&id, SideEnd::Person, None).unwrap();
    assert!(
        room.park_side_thread(&id).is_err(),
        "an archived one is not open"
    );
    assert!(room.park_side_thread("ghost").is_err());
}

/// Parking lets go of the agent, which would cut a turn in flight: a thread
/// whose turn is working is refused the park and left live and working, for
/// the person to stop it or wait for its turn first.
#[tokio::test]
async fn the_person_cannot_park_a_thread_mid_turn() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(Scripted::new(vec![say("m1", "Working."), turn()]).gated(gate.clone()));
    let room = room("side-park-working", agents);
    let id = room.start_side("ada", "Task").await.unwrap().side_id;
    until("the side thread's turn is in flight", || {
        room.sides.get(&id).is_some_and(|side| side.working())
    })
    .await;

    let refused = room.park_side_thread(&id).unwrap_err();
    assert_eq!(
        refused,
        "That thread is working; stop or wait for its turn first."
    );
    let side = room.sides.get(&id).expect("the thread is still live");
    assert!(side.working(), "its turn is left running");

    gate.add_permits(100);
}

#[tokio::test]
async fn a_line_said_to_a_parked_thread_brings_it_back_from_its_own_stream() {
    let agents = Fake::new(Scripted::turns(vec![
        vec![say("m1", "Repo one is clean."), turn()],
        vec![say("m2", "Repo two has a stale lockfile."), turn()],
    ]));
    let room = room("side-wake", agents.clone());
    let summary = room.start_side("ada", "Triage my repos").await.unwrap();
    let id = summary.side_id;
    settled(&room, &id).await;
    room.sweep_threads(now_ms() + SIDE_IDLE_MS + 60_000);
    assert_eq!(room.sides("ada"), [] as [RunningSide; 0]);

    room.prompt_side(&id, "Now repo two", None).await.unwrap();
    assert_eq!(
        room.sides("ada").len(),
        1,
        "an agent again, without a button"
    );
    settled(&room, &id).await;
    assert_eq!(tape(&room)[0]["status"], "live");
    assert_eq!(agents.prompts().last().unwrap(), "Now repo two");

    // Hotline Agent has no session of its own to reopen: it was handed
    // what the thread had said as its history.
    let seeds = lock(&agents.seeds).clone();
    assert_eq!(seeds.len(), 2);
    assert_eq!(seeds[0], [] as [Said; 0]);
    let heard: Vec<String> = crate::session::tests::words(seeds[1].clone())
        .into_iter()
        .map(|line| match line {
            Said::User(text) | Said::Agent(text) => text,
        })
        .collect();
    assert_eq!(heard, ["Triage my repos", "Repo one is clean."]);
    let stream = side_stream(&room, &id);
    let said: Vec<&str> = stream
        .iter()
        .filter(|event| event["kind"] == "user" || event["kind"] == "agent")
        .map(|event| event["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        said,
        [
            "Triage my repos",
            "Repo one is clean.",
            "Now repo two",
            "Repo two has a stale lockfile."
        ]
    );
    assert_eq!(kinds(&tape(&room)), ["side"], "nothing of it on the tape");
}

#[tokio::test]
async fn an_archived_thread_stays_read_only_until_it_is_continued() {
    let agents = Fake::new(Scripted::turns(vec![
        vec![say("m1", "Fixed."), turn()],
        vec![say("m2", "Also this."), turn()],
    ]));
    let room = room("side-continue", agents);
    let summary = room.start_side("ada", "Fix the badge").await.unwrap();
    let id = summary.side_id;
    settled(&room, &id).await;
    room.archive_side(&id, SideEnd::Person, None).unwrap();
    let err = room.prompt_side(&id, "more", None).await.unwrap_err();
    assert!(err.contains("Continue"), "{err}");

    let back = room.continue_side(&id).await.unwrap();
    assert_eq!(back.status, SideStatus::Live);
    assert_eq!(back.title, "Fix the badge");
    assert_eq!(back.started_at, summary.started_at, "it keeps its place");
    assert_eq!(tape(&room).len(), 1);
    assert_eq!(tape(&room)[0]["status"], "live");
    assert!(tape(&room)[0].get("result").is_none(), "no stale result");
    room.prompt_side(&id, "And this", None).await.unwrap();
    settled(&room, &id).await;
    assert!(
        side_stream(&room, &id)
            .iter()
            .any(|event| event["text"] == "Also this.")
    );
    // Continuing a live one is answered as it is.
    assert_eq!(
        room.continue_side(&id).await.unwrap().status,
        SideStatus::Live
    );
    assert!(room.continue_side("missing").await.is_err());
}

#[tokio::test]
async fn a_child_thread_saves_its_session_after_a_turn_and_reopens_it() {
    let agents = Fake::new(Scripted::turns(vec![
        vec![say("m1", "On it."), turn()],
        vec![say("m2", "Yes."), turn()],
    ]));
    agents.reporting("s-side", true);
    let log = scratch("side-session");
    let mut ada = persona("ada");
    ada.backend_id = "grok-build".to_string();
    ada.cwd = log.root().join("ada").to_string_lossy().into_owned();
    // The teammate's own session is never the thread's.
    ada.session_checkpoints = vec![SessionCheckpoint {
        backend_id: "grok-build".to_string(),
        session_id: "main".to_string(),
    }];
    enrol(&log, &ada);
    let room = Room::with_agents_and_computers(
        log,
        Arc::new(crate::session::tests::DeskKeys),
        agents.clone(),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    let summary = room.start_side("ada", "Triage").await.unwrap();
    let id = summary.side_id;
    settled(&room, &id).await;
    assert_eq!(
        agents.views()[0].session_checkpoints,
        [] as [SessionCheckpoint; 0]
    );
    let marker = tape(&room)[0].clone();
    assert_eq!(marker["sessionId"], "s-side");
    assert_eq!(marker["backendId"], "grok-build");
    assert_eq!(side_stream(&room, &id)[0]["sessionId"], "s-side");

    room.sweep_threads(now_ms() + SIDE_IDLE_MS + 60_000);
    room.prompt_side(&id, "Next", None).await.unwrap();
    settled(&room, &id).await;
    let views = agents.views();
    let reopened = &views[1].session_checkpoints;
    assert_eq!(reopened.len(), 1);
    assert_eq!(
        (
            reopened[0].backend_id.as_str(),
            reopened[0].session_id.as_str()
        ),
        ("grok-build", "s-side")
    );
    assert_eq!(views.len(), 2, "recall worked, so nothing was replayed");
    let preamble = lock(&agents.preambles).last().cloned().unwrap();
    assert!(!preamble.contains("hotline_side_transcript"), "{preamble}");
    assert!(lock(&agents.seeds).iter().all(Vec::is_empty));
}

#[tokio::test]
async fn a_child_that_cannot_reopen_a_thread_is_given_its_transcript_instead() {
    let agents = Fake::new(Scripted::turns(vec![
        vec![say("m1", "The lockfile is stale."), turn()],
        vec![say("m2", "Noted."), turn()],
    ]));
    agents.reporting("s-side", false);
    let log = scratch("side-transcript");
    let mut ada = persona("ada");
    ada.backend_id = "grok-build".to_string();
    ada.cwd = log.root().join("ada").to_string_lossy().into_owned();
    enrol(&log, &ada);
    let room = Room::with_agents_and_computers(
        log,
        Arc::new(crate::session::tests::DeskKeys),
        agents.clone(),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    let summary = room.start_side("ada", "Triage").await.unwrap();
    let id = summary.side_id;
    settled(&room, &id).await;
    // Never claimed as recall: the harness said it did not restore.
    assert!(tape(&room)[0].get("sessionId").is_some());
    room.archive_side(&id, SideEnd::Person, None).unwrap();
    room.continue_side(&id).await.unwrap();
    settled(&room, &id).await;
    let preamble = lock(&agents.preambles).last().cloned().unwrap();
    assert!(preamble.contains("hotline_side_transcript"), "{preamble}");
    assert!(preamble.contains("The lockfile is stale."), "{preamble}");
    assert!(preamble.contains("Triage"), "{preamble}");
    let views = agents.views();
    assert!(
        views.last().unwrap().session_checkpoints.is_empty(),
        "the retry starts clean"
    );
    // The new session is not promised until a turn has run on it.
    assert!(tape(&room)[0].get("sessionId").is_none());
}

#[tokio::test]
async fn a_closing_note_is_written_on_archive_and_found_by_search() {
    let agents = Fake::answering(
        Scripted::new(vec![say("m1", "Pinned them."), turn()]),
        crate::session::tests::note_json("Harden CI workflow"),
    );
    let room = room("side-note", agents);
    let summary = room.start_side("ada", "Look at CI").await.unwrap();
    let id = summary.side_id;
    settled(&room, &id).await;
    room.archive_side(&id, SideEnd::Person, None).unwrap();
    until("the tape's marker has its note", || {
        tape(&room)[0].get("note").is_some()
    })
    .await;
    let marker = tape(&room)[0].clone();
    let note = marker["note"].as_str().unwrap();
    assert!(note.contains("Goal: Get the crane moving"), "{note}");
    assert!(note.contains("Outcome: It moved."), "{note}");
    assert!(note.contains("oil the winch"), "{note}");
    assert!(note.contains("Files: crane.log"), "{note}");
    // The main tape line is the title and one line of how it came out.
    assert_eq!(marker["title"], "Harden CI workflow");
    assert_eq!(marker["result"], "It moved.");
    assert_eq!(marker["status"], "archived");
    assert_eq!(side_stream(&room, &id)[0]["note"], marker["note"]);
    assert_eq!(listed_title(&room), "Harden CI workflow");

    let hits = crate::store::search::search(room.log.root(), "ada", "winch", Some(5)).unwrap();
    let text = serde_json::to_string(&hits).unwrap();
    assert!(text.contains(&format!("side:{id}")), "{text}");
}

/// A work thread's closing note is a chapter's note asked for its outcome in
/// the teammate's own voice ("Wrote…", "I wrote…"), never "the teammate":
/// the teammate's index quotes that outcome back to it as its own work.
#[tokio::test]
async fn a_work_threads_closing_note_is_asked_in_the_teammates_own_voice() {
    let agents = Fake::answering(
        Scripted::new(vec![say("m1", "Wrote release-plan.md."), turn()]),
        crate::session::tests::note_json("Release plan"),
    );
    let room = room("side-note-voice", agents.clone());
    let summary = room.start_side("ada", "Write the plan").await.unwrap();
    settled(&room, &summary.side_id).await;
    room.archive_side(&summary.side_id, SideEnd::Person, None)
        .unwrap();
    until("the tape's marker has its note", || {
        tape(&room)[0].get("note").is_some()
    })
    .await;
    let asked = lock(&agents.summarised).clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].starts_with(crate::session::chapters::INSTRUCTIONS),
        "{}",
        asked[0]
    );
    let voice = crate::session::chapters::OWN_VOICE;
    assert!(asked[0].ends_with(voice), "{}", asked[0]);
    assert!(voice.contains("own voice"), "{voice}");
    assert!(voice.contains("Never write \"the teammate\""), "{voice}");
}

fn listed_title(room: &Room) -> String {
    room.side_threads("ada")[0].title.clone()
}

#[tokio::test]
async fn what_the_teammate_wrote_as_the_result_survives_the_note() {
    let agents = Fake::answering(
        Scripted::new(vec![say("m1", "All done."), turn()]),
        crate::session::tests::note_json("Badge work"),
    );
    let room = room("side-note-result", agents);
    let summary = room.start_side("ada", "Task").await.unwrap();
    settled(&room, &summary.side_id).await;
    room.archive_side(
        &summary.side_id,
        SideEnd::Agent,
        Some("Badge fixed.".into()),
    )
    .unwrap();
    until("the tape's marker has its note", || {
        tape(&room)[0].get("note").is_some()
    })
    .await;
    assert_eq!(tape(&room)[0]["result"], "Badge fixed.");
    assert_eq!(tape(&room)[0]["title"], "Badge work");
}

#[tokio::test]
async fn an_archived_thread_is_found_by_search_as_the_line_it_left_behind() {
    let agents = Fake::new(Scripted::new(vec![
        say("m1", "Pinned the action versions."),
        turn(),
    ]));
    let room = room("side-search", agents);
    let summary = room.start_side("ada", "Harden the workflow").await.unwrap();
    settled(&room, &summary.side_id).await;
    room.archive_side(&summary.side_id, SideEnd::Person, None)
        .unwrap();
    let hits = crate::store::search::search(room.log.root(), "ada", "workflow", Some(5)).unwrap();
    let text = serde_json::to_string(&hits).unwrap();
    assert!(text.contains("Harden the workflow"), "{text}");
    assert!(
        text.contains(&format!("side:{}", summary.side_id)),
        "{text}"
    );
}

#[tokio::test]
async fn the_context_a_thread_opens_with_is_the_main_chapters_note_and_its_last_lines() {
    let agents = Fake::new(Scripted::new(vec![turn()]));
    let room = room("side-context", agents.clone());
    let tape_id = StreamId::Tape("ada".to_string());
    for event in [
        serde_json::json!({"kind":"chapter","id":"c1","ts":1,"backendId":"hotline","endedAt":2,
            "title":"Crane repair","note":"Goal: fix the crane. Outcome: winch oiled."}),
        serde_json::json!({"kind":"chapter","id":"c2","ts":3,"backendId":"hotline"}),
        serde_json::json!({"kind":"user","id":"u1","ts":4,"text":"How is the harbour?"}),
        serde_json::json!({"kind":"agent","id":"a1","ts":5,"text":"Quiet today."}),
    ] {
        room.log.append(&tape_id, &event).unwrap();
    }
    let summary = room
        .start_side("ada", "Check the tide tables")
        .await
        .unwrap();
    settled(&room, &summary.side_id).await;
    let preamble = lock(&agents.preambles).last().cloned().unwrap();
    assert!(preamble.contains("winch oiled"), "{preamble}");
    assert!(preamble.contains("Quiet today."), "{preamble}");
    assert!(
        !preamble.contains("Check the tide tables"),
        "the task is the first message"
    );
}

#[tokio::test]
async fn a_permission_card_in_a_thread_is_answered_by_side_id() {
    let gate = Arc::new(Semaphore::new(1));
    let agents = Fake::new(
        Scripted::new(vec![
            Update::Permission {
                request_id: "r1".to_string(),
                title: "Run the tests?".to_string(),
                options: vec![PermissionOption {
                    option_id: "allow".to_string(),
                    name: "Allow".to_string(),
                    kind: None,
                }],
            },
            turn(),
        ])
        .gated(gate.clone()),
    );
    agents.awaiting("r1");
    let room = room("side-permission", agents);
    let summary = room.start_side("ada", "Task").await.unwrap();
    until("a permission card on the side's stream", || {
        side_stream(&room, &summary.side_id)
            .iter()
            .any(|event| event["kind"] == "permission")
    })
    .await;
    assert!(
        room.side_threads("ada")[0].waiting,
        "the list says it is stopped on a card"
    );
    room.answer_side_permission(&summary.side_id, "r1", "allow")
        .await
        .unwrap();
    let card = side_stream(&room, &summary.side_id)
        .into_iter()
        .find(|event| event["kind"] == "permission")
        .unwrap();
    assert_eq!(card["decision"], "allow");
    assert_eq!(card["decidedOptionName"], "Allow");
    assert!(
        tape(&room)
            .iter()
            .all(|event| event["kind"] != "permission"),
        "never on the main tape"
    );
    assert!(
        room.answer_side_permission(&summary.side_id, "r1", "allow")
            .await
            .is_err(),
        "answerable once"
    );
}

/// A card raised in a work thread that nobody answers in time is settled on
/// the thread's own stream while its turn runs, and the thread stops reading
/// as stopped on a card; the answer that comes after is refused.
#[tokio::test]
async fn a_permission_card_in_a_thread_that_nobody_answers_expires_there_and_stops_waiting() {
    let gate = Arc::new(Semaphore::new(1));
    let options = vec![PermissionOption {
        option_id: "allow".to_string(),
        name: "Allow".to_string(),
        kind: None,
    }];
    let agents = Fake::new(
        Scripted::new(vec![
            Update::Permission {
                request_id: "r1".to_string(),
                title: "Run the tests?".to_string(),
                options: options.clone(),
            },
            Update::PermissionExpired {
                request_id: "r1".to_string(),
                title: "Run the tests?".to_string(),
                options,
            },
            turn(),
        ])
        .gated(gate.clone()),
    );
    let room = room("side-permission-lapsed", agents);
    let summary = room.start_side("ada", "Task").await.unwrap();
    let cards = || -> Vec<Value> {
        side_stream(&room, &summary.side_id)
            .into_iter()
            .filter(|event| event["kind"] == "permission")
            .collect()
    };
    until("a permission card on the side's stream", || {
        !cards().is_empty()
    })
    .await;
    assert!(room.side_threads("ada")[0].waiting);

    gate.add_permits(1);
    until("the card expires", || {
        cards().iter().any(|card| card["decision"] == "expired")
    })
    .await;
    let settled = cards();
    assert_eq!(settled.len(), 1, "one card, superseded: {settled:?}");
    assert_eq!(settled[0]["id"], "perm:r1");
    assert!(
        !side_stream(&room, &summary.side_id)
            .iter()
            .any(|event| event["kind"] == "turn"),
        "the turn is still running"
    );
    assert!(
        !room.side_threads("ada")[0].waiting,
        "the list still says it is stopped on a card"
    );
    assert_eq!(
        room.answer_side_permission(&summary.side_id, "r1", "allow")
            .await,
        Err("That request is no longer waiting for an answer.".to_string())
    );
    assert_eq!(cards()[0]["decision"], "expired");
    gate.add_permits(1);
}

/// A helper of a work thread's agent asks once the thread's turn is over: the
/// card is on the thread, which reads as waiting, is not parked under it, and
/// takes the answer.
#[tokio::test]
async fn a_helpers_card_in_a_thread_is_raised_after_its_turn_and_holds_the_thread() {
    let (driver, asides) = Scripted::new(vec![turn()]).with_asides();
    let agents = Fake::new(driver);
    agents.awaiting("h1");
    let room = room("side-helper-card", agents);
    let summary = room.start_side("ada", "Task").await.unwrap();
    until("the thread's turn is over", || {
        side_stream(&room, &summary.side_id)
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    asides
        .send(Update::Permission {
            request_id: "h1".to_string(),
            title: "Run the tests?".to_string(),
            options: vec![PermissionOption {
                option_id: "allow".to_string(),
                name: "Allow".to_string(),
                kind: None,
            }],
        })
        .unwrap();
    until("the thread reads as waiting", || {
        room.side_threads("ada")[0].waiting
    })
    .await;
    let side = room.live_side(&summary.side_id).unwrap();
    until("the turn lets go of the queue", || !side.working()).await;
    let much_later = now_ms() + 10 * SIDE_IDLE_MS;
    assert!(!room.park_idle_at(&side, None, much_later));

    room.answer_side_permission(&summary.side_id, "h1", "allow")
        .await
        .unwrap();
    assert!(!room.side_threads("ada")[0].waiting);
    assert!(room.park_idle_at(&side, None, much_later));
}

/// Waits until the room's agents have heard `count` lines.
async fn heard(agents: &Fake, count: usize) {
    until(&format!("the agent hears {count} lines"), || {
        agents.prompts().len() >= count
    })
    .await;
}

#[tokio::test]
async fn a_thread_opens_before_its_agent_is_up_and_the_first_line_waits_for_it() {
    let gate = Arc::new(Semaphore::new(0));
    let agents =
        Fake::new(Scripted::new(vec![say("m1", "On it."), turn()]).slow_to_start(gate.clone()));
    let room = room("side-slow-start", agents.clone());

    // The agent cannot start yet, and the thread is open all the same.
    let summary = tokio::time::timeout(
        Duration::from_secs(2),
        room.start_side("ada", "Fix the CI badge"),
    )
    .await
    .expect("opening a thread does not wait for its agent")
    .unwrap();
    assert_eq!(summary.status, SideStatus::Live);
    assert!(summary.working, "a thread starting is shown at work");
    let stream = side_stream(&room, &summary.side_id);
    assert_eq!(kinds(&stream), ["side", "user"]);
    assert_eq!(tape(&room)[0]["status"], "live");
    assert_eq!(agents.prompts(), [] as [String; 0]);

    // A line said while it starts is written at once and waits its turn.
    room.prompt_side(&summary.side_id, "And the README", None)
        .await
        .unwrap();
    assert_eq!(
        kinds(&side_stream(&room, &summary.side_id)),
        ["side", "user", "user"]
    );
    assert_eq!(agents.prompts(), [] as [String; 0]);

    gate.add_permits(1);
    heard(&agents, 2).await;
    settled(&room, &summary.side_id).await;
    assert_eq!(agents.prompts(), ["Fix the CI badge", "And the README"]);
    // Neither line was also handed over as history.
    assert_eq!(lock(&agents.seeds).last().unwrap().as_slice(), []);
}

#[tokio::test]
async fn an_agent_that_cannot_start_says_so_in_the_thread_and_the_thread_is_put_away() {
    let agents =
        Fake::new(Scripted::new(vec![turn()]).failing_to_start("the harness is not installed"));
    let room = room("side-failed-start", agents.clone());
    let summary = room.start_side("ada", "Task").await.unwrap();
    until("ada has no side threads", || room.sides("ada").is_empty()).await;
    assert!(room.sides("ada").is_empty(), "no agent is left behind");
    assert_eq!(agents.prompts(), [] as [String; 0]);

    let stream = side_stream(&room, &summary.side_id);
    let notice = stream
        .iter()
        .find(|event| event["kind"] == "notice")
        .expect("the thread says why");
    assert_eq!(notice["level"], "error");
    assert!(
        notice["text"]
            .as_str()
            .unwrap()
            .contains("the harness is not installed"),
        "{notice}"
    );
    let stored = room.log.load(&StreamId::Tape("ada".to_string()));
    assert_eq!(stored.last().unwrap()["state"], "closed");
    assert_eq!(stored.last().unwrap()["end"], "failed");
    assert!(
        stored.last().unwrap()["outcome"]
            .as_str()
            .unwrap()
            .contains("the harness is not installed")
    );
    // Its place is free again.
    assert!(room.sides.has_room("ada"));
    assert!(!room.work_is_open(&summary.side_id));
}

#[tokio::test]
async fn a_thread_ended_while_its_agent_starts_stays_ended() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(Scripted::new(vec![turn()]).slow_to_start(gate.clone()));
    let room = room("side-ended-starting", agents.clone());
    let summary = room.start_side("ada", "Task").await.unwrap();
    room.archive_side(&summary.side_id, SideEnd::Person, None)
        .unwrap();
    gate.add_permits(1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(room.sides("ada"), [] as [RunningSide; 0]);
    assert!(agents.prompts().is_empty(), "the task is not run");
    assert!(
        !side_stream(&room, &summary.side_id)
            .iter()
            .any(|event| event["kind"] == "notice"),
        "ending it on purpose is not a failed start"
    );
    assert!(!room.work_is_open(&summary.side_id));
}

#[tokio::test]
async fn cancelling_stops_the_turn_and_keeps_the_thread() {
    let gate = Arc::new(Semaphore::new(0));
    let script = Scripted::new(vec![say("m1", "Starting."), turn()])
        .gated(gate)
        .on_cancel(vec![Update::Turn {
            stop_reason: "aborted".to_string(),
            usage: None,
        }]);
    let agents = Fake::new(script);
    let room = room("side-cancel", agents.clone());
    let summary = room.start_side("ada", "Task").await.unwrap();
    until("the turn starts", || agents.prompts().len() == 1).await;
    room.cancel_side(&summary.side_id).unwrap();
    settled(&room, &summary.side_id).await;
    assert_eq!(room.sides("ada").len(), 1);
    assert!(agents.cancel_count() >= 1);
    assert!(
        side_stream(&room, &summary.side_id)
            .iter()
            .any(|event| event["stopReason"] == "aborted")
    );
}

// The work thread's lifecycle is one fact, however many readers ask for it.

/// A test's hold on a named point of a transition: the room stops there, on
/// whichever thread reaches it, until the test lets it go.
struct Held {
    entered: std::sync::mpsc::Receiver<()>,
    release: std::sync::mpsc::Sender<()>,
}

impl Held {
    fn entered(&self) {
        self.entered
            .recv_timeout(crate::test_support::PATIENCE)
            .expect("the room never reached the point");
    }

    fn release(&self) {
        let _ = self.release.send(());
    }
}

fn hold(room: &Room, point: &'static str) -> Held {
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let once = std::sync::atomic::AtomicBool::new(false);
    *lock(&room.sides.hook) = Some(Arc::new(move |at| {
        if at == point && !once.swap(true, Ordering::SeqCst) {
            let _ = entered_tx.send(());
            let _ = lock(&release_rx).recv_timeout(crate::test_support::PATIENCE);
        }
    }));
    Held { entered, release }
}

/// Ends a thread on a thread of its own, so the test can stand inside the end.
fn end_apart(room: &Arc<Room>, side: Arc<LiveSide>, ending: Ending) -> std::thread::JoinHandle<()> {
    let handle = tokio::runtime::Handle::current();
    let room = room.clone();
    std::thread::spawn(move || {
        let _in_the_runtime = handle.enter();
        room.end_side(&side, ending);
    })
}

fn poll_once<F: std::future::Future>(future: std::pin::Pin<&mut F>) -> std::task::Poll<F::Output> {
    future.poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
}

async fn two_turns(name: &str) -> (Arc<Room>, Arc<Fake>, String) {
    let agents = Fake::new(Scripted::turns(vec![
        vec![say("m1", "One."), turn()],
        vec![say("m2", "Two."), turn()],
    ]));
    let room = room(name, agents.clone());
    let id = room.start_side("ada", "Task").await.unwrap().side_id;
    settled(&room, &id).await;
    (room, agents, id)
}

/// A line said while a thread is let go of finds the thread parked, not a link
/// that says live with nothing behind it: it waits for the end and wakes the
/// thread, and is never refused as "not live".
#[tokio::test]
async fn a_line_said_while_a_thread_is_being_parked_waits_for_it_and_wakes_it() {
    let (room, agents, id) = two_turns("side-park-window").await;
    let side = room.sides.get(&id).unwrap();
    let held = hold(&room, "ending");
    let ending = end_apart(&room, side, Ending::Park);
    held.entered();

    let mut prompt = Box::pin(room.prompt_side(&id, "Now two", None));
    assert!(
        poll_once(prompt.as_mut()).is_pending(),
        "the line waits for the thread to finish parking"
    );
    held.release();
    prompt.await.expect("a line is never refused as not live");
    ending.join().unwrap();
    settled(&room, &id).await;
    assert!(agents.prompts().iter().any(|text| text.contains("Now two")));
    assert_eq!(
        room.link_of(&ThreadId::side(&id)).unwrap().state,
        ThreadState::Live
    );
}

/// A line that reaches a thread already decided on for parking, from a caller
/// that looked it up before, reopens the thread and is heard.
#[tokio::test]
async fn a_line_that_reaches_a_thread_as_it_parks_reopens_it_and_is_heard() {
    let (room, agents, id) = two_turns("side-park-late").await;
    let side = room.sides.get(&id).unwrap();
    let held = hold(&room, "ending");
    let ending = end_apart(&room, side.clone(), Ending::Park);
    held.entered();

    room.say_in_side(&side, "a late line", None, None, None);
    held.release();
    ending.join().unwrap();
    until("the late line is heard by an agent again", || {
        agents
            .prompts()
            .iter()
            .any(|text| text.contains("a late line"))
    })
    .await;
    assert!(
        room.sides
            .get(&id)
            .is_some_and(|side| !side.closed.is_set())
    );
}

/// The idle sweep looked at the thread, found it quiet, and a line landed
/// before it acted: the thread is left alone.
#[tokio::test]
async fn the_sweep_leaves_a_thread_a_line_landed_in_after_it_looked() {
    let (room, _agents, id) = two_turns("side-sweep-race").await;
    let side = room.sides.get(&id).unwrap();
    let landing = side.clone();
    *lock(&room.sides.hook) = Some(Arc::new(move |at| {
        if at == "swept" {
            lock(&landing.turns).running = true;
        }
    }));
    room.sweep_threads(now_ms() + SIDE_IDLE_MS + 60_000);
    assert!(room.sides.get(&id).is_some(), "still live");
    assert!(!side.closed.is_set(), "its authority is not revoked");
    assert!(side.capability.check().is_ok());
    assert_eq!(
        room.link_of(&ThreadId::side(&id)).unwrap().state,
        ThreadState::Live
    );
}

/// A place is made for a new thread by parking the idlest one; when a line
/// lands in it first, that one is left alone and the next idlest is parked.
#[tokio::test]
async fn a_thread_a_line_landed_in_is_not_the_one_let_go_of_for_a_new_one() {
    let agents = Fake::new(Scripted::new(vec![turn()]));
    let room = room("side-evict-race", agents);
    let mut ids = Vec::new();
    for task in ["One", "Two", "Three"] {
        let id = room.start_side("ada", task).await.unwrap().side_id;
        settled(&room, &id).await;
        a_millisecond_passes().await;
        ids.push(id);
    }
    let first = room.sides.get(&ids[0]).unwrap();
    let landing = first.clone();
    *lock(&room.sides.hook) = Some(Arc::new(move |at| {
        if at == "evict" {
            lock(&landing.turns).running = true;
        }
    }));
    let four = room.start_side("ada", "Four").await.unwrap().side_id;
    assert!(room.sides.get(&ids[0]).is_some(), "the busy one stays");
    assert!(!first.closed.is_set());
    assert_eq!(
        room.link_of(&ThreadId::side(&ids[0])).unwrap().state,
        ThreadState::Live
    );
    assert!(
        room.sides.get(&ids[1]).is_none(),
        "the next idlest is parked"
    );
    assert_eq!(
        room.link_of(&ThreadId::side(&ids[1])).unwrap().state,
        ThreadState::Parked
    );
    assert!(room.sides.get(&four).is_some());
}

/// Continuing an archived thread whose agent will not start leaves it
/// archived, with what it ended with, not parked for the next line to wake.
#[tokio::test]
async fn a_continue_that_cannot_start_leaves_the_thread_archived() {
    let (room, agents, id) = two_turns("side-continue-fails").await;
    room.archive_side(&id, SideEnd::Person, Some("Done.".into()))
        .unwrap();
    let archived = room.link_of(&ThreadId::side(&id)).unwrap();
    agents.fail_starts("the harness is gone");
    room.continue_side(&id).await.unwrap();
    until("the failed start is put away", || {
        room.sides.get(&id).is_none()
    })
    .await;
    let now = room.link_of(&ThreadId::side(&id)).unwrap();
    assert_eq!(now.state, ThreadState::Closed(End::Person));
    assert_eq!(now.outcome, archived.outcome);
    assert!(!room.work_is_open(&id));
    assert!(
        room.prompt_side(&id, "again", None)
            .await
            .unwrap_err()
            .contains("Continue")
    );
}

/// Archiving a thread from a link read before it woke does not close the
/// thread that is live now.
#[tokio::test]
async fn archiving_from_a_stale_parked_read_leaves_a_woken_thread_live() {
    let (room, _agents, id) = two_turns("side-stale-archive").await;
    room.park_side_thread(&id).unwrap();
    let stale = room.link_of(&ThreadId::side(&id)).unwrap();
    assert_eq!(stale.state, ThreadState::Parked);
    room.prompt_side(&id, "Now two", None).await.unwrap();
    settled(&room, &id).await;

    let _ = room.archive_parked(stale, End::Person, None);
    assert_eq!(
        room.link_of(&ThreadId::side(&id)).unwrap().state,
        ThreadState::Live
    );
    assert!(
        room.sides
            .get(&id)
            .is_some_and(|side| !side.closed.is_set())
    );
}

/// The thread's own stream is the truth, and the tape's copy follows it. A
/// restart after a crash between the two settles the tape to the stream, so a
/// thread that was archived is not parked by a tape copy that still said live.
#[tokio::test]
async fn startup_settles_a_tape_copy_that_lags_its_threads_own_stream() {
    let (room, _agents, id) = two_turns("side-settle-lag").await;
    let tape_id = StreamId::Tape("ada".to_string());
    let live_copy = room.log.load(&tape_id).last().cloned().unwrap();
    room.archive_side(&id, SideEnd::Person, None).unwrap();
    room.log.append(&tape_id, &live_copy).unwrap();

    room.settle();
    assert_eq!(
        room.link_of(&ThreadId::side(&id)).unwrap().state,
        ThreadState::Closed(End::Person),
        "archived stays archived"
    );
    let last = room
        .log
        .load(&tape_id)
        .into_iter()
        .rev()
        .find_map(|e| Link::read(&e));
    assert_eq!(last.unwrap().state, ThreadState::Closed(End::Person));
}

/// A crash that left the stream live under a tape that says parked (the order
/// links were once written in) is repaired at startup, not left live forever
/// with nothing behind it.
#[tokio::test]
async fn startup_repairs_a_stream_left_live_under_a_tape_that_says_parked() {
    let (room, _agents, id) = two_turns("side-settle-stream-live").await;
    let live = room.link_of(&ThreadId::side(&id)).unwrap();
    room.park_side_thread(&id).unwrap();
    room.log
        .append(&StreamId::Side(id.clone()), &live.event())
        .unwrap();
    assert_eq!(
        room.link_of(&ThreadId::side(&id)).unwrap().state,
        ThreadState::Live
    );

    room.settle();
    assert_eq!(
        room.link_of(&ThreadId::side(&id)).unwrap().state,
        ThreadState::Parked
    );
}

/// A change to a link is made to the link as it is when it is written: a
/// thread that woke after the change was decided on keeps what it woke to.
#[tokio::test]
async fn a_link_change_is_made_to_the_link_as_it_stands_when_written() {
    let (room, _agents, id) = two_turns("side-amend").await;
    let thread = ThreadId::side(&id);
    room.park_side_thread(&id).unwrap();
    room.prompt_side(&id, "Now two", None).await.unwrap();
    settled(&room, &id).await;

    let wrote = room.amend_link(&thread, |fresh| {
        assert_eq!(fresh.state, ThreadState::Live, "read under the lock");
        Some(Link {
            handoff_ended: true,
            ..fresh
        })
    });
    assert!(wrote);
    let link = room.link_of(&thread).unwrap();
    assert_eq!(link.state, ThreadState::Live);
    assert!(link.handoff_ended);
    assert!(!room.amend_link(&thread, |_| None), "nothing to change");
}

// A line said into a work thread's turn in flight joins it, as in the main
// conversation, when the agent takes input mid-turn.

/// The person's line said while a thread's turn runs goes into that turn:
/// the agent hears it at once, the turn is neither cut nor run again, and
/// nothing says it waits.
#[tokio::test]
async fn a_persons_line_said_mid_turn_joins_the_turn_in_flight() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::new(vec![
            say("m1", "Step 3 of 5."),
            say("m2", "Done, in 4."),
            turn(),
        ])
        .gated(gate.clone())
        .consuming(),
    );
    let room = room("side-steer-joins", agents.clone());
    let id = room
        .start_side("ada", "Do it in 5 steps")
        .await
        .unwrap()
        .side_id;
    until("the turn is running", || agents.prompts().len() == 1).await;
    room.prompt_side(&id, "Make it 4 steps in all", None)
        .await
        .unwrap();
    assert_eq!(
        agents.steered(),
        [format!("Make it 4 steps in all\n\n{MID_TURN}")]
    );
    gate.add_permits(10);
    settled(&room, &id).await;
    assert_eq!(agents.prompts(), ["Do it in 5 steps"], "no second turn");
    assert_eq!(agents.cancel_count(), 0, "the turn was not cut");
    assert!(
        side_stream(&room, &id)
            .iter()
            .all(|event| event["kind"] != "notice"),
        "nothing says it waits"
    );
}

/// A work thread can admit the question directly while the runner is
/// waiting. Its very first update may already be the answer.
#[tokio::test]
async fn a_question_in_a_work_thread_is_answered_in_chat_before_the_next_tool() {
    let gate = Arc::new(Semaphore::new(0));
    let read = |id: &str| Update::ToolCall {
        call_id: id.to_string(),
        title: "Read the file".into(),
        kind: "read".into(),
    };
    let agents = Fake::new(
        Scripted::new(vec![
            say("opening", "Checking."),
            read("first"),
            say("answer", "Two files remain."),
            read("second"),
            say("aside", "Looking at the logs."),
            read("third"),
            say("done", "Finished."),
            turn(),
        ])
        .gated(gate.clone())
        .consuming(),
    );
    let room = room("work-chat", agents.clone());
    let id = room.start_side("ada", "Check files").await.unwrap().side_id;
    gate.add_permits(2);
    until("the first tool", || {
        side_stream(&room, &id)
            .iter()
            .any(|event| event["kind"] == "tool")
    })
    .await;
    room.prompt_side(&id, "How many left?", None).await.unwrap();
    assert_eq!(agents.steered(), [format!("How many left?\n\n{MID_TURN}")]);
    gate.add_permits(4);
    until("the third tool", || {
        side_stream(&room, &id)
            .iter()
            .filter(|event| event["kind"] == "tool")
            .count()
            >= 3
    })
    .await;
    let events = side_stream(&room, &id);
    assert!(
        events
            .iter()
            .any(|event| event["id"] == "answer" && event["kind"] == "agent"),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event["id"] == "aside" && event["kind"] == "thought"),
        "{events:?}"
    );
    room.prompt_side(&id, "👍", None).await.unwrap();
    assert_eq!(agents.steered()[1], format!("👍\n\n{REACTION}"));
    gate.add_permits(2);
    settled(&room, &id).await;
    assert_eq!(agents.prompts(), ["Check files"]);
}

/// A refusal can be pending even when Stop races with a normal end.
#[tokio::test]
async fn stopping_a_work_thread_discards_a_refusal_returned_at_the_end() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::new(vec![turn()])
            .gated(gate.clone())
            .steerable()
            .on_cancel(vec![turn()]),
    );
    let room = room("work-stop", agents.clone());
    let id = room.start_side("ada", "Check files").await.unwrap().side_id;
    until("a turn is open", || agents.prompts().len() == 1).await;
    room.prompt_side(&id, "Keep going", None).await.unwrap();
    assert_eq!(agents.steered().len(), 1);
    room.cancel_side(&id).unwrap();
    gate.add_permits(2);
    settled(&room, &id).await;
    assert_eq!(agents.prompts(), ["Check files"]);
}

/// An agent that cannot take a line mid-turn hears it when the turn ends,
/// and the thread says so as it is said.
#[tokio::test]
async fn a_persons_line_waits_and_says_so_when_the_agent_cannot_take_it_mid_turn() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![
            vec![say("m1", "First."), turn()],
            vec![say("m2", "Second."), turn()],
        ])
        .gated(gate.clone()),
    );
    let room = room("side-steer-waits", agents.clone());
    let id = room.start_side("ada", "Task").await.unwrap().side_id;
    until("the turn is running", || agents.prompts().len() == 1).await;
    room.prompt_side(&id, "And another thing", None)
        .await
        .unwrap();
    let notices: Vec<String> = side_stream(&room, &id)
        .iter()
        .filter(|event| event["kind"] == "notice")
        .filter_map(|event| event["text"].as_str().map(str::to_string))
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].contains("waits for the turn in flight to end"),
        "{notices:?}"
    );
    gate.add_permits(10);
    until("the line gets its own turn", || agents.prompts().len() == 2).await;
    assert_eq!(agents.prompts()[1], "And another thing");
}

/// A line the agent took into a turn but never used goes back first, as it
/// was said, and is the next turn.
#[tokio::test]
async fn a_steered_line_the_agent_never_used_is_the_next_turn() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![
            vec![say("m1", "First."), turn()],
            vec![say("m2", "Second."), turn()],
        ])
        .gated(gate.clone())
        .steerable(),
    );
    let room = room("side-steer-unused", agents.clone());
    let id = room.start_side("ada", "Task").await.unwrap().side_id;
    until("the turn is running", || agents.prompts().len() == 1).await;
    room.prompt_side(&id, "Use the other file", None)
        .await
        .unwrap();
    assert_eq!(
        agents.steered(),
        [format!("Use the other file\n\n{MID_TURN}")]
    );
    gate.add_permits(10);
    until("the unused line runs next", || agents.prompts().len() == 2).await;
    assert_eq!(agents.prompts()[1], "Use the other file");
}

/// What a stop kept in `pending.json` for the next start.
fn kept_for_next_start(room: &Room) -> Vec<Value> {
    std::fs::read(room.log.root().join(crate::session::stopping::PENDING_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The next desk on the same data.
fn reopened(root: std::path::PathBuf, agents: Arc<Fake>) -> Arc<Room> {
    Room::with_agents_and_computers(
        crate::log::Log::open(root),
        Arc::new(crate::session::tests::DeskKeys),
        agents,
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    )
}

/// The person's line waiting behind a thread's turn when the desk restarts
/// is kept, and the next desk hands it to that thread once: not the line
/// the cut turn was running, and not twice.
#[tokio::test]
async fn a_persons_line_waiting_in_a_thread_is_handed_to_it_once_after_a_restart() {
    let gate = Arc::new(Semaphore::new(0));
    let agents =
        Fake::new(Scripted::turns(vec![vec![say("m1", "First."), turn()]]).gated(gate.clone()));
    let room = room("side-restart-keeps", agents.clone());
    let id = room.start_side("ada", "Task").await.unwrap().side_id;
    until("the turn is running", || agents.prompts().len() == 1).await;
    room.prompt_side(&id, "And another thing", None)
        .await
        .unwrap();

    let stopped = room.stop_for_restart(Duration::ZERO).await;
    let kept = kept_for_next_start(&room);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(
        kept[0]["text"]
            .as_str()
            .unwrap()
            .contains("And another thing"),
        "{kept:?}"
    );
    assert_eq!(kept[0]["thread"], id.as_str());
    let root = room.log.root().to_path_buf();
    drop(room);

    let next_agents = Fake::new(Scripted::new(vec![say("m2", "Done."), turn()]));
    let next = reopened(root.clone(), next_agents.clone());
    until("the kept line is heard in its thread", || {
        next_agents
            .prompts()
            .iter()
            .any(|prompt| prompt.contains("And another thing"))
    })
    .await;
    until("pending.json is spent", || {
        !root.join(crate::session::stopping::PENDING_FILE).exists()
    })
    .await;
    settled(&next, &id).await;
    assert_eq!(
        next_agents.prompts().len(),
        1,
        "{:?}",
        next_agents.prompts()
    );
    assert!(
        !next_agents.prompts()[0].contains("Task"),
        "the cut line is not run again"
    );
    let said: Vec<Value> = side_stream(&next, &id)
        .into_iter()
        .filter(|event| event["kind"] == "user" && event["text"] == "And another thing")
        .collect();
    assert_eq!(said.len(), 1, "written once: {said:?}");
    drop(stopped);
}

/// A line the agent took into the turn a restart cuts, and never used, is
/// kept for the next start rather than dropped with the cut.
#[tokio::test]
async fn a_line_steered_into_a_thread_turn_the_restart_cuts_is_kept() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![vec![say("m1", "First."), turn()]])
            .gated(gate.clone())
            .steerable(),
    );
    let room = room("side-restart-steered", agents.clone());
    let id = room.start_side("ada", "Task").await.unwrap().side_id;
    until("the turn is running", || agents.prompts().len() == 1).await;
    room.prompt_side(&id, "Use the other file", None)
        .await
        .unwrap();
    assert_eq!(
        agents.steered(),
        [format!("Use the other file\n\n{MID_TURN}")]
    );

    let stopped = room.stop_for_restart(Duration::ZERO).await;
    let kept = kept_for_next_start(&room);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(
        kept[0]["text"]
            .as_str()
            .unwrap()
            .contains("Use the other file"),
        "{kept:?}"
    );
    assert_eq!(kept[0]["thread"], id.as_str());
    drop(stopped);
}

/// A call thread's slot is held by the call whose turn runs: another call's
/// agent is not started beside it. Live calls no longer take a slot at all:
/// their work goes to the main conversation (ADR 0008, amended 2026-12-07),
/// so what this pinned for live work (queued behind another call) is gone.
#[tokio::test]
async fn a_second_call_is_not_prepared_while_the_first_holds_the_slot() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(Scripted::new(vec![turn()]).gated(gate.clone()));
    let room = room("live-call-slot", agents.clone());
    let holder = ThreadId::call("holder");
    let next = ThreadId::call("next");
    for thread in [&holder, &next] {
        room.call_began(thread, "ada", now_ms());
    }
    room.prompt_call_work("ada", &holder, "Finish the first task")
        .await
        .unwrap();
    heard(&agents, 1).await;
    let refused = room.prepare_call("ada", &next).await.unwrap_err();
    assert!(refused.contains("holder"), "{refused}");
    gate.add_permits(1);
    settled(&room, &holder.key).await;
}

/// M3 (Shield, slice 2): a stop said on a call reaches only the helpers a
/// call started. A thread the person opened at the desk and one a colleague
/// handed over are not stopped by "all", and naming one by id is refused; a
/// piece of an id shorter than the front is given names nothing.
#[tokio::test]
async fn a_stop_from_a_call_reaches_only_the_helpers_a_call_started() {
    use hotline_voice::call_room::StopWhat;
    let agents = Fake::new(Scripted::new(vec![say("m1", "On it."), turn()]));
    let room = room("stop-from-call", agents);
    let desk = room.start_side("ada", "Paint the shed").await.unwrap();
    let (colleague, launch) = room
        .bring_up(
            "ada",
            Start {
                thread: ThreadId::side(new_id()),
                title: "Wire the gateway".to_string(),
                started: now_ms(),
                opener: Some(Opener {
                    persona_id: "mack".to_string(),
                    name: "Mack".to_string(),
                }),
                fresh: true,
                saved: None,
                handoff: None,
                asked: None,
                opened_with: None,
            },
        )
        .unwrap();
    room.launch(launch);
    let helper = room
        .start_helper("ada", "Boat count", "Count the boats.")
        .await
        .unwrap();
    let helper_side = room
        .sides
        .of("ada")
        .into_iter()
        .find(|side| side.id.starts_with(&helper.id))
        .unwrap();
    // Each is idle between turns with a background command still out, so
    // each is running work.
    for side in [&desk.side_id, &colleague.id, &helper_side.id] {
        settled(&room, side).await;
        room.sides
            .get(side)
            .unwrap()
            .helpers_running(vec!["tail -f log".into()]);
    }
    assert_eq!(room.running_work("ada").helpers.len(), 3);

    let short = StopWhat::Helper(helper.id[..4].to_string());
    assert_eq!(
        room.stop_from_call("ada", &short).unwrap(),
        Vec::<String>::new()
    );
    for other in [&desk.side_id, &colleague.id] {
        let refused = room
            .stop_from_call("ada", &StopWhat::Helper(other.clone()))
            .unwrap_err();
        assert!(refused.contains("not started from a call"), "{refused}");
    }
    assert_eq!(
        room.stop_from_call("ada", &StopWhat::All).unwrap(),
        ["Boat count"]
    );
    assert!(matches!(*lock(&helper_side.cut), Some(Cut::Stop)));
    for other in [&desk.side_id, &colleague.id] {
        let side = room.sides.get(other).unwrap();
        assert!(lock(&side.cut).is_none(), "{other} is not stopped");
        assert!(!side.is_ending());
    }
}
