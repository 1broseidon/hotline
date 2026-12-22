//! The sign-in return, for a desk on another computer (task-612).
//!
//! Signing in to an MCP server from this window when the desk is elsewhere,
//! the desk registers its own loopback, `http://127.0.0.1:<port>/oauth/
//! callback/<id>`, and the provider sends this computer's browser there. On
//! this computer that address is nothing, so the person used to paste it
//! into the window (`McpPasteBack`). Here the app listens on that one port
//! for that one return instead, and the window hands what it caught to the
//! desk through the same `mcp.auth_callback` a paste uses. The desk checks
//! it exactly as it checks a paste; nothing new is trusted.
//!
//! An agent's own login on such a desk (Claude Code's, Codex's) waits on the
//! desk's loopback the same way, and its return is caught the same way and
//! handed over through `backend.auth.return`.
//!
//! The catcher is native, in the app and never the page, and it is narrow on
//! purpose, because a desk names the port and path it opens:
//!
//! - It opens only for an https authorization address that sends the browser
//!   back to this computer's loopback, on an unprivileged port, with a state
//!   of its own (`hotline_room::loopback_return`). For an MCP server that
//!   return is Hotline's own callback, on `127.0.0.1` under
//!   `/oauth/callback/`; for an agent it is that agent's own, from its own
//!   site, as listed. So a desk cannot have the app catch the return of
//!   another program's sign-in, which it wrote the address of itself.
//! - It binds `127.0.0.1`, and `[::1]` with it for a return to `localhost`,
//!   which a browser may take either way: both or neither. It never shares a
//!   port another program or this one already holds (no `SO_REUSEADDR`;
//!   `SO_EXCLUSIVEADDRUSE` on Windows, where that alone does not stop a
//!   second bind), and holds the port against the local desk's browser while
//!   it listens (`listening`).
//! - One at a time, for one sign-in, until one valid return, a cancel, the
//!   window that began it going away, 20 bad requests or ten minutes.
//! - A valid return is a `GET` of exactly the redirect's path, to the
//!   redirect's own host and port, from a top-level page (no `Origin`), with
//!   this sign-in's state, compared in constant time. Only `code`, `state`,
//!   `iss` and `error` are handed on, re-encoded.
//!
//! When the port is taken, nothing listens and the window shows the paste
//! prompt, as before. Whatever holds the port then receives the return, and
//! gains nothing by it: the code is useless without the PKCE verifier,
//! which never leaves the desk.
//!
//! Nothing here logs, keeps or answers with an address, a code or a state.
//! The log says one of five words (`Said`), and every refusal is a fixed
//! sentence.

use crate::desks::Host;
use hotline_core::listening;
use hotline_room::loopback_return::LoopbackReturn;
use serde::Serialize;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// As long as the desk keeps the sign-in waiting (`CALLBACK_DEADLINE` in
/// `hotline-mcp`'s `oauth.rs`).
const LIFETIME: Duration = Duration::from_secs(600);
/// How long a connection has to send its whole request head.
const HEAD_TIME: Duration = Duration::from_secs(5);
const HEAD_BYTES: usize = 8192;
/// Bad requests before the catcher gives up and the window asks for a paste.
const BAD_REQUESTS: usize = 20;
/// Connections read at once. A browser may open a spare one it never uses,
/// so one connection must not hold up the next; more than this are bad.
const OPEN_AT_ONCE: usize = 8;
const WRITE_TIME: Duration = Duration::from_secs(5);
/// How long an answered connection waits for the browser to close first,
/// so the port is not left in `TIME_WAIT` on this side.
const LINGER: Duration = Duration::from_secs(1);
const CALLBACK_PATH: &str = "/oauth/callback/";

/// What the window hears back from `signin_return_begin`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Began {
    /// Listening on the redirect's port: open the browser.
    Ready,
    /// The port is in use on this computer: ask for a paste.
    Taken,
}

/// How a catcher ended. Not `Debug`: one variant carries a code.
#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "lowercase")]
pub(crate) enum Outcome {
    /// The address to hand the desk: the redirect and the four parts.
    Caught {
        #[serde(rename = "callbackUrl")]
        callback_url: String,
    },
    Timeout,
    Closed,
}

/// The five things the catcher ever says to the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    Bound,
    Taken,
    Caught,
    Timeout,
    Closed,
}

impl Said {
    fn word(self) -> &'static str {
        match self {
            Said::Bound => "bound",
            Said::Taken => "taken",
            Said::Caught => "caught",
            Said::Timeout => "timeout",
            Said::Closed => "closed",
        }
    }
}

#[cfg(test)]
static SAID: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn say(said: Said) {
    eprintln!("[signin-return] {}", said.word());
    #[cfg(test)]
    SAID.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(said.word());
}

/// Whose sign-in a return is caught for, which says what it may ask for.
#[derive(serde::Deserialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum Whose {
    /// The desk's own, for an MCP server, which says where it returns: that
    /// must be Hotline's callback on `127.0.0.1`, and the address must send
    /// the browser to exactly it.
    Desk { redirect_uri: String },
    /// An agent's own login on that desk: its own site and its own return,
    /// as listed (`LoopbackReturn::asked_by_agent`).
    Agent { backend_id: String },
}

/// The return `authorization_url` asks for, when `whose` sign-in may ask for
/// it. Every refusal is a fixed sentence that names nothing it was given.
fn expected(authorization_url: &str, whose: &Whose) -> Result<LoopbackReturn, &'static str> {
    match whose {
        Whose::Desk { redirect_uri } => {
            LoopbackReturn::asked_by(authorization_url).filter(|asked| {
                asked.redirect() == *redirect_uri
                    && asked.host == "127.0.0.1"
                    && asked.path.starts_with(CALLBACK_PATH)
                    && asked.path.len() > CALLBACK_PATH.len()
            })
        }
        Whose::Agent { backend_id } => {
            LoopbackReturn::asked_by_agent(authorization_url, backend_id)
        }
    }
    .ok_or("That sign-in does not return to this computer.")
}

/// Only a desk this computer paired with, kept in `desks.json`, signs in
/// through here; this computer's own desk catches its own returns.
fn may_begin(host: &Host, desk_id: &str) -> Result<(), &'static str> {
    if host.pairs_with(desk_id) {
        Ok(())
    } else {
        Err("Only a paired desk signs in through here.")
    }
}

/// `127.0.0.1:port` and nothing else, and never beside a listener already
/// there: without `SO_REUSEADDR` a port another program holds on any address
/// is refused rather than shared.
fn bind_loopback(port: u16) -> std::io::Result<TcpListener> {
    bind_alone(TcpSocket::new_v4()?, (Ipv4Addr::LOCALHOST, port).into())
}

/// `[::1]:port`, the other address `localhost` is, as [`bind_loopback`]
/// binds the first. `None` on a computer with no IPv6, where no browser
/// goes there either.
fn bind_loopback_v6(port: u16) -> std::io::Result<Option<TcpListener>> {
    let Ok(socket) = TcpSocket::new_v6() else {
        return Ok(None);
    };
    match bind_alone(socket, (Ipv6Addr::LOCALHOST, port).into()) {
        Ok(listener) => Ok(Some(listener)),
        Err(error) if error.kind() == std::io::ErrorKind::AddrNotAvailable => Ok(None),
        Err(error) => Err(error),
    }
}

fn bind_alone(socket: TcpSocket, address: SocketAddr) -> std::io::Result<TcpListener> {
    socket.set_reuseaddr(false)?;
    #[cfg(windows)]
    exclusive(&socket)?;
    socket.bind(address)?;
    socket.listen(16)
}

/// Every address the browser may take the return to, or nothing when any is
/// held by another program.
fn bind(expected: &LoopbackReturn) -> std::io::Result<Listeners> {
    let v4 = bind_loopback(expected.port)?;
    let v6 = if expected.host == "localhost" {
        bind_loopback_v6(expected.port)?
    } else {
        None
    };
    Ok(Listeners { v4, v6 })
}

struct Listeners {
    v4: TcpListener,
    v6: Option<TcpListener>,
}

impl Listeners {
    async fn accept(&self) -> std::io::Result<TcpStream> {
        let v6 = async {
            match &self.v6 {
                Some(v6) => v6.accept().await,
                None => std::future::pending().await,
            }
        };
        let (socket, _) = tokio::select! {
            accepted = self.v4.accept() => accepted,
            accepted = v6 => accepted,
        }?;
        Ok(socket)
    }
}

/// Windows lets another program of the same user bind an address and port
/// already bound, unless the first socket asked for it alone; without
/// `SO_REUSEADDR` here that is not enough there.
#[cfg(windows)]
fn exclusive(socket: &TcpSocket) -> std::io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Networking::WinSock::{
        SO_EXCLUSIVEADDRUSE, SOCKET, SOL_SOCKET, setsockopt,
    };
    let raw = usize::try_from(socket.as_raw_socket()).map_err(std::io::Error::other)?;
    let on = 1_i32.to_ne_bytes();
    // SAFETY: `raw` is the open socket `socket` owns for the whole call, and
    // the option is one `BOOL`, the four bytes `on` holds.
    let set = unsafe { setsockopt(SOCKET(raw), SOL_SOCKET, SO_EXCLUSIVEADDRUSE, Some(&on)) };
    if set == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// The app's one catcher, and the sign-in it is for.
#[derive(Default)]
pub(crate) struct Catcher {
    live: Mutex<Option<Live>>,
    /// One begin at a time, so a second waits for the first's port.
    beginning: tokio::sync::Mutex<()>,
}

struct Live {
    login_id: String,
    window: String,
    stop: CancellationToken,
    outcome: Option<oneshot::Receiver<Outcome>>,
    task: JoinHandle<()>,
}

impl Catcher {
    fn lock(&self) -> MutexGuard<'_, Option<Live>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends whatever caught before and starts catching `login_id`'s return,
    /// for the window labelled `window`. `Taken` when the port is in use on
    /// this computer, by this app or anything else; nothing listens then.
    async fn begin(
        &self,
        window: &str,
        login_id: &str,
        authorization_url: &str,
        whose: &Whose,
    ) -> Result<Began, &'static str> {
        let expected = expected(authorization_url, whose)?;
        let _beginning = self.beginning.lock().await;
        self.end().await;
        // One of this app's own listeners, which another program could not
        // share either: the Door, the phone's Remote, a local sign-in.
        if listening::held(expected.port) {
            say(Said::Taken);
            return Ok(Began::Taken);
        }
        let Ok(listener) = bind(&expected) else {
            say(Said::Taken);
            return Ok(Began::Taken);
        };
        self.listen(listener, expected, window, login_id);
        Ok(Began::Ready)
    }

    /// Ends the catcher there is, and waits until its port is free.
    async fn end(&self) {
        let task = self.lock().take().map(|live| {
            live.stop.cancel();
            live.task
        });
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    fn listen(&self, listener: Listeners, expected: LoopbackReturn, window: &str, login_id: &str) {
        let held = listening::hold(expected.port);
        say(Said::Bound);
        let stop = CancellationToken::new();
        let (sender, outcome) = oneshot::channel();
        let task = tokio::spawn(serve(
            listener,
            held,
            Arc::new(expected),
            stop.clone(),
            sender,
        ));
        *self.lock() = Some(Live {
            login_id: login_id.to_string(),
            window: window.to_string(),
            stop,
            outcome: Some(outcome),
            task,
        });
    }

    /// How `login_id`'s catcher ended, once: a second wait, or a wait for a
    /// sign-in this catcher is not for, is `Closed`.
    async fn wait(&self, login_id: &str) -> Outcome {
        let outcome = self
            .lock()
            .as_mut()
            .filter(|live| live.login_id == login_id)
            .and_then(|live| live.outcome.take());
        match outcome {
            Some(outcome) => outcome.await.unwrap_or(Outcome::Closed),
            None => Outcome::Closed,
        }
    }

    fn cancel(&self, login_id: &str) {
        if let Some(live) = self.lock().as_ref()
            && live.login_id == login_id
        {
            live.stop.cancel();
        }
    }

    /// The window that began the catcher closed or reloaded, so nothing
    /// is left to hand its return on.
    pub(crate) fn window_gone(&self, window: &str) {
        if let Some(live) = self.lock().as_ref()
            && live.window == window
        {
            live.stop.cancel();
        }
    }
}

/// Listens until the one valid return, the end of `LIFETIME`, `stop`, or
/// too many bad requests, then closes the port before answering the return,
/// so a second request is refused at connect.
async fn serve(
    listener: Listeners,
    held: listening::Held,
    expected: Arc<LoopbackReturn>,
    stop: CancellationToken,
    sender: oneshot::Sender<Outcome>,
) {
    let deadline = Instant::now() + LIFETIME;
    let mut readers = JoinSet::new();
    let mut bad = 0;
    let ended = loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => break Err(Said::Timeout),
            () = stop.cancelled() => break Err(Said::Closed),
            accepted = listener.accept() => match accepted {
                Ok(socket) if readers.len() < OPEN_AT_ONCE => {
                    readers.spawn(read_return(socket, expected.clone()));
                }
                _ => bad += 1,
            },
            Some(read) = readers.join_next() => match read {
                Ok(Some(caught)) => break Ok(caught),
                _ => bad += 1,
            },
        }
        if bad >= BAD_REQUESTS {
            break Err(Said::Closed);
        }
    };
    drop(listener);
    drop(held);
    readers.abort_all();
    let outcome = match ended {
        Ok((mut socket, callback_url)) => {
            answer(&mut socket, &page()).await;
            say(Said::Caught);
            Outcome::Caught { callback_url }
        }
        Err(said) => {
            say(said);
            if said == Said::Timeout {
                Outcome::Timeout
            } else {
                Outcome::Closed
            }
        }
    };
    let _ = sender.send(outcome);
}

/// One connection: the valid return, kept open for its page, or a bare 404.
async fn read_return(
    mut socket: TcpStream,
    expected: Arc<LoopbackReturn>,
) -> Option<(TcpStream, String)> {
    let head = tokio::time::timeout(HEAD_TIME, read_head(&mut socket)).await;
    let caught = match head {
        Ok(Some(head)) => valid_return(&head, &expected),
        _ => None,
    };
    if let Some(callback_url) = caught {
        return Some((socket, callback_url));
    }
    answer(
        &mut socket,
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    None
}

/// The request head, up to its blank line, or nothing if it is longer than
/// `HEAD_BYTES` or the connection ends first.
async fn read_head(socket: &mut TcpStream) -> Option<Vec<u8>> {
    let mut head = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    loop {
        let read = socket.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        head.extend_from_slice(&chunk[..read]);
        if let Some(end) = head.windows(4).position(|window| window == b"\r\n\r\n") {
            head.truncate(end);
            return Some(head);
        }
        if head.len() > HEAD_BYTES {
            return None;
        }
    }
}

/// The address to hand the desk, if `head` is this sign-in's return.
fn valid_return(head: &[u8], expected: &LoopbackReturn) -> Option<String> {
    let head = std::str::from_utf8(head).ok()?;
    let mut lines = head.split("\r\n");
    let mut request = lines.next()?.split(' ');
    let (method, target, version) = (request.next()?, request.next()?, request.next()?);
    if method != "GET" || !version.starts_with("HTTP/1.") || request.next().is_some() {
        return None;
    }
    let mut hosts = 0;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            hosts += 1;
            if value != format!("{}:{}", expected.host, expected.port) {
                return None;
            }
        } else if name.eq_ignore_ascii_case("origin")
            || (name.eq_ignore_ascii_case("sec-fetch-dest") && value != "document")
        {
            return None;
        }
    }
    if hosts != 1 {
        return None;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    expected.accept(path, query)
}

/// The page the browser shows once the return is caught: fixed, with no
/// part of the request in it, under the desk's own callback page's headers.
fn page() -> String {
    let body =
        hotline_core::mcp::callback_page("Return to Hotline", "You can close this tab.", false);
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        hotline_core::mcp::CALLBACK_CONTENT_SECURITY_POLICY,
        body.len()
    )
}

/// Writes `response`, then lets the browser close first, so this side's
/// port is free again at once.
async fn answer(socket: &mut TcpStream, response: &str) {
    let written = tokio::time::timeout(WRITE_TIME, socket.write_all(response.as_bytes())).await;
    if matches!(written, Ok(Ok(()))) {
        let mut rest = [0_u8; 512];
        let _ = tokio::time::timeout(LINGER, async {
            while matches!(socket.read(&mut rest).await, Ok(read) if read > 0) {}
        })
        .await;
    }
}

/// Starts catching the return of a sign-in this window just started on a
/// paired desk, before the window opens the browser.
#[tauri::command]
pub async fn signin_return_begin(
    window: tauri::WebviewWindow,
    host: tauri::State<'_, Arc<Host>>,
    catcher: tauri::State<'_, Arc<Catcher>>,
    desk_id: String,
    login_id: String,
    authorization_url: String,
    whose: Whose,
) -> Result<Began, String> {
    may_begin(&host, &desk_id)?;
    catcher
        .begin(window.label(), &login_id, &authorization_url, &whose)
        .await
        .map_err(str::to_string)
}

#[tauri::command]
pub async fn signin_return_wait(
    catcher: tauri::State<'_, Arc<Catcher>>,
    login_id: String,
) -> Result<Outcome, String> {
    Ok(catcher.wait(&login_id).await)
}

#[tauri::command]
pub fn signin_return_cancel(catcher: tauri::State<'_, Arc<Catcher>>, login_id: String) {
    catcher.cancel(&login_id);
}

#[cfg(test)]
mod tests;
