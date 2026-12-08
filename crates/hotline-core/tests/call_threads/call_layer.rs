//! A live call is a layer on the teammate's main conversation (ADR 0008,
//! amended 2026-12-07): the front reads the chat's current chapter live, and
//! work asked on the call goes into the main conversation as the person's
//! line said on the call, keeps running after a hang-up, and is said on the
//! call once while it is up.

use super::super::*;
use super::live_work::{Front, event, result};
use hotline_voice::realtime::{Command, Realtime, RealtimeConfig, RealtimeEvent, RealtimeSession};
use hotline_voice::speech::{SpeechError, SpeechId};
use hotline_voice::test_support::brief;
use std::sync::Mutex;
use tokio::sync::mpsc;

pub(super) fn front(
    provider: &'static str,
) -> (
    Arc<Front>,
    mpsc::Receiver<Command>,
    mpsc::Sender<Result<RealtimeEvent, SpeechError>>,
) {
    let (session, asked, events) = RealtimeSession::scripted(256);
    (
        Arc::new(Front {
            provider,
            session: Mutex::new(Some(session)),
            config: Mutex::new(None),
        }),
        asked,
        events,
    )
}

/// The person types `text` into the main chat and its turn finishes.
async fn typed(desk: &mut Desk, persona: &str, text: &str) {
    let tape = StreamId::Tape(persona.to_string());
    let turns = |desk: &Desk| {
        desk.log
            .load(&tape)
            .iter()
            .filter(|event| event["kind"] == "turn")
            .count()
    };
    let before = turns(desk);
    let sent = desk
        .client
        .call("session.prompt", json!({"personaId":persona,"text":text}))
        .await;
    assert_eq!(sent["ok"], true, "{sent}");
    crate::common::until("the typed turn finishes", || turns(desk) > before).await;
}

pub(super) async fn start_call(desk: &mut Desk, persona: &str, front: &Front) -> String {
    *front.config.lock().unwrap() = None;
    let call = uuid::Uuid::new_v4().to_string();
    let started = desk
        .client
        .call(
            "voice.call_start",
            json!({"callId":call,"personaId":persona,"mode":"front"}),
        )
        .await;
    assert_eq!(started["ok"], true, "{started}");
    crate::common::until("the front opens", || front.config.lock().unwrap().is_some()).await;
    call
}

/// The next standing prompt the front is given that holds `wanted`.
pub(super) async fn instructions(asked: &mut mpsc::Receiver<Command>, wanted: &str) -> String {
    tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(Command::Instructions(text)) = asked.recv().await
                && text.contains(wanted)
            {
                return text;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the front was never told {wanted:?}"))
}

/// The next line the front is given to say.
pub(super) async fn said(asked: &mut mpsc::Receiver<Command>) -> String {
    tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(Command::Say(text)) = asked.recv().await {
                return text;
            }
        }
    })
    .await
    .expect("a line is said on the call")
}

/// The main-chat section of a standing prompt.
fn main_chat(instructions: &str) -> &str {
    let start = instructions
        .find("Your main conversation with the person")
        .expect("the main chat is in the front's context");
    let rest = &instructions[start..];
    &rest[..rest.find("\n\n").unwrap_or(rest.len())]
}

/// A1: the front's context holds the current chapter of the main chat, its
/// newest 20 messages with each turn's tool titles, and nothing of the
/// chapter before; a line typed in the chat during the call reaches it.
#[tokio::test]
async fn the_front_reads_the_current_chapter_of_the_main_chat_live() {
    let (front, mut asked, _events) = front("grok");
    let mut desk = open_with_front(Some(front.clone())).await;
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    typed(&mut desk, &ada, "OLD_CHAPTER_LINE").await;
    let fresh = desk
        .client
        .call("chapter.start_fresh", json!({"personaId":ada}))
        .await;
    assert_eq!(fresh["ok"], true, "{fresh}");
    typed(&mut desk, &ada, "FIRST_IN_CHAPTER").await;
    typed(
        &mut desk,
        &ada,
        "Check the harbour notes.\nCALL read {\"path\":\"a.txt\"}\nCALL read {\"path\":\"a.txt\"}\nCALL list_chapters {}",
    )
    .await;
    for n in 0..9 {
        typed(&mut desk, &ada, &format!("Line {n}")).await;
    }
    let call = start_call(&mut desk, &ada, &front).await;
    let config = front.config.lock().unwrap().clone().unwrap();
    let chat = main_chat(&config.instructions).to_string();
    assert!(
        chat.contains("newest 20 messages of this chapter"),
        "{chat}"
    );
    assert!(
        !chat.contains("OLD_CHAPTER_LINE"),
        "the chapter before is not read: {chat}"
    );
    assert!(
        !chat.contains("Person: FIRST_IN_CHAPTER"),
        "only the newest 20: {chat}"
    );
    assert!(chat.contains("Person: Check the harbour notes."), "{chat}");
    assert!(chat.contains("(tools: "), "{chat}");
    assert!(
        chat.contains(" ×2"),
        "a tool used twice is named once, counted: {chat}"
    );
    assert!(chat.ends_with("Person: Line 8\nYou: On it."), "{chat}");
    // A line typed while the call is up reaches the front.
    let sent = desk
        .client
        .call(
            "session.prompt",
            json!({"personaId":ada,"text":"MIDCALL_TYPED"}),
        )
        .await;
    assert_eq!(sent["ok"], true);
    let refreshed = instructions(&mut asked, "Person: MIDCALL_TYPED").await;
    assert!(main_chat(&refreshed).contains("Person: MIDCALL_TYPED"));
    desk.client
        .call("voice.call_end", json!({"callId":call}))
        .await;
}

/// A front tool call, as each provider's adapter delivers it: a tool call,
/// or for GPT-Live a delegation's text naming the tool.
pub(super) fn tool(provider: &str, id: &str, name: &str, arguments: Value) -> RealtimeEvent {
    if provider == "gpt-live" {
        let mut text = arguments;
        text["tool"] = json!(name);
        RealtimeEvent::Delegated {
            call_id: id.into(),
            text: text.to_string(),
        }
    } else {
        RealtimeEvent::ToolCall {
            call_id: id.into(),
            name: name.into(),
            arguments: arguments.to_string(),
        }
    }
}

/// The work route, as each provider's adapter delivers it.
fn work(provider: &str, id: &str, arguments: Value) -> RealtimeEvent {
    tool(provider, id, "tell_teammate", arguments)
}

/// A2: work asked on a live call is the person's line in the main
/// conversation, marked as said on the call; its reply is said on the call
/// once and written to the chat once; nothing works on the call's thread.
/// What it made is the chat's newest line, and the next call's front reads
/// it as the most recent thing. Every provider, both drivers.
#[tokio::test]
async fn work_from_a_live_call_is_the_main_conversations_and_is_said_once() {
    for driver in [Driver::HotlineAgent, Driver::Acp] {
        for provider in ["grok", "openai", "gpt-live"] {
            let (front, mut asked, events) = front(provider);
            let mut desk = open_with_front(Some(front.clone())).await;
            let (ada, _) = desk.teammate("Ada", driver, false).await;
            std::fs::write(
                std::path::Path::new(&desk.workspace).join("harbour-plan.txt"),
                "Harbour beacon: use a blue lens.",
            )
            .unwrap();
            let call = start_call(&mut desk, &ada, &front).await;
            // The person's words carry the scripted model's lines, so they
            // reach it whole: the voice's reading is one fenced line.
            let words = format!(
                "Write the beacon plan down.\nCALL send_file {}\nREPLY_JSON {}",
                json!({"source":"workspace","path":"harbour-plan.txt","caption":"Harbour beacon plan"}),
                serde_json::to_string("<spoken>The harbour beacon plan is in the chat.</spoken><written>The harbour beacon plan specifies a blue lens.</written>").unwrap()
            );
            event(&events, RealtimeEvent::Heard(words.clone())).await;
            event(&events, work(provider, "work", json!({"words":words}))).await;
            let answer = result(&mut asked, "work").await;
            assert!(
                answer.contains("Work accepted in my main conversation"),
                "{provider}: {answer}"
            );
            assert_eq!(
                said(&mut asked).await,
                "The harbour beacon plan is in the chat.",
                "{provider}: only the spoken version is said"
            );
            let tape = StreamId::Tape(ada.clone());
            crate::common::until("the main conversation's turn ends", || {
                desk.log
                    .load(&tape)
                    .iter()
                    .any(|event| event["kind"] == "turn")
            })
            .await;
            // The front says it: that is the call's one line for it.
            event(
                &events,
                RealtimeEvent::Saying("The harbour beacon plan is in the chat.".into()),
            )
            .await;
            event(&events, RealtimeEvent::ResponseDone).await;
            let stream = StreamId::Call(call.clone());
            crate::common::until("the front's line is kept", || {
                desk.log
                    .load(&stream)
                    .iter()
                    .any(|line| line["text"] == "The harbour beacon plan is in the chat.")
            })
            .await;
            desk.client
                .call("voice.call_end", json!({"callId":call}))
                .await;
            // Everything the call asked of the front, to its end: one Say.
            let mut more = Vec::new();
            while let Ok(Some(command)) =
                tokio::time::timeout(Duration::from_millis(200), asked.recv()).await
            {
                more.push(command);
            }
            assert!(
                !more
                    .iter()
                    .any(|command| matches!(command, Command::Say(_))),
                "{provider}: said once: {more:?}"
            );
            let dm = desk.log.load(&tape);
            let users: Vec<_> = dm.iter().filter(|event| event["kind"] == "user").collect();
            assert_eq!(users.len(), 1, "{dm:?}");
            assert_eq!(
                users[0]["text"],
                brief(&words, &words),
                "the person's words, as a typed line is"
            );
            assert!(
                users[0]["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&format!("voice:{call}:"))),
                "said on this call: {}",
                users[0]
            );
            let written: Vec<_> = dm
                .iter()
                .filter(|event| {
                    event["kind"] == "agent"
                        && event["text"] == "The harbour beacon plan specifies a blue lens."
                })
                .collect();
            assert_eq!(written.len(), 1, "{provider}: written once: {dm:?}");
            assert!(written[0].get("from").is_none());
            assert!(
                dm.iter().any(|event| event["kind"] == "agent"
                    && event["attachments"][0]["name"] == "harbour-plan.txt"),
                "the file reaches the chat"
            );
            let lines = desk.log.load(&stream);
            assert!(
                !lines
                    .iter()
                    .any(|line| line["kind"] == "turn" || line["title"] == "Work result"),
                "nothing works on the call's thread: {lines:?}"
            );
            assert!(
                lines
                    .iter()
                    .filter(|line| line["kind"] == "agent")
                    .all(|line| line["id"].as_str().unwrap().starts_with("front-")),
                "the call keeps only what the front said"
            );
            // The next call reads what was made as the most recent thing.
            let (next, _asked, _events) = self::front(provider);
            *front.session.lock().unwrap() = next.session.lock().unwrap().take();
            let again = start_call(&mut desk, &ada, &front).await;
            let config = front.config.lock().unwrap().clone().unwrap();
            let chat = main_chat(&config.instructions);
            let last = chat.lines().last().unwrap();
            assert!(
                last.contains("harbour beacon plan") || last.contains("harbour-plan.txt"),
                "{provider}: {chat}"
            );
            assert!(chat.contains("harbour-plan.txt"), "{chat}");
            desk.client
                .call("voice.call_end", json!({"callId":again}))
                .await;
        }
    }
}

/// The regression for call:8ae473d9, where a hang-up killed two helpers:
/// the closing note parked the call's thread, and the work and its helpers
/// were that thread's. Now the work is the main conversation's: after the
/// hang-up and the closing note, its helper runs on to its end and reports
/// to the main chat. Fails on f352e9eae ("the helper finishes").
#[tokio::test]
async fn hanging_up_leaves_the_main_work_and_its_helper_running() {
    let (front, mut asked, events) = front("grok");
    let mut desk = open_with_front(Some(front.clone())).await;
    let (ada, tape_sub) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    let call = start_call(&mut desk, &ada, &front).await;
    let helper_gate = desk.root.path().join("helper-finish");
    let task = format!(
        "Count the boats.\nCALL read {{\"path\":\"boats.txt\"}}\nWAIT_FOR {}\nREPLY_JSON \"HELPER_DONE: twelve boats\"",
        helper_gate.display()
    );
    let words = format!(
        "Count the boats in the harbour.\nCALL subagent {}\nREPLY_JSON \"<spoken>Counting now.</spoken>\"",
        json!({"task":task,"title":"Boat count"})
    );
    event(&events, RealtimeEvent::Heard(words.clone())).await;
    event(&events, work("grok", "work", json!({"words":words}))).await;
    assert!(result(&mut asked, "work").await.contains("Work accepted"));
    let tape = StreamId::Tape(ada.clone());
    let calls = StreamId::Call(call.clone());
    // Where the helper runs: its link, in whichever thread started it.
    let helper = || {
        desk.log
            .load(&tape)
            .into_iter()
            .chain(desk.log.load(&calls))
            .find(|event| event["kind"] == "link" && event["title"] == "Boat count")
            .and_then(|link| link["thread"].as_str().map(str::to_string))
    };
    crate::common::until("the helper starts", || helper().is_some()).await;
    let run = StreamId::Run(helper().unwrap());
    crate::common::until("the helper is at work", || {
        desk.log
            .load(&run)
            .iter()
            .any(|event| event["kind"] == "tool")
    })
    .await;
    desk.client
        .call("voice.call_end", json!({"callId":call}))
        .await;
    desk.advance(121).await;
    // The note says the work still runs, from the room as it posts.
    let note = desk
        .event(tape_sub, |event| {
            event["kind"] == "agent"
                && event["text"].as_str().is_some_and(|text| {
                    text.starts_with("Harbour plan: agreed on the beacon repair.")
                })
        })
        .await;
    assert!(
        note["text"]
            .as_str()
            .unwrap()
            .ends_with("\n\nStill running: Count the boats in the harbour."),
        "{note}"
    );
    std::fs::write(&helper_gate, "finish").unwrap();
    crate::common::until("the helper finishes", || {
        desk.log
            .load(&run)
            .iter()
            .any(|event| event["kind"] == "agent" && event["text"] == "HELPER_DONE: twelve boats")
    })
    .await;
    // Its report reaches the main conversation, whose turn waited on it and
    // now ends in the chat.
    crate::common::until("the main conversation hears the helper", || {
        let dm = desk.log.load(&tape);
        dm.iter().any(|event| {
            event["kind"] == "tool"
                && event["status"] == "completed"
                && event["output"]
                    .to_string()
                    .contains("HELPER_DONE: twelve boats")
        }) && dm.iter().any(|event| event["kind"] == "turn")
    })
    .await;
    let dm = desk.log.load(&tape);
    assert!(
        !dm.iter()
            .any(|event| event["kind"] == "turn" && event["stopReason"] != "end_turn"),
        "nothing was cancelled: {dm:?}"
    );
    assert!(
        desk.log
            .load(&calls)
            .iter()
            .all(|event| event["kind"] != "turn"),
        "nothing ran on the call's thread"
    );
}

/// A main conversation already at work when the person asks on the call:
/// the front is told so (and asked to say it), and the line joins that work
/// or waits behind it as a typed line does, then is answered.
#[tokio::test]
async fn a_busy_main_conversation_is_said_so_and_the_line_is_taken_as_typed_input() {
    for driver in [Driver::HotlineAgent, Driver::Acp] {
        let (front, mut asked, events) = front("grok");
        let mut desk = open_with_front(Some(front.clone())).await;
        let (ada, _) = desk.teammate("Ada", driver, false).await;
        let gate = desk.root.path().join("typed-finish");
        let busy = format!(
            "Survey the harbour.\nCALL request_human {{\"reason\":\"Wait for the survey\"}}\nWAIT_FOR {}\nREPLY_JSON \"Survey done.\"",
            gate.display()
        );
        let sent = desk
            .client
            .call("session.prompt", json!({"personaId":ada,"text":busy}))
            .await;
        assert_eq!(sent["ok"], true);
        let tape = StreamId::Tape(ada.clone());
        crate::common::until("the typed work is under way", || {
            desk.log
                .load(&tape)
                .iter()
                .any(|event| event["kind"] == "human_action")
        })
        .await;
        let call = start_call(&mut desk, &ada, &front).await;
        event(&events, RealtimeEvent::Heard("Also check the lens.".into())).await;
        event(
            &events,
            work("grok", "also", json!({"words":"Also check the lens."})),
        )
        .await;
        let (output, reply) = tokio::time::timeout(PATIENCE, async {
            loop {
                if let Some(Command::ToolResult {
                    call_id,
                    output,
                    reply,
                }) = asked.recv().await
                    && call_id == "also"
                {
                    return (output, reply);
                }
            }
        })
        .await
        .unwrap();
        assert!(
            output.contains("busy with") && output.contains("Survey the harbour."),
            "{output}"
        );
        assert!(reply, "the voice says so rather than going quiet");
        let asked = brief("Also check the lens.", "Also check the lens.");
        crate::common::until("the line is in the main conversation", || {
            desk.log.load(&tape).iter().any(|event| {
                event["kind"] == "user"
                    && event["text"] == asked
                    && event["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("voice:"))
            })
        })
        .await;
        std::fs::write(&gate, "finish").unwrap();
        crate::common::until("the main conversation finishes", || {
            let dm = desk.log.load(&tape);
            let line = dm.iter().position(|event| event["text"] == asked).unwrap();
            let last_turn = dm.iter().rposition(|event| event["kind"] == "turn");
            last_turn.is_some_and(|turn| turn > line)
                && !dm[line..]
                    .iter()
                    .any(|event| event["kind"] == "user" && event["text"] != asked)
        })
        .await;
        desk.client
            .call("voice.call_end", json!({"callId":call}))
            .await;
    }
}

/// `stop` on the call stops the main conversation's turn as the person's
/// Stop does; with nothing running, it says there was nothing to stop.
#[tokio::test]
async fn stop_on_the_call_stops_the_main_turn() {
    for driver in [Driver::HotlineAgent, Driver::Acp] {
        let (front, mut asked, events) = front("grok");
        let mut desk = open_with_front(Some(front.clone())).await;
        let (ada, _) = desk.teammate("Ada", driver, false).await;
        let call = start_call(&mut desk, &ada, &front).await;
        event(&events, RealtimeEvent::Heard("Stop.".into())).await;
        event(
            &events,
            tool("grok", "idle", "stop", json!({"work":"main"})),
        )
        .await;
        assert!(
            result(&mut asked, "idle").await.contains("nothing running"),
            "nothing to stop yet"
        );
        let gate = desk.root.path().join("never");
        let words = format!(
            "Draft the harbour plan.\nCALL request_human {{\"reason\":\"Wait for the harbour plan\"}}\nWAIT_FOR {}",
            gate.display()
        );
        event(&events, RealtimeEvent::Heard(words.clone())).await;
        event(&events, work("grok", "start", json!({"words":words}))).await;
        assert!(result(&mut asked, "start").await.contains("Work accepted"));
        let tape = StreamId::Tape(ada.clone());
        crate::common::until("the main turn is at work", || {
            desk.log
                .load(&tape)
                .iter()
                .any(|event| event["kind"] == "human_action")
        })
        .await;
        event(&events, RealtimeEvent::Heard("Stop that.".into())).await;
        event(
            &events,
            tool("grok", "stop", "stop", json!({"work":"main"})),
        )
        .await;
        let stopped = result(&mut asked, "stop").await;
        assert!(
            stopped.contains("Stopped work") && stopped.contains("unfinished"),
            "{stopped}"
        );
        // The ACP fixture does not act on a cancel: its turn ends once its
        // blocked tool is let go, as the old call-thread test let it.
        std::fs::write(&gate, "finish").unwrap();
        crate::common::until("the main turn ends as the person's Stop ends it", || {
            desk.log.load(&tape).iter().any(|event| {
                event["kind"] == "turn"
                    && (matches!(driver, Driver::Acp) || event["stopReason"] == "aborted")
            })
        })
        .await;
        desk.client
            .call("voice.call_end", json!({"callId":call}))
            .await;
    }
}

/// A provider's adapter, at its smallest: it carries only the adapter
/// contract (`realtime.rs`) between the core and a wire of plain JSON
/// messages that the test plays as the provider. It knows no tool by name.
struct Adapter {
    delegates: bool,
    /// The test's end of the wire: what the adapter sent, and where to send
    /// the provider's events.
    wire: Mutex<Option<(mpsc::UnboundedSender<Value>, mpsc::UnboundedReceiver<Value>)>>,
    config: Mutex<Option<RealtimeConfig>>,
}

#[async_trait::async_trait]
impl Realtime for Adapter {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: "contract".into(),
            model_id: "voice".into(),
            voice: None,
        }
    }
    fn is_subscription(&self) -> bool {
        true
    }
    fn delegates(&self) -> bool {
        self.delegates
    }
    async fn open(&self, config: RealtimeConfig) -> Result<RealtimeSession, SpeechError> {
        let (to_test, mut from_provider) = self
            .wire
            .lock()
            .unwrap()
            .take()
            .ok_or(SpeechError::Cancelled)?;
        // Declare tools: a provider with tools gets the neutral list.
        let tools: Vec<_> = if self.delegates {
            Vec::new()
        } else {
            config.tools.iter().map(|tool| json!({"name":tool.name,"description":tool.description,"parameters":tool.parameters})).collect()
        };
        to_test
            .send(json!({"type":"session","instructions":config.instructions,"tools":tools}))
            .unwrap();
        *self.config.lock().unwrap() = Some(config);
        let (session, mut commands, events) = RealtimeSession::scripted(256);
        let out = to_test;
        tokio::spawn(async move {
            while let Some(command) = commands.recv().await {
                let message = match command {
                    Command::Instructions(text) => json!({"type":"instructions","text":text}),
                    Command::Say(text) => json!({"type":"say","text":text}),
                    Command::ToolResult {
                        call_id,
                        output,
                        reply,
                    } => json!({"type":"result","id":call_id,"output":output,"reply":reply}),
                    Command::Text(text) => json!({"type":"text","text":text}),
                    Command::Truncate { played_ms } => json!({"type":"truncate","ms":played_ms}),
                    Command::Audio(_) => continue,
                };
                if out.send(message).is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(message) = from_provider.recv().await {
                let text = |key: &str| message[key].as_str().unwrap_or_default().to_string();
                let event = match message["type"].as_str().unwrap_or_default() {
                    "speech_started" => RealtimeEvent::SpeechStarted,
                    "heard" => RealtimeEvent::Heard(text("text")),
                    "saying" => RealtimeEvent::Saying(text("text")),
                    "done" => RealtimeEvent::ResponseDone,
                    "tool_call" => RealtimeEvent::ToolCall {
                        call_id: text("id"),
                        name: text("name"),
                        arguments: message["arguments"].to_string(),
                    },
                    "delegation" => RealtimeEvent::Delegated {
                        call_id: text("id"),
                        text: text("text"),
                    },
                    _ => continue,
                };
                if events.send(Ok(event)).await.is_err() {
                    break;
                }
            }
        });
        Ok(session)
    }
}

/// The test's side of the wire: the next message the adapter sent of `kind`
/// that `wanted` picks.
async fn sent(
    wire: &mut mpsc::UnboundedReceiver<Value>,
    kind: &str,
    wanted: impl Fn(&Value) -> bool,
) -> Value {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let message = wire.recv().await.expect("the adapter is open");
            if message["type"] == kind && wanted(&message) {
                return message;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the adapter never sent {kind}"))
}

/// The adapter contract, proven once for any provider: the same scripted
/// call against an adapter that implements only the contract, with tools of
/// its own and delegating (as GPT-Live does). The context at the start holds
/// the chat's newest message and the rule that it is what the person means;
/// a line typed mid-call reaches the front; a work request is routed to the
/// main conversation; its reply is said once; and work still running at the
/// hang-up finishes in the chat. A new provider (Gemini Live is next) passes
/// this test with its translation in place of the fake wire.
#[tokio::test]
async fn any_adapter_that_keeps_the_contract_carries_the_call_layer() {
    for delegates in [false, true] {
        let (to_test, mut wire) = mpsc::unbounded_channel();
        let (provider, from_provider) = mpsc::unbounded_channel();
        let adapter = Arc::new(Adapter {
            delegates,
            wire: Mutex::new(Some((to_test, from_provider))),
            config: Mutex::new(None),
        });
        let mut desk = open_with_front(Some(adapter.clone())).await;
        let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
        typed(
            &mut desk,
            &ada,
            "Make the deck.\nREPLY_JSON \"The Sleep and Performance deck is done.\"",
        )
        .await;
        let call = uuid::Uuid::new_v4().to_string();
        let started = desk
            .client
            .call(
                "voice.call_start",
                json!({"callId":call,"personaId":ada,"mode":"front"}),
            )
            .await;
        assert_eq!(started["ok"], true, "{started}");
        // Context at the start: the newest teammate message, and what it is for.
        let session = sent(&mut wire, "session", |_| true).await;
        let instructions = session["instructions"].as_str().unwrap();
        assert!(
            instructions.contains("You: The Sleep and Performance deck is done."),
            "{instructions}"
        );
        let tools: Vec<_> = session["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        if delegates {
            // Told to delegate in its own client's words, and to read what
            // "that" means off the earlier conversation; named no tool.
            assert_eq!(tools, [] as [&str; 0]);
            assert!(instructions.contains("## Backend use"));
            assert!(
                instructions
                    .contains("Use the earlier conversation to understand what the person means")
            );
            assert!(!instructions.contains("tell_teammate"));
        } else {
            assert!(
                tools.contains(&"tell_teammate") && tools.contains(&"remain_silent"),
                "{tools:?}"
            );
            assert!(instructions.contains("without asking and without a lookup"));
            assert!(instructions.contains("redo the deck you just delivered"));
            assert!(!instructions.contains("backend"));
        }
        // A line typed in the chat mid-call reaches the front.
        let sent_typed = desk
            .client
            .call(
                "session.prompt",
                json!({"personaId":ada,"text":"MIDCALL_TYPED"}),
            )
            .await;
        assert_eq!(sent_typed["ok"], true);
        sent(&mut wire, "instructions", |message| {
            message["text"]
                .as_str()
                .unwrap()
                .contains("Person: MIDCALL_TYPED")
        })
        .await;
        let tape = StreamId::Tape(ada.clone());
        crate::common::until("the typed line is answered", || {
            desk.log
                .load(&tape)
                .iter()
                .filter(|event| event["kind"] == "turn")
                .count()
                >= 2
        })
        .await;
        // A work request, routed to the main conversation.
        let gate = desk.root.path().join("contract-finish");
        let words = format!(
            "Redo the Sleep and Performance deck.\nCALL read {{\"path\":\"deck.txt\"}}\nWAIT_FOR {}\nREPLY_JSON {}",
            gate.display(),
            serde_json::to_string("<spoken>The deck is redone.</spoken><written>REDONE: the Sleep and Performance deck.</written>").unwrap()
        );
        provider.send(json!({"type":"heard","text":words})).unwrap();
        let arguments = json!({"words":words});
        provider
            .send(if delegates {
                json!({"type":"delegation","id":"w1","text":arguments.to_string()})
            } else {
                json!({"type":"tool_call","id":"w1","name":"tell_teammate","arguments":arguments})
            })
            .unwrap();
        let answer = sent(&mut wire, "result", |message| message["id"] == "w1").await;
        assert!(
            answer["output"]
                .as_str()
                .unwrap()
                .contains("Work accepted in my main conversation"),
            "{answer}"
        );
        crate::common::until("the request is the main conversation's", || {
            desk.log.load(&tape).iter().any(|event| {
                event["kind"] == "user"
                    && event["text"] == brief(&words, &words)
                    && event["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with(&format!("voice:{call}:")))
            })
        })
        .await;
        // Its reply is said once.
        std::fs::write(&gate, "finish").unwrap();
        let say = sent(&mut wire, "say", |_| true).await;
        assert_eq!(say["text"], "The deck is redone.");
        crate::common::until("the reply is written", || {
            desk.log
                .load(&tape)
                .iter()
                .any(|event| event["text"] == "REDONE: the Sleep and Performance deck.")
        })
        .await;
        // More work, still running at the hang-up, finishes in the chat.
        let late_gate = desk.root.path().join("contract-late");
        let late = format!(
            "Then file the deck.\nCALL read {{\"path\":\"deck.txt\"}}\nWAIT_FOR {}\nREPLY_JSON \"FILED: the deck.\"",
            late_gate.display()
        );
        // The person asks again: work after a result needs new words.
        provider.send(json!({"type":"heard","text":late})).unwrap();
        let arguments = json!({"words":late});
        provider
            .send(if delegates {
                json!({"type":"delegation","id":"w2","text":arguments.to_string()})
            } else {
                json!({"type":"tool_call","id":"w2","name":"tell_teammate","arguments":arguments})
            })
            .unwrap();
        sent(&mut wire, "result", |message| message["id"] == "w2").await;
        crate::common::until("the late work is under way", || {
            desk.log
                .load(&tape)
                .iter()
                .any(|event| event["text"] == brief(&late, &late))
        })
        .await;
        desk.client
            .call("voice.call_end", json!({"callId":call}))
            .await;
        std::fs::write(&late_gate, "finish").unwrap();
        crate::common::until("the late work finishes in the chat", || {
            desk.log
                .load(&tape)
                .iter()
                .any(|event| event["kind"] == "agent" && event["text"] == "FILED: the deck.")
        })
        .await;
        // Said once, to the end of the call: no second Say for any reply.
        let mut says = vec![say];
        while let Ok(message) = wire.try_recv() {
            if message["type"] == "say" {
                says.push(message);
            }
        }
        assert_eq!(says.len(), 1, "{says:?}");
    }
}

/// GPT-Live, as its adapter puts the call on its wire: the session the call
/// is created with, then each command as the sideband events it becomes
/// (`hotline_voice`'s `realtime/live.rs`). The test plays the server, and
/// sends the model's delegations as the adapter reports them.
struct LiveWire {
    wire: Mutex<Option<(mpsc::UnboundedSender<Value>, mpsc::UnboundedReceiver<Value>)>>,
}

impl LiveWire {
    fn open() -> (
        Arc<Self>,
        mpsc::UnboundedReceiver<Value>,
        mpsc::UnboundedSender<Value>,
    ) {
        let (to_test, wire) = mpsc::unbounded_channel();
        let (provider, from_provider) = mpsc::unbounded_channel();
        (
            Arc::new(Self {
                wire: Mutex::new(Some((to_test, from_provider))),
            }),
            wire,
            provider,
        )
    }
}

#[async_trait::async_trait]
impl Realtime for LiveWire {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: "openai-codex".into(),
            model_id: "gpt-live-1-codex".into(),
            voice: None,
        }
    }
    fn is_subscription(&self) -> bool {
        true
    }
    fn delegates(&self) -> bool {
        true
    }
    async fn open(&self, config: RealtimeConfig) -> Result<RealtimeSession, SpeechError> {
        let (out, mut from_provider) = self
            .wire
            .lock()
            .unwrap()
            .take()
            .ok_or(SpeechError::Cancelled)?;
        let (mut wire, created) = hotline_voice::test_support::GptLiveWire::created(&config);
        out.send(json!({"type":"call.created","session":created}))
            .unwrap();
        let (session, mut commands, events) = RealtimeSession::scripted(256);
        tokio::spawn(async move {
            while let Some(command) = commands.recv().await {
                for event in wire.sideband(&command) {
                    if out.send(event).is_err() {
                        return;
                    }
                }
            }
        });
        tokio::spawn(async move {
            while let Some(message) = from_provider.recv().await {
                let text = |key: &str| message[key].as_str().unwrap_or_default().to_string();
                let event = match message["type"].as_str().unwrap_or_default() {
                    "heard" => RealtimeEvent::Heard(text("text")),
                    "delegation" => RealtimeEvent::Delegated {
                        call_id: text("id"),
                        text: text("text"),
                    },
                    _ => continue,
                };
                if events.send(Ok(event)).await.is_err() {
                    break;
                }
            }
        });
        Ok(session)
    }
}

/// The text GPT-Live's sideband was given on one channel, gathered from the
/// pieces it takes, until it holds `wanted`. A `session.update` never goes:
/// the session refuses its instructions once it has started.
async fn sideband_text(
    wire: &mut mpsc::UnboundedReceiver<Value>,
    kind: &str,
    channel: &str,
    wanted: &str,
) -> String {
    tokio::time::timeout(PATIENCE, async {
        let mut text = String::new();
        loop {
            let event = wire.recv().await.expect("the adapter is open");
            assert_ne!(event["type"], "session.update", "{event}");
            if event["type"] == kind && event["channel"] == channel {
                text.push_str(event["content"][0]["text"].as_str().unwrap());
                if text.contains(wanted) {
                    return text;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("GPT-Live was never given {wanted:?} on {kind} {channel}"))
}

/// The text of each initial item GPT-Live's call was created with, by role.
fn items(session: &Value) -> Vec<(String, String)> {
    session["initial_items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            (
                item["role"].as_str().unwrap().to_string(),
                item["content"][0]["text"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// GPT-Live is given the main chat when its call is created, as the
/// session's initial items, each message by who said it, as Codex gives a
/// call its history; not again in its instructions. A line typed in the chat
/// mid-call reaches it in the next context it is given, as quiet context,
/// since its session refuses new instructions (a real call on 2026-12-07
/// was refused every `session.update`); that context carries no line the
/// call said, which the model already holds.
#[tokio::test]
async fn gpt_live_is_given_the_main_chat_at_the_start_and_as_it_changes() {
    let (live, mut wire, provider) = LiveWire::open();
    let mut desk = open_with_front(Some(live)).await;
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    typed(
        &mut desk,
        &ada,
        "Make the deck.\nREPLY_JSON \"The Sleep and Performance deck is done.\"",
    )
    .await;
    let call = uuid::Uuid::new_v4().to_string();
    let started = desk
        .client
        .call(
            "voice.call_start",
            json!({"callId":call,"personaId":ada,"mode":"front"}),
        )
        .await;
    assert_eq!(started["ok"], true, "{started}");
    let created = sent(&mut wire, "call.created", |_| true).await;
    let session = &created["session"];
    let instructions = session["instructions"].as_str().unwrap();
    let given = items(session);
    assert!(
        given
            .iter()
            .any(|(role, text)| role == "user" && text.starts_with("Make the deck.")),
        "{given:?}"
    );
    assert!(
        given
            .iter()
            .any(|(role, text)| role == "assistant"
                && text == "The Sleep and Performance deck is done."),
        "{given:?}"
    );
    assert!(
        !instructions.contains("Make the deck.")
            && !instructions.contains("The Sleep and Performance deck is done."),
        "the chat is not sent twice: {instructions}"
    );
    assert!(session.get("tools").is_none());
    // The person talks and the model answers: none of it comes back to it.
    provider
        .send(json!({"type":"heard","text":"How are you today?"}))
        .unwrap();
    let sent_typed = desk
        .client
        .call(
            "session.prompt",
            json!({"personaId":ada,"text":"MIDCALL_TYPED"}),
        )
        .await;
    assert_eq!(sent_typed["ok"], true);
    let update = sideband_text(
        &mut wire,
        "session.context.append",
        "commentary",
        "Person: MIDCALL_TYPED",
    )
    .await;
    assert!(update.starts_with("Context update"), "{update}");
    for held in [
        "Call so far",
        "Already said",
        "For your own conversational replies",
        "How are you today?",
        "## Backend use",
    ] {
        assert!(!update.contains(held), "{held} is not sent again: {update}");
    }
    desk.client
        .call("voice.call_end", json!({"callId":call}))
        .await;
}

/// What GPT-Live's sideband was given back on one delegation, as speakable
/// context the model says in its own words, gathered until it holds
/// `wanted`.
async fn answered(wire: &mut mpsc::UnboundedReceiver<Value>, id: &str, wanted: &str) -> String {
    tokio::time::timeout(PATIENCE, async {
        let mut text = String::new();
        loop {
            let event = wire.recv().await.expect("the adapter is open");
            assert_ne!(event["type"], "session.update", "{event}");
            if event["type"] == "delegation.context.append" && event["delegation_item_id"] == id {
                assert_eq!(event["channel"], "speakable", "{event}");
                text.push_str(event["content"][0]["text"].as_str().unwrap());
                if text.contains(wanted) {
                    return text;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("delegation {id} was never answered with {wanted:?}"))
}

/// GPT-Live, delegating on its own wire, reaches every route Grok's tool
/// calls take when a delegation names the tool as a JSON object: a read
/// tool runs on the desk and its answer comes back to be said; `check_work`, `start_helper` and `stop` take the work routes; and
/// a delegation naming a tool it does not hold is work for the main
/// conversation, never dropped.
#[tokio::test]
async fn gpt_live_reaches_every_front_tool_by_delegating() {
    let (live, mut wire, provider) = LiveWire::open();
    let mut desk = open_with_front(Some(live)).await;
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    typed(&mut desk, &ada, "We fixed the zebracrossing scheduler bug.").await;
    let call = uuid::Uuid::new_v4().to_string();
    let started = desk
        .client
        .call(
            "voice.call_start",
            json!({"callId":call,"personaId":ada,"mode":"front"}),
        )
        .await;
    assert_eq!(started["ok"], true, "{started}");
    let created = sent(&mut wire, "call.created", |_| true).await;
    let instructions = created["session"]["instructions"].as_str().unwrap();
    // It is told to delegate in plain words and named no tool; a delegation
    // that names one as a JSON object, as it was once told to, still takes
    // that tool's route.
    for tool in ["tell_teammate", "search_thread", "web_search", "check_work"] {
        assert!(!instructions.contains(tool), "{tool}: {instructions}");
    }
    let tape = StreamId::Tape(ada.clone());
    let lines = desk.log.load(&tape).len();
    let delegate = |id: &str, text: Value| {
        provider
            .send(json!({"type":"delegation","id":id,"text":text.to_string()}))
            .unwrap();
    };

    // A read tool, run on the desk, its answer said.
    delegate(
        "r1",
        json!({"tool":"search_thread","query":"zebracrossing scheduler"}),
    );
    answered(&mut wire, "r1", "zebracrossing").await;
    assert_eq!(desk.log.load(&tape).len(), lines, "a lookup is not work");

    // A helper, then what runs, then a stop by its id.
    let gate = desk.root.path().join("live-helper");
    let boats = format!(
        "Count the boats.\nCALL list_chapters {{}}\nWAIT_FOR {}\nREPLY_JSON \"Twelve boats.\"",
        gate.display()
    );
    provider.send(json!({"type":"heard","text":boats})).unwrap();
    delegate(
        "h1",
        json!({"tool":"start_helper","title":"Boat count","words":boats}),
    );
    delegate("c1", json!({"tool":"check_work"}));
    let running = answered(&mut wire, "c1", "Boat count").await;
    let helper = running
        .split("Helper ")
        .nth(1)
        .and_then(|rest| rest.split(':').next())
        .unwrap_or_else(|| panic!("the helper is named by its id: {running}"))
        .to_string();
    provider
        .send(json!({"type":"heard","text":"Stop the boat count."}))
        .unwrap();
    delegate("s1", json!({"tool":"stop","work":helper}));
    answered(&mut wire, "s1", "Stopped work on \"Boat count\"").await;

    // A tool it does not hold: the main conversation's work, in its words.
    provider
        .send(json!({"type":"heard","text":"File the deck."}))
        .unwrap();
    delegate("u1", json!({"tool":"file_deck","words":"File the deck."}));
    crate::common::until(
        "the unknown delegation is the main conversation's work",
        || {
            desk.log.load(&tape).iter().any(|event| {
                event["kind"] == "user"
                    && event["text"].as_str().is_some_and(|text| {
                        text.starts_with("\"File the deck.\"") && text.contains("file_deck")
                    })
                    && event["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with(&format!("voice:{call}:")))
            })
        },
    )
    .await;
    std::fs::write(&gate, "finish").unwrap();
    desk.client
        .call("voice.call_end", json!({"callId":call}))
        .await;
}

/// A provider whose delegating can be switched between calls, so two calls
/// on one desk, one as Grok (tools of its own) and one as GPT-Live
/// (delegating), are opened from the same room state. It keeps every
/// config it is opened with, and each session's ends so the call stays up.
struct Either {
    delegates: std::sync::atomic::AtomicBool,
    configs: Mutex<Vec<RealtimeConfig>>,
    kept: Mutex<Vec<SessionEnds>>,
}

/// The test's ends of one scripted session: what the core asked, and where
/// the provider's events would go.
type SessionEnds = (
    mpsc::Receiver<Command>,
    mpsc::Sender<Result<RealtimeEvent, SpeechError>>,
);

#[async_trait::async_trait]
impl Realtime for Either {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: "either".into(),
            model_id: "voice".into(),
            voice: None,
        }
    }
    fn is_subscription(&self) -> bool {
        true
    }
    fn delegates(&self) -> bool {
        self.delegates.load(std::sync::atomic::Ordering::SeqCst)
    }
    async fn open(&self, config: RealtimeConfig) -> Result<RealtimeSession, SpeechError> {
        self.configs.lock().unwrap().push(config);
        let (session, commands, events) = RealtimeSession::scripted(256);
        self.kept.lock().unwrap().push((commands, events));
        Ok(session)
    }
}

/// A call is created for a model that delegates (GPT-Live) from the same
/// room state as for one with tools of its own (Grok), with the same chat
/// and the same tools, but in the shape its own client gives it: rules that
/// tell it to delegate everything but small talk to its backend, then the
/// startup context, fenced; and on its wire the chat goes as initial items,
/// every message Grok reads, and not again in the instructions. Grok's
/// instructions keep their rules and carry no part of the delegating shape.
#[tokio::test]
async fn gpt_live_starts_a_call_with_the_chat_as_items_and_its_own_clients_rules() {
    let either = Arc::new(Either {
        delegates: false.into(),
        configs: Mutex::new(Vec::new()),
        kept: Mutex::new(Vec::new()),
    });
    let mut desk = open_with_front(Some(either.clone())).await;
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    typed(
        &mut desk,
        &ada,
        "I love snoozing.\nREPLY_JSON \"Then keep the snooze if you still get up on time.\"",
    )
    .await;
    let mut opened = Vec::new();
    for delegates in [false, true] {
        either
            .delegates
            .store(delegates, std::sync::atomic::Ordering::SeqCst);
        let call = uuid::Uuid::new_v4().to_string();
        let started = desk
            .client
            .call(
                "voice.call_start",
                json!({"callId":call,"personaId":ada,"mode":"front"}),
            )
            .await;
        assert_eq!(started["ok"], true, "{started}");
        let count = opened.len() + 1;
        crate::common::until("the front opens", || {
            either.configs.lock().unwrap().len() >= count
        })
        .await;
        opened.push(either.configs.lock().unwrap()[count - 1].clone());
        desk.client
            .call("voice.call_end", json!({"callId":call}))
            .await;
    }
    let grok = &opened[0].instructions;
    let live = &opened[1].instructions;
    // Grok: its own rules and the whole context as prose, as before.
    assert!(grok.contains("without asking and without a lookup"));
    assert!(grok.contains("Already said") && grok.contains("For your own conversational replies"));
    for shape in ["backend", "<startup_context>", "## Identity"] {
        assert!(!grok.contains(shape), "{shape}: {grok}");
    }
    // GPT-Live: Codex's order, the rules and then the startup context.
    assert!(live.starts_with("## Identity and role"), "{live}");
    let rules = live.find("## Backend use").expect("told how to delegate");
    let context = live.find("<startup_context>").expect("the startup context");
    assert!(
        rules < context && live.ends_with("</startup_context>"),
        "{live}"
    );
    assert!(!live.contains("without asking and without a lookup"));
    assert!(
        !live.contains("Already said") && !live.contains("For your own conversational replies")
    );
    // The same chat at the desk; on GPT-Live's wire, every message of it an
    // item, and no line of it in the instructions.
    assert_eq!(main_chat(grok), main_chat(live));
    let (_, created) = hotline_voice::test_support::GptLiveWire::created(&opened[1]);
    let sent_instructions = created["instructions"].as_str().unwrap();
    let given = items(&created);
    let messages: Vec<&str> = main_chat(grok).lines().skip(1).collect();
    assert_eq!(messages.len(), 2, "{messages:?}");
    for message in &messages {
        let (who, words) = message.split_once(": ").unwrap();
        let role = if who == "You" { "assistant" } else { "user" };
        assert!(
            given
                .iter()
                .any(|(given_role, text)| given_role == role && text == words),
            "{message} is an item: {given:?}"
        );
        assert!(!sent_instructions.contains(words), "{words} sent twice");
    }
    assert!(sent_instructions.contains("Running now for you"));
    assert!(sent_instructions.ends_with("</startup_context>"));
    eprintln!(
        "instructions at call creation: grok {} bytes; gpt-live {} bytes and {} initial items",
        grok.len(),
        sent_instructions.len(),
        given.len()
    );
    assert_eq!(opened[0].tools, opened[1].tools);
}

/// A delegation in plain words, as GPT-Live is now told to make one, is
/// routed on the desk: a request or a question about the chat is the main
/// conversation's, in the person's words with the model's reading; a stop on
/// the person's stop words stops the running turn; a question about what
/// runs, while something runs, is answered on the call from the desk. What a
/// delegation found goes back on that delegation, to be said.
#[tokio::test]
async fn gpt_live_routes_a_delegation_in_plain_words() {
    let (live, mut wire, provider) = LiveWire::open();
    let mut desk = open_with_front(Some(live)).await;
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    typed(&mut desk, &ada, "I love snoozing.").await;
    let call = uuid::Uuid::new_v4().to_string();
    let started = desk
        .client
        .call(
            "voice.call_start",
            json!({"callId":call,"personaId":ada,"mode":"front"}),
        )
        .await;
    assert_eq!(started["ok"], true, "{started}");
    sent(&mut wire, "call.created", |_| true).await;
    let tape = StreamId::Tape(ada.clone());
    let voice_line = |desk: &Desk, wanted: &str| {
        desk.log.load(&tape).iter().any(|event| {
            event["kind"] == "user"
                && event["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(wanted))
                && event["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&format!("voice:{call}:")))
        })
    };

    // A request that keeps running: the main conversation's work.
    let gate = desk.root.path().join("plain-words");
    let words = format!(
        "See what we discussed about it in the chat.\nCALL request_human {{\"reason\":\"Wait for the recap\"}}\nWAIT_FOR {}\nThanks.",
        gate.display()
    );
    provider.send(json!({"type":"heard","text":words})).unwrap();
    provider
        .send(json!({"type":"delegation","id":"p1","text":"Recap what we discussed about snoozing in the chat."}))
        .unwrap();
    crate::common::until("the plain words are the main conversation's work", || {
        voice_line(&desk, "Recap what we discussed about snoozing")
            && voice_line(&desk, "See what we discussed about it in the chat.")
    })
    .await;
    crate::common::until("the main turn is at work", || {
        desk.log
            .load(&tape)
            .iter()
            .any(|event| event["kind"] == "human_action")
    })
    .await;

    // What runs, asked while it runs: answered from the desk, on the call.
    provider
        .send(json!({"type":"heard","text":"What are you working on?"}))
        .unwrap();
    provider
        .send(json!({"type":"delegation","id":"c1","text":"Tell the person what you are working on right now."}))
        .unwrap();
    answered(&mut wire, "c1", "Main conversation: working on").await;

    // A stop, on the person's stop words: the running turn stops.
    provider
        .send(json!({"type":"heard","text":"Never mind, stop that."}))
        .unwrap();
    provider
        .send(json!({"type":"delegation","id":"s1","text":"Stop the current work."}))
        .unwrap();
    answered(&mut wire, "s1", "Stopped work on").await;
    std::fs::write(&gate, "finish").unwrap();
    desk.client
        .call("voice.call_end", json!({"callId":call}))
        .await;
}

/// GPT-Live starts its reply before the caller's turn closes: on the
/// 2026-12-08 call "Sure." came 200 ms before it, and the call's record had
/// " Sure." above the caller's question and the whole reply again below
/// it, under the same id. A reply begun while the caller was speaking is
/// kept once, after the line it answers; one the caller cut into is still
/// kept before what they said.
#[tokio::test]
async fn a_reply_begun_before_the_caller_finished_is_kept_once_after_their_line() {
    let (front, _asked, events) = front("gpt-live");
    let mut desk = open_with_front(Some(front.clone())).await;
    let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
    let call = start_call(&mut desk, &ada, &front).await;
    let stream = StreamId::Call(call.clone());
    let lines = |desk: &Desk| -> Vec<(String, String)> {
        desk.log
            .load(&stream)
            .iter()
            .filter(|line| line["kind"] == "user" || line["kind"] == "agent")
            .map(|line| {
                (
                    line["kind"].as_str().unwrap().to_string(),
                    line["text"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    };
    event(&events, RealtimeEvent::SpeechStarted).await;
    event(&events, RealtimeEvent::Saying(" Sure.".into())).await;
    event(
        &events,
        RealtimeEvent::Heard("What did the studies say".into()),
    )
    .await;
    event(&events, RealtimeEvent::Saying(" Three showed harm.".into())).await;
    event(&events, RealtimeEvent::ResponseDone).await;
    crate::common::until("the reply is kept", || {
        lines(&desk)
            .iter()
            .any(|(_, text)| text == " Sure. Three showed harm.")
    })
    .await;
    assert_eq!(
        lines(&desk),
        [
            ("user".to_string(), "What did the studies say".to_string()),
            ("agent".to_string(), " Sure. Three showed harm.".to_string()),
        ]
    );

    // A reply under way when the caller starts: what it said by then is
    // kept before their line.
    event(&events, RealtimeEvent::Saying(" The deck has".into())).await;
    event(&events, RealtimeEvent::SpeechStarted).await;
    event(&events, RealtimeEvent::Heard("Wait, which deck?".into())).await;
    crate::common::until("the caller's line is kept", || {
        lines(&desk)
            .iter()
            .any(|(_, text)| text == "Wait, which deck?")
    })
    .await;
    let kept = lines(&desk);
    assert_eq!(kept[2].0, "agent", "{kept:?}");
    assert!(kept[2].1.contains("The deck has"), "{kept:?}");
    assert_eq!(kept[3].1, "Wait, which deck?", "{kept:?}");
    desk.client
        .call("voice.call_end", json!({"callId":call}))
        .await;
}

/// While work runs, GPT-Live is told that it started and nothing of its
/// steps: on the 2026-12-08 call every tool the teammate ran changed its
/// context (44 updates in two and a half minutes, each with the last step
/// and the turn's tools so far), and the model narrated them ("Building the
/// updated deck now." a second after the step `shell node
/// build-update.cjs`).
#[tokio::test]
async fn gpt_live_is_told_work_started_and_none_of_its_steps() {
    let (live, mut wire, _provider) = LiveWire::open();
    let mut desk = open_with_front(Some(live)).await;
    let (ada, _) = desk.teammate("Ada", Driver::Acp, false).await;
    typed(&mut desk, &ada, "I love snoozing.").await;
    let call = uuid::Uuid::new_v4().to_string();
    let started = desk
        .client
        .call(
            "voice.call_start",
            json!({"callId":call,"personaId":ada,"mode":"front"}),
        )
        .await;
    assert_eq!(started["ok"], true, "{started}");
    sent(&mut wire, "call.created", |_| true).await;
    let gate = desk.root.path().join("steps");
    let step = |title: &str| json!({"title": title, "kind": "execute", "output": "done"});
    let text = format!(
        "Rebuild the deck.\nSTEP {}\nSTEP {}\nWAIT_FOR {}\nREPLY_JSON \"Rebuilt.\"",
        step("STEP_ONE"),
        step("STEP_TWO"),
        gate.display()
    );
    let prompted = desk
        .client
        .call("session.prompt", json!({"personaId":ada,"text":text}))
        .await;
    assert_eq!(prompted["ok"], true, "{prompted}");
    // The typed line and the work it started reach the model; then nothing
    // while the steps run.
    let mut updates = Vec::new();
    tokio::time::timeout(PATIENCE, async {
        while !updates
            .iter()
            .any(|update: &String| update.contains("working on"))
        {
            let event = wire.recv().await.expect("the adapter is open");
            if event["channel"] == "commentary" {
                updates.push(event["content"][0]["text"].as_str().unwrap().to_string());
            }
        }
    })
    .await
    .expect("told the work started");
    let tape = StreamId::Tape(ada.clone());
    crate::common::until("the steps ran", || {
        desk.log
            .load(&tape)
            .iter()
            .filter(|event| event["kind"] == "tool")
            .count()
            >= 2
    })
    .await;
    // The context is read again twice a second.
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    while let Ok(event) = wire.try_recv() {
        if event["channel"] == "commentary" {
            updates.push(event["content"][0]["text"].as_str().unwrap().to_string());
        }
    }
    // Pieces of one update are its text cut at 500 bytes.
    let told = updates.concat();
    for step in ["last:", "(tools:", "[no words]"] {
        assert!(!told.contains(step), "{step} is not told: {told}");
    }
    // Each step's title is in the typed line, once, and nowhere else.
    for title in ["STEP_ONE", "STEP_TWO"] {
        assert_eq!(told.matches(title).count(), 1, "{title}: {told}");
    }
    eprintln!(
        "quiet context while the steps ran: {} pieces, {} bytes",
        updates.len(),
        told.len()
    );
    std::fs::write(&gate, "finish").unwrap();
    desk.client
        .call("voice.call_end", json!({"callId":call}))
        .await;
}
