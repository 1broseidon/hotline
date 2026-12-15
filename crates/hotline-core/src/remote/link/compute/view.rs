//! The controller's end of a hosted computer's screen and files: what a
//! viewer of this desk's teammate, or its `send_file`, is served from when
//! the computer runs on another desk of the Space, or on this one.
//!
//! Every request names the handle the teammate's last start was answered
//! with, so nothing here can start a computer or reach one that was
//! stopped since. Requests for a host leave at most one every [`PACE`],
//! under the rate a linked desk reads frames at, so a screen never holds
//! back the teammate's own tools on the same link.
use super::screen::{CHUNK, Call, MESSAGE, Part, Reply};
use super::*;
use crate::remote::viewer_files::{self, Relay};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{Sink, SinkExt, Stream, StreamExt, future::BoxFuture, stream::FuturesUnordered};
use std::collections::{BTreeMap, VecDeque};
use tokio::sync::mpsc;
use tokio::time::Instant;

const PACE: Duration = Duration::from_millis(70);
/// How long the host may hold an exchange while the screen is still.
const WAIT: Duration = Duration::from_secs(20);
const WITHIN: Duration = Duration::from_secs(35);
/// The viewer's input one exchange carries, as JSON.
const TYPED: usize = 256 * 1024;
/// Frames kept for a viewer that reads slowly, before the host is asked
/// for no more.
const HELD: usize = 2 * 1024 * 1024;
/// A request must fit one of the link's frames with room to spare.
const REQUEST: usize = 900 * 1024;

/// One message of the computer viewer's protocol, as the container sent it.
pub(crate) enum Frame {
    Text(String),
    Binary(Vec<u8>),
}

impl Frame {
    fn len(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Binary(bytes) => bytes.len(),
        }
    }
}

/// One session on the host, closed there when this is dropped.
struct Opened {
    route: Route,
    session: String,
}

impl Drop for Opened {
    fn drop(&mut self) {
        let (route, session) = (self.route.clone(), std::mem::take(&mut self.session));
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = route
                    .screen(Call::Close { session }, Duration::from_secs(5), false)
                    .await;
            });
        }
    }
}

impl Route {
    async fn screen(&self, call: Call, within: Duration, paced: bool) -> Result<Reply, String> {
        let remote = self.live()?;
        let a = &self.assignment;
        if a.controller != a.host
            && remote
                .link_registry()?
                .takes(&a.host.desk, linked::SPACE_SCREEN)
                != Some(true)
        {
            return Err(UPDATE_HOST.into());
        }
        if serde_json::to_vec(&call).map_or(true, |bytes| bytes.len() > REQUEST) {
            return Err(DENIED.into());
        }
        if paced {
            tokio::time::sleep_until(remote.slot()).await;
        }
        let action = Action::Screen {
            handle: self.handle.clone(),
            call,
        };
        let report = remote
            .host_call(a, &self.who, &self.id, action, within)
            .await?;
        self.live()?;
        report.screen.ok_or_else(|| OFFLINE.into())
    }

    async fn open(&self, screen: bool) -> Result<Opened, String> {
        match self.screen(Call::Open { screen }, CHECK, true).await? {
            Reply::Opened { session } if crate::hands::uuid(&session) => Ok(Opened {
                route: self.clone(),
                session,
            }),
            _ => Err(UNAVAILABLE.into()),
        }
    }
}

impl Opened {
    /// One request of the file panel's protocol, always answered in it.
    async fn files(&self, request: Value) -> Value {
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let call = Call::Files {
            session: self.session.clone(),
            request,
        };
        match self.route.screen(call, WITHIN, true).await {
            Ok(Reply::Answer { value }) => value,
            Ok(_) => viewer_files::reply(id, Err(UNAVAILABLE.into())),
            Err(reason) => viewer_files::reply(id, Err(reason)),
        }
    }
}

/// A viewer of a Space computer, on the desk that controls it. Dropping it
/// closes the screen on the host.
pub(in crate::remote) struct Viewer {
    pub(in crate::remote) frames: mpsc::Receiver<Frame>,
    typed: mpsc::Sender<String>,
    opened: Arc<Opened>,
    _closing: tokio_util::sync::DropGuard,
}

impl Viewer {
    fn start(opened: Opened) -> Self {
        let opened = Arc::new(opened);
        let (typed, input) = mpsc::channel(512);
        let (output, frames) = mpsc::channel(8);
        let closing = CancellationToken::new();
        tokio::spawn(view(opened.clone(), input, output, closing.clone()));
        Self {
            frames,
            typed,
            opened,
            _closing: closing.drop_guard(),
        }
    }

    /// One message of the viewer's, in order. False ends the viewer: input
    /// is never dropped from the middle, or a key would stay down.
    pub(in crate::remote) fn send(&self, text: String) -> bool {
        self.typed.try_send(text).is_ok()
    }

    /// The file panel of this viewer, answered by the host.
    pub(in crate::remote) fn files(&self) -> Relay {
        let opened = self.opened.clone();
        Relay::over(move |request| -> BoxFuture<'static, Value> {
            let opened = opened.clone();
            Box::pin(async move { opened.files(request).await })
        })
    }
}

/// At most two exchanges are out at once: one the host holds until the
/// screen changes, and one that brings input the moment there is some.
async fn view(
    opened: Arc<Opened>,
    mut input: mpsc::Receiver<String>,
    output: mpsc::Sender<Frame>,
    closing: CancellationToken,
) {
    let route = &opened.route;
    let mut turn = 0u64;
    let mut applied = 0u64;
    let mut early: BTreeMap<u64, (Vec<Part>, bool)> = BTreeMap::new();
    let mut typed: Vec<String> = Vec::new();
    let mut typed_bytes = 0usize;
    let mut flights = FuturesUnordered::<BoxFuture<'_, (u64, Result<Reply, String>)>>::new();
    let mut held: VecDeque<Frame> = VecDeque::new();
    let mut held_bytes = 0usize;
    let mut partial: Vec<u8> = Vec::new();
    let mut slot: Option<Instant> = None;
    let mut over = false;
    'view: loop {
        if over && held.is_empty() {
            break;
        }
        let wanted = !over
            && flights.len() < 2
            && (flights.is_empty() || !typed.is_empty())
            && held_bytes < HELD;
        if wanted && slot.is_none() {
            let Some(remote) = route.remote.upgrade() else {
                break;
            };
            slot = Some(remote.slot());
        }
        tokio::select! {
            biased;
            () = closing.cancelled() => break,
            permit = output.reserve(), if !held.is_empty() => {
                let (Ok(permit), Some(frame)) = (permit, held.pop_front()) else { break };
                held_bytes -= frame.len();
                permit.send(frame);
            }
            Some((number, reply)) = flights.next(), if !flights.is_empty() => {
                let Ok(Reply::Frames { parts, closed }) = reply else { break };
                early.insert(number, (parts, closed));
                while let Some((parts, closed)) = early.remove(&applied) {
                    applied += 1;
                    over |= closed;
                    for part in parts {
                        let Ok(bytes) = STANDARD.decode(&part.data) else { break 'view };
                        if bytes.len() > CHUNK || partial.len() + bytes.len() > MESSAGE {
                            break 'view;
                        }
                        partial.extend_from_slice(&bytes);
                        if !part.last {
                            continue;
                        }
                        let whole = std::mem::take(&mut partial);
                        let frame = if part.binary {
                            Frame::Binary(whole)
                        } else {
                            let Ok(text) = String::from_utf8(whole) else { break 'view };
                            Frame::Text(text)
                        };
                        held_bytes += frame.len();
                        held.push_back(frame);
                    }
                }
            }
            text = input.recv(), if typed_bytes < TYPED && typed.len() < 256 => {
                let Some(text) = text else { break };
                // Counted as it crosses: JSON may spend six bytes on one.
                typed_bytes += serde_json::to_string(&text).map_or(usize::MAX / 2, |json| json.len());
                typed.push(text);
            }
            () = tokio::time::sleep_until(slot.unwrap_or_else(Instant::now)), if wanted => {
                slot = None;
                typed_bytes = 0;
                let call = Call::Exchange {
                    session: opened.session.clone(),
                    turn,
                    input: std::mem::take(&mut typed),
                    wait: WAIT.as_millis() as u64,
                };
                let number = turn;
                turn += 1;
                flights.push(Box::pin(async move {
                    (number, route.screen(call, WITHIN, false).await)
                }));
            }
        }
    }
}

impl Remote {
    /// The earliest the next screen or file request may leave this desk.
    pub(super) fn slot(&self) -> Instant {
        let mut next = lock(&self.compute.pace);
        let now = Instant::now();
        let at = next.filter(|at| *at > now).unwrap_or(now);
        *next = Some(at + PACE);
        at
    }

    /// The Space computer of a teammate of this desk that has one.
    pub(crate) fn space_workload(&self, who: &str) -> Option<String> {
        crate::room::roster(&self.agents().ok()?.log)
            .into_iter()
            .find(|p| p.id == who)?
            .computer?
            .workload
    }

    fn route_of(&self, who: &str) -> Result<Route, String> {
        lock(&self.compute.routes)
            .get(who)
            .cloned()
            .ok_or_else(|| STOPPED.into())
    }

    /// Why a screen that would not open cannot be shown, as one sentence
    /// the viewer shows while it waits. Asking never starts a computer.
    async fn why_closed(self: &Arc<Self>, who: &str, failed: String) -> String {
        if failed == UPDATE_HOST {
            return failed;
        }
        let Some(plan) = self
            .space_workload(who)
            .and_then(|id| self.plan_for(who, &id, false).ok())
        else {
            return DISABLED.into();
        };
        let Some(a) = plan.assignment() else {
            return STOPPED.into();
        };
        match self
            .host_call(&a, who, &plan.id, Action::Inspect, CHECK)
            .await
        {
            Ok(report) => match report.state {
                HostState::Available => STOPPED.into(),
                HostState::InUse => failed,
                state => place::why(state).into(),
            },
            Err(reason) => reason,
        }
    }

    /// Opens the running Space computer's screen for one viewer.
    pub(in crate::remote) async fn open_viewer(
        self: &Arc<Self>,
        who: &str,
    ) -> Result<Viewer, String> {
        let opened = match self.route_of(who) {
            Ok(route) => route.open(true).await,
            Err(reason) => Err(reason),
        };
        match opened {
            Ok(opened) => Ok(Viewer::start(opened)),
            Err(reason) => Err(self.why_closed(who, reason).await),
        }
    }

    /// Serves one viewer of a teammate's Space computer until either end
    /// closes: the phone's sealed socket, a desk window's bridge, or this
    /// desk's own window. `incoming` yields the viewer's text messages, and
    /// `None` for anything that ends it. A screen that cannot open says why
    /// once, as `{"t":"waiting","reason":…}`, and closes.
    pub(crate) async fn serve_viewer<I, O>(
        self: &Arc<Self>,
        who: &str,
        mut incoming: I,
        mut outgoing: O,
    ) where
        I: Stream<Item = Option<String>> + Unpin,
        O: Sink<Frame> + Unpin,
    {
        let mut viewer = match self.open_viewer(who).await {
            Ok(viewer) => viewer,
            Err(reason) => {
                let waiting = json!({"t":"waiting","reason":reason}).to_string();
                let _ = outgoing.send(Frame::Text(waiting)).await;
                return;
            }
        };
        let mut files = viewer.files();
        loop {
            tokio::select! {
                text = incoming.next() => {
                    let Some(Some(text)) = text else { break };
                    if text.len() > viewer_files::MAX_REQUEST {
                        break;
                    }
                    if let Ok(request) = serde_json::from_str::<Value>(&text)
                        && request["type"] == "files"
                    {
                        if let Some(busy) = files.enqueue(request)
                            && outgoing.send(Frame::Text(busy.to_string())).await.is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    if text.len() > 65536 || !viewer.send(text) {
                        break;
                    }
                }
                reply = files.replies.recv() => {
                    let Some(reply) = reply else { break };
                    if outgoing.send(Frame::Text(reply.to_string())).await.is_err() {
                        break;
                    }
                }
                frame = viewer.frames.recv() => {
                    let Some(frame) = frame else { break };
                    if outgoing.send(frame).await.is_err() {
                        break;
                    }
                }
            }
        }
    }

    /// A token that opens one teammate's Space computer screen on this
    /// desk's own door once, within 30 s, for this desk's own window.
    pub fn local_viewer_token(&self, who: &str) -> String {
        lock(&self.compute.viewers).mint(who, crate::remote::bridge::Viewer::Computer)
    }

    /// Spends a token from [`Self::local_viewer_token`] on the teammate it
    /// was minted for, whose computer must be a Space computer.
    pub(crate) fn redeem_local_viewer(&self, token: &str, who: &str) -> bool {
        lock(&self.compute.viewers)
            .redeem(token, who, crate::remote::bridge::Viewer::Computer)
            .is_ok()
            && self.space_workload(who).is_some()
    }

    /// The file at `path` on the teammate's running Space computer, whole.
    pub(crate) async fn space_download(
        self: &Arc<Self>,
        who: &str,
        path: &str,
        limit: u64,
        too_large: impl Fn(Option<u64>) -> String,
    ) -> Result<Vec<u8>, String> {
        let opened = self.route_of(who)?.open(false).await?;
        let mut bytes = Vec::new();
        loop {
            let answer = opened
                .files(
                    json!({"type":"files","id":1,"op":"download","path":path,"offset":bytes.len()}),
                )
                .await;
            if answer["ok"] != true {
                return Err(format!(
                    "The computer would not hand over {path}: {}",
                    answer["error"].as_str().unwrap_or(UNAVAILABLE)
                ));
            }
            let chunk = &answer["result"];
            let size = chunk["size"].as_u64().ok_or(UNAVAILABLE)?;
            if size > limit {
                return Err(too_large(Some(size)));
            }
            let data = chunk["data"]
                .as_str()
                .and_then(|data| STANDARD.decode(data).ok())
                .filter(|data| !data.is_empty() || size == 0)
                .ok_or_else(|| format!("{path} did not arrive whole."))?;
            bytes.extend_from_slice(&data);
            if bytes.len() as u64 > size {
                return Err(format!("{path} did not arrive whole."));
            }
            if chunk["next"].is_null() {
                return if bytes.len() as u64 == size {
                    Ok(bytes)
                } else {
                    Err(format!("{path} did not arrive whole."))
                };
            }
        }
    }

    /// The teammate's running Space computer's screen now, as a PNG.
    pub(crate) async fn space_screenshot(
        self: &Arc<Self>,
        who: &str,
        window: Option<&str>,
        region: Option<[i64; 4]>,
    ) -> Result<Vec<u8>, String> {
        let opened = self.route_of(who)?.open(false).await?;
        let capture = Call::Capture {
            session: opened.session.clone(),
            window: window.map(str::to_owned),
            region,
        };
        let size = match opened.route.screen(capture, WITHIN, true).await? {
            Reply::Size { size } if size <= crate::sent::MAX_BYTES => size as usize,
            Reply::Answer {
                value: Value::String(reason),
            } => return Err(reason),
            _ => return Err(UNAVAILABLE.into()),
        };
        let mut bytes = Vec::with_capacity(size);
        while bytes.len() < size {
            let take = Call::Take {
                session: opened.session.clone(),
                offset: bytes.len() as u64,
            };
            let Reply::Bytes { data } = opened.route.screen(take, WITHIN, true).await? else {
                return Err(UNAVAILABLE.into());
            };
            let data = STANDARD.decode(data).map_err(|_| UNAVAILABLE)?;
            if data.is_empty() || bytes.len() + data.len() > size {
                return Err(UNAVAILABLE.into());
            }
            bytes.extend_from_slice(&data);
        }
        Ok(bytes)
    }
}

#[cfg(all(test, unix))]
impl Route {
    pub(in crate::remote) fn fixture_handle(&self) -> &str {
        &self.handle
    }

    /// Whether this handle still opens a session on its host.
    pub(in crate::remote) async fn fixture_opens(&self) -> Result<(), String> {
        self.open(false).await.map(drop)
    }
}
