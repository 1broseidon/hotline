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
//!   ([`Signer`]) and must name the account the turn's first request went
//!   on, a round the turn tries again included; once the login is revoked
//!   nothing more is sent, and a request already out (over the socket or
//!   HTTP, waiting or streaming) ends. Both failures end the turn: neither
//!   is a network's fault to try again.
//! - **The address.** A request goes to ChatGPT's own address alone (a stub
//!   on this computer for a test or a fixture), checked before it is signed,
//!   over either transport.

use super::super::outgoing::Outgoing;
use super::socket::{self, Origins, Sent, Socket};
use crate::driver::failure::{ACCOUNT_CHANGED, NOT_THE_PROVIDER, SIGN_IN_GONE};
use bytes::Bytes;
use futures_util::StreamExt;
use rig::http_client::{
    self, BoxedStream, HttpClientExt, LazyBody, MultipartForm, StreamingResponse,
};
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
    /// The account the turn's first request was signed for: every later
    /// one, a round tried again included, must name the same.
    account: Arc<OnceLock<Option<http::HeaderValue>>>,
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
            account: Arc::new(OnceLock::new()),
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

    /// Refuses a request addressed anywhere but where this turn's requests
    /// may go, before it is signed.
    #[expect(
        clippy::result_large_err,
        reason = "Rig's transport error is what a transport fails with"
    )]
    fn addressed(&self, request: &http::Request<Bytes>) -> http_client::Result<()> {
        if socket::addressable(request.uri(), self.origins) {
            Ok(())
        } else {
            Err(refused(NOT_THE_PROVIDER))
        }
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
            this.addressed(&request)?;
            let signer = Signer::new(&this.http, request, &this.account);
            let request = signer.sign().await?;
            let response =
                until_revoked(signer.revocation(), this.http.send_finished(request)).await?;
            this.keep_turn_state(response.headers());
            // The body is read after the head: a revocation ends it too.
            Ok(match signer.revocation() {
                Some(revoked) => response
                    .map(|body| -> LazyBody<U> { Box::pin(until_revoked(Some(revoked), body)) }),
                None => response,
            })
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
        self.addressed(&request)?;
        let signer = Signer::new(&self.http, request, &self.account);
        let request = signer.sign().await?;
        let request = match self.socket.as_ref().filter(|socket| socket.wanted()) {
            Some(socket) => {
                // The decision the HTTP client this turn built makes, so a
                // proxy that applies now is honoured on a session opened
                // before it did.
                let proxied = self.http.proxied(request.uri());
                match socket
                    .stream(&signer, request, &self.turn_state, self.origins, proxied)
                    .await
                {
                    Sent::Streamed(response) => return Ok(response),
                    Sent::Failed(error) => return Err(error),
                    // Nothing reached the server, or it refused the request
                    // in a way that is safe to send again: HTTP takes it,
                    // signed again.
                    Sent::Http => signer.sign().await?,
                }
            }
            None => request,
        };
        if let Some(socket) = &self.socket {
            socket.note_sent(socket::SENT_HTTP);
        }
        let response =
            until_revoked(signer.revocation(), self.http.stream_finished(request)).await?;
        let response = match signer.revocation() {
            Some(revoked) => response.map(|body| ending_on(body, revoked)),
            None => response,
        };
        self.keep_turn_state(response.headers());
        Ok(response)
    }
}

/// The header a signed ChatGPT request names its account in.
const ACCOUNT: &str = "chatgpt-account-id";

/// What a request is refused with once the login it was signed with is
/// revoked or deleted.
pub(crate) const REVOKED: &str = SIGN_IN_GONE;

pub(crate) fn refused(message: &str) -> http_client::Error {
    http_client::Error::Instance(Box::new(std::io::Error::other(message.to_string())))
}

/// Waits on `operation` unless the login is revoked first.
#[expect(
    clippy::result_large_err,
    reason = "Rig's transport error is what a transport fails with"
)]
async fn until_revoked<T>(
    revoked: Option<CancellationToken>,
    operation: impl Future<Output = http_client::Result<T>>,
) -> http_client::Result<T> {
    match revoked {
        Some(revoked) => tokio::select! {
            biased;
            () = revoked.cancelled() => Err(refused(REVOKED)),
            done = operation => done,
        },
        None => operation.await,
    }
}

/// `body`, ending with the revocation the moment the login is revoked.
fn ending_on(body: BoxedStream, revoked: CancellationToken) -> BoxedStream {
    Box::pin(futures_util::stream::unfold(
        Some((body, revoked)),
        |state| async move {
            let (mut body, revoked) = state?;
            tokio::select! {
                biased;
                () = revoked.cancelled() => Some((Err(refused(REVOKED)), None)),
                item = body.next() => item.map(|item| (item, Some((body, revoked)))),
            }
        },
    ))
}

/// One request of a turn, as Rig wrote it and routed, signed afresh for each
/// attempt to send it. The turn's first signing names the account; every
/// later one, of this request or another of the turn, must name the same
/// account and the login must still be live, or the attempt is refused
/// before anything is sent.
pub(crate) struct Signer {
    http: Outgoing,
    parts: http::request::Parts,
    body: Bytes,
    revoked: Option<CancellationToken>,
    /// The account the turn's first request was signed for.
    account: Arc<OnceLock<Option<http::HeaderValue>>>,
}

impl Signer {
    pub(crate) fn new(
        http: &Outgoing,
        request: http::Request<Bytes>,
        account: &Arc<OnceLock<Option<http::HeaderValue>>>,
    ) -> Self {
        let (parts, body) = request.into_parts();
        Self {
            revoked: http.revocation(),
            http: http.clone(),
            parts,
            body,
            account: account.clone(),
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
        // A refresh of the token can take a while; a revocation meanwhile
        // ends it.
        let signed = until_revoked(self.revocation(), self.http.finished(request)).await?;
        if self.is_revoked() {
            return Err(refused(REVOKED));
        }
        let account = signed.headers().get(ACCOUNT).cloned();
        if *self.account.get_or_init(|| account.clone()) != account {
            return Err(refused(ACCOUNT_CHANGED));
        }
        Ok(signed)
    }
}

#[cfg(test)]
mod tests;
