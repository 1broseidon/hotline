//! A call says the teammate's own words as they stream. Conversation has one
//! version; a result speech cannot preserve adds a standalone written version.
//! The core classifies that content and paces any contextual chat pointer.
//!
//! The contract travels in the turn's input, so every driver reads it alike,
//! without saving instructions as caller speech. `Spoken` extracts speech,
//! `Shown` streams written text and `versions` splits a completed answer.

use regex::{Captures, Regex};
use std::sync::LazyLock;

/// The part of what a voice turn asks of the agent that is the same whether
/// or not the desk acknowledges the turn for it.
macro_rules! contract_head {
    () => {
        "[Voice call: answer naturally in <spoken>...</spoken>. Lead with the answer, in plain speech. Keep it short, as on the phone: a sentence or three, one word when that answers it. For a recap or a long result, say the main points and offer more instead of going through every item; go long only when asked. Never point at the chat in this version: the core decides after seeing the result. Bad habits: appending 'details are in the chat' to ordinary answers, repeating a reminder, or announcing a hand-off.
Only when there is something to keep that speech cannot carry, add <written>...</written>: code, a table, a file or link, a substantial list or a long write-up. Make that result stand alone. For conversation, omit written: the spoken words are the written record, with no second answer to invent.
"
    };
}

/// What a voice turn asks of the agent, after the person's words.
pub const CONTRACT: &str = concat!(
    contract_head!(),
    "Before a tool, begin with one short spoken sentence naming what you are about to do. If it will take more than a quick lookup, set expectations with a coarse size — a moment, a couple of minutes, or a while — never an exact number of minutes or seconds. Once you have said that, work in silence until you finish. Often just answer. State, code and results require a lookup. If cut off, answer the new words without repeating yourself.]"
);

/// What a voice turn asks of the agent when the desk says a brief
/// acknowledgement of the request aloud for it while it starts
/// (`voice.acknowledge`). The desk's line is not in the prompt, since the
/// turn is handed over before the line is written, so the agent is told one
/// is coming and is not asked for an opening line of its own: the person
/// would hear the request named twice. The desk may still say nothing (its
/// fast model wrote no line, or not in time, or the agent spoke first), so
/// the agent never refers to it.
pub const ACKNOWLEDGED_CONTRACT: &str = concat!(
    contract_head!(),
    "The desk will say a brief acknowledgement of this request aloud for you as you start, so do not open with one of your own (no 'let me check', no restating the request) and never refer to it. Go straight to the work or the answer, and speak next when you have progress to report or the answer itself. State, code and results require a lookup. If cut off, answer the new words without repeating yourself.]"
);

/// Hotline's note to a call's teammate, left once per turn when its work has
/// been silent long past its last spoken line. It is read with the next tool
/// results, never steered in as the person's words.
pub const OVERRUN_NUDGE: &str = "[Voice call: this work has been quiet for a while. Before your next tool call, speak one brief sentence with real progress — what's done and what's left — with no revised time estimate.]";

mod context;
pub use context::{CallContext, carries_more};

/// The most sentences said of a reply that has no spoken version, when the
/// call assistant cannot say it again: it was written to be read, so the
/// call says its opening and the chat has it all.
const FALLBACK_SENTENCES: usize = 3;

/// One of the tags a reply on a call is written with. Case and spaces inside
/// the angle brackets are the model's to vary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Spoken,
    EndSpoken,
    Written,
    EndWritten,
}

static TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<\s*(/?)\s*(spoken|written)\s*>").expect("fixed tag pattern")
});

/// The longest tail held back as the possible start of a tag. A `<` further
/// back than this is text, so a stray one never holds a reply up.
const LONGEST_PARTIAL_TAG: usize = 24;

fn tag_of(found: &Captures) -> Tag {
    let closing = !found[1].is_empty();
    match (found[2].eq_ignore_ascii_case("spoken"), closing) {
        (true, false) => Tag::Spoken,
        (true, true) => Tag::EndSpoken,
        (false, false) => Tag::Written,
        (false, true) => Tag::EndWritten,
    }
}

/// How many bytes at the end of `text` could be the start of a tag, which
/// the next chunk may finish.
fn partial_tag(text: &str) -> usize {
    let Some(at) = text.rfind('<') else {
        return 0;
    };
    let tail = &text[at..];
    if tail.len() > LONGEST_PARTIAL_TAG {
        return 0;
    }
    let rest = tail[1..].trim_start();
    let rest = rest.strip_prefix('/').unwrap_or(rest).trim_start();
    let name_ends = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let (name, after) = rest.split_at(name_ends);
    let name = name.to_ascii_lowercase();
    let could_be = if after.is_empty() {
        "spoken".starts_with(&name) || "written".starts_with(&name)
    } else {
        after.trim().is_empty() && (name == "spoken" || name == "written")
    };
    if could_be { tail.len() } else { 0 }
}

/// A reply read as it streams: its text, and the tags between it.
#[derive(Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    Tag(Tag),
}

/// Cuts a reply into [`Piece`]s as its chunks arrive, holding back the end
/// of a chunk that could be the start of a tag until the next one says
/// whether it was.
#[derive(Default)]
struct Tags {
    held: String,
}

impl Tags {
    fn push(&mut self, chunk: &str) -> Vec<Piece> {
        self.held.push_str(chunk);
        let mut pieces = Vec::new();
        let mut read = 0;
        for found in TAG.captures_iter(&self.held) {
            let whole = found.get(0).expect("a match has its whole");
            if whole.start() > read {
                pieces.push(Piece::Text(self.held[read..whole.start()].to_string()));
            }
            pieces.push(Piece::Tag(tag_of(&found)));
            read = whole.end();
        }
        let rest = &self.held[read..];
        let ready = rest.len() - partial_tag(rest);
        if ready > 0 {
            pieces.push(Piece::Text(rest[..ready].to_string()));
        }
        self.held.drain(..read + ready);
        pieces
    }

    /// The reply is over: what was held back was text after all.
    fn finish(&mut self) -> Option<Piece> {
        let held = std::mem::take(&mut self.held);
        (!held.is_empty()).then_some(Piece::Text(held))
    }
}

/// Where in a reply the text being read is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Place {
    /// Before any version: a line before a tool, or a reply that never
    /// wrote the tags.
    #[default]
    Before,
    Spoken,
    Written,
    /// After a version, outside both.
    Outside,
}

impl Place {
    /// Where a tag leaves the reader. Only the first spoken version is the
    /// reply's, and a written one ends only at its own closing tag, so a tag
    /// anywhere else is stray: it is dropped and the text on both sides kept.
    fn after(self, tag: Tag) -> Place {
        match (self, tag) {
            (Place::Before, Tag::Spoken) => Place::Spoken,
            (Place::Spoken, Tag::Written) => Place::Written,
            (Place::Spoken, Tag::EndSpoken | Tag::EndWritten) => Place::Outside,
            (Place::Before | Place::Outside, Tag::Written) => Place::Written,
            (Place::Written, Tag::EndWritten) => Place::Outside,
            (place, _) => place,
        }
    }
}

fn fence(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("```") || line.starts_with("~~~")
}

fn table(line: &str) -> bool {
    line.trim_start().starts_with('|')
}

/// The sentences of a reply that are said, taken as the reply streams.
///
/// Everything inside `<spoken>` is said, a sentence as soon as it is whole,
/// and nothing after it. Turn by turn uses `streaming` to say prose immediately.
/// For live work, text before a spoken version is held rather than
/// said as it streams: a reply that never writes one is said again by the
/// call assistant once it is whole (`Calls::answer`), and its opening must not
/// be heard first. What is held is read as a reply written to be read is: up
/// to its first code block or table, and at most [`FALLBACK_SENTENCES`]
/// sentences. When a spoken version begins, what was held is said before it,
/// as the line an agent wrote before its tags; when the reply ends without
/// one, [`Spoken::finish`] hands it back as the reply's opening. A fenced code
/// block or a table is never read out, and no tag is ever said, not even the
/// part of one that ends a chunk.
#[derive(Default)]
pub struct Spoken {
    /// Turn by turn says its own prose as it arrives; live work can still be rewritten.
    stream_opening: bool,
    /// Whether the first spoken unit has already been emitted (only the very
    /// first unit of a Turn-by-turn reply may flush early on a natural clause).
    first_unit_sent: bool,
    tags: Tags,
    place: Place,
    /// A spoken version has begun.
    began: bool,
    /// The spoken version is over: nothing more is said.
    done: bool,
    /// Text not yet read: part of a line not yet known to be prose.
    pending: String,
    /// Prose read and not yet cut into sentences.
    prose: String,
    /// The line being read began as prose, so the rest of it is prose too.
    prose_line: bool,
    /// Inside a fenced code block.
    fenced: bool,
    /// Something to be seen, code or a table, came before any spoken version.
    visual: bool,
    /// Sentences of the opening taken so far.
    said: usize,
    /// The opening: sentences from before any spoken version, held until the
    /// reply says whether it has one.
    held: Vec<String>,
    /// A sentence was left out as no speech ([`not_speech`]).
    dropped: bool,
}

/// How a reply that has been read to its end finishes being said.
#[derive(Debug, PartialEq, Eq)]
pub enum Ending {
    /// It wrote a spoken version, and this is the rest of it.
    Spoken(Vec<String>),
    /// It wrote none, and this is its opening.
    Untagged(Vec<String>),
}

impl Spoken {
    pub fn streaming() -> Self {
        Self {
            stream_opening: true,
            ..Self::default()
        }
    }

    /// A chunk of the reply in, the sentences now ready to say out.
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        let pieces = self.tags.push(chunk);
        self.take(pieces, false)
    }

    /// The reply is over: the rest of its spoken version, or its opening
    /// when it wrote none.
    pub fn finish(&mut self) -> Ending {
        let pieces = self.tags.finish().into_iter().collect();
        let rest = self.take(pieces, true);
        if self.began {
            Ending::Spoken(rest)
        } else {
            Ending::Untagged(if self.stream_opening {
                rest
            } else {
                std::mem::take(&mut self.held)
            })
        }
    }

    fn take(&mut self, pieces: Vec<Piece>, finished: bool) -> Vec<String> {
        let mut out = Vec::new();
        for piece in pieces {
            if self.done {
                return out;
            }
            match piece {
                Piece::Text(text) => {
                    self.pending.push_str(&text);
                    out.extend(self.read(false));
                }
                Piece::Tag(tag) => {
                    let next = self.place.after(tag);
                    if self.place == Place::Spoken && next != Place::Spoken {
                        out.extend(self.read(true));
                        self.done = true;
                    } else if next == Place::Spoken {
                        // What came before is said as far as the fallback
                        // would, and the spoken version starts afresh.
                        out.extend(self.read(true));
                        out.append(&mut self.held);
                        self.began = true;
                        self.fenced = false;
                    }
                    self.place = next;
                }
            }
        }
        if finished && !self.done {
            out.extend(self.read(true));
        }
        out
    }

    /// Reads what is pending, all of it when the reply (or the spoken
    /// version) is over.
    fn read(&mut self, finished: bool) -> Vec<String> {
        let mut text = std::mem::take(&mut self.pending);
        let mut out = Vec::new();
        while let Some(end) = text.find('\n') {
            let line: String = text.drain(..=end).collect();
            self.line(&line, &mut out);
        }
        if finished {
            if !text.is_empty() {
                self.line(&text, &mut out);
            }
            self.prose_line = false;
            let rest = take_sentences(&mut self.prose, true);
            self.gate(rest, &mut out);
            return out;
        }
        // Part of a line: prose as soon as it cannot be a fence or a table.
        let start = text.trim_start();
        if self.prose_line
            || (!self.fenced && !start.is_empty() && !start.starts_with(['`', '~', '|']))
        {
            self.prose_line = true;
            self.prose.push_str(&text);
            let sentences = take_sentences(&mut self.prose, false);
            self.gate(sentences, &mut out);
            self.maybe_flush_opening_clause(&mut out);
        } else {
            // Not yet known: it waits for the rest of its line.
            self.pending = text;
        }
        out
    }

    /// One whole line.
    fn line(&mut self, line: &str, out: &mut Vec<String>) {
        let prose_line = std::mem::take(&mut self.prose_line);
        if !prose_line {
            if fence(line) {
                self.fenced = !self.fenced;
                self.visual = true;
                return;
            }
            if self.fenced {
                return;
            }
            if table(line) {
                self.visual = true;
                return;
            }
        }
        self.prose.push_str(line);
        let sentences = take_sentences(&mut self.prose, false);
        self.gate(sentences, out);
    }

    /// Whether anything of the reply was left unsaid as not speech: code, a
    /// table, or a sentence [`not_speech`] drops. A reply of which nothing
    /// else was said is in the chat, and the call says so.
    pub fn withheld(&self) -> bool {
        self.visual || self.dropped
    }

    /// Sentences of the spoken version are said; any other is held as the
    /// opening, as far as the fallback reads. A sentence that is not speech
    /// ([`not_speech`]) is neither.
    fn gate(&mut self, sentences: Vec<String>, out: &mut Vec<String>) {
        for sentence in sentences {
            let sentence = without_control_tokens(&sentence);
            if sentence.is_empty() || not_speech(&sentence) {
                self.dropped = true;
                continue;
            }
            if self.place == Place::Spoken {
                self.first_unit_sent = true;
                out.push(sentence);
            } else if !self.visual && self.said < FALLBACK_SENTENCES {
                self.said += 1;
                if self.stream_opening {
                    self.first_unit_sent = true;
                    out.push(sentence);
                } else {
                    self.held.push(sentence);
                }
            }
        }
    }

    /// For the very first spoken unit of a Turn-by-turn reply, flushes a
    /// natural opening clause early so TTS can start before a long opening
    /// sentence finishes. Subsequent units wait for full sentences.
    fn maybe_flush_opening_clause(&mut self, out: &mut Vec<String>) {
        if !self.stream_opening || self.first_unit_sent {
            return;
        }
        let allowed = self.place == Place::Spoken
            || (self.place == Place::Before && !self.visual && self.said < FALLBACK_SENTENCES);
        if !allowed {
            return;
        }
        if let Some(clause) = take_opening_clause(&mut self.prose) {
            self.first_unit_sent = true;
            out.push(clause);
        }
    }
}

/// Plain conversational prose can be said as written. Material worth keeping
/// in chat goes through the narrator when it has no spoken version.
pub fn said_as_written(written: &str) -> bool {
    let text = written.trim();
    !text.is_empty()
        && !text.contains(['\n', '`'])
        && !table(text)
        && !carries_more(text)
        && sentences(text).len() <= FALLBACK_SENTENCES
}

/// A reply as the chat shows it while it streams: the written version, and
/// any text outside the tags, without the spoken version or a tag. The start
/// of a tag is held back until the next chunk says whether it was one. The
/// space a version begins with is dropped until it says something, and what
/// follows something already shown is a paragraph after it.
#[derive(Default)]
pub struct Shown {
    tags: Tags,
    place: Place,
    /// Something has been shown.
    shown: bool,
    /// The text being shown has begun saying something since the last tag.
    begun: bool,
}

impl Shown {
    pub fn push(&mut self, chunk: &str) -> String {
        let mut out = String::new();
        for piece in self.tags.push(chunk) {
            let place = self.place;
            match piece {
                Piece::Tag(tag) => {
                    let next = place.after(tag);
                    if next != place {
                        self.begun = false;
                    }
                    self.place = next;
                }
                Piece::Text(_) if place == Place::Spoken => {}
                Piece::Text(text) if place == Place::Before || self.begun => out.push_str(&text),
                Piece::Text(text) => {
                    let text = text.trim_start();
                    if text.is_empty() {
                        continue;
                    }
                    if self.shown {
                        out.push_str("\n\n");
                    }
                    self.begun = true;
                    out.push_str(text);
                }
            }
            self.shown |= !out.trim().is_empty();
        }
        out
    }
}

/// A whole reply, read for both its versions.
#[derive(Debug, PartialEq, Eq)]
pub struct Versions {
    /// What the reply said, when it wrote a spoken version: that version,
    /// after any line it began with.
    pub spoken: Option<String>,
    /// What the chat shows: the written version and any text outside the
    /// tags, or, when the reply wrote no written version, the spoken one.
    /// A reply with no tags is shown as it was written.
    pub written: String,
    /// The written version looks like the rest of the spoken one rather than
    /// a version of its own ([`lazy`]): worth a line in the log.
    pub lazy: Option<&'static str>,
}

/// A whole reply as the chat shows it and as the call said it. No tag is
/// ever shown, on a call or not: an agent that keeps its own history keeps
/// the contract in it and may write the tags in a typed reply long after.
pub fn versions(text: &str) -> Versions {
    let mut tags = Tags::default();
    let mut pieces = tags.push(text);
    pieces.extend(tags.finish());
    if !pieces.iter().any(|piece| matches!(piece, Piece::Tag(_))) {
        return Versions {
            spoken: None,
            written: text.to_string(),
            lazy: None,
        };
    }
    let mut place = Place::Before;
    let (mut before, mut spoken, mut written, mut outside) =
        (String::new(), None::<String>, String::new(), String::new());
    for piece in pieces {
        match piece {
            Piece::Tag(tag) => {
                place = place.after(tag);
                if place == Place::Spoken {
                    spoken.get_or_insert_default();
                }
            }
            Piece::Text(text) => match place {
                Place::Before => before.push_str(&text),
                Place::Spoken => spoken.get_or_insert_default().push_str(&text),
                Place::Written => written.push_str(&text),
                Place::Outside => outside.push_str(&text),
            },
        }
    }
    let Some(spoken) = spoken else {
        return Versions {
            spoken: None,
            written: paragraphs(&[&before, &written, &outside]),
            lazy: None,
        };
    };
    let said = [before.trim(), spoken.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let lazy = if written.trim().is_empty() {
        None
    } else {
        lazy(spoken.trim(), written.trim())
    };
    let shown = match paragraphs(&[&written, &outside]) {
        shown if shown.is_empty() => said.clone(),
        shown => shown,
    };
    Versions {
        spoken: (!said.is_empty()).then_some(said),
        written: shown,
        lazy,
    }
}

/// How a reply on a call was written, which decides how it was said:
/// counted by the model that wrote it (the core's `voice::replies`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// A spoken version closed with `</spoken>`, and a written one.
    Both,
    /// A spoken version closed with `</spoken>`, and no written one.
    SpokenOnly,
    /// A spoken version never closed with `</spoken>`: it ended where the
    /// written one began, or with the reply.
    Unclosed,
    /// No spoken version, so the call said the reply's opening.
    Untagged,
    /// No spoken version, so the call assistant wrote one, which was said.
    Rewritten,
}

impl Path {
    /// How the log and the wire name it.
    pub fn name(self) -> &'static str {
        match self {
            Path::Both => "both",
            Path::SpokenOnly => "spokenOnly",
            Path::Unclosed => "unclosed",
            Path::Untagged => "untagged",
            Path::Rewritten => "rewritten",
        }
    }
}

/// How a whole reply was written, read as [`Spoken`] reads it: only the
/// first spoken version counts, and a stray tag is no version. A reply is
/// [`Path::Rewritten`] only once the call assistant has rewritten it.
pub fn path(text: &str) -> Path {
    let mut tags = Tags::default();
    let mut pieces = tags.push(text);
    pieces.extend(tags.finish());
    let mut place = Place::Before;
    let (mut spoken, mut closed, mut written) = (false, false, false);
    for piece in pieces {
        let Piece::Tag(tag) = piece else { continue };
        let next = place.after(tag);
        spoken |= next == Place::Spoken;
        closed |= place == Place::Spoken && tag == Tag::EndSpoken;
        written |= next == Place::Written;
        place = next;
    }
    match (spoken, closed, written) {
        (false, _, _) => Path::Untagged,
        (true, false, _) => Path::Unclosed,
        (true, true, true) => Path::Both,
        (true, true, false) => Path::SpokenOnly,
    }
}

fn paragraphs(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// A reply said on a call as the model is shown it again in a history
/// rebuilt from the tape, so a follow-up knows what was heard and what was
/// only read.
pub fn both(spoken: &str, written: &str) -> String {
    format!("<spoken>{spoken}</spoken>\n<written>{written}</written>")
}

/// Words a written version opens with when it carries on from the spoken
/// one instead of standing alone.
const CONTINUATIONS: [&str; 9] = [
    "also",
    "additionally",
    "here's the rest",
    "here is the rest",
    "as i said",
    "as i mentioned",
    "as mentioned",
    "furthermore",
    "moreover",
];

/// How much of the spoken version the written one's opening repeats, word
/// for word in order, before it reads as the same text again.
const REPEATED: f64 = 0.8;

/// Whether a written version reads as the rest of the spoken one, which the
/// contract asks the model not to write: it opens with a continuation word,
/// or with the spoken version again nearly word for word. A diagnostic only;
/// what is shown and said does not change.
fn lazy(spoken: &str, written: &str) -> Option<&'static str> {
    let opening = written
        .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '_' | '#' | '>'))
        .to_lowercase()
        .replace('\u{2019}', "'");
    let continues = CONTINUATIONS.iter().any(|word| {
        opening
            .strip_prefix(word)
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
    });
    if continues {
        return Some("opens with a continuation word");
    }
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
            .filter(|word| !word.is_empty())
            .map(|word| word.to_lowercase().replace('\u{2019}', "'"))
            .collect()
    };
    let said = words(spoken);
    if said.len() < 4 {
        return None;
    }
    let shown: Vec<String> = words(written).into_iter().take(said.len()).collect();
    let common = common_in_order(&said, &shown);
    (common as f64 >= REPEATED * said.len() as f64).then_some("repeats the spoken version")
}

/// The longest run of words both lists have in the same order.
fn common_in_order(a: &[String], b: &[String]) -> usize {
    let mut row = vec![0; b.len() + 1];
    for word in a {
        let mut diagonal = 0;
        for (at, other) in b.iter().enumerate() {
            let above = row[at + 1];
            row[at + 1] = if word == other {
                diagonal + 1
            } else {
                above.max(row[at])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

/// A sentence less the control tokens a model leaks into its text
/// (`<channel|>`, `<|"|>`): markup, removed before the sentence is judged
/// or said ("No invoices were found.<channel|>" is said without it).
pub fn without_control_tokens(sentence: &str) -> String {
    static CONTROL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"<\|[^<>\n]{0,40}\|>|<[A-Za-z_]{1,30}\|>").expect("fixed control token")
    });
    CONTROL.replace_all(sentence, "").trim().to_string()
}

/// Whether a sentence of a reply is not speech, and is left out when the
/// reply is said on a call (the chat keeps it, and the call points to it).
/// A fixed rule, never a model, and it only removes: a key a program wrote
/// and its value ("outcome: type: done", "tool_name: schedule"), markup
/// alone, a link alone, or code (an inline code span alone, a shell line, an
/// object of keys and values). A label a person writes is speech, with its
/// value or a sentence after it ("Status: green", "Note: the build
/// passed."). Control tokens are taken out first
/// ([`without_control_tokens`]).
pub fn not_speech(sentence: &str) -> bool {
    fn rule(pattern: &str) -> Regex {
        Regex::new(pattern).expect("fixed speech rule")
    }
    static ITEM: LazyLock<Regex> = LazyLock::new(|| rule(r"^(?:[-*+•]|\d{1,3}[.)])\s+"));
    static KEY_VALUE: LazyLock<Regex> = LazyLock::new(|| {
        rule(
            r"^[*_`]*([A-Za-z][A-Za-z0-9_-]*(?: [A-Za-z0-9_-]+){0,2})[*_`]*\s*[:=][*_`]*(?:\s+(.*))?$",
        )
    });
    static TAG: LazyLock<Regex> = LazyLock::new(|| rule(r"<[^<>\n]{1,80}>"));
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        rule(r"(?i)^[<(\[]?(?:https?://|www\.)\S+?[>)\]]?[.,;:]?$|^\[[^\]\n]*\]\([^)\s]+\)[.,;:]?$")
    });
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        rule(r#"^`[^`]+`[.,;:]?$|\{[^{}\n]*[:=][^{}\n]*\}|^\[\s*[\[{"].*\][.,;]?$|^\$\s+\S"#)
    });
    let text = sentence.trim();
    let text = ITEM.replace(text, "");
    let text = text.trim();
    if text.is_empty() {
        return false;
    }
    if LINK.is_match(text) || CODE.is_match(text) {
        return true;
    }
    if TAG.is_match(text) && !TAG.replace_all(text, "").chars().any(char::is_alphanumeric) {
        return true;
    }
    let Some(found) = KEY_VALUE.captures(text) else {
        return false;
    };
    // A key as a program writes one: one word, in lower case, snake case
    // or camel case ("outcome", "tool_name", "requestId").
    let key = &found[1];
    !key.contains(' ') && (key.starts_with(|c: char| c.is_ascii_lowercase()) || key.contains('_'))
}

/// What is sent to speech for a sentence: the words a person would say for
/// what is written. Markdown and code marks go, a link is said as "a link",
/// and money, percentages and arrows are said as words. The line shown on the
/// call keeps the text as it was written.
pub fn speech_text(text: &str) -> String {
    fn rule(pattern: &str) -> Regex {
        Regex::new(pattern).expect("fixed speech rule")
    }
    static LABELLED_LINK: LazyLock<Regex> = LazyLock::new(|| rule(r"\[([^\]\n]+)\]\([^)\s]+\)"));
    static LINK: LazyLock<Regex> = LazyLock::new(|| rule(r"(?i)\b(?:https?://|www\.)[^\s<>()]+"));
    static LINE_MARK: LazyLock<Regex> =
        LazyLock::new(|| rule(r"(?m)^\s*(?:#{1,6}\s+|>\s*|[-*+•]\s+|\d{1,3}[.)]\s+)"));
    static CODE_MARK: LazyLock<Regex> = LazyLock::new(|| rule(r"```[A-Za-z0-9_+-]*|`|\*+|__|~~"));
    static MONEY: LazyLock<Regex> =
        LazyLock::new(|| rule(r"([$€£])\s?(\d+(?:,\d{3})*(?:\.\d+)?)(?:\s?(bn|[KkMBT])\b)?"));
    static SCALED: LazyLock<Regex> =
        LazyLock::new(|| rule(r"\b(\d+(?:,\d{3})*(?:\.\d+)?)(bn|[KkMBT])\b"));
    static PERCENT: LazyLock<Regex> = LazyLock::new(|| rule(r"\s*%"));
    static TOWARDS: LazyLock<Regex> = LazyLock::new(|| rule(r"\s*(?:->|=>|→|⇒)\s*"));
    static NUMBER_SIGN: LazyLock<Regex> = LazyLock::new(|| rule(r"#(\d)"));
    static ABOUT: LazyLock<Regex> = LazyLock::new(|| rule(r"(?:~|≈)\s*(\d)"));
    static SPACES: LazyLock<Regex> = LazyLock::new(|| rule(r"\s+"));

    fn scale(word: &str) -> &'static str {
        match word {
            "K" | "k" => "thousand",
            "M" => "million",
            "B" | "bn" => "billion",
            _ => "trillion",
        }
    }

    let text = LABELLED_LINK.replace_all(text, "$1");
    let text = LINK.replace_all(&text, |link: &Captures| {
        // Punctuation that ends the sentence is not part of the link.
        let whole = &link[0];
        let bare = whole.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        format!("a link{}", &whole[bare.len()..])
    });
    let text = LINE_MARK.replace_all(&text, "");
    let text = CODE_MARK.replace_all(&text, "");
    let text = MONEY.replace_all(&text, |money: &Captures| {
        let amount = &money[2];
        let (one, many) = match &money[1] {
            "$" => ("dollar", "dollars"),
            "€" => ("euro", "euros"),
            _ => ("pound", "pounds"),
        };
        match money.get(3) {
            Some(word) => format!("{amount} {} {many}", scale(word.as_str())),
            None if amount == "1" => format!("1 {one}"),
            None => format!("{amount} {many}"),
        }
    });
    let text = SCALED.replace_all(&text, |number: &Captures| {
        format!("{} {}", &number[1], scale(&number[2]))
    });
    let text = PERCENT.replace_all(&text, " percent");
    let text = TOWARDS.replace_all(&text, " to ");
    let text = NUMBER_SIGN.replace_all(&text, "number $1");
    let text = ABOUT.replace_all(&text, "about $1");
    let text = text.replace(" & ", " and ");
    SPACES.replace_all(&text, " ").trim().to_string()
}

pub fn sentences(text: &str) -> Vec<String> {
    take_sentences(&mut text.to_string(), true)
}

/// A boundary needs following whitespace, so file names and versions stay
/// intact. A line break is a boundary too: list items rarely end in a stop.
pub fn take_sentences(pending: &mut String, finished: bool) -> Vec<String> {
    let mut ends = Vec::new();
    let mut chars = pending.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '\n'
            || matches!(c, '.' | '!' | '?')
                && chars.peek().is_some_and(|(_, next)| next.is_whitespace())
        {
            ends.push(at + c.len_utf8());
        }
    }
    if finished {
        ends.push(pending.len());
    }
    let mut start = 0;
    let mut out = Vec::new();
    for end in ends {
        let sentence = pending[start..end].trim();
        if !sentence.is_empty() {
            out.extend(spoken_lengths(sentence));
        }
        start = end;
    }
    pending.drain(..start);
    out
}

/// Minimum size before the first spoken unit of a Turn-by-turn reply may flush
/// early at a natural clause boundary. Keeps short lead-ins ("Well,", "Sure,")
/// from clipping prosody while getting long first sentences into TTS sooner.
const OPENING_CLAUSE_MIN_WORDS: usize = 6;
const OPENING_CLAUSE_MIN_CHARS: usize = 32;

/// Cuts one opening clause from `pending` when a natural clause boundary
/// (`, `, `; `, `: `, ` — `, ` - `) follows at least [`OPENING_CLAUSE_MIN_WORDS`]
/// words and [`OPENING_CLAUSE_MIN_CHARS`] characters, outside parentheses and
/// formatted numbers.
pub fn take_opening_clause(pending: &mut String) -> Option<String> {
    let bytes = pending.as_bytes();
    let mut paren_depth: usize = 0;
    let mut prev: Option<char> = None;
    let mut chars = pending.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '(' => {
                paren_depth += 1;
                prev = Some(c);
                continue;
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                prev = Some(c);
                continue;
            }
            _ => {}
        }
        if paren_depth > 0 {
            prev = Some(c);
            continue;
        }
        let next = chars.peek().copied();
        let boundary_end = match c {
            ',' => {
                let after = next.is_some_and(|(_, n)| n == ' ');
                let next_after_space =
                    next.and_then(|(n_at, n_c)| pending[n_at + n_c.len_utf8()..].chars().next());
                let numeric = prev.is_some_and(|p| p.is_ascii_digit())
                    && next_after_space.is_some_and(|n| n.is_ascii_digit());
                (after && !numeric).then_some(at + c.len_utf8())
            }
            ';' | ':' => next
                .is_some_and(|(_, n)| n.is_whitespace())
                .then_some(at + c.len_utf8()),
            '—' => next
                .is_some_and(|(_, n)| n == ' ')
                .then_some(at + c.len_utf8()),
            '-' if prev == Some(' ') => next
                .is_some_and(|(_, n)| n == ' ')
                .then_some(at + c.len_utf8()),
            _ => None,
        };
        if let Some(end) = boundary_end {
            let candidate = pending[..end].trim();
            if candidate.chars().count() >= OPENING_CLAUSE_MIN_CHARS
                && candidate.split_whitespace().count() >= OPENING_CLAUSE_MIN_WORDS
                && !candidate.is_empty()
            {
                let out = candidate.to_string();
                let mut drain_to = end;
                while drain_to < bytes.len() && bytes[drain_to].is_ascii_whitespace() {
                    drain_to += 1;
                }
                pending.drain(..drain_to);
                return Some(out);
            }
        }
        prev = Some(c);
    }
    None
}

/// The longest piece sent to speech at once. A run-on sentence is cut at a
/// comma-like pause, else a space, so no one request nears the audio limit.
pub const SPOKEN_PIECE: usize = 300;

pub fn spoken_lengths(sentence: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = sentence;
    while rest.len() > SPOKEN_PIECE {
        let mut limit = SPOKEN_PIECE;
        while !rest.is_char_boundary(limit) {
            limit -= 1;
        }
        let head = &rest[..limit];
        let cut = [", ", "; ", ": ", " - "]
            .iter()
            .filter_map(|pause| head.rfind(pause).map(|at| at + 1))
            .max()
            .filter(|&at| at > SPOKEN_PIECE / 3)
            .or_else(|| head.rfind(' ').filter(|&at| at > 0))
            .unwrap_or(limit);
        let piece = rest[..cut].trim();
        if !piece.is_empty() {
            out.push(piece.to_string());
        }
        rest = rest[cut..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything said of a reply that arrives in these chunks, its opening
    /// at the end when it wrote no spoken version, as a call says it when
    /// there is no rewrite.
    fn said(chunks: &[&str]) -> Vec<String> {
        let mut spoken = Spoken::default();
        let mut out = Vec::new();
        for chunk in chunks {
            out.extend(spoken.push(chunk));
        }
        match spoken.finish() {
            Ending::Spoken(rest) | Ending::Untagged(rest) => out.extend(rest),
        }
        out
    }

    /// Lines a teammate's model wrote that are not speech are left out of
    /// what a call says, by the fixed rule and never reworded; prose around
    /// them is said as written (the voice bench said "...at four. outcome:
    /// type: done" aloud).
    #[test]
    fn lines_that_are_not_speech_are_left_out_of_what_is_said() {
        for junk in [
            "outcome: type: done",
            "outcome:",
            "activity: thinking outcome:",
            "type: done",
            "tool_name: schedule",
            "requestId: 4f2a",
            "- state: failed",
            "</outcome>",
            "<channel|>",
            "<br/>",
            "https://example.com/pr/12",
            "<https://example.com/pr/12>",
            "[the PR](https://example.com/pr/12)",
            "`cargo test -p hotline-voice`",
            r#"{"type": "done"}"#,
            "outcome{type:call,message:Failed to send the note.,state:failed}",
            "$ make check",
        ] {
            assert!(not_speech(junk), "{junk}");
        }
        for speech in [
            "Okay, I've set a reminder to call the dentist at four.",
            "Note: the build passed on both machines.",
            "Two things: the build is green and the tests pass.",
            "Here's what I found: nothing yet.",
            "The meeting is at 4:30.",
            "It's on https://example.com if you want it.",
            "Shall I send it?",
            "Yes.",
            "3. Then we ship it.",
            "Two things:",
            "Status: green",
            "- Tests: 42 passed",
            "Total: 42 dollars",
            "**Status:** green",
        ] {
            assert!(!not_speech(speech), "{speech}");
        }
        // A person's terse answer is said whole, facts and all.
        assert_eq!(
            said(&[
                "<spoken>Here's where it stands.\nStatus: green\nTests: 42 passed\nTotal: 42 dollars</spoken>"
            ]),
            [
                "Here's where it stands.",
                "Status: green",
                "Tests: 42 passed",
                "Total: 42 dollars"
            ]
        );
        assert_eq!(
            said(&["Okay, I've set a reminder to call the dentist at four. outcome: type: done"]),
            ["Okay, I've set a reminder to call the dentist at four."]
        );
        assert_eq!(
            said(&["<spoken>It's done.\nstatus: ok\nhttps://example.com/x</spoken>"]),
            ["It's done."]
        );
        // A model's control token is markup: taken out, and the words kept
        // (the voice bench dropped "No invoices were found..." whole once).
        assert_eq!(
            said(&["No invoices were found in your inbox.<channel|>"]),
            ["No invoices were found in your inbox."]
        );
        assert_eq!(
            said(&[
                "I found that Dana is not a teammate in this room.\noutcome{type:<|\"|>call<|\"|>,message:<|\"|>Failed to send the note.<|\"|>,state:<|\"|>failed<|\"|>}"
            ]),
            ["I found that Dana is not a teammate in this room."]
        );
        let mut spoken = Spoken::streaming();
        let mut out = spoken.push("outcome:\n  type: done\n<channel|>\n");
        match spoken.finish() {
            Ending::Spoken(rest) | Ending::Untagged(rest) => out.extend(rest),
        }
        assert!(out.is_empty(), "{out:?}");
        assert!(
            spoken.withheld(),
            "nothing was left, so the call says it is in the chat"
        );
        let mut terse = Spoken::streaming();
        terse.push("Here's where it stands.\nStatus: green\n");
        terse.finish();
        assert!(
            !terse.withheld(),
            "nothing was left out, so nothing is pointed to"
        );
        let mut plain = Spoken::streaming();
        plain.push("It's done.");
        plain.finish();
        assert!(!plain.withheld());
    }

    /// What the chat is shown of a reply streamed in these chunks.
    fn shown(chunks: &[&str]) -> String {
        let mut shown = Shown::default();
        chunks.iter().map(|chunk| shown.push(chunk)).collect()
    }

    /// A reply one character at a time.
    fn by_char(reply: &str) -> Vec<String> {
        reply.chars().map(String::from).collect()
    }

    fn refs(chunks: &[String]) -> Vec<&str> {
        chunks.iter().map(String::as_str).collect()
    }

    #[test]
    fn the_contract_asks_for_both_versions() {
        for tag in ["<spoken>", "</spoken>", "<written>", "</written>"] {
            assert!(CONTRACT.contains(tag), "{tag}");
        }
    }

    #[test]
    fn only_the_spoken_version_is_said_and_only_the_written_one_shown() {
        let reply = "<spoken>The build is green. All 42 tests pass.</spoken>\n<written>| job | result |\n| --- | --- |\n| unit | ok |</written>";
        assert_eq!(
            said(&[reply]),
            ["The build is green.", "All 42 tests pass."]
        );
        assert_eq!(
            shown(&[reply]),
            "| job | result |\n| --- | --- |\n| unit | ok |"
        );
        assert_eq!(
            versions(reply),
            Versions {
                spoken: Some("The build is green. All 42 tests pass.".into()),
                written: "| job | result |\n| --- | --- |\n| unit | ok |".into(),
                lazy: None,
            }
        );
    }

    #[test]
    fn a_tag_split_across_chunks_at_any_offset_is_never_said_or_shown() {
        let written = "The diff:\n```rust\nfn main() {}\n```";
        for reply in [
            format!("<spoken>Yes, it's fixed now.</spoken>\n<written>{written}</written>"),
            format!("< Spoken >Yes, it's fixed now.</SPOKEN >\n\n<  written>{written}< / Written>"),
        ] {
            for split in 0..=reply.len() {
                let (head, tail) = reply.split_at(split);
                assert_eq!(
                    said(&[head, tail]),
                    ["Yes, it's fixed now."],
                    "{reply:?} at {split}"
                );
                assert_eq!(shown(&[head, tail]), written, "{reply:?} at {split}");
            }
            let chars = by_char(&reply);
            assert_eq!(said(&refs(&chars)), ["Yes, it's fixed now."]);
            assert_eq!(shown(&refs(&chars)), written);
            assert_eq!(versions(&reply).written, written);
            assert_eq!(
                versions(&reply).spoken.as_deref(),
                Some("Yes, it's fixed now.")
            );
        }
    }

    #[test]
    fn spoken_sentences_are_said_as_they_arrive() {
        let mut spoken = Spoken::default();
        assert_eq!(spoken.push("<spoken>It passed. "), ["It passed."]);
        assert_eq!(spoken.push("Two flaky"), [] as [String; 0]);
        assert_eq!(
            spoken.push(" ones retried. </spo"),
            ["Two flaky ones retried."]
        );
        assert_eq!(
            spoken.push("ken>\n<written>Everything else. And more.</written>"),
            [] as [String; 0]
        );
        assert_eq!(spoken.finish(), Ending::Spoken(Vec::new()));
    }

    #[test]
    fn an_unclosed_spoken_version_ends_where_the_written_one_begins() {
        let reply = "<spoken>Done, and it's merged. <written>Merged as **#42**.";
        assert_eq!(said(&[reply]), ["Done, and it's merged."]);
        assert_eq!(shown(&[reply]), "Merged as **#42**.");
        let both = versions(reply);
        assert_eq!(both.spoken.as_deref(), Some("Done, and it's merged."));
        assert_eq!(both.written, "Merged as **#42**.");
    }

    #[test]
    fn without_a_written_version_the_chat_shows_the_spoken_one() {
        for reply in ["<spoken>All done.</spoken>", "<spoken>All done.\n"] {
            assert_eq!(said(&[reply]), ["All done."]);
            assert_eq!(
                versions(reply),
                Versions {
                    spoken: Some("All done.".into()),
                    written: "All done.".into(),
                    lazy: None,
                }
            );
        }
        // Text after the spoken version that forgot its tag is the written one.
        let reply = "<spoken>Two fixes.</spoken>\nFirst, set the key. Then free the port.";
        assert_eq!(said(&[reply]), ["Two fixes."]);
        assert_eq!(
            versions(reply).written,
            "First, set the key. Then free the port."
        );
        assert_eq!(shown(&[reply]), "First, set the key. Then free the port.");
    }

    #[test]
    fn without_tags_only_the_opening_is_said_and_everything_is_shown() {
        for (reply, opening) in [
            (
                "Here's the fix:\n```rust\nlet x = 1;\n```\nIt compiles now.",
                vec!["Here's the fix:"],
            ),
            (
                "Results below.\n| test | result |\n|---|---|\n| unit | ok |\nAll good.",
                vec!["Results below."],
            ),
            (
                "One. Two. Three. Four. Five.",
                vec!["One.", "Two.", "Three."],
            ),
            ("Short answer.", vec!["Short answer."]),
            ("```\nonly code\n```", vec![]),
        ] {
            assert_eq!(said(&[reply]), opening, "{reply}");
            assert_eq!(said(&refs(&by_char(reply))), opening, "{reply}");
            assert_eq!(shown(&refs(&by_char(reply))), reply);
            assert_eq!(
                versions(reply),
                Versions {
                    spoken: None,
                    written: reply.into(),
                    lazy: None,
                }
            );
        }
    }

    #[test]
    fn a_line_before_the_tags_is_said_before_the_spoken_version_and_kept_with_it() {
        let mut spoken = Spoken::default();
        assert_eq!(spoken.push("Let me check. "), [] as [String; 0]);
        assert_eq!(
            spoken.push("<spoken>It's green.</spoken><written>Green: 42 of 42.</written>"),
            ["Let me check.", "It's green."]
        );
        let both = versions(
            "Let me check. <spoken>It's green.</spoken><written>Green: 42 of 42.</written>",
        );
        assert_eq!(both.spoken.as_deref(), Some("Let me check. It's green."));
        assert_eq!(both.written, "Green: 42 of 42.");
    }

    /// A reply that has not begun a spoken version says nothing as it
    /// streams, so a rewrite of it is never heard after its opening; its
    /// opening comes back when it ends.
    #[test]
    fn a_reply_without_a_spoken_version_is_held_and_its_opening_handed_back() {
        let mut spoken = Spoken::default();
        for chunk in [
            "The build fails for two reasons. ",
            "First, the key is missing. Second, the port is taken. ",
            "Third, a flaky test.\n```sh\ncargo test\n```\nThat's all.",
        ] {
            assert!(spoken.push(chunk).is_empty(), "{chunk}");
        }
        assert_eq!(
            spoken.finish(),
            Ending::Untagged(vec![
                "The build fails for two reasons.".into(),
                "First, the key is missing.".into(),
                "Second, the port is taken.".into(),
            ])
        );
        let mut spoken = Spoken::default();
        assert_eq!(spoken.push("<written>Four.</written>"), [] as [String; 0]);
        assert_eq!(spoken.finish(), Ending::Untagged(vec!["Four.".into()]));
    }

    #[test]
    fn only_one_short_line_without_a_spoken_version_is_said_as_written() {
        for line in [
            "Let me check the logs.",
            "On it. Running the tests now.",
            "  The build is green, all **42** checks pass.\n",
        ] {
            assert!(said_as_written(line), "{line:?}");
        }
        for reply in [
            "",
            "Here's the fix:\n```rust\nlet x = 1;\n```",
            "Run `cargo test` first.",
            "It's at https://ketch.run/docs.",
            "Two fixes:\n- set the key\n- free the port",
            "| test | result |",
            "One. Two. Three. Four.",
            &"word ".repeat(121),
        ] {
            assert!(!said_as_written(reply), "{reply:?}");
        }
    }

    #[test]
    fn the_spoken_version_is_said_whole_without_its_code() {
        assert_eq!(
            said(&[
                "<spoken>Run this:\n```sh\ncargo test\n```\nThen tell me. Then again. And once more.</spoken>"
            ]),
            [
                "Run this:",
                "Then tell me.",
                "Then again.",
                "And once more."
            ]
        );
        // The fallback's limit is for a reply written to be read.
        assert_eq!(
            said(&["<spoken>A. B. C. D. E.</spoken><written>F.</written>"]),
            ["A.", "B.", "C.", "D.", "E."]
        );
    }

    #[test]
    fn code_in_the_written_version_is_shown_as_written() {
        let written = "Use `Vec<String>`:\n```html\n<div><b>x</b></div>\n```\nThen check `a < b`.";
        let reply = format!("<spoken>Here's the fix.</spoken>\n<written>\n{written}\n</written>\n");
        assert_eq!(said(&[reply.as_str()]), ["Here's the fix."]);
        assert_eq!(said(&refs(&by_char(&reply))), ["Here's the fix."]);
        assert_eq!(versions(&reply).written, written);
        assert_eq!(shown(&refs(&by_char(&reply))).trim_end(), written);
    }

    #[test]
    fn text_that_only_looks_like_a_tag_is_kept() {
        let reply = "Use a <spokesperson> or <spoke> tag, a <b>bold</b> word and Vec<String>. Then a < b, <written-by> and <3. End <spo";
        assert_eq!(versions(reply).written, reply);
        assert_eq!(versions(reply).spoken, None);
        assert_eq!(
            shown(&refs(&by_char(reply))),
            reply.trim_end_matches("<spo")
        );
        assert_eq!(
            said(&refs(&by_char(reply))),
            [
                "Use a <spokesperson> or <spoke> tag, a <b>bold</b> word and Vec<String>.",
                "Then a < b, <written-by> and <3.",
                "End <spo"
            ]
        );
        // Tags inside the written version other than its end are stray.
        assert_eq!(
            versions("<spoken>Yes.</spoken><written>Wrap it in <spoken> tags.</written>").written,
            "Wrap it in  tags."
        );
    }

    #[test]
    fn a_stray_tag_in_a_typed_reply_is_never_shown() {
        assert_eq!(versions("Fixed.</written>").written, "Fixed.");
        assert_eq!(shown(&["Fixed.</wri", "tten>"]), "Fixed.");
        let typed = versions("<written>\nThe answer is 4.\n</written>");
        assert_eq!(typed.spoken, None);
        assert_eq!(typed.written, "The answer is 4.");
        assert_eq!(
            versions("On it.\n<written>Done.</written>").written,
            "On it.\n\nDone."
        );
    }

    #[test]
    fn a_written_version_that_carries_on_from_the_spoken_one_is_flagged() {
        let spoken = "The build fails because the key is missing.";
        for written in [
            "Also, the port is in use.",
            "**Additionally** the port is in use.",
            "Here's the rest: the port is in use.",
            "Here\u{2019}s the rest: the port.",
            "As I said, the key is missing.",
        ] {
            assert_eq!(
                lazy(spoken, written),
                Some("opens with a continuation word"),
                "{written}"
            );
        }
        assert_eq!(
            lazy(
                spoken,
                "The build fails because the API key is missing.\n\n1. Set `API_KEY`."
            ),
            Some("repeats the spoken version")
        );
        for written in [
            "The build fails for two reasons:\n1. **Missing API key.**",
            "Alsatian config is fine; the key is missing.",
            "Missing `API_KEY`. Set it in `.env` and the build passes.",
        ] {
            assert_eq!(lazy(spoken, written), None, "{written}");
        }
        // Too short to call a repeat.
        assert_eq!(lazy("Yes, done.", "Yes, done. The diff is below."), None);
        // Read from a reply, only when it wrote both versions.
        assert!(
            versions("<spoken>It's merged now.</spoken><written>Also: CI is green.</written>")
                .lazy
                .is_some()
        );
        assert_eq!(
            versions("<spoken>It's merged and the tests pass.</spoken>").lazy,
            None
        );
    }

    #[test]
    fn a_reply_is_counted_by_how_it_was_written() {
        for (reply, expected) in [
            (
                "<spoken>It's green.</spoken>\n<written>All 42 pass.</written>",
                Path::Both,
            ),
            (
                "Let me look. < Spoken >It's green.</SPOKEN><written>All 42 pass.",
                Path::Both,
            ),
            ("<spoken>It's green.</spoken>", Path::SpokenOnly),
            (
                "<spoken>Two fixes.</spoken>\nFirst, set the key.",
                Path::SpokenOnly,
            ),
            (
                "<spoken>Done, and merged. <written>Merged as **#42**.",
                Path::Unclosed,
            ),
            ("<spoken>All done.\n", Path::Unclosed),
            (
                "<spoken>Yes.</written><written>Yes, it's merged.</written>",
                Path::Unclosed,
            ),
            ("Here's the fix:\n```rust\nlet x = 1;\n```", Path::Untagged),
            ("<written>The answer is 4.</written>", Path::Untagged),
            (
                "<written>Four.</written><spoken>Four.</spoken>",
                Path::Untagged,
            ),
            ("Use a <spokesperson> or Vec<String>.", Path::Untagged),
            ("", Path::Untagged),
        ] {
            assert_eq!(path(reply), expected, "{reply:?}");
        }
        assert_eq!(
            [
                Path::Both,
                Path::SpokenOnly,
                Path::Unclosed,
                Path::Untagged,
                Path::Rewritten
            ]
            .map(Path::name),
            ["both", "spokenOnly", "unclosed", "untagged", "rewritten"]
        );
    }

    #[test]
    fn the_model_is_shown_both_versions_in_order() {
        assert_eq!(
            both("It's green.", "| job | ok |"),
            "<spoken>It's green.</spoken>\n<written>| job | ok |</written>"
        );
        let again = versions(&both("It's green.", "| job | ok |"));
        assert_eq!(again.spoken.as_deref(), Some("It's green."));
        assert_eq!(again.written, "| job | ok |");
    }

    #[test]
    fn speech_is_what_a_person_would_say_for_the_text() {
        for (written, spoken) in [
            (
                "Revenue hit $3.4B, up 12% -> a record.",
                "Revenue hit 3.4 billion dollars, up 12 percent to a record.",
            ),
            (
                "It costs $1 or €20, and £5M later.",
                "It costs 1 dollar or 20 euros, and 5 million pounds later.",
            ),
            ("It came to $1,250,000.", "It came to 1,250,000 dollars."),
            (
                "We have 10k users and $2.5 bn in the bank.",
                "We have 10 thousand users and 2.5 billion dollars in the bank.",
            ),
            ("See https://ketch.run/docs?x=1.", "See a link."),
            (
                "Read [the guide](https://example.com/guide) first.",
                "Read the guide first.",
            ),
            (
                "Run `cargo test` and **then** ship.",
                "Run cargo test and then ship.",
            ),
            ("## Summary", "Summary"),
            ("- The first item", "The first item"),
            ("2. The second step", "The second step"),
            (
                "Fixed in PR #42 => merged",
                "Fixed in PR number 42 to merged",
            ),
            (
                "It takes ~5 minutes & a coffee.",
                "It takes about 5 minutes and a coffee.",
            ),
            ("Check main.rs in v1.2.", "Check main.rs in v1.2."),
            ("```rust", ""),
        ] {
            assert_eq!(speech_text(written), spoken, "{written}");
        }
    }

    #[test]
    fn opening_clause_flushes_first_long_sentence_early_and_keeps_later_sentences_whole() {
        let mut spoken = Spoken::streaming();
        // Short lead-in must not flush early.
        assert_eq!(spoken.push("<spoken>Well, "), [] as [String; 0]);
        assert_eq!(spoken.push("I checked the branch, "), [] as [String; 0]);
        // Once >= 6 words and >= 32 chars pass a comma + space, the first clause flushes.
        assert_eq!(
            spoken.push("and looked at the voice pipeline, and "),
            ["Well, I checked the branch, and looked at the voice pipeline,"]
        );
        // The rest of sentence 1 waits for its full stop even across another comma.
        assert_eq!(
            spoken.push("after checking the logs, it is clean. "),
            ["and after checking the logs, it is clean."]
        );
        // Second sentence never splits on a comma, even when long.
        assert_eq!(
            spoken.push("Then I checked the second file in detail, and "),
            [] as [String; 0]
        );
        assert_eq!(
            spoken.push("nothing else broke.</spoken>"),
            ["Then I checked the second file in detail, and nothing else broke."]
        );
        assert_eq!(spoken.finish(), Ending::Spoken(Vec::new()));
    }

    #[test]
    fn opening_clause_skips_parentheticals_and_formatted_numbers() {
        let mut spoken = Spoken::streaming();
        assert_eq!(
            spoken.push(
                "<spoken>I found roughly 1, 2, 3, and 4, 5, 6 items (including the old ones, which "
            ),
            [] as [String; 0]
        );
        assert_eq!(
            spoken.push("we can delete) — and "),
            [
                "I found roughly 1, 2, 3, and 4, 5, 6 items (including the old ones, which we can delete) —"
            ]
        );
        assert_eq!(
            spoken.push("all of them look safe.</spoken>"),
            ["and all of them look safe."]
        );
    }

    #[test]
    fn contract_asks_for_coarse_scope_before_tools_and_defines_overrun_nudge() {
        assert!(CONTRACT.contains("a moment, a couple of minutes, or a while"));
        assert!(CONTRACT.contains("work in silence"));
        assert!(OVERRUN_NUDGE.contains("what's done and what's left"));
    }

    /// With the desk acknowledging, the turn is asked for no opening line of
    /// its own and told why; everything else it is asked is the same.
    #[test]
    fn an_acknowledged_turn_is_told_the_desk_opens_it_and_asked_for_no_opening() {
        let head = CONTRACT.split("Before a tool,").next().unwrap();
        assert!(ACKNOWLEDGED_CONTRACT.starts_with(head));
        assert!(!ACKNOWLEDGED_CONTRACT.contains("Before a tool"));
        assert!(!ACKNOWLEDGED_CONTRACT.contains("set expectations"));
        for rule in [
            "The desk will say a brief acknowledgement of this request aloud for you",
            "do not open with one of your own",
            "never refer to it",
            "Go straight to the work or the answer",
            "speak next when you have progress to report or the answer itself",
        ] {
            assert!(ACKNOWLEDGED_CONTRACT.contains(rule), "{rule}");
        }
    }
}
