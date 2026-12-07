//! A ChatGPT sign-in signing a turn's requests: the account it must name,
//! a refresh that keeps it, and a revocation while a refresh is under way.

use super::*;
use crate::providers::chatgpt::socket::tests::WsStub;
use crate::providers::chatgpt::socket::{Origins, Socket};
use crate::providers::chatgpt::transport::{REVOKED, Signer, Transport};
use crate::providers::outgoing::Outgoing;
use std::sync::OnceLock;

fn responses_request(base: &str) -> http::Request<Bytes> {
    let body = json!({"model": "gpt-test", "stream": true, "store": false, "input": []});
    http::Request::post(format!("{base}/responses"))
        .body(Bytes::from(body.to_string()))
        .unwrap()
}

/// A server that answers nothing and counts the connections made to it.
async fn silent() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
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

async fn soon(done: impl Fn() -> bool) -> bool {
    for _ in 0..200 {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    done()
}

/// A ChatGPT sign-in whose tokens name no account sends nothing, over the
/// socket or HTTP: the turn ends with a plain sign-in failure, not tried
/// again.
#[tokio::test]
async fn a_chatgpt_sign_in_without_its_account_sends_nothing() {
    let dir = LoginDir::new(Arc::new(crate::credentials::MemoryStore::default()));
    let expires = chrono::Utc::now().timestamp() + 3600;
    let claims = BASE64_URL_SAFE_NO_PAD.encode(json!({"exp": expires}).to_string());
    let record = json!({"access_token": format!("e30.{claims}.no-account"),
        "refresh_token": "refresh-1", "id_token": null, "expires_at": expires});
    std::fs::write(dir.path().join(CHATGPT_RECORD), record.to_string()).unwrap();
    let ws = WsStub::serve(Vec::new()).await;
    let (http, reached, server) = silent().await;
    let outgoing = Outgoing::signed(chatgpt(dir.path()), std::convert::identity)
        .unwrap()
        .requiring_account();
    let transport = Transport::new(
        outgoing,
        None,
        Some(Arc::new(Socket::at(&ws.url))),
        Origins::Loopback,
    )
    .unwrap();
    let Err(error) = transport.send_streaming(responses_request(&http)).await else {
        panic!("a sign-in with no account sends nothing");
    };
    assert!(
        error
            .to_string()
            .contains(crate::driver::failure::NO_ACCOUNT),
        "{error}"
    );
    let failure = crate::driver::failure::Failure::provider(
        rig::ProviderError::from_transport_error(error),
        "request",
    );
    assert_eq!(failure.kind, crate::driver::failure::Kind::Auth);
    assert!(failure.retry_delay(0).is_none());
    assert!(ws.handshakes().is_empty(), "nothing over the socket");
    assert_eq!(reached.load(Ordering::SeqCst), 0, "nothing over HTTP");
    server.abort();
}

/// A token refreshed part-way through a turn is a new bearer on the same
/// account: the turn's requests go on, pinned to that account.
#[tokio::test]
async fn a_refreshed_token_on_the_same_account_still_goes() {
    let auth = AuthServer::serve().await;
    let dir = LoginDir::new(Arc::new(crate::credentials::MemoryStore::default()));
    // Live for now; inside Rig's minute of refresh margin in a few seconds.
    let lifetime = 63;
    chatgpt_0_42(
        dir.path(),
        &access_token("access-1", lifetime),
        chrono::Utc::now().timestamp() + lifetime,
    );
    let outgoing = Outgoing::signed(chatgpt(dir.path()), std::convert::identity)
        .unwrap()
        .requiring_account()
        .with_auth_http(rig::http_client::DynHttpClient::new(auth.http()));
    let pin = Arc::new(OnceLock::new());
    let first = Signer::new(&outgoing, responses_request("http://127.0.0.1:9"), &pin)
        .sign()
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    let later = Signer::new(&outgoing, responses_request("http://127.0.0.1:9"), &pin)
        .sign()
        .await
        .unwrap();
    assert_eq!(auth.refreshes.load(Ordering::SeqCst), 1, "it refreshed");
    assert_ne!(
        first.headers()[http::header::AUTHORIZATION],
        later.headers()[http::header::AUTHORIZATION],
        "a new bearer"
    );
    assert_eq!(first.headers()["chatgpt-account-id"], "account-1");
    assert_eq!(later.headers()["chatgpt-account-id"], "account-1");
}

/// A login revoked while its token is being refreshed ends the request at
/// once, whatever the refresh is waiting on.
#[tokio::test]
async fn a_revocation_ends_a_refresh_under_way() {
    let (auth, reached, server) = silent().await;
    let dir = LoginDir::new(Arc::new(crate::credentials::MemoryStore::default()));
    let expired = chrono::Utc::now().timestamp() - 10;
    chatgpt_0_42(dir.path(), &access_token("access-1", -10), expired);
    let outgoing = Outgoing::signed(chatgpt(dir.path()), std::convert::identity)
        .unwrap()
        .requiring_account()
        .with_auth_http(rig::http_client::DynHttpClient::new(ToStub {
            base: auth,
            http: ReqwestClient::default(),
        }));
    let signing = tokio::spawn(async move {
        Signer::new(
            &outgoing,
            responses_request("http://127.0.0.1:9"),
            &Arc::default(),
        )
        .sign()
        .await
        .map(drop)
    });
    assert!(
        soon(|| reached.load(Ordering::SeqCst) == 1).await,
        "the refresh is under way"
    );
    forget(dir.path());
    let signed = tokio::time::timeout(Duration::from_secs(5), signing)
        .await
        .expect("the refresh ended when the login was revoked")
        .unwrap();
    let error = signed.unwrap_err();
    assert!(error.to_string().contains(REVOKED), "{error}");
    server.abort();
}
