//! The adapter contract a live call's front rests on, one row per adapter:
//! every front tool call the provider's wire carries reaches the call as
//! the same tool and arguments, and every command the call gives becomes a
//! wire event that carries it. A new provider is one more row in
//! [`ADAPTERS`].

use super::*;
use crate::realtime::live::{Heard, Standing, sideband_events};
use futures_util::future::BoxFuture;

/// A front tool call as the call routes it: the tool's name and arguments.
type Invoked = (String, Value);

/// What an adapter made of a call: the events it emitted for the tool calls
/// its provider's wire carried, and the wire events each command became.
type Carried = (Vec<RealtimeEvent>, Vec<Vec<Value>>);

/// One adapter, run on the tool calls and commands it is given.
struct Row {
    name: &'static str,
    run: fn(Vec<Invoked>, Vec<Command>) -> BoxFuture<'static, Carried>,
}

const ADAPTERS: [Row; 3] = [
    Row {
        name: "grok",
        run: |calls, commands| Box::pin(socket_row(voice, 16_000, calls, commands)),
    },
    Row {
        name: "openai",
        run: |calls, commands| Box::pin(socket_row(openai, 24_000, calls, commands)),
    },
    Row {
        name: "gpt-live",
        run: |calls, commands| Box::pin(async move { live_row(&calls, &commands) }),
    },
];

/// Every tool a teammate's front holds of its own, by name.
fn held() -> Vec<String> {
    crate::front::tools(crate::front::Speaks::AsTeammate)
        .into_iter()
        .map(|tool| tool.name)
        .collect()
}

/// Every hand-off tool the front has, with arguments as a model sends them.
fn front_calls() -> Vec<Invoked> {
    use crate::front::{CHECK_WORK, START_HELPER, STOP, TELL_TEAMMATE};
    vec![
        (TELL_TEAMMATE.into(), json!({"words":"Fix the build."})),
        (
            START_HELPER.into(),
            json!({"title":"Boat count","words":"Count the boats."}),
        ),
        (STOP.into(), json!({"work":"a1b2c3d4"})),
        (STOP.into(), json!({"work":"all"})),
        (CHECK_WORK.into(), json!({})),
    ]
}

/// Every command a call gives a front, each with a payload of its own.
fn commands() -> Vec<Command> {
    vec![
        Command::Instructions("CONTRACT_INSTRUCTIONS".into()),
        Command::Say("CONTRACT_SAY".into()),
        Command::Text("CONTRACT_TEXT".into()),
        Command::ToolResult {
            call_id: "c0".into(),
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
        let (events, wire) = (row.run)(calls.clone(), commands()).await;
        let routed: Vec<_> = events.iter().map(invoked).collect();
        let expected: Vec<_> = calls
            .iter()
            .enumerate()
            .map(|(at, call)| (format!("c{at}"), call.clone()))
            .collect();
        assert_eq!(routed, expected, "{}: the same tools, in order", row.name);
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
        handshake(&mut socket).await;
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
                events.push(event);
            }
            wire.push(events);
        }
        closed(&mut socket).await;
        wire
    });
    let mut config = config();
    config.input_rate = rate;
    let mut session = adapter(&url).open(config).await.unwrap();
    let mut events = Vec::new();
    for _ in &calls {
        events.push(next(&mut session).await);
    }
    for (at, command) in commands.into_iter().enumerate() {
        give(&session.input, command).await;
        session
            .input
            .instructions(&format!("CONTRACT_MARK {at}"))
            .await
            .unwrap();
    }
    session.close().await;
    let wire = timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    (events, wire)
}

/// GPT-Live: a delegation names its tool in its text, as the front's
/// delegation rules ask, and each command goes on the sideband.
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
    let mut standing = Standing::new("");
    let wire = commands
        .iter()
        .map(|command| sideband_events(&mut standing, command))
        .collect();
    (events, wire)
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
