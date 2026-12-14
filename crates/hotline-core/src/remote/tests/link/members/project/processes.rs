//! One OS process per desk, talking over normal paired links. The test
//! pipe carries just the same invitation and confirmation that the person
//! supplies at setup. No directories, credentials or room objects are shared.
use super::*;
use sha2::Digest;
use std::io::Write;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};

const ROLE: &str = "HOTLINE_TEST_BETA5_SERVER";
const MARK: &str = "@@beta5@@";

struct Server {
    child: Child,
    output: tokio::io::Lines<BufReader<ChildStdout>>,
}

impl Server {
    fn start(test: &str) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .env(ROLE, "child")
            .args([
                "--exact",
                test,
                "--include-ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, output }
    }

    async fn read(&mut self) -> Value {
        loop {
            let line = tokio::time::timeout(Duration::from_secs(180), self.output.next_line())
                .await
                .expect("server timed out")
                .unwrap()
                .expect("server closed unexpectedly");
            if let Some((_, data)) = line.split_once(MARK) {
                return serde_json::from_str(data).unwrap();
            }
        }
    }

    async fn send(&mut self, text: &str) {
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{text}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn pair(&mut self, studio: &Linked) -> client::PairedDesk {
        let mut hello = self.read().await;
        assert_ne!(hello["pid"], std::process::id());
        let payload: PairingPayload = serde_json::from_value(hello["invitation"].take()).unwrap();
        let invited = client::Client::new(studio.store.clone())
            .claim(&payload, "Studio")
            .await
            .unwrap();
        let client::Paired::Desk(paired) = invited.paired else {
            panic!("needs a desk invitation")
        };
        self.send("paired").await;
        assert_eq!(self.read().await, "accepted");
        fs::write(
            studio.root.path().join("desks.json"),
            serde_json::to_vec(&[&paired]).unwrap(),
        )
        .unwrap();
        studio
            .remote
            .link(
                &paired.desk_id,
                crate::contract::LinkSpaces {
                    local: None,
                    peer: None,
                },
            )
            .await
            .unwrap();
        until("authenticated server", || {
            knows_on(studio, &paired.desk_id, "Bob")
        })
        .await;
        paired
    }
}

fn reply(data: &Value) {
    println!("{MARK}{data}");
    std::io::stdout().flush().unwrap();
}

fn next() -> String {
    let mut text = String::new();
    assert!(std::io::stdin().read_line(&mut text).unwrap() > 0);
    text.trim().to_owned()
}

async fn phone_turn(home: &Linked, preview: bool) -> client::Connection {
    let request = if preview {
        "Show me the Studio simulator before and after changing the header padding to 16."
    } else {
        "Please change the Studio header padding to 16."
    };
    let pairing = home.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let (phone, _) = sealed::keypair().unwrap();
    let claim = json!({"secret":pairing.payload.secret,"name":"Test phone"});
    client::claim_as(&pairing.payload, &phone, &claim)
        .await
        .unwrap();
    let mut seat = client::open_as(&link_door(home), &phone).await.unwrap();
    for frame in [
        json!({"id":1,"cmd":"desks.access","params":{}}),
        json!({"id":2,"cmd":"session.start","params":{"personaId":"bob"}}),
        json!({"id":3,"cmd":"session.prompt","params":{"personaId":"bob","text":request}}),
    ] {
        let id = frame["id"].as_i64().unwrap();
        if id > 1 && preview && std::env::var_os("HOTLINE_TEST_IOS_DOCUMENTS").is_some() {
            break; // The isolated iOS client supplies the prompt itself.
        }
        seat.send(Message::text(frame.to_string())).await.unwrap();
        let response = answered(&mut seat, id).await.unwrap();
        assert_eq!(response["ok"], id != 1, "{response}");
    }
    seat
}

async fn preview_on_phone(
    tools: &TeammateTools,
    args: &Value,
    seat: &mut client::Connection,
    name: &str,
) -> Vec<u8> {
    let content = tools.answer("use_desk", args).await.unwrap();
    assert_eq!(content.images.len(), 1);
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(&content.images[0].data)
        .unwrap();
    let (width, height) = crate::images::dimensions(&jpeg).unwrap();
    assert!(width > 500 && height > width);
    let frame = tokio::time::timeout(ANSWER, async {
        loop {
            if let Message::Text(text) = seat.next().await.unwrap().unwrap() {
                let value: Value = serde_json::from_str(&text).unwrap();
                if value["sub"] == 9 && value["event"]["attachments"].is_array() {
                    break value;
                }
            }
        }
    })
    .await
    .expect("the screenshot did not reach the phone tape");
    assert_eq!(frame["event"]["attachments"][0]["kind"], "image");
    if let Some(out) = std::env::var_os("HOTLINE_BETA5_EVIDENCE") {
        fs::write(Path::new(&out).join(format!("{name}.jpg")), &jpeg).unwrap();
    }
    jpeg
}

async fn run_home(preview: bool) {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let mut bob = persona("bob");
    bob.name = "Bob".into();
    let home_project = root.path().join("project");
    fs::create_dir(&home_project).unwrap();
    fs::write(home_project.join(FILE), crate::hands::preview::SAMPLE).unwrap();
    bob.cwd = home_project.to_str().unwrap().to_owned();
    enrol(&log, &bob);
    let gate = Arc::new(Semaphore::new(0));
    let message = if preview {
        "I changed the padding on Studio from 8 to 16 points. Both previews are above."
    } else {
        "I changed the padding in the Studio copy."
    };
    let script = Scripted::turns(vec![vec![
        Update::Message {
            kind: MessageKind::Agent,
            id: "studio-answer".into(),
            text: message.into(),
        },
        Update::Turn {
            stop_reason: "end_turn".into(),
            usage: None,
        },
    ]]);
    let model = Fake::new(script.gated(gate.clone()));
    let home = serve_with(
        root,
        Arc::new(MemoryStore::default()),
        loopback(),
        model.clone(),
    )
    .await;
    let invitation = home
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    reply(&json!({"invitation":invitation.payload,"pid":std::process::id()}));
    assert_eq!(next(), "paired");
    home.remote.confirm(&invitation.id, true, None).unwrap();
    reply(&json!("accepted"));
    assert_eq!(next(), "begin");
    let mut phone = phone_turn(&home, preview).await;
    if preview {
        phone
            .send(Message::text(
                json!({"id":9,"sub":{"tape":"bob"}}).to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(answered(&mut phone, 9).await.unwrap()["ok"], true);
    }
    if let Some(documents) = std::env::var_os("HOTLINE_TEST_IOS_DOCUMENTS").filter(|_| preview) {
        let documents = Path::new(&documents).canonicalize().unwrap();
        assert!(documents.ends_with("Documents"));
        let invite = home.remote.pairing_v2(DeviceRole::Owner).unwrap();
        assert!(invite.payload.url.starts_with("https://127.0.0.1:"));
        fs::write(documents.join("fixture-atomic"), &invite.url).unwrap();
        fs::rename(
            documents.join("fixture-atomic"),
            documents.join("fixture-code"),
        )
        .unwrap();
        tokio::time::timeout(Duration::from_secs(85), async {
            while home.room.desk_turn("bob").is_err() {
                tokio::time::sleep(Duration::from_millis(75)).await;
            }
        })
        .await
        .expect("iOS simulator did not issue its own prompt");
        eprintln!("iOS simulator initiated the turn over its own Noise connection");
    }
    until("user prompt arrived", || home.room.desk_turn("bob").is_ok()).await;
    let tools = model.tools().last().unwrap().clone();
    let discover = tools
        .call("use_desk", &json!({"action":"list"}))
        .await
        .unwrap();
    let list: Value = serde_json::from_str(&discover).unwrap();
    let [studio] = list["desks"].as_array().unwrap().as_slice() else {
        panic!("expected one desk")
    };
    let desk = &studio["desk"];
    let grant = &studio["grant"];
    let edit = json!({"desk":desk,"grant":grant,"action":"edit","path":FILE,
        "old_text":".padding(8)","new_text":".padding(16)"});
    let served = crate::mcp::server::serve(tools.clone()).await.unwrap();
    let adapter = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("simulated-acp", "1"),
    )
    .serve(StreamableHttpClientTransport::with_client(
        reqwest::Client::default(),
        StreamableHttpClientTransportConfig::with_uri(served.url()).auth_header(served.token()),
    ))
    .await
    .unwrap();
    let show = json!({"action":"preview","desk":desk,"grant":grant,"path":FILE});
    let before = if preview {
        assert!(
            studio["actions"]
                .as_array()
                .unwrap()
                .contains(&json!("preview"))
        );
        Some(preview_on_phone(&tools, &show, &mut phone, "studio-before").await)
    } else {
        assert!(tools.call("use_desk", &show).await.is_err());
        None
    };
    let edited = adapter
        .peer()
        .call_tool(
            CallToolRequestParams::new("use_desk")
                .with_arguments(edit.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert_ne!(edited.is_error, Some(true), "{edited:?}");
    assert!(tools.call("use_desk", &edit).await.is_err());
    let contents = tools
        .call(
            "use_desk",
            &json!({"action":"read","desk":desk,"grant":grant,"path":FILE}),
        )
        .await
        .unwrap();
    assert!(contents.contains(".padding(16)"));
    if let Some(before) = before {
        let after = preview_on_phone(&tools, &show, &mut phone, "studio-after").await;
        // A changed clock is not a changed layout. Check both edges of the
        // actual title below the status bar at the scaled iPhone 16 Pro size.
        let title = |bytes: &[u8]| {
            let image = image::load_from_memory(bytes).unwrap().to_luma8();
            let scale = f64::from(image.width()) / 402.;
            let mut left = image.width();
            let mut top = image.height();
            for (x, y, p) in image.enumerate_pixels() {
                if f64::from(y) > 88. * scale && f64::from(y) < 143. * scale && p[0] < 65 {
                    left = left.min(x);
                    top = top.min(y);
                }
            }
            assert!(left < image.width() && top < image.height());
            (f64::from(left) / scale, f64::from(top) / scale)
        };
        let a = title(&before);
        let b = title(&after);
        eprintln!("Title in points, before {a:.2?}, after {b:.2?}");
        for delta in [b.0 - a.0, b.1 - a.1] {
            assert!((delta - 8.).abs() < 1.0, "title moved by {delta}");
        }
        assert_ne!(sha2::Sha256::digest(&before), sha2::Sha256::digest(&after));
    }
    assert_eq!(
        fs::read_to_string(home_project.join(FILE)).unwrap(),
        crate::hands::preview::SAMPLE
    );
    reply(&json!("checked"));
    assert_eq!(next(), "revoked");
    assert!(
        tools
            .call(
                "use_desk",
                &json!({"action":"edit","desk":desk,"grant":grant,"path":FILE,
        "old_text":".padding(16)","new_text":".padding(32)"})
            )
            .await
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(home_project.join(FILE)).unwrap(),
        crate::hands::preview::SAMPLE
    );
    adapter.cancel().await.ok();
    gate.add_permits(10);
    until("turn closed", || home.room.desk_turn("bob").is_err()).await;
    if preview && std::env::var_os("HOTLINE_TEST_IOS_DOCUMENTS").is_some() {
        // Let the client fetch both attachments and the final reply before disconnecting.
        tokio::time::sleep(Duration::from_secs(6)).await;
    }
    reply(&json!("done"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_phone_turn_uses_two_processes_and_only_the_authorized_copy() {
    trial(
        concat!(
            module_path!(),
            "::one_phone_turn_uses_two_processes_and_only_the_authorized_copy"
        ),
        false,
    )
    .await;
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs Xcode, an iOS runtime and permission to boot a disposable iPhone simulator"]
async fn studio_sends_two_previews_to_the_phone_over_a_real_link() {
    trial(
        concat!(
            module_path!(),
            "::studio_sends_two_previews_to_the_phone_over_a_real_link"
        ),
        true,
    )
    .await;
}

async fn trial(test: &str, preview: bool) {
    if std::env::var_os(ROLE).is_some() {
        return run_home(preview).await;
    }
    let mut server = Server::start(test.split_once("::").unwrap().1);
    let studio = desk("ada", "Ada").await;
    let project = tempfile::Builder::new().prefix("Studio").tempdir().unwrap();
    let file = project.path().join(FILE);
    fs::write(&file, crate::hands::preview::SAMPLE).unwrap();
    let expected = crate::hands::preview::SAMPLE.replace(".padding(8)", ".padding(16)");
    let paired = server.pair(&studio).await;
    let choice = studio
        .remote
        .desk_access()
        .unwrap()
        .choices
        .into_iter()
        .find(|c| c.desk_id == paired.desk_id && c.persona_id == "bob")
        .unwrap();
    let grant = studio
        .remote
        .grant_project(
            &choice,
            project.path().to_str().unwrap(),
            true,
            preview,
            DeskPolicy::Ask,
        )
        .unwrap();
    server.send("begin").await;
    let actions: &[&str] = if preview {
        &["preview", "edit", "read", "preview"]
    } else {
        &["edit", "read"]
    };
    for &action in actions {
        let activity = studio.remote.watch_access();
        tokio::time::timeout(Duration::from_secs(180), async {
            loop {
                assert!(
                    server.child.try_wait().unwrap().is_none(),
                    "the server exited before {action}"
                );
                if activity
                    .borrow()
                    .iter()
                    .any(|op| op.pending && op.action == action)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("waiting for Studio's decision");
        let op = activity.borrow()[0].clone();
        assert_eq!(op.grant, grant.id);
        assert_eq!(op.path, FILE);
        studio.remote.decide_project(&op.id, true).unwrap();
    }
    assert_eq!(server.read().await, "checked");
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    studio.remote.revoke_project(&grant.id).unwrap();
    server.send("revoked").await;
    assert_eq!(server.read().await, "done");
    assert!(server.child.wait().await.unwrap().success());
    assert_eq!(fs::read_to_string(file).unwrap(), expected);
}
