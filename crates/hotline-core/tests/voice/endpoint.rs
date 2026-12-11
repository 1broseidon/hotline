//! A Turn by turn call whose turns the desk ends, driven over the wire as
//! the window and the phone drive it: audio heard by Silero on the desk, or
//! a client's own words and meter, and the desk alone saying where each
//! turn starts and commits.

use super::*;
use hotline_voice::endpoint::MarkKind;
use hotline_voice::speech::Pause;
use std::sync::Mutex;

/// Ears that hear every clip as one finished sentence and keep its length,
/// and a call assistant that answers anything briefly.
#[derive(Default)]
struct Ears {
    heard_ms: Mutex<Vec<usize>>,
    /// Drafts, when set: each takes this long, and how many ran at once.
    draft_ms: Option<u64>,
    drafting: std::sync::atomic::AtomicUsize,
    most_at_once: std::sync::atomic::AtomicUsize,
    drafts: std::sync::atomic::AtomicUsize,
    /// Each draft's audio length in ms, and the pause it was asked in.
    asked: Mutex<Vec<(u64, Option<Pause>)>>,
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
    async fn draft(&self, pcm: Vec<u8>, pause: Option<Pause>) -> Option<String> {
        self.asked
            .lock()
            .unwrap()
            .push((pcm.len() as u64 / 32, pause));
        let ms = self.draft_ms?;
        self.drafts.fetch_add(1, Ordering::SeqCst);
        let now = self.drafting.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_at_once.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(ms)).await;
        self.drafting.fetch_sub(1, Ordering::SeqCst);
        Some("Check the runners".into())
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
    async fn rewrite(
        &self,
        _: &str,
        _: &str,
        _: &[String],
        _: &str,
        _: Arc<Budget>,
    ) -> Result<String, String> {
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
    call_with(input_mode, Ears::default()).await
}

async fn call_with(input_mode: &str, ears: Ears) -> Line {
    let root = tempfile::tempdir().unwrap();
    let ears = Arc::new(ears);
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
    // The pieces' answers and the call's events are written by different
    // tasks, in no set order: sent as one burst, the turn commits on the
    // 21st piece and may be heard before the last pieces are answered (on
    // Linux every time; a window sending in real time always sees that).
    // So the frames are read to the turn heard and to every answer.
    let answered = |frames: &[Value]| frames.iter().filter(|f| f["id"].is_u64()).count();
    let mut frames = frames_until(&mut line.socket, |f| f["event"]["type"] == "heard").await;
    while answered(&frames) < pieces.len() + 1 {
        frames.push(frame_where(&mut line.socket, |_| true).await);
    }
    // Every piece was taken, the one sent twice too, and the turn heard once.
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
    let heard: Vec<&Value> = frames
        .iter()
        .filter(|f| f["event"]["type"] == "heard")
        .collect();
    assert_eq!(heard.len(), 1, "{heard:?}");
    let heard = heard[0];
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
    // The client finishes its recognizer, whose words trail its drafts, and
    // the turn is taken with them.
    report(&mut line.socket, 14, json!({"cmd":"voice.text","params":{"callId":line.call,"seq":1,"text":"Can you look at the build from today?"}})).await;
    let heard = frame_where(&mut line.socket, |f| f["event"]["type"] == "heard").await;
    assert_eq!(heard["event"]["seq"], 1);
    assert_eq!(
        heard["event"]["text"],
        "Can you look at the build from today?"
    );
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
    // A clock that cannot be one is refused: past 2^53, or a voice change
    // later than the report.
    for (id, at, voice_at) in [(30, 1u64 << 54, 0u64), (31, 100, 200)] {
        let refused = answer(&mut line.socket, id, json!({"cmd":"voice.partial","params":{"callId":line.call,"seq":2,"text":"","speaking":false,"at":at,"voiceAt":voice_at}})).await;
        assert_eq!(refused["ok"], false, "{refused}");
    }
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

#[tokio::test]
async fn a_turn_the_call_stops_listening_under_is_never_taken() {
    let mut line = call("text").await;
    let mut marks = line.calls.endpoints(&line.call).unwrap();
    let partial = |id: u32, speaking: bool, at: u64| json!({"id":id,"cmd":"voice.partial","params":{"callId":line.call,"seq":1,"text":"Send the report","speaking":speaking,"at":at,"voiceAt":at,"locale":"en-US"}});
    send(&mut line.socket, partial(10, true, 5_000)).await;
    common::until("the turn has begun", || {
        matches!(marks.try_recv(), Ok(endpointed) if matches!(endpointed.mark.kind, MarkKind::Start { .. }))
    })
    .await;
    send(&mut line.socket, partial(11, false, 5_300)).await;
    // Held mid-turn, as a dropped connection holds the call too: the pause
    // runs out with nobody listening, and nothing is taken.
    let held = answer(
        &mut line.socket,
        12,
        json!({"cmd":"voice.hold","params":{"callId":line.call,"hold":true}}),
    )
    .await;
    assert_eq!(held["ok"], true, "{held}");
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let back = answer(
        &mut line.socket,
        13,
        json!({"cmd":"voice.hold","params":{"callId":line.call,"hold":false}}),
    )
    .await;
    assert_eq!(back["ok"], true, "{back}");
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    while let Ok(endpointed) = marks.try_recv() {
        assert!(
            !matches!(endpointed.mark.kind, MarkKind::Commit { .. }),
            "{endpointed:?}"
        );
    }
    assert!(line.ears.heard_ms.lock().unwrap().is_empty());
    let snapshot = line.calls.subscribe(&line.call).unwrap().0;
    assert!(
        matches!(
            snapshot,
            hotline_core::contract::VoiceEvent::State {
                state: hotline_core::contract::VoiceState::Listening,
                ..
            }
        ),
        "{snapshot:?}"
    );
    line.server.abort();
}

#[tokio::test]
async fn one_draft_runs_at_a_time_however_many_pauses_there_are() {
    let mut line = call_with(
        "audio",
        Ears {
            draft_ms: Some(700),
            ..Ears::default()
        },
    )
    .await;
    // Four short pauses, each long enough for a provisional mark, each
    // asking for a draft while the last is still running.
    let mut audio = quiet(500);
    for _ in 0..4 {
        audio.extend(&speech()[..16_000]);
        audio.extend(quiet(300));
    }
    audio.extend(quiet(2000));
    for (index, piece) in audio.chunks(6400).enumerate() {
        send(&mut line.socket, json!({"id":10 + index,"cmd":"voice.listen","params":{"callId":line.call,"index":index,"data":STANDARD.encode(piece)}})).await;
    }
    frames_until(&mut line.socket, |f| f["event"]["type"] == "heard").await;
    assert_eq!(line.ears.most_at_once.load(Ordering::SeqCst), 1);
    assert!(line.ears.drafts.load(Ordering::SeqCst) >= 1);
    line.server.abort();
}

#[tokio::test]
async fn a_client_clock_that_jumps_ahead_does_not_lengthen_later_pauses() {
    let mut line = call("text").await;
    let clock = std::time::Instant::now();
    let client = move || 50_000 + clock.elapsed().as_millis() as u64;
    let call = line.call.clone();
    let partial = move |speaking: bool, ahead: u64| {
        let at = client() + ahead;
        json!({"cmd":"voice.partial","params":{"callId":call,"seq":1,"text":"Ship it now.","speaking":speaking,"at":at,"voiceAt":at,"locale":"en-US"}})
    };
    report(&mut line.socket, 10, partial(true, 0)).await;
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    // One report whose clock says a second and a half later than it is.
    report(&mut line.socket, 11, partial(true, 1_500)).await;
    report(&mut line.socket, 12, partial(false, 0)).await;
    let commit = frame_where(&mut line.socket, |f| {
        f["event"]["type"] == "endpoint" && f["event"]["kind"] == "commit"
    })
    .await;
    // Believed, the jump would have put the end of the voice a second and a
    // half back, and the turn would have been taken at once.
    let silence = commit["event"]["silenceMs"].as_u64().unwrap();
    assert!((550..1_200).contains(&silence), "{commit}");
    line.server.abort();
}

#[tokio::test]
async fn a_final_that_never_comes_leaves_the_turn_as_drafted() {
    let mut line = call("text").await;
    let partial = |speaking: bool, at: u64| json!({"cmd":"voice.partial","params":{"callId":line.call,"seq":1,"text":"Ship it now.","speaking":speaking,"at":at,"voiceAt":at,"locale":"en-US"}});
    report(&mut line.socket, 10, partial(true, 1_000)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    report(&mut line.socket, 11, partial(false, 1_300)).await;
    let heard = frame_where(&mut line.socket, |f| f["event"]["type"] == "heard").await;
    assert_eq!(heard["event"]["text"], "Ship it now.");
    // The final, late, is taken as said and changes nothing.
    report(&mut line.socket, 12, json!({"cmd":"voice.text","params":{"callId":line.call,"seq":1,"text":"Ship it now, please."}})).await;
    line.server.abort();
}

#[tokio::test]
async fn a_draft_that_lands_while_the_voice_is_on_does_not_shorten_the_next_pause() {
    let mut line = call_with(
        "audio",
        Ears {
            draft_ms: Some(1_300),
            ..Ears::default()
        },
    )
    .await;
    let speech = speech();
    let mut audio = quiet(500);
    audio.extend(&speech[6_400..25_600]);
    // A pause: a draft is asked for and runs 1.3 s...
    audio.extend(quiet(300));
    // ...the person carries on, pauses (another draft wanted while the first
    // runs), and talks on through both landing.
    audio.extend(&speech[25_600..38_400]);
    audio.extend(quiet(300));
    audio.extend(&speech[6_400..38_400]);
    audio.extend(&speech[6_400..25_600]);
    audio.extend(quiet(2_500));
    // In real time, so the drafts land where they would on a call.
    for (index, piece) in audio.chunks(6400).enumerate() {
        send(&mut line.socket, json!({"id":10 + index,"cmd":"voice.listen","params":{"callId":line.call,"index":index,"data":STANDARD.encode(piece)}})).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let frames = frames_until(&mut line.socket, |f| {
        f["event"]["type"] == "endpoint" && f["event"]["kind"] == "commit"
    })
    .await;
    let commit = frames.last().unwrap();
    // The second draft, wanted in the second pause, would start when the
    // first lands, mid-sentence, and land mid-sentence too. The last pause
    // waits for its own draft (asked 200 ms in, 1.3 s to run), or the
    // long pause, never a verdict from words drafted while the voice was on.
    let silence = commit["event"]["silenceMs"].as_u64().unwrap();
    assert!(silence >= 1_000, "{commit}");
    line.server.abort();
}

#[tokio::test]
async fn a_pause_is_drafted_when_silero_lets_go_and_again_at_its_mark() {
    let mut line = call_with(
        "audio",
        Ears {
            draft_ms: Some(20),
            ..Ears::default()
        },
    )
    .await;
    let mut audio = quiet(500);
    audio.extend(&speech()[..16_000]);
    audio.extend(quiet(2_000));
    for (index, piece) in audio.chunks(1_024).enumerate() {
        send(&mut line.socket, json!({"id":10 + index,"cmd":"voice.listen","params":{"callId":line.call,"index":index,"data":STANDARD.encode(piece)}})).await;
        tokio::time::sleep(Duration::from_millis(32)).await;
    }
    frames_until(&mut line.socket, |f| f["event"]["type"] == "heard").await;
    let asked = line.ears.asked.lock().unwrap().clone();
    // Silero let go: heard ahead of the mark, the pause not yet marked;
    // then the provisional mark, for the same voice, marked.
    let ahead = asked
        .iter()
        .position(|(_, pause)| pause.is_some_and(|pause| !pause.marked))
        .unwrap_or_else(|| panic!("a draft ahead of the mark: {asked:?}"));
    let (_, Some(early)) = asked[ahead] else {
        unreachable!()
    };
    let marked = asked[ahead + 1..]
        .iter()
        .find_map(|(length, pause)| {
            pause
                .filter(|pause| pause.marked)
                .map(|pause| (*length, pause))
        })
        .unwrap_or_else(|| panic!("a draft at the mark: {asked:?}"));
    assert_eq!(marked.1.voiced_ms, early.voiced_ms, "{asked:?}");
    // The voice was last heard before the audio each was given ends: in
    // the quiet, 200 ms before the mark's.
    assert!(early.voiced_ms < asked[ahead].0, "{asked:?}");
    assert!(marked.1.voiced_ms + 200 <= marked.0 + 32, "{asked:?}");
    line.server.abort();
}
