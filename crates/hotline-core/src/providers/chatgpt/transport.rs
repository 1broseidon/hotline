//! The transport under one turn's ChatGPT model: what every request of the
//! turn carries besides what Rig wrote, and what it keeps from the answers.
//!
//! - **The turn's routing token.** The ChatGPT backend names a turn's
//!   sticky route in an `x-codex-turn-state` response header; the Codex CLI
//!   keeps the first one it is given and sends it back on every later request
//!   of the same turn, and never into the next turn (`ModelClientSession` in
//!   openai/codex `codex-rs/core/src/client.rs`: a fresh `OnceLock` per turn,
//!   set from the SSE response header in `codex-api/src/sse/responses.rs`,
//!   sent by `build_responses_headers`). A model is built for one turn
//!   ([`crate::driver::rig`]'s `Turn::run`), so the token lives here and dies
//!   with the turn.
//! - **The route.** `session-id` is the header the backend routes its prompt
//!   cache by. Rig sends the request's cache key there; a helper's requests
//!   route by the session that started it instead ([`super::Link::route`]).
//! - **The connection.** A streamed request goes over the session's
//!   WebSocket ([`super::socket`]) when it can, and over HTTP otherwise.
//! - **The credential.** Every attempt to send a request is signed afresh
//!   ([`Signer`]): one after the first is reauthorized against the login the
//!   first went on, never sent for another account, and never sent at all
//!   once that login is revoked.

use super::super::outgoing::Outgoing;
use super::socket::{self, Origins, Sent, Socket};
use bytes::Bytes;
use rig::http_client::{self, HttpClientExt, LazyBody, MultipartForm, StreamingResponse};
use std::sync::{Arc, OnceLock};
use tokio_util::sync::CancellationToken;

/// The header a turn's routing token comes back in and goes out in.
pub(crate) const TURN_STATE: &str = "x-codex-turn-state";

/// The header ChatGPT routes its prompt cache by.
pub(crate) const SESSION_ID: &str = "session-id";

#[derive(Clone)]
pub(crate) struct Transport {
    http: Outgoing,
    /// The first routing token this turn was given.
    turn_state: Arc<OnceLock<String>>,
    /// The `session-id` every request carries in place of Rig's, when the
    /// session routes by another's.
    route: Option<http::HeaderValue>,
    /// The session's connection; none for a single answer, which goes over
    /// HTTP.
    socket: Option<Arc<Socket>>,
    /// Where the connection may go: ChatGPT alone, or a stub on this
    /// computer for a test or a fixture.
    origins: Origins,
}

// The transport under it holds a login, so Debug shows none of it.
impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatGptTransport").finish_non_exhaustive()
    }
}

impl Transport {
    /// Requests over `http` for one turn, routed by `route` when it is given,
    /// streamed over `socket` when there is one.
    pub(crate) fn new(
        http: Outgoing,
        route: Option<&str>,
        socket: Option<Arc<Socket>>,
        origins: Origins,
    ) -> Result<Self, String> {
        let route = route
            .map(http::HeaderValue::from_str)
            .transpose()
            .map_err(|_| "The session id cannot be sent as a header.".to_string())?;
        Ok(Self {
            http,
            turn_state: Arc::new(OnceLock::new()),
            route,
            socket,
            origins,
        })
    }

    /// `request` with this turn's route and routing token on it.
    fn routed(&self, mut request: http::Request<Bytes>) -> http::Request<Bytes> {
        let headers = request.headers_mut();
        if let Some(route) = &self.route {
            headers.insert(SESSION_ID, route.clone());
        }
        if let Some(state) = self
            .turn_state
            .get()
            .and_then(|state| http::HeaderValue::from_str(state).ok())
        {
            headers.insert(TURN_STATE, state);
        }
        request
    }

    /// Keeps the routing token a response names, when this turn has none
    /// yet: the first one given stands for the whole turn.
    pub(crate) fn keep_turn_state(&self, headers: &http::HeaderMap) {
        if let Some(state) = headers
            .get(TURN_STATE)
            .and_then(|value| value.to_str().ok())
            .filter(|state| !state.is_empty())
        {
            let _ = self.turn_state.set(state.to_string());
        }
    }
}

impl HttpClientExt for Transport {
    fn send<T, U>(
        &self,
        request: http::Request<T>,
    ) -> impl Future<Output = http_client::Result<http::Response<LazyBody<U>>>> + Send + 'static
    where
        T: Into<Bytes> + Send,
        U: From<Bytes> + Send + 'static,
    {
        let this = self.clone();
        let request = self.routed(request.map(Into::into));
        async move {
            let response = this.http.send(request).await?;
            this.keep_turn_state(response.headers());
            Ok(response)
        }
    }

    fn send_multipart<U>(
        &self,
        request: http::Request<MultipartForm>,
    ) -> impl Future<Output = http_client::Result<http::Response<LazyBody<U>>>> + Send + 'static
    where
        U: From<Bytes> + Send + 'static,
    {
        self.http.send_multipart(request)
    }

    async fn send_streaming<T>(
        &self,
        request: http::Request<T>,
    ) -> http_client::Result<StreamingResponse>
    where
        T: Into<Bytes> + Send,
    {
        let request = self.routed(request.map(Into::into));
        let Some(socket) = self.socket.as_ref().filter(|socket| socket.wanted()) else {
            if let Some(socket) = &self.socket {
                socket.note_sent(socket::SENT_HTTP);
            }
            let response = self.http.send_streaming(request).await?;
            self.keep_turn_state(response.headers());
            return Ok(response);
        };
        let signer = Signer::new(&self.http, request);
        let request = signer.sign().await?;
        let response = match socket
            .stream(&signer, request, &self.turn_state, self.origins)
            .await
        {
            Sent::Streamed(response) => return Ok(response),
            Sent::Failed(error) => return Err(error),
            // Nothing reached the server, or it refused the request in a way
            // that is safe to send again: HTTP takes it, signed again.
            Sent::Http => {
                socket.note_sent(socket::SENT_HTTP);
                self.http.stream_finished(signer.sign().await?).await?
            }
        };
        self.keep_turn_state(response.headers());
        Ok(response)
    }
}

/// The header a signed ChatGPT request names its account in.
const ACCOUNT: &str = "chatgpt-account-id";

/// What a request is refused with once the login it was signed with is
/// revoked or deleted.
pub(crate) const REVOKED: &str =
    "This sign-in is no longer live. Sign in again under Settings → Providers.";

/// What a request is refused with when its login now signs for another
/// account than the one its first attempt went on.
const ANOTHER_ACCOUNT: &str = "This sign-in now belongs to another ChatGPT account, so the request was not sent again. Send another message to go on with it.";

pub(crate) fn refused(message: &str) -> http_client::Error {
    http_client::Error::Instance(Box::new(std::io::Error::other(message.to_string())))
}

/// One request of a turn, as Rig wrote it and routed, signed afresh for each
/// attempt to send it. The first signing names the account; every later one
/// must name the same account and the login must still be live, or the
/// attempt is refused before anything is sent.
pub(crate) struct Signer {
    http: Outgoing,
    parts: http::request::Parts,
    body: Bytes,
    revoked: Option<CancellationToken>,
    /// The account the first attempt was signed for.
    account: OnceLock<Option<http::HeaderValue>>,
}

impl Signer {
    pub(crate) fn new(http: &Outgoing, request: http::Request<Bytes>) -> Self {
        let (parts, body) = request.into_parts();
        Self {
            revoked: http.revocation(),
            http: http.clone(),
            parts,
            body,
            account: OnceLock::new(),
        }
    }

    /// What is cancelled when the request's login is revoked.
    pub(crate) fn revocation(&self) -> Option<CancellationToken> {
        self.revoked.clone()
    }

    pub(crate) fn is_revoked(&self) -> bool {
        self.revoked
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
    }

    /// The request, signed with the login's live token.
    #[expect(
        clippy::result_large_err,
        reason = "Rig's transport error is what a transport fails with"
    )]
    pub(crate) async fn sign(&self) -> http_client::Result<http::Request<Bytes>> {
        if self.is_revoked() {
            return Err(refused(REVOKED));
        }
        let mut request = http::Request::new(self.body.clone());
        *request.method_mut() = self.parts.method.clone();
        *request.uri_mut() = self.parts.uri.clone();
        *request.version_mut() = self.parts.version;
        *request.headers_mut() = self.parts.headers.clone();
        let signed = self.http.finished(request).await?;
        if self.is_revoked() {
            return Err(refused(REVOKED));
        }
        let account = signed.headers().get(ACCOUNT).cloned();
        if *self.account.get_or_init(|| account.clone()) != account {
            return Err(refused(ANOTHER_ACCOUNT));
        }
        Ok(signed)
    }
}

#[cfg(test)]
mod tests;
