use super::*;

/// A call is kept under the desk's kind when the agent's own name for the
/// tool behind it says it is the desk's: a subagent's launch, whatever the
/// agent calls its tool for one, and a tool of the room's MCP server, however
/// the agent titles it. The shapes are the adapters' own: Claude's 0.106
/// (`_meta.claudeCode.toolName`; its Hotline tools titled as on Quill's tape
/// of 2026-11-12, `mcp__hotline__activity`), Codex's 1.12 and 2.6
/// (`mcp.<server>.<tool>` with `{ server, tool }` in the input; `spawnAgent`
/// as its collaboration tool). Anything else keeps its ACP kind.
#[test]
fn a_call_is_kept_under_the_desks_kind_by_the_tool_behind_it() {
    let meta = |value: Value| value.as_object().cloned().unwrap();
    let claude = |name: &str| meta(serde_json::json!({"claudeCode": {"toolName": name}}));
    let collaboration = serde_json::json!({
        "prompt": "Profile group A",
        "senderThreadId": "thr_root",
        "receiverThreadIds": ["thr_child"],
        "agentsStates": {},
        "model": null,
        "reasoningEffort": null,
        "status": "failed",
    });
    let codex_mcp = |server: &str, tool: &str| serde_json::json!({"server": server, "tool": tool, "arguments": {"type": "searching"}});
    let is_mcp = meta(serde_json::json!({"is_mcp_tool_call": true}));
    /// What the case is, the call's ACP kind, `_meta`, input and title, and
    /// the kind it is kept under.
    type Case = (
        &'static str,
        acp::ToolKind,
        Option<acp::Meta>,
        Option<Value>,
        &'static str,
        &'static str,
    );
    let cases: Vec<Case> = vec![
        (
            "Claude's Agent",
            acp::ToolKind::Other,
            Some(claude("Agent")),
            None,
            "Profile agent tools group A",
            SUBAGENT_LAUNCH,
        ),
        (
            "Claude's Task",
            acp::ToolKind::Think,
            Some(claude("Task")),
            None,
            "Task",
            SUBAGENT_LAUNCH,
        ),
        (
            "Claude's Bash",
            acp::ToolKind::Execute,
            Some(claude("Bash")),
            None,
            "ls",
            "execute",
        ),
        (
            "Claude's activity",
            acp::ToolKind::Other,
            Some(claude("mcp__hotline__activity")),
            None,
            "mcp__hotline__activity",
            "mcp__hotline__activity",
        ),
        (
            "Claude's other server",
            acp::ToolKind::Other,
            Some(claude("mcp__brainfile__list_tasks")),
            None,
            "mcp__brainfile__list_tasks",
            "other",
        ),
        (
            "Codex's outcome",
            acp::ToolKind::Execute,
            Some(is_mcp.clone()),
            Some(codex_mcp("hotline", "outcome")),
            "mcp.hotline.outcome",
            "mcp__hotline__outcome",
        ),
        (
            "Codex's other server",
            acp::ToolKind::Execute,
            Some(is_mcp),
            Some(codex_mcp("github", "list_issues")),
            "mcp.github.list_issues",
            "execute",
        ),
        (
            "an unmarked server input",
            acp::ToolKind::Execute,
            None,
            Some(codex_mcp("hotline", "outcome")),
            "hotline outcome",
            "execute",
        ),
        (
            "Codex 1.x's spawnAgent",
            acp::ToolKind::Other,
            Some(meta(
                serde_json::json!({"codex": {"collaboration": {"tool": "spawnAgent", "senderThreadId": "thr_root", "receiverThreadIds": []}}}),
            )),
            Some(collaboration.clone()),
            "spawnAgent",
            SUBAGENT_LAUNCH,
        ),
        (
            "Codex 2.x's spawnAgent",
            acp::ToolKind::Other,
            None,
            Some(collaboration.clone()),
            "spawnAgent",
            SUBAGENT_LAUNCH,
        ),
        (
            "Codex's sendInput",
            acp::ToolKind::Other,
            None,
            Some(collaboration),
            "sendInput",
            "other",
        ),
        (
            "a spawnAgent title alone",
            acp::ToolKind::Other,
            None,
            Some(serde_json::json!({"x": 1})),
            "spawnAgent",
            "other",
        ),
        (
            "a plain read",
            acp::ToolKind::Read,
            None,
            None,
            "Read a.md",
            "read",
        ),
    ];
    // Claude's and Codex's conventions are read whatever the agent.
    for (case, kind, meta, input, title, kept) in cases {
        assert_eq!(
            tool_kind("any-agent", kind, meta.as_ref(), input.as_ref(), title),
            kept,
            "{case}"
        );
    }
}
fn recovery_agent(
    heard: Heard,
    failure: &'static str,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let _ = agent_client_protocol::Agent
            .v1()
            .name("recovery-fixture")
            .on_receive_request(
                async |request: InitializeRequest, responder, _cx| {
                    responder.respond(
                        InitializeResponse::new(request.protocol_version)
                            .agent_capabilities(AgentCapabilities::new().load_session(true)),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async |_request: LoadSessionRequest,
                       responder: Responder<LoadSessionResponse>,
                       _cx| {
                    responder.respond_with_internal_error("Unknown session")
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async |_request: NewSessionRequest, responder, _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new("fresh-fixture")))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |request: PromptRequest,
                      responder: Responder<PromptResponse>,
                      cx: ConnectionTo<Client>| {
                    let heard = heard.clone();
                    async move {
                        heard.prompted.lock().unwrap().push(
                            request
                                .prompt
                                .iter()
                                .filter_map(|block| match block {
                                    ContentBlock::Text(text) => Some(text.text.clone()),
                                    _ => None,
                                })
                                .collect(),
                        );
                        if failure == "unknown" {
                            return responder.respond_with_internal_error("Unknown session");
                        }
                        if failure == "tool" {
                            cx.send_notification(SessionNotification::new(
                                request.session_id,
                                SessionUpdate::ToolCall(
                                    ToolCall::new(
                                        ToolCallId::new("uncertain-call"),
                                        "write deployment record",
                                    )
                                    .status(ToolCallStatus::InProgress),
                                ),
                            ))?;
                        }
                        if !failure.is_empty() {
                            std::future::pending::<()>().await;
                        }
                        responder.respond(PromptResponse::new(StopReason::EndTurn))
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
    }
}

#[tokio::test]
async fn failed_acp_sessions_get_a_fresh_briefing_without_reissuing_the_old_prompt() {
    for failure in ["unknown", "dead", "tool"] {
        let held = room(&format!("recovery-{failure}"));
        let driver = ChildAgent::new(
            scratch(failure),
            "cursor".into(),
            "you are Ada".into(),
            TeammateTools::new(&held, "ada"),
        )
        .with_history(vec![crate::driver::rig::Said::User(
            "Earlier conversation".into(),
        )]);
        let heard = Heard::default();
        let agent = tokio::spawn(recovery_agent(heard.clone(), failure));
        let ada = persona(
            &scratch_cwd(),
            vec![SessionCheckpoint {
                backend_id: "cursor".into(),
                session_id: "stale".into(),
            }],
        );
        let info = driver.handshake(&ada, client_transport()).await.unwrap();
        assert!(!info.context_restored, "unknown saved sessions start fresh");
        let mut updates = driver
            .prompt("original request".into(), vec![], Reach::Workspace)
            .await;
        if failure == "tool" {
            assert!(matches!(next(&mut updates).await, Update::ToolCall { .. }));
        }
        if failure != "unknown" {
            tokio::time::timeout(Duration::from_secs(3), async {
                while heard.prompted.lock().unwrap().is_empty() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            agent.abort();
        }
        let mut failed = false;
        while let Some(update) = updates.recv().await {
            if matches!(update, Update::Turn { stop_reason, .. } if stop_reason == "failed") {
                failed = true;
            }
        }
        assert!(failed);
        assert!(!driver.checkpoint_valid());
        assert!(!driver.live.briefed.load(Ordering::SeqCst));
        assert!(lock(&driver.live.pending).is_empty());
        let fresh_persona = driver.abandon_failed_session().await.unwrap();
        assert_eq!(
            fresh_persona.session_checkpoints,
            [] as [SessionCheckpoint; 0]
        );
        assert!(lock(&driver.live.connection_task).is_none());
        let fresh_heard = Heard::default();
        let fresh_agent = tokio::spawn(recovery_agent(fresh_heard.clone(), ""));
        driver
            .handshake(&fresh_persona, client_transport())
            .await
            .unwrap();
        let mut updates = driver
            .prompt("check the outcome".into(), vec![], Reach::Workspace)
            .await;
        assert!(
            matches!(next(&mut updates).await, Update::Turn { stop_reason, .. } if stop_reason == "end_turn")
        );
        let prompts = fresh_heard.prompted.lock().unwrap();
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].last().unwrap(), "check the outcome");
        let brief = prompts[0].join("\n");
        assert!(brief.contains("you are Ada"));
        assert!(brief.contains("Earlier conversation"));
        assert_eq!(brief.matches("original request").count(), 1);
        assert!(brief.contains("do not automatically repeat"));
        if failure == "tool" {
            assert!(brief.contains("uncertain-call"));
        }
        agent.abort();
        fresh_agent.abort();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn abandoning_an_acp_session_waits_for_the_owned_child_to_exit() {
    let held = room("abandon-child");
    let driver = ChildAgent::new(
        scratch("abandon"),
        "cursor".into(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    *lock(&driver.persona) = Some(persona(&scratch_cwd(), vec![]));
    let child = tokio::process::Command::new("sh")
        .args(["-c", "sleep 600"])
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    *lock(&driver.child) = Some(child);
    driver.abandon_failed_session().await.unwrap();
    assert_eq!(
        // SAFETY: signal 0 only asks whether the captured pid exists.
        unsafe { libc::kill(pid as libc::pid_t, 0) },
        -1,
        "child must be reaped before another prompt can be sent"
    );
}

/// One turn end to end: what the agent streams becomes the room's
/// vocabulary, in the order it happened, and the permission in the middle
/// blocks the tool until it is answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_becomes_updates_in_the_order_the_agent_sent_them() {
    let root = scratch("turn");
    let heard = Heard::default();
    let agent = scripted_agent(heard.clone(), false);
    let held = room("turn-room");
    let ada = persona(&scratch_cwd(), Vec::new());
    let briefing = crate::session::preamble(&ada, None, None, &[], false);
    let driver = ChildAgent::new(
        root,
        "grok-build".to_string(),
        briefing.clone(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(agent);

    let mut info_updates = driver.subscribe_info().unwrap();
    let info = driver.handshake(&ada, client_transport()).await.unwrap();
    assert_eq!(*info_updates.borrow_and_update(), info);
    // A listed backend goes by its listed name, not the one it reports.
    assert_eq!(info.agent_name, "Grok Build");
    assert_eq!(info.agent_version.as_deref(), Some("1.2.3"));
    assert_eq!(info.session_id.as_deref(), Some("fresh-session"));
    assert!(!info.context_restored);
    assert_eq!(
        info.modes
            .iter()
            .map(|mode| mode.id.as_str())
            .collect::<Vec<_>>(),
        // Grok Build's Always approve beside the modes its session lists.
        ["ask", "agent", crate::driver::acp::modes::RUN_EVERYTHING]
    );
    assert_eq!(info.current_mode_id.as_deref(), Some("ask"));
    assert_eq!(heard.opened.lock().unwrap().as_slice(), ["session/new"]);

    let mut updates = driver
        .prompt(
            "how is the harbour".to_string(),
            Vec::new(),
            Reach::Workspace,
        )
        .await;

    assert!(matches!(next(&mut updates).await, Update::Delta { text, .. } if text == "on it"));
    assert!(
        matches!(next(&mut updates).await, Update::Message { text, kind, .. }
            if text == "on it" && kind == MessageKind::Agent)
    );
    let Update::ToolCall {
        call_id,
        title,
        kind,
    } = next(&mut updates).await
    else {
        panic!("the tool call did not arrive");
    };
    assert_eq!(
        (call_id.as_str(), title.as_str(), kind.as_str()),
        ("c1", "read harbour.log", "read")
    );

    let Update::Permission {
        request_id,
        options,
        ..
    } = next(&mut updates).await
    else {
        panic!("the permission did not arrive");
    };
    assert_eq!(
        options
            .iter()
            .map(|option| option.name.as_str())
            .collect::<Vec<_>>(),
        ["Allow once", "Deny"]
    );
    // An agent that never offered steering takes nothing mid-turn; the
    // session keeps the line for after.
    assert!(!info.capabilities.active_input);
    assert!(!driver.steer("and the north pier".to_string(), Vec::new()));
    assert!(driver.answer_permission(&request_id, "once"));
    // Answered once and only once: the second answer has nothing behind it.
    assert!(!driver.answer_permission(&request_id, "once"));

    assert!(matches!(
        next(&mut updates).await,
        Update::ToolResult { ok: true, output, .. } if output == "all clear"
    ));
    assert!(matches!(
        next(&mut updates).await,
        Update::Turn { stop_reason, .. } if stop_reason == "end_turn"
    ));

    // The briefing rides ahead of the first words and is never said again.
    let prompted = heard.prompted.lock().unwrap().clone();
    assert_eq!(prompted[0][0], briefing);
    assert!(
        prompted[0][0].contains("Each paragraph you write is its own message"),
        "the first prompt carries the house style: {}",
        prompted[0][0]
    );
    assert_eq!(prompted[0][1], "how is the harbour");
    assert_eq!(
        prompted[0].len(),
        2,
        "house style is in the preamble, not a second block"
    );
}

/// A Grok Build teammate started in Always approve: a permission request
/// that still comes is what Grok keeps asking on purpose, so it is a card,
/// as for any teammate, answered by the person; nothing answers it for them.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_still_comes_in_always_approve_is_a_card() {
    for launched in [true, false] {
        let root = scratch("always-approve");
        let heard = Heard::default();
        let agent = scripted_agent(heard.clone(), false);
        let held = room("always-approve-room");
        let ada = persona(&scratch_cwd(), Vec::new());
        let driver = ChildAgent::new(
            root,
            "grok-build".to_string(),
            String::new(),
            TeammateTools::new(&held, "ada"),
        );
        tokio::spawn(agent);
        driver.handshake(&ada, client_transport()).await.unwrap();
        driver
            .live
            .launched_always_approve
            .store(launched, Ordering::SeqCst);
        let mut updates = driver
            .prompt(
                "check the harbour".to_string(),
                Vec::new(),
                Reach::Workspace,
            )
            .await;
        let mut carded = 0;
        loop {
            match next(&mut updates).await {
                Update::Permission { request_id, .. } => {
                    carded += 1;
                    assert!(driver.answer_permission(&request_id, "once"));
                }
                Update::ToolResult { ok, .. } => assert!(ok, "the person allowed it"),
                Update::Turn { stop_reason, .. } => {
                    assert_eq!(stop_reason, "end_turn");
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(
            carded, 1,
            "a card whether or not launched in Always approve"
        );
    }
}

/// What is logged of a request in Always approve is its shape: never its
/// title or input, which can carry a command line and a secret in it.
#[test]
fn a_request_in_always_approve_is_logged_by_its_shape_only() {
    let live = Live::default();
    let request = RequestPermissionRequest::new(
        SessionId::new("s"),
        ToolCallUpdate::new(
            ToolCallId::new("c1"),
            ToolCallUpdateFields::new()
                .kind(ToolKind::Execute)
                .title("curl -H 'Authorization: Bearer sk-secret' https://x")
                .raw_input(serde_json::json!({"command": "echo sk-secret"})),
        ),
        vec![
            acp::PermissionOption::new("once", "Allow once", PermissionOptionKind::AllowOnce),
            acp::PermissionOption::new("never", "Deny", PermissionOptionKind::RejectOnce),
        ],
    );
    let shape = super::translate::request_shape(&live, &request);
    assert!(
        !shape.contains("sk-secret") && !shape.contains("curl"),
        "{shape}"
    );
    assert!(shape.contains("tool kind execute"), "{shape}");
    assert!(
        shape.contains("2 options [allow_once, reject_once]"),
        "{shape}"
    );
    assert!(shape.contains("title 51 characters"), "{shape}");
}

#[tokio::test]
async fn an_acp_quota_refusal_streams_a_whole_agent_message_without_usage() {
    const CHUNKS: [&str; 3] = [
        "Usage Limit Reached",
        "\n\n",
        "You have reached your current quota for this period. Your limit will reset in 5 minutes, 54 seconds.",
    ];
    const REPLY: &str = "Usage Limit Reached\n\nYou have reached your current quota for this period. Your limit will reset in 5 minutes, 54 seconds.";

    let root = tempfile::tempdir().expect("the fixture has a scratch directory");
    let held = crate::session::Room::new(crate::log::Log::open(root.path()), Arc::new(NoKeys));
    let ada = persona(&root.path().to_string_lossy(), Vec::new());
    let driver = ChildAgent::new(
        root.path().to_path_buf(),
        ada.backend_id.clone(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    let transport = agent_pipes();
    let agent = tokio::spawn(async move {
        agent_client_protocol::Agent
            .v1()
            .name("quota-refusal")
            .on_receive_request(
                async |request: InitializeRequest, responder, _cx| {
                    responder.respond(InitializeResponse::new(request.protocol_version))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async |_request: NewSessionRequest, responder, _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new("quota-session")))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async |request: PromptRequest,
                       responder: Responder<PromptResponse>,
                       cx: ConnectionTo<Client>| {
                    for text in CHUNKS {
                        cx.send_notification(SessionNotification::new(
                            request.session_id.clone(),
                            SessionUpdate::AgentMessageChunk(ContentChunk::new(
                                ContentBlock::Text(TextContent::new(text)),
                            )),
                        ))?;
                    }
                    responder.respond(PromptResponse::new(StopReason::Refusal))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await
    });

    let turn = tokio::time::timeout(Duration::from_secs(10), async {
        driver
            .handshake(&ada, client_transport())
            .await
            .expect("the canned ACP server opens a session");
        let mut updates = driver
            .prompt("hello".into(), vec![], Reach::Workspace)
            .await;
        let mut turn = Vec::new();
        while let Some(update) = updates.recv().await {
            turn.push(update);
        }
        turn
    })
    .await
    .expect("the refusal turn stalled");
    agent.abort();

    let Some(Update::Delta { message_id, .. }) = turn.first() else {
        panic!("expected the refusal to start with a delta, got {turn:?}");
    };
    let mut expected: Vec<_> = CHUNKS
        .into_iter()
        .map(|text| Update::Delta {
            kind: MessageKind::Agent,
            message_id: message_id.clone(),
            text: text.into(),
        })
        .collect();
    expected.push(Update::Message {
        kind: MessageKind::Agent,
        id: message_id.clone(),
        text: REPLY.into(),
    });
    expected.push(Update::Turn {
        stop_reason: "refusal".into(),
        usage: None,
    });
    assert_eq!(turn, expected);
}

/// An agent that shows its subagents as sessions of their own: it is
/// told Hotline takes them, and announces one mid-turn whose work never
/// reaches the conversation's turn.
fn subagent_agent(
    capabilities: Arc<Mutex<Option<Value>>>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let running = agent_client_protocol::Agent
            .v1()
            .name("subagents")
            .on_receive_request(
                async move |request: RawInitialize, responder: Responder<InitializeResponse>, _cx| {
                    *capabilities.lock().unwrap() = request.0.get("clientCapabilities").cloned();
                    responder.respond(
                        InitializeResponse::new(ProtocolVersion::V1)
                            .agent_info(Implementation::new("subagents", "1.0.0")),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: NewSessionRequest,
                            responder: Responder<NewSessionResponse>,
                            _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new("parent")))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: PromptRequest,
                            responder: Responder<PromptResponse>,
                            cx: ConnectionTo<Client>| {
                    let say = |session: &str, update: Value| {
                        cx.send_notification(RawSessionUpdate {
                            session_id: session.to_string(),
                            update,
                        })
                    };
                    say("parent", serde_json::json!({
                        "sessionUpdate": "subagent_spawned",
                        "subagentSessionId": "child-1",
                        "name": "Test investigator",
                        "task": "Check the tests",
                        "prompt": "Run the tests and report.",
                        "capabilities": {},
                    }))?;
                    say("child-1", serde_json::json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "Running them." },
                    }))?;
                    say("child-1", serde_json::json!({
                        "sessionUpdate": "tool_call",
                        "toolCallId": "c9",
                        "title": "cargo test",
                        "kind": "execute",
                        "status": "in_progress",
                    }))?;
                    say("child-1", serde_json::json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "c9",
                        "status": "completed",
                        "content": [{ "type": "content", "content": { "type": "text", "text": "3 passed" } }],
                    }))?;
                    say("child-1", serde_json::json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "All 3 pass." },
                    }))?;
                    // A picker on the child is the child's own.
                    say("child-1", serde_json::json!({
                        "sessionUpdate": "current_mode_update",
                        "currentModeId": "child-mode",
                    }))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "subagent_state_update",
                        "subagentSessionId": "child-1",
                        "state": "completed",
                    }))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "They pass." },
                    }))?;
                    responder.respond(PromptResponse::new(StopReason::EndTurn))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
        if let Err(error) = running {
            eprintln!("the subagent agent ended: {error}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_session_is_reported_apart_from_the_turn() {
    let capabilities = Arc::new(Mutex::new(None));
    let agent = subagent_agent(capabilities.clone());
    let held = room("subagent-room");
    let ada = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch("subagents"),
        "claude".to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(agent);
    let mut reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&ada, client_transport()).await.unwrap();
    assert_eq!(
        capabilities.lock().unwrap().as_ref().unwrap()["subagents"],
        serde_json::json!({}),
        "Hotline says it takes subagents as sessions"
    );

    let mut updates = driver
        .prompt(
            "are the tests green".to_string(),
            Vec::new(),
            Reach::Workspace,
        )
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
    assert_eq!(
        turn.iter()
            .filter_map(|update| match update {
                Update::Message { text, .. } => Some(text.as_str()),
                Update::ToolCall { .. } | Update::ToolResult { .. } => Some("tool"),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["They pass."],
        "the turn holds only the conversation's own words: {turn:?}"
    );
    assert_eq!(
        driver.live.session.lock().unwrap().info.current_mode_id,
        None
    );

    let mut reported = Vec::new();
    while let Ok(report) = reports.try_recv() {
        reported.push(report);
    }
    let child = || "child-1".to_string();
    assert_eq!(
        reported,
        [
            SubagentReport::Started {
                child: child(),
                kind: crate::contract::RunKind::Subagent,
                title: "Test investigator".to_string(),
                task: "Run the tests and report.".to_string(),
            },
            SubagentReport::Update {
                child: child(),
                update: Update::Message {
                    kind: MessageKind::Agent,
                    id: match &reported[1] {
                        SubagentReport::Update {
                            update: Update::Message { id, .. },
                            ..
                        } => id.clone(),
                        other => panic!("not the first words: {other:?}"),
                    },
                    text: "Running them.".to_string(),
                },
            },
            SubagentReport::Update {
                child: child(),
                update: Update::ToolCall {
                    call_id: "c9".to_string(),
                    title: "cargo test".to_string(),
                    kind: "execute".to_string(),
                },
            },
            SubagentReport::Update {
                child: child(),
                update: Update::ToolResult {
                    call_id: "c9".to_string(),
                    ok: true,
                    output: "3 passed".to_string(),
                    images: Vec::new(),
                },
            },
            SubagentReport::Update {
                child: child(),
                update: Update::Message {
                    kind: MessageKind::Agent,
                    id: match &reported[4] {
                        SubagentReport::Update {
                            update: Update::Message { id, .. },
                            ..
                        } => id.clone(),
                        other => panic!("not the last words: {other:?}"),
                    },
                    text: "All 3 pass.".to_string(),
                },
            },
            SubagentReport::Ended {
                child: child(),
                status: SubagentStatus::Done,
            },
        ]
    );
}

/// An agent that answers in one cycle, closes it with the usage report
/// that carries its cost, and holds the prompt open until `release`, as
/// Claude's adapter holds it for its background subagents. With `spawns`
/// it started one first, which ends on release and is followed by one
/// more cycle of the agent's own words.
fn holding_agent(
    spawns: bool,
    release: Arc<tokio::sync::Notify>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let running = agent_client_protocol::Agent
            .v1()
            .name("holding")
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
                    responder.respond(NewSessionResponse::new(SessionId::new("parent")))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |_request: PromptRequest,
                      responder: Responder<PromptResponse>,
                      cx: ConnectionTo<Client>| {
                    let release = release.clone();
                    async move {
                        let later = cx.clone();
                        cx.spawn(async move {
                            let say = |update: Value| {
                                later.send_notification(RawSessionUpdate {
                                    session_id: "parent".to_string(),
                                    update,
                                })
                            };
                            let closes = || {
                                serde_json::json!({
                                    "sessionUpdate": "usage_update",
                                    "used": 1000,
                                    "size": 200_000,
                                    "cost": { "amount": 0.01, "currency": "USD" },
                                })
                            };
                            if spawns {
                                say(serde_json::json!({
                                    "sessionUpdate": "subagent_spawned",
                                    "subagentSessionId": "child-1",
                                    "name": "Edge cases",
                                    "task": "Check the edge cases",
                                    "capabilities": {},
                                }))?;
                            }
                            say(serde_json::json!({
                                "sessionUpdate": "agent_message_chunk",
                                "content": { "type": "text", "text": "The lift is in crane.rs." },
                            }))?;
                            say(closes())?;
                            release.notified().await;
                            if spawns {
                                say(serde_json::json!({
                                    "sessionUpdate": "subagent_state_update",
                                    "subagentSessionId": "child-1",
                                    "state": "completed",
                                }))?;
                                say(serde_json::json!({
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "The edge cases pass." },
                                }))?;
                                say(closes())?;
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
            eprintln!("the holding agent ended: {error}");
        }
    }
}

/// The agent's words as the turn hears them: deltas left out, a message
/// by its text, a park and the turn's end by name.
fn heard_of(update: &Update) -> Option<String> {
    match update {
        Update::Message { text, .. } => Some(text.clone()),
        Update::Parked => Some("parked".to_string()),
        Update::Turn { stop_reason, .. } => Some(stop_reason.clone()),
        _ => None,
    }
}

/// A prompt held open for a subagent: once the agent closes the cycle its
/// reply was in, the reply is a whole message and the turn parks, and
/// what it says once the subagent is done is a reply of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_held_for_a_subagent_parks_on_the_finished_reply() {
    let release = Arc::new(tokio::sync::Notify::new());
    let agent = holding_agent(true, release.clone());
    let held = room("held-for-subagent");
    let ada = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch("held-for-subagent"),
        "claude".to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(agent);
    let _reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&ada, client_transport()).await.unwrap();
    let mut updates = driver
        .prompt(
            "where is the lift".to_string(),
            Vec::new(),
            Reach::Workspace,
        )
        .await;
    let mut heard = Vec::new();
    while heard.last().map(String::as_str) != Some("parked") {
        heard.extend(heard_of(&next(&mut updates).await));
    }
    assert_eq!(heard, ["The lift is in crane.rs.", "parked"]);

    release.notify_one();
    let mut after = Vec::new();
    while after.last().map(String::as_str) != Some("end_turn") {
        after.extend(heard_of(&next(&mut updates).await));
    }
    assert_eq!(
        after,
        ["The edge cases pass.", "end_turn"],
        "the last subagent is done, so the closing cycle does not park"
    );
}

/// An agent with no subagent open that closes a cycle and keeps the
/// prompt a moment longer is a turn like any other: its words stay open
/// until the turn ends, and nothing parks.
#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_with_no_subagent_open_never_parks() {
    let release = Arc::new(tokio::sync::Notify::new());
    let agent = holding_agent(false, release.clone());
    let held = room("held-without-subagent");
    let ada = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch("held-without-subagent"),
        "claude".to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(agent);
    let _reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&ada, client_transport()).await.unwrap();
    let mut updates = driver
        .prompt(
            "where is the lift".to_string(),
            Vec::new(),
            Reach::Workspace,
        )
        .await;
    assert!(
        matches!(next(&mut updates).await, Update::Delta { text, .. } if text == "The lift is in crane.rs.")
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        updates.try_recv().is_err(),
        "nothing more until the turn ends"
    );
    release.notify_one();
    let mut heard = Vec::new();
    while heard.last().map(String::as_str) != Some("end_turn") {
        heard.extend(heard_of(&next(&mut updates).await));
    }
    assert_eq!(heard, ["The lift is in crane.rs.", "end_turn"]);
}

#[test]
fn announcements_are_read_from_the_adapters_draft_updates() {
    assert_eq!(
        announced(&serde_json::json!({
            "sessionUpdate": "subagent_spawned",
            "subagentSessionId": "t1:generation:2",
            "name": "",
            "task": "Explore the repo",
            "capabilities": {},
        })),
        Some(Announced::Spawned {
            child: "t1:generation:2".to_string(),
            title: "Helper".to_string(),
            task: "Explore the repo".to_string(),
        })
    );
    for (state, status) in [
        ("completed", SubagentStatus::Done),
        ("failed", SubagentStatus::Failed),
        ("cancelled", SubagentStatus::Cancelled),
        ("disconnected", SubagentStatus::Cancelled),
    ] {
        assert_eq!(
            announced(&serde_json::json!({
                "sessionUpdate": "subagent_state_update",
                "subagentSessionId": "c",
                "state": state,
            })),
            Some(Announced::Ended {
                child: "c".to_string(),
                status,
            })
        );
    }
    assert_eq!(
        announced(&serde_json::json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "hi" },
        })),
        None
    );
}

/// A teammate with a checkpoint for this backend rejoins its own session,
/// and the history the load replays is not written down a second time.
#[tokio::test(flavor = "multi_thread")]
async fn a_checkpoint_reopens_the_agents_own_session_without_replaying_it() {
    let root = scratch("load");
    let heard = Heard::default();
    let agent = scripted_agent(heard.clone(), true);
    let held = room("load-room");
    let driver = ChildAgent::new(
        root,
        "cursor".to_string(),
        "you are Ada".to_string(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(agent);

    let ada = persona(
        &scratch_cwd(),
        vec![SessionCheckpoint {
            backend_id: "cursor".to_string(),
            session_id: "old-session".to_string(),
        }],
    );
    let info = driver.handshake(&ada, client_transport()).await.unwrap();
    assert_eq!(info.session_id.as_deref(), Some("old-session"));
    assert!(info.context_restored);
    assert_eq!(
        heard.opened.lock().unwrap().as_slice(),
        ["session/load old-session"]
    );

    // Nothing the replay said reached a turn: the first update of the
    // first turn is that turn's own first word.
    let mut updates = driver
        .prompt("carry on".to_string(), Vec::new(), Reach::Workspace)
        .await;
    assert!(matches!(next(&mut updates).await, Update::Delta { text, .. } if text == "on it"));
}

/// Ending a session ends the child, and everything the child started.
///
/// The connection is kept alive by the child's own pipes, so nothing but
/// the driver going away can close it — which is why the handle lives on
/// the driver and not beside the connection.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_driver_takes_the_childs_whole_process_group() {
    let held = room("kill-room");
    let driver = ChildAgent::new(
        scratch("kill"),
        "cursor".to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    let mut command = tokio::process::Command::new("sh");
    command
        .args(["-c", "sleep 600"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    let child = command.spawn().unwrap();
    let group = child.id().expect("the child has a pid") as libc::pid_t;
    *lock(&driver.child) = Some(child);
    // SAFETY: `kill` with signal 0 asks whether the group exists.
    assert_eq!(unsafe { libc::killpg(group, 0) }, 0, "the group is running");

    drop(driver);
    for _ in 0..200 {
        // SAFETY: as above, signal 0 only asks.
        if unsafe { libc::killpg(group, 0) } != 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the child's process group outlived its driver");
}

/// An ACP agent that raises a permission and then ends the turn without
/// waiting for the answer — every harness does this when it gives up on a
/// request — and does not end it until the test says so, so the card is up
/// and drawn before the turn is over. What its request was answered, if it
/// was, is written to `heard`.
fn agent_that_ends_the_turn_still_asking(
    ends: Arc<tokio::sync::Notify>,
    heard: Arc<Mutex<Vec<String>>>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let running = agent_client_protocol::Agent
            .v1()
            .name("still-asking")
            .on_receive_request(
                async move |request: InitializeRequest, responder, _cx| {
                    responder.respond(
                        InitializeResponse::new(request.protocol_version)
                            .agent_info(Implementation::new("still-asking", "1")),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: NewSessionRequest, responder, _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new("asking")))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |request: PromptRequest,
                      responder: Responder<PromptResponse>,
                      cx: ConnectionTo<Client>| {
                    let ends = ends.clone();
                    let heard = heard.clone();
                    async move {
                        let session = request.session_id.clone();
                        let asking = cx.clone();
                        cx.spawn(async move {
                            let answered = asking
                                .send_request(RequestPermissionRequest::new(
                                    session,
                                    ToolCallUpdate::new(
                                        ToolCallId::new("c1"),
                                        ToolCallUpdateFields::new(),
                                    ),
                                    vec![acp::PermissionOption::new(
                                        "once",
                                        "Allow once",
                                        PermissionOptionKind::AllowOnce,
                                    )],
                                ))
                                .block_task()
                                .await;
                            match answered.map(|answer| answer.outcome) {
                                Ok(RequestPermissionOutcome::Selected(chosen)) => {
                                    lock(&heard).push(format!("selected {}", chosen.option_id.0));
                                }
                                Ok(_) => lock(&heard).push("cancelled".to_string()),
                                Err(_) => {}
                            }
                            Ok(())
                        })?;
                        cx.spawn(async move {
                            ends.notified().await;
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
            eprintln!("the still-asking agent ended: {error}");
        }
    }
}

/// A card is refused from the moment the agent ends the turn, not from the
/// moment the transcript catches up with it.
///
/// `docs/sessions.md`: a stale card — the turn ended, the session stopped,
/// somebody else answered first — is refused, so the transcript never
/// shows a decision the agent never heard. The flush and the turn event
/// after `session/prompt` returns are Hotline writing down what already
/// happened; a permission answered while it does is answered into nothing.
/// Here the update channel is filled so that writing-down is wedged, which
/// leaves the end of the turn as the only thing that can settle the card.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_is_refused_from_the_moment_the_agent_ends_the_turn() {
    let held = room("stale-card-room");
    let ends = Arc::new(tokio::sync::Notify::new());
    let agent = agent_that_ends_the_turn_still_asking(ends.clone(), Arc::default());
    let driver = ChildAgent::new(
        scratch("stale-card"),
        "cursor".to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(agent);
    driver
        .handshake(&persona(&scratch_cwd(), Vec::new()), client_transport())
        .await
        .unwrap();

    let mut updates = driver
        .prompt("go".to_string(), Vec::new(), Reach::Workspace)
        .await;
    let Update::Permission { request_id, .. } = next(&mut updates).await else {
        panic!("the card did not arrive");
    };

    // Every place in the update channel is taken, so nothing the driver
    // writes down after the turn can leave it. What settles the card now
    // is the end of the turn or nothing at all.
    let sender = lock(&driver.live.updates)
        .clone()
        .expect("the turn is running");
    for _ in 0..UPDATE_DEPTH {
        sender
            .try_send(Update::Notice {
                level: NoticeLevel::Info,
                text: "the channel is full".to_string(),
            })
            .expect("the channel takes its whole depth");
    }
    ends.notify_one();

    // A bounded wait for the agent's answer to cross the pipe; the
    // assertion below is what is being tested.
    for _ in 0..200 {
        if lock(&driver.live.pending).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        !driver.answer_permission(&request_id, "once"),
        "a card the turn left behind was still answerable after the turn ended"
    );
}

/// A driver on the shipped bounds, its agent asking and holding its turn
/// open, and what the agent's request is answered.
async fn asking(
    name: &str,
    ends: Arc<tokio::sync::Notify>,
) -> (ChildAgent, Arc<Mutex<Vec<String>>>) {
    let held = room(&format!("{name}-room"));
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let agent = agent_that_ends_the_turn_still_asking(ends, heard.clone());
    let driver = ChildAgent::new(
        scratch(name),
        "cursor".to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(agent);
    driver
        .handshake(&persona(&scratch_cwd(), Vec::new()), client_transport())
        .await
        .unwrap();
    (driver, heard)
}

/// Waits, on the test's clock, until the agent has heard about its request.
async fn hears(heard: &Mutex<Vec<String>>) {
    for _ in 0..500 {
        if !lock(heard).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the agent never heard about its request");
}

/// A card nobody answers within the wait is expired in the turn that raised
/// it, not left for the turn's end: the agent is told nobody answered, the
/// session is told which card that was so the tape can say so, nothing stays
/// behind the card, and an answer that comes afterwards is refused and never
/// reaches the agent. The clock is the test's, so the wait is the shipped one.
#[tokio::test(start_paused = true)]
async fn a_card_nobody_answers_in_time_expires_in_its_turn_and_takes_no_late_answer() {
    let wait = Bounds::default().permission;
    let ends = Arc::new(tokio::sync::Notify::new());
    let (driver, heard) = asking("lapsed-card", ends.clone()).await;

    let mut updates = driver
        .prompt("go".to_string(), Vec::new(), Reach::Workspace)
        .await;
    let Update::Permission {
        request_id,
        title,
        options,
    } = next(&mut updates).await
    else {
        panic!("the card did not arrive");
    };
    let asked = tokio::time::Instant::now();
    assert_eq!(lock(&driver.live.pending).len(), 1, "the request is live");
    assert!(lock(&heard).is_empty(), "the agent is waiting");

    // Nobody answers. The next thing the turn says is that the card expired,
    // when the wait has run out and not before.
    let expired = tokio::time::timeout(wait * 2, updates.recv())
        .await
        .expect("the card never expired")
        .expect("the turn ended early");
    assert_eq!(
        expired,
        Update::PermissionExpired {
            request_id: request_id.clone(),
            title,
            options,
        }
    );
    assert!(asked.elapsed() >= wait, "the card expired early");
    assert!(
        lock(&driver.live.pending).is_empty(),
        "an expired request was left waiting for an answer"
    );
    assert!(
        !driver.answer_permission(&request_id, "once"),
        "an expired card was still answerable"
    );
    hears(&heard).await;

    // The turn was the agent's to go on with, and ends when it ends it.
    ends.notify_one();
    assert_eq!(turn_end(&mut updates).await, "end_turn");
    assert_eq!(
        *lock(&heard),
        ["cancelled"],
        "the agent hears once that nobody answered, and never the late answer"
    );
}

/// A card answered within the wait is answered: the agent hears the choice,
/// and the wait running out afterwards says nothing of a card already settled.
#[tokio::test(start_paused = true)]
async fn a_card_answered_in_time_does_not_expire_afterwards() {
    let ends = Arc::new(tokio::sync::Notify::new());
    let (driver, heard) = asking("answered-card", ends.clone()).await;

    let mut updates = driver
        .prompt("go".to_string(), Vec::new(), Reach::Workspace)
        .await;
    let Update::Permission { request_id, .. } = next(&mut updates).await else {
        panic!("the card did not arrive");
    };
    assert!(driver.answer_permission(&request_id, "once"));
    assert!(lock(&driver.live.pending).is_empty());
    hears(&heard).await;

    // Well past the wait: nothing is said of the card in it.
    tokio::time::sleep(Bounds::default().permission * 2).await;
    ends.notify_one();
    assert!(
        matches!(next(&mut updates).await, Update::Turn { .. }),
        "an answered card was expired when its wait ran out"
    );
    assert_eq!(*lock(&heard), ["selected once"]);
}

#[test]
fn an_image_content_block_becomes_a_placeholder_and_is_carried() {
    let content = vec![
        acp::ToolCallContent::Content(acp::Content::new(ContentBlock::Text(TextContent::new(
            "the tree",
        )))),
        acp::ToolCallContent::Content(acp::Content::new(ContentBlock::Image(
            acp::ImageContent::new("AAAA", "image/png"),
        ))),
    ];
    let (ok, output, images) = finished(ToolCallStatus::Completed, &content).unwrap();
    assert!(ok);
    assert!(output.contains("the tree"), "{output}");
    assert!(output.contains("[image image/png, 3 B]"), "{output}");
    assert_eq!(
        images,
        [ToolImage {
            data: "AAAA".into(),
            mime_type: "image/png".into(),
        }]
    );
}

/// Claude's adapter as a standard client meets it: a command it sends to
/// the background keeps its terminal open past its result and closes it
/// after the turn; a foreground command's output rides in its terminal; and
/// a subagent comes as the RFD's `subagent_update`, its prompt as a
/// `session_message` to its own session.
fn background_agent(
    capabilities: Arc<Mutex<Option<Value>>>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let running = agent_client_protocol::Agent
            .v1()
            .name("background")
            .on_receive_request(
                async move |request: RawInitialize, responder: Responder<InitializeResponse>, _cx| {
                    *capabilities.lock().unwrap() = request.0.get("clientCapabilities").cloned();
                    responder.respond(
                        InitializeResponse::new(ProtocolVersion::V1)
                            .agent_info(Implementation::new("background", "1.0.0")),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: NewSessionRequest,
                            responder: Responder<NewSessionResponse>,
                            _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new("parent")))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: PromptRequest,
                            responder: Responder<PromptResponse>,
                            cx: ConnectionTo<Client>| {
                    let say = |session: &str, update: Value| {
                        cx.send_notification(RawSessionUpdate {
                            session_id: session.to_string(),
                            update,
                        })
                    };
                    let command = |id: &str, title: &str| {
                        serde_json::json!({
                            "sessionUpdate": "tool_call",
                            "toolCallId": id,
                            "title": title,
                            "kind": "execute",
                            "status": "in_progress",
                            "content": [{ "type": "terminal", "terminalId": id }],
                            "_meta": { "claudeCode": { "toolName": "Bash" }, "terminal_info": { "terminal_id": id } },
                        })
                    };
                    say("parent", command("c1", "python3 crawl.py sites2 300"))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "c1",
                        "status": "completed",
                        "content": [{ "type": "terminal", "terminalId": "c1" }],
                        "_meta": {
                            "terminal_info": { "terminal_id": "c1" },
                            "terminal_output": { "terminal_id": "c1", "data": "Command running in background with ID: b1" },
                        },
                    }))?;
                    say("parent", command("c2", "ls"))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "c2",
                        "status": "completed",
                        "content": [{ "type": "terminal", "terminalId": "c2" }],
                        "_meta": {
                            "terminal_info": { "terminal_id": "c2" },
                            "terminal_output": { "terminal_id": "c2", "data": "sites2" },
                            "terminal_exit": { "terminal_id": "c2", "exit_code": 0, "signal": null },
                        },
                    }))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "subagent_update",
                        "sessionId": "child-1",
                        "title": "Edge cases",
                        "description": "Explore",
                        "capabilities": { "cancel": {} },
                        "state": { "state": "running" },
                    }))?;
                    say("child-1", serde_json::json!({
                        "sessionUpdate": "session_message",
                        "messageId": "a1",
                        "senderSessionId": "parent",
                        "recipientSessionId": "child-1",
                        "content": [{ "type": "text", "text": "Find the edge cases." }],
                    }))?;
                    say("child-1", serde_json::json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "Three edge cases." },
                    }))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "subagent_update",
                        "sessionId": "child-1",
                        "state": { "state": "idle", "stopReason": "end_turn" },
                    }))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "The crawl is running." },
                    }))?;
                    let answered = responder.respond(PromptResponse::new(StopReason::EndTurn));
                    // The crawl writes as it runs, a piece and then its whole
                    // output, and its last piece comes with its end.
                    say("parent", serde_json::json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "c1",
                        "_meta": { "terminal_output_delta": { "terminal_id": "c1", "data": "site 1\n" } },
                    }))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "c1",
                        "_meta": { "terminal_output": { "terminal_id": "c1", "data": "site 1\nsite 2\n" } },
                    }))?;
                    // The crawl ends after the turn: its terminal closes.
                    say("parent", serde_json::json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "c1",
                        "_meta": {
                            "terminal_output_delta": { "terminal_id": "c1", "data": "done\n" },
                            "terminal_exit": { "terminal_id": "c1", "exit_code": null, "signal": null },
                        },
                    }))?;
                    answered
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
        if let Err(error) = running {
            eprintln!("the background agent ended: {error}");
        }
    }
}

/// Hotline asks only what a standard client asks: the subagents RFD and the
/// terminal extension, never an editor's own extension. From those, a
/// command left running past its result is a background run that ends when
/// its terminal closes, after the turn, its output reported to its run as it
/// writes it; a foreground command's output still
/// reaches the turn; and an RFD subagent is a run with its prompt and words.
#[tokio::test(flavor = "multi_thread")]
async fn a_standard_clients_signals_show_background_commands_and_rfd_subagents() {
    use crate::contract::RunKind;
    let capabilities = Arc::new(Mutex::new(None));
    let agent = background_agent(capabilities.clone());
    let held = room("background-room");
    let ada = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch("background"),
        "claude".to_string(),
        String::new(),
        TeammateTools::new(&held, "ada"),
    );
    tokio::spawn(agent);
    let mut reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&ada, client_transport()).await.unwrap();
    let asked = capabilities.lock().unwrap().clone().unwrap();
    assert_eq!(asked["subagents"], serde_json::json!({}));
    assert_eq!(asked["_meta"]["terminal_output"], true);
    assert!(
        asked["_meta"].get("jetbrains").is_none(),
        "Hotline does not name itself an editor's client: {asked}"
    );

    let mut updates = driver
        .prompt("crawl them".to_string(), Vec::new(), Reach::Workspace)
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
    let results: Vec<(String, String)> = turn
        .iter()
        .filter_map(|update| match update {
            Update::ToolResult {
                call_id, output, ..
            } => Some((call_id.clone(), output.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        results,
        [
            (
                "c1".to_string(),
                "Command running in background with ID: b1".to_string()
            ),
            ("c2".to_string(), "sites2".to_string()),
        ],
        "a command's output comes from its terminal"
    );
    // The call that sent the crawl to the background is written again as the
    // start of its run, before its result, so its step reads "Started a
    // command" and the run's line stands for it; the foreground `ls` stays
    // the command it was.
    let kinds: Vec<(&str, &str)> = turn
        .iter()
        .filter_map(|update| match update {
            Update::ToolCall { call_id, kind, .. } => Some((call_id.as_str(), kind.as_str())),
            Update::ToolResult { call_id, .. } => Some((call_id.as_str(), "result")),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("c1", "execute"),
            ("c1", super::super::translate::BACKGROUND_COMMAND),
            ("c1", "result"),
            ("c2", "execute"),
            ("c2", "result"),
        ]
    );

    let mut reported = Vec::new();
    for _ in 0..500 {
        while let Ok(report) = reports.try_recv() {
            reported.push(report);
        }
        if reported
            .iter()
            .any(|report| matches!(report, SubagentReport::Ended { child, .. } if child == "c1"))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let message_id = reported
        .iter()
        .find_map(|report| match report {
            SubagentReport::Update {
                update: Update::Message { id, .. },
                ..
            } => Some(id.clone()),
            _ => None,
        })
        .expect("the subagent's words");
    assert_eq!(
        reported,
        [
            SubagentReport::Started {
                child: "c1".to_string(),
                kind: RunKind::Shell,
                title: "python3 crawl.py sites2 300".to_string(),
                task: "python3 crawl.py sites2 300".to_string(),
            },
            SubagentReport::Started {
                child: "child-1".to_string(),
                kind: RunKind::Subagent,
                title: "Edge cases".to_string(),
                task: String::new(),
            },
            SubagentReport::Told {
                child: "child-1".to_string(),
                text: "Find the edge cases.".to_string(),
            },
            SubagentReport::Update {
                child: "child-1".to_string(),
                update: Update::Message {
                    kind: MessageKind::Agent,
                    id: message_id,
                    text: "Three edge cases.".to_string(),
                },
            },
            SubagentReport::Ended {
                child: "child-1".to_string(),
                status: SubagentStatus::Done,
            },
            SubagentReport::Output {
                child: "c1".to_string(),
                text: "site 1\n".to_string(),
                replaces: false,
            },
            SubagentReport::Output {
                child: "c1".to_string(),
                text: "site 1\nsite 2\n".to_string(),
                replaces: true,
            },
            SubagentReport::Output {
                child: "c1".to_string(),
                text: "done\n".to_string(),
                replaces: false,
            },
            SubagentReport::Ended {
                child: "c1".to_string(),
                status: SubagentStatus::Done,
            },
        ]
    );
}

/// The RFD's updates, read the way the driver reads them.
#[test]
fn an_rfd_subagent_update_is_read_as_its_start_or_its_end() {
    use super::super::session::{Announced, announced};
    let update = |state: Value| {
        announced(&serde_json::json!({
            "sessionUpdate": "subagent_update",
            "sessionId": "c",
            "description": "Explore",
            "state": state,
        }))
    };
    assert_eq!(
        update(serde_json::json!({ "state": "running" })),
        Some(Announced::Spawned {
            child: "c".into(),
            title: "Explore".into(),
            task: String::new(),
        }),
        "no title falls back to the description"
    );
    for (state, status) in [
        (
            serde_json::json!({ "state": "idle", "stopReason": "end_turn" }),
            SubagentStatus::Done,
        ),
        (
            serde_json::json!({ "state": "idle", "stopReason": "error" }),
            SubagentStatus::Failed,
        ),
        (
            serde_json::json!({ "state": "idle", "stopReason": "cancelled" }),
            SubagentStatus::Cancelled,
        ),
        (
            serde_json::json!({ "state": "idle" }),
            SubagentStatus::Cancelled,
        ),
        (
            serde_json::json!({ "state": "unknown" }),
            SubagentStatus::Cancelled,
        ),
    ] {
        assert_eq!(
            update(state.clone()),
            Some(Announced::Ended {
                child: "c".into(),
                status
            }),
            "{state}"
        );
    }
    // The child's own report to its parent is not what it was told.
    assert_eq!(
        announced(&serde_json::json!({
            "sessionUpdate": "session_message",
            "senderSessionId": "c",
            "recipientSessionId": "c",
            "content": [{ "type": "text", "text": "Done." }],
        })),
        None
    );
}

/// One turn as the real harnesses send it, from Quill's turn of 2026-11-12
/// 16:09 in the dev desk (Claude Code through claude-agent-acp 0.106, the
/// "four helpers" comparison chart: `transcripts/1e615299…/1.jsonl`, lines
/// 804-843), with Codex 2.6's shapes for the same tools from its adapter's
/// source, since no Codex turn on the dev desk has called them yet. Claude
/// says what it is on through `mcp__hotline__activity`, runs a command of its
/// own, starts four helpers that it announces with the RFD's
/// `subagent_update` and their prompts as `session_message`s whose id is the
/// launch's own (the launch call itself is never shown), fails to start a
/// fifth (the adapter shows that launch, failed, titled by its description),
/// and says what came of it through `mcp__hotline__outcome`. Codex says what
/// it is on through `mcp.hotline.activity` and fails a `spawnAgent`.
fn real_starts_agent() -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let running = agent_client_protocol::Agent
            .v1()
            .name("real-starts")
            .on_receive_request(
                async move |_request: RawInitialize, responder: Responder<InitializeResponse>, _cx| {
                    responder.respond(InitializeResponse::new(ProtocolVersion::V1))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: NewSessionRequest,
                            responder: Responder<NewSessionResponse>,
                            _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new("parent")))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: PromptRequest,
                            responder: Responder<PromptResponse>,
                            cx: ConnectionTo<Client>| {
                    let say = |session: &str, update: Value| {
                        cx.send_notification(RawSessionUpdate {
                            session_id: session.to_string(),
                            update,
                        })
                    };
                    let done = |id: &str, title: &str, kind: &str, meta: Value, input: Value| {
                        serde_json::json!({
                            "sessionUpdate": "tool_call",
                            "toolCallId": id,
                            "title": title,
                            "kind": kind,
                            "status": "completed",
                            "rawInput": input,
                            "content": [{ "type": "content", "content": { "type": "text", "text": "Noted." } }],
                            "_meta": meta,
                        })
                    };
                    let claude = |name: &str| serde_json::json!({ "claudeCode": { "toolName": name } });
                    say("parent", done(
                        "toolu_01NdUJc9fnzhTay6TEygqB9Z",
                        "mcp__hotline__activity",
                        "other",
                        claude("mcp__hotline__activity"),
                        serde_json::json!({ "type": "searching", "message": "Checking each tool's features at the source" }),
                    ))?;
                    for (child, launch, group) in [
                        ("sub-a", "toolu_a", "A"),
                        ("sub-b", "toolu_b", "B"),
                        ("sub-c", "toolu_c", "C"),
                        ("sub-d", "toolu_d", "D"),
                    ] {
                        say("parent", serde_json::json!({
                            "sessionUpdate": "subagent_update",
                            "sessionId": child,
                            "title": format!("Profile agent tools group {group}"),
                            "capabilities": { "cancel": {} },
                            "state": { "state": "running" },
                        }))?;
                        say(child, serde_json::json!({
                            "sessionUpdate": "session_message",
                            "messageId": launch,
                            "senderSessionId": "parent",
                            "recipientSessionId": child,
                            "senderMessageId": launch,
                            "content": [{ "type": "text", "text": format!("Profile group {group}.") }],
                        }))?;
                    }
                    say("parent", done(
                        "toolu_01Lz9mnJkGDZVxVrVPRq3jNC",
                        "cd /Users/george/Projects/personal/hotline && git tag --sort=-creatordate | head -2",
                        "execute",
                        claude("Bash"),
                        serde_json::json!({
                            "command": "cd /Users/george/Projects/personal/hotline && git tag --sort=-creatordate | head -2",
                            "description": "Check Hotline release and docs for its own row",
                        }),
                    ))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "tool_call",
                        "toolCallId": "toolu_e",
                        "title": "Profile agent tools group E",
                        "kind": "think",
                        "status": "failed",
                        "rawInput": { "description": "Profile agent tools group E", "prompt": "Profile group E.", "subagent_type": "general-purpose", "run_in_background": true },
                        "content": [{ "type": "content", "content": { "type": "text", "text": "Agent type 'general-purpose' is not available." } }],
                        "_meta": claude("Agent"),
                    }))?;
                    say("parent", done(
                        "toolu_012WrgRKgx1iys2LLvEN3iGX",
                        "mcp__hotline__outcome",
                        "other",
                        claude("mcp__hotline__outcome"),
                        serde_json::json!({ "type": "made", "message": "Comparison chart of 16 agent tools vs Hotline" }),
                    ))?;
                    say("parent", done(
                        "call_codex_activity",
                        "mcp.hotline.activity",
                        "execute",
                        serde_json::json!({ "is_mcp_tool_call": true }),
                        serde_json::json!({ "server": "hotline", "tool": "activity", "arguments": { "type": "reading" } }),
                    ))?;
                    say("parent", serde_json::json!({
                        "sessionUpdate": "tool_call",
                        "toolCallId": "call_codex_spawn",
                        "title": "spawnAgent",
                        "kind": "other",
                        "status": "failed",
                        "rawInput": {
                            "prompt": "Profile group F.",
                            "senderThreadId": "thr_root",
                            "receiverThreadIds": [],
                            "agentsStates": {},
                            "model": null,
                            "reasoningEffort": null,
                            "status": "failed",
                        },
                    }))?;
                    responder.respond(PromptResponse::new(StopReason::EndTurn))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
        if let Err(error) = running {
            eprintln!("the real-starts agent ended: {error}");
        }
    }
}

/// Each step reaches the turn under the desk's kind for the tool behind it:
/// the two Hotline tools Claude calls and the one Codex calls are Hotline's,
/// so their steps are the lines they wrote and not steps; a launch that
/// failed is the start of a helper, failed, in the desk's words, from Claude
/// and from Codex alike; an unrelated command stays the command it is; and
/// four helpers announced with no launch shown are four runs and no step.
#[tokio::test(flavor = "multi_thread")]
async fn real_harnesses_starts_and_declarations_reach_the_turn_under_the_desks_kinds() {
    use crate::contract::RunKind;
    let held = room("real-starts-room");
    let quill = persona(&scratch_cwd(), Vec::new());
    let driver = ChildAgent::new(
        scratch("real-starts"),
        "claude".to_string(),
        String::new(),
        TeammateTools::new(&held, "quill"),
    );
    tokio::spawn(real_starts_agent());
    let mut reports = Driver::subscribe_subagents(&driver).unwrap();
    driver.handshake(&quill, client_transport()).await.unwrap();
    let mut updates = driver
        .prompt(
            "compare the desks".to_string(),
            Vec::new(),
            Reach::Workspace,
        )
        .await;
    // Each step as the tape will say it: its kind, and its words from its
    // title, its kind and the agent's own description of it.
    let mut steps: Vec<(String, String, String, Option<String>)> = Vec::new();
    loop {
        match next(&mut updates).await {
            Update::ToolCall {
                call_id,
                title,
                kind,
            } => steps.push((call_id, title, kind, None)),
            Update::ToolSaid { call_id, words } => {
                if let Some(step) = steps.iter_mut().find(|step| step.0 == call_id) {
                    step.3 = Some(words);
                }
            }
            Update::Turn { .. } => break,
            _ => {}
        }
    }
    let said: Vec<(&str, &str, String, String)> = steps
        .iter()
        .map(|(id, title, kind, words)| {
            let said = crate::glance::step_said(title, kind, words.as_deref());
            (id.as_str(), kind.as_str(), said.key, said.one)
        })
        .collect();
    let line = |id: &'static str, kind: &'static str, key: &str, one: &str| {
        (id, kind, key.to_string(), one.to_string())
    };
    assert_eq!(
        said,
        [
            line(
                "toolu_01NdUJc9fnzhTay6TEygqB9Z",
                "mcp__hotline__activity",
                "activity",
                "Said what it is on"
            ),
            line(
                "toolu_01Lz9mnJkGDZVxVrVPRq3jNC",
                "execute",
                "own:execute",
                "Check Hotline release and docs for its own row"
            ),
            line("toolu_e", SUBAGENT_LAUNCH, "subagent", "Started a helper"),
            line(
                "toolu_012WrgRKgx1iys2LLvEN3iGX",
                "mcp__hotline__outcome",
                "outcome",
                "Said what came of it"
            ),
            line(
                "call_codex_activity",
                "mcp__hotline__activity",
                "activity",
                "Said what it is on"
            ),
            line(
                "call_codex_spawn",
                SUBAGENT_LAUNCH,
                "subagent",
                "Started a helper"
            ),
        ]
    );

    let mut started = Vec::new();
    for _ in 0..200 {
        while let Ok(report) = reports.try_recv() {
            if let SubagentReport::Started { title, kind, .. } = report {
                started.push((title, kind));
            }
        }
        if started.len() == 4 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(
        started,
        ["A", "B", "C", "D"].map(|group| (
            format!("Profile agent tools group {group}"),
            RunKind::Subagent
        ))
    );
}

/// The briefing a reopened session holds, and the one it lost to a
/// compaction. The compactions are the adapters' own updates, captured from
/// a real `/compact` on 2026-11-21 (`tests/fixtures/acp/`).
mod briefing {
    use super::*;

    const CLAUDE_COMPACT: &str =
        include_str!("../../../../tests/fixtures/acp/claude-acp-0.78.0-compact.jsonl");
    const CODEX_COMPACT: &str =
        include_str!("../../../../tests/fixtures/acp/codex-acp-1.12.0-compact.jsonl");
    /// Claude's 0.113 with ACP's compaction signal and without it, and
    /// Codex's 2.12 with it, captured on 2026-11-28.
    const CLAUDE_0113_COMPACT: &str =
        include_str!("../../../../tests/fixtures/acp/claude-acp-0.113.0-compact.jsonl");
    const CLAUDE_0113_CALL: &str =
        include_str!("../../../../tests/fixtures/acp/claude-acp-0.113.0-compact-toolcall.jsonl");
    const CODEX_2121_COMPACT: &str =
        include_str!("../../../../tests/fixtures/acp/codex-acp-2.12.1-compact.jsonl");

    /// The updates of a captured compaction, sent on `session`. `failed`
    /// ends it the way the adapters end one that did not finish.
    fn compaction(captured: &str, session: &SessionId, failed: bool) -> Vec<SessionNotification> {
        captured
            .lines()
            .map(|line| {
                let mut notification: Value = serde_json::from_str(line).unwrap();
                let params = &mut notification["params"];
                params["sessionId"] = Value::String(session.0.to_string());
                if failed && params["update"]["status"] == "completed" {
                    params["update"]["status"] = Value::String("failed".into());
                }
                serde_json::from_value(params.take()).unwrap()
            })
            .collect()
    }

    /// An agent that reopens whatever session it is asked to load, keeps
    /// what each prompt said, and compacts its context when told
    /// `/compact` (or fails to, told `/compact fails`).
    fn compacting_agent(
        prompted: Arc<Mutex<Vec<Vec<String>>>>,
        captured: &'static str,
    ) -> impl std::future::Future<Output = ()> + Send + 'static {
        let transport = agent_pipes();
        async move {
            let running = agent_client_protocol::Agent
                .v1()
                .name("compacting")
                .on_receive_request(
                    async |request: InitializeRequest, responder, _cx| {
                        responder.respond(
                            InitializeResponse::new(request.protocol_version)
                                .agent_capabilities(AgentCapabilities::new().load_session(true)),
                        )
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async |_request: NewSessionRequest, responder, _cx| {
                        responder.respond(NewSessionResponse::new(SessionId::new("kept-session")))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async |_request: LoadSessionRequest, responder, _cx| {
                        responder.respond(LoadSessionResponse::new())
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    move |request: PromptRequest,
                          responder: Responder<PromptResponse>,
                          cx: ConnectionTo<Client>| {
                        let prompted = prompted.clone();
                        async move {
                            let said: Vec<String> = request
                                .prompt
                                .iter()
                                .map(|block| match block {
                                    ContentBlock::Text(text) => text.text.clone(),
                                    _ => "?".to_string(),
                                })
                                .collect();
                            let asked = said.last().cloned().unwrap_or_default();
                            prompted.lock().unwrap().push(said);
                            if let Some(how) = asked.strip_prefix("/compact") {
                                let failed = how.trim() == "fails";
                                for update in compaction(captured, &request.session_id, failed) {
                                    cx.send_notification(update)?;
                                }
                            }
                            responder.respond(PromptResponse::new(StopReason::EndTurn))
                        }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .connect_to(transport)
                .await;
            if let Err(error) = running {
                eprintln!("the compacting agent ended: {error}");
            }
        }
    }

    /// One start of the agent on `backend`: a new process, briefed with
    /// `standing` and a wake line that differs on every start, reopening
    /// the session it opened before when there was one.
    struct Start {
        driver: ChildAgent,
        prompted: Arc<Mutex<Vec<Vec<String>>>>,
        preamble: String,
        _room: Arc<crate::session::Room>,
    }

    async fn start(
        root: &Path,
        backend: &str,
        standing: &str,
        reopening: bool,
        captured: &'static str,
    ) -> Start {
        static STARTS: AtomicUsize = AtomicUsize::new(0);
        let started = STARTS.fetch_add(1, Ordering::SeqCst);
        let prompted = Arc::new(Mutex::new(Vec::new()));
        let agent = compacting_agent(prompted.clone(), captured);
        let held = room("briefing-room");
        let preamble = format!("{standing}\n\nThe last chapter ended {started} minutes ago.");
        let driver = ChildAgent::new(
            root.to_path_buf(),
            backend.to_string(),
            preamble.clone(),
            TeammateTools::new(&held, "ada"),
        )
        .with_standing(standing.to_string());
        tokio::spawn(agent);
        let checkpoints = if reopening {
            vec![SessionCheckpoint {
                backend_id: backend.to_string(),
                session_id: "kept-session".to_string(),
            }]
        } else {
            Vec::new()
        };
        let info = driver
            .handshake(&persona(&scratch_cwd(), checkpoints), client_transport())
            .await
            .unwrap();
        assert_eq!(info.context_restored, reopening);
        Start {
            driver,
            prompted,
            preamble,
            _room: held,
        }
    }

    impl Start {
        /// Says `text` and waits the turn out; what the agent was sent.
        async fn say(&self, text: &str) -> Vec<String> {
            let mut updates = self
                .driver
                .prompt(text.to_string(), Vec::new(), Reach::Workspace)
                .await;
            assert_eq!(turn_end(&mut updates).await, "end_turn");
            self.prompted.lock().unwrap().last().cloned().unwrap()
        }
    }

    const STANDING: &str = "You are Ada. Keep the harbour running.";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_restored_session_with_the_same_briefing_is_not_briefed_again() {
        for (backend, captured) in [("claude-acp", CLAUDE_COMPACT), ("codex-acp", CODEX_COMPACT)] {
            let root = scratch("briefing-same");
            let first = start(&root, backend, STANDING, false, captured).await;
            assert_eq!(first.say("hello").await, [first.preamble.as_str(), "hello"]);
            drop(first);

            let again = start(&root, backend, STANDING, true, captured).await;
            assert_eq!(again.say("carry on").await, ["carry on"], "{backend}");
            assert_eq!(again.say("and on").await, ["and on"], "{backend}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_restored_session_is_briefed_again_when_its_standing_text_changed() {
        let root = scratch("briefing-changed");
        let first = start(&root, "claude-acp", STANDING, false, CLAUDE_COMPACT).await;
        first.say("hello").await;
        drop(first);

        let edited = "You are Ada. Keep the harbour running, and the lighthouse.";
        let again = start(&root, "claude-acp", edited, true, CLAUDE_COMPACT).await;
        assert_eq!(
            again.say("carry on").await,
            [again.preamble.as_str(), "carry on"]
        );
        assert_eq!(again.say("and on").await, ["and on"]);
        drop(again);

        // The edited briefing is the one it holds now.
        let third = start(&root, "claude-acp", edited, true, CLAUDE_COMPACT).await;
        assert_eq!(third.say("still there").await, ["still there"]);
    }

    /// A backend whose compaction Hotline never sees is briefed on every new
    /// process, which is the only thing that gives it a compacted briefing
    /// back.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_restored_session_on_a_backend_without_a_compaction_signal_is_briefed_as_before() {
        let root = scratch("briefing-unsignalled");
        let first = start(&root, "cursor", STANDING, false, CLAUDE_COMPACT).await;
        assert_eq!(first.say("hello").await, [first.preamble.as_str(), "hello"]);
        drop(first);

        let again = start(&root, "cursor", STANDING, true, CLAUDE_COMPACT).await;
        assert_eq!(
            again.say("carry on").await,
            [again.preamble.as_str(), "carry on"]
        );
        assert_eq!(again.say("and on").await, ["and on"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_completed_compaction_sends_the_standing_briefing_once_on_the_next_prompt() {
        for (backend, captured) in [
            ("claude-acp", CLAUDE_COMPACT),
            ("codex-acp", CODEX_COMPACT),
            ("claude-acp", CLAUDE_0113_COMPACT),
            ("claude-acp", CLAUDE_0113_CALL),
            ("codex-acp", CODEX_2121_COMPACT),
        ] {
            let root = scratch("briefing-compacted");
            let agent = start(&root, backend, STANDING, false, captured).await;
            assert_eq!(agent.say("hello").await, [agent.preamble.as_str(), "hello"]);
            assert_eq!(agent.say("/compact").await, ["/compact"]);
            // The standing part only: the wake line is a moment that passed.
            assert_eq!(agent.say("next").await, [STANDING, "next"], "{backend}");
            assert_eq!(agent.say("after").await, ["after"], "{backend}");
            drop(agent);

            // What it was told after the compaction is what it holds.
            let again = start(&root, backend, STANDING, true, captured).await;
            assert_eq!(again.say("carry on").await, ["carry on"], "{backend}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_compaction_does_not_resend_the_briefing() {
        for captured in [CLAUDE_COMPACT, CLAUDE_0113_COMPACT, CLAUDE_0113_CALL] {
            let root = scratch("briefing-failed");
            let agent = start(&root, "claude-acp", STANDING, false, captured).await;
            agent.say("hello").await;
            assert_eq!(agent.say("/compact fails").await, ["/compact fails"]);
            assert_eq!(agent.say("next").await, ["next"]);
            drop(agent);

            let again = start(&root, "claude-acp", STANDING, true, captured).await;
            assert_eq!(again.say("carry on").await, ["carry on"]);
        }
    }

    /// The record goes with the compaction, not with the next prompt, so a
    /// restart in between still briefs.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_compaction_before_a_restart_still_gets_the_briefing_after_it() {
        let root = scratch("briefing-compacted-restart");
        let agent = start(&root, "claude-acp", STANDING, false, CLAUDE_COMPACT).await;
        agent.say("hello").await;
        agent.say("/compact").await;
        drop(agent);

        let again = start(&root, "claude-acp", STANDING, true, CLAUDE_COMPACT).await;
        assert_eq!(
            again.say("carry on").await,
            [again.preamble.as_str(), "carry on"]
        );
        assert_eq!(again.say("and on").await, ["and on"]);
    }
}
