//! A turn heard a pause at a time, so hearing it costs the audio since the
//! last pause and not the whole turn.
//!
//! The desk's models are offline transducers: each decode reads its whole
//! clip again, about 35 to 65 ms per second of speech on Parakeet v3. The
//! endpointer asks for the words at every pause it marks (a provisional
//! mark, 200 ms of silence), and the turn's final words at its commit; heard
//! whole each time, a 12 s turn took 0.8 s at the pause and as long again at
//! the commit. Here each marked pause hears only the segment since the one
//! before it, from just before its first sound to just after its last, and
//! keeps that segment's words. The turn's words are the segments joined.
//!
//! - A segment is cut only where the endpointer marked a pause, at the last
//!   voiced moment it reported and a margin ([`Shape`]); never inside voice.
//! - A segment starts a lead-in before its first sound, found by level, so
//!   the start of a word is not clipped and the pause before it is not
//!   heard. A short segment is heard with digital silence around it, in
//!   place of the room's noise.
//! - At the commit, a turn with no voice since its last marked pause is its
//!   last draft, word for word: nothing is heard again. Voice after it (a
//!   turn cut at its longest) is heard as one more segment.
//! - A turn whose segments heard nothing, though there was voice in it, is
//!   heard whole once before it is given up as empty.
//!
//! Joining: the model punctuates and capitalises each segment as if it were
//! a whole utterance, so "Book the" before a pause comes back "Book the."
//! and "Tuesday one." after it. A full stop ending a segment that is not the
//! last is not taken as the end of a sentence: it is dropped, and the next
//! segment's first word lowered, unless it is a word that keeps its capital
//! (a name the model listens for, "I", a day or a month). A question or
//! exclamation mark is kept, and so is the capital after it.
//!
//! Everything is in samples at 16 kHz. Whether a later call is the same turn
//! is known by its audio: the turn so far always begins with the audio heard
//! before, so anything else starts afresh.

use crate::endpoint::UNFINISHED_MS;
use crate::speech::SpeechError;

const RATE: usize = 16_000;
const SAMPLES_PER_MS: usize = RATE / 1_000;
/// How a segment is cut from the turn and what surrounds it. Chosen on
/// the live decode bench (`live/bench.rs`, 153 clips, word error rate
/// against their scripts; whole turns heard at once score 4.86% on both
/// models): see [`SHAPE`] and [`ENGLISH_SHAPE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shape {
    /// Room audio kept before a segment's first sound, found by level: a
    /// soft start ("f", "s", "c") can sit under the level.
    pub(super) lead_in_ms: usize,
    /// Room audio kept after the last voiced moment, which the endpointer
    /// finds by level too. Silero lets the voice go about 100 ms after it,
    /// and a segment heard then has no more than that.
    pub(super) margin_ms: usize,
    /// Digital silence either side of a segment shorter than
    /// `pad_below_ms`, in place of the room's noise.
    pub(super) pad_ms: usize,
    pub(super) pad_below_ms: usize,
}

/// Parakeet v3, the desk's default: 2.98%. Trimmed to 100 ms either side
/// it clipped the first sound of words after a cut ("someone comes als"),
/// 3.2% on turns over 8 s against 1.8% heard whole; at 250 and 150 those
/// match. Silence around a short segment took one-word answers in room
/// noise from 39 to 42 of 51 right (8 to 14 of 16 on the noisy ones alone).
pub(super) const SHAPE: Shape = Shape {
    lead_in_ms: 250,
    margin_ms: 150,
    pad_ms: 200,
    pad_below_ms: 1_500,
};

/// Parakeet English (110M), which heard worse with silence added (7.40%
/// with v3's shape) and best trimmed close with none: 5.44% against 4.86%
/// heard whole. Starting each segment where the last one ended, the pause
/// and all, was worse still (6.02%).
pub(super) const ENGLISH_SHAPE: Shape = Shape {
    lead_in_ms: 100,
    margin_ms: 100,
    pad_ms: 0,
    pad_below_ms: 0,
};

impl Shape {
    /// The shape for the model `id`: the English-only Parakeet has its own.
    pub(super) fn for_model(id: &str) -> Shape {
        if id.ends_with("-en") {
            ENGLISH_SHAPE
        } else {
            SHAPE
        }
    }
}

impl Default for Shape {
    fn default() -> Self {
        SHAPE
    }
}

/// The grain the level is read at.
const SLICE: usize = 160;
/// About -48 dBFS: under this a slice is never voice (as `vad.rs`).
const MIN_VOICE_LEVEL: f32 = 0.004;
/// A slice is voice when it is this far over the turn's quiet (as `vad.rs`).
const FLOOR_MARGIN: f32 = 3.2;
/// The quiet of a turn: this share of its slices is quieter.
const FLOOR_PERCENTILE: f32 = 0.05;
/// Unbroken voice that makes a tail worth hearing; shorter is a click or a
/// breath, as the endpointer's own resume takes two 32 ms frames.
const TAIL_VOICE_MS: usize = 70;
/// Shorter than a tenth of a second, the engine throws rather than answer.
const SHORTEST: usize = RATE / 10;

/// Hears one stretch of audio, listening for the names or not: the model,
/// or a stand-in in a test.
pub(super) type Hear<'a> = dyn FnMut(&[f32], bool) -> Result<String, SpeechError> + 'a;

/// Voice shorter than this is a short answer, which on a call to a
/// teammate is heard without the names: "Ship it" came back "Shield." with
/// a teammate of that name listened for.
const SHORT_ANSWER_MS: usize = 1_000;

/// One segment of a turn and its words.
#[derive(Debug)]
struct Segment {
    text: String,
}

/// A segment heard when Silero let the voice go, before the endpointer
/// marked the pause: kept if the mark comes for the same voice, dropped if
/// the voice comes back first.
#[derive(Debug)]
struct Ahead {
    voiced_ms: u64,
    from: usize,
    end: usize,
    text: String,
}

/// What one decode was, for the line logged about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Decoded {
    /// Samples the model heard this time, across every decode it ran.
    pub(super) samples: usize,
    pub(super) decodes: usize,
}

/// A turn as heard so far, kept between its pauses.
#[derive(Debug, Default)]
pub(super) struct Turn {
    /// The turn's audio as last given, PCM16: a later call is the same turn
    /// only if its audio starts with this.
    pcm: Vec<u8>,
    segments: Vec<Segment>,
    /// The sample every segment so far ends by: after it is unheard.
    covered: usize,
    ahead: Option<Ahead>,
    pub(super) shape: Shape,
    /// Words the model listens for, lowered: they keep their capital after
    /// a cut.
    names: Vec<String>,
    /// What the last call decoded.
    pub(super) last: Decoded,
    /// Whether a name said alone is a turn on this call: on the desk's,
    /// where a teammate is called by name, it is; on a teammate's own, a
    /// short answer is likelier, and is heard without the names.
    pub(super) names_alone: bool,
}

impl Turn {
    pub(super) fn listening_for(names: &[String], shape: Shape) -> Turn {
        Turn {
            shape,
            names: names
                .iter()
                .flat_map(|name| name.split_whitespace())
                .map(str::to_lowercase)
                .collect(),
            ..Turn::default()
        }
    }

    /// Takes `pcm` as this turn so far, or as a new turn if it does not
    /// continue this one. `None` when it is an earlier moment of this turn,
    /// already heard past.
    fn take(&mut self, pcm: &[u8]) -> Option<Vec<f32>> {
        self.last = Decoded::default();
        if pcm.len() < self.pcm.len() {
            if self.pcm.starts_with(pcm) {
                return None;
            }
            self.restart();
        } else if !pcm.starts_with(&self.pcm) {
            self.restart();
        }
        self.pcm.clear();
        self.pcm.extend_from_slice(pcm);
        Some(to_samples(pcm))
    }

    fn restart(&mut self) {
        self.pcm.clear();
        self.segments.clear();
        self.covered = 0;
        self.ahead = None;
    }

    /// In a pause whose voice was last heard `voiced_ms` into the turn:
    /// hears the segment since the last pause. Kept when the endpointer
    /// has `marked` the pause; otherwise held ahead of the mark. The turn's
    /// words so far, as if the pause holds.
    pub(super) fn pause(
        &mut self,
        pcm: &[u8],
        voiced_ms: u64,
        marked: bool,
        hear: &mut Hear<'_>,
    ) -> Result<String, SpeechError> {
        let Some(samples) = self.take(pcm) else {
            return Ok(self.text());
        };
        let voiced = usize::try_from(voiced_ms)
            .unwrap_or(usize::MAX)
            .saturating_mul(SAMPLES_PER_MS);
        let end = voiced
            .saturating_add(self.shape.margin_ms * SAMPLES_PER_MS)
            .min(samples.len());
        let ahead = self
            .ahead
            .take()
            .filter(|ahead| ahead.voiced_ms == voiced_ms && ahead.from == self.covered);
        if marked {
            if let Some(ahead) = ahead {
                self.keep(ahead.text);
                self.covered = ahead.end;
            } else if end > self.covered {
                let text = self.segment(&samples, end, hear)?;
                self.keep(text);
                self.covered = end;
            }
            return Ok(self.text());
        }
        let ahead = match ahead {
            Some(ahead) => ahead,
            None if end > self.covered => Ahead {
                voiced_ms,
                from: self.covered,
                end,
                text: self.segment(&samples, end, hear)?,
            },
            None => return Ok(self.text()),
        };
        let words = self.with(&ahead.text);
        self.ahead = Some(ahead);
        Ok(words)
    }

    /// Hears the turn from the last pause to `end`: from the lead-in
    /// before its first sound, found by level. The endpointer heard voice
    /// here, so where the level finds none the whole stretch is heard.
    fn segment(
        &mut self,
        samples: &[f32],
        end: usize,
        hear: &mut Hear<'_>,
    ) -> Result<String, SpeechError> {
        let onset = first_voice(samples, self.covered, end, threshold(samples));
        let start = onset.map_or(self.covered, |onset| self.lead_in(onset));
        let names = self.names_for(voice_span(samples, start, end));
        self.hear_padded(&samples[start..end], names, hear)
    }

    /// The words so far and then `more`.
    fn with(&self, more: &str) -> String {
        join(
            self.segments
                .iter()
                .map(|segment| segment.text.as_str())
                .chain([more]),
            &self.names,
        )
    }

    /// The words so far with no pause marked, the voice perhaps still on:
    /// what follows the last pause is heard, and not kept. Before any
    /// pause, the turn is heard whole, as it is given.
    pub(super) fn so_far(
        &mut self,
        pcm: &[u8],
        hear: &mut Hear<'_>,
    ) -> Result<String, SpeechError> {
        let Some(samples) = self.take(pcm) else {
            return Ok(self.text());
        };
        if self.covered == 0 {
            return self.hear_whole(&samples, hear);
        }
        match self.tail(&samples) {
            Some((start, end, names)) => {
                let tail = self.hear_padded(&samples[start..end], names, hear)?;
                Ok(self.with(&tail))
            }
            None => Ok(self.text()),
        }
    }

    /// The turn is over and `pcm` is all of it. With no voice since the
    /// last marked pause, the words are that pause's, unheard again. A
    /// segment heard ahead with no voice after it is the last pause's too:
    /// a commit comes only after the provisional mark, which may not have
    /// had its draft yet. A turn no pause was heard in is heard whole, as
    /// one clip, as it always was. Audio after the last segment longer than
    /// the longest pause that commits (`endpoint::UNFINISHED_MS`) cannot all
    /// be the commit's silence, so it is heard as it is, whatever the level
    /// finds in it: in a loud room the level can miss the voice.
    pub(super) fn end(&mut self, pcm: &[u8], hear: &mut Hear<'_>) -> Result<String, SpeechError> {
        let heard_before = (self.covered > 0 || self.ahead.is_some()) && pcm.starts_with(&self.pcm);
        let Some(samples) = self.take(pcm).filter(|_| heard_before) else {
            self.restart();
            return self.hear_whole(&to_samples(pcm), hear);
        };
        if let Some(ahead) = self.ahead.take()
            && ahead.from == self.covered
            && first_voice(&samples, ahead.end, samples.len(), threshold(&samples)).is_none()
        {
            self.keep(ahead.text);
            self.covered = ahead.end;
        }
        let longest_silence = (UNFINISHED_MS as usize + self.shape.margin_ms) * SAMPLES_PER_MS;
        if let Some((start, end, names)) = self.tail(&samples) {
            let text = self.hear_padded(&samples[start..end], names, hear)?;
            self.keep(text);
            self.covered = end;
        } else if samples.len().saturating_sub(self.covered) > longest_silence {
            let rest = samples[self.covered..].to_vec();
            let text = self.hear_whole(&rest, hear)?;
            self.keep(text);
            self.covered = samples.len();
        }
        let text = self.text();
        if text.is_empty() && first_voice(&samples, 0, samples.len(), threshold(&samples)).is_some()
        {
            // Every segment heard nothing, yet there was voice: a one-word
            // answer can be too short for the model alone.
            return self.hear_whole(&samples, hear);
        }
        Ok(text)
    }

    /// The voice after the last pause, if there is any worth hearing: from
    /// its lead-in to the last voiced slice and the margin.
    fn tail(&self, samples: &[f32]) -> Option<(usize, usize, bool)> {
        let floor = threshold(samples);
        let from = self.covered.min(samples.len());
        let onset = first_voice(samples, from, samples.len(), floor)?;
        let last = last_voice(samples, onset, samples.len(), floor)?;
        let end = last
            .saturating_add(self.shape.margin_ms * SAMPLES_PER_MS)
            .min(samples.len());
        let start = self.lead_in(onset);
        Some((start, end, self.names_for(voice_span(samples, start, end))))
    }

    /// Whether to listen for the names in `voice` samples of voice.
    fn names_for(&self, voice: usize) -> bool {
        self.names_alone || voice >= SHORT_ANSWER_MS * SAMPLES_PER_MS
    }

    /// Whether to listen for the names across the whole of `samples`.
    fn names_in(&self, samples: &[f32]) -> bool {
        self.names_for(voice_span(samples, 0, samples.len()))
    }

    fn lead_in(&self, onset: usize) -> usize {
        onset
            .saturating_sub(self.shape.lead_in_ms.saturating_mul(SAMPLES_PER_MS))
            .max(self.covered)
    }

    /// Hears a segment, with digital silence either side if it is short.
    fn hear_padded(
        &mut self,
        samples: &[f32],
        names: bool,
        hear: &mut Hear<'_>,
    ) -> Result<String, SpeechError> {
        let pad = self.shape.pad_ms * SAMPLES_PER_MS;
        if pad == 0 || samples.len() >= self.shape.pad_below_ms.saturating_mul(SAMPLES_PER_MS) {
            return self.hear(samples, names, hear);
        }
        let mut padded = Vec::with_capacity(samples.len() + 2 * pad);
        padded.resize(pad, 0.0);
        padded.extend_from_slice(samples);
        padded.resize(padded.len() + pad, 0.0);
        self.hear(&padded, names, hear)
    }

    /// Hears a whole stretch as it is, listening for the names unless it is
    /// a short answer on a teammate's call.
    fn hear_whole(&mut self, samples: &[f32], hear: &mut Hear<'_>) -> Result<String, SpeechError> {
        let names = self.names_in(samples);
        self.hear(samples, names, hear)
    }

    fn hear(
        &mut self,
        samples: &[f32],
        names: bool,
        hear: &mut Hear<'_>,
    ) -> Result<String, SpeechError> {
        if samples.len() < SHORTEST {
            return Ok(String::new());
        }
        self.last.samples += samples.len();
        self.last.decodes += 1;
        Ok(hear(samples, names)?.trim().to_string())
    }

    fn keep(&mut self, text: String) {
        if !text.is_empty() {
            self.segments.push(Segment { text });
        }
    }

    /// The turn's words, its segments joined as one utterance.
    pub(super) fn text(&self) -> String {
        join(
            self.segments.iter().map(|segment| segment.text.as_str()),
            &self.names,
        )
    }
}

fn to_samples(pcm: &[u8]) -> Vec<f32> {
    pcm.as_chunks::<2>()
        .0
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32_768.0)
        .collect()
}

/// One slice's level, root mean square.
fn level(slice: &[f32]) -> f32 {
    (slice.iter().map(|s| s * s).sum::<f32>() / slice.len().max(1) as f32).sqrt()
}

/// The level a slice of this turn must reach to be voice: well over the
/// turn's quiet, and never under [`MIN_VOICE_LEVEL`].
fn threshold(samples: &[f32]) -> f32 {
    let mut levels: Vec<f32> = samples.chunks(SLICE).map(level).collect();
    if levels.is_empty() {
        return MIN_VOICE_LEVEL;
    }
    levels.sort_by(f32::total_cmp);
    let quiet = levels[((levels.len() - 1) as f32 * FLOOR_PERCENTILE) as usize];
    (quiet * FLOOR_MARGIN).max(MIN_VOICE_LEVEL)
}

/// Where the first run of [`TAIL_VOICE_MS`] of voice in `from..to` begins.
fn first_voice(samples: &[f32], from: usize, to: usize, threshold: f32) -> Option<usize> {
    let need = TAIL_VOICE_MS.div_ceil(SLICE / SAMPLES_PER_MS);
    let mut run = 0;
    let mut at = from;
    while at + SLICE <= to.min(samples.len()) {
        if level(&samples[at..at + SLICE]) >= threshold {
            run += 1;
            if run == need {
                return Some(at + SLICE - need * SLICE);
            }
        } else {
            run = 0;
        }
        at += SLICE;
    }
    None
}

/// How long the voice in `from..to` lasts, first loud slice to last: loud
/// is within 20 dB of the loudest, so a room's noise, which the turn's
/// quiet can put over the voice level, does not lengthen it.
fn voice_span(samples: &[f32], from: usize, to: usize) -> usize {
    let to = to.min(samples.len());
    let levels: Vec<(usize, f32)> = (from..to)
        .step_by(SLICE)
        .filter(|at| at + SLICE <= to)
        .map(|at| (at, level(&samples[at..at + SLICE])))
        .collect();
    let peak = levels.iter().map(|(_, level)| *level).fold(0.0, f32::max);
    let loud = (peak / 10.0).max(MIN_VOICE_LEVEL);
    let mut voiced = levels.iter().filter(|(_, level)| *level >= loud);
    match (voiced.next(), voiced.next_back()) {
        (Some((first, _)), Some((last, _))) => last + SLICE - first,
        (Some(_), None) => SLICE,
        _ => 0,
    }
}

/// Where the last voiced slice in `from..to` ends.
fn last_voice(samples: &[f32], from: usize, to: usize, threshold: f32) -> Option<usize> {
    let to = to.min(samples.len());
    let mut at = from;
    let mut last = None;
    while at + SLICE <= to {
        if level(&samples[at..at + SLICE]) >= threshold {
            last = Some(at + SLICE);
        }
        at += SLICE;
    }
    last
}

/// Words that keep their capital wherever they fall.
const CAPITALISED: &[&str] = &[
    "i",
    "i'm",
    "i'll",
    "i've",
    "i'd",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Segments' words as one utterance: see the module's doc.
fn join<'a>(segments: impl IntoIterator<Item = &'a str>, names: &[String]) -> String {
    let mut joined = String::new();
    // The last segment joined after another, if any.
    let mut last = None;
    for segment in segments {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        if joined.is_empty() {
            joined.push_str(segment);
            continue;
        }
        let ends_sentence = joined.ends_with(['?', '!']);
        if joined.ends_with('.') && !joined.ends_with("..") {
            joined.pop();
        }
        joined.push(' ');
        if ends_sentence {
            joined.push_str(segment);
        } else {
            joined.push_str(&lowered(segment, names));
        }
        last = Some(segment);
    }
    // The model closes a clip of a word or two with a full stop almost
    // every time; after a pause that is a word heard alone, not the end of
    // a sentence, and the rule judges the joined text by its end.
    if last.is_some_and(|last| last.split_whitespace().count() <= 2)
        && joined.ends_with('.')
        && !joined.ends_with("..")
    {
        joined.pop();
    }
    joined
}

/// `segment` with its first word lowered, unless that word keeps its
/// capital: a name listened for, a word in [`CAPITALISED`], or one with a
/// capital past its first letter ("API", "McKay").
fn lowered(segment: &str, names: &[String]) -> String {
    let first = segment.split_whitespace().next().unwrap_or_default();
    let bare: String = first
        .trim_matches(|c: char| !(c.is_alphanumeric() || c == '\''))
        .replace('’', "'");
    let lower = bare.to_lowercase();
    let keeps = names.contains(&lower)
        || CAPITALISED.contains(&lower.as_str())
        || bare.chars().skip(1).any(char::is_uppercase);
    let mut chars = segment.chars();
    match chars.next() {
        Some(initial) if !keeps && initial.is_uppercase() => {
            initial.to_lowercase().chain(chars).collect()
        }
        _ => segment.to_string(),
    }
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
