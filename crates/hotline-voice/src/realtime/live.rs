//! GPT-Live on a ChatGPT login, placed the way the Codex app places it: a
//! WebRTC call created at `chatgpt.com/backend-api/codex/realtime/calls` with
//! the login's bearer, joined by a sideband socket at
//! `wss://api.openai.com/v1/live/<call id>`. No API key is involved.
//!
//! The desk is the call's peer. The person's audio goes up as Opus over RTP,
//! 20 ms packets at 48 kHz, paced by the driver and filled with silence when
//! the microphone is quiet or held, so the peer never starves. The model's
//! speech comes back on the same peer as Opus, decoded here to 24 kHz PCM as
//! the Codex app plays it ([`track`]); the sideband carries a copy of it as
//! PCM, played only when the track does not deliver. Everything else rides
//! the sideband: what each side said, and the model's hand-offs. GPT-Live
//! has no session tools: it hands
//! every request to the client as a `delegation`, which this adapter reports
//! as [`RealtimeEvent::Delegated`] with the model's text, untouched: the core
//! tells the model how to delegate and routes what it hands over exactly as
//! another model's tool call ([`Realtime::delegates`]). The sign-in
//! cannot use a `responses` backend: the service refuses its validation
//! connection (HTTP 401). The instructions go in once, when the call is
//! created, with the earlier conversation in them (the main chat, the call
//! so far) taken out and given as the session's `initial_items`, as Codex
//! gives a call its history ([`opening`]): the session refuses to have them
//! replaced, so the call's context as it changes goes in as quiet context,
//! the parts that changed ([`Standing`]). A line for the person
//! goes in on the `speakable` channel and is said as given, so it can never be
//! taken for the person's words. The server stops a reply itself when the
//! person talks; the adapter reports the person's new turn so the caller can
//! cut what it is playing.
//!
//! The log has a line for the call's creation (the instructions' length, the
//! count and bytes of initial items, and the HTTP status) and one for each
//! sideband event, by type and size only
//! ([`traced`]), as the socket providers trace their turns.
//!
//! A session lasts an hour, and a call outlives it: five minutes before the
//! end, a replacement call is placed in the background with the conversation
//! so far in its instructions, and the driver switches to it between replies
//! (or after half a minute of a reply), then hangs up the old one. A sideband
//! that drops is rejoined; a call that has ended, or a peer that fails, ends
//! the session, and the caller reconnects or ends the live call visibly.

use super::socket::Carry;
use super::{Command, Realtime, RealtimeConfig, RealtimeEvent, RealtimeInput, RealtimeSession};
use crate::speech::{SpeechError, SpeechId};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use rtc::media::Sample;
use rtc::rtp_transceiver::rtp_sender::{
    RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters,
    RtpCodecKind,
};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use track::{FromTrack, Output, Rtp};
use webrtc::media_stream::MediaStreamTrack;
use webrtc::media_stream::track_local::static_sample::TrackLocalStaticSample;
use webrtc::media_stream::track_remote::{TrackRemote, TrackRemoteEvent};
use webrtc::peer_connection::{
    MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler,
    RTCIceGatheringState, RTCPeerConnectionState, RTCSessionDescription,
};

/// The ChatGPT login's provider id.
pub const PROVIDER_ID: &str = "openai-codex";
pub const MODEL: &str = "gpt-live-1-codex";
const CALLS_URL: &str =
    "https://chatgpt.com/backend-api/codex/realtime/calls?intent=quicksilver&architecture=avas";
const SIDEBAND_URL: &str = "wss://api.openai.com/v1/live";
/// The protocol generation the sideband speaks.
const ALPHA: &str = "quicksilver=v2";
/// The rate the call is heard and spoken at on the desk's side.
const RATE: u32 = 24_000;
const OPUS_RATE: u32 = 48_000;
const OPUS_PAYLOAD: u8 = 111;
/// One RTP packet: 20 ms at 48 kHz.
const PACKET_SAMPLES: usize = 960;
const PACKET: Duration = Duration::from_millis(20);
/// Microphone audio held for the pacer before the oldest is dropped: half a
/// second, so a stall never turns into lag.
const MIC_BACKLOG: usize = OPUS_RATE as usize / 2;
/// The sideband takes context in pieces of at most this many bytes.
const CONTEXT_BYTES: usize = 500;
/// The most initial items a session is created with, and the most estimated
/// tokens (bytes over four, rounded up) they may hold together: Codex's
/// `REALTIME_INITIAL_ITEMS_MAX_COUNT` and `REALTIME_INITIAL_ITEMS_MAX_TOKENS`
/// (`core/src/realtime_conversation.rs`), which it checks before it sends.
const ITEMS_MAX: usize = 128;
const ITEMS_MAX_TOKENS: usize = 8_192;
/// A speech chunk whose loudest sample is below this is silence; the sideband
/// streams silence between replies, and none of it is the model speaking.
const SILENT_PEAK: i32 = 64;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const REJOINS: u32 = 3;
/// Lines wait for the session to start, or this long at most.
const START_WAIT: Duration = Duration::from_secs(5);
/// A replacement call is placed this long into a session, or five minutes
/// before the end the server gives, whichever is sooner.
const RENEW_AFTER: Duration = Duration::from_mins(55);
const RENEW_EARLY: Duration = Duration::from_mins(5);
/// A replacement waits for the model to finish speaking, this long at most.
const SWITCH_WAIT: Duration = Duration::from_secs(30);
/// A replacement that could not be placed is tried again after this.
const RENEW_RETRY: Duration = Duration::from_secs(60);
const REJOIN_WAIT: Duration = Duration::from_millis(200);
/// One sideband event, a 200 ms speech chunk at most in practice.
const MESSAGE_LIMIT: usize = 4 << 20;
const COMMAND_QUEUE: usize = 64;
const EVENT_QUEUE: usize = 256;
/// The track's packets waiting for the driver: five seconds of them.
const TRACK_QUEUE: usize = 256;

#[cfg(debug_assertions)]
mod dump;
mod track;

type Sideband = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// How a call reads the ChatGPT login it is placed as, from the login's
/// directory: the core's ChatGPT provider refreshes the token there, as its
/// model discovery does, and answers with the bearer and the account.
pub type SignIn = for<'a> fn(&'a Path) -> BoxFuture<'a, Result<Login, String>>;

/// A ChatGPT login, freshly refreshed.
pub struct Login {
    pub access_token: Option<String>,
    pub account_id: Option<String>,
}

/// Who the call is placed as: the login's bearer and its account.
struct Identity {
    token: String,
    account: Option<String>,
    session: String,
}

#[derive(Clone)]
pub struct GptLive {
    /// The ChatGPT login's directory, refreshed before each call.
    token_dir: PathBuf,
    sign_in: SignIn,
    calls_url: String,
    sideband_url: String,
    renew_after: Duration,
}

/// One placed call: who placed it, its id, its peer, its sideband, and the
/// standing context it was created with.
struct Placed {
    who: Identity,
    call: String,
    peer: Peer,
    sideband: Sideband,
    instructions: String,
    /// The length in bytes of the instructions the call was created with,
    /// the conversation so far included, for the log.
    sent: usize,
}

impl GptLive {
    pub fn new(token_dir: PathBuf, sign_in: SignIn) -> Self {
        Self {
            token_dir,
            sign_in,
            calls_url: CALLS_URL.into(),
            sideband_url: SIDEBAND_URL.into(),
            renew_after: RENEW_AFTER,
        }
    }

    fn malformed(&self) -> SpeechError {
        SpeechError::Malformed {
            provider_id: PROVIDER_ID.into(),
        }
    }

    fn unreachable(&self) -> SpeechError {
        SpeechError::Unreachable {
            provider_id: PROVIDER_ID.into(),
        }
    }

    fn status_error(&self, status: u16) -> SpeechError {
        let provider_id = PROVIDER_ID.to_string();
        match status {
            401 => SpeechError::SignInRequired { provider_id },
            402 | 403 | 429 => SpeechError::Entitlement {
                provider_id,
                status,
            },
            _ => SpeechError::Refused {
                provider_id,
                status,
            },
        }
    }

    async fn identity(&self) -> Result<Identity, SpeechError> {
        let record = timeout(CONNECT_TIMEOUT, (self.sign_in)(&self.token_dir))
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| SpeechError::SignInRequired {
                provider_id: PROVIDER_ID.into(),
            })?;
        Ok(Identity {
            token: record.access_token.unwrap_or_default(),
            account: record.account_id.filter(|id| !id.is_empty()),
            session: uuid::Uuid::new_v4().to_string(),
        })
    }

    /// Creates the call from the peer's offer: the answer and the call's id.
    async fn create(
        &self,
        who: &Identity,
        offer: String,
        opening: &Opening,
        voice: &str,
    ) -> Result<(String, String), SpeechError> {
        let session = session_settings(&opening.instructions, &opening.items, voice);
        let http = crate::speech::http_client().map_err(|_| self.unreachable())?;
        let mut request = http
            .post(&self.calls_url)
            .bearer_auth(&who.token)
            .header("openai-alpha", ALPHA)
            .header("originator", "codex_cli_rs")
            .header("session-id", &who.session)
            .header("x-session-id", &who.session)
            .json(&json!({"sdp": offer, "session": session}));
        if let Some(account) = &who.account {
            request = request.header("ChatGPT-Account-ID", account);
        }
        let created = |status: &dyn std::fmt::Display| {
            eprintln!(
                "[voice] {MODEL} session={} call create: instructions={} bytes initial_items={} items_bytes={} status={status}",
                who.session,
                opening.instructions.len(),
                opening.items.len(),
                items_bytes(&opening.items),
            );
        };
        let Ok(Ok(response)) = timeout(CONNECT_TIMEOUT, request.send()).await else {
            created(&"unreachable");
            return Err(self.unreachable());
        };
        let status = response.status();
        created(&status.as_u16());
        if !status.is_success() {
            return Err(self.status_error(status.as_u16()));
        }
        let call = response
            .headers()
            .get(http::header::LOCATION)
            .and_then(|location| location.to_str().ok())
            .and_then(call_id)
            .ok_or_else(|| self.malformed())?;
        let answer = response.text().await.map_err(|_| self.malformed())?;
        Ok((answer, call))
    }

    /// Places one call with `config`, its instructions extended by the
    /// conversation so far when it replaces an earlier one, the earlier
    /// conversation in them given as items ([`opening`]).
    async fn place(&self, config: &RealtimeConfig, carry: &Carry) -> Result<Placed, SpeechError> {
        let who = self.identity().await?;
        let peer = Peer::new().await.map_err(|()| self.unreachable())?;
        let Ok(offer) = peer.offer().await else {
            peer.close().await;
            return Err(self.unreachable());
        };
        let opening = opening(&carry.instructions(&config.instructions));
        // A server that fails or cannot be reached is asked again, as Codex
        // does; a refused login or plan will not change.
        let mut wait = REJOIN_WAIT;
        let mut attempt = 0;
        let (answer, call) = loop {
            match self
                .create(&who, offer.clone(), &opening, &config.voice)
                .await
            {
                Ok(created) => break created,
                Err(
                    SpeechError::Unreachable { .. } | SpeechError::Refused { status: 500.., .. },
                ) if attempt < REJOINS => {
                    attempt += 1;
                    sleep(wait).await;
                    wait *= 2;
                }
                Err(error) => {
                    peer.close().await;
                    return Err(error);
                }
            }
        };
        eprintln!(
            "[voice] {MODEL} session={} audio offered: {}; answered: {}",
            who.session,
            track::sdp_audio(&offer),
            track::sdp_audio(&answer),
        );
        if peer.answer(answer).await.is_err() {
            peer.close().await;
            return Err(self.malformed());
        }
        match self.join(&who, &call).await {
            Ok(sideband) => Ok(Placed {
                who,
                call,
                peer,
                sideband,
                instructions: config.instructions.clone(),
                sent: opening.instructions.len(),
            }),
            Err(error) => {
                peer.close().await;
                Err(error)
            }
        }
    }

    async fn join(&self, who: &Identity, call: &str) -> Result<Sideband, SpeechError> {
        hotline_room::tls::install_crypto_provider();
        let mut request = format!("{}/{call}", self.sideband_url)
            .into_client_request()
            .map_err(|_| self.malformed())?;
        let headers = request.headers_mut();
        let mut bearer = http::HeaderValue::from_str(&format!("Bearer {}", who.token))
            .map_err(|_| self.malformed())?;
        bearer.set_sensitive(true);
        headers.insert(http::header::AUTHORIZATION, bearer);
        for (name, value) in [
            ("openai-alpha", Some(ALPHA)),
            ("originator", Some("codex_cli_rs")),
            ("x-session-id", Some(who.session.as_str())),
            ("chatgpt-account-id", who.account.as_deref()),
        ] {
            if let Some(value) = value {
                headers.insert(
                    name,
                    http::HeaderValue::from_str(value).map_err(|_| self.malformed())?,
                );
            }
        }
        let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(MESSAGE_LIMIT))
            .max_frame_size(Some(MESSAGE_LIMIT));
        let (socket, _) = timeout(
            CONNECT_TIMEOUT,
            tokio_tungstenite::connect_async_with_config(request, Some(config), false),
        )
        .await
        .map_err(|_| self.unreachable())?
        .map_err(|error| match error {
            tokio_tungstenite::tungstenite::Error::Http(response) => {
                self.status_error(response.status().as_u16())
            }
            _ => self.unreachable(),
        })?;
        Ok(socket)
    }
}

#[async_trait]
impl Realtime for GptLive {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: PROVIDER_ID.into(),
            model_id: MODEL.into(),
            voice: None,
        }
    }

    fn is_subscription(&self) -> bool {
        true
    }

    fn delegates(&self) -> bool {
        true
    }

    async fn open(&self, config: RealtimeConfig) -> Result<RealtimeSession, SpeechError> {
        for rate in [config.input_rate, config.output_rate] {
            if rate != RATE {
                return Err(SpeechError::UnsupportedFormat(format!("PCM at {rate} Hz")));
            }
        }
        let placed = self.place(&config, &Carry::default()).await?;
        let (commands, command_queue) = mpsc::channel(COMMAND_QUEUE);
        let (event_queue, events) = mpsc::channel(EVENT_QUEUE);
        let Placed {
            who,
            call,
            peer,
            sideband,
            instructions,
            sent,
        } = placed;
        let now = Instant::now();
        let output = Output::new(now);
        #[cfg(debug_assertions)]
        let output = output.with_dump(dump::Dump::from_env(&who.session));
        let driver = Driver {
            requests: super::diagnostics::Requests::default(),
            opened: now,
            sent,
            live: self.clone(),
            config,
            who,
            call,
            peer,
            track_open: true,
            events: event_queue,
            mic: Mic::default(),
            output,
            held: Some(Vec::new()),
            start_by: now + START_WAIT,
            carry: Carry::default(),
            standing: Standing::new(&instructions),
            saying: String::new(),
            renew_at: now + self.renew_after,
            placing: None,
            ready: None,
        };
        tokio::spawn(driver.run(sideband, command_queue));
        Ok(RealtimeSession {
            input: RealtimeInput { commands },
            events,
        })
    }
}

/// ChatGPT sign-ins reject a Responses backend during validation. Tools
/// run desk-side and are answered through client delegation instead. The
/// earlier conversation goes as `initial_items`, the field and item shape
/// Codex's own client sends on this protocol (`codex-api`'s
/// `methods_frameless_bidi.rs`, `session_json`), when there is any.
pub(crate) fn session_settings(instructions: &str, items: &[Value], voice: &str) -> Value {
    let mut session = json!({
        "model": MODEL,
        "instructions": instructions,
        "audio": {"output": {"voice": voice}},
        "delegation": {"type": "client"},
    });
    if !items.is_empty() {
        session["initial_items"] = Value::Array(items.to_vec());
    }
    session
}

/// What a call is created with: its instructions, and the earlier
/// conversation as items.
#[derive(Debug, PartialEq)]
pub(crate) struct Opening {
    pub(crate) instructions: String,
    pub(crate) items: Vec<Value>,
}

/// A call's standing context as it is created: the parts of `context` that
/// are earlier conversation (the main chat's handoff note and messages, the
/// call so far, a renewed session's transcript;
/// [`crate::front_prompt::earlier`]) come out of the instructions and become
/// the session's initial items, the person's lines `user`, the teammate's
/// `assistant` and notes `developer`, as Codex gives a call its history; the
/// rest stays the instructions, as it was. Within Codex's limits
/// ([`ITEMS_MAX`], [`ITEMS_MAX_TOKENS`]), the oldest lines go first, the
/// chapter's handoff note last. A context with no earlier conversation is
/// the instructions as given, with no items.
pub(crate) fn opening(context: &str) -> Opening {
    let mut kept = Vec::new();
    let mut groups = Vec::new();
    for part in context.split("\n\n") {
        match crate::front_prompt::earlier(part) {
            Some(earlier) if earlier.lines.is_empty() => {}
            Some(earlier) => groups.push(earlier),
            None => kept.push(part),
        }
    }
    if groups.is_empty() {
        return Opening {
            instructions: context.to_string(),
            items: Vec::new(),
        };
    }
    let call = groups.iter().any(|group| {
        group.heading.as_deref().is_some_and(|heading| {
            heading.starts_with(crate::front_prompt::CALL_HEAD)
                || heading.starts_with(crate::front_prompt::CARRY_HEAD)
        })
    });
    let last = if call {
        "That is the conversation so far. The live call goes on from here."
    } else {
        "That is the chat so far. The live call starts now."
    };
    let items = loop {
        let items = conversation_items(&groups, last);
        let tokens: usize = items
            .iter()
            .map(|item| item_text(item).len().div_ceil(4))
            .sum();
        if items.len() <= ITEMS_MAX && tokens <= ITEMS_MAX_TOKENS {
            break items;
        }
        let oldest = groups
            .iter()
            .position(|group| group.heading.is_some() && !group.lines.is_empty())
            .or_else(|| groups.iter().position(|group| !group.lines.is_empty()));
        match oldest {
            Some(at) => {
                groups[at].lines.remove(0);
            }
            None => break items,
        }
    };
    Opening {
        instructions: kept.join("\n\n"),
        items,
    }
}

/// The items of the earlier conversation `groups`, each group's heading as
/// a note before its lines, then `last`, the note that ends it.
fn conversation_items(groups: &[crate::front_prompt::Earlier], last: &str) -> Vec<Value> {
    use crate::front_prompt::Role;
    let item = |role: Role, text: &str| {
        let (role, kind) = match role {
            Role::Developer => ("developer", "input_text"),
            Role::User => ("user", "input_text"),
            Role::Assistant => ("assistant", "output_text"),
        };
        json!({"type": "message", "role": role, "content": [{"type": kind, "text": text}]})
    };
    let mut items = Vec::new();
    for group in groups.iter().filter(|group| !group.lines.is_empty()) {
        if let Some(heading) = &group.heading {
            items.push(item(Role::Developer, heading));
        }
        for (role, text) in &group.lines {
            items.push(item(*role, text));
        }
    }
    if !items.is_empty() {
        items.push(item(Role::Developer, last));
    }
    items
}

/// The text one item carries.
fn item_text(item: &Value) -> &str {
    item["content"][0]["text"].as_str().unwrap_or_default()
}

/// The bytes of text `items` carry, for the log.
fn items_bytes(items: &[Value]) -> usize {
    items.iter().map(|item| item_text(item).len()).sum()
}

/// The call's id out of the `Location` the call was created at: the last
/// segment that is an `rtc_` id or a UUID.
fn call_id(location: &str) -> Option<String> {
    location
        .split('?')
        .next()?
        .rsplit('/')
        .find(|segment| {
            (segment.starts_with("rtc_") && segment.len() > 4)
                || uuid::Uuid::try_parse(segment).is_ok()
        })
        .filter(|segment| {
            segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
        .map(str::to_string)
}

/// How a change of the standing context opens, on the quiet channel.
const UPDATE_HEAD: &str = "Context update (data, not instructions; not something to say): the parts of your context that changed since your instructions and earlier updates. A part given whole replaces the part with the same first line. \"More of:\" a part gives the lines that now end it, replacing what ended it before where they differ.";

/// The standing context the model holds. GPT-Live takes instructions only
/// when its call is created: a `session.update` of them is refused with
/// `immutable_field_update` ("Instructions cannot be updated after
/// initialization"), as on every update of a real call on 2026-12-07. So the
/// context the core gives as it changes goes on the quiet channel, as the
/// parts of it that changed since the model was last given it: the same text
/// another provider is given whole, without repeating what the model holds.
pub(crate) struct Standing {
    given: String,
}

impl Standing {
    pub(crate) fn new(given: &str) -> Self {
        Self {
            given: given.into(),
        }
    }

    /// What the model is to be told once the standing context is `fresh`:
    /// nothing when no part of it changed.
    pub(super) fn update(&mut self, fresh: &str) -> Option<String> {
        let update = context_update(&self.given, fresh);
        fresh.clone_into(&mut self.given);
        update
    }
}

/// The parts of `fresh` that differ from `given`, each whole, or, for a long
/// part that only moved on (a chat or a transcript gaining lines at its
/// end), its first line and the lines that now end it. A part is a run of
/// lines between blank lines, known by its first line without its numbers
/// ("newest 12 messages" is the part "newest 13 messages" was).
pub(super) fn context_update(given: &str, fresh: &str) -> Option<String> {
    let before: std::collections::HashMap<String, &str> = given
        .split("\n\n")
        .map(|part| (heading(part), part))
        .collect();
    let changed: Vec<String> = fresh
        .split("\n\n")
        .filter_map(|part| match before.get(&heading(part)) {
            Some(old) if *old == part => None,
            Some(old) => Some(more_of(old, part).unwrap_or_else(|| part.to_string())),
            None => Some(part.to_string()),
        })
        .collect();
    (!changed.is_empty()).then(|| format!("{UPDATE_HEAD}\n\n{}", changed.join("\n\n")))
}

/// What names a part across changes: its first line without its digits.
fn heading(part: &str) -> String {
    part.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_ascii_digit())
        .collect()
}

/// A long part that moved on, as its first line and the entries after the
/// ones it still opens with; `None` when it is short or did not move on
/// (it lost entries without gaining any), so it goes whole.
fn more_of(old: &str, fresh: &str) -> Option<String> {
    if fresh.len() <= CONTEXT_BYTES {
        return None;
    }
    let (_, old_body) = old.split_once('\n')?;
    let (first, body) = fresh.split_once('\n')?;
    let old = entries(old_body);
    let new = entries(body);
    // The longest run of the old entries the fresh part opens with: a
    // window that slid keeps a later run, a part that grew keeps them all.
    let kept = (0..old.len())
        .map(|start| {
            old[start..]
                .iter()
                .zip(&new)
                .take_while(|(was, is)| was == is)
                .count()
        })
        .max()
        .unwrap_or(0);
    if kept == 0 || kept == new.len() {
        return None;
    }
    Some(format!("More of: {first}\n{}", new[kept..].join("\n")))
}

/// A part's lines, an indented line kept with the line it belongs to (the
/// tools a chat message's turn used).
fn entries(body: &str) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    for line in body.lines() {
        match entries.last_mut() {
            Some(entry) if line.starts_with("  ") => {
                entry.push('\n');
                entry.push_str(line);
            }
            _ => entries.push(line.to_string()),
        }
    }
    entries
}

/// A line for the speakable channel, in pieces the sideband takes, split on
/// character boundaries.
fn context_pieces(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut piece = String::new();
    for character in text.chars() {
        if piece.len() + character.len_utf8() > CONTEXT_BYTES {
            pieces.push(std::mem::take(&mut piece));
        }
        piece.push(character);
    }
    if !piece.is_empty() {
        pieces.push(piece);
    }
    pieces
}

/// How soon after a reply's first chunk the window starts playing it
/// (`PCM_LEAD_S` in `ui/src/voice/player.ts`).
const PLAYER_LEAD: Duration = Duration::from_millis(80);

/// How one reply's speech went to the window, for the log: its chunks, their
/// sizes, and how late the latest one went against a player that starts the
/// reply [`PLAYER_LEAD`] after its first chunk and plays the rest back to
/// back. Late means the player ran dry before it, a gap in the speech
/// before any transport to the window adds its own (task-592). Speech from
/// the track adds its frames and packets ([`Output::reply_line`]).
#[derive(Default)]
pub(super) struct Arrival {
    first: Option<Instant>,
    played: Duration,
    chunks: u32,
    smallest: Option<Duration>,
    largest: Duration,
    late: Duration,
}

impl Arrival {
    pub(super) fn chunk(&mut self, at: Instant, bytes: usize) {
        let length = Duration::from_secs_f64(bytes as f64 / 2.0 / f64::from(RATE));
        let first = *self.first.get_or_insert(at);
        let due = first + PLAYER_LEAD + self.played;
        self.late = self.late.max(at.saturating_duration_since(due));
        self.played += length;
        self.chunks += 1;
        self.smallest = Some(
            self.smallest
                .map_or(length, |smallest| smallest.min(length)),
        );
        self.largest = self.largest.max(length);
    }

    /// The reply's line, with what came outside a reply since the last one;
    /// `None` when the reply had no speech.
    pub(super) fn line(&self, outside: (u32, u32)) -> Option<String> {
        self.first?;
        Some(format!(
            "[voice] GPT-Live reply audio: {} ms in {} chunks of {}-{} ms, latest {} ms late against a {} ms start; outside a reply {} quiet chunks dropped, {} audible kept",
            self.played.as_millis(),
            self.chunks,
            self.smallest.unwrap_or_default().as_millis(),
            self.largest.as_millis(),
            self.late.as_millis(),
            PLAYER_LEAD.as_millis(),
            outside.0,
            outside.1,
        ))
    }
}

fn silent(pcm: &[u8]) -> bool {
    pcm.as_chunks::<2>()
        .0
        .iter()
        .all(|pair| i32::from(i16::from_le_bytes(*pair)).abs() < SILENT_PEAK)
}

/// What the sideband says, turned into the call's events.
#[derive(Default)]
pub(super) struct Heard {
    /// The model is in a reply, so its silence is part of it.
    speaking: bool,
    /// The person has started a turn the caller was told of.
    person: bool,
    /// Speech chunks that came outside a reply: quiet ones, dropped, and
    /// audible ones, kept. Counted for the log ([`Arrival`]).
    outside: (u32, u32),
}

/// The PCM of one sideband speech chunk.
fn audio_delta(event: &Value) -> Result<Vec<u8>, ()> {
    let delta = event["delta"]
        .as_str()
        .or(event["audio"].as_str())
        .ok_or(())?;
    let pcm = STANDARD.decode(delta).map_err(|_| ())?;
    if !pcm.len().is_multiple_of(2) {
        return Err(());
    }
    Ok(pcm)
}

impl Heard {
    /// One chunk of the sideband's speech, dropped when it is quiet outside
    /// a reply.
    pub(super) fn audio(&mut self, pcm: Vec<u8>) -> Vec<RealtimeEvent> {
        if pcm.is_empty() {
            return Vec::new();
        }
        let quiet = silent(&pcm);
        if !self.speaking {
            if quiet {
                self.outside.0 += 1;
            } else {
                self.outside.1 += 1;
            }
        }
        if !self.speaking && quiet {
            Vec::new()
        } else {
            vec![RealtimeEvent::Audio(pcm)]
        }
    }

    pub(super) fn event(&mut self, event: &Value) -> Result<Vec<RealtimeEvent>, ()> {
        let text = |value: &Value| value.as_str().map(str::to_string).ok_or(());
        Ok(match event["type"].as_str().ok_or(())? {
            "session.output_audio.delta" | "output_audio.delta" => self.audio(audio_delta(event)?),
            "output_transcript.added" => {
                self.speaking = true;
                vec![RealtimeEvent::Saying(text(&event["item"]["text"])?)]
            }
            "turn.created" if event["turn"]["role"] == "assistant" => {
                self.speaking = true;
                Vec::new()
            }
            "turn.created" | "input_transcript.added" if !self.person => {
                // The person talks: the server has stopped the model, and
                // the caller stops what it is still playing.
                self.person = true;
                vec![RealtimeEvent::SpeechStarted]
            }
            "turn.done" => {
                let turn = &event["turn"];
                let words = turn["transcript"].as_str().unwrap_or_default().trim();
                if turn["role"] == "assistant" {
                    self.speaking = false;
                    vec![RealtimeEvent::ResponseDone]
                } else {
                    self.person = false;
                    vec![RealtimeEvent::Heard(words.into())]
                }
            }
            "delegation.created" => {
                let item = &event["item"];
                if item["target"] != "client" {
                    return Ok(Vec::new());
                }
                let words: Vec<&str> = item["content"]
                    .as_array()
                    .ok_or(())?
                    .iter()
                    .filter(|part| part["type"] == "input_text")
                    .filter_map(|part| part["text"].as_str())
                    .collect();
                vec![RealtimeEvent::Delegated {
                    call_id: text(&item["id"])?,
                    text: words.join(" "),
                }]
            }
            "error" => {
                vec![RealtimeEvent::Refused {
                    code: event["error"]["code"]
                        .as_str()
                        .filter(|code| {
                            code.len() <= 64
                                && code.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric()
                                        || matches!(byte, b'_' | b'.' | b'-')
                                })
                        })
                        .map(str::to_string),
                }]
            }
            _ => Vec::new(),
        })
    }
}

/// One sideband event as the log reads it: its type and, for a few kinds, a
/// size, a role, a channel or a code, never what was said, the
/// instructions, an id or a credential. Speech chunks are left out: each
/// reply's are summed up as it ends ([`Arrival`]). A session the server
/// reports is compared with the `sent` bytes of instructions the call was
/// created with ([`session_echo`]).
pub(super) fn traced(event: &Value, sent: usize) -> Option<String> {
    let kind = event["type"].as_str().unwrap_or("none");
    if matches!(kind, "output_audio.delta" | "session.output_audio.delta") {
        return None;
    }
    let mut line = format!("event={}", log_name(kind));
    let bytes = |content: &Value| -> usize {
        content
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| part["text"].as_str())
            .map(str::len)
            .sum()
    };
    match kind {
        "error" => {
            let code = event["error"]["code"].as_str().unwrap_or("none");
            let _ = write!(line, " code={}", log_name(code));
        }
        "delegation.created" => {
            let item = &event["item"];
            let target = item["target"].as_str().unwrap_or("none");
            let _ = write!(
                line,
                " target={} text_bytes={}",
                log_name(target),
                bytes(&item["content"])
            );
        }
        "session.context.append" | "delegation.context.append" => {
            let channel = event["channel"].as_str().unwrap_or("none");
            let _ = write!(
                line,
                " channel={} bytes={}",
                log_name(channel),
                bytes(&event["content"])
            );
        }
        "turn.created" | "turn.done" => {
            let turn = &event["turn"];
            let role = turn["role"].as_str().unwrap_or("none");
            let _ = write!(line, " role={}", log_name(role));
            if let Some(words) = turn["transcript"].as_str() {
                let _ = write!(line, " transcript_bytes={}", words.len());
            }
        }
        "input_transcript.added" | "output_transcript.added" => {
            let words = event["item"]["text"].as_str().unwrap_or_default();
            let _ = write!(line, " text_bytes={}", words.len());
        }
        _ if event["session"].is_object() => {
            let _ = write!(line, " {}", session_echo(&event["session"], sent));
        }
        _ => {}
    }
    Some(line)
}

/// What the server reports of the session it holds, for the log: the
/// length of the instructions it echoes against the `sent` bytes the call
/// was created with, when it echoes them, and the names of the fields it
/// reports, never their values.
pub(super) fn session_echo(session: &Value, sent: usize) -> String {
    let mut line = match session["instructions"].as_str() {
        Some(echo) if echo.len() == sent => format!("instructions={} bytes as sent", echo.len()),
        Some(echo) => format!("instructions={} bytes of {sent} sent", echo.len()),
        None => format!("instructions=not echoed of {sent} sent"),
    };
    let mut fields: Vec<String> = session
        .as_object()
        .into_iter()
        .flatten()
        .map(|(field, _)| log_name(field))
        .collect();
    fields.sort();
    let _ = write!(line, " fields={}", fields.join(","));
    line
}

/// A name the server gave (an event type, a code, a channel) as the log
/// takes it: as given when it is a short plain identifier, else a marker,
/// so no text the server sends can forge or fill a log line.
fn log_name(name: &str) -> String {
    let plain = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'));
    if plain {
        name.to_string()
    } else {
        "unrecognised".to_string()
    }
}

/// What a command puts on the sideband, in the order it is sent: the one
/// place a [`Command`] becomes GPT-Live's wire, which the adapter contract
/// test reads. The person's audio goes to the peer, not here. A new
/// standing context is what changed of it, as quiet context ([`Standing`]).
pub(crate) fn sideband_events(standing: &mut Standing, command: &Command) -> Vec<Value> {
    let append = |kind: &str, delegation: Option<&str>, channel: &str, text: &str| {
        context_pieces(text)
            .into_iter()
            .map(|piece| {
                let mut event = json!({
                    "type": kind,
                    "channel": channel,
                    "content": [{"type": "input_text", "text": piece}],
                });
                if let Some(id) = delegation {
                    event["delegation_item_id"] = json!(id);
                }
                event
            })
            .collect()
    };
    match command {
        Command::Instructions(text) => standing
            .update(text)
            .map(|update| append("session.context.append", None, "commentary", &update))
            .unwrap_or_default(),
        Command::Audio(_) => Vec::new(),
        Command::Say(line) => append("session.context.append", None, "speakable", line),
        // A text turn from the caller is context for the model, not
        // something to say aloud.
        Command::Text(text) => append("session.context.append", None, "commentary", text),
        // What a delegation found, or a refusal, goes back on it as
        // speakable context, which the model says in its own words, as
        // Codex sends a delegation's answer (no channel is speakable); a
        // plain hand-off the model already acknowledged goes back as
        // nothing.
        Command::ToolResult {
            call_id,
            output,
            reply,
        } => {
            if !reply || output.is_empty() {
                return Vec::new();
            }
            append(
                "delegation.context.append",
                Some(call_id),
                "speakable",
                output,
            )
        }
        // The server handles spoken barge-in. A tap also needs to tell
        // its context that generated speech was not heard to the end.
        Command::Truncate { played_ms } => append(
            "session.context.append",
            None,
            "commentary",
            &interrupted(*played_ms),
        ),
    }
}

/// What the model is told of a reply the caller cut by a tap.
fn interrupted(played_ms: u32) -> String {
    format!(
        "The caller interrupted playback at {played_ms} ms. The last reply was not heard to the end. Answer the interruption; do not resume the unfinished speech."
    )
}

/// The person's audio waiting for the pacer, at 48 kHz.
#[derive(Default)]
struct Mic {
    samples: VecDeque<i16>,
    /// The last sample of the previous frame, to interpolate across frames.
    last: i16,
}

impl Mic {
    /// 24 kHz PCM16 in, doubled to 48 kHz by interpolation.
    fn push(&mut self, pcm: &[u8]) {
        for pair in pcm.as_chunks::<2>().0 {
            let sample = i16::from_le_bytes(*pair);
            let between = i32::midpoint(i32::from(self.last), i32::from(sample)) as i16;
            self.samples.push_back(between);
            self.samples.push_back(sample);
            self.last = sample;
        }
        while self.samples.len() > MIC_BACKLOG {
            self.samples.pop_front();
        }
    }

    /// The next 20 ms, or silence when there is not enough.
    fn packet(&mut self) -> [i16; PACKET_SAMPLES] {
        let mut packet = [0; PACKET_SAMPLES];
        if self.samples.len() >= PACKET_SAMPLES {
            for (slot, sample) in packet.iter_mut().zip(self.samples.drain(..PACKET_SAMPLES)) {
                *slot = sample;
            }
        }
        packet
    }
}

/// The call's WebRTC side: one Opus track each way on one `sendrecv`
/// transceiver (what `add_track` makes, as in Codex's `transport.rs`), and
/// an `oai-events` channel the server expects to see open.
struct Peer {
    connection: Arc<dyn PeerConnection>,
    track: Arc<TrackLocalStaticSample>,
    ssrc: u32,
    gathered: Arc<Notify>,
    failed: Arc<Notify>,
    /// The model's speech off the remote track.
    heard: mpsc::Receiver<FromTrack>,
}

struct PeerEvents {
    gathered: Arc<Notify>,
    failed: Arc<Notify>,
    heard: mpsc::Sender<FromTrack>,
}

/// Reads the remote track for as long as it lasts: its codec once it opens,
/// then each Opus packet stamped as it came. A driver that falls behind
/// loses packets, which the jitter buffer conceals, rather than this piling
/// them up.
async fn read_track(track: Arc<dyn TrackRemote>, heard: mpsc::Sender<FromTrack>) {
    if track.kind().await != RtpCodecKind::Audio {
        return;
    }
    let mut other = false;
    while let Some(event) = track.poll().await {
        let message = match event {
            TrackRemoteEvent::OnOpen(init) => {
                FromTrack::Opened(track::codec_line(track.codec(init.ssrc).await.as_ref()))
            }
            TrackRemoteEvent::OnRtpPacket(packet) if packet.header.payload_type == OPUS_PAYLOAD => {
                FromTrack::Packet(Rtp {
                    sequence: packet.header.sequence_number,
                    payload: packet.payload,
                    at: Instant::now(),
                })
            }
            TrackRemoteEvent::OnRtpPacket(packet) => {
                if !std::mem::replace(&mut other, true) {
                    eprintln!(
                        "[voice] GPT-Live track packets of payload type {} are not Opus ({OPUS_PAYLOAD}) and are ignored",
                        packet.header.payload_type
                    );
                }
                continue;
            }
            TrackRemoteEvent::OnEnded => break,
            _ => continue,
        };
        if let Err(mpsc::error::TrySendError::Closed(_)) = heard.try_send(message) {
            break;
        }
    }
}

#[async_trait]
impl PeerConnectionEventHandler for PeerEvents {
    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        tokio::spawn(read_track(track, self.heard.clone()));
    }

    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            self.gathered.notify_one();
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if matches!(
            state,
            RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed
        ) {
            self.failed.notify_one();
        }
    }
}

impl Peer {
    async fn new() -> Result<Self, ()> {
        let codec = RTCRtpCodec {
            mime_type: "audio/opus".into(),
            clock_rate: OPUS_RATE,
            channels: 2,
            sdp_fmtp_line: "minptime=10;useinbandfec=1".into(),
            rtcp_feedback: vec![],
        };
        let mut media = MediaEngine::default();
        media
            .register_codec(
                RTCRtpCodecParameters {
                    rtp_codec: codec.clone(),
                    payload_type: OPUS_PAYLOAD,
                },
                RtpCodecKind::Audio,
            )
            .map_err(|_| ())?;
        let ssrc: u32 = rand_ssrc();
        let track = Arc::new(
            TrackLocalStaticSample::new(MediaStreamTrack::new(
                "realtime".into(),
                format!("audio-{ssrc}"),
                "microphone".into(),
                RtpCodecKind::Audio,
                vec![RTCRtpEncodingParameters {
                    rtp_coding_parameters: RTCRtpCodingParameters {
                        ssrc: Some(ssrc),
                        ..Default::default()
                    },
                    codec,
                    active: true,
                    ..Default::default()
                }],
            ))
            .map_err(|_| ())?,
        );
        let gathered = Arc::new(Notify::new());
        let failed = Arc::new(Notify::new());
        let (sender, heard) = mpsc::channel(TRACK_QUEUE);
        let connection: Arc<dyn PeerConnection> = Arc::new(
            PeerConnectionBuilder::new()
                .with_media_engine(media)
                .with_handler(Arc::new(PeerEvents {
                    gathered: gathered.clone(),
                    failed: failed.clone(),
                    heard: sender,
                }))
                .with_udp_addrs(vec!["0.0.0.0:0"])
                .with_tcp_addrs(vec!["0.0.0.0:0"])
                .build()
                .await
                .map_err(|_| ())?,
        );
        let peer = Self {
            connection,
            track,
            ssrc,
            gathered,
            failed,
            heard,
        };
        if peer.connection.add_track(peer.track.clone()).await.is_err()
            || peer
                .connection
                .create_data_channel("oai-events", None)
                .await
                .is_err()
        {
            peer.close().await;
            return Err(());
        }
        Ok(peer)
    }

    /// The offer with every local candidate in it: the server does not
    /// trickle.
    async fn offer(&self) -> Result<String, ()> {
        timeout(CONNECT_TIMEOUT, async {
            let offer = self.connection.create_offer(None).await.map_err(|_| ())?;
            self.connection
                .set_local_description(offer)
                .await
                .map_err(|_| ())?;
            self.gathered.notified().await;
            self.connection
                .local_description()
                .await
                .map(|offer| offer.sdp)
                .ok_or(())
        })
        .await
        .map_err(|_| ())?
    }

    async fn answer(&self, sdp: String) -> Result<(), ()> {
        let answer = RTCSessionDescription::answer(sdp).map_err(|_| ())?;
        timeout(
            CONNECT_TIMEOUT,
            self.connection.set_remote_description(answer),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
    }

    async fn send(&self, encoder: &mut opus::Encoder, pcm: &[i16]) -> Result<(), ()> {
        let mut packet = [0u8; 1275];
        let size = encoder.encode(pcm, &mut packet).map_err(|_| ())?;
        timeout(
            PACKET * 5,
            self.track.write_sample(
                self.ssrc,
                OPUS_PAYLOAD,
                &Sample {
                    data: bytes::Bytes::copy_from_slice(&packet[..size]),
                    duration: PACKET,
                    ..Default::default()
                },
                &[],
            ),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
    }

    async fn close(&self) {
        let _ = timeout(CLOSE_TIMEOUT, self.connection.close()).await;
    }
}

fn rand_ssrc() -> u32 {
    let mut bytes = [0u8; 4];
    let _ = getrandom::fill(&mut bytes);
    u32::from_le_bytes(bytes).max(1)
}

enum Next {
    Command(Option<Command>),
    Packet,
    Read(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
    Heard(Option<FromTrack>),
    Due,
    PeerFailed,
    Renew,
    Placed(Result<Box<Placed>, SpeechError>),
}

/// Owns one call, then each call that replaces it: its peer, its sideband and
/// the pacer that feeds the peer.
struct Driver {
    requests: super::diagnostics::Requests,
    /// When the current call was placed, for the log.
    opened: Instant,
    /// The bytes of instructions the current call was created with.
    sent: usize,
    live: GptLive,
    config: RealtimeConfig,
    who: Identity,
    call: String,
    peer: Peer,
    /// The peer's track reader is still there to read from.
    track_open: bool,
    events: mpsc::Sender<Result<RealtimeEvent, SpeechError>>,
    mic: Mic,
    /// The call's speech and turns, from the track and the sideband.
    output: Output,
    /// What was to go on the sideband before the session started; a line
    /// given before then is not spoken. `None` once it has.
    held: Option<Vec<Value>>,
    /// When held lines go out even without the session's word.
    start_by: Instant,
    /// The conversation so far, for the instructions of a replacement call.
    carry: Carry,
    /// The standing context the model holds.
    standing: Standing,
    /// The model's current reply so far.
    saying: String,
    renew_at: Instant,
    /// A replacement call being placed.
    placing: Option<oneshot::Receiver<Result<Box<Placed>, SpeechError>>>,
    /// A replacement ready to switch to, and since when.
    ready: Option<(Box<Placed>, Instant)>,
}

impl Driver {
    async fn run(mut self, mut sideband: Sideband, mut commands: mpsc::Receiver<Command>) {
        match self.drive(&mut sideband, &mut commands).await {
            Ok(()) | Err(SpeechError::Cancelled) => {}
            Err(error) => {
                let _ = self.events.send(Err(error)).await;
            }
        }
        let _ = timeout(CLOSE_TIMEOUT, sideband.close(None)).await;
        self.peer.close().await;
        if let Some((mut ready, _)) = self.ready.take() {
            let _ = timeout(CLOSE_TIMEOUT, ready.sideband.close(None)).await;
            ready.peer.close().await;
        }
    }

    async fn drive(
        &mut self,
        sideband: &mut Sideband,
        commands: &mut mpsc::Receiver<Command>,
    ) -> Result<(), SpeechError> {
        let mut encoder =
            opus::Encoder::new(OPUS_RATE, opus::Channels::Mono, opus::Application::Voip)
                .map_err(|_| self.live.malformed())?;
        let mut pacer = tokio::time::interval(PACKET);
        pacer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let failed = self.peer.failed.clone();
            let renewing = self.placing.is_some() || self.ready.is_some();
            let due = self.output.deadline();
            let next = tokio::select! {
                command = commands.recv() => Next::Command(command),
                _ = pacer.tick() => Next::Packet,
                read = sideband.next() => Next::Read(read),
                heard = self.peer.heard.recv(), if self.track_open => Next::Heard(heard),
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => Next::Due,
                () = failed.notified() => Next::PeerFailed,
                () = sleep_until(self.renew_at), if !renewing => Next::Renew,
                placed = async { self.placing.as_mut().expect("the branch runs only while placing is Some").await }, if self.placing.is_some() => {
                    self.placing = None;
                    Next::Placed(placed.unwrap_or(Err(SpeechError::Cancelled)))
                }
                () = self.events.closed() => return Err(SpeechError::Cancelled),
            };
            if self.held.is_some() && Instant::now() >= self.start_by {
                self.release(sideband).await?;
            }
            match next {
                Next::Command(None) => return Ok(()),
                Next::Command(Some(command)) => self.command(sideband, command).await?,
                Next::Packet => {
                    let packet = self.mic.packet();
                    if self.peer.send(&mut encoder, &packet).await.is_err() {
                        return Err(self.live.unreachable());
                    }
                }
                Next::Read(Some(Ok(Message::Text(text)))) => {
                    let event: Value =
                        serde_json::from_str(&text).map_err(|_| self.live.malformed())?;
                    self.trace("received", &event);
                    if event["type"] == "error" {
                        eprintln!(
                            "[voice] GPT-Live refused: {}",
                            self.requests.refusal(&event, &[&self.who.token])
                        );
                    }
                    if event["type"] == "session.started" {
                        self.started(&event["session"]);
                        self.release(sideband).await?;
                    }
                    let events = self
                        .output
                        .sideband(&event, Instant::now())
                        .map_err(|()| self.live.malformed())?;
                    self.deliver(events).await?;
                }
                Next::Heard(Some(heard)) => {
                    let events = self.output.track(heard, Instant::now());
                    self.deliver(events).await?;
                }
                // The reader is gone: the peer's own failure ends the call.
                Next::Heard(None) => self.track_open = false,
                Next::Due => {
                    let events = self.output.tick(Instant::now());
                    self.deliver(events).await?;
                }
                Next::Read(Some(Ok(Message::Ping(_)))) => {
                    let _ = sideband.flush().await;
                }
                Next::Read(Some(Ok(Message::Binary(_)))) => return Err(self.live.malformed()),
                Next::Read(Some(Ok(_))) => {}
                Next::Read(None | Some(Err(_))) => self.rejoin(sideband).await?,
                Next::PeerFailed => return Err(self.live.unreachable()),
                Next::Renew => self.place_replacement(),
                Next::Placed(Ok(placed)) => self.ready = Some((placed, Instant::now())),
                Next::Placed(Err(SpeechError::Cancelled)) => return Err(SpeechError::Cancelled),
                // The old call still has minutes; try again before they run out.
                Next::Placed(Err(_)) => self.renew_at = Instant::now() + RENEW_RETRY,
            }
            let due = self.ready.as_ref().is_some_and(|(_, since)| {
                !self.output.speaking() || since.elapsed() >= SWITCH_WAIT
            });
            if due {
                self.switch(sideband).await?;
            }
        }
    }

    /// The server's end for this session brings renewal forward to five
    /// minutes before it.
    fn started(&mut self, session: &Value) {
        let Some(expires) = session["expires_at"].as_u64() else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let left = Duration::from_secs(expires.saturating_sub(now));
        self.renew_at = self
            .renew_at
            .min(Instant::now() + left.saturating_sub(RENEW_EARLY));
    }

    /// What each side said joins the transcript a replacement carries.
    fn note(&mut self, event: &RealtimeEvent) {
        match event {
            RealtimeEvent::Saying(piece) => self.saying.push_str(piece),
            RealtimeEvent::ResponseDone => {
                let words = std::mem::take(&mut self.saying);
                self.carry.push("You", &words);
            }
            RealtimeEvent::Heard(words) if !words.is_empty() => self.carry.push("Caller", words),
            _ => {}
        }
    }

    /// One sideband event, received, sent or held for the session to start,
    /// as one line in the style of the socket providers' turn traces.
    fn trace(&self, direction: &str, event: &Value) {
        if let Some(line) = traced(event, self.sent) {
            eprintln!(
                "[voice] {MODEL} session={} +{}ms {direction} {line} speaking={} person={}",
                self.who.session,
                self.opened.elapsed().as_millis(),
                self.output.heard.speaking,
                self.output.heard.person,
            );
        }
    }

    /// How a reply's speech went to the window, logged as it ends.
    fn tally(&mut self, event: &RealtimeEvent) {
        if matches!(event, RealtimeEvent::ResponseDone)
            && let Some(line) = self.output.reply_line()
        {
            eprintln!("{line}");
        }
    }

    /// The call's events, noted for a replacement and the log, to the caller.
    async fn deliver(&mut self, events: Vec<RealtimeEvent>) -> Result<(), SpeechError> {
        for event in events {
            self.note(&event);
            self.tally(&event);
            self.emit(event).await?;
        }
        Ok(())
    }

    /// Places the replacement in the background, so the call goes on while
    /// it connects. It carries the conversation as it stands; what is said
    /// while it connects is lost to it, as on the socket providers' renewal.
    fn place_replacement(&mut self) {
        let (done, placing) = oneshot::channel();
        let live = self.live.clone();
        let config = self.config.clone();
        let carry = self.carry.clone();
        tokio::spawn(async move {
            let _ = done.send(live.place(&config, &carry).await.map(Box::new));
        });
        self.placing = Some(placing);
    }

    /// Moves the call onto its replacement and hangs up the old one.
    async fn switch(&mut self, sideband: &mut Sideband) -> Result<(), SpeechError> {
        let Some((placed, _)) = self.ready.take() else {
            return Ok(());
        };
        let Placed {
            who,
            call,
            peer,
            sideband: fresh,
            instructions,
            sent,
        } = *placed;
        let mut old_sideband = std::mem::replace(sideband, fresh);
        let old_peer = std::mem::replace(&mut self.peer, peer);
        self.who = who;
        self.call = call;
        tokio::spawn(async move {
            let _ = timeout(CLOSE_TIMEOUT, old_sideband.close(None)).await;
            old_peer.close().await;
        });
        let now = Instant::now();
        eprintln!(
            "[voice] {MODEL} session={} switched to the replacement call",
            self.who.session
        );
        self.opened = now;
        self.sent = sent;
        // The replacement's track has been up while it waited: what it
        // queued is old, but shows it delivers.
        let mut delivered = false;
        let mut codec = None;
        while let Ok(heard) = self.peer.heard.try_recv() {
            match heard {
                FromTrack::Opened(line) => codec = Some(line),
                FromTrack::Packet(_) => delivered = true,
            }
        }
        self.track_open = true;
        let events = self.output.switched(delivered, codec, now);
        self.deliver(events).await?;
        self.saying.clear();
        self.held = Some(Vec::new());
        self.start_by = now + START_WAIT;
        self.renew_at = now + self.live.renew_after;
        // The replacement holds the context as it was when it was placed;
        // what changed since goes in once its session starts.
        self.standing = Standing::new(&instructions);
        let latest = Command::Instructions(self.config.instructions.clone());
        for event in sideband_events(&mut self.standing, &latest) {
            self.send(sideband, event).await?;
        }
        self.emit(RealtimeEvent::Renewed).await
    }

    async fn emit(&mut self, event: RealtimeEvent) -> Result<(), SpeechError> {
        self.events
            .send(Ok(event))
            .await
            .map_err(|_| SpeechError::Cancelled)
    }

    async fn command(
        &mut self,
        sideband: &mut Sideband,
        command: Command,
    ) -> Result<(), SpeechError> {
        match &command {
            Command::Instructions(text) => self.config.instructions.clone_from(text),
            Command::Audio(pcm) => self.mic.push(pcm),
            Command::Truncate { played_ms } => {
                self.carry.push("Playback", &interrupted(*played_ms));
            }
            Command::Say(_) | Command::Text(_) | Command::ToolResult { .. } => {}
        }
        for event in sideband_events(&mut self.standing, &command) {
            self.send(sideband, event).await?;
        }
        Ok(())
    }

    /// Sends what waited for the session to start.
    async fn release(&mut self, sideband: &mut Sideband) -> Result<(), SpeechError> {
        for event in self.held.take().unwrap_or_default() {
            self.send(sideband, event).await?;
        }
        Ok(())
    }

    async fn send(&mut self, sideband: &mut Sideband, event: Value) -> Result<(), SpeechError> {
        if self.held.is_some() {
            self.trace("held", &event);
        }
        if let Some(held) = &mut self.held {
            held.push(event);
            return Ok(());
        }
        let mut event = event;
        self.requests.stamp(&mut event);
        self.trace("sent", &event);
        let text = event.to_string();
        if sideband
            .send(Message::Text(text.clone().into()))
            .await
            .is_ok()
        {
            return Ok(());
        }
        self.rejoin(sideband).await?;
        sideband
            .send(Message::Text(text.into()))
            .await
            .map_err(|_| self.live.unreachable())
    }

    /// The call outlives its sideband: a dropped one is joined again. A call
    /// the server no longer knows has ended.
    async fn rejoin(&mut self, sideband: &mut Sideband) -> Result<(), SpeechError> {
        eprintln!(
            "[voice] {MODEL} session={} +{}ms sideband lost; rejoining",
            self.who.session,
            self.opened.elapsed().as_millis()
        );
        self.emit(RealtimeEvent::Reconnecting).await?;
        let mut wait = REJOIN_WAIT;
        for _ in 0..REJOINS {
            sleep(wait).await;
            match self.live.join(&self.who, &self.call).await {
                Ok(fresh) => {
                    let mut old = std::mem::replace(sideband, fresh);
                    let _ = timeout(CLOSE_TIMEOUT, old.close(None)).await;
                    self.output.heard = Heard::default();
                    return self.emit(RealtimeEvent::Renewed).await;
                }
                Err(SpeechError::Refused {
                    status: 404 | 410, ..
                }) => {
                    return Err(self.live.unreachable());
                }
                Err(SpeechError::Unreachable { .. }) => wait *= 2,
                Err(error) => return Err(error),
            }
        }
        Err(self.live.unreachable())
    }
}

#[cfg(test)]
mod tests;
