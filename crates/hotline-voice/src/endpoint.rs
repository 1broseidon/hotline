//! Where a person's spoken turn ends, decided once, on the desk, for every
//! client of a Turn by turn call.
//!
//! The endpointer is fed when the voice starts and stops (from Silero on the
//! desk's own audio, or from a phone's meter), the words heard so far, and
//! the time. It answers with marks, each stamped against the last voiced
//! instant, which is when the person stopped talking and so when their wait
//! began:
//!
//! - `Start`: enough voice to be a turn, not a cough or a click.
//! - `Provisional`: [`PROVISIONAL_MS`] of silence. Cheap and often wrong; it
//!   makes no sound and changes nothing anyone sees. It is there so that work
//!   which only pays off at commit can start early.
//! - `Resumed`: voice came back after a provisional mark, for at least
//!   [`RESUME_MS`]. Whatever the provisional mark started is to be dropped.
//! - `Commit`: the turn is over. Only a commit makes sound or side effects.
//!
//! Whether the words are finished decides how long a pause commits: a turn
//! that plainly is waits [`FINISHED_MS`], any other [`UNFINISHED_MS`]. The
//! measurements behind those numbers, and why there is no audio turn model,
//! are in the voice-local design (section 3): on 96 test clips the transcript
//! rule beat Smart Turn, which cut off 59 of 72 hesitant phrases.
//!
//! The machine holds no clock: every input carries its time in milliseconds
//! on one monotonic clock the caller chooses (a stream's sample count, or the
//! desk's own), so the tests run it on paper.

/// Silence before the provisional mark.
pub const PROVISIONAL_MS: u64 = 200;
/// Silence that commits a turn whose words are plainly finished.
pub const FINISHED_MS: u64 = 550;
/// Silence that commits any other turn: unfinished, unsure, or no words.
///
/// Every one of the endpoint bench's 24 clips with a 1200 ms pause in the
/// middle of a sentence is cut at this number: the pauses are exactly
/// 1200 ms of synthetic silence, measured from the last sound. Hesitant
/// clips cut at an unfinished window of 1000 / 1200 / 1300 / 1400 / 1500 ms:
/// 24 / 23 / 2 / 0 / 0 of 72 (`endpoint/bench.rs`). Kept at 1200 by ruling
/// until real calls say how long people pause (design section 3.3).
pub const UNFINISHED_MS: u64 = 1200;
/// Silence that commits a dictation, which runs on through pauses for thought.
pub const DICTATION_MS: u64 = 2000;
/// Voice, in all, that opens a turn without words to back it: shorter is a
/// cough, a tap or a click. Recognized words open it at [`RESUME_MS`].
pub const ONSET_MS: u64 = 200;
/// Unbroken voice that counts as the person carrying on: two Silero frames.
/// A single frame is a click and moves nothing.
pub const RESUME_MS: u64 = 64;
/// Voice before an onset counts together across gaps shorter than this.
pub const ONSET_GAP_MS: u64 = 500;
/// The longest turn: the desk takes at most 20 seconds of one utterance,
/// and a turn's audio starts a little before its onset.
pub const MAX_TURN_MS: u64 = 19_000;

/// What the endpointer is listening for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A call: the words decide the pause, in English; any other language
    /// keeps the longer pause, since the rule's word lists are English.
    Call { english: bool },
    /// Dictation: one long pause, whatever the words.
    Dictation,
}

/// Why a turn was committed, which says which pause it waited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Finished,
    Unfinished,
    Dictation,
    /// [`MAX_TURN_MS`] of turn, however it was going.
    Longest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// A turn opened. Its voice began at `began`.
    Start {
        began: u64,
    },
    Provisional,
    Resumed,
    /// The turn is over, after `window_ms` of silence was asked for.
    Commit {
        reason: Reason,
        window_ms: u64,
    },
}

/// One decision, at `at`, about a voice last heard at `last_voice`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub kind: MarkKind,
    pub at: u64,
    pub last_voice: u64,
}

impl Mark {
    /// How long the person had been quiet when this was decided: the time
    /// every mark is reported in. For `Resumed`, how long the pause lasted.
    pub fn silence_ms(&self) -> u64 {
        self.at.saturating_sub(self.last_voice)
    }
}

/// One call's endpointer. See the module's doc for what it decides.
#[derive(Debug)]
pub struct Endpointer {
    mode: Mode,
    /// Whether the words heard so far plainly finish a turn.
    finished: bool,
    has_words: bool,
    /// The voice is on now, since then.
    voice_since: Option<u64>,
    /// The last instant of voice that counted (a click does not).
    last_voice: Option<u64>,
    /// Before a turn opens: voice heard so far, and when it began.
    heard_ms: u64,
    first_voice: Option<u64>,
    /// The open turn's onset.
    open: Option<u64>,
    /// Whether this pause has had its provisional mark.
    provisional: bool,
}

impl Endpointer {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            finished: false,
            has_words: false,
            voice_since: None,
            last_voice: None,
            heard_ms: 0,
            first_voice: None,
            open: None,
            provisional: false,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Listens for `mode` from now on: a client says its language with
    /// its words, and the pause in progress is judged by it.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Forgets whether the words sounded finished: a new pause waits for a
    /// draft of its own.
    pub fn unjudge(&mut self) {
        self.finished = false;
    }

    /// Whether a turn is open and the person is quiet in it.
    pub fn in_pause(&self) -> bool {
        self.open.is_some() && self.voice_since.is_none()
    }

    /// Whether the words heard so far would commit the pause at
    /// [`FINISHED_MS`]: plainly finished, in a language the rule judges.
    pub fn judged_finished(&self) -> bool {
        self.window().1 == Reason::Finished
    }

    /// When the open turn's voice was last heard, as its next mark will
    /// report it: a click does not move it.
    pub fn last_voice(&self) -> Option<u64> {
        self.open.and(self.last_voice)
    }

    /// Whether a turn is open: started and not yet committed.
    pub fn in_turn(&self) -> bool {
        self.open.is_some()
    }

    /// The voice began at `at` and is on until [`Self::voice_off`].
    pub fn voice_on(&mut self, at: u64) {
        if self.voice_since.is_some() {
            return;
        }
        self.voice_since = Some(at);
        let joined = self
            .last_voice
            .is_some_and(|last| at.saturating_sub(last) < ONSET_GAP_MS);
        if self.open.is_none() && !joined {
            self.heard_ms = 0;
            self.first_voice = Some(at);
        }
    }

    /// The voice was last heard at `at`. A span shorter than [`RESUME_MS`]
    /// inside a turn is a click: the pause it fell in goes on.
    pub fn voice_off(&mut self, at: u64) -> Option<Mark> {
        let since = self.voice_since.take()?;
        let span = at.saturating_sub(since);
        if self.open.is_none() {
            self.heard_ms += span;
            self.last_voice = Some(at);
            return self.try_open(at, 0);
        }
        if span < RESUME_MS {
            return None;
        }
        let resumed = self.resume(since);
        self.last_voice = Some(at);
        resumed
    }

    /// The words heard so far this turn, the whole draft each time.
    pub fn words(&mut self, text: &str) {
        self.has_words = !text.trim().is_empty();
        self.finished = looks_complete(text);
    }

    /// The time is `now`: whatever is due is decided. Call it on every
    /// frame, or at [`Self::deadline`].
    pub fn tick(&mut self, now: u64) -> Option<Mark> {
        let Some(onset) = self.open else {
            if let Some(since) = self.voice_since {
                return self.try_open(now, now.saturating_sub(since));
            }
            if self
                .last_voice
                .is_some_and(|last| now.saturating_sub(last) >= ONSET_GAP_MS)
            {
                self.heard_ms = 0;
                self.first_voice = None;
            }
            return None;
        };
        if let Some(since) = self.voice_since
            && now.saturating_sub(since) >= RESUME_MS
        {
            let resumed = self.resume(since);
            self.last_voice = Some(now);
            return resumed.or_else(|| self.longest(onset, now));
        }
        let last = self.last_voice.unwrap_or(onset);
        let silence = now.saturating_sub(last);
        let (window, reason) = self.window();
        if silence >= window {
            return Some(self.commit(now, last, reason, window));
        }
        if silence >= PROVISIONAL_MS && !self.provisional {
            self.provisional = true;
            return Some(Mark {
                kind: MarkKind::Provisional,
                at: now,
                last_voice: last,
            });
        }
        self.longest(onset, now)
    }

    /// When [`Self::tick`] next has something to decide, for a caller that
    /// is not fed frames on its own: none while nothing is pending.
    pub fn deadline(&self) -> Option<u64> {
        let Some(onset) = self.open else {
            let since = self.voice_since?;
            let needed = self.onset_needed().saturating_sub(self.heard_ms);
            return Some(since + needed);
        };
        let longest = onset + MAX_TURN_MS;
        if let Some(since) = self.voice_since {
            let resume = since + RESUME_MS;
            return Some(if self.last_voice.is_some_and(|last| last >= resume) {
                longest
            } else {
                resume.min(longest)
            });
        }
        let last = self.last_voice.unwrap_or(onset);
        let next = if self.provisional {
            self.window().0
        } else {
            PROVISIONAL_MS
        };
        Some((last + next).min(longest))
    }

    /// The pause that commits the turn as it stands, and why.
    fn window(&self) -> (u64, Reason) {
        match self.mode {
            Mode::Dictation => (DICTATION_MS, Reason::Dictation),
            Mode::Call { english: true } if self.finished => (FINISHED_MS, Reason::Finished),
            Mode::Call { .. } => (UNFINISHED_MS, Reason::Unfinished),
        }
    }

    fn onset_needed(&self) -> u64 {
        if self.has_words { RESUME_MS } else { ONSET_MS }
    }

    /// Opens a turn when the voice so far, with `ongoing` of it still on,
    /// is enough.
    fn try_open(&mut self, now: u64, ongoing: u64) -> Option<Mark> {
        if self.heard_ms + ongoing < self.onset_needed() {
            return None;
        }
        let began = self.first_voice.or(self.voice_since).unwrap_or(now);
        self.open = Some(began);
        self.provisional = false;
        if self.voice_since.is_some() {
            self.last_voice = Some(now);
        }
        Some(Mark {
            kind: MarkKind::Start { began },
            at: now,
            last_voice: self.last_voice.unwrap_or(now).max(began),
        })
    }

    /// Voice is back in an open turn, since `since`: a pause that had its
    /// provisional mark says so once.
    /// The words heard before the pause are no longer the whole turn, so
    /// whether they sounded finished is no longer known: it waits for words
    /// that take in what came after (a new draft), or the long pause.
    fn resume(&mut self, since: u64) -> Option<Mark> {
        if self.last_voice.is_none_or(|last| last < since) {
            self.finished = false;
        }
        if !std::mem::take(&mut self.provisional) {
            return None;
        }
        Some(Mark {
            kind: MarkKind::Resumed,
            at: since,
            last_voice: self.last_voice.unwrap_or(since),
        })
    }

    fn longest(&mut self, onset: u64, now: u64) -> Option<Mark> {
        if now.saturating_sub(onset) < MAX_TURN_MS {
            return None;
        }
        let last = self.last_voice.unwrap_or(now).min(now);
        Some(self.commit(now, last, Reason::Longest, MAX_TURN_MS))
    }

    /// Ends the turn; what follows is a new one.
    fn commit(&mut self, now: u64, last: u64, reason: Reason, window_ms: u64) -> Mark {
        let mode = self.mode;
        let voice_since = self.voice_since;
        *self = Self::new(mode);
        // Voice still on at a turn's longest is the next turn's beginning.
        self.voice_since = voice_since.map(|_| now);
        Mark {
            kind: MarkKind::Commit { reason, window_ms },
            at: now,
            last_voice: last,
        }
    }
}

/// A last word that says more is coming: a conjunction, a preposition, an
/// article, a filler, a helper verb. Shared with the window's `turn.ts`.
const TRAILING_OPEN: &[&str] = &[
    "a",
    "about",
    "actually",
    "also",
    "am",
    "an",
    "and",
    "are",
    "as",
    "at",
    "basically",
    "be",
    "because",
    "but",
    "by",
    "can",
    "could",
    "did",
    "do",
    "does",
    "erm",
    "for",
    "from",
    "gonna",
    "had",
    "has",
    "have",
    "he",
    "her",
    "his",
    "hmm",
    "how",
    "i",
    "i'm",
    "i'll",
    "if",
    "in",
    "into",
    "is",
    "just",
    "let's",
    "like",
    "maybe",
    "my",
    "not",
    "of",
    "on",
    "or",
    "our",
    "she",
    "should",
    "so",
    "some",
    "than",
    "that",
    "that's",
    "the",
    "their",
    "then",
    "there's",
    "these",
    "they",
    "this",
    "those",
    "to",
    "uh",
    "uhh",
    "um",
    "umm",
    "wanna",
    "was",
    "we",
    "well",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
];

/// Words no sentence ends on, even with a full stop after them: a
/// recognizer that punctuates each segment writes "I want to." at a pause.
const DANGLING: &[&str] = &[
    "a", "about", "an", "and", "as", "at", "because", "but", "by", "erm", "for", "from", "if",
    "in", "into", "like", "my", "of", "on", "or", "our", "so", "than", "the", "their", "to", "uh",
    "uhh", "um", "umm", "with", "your",
];

/// The words of [`DANGLING`] that are prepositions, which a question that
/// opens with one of [`QUESTION_WORDS`] may end on.
const PREPOSITIONS: &[&str] = &[
    "about", "at", "by", "for", "from", "in", "into", "like", "of", "on", "to", "with",
];

/// The words a question that strands its preposition opens with.
const QUESTION_WORDS: &[&str] = &["what", "who", "whom", "whose", "which", "where", "how"];

/// Words that are a whole turn on their own. Openers that usually lead into
/// more ("okay", "yeah", "what", "so", "well", "wait") are not here.
const COMPLETE_SINGLE: &[&str] = &[
    "bye",
    "cancel",
    "correct",
    "done",
    "exactly",
    "goodbye",
    "nah",
    "nevermind",
    "nope",
    "perfect",
    "stop",
    "thanks",
    "yep",
    "yup",
];

/// Words that are English alone: everyday words of Dutch, Portuguese,
/// Spanish, Italian, Polish or the Scandinavian languages ("me", "do", "is",
/// "we", "to", "it") are left out. One of them in a draft makes it English
/// enough to judge; a short answer with none waits the long pause.
const ENGLISH: &[&str] = &[
    "about", "because", "could", "have", "please", "should", "thanks", "that", "the", "they",
    "this", "what", "where", "which", "with", "would", "you", "your",
];

/// Whether a BCP 47 tag ("en-US", "en_GB", "en") names English.
pub fn english_locale(locale: &str) -> bool {
    let locale = locale.trim().to_ascii_lowercase();
    locale == "en" || locale.starts_with("en-") || locale.starts_with("en_")
}

/// Whether a draft with no language named reads as English: plain ASCII
/// with at least one common English word. A cheap check on the words
/// themselves, for a turn whose client said nothing of its language; one
/// that fails waits the long pause, which is the safe way to be wrong.
pub fn reads_english(text: &str) -> bool {
    text.is_ascii()
        && text
            .to_ascii_lowercase()
            .split_whitespace()
            .map(|word| word.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '\'')))
            .any(|word| ENGLISH.contains(&word))
}

/// The longest draft without a full stop that may still count as finished.
const SHORT_UTTERANCE_WORDS: usize = 4;

/// Whether a draft is plainly a finished turn: it ends in `.`, `?` or `!`
/// (not "..."), or it is at most four words that do not end on a word
/// leading into more, a single word only if it is a whole answer. Either
/// way, a sentence whose last words are "to" and a verb ("Remind me to
/// call") is waiting for its object, and one ending on an article,
/// conjunction, preposition or filler is unfinished whatever follows it,
/// a question mark included.
pub fn looks_complete(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.ends_with("...") || trimmed.ends_with('…') {
        return false;
    }
    let words: Vec<String> = trimmed
        .to_lowercase()
        .replace('’', "'")
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '\''))
                .to_string()
        })
        .filter(|word| !word.is_empty())
        .collect();
    let Some(last) = words.last() else {
        return false;
    };
    let to_verb = words.len() >= 2 && words[words.len() - 2] == "to";
    // A question that strands its preposition ("What is it for?", "Who is
    // it from?") ends on it.
    if trimmed.ends_with('?')
        && QUESTION_WORDS.contains(&words[0].as_str())
        && PREPOSITIONS.contains(&last.as_str())
    {
        return true;
    }
    // Before the question mark: a recognizer punctuates a hesitant draft as
    // readily with `?` as with `.` ("can you look at the?").
    if DANGLING.contains(&last.as_str()) || to_verb {
        return false;
    }
    if trimmed.ends_with('?') || trimmed.ends_with('!') {
        return true;
    }
    if trimmed.ends_with('.') {
        return true;
    }
    if trimmed.ends_with([',', ';', ':', '-', '—']) || words.len() > SHORT_UTTERANCE_WORDS {
        return false;
    }
    if words.len() == 1 {
        return COMPLETE_SINGLE.contains(&last.as_str());
    }
    !TRAILING_OPEN.contains(&last.as_str())
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
