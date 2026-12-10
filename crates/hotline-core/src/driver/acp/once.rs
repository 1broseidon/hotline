//! One answer from an ACP agent, outside any teammate: what `goal.refine`
//! asks of an agent the person picked for a teammate not made yet.
//!
//! The agent is started as a look starts it ([`super::models::Spawned`]):
//! its registry launch, the desk's environment plus that launch's own
//! variables, no teammate's grants, keys or servers, in a process group of
//! its own. It runs in an empty folder of the desk's own, one per agent
//! ([`paths::acp_once_dir`]), emptied before and after. `initialize` offers it no capabilities (no
//! file system, no terminal, no `_meta`), `session/new` names no MCP
//! servers and sets no model or mode, so the agent answers on its own
//! default. Every permission it asks for is refused (its one-time "reject"
//! option, else cancelled); a request the client never offered, such as a
//! file read, is answered "method not found" by the SDK. One prompt is
//! sent, the agent's message text in that session is collected, and the
//! session ends with the process. All of it is held to one bound: past it
//! the prompt is cancelled, and the process and everything it started are
//! ended.
//!
//! It is never an agent's first start on this desk and never a download:
//! only an agent the desk would start for a look ([`startable`]) is asked,
//! as the look's launch.
//!
//! Nothing is written to the room, no persona or thread is made, and no
//! folder of the person's is named to the agent. What the agent does with
//! its own configuration (its own MCP servers, hooks, history) is its own,
//! as in any session of it.

use super::models::Spawned;
use super::registry;
use super::session::RawSessionUpdate;
use crate::paths;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    CancelNotification, ClientCapabilities, ContentBlock, InitializeRequest, NewSessionRequest,
    PermissionOptionKind, PromptRequest, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SelectedPermissionOutcome, SessionId, TextContent,
};
use agent_client_protocol::{Agent, ByteStreams, Client};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::time::Instant;

/// The most of the agent's message text kept; past it the rest is dropped.
const MOST_SAID: usize = 64 * 1024;

/// How long a cancelled prompt is given to end before the process is.
const CANCEL_GRACE: Duration = Duration::from_secs(2);

/// How long past the bound the process is given to leave by itself
/// (`Spawned::leave`) before it is ended outright.
const LEAVE_GRACE: Duration = Duration::from_secs(4);

/// What an answer that ran out of time says.
pub(crate) const RAN_OUT: &str = "The agent took too long to answer.";

/// What an agent that wants its own sign-in first says.
pub(crate) const SIGN_IN: &str = "Sign in to this agent first.";

/// What an agent the desk would not start yet says: one from the catalogue
/// no teammate has run on here.
pub(crate) const NOT_YET: &str = "Start a teammate on it first.";

/// The launch to ask `backend_id` with, under the look's own rule
/// ([`super::models::look_if_due`]): an agent Hotline knows by name, or one
/// whose launch (the look's, which never fetches a release) has answered
/// here before. Anything else, a catalogue agent never run here above all,
/// is refused before anything is started or downloaded.
pub(crate) fn startable(root: &Path, backend_id: &str) -> Result<registry::Launch, String> {
    let launch = registry::for_a_look(root, backend_id, registry::launch(root, backend_id)?);
    if registry::named(backend_id) || registry::started_before(root, &launch) {
        Ok(launch)
    } else {
        Err(NOT_YET.to_string())
    }
}

/// One answer from `backend_id` to `prompt`, within `bound`.
pub(crate) async fn answer(
    root: &Path,
    backend_id: &str,
    prompt: &str,
    bound: Duration,
) -> Result<String, String> {
    let backend_id = registry::canonical(backend_id);
    if !super::models::plain_id(backend_id) {
        return Err(format!("There is no agent \"{backend_id}\" on this desk."));
    }
    let launch = startable(root, backend_id)?;
    let deadline = Instant::now() + bound;
    let folder = paths::acp_once_dir(root, backend_id);
    emptied(&folder).map_err(|error| format!("Could not make a folder for the agent: {error}"))?;
    // Past the deadline and the grace, the future is dropped: the process,
    // if it started, is ended with its whole group (`Spawned`'s drop).
    let said = tokio::time::timeout_at(
        deadline + LEAVE_GRACE,
        in_folder(&folder, &launch, prompt, deadline),
    )
    .await
    .unwrap_or_else(|_| Err(RAN_OUT.to_string()));
    // Emptied whatever happened; a folder that will not empty is said in
    // the log, never in place of the answer.
    if let Err(error) = emptied(&folder) {
        eprintln!("[acp] a one-answer folder was not emptied: {error}");
    }
    said
}

/// `folder` there and empty: whatever an earlier answer left in it removed.
fn emptied(folder: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    std::fs::create_dir_all(folder)
}

/// The agent started in `folder`, asked once, and ended.
async fn in_folder(
    folder: &Path,
    launch: &registry::Launch,
    prompt: &str,
    deadline: Instant,
) -> Result<String, String> {
    let mut agent = Spawned::start_in(folder.to_path_buf(), launch)?;
    let said = match agent.pipes() {
        Some(pipes) => converse(pipes, folder.to_path_buf(), prompt, deadline).await,
        None => Err("The agent gave no pipes.".to_string()),
    };
    agent.leave().await;
    said
}

/// What the agent has said in the one session, and which session that is.
#[derive(Default)]
struct Heard {
    session: Option<String>,
    text: String,
}

fn lock<T>(held: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a piece of the agent's own message in the one session; anything
/// else (its thoughts, tool calls, another session's words) is not the
/// answer.
fn hear(heard: &Mutex<Heard>, update: &RawSessionUpdate) {
    let mut heard = lock(heard);
    if heard.session.as_deref() != Some(update.session_id.as_str()) {
        return;
    }
    let piece = &update.update;
    if piece.get("sessionUpdate").and_then(Value::as_str) != Some("agent_message_chunk") {
        return;
    }
    let content = piece.get("content");
    if content.and_then(|c| c.get("type")).and_then(Value::as_str) != Some("text") {
        return;
    }
    let Some(text) = content.and_then(|c| c.get("text")).and_then(Value::as_str) else {
        return;
    };
    let room = MOST_SAID.saturating_sub(heard.text.len());
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    heard.text.push_str(&text[..end]);
}

/// The refusal of a permission: the agent's own one-time reject when it
/// offers one, never a standing one (which an agent may keep in its own
/// settings), else cancelled.
fn refused(request: &RequestPermissionRequest) -> RequestPermissionResponse {
    let reject = request
        .options
        .iter()
        .find(|option| option.kind == PermissionOptionKind::RejectOnce);
    RequestPermissionResponse::new(match reject {
        Some(option) => RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
            option.option_id.clone(),
        )),
        None => RequestPermissionOutcome::Cancelled,
    })
}

/// The conversation, over any pipe: `initialize` offering nothing,
/// `session/new` in `folder` naming no servers, one prompt, its text.
async fn converse(
    transport: ByteStreams<
        impl futures_util::AsyncWrite + Send + 'static,
        impl futures_util::AsyncRead + Send + 'static,
    >,
    folder: PathBuf,
    prompt: &str,
    deadline: Instant,
) -> Result<String, String> {
    let heard = Arc::new(Mutex::new(Heard::default()));
    let hearing = heard.clone();
    let (ready, started) = oneshot::channel();
    let (done, finished) = oneshot::channel::<()>();
    let task = tokio::spawn(
        Client
            .v1()
            .name("Hotline")
            .on_receive_notification(
                move |update: RawSessionUpdate, _cx| {
                    let hearing = hearing.clone();
                    async move {
                        hear(&hearing, &update);
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .on_receive_request(
                async move |request: RequestPermissionRequest, responder, _cx| {
                    responder.respond(refused(&request))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_with(transport, async move |cx: ConnectionTo<Agent>| {
                let _ = ready.send(cx.clone());
                let _ = finished.await;
                Ok(())
            }),
    );
    let asked = async {
        let connection = started
            .await
            .map_err(|_| "The agent's connection ended before it opened.".to_string())?;
        let session = tokio::time::timeout_at(deadline, open(&connection, folder))
            .await
            .unwrap_or_else(|_| Err(RAN_OUT.to_string()))?;
        lock(&heard).session = Some(session.0.to_string());
        ask(&connection, session, prompt, deadline).await?;
        let text = lock(&heard).text.clone();
        if text.trim().is_empty() {
            return Err("The agent gave no answer.".to_string());
        }
        Ok(text)
    }
    .await;
    let _ = done.send(());
    task.abort();
    asked
}

/// `initialize` with no capabilities, then `session/new` in the folder with
/// no servers. A refusal a teammate's start would read as "sign in first"
/// says so.
async fn open(connection: &ConnectionTo<Agent>, folder: PathBuf) -> Result<SessionId, String> {
    connection
        .send_request(
            InitializeRequest::new(ProtocolVersion::V1)
                .client_capabilities(ClientCapabilities::new()),
        )
        .block_task()
        .await
        .map_err(|error| format!("The agent did not start: {error}"))?;
    let opened = connection
        .send_request(NewSessionRequest::new(folder))
        .block_task()
        .await
        .map_err(|error| {
            let said = format!("The agent would not open a session: {error}");
            let failure = crate::driver::failure::Failure::classify(&said, None, "acp_start");
            if failure.kind == crate::driver::failure::Kind::AgentAuth {
                SIGN_IN.to_string()
            } else {
                said
            }
        })?;
    Ok(opened.session_id)
}

/// The one prompt, until the agent ends its turn or the deadline; past it,
/// the turn is cancelled and given a moment to end.
async fn ask(
    connection: &ConnectionTo<Agent>,
    session: SessionId,
    prompt: &str,
    deadline: Instant,
) -> Result<(), String> {
    let turn = connection
        .send_request(PromptRequest::new(
            session.clone(),
            vec![ContentBlock::Text(TextContent::new(prompt))],
        ))
        .block_task();
    tokio::pin!(turn);
    match tokio::time::timeout_at(deadline, &mut turn).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(error)) => Err(format!("The agent did not answer: {error}")),
        Err(_) => {
            let _ = connection.send_notification(CancelNotification::new(session));
            let _ = tokio::time::timeout(CANCEL_GRACE, turn).await;
            Err(RAN_OUT.to_string())
        }
    }
}

#[cfg(test)]
mod tests;
