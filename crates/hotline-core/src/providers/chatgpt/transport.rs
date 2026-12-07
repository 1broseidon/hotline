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

use super::super::outgoing::Outgoing;
use super::socket::{self, Socket};
use bytes::Bytes;
use rig::http_client::{self, HttpClientExt, LazyBody, MultipartForm, StreamingResponse};
use std::sync::{Arc, OnceLock};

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
        let request = self.http.finished(request).await?;
        if let Some(response) = socket.stream(&request, &self.turn_state).await {
            return Ok(response);
        }
        socket.note_sent(socket::SENT_HTTP);
        let response = self.http.stream_finished(request).await?;
        self.keep_turn_state(response.headers());
        Ok(response)
    }
}
