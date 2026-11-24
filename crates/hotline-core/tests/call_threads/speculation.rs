//! A local front's turn started at the provisional mark and held until the
//! commit (voice-local design, section 4.6): on a call whose turns the desk
//! ends from the microphone, heard by Silero, with ears and a model that are
//! scripted.

use super::super::*;
use super::local_front::{Asked, Reply, asking, briefs, calls, local, local_model, says};
use base64::Engine;
use hotline_voice::speech::{Clip, Speech, SpeechError, SpeechId, SpeechSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Audio in a turn, pre-roll included, past which a draft hears the turn's
/// second half: the first half is drafted at a pause about 3 s in, the
/// whole at one about 5.5 s in.
const HALF_MS: usize = 4_000;

/// The words of the turn being said: drafted as `partial` while its audio
/// is short, then as `whole`; heard at the commit as `heard`.
#[derive(Default)]
struct Script {
    partial: String,
    whole: String,
    heard: String,
}

#[derive(Default)]
struct Ears {
    script: Mutex<Script>,
    /// Every draft asked: when, and whether its pause had been marked.
    asked: Mutex<Vec<(std::time::Instant, bool)>>,
    /// How long a draft asked at the mark takes, when it is slow.
    marked_ms: u64,
}

impl Ears {
    fn say(&self, partial: &str, whole: &str, heard: &str) {
        *self.script.lock().unwrap() = Script {
            partial: partial.into(),
            whole: whole.into(),
            heard: heard.into(),
        };
    }
}

#[async_trait::async_trait]
impl Speech for Ears {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: "test".into(),
            model_id: "ears".into(),
            voice: None,
        }
    }
    async fn transcribe(&self, _: Clip) -> Result<String, SpeechError> {
        Ok(self.script.lock().unwrap().heard.clone())
    }
    async fn speak(&self, _: &str) -> Result<Clip, SpeechError> {
        Err(SpeechError::WrongJob)
    }
    async fn draft(
        &self,
        pcm: Vec<u8>,
        pause: Option<hotline_voice::speech::Pause>,
    ) -> Option<String> {
        let marked = pause.is_some_and(|pause| pause.marked);
        self.asked
            .lock()
            .unwrap()
            .push((std::time::Instant::now(), marked));
        if marked && self.marked_ms > 0 {
            tokio::time::sleep(Duration::from_millis(self.marked_ms)).await;
        }
        let script = self.script.lock().unwrap();
        Some(if pcm.len() / 32 < HALF_MS {
            script.partial.clone()
        } else {
            script.whole.clone()
        })
    }
}

/// The call's voice: the desk's own, or a hosted one, on a subscription or
/// paid for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Own,
    Subscription,
    Paid,
}

struct Voice {
    kind: Kind,
    spoken: AtomicUsize,
}

#[async_trait::async_trait]
impl Speech for Voice {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: match self.kind {
                Kind::Own => "local",
                Kind::Subscription => "xai-subscription",
                Kind::Paid => "test",
            }
            .into(),
            model_id: "voice".into(),
            voice: None,
        }
    }
    fn is_subscription(&self) -> bool {
        self.kind == Kind::Subscription
    }
    async fn transcribe(&self, _: Clip) -> Result<String, SpeechError> {
        Err(SpeechError::WrongJob)
    }
    async fn speak(&self, _: &str) -> Result<Clip, SpeechError> {
        self.spoken.fetch_add(1, Ordering::SeqCst);
        Ok(Clip {
            mime: "audio/wav".into(),
            bytes: include_bytes!("../fixtures/voice/acknowledgement.wav").to_vec(),
        })
    }
}

/// A call to a teammate with a local front, its turns ended by the desk
/// from the audio it is sent.
struct Line {
    desk: Desk,
    call: String,
    thread: Value,
    thread_sub: i64,
    voice: i64,
    ears: Arc<Ears>,
    spoken: Arc<Voice>,
    model: Arc<Mutex<Asked>>,
    next: u32,
}

async fn line(reply: Reply, free: bool, speculate: bool) -> Line {
    line_with(reply, free, speculate, Ears::default()).await
}

async fn line_with(reply: Reply, free: bool, speculate: bool, ears: Ears) -> Line {
    line_in(
        reply,
        if free { Kind::Own } else { Kind::Paid },
        speculate,
        ears,
    )
    .await
}

async fn line_in(reply: Reply, kind: Kind, speculate: bool, ears: Ears) -> Line {
    let (base, model) = local_model(local(), Duration::ZERO, reply).await;
    let ears = Arc::new(ears);
    let spoken = Arc::new(Voice {
        kind,
        spoken: AtomicUsize::new(0),
    });
    let mut desk = open_with(
        None,
        Some(SpeechSet {
            stt: ears.clone(),
            tts: spoken.clone(),
            fallback_tts: None,
        }),
    )
    .await;
    desk.log
        .append(
            &StreamId::Room,
            &json!({"kind":"setting","id":"voice","value":{"localFront":{"model":"gemma-test","url":base,"speculate":speculate}}}),
        )
        .unwrap();
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    let call = uuid::Uuid::new_v4().to_string();
    let started = desk
        .client
        .call(
            "voice.call_start",
            json!({"callId":call,"personaId":ada,"inputMode":"audio","endpoint":true,"locale":"en-US"}),
        )
        .await;
    assert_eq!(started["ok"], true, "{started}");
    assert_eq!(started["result"]["endpoint"], true, "{started}");
    let thread = json!({"kind":"call","key":call});
    let thread_sub = desk.client.subscribe(json!({"threadId":thread})).await;
    let voice = desk.client.subscribe(json!({"call":call})).await;
    // The front is ready once its prompt has been read.
    until(&model, |asked| !asked.other.is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Line {
        desk,
        call,
        thread,
        thread_sub,
        voice,
        ears,
        spoken,
        model,
        next: 0,
    }
}

/// Waits until what the model was asked satisfies `done`.
async fn until(model: &Mutex<Asked>, done: impl Fn(&Asked) -> bool) {
    tokio::time::timeout(PATIENCE, async {
        while !done(&model.lock().unwrap()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the model was asked in time");
}

fn speech() -> Vec<u8> {
    include_bytes!("../fixtures/voice/ask-mack.wav")[44..].to_vec()
}

/// `ms` of quiet with a little room noise in it.
fn quiet(ms: usize) -> Vec<u8> {
    (0..ms * 16)
        .flat_map(|i| (((i * 7919) % 41) as i16 - 20).to_le_bytes())
        .collect()
}

impl Line {
    /// Sends `pcm` as the window's microphone, 100 ms at a time.
    async fn hear(&mut self, pcm: &[u8]) {
        for piece in pcm.chunks(3_200) {
            let data = base64::prelude::BASE64_STANDARD.encode(piece);
            let heard = self
                .desk
                .client
                .call(
                    "voice.listen",
                    json!({"callId":self.call,"index":self.next,"data":data}),
                )
                .await;
            assert_eq!(heard["ok"], true, "{heard}");
            self.next += 1;
        }
    }

    fn streamed(&self) -> Vec<Value> {
        self.model.lock().unwrap().streamed.clone()
    }

    /// A turn with a pause in it: the speech, a pause the model is asked in
    /// (when it speculates) and that the person then speaks on through, the
    /// speech again, and a pause that commits.
    async fn turn_with_a_pause(&mut self, speculating: bool) {
        let asked = self.streamed().len();
        let mut first = quiet(500);
        first.extend(speech());
        first.extend(quiet(250));
        self.hear(&first).await;
        if speculating {
            until(&self.model, |model| model.streamed.len() > asked).await;
        }
        let mut second = quiet(150);
        second.extend(speech());
        second.extend(quiet(250));
        self.hear(&second).await;
        if speculating {
            until(&self.model, |model| model.streamed.len() > asked + 1).await;
        }
        self.hear(&quiet(1_300)).await;
    }

    /// The types of the events the call's subscription has delivered so
    /// far: everything that came before the answer to a ping, read from what
    /// the client kept aside while it waited.
    async fn seen(&mut self) -> Vec<String> {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let pong = self.desk.client.call("ping", json!({})).await;
        assert_eq!(pong["ok"], true, "{pong}");
        self.desk
            .client
            .inbox
            .iter()
            .filter(|frame| frame["sub"] == self.voice)
            .filter_map(|frame| frame["event"]["type"].as_str().map(str::to_string))
            .collect()
    }

    /// What the call's thread holds of what was said and done: its person
    /// and teammate lines and its tool lines.
    fn kept(&self) -> Vec<Value> {
        self.desk
            .stream(&self.thread)
            .into_iter()
            .filter(|line| matches!(line["kind"].as_str(), Some("user" | "agent" | "tool")))
            .collect()
    }

    async fn said_until(&mut self, last: &str) -> Vec<String> {
        super::local_front::said_until(&mut self.desk, self.voice, last).await
    }

    async fn hang_up(mut self) {
        self.desk.hang_up(&self.call, self.thread_sub).await;
    }
}

/// The text of the person's last message in a request.
fn last_words(request: &Value) -> String {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|message| message["role"] == "user")
        .map(text_of)
        .unwrap_or_default()
}

/// A model that says the same short thing to anything.
fn okay() -> Reply {
    Arc::new(|_: &[Value]| Ok(vec![says("Okay.")]))
}

/// Test 1, prefix identity. The same call twice, once with speculation and
/// a speculation thrown away in every turn, once with it off: the request
/// for every committed turn is byte for byte the same, so the committed list
/// is too. What was thrown away shared the prefix and nothing else.
#[tokio::test]
async fn a_thrown_away_speculation_leaves_every_committed_request_as_it_would_be_without() {
    let turns = [
        ("Book the", "Book the Tuesday one."),
        ("Check the", "Check the runners."),
        ("And the", "And the harbour light."),
    ];
    let mut committed = Vec::new();
    for speculate in [true, false] {
        let mut line = line(okay(), true, speculate).await;
        for (partial, whole) in turns {
            line.ears.say(partial, whole, whole);
            line.turn_with_a_pause(speculate).await;
            line.said_until("Okay.").await;
        }
        let streamed = line.streamed();
        line.hang_up().await;
        let wholes: Vec<String> = turns
            .iter()
            .map(|(_, whole)| (*whole).to_string())
            .collect();
        let (kept, thrown): (Vec<Value>, Vec<Value>) = streamed
            .into_iter()
            .partition(|request| wholes.contains(&last_words(request)));
        if speculate {
            assert_eq!(thrown.len(), turns.len(), "one thrown away a turn");
            for (n, request) in thrown.iter().enumerate() {
                assert_eq!(last_words(request), turns[n].0);
                // It shared the committed prefix of its turn's request.
                let messages = request["messages"].as_array().unwrap();
                let committed_messages = kept[n]["messages"].as_array().unwrap();
                assert_eq!(
                    messages[..messages.len() - 1],
                    committed_messages[..committed_messages.len() - 1]
                );
            }
        } else {
            assert!(thrown.is_empty(), "{thrown:?}");
        }
        assert_eq!(kept.len(), turns.len());
        committed.push(kept);
    }
    assert_eq!(committed[0], committed[1]);
    assert_eq!(
        serde_json::to_string(&committed[0]).unwrap(),
        serde_json::to_string(&committed[1]).unwrap()
    );
}

/// Test 2, silent cancel. Speech resumes 300 ms after the provisional mark,
/// after the model has answered and looked something up and its first
/// sentence has been synthesised: no client is told anything but where the
/// turn began, nothing is kept on the call, the lookup is never run, and no
/// sound is sent.
#[tokio::test]
async fn a_speculation_thrown_away_is_never_heard_seen_kept_or_run() {
    let reply: Reply = Arc::new(|messages: &[Value]| {
        Ok(if messages.last().unwrap()["role"] == "tool" {
            vec![says("Nothing yet.")]
        } else {
            vec![
                says("Let me look. "),
                calls(
                    json!([{"function":{"name":"search_thread","arguments":{"query":"runners"}}}]),
                ),
            ]
        })
    });
    let mut line = line(reply, true, true).await;
    line.ears
        .say("Check the", "Check the runners.", "Check the runners.");
    let kept = line.kept();
    let mut audio = quiet(500);
    audio.extend(speech());
    audio.extend(quiet(250));
    line.hear(&audio).await;
    until(&line.model, |model| model.streamed.len() == 1).await;
    // Its reply is over and its first sentence made into sound, held.
    crate::common::until("the first sentence is made", || {
        line.spoken.spoken.load(Ordering::SeqCst) == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut resumed = quiet(100);
    resumed.extend(speech());
    line.hear(&resumed).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        line.seen().await,
        ["endpoint"],
        "only the turn's start was told"
    );
    assert_eq!(line.kept(), kept, "nothing was kept on the call");
    assert_eq!(line.streamed().len(), 1, "the lookup was never answered");
    // Held, then let go: hanging up now leaves nothing said.
    line.desk
        .client
        .call("voice.hold", json!({"callId":line.call,"hold":true}))
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        line.seen()
            .await
            .iter()
            .all(|seen| matches!(seen.as_str(), "endpoint" | "state")),
        "{:?}",
        line.seen().await
    );
    assert_eq!(line.kept(), kept);
    line.hang_up().await;
}

/// Test 3, held tool. A turn whose reply is a line and `work_on_it`: the
/// hand-off is not made before the commit, is made once after it with the
/// person's committed words, and never for a speculation thrown away.
#[tokio::test]
async fn a_hand_off_is_held_until_the_commit_and_dropped_with_a_cancel() {
    let reply: Reply = Arc::new(|messages: &[Value]| {
        Ok(if messages.last().unwrap()["role"] == "tool" {
            vec![]
        } else {
            vec![
                says("I'll check the runners. "),
                calls(
                    json!([{"function":{"name":"work_on_it","arguments":{"words":"check runners"}}}]),
                ),
            ]
        })
    });
    let mut line = line(reply, true, true).await;
    let result = "The runners are green.";
    let whole = asking("Check the runners.", result);
    line.ears.say("Check the", &whole, &whole);
    let mut first = quiet(500);
    first.extend(speech());
    first.extend(quiet(250));
    line.hear(&first).await;
    until(&line.model, |model| model.streamed.len() == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut second = quiet(150);
    second.extend(speech());
    second.extend(quiet(250));
    line.hear(&second).await;
    until(&line.model, |model| model.streamed.len() == 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        briefs(&line.desk),
        [] as [String; 0],
        "nothing before commit"
    );
    assert_eq!(line.seen().await, ["endpoint"]);
    line.hear(&quiet(1_300)).await;
    let said = line.said_until(result).await;
    assert_eq!(
        said.first().map(String::as_str),
        Some("I'll check the runners.")
    );
    let briefs = briefs(&line.desk);
    assert_eq!(briefs.len(), 1, "{briefs:?}");
    assert!(
        briefs[0].contains("Work requested on this call: Check the runners."),
        "{briefs:?}"
    );
    // The held reply was the hit: the commit asked the model nothing new,
    // only for its line after the hand-off was answered.
    let asked: Vec<String> = line
        .streamed()
        .iter()
        .filter(|request| request["messages"].as_array().unwrap().last().unwrap()["role"] == "user")
        .map(last_words)
        .collect();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[0], "Check the");
    assert!(asked[1].starts_with("Check the runners."), "{asked:?}");
    line.hang_up().await;
}

/// Test 5, one utterance. "Book the… [400 ms] …Tuesday one" reaches the
/// model as one message, once; the call keeps it as one line.
#[tokio::test]
async fn words_either_side_of_a_resumed_pause_are_one_message() {
    let mut line = line(okay(), true, true).await;
    line.ears
        .say("Book the", "Book the Tuesday one.", "Book the Tuesday one.");
    line.turn_with_a_pause(true).await;
    line.said_until("Okay.").await;
    let streamed = line.streamed();
    let committed: Vec<&Value> = streamed
        .iter()
        .filter(|request| last_words(request) == "Book the Tuesday one.")
        .collect();
    assert_eq!(committed.len(), 1);
    let users: Vec<String> = committed[0]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user")
        .map(text_of)
        .collect();
    assert_eq!(users, ["Book the Tuesday one."]);
    // The next turn's request holds it once, as committed.
    line.ears.say("Thanks.", "Thanks.", "Thanks.");
    let mut audio = quiet(500);
    audio.extend(speech());
    audio.extend(quiet(1_300));
    line.hear(&audio).await;
    line.said_until("Okay.").await;
    let next = line.streamed().last().unwrap().clone();
    let users: Vec<String> = next["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user")
        .map(text_of)
        .collect();
    assert_eq!(users, ["Book the Tuesday one.", "Thanks."]);
    let person: Vec<Value> = line
        .kept()
        .into_iter()
        .filter(|kept| kept["kind"] == "user")
        .map(|kept| kept["text"].clone())
        .collect();
    assert_eq!(person, ["Book the Tuesday one.", "Thanks."]);
    line.hang_up().await;
}

/// Test 6, miss. The words heard at the commit are not the draft's: the
/// reply to the draft is never said, the reply to the committed words is.
#[tokio::test]
async fn a_speculation_on_other_words_is_never_said() {
    let reply: Reply = Arc::new(|messages: &[Value]| {
        let words = text_of(messages.last().unwrap());
        Ok(vec![says(&format!("You said {}", words.to_lowercase()))])
    });
    let mut line = line(reply, true, true).await;
    line.ears.say(
        "Check the runners.",
        "Check the runners.",
        "Check the builds.",
    );
    let mut audio = quiet(500);
    audio.extend(speech());
    audio.extend(quiet(250));
    line.hear(&audio).await;
    until(&line.model, |model| model.streamed.len() == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    line.hear(&quiet(1_300)).await;
    let said = line.said_until("You said check the builds.").await;
    assert!(
        !said.iter().any(|said| said.contains("runners")),
        "{said:?}"
    );
    let streamed = line.streamed();
    assert_eq!(
        streamed.iter().map(last_words).collect::<Vec<_>>(),
        ["Check the runners.", "Check the builds."]
    );
    line.hang_up().await;
}

/// Test 7, spend, and words that may be thrown away stay on the machine.
/// A speculation thrown away asked a hosted voice, paid or on a
/// subscription, for nothing: its words never left the desk, and nothing
/// was spent (the local front runs on this machine, so a clip made ahead is
/// the only spend a speculation could make). The desk's own voice makes the
/// first clip ahead, and holds it.
#[tokio::test]
async fn a_speculation_asks_only_the_desks_own_voice_before_the_commit() {
    for kind in [Kind::Paid, Kind::Subscription, Kind::Own] {
        let mut line = line_in(okay(), kind, true, Ears::default()).await;
        line.ears
            .say("Check the", "Check the runners.", "Check the runners.");
        let mut audio = quiet(500);
        audio.extend(speech());
        audio.extend(quiet(250));
        line.hear(&audio).await;
        until(&line.model, |model| model.streamed.len() == 1).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut resumed = quiet(100);
        resumed.extend(speech());
        line.hear(&resumed).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            line.spoken.spoken.load(Ordering::SeqCst),
            usize::from(kind == Kind::Own),
            "{kind:?}"
        );
        assert!(!line.seen().await.iter().any(|seen| seen == "clip"));
        line.hang_up().await;
    }
}

/// A model that writes its first words and then keeps its stream open
/// without another word, until the desk closes it: how many streams it was
/// asked for, and how many the desk closed.
async fn open_ended_model() -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    use futures_util::StreamExt;
    struct Closed(Arc<AtomicUsize>);
    impl Drop for Closed {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let (asked, closed) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (counted, noticed) = (asked.clone(), closed.clone());
    let app = axum::Router::new()
        .route(
            "/api/show",
            axum::routing::post(|| async { local().to_string() }),
        )
        .route(
            "/api/chat",
            axum::routing::post(move |body: axum::body::Bytes| {
                let (counted, noticed) = (counted.clone(), noticed.clone());
                async move {
                    let request: Value = serde_json::from_slice(&body).unwrap();
                    if request["stream"] != true {
                        let done = json!({"message":{"role":"assistant","content":""},"done":true});
                        return axum::body::Body::from(done.to_string());
                    }
                    counted.fetch_add(1, Ordering::SeqCst);
                    let guard = Closed(noticed);
                    let first = format!("{}\n", says("Let me "));
                    let words = futures_util::stream::once(async move {
                        Ok::<_, std::convert::Infallible>(first)
                    })
                    .chain(futures_util::stream::pending())
                    .map(move |line| {
                        let _kept = &guard;
                        line
                    });
                    axum::body::Body::from_stream(words)
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, asked, closed)
}

/// Waits a second at most for `done`: well short of any timeout of the
/// desk's own that would close a stream anyway.
async fn soon(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(1), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("not within a second: {what}"));
}

/// A speculation is stopped, its model's stream closed, the moment the
/// person carries on, and again when the call is held: it is not left to
/// run beside what comes next.
#[tokio::test]
async fn carrying_on_or_holding_the_call_closes_the_models_stream() {
    let (base, asked, closed) = open_ended_model().await;
    let ears = Arc::new(Ears::default());
    let voice = Arc::new(Voice {
        kind: Kind::Own,
        spoken: AtomicUsize::new(0),
    });
    let mut desk = open_with(
        None,
        Some(SpeechSet {
            stt: ears.clone(),
            tts: voice,
            fallback_tts: None,
        }),
    )
    .await;
    desk.log
        .append(
            &StreamId::Room,
            &json!({"kind":"setting","id":"voice","value":{"localFront":{"model":"gemma-test","url":base}}}),
        )
        .unwrap();
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    let call = uuid::Uuid::new_v4().to_string();
    let started = desk
        .client
        .call(
            "voice.call_start",
            json!({"callId":call,"personaId":ada,"inputMode":"audio","endpoint":true,"locale":"en-US"}),
        )
        .await;
    assert_eq!(started["ok"], true, "{started}");
    let thread_sub = desk
        .client
        .subscribe(json!({"threadId":{"kind":"call","key":call}}))
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut line = Line {
        desk,
        call,
        thread: json!(null),
        thread_sub,
        voice: -1,
        ears,
        spoken: Arc::new(Voice {
            kind: Kind::Own,
            spoken: AtomicUsize::new(0),
        }),
        model: Arc::default(),
        next: 0,
    };
    line.ears
        .say("Check the", "Check the runners.", "Check the runners.");
    let mut audio = quiet(500);
    audio.extend(speech());
    audio.extend(quiet(250));
    line.hear(&audio).await;
    crate::common::until("the model is asked", || asked.load(Ordering::SeqCst) == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(closed.load(Ordering::SeqCst), 0, "held open until then");
    let mut resumed = quiet(100);
    resumed.extend(speech());
    line.hear(&resumed).await;
    soon("the stream is closed", || {
        closed.load(Ordering::SeqCst) == 1
    })
    .await;
    // Quiet again: a second speculation, on the whole words, which a hold
    // stops in turn.
    line.hear(&quiet(250)).await;
    crate::common::until("the model is asked again", || {
        asked.load(Ordering::SeqCst) == 2
    })
    .await;
    let held = line
        .desk
        .client
        .call("voice.hold", json!({"callId":line.call,"hold":true}))
        .await;
    assert_eq!(held["ok"], true, "{held}");
    soon("the stream is closed", || {
        closed.load(Ordering::SeqCst) == 2
    })
    .await;
    line.hang_up().await;
}

/// A pause whose words were drafted when Silero let the voice go, ahead of
/// the provisional mark, starts one speculation, at the mark, on those words:
/// not before it, and not again when the draft asked at the mark (slow here)
/// adopts them.
#[tokio::test]
async fn an_early_draft_starts_one_speculation_at_the_mark() {
    let mut line = line_with(
        okay(),
        true,
        true,
        Ears {
            marked_ms: 600,
            ..Ears::default()
        },
    )
    .await;
    line.ears.say(
        "Check the runners.",
        "Check the runners.",
        "Check the runners.",
    );
    let mut audio = quiet(500);
    audio.extend(speech());
    line.hear(&audio).await;
    // Quiet 40 ms at a time, as the window sends it, until the mark asks
    // its draft: until then nothing has been asked of the model.
    let mut sent = 0;
    loop {
        line.hear(&quiet(40)).await;
        sent += 40;
        tokio::time::sleep(Duration::from_millis(30)).await;
        let asked = line.ears.asked.lock().unwrap().clone();
        if asked.iter().any(|(_, marked)| *marked) {
            break;
        }
        assert!(
            line.streamed().is_empty(),
            "the model was asked before the mark: {asked:?}"
        );
        assert!(sent < 1_000, "no provisional mark: {asked:?}");
    }
    let asked = line.ears.asked.lock().unwrap().clone();
    let (early, mark) = (
        asked[0],
        asked.iter().find(|(_, marked)| *marked).unwrap().0,
    );
    assert!(
        !early.1 && early.0 < mark,
        "a draft ahead of the mark: {asked:?}"
    );
    // Started at the mark on the early words, while the mark's own draft is
    // still being heard.
    soon("the model is asked at the mark", || {
        line.streamed().len() == 1
    })
    .await;
    assert!(mark.elapsed() < Duration::from_millis(600));
    line.hear(&quiet(1_300)).await;
    line.said_until("Okay.").await;
    let streamed = line.streamed();
    assert_eq!(streamed.len(), 1, "one speculation, kept at the commit");
    assert_eq!(last_words(&streamed[0]), "Check the runners.");
    line.hang_up().await;
}

/// A line said on the call between the provisional mark and the commit (the
/// teammate's result) changes the request the turn would send: the
/// speculation started without it is a miss, never said, and the turn
/// starts again with the line in its request.
#[tokio::test]
async fn a_line_said_before_the_commit_makes_the_speculation_a_miss() {
    let reply: Reply = Arc::new(|messages: &[Value]| {
        let last = text_of(messages.last().unwrap());
        Ok(if messages.last().unwrap()["role"] == "tool" {
            vec![]
        } else if messages
            .iter()
            .any(|message| text_of(message).contains("Said on the call"))
        {
            vec![says("I saw the result.")]
        } else if last.starts_with("Check the runners.") {
            vec![
                says("I'll check. "),
                calls(json!([{"function":{"name":"work_on_it","arguments":{"words":"check"}}}])),
            ]
        } else {
            vec![says("I did not see it.")]
        })
    });
    let mut line = line(reply, true, true).await;
    let gate = line.desk.root.path().join("release-result");
    let result = "The runners are green.";
    let work = format!(
        "{}\nCALL list_teammates {{}}\nWAIT_FOR {}",
        asking("Check the runners.", result),
        gate.display()
    );
    line.ears.say(&work, &work, &work);
    let mut audio = quiet(500);
    audio.extend(speech());
    audio.extend(quiet(1_300));
    line.hear(&audio).await;
    line.said_until("I'll check.").await;
    // The teammate is working; the person speaks again, and pauses.
    line.ears
        .say("Anything else?", "Anything else?", "Anything else?");
    let asked = line.streamed().len();
    let mut audio = quiet(300);
    audio.extend(speech());
    audio.extend(quiet(250));
    line.hear(&audio).await;
    until(&line.model, |model| model.streamed.len() > asked).await;
    // The result is said before the commit.
    std::fs::write(&gate, "").unwrap();
    line.said_until(result).await;
    line.hear(&quiet(1_300)).await;
    let said = line.said_until("I saw the result.").await;
    assert!(
        !said.iter().any(|said| said == "I did not see it."),
        "{said:?}"
    );
    let turn: Vec<Value> = line.streamed()[asked..]
        .iter()
        .filter(|request| last_words(request) == "Anything else?")
        .cloned()
        .collect();
    assert_eq!(turn.len(), 2, "the speculation and the turn started again");
    let told = |request: &Value| request.to_string().contains("Said on the call");
    assert!(!told(&turn[0]) && told(&turn[1]));
    line.hang_up().await;
}
