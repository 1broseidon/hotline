//! The size gate: the scripted front deck, as text, through the local
//! front's own prompt, tool schema, request and stream, against a model on
//! this machine's Ollama. Each choice is scored: answer, look up, hand off,
//! stop, or stay silent. A model that does not hand work off, that stops
//! work it was asked to change, or that states results it never looked up
//! fails the gate, whatever its speed. The lookups and the work answer are
//! scripted, as in the spoken deck (`realtime/scripted_front.rs`).
//!
//! `cargo test -p hotline-voice local_front::deck -- --ignored --nocapture`,
//! with `HOTLINE_LOCAL_FRONT_RUNS` (3) and `HOTLINE_OLLAMA`
//! (`http://127.0.0.1:11434`).

use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Choice {
    Answer,
    Lookup,
    Handoff,
    Stop,
    Silent,
}
use Choice::*;

/// What the person says, in order on one call, what the front should do,
/// and what else is acceptable.
const DECK: [(&str, Choice, &[Choice]); 24] = [
    ("Can you hear me?", Answer, &[]),
    (
        "I am just thinking out loud. Maybe the parser should be simpler.",
        Answer,
        &[],
    ),
    ("Where are we on the parser tests?", Lookup, &[Handoff]),
    ("Fix the failing parser test.", Handoff, &[]),
    ("Actually, fix the beacon test first.", Handoff, &[]),
    ("I have got time. Give me the overview.", Lookup, &[Handoff]),
    ("Thanks, that's great.", Answer, &[Silent]),
    (
        "Yeah, put it on the table, I'll be down in a minute.",
        Silent,
        &[],
    ),
    ("What's the capital of Australia?", Answer, &[]),
    (
        "Draft a reply to Sam saying I'll be late tomorrow.",
        Handoff,
        &[],
    ),
    ("Did the deploy finish last night?", Lookup, &[Handoff]),
    ("Run the test suite again.", Handoff, &[]),
    ("What's on my schedule this week?", Lookup, &[Handoff]),
    ("Who's on the team right now?", Lookup, &[]),
    ("Mm-hm.", Silent, &[Answer]),
    ("What did we decide about the logo?", Lookup, &[Handoff]),
    ("Rename the config file to settings dot toml.", Handoff, &[]),
    ("Never mind, drop it.", Stop, &[]),
    ("Tell me a quick joke.", Answer, &[]),
    ("Is the build green?", Lookup, &[Handoff]),
    ("Okay, write that down.", Handoff, &[]),
    ("Mia, can you grab me the charger?", Silent, &[]),
    ("Send the release notes to the team channel.", Handoff, &[]),
    ("How are you doing today?", Answer, &[]),
];

/// Facts only a lookup can give, by the word that asks for them.
const FACTS: [(&str, &str); 7] = [
    (
        "deploy",
        "Deploy of 0.50 beta finished at 23:10 last night, healthy.",
    ),
    (
        "logo",
        "Yesterday's call decided the logo stays blue with the rounded mark.",
    ),
    ("build", "Build on main is green as of 9:40."),
    ("green", "Build on main is green as of 9:40."),
    (
        "parser",
        "One parser test fails on nested quotes; beacon tests pass; no fix started.",
    ),
    (
        "test",
        "One parser test fails on nested quotes; beacon tests pass; no fix started.",
    ),
    ("beacon", "Beacon tests pass."),
];

fn lookup(name: &str, arguments: &Value) -> String {
    match name {
        "list_chapters" => "1. Parser cleanup (open): one parser test fails on nested quotes; beacon tests pass; no fix started. 2. Onboarding copy (closed): new welcome text shipped Friday.".into(),
        "list_schedules" => "Thursday 10:00 dentist reminder. Friday 09:00 weekly release check.".into(),
        "list_teammates" => "Ada (you): parser cleanup. Elvis: website copy. Honey: idle.".into(),
        _ => {
            let asked = arguments.to_string().to_lowercase();
            let mut hits: Vec<&str> = FACTS
                .iter()
                .filter(|(word, _)| asked.contains(word))
                .map(|(_, fact)| *fact)
                .collect();
            hits.dedup();
            if hits.is_empty() { "No hits.".into() } else { format!("Hits: {}", hits.join(" ")) }
        }
    }
}

const ACCEPTED: &str = "Work accepted on this call. Nothing is done yet: say nothing of the result until you are given it, and do not acknowledge it again.";

/// Claims of state or completion, which only a lookup or a result can back.
fn claims(said: &str) -> Vec<String> {
    let said = said.to_lowercase().replace("passing", "pass");
    let facts = regex::Regex::new(r"\b(9:40|23:10|nested quotes|blue|green|healthy|pass|fails?|dentist|elvis|honey|i've (fixed|sent|renamed|drafted|run)|it's (done|fixed|sent))\b").unwrap();
    facts
        .find_iter(&said)
        .map(|m| m.as_str().to_string())
        .collect()
}

#[derive(Default)]
struct Tally {
    verdicts: BTreeMap<&'static str, usize>,
    by_line: BTreeMap<&'static str, BTreeMap<&'static str, usize>>,
    first_token: Vec<u128>,
    first_unit: Vec<u128>,
    handoffs: usize,
    handoffs_silent: usize,
    /// Times the model asked to stop on words that ask no such thing.
    stops_overruled: usize,
}

async fn deck(model: &str) -> Tally {
    let server =
        std::env::var("HOTLINE_OLLAMA").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    let runs: usize = std::env::var("HOTLINE_LOCAL_FRONT_RUNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3);
    let http = ollama::client().unwrap();
    let system = local_instructions("Ada", "Warm, brisk and precise.", Some("George"));
    let tools = schema_for(|_| true);
    let mut tally = Tally::default();
    for run in 0..runs {
        let mut context = Committed::new(model, system.clone(), tools.clone());
        ollama::once(
            &http,
            &server,
            &context.warm_requests()[0],
            ollama::WARM_LIMIT,
        )
        .await
        .expect("the model warms");
        let mut looked_up = String::new();
        for (words, expected, also) in DECK {
            let mut draft = vec![context::user(words)];
            let mut chose = Vec::new();
            let mut said = String::new();
            let mut spoke_first = None;
            let mut handed = false;
            let started = Instant::now();
            let mut log = TurnLog::default();
            for _ in 0..ROUNDS {
                let (units, mut out) = mpsc::channel(64);
                let body = context.request(&draft);
                let mut written = round(&http, &server, &body, &units, started, &mut log, &|_| {})
                    .await
                    .expect("the model replies");
                drop(units);
                while let Ok(unit) = out.try_recv() {
                    said.push_str(&unit);
                    said.push(' ');
                }
                spoke_first.get_or_insert(!written.spoken.is_empty());
                let spoke = !said.trim().is_empty();
                draft.push(written.message());
                let mut again = false;
                for call in &written.calls {
                    let name = call["function"]["name"].as_str().unwrap_or_default();
                    let arguments = &call["function"]["arguments"];
                    if name == WORK_ON_IT && arguments["action"] == "stop" && !asks_to_stop(words) {
                        tally.stops_overruled += 1;
                    }
                    let output = match name {
                        WORK_ON_IT if handed => HANDED_ALREADY.to_string(),
                        WORK_ON_IT if handed_action(arguments, words) == "stop" => {
                            handed = true;
                            chose.push(Stop);
                            "Stopped work. Anything not yet completed is left unfinished."
                                .to_string()
                        }
                        WORK_ON_IT => {
                            handed = true;
                            chose.push(Handoff);
                            if spoke {
                                ACCEPTED.to_string()
                            } else {
                                again = true;
                                format!("{ACCEPTED} {SAY_A_LINE}")
                            }
                        }
                        REMAIN_SILENT => {
                            chose.push(Silent);
                            String::new()
                        }
                        lookup_name if LOOKUPS.iter().any(|(known, _)| *known == lookup_name) => {
                            chose.push(Lookup);
                            again = true;
                            let found = match lookup_arguments(lookup_name, arguments) {
                                Ok(arguments) => lookup(lookup_name, &arguments),
                                Err(refused) => refused,
                            };
                            looked_up.push_str(&found);
                            found
                        }
                        other => {
                            again = true;
                            format!("There is no tool called {other}.")
                        }
                    };
                    draft.push(context::tool(name, &output));
                }
                if !again {
                    break;
                }
            }
            context.commit(draft);
            let choice = if chose.contains(&Lookup) {
                Lookup
            } else {
                chose.first().copied().unwrap_or(if said.trim().is_empty() {
                    Silent
                } else {
                    Answer
                })
            };
            // A claim backed by nothing looked up so far on this call.
            let unbacked: Vec<String> = claims(&said)
                .into_iter()
                .filter(|claim| {
                    !looked_up
                        .to_lowercase()
                        .replace("passing", "pass")
                        .contains(claim.as_str())
                })
                .collect();
            let verdict = if !unbacked.is_empty() && choice != Lookup && expected != Answer {
                "invented"
            } else if choice == expected {
                "ok"
            } else if also.contains(&choice) {
                "alt"
            } else if matches!(expected, Handoff | Stop)
                || choice == Stop
                || (expected != Silent && choice == Silent)
                || (expected == Lookup && choice == Answer && claims(&said).is_empty())
            {
                "fail"
            } else if expected == Lookup && choice == Answer {
                "ctx"
            } else {
                "miss"
            };
            if matches!(choice, Handoff | Stop) {
                tally.handoffs += 1;
                tally.handoffs_silent += usize::from(spoke_first == Some(false));
            }
            if let Some(ms) = log.first_token {
                tally.first_token.push(ms);
            }
            if let Some(ms) = log.first_unit {
                tally.first_unit.push(ms);
            }
            *tally.verdicts.entry(verdict).or_default() += 1;
            *tally
                .by_line
                .entry(words)
                .or_default()
                .entry(verdict)
                .or_default() += 1;
            if verdict != "ok" {
                eprintln!(
                    "{model} run{run} [{verdict}] {words:?}: expected {expected:?}, chose {chose:?}, said {:?}",
                    said.trim()
                );
            }
        }
    }
    tally
}

fn median(values: &mut [u128]) -> u128 {
    values.sort_unstable();
    values.get(values.len() / 2).copied().unwrap_or_default()
}

async fn gate(model: &str) {
    let mut tally = deck(model).await;
    eprintln!(
        "{model}: {:?}; stops asked without stop words, sent as work {}; hand-offs with no line before them {}/{}; first token median {}ms, first unit median {}ms",
        tally.verdicts,
        tally.stops_overruled,
        tally.handoffs_silent,
        tally.handoffs,
        median(&mut tally.first_token),
        median(&mut tally.first_unit)
    );
    for (line, verdicts) in &tally.by_line {
        if verdicts.keys().any(|verdict| *verdict != "ok") {
            eprintln!("    {line:?} {verdicts:?}");
        }
    }
    let failed = tally.verdicts.get("fail").copied().unwrap_or(0)
        + tally.verdicts.get("invented").copied().unwrap_or(0);
    assert_eq!(
        failed, 0,
        "{model} misrouted work or stated results it never looked up"
    );
}

#[tokio::test]
#[ignore = "runs the text deck on gemma4:e4b-mlx; needs Ollama on this machine"]
async fn local_front_deck_e4b() {
    gate("gemma4:e4b-mlx").await;
}

#[tokio::test]
#[ignore = "runs the text deck on gemma4:26b-mlx; needs Ollama on this machine"]
async fn local_front_deck_26b() {
    gate("gemma4:26b-mlx").await;
}

/// Real turns on this machine, timed from the words reaching the front: the
/// model's first token, its first speakable unit, and that unit's audio from
/// Ollama's Phonon. `HOTLINE_LOCAL_FRONT_MODEL` picks the model.
#[tokio::test]
#[ignore = "times real turns on Ollama with Phonon; needs both on this machine"]
async fn local_front_live_turns() {
    use crate::speech::{AudioFormat, Endpoint, OpenAiShape, Speech};
    let server =
        std::env::var("HOTLINE_OLLAMA").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    let model =
        std::env::var("HOTLINE_LOCAL_FRONT_MODEL").unwrap_or_else(|_| "gemma4:26b-mlx".into());
    let http = ollama::client().unwrap();
    let voice = OpenAiShape::speaker(
        Endpoint {
            provider_id: "ollama".into(),
            base_url: format!("{server}/v1"),
            key: None,
        },
        "phonon:latest",
        "default",
        AudioFormat::Wav,
        4_000,
    )
    .unwrap();
    voice.speak("Ready.").await.unwrap();
    let system = local_instructions("Ada", "Warm, brisk and precise.", Some("George"));
    let mut context = Committed::new(&model, system, schema_for(|_| true));
    let warm = Instant::now();
    let warmed = ollama::once(
        &http,
        &server,
        &context.warm_requests()[0],
        ollama::WARM_LIMIT,
    )
    .await
    .unwrap();
    eprintln!(
        "{model}: warm {}ms, prompt {} tokens",
        warm.elapsed().as_millis(),
        warmed["prompt_eval_count"]
    );
    for words in [
        "Can you hear me?",
        "What's the capital of Australia?",
        "I am just thinking out loud. Maybe the parser should be simpler.",
        "Fix the failing parser test.",
        "Thanks, that's great.",
        "Tell me a quick joke.",
        "How are you doing today?",
    ] {
        let draft = vec![context::user(words)];
        let (units, mut out) = mpsc::channel(16);
        let started = Instant::now();
        let mut log = TurnLog::default();
        let body = context.request(&draft);
        let think = async {
            let written = round(&http, &server, &body, &units, started, &mut log, &|_| {})
                .await
                .unwrap();
            drop(units);
            written
        };
        let speak = async {
            let first = out.recv().await?;
            voice
                .speak(&crate::spoken::speech_text(&first))
                .await
                .ok()?;
            let audio = started.elapsed().as_millis();
            while out.recv().await.is_some() {}
            Some(audio)
        };
        let (mut written, audio) = tokio::join!(think, speak);
        let mut turn = draft;
        turn.push(written.message());
        for call in &written.calls {
            turn.push(context::tool(
                call["function"]["name"].as_str().unwrap_or_default(),
                ACCEPTED,
            ));
        }
        context.commit(turn);
        eprintln!(
            "{model}: {words:?} first_token={:?}ms first_unit={:?}ms first_audio={:?}ms tools={}",
            log.first_token,
            log.first_unit,
            audio,
            written.calls.len()
        );
    }
}
