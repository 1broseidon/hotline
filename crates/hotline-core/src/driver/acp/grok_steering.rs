//! Grok Build's unified CLI accepts text while its prompt is running.
//! An idle interjection can start work, so this is never a way to send a
//! background note. The caller admits input only during an open prompt.

use super::{Agent, ConnectionTo, Delivery, STEER_REPLY, SessionId, Value, acp};

/// The unified CLI reports its version in the handshake metadata, without
/// an agentInfo. Older Grok and Cursor binaries share this backend ID.
pub(super) fn supports(initialized: &acp::InitializeResponse) -> bool {
    // Grok can run an accepted interjection after session/cancel. Stop
    // has to close that session and later resume it before the next prompt.
    let session = &initialized.agent_capabilities.session_capabilities;
    if session.close.is_none() || session.resume.is_none() {
        return false;
    }
    let version = initialized
        .meta
        .as_ref()
        .and_then(|meta| meta.get("agentVersion"))
        .and_then(Value::as_str)
        .and_then(|version| semver::Version::parse(version).ok());
    version.is_some_and(|v| v.major == 2 && v >= semver::Version::new(2, 0, 15))
        && initialized
            .agent_capabilities
            .meta
            .as_ref()
            .and_then(|meta| meta.get("x.ai/capabilities"))
            .is_some_and(Value::is_object)
}

pub(super) async fn interject(
    connection: &ConnectionTo<Agent>,
    session_id: &SessionId,
    text: &str,
) -> Delivery {
    let Ok(request) = agent_client_protocol::UntypedMessage::new(
        "_x.ai/interject",
        serde_json::json!({ "sessionId": session_id, "text": text }),
    ) else {
        return Delivery::Refused;
    };
    match tokio::time::timeout(STEER_REPLY, connection.send_request(request).block_task()).await {
        // Grok 2.0.15 queues the line for the running agent's next step.
        // Replaying that line as a fresh prompt would deliver it twice.
        Ok(Ok(reply)) => match reply.pointer("/result/status").and_then(Value::as_str) {
            Some("queued") => Delivery::Accepted,
            Some("refused" | "rejected") => Delivery::Refused,
            _ => Delivery::Uncertain,
        },
        Ok(Err(error)) => Delivery::from_error(error.code),
        Err(_) => Delivery::Uncertain,
    }
}
