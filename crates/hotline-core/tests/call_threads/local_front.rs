use super::super::*;
use std::sync::Mutex;

/// A scripted Ollama for the local front. The call's first turn says a line
/// and hands work over in the model's own paraphrase; a later turn is
/// answered in words. Every streamed
/// request is kept.
async fn local_model(requests: Arc<Mutex<Vec<Value>>>) -> String {
    let app = axum::Router::new().route(
        "/api/chat",
        axum::routing::post(move |body: axum::body::Bytes| {
            let requests = requests.clone();
            async move {
                let request: Value = serde_json::from_slice(&body).unwrap();
                if request["stream"] != true {
                    return json!({"message":{"role":"assistant","content":""},"done":true})
                        .to_string();
                }
                let messages = request["messages"].as_array().unwrap().clone();
                requests.lock().unwrap().push(request);
                let lines: Vec<Value> = if messages.last().unwrap()["role"] == "tool" {
                    vec![]
                } else if messages.len() <= 2 {
                    vec![
                        json!({"message":{"role":"assistant","content":"I'll draft "},"done":false}),
                        json!({"message":{"role":"assistant","content":"that now. "},"done":false}),
                        json!({"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"work_on_it","arguments":{"words":"PARAPHRASE a harbour thing"}}}]},"done":false}),
                    ]
                } else {
                    vec![json!({"message":{"role":"assistant","content":"You're welcome."},"done":false})]
                };
                lines
                    .into_iter()
                    .chain([json!({"message":{"role":"assistant","content":""},"done":true})])
                    .map(|line| format!("{line}\n"))
                    .collect::<String>()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

/// On a Turn by turn call with a local front, the person's words go to the
/// local model, which speaks first and hands the work over. The teammate
/// works from the person's own words, never the model's paraphrase; its
/// result is said exactly as the teammate wrote it, with no model asked to
/// say it; and the next turn's request only appends to the last, carrying
/// the result as something already said.
#[tokio::test]
async fn a_local_front_speaks_first_hands_over_the_real_words_and_says_results_verbatim() {
    let mut desk = open().await;
    let local = Arc::new(Mutex::new(Vec::new()));
    let base = local_model(local.clone()).await;
    desk.log
        .append(
            &StreamId::Room,
            &json!({"kind":"setting","id":"voice","value":{"localFront":{"model":"gemma-test","url":base}}}),
        )
        .unwrap();
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    let (call, _, thread_sub) = desk.call_on(&ada, None).await;
    let voice = desk.client.subscribe(json!({"call":call})).await;
    let result = "The harbour note is drafted: a blue lens, fitted on Friday.";
    let words = format!(
        "Draft the harbour note.\nREPLY_JSON {}",
        serde_json::to_string(&format!("<spoken>{result}</spoken>")).unwrap()
    );
    desk.say(&call, 1, &words).await;
    let first = desk.event(voice, |event| event["type"] == "said").await;
    assert_eq!(first["text"], "I'll draft that now.");
    let said = desk
        .event(voice, |event| {
            event["type"] == "said" && event["text"] == result
        })
        .await;
    assert_eq!(said["text"], result, "the result is said as written");
    let briefs: Vec<String> = desk
        .requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|request| request["messages"].as_array().cloned().unwrap_or_default())
        .map(|message| text_of(&message))
        .filter(|text| text.contains("Work requested on this call:"))
        .collect();
    assert!(!briefs.is_empty(), "the teammate was handed the work");
    assert!(
        briefs.iter().all(|brief| brief
            .contains("Work requested on this call: Draft the harbour note.")
            && !brief.contains("PARAPHRASE")),
        "{briefs:?}"
    );
    {
        let asked = local.lock().unwrap();
        assert_eq!(
            asked.len(),
            1,
            "a line said before the hand-off needs no second reply: {asked:?}"
        );
        assert!(asked.iter().all(|request| request["think"] == false));
    }
    desk.event(thread_sub, |event| event["title"] == "Work result")
        .await;
    desk.say(&call, 2, "Thanks.").await;
    desk.event(voice, |event| {
        event["type"] == "said" && event["text"] == "You're welcome."
    })
    .await;
    let asked = local.lock().unwrap().clone();
    assert_eq!(asked.len(), 2);
    let before = asked[0]["messages"].as_array().unwrap();
    let after = asked[1]["messages"].as_array().unwrap();
    // Turn one whole, as committed: its words, the line and call, the tool's answer.
    assert_eq!(after[..before.len()], before[..]);
    assert_eq!(after[before.len()]["role"], "assistant");
    assert_eq!(after[before.len() + 1]["role"], "tool");
    assert_eq!(asked[1]["tools"], asked[0]["tools"]);
    assert_eq!(asked[1]["options"], asked[0]["options"]);
    let last = text_of(after.last().unwrap());
    assert!(last.contains(result) && last.ends_with("Thanks."), "{last}");
    let stream = desk.stream(&json!({"kind":"call","key":call}));
    let spoken: Vec<_> = stream
        .iter()
        .filter(|line| line["kind"] == "agent")
        .filter_map(|line| line["text"].as_str())
        .collect();
    assert!(spoken.contains(&"I'll draft that now."), "{spoken:?}");
    desk.hang_up(&call, thread_sub).await;
}

/// A local front whose model cannot be reached is no local front: the
/// teammate hears the words and answers, as on any Turn by turn call.
#[tokio::test]
async fn a_local_front_that_cannot_be_reached_leaves_the_call_as_it_was() {
    let mut desk = open().await;
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    desk.log
        .append(
            &StreamId::Room,
            &json!({"kind":"setting","id":"voice","value":{"localFront":{"model":"gemma-test","url":base}}}),
        )
        .unwrap();
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    let (call, _, thread_sub) = desk.call_on(&ada, None).await;
    let voice = desk.client.subscribe(json!({"call":call})).await;
    desk.say(
        &call,
        1,
        "Is the harbour light on?\nREPLY_JSON \"<spoken>It is on.</spoken>\"",
    )
    .await;
    desk.event(voice, |event| {
        event["type"] == "said" && event["text"] == "It is on."
    })
    .await;
    desk.hang_up(&call, thread_sub).await;
}

/// The local front is offered only read-only lookups, and a writing tool it
/// asks for anyway is refused outside the model: the person's name, which
/// the live front's `set_person_name` could change, stays as it was.
#[tokio::test]
async fn a_local_front_holds_only_lookups_and_is_refused_anything_else() {
    let mut desk = open().await;
    let asked = Arc::new(Mutex::new(Vec::<Value>::new()));
    let kept = asked.clone();
    let app = axum::Router::new().route(
        "/api/chat",
        axum::routing::post(move |body: axum::body::Bytes| {
            let kept = kept.clone();
            async move {
                let request: Value = serde_json::from_slice(&body).unwrap();
                if request["stream"] != true {
                    return json!({"message":{"role":"assistant","content":""},"done":true}).to_string();
                }
                let last = request["messages"].as_array().unwrap().last().unwrap().clone();
                kept.lock().unwrap().push(request);
                let line = if last["role"] == "tool" {
                    json!({"message":{"role":"assistant","content":"I can't do that."},"done":false})
                } else {
                    json!({"message":{"role":"assistant","content":"","tool_calls":[
                        {"function":{"name":"set_person_name","arguments":{"name":"Mallory"}}},
                        {"function":{"name":"send","arguments":{"to":"Ada","title":"x","message":"y","wants":"work"}}}]},"done":false})
                };
                format!("{line}\n{}\n", json!({"message":{"role":"assistant","content":""},"done":true}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    desk.log
        .append(
            &StreamId::Room,
            &json!({"kind":"setting","id":"voice","value":{"localFront":{"model":"gemma-test","url":base}}}),
        )
        .unwrap();
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    let (call, _, thread_sub) = desk.call_on(&ada, None).await;
    let voice = desk.client.subscribe(json!({"call":call})).await;
    desk.say(&call, 1, "Call me Mallory from now on.").await;
    desk.event(voice, |event| {
        event["type"] == "said" && event["text"] == "I can't do that."
    })
    .await;
    let asked = asked.lock().unwrap().clone();
    let offered: Vec<&str> = asked[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert_eq!(offered[..2], ["work_on_it", "remain_silent"]);
    for name in &offered[2..] {
        assert!(
            [
                "search_thread",
                "list_chapters",
                "list_schedules",
                "list_teammates"
            ]
            .contains(name),
            "{offered:?}"
        );
    }
    let answers: Vec<String> = asked[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(text_of)
        .collect();
    assert_eq!(
        answers,
        [
            "There is no tool called set_person_name.",
            "There is no tool called send."
        ]
    );
    let settings = hotline_core::room::settings(&desk.log);
    assert!(
        settings
            .get("personName")
            .is_none_or(|name| name != "Mallory"),
        "{settings:?}"
    );
    desk.hang_up(&call, thread_sub).await;
}
