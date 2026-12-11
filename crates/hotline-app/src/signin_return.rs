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
//! The catcher is native, in the app and never the page, and it is narrow on
//! purpose, because a desk names the port and path it opens:
//!
//! - It opens only for a redirect shaped like Hotline's own callback, on
//!   `127.0.0.1`, an unprivileged port and a path under `/oauth/callback/`,
//!   and only for an authorization address that sends the browser back to
//!   exactly that redirect with a state of its own. So a desk cannot make
//!   the app listen for another program's sign-in.
//! - It binds `127.0.0.1` alone, never shares a port another program or this
//!   one already holds (no `SO_REUSEADDR`; `SO_EXCLUSIVEADDRUSE` on
//!   Windows, where that alone does not stop a second bind), and holds the
//!   port against the local desk's browser while it listens (`listening`).
//! - One at a time, for one sign-in, until one valid return, a cancel, the
//!   window that began it going away, 20 bad requests or ten minutes.
//! - A valid return is a `GET` of exactly the redirect's path, to
//!   `Host: 127.0.0.1:<port>`, from a top-level page (no `Origin`), with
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
use hotline_room::secret::same_secret;
use serde::Serialize;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use url::Url;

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
const SHORTEST_STATE: usize = 16;
/// The only parts of a return the desk is handed, in this order.
const FORWARDED: [&str; 4] = ["code", "state", "iss", "error"];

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

/// The one return a sign-in waits for, read from what its desk answered.
/// Not `Debug`: it holds the state.
struct Expected {
    port: u16,
    path: String,
    redirect: String,
    state: String,
}

/// Whether `authorization_url` and `redirect_uri` are a sign-in Hotline's
/// desk started, and if so the return to wait for. Every refusal is a fixed
/// sentence that names nothing it was given.
fn expected(authorization_url: &str, redirect_uri: &str) -> Result<Expected, &'static str> {
    const NOT_OURS: &str = "That sign-in does not return to a Hotline desk.";
    let redirect = Url::parse(redirect_uri).map_err(|_| NOT_OURS)?;
    // As the desk writes it, byte for byte: no other spelling of the host,
    // no default port dropped, nothing the parser had to tidy.
    if redirect.as_str() != redirect_uri
        || redirect.scheme() != "http"
        || redirect.host() != Some(url::Host::Ipv4(Ipv4Addr::LOCALHOST))
        || !redirect.username().is_empty()
        || redirect.password().is_some()
        || redirect.query().is_some()
        || redirect.fragment().is_some()
    {
        return Err(NOT_OURS);
    }
    let port = redirect
        .port()
        .filter(|port| *port >= 1024)
        .ok_or(NOT_OURS)?;
    let path = redirect.path();
    if !path.starts_with(CALLBACK_PATH) || path.len() == CALLBACK_PATH.len() {
        return Err(NOT_OURS);
    }

    let authorization = Url::parse(authorization_url).map_err(|_| NOT_OURS)?;
    if authorization.scheme() != "https" || authorization.host().is_none() {
        return Err(NOT_OURS);
    }
    let only = |name: &str| {
        let mut values = authorization
            .query_pairs()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned());
        match (values.next(), values.next()) {
            (Some(value), None) => Some(value),
            _ => None,
        }
    };
    if only("redirect_uri").as_deref() != Some(redirect_uri) {
        return Err(NOT_OURS);
    }
    let state = only("state")
        .filter(|state| state.chars().count() >= SHORTEST_STATE)
        .ok_or(NOT_OURS)?;
    Ok(Expected {
        port,
        path: path.to_string(),
        redirect: redirect_uri.to_string(),
        state,
    })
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
    let socket = TcpSocket::new_v4()?;
    socket.set_reuseaddr(false)?;
    #[cfg(windows)]
    exclusive(&socket)?;
    socket.bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into())?;
    socket.listen(16)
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
        redirect_uri: &str,
    ) -> Result<Began, &'static str> {
        let expected = expected(authorization_url, redirect_uri)?;
        let _beginning = self.beginning.lock().await;
        self.end().await;
        // One of this app's own listeners, which another program could not
        // share either: the Door, the phone's Remote, a local sign-in.
        if listening::held(expected.port) {
            say(Said::Taken);
            return Ok(Began::Taken);
        }
        let Ok(listener) = bind_loopback(expected.port) else {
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

    fn listen(&self, listener: TcpListener, expected: Expected, window: &str, login_id: &str) {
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
    listener: TcpListener,
    held: listening::Held,
    expected: Arc<Expected>,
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
                Ok((socket, _)) if readers.len() < OPEN_AT_ONCE => {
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
    expected: Arc<Expected>,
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
fn valid_return(head: &[u8], expected: &Expected) -> Option<String> {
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
            if value != format!("127.0.0.1:{}", expected.port) {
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
    if !same_secret(path, &expected.path) {
        return None;
    }

    let mut kept: Vec<(&str, String)> = Vec::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let Some(name) = FORWARDED.iter().find(|name| **name == key) else {
            continue;
        };
        if kept.iter().any(|(seen, _)| seen == name) {
            return None;
        }
        kept.push((name, value.into_owned()));
    }
    let value = |name: &str| {
        kept.iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
    };
    if !value("state").is_some_and(|state| same_secret(state, &expected.state)) {
        return None;
    }
    if value("code").is_none() && value("error").is_none() {
        return None;
    }
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for name in FORWARDED {
        if let Some(value) = value(name) {
            query.append_pair(name, value);
        }
    }
    Some(format!("{}?{}", expected.redirect, query.finish()))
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
    redirect_uri: String,
) -> Result<Began, String> {
    may_begin(&host, &desk_id)?;
    catcher
        .begin(window.label(), &login_id, &authorization_url, &redirect_uri)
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
