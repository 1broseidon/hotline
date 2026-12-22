//! What a call hears: typed words, utterances and audio, checked before any of
//! it is paid for.

use super::call_room::{Helper, StopWhat, Told};
use super::ledger::{self, Kind};
use super::listen::Final;
use super::settings::VoiceSettings;
use super::speech::local;
use super::speech::{self, Clip, SpeechOutput};
use super::synthesis::own_voice;
use super::{
    Call, CallSpeech, Calls, FRONT_LINE, Input, MAX_AUDIO, TranscriptSource, Work, realtime,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use hotline_contract::{VoiceInputMode, VoiceState};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// What a stop answers when nothing was running on the call.
pub(crate) const NOTHING_STOPPED: &str = "There's nothing running for me to stop, so nothing was stopped. Tell the person there was nothing to stop.";

impl Calls {
    pub fn input_state(&self, id: &str, speaking: bool) -> Result<(), String> {
        self.change(id, |call| {
            if call.front.is_some() {
                return Err("Live voice reports its own input state.".into());
            }
            call.caller_speaking = speaking;
            Ok(())
        })
    }

    pub fn utterance(
        &self,
        id: &str,
        seq: u32,
        mime: &str,
        data: &str,
        duration: u32,
        silence_ms: Option<u32>,
    ) -> Result<(), String> {
        if !(1..=20_000).contains(&duration) || !matches!(mime, "audio/wav" | "audio/mp4") {
            return Err("Send a WAV or AAC/MP4 utterance lasting at most 20 seconds.".into());
        }
        if data.len() > MAX_AUDIO * 4 / 3 + 4 {
            return Err("That voice clip is too large.".into());
        }
        let bytes = STANDARD
            .decode(data)
            .map_err(|_| "Voice audio must be standard base64.".to_string())?;
        if bytes.is_empty() || bytes.len() > MAX_AUDIO {
            return Err("That voice clip is empty or too large.".into());
        }
        let duration = validate_audio(mime, &bytes, duration)?;
        self.queue_utterance(id, seq, Some(VoiceInputMode::Audio), silence_ms, |speech| {
            Work::Utterance {
                seq,
                clip: Clip {
                    mime: mime.into(),
                    bytes,
                },
                duration,
                speech,
            }
        })
    }

    /// Only a finalized device transcript enters the paid response pipeline.
    /// `silence_ms` is how long the client waited after the person stopped
    /// speaking before it ended the turn, for the turn's timing line.
    /// On a call the desk ends turns on, these are the final words of the
    /// turn it committed ([`super::listen`]), timed from its commit.
    pub fn text(
        &self,
        id: &str,
        seq: u32,
        text: &str,
        silence_ms: Option<u32>,
    ) -> Result<(), String> {
        let awaited = self.change(id, |call| {
            Ok(call
                .listener
                .as_mut()
                .map_or(Final::Own, |listener| listener.take_final(seq, text)))
        })?;
        match awaited {
            Final::Own => self.queue_text(id, seq, text, TranscriptSource::Device, silence_ms),
            Final::Late => Ok(()),
            Final::Awaited { text, silence_ms } => {
                self.queue_text(id, seq, &text, TranscriptSource::Device, Some(silence_ms))
            }
        }
    }

    /// The front's work route: on a call to a teammate, the request goes
    /// into the teammate's main conversation as the person's line said on
    /// this call ([`CallRoom::tell_teammate`](super::call_room::CallRoom::tell_teammate)),
    /// and the call thinks until that turn ends. Its replies are said here
    /// through [`Calls::delivery`] while the call is up; the turn keeps
    /// running after it. On a desk call the words go to the call assistant.
    pub(crate) async fn tell_teammate(
        &self,
        id: &str,
        seq: u32,
        words: &str,
        capability: Option<&hotline_tools::capability::CapabilityLease>,
    ) -> Result<Told, String> {
        if words.trim().is_empty() || words.chars().count() > 8_000 {
            return Err("Work needs between 1 and 8,000 characters.".into());
        }
        let target = self.change(id, |call| {
            if call.cards.answered {
                return Err(
                    "The caller's answer was already recorded for the card. No work was requested."
                        .into(),
                );
            }
            if call.front.is_none() && call.local.is_none() {
                return Err("This call has no live voice.".into());
            }
            if call.state == VoiceState::Held {
                return Err("Resume the call first.".into());
            }
            let target = call.target.clone();
            if target.is_some() {
                capability
                    .ok_or("This call has no teammate lease.")?
                    .check()?;
                call.seq = Some(seq);
                call.begin_answer(seq);
                call.words = words.into();
                call.activity = Instant::now();
                call.state(VoiceState::Thinking, None);
            }
            Ok(target)
        })?;
        let Some(persona) = target else {
            self.queue_text(id, seq, words, TranscriptSource::Front, None)?;
            return Ok(Told::Started);
        };
        let origin = super::Origin {
            call_id: id.into(),
            seq,
            direct: true,
            front: true,
        };
        let result = self
            .room
            .tell_teammate(&persona, words, &origin, &self.live_work_instruction(id))
            .await;
        if result.is_err() {
            let _ = self.change(id, |call| {
                if call.answering == Some(seq) {
                    call.answering = None;
                    if call.state == VoiceState::Thinking {
                        call.state(call.resting(), None);
                    }
                }
                Ok(())
            });
        }
        result
    }

    /// A helper of the teammate's for a separate piece of work, started from
    /// this call: the teammate's, not the call's, so the call does not wait
    /// on it and a hang-up leaves it running.
    pub(crate) async fn start_helper(
        &self,
        id: &str,
        title: &str,
        words: &str,
        capability: Option<&hotline_tools::capability::CapabilityLease>,
    ) -> Result<Helper, String> {
        if words.trim().is_empty() || words.chars().count() > 8_000 {
            return Err("Work needs between 1 and 8,000 characters.".into());
        }
        let persona = self.change(id, |call| {
            if call.cards.answered {
                return Err(
                    "The caller's answer was already recorded for the card. No work was requested."
                        .into(),
                );
            }
            if call.state == VoiceState::Held {
                return Err("Resume the call first.".into());
            }
            let persona = call
                .target
                .clone()
                .ok_or("A desk call has no helpers: use tell_teammate.")?;
            capability
                .ok_or("This call has no teammate lease.")?
                .check()?;
            call.activity = Instant::now();
            Ok(persona)
        })?;
        self.room.start_helper(&persona, title, words).await
    }

    /// The person's explicit stop: the main conversation's turn, one helper,
    /// or all of it. What it answers says what was running and is stopped:
    /// a stop answered as done when nothing ran was said as "I've stopped."
    /// on the voice bench.
    pub(crate) async fn stop_work(&self, id: &str, what: &StopWhat) -> Result<String, String> {
        let persona = self.change(id, |call| {
            if call.state == VoiceState::Held {
                return Err("Resume the call first.".into());
            }
            call.target
                .clone()
                .ok_or_else(|| "Choose a teammate first.".to_string())
        })?;
        let stopped = self.room.stop_work(&persona, what).await?;
        if matches!(what, StopWhat::Main | StopWhat::All) {
            self.change(id, |call| {
                call.answering = None;
                call.state(call.resting(), None);
                Ok(())
            })?;
        }
        if stopped.is_empty() {
            return Ok(match what {
                StopWhat::Helper(helper) => format!(
                    "No running helper has the id {:?}, so nothing was stopped. Check the running work before you say anything about it.",
                    crate::front_prompt::clip_scrubbed(helper, 40)
                ),
                StopWhat::Main | StopWhat::All => NOTHING_STOPPED.into(),
            });
        }
        Ok(stopped_line(&stopped))
    }

    /// What runs for the call's teammate now, fresh from the room: the main
    /// conversation's turn and each helper, how long each has run and what
    /// it did last.
    pub(crate) fn check_work(&self, id: &str) -> Result<String, String> {
        let persona = self.change(id, |call| {
            call.target
                .clone()
                .ok_or_else(|| "A desk call has no running work of its own.".to_string())
        })?;
        let running = self.room.running_work(&persona);
        Ok(super::front::running_now(
            &running,
            Some(chrono::Local::now().timestamp_millis()),
        ))
    }

    /// What runs for the call's teammate now, or `None` on a desk call,
    /// which has no running work of its own.
    pub(crate) fn running_work(&self, id: &str) -> Option<super::call_room::RunningWork> {
        let persona = self
            .change(id, |call| Ok(call.target.clone()))
            .ok()
            .flatten()?;
        Some(self.room.running_work(&persona))
    }

    pub(crate) fn record_tool(
        &self,
        id: &str,
        tool_id: &str,
        name: &str,
        arguments: &str,
        output: Option<&str>,
    ) {
        let _ = self.change(id, |call| {
            let id = tool_id;
            if let Some(record) = &call.record {
                record.line(&serde_json::json!({
                    "kind":"tool", "id":id,
                    "ts":chrono::Local::now().timestamp_millis(), "toolCallId":id, "title":name,
                    "output":[{"type":"text", "text":format!("{arguments}\n{}", output.unwrap_or_default())}], "status":if output.is_some() { "completed" } else { "in_progress" }
                }));
            }
            Ok(())
        });
    }

    pub(super) fn queue_text(
        &self,
        id: &str,
        seq: u32,
        text: &str,
        source: TranscriptSource,
        silence_ms: Option<u32>,
    ) -> Result<(), String> {
        if text.len() > 32_000 || text.chars().count() > 8_000 {
            return Err("A voice transcript may contain at most 8,000 characters.".into());
        }
        let text = text.trim();
        if text.is_empty() {
            return Err("A finalized voice transcript cannot be empty.".into());
        }
        let input = match source {
            TranscriptSource::Front => None,
            _ => Some(VoiceInputMode::Text),
        };
        self.queue_utterance(id, seq, input, silence_ms, |speech| Work::Text {
            seq,
            text: text.into(),
            source,
            speech,
        })
    }

    /// Work on what was said. `input_mode` is the person's own input, which
    /// a front call refuses; `None` is the front relaying, which only a front
    /// call takes.
    pub(super) fn queue_utterance(
        &self,
        id: &str,
        seq: u32,
        input_mode: Option<VoiceInputMode>,
        silence_ms: Option<u32>,
        work: impl FnOnce(CancellationToken) -> Work,
    ) -> Result<(), String> {
        self.change(id, |call| {
            self.queue_on(call, seq, input_mode, silence_ms, work)
        })
    }

    /// [`Self::queue_utterance`] on a call already in hand.
    pub(super) fn queue_on(
        &self,
        call: &mut Call,
        seq: u32,
        input_mode: Option<VoiceInputMode>,
        silence_ms: Option<u32>,
        work: impl FnOnce(CancellationToken) -> Work,
    ) -> Result<(), String> {
        match (input_mode, call.front.is_some()) {
            (Some(_), true) => return Err(FRONT_LINE.into()),
            (None, false) => return Err("This call has no voice front.".into()),
            _ => {}
        }
        if let Some(input_mode) = input_mode
            && call.input_mode != input_mode
        {
            return Err(match call.input_mode {
                VoiceInputMode::Text => "This call accepts finalized text, not microphone audio.",
                VoiceInputMode::Audio => {
                    "This call accepts microphone audio, not device transcripts."
                }
            }
            .into());
        }
        if call.state == VoiceState::Held {
            return Err("Resume the call before speaking.".into());
        }
        if call.seq.is_some_and(|previous| seq <= previous) {
            return Err("Utterance sequence numbers must rise.".into());
        }
        if call.utterance_pending {
            return Err("The previous utterance is still being handled.".into());
        }
        // Input for another turn, typed or heard, ends a speculation.
        call.unspeculate_other(seq, "input");
        let speech = CancellationToken::new();
        // A front speaks for itself; only the person's input is heard
        // and answered by the pipeline's providers.
        if let Some(input_mode) = input_mode {
            call.speech_services = self.resolve_speech(input_mode, call.target.as_deref())?;
        }
        call.work
            .try_send(work(speech.clone()))
            .map_err(|_| "The voice call is busy. Try again shortly.".to_string())?;
        call.input = None;
        call.speech.cancel();
        call.speech = speech;
        call.deliveries.cancel();
        call.deliveries = CancellationToken::new();
        call.stop_streams(false);
        call.utterance_pending = true;
        let started = Instant::now();
        call.first_clip_started = Some(started);
        call.turn_timing = Some(super::TurnTiming::begin(call, seq, started, silence_ms));
        call.waiting_sound = false;
        call.last_spoken_at = None;
        call.overrun_nudged = false;
        call.feedback_at = Some(tokio::time::Instant::now());
        call.seq = Some(seq);
        call.activity = Instant::now();
        call.state(VoiceState::Thinking, None);
        Ok(())
    }

    /// A direct call to `target` speaks in that teammate's own voice when it has one.
    pub(super) fn resolve_speech(
        &self,
        input_mode: VoiceInputMode,
        target: Option<&str>,
    ) -> Result<CallSpeech, String> {
        self.speech_from(&self.room.connected(), input_mode, target)
    }

    /// [`Self::resolve_speech`], from what the vault was already read to hold.
    pub(super) fn speech_from(
        &self,
        connected: &speech::Connected,
        input_mode: VoiceInputMode,
        target: Option<&str>,
    ) -> Result<CallSpeech, String> {
        if let Some(services) = &self.injected {
            return Ok(match input_mode {
                VoiceInputMode::Audio => CallSpeech::audio(services.speech.clone()),
                VoiceInputMode::Text => CallSpeech::output(SpeechOutput {
                    tts: services.speech.tts.clone(),
                    fallback_tts: services.speech.fallback_tts.clone(),
                }),
            });
        }
        let resolve = |settings: &VoiceSettings| match input_mode {
            VoiceInputMode::Audio => speech::resolve(connected, settings).map(CallSpeech::audio),
            VoiceInputMode::Text => {
                speech::resolve_output(connected, settings).map(CallSpeech::output)
            }
        };
        let settings = self.settings();
        let desk = resolve(&settings)?;
        let own = target
            .and_then(|target| {
                hotline_room::room::roster(&self.log)
                    .into_iter()
                    .find(|persona| persona.id == target)
            })
            .and_then(|persona| persona.voice)
            .and_then(|voice| own_voice(&settings, &voice, &desk.tts.id()));
        // A voice the provider no longer takes leaves the desk's in place.
        Ok(own
            .and_then(|settings| resolve(&settings).ok())
            .unwrap_or(desk))
    }

    pub(super) fn speech_for(&self, id: &str) -> Result<CallSpeech, String> {
        self.change(id, |call| {
            // Connection revocation ends the call; disconnected providers may not
            // continue to use a key retained by its current sentence adapters.
            if !self.connected(call.speech_services.tts.as_ref()) {
                return Err("The voice provider is no longer connected.".into());
            }
            Ok(call.speech_services.clone())
        })
    }

    pub(super) fn connected(&self, speech: &dyn speech::Speech) -> bool {
        if self.injected.is_some() {
            return true;
        }
        // The desk's own model, hearing or speaking, is there while it is installed.
        if speech.id().provider_id == local::PROVIDER_ID {
            let model_id = speech.id().model_id;
            return local::installed(self.room.speech_root())
                .iter()
                .any(|model| model.id == model_id);
        }
        self.login_connected(&speech.id().provider_id, speech.is_subscription())
    }

    /// Whether the key, or the Grok login, a provider was resolved with is
    /// still in the vault.
    pub(super) fn login_connected(&self, provider_id: &str, subscription: bool) -> bool {
        let auth: std::collections::HashMap<_, _> =
            self.room.connected().providers.into_iter().collect();
        if provider_id == realtime::live::PROVIDER_ID {
            matches!(
                auth.get(provider_id),
                Some(hotline_room::provider_auth::ProviderAuth::Login { .. })
            )
        } else if subscription {
            matches!(
                auth.get("xai"),
                Some(hotline_room::provider_auth::ProviderAuth::StoredLogin { .. })
            )
        } else {
            auth.contains_key(provider_id)
        }
    }

    /// One chunk of a live PCM turn. The last chunk may carry `silence_ms`,
    /// the pause the client waited for before it ended the turn.
    pub fn audio(
        &self,
        id: &str,
        seq: u32,
        index: u32,
        data: &str,
        last: bool,
        silence_ms: Option<u32>,
    ) -> Result<(), String> {
        let bytes = pcm_chunk(data)?;
        if bytes.is_empty() && !last {
            return Err("Send at most 32 KiB of PCM16 per chunk.".into());
        }
        self.change(id, |call| {
            if call.state == VoiceState::Held {
                return Err("Resume the call before speaking.".into());
            }
            if call.front.is_some() {
                return Err(FRONT_LINE.into());
            }
            if !call.stream_audio || !takes_live_pcm(call) {
                return Err("This call does not accept live PCM.".into());
            }
            if index == 0 {
                self.open_live(call, seq, bytes)?;
            } else {
                let input = call
                    .input
                    .as_ref()
                    .ok_or("There is no live voice input to continue.")?;
                if input.seq != seq || input.index != index {
                    return Err("Voice audio chunks must arrive in order.".into());
                }
                self.more_live(call, &bytes)?;
            }
            if last {
                close_live(call, silence_ms);
            }
            Ok(())
        })
    }

    /// Opens turn `seq` of live PCM with its first audio, `bytes`: the
    /// listener is resolved again, its first audio paid for and the turn's
    /// work queued, reading the rest as it comes.
    pub(super) fn open_live(
        &self,
        call: &mut Call,
        seq: u32,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        if bytes.is_empty()
            || call.utterance_pending
            || call.seq.is_some_and(|previous| seq <= previous)
        {
            return Err("Start a new, increasing voice sequence with audio.".into());
        }
        let services = self.resolve_speech(VoiceInputMode::Audio, call.target.as_deref())?;
        let stt = services
            .stt
            .as_ref()
            .filter(|s| s.supports_live_input())
            .cloned()
            .ok_or("The voice provider no longer accepts live PCM.")?;
        if !self.connected(stt.as_ref()) {
            return Err("The voice provider no longer accepts live PCM.".into());
        }
        stt.hears_desk_call(call.desk);
        let work_slot = call
            .work
            .try_reserve()
            .map_err(|_| "The voice call is busy. Try again shortly.".to_string())?;
        self.pay(
            Kind::Stt,
            ledger::stt_live_usd(&stt.id().provider_id, bytes.len() as f64 / 32_000.0),
        )?;
        let (sender, input) = mpsc::channel(32);
        let length = bytes.len();
        sender
            .try_send(bytes)
            .map_err(|_| "The voice input is busy.".to_string())?;
        let committed = Arc::new(AtomicU32::new(0));
        let speech = CancellationToken::new();
        work_slot.send(Work::Live {
            seq,
            input: Mutex::new(Some(input)),
            committed: committed.clone(),
            stt: stt.clone(),
            speech: speech.clone(),
        });
        call.speech.cancel();
        call.speech = speech;
        call.deliveries.cancel();
        call.deliveries = CancellationToken::new();
        call.stop_streams(false);
        call.speech_services = services;
        call.seq = Some(seq);
        call.utterance_pending = true;
        call.input = Some(Input {
            seq,
            index: 1,
            bytes: length,
            sender,
            committed,
            stt,
        });
        call.activity = Instant::now();
        Ok(())
    }

    /// More of the open live turn's audio, paid for before it is passed on.
    pub(super) fn more_live(&self, call: &mut Call, bytes: &[u8]) -> Result<(), String> {
        let input = call
            .input
            .as_mut()
            .ok_or("There is no live voice input to continue.")?;
        if input.bytes + bytes.len() > 640_000 {
            return Err("A voice turn may last at most 20 seconds.".into());
        }
        if !bytes.is_empty() {
            let slot = input
                .sender
                .try_reserve()
                .map_err(|_| "The live voice input is busy. Call again.".to_string())?;
            // No provider work is accepted before its budget reservation.
            self.pay(
                Kind::Stt,
                ledger::stt_live_usd(&input.stt.id().provider_id, bytes.len() as f64 / 32_000.0),
            )?;
            slot.send(bytes.to_vec());
        }
        input.bytes += bytes.len();
        input.index += 1;
        call.activity = Instant::now();
        Ok(())
    }
}

/// One base64 piece of PCM16: at most 32 KiB, whole samples.
pub(super) fn pcm_chunk(data: &str) -> Result<Vec<u8>, String> {
    if data.len() > 32_768 * 4 / 3 + 4 {
        return Err("A voice audio chunk is too large.".into());
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| "Voice audio must be standard base64.".to_string())?;
    if bytes.len() > 32_768 || bytes.len() % 2 != 0 {
        return Err("Send at most 32 KiB of PCM16 per chunk.".into());
    }
    Ok(bytes)
}

/// Whether the call hears audio with a listener that takes live PCM.
pub(super) fn takes_live_pcm(call: &Call) -> bool {
    call.input_mode == VoiceInputMode::Audio
        && call
            .speech_services
            .stt
            .as_ref()
            .is_some_and(|s| s.supports_live_input())
}

/// Ends the open live turn: what it carried is all there is, the listener
/// finalizes, and the call thinks. `silence_ms` is how long the person had
/// been quiet when the turn was called over, for the turn's timing line.
pub(super) fn close_live(call: &mut Call, silence_ms: Option<u32>) {
    let Some(input) = call.input.take() else {
        return;
    };
    input.committed.store(input.bytes as u32, Ordering::SeqCst);
    drop(input.sender);
    let started = Instant::now();
    call.first_clip_started = Some(started);
    call.turn_timing = Some(super::TurnTiming::begin(
        call, input.seq, started, silence_ms,
    ));
    call.waiting_sound = false;
    call.last_spoken_at = None;
    call.overrun_nudged = false;
    call.feedback_at = Some(tokio::time::Instant::now());
    call.state(VoiceState::Thinking, None);
}

pub fn validate_audio(mime: &str, bytes: &[u8], duration: u32) -> Result<u32, String> {
    if mime == "audio/mp4" {
        if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
            return Err("Send an AAC clip in an MP4 container.".into());
        }
        let actual = mp4_duration(bytes, 0)?.ok_or("The MP4 clip has no duration.")?;
        if actual == 0 || actual > 20_000 || (i64::from(actual) - i64::from(duration)).abs() > 250 {
            return Err("Send at most 20 seconds of audio with its actual duration.".into());
        }
        return Ok(actual);
    }
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Send a PCM WAV clip.".into());
    }
    let mut offset = 12;
    let mut format = false;
    let mut saw_format = false;
    let mut samples = None;
    while offset + 8 <= bytes.len() {
        let size = u32::from_le_bytes(
            bytes[offset + 4..offset + 8]
                .try_into()
                .expect("four bytes"),
        ) as usize;
        let end = (offset + 8)
            .checked_add(size)
            .filter(|end| *end <= bytes.len())
            .ok_or("The WAV clip is truncated.")?;
        if &bytes[offset..offset + 4] == b"fmt " {
            if saw_format {
                return Err("The WAV clip repeats its format.".into());
            }
            saw_format = true;
            let f = &bytes[offset + 8..end];
            format = f.len() >= 16
                && f[..2] == 1u16.to_le_bytes()
                && f[2..4] == 1u16.to_le_bytes()
                && f[4..8] == 16_000u32.to_le_bytes()
                && f[14..16] == 16u16.to_le_bytes();
        }
        if &bytes[offset..offset + 4] == b"data" {
            if samples.is_some() {
                return Err("The WAV clip repeats its samples.".into());
            }
            samples = Some(size);
        }
        offset = end + (size % 2);
    }
    let size = samples.ok_or("The WAV clip has no samples.")?;
    if !format
        || size == 0
        || size > 640_000
        || size % 2 != 0
        || (size as i64 * 1000 / 32_000 - i64::from(duration)).abs() > 250
    {
        return Err(
            "Send 16 kHz mono PCM16 WAV, at most 20 seconds, with its actual duration.".into(),
        );
    }
    Ok((size as u32).div_ceil(32))
}

pub(super) fn mp4_duration(bytes: &[u8], depth: u8) -> Result<Option<u32>, String> {
    if depth > 5 {
        return Err("The MP4 clip is too deeply nested.".into());
    }
    let mut offset = 0usize;
    let mut duration = None;
    let malformed = || "The MP4 clip is malformed.".to_string();
    while offset < bytes.len() {
        let header = bytes.get(offset..offset + 8).ok_or_else(malformed)?;
        let mut size = u32::from_be_bytes(header[..4].try_into().expect("four bytes")) as usize;
        let mut header_size = 8;
        if size == 1 {
            size = u64::from_be_bytes(
                bytes
                    .get(offset + 8..offset + 16)
                    .ok_or_else(malformed)?
                    .try_into()
                    .expect("eight bytes"),
            )
            .try_into()
            .map_err(|_| malformed())?;
            header_size = 16;
        } else if size == 0 {
            size = bytes.len() - offset;
        }
        if size < header_size {
            return Err(malformed());
        }
        let end = offset
            .checked_add(size)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(malformed)?;
        let body = &bytes[offset + header_size..end];
        let found = match &header[4..8] {
            b"moov" | b"trak" | b"mdia" => mp4_duration(body, depth + 1)?,
            b"mdhd" => {
                let version = *body.first().ok_or_else(malformed)?;
                let (scale_at, duration_at, width) = match version {
                    0 => (12, 16, 4),
                    1 => (20, 24, 8),
                    _ => return Err(malformed()),
                };
                let scale = u64::from(u32::from_be_bytes(
                    body.get(scale_at..scale_at + 4)
                        .ok_or_else(malformed)?
                        .try_into()
                        .expect("four bytes"),
                ));
                let raw = body
                    .get(duration_at..duration_at + width)
                    .ok_or_else(malformed)?;
                let count = if width == 4 {
                    u64::from(u32::from_be_bytes(raw.try_into().expect("four bytes")))
                } else {
                    u64::from_be_bytes(raw.try_into().expect("eight bytes"))
                };
                if scale == 0 {
                    return Err(malformed());
                }
                Some(
                    count
                        .checked_mul(1000)
                        .ok_or_else(malformed)?
                        .div_ceil(scale)
                        .try_into()
                        .map_err(|_| malformed())?,
                )
            }
            _ => None,
        };
        if let Some(found) = found {
            duration = Some(duration.map_or(found, |old: u32| old.max(found)));
        }
        offset = end;
    }
    Ok(duration)
}

/// What a stop answers with the titles it stopped: each scrubbed and clipped,
/// since a title is the model's own words and goes back into the front.
fn stopped_line(stopped: &[String]) -> String {
    let names: Vec<String> = stopped
        .iter()
        .map(|title| format!("{:?}", crate::front_prompt::clip_scrubbed(title, 120)))
        .collect();
    format!(
        "Stopped work on {}. Anything not yet completed is left unfinished.",
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::stopped_line;

    #[test]
    fn a_stopped_title_is_said_scrubbed_and_clipped() {
        let line = stopped_line(&[
            "Boat count".into(),
            format!("Push with sk-abc123\n\n{}", "harbour ".repeat(40)),
        ]);
        assert!(
            line.starts_with("Stopped work on \"Boat count\", \"Push with"),
            "{line}"
        );
        assert!(!line.contains("sk-abc123"), "{line}");
        assert!(!line.contains("\\n"), "{line}");
        assert!(line.contains('…') && line.len() < 400, "{line}");
    }
}
