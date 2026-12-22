use super::*;
use serde_json::json;
use std::net::IpAddr;
use url::Url;

/// One test here at a time: each asks whether a port it let go is still
/// held, which is a question about the whole process, and a port one test
/// lets go is one the kernel may hand the next.
static PORTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const STATE: &str = "state-0123456789abcdef-secret";
const CODE: &str = "code-the-secret-one";

fn redirect(port: u16) -> String {
    format!("http://127.0.0.1:{port}/oauth/callback/linear")
}

/// An authorization address as a desk's `mcp.auth_start` answers it.
fn authorization(redirect: &str, state: &str) -> String {
    let mut url = Url::parse("https://auth.example/authorize").expect("a URL");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", "hotline")
        .append_pair("redirect_uri", redirect)
        .append_pair("state", state)
        .append_pair("code_challenge", "challenge")
        .append_pair("code_challenge_method", "S256");
    url.into()
}

/// A catcher for `login`, on a listener this test was handed at port 0.
fn catching(catcher: &Catcher, login: &str, state: &str) -> u16 {
    let listener = bind_loopback(0).expect("a loopback port");
    let port = listener.local_addr().expect("its address").port();
    let redirect = redirect(port);
    let expected = expected(
        &authorization(&redirect, state),
        &Whose::Desk {
            redirect_uri: redirect.clone(),
        },
    )
    .expect("Hotline's shape");
    catcher.listen(
        Listeners {
            v4: listener,
            v6: None,
        },
        expected,
        "main",
        login,
    );
    port
}

/// Sends `head` as a browser would, reads the whole answer by its length,
/// and closes first, as a browser does.
async fn send(port: u16, head: &str) -> String {
    send_to("127.0.0.1", port, head).await
}

/// [`send`], to either loopback address.
async fn send_to(address: &str, port: u16, head: &str) -> String {
    let mut socket = TcpStream::connect((address, port))
        .await
        .expect("the catcher is listening");
    socket.write_all(head.as_bytes()).await.expect("sent");
    let mut answer = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let read = socket.read(&mut chunk).await.expect("an answer");
        assert!(read > 0, "the catcher closed before answering");
        answer.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&answer);
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length: usize = head
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .expect("a length")
                .parse()
                .expect("a number");
            if body.len() >= length {
                return text.into_owned();
            }
        }
    }
}

/// A browser's navigation to `target`.
async fn visit(port: u16, target: &str) -> String {
    send(
        port,
        &format!(
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: test\r\nSec-Fetch-Dest: document\r\nSec-Fetch-Mode: navigate\r\n\r\n"
        ),
    )
    .await
}

fn caught(outcome: Outcome) -> String {
    match outcome {
        Outcome::Caught { callback_url } => callback_url,
        Outcome::Timeout => panic!("timed out instead"),
        Outcome::Closed => panic!("closed instead"),
    }
}

fn closed(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Closed)
}

/// How long a test gives a closed port to stop answering.
const SETTLE: Duration = Duration::from_secs(10);

/// Nothing listens on `port`, once a moment has passed. A process another
/// test in this binary forks holds a copy of every socket here until it
/// execs, so a port just closed can still take a connection for that long;
/// one this catcher never closed takes them until the deadline. A
/// connection the kernel made from `port` to itself (when it picks the
/// closed port as the client's own) reached no listener either.
async fn refused_at_connect(port: u16) -> bool {
    let deadline = std::time::Instant::now() + SETTLE;
    loop {
        let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await else {
            return true;
        };
        if stream.local_addr().ok() == stream.peer_addr().ok() {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The task's done-when: one sign-in opens one port, one return comes
/// through it, and then nothing does.
#[tokio::test]
async fn one_sign_in_one_port_one_return_then_closed() {
    let _ports = PORTS.lock().await;
    let catcher = Catcher::default();
    let port = catching(&catcher, "login-1", STATE);
    assert!(
        listening::held(port),
        "the local desk's browser is refused it"
    );

    let page = visit(
        port,
        &format!("/oauth/callback/linear?code={CODE}&state={STATE}"),
    )
    .await;
    assert!(page.starts_with("HTTP/1.1 200 OK\r\n"), "{page}");
    assert!(page.contains("Return to Hotline"));
    assert!(page.contains("You can close this tab."));
    assert!(page.contains("\r\nReferrer-Policy: no-referrer\r\n"));
    assert!(page.contains("\r\nCache-Control: no-store\r\n"));
    assert!(page.contains("\r\nContent-Security-Policy: default-src 'none';"));
    assert!(!page.contains(CODE) && !page.contains(STATE) && !page.contains("linear"));

    assert_eq!(
        caught(catcher.wait("login-1").await),
        format!("{}?code={CODE}&state={STATE}", redirect(port))
    );
    assert!(
        refused_at_connect(port).await,
        "a second request is refused"
    );
    assert!(!listening::held(port));
    assert!(closed(&catcher.wait("login-1").await), "it resolves once");
}

#[tokio::test]
async fn taken_port_answers_taken_and_binds_nothing() {
    let _ports = PORTS.lock().await;
    // Another program's listener on the port.
    let other = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = other.local_addr().expect("its address").port();
    let catcher = Catcher::default();
    let back = redirect(port);
    let began = catcher
        .begin(
            "main",
            "login-1",
            &authorization(&back, STATE),
            &Whose::Desk {
                redirect_uri: back.clone(),
            },
        )
        .await;
    assert_eq!(began, Ok(Began::Taken));
    assert!(catcher.lock().is_none());
    assert!(!listening::held(port));
    assert!(closed(&catcher.wait("login-1").await));
    // The return still reaches the program that holds the port.
    let _browser = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connects");
    other.accept().expect("the port's own program answers");

    // A port this app already listens on is taken too, without trying the
    // bind: the desk does not get to share it. Below every ephemeral range,
    // so no other test is handed it while it is held here.
    let port = 1029;
    let ours = listening::hold(port);
    let back = redirect(port);
    let began = catcher
        .begin(
            "main",
            "login-2",
            &authorization(&back, STATE),
            &Whose::Desk {
                redirect_uri: back.clone(),
            },
        )
        .await;
    assert_eq!(began, Ok(Began::Taken));
    assert!(catcher.lock().is_none());
    drop(ours);
}

#[tokio::test]
async fn binds_ipv4_loopback_only() {
    let _ports = PORTS.lock().await;
    let listener = bind_loopback(0).expect("a loopback port");
    let address = listener.local_addr().expect("its address");
    assert_eq!(address.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert!(
        TcpStream::connect(("::1", address.port())).await.is_err(),
        "nothing answers on IPv6 loopback"
    );
    // And it shares the port with nobody: a second bind is refused.
    assert!(bind_loopback(address.port()).is_err());
}

#[tokio::test]
async fn refuses_a_redirect_that_is_not_hotlines_callback_shape() {
    let _ports = PORTS.lock().await;
    let catcher = Catcher::default();
    for redirect in [
        "http://localhost:41777/oauth/callback/linear",
        "http://[::1]:41777/oauth/callback/linear",
        "http://127.0.0.1:80/oauth/callback/linear",
        "http://127.0.0.1/oauth/callback/linear",
        "http://127.0.0.1:1023/oauth/callback/linear",
        // Another tool's loopback sign-in: its port and its path.
        "http://127.0.0.1:1455/auth/callback",
        "http://127.0.0.1:41777/oauth/callback/",
        "http://127.0.0.1:41777/oauth/callback",
        "http://127.0.0.1:41777/oauth/callback/linear?next=1",
        "http://127.0.0.1:41777/oauth/callback/linear#fragment",
        "http://user:pass@127.0.0.1:41777/oauth/callback/linear",
        "https://127.0.0.1:41777/oauth/callback/linear",
        "http://127.1:41777/oauth/callback/linear",
        "http://0x7f.0.0.1:41777/oauth/callback/linear",
        "http://127.0.0.2:41777/oauth/callback/linear",
        "http://0.0.0.0:41777/oauth/callback/linear",
        "http://127.0.0.1:41777/oauth/callback/../../admin",
        "not an address",
    ] {
        let began = catcher
            .begin(
                "main",
                "login-1",
                &authorization(redirect, STATE),
                &Whose::Desk {
                    redirect_uri: redirect.to_string(),
                },
            )
            .await;
        assert!(began.is_err(), "{redirect}");
        assert!(catcher.lock().is_none(), "{redirect} bound something");
    }
}

#[tokio::test]
async fn refuses_an_authorization_address_that_is_not_https_or_names_another_redirect() {
    let _ports = PORTS.lock().await;
    let back = redirect(41777);
    let good = authorization(&back, STATE);
    assert!(
        expected(
            &good,
            &Whose::Desk {
                redirect_uri: back.clone()
            }
        )
        .is_ok()
    );
    let twice = |name: &str, value: &str| {
        let mut url = Url::parse(&good).expect("a URL");
        url.query_pairs_mut().append_pair(name, value);
        url.to_string()
    };
    let catcher = Catcher::default();
    for address in [
        good.replacen("https://", "http://", 1),
        good.replacen("https://auth.example", "file://", 1),
        format!("javascript:alert(1)//{good}"),
        authorization(&redirect(41778), STATE),
        authorization("http://127.0.0.1:41777/oauth/callback/other", STATE),
        authorization(&back, "fifteen-chars-x"),
        twice("redirect_uri", "http://127.0.0.1:1455/auth/callback"),
        twice("state", "another-state-0123456789"),
        good.replace("&state=", "&nostate="),
        good.replace("&redirect_uri=", "&elsewhere="),
        "not an address".to_string(),
    ] {
        let began = catcher
            .begin(
                "main",
                "login-1",
                &address,
                &Whose::Desk {
                    redirect_uri: back.clone(),
                },
            )
            .await;
        assert!(began.is_err(), "{address}");
        assert!(catcher.lock().is_none());
    }
}

/// An agent's login on a desk elsewhere waits at a port and path of its own,
/// `localhost` for Claude Code; its return is caught on both addresses that
/// name is, by the same rules, and its Host is the one its address named.
#[tokio::test]
async fn an_agents_own_return_is_caught_at_its_own_path_on_both_loopbacks() {
    let _ports = PORTS.lock().await;
    let claude = |back: &str| {
        authorization(back, STATE).replacen("https://auth.example", "https://claude.com", 1)
    };
    let whose = &Whose::Agent {
        backend_id: "claude-acp".to_string(),
    };
    for address in ["127.0.0.1", "::1"] {
        let catcher = Catcher::default();
        let port = free_on_both();
        let back = format!("http://localhost:{port}/callback");
        let desk = &Whose::Desk {
            redirect_uri: back.clone(),
        };
        assert!(expected(&claude(&back), desk).is_err(), "no MCP server's");
        let began = catcher
            .begin("main", "login-1", &claude(&back), whose)
            .await;
        assert_eq!(began, Ok(Began::Ready));

        let target = format!("/callback?code={CODE}&state={STATE}");
        let elsewhere = visit(port, &target).await;
        assert!(elsewhere.starts_with("HTTP/1.1 404"), "Host: 127.0.0.1");
        let head = format!("GET {target} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n");
        let page = send_to(address, port, &head).await;
        assert!(page.starts_with("HTTP/1.1 200 OK\r\n"), "{page}");
        assert_eq!(
            caught(catcher.wait("login-1").await),
            format!("{back}?code={CODE}&state={STATE}")
        );
    }

    // Another program on either address would be sent the return: taken.
    let other = std::net::TcpListener::bind("[::1]:0").expect("a port");
    let port = other.local_addr().expect("its address").port();
    let catcher = Catcher::default();
    let back = format!("http://localhost:{port}/callback");
    let began = catcher
        .begin("main", "login-2", &claude(&back), whose)
        .await;
    assert_eq!(began, Ok(Began::Taken));
    // Another program's sign-in, though it returns to the same place.
    let began = catcher
        .begin("main", "login-3", &authorization(&back, STATE), whose)
        .await;
    assert!(began.is_err());
    assert!(catcher.lock().is_none());
}

/// A port nothing holds on either loopback address.
fn free_on_both() -> u16 {
    loop {
        let v4 = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = v4.local_addr().expect("its address").port();
        if std::net::TcpListener::bind(("::1", port)).is_ok() {
            return port;
        }
    }
}

#[tokio::test]
async fn wrong_state_is_404_and_keeps_listening() {
    let _ports = PORTS.lock().await;
    let catcher = Catcher::default();
    let port = catching(&catcher, "login-1", STATE);
    for state in ["another-state-0123456789", &STATE[..STATE.len() - 1], ""] {
        let answer = visit(
            port,
            &format!("/oauth/callback/linear?code={CODE}&state={state}"),
        )
        .await;
        assert_eq!(
            answer,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }
    let answer = visit(port, &format!("/oauth/callback/linear?code={CODE}")).await;
    assert!(answer.starts_with("HTTP/1.1 404 "));
    // Still listening, and the right return still comes through.
    let page = visit(
        port,
        &format!("/oauth/callback/linear?code={CODE}&state={STATE}"),
    )
    .await;
    assert!(page.starts_with("HTTP/1.1 200 OK"));
    caught(catcher.wait("login-1").await);
}

#[tokio::test]
async fn wrong_path_wrong_host_header_post_and_origin_are_404() {
    let _ports = PORTS.lock().await;
    let catcher = Catcher::default();
    let port = catching(&catcher, "login-1", STATE);
    let query = format!("code={CODE}&state={STATE}");
    let with = |request_line: String, headers: &str| format!("{request_line}\r\n{headers}\r\n\r\n");
    let host = format!("Host: 127.0.0.1:{port}");
    let get = format!("GET /oauth/callback/linear?{query} HTTP/1.1");
    for request in [
        with(format!("GET /oauth/callback/other?{query} HTTP/1.1"), &host),
        with(
            format!("GET /oauth/callback/linear/?{query} HTTP/1.1"),
            &host,
        ),
        with(
            format!("GET /oauth/callback/lineart?{query} HTTP/1.1"),
            &host,
        ),
        with(format!("GET /?{query} HTTP/1.1"), &host),
        with(
            format!("GET http://127.0.0.1:{port}/oauth/callback/linear?{query} HTTP/1.1"),
            &host,
        ),
        with(get.clone(), &format!("Host: localhost:{port}")),
        with(
            get.clone(),
            &format!("Host: 127.0.0.1:{}", port.wrapping_add(1)),
        ),
        with(get.clone(), "Host: 127.0.0.1"),
        with(get.clone(), "User-Agent: test"),
        with(get.clone(), &format!("{host}\r\n{host}")),
        with(
            format!("POST /oauth/callback/linear?{query} HTTP/1.1"),
            &host,
        ),
        with(
            format!("HEAD /oauth/callback/linear?{query} HTTP/1.1"),
            &host,
        ),
        with(
            get.clone(),
            &format!("{host}\r\nOrigin: https://evil.example"),
        ),
        with(get.clone(), &format!("{host}\r\nOrigin: null")),
        with(get.clone(), &format!("{host}\r\nSec-Fetch-Dest: iframe")),
        with(get.clone(), &format!("{host}\r\nSec-Fetch-Dest: empty")),
        // Neither a code nor an error, and a code given twice.
        with(
            format!("GET /oauth/callback/linear?state={STATE} HTTP/1.1"),
            &host,
        ),
        with(
            format!("GET /oauth/callback/linear?{query}&code=another HTTP/1.1"),
            &host,
        ),
        with(
            format!("GET /oauth/callback/linear?{query} HTTP/1.1"),
            &format!("{host}\r\nnot a header"),
        ),
    ] {
        let answer = send(port, &request).await;
        assert!(
            answer.starts_with("HTTP/1.1 404 Not Found\r\n"),
            "{request}: {answer}"
        );
    }
    let page = visit(port, &format!("/oauth/callback/linear?{query}")).await;
    assert!(page.starts_with("HTTP/1.1 200 OK"));
    caught(catcher.wait("login-1").await);
}

#[tokio::test]
async fn twenty_bad_requests_close_it() {
    let _ports = PORTS.lock().await;
    let catcher = Catcher::default();
    let port = catching(&catcher, "login-1", STATE);
    for _ in 0..BAD_REQUESTS {
        let answer = visit(port, "/oauth/callback/linear?code=guess&state=guess").await;
        assert!(answer.starts_with("HTTP/1.1 404 "));
    }
    assert!(closed(&catcher.wait("login-1").await));
    assert!(refused_at_connect(port).await);
    assert!(!listening::held(port));
}

#[tokio::test]
async fn forwards_only_code_state_iss_error() {
    let _ports = PORTS.lock().await;
    let catcher = Catcher::default();
    let port = catching(&catcher, "login-1", STATE);
    visit(
        port,
        &format!(
            "/oauth/callback/linear?scope=mcp&session_state=abc&iss=https%3A%2F%2Fauth.example%2Fas&code=a%2Bb%20c%2F%3D&extra=1&state={STATE}"
        ),
    )
    .await;
    assert_eq!(
        caught(catcher.wait("login-1").await),
        format!(
            "{}?code=a%2Bb+c%2F%3D&state={STATE}&iss=https%3A%2F%2Fauth.example%2Fas",
            redirect(port)
        )
    );

    // A refusal at the provider comes back as one too, for the desk to say.
    let port = catching(&catcher, "login-2", STATE);
    visit(
        port,
        &format!(
            "/oauth/callback/linear?error=access_denied&error_description=No+thanks&state={STATE}"
        ),
    )
    .await;
    assert_eq!(
        caught(catcher.wait("login-2").await),
        format!("{}?state={STATE}&error=access_denied", redirect(port))
    );
}

#[tokio::test]
async fn second_begin_ends_the_first() {
    let _ports = PORTS.lock().await;
    let catcher = Arc::new(Catcher::default());
    let port = catching(&catcher, "login-1", STATE);
    let first = tokio::spawn({
        let catcher = catcher.clone();
        async move { catcher.wait("login-1").await }
    });
    // Signing in again to the same server: the same port, a new state.
    let state = "the-second-state-0123456789";
    let back = redirect(port);
    let began = catcher
        .begin(
            "main",
            "login-2",
            &authorization(&back, state),
            &Whose::Desk {
                redirect_uri: back.clone(),
            },
        )
        .await;
    assert!(closed(&first.await.expect("the first wait")));
    // As for `refused_at_connect`: a fork elsewhere in this binary may hold
    // the first catcher's socket a moment longer, and the port reads taken.
    let deadline = std::time::Instant::now() + SETTLE;
    let mut began = began;
    while began == Ok(Began::Taken) && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
        began = catcher
            .begin(
                "main",
                "login-2",
                &authorization(&back, state),
                &Whose::Desk {
                    redirect_uri: back.clone(),
                },
            )
            .await;
    }
    assert_eq!(began, Ok(Began::Ready));
    assert!(closed(&catcher.wait("login-1").await));

    let stale = visit(
        port,
        &format!("/oauth/callback/linear?code={CODE}&state={STATE}"),
    )
    .await;
    assert!(
        stale.starts_with("HTTP/1.1 404 "),
        "the first sign-in's return is not this one"
    );
    visit(
        port,
        &format!("/oauth/callback/linear?code={CODE}&state={state}"),
    )
    .await;
    assert_eq!(
        caught(catcher.wait("login-2").await),
        format!("{back}?code={CODE}&state={state}")
    );
}

/// Cancelling, and the window that began it going away, end it the same way.
#[tokio::test]
async fn a_cancel_or_its_window_going_ends_it() {
    let _ports = PORTS.lock().await;
    let catcher = Catcher::default();
    let port = catching(&catcher, "login-1", STATE);
    catcher.cancel("another-login");
    catcher.window_gone("chat-x");
    assert!(listening::held(port), "nothing of its own was ended");
    catcher.cancel("login-1");
    assert!(closed(&catcher.wait("login-1").await));
    assert!(refused_at_connect(port).await);

    let port = catching(&catcher, "login-2", STATE);
    catcher.window_gone("main");
    assert!(closed(&catcher.wait("login-2").await));
    assert!(!listening::held(port));
}

#[tokio::test(start_paused = true)]
async fn times_out_and_releases_the_port() {
    let _ports = PORTS.lock().await;
    let catcher = Catcher::default();
    let port = catching(&catcher, "login-1", STATE);
    let began = Instant::now();
    assert!(matches!(catcher.wait("login-1").await, Outcome::Timeout));
    assert!(began.elapsed() >= LIFETIME);
    assert!(!listening::held(port));
    tokio::time::resume();
    assert!(refused_at_connect(port).await, "the port is free again");
}

#[tokio::test]
async fn logs_and_errors_hold_no_address_code_or_state() {
    let _ports = PORTS.lock().await;
    // Every road through: caught, taken, refused, closed.
    let catcher = Catcher::default();
    let port = catching(&catcher, "login-1", STATE);
    visit(
        port,
        &format!("/oauth/callback/linear?code={CODE}&state={STATE}"),
    )
    .await;
    let _ = catcher.wait("login-1").await;
    let mut said_about = vec![port.to_string(), CODE.to_string(), STATE.to_string()];

    let other = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let taken = other.local_addr().expect("its address").port();
    let back = redirect(taken);
    let _ = catcher
        .begin(
            "main",
            "login-2",
            &authorization(&back, STATE),
            &Whose::Desk {
                redirect_uri: back.clone(),
            },
        )
        .await;
    said_about.push(taken.to_string());

    let mut errors = Vec::new();
    for (address, to) in [
        (
            authorization(&back, STATE),
            "http://localhost:41779/oauth/callback/x".to_string(),
        ),
        (authorization(&back, "short-state"), back.clone()),
        (authorization(&redirect(41779), STATE), back.clone()),
    ] {
        errors.push(
            catcher
                .begin(
                    "main",
                    "login-3",
                    &address,
                    &Whose::Desk {
                        redirect_uri: to.clone(),
                    },
                )
                .await
                .expect_err("refused"),
        );
    }
    said_about.push("41779".to_string());
    let dir = tempfile::tempdir().expect("scratch");
    let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
    errors.push(may_begin(&host, "a-desk-named-41779").expect_err("not paired"));

    let port = catching(&catcher, "login-4", STATE);
    catcher.cancel("login-4");
    let _ = catcher.wait("login-4").await;
    said_about.push(port.to_string());

    for error in &errors {
        for secret in &said_about {
            assert!(!error.contains(secret.as_str()), "{error}");
        }
        assert!(
            !error.contains("127.0.0.1") && !error.contains("callback"),
            "{error}"
        );
    }
    let words = ["bound", "taken", "caught", "timeout", "closed"];
    let said = SAID.lock().unwrap_or_else(PoisonError::into_inner).clone();
    for line in ["bound", "taken", "caught", "closed"] {
        assert!(said.contains(&line), "{line} was never said");
    }
    assert!(said.iter().all(|line| words.contains(line)), "{said:?}");

    // And there is no other way to the log than `say`, and nothing that
    // holds an address or a state can be printed with `{:?}`.
    let source = include_str!("../signin_return.rs").replace("\r\n", "\n");
    assert_eq!(source.matches("eprintln!(").count(), 1);
    assert_eq!(
        source.matches("println!(").count(),
        1,
        "only the one in `say`"
    );
    for other in ["dbg!(", "tracing::", "log::", "{:?}", ":?}"] {
        assert!(!source.contains(other), "{other}");
    }
    for item in ["enum Outcome", "struct Live", "struct Catcher"] {
        let (before, _) = source.split_once(item).expect("the item");
        let attributes = before.rsplit_once("\n\n").map_or(before, |(_, last)| last);
        let derives = attributes
            .lines()
            .filter(|line| line.starts_with("#[derive("));
        assert!(
            derives.into_iter().all(|line| !line.contains("Debug")),
            "{item} is Debug"
        );
    }
}

#[test]
fn only_a_remote_desk_in_the_registry_may_begin() {
    let dir = tempfile::tempdir().expect("scratch");
    let desk = |id: &str| json!({"deskId": id, "name": "Studio", "url": "https://studio.example:9443", "deskKey": "k"});
    std::fs::write(
        dir.path().join("desks.json"),
        json!([desk("studio"), desk("moved")]).to_string(),
    )
    .expect("the registry");
    // A server kept as a relay only is not a desk.
    std::fs::write(
        dir.path().join("relays.json"),
        json!([desk("moved")]).to_string(),
    )
    .expect("the relays");
    let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
    assert!(may_begin(&host, "studio").is_ok());
    for other in ["local", "moved", "lab", "", "Studio", "studio "] {
        assert!(may_begin(&host, other).is_err(), "{other}");
    }
}
