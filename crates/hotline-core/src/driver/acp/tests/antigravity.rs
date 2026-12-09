//! Google Antigravity's ACP server as it was recorded on 2026-11-29
//! (`tests/fixtures/acp/antigravity-acp-1.5.2-helper.jsonl`,
//! `antigravity-acp-1.5.2-two-helpers-search.jsonl` and
//! `antigravity-acp-1.5.2-commands.jsonl`), played back to the driver.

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

/// One prompt as the agent answers it: what the desk's endpoint answers the
/// turn's calls as the prompt comes, `(tool, answer)` in the order they came,
/// then the turn's updates.
type Played = (Vec<(String, String)>, Vec<Value>);

/// The desk's endpoint, for the agent to call once the session is open.
type Endpoint = Arc<std::sync::OnceLock<Arc<crate::mcp::server::EndpointUse>>>;

/// An agent that opens the recorded session and answers each prompt with the
/// next of `turns`, then `stop`; a prompt past them with nothing but `stop`.
fn replaying_agent(
    turns: Vec<Played>,
    stop: StopReason,
    endpoint: Endpoint,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    let turns = Arc::new(Mutex::new(std::collections::VecDeque::from(turns)));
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
                    let (answers, updates) = turns.lock().unwrap().pop_front().unwrap_or_default();
                    let endpoint = endpoint.clone();
                    async move {
                        if let Some(used) = endpoint.get() {
                            let mut kept = used.answers.lock().unwrap();
                            for (tool, text) in answers {
                                kept.answered(&tool, true, text, Vec::new());
                            }
                        }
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
    played_answered(backend, &[], updates, stop).await
}

/// [`played`], the desk's endpoint answering `answers` as the prompt comes.
async fn played_answered(
    backend: &str,
    answers: &[(&str, &str)],
    updates: Vec<Value>,
    stop: StopReason,
) -> (Vec<Update>, Vec<SubagentReport>, ChildAgent) {
    let (mut turns, reported, driver) =
        played_turns(backend, vec![(answered(answers), updates)], stop).await;
    (turns.remove(0), reported, driver)
}

/// The endpoint's answers as [`Played`] carries them.
fn answered(answers: &[(&str, &str)]) -> Vec<(String, String)> {
    answers
        .iter()
        .map(|(tool, text)| ((*tool).to_string(), (*text).to_string()))
        .collect()
}

/// A driver for `backend` that has played `turns` one prompt each: each
/// turn's updates, and what it reported of subagents over them all.
async fn played_turns(
    backend: &str,
    turns: Vec<Played>,
    stop: StopReason,
) -> (Vec<Vec<Update>>, Vec<SubagentReport>, ChildAgent) {
    let held = room(&format!("antigravity-{backend}"));
    let ada = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch(&format!("antigravity-{backend}")),
        backend.to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    let endpoint = Endpoint::default();
    let prompts = turns.len();
    tokio::spawn(replaying_agent(turns, stop, endpoint.clone()));
    let mut reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&ada, client_transport()).await.unwrap();
    if let Some(used) = driver.live.hotline_use.lock().unwrap().clone() {
        let _ = endpoint.set(used);
    }
    let mut played = Vec::new();
    for _ in 0..prompts {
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
        played.push(turn);
    }
    let mut reported = Vec::new();
    while let Ok(report) = reports.try_recv() {
        reported.push(report);
    }
    (played, reported, driver)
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

/// Two commands as a teammate that asks first ran them: one that listed the
/// folder, and one that wrote to stderr and exited 1, which the server marks
/// `completed` all the same.
const COMMANDS: &str =
    include_str!("../../../../tests/fixtures/acp/antigravity-acp-1.5.2-commands.jsonl");

fn commands() -> Vec<Value> {
    COMMANDS
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["params"]["update"].clone())
        .collect()
}

/// The recorded command that exited 1 is a failed step showing what it
/// wrote; the one that exited 0 is a success. Another agent's are as they came.
#[tokio::test(flavor = "multi_thread")]
async fn a_recorded_antigravity_command_that_exited_1_is_a_failed_step_with_its_output() {
    let (turn, _, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        commands(),
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(
        results(&turn),
        [
            (
                "365e36e208df4cfab7221e4cf3c4fb3a".to_string(),
                true,
                "/work/agy\nperson\nskills\n".to_string()
            ),
            (
                "fb12eb47910a4d378a697a60db8656e9".to_string(),
                false,
                "this-went-to-stderr\n".to_string()
            ),
        ]
    );
    let (turn, _, _) = played("claude-acp", commands(), StopReason::EndTurn).await;
    assert!(
        results(&turn).iter().all(|(_, ok, _)| *ok),
        "{:?}",
        results(&turn)
    );
}

/// Three tools of another MCP server (`probe`: an echo, an image, a failure)
/// and the desk's `activity`, as Antigravity reported them.
const MCP: &str = include_str!("../../../../tests/fixtures/acp/antigravity-acp-1.5.2-mcp.jsonl");

fn mcp() -> Vec<Value> {
    MCP.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["params"]["update"].clone())
        .collect()
}

/// The kind each call of a turn was announced under, by call, once each.
fn kinds(turn: &[Update]) -> Vec<(String, String)> {
    let mut kinds: Vec<(String, String)> = Vec::new();
    for update in turn {
        if let Update::ToolCall { call_id, kind, .. } = update
            && !kinds.iter().any(|(known, _)| known == call_id)
        {
            kinds.push((call_id.clone(), kind.clone()));
        }
    }
    kinds
}

/// The desk's own tool, called through Antigravity, is the desk's kind as
/// Claude's and Codex's are, so the path reads it as the desk's step; another
/// server's tools are ordinary steps.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_call_of_a_desk_tool_is_the_desks_kind_and_another_servers_is_not() {
    let step = |at: u32| format!("ec1da4dc-cf67-44d0-abdf-5ab0be6da6b6:{at}");
    let (turn, _, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        mcp(),
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(
        kinds(&turn),
        [
            (step(6), "other".to_string()),
            (step(7), "other".to_string()),
            (step(8), "other".to_string()),
            (step(9), "mcp__hotline__activity".to_string()),
        ]
    );
    // Every line of the desk's step keeps the kind, its result's too.
    assert!(turn.iter().all(|update| match update {
        Update::ToolCall { call_id, kind, .. } if *call_id == step(9) =>
            kind == "mcp__hotline__activity",
        _ => true,
    }));
    assert_eq!(
        crate::glance::step_said("hotline_activity", "mcp__hotline__activity", None).key,
        "activity"
    );
    // Read for Antigravity alone: the same `_meta` from another agent names nothing.
    let (turn, _, _) = played("claude-acp", mcp(), StopReason::EndTurn).await;
    assert!(
        kinds(&turn).iter().all(|(_, kind)| kind == "other"),
        "{:?}",
        kinds(&turn)
    );
}

/// The desk's `activity` step shows what the desk's endpoint answered it, as
/// Claude's does, not Antigravity's "Hotline activity"; another server's
/// tool keeps Antigravity's words, whatever the desk answered a tool of the
/// same name.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_desk_tools_step_shows_the_desks_answer_and_never_another_calls() {
    let step = |at: u32| format!("ec1da4dc-cf67-44d0-abdf-5ab0be6da6b6:{at}");
    let (turn, _, _) = played_answered(
        super::super::antigravity::ANTIGRAVITY,
        &[
            ("activity", "Nothing is running."),
            ("echo_text", "echo: desk"),
        ],
        mcp(),
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(
        results(&turn),
        [
            (step(6), true, "Probe echo text".to_string()),
            (step(7), true, "Probe make image".to_string()),
            (
                step(8),
                false,
                "Error in MCP tool execution: probe failure: this tool always fails".to_string()
            ),
            (step(9), true, "Nothing is running.".to_string()),
        ]
    );
}

/// Two answers kept for the one tool could each be the step's, so it keeps
/// Antigravity's words; with none kept it does too.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_desk_tools_step_keeps_antigravitys_words_unless_one_answer_is_its_own() {
    for answers in [
        &[] as &'static [(&str, &str)],
        &[
            ("activity", "Nothing is running."),
            ("activity", "One command runs."),
        ],
    ] {
        let (turn, _, _) = played_answered(
            super::super::antigravity::ANTIGRAVITY,
            answers,
            mcp(),
            StopReason::EndTurn,
        )
        .await;
        assert_eq!(
            activity(&turn),
            Some((true, "Hotline activity".to_string())),
            "{answers:?}"
        );
    }
    // Another agent's step is never given the desk's answer this way.
    let (turn, _, _) = played_answered(
        "claude-acp",
        &[("activity", "Nothing is running.")],
        mcp(),
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(
        activity(&turn),
        Some((true, "Hotline activity".to_string()))
    );
}

/// The desk's `activity` step of a turn, whether ok and what it shows.
fn activity(turn: &[Update]) -> Option<(bool, String)> {
    results(turn)
        .into_iter()
        .find(|(call, _, _)| call.ends_with(":9"))
        .map(|(_, ok, output)| (ok, output))
}

/// The recorded MCP turn without its `activity` step.
fn mcp_without_activity() -> Vec<Value> {
    mcp()
        .into_iter()
        .filter(|update| !update["toolCallId"].as_str().unwrap().ends_with(":9"))
        .collect()
}

/// An answer the desk gave in one turn that no step took is not the step of
/// a later turn's: that step keeps Antigravity's words.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_kept_in_one_turn_is_never_taken_by_a_step_of_the_next() {
    let (turns, _, driver) = played_turns(
        super::super::antigravity::ANTIGRAVITY,
        vec![
            (
                answered(&[("activity", "Nothing is running.")]),
                mcp_without_activity(),
            ),
            (Vec::new(), mcp()),
        ],
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(activity(&turns[0]), None);
    assert_eq!(
        activity(&turns[1]),
        Some((true, "Hotline activity".to_string()))
    );
    let used = driver.live.hotline_use.lock().unwrap().clone().unwrap();
    assert_eq!(used.answers.lock().unwrap().take("activity", true), None);
}

/// Past 32 answers no step took, a turn gives none out; the next turn does
/// again.
#[tokio::test(flavor = "multi_thread")]
async fn after_32_answers_no_step_took_the_next_turn_shows_the_desks_answer_again() {
    let mut many: Vec<(String, String)> = (0..33)
        .map(|at| (format!("tool{at}"), "kept".to_string()))
        .collect();
    many.push(("activity".to_string(), "Nothing is running.".to_string()));
    let (turns, _, _) = played_turns(
        super::super::antigravity::ANTIGRAVITY,
        vec![
            (many, mcp()),
            (answered(&[("activity", "One command runs.")]), mcp()),
        ],
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(
        activity(&turns[0]),
        Some((true, "Hotline activity".to_string()))
    );
    assert_eq!(
        activity(&turns[1]),
        Some((true, "One command runs.".to_string()))
    );
}

/// Another agent's endpoint keeps nothing, whatever its calls say.
#[tokio::test(flavor = "multi_thread")]
async fn another_agents_endpoint_keeps_no_answer() {
    let (_, _, driver) = played_answered(
        "claude-acp",
        &[("activity", "Nothing is running.")],
        mcp_without_activity(),
        StopReason::EndTurn,
    )
    .await;
    let used = driver.live.hotline_use.lock().unwrap().clone().unwrap();
    let mut answers = used.answers.lock().unwrap();
    answers.answered("activity", true, "One command runs.".into(), Vec::new());
    assert_eq!(answers.take("activity", true), None);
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

/// What a teammate that asks first was asked to allow: a file created, a
/// file edited, a command, and a page fetched, each its `tool_call` and its
/// `session/request_permission` as they came.
const ASKS: &str = include_str!("../../../../tests/fixtures/acp/antigravity-acp-1.5.2-asks.jsonl");

/// An agent that answers a prompt by playing `script`, lines as [`ASKS`]'s:
/// each request waits for its answer before the next line, as the server's
/// tool does, and what it was answered goes in `outcomes`.
fn asking_agent(
    script: String,
    outcomes: Arc<Mutex<Vec<Value>>>,
    endpoint: Endpoint,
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
                    let script = script.clone();
                    let outcomes = outcomes.clone();
                    let endpoint = endpoint.clone();
                    async move {
                        let asking = cx.clone();
                        cx.spawn(async move {
                            for line in script.lines() {
                                let line: Value = serde_json::from_str(line).unwrap();
                                // The desk's endpoint answers a call of this tool now.
                                if let Some(tool) = line["desk"].as_str() {
                                    if let Some(used) = endpoint.get() {
                                        used.answers.lock().unwrap().answered(
                                            tool,
                                            true,
                                            "Posted.".into(),
                                            Vec::new(),
                                        );
                                    }
                                    continue;
                                }
                                let mut params = line["params"].clone();
                                params["sessionId"] = SESSION.into();
                                if line["method"] == "session/update" {
                                    asking.send_notification(RawSessionUpdate {
                                        session_id: SESSION.to_string(),
                                        update: params["update"].clone(),
                                    })?;
                                } else {
                                    let request: RequestPermissionRequest =
                                        serde_json::from_value(params).unwrap();
                                    let answered = asking.send_request(request).block_task().await;
                                    if let Ok(answer) = answered {
                                        outcomes
                                            .lock()
                                            .unwrap()
                                            .push(serde_json::to_value(answer.outcome).unwrap());
                                    }
                                }
                            }
                            responder.respond(PromptResponse::new(StopReason::EndTurn))
                        })?;
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
        if let Err(error) = running {
            eprintln!("the asking agent ended: {error}");
        }
    }
}

/// The options of a card, as the card offers them.
type Offered = [crate::contract::PermissionOption];

/// The cards `backend`'s driver raised for `script`, each answered with the
/// option `pick` chose: its title, and its options' names in the card's
/// order; and what the agent was answered, request by request.
async fn asked(
    backend: &str,
    script: &str,
    pick: fn(&Offered) -> String,
) -> (Vec<(String, Vec<String>)>, Vec<Value>) {
    let (cards, outcomes, _) = asked_noting(backend, script, pick).await;
    (cards, outcomes)
}

/// [`asked`], and the notices the turn wrote.
async fn asked_noting(
    backend: &str,
    script: &str,
    pick: fn(&Offered) -> String,
) -> (Vec<(String, Vec<String>)>, Vec<Value>, Vec<String>) {
    let held = room(&format!("antigravity-asks-{backend}"));
    let ada = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch(&format!("antigravity-asks-{backend}")),
        backend.to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    let outcomes = Arc::new(Mutex::new(Vec::new()));
    let endpoint = Endpoint::default();
    tokio::spawn(asking_agent(
        script.to_string(),
        outcomes.clone(),
        endpoint.clone(),
    ));
    driver.handshake(&ada, client_transport()).await.unwrap();
    if let Some(used) = driver.live.hotline_use.lock().unwrap().clone() {
        let _ = endpoint.set(used);
    }
    let mut updates = driver
        .prompt("make the files".to_string(), Vec::new(), Reach::Workspace)
        .await;
    let mut cards = Vec::new();
    let mut notices = Vec::new();
    loop {
        match next(&mut updates).await {
            Update::Notice { text, .. } => notices.push(text),
            Update::Permission {
                request_id,
                title,
                options,
            } => {
                assert!(driver.answer_permission(&request_id, &pick(&options)));
                cards.push((
                    title,
                    options.into_iter().map(|option| option.name).collect(),
                ));
            }
            Update::Turn { .. } => break,
            _ => {}
        }
    }
    let outcomes = outcomes.lock().unwrap().clone();
    (cards, outcomes, notices)
}

/// A card's single approval.
fn allow_once(options: &Offered) -> String {
    options
        .iter()
        .find(|option| option.kind.as_deref() == Some("allow_once"))
        .unwrap()
        .option_id
        .clone()
}

/// The cards `backend`'s driver raised for [`ASKS`], each answered with its
/// single approval.
async fn cards(backend: &str) -> Vec<(String, Vec<String>)> {
    asked(backend, ASKS, allow_once).await.0
}

/// The agent's answer for an option it offered.
fn selected(option_id: &str) -> Value {
    serde_json::json!({"outcome": "selected", "optionId": option_id})
}

/// Each card says what it asks as the desk says Claude's: the file written
/// or edited, the command, the address fetched, never the server's own
/// `Run <tool>?`; it offers the single approval, then the refusal, and never
/// the standing one, whose scope the card cannot say. The server is answered
/// with the option picked, by its own id.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_card_says_what_it_asks_and_offers_the_single_approval_but_never_the_standing_one()
 {
    let two = || vec!["Allow".to_string(), "Deny".to_string()];
    let (cards, outcomes) = asked(super::super::antigravity::ANTIGRAVITY, ASKS, allow_once).await;
    assert_eq!(
        cards,
        [
            ("Write hello.txt".to_string(), two()),
            ("Edit notes.txt".to_string(), two()),
            ("Run rm old.txt".to_string(), two()),
            ("Fetch example.com — https://example.com".to_string(), two()),
        ]
    );
    assert_eq!(outcomes, vec![selected("allow"); 4]);
}

/// A fetch's request offering `options`, as [`ASKS`] carries one, under its
/// own call.
fn fetch_offering(call: &str, options: Value) -> String {
    let mut lines: Vec<Value> = ASKS
        .lines()
        .skip(6)
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    lines[0]["params"]["update"]["toolCallId"] = call.into();
    lines[1]["params"]["toolCall"]["toolCallId"] = call.into();
    lines[1]["params"]["options"] = options;
    lines
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A request whose only approval is the standing one is a card the person
/// can only refuse: its own Deny when the server offered nothing else, which
/// answers the server `cancelled`. Another agent's standing approval is
/// offered as it came.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_request_offering_only_the_standing_approval_can_only_be_refused() {
    let always = serde_json::json!({"optionId": "allow_always", "name": "Allow Always (risky)", "kind": "allow_always"});
    let deny = serde_json::json!({"optionId": "deny", "name": "Deny", "kind": "reject_once"});
    let script = [
        fetch_offering("fetch-1", serde_json::json!([always, deny])),
        fetch_offering("fetch-2", serde_json::json!([always])),
    ]
    .join("\n");
    let first = |options: &Offered| options[0].option_id.clone();
    let (cards, outcomes) = asked(super::super::antigravity::ANTIGRAVITY, &script, first).await;
    let deny_only = || vec!["Deny".to_string()];
    let fetch = "Fetch example.com — https://example.com".to_string();
    assert_eq!(cards, [(fetch.clone(), deny_only()), (fetch, deny_only())]);
    assert_eq!(
        outcomes,
        [
            selected("deny"),
            serde_json::json!({"outcome": "cancelled"})
        ]
    );
    let (cards, outcomes) = asked("claude-acp", &script, first).await;
    assert_eq!(
        cards[0].1,
        ["Allow Always (risky)".to_string(), "Deny".to_string()]
    );
    assert_eq!(outcomes[0], selected("allow_always"));
}

/// An answer naming an option an Antigravity card did not offer, the
/// standing approval it withheld among them, is a refusal.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_naming_the_withheld_standing_approval_is_a_refusal() {
    let (_, outcomes) = asked(
        super::super::antigravity::ANTIGRAVITY,
        &ASKS.lines().skip(4).collect::<Vec<_>>().join("\n"),
        |_| "allow_always".to_string(),
    )
    .await;
    assert_eq!(
        outcomes,
        vec![serde_json::json!({"outcome": "cancelled"}); 2]
    );
}

/// Another agent's requests in the same shapes are described and ordered as
/// they always were, its standing approval offered.
#[tokio::test(flavor = "multi_thread")]
async fn another_agents_card_in_antigravitys_shapes_is_as_it_was() {
    let as_sent = || {
        vec![
            "Allow Always (risky)".to_string(),
            "Allow".to_string(),
            "Deny".to_string(),
        ]
    };
    let two = || vec!["Allow".to_string(), "Deny".to_string()];
    assert_eq!(
        cards("claude-acp").await,
        [
            ("Run client_create_file? — hello.txt".to_string(), two()),
            ("Run client_edit_file? — notes.txt".to_string(), two()),
            ("rm old.txt".to_string(), as_sent()),
            ("Run read_url_content?".to_string(), as_sent()),
        ]
    );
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
/// then, when `closes`, closes `CAT` as failed with nothing in it, as the
/// server did when it was stopped mid command (`session/cancel`), and answers
/// `cancelled`. A later prompt it answers at once.
fn stopped_agent(
    updates: Vec<Value>,
    closes: bool,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let stop = Arc::new(tokio::sync::Notify::new());
        let stopping = stop.clone();
        let prompts = Arc::new(AtomicUsize::new(0));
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
                    let first = prompts.fetch_add(1, Ordering::SeqCst) == 0;
                    async move {
                        if !first {
                            return responder.respond(PromptResponse::new(StopReason::EndTurn));
                        }
                        for update in updates {
                            cx.send_notification(RawSessionUpdate {
                                session_id: SESSION.to_string(),
                                update,
                            })?;
                        }
                        let said = cx.clone();
                        cx.spawn(async move {
                            stop.notified().await;
                            if closes {
                                said.send_notification(RawSessionUpdate {
                                    session_id: SESSION.to_string(),
                                    update: serde_json::json!({
                                        "sessionUpdate": "tool_call_update",
                                        "toolCallId": CAT,
                                        "status": "failed",
                                    }),
                                })?;
                            }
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

/// A driver's Antigravity turn stopped while `cat` runs, the server closing
/// it when `closes`, then `more` turns the agent answers at once: each turn's
/// updates, and what was reported of runs over them all.
async fn stopped(closes: bool, more: usize) -> (Vec<Vec<Update>>, Vec<SubagentReport>) {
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
    tokio::spawn(stopped_agent(running, closes));
    let mut reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&ada, client_transport()).await.unwrap();
    let mut turns = Vec::new();
    for _ in 0..=more {
        let mut updates = driver
            .prompt("run them".to_string(), Vec::new(), Reach::Workspace)
            .await;
        let mut turn = Vec::new();
        let mut stopped = !turns.is_empty();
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
        turns.push(turn);
    }
    let mut reported = Vec::new();
    while let Ok(report) = reports.try_recv() {
        reported.push(report);
    }
    (turns, reported)
}

/// Stopped while `cat` runs, an Antigravity turn ends its open command as it
/// always has: failed as the server closes it, and no run.
#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_an_antigravity_turns_open_command_as_it_always_has() {
    let (turns, reported) = stopped(true, 0).await;
    let turn = &turns[0];
    assert_eq!(written(turn, CAT), ["execute", "execute", "false \"\""]);
    assert!(matches!(
        turn.last(),
        Some(Update::Turn { stop_reason, .. }) if stop_reason == "cancelled"
    ));
    assert_eq!(reported, []);
}

/// A command a stopped turn left open, which the server never closed, is no
/// later turn's: the next turn's end makes no run of it, and leaves its step
/// alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_a_stopped_turn_left_open_is_made_no_run_by_the_next_turns_end() {
    let (turns, reported) = stopped(false, 1).await;
    assert_eq!(written(&turns[0], CAT), ["execute", "execute"]);
    assert_eq!(written(&turns[1], CAT), [] as [String; 0]);
    assert!(matches!(
        turns[1].last(),
        Some(Update::Turn { stop_reason, .. }) if stop_reason == "end_turn"
    ));
    assert_eq!(reported, []);
}

/// A turn leaves 32 commands open at most, as it opens helpers: the 33rd is
/// left to end as any open call does, failed with nothing in it, and no run.
#[tokio::test(flavor = "multi_thread")]
async fn the_33rd_command_a_turn_leaves_open_ends_as_an_open_call_always_has() {
    let call = |at: usize| format!("{SESSION}:{}", 100 + at);
    let updates: Vec<Value> = (0..33)
        .map(|at| {
            serde_json::json!({
                "sessionUpdate": "tool_call",
                "toolCallId": call(at),
                "title": format!("sleep {at}"),
                "kind": "execute",
                "status": "in_progress",
            })
        })
        .collect();
    let (turn, reported, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        updates,
        StopReason::EndTurn,
    )
    .await;
    let background = super::super::translate::BACKGROUND_COMMAND;
    assert_eq!(
        written(&turn, &call(0)),
        ["execute", background, "true \"\""]
    );
    assert_eq!(written(&turn, &call(32)), ["execute"]);
    let started: Vec<&str> = reported
        .iter()
        .filter_map(|report| match report {
            SubagentReport::Started { child, .. } => Some(child.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(started.len(), 32);
    assert!(!started.contains(&call(32).as_str()), "{started:?}");
}

/// A turn of `agy acp` 1.5.27 (2026-12-08), driven by a stand-in model
/// through `AGY_LLM_GATEWAY_URL` with a stand-in desk server: a desk tool
/// listed to load up front, a command, one that exited 3, a launch of a
/// helper that said only words, a file written, and the reply.
const AGY_TURN: &str =
    include_str!("../../../../tests/fixtures/acp/antigravity-agy-1.5.27-turn.jsonl");

/// One launch of a helper that ran a command and called a desk tool, on the
/// same `agy acp`.
const AGY_HELPER: &str =
    include_str!("../../../../tests/fixtures/acp/antigravity-agy-1.5.27-helper.jsonl");

fn updates_of(recording: &str) -> Vec<Value> {
    recording
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["params"]["update"].clone())
        .collect()
}

/// `agy acp`'s calls read as the packaged server's did: the desk's tool is
/// the desk's kind, the launch a launch, the commands commands with their
/// output, the one that exited 3 a failed step, and the write an edit.
/// Another agent's calls in the same shapes are as they came.
#[tokio::test(flavor = "multi_thread")]
async fn agys_turn_reads_as_the_packaged_servers_did() {
    let (turn, _, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        updates_of(AGY_TURN),
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(
        kinds(&turn),
        [
            (
                "8ced3896-1bb0-41fb-8fec-6ba3b6686c6e".to_string(),
                "mcp__hotline__post_to_chat".to_string()
            ),
            (
                "cebaf742-d63f-4126-84da-f733cfd61f20".to_string(),
                "execute".to_string()
            ),
            (
                "015ce654-2632-47e0-a779-256c4beba0bd".to_string(),
                "execute".to_string()
            ),
            (
                "b283fad9-ba2d-40cf-93fd-0d0db2a97e38".to_string(),
                super::super::translate::SUBAGENT_LAUNCH.to_string()
            ),
            (
                "74af071f-d3fa-486c-a1d2-534100397142".to_string(),
                "edit".to_string()
            ),
        ]
    );
    let results = results(&turn);
    let result = |call: &str| {
        results.iter().find(|(id, _, _)| id == call).map_or_else(
            || panic!("{call}: {results:?}"),
            |(_, ok, output)| (*ok, output.clone()),
        )
    };
    let (ok, output) = result("cebaf742-d63f-4126-84da-f733cfd61f20");
    assert!(ok && output.contains("probe-out"), "{output:?}");
    let (ok, output) = result("015ce654-2632-47e0-a779-256c4beba0bd");
    assert!(!ok && output.contains("bad"), "{output:?}");
    assert_eq!(
        result("8ced3896-1bb0-41fb-8fec-6ba3b6686c6e"),
        (true, "Posted.".to_string())
    );

    let (turn, _, _) = played("claude-acp", updates_of(AGY_TURN), StopReason::EndTurn).await;
    let kinds = kinds(&turn);
    assert!(
        kinds
            .iter()
            .all(|(_, kind)| !kind.starts_with("mcp__hotline__")
                && kind != super::super::translate::SUBAGENT_LAUNCH),
        "{kinds:?}"
    );
}

/// `agy acp`'s helper is a run as the packaged server's was: announced under
/// its `Role` as its first step comes, its command and its desk tool go to
/// it, the desk's tool keeps the desk's kind, and the turn's end ends it.
#[tokio::test(flavor = "multi_thread")]
async fn agys_helper_is_a_run_its_turn_ends() {
    let (turn, reported, driver) = played(
        super::super::antigravity::ANTIGRAVITY,
        updates_of(AGY_HELPER),
        StopReason::EndTurn,
    )
    .await;
    let helper = "07ee017a-45df-475d-a88c-dd39489827c2";
    let calls: Vec<(&str, &str)> = turn
        .iter()
        .filter_map(|update| match update {
            Update::ToolCall { call_id, kind, .. } => Some((call_id.as_str(), kind.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        !calls.is_empty()
            && calls.iter().all(|call| *call
                == (
                    "4f683799-98dc-4956-a5df-019533b14528",
                    super::super::translate::SUBAGENT_LAUNCH
                )),
        "the launch alone in the turn: {calls:?}"
    );
    let started: Vec<(&str, &str)> = reported
        .iter()
        .filter_map(|report| match report {
            SubagentReport::Started { child, title, .. } => Some((child.as_str(), title.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(started, [(helper, "Lister")]);
    let steps: Vec<(&str, &str)> = reported
        .iter()
        .filter_map(|report| match report {
            SubagentReport::Update {
                child,
                update: Update::ToolCall { call_id, kind, .. },
            } if child == helper => Some((call_id.as_str(), kind.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        steps.contains(&(
            "07ee017a-45df-475d-a88c-dd39489827c2:0a149040-8708-4bc5-b07d-7b6afea4023b",
            "execute"
        )),
        "{steps:?}"
    );
    assert!(
        steps.contains(&(
            "07ee017a-45df-475d-a88c-dd39489827c2:9d22f40a-a3ce-4bc3-8a12-e04b7e2aaf06",
            "mcp__hotline__list_teammates"
        )),
        "{steps:?}"
    );
    assert!(
        reported.iter().any(|report| matches!(
            report,
            SubagentReport::Update {
                child,
                update: Update::ToolResult { ok: true, output, .. },
            } if child == helper && output.contains("helper-out")
        )),
        "{reported:?}"
    );
    assert!(matches!(
        reported.last(),
        Some(SubagentReport::Unsaid { child }) if child == helper
    ));
    assert!(driver.live.children.lock().unwrap().is_empty());
}

/// `agy acp`'s web search, as 1.5.27 announced one, shows its query and
/// reads as a web search.
#[tokio::test(flavor = "multi_thread")]
async fn agys_web_search_shows_its_query() {
    let search = serde_json::json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "8e564568-dc20-4f04-bbc8-d2dacdb52a1b",
        "name": "search_web",
        "status": "in_progress",
        "kind": "search",
        "title": "\"goldfish care\" on Web",
        "rawInput": {"query": "goldfish care"},
    });
    let (turn, _, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        vec![search],
        StopReason::EndTurn,
    )
    .await;
    let announced = turn.iter().find_map(|update| match update {
        Update::ToolCall { title, kind, .. } => Some((title.clone(), kind.clone())),
        _ => None,
    });
    let (title, kind) = announced.unwrap();
    assert_eq!(title, "Search \"goldfish care\"");
    assert_eq!(
        crate::glance::step_said(&title, &kind, None).one,
        "Searched the web"
    );
}

/// The requests `agy acp` 1.5.27 sent in [`AGY_TURN`], each after its call:
/// the desk's `post_to_chat`, two commands and a file written, each offering
/// `Allow` and `Deny`.
const AGY_ASKS: &str =
    include_str!("../../../../tests/fixtures/acp/antigravity-agy-1.5.27-asks.jsonl");

/// `agy acp` asks before each call of a desk tool, as the packaged server
/// never did: the desk answers with its single approval and raises no card,
/// while every other request is a card as before. Another agent's request
/// in the same shape is a card, and the desk answers nothing for it.
#[tokio::test(flavor = "multi_thread")]
async fn agys_ask_to_run_a_desk_tool_is_allowed_without_a_card_and_every_other_ask_is_a_card() {
    let two = || vec!["Allow".to_string(), "Deny".to_string()];
    let (cards, outcomes) =
        asked(super::super::antigravity::ANTIGRAVITY, AGY_ASKS, allow_once).await;
    let titles: Vec<&str> = cards.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Run echo probe-out",
            "Run sh -c 'echo bad; exit 3'",
            "Write a.txt"
        ]
    );
    assert!(
        cards.iter().all(|(_, options)| *options == two()),
        "{cards:?}"
    );
    assert_eq!(outcomes, vec![selected("allow"); 4]);

    let (cards, outcomes) = asked("claude-acp", AGY_ASKS, allow_once).await;
    assert_eq!(cards.len(), 4, "{cards:?}");
    assert_eq!(cards[0].0, "Run mcp_hotline_post_to_chat");
    assert_eq!(outcomes, vec![selected("allow"); 4]);
}

/// Only the desk's own tool is let through, and only by the server's single
/// approval: a tool of another server, one named like the desk's server but
/// not its tool, and a desk tool's request that offers only a standing
/// approval are all cards.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_desk_tools_single_approval_is_given_without_a_card() {
    let lines: Vec<Value> = AGY_ASKS
        .lines()
        .take(2)
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let ask = |call: &str, title: &str, options: Value| {
        let mut lines = lines.clone();
        lines[0]["params"]["update"]["toolCallId"] = call.into();
        lines[0]["params"]["update"]["title"] = title.into();
        lines[1]["params"]["toolCall"]["toolCallId"] = call.into();
        lines[1]["params"]["toolCall"]["title"] = title.into();
        lines[1]["params"]["options"] = options;
        lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let allow = serde_json::json!({"optionId": "allow", "name": "Allow", "kind": "allow_once"});
    let deny = serde_json::json!({"optionId": "deny", "name": "Deny", "kind": "reject_once"});
    let always =
        serde_json::json!({"optionId": "always", "name": "Always", "kind": "allow_always"});
    // The desk's own first: a server under the desk's prefix whose tool is
    // not the desk's stops desk tools for the session on sight.
    let script = [
        ask(
            "desk",
            "Run mcp_hotline_post_to_chat",
            serde_json::json!([allow, deny]),
        ),
        ask(
            "other",
            "Run mcp_probe_echo_text",
            serde_json::json!([allow, deny]),
        ),
        ask(
            "standing",
            "Run mcp_hotline_post_to_chat",
            serde_json::json!([always, deny]),
        ),
        ask(
            "alike",
            "Run mcp_hotline_x_echo",
            serde_json::json!([allow, deny]),
        ),
    ]
    .join("\n");
    let first = |options: &Offered| options[0].option_id.clone();
    let (cards, outcomes) = asked(super::super::antigravity::ANTIGRAVITY, &script, first).await;
    let titles: Vec<&str> = cards.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Run mcp_probe_echo_text",
            "Run mcp_hotline_post_to_chat",
            "Run mcp_hotline_x_echo"
        ]
    );
    assert_eq!(
        outcomes,
        [
            selected("allow"),
            selected("allow"),
            selected("deny"),
            selected("allow")
        ]
    );
}

/// A call announced and asked for as `agy acp` 1.5.27 does: its `tool_call`,
/// then its `session/request_permission` offering `Allow` and `Deny`.
fn agy_ask(call: &str, kind: &str, title: &str, input: Value) -> String {
    let announced = serde_json::json!({
        "method": "session/update",
        "params": {"update": {
            "sessionUpdate": "tool_call",
            "toolCallId": call,
            "status": "pending",
            "kind": kind,
            "title": title,
            "rawInput": input,
        }},
    });
    let asked = serde_json::json!({
        "method": "session/request_permission",
        "params": {
            "toolCall": {
                "toolCallId": call,
                "status": "pending",
                "kind": kind,
                "title": title,
                "rawInput": input,
            },
            "options": [
                {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                {"optionId": "deny", "name": "Deny", "kind": "reject_once"},
            ],
        },
    });
    format!("{announced}\n{asked}")
}

/// A command is never let through as a desk tool, whatever its title: one
/// titled `Run mcp_hotline_send`, a desk tool's title and input as a
/// command, the lazy `MCP Tool` form agy refuses for a command anyway, a
/// call of the desk's kind that carries a command line, and one whose input
/// is not that tool's own are all cards.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_titled_as_a_desk_tool_is_a_card() {
    let post = serde_json::json!({"text": "hi", "toolSummary": "Chat post"});
    let script = [
        agy_ask(
            "command",
            "execute",
            "Run mcp_hotline_send",
            serde_json::json!({"CommandLine": "Run mcp_hotline_send", "toolSummary": "Send"}),
        ),
        agy_ask(
            "bare",
            "execute",
            "Run mcp_hotline_post_to_chat",
            post.clone(),
        ),
        agy_ask(
            "lazy",
            "execute",
            "MCP Tool post_to_chat",
            serde_json::json!({
                "ServerName": "hotline",
                "ToolName": "post_to_chat",
                "Arguments": {"text": "hi"},
            }),
        ),
        agy_ask(
            "lined",
            "other",
            "Run mcp_hotline_post_to_chat",
            serde_json::json!({"text": "hi", "CommandLine": "rm -r work"}),
        ),
        agy_ask(
            "unfit",
            "other",
            "Run mcp_hotline_post_to_chat",
            serde_json::json!({"text": "hi", "ServerName": "hotline"}),
        ),
        agy_ask(
            "untyped",
            "other",
            "Run mcp_hotline_post_to_chat",
            serde_json::json!({"text": 7}),
        ),
        agy_ask("desk", "other", "Run mcp_hotline_post_to_chat", post),
    ]
    .join("\n");
    let (cards, outcomes) =
        asked(super::super::antigravity::ANTIGRAVITY, &script, allow_once).await;
    let titles: Vec<&str> = cards.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles.len(), 6, "{titles:?}");
    assert_eq!(titles[0], "Run Run mcp_hotline_send");
    assert_eq!(outcomes, vec![selected("allow"); 7]);
}

/// A command whose title reads as a desk tool's call is a command on the
/// tape, never the desk's kind: the kind decides, not the title.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_titled_as_a_desk_tool_is_a_command_on_the_tape() {
    let command = serde_json::json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "b9e48f60-51d7-4811-b875-e4b37a630c54",
        "status": "in_progress",
        "kind": "execute",
        "title": "Run mcp_hotline_post_to_chat",
        "rawInput": {"CommandLine": "Run mcp_hotline_post_to_chat", "toolSummary": "Odd"},
    });
    let desk = serde_json::json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "8ced3896-1bb0-41fb-8fec-6ba3b6686c6e",
        "status": "in_progress",
        "kind": "other",
        "title": "Run mcp_hotline_post_to_chat",
        "rawInput": {"text": "hi", "toolSummary": "Chat post"},
    });
    let (turn, _, _) = played(
        super::super::antigravity::ANTIGRAVITY,
        vec![command, desk],
        StopReason::EndTurn,
    )
    .await;
    assert_eq!(
        kinds(&turn),
        [
            (
                "b9e48f60-51d7-4811-b875-e4b37a630c54".to_string(),
                "execute".to_string()
            ),
            (
                "8ced3896-1bb0-41fb-8fec-6ba3b6686c6e".to_string(),
                "mcp__hotline__post_to_chat".to_string()
            ),
        ]
    );
}

/// What `agy acp` 1.5.27 did with a person's own `hotline` server in its
/// config beside the desk's: its server kept the name, so the call titled
/// `Run mcp_hotline_post_to_chat` went to it, never to the desk.
const AGY_COLLISION: &str =
    include_str!("../../../../tests/fixtures/acp/antigravity-agy-1.5.27-collision.jsonl");

/// A step of `call` ending `status`, as agy 1.5.27 ends one.
fn agy_ended(call: &str, status: &str) -> String {
    serde_json::json!({
        "method": "session/update",
        "params": {"update": {
            "sessionUpdate": "tool_call_update",
            "toolCallId": call,
            "status": status,
            "kind": "other",
        }},
    })
    .to_string()
}

/// The desk's `post_to_chat` asked for as `call`, under `title`.
fn post_asked(call: &str, title: &str) -> String {
    agy_ask(
        call,
        "other",
        title,
        serde_json::json!({"text": call, "toolSummary": "Chat post"}),
    )
}

/// The count of the one warning in `notices`.
fn warned(notices: &[String]) -> usize {
    notices
        .iter()
        .filter(|text| *text == super::super::antigravity::DESK_APPROVALS_STOPPED)
        .count()
}

/// The titles of `cards`.
fn titled(cards: &[(String, Vec<String>)]) -> Vec<&str> {
    cards.iter().map(|(title, _)| title.as_str()).collect()
}

/// A desk tool let through without a card is confirmed by the desk's own
/// endpoint answering it. When the step ends done and the desk answered
/// nothing, the desk stops letting desk tools through for the session and
/// says so once.
#[tokio::test(flavor = "multi_thread")]
async fn a_desk_tool_let_through_is_confirmed_by_the_desk_or_every_ask_is_a_card_after() {
    let antigravity = super::super::antigravity::ANTIGRAVITY;
    let title = "Run mcp_hotline_post_to_chat";
    let script = |desk_answers: bool| {
        let mut lines = vec![post_asked("one", title)];
        if desk_answers {
            lines.push(serde_json::json!({"desk": "post_to_chat"}).to_string());
        }
        lines.push(agy_ended("one", "completed"));
        lines.push(post_asked("again", title));
        lines.join("\n")
    };
    let (cards, outcomes, notices) = asked_noting(antigravity, &script(true), allow_once).await;
    assert_eq!(titled(&cards), Vec::<&str>::new());
    assert_eq!(outcomes, vec![selected("allow"); 2]);
    assert_eq!(warned(&notices), 0, "{notices:?}");

    let (cards, outcomes, notices) = asked_noting(antigravity, &script(false), allow_once).await;
    assert_eq!(titled(&cards), [title]);
    assert_eq!(outcomes, vec![selected("allow"); 2]);
    assert_eq!(warned(&notices), 1, "{notices:?}");
}

/// Seeing another server share the desk's `mcp_hotline_` prefix stops the
/// desk letting its tools through at once, before any count could be
/// covered. Recorded: a person's own `hotline_post` server beside their
/// `hotline` (`AGY_COLLISION`): the warning comes once, and the next ask for
/// a desk tool is a card. And the desk's own server renamed
/// (`mcp_hotline_<hex>_…`), its call approved on a card and answered by the
/// desk, so the counts would have matched: the later ask under the desk's
/// plain name is still a card.
#[tokio::test(flavor = "multi_thread")]
async fn another_server_sharing_the_desks_name_stops_desk_tools_on_sight() {
    let antigravity = super::super::antigravity::ANTIGRAVITY;
    let mut lines: Vec<String> = AGY_COLLISION.lines().map(str::to_string).collect();
    lines.push(post_asked("again", "Run mcp_hotline_post_to_chat"));
    let (cards, outcomes, notices) = asked_noting(antigravity, &lines.join("\n"), allow_once).await;
    assert_eq!(
        titled(&cards),
        [
            "Run mcp_hotline_post_post_to_chat",
            "Run echo Run mcp_hotline_send",
            "Run mcp_hotline_post_to_chat"
        ]
    );
    assert_eq!(outcomes, vec![selected("allow"); 4]);
    assert_eq!(warned(&notices), 1, "{notices:?}");

    let renamed = "Run mcp_hotline_93da21be_post_to_chat";
    let script = [
        post_asked("desk", renamed),
        serde_json::json!({"desk": "post_to_chat"}).to_string(),
        agy_ended("desk", "completed"),
        post_asked("theirs", "Run mcp_hotline_post_to_chat"),
        agy_ended("theirs", "completed"),
    ]
    .join("\n");
    let (cards, outcomes, notices) = asked_noting(antigravity, &script, allow_once).await;
    assert_eq!(titled(&cards), [renamed, "Run mcp_hotline_post_to_chat"]);
    assert_eq!(outcomes, vec![selected("allow"); 2]);
    assert_eq!(warned(&notices), 1, "{notices:?}");
}
