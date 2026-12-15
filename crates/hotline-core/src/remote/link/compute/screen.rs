//! A hosted computer's screen and files, for the desk that controls it.
//!
//! The link carries requests and their answers, at a budgeted rate, in
//! frames of at most 1 MiB. So a screen crosses as an exchange: the
//! controller sends the viewer's input and takes whatever the container
//! has sent since, in pieces of at most [`CHUNK`]. The host keeps a small
//! queue per open screen and stops reading the container's socket while it
//! is full. A viewer's frames are differences, so none may be dropped here;
//! the container, held back through its socket, skips what it could not
//! send and follows with a whole frame, as it does for any slow viewer.
//!
//! A session lives inside the running computer's entry. Whatever ends that
//! entry ends its sessions: stop, pause, a withdrawn offer, a new epoch, a
//! teammate gone from the roster or a new link generation. The container's
//! address and bearer are used here and never answered.
use super::*;
use crate::remote::viewer_files::Files;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use std::collections::VecDeque;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

/// The most of a screen, a file or a capture one answer carries.
pub(super) const CHUNK: usize = 480 * 1024;
/// A message from the container is a whole PNG, as on the local path.
pub(super) const MESSAGE: usize = 16 * 1024 * 1024;
/// The container is read while less than this waits for the controller.
const QUEUE: usize = 4 * 1024 * 1024;
const PARTS: usize = 256;
/// One input message, as the local path bounds it.
const INPUT: usize = 65536;
const INPUTS: usize = 256;
const SESSIONS: usize = 4;
/// A session nobody asked anything of for this long is over.
const IDLE: Duration = Duration::from_secs(45);
/// The longest an exchange waits for the screen to change.
const WAIT: Duration = Duration::from_secs(20);
const TURN: Duration = Duration::from_secs(5);
/// What the computer's own upload door takes.
const UPLOAD: u64 = 50 * 1024 * 1024;
/// An answer must fit one of the link's frames, or sending it would end
/// the link for everything else on it.
const ANSWER: usize = 900 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Call {
    /// A session on the running computer; with `screen`, a viewer of it.
    Open {
        screen: bool,
    },
    /// The viewer's input since the last turn, for what the screen sent.
    Exchange {
        session: String,
        turn: u64,
        input: Vec<String>,
        wait: u64,
    },
    /// One request of the viewer's file panel, in its own protocol.
    Files {
        session: String,
        request: Value,
    },
    /// Takes the screen as a PNG and answers its size; `Take` reads it.
    Capture {
        session: String,
        window: Option<String>,
        region: Option<[i64; 4]>,
    },
    Take {
        session: String,
        offset: u64,
    },
    Close {
        session: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Reply {
    Opened { session: String },
    Frames { parts: Vec<Part>, closed: bool },
    Answer { value: Value },
    Size { size: u64 },
    Bytes { data: String },
    Closed,
}

/// Part of one message from the container. The last part ends it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    pub(super) binary: bool,
    pub(super) last: bool,
    pub(super) data: String,
}

pub(super) type Sessions = Arc<Mutex<HashMap<String, Arc<Session>>>>;

pub(super) struct Session {
    stop: CancellationToken,
    touched: Arc<Mutex<Instant>>,
    files: AsyncMutex<Files>,
    capture: Mutex<Arc<[u8]>>,
    screen: Option<Arc<Screen>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

struct Screen {
    input: mpsc::Sender<String>,
    state: Mutex<State>,
    /// Told when the queue, the turn or the socket's end moved.
    moved: watch::Sender<u64>,
}

#[derive(Default)]
struct State {
    /// The next exchange this screen takes. Only the newest one waits.
    turn: u64,
    /// The viewer has taken control and not given it back.
    driving: bool,
    messages: VecDeque<(bool, Vec<u8>)>,
    bytes: usize,
    /// How much of the first message has already been answered.
    offset: usize,
    closed: bool,
}

impl State {
    /// Whether one message of the viewer's may reach the container. Until
    /// the viewer takes control it says only that, and its liveness ping.
    fn admits(&mut self, text: &str) -> bool {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            return self.driving;
        };
        match message["t"].as_str() {
            Some("control") => {
                self.driving = message["take"] == true;
                true
            }
            Some("ping") => true,
            _ => self.driving,
        }
    }

    fn drain(&mut self) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut room = CHUNK;
        while parts.len() < PARTS
            && let Some((binary, bytes)) = self.messages.front()
        {
            let rest = &bytes[self.offset..];
            let size = rest.len().min(room);
            if size == 0 && !rest.is_empty() {
                break;
            }
            let last = size == rest.len();
            parts.push(Part {
                binary: *binary,
                last,
                data: STANDARD.encode(&rest[..size]),
            });
            room -= size;
            if last {
                self.bytes -= bytes.len();
                self.offset = 0;
                self.messages.pop_front();
            } else {
                self.offset += size;
            }
        }
        parts
    }
}

impl Screen {
    fn moved(&self) {
        self.moved.send_modify(|n| *n = n.wrapping_add(1));
    }

    async fn connect(
        port: u16,
        token: &str,
        stop: CancellationToken,
        touched: Arc<Mutex<Instant>>,
    ) -> Result<Arc<Self>, String> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(MESSAGE))
            .max_frame_size(Some(MESSAGE));
        let address = format!("ws://127.0.0.1:{port}/ws?token={token}");
        let Ok(Ok((socket, _))) = tokio::time::timeout(
            Duration::from_secs(5),
            tokio_tungstenite::connect_async_with_config(address, Some(config), false),
        )
        .await
        else {
            return Err(UNAVAILABLE.into());
        };
        let (input, typed) = mpsc::channel(INPUTS * 2);
        let screen = Arc::new(Self {
            input,
            state: Mutex::default(),
            moved: watch::channel(0).0,
        });
        tokio::spawn(pump(socket, screen.clone(), typed, stop, touched));
        Ok(screen)
    }

    /// Exchanges are numbered by the controller and taken in that order,
    /// each one's input before the next. Only the newest waits for the
    /// screen; the one before it answers at once with nothing, so frames
    /// leave in the order of the turns that carry them.
    async fn exchange(
        &self,
        turn: u64,
        mut input: Vec<String>,
        wait: Duration,
        ended: &CancellationToken,
    ) -> Result<Reply, String> {
        if input.len() > INPUTS || input.iter().any(|text| text.len() > INPUT) {
            return Err(DENIED.into());
        }
        let mut moved = self.moved.subscribe();
        let late = tokio::time::sleep(TURN);
        tokio::pin!(late);
        loop {
            {
                let mut state = lock(&self.state);
                if turn < state.turn {
                    return Err(DENIED.into());
                }
                if turn == state.turn {
                    state.turn += 1;
                    for text in std::mem::take(&mut input) {
                        if state.admits(&text) && self.input.try_send(text).is_err() {
                            return Err(UNAVAILABLE.into());
                        }
                    }
                    break;
                }
            }
            tokio::select! {
                () = &mut late => return Err(DENIED.into()),
                () = ended.cancelled() => return Err(OFFLINE.into()),
                changed = moved.changed() => changed.map_err(|_| OFFLINE)?,
            }
        }
        self.moved();
        let quiet = tokio::time::sleep(wait.min(WAIT));
        tokio::pin!(quiet);
        loop {
            {
                let mut state = lock(&self.state);
                if state.turn != turn + 1 {
                    return Ok(Reply::Frames {
                        parts: vec![],
                        closed: false,
                    });
                }
                if !state.messages.is_empty() || state.closed {
                    let parts = state.drain();
                    let closed = state.closed && state.messages.is_empty();
                    drop(state);
                    self.moved();
                    return Ok(Reply::Frames { parts, closed });
                }
            }
            tokio::select! {
                () = &mut quiet => return Ok(Reply::Frames { parts: vec![], closed: false }),
                () = ended.cancelled() => return Err(OFFLINE.into()),
                changed = moved.changed() => changed.map_err(|_| OFFLINE)?,
            }
        }
    }
}

/// Owns the container's socket. It is read only while the queue has room.
async fn pump(
    mut socket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    screen: Arc<Screen>,
    mut typed: mpsc::Receiver<String>,
    stop: CancellationToken,
    touched: Arc<Mutex<Instant>>,
) {
    let mut moved = screen.moved.subscribe();
    loop {
        let room = lock(&screen.state).bytes < QUEUE;
        let idle = *lock(&touched) + IDLE;
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            () = tokio::time::sleep_until(idle) => {
                if *lock(&touched) + IDLE <= Instant::now() {
                    break;
                }
            }
            text = typed.recv() => {
                let Some(text) = text else { break };
                if socket.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
            changed = moved.changed(), if !room => {
                if changed.is_err() {
                    break;
                }
            }
            message = socket.next(), if room => {
                let (binary, bytes) = match message {
                    Some(Ok(Message::Text(text))) => (false, text.as_bytes().to_vec()),
                    Some(Ok(Message::Binary(bytes))) => (true, bytes.to_vec()),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                {
                    let mut state = lock(&screen.state);
                    state.bytes += bytes.len();
                    state.messages.push_back((binary, bytes));
                }
                screen.moved();
            }
        }
    }
    lock(&screen.state).closed = true;
    stop.cancel();
    screen.moved();
}

/// The loopback port of a running computer, from the address this desk
/// keeps for it.
pub(super) fn port(ready: &Ready) -> Option<u16> {
    let url = reqwest::Url::parse(&ready.url).ok()?;
    (url.host_str() == Some("127.0.0.1"))
        .then(|| url.port())
        .flatten()
}

impl Remote {
    /// The caller has checked the offer, the roster, the link generation
    /// and the running handle, and checks the first three again after.
    pub(super) async fn screen_call(
        &self,
        ready: &Ready,
        stop: &CancellationToken,
        sessions: &Sessions,
        call: Call,
    ) -> Result<Reply, String> {
        let named = |id: &str| {
            lock(sessions)
                .get(id)
                .filter(|s| !s.stop.is_cancelled())
                .cloned()
                .ok_or_else(|| OFFLINE.to_owned())
        };
        match call {
            Call::Open { screen } => {
                let full = || {
                    let mut all = lock(sessions);
                    let now = Instant::now();
                    all.retain(|_, s| !s.stop.is_cancelled() && *lock(&s.touched) + IDLE > now);
                    all.len() >= SESSIONS
                };
                if full() {
                    return Err(UNAVAILABLE.into());
                }
                let port = port(ready).ok_or(UNAVAILABLE)?;
                let ended = stop.child_token();
                let touched = Arc::new(Mutex::new(Instant::now()));
                let session = Arc::new(Session {
                    files: AsyncMutex::new(Files::new(
                        port,
                        ready.token.clone(),
                        self.agents()?.log.root().join("viewer-uploads"),
                        Some(UPLOAD),
                    )?),
                    capture: Mutex::new(Arc::default()),
                    screen: if screen {
                        Some(
                            Screen::connect(port, &ready.token, ended.clone(), touched.clone())
                                .await?,
                        )
                    } else {
                        None
                    },
                    stop: ended,
                    touched,
                });
                if full() || stop.is_cancelled() {
                    return Err(UNAVAILABLE.into());
                }
                let id = Uuid::new_v4().to_string();
                lock(sessions).insert(id.clone(), session);
                Ok(Reply::Opened { session: id })
            }
            Call::Close { session } => {
                lock(sessions).remove(&session);
                Ok(Reply::Closed)
            }
            Call::Exchange {
                session,
                turn,
                input,
                wait,
            } => {
                let session = named(&session)?;
                let screen = session.screen.as_ref().ok_or(DENIED)?;
                *lock(&session.touched) = Instant::now();
                let reply = screen
                    .exchange(turn, input, Duration::from_millis(wait), &session.stop)
                    .await;
                *lock(&session.touched) = Instant::now();
                reply
            }
            Call::Files { session, request } => {
                let session = named(&session)?;
                *lock(&session.touched) = Instant::now();
                let id = request.get("id").cloned().unwrap_or(Value::Null);
                let mut value = tokio::select! {
                    () = session.stop.cancelled() => return Err(OFFLINE.into()),
                    value = async { session.files.lock().await.answer(request).await } => value,
                };
                if value.to_string().len() > ANSWER {
                    let large = "That folder holds too much to list from another desk.";
                    value = crate::remote::viewer_files::reply(id, Err(large.into()));
                }
                *lock(&session.touched) = Instant::now();
                Ok(Reply::Answer { value })
            }
            Call::Capture {
                session,
                window,
                region,
            } => {
                let session = named(&session)?;
                *lock(&session.touched) = Instant::now();
                let picture = tokio::select! {
                    () = session.stop.cancelled() => return Err(OFFLINE.into()),
                    picture = crate::computer::files::screenshot(ready, window.as_deref(), region) => picture,
                };
                let value = match picture {
                    Ok(bytes) if bytes.len() as u64 <= crate::sent::MAX_BYTES => {
                        let size = bytes.len() as u64;
                        *lock(&session.capture) = bytes.into();
                        return Ok(Reply::Size { size });
                    }
                    Ok(_) => "The screenshot is too large to send.".to_owned(),
                    Err(reason) => reason,
                };
                Ok(Reply::Answer {
                    value: Value::String(value),
                })
            }
            Call::Take { session, offset } => {
                let session = named(&session)?;
                *lock(&session.touched) = Instant::now();
                let picture = lock(&session.capture).clone();
                let from = usize::try_from(offset)
                    .ok()
                    .filter(|from| *from <= picture.len())
                    .ok_or(DENIED)?;
                let to = picture.len().min(from + CHUNK);
                Ok(Reply::Bytes {
                    data: STANDARD.encode(&picture[from..to]),
                })
            }
        }
    }

    /// How many sessions the running computer holds, and how many bytes
    /// of screen wait in them for the controller.
    #[cfg(all(test, unix))]
    pub(in crate::remote) fn screen_backlog(&self, workload: &str) -> (usize, usize) {
        lock(&self.compute.running)
            .get(workload)
            .map_or((0, 0), |running| {
                let sessions = lock(&running.sessions);
                let waiting = sessions
                    .values()
                    .filter_map(|s| s.screen.as_ref())
                    .map(|s| lock(&s.state).bytes)
                    .sum();
                (sessions.len(), waiting)
            })
    }
}
