//! How long a Hotline Voice call to a teammate takes to answer, turn by
//! turn, on local models only: the desk's Parakeet hears, a small model on
//! Ollama answers first (the local front) or the teammate does, Phonon
//! speaks. A real `hotline serve`, the binary `make voice-bench` builds for
//! release, runs on a throwaway data directory; the harness places one call
//! to a teammate over the loopback Door, as the window does, and plays
//! recorded clips into it as the window's microphone would, in real time.
//!
//! Two paths, by `HOTLINE_VOICE_BENCH_PATH`:
//!
//! - `new` (the default): the call asks the desk to end its turns
//!   (`endpoint: true`) and the microphone goes up whole in 40 ms pieces
//!   (`voice.listen`), quiet included, as the window sends it now; the desk's
//!   endpointer commits each turn. The local front answers, on the model
//!   `HOTLINE_VOICE_BENCH_FRONT` names.
//! - `old`: the window as it was, live PCM per turn (`voice.audio`) ended
//!   after its own fixed pause, the teammate answering.
//!
//! It prints, per turn and as p50/p90, the desk's `[voice] marks` line (every
//! mark after the last voiced frame), the local front's route, and what the
//! client itself saw. Nothing is asserted beyond the call answering, so a
//! loaded machine reports slow numbers rather than failing.
//!
//! Run by hand, never by `make check`; how and what it does not cover are in
//! `voice_bench/README.md`.
#![cfg(unix)]
use crate::common::{free_address, listen_args, stop, until};

use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

const RATE: usize = 16_000;
/// The old window sent live PCM a fifth of a second at a time (`ui/src/voice/stream.ts`).
const CHUNK: usize = RATE / 5;
/// The window sends the microphone to a desk that ends turns 40 ms at a
/// time (`FRONT_FRAME_SAMPLES`, `ui/src/voice/call.ts`).
const PIECE: usize = RATE / 25;
/// The old window's live PCM started this long before the voice began
/// (`PREROLL_MS`, `ui/src/voice/call.ts`); the new path plays the clip from
/// the same point, as the room's sound before the person speaks.
const PREROLL: usize = RATE * 2 / 5;
/// The old window's pause before it ends an audio turn (`AUDIO_SILENCE_MS`, `ui/src/voice/turn.ts`).
const WINDOW_PAUSE_MS: u64 = 1200;
/// A 10 ms frame is voiced above -45 dBFS, as the endpoint clips' truth was made.
const VOICED_RMS: f64 = 0.005_623;
/// Voice is at least this many voiced 10 ms frames in a row.
const VOICED_RUN: usize = 5;
/// The longest a turn may take before the harness gives up on it and goes on.
const TURN_PATIENCE: Duration = Duration::from_secs(180);
/// The quiet between the call's last reply and the next thing said.
const BETWEEN_TURNS: Duration = Duration::from_millis(800);
/// How much quiet the new path sends after a clip's last voice before it
/// takes the desk as never committing: well past the longest pause.
const QUIET_CAP: Duration = Duration::from_secs(4);
/// How long the new path waits for work the front handed over to finish,
/// so its result is not said over the next turn.
const WORK_PATIENCE: Duration = Duration::from_secs(90);

/// The marks of the desk's line, in the order the table shows them.
const DESK_MARKS: [&str; 9] = [
    "endpoint_prov",
    "commit",
    "stt_final",
    "first_token",
    "first_unit",
    "tts_first",
    "handed",
    "ack",
    "resumed",
];

/// Which way the call is placed and its turns ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Route {
    /// The desk ends turns from the whole microphone; a local front answers.
    New,
    /// The client ends turns after its own pause; the teammate answers.
    Old,
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn required(name: &str, what: &str) -> PathBuf {
    let path = PathBuf::from(
        setting(name).unwrap_or_else(|| panic!("set {name} to {what} (voice_bench/README.md)")),
    );
    assert!(path.exists(), "{name}: {} is not there", path.display());
    path
}

/// The hearing model by its id, or by `110m` / `v3`.
fn hearing(name: &str) -> String {
    match name {
        "110m" => "parakeet-tdt-110m-en".into(),
        "v3" => "parakeet-tdt-0.6b-v3".into(),
        id => id.into(),
    }
}

/// The served desk, stopped when this is dropped, a failed run included, so
/// no release server outlives the run on its deleted data directory.
struct Served(Option<Child>);

impl Served {
    fn stop(mut self) {
        if let Some(child) = self.0.take() {
            stop(child);
        }
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        // SAFETY: a signal to our own child, by the pid it was spawned with.
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// One clip as 16 kHz mono PCM16: a WAV in that format, or raw 32-bit float
/// samples at that rate (`.raw`, as the endpoint clips are kept).
fn samples(path: &Path) -> Vec<i16> {
    let bytes = std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    if path.extension().is_some_and(|ext| ext == "raw") {
        return bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|four| {
                let sample = f32::from_le_bytes(*four);
                (sample.clamp(-1.0, 1.0) * 32_767.0) as i16
            })
            .collect();
    }
    assert!(
        bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
        "{}: not a WAV",
        path.display()
    );
    let mut at = 12;
    let mut format_ok = false;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        match &bytes[at..at + 4] {
            b"fmt " => {
                format_ok = body.len() >= 16
                    && body[2..4] == 1u16.to_le_bytes()
                    && body[4..8] == 16_000u32.to_le_bytes()
                    && body[14..16] == 16u16.to_le_bytes();
            }
            b"data" => {
                assert!(format_ok, "{}: needs 16 kHz mono PCM16", path.display());
                return body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|two| i16::from_le_bytes(*two))
                    .collect();
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    panic!("{}: no samples", path.display())
}

/// Where the voice starts and ends in a clip, in samples: the first voiced
/// 10 ms frame and the end of the last, counting only runs of at least
/// [`VOICED_RUN`] frames. The endpoint clips end on a click (one frame near
/// -30 dBFS, seconds after the words), which is not voice.
fn voiced(clip: &[i16]) -> (usize, usize) {
    let frame = RATE / 100;
    let loud: Vec<bool> = clip
        .chunks(frame)
        .map(|frame| {
            let energy: f64 = frame
                .iter()
                .map(|sample| (f64::from(*sample) / 32_768.0).powi(2))
                .sum();
            (energy / frame.len() as f64).sqrt() > VOICED_RMS
        })
        .collect();
    let mut runs = Vec::new();
    let mut at = 0;
    while at < loud.len() {
        if !loud[at] {
            at += 1;
            continue;
        }
        let start = at;
        while at < loud.len() && loud[at] {
            at += 1;
        }
        if at - start >= VOICED_RUN {
            runs.push((start, at));
        }
    }
    let first = runs.first().map(|run| run.0);
    let last = runs.last().map(|run| run.1);
    let (first, last) = first.zip(last).expect("a clip with a voice in it");
    (first * frame, (last * frame).min(clip.len()))
}

fn pcm(samples: &[i16]) -> String {
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    STANDARD.encode(bytes)
}

/// The loopback Door a served desk writes for its own commands.
struct Door {
    socket: Socket,
    next: u64,
    /// The call's events, each with when it arrived.
    events: Vec<(Instant, Value)>,
    /// Commands the desk refused, by what it said.
    refused: Vec<String>,
}

impl Door {
    async fn open(root: &Path) -> Door {
        let door: Value =
            serde_json::from_slice(&std::fs::read(root.join("door.json")).unwrap()).unwrap();
        let url = format!(
            "ws://127.0.0.1:{}/ws?token={}",
            door["port"],
            door["token"].as_str().unwrap()
        );
        let (socket, _) = connect_async(url).await.unwrap();
        Door {
            socket,
            next: 0,
            events: Vec::new(),
            refused: Vec::new(),
        }
    }

    async fn send(&mut self, frame: Value) -> u64 {
        self.next += 1;
        let mut frame = frame;
        frame["id"] = json!(self.next);
        self.socket
            .send(Message::text(frame.to_string()))
            .await
            .unwrap();
        self.next
    }

    /// Reads one frame within `patience`, keeping a call event aside.
    async fn read(&mut self, patience: Duration) -> Option<Value> {
        let message = tokio::time::timeout(patience, self.socket.next())
            .await
            .ok()??
            .ok()?;
        let Message::Text(text) = message else {
            return Some(Value::Null);
        };
        let frame: Value = serde_json::from_str(&text).unwrap();
        if frame["event"].is_object() {
            self.events.push((Instant::now(), frame["event"].clone()));
        } else if frame["ok"] == false {
            self.refused.push(frame["error"].to_string());
        }
        Some(frame)
    }

    /// Reads until `at`.
    async fn read_until(&mut self, at: Instant) {
        while Instant::now() < at {
            self.read(at.saturating_duration_since(Instant::now()))
                .await;
        }
    }

    /// A command's reply, which must say ok.
    async fn call(&mut self, cmd: &str, params: Value) -> Value {
        let id = self.send(json!({"cmd": cmd, "params": params})).await;
        loop {
            let frame = self
                .read(Duration::from_secs(120))
                .await
                .unwrap_or_else(|| panic!("{cmd}: no answer"));
            if frame["id"] == id && frame.get("sub").is_none() {
                assert_eq!(frame["ok"], true, "{cmd}: {frame}");
                return frame["result"].clone();
            }
        }
    }

    /// Takes any frames already waiting, without waiting for more.
    async fn drain(&mut self) {
        while self.read(Duration::from_millis(1)).await.is_some() {}
    }

    /// The latest state the call said it is in, and whether it listens.
    fn listening(&self, after: Instant) -> Option<(bool, bool)> {
        self.events
            .iter()
            .rev()
            .filter(|(at, event)| *at >= after && event["type"] == "state")
            .map(|(_, event)| {
                (
                    event["state"] == "listening",
                    event["state"] == "listening" || event["listening"] == true,
                )
            })
            .next()
    }
}

/// One turn as the client saw it, and the desk's marks for it.
struct Turn {
    seq: u32,
    clip: String,
    speech_ms: u64,
    /// The quiet after the last voiced frame before the turn was ended: the
    /// client's own pause, or, on the new path, until the desk's commit
    /// reached the client.
    pause_ms: u64,
    heard: Option<u64>,
    first_sound: Option<u64>,
    words: String,
    /// The lines said for the turn, in order, as the client was shown them.
    said: Vec<String>,
    desk: BTreeMap<String, u64>,
    from: String,
    /// The local front's route for the turn, from its line.
    route: String,
    /// What became of the turn's speculative start: `hit`, `miss`,
    /// `cancelled`, or `-` for none.
    spec: String,
    /// The verdict on the pause that committed, from `pauses=`.
    verdict: String,
    /// The desk committed before the clip's voice was over.
    cut: bool,
    timed_out: bool,
    /// On the new path, the client's times from the commit reaching it,
    /// placed on the desk's clock once its marks are read: the desk heard
    /// the last voiced frame, the client did not.
    after_commit: Option<(Option<u64>, Option<u64>)>,
}

impl Turn {
    fn new(seq: u32, path: &Path, speech_ms: u64) -> Turn {
        Turn {
            seq,
            clip: path.file_name().unwrap().to_string_lossy().into_owned(),
            speech_ms,
            pause_ms: 0,
            heard: None,
            first_sound: None,
            words: String::new(),
            said: Vec::new(),
            desk: BTreeMap::new(),
            from: "-".into(),
            route: "-".into(),
            spec: "-".into(),
            verdict: "-".into(),
            cut: false,
            timed_out: true,
            after_commit: None,
        }
    }

    /// The desk's marks for the turn, and the client's times on its clock.
    fn marked(&mut self, from: String, verdict: String, marks: BTreeMap<String, u64>) {
        if let (Some((heard, first_sound)), Some(commit)) = (self.after_commit, marks.get("commit"))
        {
            self.heard = heard.map(|ms| commit + ms);
            self.first_sound = first_sound.map(|ms| commit + ms);
        }
        self.from = from;
        self.verdict = verdict;
        self.desk = marks;
    }

    /// What the client saw after `after`: when the first clip of any line
    /// came, and every line said, once each, latest text.
    fn saw(&mut self, door: &Door, after: Instant, zero: Instant) {
        let since = |at: Instant| at.saturating_duration_since(zero).as_millis() as u64;
        self.first_sound = door
            .events
            .iter()
            .find(|(at, event)| *at >= after && event["type"] == "clip" && event["data"] != "")
            .map(|(at, _)| since(*at));
        let mut lines: Vec<(String, String)> = Vec::new();
        for (_, event) in door.events.iter().filter(|(at, _)| *at >= after) {
            if event["type"] != "said" {
                continue;
            }
            let (id, text) = (
                event["id"].to_string(),
                event["text"].as_str().unwrap_or_default(),
            );
            match lines.iter_mut().find(|(line, _)| *line == id) {
                Some((_, said)) => *said = text.to_string(),
                None => lines.push((id, text.to_string())),
            }
        }
        self.said = lines.into_iter().map(|(_, text)| text).collect();
        self.words = door
            .events
            .iter()
            .find(|(_, event)| event["type"] == "heard" && event["seq"] == self.seq)
            .and_then(|(_, event)| event["text"].as_str())
            .unwrap_or_default()
            .to_string();
    }
}

/// A clip as the microphone hears it from just before its voice: the
/// samples from there, where its voice ends in them, and how long it speaks.
fn heard_from(path: &Path) -> (Vec<i16>, usize, u64) {
    let clip = samples(path);
    let (onset, end) = voiced(&clip);
    let from = onset.saturating_sub(PREROLL);
    (
        clip[from..].to_vec(),
        end - from,
        ((end - onset) * 1000 / RATE) as u64,
    )
}

/// Plays one clip into the call as the old window would, ends the turn
/// after `pause` of quiet past its last voiced frame, and waits until the
/// call listens again.
async fn say_old(door: &mut Door, call: &str, seq: u32, path: &Path, pause: Duration) -> Turn {
    let (clip, end, speech_ms) = heard_from(path);
    let pause_samples = pause.as_millis() as usize * RATE / 1000;
    // What the microphone hears: the clip from just before the voice, and
    // the room's quiet once the clip runs out.
    let mut heard: Vec<i16> = clip[..clip.len().min(end + pause_samples)].to_vec();
    heard.resize(end + pause_samples, 0);
    door.events.clear();
    let started = Instant::now();
    let at_sample =
        |sample: usize| started + Duration::from_micros(sample as u64 * 1_000_000 / RATE as u64);
    let last_voice = at_sample(end);
    let mut index = 0u32;
    let mut sent = 0;
    while sent + CHUNK <= heard.len() {
        // A chunk goes out once the microphone has all of it.
        door.read_until(at_sample(sent + CHUNK)).await;
        door.send(json!({"cmd": "voice.audio", "params": {"callId": call, "seq": seq, "index": index, "data": pcm(&heard[sent..sent + CHUNK]), "final": false}})).await;
        index += 1;
        sent += CHUNK;
    }
    door.read_until(last_voice + pause).await;
    let mut turn = Turn::new(seq, path, speech_ms);
    turn.pause_ms = last_voice.elapsed().as_millis() as u64;
    door.send(json!({"cmd": "voice.audio", "params": {"callId": call, "seq": seq, "index": index, "data": pcm(&heard[sent..]), "final": true, "silenceMs": turn.pause_ms}})).await;
    let ended = Instant::now();
    turn.timed_out = !answered(door, seq, false).await;
    turn.heard =
        heard_at(door, seq).map(|at| at.saturating_duration_since(last_voice).as_millis() as u64);
    turn.saw(door, ended, last_voice);
    turn
}

/// When the client was told what turn `seq` heard.
fn heard_at(door: &Door, seq: u32) -> Option<Instant> {
    door.events
        .iter()
        .find(|(_, event)| event["type"] == "heard" && event["seq"] == seq)
        .map(|(at, _)| *at)
}

/// Waits until turn `seq` was heard and the call listens again: back to
/// listening, or, with `while_thinking`, thinking while it listens (the
/// window listens then). Whether it did within [`TURN_PATIENCE`].
async fn answered(door: &mut Door, seq: u32, while_thinking: bool) -> bool {
    let deadline = Instant::now() + TURN_PATIENCE;
    while Instant::now() < deadline {
        door.read(Duration::from_millis(200)).await;
        let Some(heard) = heard_at(door, seq) else {
            continue;
        };
        if let Some((listening, listens)) = door.listening(heard)
            && (listening || (while_thinking && listens))
        {
            return true;
        }
    }
    false
}

/// Plays one clip into a call the desk ends turns on, as the window would:
/// the microphone in 40 ms pieces as it hears them, from just before the
/// voice and on through the quiet after it, until the desk commits the
/// turn; then waits until the call listens again and the work it handed
/// over, if any, is over. `index` is the call's next piece.
async fn say_new(door: &mut Door, call: &str, index: &mut u32, path: &Path) -> Turn {
    let (clip, end, speech_ms) = heard_from(path);
    door.events.clear();
    let started = Instant::now();
    let at_sample =
        |sample: usize| started + Duration::from_micros(sample as u64 * 1_000_000 / RATE as u64);
    let last_voice = at_sample(end);
    let mut sent = 0;
    let commit = loop {
        let commit = door
            .events
            .iter()
            .find(|(_, event)| event["type"] == "endpoint" && event["kind"] == "commit");
        if let Some((at, event)) = commit {
            break Some((*at, u32::try_from(event["seq"].as_u64().unwrap()).unwrap()));
        }
        if Instant::now() > last_voice + QUIET_CAP {
            break None;
        }
        door.read_until(at_sample(sent + PIECE)).await;
        let mut piece = clip
            .get(sent..(sent + PIECE).min(clip.len()))
            .unwrap_or_default()
            .to_vec();
        piece.resize(PIECE, 0);
        door.send(json!({"cmd": "voice.listen", "params": {"callId": call, "index": *index, "data": pcm(&piece)}})).await;
        *index += 1;
        sent += PIECE;
    };
    let started_seq = door
        .events
        .iter()
        .rev()
        .find(|(_, event)| event["type"] == "endpoint" && event["kind"] == "start")
        .and_then(|(_, event)| event["seq"].as_u64())
        .map_or(0, |seq| u32::try_from(seq).unwrap());
    let Some((committed, seq)) = commit else {
        let mut turn = Turn::new(started_seq, path, speech_ms);
        turn.pause_ms = last_voice.elapsed().as_millis() as u64;
        return turn;
    };
    let mut turn = Turn::new(seq, path, speech_ms);
    turn.cut = committed < last_voice;
    turn.pause_ms = committed.saturating_duration_since(last_voice).as_millis() as u64;
    turn.timed_out = !answered(door, seq, true).await;
    // Work handed over is said when it is done: wait for it, so its result
    // is not said over the next turn.
    let deadline = Instant::now() + WORK_PATIENCE;
    while Instant::now() < deadline
        && !door
            .listening(committed)
            .is_some_and(|(listening, _)| listening)
    {
        door.read(Duration::from_millis(200)).await;
    }
    turn.saw(door, committed, committed);
    turn.after_commit = Some((
        heard_at(door, seq).map(|at| at.saturating_duration_since(committed).as_millis() as u64),
        turn.first_sound,
    ));
    turn
}

/// The desk's `[voice] marks` line for turn `seq` of `call`, as marks in ms,
/// with its clock zero and the verdict on the pause that committed.
fn desk_marks(log: &str, call: &str, seq: u32) -> Option<(String, String, BTreeMap<String, u64>)> {
    let head = format!("[voice] marks call={call} seq={seq} ");
    let line = log.lines().find(|line| line.starts_with(&head))?;
    let resumed = format!("[voice] resumed call={call} seq={seq} ");
    let resumed = log
        .lines()
        .filter_map(|line| line.strip_prefix(&resumed))
        .filter_map(|rest| {
            rest.split_whitespace()
                .next()?
                .strip_prefix("after_commit=")
        })
        .filter_map(|ms| ms.strip_suffix("ms")?.parse::<u64>().ok())
        .next();
    let mut from = String::new();
    let mut verdict = "-".to_string();
    let mut marks = BTreeMap::new();
    for pair in line[head.len()..].split_whitespace() {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key == "from" {
            from = value.to_string();
        } else if key == "pauses" {
            if let Some((_, last)) = value
                .rsplit(',')
                .next()
                .and_then(|last| last.split_once(':'))
            {
                verdict = last.to_string();
            }
        } else if let Some(ms) = value.strip_suffix("ms").and_then(|ms| ms.parse().ok()) {
            marks.insert(key.to_string(), ms);
        }
    }
    if let Some(ms) = resumed {
        marks.insert("resumed".into(), ms);
    }
    Some((from, verdict, marks))
}

/// What became of turn `seq`'s speculative start, from its marks line.
fn desk_spec(log: &str, call: &str, seq: u32) -> Option<String> {
    let head = format!("[voice] marks call={call} seq={seq} ");
    log.lines()
        .find(|line| line.starts_with(&head))?
        .split_whitespace()
        .find_map(|pair| pair.strip_prefix("spec="))
        .map(str::to_string)
}

/// Every speculation of `call` by what became of it and why, from the
/// desk's `[voice] spec` lines: one a speculation, cancelled ones included.
fn spec_outcomes(log: &str, call: &str) -> String {
    let head = format!("[voice] spec call={call} ");
    let mut counted = BTreeMap::<String, usize>::new();
    for rest in log.lines().filter_map(|line| line.strip_prefix(&head)) {
        let field = |name: &str| {
            rest.split_whitespace()
                .find_map(|pair| pair.strip_prefix(name))
                .unwrap_or("-")
                .to_string()
        };
        *counted
            .entry(format!("{}\t{}", field("outcome="), field("why=")))
            .or_default() += 1;
    }
    let mut out = String::from(
        "\nspeculation\twhy\tcount\t(every speculation on the call, turn 1 included)\n",
    );
    for (outcome, count) in counted {
        let _ = writeln!(out, "{outcome}\t{count}");
    }
    out
}

/// The local front's route for turn `seq` of `call`, from its line.
fn front_route(log: &str, call: &str, seq: u32) -> Option<String> {
    let head = format!("[voice] local front call={call} seq={seq} route=");
    log.lines()
        .find_map(|line| line.strip_prefix(&head))
        .and_then(|rest| rest.split_whitespace().next())
        .map(str::to_string)
}

/// The value at quantile `q` of `values`, nearest rank.
fn quantile(values: &[u64], q: f64) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = ((q * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    Some(sorted[rank - 1])
}

fn load() -> String {
    Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .or_else(|| std::fs::read_to_string("/proc/loadavg").ok())
        .unwrap_or_else(|| "unknown".into())
}

/// The report: a row per turn, then p50/p90 per mark over the warm turns
/// (every turn after the first, whose numbers carry the call's cold start),
/// first words by how the turn was committed, the front's routes, and the
/// turns that went wrong.
fn report(turns: &[Turn], header: &str) -> String {
    let columns: Vec<&str> = DESK_MARKS
        .iter()
        .copied()
        .chain(["stt", "c_heard", "c_first_sound"])
        .collect();
    let value = |turn: &Turn, column: &str| match column {
        "stt" => stt_ms(turn),
        "c_heard" => turn.heard,
        "c_first_sound" => turn.first_sound,
        mark => turn.desk.get(mark).copied(),
    };
    let mut out = String::new();
    let _ = writeln!(out, "{header}");
    let _ = writeln!(
        out,
        "All in ms after the last voiced frame, but `resumed` (after commit) and `stt` (decode after commit). Desk marks from `[voice] marks`; c_ = what the client saw."
    );
    let _ = write!(out, "\nseq\tclip\tspeech\tpause\tfrom\tverdict\troute");
    for column in &columns {
        let _ = write!(out, "\t{column}");
    }
    let _ = writeln!(out, "\twords\tsaid");
    for turn in turns {
        let _ = write!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            turn.seq, turn.clip, turn.speech_ms, turn.pause_ms, turn.from, turn.verdict, turn.route
        );
        for column in &columns {
            let cell = value(turn, column).map_or_else(|| "-".to_string(), |ms| ms.to_string());
            let _ = write!(out, "\t{cell}");
        }
        let mut flags = String::new();
        if turn.timed_out {
            flags.push_str(" [timed out]");
        }
        if turn.cut {
            flags.push_str(" [cut mid-clip]");
        }
        let _ = writeln!(out, "\t{}{flags}\t{}", turn.words, turn.said.join(" | "));
    }
    let warm = turns.get(1..).unwrap_or_default();
    let _ = writeln!(
        out,
        "\nmark\tn\tp50\tp90\t(warm turns 2..{}; turn 1 left out as the call's cold start)",
        turns.len()
    );
    for column in &columns {
        let values: Vec<u64> = warm.iter().filter_map(|turn| value(turn, column)).collect();
        let _ = writeln!(out, "{column}\t{}", spread(&values));
    }
    let _ = writeln!(
        out,
        "\nfirst words (handed) by the pause that committed\tn\tp50\tp90\t(warm turns)"
    );
    for (name, verdict) in [
        ("finished (550)", Some("finished")),
        ("unfinished (1200)", Some("unfinished")),
        ("unjudged (1200, no draft in time)", Some("-")),
        ("all", None),
    ] {
        let values: Vec<u64> = warm
            .iter()
            .filter(|turn| verdict.is_none_or(|verdict| turn.verdict == verdict))
            .filter_map(|turn| turn.desk.get("handed").copied())
            .collect();
        let _ = writeln!(out, "{name}\t{}", spread(&values));
    }
    let _ = writeln!(
        out,
        "\nfirst words (handed) on finished phrases by speculation\tn\tp50\tp90\t(warm turns)"
    );
    let mut specs: Vec<&str> = warm.iter().map(|turn| turn.spec.as_str()).collect();
    specs.sort_unstable();
    specs.dedup();
    for spec in specs {
        let values: Vec<u64> = warm
            .iter()
            .filter(|turn| turn.verdict == "finished" && turn.spec == spec)
            .filter_map(|turn| turn.desk.get("handed").copied())
            .collect();
        let turns = warm.iter().filter(|turn| turn.spec == spec).count();
        let _ = writeln!(out, "{spec} ({turns} turns)\t{}", spread(&values));
    }
    let mut routes = BTreeMap::<&str, usize>::new();
    for turn in turns {
        *routes.entry(turn.route.as_str()).or_default() += 1;
    }
    let _ = writeln!(
        out,
        "\nroute\tturns\t(every turn; - is no local front line)"
    );
    for (route, count) in routes {
        let _ = writeln!(out, "{route}\t{count}");
    }
    let _ = writeln!(out, "\nturns that went wrong");
    for turn in turns {
        let mut wrong = Vec::new();
        if turn.timed_out {
            wrong.push("timed out".to_string());
        }
        if turn.cut {
            wrong.push("committed before the clip's voice was over".to_string());
        }
        if turn.said.is_empty() && turn.route != "silent" {
            wrong.push("nothing said".to_string());
        }
        // A hand-off's result is a second line, said when the work is done.
        if turn.said.len() > 1 && turn.route != "handoff" {
            wrong.push(format!("{} lines said", turn.said.len()));
        }
        if !wrong.is_empty() {
            let _ = writeln!(out, "{}\t{}\t{}", turn.seq, turn.clip, wrong.join("; "));
        }
    }
    let _ = writeln!(
        out,
        "\nhearing by speech length\tn\tstt p50\tstt max\t(every turn: the model is loaded before the first)"
    );
    for (name, lengths) in [
        ("under 4 s", 0..4_000),
        ("4 to 8 s", 4_000..8_000),
        ("over 8 s", 8_000..u64::MAX),
    ] {
        let values: Vec<u64> = turns
            .iter()
            .filter(|turn| lengths.contains(&turn.speech_ms))
            .filter_map(stt_ms)
            .collect();
        let shown = |value: Option<u64>| value.map_or_else(|| "-".to_string(), |ms| ms.to_string());
        let _ = writeln!(
            out,
            "{name}\t{}\t{}\t{}",
            values.len(),
            shown(quantile(&values, 0.5)),
            shown(values.iter().max().copied())
        );
    }
    out
}

/// `n`, p50 and p90 of `values`, tab-separated.
fn spread(values: &[u64]) -> String {
    let shown = |q| quantile(values, q).map_or_else(|| "-".to_string(), |ms| ms.to_string());
    format!("{}\t{}\t{}", values.len(), shown(0.5), shown(0.9))
}

/// How long the desk took to hear a turn after it was over: its words, less
/// its commit.
fn stt_ms(turn: &Turn) -> Option<u64> {
    turn.desk
        .get("stt_final")?
        .checked_sub(*turn.desk.get("commit")?)
}

/// Copies the model `id` from the owner's models into the desk's, as an
/// install leaves it: its directory, with the manifest the desk reads.
fn seed_model(models: &Path, root: &Path, id: &str) {
    let from = models.join(id);
    assert!(
        from.join("model.json").is_file(),
        "{}: needs the model as a desk keeps it, with its model.json",
        from.display()
    );
    let to = root.join("speech-models").join(id);
    std::fs::create_dir_all(&to).unwrap();
    for entry in std::fs::read_dir(&from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

#[test]
#[ignore = "needs Ollama with the models pulled, the desk's speech models and recorded clips: `make voice-bench`"]
fn voice_bench() {
    let binary = required(
        "HOTLINE_VOICE_BENCH_BIN",
        "the hotline binary to measure, built for release",
    );
    let clips = required(
        "HOTLINE_VOICE_BENCH_CLIPS",
        "the directory the script's clips are under",
    );
    let models = required(
        "HOTLINE_VOICE_BENCH_MODELS",
        "a directory of speech models as a desk keeps them",
    );
    let route = match setting("HOTLINE_VOICE_BENCH_PATH").as_deref() {
        None | Some("new") => Route::New,
        Some("old") => Route::Old,
        Some(other) => panic!("HOTLINE_VOICE_BENCH_PATH is new or old, not {other}"),
    };
    let model = setting("HOTLINE_VOICE_BENCH_MODEL").unwrap_or_else(|| "gemma4:e4b-mlx".into());
    let front = match setting("HOTLINE_VOICE_BENCH_FRONT").as_deref() {
        Some("off" | "none") => None,
        Some(front) => Some(front.to_string()),
        None if route == Route::New => Some("gemma4:26b-mlx".into()),
        None => None,
    };
    let stt = hearing(
        setting("HOTLINE_VOICE_BENCH_STT")
            .as_deref()
            .unwrap_or("parakeet-tdt-110m-en"),
    );
    let ollama =
        setting("HOTLINE_VOICE_BENCH_OLLAMA").unwrap_or_else(|| "http://127.0.0.1:11434".into());
    let acknowledge = setting("HOTLINE_VOICE_BENCH_ACK").as_deref() != Some("off");
    let speculate = setting("HOTLINE_VOICE_BENCH_SPEC").as_deref() != Some("off");
    // Each run's teammate is new to Ollama, as a first call to a teammate
    // is: the local front's prompt names its goal, and the same prompt run
    // after run would be read from Ollama's cache before the call began.
    let goal = format!("Answer on calls. (Bench run {}.)", uuid::Uuid::new_v4());
    let pause = Duration::from_millis(
        setting("HOTLINE_VOICE_BENCH_PAUSE").map_or(WINDOW_PAUSE_MS, |ms| ms.parse().unwrap()),
    );
    let script: Value = serde_json::from_str(include_str!("voice_bench/script.json")).unwrap();
    let mut script: Vec<PathBuf> = script["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|clip| clips.join(clip.as_str().unwrap()))
        .collect();
    if let Some(turns) = setting("HOTLINE_VOICE_BENCH_TURNS") {
        script.truncate(turns.parse().unwrap());
    }
    for clip in &script {
        assert!(clip.is_file(), "{}: missing", clip.display());
    }

    // A throwaway desk, never the owner's or the dev window's.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("desk");
    std::fs::create_dir_all(root.join("workspace")).unwrap();
    seed_model(&models, &root, &stt);
    seed_model(&models, &root, "phonon-31m-en");
    let log_path = dir.path().join("serve.log");
    let mut args = vec![
        "serve".to_string(),
        "--store".into(),
        "file".into(),
        "--capabilities".into(),
        "agents".into(),
    ];
    args.extend(listen_args(&free_address()));
    // Declared after the directory, so dropped first: a failed run stops
    // the server before its data directory goes.
    let server = Served(Some(
        Command::new(&binary)
            .args(&args)
            .arg("--data")
            .arg(&root)
            .env_remove("HOTLINE_DATA_DIR")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log_path).unwrap())
            .spawn()
            .unwrap(),
    ));
    until("the server writes door.json", || {
        root.join("door.json").exists()
    });
    let load_before = load();
    let log = || std::fs::read_to_string(&log_path).unwrap_or_default();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (turns, tools, warm, call) = runtime.block_on(async {
        let mut door = Door::open(&root).await;
        door.call("credential.connect_local", json!({"baseUrl": ollama}))
            .await;
        // The least a Hotline Agent teammate can hold: workspace reach on
        // the throwaway workspace (no machine reach, so its shell runs in
        // the sandbox and writes only there), no MCP servers, no computer,
        // no background work, and no web search, which the desk otherwise
        // lends every teammate. There is no switch for no tools at all.
        let created = door
            .call(
                "persona.create",
                json!({"draft": {"name": "Bench", "goal": goal, "cwd": root.join("workspace"), "backendId": "hotline", "modelId": format!("ollama/{model}"), "backgroundWork": false}}),
            )
            .await;
        assert!(
            created["reach"].is_null() || created["reach"] == "workspace",
            "the bench teammate reaches past its workspace: {created}"
        );
        let persona = created["id"].as_str().unwrap().to_string();
        let updated = door
            .call(
                "persona.update",
                json!({"id": persona, "patch": {"webSearchPolicy": {"mode": "none", "providers": []}}}),
            )
            .await;
        assert_eq!(
            updated["webSearchPolicy"]["mode"], "none",
            "the bench teammate keeps web search: {updated}"
        );
        let mut voice = json!({
            "front": {"provider": "turn-by-turn"},
            "stt": {"provider": "local", "model": stt},
            "tts": {"provider": "local", "model": "phonon-31m-en"},
            "dispatcher": {"provider": "ollama", "model": model},
            "acknowledge": acknowledge,
        });
        if let Some(front) = &front {
            voice["localFront"] = json!({"model": front, "speculate": speculate});
        }
        door.call("settings.update", json!({"patch": {"voice": voice}}))
            .await;
        let call = uuid::Uuid::new_v4().to_string();
        let mut start = json!({"callId": call, "personaId": persona, "streamAudio": true, "mode": "pipeline"});
        if route == Route::New {
            // As the window asks, with its language.
            start["endpoint"] = json!(true);
            start["locale"] = json!("en-US");
        }
        let started = door.call("voice.call_start", start).await;
        match route {
            Route::New => assert_eq!(
                started["endpoint"], true,
                "the desk will not end this call's turns: {started}"
            ),
            Route::Old => assert!(
                started["input"]
                    .as_array()
                    .is_some_and(|input| input.iter().any(|kind| kind == "audio/pcm")),
                "the call takes no live PCM: {started}"
            ),
        }
        door.send(json!({"sub": {"call": call}})).await;
        // The call loads its models as it starts; the person says hello a
        // moment later, as on a real call, once a local front is warm.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let mut warm = None;
        if front.is_some() {
            let deadline = Instant::now() + Duration::from_secs(90);
            while Instant::now() < deadline {
                let log = log();
                if let Some(line) = log
                    .lines()
                    .find(|line| line.contains("local front ready") || line.contains("no local front"))
                {
                    warm = Some(line.to_string());
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        door.drain().await;
        let mut turns = Vec::new();
        let mut index = 0u32;
        for (at, clip) in script.iter().enumerate() {
            let mut turn = match route {
                Route::Old => {
                    let seq = u32::try_from(at).unwrap() + 1;
                    say_old(&mut door, &call, seq, clip, pause).await
                }
                Route::New => say_new(&mut door, &call, &mut index, clip).await,
            };
            // The desk writes its line when its first clip goes out.
            tokio::time::sleep(Duration::from_millis(200)).await;
            let log = log();
            if let Some((from, verdict, marks)) = desk_marks(&log, &call, turn.seq) {
                turn.marked(from, verdict, marks);
            }
            if let Some(route) = front_route(&log, &call, turn.seq) {
                turn.route = route;
            }
            if let Some(spec) = desk_spec(&log, &call, turn.seq) {
                turn.spec = spec;
            }
            eprintln!(
                "turn {} {}: route {} handed {:?} words {:?} said {:?}",
                turn.seq,
                turn.clip,
                turn.route,
                turn.desk.get("handed"),
                turn.words,
                turn.said
            );
            turns.push(turn);
            door.read_until(Instant::now() + BETWEEN_TURNS).await;
        }
        let ledger = door
            .call("teammate.tools", json!({"personaId": persona}))
            .await;
        let _ = door.call("voice.call_end", json!({"callId": call})).await;
        let tools: Vec<String> = ledger["rows"].as_array().map_or_else(
            || vec![format!("no ledger ({ledger})")],
            |rows| {
                rows.iter()
                    .map(|row| {
                        format!(
                            "{}:{}",
                            row["name"].as_str().unwrap_or_default(),
                            row["state"].as_str().unwrap_or_default()
                        )
                    })
                    .collect()
            },
        );
        if !door.refused.is_empty() {
            eprintln!("refused by the desk: {:?}", door.refused);
        }
        (turns, tools, warm, call)
    });
    let load_after = load();
    let header = format!(
        "voice bench: {} turns, path {}, local front {}{}, teammate ollama/{model}, hearing local/{stt}, voice local/phonon-31m-en, acknowledge {}, {}\nload average before {load_before}, after {load_after}\nfront: {}\nthe teammate held: {}",
        turns.len(),
        match route {
            Route::New => "new (desk ends turns, voice.listen in 40 ms pieces)",
            Route::Old => "old (client ends turns)",
        },
        front
            .as_deref()
            .map_or("none".into(), |front| format!("ollama/{front}")),
        if front.is_some() && !speculate {
            " (no speculation)"
        } else {
            ""
        },
        if acknowledge { "on" } else { "off" },
        match route {
            Route::New => "the desk's pause".to_string(),
            Route::Old => format!("client pause {} ms", pause.as_millis()),
        },
        warm.as_deref().unwrap_or("-"),
        if tools.is_empty() {
            "-".to_string()
        } else {
            tools.join(",")
        },
    );
    let mut text = report(&turns, &header);
    text.push_str(&spec_outcomes(&log(), &call));
    println!("{text}");
    if let Some(out) = setting("HOTLINE_VOICE_BENCH_OUT") {
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("report.tsv"), &text).unwrap();
        std::fs::copy(&log_path, out.join("serve.log")).unwrap();
        // The call's own thread: what was said and what the teammate wrote,
        // which the report shows only as said.
        if let Ok(calls) = std::fs::read_dir(root.join("calls")) {
            for call in calls.flatten() {
                let _ = std::fs::copy(call.path(), out.join(call.file_name()));
            }
        }
        println!("kept in {}", out.display());
    }
    server.stop();
    assert!(
        turns.iter().any(|turn| turn.desk.contains_key("handed")),
        "no turn was answered aloud; see the desk's log"
    );
}
