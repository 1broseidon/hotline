use super::*;
use agent_client_protocol::v1::Responder;
use agent_client_protocol::v1::schema::{
    self as acp, ContentChunk, PermissionOption, PromptResponse, ReadTextFileRequest,
    SessionNotification, SessionUpdate, StopReason, ToolCallId, ToolCallUpdate,
    ToolCallUpdateFields,
};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

/// What the scripted agent saw and was told, in order.
type Seen = Arc<Mutex<Vec<String>>>;

/// How the scripted agent answers its prompt.
#[derive(Clone, Copy)]
enum Script {
    /// Says other things, asks for a permission and a file, then answers.
    Answers,
    /// Never ends its turn until it is cancelled.
    Hangs,
}

/// A scripted agent on the far end of a pipe; the client's end is returned.
fn scripted(
    script: Script,
    seen: &Seen,
) -> ByteStreams<
    tokio_util::compat::Compat<tokio::io::DuplexStream>,
    tokio_util::compat::Compat<tokio::io::DuplexStream>,
> {
    let (client_writer, agent_reader) = tokio::io::duplex(64 * 1024);
    let (agent_writer, client_reader) = tokio::io::duplex(64 * 1024);
    let (on_init, on_new, on_prompt, on_cancel) =
        (seen.clone(), seen.clone(), seen.clone(), seen.clone());
    tokio::spawn(
        Agent
            .v1()
            .name("scripted")
            .on_receive_request(
                async move |request: acp::InitializeRequest, responder, _cx| {
                    let caps = &request.client_capabilities;
                    on_init.lock().unwrap().push(format!(
                        "initialize read={} write={} terminal={} meta={}",
                        caps.fs.read_text_file,
                        caps.fs.write_text_file,
                        caps.terminal,
                        caps.meta.is_some()
                    ));
                    responder.respond(acp::InitializeResponse::new(request.protocol_version))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: acp::NewSessionRequest, responder, _cx| {
                    on_new.lock().unwrap().push(format!(
                        "session/new servers={} empty={}",
                        request.mcp_servers.len(),
                        std::fs::read_dir(&request.cwd).unwrap().next().is_none()
                    ));
                    responder.respond(acp::NewSessionResponse::new(acp::SessionId::new("once")))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_notification(
                async move |_cancel: acp::CancelNotification, _cx| {
                    on_cancel.lock().unwrap().push("cancel".to_string());
                    Ok(())
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .on_receive_request(
                move |request: acp::PromptRequest,
                      responder: Responder<PromptResponse>,
                      cx: ConnectionTo<Client>| {
                    let seen = on_prompt.clone();
                    async move {
                        let said: String = request
                            .prompt
                            .iter()
                            .filter_map(|block| match block {
                                ContentBlock::Text(text) => Some(text.text.clone()),
                                _ => None,
                            })
                            .collect();
                        seen.lock().unwrap().push(format!("prompt {said}"));
                        if matches!(script, Script::Hangs) {
                            // The turn is held open far past any deadline here.
                            cx.spawn(async move {
                                tokio::time::sleep(Duration::from_secs(600)).await;
                                responder.respond(PromptResponse::new(StopReason::EndTurn))
                            })?;
                            return Ok(());
                        }
                        let session = request.session_id.clone();
                        let asking = cx.clone();
                        cx.spawn(async move {
                            let say = |session: &acp::SessionId, update| {
                                asking.send_notification(SessionNotification::new(
                                    session.clone(),
                                    update,
                                ))
                            };
                            let text = |words: &str| {
                                ContentChunk::new(ContentBlock::Text(TextContent::new(words)))
                            };
                            // Another session's words and the agent's thoughts are not the answer.
                            say(
                                &acp::SessionId::new("elsewhere"),
                                SessionUpdate::AgentMessageChunk(text("not this")),
                            )?;
                            say(&session, SessionUpdate::AgentThoughtChunk(text("thinking")))?;
                            let answer = asking
                                .send_request(acp::RequestPermissionRequest::new(
                                    session.clone(),
                                    ToolCallUpdate::new(
                                        ToolCallId::new("c1"),
                                        ToolCallUpdateFields::new(),
                                    ),
                                    vec![
                                        PermissionOption::new(
                                            "always",
                                            "Always allow",
                                            PermissionOptionKind::AllowAlways,
                                        ),
                                        PermissionOption::new(
                                            "once",
                                            "Allow once",
                                            PermissionOptionKind::AllowOnce,
                                        ),
                                        PermissionOption::new(
                                            "never",
                                            "Never",
                                            PermissionOptionKind::RejectAlways,
                                        ),
                                        PermissionOption::new(
                                            "no",
                                            "Deny",
                                            PermissionOptionKind::RejectOnce,
                                        ),
                                    ],
                                ))
                                .block_task()
                                .await?;
                            seen.lock().unwrap().push(match answer.outcome {
                                RequestPermissionOutcome::Selected(picked) => {
                                    format!("permission {}", picked.option_id.0)
                                }
                                _ => "permission cancelled".to_string(),
                            });
                            let read = asking
                                .send_request(ReadTextFileRequest::new(
                                    session.clone(),
                                    "/etc/hosts",
                                ))
                                .block_task()
                                .await;
                            seen.lock()
                                .unwrap()
                                .push(format!("read refused={}", read.is_err()));
                            say(
                                &session,
                                SessionUpdate::AgentMessageChunk(text("Help me plan ")),
                            )?;
                            say(&session, SessionUpdate::AgentMessageChunk(text("trips.")))?;
                            responder.respond(PromptResponse::new(StopReason::EndTurn))
                        })?;
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(ByteStreams::new(
                agent_writer.compat_write(),
                agent_reader.compat(),
            )),
    );
    ByteStreams::new(client_writer.compat_write(), client_reader.compat())
}

/// The one answer is the agent's message in its session, and nothing else:
/// it is offered no capabilities and no servers, runs in an empty folder,
/// and every permission it asks for is refused with its one-time reject,
/// never a standing one, and a file it asks to read is refused.
#[tokio::test]
async fn an_agent_asked_once_is_offered_nothing_and_refused_everything() {
    let seen: Seen = Arc::default();
    let folder = tempfile::tempdir().unwrap();
    let said = converse(
        scripted(Script::Answers, &seen),
        folder.path().to_path_buf(),
        "Rewrite this",
        Instant::now() + Duration::from_secs(10),
    )
    .await;
    assert_eq!(said.as_deref(), Ok("Help me plan trips."));
    assert_eq!(
        *seen.lock().unwrap(),
        [
            "initialize read=false write=false terminal=false meta=false",
            "session/new servers=0 empty=true",
            "prompt Rewrite this",
            "permission no",
            "read refused=true",
        ]
    );
}

/// A permission with no one-time reject is cancelled, never allowed.
#[test]
fn a_permission_with_no_reject_is_cancelled() {
    let request = acp::RequestPermissionRequest::new(
        acp::SessionId::new("once"),
        ToolCallUpdate::new(ToolCallId::new("c1"), ToolCallUpdateFields::new()),
        vec![PermissionOption::new(
            "once",
            "Allow once",
            PermissionOptionKind::AllowOnce,
        )],
    );
    assert!(matches!(
        refused(&request).outcome,
        RequestPermissionOutcome::Cancelled
    ));
}

/// A turn that runs past the deadline is cancelled, and says it ran out.
#[tokio::test]
async fn a_turn_past_its_deadline_is_cancelled() {
    let seen: Seen = Arc::default();
    let folder = tempfile::tempdir().unwrap();
    let said = converse(
        scripted(Script::Hangs, &seen),
        folder.path().to_path_buf(),
        "Rewrite this",
        Instant::now() + Duration::from_millis(300),
    )
    .await;
    assert_eq!(said, Err(RAN_OUT.to_string()));
    // The cancel reaches the agent before the client leaves.
    let cancelled = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        seen.lock().unwrap().iter().any(|line| line == "cancel")
    });
    assert!(cancelled, "{:?}", seen.lock().unwrap());
}

/// An agent that never answers is ended with everything it started, and
/// the folder it ran in is removed, when the bound runs out.
#[cfg(unix)]
#[tokio::test]
async fn an_agent_that_never_answers_is_ended_and_its_folder_removed() {
    let root = tempfile::tempdir().unwrap();
    let pidfile = root.path().join("grandchild.pid");
    let wherefile = root.path().join("where");
    let launch = registry::Launch {
        command: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            format!(
                "pwd > {}; sleep 600 & echo $! > {}; sleep 600",
                wherefile.display(),
                pidfile.display()
            ),
        ],
        env: Vec::new(),
    };
    let folder = scratch().unwrap();
    let ran_in = folder.path().to_path_buf();
    let said = tokio::time::timeout_at(
        Instant::now() + Duration::from_millis(400) + LEAVE_GRACE,
        in_folder(
            folder.path(),
            &launch,
            "Rewrite this",
            Instant::now() + Duration::from_millis(400),
        ),
    )
    .await
    .unwrap_or_else(|_| Err(RAN_OUT.to_string()));
    folder.close().unwrap();
    assert!(said.is_err());
    // It ran in the folder made for it, which is gone now.
    let ran = std::fs::read_to_string(&wherefile).unwrap();
    assert_eq!(
        std::fs::canonicalize(ran.trim()).ok(),
        None,
        "{} is still there",
        ran.trim()
    );
    assert!(
        ran.trim()
            .ends_with(ran_in.file_name().unwrap().to_str().unwrap())
    );
    assert!(!ran_in.exists());
    let pid: i32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let gone = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        // Safety: signal 0 only asks whether the pid exists.
        (unsafe { libc::kill(pid, 0) }) != 0
    });
    assert!(gone, "the hung agent's child {pid} is still running");
}

/// Ids that are not an agent of this desk are refused before anything
/// starts.
#[tokio::test]
async fn an_unknown_agent_is_refused() {
    let root = tempfile::tempdir().unwrap();
    for id in ["../vault", "", "no-such-agent"] {
        let said = answer(root.path(), id, "Rewrite this", Duration::from_secs(5)).await;
        assert!(said.is_err(), "{id:?} was asked");
    }
}
