//! Cards no turn draws: a helper's, and one the agent raises between turns.
//! They wait on the person and on nothing else that ends.

use super::*;

/// What the test has the agent do next.
enum Step {
    /// A helper of its own starts, as the session `child`.
    Start(&'static str),
    /// `session` asks to be allowed something.
    Ask(&'static str),
    /// It takes its last question back.
    Withdraw,
    /// The helper is over.
    Finish(&'static str),
    /// It answers the prompt it was handed.
    EndTurn,
}

/// The conversation's own session.
const OWN: &str = "own";

/// An agent that does what `steps` says, from its first prompt on, and
/// answers every later prompt at once. `heard` is what its questions came to.
fn told_what_to_do(
    steps: mpsc::UnboundedReceiver<Step>,
    heard: Arc<Mutex<Vec<String>>>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    let steps = Arc::new(Mutex::new(Some(steps)));
    async move {
        let _ = agent_client_protocol::Agent
            .v1()
            .name("told")
            .on_receive_request(
                async |request: InitializeRequest, responder, _cx| {
                    responder.respond(InitializeResponse::new(request.protocol_version))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async |_: NewSessionRequest, responder: Responder<NewSessionResponse>, _cx| {
                    responder.respond(NewSessionResponse::new(SessionId::new(OWN)))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |_: PromptRequest,
                      responder: Responder<PromptResponse>,
                      cx: ConnectionTo<Client>| {
                    let steps = lock(&steps).take();
                    let heard = heard.clone();
                    async move {
                        let Some(steps) = steps else {
                            return responder.respond(PromptResponse::new(StopReason::EndTurn));
                        };
                        let agent = cx.clone();
                        cx.spawn(act(steps, agent, responder, heard))
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
    }
}

async fn act(
    mut steps: mpsc::UnboundedReceiver<Step>,
    cx: ConnectionTo<Client>,
    responder: Responder<PromptResponse>,
    heard: Arc<Mutex<Vec<String>>>,
) -> Result<(), agent_client_protocol::Error> {
    let mut responder = Some(responder);
    let mut last = None;
    let say = |update: Value| {
        cx.send_notification(RawSessionUpdate {
            session_id: OWN.to_string(),
            update,
        })
    };
    while let Some(step) = steps.recv().await {
        match step {
            Step::Start(child) => say(serde_json::json!({
                "sessionUpdate": "subagent_spawned",
                "subagentSessionId": child,
                "name": "Test investigator",
                "task": "Check the tests",
                "prompt": "Run the tests and report.",
                "capabilities": {},
            }))?,
            Step::Finish(child) => say(serde_json::json!({
                "sessionUpdate": "subagent_state_update",
                "subagentSessionId": child,
                "state": "completed",
            }))?,
            Step::Ask(session) => {
                let request = cx.send_request(RequestPermissionRequest::new(
                    SessionId::new(session),
                    ToolCallUpdate::new(
                        ToolCallId::new("c1"),
                        ToolCallUpdateFields::new().title("rm -rf build"),
                    ),
                    vec![acp::PermissionOption::new(
                        "once",
                        "Allow once",
                        PermissionOptionKind::AllowOnce,
                    )],
                ));
                last = Some(request.cancellation_handle());
                let heard = heard.clone();
                cx.spawn(async move {
                    let outcome = request.block_task().await.map(|answer| answer.outcome);
                    lock(&heard).push(match outcome {
                        Ok(RequestPermissionOutcome::Selected(chosen)) => {
                            chosen.option_id.0.to_string()
                        }
                        Ok(_) => "cancelled".to_string(),
                        Err(error) => format!("{error}"),
                    });
                    Ok(())
                })?;
            }
            Step::Withdraw => last.take().expect("it asked nothing").cancel()?,
            Step::EndTurn => responder
                .take()
                .expect("the turn ends once")
                .respond(PromptResponse::new(StopReason::EndTurn))?,
        }
    }
    Ok(())
}

/// The agent under test, with its first prompt out.
struct Trial {
    driver: ChildAgent,
    steps: mpsc::UnboundedSender<Step>,
    heard: Arc<Mutex<Vec<String>>>,
    turn: mpsc::Receiver<Update>,
    asides: mpsc::UnboundedReceiver<Update>,
    _room: Arc<crate::session::Room>,
}

impl Trial {
    async fn new(name: &str) -> Self {
        let room = room(name);
        let driver = ChildAgent::new(
            scratch(name),
            "claude".to_string(),
            String::new(),
            TeammateTools::new(&room, "ada"),
        );
        let (steps, taken) = mpsc::unbounded_channel();
        let heard: Arc<Mutex<Vec<String>>> = Arc::default();
        tokio::spawn(told_what_to_do(taken, heard.clone()));
        let asides = Driver::subscribe_asides(&driver).unwrap();
        driver
            .handshake(&persona(&scratch_cwd(), Vec::new()), client_transport())
            .await
            .unwrap();
        let turn = driver
            .prompt("start a helper".to_string(), Vec::new(), Reach::Workspace)
            .await;
        Self {
            driver,
            steps,
            heard,
            turn,
            asides,
            _room: room,
        }
    }

    fn does(&self, step: Step) {
        self.steps.send(step).unwrap();
    }

    /// The next card written straight onto the tape, by its request.
    async fn card(&mut self) -> String {
        match self.aside().await {
            Update::Permission {
                request_id, title, ..
            } => {
                assert_eq!(title, "rm -rf build");
                request_id
            }
            other => panic!("not a card: {other:?}"),
        }
    }

    async fn aside(&mut self) -> Update {
        tokio::time::timeout(Duration::from_secs(5), self.asides.recv())
            .await
            .expect("nothing was written aside")
            .unwrap()
    }

    /// Ends the first turn, which never held a card.
    async fn end_turn(&mut self) {
        self.does(Step::EndTurn);
        loop {
            match next(&mut self.turn).await {
                Update::Turn { .. } => return,
                Update::Permission { .. } | Update::PermissionExpired { .. } => {
                    panic!("the turn drew a card that is not its own")
                }
                _ => {}
            }
        }
    }

    async fn hears(&self, outcome: &str) {
        until("the agent hears what its question came to", || {
            !lock(&self.heard).is_empty()
        })
        .await;
        assert_eq!(*lock(&self.heard), [outcome]);
    }

    /// The card `request` is written as expired and takes no answer.
    async fn goes(&mut self, request: &str) {
        let update = self.aside().await;
        assert!(
            matches!(&update, Update::PermissionExpired { request_id, .. } if request_id == request),
            "{update:?}"
        );
        assert!(!self.driver.answer_permission(request, "once"));
        assert!(!self.driver.asking());
        self.hears("cancelled").await;
    }
}

/// A helper asks while the turn that started it still runs. The turn ending,
/// and the person's next message and its turn, leave the question up, and the
/// answer reaches the helper.
#[tokio::test(flavor = "multi_thread")]
async fn a_helpers_question_outlasts_the_turn_and_the_next_message_and_is_answered() {
    let mut trial = Trial::new("helper-outlasts").await;
    trial.does(Step::Start("child"));
    trial.does(Step::Ask("child"));
    let request = trial.card().await;
    trial.end_turn().await;
    assert!(trial.driver.asking());

    let mut second = trial
        .driver
        .prompt("anything yet?".to_string(), Vec::new(), Reach::Workspace)
        .await;
    assert_eq!(turn_end(&mut second).await, "end_turn");
    assert!(lock(&trial.heard).is_empty(), "the helper still waits");

    assert!(trial.driver.answer_permission(&request, "once"));
    trial.hears("once").await;
    assert!(!trial.driver.asking());
    assert!(trial.asides.try_recv().is_err(), "an answered card expired");
}

/// With no turn out, a helper's question and the conversation's own both
/// reach the person: neither has a turn to be drawn in.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_asked_after_the_turn_is_shown_and_answered() {
    for (name, asks) in [("late-helper", "child"), ("late-agent", OWN)] {
        let mut trial = Trial::new(name).await;
        trial.does(Step::Start("child"));
        trial.end_turn().await;
        trial.does(Step::Ask(asks));
        let request = trial.card().await;
        assert!(trial.driver.answer_permission(&request, "once"));
        trial.hears("once").await;
    }
}

/// The agent has answered its prompt and Hotline is still closing the turn when
/// it asks something. The turn's end would settle the question unseen or
/// leave the agent waiting on it, so it is one asked between turns.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_asked_while_the_turn_is_closing_is_shown_and_answered() {
    let mut trial = Trial::new("closing-turn").await;
    trial.driver.live.settle_turn();
    trial.does(Step::Ask(OWN));
    let request = trial.card().await;
    trial.end_turn().await;
    assert!(trial.driver.asking());
    assert!(trial.driver.answer_permission(&request, "once"));
    trial.hears("once").await;
}

/// Nobody is behind a card once the helper that asked is over, the agent has
/// taken the question back, or the person has stopped the agent.
#[tokio::test(flavor = "multi_thread")]
async fn a_helpers_card_goes_with_the_helper_a_withdrawal_and_a_stop() {
    for end in ["finish", "withdraw", "stop"] {
        let mut trial = Trial::new(&format!("helper-{end}")).await;
        trial.does(Step::Start("child"));
        trial.does(Step::Ask("child"));
        let request = trial.card().await;
        trial.end_turn().await;
        match end {
            "finish" => trial.does(Step::Finish("child")),
            "withdraw" => trial.does(Step::Withdraw),
            _ => trial.driver.cancel(),
        }
        trial.goes(&request).await;
    }
}

/// A helper that ends takes down its own question and not another's.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_ends_leaves_another_helpers_question_up() {
    let mut trial = Trial::new("two-helpers").await;
    for child in ["first", "second"] {
        trial.does(Step::Start(child));
        trial.does(Step::Ask(child));
    }
    let first = trial.card().await;
    let second = trial.card().await;
    trial.does(Step::Finish("first"));
    let gone = trial.aside().await;
    assert!(
        matches!(&gone, Update::PermissionExpired { request_id, .. } if *request_id == first),
        "{gone:?}"
    );
    assert!(trial.driver.answer_permission(&second, "once"));
}

/// The wait is the same ten minutes as a turn's card, and its end is written
/// where the card is. The clock is the test's.
#[tokio::test(start_paused = true)]
async fn a_helpers_card_nobody_answers_expires_after_the_wait_and_not_before() {
    let mut trial = Trial::new("helper-lapses").await;
    trial.does(Step::Start("child"));
    trial.does(Step::Ask("child"));
    let request = trial.card().await;
    trial.end_turn().await;
    let asked = tokio::time::Instant::now();
    let wait = Bounds::default().permission;
    let expired = tokio::time::timeout(wait * 2, trial.asides.recv())
        .await
        .expect("the card never expired")
        .unwrap();
    assert!(
        matches!(&expired, Update::PermissionExpired { request_id, .. } if *request_id == request),
        "{expired:?}"
    );
    assert!(asked.elapsed() + Duration::from_secs(5) >= wait);
    assert!(!trial.driver.answer_permission(&request, "once"));
}

/// A thread that takes no rows outside a turn has nobody to show a late
/// question to: its agent is told at once, not after ten minutes. One asked
/// in the turn is the turn's, where whoever drives it answers.
#[tokio::test(flavor = "multi_thread")]
async fn where_nobody_could_see_a_late_question_the_agent_is_told_no_at_once() {
    let mut trial = Trial::new("nobody-to-ask").await;
    trial.asides.close();
    trial.does(Step::Start("child"));
    trial.does(Step::Ask("child"));
    let Update::Permission { request_id, .. } = next(&mut trial.turn).await else {
        panic!("the turn did not draw the card");
    };
    assert!(trial.driver.answer_permission(&request_id, "once"));
    trial.hears("once").await;
    lock(&trial.heard).clear();
    trial.end_turn().await;
    trial.does(Step::Ask("child"));
    trial.hears("cancelled").await;
    assert!(!trial.driver.asking());
}
