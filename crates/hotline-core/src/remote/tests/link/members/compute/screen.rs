//! A Space computer's screen and files across a real encrypted link. The
//! container is a loopback peer that speaks the viewer's protocol on `/ws`
//! and the file door on `/files`, beside the MCP endpoint, on one port as
//! a real computer serves them.
use super::*;
use crate::remote::{ScreenFrame, ScreenViewer};
use crate::session::files::Source;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use tokio::net::{TcpListener, TcpStream};

const HOME: &str = "/home/agent";
const WAITING: &str = "Waiting for the assigned desk to reconnect. Its computer will stay there.";

#[derive(Clone)]
enum Shown {
    Text(String),
    Binary(Arc<[u8]>),
}

pub(super) struct Container {
    /// Every text message a viewer's socket brought, in order.
    heard: Mutex<Vec<String>>,
    files: Mutex<HashMap<String, Vec<u8>>>,
    shown: tokio::sync::broadcast::Sender<Shown>,
    /// Messages written to viewers' sockets so far.
    sent: AtomicUsize,
    viewers: AtomicUsize,
}

impl Container {
    fn show(&self, frame: Vec<u8>) {
        let _ = self.shown.send(Shown::Binary(Arc::from(frame)));
    }

    fn heard(&self) -> Vec<String> {
        self.heard.lock().unwrap().clone()
    }

    fn put(&self, path: &str, bytes: Vec<u8>) {
        self.files.lock().unwrap().insert(path.into(), bytes);
    }
}

/// What `?path=` names.
struct Asked {
    path: String,
}

fn asked(uri: &axum::http::Uri) -> Asked {
    let path = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .find(|(key, _)| key == "path")
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default();
    Asked { path }
}

/// What the container answers a call of its `answer` tool: exactly `size`
/// bytes of MCP, as JSON or as one event of a stream. No two stretches of
/// it are alike, so a part out of place cannot pass for the whole.
pub(super) fn canned(id: &Value, size: usize, events: bool) -> Vec<u8> {
    let head = format!(
        r#"{}{{"jsonrpc":"2.0","id":{id},"result":{{"content":[{{"type":"text","text":""#,
        if events { "event: message\ndata: " } else { "" }
    );
    let tail = if events { "\"}]}}\n\n" } else { "\"}]}}" };
    let mut answer = head.into_bytes();
    let fill = size - answer.len() - tail.len();
    answer.extend((0..fill).map(|n| b'a' + ((n / 7 + n / 1021 + n / 65_521) % 26) as u8));
    answer.extend_from_slice(tail.as_bytes());
    answer
}

/// What a real computer answers its `browser` tool asked for a screenshot.
pub(super) fn unknown_action(id: &Value) -> Vec<u8> {
    json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":
        "browser: unknown action \"screenshot\" (one of: [\"open\", \"snapshot\"])"}],"isError":true}})
    .to_string()
    .into_bytes()
}

fn refused(reason: &str) -> axum::response::Response {
    use axum::response::IntoResponse;
    (
        axum::http::StatusCode::BAD_REQUEST,
        json!({"error":reason}).to_string(),
    )
        .into_response()
}

/// The fake runtime of `desk` and the one computer it can start.
pub(super) async fn container(desk: &Linked) -> (tokio::task::JoinHandle<()>, Arc<Container>) {
    use axum::http::Uri;
    use axum::response::IntoResponse;
    let front = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let back = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let behind = back.local_addr().unwrap().port();
    let dir = desk.root.path();
    fixtures::fake_runtime(dir, front.local_addr().unwrap().port());
    let script = fs::read_to_string(dir.join("docker")).unwrap().replace(
        "info) echo '[]'",
        r#"info) echo '{"NCPU":4,"MemTotal":8589934592}'"#,
    );
    fixtures::write_script(dir, "docker", &script);
    fs::write(dir.join("state"), "absent").unwrap();
    desk.remote
        .install_host_runtime(Computer::with_path(dir.as_os_str()));
    let token = dir.join("state.envtoken");
    let (tools, _) = crate::computer::guide::fake::serve_taking(Some("0.13.0")).await;
    let container = Arc::new(Container {
        heard: Mutex::default(),
        files: Mutex::default(),
        shown: tokio::sync::broadcast::channel(1024).0,
        sent: AtomicUsize::new(0),
        viewers: AtomicUsize::new(0),
    });
    let bearer = {
        let token = token.clone();
        move |headers: &HeaderMap| {
            assert_eq!(
                headers["authorization"].to_str().unwrap(),
                format!("Bearer {}", fs::read_to_string(&token).unwrap())
            );
            assert!(headers.get("x-private").is_none());
        }
    };
    let (mcp, list, download, upload) = (
        bearer.clone(),
        bearer.clone(),
        bearer.clone(),
        bearer.clone(),
    );
    let (listed, taken, given) = (container.clone(), container.clone(), container.clone());
    let app = axum::Router::new()
        .route("/health", axum::routing::get(|| async { "OK" }))
        .route(
            "/mcp",
            axum::routing::post(move |headers: HeaderMap, body: String| async move {
                mcp(&headers);
                let value: Value = serde_json::from_str(&body).unwrap();
                let json = [(axum::http::header::CONTENT_TYPE, "application/json")];
                if value["method"] == "tools/list" && headers.get("mcp-session-id").is_none() {
                    let listed = json!({"jsonrpc":"2.0","id":value["id"],"result":{"tools":[]}});
                    return (json, listed.to_string()).into_response();
                }
                let asked = &value["params"]["arguments"];
                if value["method"] == "tools/call" && value["params"]["name"] == "answer" {
                    let events = asked["events"] == true;
                    let kind = if events {
                        "text/event-stream"
                    } else {
                        "application/json"
                    };
                    let size = asked["size"].as_u64().unwrap() as usize;
                    return (
                        [(axum::http::header::CONTENT_TYPE, kind)],
                        canned(&value["id"], size, events),
                    )
                        .into_response();
                }
                if value["method"] == "tools/call" && value["params"]["name"] == "browser" {
                    return (json, unknown_action(&value["id"])).into_response();
                }
                // `capture` is answered by the computer the desk's own
                // tests grant, which speaks MCP whole.
                let mut request = reqwest::Client::new()
                    .post(format!("http://127.0.0.1:{tools}/mcp"))
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .header("authorization", headers["authorization"].clone())
                    .body(body);
                for key in ["mcp-session-id", "mcp-protocol-version"] {
                    if let Some(value) = headers.get(key) {
                        request = request.header(key, value.clone());
                    }
                }
                let reply = request.send().await.unwrap();
                let mut answer = axum::response::Response::builder().status(reply.status());
                for key in ["content-type", "mcp-session-id"] {
                    if let Some(value) = reply.headers().get(key) {
                        answer = answer.header(key, value.clone());
                    }
                }
                answer
                    .body(axum::body::Body::from(reply.bytes().await.unwrap()))
                    .unwrap()
            }),
        )
        .route(
            "/files",
            axum::routing::get(move |headers: HeaderMap, uri: Uri| async move {
                list(&headers);
                let asked = asked(&uri);
                if asked.path != HOME && !asked.path.starts_with("/home/agent/") {
                    return refused("path must be under /home/agent/.");
                }
                let entries: Vec<Value> = listed
                    .files
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(path, _)| path.rsplit_once('/').map(|p| p.0) == Some(&asked.path))
                    .map(|(path, bytes)| {
                        json!({"name":path.rsplit('/').next(),"is_dir":false,"size":bytes.len()})
                    })
                    .collect();
                (
                    [("x-hotline-upload-create-only", "1")],
                    json!({"path":asked.path,"home":HOME,"entries":entries}).to_string(),
                )
                    .into_response()
            })
            .post(
                move |headers: HeaderMap, uri: Uri, body: bytes::Bytes| async move {
                    upload(&headers);
                    let asked = asked(&uri);
                    if !asked.path.starts_with("/home/agent/") {
                        return refused("path must be under /home/agent/.");
                    }
                    let size = body.len();
                    taken.put(&asked.path, body.to_vec());
                    json!({"path":asked.path,"bytes":size})
                        .to_string()
                        .into_response()
                },
            ),
        )
        .route(
            "/files/download",
            axum::routing::get(move |headers: HeaderMap, uri: Uri| async move {
                download(&headers);
                let asked = asked(&uri);
                match given.files.lock().unwrap().get(&asked.path) {
                    Some(bytes) => bytes.clone().into_response(),
                    None => refused("path must be under /home/agent/."),
                }
            }),
        )
        .layer(axum::extract::DefaultBodyLimit::disable());
    let seen = container.clone();
    let task = tokio::spawn(async move {
        let mut serving = tokio::task::JoinSet::new();
        serving.spawn(async move { axum::serve(back, app).await.unwrap() });
        loop {
            let (stream, _) = front.accept().await.unwrap();
            serving.spawn(connection(stream, behind, seen.clone(), token.clone()));
        }
    });
    (task, container)
}

/// `/ws` is the viewer's socket; everything else is HTTP, served behind.
async fn connection(
    mut stream: TcpStream,
    behind: u16,
    container: Arc<Container>,
    token: std::path::PathBuf,
) {
    let mut head = [0u8; 7];
    loop {
        match stream.peek(&mut head).await {
            Ok(7) => break,
            Ok(0) | Err(_) => return,
            Ok(_) => tokio::time::sleep(Duration::from_millis(1)).await,
        }
    }
    if &head != b"GET /ws" {
        let Ok(mut to) = TcpStream::connect(("127.0.0.1", behind)).await else {
            return;
        };
        let _ = tokio::io::copy_bidirectional(&mut stream, &mut to).await;
        return;
    }
    let expected = format!("token={}", fs::read_to_string(&token).unwrap());
    #[expect(
        clippy::result_large_err,
        reason = "the handshake callback's own signature"
    )]
    let checked =
        |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
         response: tokio_tungstenite::tungstenite::handshake::server::Response| {
            assert_eq!(request.uri().path(), "/ws");
            assert_eq!(request.uri().query(), Some(expected.as_str()));
            Ok(response)
        };
    let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(stream, checked).await else {
        return;
    };
    let mut shown = container.shown.subscribe();
    container.viewers.fetch_add(1, SeqCst);
    loop {
        tokio::select! {
            frame = shown.recv() => {
                let message = match frame {
                    Ok(Shown::Text(text)) => Message::text(text),
                    Ok(Shown::Binary(bytes)) => Message::binary(bytes.to_vec()),
                    Err(_) => break,
                };
                if socket.send(message).await.is_err() {
                    break;
                }
                container.sent.fetch_add(1, SeqCst);
            }
            message = socket.next() => match message {
                Some(Ok(Message::Text(text))) => container.heard.lock().unwrap().push(text.to_string()),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => break,
            },
        }
    }
    container.viewers.fetch_sub(1, SeqCst);
}

/// Home's teammate Ada with her computer running on the paired server.
pub(super) struct Trial {
    pub(super) home: Linked,
    pub(super) host: Linked,
    pub(super) me: HostPin,
    pub(super) pin: HostPin,
    pub(super) root: String,
    pub(super) ada: Persona,
    pub(super) work: String,
    pub(super) route: ComputeRoute,
    pub(super) runtime: tokio::task::JoinHandle<()>,
    container: Arc<Container>,
}

impl Trial {
    pub(super) async fn new() -> Self {
        let (home, host, me, pin, root) = pair().await;
        let (runtime, container) = container(&host).await;
        host.remote.offer_space(&root, true).await.unwrap();
        let (ada, work) = configure(&home, &root, Some(pin.clone())).await;
        let route = home.remote.computer_route(&ada, &work).await.unwrap();
        Self {
            home,
            host,
            me,
            pin,
            root,
            ada,
            work,
            route,
            runtime,
            container,
        }
    }

    async fn viewer(&self) -> ScreenViewer {
        let before = self.container.viewers.load(SeqCst);
        let viewer = self.home.remote.open_viewer("ada").await.unwrap();
        until("the container has the viewer's socket", || {
            self.container.viewers.load(SeqCst) == before + 1
        })
        .await;
        viewer
    }

    async fn refusal(&self) -> String {
        self.home.remote.open_viewer("ada").await.err().unwrap()
    }
}

async fn next(viewer: &mut ScreenViewer) -> ScreenFrame {
    tokio::time::timeout(ANSWER, viewer.frames.recv())
        .await
        .expect("a frame in time")
        .expect("an open screen")
}

async fn binary(viewer: &mut ScreenViewer) -> Vec<u8> {
    match next(viewer).await {
        ScreenFrame::Binary(bytes) => bytes,
        ScreenFrame::Text(text) => panic!("text where a frame was due: {text}"),
    }
}

async fn ended(viewer: &mut ScreenViewer) {
    tokio::time::timeout(ANSWER, async {
        while viewer.frames.recv().await.is_some() {}
    })
    .await
    .expect("the screen ends");
}

fn numbered(n: u32, size: usize) -> Vec<u8> {
    let mut frame = n.to_le_bytes().to_vec();
    frame.resize(size, n as u8);
    frame
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_sees_every_frame_in_order_and_drives_only_once_it_took_control() {
    let t = Trial::new().await;
    let mut viewer = t.viewer().await;
    // Small frames, and one larger than a link message.
    let shown: Vec<Vec<u8>> = (0..40)
        .map(|n| numbered(n, if n == 7 { 1_300_000 } else { 2000 + n as usize }))
        .collect();
    for frame in &shown {
        t.container.show(frame.clone());
    }
    for frame in &shown {
        assert!(binary(&mut viewer).await == *frame);
    }
    let state = r#"{"t":"state","holder":"none","running":0,"completed":0,"failed":0}"#;
    let _ = t.container.shown.send(Shown::Text(state.into()));
    assert!(matches!(next(&mut viewer).await, ScreenFrame::Text(text) if text == state));

    // Watching, nothing the viewer sends reaches the hands.
    let ping = |id: u32| json!({"t":"ping","id":id}).to_string();
    let moved = |x: u32| json!({"t":"move","x":x,"y":2}).to_string();
    let control = |take: bool| json!({"t":"control","take":take}).to_string();
    for text in [
        moved(1),
        r#"{"t":"key","key":"a","down":true}"#.into(),
        ping(1),
    ] {
        assert!(viewer.send(text));
    }
    until("the first ping", || t.container.heard().contains(&ping(1))).await;
    assert_eq!(t.container.heard(), [ping(1)]);
    for text in [
        control(true),
        moved(3),
        r#"{"t":"paste","text":"é\"\n"}"#.into(),
        ping(2),
    ] {
        assert!(viewer.send(text));
    }
    until("the second ping", || t.container.heard().contains(&ping(2))).await;
    assert_eq!(
        t.container.heard()[1..],
        [
            control(true),
            moved(3),
            r#"{"t":"paste","text":"é\"\n"}"#.into(),
            ping(2)
        ]
    );
    // Given back, it is watching again.
    for text in [control(false), moved(9), ping(3)] {
        assert!(viewer.send(text));
    }
    until("the third ping", || t.container.heard().contains(&ping(3))).await;
    assert_eq!(t.container.heard()[5..], [control(false), ping(3)]);

    drop(viewer);
    until("the host closed the viewer's socket", || {
        t.container.viewers.load(SeqCst) == 0 && t.host.remote.screen_backlog(&t.work).0 == 0
    })
    .await;
    t.runtime.abort();
}

/// The figures `docs/design.md` states. Run alone, since it measures:
/// `cargo test -p hotline-core --lib a_frame_and_a_key_cross -- --ignored --nocapture`.
/// A debug build on an M-series Mac, 2026-12-14, three runs: a frame
/// reached the viewer in 18 ms (median; worst 46 ms) and a key the
/// container in 17 ms (worst 87 ms, a key that waited out the pace of one
/// request every 70 ms).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement, meaningful only on a quiet machine"]
async fn a_frame_and_a_key_cross_a_loopback_link_at_an_interactive_pace() {
    let t = Trial::new().await;
    let mut viewer = t.viewer().await;
    let moved = |x: u32| json!({"t":"move","x":x,"y":2}).to_string();
    assert!(viewer.send(json!({"t":"control","take":true}).to_string()));
    let (mut down, mut up) = (Vec::new(), Vec::new());
    for n in 0..30 {
        tokio::time::sleep(Duration::from_millis(37)).await;
        let at = std::time::Instant::now();
        t.container.show(numbered(n, 30_000));
        binary(&mut viewer).await;
        down.push(at.elapsed());
        let at = std::time::Instant::now();
        assert!(viewer.send(moved(100 + n)));
        while t.container.heard.lock().unwrap().last() != Some(&moved(100 + n)) {
            assert!(at.elapsed() < ANSWER);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        up.push(at.elapsed());
    }
    let (worst_down, worst_up) = (*down.iter().max().unwrap(), *up.iter().max().unwrap());
    let (down, up) = (median(down), median(up));
    eprintln!(
        "space screen over a loopback link: frame median {down:?} (worst {worst_down:?}), input median {up:?} (worst {worst_up:?})"
    );
    assert!(down < Duration::from_millis(150) && up < Duration::from_millis(150));
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_larger_than_a_link_message_is_sent_whole_and_one_over_the_cap_is_refused() {
    let t = Trial::new().await;
    let big: Vec<u8> = (0..1_700_000u32)
        .map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    t.container.put("/home/agent/out/big.bin", big.clone());
    t.container.put(
        "/home/agent/huge.bin",
        vec![0; crate::sent::MAX_BYTES as usize + 1],
    );
    let over = |size: Option<u64>| format!("too large: {size:?}");
    let remote = &t.home.remote;
    let limit = crate::sent::MAX_BYTES;
    let whole = remote
        .space_download("ada", "/home/agent/out/big.bin", limit, over)
        .await
        .unwrap();
    assert!(whole == big);
    assert_eq!(
        remote
            .space_download("ada", "/home/agent/huge.bin", limit, over)
            .await
            .unwrap_err(),
        over(Some(limit + 1))
    );
    let outside = remote
        .space_download("ada", "/etc/passwd", limit, over)
        .await
        .unwrap_err();
    assert!(
        outside.starts_with("The computer would not hand over /etc/passwd"),
        "{outside}"
    );
    // The teammate's own tool, from its path on the computer to the desk's
    // kept copy, and its screen as a picture.
    let dm = crate::contract::ThreadId::dm("ada");
    let said = t
        .home
        .room
        .send_file("ada", Source::Computer("out/big.bin".into()), "", None, &dm)
        .await
        .unwrap();
    assert!(said.contains("big.bin"), "{said}");
    assert!(kept(t.home.root.path(), &|bytes| bytes == big));
    let screen = Source::Screen {
        window: None,
        region: None,
    };
    let said = t
        .home
        .room
        .send_file("ada", screen, "", None, &dm)
        .await
        .unwrap();
    assert!(said.contains("screenshot"), "{said}");
    let picture = remote.space_screenshot("ada", None, None).await.unwrap();
    assert!(picture.starts_with(b"\x89PNG"));
    let missing = remote
        .space_screenshot("ada", Some("Nowhere"), None)
        .await
        .unwrap_err();
    assert!(missing.contains("no window is"), "{missing}");
    // Nothing of it was written on the host, and no session is left open.
    assert!(!kept(t.host.root.path(), &|bytes| bytes == big));
    until("every file session closed", || {
        t.host.remote.screen_backlog(&t.work).0 == 0
    })
    .await;
    // Stopped, it says so, and never that a running computer is not.
    t.home.room.computer_stop("ada").await.unwrap();
    let stopped = t
        .home
        .room
        .send_file("ada", Source::Computer("out/big.bin".into()), "", None, &dm)
        .await
        .unwrap_err();
    assert!(
        stopped.contains("Space computer is not running"),
        "{stopped}"
    );
    t.runtime.abort();
}

/// Whether some file under `root` holds what `wanted` says.
fn kept(root: &std::path::Path, wanted: &dyn Fn(&[u8]) -> bool) -> bool {
    fs::read_dir(root).unwrap().flatten().any(|entry| {
        let path = entry.path();
        if path.is_dir() {
            kept(&path, wanted)
        } else {
            fs::read(&path).is_ok_and(|bytes| wanted(&bytes))
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_s_file_panel_lists_downloads_and_uploads_in_the_computer_s_home() {
    let t = Trial::new().await;
    t.container.put("/home/agent/notes.txt", b"kept".to_vec());
    let viewer = t.viewer().await;
    let mut panel = viewer.files();
    let mut ask = async |request: Value| {
        assert!(panel.enqueue(request).is_none());
        tokio::time::timeout(ANSWER, panel.replies.recv())
            .await
            .unwrap()
            .unwrap()
    };
    let listed = ask(json!({"type":"files","id":1,"op":"list","path":""})).await;
    assert_eq!(listed["result"]["home"], HOME);
    assert_eq!(listed["result"]["entries"][0]["name"], "notes.txt");
    let chunk = ask(
        json!({"type":"files","id":2,"op":"download","path":"/home/agent/notes.txt","offset":0}),
    )
    .await;
    assert_eq!(chunk["result"]["data"], "a2VwdA==");
    assert!(chunk["result"]["next"].is_null());
    // An upload is staged in chunks and lands on the computer, create-only.
    let body = vec![7u8; 700_000];
    let started =
        ask(json!({"type":"files","id":3,"op":"upload_start","path":"/home/agent/new.bin"})).await;
    let upload = started["result"]["uploadId"].as_str().unwrap().to_owned();
    let mut offset = 0;
    for part in body.chunks(512 * 1024) {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(part);
        let sent = ask(json!({"type":"files","id":4,"op":"upload_chunk","uploadId":upload,"offset":offset,"data":data})).await;
        offset += part.len();
        assert_eq!(sent["result"]["offset"], offset);
    }
    let done = ask(json!({"type":"files","id":5,"op":"upload_finish","uploadId":upload})).await;
    assert_eq!(done["result"]["size"], body.len());
    assert!(t.container.files.lock().unwrap()["/home/agent/new.bin"] == body);
    let again =
        ask(json!({"type":"files","id":6,"op":"upload_start","path":"/home/agent/new.bin"})).await;
    assert_eq!(
        again["error"],
        "That filename already exists. Choose a new name."
    );
    // A path is the computer's to judge, and it is never one of the host's.
    for (id, request) in [
        json!({"type":"files","op":"list","path":"/etc"}),
        json!({"type":"files","op":"download","path":"/etc/passwd","offset":0}),
        json!({"type":"files","op":"upload_start","path":"/etc/planted"}),
        json!({"type":"files","op":"upload_start","path":"relative.txt"}),
        json!({"type":"files","op":"upload_start","path":t.host.root.path().join("planted")}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut request = request;
        request["id"] = json!(10 + id);
        let answer = ask(request.clone()).await;
        assert_eq!(answer["ok"], false, "{request} was answered {answer}");
    }
    assert!(!t.host.root.path().join("planted").exists());
    // The staged upload is gone from the host once it has landed.
    let staged = t.host.root.path().join("viewer-uploads");
    assert!(!staged.exists() || fs::read_dir(staged).unwrap().next().is_none());
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_screen_ends_with_its_computer_and_an_old_handle_opens_no_other() {
    let t = Trial::new().await;
    let host = &t.host.remote;
    let mut viewer = t.viewer().await;
    t.container.show(numbered(1, 100));
    assert!(binary(&mut viewer).await == numbered(1, 100));
    // Stopped by the desk that controls it.
    t.home.room.computer_stop("ada").await.unwrap();
    ended(&mut viewer).await;
    until("the stopped computer has no viewer", || {
        t.container.viewers.load(SeqCst) == 0
    })
    .await;
    assert!(t.refusal().await.contains("is not running"));
    assert!(t.route.fixture_opens().await.is_err());
    // Started again it is a new handle; the old one stays shut.
    let second = t.home.remote.computer_route(&t.ada, &t.work).await.unwrap();
    assert!(t.route.fixture_opens().await.is_err());
    let mut viewer = t.viewer().await;
    t.container.show(numbered(2, 100));
    assert!(binary(&mut viewer).await == numbered(2, 100));
    // Paused on the host.
    host.pause_hosted(&t.work).await.unwrap();
    ended(&mut viewer).await;
    assert!(t.refusal().await.contains("paused"));
    assert!(second.fixture_opens().await.is_err());
    host.resume_hosted(&t.work).await.unwrap();
    let third = t.home.remote.computer_route(&t.ada, &t.work).await.unwrap();
    let mut viewer = t.viewer().await;
    // The desk that controls the teammate takes its computer away.
    let mut gone = t.ada.clone();
    gone.computer = None;
    crate::room::append_persona(&t.home.log, &gone).unwrap();
    ended(&mut viewer).await;
    assert!(third.fixture_opens().await.is_err());
    crate::room::append_persona(&t.home.log, &t.ada).unwrap();
    let fourth = t.home.remote.computer_route(&t.ada, &t.work).await.unwrap();
    let mut viewer = t.viewer().await;
    // The teammate leaves the roster the host holds for that desk: the
    // host itself ends the screen, and the frame that woke it stays there.
    let links = t.host.room.links();
    let home = id(&t.home);
    let roster = links.roster(&home).unwrap();
    let features = || linked::FEATURES.iter().map(|f| (*f).to_owned()).collect();
    let on = Some(crate::contract::LinkSide::On);
    links.set_roster(&home, Vec::new(), features(), on);
    t.container.show(numbered(3, 100));
    assert!(
        tokio::time::timeout(ANSWER, viewer.frames.recv())
            .await
            .expect("the screen ends")
            .is_none()
    );
    assert!(fourth.fixture_opens().await.is_err());
    links.set_roster(&home, roster, features(), on);
    let mut viewer = t.viewer().await;
    // The offer is withdrawn.
    host.offer_space(&t.root, false).await.unwrap();
    ended(&mut viewer).await;
    until("the withdrawn computer has no viewer", || {
        t.container.viewers.load(SeqCst) == 0
    })
    .await;
    assert!(t.refusal().await.contains("not offering"));
    assert!(fourth.fixture_opens().await.is_err());
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_that_goes_away_ends_the_screen_and_the_viewer_is_told_to_wait() {
    let t = Trial::new().await;
    let mut viewer = t.viewer().await;
    let sleeping = put_to_sleep(t.host, &[&id(&t.home)]).await;
    ended(&mut viewer).await;
    assert_eq!(
        t.home.remote.open_viewer("ada").await.err().unwrap(),
        WAITING
    );
    let over = |size: Option<u64>| format!("{size:?}");
    assert_eq!(
        t.home
            .remote
            .space_download("ada", "/home/agent/a", 9, over)
            .await
            .unwrap_err(),
        WAITING
    );
    // Back, it is a new link generation: the old handle opens nothing.
    let host = sleeping.wake_server().await;
    until("the host is back", || {
        knows_on(&t.home, &t.pin.desk, "Bob") && knows_on(&host, &t.me.desk, "Ada")
    })
    .await;
    assert!(t.route.fixture_opens().await.is_err());
    assert!(t.home.remote.open_viewer("ada").await.is_err());
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_controller_that_goes_away_closes_its_screens_on_the_host() {
    let t = Trial::new().await;
    let viewer = t.viewer().await;
    assert_eq!(t.host.remote.screen_backlog(&t.work).0, 1);
    let sleeping = put_to_sleep(t.home, &[&t.pin.desk]).await;
    until("the host closed the container's socket", || {
        t.container.viewers.load(SeqCst) == 0 && t.host.remote.screen_backlog(&t.work).0 == 0
    })
    .await;
    drop((viewer, sleeping));
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_this_teammate_s_controller_in_this_space_opens_its_screen() {
    let t = Trial::new().await;
    let handle = t.route.fixture_handle().to_owned();
    let demand = |who: &str, root: &str, home: &HostPin, host: &HostPin, handle: &str| {
        (
            who.to_owned(),
            json!({
                "authority": {"root":root,"home":home,"host":host},
                "action": {"action":"screen","handle":handle,"call":{"op":"open","screen":true}},
            }),
        )
    };
    let raw = |from: &Linked, to: &str, work: &str, (who, demand): (String, Value)| {
        let links = from.room.links();
        let params = json!({
            "target": to, "teammate": who, "turn": work,
            "request": {"jsonrpc":"2.0","id":Uuid::new_v4().to_string(),"method":"hotline/computer","params":demand},
        });
        let to = to.to_owned();
        async move { links.call(&to, "federation.mcp", params).await }
    };
    let (me, pin, root, work) = (&t.me, &t.pin, t.root.as_str(), t.work.as_str());
    // The demand a controller sends is taken, so each refusal below is of
    // the one thing it changes.
    let opened = raw(
        &t.home,
        &pin.desk,
        work,
        demand("ada", root, me, pin, &handle),
    )
    .await
    .unwrap();
    assert_eq!(opened["result"]["screen"]["kind"], "opened");
    let stranger = HostPin {
        desk: me.desk.clone(),
        admission: "not-admitted".into(),
    };
    let other = Uuid::new_v4().to_string();
    for (what, work, forged) in [
        (
            "a teammate of the host",
            work,
            demand("bob", root, me, pin, &handle),
        ),
        (
            "a teammate nobody has",
            work,
            demand("eve", root, me, pin, &handle),
        ),
        (
            "another Space",
            work,
            demand("ada", "another-root", me, pin, &handle),
        ),
        (
            "an admission the Space never gave",
            work,
            demand("ada", root, &stranger, pin, &handle),
        ),
        (
            "the host named as its own controller",
            work,
            demand("ada", root, pin, pin, &handle),
        ),
        (
            "a handle it was never given",
            work,
            demand("ada", root, me, pin, &other),
        ),
        (
            "another computer",
            other.as_str(),
            demand("ada", root, me, pin, &handle),
        ),
    ] {
        let answer = raw(&t.home, &pin.desk, work, forged).await;
        assert!(
            matches!(answer, Err(crate::linked::CallError::Refused(_))),
            "{what} was answered {answer:?}"
        );
    }
    // The host cannot ask the controller for it either, nor open it as its
    // own, and a teammate with no Space computer has no screen to open.
    let reversed = raw(
        &t.host,
        &me.desk,
        work,
        demand("ada", root, me, pin, &handle),
    )
    .await;
    assert!(reversed.is_err(), "{reversed:?}");
    assert!(t.host.remote.open_viewer("ada").await.is_err());
    assert!(t.host.remote.open_viewer("bob").await.is_err());
    assert!(t.home.remote.open_viewer("bob").await.is_err());
    assert_eq!(t.host.remote.screen_backlog(&t.work).0, 1);
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_viewer_holds_the_container_back_and_nothing_grows_without_limit() {
    let t = Trial::new().await;
    let mut viewer = t.viewer().await;
    const FRAMES: u32 = 96;
    const SIZE: usize = 256 * 1024;
    for n in 0..FRAMES {
        t.container.show(numbered(n, SIZE));
    }
    // Nobody reads. The host's queue fills to its bound and stays there,
    // and the container is left holding what it could not write.
    let mut settled = (0, 0);
    let mut still = 0;
    while still < 25 {
        tokio::time::sleep(Duration::from_millis(40)).await;
        let now = (
            t.container.sent.load(SeqCst),
            t.host.remote.screen_backlog(&t.work).1,
        );
        assert!(now.1 <= 4 * 1024 * 1024 + SIZE, "the host queued {}", now.1);
        still = if now == settled { still + 1 } else { 0 };
        settled = now;
    }
    assert!(
        settled.0 < FRAMES as usize,
        "the container wrote all {FRAMES} frames to a viewer that read none"
    );
    assert!(settled.1 >= 4 * 1024 * 1024);
    // Read again, the frames arrive in order, the queue still bounded.
    for n in 0..FRAMES / 3 {
        let frame = binary(&mut viewer).await;
        assert!(frame == numbered(n, SIZE), "frame {n} arrived out of turn");
        assert!(t.host.remote.screen_backlog(&t.work).1 <= 4 * 1024 * 1024 + SIZE);
    }
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_from_before_screens_is_said_to_need_an_update() {
    let t = Trial::new().await;
    let links = t.home.room.links();
    let older: Vec<String> = linked::FEATURES
        .iter()
        .filter(|feature| **feature != linked::SPACE_SCREEN)
        .map(|feature| (*feature).to_owned())
        .collect();
    let roster = links.roster(&t.pin.desk).unwrap();
    links.set_roster(
        &t.pin.desk,
        roster,
        older,
        Some(crate::contract::LinkSide::On),
    );
    let update = "The desk hosting this computer needs a Hotline update before its screen and files can be reached.";
    assert_eq!(t.refusal().await, update);
    let over = |size: Option<u64>| format!("{size:?}");
    assert_eq!(
        t.home
            .remote
            .space_download("ada", "/home/agent/a", 9, over)
            .await
            .unwrap_err(),
        update
    );
    assert_eq!(
        t.home
            .remote
            .space_screenshot("ada", None, None)
            .await
            .unwrap_err(),
        update
    );
    // Its tools still work, and the window is offered no screen.
    assert!(list(&t.route).await.is_ok());
    let status = t.home.room.computer_status("ada").await.unwrap();
    assert_eq!(status.state, ComputerState::Running);
    assert!(status.viewer.is_none());
    assert_eq!(t.host.remote.screen_backlog(&t.work).0, 0);
    t.runtime.abort();
}

/// The teammate lives on the desk that also hosts its computer: nothing
/// crosses a link, and the desk's own window opens the container's page.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_desk_that_hosts_its_own_teammate_s_space_computer_shows_and_sends_from_it() {
    let (home, _host, me, _, root) = pair().await;
    let (runtime, container) = container(&home).await;
    home.remote.offer_space(&root, true).await.unwrap();
    let (ada, work) = configure(&home, &root, Some(me)).await;
    let _route = home.remote.computer_route(&ada, &work).await.unwrap();
    let status = home.room.computer_status("ada").await.unwrap();
    let token = fs::read_to_string(home.root.path().join("state.envtoken")).unwrap();
    let viewer = status.viewer.unwrap();
    assert!(
        viewer.starts_with("http://127.0.0.1:") && viewer.ends_with(&format!("/#{token}")),
        "{viewer}"
    );
    let mut viewer = home.remote.open_viewer("ada").await.unwrap();
    until("the container has the viewer's socket", || {
        container.viewers.load(SeqCst) == 1
    })
    .await;
    container.show(numbered(5, 900_000));
    assert!(binary(&mut viewer).await == numbered(5, 900_000));
    container.put("/home/agent/a.txt", b"here".to_vec());
    let over = |size: Option<u64>| format!("{size:?}");
    assert_eq!(
        home.remote
            .space_download("ada", "/home/agent/a.txt", 9, over)
            .await
            .unwrap(),
        b"here"
    );
    home.room.computer_stop("ada").await.unwrap();
    ended(&mut viewer).await;
    assert!(
        home.room
            .computer_status("ada")
            .await
            .unwrap()
            .viewer
            .is_none()
    );
    runtime.abort();
}

type Window = WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

/// A viewer page's socket: the teammate in the path, the token as the
/// subprotocol, as `computerViewer.ts` dials a bridge or this desk's door.
async fn window(origin: &str, who: &str, token: &str) -> Result<Window, String> {
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::header};
    let url = format!("{}/computer/{who}/ws", origin.replace("http:", "ws:"));
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        format!("hotline-viewer.{token}").parse().unwrap(),
    );
    tokio_tungstenite::connect_async(request)
        .await
        .map(|(socket, _)| socket)
        .map_err(message)
}

async fn shown(window: &mut Window) -> Message {
    tokio::time::timeout(ANSWER, window.next())
        .await
        .expect("a message in time")
        .expect("an open window")
        .expect("a readable message")
}

/// The first message and whether the socket then closed with no other.
async fn told_to_wait(mut window: Window) -> String {
    let Message::Text(first) = shown(&mut window).await else {
        panic!("a waiting screen says why in text");
    };
    let rest = tokio::time::timeout(ANSWER, window.next()).await.unwrap();
    assert!(!matches!(
        rest,
        Some(Ok(Message::Text(_) | Message::Binary(_)))
    ));
    let said: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(said["t"], "waiting");
    said["reason"].as_str().unwrap().to_owned()
}

/// The two windows a person has: one on another computer, through its
/// bridge to the desk the teammate lives on, and that desk's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paired_window_and_the_desk_s_own_window_see_and_drive_the_screen() {
    let t = Trial::new().await;
    let remote = &t.home.remote;
    let client = client::Client::new(Arc::new(MemoryStore::default()));
    let payload = remote.pairing_v2(DeviceRole::Owner).unwrap().payload;
    let paired = client.pair(&payload, "Viewer laptop").await.unwrap();
    let bridge = bridge::Bridge::with_client(&paired, client).await.unwrap();
    let agents = remote.agents().unwrap();
    let mut parts = agents.parts.clone();
    parts.remote = Arc::downgrade(remote);
    let door = Door::bind(
        t.home.log.clone(),
        "desk-token".into(),
        agents.room.clone(),
        parts,
    )
    .unwrap();
    let own = format!("http://127.0.0.1:{}", door.port());
    let serving = tokio::spawn(door.run());

    let over_bridge = bridge.viewer_token("ada", Viewer::Computer);
    let at_door = remote.local_viewer_token("ada");
    let mut far = window(&bridge.origin, "ada", &over_bridge).await.unwrap();
    let mut near = window(&own, "ada", &at_door).await.unwrap();
    until("the container has both viewers", || {
        t.container.viewers.load(SeqCst) == 2
    })
    .await;
    // A token is spent by the screen it opened, and opens no other
    // teammate's; the desk's own token opens the wire and never a screen.
    assert!(window(&own, "ada", &at_door).await.is_err());
    assert!(
        window(&own, "bob", &remote.local_viewer_token("ada"))
            .await
            .is_err()
    );
    assert!(
        window(&own, "bob", &remote.local_viewer_token("bob"))
            .await
            .is_err()
    );
    assert!(
        tokio_tungstenite::connect_async(format!(
            "{}/computer/ada/ws?token=desk-token",
            own.replace("http:", "ws:")
        ))
        .await
        .is_err()
    );
    let frame = numbered(3, 700_000);
    t.container.show(frame.clone());
    for window in [&mut far, &mut near] {
        assert_eq!(shown(window).await, Message::binary(frame.clone()));
    }
    // Each window is a viewer of its own: one drives, the other watches.
    let take = json!({"t":"control","take":true}).to_string();
    let key = json!({"t":"key","key":"a","down":true}).to_string();
    far.send(Message::text(key.clone())).await.unwrap();
    near.send(Message::text(take.clone())).await.unwrap();
    near.send(Message::text(key.clone())).await.unwrap();
    until("the driving window's key", || {
        t.container.heard().contains(&key)
    })
    .await;
    assert_eq!(t.container.heard(), [take, key]);
    // The file panel answers through the same socket.
    t.container.put("/home/agent/notes.txt", b"kept".to_vec());
    for window in [&mut far, &mut near] {
        let list = json!({"type":"files","id":1,"op":"list","path":""}).to_string();
        window.send(Message::text(list)).await.unwrap();
        let Message::Text(listed) = shown(window).await else {
            panic!("a listing is text");
        };
        let listed: Value = serde_json::from_str(&listed).unwrap();
        assert_eq!(listed["result"]["entries"][0]["name"], "notes.txt");
    }
    // Stopped, both end, and a window that dials again is told why, once.
    t.home.room.computer_stop("ada").await.unwrap();
    for mut window in [far, near] {
        tokio::time::timeout(ANSWER, async {
            while let Some(Ok(_)) = window.next().await {}
        })
        .await
        .unwrap();
    }
    for (origin, token) in [
        (&bridge.origin, bridge.viewer_token("ada", Viewer::Computer)),
        (&own, remote.local_viewer_token("ada")),
    ] {
        let window = window(origin, "ada", &token).await.unwrap();
        assert!(told_to_wait(window).await.contains("is not running"));
    }
    serving.abort();
    t.runtime.abort();
}
