//! Chapters: where one working context ends and the next begins.

use super::*;

/// Nothing said is outside a chapter, and a chapter that is still open is the
/// chapter a restarted session rejoins.
#[tokio::test]
async fn a_session_opens_a_chapter_and_a_restart_within_it_opens_no_second_one() {
    let room = room("chapter-open", Fake::new(Scripted::new(Vec::new())));
    room.start("ada").await.unwrap();

    let opened = markers(&room, "ada");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["backendId"], "hotline");
    assert_eq!(
        opened[0].get("endedAt"),
        None,
        "a fresh marker is the open one"
    );
    assert_eq!(
        opened[0].get("sessionId"),
        None,
        "Hotline Agent has no checkpoint"
    );

    room.stop("ada").unwrap();
    room.start("ada").await.unwrap();
    assert_eq!(markers(&room, "ada"), opened);
}

/// An idle teammate has no driver to rebuild; the next start reads the new
/// state anyway.
#[tokio::test]
async fn reattach_on_an_idle_teammate_does_nothing() {
    let agents = Fake::new(Scripted::new(Vec::new()));
    let room = room("reattach-idle", agents.clone());
    room.reattach("ada").await.unwrap();
    assert!(
        lock(&agents.preambles).is_empty(),
        "an idle teammate built a driver"
    );
    assert_eq!(room.info("ada").state, SessionState::Idle);
}

/// Between turns the old driver is cancelled, a new one is built, and the
/// open chapter is the one the new session joins.
#[tokio::test]
async fn reattach_on_a_ready_session_swaps_the_driver_and_keeps_the_chapter() {
    let driver = Scripted::new(Vec::new());
    *lock(&driver.session_id) = Some("s-1".to_string());
    let agents = Fake::new(driver);
    let cancels = agents.driver.cancels.clone();
    let session_id = agents.driver.session_id.clone();
    let room = room("reattach-ready", agents.clone());
    room.start("ada").await.unwrap();
    let opened = markers(&room, "ada");
    assert_eq!(room.info("ada").session_id.as_deref(), Some("s-1"));
    assert_eq!(lock(&agents.preambles).len(), 1);

    // The next start reports a different id, as a new child would.
    *lock(&session_id) = Some("s-2".to_string());
    room.reattach("ada").await.unwrap();

    assert!(*lock(&cancels) > 0, "the old driver saw cancel");
    assert_eq!(lock(&agents.preambles).len(), 2, "a new driver was built");
    assert_eq!(room.info("ada").session_id.as_deref(), Some("s-2"));
    assert_eq!(markers(&room, "ada"), opened, "the chapter stayed open");
}

/// A failed policy write leaves its generation closed. Its retained record
/// must neither claim to be ready nor silently accept work under old grants.
#[tokio::test]
async fn an_unfinished_policy_update_refuses_work_until_reattached() {
    let agents = Fake::new(Scripted::new(Vec::new()));
    let room = room("unfinished-policy", agents.clone());
    room.start("ada").await.unwrap();
    room.invalidate("ada").unwrap();

    assert_eq!(room.info("ada").state, SessionState::Stopped);
    assert!(room.start("ada").await.is_err());
    assert!(
        room.prompt("ada", "must not run", None, None)
            .await
            .is_err()
    );
    assert_eq!(lock(&agents.preambles).len(), 1);

    room.reattach("ada").await.unwrap();
    assert_eq!(room.info("ada").state, SessionState::Ready);
    assert_eq!(lock(&agents.preambles).len(), 2);
}

/// Stop also covers a replacement between detaching its predecessor and
/// entering the driver's startup future. A later explicit start still works.
#[tokio::test]
async fn stop_revokes_a_replacement_before_its_startup_begins() {
    let agents = Fake::new(Scripted::new(Vec::new()));
    let room = room("stop-replacement", agents.clone());
    room.start("ada").await.unwrap();
    let replacement = room.stop_with_capability("ada");
    room.stop("ada").unwrap();

    assert!(room.start_now("ada", replacement, false).await.is_err());
    assert_eq!(lock(&agents.preambles).len(), 1);
    room.start("ada").await.unwrap();
    assert_eq!(lock(&agents.preambles).len(), 2);
}

/// A routine stop during the wire's invalidate-to-append window keeps the
/// epoch quarantined. A start cannot revive a session with the old policy;
/// reattach is the operation that activates the replacement generation.
#[tokio::test]
async fn stop_during_policy_quarantine_cannot_revive_the_old_generation() {
    let agents = Fake::new(Scripted::new(Vec::new()));
    let room = room("stop-quarantine", agents.clone());
    room.start("ada").await.unwrap();
    let old = lock(&room.sessions).get("ada").cloned().unwrap();

    room.invalidate("ada").unwrap();
    room.stop("ada").unwrap();
    assert!(!old.capability.is_current(), "the old lease was revived");
    assert!(
        room.start("ada").await.is_err(),
        "start reopened an epoch still waiting for the policy append"
    );

    room.reattach("ada").await.unwrap();
    room.start("ada").await.unwrap();
    assert_eq!(lock(&agents.preambles).len(), 2);
}

/// A policy change revokes the turn in flight and drops lines queued behind
/// it. The replacement session is built immediately, so a line already
/// handed to the old session cannot run with its former tools.
#[tokio::test]
async fn reattach_during_a_turn_cancels_the_old_queue_before_rebuilding() {
    let gate = Arc::new(Semaphore::new(0));
    let mut driver = Scripted::turns(vec![
        vec![Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        }],
        vec![Update::Turn {
            stop_reason: "end_turn".to_string(),
            usage: None,
        }],
    ]);
    driver.gate = Some(gate.clone());
    let agents = Fake::new(driver);
    let prompts = agents.driver.prompts.clone();
    let room = room("reattach-defer", agents.clone());
    room.start("ada").await.unwrap();

    room.prompt("ada", "first", None, None).await.unwrap();
    until_state(&room, "ada", SessionState::Thinking).await;

    room.prompt("ada", "second", None, None).await.unwrap();

    room.reattach("ada").await.unwrap();
    assert_eq!(
        lock(&agents.preambles).len(),
        2,
        "the replacement was built without waiting for the old turn"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        *lock(&prompts),
        ["first"],
        "the queued line never reached the replacement driver"
    );
}

/// The gate: a chapter that closed took the agent's context with it, so the
/// next message reaches a session that has never seen it.
#[tokio::test]
async fn a_prompt_after_an_asked_close_starts_a_fresh_session_in_a_new_chapter() {
    let agents = Fake::answering(
        Scripted::turns(vec![
            saying("one", "It jammed."),
            saying("two", "All clear."),
        ]),
        note_json("Crane jam"),
    );
    let room = room("chapter-rotate", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "did it jam?", None, None).await.unwrap();
    settled(&room, "ada", 3).await;

    let closed = room
        .start_fresh_chapter("ada", ChapterClose::User)
        .await
        .unwrap();
    assert_eq!(closed.title.as_deref(), Some("Crane jam"));
    assert_eq!(closed.messages, 2);

    room.prompt("ada", "and now?", None, None).await.unwrap();
    settled(&room, "ada", 6).await;

    assert_eq!(
        kinds(&tape(&room, "ada")),
        [
            "chapter", "user", "agent", "turn", "chapter", "user", "agent", "turn"
        ],
        "the new marker opens before the line that lands in it"
    );
    let markers = markers(&room, "ada");
    assert_eq!(markers[0]["closedBy"], "user");
    assert_eq!(markers[1].get("endedAt"), None);

    // Two agents were built, and the second was seeded with nothing: the
    // chapter it joined has no conversation in it yet.
    let seeds = lock(&agents.seeds).clone();
    assert_eq!(seeds.len(), 2);
    assert_eq!(seeds[1], Vec::<Said>::new());
}

/// What the agent said on the tape, in order.
fn replies(room: &Room, persona_id: &str) -> Vec<String> {
    tape(room, persona_id)
        .into_iter()
        .filter(|event| event["kind"] == "agent")
        .map(|event| event["text"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// A chapter closed while its turn is still answering, by the agent's
/// `new_chapter` or the person's button, is left to that turn: a line said
/// meanwhile neither cuts it nor joins it, and is answered after it by the
/// session the next chapter opens.
#[tokio::test]
async fn a_line_said_while_the_turn_that_asked_for_a_fresh_chapter_runs_is_heard_after_it() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::answering(
        Scripted::turns(vec![
            saying("one", "Wrapped up."),
            saying("two", "Fresh start."),
        ])
        .gated(gate.clone()),
        note_json("Crane jam"),
    );
    let room = room("chapter-close-mid-turn", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "wrap this up", None, None)
        .await
        .unwrap();
    until_state(&room, "ada", SessionState::Thinking).await;

    room.start_fresh_chapter("ada", ChapterClose::Agent)
        .await
        .unwrap();
    room.prompt("ada", "and now?", None, None).await.unwrap();
    assert_eq!(
        agents.cancel_count(),
        0,
        "the line said after the close cut the turn that was still answering"
    );

    gate.add_permits(64);
    settled(&room, "ada", 6).await;
    until_state(&room, "ada", SessionState::Ready).await;
    assert_eq!(replies(&room, "ada"), ["Wrapped up.", "Fresh start."]);
    assert_eq!(agents.prompts(), ["wrap this up", "and now?"]);
    assert_eq!(
        kinds(&tape(&room, "ada")),
        [
            "chapter", "user", "user", "agent", "turn", "chapter", "agent", "turn"
        ],
        "the turn ends in its own chapter and the line is answered in the next"
    );
    let seeds = lock(&agents.seeds).clone();
    assert_eq!(seeds.len(), 2, "the line went to a fresh session");
    assert_eq!(seeds[1], Vec::<Said>::new());
}

/// What was queued behind that turn before the close is its chapter's and is
/// answered there; the lines said after the close follow into the next
/// chapter, in the order they were said.
#[tokio::test]
async fn two_lines_said_after_a_close_mid_turn_are_answered_in_order_after_what_was_queued_before_it()
 {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::answering(
        Scripted::turns(vec![
            saying("one", "Wrapped up."),
            saying("two", "Noted."),
            saying("three", "Fresh start."),
            saying("four", "Then that."),
        ])
        .gated(gate.clone()),
        note_json("Crane jam"),
    );
    let room = room("chapter-close-mid-turn-order", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "wrap this up", None, None)
        .await
        .unwrap();
    until_state(&room, "ada", SessionState::Thinking).await;
    room.prompt("ada", "one more thing", None, None)
        .await
        .unwrap();
    let old = lock(&room.sessions).get("ada").cloned().unwrap();

    room.start_fresh_chapter("ada", ChapterClose::Agent)
        .await
        .unwrap();
    room.prompt("ada", "and now?", None, None).await.unwrap();
    room.prompt("ada", "then this", None, None).await.unwrap();
    assert_eq!(
        lock(&old.turns).waiting.len(),
        1,
        "the line queued behind the running turn was dropped"
    );
    assert_eq!(
        agents.cancel_count(),
        0,
        "the lines said after the close cut the turn that was still answering"
    );

    gate.add_permits(256);
    settled(&room, "ada", 12).await;
    until_state(&room, "ada", SessionState::Ready).await;
    assert_eq!(
        replies(&room, "ada"),
        ["Wrapped up.", "Noted.", "Fresh start.", "Then that."]
    );
    assert_eq!(
        agents.prompts(),
        ["wrap this up", "one more thing", "and now?", "then this"]
    );
    assert_eq!(
        kinds(&tape(&room, "ada")),
        [
            "chapter", "user", "user", "user", "user", "agent", "turn", "agent", "turn", "chapter",
            "agent", "turn", "agent", "turn"
        ],
        "the queued line is answered in the closed chapter, the later two in the next"
    );
    assert_eq!(lock(&agents.seeds).len(), 2, "one swap, after the queue");
}

/// A close made between turns is swapped at the next line at once, as it
/// always was: the fresh session is up and its marker written before that
/// line goes down, with no turn to wait for.
#[tokio::test]
async fn a_line_after_a_close_made_between_turns_reaches_a_fresh_session_at_once() {
    let agents = Fake::answering(
        Scripted::turns(vec![
            saying("one", "It jammed."),
            saying("two", "All clear."),
        ]),
        note_json("Crane jam"),
    );
    let room = room("chapter-close-idle", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "did it jam?", None, None).await.unwrap();
    settled(&room, "ada", 3).await;
    until_state(&room, "ada", SessionState::Ready).await;
    room.start_fresh_chapter("ada", ChapterClose::User)
        .await
        .unwrap();
    let old = lock(&room.sessions).get("ada").cloned().unwrap();

    room.prompt("ada", "and now?", None, None).await.unwrap();
    assert!(
        !room.current_session(&old),
        "the line did not replace the idle session as it was said"
    );
    assert_eq!(lock(&agents.seeds).len(), 2);
    settled(&room, "ada", 6).await;
    assert_eq!(
        kinds(&tape(&room, "ada")),
        [
            "chapter", "user", "agent", "turn", "chapter", "user", "agent", "turn"
        ]
    );
}

/// Ada's tape as a person coming back to the crane finds it: "Crane jam",
/// closed, and an open chapter after it with nothing said in it yet.
fn back_to_the_crane(name: &str, agents: Arc<Fake>) -> Arc<Room> {
    let log = scratch(name);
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
        ],
    );
    Room::with_agents(log, Arc::new(DeskKeys), agents)
}

/// `resume_chapter` is the agent's, called inside the turn the person's
/// message began. That turn is not cut by the swap it asks for: it ends as
/// the agent ends it, and then the reopened chapter's session takes over and
/// answers what the person said.
#[tokio::test]
async fn resume_called_from_inside_a_turn_lets_that_turn_end_and_the_reopened_chapter_answers() {
    let gate = Arc::new(Semaphore::new(0));
    let starts = Arc::new(Semaphore::new(1));
    let agents = Fake::new(
        Scripted::turns(vec![
            saying("one", "Reopening."),
            saying("two", "The crane moves."),
        ])
        .gated(gate.clone())
        .slow_to_start(starts.clone()),
    );
    let room = back_to_the_crane("resume-mid-turn", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "back to the crane", None, None)
        .await
        .unwrap();
    until_state(&room, "ada", SessionState::Thinking).await;

    // As the agent calls it: an MCP request's token and Hotline Agent's stop
    // both drop the call once the turn's own driver is stopped.
    let tools = TeammateTools::new(&room, "ada");
    let arguments = json!({});
    let before = agents.cancel_count();
    let answered = tokio::select! {
        biased;
        () = until("the calling turn's driver is stopped", || agents.cancel_count() > before) => None,
        answered = tools.call("resume_chapter", &arguments) => Some(answered),
    };
    let answered = answered
        .expect("the resume stopped the turn that called it, and was dropped with that turn")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&answered).unwrap()["title"],
        "Crane jam"
    );

    gate.add_permits(64);
    starts.add_permits(1);
    settled(&room, "ada", 7).await;
    until_state(&room, "ada", SessionState::Ready).await;
    assert_eq!(
        replies(&room, "ada"),
        ["It jammed.", "Reopening.", "The crane moves."],
        "the calling turn ends, then the reopened chapter answers"
    );
    let prompts = agents.prompts();
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(
        prompts[1].contains("back to the crane"),
        "the reopened context is told what the person said: {}",
        prompts[1]
    );
    let markers = markers(&room, "ada");
    assert_eq!(markers.len(), 3);
    assert_eq!(markers[1]["title"], "Back to: Crane jam");
    assert_eq!(markers[2]["resumedFrom"], "c1");
    assert_eq!(markers[2].get("endedAt"), None);
    assert_eq!(
        kinds(&tape(&room, "ada")),
        [
            "chapter", "user", "agent", "chapter", "user", "agent", "turn", "chapter", "agent",
            "turn"
        ],
        "the calling turn's reply stays in the chapter it closed"
    );
    let seeds = lock(&agents.seeds).clone();
    assert_eq!(seeds.len(), 2);
    assert_eq!(
        words(seeds[1].clone()),
        vec![
            Said::User("did the crane jam?".to_string()),
            Said::Agent("It jammed.".to_string()),
        ]
    );
}

/// A line queued behind the turn that resumes is not lost to the resume: the
/// reopened context is told in its nudge what was said before, and hears the
/// queued line as a line of its own after it.
#[tokio::test]
async fn a_resume_from_inside_a_turn_keeps_the_line_queued_behind_it_for_the_reopened_chapter() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![
            saying("one", "Reopening."),
            saying("two", "The crane moves."),
            saying("three", "The logs are clean."),
        ])
        .gated(gate.clone()),
    );
    let room = back_to_the_crane("resume-mid-turn-queue", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "back to the crane", None, None)
        .await
        .unwrap();
    until_state(&room, "ada", SessionState::Thinking).await;
    room.prompt("ada", "and check the logs", None, None)
        .await
        .unwrap();

    TeammateTools::new(&room, "ada")
        .call("resume_chapter", &json!({}))
        .await
        .unwrap();
    gate.add_permits(256);
    until(
        "the reopened chapter has answered and the teammate is idle",
        || {
            replies(&room, "ada")
                .iter()
                .any(|reply| reply == "The crane moves.")
                && room.info("ada").state == SessionState::Ready
        },
    )
    .await;
    let prompts = agents.prompts();
    assert_eq!(
        prompts.len(),
        3,
        "the line queued behind the turn that resumed was dropped: {prompts:?}"
    );
    assert!(
        prompts[1].contains("back to the crane") && !prompts[1].contains("and check the logs"),
        "the nudge carries what was said before and not the line answered on its own: {}",
        prompts[1]
    );
    assert_eq!(prompts[2], "and check the logs");
    assert_eq!(
        replies(&room, "ada"),
        [
            "It jammed.",
            "Reopening.",
            "The crane moves.",
            "The logs are clean."
        ]
    );
}

/// Whether the teammate's checkpoint names this session.
fn checkpointed(room: &Room, persona_id: &str, session_id: &str) -> bool {
    room::roster(&room.log)
        .into_iter()
        .filter(|persona| persona.id == persona_id)
        .flat_map(|persona| persona.session_checkpoints)
        .any(|checkpoint| checkpoint.session_id == session_id)
}

/// A resume asked for inside a turn is written when its swap is made: lost
/// before then to a Stop of the teammate, it leaves nothing on the tape, and
/// the chapter it went back to can be reopened again.
#[tokio::test]
async fn a_resume_lost_to_a_stop_leaves_no_trace_and_the_chapter_can_be_resumed_again() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![
            saying("one", "Reopening."),
            saying("two", "The crane moves."),
        ])
        .gated(gate.clone()),
    );
    let room = back_to_the_crane("resume-lost", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "back to the crane", None, None)
        .await
        .unwrap();
    until_state(&room, "ada", SessionState::Thinking).await;
    TeammateTools::new(&room, "ada")
        .call("resume_chapter", &json!({}))
        .await
        .unwrap();
    room.stop("ada").unwrap();
    gate.add_permits(64);

    let lost = markers(&room, "ada");
    assert_eq!(
        lost.len(),
        2,
        "a resume lost to a Stop left its marks on the tape: {lost:?}"
    );
    assert_eq!(
        lost[1].get("endedAt"),
        None,
        "a resume lost to a Stop closed the chapter it left: {lost:?}"
    );
    assert!(!checkpointed(&room, "ada", "s-old"));

    room.start("ada").await.unwrap();
    TeammateTools::new(&room, "ada")
        .call("resume_chapter", &json!({}))
        .await
        .expect("the chapter the lost resume went back to can be reopened");
    let markers = markers(&room, "ada");
    assert_eq!(markers.len(), 3);
    assert_eq!(markers[1]["title"], "Back to: Crane jam");
    assert_eq!(markers[2]["resumedFrom"], "c1");
}

/// The close, the checkpoint pointed back and the reopened marker are one
/// step, made as the calling turn ends, in that order, each once.
#[tokio::test]
async fn a_resume_writes_its_close_checkpoint_and_reopened_marker_in_order_once_its_turn_ends() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![
            saying("one", "Reopening."),
            saying("two", "The crane moves."),
        ])
        .gated(gate.clone()),
    );
    let room = back_to_the_crane("resume-in-order", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "back to the crane", None, None)
        .await
        .unwrap();
    until_state(&room, "ada", SessionState::Thinking).await;
    TeammateTools::new(&room, "ada")
        .call("resume_chapter", &json!({}))
        .await
        .unwrap();
    let asked = markers(&room, "ada");
    assert_eq!(
        asked[1].get("endedAt"),
        None,
        "the chapter was closed while the turn that asked was still answering: {asked:?}"
    );

    // The checkpoint is written under the policy lock: held, it pins the order.
    let policy = room.policy_update_lock();
    let held = policy.lock().await;
    gate.add_permits(64);
    until("the close is written", || {
        markers(&room, "ada")[1].get("endedAt").is_some()
    })
    .await;
    assert_eq!(
        markers(&room, "ada").len(),
        2,
        "the reopened marker came before the checkpoint"
    );
    assert!(!checkpointed(&room, "ada", "s-old"));
    drop(held);
    until_state(&room, "ada", SessionState::Ready).await;
    until("the reopened chapter answers", || {
        replies(&room, "ada")
            .iter()
            .any(|reply| reply == "The crane moves.")
    })
    .await;

    assert!(checkpointed(&room, "ada", "s-old"));
    let markers = markers(&room, "ada");
    assert_eq!(markers.len(), 3, "{markers:?}");
    assert_eq!(markers[1]["title"], "Back to: Crane jam");
    assert_eq!(markers[1]["closedBy"], "resume");
    assert_eq!(markers[2]["resumedFrom"], "c1");
}

/// The swap a session was owed is that session's: a Stop of the teammate
/// landing after the owed swap looked and before it swapped leaves the
/// teammate stopped, never started again by itself in a new chapter.
#[tokio::test]
async fn an_owed_swap_after_the_teammate_was_stopped_starts_nothing() {
    let agents = Fake::new(Scripted::new(saying("one", "Done.")));
    let room = room("owed-swap-stopped", agents.clone());
    room.start("ada").await.unwrap();
    room.start_fresh_chapter("ada", ChapterClose::Agent)
        .await
        .unwrap();
    let session = lock(&room.sessions).get("ada").cloned().unwrap();
    *lock(&session.next_chapter) = Some(NextChapter::default());
    let (reached, release) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
    *lock(&room.owed_swap_hold) = Some((reached.clone(), release.clone()));

    room.next_chapter_when_idle(&session);
    reached.acquire().await.unwrap().forget();
    room.stop("ada").unwrap();
    release.add_permits(1);
    // The swap holds the start gate until it is done.
    drop(room.start_gate("ada").lock().await);

    assert!(
        !lock(&room.sessions).contains_key("ada"),
        "the owed swap started the teammate the person had stopped"
    );
    assert_eq!(lock(&agents.preambles).len(), 1);
    assert_eq!(room.info("ada").state, SessionState::Stopped);
}

/// A session whose authority was revoked while its turn finishes is owed
/// nothing: a line that reaches the chapter's swap then is refused, as a
/// start on it would be, rather than left waiting on it unanswered.
#[tokio::test]
async fn a_swap_owed_to_a_revoked_session_is_refused_not_kept() {
    let agents = Fake::new(Scripted::new(saying("one", "Done.")));
    let room = room("owed-swap-revoked", agents.clone());
    room.start("ada").await.unwrap();
    room.start_fresh_chapter("ada", ChapterClose::Agent)
        .await
        .unwrap();
    let session = lock(&room.sessions).get("ada").cloned().unwrap();
    lock(&session.turns).running = true;
    room.invalidate("ada").unwrap();

    let gate = room.start_gate("ada");
    let _held = gate.lock().await;
    let swapped = room.swap_chapter("ada", NextChapter::default()).await;
    assert!(
        swapped.is_err(),
        "a line was kept for a revoked session's next chapter"
    );
    assert!(lock(&session.next_chapter).is_none());
}

/// A full context inside a turn is the driver's to carry on from: the
/// chapter the person is in stays open, with no note written and no new
/// marker, and the driver continues without a wake of its own (BRO-150).
#[tokio::test]
async fn a_full_context_mid_turn_keeps_the_chapter_open() {
    let (boundary, handed) = crate::driver::ChapterBoundary::new();
    let mut turn = vec![Update::Chapter { boundary }];
    turn.extend(saying("one", "Still on it."));
    let agents = Fake::answering(Scripted::turns(vec![turn]), note_json("Crane jam"));
    let room = room("chapter-full-context", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "keep going", None, None).await.unwrap();
    settled(&room, "ada", 3).await;

    assert_eq!(handed.await.unwrap(), None);
    assert_eq!(
        kinds(&tape(&room, "ada")),
        ["chapter", "user", "agent", "turn"]
    );
    let markers = markers(&room, "ada");
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].get("endedAt"), None);
    assert_eq!(markers[0].get("closedBy"), None);
}

/// What the fresh context is told about the conversation it is joining.
#[tokio::test]
async fn the_wake_block_carries_the_previous_chapters_note() {
    let agents = Fake::answering(
        Scripted::turns(vec![
            saying("one", "It jammed."),
            saying("two", "All clear."),
        ]),
        note_json("Crane jam"),
    );
    let room = room("chapter-wake", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "did it jam?", None, None).await.unwrap();
    settled(&room, "ada", 3).await;
    room.start_fresh_chapter("ada", ChapterClose::User)
        .await
        .unwrap();
    room.prompt("ada", "and now?", None, None).await.unwrap();
    settled(&room, "ada", 6).await;

    let woken = lock(&agents.preambles)[1].clone();
    assert!(woken.contains("You are Ada."), "{woken}");
    assert!(woken.contains("fresh working context"), "{woken}");
    assert!(
        woken.contains(r#"The previous chapter, "Crane jam", ended"#),
        "{woken}"
    );
    assert!(woken.contains("Goal: Get the crane moving"), "{woken}");
    assert!(woken.contains("Open loops:\n- oil the winch"), "{woken}");
    assert!(
        woken.contains(r#"{"speaker":"user","text":"did it jam?"}"#),
        "{woken}"
    );
    // The wake block is the moment's, not the teammate's: the briefing's
    // standing part is the one the first chapter's agent was told.
    let standings = lock(&agents.standings).clone();
    assert!(
        !standings[1].contains("fresh working context"),
        "{}",
        standings[1]
    );
    assert!(standings[1].contains("You are Ada."), "{}", standings[1]);
    assert_eq!(standings[0], standings[1]);
    assert_eq!(standings[0], lock(&agents.preambles)[0]);
}

/// The DM's row of the room's one sweep is its chapters.
#[tokio::test]
async fn the_rooms_sweep_closes_a_stale_chapter_as_the_dms_idle_row() {
    let log = scratch("chapter-room-sweep");
    enrol(&log, &persona("ada"));
    let stale = now_ms() - 10 * 3_600_000;
    write_tape(
        &log,
        "ada",
        &[
            json!({"kind": "chapter", "id": "c-ada", "ts": stale, "backendId": "hotline"}),
            spoken("user", "u1", stale + 1_000, "did the crane jam?"),
            spoken("agent", "a1", stale + 2_000, "It jammed."),
        ],
    );
    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::answering(Scripted::new(Vec::new()), note_json("Crane jam")),
    );

    room.sweep(now_ms(), &mut HashMap::new()).await;

    assert_eq!(markers(&room, "ada")[0]["closedBy"], "idle");
}

/// The idle clock: a chapter nobody has said anything in for longer than the
/// room allows closes itself, and one that is still warm is left alone.
#[tokio::test]
async fn the_idle_sweep_closes_a_stale_chapter_and_leaves_a_fresh_one() {
    let log = scratch("chapter-sweep");
    enrol(&log, &persona("ada"));
    enrol(&log, &persona("bob"));
    let stale = now_ms() - 10 * 3_600_000;
    write_tape(
        &log,
        "ada",
        &[
            json!({"kind": "chapter", "id": "c-ada", "ts": stale, "backendId": "hotline"}),
            spoken("user", "u1", stale + 1_000, "did the crane jam?"),
            spoken("agent", "a1", stale + 2_000, "It jammed."),
        ],
    );
    write_tape(
        &log,
        "bob",
        &[
            json!({"kind": "chapter", "id": "c-bob", "ts": now_ms() - 60_000, "backendId": "hotline"}),
            spoken("user", "u2", now_ms() - 30_000, "morning"),
        ],
    );
    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::answering(Scripted::new(Vec::new()), note_json("Crane jam")),
    );

    room.sweep_chapters(&mut HashMap::new()).await;

    let closed = &markers(&room, "ada")[0];
    assert_eq!(
        closed["endedAt"],
        stale + 2_000,
        "the chapter ended when the conversation stopped, not when the sweep noticed"
    );
    assert_eq!(closed["title"], "Crane jam");
    assert_eq!(
        closed["note"],
        "Goal: Get the crane moving\nOutcome: It moved.\nOpen loops:\n- oil the winch\nFiles: crane.log"
    );
    assert_eq!(closed["status"], "in-progress");
    assert_eq!(closed["tags"], json!(["crane", "harbour"]));
    assert_eq!(closed["closedBy"], "idle");

    assert_eq!(
        markers(&room, "bob")[0].get("endedAt"),
        None,
        "a chapter that heard something a minute ago is not stale"
    );
}

/// Ada's chapter, last spoken in ten hours ago: past the room's eight.
fn quiet_room(name: &str, agents: Arc<Fake>) -> (Arc<Room>, i64) {
    let log = scratch(name);
    enrol(&log, &persona("ada"));
    let stale = now_ms() - 10 * 3_600_000;
    write_tape(
        &log,
        "ada",
        &[
            json!({"kind": "chapter", "id": "c-ada", "ts": stale, "backendId": "hotline"}),
            spoken("user", "u1", stale + 1_000, "did the crane jam?"),
            spoken("agent", "a1", stale + 2_000, "It jammed."),
        ],
    );
    let room = Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        agents,
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    (room, stale)
}

/// The message that ends a long quiet is the first line of the next chapter:
/// the stale one closes before it is written, ending when the conversation
/// stopped, so the reply is made in the new chapter's context and the divider
/// sits above the message rather than one message later.
#[tokio::test]
async fn a_message_after_the_idle_window_opens_the_next_chapter() {
    let (room, stale) = quiet_room(
        "chapter-arrival",
        Fake::answering(
            Scripted::turns(vec![saying("one", "Welcome back.")]),
            note_json("Crane jam"),
        ),
    );
    room.start("ada").await.unwrap();
    room.prompt("ada", "back again", None, None).await.unwrap();
    settled(&room, "ada", 4).await;

    let events = tape(&room, "ada");
    assert_eq!(
        kinds(&events)[..6],
        ["chapter", "user", "agent", "chapter", "user", "agent"]
    );
    assert_eq!(events[0]["closedBy"], "idle");
    assert_eq!(
        events[0]["endedAt"],
        stale + 2_000,
        "the old chapter ended when the conversation stopped"
    );
    assert_eq!(events[3].get("endedAt"), None, "the new chapter is open");
    assert_eq!(events[4]["text"], "back again");
    assert_eq!(events[5]["text"], "Welcome back.");
}

/// A card a helper waits on keeps the chapter open past the quiet: closing it
/// would stop the agent and take the question with it. The message goes into
/// the open chapter and the card still takes its answer.
#[tokio::test]
async fn a_message_after_the_idle_window_leaves_the_chapter_a_card_waits_in() {
    let agents = Fake::answering(
        Scripted::turns(vec![saying("one", "Still at it.")]),
        note_json("Crane jam"),
    );
    agents.awaiting("h1");
    let (room, _) = quiet_room("chapter-asking", agents.clone());
    room.start("ada").await.unwrap();
    room.sweep_chapters(&mut HashMap::new()).await;
    room.prompt("ada", "anything yet?", None, None)
        .await
        .unwrap();
    until("the reply is in", || {
        tape(&room, "ada")
            .iter()
            .any(|event| event["text"] == "Still at it.")
    })
    .await;

    let events = tape(&room, "ada");
    let chapters: Vec<_> = events
        .iter()
        .filter(|event| event["kind"] == "chapter")
        .collect();
    assert_eq!(chapters.len(), 1, "{events:?}");
    assert_eq!(chapters[0].get("endedAt"), None, "the chapter is open");
    assert_eq!(agents.waiting(), ["h1"], "the question is still up");
}

/// A message being written holds the start gate, and the sweep leaves that
/// teammate to it: the message closes the chapter itself if it must, and
/// the sweep never writes a close over a line said while its note was out.
#[tokio::test]
async fn the_idle_sweep_leaves_a_chapter_to_a_message_being_written() {
    let (room, _) = quiet_room(
        "chapter-sweep-gate",
        Fake::answering(Scripted::new(Vec::new()), note_json("Crane jam")),
    );
    let gate = room.start_gate("ada");
    let held = gate.lock().await;
    room.sweep_chapters(&mut HashMap::new()).await;
    assert_eq!(markers(&room, "ada")[0].get("endedAt"), None);

    drop(held);
    room.sweep_chapters(&mut HashMap::new()).await;
    assert_eq!(markers(&room, "ada")[0]["closedBy"], "idle");
}

/// Ada and Bob, each with a chapter last spoken in ten hours ago, both
/// running on agents whose start waits for a permit, as a harness coming up.
async fn two_quiet_teammates(name: &str) -> (Arc<Room>, Arc<Semaphore>) {
    let log = scratch(name);
    let stale = now_ms() - 10 * 3_600_000;
    for who in ["ada", "bob"] {
        enrol(&log, &persona(who));
        write_tape(
            &log,
            who,
            &[
                json!({"kind": "chapter", "id": format!("c-{who}"), "ts": stale, "backendId": "hotline"}),
                spoken("user", &format!("u-{who}"), stale + 1_000, "old line"),
                spoken("agent", &format!("a-{who}"), stale + 2_000, "Old answer."),
            ],
        );
    }
    let starts = Arc::new(Semaphore::new(2));
    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(saying("one", "Welcome back.")).slow_to_start(starts.clone())),
    );
    room.start("ada").await.unwrap();
    room.start("bob").await.unwrap();
    (room, starts)
}

/// Waits for both tasks, and then for every start gate and the policy lock
/// to be free: nothing waits on anything else.
async fn both_finish(
    room: &Arc<Room>,
    message: tokio::task::JoinHandle<Result<(), String>>,
    other: tokio::task::JoinHandle<Result<(), String>>,
) {
    let deadline = Duration::from_secs(30);
    tokio::time::timeout(deadline, message)
        .await
        .expect("the message finishes")
        .unwrap()
        .unwrap();
    tokio::time::timeout(deadline, other)
        .await
        .expect("the other side finishes")
        .unwrap()
        .unwrap();
    let held = |who: &str| room.start_gate(who).try_lock().is_err();
    until("every gate and the policy lock are free", || {
        !held("ada") && !held("bob") && room.policy_update_lock().try_lock().is_ok()
    })
    .await;
}

/// A message that ends a long quiet holds its teammate's start gate while
/// closing the chapter takes the policy lock, so an MCP sign-in rebuilding
/// the running main conversations takes no start gate under that lock: the
/// sign-in and the message both finish, each start as slow as a harness
/// coming up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sign_in_and_a_message_closing_a_quiet_chapter_both_finish() {
    let (room, starts) = two_quiet_teammates("chapter-sign-in-quiet").await;
    let signing = tokio::spawn({
        let room = room.clone();
        async move {
            room.signed_in_to_mcp().await;
            Ok(())
        }
    });
    let held = |who: &str| room.start_gate(who).try_lock().is_err();
    until("a rebuild holds a start gate", || {
        held("ada") || held("bob")
    })
    .await;
    let other = if held("ada") { "bob" } else { "ada" };
    let message = tokio::spawn({
        let room = room.clone();
        async move { room.prompt(other, "back again", None, None).await }
    });
    until("the message holds its teammate's gate", || held(other)).await;
    starts.add_permits(10);

    both_finish(&room, message, signing).await;
    assert_eq!(markers(&room, other)[0]["closedBy"], "idle");
}

/// A policy update and a message closing a quiet chapter run at once. The
/// update invalidates under the policy lock, as the wire does, lets it go,
/// and reattaches, which takes the teammate's start gate and then the policy
/// lock again; the message holds the other teammate's start gate while
/// closing its chapter takes that same policy lock. The one order
/// `start_gate -> policy_update_lock` holds on both sides, so neither waits
/// on the other, however slow the harness is to come up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_policy_update_and_a_message_closing_a_quiet_chapter_both_finish() {
    let (room, starts) = two_quiet_teammates("chapter-policy-quiet").await;
    let updating = tokio::spawn({
        let room = room.clone();
        async move {
            {
                let _held = room.policy_update_lock().lock_owned().await;
                room.invalidate("ada").unwrap();
            }
            room.reattach("ada").await
        }
    });
    let message = tokio::spawn({
        let room = room.clone();
        async move { room.prompt("bob", "back again", None, None).await }
    });
    let held = |who: &str| room.start_gate(who).try_lock().is_err();
    until("the reattach holds ada's start gate", || held("ada")).await;
    until("the message holds bob's start gate", || held("bob")).await;
    starts.add_permits(10);

    both_finish(&room, message, updating).await;
    assert_eq!(markers(&room, "bob")[0]["closedBy"], "idle");
}

/// A person who asks for a fresh chapter is not kept waiting on a model: the
/// close is on the tape under the first message's title before the summariser
/// has said anything, and the note supersedes that marker when it lands.
#[tokio::test]
async fn closing_a_chapter_does_not_wait_for_its_note() {
    let agents = Fake::answering(
        Scripted::new(saying("one", "It jammed.")),
        note_json("Crane jam"),
    );
    agents
        .holding
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let room = room("chapter-note-later", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "did the crane jam?", None, None)
        .await
        .unwrap();
    settled(&room, "ada", 3).await;

    let closed = tokio::time::timeout(
        Duration::from_secs(5),
        room.start_fresh_chapter("ada", ChapterClose::User),
    )
    .await
    .expect("the close waited on the note")
    .unwrap();
    assert_eq!(closed.title.as_deref(), Some("did the crane jam?"));
    assert_eq!(closed.note, None);
    assert_eq!(markers(&room, "ada").len(), 1);

    agents.hold_note.notify_waiters();
    for _ in 0..100 {
        if markers(&room, "ada")[0]["title"] == "Crane jam" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let marker = &markers(&room, "ada")[0];
    assert_eq!(marker["title"], "Crane jam");
    assert_eq!(marker["closedBy"], "user");
    assert!(marker["note"].as_str().unwrap().contains("Get the crane"));
    assert_eq!(
        markers(&room, "ada").len(),
        1,
        "the note rewrote the marker"
    );
}

/// A teammate nobody spoke to does not collect empty rules in its drawer.
#[tokio::test]
async fn a_chapter_nobody_spoke_in_closes_without_a_title() {
    let room = room("chapter-empty", Fake::new(Scripted::new(Vec::new())));
    assert!(
        room.start_fresh_chapter("ada", ChapterClose::User)
            .await
            .is_err(),
        "a teammate that never started has no chapter to close"
    );

    room.start("ada").await.unwrap();
    let closed = room
        .start_fresh_chapter("ada", ChapterClose::Agent)
        .await
        .unwrap();

    assert_eq!(closed.title, None);
    assert_eq!(closed.messages, 0);
    let marker = &markers(&room, "ada")[0];
    assert_eq!(marker["closedBy"], "agent");
    assert!(marker["endedAt"].is_i64());
    assert_eq!(marker.get("title"), None);
    assert_eq!(marker.get("status"), None);
}

/// No model, or a model that would not answer: the chapter closes anyway,
/// named after the thing that started it, and the transcript says what is
/// missing rather than leaving the next chapter to start cold in silence.
#[tokio::test]
async fn a_chapter_no_model_would_summarise_closes_titled_from_the_first_message() {
    let agents = Fake::new(Scripted::new(saying("one", "It jammed.")));
    let room = room("chapter-no-note", agents);
    room.start("ada").await.unwrap();
    room.prompt("ada", "did the crane jam?", None, None)
        .await
        .unwrap();
    settled(&room, "ada", 3).await;

    let closed = room
        .start_fresh_chapter("ada", ChapterClose::User)
        .await
        .unwrap();
    assert_eq!(closed.title.as_deref(), Some("did the crane jam?"));
    assert_eq!(closed.note, None);
    assert_eq!(closed.status, Some(ChapterStatus::Done));

    assert!(
        tape(&room, "ada")
            .iter()
            .all(|event| event["kind"] != "notice"),
        "a missing handoff is not the conversation's business"
    );
}

/// The last process's open cards are expired and the tape folded before the
/// room serves anything from it, and the index knows the tape afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn opening_the_room_expires_orphaned_cards_and_indexes_the_tape() {
    let log = scratch("settle");
    let ada = persona("ada");
    enrol(&log, &ada);
    let tape = StreamId::Tape("ada".into());
    log.append(
        &tape,
        &json!({"kind": "user", "id": "u1", "ts": 1, "text": "harbour"}),
    )
    .unwrap();
    log.append(
        &tape,
        &json!({"kind": "permission", "id": "p1", "ts": 2, "requestId": "req", "title": "read a file", "options": []}),
    )
    .unwrap();
    log.append(
        &tape,
        &json!({"kind": "user", "id": "u1", "ts": 1, "text": "harbour again"}),
    )
    .unwrap();

    let _room = Room::new(log.clone(), Arc::new(DeskKeys));

    let events = log.load(&tape);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["decision"], "expired");
    // Compacted: the superseded line is gone from the file itself.
    let lines =
        std::fs::read_to_string(crate::paths::transcript_segment_path(log.root(), "ada", 1))
            .unwrap();
    assert_eq!(lines.lines().count(), 2);
    let found = crate::store::search::search(log.root(), "ada", "harbour", None).unwrap();
    assert_eq!(found["hits"].as_array().unwrap().len(), 1);
}

/// The room stream is folded at startup too: a roster entry rewritten a
/// thousand times is one line afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn opening_the_room_compacts_the_room_stream() {
    let log = scratch("settle-room");
    enrol(&log, &persona("ada"));
    for hours in 1..=20 {
        log.append(
            &StreamId::Room,
            &json!({"kind": "setting", "id": "setting-chapterIdleHours", "ts": hours, "key": "chapterIdleHours", "value": hours}),
        )
        .unwrap();
    }
    let path = crate::paths::room_path(log.root());
    let before = std::fs::read_to_string(&path).unwrap().lines().count();

    let _room = Room::new(log.clone(), Arc::new(DeskKeys));

    let after = std::fs::read_to_string(&path).unwrap().lines().count();
    assert!(after < before, "{after} lines of {before}");
    assert_eq!(log.load(&StreamId::Room).len(), after);
    assert_eq!(crate::room::roster(&log).len(), 1);
}

/// A message that lands on a closed chapter starts its teammate again, and a
/// start refused there (its folder replaced since it last started) is said in
/// the conversation with the refusal's own words, once, as well as handed
/// back: whoever sent it reads why, on whatever they sent it from.
#[cfg(unix)]
#[tokio::test]
async fn a_message_whose_new_chapter_cannot_start_says_why_in_the_conversation() {
    let log = scratch("chapter-refused-start");
    let work = log.root().join("work");
    std::fs::create_dir(&work).unwrap();
    let mut ada = persona("ada");
    ada.reach = None;
    ada.cwd = work.to_string_lossy().into_owned();
    ada.cwd_identity = crate::tools::path_identity(&work);
    enrol(&log, &ada);
    let room = Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        Fake::answering(
            Scripted::turns(vec![saying("one", "Here.")]),
            note_json("Roll call"),
        ),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    room.start("ada").await.unwrap();
    room.prompt("ada", "are you there?", None, None)
        .await
        .unwrap();
    settled(&room, "ada", 3).await;
    room.start_fresh_chapter("ada", ChapterClose::User)
        .await
        .unwrap();
    std::fs::rename(&work, work.with_file_name("work-was")).unwrap();
    std::fs::create_dir(&work).unwrap();
    let refusal = crate::tools::not_the_chosen_folder(&work);

    let refused = room
        .prompt("ada", "still there?", None, None)
        .await
        .unwrap_err();
    assert_eq!(refused, refusal);
    // Sent again, the client starts the teammate first, and is refused there.
    let refused = room.start_for_person("ada").await.unwrap_err();
    assert_eq!(refused, refusal);
    let events = tape(&room, "ada");
    let told: Vec<_> = events
        .iter()
        .filter(|event| event["kind"] == "notice")
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["level"], "error");
    assert_eq!(
        told[0]["text"],
        format!("Ada did not start: {refusal}").as_str()
    );
    assert_eq!(
        events.last(),
        Some(told[0]),
        "the refusal is the latest line"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event["kind"] == "user")
            .count(),
        1,
        "the refused lines are not written as said"
    );
    let info = room.info("ada");
    assert_eq!(info.state, SessionState::Stopped);
    assert_eq!(info.error.as_deref(), Some(refusal.as_str()));
}

/// A start nobody is waiting on (a rebuild, a schedule, the room's own
/// pick-up) leaves its reason on the band alone, as before: the notice is for
/// a person who asked.
#[cfg(unix)]
#[tokio::test]
async fn a_refused_start_nobody_asked_for_writes_nothing_on_the_tape() {
    let log = scratch("chapter-refused-quiet");
    let work = log.root().join("work");
    std::fs::create_dir(&work).unwrap();
    let mut ada = persona("ada");
    ada.reach = None;
    ada.cwd = work.to_string_lossy().into_owned();
    ada.cwd_identity = crate::tools::path_identity(&work);
    enrol(&log, &ada);
    std::fs::rename(&work, work.with_file_name("work-was")).unwrap();
    std::fs::create_dir(&work).unwrap();
    let room = Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(Vec::new())),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    room.start("ada").await.unwrap_err();
    assert_eq!(tape(&room, "ada"), Vec::<Value>::new());
    // The person's start says it.
    let refused = room.start_for_person("ada").await.unwrap_err();
    assert_eq!(
        tape(&room, "ada")[0]["text"],
        format!("Ada did not start: {refused}").as_str()
    );
}

/// A teammate whose tape has outgrown the fold cache is not read whole for a
/// line said to it: not on an open chapter, not on the close the agent
/// asked for, and not on the closed chapter's swap, whose fresh start is
/// still told how the chapter before it went. The fold budget is zero here,
/// so every tape is over it, as a real one is past about 19 MB.
#[tokio::test]
async fn a_line_on_a_tape_over_the_fold_budget_parses_none_of_it() {
    let log = scratch("over-budget").with_fold_budget(0);
    enrol(&log, &persona("ada"));
    let stream = StreamId::Tape("ada".into());
    let now = now_ms();
    for event in [
        json!({"kind": "chapter", "id": "c0", "ts": now - 9_000, "backendId": "hotline",
               "endedAt": now - 5_000, "title": "Crane jam", "note": "Goal: oil the winch"}),
        json!({"kind": "user", "id": "u0", "ts": now - 8_000, "text": "the crane jammed"}),
        json!({"kind": "agent", "id": "a0", "ts": now - 7_000, "text": "Oiled the winch."}),
    ] {
        log.append(&stream, &event).unwrap();
    }
    let agents = Fake::new(Scripted::turns(vec![spoken_turn(); 4]));
    let room = Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        agents.clone(),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    let parses = |room: &Room| room.log.take_parse_counts().remove(&stream).unwrap_or(0);
    room.start("ada").await.unwrap();
    assert!(
        lock(&agents.preambles)[0].contains("Oiled the winch."),
        "the first chapter's start is told how the one before went"
    );

    parses(&room);
    room.prompt("ada", "on the open chapter", None, None)
        .await
        .unwrap();
    assert_eq!(parses(&room), 0, "a line on an open chapter");
    // The turn reads the tape on its own account once the line is down
    // (its cookie news, the thread index, the read receipts): not counted.
    until("the turn ends", || {
        room.log
            .load(&stream)
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    until_state(&room, "ada", SessionState::Ready).await;

    parses(&room);
    let closed = room
        .close_chapter("ada", ChapterClose::Agent)
        .await
        .unwrap();
    assert_eq!(closed.messages, 2);
    assert_eq!(parses(&room), 0, "the agent's close");

    room.prompt("ada", "on a closed chapter", None, None)
        .await
        .unwrap();
    assert_eq!(parses(&room), 0, "a line on a closed chapter, and its swap");
    let briefed = lock(&agents.preambles).last().cloned().unwrap();
    assert!(
        briefed.contains("on the open chapter"),
        "the swap's start is told the chapter it closed: {briefed}"
    );
    let open = room.log.chapter_activity(&stream).0.unwrap();
    assert_ne!(open["id"], closed.id);
    let opened = room
        .log
        .since_chapter(&stream, open["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(opened[1]["text"], "on a closed chapter");

    until("the second turn ends", || {
        let events = room.log.load(&stream);
        events
            .iter()
            .filter(|event| event["kind"] == "turn")
            .count()
            >= 2
    })
    .await;
    until_state(&room, "ada", SessionState::Ready).await;
    parses(&room);
    let answered = opened[1]["id"].as_str().unwrap().to_string();
    room.prompt("ada", "a reply to that", Some(answered), None)
        .await
        .unwrap();
    assert_eq!(parses(&room), 0, "a reply to a line in the chapter");
    assert_eq!(
        room.log.load(&stream),
        Log::open(room.log.root()).load(&stream),
        "nothing the activity answered was written anywhere but the tape"
    );
}

/// With `HOTLINE_TRACE_SENDS` on, a line on a closed chapter is traced as
/// one line of steps, in the order they happen, from the gate to the line,
/// with the fresh start's parts between, and the gate says who held it when
/// the message arrived.
#[tokio::test]
async fn a_traced_message_says_where_its_time_went_from_the_gate_to_the_line() {
    let log = scratch("trace-sends");
    enrol(&log, &persona("trace-ada"));
    let room = Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::turns(vec![spoken_turn(); 2])),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    room.start("trace-ada").await.unwrap();
    room.close_chapter("trace-ada", ChapterClose::Agent)
        .await
        .unwrap();

    super::super::send_trace::FORCED.store(true, std::sync::atomic::Ordering::SeqCst);
    let gate = room.start_gate("trace-ada");
    let held = gate.clone().lock_owned().await;
    super::super::send_trace::holding("trace-ada", "rebuild");
    let sending = tokio::spawn({
        let room = room.clone();
        async move {
            room.prompt("trace-ada", "after the close", None, None)
                .await
        }
    });
    // The gate's time is counted from the message reaching the room, so
    // the 20 ms held below start once it has: the gate held by this test
    // says nothing about whether the spawned send has even run yet.
    until("the message waits at the gate", || {
        lock(&super::super::send_trace::BEGUN).contains(&"trace-ada message".to_string())
            && !sending.is_finished()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    drop(held);
    sending.await.unwrap().unwrap();
    super::super::send_trace::FORCED.store(false, std::sync::atomic::Ordering::SeqCst);

    let written = lock(&super::super::send_trace::WRITTEN).clone();
    let line = written
        .iter()
        .find(|line| line.starts_with("[trace sends] trace-ada message "))
        .unwrap_or_else(|| panic!("no message line in {written:?}"));
    let steps: Vec<&str> = line
        .split(" | ")
        .skip(1)
        .map(|step| step.split(' ').next().unwrap())
        .collect();
    assert_eq!(
        steps,
        [
            "gate",
            "stop",
            "workspace",
            "computer",
            "briefing",
            "agent",
            "marker",
            "started",
            "line"
        ],
        "{line}"
    );
    assert!(line.contains("(behind rebuild -"), "{line}");
    let gate_ms: u64 = line
        .split(" | ")
        .nth(1)
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    assert!(gate_ms >= 20, "the wait at the gate is counted: {line}");
}
