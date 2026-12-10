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
/// the desk's folder it ran in is left there and empty, when the bound runs
/// out.
#[cfg(unix)]
#[tokio::test]
async fn an_agent_that_never_answers_is_ended_and_its_folder_emptied() {
    let root = tempfile::tempdir().unwrap();
    let pidfile = root.path().join("grandchild.pid");
    let wherefile = root.path().join("where");
    let launch = registry::Launch {
        command: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            format!(
                "pwd > {}; touch left-behind; sleep 600 & echo $! > {}; sleep 600",
                wherefile.display(),
                pidfile.display()
            ),
        ],
        env: Vec::new(),
    };
    let folder = paths::acp_once_dir(root.path(), "hung-agent");
    // As `answer` runs it: emptied, asked, emptied.
    emptied(&folder).unwrap();
    let said = tokio::time::timeout_at(
        Instant::now() + Duration::from_millis(400) + LEAVE_GRACE,
        in_folder(
            &folder,
            &launch,
            "Rewrite this",
            Instant::now() + Duration::from_millis(400),
        ),
    )
    .await
    .unwrap_or_else(|_| Err(RAN_OUT.to_string()));
    emptied(&folder).unwrap();
    assert!(said.is_err());
    // It ran in the desk's folder for it, under the desk's data, which is
    // there and empty now: what it left is gone.
    let ran = std::fs::read_to_string(&wherefile).unwrap();
    assert_eq!(
        std::fs::canonicalize(ran.trim()).unwrap(),
        std::fs::canonicalize(&folder).unwrap()
    );
    assert!(folder.starts_with(root.path()));
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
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

/// The catalogue's archive for a test agent, and the command it unpacks to.
const ARCHIVE: &str = "https://example.invalid/once-agent.tar.gz";

/// Puts `id` in `root`'s catalogue as an agent shipped as an archive, the
/// way the registry lists one; `on_disk` unpacks its command (a script that
/// would leave a mark if it ever ran).
fn catalogued(root: &Path, id: &str, on_disk: bool) -> PathBuf {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let platform = format!("{os}-{}", std::env::consts::ARCH);
    let catalogue = serde_json::json!({
        "format": 2,
        "fetchedAt": chrono::Utc::now().timestamp_millis(),
        "agents": [{
            "id": id,
            "name": "Once Agent",
            "distribution": {"binary": {platform: {"archive": ARCHIVE, "cmd": "./once-agent"}}},
        }],
    });
    std::fs::create_dir_all(root.join("cache")).unwrap();
    std::fs::write(
        root.join("cache").join("acp-registry.json"),
        catalogue.to_string(),
    )
    .unwrap();
    let release = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(ARCHIVE.as_bytes())[..8]);
    let dir = root.join("acp-agents").join(id).join(release);
    let ran = root.join("it-ran");
    if on_disk {
        std::fs::create_dir_all(&dir).unwrap();
        let command = dir.join("once-agent");
        std::fs::write(&command, format!("#!/bin/sh\ntouch {}\n", ran.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    ran
}

/// A catalogue agent no teammate has run on here is refused, as a look
/// would pass it by: nothing is started, nothing is fetched, no folder is
/// made, whether its command is on disk or not.
#[tokio::test]
async fn a_catalogue_agent_never_run_here_is_refused_and_nothing_starts() {
    for on_disk in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let ran = catalogued(root.path(), "once-agent", on_disk);
        assert!(registry::launch(root.path(), "once-agent").is_ok());
        let said = answer(
            root.path(),
            "once-agent",
            "Rewrite this",
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(said, Err(NOT_YET.to_string()), "on disk: {on_disk}");
        assert!(!ran.exists(), "it was started");
        assert!(!paths::acp_once_dir(root.path(), "once-agent").exists());
        // Not fetched: no release beyond the one put there, if any.
        let fetched = std::fs::read_dir(root.path().join("acp-agents").join("once-agent"))
            .map_or(0, Iterator::count);
        assert_eq!(fetched, usize::from(on_disk));
    }
}

/// Once a launch of it has answered here, the same catalogue agent may be
/// asked, on that launch; an agent Hotline knows by name may be asked
/// without that.
#[tokio::test]
async fn a_catalogue_agent_run_here_before_or_one_known_by_name_may_be_asked() {
    let root = tempfile::tempdir().unwrap();
    catalogued(root.path(), "once-agent", true);
    let launch = registry::launch(root.path(), "once-agent").unwrap();
    registry::mark_started(root.path(), &launch, true);
    assert_eq!(startable(root.path(), "once-agent"), Ok(launch));
    let named = registry::canonical("claude-acp");
    assert!(registry::named(named));
    // Known by name, the look's rule lets it start (when its CLI is here).
    if let Ok(launch) = registry::launch(root.path(), named) {
        assert_eq!(startable(root.path(), named), Ok(launch));
    }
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
