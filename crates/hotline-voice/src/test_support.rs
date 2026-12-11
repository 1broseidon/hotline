//! Inspection and setup used by the real-room call regression tests.
use super::*;
pub use crate::dispatcher::meter::Meter;
pub use crate::front::brief;
pub use crate::input::validate_audio;
pub use crate::local_front::NOTHING_RUNNING;
pub use crate::synthesis::{goodbye, own_voice, speech_ready};

/// GPT-Live's own wire, for a test that plays its server: the session a
/// call is created with, then what each command puts on the sideband.
pub struct GptLiveWire(crate::realtime::live::Standing);

impl GptLiveWire {
    pub fn created(config: &crate::realtime::RealtimeConfig) -> (Self, serde_json::Value) {
        let opening = crate::realtime::live::opening(&config.instructions);
        (
            Self(crate::realtime::live::Standing::new(&config.instructions)),
            crate::realtime::live::session_settings(
                &opening.instructions,
                &opening.items,
                &config.voice,
            ),
        )
    }

    pub fn sideband(&mut self, command: &crate::realtime::Command) -> Vec<serde_json::Value> {
        crate::realtime::live::sideband_events(&mut self.0, command)
    }
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    super::lock(mutex)
}
pub fn model(id: SpeechId) -> VoiceModel {
    super::model(id)
}

impl Calls {
    pub fn test_begin_turn(&self, id: &str) {
        self.change(id, |call| {
            call.conversation.begin_turn();
            Ok(())
        })
        .unwrap();
    }

    pub fn test_change<T>(
        &self,
        id: &str,
        change: impl FnOnce(&mut Call) -> Result<T, String>,
    ) -> Result<T, String> {
        self.change(id, change)
    }
    pub fn test_activity(&self, id: &str, activity: Instant) {
        self.change(id, |call| {
            call.activity = activity;
            Ok(())
        })
        .unwrap();
    }
    /// The front of call `id` is saying `text` as line `line`, not kept yet.
    pub fn test_front_says(&self, id: &str, line: &str, text: &str) {
        self.change(id, |call| {
            call.speech_line.update(line, text);
            Ok(())
        })
        .unwrap();
    }
    /// Ends call `id` as a newer call's start ends a call it replaces, and
    /// writes what the end left as the start does. Answers `None` when the
    /// end left nothing to write, else the front's line it kept.
    pub fn test_replace(&self, id: &str) -> Option<Option<(String, String)>> {
        let closing = lock(&self.calls)
            .iter_mut()
            .find(|call| call.id == id)?
            .end_unwritten(VoiceEndReason::Replaced)?;
        let line = closing.line().cloned();
        closing.detach();
        closing.end();
        Some(line)
    }
    pub fn test_writer(&self, persona: &str) -> String {
        self.writer(persona)
    }
    pub async fn test_synthesize(&self, speech: &CallSpeech, text: &str) -> Result<Clip, String> {
        self.synthesize(speech, text).await
    }
}

pub use crate::replies::Replies;
pub const BUDGET_LINE: &str = super::BUDGET_LINE;
pub const ERROR_LINE: &str = super::ERROR_LINE;
pub const RETRY_LINE: &str = super::RETRY_LINE;
pub const REWRITE_WAIT: Duration = super::REWRITE_WAIT;
pub const THINKING_AGAIN: Duration = super::THINKING_AGAIN;
pub const TOOL_OVERHEAD_BYTES: usize = crate::dispatcher::meter::TOOL_OVERHEAD_BYTES;

impl Calls {
    pub fn test_ready_for(&self, id: &str) -> Result<(), String> {
        self.ready_for(id)
    }
    pub fn test_lose_front(&self, id: &str) {
        self.fail_front(
            id,
            "Live voice disconnected and could not reconnect.".into(),
        );
    }
    pub async fn test_say(
        &self,
        id: &str,
        text: &str,
        interrupted: &CancellationToken,
        ended: &CancellationToken,
    ) -> Result<(), String> {
        self.say(id, text, interrupted, ended).await
    }
    pub fn test_clip(
        &self,
        id: &str,
        line: &str,
        index: u32,
        last: bool,
        clip: &Clip,
        interrupted: Option<&CancellationToken>,
    ) {
        self.clip(
            id,
            line,
            index,
            last,
            clip,
            interrupted,
            crate::heard::Words::None,
        );
    }
}
pub use crate::dispatcher::{speed_family, untrusted};

impl Calls {
    /// Exercise the production voice-card boundary without microphone timing.
    pub async fn test_answer_card_words(&self, call: &str, words: &str) -> Option<String> {
        self.answer_card_words(call, words).await
    }
}

impl Calls {
    /// Whether a person is mid-utterance on the call, as the front or the
    /// phone last reported.
    pub fn test_caller_speaking(&self, id: &str) -> bool {
        self.change(id, |call| Ok(call.caller_speaking)).unwrap()
    }
}
