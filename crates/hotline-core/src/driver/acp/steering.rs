//! The open prompts share a turn. A correction may have its own RPC,
//! but never gets a second transcript, permission lifetime or end marker.

use super::*;
use futures_util::stream::FuturesOrdered;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Steering {
    Extension,
    Antigravity,
    Grok,
}

pub(super) enum Delivery {
    Accepted,
    /// agy answers the previous RPC when it takes the next prompt. The
    /// last prompt carries the actual stop reason and usage.
    Prompt(Box<acp::PromptResponse>),
    /// The adapter rejected the request before the model could read it.
    Refused,
    Unsupported,
    Uncertain,
}

impl Steering {
    pub(super) fn offered(backend: &str, init: &acp::InitializeResponse) -> Option<Self> {
        if init
            .meta
            .as_ref()
            .and_then(|meta| meta.get("steering"))
            .and_then(|value| value.get("supported"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            return Some(Self::Extension);
        }
        match backend {
            antigravity::ANTIGRAVITY
                if init.agent_info.as_ref().is_some_and(|info| {
                    info.name == "Antigravity ACP Server"
                        && semver::Version::parse(&info.version)
                            .is_ok_and(|v| v.major == 1 && v >= semver::Version::new(1, 5, 27))
                }) =>
            {
                Some(Self::Antigravity)
            }
            grok_build::GROK_BUILD if grok_steering::supports(init) => Some(Self::Grok),
            _ => None,
        }
    }

    fn deliver<'a>(
        self,
        connection: &'a ConnectionTo<Agent>,
        session: &'a SessionId,
        line: Line,
        over: &'a CancellationToken,
    ) -> impl Future<Output = (Line, Delivery)> + 'a {
        // Count only prompts already on the wire as keeping agy alive.
        // Waiting for the first poll can let its previous prompt finish
        // before this one has even been sent.
        let prompt = (self == Self::Antigravity).then(|| {
            connection.send_request(PromptRequest::new(
                session.clone(),
                operator_blocks(&line.0, &line.1),
            ))
        });
        async move {
            let delivery = if let Some(prompt) = prompt {
                // A prompt can stay open for the entire turn. An acknowledgement
                // timeout here would replay an instruction already being followed.
                match prompt.block_task().await {
                    Ok(response) => Delivery::Prompt(Box::new(response)),
                    Err(error) => Delivery::from_error(error.code),
                }
            } else if over.is_cancelled() {
                Delivery::Refused
            } else if self == Self::Grok {
                grok_steering::interject(connection, session, &line.0).await
            } else {
                extension(connection, session, &line.0, &line.1).await
            };
            (line, delivery)
        }
    }
}

impl Delivery {
    pub(super) fn from_error(code: agent_client_protocol::ErrorCode) -> Self {
        match acp::ErrorCode::from(code) {
            acp::ErrorCode::MethodNotFound => Self::Unsupported,
            acp::ErrorCode::InvalidRequest
            | acp::ErrorCode::InvalidParams
            | acp::ErrorCode::AuthRequired
            | acp::ErrorCode::ResourceNotFound => Self::Refused,
            _ => Self::Uncertain,
        }
    }
}

pub(super) async fn prompt(
    live: &Live,
    connection: &ConnectionTo<Agent>,
    session: SessionId,
    blocks: Vec<ContentBlock>,
    opened: oneshot::Sender<()>,
) -> Result<acp::PromptResponse, agent_client_protocol::Error> {
    let primary = connection
        .send_request(PromptRequest::new(session.clone(), blocks))
        .block_task();
    tokio::pin!(primary);
    let method = *lock(&live.steerable);
    let (admit, mut lines) = mpsc::unbounded_channel();
    let stop = CancellationToken::new();
    if method.is_some() {
        *lock(&live.steering) = Some(Lane {
            admit,
            grok_interjected: false,
            stop: stop.clone(),
        });
    }
    if live.cancelled.load(Ordering::SeqCst) {
        lock(&live.steering).take();
        let _ = opened.send(());
        let _ = connection.send_notification(CancelNotification::new(session));
        return primary.await;
    }
    let _ = opened.send(());
    let Some(method) = method else {
        return primary.await;
    };

    // Poll the primary first on every pass, including after compaction. A
    // separate sender task could start a fresh prompt after the agent went idle.
    let over = CancellationToken::new();
    let mut answer = None;
    let mut waiting = None;
    let mut pending = FuturesOrdered::new();
    let mut blocked = false;
    let mut follow_up = None;
    let mut refused = Vec::new();
    loop {
        let can_send = !blocked
            && (method == Steering::Antigravity || (answer.is_none() && pending.is_empty()));
        tokio::select! {
            biased;
            () = stop.cancelled() => {
                if live.grok_closed.load(Ordering::SeqCst) {
                    return close_grok(live, connection, session.clone()).await;
                }
                // agy can answer the original prompt with end_turn just
                // as Stop cancels the correction that took its place.
                if answer.is_some() {
                    return Ok(acp::PromptResponse::new(acp::StopReason::Cancelled));
                }
                let mut stopped = primary.await?;
                if method == Steering::Antigravity && !pending.is_empty() {
                    stopped.stop_reason = acp::StopReason::Cancelled;
                }
                return Ok(stopped);
            }
            response = &mut primary, if answer.is_none() => {
                if method != Steering::Antigravity || response.is_err() {
                    over.cancel();
                    blocked = true;
                    live.settle_permissions();
                }
                answer = Some(response);
            }
            Some((line, delivery)) = pending.next(), if !pending.is_empty() => {
                let line: Line = line;
                // agy may already have acted on a later correction. Replaying
                // an earlier one then would undo the person's newer direction.
                if !refused.is_empty() && matches!(delivery, Delivery::Accepted | Delivery::Prompt(_) | Delivery::Uncertain) {
                    refused.clear();
                    live.emit(Update::Notice {
                        level: NoticeLevel::Warn,
                        text: "Antigravity rejected an earlier message. A later correction was already sent, so Hotline left the earlier one in chat without retrying it.".into(),
                    }).await;
                }
                match delivery {
                    Delivery::Accepted | Delivery::Prompt(_) => {
                        if let Delivery::Prompt(response) = delivery {
                            follow_up = Some(response);
                        }
                        lock(&live.history).push(operator_fact(&line.0, &line.1));
                    }
                    Delivery::Uncertain => {
                        // A missing receipt cannot prove that the agent did
                        // nothing. Never silently replay a possible side effect.
                        blocked = true;
                        live.emit(Update::Notice {
                            level: NoticeLevel::Warn,
                            text: "The agent didn’t confirm your follow-up. Check what it did before sending that message again.".into(),
                        }).await;
                    }
                    Delivery::Refused | Delivery::Unsupported => {
                        if matches!(delivery, Delivery::Unsupported) {
                            *lock(&live.steerable) = None;
                            lock(&live.session).info.capabilities.active_input = false;
                            live.publish_info();
                        }
                        blocked = true;
                        refused.push(line);
                    }
                }
            }
            () = live.compaction_settled(), if can_send && waiting.is_some() => {
                if let Some(line) = waiting.take() {
                    // agy can answer the preceding prompt on each correction. Let
                    // subsequent prompts through and record replies in order.
                    pending.push_back(method.deliver(connection, &session, line, &over));
                }
            }
            Some(line) = lines.recv(), if can_send && waiting.is_none() => {
                waiting = Some(line);
            }
        }
        if blocked {
            lines.close();
        }
        if pending.is_empty()
            && let Some(response) = answer.take()
        {
            lines.close();
            lock(&live.steering).take();
            if live.grok_closed.load(Ordering::SeqCst) {
                return close_grok(live, connection, session.clone()).await;
            }
            refused.extend(waiting);
            while let Ok(line) = lines.try_recv() {
                refused.push(line);
            }
            if !live.cancelled.load(Ordering::SeqCst) {
                lock(&live.unconsumed).extend(refused);
            }
            return response.map(|mut reply| {
                if let Some(last) = follow_up
                    && reply.stop_reason == acp::StopReason::EndTurn
                {
                    reply.stop_reason = last.stop_reason;
                    reply.usage = last.usage.or(reply.usage);
                }
                reply
            });
        }
    }
}

/// The advertised method is also safe to use for an autonomous note:
/// it explicitly asks an idle agent to refuse.
pub(super) async fn extension(
    connection: &ConnectionTo<Agent>,
    session_id: &SessionId,
    text: &str,
    attachments: &[Attachment],
) -> Delivery {
    let Ok(request) = agent_client_protocol::UntypedMessage::new(
        STEERING_METHOD,
        serde_json::json!({
            "sessionId": session_id,
            "prompt": operator_blocks(text, attachments),
            "_meta": { "steering": { "idleBehavior": "promptRequired" } },
        }),
    ) else {
        return Delivery::Refused;
    };
    match tokio::time::timeout(STEER_REPLY, connection.send_request(request).block_task()).await {
        Ok(Ok(reply)) => match reply.get("outcome").and_then(Value::as_str) {
            Some("injected") => Delivery::Accepted,
            Some("startedNewTurn") => {
                let _ = connection.send_notification(CancelNotification::new(session_id.clone()));
                Delivery::Refused
            }
            Some("promptRequired") => Delivery::Refused,
            _ => Delivery::Uncertain,
        },
        Ok(Err(error)) => Delivery::from_error(error.code),
        Err(_) => Delivery::Uncertain,
    }
}

/// Grok Build 2.0.15 answers cancel, then starts a fresh inference on the
/// interjection. Close alone discards it and leaves the session resumable.
async fn close_grok(
    live: &Live,
    connection: &ConnectionTo<Agent>,
    session: SessionId,
) -> Result<acp::PromptResponse, agent_client_protocol::Error> {
    let closed = connection
        .send_request(acp::CloseSessionRequest::new(session))
        .block_task();
    if !matches!(
        tokio::time::timeout(Duration::from_secs(5), closed).await,
        Ok(Ok(_))
    ) {
        live.fail(None);
        live.emit(Update::Notice {
            level: NoticeLevel::Warn,
            text: "Grok didn’t confirm it stopped. Check the task before trying again.".into(),
        })
        .await;
    }
    Ok(acp::PromptResponse::new(acp::StopReason::Cancelled))
}
