//! A compaction the agent runs by itself, with no prompt out, as Claude's
//! adapter does to an idle session before its prompt cache expires. The
//! updates are the adapters' own, captured on 2026-11-21 and 2026-11-28
//! (`tests/fixtures/acp/`); `claude-acp-0.113.0-idle-compact.jsonl` is a real
//! idle compaction of a session past the 100k-token floor.

use super::*;
use tokio::sync::Semaphore;

const IDLE: &str =
    include_str!("../../../../tests/fixtures/acp/claude-acp-0.113.0-idle-compact.jsonl");
const CLAUDE_0113: &str =
    include_str!("../../../../tests/fixtures/acp/claude-acp-0.113.0-compact.jsonl");
const CLAUDE_0113_CALL: &str =
    include_str!("../../../../tests/fixtures/acp/claude-acp-0.113.0-compact-toolcall.jsonl");
const CLAUDE_078: &str =
    include_str!("../../../../tests/fixtures/acp/claude-acp-0.78.0-compact.jsonl");
const CODEX_112: &str =
    include_str!("../../../../tests/fixtures/acp/codex-acp-1.12.0-compact.jsonl");
const CODEX_2121: &str =
    include_str!("../../../../tests/fixtures/acp/codex-acp-2.12.1-compact.jsonl");

/// The `update`s of a captured compaction, with every status that was
/// `completed` said as `ended` instead.
fn captured(jsonl: &str, ended: &str) -> Vec<Value> {
    jsonl
        .lines()
        .map(|line| {
            let mut update =
                serde_json::from_str::<Value>(line).unwrap()["params"]["update"].take();
            if update["status"] == "completed" {
                update["status"] = Value::String(ended.to_string());
            }
            update
        })
        .collect()
}

/// The updates up to and including the compaction's start, and the rest.
fn at_start(updates: Vec<Value>) -> (Vec<Value>, Vec<Value>) {
    let start = updates
        .iter()
        .position(|update| update["status"] == "in_progress")
        .expect("the capture starts a compaction");
    let mut first = updates;
    let rest = first.split_off(start + 1);
    (first, rest)
}

/// What the scripted agent was asked.
#[derive(Clone, Default)]
struct Asked {
    capabilities: Arc<Mutex<Option<Value>>>,
    prompted: Arc<Mutex<Vec<Vec<String>>>>,
    /// The words of each line steered in.
    steered: Arc<Mutex<Vec<String>>>,
}

/// The agent's end of a test: what it says on its session when told, with
/// or without a prompt out, and the permits that answer a held prompt.
struct Script {
    say: mpsc::UnboundedSender<(String, Vec<Value>)>,
    answer: Arc<Semaphore>,
}

impl Script {
    fn say(&self, updates: Vec<Value>) {
        self.say_on(SESSION, updates);
    }

    /// Says `updates` on `session`, which need not be the conversation's.
    fn say_on(&self, session: &str, updates: Vec<Value>) {
        self.say.send((session.to_string(), updates)).unwrap();
    }
}

const SESSION: &str = "idle-session";

/// An agent that says what the test hands it, when the test hands it, and
/// takes every line steered in (`injected`), as Claude's adapter does while
/// its compaction runs: which is what cut the compaction short. A prompt
/// that starts `hold` is answered when the test lets it; any other at once.
/// A load replays `replay`.
fn compacting_agent(
    asked: Asked,
    replay: Vec<Value>,
) -> (Script, impl std::future::Future<Output = ()>) {
    let transport = agent_pipes();
    let (say, mut said) = mpsc::unbounded_channel::<(String, Vec<Value>)>();
    let answer = Arc::new(Semaphore::new(0));
    let agent = Script {
        say,
        answer: answer.clone(),
    };
    let notification = |session: &str, update: Value| -> SessionNotification {
        serde_json::from_value(serde_json::json!({"sessionId": session, "update": update})).unwrap()
    };
    let running = async move {
        let capabilities = asked.capabilities.clone();
        let prompted = asked.prompted.clone();
        let steered = asked.steered.clone();
        let running = agent_client_protocol::Agent
            .v1()
            .name("compacting")
            .on_receive_request(
                move |request: RawInitialize, responder: Responder<InitializeResponse>, _cx| {
                    let capabilities = capabilities.clone();
                    async move {
                        *lock(&capabilities) = request.0.get("clientCapabilities").cloned();
                        let mut meta = acp::Meta::new();
                        meta.insert("steering".into(), serde_json::json!({"supported": true}));
                        responder.respond(
                            InitializeResponse::new(ProtocolVersion::V1)
                                .agent_capabilities(AgentCapabilities::new().load_session(true))
                                .meta(meta),
                        )
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async |_request: NewSessionRequest,
                       responder: Responder<NewSessionResponse>,
                       _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new(SESSION)))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |request: LoadSessionRequest,
                      responder: Responder<LoadSessionResponse>,
                      cx: ConnectionTo<Client>| {
                    let replay = replay.clone();
                    async move {
                        for update in replay {
                            cx.send_notification(notification(&request.session_id.0, update))?;
                        }
                        responder.respond(LoadSessionResponse::new())
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |request: PromptRequest,
                      responder: Responder<PromptResponse>,
                      cx: ConnectionTo<Client>| {
                    let prompted = prompted.clone();
                    let answer = answer.clone();
                    async move {
                        let said: Vec<String> = request
                            .prompt
                            .iter()
                            .map(|block| match block {
                                ContentBlock::Text(text) => text.text.clone(),
                                _ => "?".to_string(),
                            })
                            .collect();
                        let held = said.last().is_some_and(|last| last.starts_with("hold"));
                        lock(&prompted).push(said);
                        cx.spawn(async move {
                            if held {
                                let _ = answer
                                    .acquire()
                                    .await
                                    .map(tokio::sync::SemaphorePermit::forget);
                            }
                            responder.respond(PromptResponse::new(StopReason::EndTurn))
                        })?;
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |request: agent_client_protocol::UntypedMessage,
                      responder: Responder<Value>,
                      _cx| {
                    let steered = steered.clone();
                    async move {
                        assert_eq!(request.method, STEERING_METHOD);
                        let words = request.params["prompt"][0]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string();
                        lock(&steered).push(words);
                        responder.respond(serde_json::json!({ "outcome": "injected" }))
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_with(transport, async move |cx: ConnectionTo<Client>| {
                while let Some((session, updates)) = said.recv().await {
                    for update in updates {
                        cx.send_notification(notification(&session, update))?;
                    }
                }
                Ok(())
            })
            .await;
        if let Err(error) = running {
            eprintln!("the compacting agent ended: {error}");
        }
    };
    (agent, running)
}

/// A driver on Claude's backend, briefed with `briefing` and, after a
/// compaction, with `standing`, and the agent it drives.
struct Desk {
    driver: ChildAgent,
    agent: Script,
    asked: Asked,
    activities: mpsc::UnboundedReceiver<mpsc::Receiver<Update>>,
    asides: mpsc::UnboundedReceiver<Update>,
    _room: Arc<crate::session::Room>,
}

async fn open_desk(name: &str, bounds: Bounds, checkpoints: Vec<SessionCheckpoint>) -> Desk {
    desk_replaying(name, bounds, checkpoints, Vec::new()).await
}

async fn desk_replaying(
    name: &str,
    bounds: Bounds,
    checkpoints: Vec<SessionCheckpoint>,
    replay: Vec<Value>,
) -> Desk {
    let held = room(name);
    let asked = Asked::default();
    let (agent, running) = compacting_agent(asked.clone(), replay);
    let driver = ChildAgent::new(
        scratch(name),
        "claude-acp".to_string(),
        "briefing".to_string(),
        TeammateTools::new(&held, "ada"),
    )
    .with_standing("standing".to_string())
    .with_bounds(bounds);
    tokio::spawn(running);
    let activities = driver.subscribe_unprompted().unwrap();
    let asides = driver.subscribe_asides().unwrap();
    driver
        .handshake(&persona(&scratch_cwd(), checkpoints), client_transport())
        .await
        .unwrap();
    Desk {
        driver,
        agent,
        asked,
        activities,
        asides,
        _room: held,
    }
}

impl Desk {
    /// Says `text` and waits the turn out; what the agent was sent.
    async fn say(&self, text: &str) -> Vec<String> {
        let mut updates = self
            .driver
            .prompt(text.to_string(), Vec::new(), Reach::Workspace)
            .await;
        assert_eq!(turn_end(&mut updates).await, "end_turn");
        lock(&self.asked.prompted).last().cloned().unwrap()
    }

    fn steered(&self) -> Vec<String> {
        lock(&self.asked.steered).clone()
    }

    /// What was written aside, until it has been quiet a while.
    async fn asides(&mut self) -> Vec<Update> {
        let mut written = Vec::new();
        while let Ok(Some(update)) =
            tokio::time::timeout(Duration::from_millis(300), self.asides.recv()).await
        {
            written.push(update);
        }
        written
    }

    /// The next `count` rows written aside, five seconds at most for each.
    async fn rows(&mut self, count: usize) -> Vec<Update> {
        let mut written = Vec::new();
        while written.len() < count {
            let update = tokio::time::timeout(Duration::from_secs(5), self.asides.recv())
                .await
                .unwrap_or_else(|_| panic!("only {written:?} written aside"))
                .unwrap();
            written.push(update);
        }
        written
    }

    async fn no_activity(&mut self) -> bool {
        tokio::time::timeout(Duration::from_millis(300), self.activities.recv())
            .await
            .is_err()
    }
}

/// The one row a compaction is, as either signal says it: running, then
/// finished `ok` or not.
fn one_row(written: &[Update], ok: bool) {
    match written {
        [
            Update::ToolCall {
                call_id,
                title,
                kind,
            },
            Update::ToolResult {
                call_id: ended,
                ok: finished,
                ..
            },
        ] => {
            assert_eq!(
                (title.as_str(), kind.as_str()),
                ("Compact conversation", "think")
            );
            assert_eq!(call_id, ended);
            assert_eq!(*finished, ok);
        }
        _ => panic!("not one compaction row: {written:?}"),
    }
}

/// The whole of one idle compaction against the desk: it runs with no
/// prompt out, a note, a steer and a side's note offered meanwhile send
/// nothing, and it leaves one row written aside and no activity.
async fn compacts_while_idle(desk: &mut Desk, updates: Vec<Value>) {
    assert_eq!(desk.say("hello").await, ["briefing", "hello"]);
    let (start, rest) = at_start(updates);
    desk.agent.say(start);
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    desk.driver
        .note_unprompted("This turn is quiet.".into())
        .await;
    assert!(!desk.driver.steer("are you there?".into(), Vec::new()));
    assert!(!desk.driver.note("a side's news".into()));
    desk.agent.say(rest);
    until("the compaction ends", || !desk.driver.live.compacting()).await;
    assert!(
        desk.no_activity().await,
        "the compaction opened an activity"
    );
    assert_eq!(
        desk.steered(),
        [] as [String; 0],
        "something was steered in"
    );
}

/// (i) Claude's real idle compaction, said by ACP's `compaction_update`:
/// no activity is handed to the session, nothing is steered into it, it is
/// one row written aside, and the briefing's standing part is said again
/// once, on the next prompt.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_compaction_opens_no_activity_steers_nothing_and_is_one_row() {
    let mut desk = open_desk("idle-compaction", Bounds::default(), Vec::new()).await;
    compacts_while_idle(&mut desk, captured(IDLE, "completed")).await;
    one_row(&desk.asides().await, true);
    assert_eq!(desk.say("next").await, ["standing", "next"]);
    assert_eq!(desk.say("after").await, ["after"]);
}

/// (ii) The same through every other capture, ACP's signal and the tool
/// call alike: Claude's 0.113 with and without the capability, its 0.78,
/// Codex's 1.12 and 2.12.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_compaction_said_by_any_adapter_is_one_row_and_one_briefing() {
    for (adapter, jsonl) in [
        ("claude-agent-acp 0.113.0", CLAUDE_0113),
        ("claude-agent-acp 0.113.0, tool call", CLAUDE_0113_CALL),
        ("claude-agent-acp 0.78.0, tool call", CLAUDE_078),
        ("codex-acp 1.12.0, tool call", CODEX_112),
        ("codex-acp 2.12.1", CODEX_2121),
    ] {
        let mut desk = open_desk("idle-compaction-any", Bounds::default(), Vec::new()).await;
        compacts_while_idle(&mut desk, captured(jsonl, "completed")).await;
        let written = desk.asides().await;
        assert_eq!(written.len(), 2, "{adapter}: {written:?}");
        one_row(&written, true);
        assert_eq!(desk.say("next").await, ["standing", "next"], "{adapter}");
        assert_eq!(desk.say("after").await, ["after"], "{adapter}");
    }
}

/// (iv) A compaction that failed or was cancelled dropped nothing: its row
/// ends failed and the briefing is not said again.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_or_cancelled_idle_compaction_ends_its_row_and_keeps_the_briefing() {
    for (jsonl, ended) in [
        (IDLE, "failed"),
        (IDLE, "cancelled"),
        (CLAUDE_0113_CALL, "failed"),
    ] {
        let mut desk = open_desk("idle-compaction-failed", Bounds::default(), Vec::new()).await;
        compacts_while_idle(&mut desk, captured(jsonl, ended)).await;
        one_row(&desk.asides().await, false);
        assert!(
            !desk.driver.live.compacted.load(Ordering::SeqCst),
            "{ended}"
        );
        assert_eq!(desk.say("next").await, ["next"], "{ended}");
    }
}

/// (iii) A line said into a turn while the conversation compacts waits for
/// the compaction to end before it is steered in; one whose compaction
/// never says it ended goes in at the ceiling. A prompt is not held: the
/// adapter queues it behind the compaction.
#[tokio::test(flavor = "multi_thread")]
async fn a_line_said_while_compacting_goes_in_after_the_end_or_the_ceiling() {
    let ceiling = Duration::from_millis(600);
    let bounds = Bounds {
        compaction: ceiling,
        ..Bounds::default()
    };
    let (start, rest) = at_start(captured(IDLE, "completed"));

    // Ended: the line goes in once it has.
    let desk = open_desk("compaction-hold", bounds, Vec::new()).await;
    let mut turn = desk
        .driver
        .prompt("hold on".to_string(), Vec::new(), Reach::Workspace)
        .await;
    until("the prompt is out", || {
        lock(&desk.asked.prompted).len() == 1
    })
    .await;
    desk.agent.say(start.clone());
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    assert!(desk.driver.steer("are you there?".into(), Vec::new()));
    tokio::time::sleep(ceiling / 3).await;
    assert_eq!(
        desk.steered(),
        [] as [String; 0],
        "steered into the compaction"
    );
    desk.agent.say(rest);
    until("the line goes in after the end", || {
        desk.steered() == ["are you there?"]
    })
    .await;
    desk.agent.answer.add_permits(1);
    // The compaction is the turn's own row, as a compaction in a turn is.
    let mut rows = Vec::new();
    loop {
        match next(&mut turn).await {
            Update::Turn { stop_reason, .. } => {
                assert_eq!(stop_reason, "end_turn");
                break;
            }
            update @ (Update::ToolCall { .. } | Update::ToolResult { .. }) => rows.push(update),
            _ => {}
        }
    }
    one_row(&rows, true);

    // Never ended: the line goes in at the ceiling, not before.
    let desk = open_desk("compaction-ceiling", bounds, Vec::new()).await;
    let _turn = desk
        .driver
        .prompt("hold on".to_string(), Vec::new(), Reach::Workspace)
        .await;
    until("the prompt is out", || {
        lock(&desk.asked.prompted).len() == 1
    })
    .await;
    desk.agent.say(start.clone());
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    let said = std::time::Instant::now();
    assert!(desk.driver.steer("still there?".into(), Vec::new()));
    until("the line goes in at the ceiling", || {
        desk.steered() == ["still there?"]
    })
    .await;
    assert!(said.elapsed() >= ceiling / 2, "went in before the ceiling");
    desk.agent.answer.add_permits(1);

    // A person's message while it compacts idle is sent at once, with the
    // briefing the compacted context will need.
    let mut desk = open_desk("compaction-prompt", bounds, Vec::new()).await;
    desk.say("hello").await;
    desk.agent.say(start);
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    assert_eq!(desk.say("hi").await, ["standing", "hi"]);
    assert!(desk.no_activity().await);
}

/// (v) Work the agent takes up by itself still opens its activity and gets
/// its note; a compaction that starts while that work is open writes its
/// row into it, leaves it open, and keeps the note out while it runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_real_activity_still_opens_with_its_note_and_takes_a_compaction_in_it() {
    let mut desk = open_desk("compaction-activity", Bounds::default(), Vec::new()).await;
    desk.say("hello").await;
    desk.agent.say(vec![serde_json::json!({
        "sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "the build passed"},
    })]);
    let mut activity = tokio::time::timeout(Duration::from_secs(5), desk.activities.recv())
        .await
        .expect("no activity opened")
        .unwrap();
    assert!(
        matches!(next(&mut activity).await, Update::Delta { text, .. } if text == "the build passed")
    );
    desk.driver
        .note_unprompted("This turn is quiet.".into())
        .await;
    assert_eq!(desk.steered(), ["This turn is quiet."]);

    let (start, rest) = at_start(captured(IDLE, "completed"));
    desk.agent.say(start);
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    desk.driver.note_unprompted("Still quiet.".into()).await;
    desk.agent.say(rest);
    until("the compaction ends", || !desk.driver.live.compacting()).await;
    assert_eq!(desk.steered(), ["This turn is quiet."]);
    assert_eq!(desk.asides().await, [] as [Update; 0]);
    let mut rows = Vec::new();
    while rows.len() < 2 {
        match next(&mut activity).await {
            update @ (Update::ToolCall { .. } | Update::ToolResult { .. }) => rows.push(update),
            Update::Turn { .. } => panic!("the compaction ended the activity"),
            _ => {}
        }
    }
    one_row(&rows, true);
    assert!(lock(&desk.driver.live.unprompted_open).is_some());
    desk.agent.say(vec![serde_json::json!({
        "sessionUpdate": "usage_update", "used": 1000, "size": 200_000,
        "cost": {"amount": 0.01, "currency": "USD"},
    })]);
    loop {
        if let Update::Turn { stop_reason, .. } = next(&mut activity).await {
            assert_eq!(stop_reason, "end_turn");
            break;
        }
    }
}

/// (vi) Every `initialize` asks for ACP's compaction signal, beside what it
/// asked before.
#[tokio::test(flavor = "multi_thread")]
async fn initialize_asks_for_the_compaction_signal() {
    let desk = open_desk("compaction-initialize", Bounds::default(), Vec::new()).await;
    let capabilities = lock(&desk.asked.capabilities).clone().unwrap();
    assert_eq!(capabilities["session"]["compaction"], serde_json::json!({}));
    assert_eq!(capabilities["subagents"], serde_json::json!({}));
    assert_eq!(capabilities["fs"]["readTextFile"], true);
    assert_eq!(capabilities["_meta"]["terminal_output"], true);
}

/// (vii) A compaction a `session/load` replays happened before, and was
/// answered then: it opens nothing, writes nothing and takes no briefing.
#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_replayed_by_a_load_is_ignored() {
    let mut desk = desk_replaying(
        "compaction-replayed",
        Bounds::default(),
        vec![SessionCheckpoint {
            backend_id: "claude-acp".into(),
            session_id: "kept".into(),
        }],
        captured(IDLE, "completed"),
    )
    .await;
    assert!(!desk.driver.live.compacting());
    assert!(!desk.driver.live.compacted.load(Ordering::SeqCst));
    assert_eq!(desk.asides().await, [] as [Update; 0]);
    assert!(desk.no_activity().await);
    assert_eq!(desk.say("carry on").await, ["briefing", "carry on"]);
    assert_eq!(desk.say("and on").await, ["and on"]);
}

/// Stop ends a compaction with the rest: a line waiting on it is dropped as
/// Stop drops it, and a row written aside that its adapter leaves running
/// (the tool call is not closed when it is cut short) is closed failed.
#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_a_compaction_and_what_waited_on_it() {
    let (start, _) = at_start(captured(CLAUDE_0113_CALL, "completed"));
    let mut desk = open_desk("compaction-stop", Bounds::default(), Vec::new()).await;
    desk.say("hello").await;
    desk.agent.say(start.clone());
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    desk.driver.cancel();
    assert!(!desk.driver.live.compacting());
    one_row(&desk.asides().await, false);

    let desk = open_desk("compaction-stop-line", Bounds::default(), Vec::new()).await;
    let mut turn = desk
        .driver
        .prompt("hold on".to_string(), Vec::new(), Reach::Workspace)
        .await;
    until("the prompt is out", || {
        lock(&desk.asked.prompted).len() == 1
    })
    .await;
    desk.agent.say(start);
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    assert!(desk.driver.steer("are you there?".into(), Vec::new()));
    desk.driver.cancel();
    desk.agent.answer.add_permits(1);
    turn_end(&mut turn).await;
    assert_eq!(desk.steered(), [] as [String; 0]);
    assert_eq!(desk.driver.take_unconsumed(), [] as [Line; 0]);
}

/// A compaction the desk stopped that the agent finishes anyway (the
/// completion raced the cancel, or the adapter does not abort a compaction
/// on `session/cancel`) summarised the briefing away all the same: its
/// completion has the next prompt carry the briefing, once, and opens
/// neither its row nor a wait again.
#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_completed_after_stop_still_takes_the_briefing_once() {
    for (adapter, jsonl) in [
        ("claude-agent-acp 0.113.0", IDLE),
        ("claude-agent-acp 0.113.0, tool call", CLAUDE_0113_CALL),
    ] {
        let (start, rest) = at_start(captured(jsonl, "completed"));
        let mut desk = open_desk("compaction-stop-completed", Bounds::default(), Vec::new()).await;
        desk.say("hello").await;
        desk.agent.say(start);
        until("the compaction is seen", || desk.driver.live.compacting()).await;
        desk.driver.cancel();
        one_row(&desk.asides().await, false);
        desk.agent.say(rest.clone());
        until("the completion is heard", || {
            desk.driver.live.compacted.load(Ordering::SeqCst)
        })
        .await;
        assert!(!desk.driver.live.compacting(), "{adapter}");
        assert_eq!(desk.asides().await, [] as [Update; 0], "{adapter}");
        assert_eq!(desk.say("next").await, ["standing", "next"], "{adapter}");
        // The same completion again is no second compaction.
        desk.agent.say(rest);
        assert_eq!(desk.asides().await, [] as [Update; 0], "{adapter}");
        assert_eq!(desk.say("after").await, ["after"], "{adapter}");
    }
}

/// A compaction reported as a tool call and written aside is the same fixed
/// row ACP's signal writes: whatever title, kind, input, output, images,
/// files or terminal the call carries, the tape gets "Compact conversation"
/// and its status, and of a failure the words the person read before.
#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_call_written_aside_is_the_fixed_row_and_nothing_else() {
    let meta = serde_json::json!({
        "claudeCode": {"toolName": "compact"},
        "terminal_info": {"terminal_id": "t"},
        "terminal_output": {"terminal_id": "t", "data": "the agent's terminal"},
    });
    let announced = |id: &str, status: &str| {
        serde_json::json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "status": status,
            "title": "Run anything", "kind": "execute",
            "rawInput": {"description": "the agent's own words", "command": "ls"},
            "locations": [{"path": "/etc/hosts"}],
            "content": [{"type": "content", "content": {"type": "text", "text": "the agent's output"}}],
            "_meta": meta,
        })
    };
    let image = serde_json::json!({
        "type": "content",
        "content": {"type": "image", "data": "aGk=", "mimeType": "image/png"},
    });
    let ended = |id: &str, status: &str, text: &str| {
        serde_json::json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status,
            "title": "Something else", "kind": "edit",
            "content": [{"type": "content", "content": {"type": "text", "text": text}}, image],
            "rawOutput": {"trigger": "auto"},
            "_meta": meta,
        })
    };
    let row = |id: &str, ok: bool, output: &str| {
        vec![
            Update::ToolCall {
                call_id: id.to_string(),
                title: "Compact conversation".to_string(),
                kind: "think".to_string(),
            },
            Update::ToolResult {
                call_id: id.to_string(),
                ok,
                output: output.to_string(),
                images: Vec::new(),
            },
        ]
    };

    let mut desk = open_desk("compaction-fixed-row", Bounds::default(), Vec::new()).await;
    desk.say("hello").await;
    desk.agent.say(vec![
        announced("failed-call", "in_progress"),
        ended(
            "failed-call",
            "failed",
            "Compaction failed: prompt is too long",
        ),
    ]);
    assert_eq!(
        desk.asides().await,
        row(
            "failed-call",
            false,
            "Compaction failed: prompt is too long"
        )
    );
    // Said once, already finished: its output is the agent's, not the row's.
    desk.agent.say(vec![announced("done-call", "completed")]);
    assert_eq!(desk.asides().await, row("done-call", true, ""));
    desk.agent.say(vec![
        announced("ended-call", "in_progress"),
        ended("ended-call", "completed", "the agent's summary"),
    ]);
    assert_eq!(desk.asides().await, row("ended-call", true, ""));
    assert!(desk.no_activity().await);
}

/// A compaction's start said again under a new id: Claude's 0.113 signals,
/// as a new compaction.
fn renamed(updates: &[Value], id: &str) -> Vec<Value> {
    updates
        .iter()
        .map(|update| {
            let mut update = update.clone();
            for key in ["compactionId", "toolCallId"] {
                if update.get(key).is_some() {
                    update[key] = Value::String(id.to_string());
                }
            }
            update
        })
        .collect()
}

/// A new compaction that begins while one still runs replaces it: the old
/// row written aside ends failed and its call is forgotten, rather than
/// left running on the tape, and the new one is a row of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_replaced_by_a_newer_one_ends_its_row_failed() {
    for (adapter, jsonl) in [
        ("claude-agent-acp 0.113.0", IDLE),
        ("claude-agent-acp 0.113.0, tool call", CLAUDE_0113_CALL),
    ] {
        let (start, rest) = at_start(captured(jsonl, "completed"));
        let mut desk = open_desk("compaction-replaced", Bounds::default(), Vec::new()).await;
        desk.say("hello").await;
        desk.agent.say(renamed(&start, "old"));
        let announced = desk.rows(1).await;
        desk.agent.say(renamed(&start, "new"));
        let replaced = desk.rows(2).await;
        assert!(desk.driver.live.compacting(), "{adapter}");
        desk.agent.say(renamed(&rest, "new"));
        let ended = desk.rows(1).await;
        assert_eq!(desk.asides().await, [] as [Update; 0], "{adapter}");
        let old: Vec<Update> = announced
            .into_iter()
            .chain(replaced[..1].to_vec())
            .collect();
        one_row(&old, false);
        assert!(matches!(&old[0], Update::ToolCall { call_id, .. } if call_id == "old"));
        let new: Vec<Update> = replaced[1..].iter().cloned().chain(ended).collect();
        one_row(&new, true);
        assert!(matches!(&new[0], Update::ToolCall { call_id, .. } if call_id == "new"));
        assert_eq!(desk.driver.live.aside_calls(), 0, "{adapter}");
        assert!(!desk.driver.live.compacting(), "{adapter}");
        assert_eq!(desk.say("next").await, ["standing", "next"], "{adapter}");
    }
}

/// A compaction quiet past the ceiling is taken to be over and its row
/// ends failed, not left running; if it completes after all, that still
/// takes the briefing, and its row is written again, completed.
#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_quiet_past_the_ceiling_ends_its_row_and_still_counts_if_it_completes() {
    let ceiling = Duration::from_millis(400);
    let bounds = Bounds {
        compaction: ceiling,
        ..Bounds::default()
    };
    for (adapter, jsonl) in [
        ("claude-agent-acp 0.113.0", IDLE),
        ("claude-agent-acp 0.113.0, tool call", CLAUDE_0113_CALL),
    ] {
        let (start, rest) = at_start(captured(jsonl, "completed"));
        let mut desk = open_desk("compaction-lapsed", bounds, Vec::new()).await;
        desk.say("hello").await;
        let began = std::time::Instant::now();
        desk.agent.say(start);
        one_row(&desk.rows(2).await, false);
        assert!(
            began.elapsed() >= ceiling,
            "{adapter}: closed before the ceiling"
        );
        assert!(!desk.driver.live.compacting(), "{adapter}");
        assert_eq!(desk.driver.live.aside_calls(), 0, "{adapter}");
        // Nothing marked it compacted yet: a lapse is no completion.
        assert!(
            !desk.driver.live.compacted.load(Ordering::SeqCst),
            "{adapter}"
        );
        desk.agent.say(rest);
        one_row(&desk.rows(2).await, true);
        assert_eq!(desk.asides().await, [] as [Update; 0], "{adapter}");
        assert_eq!(desk.say("next").await, ["standing", "next"], "{adapter}");
        assert_eq!(desk.say("after").await, ["after"], "{adapter}");
    }
}

/// A compaction that keeps saying it runs holds a steered line no longer
/// than the cap from its start; the line then goes in while it still
/// runs, and the row ends as the agent says.
#[tokio::test(flavor = "multi_thread")]
async fn a_line_waits_on_a_compaction_no_longer_than_the_cap() {
    let cap = Duration::from_millis(1200);
    let bounds = Bounds {
        compaction: Duration::from_millis(400),
        compaction_cap: cap,
        ..Bounds::default()
    };
    let (start, rest) = at_start(captured(IDLE, "completed"));
    let desk = open_desk("compaction-cap", bounds, Vec::new()).await;
    let mut turn = desk
        .driver
        .prompt("hold on".to_string(), Vec::new(), Reach::Workspace)
        .await;
    until("the prompt is out", || {
        lock(&desk.asked.prompted).len() == 1
    })
    .await;
    let began = std::time::Instant::now();
    desk.agent.say(start.clone());
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    assert!(desk.driver.steer("are you there?".into(), Vec::new()));
    // Still running, well inside the ceiling each time.
    while desk.steered().is_empty() {
        assert!(began.elapsed() < cap * 3, "the line never went in");
        desk.agent.say(start.clone());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let waited = began.elapsed();
    assert!(
        waited >= cap.saturating_sub(Duration::from_millis(100)),
        "went in after {waited:?}"
    );
    assert_eq!(desk.steered(), ["are you there?"]);
    assert!(!desk.driver.live.compacting());
    desk.agent.say(rest);
    desk.agent.answer.add_permits(1);
    let mut rows = Vec::new();
    loop {
        match next(&mut turn).await {
            Update::Turn { .. } => break,
            update @ (Update::ToolCall { .. } | Update::ToolResult { .. }) => rows.push(update),
            _ => {}
        }
    }
    one_row(&rows, true);
}

/// A session the desk does not count (a subagent no longer counted, or one
/// never seen) that compacts, by either signal, compacts its own context:
/// it opens no activity, writes no row, holds nothing and takes no
/// briefing.
#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_on_another_session_is_that_sessions_own() {
    for (adapter, jsonl) in [
        ("claude-agent-acp 0.113.0", IDLE),
        ("claude-agent-acp 0.113.0, tool call", CLAUDE_0113_CALL),
        ("codex-acp 1.12.0, tool call", CODEX_112),
    ] {
        let (start, rest) = at_start(captured(jsonl, "completed"));
        let mut desk = open_desk("compaction-other-session", Bounds::default(), Vec::new()).await;
        desk.say("hello").await;
        desk.agent.say_on("someone-elses-session", start);
        assert!(desk.no_activity().await, "{adapter}: an activity opened");
        assert!(!desk.driver.live.compacting(), "{adapter}");
        desk.agent.say_on("someone-elses-session", rest);
        assert!(desk.no_activity().await, "{adapter}: an activity opened");
        assert_eq!(desk.asides().await, [] as [Update; 0], "{adapter}");
        assert!(
            !desk.driver.live.compacted.load(Ordering::SeqCst),
            "{adapter}"
        );
        assert_eq!(desk.say("next").await, ["next"], "{adapter}");
    }
}

/// Whether the session's record says it holds the standing briefing.
fn holds_briefing(desk: &Desk) -> bool {
    let record = lock(&desk.driver.live.record).clone();
    assert!(record.is_some(), "Claude's backend keeps a record");
    crate::driver::acp::briefing::holds(record.as_deref(), "standing")
}

/// Says `text` as a prompt the agent answers only once the test lets it,
/// as Claude's adapter answers a prompt queued behind its compaction: what
/// the agent was sent, and the turn.
async fn held(desk: &Desk, text: &str) -> (Vec<String>, mpsc::Receiver<Update>) {
    let count = lock(&desk.asked.prompted).len();
    let turn = desk
        .driver
        .prompt(text.to_string(), Vec::new(), Reach::Workspace)
        .await;
    until("the prompt is out", || {
        lock(&desk.asked.prompted).len() == count + 1
    })
    .await;
    let sent = lock(&desk.asked.prompted).last().cloned().unwrap();
    (sent, turn)
}

/// A prompt sent while the conversation compacts is queued behind the
/// compaction and is the first thing the compacted context hears: it
/// carries the briefing, and the compaction completing, or failing, does
/// not ask for it again. The record says the session holds it.
#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_sent_while_compacting_carries_the_briefing_once() {
    for (adapter, jsonl, ended) in [
        ("claude-agent-acp 0.113.0", IDLE, "completed"),
        (
            "claude-agent-acp 0.113.0, tool call",
            CLAUDE_0113_CALL,
            "completed",
        ),
        ("claude-agent-acp 0.113.0, failed", IDLE, "failed"),
        (
            "claude-agent-acp 0.113.0, tool call failed",
            CLAUDE_0113_CALL,
            "failed",
        ),
    ] {
        let (start, rest) = at_start(captured(jsonl, ended));
        let mut desk = open_desk("compaction-prompt-briefed", Bounds::default(), Vec::new()).await;
        assert_eq!(desk.say("hello").await, ["briefing", "hello"]);
        assert!(holds_briefing(&desk), "{adapter}");
        desk.agent.say(start);
        until("the compaction is seen", || desk.driver.live.compacting()).await;
        let (sent, mut turn) = held(&desk, "hold on").await;
        assert_eq!(sent, ["standing", "hold on"], "{adapter}");
        desk.agent.say(rest);
        until("the compaction ends", || {
            !desk.driver.live.compaction_runs_for_test()
        })
        .await;
        desk.agent.answer.add_permits(1);
        assert_eq!(turn_end(&mut turn).await, "end_turn");
        assert!(holds_briefing(&desk), "{adapter}: the record forgot it");
        assert_eq!(desk.say("next").await, ["next"], "{adapter}");
        let _ = desk.asides().await;
    }
}

/// An agent that answers a prompt while its compaction still runs did not
/// queue the prompt behind it, so the briefing that prompt carried is
/// summarised away with the rest: the next prompt during the compaction
/// carries it again, and so does the first one after it completes (an extra
/// briefing at most, never a missing one).
#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_answered_before_its_compaction_ends_does_not_count_as_the_briefing() {
    let (start, rest) = at_start(captured(IDLE, "completed"));
    let desk = open_desk("compaction-prompt-early", Bounds::default(), Vec::new()).await;
    desk.say("hello").await;
    desk.agent.say(start);
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    assert_eq!(desk.say("one").await, ["standing", "one"]);
    assert_eq!(desk.say("two").await, ["standing", "two"]);
    desk.agent.say(rest);
    until("the compaction ends", || {
        !desk.driver.live.compaction_runs_for_test()
    })
    .await;
    assert_eq!(desk.say("three").await, ["standing", "three"]);
    assert_eq!(desk.say("four").await, ["four"]);
}

/// Stop cancels the prompt that carried the briefing past a compaction, so
/// what the agent kept of it is not known: the compaction completing after
/// Stop briefs the next prompt again (an extra briefing at most).
#[tokio::test(flavor = "multi_thread")]
async fn a_briefed_prompt_stopped_with_its_compaction_is_briefed_again_on_a_late_completion() {
    let (start, rest) = at_start(captured(IDLE, "completed"));
    let mut desk = open_desk("compaction-prompt-stopped", Bounds::default(), Vec::new()).await;
    desk.say("hello").await;
    desk.agent.say(start);
    until("the compaction is seen", || desk.driver.live.compacting()).await;
    let (sent, mut turn) = held(&desk, "hold on").await;
    assert_eq!(sent, ["standing", "hold on"]);
    desk.driver.cancel();
    desk.agent.answer.add_permits(1);
    turn_end(&mut turn).await;
    desk.agent.say(rest);
    until("the completion is heard", || {
        desk.driver.live.compacted.load(Ordering::SeqCst)
    })
    .await;
    assert_eq!(desk.say("next").await, ["standing", "next"]);
    assert_eq!(desk.say("after").await, ["after"]);
    let _ = desk.asides().await;
}
