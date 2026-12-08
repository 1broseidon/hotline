use super::*;
use crate::realtime::RealtimeTool;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

type Fixture = WebSocketStream<TcpStream>;

/// What one handshake asked for.
#[derive(Clone, Default)]
struct Seen {
    path: String,
    key: Option<String>,
}

async fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (listener, url)
}

// Tungstenite requires its HTTP response as this callback's error type.
#[expect(clippy::result_large_err, reason = "tungstenite fixes this error type")]
async fn accept(listener: &TcpListener) -> (Fixture, Seen) {
    let (socket, _) = listener.accept().await.unwrap();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let record = seen.clone();
    let socket = accept_hdr_async(socket, move |request: &Request, response: Response| {
        *record.lock().unwrap() = Seen {
            path: request.uri().to_string(),
            key: request
                .headers()
                .get("x-goog-api-key")
                .map(|key| key.to_str().unwrap().to_string()),
        };
        Ok(response)
    })
    .await
    .unwrap();
    let seen = seen.lock().unwrap().clone();
    (socket, seen)
}

async fn send(socket: &mut Fixture, message: Value) {
    socket
        .send(Message::Text(message.to_string().into()))
        .await
        .unwrap();
}

/// The next message from the client. A paused microphone's stream end is
/// passed over: only `the_microphone_paused_ends_the_audio_stream` waits for it.
async fn receive(socket: &mut Fixture) -> Value {
    loop {
        let message = match timeout(Duration::from_secs(5), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
        {
            Message::Text(text) => serde_json::from_str::<Value>(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => continue,
            other => panic!("expected a message, got {other:?}"),
        };
        if message["realtimeInput"]["audioStreamEnd"] != true {
            return message;
        }
    }
}

/// Takes the client's setup, answers it, and returns it.
async fn handshake(socket: &mut Fixture) -> Value {
    let setup = receive(socket).await;
    send(socket, json!({"setupComplete": {}})).await;
    setup["setup"].clone()
}

/// The client closed this connection.
async fn closed(socket: &mut Fixture) {
    loop {
        match timeout(Duration::from_secs(5), socket.next())
            .await
            .unwrap()
        {
            None | Some(Err(_) | Ok(Message::Close(_))) => return,
            Some(Ok(Message::Text(text))) if text.contains("audioStreamEnd") => {}
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(other)) => panic!("expected the close, got {other:?}"),
        }
    }
}

fn config() -> RealtimeConfig {
    RealtimeConfig {
        instructions: "You are the front.".into(),
        voice: "Sulafat".into(),
        tools: vec![RealtimeTool {
            name: "tell_teammate".into(),
            description: "Give the teammate the caller's words.".into(),
            parameters: json!({"type": "object", "properties": {"words": {"type": "string"}},
                "required": ["words"], "additionalProperties": false}),
        }],
        input_rate: 16_000,
        output_rate: 24_000,
    }
}

/// Gemini Live at the fixture. Its waits are long enough that every piece a
/// fixture sends back to back arrives within them on a loaded machine.
fn voice(url: &str) -> GeminiLive {
    let mut voice = GeminiLive::new(Endpoint {
        provider_id: "google".into(),
        base_url: url.into(),
        key: Some("test-key".into()),
    });
    voice.waits.settle = Duration::from_secs(1);
    voice.waits.words = Duration::from_secs(2);
    voice
}

async fn next(session: &mut RealtimeSession) -> RealtimeEvent {
    timeout(Duration::from_secs(5), session.events.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

/// The events up to and including the first that `last` matches.
async fn until(
    session: &mut RealtimeSession,
    last: impl Fn(&RealtimeEvent) -> bool,
) -> Vec<RealtimeEvent> {
    let mut events = Vec::new();
    loop {
        let event = next(session).await;
        let done = last(&event);
        events.push(event);
        if done {
            return events;
        }
    }
}

/// What the core reads to admit work: the caller's words and the calls.
fn words_and_calls(events: &[RealtimeEvent]) -> Vec<RealtimeEvent> {
    events
        .iter()
        .filter(|event| {
            matches!(
                event,
                RealtimeEvent::Heard(_) | RealtimeEvent::ToolCall { .. }
            )
        })
        .cloned()
        .collect()
}

fn pcm(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

fn spoken(text: &str) -> Value {
    json!({"serverContent": {"outputTranscription": {"text": text}}})
}

fn heard(text: &str) -> Value {
    json!({"serverContent": {"inputTranscription": {"text": text}}})
}

fn done() -> Value {
    json!({"serverContent": {"turnComplete": true}})
}

fn tool_call(id: &str, words: &str) -> Value {
    json!({"toolCall": {"functionCalls": [
        {"id": id, "name": "tell_teammate", "args": {"words": words}},
    ]}})
}

fn tell(id: &str, words: &str) -> RealtimeEvent {
    RealtimeEvent::ToolCall {
        call_id: id.into(),
        name: "tell_teammate".into(),
        arguments: json!({"words": words}).to_string(),
    }
}

async fn finish(server: JoinHandle<()>) {
    timeout(Duration::from_secs(10), server)
        .await
        .unwrap()
        .unwrap();
}

/// The setup carries the whole call, the key rides a header and never the
/// URL, and nothing is sent before the server says the setup is complete.
#[tokio::test]
async fn a_session_opens_with_its_setup_and_sends_nothing_before_setup_complete() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, seen) = accept(&listener).await;
        assert_eq!(
            seen.path,
            "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"
        );
        assert_eq!(seen.key.as_deref(), Some("test-key"));
        let setup = receive(&mut socket).await;
        let keys: Vec<&String> = setup.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["setup"], "the first message is the setup alone");
        let setup = &setup["setup"];
        assert_eq!(setup["model"], "models/gemini-4-live");
        assert_eq!(
            setup["generationConfig"],
            json!({"responseModalities": ["AUDIO"],
                "speechConfig": {"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": "Sulafat"}}}})
        );
        assert_eq!(
            setup["systemInstruction"],
            json!({"parts": [{"text": "You are the front."}]})
        );
        assert_eq!(
            setup["tools"],
            json!([{"functionDeclarations": [{
                "name": "tell_teammate",
                "description": "Give the teammate the caller's words.",
                "parametersJsonSchema": {"type": "object", "properties": {"words": {"type": "string"}},
                    "required": ["words"], "additionalProperties": false},
                "behavior": "NON_BLOCKING",
            }]}])
        );
        assert_eq!(setup["inputAudioTranscription"], json!({}));
        assert_eq!(setup["outputAudioTranscription"], json!({}));
        assert_eq!(
            setup["contextWindowCompression"],
            json!({"triggerTokens": "16000", "slidingWindow": {"targetTokens": "8000"}})
        );
        assert_eq!(setup["sessionResumption"], json!({}));
        assert!(setup.get("thinkingConfig").is_none());
        // Before the answer, the session does not exist: whatever came now
        // would have been sent too early. The audio follows the answer.
        send(
            &mut socket,
            json!({"sessionResumptionUpdate": {"resumable": false}}),
        )
        .await;
        send(&mut socket, json!({"setupComplete": {}})).await;
        let audio = receive(&mut socket).await;
        assert_eq!(
            audio,
            json!({"realtimeInput": {"audio": {"data": pcm(&[1, 0, 2, 0]), "mimeType": "audio/pcm;rate=16000"}}})
        );
        closed(&mut socket).await;
    });
    let gemini = voice(&url);
    assert_eq!(gemini.id().model_id, MODEL);
    assert_eq!(gemini.id().provider_id, "google");
    assert!(!gemini.is_subscription());
    assert_eq!(gemini.input_rate(), 16_000);
    assert!(!gemini.delegates());
    let session = gemini.open(config()).await.unwrap();
    session.input.push_audio(vec![1, 0, 2, 0]).await.unwrap();
    session.close().await;
    finish(server).await;
}

#[tokio::test]
async fn it_speaks_only_24_khz_and_hears_any_rate_it_is_labelled_with() {
    let mut odd = config();
    odd.output_rate = 16_000;
    // Nothing listens here; a connection attempt would be Unreachable.
    let error = voice("http://127.0.0.1:9").open(odd).await.err().unwrap();
    assert!(matches!(error, SpeechError::UnsupportedFormat(_)));
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        let audio = receive(&mut socket).await;
        assert_eq!(
            audio["realtimeInput"]["audio"]["mimeType"],
            "audio/pcm;rate=24000"
        );
        closed(&mut socket).await;
    });
    let mut twenty_four = config();
    twenty_four.input_rate = 24_000;
    let session = voice(&url).open(twenty_four).await.unwrap();
    session.input.push_audio(vec![0, 0]).await.unwrap();
    session.close().await;
    finish(server).await;
}

/// Every part of a message is the model's: two chunks of speech in one
/// message are both played, and its transcript and turn end follow.
#[tokio::test]
async fn every_part_of_the_reply_is_played_and_the_turn_ends_once() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        send(
            &mut socket,
            json!({"serverContent": {"modelTurn": {"parts": [
                {"inlineData": {"mimeType": "audio/pcm;rate=24000", "data": pcm(&[5, 0, 6, 0])}},
                {"text": "a thought, not speech"},
                {"inlineData": {"mimeType": "audio/pcm;rate=24000", "data": pcm(&[7, 0])}},
            ]}, "outputTranscription": {"text": "Hello"}}}),
        )
        .await;
        send(
            &mut socket,
            json!({"serverContent": {"generationComplete": true}}),
        )
        .await;
        send(&mut socket, done()).await;
        closed(&mut socket).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    assert_eq!(
        next(&mut session).await,
        RealtimeEvent::Audio(vec![5, 0, 6, 0])
    );
    assert_eq!(next(&mut session).await, RealtimeEvent::Audio(vec![7, 0]));
    assert_eq!(
        next(&mut session).await,
        RealtimeEvent::Saying("Hello".into())
    );
    assert_eq!(next(&mut session).await, RealtimeEvent::ResponseDone);
    session.close().await;
    finish(server).await;
}

/// A new standing context replaces the system instruction mid-session, with
/// no reply asked for, and waits for the reply in progress to end.
#[tokio::test]
async fn a_new_context_is_a_context_update_sent_once_the_reply_ends() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        send(&mut socket, spoken("Working on it.")).await;
        // The audio given after the context comes first: the context waits.
        let audio = receive(&mut socket).await;
        assert!(audio["realtimeInput"]["audio"].is_object(), "{audio}");
        send(&mut socket, done()).await;
        let update = receive(&mut socket).await;
        assert_eq!(
            update,
            json!({"contextUpdate": {"systemInstruction": {"parts": [{"text": "Work running: the parser."}]}}})
        );
        // Idle, the next one goes at once; the latest of two wins.
        let update = receive(&mut socket).await;
        assert_eq!(
            update["contextUpdate"]["systemInstruction"]["parts"][0]["text"],
            "Work done."
        );
        closed(&mut socket).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    assert_eq!(
        next(&mut session).await,
        RealtimeEvent::Saying("Working on it.".into())
    );
    session
        .input
        .instructions("Work running: the tests.")
        .await
        .unwrap();
    session
        .input
        .instructions("Work running: the parser.")
        .await
        .unwrap();
    session.input.push_audio(vec![0, 0]).await.unwrap();
    assert_eq!(next(&mut session).await, RealtimeEvent::ResponseDone);
    session.input.instructions("Work done.").await.unwrap();
    session.close().await;
    finish(server).await;
}

/// A result names the call it answers; one the model should not speak after
/// is SILENT and one it should is WHEN_IDLE. A call the server cancelled is
/// never delivered if it was still held, and its result never sent if it was.
#[tokio::test]
async fn results_are_scheduled_silent_or_when_idle_and_a_cancelled_call_is_not_answered() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        send(&mut socket, heard("Fix the build.")).await;
        send(&mut socket, tool_call("c1", "Fix the build.")).await;
        send(&mut socket, done()).await;
        assert_eq!(
            receive(&mut socket).await,
            json!({"toolResponse": {"functionResponses": [{
                "id": "c1", "name": "tell_teammate",
                "response": {"output": "", "scheduling": "SILENT"},
                "scheduling": "SILENT",
            }]}})
        );
        send(&mut socket, heard("And the docs.")).await;
        send(&mut socket, tool_call("c2", "And the docs.")).await;
        send(&mut socket, done()).await;
        assert_eq!(
            receive(&mut socket).await,
            json!({"toolResponse": {"functionResponses": [{
                "id": "c2", "name": "tell_teammate",
                "response": {"output": "Started.", "scheduling": "WHEN_IDLE"},
                "scheduling": "WHEN_IDLE",
            }]}})
        );
        send(&mut socket, spoken("Started on the docs.")).await;
        send(&mut socket, done()).await;
        // Cancelled while it waits for the caller's words: never delivered.
        send(&mut socket, heard("Never mind.")).await;
        send(&mut socket, tool_call("c3", "Never mind.")).await;
        send(
            &mut socket,
            json!({"toolCallCancellation": {"ids": ["c3"]}}),
        )
        .await;
        send(&mut socket, done()).await;
        send(&mut socket, heard("Check the tests.")).await;
        send(&mut socket, tool_call("c4", "Check the tests.")).await;
        send(&mut socket, done()).await;
        // Cancelled once delivered: its result is not sent, so the next
        // thing on the wire is the audio given after it.
        assert!(receive(&mut socket).await["realtimeInput"]["audio"].is_object());
        send(
            &mut socket,
            json!({"toolCallCancellation": {"ids": ["c4"]}}),
        )
        .await;
        send(&mut socket, done()).await;
        assert!(receive(&mut socket).await["realtimeInput"]["audio"].is_object());
        closed(&mut socket).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    let events = until(&mut session, |event| {
        matches!(event, RealtimeEvent::ToolCall { .. })
    })
    .await;
    assert_eq!(
        words_and_calls(&events),
        [
            RealtimeEvent::Heard("Fix the build.".into()),
            tell("c1", "Fix the build.")
        ]
    );
    session.input.tool_result("c1", "", false).await.unwrap();
    let events = until(&mut session, |event| {
        matches!(event, RealtimeEvent::ToolCall { .. })
    })
    .await;
    assert_eq!(
        words_and_calls(&events),
        [
            RealtimeEvent::Heard("And the docs.".into()),
            tell("c2", "And the docs.")
        ]
    );
    session
        .input
        .tool_result("c2", "Started.", true)
        .await
        .unwrap();
    let events = until(&mut session, |event| {
        matches!(event, RealtimeEvent::ToolCall { .. })
    })
    .await;
    assert_eq!(
        words_and_calls(&events),
        [
            RealtimeEvent::Heard("Never mind.".into()),
            RealtimeEvent::Heard("Check the tests.".into()),
            tell("c4", "Check the tests."),
        ]
    );
    session.input.push_audio(vec![0, 0]).await.unwrap();
    until(&mut session, |event| *event == RealtimeEvent::ResponseDone).await;
    session
        .input
        .tool_result("c4", "Started.", true)
        .await
        .unwrap();
    session.input.push_audio(vec![0, 0]).await.unwrap();
    session.close().await;
    finish(server).await;
}

/// A line to say, or a text turn, cuts off a reply in progress, so each
/// waits for the model and the caller to be quiet, and goes once.
#[tokio::test]
async fn lines_wait_for_quiet_and_are_each_said_once() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        send(&mut socket, heard("Find the notes.")).await;
        send(&mut socket, spoken("Let me look.")).await;
        // Both lines wait behind the reply: the audio given after them is first.
        assert!(receive(&mut socket).await["realtimeInput"]["audio"].is_object());
        send(&mut socket, done()).await;
        assert_eq!(
            receive(&mut socket).await,
            json!({"clientContent": {"turns": [{"role": "user", "parts": [
                {"text": format!("{}The checks passed.", crate::realtime::SAY_THIS)}]}],
                "turnComplete": true}})
        );
        // The caller talks before the line is said: the text turn waits for
        // them too.
        send(&mut socket, heard("Great, thanks.")).await;
        send(&mut socket, spoken("The checks passed.")).await;
        send(&mut socket, done()).await;
        let text = receive(&mut socket).await;
        assert_eq!(
            text,
            json!({"clientContent": {"turns": [{"role": "user", "parts": [
                {"text": "The deploy finished."}]}], "turnComplete": true}})
        );
        send(&mut socket, spoken("The deploy finished.")).await;
        send(&mut socket, done()).await;
        // Nothing more was queued, so nothing else is said.
        assert!(receive(&mut socket).await["realtimeInput"]["audio"].is_object());
        closed(&mut socket).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    until(&mut session, |event| {
        *event == RealtimeEvent::Saying("Let me look.".into())
    })
    .await;
    session.input.say("The checks passed.").await.unwrap();
    session.input.text("The deploy finished.").await.unwrap();
    session.input.push_audio(vec![0, 0]).await.unwrap();
    let events = until(&mut session, |event| {
        *event == RealtimeEvent::Saying("The deploy finished.".into())
    })
    .await;
    // The first turn is heard on its own clock, before or after its reply ends.
    let mut first = events[..2].to_vec();
    first.sort_by_key(|event| format!("{event:?}"));
    assert_eq!(
        first,
        [
            RealtimeEvent::Heard("Find the notes.".into()),
            RealtimeEvent::ResponseDone
        ]
    );
    assert_eq!(
        events[2..],
        [
            RealtimeEvent::SpeechStarted,
            RealtimeEvent::Saying("The checks passed.".into()),
            RealtimeEvent::ResponseDone,
            RealtimeEvent::Heard("Great, thanks.".into()),
            RealtimeEvent::Saying("The deploy finished.".into()),
        ]
    );
    assert_eq!(next(&mut session).await, RealtimeEvent::ResponseDone);
    session.input.push_audio(vec![0, 0]).await.unwrap();
    session.close().await;
    finish(server).await;
}

/// The caller's words come in pieces: they are one Heard for the turn. A
/// tool call the model makes before those words are in is held until they
/// are, so the core sees what the person said before what the model did.
#[tokio::test]
async fn a_tool_call_ahead_of_the_callers_words_is_delivered_after_them() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        // The worst order the server allows: the call, then the words.
        send(&mut socket, tool_call("c1", "Fix the build.")).await;
        send(&mut socket, heard(" Fix the")).await;
        send(&mut socket, heard(" build.")).await;
        send(&mut socket, spoken("On it.")).await;
        send(&mut socket, done()).await;
        // Words that start while the model is quiet start a caller turn.
        send(&mut socket, heard("Also")).await;
        send(&mut socket, heard(" the docs.")).await;
        send(
            &mut socket,
            json!({"voiceActivity": {"type": "ACTIVITY_END"}}),
        )
        .await;
        closed(&mut socket).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    let mut order = Vec::new();
    while order.len() < 2 {
        match next(&mut session).await {
            event @ (RealtimeEvent::Heard(_) | RealtimeEvent::ToolCall { .. }) => order.push(event),
            RealtimeEvent::SpeechStarted => panic!("the words were late, not a new turn"),
            _ => {}
        }
    }
    assert_eq!(
        order,
        [
            RealtimeEvent::Heard("Fix the build.".into()),
            tell("c1", "Fix the build.")
        ]
    );
    assert_eq!(next(&mut session).await, RealtimeEvent::SpeechStarted);
    assert_eq!(
        next(&mut session).await,
        RealtimeEvent::Heard("Also the docs.".into())
    );
    session.close().await;
    finish(server).await;
}

/// G1 (Shield, Gemini review): the wait for the caller's words is
/// bounded, and a turn whose words do not come within it is heard with
/// none before the call it held goes on, so the core does not admit the
/// call on an earlier turn's words. Words that come after are a turn of
/// their own.
#[tokio::test]
async fn a_held_tool_call_goes_on_when_the_words_never_come() {
    let (listener, url) = listen().await;
    let (answered_tx, answered_rx) = tokio::sync::oneshot::channel::<()>();
    let (late_tx, late_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        send(&mut socket, heard("What's the weather?")).await;
        send(&mut socket, spoken("Sunny.")).await;
        send(&mut socket, done()).await;
        answered_rx.await.unwrap();
        // A new reply nobody asked for: the caller spoke, and their words
        // are slower than the wait.
        send(&mut socket, tool_call("c1", "Email the deck to Bob.")).await;
        late_rx.await.unwrap();
        send(&mut socket, heard("Email the deck to Bob.")).await;
        closed(&mut socket).await;
    });
    let mut gemini = voice(&url);
    gemini.waits.words = Duration::from_millis(100);
    let mut session = gemini.open(config()).await.unwrap();
    // The first turn is heard and answered, in either order.
    let mut events = Vec::new();
    while !(events.contains(&RealtimeEvent::ResponseDone)
        && events
            .iter()
            .any(|event| matches!(event, RealtimeEvent::Heard(_))))
    {
        events.push(next(&mut session).await);
    }
    answered_tx.send(()).unwrap();
    events.extend(
        until(&mut session, |event| {
            matches!(event, RealtimeEvent::ToolCall { .. })
        })
        .await,
    );
    assert_eq!(
        words_and_calls(&events),
        [
            RealtimeEvent::Heard("What's the weather?".into()),
            RealtimeEvent::Heard(String::new()),
            tell("c1", "Email the deck to Bob."),
        ]
    );
    late_tx.send(()).unwrap();
    let events = until(&mut session, |event| {
        matches!(event, RealtimeEvent::Heard(_))
    })
    .await;
    assert_eq!(
        words_and_calls(&events),
        [RealtimeEvent::Heard("Email the deck to Bob.".into())]
    );
    session.close().await;
    finish(server).await;
}

/// The person talks over the reply: the caller's turn starts, the rest of
/// the cut reply is dropped, and the played length has no wire event. The
/// reply nobody asked for answered a turn whose words never came, which is
/// heard with none (G1) as the person's new turn starts.
#[tokio::test]
async fn a_barge_in_starts_the_callers_turn_and_drops_the_rest_of_the_reply() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        send(&mut socket, spoken("The newest file is")).await;
        send(
            &mut socket,
            json!({"voiceActivity": {"type": "ACTIVITY_START"}}),
        )
        .await;
        send(&mut socket, json!({"serverContent": {"interrupted": true}})).await;
        send(&mut socket, spoken(" the call notes.")).await;
        send(&mut socket, done()).await;
        // The played length is not on the wire: the audio after it is next.
        assert!(receive(&mut socket).await["realtimeInput"]["audio"].is_object());
        send(&mut socket, heard("Which one was newest?")).await;
        send(&mut socket, spoken("The call notes.")).await;
        send(&mut socket, done()).await;
        closed(&mut socket).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    assert_eq!(
        next(&mut session).await,
        RealtimeEvent::Saying("The newest file is".into())
    );
    assert_eq!(
        next(&mut session).await,
        RealtimeEvent::Heard(String::new())
    );
    assert_eq!(next(&mut session).await, RealtimeEvent::SpeechStarted);
    assert_eq!(next(&mut session).await, RealtimeEvent::ResponseDone);
    session.input.truncate(400).await.unwrap();
    session.input.push_audio(vec![0, 0]).await.unwrap();
    assert_eq!(
        next(&mut session).await,
        RealtimeEvent::Saying("The call notes.".into())
    );
    assert_eq!(next(&mut session).await, RealtimeEvent::ResponseDone);
    assert_eq!(
        next(&mut session).await,
        RealtimeEvent::Heard("Which one was newest?".into())
    );
    session.close().await;
    finish(server).await;
}

/// What a cut reply was and how much of it played reach a fresh session.
#[tokio::test]
async fn a_cut_reply_and_how_much_of_it_played_reach_a_fresh_session() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut first, _) = accept(&listener).await;
        handshake(&mut first).await;
        send(&mut first, spoken("The newest file is")).await;
        send(&mut first, json!({"serverContent": {"interrupted": true}})).await;
        send(&mut first, done()).await;
        assert!(receive(&mut first).await["realtimeInput"]["audio"].is_object());
        drop(first);
        let (mut second, _) = accept(&listener).await;
        let setup = handshake(&mut second).await;
        assert_eq!(setup["sessionResumption"], json!({}));
        let instructions = setup["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .unwrap();
        assert!(
            instructions.ends_with(
                "\nYou: [Interrupted speech; not heard to the end] The newest file is\nPlayback: The caller interrupted the last reply at 400 ms. It was not heard to the end. Answer the interruption instead of continuing it."
            ),
            "{instructions}"
        );
        closed(&mut second).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    until(&mut session, |event| *event == RealtimeEvent::ResponseDone).await;
    session.input.truncate(400).await.unwrap();
    session.input.push_audio(vec![0, 0]).await.unwrap();
    until(&mut session, |event| *event == RealtimeEvent::Renewed).await;
    session.close().await;
    finish(server).await;
}

#[tokio::test]
async fn the_microphone_paused_ends_the_audio_stream() {
    let (listener, url) = listen().await;
    let (ended, stream_ended) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        handshake(&mut socket).await;
        let mut raw = Vec::new();
        while raw.len() < 2 {
            match timeout(Duration::from_secs(5), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
            {
                Message::Text(text) => raw.push(serde_json::from_str::<Value>(&text).unwrap()),
                Message::Ping(_) | Message::Pong(_) => {}
                other => panic!("expected a message, got {other:?}"),
            }
        }
        assert!(raw[0]["realtimeInput"]["audio"].is_object());
        assert_eq!(raw[1], json!({"realtimeInput": {"audioStreamEnd": true}}));
        ended.send(()).unwrap();
        closed(&mut socket).await;
    });
    let mut gemini = voice(&url);
    gemini.waits.mic_pause = Duration::from_millis(50);
    let session = gemini.open(config()).await.unwrap();
    session.input.push_audio(vec![0, 0]).await.unwrap();
    timeout(Duration::from_secs(5), stream_ended)
        .await
        .unwrap()
        .unwrap();
    session.close().await;
    finish(server).await;
}

/// A `goAway` moves the call to a new connection between replies, resumed
/// from the latest handle with the latest context: a line given during the
/// reply is said once, on the new connection, and nothing is lost or said
/// twice. It is a renewal, not a reconnect.
#[tokio::test]
async fn a_go_away_mid_reply_resumes_between_replies_without_saying_anything_twice() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut first, _) = accept(&listener).await;
        handshake(&mut first).await;
        send(
            &mut first,
            json!({"sessionResumptionUpdate": {"newHandle": "handle-1", "resumable": true}}),
        )
        .await;
        send(&mut first, heard("What changed?")).await;
        send(&mut first, spoken("Two files")).await;
        // Mid-reply nothing is resumable, and the last handle stands.
        send(
            &mut first,
            json!({"sessionResumptionUpdate": {"resumable": false}}),
        )
        .await;
        send(&mut first, json!({"goAway": {"timeLeft": "50s"}})).await;
        send(&mut first, spoken(" changed.")).await;
        // The line and the context given mid-reply wait: the audio is first.
        assert!(receive(&mut first).await["realtimeInput"]["audio"].is_object());
        send(&mut first, done()).await;
        let (mut second, seen) = accept(&listener).await;
        assert_eq!(seen.key.as_deref(), Some("test-key"));
        let setup = handshake(&mut second).await;
        assert_eq!(setup["sessionResumption"], json!({"handle": "handle-1"}));
        assert_eq!(
            setup["systemInstruction"]["parts"][0]["text"],
            "Context: two files changed."
        );
        // The old connection is closed with nothing more sent on it.
        closed(&mut first).await;
        assert_eq!(
            receive(&mut second).await["clientContent"]["turns"][0]["parts"][0]["text"],
            format!("{}The tests pass.", crate::realtime::SAY_THIS)
        );
        send(&mut second, spoken("The tests pass.")).await;
        send(&mut second, done()).await;
        assert!(receive(&mut second).await["realtimeInput"]["audio"].is_object());
        closed(&mut second).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    until(&mut session, |event| {
        *event == RealtimeEvent::Saying("Two files".into())
    })
    .await;
    session.input.say("The tests pass.").await.unwrap();
    session
        .input
        .instructions("Context: two files changed.")
        .await
        .unwrap();
    session.input.push_audio(vec![0, 0]).await.unwrap();
    let mut events = until(&mut session, |event| {
        *event == RealtimeEvent::Saying("The tests pass.".into())
    })
    .await;
    events.push(next(&mut session).await);
    // The words are heard on their own clock, before or after the reply
    // ends; the move waits for both.
    let (before, after) = events.split_at(3);
    let mut before = before.to_vec();
    before.sort_by_key(|event| format!("{event:?}"));
    assert_eq!(
        before,
        [
            RealtimeEvent::Heard("What changed?".into()),
            RealtimeEvent::ResponseDone,
            RealtimeEvent::Saying(" changed.".into()),
        ]
    );
    assert_eq!(
        after,
        [
            RealtimeEvent::Renewed,
            RealtimeEvent::Saying("The tests pass.".into()),
            RealtimeEvent::ResponseDone,
        ]
    );
    session.input.push_audio(vec![0, 0]).await.unwrap();
    session.close().await;
    finish(server).await;
}

/// A dropped connection resumes from the handle; when the server refuses
/// the handle, a fresh session starts with the conversation's transcript,
/// in the order it was said.
#[tokio::test]
async fn a_lost_connection_resumes_and_falls_back_to_the_transcript_when_it_cannot() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut first, _) = accept(&listener).await;
        handshake(&mut first).await;
        send(&mut first, heard("Check the tests.")).await;
        send(&mut first, spoken("On it.")).await;
        send(&mut first, done()).await;
        send(
            &mut first,
            json!({"sessionResumptionUpdate": {"newHandle": "handle-1", "resumable": true}}),
        )
        .await;
        assert!(receive(&mut first).await["realtimeInput"]["audio"].is_object());
        drop(first);
        // The handle is tried first, and refused.
        let (mut second, _) = accept(&listener).await;
        let setup = receive(&mut second).await;
        assert_eq!(
            setup["setup"]["sessionResumption"],
            json!({"handle": "handle-1"})
        );
        second
            .close(Some(CloseFrame {
                code: CloseCode::Policy,
                reason: "session not found".into(),
            }))
            .await
            .unwrap();
        let (mut third, _) = accept(&listener).await;
        let setup = handshake(&mut third).await;
        assert_eq!(setup["sessionResumption"], json!({}));
        let instructions = setup["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .unwrap();
        assert!(
            instructions.starts_with("You are the front.\n\n"),
            "{instructions}"
        );
        assert!(
            instructions.ends_with("\nCaller: Check the tests.\nYou: On it."),
            "{instructions}"
        );
        assert_eq!(
            receive(&mut third).await["realtimeInput"]["audio"]["data"],
            pcm(&[7, 0])
        );
        closed(&mut third).await;
    });
    let mut session = voice(&url).open(config()).await.unwrap();
    until(&mut session, |event| *event == RealtimeEvent::ResponseDone).await;
    session.input.push_audio(vec![0, 0]).await.unwrap();
    let events = until(&mut session, |event| *event == RealtimeEvent::Renewed).await;
    // The turn is heard on its own clock or as the connection goes, never twice.
    let heard: Vec<_> = events
        .iter()
        .filter(|event| matches!(event, RealtimeEvent::Heard(_)))
        .collect();
    assert_eq!(heard, [&RealtimeEvent::Heard("Check the tests.".into())]);
    let moves: Vec<_> = events
        .iter()
        .filter(|event| matches!(event, RealtimeEvent::Reconnecting | RealtimeEvent::Renewed))
        .collect();
    assert_eq!(
        moves,
        [&RealtimeEvent::Reconnecting, &RealtimeEvent::Renewed]
    );
    session.input.push_audio(vec![7, 0]).await.unwrap();
    session.close().await;
    finish(server).await;
}

// Tungstenite requires its HTTP response as this callback's error type.
#[expect(clippy::result_large_err, reason = "tungstenite fixes this error type")]
fn refuse(_: &Request, _: Response) -> Result<Response, ErrorResponse> {
    Err(http::Response::builder()
        .status(403)
        .body(Some("API key not valid: secret".into()))
        .unwrap())
}

/// A refused setup fails the open with no words of the server's; a refused
/// handshake is its status.
#[tokio::test]
async fn a_refused_setup_or_handshake_fails_open_without_the_servers_words() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        receive(&mut socket).await;
        socket
            .close(Some(CloseFrame {
                code: CloseCode::Invalid,
                reason: "Invalid JSON payload: secret words".into(),
            }))
            .await
            .unwrap();
    });
    let error = voice(&url).open(config()).await.err().unwrap();
    assert_eq!(
        error,
        SpeechError::Malformed {
            provider_id: "google".into()
        }
    );
    finish(server).await;

    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        assert!(accept_hdr_async(socket, refuse).await.is_err());
    });
    let error = voice(&url).open(config()).await.err().unwrap();
    assert_eq!(
        error,
        SpeechError::Refused {
            provider_id: "google".into(),
            status: 403
        }
    );
    assert!(!error.to_string().contains("secret"));
    finish(server).await;
}

#[test]
fn a_go_away_time_left_is_a_protobuf_duration() {
    assert_eq!(
        time_left(&json!("9.5s")),
        Some(Duration::from_millis(9_500))
    );
    assert_eq!(time_left(&json!("10s")), Some(Duration::from_secs(10)));
    assert_eq!(time_left(&json!("ten")), None);
    assert_eq!(time_left(&json!(10)), None);
}

#[tokio::test]
#[ignore = "opens Gemini Live on a real key; needs HOTLINE_LIVE_GOOGLE_KEY"]
async fn live_gemini_answers_a_text_turn_with_speech_and_its_transcript() {
    let gemini = GeminiLive::new(Endpoint {
        provider_id: "google".into(),
        base_url: "https://generativelanguage.googleapis.com".into(),
        key: Some(std::env::var("HOTLINE_LIVE_GOOGLE_KEY").expect("HOTLINE_LIVE_GOOGLE_KEY")),
    });
    let mut session = gemini.open(config()).await.unwrap();
    session
        .input
        .instructions("You are the front. Answer in one short sentence.")
        .await
        .unwrap();
    session.input.say("Hello from the test.").await.unwrap();
    let mut audio = 0;
    let mut said = String::new();
    loop {
        match timeout(Duration::from_secs(30), session.events.recv())
            .await
            .expect("Gemini Live did not answer")
            .expect("the session ended")
            .expect("Gemini Live failed")
        {
            RealtimeEvent::Audio(pcm) => audio += pcm.len(),
            RealtimeEvent::Saying(piece) => said.push_str(&piece),
            RealtimeEvent::ResponseDone => break,
            _ => {}
        }
    }
    eprintln!("{MODEL}: {said} ({audio} bytes)");
    assert!(audio > 0, "no speech came back");
    session.close().await;
}

/// G3 (Shield, Gemini review): a session resumed by its handle still waits
/// for the result of a call it made before the connection went, and is sent
/// it there; the same call sent again by the resumed session is taken once.
#[tokio::test]
async fn a_resumed_session_gets_its_calls_results_and_a_call_sent_again_is_taken_once() {
    let (listener, url) = listen().await;
    let (seen_tx, seen_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let (mut first, _) = accept(&listener).await;
        handshake(&mut first).await;
        send(
            &mut first,
            json!({"sessionResumptionUpdate": {"newHandle": "handle-1", "resumable": true}}),
        )
        .await;
        send(&mut first, tool_call("c1", "Fix the build.")).await;
        seen_rx.await.unwrap();
        drop(first);
        let (mut second, _) = accept(&listener).await;
        let setup = handshake(&mut second).await;
        assert_eq!(setup["sessionResumption"], json!({"handle": "handle-1"}));
        // The resumed session sends the unanswered call again, then a new one.
        send(&mut second, tool_call("c1", "Fix the build.")).await;
        send(&mut second, tool_call("c2", "Check the docs.")).await;
        let result = receive(&mut second).await;
        let response = &result["toolResponse"]["functionResponses"][0];
        assert_eq!(response["id"], "c1", "{result}");
        assert_eq!(response["response"]["output"], "Work accepted.");
        closed(&mut second).await;
    });
    let mut gemini = voice(&url);
    gemini.waits.words = Duration::from_millis(100);
    let mut session = gemini.open(config()).await.unwrap();
    let events = until(&mut session, |event| {
        matches!(event, RealtimeEvent::ToolCall { .. })
    })
    .await;
    assert_eq!(
        events.last(),
        Some(&tell("c1", "Fix the build.")),
        "{events:?}"
    );
    seen_tx.send(()).unwrap();
    let events = until(
        &mut session,
        |event| matches!(event, RealtimeEvent::ToolCall { call_id, .. } if call_id == "c2"),
    )
    .await;
    assert!(events.contains(&RealtimeEvent::Renewed), "{events:?}");
    assert!(
        !events.contains(&tell("c1", "Fix the build.")),
        "taken once: {events:?}"
    );
    session
        .input
        .tool_result("c1", "Work accepted.", false)
        .await
        .unwrap();
    session.close().await;
    finish(server).await;
}

/// G3: a fresh session, when the handle is refused, knows none of the old
/// session's calls: its transcript says each one still unanswered was
/// taken, so the model does not make it again.
#[tokio::test]
async fn a_fresh_session_is_told_the_calls_the_old_one_made() {
    let (listener, url) = listen().await;
    let (seen_tx, seen_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let (mut first, _) = accept(&listener).await;
        handshake(&mut first).await;
        send(
            &mut first,
            json!({"sessionResumptionUpdate": {"newHandle": "handle-1", "resumable": true}}),
        )
        .await;
        send(&mut first, tool_call("c1", "Fix the build.")).await;
        seen_rx.await.unwrap();
        drop(first);
        let (mut second, _) = accept(&listener).await;
        receive(&mut second).await;
        second
            .close(Some(CloseFrame {
                code: CloseCode::Policy,
                reason: "session not found".into(),
            }))
            .await
            .unwrap();
        let (mut third, _) = accept(&listener).await;
        let setup = handshake(&mut third).await;
        let instructions = setup["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            instructions
                .matches("You: [Called tell_teammate; the desk took the call.")
                .count(),
            1,
            "{instructions}"
        );
        closed(&mut third).await;
    });
    let mut gemini = voice(&url);
    gemini.waits.words = Duration::from_millis(100);
    let mut session = gemini.open(config()).await.unwrap();
    until(&mut session, |event| {
        matches!(event, RealtimeEvent::ToolCall { .. })
    })
    .await;
    seen_tx.send(()).unwrap();
    until(&mut session, |event| *event == RealtimeEvent::Renewed).await;
    session.close().await;
    finish(server).await;
}

/// G4 (Shield, Gemini review): the key goes only over TLS. A plain `http`
/// base opens only where tests allow it; the product, built without the
/// test support, refuses it.
#[test]
fn the_key_goes_in_the_clear_only_to_a_tests_server() {
    assert_eq!(socket_scheme("https", false), Some("wss"));
    assert_eq!(socket_scheme("http", false), None);
    assert_eq!(socket_scheme("ftp", true), None);
    assert_eq!(socket_scheme("http", true), Some("ws"));
}
