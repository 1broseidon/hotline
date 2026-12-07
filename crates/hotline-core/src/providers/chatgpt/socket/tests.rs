//! A stub of the ChatGPT backend's WebSocket, and the socket's own rules.
//! The turn-level tests are pins in `driver/rig/tests/pins.rs`.

use super::*;
use serde_json::json;
use std::sync::atomic::AtomicUsize;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// What the stub does with the next message it is sent.
pub(crate) enum Reply {
    /// Sends these events.
    Events(Vec<Value>),
    /// Closes the connection without a word.
    Close,
    /// Sends these events, then closes.
    EventsThenClose(Vec<Value>),
    /// Sends nothing at all, and keeps the connection open.
    Silence,
    /// Sends these events, then a keepalive every 50 ms until the
    /// connection closes: chatter that is never progress.
    EventsThenChatter(Vec<Value>),
    /// Sends these events, then after a moment this one, which nobody
    /// asked for.
    EventsThenUnasked(Vec<Value>, Value),
    /// Sends these events, then goes dead without a word: it reads nothing
    /// more, answers no ping, and never closes.
    EventsThenDead(Vec<Value>),
    /// Sends these events, then this one every 50 ms until the connection
    /// closes.
    EventsThenNoise(Vec<Value>, Value),
    /// Sends these events; answers the next ping with a pong of another
    /// payload, then goes dead.
    EventsThenWrongPong(Vec<Value>),
}

/// A WebSocket server that records every handshake's headers and every
/// message it is sent, and answers each message with the next reply.
pub(crate) struct WsStub {
    pub(crate) url: String,
    pub(crate) handshakes: Arc<Mutex<Vec<http::HeaderMap>>>,
    pub(crate) messages: Arc<Mutex<Vec<Value>>>,
    /// How many of its connections the client closed or let go.
    pub(crate) closed: Arc<AtomicUsize>,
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
        let closed = Arc::new(AtomicUsize::new(0));
        let (seen, heard, ended) = (handshakes.clone(), messages.clone(), closed.clone());
        let server = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let (seen, heard, replies) = (seen.clone(), heard.clone(), replies.clone());
                let ended = ended.clone();
                tokio::spawn(async move {
                    #[expect(
                        clippy::result_large_err,
                        reason = "tungstenite's handshake callback returns its response"
                    )]
                    let record = |request: &Request, response: Response| {
                        lock(&seen).push(request.headers().clone());
                        Ok(response)
                    };
                    let Ok(socket) = tokio_tungstenite::accept_hdr_async(tcp, record).await else {
                        return;
                    };
                    serve_one(socket, heard, replies).await;
                    ended.fetch_add(1, Ordering::SeqCst);
                });
            }
        });
        Self {
            url,
            handshakes,
            messages,
            closed,
            server,
        }
    }

    pub(crate) fn messages(&self) -> Vec<Value> {
        lock(&self.messages).clone()
    }

    pub(crate) fn closed(&self) -> usize {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn handshakes(&self) -> Vec<http::HeaderMap> {
        lock(&self.handshakes).clone()
    }
}

type Served = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

/// One connection of the stub, until the client lets it go or the script
/// closes it.
async fn serve_one(
    mut socket: Served,
    heard: Arc<Mutex<Vec<Value>>>,
    replies: Arc<Mutex<std::collections::VecDeque<Reply>>>,
) {
    let mut chatter: Option<(tokio::time::Interval, Value)> = None;
    let mut wrong_pong = false;
    loop {
        let message = tokio::select! {
            message = socket.next() => message,
            noise = async {
                let (every, noise) = chatter.as_mut().unwrap();
                every.tick().await;
                noise.to_string()
            }, if chatter.is_some() => {
                if socket.send(Message::Text(noise.into())).await.is_err() {
                    return;
                }
                continue;
            }
        };
        let Some(Ok(message)) = message else {
            return;
        };
        if wrong_pong && matches!(message, Message::Ping(_)) {
            // Takes the place of the pong tungstenite would have sent.
            let _ = socket
                .send(Message::Pong(Bytes::from_static(b"another")))
                .await;
            std::future::pending::<()>().await;
        }
        let Message::Text(text) = message else {
            continue;
        };
        lock(&heard).push(serde_json::from_str(&text).unwrap());
        let reply = lock(&replies)
            .pop_front()
            .unwrap_or_else(|| panic!("an unscripted message: {text}"));
        let mut dead = false;
        let (events, close, unasked) = match reply {
            Reply::Events(events) => (events, false, None),
            Reply::Close => (Vec::new(), true, None),
            Reply::EventsThenClose(events) => (events, true, None),
            Reply::Silence => (Vec::new(), false, None),
            Reply::EventsThenChatter(events) => {
                let every = tokio::time::interval(Duration::from_millis(50));
                chatter = Some((every, json!({"type": "keepalive"})));
                (events, false, None)
            }
            Reply::EventsThenNoise(events, noise) => {
                chatter = Some((tokio::time::interval(Duration::from_millis(50)), noise));
                (events, false, None)
            }
            Reply::EventsThenWrongPong(events) => {
                wrong_pong = true;
                (events, false, None)
            }
            Reply::EventsThenUnasked(events, unasked) => (events, false, Some(unasked)),
            Reply::EventsThenDead(events) => {
                dead = true;
                (events, false, None)
            }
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
        if let Some(unasked) = unasked {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if socket
                .send(Message::Text(unasked.to_string().into()))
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
        if dead {
            // Held open and never read again, until the client lets go.
            std::future::pending::<()>().await;
        }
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
/// error is the server's refusal, passed on and never sent again.
#[test]
fn the_first_event_decides_what_happens_to_the_request() {
    let error = |error: Value| json!({"type": "error", "status": 400, "error": error});
    let not_found = error(json!({"type": "invalid_request_error",
        "code": "previous_response_not_found", "message": "Previous response not found."}));
    assert!(matches!(first_event(&not_found, true), First::Again));
    let limit = error(json!({"code": "websocket_connection_limit_reached"}));
    assert!(matches!(first_event(&limit, false), First::Again));
    let bare = error(json!({"type": "invalid_request_error", "message": "Invalid request."}));
    assert!(matches!(first_event(&bare, true), First::Again));
    assert!(matches!(first_event(&bare, false), First::Refused(_)));
    let usage = error(json!({"type": "usage_limit_reached", "code": "usage_limit_reached"}));
    assert!(matches!(first_event(&usage, true), First::Refused(_)));
    let failed = json!({"type": "response.failed", "response": {"error":
        {"code": "previous_response_not_found"}}});
    assert!(matches!(first_event(&failed, true), First::Again));
    let created = json!({"type": "response.created", "response": {"id": "r"}});
    assert!(matches!(first_event(&created, true), First::Go));
    // A refused sign-in stands, whatever else the error says.
    let unsigned = json!({"type": "error", "status": 401,
        "error": {"type": "invalid_request_error", "message": "Missing bearer."}});
    assert!(matches!(first_event(&unsigned, true), First::Refused(_)));
    let forbidden = json!({"type": "error", "status": 403,
        "error": {"code": "previous_response_not_found"}});
    assert!(matches!(first_event(&forbidden, true), First::Refused(_)));
    let limited = json!({"type": "error", "status": 429,
        "error": {"type": "invalid_request_error", "message": "Slow down."}});
    assert!(matches!(first_event(&limited, true), First::Refused(_)));
}

/// A refusal that names its status reaches Rig as an HTTP reply with that
/// status, as the HTTP route gives it, so the turn reads a refused sign-in
/// or a limit exactly as it would there; one with no status is the stream's
/// one event. Neither carries more of the error than its code, type and
/// message.
#[tokio::test]
async fn a_refusal_is_passed_on_as_the_http_route_gives_it() {
    let usage = json!({"type": "error", "status": 429, "headers": {"x-codex-turn-state": "route-secret"},
        "error": {"type": "usage_limit_reached", "code": "usage_limit_reached",
            "message": "The usage limit has been reached.", "plan_type": "plus",
            "echo": "route-secret"}});
    let First::Refused(response) = first_event(&usage, false) else {
        panic!("refused");
    };
    assert_eq!(response.status(), 429);
    let body: Value = serde_json::from_str(&read_all(response).await).unwrap();
    assert_eq!(
        body,
        json!({"error": {"code": "usage_limit_reached", "type": "usage_limit_reached",
            "message": "The usage limit has been reached."}})
    );
    let failed = json!({"type": "response.failed", "response": {"id": "resp_1",
        "instructions": "route-secret", "error": {"code": "server_error", "message": "Boom.",
            "param": "route-secret"}}});
    let First::Refused(response) = first_event(&failed, false) else {
        panic!("refused");
    };
    assert_eq!(response.status(), 200);
    let events = read_all(response).await;
    assert!(events.starts_with("event: response.failed\n"), "{events}");
    assert!(events.contains("\"code\":\"server_error\""), "{events}");
    assert!(!events.contains("route-secret"), "{events}");
}

/// A signed request connects to `wss://chatgpt.com` alone. In the clear,
/// only to this computer, and only for a test or a fixture.
#[test]
fn the_websocket_url_is_chatgpts_own_or_a_local_stub() {
    let url = |uri: &str, origins| websocket_url(&uri.parse().unwrap(), origins);
    let chatgpt = "https://chatgpt.com/backend-api/codex/responses";
    for origins in [Origins::ChatGpt, Origins::Loopback] {
        assert_eq!(
            url(chatgpt, origins).as_deref(),
            Some("wss://chatgpt.com/backend-api/codex/responses")
        );
    }
    for refused in [
        "http://chatgpt.com/backend-api/codex/responses",
        "https://chatgpt.com:8443/backend-api/codex/responses",
        "https://chatgpt.com.example/backend-api/codex/responses",
        "https://user:pass@chatgpt.com/backend-api/codex/responses",
        "https://example.com/backend-api/codex/responses",
        "http://127.0.0.1:9/responses",
    ] {
        assert_eq!(url(refused, Origins::ChatGpt), None, "{refused}");
    }
    assert_eq!(
        url("http://127.0.0.1:9/responses", Origins::Loopback).as_deref(),
        Some("ws://127.0.0.1:9/responses")
    );
    assert_eq!(
        url("http://[::1]:9/responses", Origins::Loopback).as_deref(),
        Some("ws://[::1]:9/responses")
    );
    assert_eq!(url("http://example.com/responses", Origins::Loopback), None);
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

fn request(input: &[Value]) -> http::Request<Bytes> {
    http::Request::post("http://127.0.0.1:9/responses")
        .body(Bytes::from(Value::Object(body(input)).to_string()))
        .unwrap()
}

/// `request` given to `socket` as the transport gives it, signed by no login.
async fn send(
    socket: &Arc<Socket>,
    request: http::Request<Bytes>,
    state: &Arc<OnceLock<String>>,
) -> Sent {
    let outgoing = crate::providers::outgoing::Outgoing::mended(std::convert::identity).unwrap();
    let signer = Signer::new(&outgoing, request, &Arc::default());
    let request = signer.sign().await.unwrap();
    socket
        .stream(&signer, request, state, Origins::Loopback, false)
        .await
}

fn streamed(sent: Sent) -> StreamingResponse {
    match sent {
        Sent::Streamed(response) => response,
        Sent::Http => panic!("it went to HTTP"),
        Sent::Failed(error) => panic!("it failed: {error}"),
    }
}

/// Waits up to two seconds for `done`.
async fn soon(done: impl Fn() -> bool) -> bool {
    for _ in 0..200 {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    done()
}

/// A message over a frame's size arrives whole, sent in frames.
#[tokio::test]
async fn a_large_message_arrives_whole() {
    let stub = WsStub::serve(vec![Reply::Events(reply("resp_1", &[], 0))]).await;
    let socket = Arc::new(Socket::at(&stub.url));
    let big = "x".repeat(FRAGMENT * 2 + 10);
    let response =
        streamed(send(&socket, request(&[user(&big)]), &Arc::new(OnceLock::new())).await);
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
/// connection with it, and the connection's task: the next request opens
/// another and goes in full.
#[tokio::test]
async fn a_reply_dropped_part_way_takes_its_connection_with_it() {
    let stub = WsStub::serve(vec![
        Reply::Events(reply("resp_1", &[], 0)),
        Reply::Events(reply("resp_2", &[], 0)),
    ])
    .await;
    let socket = Arc::new(Socket::at(&stub.url));
    let state = Arc::new(OnceLock::new());
    let response = streamed(send(&socket, request(&[user("a")]), &state).await);
    let mut events = response.into_body();
    events.next().await.unwrap().unwrap();
    drop(events);
    assert!(soon(|| socket.pumps() == 0).await, "the task stopped");
    let response = streamed(send(&socket, request(&[user("a"), user("b")]), &state).await);
    assert!(read_all(response).await.contains("resp_2"));
    let messages = stub.messages();
    assert!(messages[1].get("previous_response_id").is_none());
    assert_eq!(stub.handshakes().len(), 2);
}

/// A request that went out and heard nothing back is not sent again, over
/// the socket or over HTTP: it fails as delivery unknown, and the turn says
/// so.
#[tokio::test]
async fn a_request_that_went_out_unanswered_is_not_sent_again() {
    let stub = WsStub::serve(vec![Reply::Close]).await;
    let socket = Arc::new(Socket::at(&stub.url));
    let sent = send(&socket, request(&[user("a")]), &Arc::new(OnceLock::new())).await;
    let Sent::Failed(error) = sent else {
        panic!("it should fail, not go elsewhere");
    };
    assert!(
        error
            .to_string()
            .contains(crate::driver::failure::DELIVERY_UNKNOWN)
    );
    assert_eq!(stub.messages().len(), 1);
}

/// A connection that will not open sent nothing: HTTP takes the request.
#[tokio::test]
async fn a_connection_that_will_not_open_leaves_the_request_to_http() {
    let socket = Arc::new(Socket::at(nowhere().await));
    let sent = send(&socket, request(&[user("a")]), &Arc::new(OnceLock::new())).await;
    assert!(matches!(sent, Sent::Http));
}

/// Chatter is not progress: keepalives and the backend's bookkeeping do not
/// hold a reply open past its deadline. One that made no progress after it
/// began ends short; one that never began is delivery unknown.
#[tokio::test]
async fn chatter_does_not_hold_a_reply_open() {
    let mut began = reply("resp_1", &[], 0);
    began.truncate(1);
    let stub = WsStub::serve(vec![
        Reply::EventsThenChatter(began),
        Reply::EventsThenChatter(vec![json!({"type": "codex.rate_limits"})]),
    ])
    .await;
    let socket = Arc::new(Socket::at(&stub.url).with_progress(Duration::from_millis(400)));
    let state = Arc::new(OnceLock::new());
    let response = streamed(send(&socket, request(&[user("a")]), &state).await);
    let events = tokio::time::timeout(Duration::from_secs(5), read_all(response))
        .await
        .expect("the reply ended");
    assert!(events.contains("response.created"), "{events}");
    assert!(!events.contains("response.completed"), "{events}");
    let sent = tokio::time::timeout(
        Duration::from_secs(5),
        send(&socket, request(&[user("b")]), &state),
    )
    .await
    .expect("the wait ended");
    let Sent::Failed(error) = sent else {
        panic!("it should fail as delivery unknown");
    };
    assert!(
        error
            .to_string()
            .contains(crate::driver::failure::DELIVERY_UNKNOWN)
    );
}

/// Between replies nobody asked for anything: a connection that sends
/// something then is closed at once, its task with it, and the next request
/// opens another.
#[tokio::test]
async fn a_connection_that_talks_between_replies_is_retired() {
    let stub = WsStub::serve(vec![
        Reply::EventsThenUnasked(
            reply("resp_1", &[], 0),
            json!({"type": "codex.rate_limits"}),
        ),
        Reply::Events(reply("resp_2", &[], 0)),
    ])
    .await;
    let socket = Arc::new(Socket::at(&stub.url));
    let state = Arc::new(OnceLock::new());
    read_all(streamed(send(&socket, request(&[user("a")]), &state).await)).await;
    assert!(
        soon(|| stub.closed() == 1).await,
        "the connection was closed"
    );
    assert_eq!(socket.pumps(), 0);
    let response = streamed(send(&socket, request(&[user("a"), user("b")]), &state).await);
    assert!(read_all(response).await.contains("resp_2"));
    assert_eq!(stub.handshakes().len(), 2);
}

/// A server that completes the handshake and then reads nothing: whatever
/// is written to it stalls once the buffers between are full.
async fn deaf() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpSocket::new_v4().unwrap();
    listener.set_recv_buffer_size(4096).unwrap();
    listener.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = listener.listen(8).unwrap();
    let url = format!("ws://{}/responses", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((tcp, _)) = listener.accept().await {
            if let Ok(socket) = tokio_tungstenite::accept_async(tcp).await {
                held.push(socket);
            }
        }
    });
    (url, server)
}

/// A write the server does not take stops the moment the turn lets the
/// request go: the connection's task does not outlive it, stuck in a write.
#[tokio::test]
async fn a_stalled_write_stops_when_the_request_is_let_go() {
    let (url, server) = deaf().await;
    let socket = Arc::new(Socket::at(&url));
    let big = "x".repeat(32 * 1024 * 1024);
    let sending = tokio::spawn({
        let socket = socket.clone();
        async move { send(&socket, request(&[user(&big)]), &Arc::new(OnceLock::new())).await }
    });
    assert!(soon(|| socket.pumps() == 1).await, "the connection opened");
    // Long enough for the write to fill every buffer and stall.
    tokio::time::sleep(Duration::from_millis(300)).await;
    sending.abort();
    assert!(soon(|| socket.pumps() == 0).await, "the task stopped");
    server.abort();
}

/// A message larger than the connection takes closes it: nothing that size
/// is held.
#[tokio::test]
async fn a_message_over_the_limit_closes_the_connection() {
    let huge = json!({"type": "response.created", "padding": "x".repeat(MAX_MESSAGE + 1)});
    let stub = WsStub::serve(vec![Reply::Events(vec![huge])]).await;
    let socket = Arc::new(Socket::at(&stub.url));
    let sent = send(&socket, request(&[user("a")]), &Arc::new(OnceLock::new())).await;
    let Sent::Failed(error) = sent else {
        panic!("a message over the limit fails the request");
    };
    assert!(
        error
            .to_string()
            .contains(crate::driver::failure::REPLY_TOO_LARGE),
        "too large, not delivery unknown: {error}"
    );
    assert_eq!(stub.messages().len(), 1);
    assert!(soon(|| socket.pumps() == 0).await);
}

/// What a response puts out past [`KEPT_OUTPUT`] is not kept: the next
/// request goes in full rather than continue from it.
#[test]
fn a_large_output_is_not_kept_for_a_continuation() {
    let (out, _) = mpsc::unbounded_channel();
    let (_, inbox) = mpsc::channel(1);
    let conn = Conn {
        out,
        inbox,
        busy: Arc::default(),
        too_large: Arc::default(),
        key: 0,
        opened: Instant::now(),
        idle_since: Instant::now(),
        last: None,
        _stop: CancellationToken::new().drop_guard(),
    };
    let planned = plan(&body(&[user("a")]), None, None);
    let mut live = Live::new(
        Arc::new(Socket::default()),
        conn,
        planned,
        &Arc::new(OnceLock::new()),
        None,
    );
    live.keep(json!({"type": "message"}), 10);
    assert_eq!(live.output.len(), 1);
    live.keep(json!({"type": "message"}), KEPT_OUTPUT);
    assert_eq!(live.output.len(), 0);
    assert_eq!(live.kept, None);
    live.keep(json!({"type": "message"}), 1);
    assert_eq!(live.output.len(), 0, "once dropped, nothing more is kept");
}

/// The error a reply ends with is passed on as its code, type and message,
/// never what else the server put beside them.
#[tokio::test]
async fn an_error_part_way_keeps_only_its_code_type_and_message() {
    let mut began = reply("resp_1", &[], 0);
    began.truncate(1);
    began.push(
        json!({"type": "error", "headers": {"authorization": "Bearer route-secret"},
        "error": {"code": "server_error", "type": "server_error", "message": "Try again.",
            "routing": "route-secret"}}),
    );
    let stub = WsStub::serve(vec![Reply::Events(began)]).await;
    let socket = Arc::new(Socket::at(&stub.url));
    let events = read_all(streamed(
        send(&socket, request(&[user("a")]), &Arc::new(OnceLock::new())).await,
    ))
    .await;
    assert!(
        events.contains(r#"data: {"type":"error","error":{"code":"server_error","type":"server_error","message":"Try again."}}"#),
        "{events}"
    );
    assert!(!events.contains("route-secret"), "{events}");
}

/// Nothing below `info` is ever logged, whatever logger a build installs:
/// tungstenite traces a handshake whole, its bearer in it, and its frames.
/// With a logger taking everything, a handshake and a message carrying a
/// marker leave no trace of it.
#[tokio::test]
async fn a_bearer_never_reaches_a_logger_at_any_verbosity() {
    struct Capture(Mutex<Vec<String>>);
    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            lock(&self.0).push(format!("{} {}", record.target(), record.args()));
        }
        fn flush(&self) {}
    }
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    // A logger may already be set by another test in this process: the
    // records it would get come to this one only when this one is set.
    let installed = log::set_logger(&CAPTURE).is_ok();
    log::set_max_level(log::LevelFilter::Trace);
    const MARKER: &str = "hotline-marker-bearer-6c1f";
    let stub = WsStub::serve(vec![Reply::Events(reply("resp_1", &[], 0))]).await;
    let socket = Arc::new(Socket::at(&stub.url));
    let mut asked = request(&[user(MARKER)]);
    asked.headers_mut().insert(
        http::header::AUTHORIZATION,
        format!("Bearer {MARKER}").parse().unwrap(),
    );
    read_all(streamed(
        send(&socket, asked, &Arc::new(OnceLock::new())).await,
    ))
    .await;
    assert_eq!(
        stub.handshakes()[0]["authorization"],
        format!("Bearer {MARKER}"),
        "the marker went out"
    );
    log::info!(target: "hotline-probe", "the logger hears");
    let captured = lock(&CAPTURE.0).clone();
    if installed {
        assert!(
            captured
                .iter()
                .any(|line| line.contains("the logger hears"))
        );
    }
    assert!(
        captured.iter().all(|line| !line.contains(MARKER)),
        "{captured:?}"
    );
    assert!(log::STATIC_MAX_LEVEL <= log::LevelFilter::Info);
}

/// A held connection that went dead without a word while the turn waited
/// (on helpers, for minutes) is pinged before the next request is written
/// to it. No pong retires it: the request goes once, in full, on a fresh
/// connection, at once rather than after five minutes of silence.
#[tokio::test]
async fn a_connection_dead_after_an_idle_wait_is_replaced_before_the_request() {
    let stub = WsStub::serve(vec![
        Reply::EventsThenDead(reply("resp_1", &[], 0)),
        Reply::Events(reply("resp_2", &[], 0)),
    ])
    .await;
    let socket = Arc::new(Socket::at(&stub.url).with_probe_after(Duration::from_millis(100)));
    let state = Arc::new(OnceLock::new());
    read_all(streamed(send(&socket, request(&[user("a")]), &state).await)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let response = tokio::time::timeout(
        PROBE_WAIT + Duration::from_secs(5),
        send(&socket, request(&[user("a"), user("b")]), &state),
    )
    .await
    .expect("no five-minute wait on the dead connection");
    assert!(read_all(streamed(response)).await.contains("resp_2"));
    let messages = stub.messages();
    assert_eq!(messages.len(), 2, "the request went once: {messages:?}");
    assert!(messages[1].get("previous_response_id").is_none(), "in full");
    assert_eq!(stub.handshakes().len(), 2, "a fresh connection");
    assert!(
        socket.wanted(),
        "a connection lost while idle is no failure"
    );
    assert!(
        soon(|| socket.pumps() == 1).await,
        "the dead one's task stopped"
    );
}

/// A connection that answers the ping is used as it was: the request
/// continues the response before on it.
#[tokio::test]
async fn a_live_connection_after_an_idle_wait_is_used_again() {
    let stub = WsStub::serve(vec![
        Reply::Events(reply("resp_1", &[], 0)),
        Reply::Events(reply("resp_2", &[], 0)),
    ])
    .await;
    let socket = Arc::new(Socket::at(&stub.url).with_probe_after(Duration::from_millis(100)));
    let state = Arc::new(OnceLock::new());
    read_all(streamed(send(&socket, request(&[user("a")]), &state).await)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let response = streamed(send(&socket, request(&[user("a"), user("b")]), &state).await);
    assert!(read_all(response).await.contains("resp_2"));
    let messages = stub.messages();
    assert_eq!(messages[1]["previous_response_id"], "resp_1", "continued");
    assert_eq!(stub.handshakes().len(), 1, "the same connection");
}

/// The queue of what was heard and not yet read is bounded in messages as
/// well as bytes: past the bound the connection stops reading, and nothing
/// is lost.
#[tokio::test]
async fn the_unread_queue_is_bounded_in_messages() {
    let events: Vec<Value> = (0..50)
        .map(|index| json!({"type": "response.output_text.delta", "delta": index.to_string()}))
        .collect();
    let stub = WsStub::serve(vec![Reply::Events(events)]).await;
    let socket = Socket::at(&stub.url).with_limits(4, QUEUED, REPLY_LIMIT, KEPT_OUTPUT);
    let headers = handshake_headers(&http::HeaderMap::new());
    let Ok(mut conn) = socket.open(&stub.url, &headers, 0, None).await else {
        panic!("the connection opened");
    };
    assert!(conn.send(json!({"type": "response.create"}).to_string()));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(conn.inbox.len(), 4, "held at the bound");
    let mut heard = 0;
    while heard < 50 {
        match tokio::time::timeout(Duration::from_secs(5), conn.inbox.recv()).await {
            Ok(Some(Heard::Text(..))) => heard += 1,
            _ => panic!("lost after {heard}"),
        }
    }
}

/// A reply that sends more than one reply may is stopped with an error the
/// turn does not try again, not cut short: part-way, and as its first event.
#[tokio::test]
async fn a_reply_past_its_limit_fails_rather_than_ends_short() {
    let items: Vec<Value> = (0..20).map(|index| socket_item(index, 200)).collect();
    let stub = WsStub::serve(vec![
        Reply::Events(reply("resp_1", &items, 0)),
        Reply::Events(reply("resp_2", &[], 0)),
    ])
    .await;
    let socket =
        Arc::new(Socket::at(&stub.url).with_limits(QUEUED_EVENTS, QUEUED, 2_000, KEPT_OUTPUT));
    let state = Arc::new(OnceLock::new());
    let mut body = streamed(send(&socket, request(&[user("a")]), &state).await).into_body();
    let mut ended = None;
    while let Some(chunk) = body.next().await {
        match chunk {
            Ok(chunk) => assert!(
                !std::str::from_utf8(&chunk)
                    .unwrap()
                    .contains("response.completed")
            ),
            Err(error) => ended = Some(error.to_string()),
        }
    }
    let ended = ended.expect("an error, not a stream cut short");
    assert!(
        ended.contains(crate::driver::failure::REPLY_TOO_LARGE),
        "{ended}"
    );

    let socket =
        Arc::new(Socket::at(&stub.url).with_limits(QUEUED_EVENTS, QUEUED, 10, KEPT_OUTPUT));
    let Sent::Failed(error) = send(&socket, request(&[user("a")]), &state).await else {
        panic!("a first event past the limit fails");
    };
    assert!(
        error
            .to_string()
            .contains(crate::driver::failure::REPLY_TOO_LARGE)
    );
}

fn socket_item(index: usize, size: usize) -> Value {
    json!({"type": "message", "id": format!("msg_{index}"), "role": "assistant",
        "status": "completed", "content": [{"type": "output_text", "text": "x".repeat(size)}]})
}

/// The first event of a reply counts toward what is kept for a
/// continuation as every later one does: a reply whose first event alone
/// passes the bound is not continued.
#[tokio::test]
async fn the_first_event_counts_toward_what_is_kept() {
    let item = socket_item(1, 500);
    let first = vec![
        json!({"type": "response.output_item.done", "output_index": 0, "item": item}),
        json!({"type": "response.completed", "response": {"id": "resp_1", "status": "completed",
            "output": [item]}}),
    ];
    let stub = WsStub::serve(vec![
        Reply::Events(first),
        Reply::Events(reply("resp_2", &[], 0)),
    ])
    .await;
    let socket =
        Arc::new(Socket::at(&stub.url).with_limits(QUEUED_EVENTS, QUEUED, REPLY_LIMIT, 300));
    let state = Arc::new(OnceLock::new());
    read_all(streamed(send(&socket, request(&[user("a")]), &state).await)).await;
    let next = [user("a"), item, user("b")];
    read_all(streamed(send(&socket, request(&next), &state).await)).await;
    let messages = stub.messages();
    assert!(
        messages[1].get("previous_response_id").is_none(),
        "not continued: {}",
        messages[1]
    );
}

/// Lifecycle notes and events this does not know are not progress: a reply
/// that sends nothing else is taken for lost on time.
#[tokio::test]
async fn unknown_and_lifecycle_events_are_not_progress() {
    let mut began = reply("resp_1", &[], 0);
    began.truncate(1);
    let stub = WsStub::serve(vec![
        Reply::EventsThenNoise(began.clone(), json!({"type": "response.heartbeat"})),
        Reply::EventsThenNoise(began, json!({"type": "response.in_progress"})),
    ])
    .await;
    let socket = Arc::new(Socket::at(&stub.url).with_progress(Duration::from_millis(400)));
    let state = Arc::new(OnceLock::new());
    for input in [[user("a")], [user("b")]] {
        let response = streamed(send(&socket, request(&input), &state).await);
        let events = tokio::time::timeout(Duration::from_secs(5), read_all(response))
            .await
            .expect("the reply was taken for lost");
        assert!(!events.contains("response.completed"), "{events}");
    }
}

/// A pong that does not carry the ping's own payload is no answer: the
/// connection is retired before the request is written to it.
#[tokio::test]
async fn a_pong_to_another_ping_is_no_answer() {
    let stub = WsStub::serve(vec![
        Reply::EventsThenWrongPong(reply("resp_1", &[], 0)),
        Reply::Events(reply("resp_2", &[], 0)),
    ])
    .await;
    let socket = Arc::new(Socket::at(&stub.url).with_probe_after(Duration::from_millis(100)));
    let state = Arc::new(OnceLock::new());
    read_all(streamed(send(&socket, request(&[user("a")]), &state).await)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let response = tokio::time::timeout(
        PROBE_WAIT + Duration::from_secs(5),
        send(&socket, request(&[user("a"), user("b")]), &state),
    )
    .await
    .expect("not written to the dead connection");
    assert!(read_all(streamed(response)).await.contains("resp_2"));
    assert_eq!(stub.messages().len(), 2);
    assert_eq!(stub.handshakes().len(), 2, "a fresh connection");
}
