//! A Turn by turn call whose turns the desk ends: what the client hears is
//! handed to the call's endpointer ([`crate::endpoint`]) here, and the
//! person's turn opens, is judged and commits on the desk, the same for the
//! window and the phone. Neither client decides a turn.
//!
//! There are two ways in. A client that sends its microphone
//! (`voice.listen`) is heard by Silero here, frame by frame, and its audio
//! is the turn: streamed from the onset to a listener that takes live PCM,
//! or kept and sent whole at the commit to one that does not. A client that
//! recognizes the words itself (`voice.partial`) sends its draft and when
//! its meter heard the voice begin and end, and its latest draft is the
//! turn; the desk's own timer ends it.
//!
//! Only a commit is a turn. The provisional and resumed marks change
//! nothing anyone can hear or see; they are published, with the commit, to
//! whatever may start early on them ([`Calls::endpoints`]). A resumed pause
//! leaves the turn's audio and its listener alone, so the words either side
//! of it are one utterance.

use super::endpoint::{Endpointer, Mark, MarkKind, Mode, Reason};
use super::input::{close_live, pcm_chunk, takes_live_pcm};
use super::speech::{Clip, wav};
use super::vad::{RATE, Vad, Voice};
use super::{Call, Calls, Hold, TranscriptSource, Work};
use hotline_contract::{VoiceEndpointKind, VoiceEvent, VoiceInputMode, VoiceState};
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;

/// Audio kept from before a turn's onset, so its first sound is not
/// clipped: Silero's onset comes a frame or two into the word.
const PREROLL_BYTES: usize = 400 * 32;
/// The most a turn's audio may be: the desk hears 20 seconds at a time.
const TURN_BYTES: usize = 640_000;

/// A text client's meter: whether the voice is on, and when it last changed
/// (began, if it is on; was last heard, if not), at `at` on its clock.
pub struct ClientMeter {
    pub speaking: bool,
    pub at: u64,
    pub voice_at: u64,
}

/// One of the endpointer's marks on turn `seq`. Times are milliseconds on
/// the call's listening clock: the stream's own for audio, the desk's since
/// the call began for words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpointed {
    pub seq: u32,
    pub mark: Mark,
}

enum Hearing {
    Audio {
        vad: Box<Vad>,
        next: u32,
        before: VecDeque<u8>,
        turn: Vec<u8>,
    },
    Words {
        started: tokio::time::Instant,
        /// The desk's clock less the client's, at its least: the report
        /// that took the shortest way, so a late one does not move the
        /// voice later than it was.
        offset: Option<i64>,
        text: String,
    },
}

/// One call's listening, as its endpointer stands.
pub(crate) struct Listener {
    endpointer: Endpointer,
    hearing: Hearing,
    /// The open turn's sequence number.
    turn: Option<u32>,
    /// The silence at this pause's provisional mark, and the pauses that
    /// resumed this turn, for its endpoint line.
    provisional: Option<u64>,
    resumed: u32,
    /// Bumped at every provisional and resumed mark: a draft heard for an
    /// earlier pause is not this one's.
    draft: u64,
    events: broadcast::Sender<Endpointed>,
    /// Tells a words call's timer its deadline moved.
    pub(crate) wake: Arc<Notify>,
}

impl Listener {
    /// A listener for a call that hears `input`: audio, through Silero, or
    /// words from the client's recognizer.
    pub(crate) fn new(input: VoiceInputMode) -> Result<Self, String> {
        let (hearing, english) = match input {
            VoiceInputMode::Audio => (
                Hearing::Audio {
                    vad: Box::new(Vad::new()?),
                    next: 0,
                    before: VecDeque::new(),
                    turn: Vec::new(),
                },
                // Only an English model drafts the words the rule judges.
                true,
            ),
            VoiceInputMode::Text => (
                Hearing::Words {
                    started: tokio::time::Instant::now(),
                    offset: None,
                    text: String::new(),
                },
                false,
            ),
        };
        Ok(Self {
            endpointer: Endpointer::new(Mode::Call { english }),
            hearing,
            turn: None,
            provisional: None,
            resumed: 0,
            draft: 0,
            events: broadcast::channel(32).0,
            wake: Arc::new(Notify::new()),
        })
    }

    pub(crate) fn hears_words(&self) -> bool {
        matches!(self.hearing, Hearing::Words { .. })
    }

    /// The words call's clock now, in milliseconds.
    fn now_ms(&self) -> u64 {
        match &self.hearing {
            Hearing::Words { started, .. } => started.elapsed().as_millis() as u64,
            Hearing::Audio { vad, .. } => vad.now_ms(),
        }
    }

    /// When a words call's timer is next due.
    pub(crate) fn due(&self) -> Option<tokio::time::Instant> {
        let Hearing::Words { started, .. } = &self.hearing else {
            return None;
        };
        let due = self.endpointer.deadline()?;
        Some(*started + std::time::Duration::from_millis(due))
    }

    /// Forgets the turn in progress: the call stopped listening under it.
    fn forget(&mut self) {
        let english = match self.hearing {
            Hearing::Audio { .. } => true,
            Hearing::Words { .. } => self.endpointer_english(),
        };
        self.endpointer = Endpointer::new(Mode::Call { english });
        self.turn = None;
        self.provisional = None;
        self.resumed = 0;
        self.draft += 1;
        match &mut self.hearing {
            Hearing::Audio { turn, before, .. } => {
                turn.clear();
                before.clear();
            }
            Hearing::Words { text, .. } => text.clear(),
        }
    }

    fn endpointer_english(&self) -> bool {
        self.endpointer.mode() == Mode::Call { english: true }
    }
}

impl Calls {
    /// What the endpointer has decided on call `id` from now on: every mark
    /// on every turn, for work that starts at a provisional mark and is
    /// dropped at a resumed one. Before a commit nothing that work does may
    /// be heard, seen or recorded.
    pub fn endpoints(&self, id: &str) -> Result<broadcast::Receiver<Endpointed>, String> {
        self.change(id, |call| {
            call.listener
                .as_ref()
                .map(|listener| listener.events.subscribe())
                .ok_or_else(|| "The desk does not end this call's turns.".into())
        })
    }

    /// A piece of the microphone on a call the desk ends turns on.
    pub fn listen(self: &Arc<Self>, id: &str, index: u32, data: &str) -> Result<(), String> {
        let piece = pcm_chunk(data)?;
        self.change(id, |call| {
            let mut listener = call
                .listener
                .take()
                .ok_or("The desk does not end this call's turns.")?;
            let heard = self.hear_audio(call, &mut listener, index, &piece);
            call.listener = Some(listener);
            heard
        })
    }

    fn hear_audio(
        self: &Arc<Self>,
        call: &mut Call,
        listener: &mut Listener,
        index: u32,
        piece: &[u8],
    ) -> Result<(), String> {
        let Hearing::Audio { next, .. } = &mut listener.hearing else {
            return Err("This call takes the words heard, not audio.".into());
        };
        // A piece sent twice is heard once; a lost one is lost audio.
        if index < *next {
            return Ok(());
        }
        *next = index + 1;
        if !listening(call, listener) {
            listener.forget();
            return Ok(());
        }
        let Hearing::Audio {
            vad, before, turn, ..
        } = &mut listener.hearing
        else {
            unreachable!("matched as audio above");
        };
        let mut marks = Vec::new();
        let endpointer = &mut listener.endpointer;
        vad.push_pcm16(piece, |now, change| {
            match change {
                Some(Voice::Began { at }) => endpointer.voice_on(at),
                Some(Voice::Ended { at, .. }) => marks.extend(endpointer.voice_off(at)),
                None => {}
            }
            marks.extend(endpointer.tick(now));
        });
        // The piece belongs to the turn it was heard in: one already open,
        // or one it opens, which takes the audio from before its onset too.
        if listener.turn.is_some() {
            turn.extend_from_slice(piece);
            if call.input.is_some() {
                self.more_live(call, piece)?;
            }
        } else if marks
            .iter()
            .any(|mark| matches!(mark.kind, MarkKind::Start { .. }))
        {
            turn.clear();
            turn.extend(before.drain(..));
            turn.extend_from_slice(piece);
        } else {
            before.extend(piece);
            let extra = before.len().saturating_sub(PREROLL_BYTES);
            before.drain(..extra);
        }
        if turn.len() > TURN_BYTES {
            turn.truncate(TURN_BYTES);
        }
        self.endpointed(call, listener, marks)
    }

    /// The client's draft of turn `seq` and its meter, on a call the desk
    /// ends turns on.
    pub fn partial(
        self: &Arc<Self>,
        id: &str,
        seq: u32,
        text: &str,
        voiced: ClientMeter,
        locale: Option<&str>,
    ) -> Result<(), String> {
        if text.len() > 32_000 || text.chars().count() > 8_000 {
            return Err("A voice transcript may contain at most 8,000 characters.".into());
        }
        self.change(id, |call| {
            let mut listener = call
                .listener
                .take()
                .ok_or("The desk does not end this call's turns.")?;
            let heard = self.hear_words(call, &mut listener, seq, text, &voiced, locale);
            let wake = listener.wake.clone();
            call.listener = Some(listener);
            wake.notify_one();
            heard
        })
    }

    fn hear_words(
        self: &Arc<Self>,
        call: &mut Call,
        listener: &mut Listener,
        seq: u32,
        text: &str,
        voiced: &ClientMeter,
        locale: Option<&str>,
    ) -> Result<(), String> {
        if !listener.hears_words() {
            return Err("This call hears audio, not the words heard.".into());
        }
        // A late report for a turn already taken, or before the next.
        if seq != listener.turn.unwrap_or_else(|| next_seq(call)) {
            return Ok(());
        }
        if !listening(call, listener) {
            listener.forget();
            return Ok(());
        }
        let now = listener.now_ms();
        let english = locale.is_some_and(|locale| {
            let locale = locale.trim().to_ascii_lowercase();
            locale == "en" || locale.starts_with("en-") || locale.starts_with("en_")
        });
        listener.endpointer.set_mode(Mode::Call { english });
        let Hearing::Words {
            offset,
            text: draft,
            ..
        } = &mut listener.hearing
        else {
            unreachable!("checked as words above");
        };
        let lag = now as i64 - voiced.at as i64;
        let offset = *offset.insert(offset.map_or(lag, |offset| offset.min(lag)));
        let changed_at = u64::try_from(voiced.voice_at as i64 + offset)
            .unwrap_or(0)
            .min(now);
        let mut marks = Vec::new();
        if voiced.speaking {
            listener.endpointer.voice_on(changed_at);
        } else {
            marks.extend(listener.endpointer.voice_off(changed_at));
        }
        text.trim().clone_into(draft);
        listener.endpointer.words(text);
        marks.extend(listener.endpointer.tick(now));
        self.endpointed(call, listener, marks)
    }

    /// A words call's own clock: the pauses its client cannot see end are
    /// timed here, from the client's last report.
    pub(super) async fn endpoint_timer(
        self: Arc<Self>,
        id: String,
        cancel: CancellationToken,
        wake: Arc<Notify>,
    ) {
        loop {
            let Ok(due) = self.change(&id, |call| {
                Ok(call.listener.as_ref().and_then(Listener::due))
            }) else {
                return;
            };
            let sleep = async {
                match due {
                    Some(due) => tokio::time::sleep_until(due).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = cancel.cancelled() => return,
                () = wake.notified() => continue,
                () = sleep => {}
            }
            let _ = self.change(&id, |call| {
                let Some(mut listener) = call.listener.take() else {
                    return Ok(());
                };
                let ticked = if listening(call, &mut listener) {
                    let now = listener.now_ms();
                    let marks = listener.endpointer.tick(now).into_iter().collect();
                    self.endpointed(call, &mut listener, marks)
                } else {
                    listener.forget();
                    Ok(())
                };
                call.listener = Some(listener);
                if let Err(error) = &ticked {
                    eprintln!("[voice] call {id}: endpoint: {error}");
                }
                Ok(())
            });
        }
    }

    /// Acts on the endpointer's marks, in order.
    fn endpointed(
        self: &Arc<Self>,
        call: &mut Call,
        listener: &mut Listener,
        marks: Vec<Mark>,
    ) -> Result<(), String> {
        for mark in marks {
            match mark.kind {
                MarkKind::Start { .. } => {
                    let seq = next_seq(call);
                    if let Hearing::Audio { turn, .. } = &listener.hearing
                        && takes_live_pcm(call)
                        && let Err(error) = self.open_live(call, seq, turn.clone())
                    {
                        listener.forget();
                        return Err(error);
                    }
                    listener.turn = Some(seq);
                    call.caller_speaking = true;
                    call.activity = std::time::Instant::now();
                    let _ = call.events.send(VoiceEvent::Endpoint {
                        seq,
                        kind: VoiceEndpointKind::Start,
                        silence_ms: None,
                    });
                }
                MarkKind::Provisional => {
                    listener.provisional = Some(mark.silence_ms());
                    listener.draft += 1;
                    self.ask_draft(call, listener);
                }
                MarkKind::Resumed => {
                    listener.resumed += 1;
                    listener.draft += 1;
                }
                MarkKind::Commit { reason, window_ms } => {
                    let Some(seq) = listener.turn else {
                        continue;
                    };
                    let _ = listener.events.send(Endpointed { seq, mark });
                    eprintln!(
                        "[voice] endpoint call={} seq={seq} by={} provisional={} commit={}ms window={window_ms}ms rule={} resumed={}",
                        call.id,
                        if listener.hears_words() {
                            "words"
                        } else {
                            "audio"
                        },
                        listener
                            .provisional
                            .map_or_else(|| "-".into(), |ms| format!("{ms}ms")),
                        mark.silence_ms(),
                        match reason {
                            Reason::Finished => "finished",
                            Reason::Unfinished => "unfinished",
                            Reason::Dictation => "dictation",
                            Reason::Longest => "longest",
                        },
                        listener.resumed,
                    );
                    let taken = self.take_turn(call, listener, seq, mark);
                    listener.forget();
                    call.caller_speaking = false;
                    let kind = if matches!(taken, Ok(true)) {
                        VoiceEndpointKind::Commit
                    } else {
                        VoiceEndpointKind::Dropped
                    };
                    let _ = call.events.send(VoiceEvent::Endpoint {
                        seq,
                        kind,
                        silence_ms: u32::try_from(mark.silence_ms()).ok(),
                    });
                    taken?;
                    // Whatever the rest of this audio holds is after the turn.
                    return Ok(());
                }
            }
            if let Some(seq) = listener.turn {
                let _ = listener.events.send(Endpointed { seq, mark });
            }
        }
        Ok(())
    }

    /// The committed turn goes to work as a client's finished turn would:
    /// the live listener finalizes, the kept audio is heard whole, or the
    /// latest words are taken. Answers whether there was anything to take.
    fn take_turn(
        &self,
        call: &mut Call,
        listener: &mut Listener,
        seq: u32,
        mark: Mark,
    ) -> Result<bool, String> {
        let silence = u32::try_from(mark.silence_ms()).ok();
        match &mut listener.hearing {
            Hearing::Audio { turn, .. } => {
                if call.input.as_ref().is_some_and(|input| input.seq == seq) {
                    close_live(call, silence);
                    return Ok(true);
                }
                let bytes = std::mem::take(turn);
                let duration = (bytes.len() / 32) as u32;
                if duration == 0 {
                    return Ok(false);
                }
                self.queue_on(call, seq, Some(VoiceInputMode::Audio), silence, |speech| {
                    Work::Utterance {
                        seq,
                        clip: Clip {
                            mime: "audio/wav".into(),
                            bytes: wav::pcm16_wav(&bytes, RATE),
                        },
                        duration,
                        speech,
                    }
                })?;
                Ok(true)
            }
            Hearing::Words { text, .. } => {
                let text = std::mem::take(text);
                if text.is_empty() {
                    return Ok(false);
                }
                self.queue_on(call, seq, Some(VoiceInputMode::Text), silence, |speech| {
                    Work::Text {
                        seq,
                        text,
                        source: TranscriptSource::Device,
                        speech,
                    }
                })?;
                Ok(true)
            }
        }
    }

    /// At a provisional mark, an audio call whose listener drafts for free
    /// hears the turn so far, so the endpointer can judge its words. The
    /// draft lands only on the pause it was asked for.
    fn ask_draft(self: &Arc<Self>, call: &Call, listener: &Listener) {
        let (Hearing::Audio { turn, .. }, Some(seq)) = (&listener.hearing, listener.turn) else {
            return;
        };
        let Some(stt) = call.speech_services.stt.clone() else {
            return;
        };
        let pcm = turn.clone();
        let asked = listener.draft;
        let id = call.id.clone();
        let this = Arc::downgrade(self);
        tokio::spawn(async move {
            let Some(words) = stt.draft(pcm).await else {
                return;
            };
            let Some(this) = this.upgrade() else { return };
            let _ = this.change(&id, |call| {
                if let Some(listener) = call.listener.as_mut()
                    && listener.turn == Some(seq)
                    && listener.draft == asked
                {
                    listener.endpointer.words(&words);
                }
                Ok(())
            });
        });
    }
}

/// The number the next turn takes.
fn next_seq(call: &Call) -> u32 {
    call.seq.map_or(1, |seq| seq + 1)
}

/// Whether what the client hears now is heard: the call listens, or a turn
/// is open and still the call's. A turn the call let go of (a hold, a
/// tap that interrupted, the line dropping) is forgotten, so what follows
/// opens a fresh one.
fn listening(call: &Call, listener: &mut Listener) -> bool {
    if call.hold != Hold::Off || call.front.is_some() || call.state == VoiceState::Ended {
        return false;
    }
    if let Some(seq) = listener.turn {
        let live = matches!(listener.hearing, Hearing::Audio { .. }) && takes_live_pcm(call);
        if !live || call.input.as_ref().is_some_and(|input| input.seq == seq) {
            return true;
        }
        listener.forget();
    }
    !call.utterance_pending
        && (call.state == VoiceState::Listening || call.listening_while_thinking())
}
