//! A session's ChatGPT requests over one WebSocket, as the Codex CLI sends
//! them by default.
//!
//! The ChatGPT backend takes a Responses request as a `response.create`
//! message on `wss://…/backend-api/codex/responses` and streams the same
//! events back that its HTTP route streams as server-sent events. On one
//! connection it keeps each finished response, so a later request can name
//! it (`previous_response_id`) and send only the input that came after: a
//! long turn stops sending its whole conversation every round, and the
//! backend continues from what it already holds. HTTP stays the fallback.
//!
//! What is sent, and when, follows openai/codex `codex-rs` (read at the
//! 2026-11-17 snapshot):
//!
//! - One connection per session, reused across its turns, opened with the
//!   HTTP route's own headers and `OpenAI-Beta: responses_websockets=2026-02-06`
//!   (`build_websocket_headers` in `core/src/client.rs`). It is opened again
//!   when those headers change (a refreshed token, another account, another
//!   speed tier), when it has closed, and after
//!   [`MAX_AGE`]: the server ends a connection at 60 minutes even mid-response
//!   (pi rotates at 45, opencode at 55; Codex waits for the server's
//!   `websocket_connection_limit_reached`).
//! - A request goes incrementally only when everything but its input is the
//!   request before's, and its input begins with that request's input and
//!   then the items the response before put out (`get_incremental_items` and
//!   `responses_request_properties_mismatch` in `core/src/client.rs`). The
//!   items are the ones `response.output_item.done` carried
//!   (`map_response_stream`), not `response.completed`'s, whose reasoning
//!   can come re-encrypted.
//! - The turn's routing token goes in the message's
//!   `client_metadata["x-codex-turn-state"]`, never as a header, and comes
//!   back in a `response.metadata` event's `headers`
//!   (`stream_responses_websocket` in `core/src/client.rs`,
//!   `run_websocket_response_stream` in
//!   `codex-api/src/endpoint/responses_websocket.rs`).
//! - A message over 1 MiB goes as frames of 1 MiB (`send_message` there).
//! - `previous_response_not_found` and `websocket_connection_limit_reached`
//!   are retried in full on a new connection; a connection that sent any
//!   error is not used again.
//!
//! Anything this cannot send, or a connection that fails before the reply
//! begins, sends that request over HTTP instead; after [`FAILURES_FOR_HTTP`]
//! failures in a row the session stays on HTTP. A reply the connection
//! loses part-way ends short, which the turn tries again as it does an HTTP
//! stream that was cut.

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use rig::http_client::{BoxedStream, StreamingResponse};
use serde_json::{Map, Value};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedMutexGuard, mpsc};
use tokio_tungstenite::tungstenite::{
    self, Message,
    client::IntoClientRequest,
    protocol::frame::{
        Frame,
        coding::{Data, OpCode},
    },
};

/// The switch for the transport: `http` (or `sse`) sends every ChatGPT
/// request over HTTP as before; unset or anything else uses the WebSocket.
/// Read on every request, so a desk started with it set needs no rebuild.
pub(crate) const TRANSPORT_SWITCH: &str = "HOTLINE_CHATGPT_TRANSPORT";

/// Whether the switch, set to `setting` or unset, asks for the WebSocket.
pub(crate) fn websocket_on(setting: Option<&str>) -> bool {
    !setting
        .is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "http" | "sse"))
}

/// The beta the Codex CLI opens its connection under
/// (`RESPONSES_WEBSOCKETS_V2_BETA_HEADER_VALUE` in `core/src/client.rs`).
const BETA: &str = "responses_websockets=2026-02-06";

/// How long a connection may take to open (`DEFAULT_WEBSOCKET_CONNECT_TIMEOUT_MS`
/// in `model-provider-info/src/lib.rs`).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a reply may go without an event before it is taken for lost
/// (`DEFAULT_STREAM_IDLE_TIMEOUT_MS`, the same file).
const IDLE_TIMEOUT: Duration = Duration::from_mins(5);

/// How old a connection may be when a request starts on it. The server
/// closes one at 60 minutes, mid-response or not.
const MAX_AGE: Duration = Duration::from_mins(45);

/// The largest frame a message goes out in.
const FRAGMENT: usize = 1024 * 1024;

/// How many failures of the connection in a row put the session on HTTP.
const FAILURES_FOR_HTTP: u32 = 2;

/// Headers of the HTTP request that do not belong on the handshake.
const NOT_FOR_HANDSHAKE: &[&str] = &[
    "content-type",
    "content-length",
    "accept",
    "accept-encoding",
    "host",
    "connection",
    "transfer-encoding",
    super::transport::TURN_STATE,
];

/// Body fields a continuation may change: the input, what names the
/// response it continues, and the request's own metadata and delivery
/// (`responses_request_properties_mismatch` ignores `input`,
/// `stream_options`, `client_metadata` and `access_programs`).
const NOT_COMPARED: &[&str] = &[
    "input",
    "previous_response_id",
    "client_metadata",
    "stream_options",
    "access_programs",
];

/// How the last request went out, for the rounds log.
pub(crate) const SENT_HTTP: &str = "http";
pub(crate) const SENT_FULL: &str = "websocket full";
pub(crate) const SENT_INCREMENTAL: &str = "websocket incremental";

/// One session's connection, and whether it still uses one.
pub(crate) struct Socket {
    held: Arc<tokio::sync::Mutex<Option<Conn>>>,
    failures: AtomicU32,
    http_only: AtomicBool,
    sent: Mutex<Option<&'static str>>,
    /// Where to connect in place of the request's own URL: a test's server.
    url: Option<String>,
}

impl std::fmt::Debug for Socket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Socket")
            .field("http_only", &self.http_only.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl Default for Socket {
    fn default() -> Self {
        Self {
            held: Arc::new(tokio::sync::Mutex::new(None)),
            failures: AtomicU32::new(0),
            http_only: AtomicBool::new(false),
            sent: Mutex::new(None),
            url: None,
        }
    }
}

/// An open connection: a task that owns the socket, answers its pings and
/// hands on what it hears, and what the connection last finished.
struct Conn {
    out: mpsc::UnboundedSender<Message>,
    inbox: mpsc::UnboundedReceiver<Heard>,
    /// The handshake's URL and headers, hashed: a request that would open
    /// with others needs another connection.
    key: u64,
    opened: Instant,
    last: Option<Last>,
}

enum Heard {
    Text(String),
    Closed,
}

/// The request a connection last finished, and what its response put out.
struct Last {
    compared: Map<String, Value>,
    input: Vec<Value>,
    response_id: String,
    output: Vec<Value>,
}

/// How a request was sent, and the whole of it as a continuation would
/// compare it.
struct Planned {
    message: String,
    incremental: bool,
    compared: Map<String, Value>,
    input: Vec<Value>,
}

/// Why a connection could not be used for a request.
enum Refused {
    /// The server will not upgrade: this session stays on HTTP.
    Upgrade,
    /// It failed; HTTP takes this request.
    Failed,
}

impl Socket {
    /// A socket that connects to `url` whatever the request names.
    #[cfg(test)]
    pub(crate) fn at(url: impl Into<String>) -> Self {
        Self {
            url: Some(url.into()),
            ..Self::default()
        }
    }

    /// A socket that never connects: every request goes over HTTP.
    #[cfg(test)]
    pub(crate) fn http_only() -> Self {
        let socket = Self::default();
        socket.http_only.store(true, Ordering::Relaxed);
        socket
    }

    /// Whether the next request should try the connection.
    pub(crate) fn wanted(&self) -> bool {
        !self.http_only.load(Ordering::Relaxed)
            && websocket_on(std::env::var(TRANSPORT_SWITCH).ok().as_deref())
    }

    /// How the last request went out.
    pub(crate) fn sent(&self) -> Option<&'static str> {
        *self.sent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note_sent(&self, how: &'static str) {
        *self.sent.lock().unwrap_or_else(PoisonError::into_inner) = Some(how);
    }

    fn failed(&self) {
        let failures = self.failures.fetch_add(1, Ordering::Relaxed) + 1;
        if failures >= FAILURES_FOR_HTTP {
            self.go_http();
        }
    }

    fn go_http(&self) {
        if !self.http_only.swap(true, Ordering::Relaxed) {
            eprintln!("[chatgpt] the WebSocket keeps failing; this session goes over HTTP");
        }
    }

    fn succeeded(&self) {
        self.failures.store(0, Ordering::Relaxed);
    }

    /// `request`, a finished Responses request, streamed over the
    /// connection: `None` when HTTP should take it instead. The turn's
    /// routing token is sent from and kept in `turn_state`.
    pub(crate) async fn stream(
        self: &Arc<Self>,
        request: &http::Request<Bytes>,
        turn_state: &Arc<OnceLock<String>>,
    ) -> Option<StreamingResponse> {
        // A connection busy with another reply of this session is left to it.
        let mut held = self.held.clone().try_lock_owned().ok()?;
        let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(request.body()) else {
            return None;
        };
        if body.get("stream") != Some(&Value::Bool(true)) {
            return None;
        }
        let url = self.url.clone().or_else(|| websocket_url(request.uri()))?;
        let headers = handshake_headers(request.headers());
        let key = connection_key(&url, &headers);
        if held.as_mut().is_some_and(|conn| !conn.usable(key)) {
            *held = None;
        }
        let mut incremental_allowed = true;
        // A first attempt, and one more in full on a new connection when the
        // server lost what the first continued or wants a new connection.
        for _ in 0..2 {
            let mut conn = match held.take() {
                Some(conn) => conn,
                None => match open(&url, &headers, key).await {
                    Ok(conn) => conn,
                    Err(Refused::Upgrade) => {
                        self.go_http();
                        return None;
                    }
                    Err(Refused::Failed) => {
                        self.failed();
                        return None;
                    }
                },
            };
            let last = if incremental_allowed {
                conn.last.take()
            } else {
                None
            };
            conn.last = None;
            let planned = plan(&body, last.as_ref(), turn_state.get().map(String::as_str));
            if conn
                .out
                .send(Message::Text(planned.message.clone().into()))
                .is_err()
            {
                self.failed();
                return None;
            }
            let Some(first) = next_heard(&mut conn).await else {
                self.failed();
                return None;
            };
            match first_event(&first, planned.incremental) {
                First::Go => {
                    self.note_sent(if planned.incremental {
                        SENT_INCREMENTAL
                    } else {
                        SENT_FULL
                    });
                    return Some(live(self.clone(), held, conn, first, planned, turn_state));
                }
                // The connection is spent after an error; the next attempt
                // opens another and sends in full.
                First::Again => incremental_allowed = false,
                First::Http => return None,
            }
        }
        None
    }
}

impl Conn {
    /// Whether a request that opens with `key` may go on this connection.
    fn usable(&mut self, key: u64) -> bool {
        if self.key != key || self.opened.elapsed() >= MAX_AGE || self.out.is_closed() {
            return false;
        }
        // Anything heard between replies is a connection gone strange.
        !matches!(
            self.inbox.try_recv(),
            Ok(_) | Err(mpsc::error::TryRecvError::Disconnected)
        )
    }
}

/// The next thing the connection heard, or `None` when it closed or went
/// quiet for [`IDLE_TIMEOUT`].
async fn next_heard(conn: &mut Conn) -> Option<String> {
    match tokio::time::timeout(IDLE_TIMEOUT, conn.inbox.recv()).await {
        Ok(Some(Heard::Text(text))) => Some(text),
        Ok(Some(Heard::Closed) | None) | Err(_) => None,
    }
}

enum First {
    /// The reply has begun.
    Go,
    /// Send it again in full on a new connection.
    Again,
    /// Send it over HTTP, which answers with the error's own status.
    Http,
}

/// What the first event of a reply to a request (`incremental` or in full)
/// means for it.
fn first_event(text: &str, incremental: bool) -> First {
    let Ok(event) = serde_json::from_str::<Value>(text) else {
        return First::Go;
    };
    let kind = event["type"].as_str().unwrap_or_default();
    if kind != "error" && kind != "response.failed" {
        return First::Go;
    }
    let error = if kind == "error" {
        event
            .get("error")
            .filter(|error| error.is_object())
            .unwrap_or(&event)
    } else {
        &event["response"]["error"]
    };
    match error["code"].as_str() {
        Some("previous_response_not_found" | "websocket_connection_limit_reached") => First::Again,
        // A stale continuation is sometimes refused as a bare invalid
        // request (opencode `open-responses-continuation.ts`); in full it
        // is either answered or refused with its real reason.
        None if incremental
            && (error["type"] == "invalid_request_error"
                || event["status"] == 400
                || event["status_code"] == 400) =>
        {
            First::Again
        }
        _ => First::Http,
    }
}

/// The request as a `response.create` message: in full, or continuing
/// `last` with only the input after it when the request allows it.
fn plan(body: &Map<String, Value>, last: Option<&Last>, turn_state: Option<&str>) -> Planned {
    let input: Vec<Value> = body
        .get("input")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let compared: Map<String, Value> = body
        .iter()
        .filter(|(key, _)| !NOT_COMPARED.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let continued = last.and_then(|last| {
        continues(last, &compared, &input).map(|from| (last.response_id.clone(), from))
    });
    let mut message = Map::with_capacity(body.len() + 2);
    message.insert("type".into(), Value::String("response.create".into()));
    for (key, value) in body {
        match key.as_str() {
            "input" => {
                let sent = match &continued {
                    Some((response_id, from)) => {
                        message.insert(
                            "previous_response_id".into(),
                            Value::String(response_id.clone()),
                        );
                        input[*from..].to_vec()
                    }
                    None => input.clone(),
                };
                message.insert("input".into(), Value::Array(sent));
            }
            "previous_response_id" | "client_metadata" => {}
            _ => {
                message.insert(key.clone(), value.clone());
            }
        }
    }
    let mut metadata = body
        .get("client_metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(state) = turn_state {
        metadata.insert(
            super::transport::TURN_STATE.into(),
            Value::String(state.into()),
        );
    }
    if !metadata.is_empty() {
        message.insert("client_metadata".into(), Value::Object(metadata));
    }
    Planned {
        message: Value::Object(message).to_string(),
        incremental: continued.is_some(),
        compared,
        input,
    }
}

/// Where in `input` the new items begin, when a request whose other fields
/// are `compared` continues `last`: its input is `last`'s, then the items
/// `last`'s response put out, then anything new.
fn continues(last: &Last, compared: &Map<String, Value>, input: &[Value]) -> Option<usize> {
    if last.response_id.is_empty() || compared != &last.compared {
        return None;
    }
    let before = last.input.len();
    let from = before + last.output.len();
    if input.len() < from || input[..before] != last.input[..] {
        return None;
    }
    input[before..from]
        .iter()
        .zip(&last.output)
        .all(|(sent, made)| same_item(sent, made))
        .then_some(from)
}

/// Whether `sent`, an item of a request, is the item `made` a response put
/// out, as Rig writes it back: the same kind and the same content, whatever
/// the bookkeeping a response adds (an item's `status`, a text's
/// `annotations` and `logprobs`) and however the arguments are spaced.
fn same_item(sent: &Value, made: &Value) -> bool {
    comparable(sent) == comparable(made)
}

fn comparable(item: &Value) -> Value {
    let kind = item["type"].as_str().unwrap_or_default();
    match kind {
        "reasoning" => serde_json::json!({
            "type": kind,
            "encrypted_content": item["encrypted_content"],
            "summary": item["summary"],
        }),
        "function_call" => serde_json::json!({
            "type": kind,
            "call_id": item["call_id"],
            "name": item["name"],
            "arguments": item["arguments"]
                .as_str()
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .unwrap_or_else(|| item["arguments"].clone()),
        }),
        "message" => {
            let content: Vec<Value> = item["content"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|part| {
                    let mut part = part.clone();
                    if let Some(fields) = part.as_object_mut() {
                        fields.remove("annotations");
                        fields.remove("logprobs");
                    }
                    part
                })
                .collect();
            serde_json::json!({"type": kind, "role": item["role"], "content": content})
        }
        _ => {
            let mut item = item.clone();
            if let Some(fields) = item.as_object_mut() {
                fields.remove("status");
            }
            item
        }
    }
}

/// The reply on `conn`, whose first event is `first`, as the server-sent
/// events Rig reads from the HTTP route. The connection goes back to the
/// session when the reply ends whole, with what a continuation needs; one
/// that errs, closes or is dropped part-way goes with it.
fn live(
    socket: Arc<Socket>,
    held: OwnedMutexGuard<Option<Conn>>,
    conn: Conn,
    first: String,
    planned: Planned,
    turn_state: &Arc<OnceLock<String>>,
) -> StreamingResponse {
    let state = Live {
        socket,
        held,
        conn: Some(conn),
        first: Some(first),
        compared: planned.compared,
        input: planned.input,
        response_id: None,
        output: Vec::new(),
        turn_state: turn_state.clone(),
        ended: false,
    };
    let body: BoxedStream = Box::pin(futures_util::stream::unfold(
        state,
        |mut state| async move {
            let event = state.next_event().await?;
            Some((Ok(event), state))
        },
    ));
    let mut response = http::Response::new(body);
    response.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("text/event-stream"),
    );
    response
}

struct Live {
    socket: Arc<Socket>,
    held: OwnedMutexGuard<Option<Conn>>,
    conn: Option<Conn>,
    first: Option<String>,
    compared: Map<String, Value>,
    input: Vec<Value>,
    response_id: Option<String>,
    output: Vec<Value>,
    turn_state: Arc<OnceLock<String>>,
    ended: bool,
}

impl Live {
    /// The next event Rig reads, or `None` when the reply has ended.
    async fn next_event(&mut self) -> Option<Bytes> {
        loop {
            if self.ended {
                return None;
            }
            let heard = match self.first.take() {
                Some(text) => Some(text),
                None => next_heard(self.conn.as_mut()?).await,
            };
            let Some(text) = heard else {
                // Lost part-way: the stream ends short, which Rig reads as
                // a cut stream and the turn tries again.
                self.conn = None;
                self.ended = true;
                self.socket.failed();
                return None;
            };
            let Ok(mut event) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let kind = event["type"].as_str().unwrap_or_default().to_string();
            match kind.as_str() {
                "response.metadata" => {
                    if let Some(state) = event["headers"]
                        .as_object()
                        .and_then(|headers| {
                            headers.iter().find(|(name, _)| {
                                name.eq_ignore_ascii_case(super::transport::TURN_STATE)
                            })
                        })
                        .and_then(|(_, value)| value.as_str())
                        .filter(|state| !state.is_empty())
                    {
                        let _ = self.turn_state.set(state.to_string());
                    }
                    continue;
                }
                "response.created" => {
                    self.response_id = event["response"]["id"].as_str().map(str::to_string);
                }
                "response.output_item.done" => {
                    self.output.push(event["item"].clone());
                }
                "response.completed" | "response.done" => {
                    // pi reads `response.done` as the same end.
                    event["type"] = Value::String("response.completed".into());
                    let response_id = event["response"]["id"]
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| self.response_id.take())
                        .unwrap_or_default();
                    let last = Last {
                        compared: std::mem::take(&mut self.compared),
                        input: std::mem::take(&mut self.input),
                        response_id,
                        output: std::mem::take(&mut self.output),
                    };
                    self.finish(Some(last));
                }
                "response.incomplete" => self.finish(None),
                "response.failed" | "error" => {
                    // The backend answers nothing more on a connection
                    // that sent an error.
                    self.conn = None;
                    self.ended = true;
                }
                other if other.starts_with("response.") => {}
                // The backend's own bookkeeping (`codex.rate_limits`,
                // timings, keepalives) is not part of the reply.
                _ => continue,
            }
            let kind = event["type"].as_str().unwrap_or_default().to_string();
            return Some(Bytes::from(format!("event: {kind}\ndata: {event}\n\n")));
        }
    }

    /// The reply ended whole: the connection goes back to the session.
    fn finish(&mut self, last: Option<Last>) {
        if let Some(mut conn) = self.conn.take() {
            conn.last = last;
            *self.held = Some(conn);
        }
        self.socket.succeeded();
        self.ended = true;
    }
}

/// The WebSocket URL for an HTTP request's.
fn websocket_url(uri: &http::Uri) -> Option<String> {
    let scheme = match uri.scheme_str()? {
        "https" => "wss",
        "http" => "ws",
        _ => return None,
    };
    let rest = uri.to_string();
    let rest = rest.split_once("://")?.1;
    Some(format!("{scheme}://{rest}"))
}

fn handshake_headers(headers: &http::HeaderMap) -> http::HeaderMap {
    let mut kept = headers.clone();
    for name in NOT_FOR_HANDSHAKE {
        kept.remove(*name);
    }
    kept.insert("openai-beta", http::HeaderValue::from_static(BETA));
    kept
}

fn connection_key(url: &str, headers: &http::HeaderMap) -> u64 {
    let mut pairs: Vec<(&str, &[u8])> = headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_bytes()))
        .collect();
    pairs.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    pairs.hash(&mut hasher);
    hasher.finish()
}

/// A new connection to `url`, its handshake carrying `headers`.
async fn open(url: &str, headers: &http::HeaderMap, key: u64) -> Result<Conn, Refused> {
    let mut request = url.into_client_request().map_err(|_| Refused::Failed)?;
    request.headers_mut().extend(headers.clone());
    let connected = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_with_config(request, None, true),
    )
    .await;
    let socket = match connected {
        Ok(Ok((socket, _))) => socket,
        Ok(Err(tungstenite::Error::Http(response)))
            if response.status() == http::StatusCode::UPGRADE_REQUIRED =>
        {
            return Err(Refused::Upgrade);
        }
        Ok(Err(error)) => {
            eprintln!(
                "[chatgpt] the WebSocket would not open: {}",
                described(&error)
            );
            return Err(Refused::Failed);
        }
        Err(_) => {
            eprintln!("[chatgpt] the WebSocket took too long to open");
            return Err(Refused::Failed);
        }
    };
    let (out, outgoing) = mpsc::unbounded_channel();
    let (heard, inbox) = mpsc::unbounded_channel();
    tokio::spawn(pump(socket, outgoing, heard));
    Ok(Conn {
        out,
        inbox,
        key,
        opened: Instant::now(),
        last: None,
    })
}

/// What went wrong opening a connection, without anything the server sent
/// back in its body.
fn described(error: &tungstenite::Error) -> String {
    match error {
        tungstenite::Error::Http(response) => format!("HTTP {}", response.status()),
        other => other.to_string(),
    }
}

type Stream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Owns the socket: sends what it is given, answers pings while nobody
/// reads (the gap between two rounds can be minutes), and hands on what it
/// hears. It closes the socket when its connection is dropped.
async fn pump(
    mut socket: Stream,
    mut outgoing: mpsc::UnboundedReceiver<Message>,
    heard: mpsc::UnboundedSender<Heard>,
) {
    loop {
        tokio::select! {
            sending = outgoing.recv() => match sending {
                Some(Message::Text(text)) => {
                    if send_text(&mut socket, text).await.is_err() {
                        let _ = heard.send(Heard::Closed);
                        break;
                    }
                }
                Some(other) => {
                    if socket.send(other).await.is_err() {
                        let _ = heard.send(Heard::Closed);
                        break;
                    }
                }
                None => {
                    let _ = tokio::time::timeout(Duration::from_secs(2), socket.close(None)).await;
                    break;
                }
            },
            incoming = socket.next() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if heard.send(Heard::Text(text.to_string())).is_err() {
                        break;
                    }
                }
                // Tungstenite queues the pong; flushing sends it now.
                Some(Ok(Message::Ping(_))) => {
                    let _ = socket.flush().await;
                }
                Some(Ok(Message::Pong(_) | Message::Frame(_))) => {}
                Some(Ok(Message::Binary(_) | Message::Close(_)) | Err(_)) | None => {
                    let _ = heard.send(Heard::Closed);
                    break;
                }
            },
        }
    }
}

/// `text` as one message, in frames of at most [`FRAGMENT`] bytes.
async fn send_text(
    socket: &mut Stream,
    text: tungstenite::Utf8Bytes,
) -> Result<(), tungstenite::Error> {
    if text.len() <= FRAGMENT {
        return socket.send(Message::Text(text)).await;
    }
    let chunks: Vec<&[u8]> = text.as_bytes().chunks(FRAGMENT).collect();
    let last = chunks.len() - 1;
    for (index, chunk) in chunks.into_iter().enumerate() {
        let opcode = if index == 0 {
            OpCode::Data(Data::Text)
        } else {
            OpCode::Data(Data::Continue)
        };
        socket
            .feed(Message::Frame(Frame::message(
                Bytes::copy_from_slice(chunk),
                opcode,
                index == last,
            )))
            .await?;
    }
    socket.flush().await
}

#[cfg(test)]
pub(crate) mod tests;
