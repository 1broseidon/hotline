//! A signed request and the login under it: what a revocation, or another
//! account, does to an attempt still to be made.

use super::*;
use crate::providers::chatgpt::socket::tests::{Reply, WsStub};
use crate::providers::rig_login;
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A ChatGPT sign-in on a desk of its own, its token live for an hour and
/// kept in memory.
struct SignedIn {
    _root: tempfile::TempDir,
    vault: crate::vault::Vault,
    id: String,
    dir: PathBuf,
}

fn signed_in() -> SignedIn {
    let root = tempfile::tempdir().unwrap();
    let log = crate::log::Log::open(root.path());
    let vault = crate::vault::Vault::open_with_store(
        root.path(),
        log,
        Arc::new(crate::credentials::MemoryStore::default()),
    )
    .unwrap();
    let (id, dir) = vault.begin_login().unwrap();
    let expires = chrono::Utc::now().timestamp() + 3600;
    let claims = json!({"exp": expires,
        "https://api.openai.com/auth": {"chatgpt_account_id": "account-1"}});
    let access = format!(
        "e30.{}.signature",
        BASE64_URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let record = json!({"access_token": access, "refresh_token": "refresh-1",
        "id_token": null, "expires_at": expires, "account_id": "account-1"});
    std::fs::write(
        dir.join(rig_login::CHATGPT_RECORD),
        record.to_string().as_bytes(),
    )
    .unwrap();
    vault.finish_login(&id, "openai-codex", "ChatGPT").unwrap();
    SignedIn {
        _root: root,
        vault,
        id,
        dir,
    }
}

/// A server that answers nothing and counts every connection made to it:
/// the HTTP route, for a test in which it must never be reached.
async fn counting() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let reached = Arc::new(AtomicUsize::new(0));
    let counted = reached.clone();
    let server = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((tcp, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            held.push(tcp);
        }
    });
    (url, reached, server)
}

fn responses_request(base: &str) -> http::Request<Bytes> {
    let body = json!({"model": "gpt-test", "stream": true, "store": false,
        "input": [{"type": "message", "role": "user",
            "content": [{"type": "input_text", "text": "Hi."}]}]});
    http::Request::post(format!("{base}/responses"))
        .header("content-type", "application/json")
        .body(Bytes::from(body.to_string()))
        .unwrap()
}

async fn soon(done: impl Fn() -> bool) -> bool {
    for _ in 0..200 {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    done()
}

/// A login revoked while its request waits for the first event ends the
/// request there: the connection opened with it closes, and neither the
/// socket nor HTTP is sent anything more, then or on the turn's next
/// request.
#[tokio::test]
async fn a_login_revoked_while_its_request_waits_sends_nothing_more() {
    let account = signed_in();
    let ws = WsStub::serve(vec![Reply::Silence]).await;
    let (http, reached, server) = counting().await;
    let socket = Arc::new(Socket::at(&ws.url));
    let outgoing =
        Outgoing::signed(rig_login::chatgpt(&account.dir), std::convert::identity).unwrap();
    let transport =
        Transport::new(outgoing, None, Some(socket.clone()), Origins::Loopback).unwrap();
    let sending = tokio::spawn({
        let transport = transport.clone();
        let request = responses_request(&http);
        async move { transport.send_streaming(request).await }
    });
    assert!(
        soon(|| ws.messages().len() == 1).await,
        "the request went out"
    );
    assert_eq!(
        ws.handshakes()[0]["chatgpt-account-id"],
        "account-1",
        "signed for the account"
    );

    account.vault.revoke(&account.id).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), sending)
        .await
        .expect("the request ended when the login was revoked")
        .unwrap();
    let Err(error) = result else {
        panic!("a revoked request must fail");
    };
    assert!(error.to_string().contains(REVOKED), "{error}");
    assert!(soon(|| ws.closed() == 1).await, "its connection closed");
    assert!(soon(|| socket.pumps() == 0).await);

    // The turn's next request is refused before anything is sent.
    let again = transport.send_streaming(responses_request(&http)).await;
    assert!(again.is_err());
    assert_eq!(ws.messages().len(), 1, "nothing more over the socket");
    assert_eq!(ws.handshakes().len(), 1, "no other connection");
    assert_eq!(reached.load(Ordering::SeqCst), 0, "nothing over HTTP");
    server.abort();
}

/// An attempt after the first goes on the account the turn's first request
/// went on, or not at all, whichever request of the turn it is.
#[tokio::test]
async fn a_later_attempt_never_goes_on_another_account() {
    let account = signed_in();
    let outgoing =
        Outgoing::signed(rig_login::chatgpt(&account.dir), std::convert::identity).unwrap();
    let pin = Arc::new(OnceLock::new());
    let signer = Signer::new(&outgoing, responses_request("http://127.0.0.1:9"), &pin);
    let first = signer.sign().await.unwrap();
    assert_eq!(first.headers()[ACCOUNT], "account-1");
    assert!(signer.sign().await.is_ok(), "the same account again");

    let elsewhere = Arc::new(OnceLock::new());
    elsewhere
        .set(Some(http::HeaderValue::from_static("account-0")))
        .unwrap();
    let later = Signer::new(
        &outgoing,
        responses_request("http://127.0.0.1:9"),
        &elsewhere,
    );
    let error = later.sign().await.unwrap_err();
    assert!(error.to_string().contains(ACCOUNT_CHANGED), "{error}");
}

/// A turn's proxy decision is its own HTTP client's: a session whose
/// connection opened straight to the server sends the next turn's request
/// over HTTP once a proxy applies, and lets the old connection go.
#[tokio::test]
async fn a_proxy_that_applies_later_retires_the_direct_connection() {
    let ws = WsStub::serve(vec![Reply::Events(
        crate::providers::chatgpt::socket::tests::reply("resp_1", &[], 0),
    )])
    .await;
    let (http, reached, server) = counting().await;
    let socket = Arc::new(Socket::at(&ws.url));
    let turn = |proxies: hyper_util::client::proxy::matcher::Matcher| {
        let outgoing = Outgoing::mended(std::convert::identity)
            .unwrap()
            .with_proxies(proxies);
        Transport::new(outgoing, None, Some(socket.clone()), Origins::Loopback).unwrap()
    };
    let direct = turn(hyper_util::client::proxy::matcher::Matcher::builder().build());
    let mut body = direct
        .send_streaming(responses_request(&http))
        .await
        .unwrap()
        .into_body();
    while body.next().await.is_some() {}
    assert_eq!(
        ws.messages().len(),
        1,
        "the first turn went over the socket"
    );

    let proxied = turn(
        hyper_util::client::proxy::matcher::Matcher::builder()
            .all("http://127.0.0.1:9".to_string())
            .build(),
    );
    let sending = tokio::spawn(async move {
        let _ = proxied.send_streaming(responses_request(&http)).await;
    });
    assert!(
        soon(|| reached.load(Ordering::SeqCst) == 1).await,
        "over HTTP"
    );
    assert!(
        soon(|| ws.closed() == 1).await,
        "the direct connection let go"
    );
    assert_eq!(ws.messages().len(), 1, "nothing more over the socket");
    assert_eq!(socket.pumps(), 0);
    sending.abort();
    server.abort();
}

/// A request addressed anywhere but the provider is refused before it is
/// signed, over either transport: a socket refusing it never means HTTP
/// takes it there.
#[tokio::test]
async fn a_request_to_another_address_is_refused_before_it_is_signed() {
    let (http, reached, server) = counting().await;
    for socket in [None, Some(Arc::new(Socket::default()))] {
        let outgoing = Outgoing::mended(std::convert::identity).unwrap();
        let transport = Transport::new(outgoing, None, socket, Origins::ChatGpt).unwrap();
        let Err(error) = transport.send_streaming(responses_request(&http)).await else {
            panic!("a streamed request elsewhere is refused");
        };
        assert!(error.to_string().contains(NOT_THE_PROVIDER), "{error}");
        let Err(error) = transport.send::<_, Bytes>(responses_request(&http)).await else {
            panic!("a request elsewhere is refused");
        };
        assert!(error.to_string().contains(NOT_THE_PROVIDER), "{error}");
    }
    assert_eq!(reached.load(Ordering::SeqCst), 0, "nothing was sent");
    server.abort();
}

/// An HTTP server that takes a request, answers its head and one event,
/// and then sends nothing more; or, `silent`, answers nothing at all.
async fn stalling(silent: bool) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let reached = Arc::new(AtomicUsize::new(0));
    let counted = reached.clone();
    let server = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((mut tcp, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            let mut request = vec![0; 64 * 1024];
            let _ = tcp.read(&mut request).await;
            if !silent {
                let event = "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"r\"}}\n\n";
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{event}\r\n",
                    event.len()
                );
                let _ = tcp.write_all(head.as_bytes()).await;
            }
            held.push(tcp);
        }
    });
    (url, reached, server)
}

/// Over HTTP too, a revoked login lets its request go: one still waiting
/// for the server's answer, and a reply already streaming, end at once.
#[tokio::test]
async fn a_revoked_login_ends_its_http_request_and_reply() {
    let account = signed_in();
    let transport = || {
        let outgoing =
            Outgoing::signed(rig_login::chatgpt(&account.dir), std::convert::identity).unwrap();
        Transport::new(outgoing, None, None, Origins::Loopback).unwrap()
    };
    let (streaming, _, server) = stalling(false).await;
    let mut body = transport()
        .send_streaming(responses_request(&streaming))
        .await
        .unwrap()
        .into_body();
    let first = body.next().await.unwrap().unwrap();
    assert!(
        std::str::from_utf8(&first)
            .unwrap()
            .contains("response.created")
    );

    let (silent, reached, quiet) = stalling(true).await;
    let waiting = tokio::spawn({
        let transport = transport();
        async move {
            transport
                .send_streaming(responses_request(&silent))
                .await
                .map(drop)
        }
    });
    assert!(soon(|| reached.load(Ordering::SeqCst) == 1).await);

    account.vault.revoke(&account.id).unwrap();
    let next = tokio::time::timeout(Duration::from_secs(5), body.next())
        .await
        .expect("the reply ended when the login was revoked");
    let error = next.unwrap().unwrap_err();
    assert!(error.to_string().contains(REVOKED), "{error}");
    let waited = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .expect("the request ended when the login was revoked")
        .unwrap();
    assert!(waited.unwrap_err().to_string().contains(REVOKED));
    server.abort();
    quiet.abort();
}

/// An HTTP server that answers a request's head, promising a body of 100
/// bytes, and sends 10 of them.
async fn half_body() -> (String, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((mut tcp, _)) = listener.accept().await {
            let mut request = vec![0; 64 * 1024];
            let _ = tcp.read(&mut request).await;
            let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n{\"id\":\"r\",";
            let _ = tcp.write_all(head.as_bytes()).await;
            held.push(tcp);
        }
    });
    (url, server)
}

/// A single answer's body is read after its head: a revocation between
/// the two ends the body at once, as a sign-in gone, not tried again.
#[tokio::test]
async fn a_revocation_after_the_head_ends_a_single_answers_body() {
    let account = signed_in();
    let (http, server) = half_body().await;
    let outgoing = Outgoing::signed(rig_login::chatgpt(&account.dir), std::convert::identity)
        .unwrap()
        .requiring_account();
    let transport = Transport::new(outgoing, None, None, Origins::Loopback).unwrap();
    let response = transport
        .send::<_, Bytes>(responses_request(&http))
        .await
        .map_err(|error| error.to_string())
        .unwrap();
    account.vault.revoke(&account.id).unwrap();
    let body = tokio::time::timeout(Duration::from_secs(5), response.into_body())
        .await
        .expect("the body ended when the login was revoked");
    let Err(error) = body else {
        panic!("a revoked body is an error");
    };
    assert!(error.to_string().contains(REVOKED), "{error}");
    let failure = crate::driver::failure::Failure::provider(
        rig::ProviderError::from_transport_error(error),
        "request",
    );
    assert_eq!(failure.kind, crate::driver::failure::Kind::AccountGone);
    assert!(failure.retry_delay(0).is_none());
    server.abort();
}

/// The event a socket's reply read ahead is not handed on once the login
/// is revoked: the first thing read is the revocation.
#[tokio::test]
async fn a_revocation_ends_a_reply_before_its_first_event() {
    let account = signed_in();
    let ws = WsStub::serve(vec![Reply::Events(
        crate::providers::chatgpt::socket::tests::reply("resp_1", &[], 0),
    )])
    .await;
    let socket = Arc::new(Socket::at(&ws.url));
    let outgoing = Outgoing::signed(rig_login::chatgpt(&account.dir), std::convert::identity)
        .unwrap()
        .requiring_account();
    let transport = Transport::new(outgoing, None, Some(socket), Origins::Loopback).unwrap();
    let response = transport
        .send_streaming(responses_request("http://127.0.0.1:9"))
        .await
        .map_err(|error| error.to_string())
        .unwrap();
    account.vault.revoke(&account.id).unwrap();
    let mut body = response.into_body();
    let first = body.next().await.expect("an item");
    let Err(error) = first else {
        panic!("the read-ahead event must not be handed on");
    };
    assert!(error.to_string().contains(REVOKED), "{error}");
    assert!(body.next().await.is_none());
}
