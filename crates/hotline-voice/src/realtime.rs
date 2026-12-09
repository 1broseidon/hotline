//! The realtime seam: one live spoken conversation with a speech-to-speech
//! model, beside the turn-by-turn [`Speech`](super::speech::Speech) seam.
//!
//! The caller pushes the person's microphone PCM and hears the model's PCM
//! back, with what each side said, the tools the model asks for, and the
//! moment the person starts talking over it. Opening a session spawns one
//! driver task that owns the provider connection: it renews the session
//! before the provider's time limit and reconnects a dropped one, carrying the
//! conversation's transcript across, so the caller sees one session for the
//! whole call. Dropping every [`RealtimeInput`] closes it.
//!
//! # The adapter contract
//!
//! A live call is a layer on the teammate's main conversation, and any live
//! model can sit in front of it. Everything about the front's tools (their
//! names, descriptions, routes and what the model is told back) is defined
//! once above this trait, in `front.rs`. An adapter never defines,
//! special-cases or reinterprets a tool: it translates the neutral list and
//! the calls and results to and from its wire, and nothing more. What an
//! adapter must carry, and what the core does when a provider lacks it:
//!
//! - **Declare tools**: [`RealtimeConfig::tools`], sent as the provider's
//!   function list. A provider with no tools of its own says so with
//!   [`Realtime::delegates`]: the core then gives it instructions that tell
//!   it to delegate in plain words, in its own client's terms, and a context
//!   shaped for it (`front_context::Shape`); the adapter reports each
//!   delegation as [`RealtimeEvent::Delegated`] with the model's text, which
//!   the core routes to the tool it stands for (GPT-Live).
//! - **Deliver a tool call**: [`RealtimeEvent::ToolCall`] with the name and
//!   JSON arguments as the model sent them.
//! - **Take a tool result**: [`Command::ToolResult`], answering the call or
//!   delegation by its id; `reply` asks the model to speak after it.
//! - **Take a mid-session context update**: [`Command::Instructions`]
//!   replaces the standing prompt without starting a reply. The core sends it
//!   on every change of the main chat or the call, and opens any renewed or
//!   reconnected session with the latest. A provider that ignores it still
//!   gets the context at the next renewal.
//! - **Take a say-this line**: [`Command::Say`], said as given. A provider
//!   with no speech channel takes it as a user turn prefixed [`SAY_THIS`].
//! - **Report the caller's speech**: [`RealtimeEvent::SpeechStarted`] when the
//!   caller starts and [`RealtimeEvent::Heard`] (empty when no words came)
//!   when their turn ends. Without them work waits for no transcript and
//!   barge-in is not cut, so a provider must have them.
//!
//! The contract is pinned by `tests/call_threads/call_layer.rs`, which runs
//! one scripted call against a fake adapter that implements only this, both
//! with tools and delegating: a new provider passes that test.

mod diagnostics;
pub mod gemini;
pub mod live;
pub mod socket;

pub use gemini::GeminiLive;
pub use live::GptLive;
pub use socket::RealtimeSocket;

/// How a model that takes text turns is asked to say a line as given. GPT-Live
/// has a channel for speech and is handed the line alone.
pub const SAY_THIS: &str = "Say exactly this to the person, word for word, and add nothing: ";

use super::speech::{SpeechError, SpeechId};
use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::mpsc;

/// How long hanging up waits for the provider's side of the close.
const HANG_UP_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Hangs up a provider's socket in order (RFC 6455 5.5.1 and 7.1.1): our
/// Close, then whatever the provider still sends, read and dropped, until
/// its Close or the end of the stream, within [`HANG_UP_WAIT`]. Dropping the
/// stream as soon as our Close is out leaves unread what the provider sent
/// meanwhile, and a live voice is always sending; a socket closed with
/// unread data is reset, not closed. The provider then sees the call drop
/// rather than end, and on Windows it loses what it had not yet read of
/// ours, our last events and the Close among them, as the adapter contract
/// test's fake provider did on Windows CI while unix let it read them first.
pub(crate) async fn hang_up<S>(socket: &mut tokio_tungstenite::WebSocketStream<S>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use futures_util::StreamExt;
    let _ = tokio::time::timeout(HANG_UP_WAIT, async {
        if socket.close(None).await.is_err() {
            return;
        }
        while let Some(Ok(_)) = socket.next().await {}
    })
    .await;
}

/// The largest microphone frame one push may carry: two seconds of 16 kHz.
const FRAME_LIMIT: usize = 64 << 10;
/// The longest text item, in characters.
const TEXT_LIMIT: usize = 15_000;
const EVENT_QUEUE: usize = 256;

/// One function the model may call. `parameters` is its JSON Schema.
#[derive(Clone, Debug, PartialEq)]
pub struct RealtimeTool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// How the model behaves for one call. Audio both ways is mono PCM16
/// little-endian, at the rates the caller's microphone and speaker use.
#[derive(Clone, Debug, PartialEq)]
pub struct RealtimeConfig {
    pub instructions: String,
    pub voice: String,
    pub tools: Vec<RealtimeTool>,
    pub input_rate: u32,
    pub output_rate: u32,
}

/// What the conversation produced, in the order the provider sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RealtimeEvent {
    /// Model speech as mono PCM16 at the output rate.
    Audio(Vec<u8>),
    /// The person started speaking. The provider has stopped the reply; stop
    /// playback and report how much of it was heard with
    /// [`RealtimeInput::truncate`].
    SpeechStarted,
    /// What the person said in one turn, as the model heard it. Empty when
    /// the turn held no words, which still ends it.
    Heard(String),
    /// The next piece of what the model is saying.
    Saying(String),
    /// The model asks for a tool; answer with [`RealtimeInput::tool_result`].
    ToolCall {
        call_id: String,
        name: String,
        arguments: String,
    },
    /// A model with no tools of its own ([`Realtime::delegates`]) handed
    /// something over in `text`; answer with [`RealtimeInput::tool_result`]
    /// under `call_id`. The core reads it as a call to the front's work route.
    Delegated { call_id: String, text: String },
    /// One reply is finished: all of its audio has arrived.
    ResponseDone,
    /// The provider refused one request and kept the session as it was. The
    /// code is the provider's short identifier, never its message.
    Refused { code: Option<String> },
    /// A fresh provider session continues the call, after the time limit or a
    /// dropped connection. Audio of an unfinished reply is lost, and the new
    /// session knows the conversation only from its transcript.
    Renewed,
    /// Recovery is in progress; cleared by Renewed or a terminal error.
    Reconnecting,
}

/// What a caller asks of a live session; the driver task carries it out.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Audio(Vec<u8>),
    /// `reply` asks the model to speak once the result is in.
    ToolResult {
        call_id: String,
        output: String,
        reply: bool,
    },
    Text(String),
    /// Replace the standing prompt without starting a reply.
    Instructions(String),
    /// A line for the model to say to the person as given.
    Say(String),
    Truncate {
        played_ms: u32,
    },
}

/// The sending half of a session. Clones share one session; it closes when
/// the last one is dropped.
#[derive(Clone)]
pub struct RealtimeInput {
    commands: mpsc::Sender<Command>,
}

impl RealtimeInput {
    async fn send(&self, command: Command) -> Result<(), SpeechError> {
        self.commands
            .send(command)
            .await
            .map_err(|_| SpeechError::Cancelled)
    }

    pub async fn instructions(&self, text: &str) -> Result<(), SpeechError> {
        self.send(Command::Instructions(text.into())).await
    }

    /// One frame of microphone PCM at the input rate.
    pub async fn push_audio(&self, pcm: Vec<u8>) -> Result<(), SpeechError> {
        check_frame(&pcm)?;
        self.send(Command::Audio(pcm)).await
    }

    /// [`push_audio`](Self::push_audio) that never waits: a session that is
    /// behind refuses the frame, so a caller on a shared socket drops audio
    /// rather than stalling everything else on it.
    pub fn try_push_audio(&self, pcm: Vec<u8>) -> Result<(), SpeechError> {
        check_frame(&pcm)?;
        self.commands
            .try_send(Command::Audio(pcm))
            .map_err(|_| SpeechError::Cancelled)
    }

    /// The answer to a [`RealtimeEvent::ToolCall`]. With `reply`, the model
    /// speaks once its current reply, if any, is done; without, the result
    /// joins the conversation and the model stays quiet, as after a call that
    /// chose to say nothing or one it already spoke for.
    pub async fn tool_result(
        &self,
        call_id: &str,
        output: &str,
        reply: bool,
    ) -> Result<(), SpeechError> {
        self.send(Command::ToolResult {
            call_id: call_id.into(),
            output: output.into(),
            reply,
        })
        .await
    }

    /// A text turn the model replies to, as if the person had said it.
    pub async fn text(&self, text: &str) -> Result<(), SpeechError> {
        if text.trim().is_empty() {
            return Err(SpeechError::NothingToSay);
        }
        if text.chars().count() > TEXT_LIMIT {
            return Err(SpeechError::UnsupportedFormat("text this long".into()));
        }
        self.send(Command::Text(text.into())).await
    }

    /// A line for the model to say to the person, word for word.
    pub async fn say(&self, line: &str) -> Result<(), SpeechError> {
        if line.trim().is_empty() {
            return Err(SpeechError::NothingToSay);
        }
        if line.chars().count() > TEXT_LIMIT {
            return Err(SpeechError::UnsupportedFormat("text this long".into()));
        }
        self.send(Command::Say(line.into())).await
    }

    /// After a barge-in: the model keeps only the first `played_ms` of its
    /// interrupted reply, so it does not believe it said what nobody heard.
    pub async fn truncate(&self, played_ms: u32) -> Result<(), SpeechError> {
        self.send(Command::Truncate { played_ms }).await
    }
}

fn check_frame(pcm: &[u8]) -> Result<(), SpeechError> {
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > FRAME_LIMIT {
        return Err(SpeechError::UnsupportedFormat(
            "a partial PCM16 frame".into(),
        ));
    }
    Ok(())
}

/// One live call. `events` ends after an error, or once the session closes.
pub struct RealtimeSession {
    pub input: RealtimeInput,
    pub events: mpsc::Receiver<Result<RealtimeEvent, SpeechError>>,
}

impl RealtimeSession {
    /// A session with no provider behind it, for a harness that plays the
    /// provider: it reads what the caller asks and sends the events. The
    /// command queue holds `queue` asks, as the real one holds a bounded few.
    pub fn scripted(
        queue: usize,
    ) -> (
        Self,
        mpsc::Receiver<Command>,
        mpsc::Sender<Result<RealtimeEvent, SpeechError>>,
    ) {
        let (commands, asked) = mpsc::channel(queue);
        let (sender, events) = mpsc::channel(EVENT_QUEUE);
        (
            Self {
                input: RealtimeInput { commands },
                events,
            },
            asked,
            sender,
        )
    }

    /// Closes the provider connection and waits until it is closed. Other
    /// clones of the input keep the session open until they are dropped.
    pub async fn close(self) {
        let Self { input, mut events } = self;
        drop(input);
        while events.recv().await.is_some() {}
    }
}

#[async_trait]
pub trait Realtime: Send + Sync {
    /// Provider and model; the voice is chosen per session.
    fn id(&self) -> SpeechId;
    /// Subscription sessions do not incur an additional metered charge.
    fn is_subscription(&self) -> bool;
    /// Whether the model calls no session tools of its own and hands every
    /// request over as [`RealtimeEvent::Delegated`], for the core to route
    /// as the front's work tool.
    fn delegates(&self) -> bool {
        false
    }
    /// The rate the model hears at: the desk opens the session at it and
    /// resamples the person's microphone to it, so a model that hears at
    /// 16 kHz takes a 16 kHz microphone as it came, not resampled up and down.
    fn input_rate(&self) -> u32 {
        24_000
    }
    /// Connects and applies `config`. Fails, without a session, when the
    /// provider is unreachable, refuses the login or rejects the config.
    async fn open(&self, config: RealtimeConfig) -> Result<RealtimeSession, SpeechError>;
}

#[cfg(test)]
mod scripted_front;
