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
        .filter(|id| !["says", "no-codes", "refused"].contains(id))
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
/// sessions it was asked for. One that lists `says` opens a session all the
/// same and says, asked, that it is signed out, as Claude Code does. One that
/// lists [`BY_CODE`] signs in once its page and code are shown, as Codex
/// does; with `no-codes` its account has none, and with `refused` the code is
/// shown and then turned down.
fn fixture(
    listed: &'static [&'static str],
    signed: Arc<AtomicBool>,
    opens: Arc<AtomicUsize>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let transport = agent_pipes();
    let says = listed.contains(&"says");
    async move {
        let auth = signed.clone();
        let who = signed.clone();
        let _ = Agent
            .v1()
            .on_receive_request(
                async move |request: InitializeRequest,
                            responder: Responder<InitializeResponse>,
                            _cx| {
                    // Offered as a teammate's start offers it, so the agent
                    // lists the same methods.
                    assert_eq!(request.client_capabilities.auth.terminal, cfg!(unix));
                    let can = acp::AgentAuthCapabilities::new()
                        .status(says.then(acp::AuthStatusCapabilities::new));
                    responder.respond(
                        InitializeResponse::new(request.protocol_version)
                            .auth_methods(methods(listed))
                            .agent_capabilities(acp::AgentCapabilities::new().auth(can)),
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
                        if says || signed.load(Ordering::SeqCst) {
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
                      cx: ConnectionTo<Client>| {
                    let signed = auth.clone();
                    async move {
                        match request.method_id.to_string().as_str() {
                            BY_CODE if listed.contains(&"no-codes") => {
                                responder.respond_with_internal_error("private-auth-error")
                            }
                            BY_CODE => {
                                let asking = cx.clone();
                                cx.spawn(async move {
                                    let answer = asking.send_request(code_request(PAGE, CODE));
                                    let shown = answer.block_task().await?.action;
                                    assert!(matches!(shown, ElicitationAction::Accept(_)));
                                    if listed.contains(&"refused") {
                                        return responder
                                            .respond_with_internal_error("private-auth-error");
                                    }
                                    signed.store(true, Ordering::SeqCst);
                                    responder.respond(AuthenticateResponse::new())
                                })
                            }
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
            .on_receive_request(
                move |_: acp::AuthStatusRequest,
                      responder: Responder<acp::AuthStatusResponse>,
                      _cx| {
                    let state = if who.load(Ordering::SeqCst) {
                        acp::AuthState::Authenticated
                    } else {
                        acp::AuthState::Unauthenticated
                    };
                    async move { responder.respond(acp::AuthStatusResponse::new(state)) }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(transport)
            .await;
    }
}

const PAGE: &str = "https://auth.openai.com/codex/device";
const CODE: &str = "Sign in to ChatGPT and enter this code: ABCD-EF123";

fn code_request(page: &str, message: &str) -> CreateElicitationRequest {
    serde_json::from_value(serde_json::json!({
        "mode": "url", "requestId": 3, "elicitationId": "one", "url": page, "message": message,
    }))
    .unwrap()
}

async fn talk(
    listed: &'static [&'static str],
    signed_in: bool,
) -> (Result<Reached, String>, Arc<Attempt>, usize) {
    talk_with(listed, signed_in, SigningFrom::TheDesk, &|_| false).await
}

/// [`talk`], saying where the person is and which keys are set.
async fn talk_with(
    listed: &'static [&'static str],
    signed_in: bool,
    from: SigningFrom,
    key_set: &(dyn Fn(&str) -> bool + Sync),
) -> (Result<Reached, String>, Arc<Attempt>, usize) {
    let signed = Arc::new(AtomicBool::new(signed_in));
    let opens = Arc::new(AtomicUsize::new(0));
    let agent = tokio::spawn(fixture(listed, signed, opens.clone()));
    let attempt = Attempt::new(CancellationToken::new());
    let reached = tokio::time::timeout(
        Duration::from_secs(5),
        converse(
            client_transport(),
            std::env::temp_dir(),
            &attempt,
            from,
            key_set,
        ),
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

/// A session opening does not say an agent is signed in when the agent says
/// it is not: Claude Code opens one and refuses the first message.
#[tokio::test]
async fn an_agent_that_opens_a_session_signed_out_is_still_signed_in() {
    let (reached, attempt, opens) = talk(&["says", "login"], false).await;
    assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
    assert_eq!(opens, 2, "opened signed out, then confirmed");
    assert_eq!(attempt.poll().method, Some("agent"));
    let (reached, attempt, opens) = talk(&["says", "login"], true).await;
    assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
    assert_eq!((opens, attempt.poll().method), (1, None));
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
    let (reached, attempt, _) = talk_with(&["api-key"], false, SigningFrom::TheDesk, &|name| {
        name == "OPENAI_API_KEY"
    })
    .await;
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
        chosen(methods, false, key_set).map(|method| method.id().to_string())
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
            SigningFrom::TheDesk,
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
        false,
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
            SigningFrom::TheDesk,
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

const STATE: &str = "Z0uCnKi2mD4n0s7aYw3kq1Xb9Rt5Ve8L";

/// The login's page, whose return is `port`'s on this computer.
fn page(port: u16) -> String {
    format!(
        "https://claude.com/authorize?redirect_uri=http://127.0.0.1:{port}/callback&state={STATE}"
    )
}

/// Asked for from another computer: the page the login opens goes to the
/// window, once and the first alone.
#[cfg(unix)]
#[tokio::test]
async fn the_page_a_login_opens_goes_to_the_window_and_none_after_it_takes_its_place() {
    let root = tempfile::tempdir().unwrap();
    let open = |browser: &browser::Browser, url: &str| {
        let mut launch = registry::Launch {
            command: String::new(),
            args: Vec::new(),
            env: Vec::new(),
        };
        browser.open_with(&mut launch);
        let ran = std::process::Command::new("/bin/sh")
            .args(["-c", "xdg-open \"$1\"", "sh", url])
            .envs(launch.env)
            .status();
        assert!(ran.unwrap().success());
    };
    let seen = async |attempt: &Attempt| {
        for _ in 0..50 {
            if let Some(url) = attempt.poll().open {
                return Some(url);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        None
    };
    let browser = browser::Browser::new(root.path()).unwrap();
    let attempt = Attempt::new(CancellationToken::new());
    tokio::select! {
        never = watch(&browser, &attempt) => match never {},
        () = async {
            open(&browser, &page(4010));
            assert_eq!(seen(&attempt).await, Some(page(4010)));
            assert_eq!(attempt.poll().open, None, "said once");
            open(&browser, &page(4011));
            tokio::time::sleep(LOOK_EVERY * 3).await;
            assert_eq!(attempt.poll().open, None, "one page for one login");
            let other = format!("http://127.0.0.1:4011/callback?code=a&state={STATE}");
            assert!(attempt.returned(&other).is_err());
        } => {}
    }
}

/// An agent that said it would open its browser and never asked this one for
/// a web page has opened another, or none: said, not waited out. Time in a
/// terminal, which shows its page itself, is not counted.
#[tokio::test(start_paused = true)]
async fn an_agent_that_never_asks_for_a_page_is_sent_to_the_desk() {
    let root = tempfile::tempdir().unwrap();
    for (method, ended) in [
        ("agent", "Sign in at the desk."),
        ("terminal", "Sign-in timed out. You can try again."),
    ] {
        let browser = browser::Browser::new(root.path()).unwrap();
        let attempt = Attempt::new(CancellationToken::new());
        attempt.chose(method);
        let work = async { match watch(&browser, &attempt).await {} };
        let said = supervise(&attempt, work, OPEN_BOUND * 3).await;
        assert_eq!(said.unwrap_err(), ended, "{method}");
    }
}

/// What the window's browser came back to reaches the login once, checked
/// to be that login's, and only while the sign-in runs.
#[tokio::test]
async fn a_return_is_given_to_the_login_it_belongs_to_and_once() {
    let login = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = login.local_addr().unwrap().port();
    let back = |state: &str| format!("http://127.0.0.1:{port}/callback?code=abc&state={state}");
    let agent = "fixture-returned";
    let begin = || {
        let attempt = claim(agent, true, CancellationToken::new()).unwrap();
        attempt.open(
            page(port),
            hotline_room::loopback_return::LoopbackReturn::asked_by(&page(port)),
            None,
        );
        attempt
    };

    let attempt = begin();
    assert!(returned(agent, "another-attempt", &back(STATE)).is_err());
    for not_its in [&back("anything-else-at-all-here"), "http://10.0.0.4/", ""] {
        let refused = returned(agent, &attempt.id, not_its).unwrap_err();
        assert_eq!(refused, "That address is not this sign-in's.");
    }
    returned(agent, &attempt.id, &back(STATE)).unwrap();
    let (mut socket, _) = login.accept().await.unwrap();
    let mut head = vec![0; 1024];
    let read = tokio::io::AsyncReadExt::read(&mut socket, &mut head).await;
    let head = String::from_utf8_lossy(&head[..read.unwrap()]).into_owned();
    let asked = format!("GET /callback?code=abc&state={STATE} HTTP/1.1\r\n");
    assert!(head.starts_with(&asked), "{head}");
    assert!(returned(agent, &attempt.id, &back(STATE)).is_err(), "twice");
    attempt.finish(Ok(()));

    let ended = begin();
    ended.finish(Err("Sign-in timed out.".into()));
    assert!(returned(agent, &ended.id, &back(STATE)).is_err());

    // The login gone, the return has nobody to take it: said, not waited out.
    drop((login, socket));
    let attempt = begin();
    returned(agent, &attempt.id, &back(STATE)).unwrap();
    let work = std::future::pending();
    let ended = supervise(&attempt, work, Duration::from_secs(5)).await;
    assert_eq!(ended.unwrap_err(), NOT_TAKEN);
}

/// One sign-in for an agent at a time, except that the person at the desk
/// is never kept waiting by one at another computer.
#[test]
fn a_sign_in_at_the_desk_takes_over_from_one_away_from_it() {
    let begin = |away| claim("fixture-claimed", away, CancellationToken::new());
    let away = begin(true).unwrap();
    assert!(begin(true).is_err());
    let here = begin(false).unwrap();
    assert!(away.cancel.is_cancelled());
    assert!(begin(true).is_err());
    assert!(begin(false).is_err());
    assert!(!here.cancel.is_cancelled());
    here.cancel.cancel();
    let next = begin(true).unwrap();
    next.finish(Ok(()));
    assert!(begin(true).is_ok());
}

/// Away from the desk, Codex's login goes by a code: shown with its page and
/// nothing else, and only there. An account with no codes, or a person who
/// asked for the other, is signed in by the browser as before.
#[tokio::test]
async fn a_person_away_signs_in_by_a_code_where_the_agent_has_one() {
    let by = async |listed, code| {
        let from = SigningFrom::Away { code };
        let (reached, attempt, _) = talk_with(listed, false, from, &|_| false).await;
        assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
        let said = attempt.poll();
        assert_eq!(said.method, Some("agent"));
        (said.open, said.code)
    };
    let shown = (Some(PAGE.to_string()), Some("ABCD-EF123".to_string()));
    assert_eq!(by(&["login", BY_CODE], true).await, shown);
    assert_eq!(by(&["login", BY_CODE], false).await, (None, None));
    assert_eq!(
        by(&["login", BY_CODE, "no-codes"], true).await,
        (None, None)
    );
    let (reached, attempt, _) = talk(&[BY_CODE, "login"], false).await;
    assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
    assert_eq!(attempt.poll().code, None, "at the desk, its own browser");
}

/// Antigravity's own sign-in needs its computer's screen; its terminal login
/// is shown wherever the person is.
#[cfg(unix)]
#[tokio::test]
async fn a_person_away_is_shown_a_terminal_login_before_an_agents_own() {
    for code in [true, false] {
        let from = SigningFrom::Away { code };
        let (reached, attempt, _) = talk_with(&["fail", "terminal"], false, from, &|_| false).await;
        assert!(matches!(reached, Ok(Reached::Terminal(_))), "{reached:?}");
        assert_eq!(attempt.poll().state, "running");
    }
    let from = SigningFrom::Away { code: true };
    let (reached, attempt, _) = talk_with(&["terminal", BY_CODE], false, from, &|_| false).await;
    assert!(matches!(reached, Ok(Reached::Opened(_))), "{reached:?}");
    assert!(attempt.poll().code.is_some(), "a code goes before both");
}

/// Once a code is on the person's screen, its end is the sign-in's: no
/// browser opens behind it.
#[tokio::test]
async fn a_code_turned_down_ends_the_sign_in() {
    let from = SigningFrom::Away { code: true };
    let listed = &["login", BY_CODE, "refused"];
    let (reached, _, opens) = talk_with(listed, false, from, &|_| false).await;
    assert_eq!(
        reached.unwrap_err(),
        "The agent could not sign in. You can try again."
    );
    assert_eq!(opens, 1, "no other login followed it");
}

/// What an agent asks to be shown is a web page with a code to type there,
/// once; anything else is not shown.
#[test]
fn only_a_web_page_with_a_code_is_shown_and_once() {
    let attempt = Attempt::new(CancellationToken::new());
    for (page, message) in [
        ("http://auth.openai.com/codex/device", CODE),
        ("file:///etc/passwd", CODE),
        (PAGE, "Sign in to ChatGPT"),
        (PAGE, "Enter this code: "),
        (PAGE, "Enter this code: <b>ABCD</b>"),
    ] {
        assert!(!show_code(&attempt, code_request(page, message)), "{page}");
    }
    let form = serde_json::json!({
        "mode": "form", "requestId": 3, "message": CODE, "requestedSchema": {"type": "object"},
    });
    assert!(!show_code(&attempt, serde_json::from_value(form).unwrap()));
    assert!(show_code(&attempt, code_request(PAGE, CODE)));
    assert!(!show_code(&attempt, code_request(PAGE, "code: OTHER-1")));
    let said = attempt.poll();
    assert_eq!(said.code.as_deref(), Some("ABCD-EF123"));
    assert_eq!(attempt.poll().code, None, "said once");
}
