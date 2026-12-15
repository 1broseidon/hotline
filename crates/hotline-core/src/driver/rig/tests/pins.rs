//! What must survive a Rig upgrade, pinned where Rig cannot move it: the
//! bodies Hotline's requests reach a provider with, and Hotline's own
//! counters. Every test here is named `rig_pin_…`. A Rig bump keeps their
//! assertions and expected values as they are and changes at most how a
//! fixture is built (a client pointed at the stub, a request to refuse); see
//! `docs/plans/rig-0.45-migration.md`.

use super::super::build::{RequestSettings, anthropic_model};
use super::*;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::IntoResponse;
use rig::DynModel;
use rig::operation::Completion;
use rig::providers::{gemini, openai};
use std::collections::VecDeque;
use std::convert::Infallible;
use std::fmt::Write;
use std::time::Duration;

const PREAMBLE: &str = "You are Ada, a teammate in Hotline.";

/// One answer the stub gives, in the order requests reach it.
struct Answer {
    status: StatusCode,
    content_type: &'static str,
    retry_after: Option<&'static str>,
    body: Body,
    /// Headers the answer carries besides its content type.
    headers: Vec<(&'static str, &'static str)>,
}

impl Answer {
    fn with_header(mut self, name: &'static str, value: &'static str) -> Self {
        self.headers.push((name, value));
        self
    }
}

/// A provider's server-sent events, `event:` lines included when the
/// provider names its events.
fn events(named: bool, events: &[Value]) -> Answer {
    let mut body = String::new();
    for event in events {
        if named {
            writeln!(body, "event: {}", event["type"].as_str().unwrap()).unwrap();
        }
        write!(body, "data: {event}\n\n").unwrap();
    }
    if !named {
        body.push_str("data: [DONE]\n\n");
    }
    Answer {
        status: StatusCode::OK,
        headers: Vec::new(),
        content_type: "text/event-stream",
        retry_after: None,
        body: body.into(),
    }
}

fn refusal(status: u16, retry_after: Option<&'static str>, body: &str) -> Answer {
    Answer {
        status: StatusCode::from_u16(status).unwrap(),
        headers: Vec::new(),
        content_type: "application/json",
        retry_after,
        body: Body::from(body.to_owned()),
    }
}

/// A provider that records every request's path and body and answers each
/// with the next of its answers.
struct Stub {
    url: String,
    requests: mpsc::UnboundedReceiver<(String, Value)>,
    /// Each request's `session-id` header, in order; empty where none came.
    sessions: Arc<Mutex<Vec<String>>>,
    /// Each request's body exactly as it was sent, in order.
    raw: Arc<Mutex<Vec<Bytes>>>,
    /// Each request's headers, in order.
    headers: Arc<Mutex<Vec<HeaderMap>>>,
    server: tokio::task::JoinHandle<()>,
}

impl Stub {
    async fn serve(answers: Vec<Answer>) -> Self {
        let (seen, requests) = mpsc::unbounded_channel();
        let answers = Arc::new(Mutex::new(VecDeque::from(answers)));
        let sessions = Arc::new(Mutex::new(Vec::new()));
        let heard = sessions.clone();
        let raw = Arc::new(Mutex::new(Vec::new()));
        let sent = raw.clone();
        let all_headers = Arc::new(Mutex::new(Vec::new()));
        let headed = all_headers.clone();
        let app = Router::new().fallback(move |uri: Uri, headers: HeaderMap, body: Bytes| {
            let seen = seen.clone();
            let answers = answers.clone();
            let heard = heard.clone();
            let sent = sent.clone();
            let headed = headed.clone();
            async move {
                lock(&sent).push(body.clone());
                lock(&headed).push(headers.clone());
                let session = headers.get("session-id").and_then(|id| id.to_str().ok());
                lock(&heard).push(session.unwrap_or_default().to_owned());
                let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
                seen.send((uri.path().to_string(), body)).unwrap();
                let answer = lock(&answers)
                    .pop_front()
                    .unwrap_or_else(|| panic!("an unscripted request to {uri}"));
                let mut response = (
                    answer.status,
                    [("content-type", answer.content_type)],
                    answer.body,
                )
                    .into_response();
                if let Some(seconds) = answer.retry_after {
                    response
                        .headers_mut()
                        .insert("retry-after", seconds.parse().unwrap());
                }
                for (name, value) in answer.headers {
                    response.headers_mut().insert(name, value.parse().unwrap());
                }
                response
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            url,
            requests,
            sessions,
            raw,
            headers: all_headers,
            server,
        }
    }

    /// The bodies of every request that reached the stub, in order.
    fn bodies(&mut self) -> Vec<(String, Value)> {
        let mut bodies = Vec::new();
        while let Ok(request) = self.requests.try_recv() {
            bodies.push(request);
        }
        bodies
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// A turn of `model` on `keys`, in a scratch workspace, after `history`.
fn turn_on(
    keys: HashMap<String, ProviderAuth>,
    model: &str,
    history: Vec<Message>,
    scratch: &Path,
) -> Turn {
    Turn {
        cwd_identity: None,
        keys,
        identity: model.into(),
        model: model.into(),
        meter: None,
        output_limit: None,
        context_limit: None,
        effort: None,
        tier: None,
        preamble: PREAMBLE.into(),
        cwd: scratch.to_path_buf(),
        folders: Vec::new(),
        reach: Reach::Machine,
        history: Arc::new(AsyncMutex::new(history)),
        cache_key: "conversation-pin".into(),
        stop: Arc::new(Stop::default()),
        steering: Arc::new(turn::Steering::default()),
        output_dir: scratch.join("outputs"),
        mcp_tools: Vec::new(),
        capability: None,
        delegate: None,
        shell_secrets: crate::session::desk_shell::for_teammate(
            std::sync::Weak::new(),
            "ada".into(),
        ),
        processes: crate::session::jobs::Processes::new(scratch.join("processes")),
        asked: true,
        returns: None,
        ownership: Arc::new(Option::unwrap_or_default),
        rounds: None,
        chatgpt: crate::providers::chatgpt::Link::new("conversation-pin").over_http(),
    }
}

/// The one tool the scripted turns call. It answers at once.
fn note_tool() -> DynamicTool {
    DynamicTool::new(
        rig::message::ToolName::new("note").unwrap(),
        "Write a note down.",
        json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}),
        |_arguments| Box::pin(async { Ok(ToolOutput::text("noted")) }),
    )
}

/// `turn` run on `model` with only [`note_tool`], as [`Turn::run`] runs one
/// on a model it built: what the person was shown, and how it ended.
async fn run_on(model: &DynModel<Completion>, turn: &Turn) -> (Result<(), Failure>, Vec<Update>) {
    let mut tools = rig::tool::ToolSet::default();
    tools.add_dynamic_tool(note_tool());
    let template = turn::Template {
        tools: tools.tool_definitions(),
        settings: turn.settings(None).unwrap(),
    };
    let (sender, mut receiver) = mpsc::channel(1024);
    let result = turn::run(model, template, &tools, turn, &sender, None).await;
    drop(sender);
    let mut updates = Vec::new();
    while let Some(update) = receiver.recv().await {
        updates.push(update);
    }
    (result, updates)
}

/// The usage the turn recorded when it ended.
fn recorded(updates: &[Update]) -> Option<crate::contract::TokenUsage> {
    updates.iter().find_map(|update| match update {
        Update::Turn { usage, .. } => Some(*usage),
        _ => None,
    })?
}

fn api_key(provider: &str) -> HashMap<String, ProviderAuth> {
    HashMap::from([(
        provider.into(),
        ProviderAuth::ApiKey("test-only-key".into()),
    )])
}

// ---- Claude over the API --------------------------------------------------

fn claude_at(url: &str, reuse: Reuse) -> DynModel<Completion> {
    let client = anthropic::AnthropicConfig::new("test-only-key")
        .with_base_url(url)
        .client();
    anthropic_model(&client, "claude-test", reuse).erase()
}

/// Claude's stream of one response: `blocks` between the message's start
/// and its end, with Anthropic's usage on both, as the API sends it.
fn claude_stream(blocks: &[Value], stop: &str, usage: Value) -> Answer {
    let mut start_usage = usage.clone();
    start_usage["output_tokens"] = json!(1);
    let mut all = vec![json!({"type": "message_start", "message": {
        "id": "msg_pin", "type": "message", "role": "assistant", "model": "claude-test",
        "content": [], "stop_reason": null, "stop_sequence": null, "usage": start_usage
    }})];
    all.extend(blocks.iter().cloned());
    all.push(json!({"type": "message_delta",
        "delta": {"stop_reason": stop, "stop_sequence": null}, "usage": usage}));
    all.push(json!({"type": "message_stop"}));
    events(true, &all)
}

fn claude_note_call() -> Vec<Value> {
    vec![
        json!({"type": "content_block_start", "index": 0, "content_block":
            {"type": "tool_use", "id": "toolu_pin", "name": "note", "input": {}}}),
        json!({"type": "content_block_delta", "index": 0, "delta":
            {"type": "input_json_delta", "partial_json": "{\"text\":\"hi\"}"}}),
        json!({"type": "content_block_stop", "index": 0}),
    ]
}

fn claude_text(text: &str) -> Vec<Value> {
    vec![
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
        json!({"type": "content_block_stop", "index": 0}),
    ]
}

/// Claude's two rounds of one turn: a call to `note` that wrote 9,702 tokens
/// to the prompt cache, then a reply that read them back and wrote 40 more.
fn claude_two_rounds() -> Vec<Answer> {
    vec![
        claude_stream(
            &claude_note_call(),
            "tool_use",
            json!({"input_tokens": 3, "cache_creation_input_tokens": 9_702,
                "cache_read_input_tokens": 0, "output_tokens": 7}),
        ),
        claude_stream(
            &claude_text("Noted."),
            "end_turn",
            json!({"input_tokens": 12, "cache_creation_input_tokens": 40,
                "cache_read_input_tokens": 9_702, "output_tokens": 5}),
        ),
    ]
}

/// A budget on a scratch desk with five dollars a day for Chat.
fn chat_budget(scratch: &Path) -> Arc<crate::voice::metering::Budget> {
    let log = crate::log::Log::open(scratch);
    log.append(
        &crate::log::StreamId::Room,
        &crate::room::room_event(
            "setting",
            json!({"id": "spending", "value": {"chat": {"dayUsd": 5}}}),
        ),
    )
    .unwrap();
    Arc::new(crate::voice::metering::Budget::open(log))
}

/// Claude's cache reads and writes are input the request carried: a turn's
/// record counts them in its input and beside it, and the Chat budget
/// prices each cached token once, at its cache rate.
#[tokio::test]
async fn rig_pin_claude_cache_tokens_are_counted_once_in_the_record_and_the_budget() {
    let scratch = tempfile::tempdir().unwrap();
    let stub = Stub::serve(claude_two_rounds()).await;
    let keys = api_key("anthropic");
    let mut turn = turn_on(
        keys.clone(),
        "anthropic/claude-test",
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    let budget = chat_budget(&scratch.path().join("desk"));
    let price = crate::contract::ModelCost {
        input: 1.0,
        output: 5.0,
        cache_read: Some(0.1),
        cache_write: Some(1.25),
    };
    let listed = HashMap::from([(
        "anthropic/claude-test".to_string(),
        crate::contract::CatalogModel {
            id: "claude-test".into(),
            name: "Claude Test".into(),
            release_date: String::new(),
            enabled: true,
            manual: false,
            metadata_known: true,
            context_limit: None,
            output_limit: None,
            reasoning: None,
            attachment: None,
            efforts: None,
            cost: Some(price),
        },
    )]);
    turn.meter = turn::ChatMeter::for_model(
        Some(budget.clone()),
        &keys,
        "anthropic/claude-test",
        &listed,
    );
    assert!(turn.meter.is_some(), "a key on a priced model is metered");

    let (result, updates) = run_on(&claude_at(&stub.url, Reuse::Rounds), &turn).await;
    result.unwrap();
    assert_eq!(
        recorded(&updates),
        Some(crate::contract::TokenUsage {
            input_tokens: Some(3 + 9_702 + 12 + 9_702 + 40),
            output_tokens: Some(7 + 5),
            total_tokens: Some(3 + 9_702 + 12 + 9_702 + 40 + 7 + 5),
            cache_read_tokens: Some(9_702),
            cache_write_tokens: Some(9_702 + 40),
        })
    );
    let charged = budget.spent().unwrap().day.teammates;
    let expected = (3.0 * 1.0 + 9_702.0 * 1.25 + 7.0 * 5.0 // the call
        + 12.0 * 1.0 + 9_702.0 * 0.1 + 40.0 * 1.25 + 5.0 * 5.0) // the reply
        / 1e6;
    assert!(
        (charged - expected).abs() < 1e-12,
        "{charged} is not {expected}"
    );
}

/// Each round that finished writes its own tokens to the rounds log, one line
/// each under the turn's id, and the lines of a turn add up to the turn's
/// record: which round of a long turn missed the cache is not in the sum.
#[tokio::test]
async fn rig_pin_each_finished_round_writes_its_own_tokens() {
    let scratch = tempfile::tempdir().unwrap();
    let stub = Stub::serve(claude_two_rounds()).await;
    let mut turn = turn_on(
        api_key("anthropic"),
        "anthropic/claude-test",
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    let path = scratch.path().join("logs").join("rounds.jsonl");
    turn.rounds = Some(Arc::new(super::super::rounds::Log::new(
        path.clone(),
        "ada",
    )));
    let (result, updates) = run_on(&claude_at(&stub.url, Reuse::Rounds), &turn).await;
    result.unwrap();
    let record = recorded(&updates).unwrap();
    let lines: Vec<Value> = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["turn"], lines[1]["turn"]);
    assert_eq!(
        (&lines[0]["round"], &lines[1]["round"]),
        (&json!(0), &json!(1))
    );
    assert_eq!(lines[0]["conversation"], "conversation-pin");
    assert_eq!(lines[0]["model"], "anthropic/claude-test");
    let sum = |field: &str| {
        lines
            .iter()
            .map(|line| line[field].as_i64().unwrap())
            .sum::<i64>()
    };
    assert_eq!(Some(sum("input")), record.input_tokens);
    assert_eq!(Some(sum("output")), record.output_tokens);
    assert_eq!(Some(sum("cached")), record.cache_read_tokens);
    assert_eq!(
        (&lines[0]["cached"], &lines[1]["cached"]),
        (&json!(0), &json!(9_702))
    );
}

/// A context Claude read from its cache is just as full: the turn hands off
/// to a new chapter before its next request, as it would had the same
/// tokens come uncached.
#[tokio::test]
async fn rig_pin_claude_cache_reads_fill_the_context_threshold() {
    let scratch = tempfile::tempdir().unwrap();
    let mut stub = Stub::serve(claude_two_rounds()).await;
    let mut turn = turn_on(
        api_key("anthropic"),
        "anthropic/claude-test",
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    // 12,000 less a 4,096-token reply leaves 7,904. The first round reports
    // 3 + 9,702 in and 7 out, so only its cache puts it over.
    turn.context_limit = Some(12_000);
    let model = claude_at(&stub.url, Reuse::Rounds);
    let mut tools = rig::tool::ToolSet::default();
    tools.add_dynamic_tool(note_tool());
    let template = turn::Template {
        tools: tools.tool_definitions(),
        settings: RequestSettings {
            max_tokens: Some(64),
            ..request_settings(&turn.keys, &turn.model, None, None, None, Reuse::Rounds).unwrap()
        },
    };
    let (sender, mut receiver) = mpsc::channel(1024);
    let handed_off = async {
        loop {
            if let Update::Chapter { boundary } = receiver.recv().await.unwrap() {
                break boundary;
            }
        }
    };
    let (result, requests_before_handoff) = tokio::join!(
        async { turn::run(&model, template, &tools, &turn, &sender, None).await },
        async {
            let boundary = tokio::time::timeout(std::time::Duration::from_secs(10), handed_off)
                .await
                .expect("a context full of cached tokens hands off");
            let requests = stub.bodies().len();
            boundary.finish(Some("Chapter handoff: noted hi.".into()));
            requests
        }
    );
    result.unwrap();
    assert_eq!(requests_before_handoff, 1);
    assert_eq!(
        stub.bodies().len(),
        1,
        "the next request follows the handoff"
    );
}

/// A turn asks Claude to cache: a breakpoint that moves with the
/// conversation, and one on the system prompt. A single answer asks for
/// neither, because a cache write costs more than a read nothing follows.
#[tokio::test]
async fn rig_pin_claude_cache_markers_on_a_turn_and_none_on_a_single_answer() {
    let scratch = tempfile::tempdir().unwrap();
    let mut stub = Stub::serve(claude_two_rounds()).await;
    let turn = turn_on(
        api_key("anthropic"),
        "anthropic/claude-test",
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    let (result, _) = run_on(&claude_at(&stub.url, Reuse::Rounds), &turn).await;
    result.unwrap();
    let bodies = stub.bodies();
    assert_eq!(bodies.len(), 2);
    for (path, body) in &bodies {
        assert_eq!(path, "/v1/messages");
        assert_eq!(
            body["cache_control"],
            json!({"type": "ephemeral"}),
            "{body}"
        );
        assert_eq!(
            body["system"],
            json!([{"type": "text", "text": PREAMBLE, "cache_control": {"type": "ephemeral"}}]),
            "{body}"
        );
    }

    let mut once = Stub::serve(vec![Answer {
        status: StatusCode::OK,
        headers: Vec::new(),
        content_type: "application/json",
        retry_after: None,
        body: json!({"id": "msg_pin", "type": "message", "role": "assistant",
            "model": "claude-test", "content": [{"type": "text", "text": "ok"}],
            "stop_reason": "end_turn", "stop_sequence": null,
            "usage": {"input_tokens": 2, "output_tokens": 1}})
        .to_string()
        .into(),
    }])
    .await;
    let agent = rig::agent::AgentBuilder::new(claude_at(&once.url, Reuse::Once))
        .preamble(PREAMBLE)
        .max_tokens(64)
        .build();
    assert_eq!(agent.prompt("hello").await.unwrap().output(), "ok");
    let (_, body) = once.bodies().pop().unwrap();
    assert!(
        !body.to_string().contains("cache_control"),
        "a single answer asks for no cache: {body}"
    );
}

// ---- Native state on the same provider ----------------------------------

/// The parts of the request a turn's second round sent that say what the
/// model did in its first: its reasoning, its call and the call's result.
async fn second_round(
    model: &DynModel<Completion>,
    provider: &str,
    model_id: &str,
    stub: &mut Stub,
) -> Value {
    let scratch = tempfile::tempdir().unwrap();
    let mut turn = turn_on(
        api_key(provider),
        model_id,
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    turn.effort = Some("high".into());
    let (result, _) = run_on(model, &turn).await;
    result.unwrap();
    let bodies = stub.bodies();
    assert_eq!(bodies.len(), 2);
    bodies[1].1.clone()
}

/// Claude's thinking goes back to Claude with its signature, in front of
/// the call it made, and the call's id is the one its result answers.
#[tokio::test]
async fn rig_pin_claude_thinking_goes_back_signed_with_its_call() {
    let thinking = vec![
        json!({"type": "content_block_start", "index": 0, "content_block":
            {"type": "thinking", "thinking": "", "signature": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta":
            {"type": "thinking_delta", "thinking": "I will note it."}}),
        json!({"type": "content_block_delta", "index": 0, "delta":
            {"type": "signature_delta", "signature": "signed-thinking"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "content_block_start", "index": 1, "content_block":
            {"type": "tool_use", "id": "toolu_pin", "name": "note", "input": {}}}),
        json!({"type": "content_block_delta", "index": 1, "delta":
            {"type": "input_json_delta", "partial_json": "{\"text\":\"hi\"}"}}),
        json!({"type": "content_block_stop", "index": 1}),
    ];
    let usage = json!({"input_tokens": 3, "output_tokens": 7});
    let mut stub = Stub::serve(vec![
        claude_stream(&thinking, "tool_use", usage.clone()),
        claude_stream(&claude_text("Noted."), "end_turn", usage),
    ])
    .await;
    let model = claude_at(&stub.url, Reuse::Rounds);
    let body = second_round(&model, "anthropic", "anthropic/claude-test", &mut stub).await;
    let messages = body["messages"].as_array().unwrap();
    let said = &messages[1]["content"];
    assert_eq!(said[0]["type"], "thinking", "{body}");
    assert_eq!(said[0]["thinking"], "I will note it.", "{body}");
    assert_eq!(said[0]["signature"], "signed-thinking", "{body}");
    assert_eq!(said[1]["type"], "tool_use", "{body}");
    assert_eq!(said[1]["id"], "toolu_pin", "{body}");
    assert_eq!(
        messages[2]["content"][0]["tool_use_id"], "toolu_pin",
        "{body}"
    );
}

/// OpenAI's reasoning goes back to OpenAI as the item it came as, its id and
/// encrypted state whole, and the call's id is the one its result answers.
/// A Responses turn of two rounds: reasoning and a `note` call, then a reply.
fn responses_two_rounds() -> Vec<Answer> {
    let reasoning = json!({"type": "reasoning", "id": "rs_pin",
        "summary": [{"type": "summary_text", "text": "Noting it."}],
        "encrypted_content": "encrypted-state"});
    let call = json!({"type": "function_call", "id": "fc_pin", "call_id": "call_pin",
        "name": "note", "arguments": "{\"text\":\"hi\"}", "status": "completed"});
    let message = json!({"type": "message", "id": "msg_pin", "role": "assistant",
        "status": "completed",
        "content": [{"type": "output_text", "text": "Noted.", "annotations": []}]});
    vec![
        responses_round(vec![reasoning, call]),
        responses_round(vec![message]),
    ]
}

/// Every round of a turn carries its conversation's cache key, the same
/// one: ChatGPT routes its prompt cache by the `session-id` header, and Rig
/// sends a fresh id per request when the request names no key, so each
/// round paid for the whole conversation again. OpenAI's own API takes the
/// key as the body's `prompt_cache_key`.
#[tokio::test]
async fn rig_pin_every_round_of_a_turn_carries_the_conversations_cache_key() {
    let mut stub = Stub::serve(responses_two_rounds()).await;
    let model = openai::OpenAIConfig::with_key(&rig::providers::chatgpt::DIALECT, "token")
        .with_base_url(&stub.url)
        .client()
        .completion("gpt-test")
        .erase();
    let body = second_round(&model, "openai-codex", "openai-codex/gpt-test", &mut stub).await;
    assert_eq!(
        *lock(&stub.sessions),
        ["conversation-pin", "conversation-pin"]
    );
    assert_eq!(body["prompt_cache_key"], "conversation-pin", "{body}");

    let mut stub = Stub::serve(responses_two_rounds()).await;
    let model = openai::OpenAIConfig::new("test-only-key")
        .with_base_url(&stub.url)
        .client()
        .completion("gpt-test")
        .erase();
    let body = second_round(&model, "openai", "openai/gpt-test", &mut stub).await;
    assert_eq!(body["prompt_cache_key"], "conversation-pin", "{body}");
}

#[tokio::test]
async fn rig_pin_openai_reasoning_goes_back_whole_with_its_call() {
    let mut stub = Stub::serve(responses_two_rounds()).await;
    let model = openai::OpenAIConfig::new("test-only-key")
        .with_base_url(&stub.url)
        .client()
        .completion("gpt-test")
        .erase();
    let body = second_round(&model, "openai", "openai/gpt-test", &mut stub).await;
    let input = body["input"].as_array().unwrap();
    let item = |kind: &str| {
        input
            .iter()
            .find(|item| item["type"] == kind)
            .unwrap_or_else(|| panic!("no {kind} in {body}"))
    };
    assert_eq!(item("reasoning")["id"], "rs_pin", "{body}");
    assert_eq!(
        item("reasoning")["encrypted_content"],
        "encrypted-state",
        "{body}"
    );
    assert_eq!(item("function_call")["call_id"], "call_pin", "{body}");
    assert_eq!(
        item("function_call_output")["call_id"],
        "call_pin",
        "{body}"
    );
}

/// Gemini's signature on the call it made goes back with that call, beside
/// the call's result. Signatures are base64, as Gemini sends them.
#[tokio::test]
async fn rig_pin_gemini_signatures_go_back_with_the_call() {
    let chunk = |parts: Value| {
        json!({"candidates": [{"content": {"role": "model", "parts": parts},
            "finishReason": "STOP", "index": 0}],
            "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 5,
                "totalTokenCount": 15}})
    };
    let sse = |chunk: Value| Answer {
        status: StatusCode::OK,
        headers: Vec::new(),
        content_type: "text/event-stream",
        retry_after: None,
        body: format!("data: {chunk}\n\n").into(),
    };
    let mut stub = Stub::serve(vec![
        sse(chunk(json!([
            {"text": "Noting it.", "thought": true, "thoughtSignature": "c2lnbmVkLXRob3VnaHQ="},
            {"functionCall": {"name": "note", "args": {"text": "hi"}},
                "thoughtSignature": "c2lnbmVkLWNhbGw="}
        ]))),
        sse(chunk(json!([{"text": "Noted."}]))),
    ])
    .await;
    let model = gemini::GeminiConfig::new("test-only-key")
        .with_base_url(&stub.url)
        .client()
        .completion("gemini-test")
        .erase();
    let body = second_round(&model, "google", "google/gemini-test", &mut stub).await;
    let parts: Vec<&Value> = body["contents"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|content| content["parts"].as_array().unwrap())
        .collect();
    let call = parts
        .iter()
        .find(|part| part.get("functionCall").is_some())
        .unwrap_or_else(|| panic!("no call in {body}"));
    assert_eq!(call["functionCall"]["name"], "note", "{body}");
    assert_eq!(call["thoughtSignature"], "c2lnbmVkLWNhbGw=", "{body}");
    assert!(
        parts
            .iter()
            .any(|part| part["functionResponse"]["name"] == "note"),
        "{body}"
    );
}

// ---- Claude on OpenRouter -------------------------------------------------

/// An OpenAI chat-completions stream of one text reply.
fn chat_reply(text: &str) -> Answer {
    events(
        false,
        &[
            json!({"id": "gen-pin", "object": "chat.completion.chunk", "created": 1, "model": "routed",
                "choices": [{"index": 0, "delta": {"role": "assistant", "content": text}, "finish_reason": null}]}),
            json!({"id": "gen-pin", "object": "chat.completion.chunk", "created": 1, "model": "routed",
                "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12}}),
        ],
    )
}

/// OpenRouter passes a cache marker on the system prompt through to Claude,
/// which caches nothing without one; a model that caches on its own is sent
/// none.
#[tokio::test]
async fn rig_pin_openrouter_marks_claudes_system_prompt_and_no_other_models() {
    let scratch = tempfile::tempdir().unwrap();
    for (model, marked) in [("anthropic/claude-test", true), ("openai/gpt-test", false)] {
        let mut stub = Stub::serve(vec![chat_reply("ok")]).await;
        let config = openai::OpenAIConfig::with_key(&openai::wire::OPENROUTER, "test-only-key")
            .with_base_url(&stub.url);
        let turn = turn_on(
            api_key("openrouter"),
            &format!("openrouter/{model}"),
            vec![Message::user("hello")],
            scratch.path(),
        );
        let routed = openrouter_model(config, model, Reuse::Rounds).unwrap();
        let (result, _) = run_on(&routed, &turn).await;
        result.unwrap();
        let (path, body) = stub.bodies().pop().unwrap();
        assert_eq!(path, "/chat/completions");
        let system = &body["messages"][0];
        assert_eq!(system["role"], "system", "{body}");
        assert_eq!(text_of(&system["content"]), PREAMBLE, "{body}");
        if marked {
            assert_eq!(
                system["content"],
                json!([{"type": "text", "text": PREAMBLE, "cache_control": {"type": "ephemeral"}}]),
                "{body}"
            );
        } else {
            assert!(
                !body.to_string().contains("cache_control"),
                "{model}: {body}"
            );
        }
    }
}

// ---- The system prompt ----------------------------------------------------

/// Every round of a turn carries the teammate's system prompt, not only the
/// first: a round's conversation is rebuilt each time, and the prompt goes
/// with it.
#[tokio::test]
async fn rig_pin_every_round_of_a_turn_carries_the_system_prompt() {
    let scratch = tempfile::tempdir().unwrap();
    let mut stub = Stub::serve(claude_two_rounds()).await;
    let turn = turn_on(
        api_key("anthropic"),
        "anthropic/claude-test",
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    let (result, _) = run_on(&claude_at(&stub.url, Reuse::Rounds), &turn).await;
    result.unwrap();
    let bodies = stub.bodies();
    assert_eq!(bodies.len(), 2);
    for (_, body) in &bodies {
        assert_eq!(body["system"][0]["text"], PREAMBLE, "{body}");
        let said = body["messages"].to_string();
        assert!(!said.contains(PREAMBLE), "the prompt is said once: {body}");
    }

    // The same over a chat-completions route, where it leads the messages.
    let (bodies, _) = copilot_two_rounds(scratch.path()).await;
    assert_eq!(bodies.len(), 2);
    for body in &bodies {
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "system", "{body}");
        assert!(
            text_of(&messages[0]["content"]).starts_with(PREAMBLE),
            "{body}"
        );
        assert_eq!(
            messages.iter().filter(|m| m["role"] == "system").count(),
            1,
            "{body}"
        );
    }
    assert_eq!(
        bodies[0]["messages"][0], bodies[1]["messages"][0],
        "the same prompt on both rounds"
    );
}

/// A chat message's text, whether it went as a string or as text parts.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
}

// ---- Copilot's chat route -------------------------------------------------

/// A Copilot chat-route turn over [`Turn::run`], on a history that already
/// holds a reply: a round that says something and calls `ls`,
/// then one that answers. The bodies of both requests, in order.
async fn copilot_two_rounds(scratch: &Path) -> (Vec<Value>, Vec<Update>) {
    let chunk = |delta: Value, finish: Value| {
        json!({"id": "chatcmpl-pin", "object": "chat.completion.chunk", "created": 1,
            "model": "claude-sonnet-5",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
    };
    let mut usage = chunk(json!({}), json!("tool_calls"));
    usage["usage"] = json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15});
    let mut stub = Stub::serve(vec![
        events(
            false,
            &[
                chunk(
                    json!({"role": "assistant", "content": "Looking."}),
                    Value::Null,
                ),
                chunk(
                    json!({"tool_calls": [{"index": 0, "id": "call_pin", "type": "function",
                        "function": {"name": "ls", "arguments": "{\"path\":\".\"}"}}]}),
                    Value::Null,
                ),
                usage,
            ],
        ),
        chat_reply("Nothing there."),
    ])
    .await;
    let dir = crate::providers::copilot::tests::seeded_login("pin", &stub.url);
    crate::providers::copilot::tests::record_endpoints(
        &dir,
        json!({"claude-sonnet-5": ["/chat/completions"]}),
    );
    let keys = HashMap::from([(
        "github-copilot".to_string(),
        ProviderAuth::Login {
            token_dir: dir.clone(),
        },
    )]);
    let workspace = scratch.join(format!("copilot-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&workspace).unwrap();
    let turn = turn_on(
        keys,
        "github-copilot/claude-sonnet-5",
        vec![
            Message::user("Is anything there?"),
            Message::assistant("I will look."),
        ],
        &workspace,
    );
    let (sender, mut receiver) = mpsc::channel(1024);
    turn.run(&sender, Some(Message::user("Look now.")))
        .await
        .unwrap();
    drop(sender);
    let mut updates = Vec::new();
    while let Some(update) = receiver.recv().await {
        updates.push(update);
    }
    let _ = fs::remove_dir_all(&dir);
    let bodies = stub.bodies();
    assert!(bodies.iter().all(|(path, _)| path == "/chat/completions"));
    (bodies.into_iter().map(|(_, body)| body).collect(), updates)
}

/// Copilot's chat route hands Claude only an assistant message's string
/// form, so every assistant message goes as a string: a reply from an
/// earlier turn, and one beside the tool call it made this turn.
#[tokio::test]
async fn rig_pin_copilot_chat_sends_assistant_content_as_a_string() {
    let scratch = tempfile::tempdir().unwrap();
    let (bodies, _) = copilot_two_rounds(scratch.path()).await;
    let assistant = |body: &Value| -> Vec<Value> {
        body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "assistant")
            .cloned()
            .collect()
    };
    let first = assistant(&bodies[0]);
    assert_eq!(first.len(), 1, "{}", bodies[0]);
    assert_eq!(first[0]["content"], "I will look.");
    let second = assistant(&bodies[1]);
    assert_eq!(second.len(), 2, "{}", bodies[1]);
    assert_eq!(second[0]["content"], "I will look.");
    assert_eq!(second[1]["content"], "Looking.");
    assert_eq!(
        second[1]["tool_calls"][0]["function"]["name"], "ls",
        "{}",
        bodies[1]
    );
}

/// Copilot's chat route, as on 2026-12-15: the model writes its report and
/// calls `outcome` in one response, as the house style asks, then has nothing
/// to add, and Copilot ends that empty reply with one chunk and no finish
/// reason. `done_is_stop` gives it its stop, so the turn ends cleanly and
/// says nothing more; the report, written before the `outcome` call, is what
/// the person reads as the reply.
#[tokio::test]
async fn rig_pin_copilot_report_then_outcome_then_an_empty_reply_is_the_reply() {
    let chunk = |delta: Value, finish: Value| {
        json!({"id": "chatcmpl-pin", "object": "chat.completion.chunk", "created": 1,
            "model": "claude-sonnet-5",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
    };
    let mut called = chunk(json!({}), json!("tool_calls"));
    called["usage"] = json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15});
    let mut empty = chunk(json!({"content": null}), Value::Null);
    empty["choices"][0]
        .as_object_mut()
        .unwrap()
        .remove("finish_reason");
    empty["usage"] = json!({"prompt_tokens": 20, "completion_tokens": 2, "total_tokens": 22});
    let mut stub = Stub::serve(vec![
        events(
            false,
            &[
                chunk(
                    json!({"role": "assistant", "content": "Here is the draft reply."}),
                    Value::Null,
                ),
                chunk(
                    json!({"tool_calls": [{"index": 0, "id": "call_outcome", "type": "function",
                        "function": {"name": "outcome", "arguments": "{\"type\":\"made\",\"message\":\"A draft reply\"}"}}]}),
                    Value::Null,
                ),
                called,
            ],
        ),
        events(false, &[empty]),
    ])
    .await;
    let dir = crate::providers::copilot::tests::seeded_login("pin-outcome", &stub.url);
    crate::providers::copilot::tests::record_endpoints(
        &dir,
        json!({"claude-sonnet-5": ["/chat/completions"]}),
    );
    let model = crate::providers::copilot::model(&dir, "claude-sonnet-5", false)
        .await
        .unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let turn = turn_on(
        HashMap::new(),
        "github-copilot/claude-sonnet-5",
        vec![Message::user("Draft a response to Sam.")],
        scratch.path(),
    );
    let mut tools = rig::tool::ToolSet::default();
    tools.add_dynamic_tool(DynamicTool::new(
        rig::message::ToolName::new("outcome").unwrap(),
        "Say what the turn left behind.",
        json!({"type": "object", "properties": {"type": {"type": "string"}, "message": {"type": "string"}}}),
        |_arguments| Box::pin(async { Ok(ToolOutput::text("Noted.")) }),
    ));
    let template = turn::Template {
        tools: tools.tool_definitions(),
        settings: turn.settings(None).unwrap(),
    };
    let (sender, mut receiver) = mpsc::channel(1024);
    turn::run(&model, template, &tools, &turn, &sender, None)
        .await
        .unwrap();
    drop(sender);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(stub.bodies().len(), 2, "no round was tried again");
    let mut updates = Vec::new();
    while let Some(update) = receiver.recv().await {
        updates.push(update);
    }
    assert!(
        matches!(updates.last(), Some(Update::Turn { stop_reason, .. }) if stop_reason == "end_turn"),
        "the empty reply is the model done: {updates:?}"
    );
    assert!(
        !updates
            .iter()
            .any(|update| matches!(update, Update::Notice { .. })),
        "{updates:?}"
    );
    // The turn reaches the person through its voice, as a session's would,
    // after the opening line its first round would have said.
    let mut voice = crate::session::narration::Voice::new();
    let mut said = voice.step(
        Update::Message {
            kind: MessageKind::Agent,
            id: "m-ack".into(),
            text: "On it.".into(),
        },
        true,
    );
    said.extend(voice.step(
        Update::ToolCall {
            call_id: "c-read".into(),
            title: "read notes.md".into(),
            kind: "read".into(),
        },
        true,
    ));
    for update in updates {
        said.extend(voice.step(update, true));
    }
    let chat: Vec<&str> = said
        .iter()
        .filter_map(|update| match update {
            Update::Message {
                kind: MessageKind::Agent,
                text,
                ..
            } => Some(text.as_str()),
            Update::Notice { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(chat, ["On it.", "Here is the draft reply."]);
}

// ---- Ollama ---------------------------------------------------------------

fn ollama_fragment(message: Value) -> Value {
    json!({"model": "qwen-test", "created_at": "2026-10-20T00:00:00Z",
        "message": message, "done": false})
}

fn ollama_done(prompt_tokens: Option<u64>) -> Value {
    let mut done = json!({"model": "qwen-test", "created_at": "2026-10-20T00:00:00Z",
        "message": {"role": "assistant", "content": ""}, "done": true,
        "done_reason": "stop", "eval_count": 1});
    if let Some(tokens) = prompt_tokens {
        done["prompt_eval_count"] = json!(tokens);
    }
    done
}

fn ollama_reply(message: Value, prompt_tokens: Option<u64>) -> Answer {
    let delta = ollama_fragment(message);
    let done = ollama_done(prompt_tokens);
    Answer {
        status: StatusCode::OK,
        headers: Vec::new(),
        content_type: "application/x-ndjson",
        retry_after: None,
        body: format!("{delta}\n{done}\n").into(),
    }
}

fn ollama_processes(models: Value) -> Answer {
    Answer {
        status: StatusCode::OK,
        headers: Vec::new(),
        content_type: "application/json",
        retry_after: None,
        body: json!({"models": models}).to_string().into(),
    }
}

/// Ollama takes a thinking level only on its own `/api/chat`, as `think`.
/// A turn at an effort sends it there.
#[tokio::test]
async fn rig_pin_ollama_effort_reaches_api_chat_as_think() {
    let scratch = tempfile::tempdir().unwrap();
    let mut stub = Stub::serve(vec![
        ollama_reply(json!({"role":"assistant", "content":"ok"}), Some(2_000)),
        refusal(404, None, ""),
    ])
    .await;
    let keys = HashMap::from([(
        "ollama".to_string(),
        ProviderAuth::Local {
            base_url: stub.url.clone(),
        },
    )]);
    let mut turn = turn_on(
        keys,
        "ollama/qwen-test",
        vec![Message::user("hello")],
        scratch.path(),
    );
    turn.effort = Some("high".into());
    let (sender, _receiver) = mpsc::channel(1024);
    turn.run(&sender, None).await.unwrap();
    let requests = stub.bodies();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].0, "/api/ps");
    let (path, body) = &requests[0];
    assert_eq!(path, "/api/chat");
    assert_eq!(body["think"], "high", "{body}");
    assert_eq!(body["model"], "qwen-test");
}

#[tokio::test]
async fn rig_pin_ollama_holds_the_opening_reply_until_it_can_verify_the_prompt() {
    let scratch = tempfile::tempdir().unwrap();
    let loaded = |length| {
        ollama_processes(json!([{
            "name": "qwen-test:latest", "context_length": length, "details": {"context_length": 262_144},
        }]))
    };
    let small = || loaded(4_096);
    let wrong_tag = ollama_processes(json!([{"name":"qwen-test:q4", "context_length":65_536}]));
    let duplicate = ollama_processes(json!([
        {"name":"qwen-test:latest", "context_length":65_536},
        {"model":"qwen-test", "context_length":4_096},
    ]));
    let hanging_body = Answer {
        body: Body::from_stream(futures_util::stream::pending::<Result<String, Infallible>>()),
        ..small()
    };
    for (prompt_tokens, status, cut) in [
        (Some(2_050), Some(small()), true),
        (Some(2_050), Some(refusal(503, None, "")), true),
        (Some(2_050), Some(hanging_body), true),
        (Some(2_050), Some(wrong_tag), true),
        (Some(2_050), Some(duplicate), true),
        (Some(4_098), Some(loaded(8_192)), true),
        (Some(8_194), Some(loaded(16_384)), true),
        (Some(16_518), Some(ollama_processes(json!([]))), false),
        (Some(0), Some(small()), true),
        (None, Some(small()), true),
        (Some(12), None, false),
    ] {
        let follow_up = status.is_none();
        let text = if cut { "Unreliable reply." } else { "Read it." };
        let mut message = json!({"role":"assistant", "content":text});
        if cut {
            message["tool_calls"] = json!([{"function":{"name":"write", "arguments":{
                "path":"discarded.txt", "content":"This must not be written."
            }}}]);
        }
        let mut answers = vec![ollama_reply(message, prompt_tokens)];
        answers.extend(status);
        let mut stub = Stub::serve(answers).await;
        let keys = HashMap::from([(
            "ollama".to_string(),
            ProviderAuth::Local {
                base_url: stub.url.clone(),
            },
        )]);
        let mut history = Vec::new();
        if follow_up {
            history.extend([Message::user("Hello."), Message::assistant("Hi.")]);
        }
        history.push(Message::user("Please answer briefly."));
        let before = history.len();
        let mut turn = turn_on(keys, "ollama/qwen-test", history, scratch.path());
        turn.preamble = "Keep your answers short and clear. ".repeat(2_048);
        let (sender, mut updates) = mpsc::channel(1024);
        let result = tokio::time::timeout(Duration::from_secs(10), turn.run(&sender, None))
            .await
            .expect("an unavailable /api/ps must not hang the turn");
        drop(sender);
        let mut messages = Vec::new();
        while let Some(update) = updates.recv().await {
            match update {
                Update::Delta { .. } => assert!(!cut, "a rejected reply must not stream"),
                Update::ToolCall { .. } => panic!("a rejected turn must not start its tool"),
                Update::Message { text, .. } => messages.push(text),
                _ => {}
            }
        }
        if cut {
            let failure = result.unwrap_err();
            assert_eq!(failure.kind, Kind::Configuration);
            let diagnosis = if prompt_tokens.unwrap_or_default() == 0 {
                "Ollama did not report how much of the prompt it read"
            } else {
                "Ollama cut this request"
            };
            assert!(failure.summary.contains(diagnosis));
            assert!(failure.summary.contains("32k or more"));
            assert!(
                failure
                    .summary
                    .contains("choose a different provider or model for this teammate")
            );
            assert!(failure.details.contains("OLLAMA_CONTEXT_LENGTH=32768"));
            assert!(failure.retry_delay(0).is_none());
            assert!(!failure.tools_may_have_run);
            assert_eq!(messages, [] as [String; 0]);
            assert_eq!(turn.history.lock().await.len(), before);
            assert!(!scratch.path().join("discarded.txt").exists());
        } else {
            result.unwrap();
            assert_eq!(messages, [text]);
        }
        let requests = stub.bodies();
        assert_eq!(requests.len(), if follow_up { 1 } else { 2 });
        assert_eq!(requests[0].0, "/api/chat");
        assert!(requests[0].1["options"].get("num_ctx").is_none());
        if !follow_up {
            assert_eq!(requests[1].0, "/api/ps");
        }
    }
}

#[tokio::test]
async fn rig_pin_ollama_checks_again_after_a_refused_first_message() {
    let scratch = tempfile::tempdir().unwrap();
    let mut stub = Stub::serve(
        (0..2)
            .flat_map(|_| {
                [
                    ollama_reply(
                        json!({"role":"assistant", "content":"Suspect reply."}),
                        Some(2_050),
                    ),
                    ollama_processes(json!([])),
                ]
            })
            .collect(),
    )
    .await;
    let keys = HashMap::from([(
        "ollama".into(),
        ProviderAuth::Local {
            base_url: stub.url.clone(),
        },
    )]);
    let mut turn = turn_on(keys, "ollama/qwen-test", Vec::new(), scratch.path());
    turn.preamble = "Keep your answers short and clear. ".repeat(2_048);
    let mut history = Vec::new();
    for text in ["Please answer briefly.", "What about this instead?"] {
        turn.steering = Arc::new(turn::Steering::default());
        let message = Message::user(text);
        history.push(message.clone());
        let (sender, mut updates) = mpsc::channel(64);
        let failure = turn.run(&sender, Some(message)).await.unwrap_err();
        assert_eq!(failure.kind, Kind::Configuration);
        assert!(failure.summary.contains("Ollama cut this request"));
        assert_eq!(*turn.history.lock().await, history);
        while let Ok(update) = updates.try_recv() {
            assert!(!matches!(
                update,
                Update::Delta { .. } | Update::Message { .. } | Update::ToolCall { .. }
            ));
        }
    }
    assert_eq!(
        stub.bodies()
            .iter()
            .map(|(path, _)| path.as_str())
            .collect::<Vec<_>>(),
        ["/api/chat", "/api/ps", "/api/chat", "/api/ps"],
    );
}

#[tokio::test]
async fn rig_pin_ollama_streams_the_first_reply_before_usage_when_context_fits() {
    let scratch = tempfile::tempdir().unwrap();
    let finish = Arc::new(Notify::new());
    let finish_chat = finish.clone();
    let fragments = [
        ollama_fragment(json!({"role":"assistant", "thinking":"Checking."})),
        ollama_fragment(json!({"role":"assistant", "content":"Read"})),
        ollama_fragment(json!({"role":"assistant", "content":" it."})),
    ];
    let head = fragments.map(|fragment| format!("{fragment}\n")).concat();
    let body = futures_util::stream::iter([Ok::<_, Infallible>(head)]).chain(
        futures_util::stream::once(async move {
            finish_chat.notified().await;
            Ok(format!("{}\n", ollama_done(Some(2_050))))
        }),
    );
    let mut stub = Stub::serve(vec![
        Answer {
            status: StatusCode::OK,
            headers: Vec::new(),
            content_type: "application/x-ndjson",
            retry_after: None,
            body: Body::from_stream(body),
        },
        ollama_processes(json!([{
            "model": "registry.ollama.ai/library/Qwen-Test:latest",
            "name": "qwen-test:latest", "context_length": 65_536,
        }])),
    ])
    .await;
    let keys = HashMap::from([(
        "ollama".to_string(),
        ProviderAuth::Local {
            base_url: format!("{}/ollama/", stub.url),
        },
    )]);
    let mut turn = turn_on(
        keys,
        "ollama/qwen-test",
        vec![Message::user("Please answer briefly.")],
        scratch.path(),
    );
    turn.preamble = "Keep your answers short and clear. ".repeat(2_048);
    let (sender, mut updates) = mpsc::channel(1024);
    let run = async {
        let result = turn.run(&sender, None).await;
        drop(sender);
        result
    };
    let before_usage = async {
        for (expected_kind, expected_text) in [
            (MessageKind::Thought, "Checking."),
            (MessageKind::Agent, "Read"),
            (MessageKind::Agent, " it."),
        ] {
            loop {
                if let Update::Delta { kind, text, .. } = updates.recv().await.unwrap() {
                    assert_eq!((kind, text.as_str()), (expected_kind, expected_text));
                    break;
                }
            }
        }
        // This deliberately low count would have refused the reply without /api/ps.
        finish.notify_one();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(run, before_usage)
    })
    .await
    .expect("the reply streams while Ollama is still holding usage");
    result.unwrap();
    let mut messages = Vec::new();
    while let Some(update) = updates.recv().await {
        match update {
            Update::Delta { .. } => panic!("the finished reply must not replay its deltas"),
            Update::Message {
                kind: MessageKind::Agent,
                text,
                ..
            } => messages.push(text),
            _ => {}
        }
    }
    assert_eq!(messages, ["Read it."]);
    let requests = stub.bodies();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].0, "/ollama/api/chat");
    assert_eq!(requests[1].0, "/ollama/api/ps");
}

#[tokio::test]
async fn rig_pin_low_chat_completions_usage_is_not_an_ollama_context_cut() {
    let scratch = tempfile::tempdir().unwrap();
    let mut stub = Stub::serve(vec![chat_reply("Read it.")]).await;
    let mut turn = turn_on(
        api_key("openrouter"),
        "openrouter/openai/gpt-test",
        vec![Message::user("Please answer briefly.")],
        scratch.path(),
    );
    turn.preamble = "Keep your answers short and clear. ".repeat(2_048);
    let config = openai::OpenAIConfig::with_key(&openai::wire::OPENROUTER, "test-only-key")
        .with_base_url(&stub.url);
    let model = openrouter_model(config, "openai/gpt-test", Reuse::Rounds).unwrap();
    let (result, updates) = run_on(&model, &turn).await;
    result.unwrap();
    assert_eq!(recorded(&updates).unwrap().input_tokens, Some(10));
    assert!(updates.iter().any(|update| matches!(update,
        Update::Message { text, .. } if text == "Read it."
    )));
    assert_eq!(stub.bodies().len(), 1);
}

// ---- Custom servers -------------------------------------------------------

/// A compatible server writes the Responses API more loosely than OpenAI:
/// output items without an id or a status, a reasoning item's summary null,
/// `created_at` a float, `instructions` echoed back as input items, an empty
/// `error`, a tool's description null, frames with no sequence number. Rig
/// reads each frame as the JSON it is, so a turn on one still answers, calls
/// its tool and sends the call back, and Hotline repairs nothing.
#[tokio::test]
async fn rig_pin_a_custom_servers_loose_responses_frames_make_a_turn() {
    let scratch = tempfile::tempdir().unwrap();
    let response = |output: Value| {
        json!({"id": "resp_pin", "created_at": 1_791_871_040.5, "status": "completed",
            "model": "coder", "error": {}, "incomplete_details": {},
            "instructions": [{"type": "message", "role": "developer", "content": []}],
            "tools": [{"type": "function", "name": "note", "description": null,
                "parameters": {}}],
            "output": output,
            "usage": {"input_tokens": 10, "output_tokens": 5, "total_tokens": 15}})
    };
    let round = |items: Vec<Value>| {
        let mut all = vec![json!({"type": "response.created", "response": response(json!([]))})];
        for (index, item) in items.iter().enumerate() {
            all.push(
                json!({"type": "response.output_item.done", "output_index": index,
                "item": item}),
            );
        }
        all.push(json!({"type": "response.completed", "response": response(json!(items))}));
        events(false, &all)
    };
    let reasoning = json!({"type": "reasoning", "summary": null});
    let call = json!({"type": "function_call", "call_id": "call_pin", "name": "note",
        "arguments": "{\"text\":\"hi\"}"});
    let message = json!({"type": "message", "role": "assistant",
        "content": [{"type": "output_text", "text": "Noted.", "annotations": []}]});
    let mut stub = Stub::serve(vec![round(vec![reasoning, call]), round(vec![message])]).await;
    let provider = format!("custom-{}", uuid::Uuid::new_v4());
    let keys = HashMap::from([(
        provider.clone(),
        ProviderAuth::Custom {
            name: "Local adapter".into(),
            base_url: stub.url.clone(),
            api_key: None,
            config: crate::contract::CustomProvider {
                api: crate::contract::OpenAiApi::Responses,
                models: vec!["coder".into()],
            },
        },
    )]);
    let turn = turn_on(
        keys,
        &format!("{provider}/coder"),
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    let model = crate::providers::custom::client(&stub.url, None, openai::Route::Responses)
        .unwrap()
        .completion("coder")
        .erase();
    let (result, updates) = run_on(&model, &turn).await;
    result.unwrap();
    assert!(
        updates.iter().any(|update| matches!(update,
            Update::Message { text, .. } if text == "Noted.")),
        "{updates:?}"
    );
    let bodies = stub.bodies();
    assert_eq!(bodies.len(), 2);
    let input = bodies[1].1["input"].as_array().unwrap();
    assert!(
        input
            .iter()
            .any(|item| item["type"] == "function_call_output" && item["call_id"] == "call_pin"),
        "{}",
        bodies[1].1
    );
}

// ---- Refusals -------------------------------------------------------------

/// How Hotline reads a provider's refusal of a turn's request, as the
/// provider sends it. The shapes are the providers' own error bodies.
#[tokio::test]
async fn rig_pin_provider_refusals_classify_as_before() {
    let anthropic = |url: &str| -> DynModel<Completion> { claude_at(url, Reuse::Rounds) };
    let openai = |url: &str| -> DynModel<Completion> {
        openai::OpenAIConfig::new("test-only-key")
            .with_base_url(url)
            .client()
            .completion("gpt-test")
            .erase()
    };
    let openrouter = |url: &str| -> DynModel<Completion> {
        openrouter_model(
            openai::OpenAIConfig::with_key(&openai::wire::OPENROUTER, "test-only-key")
                .with_base_url(url),
            "anthropic/claude-test",
            Reuse::Rounds,
        )
        .unwrap()
    };
    let gemini = |url: &str| -> DynModel<Completion> {
        gemini::GeminiConfig::new("test-only-key")
            .with_base_url(url)
            .client()
            .completion("gemini-test")
            .erase()
    };
    type Route = fn(&str) -> DynModel<Completion>;
    /// What a route answered and how Hotline reads it: the case, the route, the
    /// status, `retry-after`, the body; the kind and the retry it reads.
    type Case = (
        &'static str,
        Route,
        u16,
        Option<&'static str>,
        &'static str,
        Kind,
        Option<u64>,
    );
    #[rustfmt::skip]
    let table: Vec<Case> = vec![
        ("claude overloaded", anthropic, 529, None,
            r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"},"request_id":"req_011CTpin"}"#,
            Kind::Provider, None),
        ("claude rate limit", anthropic, 429, Some("17"),
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"This request would exceed the rate limit for your organization of 50,000 input tokens per minute. For details, refer to: https://docs.claude.com/en/api/rate-limits."}}"#,
            Kind::RateLimit, Some(17)),
        ("claude prompt too long", anthropic, 400, None,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 208310 tokens > 200000 maximum"}}"#,
            Kind::Context, None),
        ("claude credit", anthropic, 400, None,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or purchase credits."}}"#,
            Kind::Quota, None),
        ("claude key", anthropic, 401, None,
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
            Kind::Auth, None),
        ("openai quota", openai, 429, None,
            r#"{"error":{"message":"You exceeded your current quota, please check your plan and billing details.","type":"insufficient_quota","param":null,"code":"insufficient_quota"}}"#,
            Kind::Quota, None),
        ("openai context", openai, 400, None,
            r#"{"error":{"message":"Your input exceeds the context window of this model. Please adjust your input and try again.","type":"invalid_request_error","param":"input","code":"context_length_exceeded"}}"#,
            Kind::Context, None),
        ("openai unsaved item", openai, 400, None,
            r#"{"error":{"message":"Item with id 'rs_pin' not found. Items are not persisted when `store` is set to false. Try again with `store` set to true, or remove this item from your input.","type":"invalid_request_error","param":"input","code":null}}"#,
            Kind::Replay, None),
        ("openai key", openai, 401, None,
            r#"{"error":{"message":"Incorrect API key provided: test-onl*-key.","type":"invalid_request_error","param":null,"code":"invalid_api_key"}}"#,
            Kind::Auth, None),
        ("openai overloaded", openai, 503, None,
            r#"{"error":{"message":"The server is overloaded or not ready yet.","type":"server_error","param":null,"code":null}}"#,
            Kind::Transport, None),
        ("openrouter credits", openrouter, 402, None,
            r#"{"error":{"message":"This request requires more credits, or fewer max_tokens. You requested up to 4096 tokens, but can only afford 1000.","code":402},"user_id":"user_pin"}"#,
            Kind::Quota, None),
        ("openrouter upstream limit", openrouter, 429, None,
            r#"{"error":{"message":"Provider returned error","code":429,"metadata":{"raw":"anthropic/claude-test is temporarily rate-limited upstream. Please retry shortly.","provider_name":"Anthropic"}},"user_id":"user_pin"}"#,
            Kind::RateLimit, None),
        ("gemini exhausted", gemini, 429, None,
            r#"{"error":{"code":429,"message":"Resource has been exhausted (e.g. check quota).","status":"RESOURCE_EXHAUSTED"}}"#,
            Kind::RateLimit, None),
        ("gemini overloaded", gemini, 503, None,
            r#"{"error":{"code":503,"message":"The model is overloaded. Please try again later.","status":"UNAVAILABLE"}}"#,
            Kind::Transport, None),
    ];
    for (case, route, status, retry_after, body, kind, retry_after_seconds) in table {
        let stub = Stub::serve(vec![refusal(status, retry_after, body)]).await;
        let failure = refused(&route(&stub.url)).await;
        assert_eq!(
            (failure.kind, failure.status, failure.retry_after_seconds),
            (kind, Some(status), retry_after_seconds),
            "{case}: {}",
            failure.details
        );
    }
}

/// The failure a turn's streamed request on `model` ends in, whether the
/// request is refused or its stream is.
async fn refused(model: &DynModel<Completion>) -> Failure {
    let request = rig::completion::CompletionRequest::new("hello")
        .preamble(PREAMBLE)
        .max_tokens(64);
    match model.stream(request) {
        Err(error) => Failure::provider(error, "request"),
        Ok(mut stream) => loop {
            match stream.next().await {
                Some(Err(error)) => break Failure::provider(error, "stream"),
                Some(Ok(_)) => {}
                None => panic!("the stream ended without a refusal"),
            }
        },
    }
}

/// A Responses round whose output is `items`, streamed as the ChatGPT
/// backend streams it.
fn responses_round(items: Vec<Value>) -> Answer {
    let response = |status: &str, output: Value| {
        json!({"id": "resp_pin", "object": "response", "created_at": 1, "status": status,
            "model": "gpt-test", "output": output,
            "usage": {"input_tokens": 10, "output_tokens": 5, "total_tokens": 15}})
    };
    let mut all = vec![json!({"type": "response.created", "sequence_number": 0,
        "response": response("in_progress", json!([]))})];
    for (index, item) in items.iter().enumerate() {
        all.push(json!({"type": "response.output_item.done",
            "sequence_number": index + 1, "output_index": index, "item": item}));
    }
    all.push(
        json!({"type": "response.completed", "sequence_number": items.len() + 1,
        "response": response("completed", json!(items))}),
    );
    events(true, &all)
}

/// The bodies of a ChatGPT sign-in's requests over two rounds of a turn and
/// the next turn, after a history a restart read back (whose reply has no
/// provider id): as Rig writes them, or through the hook Hotline sends them
/// through ([`crate::providers::chatgpt::codex_shape`]) when `codex_shaped`.
async fn chatgpt_requests(codex_shaped: bool) -> Vec<Value> {
    let reasoning = |id: &str| {
        json!({"type": "reasoning", "id": id, "summary": [{"type": "summary_text", "text": "Noting it."}],
            "encrypted_content": format!("encrypted-{id}")})
    };
    let message = |id: &str| {
        json!({"type": "message", "id": id, "role": "assistant", "status": "completed",
            "content": [{"type": "output_text", "text": "Noted.", "annotations": []}]})
    };
    let call = json!({"type": "function_call", "id": "fc_1", "call_id": "call_1",
        "name": "note", "arguments": "{\"text\":\"hi\"}", "status": "completed"});
    let mut stub = Stub::serve(vec![
        responses_round(vec![reasoning("rs_1"), call]),
        responses_round(vec![reasoning("rs_2"), message("msg_2")]),
        responses_round(vec![reasoning("rs_3"), message("msg_3")]),
    ])
    .await;
    let config = openai::OpenAIConfig::with_key(&rig::providers::chatgpt::DIALECT, "token")
        .with_base_url(&stub.url);
    let model = if codex_shaped {
        let hook =
            crate::providers::outgoing::Outgoing::mended(crate::providers::chatgpt::codex_shape)
                .unwrap();
        config.connect(hook).completion("gpt-test").erase()
    } else {
        config.client().completion("gpt-test").erase()
    };
    let scratch = tempfile::tempdir().unwrap();
    let turn = turn_on(
        api_key("openai-codex"),
        "openai-codex/gpt-test",
        vec![
            Message::user("Earlier."),
            Message::assistant("An earlier reply."),
            Message::user("Note hi."),
        ],
        scratch.path(),
    );
    let (result, _) = run_on(&model, &turn).await;
    result.unwrap();
    turn.history.lock().await.push(Message::user("Again."));
    let (result, _) = run_on(&model, &turn).await;
    result.unwrap();

    let sent: Vec<Value> = lock(&stub.raw)
        .iter()
        .map(|body| serde_json::from_slice(body).unwrap())
        .collect();
    assert_eq!(sent.len(), 3);
    assert_eq!(stub.bodies().len(), 3);
    sent
}

/// Every request of `sent` begins with the whole of the one before it: the
/// same instructions and tools, and its input item for item, byte for byte,
/// with only new items after.
fn assert_each_begins_with_the_one_before(sent: &[Value]) {
    for (round, pair) in sent.windows(2).enumerate() {
        let (before, after) = (&pair[0], &pair[1]);
        let rest = |body: &Value| {
            let mut body = body.clone();
            body.as_object_mut().unwrap().remove("input");
            body.to_string()
        };
        assert_eq!(rest(before), rest(after), "request {round} and the next");
        let (earlier, later) = (
            before["input"].as_array().unwrap(),
            after["input"].as_array().unwrap(),
        );
        assert!(later.len() > earlier.len(), "request {round}: {after}");
        for (index, item) in earlier.iter().enumerate() {
            assert_eq!(
                item.to_string(),
                later[index].to_string(),
                "request {round}, input item {index}"
            );
        }
    }
}

/// A prompt cache matches a request's prefix, so every request of a
/// conversation must begin with the whole of the one before it. Over two
/// rounds of a turn and the next turn on a ChatGPT sign-in, after a history
/// a restart read back (whose reply has no provider id).
#[tokio::test]
async fn rig_pin_each_chatgpt_request_begins_with_the_whole_of_the_one_before() {
    assert_each_begins_with_the_one_before(&chatgpt_requests(false).await);
}

/// The same requests shaped like the Codex CLI's on their way out still each
/// begin with the whole of the one before: no top-level `instructions`, the
/// preamble first in `input` as a developer message, and every item with an
/// id that is the same in every request it is in.
#[tokio::test]
async fn rig_pin_codex_shaped_chatgpt_requests_keep_the_prefix_and_their_ids() {
    let sent = chatgpt_requests(true).await;
    assert_each_begins_with_the_one_before(&sent);
    for body in &sent {
        assert!(body.get("instructions").is_none(), "{body}");
        let input = body["input"].as_array().unwrap();
        assert_eq!(input[0]["role"], "developer");
        assert!(
            input[0]["content"][0]["text"]
                .as_str()
                .unwrap()
                .ends_with(PREAMBLE)
        );
        let ids: Vec<&str> = input
            .iter()
            .map(|item| {
                item["id"]
                    .as_str()
                    .unwrap_or_else(|| panic!("no id: {item}"))
            })
            .collect();
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
    }
    let last = sent.last().unwrap()["input"].as_array().unwrap();
    let kinds: Vec<(&str, &str)> = last
        .iter()
        .map(|item| {
            let id = item["id"].as_str().unwrap();
            (item["type"].as_str().unwrap(), &id[..id.find('_').unwrap()])
        })
        .collect();
    assert!(
        kinds.contains(&("function_call_output", "fco")),
        "{kinds:?}"
    );
    assert!(
        kinds.iter().all(|(kind, prefix)| match *kind {
            "message" => *prefix == "msg",
            "reasoning" => *prefix == "rs",
            "function_call" => *prefix == "fc",
            "function_call_output" => *prefix == "fco",
            _ => false,
        }),
        "{kinds:?}"
    );
}

/// The `x-codex-turn-state` header of each request that reached `stub`, in
/// order: `None` where a request carried none.
fn turn_states(stub: &Stub) -> Vec<Option<String>> {
    lock(&stub.headers)
        .iter()
        .map(|headers| {
            headers
                .get("x-codex-turn-state")
                .map(|value| value.to_str().unwrap().to_owned())
        })
        .collect()
}

/// ChatGPT names a turn's sticky route in an `x-codex-turn-state` response
/// header. The first one a turn is given goes back on every later request of
/// that turn, as the Codex CLI sends it, and a later one does not replace
/// it; the next turn starts with none.
#[tokio::test]
async fn rig_pin_a_chatgpt_turn_sends_its_routing_token_back_and_the_next_turn_does_not() {
    let call = json!({"type": "function_call", "id": "fc_1", "call_id": "call_1",
        "name": "note", "arguments": "{\"text\":\"hi\"}", "status": "completed"});
    let message = json!({"type": "message", "id": "msg_1", "role": "assistant",
        "status": "completed", "content": [{"type": "output_text", "text": "Noted."}]});
    let stub = Stub::serve(vec![
        responses_round(vec![call]).with_header("x-codex-turn-state", "route-one"),
        responses_round(vec![message.clone()]).with_header("x-codex-turn-state", "route-later"),
        responses_round(vec![message]).with_header("x-codex-turn-state", "route-two"),
    ])
    .await;
    let scratch = tempfile::tempdir().unwrap();
    let turn = turn_on(
        api_key("openai-codex"),
        "openai-codex/gpt-test",
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    // Each turn builds its model, as `Turn::run` does.
    let first =
        crate::providers::chatgpt::unsigned_model(&stub.url, "gpt-test", Some(&turn.chatgpt));
    let (result, _) = run_on(&first, &turn).await;
    result.unwrap();
    turn.history.lock().await.push(Message::user("Again."));
    let second =
        crate::providers::chatgpt::unsigned_model(&stub.url, "gpt-test", Some(&turn.chatgpt));
    let (result, _) = run_on(&second, &turn).await;
    result.unwrap();
    assert_eq!(
        turn_states(&stub),
        [None, Some("route-one".to_owned()), None]
    );
}

/// A helper's turn routes by the session that started it: every request
/// carries the parent's `session-id`, and the key its link names as the
/// body's `prompt_cache_key`.
#[tokio::test]
async fn rig_pin_a_helpers_chatgpt_requests_route_by_its_parent() {
    let mut stub = Stub::serve(responses_two_rounds()).await;
    let scratch = tempfile::tempdir().unwrap();
    let mut turn = turn_on(
        api_key("openai-codex"),
        "openai-codex/gpt-test",
        vec![Message::user("Note hi.")],
        scratch.path(),
    );
    turn.chatgpt = crate::providers::chatgpt::Link {
        route: "parent-session".into(),
        key: "parent-session".into(),
        socket: Arc::new(crate::providers::chatgpt::socket::Socket::http_only()),
    };
    let model =
        crate::providers::chatgpt::unsigned_model(&stub.url, "gpt-test", Some(&turn.chatgpt));
    let (result, _) = run_on(&model, &turn).await;
    result.unwrap();
    assert_eq!(*lock(&stub.sessions), ["parent-session", "parent-session"]);
    for (_, body) in stub.bodies() {
        assert_eq!(body["prompt_cache_key"], "parent-session", "{body}");
    }

    // With the helper's own key kept, only the header is the parent's.
    let mut stub = Stub::serve(responses_two_rounds()).await;
    turn.chatgpt.key = "own-session".into();
    *turn.history.lock().await = vec![Message::user("Note hi.")];
    let model =
        crate::providers::chatgpt::unsigned_model(&stub.url, "gpt-test", Some(&turn.chatgpt));
    let (result, _) = run_on(&model, &turn).await;
    result.unwrap();
    assert_eq!(*lock(&stub.sessions), ["parent-session", "parent-session"]);
    for (_, body) in stub.bodies() {
        assert_eq!(body["prompt_cache_key"], "own-session", "{body}");
    }
}

/// A helper routes by its own session by default. Switched to follow its
/// parent, it does so only when both resolve to the same ChatGPT sign-in: on
/// another account, or another provider, it routes by its own session, and
/// the parent's key goes nowhere else.
#[test]
fn rig_pin_a_helper_follows_its_parent_only_when_switched_and_on_the_same_sign_in() {
    use crate::providers::chatgpt::HelperRoute;
    let parent = crate::driver::ParentRoute {
        session: "parent-session".into(),
        credential: "logins/one".into(),
    };
    let link = |credential: Option<&str>, route| {
        let link = super::super::chatgpt_link_with(
            "own-session",
            Some(&parent),
            credential.map(Path::new),
            Arc::default(),
            route,
        );
        (link.route, link.key)
    };
    let own = ("own-session".to_string(), "own-session".to_string());
    assert_eq!(link(Some("logins/one"), HelperRoute::Own), own, "default");
    assert_eq!(
        link(Some("logins/one"), HelperRoute::Parent),
        ("parent-session".to_string(), "parent-session".to_string())
    );
    assert_eq!(
        link(Some("logins/one"), HelperRoute::ParentRouteOwnKey),
        ("parent-session".to_string(), "own-session".to_string())
    );
    for (case, credential) in [
        ("another account", Some("logins/two")),
        ("another provider", None),
    ] {
        assert_eq!(link(credential, HelperRoute::Parent), own, "{case}");
    }
    let alone = super::super::chatgpt_link_with(
        "own-session",
        None,
        Some(Path::new("logins/one")),
        Arc::default(),
        HelperRoute::Parent,
    );
    assert_eq!(alone.route, "own-session");
}

/// The ChatGPT key a turn's link names is a ChatGPT request's alone: a turn
/// on any other provider sends its session's own cache key, whatever the
/// link says.
#[test]
fn rig_pin_the_chatgpt_route_key_goes_to_chatgpt_alone() {
    let scratch = tempfile::tempdir().unwrap();
    for (provider, model, key) in [
        ("openai-codex", "openai-codex/gpt-test", "parent-session"),
        ("anthropic", "anthropic/claude-test", "conversation-pin"),
        ("openai", "openai/gpt-test", "conversation-pin"),
    ] {
        let mut turn = turn_on(
            api_key(provider),
            model,
            vec![Message::user("Hi.")],
            scratch.path(),
        );
        turn.chatgpt.route = "parent-session".into();
        turn.chatgpt.key = "parent-session".into();
        let settings = turn.settings(None).unwrap();
        assert_eq!(settings.cache_key.as_deref(), Some(key), "{model}");
    }
}

/// A round the turn tries again is signed for the account the turn's first
/// request went on, or not at all: a sign-in that now names another account
/// ends the turn, and that account is sent nothing.
#[tokio::test]
async fn rig_pin_a_round_tried_again_never_goes_to_another_account() {
    let stub = Stub::serve(vec![
        refusal(503, None, r#"{"error":{"message":"Busy."}}"#),
        responses_round(vec![
            json!({"type": "message", "id": "msg_1", "role": "assistant",
            "status": "completed", "content": [{"type": "output_text", "text": "Hi."}]}),
        ]),
    ])
    .await;
    let scratch = tempfile::tempdir().unwrap();
    let turn = turn_on(
        api_key("openai-codex"),
        "openai-codex/gpt-test",
        vec![Message::user("Hi.")],
        scratch.path(),
    );
    let model = crate::providers::chatgpt::unsigned_model_as(
        &stub.url,
        "gpt-test",
        Some(&turn.chatgpt),
        &["account-a", "account-b"],
    );
    let (result, _) = run_on(&model, &turn).await;
    let failure = result.expect_err("the turn ends");
    assert_eq!(failure.kind, crate::driver::failure::Kind::AccountChanged);
    assert!(failure.retry_delay(0).is_none());
    let accounts: Vec<Option<String>> = lock(&stub.headers)
        .iter()
        .map(|headers| {
            headers
                .get("chatgpt-account-id")
                .map(|value| value.to_str().unwrap().to_owned())
        })
        .collect();
    assert_eq!(
        accounts,
        [Some("account-a".to_owned())],
        "account B got nothing"
    );
}

// ---- ChatGPT over its WebSocket -------------------------------------------

use crate::providers::chatgpt::socket::tests::{Reply, WsStub, nowhere, reply};

/// A turn whose ChatGPT requests go over the socket at `ws` (HTTP at
/// `http` when it falls back).
fn socket_turn(ws: &str, scratch: &Path) -> Turn {
    let mut turn = turn_on(
        api_key("openai-codex"),
        "openai-codex/gpt-test",
        vec![Message::user("Note hi.")],
        scratch,
    );
    turn.chatgpt = crate::providers::chatgpt::Link {
        socket: Arc::new(crate::providers::chatgpt::socket::Socket::at(ws)),
        ..crate::providers::chatgpt::Link::new("conversation-pin")
    };
    turn
}

/// A turn on `turn`'s link, its model built as `Turn::run` builds one.
async fn socket_round(http: &str, turn: &Turn) -> (Result<(), Failure>, Vec<Update>) {
    let model = crate::providers::chatgpt::unsigned_model(http, "gpt-test", Some(&turn.chatgpt));
    run_on(&model, turn).await
}

fn socket_reasoning() -> Value {
    json!({"type": "reasoning", "id": "rs_1",
        "summary": [{"type": "summary_text", "text": "Noting it."}],
        "encrypted_content": "encrypted-rs_1"})
}

fn socket_call() -> Value {
    json!({"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "note",
        "arguments": "{\"text\":\"hi\"}", "status": "completed"})
}

fn socket_message(id: &str) -> Value {
    json!({"type": "message", "id": id, "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": "Noted.", "annotations": []}]})
}

/// Over the socket, the first request of a connection goes in full and each
/// later one, in the turn and the next, names the response before and
/// carries only what came after it. Reasoning goes out and comes back with
/// its call, the call runs, and the turn's record counts the cached input.
/// One connection serves both turns, opened with the HTTP route's headers.
#[tokio::test]
async fn rig_pin_chatgpt_over_the_socket_sends_only_new_items() {
    let ws = WsStub::serve(vec![
        Reply::Events(reply("resp_1", &[socket_reasoning(), socket_call()], 0)),
        Reply::Events(reply("resp_2", &[socket_message("msg_2")], 900)),
        Reply::Events(reply("resp_3", &[socket_message("msg_3")], 950)),
    ])
    .await;
    let http = Stub::serve(Vec::new()).await;
    let scratch = tempfile::tempdir().unwrap();
    let turn = socket_turn(&ws.url, scratch.path());
    let (result, updates) = socket_round(&http.url, &turn).await;
    result.unwrap();
    assert!(
        updates
            .iter()
            .any(|update| matches!(update, Update::ToolCall { kind, .. } if kind == "note")),
        "the call ran"
    );
    let record = recorded(&updates).unwrap();
    assert_eq!(record.input_tokens, Some(2000));
    assert_eq!(record.cache_read_tokens, Some(900));
    assert_eq!(turn.chatgpt.socket.sent(), Some("websocket incremental"));
    turn.history.lock().await.push(Message::user("Again."));
    let (result, _) = socket_round(&http.url, &turn).await;
    result.unwrap();

    let sent = ws.messages();
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(lock(&http.raw).is_empty(), "nothing went over HTTP");
    assert_eq!(sent[0]["type"], "response.create");
    assert!(sent[0].get("previous_response_id").is_none());
    assert_eq!(sent[0]["input"][0]["role"], "developer");
    let full = sent[0]["input"].as_array().unwrap().len();

    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    let new = sent[1]["input"].as_array().unwrap();
    assert_eq!(new.len(), 1, "{new:?}");
    assert_eq!(new[0]["type"], "function_call_output");
    assert_eq!(new[0]["call_id"], "call_1");

    assert_eq!(sent[2]["previous_response_id"], "resp_2");
    let new = sent[2]["input"].as_array().unwrap();
    assert_eq!(new.len(), 1, "{new:?}");
    assert_eq!(new[0]["content"][0]["text"], "Again.");
    for message in &sent {
        assert_eq!(message["prompt_cache_key"], "conversation-pin");
        assert_eq!(message["tools"], sent[0]["tools"]);
    }
    assert!(full >= 2);

    let handshakes = ws.handshakes();
    assert_eq!(handshakes.len(), 1, "one connection for both turns");
    assert_eq!(
        handshakes[0]["openai-beta"],
        "responses_websockets=2026-02-06"
    );
    assert_eq!(handshakes[0]["session-id"], "conversation-pin");
    assert!(handshakes[0].get("originator").is_some());
    assert!(handshakes[0].get("x-codex-turn-state").is_none());
}

/// The routing token comes back in a `response.metadata` event and goes
/// out in the next message's `client_metadata` within the turn; the next
/// turn's first message carries none.
#[tokio::test]
async fn rig_pin_chatgpt_over_the_socket_replays_the_turns_routing_token() {
    let metadata = json!({"type": "response.metadata",
        "headers": {"x-codex-turn-state": "route-one"}});
    let mut first = vec![metadata];
    first.extend(reply("resp_1", &[socket_call()], 0));
    let ws = WsStub::serve(vec![
        Reply::Events(first),
        Reply::Events(reply("resp_2", &[socket_message("msg_2")], 0)),
        Reply::Events(reply("resp_3", &[socket_message("msg_3")], 0)),
    ])
    .await;
    let http = Stub::serve(Vec::new()).await;
    let scratch = tempfile::tempdir().unwrap();
    let turn = socket_turn(&ws.url, scratch.path());
    socket_round(&http.url, &turn).await.0.unwrap();
    turn.history.lock().await.push(Message::user("Again."));
    socket_round(&http.url, &turn).await.0.unwrap();
    let states: Vec<Value> = ws
        .messages()
        .iter()
        .map(|message| message["client_metadata"]["x-codex-turn-state"].clone())
        .collect();
    assert_eq!(states, [Value::Null, json!("route-one"), Value::Null]);
}

/// A continuation the backend no longer holds is sent again in full on a
/// new connection, and the turn goes on.
#[tokio::test]
async fn rig_pin_chatgpt_over_the_socket_resends_in_full_when_the_response_is_gone() {
    let gone = json!({"type": "error", "status": 400, "error": {"type": "invalid_request_error",
        "code": "previous_response_not_found", "message": "Previous response not found."}});
    let ws = WsStub::serve(vec![
        Reply::Events(reply("resp_1", &[socket_call()], 0)),
        Reply::Events(vec![gone]),
        Reply::Events(reply("resp_2", &[socket_message("msg_2")], 0)),
    ])
    .await;
    let http = Stub::serve(Vec::new()).await;
    let scratch = tempfile::tempdir().unwrap();
    let turn = socket_turn(&ws.url, scratch.path());
    socket_round(&http.url, &turn).await.0.unwrap();
    let sent = ws.messages();
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    assert!(sent[2].get("previous_response_id").is_none());
    assert!(sent[2]["input"].as_array().unwrap().len() > 2, "in full");
    assert_eq!(ws.handshakes().len(), 2, "a new connection after the error");
    assert_eq!(turn.chatgpt.socket.sent(), Some("websocket full"));
}

/// With no connection to be had, each request goes over HTTP in full, and
/// after two failures the session stops trying the socket.
#[tokio::test]
async fn rig_pin_chatgpt_falls_back_to_http_when_the_socket_will_not_open() {
    let mut http = Stub::serve(responses_two_rounds()).await;
    let scratch = tempfile::tempdir().unwrap();
    let turn = socket_turn(&nowhere().await, scratch.path());
    let (result, updates) = socket_round(&http.url, &turn).await;
    result.unwrap();
    assert!(recorded(&updates).is_some());
    let bodies = http.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(
        bodies
            .iter()
            .all(|(_, body)| body.get("previous_response_id").is_none())
    );
    assert_eq!(turn.chatgpt.socket.sent(), Some("http"));
    assert!(!turn.chatgpt.socket.wanted(), "the session stays on HTTP");
}

/// A reply the connection loses part-way ends short, the turn tries the
/// round again, and a new connection takes it in full, as it would an HTTP
/// stream that was cut. A request that went out and heard nothing back
/// (the connection closed on it) is not sent again, over the socket or
/// over HTTP: the turn fails as delivery unknown and says so.
#[tokio::test]
async fn rig_pin_chatgpt_over_the_socket_never_resends_a_request_it_lost() {
    let mut started = reply("resp_x", &[], 0);
    started.truncate(1);
    let ws = WsStub::serve(vec![
        Reply::EventsThenClose(started),
        Reply::Events(reply("resp_1", &[socket_call()], 0)),
        Reply::Close,
    ])
    .await;
    let http = Stub::serve(Vec::new()).await;
    let scratch = tempfile::tempdir().unwrap();
    let turn = socket_turn(&ws.url, scratch.path());
    let (result, _) = socket_round(&http.url, &turn).await;
    let failure = result.expect_err("the lost request ends the turn");
    assert_eq!(failure.kind, crate::driver::failure::Kind::DeliveryUnknown);
    assert!(failure.retry_delay(0).is_none(), "never retried by itself");
    let sent = ws.messages();
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0]["input"], sent[1]["input"], "the same round again");
    assert!(sent[1].get("previous_response_id").is_none(), "in full");
    assert_eq!(sent[2]["previous_response_id"], "resp_1");
    assert!(lock(&http.raw).is_empty(), "nothing went over HTTP");
    assert_eq!(
        ws.handshakes().len(),
        2,
        "the lost connection, and the one that closed on the third"
    );
    assert!(turn.chatgpt.socket.wanted(), "one failure at a time");
}

/// The server's own refusal (a sign-in it will not take, a usage limit) is
/// the turn's failure exactly as the HTTP route's status would make it, and
/// nothing is sent again.
#[tokio::test]
async fn rig_pin_chatgpt_over_the_socket_passes_a_refusal_through() {
    let refused = json!({"type": "error", "status": 401, "error": {"type": "invalid_request_error",
        "code": "token_expired", "message": "Provided authentication token is expired."}});
    let ws = WsStub::serve(vec![Reply::Events(vec![refused])]).await;
    let http = Stub::serve(Vec::new()).await;
    let scratch = tempfile::tempdir().unwrap();
    let turn = socket_turn(&ws.url, scratch.path());
    let (result, _) = socket_round(&http.url, &turn).await;
    let failure = result.expect_err("refused");
    assert_eq!(failure.kind, crate::driver::failure::Kind::Auth);
    assert_eq!(failure.status, Some(401));
    assert_eq!(ws.messages().len(), 1);
    assert!(lock(&http.raw).is_empty(), "nothing went over HTTP");
}

/// A message larger than the socket takes fails the turn as too large, as
/// the reply's first event and part-way: one request over the socket,
/// none over HTTP, and the round is not sent again.
#[tokio::test]
async fn rig_pin_chatgpt_a_message_over_the_limit_fails_the_turn_once() {
    let huge = json!({"type": "response.output_text.delta",
        "delta": "x".repeat(16 * 1024 * 1024 + 1)});
    let mut began = reply("resp_1", &[], 0);
    began.truncate(1);
    for events in [vec![huge.clone()], [began, vec![huge.clone()]].concat()] {
        let ws = WsStub::serve(vec![Reply::Events(events)]).await;
        let http = Stub::serve(Vec::new()).await;
        let scratch = tempfile::tempdir().unwrap();
        let turn = socket_turn(&ws.url, scratch.path());
        let (result, _) = socket_round(&http.url, &turn).await;
        let failure = result.expect_err("too large");
        assert_eq!(failure.kind, crate::driver::failure::Kind::ReplyTooLarge);
        assert!(failure.retry_delay(0).is_none());
        assert_eq!(ws.messages().len(), 1, "one request over the socket");
        assert!(lock(&http.raw).is_empty(), "nothing over HTTP");
    }
}

// ---- Helpers running across rounds ----------------------------------------

/// Subagents whose reports wait, each until the turn's `release` tool names
/// its task: a helper that stays running for as many rounds as the script
/// says.
#[derive(Clone)]
struct Held {
    gates: Arc<Mutex<HashMap<String, Arc<Notify>>>>,
    /// Each helper's job id, by its task.
    runs: Arc<Mutex<HashMap<String, String>>>,
    /// The call ids the turn has published a result for
    /// ([`Update::ToolResult`]), as [`run_with_helpers`] reads them.
    published: Arc<tokio::sync::watch::Sender<std::collections::HashSet<String>>>,
}

impl Held {
    fn new() -> Self {
        Self {
            gates: Arc::default(),
            runs: Arc::default(),
            published: Arc::new(tokio::sync::watch::channel(std::collections::HashSet::new()).0),
        }
    }

    fn gate(&self, task: &str) -> Arc<Notify> {
        lock(&self.gates)
            .entry(task.to_owned())
            .or_default()
            .clone()
    }

    /// The tool that lets `task`'s helper finish, and returns once the turn
    /// has recorded it: the job's card has its result, which the turn sends
    /// only after the job registry has marked the job finished, and the turn
    /// takes the report into the next request before it runs this call
    /// again. The next request carries the report, however loaded the
    /// machine.
    fn release_tool(&self) -> DynamicTool {
        let held = self.clone();
        DynamicTool::new(
            rig::message::ToolName::new("release").unwrap(),
            "Let a helper finish.",
            json!({"type": "object", "properties": {"task": {"type": "string"}}, "required": ["task"]}),
            move |arguments| {
                let task = arguments["task"].as_str().unwrap_or_default().to_owned();
                let gate = held.gate(&task);
                let job = lock(&held.runs)
                    .get(&task)
                    .cloned()
                    .unwrap_or_else(|| panic!("no helper runs {task}"));
                let mut published = held.published.subscribe();
                Box::pin(async move {
                    gate.notify_one();
                    tokio::time::timeout(
                        Duration::from_secs(30),
                        published.wait_for(|ids| ids.contains(&job)),
                    )
                    .await
                    .unwrap_or_else(|_| panic!("the turn never recorded {task}'s result"))
                    .unwrap();
                    Ok(ToolOutput::text("released"))
                })
            },
        )
    }
}

impl crate::session::jobs::Delegate for Held {
    fn run(
        &self,
        job: String,
        task: crate::session::jobs::SubagentTask,
        _: tokio_util::sync::CancellationToken,
    ) -> futures_util::future::BoxFuture<'static, crate::session::jobs::Finished> {
        let gate = self.gate(&task.brief.task);
        lock(&self.runs).insert(task.brief.task.clone(), job);
        Box::pin(async move {
            gate.notified().await;
            crate::session::jobs::Finished {
                state: crate::session::jobs::JobState::Succeeded,
                output: format!("Report on {}: all fine.", task.brief.task),
            }
        })
    }
}

/// The rounds of a turn that starts two helpers in one response, keeps
/// calling `note` while both run, lets `alpha` finish, then `beta`, and
/// answers once both reports are in.
fn helper_rounds() -> Vec<Vec<Value>> {
    let reasoning = |n: usize| {
        json!({"type": "reasoning", "id": format!("rs_{n}"),
            "summary": [{"type": "summary_text", "text": "Working."}],
            "encrypted_content": format!("encrypted-rs_{n}")})
    };
    let call = |n: usize, name: &str, arguments: Value| {
        json!({"type": "function_call", "id": format!("fc_{n}"), "call_id": format!("call_{n}"),
            "name": name, "arguments": arguments.to_string(), "status": "completed"})
    };
    let note = |n: usize| {
        vec![
            reasoning(n),
            call(n, "note", json!({"text": format!("step {n}")})),
        ]
    };
    let release =
        |n: usize, task: &str| vec![reasoning(n), call(n, "release", json!({"task": task}))];
    vec![
        vec![
            reasoning(1),
            call(1, "subagent", json!({"task": "alpha", "title": "Alpha"})),
            json!({"type": "function_call", "id": "fc_1b", "call_id": "call_1b", "name": "subagent",
                "arguments": json!({"task": "beta", "title": "Beta"}).to_string(), "status": "completed"}),
        ],
        note(2),
        note(3),
        release(4, "alpha"),
        note(5),
        release(6, "beta"),
        note(7),
        vec![
            reasoning(8),
            json!({"type": "message", "id": "msg_8", "role": "assistant", "status": "completed",
                "content": [{"type": "output_text", "text": "Both helpers are done.", "annotations": []}]}),
        ],
    ]
}

/// [`run_on`] with [`note_tool`] and `held`'s `release` tool.
async fn run_with_helpers(
    model: &DynModel<Completion>,
    turn: &Turn,
    held: &Held,
) -> (Result<(), Failure>, Vec<Update>) {
    let mut tools = rig::tool::ToolSet::default();
    tools.add_dynamic_tool(note_tool());
    tools.add_dynamic_tool(held.release_tool());
    let template = turn::Template {
        tools: tools.tool_definitions(),
        settings: turn.settings(None).unwrap(),
    };
    let (sender, mut receiver) = mpsc::channel(1024);
    let published = held.published.clone();
    let reader = tokio::spawn(async move {
        let mut updates = Vec::new();
        while let Some(update) = receiver.recv().await {
            if let Update::ToolResult { call_id, .. } = &update {
                published.send_modify(|ids| {
                    ids.insert(call_id.clone());
                });
            }
            updates.push(update);
        }
        updates
    });
    let result = turn::run(model, template, &tools, turn, &sender, None).await;
    drop(sender);
    (result, reader.await.unwrap())
}

/// A ChatGPT turn with helpers, over HTTP as the Codex CLI shapes it: the
/// body of each of its requests.
async fn chatgpt_requests_with_helpers() -> Vec<Value> {
    let rounds = helper_rounds();
    let count = rounds.len();
    let stub = Stub::serve(rounds.into_iter().map(responses_round).collect()).await;
    let scratch = tempfile::tempdir().unwrap();
    let held = Held::new();
    let mut turn = turn_on(
        api_key("openai-codex"),
        "openai-codex/gpt-test",
        vec![Message::user("Check alpha and beta.")],
        scratch.path(),
    );
    turn.delegate = Some(Arc::new(held.clone()));
    let model =
        crate::providers::chatgpt::unsigned_model(&stub.url, "gpt-test", Some(&turn.chatgpt));
    let (result, _) = run_with_helpers(&model, &turn, &held).await;
    result.unwrap();
    let sent: Vec<Value> = lock(&stub.raw)
        .iter()
        .map(|body| serde_json::from_slice(body).unwrap())
        .collect();
    assert_eq!(sent.len(), count);
    sent
}

/// While a helper runs, and when it finishes, every request of the turn
/// still begins with the whole of the one before: a pending call's receipt
/// is never rewritten, a report arrives as a new item at the end, and the
/// line that says which jobs run is not re-sent at the end of each request.
/// Two helpers overlap; each report reaches the model exactly once.
#[tokio::test]
async fn rig_pin_chatgpt_requests_keep_the_prefix_while_helpers_run_and_finish() {
    let sent = chatgpt_requests_with_helpers().await;
    assert_each_begins_with_the_one_before(&sent);
    let last = sent.last().unwrap()["input"].as_array().unwrap();
    for task in ["alpha", "beta"] {
        let reports = last
            .iter()
            .filter(|item| item.to_string().contains(&format!("Report on {task}")))
            .count();
        assert_eq!(reports, 1, "{task}'s report once");
    }
    let lines = last
        .iter()
        .filter(|item| item.to_string().contains("active managed jobs"))
        .count();
    assert_eq!(lines, 2, "both running, then beta alone");
}

/// Over the WebSocket, a turn with helpers running goes on continuing the
/// response before: every request after the first names it and sends only
/// what came after it, from the round that starts two helpers, through each
/// report landing, to the answer. The jobs line is new input the round it
/// changes, never a line the next request leaves out.
#[tokio::test]
async fn rig_pin_chatgpt_over_the_socket_continues_while_helpers_run() {
    let rounds = helper_rounds();
    let count = rounds.len();
    let ws = WsStub::serve(
        rounds
            .iter()
            .enumerate()
            .map(|(index, items)| Reply::Events(reply(&format!("resp_{index}"), items, 0)))
            .collect(),
    )
    .await;
    let http = Stub::serve(Vec::new()).await;
    let scratch = tempfile::tempdir().unwrap();
    let held = Held::new();
    let mut turn = socket_turn(&ws.url, scratch.path());
    *turn.history.lock().await = vec![Message::user("Check alpha and beta.")];
    turn.delegate = Some(Arc::new(held.clone()));
    let model =
        crate::providers::chatgpt::unsigned_model(&http.url, "gpt-test", Some(&turn.chatgpt));
    let (result, _) = run_with_helpers(&model, &turn, &held).await;
    result.unwrap();

    let sent = ws.messages();
    assert_eq!(sent.len(), count, "{sent:?}");
    assert!(lock(&http.raw).is_empty(), "nothing went over HTTP");
    assert!(sent[0].get("previous_response_id").is_none());
    for (index, message) in sent.iter().enumerate().skip(1) {
        assert_eq!(
            message["previous_response_id"],
            format!("resp_{}", index - 1),
            "request {index} continues the one before: {message}"
        );
        let new = message["input"].as_array().unwrap();
        assert!(
            new.iter().all(|item| item["type"] != "reasoning"),
            "request {index} sends only what came after the response: {new:?}"
        );
    }
    assert_eq!(turn.chatgpt.socket.sent(), Some("websocket incremental"));
    let said = |text: &str| {
        sent.iter()
            .flat_map(|message| message["input"].as_array().unwrap())
            .filter(|item| item.to_string().contains(text))
            .count()
    };
    assert_eq!(said("Report on alpha"), 1);
    assert_eq!(said("Report on beta"), 1);
    // Both running, then beta alone after alpha's report: said twice.
    assert_eq!(said("active managed jobs"), 2);
}
