//! A Turn by turn call whose turns the desk ends, driven over the wire as
//! the window and the phone drive it: audio heard by Silero on the desk, or
//! a client's own words and meter, and the desk alone saying where each
//! turn starts and commits.

use super::*;
use hotline_voice::endpoint::MarkKind;
use std::sync::Mutex;

/// Ears that hear every clip as one finished sentence and keep its length,
/// and a call assistant that answers anything briefly.
#[derive(Default)]
struct Ears {
    heard_ms: Mutex<Vec<usize>>,
}

#[async_trait::async_trait]
impl Speech for Ears {
    fn id(&self) -> SpeechId {
        FakeSpeech.id()
    }
    async fn transcribe(&self, clip: Clip) -> Result<String, SpeechError> {
        self.heard_ms
            .lock()
            .unwrap()
            .push((clip.bytes.len() - 44) / 32);
        Ok("Check the runners.".into())
    }
    async fn speak(&self, text: &str) -> Result<Clip, SpeechError> {
        FakeSpeech.speak(text).await
    }
}

#[async_trait::async_trait]
impl Dispatcher for Ears {
    fn id(&self) -> VoiceModel {
        ScriptDispatcher(Arc::default()).id()
    }
    async fn answer(&self, _: Context, _: &str, _: Arc<Budget>) -> Result<String, String> {
        Ok("Okay.".into())
    }
    async fn narrate(
        &self,
        _: &str,
        text: &str,
        _: &str,
        _: Arc<Budget>,
    ) -> Result<String, String> {
        Ok(text.into())
    }
    async fn rewrite(&self, _: &str, _: &str, _: &str, _: Arc<Budget>) -> Result<String, String> {
        unreachable!("a desk call has no teammate's reply to rewrite")
    }
    async fn acknowledge(&self, _: &str, _: &str, _: Arc<Budget>) -> Result<String, String> {
        unreachable!("a desk call has no teammate to acknowledge for")
    }
    async fn progress(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: Arc<Budget>,
    ) -> Result<String, String> {
        unreachable!("a desk call has no teammate working in silence")
    }
}

struct Line {
    socket: Socket,
    calls: Arc<hotline_core::voice::Calls>,
    ears: Arc<Ears>,
    call: String,
    server: tokio::task::AbortHandle,
    _root: tempfile::TempDir,
}

/// A desk with `ears`, and a call on it that asked the desk to end turns,
/// heard as `input_mode`, subscribed.
async fn call(input_mode: &str) -> Line {
    let root = tempfile::tempdir().unwrap();
    let ears = Arc::new(Ears::default());
    let desk = Arc::new(
        hotline_core::desk::Desk::open_with_voice_services(
            root.path(),
            common::store(),
            Some(Services {
                speech: SpeechSet {
                    stt: ears.clone(),
                    tts: ears.clone(),
                    fallback_tts: None,
                },
                dispatcher: Some(ears.clone()),
                realtime: None,
            }),
        )
        .unwrap(),
    );
    let parts = desk.parts();
    let calls = parts.voice.clone().unwrap();
    let door = Door::bind(desk.log.clone(), "endpoint".into(), desk, parts).unwrap();
    let port = door.port();
    let server = tokio::spawn(door.run()).abort_handle();
    let (mut socket, _) = connect_async(format!("ws://127.0.0.1:{port}/ws?token=endpoint"))
        .await
        .unwrap();
    let call = Uuid::new_v4().to_string();
    let started = answer(
        &mut socket,
        1,
        json!({"cmd":"voice.call_start","params":{"callId":call,"inputMode":input_mode,"endpoint":true}}),
    )
    .await;
    assert_eq!(started["ok"], true, "{started}");
    assert_eq!(started["result"]["endpoint"], true, "{started}");
    send(&mut socket, json!({"id":2,"sub":{"call":call}})).await;
    frame_where(&mut socket, |f| f["snapshot"].is_array()).await;
    Line {
        socket,
        calls,
        ears,
        call,
        server,
        _root: root,
    }
}

/// Every frame up to and including the first that `matches`.
async fn frames_until(socket: &mut Socket, matches: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut frames = Vec::new();
    loop {
        let frame = frame_where(socket, |_| true).await;
        let last = matches(&frame);
        frames.push(frame);
        if last {
            return frames;
        }
    }
}

async fn report(socket: &mut Socket, id: u32, frame: Value) {
    let answered = answer(socket, id, frame).await;
    assert_eq!(answered["ok"], true, "{answered}");
}

/// `ms` of 16 kHz PCM16: the fixture's speech, or silence with a little
/// room noise in it.
fn speech() -> Vec<u8> {
    wav()[44..].to_vec()
}
fn quiet(ms: usize) -> Vec<u8> {
    (0..ms * 16)
        .flat_map(|i| (((i * 7919) % 41) as i16 - 20).to_le_bytes())
        .collect()
}

#[tokio::test]
async fn the_desk_hears_the_microphone_and_ends_the_turn_itself() {
    let mut line = call("audio").await;
    let mut marks = line.calls.endpoints(&line.call).unwrap();
    let mut audio = quiet(500);
    audio.extend(speech());
    audio.extend(quiet(2000));
    // 200 ms pieces, as the window sends them, and one sent twice.
    let pieces: Vec<&[u8]> = audio.chunks(6400).collect();
    for (index, piece) in pieces.iter().enumerate() {
        let frame = json!({"id":10 + index,"cmd":"voice.listen","params":{"callId":line.call,"index":index,"data":STANDARD.encode(piece)}});
        send(&mut line.socket, frame.clone()).await;
        if index == 3 {
            let mut again = frame;
            again["id"] = json!(900);
            send(&mut line.socket, again).await;
        }
    }
    let frames = frames_until(&mut line.socket, |f| f["event"]["type"] == "heard").await;
    // Every piece was taken, the one sent twice too.
    let answers: Vec<&Value> = frames.iter().filter(|f| f["id"].is_u64()).collect();
    assert_eq!(answers.len(), pieces.len() + 1);
    assert!(answers.iter().all(|f| f["ok"] == true), "{answers:?}");
    let endpoints: Vec<&Value> = frames
        .iter()
        .filter(|f| f["event"]["type"] == "endpoint")
        .collect();
    assert_eq!(endpoints.len(), 2, "{endpoints:?}");
    assert_eq!(endpoints[0]["event"]["kind"], "start");
    assert_eq!(endpoints[0]["event"]["seq"], 1);
    let commit = endpoints[1];
    assert_eq!(commit["event"]["kind"], "commit");
    // No words to judge on these ears: the long pause, from the last sound.
    let silence = commit["event"]["silenceMs"].as_u64().unwrap();
    assert!(silence >= 1200, "{commit}");
    let heard = frames.last().unwrap();
    assert_eq!(heard["event"]["seq"], 1);
    assert_eq!(heard["event"]["text"], "Check the runners.");
    // The turn is the speech with the audio from just before its onset,
    // and the pause that ended it; heard once, as one clip.
    let heard_ms = line.ears.heard_ms.lock().unwrap().clone();
    assert_eq!(heard_ms.len(), 1);
    assert!(heard_ms[0] >= 2390, "{heard_ms:?}");
    // Speculation sees the onset, a provisional mark and the commit, all
    // stamped against the last voiced frame.
    let mut seen = Vec::new();
    while let Ok(endpointed) = marks.try_recv() {
        assert_eq!(endpointed.seq, 1);
        seen.push(endpointed.mark);
    }
    assert!(matches!(seen[0].kind, MarkKind::Start { .. }), "{seen:?}");
    assert!(
        seen.iter().any(|mark| mark.kind == MarkKind::Provisional
            && mark.silence_ms() >= hotline_voice::endpoint::PROVISIONAL_MS),
        "{seen:?}"
    );
    assert!(matches!(seen.last().unwrap().kind, MarkKind::Commit { .. }));
    line.server.abort();
}

#[tokio::test]
async fn a_phones_words_and_meter_are_ended_by_the_desks_own_clock() {
    let mut line = call("text").await;
    let mut marks = line.calls.endpoints(&line.call).unwrap();
    // The client's clock is its own, started well before the call: the
    // desk places its times on its own clock from the reports themselves.
    let clock = std::time::Instant::now();
    let client = move || 90_000 + clock.elapsed().as_millis() as u64;
    let call = line.call.clone();
    let partial = move |text: &str, speaking: bool, voice_ago: u64| {
        let at = client();
        json!({"cmd":"voice.partial","params":{"callId":call,"seq":1,"text":text,"speaking":speaking,"at":at,"voiceAt":at - voice_ago,"locale":"en-US"}})
    };
    report(
        &mut line.socket,
        10,
        partial("Can you look at the", true, 0),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    // Quiet for the last 250 ms of it: a provisional mark at once...
    report(
        &mut line.socket,
        11,
        partial("Can you look at the", false, 250),
    )
    .await;
    // ...and the voice back: the pause resumes and the turn goes on.
    report(
        &mut line.socket,
        12,
        partial("Can you look at the", true, 0),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    report(
        &mut line.socket,
        13,
        partial("Can you look at the build?", false, 50),
    )
    .await;
    // The start went out while the reports were answered; the commit
    // waits for the desk's clock.
    let commit = frame_where(&mut line.socket, |f| f["event"]["type"] == "endpoint").await;
    assert_eq!(commit["event"]["kind"], "commit");
    // Finished words: the short pause.
    assert!(
        commit["event"]["silenceMs"].as_u64().unwrap() >= 550,
        "{commit}"
    );
    let heard = frame_where(&mut line.socket, |f| f["event"]["type"] == "heard").await;
    assert_eq!(heard["event"]["seq"], 1);
    assert_eq!(heard["event"]["text"], "Can you look at the build?");
    let mut kinds = Vec::new();
    while let Ok(endpointed) = marks.try_recv() {
        kinds.push(match endpointed.mark.kind {
            MarkKind::Start { .. } => "start",
            MarkKind::Provisional => "provisional",
            MarkKind::Resumed => "resumed",
            MarkKind::Commit { .. } => "commit",
        });
    }
    assert_eq!(
        kinds,
        ["start", "provisional", "resumed", "provisional", "commit"]
    );
    // A late report for the turn already taken changes nothing.
    let late = answer(
        &mut line.socket,
        20,
        partial("Can you look at the build?", false, 0),
    )
    .await;
    assert_eq!(late["ok"], true, "{late}");
    line.server.abort();
}

#[tokio::test]
async fn a_call_that_did_not_ask_ends_its_own_turns_as_before() {
    let root = tempfile::tempdir().unwrap();
    let desk = Arc::new(
        hotline_core::desk::Desk::open_with_voice_services(
            root.path(),
            common::store(),
            Some(services()),
        )
        .unwrap(),
    );
    let parts = desk.parts();
    let door = Door::bind(desk.log.clone(), "endpoint".into(), desk, parts).unwrap();
    let port = door.port();
    let server = tokio::spawn(door.run());
    let (mut socket, _) = connect_async(format!("ws://127.0.0.1:{port}/ws?token=endpoint"))
        .await
        .unwrap();
    let call = Uuid::new_v4().to_string();
    let started = answer(
        &mut socket,
        1,
        json!({"cmd":"voice.call_start","params":{"callId":call}}),
    )
    .await;
    assert_eq!(started["ok"], true, "{started}");
    assert!(started["result"].get("endpoint").is_none(), "{started}");
    let refused = answer(
        &mut socket,
        2,
        json!({"cmd":"voice.listen","params":{"callId":call,"index":0,"data":STANDARD.encode(quiet(32))}}),
    )
    .await;
    assert_eq!(refused["ok"], false, "{refused}");
    server.abort();
}
