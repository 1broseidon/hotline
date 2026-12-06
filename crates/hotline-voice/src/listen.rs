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

use super::endpoint::{Endpointer, Mark, MarkKind, Mode, Reason, english_locale, reads_english};
use super::input::{close_live, pcm_chunk, takes_live_pcm};
use super::marks::{Marks, Pause, resumed_line};
use super::speech::{self, Clip, wav};
use super::vad::{RATE, Vad, Voice};
use super::{Call, Calls, Hold, TranscriptSource, Work};
use hotline_contract::{VoiceEndpointKind, VoiceEvent, VoiceInputMode, VoiceState};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;

/// Audio kept from before a turn's onset, so its first sound is not
/// clipped: Silero's onset comes a frame or two into the word.
const PREROLL_BYTES: usize = 400 * 32;
/// The most a turn's audio may be: the desk hears 20 seconds at a time.
const TURN_BYTES: usize = 640_000;
/// A client's clock is a JavaScript number: past 2^53 it is not exact.
const MAX_CLIENT_MS: u64 = 1 << 53;
/// How much sooner than the quickest report so far a report may seem to
/// arrive before its clock is not believed: network jitter, not a client
/// clock that jumped ahead, which would make every later pause look longer.
const CLOCK_SLACK_MS: i64 = 1_000;
/// A turn whose voice begins this soon after the last commit is logged with
/// how soon ([`resumed_line`]): the person was likely not done (design
/// section 3.3).
const SPOKE_AGAIN: Duration = Duration::from_secs(2);
/// How long a committed words turn waits for the client's recognizer to
/// finish it (`voice.text`) before it is taken as last drafted. The Mac's
/// analyzer finishes in about 70 ms once asked; its drafts trail the voice
/// by 0.7 s at the median, so a turn taken as drafted loses words.
const FINAL_WAIT_MS: u64 = 1_500;

/// A words turn the desk committed, waiting for the client's final words.
struct Awaited {
    seq: u32,
    draft: String,
    silence_ms: u64,
    since: tokio::time::Instant,
}

/// What the client's finished words for turn `seq` are to the listener.
pub(crate) enum Final {
    /// The turn the desk committed and is waiting for: taken with these
    /// words (the draft, when the final is empty), and the quiet so far.
    Awaited { text: String, silence_ms: u32 },
    /// The desk took that turn already, as drafted, when its final was late.
    Late,
    /// Not a turn the desk ended: a client's own, as before.
    Own,
}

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
    /// The pause under way, if it has had its provisional mark: when the
    /// voice before it was last heard, on the listening clock.
    pause: Option<u64>,
    /// Words drafted when Silero let the voice go, before the pause had its
    /// provisional mark: what a local front starts on at the mark.
    early: Option<String>,
    /// Bumped at every provisional and resumed mark: a draft heard for an
    /// earlier pause is not this one's.
    draft: u64,
    events: broadcast::Sender<Endpointed>,
    /// Tells a words call's timer its deadline moved.
    pub(crate) wake: Arc<Notify>,
    /// The language the client said the person speaks, if it did.
    locale: Option<String>,
    /// A draft recognition is running, and another is wanted when it is
    /// done: one at a time, so a turn of many short pauses never queues a
    /// recognition per pause ahead of the commit's own.
    drafting: bool,
    redraft: bool,
    /// The last commit: when, which turn, by which rule.
    committed: Option<(Instant, u32, &'static str)>,
    /// Where the audio clock stood when the last piece was heard: its
    /// milliseconds, and the desk's instant then. Marks are stamped in the
    /// stream's milliseconds; the turn's marks line needs instants.
    clock: Option<(u64, Instant)>,
    /// The open turn's marks so far: the provisional mark of the pause in
    /// progress, and the pauses that resumed.
    provisional_at: Option<Instant>,
    pauses: Vec<Pause>,
    /// The completeness rule's verdict on the words of this pause, once a
    /// draft (or, on a words call, the client's latest) judged them.
    judged: Option<bool>,
    /// A words turn committed and waiting for its final words.
    awaited: Option<Awaited>,
}

impl Listener {
    /// A listener for a call that hears `input`: audio, through Silero, or
    /// words from the client's recognizer.
    /// `root` is the desk's speech root, where the voice detector's model
    /// is kept.
    pub(crate) fn new(
        input: VoiceInputMode,
        locale: Option<&str>,
        root: &std::path::Path,
    ) -> Result<Self, String> {
        let hearing = match input {
            VoiceInputMode::Audio => Hearing::Audio {
                vad: Box::new(Vad::new(root)?),
                next: 0,
                before: VecDeque::new(),
                turn: Vec::new(),
            },
            VoiceInputMode::Text => Hearing::Words {
                started: tokio::time::Instant::now(),
                offset: None,
                text: String::new(),
            },
        };
        let english = locale.is_some_and(english_locale);
        Ok(Self {
            endpointer: Endpointer::new(Mode::Call { english }),
            hearing,
            turn: None,
            provisional: None,
            resumed: 0,
            pause: None,
            early: None,
            draft: 0,
            events: broadcast::channel(32).0,
            wake: Arc::new(Notify::new()),
            locale: locale.map(str::to_string),
            drafting: false,
            redraft: false,
            committed: None,
            awaited: None,
            clock: None,
            provisional_at: None,
            pauses: Vec::new(),
            judged: None,
        })
    }

    /// Judges `words`, the turn so far, as English or not, and hands them
    /// to the endpointer. A client's recognizer hears in the language it
    /// names (`locale`, else the one named at call start), else the words
    /// say. The desk's own model (`english_model`: hears English only, or
    /// not) is judged English only when the language named, which on an
    /// audio call is the window's, not the speaker's, is English or none, and
    /// either the model hears English alone or the words read as English.
    fn judge(&mut self, words: &str, locale: Option<&str>, english_model: Option<bool>) {
        let named = locale.or(self.locale.as_deref());
        let english = match english_model {
            None => named.map_or_else(|| reads_english(words), english_locale),
            Some(only) => named.is_none_or(english_locale) && (only || reads_english(words)),
        };
        self.endpointer.set_mode(Mode::Call { english });
        self.endpointer.words(words);
        self.judged = Some(self.endpointer.judged_finished());
    }

    /// The desk's instant for `ms` on the listening clock.
    fn instant(&self, ms: u64) -> Instant {
        match (&self.hearing, self.clock) {
            (Hearing::Words { started, .. }, _) => started.into_std() + Duration::from_millis(ms),
            (Hearing::Audio { .. }, Some((at_ms, at))) if at_ms >= ms => at
                .checked_sub(Duration::from_millis(at_ms - ms))
                .unwrap_or(at),
            (Hearing::Audio { .. }, Some((at_ms, at))) => at + Duration::from_millis(ms - at_ms),
            (Hearing::Audio { .. }, None) => Instant::now(),
        }
    }

    /// The marks of a turn the endpointer committed at `mark`, by `reason`:
    /// its last voiced frame, its provisional mark and commit, and every
    /// pause in it with the rule's verdict, the committing pause last.
    fn turn_marks(&mut self, mark: &Mark, reason: Reason) -> Marks {
        let mut marks = Marks::default();
        marks.voiced_until(self.instant(mark.last_voice));
        marks.mark_commit(self.instant(mark.at));
        if let Some(at) = self.provisional_at.take() {
            marks.mark_endpoint_prov(at);
        }
        for pause in self.pauses.drain(..) {
            marks.note_pause(pause);
        }
        marks.note_pause(Pause {
            ms: u32::try_from(mark.silence_ms()).unwrap_or(u32::MAX),
            finished: match reason {
                Reason::Finished => Some(true),
                Reason::Unfinished => self.judged.map(|_| false),
                Reason::Dictation | Reason::Longest => None,
            },
        });
        marks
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
        if let Some(awaited) = &self.awaited {
            return Some(awaited.since + std::time::Duration::from_millis(FINAL_WAIT_MS));
        }
        let due = self.endpointer.deadline()?;
        Some(*started + std::time::Duration::from_millis(due))
    }

    /// The client's finished words for turn `seq`, as `voice.text` brings
    /// them: see [`Final`].
    pub(crate) fn take_final(&mut self, seq: u32, text: &str) -> Final {
        match self.awaited.take_if(|awaited| awaited.seq == seq) {
            Some(awaited) => Final::Awaited {
                text: if text.trim().is_empty() {
                    awaited.draft
                } else {
                    text.trim().to_string()
                },
                silence_ms: u32::try_from(
                    awaited.silence_ms + awaited.since.elapsed().as_millis() as u64,
                )
                .unwrap_or(u32::MAX),
            },
            None if self
                .committed
                .is_some_and(|(_, committed, _)| committed == seq) =>
            {
                Final::Late
            }
            None => Final::Own,
        }
    }

    /// Forgets the turn in progress: the call stopped listening under it.
    fn forget(&mut self) {
        self.endpointer = Endpointer::new(self.endpointer.mode());
        self.turn = None;
        self.provisional = None;
        self.resumed = 0;
        self.pause = None;
        self.early = None;
        self.draft += 1;
        self.redraft = false;
        self.provisional_at = None;
        self.pauses.clear();
        self.judged = None;
        match &mut self.hearing {
            Hearing::Audio { turn, before, .. } => {
                turn.clear();
                before.clear();
            }
            Hearing::Words { text, .. } => text.clear(),
        }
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
        let mut released = false;
        let endpointer = &mut listener.endpointer;
        vad.push_pcm16(piece, |now, change| {
            match change {
                Some(Voice::Began { at }) => endpointer.voice_on(at),
                Some(Voice::Ended { at, .. }) => {
                    released = true;
                    marks.extend(endpointer.voice_off(at));
                }
                None => {}
            }
            marks.extend(endpointer.tick(now));
        });
        listener.clock = Some((vad.now_ms(), Instant::now()));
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
        self.endpointed(call, listener, marks)?;
        // Silero let the voice go: the words before this pause are heard
        // now, ahead of its provisional mark, which keeps them if it comes.
        if released && listener.pause.is_none() && listener.endpointer.in_pause() {
            self.ask_draft(call, listener);
        }
        Ok(())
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
        if voiced.at > MAX_CLIENT_MS || voiced.voice_at > voiced.at {
            return Err(
                "Send `at` and `voiceAt` as milliseconds, `voiceAt` no later than `at`.".into(),
            );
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
        // The client is finishing the turn the desk committed.
        if listener.awaited.is_some() {
            return Ok(());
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
        let Hearing::Words {
            offset,
            text: draft,
            ..
        } = &mut listener.hearing
        else {
            unreachable!("checked as words above");
        };
        // Both below 2^53 (checked in `partial`), so none of this overflows.
        let lag = i64::try_from(now).unwrap_or(i64::MAX) - i64::try_from(voiced.at).unwrap_or(0);
        let offset = *offset.insert(match *offset {
            None => lag,
            Some(least) if lag >= least - CLOCK_SLACK_MS => least.min(lag),
            Some(least) => least,
        });
        let changed_at = i64::try_from(voiced.voice_at)
            .unwrap_or(0)
            .saturating_add(offset)
            .clamp(0, i64::try_from(now).unwrap_or(i64::MAX));
        let changed_at = u64::try_from(changed_at).unwrap_or(0);
        let mut marks = Vec::new();
        if voiced.speaking {
            listener.endpointer.voice_on(changed_at);
        } else {
            marks.extend(listener.endpointer.voice_off(changed_at));
        }
        text.trim().clone_into(draft);
        listener.judge(text, locale, None);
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
                let late = listener
                    .awaited
                    .take_if(|awaited| awaited.since.elapsed().as_millis() >= u128::from(FINAL_WAIT_MS));
                let ticked = if !listening(call, &mut listener) {
                    listener.forget();
                    listener.awaited = None;
                    Ok(())
                } else if let Some(awaited) = late {
                    eprintln!(
                        "[voice] endpoint call={id} seq={}: no final words in {FINAL_WAIT_MS}ms, taken as drafted",
                        awaited.seq
                    );
                    let silence = u32::try_from(
                        awaited.silence_ms + awaited.since.elapsed().as_millis() as u64,
                    )
                    .ok();
                    let seq = awaited.seq;
                    self.queue_on(call, seq, Some(VoiceInputMode::Text), silence, |speech| {
                        Work::Text {
                            seq,
                            text: awaited.draft,
                            source: TranscriptSource::Device,
                            speech,
                        }
                    })
                } else {
                    let now = listener.now_ms();
                    let marks = listener.endpointer.tick(now).into_iter().collect();
                    self.endpointed(call, &mut listener, marks)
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
                MarkKind::Start { began } => {
                    let seq = next_seq(call);
                    if let Hearing::Audio { turn, .. } = &listener.hearing
                        && takes_live_pcm(call)
                        && let Err(error) = self.open_live(call, seq, turn.clone())
                    {
                        listener.forget();
                        return Err(error);
                    }
                    let began = listener.instant(began);
                    if let Some((at, previous, rule)) = listener.committed.take()
                        && let Some(after) = began.checked_duration_since(at)
                        && after < SPOKE_AGAIN
                    {
                        eprintln!("{}", resumed_line(&call.id, previous, after, rule));
                    }
                    listener.provisional_at = None;
                    listener.pauses.clear();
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
                    listener.provisional_at = Some(listener.instant(mark.at));
                    listener.pause = Some(mark.last_voice);
                    listener.draft += 1;
                    // A verdict counts for the pause its draft was asked in.
                    if !listener.hears_words() {
                        listener.endpointer.unjudge();
                        listener.judged = None;
                    }
                    let early = listener.early.take();
                    self.ask_draft(call, listener);
                    if let (Some(words), Some(seq)) = (early, listener.turn) {
                        self.speculate(call, seq, &words, listener.provisional_at);
                    }
                }
                MarkKind::Resumed => {
                    call.unspeculate("resumed");
                    listener.resumed += 1;
                    listener.pause = None;
                    listener.draft += 1;
                    listener.provisional_at = None;
                    listener.pauses.push(Pause {
                        ms: u32::try_from(mark.silence_ms()).unwrap_or(u32::MAX),
                        finished: listener.judged,
                    });
                    if !listener.hears_words() {
                        listener.judged = None;
                    }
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
                        rule(reason),
                        listener.resumed,
                    );
                    let marks = listener.turn_marks(&mark, reason);
                    listener.committed = Some((listener.instant(mark.at), seq, rule(reason)));
                    // For the turn's timing, once its work is queued.
                    call.endpoint_marks = Some((seq, marks));
                    let taken = self.take_turn(call, listener, seq, mark);
                    // A words turn takes them once its final words come.
                    if !matches!(taken, Ok(true)) {
                        call.endpoint_marks = None;
                    }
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
            // The client finishes its recognizer on the commit and sends the
            // final words (`voice.text`): the turn waits for them, briefly.
            Hearing::Words { text, .. } => {
                let draft = std::mem::take(text);
                if draft.is_empty() {
                    return Ok(false);
                }
                listener.awaited = Some(Awaited {
                    seq,
                    draft,
                    silence_ms: mark.silence_ms(),
                    since: tokio::time::Instant::now(),
                });
                Ok(true)
            }
        }
    }

    /// At a provisional mark, an audio call whose listener drafts for free
    /// hears the turn so far, so the endpointer can judge its words. The
    /// draft lands only on the pause it was asked for, and one runs at a
    /// time: asked while one runs, the next starts when it is done, on the
    /// audio there is by then.
    fn ask_draft(self: &Arc<Self>, call: &Call, listener: &mut Listener) {
        let (Hearing::Audio { turn, vad, .. }, Some(seq)) = (&listener.hearing, listener.turn)
        else {
            return;
        };
        let Some(stt) = call.speech_services.stt.clone() else {
            return;
        };
        // A new draft is asked: what an earlier one heard ahead of the mark
        // no longer stands for this pause.
        listener.early = None;
        if listener.drafting {
            listener.redraft = true;
            return;
        }
        listener.drafting = true;
        let english_model = stt.id().provider_id == crate::speech::local::PROVIDER_ID
            && stt.id().model_id.ends_with("-en");
        let pcm = turn.clone();
        // The turn's audio ends now: where in it the pause's voice was last
        // heard, marked or only let go of by Silero.
        let began = vad.now_ms().saturating_sub(pcm.len() as u64 / 32);
        let pause = match listener.pause {
            Some(last) => Some((last, true)),
            None if listener.endpointer.in_pause() => {
                listener.endpointer.last_voice().map(|last| (last, false))
            }
            None => None,
        }
        .map(|(last, marked)| speech::Pause {
            voiced_ms: last.saturating_sub(began),
            marked,
        });
        let asked = listener.draft;
        let id = call.id.clone();
        let this = Arc::downgrade(self);
        tokio::spawn(async move {
            let words = stt.draft(pcm, pause).await;
            let Some(this) = this.upgrade() else { return };
            let _ = this.change(&id, |call| {
                let Some(mut listener) = call.listener.take() else {
                    return Ok(());
                };
                listener.drafting = false;
                if listener.turn == Some(seq)
                    && listener.draft == asked
                    && let Some(words) = &words
                {
                    listener.judge(words, None, Some(english_model));
                    // A local front starts on a pause's words at its mark,
                    // never before: words that land ahead of it wait there.
                    if listener.pause.is_some() {
                        this.speculate(call, seq, words, listener.provisional_at);
                    } else {
                        listener.early = Some(words.clone());
                    }
                }
                // Only in a pause: a draft asked while the voice is on would
                // judge half a sentence.
                if std::mem::take(&mut listener.redraft) && listener.endpointer.in_pause() {
                    this.ask_draft(call, &mut listener);
                }
                call.listener = Some(listener);
                Ok(())
            });
        });
    }
}

fn rule(reason: Reason) -> &'static str {
    match reason {
        Reason::Finished => "finished",
        Reason::Unfinished => "unfinished",
        Reason::Dictation => "dictation",
        Reason::Longest => "longest",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(
        input: VoiceInputMode,
        call_locale: Option<&str>,
    ) -> impl Fn(&str, Option<bool>) -> bool {
        let root = tempfile::tempdir().unwrap();
        let listener =
            std::cell::RefCell::new(Listener::new(input, call_locale, root.path()).unwrap());
        move |words, english_model| {
            let mut listener = listener.borrow_mut();
            listener.judge(words, None, english_model);
            listener.endpointer.mode() == Mode::Call { english: true }
        }
    }

    #[test]
    fn the_desks_multilingual_model_is_judged_english_only_when_the_words_and_the_language_agree() {
        let v3 = Some(false);
        // A window on an English Mac, a person speaking Greek.
        let english_mac = judged(VoiceInputMode::Audio, Some("en-US"));
        assert!(!english_mac("Μπορείς να δεις το build;", v3));
        assert!(english_mac("Can you look at the build?", v3));
        // Everyday words of other languages are not English enough.
        assert!(!english_mac("Ik wil het niet.", v3));
        assert!(!english_mac("Me do it.", v3));
        // No language named: the words decide.
        let unnamed = judged(VoiceInputMode::Audio, None);
        assert!(unnamed("Check the runners.", v3));
        assert!(
            !unnamed("Ship it.", v3),
            "a short answer with no English-only word waits"
        );
        // A German window: never judged, whatever the words.
        let german = judged(VoiceInputMode::Audio, Some("de-DE"));
        assert!(!german("Check the runners.", v3));
    }

    #[test]
    fn an_english_only_model_is_english_by_construction_unless_the_language_named_is_not() {
        let en = Some(true);
        assert!(judged(VoiceInputMode::Audio, None)("Ship it.", en));
        assert!(judged(VoiceInputMode::Audio, Some("en-GB"))("Yes.", en));
        assert!(!judged(VoiceInputMode::Audio, Some("el-GR"))("Yes.", en));
    }

    /// A committed turn's marks run from the last voiced instant the
    /// endpointer heard, with the provisional mark of the pause that ended
    /// it, every pause before with its verdict, and the committing pause.
    #[test]
    fn a_committed_turn_is_timed_from_the_endpointers_last_voice() {
        let root = tempfile::tempdir().unwrap();
        let mut listener = Listener::new(VoiceInputMode::Text, Some("en-US"), root.path()).unwrap();
        let Hearing::Words { started, .. } = &listener.hearing else {
            unreachable!("a words listener");
        };
        let zero = started.into_std();
        listener.pauses.push(Pause {
            ms: 420,
            finished: Some(false),
        });
        listener.provisional_at = Some(listener.instant(1_200));
        listener.judge("Check the runners.", None, None);
        let commit = Mark {
            kind: MarkKind::Commit {
                reason: Reason::Finished,
                window_ms: 550,
            },
            at: 1_550,
            last_voice: 1_000,
        };
        let marks = listener.turn_marks(&commit, Reason::Finished);
        let started = zero + Duration::from_millis(1_700);
        let mut timing = crate::TurnTiming::start(started, None);
        timing.marks = marks;
        assert_eq!(
            timing.marks_line(Some(zero + Duration::from_millis(1_900)), "c1", 1),
            "[voice] marks call=c1 seq=1 from=voice endpoint_prov=200ms commit=550ms handed=900ms pauses=420:unfinished,550:finished"
        );
        assert!(
            listener.provisional_at.is_none() && listener.pauses.is_empty(),
            "the next turn starts clean"
        );
        // A pause no draft judged commits unjudged at the long window.
        listener.judged = None;
        let long = Mark {
            kind: MarkKind::Commit {
                reason: Reason::Unfinished,
                window_ms: 1_200,
            },
            at: 3_200,
            last_voice: 2_000,
        };
        let mut timing = crate::TurnTiming::start(zero, None);
        timing.marks = listener.turn_marks(&long, Reason::Unfinished);
        assert!(
            timing
                .marks_line(None, "c1", 2)
                .ends_with("commit=1200ms pauses=1200:-"),
            "{}",
            timing.marks_line(None, "c1", 2)
        );
    }

    #[test]
    fn a_client_recognizer_hears_in_the_language_it_names() {
        let words = judged(VoiceInputMode::Text, Some("en-US"));
        assert!(words("Ship it.", None));
        let words = judged(VoiceInputMode::Text, Some("nl-NL"));
        assert!(!words("Check the runners.", None));
        let words = judged(VoiceInputMode::Text, None);
        assert!(words("Check the runners.", None));
        assert!(!words("Ship it.", None));
    }
}
