use super::*;

const FRAME: u64 = 32;

/// Silero's frames: `voiced` from `from` to `to`, one decision per 32 ms,
/// each tick at the frame's end. Returns the marks with their kinds.
fn frames(e: &mut Endpointer, voiced: bool, from: u64, to: u64) -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut t = from;
    while t < to {
        if voiced {
            e.voice_on(t);
        } else if let Some(mark) = e.voice_off(t) {
            marks.push(mark);
        }
        if let Some(mark) = e.tick(t + FRAME) {
            marks.push(mark);
        }
        t += FRAME;
    }
    marks
}

/// A phone's reports: voice on at `from`, off at `to`, then the desk's timer
/// ticking at each deadline until `until`.
fn spoken(e: &mut Endpointer, from: u64, to: u64, until: u64) -> Vec<Mark> {
    let mut marks = Vec::new();
    e.voice_on(from);
    marks.extend(run_until(e, to));
    marks.extend(e.voice_off(to));
    marks.extend(run_until(e, until));
    marks
}

/// Ticks at each deadline the endpointer asks for, up to `until`.
fn run_until(e: &mut Endpointer, until: u64) -> Vec<Mark> {
    let mut marks = Vec::new();
    while let Some(due) = e.deadline().filter(|due| *due <= until) {
        marks.extend(e.tick(due));
    }
    marks
}

fn kinds(marks: &[Mark]) -> Vec<&'static str> {
    marks
        .iter()
        .map(|mark| match mark.kind {
            MarkKind::Start { .. } => "start",
            MarkKind::Provisional => "provisional",
            MarkKind::Resumed => "resumed",
            MarkKind::Commit { .. } => "commit",
        })
        .collect()
}

fn commit(marks: &[Mark]) -> Mark {
    *marks
        .iter()
        .find(|mark| matches!(mark.kind, MarkKind::Commit { .. }))
        .expect("a commit")
}

fn english() -> Endpointer {
    Endpointer::new(Mode::Call { english: true })
}

#[test]
fn a_finished_phrase_commits_550_ms_after_its_last_voiced_frame() {
    let mut e = english();
    let mut marks = frames(&mut e, true, 0, 960);
    e.words("Check the runners.");
    marks.extend(frames(&mut e, false, 960, 3000));
    assert_eq!(kinds(&marks), ["start", "provisional", "commit"]);
    let provisional = marks[1];
    // Silence is counted from the end of the last voiced frame, so each mark
    // lands within one frame of its number, never a VAD's hangover later.
    assert_eq!(provisional.last_voice, 960);
    assert!((PROVISIONAL_MS..PROVISIONAL_MS + FRAME).contains(&provisional.silence_ms()));
    let commit = commit(&marks);
    assert_eq!(commit.last_voice, 960);
    assert!((FINISHED_MS..FINISHED_MS + FRAME).contains(&commit.silence_ms()));
    assert_eq!(
        commit.kind,
        MarkKind::Commit {
            reason: Reason::Finished,
            window_ms: FINISHED_MS
        }
    );
    assert!(!e.in_turn());
}

#[test]
fn on_the_desks_own_timer_a_mark_lands_on_its_number() {
    let mut e = english();
    e.words("Ship it.");
    let marks = spoken(&mut e, 1000, 1700, 5000);
    assert_eq!(kinds(&marks), ["start", "provisional", "commit"]);
    assert_eq!(marks[1].at, 1700 + PROVISIONAL_MS);
    assert_eq!(commit(&marks).at, 1700 + FINISHED_MS);
}

#[test]
fn an_unfinished_phrase_waits_1200_ms() {
    let mut e = english();
    let mut marks = frames(&mut e, true, 0, 640);
    e.words("I want to");
    marks.extend(frames(&mut e, false, 640, 1150));
    assert_eq!(kinds(&marks), ["start", "provisional"], "no commit at 550");
    marks.extend(frames(&mut e, false, 1150, 3000));
    let commit = commit(&marks);
    assert!((UNFINISHED_MS..UNFINISHED_MS + FRAME).contains(&commit.silence_ms()));
    assert_eq!(
        commit.kind,
        MarkKind::Commit {
            reason: Reason::Unfinished,
            window_ms: UNFINISHED_MS
        }
    );
}

#[test]
fn a_turn_with_no_words_to_judge_waits_1200_ms() {
    let mut e = english();
    let marks = spoken(&mut e, 0, 800, 5000);
    assert_eq!(commit(&marks).silence_ms(), UNFINISHED_MS);
}

#[test]
fn speech_resuming_after_the_provisional_mark_is_resumed_and_never_committed() {
    let mut e = english();
    let mut marks = frames(&mut e, true, 0, 640);
    e.words("Can you look at the");
    // A 400 ms pause: provisional at 200, voice back at 400.
    marks.extend(frames(&mut e, false, 640, 1040));
    marks.extend(frames(&mut e, true, 1040, 1600));
    assert_eq!(kinds(&marks), ["start", "provisional", "resumed"]);
    let resumed = marks[2];
    assert_eq!(resumed.at, 1040, "stamped when the voice came back");
    assert_eq!(resumed.silence_ms(), 400, "the pause it ended");
    assert!(e.in_turn(), "one turn either side of the pause");
    // The turn goes on and commits from its new last voiced frame.
    e.words("Can you look at the build from this morning?");
    marks.extend(frames(&mut e, false, 1600, 3000));
    assert_eq!(
        kinds(&marks),
        ["start", "provisional", "resumed", "provisional", "commit"]
    );
    assert_eq!(commit(&marks).last_voice, 1600);
}

#[test]
fn a_finished_verdict_does_not_outlive_the_pause_it_was_made_in() {
    let mut e = english();
    let mut marks = frames(&mut e, true, 0, 640);
    e.words("Ship it now.");
    marks.extend(frames(&mut e, false, 640, 1000));
    // The person carries on, and no draft of the longer turn has come.
    marks.extend(frames(&mut e, true, 1000, 1600));
    marks.extend(frames(&mut e, false, 1600, 4000));
    assert_eq!(
        kinds(&marks),
        ["start", "provisional", "resumed", "provisional", "commit"]
    );
    let committed = commit(&marks);
    assert_eq!(committed.last_voice, 1600);
    assert!((UNFINISHED_MS..UNFINISHED_MS + FRAME).contains(&committed.silence_ms()));

    // Words that arrive while the voice is on are about that voice: kept.
    let mut e = english();
    e.voice_on(0);
    run_until(&mut e, 300);
    e.words("Ship it now.");
    let marks = spoken(&mut e, 300, 900, 3000);
    assert_eq!(commit(&marks).silence_ms(), FINISHED_MS);
}

#[test]
fn two_voiced_frames_resume_and_one_is_a_click() {
    let mut e = english();
    let mut marks = frames(&mut e, true, 0, 640);
    e.words("Ship it.");
    marks.extend(frames(&mut e, false, 640, 960));
    // One voiced frame: a click. The pause goes on from 640.
    marks.extend(frames(&mut e, true, 960, 992));
    marks.extend(frames(&mut e, false, 992, 2000));
    assert_eq!(kinds(&marks), ["start", "provisional", "commit"]);
    assert_eq!(commit(&marks).last_voice, 640);

    let mut e = english();
    let mut marks = frames(&mut e, true, 0, 640);
    marks.extend(frames(&mut e, false, 640, 960));
    // Two: the person carries on, said at the second frame's end.
    marks.extend(frames(&mut e, true, 960, 1024));
    assert_eq!(kinds(&marks), ["start", "provisional", "resumed"]);
}

#[test]
fn voice_resuming_before_the_provisional_mark_says_nothing() {
    let mut e = english();
    let mut marks = frames(&mut e, true, 0, 640);
    marks.extend(frames(&mut e, false, 640, 800));
    marks.extend(frames(&mut e, true, 800, 1200));
    assert_eq!(kinds(&marks), ["start"]);
}

#[test]
fn a_short_noise_never_opens_a_turn() {
    let mut e = english();
    let mut marks = frames(&mut e, true, 0, 96);
    marks.extend(frames(&mut e, false, 96, 3000));
    // Two noises far apart do not add up either.
    marks.extend(frames(&mut e, true, 3000, 3128));
    marks.extend(frames(&mut e, false, 3128, 6000));
    assert!(marks.is_empty(), "{marks:?}");
    assert!(!e.in_turn());
}

#[test]
fn a_backchannel_the_recognizer_heard_is_a_short_turn() {
    let mut e = english();
    e.words("Mm-hmm.");
    let marks = spoken(&mut e, 0, 150, 3000);
    assert_eq!(kinds(&marks), ["start", "provisional", "commit"]);
    assert_eq!(commit(&marks).silence_ms(), FINISHED_MS);
}

#[test]
fn dictation_waits_its_own_longer_pause_whatever_the_words() {
    let mut e = Endpointer::new(Mode::Dictation);
    e.words("Ship it.");
    let marks = spoken(&mut e, 0, 900, 1900);
    assert_eq!(kinds(&marks), ["start", "provisional"]);
    let marks = run_until(&mut e, 5000);
    assert_eq!(commit(&marks).silence_ms(), DICTATION_MS);
    assert_eq!(
        commit(&marks).kind,
        MarkKind::Commit {
            reason: Reason::Dictation,
            window_ms: DICTATION_MS
        }
    );
}

#[test]
fn another_language_keeps_the_longer_pause() {
    let mut e = Endpointer::new(Mode::Call { english: false });
    e.words("Ja.");
    let marks = spoken(&mut e, 0, 600, 5000);
    assert_eq!(commit(&marks).silence_ms(), UNFINISHED_MS);
}

#[test]
fn words_finished_during_the_pause_bring_the_commit_forward() {
    let mut e = english();
    e.words("Check the");
    let mut marks = spoken(&mut e, 0, 700, 1000);
    assert_eq!(kinds(&marks), ["start", "provisional"]);
    // The recognizer's last word lands 300 ms into the pause.
    e.words("Check the runners.");
    marks.extend(run_until(&mut e, 5000));
    assert_eq!(commit(&marks).at, 700 + FINISHED_MS);

    // Arriving after 550 ms of silence, they commit at once.
    let mut e = english();
    e.words("Check the");
    spoken(&mut e, 0, 700, 1400);
    e.words("Check the runners.");
    let late = e.tick(1400).expect("a commit");
    assert_eq!(late.at, 1400);
    assert_eq!(late.silence_ms(), 700);
}

#[test]
fn a_turn_ends_at_its_longest_and_the_voice_still_on_opens_the_next() {
    let mut e = english();
    e.voice_on(0);
    let marks = run_until(&mut e, MAX_TURN_MS);
    assert_eq!(kinds(&marks), ["start", "commit"]);
    assert_eq!(
        commit(&marks).kind,
        MarkKind::Commit {
            reason: Reason::Longest,
            window_ms: MAX_TURN_MS
        }
    );
    let next = run_until(&mut e, MAX_TURN_MS + 1000);
    assert_eq!(kinds(&next), ["start"]);
}

#[test]
fn words_let_a_short_answer_open_a_turn() {
    let mut e = english();
    e.words("Yes.");
    let marks = spoken(&mut e, 0, 80, 2000);
    assert_eq!(kinds(&marks), ["start", "provisional", "commit"]);
}

#[test]
fn a_committed_turn_leaves_nothing_behind_for_the_next() {
    let mut e = english();
    e.words("Ship it.");
    spoken(&mut e, 0, 600, 2000);
    // Next turn: no words yet, so the long pause again.
    let marks = spoken(&mut e, 3000, 3600, 6000);
    assert_eq!(commit(&marks).silence_ms(), UNFINISHED_MS);
}

/// The one sentence family the transcript rule cut off in all three voices
/// of the endpoint bench (`hes3` at 800 ms): "Remind me to call [pause] uh
/// [pause] Dana tomorrow." At the first pause the draft was four words not
/// ending on an open word, so the old rule called it finished.
#[test]
fn hes3_remind_me_to_call_is_not_finished_at_its_pauses() {
    assert!(!looks_complete("Remind me to call"));
    assert!(!looks_complete("Remind me to call."));
    assert!(!looks_complete("Remind me to call uh"));
    assert!(!looks_complete("Remind me to call uh."));
    assert!(looks_complete("Remind me to call uh Dana tomorrow."));

    let mut e = english();
    e.words("Remind me to call");
    let mut marks = spoken(&mut e, 0, 900, 900 + 800);
    e.words("Remind me to call uh");
    marks.extend(spoken(&mut e, 1700, 1900, 1900 + 800));
    e.words("Remind me to call uh Dana tomorrow.");
    marks.extend(spoken(&mut e, 2700, 3500, 6000));
    assert_eq!(
        kinds(&marks),
        [
            "start",
            "provisional",
            "resumed",
            "provisional",
            "resumed",
            "provisional",
            "commit"
        ]
    );
    assert_eq!(commit(&marks).last_voice, 3500);
}

#[test]
fn the_hesitant_bench_drafts_are_all_unfinished() {
    for draft in [
        "I want to",
        "I want to um",
        "Can you look at the",
        "So the thing is",
        "Remind me to call",
        "Remind me to call uh",
        "Open the",
        "Check my calendar and",
        "What was the name of that",
        "Okay so",
    ] {
        assert!(!looks_complete(draft), "{draft}");
    }
}

#[test]
fn a_draft_is_finished_when_it_ends_a_sentence_or_is_four_words_that_do_not_lead_on() {
    for complete in [
        "Thanks",
        "Nope",
        "Check the build",
        "Run the tests now",
        "What did Pork Chop say?",
        "Ship it.",
        "I want you to look at the failing test.",
        "Thank you.",
        "Mm-hmm.",
    ] {
        assert!(looks_complete(complete), "{complete}");
    }
    for incomplete in [
        "",
        "   ",
        "Okay",
        "Yeah",
        "What",
        "How",
        "So",
        "Well",
        "Wait",
        "Check",
        "Tell",
        "I want you to look at the failing test",
        "Can you run the tests",
        "Can you check the build and",
        "I wanted to ask about",
        "Wait so um",
        "Look at the",
        "Can you",
        "Open it,",
        "Wait —",
        "So...",
        "So…",
        // A recognizer that punctuates each segment: the stop is not the end.
        "I want to.",
        "Can you look at the.",
        "Check my calendar and.",
    ] {
        assert!(!looks_complete(incomplete), "{incomplete}");
    }
}

/// The whole-call bench cut "can you look at the?" at 550 ms: a draft that
/// ends on a word no sentence ends on, or on "to" and a verb, is unfinished
/// with a question mark or an exclamation mark too.
#[test]
fn a_question_mark_does_not_finish_a_draft_that_ends_where_no_sentence_ends() {
    for incomplete in [
        "can you look at the?",
        "Can you look at the?",
        "Check my calendar and?",
        "Remind me to call?",
        "Open the!",
        "Can you look at?",
        "What about the?",
    ] {
        assert!(!looks_complete(incomplete), "{incomplete}");
    }
    for complete in [
        "Can you look at the build?",
        "What did Pork Chop say?",
        "Is the build green?",
        "Stop!",
    ] {
        assert!(looks_complete(complete), "{complete}");
    }
}

/// A question that opens with what, who, whom, whose, which, where or how
/// may end on its preposition: it is finished at its question mark.
#[test]
fn a_question_that_strands_its_preposition_is_finished() {
    for complete in [
        "What is it for?",
        "Who is it from?",
        "What are you looking at?",
        "Which branch is it on?",
        "Where did that come from?",
        "How many are in?",
    ] {
        assert!(looks_complete(complete), "{complete}");
    }
    for incomplete in ["What is it for", "What is it for.", "Who is it from"] {
        assert!(!looks_complete(incomplete), "{incomplete}");
    }
}
