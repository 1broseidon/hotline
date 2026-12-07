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
//! What may be sent again, and how (Shield's review of the first cut):
//!
//! - A request is sent again, over a new connection or over HTTP, only when
//!   it provably never reached the server (the connection would not open,
//!   or its writer was gone before it took the message) or the server
//!   refused it in a way that says it did nothing with it
//!   (`previous_response_not_found`, `websocket_connection_limit_reached`, a
//!   bare invalid request to a continuation). After the message went out
//!   with no reply, the request fails as delivery unknown
//!   ([`crate::driver::failure::DELIVERY_UNKNOWN`]) and the turn says so;
//!   any other error the server sends (a refused sign-in, a usage or rate
//!   limit) is handed to the turn as the HTTP route would hand it, and never
//!   sent again here. Every attempt after the first is signed again
//!   ([`super::transport::Signer`]).
//! - A login revoked or deleted while a request waits ends the request and
//!   closes every connection opened with it.
//! - A proxy that applies to ChatGPT, as the HTTP client the turn built
//!   decides it (its environment, and the system's settings where it reads
//!   them), sends the request over HTTP before any connection is dialled or
//!   reused, and retires a direct connection the session still holds.
//! - A signed request connects to `wss://chatgpt.com` alone; a stub on this
//!   computer in the clear is for tests and fixtures ([`Origins`]).
//! - What the connection hears is bounded: [`MAX_MESSAGE`] for one message
//!   or frame, [`QUEUED`] bytes and [`QUEUED_EVENTS`] messages waiting to be
//!   read, [`REPLY_LIMIT`] bytes for the whole of one reply (past it the
//!   request fails, not tried again), and [`KEPT_OUTPUT`] bytes of a response
//!   kept for a continuation. Between replies nobody asked for
//!   anything, so a connection that sends anything then is closed.
//! - A held connection idle for [`PROBE_AFTER`] is pinged before a request
//!   is written to it; one that does not answer within [`PROBE_WAIT`] is
//!   retired unsent-to, and the request goes on a fresh connection.
//! - A reply that makes no progress for [`PROGRESS_TIMEOUT`] (only an event
//!   that carries the reply counts: not the backend's bookkeeping, not a
//!   lifecycle note, not an event this does not know) is taken for lost; a write the server
//!   does not take within [`WRITE_STALL`] closes the connection. The task
//!   that owns the connection stops the moment the connection is dropped (a
//!   turn stopped, a session gone), mid-write or not.
//! - What the server says in an error is passed on as its `code`, `type`
//!   and `message`, nothing else.

use super::transport::{REVOKED, Signer, refused};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use rig::http_client::{self, BoxedStream, StreamingResponse};
use serde_json::{Map, Value};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;
use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::{
    self, Message,
    client::IntoClientRequest,
    protocol::{
        WebSocketConfig,
        frame::{
            Frame,
            coding::{Data, OpCode},
        },
    },
};
use tokio_util::sync::{CancellationToken, DropGuard};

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

/// The one host a signed request's connection goes to.
const CHATGPT_HOST: &str = "chatgpt.com";

/// How long a connection may take to open (`DEFAULT_WEBSOCKET_CONNECT_TIMEOUT_MS`
/// in `model-provider-info/src/lib.rs`).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a reply may go without useful progress (an event of the reply
/// itself, not the backend's bookkeeping) before it is taken for lost
/// (`DEFAULT_STREAM_IDLE_TIMEOUT_MS`, the same file).
const PROGRESS_TIMEOUT: Duration = Duration::from_mins(5);

/// How long one frame of a message, or a flush, may take to go out. A
/// fragment is [`FRAGMENT`], so this asks for about 17 KB/s at the least:
/// slower than that, the server is not reading.
const WRITE_STALL: Duration = Duration::from_mins(1);

/// How old a connection may be when a request starts on it. The server
/// closes one at 60 minutes, mid-response or not.
const MAX_AGE: Duration = Duration::from_mins(45);

/// The largest frame a message goes out in.
const FRAGMENT: usize = 1024 * 1024;

/// The largest message, and frame, the connection takes in. The largest
/// event a reply sends is its `response.completed`, which repeats every item
/// the reply put out: at the 128k-token output ceiling of the largest models
/// that is about half a megabyte of text, and the encrypted reasoning beside
/// it a few hundred kilobytes more, so 16 MiB is many times the largest reply
/// and still a quarter of the library's 64 MiB.
const MAX_MESSAGE: usize = 16 * 1024 * 1024;

/// How many bytes the connection may hold that nobody has read yet: two of
/// the largest messages. When it is full the connection stops reading until
/// the reply is read, and the server waits on TCP.
const QUEUED: usize = 2 * MAX_MESSAGE;

/// How many messages the connection may hold that nobody has read yet,
/// whatever their size: a delta is a few hundred bytes, so the byte bound
/// alone would let a flood of them grow the queue's own bookkeeping without
/// limit. 4096 is seconds of the fastest stream, a few hundred kilobytes of
/// small events.
const QUEUED_EVENTS: usize = 4096;

/// The most one reply may send, everything it sends counted. Its text comes
/// three times (the deltas, the item's `done`, `response.completed`), and a
/// delta event spends about 150 bytes of JSON on a token or two, so the
/// 128k-token output ceiling of the largest models is about 20 MB of deltas
/// and a few more of the rest: 64 MiB is three times that.
const REPLY_LIMIT: usize = 64 * 1024 * 1024;

/// How many bytes of a response's output items are kept for the next
/// request to continue from. A response that put out more is not continued:
/// the next request goes in full.
const KEPT_OUTPUT: usize = MAX_MESSAGE;

/// How many failures of the connection in a row put the session on HTTP.
const FAILURES_FOR_HTTP: u32 = 2;

/// How long a held connection may sit idle before a request on it is
/// preceded by a ping. The rounds of one turn follow each other within
/// seconds, so they never pay for it; a wait on helpers between rounds (four
/// to six minutes in a long turn) always does, and so does any gap long
/// enough for a NAT, a load balancer or the server to drop an idle
/// connection without a word, which none does under half a minute.
const PROBE_AFTER: Duration = Duration::from_secs(30);

/// How long the pong may take. A live connection answers in one round trip,
/// well under a second even across an ocean; five seconds leaves room for a
/// slow link and is still nothing beside the five minutes a dead connection
/// would hold a request for.
const PROBE_WAIT: Duration = Duration::from_secs(5);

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

/// Where a connection may go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origins {
    /// `wss://chatgpt.com` alone: every signed request.
    ChatGpt,
    /// ChatGPT, or a stub on this computer, in the clear: a test's or a
    /// fixture's.
    Loopback,
}

/// One session's connection, and whether it still uses one.
pub(crate) struct Socket {
    held: Arc<tokio::sync::Mutex<Option<Conn>>>,
    failures: AtomicU32,
    http_only: AtomicBool,
    sent: Mutex<Option<&'static str>>,
    /// Where to connect in place of the request's own URL: a test's server.
    url: Option<String>,
    /// How long a reply may go without progress: [`PROGRESS_TIMEOUT`] but
    /// in a test.
    progress: Duration,
    /// What the connection may hold and a reply may send.
    limits: Limits,
    /// How many connections' tasks are running.
    pumps: Arc<AtomicUsize>,
    /// How long a held connection may idle before it is pinged:
    /// [`PROBE_AFTER`] but in a test.
    probe_after: Duration,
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
            progress: PROGRESS_TIMEOUT,
            limits: Limits {
                queued_events: QUEUED_EVENTS,
                queued_bytes: QUEUED,
                reply_bytes: REPLY_LIMIT,
                kept_output: KEPT_OUTPUT,
            },
            pumps: Arc::default(),
            probe_after: PROBE_AFTER,
        }
    }
}

/// An open connection: a task that owns the socket, answers its pings and
/// hands on what it hears, and what the connection last finished.
struct Conn {
    out: mpsc::UnboundedSender<Out>,
    inbox: mpsc::Receiver<Heard>,
    /// Whether a request is out on it: only then is anything it hears a
    /// reply.
    busy: Arc<AtomicBool>,
    /// Whether it closed on a message or frame larger than [`MAX_MESSAGE`]:
    /// told apart from a connection lost, whatever is still queued.
    too_large: Arc<AtomicBool>,
    /// The handshake's URL and headers, hashed: a request that would open
    /// with others needs another connection.
    key: u64,
    opened: Instant,
    /// When its last reply ended (or it opened): how long it has sat idle.
    idle_since: Instant,
    last: Option<Last>,
    /// Stops the connection's task when the connection is dropped, whatever
    /// the task is waiting on.
    _stop: DropGuard,
}

/// What the connection's task is given to send.
enum Out {
    /// A request's message.
    Text(String),
    /// A ping with this payload, and who to tell when a pong carrying it
    /// comes back.
    Ping(Bytes, oneshot::Sender<()>),
}

enum Heard {
    /// A message, and the room it takes until it is read.
    Text(String, OwnedSemaphorePermit),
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

/// Why a connection could not be opened. Nothing was sent on it.
enum Refused {
    /// The server will not upgrade: this session stays on HTTP.
    Upgrade,
    /// It failed; HTTP takes this request.
    Failed,
    /// The login was revoked while it opened.
    Revoked,
}

/// What became of a request given to the connection.
pub(crate) enum Sent {
    /// The reply, or the server's refusal as the HTTP route would give it.
    Streamed(StreamingResponse),
    /// Nothing reached the server, or it refused the request in a way that
    /// is safe to send again: HTTP takes it.
    Http,
    /// The request ends here, not sent again: its login was revoked, or it
    /// went out and no reply came.
    Failed(http_client::Error),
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

    /// This socket, a reply on it taken for lost after `progress` without
    /// any.
    #[cfg(test)]
    pub(crate) fn with_progress(mut self, progress: Duration) -> Self {
        self.progress = progress;
        self
    }

    /// This socket, holding at most `queued_events` messages and
    /// `queued_bytes` bytes unread, taking at most `reply_bytes` from one
    /// reply, and keeping at most `kept_output` of a response's items.
    #[cfg(test)]
    pub(crate) fn with_limits(
        mut self,
        queued_events: usize,
        queued_bytes: usize,
        reply_bytes: usize,
        kept_output: usize,
    ) -> Self {
        self.limits = Limits {
            queued_events,
            queued_bytes,
            reply_bytes,
            kept_output,
        };
        self
    }

    /// This socket, pinging a held connection idle for `after` before it is
    /// used.
    #[cfg(test)]
    pub(crate) fn with_probe_after(mut self, after: Duration) -> Self {
        self.probe_after = after;
        self
    }

    /// How many connections' tasks are running.
    #[cfg(test)]
    pub(crate) fn pumps(&self) -> usize {
        self.pumps.load(Ordering::SeqCst)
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
            self.go_http("the WebSocket keeps failing");
        }
    }

    fn go_http(&self, why: &str) {
        if !self.http_only.swap(true, Ordering::Relaxed) {
            eprintln!("[chatgpt] {why}; this session goes over HTTP");
        }
    }

    fn succeeded(&self) {
        self.failures.store(0, Ordering::Relaxed);
    }

    /// `request`, a finished Responses request [`Signer`] signed, streamed
    /// over the connection, or what else becomes of it. The turn's routing
    /// token is sent from and kept in `turn_state`. `proxied` is whether the
    /// turn's HTTP client sends it through a proxy.
    pub(crate) async fn stream(
        self: &Arc<Self>,
        signer: &Signer,
        request: http::Request<Bytes>,
        turn_state: &Arc<OnceLock<String>>,
        origins: Origins,
        proxied: bool,
    ) -> Sent {
        // A connection busy with another reply of this session is left to it.
        let Ok(mut held) = self.held.clone().try_lock_owned() else {
            return Sent::Http;
        };
        let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(request.body()) else {
            return Sent::Http;
        };
        if body.get("stream") != Some(&Value::Bool(true)) {
            return Sent::Http;
        }
        // A proxy applies: HTTP goes through it, and a connection opened
        // straight to the server before it applied is let go.
        if proxied {
            *held = None;
            return Sent::Http;
        }
        let Some(url) = self
            .url
            .clone()
            .or_else(|| websocket_url(request.uri(), origins))
        else {
            return Sent::Http;
        };
        let revoked = signer.revocation();
        let mut request = request;
        let mut incremental_allowed = true;
        // A first attempt, and one more in full on a new connection when the
        // server lost what the first continued or wants a new connection.
        for attempt in 0..2 {
            if attempt > 0 {
                request = match signer.sign().await {
                    Ok(request) => request,
                    Err(error) => return Sent::Failed(error),
                };
            }
            if signer.is_revoked() {
                *held = None;
                return Sent::Failed(refused(REVOKED));
            }
            let headers = handshake_headers(request.headers());
            let key = connection_key(&url, &headers);
            if held.as_mut().is_some_and(|conn| !conn.usable(key)) {
                *held = None;
            }
            // A connection idle long enough to have died without a word is
            // asked first. One that does not answer is retired before
            // anything is written to it, so the request goes on a fresh one,
            // in full: nothing was sent. A connection dropped while idle is
            // ordinary (a NAT, a balancer, the server), not the socket
            // failing, so it does not count toward HTTP.
            let reused = match held.take() {
                Some(mut conn) if conn.idle_since.elapsed() >= self.probe_after => {
                    if conn.answers().await {
                        Some(conn)
                    } else {
                        eprintln!(
                            "[chatgpt] an idle WebSocket did not answer a ping; opening another"
                        );
                        None
                    }
                }
                other => other,
            };
            let mut conn = match reused {
                Some(conn) => conn,
                None => match self.open(&url, &headers, key, revoked.clone()).await {
                    Ok(conn) => conn,
                    Err(Refused::Upgrade) => {
                        self.go_http("the server will not open a WebSocket");
                        return Sent::Http;
                    }
                    Err(Refused::Failed) => {
                        self.failed();
                        return Sent::Http;
                    }
                    Err(Refused::Revoked) => return Sent::Failed(refused(REVOKED)),
                },
            };
            let last = if incremental_allowed {
                conn.last.take()
            } else {
                None
            };
            conn.last = None;
            let planned = plan(&body, last.as_ref(), turn_state.get().map(String::as_str));
            let incremental = planned.incremental;
            if !conn.send(planned.message.clone()) {
                // Its writer was gone before it took the message: nothing
                // went out.
                self.failed();
                return Sent::Http;
            }
            let mut reply = Live::new(self.clone(), conn, planned, turn_state, revoked.clone());
            let first = match reply.useful().await {
                Next::Event(event, size) => (event, size),
                Next::Revoked => return Sent::Failed(refused(REVOKED)),
                Next::TooLarge => {
                    return Sent::Failed(refused(crate::driver::failure::REPLY_TOO_LARGE));
                }
                Next::Lost => {
                    self.failed();
                    return Sent::Failed(refused(crate::driver::failure::DELIVERY_UNKNOWN));
                }
            };
            match first_event(&first.0, incremental) {
                First::Go => {
                    self.note_sent(if incremental {
                        SENT_INCREMENTAL
                    } else {
                        SENT_FULL
                    });
                    reply.pending = Some(first);
                    return Sent::Streamed(reply.into_response(held));
                }
                // The connection is spent after an error; the next attempt
                // opens another and sends in full.
                First::Again => incremental_allowed = false,
                First::Refused(response) => return Sent::Streamed(response),
            }
        }
        // Refused twice as safe to send again.
        Sent::Http
    }

    /// A new connection to `url`, its handshake carrying `headers`.
    async fn open(
        &self,
        url: &str,
        headers: &http::HeaderMap,
        key: u64,
        revoked: Option<CancellationToken>,
    ) -> Result<Conn, Refused> {
        let mut request = url.into_client_request().map_err(|_| Refused::Failed)?;
        request.headers_mut().extend(headers.clone());
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let connecting = tokio::time::timeout(
            CONNECT_TIMEOUT,
            tokio_tungstenite::connect_async_with_config(request, Some(config), true),
        );
        let connected = tokio::select! {
            biased;
            () = cancelled(revoked.as_ref()) => return Err(Refused::Revoked),
            connected = connecting => connected,
        };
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
        let (heard, inbox) = mpsc::channel(self.limits.queued_events.max(1));
        let busy = Arc::new(AtomicBool::new(false));
        let too_large = Arc::new(AtomicBool::new(false));
        let stop = CancellationToken::new();
        self.pumps.fetch_add(1, Ordering::SeqCst);
        tokio::spawn(pump(
            socket,
            Pump {
                outgoing,
                heard,
                busy: busy.clone(),
                too_large: too_large.clone(),
                room: Arc::new(Semaphore::new(self.limits.queued_bytes)),
                largest: self.limits.queued_bytes,
                stop: stop.clone(),
                revoked,
                _running: Running(self.pumps.clone()),
            },
        ));
        Ok(Conn {
            out,
            inbox,
            busy,
            too_large,
            key,
            opened: Instant::now(),
            idle_since: Instant::now(),
            last: None,
            _stop: stop.drop_guard(),
        })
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

    /// Hands `message` to the connection's writer: false when the writer
    /// was already gone and took nothing.
    fn send(&mut self, message: String) -> bool {
        self.busy.store(true, Ordering::SeqCst);
        self.out.send(Out::Text(message)).is_ok()
    }

    /// Whether the connection answers a ping within [`PROBE_WAIT`]: a pong
    /// carrying this ping's own payload, not any pong.
    async fn answers(&mut self) -> bool {
        let (pong, answered) = oneshot::channel();
        let payload = Bytes::copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        if self.out.send(Out::Ping(payload, pong)).is_err() {
            return false;
        }
        matches!(tokio::time::timeout(PROBE_WAIT, answered).await, Ok(Ok(())))
    }
}

/// Waits until `token` is cancelled, or forever without one.
async fn cancelled(token: Option<&CancellationToken>) {
    match token {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

enum First {
    /// The reply has begun.
    Go,
    /// Send it again in full on a new connection: the server says it did
    /// nothing with it.
    Again,
    /// The server refused it: the refusal goes to the turn as the HTTP
    /// route would give it, and the request is not sent again.
    Refused(StreamingResponse),
}

/// What the first event of a reply to a request (`incremental` or in full)
/// means for it.
fn first_event(event: &Value, incremental: bool) -> First {
    let kind = event["type"].as_str().unwrap_or_default();
    if kind != "error" && kind != "response.failed" {
        return First::Go;
    }
    let error = error_of(event);
    let status = status_of(event);
    // A refused sign-in is the turn's, whatever else the error says.
    if matches!(status, Some(401 | 403)) {
        return First::Refused(refusal(event));
    }
    match error["code"].as_str() {
        Some("previous_response_not_found" | "websocket_connection_limit_reached") => First::Again,
        // A stale continuation is sometimes refused as a bare invalid
        // request (opencode `open-responses-continuation.ts`): a refusal
        // before any work, so in full it is either answered or refused with
        // its real reason. A status other than 400 is the error's real
        // reason, and stands.
        None if incremental
            && status.is_none_or(|status| status == 400)
            && (error["type"] == "invalid_request_error" || status == Some(400)) =>
        {
            First::Again
        }
        _ => First::Refused(refusal(event)),
    }
}

/// The error an `error` or `response.failed` event carries.
fn error_of(event: &Value) -> &Value {
    if event["type"] == "error" {
        event
            .get("error")
            .filter(|error| error.is_object())
            .unwrap_or(event)
    } else {
        &event["response"]["error"]
    }
}

/// The HTTP status an `error` event names, when it names one.
fn status_of(event: &Value) -> Option<u16> {
    event["status"]
        .as_u64()
        .or_else(|| event["status_code"].as_u64())
        .and_then(|status| u16::try_from(status).ok())
        .filter(|status| (400..600).contains(status))
}

/// An error as it is passed on: its `code`, `type` and `message`, and
/// nothing else the server put beside them (its headers, the routing values
/// it echoes).
fn kept_error(error: &Value) -> Value {
    let kept: Map<String, Value> = ["code", "type", "message"]
        .into_iter()
        .filter_map(|field| {
            error
                .get(field)
                .filter(|value| value.is_string())
                .map(|value| (field.to_string(), value.clone()))
        })
        .collect();
    Value::Object(kept)
}

/// An `error` or `response.failed` event with only what [`kept_error`]
/// keeps of its error.
fn sanitized(event: &Value) -> Value {
    let error = kept_error(error_of(event));
    if event["type"] == "response.failed" {
        let mut response = Map::new();
        if let Some(id) = event["response"]["id"].as_str() {
            response.insert("id".into(), Value::String(id.into()));
        }
        response.insert("status".into(), Value::String("failed".into()));
        response.insert("error".into(), error);
        serde_json::json!({"type": "response.failed", "response": response})
    } else {
        serde_json::json!({"type": "error", "error": error})
    }
}

/// The server's refusal of a request as the HTTP route gives one: an
/// `error` that names its status as a reply with that status, anything else
/// as a stream of the one event.
fn refusal(event: &Value) -> StreamingResponse {
    let sanitized = sanitized(event);
    let (status, content_type, body) = match status_of(event).filter(|_| event["type"] == "error") {
        Some(status) => (
            http::StatusCode::from_u16(status).unwrap_or(http::StatusCode::BAD_REQUEST),
            "application/json",
            Bytes::from(serde_json::json!({"error": sanitized["error"]}).to_string()),
        ),
        None => (http::StatusCode::OK, "text/event-stream", sse(&sanitized)),
    };
    let chunk: http_client::Result<Bytes> = Ok(body);
    let body: BoxedStream = Box::pin(futures_util::stream::iter([chunk]));
    let mut response = http::Response::new(body);
    *response.status_mut() = status;
    response.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static(content_type),
    );
    response
}

/// `event` as the server-sent event Rig reads from the HTTP route.
fn sse(event: &Value) -> Bytes {
    let kind = event["type"].as_str().unwrap_or_default();
    Bytes::from(format!("event: {kind}\ndata: {event}\n\n"))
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

/// What the connection gave next.
enum Next {
    /// An event of the reply, and its size as it came.
    Event(Value, usize),
    /// The login was revoked.
    Revoked,
    /// The connection closed, or the reply made no progress in time.
    Lost,
    /// The reply sent more than [`REPLY_LIMIT`].
    TooLarge,
}

/// What a connection may hold and a reply may send.
#[derive(Clone, Copy, Debug)]
struct Limits {
    queued_events: usize,
    queued_bytes: usize,
    reply_bytes: usize,
    kept_output: usize,
}

/// Whether an event of `kind` is progress of the reply: its content, or its
/// start and end. Lifecycle notes (`response.queued`,
/// `response.in_progress`) and events this does not know are passed on but
/// do not hold the reply open.
fn progress(kind: &str) -> bool {
    kind == "error"
        || kind.strip_prefix("response.").is_some_and(|event| {
            matches!(
                event,
                "created"
                    | "completed"
                    | "done"
                    | "incomplete"
                    | "failed"
                    | "output_item.added"
                    | "output_item.done"
                    | "content_part.added"
                    | "content_part.done"
                    | "output_text.delta"
                    | "output_text.done"
                    | "refusal.delta"
                    | "refusal.done"
                    | "function_call_arguments.delta"
                    | "function_call_arguments.done"
                    | "custom_tool_call_input.delta"
                    | "custom_tool_call_input.done"
                    | "reasoning_summary_part.added"
                    | "reasoning_summary_part.done"
                    | "reasoning_summary_text.delta"
                    | "reasoning_summary_text.done"
                    | "reasoning_text.delta"
                    | "reasoning_text.done"
            )
        })
}

/// Whether a request for `uri` may be sent where `origins` lets requests
/// go: ChatGPT's own HTTPS address, or for a test or a fixture a stub on
/// this computer. Checked before a request is signed, for either transport.
pub(crate) fn addressable(uri: &http::Uri, origins: Origins) -> bool {
    websocket_url(uri, origins).is_some()
}

/// A reply on a connection, read as the server-sent events Rig reads from
/// the HTTP route. The connection goes back to the session when the reply
/// ends whole, with what a continuation needs; one that errs, closes or is
/// dropped part-way goes with it, and its task with it.
struct Live {
    socket: Arc<Socket>,
    held: Option<OwnedMutexGuard<Option<Conn>>>,
    conn: Option<Conn>,
    /// An event read but not yet handed on, and its size: the first.
    pending: Option<(Value, usize)>,
    /// How much the reply has sent so far, everything counted.
    received: usize,
    compared: Map<String, Value>,
    input: Vec<Value>,
    response_id: Option<String>,
    output: Vec<Value>,
    /// The size of what `output` holds, as it came; `None` once it passed
    /// [`KEPT_OUTPUT`] and is no longer kept.
    kept: Option<usize>,
    turn_state: Arc<OnceLock<String>>,
    revoked: Option<CancellationToken>,
    /// When the reply is taken for lost unless it makes progress first.
    deadline: Instant,
    ended: bool,
}

impl Live {
    fn new(
        socket: Arc<Socket>,
        conn: Conn,
        planned: Planned,
        turn_state: &Arc<OnceLock<String>>,
        revoked: Option<CancellationToken>,
    ) -> Self {
        Self {
            deadline: Instant::now() + socket.progress,
            socket,
            held: None,
            conn: Some(conn),
            pending: None,
            received: 0,
            compared: planned.compared,
            input: planned.input,
            response_id: None,
            output: Vec::new(),
            kept: Some(0),
            turn_state: turn_state.clone(),
            revoked,
            ended: false,
        }
    }

    /// The reply as the body of a response, the connection going back
    /// into `held` when it ends whole.
    fn into_response(mut self, held: OwnedMutexGuard<Option<Conn>>) -> StreamingResponse {
        self.held = Some(held);
        let body: BoxedStream =
            Box::pin(futures_util::stream::unfold(self, |mut state| async move {
                let event = state.next_event().await?;
                Some((event, state))
            }));
        let mut response = http::Response::new(body);
        response.headers_mut().insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("text/event-stream"),
        );
        response
    }

    /// The next event of the reply itself. The backend's bookkeeping (its
    /// routing token, rate limits, timings, keepalives) is taken in and
    /// passed over, and is not progress: only an event of the reply moves
    /// the deadline.
    async fn useful(&mut self) -> Next {
        loop {
            let Some(conn) = self.conn.as_mut() else {
                return Next::Lost;
            };
            let text = tokio::select! {
                biased;
                () = cancelled(self.revoked.as_ref()) => return Next::Revoked,
                heard = tokio::time::timeout_at(self.deadline, conn.inbox.recv()) => match heard {
                    Ok(Some(Heard::Text(text, _room))) => text,
                    Ok(Some(Heard::Closed) | None) if conn.too_large.load(Ordering::SeqCst) => {
                        return Next::TooLarge;
                    }
                    Ok(Some(Heard::Closed) | None) | Err(_) => return Next::Lost,
                },
            };
            self.received = self.received.saturating_add(text.len());
            if self.received > self.socket.limits.reply_bytes {
                return Next::TooLarge;
            }
            let Ok(event) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let kind = event["type"].as_str().unwrap_or_default();
            if kind == "response.metadata" {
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
            if kind == "error" || kind.starts_with("response.") {
                if progress(kind) {
                    self.deadline = Instant::now() + self.socket.progress;
                }
                return Next::Event(event, text.len());
            }
        }
    }

    /// The next event Rig reads, or `None` when the reply has ended.
    async fn next_event(&mut self) -> Option<http_client::Result<Bytes>> {
        if self.ended {
            return None;
        }
        // Nothing more is handed on once the login is revoked, the event
        // read ahead included.
        if self
            .revoked
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
        {
            self.conn = None;
            self.ended = true;
            return Some(Err(refused(REVOKED)));
        }
        let (mut event, size) = match self.pending.take() {
            Some(pending) => pending,
            None => match self.useful().await {
                Next::Event(event, size) => (event, size),
                Next::Revoked => {
                    self.conn = None;
                    self.ended = true;
                    return Some(Err(refused(REVOKED)));
                }
                // Past the most one reply may send: an error, not a stream
                // cut short, so the turn does not ask for it again.
                Next::TooLarge => {
                    self.conn = None;
                    self.ended = true;
                    return Some(Err(refused(crate::driver::failure::REPLY_TOO_LARGE)));
                }
                // Lost part-way: the stream ends short, which Rig reads as
                // a cut stream and the turn tries again, as it does an HTTP
                // stream that was cut.
                Next::Lost => {
                    self.conn = None;
                    self.ended = true;
                    self.socket.failed();
                    return None;
                }
            },
        };
        match event["type"].as_str().unwrap_or_default() {
            "response.created" => {
                self.response_id = event["response"]["id"].as_str().map(str::to_string);
            }
            "response.output_item.done" => self.keep(event["item"].clone(), size),
            "response.completed" | "response.done" => {
                // pi reads `response.done` as the same end.
                event["type"] = Value::String("response.completed".into());
                let response_id = event["response"]["id"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| self.response_id.take())
                    .unwrap_or_default();
                let last = self.kept.map(|_| Last {
                    compared: std::mem::take(&mut self.compared),
                    input: std::mem::take(&mut self.input),
                    response_id,
                    output: std::mem::take(&mut self.output),
                });
                self.finish(last);
            }
            "response.incomplete" => self.finish(None),
            "response.failed" | "error" => {
                // The backend answers nothing more on a connection that sent
                // an error.
                self.conn = None;
                self.ended = true;
                event = sanitized(&event);
            }
            _ => {}
        }
        Some(Ok(sse(&event)))
    }

    /// Keeps `item`, which came in an event of `size` bytes, for the next
    /// request to continue from, while what is kept stays under
    /// [`KEPT_OUTPUT`].
    fn keep(&mut self, item: Value, size: usize) {
        match self.kept.map(|kept| kept + size) {
            Some(kept) if kept <= self.socket.limits.kept_output => {
                self.output.push(item);
                self.kept = Some(kept);
            }
            _ => {
                self.output = Vec::new();
                self.kept = None;
            }
        }
    }

    /// The reply ended whole: the connection goes back to the session.
    fn finish(&mut self, last: Option<Last>) {
        if let (Some(mut conn), Some(held)) = (self.conn.take(), self.held.as_mut()) {
            conn.busy.store(false, Ordering::SeqCst);
            conn.last = last;
            conn.idle_since = Instant::now();
            **held = Some(conn);
        }
        self.socket.succeeded();
        self.ended = true;
    }
}

/// The WebSocket URL for an HTTP request's, where `origins` lets it go:
/// `wss://chatgpt.com` for ChatGPT's own HTTPS route, and in the clear only
/// to this computer, for a test or a fixture.
fn websocket_url(uri: &http::Uri, origins: Origins) -> Option<String> {
    let authority = uri.authority()?;
    if authority.as_str().contains('@') {
        return None;
    }
    let host = authority.host();
    let path = uri
        .path_and_query()
        .map_or("/", http::uri::PathAndQuery::as_str);
    match uri.scheme_str()? {
        "https"
            if host.eq_ignore_ascii_case(CHATGPT_HOST)
                && matches!(authority.port_u16(), None | Some(443)) =>
        {
            Some(format!("wss://{CHATGPT_HOST}{path}"))
        }
        scheme @ ("http" | "https") if origins == Origins::Loopback && loopback(host) => {
            let scheme = if scheme == "https" { "wss" } else { "ws" };
            Some(format!("{scheme}://{authority}{path}"))
        }
        _ => None,
    }
}

fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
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

/// What a connection's task works with besides the socket.
struct Pump {
    outgoing: mpsc::UnboundedReceiver<Out>,
    heard: mpsc::Sender<Heard>,
    busy: Arc<AtomicBool>,
    /// Set when the server sent more than one message may hold.
    too_large: Arc<AtomicBool>,
    /// Room for what was heard and not yet read, in bytes.
    room: Arc<Semaphore>,
    /// The most room one message takes.
    largest: usize,
    /// Cancelled when the connection is dropped.
    stop: CancellationToken,
    /// Cancelled when the login it was opened with is revoked.
    revoked: Option<CancellationToken>,
    _running: Running,
}

/// Counts a connection's task for as long as it runs.
struct Running(Arc<AtomicUsize>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Owns the socket: sends what it is given, answers pings while nobody
/// reads (the gap between two rounds can be minutes), and hands on what it
/// hears. Whatever it is waiting on (a write, a flush, room for what it
/// heard), it stops when its connection is dropped or its login revoked,
/// and the socket closes with it.
async fn pump(mut socket: Stream, mut pump: Pump) {
    let stop = pump.stop.clone();
    let revoked = pump.revoked.clone();
    tokio::select! {
        biased;
        () = stop.cancelled() => {}
        () = cancelled(revoked.as_ref()) => {}
        () = serve(&mut socket, &mut pump) => {}
    }
    // A queue that is full hears the close when its sender is gone.
    let _ = pump.heard.try_send(Heard::Closed);
}

async fn serve(socket: &mut Stream, pump: &mut Pump) {
    // The payload of the ping last sent, and who waits on its pong.
    let mut pinged: Option<(Bytes, oneshot::Sender<()>)> = None;
    loop {
        tokio::select! {
            sending = pump.outgoing.recv() => match sending {
                Some(Out::Text(text)) => {
                    if send_text(socket, text).await.is_err() {
                        return;
                    }
                }
                Some(Out::Ping(payload, pong)) => {
                    if written(socket.send(Message::Ping(payload.clone()))).await.is_err() {
                        return;
                    }
                    pinged = Some((payload, pong));
                }
                None => return,
            },
            incoming = socket.next() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    // Nobody asked for anything: a connection that talks
                    // between replies is retired.
                    if !pump.busy.load(Ordering::SeqCst) {
                        return;
                    }
                    let size =
                        u32::try_from(text.len().clamp(1, pump.largest)).unwrap_or(u32::MAX);
                    let Ok(room) = pump.room.clone().acquire_many_owned(size).await else {
                        return;
                    };
                    // Waits for a free place when the queue is full: the
                    // server waits on TCP meanwhile.
                    if pump.heard.send(Heard::Text(text.to_string(), room)).await.is_err() {
                        return;
                    }
                }
                // Tungstenite queues the pong; flushing sends it now.
                Some(Ok(Message::Ping(_))) => {
                    if written(socket.flush()).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Pong(payload))) => {
                    if let Some((_, pong)) =
                        pinged.take_if(|(asked, _)| *asked == payload)
                    {
                        let _ = pong.send(());
                    }
                }
                Some(Ok(Message::Frame(_))) => {}
                // Larger than a message may be: the reply fails as too large,
                // not as a connection lost, which would send the round again.
                Some(Err(tungstenite::Error::Capacity(_))) => {
                    pump.too_large.store(true, Ordering::SeqCst);
                    return;
                }
                Some(Ok(Message::Binary(_) | Message::Close(_)) | Err(_)) | None => return,
            },
        }
    }
}

/// A write that fails, or that the server does not take within
/// [`WRITE_STALL`], is an error.
async fn written(write: impl Future<Output = Result<(), tungstenite::Error>>) -> Result<(), ()> {
    match tokio::time::timeout(WRITE_STALL, write).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) | Err(_) => Err(()),
    }
}

/// `text` as one message, in frames of at most [`FRAGMENT`] bytes.
async fn send_text(socket: &mut Stream, text: String) -> Result<(), ()> {
    if text.len() <= FRAGMENT {
        return written(socket.send(Message::Text(text.into()))).await;
    }
    let chunks: Vec<&[u8]> = text.as_bytes().chunks(FRAGMENT).collect();
    let last = chunks.len() - 1;
    for (index, chunk) in chunks.into_iter().enumerate() {
        let opcode = if index == 0 {
            OpCode::Data(Data::Text)
        } else {
            OpCode::Data(Data::Continue)
        };
        written(socket.feed(Message::Frame(Frame::message(
            Bytes::copy_from_slice(chunk),
            opcode,
            index == last,
        ))))
        .await?;
    }
    written(socket.flush()).await
}

#[cfg(test)]
pub(crate) mod tests;
