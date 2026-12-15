//! Exercise the production in-process tool registration against a scripted
//! local provider. Respond to each tool result, including the edit receipt.
use super::*;
use axum::{Router, body::Bytes, routing::post};
use rig::providers::anthropic;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hotline_agent_discovers_a_desk_then_uses_only_the_selected_desk() {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let calls = Arc::new(Mutex::new(
        vec![json!({"tool":"list"}), t.read(), t.edit()]
            .into_iter()
            .map(|mut call| {
                let name = format!("desk_{}", call["tool"].as_str().unwrap());
                call.as_object_mut().unwrap().remove("tool");
                (name, call)
            }),
    ));
    let (tx, mut prompts) = tokio::sync::mpsc::channel(6);
    let provider = Router::new().route("/v1/messages", post(move |body: Bytes| {
        let tx = tx.clone();
        let mut calls = lock(&calls);
        let count = calls.len();
        let input = calls.next();
        async move {
            tx.send(serde_json::from_slice::<Value>(&body).unwrap()).await.unwrap();
            let (block,reason)=match input {
                Some((name, input))=>(json!({"type":"tool_use","id":format!("toolu_{count}"),"name":name,"input":input}),"tool_use"),
                None=>(json!({"type":"text","text":"done"}),"end_turn"),
            };
            json!({"id":format!("msg_{count}"),"type":"message","role":"assistant","model":"test",
                "content":[block],"stop_reason":reason,"stop_sequence":null,
                "usage":{"input_tokens":10,"output_tokens":3}}).to_string()
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, provider).await.unwrap();
    });
    let client = anthropic::AnthropicConfig::new("loopback-only")
        .with_base_url(&url)
        .client();
    let agent = rig::agent::AgentBuilder::new(client.completion("test"))
        .max_tokens(512)
        .default_max_turns(5)
        .dynamic_tools(tools.as_dynamic())
        .build();
    let reply = tokio::time::timeout(ANSWER, async {
        agent
            .prompt("Change the padding in Header.swift on Studio.")
            .await
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(reply.output(), "done");
    server.abort();
    let initial = prompts.try_recv().unwrap();
    assert!(
        initial["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "desk_shell")
    );
    for result in ["canWork", ".padding(8)", "Wrote"] {
        let prompt = prompts.try_recv().unwrap();
        let last = prompt["messages"].as_array().unwrap().last().unwrap();
        assert!(last.to_string().contains(result), "{last}");
    }
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(16)"
    );
    assert_eq!(
        fs::read_to_string(t.home.root.path().join("decoy").join(FILE)).unwrap(),
        "home copy"
    );
    assert!(!t.studio.room.has_session("ada"));
    t.gate.add_permits(2);
    until("the direct turn ended", || {
        t.home.room.desk_turn("bob").is_err()
    })
    .await;
}
