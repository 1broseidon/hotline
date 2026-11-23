//! How long a Turn by turn call to a teammate takes to answer, turn by turn,
//! on local models only: the desk's Parakeet hears, the teammate thinks on
//! Ollama, Phonon speaks. A real `hotline serve`, the binary `make
//! voice-bench` builds for release, runs on a throwaway data directory; the
//! harness places one call to a teammate over the loopback Door, as the
//! window does, and plays recorded clips into it as the window's microphone
//! would, in real time, as live PCM (`voice.audio`), ending each turn after
//! the window's own pause. It prints, per turn and as p50/p90, the desk's
//! `[voice] marks` line (every mark after the last voiced frame) and what the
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
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

const RATE: usize = 16_000;
/// The window sends live PCM a fifth of a second at a time (`ui/src/voice/stream.ts`).
const CHUNK: usize = RATE / 5;
/// And from this long before the voice began (`PREROLL_MS`, `ui/src/voice/call.ts`).
const PREROLL: usize = RATE * 2 / 5;
/// The window's pause before it ends an audio turn (`AUDIO_SILENCE_MS`, `ui/src/voice/turn.ts`).
const WINDOW_PAUSE_MS: u64 = 1200;
/// A 10 ms frame is voiced above -45 dBFS, as the endpoint clips' truth was made.
const VOICED_RMS: f64 = 0.005_623;
/// The longest a turn may take before the harness gives up on it and goes on.
const TURN_PATIENCE: Duration = Duration::from_secs(180);
/// The quiet between the call's last reply and the next thing said.
const BETWEEN_TURNS: Duration = Duration::from_millis(800);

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

/// Where the voice starts and ends in a clip, in samples: the first and the
/// end of the last voiced 10 ms frame.
fn voiced(clip: &[i16]) -> (usize, usize) {
    let frame = RATE / 100;
    let loud: Vec<usize> = clip
        .chunks(frame)
        .enumerate()
        .filter(|(_, frame)| {
            let energy: f64 = frame
                .iter()
                .map(|sample| (f64::from(*sample) / 32_768.0).powi(2))
                .sum();
            (energy / frame.len() as f64).sqrt() > VOICED_RMS
        })
        .map(|(index, _)| index)
        .collect();
    let (first, last) = (loud.first().copied(), loud.last().copied());
    let (first, last) = first.zip(last).expect("a clip with a voice in it");
    (first * frame, ((last + 1) * frame).min(clip.len()))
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
        }
        Some(frame)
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
}

/// One turn as the client saw it, and the desk's marks for it.
struct Turn {
    seq: u32,
    clip: String,
    speech_ms: u64,
    /// The pause the client waited after the last voiced frame.
    pause_ms: u64,
    heard: Option<u64>,
    first_sound: Option<u64>,
    words: String,
    desk: BTreeMap<String, u64>,
    from: String,
    timed_out: bool,
}

/// Plays one clip into the call as the window would, ends the turn after
/// `pause` of quiet past its last voiced frame, and waits until the call
/// listens again.
async fn say(door: &mut Door, call: &str, seq: u32, path: &Path, pause: Duration) -> Turn {
    let clip = samples(path);
    let (onset, end) = voiced(&clip);
    let from = onset.saturating_sub(PREROLL);
    let pause_samples = pause.as_millis() as usize * RATE / 1000;
    // What the microphone hears: the clip from just before the voice, and
    // the room's quiet once the clip runs out.
    let mut heard: Vec<i16> = clip[from..clip.len().min(end + pause_samples)].to_vec();
    heard.resize(end - from + pause_samples, 0);
    door.events.clear();
    let started = Instant::now();
    let at_sample =
        |sample: usize| started + Duration::from_micros(sample as u64 * 1_000_000 / RATE as u64);
    let last_voice = at_sample(end - from);
    let mut index = 0u32;
    let mut sent = 0;
    while sent + CHUNK <= heard.len() {
        // A chunk goes out once the microphone has all of it.
        let due = at_sample(sent + CHUNK);
        while Instant::now() < due {
            door.read(due.saturating_duration_since(Instant::now()))
                .await;
        }
        door.send(json!({"cmd": "voice.audio", "params": {"callId": call, "seq": seq, "index": index, "data": pcm(&heard[sent..sent + CHUNK]), "final": false}})).await;
        index += 1;
        sent += CHUNK;
    }
    let endpoint = last_voice + pause;
    while Instant::now() < endpoint {
        door.read(endpoint.saturating_duration_since(Instant::now()))
            .await;
    }
    let pause_ms = last_voice.elapsed().as_millis() as u64;
    door.send(json!({"cmd": "voice.audio", "params": {"callId": call, "seq": seq, "index": index, "data": pcm(&heard[sent..]), "final": true, "silenceMs": pause_ms}})).await;
    let since_voice = |at: Instant| at.saturating_duration_since(last_voice).as_millis() as u64;
    let deadline = Instant::now() + TURN_PATIENCE;
    let mut heard_at = None;
    let mut timed_out = true;
    while Instant::now() < deadline {
        let Some(_) = door.read(Duration::from_millis(200)).await else {
            continue;
        };
        heard_at = heard_at.or_else(|| {
            door.events
                .iter()
                .find(|(_, event)| event["type"] == "heard" && event["seq"] == seq)
                .map(|(at, _)| *at)
        });
        if heard_at.is_some()
            && door.events.iter().any(|(at, event)| {
                Some(*at) > heard_at && event["type"] == "state" && event["state"] == "listening"
            })
        {
            timed_out = false;
            break;
        }
    }
    let first_sound = door
        .events
        .iter()
        .find(|(_, event)| event["type"] == "clip" && event["data"] != "")
        .map(|(at, _)| since_voice(*at));
    let words = door
        .events
        .iter()
        .find(|(_, event)| event["type"] == "heard")
        .and_then(|(_, event)| event["text"].as_str())
        .unwrap_or_default()
        .to_string();
    Turn {
        seq,
        clip: path.file_name().unwrap().to_string_lossy().into_owned(),
        speech_ms: ((end - onset) * 1000 / RATE) as u64,
        pause_ms,
        heard: heard_at.map(since_voice),
        first_sound,
        words,
        desk: BTreeMap::new(),
        from: "-".into(),
        timed_out,
    }
}

/// The desk's `[voice] marks` line for turn `seq` of `call`, as marks in ms.
fn desk_marks(log: &str, call: &str, seq: u32) -> Option<(String, BTreeMap<String, u64>)> {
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
    let mut marks = BTreeMap::new();
    for pair in line[head.len()..].split_whitespace() {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key == "from" {
            from = value.to_string();
        } else if let Some(ms) = value.strip_suffix("ms").and_then(|ms| ms.parse().ok()) {
            marks.insert(key.to_string(), ms);
        }
    }
    if let Some(ms) = resumed {
        marks.insert("resumed".into(), ms);
    }
    Some((from, marks))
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
/// (every turn after the first, whose numbers carry the call's cold start).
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
    let _ = write!(out, "\nseq\tclip\tspeech\tpause\tfrom");
    for column in &columns {
        let _ = write!(out, "\t{column}");
    }
    let _ = writeln!(out, "\twords");
    for turn in turns {
        let _ = write!(
            out,
            "{}\t{}\t{}\t{}\t{}",
            turn.seq, turn.clip, turn.speech_ms, turn.pause_ms, turn.from
        );
        for column in &columns {
            let cell = value(turn, column).map_or_else(|| "-".to_string(), |ms| ms.to_string());
            let _ = write!(out, "\t{cell}");
        }
        let flag = if turn.timed_out { " [timed out]" } else { "" };
        let _ = writeln!(out, "\t{}{flag}", turn.words);
    }
    let warm = turns.get(1..).unwrap_or_default();
    let _ = writeln!(
        out,
        "\nmark\tn\tp50\tp90\t(warm turns 2..{}; turn 1 left out as the call's cold start)",
        turns.len()
    );
    for column in &columns {
        let values: Vec<u64> = warm.iter().filter_map(|turn| value(turn, column)).collect();
        let shown = |q| quantile(&values, q).map_or_else(|| "-".to_string(), |ms| ms.to_string());
        let _ = writeln!(
            out,
            "{column}\t{}\t{}\t{}",
            values.len(),
            shown(0.5),
            shown(0.9)
        );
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
#[ignore = "needs Ollama with the model pulled, the desk's speech models and recorded clips: `make voice-bench`"]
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
    let model = setting("HOTLINE_VOICE_BENCH_MODEL").unwrap_or_else(|| "gemma4:e4b-mlx".into());
    let stt = setting("HOTLINE_VOICE_BENCH_STT").unwrap_or_else(|| "parakeet-tdt-110m-en".into());
    let ollama =
        setting("HOTLINE_VOICE_BENCH_OLLAMA").unwrap_or_else(|| "http://127.0.0.1:11434".into());
    let acknowledge = setting("HOTLINE_VOICE_BENCH_ACK").as_deref() != Some("off");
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
    let server = Command::new(&binary)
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
        .unwrap();
    until("the server writes door.json", || {
        root.join("door.json").exists()
    });
    let load_before = load();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let turns = runtime.block_on(async {
        let mut door = Door::open(&root).await;
        door.call("credential.connect_local", json!({"baseUrl": ollama}))
            .await;
        let created = door
            .call(
                "persona.create",
                json!({"draft": {"name": "Bench", "goal": "Answer on calls.", "cwd": root.join("workspace"), "backendId": "hotline", "modelId": format!("ollama/{model}")}}),
            )
            .await;
        let persona = created["id"].as_str().unwrap().to_string();
        door.call(
            "settings.update",
            json!({"patch": {"voice": {
                "front": {"provider": "turn-by-turn"},
                "stt": {"provider": "local", "model": stt},
                "tts": {"provider": "local", "model": "phonon-31m-en"},
                "dispatcher": {"provider": "ollama", "model": model},
                "acknowledge": acknowledge,
            }}}),
        )
        .await;
        let call = uuid::Uuid::new_v4().to_string();
        let started = door
            .call(
                "voice.call_start",
                json!({"callId": call, "personaId": persona, "streamAudio": true, "mode": "pipeline"}),
            )
            .await;
        assert!(
            started["input"]
                .as_array()
                .is_some_and(|input| input.iter().any(|kind| kind == "audio/pcm")),
            "the call takes no live PCM: {started}"
        );
        door.send(json!({"sub": {"call": call}})).await;
        // The call loads its models as it starts; the person says hello a
        // moment later, as on a real call.
        tokio::time::sleep(Duration::from_secs(2)).await;
        door.drain().await;
        let mut turns = Vec::new();
        for (at, clip) in script.iter().enumerate() {
            let seq = u32::try_from(at).unwrap() + 1;
            let mut turn = say(&mut door, &call, seq, clip, pause).await;
            // The desk writes its line when its first clip goes out.
            tokio::time::sleep(Duration::from_millis(200)).await;
            let log = std::fs::read_to_string(&log_path).unwrap_or_default();
            if let Some((from, marks)) = desk_marks(&log, &call, seq) {
                turn.from = from;
                turn.desk = marks;
            }
            eprintln!(
                "turn {seq} {}: handed {:?} words {:?}",
                turn.clip,
                turn.desk.get("handed"),
                turn.words
            );
            turns.push(turn);
            tokio::time::sleep(BETWEEN_TURNS).await;
            door.drain().await;
        }
        let _ = door.call("voice.call_end", json!({"callId": call})).await;
        turns
    });
    let load_after = load();
    let header = format!(
        "voice bench: {} turns, teammate ollama/{model}, hearing local/{stt}, voice local/phonon-31m-en, acknowledge {}, client pause {} ms\nload average before {load_before}, after {load_after}",
        turns.len(),
        if acknowledge { "on" } else { "off" },
        pause.as_millis()
    );
    let text = report(&turns, &header);
    println!("{text}");
    if let Some(out) = setting("HOTLINE_VOICE_BENCH_OUT") {
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("report.tsv"), &text).unwrap();
        std::fs::copy(&log_path, out.join("serve.log")).unwrap();
        println!("kept in {}", out.display());
    }
    stop(server);
    assert!(
        turns.iter().any(|turn| turn.desk.contains_key("handed")),
        "no turn was answered aloud; see the desk's log"
    );
}
