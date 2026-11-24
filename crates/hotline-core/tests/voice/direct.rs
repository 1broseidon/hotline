use super::*;

/// Scenario: Thinking out loud; Where are we on it?
#[tokio::test]
async fn conversation_keeps_one_written_record_and_never_posts_or_points() {
    direct_call_uses_its_thread(
        true,
        "<spoken>Yes, that works.</spoken><written>Yes, I think that will work.</written>",
        "Yes, that works.",
        "Yes, that works.",
        Some("Yes, that works."),
        "both",
    )
    .await;
}

#[tokio::test]
async fn a_direct_call_uses_its_thread_agent_without_dispatching() {
    direct_call_uses_its_thread(
        false,
        TAGGED_REPLY,
        "The checks passed. You can review the result in our chat.",
        TAGGED_WRITTEN,
        Some("The checks passed. You can review the result in our chat."),
        "both",
    )
    .await;
}

#[tokio::test]
async fn device_text_uses_the_call_thread_and_preserves_its_spoken_reply() {
    direct_call_uses_its_thread(
        true,
        TAGGED_REPLY,
        "The checks passed. You can review the result in our chat.",
        TAGGED_WRITTEN,
        Some("The checks passed. You can review the result in our chat."),
        "both",
    )
    .await;
}

/// Turn by turn streams the agent's own opening; the chat retains the complete reply.
/// Scenario: Turn by turn on a slower teammate.
#[tokio::test]
async fn turn_by_turn_speaks_its_own_untagged_opening() {
    direct_call_uses_its_thread(
        true,
        UNTAGGED_REPLY,
        "Here is the fix: You can review the result in our chat.",
        UNTAGGED_REPLY,
        Some("Here is the fix: You can review the result in our chat."),
        "untagged",
    )
    .await;
}

/// A line of a reply left out as not speech, a key a program wrote, is in
/// the chat, and the call points to it there as it does for code.
#[tokio::test]
async fn turn_by_turn_points_to_a_line_it_left_unsaid() {
    const KEYED: &str = "The reminder is set for four.\noutcome: type: done";
    direct_call_uses_its_thread(
        true,
        KEYED,
        "The reminder is set for four. You can review the result in our chat.",
        KEYED,
        Some("The reminder is set for four. You can review the result in our chat."),
        "untagged",
    )
    .await;
}

/// Turn by turn uses the thread agent, gives it the speech contract and keeps
/// both versions in that thread. Speech and text input share this path, and
/// the turn is metered as the teammate's Chat work.
async fn direct_call_uses_its_thread(
    device_text: bool,
    reply: &'static str,
    spoken: &str,
    written: &str,
    kept: Option<&str>,
    counted: &str,
) {
    let root = tempfile::tempdir().unwrap();
    let desk = Arc::new(
        hotline_core::desk::Desk::open_with_voice_services(
            root.path(),
            common::store(),
            Some(services()),
        )
        .unwrap(),
    );
    let log = desk.log.clone();
    let parts = desk.parts();
    let door = Door::bind(log.clone(), "direct-test".into(), desk, parts).unwrap();
    let port = door.port();
    let server = tokio::spawn(door.run());
    let (mut socket, _) = connect_async(format!("ws://127.0.0.1:{port}/ws?token=direct-test"))
        .await
        .unwrap();
    let (provider, requests) = provider_seeing(reply).await;
    // A key, so the teammate's turns are billed per token.
    send(&mut socket, json!({"id":90,"cmd":"credential.custom_save","params":{"draft":{"name":"Direct fixture","baseUrl":provider,"api":"chat_completions","models":["test"],"secret":"fixture-key"}}})).await;
    assert_eq!(
        frame_where(&mut socket, |f| f["id"] == 90).await["ok"],
        true
    );
    send(&mut socket, json!({"id":91,"cmd":"persona.create","params":{"draft":{"name":"Mack","goal":"Check the PR.","cwd":root.path().to_str().unwrap()}}})).await;
    let persona = frame_where(&mut socket, |f| f["id"] == 91).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    send(
        &mut socket,
        json!({"id":92,"cmd":"session.start","params":{"personaId":persona}}),
    )
    .await;
    assert_eq!(
        frame_where(&mut socket, |f| f["id"] == 92).await["ok"],
        true
    );
    send(
        &mut socket,
        json!({"id":93,"cmd":"voice.status","params":{}}),
    )
    .await;
    assert!(
        frame_where(&mut socket, |f| f["id"] == 93).await["result"]["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "voiceDirectCalls")
    );
    let call = Uuid::new_v4().to_string();
    let mut params = json!({"callId":call,"personaId":persona,"streamAudio":true});
    if device_text {
        params["inputMode"] = json!("text");
    }
    send(
        &mut socket,
        json!({"id":1,"cmd":"voice.call_start","params":params}),
    )
    .await;
    let started = frame_where(&mut socket, |f| f["id"] == 1).await;
    assert_eq!(started["result"]["personaId"], persona);
    assert_eq!(
        started["result"]["inputMode"],
        if device_text { "text" } else { "audio" }
    );
    if device_text {
        assert_eq!(started["result"]["input"], json!(["text/plain"]));
    }
    send(&mut socket, json!({"id":2,"sub":{"call":call}})).await;
    frame_where(&mut socket, |f| f["snapshot"].is_array()).await;
    let input = if device_text {
        json!({"id":3,"cmd":"voice.text","params":{"callId":call,"seq":1,"text":"ask Mack to check the failing PR","silenceMs":550}})
    } else {
        json!({"id":3,"cmd":"voice.utterance","params":{"callId":call,"seq":1,"mimeType":"audio/wav","data":STANDARD.encode(wav()),"durationMs":2390,"silenceMs":1200}})
    };
    send(&mut socket, input.clone()).await;
    let heard = frame_where(&mut socket, |f| f["event"]["type"] == "heard").await;
    // The reply is one line: its spoken part, said in clips under its id and
    // closed by an empty final clip. The teammate is the voice, so there is no
    // `delivery` naming it.
    let mut said = Vec::new();
    let mut clips = Vec::new();
    loop {
        let frame = frame_where(&mut socket, |f| f["event"].is_object()).await;
        let event = &frame["event"];
        assert_ne!(event["type"], "delivery", "the teammate speaks for itself");
        match event["type"].as_str() {
            Some("said") => said.push(event.clone()),
            Some("clip") => {
                clips.push(event.clone());
                if event["final"] == true {
                    break;
                }
            }
            _ => {}
        }
    }
    let line = said[0]["id"].clone();
    assert!(said.iter().all(|said| said["id"] == line), "{said:?}");
    assert_eq!(said.last().unwrap()["text"], spoken);
    assert!(
        said.iter().all(|said| {
            let text = said["text"].as_str().unwrap();
            !text.contains("spoken>") && !text.contains("written>")
        }),
        "{said:?}"
    );
    assert!(clips.iter().all(|clip| clip["id"] == line));
    let last = clips.last().unwrap();
    assert_eq!(last["data"], "");
    assert_eq!(last["index"], clips.len() - 1);
    // Its turn over, the call listens.
    frame_where(&mut socket, |f| f["event"]["state"] == "listening").await;
    let mut replay = input;
    replay["id"] = json!(7);
    send(&mut socket, replay).await;
    assert_eq!(
        frame_where(&mut socket, |f| f["id"] == 7).await["ok"],
        false
    );

    // The agent heard the words, then the contract.
    let words = heard["event"]["text"].as_str().unwrap().to_string();
    let asked = requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|request| request["messages"].as_array().cloned().unwrap_or_default())
        .filter(|message| message["role"] == "user")
        .map(|message| message["content"].to_string())
        .find(|content| content.contains("[Voice call: answer naturally"))
        .expect("the turn's input carries the contract");
    assert!(asked.contains(&words), "{asked}");
    assert!(asked.contains("Make that result stand alone."), "{asked}");

    assert!(!asked.contains("turns in"), "{asked}");
    assert!(asked.contains("Do not point at the chat"), "{asked}");
    if hotline_core::voice::spoken::carries_more(written) {
        common::until("the core posts the written result", || {
            log.load(&hotline_core::log::StreamId::Tape(persona.clone()))
                .iter()
                .any(|event| is_call_post(event) && event["text"] == written)
        })
        .await;
    } else {
        assert!(
            !log.load(&hotline_core::log::StreamId::Tape(persona.clone()))
                .iter()
                .any(is_call_post)
        );
    }

    // What was said is kept beside the reply as soon as the reply is
    // written, which for a rewrite may be just after it is said.
    let tape = hotline_core::log::StreamId::Call(call.clone());
    common::until("what was said is kept beside the reply", || {
        log.load(&tape)
            .iter()
            .find(|v| v["kind"] == "agent")
            .is_some_and(|reply| reply["spoken"].as_str() == kept)
    })
    .await;
    let tape = log.load(&tape);
    assert_eq!(
        tape.iter().filter(|v| v["kind"] == "chapter").count(),
        0,
        "{tape:?}"
    );
    let user = tape.iter().find(|v| v["kind"] == "user").unwrap();
    assert_eq!(tape.iter().filter(|v| v["kind"] == "user").count(), 1);
    assert_eq!(user["text"], words, "the person's words, as they said them");
    assert!(
        !log.load(&hotline_core::log::StreamId::Tape(persona.clone()))
            .iter()
            .any(|event| event["kind"] == "user")
    );
    let agents: Vec<&Value> = tape.iter().filter(|v| v["kind"] == "agent").collect();
    let shown: Vec<&str> = agents.iter().map(|v| v["text"].as_str().unwrap()).collect();
    // Paced into bubbles, so compared word for word.
    let words_of = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(
        words_of(&shown.join("\n")),
        words_of(written),
        "the chat shows the written version"
    );
    // What was said is kept on the reply's first bubble, for the transcript
    // line and the model's history.
    assert_eq!(agents[0]["spoken"].as_str(), kept, "{tape:?}");
    assert!(agents[1..].iter().all(|v| v.get("spoken").is_none()));
    assert!(
        !tape.iter().any(|v| {
            let event = v.to_string();
            event.contains("spoken>") || event.contains("written>")
        }),
        "{tape:?}"
    );
    assert!(
        !log.load(&hotline_core::log::StreamId::Tape(
            "voice-dispatcher".into()
        ))
        .iter()
        .any(|v| matches!(v["kind"].as_str(), Some("user" | "agent")))
    );
    // The turn spent the Chat budget as the teammate's; nothing went on a
    // call assistant.
    let ledger = |file: &str| -> Value {
        std::fs::read(root.path().join(file))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null)
    };
    assert!(
        ledger("chat-ledger.json")["daySpend"]["teammates"]
            .as_f64()
            .is_some_and(|spent| spent > 0.0),
        "{}",
        ledger("chat-ledger.json")
    );
    assert_eq!(
        ledger("voice-ledger.json")["daySpend"]["dispatcher"]
            .as_f64()
            .unwrap_or(0.0),
        0.0
    );
    // The reply is counted by how it was said, under the teammate's agent
    // and model, and the count is on the wire.
    send(
        &mut socket,
        json!({"id":8,"cmd":"voice.status","params":{}}),
    )
    .await;
    let replies = frame_where(&mut socket, |f| f["id"] == 8).await["result"]["replies"].clone();
    assert_eq!(replies.as_array().map(Vec::len), Some(1), "{replies}");
    let model = replies[0]["model"].as_str().unwrap();
    assert!(
        model.starts_with("hotline/") && model.ends_with("/test"),
        "{model}"
    );
    for path in ["both", "spokenOnly", "unclosed", "untagged", "rewritten"] {
        let expected = u64::from(path == counted);
        assert_eq!(replies[0][path], expected, "{path}: {replies}");
    }
    send(
        &mut socket,
        json!({"id":4,"cmd":"voice.call_start","params":{"callId":call}}),
    )
    .await;
    assert_eq!(
        frame_where(&mut socket, |f| f["id"] == 4).await["ok"],
        false,
        "a live target cannot silently change to desk"
    );
    send(&mut socket, json!({"id":5,"cmd":"voice.call_start","params":{"callId":Uuid::new_v4().to_string(),"personaId":"missing"}})).await;
    assert_eq!(
        frame_where(&mut socket, |f| f["id"] == 5).await["ok"],
        false
    );
    send(
        &mut socket,
        json!({"id":6,"cmd":"voice.hold","params":{"callId":call,"hold":true}}),
    )
    .await;
    assert_eq!(
        frame_where(&mut socket, |f| f["id"] == 6).await["ok"],
        true,
        "invalid target did not replace the existing call"
    );
    socket.close(None).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn direct_call_readiness_and_start_survive_an_unavailable_desk_dispatcher() {
    let root = tempfile::tempdir().unwrap();
    let desk =
        Arc::new(hotline_core::desk::Desk::open_with_store(root.path(), common::store()).unwrap());
    let parts = desk.parts();
    let door = Door::bind(desk.log.clone(), "readiness-test".into(), desk, parts).unwrap();
    let port = door.port();
    let server = tokio::spawn(door.run());
    let (mut socket, _) = connect_async(format!("ws://127.0.0.1:{port}/ws?token=readiness-test"))
        .await
        .unwrap();
    send(&mut socket, json!({"id":1,"cmd":"credential.create","params":{"providerId":"openai","label":"Speech fixture","secret":"unused-test-key"}})).await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 1).await["ok"], true);
    send(&mut socket, json!({"id":2,"cmd":"settings.update","params":{"patch":{"voice":{"front":{"provider":"turn-by-turn"},"dispatcher":{"provider":"not-connected"}}}}})).await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 2).await["ok"], true);
    send(&mut socket, json!({"id":3,"cmd":"persona.create","params":{"draft":{"name":"Mack","goal":"Check the PR.","cwd":root.path().to_str().unwrap()}}})).await;
    let persona = frame_where(&mut socket, |f| f["id"] == 3).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    send(
        &mut socket,
        json!({"id":4,"cmd":"voice.status","params":{}}),
    )
    .await;
    let status = frame_where(&mut socket, |f| f["id"] == 4).await;
    assert_eq!(status["result"]["available"], true);
    assert_eq!(status["result"]["directAvailable"], true);
    send(
        &mut socket,
        json!({"id":5,"cmd":"voice.call_start","params":{"callId":Uuid::new_v4().to_string()}}),
    )
    .await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 5).await["ok"], true);
    let call = Uuid::new_v4().to_string();
    send(&mut socket, json!({"id":6,"cmd":"voice.call_start","params":{"callId":call,"personaId":persona,"streamAudio":true}})).await;
    let started = frame_where(&mut socket, |f| f["id"] == 6).await;
    assert_eq!(started["ok"], true);
    assert_eq!(started["result"]["personaId"], persona);
    send(
        &mut socket,
        json!({"id":7,"cmd":"voice.call_end","params":{"callId":call}}),
    )
    .await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 7).await["ok"], true);
    send(&mut socket, json!({"id":8,"cmd":"settings.update","params":{"patch":{"voice":{"front":{"provider":"turn-by-turn"},"dispatcher":{"provider":"not-connected"},"stt":{"provider":"not-connected"}}}}})).await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 8).await["ok"], true);
    send(
        &mut socket,
        json!({"id":9,"cmd":"voice.status","params":{"inputMode":"text"}}),
    )
    .await;
    let status = frame_where(&mut socket, |f| f["id"] == 9).await;
    assert_eq!(status["result"]["available"], true);
    assert_eq!(status["result"]["directAvailable"], true);
    assert!(status["result"].get("stt").is_none());
    send(
        &mut socket,
        json!({"id":10,"cmd":"voice.call_start","params":{"callId":Uuid::new_v4().to_string(),"inputMode":"text"}}),
    )
    .await;
    assert_eq!(
        frame_where(&mut socket, |f| f["id"] == 10).await["ok"],
        true
    );
    let text_call = Uuid::new_v4().to_string();
    send(&mut socket, json!({"id":11,"cmd":"voice.call_start","params":{"callId":text_call,"personaId":persona,"inputMode":"text","streamAudio":true}})).await;
    let started = frame_where(&mut socket, |f| f["id"] == 11).await;
    assert_eq!(started["ok"], true);
    assert_eq!(started["result"]["personaId"], persona);
    assert_eq!(started["result"]["inputMode"], "text");
    assert_eq!(started["result"]["input"], json!(["text/plain"]));
    send(
        &mut socket,
        json!({"id":12,"cmd":"voice.call_end","params":{"callId":text_call}}),
    )
    .await;
    assert_eq!(
        frame_where(&mut socket, |f| f["id"] == 12).await["ok"],
        true
    );
    socket.close(None).await.unwrap();
    server.abort();
}

/// Live calls Off offers no call at all, to the desk or to a teammate, and
/// `voice.status` says why; turning it back on restores both.
#[tokio::test]
async fn calls_off_refuses_a_call_and_says_why() {
    let root = tempfile::tempdir().unwrap();
    let desk =
        Arc::new(hotline_core::desk::Desk::open_with_store(root.path(), common::store()).unwrap());
    let parts = desk.parts();
    let door = Door::bind(desk.log.clone(), "calls-off-test".into(), desk, parts).unwrap();
    let port = door.port();
    let server = tokio::spawn(door.run());
    let (mut socket, _) = connect_async(format!("ws://127.0.0.1:{port}/ws?token=calls-off-test"))
        .await
        .unwrap();
    send(&mut socket, json!({"id":1,"cmd":"credential.create","params":{"providerId":"openai","label":"Speech fixture","secret":"unused-test-key"}})).await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 1).await["ok"], true);
    send(&mut socket, json!({"id":2,"cmd":"persona.create","params":{"draft":{"name":"Mack","goal":"Check the PR.","cwd":root.path().to_str().unwrap()}}})).await;
    let persona = frame_where(&mut socket, |f| f["id"] == 2).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let turn_by_turn = answer(&mut socket, 20, json!({"cmd":"settings.update","params":{"patch":{"voice":{"front":{"provider":"turn-by-turn"}}}}})).await;
    assert_eq!(turn_by_turn["ok"], true);
    send(
        &mut socket,
        json!({"id":3,"cmd":"voice.status","params":{}}),
    )
    .await;
    let status = frame_where(&mut socket, |f| f["id"] == 3).await;
    assert_eq!(status["result"]["directAvailable"], true);

    send(&mut socket, json!({"id":4,"cmd":"settings.update","params":{"patch":{"voice":{"front":{"provider":"off"}}}}})).await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 4).await["ok"], true);
    send(
        &mut socket,
        json!({"id":5,"cmd":"voice.status","params":{}}),
    )
    .await;
    let status = frame_where(&mut socket, |f| f["id"] == 5).await;
    assert_eq!(status["result"]["available"], false);
    assert_eq!(status["result"]["directAvailable"], false);
    assert_eq!(status["result"]["unavailable"], "Calls are off in Settings");
    for (id, params) in [
        (6, json!({"callId":Uuid::new_v4().to_string()})),
        (
            7,
            json!({"callId":Uuid::new_v4().to_string(),"personaId":persona}),
        ),
    ] {
        send(
            &mut socket,
            json!({"id":id,"cmd":"voice.call_start","params":params}),
        )
        .await;
        let refused = frame_where(&mut socket, |f| f["id"] == id).await;
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(
            refused.to_string().contains("Calls are off in Settings"),
            "{refused}"
        );
    }

    send(&mut socket, json!({"id":8,"cmd":"settings.update","params":{"patch":{"voice":{"front":{"provider":"legacy"}}}}})).await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 8).await["ok"], true);
    send(
        &mut socket,
        json!({"id":9,"cmd":"voice.status","params":{}}),
    )
    .await;
    let status = frame_where(&mut socket, |f| f["id"] == 9).await;
    assert_eq!(
        status["result"]["directAvailable"], true,
        "a choice an earlier desk saved as legacy calls Turn by turn"
    );
    socket.close(None).await.unwrap();
    server.abort();
}

/// A desk that cannot call yet becomes one that can the moment a voice
/// provider is connected, with no turn between: the room announces the new
/// connection, which is what the window asks `voice.status` again on, and
/// the answer is already ready, the Grok front included.
#[tokio::test]
async fn connecting_a_voice_provider_readies_calls_without_a_turn() {
    let root = tempfile::tempdir().unwrap();
    let desk =
        Arc::new(hotline_core::desk::Desk::open_with_store(root.path(), common::store()).unwrap());
    let parts = desk.parts();
    let door = Door::bind(desk.log.clone(), "fresh-desk-test".into(), desk, parts).unwrap();
    let port = door.port();
    let server = tokio::spawn(door.run());
    let (mut socket, _) = connect_async(format!("ws://127.0.0.1:{port}/ws?token=fresh-desk-test"))
        .await
        .unwrap();
    send(&mut socket, json!({"id":1,"cmd":"settings.update","params":{"patch":{"voice":{"front":{"provider":"grok"}}}}})).await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 1).await["ok"], true);
    send(&mut socket, json!({"id":2,"sub":"room"})).await;
    frame_where(&mut socket, |f| f["sub"] == 2 && f["snapshot"].is_array()).await;
    send(
        &mut socket,
        json!({"id":3,"cmd":"voice.status","params":{}}),
    )
    .await;
    let status = frame_where(&mut socket, |f| f["id"] == 3).await;
    assert_eq!(status["result"]["available"], false, "{status}");
    assert_eq!(status["result"]["directAvailable"], false, "{status}");
    assert!(status["result"]["front"].is_null(), "{status}");

    send(&mut socket, json!({"id":4,"cmd":"credential.create","params":{"providerId":"xai","label":"Grok","secret":"unused-test-key"}})).await;
    assert_eq!(frame_where(&mut socket, |f| f["id"] == 4).await["ok"], true);
    frame_where(&mut socket, |f| {
        f["sub"] == 2 && f["event"]["kind"] == "credential" && f["event"]["providerId"] == "xai"
    })
    .await;
    send(
        &mut socket,
        json!({"id":5,"cmd":"voice.status","params":{}}),
    )
    .await;
    let status = frame_where(&mut socket, |f| f["id"] == 5).await;
    assert_eq!(status["result"]["directAvailable"], true, "{status}");
    assert_eq!(status["result"]["front"]["providerId"], "grok", "{status}");
    socket.close(None).await.unwrap();
    server.abort();
}
