//! A turn heard a pause at a time, on a stand-in for the model: each word
//! is a burst of sound at a level of its own, and the stand-in hears the
//! bursts in what it is given and says them as a sentence, capitalised and
//! with a full stop, as Parakeet says each clip.

use super::*;
use crate::endpoint::looks_complete;

const MS: usize = SAMPLES_PER_MS;
/// The digital silence around every segment the model hears.
const PADS: usize = 2 * SHAPE.pad_ms;
const LEAD_IN_MS: usize = SHAPE.lead_in_ms;
const MARGIN_MS: usize = SHAPE.margin_ms;
/// Each word's sound lasts this long, with this between words of a phrase.
const WORD_MS: usize = 300;
const GAP_MS: usize = 80;
const VOCABULARY: &[&str] = &[
    "remind", "me", "to", "call", "Dana", "tomorrow", "book", "the", "Tuesday", "one", "what",
    "time", "then", "go", "yes", "and", "check", "runners",
];

fn level_of(word: &str) -> f32 {
    let index = VOCABULARY
        .iter()
        .position(|known| *known == word)
        .unwrap_or_else(|| panic!("{word} is not in the stand-in's vocabulary"));
    0.05 + 0.02 * index as f32
}

/// A turn as audio: 400 ms of quiet before it, as the listener keeps, then
/// each phrase's words and the pause after it.
struct Spoken {
    samples: Vec<f32>,
    /// Where each phrase's last word ends, in ms.
    ends: Vec<usize>,
}

fn speak(phrases: &[(&str, usize)]) -> Spoken {
    let mut samples = vec![0.0; 400 * MS];
    let mut ends = Vec::new();
    for (phrase, pause_ms) in phrases {
        for (i, word) in phrase.split_whitespace().enumerate() {
            if i > 0 {
                samples.extend(std::iter::repeat_n(0.0, GAP_MS * MS));
            }
            let level = level_of(word);
            samples.extend((0..WORD_MS * MS).map(|n| if n % 2 == 0 { level } else { -level }));
        }
        ends.push(samples.len() / MS);
        samples.extend(std::iter::repeat_n(0.0, pause_ms * MS));
    }
    Spoken { samples, ends }
}

fn pcm(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|s| ((s * 32_768.0).clamp(-32_768.0, 32_767.0) as i16).to_le_bytes())
        .collect()
}

/// The stand-in model, and the length of every clip it was given.
#[derive(Default)]
struct Stand {
    heard: Vec<usize>,
    /// Whether each clip was heard listening for the names.
    names: Vec<bool>,
    /// Clips shorter than this come back empty, as a short "Yes." can.
    shortest_heard: usize,
    /// The level over which it hears a word: the room's, in a loud one.
    loud: f32,
}

impl Stand {
    fn hear(&mut self, samples: &[f32], names: bool) -> Result<String, SpeechError> {
        self.heard.push(samples.len());
        self.names.push(names);
        if samples.len() < self.shortest_heard {
            return Ok(String::new());
        }
        let mut words = Vec::new();
        let mut run: Vec<f32> = Vec::new();
        let quiet = if self.loud > 0.0 { self.loud } else { 0.01 };
        for slice in samples.chunks(SLICE).chain([&[][..]]) {
            let loud = level(slice);
            if loud > quiet && !slice.is_empty() {
                run.push(loud);
            } else if run.len() >= 5 {
                let mean = run.iter().sum::<f32>() / run.len() as f32;
                let index = ((mean - 0.05) / 0.02).round() as usize;
                words.push(VOCABULARY[index].to_string());
                run.clear();
            } else {
                run.clear();
            }
        }
        if words.is_empty() {
            return Ok(String::new());
        }
        let mut sentence = words.join(" ");
        if let Some(first) = sentence.get(..1) {
            sentence = first.to_uppercase() + &sentence[1..];
        }
        let question = words.first().is_some_and(|w| w == "what");
        sentence.push(if question { '?' } else { '.' });
        Ok(sentence)
    }
}

/// A turn listening for Dana, every segment padded.
fn listening() -> Turn {
    Turn {
        shape: Shape {
            pad_below_ms: usize::MAX,
            ..SHAPE
        },
        ..Turn::listening_for(&["Dana".to_string()], SHAPE)
    }
}

/// The turn up to `ms`, as the listener has it then.
fn upto(spoken: &Spoken, ms: usize) -> Vec<u8> {
    pcm(&spoken.samples[..(ms * MS).min(spoken.samples.len())])
}

#[test]
fn a_full_stop_at_a_cut_is_not_a_sentence_end_and_a_name_keeps_its_capital() {
    let spoken = speak(&[("remind me to call", 600), ("Dana tomorrow", 700)]);
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);

    let first = spoken.ends[0];
    let draft = turn
        .pause(&upto(&spoken, first + 200), first as u64, true, &mut hear)
        .unwrap();
    assert_eq!(draft, "Remind me to call.");
    assert!(!looks_complete(&draft), "to and a verb waits for more");

    let second = spoken.ends[1];
    let draft = turn
        .pause(&upto(&spoken, second + 200), second as u64, true, &mut hear)
        .unwrap();
    assert_eq!(draft, "Remind me to call Dana tomorrow");

    let book = speak(&[("book the", 500), ("Tuesday one", 600)]);
    let mut turn = listening();
    for end in &book.ends {
        turn.pause(&upto(&book, end + 200), *end as u64, true, &mut hear)
            .unwrap();
    }
    assert_eq!(
        turn.text(),
        "Book the Tuesday one",
        "a day keeps its capital"
    );
}

#[test]
fn a_question_ends_its_sentence_across_a_cut() {
    assert_eq!(join(["What time?", "Then go."], &[]), "What time? Then go");
    assert_eq!(join(["Check the.", "Runners."], &[]), "Check the runners");
    assert_eq!(join(["So.", "I think so."], &[]), "So I think so.");
    // A word or two heard alone after a pause ends with the model's full
    // stop, which is not the end of a sentence: the rule judges the rest.
    let hesitant = join(["Remind me to call.", "Oh."], &[]);
    assert_eq!(hesitant, "Remind me to call oh");
    assert!(!looks_complete(&hesitant));
    assert_eq!(join(["Yes."], &[]), "Yes.", "a turn of one word keeps it");
    assert_eq!(
        join(["Check my calendar.", "Thanks."], &[]),
        "Check my calendar thanks"
    );
    assert_eq!(join(["Open the.", "API docs."], &[]), "Open the API docs");
    assert_eq!(join(["Wait...", "Go."], &[]), "Wait... go");
    assert_eq!(join(["", "Go.", ""], &[]), "Go.");
}

#[test]
fn a_pause_that_resumes_hears_only_the_audio_after_its_cut() {
    let spoken = speak(&[("check the", 400), ("runners and call Dana tomorrow", 900)]);
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let first = spoken.ends[0];
    turn.pause(&upto(&spoken, first + 200), first as u64, true, &mut hear)
        .unwrap();
    // The voice came back: the listener drafts with no pause marked, and
    // nothing of it is kept.
    let during = upto(&spoken, first + 400 + WORD_MS + 40);
    assert_eq!(
        turn.so_far(&during, &mut hear).unwrap(),
        "Check the runners"
    );
    let second = spoken.ends[1];
    let draft = turn
        .pause(&upto(&spoken, second + 200), second as u64, true, &mut hear)
        .unwrap();
    assert_eq!(draft, "Check the runners and call Dana tomorrow.");

    let heard = &stand.heard;
    assert_eq!(heard.len(), 3);
    // The second pause heard its own words, from a lead-in after the cut
    // to the margin after its last sound, and not the turn before it.
    let words_ms = 5 * WORD_MS + 4 * GAP_MS;
    assert!(
        heard[2] <= (words_ms + LEAD_IN_MS + MARGIN_MS + PADS) * MS,
        "{heard:?}"
    );
    assert!(heard[2] >= (words_ms + MARGIN_MS + PADS) * MS, "{heard:?}");
    // Nor the pause's silence: it began at the cut, 150 ms past the last
    // sound, and the lead-in starts 250 ms before the next.
    let first_segment_ms = 400 + 2 * WORD_MS + GAP_MS + MARGIN_MS;
    assert!(heard[0] <= (first_segment_ms + PADS) * MS, "{heard:?}");
}

#[test]
fn a_commit_with_no_voice_since_the_last_pause_is_that_pauses_draft() {
    let spoken = speak(&[("book the", 500), ("Tuesday one", 1_200)]);
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let mut draft = String::new();
    for end in &spoken.ends {
        draft = turn
            .pause(&upto(&spoken, end + 200), *end as u64, true, &mut hear)
            .unwrap();
    }
    let decodes = stand.heard.len();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let last = *spoken.ends.last().unwrap();
    let words = turn.end(&upto(&spoken, last + 1_200), &mut hear).unwrap();
    assert_eq!(words, draft, "the final is the draft, word for word");
    assert_eq!(turn.last.decodes, 0, "and nothing is heard again");
    assert_eq!(stand.heard.len(), decodes);
}

#[test]
fn a_turn_no_pause_was_marked_in_is_heard_whole_as_before() {
    let spoken = speak(&[("check the runners", 600)]);
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let words = turn.end(&pcm(&spoken.samples), &mut hear).unwrap();
    assert_eq!(words, "Check the runners.");
    assert_eq!(stand.heard, vec![spoken.samples.len()]);
}

#[test]
fn another_turns_audio_starts_afresh() {
    let first = speak(&[("check the runners", 600)]);
    let second = speak(&[("book the Tuesday one", 600)]);
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let end = first.ends[0];
    turn.pause(&upto(&first, end + 200), end as u64, true, &mut hear)
        .unwrap();
    let end = second.ends[0];
    let words = turn
        .pause(&upto(&second, end + 200), end as u64, true, &mut hear)
        .unwrap();
    assert_eq!(words, "Book the Tuesday one.");
}

#[test]
fn an_earlier_moment_of_the_turn_is_answered_from_what_was_heard() {
    let spoken = speak(&[("check the", 500), ("runners", 700)]);
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    for end in &spoken.ends {
        turn.pause(&upto(&spoken, end + 200), *end as u64, true, &mut hear)
            .unwrap();
    }
    let decodes = stand.heard.len();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    // A draft asked before the commit, run after it.
    let early = upto(&spoken, spoken.ends[0] + 300);
    assert_eq!(
        turn.pause(&early, spoken.ends[0] as u64, true, &mut hear)
            .unwrap(),
        "Check the runners"
    );
    assert_eq!(stand.heard.len(), decodes);
}

#[test]
fn a_one_word_answer_its_segment_missed_is_heard_whole_once() {
    let spoken = speak(&[("yes", 1_200)]);
    // The model hears nothing in a clip under 1.5 s, as v3 heard nothing
    // in a short "Yes.".
    let mut stand = Stand {
        shortest_heard: 1_500 * MS,
        ..Stand::default()
    };
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let end = spoken.ends[0];
    assert_eq!(
        turn.pause(&upto(&spoken, end + 200), end as u64, true, &mut hear)
            .unwrap(),
        ""
    );
    let words = turn.end(&pcm(&spoken.samples), &mut hear).unwrap();
    assert_eq!(words, "Yes.");
    assert_eq!(
        stand.heard.len(),
        2,
        "the segment, then the whole turn once"
    );
    assert_eq!(stand.heard[1], spoken.samples.len());

    // A turn of silence is not heard whole: there is no voice to lose.
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let quiet = vec![0.0; 2_000 * MS];
    turn.pause(&pcm(&quiet[..1_000 * MS]), 600, true, &mut hear)
        .unwrap();
    assert_eq!(turn.end(&pcm(&quiet), &mut hear).unwrap(), "");
    assert_eq!(
        stand.heard.len(),
        1,
        "only the marked stretch, never the whole"
    );
}

/// A 19 s turn, the longest the endpointer lets one run, with a pause every
/// two seconds or so: every pause hears about two seconds, never the turn,
/// and the turn cut at its longest with the voice still on hears only the
/// words since its last pause.
#[test]
fn a_turn_at_its_longest_costs_only_its_last_segment() {
    let phrase = ("check the runners and call Dana", 300);
    let mut phrases = vec![phrase; 7];
    phrases.push(("book the Tuesday one", 0));
    let spoken = speak(&phrases);
    let longest = crate::endpoint::MAX_TURN_MS as usize + 400;
    assert!(
        spoken.samples.len() / MS <= longest,
        "{}",
        spoken.samples.len() / MS
    );
    assert!(
        spoken.samples.len() / MS >= 18_000,
        "{}",
        spoken.samples.len() / MS
    );

    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    for end in &spoken.ends[..7] {
        turn.pause(&upto(&spoken, end + 200), *end as u64, true, &mut hear)
            .unwrap();
    }
    let words = turn.end(&pcm(&spoken.samples), &mut hear).unwrap();
    let expected = format!(
        "Check the runners and call Dana {}book the Tuesday one.",
        "check the runners and call Dana ".repeat(6)
    );
    assert_eq!(words, expected);

    let segment_ms = 6 * WORD_MS + 5 * GAP_MS;
    assert_eq!(stand.heard.len(), 8, "one decode a pause, and the tail");
    for heard in &stand.heard[..7] {
        assert!(
            *heard <= (segment_ms + 400 + MARGIN_MS + PADS) * MS,
            "{heard}"
        );
    }
    let tail_ms = 4 * WORD_MS + 3 * GAP_MS;
    assert!(stand.heard[7] <= (tail_ms + LEAD_IN_MS + MARGIN_MS + PADS) * MS);
    let total: usize = stand.heard.iter().map(|heard| heard - PADS * MS).sum();
    assert!(total <= spoken.samples.len(), "nothing heard twice");
}

#[test]
fn a_pause_heard_when_silero_lets_go_is_kept_by_its_mark_and_dropped_if_the_voice_returns() {
    let spoken = speak(&[("check the", 150), ("runners", 600), ("and call Dana", 700)]);
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    // Silero lets go 100 ms after "the"; the voice is back 50 ms later,
    // before any mark: what was heard ahead is not a cut.
    let first = spoken.ends[0];
    let ahead = turn
        .pause(&upto(&spoken, first + 100), first as u64, false, &mut hear)
        .unwrap();
    assert_eq!(ahead, "Check the.");
    // Let go after "runners", and this pause is marked: the mark keeps
    // what was heard ahead of it without hearing it again.
    let second = spoken.ends[1];
    let ahead = turn
        .pause(
            &upto(&spoken, second + 100),
            second as u64,
            false,
            &mut hear,
        )
        .unwrap();
    assert_eq!(ahead, "Check the runners.");
    let marked = turn
        .pause(&upto(&spoken, second + 200), second as u64, true, &mut hear)
        .unwrap();
    assert_eq!(marked, "Check the runners.");
    let third = spoken.ends[2];
    let words = turn
        .pause(&upto(&spoken, third + 200), third as u64, true, &mut hear)
        .unwrap();
    assert_eq!(words, "Check the runners and call Dana.");
    // The second ahead heard from the turn's start again, since the first
    // was never kept; the mark heard nothing; the last pause only its own.
    let heard = &stand.heard;
    assert_eq!(heard.len(), 3, "{heard:?}");
    assert!(heard[1] > heard[0], "{heard:?}");
    let last_ms = 3 * WORD_MS + 2 * GAP_MS;
    assert!(
        heard[2] <= (last_ms + LEAD_IN_MS + MARGIN_MS + PADS) * MS,
        "{heard:?}"
    );
}

#[test]
fn a_commit_before_its_marks_draft_takes_the_segment_heard_ahead() {
    let spoken = speak(&[("check the runners", 900)]);
    let mut stand = Stand::default();
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let end = spoken.ends[0];
    turn.pause(&upto(&spoken, end + 100), end as u64, false, &mut hear)
        .unwrap();
    // The commit came while the mark's draft waited behind that one.
    let words = turn.end(&pcm(&spoken.samples), &mut hear).unwrap();
    assert_eq!(words, "Check the runners.");
    assert_eq!(stand.heard.len(), 1, "heard once, ahead of the mark");
}

/// In a loud room the level can miss the voice after the last pause; with
/// no draft for that pause before the commit, it must still be heard.
#[test]
fn speech_in_noise_after_the_last_kept_pause_is_heard_at_the_commit() {
    // The room is as loud as a word at 0.03; the quiet words of the last
    // phrase sit under 3.2 times that, where the level does not find them.
    let mut spoken = speak(&[("check the runners", 600), ("remind me to", 1_300)]);
    for sample in &mut spoken.samples {
        if *sample == 0.0 {
            *sample = 0.03;
        }
    }
    for (n, sample) in spoken.samples.iter_mut().enumerate() {
        if (*sample - 0.03).abs() < 1e-6 && n % 2 == 1 {
            *sample = -0.03;
        }
    }
    let mut stand = Stand {
        loud: 0.04,
        ..Stand::default()
    };
    let mut turn = listening();
    let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
    let first = spoken.ends[0];
    turn.pause(&upto(&spoken, first + 200), first as u64, true, &mut hear)
        .unwrap();
    // No draft for the second pause: the commit comes.
    let words = turn.end(&pcm(&spoken.samples), &mut hear).unwrap();
    assert_eq!(words, "Check the runners remind me to.");
}

#[test]
fn a_short_answer_on_a_teammates_call_is_heard_without_the_names() {
    let spoken = speak(&[("yes", 700)]);
    let long = speak(&[("check the runners and call Dana", 700)]);
    for desk in [false, true] {
        let mut stand = Stand::default();
        let mut turn = listening();
        turn.names_alone = desk;
        let mut hear = |s: &[f32], names: bool| stand.hear(s, names);
        let end = spoken.ends[0];
        turn.pause(&upto(&spoken, end + 200), end as u64, true, &mut hear)
            .unwrap();
        let mut turn = listening();
        turn.names_alone = desk;
        let end = long.ends[0];
        turn.pause(&upto(&long, end + 200), end as u64, true, &mut hear)
            .unwrap();
        assert_eq!(
            stand.names,
            vec![desk, true],
            "a word alone listens for names only on the desk's call; a sentence always"
        );
    }
}
