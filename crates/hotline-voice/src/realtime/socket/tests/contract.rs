//! The adapter contract a live call's front rests on, one row per adapter:
//! every front tool the provider's wire can call, work and read tools alike,
//! reaches the call as the same tool and arguments; the standing context is
//! on the wire when the session starts and again when it changes, never in a
//! form the provider refuses; a tool's answered result asks the model to
//! speak, as does a line to say, once; and every command becomes a wire
//! event that carries it. A new provider is one more row in [`ADAPTERS`].

use super::*;
use crate::realtime::live::{Heard, Standing, session_settings, sideband_events};
use futures_util::future::BoxFuture;

/// A front tool call as the call routes it: the tool's name and arguments.
type Invoked = (String, Value);

/// What an adapter made of a call: the events it emitted for the tool calls
/// its provider's wire carried, the standing context it opened the session
/// with, and the wire events each command became.
struct Carried {
    events: Vec<RealtimeEvent>,
    start: Value,
    wire: Vec<Vec<Value>>,
}

/// One adapter, run on the tool calls and commands it is given.
struct Row {
    name: &'static str,
    run: fn(Vec<Invoked>, Vec<Command>) -> BoxFuture<'static, Carried>,
    /// Where the session's opening context is in what opens it.
    start: fn(&Value) -> &Value,
    /// A wire event that asks the model to speak.
    speaks: fn(&Value) -> bool,
    /// Wire events the provider refuses once the session runs.
    refused: &'static [&'static str],
}

const ADAPTERS: [Row; 4] = [
    Row {
        name: "grok",
        run: |calls, commands| Box::pin(socket_row(voice, 16_000, calls, commands)),
        start: |session| &session["instructions"],
        speaks: |event| event["type"] == "response.create",
        refused: &[],
    },
    Row {
        name: "openai",
        run: |calls, commands| Box::pin(socket_row(openai, 24_000, calls, commands)),
        start: |session| &session["instructions"],
        speaks: |event| event["type"] == "response.create",
        refused: &[],
    },
    Row {
        name: "gpt-live",
        run: |calls, commands| Box::pin(async move { live_row(&calls, &commands) }),
        start: |session| &session["instructions"],
        speaks: |event| event["channel"] == "speakable",
        // "Instructions cannot be updated after initialization."
        refused: &["session.update"],
    },
    Row {
        name: "gemini",
        run: |calls, commands| Box::pin(gemini_row(calls, commands)),
        start: |setup| &setup["systemInstruction"]["parts"][0]["text"],
        speaks: gemini_speaks,
        refused: &[],
    },
];

/// What opens every row's session, as its standing context.
const START: &str = "CONTRACT_START";

/// The desk-side tools a teammate's front holds beside its own: the reads,
/// the person's name and the lead's `send` (`FRONT_TOOLS` in the core).
const DESK_TOOLS: [&str; 8] = [
    "search_thread",
    "read_thread",
    "list_chapters",
    "list_schedules",
    "web_search",
    "list_teammates",
    "set_person_name",
    "send",
];

/// Every tool a teammate's front holds, by name.
fn held() -> Vec<String> {
    crate::front::tools(crate::front::Speaks::AsTeammate)
        .into_iter()
        .map(|tool| tool.name)
        .chain(DESK_TOOLS.map(String::from))
        .collect()
}

/// Every tool the front holds, with arguments as a model sends them.
fn front_calls() -> Vec<Invoked> {
    use crate::front::{CHECK_WORK, REMAIN_SILENT, START_HELPER, STOP, TELL_TEAMMATE};
    let calls: Vec<Invoked> = vec![
        (TELL_TEAMMATE.into(), json!({"words":"Fix the build."})),
        (
            START_HELPER.into(),
            json!({"title":"Boat count","words":"Count the boats."}),
        ),
        (STOP.into(), json!({"work":"a1b2c3d4"})),
        (STOP.into(), json!({"work":"all"})),
        (CHECK_WORK.into(), json!({})),
        (REMAIN_SILENT.into(), json!({})),
        (
            "search_thread".into(),
            json!({"query":"the deck","limit":5}),
        ),
        ("read_thread".into(), json!({"thread":"call:1","limit":30})),
        ("list_chapters".into(), json!({})),
        ("list_schedules".into(), json!({})),
        ("web_search".into(), json!({"query":"harbour tides"})),
        ("list_teammates".into(), json!({})),
        ("set_person_name".into(), json!({"name":"George"})),
        (
            "send".into(),
            json!({"to":"Ada","title":"Deck","message":"Redo it.","wants":"work"}),
        ),
    ];
    let named: Vec<&str> = calls.iter().map(|(name, _)| name.as_str()).collect();
    for tool in held() {
        assert!(named.contains(&tool.as_str()), "{tool} is called here");
    }
    calls
}

/// Every command a call gives a front, each with a payload of its own.
fn commands() -> Vec<Command> {
    vec![
        Command::Instructions("CONTRACT_INSTRUCTIONS".into()),
        Command::Say("CONTRACT_SAY".into()),
        Command::Text("CONTRACT_TEXT".into()),
        Command::ToolResult {
            call_id: "c6".into(),
            output: "CONTRACT_RESULT".into(),
            reply: true,
        },
    ]
}

/// What a command carries that its wire event must too.
fn payload(command: &Command) -> Vec<&str> {
    match command {
        Command::Instructions(text) | Command::Say(text) | Command::Text(text) => vec![text],
        Command::ToolResult {
            call_id, output, ..
        } => vec![call_id, output],
        Command::Audio(_) | Command::Truncate { .. } => Vec::new(),
    }
}

/// A tool call as the call routes it, whichever way the adapter carried it:
/// a GPT-Live delegation names its tool in its text.
fn invoked(event: &RealtimeEvent) -> (String, Invoked) {
    match event {
        RealtimeEvent::ToolCall {
            call_id,
            name,
            arguments,
        } => (
            call_id.clone(),
            (name.clone(), serde_json::from_str(arguments).unwrap()),
        ),
        RealtimeEvent::Delegated { call_id, text } => {
            let (name, arguments) = crate::front::delegated(text, &held());
            (
                call_id.clone(),
                (name, serde_json::from_str(&arguments).unwrap()),
            )
        }
        other => panic!("not a tool call: {other:?}"),
    }
}

#[tokio::test]
async fn every_adapter_carries_the_front_tools_and_the_calls_commands_alike() {
    let calls = front_calls();
    for row in &ADAPTERS {
        let Carried {
            events,
            start,
            wire,
        } = (row.run)(calls.clone(), commands()).await;
        // Every tool the front holds is reachable, as itself.
        let routed: Vec<_> = events.iter().map(invoked).collect();
        let expected: Vec<_> = calls
            .iter()
            .enumerate()
            .map(|(at, call)| (format!("c{at}"), call.clone()))
            .collect();
        assert_eq!(routed, expected, "{}: the same tools, in order", row.name);
        // The standing context opens the session.
        assert_eq!(
            (row.start)(&start),
            START,
            "{}: the context at the start",
            row.name
        );
        for (command, events) in commands().iter().zip(&wire) {
            assert!(
                !events.is_empty(),
                "{}: {command:?} reaches the wire",
                row.name
            );
            let sent = Value::Array(events.clone()).to_string();
            for piece in payload(command) {
                assert!(
                    sent.contains(piece),
                    "{}: {command:?} carries {piece:?}: {sent}",
                    row.name
                );
            }
            for event in events {
                let kind = event["type"].as_str().unwrap_or_default();
                assert!(
                    !row.refused.contains(&kind),
                    "{}: {command:?} sent {kind}, which the provider refuses",
                    row.name
                );
            }
            let speaks = events.iter().filter(|event| (row.speaks)(event)).count();
            match command {
                // A new context changes what the model knows, and says nothing.
                Command::Instructions(_) => assert_eq!(speaks, 0, "{}: {sent}", row.name),
                // A line to say, and a result to speak, are spoken once.
                Command::Say(_) | Command::ToolResult { reply: true, .. } => {
                    assert_eq!(
                        speaks, 1,
                        "{}: {command:?} is spoken once: {sent}",
                        row.name
                    );
                }
                _ => {}
            }
        }
    }
}

/// A socket provider: its fixture sends each tool call as the provider
/// does, and keeps what each command sent, up to a marker after it.
async fn socket_row(
    adapter: fn(&str) -> RealtimeSocket,
    rate: u32,
    calls: Vec<Invoked>,
    commands: Vec<Command>,
) -> Carried {
    let (listener, url) = listen().await;
    let given = commands.len();
    let sent = calls.clone();
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        let start = handshake(&mut socket).await;
        for (at, (name, arguments)) in sent.iter().enumerate() {
            send(
                &mut socket,
                json!({"type":"response.function_call_arguments.done",
                    "call_id":format!("c{at}"), "name":name, "arguments":arguments.to_string()}),
            )
            .await;
        }
        let mut wire = Vec::new();
        for at in 0..given {
            let mark = format!("CONTRACT_MARK {at}");
            let mut events = Vec::new();
            loop {
                let event = receive(&mut socket).await;
                if event["session"]["instructions"] == mark {
                    break;
                }
                if event["type"] == "response.create" {
                    // The reply asked for ends before the next command, so
                    // that one's reply is asked for at once, not queued.
                    send(&mut socket, json!({"type":"response.created"})).await;
                    send(
                        &mut socket,
                        json!({"type":"response.done", "response":{"status":"completed"}}),
                    )
                    .await;
                }
                events.push(event);
            }
            wire.push(events);
        }
        closed(&mut socket).await;
        (start, wire)
    });
    let mut config = config();
    config.instructions = START.into();
    config.input_rate = rate;
    let mut session = adapter(&url).open(config).await.unwrap();
    let mut events = Vec::new();
    for _ in &calls {
        events.push(next(&mut session).await);
    }
    for (at, command) in commands.into_iter().enumerate() {
        let spoken = matches!(
            command,
            Command::Say(_) | Command::ToolResult { reply: true, .. }
        );
        give(&session.input, command).await;
        while spoken && next(&mut session).await != RealtimeEvent::ResponseDone {}
        session
            .input
            .instructions(&format!("CONTRACT_MARK {at}"))
            .await
            .unwrap();
    }
    session.close().await;
    let (start, wire) = timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    Carried {
        events,
        start,
        wire,
    }
}

/// GPT-Live: the call is created with the standing context; a delegation
/// names its tool in its text as a JSON object (still taken, though the
/// model is now told to delegate in plain words); and
/// each command goes on the sideband.
fn live_row(calls: &[Invoked], commands: &[Command]) -> Carried {
    let mut heard = Heard::default();
    let events = calls
        .iter()
        .enumerate()
        .flat_map(|(at, (name, arguments))| {
            let mut text = arguments.clone();
            text["tool"] = json!(name);
            heard
                .event(&json!({"type":"delegation.created", "item":{
                    "id":format!("c{at}"), "target":"client",
                    "content":[{"type":"input_text","text":text.to_string()}],
                }}))
                .unwrap()
        })
        .collect();
    let mut standing = Standing::new(START);
    let wire = commands
        .iter()
        .map(|command| sideband_events(&mut standing, command))
        .collect();
    Carried {
        events,
        start: session_settings(START, &[], "cove"),
        wire,
    }
}

/// A Gemini Live message that asks the model to speak: a user turn, or a
/// result scheduled for when the model is idle.
fn gemini_speaks(message: &Value) -> bool {
    message.get("clientContent").is_some()
        || message["toolResponse"]["functionResponses"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|response| response["scheduling"] == "WHEN_IDLE")
}

/// Gemini Live: its fixture says the caller's words, then makes each tool
/// call as the model does, and keeps what each command sent, up to a
/// marker after it, answering each ask to speak with a short reply.
async fn gemini_row(calls: Vec<Invoked>, commands: Vec<Command>) -> Carried {
    let (listener, url) = listen().await;
    let given = commands.len();
    let sent = calls.clone();
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept(&listener).await;
        let start = receive(&mut socket).await["setup"].clone();
        send(&mut socket, json!({"setupComplete": {}})).await;
        send(
            &mut socket,
            json!({"serverContent": {"inputTranscription": {"text": "CONTRACT_HEARD"}}}),
        )
        .await;
        for (at, (name, arguments)) in sent.iter().enumerate() {
            send(
                &mut socket,
                json!({"toolCall": {"functionCalls": [
                    {"id": format!("c{at}"), "name": name, "args": arguments},
                ]}}),
            )
            .await;
        }
        send(
            &mut socket,
            json!({"serverContent": {"turnComplete": true}}),
        )
        .await;
        let mut wire = Vec::new();
        for at in 0..given {
            let mark = format!("CONTRACT_MARK {at}");
            let mut events = Vec::new();
            loop {
                let event = receive(&mut socket).await;
                if event["contextUpdate"]["systemInstruction"]["parts"][0]["text"] == mark {
                    break;
                }
                if gemini_speaks(&event) {
                    send(
                        &mut socket,
                        json!({"serverContent": {"outputTranscription": {"text": "Done."}}}),
                    )
                    .await;
                    send(
                        &mut socket,
                        json!({"serverContent": {"turnComplete": true}}),
                    )
                    .await;
                }
                events.push(event);
            }
            wire.push(events);
        }
        closed(&mut socket).await;
        (start, wire)
    });
    let mut config = config();
    config.instructions = START.into();
    let mut session = crate::realtime::GeminiLive::new(Endpoint {
        provider_id: "google".into(),
        base_url: url,
        key: Some("test-key".into()),
    })
    .open(config)
    .await
    .unwrap();
    // The calls follow the caller's words they answer.
    let mut events = Vec::new();
    while events.len() < calls.len() {
        match next(&mut session).await {
            event @ RealtimeEvent::ToolCall { .. } => events.push(event),
            RealtimeEvent::Heard(words) => {
                assert_eq!((words, events.len()), ("CONTRACT_HEARD".into(), 0));
            }
            _ => {}
        }
    }
    for (at, command) in commands.into_iter().enumerate() {
        // A text turn is answered too, and the next marker waits for that reply.
        let spoken = matches!(
            command,
            Command::Say(_) | Command::Text(_) | Command::ToolResult { reply: true, .. }
        );
        give(&session.input, command).await;
        while spoken && next(&mut session).await != RealtimeEvent::ResponseDone {}
        session
            .input
            .instructions(&format!("CONTRACT_MARK {at}"))
            .await
            .unwrap();
    }
    session.close().await;
    let (start, wire) = timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    Carried {
        events,
        start,
        wire,
    }
}

/// Gives a command through the session's own input.
async fn give(input: &crate::realtime::RealtimeInput, command: Command) {
    match command {
        Command::Instructions(text) => input.instructions(&text).await,
        Command::Say(line) => input.say(&line).await,
        Command::Text(text) => input.text(&text).await,
        Command::ToolResult {
            call_id,
            output,
            reply,
        } => input.tool_result(&call_id, &output, reply).await,
        Command::Audio(pcm) => input.push_audio(pcm).await,
        Command::Truncate { played_ms } => input.truncate(played_ms).await,
    }
    .unwrap();
}
