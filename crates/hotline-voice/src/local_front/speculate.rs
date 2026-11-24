//! A local front's turn started early: at the endpointer's provisional mark,
//! on the words the desk drafted in that pause, and held until the commit
//! (voice-local design, section 4).
//!
//! A speculation sends the model the committed list and one more user
//! message, the draft, and reads its reply as a turn would: cut into units,
//! the first synthesised when the call's voice costs nothing, every unit and
//! any tool call held. Until the commit nothing it does is heard, seen,
//! recorded or run: no line on the call, no event a client renders, no state
//! change, no tool, read-only lookups included. The committed list is never
//! touched, so a speculation thrown away leaves the next request byte for
//! byte what it would have been without it.
//!
//! It is thrown away when the person carries on (the endpointer's resumed
//! mark), when the call is held or ends, when other input arrives on the
//! call, or when a newer speculation replaces it. At the commit the turn
//! takes it ([`Calls::speculated`]): if the request it sent is the one the
//! commit would send, with the committed words equal to the draft's but for
//! case, spacing and punctuation, it is a hit and what it holds is released
//! in order; otherwise it is a miss, dropped, and the turn starts again.
//!
//! The local front runs on this machine and costs nothing, so a speculation
//! is never paid for. The held clip is made only by the desk's own voice:
//! words that may be thrown away never leave the machine before the commit,
//! for a hosted voice, subscription or paid, makes its clips at release, as
//! a turn that did not speculate does.

use super::super::speech::{Clip, Speech, SpeechId, local};
use super::super::synthesis::playable;
use super::super::{Call, Calls, Hold, TurnTiming, lock, spoken};
use super::{LocalFront, Mark, TurnLog, Written, round};
use hotline_contract::VoiceState;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;

/// A speculation in flight or held: what it was started on, what it sent,
/// and its output, which only the turn that takes it reads.
pub(crate) struct Speculation {
    call: String,
    pub(super) seq: u32,
    /// The draft it was started on, as heard.
    pub(super) heard: String,
    /// The request it sent.
    pub(super) body: Value,
    /// When it sent it, and the provisional mark it was started in.
    pub(super) sent: Instant,
    provisional: Option<Instant>,
    pub(super) times: Arc<Mutex<Times>>,
    /// What became of it, and why, for its line in the log when it goes.
    fate: (&'static str, &'static str),
    pub(super) out: mpsc::UnboundedReceiver<Out>,
    /// Dropped with the speculation: stops its task, which closes the
    /// model's stream and drops whatever it held.
    _stop: tokio_util::sync::DropGuard,
}

/// When a speculation's first token, first unit and held clip came, and
/// what its reply cost as Ollama reported it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Times {
    pub(super) first_token: Option<Instant>,
    pub(super) first_unit: Option<Instant>,
    pub(super) clip: Option<Instant>,
    cost: Option<super::ollama::Cost>,
}

/// What a speculation holds for the turn that takes it, in order.
pub(super) enum Out {
    Unit(String),
    /// The first speakable unit, with its clip already made.
    Held(String, Clip),
    /// The reply is over: as written, tool calls held in it, and its log.
    Done(Result<Written, String>, TurnLog),
}

/// One call's speculation, and the turn whose last one was thrown away.
#[derive(Default)]
pub(super) struct Slot {
    current: Option<Speculation>,
    cancelled: Option<u32>,
}

/// What the committed turn finds.
pub(crate) enum Speculated {
    None,
    /// Its speculation was thrown away before the commit.
    Cancelled,
    Held(Box<Speculation>),
}

/// Whether two transcripts say the same words: case, spacing and
/// punctuation aside. An apostrophe joins (`don't` is `dont`); any other
/// mark is a space.
pub(crate) fn same_words(a: &str, b: &str) -> bool {
    fn words(text: &str) -> String {
        let spaced: String = text
            .chars()
            .filter(|c| !matches!(c, '\'' | '\u{2019}'))
            .flat_map(char::to_lowercase)
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect();
        spaced.split_whitespace().collect::<Vec<_>>().join(" ")
    }
    words(a) == words(b)
}

impl Call {
    /// Throws this call's speculation away, `why` said in the log.
    pub(crate) fn unspeculate(&self, why: &'static str) {
        if let Some(local) = &self.local {
            local.unspeculate(why);
        }
    }

    /// Throws away a speculation for any turn but `seq`: other input came.
    pub(crate) fn unspeculate_other(&self, seq: u32, why: &'static str) {
        if let Some(local) = &self.local
            && lock(&local.speculation)
                .current
                .as_ref()
                .is_some_and(|current| current.seq != seq)
        {
            local.unspeculate(why);
        }
    }
}

impl LocalFront {
    fn unspeculate(&self, why: &'static str) {
        let mut slot = lock(&self.speculation);
        if let Some(mut gone) = slot.current.take() {
            slot.cancelled = Some(gone.seq);
            gone.fate = ("cancelled", why);
        }
    }
}

impl Drop for Speculation {
    /// Its line in the log, never its words: what became of it and why,
    /// when it was sent after the provisional mark, when its marks came
    /// after it was sent, what Ollama says its reply cost, and how long it
    /// lived.
    fn drop(&mut self) {
        let times = *lock(&self.times);
        let after = |at: Option<Instant>| {
            at.map_or_else(
                || "-".to_string(),
                |at| format!("{}ms", at.saturating_duration_since(self.sent).as_millis()),
            )
        };
        let (outcome, why) = self.fate;
        eprintln!(
            "[voice] spec call={} seq={} outcome={outcome} why={why} sent={} first_token={} first_unit={} held_clip={} prompt={} ended={}ms",
            self.call,
            self.seq,
            self.provisional.map_or_else(
                || "-".to_string(),
                |at| format!("{}ms", self.sent.saturating_duration_since(at).as_millis())
            ),
            after(times.first_token),
            after(times.first_unit),
            after(times.clip),
            times.cost.map_or_else(
                || "-".to_string(),
                |cost| format!(
                    "{}tok/{}ms/load{}ms",
                    cost.prompt_tokens, cost.prompt_ms, cost.load_ms
                )
            ),
            self.sent.elapsed().as_millis(),
        );
    }
}

impl Calls {
    /// At a provisional mark of turn `seq`, with `words` drafted for the
    /// pause: starts the local front's reply to them, held until commit,
    /// replacing any speculation before it. Nothing when the call has no
    /// local front ready, has speculation turned off, is held or over, or
    /// the draft is empty; and nothing new when the words are the ones
    /// already being speculated on.
    ///
    /// Speculation spends nothing because the local front only runs on this
    /// machine (`local_front::on_this_machine`, `ollama::on_device`). If a
    /// hosted model is ever allowed in the front slot, speculation must be
    /// off for it, or each one counted against the Chat budget and stopped
    /// when the budget is spent: a speculation thrown away was paid for.
    pub(crate) fn speculate(
        &self,
        call: &Call,
        seq: u32,
        words: &str,
        provisional: Option<Instant>,
    ) {
        let Some(local) = &call.local else {
            return;
        };
        let words = words.trim();
        if !local.config.speculate
            || words.is_empty()
            || call.hold != Hold::Off
            || call.state == VoiceState::Ended
            || call.front.is_some()
        {
            return;
        }
        // A front still warming is not waited for here.
        let Some(Some(ready)) = local.ready.get().cloned() else {
            return;
        };
        let mut slot = lock(&local.speculation);
        if let Some(current) = &slot.current {
            if current.seq == seq && same_words(&current.heard, words) {
                return;
            }
            if let Some(mut gone) = slot.current.take() {
                gone.fate = ("cancelled", "replaced");
            }
        }
        // What the turn would send now, read and not taken: the lines said
        // since the last reply and what was heard of a cut one stay where
        // they are for the turn that commits.
        let others = lock(&ready.others).clone();
        let messages = super::turn_messages(
            &lock(&ready.own),
            others,
            call.speech_line.pending.clone(),
            words,
        );
        // Built under the calls lock: about 40 µs at the history cap.
        let body = lock(&ready.context).request(&messages);
        let voice = self.held_voice(call);
        let stop = call.cancel.child_token();
        let (out, held) = mpsc::unbounded_channel();
        let times = Arc::new(Mutex::new(Times::default()));
        let sent = Instant::now();
        let task = run(
            local.http.clone(),
            local.config.server.clone(),
            body.clone(),
            voice,
            times.clone(),
            sent,
            out,
        );
        let stopped = stop.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = stopped.cancelled() => {}
                () = task => {}
            }
        });
        slot.current = Some(Speculation {
            call: call.id.clone(),
            seq,
            heard: words.to_string(),
            body,
            sent,
            provisional,
            times,
            fate: ("dropped", "-"),
            out: held,
            _stop: stop.drop_guard(),
        });
    }

    /// What makes a speculation's held clip: the desk's own voice, never a
    /// hosted one, and not the call's adapter, whose turn stopwatch
    /// (`TurnClock`) a clip made before the commit would stop for the wrong
    /// turn, but a fresh one in the same voice with no clock, as the
    /// acknowledgement bank makes its clips. Services injected for tests
    /// keep no clock and speak as they are.
    fn held_voice(&self, call: &Call) -> Option<HeldVoice> {
        let id = call.speech_services.tts.id();
        if id.provider_id != local::PROVIDER_ID {
            return None;
        }
        Some(match &self.injected {
            Some(_) => HeldVoice::Ready(call.speech_services.tts.clone()),
            None => HeldVoice::Desk(self.room.speech_root().to_path_buf(), id),
        })
    }

    /// What committed turn `seq` finds of its speculation: taken, so that
    /// on any way the turn goes but the local front's, dropping it stops it.
    pub(crate) fn speculated(&self, id: &str, seq: u32) -> Speculated {
        let Ok(Some(local)) = self.change(id, |call| Ok(call.local.clone())) else {
            return Speculated::None;
        };
        let mut slot = lock(&local.speculation);
        match slot.current.take_if(|current| current.seq == seq) {
            Some(spec) => Speculated::Held(Box::new(spec)),
            None if slot.cancelled == Some(seq) => Speculated::Cancelled,
            None => Speculated::None,
        }
    }

    /// Releases a hit's held reply to the turn: its units, in order, into
    /// `units` (the first with its clip, in `clip`, for the voice to send at
    /// once), its marks onto the turn's timing as they came, and its reply
    /// as written, tool calls and all, with its log.
    pub(super) async fn release(
        &self,
        id: &str,
        spec: &mut Speculation,
        units: &mpsc::Sender<String>,
        clip: &Mutex<Option<(String, Clip)>>,
        log: &mut TurnLog,
    ) -> Result<Written, String> {
        let times = &spec.times;
        let marked = || self.mark(id, |timing| timed(timing, *lock(times)));
        marked();
        while let Some(out) = spec.out.recv().await {
            marked();
            match out {
                Out::Unit(unit) => {
                    let _ = units.send(unit).await;
                }
                Out::Held(unit, made) => {
                    *lock(clip) = Some((unit.trim().to_string(), made));
                    let _ = units.send(unit).await;
                }
                Out::Done(written, held) => {
                    *log = held;
                    return written;
                }
            }
        }
        Err("The speculation stopped before its reply was over.".into())
    }
}

/// A speculation's marks on the turn that took it: they may come before the
/// commit, and say when they came.
fn timed(timing: &mut TurnTiming, times: Times) {
    if let Some(at) = times.first_token {
        timing.llm_spoken.get_or_insert(at);
    }
    if let Some(at) = times.first_unit {
        timing.first_unit.get_or_insert(at);
    }
    if let Some(at) = times.clip {
        timing.marks.mark_tts_ready(at);
    }
}

/// Decides what committed turn `seq`'s speculation is, given the request
/// the turn would send for the committed words (`messages`, the person's
/// words last) and the committed list: a hit only when the words are the
/// draft's and the request is the one already sent: `exact` when the words
/// are the draft's to the letter, `normalized` when only their case, spacing
/// or punctuation differ.
pub(super) fn is_hit(
    spec: &Speculation,
    heard: &str,
    messages: &[Value],
    request: impl Fn(&[Value]) -> Value,
) -> Result<&'static str, &'static str> {
    if !same_words(&spec.heard, heard) {
        return Err("words");
    }
    let mut as_sent = messages.to_vec();
    if let Some(last) = as_sent.last_mut() {
        *last = super::context::user(&super::scrub(&spec.heard));
    }
    if request(&as_sent) != spec.body {
        Err("context")
    } else if spec.heard == heard.trim() {
        Ok("exact")
    } else {
        Ok("normalized")
    }
}

/// Says what became of turn `seq`'s speculation, for the log when it goes
/// and on the turn's marks line.
pub(super) fn outcome(
    calls: &Calls,
    id: &str,
    spec: &mut Speculation,
    hit: Result<&'static str, &'static str>,
) {
    let (mark, outcome, why) = match hit {
        Ok(words) => (crate::marks::Spec::Hit, "hit", words),
        Err(why) => (crate::marks::Spec::Miss, "miss", why),
    };
    spec.fate = (outcome, why);
    calls.mark(id, |timing| {
        timing.marks.mark_spec(mark);
        if matches!(mark, crate::marks::Spec::Hit) {
            timing.dispatched.get_or_insert(spec.sent);
        }
    });
}

/// The voice a held clip is made in ([`Calls::held_voice`]).
enum HeldVoice {
    /// The desk's own voice `id`, made fresh from the models under `root`.
    Desk(std::path::PathBuf, SpeechId),
    Ready(Arc<dyn Speech>),
}

impl HeldVoice {
    async fn open(self) -> Option<Arc<dyn Speech>> {
        let (root, id) = match self {
            HeldVoice::Ready(voice) => return Some(voice),
            HeldVoice::Desk(root, id) => (root, id),
        };
        let name = id.voice.clone();
        let model = tokio::task::spawn_blocking(move || {
            local::installed(&root)
                .into_iter()
                .find(|model| model.engine == local::Engine::Phonon && model.id == id.model_id)
        })
        .await
        .ok()??;
        Some(Arc::new(local::LocalVoice::new(model, name.as_deref())))
    }
}

/// The speculation itself: one model reply, read as a turn reads it, its
/// first speakable unit synthesised in `voice` when given, all of it sent
/// to `out` and nowhere else.
async fn run(
    http: reqwest::Client,
    server: String,
    body: Value,
    voice: Option<HeldVoice>,
    times: Arc<Mutex<Times>>,
    sent: Instant,
    out: mpsc::UnboundedSender<Out>,
) {
    let (units, mut said) = mpsc::channel::<String>(64);
    let mut log = TurnLog::default();
    let mark = |mark: Mark| {
        let mut times = lock(&times);
        let now = Instant::now();
        match mark {
            Mark::FirstToken => times.first_token.get_or_insert(now),
            Mark::FirstUnit => times.first_unit.get_or_insert(now),
        };
    };
    let think = async {
        let units = units;
        let written = round(&http, &server, &body, &units, sent, &mut log, &mark).await;
        lock(&times).cost = log.costs.last().copied();
        written
    };
    let hold = async {
        // Opened while the model reads its prompt.
        let tts = match voice {
            Some(voice) => voice.open().await,
            None => None,
        };
        let mut first = true;
        while let Some(unit) = said.recv().await {
            let text = spoken::speech_text(unit.trim());
            if first
                && !text.is_empty()
                && let Some(tts) = &tts
            {
                first = false;
                if let Ok(clip) = tts.speak(&text).await
                    && playable(&clip, clip.bytes.len())
                {
                    lock(&times).clip.get_or_insert_with(Instant::now);
                    let _ = out.send(Out::Held(unit, clip));
                    continue;
                }
            }
            let _ = out.send(Out::Unit(unit));
        }
    };
    let (written, ()) = tokio::join!(think, hold);
    let _ = out.send(Out::Done(written, log));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_words_are_the_same_whatever_their_case_spacing_and_punctuation() {
        assert!(same_words("Check the runners.", "check the runners"));
        assert!(same_words(
            "Book the... Tuesday one?",
            "book the tuesday one"
        ));
        assert!(same_words("Don't ship it!", "dont ship it"));
        assert!(same_words("  Yes.  ", "Yes"));
        assert!(!same_words("Check the runners.", "Check the runner."));
        assert!(!same_words("Book the", "Book the Tuesday one."));
        assert!(!same_words("", "Yes."));
    }
}
