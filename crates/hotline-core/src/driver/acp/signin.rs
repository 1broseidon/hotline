//! Signing an agent in from its row in the switcher, with no teammate on it.
//!
//! The agent is started exactly as a look starts it ([`models::Spawned`]):
//! its registry launch, the desk's own environment (as every child of the
//! desk has) plus that launch's variables and no teammate's, its own empty
//! look folder, its own process group. Nothing from the wire reaches the process
//! but the agent's id, which must name an installed agent. It is asked to
//! open a session; one that opens means it was signed in already. One that
//! is refused as "sign in first" is signed in by the method [`chosen`] picks
//! from those Hotline runs ([`super::auth::supported`]), by kind: the
//! agent's own sign-in first, its terminal login next, an API key last and
//! only when the key is set:
//!
//! - an Agent method is ACP `authenticate` on that connection (the agent
//!   opens its own login, in the browser), then a session again to confirm;
//! - a Terminal method ends that process and runs the agent's own login in
//!   the private terminal ([`crate::driver::auth::terminal`], unchanged),
//!   then a fresh look to confirm.
//!
//! Confirmed, the offer is kept and the agent no longer reads as wanting
//! sign-in (`cache/acp-models.json`, the look's own file). Hotline stores
//! nothing else: the agent keeps its own login where it always does.
//!
//! One attempt per agent at a time. Cancel, the owning socket closing, five
//! minutes, or the desk's exit end it and the agent's whole process group.
//! Only the desk's own seat starts one (`wire/seat.rs`).

use super::lock;
use super::models::{self, Missed, Spawned};
use super::registry;
use crate::contract::BackendOffer;
use crate::driver::auth::{Attempt, TerminalSize};
use crate::wire::AuthStatus;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    AuthCapabilities, AuthMethod, AuthMethodTerminal, AuthenticateRequest, ClientCapabilities,
    InitializeRequest,
};
use agent_client_protocol::{Agent, ByteStreams, Client};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// How long a sign-in may run, as a teammate's does.
const BOUND: Duration = Duration::from_mins(5);
/// How long the look that confirms a terminal login may take.
const CONFIRM_BOUND: Duration = Duration::from_secs(60);

/// The latest attempt for each agent, by backend id: running, or how it
/// ended, until the next one for that agent replaces it.
static ATTEMPTS: Mutex<BTreeMap<String, Arc<Attempt>>> = Mutex::new(BTreeMap::new());

const NOT_HERE: &str = "That agent is not on this desk.";
const NOT_WANTING: &str = "That agent is not asking to be signed in.";
const NO_START: &str = "The agent did not start. You can try again.";

/// The size a terminal login's PTY takes: the one the switcher's sheet shows
/// it at, kept within what a login can be drawn in; 80 by 24 when unsaid.
pub fn terminal_size((cols, rows): (Option<u16>, Option<u16>)) -> TerminalSize {
    TerminalSize {
        cols: cols.unwrap_or(80).clamp(40, 120),
        rows: rows.unwrap_or(24).clamp(10, 50),
    }
}

/// Starts signing `backend_id` in; its id. `size` is the terminal a terminal
/// login is shown in. `owner` is the asking socket's:
/// it closing ends the attempt. `landed` runs once the sign-in is confirmed,
/// for the desk to draw the teammates at rest on that agent again.
pub fn start(
    root: &Path,
    backend_id: &str,
    size: TerminalSize,
    owner: CancellationToken,
    landed: impl FnOnce() + Send + 'static,
) -> Result<String, String> {
    if !models::plain_id(backend_id) {
        return Err(NOT_HERE.into());
    }
    // Only an agent this desk has run, whose look found it wanting sign-in:
    // the only rows with the key. Sign-in is never the first thing to run
    // an agent (for a catalogue agent, `npx` or `uvx` fetching its package).
    if !models::needing_sign_in(root).contains(backend_id) {
        return Err(NOT_WANTING.into());
    }
    let launch = registry::launch(root, backend_id).map_err(|_| NOT_HERE.to_string())?;
    let attempt = {
        let mut attempts = lock(&ATTEMPTS);
        if attempts.get(backend_id).is_some_and(|was| was.running()) {
            return Err("A sign-in is already running for this agent.".into());
        }
        let attempt = Attempt::new(owner);
        attempts.insert(backend_id.to_string(), attempt.clone());
        attempt
    };
    let id = attempt.id.clone();
    let root = root.to_path_buf();
    let backend_id = backend_id.to_string();
    tokio::spawn(async move {
        let terminal = Mutex::new(None);
        let work = async {
            // No look may start, and later write "sign in first", while the
            // login is under way. A look already under way is let finish.
            let _looking = models::Looking::begin(&backend_id);
            let (launch, pairing) =
                super::codex_path::paired_launch_for(&root, &backend_id, launch).await;
            let offer = sign_in(
                &root,
                &backend_id,
                &launch,
                pairing.as_ref(),
                size,
                &attempt,
                &terminal,
            )
            .await?;
            models::keep_signed_in(&root, &backend_id, offer);
            Ok(())
        };
        let result = supervise(&attempt, work, BOUND).await;
        // A terminal's blocking worker is reaped even when the attempt was
        // cancelled: it watches the same tokens and ends its own group.
        let running = lock(&terminal).take();
        if let Some(task) = running {
            let _ = task.await;
        }
        let ok = result.is_ok();
        attempt.finish(result);
        if ok {
            landed();
        }
    });
    Ok(id)
}

/// Runs `work` until it ends, the attempt is cancelled, its socket closes,
/// or `bound` passes. `work` is dropped before this returns, which ends an
/// agent it started with its group ([`Spawned`]'s drop).
async fn supervise(
    attempt: &Attempt,
    work: impl std::future::Future<Output = Result<(), String>>,
    bound: Duration,
) -> Result<(), String> {
    let mut work = Box::pin(work);
    let result = tokio::select! {
        result = &mut work => result,
        () = attempt.cancel.cancelled() => Err("Sign-in cancelled.".into()),
        () = attempt.owner.cancelled() => Err("Sign-in cancelled when the desktop disconnected.".into()),
        () = tokio::time::sleep(bound) => Err("Sign-in timed out. You can try again.".into()),
    };
    if result.is_err() {
        attempt.cancel.cancel();
    }
    drop(work);
    result
}

/// The sign-in itself, to the offer of the session that confirms it.
async fn sign_in(
    root: &Path,
    backend_id: &str,
    launch: &registry::Launch,
    pairing: Option<&super::codex_path::Pairing>,
    size: TerminalSize,
    attempt: &Arc<Attempt>,
    terminal: &Mutex<Option<JoinHandle<()>>>,
) -> Result<BackendOffer, String> {
    let mut agent = Spawned::start(root, backend_id, launch).map_err(|_| NO_START.to_string())?;
    let pipes = agent.pipes().ok_or(NO_START)?;
    // Whether a key is set, never what it is: in the launch's own variables
    // or the desk's, which the agent inherits.
    let key_set = |name: &str| {
        launch
            .env
            .iter()
            .any(|(set, value)| set == name && !value.is_empty())
            || std::env::var_os(name).is_some_and(|value| !value.is_empty())
    };
    let reached = converse(pipes, agent.folder.clone(), attempt, &key_set).await;
    agent.leave().await;
    let method = match reached? {
        Reached::Opened(offer) => return Ok(offer),
        Reached::Terminal(method) => method,
    };
    attempt.chose("terminal");
    let (tx, rx) = oneshot::channel();
    let cwd = models::look_folder(root, backend_id);
    let login = crate::driver::auth::terminal(launch.clone(), cwd, method, attempt.clone(), size);
    *lock(terminal) = Some(tokio::spawn(async move {
        let _ = tx.send(login.await);
    }));
    rx.await
        .map_err(|_| "The sign-in terminal stopped unexpectedly.".to_string())??;
    match models::look(root, backend_id, launch, pairing, CONFIRM_BOUND).await {
        Ok(offer) => Ok(offer),
        Err(Missed::SignIn) => Err("The agent still wants sign-in. You can try again.".into()),
        Err(Missed::Failed(_)) => Err("Signed in, but the agent did not start. Try again.".into()),
    }
}

/// Where the conversation with the agent got to.
#[derive(Debug)]
enum Reached {
    /// A session opened: signed in, already or by an Agent method.
    Opened(BackendOffer),
    /// Its login is a terminal one, which runs once this process is gone.
    Terminal(AuthMethodTerminal),
}

/// Which of the methods an agent lists the row's Sign in runs, by kind, the
/// agent's own order within each:
///
/// 1. one the agent does itself (an ACP Agent method: its browser or
///    subscription sign-in) that is not an API key;
/// 2. its own login in a terminal (a Terminal method);
/// 3. an Agent method that only takes an API key, and only when the key it
///    names is set (`key_set`): the row takes no key, so one that is not set
///    could only fail.
///
/// ACP v1 says only Agent or Terminal, so an API-key method is known by what
/// it says of itself: `_meta["api-key"]` (codex-acp's, with its provider),
/// or an id or name that says "API key". The key it names is its provider's
/// `<PROVIDER>_API_KEY`; one that names no provider names no key.
pub(super) fn chosen(
    methods: &[AuthMethod],
    key_set: &(dyn Fn(&str) -> bool + Sync),
) -> Option<AuthMethod> {
    methods
        .iter()
        .filter(|method| super::auth::supported(method))
        .filter_map(|method| {
            let rank = match method {
                AuthMethod::Terminal(_) => 1,
                AuthMethod::Agent(agent) => match api_key(agent) {
                    None => 0,
                    Some(Some(name)) if key_set(&name) => 2,
                    Some(_) => return None,
                },
                _ => return None,
            };
            Some((rank, method))
        })
        // The first of the lowest rank: the agent's order within a kind.
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, method)| method.clone())
}

/// For a method that only takes an API key, the variable the key would be
/// in, when the method says whose key it is.
fn api_key(method: &agent_client_protocol::v1::schema::AuthMethodAgent) -> Option<Option<String>> {
    let declared = method.meta.as_ref().and_then(|meta| meta.get("api-key"));
    let said = |text: &str| {
        let text = text.to_ascii_lowercase().replace(['_', ' '], "-");
        text.contains("api-key") || text.contains("apikey")
    };
    if declared.is_none() && !said(&method.id.to_string()) && !said(&method.name) {
        return None;
    }
    let provider = declared
        .and_then(|declared| declared.get("provider"))
        .and_then(serde_json::Value::as_str)
        .filter(|provider| {
            !provider.is_empty()
                && provider
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        });
    Some(provider.map(|provider| {
        format!(
            "{}_API_KEY",
            provider.to_ascii_uppercase().replace('-', "_")
        )
    }))
}

/// ACP with the agent over `transport`: initialize offering terminal
/// sign-in where Hotline runs one, open a session, and when that is refused
/// as "sign in first", sign in by the method [`chosen`] picks.
async fn converse(
    transport: ByteStreams<
        impl futures_util::AsyncWrite + Send + 'static,
        impl futures_util::AsyncRead + Send + 'static,
    >,
    folder: std::path::PathBuf,
    attempt: &Attempt,
    key_set: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Reached, String> {
    let (ready, started) = oneshot::channel();
    let (done, finished) = oneshot::channel::<()>();
    let task = tokio::spawn(Client.v1().name("Hotline").connect_with(
        transport,
        async move |cx: ConnectionTo<Agent>| {
            let _ = ready.send(cx.clone());
            let _ = finished.await;
            Ok(())
        },
    ));
    let talked = async {
        let connection = started.await.map_err(|_| NO_START.to_string())?;
        let initialized = connection
            .send_request(
                InitializeRequest::new(ProtocolVersion::V1).client_capabilities(
                    ClientCapabilities::new()
                        .auth(AuthCapabilities::new().terminal(cfg!(unix)))
                        .meta(super::session::client_meta()),
                ),
            )
            .block_task()
            .await
            .map_err(|_| NO_START.to_string())?;
        match models::open(&connection, folder.clone()).await {
            Ok(offer) => return Ok(Reached::Opened(offer)),
            Err(Missed::SignIn) => {}
            Err(Missed::Failed(_)) => {
                return Err("The agent would not open a session.".into());
            }
        }
        let method = chosen(&initialized.auth_methods, key_set)
            .ok_or("This agent offers no sign-in here.")?;
        match method {
            AuthMethod::Agent(method) => {
                // An API key bills the key, not a subscription: the row says
                // which it signed in with.
                attempt.chose(if api_key(&method).is_some() {
                    "api-key"
                } else {
                    "agent"
                });
                connection
                    .send_request(AuthenticateRequest::new(method.id))
                    .block_task()
                    .await
                    .map_err(|_| "The agent could not sign in. You can try again.".to_string())?;
                models::open(&connection, folder)
                    .await
                    .map(Reached::Opened)
                    .map_err(|_| "Signed in, but the agent still refuses a session.".into())
            }
            AuthMethod::Terminal(method) => Ok(Reached::Terminal(method)),
            _ => Err("This agent offers no sign-in here.".into()),
        }
    }
    .await;
    let _ = done.send(());
    task.abort();
    talked
}

fn attempt(backend_id: &str, id: &str) -> Result<Arc<Attempt>, String> {
    lock(&ATTEMPTS)
        .get(backend_id)
        .filter(|attempt| attempt.id == id)
        .cloned()
        .ok_or_else(|| "That sign-in is no longer available.".into())
}

/// How far the sign-in has got, its terminal output since the last poll.
pub fn poll(backend_id: &str, id: &str) -> Result<AuthStatus, String> {
    Ok(attempt(backend_id, id)?.poll())
}

/// A line typed into its terminal.
pub fn input(backend_id: &str, id: &str, input: &str) -> Result<(), String> {
    attempt(backend_id, id)?.input(input)
}

/// Ends it, and the agent with its group.
pub fn cancel(backend_id: &str, id: &str) -> Result<(), String> {
    attempt(backend_id, id)?.cancel.cancel();
    Ok(())
}

#[cfg(test)]
mod tests;
