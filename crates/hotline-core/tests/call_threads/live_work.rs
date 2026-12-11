use super::super::*;
use hotline_voice::realtime::{Command, Realtime, RealtimeConfig, RealtimeEvent, RealtimeSession};
use hotline_voice::speech::{SpeechError, SpeechId};
use std::sync::Mutex;
use tokio::sync::mpsc;

pub(super) struct Front {
    pub(super) provider: &'static str,
    pub(super) session: Mutex<Option<RealtimeSession>>,
    pub(super) config: Mutex<Option<RealtimeConfig>>,
}
#[async_trait::async_trait]
impl Realtime for Front {
    fn id(&self) -> SpeechId {
        SpeechId {
            provider_id: self.provider.into(),
            model_id: "voice".into(),
            voice: None,
        }
    }
    fn is_subscription(&self) -> bool {
        true
    }
    fn delegates(&self) -> bool {
        self.provider == "gpt-live"
    }
    async fn open(&self, config: RealtimeConfig) -> Result<RealtimeSession, SpeechError> {
        *self.config.lock().unwrap() = Some(config);
        self.session
            .lock()
            .unwrap()
            .take()
            .ok_or(SpeechError::Cancelled)
    }
}
pub(super) async fn result(asked: &mut mpsc::Receiver<Command>, id: &str) -> String {
    tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(Command::ToolResult {
                call_id, output, ..
            }) = asked.recv().await
                && call_id == id
            {
                return output;
            }
        }
    })
    .await
    .expect("work tool answers")
}
pub(super) async fn event(
    events: &mpsc::Sender<Result<RealtimeEvent, SpeechError>>,
    event: RealtimeEvent,
) {
    events.send(Ok(event)).await.unwrap();
}

// Live work used to run on a clone of the teammate on the call's own thread;
// the two tests that pinned that (its own driver and file post; a correction
// and a stop on that clone while home kept running) are replaced by
// `call_layer.rs`, where work goes to the main conversation (ADR 0008,
// amended 2026-12-07).

/// A provider can answer at the pause, and its tool can beat transcription.
/// Neither permits the front to fill in the caller's unfinished sentence.
#[tokio::test]
async fn paused_dictation_waits_for_the_callers_complete_phrase() {
    for provider in ["grok", "openai"] {
        let (session, mut asked, events) = RealtimeSession::scripted(64);
        let front = Arc::new(Front {
            provider,
            session: Mutex::new(Some(session)),
            config: Mutex::new(None),
        });
        let mut desk = open_with_front(Some(front.clone())).await;
        let (ada, _) = desk.teammate("Ada", Driver::HotlineAgent, false).await;
        let call = uuid::Uuid::new_v4().to_string();
        let started = desk
            .client
            .call(
                "voice.call_start",
                json!({"callId":call,"personaId":ada,"mode":"front"}),
            )
            .await;
        assert_eq!(started["ok"], true, "{started}");
        crate::common::until("front opens", || front.config.lock().unwrap().is_some()).await;
        let requests_before = desk.requests.lock().unwrap().len();
        let first = "Draft a message to the harbour master saying that";
        let last = "the fog horn should be tested on Friday morning, before the boats go out.";
        let invented =
            "Draft a message to the harbour master saying that: the harbour note is ready.";
        event(&events, RealtimeEvent::SpeechStarted).await;
        event(
            &events,
            RealtimeEvent::ToolCall {
                call_id: "premature".into(),
                name: "tell_teammate".into(),
                arguments: json!({"words":invented}).to_string(),
            },
        )
        .await;
        event(&events, RealtimeEvent::Heard(first.into())).await;
        for id in ["premature", "retry"] {
            let (output, reply) = tokio::time::timeout(PATIENCE, async {
                loop {
                    if let Some(Command::ToolResult {
                        call_id,
                        output,
                        reply,
                    }) = asked.recv().await
                        && call_id == id
                    {
                        break (output, reply);
                    }
                }
            })
            .await
            .expect("unfinished dictation answers silently");
            assert!(
                output.contains("dictation is unfinished"),
                "{provider}: {output}"
            );
            assert!(!reply, "waiting must not request more speech");
            assert_eq!(
                desk.requests.lock().unwrap().len(),
                requests_before,
                "no work model runs on a guessed completion"
            );
            if id == "premature" {
                desk.advance(4).await;
                event(
                    &events,
                    RealtimeEvent::ToolCall {
                        call_id: "retry".into(),
                        name: "tell_teammate".into(),
                        arguments: json!({"words":invented}).to_string(),
                    },
                )
                .await;
            }
        }
        // Stop withdraws any work whose transcript has not arrived, so it
        // cannot revive on the next Heard, and waits for the person's words
        // itself: only their own stop words stop anything.
        event(&events, RealtimeEvent::SpeechStarted).await;
        event(
            &events,
            RealtimeEvent::ToolCall {
                call_id: "withdrawn".into(),
                name: "tell_teammate".into(),
                arguments: json!({"words":invented}).to_string(),
            },
        )
        .await;
        event(
            &events,
            RealtimeEvent::ToolCall {
                call_id: "stop".into(),
                name: "stop".into(),
                arguments: json!({"work":"main"}).to_string(),
            },
        )
        .await;
        assert!(result(&mut asked, "withdrawn").await.contains("withdrawn"));
        event(&events, RealtimeEvent::Heard("Stop.".into())).await;
        let stopped = result(&mut asked, "stop").await;
        assert!(!stopped.contains("dictation is unfinished"), "{stopped}");
        assert!(!stopped.contains("has not said to stop"), "{stopped}");
        event(&events, RealtimeEvent::Heard(first.into())).await;
        let complete = format!("{first} {last}");
        event(&events, RealtimeEvent::SpeechStarted).await;
        event(
            &events,
            RealtimeEvent::ToolCall {
                call_id: "complete".into(),
                name: "tell_teammate".into(),
                arguments: json!({"words":complete}).to_string(),
            },
        )
        .await;
        event(&events, RealtimeEvent::Heard(last.into())).await;
        assert!(
            result(&mut asked, "complete")
                .await
                .contains("Work accepted")
        );
        crate::common::until("complete dictation reaches the work model", || {
            desk.requests
                .lock()
                .unwrap()
                .iter()
                .any(|request| request.to_string().contains(&complete))
        })
        .await;
        assert!(!desk.requests.lock().unwrap().iter().any(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["role"] == "user" && text_of(message).starts_with(invented)
                })
            })
        }));
        desk.client
            .call("voice.call_end", json!({"callId":call}))
            .await;
    }
}
