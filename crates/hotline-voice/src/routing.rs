//! What the desk decides about a turn on a call with a local front before
//! the small model sees it (design §8, "What the desk decides without the
//! model"). A small model's word is not enough for two things: on the voice
//! bench it said "I've stopped." with nothing stopped, and "I'll get that
//! done for you." to a "Yes." meant for the teammate. So a bare stop is sent
//! by the desk, and a short reply to the teammate's question or to a card
//! goes where it would go with no local front. Fixed rules on the words and
//! the call's state; never a model.

/// What the call knows when the person's words arrive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// Work is running for this call's teammate: the turn the call waits on
    /// (`Call::answering`, which `tell_teammate` sets and its steering keeps)
    /// or work queued behind another call. What a stop would end.
    pub working: bool,
    /// A card was said on the call and waits for the person's answer.
    pub card: bool,
    /// The last thing said on the call was the full teammate's and ended in
    /// a question.
    pub asked: bool,
}

/// Where a turn goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// The local front answers, as it would.
    Front,
    /// The words are only a stop: the desk sends it when work is running
    /// (`running`), and the front then speaks from what that did.
    Stop { running: bool },
    /// A short reply to the teammate or a card: the turn takes the path it
    /// would take with no local front.
    Core,
}

/// The most words a reply may have and still be a short answer to the
/// teammate's question or a card ("yes", "no, Tuesday", "okay, send it").
const SHORT_REPLY_WORDS: usize = 5;

/// The most words besides the stop phrase in a bare stop: "okay, stop",
/// "no, cancel that", "stop it please".
const STOP_OTHER_WORDS: usize = 2;

/// The stop phrases, as words.
const STOP_PHRASES: [&[&str]; 7] = [
    &["stop"],
    &["cancel"],
    &["never", "mind"],
    &["nevermind"],
    &["drop", "it"],
    &["forget", "it"],
    &["scrap", "that"],
];

/// The only other words a bare stop may carry. Closed, so that "cancel my
/// three o'clock" or "don't stop" is never taken for a stop: the object of
/// those is not the work, and they go to the front as before.
const STOP_FILLERS: [&str; 26] = [
    "ok",
    "okay",
    "alright",
    "please",
    "just",
    "actually",
    "wait",
    "hey",
    "oh",
    "no",
    "um",
    "uh",
    "yeah",
    "now",
    "right",
    "that",
    "it",
    "this",
    "everything",
    "all",
    "the",
    "work",
    "sorry",
    "so",
    "then",
    "there",
];

/// Where turn `words` goes, given what the call knows. A stop with work
/// running comes first: a card or a question from that work does not keep
/// the person from stopping it. Then a short reply to the teammate or a
/// card; then a stop with nothing running, which the front answers knowing
/// there is nothing to stop.
pub(crate) fn route(words: &str, facts: Facts) -> Route {
    let stop = bare_stop(words);
    if stop && facts.working {
        Route::Stop { running: true }
    } else if (facts.card || facts.asked) && short_reply(words) {
        Route::Core
    } else if stop {
        Route::Stop { running: false }
    } else {
        Route::Front
    }
}

/// The words as plain lower-case words, apostrophes kept ("don't").
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('\u{2019}', "'")
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .map(|word| word.trim_matches('\'').to_string())
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether the person's words are only a stop phrase with at most a couple
/// of filler words around it.
pub(crate) fn bare_stop(text: &str) -> bool {
    let words = words_of(text);
    let mut stops = 0;
    let mut others = 0;
    let mut at = 0;
    while at < words.len() {
        if let Some(phrase) = STOP_PHRASES.iter().find(|phrase| {
            words[at..].len() >= phrase.len()
                && phrase.iter().zip(&words[at..]).all(|(a, b)| *a == b)
        }) {
            stops += 1;
            at += phrase.len();
            continue;
        }
        if !STOP_FILLERS.contains(&words[at].as_str()) {
            return false;
        }
        others += 1;
        at += 1;
    }
    stops > 0 && others <= STOP_OTHER_WORDS
}

/// Whether the words are a short reply: a few words at most.
pub(crate) fn short_reply(text: &str) -> bool {
    let count = words_of(text).len();
    count > 0 && count <= SHORT_REPLY_WORDS
}

/// Whether a line said on the call ends in a question.
pub(crate) fn ends_in_question(said: &str) -> bool {
    said.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | '\u{201D}'))
        .ends_with('?')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_stop_is_a_stop_phrase_with_at_most_two_fillers() {
        for words in [
            "Stop.",
            "stop",
            "Cancel.",
            "Cancel that.",
            "No, cancel that.",
            "Never mind.",
            "Nevermind",
            "Never mind, drop it.",
            "Drop it.",
            "Forget it.",
            "Okay, scrap that.",
            "Stop it please.",
            "Stop, stop.",
            "Okay stop everything.",
            "Wait, stop!",
            "Stop the work.",
        ] {
            assert!(bare_stop(words), "{words}");
        }
        for words in [
            "",
            "Okay.",
            "Don't stop.",
            "Cancel my three o'clock.",
            "Cancel the meeting.",
            "Stop the build and the deploy.",
            "Please just stop that now okay",
            "Unstoppable build please.",
            "Drop the table in the draft too.",
            "Actually, never mind the last thing I said. Instead, summarize the threads.",
            "Stop by the shop.",
            "Forget about it",
        ] {
            assert!(!bare_stop(words), "{words}");
        }
    }

    #[test]
    fn a_short_reply_is_five_words_at_most() {
        for words in [
            "Yes.",
            "No.",
            "Okay.",
            "Yes, go ahead.",
            "No, make it Tuesday.",
        ] {
            assert!(short_reply(words), "{words}");
        }
        assert!(short_reply("Yes, send it to Sam."));
        assert!(!short_reply(""));
        assert!(!short_reply("Yes, and also send it to the whole team."));
    }

    #[test]
    fn a_stop_with_work_running_is_the_desks_whatever_else_is_waiting() {
        let working = Facts {
            working: true,
            ..Facts::default()
        };
        assert_eq!(route("Stop.", working), Route::Stop { running: true });
        assert_eq!(
            route(
                "Stop.",
                Facts {
                    card: true,
                    asked: true,
                    ..working
                }
            ),
            Route::Stop { running: true }
        );
        assert_eq!(
            route("Stop.", Facts::default()),
            Route::Stop { running: false }
        );
        assert_eq!(route("Fix the parser test.", working), Route::Front);
    }

    #[test]
    fn a_short_reply_to_the_teammate_or_a_card_goes_to_the_core() {
        for facts in [
            Facts {
                card: true,
                ..Facts::default()
            },
            Facts {
                asked: true,
                ..Facts::default()
            },
        ] {
            for words in ["Yes.", "No.", "Okay.", "Yes please.", "No, cancel that."] {
                assert_eq!(route(words, facts), Route::Core, "{words} {facts:?}");
            }
            assert_eq!(
                route(
                    "What's the weather like in Berlin this weekend, do you know?",
                    facts
                ),
                Route::Front
            );
        }
        assert_eq!(route("Yes.", Facts::default()), Route::Front);
    }

    #[test]
    fn a_question_is_a_line_ending_in_a_question_mark() {
        assert!(ends_in_question("Shall I send it to Sam?"));
        assert!(ends_in_question("Shall I send it?\" "));
        assert!(!ends_in_question("It's sent. Anything else?  Done."));
        assert!(!ends_in_question("The note is drafted."));
    }
}
