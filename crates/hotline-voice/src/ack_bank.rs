//! Short acknowledgements for the local front. Warm them off the call's
//! speech path; choosing one must not wait for disk, synthesis or a model.
//! Tool-first turns choose by action; a late answer still chooses by transcript.
//! Early playback (`Early`, its 350 ms cap, and `AckHistory::heard`) is unused
//! pending the decision on whether to keep pre-commit backchannels.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Backchannel,
    CoverOnly,
    Checking,
    TakingIt,
}

use Tag::{Backchannel, Checking, CoverOnly, TakingIt};

// A line with no transcript shape needs a real lookup or accepted hand-off.
const LINES: [(Option<Kind>, Tag, &str); 30] = [
    (Some(Question), Backchannel, "Hmm."),
    (Some(Question), Checking, "Let's see."),
    (Some(Question), CoverOnly, "Let me think."),
    (Some(Question), Checking, "One sec."),
    (Some(Question), Checking, "Just a sec."),
    (Some(Question), Checking, "One moment."),
    (Some(Question), Backchannel, "Mm."),
    (Some(Question), Checking, "Hang on."),
    (Some(Question), Checking, "Just a moment."),
    (None, Checking, "Let me check."),
    (Some(Request), Backchannel, "Okay."),
    (None, TakingIt, "Sure."),
    (None, TakingIt, "Got it."),
    (None, TakingIt, "All right."),
    (Some(Request), CoverOnly, "Mm, okay."),
    (Some(Request), Backchannel, "Right."),
    (None, TakingIt, "Okay, got it."),
    (None, TakingIt, "On it."),
    (None, TakingIt, "I'll take that."),
    (None, TakingIt, "Leave it with me."),
    (Some(Statement), Backchannel, "Yeah."),
    (Some(Statement), CoverOnly, "I see."),
    (Some(Statement), Backchannel, "Uh-huh."),
    (Some(Statement), Backchannel, "Mm-hm."),
    (Some(Statement), CoverOnly, "Ah, okay."),
    (Some(Statement), CoverOnly, "Ah, I see."),
    (Some(Statement), CoverOnly, "I hear you."),
    (Some(Statement), CoverOnly, "Oh, right."),
    (Some(Statement), CoverOnly, "I follow."),
    (Some(Statement), CoverOnly, "Understood."),
];

/// Bump when the ordered lines, takes, Phonon model or stored audio changes.
const BANK_VERSION: u32 = 3;
const TAKES: usize = 2;
const CLIPS: usize = LINES.len() * TAKES;
const RATE: u32 = 24_000;
const MAX_WAV_BYTES: usize = 4 * 24_000 * 2 + 44;
const MAX_BANK_BYTES: usize = CLIPS * (4 + MAX_WAV_BYTES);
const REPEAT_WINDOW: u64 = 5;
const EARLY_MAX: Duration = Duration::from_millis(350);

fn seeds_for(tag: Tag) -> [u64; TAKES] {
    if tag == Backchannel {
        // This pair preserved the most Early lines across the six voices in a seed sweep.
        [0, 10]
    } else {
        [42, 137]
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

    fn acked_since(&self, turn: u64) -> bool {
        self.last_heard.iter().flatten().any(|&last| last >= turn)
    }

    /// Claim the slot when starting playback, not when picking a clip. If
    /// another path already used it on this turn, do not play the clip.
    #[must_use]
    pub(crate) fn mark_played(&mut self, ack: &Ack) -> bool {
        if self.acked_since(self.turn) {
            return false;
        }
        self.last_heard[ack.line] = Some(self.turn);
        self.next_take[ack.line] = (ack.take + 1) % TAKES;
        true
    }

    /// Legacy Early playback: a renewed endpoint of the same utterance must
    /// not get another ack, even if the Early clip was cut.
    pub(crate) fn heard(&mut self, ack: &Ack) {
        let _ = self.mark_played(ack);
    }

    /// Once per committed caller turn (including ones with no ack). Pass a
    /// clip that played only if it was not marked at playback. Abandoning a
    /// provisional endpoint does not advance the turn.
    pub(crate) fn record(&mut self, played: Option<Ack>) {
        if let Some(ack) = &played {
            let _ = self.mark_played(ack);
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

    /// For a late answer, choose Cover if nothing is playing 250 ms after
    /// commit. The pending Early path uses the same transcript rules.
    pub(crate) fn choose(
        &self,
        when: AckKind,
        transcript: &str,
        answering: bool,
        history: &AckHistory,
    ) -> Option<Ack> {
        if answering
            || transcript_words(transcript).nth(3).is_none()
            || history.acked_since(history.turn.saturating_sub(1))
        {
            return None;
        }
        let kind = classify(transcript)?;
        self.pick(
            history,
            (when == Early).then_some(EARLY_MAX),
            |shape, tag| shape == Some(kind) && (when == Cover || tag == Backchannel),
        )
    }

    /// A lookup was the front's first output. Leave a turn between clips.
    pub(crate) fn choose_checking(&self, history: &AckHistory) -> Option<Ack> {
        if history.acked_since(history.turn.saturating_sub(1)) {
            return None;
        }
        self.pick(history, None, |_, tag| tag == Checking)
    }

    /// Work was accepted. The bank has enough lines to confirm every
    /// hand-off, even after a clip last turn, unless this turn already spoke an ack.
    pub(crate) fn choose_taking_it(&self, history: &AckHistory) -> Option<Ack> {
        if history.acked_since(history.turn) {
            return None;
        }
        self.pick(history, None, |_, tag| tag == TakingIt)
    }

    fn pick(
        &self,
        history: &AckHistory,
        max_duration: Option<Duration>,
        fits: impl Fn(Option<Kind>, Tag) -> bool,
    ) -> Option<Ack> {
        let candidates = LINES
            .iter()
            .enumerate()
            .filter_map(|(line, &(shape, tag, _))| {
                if !fits(shape, tag)
                    || history.last_heard[line]
                        .is_some_and(|last| history.turn - last <= REPEAT_WINDOW)
                {
                    return None;
                }
                let takes = &self.takes[line * TAKES..][..TAKES];
                takes
                    .iter()
                    .cycle()
                    .skip(history.next_take[line])
                    .take(TAKES)
                    .find(|ack| max_duration.is_none_or(|max| ack.duration <= max))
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
        for (line, (_, tag, words)) in LINES.into_iter().enumerate() {
            for (take, seed) in seeds_for(tag).into_iter().enumerate() {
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
mod tests;
