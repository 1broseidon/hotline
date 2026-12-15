//! The ordinary computer lease stays on Home. Only a validated MCP
//! message crosses the link. The container bearer and address never do.
//!
//! A request, and an answer of up to [`BODY`], cross in one packet, as
//! they did before answers had parts. A larger answer (a full screen as a
//! picture, a file read as base64) stays on the host inside the running
//! computer's entry, and the controller takes it in parts of [`PART`], so
//! the teammate is answered what a computer on its own desk would answer.
use super::*;
use axum::http::{HeaderMap, Method, StatusCode, header};
use base64::engine::general_purpose::STANDARD;
use std::sync::Weak;
use tokio::time::Instant;

/// The most one packet carries: a whole request, or a whole answer.
const BODY: usize = 640 * 1024;
/// A part of a larger answer, as a screen's or a file's parts are bounded.
const PART: usize = screen::CHUNK;
/// The largest answer that crosses at all.
const ANSWER: usize = screen::MESSAGE;
/// Answers one running computer keeps for their controller at once.
const KEPT: usize = 4;
/// An answer nobody took a part of for this long is forgotten.
const IDLE: Duration = Duration::from_secs(45);
/// How long the host has to hand over one part.
const FETCH: Duration = Duration::from_secs(35);
const TOO_LARGE: &str = "The computer’s answer was over 16 MB, more than crosses between desks at once. Ask for less, or have it saved to a file.";
const UPDATE_CONTROLLER: &str = "The computer’s answer was too large for the desk this teammate lives on. That desk needs a Hotline update to take it.";
const CROWDED: &str = "The computer has too many large answers waiting to cross between desks. Try again in a moment.";
const LARGE_REQUEST: &str =
    "That request is over 640 KB, more than a Space computer takes at once.";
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
    /// Set when `data` is only the first part of the answer. Absent from
    /// every answer that fits one packet, so those read as they always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rest: Option<Rest>,
}

/// The answer the host keeps, and its whole size in bytes.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rest {
    answer: String,
    size: u64,
}

struct Kept {
    bytes: Arc<[u8]>,
    touched: Instant,
}

/// The large answers of one running computer still crossing to its
/// controller. They end with the entry that holds them.
#[derive(Clone, Default)]
pub(super) struct Answers(Arc<Mutex<HashMap<String, Kept>>>);

impl Answers {
    /// Keeps `bytes` and answers their first part, or nothing when as many
    /// as may wait are waiting. Expiry happens here and in [`Self::part`],
    /// never on a timer.
    fn keep(&self, bytes: Vec<u8>) -> Option<(Rest, String)> {
        let mut kept = lock(&self.0);
        let now = Instant::now();
        kept.retain(|_, answer| answer.touched + IDLE > now);
        if kept.len() >= KEPT {
            return None;
        }
        let rest = Rest {
            answer: Uuid::new_v4().to_string(),
            size: bytes.len() as u64,
        };
        let first = STANDARD.encode(&bytes[..PART.min(bytes.len())]);
        kept.insert(
            rest.answer.clone(),
            Kept {
                bytes: bytes.into(),
                touched: now,
            },
        );
        Some((rest, first))
    }

    /// The part of a kept answer that starts at `offset`. The part that
    /// reaches the end is the last thing the answer is kept for.
    pub(super) fn part(&self, answer: &str, offset: u64) -> Result<Response, String> {
        let mut kept = lock(&self.0);
        let now = Instant::now();
        kept.retain(|_, answer| answer.touched + IDLE > now);
        let held = kept.get_mut(answer).ok_or(OFFLINE)?;
        let from = usize::try_from(offset)
            .ok()
            .filter(|from| *from < held.bytes.len())
            .ok_or(DENIED)?;
        let to = held.bytes.len().min(from + PART);
        let data = STANDARD.encode(&held.bytes[from..to]);
        held.touched = now;
        if to == held.bytes.len() {
            kept.remove(answer);
        }
        Ok(Response {
            status: 200,
            session: None,
            events: false,
            data,
            rest: None,
        })
    }

    /// How many answers wait, and their bytes together.
    #[cfg(test)]
    pub(super) fn waiting(&self) -> (usize, usize) {
        let kept = lock(&self.0);
        (kept.len(), kept.values().map(|a| a.bytes.len()).sum())
    }
}

/// What the teammate is told in place of an answer that cannot cross, in
/// the shape its request expects: a tool's failed result, or an error.
fn refusal(request: Option<&Value>, reason: &str) -> Vec<u8> {
    let id = request.map_or(Value::Null, |request| request["id"].clone());
    let told = if request.is_some_and(|request| request["method"] == "tools/call") {
        json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":reason}],"isError":true}})
    } else {
        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":reason}})
    };
    told.to_string().into_bytes()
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
        if !close && body.len() > BODY {
            let request = crate::computer::gate::unique_keys(body)
                .then(|| serde_json::from_slice::<Value>(body).ok())
                .flatten();
            return axum::response::Response::builder()
                .header(header::CONTENT_TYPE, "application/json")
                .body(refusal(request.as_ref(), LARGE_REQUEST).into())
                .map_err(|_| OFFLINE.into());
        }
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
        let mut bytes = STANDARD.decode(&response.data).map_err(|_| OFFLINE)?;
        let Some(rest) = response.rest else {
            if bytes.len() > BODY {
                return Err(OFFLINE.into());
            }
            return reply
                .body(axum::body::Body::from(bytes))
                .map_err(|_| OFFLINE.into());
        };
        let size = usize::try_from(rest.size)
            .ok()
            .filter(|size| *size <= ANSWER && *size > bytes.len())
            .ok_or(OFFLINE)?;
        if bytes.len() != PART || !crate::hands::uuid(&rest.answer) {
            return Err(OFFLINE.into());
        }
        while bytes.len() < size {
            // Paced with this desk's screens and files, under the rate the
            // host reads this link at, so the teammate's other tools and
            // other teammates' are not held behind one large answer.
            if self.assignment.controller != self.assignment.host {
                tokio::time::sleep_until(remote.slot()).await;
            }
            let action = Action::Rest {
                handle: self.handle.clone(),
                answer: rest.answer.clone(),
                offset: bytes.len() as u64,
            };
            let part = remote
                .host_call(&self.assignment, &self.who, &self.id, action, FETCH)
                .await?;
            self.live()?;
            let part = STANDARD
                .decode(part.payload.ok_or(OFFLINE)?.data)
                .map_err(|_| OFFLINE)?;
            if part.is_empty() || part.len() > PART || bytes.len() + part.len() > size {
                return Err(OFFLINE.into());
            }
            bytes.extend_from_slice(&part);
        }
        reply
            .body(axum::body::Body::from(bytes))
            .map_err(|_| OFFLINE.into())
    }
}

impl Remote {
    /// `parts` is where an answer larger than one packet waits, when the
    /// controller takes answers in parts. An answer that cannot cross is
    /// replaced by a sentence saying so, never by silence: a teammate told
    /// that a desk did not answer would repeat work that was done.
    pub(super) async fn forward_computer(
        &self,
        ready: &Ready,
        packet: Packet,
        parts: Option<&Answers>,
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
        let mut asked = None;
        let mut request = if packet.close && data.is_empty() && packet.session.is_some() {
            client.delete(&ready.url)
        } else if !packet.close {
            let validated = asked.insert(checked(&data)?);
            client
                .post(&ready.url)
                .header(header::CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(validated).map_err(|_| DENIED)?)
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
        let told = |session, reason: &str| Response {
            status: 200,
            session,
            events: false,
            data: STANDARD.encode(refusal(asked.as_ref(), reason)),
            rest: None,
        };
        let mut body = Vec::new();
        while let Some(chunk) = reply.chunk().await.map_err(|_| UNAVAILABLE)? {
            if body.len().saturating_add(chunk.len()) > ANSWER {
                return Ok(told(session, TOO_LARGE));
            }
            body.extend_from_slice(&chunk);
        }
        if body.len() <= BODY {
            return Ok(Response {
                status: status.as_u16(),
                session,
                events,
                data: STANDARD.encode(body),
                rest: None,
            });
        }
        let Some(parts) = parts else {
            return Ok(told(session, UPDATE_CONTROLLER));
        };
        let Some((rest, data)) = parts.keep(body) else {
            return Ok(told(session, CROWDED));
        };
        Ok(Response {
            status: status.as_u16(),
            session,
            events,
            data,
            rest: Some(rest),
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

#[cfg(all(test, unix))]
impl Remote {
    /// How many large answers the running computer keeps for its
    /// controller, and their bytes together.
    pub(in crate::remote) fn answers_waiting(&self, workload: &str) -> (usize, usize) {
        lock(&self.compute.running)
            .get(workload)
            .map_or((0, 0), |running| running.answers.waiting())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desk from before answers had parts reads and writes exactly these
    /// bytes, so an answer that fits one packet must stay them.
    #[test]
    fn an_answer_that_fits_one_packet_is_the_bytes_it_always_was() {
        let small = Response {
            status: 200,
            session: Some("s".into()),
            events: true,
            data: "QQ==".into(),
            rest: None,
        };
        let before = r#"{"status":200,"session":"s","events":true,"data":"QQ=="}"#;
        assert_eq!(serde_json::to_string(&small).unwrap(), before);
        assert!(
            serde_json::from_str::<Response>(before)
                .unwrap()
                .rest
                .is_none()
        );
        let asked = Action::Request {
            handle: "h".into(),
            packet: Packet {
                close: false,
                session: None,
                version: None,
                data: String::new(),
            },
        };
        assert_eq!(
            serde_json::to_string(&asked).unwrap(),
            r#"{"action":"request","handle":"h","packet":{"close":false,"session":null,"version":null,"data":""}}"#
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_is_kept_while_its_parts_are_taken_and_forgotten_once_they_are_not() {
        let answers = Answers::default();
        let (kept, first) = answers.keep(vec![7; PART * 3]).unwrap();
        assert_eq!(STANDARD.decode(first).unwrap().len(), PART);
        // Each part taken is what keeps it, however long ago it was made.
        for _ in 0..3 {
            tokio::time::advance(IDLE / 2 + Duration::from_secs(1)).await;
            assert!(answers.part(&kept.answer, PART as u64).is_ok());
        }
        assert_eq!(answers.waiting(), (1, PART * 3));
        tokio::time::advance(IDLE).await;
        assert!(answers.part(&kept.answer, PART as u64).is_err());
        assert_eq!(answers.waiting(), (0, 0));
        // A request that is no tool call is refused as an error, not a result.
        let refused: Value = serde_json::from_slice(&refusal(None, "why")).unwrap();
        assert_eq!(refused["error"]["message"], "why");
    }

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
