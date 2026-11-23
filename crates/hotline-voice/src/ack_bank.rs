//! Short acknowledgements for the local front. Warm them off the call's
//! speech path; choosing one must not wait for disk, synthesis or a model.

use crate::speech::{Clip, SpeechError, SpeechId, local, wav};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
const BANK_VERSION: u32 = 1;
const SEEDS: [u64; 2] = [42, 137];
const CLIPS: usize = LINES.len() * SEEDS.len();
const RATE: u32 = 24_000;
const MAX_WAV_BYTES: usize = 4 * 24_000 * 2 + 44;
const MAX_BANK_BYTES: usize = CLIPS * (4 + MAX_WAV_BYTES);
const REPEAT_WINDOW: u64 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ack {
    /// What to put in the call record if this take played on a committed turn.
    pub(crate) words: &'static str,
    pub(crate) audio: Arc<Clip>,
    line: usize,
    take: usize,
}

/// Only what played in this call, indexed by line. Zero means not yet heard.
#[derive(Default)]
pub(crate) struct AckHistory {
    turns: u64,
    last_turn: [u64; LINES.len()],
    next_take: [usize; LINES.len()],
}

impl AckHistory {
    /// Once per committed caller turn (including ones with no ack). A clip
    /// that started playing counts even if cut; a discarded provisional turn
    /// does not count at all.
    pub(crate) fn record(&mut self, played: Option<Ack>) {
        self.turns += 1;
        if let Some(ack) = played {
            self.last_turn[ack.line] = self.turns;
            self.next_take[ack.line] = (ack.take + 1) % SEEDS.len();
        }
    }
}

pub(crate) struct AckBank {
    audio: Vec<Arc<Clip>>,
}

impl AckBank {
    /// At local call start, in a background task beside `stay_ready`. Pass
    /// the final output adapter's id (after selecting the teammate's voice)
    /// and the desk's speech root. Unsupported voices leave the call silent
    /// until real words. Dropping this future stops a cold render; a complete
    /// bank may still be published to the cache.
    pub(crate) async fn warm(root: &Path, id: &SpeechId) -> Result<Option<Self>, SpeechError> {
        let Some(name) = id.voice.as_deref().filter(|name| {
            id.provider_id == local::PROVIDER_ID
                && local::VOICES.iter().any(|voice| voice.name == *name)
        }) else {
            return Ok(None);
        };
        let path = cache_path(root, &id.model_id, name, BANK_VERSION);
        let root = root.to_path_buf();
        let model_id = id.model_id.clone();
        let model = tokio::task::spawn_blocking(move || {
            local::installed(&root)
                .into_iter()
                .find(|model| model.engine == local::Engine::Phonon && model.id == model_id)
        })
        .await
        .map_err(warm_stopped)?;
        let Some(model) = model else {
            return Ok(None);
        };
        // Reuse the warmed Phonon slot, not the live adapter's TurnClock or
        // fallback: warming the bank must not consume a real turn's timing.
        let voice = local::LocalVoice::new(model, Some(name));
        Self::load_or_render(path, |words, seed| voice.speak_seeded(words, seed))
            .await
            .map(Some)
    }

    /// Safe at a provisional endpoint: this does not play, record or advance
    /// the rotation. Play Early only on a finished verdict, and Cover only
    /// at commit if the first reply clip is not ready and no Early ack played.
    pub(crate) fn choose(
        &self,
        when: AckKind,
        transcript: &str,
        answering: bool,
        history: &AckHistory,
    ) -> Option<Ack> {
        // No consecutive acks caps the count at half, rounded up, over any call.
        if answering || (history.turns != 0 && history.last_turn.contains(&history.turns)) {
            return None;
        }
        let kind = classify(transcript)?;
        let (line, (_, _, words)) = LINES
            .iter()
            .enumerate()
            .filter(|(line, (shape, earliest, _))| {
                let last = history.last_turn[*line];
                *shape == kind
                    && (when == Cover || *earliest == Early)
                    && (last == 0 || history.turns - last >= REPEAT_WINDOW)
            })
            .min_by_key(|(line, _)| history.last_turn[*line])?;
        let take = history.next_take[line];
        Some(Ack {
            words,
            audio: self.audio[line * SEEDS.len() + take].clone(),
            line,
            take,
        })
    }

    async fn load_or_render<F>(
        path: PathBuf,
        mut render: impl FnMut(&'static str, u64) -> F + Send,
    ) -> Result<Self, SpeechError>
    where
        F: Future<Output = Result<Clip, SpeechError>> + Send,
    {
        let read_path = path.clone();
        if let Some(bank) = tokio::task::spawn_blocking(move || Self::read(&read_path))
            .await
            .map_err(warm_stopped)?
        {
            return Ok(bank);
        }
        let mut audio = Vec::with_capacity(CLIPS);
        for (_, _, words) in LINES {
            for seed in SEEDS {
                let clip = render(words, seed).await?;
                let clip = trim_padding(clip).ok_or_else(|| SpeechError::Malformed {
                    provider_id: local::PROVIDER_ID.into(),
                })?;
                audio.push(Arc::new(clip));
            }
        }
        let bank = Self { audio };
        tokio::task::spawn_blocking(move || {
            if let Err(error) = bank.write(&path) {
                eprintln!("[voice] could not cache acknowledgement clips: {error}");
            }
            bank
        })
        .await
        .map_err(warm_stopped)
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
        let mut audio = Vec::with_capacity(CLIPS);
        for _ in 0..CLIPS {
            let (length, body) = rest.split_at_checked(4)?;
            let length = u32::from_le_bytes(length.try_into().ok()?) as usize;
            let (clip, after) = body.split_at_checked(length)?;
            ack_pcm(clip)?;
            audio.push(Arc::new(Clip {
                mime: "audio/wav".into(),
                bytes: clip.to_vec(),
            }));
            rest = after;
        }
        rest.is_empty().then_some(Self { audio })
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        let dir = path.parent().expect("the cache file is inside a directory");
        std::fs::create_dir_all(dir)?;
        let mut staged = tempfile::NamedTempFile::new_in(dir)?;
        for clip in &self.audio {
            let length = u32::try_from(clip.bytes.len()).expect("acks are short WAVs");
            staged.write_all(&length.to_le_bytes())?;
            staged.write_all(&clip.bytes)?;
        }
        staged.persist(path)?;
        Ok(())
    }
}

fn warm_stopped(_: tokio::task::JoinError) -> SpeechError {
    SpeechError::Engine("The desk could not ready its acknowledgement clips.".into())
}

fn cache_path(root: &Path, model: &str, voice: &str, version: u32) -> PathBuf {
    let mut hash = Sha256::new();
    hash.update(model.as_bytes());
    hash.update([0]);
    hash.update(voice.as_bytes());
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
    let mut words = text
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty());
    let head = [words.next()?, words.next()?, words.next()?, words.next()?];
    match head {
        ["hi" | "hey" | "hello" | "hiya" | "howdy", ..]
        | ["good", "morning" | "afternoon" | "evening", ..]
        | ["how", "are", "you", "doing"]
        | ["how", "have", "you", "been"]
        | ["nice" | "good", "to", "meet" | "see", "you"] => None,
        [
            "please" | "tell" | "show" | "give" | "find" | "check" | "look" | "read" | "send"
            | "write" | "make",
            ..,
        ]
        | ["can" | "could" | "would" | "will", "you", ..]
        | ["i", "need" | "want", "you", "to"]
        | ["i'd" | "i’d", "like", "you", "to"] => Some(Request),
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
        let audio = LINES
            .iter()
            .flat_map(|(_, _, words)| SEEDS.map(|seed| Arc::new(fake_clip(words, seed))))
            .collect();
        AckBank { audio }
    }

    #[test]
    fn a_greeting_gets_no_ack() {
        let bank = fake_bank();
        let history = AckHistory::default();
        for greeting in [
            "Hello, it's good to hear you.",
            "GOOD MORNING, nice to see you.",
            "How have you been?",
            "Nice to meet you, Fritz.",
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
        let history = AckHistory::default();
        for text in ["", "Yeah.", "It's all done.", "Mm-hm that's right! …"] {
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
        let history = AckHistory::default();
        assert!(bank.choose(Cover, TELL, false, &history).is_some());
        assert_eq!(bank.choose(Cover, TELL, true, &history), None);
    }

    #[test]
    fn choosing_from_transcript_shape_does_not_advance_history() {
        let bank = fake_bank();
        let history = AckHistory::default();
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
            assert_eq!(*picked.audio, fake_clip(picked.words, SEEDS[0]));
            assert_eq!(bank.choose(Cover, text, false, &history), Some(picked));
        }
    }

    #[test]
    fn early_never_claims_the_turn_even_when_only_cover_lines_remain() {
        let bank = fake_bank();
        for (text, allowed) in [
            (ASK, &["Hmm.", "Mm."][..]),
            (REQUEST, &["Okay.", "Right."]),
            (TELL, &["Yeah.", "Uh-huh.", "Mm-hm."]),
        ] {
            let mut history = AckHistory::default();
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
        let mut history = AckHistory::default();
        history.record(bank.choose(Cover, ASK, false, &history));
        assert_eq!(bank.choose(Cover, TELL, false, &history), None);
        history.record(None);
        assert!(bank.choose(Cover, TELL, false, &history).is_some());
    }

    #[test]
    fn even_the_oldest_line_cannot_repeat_in_the_previous_five_turns() {
        let bank = fake_bank();
        let mut history = AckHistory::default();
        let first = bank.choose(Early, ASK, false, &history).unwrap();
        history.record(Some(first.clone()));
        history.record(None);
        history.record(bank.choose(Early, ASK, false, &history));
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
        let mut history = AckHistory::default();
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

    fn path(root: &Path, voice: &str, version: u32) -> PathBuf {
        cache_path(root, "phonon-31m-en", voice, version)
    }

    #[tokio::test]
    async fn a_cache_miss_renders_every_line_and_take() {
        let root = tempfile::tempdir().unwrap();
        let file = path(root.path(), "Hadley", BANK_VERSION);
        let mut calls = Vec::new();
        let bank = AckBank::load_or_render(file.clone(), |words, seed| {
            calls.push((words, seed));
            ready(Ok(fake_clip(words, seed)))
        })
        .await
        .unwrap();
        assert_eq!(calls.len(), CLIPS);
        assert_eq!(bank.audio, fake_bank().audio);
        assert_eq!(AckBank::read(&file).unwrap().audio, bank.audio);
    }

    #[tokio::test]
    async fn a_cache_hit_never_calls_synthesis() {
        let root = tempfile::tempdir().unwrap();
        let file = path(root.path(), "Hadley", BANK_VERSION);
        let cold = AckBank::load_or_render(file.clone(), |words, seed| {
            ready(Ok(fake_clip(words, seed)))
        })
        .await
        .unwrap();
        let warm = AckBank::load_or_render(file, |_, _| ready(Err(SpeechError::WrongJob)))
            .await
            .unwrap();
        assert_eq!(cold.audio, warm.audio);
    }

    #[tokio::test]
    async fn a_new_voice_or_bank_version_cannot_hit_the_old_file() {
        let root = tempfile::tempdir().unwrap();
        let original = path(root.path(), "Hadley", BANK_VERSION);
        fake_bank().write(&original).unwrap();
        for file in [
            path(root.path(), "Pippa", BANK_VERSION),
            path(root.path(), "Hadley", BANK_VERSION + 1),
        ] {
            assert!(!file.exists());
            let mut rendered = 0;
            AckBank::load_or_render(file.clone(), |words, seed| {
                rendered += 1;
                ready(Ok(fake_clip(words, seed)))
            })
            .await
            .unwrap();
            assert_eq!(rendered, CLIPS);
            assert!(file.exists());
        }
        assert!(original.exists());
    }

    #[tokio::test]
    async fn a_truncated_cache_is_rebuilt_whole() {
        let root = tempfile::tempdir().unwrap();
        let file = path(root.path(), "Hadley", BANK_VERSION);
        fake_bank().write(&file).unwrap();
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.pop();
        std::fs::write(&file, bytes).unwrap();
        assert!(AckBank::read(&file).is_none());
        AckBank::load_or_render(file.clone(), |words, seed| {
            ready(Ok(fake_clip(words, seed)))
        })
        .await
        .unwrap();
        assert_eq!(AckBank::read(&file).unwrap().audio, fake_bank().audio);
    }

    #[tokio::test]
    async fn a_failed_render_leaves_no_partial_bank() {
        let root = tempfile::tempdir().unwrap();
        let file = path(root.path(), "Hadley", BANK_VERSION);
        let result = AckBank::load_or_render(file.clone(), |words, seed| {
            if seed == SEEDS[0] {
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
