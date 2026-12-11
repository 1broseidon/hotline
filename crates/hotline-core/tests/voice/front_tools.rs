use super::*;

/// The front answers from the teammate's own tools: a question about what
/// was worked on is answered from `search_thread` with the result handed
/// back for the front to speak, and nothing sent to the teammate or posted
/// to its conversation. A tool the front was not given is refused through
/// the same handler, and changing the teammate's grants refuses the next call.
#[tokio::test]
async fn a_front_call_answers_from_a_desk_side_tool_and_a_revoked_grant_is_refused() {
    let mut desk = front_desk(true, 64).await;
    let root = desk.root.path().to_path_buf();
    let socket = &mut desk.socket;
    let (provider, _requests) = provider_seeing(TAGGED_REPLY).await;
    let saved = answer(socket, 90, json!({"cmd":"credential.custom_save","params":{"draft":{"name":"Front fixture","baseUrl":provider,"api":"chat_completions","models":["test"],"secret":"fixture-key"}}})).await;
    assert_eq!(saved["ok"], true);
    let persona = answer(socket, 91, json!({"cmd":"persona.create","params":{"draft":{"name":"Mack","goal":"Check the PR.","cwd":root.to_str().unwrap()}}})).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let started = answer(
        socket,
        92,
        json!({"cmd":"session.start","params":{"personaId":persona}}),
    )
    .await;
    assert_eq!(started["ok"], true);
    // Earlier work, in the conversation the search reads.
    let typed = answer(socket, 93, json!({"cmd":"session.prompt","params":{"personaId":persona,"text":"we fixed the zebracrossing scheduler bug"}})).await;
    assert_eq!(typed["ok"], true, "{typed}");
    let tape = hotline_core::log::StreamId::Tape(persona.clone());
    common::until("the teammate's turn ends", || {
        desk.log
            .load(&tape)
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    let call = Uuid::new_v4().to_string();
    let started = answer(
        socket,
        1,
        json!({"cmd":"voice.call_start","params":{"callId":call,"personaId":persona,"mode":"front"}}),
    )
    .await;
    assert_eq!(started["ok"], true, "{started}");
    common::until("the front is opened", || {
        desk.front.config.lock().unwrap().is_some()
    })
    .await;
    let turns = desk.log.load(&tape).len();

    let tool_result = |call_id: &'static str, name: &'static str, arguments: Value| {
        let events = desk.events.clone();
        async move {
            events
                .send(Ok(RealtimeEvent::ToolCall {
                    call_id: call_id.into(),
                    name: name.into(),
                    arguments: arguments.to_string(),
                }))
                .await
                .unwrap();
        }
    };
    tool_result(
        "s1",
        "search_thread",
        json!({"query":"zebracrossing scheduler"}),
    )
    .await;
    let Asked::ToolResult {
        call_id,
        output,
        reply,
    } = next_asked(&mut desk.asked).await
    else {
        panic!("the search went unanswered")
    };
    assert_eq!(call_id, "s1");
    assert!(output.contains("zebracrossing"), "{output}");
    assert!(reply, "the front speaks once it has the result");
    assert_eq!(
        desk.log.load(&tape).len(),
        turns,
        "a lookup sends nothing to the teammate and posts nothing"
    );

    // Not on the front's list: refused by the handler, not by the model.
    tool_result("d1", "send_file", json!({"path":"x"})).await;
    // Not a tool of the room at all.
    let Asked::ToolResult { output, .. } = next_asked(&mut desk.asked).await else {
        panic!("the refusal went unanswered")
    };
    assert!(
        output.contains("There is no tool called send_file"),
        "{output}"
    );

    // All writes go through the work routes; a front cannot post itself.
    tool_result("p1", "post_to_chat", json!({"text":"not written"})).await;
    let Asked::ToolResult { output, .. } = next_asked(&mut desk.asked).await else {
        panic!("no refusal")
    };
    assert!(output.contains("There is no tool"));
    // Revoking a grant on the card refuses the next call.
    let patched = answer(socket, 94, json!({"cmd":"persona.update","params":{"id":persona,"patch":{"mcpPolicy":{"mode":"all","serverIds":[]}}}})).await;
    assert_eq!(patched["ok"], true, "{patched}");
    tool_result("s2", "search_thread", json!({"query":"zebracrossing"})).await;
    let Asked::ToolResult { output, .. } = next_asked(&mut desk.asked).await else {
        panic!("the revoked search went unanswered")
    };
    assert!(output.contains("revoked"), "{output}");
    desk.events
        .send(Ok(RealtimeEvent::Heard("Write a plan.".into())))
        .await
        .unwrap();
    tool_result("w2", "tell_teammate", json!({"words":"Write a plan."})).await;
    let Asked::ToolResult { output, .. } = next_asked(&mut desk.asked).await else {
        panic!("the revoked work went unanswered")
    };
    assert!(output.contains("revoked"), "{output}");
    assert!(
        !desk
            .log
            .load(&hotline_core::log::StreamId::Call(call))
            .iter()
            .any(|line| line["kind"] == "turn")
    );
    assert_eq!(desk.log.load(&tape).len(), turns);
}

/// GPT-Live takes the same path as a model with tools: a delegation naming
/// a read tool (a JSON object, as GPT-Live was once told to send and is
/// still taken; it is now told to delegate in plain words and is named no
/// tool) runs that tool on the desk through the same desk-side tools
/// another model's call to it does (its line on the call's thread, its time
/// limit and size cap, the teammate's lease), and its answer comes back for
/// the front to speak; nothing is sent to the teammate. A delegation naming
/// a tool the front does not hold is work for the main conversation, never
/// dropped, and a revoked grant refuses the next lookup as it refuses Grok's.
#[tokio::test]
async fn a_gpt_live_delegation_naming_a_read_tool_runs_it_on_the_desk() {
    let mut desk = front_desk_with(true, 64, true).await;
    let root = desk.root.path().to_path_buf();
    let socket = &mut desk.socket;
    let (provider, _requests) = provider_seeing(TAGGED_REPLY).await;
    let saved = answer(socket, 90, json!({"cmd":"credential.custom_save","params":{"draft":{"name":"Front fixture","baseUrl":provider,"api":"chat_completions","models":["test"],"secret":"fixture-key"}}})).await;
    assert_eq!(saved["ok"], true);
    let persona = answer(socket, 91, json!({"cmd":"persona.create","params":{"draft":{"name":"Mack","goal":"Check the PR.","cwd":root.to_str().unwrap()}}})).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let started = answer(
        socket,
        92,
        json!({"cmd":"session.start","params":{"personaId":persona}}),
    )
    .await;
    assert_eq!(started["ok"], true);
    let typed = answer(socket, 93, json!({"cmd":"session.prompt","params":{"personaId":persona,"text":"we fixed the zebracrossing scheduler bug"}})).await;
    assert_eq!(typed["ok"], true, "{typed}");
    let tape = hotline_core::log::StreamId::Tape(persona.clone());
    common::until("the teammate's turn ends", || {
        desk.log
            .load(&tape)
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    let call = Uuid::new_v4().to_string();
    let started = answer(
        socket,
        1,
        json!({"cmd":"voice.call_start","params":{"callId":call,"personaId":persona,"mode":"front"}}),
    )
    .await;
    assert_eq!(started["ok"], true, "{started}");
    common::until("the front is opened", || {
        desk.front.config.lock().unwrap().is_some()
    })
    .await;
    let instructions = desk
        .front
        .config
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .instructions
        .clone();
    assert!(
        !instructions.contains("search_thread") && instructions.contains("## Backend use"),
        "a delegating front is told to delegate, and is named no tool: {instructions}"
    );
    let turns = desk.log.load(&tape).len();
    let delegate = |call_id: &'static str, text: Value| {
        let events = desk.events.clone();
        async move {
            events
                .send(Ok(RealtimeEvent::Delegated {
                    call_id: call_id.into(),
                    text: text.to_string(),
                }))
                .await
                .unwrap();
        }
    };

    delegate(
        "s1",
        json!({"tool":"search_thread","query":"zebracrossing scheduler"}),
    )
    .await;
    let Asked::ToolResult {
        call_id,
        output,
        reply,
    } = next_asked(&mut desk.asked).await
    else {
        panic!("the lookup went unanswered")
    };
    assert_eq!(call_id, "s1");
    assert!(output.contains("zebracrossing"), "{output}");
    assert!(reply, "the front speaks once it has the result");
    assert_eq!(
        desk.log.load(&tape).len(),
        turns,
        "a lookup sends nothing to the teammate and posts nothing"
    );
    let lines = desk
        .log
        .load(&hotline_core::log::StreamId::Call(call.clone()));
    assert!(
        lines.iter().any(|line| line["kind"] == "tool"
            && line["title"] == "search_thread"
            && line["status"] == "completed"
            && line["output"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("zebracrossing"))),
        "the desk-side tool kept its line on the call: {lines:?}"
    );

    // The teammate's lease governs a delegated lookup as it does Grok's.
    let patched = answer(socket, 94, json!({"cmd":"persona.update","params":{"id":persona,"patch":{"mcpPolicy":{"mode":"all","serverIds":[]}}}})).await;
    assert_eq!(patched["ok"], true, "{patched}");
    delegate(
        "s2",
        json!({"tool":"search_thread","query":"zebracrossing"}),
    )
    .await;
    let Asked::ToolResult { output, .. } = next_asked(&mut desk.asked).await else {
        panic!("the revoked lookup went unanswered")
    };
    assert!(output.contains("revoked"), "{output}");
}

/// A front that runs no tools itself (GPT-Live) delegates everything: the
/// adapter reports the delegation's text as it came, and the core routes it
/// exactly as another model's `tell_teammate`, into the main conversation as the
/// person's line said on the call. The reply is said on the call once and is
/// written to the chat as the conversation's own reply. Changed from pinning
/// the call-thread clone (ADR 0008, amended 2026-12-07).
#[tokio::test]
async fn gpt_live_delegation_reaches_the_main_conversation_through_the_same_route() {
    let mut desk = front_desk_with(true, 64, true).await;
    let root = desk.root.path().to_path_buf();
    let socket = &mut desk.socket;
    let (provider, _requests) = provider_seeing(TAGGED_REPLY).await;
    let saved = answer(socket, 90, json!({"cmd":"credential.custom_save","params":{"draft":{"name":"Front fixture","baseUrl":provider,"api":"chat_completions","models":["test"],"secret":"fixture-key"}}})).await;
    assert_eq!(saved["ok"], true);
    let persona = answer(socket, 91, json!({"cmd":"persona.create","params":{"draft":{"name":"Mack","goal":"Check the PR.","cwd":root.to_str().unwrap()}}})).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    answer(
        socket,
        92,
        json!({"cmd":"session.start","params":{"personaId":persona}}),
    )
    .await;
    let typed = answer(socket, 93, json!({"cmd":"session.prompt","params":{"personaId":persona,"text":"we fixed the zebracrossing scheduler bug"}})).await;
    assert_eq!(typed["ok"], true, "{typed}");
    let tape = hotline_core::log::StreamId::Tape(persona.clone());
    common::until("the teammate's turn ends", || {
        desk.log
            .load(&tape)
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    let call = Uuid::new_v4().to_string();
    let started = answer(
        socket,
        1,
        json!({"cmd":"voice.call_start","params":{"callId":call,"personaId":persona,"mode":"front"}}),
    )
    .await;
    assert_eq!(started["ok"], true, "{started}");
    common::until("the front is opened", || {
        desk.front.config.lock().unwrap().is_some()
    })
    .await;
    let declared: Vec<String> = desk
        .front
        .config
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert!(
        declared.contains(&"search_thread".to_string()),
        "{declared:?}"
    );

    // The person asks, then the delegation, as the GPT-Live adapter reports
    // it: the model's text.
    desk.events
        .send(Ok(RealtimeEvent::Heard("What did we fix?".into())))
        .await
        .unwrap();
    desk.events
        .send(Ok(RealtimeEvent::Delegated {
            call_id: "d1".into(),
            text: json!({ "words": "what did we fix?", "action": "work" }).to_string(),
        }))
        .await
        .unwrap();
    let Asked::ToolResult {
        call_id,
        output,
        reply,
    } = next_asked(&mut desk.asked).await
    else {
        panic!("the lookup went unanswered")
    };
    assert_eq!(call_id, "d1");
    assert!(
        output.contains("Work accepted in my main conversation"),
        "{output}"
    );
    assert!(!reply);
    // The reply is said on the call once, its spoken version only.
    let said = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(Asked::Say(text)) = desk.asked.recv().await {
                return text;
            }
        }
    })
    .await
    .expect("the main conversation's reply is said on the call");
    assert_eq!(said, "The checks passed.");
    common::until("the main conversation's turn ends", || {
        desk.log
            .load(&tape)
            .iter()
            .filter(|event| event["kind"] == "turn")
            .count()
            >= 2
    })
    .await;
    let dm = desk.log.load(&tape);
    let line = dm
        .iter()
        .find(|event| {
            event["kind"] == "user"
                && event["text"]
                    == hotline_voice::test_support::brief("What did we fix?", "what did we fix?")
        })
        .expect("the person's line is in the main conversation");
    assert!(
        line["id"]
            .as_str()
            .is_some_and(|id| id.starts_with(&format!("voice:{call}:"))),
        "marked as said on this call: {line}"
    );
    let at = dm.iter().position(|event| event == line).unwrap();
    let replies: Vec<_> = dm[at..]
        .iter()
        .filter(|event| event["kind"] == "agent" && event["text"] == TAGGED_WRITTEN)
        .collect();
    assert_eq!(
        replies.len(),
        1,
        "the written table reaches chat once: {dm:?}"
    );
    assert!(replies[0].get("from").is_none(), "{:?}", replies[0]);
    assert_eq!(
        replies[0]["spoken"], "The checks passed.",
        "kept as what was said"
    );
    assert!(
        !desk
            .log
            .load(&hotline_core::log::StreamId::Call(call.clone()))
            .iter()
            .any(|event| event["kind"] == "turn"),
        "no agent works on the call's own thread"
    );
}

/// A call with three exchanges and one hand-off leaves the hand-off as the
/// person's line said on the call with its reply, and one summary, in the
/// DM, and none of the front's own turns. Changed: the hand-off used to run
/// on the call's thread and never enter the DM (ADR 0008, amended 2026-12-07).
#[tokio::test]
async fn a_front_call_posts_one_summary_to_the_dm_and_not_its_turns() {
    let mut desk = front_desk(true, 64).await;
    let root = desk.root.path().to_path_buf();
    let socket = &mut desk.socket;
    let (provider, requests) = provider_seeing("The checks passed.").await;
    let saved = answer(socket, 90, json!({"cmd":"credential.custom_save","params":{"draft":{"name":"Front fixture","baseUrl":provider,"api":"chat_completions","models":["test"],"secret":"fixture-key"}}})).await;
    assert_eq!(saved["ok"], true);
    let persona = answer(socket, 91, json!({"cmd":"persona.create","params":{"draft":{"name":"Mack","goal":"Check the PR.","cwd":root.to_str().unwrap()}}})).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        answer(
            socket,
            92,
            json!({"cmd":"session.start","params":{"personaId":persona}})
        )
        .await["ok"],
        true
    );
    let call = Uuid::new_v4().to_string();
    let started = answer(
        socket,
        1,
        json!({"cmd":"voice.call_start","params":{"callId":call,"personaId":persona,"mode":"front"}}),
    )
    .await;
    assert_eq!(started["ok"], true, "{started}");
    send(socket, json!({"id":2,"sub":{"call":call}})).await;
    frame_where(socket, |f| f["sub"] == 2 && f["snapshot"].is_array()).await;
    common::until("the front is opened", || {
        desk.front.config.lock().unwrap().is_some()
    })
    .await;

    let handoff = "check the failing PR from monday";
    for (heard, said) in [
        ("hello there, can you hear me", "Loud and clear."),
        (handoff, "On it."),
        ("thanks, that is all for now", "Anytime."),
    ] {
        desk.events
            .send(Ok(RealtimeEvent::Heard(heard.into())))
            .await
            .unwrap();
        if heard == handoff {
            desk.events
                .send(Ok(RealtimeEvent::ToolCall {
                    call_id: "h1".into(),
                    name: "tell_teammate".into(),
                    arguments: json!({ "words": handoff }).to_string(),
                }))
                .await
                .unwrap();
            let Asked::ToolResult { .. } = next_asked(&mut desk.asked).await else {
                panic!("the hand-off went unanswered")
            };
        }
        desk.events
            .send(Ok(RealtimeEvent::Saying(said.into())))
            .await
            .unwrap();
        desk.events
            .send(Ok(RealtimeEvent::ResponseDone))
            .await
            .unwrap();
        frame_where(socket, |f| {
            f["event"]["type"] == "said" && f["event"]["text"] == said
        })
        .await;
    }
    let tape = hotline_core::log::StreamId::Tape(persona.clone());
    common::until("the teammate's turn ends", || {
        desk.log
            .load(&tape)
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    assert_eq!(
        answer(
            socket,
            3,
            json!({"cmd":"voice.call_end","params":{"callId":call}})
        )
        .await["ok"],
        true
    );
    closing_note_due(&desk.log, &call).await;
    common::until("the call posts to the conversation", || {
        desk.log.load(&tape).iter().any(is_call_post)
    })
    .await;
    let dm = desk.log.load(&tape);
    let users: Vec<&Value> = dm.iter().filter(|v| v["kind"] == "user").collect();
    assert_eq!(
        users.len(),
        1,
        "only the hand-off enters the main conversation: {dm:?}"
    );
    assert_eq!(users[0]["text"], handoff);
    assert!(users[0]["id"].as_str().unwrap().starts_with("voice:"));
    let summaries: Vec<&Value> = dm.iter().filter(|v| is_call_post(v)).collect();
    assert_eq!(summaries.len(), 1, "{dm:?}");
    let text = summaries[0]["text"].as_str().unwrap();
    assert_eq!(text, CALL_NOTE);
    assert!(
        requests
            .lock()
            .unwrap()
            .iter()
            .any(|request| request["stream"] != true
                && request.to_string().contains(handoff)
                && request.to_string().contains("Loud and clear."))
    );
    for said in ["Loud and clear.", "On it.", "Anytime."] {
        assert!(
            !dm.iter().any(|v| v["text"]
                .as_str()
                .is_some_and(|t| t.contains(said) && v["kind"] != "agent")),
            "the front's {said:?} stays on the call: {dm:?}"
        );
    }
}
