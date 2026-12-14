//! The ordinary computer lease stays on Home. Only a validated MCP
//! message crosses the link. The container bearer and address never do.
use super::*;
use axum::http::{HeaderMap, Method, StatusCode, header};
use base64::engine::general_purpose::STANDARD;
use std::sync::Weak;

const BODY: usize = 640 * 1024;
const SESSION: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Packet {
    close: bool,
    session: Option<String>,
    version: Option<String>,
    data: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Response {
    status: u16,
    session: Option<String>,
    events: bool,
    data: String,
}

#[derive(Clone)]
pub(crate) struct Route {
    pub(super) remote: Weak<Remote>,
    pub(super) assignment: Authority,
    pub(super) generation: u64,
    pub(super) who: String,
    pub(super) id: String,
    pub(super) handle: String,
}

fn safe_header(value: Option<&str>) -> Result<Option<String>, String> {
    value
        .map(|v| {
            if v.is_empty()
                || v.len() > 160
                || !v
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-~=".contains(&c))
            {
                Err(DENIED.into())
            } else {
                Ok(v.to_owned())
            }
        })
        .transpose()
}

fn selected(headers: &HeaderMap, key: &str) -> Result<Option<String>, String> {
    if headers.get_all(key).iter().count() > 1 {
        return Err(DENIED.into());
    }
    safe_header(
        headers
            .get(key)
            .map(|h| h.to_str().map_err(|_| DENIED))
            .transpose()?,
    )
}

fn checked(body: &[u8]) -> Result<Value, String> {
    if body.len() > BODY || !crate::computer::gate::unique_keys(body) {
        return Err(DENIED.into());
    }
    let request: Value = serde_json::from_slice(body).map_err(|_| DENIED)?;
    if request["jsonrpc"] != "2.0"
        || !matches!(
            request["method"].as_str(),
            Some(
                "initialize"
                    | "ping"
                    | "notifications/initialized"
                    | "notifications/cancelled"
                    | "tools/list"
                    | "tools/call"
                    | "resources/list"
                    | "resources/templates/list"
                    | "prompts/list"
            )
        )
    {
        return Err(DENIED.into());
    }
    Ok(request)
}

impl Route {
    /// Exactly this admission, plan and link generation, as they stand now.
    pub(super) fn live(&self) -> Result<Arc<Remote>, String> {
        let remote = self.remote.upgrade().ok_or(OFFLINE)?;
        remote.authority(&self.assignment, true)?;
        let plan = remote.plan_for(&self.who, &self.id, true)?;
        if plan.assignment().as_ref() != Some(&self.assignment)
            || remote.host_generation(&self.assignment)? != self.generation
        {
            return Err(OFFLINE.into());
        }
        Ok(remote)
    }

    /// Exactly this admission, running instance and link generation. An
    /// old job handle cannot be adopted by a reconnected desk.
    pub(crate) async fn dispatch(
        &self,
        method: &Method,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<axum::response::Response, String> {
        let remote = self.live()?;
        let close = method == Method::DELETE;
        if !close {
            checked(body)?;
        }
        if body.len() > BODY || (close && !body.is_empty()) {
            return Err(DENIED.into());
        }
        let packet = Packet {
            close,
            session: selected(headers, SESSION)?,
            version: selected(headers, VERSION)?,
            data: STANDARD.encode(body),
        };
        let answer = remote
            .host_call(
                &self.assignment,
                &self.who,
                &self.id,
                Action::Request {
                    handle: self.handle.clone(),
                    packet,
                },
                Duration::from_secs(125),
            )
            .await?;
        self.live()?;
        let response = answer.payload.ok_or(OFFLINE)?;
        let status = StatusCode::from_u16(response.status).map_err(|_| OFFLINE)?;
        if !(status.is_success() || status.is_client_error() || status.is_server_error()) {
            return Err(OFFLINE.into());
        }
        let mut reply = axum::response::Response::builder().status(status).header(
            header::CONTENT_TYPE,
            if response.events {
                "text/event-stream"
            } else {
                "application/json"
            },
        );
        if let Some(s) = safe_header(response.session.as_deref())? {
            reply = reply.header(SESSION, s);
        }
        let bytes = STANDARD.decode(&response.data).map_err(|_| OFFLINE)?;
        if bytes.len() > BODY {
            return Err(OFFLINE.into());
        }
        reply
            .body(axum::body::Body::from(bytes))
            .map_err(|_| OFFLINE.into())
    }
}

impl Remote {
    pub(super) async fn forward_computer(
        &self,
        ready: &Ready,
        packet: Packet,
    ) -> Result<Response, String> {
        if self.compute.client.get().is_none() {
            let client = crate::computer::door_client()
                .no_proxy()
                .timeout(Duration::from_secs(120))
                .build()
                .map_err(|_| OFFLINE)?;
            let _ = self.compute.client.set(client);
        }
        let client = self.compute.client.get().ok_or(OFFLINE)?;
        let data = STANDARD.decode(&packet.data).map_err(|_| DENIED)?;
        let mut request = if packet.close && data.is_empty() && packet.session.is_some() {
            client.delete(&ready.url)
        } else if !packet.close {
            let validated = checked(&data)?;
            client
                .post(&ready.url)
                .header(header::CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(&validated).map_err(|_| DENIED)?)
        } else {
            return Err(DENIED.into());
        };
        if let Some(s) = safe_header(packet.session.as_deref())? {
            request = request.header(SESSION, s);
        }
        if let Some(v) = safe_header(packet.version.as_deref())? {
            request = request.header(VERSION, v);
        }
        let mut reply = request
            .bearer_auth(&ready.token)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .send()
            .await
            .map_err(|_| UNAVAILABLE)?;
        let status = reply.status();
        if !(status.is_success() || status.is_client_error() || status.is_server_error()) {
            return Err(UNAVAILABLE.into());
        }
        let session = selected(reply.headers(), SESSION)?;
        let events = reply
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.starts_with("text/event-stream"));
        let mut body = Vec::new();
        while let Some(chunk) = reply.chunk().await.map_err(|_| UNAVAILABLE)? {
            if body.len().saturating_add(chunk.len()) > BODY {
                return Err(UNAVAILABLE.into());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Response {
            status: status.as_u16(),
            session,
            events,
            data: STANDARD.encode(body),
        })
    }

    pub(super) fn host_generation(&self, a: &Authority) -> Result<u64, String> {
        if a.controller == a.host {
            return Ok(0);
        }
        self.compute_peer(&a.host, &a.root)
    }

    pub(super) async fn host_call(
        self: &Arc<Self>,
        a: &Authority,
        who: &str,
        id: &str,
        action: Action,
        within: Duration,
    ) -> Result<Report, String> {
        self.authority(a, true)?;
        let generation = self.host_generation(a)?;
        let call = async {
            if a.controller == a.host {
                let cancel = CancellationToken::new();
                let _guard = cancel.clone().drop_guard();
                return self.host_request(a, who, id, action, cancel).await;
            }
            let op = Uuid::new_v4().to_string();
            let data = json!({
                "jsonrpc": "2.0",
                "id": op,
                "method": "hotline/computer",
                "params": Demand { authority: a.clone(), action }
            });
            let mut answer = self
                .link_registry()?
                .desk_request(&a.host.desk, generation, who, id, data)
                .await
                .map_err(|e| match e {
                    CallError::Refused(s) => match s.as_str() {
                        STORAGE => STORAGE,
                        DENIED => DENIED,
                        NO_HOST => NO_HOST,
                        _ => UNAVAILABLE,
                    },
                    _ => OFFLINE,
                })?;
            if answer["jsonrpc"] != "2.0" || answer["id"] != op {
                return Err(UNAVAILABLE.into());
            }
            serde_json::from_value(answer["result"].take()).map_err(|_| UNAVAILABLE.to_owned())
        };
        let result = tokio::time::timeout(within, call)
            .await
            .map_err(|_| OFFLINE)??;
        self.authority(a, true)?;
        if generation != self.host_generation(a)? {
            return Err(OFFLINE.into());
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_unbounded_body_second_method_or_header_crosses_a_host_route() {
        assert!(checked(br#"{"jsonrpc":"2.0","method":"tools/list","id":1}"#).is_ok());
        assert!(
            checked(br#"{"jsonrpc":"2.0","method":"tools/list","method":"tools/call"}"#).is_err()
        );
        assert!(checked(br#"{"jsonrpc":"2.0","method":"hotline/computer"}"#).is_err());
        assert!(checked(&vec![b' '; BODY + 1]).is_err());
        assert!(safe_header(Some("session\r\nother")).is_err());
        assert!(safe_header(Some("ok_15.2")).is_ok());
    }
}
