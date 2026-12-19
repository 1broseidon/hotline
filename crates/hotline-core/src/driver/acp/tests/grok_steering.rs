//! Grok Build 2.0.15 answers _x.ai/interject while its prompt stays open.
use super::super::grok_build::GROK_BUILD;
use super::*;
use serde_json::json;

const VERSION: &str = "2.0.15";
const SESSION: &str = "grok-session";

enum Call {
    Prompt(Responder<PromptResponse>),
    Interject(agent_client_protocol::UntypedMessage, Responder<Value>),
    Close(Responder<acp::CloseSessionResponse>),
    Resume,
    Cancel,
}

struct Desk {
    driver: ChildAgent,
    calls: mpsc::UnboundedReceiver<Call>,
    _room: Arc<crate::session::Room>,
}

impl Desk {
    async fn open(backend: &str, version: &'static str, vendor: bool, active: bool) -> Self {
        let held = room("grok-steering");
        let mut ada = persona(&scratch_cwd(), vec![]);
        ada.backend_id = backend.into();
        let driver = ChildAgent::new(
            scratch("grok-steering"),
            backend.into(),
            "briefing".into(),
            TeammateTools::new(&held, "ada"),
        );
        let transport = agent_pipes();
        let (prompts, calls) = mpsc::unbounded_channel();
        let interjections = prompts.clone();
        let cancellations = prompts.clone();
        let closes = prompts.clone();
        let resumes = prompts.clone();
        tokio::spawn(async move {
            let _ = Agent
                .v1()
                .name("grok")
                .on_receive_request(
                    async move |request: InitializeRequest, responder, _cx| {
                        let mut meta = acp::Meta::new();
                        meta.insert("agentVersion".into(), json!(version));
                        let mut caps = acp::Meta::new();
                        if vendor {
                            caps.insert("x.ai/capabilities".into(), json!({ "toolOverrides": {} }));
                        }
                        responder.respond(
                            InitializeResponse::new(request.protocol_version)
                                .meta(meta)
                                .agent_capabilities(
                                    AgentCapabilities::new().meta(caps).session_capabilities(
                                        acp::SessionCapabilities::new()
                                            .close(acp::SessionCloseCapabilities::new())
                                            .resume(acp::SessionResumeCapabilities::new()),
                                    ),
                                ),
                        )
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async |_request: NewSessionRequest,
                           responder: Responder<NewSessionResponse>,
                           _cx| {
                        responder.respond(NewSessionResponse::new(SessionId::new(SESSION)))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    move |_request: PromptRequest, reply: Responder<PromptResponse>, _cx| {
                        let _ = prompts.send(Call::Prompt(reply));
                        async { Ok(()) }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    move |request: acp::CloseSessionRequest,
                          reply: Responder<acp::CloseSessionResponse>,
                          _cx| {
                        assert_eq!(request.session_id, SessionId::new(SESSION));
                        let _ = closes.send(Call::Close(reply));
                        async { Ok(()) }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    move |request: ResumeSessionRequest,
                          reply: Responder<acp::ResumeSessionResponse>,
                          _cx| {
                        assert_eq!(request.session_id, SessionId::new(SESSION));
                        let _ = resumes.send(Call::Resume);
                        async move { reply.respond(acp::ResumeSessionResponse::new()) }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    move |request: agent_client_protocol::UntypedMessage,
                          reply: Responder<Value>,
                          _cx| {
                        let _ = interjections.send(Call::Interject(request, reply));
                        async { Ok(()) }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_notification(
                    move |notice: CancelNotification, _cx| {
                        if notice.session_id == SessionId::new(SESSION) {
                            let _ = cancellations.send(Call::Cancel);
                        }
                        async { Ok(()) }
                    },
                    agent_client_protocol::on_receive_notification!(),
                )
                .connect_to(transport)
                .await;
        });
        let info = driver.handshake(&ada, client_transport()).await.unwrap();
        assert_eq!(
            info.capabilities.active_input, active,
            "{backend} {version}"
        );
        Self {
            driver,
            calls,
            _room: held,
        }
    }

    async fn next_call(&mut self) -> Call {
        tokio::time::timeout(Duration::from_secs(5), self.calls.recv())
            .await
            .expect("no request arrived")
            .expect("agent closed")
    }

    async fn start(&mut self) -> (mpsc::Receiver<Update>, Responder<PromptResponse>) {
        let updates = self
            .driver
            .prompt("South".into(), vec![], Reach::Workspace)
            .await;
        let Call::Prompt(reply) = self.next_call().await else {
            panic!("expected the initial prompt")
        };
        (updates, reply)
    }

    async fn interjection(&mut self, text: &str) -> Responder<Value> {
        let Call::Interject(request, reply) = self.next_call().await else {
            panic!("expected an interjection")
        };
        assert_eq!(request.method, "_x.ai/interject");
        assert_eq!(request.params, json!({"sessionId": SESSION, "text": text}));
        reply
    }
}

#[test]
fn grok_steering_needs_both_close_and_resume_for_stop() {
    for sessions in [json!({"close": {}}), json!({"resume": {}})] {
        let init: InitializeResponse = serde_json::from_value(json!({
            "protocolVersion": 1,
            "_meta": {"agentVersion": VERSION},
            "agentCapabilities": {
                "_meta": {"x.ai/capabilities": {}},
                "sessionCapabilities": sessions,
            },
            "authMethods": [],
        }))
        .unwrap();
        assert!(Steering::offered(GROK_BUILD, &init).is_none());
    }
}

#[tokio::test]
async fn only_the_unified_grok_handshake_enables_interjection() {
    for (backend, version, vendor) in [
        (GROK_BUILD, "1.0.106", true),
        (GROK_BUILD, "2026.12.01-2cce722", false),
        (GROK_BUILD, VERSION, false),
        ("another", VERSION, true),
    ] {
        let mut desk = Desk::open(backend, version, vendor, false).await;
        let (mut updates, prompt) = desk.start().await;
        assert!(!desk.driver.steer("North".into(), vec![]));
        prompt
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        assert_eq!(turn_end(&mut updates).await, "end_turn");
        assert!(desk.calls.is_empty());
    }
}

#[tokio::test]
async fn grok_owns_each_queued_line_once_and_gets_no_notes_or_split_attachments() {
    let mut desk = Desk::open(GROK_BUILD, VERSION, true, true).await;
    let _activities = desk.driver.subscribe_unprompted().unwrap();
    assert!(desk.driver.live.open_unprompted().is_some());
    desk.driver.note_unprompted("Quiet".into()).await;
    desk.driver.live.end_unprompted().await;
    let (mut updates, prompt) = desk.start().await;
    assert!(!desk.driver.note("A note".into()));
    assert!(desk.driver.steer("North".into(), vec![]));
    assert!(desk.driver.steer("East".into(), vec![]));
    for text in ["North", "East"] {
        desk.interjection(text)
            .await
            .respond(json!({"result": {"status": "queued"}}))
            .unwrap();
    }
    let file: Attachment = serde_json::from_value(json!({
        "name": "map.txt", "kind": "file", "path": "/map.txt"
    }))
    .unwrap();
    assert!(!desk.driver.steer("With the map".into(), vec![file]));
    prompt
        .respond(PromptResponse::new(StopReason::EndTurn))
        .unwrap();
    assert_eq!(turn_end(&mut updates).await, "end_turn");
    assert!(!desk.driver.steer("Idle".into(), vec![]));
    assert_eq!(desk.driver.take_unconsumed(), []);
    assert!(desk.calls.is_empty());
    let history = lock(&desk.driver.live.history);
    assert_eq!(history.len(), 3);
    assert!(history[1].starts_with("Operator: North"));
    assert!(history[2].starts_with("Operator: East"));
}

#[tokio::test]
async fn grok_refusal_preserves_order_and_only_a_missing_method_disables_steering() {
    for unsupported in [false, true] {
        let mut desk = Desk::open(GROK_BUILD, VERSION, true, true).await;
        let (mut updates, prompt) = desk.start().await;
        assert!(desk.driver.steer("North".into(), vec![]));
        assert!(desk.driver.steer("East".into(), vec![]));
        let error = if unsupported {
            agent_client_protocol::Error::method_not_found()
        } else {
            agent_client_protocol::Error::invalid_params()
        };
        desk.interjection("North")
            .await
            .respond_with_error(error)
            .unwrap();
        prompt
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        assert_eq!(turn_end(&mut updates).await, "end_turn");
        assert_eq!(
            desk.driver.take_unconsumed(),
            [("North".into(), vec![]), ("East".into(), vec![])]
        );
        assert_eq!(
            lock(&desk.driver.live.session)
                .info
                .capabilities
                .active_input,
            !unsupported
        );
        assert!(desk.calls.is_empty());
    }
}

#[tokio::test]
async fn an_unrecognized_grok_receipt_is_not_safe_to_replay() {
    let mut desk = Desk::open(GROK_BUILD, VERSION, true, true).await;
    let (mut updates, prompt) = desk.start().await;
    assert!(desk.driver.steer("North".into(), vec![]));
    desk.interjection("North")
        .await
        .respond(json!({"result": {}}))
        .unwrap();
    prompt
        .respond(PromptResponse::new(StopReason::EndTurn))
        .unwrap();
    let mut warned = false;
    loop {
        match next(&mut updates).await {
            Update::Notice { .. } => warned = true,
            Update::Turn { .. } => break,
            _ => {}
        }
    }
    assert!(warned);
    assert_eq!(desk.driver.take_unconsumed(), []);
    assert!(desk.calls.is_empty());
}

#[tokio::test]
async fn stop_closes_a_steered_grok_session_until_the_next_prompt() {
    for accepted in [false, true] {
        let mut desk = Desk::open(GROK_BUILD, VERSION, true, true).await;
        let (mut updates, prompt) = desk.start().await;
        assert!(desk.driver.steer("North".into(), vec![]));
        let receipt = desk.interjection("North").await;
        if accepted {
            receipt
                .respond(json!({"result": {"status": "queued"}}))
                .unwrap();
            until("Grok accepted the correction", || {
                lock(&desk.driver.live.history).len() == 2
            })
            .await;
        }
        desk.driver.cancel();
        let Call::Close(close) = desk.next_call().await else {
            panic!("session/cancel can revive a queued interjection")
        };
        prompt
            .respond(PromptResponse::new(StopReason::Cancelled))
            .unwrap();
        close.respond(acp::CloseSessionResponse::new()).unwrap();
        assert_eq!(turn_end(&mut updates).await, "cancelled");
        assert_eq!(desk.driver.take_unconsumed(), []);
        assert!(desk.calls.is_empty());
        let mut next = desk
            .driver
            .prompt("Next".into(), vec![], Reach::Workspace)
            .await;
        assert!(matches!(desk.next_call().await, Call::Resume));
        let Call::Prompt(reply) = desk.next_call().await else {
            panic!("expected a new prompt on the resumed session")
        };
        reply
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        assert_eq!(turn_end(&mut next).await, "end_turn");
        assert!(desk.calls.is_empty());
    }
}

#[tokio::test]
async fn stop_on_an_unsteered_grok_turn_only_cancels_the_prompt() {
    let mut desk = Desk::open(GROK_BUILD, VERSION, true, true).await;
    let (mut updates, prompt) = desk.start().await;
    desk.driver.cancel();
    assert!(matches!(desk.next_call().await, Call::Cancel));
    prompt
        .respond(PromptResponse::new(StopReason::Cancelled))
        .unwrap();
    assert_eq!(turn_end(&mut updates).await, "cancelled");
    let (mut updates, prompt) = desk.start().await;
    prompt
        .respond(PromptResponse::new(StopReason::EndTurn))
        .unwrap();
    assert_eq!(turn_end(&mut updates).await, "end_turn");
    assert!(desk.calls.is_empty());
}
