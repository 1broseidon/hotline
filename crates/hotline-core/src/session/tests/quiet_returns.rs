//! A turn of the main conversation that nobody started is quiet, whatever
//! the agent runs on: a line of Hotline's that work came back begins (a
//! command that ended, the asides' wake), work the agent began by itself
//! between turns (Claude Code waking for its own helper or background
//! command), and the rest of any turn once it has replied and parked for its
//! helpers (both drivers park). Its words are kept as the turn's path, marked
//! as said; its one post is its way to the chat; and the person's own line
//! steered into it is answered out loud. When the work was the person's and
//! the turn posted nothing, the lines it ends on after its work are its
//! report, and the chat and the phone are given them as any reply.

use super::*;

fn says(id: &str, text: &str) -> Update {
    Update::Message {
        kind: MessageKind::Agent,
        id: id.to_string(),
        text: text.to_string(),
    }
}

fn ends() -> Update {
    Update::Turn {
        stop_reason: "end_turn".to_string(),
        usage: None,
    }
}

fn helper(id: &str) -> Update {
    Update::ToolCall {
        call_id: id.to_string(),
        title: format!("Build part {id}"),
        kind: crate::session::jobs::SUBAGENT.to_string(),
    }
}

fn reports(id: &str) -> Update {
    Update::ToolResult {
        call_id: id.to_string(),
        ok: true,
        output: format!("Part {id} built."),
        images: Vec::new(),
    }
}

/// The event with `id`, as the tape holds it.
fn event(room: &Room, id: &str) -> Value {
    tape(room, "ada")
        .into_iter()
        .find(|event| event["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not on the tape: {:?}", tape(room, "ada")))
}

/// The words the person reads: each `agent` line.
fn bubbles(room: &Room) -> Vec<String> {
    tape(room, "ada")
        .into_iter()
        .filter(|event| event["kind"] == "agent")
        .filter_map(|event| event["text"].as_str().map(str::to_string))
        .collect()
}

fn last_turn(room: &Room) -> Value {
    tape(room, "ada")
        .into_iter()
        .rfind(|event| event["kind"] == "turn")
        .expect("a turn ended")
}

/// Hotline's line that a command left running has ended begins a quiet
/// turn: what the agent writes is its path, said and not read, the turn is
/// marked quiet, and no phone is told. Its one post is a bubble.
#[tokio::test]
async fn a_line_that_work_came_back_begins_a_quiet_turn_that_posts_once() {
    let gate = Arc::new(Semaphore::new(0));
    let room = room(
        "quiet-return-line",
        Fake::new(
            Scripted::turns(vec![vec![says("m-back", "The build passed."), ends()]])
                .gated(gate.clone()),
        ),
    );
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    let session = room.session("ada").unwrap();
    {
        let _working = room.working().unwrap();
        room.dispatch(
            session,
            Wired::back(timed(
                now_ms(),
                "a command you left running has ended. managed job result: ok",
            )),
        );
    }
    until("the return's turn began", || {
        room.info("ada").state == SessionState::Thinking
    })
    .await;
    let dm = ThreadId::dm("ada");
    assert!(room.is_quiet(&dm));
    assert_eq!(
        room.post_to_chat(
            "ada",
            &dm,
            "The build is done.",
            false,
            Some(crate::session::post::PostKind::Decision)
        )
        .await
        .as_deref(),
        Ok("Posted to the chat.")
    );
    gate.add_permits(2);
    until_state(&room, "ada", SessionState::Ready).await;
    let said = event(&room, "m-back");
    assert_eq!(said["kind"], "thought", "{said}");
    assert_eq!(said["said"], true, "{said}");
    assert_eq!(last_turn(&room)["quiet"], true);
    assert_eq!(bubbles(&room), ["The build is done."]);
    let sent = lock(&room.push.sent).clone();
    assert_eq!(sent.len(), 1, "the post alone is pushed: {sent:?}");
    assert_eq!(sent[0]["body"], "The build is done.");
}

/// A turn that replied and parked for its helpers is quiet from the park:
/// the reply before it is a bubble, the words after a helper came back are
/// its path. A post is refused before the park, where the reply is the chat,
/// and taken after it. Both drivers park this way.
#[tokio::test]
async fn the_rest_of_a_turn_after_it_parks_is_quiet() {
    let turn = vec![
        helper("h1"),
        says("m-reply", "Two helpers are building it."),
        Update::Parked,
        reports("h1"),
        says("m-done", "It is built and in the dev window."),
        ends(),
    ];
    let gate = Arc::new(Semaphore::new(0));
    let room = room(
        "quiet-after-park",
        Fake::new(Scripted::turns(vec![turn]).gated(gate.clone())),
    );
    room.start("ada").await.unwrap();
    room.prompt("ada", "build it", None, None).await.unwrap();
    let dm = ThreadId::dm("ada");

    gate.add_permits(1);
    until("the helper started", || {
        tape(&room, "ada")
            .iter()
            .any(|event| event["kind"] == "tool")
    })
    .await;
    assert!(!room.is_quiet(&dm), "the person's turn is read");
    assert!(
        room.post_to_chat(
            "ada",
            &dm,
            "Early.",
            false,
            Some(crate::session::post::PostKind::Decision)
        )
        .await
        .is_err_and(|error| error.contains("already the chat"))
    );

    gate.add_permits(2);
    until("the turn parked", || room.info("ada").awaiting_subagents).await;
    assert_eq!(event(&room, "m-reply")["kind"], "agent");
    assert!(room.is_quiet(&dm), "what wakes it next nobody waits on");
    gate.add_permits(2);
    until("the helper's report was taken in", || {
        tape(&room, "ada")
            .iter()
            .any(|event| event["id"] == "m-done")
    })
    .await;
    assert_eq!(
        room.post_to_chat(
            "ada",
            &dm,
            "Built: it is in the dev window.",
            false,
            Some(crate::session::post::PostKind::Decision)
        )
        .await
        .as_deref(),
        Ok("Posted to the chat.")
    );
    gate.add_permits(1);
    until_state(&room, "ada", SessionState::Ready).await;
    let done = event(&room, "m-done");
    assert_eq!(done["kind"], "thought", "{done}");
    assert_eq!(done["said"], true, "{done}");
    assert_eq!(last_turn(&room)["quiet"], true);
    assert_eq!(
        bubbles(&room),
        [
            "Two helpers are building it.",
            "Built: it is in the dev window."
        ]
    );
}

/// A turn that replied and parked for its helpers, on either driver, does
/// not lose the report it writes once they are back instead of posting it:
/// the lines it ends on after its work are chat, all the bubbles of them,
/// in place, and the phone is told the report, not the older line said
/// before the wait.
#[tokio::test]
async fn the_report_a_parked_turn_writes_instead_of_posting_is_chat() {
    let turn = vec![
        helper("h1"),
        says("m-reply", "A helper is building it."),
        Update::Parked,
        reports("h1"),
        says("m-done", "Done: the inbox is in your dev window."),
        says(
            "m-done-2",
            "One thing for you: the phone build is untested.",
        ),
        ends(),
    ];
    let room = room("quiet-unposted", Fake::new(Scripted::turns(vec![turn])));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    room.prompt("ada", "build it", None, None).await.unwrap();
    until("the turn ended", || {
        tape(&room, "ada")
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    until_state(&room, "ada", SessionState::Ready).await;
    assert_eq!(
        bubbles(&room),
        [
            "A helper is building it.",
            "Done: the inbox is in your dev window.",
            "One thing for you: the phone build is untested."
        ]
    );
    assert_eq!(said_quietly(&room), Vec::<String>::new());
    assert_eq!(last_turn(&room)["quiet"], true);
    let sent = pushed(&room).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["body"], "Done: the inbox is in your dev window.");
}

/// A helper's result that comes back to a parked turn for a colleague is
/// the colleague's: the words after it stay the turn's path.
#[tokio::test]
async fn a_parked_turns_words_after_a_colleagues_work_came_back_stay_its_path() {
    let turn = vec![
        helper("h1"),
        says("m-reply", "A helper is building it."),
        Update::Parked,
        reports("h1"),
        says(
            "m-done",
            "Built Pork Chop's list row; answering the item next.",
        ),
        ends(),
    ];
    let gate = Arc::new(Semaphore::new(0));
    let room = room(
        "quiet-parked-colleague",
        Fake::new(Scripted::turns(vec![turn]).gated(gate.clone())),
    );
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    room.prompt("ada", "build it", None, None).await.unwrap();
    gate.add_permits(3);
    until("the turn parked", || room.info("ada").awaiting_subagents).await;
    // What Hotline Agent does when the job that came back was a colleague's.
    room.set_work_for(&ThreadId::dm("ada"), colleague());
    gate.add_permits(3);
    until_state(&room, "ada", SessionState::Ready).await;
    assert_eq!(bubbles(&room), ["A helper is building it."]);
    assert_eq!(
        said_quietly(&room),
        ["Built Pork Chop's list row; answering the item next."]
    );
}

/// The person's line steered into a quiet turn ends the quiet, as it does in
/// a turn the inbox woke: the rest of the turn answers them out loud.
#[tokio::test]
async fn the_persons_line_steered_into_a_parked_turn_is_answered_out_loud() {
    let turn = vec![
        helper("h1"),
        says("m-reply", "A helper is on it."),
        Update::Parked,
        says("m-answer", "It is about halfway."),
        ends(),
    ];
    let gate = Arc::new(Semaphore::new(0));
    let room = room(
        "quiet-steered",
        Fake::new(Scripted::turns(vec![turn]).gated(gate.clone()).consuming()),
    );
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    room.prompt("ada", "build it", None, None).await.unwrap();
    gate.add_permits(3);
    until("the turn parked", || room.info("ada").awaiting_subagents).await;
    let dm = ThreadId::dm("ada");
    assert!(room.is_quiet(&dm));

    room.prompt("ada", "how far along?", None, None)
        .await
        .unwrap();
    until("the person's line joined the turn", || !room.is_quiet(&dm)).await;
    gate.add_permits(2);
    until_state(&room, "ada", SessionState::Ready).await;
    assert_eq!(event(&room, "m-answer")["kind"], "agent");
    assert!(
        last_turn(&room).get("quiet").is_none(),
        "{}",
        last_turn(&room)
    );
    assert_eq!(
        bubbles(&room),
        ["A helper is on it.", "It is about halfway."]
    );
}

/// Work the agent began by itself between turns, as Claude Code does when
/// its own helper or background command finishes, is a quiet turn from its
/// first word: Hotline sent it nothing, and nobody waits on it. That takes
/// in the line Claude Code makes its model write after an empty answer.
#[tokio::test]
async fn work_the_agent_began_by_itself_is_a_quiet_turn_from_its_first_word() {
    let (scripted, unprompted) = Scripted::new(Vec::new()).with_unprompted();
    let notes = scripted.notes.clone();
    let prompts = scripted.prompts.clone();
    let room = room("quiet-unprompted", Fake::new(scripted));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();

    let (sender, updates) = mpsc::channel(8);
    unprompted.send(updates).unwrap();
    sender
        .send(says("m-bg", "The tests finished: all green."))
        .await
        .unwrap();
    let dm = ThreadId::dm("ada");
    let guidance = room.return_note("ada", &dm);
    until("the agent's own turn is running", || {
        !lock(&notes).is_empty()
    })
    .await;
    assert!(room.is_quiet(&dm));
    assert_eq!(
        room.post_to_chat(
            "ada",
            &dm,
            "All green: it is merged.",
            false,
            Some(crate::session::post::PostKind::Decision)
        )
        .await
        .as_deref(),
        Ok("Posted to the chat.")
    );
    sender.send(ends()).await.unwrap();
    drop(sender);
    until_state(&room, "ada", SessionState::Ready).await;
    until("the turn is written", || {
        tape(&room, "ada")
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    let said = event(&room, "m-bg");
    assert_eq!(said["kind"], "thought", "{said}");
    assert_eq!(said["said"], true, "{said}");
    assert_eq!(last_turn(&room)["quiet"], true);
    assert_eq!(bubbles(&room), ["All green: it is merged."]);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let sent = lock(&room.push.sent).clone();
    assert_eq!(sent.len(), 1, "the post alone is pushed: {sent:?}");
    assert_eq!(*lock(&notes), [guidance]);
    assert!(
        lock(&prompts).is_empty(),
        "a note refusal must not start a prompt"
    );
}

#[tokio::test]
async fn a_colleagues_return_hides_activity_until_the_person_writes() {
    let gate = Arc::new(Semaphore::new(0));
    let room = room(
        "colleague-return-activity",
        Fake::new(Scripted::turns(vec![vec![ends()], vec![ends()]]).gated(gate.clone())),
    );
    room.start("ada").await.unwrap();
    {
        let _working = room.working().unwrap();
        room.dispatch(
            room.session("ada").unwrap(),
            Wired {
                work_for: crate::session::ownership::WorkFor::Colleague {
                    name: "Pork Chop".into(),
                    item: "6d1b005a".into(),
                },
                ..Wired::back(timed(now_ms(), "A helper came back."))
            },
        );
    }
    until("a colleague's return reaches the driver", || {
        room.is_quiet(&ThreadId::dm("ada"))
    })
    .await;
    let info = room.info("ada");
    assert_eq!(info.state, SessionState::Thinking);
    assert!(info.quiet_inbox);
    room.prompt("ada", "Hello", None, None).await.unwrap();
    assert!(!room.info("ada").quiet_inbox);
    gate.add_permits(4);
    until_state(&room, "ada", SessionState::Ready).await;
}

/// A compaction the agent runs by itself between turns is no turn (the ACP
/// driver writes its row aside, `driver/acp/compaction.rs`): the row lands
/// on the tape as it comes, running and then done, and nothing follows from
/// it. No turn line, no wake, no prompt or note to the agent, no push, and
/// the teammate is never shown working.
#[tokio::test]
async fn a_row_written_aside_lands_on_the_tape_and_nothing_follows_from_it() {
    let (scripted, asides) = Scripted::new(Vec::new()).with_asides();
    let notes = scripted.notes.clone();
    let prompts = scripted.prompts.clone();
    let room = room("aside-row", Fake::new(scripted));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    let mut changes = room.subscribe_info();
    let status = |room: &Room| {
        tape(room, "ada")
            .into_iter()
            .rfind(|event| event["id"] == "tool:compact-1")
            .map(|row| row["status"].clone())
    };

    asides
        .send(Update::ToolCall {
            call_id: "compact-1".to_string(),
            title: "Compact conversation".to_string(),
            kind: "think".to_string(),
        })
        .unwrap();
    until("the row is written running", || {
        status(&room) == Some(Value::from("in_progress"))
    })
    .await;
    asides
        .send(Update::ToolResult {
            call_id: "compact-1".to_string(),
            ok: true,
            output: String::new(),
            images: Vec::new(),
        })
        .unwrap();
    until("the row is written done", || {
        status(&room) == Some(Value::from("completed"))
    })
    .await;

    let row = tape(&room, "ada")
        .into_iter()
        .rfind(|event| event["id"] == "tool:compact-1")
        .unwrap();
    assert_eq!(row["title"], "Compact conversation", "{row}");
    assert_eq!(row["toolKind"], "think", "{row}");
    assert!(row["endedTs"].is_i64(), "{row}");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !tape(&room, "ada")
            .iter()
            .any(|event| event["kind"] == "turn"),
        "a turn was written"
    );
    assert_eq!(room.info("ada").state, SessionState::Ready);
    while let Ok(info) = changes.try_recv() {
        assert_ne!(info.state, SessionState::Thinking, "shown working");
    }
    assert!(lock(&room.push.sent).is_empty(), "something was pushed");
    assert!(lock(&notes).is_empty());
    assert!(lock(&prompts).is_empty());
}

/// A report of two paragraphs, which pacing makes two bubbles.
const REPORT: [&str; 2] = [
    "The fix is built: the inbox row now shows who sent each item and when.",
    "The full check passed. Shall I put it on the beta branch for you tonight?",
];

fn report() -> String {
    REPORT.join("\n\n")
}

fn colleague() -> crate::session::ownership::WorkFor {
    crate::session::ownership::WorkFor::Colleague {
        name: "Pork Chop".into(),
        item: "6d1b005a".into(),
    }
}

fn step(id: &str, title: &str, kind: &str) -> [Update; 2] {
    [
        Update::ToolCall {
            call_id: id.to_string(),
            title: title.to_string(),
            kind: kind.to_string(),
        },
        Update::ToolResult {
            call_id: id.to_string(),
            ok: true,
            output: "ok".to_string(),
            images: Vec::new(),
        },
    ]
}

/// The words the turn kept as its path, marked said.
fn said_quietly(room: &Room) -> Vec<String> {
    tape(room, "ada")
        .into_iter()
        .filter(|event| event["kind"] == "thought" && event["said"] == true)
        .filter_map(|event| event["text"].as_str().map(str::to_string))
        .collect()
}

/// What the phone was sent, once a moment has passed for one too many.
async fn pushed(room: &Room) -> Vec<Value> {
    tokio::time::sleep(Duration::from_millis(50)).await;
    lock(&room.push.sent).clone()
}

/// Ada's agent begins work by itself between turns, as Claude Code does
/// when its own helper or background command finishes: the updates go to
/// the room as they are sent, and the turn ends when the sender is told to.
struct OwnWork {
    sender: mpsc::Sender<Update>,
}

impl OwnWork {
    async fn begin(
        room: &Room,
        unprompted: &mpsc::UnboundedSender<mpsc::Receiver<Update>>,
        first: Update,
    ) -> Self {
        let (sender, updates) = mpsc::channel(16);
        unprompted.send(updates).unwrap();
        sender.send(first).await.unwrap();
        until("the agent's own turn is running", || {
            room.is_quiet(&ThreadId::dm("ada"))
        })
        .await;
        Self { sender }
    }

    async fn says(&self, updates: impl IntoIterator<Item = Update>) {
        for update in updates {
            self.sender.send(update).await.unwrap();
        }
    }

    async fn ends(self, room: &Room) {
        self.sender.send(ends()).await.unwrap();
        drop(self.sender);
        until("the turn is written", || {
            tape(room, "ada")
                .iter()
                .any(|event| event["kind"] == "turn")
        })
        .await;
        until_state(room, "ada", SessionState::Ready).await;
    }
}

/// Claude Code's own helper finished, and its model checked the work and
/// wrote the person a reply (2026-12-15). Hotline's note never reached it,
/// so it did not post: the reply is the chat, every bubble of it, once and
/// where it was written, and the phone is told it.
#[tokio::test]
async fn work_the_agent_began_by_itself_for_the_person_ends_on_its_report_in_the_chat() {
    let (scripted, unprompted) = Scripted::new(Vec::new()).with_unprompted();
    let notes = scripted.notes.clone();
    let prompts = scripted.prompts.clone();
    let room = room("own-work-report", Fake::new(scripted));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    let note = room.return_note("ada", &ThreadId::dm("ada"));

    let work = OwnWork::begin(&room, &unprompted, says("m-bg", &report())).await;
    work.ends(&room).await;
    assert_eq!(bubbles(&room), REPORT);
    let ids: Vec<Value> = tape(&room, "ada")
        .into_iter()
        .filter(|event| event["kind"] == "agent")
        .map(|event| event["id"].clone())
        .collect();
    assert_eq!(ids, ["m-bg", "m-bg-2"], "each bubble once");
    assert_eq!(said_quietly(&room), Vec::<String>::new());
    assert_eq!(last_turn(&room)["quiet"], true);
    let sent = pushed(&room).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["body"], REPORT[0]);
    // The note was offered and refused, and nothing was said in its place.
    assert_eq!(*lock(&notes), [note]);
    assert!(lock(&prompts).is_empty());
}

/// What the agent said between its tools is narration and stays the turn's
/// path; the report is what it ended on after its last one, with the
/// bookkeeping `outcome` after it changing nothing.
#[tokio::test]
async fn only_what_the_agent_ended_on_after_its_tools_is_the_report() {
    let (scripted, unprompted) = Scripted::new(Vec::new()).with_unprompted();
    let room = room("own-work-narration", Fake::new(scripted));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();

    let work = OwnWork::begin(
        &room,
        &unprompted,
        says("m-look", "The helper is back; let me check what it built."),
    )
    .await;
    work.says(step("c1", "cargo test", "bash")).await;
    work.says([says("m-mid", "The tests pass; now the window.")])
        .await;
    work.says(step("c2", "open the dev window", "bash")).await;
    work.says([says("m-report", &report())]).await;
    work.says(step("o1", "mcp__hotline__outcome", "mcp__hotline__outcome"))
        .await;
    work.ends(&room).await;
    assert_eq!(bubbles(&room), REPORT);
    assert_eq!(
        said_quietly(&room),
        ["The helper is back; let me check what it built."]
    );
    let mid = event(&room, "m-mid");
    assert_eq!(mid["kind"], "thought", "narration, as in any turn: {mid}");
    assert_eq!(pushed(&room).await.len(), 1);
}

/// A file the agent hands over is in front of the person, and what it says
/// after it is still its report: chat, as the words after any tool are.
#[tokio::test]
async fn the_words_after_a_file_sent_in_a_quiet_turn_are_its_report() {
    let (scripted, unprompted) = Scripted::new(Vec::new()).with_unprompted();
    let log = scratch("own-work-file");
    let cwd = tempfile::tempdir().unwrap();
    std::fs::write(cwd.path().join("chart.txt"), "16 tools compared\n").unwrap();
    let mut ada = persona("ada");
    ada.cwd = cwd.path().to_string_lossy().into_owned();
    ada.reach = Some(Reach::Workspace);
    enrol(&log, &ada);
    let room = Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        Fake::new(scripted),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    pair_a_phone(&room);
    room.start("ada").await.unwrap();

    let work = OwnWork::begin(
        &room,
        &unprompted,
        says("m-intro", "Here is the comparison the helper made."),
    )
    .await;
    work.says([Update::ToolCall {
        call_id: "f1".to_string(),
        title: "mcp__hotline__send_file".to_string(),
        kind: "mcp__hotline__send_file".to_string(),
    }])
    .await;
    TeammateTools::new(&room, "ada")
        .call(
            "send_file",
            &json!({"source": "workspace", "path": "chart.txt", "caption": "The chart"}),
        )
        .await
        .unwrap();
    work.says([Update::ToolResult {
        call_id: "f1".to_string(),
        ok: true,
        output: "Sent.".to_string(),
        images: Vec::new(),
    }])
    .await;
    work.says([says("m-after", &report())]).await;
    work.ends(&room).await;
    let chat = bubbles(&room);
    assert_eq!(chat.len(), 3, "{chat:?}");
    assert_eq!(chat[0], "The chart");
    assert_eq!(chat[1..], REPORT);
    assert_eq!(
        said_quietly(&room),
        ["Here is the comparison the helper made."]
    );
    let sent = pushed(&room).await;
    assert_eq!(
        sent.iter()
            .map(|push| push["body"].clone())
            .collect::<Vec<_>>(),
        ["The chart", REPORT[0]]
    );
}

/// One post is a quiet turn's whole say. The agent that posts and then says
/// it again in words, as one that heard the note does, is heard once: the
/// words after the post stay the turn's path.
#[tokio::test]
async fn the_words_after_a_post_stay_the_turns_path() {
    let (scripted, unprompted) = Scripted::new(Vec::new()).with_unprompted();
    let room = room("own-work-posted", Fake::new(scripted));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();

    let work = OwnWork::begin(
        &room,
        &unprompted,
        says("m-look", "The helper is back; checking what it built."),
    )
    .await;
    let [call, result] = step(
        "p1",
        "mcp__hotline__post_to_chat",
        "mcp__hotline__post_to_chat",
    );
    work.says([call]).await;
    assert_eq!(
        room.post_to_chat(
            "ada",
            &ThreadId::dm("ada"),
            "The fix is built and checked.",
            false,
            Some(crate::session::post::PostKind::Result)
        )
        .await
        .as_deref(),
        Ok("Posted to the chat.")
    );
    work.says([result, says("m-again", &report())]).await;
    work.ends(&room).await;
    assert_eq!(bubbles(&room), ["The fix is built and checked."]);
    assert_eq!(
        said_quietly(&room),
        [
            "The helper is back; checking what it built.",
            REPORT[0],
            REPORT[1]
        ]
    );
    assert_eq!(pushed(&room).await.len(), 1);
}

/// A quiet turn that says nothing after its tools ends with nothing in the
/// chat and no notice: nobody waits on it.
#[tokio::test]
async fn a_quiet_turn_that_ends_on_its_tools_says_nothing() {
    let (scripted, unprompted) = Scripted::new(Vec::new()).with_unprompted();
    let room = room("own-work-silent", Fake::new(scripted));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();

    let work = OwnWork::begin(
        &room,
        &unprompted,
        says("m-look", "The helper is back; checking its log."),
    )
    .await;
    work.says(step("c1", "tail build.log", "bash")).await;
    work.ends(&room).await;
    assert_eq!(bubbles(&room), Vec::<String>::new());
    assert!(
        !tape(&room, "ada")
            .iter()
            .any(|event| event["kind"] == "notice"),
        "{:?}",
        tape(&room, "ada")
    );
    assert_eq!(pushed(&room).await, Vec::<Value>::new());
}

/// Hotline's line that work came back, for the person, ends on its report
/// as the agent's own work does: a command that ended, or a thread's post
/// that asked the main conversation to look.
#[tokio::test]
async fn a_return_for_the_person_ends_on_its_report_and_one_for_a_colleague_does_not() {
    for (name, owner, chat) in [
        (
            "return-for-the-person",
            crate::session::ownership::WorkFor::Person,
            REPORT.to_vec(),
        ),
        ("return-for-a-colleague", colleague(), Vec::new()),
    ] {
        let [call, result] = step("c1", "cat out.log", "bash");
        let turn = vec![
            says("m-look", "The command ended; reading its output."),
            call,
            result,
            says("m-report", &report()),
            ends(),
        ];
        let room = room(name, Fake::new(Scripted::turns(vec![turn])));
        pair_a_phone(&room);
        room.start("ada").await.unwrap();
        {
            let _working = room.working().unwrap();
            room.dispatch(
                room.session("ada").unwrap(),
                Wired {
                    work_for: owner.clone(),
                    starter: crate::session::returns::Starter::Command,
                    ..Wired::back(timed(now_ms(), "a command you left running has ended."))
                },
            );
        }
        until("the turn is written", || {
            tape(&room, "ada")
                .iter()
                .any(|event| event["kind"] == "turn")
        })
        .await;
        until_state(&room, "ada", SessionState::Ready).await;
        assert_eq!(bubbles(&room), chat, "{owner:?}");
        assert_eq!(pushed(&room).await.len(), chat.len().min(1), "{owner:?}");
    }
}

/// A quiet turn the inbox begins, or a pick-up of what the teammate set
/// aside, is no work coming back: nobody gave it work, and what it ends on
/// stays its path even when the work is the person's.
#[tokio::test]
async fn a_quiet_turn_the_inbox_began_keeps_what_it_ended_on_as_its_path() {
    let room = room(
        "inbox-quiet-person",
        Fake::new(Scripted::turns(vec![vec![
            says("m-inbox", &report()),
            ends(),
        ]])),
    );
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    {
        let _working = room.working().unwrap();
        room.dispatch(
            room.session("ada").unwrap(),
            Wired {
                quiet: true,
                ..Wired::back(timed(now_ms(), "An item came into your inbox."))
            },
        );
    }
    until("the turn is written", || {
        tape(&room, "ada")
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    until_state(&room, "ada", SessionState::Ready).await;
    assert_eq!(bubbles(&room), Vec::<String>::new());
    assert_eq!(said_quietly(&room), REPORT);
    assert_eq!(pushed(&room).await, Vec::<Value>::new());
}

#[tokio::test]
async fn a_streaming_commands_progress_cannot_hide_the_report() {
    let (scripted, unprompted) = Scripted::new(Vec::new()).with_unprompted();
    let room = room("streamed-report", Fake::new(scripted));
    pair_a_phone(&room);
    room.start("ada").await.unwrap();
    let [call, result] = step("cmd", "cargo test", "bash");
    let [progress, _] = step("cmd", "cargo test (finishing)", "bash");
    let work = OwnWork::begin(&room, &unprompted, call).await;
    work.says([says("finished", &report()), progress, result])
        .await;
    work.ends(&room).await;
    assert_eq!(bubbles(&room), REPORT);
    assert_eq!(pushed(&room).await.len(), 1);
}
