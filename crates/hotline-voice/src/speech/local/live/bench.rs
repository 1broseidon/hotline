//! The live decode bench: recorded clips replayed through Silero, the
//! endpointer and the desk's model as a Turn by turn call hears them, once
//! as the turn was heard before (whole, at every pause and again at the
//! commit) and once a pause at a time ([`Turn`]). Opt-in, and slow: it
//! plays the clips in real time.
//!
//! ```text
//! HOTLINE_SPEECH_ROOT=~/Projects/scratch/voice-bench \
//! HOTLINE_LIVE_BENCH_CLIPS=~/Projects/scratch/voice-local \
//! cargo test -p hotline-voice --lib live::bench -- --ignored --nocapture
//! ```
//!
//! | variable | default | what |
//! |---|---|---|
//! | `HOTLINE_SPEECH_ROOT` | none | a root whose `speech-models/` holds the models (never the desk's own) |
//! | `HOTLINE_LIVE_BENCH_CLIPS` | none | the directory holding `stt/clips`, `tts-endpoint/clips` and `short-answers` |
//! | `HOTLINE_LIVE_BENCH_MODELS` | both Parakeets | model ids, comma separated |
//! | `HOTLINE_LIVE_BENCH_SET` | `script` | `script` (the voice bench's 30 turns), `long`, `short` (one-word answers, clean and in room noise) or `all` |
//! | `HOTLINE_LIVE_BENCH_PACE` | `realtime` | `realtime`, or `fast`: each decode alone, for its cost |
//! | `HOTLINE_LIVE_BENCH_METHODS` | `whole,pauses,ahead` | which ways of hearing to replay |
//! | `HOTLINE_LIVE_BENCH_CALL` | `direct` | `desk`: a desk call, where a name said alone is a turn |
//! | `HOTLINE_LIVE_BENCH_ONLY` | all | only the clips whose name holds this |
//! | `HOTLINE_LIVE_BENCH_DEBUG` | off | set: print each clip's marks and decodes |
//! | `HOTLINE_LIVE_BENCH_SHAPE` | the model's ([`Shape::for_model`]) | `lead,margin,pad,pad_below` ms, to try another cut |
//!
//! Every time is ms after the endpointer's mark: `draft` after the
//! provisional mark of the pause that committed (what speculation waits
//! for), `final` after the commit. Word error rates are against the
//! clip's script and against the same audio heard whole at once.

use super::*;
use crate::endpoint::{Endpointer, MarkKind, Mode};
use crate::speech::local::{Installed, chosen, recognize};
use crate::vad::{FRAME_SAMPLES, Vad, Voice};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The voice bench's thirty turns (`voice_bench/script.json`).
const SCRIPT: &[&str] = &[
    "stt/clips/say01.wav",
    "stt/clips/say00.wav",
    "stt/clips/say02.wav",
    "stt/clips/say13.wav",
    "tts-endpoint/clips/Samantha-fin0.raw",
    "stt/clips/say03.wav",
    "tts-endpoint/clips/Daniel-hes0-p400.raw",
    "stt/clips/say04.wav",
    "tts-endpoint/clips/Karen-fin1.raw",
    "stt/clips/say05.wav",
    "tts-endpoint/clips/Samantha-hes1-p800.raw",
    "stt/clips/say09.wav",
    "tts-endpoint/clips/Daniel-fin4.raw",
    "stt/clips/say06.wav",
    "tts-endpoint/clips/Karen-hes2-p400.raw",
    "stt/clips/say11.wav",
    "tts-endpoint/clips/Samantha-fin6.raw",
    "stt/clips/say07.wav",
    "tts-endpoint/clips/Daniel-hes5-p800.raw",
    "stt/clips/say08.wav",
    "tts-endpoint/clips/Karen-fin3.raw",
    "stt/clips/say10.wav",
    "tts-endpoint/clips/Samantha-hes6-p400.raw",
    "stt/clips/say12.wav",
    "tts-endpoint/clips/Daniel-fin5.raw",
    "stt/clips/say14.wav",
    "tts-endpoint/clips/Karen-hes7-p800.raw",
    "tts-endpoint/clips/Samantha-fin2.raw",
    "tts-endpoint/clips/Daniel-hes4-p400.raw",
    "tts-endpoint/clips/Karen-fin0.raw",
];

/// Longer turns, laid end to end with half a second between: up to and
/// past the endpointer's 19 s.
const LONG: &[&[&str]] = &[
    &[
        "tts-endpoint/clips/Daniel-hes2-p800.raw",
        "tts-endpoint/clips/Karen-hes5-p400.raw",
        "tts-endpoint/clips/Samantha-hes6-p800.raw",
    ],
    &["stt/clips/say12.wav", "stt/clips/say13.wav"],
    &[
        "stt/clips/say10.wav",
        "stt/clips/say05.wav",
        "stt/clips/say13.wav",
    ],
    &["stt/clips/phonon1.wav", "stt/clips/say08.wav"],
    &["stt/clips/say14.wav", "stt/clips/say07.wav"],
];

/// Names a call listens for, as a desk passes its teammates' and the
/// person's: Dana is in the clips, after a pause in `hes3`.
const NAMES: &[&str] = &["Dana", "George", "Fritz", "Honey"];

const LEAD_MS: usize = 600;
const TAIL_MS: usize = 1_600;
const PREROLL_BYTES: usize = 400 * 32;
const TURN_BYTES: usize = 640_000;

struct Clip {
    name: String,
    samples: Vec<f32>,
    reference: String,
    /// The room around it: the noise a noisy clip starts with, looped.
    room: Vec<f32>,
}

fn read(dir: &Path, path: &str) -> Vec<f32> {
    let bytes = std::fs::read(dir.join(path)).unwrap_or_else(|_| panic!("{path}"));
    let extension = Path::new(path)
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase());
    if extension.as_deref() == Some("pcm") {
        return to_samples(&bytes);
    }
    if extension.as_deref() == Some("raw") {
        let samples: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        // The endpoint clips end in three seconds of quiet; the bench adds its own.
        let end = samples.len().saturating_sub(2_800 * 16);
        samples[..end].to_vec()
    } else {
        let (rate, pcm) = crate::speech::wav::mono_pcm16(&bytes).expect("a mono PCM16 WAV");
        assert_eq!(rate, 16_000, "{path}");
        to_samples(pcm)
    }
}

fn references(dir: &Path) -> HashMap<String, String> {
    let mut references = HashMap::new();
    let scripts: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("stt/clips/scripts.json")).unwrap())
            .unwrap();
    for (key, text) in scripts.as_object().unwrap() {
        references.insert(
            format!("stt/clips/{key}.wav"),
            text.as_str().unwrap().to_string(),
        );
    }
    let truth: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("tts-endpoint/clips/truth.json")).unwrap())
            .unwrap();
    let silence = regex::Regex::new(r"\s*\[\[slnc \d+\]\]\s*").unwrap();
    for (key, clip) in truth.as_object().unwrap() {
        let text = silence.replace_all(clip["text"].as_str().unwrap(), " ");
        references.insert(format!("tts-endpoint/clips/{key}.raw"), text.to_string());
    }
    if let Ok(entries) = std::fs::read_dir(dir.join("short-answers")) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(stem) = name.strip_suffix(".wav") {
                let word = stem.rsplit('-').next().unwrap_or(stem);
                references.insert(format!("short-answers/{name}"), word.to_string());
            }
        }
    }
    // In room noise, 400 ms of it before the word and 200 or 600 after.
    if let Ok(entries) = std::fs::read_dir(dir.join("short-answers-noisy")) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(stem) = name.strip_suffix(".pcm")
                && !stem.contains("b0a0")
            {
                let said = match stem.rsplit('-').next().unwrap_or(stem) {
                    "check" => "Check the runners.",
                    "ship" => "Ship it.",
                    "yes" => "Yes.",
                    other => other,
                };
                references.insert(format!("short-answers-noisy/{name}"), said.to_string());
            }
        }
    }
    references
}

fn clips(dir: &Path, set: &str) -> Vec<Clip> {
    let references = references(dir);
    let one = |path: &str| {
        let samples = read(dir, path);
        let room = if path.contains("-noisy/") {
            samples[..400 * 16].to_vec()
        } else {
            Vec::new()
        };
        Clip {
            name: path.rsplit('/').next().unwrap().to_string(),
            samples,
            reference: references[path].clone(),
            room,
        }
    };
    let joined = |paths: &[&str]| {
        let mut samples = Vec::new();
        for path in paths {
            if !samples.is_empty() {
                samples.extend(std::iter::repeat_n(0.0, 500 * 16));
            }
            samples.extend(read(dir, path));
        }
        Clip {
            name: paths
                .iter()
                .map(|path| path.rsplit('/').next().unwrap().split('.').next().unwrap())
                .collect::<Vec<_>>()
                .join("+"),
            samples,
            reference: paths
                .iter()
                .map(|path| references[*path].as_str())
                .collect::<Vec<_>>()
                .join(" "),
            room: Vec::new(),
        }
    };
    let mut clips: Vec<Clip> = Vec::new();
    match set {
        "script" => clips.extend(SCRIPT.iter().map(|path| one(path))),
        "long" => clips.extend(LONG.iter().map(|paths| joined(paths))),
        "short" => {
            let mut paths: Vec<&String> = references
                .keys()
                .filter(|path| path.starts_with("short-answers"))
                .collect();
            paths.sort();
            clips.extend(paths.into_iter().map(|path| one(path)));
        }
        "all" => {
            let mut paths: Vec<&String> = references.keys().collect();
            paths.sort();
            clips.extend(paths.into_iter().map(|path| one(path)));
            clips.extend(LONG.iter().map(|paths| joined(paths)));
        }
        other => panic!("no set {other}"),
    }
    clips
}

// ------------------------------------------------------------ hearing

/// Whether the replayed call is the desk's (`HOTLINE_LIVE_BENCH_CALL=desk`),
/// where a name alone is a turn, or a teammate's own, as the voice bench's.
fn desk_call() -> bool {
    std::env::var("HOTLINE_LIVE_BENCH_CALL").as_deref() == Ok("desk")
}

/// The shape segments are cut to: the model's own, or
/// `HOTLINE_LIVE_BENCH_SHAPE=lead,margin,pad,pad_below` in ms.
fn shape(id: &str) -> Shape {
    let Ok(asked) = std::env::var("HOTLINE_LIVE_BENCH_SHAPE") else {
        return Shape::for_model(id);
    };
    let ms: Vec<usize> = asked
        .split(',')
        .map(|n| n.trim().parse().unwrap())
        .collect();
    Shape {
        lead_in_ms: ms[0],
        margin_ms: ms[1],
        pad_ms: ms[2],
        pad_below_ms: ms[3],
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Method {
    /// The turn so far heard whole at every pause, and again at the commit.
    Whole,
    /// A pause at a time ([`Turn`]), each heard at its provisional mark.
    Pauses,
    /// A pause at a time, each heard when Silero lets the voice go and
    /// kept at the provisional mark, as the listener asks.
    Ahead,
    /// Not what the desk does: every pause Silero lets go of is a cut, kept
    /// whether or not the endpointer marks it. For what cutting at shorter
    /// pauses would cost and save.
    Releases,
}

enum Job {
    Draft {
        id: u64,
        pcm: Vec<u8>,
        pause: Option<(u64, bool)>,
    },
    Final {
        turn: usize,
        pcm: Vec<u8>,
    },
}

struct Done {
    /// The draft's id, or the turn's index for a final.
    id: u64,
    is_final: bool,
    words: String,
    started: Instant,
    finished: Instant,
    heard: usize,
}

/// The model, behind one worker as the desk's one recognizer lock is.
fn worker(model: Installed, method: Method) -> (mpsc::Sender<Job>, mpsc::Receiver<Done>) {
    let (jobs, take) = mpsc::channel::<Job>();
    let (give, done) = mpsc::channel::<Done>();
    std::thread::spawn(move || {
        let hotwords = super::super::hotwords(NAMES.iter().copied());
        let mut turn = Turn::listening_for(&hotwords, shape(&model.id));
        let mut cut_at: Option<u64> = None;
        turn.names_alone = desk_call();
        for job in take {
            let started = Instant::now();
            let mut heard = 0;
            let mut hear = |samples: &[f32], names: bool| {
                heard += samples.len();
                recognize(
                    &model,
                    RATE as u32,
                    samples,
                    if names { &hotwords } else { &[] },
                )
            };
            let (id, is_final, words) = match (job, method) {
                (Job::Draft { id, pcm, .. }, Method::Whole) => {
                    (id, false, hear(&to_samples(&pcm), true).unwrap())
                }
                (Job::Final { turn, pcm }, Method::Whole) => {
                    (turn as u64, true, hear(&to_samples(&pcm), true).unwrap())
                }
                (Job::Draft { id, pcm, pause }, Method::Pauses | Method::Ahead) => {
                    let words = match pause {
                        Some((voiced_ms, marked)) => turn.pause(&pcm, voiced_ms, marked, &mut hear),
                        None => turn.so_far(&pcm, &mut hear),
                    };
                    (id, false, words.unwrap())
                }
                (Job::Draft { id, pcm, pause }, Method::Releases) => {
                    let words = match pause {
                        // The mark of a pause already cut at its release.
                        Some((voiced_ms, true)) if Some(voiced_ms) == cut_at => turn.text(),
                        Some((voiced_ms, _)) => {
                            cut_at = Some(voiced_ms);
                            turn.pause(&pcm, voiced_ms, true, &mut hear).unwrap()
                        }
                        None => turn.so_far(&pcm, &mut hear).unwrap(),
                    };
                    (id, false, words)
                }
                (
                    Job::Final { turn: index, pcm },
                    Method::Pauses | Method::Ahead | Method::Releases,
                ) => (index as u64, true, turn.end(&pcm, &mut hear).unwrap()),
            };
            let _ = give.send(Done {
                id,
                is_final,
                words,
                started,
                finished: Instant::now(),
                heard,
            });
        }
    });
    (jobs, done)
}

/// One committed turn of a clip.
#[derive(Default)]
struct TurnRun {
    speech_ms: u64,
    /// The provisional mark of the pause that committed, as a draft id,
    /// and when it fell (stream ms).
    last_draft: Option<(u64, u64)>,
    commit_at: u64,
    pcm: Vec<u8>,
    words: String,
    final_cost: Duration,
    final_ready: Option<Duration>,
    final_heard: usize,
    draft_ready: Option<Duration>,
    draft_cost: Option<Duration>,
    /// Decoding while the person spoke: busy time before the last pause.
    busy_speaking: Duration,
}

struct ClipRun {
    turns: Vec<TurnRun>,
    /// Every draft's cost, ms.
    draft_costs: Vec<u64>,
    /// Drafts asked when Silero let the voice go.
    ahead: usize,
}

/// Plays `clip` into Silero, the endpointer and the model, as the listener
/// does (`listen.rs`), and keeps each turn's timings.
fn replay(clip: &Clip, model: &Installed, method: Method, realtime: bool, root: &Path) -> ClipRun {
    let (jobs, done) = worker(model.clone(), method);
    let room = |ms: usize| -> Vec<f32> {
        if clip.room.is_empty() {
            vec![0.0; ms * 16]
        } else {
            clip.room.iter().copied().cycle().take(ms * 16).collect()
        }
    };
    let mut samples = room(LEAD_MS);
    samples.extend(&clip.samples);
    samples.extend(room(TAIL_MS));
    let pcm: Vec<u8> = samples
        .iter()
        .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes())
        .collect();

    let mut vad = Vad::new(root).expect("Silero loads");
    let mut endpointer = Endpointer::new(Mode::Call { english: true });
    let mut before: VecDeque<u8> = VecDeque::new();
    let mut turn: Vec<u8> = Vec::new();
    let mut open: Option<u64> = None;
    let mut pause: Option<u64> = None;
    let mut draft_id = 0u64;
    let mut drafting = false;
    let mut redraft = false;
    let mut pending = 0usize;
    // Draft id -> (stream ms of the provisional mark it serves).
    let mut provisional_at: HashMap<u64, u64> = HashMap::new();
    let mut draft_done: HashMap<u64, (Duration, Duration, Instant, Instant)> = HashMap::new();
    let mut runs: Vec<TurnRun> = Vec::new();
    let mut current = TurnRun::default();
    let mut busy: Vec<(Instant, Instant)> = Vec::new();
    let mut draft_costs = Vec::new();
    let mut ahead = 0;
    let debug = std::env::var("HOTLINE_LIVE_BENCH_DEBUG").is_ok();
    let started = Instant::now();
    let wall = move |ms: u64| started + Duration::from_millis(ms);

    let ask = |turn: &Vec<u8>,
               vad: &Vad,
               endpointer: &Endpointer,
               pause: Option<u64>,
               draft_id: u64,
               drafting: &mut bool,
               redraft: &mut bool,
               pending: &mut usize| {
        if *drafting {
            *redraft = true;
            return;
        }
        *drafting = true;
        let began = vad.now_ms().saturating_sub(turn.len() as u64 / 32);
        let pause = match pause {
            Some(last) => Some((last, true)),
            None if endpointer.in_pause() => endpointer.last_voice().map(|last| (last, false)),
            None => None,
        }
        .map(|(last, marked)| (last.saturating_sub(began), marked));
        *pending += 1;
        jobs.send(Job::Draft {
            id: draft_id,
            pcm: turn.clone(),
            pause,
        })
        .unwrap();
    };

    let handle = |result: Done,
                  provisional_at: &HashMap<u64, u64>,
                  draft_done: &mut HashMap<u64, (Duration, Duration, Instant, Instant)>,
                  endpointer: &mut Endpointer,
                  open: Option<u64>,
                  draft_id: u64,
                  drafting: &mut bool,
                  redraft: &mut bool,
                  runs: &mut Vec<TurnRun>,
                  busy: &mut Vec<(Instant, Instant)>,
                  draft_costs: &mut Vec<u64>|
     -> bool {
        busy.push((result.started, result.finished));
        let cost = result.finished - result.started;
        if result.is_final {
            let run = &mut runs[result.id as usize];
            run.words = result.words;
            run.final_cost = cost;
            run.final_heard = result.heard;
            run.final_ready = result.finished.checked_duration_since(wall(run.commit_at));
            return false;
        }
        *drafting = false;
        draft_costs.push(cost.as_millis() as u64);
        if debug {
            println!(
                "    draft {} ran {}..{} ms of the stream, heard {} ms",
                result.id,
                (result.started - started).as_millis(),
                (result.finished - started).as_millis(),
                result.heard / 16
            );
        }
        if let Some(at) = provisional_at.get(&result.id) {
            let ready = result.finished.saturating_duration_since(wall(*at));
            draft_done
                .entry(result.id)
                .or_insert((ready, cost, result.started, result.finished));
        }
        if open.is_some() && result.id == draft_id {
            endpointer.words(&result.words);
        }
        std::mem::take(redraft)
    };

    for (frame, piece) in pcm.chunks(FRAME_SAMPLES * 2).enumerate() {
        if realtime {
            // Until this frame is due, each decode is handled as it lands,
            // as the listener's task does: a wanted draft starts at once.
            let due = wall(((frame + 1) * FRAME_SAMPLES / 16) as u64);
            loop {
                let wait = due.saturating_duration_since(Instant::now());
                let landed = if wait.is_zero() {
                    done.try_recv().ok()
                } else {
                    done.recv_timeout(wait).ok()
                };
                let Some(result) = landed else { break };
                pending -= 1;
                let again = handle(
                    result,
                    &provisional_at,
                    &mut draft_done,
                    &mut endpointer,
                    open,
                    draft_id,
                    &mut drafting,
                    &mut redraft,
                    &mut runs,
                    &mut busy,
                    &mut draft_costs,
                );
                // As the listener: a wanted draft starts only in a pause.
                if again && endpointer.in_pause() {
                    ask(
                        &turn,
                        &vad,
                        &endpointer,
                        pause,
                        draft_id,
                        &mut drafting,
                        &mut redraft,
                        &mut pending,
                    );
                }
            }
        }
        let mut marks = Vec::new();
        let mut released = false;
        vad.push_pcm16(piece, |now, change| {
            match change {
                Some(Voice::Began { at }) => endpointer.voice_on(at),
                Some(Voice::Ended { at, .. }) => {
                    released = true;
                    marks.extend(endpointer.voice_off(at));
                }
                None => {}
            }
            marks.extend(endpointer.tick(now));
        });
        if open.is_some() {
            turn.extend_from_slice(piece);
        } else if marks
            .iter()
            .any(|mark| matches!(mark.kind, MarkKind::Start { .. }))
        {
            turn.clear();
            turn.extend(before.drain(..));
            turn.extend_from_slice(piece);
        } else {
            before.extend(piece);
            let extra = before.len().saturating_sub(PREROLL_BYTES);
            before.drain(..extra);
        }
        turn.truncate(TURN_BYTES);
        for mark in marks {
            match mark.kind {
                MarkKind::Start { began } => {
                    open = Some(began);
                    current = TurnRun::default();
                }
                MarkKind::Provisional => {
                    if debug {
                        println!(
                            "    provisional at {} ms, voice last at {}",
                            mark.at, mark.last_voice
                        );
                    }
                    pause = Some(mark.last_voice);
                    draft_id += 1;
                    provisional_at.insert(draft_id, mark.at);
                    current.last_draft = Some((draft_id, mark.at));
                    ask(
                        &turn,
                        &vad,
                        &endpointer,
                        pause,
                        draft_id,
                        &mut drafting,
                        &mut redraft,
                        &mut pending,
                    );
                }
                MarkKind::Resumed => {
                    pause = None;
                    draft_id += 1;
                    current.last_draft = None;
                }
                MarkKind::Commit { .. } => {
                    let Some(began) = open.take() else { continue };
                    current.speech_ms = mark.last_voice.saturating_sub(began);
                    current.commit_at = mark.at;
                    current.pcm = std::mem::take(&mut turn);
                    pending += 1;
                    jobs.send(Job::Final {
                        turn: runs.len(),
                        pcm: current.pcm.clone(),
                    })
                    .unwrap();
                    runs.push(std::mem::take(&mut current));
                    pause = None;
                    redraft = false;
                    draft_id += 1;
                    endpointer = Endpointer::new(Mode::Call { english: true });
                    break;
                }
            }
        }
        if debug && released {
            println!(
                "    Silero let go at {} ms, voice last at {:?}, in a pause: {}",
                vad.now_ms(),
                endpointer.last_voice(),
                endpointer.in_pause()
            );
        }
        if matches!(method, Method::Ahead | Method::Releases)
            && released
            && pause.is_none()
            && endpointer.in_pause()
        {
            ahead += 1;
            ask(
                &turn,
                &vad,
                &endpointer,
                pause,
                draft_id,
                &mut drafting,
                &mut redraft,
                &mut pending,
            );
        }
        if !realtime {
            // Each decode alone: wait for whatever was asked.
            while pending > 0 {
                let result = done.recv().unwrap();
                pending -= 1;
                let again = handle(
                    result,
                    &provisional_at,
                    &mut draft_done,
                    &mut endpointer,
                    open,
                    draft_id,
                    &mut drafting,
                    &mut redraft,
                    &mut runs,
                    &mut busy,
                    &mut draft_costs,
                );
                // As the listener: a wanted draft starts only in a pause.
                if again && endpointer.in_pause() {
                    ask(
                        &turn,
                        &vad,
                        &endpointer,
                        pause,
                        draft_id,
                        &mut drafting,
                        &mut redraft,
                        &mut pending,
                    );
                }
            }
        }
    }
    while pending > 0 {
        let result = done.recv().unwrap();
        pending -= 1;
        handle(
            result,
            &provisional_at,
            &mut draft_done,
            &mut endpointer,
            None,
            draft_id,
            &mut drafting,
            &mut redraft,
            &mut runs,
            &mut busy,
            &mut draft_costs,
        );
    }
    for run in &mut runs {
        if let Some((id, at)) = run.last_draft
            && let Some((ready, cost, _, _)) = draft_done.get(&id)
        {
            run.draft_ready = Some(*ready);
            run.draft_cost = Some(*cost);
            let from = wall(at.saturating_sub(run.speech_ms + 200));
            let until = wall(at.saturating_sub(200));
            run.busy_speaking = busy
                .iter()
                .map(|(start, end)| {
                    (*end)
                        .min(until)
                        .saturating_duration_since((*start).max(from))
                })
                .sum();
        }
    }
    ClipRun {
        turns: runs,
        draft_costs,
        ahead,
    }
}

// ------------------------------------------------------------ scoring

fn norm(text: &str) -> Vec<String> {
    let numbers: HashMap<&str, &str> = [
        ("0", "zero"),
        ("1", "one"),
        ("2", "two"),
        ("3", "three"),
        ("4", "four"),
        ("5", "five"),
        ("6", "six"),
        ("7", "seven"),
        ("8", "eight"),
        ("9", "nine"),
        ("10", "ten"),
        ("20th", "twentieth"),
        ("30", "thirty"),
        ("40", "forty"),
    ]
    .into();
    let lower = text
        .to_lowercase()
        .replace("4b", "four b")
        .replace("p.m.", "pm");
    let colon = regex::Regex::new(r"(\d+):(\d+)").unwrap();
    let lower = colon.replace_all(&lower, "$1 $2");
    let cleaned: String = lower
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '\'' || c == ' ' {
                c
            } else {
                ' '
            }
        })
        .collect();
    cleaned
        .replace('\'', "")
        .split_whitespace()
        .map(|word| numbers.get(word).copied().unwrap_or(word).to_string())
        .collect()
}

/// Word edits from `reference` to `heard`.
fn edits(reference: &[String], heard: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=heard.len()).collect();
    for (i, r) in reference.iter().enumerate() {
        let mut next = vec![i + 1; heard.len() + 1];
        for (j, h) in heard.iter().enumerate() {
            next[j + 1] = (row[j] + usize::from(r != h))
                .min(row[j + 1] + 1)
                .min(next[j] + 1);
        }
        row = next;
    }
    row[heard.len()]
}

fn percentile(values: &[u64], p: f64) -> u64 {
    if values.is_empty() {
        return 0;
    }
    let mut values = values.to_vec();
    values.sort_unstable();
    let rank = p / 100.0 * (values.len() - 1) as f64;
    let (low, high) = (rank.floor() as usize, rank.ceil() as usize);
    let weight = rank - low as f64;
    (values[low] as f64 * (1.0 - weight) + values[high] as f64 * weight).round() as u64
}

fn load() -> String {
    std::process::Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default()
}

#[derive(Default)]
struct Bucket {
    turns: usize,
    draft_ready: Vec<u64>,
    draft_cost: Vec<u64>,
    final_ready: Vec<u64>,
    final_cost: Vec<u64>,
    final_heard_ms: Vec<u64>,
    late: usize,
    busy_ms: u64,
    speech_ms: u64,
    ref_edits: usize,
    ref_words: usize,
    whole_edits: usize,
    whole_words: usize,
}

fn bucket(speech_ms: u64) -> &'static str {
    match speech_ms {
        0..4_000 => "a <4 s",
        4_000..8_000 => "b 4-8 s",
        _ => "c >8 s",
    }
}

#[test]
#[ignore = "needs HOTLINE_SPEECH_ROOT with the Parakeets and HOTLINE_LIVE_BENCH_CLIPS; plays the clips in real time"]
fn the_clips_heard_whole_and_a_pause_at_a_time() {
    let root = PathBuf::from(std::env::var("HOTLINE_SPEECH_ROOT").expect("a speech root"));
    let dir = PathBuf::from(std::env::var("HOTLINE_LIVE_BENCH_CLIPS").expect("the clips"));
    let set = std::env::var("HOTLINE_LIVE_BENCH_SET").unwrap_or_else(|_| "script".into());
    let realtime = std::env::var("HOTLINE_LIVE_BENCH_PACE").as_deref() != Ok("fast");
    let models = std::env::var("HOTLINE_LIVE_BENCH_MODELS")
        .unwrap_or_else(|_| "parakeet-tdt-0.6b-v3,parakeet-tdt-110m-en".into());
    let scratch = tempfile::tempdir().unwrap();
    let mut clips = clips(&dir, &set);
    if let Ok(only) = std::env::var("HOTLINE_LIVE_BENCH_ONLY") {
        clips.retain(|clip| clip.name.contains(&only));
    }
    println!(
        "set={set} clips={} pace={} shape={} load at start: {}",
        clips.len(),
        if realtime { "realtime" } else { "fast" },
        std::env::var("HOTLINE_LIVE_BENCH_SHAPE").unwrap_or_else(|_| "the model's own".into()),
        load()
    );
    for id in models.split(',') {
        let model = chosen(&root, Some(id)).unwrap_or_else(|| panic!("{id} under the root"));
        let hotwords = super::super::hotwords(NAMES.iter().copied());
        // Loaded once, as a call loads it at its start.
        recognize(&model, 16_000, &clips[0].samples, &hotwords).unwrap();
        let methods = std::env::var("HOTLINE_LIVE_BENCH_METHODS")
            .unwrap_or_else(|_| "whole,pauses,ahead".into());
        for method in methods.split(',').map(|name| match name {
            "whole" => Method::Whole,
            "pauses" => Method::Pauses,
            "ahead" => Method::Ahead,
            "releases" => Method::Releases,
            other => panic!("no method {other}"),
        }) {
            let mut buckets: BTreeMap<&str, Bucket> = BTreeMap::new();
            let mut all_drafts = Vec::new();
            let mut ahead = 0;
            let mut names_right = (0, 0);
            let mut short_right = (0, 0);
            // Hesitant endpoint clips committed before their voice was
            // over, by the pause in them.
            let mut cut: BTreeMap<u64, Vec<String>> = BTreeMap::new();
            let mut rows = Vec::new();
            for clip in &clips {
                let run = replay(clip, &model, method, realtime, scratch.path());
                all_drafts.extend(run.draft_costs);
                ahead += run.ahead;
                let words = run
                    .turns
                    .iter()
                    .map(|turn| turn.words.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let whole = run
                    .turns
                    .iter()
                    .map(|turn| {
                        recognize(&model, 16_000, &to_samples(&turn.pcm), &hotwords).unwrap()
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let speech_ms = run
                    .turns
                    .iter()
                    .map(|turn| turn.speech_ms)
                    .max()
                    .unwrap_or(0);
                let b = buckets.entry(bucket(speech_ms)).or_default();
                let reference = norm(&clip.reference);
                b.ref_edits += edits(&reference, &norm(&words));
                b.ref_words += reference.len();
                let whole_words = norm(&whole);
                b.whole_edits += edits(&whole_words, &norm(&words));
                b.whole_words += whole_words.len();
                if let Some(pause) = clip
                    .name
                    .split("-p")
                    .nth(1)
                    .and_then(|rest| rest.trim_end_matches(".raw").parse::<u64>().ok())
                {
                    let cuts = cut.entry(pause).or_default();
                    if run.turns.len() > 1 {
                        cuts.push(clip.name.clone());
                    }
                }
                if clip.reference.split_whitespace().count() <= 3 {
                    short_right.1 += 1;
                    short_right.0 += usize::from(norm(&words) == reference);
                }
                if clip.reference.contains("Dana") {
                    names_right.1 += 1;
                    names_right.0 += usize::from(words.contains("Dana"));
                }
                for turn in &run.turns {
                    let b = buckets.entry(bucket(turn.speech_ms)).or_default();
                    b.turns += 1;
                    if let Some(ready) = turn.draft_ready {
                        b.draft_ready.push(ready.as_millis() as u64);
                        b.late += usize::from(ready > Duration::from_millis(350));
                    }
                    if let Some(cost) = turn.draft_cost {
                        b.draft_cost.push(cost.as_millis() as u64);
                    }
                    if let Some(ready) = turn.final_ready {
                        b.final_ready.push(ready.as_millis() as u64);
                    }
                    b.final_cost.push(turn.final_cost.as_millis() as u64);
                    b.final_heard_ms.push(turn.final_heard as u64 / 16);
                    b.busy_ms += turn.busy_speaking.as_millis() as u64;
                    b.speech_ms += turn.speech_ms;
                }
                rows.push(format!(
                    "  {:<40} turns={} speech={}ms draft={:?} final={:?}/{}ms heard={}ms | {words}",
                    clip.name,
                    run.turns.len(),
                    speech_ms,
                    run.turns
                        .iter()
                        .map(|t| t.draft_ready.map(|d| d.as_millis()))
                        .collect::<Vec<_>>(),
                    run.turns
                        .iter()
                        .map(|t| t.final_ready.map(|d| d.as_millis()))
                        .collect::<Vec<_>>(),
                    run.turns
                        .iter()
                        .map(|t| t.final_cost.as_millis())
                        .sum::<u128>(),
                    run.turns.iter().map(|t| t.final_heard / 16).sum::<usize>(),
                ));
            }
            println!("\n## {id} {method:?} (load now {})", load());
            for row in &rows {
                println!("{row}");
            }
            println!(
                "| bucket | turns | draft ready after provisional p50/p90/max | draft cost p50/p90 | final ready after commit p50/p90/max | final cost p50/p90 | final heard ms p50 | drafts later than 350 ms | decoding while speaking | WER vs script | WER vs whole |"
            );
            println!("|---|---|---|---|---|---|---|---|---|---|---|");
            for (name, b) in &buckets {
                println!(
                    "| {name} | {} | {} / {} / {} | {} / {} | {} / {} / {} | {} / {} | {} | {} | {:.0}% | {:.1}% ({}/{}) | {:.1}% ({}/{}) |",
                    b.turns,
                    percentile(&b.draft_ready, 50.0),
                    percentile(&b.draft_ready, 90.0),
                    b.draft_ready.iter().max().copied().unwrap_or(0),
                    percentile(&b.draft_cost, 50.0),
                    percentile(&b.draft_cost, 90.0),
                    percentile(&b.final_ready, 50.0),
                    percentile(&b.final_ready, 90.0),
                    b.final_ready.iter().max().copied().unwrap_or(0),
                    percentile(&b.final_cost, 50.0),
                    percentile(&b.final_cost, 90.0),
                    percentile(&b.final_heard_ms, 50.0),
                    b.late,
                    100.0 * b.busy_ms as f64 / b.speech_ms.max(1) as f64,
                    100.0 * b.ref_edits as f64 / b.ref_words.max(1) as f64,
                    b.ref_edits,
                    b.ref_words,
                    100.0 * b.whole_edits as f64 / b.whole_words.max(1) as f64,
                    b.whole_edits,
                    b.whole_words,
                );
            }
            let (ref_edits, ref_words, whole_edits, whole_words) =
                buckets.values().fold((0, 0, 0, 0), |acc, b| {
                    (
                        acc.0 + b.ref_edits,
                        acc.1 + b.ref_words,
                        acc.2 + b.whole_edits,
                        acc.3 + b.whole_words,
                    )
                });
            println!(
                "all: WER vs script {:.2}% ({ref_edits}/{ref_words}), vs whole {:.2}% ({whole_edits}/{whole_words}); Dana right in {}/{}; short answers (3 words or fewer) word for word {}/{}; {} drafts, {ahead} asked ahead of a mark, cost p50/p90/max {}/{}/{} ms",
                100.0 * ref_edits as f64 / ref_words.max(1) as f64,
                100.0 * whole_edits as f64 / whole_words.max(1) as f64,
                names_right.0,
                names_right.1,
                short_right.0,
                short_right.1,
                all_drafts.len(),
                percentile(&all_drafts, 50.0),
                percentile(&all_drafts, 90.0),
                all_drafts.iter().max().copied().unwrap_or(0),
            );
            if !cut.is_empty() {
                println!(
                    "hesitant clips committed before their voice was over, by their pause: {}",
                    cut.iter()
                        .map(|(pause, cuts)| format!("{pause} ms {} {cuts:?}", cuts.len()))
                        .collect::<Vec<_>>()
                        .join("; ")
                );
            }
        }
    }
    println!("load at end: {}", load());
}

/// What one decode costs on each model against the length of what it
/// hears, alone and quiet: the clips cut to lengths.
#[test]
#[ignore = "needs HOTLINE_SPEECH_ROOT with the Parakeets and HOTLINE_LIVE_BENCH_CLIPS"]
fn a_decode_costs_by_its_length() {
    let root = PathBuf::from(std::env::var("HOTLINE_SPEECH_ROOT").expect("a speech root"));
    let dir = PathBuf::from(std::env::var("HOTLINE_LIVE_BENCH_CLIPS").expect("the clips"));
    let models = std::env::var("HOTLINE_LIVE_BENCH_MODELS")
        .unwrap_or_else(|_| "parakeet-tdt-0.6b-v3,parakeet-tdt-110m-en".into());
    let long = clips(&dir, "long").pop().unwrap().samples;
    println!("load at start: {}", load());
    for id in models.split(',') {
        let model = chosen(&root, Some(id)).unwrap();
        let hotwords = super::super::hotwords(NAMES.iter().copied());
        recognize(&model, 16_000, &long[..16_000], &hotwords).unwrap();
        let mut line = format!("{id}:");
        for seconds in [0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 19.0] {
            let piece = &long[..(seconds * 16_000.0) as usize];
            let mut costs = Vec::new();
            for _ in 0..5 {
                let started = Instant::now();
                recognize(&model, 16_000, piece, &hotwords).unwrap();
                costs.push(started.elapsed().as_millis() as u64);
            }
            let _ = write!(line, " {seconds}s={}ms", percentile(&costs, 50.0));
        }
        println!("{line}");
    }
    println!("load at end: {}", load());
}

/// One-word answers in room noise (`short-answers-noisy`, the commit's
/// padding: 400 ms before, 600 after), heard as a segment is: the voiced
/// span found by level, with some of the room before and after it, and
/// digital silence around that.
#[test]
#[ignore = "needs HOTLINE_SPEECH_ROOT with the Parakeets and HOTLINE_LIVE_BENCH_CLIPS"]
fn one_word_answers_by_what_surrounds_them() {
    let root = PathBuf::from(std::env::var("HOTLINE_SPEECH_ROOT").expect("a speech root"));
    let dir = PathBuf::from(std::env::var("HOTLINE_LIVE_BENCH_CLIPS").expect("the clips"));
    let mut clips: Vec<(String, Vec<f32>)> = std::fs::read_dir(dir.join("short-answers-noisy"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.contains("b0a0"))
        .map(|name| {
            let pcm = std::fs::read(dir.join("short-answers-noisy").join(&name)).unwrap();
            (name, to_samples(&pcm))
        })
        .collect();
    clips.sort_by(|a, b| a.0.cmp(&b.0));
    println!("load at start: {}", load());
    for id in ["parakeet-tdt-0.6b-v3", "parakeet-tdt-110m-en"] {
        let model = chosen(&root, Some(id)).unwrap();
        let hotwords = super::super::hotwords(NAMES.iter().copied());
        for (lead, margin, pad) in [
            (400, 600, 0),
            (250, 150, 0),
            (100, 100, 0),
            (250, 150, 200),
            (100, 100, 200),
            (50, 50, 200),
            (100, 100, 400),
            (0, 0, 200),
        ] {
            let mut right = 0;
            let mut missed = Vec::new();
            let mut costs = Vec::new();
            for (name, samples) in &clips {
                let floor = threshold(samples);
                let onset = first_voice(samples, 0, samples.len(), floor).unwrap_or(0);
                let last =
                    last_voice(samples, onset, samples.len(), floor).unwrap_or(samples.len());
                let from = onset.saturating_sub(lead * 16);
                let to = (last + margin * 16).min(samples.len());
                let mut heard = vec![0.0; pad * 16];
                heard.extend(&samples[from..to]);
                heard.extend(std::iter::repeat_n(0.0, pad * 16));
                let started = Instant::now();
                let words = recognize(&model, 16_000, &heard, &hotwords).unwrap();
                costs.push(started.elapsed().as_millis() as u64);
                let wanted = name.rsplit('-').next().unwrap().trim_end_matches(".pcm");
                if words.to_lowercase().contains(wanted) {
                    right += 1;
                } else {
                    missed.push(format!("{name}={words:?}"));
                }
            }
            println!(
                "{id} room {lead} ms before / {margin} ms after, {pad} ms of digital silence each side: {right}/{} right, cost p50 {} ms; missed {missed:?}",
                clips.len(),
                percentile(&costs, 50.0)
            );
        }
    }
    println!("load at end: {}", load());
}

/// Names listened for against one-word answers: "Ship it" and "Stop." on a
/// teammate's call, with a teammate named Shield and one named Stoppard
/// listened for, and the bare names on a desk call, where saying one is a
/// turn. Each clip is heard as a turn of one pause is: its segment at the
/// pause, then the commit. Opt-in; the bare names are `say` renders at
/// `HOTLINE_LIVE_BENCH_NAMES` (`<voice>-Shield.wav`, `<voice>-Dana.wav`).
#[test]
#[ignore = "needs HOTLINE_SPEECH_ROOT, HOTLINE_LIVE_BENCH_CLIPS and HOTLINE_LIVE_BENCH_NAMES"]
fn names_against_one_word_answers() {
    let root = PathBuf::from(std::env::var("HOTLINE_SPEECH_ROOT").expect("a speech root"));
    let dir = PathBuf::from(std::env::var("HOTLINE_LIVE_BENCH_CLIPS").expect("the clips"));
    let names_dir = PathBuf::from(std::env::var("HOTLINE_LIVE_BENCH_NAMES").expect("the names"));
    let wav = |path: &Path| {
        let bytes = std::fs::read(path).unwrap();
        let (_, pcm) = crate::speech::wav::mono_pcm16(&bytes).unwrap();
        to_samples(pcm)
    };
    let mut answers: Vec<(String, Vec<f32>, &str)> = Vec::new();
    for voice in ["Daniel", "Karen", "Samantha"] {
        answers.push((
            format!("{voice}-fin5"),
            read(&dir, &format!("tts-endpoint/clips/{voice}-fin5.raw")),
            "ship it",
        ));
        for after in [200, 600] {
            // In room noise, 400 ms of it before.
            let path = format!("short-answers-noisy/{voice}-fin5b400a{after}-ship.pcm");
            if dir.join(&path).exists() {
                answers.push((
                    format!("{voice}-fin5-noisy-{after}"),
                    read(&dir, &path),
                    "ship it",
                ));
            }
        }
        answers.push((
            format!("{voice}-Stop"),
            wav(&dir.join(format!("short-answers/{voice}-Stop.wav"))),
            "stop",
        ));
    }
    let mut bare: Vec<(String, Vec<f32>, &str)> = Vec::new();
    for voice in ["Daniel", "Karen", "Samantha"] {
        for name in ["Shield", "Dana"] {
            bare.push((
                format!("{voice}-{name}"),
                wav(&names_dir.join(format!("{voice}-{name}.wav"))),
                if name == "Shield" { "shield" } else { "dana" },
            ));
        }
    }
    let names = super::super::hotwords(["Shield", "Stoppard", "Dana"]);
    println!("load at start: {}", load());
    for id in ["parakeet-tdt-0.6b-v3", "parakeet-tdt-110m-en"] {
        let model = chosen(&root, Some(id)).unwrap();
        recognize(&model, 16_000, &answers[0].1, &names).unwrap();
        let heard = |name: &str, clip: &[f32], desk: bool| {
            // The room around a noisy clip is its own noise, as on a call.
            let room: Vec<f32> = if name.contains("noisy") {
                clip[..400 * 16].to_vec()
            } else {
                vec![0.0; 400 * 16]
            };
            let mut samples = room.clone();
            samples.extend(clip);
            samples.extend(room.iter().cycle().take(1_200 * 16));
            let pcm: Vec<u8> = samples
                .iter()
                .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes())
                .collect();
            let floor = threshold(&samples);
            let onset = first_voice(&samples, 0, samples.len(), floor).unwrap();
            let last = last_voice(&samples, onset, samples.len(), floor).unwrap();
            let mut turn = Turn::listening_for(&names, Shape::for_model(id));
            turn.names_alone = desk;
            let mut hear = |s: &[f32], listen: bool| {
                if std::env::var("HOTLINE_LIVE_BENCH_DEBUG").is_ok() {
                    println!("    {name}: {} ms heard, names {listen}", s.len() / 16);
                }
                recognize(&model, 16_000, s, if listen { &names } else { &[] })
            };
            let voiced_ms = (last / 16) as u64;
            turn.pause(
                &pcm[..((last + 200 * 16) * 2).min(pcm.len())],
                voiced_ms,
                true,
                &mut hear,
            )
            .unwrap();
            turn.end(&pcm, &mut hear).unwrap()
        };
        for (what, clips, desk) in [
            (
                "answers on a teammate's call, names only on long segments",
                &answers,
                false,
            ),
            (
                "answers with the names always listened for (before)",
                &answers,
                true,
            ),
            ("bare names on a desk call", &bare, true),
            ("bare names on a teammate's call", &bare, false),
        ] {
            let mut right = 0;
            let mut said = Vec::new();
            for (name, clip, wanted) in clips {
                let words = heard(name, clip, desk);
                if norm(&words).join(" ") == *wanted {
                    right += 1;
                } else {
                    said.push(format!("{name}={words:?}"));
                }
            }
            println!(
                "{id}: {what}: {right}/{} right; wrong {said:?}",
                clips.len()
            );
        }
    }
    println!("load at end: {}", load());
}
