//! Short acknowledgements for the local front. Warm them off the call's
//! speech path; choosing one must not wait for disk, synthesis or a model.
//! The cache is not integrity-checked; trust it only as far as the model files beside it.

use crate::speech::{Clip, SpeechError, SpeechId, local, wav};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Question,
    Request,
    Statement,
}

use Kind::{Question, Request, Statement};

/// Only listener noises are allowed before commit. Cover can also use
/// lines that would claim the turn if said early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AckKind {
    Early,
    Cover,
}

use AckKind::{Cover, Early};

const LINES: [(Kind, AckKind, &str); 30] = [
    (Question, Early, "Hmm."),
    (Question, Cover, "Let's see."),
    (Question, Cover, "Let me think."),
    (Question, Cover, "One sec."),
    (Question, Cover, "Just a sec."),
    (Question, Cover, "One moment."),
    (Question, Early, "Mm."),
    (Question, Cover, "Hang on."),
    (Question, Cover, "Just a moment."),
    (Question, Cover, "Hmm, let's see."),
    (Request, Early, "Okay."),
    (Request, Cover, "Sure."),
    (Request, Cover, "Got it."),
    (Request, Cover, "All right."),
    (Request, Cover, "Mm, okay."),
    (Request, Early, "Right."),
    (Request, Cover, "Okay, got it."),
    (Request, Cover, "Sure, one sec."),
    (Request, Cover, "Okay, one sec."),
    (Request, Cover, "All right then."),
    (Statement, Early, "Yeah."),
    (Statement, Cover, "I see."),
    (Statement, Early, "Uh-huh."),
    (Statement, Early, "Mm-hm."),
    (Statement, Cover, "Ah, okay."),
    (Statement, Cover, "Ah, I see."),
    (Statement, Cover, "I hear you."),
    (Statement, Cover, "Oh, right."),
    (Statement, Cover, "I follow."),
    (Statement, Cover, "Understood."),
];

/// Bump when the ordered lines, takes, Phonon model or stored audio changes.
const BANK_VERSION: u32 = 2;
const TAKES: usize = 2;
const CLIPS: usize = LINES.len() * TAKES;
const RATE: u32 = 24_000;
const MAX_WAV_BYTES: usize = 4 * 24_000 * 2 + 44;
const MAX_BANK_BYTES: usize = CLIPS * (4 + MAX_WAV_BYTES);
const REPEAT_WINDOW: u64 = 5;
const EARLY_MAX: Duration = Duration::from_millis(350);

fn seeds_for(earliest: AckKind) -> [u64; TAKES] {
    match earliest {
        // This pair preserved the most Early lines across the six voices in a seed sweep.
        Early => [0, 10],
        Cover => [42, 137],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ack {
    /// What to put in the call record if this take played on a committed turn.
    pub(crate) words: &'static str,
    pub(crate) audio: Arc<Clip>,
    pub(crate) duration: Duration,
    line: usize,
    take: usize,
}

impl Ack {
    fn new(line: usize, take: usize, audio: Clip) -> Option<Self> {
        let samples = ack_pcm(&audio.bytes)?.len() as u64 / 2;
        Some(Self {
            words: LINES[line].2,
            audio: Arc::new(audio),
            duration: Duration::from_micros(samples * 1_000_000 / u64::from(RATE)),
            line,
            take,
        })
    }
}

pub(crate) struct AckHistory {
    /// Index of the caller's current utterance. The first one is zero.
    turn: u64,
    last_heard: [Option<u64>; LINES.len()],
    next_take: [usize; LINES.len()],
    rotation: usize,
}

impl Default for AckHistory {
    fn default() -> Self {
        static NEXT_CALL: AtomicUsize = AtomicUsize::new(0);
        Self::seeded(NEXT_CALL.fetch_add(1, Ordering::Relaxed))
    }
}

impl AckHistory {
    pub(crate) fn seeded(seed: usize) -> Self {
        Self {
            turn: 0,
            last_heard: [None; LINES.len()],
            next_take: [seed % TAKES; LINES.len()],
            rotation: seed / TAKES,
        }
    }

    /// Mark an Early clip as soon as it begins to play. A renewed endpoint
    /// of the same utterance must not get another ack, even if the clip was cut.
    pub(crate) fn heard(&mut self, ack: &Ack) {
        self.last_heard[ack.line] = Some(self.turn);
        self.next_take[ack.line] = (ack.take + 1) % TAKES;
    }

    /// Once per committed caller turn (including ones with no ack). Pass a
    /// clip that played but was not already marked heard. Abandoning a
    /// provisional endpoint does not advance the turn.
    pub(crate) fn record(&mut self, played: Option<Ack>) {
        if let Some(ack) = &played {
            self.heard(ack);
        }
        self.turn += 1;
    }
}

pub(crate) struct AckBank {
    takes: Vec<Ack>,
}

/// Make the selected Phonon voice's bank off-call, at voice pick or model
/// install. The render shares the live speech engine; never run it as part
/// of call startup or while a call needs that engine. Other voices do nothing.
/// Cancellation stops an incomplete render, which never publishes a cache.
pub async fn prepare_ack_bank(root: &Path, id: &SpeechId) -> Result<(), SpeechError> {
    let Some((model, name)) = installed_voice(root, id).await? else {
        return Ok(());
    };
    let path = cache_path(root, &model, name, BANK_VERSION);
    // The bank must not consume a live adapter's TurnClock or use its fallback.
    let voice = local::LocalVoice::new(model, Some(name));
    AckBank::render_missing(path, |words, seed| voice.speak_seeded(words, seed)).await
}

impl AckBank {
    /// At local call start, read the cache for the final selected output voice
    /// beside `stay_ready`. A miss leaves the call silent until real words.
    pub(crate) async fn warm(root: &Path, id: &SpeechId) -> Result<Option<Self>, SpeechError> {
        let Some((model, name)) = installed_voice(root, id).await? else {
            return Ok(None);
        };
        Self::load(cache_path(root, &model, name, BANK_VERSION)).await
    }

    /// Safe at a provisional endpoint: this does not play, record or advance
    /// the rotation. After Early starts, mark it heard before choosing again.
    /// Use Cover only at commit if the first reply clip is not ready.
    pub(crate) fn choose(
        &self,
        when: AckKind,
        transcript: &str,
        answering: bool,
        history: &AckHistory,
    ) -> Option<Ack> {
        // No consecutive acks caps the count at half, rounded up. An Early
        // clip on this utterance also rules out a second Early or Cover.
        if answering
            || transcript_words(transcript).nth(3).is_none()
            || history
                .last_heard
                .iter()
                .flatten()
                .any(|&last| history.turn - last <= 1)
        {
            return None;
        }
        let kind = classify(transcript)?;
        let candidates = LINES
            .iter()
            .enumerate()
            .filter_map(|(line, (shape, earliest, _))| {
                let last = history.last_heard[line];
                if *shape != kind
                    || (when == Early && *earliest == Cover)
                    || last.is_some_and(|last| history.turn - last <= REPEAT_WINDOW)
                {
                    return None;
                }
                let takes = &self.takes[line * TAKES..][..TAKES];
                takes
                    .iter()
                    .cycle()
                    .skip(history.next_take[line])
                    .take(TAKES)
                    .find(|ack| when == Cover || ack.duration <= EARLY_MAX)
            });
        let oldest = candidates
            .clone()
            .map(|ack| history.last_heard[ack.line])
            .min()?;
        let mut tied = candidates.filter(|ack| history.last_heard[ack.line] == oldest);
        // Rotate inside the eligible group, not the full table: most offsets
        // in the full table would still start at its first eligible line.
        let offset = history.rotation % tied.clone().count();
        tied.nth(offset).cloned()
    }

    async fn load(path: PathBuf) -> Result<Option<Self>, SpeechError> {
        tokio::task::spawn_blocking(move || Self::read(&path))
            .await
            .map_err(warm_stopped)
    }

    async fn render_missing<F>(
        path: PathBuf,
        mut render: impl FnMut(&'static str, u64) -> F + Send,
    ) -> Result<(), SpeechError>
    where
        F: Future<Output = Result<Clip, SpeechError>> + Send,
    {
        if Self::load(path.clone()).await?.is_some() {
            return Ok(());
        }
        let mut takes = Vec::with_capacity(CLIPS);
        for (line, (_, earliest, words)) in LINES.into_iter().enumerate() {
            for (take, seed) in seeds_for(earliest).into_iter().enumerate() {
                let clip = render(words, seed).await?;
                let ack = trim_padding(clip)
                    .and_then(|clip| Ack::new(line, take, clip))
                    .ok_or_else(|| SpeechError::Malformed {
                        provider_id: local::PROVIDER_ID.into(),
                    })?;
                takes.push(ack);
            }
        }
        let bank = Self { takes };
        tokio::task::spawn_blocking(move || bank.write(&path))
            .await
            .map_err(warm_stopped)?
            .map_err(|error| {
                SpeechError::Engine(format!("Could not cache acknowledgement clips: {error}"))
            })
    }

    /// One length-prefixed WAV per take, in bank order. A missing or damaged
    /// cache is a miss, not a reason to mute the voice or play partial audio.
    fn read(path: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        File::open(path)
            .ok()?
            .take(MAX_BANK_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        let mut rest = bytes.as_slice();
        let mut takes = Vec::with_capacity(CLIPS);
        for index in 0..CLIPS {
            let (length, body) = rest.split_at_checked(4)?;
            let length = u32::from_le_bytes(length.try_into().ok()?) as usize;
            let (clip, after) = body.split_at_checked(length)?;
            if length > MAX_WAV_BYTES {
                return None;
            }
            takes.push(Ack::new(
                index / TAKES,
                index % TAKES,
                Clip {
                    mime: "audio/wav".into(),
                    bytes: clip.to_vec(),
                },
            )?);
            rest = after;
        }
        rest.is_empty().then_some(Self { takes })
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        let dir = path.parent().expect("the cache file is inside a directory");
        std::fs::create_dir_all(dir)?;
        let mut staged = tempfile::NamedTempFile::new_in(dir)?;
        for ack in &self.takes {
            let bytes = &ack.audio.bytes;
            let length = u32::try_from(bytes.len()).expect("acks are short WAVs");
            staged.write_all(&length.to_le_bytes())?;
            staged.write_all(bytes)?;
        }
        staged.persist(path)?;
        Ok(())
    }
}

fn warm_stopped(_: tokio::task::JoinError) -> SpeechError {
    SpeechError::Engine("The desk could not ready its acknowledgement clips.".into())
}

async fn installed_voice<'a>(
    root: &Path,
    id: &'a SpeechId,
) -> Result<Option<(local::Installed, &'a str)>, SpeechError> {
    let Some(name) = id.voice.as_deref().filter(|name| {
        id.provider_id == local::PROVIDER_ID
            && local::VOICES.iter().any(|voice| voice.name == *name)
    }) else {
        return Ok(None);
    };
    let root = root.to_path_buf();
    let model_id = id.model_id.clone();
    let model = tokio::task::spawn_blocking(move || {
        local::installed(&root)
            .into_iter()
            .find(|model| model.engine == local::Engine::Phonon && model.id == model_id)
    })
    .await
    .map_err(warm_stopped)?;
    Ok(model.map(|model| (model, name)))
}

fn cache_path(root: &Path, model: &local::Installed, voice: &str, version: u32) -> PathBuf {
    let mut hash = Sha256::new();
    hash.update(model.id.as_bytes());
    hash.update([0]);
    hash.update(voice.as_bytes());
    for (file, sha256) in model.recorded_file_hashes() {
        hash.update([0]);
        hash.update(file.as_bytes());
        hash.update([0]);
        hash.update(sha256.as_bytes());
    }
    root.join("cache")
        .join("voice-acks")
        .join(format!("v{version}-{}.bin", hex::encode(hash.finalize())))
}

fn ack_pcm(wav: &[u8]) -> Option<&[u8]> {
    let (rate, pcm) = wav::mono_pcm16(wav)?;
    let riff_length = u32::from_le_bytes(wav.get(4..8)?.try_into().ok()?) as usize;
    let pcm_length = u32::from_le_bytes(wav.get(40..44)?.try_into().ok()?) as usize;
    (rate == RATE
        && !pcm.is_empty()
        && wav.len() <= MAX_WAV_BYTES
        && riff_length == wav.len() - 8
        && pcm.len() + 44 == wav.len()
        && pcm.len() == pcm_length)
        .then_some(pcm)
}

// Phonon pads both ends; keep margins for quiet consonants, not the whole pause.
fn trim_padding(clip: Clip) -> Option<Clip> {
    if clip.mime != "audio/wav" {
        return None;
    }
    const FRAME: usize = RATE as usize / 100;
    const AUDIBLE: u16 = 256;
    let pcm = ack_pcm(&clip.bytes)?;
    let (samples, _) = pcm.as_chunks::<2>();
    // A lone sample can cross the threshold before the voice actually starts.
    let start = samples
        .as_chunks::<FRAME>()
        .0
        .iter()
        .position(|frame| {
            let energy: i64 = frame
                .iter()
                .map(|&sample| i64::from(i16::from_le_bytes(sample)).pow(2))
                .sum();
            energy >= i64::from(AUDIBLE).pow(2) * FRAME as i64
        })
        .map_or(0, |frame| frame.saturating_sub(2) * FRAME * 2);
    let end = samples
        .iter()
        .rposition(|&sample| i16::from_le_bytes(sample).unsigned_abs() >= AUDIBLE)
        .map_or(pcm.len(), |last| {
            ((last + 1 + 8 * FRAME) * 2).min(pcm.len())
        });
    if start == 0 && end == pcm.len() {
        return Some(clip);
    }
    Some(Clip {
        mime: clip.mime,
        bytes: wav::pcm16_wav(&pcm[start..end], RATE),
    })
}

/// Shortcut: English transcript openers, not sentence analysis. Revisit with
/// a call deck if unpunctuated requests or greetings are often misclassified.
fn classify(text: &str) -> Option<Kind> {
    let text = text.trim().to_ascii_lowercase();
    let words: Vec<_> = transcript_words(&text).collect();
    let words = match without_filler(&words) {
        ["hi" | "hey", rest @ ..] if rest.len() >= 4 => without_filler(rest),
        words => words,
    };
    match words {
        ["hi" | "hey" | "hello" | "hiya" | "howdy", ..]
        | ["good", "morning" | "afternoon" | "evening", ..]
        | ["how", "are", "you", "doing", ..]
        | ["how", "have", "you", "been", ..]
        | ["nice" | "good", "to", "meet" | "see", "you", ..] => None,
        [
            "please" | "tell" | "show" | "give" | "find" | "check" | "look" | "read" | "send"
            | "write" | "make",
            ..,
        ]
        | ["can" | "could" | "would" | "will", "you", ..]
        | ["i", "need" | "want", "you", "to", ..]
        | ["i'd" | "i’d", "like", "you", "to", ..] => Some(Request),
        [
            "what" | "when" | "where" | "who" | "why" | "how" | "which" | "whose" | "what's"
            | "what’s" | "where's" | "where’s" | "how's" | "how’s" | "does" | "do" | "did" | "is"
            | "are" | "was" | "were" | "has" | "have" | "can" | "could" | "would" | "will"
            | "should",
            ..,
        ] => Some(Question),
        _ if text
            .trim_end_matches(['"', '\'', '”', '’', ')', ']', '}'])
            .ends_with('?') =>
        {
            Some(Question)
        }
        _ => Some(Statement),
    }
}

fn transcript_words(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
}

fn without_filler<'a>(words: &'a [&str]) -> &'a [&'a str] {
    match words {
        ["so" | "okay" | "well" | "and", rest @ ..] => rest,
        _ => words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    const ASK: &str = "What changed in the last build?";
    const REQUEST: &str = "Could you read the build log?";
    const TELL: &str = "The build passed after lunch.";

    fn fake_clip(words: &str, seed: u64) -> Clip {
        let line = LINES
            .iter()
            .position(|(_, _, line)| *line == words)
            .unwrap();
        let level = i16::try_from(line as u64 * 1_000 + seed).unwrap();
        Clip {
            mime: "audio/wav".into(),
            bytes: wav::pcm16_wav(&level.to_le_bytes(), RATE),
        }
    }

    fn fake_bank() -> AckBank {
        let takes = LINES
            .iter()
            .enumerate()
            .flat_map(|(line, (_, earliest, words))| {
                seeds_for(*earliest)
                    .into_iter()
                    .enumerate()
                    .map(move |(take, seed)| Ack::new(line, take, fake_clip(words, seed)).unwrap())
            })
            .collect();
        AckBank { takes }
    }

    #[test]
    fn a_greeting_gets_no_ack() {
        let bank = fake_bank();
        let history = AckHistory::seeded(0);
        for greeting in [
            "Hello, it's good to hear you.",
            "GOOD MORNING, nice to see you.",
            "How have you been?",
            "Nice to meet you, Fritz.",
            "Hey, how are you?",
            "Hi, nice to meet you.",
        ] {
            assert_eq!(
                bank.choose(Cover, greeting, false, &history),
                None,
                "{greeting}"
            );
        }
    }

    #[test]
    fn under_four_words_gets_no_ack() {
        let bank = fake_bank();
        let history = AckHistory::seeded(0);
        for text in [
            "",
            "Yeah.",
            "It's all done.",
            "Mm-hm that's right! …",
            "So what changed",
        ] {
            assert_eq!(bank.choose(Cover, text, false, &history), None, "{text}");
        }
        assert!(
            bank.choose(Cover, "It's all done now.", false, &history)
                .is_some()
        );
    }

    #[test]
    fn an_answer_to_the_teammates_question_gets_no_ack() {
        let bank = fake_bank();
        let history = AckHistory::seeded(0);
        assert!(bank.choose(Cover, TELL, false, &history).is_some());
        assert_eq!(bank.choose(Cover, TELL, true, &history), None);
    }

    #[test]
    fn choosing_from_transcript_shape_does_not_advance_history() {
        let bank = fake_bank();
        let history = AckHistory::seeded(0);
        for (text, kind) in [
            (ASK, Question),
            ("where is the build log", Question),
            ("The build is passing now?", Question),
            (REQUEST, Request),
            ("check the last windows build", Request),
            (TELL, Statement),
        ] {
            let picked = bank.choose(Cover, text, false, &history).unwrap();
            assert_eq!(LINES[picked.line].0, kind, "{text}");
            assert_eq!(LINES[picked.line].2, picked.words);
            assert_eq!(
                *picked.audio,
                fake_clip(picked.words, seeds_for(LINES[picked.line].1)[picked.take])
            );
            assert_eq!(bank.choose(Cover, text, false, &history), Some(picked));
        }
    }

    #[test]
    fn a_greeting_prefix_does_not_hide_a_request_or_question() {
        assert_eq!(classify("Hey, can you check the build log?"), Some(Request));
        assert_eq!(classify("HI, what did you find"), Some(Question));
        assert_eq!(classify("Hey, well what went wrong?"), Some(Question));
    }

    #[test]
    fn a_filler_does_not_hide_the_shape() {
        assert_eq!(classify("So what changed"), Some(Question));
        assert_eq!(classify("Well is it still running"), Some(Question));
        assert_eq!(classify("Okay, check the last build"), Some(Request));
        assert_eq!(classify("And the build passed earlier"), Some(Statement));
    }

    #[test]
    fn a_call_seed_rotates_the_first_line_and_take() {
        let bank = fake_bank();
        let first = |seed| {
            bank.choose(Cover, REQUEST, false, &AckHistory::seeded(seed))
                .unwrap()
        };
        assert_eq!(first(0), first(0));
        assert_eq!(first(0).words, first(1).words);
        assert_ne!(first(0).audio, first(1).audio);
        assert_ne!(first(0).words, first(TAKES).words);
    }

    #[test]
    fn early_uses_only_takes_that_fit_the_duration_cap() {
        let mut bank = fake_bank();
        let history = AckHistory::seeded(0);
        // One sample over the cap is still too long, even if its whole ms round down.
        let clip = |samples| Clip {
            mime: "audio/wav".into(),
            bytes: wav::pcm16_wav(&vec![7; samples], RATE),
        };
        let over = clip(8_401 * 2);
        for ack in &mut bank.takes {
            if LINES[ack.line].0 == Question {
                *ack = Ack::new(ack.line, ack.take, over.clone()).unwrap();
            }
        }
        assert_eq!(bank.choose(Early, ASK, false, &history), None);
        let cover = bank.choose(Cover, ASK, false, &history).unwrap();
        assert!(cover.duration > EARLY_MAX);
        bank.takes[cover.line * TAKES + 1] = Ack::new(cover.line, 1, clip(8_400 * 2)).unwrap();
        let early = bank.choose(Early, ASK, false, &history).unwrap();
        assert_eq!(
            (early.words, early.take, early.duration),
            (cover.words, 1, EARLY_MAX)
        );
    }

    #[test]
    fn early_never_claims_the_turn_even_when_only_cover_lines_remain() {
        let bank = fake_bank();
        for (text, allowed) in [
            (ASK, &["Hmm.", "Mm."][..]),
            (REQUEST, &["Okay.", "Right."]),
            (TELL, &["Yeah.", "Uh-huh.", "Mm-hm."]),
        ] {
            let mut history = AckHistory::seeded(0);
            for &words in allowed {
                let early = bank.choose(Early, text, false, &history).unwrap();
                assert_eq!(early.words, words);
                history.record(Some(early));
                history.record(None);
            }
            if allowed.len() == 2 {
                assert_eq!(bank.choose(Early, text, false, &history), None);
            }
            let cover = bank.choose(Cover, text, false, &history).unwrap();
            assert_eq!(LINES[cover.line].1, Cover);
        }
    }

    #[test]
    fn the_turn_after_an_ack_is_quiet_even_for_a_different_shape() {
        let bank = fake_bank();
        let mut history = AckHistory::seeded(0);
        history.record(bank.choose(Cover, ASK, false, &history));
        assert_eq!(bank.choose(Cover, TELL, false, &history), None);
        history.record(None);
        assert!(bank.choose(Cover, TELL, false, &history).is_some());
    }

    #[test]
    fn a_cut_early_ack_blocks_a_second_pause_and_repeats_for_five_turns() {
        let bank = fake_bank();
        let mut history = AckHistory::seeded(0);
        let first = bank.choose(Early, ASK, false, &history).unwrap();
        history.heard(&first);
        assert_eq!(history.turn, 0);
        assert_eq!(bank.choose(Early, TELL, false, &history), None);
        assert_eq!(bank.choose(Cover, ASK, false, &history), None);
        history.record(None); // The final transcript commits without new playback.
        assert_eq!(bank.choose(Early, ASK, false, &history), None);
        history.record(None);
        let other = bank.choose(Early, ASK, false, &history).unwrap();
        assert_ne!(other.words, first.words);
        history.record(Some(other));
        history.record(None);
        // Both early question lines have played, on turns one and three.
        for _ in 0..2 {
            assert_eq!(bank.choose(Early, ASK, false, &history), None);
            history.record(None);
        }
        let later = bank.choose(Early, ASK, false, &history).unwrap();
        assert_eq!(later.words, first.words);
        assert_ne!(later.audio, first.audio);
    }

    #[test]
    fn a_long_call_acks_only_half_and_rotates_lines_and_takes() {
        let bank = fake_bank();
        let mut history = AckHistory::seeded(0);
        let mut count = 0;
        let mut last_heard = [None; LINES.len()];
        for turn in 0_u64..200 {
            let picked = bank.choose(Cover, REQUEST, false, &history);
            if let Some(ack) = &picked {
                count += 1;
                if let Some((last, take)) = last_heard[ack.line] {
                    assert!(turn - last > REPEAT_WINDOW);
                    assert_ne!(ack.take, take);
                }
                last_heard[ack.line] = Some((turn, ack.take));
            }
            history.record(picked);
        }
        assert_eq!(count, 100);
        assert!(
            LINES
                .iter()
                .enumerate()
                .all(|(line, (kind, _, _))| { *kind != Request || last_heard[line].is_some() })
        );
    }

    #[test]
    fn trims_phonons_padding_without_cutting_the_words() {
        let mut samples = vec![[0; 2]; RATE as usize];
        samples[0] = 512_i16.to_le_bytes(); // An isolated tick is not speech.
        samples[2_160] = 128_i16.to_le_bytes(); // A quiet onset at 90 ms.
        samples[2_400..2_880].fill(2_048_i16.to_le_bytes()); // 100–120 ms.
        let clip = Clip {
            mime: "audio/wav".into(),
            bytes: wav::pcm16_wav(samples.as_flattened(), RATE),
        };
        let trimmed = trim_padding(clip).unwrap();
        // Keep the samples from 80 to 200 ms without changing them.
        assert_eq!(
            ack_pcm(&trimmed.bytes).unwrap(),
            samples[1_920..4_800].as_flattened()
        );
        assert_eq!(trimmed.wav_length().unwrap().as_millis(), 120);
    }

    #[tokio::test]
    async fn preparation_renders_all_takes_but_a_cache_hit_does_no_synthesis() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("bank.bin");
        let mut calls = Vec::new();
        AckBank::render_missing(file.clone(), |words, seed| {
            calls.push((words, seed));
            ready(Ok(fake_clip(words, seed)))
        })
        .await
        .unwrap();
        assert_eq!(calls.len(), CLIPS);
        AckBank::render_missing(file.clone(), |_, _| ready(Err(SpeechError::WrongJob)))
            .await
            .unwrap();
        assert_eq!(AckBank::read(&file).unwrap().takes, fake_bank().takes);
    }

    fn fake_model(root: &Path, weight: u8) -> local::Installed {
        let dir = local::models_dir(root).join("phonon-31m-en");
        std::fs::create_dir_all(&dir).unwrap();
        let filenames = ["config.json", "tokenizer.json", "model.q8.gguf"]
            .map(String::from)
            .into_iter()
            .chain(
                local::VOICES
                    .iter()
                    .map(|voice| format!("{}.safetensors", voice.name.to_ascii_lowercase())),
            );
        let files: Vec<_> = filenames.map(|name| {
            let byte = [if name == "model.q8.gguf" { weight } else { 0 }];
            std::fs::write(dir.join(&name), byte).unwrap();
            serde_json::json!({"name": name, "bytes": 1, "sha256": hex::encode(Sha256::digest(byte))})
        }).collect();
        std::fs::write(
            dir.join("model.json"),
            serde_json::json!({
                "id": "phonon-31m-en", "name": "Phonon", "engine": "phonon", "files": files,
            })
            .to_string(),
        )
        .unwrap();
        local::installed(root).pop().unwrap()
    }

    #[tokio::test]
    async fn call_warm_only_reads_the_selected_voice_version_and_model_hash() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let model = fake_model(root, 1);
        let id = SpeechId {
            provider_id: local::PROVIDER_ID.into(),
            model_id: model.id.clone(),
            voice: Some("Hadley".into()),
        };
        let original = cache_path(root, &model, "Hadley", BANK_VERSION);
        // The fixture is not a loadable model. A warm miss must not try to render.
        assert!(AckBank::warm(root, &id).await.unwrap().is_none());
        assert!(!original.exists());
        fake_bank().write(&original).unwrap();
        assert_eq!(
            AckBank::warm(root, &id).await.unwrap().unwrap().takes,
            fake_bank().takes
        );
        let other_voice = SpeechId {
            voice: Some("Pippa".into()),
            ..id.clone()
        };
        assert!(AckBank::warm(root, &other_voice).await.unwrap().is_none());
        assert!(AckBank::read(&cache_path(root, &model, "Hadley", BANK_VERSION + 1)).is_none());
        let changed = fake_model(root, 2); // Same model id and weight size, different recorded hash.
        assert_eq!(model.id, changed.id);
        assert!(AckBank::warm(root, &id).await.unwrap().is_none());
        assert_ne!(cache_path(root, &changed, "Hadley", BANK_VERSION), original);
        assert!(original.exists());
    }

    #[tokio::test]
    async fn a_truncated_cache_is_rebuilt_whole() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("bank.bin");
        fake_bank().write(&file).unwrap();
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.pop();
        std::fs::write(&file, bytes).unwrap();
        assert!(AckBank::read(&file).is_none());
        AckBank::render_missing(file.clone(), |words, seed| {
            ready(Ok(fake_clip(words, seed)))
        })
        .await
        .unwrap();
        assert_eq!(AckBank::read(&file).unwrap().takes, fake_bank().takes);
    }

    #[tokio::test]
    async fn a_failed_render_leaves_no_partial_bank() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("bank.bin");
        let result = AckBank::render_missing(file.clone(), |words, seed| {
            if seed == seeds_for(Early)[0] {
                ready(Ok(fake_clip(words, seed)))
            } else {
                ready(Err(SpeechError::Cancelled))
            }
        })
        .await;
        assert!(matches!(result, Err(SpeechError::Cancelled)));
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn hosted_and_missing_voices_do_not_warm_a_bank() {
        let root = tempfile::tempdir().unwrap();
        for provider_id in ["ollama", local::PROVIDER_ID] {
            let id = SpeechId {
                provider_id: provider_id.into(),
                model_id: "phonon-31m-en".into(),
                voice: Some("Hadley".into()),
            };
            let root = root.path().to_path_buf();
            // The production entry point can run in the call's background task.
            assert!(
                tokio::spawn(async move { AckBank::warm(&root, &id).await })
                    .await
                    .unwrap()
                    .unwrap()
                    .is_none()
            );
        }
        assert!(!root.path().join("cache").exists());
    }
}
