//! Gemini Live on a Google API key: one WebSocket to
//! `generativelanguage.googleapis.com` speaking `BidiGenerateContent`
//! (https://ai.google.dev/api/live, now served at
//! https://aistudio.google.com/api-reference/live), with the key in the
//! `x-goog-api-key` header, never in the URL, as the desk's other Gemini
//! requests send it.
//!
//! The session opens with a `setup` that carries the standing context as the
//! system instruction, the front's tools as `NON_BLOCKING` function
//! declarations with their JSON Schema, the voice, transcription both ways,
//! a tight context window and session resumption, and waits for
//! `setupComplete` before anything else goes. The person's audio goes up at
//! 16 kHz as it came ([`Realtime::input_rate`]); the model's speech comes
//! back as 24 kHz PCM in `serverContent.modelTurn.parts`.
//!
//! What the protocol leaves to the client, and how this adapter does it:
//!
//! - **A new standing context** is a `contextUpdate` of the system
//!   instruction (gemini-4-live only, "Mid-session instruction and tool
//!   updates" in the session management guide). It waits for the reply in
//!   progress to end, latest wins, so it never lands mid-sentence.
//! - **A result** is a `toolResponse` that names the call it answers. One
//!   the model should speak after is scheduled `WHEN_IDLE`, one it should not
//!   `SILENT`, so no reply is asked for at all. A result for a call the
//!   server cancelled is not sent. A session resumed by its handle still
//!   waits for its calls' results and is sent them; a fresh session knows
//!   none of the old one's calls, so it is told in its transcript that each
//!   was taken, and their results are not sent. A call a resumed session
//!   sends again is taken once.
//! - **A line to say, or a text turn,** is a `clientContent` user turn, which
//!   cuts off any reply in progress, so it waits until the model and the
//!   caller are both quiet and goes one at a time, each once.
//! - **The caller's words** come as transcription pieces in no guaranteed
//!   order against the reply. They are gathered into one
//!   [`RealtimeEvent::Heard`] per caller turn, and a tool call the model
//!   makes before that turn's words are in is held until they are (or a
//!   bounded wait passes), because the core admits work only on the
//!   person's fresh words. A turn whose words do not come in that wait is
//!   heard with none, which the core takes as a turn that asked for
//!   nothing, so the held call is not admitted on an earlier turn's words.
//! - **A barge-in** is `interrupted`: the caller's turn starts, and what is
//!   left of the cut reply is dropped. Gemini keeps in its history only
//!   what it sent, so a report of how much played has no wire event; it is
//!   noted in the transcript a fresh session carries.
//! - **The connection lasts about ten minutes.** A `goAway` moves the call to
//!   a new connection between replies, resumed from the latest
//!   `sessionResumptionUpdate` handle; a lost connection reconnects the
//!   same way. Without a handle, or when the server refuses it, a fresh
//!   session starts with the conversation's transcript ([`Carry`]).

use super::socket::Carry;
use super::{Command, Realtime, RealtimeConfig, RealtimeEvent, RealtimeInput, RealtimeSession};
use crate::speech::{Endpoint, SpeechError, SpeechId};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as WsError, Message, error::ProtocolError};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// The one Live model this adapter opens: the documented current model, on
/// which mid-session instruction updates and response scheduling exist.
/// https://aistudio.google.com/docs/models/gemini-4-live
pub const MODEL: &str = "gemini-4-live";
const ROUTE: &str = "ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
/// Gemini hears 16 kHz natively and resamples anything else; it always
/// speaks 24 kHz.
const INPUT_RATE: u32 = 16_000;
const OUTPUT_RATE: u32 = 24_000;
/// The context, in tokens, past which Gemini drops the oldest turns down to
/// half of it. Audio is about 25 tokens a second and every retained token is
/// billed again on every turn, with no caching, so the window is kept tight:
/// about ten minutes of one voice. The documented default is 80% of 131,072.
const COMPRESS_AT_TOKENS: u32 = 16_000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
/// An unreachable server is retried this many times, a doubling wait apart.
const RECONNECTS: u32 = 3;
const RECONNECT_WAIT: Duration = Duration::from_millis(250);
/// A `goAway` is acted on this long before the time it gives is up.
const GOAWAY_MARGIN: Duration = Duration::from_secs(2);
/// One server message, a base64 speech chunk at most.
const MESSAGE_LIMIT: usize = 4 << 20;
const COMMAND_QUEUE: usize = 64;
const EVENT_QUEUE: usize = 256;

/// The waits the adapter keeps for want of a signal from the server.
#[derive(Clone, Copy, Debug)]
struct Waits {
    /// More of the caller's words may follow the last piece this long after
    /// their turn ended.
    settle: Duration,
    /// A caller turn whose words have not come is given up this long after
    /// it ended, and what it held goes on with what there is.
    words: Duration,
    /// A caller turn with no end from the server ends this long after its
    /// last sign.
    caller_quiet: Duration,
    /// A reply asked for, or owed to the caller, that has not started by
    /// then no longer holds back a line to say.
    reply: Duration,
    /// The microphone is taken as paused after this long without audio, and
    /// the server is told the stream ended so it flushes what it holds.
    mic_pause: Duration,
}

const WAITS: Waits = Waits {
    settle: Duration::from_millis(300),
    words: Duration::from_millis(1_500),
    caller_quiet: Duration::from_secs(3),
    reply: Duration::from_secs(10),
    mic_pause: Duration::from_secs(1),
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Whether a plain `http` base may be opened: only in tests, whose server
/// is on this machine. The product never sends the key in the clear.
const PLAIN_ALLOWED: bool = cfg!(any(test, feature = "test-support"));

/// The WebSocket scheme for a base URL's scheme, or `None` when the key
/// may not go there: `https` always, `http` only when `plain` allows it.
fn socket_scheme(scheme: &str, plain: bool) -> Option<&'static str> {
    match scheme {
        "https" => Some("wss"),
        "http" if plain => Some("ws"),
        _ => None,
    }
}

#[derive(Clone)]
pub struct GeminiLive {
    endpoint: Endpoint,
    waits: Waits,
}

impl GeminiLive {
    /// Gemini Live on the Google API key `endpoint` holds.
    pub fn new(endpoint: Endpoint) -> Self {
        Self {
            endpoint,
            waits: WAITS,
        }
    }

    fn malformed(&self) -> SpeechError {
        SpeechError::Malformed {
            provider_id: self.endpoint.provider_id.clone(),
        }
    }

    fn unreachable(&self) -> SpeechError {
        SpeechError::Unreachable {
            provider_id: self.endpoint.provider_id.clone(),
        }
    }

    fn socket_error(&self, error: WsError) -> SpeechError {
        // Neither the server's body nor a transport error may carry words or keys out.
        match error {
            WsError::Http(response) => SpeechError::Refused {
                provider_id: self.endpoint.provider_id.clone(),
                status: response.status().as_u16(),
            },
            WsError::Capacity(_) | WsError::Protocol(_) | WsError::Utf8(_) => self.malformed(),
            _ => self.unreachable(),
        }
    }

    /// A closed connection's code and reason for the log, the key scrubbed.
    fn log_close(&self, frame: Option<&CloseFrame>) {
        let secrets: Vec<&str> = self.endpoint.key.iter().map(String::as_str).collect();
        let (code, reason) = frame.map_or((0, ""), |frame| {
            (u16::from(frame.code), frame.reason.as_str())
        });
        eprintln!(
            "[voice] {MODEL} closed the connection: code={code} reason={}",
            super::diagnostics::sanitize(reason, &secrets)
        );
    }

    /// A connection that has taken `setup` with `instructions` as its
    /// system instruction, resuming the session `handle` names when given.
    async fn connect(
        &self,
        config: &RealtimeConfig,
        instructions: &str,
        handle: Option<&str>,
    ) -> Result<Socket, SpeechError> {
        let mut url = url::Url::parse(&format!(
            "{}/{ROUTE}",
            self.endpoint.base_url.trim_end_matches('/')
        ))
        .map_err(|_| self.malformed())?;
        let scheme = socket_scheme(url.scheme(), PLAIN_ALLOWED).ok_or_else(|| self.malformed())?;
        url.set_scheme(scheme).map_err(|()| self.malformed())?;
        hotline_room::tls::install_crypto_provider();
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| self.malformed())?;
        let key = self
            .endpoint
            .key
            .as_deref()
            .ok_or_else(|| self.malformed())?;
        let mut header = http::HeaderValue::from_str(key).map_err(|_| self.malformed())?;
        header.set_sensitive(true);
        request.headers_mut().insert("x-goog-api-key", header);
        let limits = WebSocketConfig::default()
            .max_message_size(Some(MESSAGE_LIMIT))
            .max_frame_size(Some(MESSAGE_LIMIT));
        let (mut socket, _) = timeout(
            CONNECT_TIMEOUT,
            tokio_tungstenite::connect_async_with_config(request, Some(limits), true),
        )
        .await
        .map_err(|_| self.unreachable())?
        .map_err(|error| self.socket_error(error))?;
        let setup = setup(config, instructions, handle);
        socket
            .send(Message::Text(setup.to_string().into()))
            .await
            .map_err(|error| self.socket_error(error))?;
        timeout(CONNECT_TIMEOUT, async {
            loop {
                match self.read(&mut socket).await? {
                    Read::Message(message) if message.get("setupComplete").is_some() => {
                        return Ok(());
                    }
                    Read::Message(_) => {}
                    // A refused setup closes the connection with a reason;
                    // a server that is away or failing is only unreachable.
                    Read::Lost(frame) => {
                        self.log_close(frame.as_ref());
                        let retry = frame.as_ref().is_none_or(|frame| {
                            matches!(u16::from(frame.code), 1001 | 1006 | 1011 | 1012 | 1013)
                        });
                        return Err(if retry {
                            self.unreachable()
                        } else {
                            self.malformed()
                        });
                    }
                }
            }
        })
        .await
        .map_err(|_| self.unreachable())??;
        Ok(socket)
    }

    async fn read(&self, socket: &mut Socket) -> Result<Read, SpeechError> {
        loop {
            let message = match socket.next().await {
                None => return Ok(Read::Lost(None)),
                // A peer that vanished is a lost connection, not a bad one.
                Some(Err(WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake))) => {
                    return Ok(Read::Lost(None));
                }
                Some(Err(error)) => {
                    return match self.socket_error(error) {
                        error @ SpeechError::Malformed { .. } => Err(error),
                        _ => Ok(Read::Lost(None)),
                    };
                }
                Some(Ok(message)) => message,
            };
            // The server's JSON may come in a text or a binary frame.
            let bytes = match message {
                Message::Text(text) => text.as_bytes().to_vec(),
                Message::Binary(bytes) => bytes.to_vec(),
                Message::Close(frame) => return Ok(Read::Lost(frame)),
                // Tungstenite queues the pong; flushing sends it.
                Message::Ping(_) => {
                    if socket.flush().await.is_err() {
                        return Ok(Read::Lost(None));
                    }
                    continue;
                }
                Message::Pong(_) | Message::Frame(_) => continue,
            };
            let message: Value = serde_json::from_slice(&bytes).map_err(|_| self.malformed())?;
            if !message.is_object() {
                return Err(self.malformed());
            }
            return Ok(Read::Message(message));
        }
    }
}

#[async_trait]
impl Realtime for GeminiLive {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: self.endpoint.provider_id.clone(),
            model_id: MODEL.into(),
            voice: None,
        }
    }

    fn is_subscription(&self) -> bool {
        false
    }

    fn input_rate(&self) -> u32 {
        INPUT_RATE
    }

    async fn open(&self, config: RealtimeConfig) -> Result<RealtimeSession, SpeechError> {
        if config.output_rate != OUTPUT_RATE {
            return Err(SpeechError::UnsupportedFormat(format!(
                "PCM at {} Hz",
                config.output_rate
            )));
        }
        if !(8_000..=48_000).contains(&config.input_rate) {
            return Err(SpeechError::UnsupportedFormat(format!(
                "PCM at {} Hz",
                config.input_rate
            )));
        }
        let socket = self.connect(&config, &config.instructions, None).await?;
        let (commands, command_queue) = mpsc::channel(COMMAND_QUEUE);
        let (event_queue, events) = mpsc::channel(EVENT_QUEUE);
        let driver = Driver::new(self.clone(), config, event_queue);
        tokio::spawn(driver.run(socket, command_queue));
        Ok(RealtimeSession {
            input: RealtimeInput { commands },
            events,
        })
    }
}

/// The first message on a connection: the call's whole configuration.
fn setup(config: &RealtimeConfig, instructions: &str, handle: Option<&str>) -> Value {
    let declarations: Vec<Value> = config
        .tools
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.description,
                "parametersJsonSchema": tool.parameters,
                "behavior": "NON_BLOCKING",
            })
        })
        .collect();
    let mut setup = json!({
        "model": format!("models/{MODEL}"),
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": config.voice}}},
        },
        "systemInstruction": {"parts": [{"text": instructions}]},
        "inputAudioTranscription": {},
        "outputAudioTranscription": {},
        // Token counts are int64, which protobuf JSON writes as strings.
        "contextWindowCompression": {
            "triggerTokens": COMPRESS_AT_TOKENS.to_string(),
            "slidingWindow": {"targetTokens": (COMPRESS_AT_TOKENS / 2).to_string()},
        },
        "sessionResumption": handle.map_or_else(|| json!({}), |handle| json!({"handle": handle})),
    });
    if !declarations.is_empty() {
        setup["tools"] = json!([{"functionDeclarations": declarations}]);
    }
    json!({"setup": setup})
}

/// A `goAway`'s time left, a protobuf duration such as `"9.5s"`.
fn time_left(value: &Value) -> Option<Duration> {
    let seconds: f64 = value.as_str()?.strip_suffix('s')?.parse().ok()?;
    (seconds.is_finite() && seconds >= 0.0).then(|| Duration::from_secs_f64(seconds))
}

enum Read {
    Message(Value),
    /// The connection ended, with the server's close frame when it sent one.
    Lost(Option<CloseFrame>),
}

enum Next {
    Command(Option<Command>),
    Read(Read),
    Due,
}

/// One turn of the caller's, while its words are gathered.
struct CallerTurn {
    words: String,
    /// The caller was reported speaking ([`RealtimeEvent::SpeechStarted`]).
    reported: bool,
    /// The last sign of it: its start or its latest words.
    last: Instant,
    /// When the server said it ended, if it has.
    ended: Option<Instant>,
    /// The model already answered it, so no reply is owed when it is heard.
    answered: bool,
}

impl CallerTurn {
    fn new(now: Instant, reported: bool) -> Self {
        Self {
            words: String::new(),
            reported,
            last: now,
            ended: None,
            answered: false,
        }
    }

    /// When the turn is heard: after its words settle once it ended, or,
    /// with no words yet, once the wait for them is over.
    fn heard_at(&self, waits: &Waits) -> Option<Instant> {
        let ended = self.ended?;
        let given_up = ended + waits.words;
        if self.words.trim().is_empty() {
            return Some(given_up);
        }
        Some((ended.max(self.last) + waits.settle).min(given_up))
    }
}

/// Owns one call's connections, replacing each as the server requires.
struct Driver {
    voice: GeminiLive,
    /// The call's configuration, its instructions the latest standing context.
    config: RealtimeConfig,
    events: mpsc::Sender<Result<RealtimeEvent, SpeechError>>,
    carry: Carry,
    /// The latest point the session can be resumed from.
    handle: Option<String>,
    /// The name of each call this connection asked for, by id; a result
    /// names both.
    calls: HashMap<String, String>,
    cancelled: HashSet<String>,
    /// Every tool call taken on this call, by id, whatever connection it
    /// came on: one a resumed session sends again is not taken twice.
    taken: HashSet<String>,
    caller: Option<CallerTurn>,
    /// Tool calls waiting for the caller turn they answer to be heard.
    held: Vec<RealtimeEvent>,
    /// Lines to say and text turns, waiting for quiet.
    lines: VecDeque<String>,
    /// The model is in a turn, or one was asked for.
    responding: bool,
    /// A reply asked of the model that has not started, and since when.
    asked: Option<Instant>,
    /// A reply asked for while the model was in a turn: it follows that turn.
    asked_after: bool,
    /// The caller was heard and the model's answer has not started.
    owed: Option<Instant>,
    /// The caller cut the reply: the rest of this turn is dropped.
    cut: bool,
    /// Replies to the caller turn not yet heard: they follow its words in
    /// the transcript.
    answers: Vec<String>,
    /// The current reply's words so far.
    saying: String,
    /// A new standing context waits for the reply in progress to end.
    context_due: bool,
    /// The server is closing this connection: move before then.
    leave_by: Option<Instant>,
    /// Microphone audio was sent and its stream has not been ended.
    mic_at: Option<Instant>,
    opened: Instant,
    trace_id: String,
}

impl Driver {
    fn new(
        voice: GeminiLive,
        config: RealtimeConfig,
        events: mpsc::Sender<Result<RealtimeEvent, SpeechError>>,
    ) -> Self {
        Self {
            voice,
            config,
            events,
            carry: Carry::default(),
            handle: None,
            calls: HashMap::new(),
            cancelled: HashSet::new(),
            taken: HashSet::new(),
            caller: None,
            held: Vec::new(),
            lines: VecDeque::new(),
            responding: false,
            asked: None,
            asked_after: false,
            owed: None,
            cut: false,
            answers: Vec::new(),
            saying: String::new(),
            context_due: false,
            leave_by: None,
            mic_at: None,
            opened: Instant::now(),
            trace_id: uuid::Uuid::new_v4().to_string(),
        }
    }

    async fn run(mut self, mut socket: Socket, mut commands: mpsc::Receiver<Command>) {
        match self.drive(&mut socket, &mut commands).await {
            Ok(()) | Err(SpeechError::Cancelled) => {}
            Err(error) => {
                let _ = self.events.send(Err(error)).await;
            }
        }
        let _ = timeout(CLOSE_TIMEOUT, socket.close(None)).await;
    }

    async fn drive(
        &mut self,
        socket: &mut Socket,
        commands: &mut mpsc::Receiver<Command>,
    ) -> Result<(), SpeechError> {
        loop {
            let due = self.due();
            let next = tokio::select! {
                command = commands.recv() => Next::Command(command),
                read = self.voice.read(socket) => Next::Read(read?),
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => Next::Due,
                () = self.events.closed() => return Err(SpeechError::Cancelled),
            };
            match next {
                Next::Command(None) => return Ok(()),
                Next::Command(Some(command)) => self.command(socket, command).await?,
                Next::Read(Read::Message(message)) => self.message(&message).await?,
                Next::Read(Read::Lost(frame)) => {
                    self.voice.log_close(frame.as_ref());
                    self.reconnect(socket).await?;
                }
                Next::Due => {}
            }
            self.tend(socket).await?;
        }
    }

    /// The soonest moment something waits for.
    fn due(&self) -> Option<Instant> {
        let waits = &self.voice.waits;
        let caller = self.caller.as_ref().and_then(|turn| {
            turn.heard_at(waits)
                .or_else(|| Some(turn.last + waits.caller_quiet))
        });
        [
            caller,
            self.asked.map(|at| at + waits.reply),
            self.owed.map(|at| at + waits.reply),
            self.leave_by,
            self.mic_at.map(|at| at + waits.mic_pause),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Does what has come due, and what waited for quiet once it is quiet.
    async fn tend(&mut self, socket: &mut Socket) -> Result<(), SpeechError> {
        let now = Instant::now();
        let waits = self.voice.waits;
        if let Some(turn) = &mut self.caller
            && turn.ended.is_none()
            && now >= turn.last + waits.caller_quiet
        {
            turn.ended = Some(now);
        }
        if self
            .caller
            .as_ref()
            .and_then(|turn| turn.heard_at(&waits))
            .is_some_and(|at| now >= at)
        {
            self.hear().await?;
        }
        if self.asked.is_some_and(|at| now >= at + waits.reply) {
            eprintln!("[voice] {MODEL}: a reply asked for did not start; lines go on");
            self.asked = None;
            self.responding = false;
        }
        if self.owed.is_some_and(|at| now >= at + waits.reply) {
            self.owed = None;
        }
        if self.mic_at.is_some_and(|at| now >= at + waits.mic_pause) {
            // Paused for over a second: the server flushes what it holds.
            self.mic_at = None;
            self.send(socket, json!({"realtimeInput": {"audioStreamEnd": true}}))
                .await?;
        }
        let quiet = !self.responding
            && self.caller.is_none()
            && self.held.is_empty()
            && self.owed.is_none();
        if self.leave_by.is_some_and(|by| quiet || now >= by) {
            self.wind_down().await?;
            let (fresh, resumed) = self.resume().await?;
            self.replace(socket, fresh, resumed).await;
            self.emit(RealtimeEvent::Renewed).await?;
            return Box::pin(self.tend(socket)).await;
        }
        // A connection about to be left is not updated: the next one opens
        // with the latest context.
        if !self.responding && self.leave_by.is_none() && std::mem::take(&mut self.context_due) {
            let update = json!({"contextUpdate": {
                "systemInstruction": {"parts": [{"text": self.config.instructions}]},
            }});
            self.send(socket, update).await?;
        }
        if quiet && let Some(text) = self.lines.pop_front() {
            let turn = json!({"clientContent": {
                "turns": [{"role": "user", "parts": [{"text": text}]}],
                "turnComplete": true,
            }});
            self.send(socket, turn).await?;
            self.ask();
        }
        Ok(())
    }

    async fn emit(&self, event: RealtimeEvent) -> Result<(), SpeechError> {
        self.events
            .send(Ok(event))
            .await
            .map_err(|_| SpeechError::Cancelled)
    }

    async fn command(&mut self, socket: &mut Socket, command: Command) -> Result<(), SpeechError> {
        match command {
            Command::Instructions(text) => {
                self.config.instructions = text;
                self.context_due = true;
            }
            Command::Audio(pcm) => {
                let audio = json!({"realtimeInput": {"audio": {
                    "data": STANDARD.encode(pcm),
                    "mimeType": format!("audio/pcm;rate={}", self.config.input_rate),
                }}});
                self.send(socket, audio).await?;
                self.mic_at = Some(Instant::now());
            }
            Command::ToolResult {
                call_id,
                output,
                reply,
            } => {
                let Some(name) = self.calls.remove(&call_id) else {
                    // Cancelled by the server, or asked on a connection
                    // that is gone: the session no longer waits for it.
                    self.cancelled.remove(&call_id);
                    eprintln!("[voice] {MODEL}: a result for a call it no longer waits on is not sent");
                    return Ok(());
                };
                // The reference puts `scheduling` on the response; the tool
                // guide's examples put it in the result. Both are sent.
                let scheduling = if reply { "WHEN_IDLE" } else { "SILENT" };
                let response = json!({"toolResponse": {"functionResponses": [{
                    "id": call_id,
                    "name": name,
                    "response": {"output": output, "scheduling": scheduling},
                    "scheduling": scheduling,
                }]}});
                self.send(socket, response).await?;
                if reply {
                    self.ask();
                }
            }
            Command::Say(line) => self.lines.push_back(format!("{}{line}", super::SAY_THIS)),
            Command::Text(text) => self.lines.push_back(text),
            Command::Truncate { played_ms } => self.carry.push(
                "Playback",
                &format!("The caller interrupted the last reply at {played_ms} ms. It was not heard to the end. Answer the interruption instead of continuing it."),
            ),
        }
        Ok(())
    }

    /// A reply was asked of the model: it is owed one from now, or after the
    /// turn it is in.
    fn ask(&mut self) {
        if self.responding && self.asked.is_none() {
            self.asked_after = true;
        } else {
            self.responding = true;
            self.asked = Some(Instant::now());
        }
    }

    async fn message(&mut self, message: &Value) -> Result<(), SpeechError> {
        if let Some(content) = message.get("serverContent") {
            self.content(content).await?;
        }
        if let Some(call) = message.get("toolCall") {
            self.trace("toolCall");
            let calls = call["functionCalls"]
                .as_array()
                .ok_or_else(|| self.voice.malformed())?;
            for call in calls {
                let (Some(call_id), Some(name)) = (call["id"].as_str(), call["name"].as_str())
                else {
                    return Err(self.voice.malformed());
                };
                if !self.taken.insert(call_id.into()) {
                    self.trace("toolCall again");
                    continue;
                }
                let arguments = match &call["args"] {
                    Value::Null => "{}".to_string(),
                    args => args.to_string(),
                };
                self.calls.insert(call_id.into(), name.into());
                self.output_began();
                let event = RealtimeEvent::ToolCall {
                    call_id: call_id.into(),
                    name: name.into(),
                    arguments,
                };
                if self.caller.is_some() {
                    self.held.push(event);
                } else {
                    self.emit(event).await?;
                }
            }
        }
        if let Some(cancellation) = message.get("toolCallCancellation") {
            self.trace("toolCallCancellation");
            for id in cancellation["ids"].as_array().into_iter().flatten() {
                let Some(id) = id.as_str() else { continue };
                // One not yet delivered never is; one already delivered
                // has its result dropped.
                self.held.retain(|event| {
                    !matches!(event, RealtimeEvent::ToolCall { call_id, .. } if call_id == id)
                });
                if self.calls.remove(id).is_some() {
                    self.cancelled.insert(id.into());
                }
            }
        }
        if let Some(away) = message.get("goAway") {
            let left = time_left(&away["timeLeft"]).unwrap_or_default();
            eprintln!(
                "[voice] {MODEL}: the server ends this connection in {} ms; moving between replies",
                left.as_millis()
            );
            let by = Instant::now() + left.saturating_sub(GOAWAY_MARGIN);
            self.leave_by = Some(self.leave_by.map_or(by, |known| known.min(by)));
        }
        if let Some(update) = message.get("sessionResumptionUpdate")
            && update["resumable"] == true
            && let Some(handle) = update["newHandle"].as_str().filter(|h| !h.is_empty())
        {
            self.handle = Some(handle.into());
        }
        if let Some(activity) = message.get("voiceActivity") {
            let kind = activity["type"]
                .as_str()
                .or(activity["voiceActivityType"].as_str());
            match kind {
                Some("ACTIVITY_START") => self.caller_started().await?,
                Some("ACTIVITY_END") => self.caller_ended(),
                _ => {}
            }
        }
        Ok(())
    }

    async fn content(&mut self, content: &Value) -> Result<(), SpeechError> {
        if content["interrupted"] == true {
            self.trace("interrupted");
            // The person talks over the reply: the server has stopped it.
            self.cut = true;
            self.caller_started().await?;
        }
        if let Some(words) = content["inputTranscription"]["text"].as_str() {
            self.caller_words(words).await?;
        }
        if !self.cut {
            for part in content["modelTurn"]["parts"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let Some(data) = part["inlineData"]["data"].as_str() else {
                    continue;
                };
                let pcm = STANDARD.decode(data).map_err(|_| self.voice.malformed())?;
                if !pcm.len().is_multiple_of(2) {
                    return Err(self.voice.malformed());
                }
                self.output_began();
                if !pcm.is_empty() {
                    self.emit(RealtimeEvent::Audio(pcm)).await?;
                }
            }
            if let Some(words) = content["outputTranscription"]["text"].as_str() {
                self.output_began();
                self.saying.push_str(words);
                self.emit(RealtimeEvent::Saying(words.into())).await?;
            }
        }
        if content["turnComplete"] == true {
            self.turn_complete().await?;
        }
        if content["waitingForInput"] == true {
            // The model waits for the caller to go on: nothing is owed yet.
            self.owed = None;
        }
        Ok(())
    }

    /// The model produced something: its turn has begun, and the caller's
    /// turn it answers has ended. A turn nobody asked for answers the
    /// caller, so its tool calls wait for the caller's words even when none
    /// have come yet.
    fn output_began(&mut self) {
        let now = Instant::now();
        let asked = self.asked.take().is_some();
        if !self.responding && !asked && self.owed.is_none() && self.caller.is_none() {
            let mut turn = CallerTurn::new(now, false);
            turn.ended = Some(now);
            self.caller = Some(turn);
        }
        self.responding = true;
        self.owed = None;
        if let Some(turn) = &mut self.caller {
            turn.ended.get_or_insert(now);
            turn.answered = true;
        }
    }

    async fn turn_complete(&mut self) -> Result<(), SpeechError> {
        self.trace("turnComplete");
        let words = std::mem::take(&mut self.saying);
        if self.cut {
            self.carry.push(
                "You",
                &format!("[Interrupted speech; not heard to the end] {words}"),
            );
        } else if let Some(turn) = &mut self.caller {
            // The caller's turn this reply answered is over with it, and the
            // reply follows its words in the transcript once they are in.
            turn.ended.get_or_insert(Instant::now());
            self.answers.push(words);
        } else {
            self.carry.push("You", &words);
        }
        self.cut = false;
        self.owed = None;
        if std::mem::take(&mut self.asked_after) {
            self.asked = Some(Instant::now());
        } else {
            self.asked = None;
            self.responding = false;
        }
        self.emit(RealtimeEvent::ResponseDone).await
    }

    /// The caller started talking: a new turn of theirs opens, and a turn
    /// that had ended is heard first.
    async fn caller_started(&mut self) -> Result<(), SpeechError> {
        if self
            .caller
            .as_ref()
            .is_some_and(|turn| turn.ended.is_some())
        {
            self.hear().await?;
        }
        let now = Instant::now();
        let turn = self
            .caller
            .get_or_insert_with(|| CallerTurn::new(now, false));
        turn.last = now;
        if !std::mem::replace(&mut turn.reported, true) {
            self.emit(RealtimeEvent::SpeechStarted).await?;
        }
        Ok(())
    }

    fn caller_ended(&mut self) {
        let now = Instant::now();
        if let Some(turn) = &mut self.caller {
            turn.ended.get_or_insert(now);
        }
    }

    /// A piece of what the caller said. Words while the model speaks, with
    /// no barge-in, are late words of the turn it is answering.
    async fn caller_words(&mut self, words: &str) -> Result<(), SpeechError> {
        let now = Instant::now();
        // A reply asked for that has not begun is not speech yet.
        let speaking = self.responding && self.asked.is_none() && !self.cut;
        // Words after the reply to a turn are a new turn: that one is heard.
        if self
            .caller
            .as_ref()
            .is_some_and(|turn| turn.answered && !speaking)
        {
            self.hear().await?;
        }
        if self.caller.is_none() {
            let mut turn = CallerTurn::new(now, !speaking);
            if speaking {
                turn.ended = Some(now);
                turn.answered = true;
            }
            self.caller = Some(turn);
            if !speaking {
                self.emit(RealtimeEvent::SpeechStarted).await?;
            }
        }
        let turn = self.caller.as_mut().expect("opened above");
        turn.words.push_str(words);
        turn.last = now;
        Ok(())
    }

    /// The caller's turn is heard: its words, then the tool calls that
    /// waited for them.
    async fn hear(&mut self) -> Result<(), SpeechError> {
        let Some(turn) = self.caller.take() else {
            return Ok(());
        };
        let words = turn.words.split_whitespace().collect::<Vec<_>>().join(" ");
        // Always heard, with no words when none came in time: the core
        // takes a turn with none as one that asked for nothing, so a tool
        // call held for it is not admitted on the words of a turn before.
        // Words that come later are a turn of their own.
        self.trace("heard");
        if !words.is_empty() {
            self.carry.push("Caller", &words);
        }
        self.emit(RealtimeEvent::Heard(words.clone())).await?;
        for answer in std::mem::take(&mut self.answers) {
            self.carry.push("You", &answer);
        }
        if !turn.answered && !words.is_empty() && !self.responding {
            self.owed = Some(Instant::now());
        }
        for event in std::mem::take(&mut self.held) {
            self.emit(event).await?;
        }
        Ok(())
    }

    fn trace(&self, boundary: &str) {
        eprintln!(
            "[voice] {MODEL} session={} +{}ms {boundary} caller={} responding={} lines={}",
            self.trace_id,
            self.opened.elapsed().as_millis(),
            self.caller.is_some(),
            self.responding,
            self.lines.len(),
        );
    }

    /// A send that fails reconnects once and is sent again; the connection
    /// it was meant for is gone, but the call is not.
    async fn send(&mut self, socket: &mut Socket, message: Value) -> Result<(), SpeechError> {
        let text = message.to_string();
        if socket
            .send(Message::Text(text.clone().into()))
            .await
            .is_ok()
        {
            return Ok(());
        }
        self.reconnect(socket).await?;
        socket
            .send(Message::Text(text.into()))
            .await
            .map_err(|error| self.voice.socket_error(error))
    }

    /// A new connection carrying the session on, and whether it resumed
    /// it: resumed from the latest handle, else, or when the server refuses
    /// it, a fresh session told the conversation so far, with each call it
    /// made that the desk took and whose answer it can no longer be sent.
    async fn resume(&mut self) -> Result<(Socket, bool), SpeechError> {
        if let Some(handle) = self.handle.clone() {
            match self
                .voice
                .connect(&self.config, &self.config.instructions, Some(&handle))
                .await
            {
                Ok(socket) => return Ok((socket, true)),
                Err(SpeechError::Malformed { .. }) => {
                    eprintln!(
                        "[voice] {MODEL}: the session could not be resumed; starting a fresh one with the transcript"
                    );
                    self.handle = None;
                }
                Err(error) => return Err(error),
            }
        }
        // A fresh session knows no call of the old one's, so their answers
        // cannot reach it: it is told they were taken, once.
        let mut owed: Vec<String> = std::mem::take(&mut self.calls).into_values().collect();
        owed.sort();
        for name in owed {
            self.carry.push(
                "You",
                &format!("[Called {name}; the desk took the call. Its answer did not reach this session, so do not call it again for the same request.]"),
            );
        }
        let instructions = self.carry.instructions(&self.config.instructions);
        let socket = self
            .voice
            .connect(&self.config, &instructions, None)
            .await?;
        Ok((socket, false))
    }

    /// Only an unreachable server is retried: a refused key or a rejected
    /// setup will not change by asking again.
    async fn reconnect(&mut self, socket: &mut Socket) -> Result<(), SpeechError> {
        eprintln!("[voice] {MODEL}: connection lost; reconnecting");
        self.emit(RealtimeEvent::Reconnecting).await?;
        self.wind_down().await?;
        let mut wait = RECONNECT_WAIT;
        let mut attempt = 0;
        loop {
            match self.resume().await {
                Ok((fresh, resumed)) => {
                    self.replace(socket, fresh, resumed).await;
                    return self.emit(RealtimeEvent::Renewed).await;
                }
                Err(error @ SpeechError::Unreachable { .. }) => {
                    attempt += 1;
                    if attempt > RECONNECTS {
                        return Err(error);
                    }
                }
                Err(error) => return Err(error),
            }
            sleep(wait).await;
            wait *= 2;
        }
    }

    /// What the old connection was in the middle of ends with it, before a
    /// fresh session is told the conversation: the caller's turn is heard
    /// with what came, and the reply's words so far are kept.
    async fn wind_down(&mut self) -> Result<(), SpeechError> {
        self.hear().await?;
        let words = std::mem::take(&mut self.saying);
        self.carry.push("You", &words);
        Ok(())
    }

    /// Moves the call onto `fresh`. A session resumed by its handle still
    /// waits for the results of the calls it made, which go to it there; a
    /// fresh session knows none of them, so a result for one is not sent.
    async fn replace(&mut self, socket: &mut Socket, fresh: Socket, resumed: bool) {
        let mut old = std::mem::replace(socket, fresh);
        let _ = timeout(CLOSE_TIMEOUT, old.close(None)).await;
        if !resumed {
            self.calls.clear();
            self.cancelled.clear();
        }
        self.responding = false;
        self.asked = None;
        self.asked_after = false;
        self.owed = None;
        self.cut = false;
        // The new connection opened with the latest context.
        self.context_due = false;
        self.leave_by = None;
        self.mic_at = None;
        eprintln!("[voice] {MODEL}: moved to a new connection");
    }
}

#[cfg(test)]
mod tests;
