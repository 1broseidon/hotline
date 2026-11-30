//! Google Antigravity's ACP server as it was recorded on 2026-11-29
//! (`tests/fixtures/acp/antigravity-acp-1.5.2-helper.jsonl` and
//! `antigravity-acp-1.5.2-two-helpers-search.jsonl`), played back to the
//! driver.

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
    assert_ne!(results, []);
    assert!(
        results.iter().all(|(_, _, output)| output.is_empty()),
        "{results:?}"
    );
}

/// Another agent's call titled as Antigravity's launch is an ordinary step:
/// the title is read for Antigravity alone.
#[tokio::test(flavor = "multi_thread")]
async fn another_agents_call_titled_as_antigravitys_launch_is_not_a_helper_launch() {
    let (turn, reported, _) = played("claude-acp", recorded(), StopReason::EndTurn).await;
    let launch = format!("{SESSION}:2");
    let kinds: Vec<&str> = turn
        .iter()
        .filter_map(|update| match update {
            Update::ToolCall { call_id, kind, .. } if *call_id == launch => Some(kind.as_str()),
            _ => None,
        })
        .collect();
    assert_ne!(kinds, [] as [&str; 0]);
    assert!(
        kinds
            .iter()
            .all(|kind| *kind != super::super::translate::SUBAGENT_LAUNCH),
        "{kinds:?}"
    );
    assert_eq!(reported, []);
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

/// A turn opens runs for 32 helpers at most: past them, a step under yet
/// another trajectory is the conversation's, as an ordinary step is.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_opens_no_more_than_32_helpers() {
    let extra = |at: usize| format!("{at:032x}");
    let mut updates = recorded();
    for at in 1..=40 {
        updates.push(serde_json::json!({
            "sessionUpdate": "tool_call",
            "toolCallId": format!("{}:1", extra(at)),
            "title": "ls",
            "kind": "execute",
            "status": "in_progress",
        }));
    }
    let (turn, reported, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        updates,
        StopReason::EndTurn,
    )
    .await;
    let started = reported
        .iter()
        .filter(|report| {
            matches!(
                report,
                SubagentReport::Started {
                    kind: crate::contract::RunKind::Subagent,
                    ..
                }
            )
        })
        .count();
    assert_eq!(started, 32);
    let kept: Vec<String> = turn
        .iter()
        .filter_map(|update| match update {
            // As announced: one left open at the turn's end is written again as a run's start.
            Update::ToolCall { call_id, kind, .. }
                if call_id.ends_with(":1") && kind == "execute" =>
            {
                Some(call_id.clone())
            }
            _ => None,
        })
        .filter(|call_id| !call_id.starts_with(SESSION))
        .collect();
    let past: Vec<String> = (32..=40).map(|at| format!("{}:1", extra(at))).collect();
    assert_eq!(kept, past);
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

/// One launch that started two helpers, each of which ran one web search
/// (Mount Kenya's height, then the Rosetta Stone's year), and the reply.
const TWO_HELPERS: &str =
    include_str!("../../../../tests/fixtures/acp/antigravity-acp-1.5.2-two-helpers-search.jsonl");

/// The two-helper recording's updates, played on the same session as the
/// first: its own steps' trajectory has dashes, so it is never a helper's.
fn two_helpers() -> Vec<Value> {
    TWO_HELPERS
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["params"]["update"].clone())
        .collect()
}

const KENYA: &str = "7fba012829fc8bc34499e53bf43034f5";
const ROSETTA: &str = "dd85de16c8765424d21bb020e7b0a576";

/// The two helpers one launch started have titles a person tells apart in
/// the thread list: the first as it showed itself, under the launch's words,
/// as a lone helper is; the second with what its first step searched for.
#[tokio::test(flavor = "multi_thread")]
async fn two_helpers_from_one_launch_get_titles_a_person_can_tell_apart() {
    let (_, reported, driver) = played(
        super::super::antigravity::ANTIGRAVITY,
        two_helpers(),
        StopReason::EndTurn,
    )
    .await;
    let started: Vec<(&str, &str, &str)> = reported
        .iter()
        .filter_map(|report| match report {
            SubagentReport::Started {
                child, title, task, ..
            } => Some((child.as_str(), title.as_str(), task.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        started,
        [
            (KENYA, "height of Mount Kenya", ""),
            (ROSETTA, "Rosetta Stone discovery year", ""),
        ]
    );
    let unsaid = reported
        .iter()
        .filter(|report| matches!(report, SubagentReport::Unsaid { .. }))
        .count();
    assert_eq!(unsaid, 2, "the turn's end ends both: {reported:?}");
    assert!(driver.live.children.lock().unwrap().is_empty());
}

/// Each helper's `Running search_web` step shows its query and reads as a
/// web search, with the answer it brought back as its result.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_web_search_shows_its_query_and_reads_as_a_web_search() {
    let (_, reported, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        two_helpers(),
        StopReason::EndTurn,
    )
    .await;
    let step = |helper: &str| {
        reported.iter().find_map(|report| match report {
            SubagentReport::Update {
                child,
                update: Update::ToolCall { title, kind, .. },
            } if child == helper => Some((title.clone(), kind.clone())),
            _ => None,
        })
    };
    for (helper, query) in [
        (KENYA, "height of Mount Kenya"),
        (ROSETTA, "Rosetta Stone discovery year"),
    ] {
        let (title, kind) = step(helper).unwrap_or_else(|| panic!("{helper}: {reported:?}"));
        assert_eq!(title, format!("Search \"{query}\""));
        assert_eq!(
            crate::glance::step_said(&title, &kind, None).one,
            "Searched the web"
        );
    }
    let answered = reported.iter().any(|report| {
        matches!(
            report,
            SubagentReport::Update {
                child,
                update: Update::ToolResult { ok: true, output, .. },
            } if child == ROSETTA && output.starts_with("The Rosetta Stone was discovered in **1799**")
        )
    });
    assert!(answered, "{reported:?}");
}

/// Another agent's call titled `Running search_web` is written as it came.
#[tokio::test(flavor = "multi_thread")]
async fn another_agents_call_titled_as_antigravitys_web_search_is_as_it_came() {
    let (turn, _, _) = played("claude-acp", two_helpers(), StopReason::EndTurn).await;
    let step = format!("{KENYA}:1");
    let calls: Vec<(&str, &str)> = turn
        .iter()
        .filter_map(|update| match update {
            Update::ToolCall {
                call_id,
                title,
                kind,
            } if *call_id == step => Some((title.as_str(), kind.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(calls, [("Running search_web", "search")]);
}

/// The words Antigravity's server ended a turn with on a desk's tape on
/// 2026-11-20, before `refusal`, as message chunks of the size it streams.
fn quota_said(text: &str) -> Vec<Value> {
    text.as_bytes()
        .chunks(40)
        .map(|piece| {
            serde_json::json!({
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": String::from_utf8(piece.to_vec()).unwrap()},
            })
        })
        .collect()
}

const QUOTA: &str = "Usage Limit Reached\n\nYou have reached your current quota for this period. Your limit will reset in 3 hours, 53 minutes.";

/// A turn refused after the server's quota message publishes the plan's
/// limit as reached, until 3 hours 53 minutes after the message came, the
/// way Claude's refusal is published; the message itself stays the agent's
/// words in the turn.
#[tokio::test(flavor = "multi_thread")]
async fn antigravitys_quota_message_and_refusal_say_the_limit_is_reached_until_its_reset() {
    let before = crate::session::now_ms();
    let (turn, _, driver) = played(
        super::super::antigravity::ANTIGRAVITY,
        quota_said(QUOTA),
        StopReason::Refusal,
    )
    .await;
    let after = crate::session::now_ms();
    assert!(
        turn.iter().any(|update| matches!(
            update,
            Update::Message { kind: MessageKind::Agent, text, .. } if text == QUOTA
        )),
        "the harness's own words: {turn:?}"
    );
    let plan = driver.live.session.lock().unwrap().info.plan_usage.clone();
    let window = plan
        .as_ref()
        .and_then(|plan| plan.windows.first())
        .cloned()
        .unwrap_or_else(|| panic!("no window: {plan:?}"));
    assert_eq!(window.status, crate::contract::PlanStatus::Limited);
    assert_eq!(window.kind, super::super::antigravity::QUOTA_WINDOW);
    assert_eq!(window.window_minutes, None, "its length is not known");
    let delay = (3 * 3600 + 53 * 60) * 1000;
    let resets = window.resets_at.unwrap();
    assert!(
        (before + delay..=after + delay).contains(&resets),
        "{resets} from {before}..{after}"
    );
}

/// Anything short of the whole message, or the message without a refusal,
/// is the agent's own words and leaves the plan alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_without_the_whole_quota_message_leaves_the_plan_alone() {
    for (said, stop) in [
        (
            "Usage Limit Reached\n\nYou have reached your current quota for this period.",
            StopReason::Refusal,
        ),
        ("I can't help with that.", StopReason::Refusal),
        (QUOTA, StopReason::EndTurn),
    ] {
        let (_, _, driver) = played(
            super::super::antigravity::ANTIGRAVITY,
            quota_said(said),
            stop,
        )
        .await;
        assert_eq!(
            driver.live.session.lock().unwrap().info.plan_usage,
            None,
            "{said:?} {stop:?}"
        );
    }
    // Another agent's words are never read for it.
    let (_, _, driver) = played("claude-acp", quota_said(QUOTA), StopReason::Refusal).await;
    assert_eq!(driver.live.session.lock().unwrap().info.plan_usage, None);
}

/// Two commands in Antigravity's default mode, allowed at once: `sleep 20;
/// echo done`, which the server moved to the background and closed inside
/// the turn, and `cat`, which the agent stopped itself and the server never
/// closed; then two file reads closed in the same millisecond, and the reply.
const LEFT_OPEN: &str =
    include_str!("../../../../tests/fixtures/acp/antigravity-acp-1.5.2-command-left-open.jsonl");

fn left_open() -> Vec<Value> {
    LEFT_OPEN
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["params"]["update"].clone())
        .collect()
}

const SLEEP: &str = "9b0d9dd1d57a497e9c478775372679f9";
const CAT: &str = "9fb5c6b85188436391aa5ef2bfd6b565";
const READ: &str = "272a7545-638c-4b05-821f-7925e540df59:8";

/// What a turn wrote of one call, in order: each line's kind, and each
/// result as whether it was ok and its output.
fn written(turn: &[Update], call: &str) -> Vec<String> {
    turn.iter()
        .filter_map(|update| match update {
            Update::ToolCall { call_id, kind, .. } if call_id == call => Some(kind.clone()),
            Update::ToolResult {
                call_id,
                ok,
                output,
                ..
            } if call_id == call => Some(format!("{ok} {output:?}")),
            _ => None,
        })
        .collect()
}

/// The recorded `cat` still open as the turn ends is the start of a command
/// run, which its step says, and not a step failed with nothing in it; the
/// run is its command line and ends with no word of how, as the server never
/// says. The `sleep` the server closed inside its turn stays a command.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_command_open_at_its_turns_end_is_a_background_run_and_not_a_failed_step() {
    let (turn, reported, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        left_open(),
        StopReason::EndTurn,
    )
    .await;
    let background = super::super::translate::BACKGROUND_COMMAND;
    assert_eq!(
        written(&turn, CAT),
        ["execute", "execute", background, "true \"\""]
    );
    assert_eq!(
        crate::glance::step_said("cat", background, None).one,
        "Started a command"
    );
    assert_eq!(
        written(&turn, SLEEP),
        ["execute", "execute", "true \"done\\n\""]
    );
    assert!(matches!(turn.last(), Some(Update::Turn { .. })));
    assert_eq!(
        reported,
        [
            SubagentReport::Started {
                child: CAT.to_string(),
                kind: crate::contract::RunKind::Shell,
                title: "cat".to_string(),
                task: "cat".to_string(),
            },
            SubagentReport::Unsaid {
                child: CAT.to_string(),
            },
        ]
    );
}

/// The same recording from Claude's adapter leaves the open call as it
/// always did, for the turn's end to fail: no run, no result.
#[tokio::test(flavor = "multi_thread")]
async fn a_claude_call_open_at_its_turns_end_still_fails_as_before() {
    let (turn, reported, _) = played("claude-acp", left_open(), StopReason::EndTurn).await;
    assert_eq!(written(&turn, CAT), ["execute", "execute"]);
    assert_eq!(reported, []);
}

/// An Antigravity file read still open as its turn ends is left as it was,
/// for the turn's end to fail: only a command becomes a run.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_file_read_open_at_its_turns_end_is_unchanged() {
    let updates: Vec<Value> = left_open()
        .into_iter()
        .filter(|update| !(update["toolCallId"] == READ && update["status"] == "completed"))
        .collect();
    let (turn, reported, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        updates,
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(written(&turn, READ), ["read"]);
    assert!(
        reported.iter().all(|report| match report {
            SubagentReport::Started { child, .. } | SubagentReport::Unsaid { child } =>
                child == CAT,
            _ => false,
        }),
        "{reported:?}"
    );
}

/// An agent that plays `updates`, holds the prompt until it is told to stop,
/// then closes `CAT` as failed with nothing in it and answers `cancelled`, as
/// the server did when it was stopped mid command (`session/cancel`).
fn stopped_agent(updates: Vec<Value>) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let stop = Arc::new(tokio::sync::Notify::new());
        let stopping = stop.clone();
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
                    let stop = stop.clone();
                    async move {
                        for update in updates {
                            cx.send_notification(RawSessionUpdate {
                                session_id: SESSION.to_string(),
                                update,
                            })?;
                        }
                        let said = cx.clone();
                        cx.spawn(async move {
                            stop.notified().await;
                            said.send_notification(RawSessionUpdate {
                                session_id: SESSION.to_string(),
                                update: serde_json::json!({
                                    "sessionUpdate": "tool_call_update",
                                    "toolCallId": CAT,
                                    "status": "failed",
                                }),
                            })?;
                            responder.respond(PromptResponse::new(StopReason::Cancelled))
                        })?;
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_notification(
                move |_notification: CancelNotification, _cx| {
                    let stopping = stopping.clone();
                    async move {
                        stopping.notify_one();
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .connect_to(transport)
            .await;
        if let Err(error) = running {
            eprintln!("the stopped agent ended: {error}");
        }
    }
}

/// Stopped while `cat` runs, an Antigravity turn ends its open command as it
/// always has: failed as the server closes it, and no run.
#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_an_antigravity_turns_open_command_as_it_always_has() {
    let held = room("antigravity-stopped");
    let ada = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch("antigravity-stopped"),
        super::super::antigravity::ANTIGRAVITY.to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    let running: Vec<Value> = left_open()
        .into_iter()
        .take_while(|update| update["toolCallId"] != READ)
        .collect();
    tokio::spawn(stopped_agent(running));
    let mut reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&ada, client_transport()).await.unwrap();
    let mut updates = driver
        .prompt("run them".to_string(), Vec::new(), Reach::Workspace)
        .await;
    let mut turn = Vec::new();
    let mut stopped = false;
    loop {
        let update = next(&mut updates).await;
        let done = matches!(update, Update::Turn { .. });
        let cat = matches!(&update, Update::ToolCall { call_id, .. } if call_id == CAT);
        turn.push(update);
        if done {
            break;
        }
        if cat && !stopped {
            stopped = true;
            driver.cancel();
        }
    }
    assert!(stopped);
    assert_eq!(written(&turn, CAT), ["execute", "execute", "false \"\""]);
    assert!(matches!(
        turn.last(),
        Some(Update::Turn { stop_reason, .. }) if stop_reason == "cancelled"
    ));
    assert_eq!(reports.try_recv().ok(), None);
}
