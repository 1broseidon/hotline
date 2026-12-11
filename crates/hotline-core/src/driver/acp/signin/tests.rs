use super::*;
use crate::driver::acp::tests::{agent_pipes, client_transport};
use agent_client_protocol::v1::Responder;
use agent_client_protocol::v1::schema::{
    self as acp, AuthenticateResponse, InitializeResponse, NewSessionRequest, NewSessionResponse,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// What the fixture agent lists, in its order.
fn methods(listed: &[&str]) -> Vec<AuthMethod> {
    listed
        .iter()
        .map(|id| match *id {
            "terminal" => AuthMethod::Terminal(
                acp::AuthMethodTerminal::new("terminal", "Terminal login")
                    .args(vec!["--login".into()])
                    .env(HashMap::from([("LOGIN".into(), "advertised".into())])),
            ),
            "legacy" => serde_json::from_value(serde_json::json!({
                "id": "legacy", "name": "Legacy login",
                "_meta": {"terminal-auth": {"command": "never-execute", "args": []}}
            }))
            .unwrap(),
            "api-key" => serde_json::from_value(serde_json::json!({
                "id": "api-key", "name": "API Key",
                "_meta": {"api-key": {"provider": "openai"}}
            }))
            .unwrap(),
            id => AuthMethod::Agent(acp::AuthMethodAgent::new(id.to_string(), "Agent login")),
        })
        .collect()
}

/// An agent that opens a session only once signed in. `login` signs it in,
/// `fail` refuses with private words, `wait` never answers. Counts the
/// sessions it was asked for.
fn fixture(
    listed: &'static [&'static str],
    signed: Arc<AtomicBool>,
    opens: Arc<AtomicUsize>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    async move {
        let auth = signed.clone();
        let _ = Agent
            .v1()
            .on_receive_request(
                async move |request: InitializeRequest,
                            responder: Responder<InitializeResponse>,
                            _cx| {
                    // Offered as a teammate's start offers it, so the agent
                    // lists the same methods.
                    assert_eq!(request.client_capabilities.auth.terminal, cfg!(unix));
                    responder.respond(
                        InitializeResponse::new(request.protocol_version)
                            .auth_methods(methods(listed)),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |request: NewSessionRequest, responder: Responder<NewSessionResponse>, _cx| {
                    let signed = signed.clone();
                    let opens = opens.clone();
                    async move {
                        assert!(request.mcp_servers.is_empty(), "no servers on a sign-in");
                        opens.fetch_add(1, Ordering::SeqCst);
                        if signed.load(Ordering::SeqCst) {
                            responder.respond(NewSessionResponse::new("signed-in"))
                        } else {
                            responder.respond_with_internal_error("authentication required")
                        }
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                move |request: AuthenticateRequest,
                      responder: Responder<AuthenticateResponse>,
                      _cx| {
                    let signed = auth.clone();
                    async move {
                        match request.method_id.to_string().as_str() {
                            "login" | "api-key" => {
                                signed.store(true, Ordering::SeqCst);
                                responder.respond(AuthenticateResponse::new())
                            }
                            "fail" => responder.respond_with_internal_error("private-auth-error"),
                            "wait" => {
                                std::future::pending::<()>().await;
                                responder.respond(AuthenticateResponse::new())
                            }
                            other => panic!("{other} was not the first method Hotline runs"),
                        }
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
    }
}

async fn talk(
    listed: &'static [&'static str],
    signed_in: bool,
) -> (Result<Reached, String>, Arc<Attempt>, usize) {
    talk_with(listed, signed_in, &|_| false).await
}

/// [`talk`], saying which keys are set.
async fn talk_with(
    listed: &'static [&'static str],
    signed_in: bool,
    key_set: &(dyn Fn(&str) -> bool + Sync),
) -> (Result<Reached, String>, Arc<Attempt>, usize) {
    let signed = Arc::new(AtomicBool::new(signed_in));
    let opens = Arc::new(AtomicUsize::new(0));
    let agent = tokio::spawn(fixture(listed, signed, opens.clone()));
    let attempt = Attempt::new(CancellationToken::new());
    let reached = tokio::time::timeout(
        Duration::from_secs(5),
        converse(client_transport(), std::env::temp_dir(), &attempt, key_set),
    )
    .await
    .expect("the conversation ended");
    agent.abort();
    (reached, attempt, opens.load(Ordering::SeqCst))
}

#[tokio::test]
async fn an_agent_already_signed_in_opens_a_session_and_nothing_is_signed_in() {
    let (reached, attempt, opens) = talk(&["login"], true).await;
    assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
    assert_eq!(opens, 1);
    assert_eq!(attempt.poll().method, None);
}

#[tokio::test]
async fn a_signed_out_agent_is_signed_in_by_its_first_method_hotline_runs_and_confirmed_by_a_session()
 {
    // The legacy descriptor comes first and is not an authenticate flow.
    let (reached, attempt, opens) = talk(&["legacy", "login", "fail"], false).await;
    assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
    assert_eq!(opens, 2, "refused, then confirmed");
    assert_eq!(attempt.poll().method, Some("agent"));
}

#[tokio::test]
async fn a_refused_sign_in_is_said_in_fixed_words_not_the_agents() {
    let (reached, _attempt, _) = talk(&["fail", "login"], false).await;
    let said = reached.unwrap_err();
    assert_eq!(said, "The agent could not sign in. You can try again.");
    assert!(!said.contains("private"));
}

#[tokio::test]
async fn a_terminal_login_is_handed_back_to_run_once_the_agent_is_gone() {
    let (reached, attempt, opens) = talk(&["terminal"], false).await;
    if cfg!(unix) {
        let Ok(Reached::Terminal(method)) = reached else {
            panic!("{reached:?}");
        };
        assert_eq!(method.args, vec!["--login".to_string()]);
        // Chosen by sign_in once the ACP process has left.
        assert_eq!(attempt.poll().method, None);
    } else {
        // No terminal sign-in off unix.
        assert_eq!(reached.unwrap_err(), "This agent offers no sign-in here.");
    }
    assert!(opens >= 1);
}

/// The agent's own sign-in comes before its terminal login, wherever it
/// lists it.
#[tokio::test]
async fn the_agents_own_sign_in_comes_before_its_terminal_login() {
    let (reached, attempt, opens) = talk(&["terminal", "login"], false).await;
    assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
    assert_eq!(opens, 2);
    assert_eq!(attempt.poll().method, Some("agent"));
}

/// Signed in with an API key, the attempt says so, so the row can say a key
/// is billed rather than a subscription.
#[tokio::test]
async fn a_sign_in_with_an_api_key_says_so() {
    let (reached, attempt, _) =
        talk_with(&["api-key"], false, &|name| name == "OPENAI_API_KEY").await;
    assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
    assert_eq!(attempt.poll().method, Some("api-key"));
}

/// The methods each first-class agent listed to an `initialize` alone on
/// 2026-12-08 (Muse Code on 2026-12-10; no session, no sign-in), as they
/// listed them.
fn listed(agent: &str) -> Vec<AuthMethod> {
    let methods = match agent {
        // codex-acp 2.13.0
        "codex" => serde_json::json!([
            {"id": "api-key", "name": "API Key", "description": "Use an API key to authenticate",
             "_meta": {"api-key": {"provider": "openai"}}},
            {"id": "chat-gpt", "name": "ChatGPT", "description": "Use ChatGPT to authenticate"},
        ]),
        // claude-agent-acp 0.115.1
        "claude" => serde_json::json!([
            {"type": "terminal", "id": "claude-ai-login", "name": "Claude Subscription",
             "args": ["--cli", "auth", "login", "--claudeai"]},
            {"type": "terminal", "id": "console-login", "name": "Anthropic Console",
             "args": ["--cli", "auth", "login", "--console"]},
        ]),
        // antigravity-acp 1.5.2
        "antigravity" => serde_json::json!([
            {"id": "oauth-personal", "name": "Log in with Google"},
            {"id": "oauth-business", "name": "Log in with Gemini Enterprise"},
            {"id": "gemini-api-key", "name": "Gemini API key"},
            {"id": "agent-platform", "name": "Gemini Enterprise Agent Platform"},
        ]),
        // muse 1.4.28 (`muse acp`)
        "muse" => serde_json::json!([
            {"id": "muse-login", "name": "Log in to Muse",
             "description": "Sign in with a device code shown in your browser."},
        ]),
        // grok 2.0.15
        "grok" => serde_json::json!([{"id": "grok.com", "name": "Cursor"}]),
        other => panic!("{other} was not probed"),
    };
    serde_json::from_value(methods).unwrap()
}

/// By kind, not by agent: the agent's own sign-in, then its terminal login,
/// then an API key only when the key it names is set.
#[test]
fn the_row_signs_in_by_the_agents_own_sign_in_before_a_terminal_and_a_key_last() {
    let none_set = |_: &str| false;
    let id = |methods: &[AuthMethod], key_set: &(dyn Fn(&str) -> bool + Sync)| {
        chosen(methods, key_set).map(|method| method.id().to_string())
    };
    // Codex lists its API key first; the row signs in with ChatGPT.
    assert_eq!(id(&listed("codex"), &none_set).as_deref(), Some("chat-gpt"));
    assert_eq!(
        id(&listed("codex"), &|name| name == "OPENAI_API_KEY").as_deref(),
        Some("chat-gpt"),
        "a set key still comes last"
    );
    // Its key alone: only when OPENAI_API_KEY is set.
    let key_only = &listed("codex")[..1];
    assert_eq!(id(key_only, &none_set), None);
    assert_eq!(
        id(key_only, &|name| name == "OPENAI_API_KEY").as_deref(),
        Some("api-key")
    );
    if cfg!(unix) {
        assert_eq!(
            id(&listed("claude"), &none_set).as_deref(),
            Some("claude-ai-login")
        );
    }
    assert_eq!(
        id(&listed("antigravity"), &none_set).as_deref(),
        Some("oauth-personal")
    );
    // A key that names no provider names no variable: never the row's.
    assert_eq!(id(&listed("antigravity")[2..3], &|_| true), None);
    assert_eq!(id(&listed("grok"), &none_set).as_deref(), Some("grok.com"));
    // Muse's one method is its own browser sign-in, not a key.
    assert_eq!(
        id(&listed("muse"), &none_set).as_deref(),
        Some("muse-login")
    );
}

#[tokio::test]
async fn an_agent_with_no_method_hotline_runs_is_told_so() {
    let (reached, _attempt, _) = talk(&["legacy"], false).await;
    assert_eq!(reached.unwrap_err(), "This agent offers no sign-in here.");
}

#[test]
fn a_terminal_login_takes_the_size_it_is_shown_at_within_bounds() {
    assert_eq!(
        terminal_size((None, None)),
        TerminalSize { cols: 80, rows: 24 }
    );
    assert_eq!(
        terminal_size((Some(61), Some(22))),
        TerminalSize { cols: 61, rows: 22 }
    );
    assert_eq!(
        terminal_size((Some(1), Some(u16::MAX))),
        TerminalSize { cols: 40, rows: 50 }
    );
    assert_eq!(
        terminal_size((Some(u16::MAX), Some(0))),
        TerminalSize {
            cols: 120,
            rows: 10
        }
    );
}

/// Dropped when the work it lives in is dropped.
struct Dropped(Arc<AtomicBool>);
impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn cancel_disconnect_and_the_bound_each_end_the_work_and_drop_it() {
    for how in ["cancel", "disconnect", "bound", "done"] {
        let attempt = Attempt::new(CancellationToken::new());
        let dropped = Arc::new(AtomicBool::new(false));
        let held = Dropped(dropped.clone());
        let work = async move {
            let _held = held;
            if how == "done" {
                return Ok(());
            }
            std::future::pending::<Result<(), String>>().await
        };
        match how {
            "cancel" => attempt.cancel.cancel(),
            "disconnect" => attempt.owner.cancel(),
            _ => {}
        }
        let bound = Duration::from_millis(if how == "bound" { 20 } else { 5_000 });
        let result = tokio::time::timeout(Duration::from_secs(2), supervise(&attempt, work, bound))
            .await
            .expect("settled");
        assert!(
            dropped.load(Ordering::SeqCst),
            "{how}: the work was dropped"
        );
        assert_eq!(result.is_ok(), how == "done", "{how}: {result:?}");
        // Anything the work started (a terminal) sees the same token end.
        assert_eq!(attempt.cancel.is_cancelled(), how != "done", "{how}");
    }
}

/// Sign-in never runs an agent the desk has not: only one whose look found
/// it wanting sign-in, which is the only row with the key.
#[tokio::test]
async fn only_an_agent_already_found_wanting_sign_in_is_started() {
    let root = tempfile::tempdir().unwrap();
    let start_now = |id: &str| {
        start(
            root.path(),
            id,
            terminal_size((None, None)),
            CancellationToken::new(),
            || {},
        )
    };
    // Never looked at, or looked at and signed in: refused before any launch.
    assert_eq!(start_now("claude-acp").unwrap_err(), NOT_WANTING);
    models::remember(
        root.path(),
        "claude-acp",
        &BackendOffer {
            models: vec![],
            ..BackendOffer::default()
        },
    );
    assert_eq!(start_now("claude-acp").unwrap_err(), NOT_WANTING);
    // Found wanting sign-in, but not an agent this desk can launch.
    models::mark_sign_in(root.path(), "no-such-agent");
    assert_eq!(start_now("no-such-agent").unwrap_err(), NOT_HERE);
}

#[tokio::test]
async fn only_an_installed_agent_by_a_plain_id_is_started() {
    let root = tempfile::tempdir().unwrap();
    models::mark_sign_in(root.path(), "no-such-agent");
    for id in ["../escape", ".hidden", "", "no-such-agent"] {
        let refused = start(
            root.path(),
            id,
            terminal_size((None, None)),
            CancellationToken::new(),
            || {},
        );
        assert_eq!(refused.unwrap_err(), NOT_HERE, "{id:?}");
    }
    assert!(attempt("no-such-agent", "any").is_err());
    assert!(cancel("no-such-agent", "any").is_err());
    assert!(input("no-such-agent", "any", "x").is_err());
}

/// A dropped sign-in ends the agent's whole group, a child it started too,
/// and the desk's exit list no longer holds it.
#[cfg(unix)]
#[tokio::test]
async fn a_spawned_agent_dropped_mid_sign_in_ends_its_whole_group() {
    let root = tempfile::tempdir().unwrap();
    let pids = root.path().join("pids");
    let launch = registry::Launch {
        command: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            format!(
                "trap '' HUP; sleep 60 & echo $! > '{}'; wait",
                pids.display()
            ),
        ],
        env: Vec::new(),
    };
    let agent = Spawned::start(root.path(), "fixture-agent", &launch).unwrap();
    let leader = agent.id().unwrap() as libc::pid_t;
    let child = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(pid) = std::fs::read_to_string(&pids)
                .ok()
                .and_then(|text| text.trim().parse::<libc::pid_t>().ok())
            {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the fixture said its child");
    assert!(lock(&super::super::GROUPS).contains(&leader));
    drop(agent);
    assert!(!lock(&super::super::GROUPS).contains(&leader));
    tokio::time::timeout(Duration::from_secs(5), async {
        // SAFETY: signal 0 only checks that the captured pid exists.
        while unsafe { libc::kill(child, 0) } == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the agent's own child ended with its group");
}
