//! The running computer's guide, fetched from the computer itself.
//!
//! Hotline Computer bundles a skill for the release it is and serves it from
//! `state {"action":"guide"}` with its version and a checksum. Hotline never
//! bundles a copy: the desk pins one image tag, but an existing container
//! keeps the release it was made on (see docs/computer.md), so the only
//! guide guaranteed to describe the tools the agent actually has is the one
//! the running computer hands over. It is asked for once, when the computer
//! is granted at session start, and written into the workspace as the
//! `hotline-computer` skill. A computer that cannot answer — an older image
//! without the action, an endpoint that will not open — leaves no skill, and
//! the preamble tells the agent to ask the computer itself.

use super::Ready;
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation};
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use serde_json::{Value, json};
use std::time::Duration;

/// A computer that is healthy answers its own guide in well under this;
/// one that does not is not holding up the teammate's start for longer.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// What a running computer says its guide is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guide {
    pub version: String,
    pub sha256: String,
    pub skill: String,
}

/// Asks the computer at `ready` for its guide.
pub async fn fetch(ready: &Ready) -> Result<Guide, String> {
    tokio::time::timeout(FETCH_TIMEOUT, ask(ready))
        .await
        .map_err(|_| "The computer did not answer for its guide in time.".to_string())?
}

async fn ask(ready: &Ready) -> Result<Guide, String> {
    let client = super::door_client()
        .timeout(FETCH_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())?;
    let transport = StreamableHttpClientTransport::with_client(
        client,
        StreamableHttpClientTransportConfig::with_uri(ready.url.clone())
            .auth_header(ready.token.clone()),
    );
    let service = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("hotline", env!("CARGO_PKG_VERSION")),
    )
    .serve(transport)
    .await
    .map_err(|error| format!("The computer's endpoint did not open: {error}"))?;
    let answered = service
        .call_tool(
            CallToolRequestParams::new("state").with_arguments(
                json!({"action": "guide"})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            ),
        )
        .await;
    service.cancel().await.ok();
    let result = answered.map_err(|error| format!("The computer refused its guide: {error}"))?;
    let text = result
        .content
        .iter()
        .find_map(|block| block.as_text().map(|text| text.text.clone()))
        .unwrap_or_default();
    if result.is_error == Some(true) {
        return Err(format!("The computer refused its guide: {text}"));
    }
    parse(&text)
}

fn parse(text: &str) -> Result<Guide, String> {
    let manifest: Value = serde_json::from_str(text)
        .map_err(|_| "The computer's guide was not the manifest Hotline expects.".to_string())?;
    let field = |name: &str| {
        manifest
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("The computer's guide has no {name}."))
    };
    Ok(Guide {
        version: field("version")?,
        sha256: field("sha256")?,
        skill: field("skill")?,
    })
}

/// A computer a test can grant: `/health` open and `state guide` answering
/// the manifest a real one does, on a loopback port the fake runtime reports.
#[cfg(test)]
pub(crate) mod fake {
    use rmcp::ErrorData;
    use rmcp::handler::server::ServerHandler;
    use rmcp::model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    };
    use rmcp::service::RequestContext;
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    };
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    /// What the desk asked the browser to drop: the saved login's name and
    /// the domains named, in order.
    type Forgotten = Arc<Mutex<Vec<(String, Vec<String>)>>>;

    /// A bearer a request carried, the bearer the container there was made
    /// with then (empty with none there), and the request's path.
    pub(crate) type Presented = (String, String, String);

    /// Where the fake's passkey arming stands: the site, the request a
    /// page parked under it with the person's answer so far, and whether
    /// the browser has since "minted" one.
    #[derive(Clone, Debug)]
    struct FakeArming {
        expires_at: i64,
        rp_id: String,
        ask: Option<(Value, Option<bool>)>,
        minted: bool,
        /// The site the minted credential is for, when a test says it is
        /// not the armed one.
        minted_for: Option<String>,
    }

    /// Every set of secrets the fake was handed through `PUT /secrets`, in
    /// order, so a test can prove what reached the machine and what did
    /// not. A release too old for a guide has no such route.
    /// What the fake computer was handed and where its passkey arming
    /// stands: the record a test reads and drives.
    #[derive(Clone, Default)]
    pub(crate) struct Taken {
        pub(crate) uses: crate::computer::uses::fake::Door,
        sets: Arc<Mutex<Vec<BTreeMap<String, Value>>>>,
        arming: Arc<Mutex<Option<FakeArming>>>,
        /// How many requests pages have parked, so each gets its own id.
        asks: Arc<std::sync::atomic::AtomicUsize>,
        /// Every forget the desk asked for: the saved login's name and the
        /// domains, in order.
        forgotten: Forgotten,
        pub(crate) uploads: Arc<Mutex<Vec<Value>>>,
        pub(crate) pages: Arc<Mutex<Vec<Value>>>,
        pub(crate) login_error: Arc<Mutex<Option<String>>>,
        pub(crate) forget_error: Arc<std::sync::atomic::AtomicBool>,
        /// Held by a test, a poll's answer (read when it arrived) and an
        /// answer's taking wait until it lets go.
        poll_gate: Arc<tokio::sync::RwLock<()>>,
        answer_gate: Arc<tokio::sync::RwLock<()>>,
        polls_seen: Arc<std::sync::atomic::AtomicUsize>,
        answers_seen: Arc<std::sync::atomic::AtomicUsize>,
        /// Every answer is refused with a 409, the request untouched.
        refuse_answers: Arc<std::sync::atomic::AtomicBool>,
        /// How much later than ten minutes an arming says it ends.
        arm_later_ms: Arc<std::sync::atomic::AtomicI64>,
        /// A release from 0.13 booted as one user, or split with its key
        /// proxy down: it says `legacy`.
        pub(crate) legacy: Arc<std::sync::atomic::AtomicBool>,
        /// It attests with a key that is not the one it handed (v2), or not
        /// the bearer (v1).
        pub(crate) forged: Arc<std::sync::atomic::AtomicBool>,
        /// It attests as 0.13.0-rc.2 did (v1), under the bearer, and has no
        /// key door. Unset, it attests as 0.13.0-rc.3 does (v2): with
        /// [`ATTEST_KEY`], which `POST /capabilities/key` hands once.
        pub(crate) v1: Arc<std::sync::atomic::AtomicBool>,
        /// Whether its key was handed out; a test sets it to say something
        /// else took it first.
        pub(crate) key_taken: Arc<std::sync::atomic::AtomicBool>,
        /// How many times `POST /capabilities/key` was asked, by anyone.
        pub(crate) key_asked: Arc<std::sync::atomic::AtomicUsize>,
        /// The version of each set handed over, 1 or 2, beside `sets`.
        forms: Arc<Mutex<Vec<u8>>>,
        /// Every `/sessions` call: the method, the name and the body.
        pub(crate) sessions: Arc<Mutex<Vec<(String, String, Value)>>>,
        /// What `/migration` answers, as a 0.13 computer keeps it; `null`
        /// until a test says the first split boot left something.
        pub(crate) migration: Arc<Mutex<Value>>,
        /// Every answer `POST /migration/answer` was given.
        pub(crate) migration_answers: Arc<Mutex<Vec<Value>>>,
        /// Every bearer a request carried, beside the bearer the container
        /// there then was made with (empty with none there) and the
        /// request's path, in order.
        bearers: Arc<Mutex<Vec<Presented>>>,
        /// Where the scripted runtime keeps the bearer it made the
        /// container with, once a test says the fake is that container:
        /// then it opens to that bearer alone, and each container made is
        /// a new boot, whose key nobody has taken.
        made_with: Arc<Mutex<Option<std::path::PathBuf>>>,
        /// The bearer of the container whose boot the key door is on.
        boot_of: Arc<Mutex<Option<String>>>,
        /// Each new boot's key is taken by something else before the desk
        /// asks for it.
        pub(crate) keys_taken_first: Arc<std::sync::atomic::AtomicBool>,
    }

    /// A PKCS#8 P-256 key, as the virtual authenticator answers one.
    pub(crate) const KEY_BASE64: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgeE7T2PDJPCRfPvTUFvVcQI7KFSDmnKbrRfEjRGbtV9WhRANCAATfeasaWHkMKJ4oCcdDzVX9c2xUUkC7Uiuqu8tS0LXtRJ8pCk+gNSvvqWaB3WgFNn4rvQ8wS1bH+dOjfgZoq2gz";

    impl Taken {
        // Read by the session tests, which drive a scripted runtime and so
        // exist on unix alone.
        #[cfg(unix)]
        pub(crate) fn sets(&self) -> Vec<BTreeMap<String, Value>> {
            self.sets.lock().unwrap().clone()
        }

        /// The form of each set handed over, 1 or 2, in order.
        #[cfg(unix)]
        pub(crate) fn forms(&self) -> Vec<u8> {
            self.forms.lock().unwrap().clone()
        }

        /// From now on the fake is the container the scripted runtime made
        /// last, whose bearer it keeps at `path`: any other bearer is
        /// refused, as a computer refuses one it was not made with.
        #[cfg(unix)]
        pub(crate) fn opens_only_to(&self, path: std::path::PathBuf) {
            *self.made_with.lock().unwrap() = Some(path);
        }

        /// Every bearer presented so far, beside the bearer of the
        /// container there when it was and the path it was presented at.
        #[cfg(unix)]
        pub(crate) fn bearers(&self) -> Vec<Presented> {
            self.bearers.lock().unwrap().clone()
        }

        pub(crate) fn armed(&self) -> Option<String> {
            self.arming
                .lock()
                .unwrap()
                .as_ref()
                .map(|arming| arming.rp_id.clone())
        }

        /// The site asked for a passkey: a request for the armed site waits
        /// for the person from the next poll on. Answers its id, `ask-1`
        /// for the first, so a test can answer it.
        pub(crate) fn ask(&self) -> String {
            let id = format!(
                "ask-{}",
                self.asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
            );
            if let Some(arming) = self.arming.lock().unwrap().as_mut() {
                let rp_id = arming.rp_id.clone();
                arming.ask = Some((
                    json!({
                        "id": id, "rpId": rp_id, "origin": format!("https://{rp_id}"),
                        "rpName": "The site", "userName": "teammate", "userDisplayName": "The teammate",
                        "askedAt": 1_700_000_000_000_i64,
                    }),
                    None,
                ));
            }
            id
        }

        /// The person's answer to the request, as the desk carried it in.
        pub(crate) fn answered(&self) -> Option<bool> {
            self.arming
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|arming| arming.ask.as_ref())
                .and_then(|(_, answer)| *answer)
        }

        /// The page the request was parked on went away, and the request
        /// with it.
        #[cfg(unix)]
        pub(crate) fn page_left(&self) {
            if let Some(arming) = self.arming.lock().unwrap().as_mut() {
                arming.ask = None;
            }
        }

        /// What the desk asked the browser to drop, in order.
        #[cfg(unix)]
        pub(crate) fn forgotten(&self) -> Vec<(String, Vec<String>)> {
            self.forgotten.lock().unwrap().clone()
        }

        /// Something on the computer that holds its bearer answers the
        /// waiting request itself, as `POST /passkeys/registration/answer`
        /// would take it from anyone with the bearer: approved, with no
        /// card answered on the desk.
        #[cfg(unix)]
        pub(crate) fn approve_on_the_computer(&self) {
            if let Some((_, answer)) = self
                .arming
                .lock()
                .unwrap()
                .as_mut()
                .and_then(|arming| arming.ask.as_mut())
            {
                *answer = Some(true);
            }
        }

        /// Something on the computer re-arms it for `rp_id`, in place of
        /// the arming the desk made, as `PUT /passkeys/registration`
        /// would take it from anyone with the bearer.
        #[cfg(unix)]
        pub(crate) fn rearm(&self, rp_id: &str) {
            *self.arming.lock().unwrap() = Some(FakeArming {
                expires_at: crate::session::now_ms() + 10 * 60_000,
                rp_id: rp_id.to_owned(),
                ask: None,
                minted: false,
                minted_for: None,
            });
        }

        /// A site asks for a passkey for `rp_id`, under whatever the
        /// computer is armed for. Answers its id.
        #[cfg(unix)]
        pub(crate) fn ask_for(&self, rp_id: &str) -> String {
            let id = self.ask();
            if let Some((ask, _)) = self
                .arming
                .lock()
                .unwrap()
                .as_mut()
                .and_then(|arming| arming.ask.as_mut())
            {
                ask["rpId"] = json!(rp_id);
                ask["origin"] = json!(format!("https://{rp_id}"));
            }
            id
        }

        /// The browser minted a passkey for `rp_id`, which need not be
        /// the site armed or asked.
        #[cfg(unix)]
        pub(crate) fn mint_for(&self, rp_id: &str) {
            if let Some(arming) = self.arming.lock().unwrap().as_mut() {
                arming.minted = true;
                arming.minted_for = Some(rp_id.to_owned());
            }
        }

        /// Holds every poll's answer until the guard is dropped: the
        /// answer is what the computer said when the poll arrived.
        #[cfg(unix)]
        pub(crate) fn hold_polls(&self) -> tokio::sync::OwnedRwLockWriteGuard<()> {
            self.poll_gate.clone().try_write_owned().expect("not held")
        }

        /// Holds every answer before it is taken, until the guard is dropped.
        #[cfg(unix)]
        pub(crate) fn hold_answers(&self) -> tokio::sync::OwnedRwLockWriteGuard<()> {
            self.answer_gate
                .clone()
                .try_write_owned()
                .expect("not held")
        }

        #[cfg(unix)]
        pub(crate) fn polls_seen(&self) -> usize {
            self.polls_seen.load(std::sync::atomic::Ordering::SeqCst)
        }

        #[cfg(unix)]
        pub(crate) fn answers_seen(&self) -> usize {
            self.answers_seen.load(std::sync::atomic::Ordering::SeqCst)
        }

        /// From now on an arming says it ends `ms` later than ten minutes.
        #[cfg(unix)]
        pub(crate) fn arm_later(&self, ms: i64) {
            self.arm_later_ms
                .store(ms, std::sync::atomic::Ordering::SeqCst);
        }

        /// From now on the computer refuses every answer as not waiting.
        #[cfg(unix)]
        pub(crate) fn refuse_answers(&self) {
            self.refuse_answers
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }

        /// The browser minted a passkey: the next poll answers the
        /// credential. (A real computer mints only under an approved
        /// request; the test decides the order here.)
        pub(crate) fn mint(&self) {
            if let Some(arming) = self.arming.lock().unwrap().as_mut() {
                arming.minted = true;
                arming.minted_for = None;
            }
        }

        /// The credential the fake authenticator mints for `rp_id`, as the
        /// computer answers it: a whole record, kind first.
        pub(crate) fn credential(rp_id: &str) -> Value {
            json!({
                "kind": "passkey", "rpId": rp_id, "credentialId": "AQID",
                "privateKey": KEY_BASE64, "userHandle": "dGVhbW1hdGUtMQ==", "userName": "teammate",
            })
        }
    }

    /// A JSON answer, built by hand: this axum is without its `json` feature.
    fn json_answer(status: axum::http::StatusCode, body: Value) -> axum::response::Response {
        use axum::response::IntoResponse;
        (
            status,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            body.to_string(),
        )
            .into_response()
    }

    /// In front of every route: notes the bearer, and, once a test said
    /// which container the fake is ([`Taken::opens_only_to`]), refuses any
    /// bearer but the one that container was made with. A request with
    /// none (`/health`) passes as it would.
    async fn door(
        axum::extract::State(taken): axum::extract::State<Taken>,
        request: axum::extract::Request,
        next: axum::middleware::Next,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        use std::sync::atomic::Ordering::SeqCst;
        let presented = request
            .headers()
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::to_owned);
        let path = taken.made_with.lock().unwrap().clone();
        let made = path.map(|path| std::fs::read_to_string(path).unwrap_or_default());
        if let Some(made) = &made {
            let mut boot = taken.boot_of.lock().unwrap();
            if boot.as_deref() != Some(made.as_str()) {
                *boot = Some(made.clone());
                taken
                    .key_taken
                    .store(taken.keys_taken_first.load(SeqCst), SeqCst);
            }
        }
        if let Some(presented) = &presented {
            taken.bearers.lock().unwrap().push((
                presented.clone(),
                made.clone().unwrap_or_default(),
                request.uri().path().to_owned(),
            ));
            if made.as_ref().is_some_and(|made| made != presented) {
                return axum::http::StatusCode::UNAUTHORIZED.into_response();
            }
        }
        next.run(request).await
    }

    fn bearer_present(headers: &axum::http::HeaderMap) -> bool {
        headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|bearer| !bearer.is_empty())
    }

    async fn pages(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
    ) -> axum::response::Response {
        if !bearer_present(&headers) {
            return json_answer(axum::http::StatusCode::UNAUTHORIZED, json!({}));
        }
        json_answer(
            axum::http::StatusCode::OK,
            json!({"pages":taken.pages.lock().unwrap().clone()}),
        )
    }

    async fn take_secrets(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
        body: String,
    ) -> axum::http::StatusCode {
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED;
        }
        // The v2 form says so in its type and carries the set inside; the
        // v1 form is the set itself, as an older desk sends it.
        let v2 = headers
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            == Some("application/vnd.hotline.secrets.v2+json");
        let parsed = serde_json::from_str::<Value>(&body).ok().and_then(|body| {
            let set = if v2 {
                (body["v"] == 2 && body["generation"].is_i64()).then(|| body["secrets"].clone())?
            } else {
                body
            };
            serde_json::from_value::<BTreeMap<String, Value>>(set).ok()
        });
        match parsed {
            Some(set) => {
                taken.uses.replace(&set);
                taken.sets.lock().unwrap().push(set);
                taken.forms.lock().unwrap().push(if v2 { 2 } else { 1 });
                axum::http::StatusCode::NO_CONTENT
            }
            None => axum::http::StatusCode::BAD_REQUEST,
        }
    }

    /// The key a v2 fake's boot makes.
    pub(crate) const ATTEST_KEY: [u8; 32] = [0x42; 32];

    /// `POST /capabilities/key`: 404 when the fake attests as v1, else its
    /// key once and a 409 after.
    async fn attest_key(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
    ) -> axum::response::Response {
        use std::sync::atomic::Ordering::SeqCst;
        if !bearer_present(&headers) {
            return json_answer(axum::http::StatusCode::UNAUTHORIZED, json!({}));
        }
        if taken.v1.load(SeqCst) {
            return json_answer(axum::http::StatusCode::NOT_FOUND, json!({}));
        }
        taken.key_asked.fetch_add(1, SeqCst);
        if taken.key_taken.swap(true, SeqCst) {
            return json_answer(axum::http::StatusCode::CONFLICT, json!({}));
        }
        let key = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, ATTEST_KEY);
        json_answer(
            axum::http::StatusCode::OK,
            json!({"v": 2, "boot": "fake-boot", "key": key}),
        )
    }

    /// `GET /capabilities` as a 0.13 computer answers it: split unless
    /// told it booted legacy, as v2 under [`ATTEST_KEY`] (another key when
    /// forged) over the boot, mode, release and nonce, naming what of the
    /// set it holds it cannot keep from its programs: a login for
    /// `localhost`, a key used anywhere but GitHub. As v1, the HMAC of the
    /// boot and the nonce under the bearer it was asked with, or under
    /// another key when forged.
    async fn capabilities(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
        uri: axum::http::Uri,
    ) -> axum::response::Response {
        use hmac::Mac;
        use std::sync::atomic::Ordering::SeqCst;
        let Some(bearer) = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|bearer| !bearer.is_empty())
        else {
            return json_answer(axum::http::StatusCode::UNAUTHORIZED, json!({}));
        };
        let key = if taken.forged.load(SeqCst) {
            "a key that is not the bearer"
        } else {
            bearer
        };
        let nonce = uri
            .query()
            .and_then(|query| {
                query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix("nonce="))
            })
            .unwrap_or_default();
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes()).unwrap();
        mac.update(format!("hotline-broker-v1|fake-boot|{nonce}").as_bytes());
        let attest = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            mac.finalize().into_bytes(),
        );
        let mode = if taken.legacy.load(SeqCst) {
            "legacy"
        } else {
            "split"
        };
        if !taken.v1.load(SeqCst) {
            let attest_key = if taken.forged.load(SeqCst) {
                [0x24; 32]
            } else {
                ATTEST_KEY
            };
            let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&attest_key).unwrap();
            mac.update(
                format!("hotline-broker-v2|fake-boot|{mode}|0.13.0-rc.3|{nonce}").as_bytes(),
            );
            let attest = base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                mac.finalize().into_bytes(),
            );
            let readable: Vec<String> = taken
                .sets
                .lock()
                .unwrap()
                .last()
                .into_iter()
                .flatten()
                .filter(|(_, entry)| {
                    entry["sites"].to_string().contains("localhost")
                        || entry["use"]["origins"].as_array().is_some_and(|origins| {
                            !origins.contains(&json!("https://api.github.com"))
                        })
                })
                .map(|(name, _)| name.clone())
                .collect();
            return json_answer(
                axum::http::StatusCode::OK,
                json!({"version": "0.13.0-rc.3", "boot": "fake-boot", "attest": attest,
                       "protected": {"v": 2, "mode": mode, "loopback": "readable", "other": "readable", "readable": readable}}),
            );
        }
        json_answer(
            axum::http::StatusCode::OK,
            json!({"version": "0.13.0", "boot": "fake-boot", "protected": {"v": 1, "mode": mode}, "attest": attest}),
        )
    }

    /// `GET /migration`: 404 in legacy mode, else the state a test set
    /// (none until one did).
    async fn migration(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
    ) -> axum::response::Response {
        if !bearer_present(&headers) {
            return json_answer(axum::http::StatusCode::UNAUTHORIZED, json!({}));
        }
        if taken.legacy.load(std::sync::atomic::Ordering::SeqCst) {
            return json_answer(axum::http::StatusCode::NOT_FOUND, json!({}));
        }
        let state = taken.migration.lock().unwrap().clone();
        let state = if state.is_null() {
            json!({"state": "none", "at": null, "snapshots": [], "loginsDropped": 0, "sitesCleared": [], "answer": null})
        } else {
            state
        };
        json_answer(axum::http::StatusCode::OK, state)
    }

    /// `POST /migration/answer`, as a 0.13 computer takes it: clean and
    /// delete leave nothing quarantined, so the state is done; keep leaves
    /// the snapshots as they are, still `pending`, with the answer beside.
    async fn migration_answer(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
        body: String,
    ) -> axum::http::StatusCode {
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED;
        }
        let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        if !matches!(
            body["snapshots"].as_str(),
            Some("clean" | "delete" | "keep")
        ) {
            return axum::http::StatusCode::BAD_REQUEST;
        }
        let mut state = taken.migration.lock().unwrap();
        if state["state"] != "pending" {
            return axum::http::StatusCode::CONFLICT;
        }
        if body["snapshots"] != "keep" {
            state["state"] = json!("done");
            state["snapshots"] = json!([]);
        }
        state["answer"] = body["snapshots"].clone();
        taken.migration_answers.lock().unwrap().push(body);
        axum::http::StatusCode::OK
    }

    /// `PUT` and `DELETE /sessions/{name}`, recorded, answered as a 0.13
    /// broker answers them: the share, or what a removal cleared, and 404
    /// for a share the signed-in browser does not have.
    async fn sessions(
        axum::extract::State(taken): axum::extract::State<Taken>,
        method: axum::http::Method,
        axum::extract::Path(name): axum::extract::Path<String>,
        headers: axum::http::HeaderMap,
        body: String,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED.into_response();
        }
        let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        // The shapes the signed-in browser takes: a share's sites a list,
        // its cookies a list and its storage an object by origin; a removal
        // at most a list of domains.
        let shaped = if method == axum::http::Method::PUT {
            body["sites"].is_array()
                && body["cookies"].is_array()
                && body["storage"].as_object().is_some_and(|storage| {
                    storage.iter().all(|(origin, values)| {
                        origin.starts_with("https://") && values.is_object()
                    })
                })
        } else {
            body.is_object() && body.get("domains").is_none_or(Value::is_array)
        };
        if !shaped {
            return axum::http::StatusCode::BAD_REQUEST.into_response();
        }
        let mut sessions = taken.sessions.lock().unwrap();
        // The cookies the share holds now: its last PUT's, unless a DELETE
        // for every domain came after it.
        let shared = sessions
            .iter()
            .rev()
            .find(|(_, held, _)| *held == name)
            .filter(|(verb, _, _)| verb == "PUT")
            .map(|(_, _, share)| share["cookies"].as_array().map_or(0, Vec::len));
        let answer = if method == axum::http::Method::PUT {
            json!({"name": name, "sites": body["sites"], "cookies": body["cookies"].as_array().map_or(0, Vec::len), "storage": 0})
        } else {
            let Some(forgotten) = shared else {
                return json_answer(
                    axum::http::StatusCode::NOT_FOUND,
                    json!({"error": format!("no shared sign-in {name:?}")}),
                );
            };
            json!({"name": name, "domains": body["domains"].as_array().cloned().unwrap_or_default(), "forgotten": forgotten, "closed": 0})
        };
        sessions.push((method.to_string(), name, body));
        json_answer(axum::http::StatusCode::OK, answer)
    }

    async fn arm_passkey(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
        body: String,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED.into_response();
        }
        let rp_id = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|body| body["rpId"].as_str().map(str::to_owned))
            .unwrap_or_default();
        if rp_id.is_empty()
            || !rp_id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
        {
            return json_answer(
                axum::http::StatusCode::BAD_REQUEST,
                json!({"error": format!("{rp_id:?} is not a site for a passkey")}),
            );
        }
        let expires_at = crate::session::now_ms()
            + 10 * 60_000
            + taken.arm_later_ms.load(std::sync::atomic::Ordering::SeqCst);
        *taken.arming.lock().unwrap() = Some(FakeArming {
            expires_at,
            rp_id: rp_id.clone(),
            ask: None,
            minted: false,
            minted_for: None,
        });
        json_answer(
            axum::http::StatusCode::OK,
            json!({"state": "armed", "rpId": rp_id, "expiresAt": expires_at}),
        )
    }

    /// Where the arming stands, as a real computer answers it.
    fn registration_status(arming: Option<&FakeArming>) -> Value {
        let Some(arming) = arming else {
            return json!({"state": "idle"});
        };
        let state = match (arming.minted, &arming.ask) {
            (true, _) => "registered",
            (false, Some((_, None))) => "asked",
            (false, Some((_, Some(true)))) => "approved",
            (false, Some((_, Some(false)))) => "denied",
            (false, None) => "armed",
        };
        let mut status =
            json!({"state": state, "rpId": arming.rp_id, "expiresAt": arming.expires_at});
        if let Some((ask, _)) = &arming.ask {
            status["ask"] = ask.clone();
        }
        if arming.minted {
            status["credential"] =
                Taken::credential(arming.minted_for.as_deref().unwrap_or(&arming.rp_id));
        }
        status
    }

    async fn passkey_registration(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED.into_response();
        }
        taken
            .polls_seen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let answer = registration_status(taken.arming.lock().unwrap().as_ref());
        let _held = taken.poll_gate.read().await;
        json_answer(axum::http::StatusCode::OK, answer)
    }

    async fn answer_passkey(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
        body: String,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED.into_response();
        }
        taken
            .answers_seen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        drop(taken.answer_gate.read().await);
        let body = serde_json::from_str::<Value>(&body).unwrap_or_default();
        let id = body["id"].as_str().unwrap_or_default().to_owned();
        let approved = body["approved"].as_bool().unwrap_or(false);
        if taken
            .refuse_answers
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return json_answer(
                axum::http::StatusCode::CONFLICT,
                json!({"error": "no passkey request with that id is waiting for an answer"}),
            );
        }
        let mut guard = taken.arming.lock().unwrap();
        let waiting = guard
            .as_mut()
            .and_then(|arming| arming.ask.as_mut())
            .filter(|(ask, _)| ask["id"] == id);
        let Some((_, answer)) = waiting else {
            return json_answer(
                axum::http::StatusCode::CONFLICT,
                json!({"error": "no passkey request with that id is waiting for an answer"}),
            );
        };
        *answer = Some(approved);
        if !approved {
            *guard = None;
        }
        json_answer(
            axum::http::StatusCode::OK,
            registration_status(guard.as_ref()),
        )
    }

    async fn disarm_passkey(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
    ) -> axum::http::StatusCode {
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED;
        }
        *taken.arming.lock().unwrap() = None;
        axum::http::StatusCode::NO_CONTENT
    }

    async fn forget_login(
        axum::extract::State(taken): axum::extract::State<Taken>,
        axum::extract::Path(name): axum::extract::Path<String>,
        headers: axum::http::HeaderMap,
        body: String,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED.into_response();
        }
        let domains: Vec<String> = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|body| serde_json::from_value(body["domains"].clone()).ok())
            .unwrap_or_default();
        if taken.forget_error.load(std::sync::atomic::Ordering::SeqCst) {
            return json_answer(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                json!({"error":"cookie-sentinel-273"}),
            );
        }
        let count = domains.len();
        taken
            .forgotten
            .lock()
            .unwrap()
            .push((name.clone(), domains.clone()));
        json_answer(
            axum::http::StatusCode::OK,
            json!({"name": name, "domains": domains, "forgotten": count, "kept": 0}),
        )
    }

    async fn upload_login(
        axum::extract::State(taken): axum::extract::State<Taken>,
        headers: axum::http::HeaderMap,
        body: String,
    ) -> axum::http::StatusCode {
        if !bearer_present(&headers) {
            return axum::http::StatusCode::UNAUTHORIZED;
        }
        let Ok(value) = serde_json::from_str(&body) else {
            return axum::http::StatusCode::BAD_REQUEST;
        };
        taken.uploads.lock().unwrap().push(value);
        axum::http::StatusCode::OK
    }

    /// The one file the fake's home holds, at `/home/agent/report.txt`.
    pub(crate) const FILE_BODY: &[u8] = b"quarterly numbers\n";

    /// `GET /files/download`, as a real computer answers it: the file
    /// itself, or a refusal in JSON.
    async fn download(
        headers: axum::http::HeaderMap,
        uri: axum::http::Uri,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        if !bearer_present(&headers) {
            return json_answer(
                axum::http::StatusCode::UNAUTHORIZED,
                json!({"error": "unauthorized"}),
            );
        }
        let path = reqwest::Url::parse(&format!("http://computer{uri}"))
            .ok()
            .and_then(|url| {
                url.query_pairs()
                    .find(|(key, _)| key == "path")
                    .map(|(_, value)| value.into_owned())
            });
        if path.as_deref() != Some("/home/agent/report.txt") {
            // What a real one says of a path it cannot resolve.
            return json_answer(
                axum::http::StatusCode::BAD_REQUEST,
                json!({"error": "path must be under /home/agent/"}),
            );
        }
        (
            [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
            FILE_BODY,
        )
            .into_response()
    }

    /// A small picture, as `capture` returns one: a PNG.
    fn screen_png() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbImage::from_pixel(8, 6, image::Rgb([40, 90, 200]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    /// Whether a release has the door that takes a login back: 0.8.1 and
    /// later do.
    fn has_logins_door(version: &str) -> bool {
        let mut parts = version
            .split('.')
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let (major, minor, patch) = (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        );
        (major, minor, patch) >= (0, 8, 1)
    }

    /// Whether a release asks the person before a passkey is made, and so
    /// has the answer door: 0.9 and later do.
    fn has_answer_door(version: &str) -> bool {
        let mut parts = version
            .split('.')
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        (major, minor) >= (0, 9)
    }

    /// Whether a release's download door takes the token as a header, the
    /// way the desk sends it: 0.7 and later do. 0.6's took it only in the
    /// address, and nothing before had the door.
    fn has_download_door(version: &str) -> bool {
        let mut parts = version
            .split('.')
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        (major, minor) >= (0, 7)
    }

    /// Whether a release's `capture` has the `image` mode, a picture with
    /// no tree: 0.10 and later do.
    fn has_image_capture(version: &str) -> bool {
        let mut parts = version
            .split('.')
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        (major, minor) >= (0, 10)
    }

    /// Whether a release can split its users and says so at
    /// `/capabilities`: 0.13 and later do.
    fn has_capabilities(version: &str) -> bool {
        let mut parts = version
            .split('.')
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        (major, minor) >= (0, 13)
    }

    /// Whether a release has the passkey door: 0.8 and later do.
    fn has_passkeys(version: &str) -> bool {
        let mut parts = version
            .split('.')
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        (major, minor) >= (0, 8)
    }

    /// The skill text a release `version` would serve, with the placeholder
    /// filled the way Hotline Computer's own build fills it.
    pub(crate) fn skill_of(version: &str) -> String {
        format!(
            "---\nname: hotline-computer\ndescription: Operate a Hotline Computer through its MCP tools.\n---\n\nThis guide ships with Hotline Computer {version}.\n"
        )
    }

    #[derive(Clone)]
    struct FakeComputer {
        /// The release this fake is; `None` is an older image whose `state`
        /// has no `guide` action.
        version: Option<String>,
        taken: Taken,
    }

    impl ServerHandler for FakeComputer {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
        }

        async fn list_tools(
            &self,
            _request: Option<PaginatedRequestParams>,
            _context: RequestContext<rmcp::RoleServer>,
        ) -> Result<ListToolsResult, ErrorData> {
            let schema = json!({"type":"object","properties":{"action":{"type":"string"}}});
            let schema = Arc::new(schema.as_object().cloned().unwrap());
            Ok(ListToolsResult::with_all_items(vec![
                Tool::new("state", "Computer state.", schema.clone()),
                Tool::new("capture", "See the screen.", schema),
            ]))
        }

        async fn call_tool(
            &self,
            request: CallToolRequestParams,
            context: RequestContext<rmcp::RoleServer>,
        ) -> Result<CallToolResponse, ErrorData> {
            let bearer = context
                .extensions
                .get::<axum::http::request::Parts>()
                .and_then(|parts| parts.headers.get(axum::http::header::AUTHORIZATION))
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("Bearer "))
                .unwrap_or("");
            let action = request
                .arguments
                .as_ref()
                .and_then(|arguments| arguments.get("action"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let window = request
                .arguments
                .as_ref()
                .and_then(|arguments| arguments.get("window"))
                .and_then(Value::as_str);
            let mode = request
                .arguments
                .as_ref()
                .and_then(|arguments| arguments.get("mode"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let answered = match (&self.version, action) {
                _ if bearer.is_empty() => {
                    CallToolResult::error(vec![ContentBlock::text("no bearer token")])
                }
                // What an older release says of a mode it does not have.
                _ if request.name == "capture"
                    && mode == "image"
                    && !self.version.as_deref().is_some_and(has_image_capture) =>
                {
                    CallToolResult::error(vec![ContentBlock::text(
                        r#"capture: unknown action "image" (one of: ["tree", "png"])"#,
                    )])
                }
                _ if request.name == "capture" => match window {
                    Some(wanted) if wanted != "Editor" => {
                        CallToolResult::error(vec![ContentBlock::text(format!(
                            "no window is {wanted:?}; the windows are 1 \"Editor\""
                        ))])
                    }
                    _ => CallToolResult::success(vec![
                        ContentBlock::image(
                            base64::Engine::encode(&base64::prelude::BASE64_STANDARD, screen_png()),
                            "image/png",
                        ),
                        ContentBlock::text("8x6 image; 1 px = 1 screen px"),
                    ]),
                },
                (Some(_), "login_load") if self.taken.login_error.lock().unwrap().is_some() => {
                    CallToolResult::error(vec![ContentBlock::text(
                        self.taken.login_error.lock().unwrap().clone().unwrap(),
                    )])
                }
                (Some(_), "login_load") => {
                    CallToolResult::success(vec![ContentBlock::text("loaded")])
                }
                (Some(version), "guide") => {
                    let skill = skill_of(version);
                    let manifest = json!({
                        "version": version,
                        "build": {"channel": "release", "revision": "fixture"},
                        "sha256": format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(skill.as_bytes())),
                        "skill": skill,
                        "catalog": {},
                    });
                    CallToolResult::success(vec![ContentBlock::text(manifest.to_string())])
                }
                _ => CallToolResult::error(vec![ContentBlock::text(format!(
                    "state: unknown action {action}"
                ))]),
            };
            Ok(answered.into())
        }
    }

    /// Serves a computer on a loopback port and answers the port. `version`
    /// is the release it claims; `None` is an image too old to have a guide.
    pub(crate) async fn serve(version: Option<&str>) -> u16 {
        serve_taking(version).await.0
    }

    /// The same, with the record of every set of secrets handed to it. An
    /// image too old for a guide is too old for `/secrets` as well, and
    /// answers 404 there the way a real one does.
    pub(crate) async fn serve_taking(version: Option<&str>) -> (u16, Taken) {
        let taken = Taken::default();
        let computer = FakeComputer {
            version: version.map(str::to_owned),
            taken: taken.clone(),
        };
        let service: StreamableHttpService<FakeComputer, LocalSessionManager> =
            StreamableHttpService::new(
                move || Ok(computer.clone()),
                Arc::new(LocalSessionManager::default()),
                StreamableHttpServerConfig::default(),
            );
        let mut app = axum::Router::new()
            .route("/health", axum::routing::get(|| async { "ok" }))
            .nest_service("/mcp", service);
        if version.is_some_and(has_download_door) {
            app = app.route("/files/download", axum::routing::get(download));
        }
        if version.is_some() {
            app = app
                .route("/secrets", axum::routing::put(take_secrets))
                .route("/files", axum::routing::post(upload_login));
        }
        if version.is_some_and(has_passkeys) {
            app = app.route(
                "/passkeys/registration",
                axum::routing::put(arm_passkey)
                    .get(passkey_registration)
                    .delete(disarm_passkey),
            );
        }
        if version.is_some_and(has_answer_door) {
            app = app.route(
                "/passkeys/registration/answer",
                axum::routing::post(answer_passkey),
            );
        }
        if version.is_some_and(has_logins_door) {
            app = app.route("/logins/{name}", axum::routing::delete(forget_login));
        }
        if version.is_some_and(has_capabilities) {
            app = app
                .route("/capabilities", axum::routing::get(capabilities))
                .route("/capabilities/key", axum::routing::post(attest_key))
                .route(
                    "/sessions/{name}",
                    axum::routing::put(sessions).delete(sessions),
                )
                .route("/migration", axum::routing::get(migration))
                .route(
                    "/signin/pending",
                    axum::routing::get(crate::computer::uses::fake::pending),
                )
                .route("/migration/answer", axum::routing::post(migration_answer));
        }
        if version == Some("0.11.2") || version.is_some_and(has_capabilities) {
            app = app
                .route("/pages", axum::routing::get(pages))
                .route(
                    "/secrets/uses",
                    axum::routing::get(crate::computer::uses::fake::held),
                )
                .route(
                    "/secrets/uses/answer",
                    axum::routing::post(crate::computer::uses::fake::answer),
                );
        }
        let app = app
            .layer(axum::middleware::from_fn_with_state(taken.clone(), door))
            .with_state(taken.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (port, taken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_guide_is_the_release_the_computer_says_it_is() {
        let port = fake::serve(Some("0.9.1")).await;
        let ready = Ready::new(format!("http://127.0.0.1:{port}/mcp"), "fixture-token");
        let guide = fetch(&ready).await.expect("the fake answers");
        assert_eq!(guide.version, "0.9.1");
        assert_eq!(guide.skill, fake::skill_of("0.9.1"));
        assert_eq!(guide.sha256.len(), 64);
    }

    #[tokio::test]
    async fn an_older_image_without_the_action_is_a_sentence_not_a_skill() {
        let port = fake::serve(None).await;
        let ready = Ready::new(format!("http://127.0.0.1:{port}/mcp"), "fixture-token");
        let refused = fetch(&ready).await.unwrap_err();
        assert!(refused.contains("unknown action guide"), "{refused}");
    }

    #[test]
    fn a_manifest_missing_its_skill_is_refused_by_name() {
        let refused = parse(r#"{"version":"0.9.1","sha256":"abc"}"#).unwrap_err();
        assert_eq!(refused, "The computer's guide has no skill.");
        assert!(parse("not json").is_err());
    }
}
