//! Google Antigravity's ACP server as it was recorded on 2026-11-29
//! (`tests/fixtures/acp/antigravity-acp-1.5.2-helper.jsonl`), played back to
//! the driver.

use super::*;

/// One command, one helper launched, the helper's one command, and the reply.
const HELPER: &str =
    include_str!("../../../../tests/fixtures/acp/antigravity-acp-1.5.2-helper.jsonl");

/// The session the recording was made on, which names the conversation's
/// own steps (`<session>:<step>`).
const SESSION: &str = "a1cec1b8-e146-437d-8afc-0866eca9980a";

/// The recorded updates, as they came off the wire.
fn recorded() -> Vec<Value> {
    HELPER
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["params"]["update"].clone())
        .collect()
}

/// An agent that opens the recorded session and answers a prompt with
/// `updates` and then `stop`.
fn replaying_agent(
    updates: Vec<Value>,
    stop: StopReason,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let running = agent_client_protocol::Agent
            .v1()
            .name("antigravity")
            .on_receive_request(
                async move |request: InitializeRequest, responder, _cx| {
                    responder.respond(InitializeResponse::new(request.protocol_version))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: NewSessionRequest,
                            responder: Responder<NewSessionResponse>,
                            _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new(SESSION)))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |_request: PromptRequest,
                      responder: Responder<PromptResponse>,
                      cx: ConnectionTo<Client>| {
                    let updates = updates.clone();
                    async move {
                        for update in updates {
                            cx.send_notification(RawSessionUpdate {
                                session_id: SESSION.to_string(),
                                update,
                            })?;
                        }
                        responder.respond(PromptResponse::new(stop))
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
        if let Err(error) = running {
            eprintln!("the replaying agent ended: {error}");
        }
    }
}

/// A driver for `backend` that has played the recording through one turn:
/// the turn's updates, and what it reported of subagents.
async fn played(
    backend: &str,
    updates: Vec<Value>,
    stop: StopReason,
) -> (Vec<Update>, Vec<SubagentReport>, ChildAgent) {
    let held = room(&format!("antigravity-{backend}"));
    let ada = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch(&format!("antigravity-{backend}")),
        backend.to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(replaying_agent(updates, stop));
    let mut reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&ada, client_transport()).await.unwrap();
    let mut updates = driver
        .prompt("list the folder".to_string(), Vec::new(), Reach::Workspace)
        .await;
    let mut turn = Vec::new();
    loop {
        let update = next(&mut updates).await;
        let done = matches!(update, Update::Turn { .. });
        turn.push(update);
        if done {
            break;
        }
    }
    let mut reported = Vec::new();
    while let Ok(report) = reports.try_recv() {
        reported.push(report);
    }
    (turn, reported, driver)
}

/// The results a turn wrote, by call.
fn results(turn: &[Update]) -> Vec<(String, bool, String)> {
    turn.iter()
        .filter_map(|update| match update {
            Update::ToolResult {
                call_id,
                ok,
                output,
                ..
            } => Some((call_id.clone(), *ok, output.clone())),
            _ => None,
        })
        .collect()
}

/// The listing the recorded `ls -la` wrote, with the account's name
/// replaced and its line ends as a terminal writes them made plain.
const LISTING: &str = "total 0\ndrwxr-xr-x@ 3 person  staff   96 Nov 29 17:11 .\ndrwxr-xr-x@ 5 person  staff  160 Nov 29 17:10 ..\ndrwxr-xr-x@ 3 person  staff   96 Nov 29 17:11 skills\n";

/// Antigravity puts a command's output, and the launch's few words, in
/// `rawOutput` with `content` empty: the step shows them, as a step whose
/// agent put them in `content` does.
#[tokio::test(flavor = "multi_thread")]
async fn antigravitys_results_come_from_raw_output_when_content_is_empty() {
    let (turn, _, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        recorded(),
        StopReason::EndTurn,
    )
    .await;
    let results = results(&turn);
    assert!(
        results.contains(&(format!("{SESSION}:1"), true, LISTING.to_string())),
        "the command's own output: {results:?}"
    );
    assert!(
        results.contains(&(
            format!("{SESSION}:2"),
            true,
            "Launch directory listing subagent".to_string()
        )),
        "the launch in its own words: {results:?}"
    );
}

/// The same updates from any other agent are as they were: an empty
/// `content` is an empty result, whatever `rawOutput` says.
#[tokio::test(flavor = "multi_thread")]
async fn another_agents_raw_output_is_not_its_result() {
    let (turn, _, _) = played("claude-acp", recorded(), StopReason::EndTurn).await;
    let results = results(&turn);
    assert!(!results.is_empty());
    assert!(
        results.iter().all(|(_, _, output)| output.is_empty()),
        "{results:?}"
    );
}

/// The recorded helper's step is its run's, not the turn's: the helper is
/// announced under its launch's words as its first step comes, its command
/// and output go to it, and the turn's end ends it with no word of how. The
/// launch is the desk's own kind, so the path says it started a helper.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_helper_is_a_run_its_turn_ends() {
    let (turn, reported, driver) = played(
        super::super::antigravity::ANTIGRAVITY,
        recorded(),
        StopReason::EndTurn,
    )
    .await;
    let helper = "87f1074a2b69ed68c4e454c0b7e2fb99";
    let step = format!("{helper}:1");
    let calls: Vec<(&str, &str)> = turn
        .iter()
        .filter_map(|update| match update {
            Update::ToolCall { call_id, kind, .. } => Some((call_id.as_str(), kind.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        calls.iter().all(|(call, _)| !call.starts_with(helper)),
        "none of the helper's steps in the turn: {calls:?}"
    );
    let launch = format!("{SESSION}:2");
    assert!(
        calls.contains(&(launch.as_str(), super::super::translate::SUBAGENT_LAUNCH)),
        "{calls:?}"
    );
    assert_eq!(
        reported,
        [
            SubagentReport::Started {
                child: helper.to_string(),
                kind: crate::contract::RunKind::Subagent,
                title: "Launch directory listing subagent".to_string(),
                task: String::new(),
            },
            SubagentReport::Update {
                child: helper.to_string(),
                update: Update::ToolCall {
                    call_id: step.clone(),
                    title: "ls -la".to_string(),
                    kind: "execute".to_string(),
                },
            },
            SubagentReport::Update {
                child: helper.to_string(),
                update: Update::ToolResult {
                    call_id: step,
                    ok: true,
                    output: LISTING.to_string(),
                    images: Vec::new(),
                },
            },
            SubagentReport::Unsaid {
                child: helper.to_string(),
            },
        ]
    );
    assert!(driver.live.children.lock().unwrap().is_empty());
}

/// Before any launch, a step under another trajectory is the conversation's,
/// as it always was: no helper is made up.
#[tokio::test(flavor = "multi_thread")]
async fn no_helper_is_made_up_without_a_launch() {
    let launch = format!("{SESSION}:2");
    let updates: Vec<Value> = recorded()
        .into_iter()
        .filter(|update| update["toolCallId"] != launch.as_str())
        .collect();
    let (turn, reported, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        updates,
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(reported, []);
    assert!(turn.iter().any(|update| matches!(
        update,
        Update::ToolCall { call_id, .. } if call_id.starts_with("87f1074a2b69ed68c4e454c0b7e2fb99")
    )));
}
