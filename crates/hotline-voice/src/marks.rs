//! A Turn by turn call's latency marks: one `[voice] marks` line per turn,
//! every mark in milliseconds after the person's last voiced frame, which is
//! when their wait began. The `[voice] turn` line beside it keeps its own
//! stage-to-stage deltas, so what already reads that line reads it as before.
//!
//! On a call the desk ends turns on ([`super::listen`]), the endpointer
//! stamps the last voiced frame from the audio itself (or the client's meter,
//! on a words call), and with it the provisional endpoint of the pause that
//! committed, the commit, and every pause of 200 ms or more in the turn with
//! the completeness rule's verdict on it (`from=voice`). On a call whose
//! client ends its own turns, the last voiced frame is the commit less the
//! pause the client says it waited (`silenceMs`); a client that reports none
//! (an older phone) leaves no clock zero, and its line is anchored at the
//! commit instead (`from=commit`). A turn the local front started early says
//! what became of that (`spec`), and its model and voice marks may then come
//! before the commit. Each mark is absent until something sets it.
//!
//! Whether the person spoke again within two seconds of the commit decides
//! whether commit can come sooner, and it is known only after this line is
//! written (at the first clip, which on a fast turn is just after commit).
//! So it has a line of its own, [`resumed_line`], which the endpointer
//! writes when speech resumes; the bench joins the two by `call` and `seq`.
//!
//! What the line cannot see: when the client played the first clip. No
//! client reports it yet, so `handed` (the first clip of the teammate's own
//! going out to the clients) is the last mark the desk has. A turn that ends
//! with nothing said (a local front that stays silent) writes its line when
//! it ends, without `handed`.

use super::TurnTiming;
use std::fmt::Write;
use std::time::{Duration, Instant};

/// What became of a turn's speculative start (`local_front::speculate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spec {
    /// The committed words were the ones speculated on, and its work was kept.
    Hit,
    /// The committed words differed, and the work started again.
    Miss,
    /// Speech resumed before commit, and the work was thrown away.
    Cancelled,
}

impl Spec {
    fn name(self) -> &'static str {
        match self {
            Spec::Hit => "hit",
            Spec::Miss => "miss",
            Spec::Cancelled => "cancelled",
        }
    }
}

/// One silence of 200 ms or more inside a turn: how long it lasted, and
/// whether the completeness rule called the words so far finished at the
/// moment it was judged (`None` when nothing judged it). The silence that
/// committed the turn is its last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pause {
    pub ms: u32,
    pub finished: Option<bool>,
}

/// The marks a turn gathers beyond the `[voice] turn` line's own.
#[derive(Clone, Debug, Default)]
pub(crate) struct Marks {
    /// The person's last voiced frame: the marks line's clock zero.
    voiced_until: Option<Instant>,
    /// When the endpointer first thought the turn might be over, in the
    /// pause that ended it.
    endpoint_prov: Option<Instant>,
    /// When the endpointer took the turn as over, when it did: a words
    /// turn is timed by the desk only once the client's final words come.
    commit: Option<Instant>,
    /// The first audio of the teammate's own out of the voice.
    tts_first: Option<Instant>,
    spec: Option<Spec>,
    pauses: Vec<Pause>,
}

impl Marks {
    /// Marks anchored where the client says the person stopped: `silence`
    /// before `commit`.
    pub(crate) fn reported(commit: Instant, silence: Option<u32>) -> Self {
        Self {
            voiced_until: silence
                .and_then(|ms| commit.checked_sub(Duration::from_millis(u64::from(ms)))),
            ..Self::default()
        }
    }

    /// The person's last voiced frame, as the desk heard it in the audio.
    pub(crate) fn voiced_until(&mut self, at: Instant) {
        self.voiced_until = Some(at);
    }

    pub(crate) fn mark_endpoint_prov(&mut self, at: Instant) {
        self.endpoint_prov.get_or_insert(at);
    }

    /// The endpointer took the turn as over at `at`.
    pub(crate) fn mark_commit(&mut self, at: Instant) {
        self.commit = Some(at);
    }

    pub(crate) fn note_pause(&mut self, pause: Pause) {
        self.pauses.push(pause);
    }

    pub(crate) fn mark_spec(&mut self, spec: Spec) {
        self.spec = Some(spec);
    }

    pub(crate) fn mark_tts_first(&mut self) {
        self.tts_first.get_or_insert_with(Instant::now);
    }

    /// The voice had the first audio ready at `at`: before the commit, for
    /// a clip a turn started early made and held.
    pub(crate) fn mark_tts_ready(&mut self, at: Instant) {
        self.tts_first.get_or_insert(at);
    }
}

/// Turn `seq` of call `call_id` was committed by `rule` (`finished`,
/// `unfinished`, ...) and the person's voice began again `after` its commit:
/// the cut-off the commit made, when it is short.
pub(crate) fn resumed_line(call_id: &str, seq: u32, after: Duration, rule: &str) -> String {
    format!(
        "[voice] resumed call={call_id} seq={seq} after_commit={}ms rule={rule}",
        after.as_millis()
    )
}

impl TurnTiming {
    /// The turn's marks line, as of `handed`, the moment its first clip of
    /// the teammate's own went out (`None` for a turn that said nothing).
    /// `commit` is when the desk took the turn as over; `first_token` is the
    /// model's first output of any kind, thought or reply; `ack` is the
    /// desk's acknowledgement going out.
    pub(crate) fn marks_line(&self, handed: Option<Instant>, call_id: &str, seq: u32) -> String {
        let (zero, from) = match self.marks.voiced_until {
            Some(at) => (at, "voice"),
            None => (self.started, "commit"),
        };
        let mut line = format!("[voice] marks call={call_id} seq={seq} from={from}");
        let mut mark = |name: &str, at: Option<Instant>| {
            if let Some(at) = at {
                let ms = at.saturating_duration_since(zero).as_millis();
                let _ = write!(line, " {name}={ms}ms");
            }
        };
        let first_token = match (self.llm_think, self.llm_spoken) {
            (Some(think), Some(spoken)) => Some(think.min(spoken)),
            (think, spoken) => think.or(spoken),
        };
        mark("endpoint_prov", self.marks.endpoint_prov);
        mark("commit", Some(self.marks.commit.unwrap_or(self.started)));
        mark("stt_final", self.stt_done);
        mark("first_token", first_token);
        mark("first_unit", self.first_unit);
        mark("tts_first", self.marks.tts_first);
        mark("handed", handed);
        mark("ack", self.ack);
        if let Some(spec) = self.marks.spec {
            let _ = write!(line, " spec={}", spec.name());
        }
        if !self.marks.pauses.is_empty() {
            let pauses: Vec<String> = self
                .marks
                .pauses
                .iter()
                .map(|pause| {
                    let verdict = match pause.finished {
                        Some(true) => "finished",
                        Some(false) => "unfinished",
                        None => "-",
                    };
                    format!("{}:{verdict}", pause.ms)
                })
                .collect();
            let _ = write!(line, " pauses={}", pauses.join(","));
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every mark runs from the last voiced frame, which is the commit less
    /// the client's pause; a mark nothing set is left off the line.
    #[test]
    fn marks_run_from_the_last_voiced_frame_the_client_reported() {
        let commit = Instant::now() + Duration::from_secs(5);
        let at = |ms: u64| commit + Duration::from_millis(ms);
        let mut timing = TurnTiming::start(commit, Some(1200));
        timing.stt_done = Some(at(90));
        timing.llm_spoken = Some(at(2_000));
        timing.llm_think = Some(at(1_500));
        timing.first_unit = Some(at(2_100));
        timing.marks.tts_first = Some(at(2_130));
        let line = timing.marks_line(Some(at(2_131)), "c1", 4);
        assert_eq!(
            line,
            "[voice] marks call=c1 seq=4 from=voice commit=1200ms stt_final=1290ms first_token=2700ms first_unit=3300ms tts_first=3330ms handed=3331ms"
        );
    }

    /// A client that reports no pause leaves no clock zero, and the line
    /// says its marks run from the commit.
    #[test]
    fn a_turn_with_no_reported_pause_is_timed_from_the_commit() {
        let commit = Instant::now();
        let timing = TurnTiming::start(commit, None);
        let line = timing.marks_line(Some(commit + Duration::from_millis(700)), "c1", 1);
        assert_eq!(
            line,
            "[voice] marks call=c1 seq=1 from=commit commit=0ms handed=700ms"
        );
    }

    /// What the endpointer and speculation will set lands on the line once
    /// they set it: the audio's own last voiced frame replaces the client's.
    #[test]
    fn the_endpointers_marks_take_the_line_over() {
        let commit = Instant::now() + Duration::from_secs(5);
        let at = |ms: u64| commit + Duration::from_millis(ms);
        let mut timing = TurnTiming::start(commit, Some(1200));
        let voiced = commit.checked_sub(Duration::from_millis(550)).unwrap();
        timing.marks.voiced_until(voiced);
        timing
            .marks
            .mark_endpoint_prov(voiced + Duration::from_millis(200));
        timing.marks.note_pause(Pause {
            ms: 420,
            finished: Some(false),
        });
        timing.marks.note_pause(Pause {
            ms: 550,
            finished: Some(true),
        });
        timing.marks.mark_spec(Spec::Hit);
        timing.ack = Some(at(10));
        let line = timing.marks_line(Some(at(60)), "c1", 2);
        assert_eq!(
            line,
            "[voice] marks call=c1 seq=2 from=voice endpoint_prov=200ms commit=550ms handed=610ms ack=560ms spec=hit pauses=420:unfinished,550:finished"
        );
        let named: Vec<&str> = [Spec::Hit, Spec::Miss, Spec::Cancelled]
            .into_iter()
            .map(Spec::name)
            .collect();
        assert_eq!(named, ["hit", "miss", "cancelled"]);
        assert_eq!(
            resumed_line("c1", 2, Duration::from_millis(730), "finished"),
            "[voice] resumed call=c1 seq=2 after_commit=730ms rule=finished"
        );
    }
}
