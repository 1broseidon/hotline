use super::*;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::Full;
use hyper::{
    Request, Response, StatusCode, body::Incoming, server::conn::http1, service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{convert::Infallible, time::Duration};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    },
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        handshake::server::create_response,
        protocol::{Role, WebSocketConfig},
    },
};

/// A screen frame is a whole PNG; the wire's 64 KiB would cut one in half.
const COMPUTER_MESSAGE_MAX: usize = 16 * 1024 * 1024;

pub(super) fn tls(identity: &Identity) -> Result<TlsAcceptor, String> {
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(message)?
    .with_no_client_auth()
    .with_single_cert(
        vec![CertificateDer::from(identity.certificate.clone())],
        PrivatePkcs8KeyDer::from(identity.key.clone()).into(),
    )
    .map_err(message)?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}
fn response(status: StatusCode, value: Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .header("cache-control", "no-store")
        .body(Full::new(Bytes::from(value.to_string())))
        .expect("a typed status and fixed valid headers make a valid response")
}
fn error(status: StatusCode, code: &str) -> Response<Full<Bytes>> {
    response(status, json!({"error": code}))
}
/// Serves `listener` until `cancel`. With a `challenge` configuration (a
/// desk that gets its own Let's Encrypt certificate), each ClientHello is
/// read first: a tls-alpn-01 validator's is finished with that
/// configuration and closed, and every other goes on with `tls` as before.
pub(super) fn run(
    remote: Arc<Remote>,
    listener: TcpListener,
    tls: TlsAcceptor,
    challenge: Option<Arc<rustls::ServerConfig>>,
    cancel: CancellationToken,
) -> futures_util::future::BoxFuture<'static, ()> {
    Box::pin(async move {
        loop {
            let accepted = tokio::select! { biased; () = cancel.cancelled() => break, accepted = listener.accept() => accepted };
            let Ok((socket, peer)) = accepted else {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let accepted = tokio::time::Instant::now();
            let slot = tokio::select! {
                biased;
                () = cancel.cancelled() => break,
                slot = remote.admission.accept(peer.ip(), accepted) => slot,
            };
            let remote = remote.clone();
            let tls = tls.clone();
            let challenge = challenge.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move {
                let accepted = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return,
                    () = slot.expired() => return,
                    accepted = accept(socket, &tls, challenge) => accepted,
                };
                let Some(socket) = accepted else {
                    return;
                };
                let pending = slot.clone();
                let service =
                    service_fn(move |request| handle(remote.clone(), request, slot.clone()));
                let mut builder = http1::Builder::new();
                builder
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(10));
                let connection = builder
                    .serve_connection(TokioIo::new(socket), service)
                    .with_upgrades();
                tokio::select! { biased; () = cancel.cancelled() => {}, () = pending.expired() => {}, _ = connection => {} }
            });
        }
    })
}
/// The TLS stream for a connection the desk serves, or none for one that
/// failed its handshake or was a validator's, which carries nothing more.
pub(super) async fn accept(
    socket: TcpStream,
    tls: &TlsAcceptor,
    challenge: Option<Arc<rustls::ServerConfig>>,
) -> Option<tokio_rustls::server::TlsStream<TcpStream>> {
    let Some(challenge) = challenge else {
        return tls.accept(socket).await.ok();
    };
    let start = tokio_rustls::LazyConfigAcceptor::new(rustls::server::Acceptor::default(), socket)
        .await
        .ok()?;
    if super::letsencrypt::is_challenge(&start.client_hello()) {
        let _ = start.into_stream(challenge).await;
        return None;
    }
    start.into_stream(tls.config().clone()).await.ok()
}
async fn handle(
    remote: Arc<Remote>,
    request: Request<Incoming>,
    slot: Arc<admission::Permit>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    // Pairing and wire credentials belong to native clients. Browser origins
    // cannot spend them, and no CORS or query-token route is offered here.
    if request.headers().contains_key("origin") || request.uri().query().is_some() {
        return Ok(error(StatusCode::FORBIDDEN, "native_clients_only"));
    }
    let Some(path) = remote.route_path(request.uri().path()).map(str::to_owned) else {
        return Ok(error(StatusCode::NOT_FOUND, "not_found"));
    };
    if request.method() == "GET"
        && (path == "/v2"
            || path == "/v2/pair"
            || path == "/v2/relay"
            || path == "/v2/relay/accept"
            || path == "/v2/link"
            || path.starts_with("/v2/computer/")
            || path.starts_with("/v2/sites/")
            || path.starts_with("/v2/browser/"))
    {
        return Ok(sealed_door(remote, request, slot, &path).await);
    }
    if request.method() == "GET"
        && let Some(route) = super::relay::Route::of(&path)
        && (if path.starts_with("/s/") {
            remote.forwarding()
        } else {
            remote.relays()
        })
    {
        return Ok(relay_door(remote, request, slot, route).await);
    }
    Ok(error(StatusCode::NOT_FOUND, "not_found"))
}

/// The teammate of `/computer/{personaId}/ws` or `/browser/{personaId}/ws`
/// (`screen` names which), under `/v2`. A phone names a teammate and
/// nothing else: no runtime, no port, no path of its own.
pub(super) fn screen_path<'a>(path: &'a str, screen: &str) -> Option<&'a str> {
    let persona_id = path
        .strip_prefix('/')?
        .strip_prefix(screen)?
        .strip_prefix('/')?
        .strip_suffix("/ws")?;
    let named = !persona_id.is_empty()
        && persona_id.len() <= 128
        && persona_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    named.then_some(persona_id)
}

/// Where a running computer's viewer socket is, from the status the desk
/// keeps for its own window. The bearer stays here: the phone is handed a
/// pipe, never the address.
pub(crate) fn computer_target(status: &crate::contract::ComputerStatus) -> Option<(u16, String)> {
    if status.state != crate::contract::ComputerState::Running {
        return None;
    }
    let rest = status
        .viewer
        .as_deref()?
        .strip_prefix("http://127.0.0.1:")?;
    let (port, token) = rest.split_once("/#")?;
    let port = port.parse().ok()?;
    (!token.is_empty()).then(|| (port, token.to_string()))
}

async fn sealed_door(
    remote: Arc<Remote>,
    mut request: Request<Incoming>,
    slot: Arc<admission::Permit>,
    path: &str,
) -> Response<Full<Bytes>> {
    let Some(purpose) = Purpose::of(&remote, path) else {
        return error(StatusCode::NOT_FOUND, "not_found");
    };
    let upgraded = hyper::upgrade::on(&mut request);
    let Ok(reply) = create_response(&request.map(|_| ())) else {
        return error(StatusCode::BAD_REQUEST, "invalid_upgrade");
    };
    tokio::spawn(async move {
        let socket = async {
            let upgraded = upgraded.await.ok()?;
            upgraded_socket(upgraded, handshake_config()).await
        };
        let socket = tokio::select! {
            biased;
            () = slot.expired() => return,
            socket = socket => socket,
        };
        if let Some(socket) = socket {
            sealed_session(remote, socket, purpose, Seat::Direct(slot)).await;
        }
    });
    reply.map(|()| Full::new(Bytes::new()))
}

/// A visitor waits for the registered desk's sealed callback. The upgrade
/// releases its pending transport permit; the hub bounds visits instead.
async fn relay_door(
    remote: Arc<Remote>,
    mut request: Request<Incoming>,
    slot: Arc<admission::Permit>,
    route: super::relay::Route,
) -> Response<Full<Bytes>> {
    use super::relay::{Route, Visit};
    let Route::Visit { desk, path } = route;
    let (notify, permit) = match remote.relay.visit(&desk) {
        Visit::Offline => return error(StatusCode::NOT_FOUND, "desk_offline"),
        Visit::Busy => return error(StatusCode::SERVICE_UNAVAILABLE, "desk_busy"),
        Visit::RateLimited => return error(StatusCode::TOO_MANY_REQUESTS, "desk_busy"),
        Visit::Admitted(notify, permit) => (notify, permit),
    };
    let cancel = lock(&remote.state).cancel.clone();
    let upgraded = hyper::upgrade::on(&mut request);
    let Ok(reply) = create_response(&request.map(|_| ())) else {
        return error(StatusCode::BAD_REQUEST, "invalid_upgrade");
    };
    tokio::spawn(async move {
        let upgraded = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            () = slot.expired() => return,
            upgraded = upgraded => upgraded,
        };
        let Ok(upgraded) = upgraded else {
            return;
        };
        drop(slot);
        let Some(socket) = upgraded_socket(upgraded, super::relay::record_config()).await else {
            return;
        };
        super::relay::arrive(remote.relay.clone(), socket, notify, permit, path).await;
    });
    reply.map(|()| Full::new(Bytes::new()))
}

/// Hyper may already have read the first WebSocket bytes; preserve those.
async fn upgraded_socket(
    upgraded: hyper::upgrade::Upgraded,
    config: WebSocketConfig,
) -> Option<WebSocketStream<tokio_rustls::server::TlsStream<TcpStream>>> {
    let parts = upgraded
        .downcast::<TokioIo<tokio_rustls::server::TlsStream<TcpStream>>>()
        .ok()?;
    let stream = parts.io.into_inner();
    Some(
        WebSocketStream::from_partially_read(
            stream,
            parts.read_buf.to_vec(),
            Role::Server,
            Some(config),
        )
        .await,
    )
}

/// The initial WebSocket cap prevents allocation of an unbounded handshake.
pub(super) fn handshake_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(65535))
        .max_frame_size(Some(65535))
}

/// What a sealed socket is for, from its path. Pairing needs an open window.
/// Every other door belongs to a capability (ADR 0006): the wire, the
/// computer and the link to `agents`, hosting a relay to a served desk's
/// `relay`. A door of a capability this server does not run is not there.
#[derive(Clone)]
pub(super) enum Purpose {
    Wire,
    Pair,
    Computer(String),
    /// A protected computer's signed-in browser, one site of it, as a
    /// screen in the computer viewer's protocol: what Open Browser and
    /// Finish signing in show. The site is bound in the Noise payload.
    Sites(String),
    /// A teammate's desk browser as a live screen (`browser_screen`).
    Browser(String),
    Relay,
    RelayAccept,
    /// A linked desk's channel (ADR 0003), answered by `link::answer`.
    Link,
}
impl Purpose {
    pub(super) fn of(remote: &Remote, path: &str) -> Option<Self> {
        let purpose = match path {
            "/v2" => Self::Wire,
            "/v2/pair" => return remote.pairing_open().then_some(Self::Pair),
            "/v2/relay" => Self::Relay,
            "/v2/relay/accept" => Self::RelayAccept,
            "/v2/link" => Self::Link,
            _ => {
                let rest = path.strip_prefix("/v2")?;
                if let Some(persona) = screen_path(rest, "browser") {
                    Self::Browser(persona.to_owned())
                } else if let Some(persona) = screen_path(rest, "sites") {
                    Self::Sites(persona.to_owned())
                } else {
                    Self::Computer(screen_path(rest, "computer")?.to_owned())
                }
            }
        };
        let runs = match purpose {
            Self::Relay | Self::RelayAccept => remote.relays() || remote.forwarding(),
            _ => remote.agents.is_some(),
        };
        runs.then_some(purpose)
    }

    /// Which grant roles this door opens to (ADR 0006). The wire, the
    /// computer and the browser are the desk's own (a companion only
    /// watches the browser: `browser_screen`); the relay is for whoever
    /// stands in.
    /// Pairing and the link authenticate by other means and name no role.
    pub(super) fn admits(&self, role: DeviceRole) -> bool {
        match self {
            Self::Wire | Self::Computer(_) | Self::Sites(_) | Self::Browser(_) => {
                matches!(role, DeviceRole::Owner | DeviceRole::Companion)
            }
            Self::Relay | Self::RelayAccept => {
                matches!(role, DeviceRole::Owner | DeviceRole::Relay)
            }
            Self::Pair | Self::Link => false,
        }
    }
}

/// Where a sealed session sits. A direct socket holds an admission seat; a
/// socket the desk dialed out to its relay for a visitor has no TCP peer of
/// its own, only the relay's bound on visits and the same handshake deadline.
pub(super) enum Seat {
    Direct(Arc<admission::Permit>),
    Relayed {
        _visit: tokio::sync::OwnedSemaphorePermit,
        cancel: CancellationToken,
    },
}
impl Seat {
    /// Only an authenticated callback on this desk's standing relay has
    /// this token. Neither a path nor a missing peer address proves it.
    pub(super) fn visit(&self) -> Option<&CancellationToken> {
        match self {
            Self::Relayed { cancel, .. } => Some(cancel),
            Self::Direct(_) => None,
        }
    }

    pub(super) async fn expired(&self, deadline: tokio::time::Instant) {
        match self {
            Self::Direct(slot) => slot.expired().await,
            Self::Relayed { cancel, .. } => tokio::select! {
                () = cancel.cancelled() => {},
                () = tokio::time::sleep_until(deadline) => {},
            },
        }
    }
}

/// Both Noise messages, then the session the path asked for. The same code
/// answers a phone on the desk's own listener and one carried by a relay,
/// which sees only these ciphertexts.
pub(super) async fn sealed_session<S>(
    remote: Arc<Remote>,
    mut socket: WebSocketStream<S>,
    purpose: Purpose,
    seat: Seat,
) where
    S: tokio::io::AsyncRead
        + tokio::io::AsyncWrite
        + crate::wire::transport::AbortiveClose
        + Unpin
        + Send
        + 'static,
{
    if matches!(purpose, Purpose::RelayAccept) {
        super::relay::accept(remote, socket, seat).await;
        return;
    }
    if matches!(purpose, Purpose::Link) {
        super::link::answer(remote, socket, seat).await;
        return;
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Binding {
        purpose: String,
        #[serde(default)]
        persona_id: Option<String>,
        #[serde(default)]
        desk_id: Option<String>,
        #[serde(default)]
        site: Option<String>,
    }

    let cancel = lock(&remote.state).cancel.clone();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    // The same deadline covers TCP acceptance through both Noise messages.
    let handshake = async {
        let private = remote.noise_private().await.ok()?;
        let mut noise = sealed::responder(&private).ok()?;
        let Message::Binary(first) = socket.next().await?.ok()? else {
            return None;
        };
        if first.len() > 4096 {
            return None;
        }
        let mut payload = [0u8; 4096];
        let size = noise.read_message(&first, &mut payload).ok()?;
        let public = noise.get_remote_static()?.to_vec();
        let mut desk = None;
        let mut registrar = None;
        let mut site = None;
        // A grant made for a phone whose confirmation does not get sent is
        // taken back, whether the send fails or this future is dropped first.
        let mut unanswered = None;
        let (phone, answer) = if matches!(purpose, Purpose::Pair) {
            // Where a direct connection came from, as the listener accepted
            // it; a socket the relay carried has no peer here (discovery).
            let peer = match &seat {
                Seat::Direct(slot) => slot.peer(),
                Seat::Relayed { .. } => None,
            };
            let claimed = remote
                .claim_from(&public, &payload[..size], peer, seat.visit())
                .ok()?;
            let answer = match claimed {
                super::v2::Claimed::Granted(role, undo) => {
                    let mut answer = json!({
                        "role": role,
                        "deskName": desktop_name(),
                        "deskId": remote.status_desktop_id(),
                        "serves": remote.serves(),
                    });
                    if let Some(scope) = undo.space_phone.as_deref() {
                        answer["spacePhone"] = json!(scope);
                        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
                        if scope.root
                            && role == crate::contract::DeviceRole::Owner
                            && let Some(pin) =
                                remote.enrollment_pin(&scope.id, &URL_SAFE_NO_PAD.encode(&public))
                        {
                            answer["spacePhone"]["enrollment"] = pin;
                        }
                    }
                    unanswered = Some(Unanswered {
                        remote: remote.clone(),
                        undo: Some(undo),
                    });
                    answer
                }
                // A desk invitation's claim makes a link, not a device:
                // its answer is this desk's id and name, as a link ask's is.
                // A found claim's answer adds the nonce that opens the
                // advertisement's commitment (discovery, D.3).
                super::v2::Claimed::Linked(undo, found) => {
                    unanswered = Some(Unanswered {
                        remote: remote.clone(),
                        undo: Some(undo),
                    });
                    let mut answer = json!({
                        "deskId": remote.status_desktop_id(),
                        "name": desktop_name(),
                    });
                    if let Some(found) = found {
                        answer["found"] = found;
                    }
                    answer
                }
                super::v2::Claimed::Refused(invitation) => json!({"refused": invitation}),
            };
            (None, serde_json::to_vec(&answer).ok()?)
        } else {
            // A TLS proxy or a relay can rewrite the HTTP target, but not
            // this authenticated Noise payload. Bind it before looking up or
            // connecting to anything; ordinary wire payloads stay empty.
            match &purpose {
                Purpose::Wire if size != 0 => return None,
                Purpose::Wire | Purpose::Pair => {}
                Purpose::RelayAccept | Purpose::Link => return None,
                Purpose::Computer(persona) | Purpose::Browser(persona) => {
                    let binding: Binding = serde_json::from_slice(&payload[..size]).ok()?;
                    let named = if matches!(purpose, Purpose::Browser(_)) {
                        "browser"
                    } else {
                        "computer"
                    };
                    if binding.purpose != named
                        || binding.persona_id.as_ref() != Some(persona)
                        || binding.desk_id.is_some()
                        || binding.site.is_some()
                    {
                        return None;
                    }
                }
                Purpose::Sites(persona) => {
                    let binding: Binding = serde_json::from_slice(&payload[..size]).ok()?;
                    if binding.purpose != "sites"
                        || binding.persona_id.as_ref() != Some(persona)
                        || binding.desk_id.is_some()
                    {
                        return None;
                    }
                    site = Some(crate::computer::site_host(binding.site.as_deref()?)?);
                }
                Purpose::Relay => {
                    let binding: Binding = serde_json::from_slice(&payload[..size]).ok()?;
                    if binding.persona_id.is_some() || binding.site.is_some() {
                        return None;
                    }
                    let name = binding.desk_id?;
                    match binding.purpose.as_str() {
                        "space-relay-v1" => registrar = Some(remote.registrar(&name, &public)?),
                        "relay" if remote.relays() && super::relay::valid_desk(&name) => {}
                        _ => return None,
                    }
                    desk = Some(name);
                }
            }
            let phone = registrar.or_else(|| remote.authenticate_v2(&public));
            // Disabling Remote also refuses authentication, but does not
            // revoke saved grants. Do not turn shutdown into a key refusal.
            if phone.is_none() && cancel.is_cancelled() {
                return None;
            }
            // Message 1 decrypted successfully: the initiator knows the desk
            // key. Seal any refusal under that same Noise identity.
            let answer = match &phone {
                // A desktop's grant the person here has not confirmed: not
                // refused as unknown, so the desktop keeps it and tries again.
                None if remote.unconfirmed_key(&public) => sealed::UNCONFIRMED.to_vec(),
                // With its own removal from this desk's Space, if it was removed.
                None => {
                    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
                    remote.refusal(&URL_SAFE_NO_PAD.encode(&public))
                }
                Some(phone) if !purpose.admits(phone.role) => sealed::ROLE_REFUSED.to_vec(),
                Some(_) => Vec::new(),
            };
            (phone.filter(|_| answer.is_empty()), answer)
        };
        let mut response = vec![0u8; answer.len() + 128];
        let size = noise.write_message(&answer, &mut response).ok()?;
        // The handshake is whole once the answer is written: a claim that
        // waits on the person here shows its code from now on.
        if let Some(undo) = unanswered.as_ref().and_then(|u| u.undo.as_ref()) {
            remote.sealed_claim(undo, noise.get_handshake_hash());
        }
        socket
            .send(Message::Binary(response[..size].to_vec().into()))
            .await
            .ok()?;
        if let Some(unanswered) = unanswered.as_mut() {
            unanswered.undo = None;
        }
        let phone = phone?;
        let state = noise.into_transport_mode().ok()?;
        if phone.cancel.is_cancelled() {
            return None;
        }
        // Hosting takes the hub's separate 64 slots, never a direct-device seat.
        let authenticated = match (&purpose, &seat) {
            (Purpose::Relay, _) => None,
            (_, Seat::Direct(slot)) => {
                if !slot.authenticate(&phone.id) {
                    return None;
                }
                None
            }
            (_, Seat::Relayed { .. }) => Some(remote.admission.seat(&phone.id)?),
        };
        Some((
            super::channel::Channel::new(socket, state),
            phone,
            desk,
            site,
            authenticated,
        ))
    };
    let established = tokio::select! {
        biased;
        () = cancel.cancelled() => return,
        () = seat.expired(deadline) => return,
        result = handshake => result,
    };
    let Some((socket, phone, desk, site, _authenticated)) = established else {
        return;
    };
    // Forward standing cancellation to the wire's own cleanup path. Dropping
    // seated_phone_v2 while it owns writer/subscription tasks would leak them.
    let cancellation = if let Seat::Relayed { cancel, .. } = &seat {
        let cancel = cancel.clone();
        let phone_cancel = phone.cancel.clone();
        Some(tokio::spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => phone_cancel.cancel(),
                () = phone_cancel.cancelled() => {},
            }
        }))
    } else {
        None
    };
    // Retain a control's pending permit until its relay slot is acquired,
    // including a replacement waiting for its predecessor's bounded cleanup.
    let mut seat = Some(seat);
    match purpose {
        Purpose::Computer(persona) => {
            let revoked = phone.cancel.clone();
            tokio::select! {
                biased;
                () = revoked.cancelled() => {},
                () = sealed_computer(remote.clone(), socket, &persona, None) => {},
            }
        }
        Purpose::Sites(persona) => {
            let revoked = phone.cancel.clone();
            tokio::select! {
                biased;
                () = revoked.cancelled() => {},
                () = sealed_computer(remote.clone(), socket, &persona, site) => {},
            }
        }
        Purpose::Browser(persona) => {
            let revoked = phone.cancel.clone();
            let owner = matches!(phone.role, DeviceRole::Owner);
            tokio::select! {
                biased;
                () = revoked.cancelled() => {},
                () = super::browser_screen::sealed_browser(remote.clone(), socket, &persona, owner) => {},
            }
        }
        Purpose::Relay => {
            if let Some(desk) = desk {
                let seat = seat.take().expect("the seat is taken once, here");
                super::relay::host(remote, socket, phone, desk, seat).await;
            }
        }
        Purpose::RelayAccept | Purpose::Link => {}
        Purpose::Wire | Purpose::Pair => {
            // The role table above admitted only a role the wire seats.
            let Some(role) = super::seated(phone.role) else {
                return;
            };
            // The wire owns its writer and subscription tasks and must reach
            // their cleanup on revocation; dropping that future leaks them.
            let Ok(agents) = remote.agents() else {
                return;
            };
            // The desk's parts were handed over before this Remote opened;
            // a phone's seat reaches the Remote it came in through.
            let mut desk = agents.clone();
            desk.parts.remote = Arc::downgrade(&remote);
            let desktop_id = lock(&remote.state).saved.desktop_id.clone();
            let _ = crate::wire::seated_phone_v2(socket, desk, phone, role, &desktop_id).await;
        }
    }
    if let Some(cancellation) = cancellation {
        cancellation.abort();
    }
}

/// What a viewer sends inside its sealed frame.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    r#type: String,
    data: String,
}

/// A Space computer's screen is served by the desk hosting it, across the
/// link or on this desk (`link/compute/view.rs`), in the same envelopes
/// and to the same seats as a computer of this desk's own.
async fn space_computer<S>(remote: Arc<Remote>, phone: super::channel::Channel<S>, persona: &str)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (sink, stream) = phone.split();
    let incoming = stream.filter_map(|message| async move {
        match message {
            Ok(Message::Text(text)) => Some(
                serde_json::from_str::<Input>(&text)
                    .ok()
                    .filter(|input| input.r#type == "text")
                    .map(|input| input.data),
            ),
            Ok(Message::Ping(_) | Message::Pong(_)) => None,
            _ => Some(None),
        }
    });
    let outgoing = sink.with(|frame: super::ScreenFrame| async move {
        let value = match frame {
            super::ScreenFrame::Text(text) => json!({"type":"text", "data":text}),
            super::ScreenFrame::Binary(bytes) => {
                json!({"type":"binary", "data":STANDARD.encode(bytes)})
            }
        };
        Ok::<_, tokio_tungstenite::tungstenite::Error>(Message::text(value.to_string()))
    });
    remote
        .serve_viewer(persona, Box::pin(incoming), Box::pin(outgoing))
        .await;
}

/// A viewer uses the very same sealed connection, but its plaintext frame is
/// an envelope: {"type":"text","data":"…"} or {"type":"binary","data":"<base64>"}.
/// Inputs are text envelopes only. Container addresses and bearers never leave.
/// With `site`, the screen is the protected computer's signed-in browser on
/// that site (`/sites/ws`), which only a computer that proved itself has, and
/// which carries no files.
async fn sealed_computer<S>(
    remote: Arc<Remote>,
    mut phone: super::channel::Channel<S>,
    persona: &str,
    site: Option<String>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use base64::{Engine, engine::general_purpose::STANDARD};
    let Ok(Agents { log, room, .. }) = remote.agents() else {
        return;
    };
    if site.is_none() && remote.space_workload(persona).is_some() {
        return space_computer(remote, phone, persona).await;
    }
    let Ok(status) = room.computer_status(persona).await else {
        return;
    };
    let Some((port, token)) = computer_target(&status) else {
        return;
    };
    if site.is_some() && status.protection != Some(crate::contract::ComputerProtection::Protected) {
        return;
    }
    let address = match &site {
        Some(site) => format!("ws://127.0.0.1:{port}/sites/ws?token={token}&site={site}"),
        None => format!("ws://127.0.0.1:{port}/ws?token={token}"),
    };
    let config = WebSocketConfig::default()
        .max_message_size(Some(COMPUTER_MESSAGE_MAX))
        .max_frame_size(Some(COMPUTER_MESSAGE_MAX));
    let Ok(Ok((mut computer, _))) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async_with_config(address, Some(config), false),
    )
    .await
    else {
        return;
    };
    let Ok(mut files) =
        super::viewer_files::Relay::start(port, token, log.root().join("viewer-uploads"))
    else {
        return;
    };
    loop {
        tokio::select! {
            input = phone.next() => match input {
                Some(Ok(Message::Text(text))) => {
                    let Ok(input) = serde_json::from_str::<Input>(&text) else { break; };
                    if input.r#type != "text" || input.data.len() > super::viewer_files::MAX_REQUEST { break; }
                    if let Ok(request) = serde_json::from_str::<Value>(&input.data)
                        && request["type"] == "files" {
                        if site.is_some() { break; }
                        if let Some(reply) = files.enqueue(request)
                            && phone.send(Message::text(json!({"type":"text","data":reply.to_string()}).to_string())).await.is_err() { break; }
                        continue;
                    }
                    if input.data.len() > 65536 { break; }
                    if computer.send(Message::Text(input.data.into())).await.is_err() { break; }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {},
                _ => break,
            },
            reply = files.replies.recv() => {
                let Some(reply) = reply else { break; };
                if phone.send(Message::text(json!({"type":"text","data":reply.to_string()}).to_string())).await.is_err() { break; }
            },
            output = computer.next() => {
                let value = match output {
                    Some(Ok(Message::Text(text))) => json!({"type":"text", "data":text.as_str()}),
                    Some(Ok(Message::Binary(bytes))) => json!({"type":"binary", "data":STANDARD.encode(bytes)}),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                if phone.send(Message::Text(value.to_string().into())).await.is_err() { break; }
            }
        }
    }
}

/// A pairing grant that stands only once its confirmation has been sent.
struct Unanswered {
    remote: Arc<Remote>,
    undo: Option<super::v2::Undo>,
}
impl Drop for Unanswered {
    fn drop(&mut self) {
        if let Some(undo) = self.undo.take() {
            self.remote.unclaim_v2(undo);
        }
    }
}
