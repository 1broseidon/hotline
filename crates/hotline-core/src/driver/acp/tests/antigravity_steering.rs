//! Antigravity takes a correction as another session/prompt. The first
//! response on the wire can belong to either request.
use super::super::antigravity::ANTIGRAVITY;
use super::*;

const NAME: &str = "Antigravity ACP Server";
const VERSION: &str = "1.5.27";
const SESSION: &str = "agy-steering";

/// Each responder stays open until the test chooses which answer goes first.
struct Pending {
    request: PromptRequest,
    reply: Responder<PromptResponse>,
    agent: ConnectionTo<Client>,
}

fn chart() -> Attachment {
    Attachment {
        created: None,
        kind: crate::contract::AttachmentKind::File,
        name: "chart.txt".into(),
        path: "/charts/chart.txt".into(),
        mime_type: None,
        size: None,
        width: None,
        height: None,
        origin: None,
    }
}

fn say(agent: &ConnectionTo<Client>, text: &str) {
    agent
        .send_notification(SessionNotification::new(
            SessionId::new(SESSION),
            SessionUpdate::AgentMessageChunk(ContentChunk::new(text_block(text))),
        ))
        .unwrap();
}

struct Desk {
    driver: ChildAgent,
    requests: mpsc::UnboundedReceiver<Pending>,
    cancelled: CancellationToken,
    _room: Arc<crate::session::Room>,
}

impl Desk {
    async fn open(
        backend: &str,
        name: &'static str,
        version: &'static str,
        expected: bool,
    ) -> Self {
        let held = room("agy-steering");
        let mut ada = persona(&scratch_cwd(), Vec::new());
        ada.backend_id = backend.into();
        let driver = ChildAgent::new(
            scratch("agy-steering"),
            backend.into(),
            "briefing".to_string(),
            TeammateTools::new(&held, "ada"),
        );
        let (send, requests) = mpsc::unbounded_channel();
        let cancelled = CancellationToken::new();
        let stop = cancelled.clone();
        let transport = agent_pipes();
        tokio::spawn(async move {
            let _ = Agent
                .v1()
                .name("antigravity")
                .on_receive_request(
                    async move |request: InitializeRequest, responder, _cx| {
                        responder.respond(
                            InitializeResponse::new(request.protocol_version)
                                .agent_info(Implementation::new(name, version)),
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
                    move |request: PromptRequest,
                          reply: Responder<PromptResponse>,
                          agent: ConnectionTo<Client>| {
                        let _ = send.send(Pending {
                            request,
                            reply,
                            agent,
                        });
                        async { Ok(()) }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_notification(
                    move |notice: CancelNotification, _cx| {
                        if notice.session_id == SessionId::new(SESSION) {
                            stop.cancel();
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
            info.capabilities.active_input, expected,
            "{backend} {name} {version}"
        );
        Self {
            driver,
            requests,
            cancelled,
            _room: held,
        }
    }

    async fn pending(&mut self, expected: &str) -> Pending {
        let prompt = tokio::time::timeout(Duration::from_secs(5), self.requests.recv())
            .await
            .expect("no prompt arrived")
            .expect("agent closed");
        assert_eq!(prompt.request.session_id, SessionId::new(SESSION));
        assert!(
            matches!(prompt.request.prompt.last(), Some(ContentBlock::Text(text)) if text.text == expected)
        );
        prompt
    }

    async fn start(&mut self) -> (mpsc::Receiver<Update>, Pending) {
        let updates = self
            .driver
            .prompt("South".into(), vec![], Reach::Workspace)
            .await;
        let primary = self.pending("South").await;
        (updates, primary)
    }
}

#[tokio::test]
async fn only_the_known_antigravity_server_can_take_an_overlapping_prompt() {
    for (backend, name, version) in [
        (ANTIGRAVITY, NAME, "1.5.2"),
        (ANTIGRAVITY, "another agent", VERSION),
        ("cursor", NAME, VERSION),
    ] {
        let mut desk = Desk::open(backend, name, version, false).await;
        let (mut updates, primary) = desk.start().await;
        assert!(!desk.driver.steer("North".into(), vec![]));
        primary
            .reply
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        assert_eq!(turn_end(&mut updates).await, "end_turn");
        assert!(desk.requests.is_empty());
    }
}

#[tokio::test]
async fn either_answer_can_come_first_and_the_last_word_stays_on_the_same_turn() {
    for primary_first in [true, false] {
        let mut desk = Desk::open(ANTIGRAVITY, NAME, VERSION, true).await;
        let mut autonomous = desk.driver.subscribe_unprompted().unwrap();
        assert!(!desk.driver.steer("Idle".into(), vec![]));
        let (mut updates, primary) = desk.start().await;
        assert!(!desk.driver.note("Quiet note".into()));
        assert!(desk.driver.steer("West".into(), vec![chart()]));
        assert!(desk.driver.steer("North".into(), vec![]));
        // Neither correction can wait on a reply to the preceding prompt.
        let west = desk.pending("West").await;
        let north = desk.pending("North").await;
        assert!(matches!(west.request.prompt.as_slice(),
            [ContentBlock::ResourceLink(link), ContentBlock::Text(_)]
            if link.uri == "file:///charts/chart.txt" && link.name == "chart.txt"));
        assert_eq!(north.request.prompt.len(), 1);
        let (first, last) = if primary_first {
            (primary, north)
        } else {
            (north, primary)
        };
        // A partial answer must not flush when either response comes back.
        say(&last.agent, "North ");
        assert!(matches!(next(&mut updates).await, Update::Delta { text, .. } if text == "North "));
        first
            .reply
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        west.reply
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        say(&last.agent, "it is.");
        assert!(matches!(next(&mut updates).await, Update::Delta { text, .. } if text == "it is."));
        last.reply
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        assert!(
            matches!(next(&mut updates).await, Update::Message { text, .. } if text == "North it is.")
        );
        assert_eq!(turn_end(&mut updates).await, "end_turn");
        assert!(
            tokio::time::timeout(Duration::from_secs(5), updates.recv())
                .await
                .unwrap()
                .is_none()
        );
        assert!(autonomous.is_empty());
        assert!(!desk.cancelled.is_cancelled());
        assert!(!desk.driver.steer("Late".into(), vec![]));
        assert_eq!(desk.driver.take_unconsumed(), []);
        let history: Vec<_> = lock(&desk.driver.live.history)
            .iter()
            .filter(|line| line.starts_with("Operator: "))
            .cloned()
            .collect();
        assert_eq!(
            history,
            [
                operator_fact("South", &[]),
                operator_fact("West", &[chart()]),
                operator_fact("North", &[])
            ]
        );

        // An unsolicited activity is not a prompt to steer into.
        say(&last.agent, "A background update");
        let mut report = tokio::time::timeout(Duration::from_secs(5), autonomous.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(next(&mut report).await, Update::Delta { .. }));
        desk.driver
            .note_unprompted("This turn is quiet.".into())
            .await;
        assert!(desk.requests.is_empty());
        assert!(
            lock(&desk.driver.live.session)
                .info
                .capabilities
                .active_input
        );
        desk.driver.cancel();
    }
}

#[tokio::test]
async fn an_invalid_follow_up_comes_back_once_without_cancelling_the_primary() {
    let mut desk = Desk::open(ANTIGRAVITY, NAME, VERSION, true).await;
    let (mut updates, primary) = desk.start().await;
    assert!(desk.driver.steer("North".into(), vec![chart()]));
    let line = desk.pending("North").await;
    line.reply
        .respond_with_error(agent_client_protocol::Error::invalid_params())
        .unwrap();
    primary
        .reply
        .respond(PromptResponse::new(StopReason::EndTurn))
        .unwrap();
    assert_eq!(turn_end(&mut updates).await, "end_turn");
    assert!(!desk.cancelled.is_cancelled());
    assert_eq!(
        desk.driver.take_unconsumed(),
        [("North".to_string(), vec![chart()])]
    );
    assert_eq!(desk.driver.take_unconsumed(), []);
    assert!(!lock(&desk.driver.live.history).contains(&operator_fact("North", &[chart()])));
}

#[tokio::test]
async fn stop_does_not_wait_for_a_second_prompt_or_replay_it() {
    let mut desk = Desk::open(ANTIGRAVITY, NAME, VERSION, true).await;
    let (mut updates, primary) = desk.start().await;
    assert!(desk.driver.steer("North".into(), vec![]));
    let _unanswered = desk.pending("North").await;
    desk.driver.cancel();
    tokio::time::timeout(Duration::from_secs(5), desk.cancelled.cancelled())
        .await
        .unwrap();
    primary
        .reply
        .respond(PromptResponse::new(StopReason::EndTurn))
        .unwrap();
    assert_eq!(turn_end(&mut updates).await, "cancelled");
    assert_eq!(desk.driver.take_unconsumed(), []);
}

/// agy 1.5.27 answers the superseded prompt as soon as each new one
/// arrives, even with its first model request still running.
#[tokio::test]
async fn a_new_correction_can_follow_the_previous_prompt_answer() {
    let mut desk = Desk::open(ANTIGRAVITY, NAME, VERSION, true).await;
    let (mut updates, mut outstanding) = desk.start().await;
    for text in ["West", "North"] {
        assert!(desk.driver.steer(text.into(), vec![]));
        let next_prompt = desk.pending(text).await;
        outstanding
            .reply
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        say(&next_prompt.agent, text);
        assert!(
            matches!(next(&mut updates).await, Update::Delta {text: delta, ..} if delta == text)
        );
        tokio::task::yield_now().await;
        outstanding = next_prompt;
    }
    outstanding
        .reply
        .respond(PromptResponse::new(StopReason::EndTurn))
        .unwrap();
    assert_eq!(turn_end(&mut updates).await, "end_turn");
    assert_eq!(desk.driver.take_unconsumed(), []);
    assert!(!desk.driver.steer("Late".into(), vec![]));
}

/// Stop still reaches the remaining prompt even if that request never answers.
#[tokio::test]
async fn stop_still_works_after_the_primary_answer() {
    let mut desk = Desk::open(ANTIGRAVITY, NAME, VERSION, true).await;
    let (mut updates, primary) = desk.start().await;
    assert!(desk.driver.steer("North".into(), vec![]));
    let unanswered = desk.pending("North").await;
    primary
        .reply
        .respond(PromptResponse::new(StopReason::EndTurn))
        .unwrap();
    say(&unanswered.agent, "Working");
    assert!(matches!(next(&mut updates).await, Update::Delta { .. }));
    tokio::task::yield_now().await;
    desk.driver.cancel();
    tokio::time::timeout(Duration::from_secs(5), desk.cancelled.cancelled())
        .await
        .unwrap();
    assert_eq!(turn_end(&mut updates).await, "cancelled");
    assert_eq!(desk.driver.take_unconsumed(), []);
}

/// A failed line cannot be replayed ahead of a correction the agent
/// already took. Replaying West on the next turn would undo North.
#[tokio::test]
async fn an_earlier_refusal_never_overrides_a_later_accepted_correction() {
    for refused_first in [true, false] {
        let mut desk = Desk::open(ANTIGRAVITY, NAME, VERSION, true).await;
        let (mut updates, primary) = desk.start().await;
        assert!(desk.driver.steer("West".into(), vec![]));
        assert!(desk.driver.steer("North".into(), vec![]));
        let west = desk.pending("West").await;
        let north = desk.pending("North").await;
        let refuse = || {
            west.reply
                .respond_with_error(agent_client_protocol::Error::invalid_params())
                .unwrap();
        };
        let accept = || {
            north
                .reply
                .respond(PromptResponse::new(StopReason::EndTurn))
                .unwrap();
        };
        if refused_first {
            refuse();
            accept();
        } else {
            accept();
            refuse();
        }
        primary
            .reply
            .respond(PromptResponse::new(StopReason::EndTurn))
            .unwrap();
        let mut warned = false;
        loop {
            match next(&mut updates).await {
                Update::Notice {
                    level: NoticeLevel::Warn,
                    ..
                } => warned = true,
                Update::Turn { .. } => break,
                _ => {}
            }
        }
        assert!(warned);
        assert_eq!(desk.driver.take_unconsumed(), []);
        assert!(desk.requests.is_empty());
        let history = lock(&desk.driver.live.history);
        assert!(!history.contains(&operator_fact("West", &[])));
        assert!(history.contains(&operator_fact("North", &[])));
    }
}

#[tokio::test]
async fn a_model_refusal_is_reported_once_and_never_retried() {
    let mut desk = Desk::open(ANTIGRAVITY, NAME, VERSION, true).await;
    let (mut updates, primary) = desk.start().await;
    assert!(desk.driver.steer("North".into(), vec![]));
    let line = desk.pending("North").await;
    line.reply
        .respond(PromptResponse::new(StopReason::Refusal))
        .unwrap();
    primary
        .reply
        .respond(PromptResponse::new(StopReason::EndTurn))
        .unwrap();
    assert_eq!(turn_end(&mut updates).await, "refusal");
    assert_eq!(desk.driver.take_unconsumed(), []);
}
