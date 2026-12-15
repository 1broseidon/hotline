//! What the turn's voice makes of what the agent sends. The narration in
//! these cases is the kind an agent actually produces, and the report says
//! the same words. No message text changes an answer here but one: a web
//! address, which is said at once.

use super::*;

fn says(id: &str, text: &str) -> Update {
    Update::Message {
        kind: MessageKind::Agent,
        id: id.into(),
        text: text.into(),
    }
}

fn calls(id: &str) -> Update {
    tool(id, "ls", "ls")
}

/// A call to a tool by the title and kind its driver gives it.
fn tool(id: &str, title: &str, kind: &str) -> Update {
    Update::ToolCall {
        call_id: id.into(),
        title: title.into(),
        kind: kind.into(),
    }
}

fn returns(id: &str) -> Update {
    Update::ToolResult {
        call_id: id.into(),
        ok: true,
        output: String::new(),
        images: Vec::new(),
    }
}

fn turn() -> Update {
    ended("end_turn")
}

fn ended(stop_reason: &str) -> Update {
    Update::Turn {
        stop_reason: stop_reason.into(),
        usage: None,
    }
}

fn kinds(updates: &[Update]) -> Vec<String> {
    updates
        .iter()
        .map(|update| match update {
            Update::Message {
                kind: MessageKind::Agent,
                text,
                ..
            } => format!("agent:{text}"),
            Update::Message {
                kind: MessageKind::Thought,
                text,
                ..
            } => format!("thought:{text}"),
            Update::ToolCall { call_id, .. } => format!("call:{call_id}"),
            Update::ToolResult { call_id, .. } => format!("result:{call_id}"),
            Update::Turn { .. } => "turn".into(),
            Update::Notice { text, .. } => format!("notice:{text}"),
            other => format!("{other:?}"),
        })
        .collect()
}

/// A turn the person waits on, as most are.
fn run(voice: &mut Voice, updates: Vec<Update>) -> Vec<String> {
    kinds(&steps(voice, updates, true))
}

/// A turn nobody waits on: a quiet one, a run, a job's firing.
fn run_unawaited(voice: &mut Voice, updates: Vec<Update>) -> Vec<String> {
    kinds(&steps(voice, updates, false))
}

fn steps(voice: &mut Voice, updates: Vec<Update>, awaited: bool) -> Vec<Update> {
    let mut out = Vec::new();
    for update in updates {
        out.extend(voice.step(update, awaited));
    }
    out
}

#[test]
fn the_acknowledgement_is_said_the_narration_is_thought_and_the_report_is_said() {
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![
            says("m1", "on it"),
            calls("c1"),
            returns("c1"),
            says("m2", "Found the file, editing it now."),
            calls("c2"),
            returns("c2"),
            says("m3", "Running the tests."),
            calls("c3"),
            returns("c3"),
            says("m4", "Done, all green."),
            turn(),
        ],
    );
    assert_eq!(
        out,
        [
            "agent:on it",
            "call:c1",
            "result:c1",
            "thought:Found the file, editing it now.",
            "call:c2",
            "result:c2",
            "thought:Running the tests.",
            "call:c3",
            "result:c3",
            "agent:Done, all green.",
            "turn",
        ]
    );
}

#[test]
fn the_same_words_are_chat_when_nothing_follows_them_and_thought_when_a_tool_does() {
    let line = "Done, all green.";
    let mut voice = Voice::new();
    let spoken = run(&mut voice, vec![calls("c1"), says("m1", line), turn()]);
    assert_eq!(spoken, ["call:c1", &format!("agent:{line}"), "turn"]);

    let mut voice = Voice::new();
    let demoted = run_unawaited(
        &mut voice,
        vec![calls("c1"), says("m1", line), calls("c2"), turn()],
    );
    assert_eq!(
        demoted,
        ["call:c1", &format!("thought:{line}"), "call:c2", "turn"]
    );
}

#[test]
fn an_answer_with_no_tool_is_said_at_once() {
    let mut voice = Voice::new();
    assert!(!voice.mutes_deltas());
    let out = run(&mut voice, vec![says("m1", "41, all .rs"), turn()]);
    assert_eq!(out, ["agent:41, all .rs", "turn"]);
}

#[test]
fn only_one_line_is_said_before_the_work_and_deltas_are_thinking_after_it() {
    let mut voice = Voice::new();
    let out = run(&mut voice, vec![says("m1", "on it")]);
    assert_eq!(out, ["agent:on it"]);
    assert!(
        voice.mutes_deltas(),
        "after the acknowledgement the window shows thinking"
    );
    let out = run(
        &mut voice,
        vec![says("m2", "Let me look at the config first."), calls("c1")],
    );
    assert_eq!(out, ["thought:Let me look at the config first.", "call:c1"]);
}

#[test]
fn a_held_line_waits_through_results_and_thoughts_and_is_said_before_a_card() {
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![
            calls("c1"),
            says("m1", "I need to push this."),
            returns("c1"),
            Update::Message {
                kind: MessageKind::Thought,
                id: "t1".into(),
                text: "checking".into(),
            },
        ],
    );
    assert_eq!(out, ["call:c1", "result:c1", "thought:checking"]);
    let out = run(
        &mut voice,
        vec![Update::Permission {
            request_id: "p1".into(),
            title: "Push to origin?".into(),
            options: Vec::new(),
        }],
    );
    assert_eq!(out[0], "agent:I need to push this.");
    assert!(out[1].starts_with("Permission"));
}

#[test]
fn a_turn_waiting_on_its_jobs_says_its_last_line_and_the_next_stretch_is_heard() {
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![
            says("m1", "on it"),
            calls("c1"),
            says("m2", "Handed that to a subagent; I'll report back."),
            Update::Parked,
        ],
    );
    assert_eq!(
        out,
        [
            "agent:on it",
            "call:c1",
            "agent:Handed that to a subagent; I'll report back.",
            "Parked",
        ]
    );
    assert!(
        !voice.mutes_deltas(),
        "an answer to the person while the job runs streams as speech"
    );
    let out = run(
        &mut voice,
        vec![says("m3", "Still running, about halfway."), Update::Parked],
    );
    assert_eq!(out, ["agent:Still running, about halfway.", "Parked"]);
    let out = run(
        &mut voice,
        vec![returns("c1"), says("m4", "It's done: three bugs."), turn()],
    );
    assert_eq!(out, ["result:c1", "agent:It's done: three bugs.", "turn"]);
}

#[test]
fn a_driver_that_stops_mid_turn_still_says_the_last_line() {
    let mut voice = Voice::new();
    let out = run(&mut voice, vec![calls("c1"), says("m1", "Almost there.")]);
    assert_eq!(out, ["call:c1"]);
    assert_eq!(kinds(&voice.finish(true)), ["agent:Almost there."]);
    assert!(!voice.mutes_deltas(), "the next turn starts fresh");
}

#[test]
fn a_turn_ends_the_hold_and_the_next_turn_may_acknowledge_again() {
    let mut voice = Voice::new();
    run_unawaited(&mut voice, vec![says("m1", "on it"), calls("c1"), turn()]);
    let out = run(
        &mut voice,
        vec![says("m2", "sure"), calls("c2"), says("m3", "done"), turn()],
    );
    assert_eq!(out, ["agent:sure", "call:c2", "agent:done", "turn"]);
}

/// The person asks something while the turn works: the answer that
/// follows is said even though more tool calls follow it and the turn
/// ends with nothing more, and narration after it is still thought.
#[test]
fn the_answer_to_a_line_said_mid_turn_is_said_whatever_follows_it() {
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![
            says("m1", "on it"),
            calls("c1"),
            returns("c1"),
            says("m2", "reading the logs"),
            calls("c2"),
        ],
    );
    assert_eq!(
        out,
        [
            "agent:on it",
            "call:c1",
            "result:c1",
            "thought:reading the logs",
            "call:c2"
        ]
    );
    voice.heard_person();
    let out = run(
        &mut voice,
        vec![
            returns("c2"),
            calls("c-look"),
            returns("c-look"),
            says("m3", "About halfway: the row is in, the pane is next."),
            calls("c3"),
            returns("c3"),
            says("m4", "now the pane"),
            calls("c4"),
            returns("c4"),
            turn(),
        ],
    );
    assert_eq!(
        out,
        [
            "result:c2",
            "call:c-look",
            "result:c-look",
            "agent:About halfway: the row is in, the pane is next.",
            "call:c3",
            "result:c3",
            "thought:now the pane",
            "call:c4",
            "result:c4",
            "turn",
        ]
    );
}

/// A line answered with a reaction, a tool call, leaves no message to
/// promote: the narration after it is thought as before.
#[test]
fn a_line_answered_with_a_reaction_leaves_no_stray_message() {
    let mut voice = Voice::new();
    run(&mut voice, vec![says("m1", "on it"), calls("c1")]);
    voice.heard_person();
    let out = run(
        &mut voice,
        vec![
            tool("react", "react", "react"),
            returns("react"),
            says("m2", "back to the build"),
            calls("c2"),
            returns("c2"),
            says("m3", "Built."),
            turn(),
        ],
    );
    assert_eq!(
        out,
        [
            "call:react",
            "result:react",
            "thought:back to the build",
            "call:c2",
            "result:c2",
            "agent:Built.",
            "turn"
        ]
    );
}

/// Copilot's sequence of 2026-12-15: the report, then `outcome` as the
/// house style asks, then a completion with nothing in it. The report is
/// the reply, however the agent names the tool.
#[test]
fn a_report_followed_by_its_outcome_is_the_reply() {
    for (title, kind) in [
        ("outcome", "outcome"),
        ("mcp__hotline__outcome", "mcp__hotline__outcome"),
        ("mcp__hotline__outcome", "other"),
        ("mcp.hotline.outcome", "mcp__hotline__outcome"),
    ] {
        let mut voice = Voice::new();
        let out = run(
            &mut voice,
            vec![
                says("m1", "On it."),
                calls("c1"),
                returns("c1"),
                says("m2", "Here is the draft reply."),
                tool("o1", title, kind),
                returns("o1"),
                turn(),
            ],
        );
        assert_eq!(
            out,
            [
                "agent:On it.",
                "call:c1",
                "result:c1",
                "call:o1",
                "result:o1",
                "agent:Here is the draft reply.",
                "turn",
            ],
            "{title} / {kind}"
        );
    }
}

/// `activity` keeps a line held, and the real work after it still makes
/// that line narration.
#[test]
fn a_line_before_activity_and_then_work_is_still_narration() {
    for (title, kind) in [
        ("activity", "activity"),
        ("mcp__hotline__activity", "mcp__hotline__activity"),
    ] {
        let mut voice = Voice::new();
        let out = run(
            &mut voice,
            vec![
                says("m1", "On it."),
                calls("c1"),
                says("m2", "Now the tests."),
                tool("a1", title, kind),
                returns("a1"),
                calls("c2"),
                returns("c2"),
                says("m3", "All green."),
                turn(),
            ],
        );
        assert_eq!(
            out,
            [
                "agent:On it.",
                "call:c1",
                "call:a1",
                "result:a1",
                "thought:Now the tests.",
                "call:c2",
                "result:c2",
                "agent:All green.",
                "turn",
            ],
            "{title}"
        );
    }
}

/// Saying what it is on is not the work: the opening line after it is
/// heard at once, as it streams, and a turn of nothing but bookkeeping
/// has nothing to answer for.
#[test]
fn bookkeeping_before_the_work_does_not_mute_the_opening_line() {
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![tool("a1", "mcp__hotline__activity", "other"), returns("a1")],
    );
    assert_eq!(out, ["call:a1", "result:a1"]);
    assert!(!voice.mutes_deltas(), "the opening line types as it comes");
    let out = run(
        &mut voice,
        vec![
            says("m1", "Looking now."),
            tool("o1", "outcome", "outcome"),
            turn(),
        ],
    );
    assert_eq!(out, ["agent:Looking now.", "call:o1", "turn"]);
}

/// Claude Code's sign-in of 2026-12-14: a message with the link, its
/// activity, then a tool that waits for the person to sign in. The link is
/// said the moment the message is whole, and only once.
#[test]
fn a_link_is_said_at_once_and_only_once() {
    let link = "Sign in here: https://github.com/login/device and enter ABCD-1234.";
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![
            says("m1", "Setting up the GitHub app."),
            calls("c1"),
            returns("c1"),
        ],
    );
    assert_eq!(out.len(), 3);
    assert!(
        voice.mutes_deltas(),
        "it streams as thinking, then lands whole"
    );
    let out = run(&mut voice, vec![says("m2", link)]);
    assert_eq!(out, [format!("agent:{link}")], "said before the wait");
    let out = run(
        &mut voice,
        vec![
            tool("a1", "mcp__hotline__activity", "mcp__hotline__activity"),
            returns("a1"),
            tool("w1", "mcp__github__watch", "other"),
            returns("w1"),
            says("m3", "Signed in."),
            turn(),
        ],
    );
    assert_eq!(
        out,
        [
            "call:a1",
            "result:a1",
            "call:w1",
            "result:w1",
            "agent:Signed in.",
            "turn"
        ]
    );
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![calls("c1"), says("m1", link), calls("w1"), turn()],
    );
    assert_eq!(
        out,
        ["call:c1", &format!("agent:{link}"), "call:w1", "turn"],
        "nothing is said again at the end"
    );
}

/// A turn that ends having demoted everything it said after its work says
/// its last line after all: once, under the thought's own id, so the fold
/// by id writes it where the thought was.
#[test]
fn a_turn_that_ends_after_narration_says_its_last_line_once() {
    let mut voice = Voice::new();
    let out = steps(
        &mut voice,
        vec![
            says("m1", "On it."),
            calls("c1"),
            says("m2", "Found it, fixing."),
            calls("c2"),
            returns("c2"),
            says("m3", "Fixed; here is the draft."),
            calls("c3"),
            returns("c3"),
            turn(),
        ],
        true,
    );
    assert_eq!(
        kinds(&out),
        [
            "agent:On it.",
            "call:c1",
            "thought:Found it, fixing.",
            "call:c2",
            "result:c2",
            "thought:Fixed; here is the draft.",
            "call:c3",
            "result:c3",
            "agent:Fixed; here is the draft.",
            "turn",
        ]
    );
    let ids: Vec<&str> = out
        .iter()
        .filter_map(|update| match update {
            Update::Message { id, text, .. } if text.starts_with("Fixed") => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, ["m3", "m3"], "the reply supersedes the thought");
}

/// A turn that worked and said nothing after leaves one quiet notice, and
/// never a second beside a driver's own word for it.
#[test]
fn a_turn_that_says_nothing_after_its_work_leaves_one_notice() {
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![says("m1", "On it."), calls("c1"), returns("c1"), turn()],
    );
    assert_eq!(
        out,
        [
            "agent:On it.",
            "call:c1",
            "result:c1",
            &format!("notice:{NO_REPLY}"),
            "turn"
        ]
    );
    let failed = "Stopped after a failed step and said nothing.";
    let out = run(
        &mut voice,
        vec![
            calls("c1"),
            returns("c1"),
            Update::Notice {
                level: NoticeLevel::Info,
                text: failed.into(),
            },
            turn(),
        ],
    );
    assert_eq!(
        out,
        ["call:c1", "result:c1", &format!("notice:{failed}"), "turn"]
    );
}

/// A turn nobody waits on, one the person stopped, and a driver that
/// stopped without a word keep their silence: no notice says they finished.
#[test]
fn silence_nobody_waits_on_or_that_was_cut_stays_silent() {
    let script = || vec![calls("c1"), says("m1", "Looking."), calls("c2")];
    let mut voice = Voice::new();
    let out = run_unawaited(&mut voice, [script(), vec![turn()]].concat());
    assert_eq!(out, ["call:c1", "thought:Looking.", "call:c2", "turn"]);

    let mut voice = Voice::new();
    let out = run(&mut voice, [script(), vec![ended("aborted")]].concat());
    assert_eq!(out, ["call:c1", "thought:Looking.", "call:c2", "turn"]);

    let mut voice = Voice::new();
    run(&mut voice, script());
    assert_eq!(kinds(&voice.finish(true)), ["agent:Looking."]);
    let mut voice = Voice::new();
    run(&mut voice, vec![calls("c1"), returns("c1")]);
    assert!(
        voice.finish(true).is_empty(),
        "no notice for a stopped driver"
    );
}

/// A card or a file in front of the person is said with the line that
/// introduces it, and answers the turn.
#[test]
fn a_tool_that_shows_the_person_something_says_the_line_before_it() {
    for (title, kind) in [
        ("request_credential", "request_credential"),
        ("mcp__hotline__ask_cookies", "other"),
        ("mcp__hotline__send_file", "mcp__hotline__send_file"),
    ] {
        let mut voice = Voice::new();
        let out = run(
            &mut voice,
            vec![
                calls("c1"),
                says("m1", "I need you to sign in to the bank."),
                tool("k1", title, kind),
                returns("k1"),
                turn(),
            ],
        );
        assert_eq!(
            out,
            [
                "call:c1",
                "agent:I need you to sign in to the bank.",
                "call:k1",
                "result:k1",
                "turn"
            ],
            "{title}"
        );
    }
}

/// A reaction keeps a held line held: a report then a reaction is still the
/// report.
#[test]
fn a_report_then_a_reaction_is_still_the_report() {
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![
            calls("c1"),
            says("m1", "Merged."),
            tool("r1", "mcp__hotline__react", "other"),
            turn(),
        ],
    );
    assert_eq!(out, ["call:c1", "call:r1", "agent:Merged.", "turn"]);
}

/// A turn that parks with nothing said since its work says its last line
/// at the park, and what it says after the wait is the next stretch's.
#[test]
fn a_turn_that_parks_after_narration_says_its_last_line_at_the_park() {
    let mut voice = Voice::new();
    let out = run(
        &mut voice,
        vec![
            calls("c1"),
            says("m1", "Two helpers are on it."),
            tool("s1", "subagent", "subagent"),
            Update::Parked,
        ],
    );
    assert_eq!(
        out,
        [
            "call:c1",
            "thought:Two helpers are on it.",
            "call:s1",
            "agent:Two helpers are on it.",
            "Parked"
        ]
    );
    let out = run_unawaited(&mut voice, vec![returns("s1"), turn()]);
    assert_eq!(out, ["result:s1", "turn"]);
}
