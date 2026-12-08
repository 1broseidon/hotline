use super::*;
use hotline_voice::realtime::{Command, RealtimeEvent};

/// A realtime model that plays the one scripted session it was given.
struct Scripted(Mutex<Option<realtime::RealtimeSession>>);
#[async_trait]
impl realtime::Realtime for Scripted {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: "test".into(),
            model_id: "front".into(),
            voice: None,
        }
    }
    fn is_subscription(&self) -> bool {
        true
    }
    async fn open(
        &self,
        _: realtime::RealtimeConfig,
    ) -> Result<realtime::RealtimeSession, speech::SpeechError> {
        lock(&self.0).take().ok_or(speech::SpeechError::Cancelled)
    }
}

struct Rig {
    _root: tempfile::TempDir,
    calls: Arc<Calls>,
    id: String,
    asked: mpsc::Receiver<Command>,
    provider: mpsc::Sender<Result<RealtimeEvent, speech::SpeechError>>,
    events: broadcast::Receiver<VoiceEvent>,
}

async fn rig() -> Rig {
    let (session, asked, provider) = realtime::RealtimeSession::scripted(64);
    let mut services = with_fake(Arc::new(Fake::default()));
    services.realtime = Some(Arc::new(Scripted(Mutex::new(Some(session)))));
    let (root, desk, calls) = desk(services);
    let id = Uuid::new_v4().to_string();
    calls.start(&id, desk).unwrap();
    let (_, events) = calls.subscribe(&id).unwrap();
    Rig {
        _root: root,
        calls,
        id,
        asked,
        provider,
        events,
    }
}

impl Rig {
    async fn send(&self, event: RealtimeEvent) {
        self.provider.send(Ok(event)).await.unwrap();
    }
    async fn speaking(&self, want: bool) {
        let (calls, id) = (self.calls.clone(), self.id.clone());
        until("the caller's speech is tracked", move || {
            calls.test_caller_speaking(&id) == want
        })
        .await;
    }
    async fn tool_result(&mut self, call: &str) -> String {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Some(Command::ToolResult {
                    call_id, output, ..
                }) = self.asked.recv().await
                    && call_id == call
                {
                    return output;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{call} was never answered"))
    }
}

fn work(call_id: &str) -> RealtimeEvent {
    RealtimeEvent::ToolCall {
        call_id: call_id.into(),
        name: "tell_teammate".into(),
        arguments: json!({"words": "Fix the build."}).to_string(),
    }
}

/// A cough opens the voice detector and closes it with no words. The call
/// must not keep waiting for a transcript that is never coming.
#[tokio::test]
async fn an_empty_transcript_after_speech_started_gives_the_floor_back() {
    let mut rig = rig().await;
    rig.send(RealtimeEvent::SpeechStarted).await;
    rig.speaking(true).await;
    rig.send(work("held-back")).await;
    rig.send(RealtimeEvent::Heard(String::new())).await;
    rig.speaking(false).await;
    rig.tool_result("held-back").await;
    // The next tool call is no longer held back for a transcript.
    rig.send(work("after")).await;
    rig.tool_result("after").await;
    while let Ok(event) = rig.events.try_recv() {
        assert!(
            !matches!(event, VoiceEvent::Heard { .. }),
            "nobody was heard: {event:?}"
        );
    }
}

#[tokio::test]
async fn a_hold_an_interrupt_and_a_dropped_connection_each_end_the_callers_turn() {
    for how in ["hold", "interrupt", "drop"] {
        let rig = rig().await;
        let socket = CancellationToken::new();
        rig.calls
            .bind_connection(
                rig.id.clone(),
                "phone",
                socket.clone(),
                CancellationToken::new(),
            )
            .unwrap();
        rig.send(RealtimeEvent::SpeechStarted).await;
        rig.speaking(true).await;
        match how {
            "hold" => rig.calls.hold(&rig.id, true, None).unwrap(),
            "interrupt" => rig.calls.interrupt(&rig.id, None).unwrap(),
            _ => socket.cancel(),
        }
        rig.speaking(false).await;
    }
}

/// A live call replaced by a newer one hands over the line its front was
/// still saying, to be written, and once: ending it again leaves nothing
/// more to write. Where the line lands on the thread is the start's own
/// order, which the warm-call test pins.
#[tokio::test]
async fn a_replaced_front_keeps_the_line_it_was_saying_once() {
    let rig = rig().await;
    rig.calls
        .test_front_says(&rig.id, "line-1", "The build is green");
    assert_eq!(
        rig.calls.test_replace(&rig.id),
        Some(Some(("line-1".into(), "The build is green".into())))
    );
    assert_eq!(rig.calls.test_replace(&rig.id), None);
}

/// One result path for work that posts home from a live call: a result
/// posted while the person is on the call is said there once and pushes
/// nothing; one posted after the hang-up pushes once and says nothing.
#[tokio::test]
async fn a_result_posted_home_is_said_on_the_call_or_pushed_after_it_never_both() {
    let (session, mut asked, _provider) = realtime::RealtimeSession::scripted(64);
    let mut services = with_fake(Arc::new(Fake::default()));
    services.realtime = Some(Arc::new(Scripted(Mutex::new(Some(session)))));
    let (_root, desk, calls) = desk(services);
    std::fs::write(desk.log.root().join("remote.json"), json!({"desktopId":"desk", "host":"desk.local", "enabled":true, "grants":[{"device":{"id":"phone","name":"Phone","pairedAt":0,"publicKey":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"},"push":{"token":"ExponentPushToken[phone]","platform":"ios"}}]}).to_string()).unwrap();
    let persona = mack(&desk).await;
    let room = desk.test_room();
    let id = Uuid::new_v4().to_string();
    calls
        .start_call(
            &id,
            CallRequest {
                thread: None,
                target: Some(persona.clone()),
                stream_audio: true,
                input_mode: VoiceInputMode::Audio,
                mode: VoiceCallMode::Front,
                mic_rate: Some(48_000),
                endpoint: false,
                locale: None,
            },
            desk.clone(),
        )
        .unwrap();
    let helper = crate::contract::ThreadId::side("helper");
    let post = |text: &str, spoken: &str| crate::session::Post {
        said: Some(spoken.to_string()),
        ..crate::session::Post::words(text)
    };
    let posted = |text: &str| {
        desk.log
            .load(&StreamId::Tape(persona.clone()))
            .into_iter()
            .find(|event| event["kind"] == "agent" && event["text"] == text)
            .unwrap()
    };
    room.post(
        &persona,
        &helper,
        post(
            "BOATS: twelve in the harbour.",
            "<spoken>Twelve boats.</spoken><written>BOATS: twelve in the harbour.</written>",
        ),
    )
    .unwrap();
    let said = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(realtime::Command::Say(text)) = asked.recv().await {
                return text;
            }
        }
    })
    .await
    .expect("said on the call");
    assert_eq!(said, "Twelve boats.");
    assert_eq!(posted("BOATS: twelve in the harbour.")["silent"], true);
    assert!(room.sent_voice_pushes().is_empty(), "heard once: no push");

    calls.end(&id).unwrap();
    until("the call is over", || calls.on_call(&persona).is_none()).await;
    room.post(
        &persona,
        &helper,
        post(
            "LENS: clean.",
            "<spoken>The lens is clean.</spoken><written>LENS: clean.</written>",
        ),
    )
    .unwrap();
    assert!(posted("LENS: clean.").get("silent").is_none());
    let pushes = room.sent_voice_pushes();
    assert_eq!(pushes.len(), 1, "{pushes:?}");
    assert!(pushes[0]["body"].as_str().unwrap().contains("LENS: clean."));
    while let Ok(command) = asked.try_recv() {
        assert!(
            !matches!(command, realtime::Command::Say(_)),
            "nothing is said after the hang-up: {command:?}"
        );
    }
}
