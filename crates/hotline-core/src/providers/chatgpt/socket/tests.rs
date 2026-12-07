//! A stub of the ChatGPT backend's WebSocket, and the socket's own rules.
//! The turn-level tests are pins in `driver/rig/tests/pins.rs`.

use super::*;
use serde_json::json;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// What the stub does with the next message it is sent.
pub(crate) enum Reply {
    /// Sends these events.
    Events(Vec<Value>),
    /// Closes the connection without a word.
    Close,
    /// Sends these events, then closes.
    EventsThenClose(Vec<Value>),
}

/// A WebSocket server that records every handshake's headers and every
/// message it is sent, and answers each message with the next reply.
pub(crate) struct WsStub {
    pub(crate) url: String,
    pub(crate) handshakes: Arc<Mutex<Vec<http::HeaderMap>>>,
    pub(crate) messages: Arc<Mutex<Vec<Value>>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for WsStub {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn lock<T>(held: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

impl WsStub {
    pub(crate) async fn serve(replies: Vec<Reply>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/responses", listener.local_addr().unwrap());
        let handshakes = Arc::new(Mutex::new(Vec::new()));
        let messages = Arc::new(Mutex::new(Vec::new()));
        let replies = Arc::new(Mutex::new(std::collections::VecDeque::from(replies)));
        let (seen, heard) = (handshakes.clone(), messages.clone());
        let server = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let (seen, heard, replies) = (seen.clone(), heard.clone(), replies.clone());
                tokio::spawn(async move {
                    #[expect(
                        clippy::result_large_err,
                        reason = "tungstenite's handshake callback returns its response"
                    )]
                    let record = |request: &Request, response: Response| {
                        lock(&seen).push(request.headers().clone());
                        Ok(response)
                    };
                    let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(tcp, record).await
                    else {
                        return;
                    };
                    while let Some(Ok(message)) = socket.next().await {
                        let Message::Text(text) = message else {
                            continue;
                        };
                        lock(&heard).push(serde_json::from_str(&text).unwrap());
                        let reply = lock(&replies)
                            .pop_front()
                            .unwrap_or_else(|| panic!("an unscripted message: {text}"));
                        let (events, close) = match reply {
                            Reply::Events(events) => (events, false),
                            Reply::Close => (Vec::new(), true),
                            Reply::EventsThenClose(events) => (events, true),
                        };
                        for event in events {
                            if socket
                                .send(Message::Text(event.to_string().into()))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                        if close {
                            let _ = socket.close(None).await;
                            return;
                        }
                    }
                });
            }
        });
        Self {
            url,
            handshakes,
            messages,
            server,
        }
    }

    pub(crate) fn messages(&self) -> Vec<Value> {
        lock(&self.messages).clone()
    }

    pub(crate) fn handshakes(&self) -> Vec<http::HeaderMap> {
        lock(&self.handshakes).clone()
    }
}

/// A Responses reply over the socket: `response.created`, an
/// `output_item.done` for each of `items`, `response.completed` with the
/// usage, as the backend streams one.
pub(crate) fn reply(id: &str, items: &[Value], cached: u64) -> Vec<Value> {
    let response = |status: &str, output: Value| {
        json!({"id": id, "object": "response", "created_at": 1, "status": status,
            "model": "gpt-test", "output": output,
            "usage": {"input_tokens": 1000, "input_tokens_details": {"cached_tokens": cached},
                "output_tokens": 5, "total_tokens": 1005}})
    };
    let mut events = vec![json!({"type": "response.created", "sequence_number": 0,
        "response": response("in_progress", json!([]))})];
    for (index, item) in items.iter().enumerate() {
        events.push(json!({"type": "response.output_item.done",
            "sequence_number": index + 1, "output_index": index, "item": item}));
    }
    events.push(
        json!({"type": "response.completed", "sequence_number": items.len() + 1,
        "response": response("completed", json!(items))}),
    );
    events
}

/// A dead address: nothing listens there.
pub(crate) async fn nowhere() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/responses", listener.local_addr().unwrap());
    drop(listener);
    url
}

fn body(input: &[Value]) -> Map<String, Value> {
    json!({"model": "gpt-test", "tools": [{"type": "function", "name": "note"}],
        "prompt_cache_key": "conv", "stream": true, "store": false, "input": input})
    .as_object()
    .unwrap()
    .clone()
}

fn user(text: &str) -> Value {
    json!({"type": "message", "id": format!("msg_{text}"), "role": "user",
        "content": [{"type": "input_text", "text": text}]})
}

fn last(input: &[Value], output: Vec<Value>) -> Last {
    let planned = plan(&body(input), None, None);
    Last {
        compared: planned.compared,
        input: planned.input,
        response_id: "resp_1".into(),
        output,
    }
}

fn sent(planned: &Planned) -> Value {
    serde_json::from_str(&planned.message).unwrap()
}

/// A request that begins with the last one's input and its response's
/// items sends only what came after, naming the response; Rig's copy of an
/// item the response put out may differ in its bookkeeping and still count.
#[test]
fn a_continuation_sends_only_the_new_items() {
    let made = vec![
        json!({"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "e1",
            "status": "completed"}),
        json!({"type": "function_call", "id": "fc_1", "call_id": "c1", "name": "note",
            "arguments": "{\"text\": \"hi\"}", "status": "completed"}),
        json!({"type": "message", "id": "msg_1", "role": "assistant", "status": "completed",
            "content": [{"type": "output_text", "text": "Hi.", "annotations": [], "logprobs": []}]}),
    ];
    let earlier = last(&[user("a")], made);
    let rig_wrote = vec![
        user("a"),
        json!({"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "e1"}),
        json!({"type": "function_call", "id": "fc_1", "call_id": "c1", "name": "note",
            "arguments": "{\"text\":\"hi\"}"}),
        json!({"type": "message", "id": "msg_1", "role": "assistant",
            "content": [{"type": "output_text", "text": "Hi."}]}),
        json!({"type": "function_call_output", "call_id": "c1", "output": "noted"}),
    ];
    let planned = plan(&body(&rig_wrote), Some(&earlier), Some("ts-1"));
    assert!(planned.incremental);
    let message = sent(&planned);
    assert_eq!(message["type"], "response.create");
    assert_eq!(message["previous_response_id"], "resp_1");
    assert_eq!(message["input"], json!([rig_wrote[4]]));
    assert_eq!(message["client_metadata"]["x-codex-turn-state"], "ts-1");
    assert_eq!(message["tools"], body(&[])["tools"]);
    assert_eq!(
        planned.input.len(),
        5,
        "the whole input is kept for the next"
    );
    // The routing fields come before the input, as the request has them.
    let keys: Vec<&str> = message
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys[..2], ["type", "model"]);
}

/// Anything else goes in full: other tools, an input that does not begin
/// with the last one, an item that is not what the response made, a
/// shorter input, and no response to continue.
#[test]
fn anything_else_goes_in_full() {
    let made = vec![
        json!({"type": "function_call", "call_id": "c1", "name": "note",
        "arguments": "{}"}),
    ];
    let earlier = last(&[user("a")], made.clone());
    let next = [user("a"), made[0].clone(), user("b")];
    assert!(plan(&body(&next), Some(&earlier), None).incremental);

    let mut other_tools = body(&next);
    other_tools.insert("tools".into(), json!([]));
    let changed_metadata = {
        let mut body = body(&next);
        body.insert("client_metadata".into(), json!({"x": "y"}));
        body
    };
    let cases = [
        ("other tools", other_tools),
        (
            "another start",
            body(&[user("z"), made[0].clone(), user("b")]),
        ),
        (
            "another item",
            body(&[
                user("a"),
                json!({"type": "function_call", "call_id": "c2",
                "name": "note", "arguments": "{}"}),
                user("b"),
            ]),
        ),
        ("shorter", body(&[user("a")])),
    ];
    for (case, request) in cases {
        let planned = plan(&request, Some(&earlier), None);
        assert!(!planned.incremental, "{case}");
        let message = sent(&planned);
        assert!(message.get("previous_response_id").is_none(), "{case}");
        assert_eq!(message["input"], request["input"], "{case}");
    }
    assert!(!plan(&body(&next), None, None).incremental);
    assert!(
        plan(&changed_metadata, Some(&earlier), None).incremental,
        "client_metadata is the request's own"
    );
    let mut nameless = last(&[user("a")], made);
    nameless.response_id.clear();
    assert!(!plan(&body(&next), Some(&nameless), None).incremental);
}

/// A lost continuation or a full connection is sent again in full on a new
/// connection; so is a bare invalid request to a continuation. Every other
/// error is left to HTTP, which answers with its status.
#[test]
fn the_first_event_decides_what_happens_to_the_request() {
    let error = |error: Value| json!({"type": "error", "status": 400, "error": error}).to_string();
    let not_found = error(json!({"type": "invalid_request_error",
        "code": "previous_response_not_found", "message": "Previous response not found."}));
    assert!(matches!(first_event(&not_found, true), First::Again));
    let limit = error(json!({"code": "websocket_connection_limit_reached"}));
    assert!(matches!(first_event(&limit, false), First::Again));
    let bare = error(json!({"type": "invalid_request_error", "message": "Invalid request."}));
    assert!(matches!(first_event(&bare, true), First::Again));
    assert!(matches!(first_event(&bare, false), First::Http));
    let usage = error(json!({"type": "usage_limit_reached", "code": "usage_limit_reached"}));
    assert!(matches!(first_event(&usage, true), First::Http));
    let failed = json!({"type": "response.failed", "response": {"error":
        {"code": "previous_response_not_found"}}})
    .to_string();
    assert!(matches!(first_event(&failed, true), First::Again));
    let created = json!({"type": "response.created", "response": {"id": "r"}}).to_string();
    assert!(matches!(first_event(&created, true), First::Go));
}

#[test]
fn the_websocket_url_is_the_requests_own() {
    let url = |uri: &str| websocket_url(&uri.parse().unwrap());
    assert_eq!(
        url("https://chatgpt.com/backend-api/codex/responses").as_deref(),
        Some("wss://chatgpt.com/backend-api/codex/responses")
    );
    assert_eq!(
        url("http://127.0.0.1:9/responses").as_deref(),
        Some("ws://127.0.0.1:9/responses")
    );
}

/// The handshake carries the HTTP route's headers, the beta, and none of a
/// body's or the turn's: the routing token goes in the message.
#[test]
fn the_handshake_carries_the_routes_headers_and_the_beta() {
    let mut headers = http::HeaderMap::new();
    for (name, value) in [
        ("authorization", "Bearer token"),
        ("chatgpt-account-id", "acct"),
        ("session-id", "conv"),
        ("originator", "rig"),
        ("content-type", "application/json"),
        ("x-codex-turn-state", "ts"),
    ] {
        headers.insert(name, value.parse().unwrap());
    }
    let kept = handshake_headers(&headers);
    assert_eq!(kept["openai-beta"], BETA);
    assert_eq!(kept["session-id"], "conv");
    assert_eq!(kept["authorization"], "Bearer token");
    assert_eq!(kept["chatgpt-account-id"], "acct");
    assert!(kept.get("content-type").is_none());
    assert!(kept.get("x-codex-turn-state").is_none());
    let mut refreshed = kept.clone();
    refreshed.insert("authorization", "Bearer new".parse().unwrap());
    assert_ne!(connection_key("u", &kept), connection_key("u", &refreshed));
}

#[test]
fn the_switch_turns_the_websocket_off() {
    for off in ["http", "HTTP", " sse "] {
        assert!(!websocket_on(Some(off)), "{off}");
    }
    for on in [None, Some("websocket"), Some(""), Some("ws")] {
        assert!(websocket_on(on), "{on:?}");
    }
}

/// A message over a frame's size arrives whole, sent in frames.
#[tokio::test]
async fn a_large_message_arrives_whole() {
    let stub = WsStub::serve(vec![Reply::Events(reply("resp_1", &[], 0))]).await;
    let socket = Arc::new(Socket::at(&stub.url));
    let big = "x".repeat(FRAGMENT * 2 + 10);
    let request = http::Request::post("http://127.0.0.1:9/responses")
        .body(Bytes::from(Value::Object(body(&[user(&big)])).to_string()))
        .unwrap();
    let response = socket
        .stream(&request, &Arc::new(OnceLock::new()))
        .await
        .expect("streamed");
    let events = read_all(response).await;
    assert!(events.contains("response.completed"), "{events}");
    let messages = stub.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["input"][0]["content"][0]["text"], big);
}

async fn read_all(response: StreamingResponse) -> String {
    let mut body = response.into_body();
    let mut events = String::new();
    while let Some(chunk) = body.next().await {
        events.push_str(std::str::from_utf8(&chunk.unwrap()).unwrap());
    }
    events
}

/// A reply dropped before it ended (a line steered in, a stop) takes its
/// connection with it: the next request opens another and goes in full.
#[tokio::test]
async fn a_reply_dropped_part_way_takes_its_connection_with_it() {
    let stub = WsStub::serve(vec![
        Reply::Events(reply("resp_1", &[], 0)),
        Reply::Events(reply("resp_2", &[], 0)),
    ])
    .await;
    let socket = Arc::new(Socket::at(&stub.url));
    let request = |input: &[Value]| {
        http::Request::post("http://127.0.0.1:9/responses")
            .body(Bytes::from(Value::Object(body(input)).to_string()))
            .unwrap()
    };
    let state = Arc::new(OnceLock::new());
    let response = socket.stream(&request(&[user("a")]), &state).await.unwrap();
    let mut events = response.into_body();
    events.next().await.unwrap().unwrap();
    drop(events);
    let response = socket
        .stream(&request(&[user("a"), user("b")]), &state)
        .await
        .unwrap();
    assert!(read_all(response).await.contains("resp_2"));
    let messages = stub.messages();
    assert!(messages[1].get("previous_response_id").is_none());
    assert_eq!(stub.handshakes().len(), 2);
}
