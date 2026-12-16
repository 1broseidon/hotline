//! One OS process per desk, talking over normal paired links. The test
//! pipe carries just the same invitation and confirmation that the person
//! supplies at setup. No directories, credentials or room objects are shared.
use super::*;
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

/// The file both desks have a copy of.
const SAMPLE: &str = "Text(\"Header\")\n    .padding(8)\n";

fn reply(data: &Value) {
    println!("{MARK}{data}");
    std::io::stdout().flush().unwrap();
}

fn next() -> String {
    let mut text = String::new();
    assert!(std::io::stdin().read_line(&mut text).unwrap() > 0);
    text.trim().to_owned()
}

async fn phone_turn(home: &Linked) -> client::Connection {
    let request = "Please change the Studio header padding to 16.";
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
        seat.send(Message::text(frame.to_string())).await.unwrap();
        let response = answered(&mut seat, id).await.unwrap();
        assert_eq!(response["ok"], id != 1, "{response}");
    }
    seat
}

async fn run_home() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let mut bob = persona("bob");
    bob.name = "Bob".into();
    let home_project = root.path().join("project");
    fs::create_dir(&home_project).unwrap();
    fs::write(home_project.join(FILE), SAMPLE).unwrap();
    bob.cwd = home_project.to_str().unwrap().to_owned();
    enrol(&log, &bob);
    let gate = Arc::new(Semaphore::new(0));
    let message = "I changed the padding in the Studio copy.";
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
    let _phone = phone_turn(&home).await;
    until("user prompt arrived", || home.room.desk_turn("bob").is_ok()).await;
    let tools = model.tools().last().unwrap().clone();
    let discover = tools.desk(&json!({"tool":"list"})).await.unwrap();
    let list: Value = serde_json::from_str(&discover).unwrap();
    let [studio] = list["desks"].as_array().unwrap().as_slice() else {
        panic!("expected one desk")
    };
    assert_eq!(studio["canWork"], true);
    let desk = &studio["name"];
    let edit = json!({"desk":desk,"path":FILE,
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
    let edited = adapter
        .peer()
        .call_tool(
            CallToolRequestParams::new("desk_edit")
                .with_arguments(edit.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert_ne!(edited.is_error, Some(true), "{edited:?}");
    let contents = tools
        .desk(&json!({"tool":"read","desk":desk,"path":FILE}))
        .await
        .unwrap();
    assert!(contents.contains(".padding(16)"));
    assert_eq!(fs::read_to_string(home_project.join(FILE)).unwrap(), SAMPLE);
    reply(&json!("checked"));
    assert_eq!(next(), "revoked");
    assert!(
        tools
            .desk(&json!({"tool":"edit","desk":desk,"path":FILE,
        "old_text":".padding(16)","new_text":".padding(32)"}))
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(home_project.join(FILE)).unwrap(), SAMPLE);
    adapter.cancel().await.ok();
    gate.add_permits(10);
    until("turn closed", || home.room.desk_turn("bob").is_err()).await;
    reply(&json!("done"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_phone_turn_uses_two_processes_and_only_the_authorized_copy() {
    trial(concat!(
        module_path!(),
        "::one_phone_turn_uses_two_processes_and_only_the_authorized_copy"
    ))
    .await;
}

async fn trial(test: &str) {
    if std::env::var_os(ROLE).is_some() {
        return run_home().await;
    }
    let mut server = Server::start(test.split_once("::").unwrap().1);
    let studio = desk("ada", "Ada").await;
    let project = tempfile::Builder::new().prefix("Studio").tempdir().unwrap();
    let file = project.path().join(FILE);
    fs::write(&file, SAMPLE).unwrap();
    let expected = SAMPLE.replace(".padding(8)", ".padding(16)");
    let paired = server.pair(&studio).await;
    // Studio's home folder is the scratch project, and it asks every time,
    // its window open on its cards.
    studio.remote.set_work_home(project.path());
    let _window = studio.remote.answering();
    assert_eq!(studio.remote.work_here(None), Ok(DeskMode::Ask));
    server.send("begin").await;
    for action in ["edit", "read"] {
        let cards = studio.remote.watch_asks();
        tokio::time::timeout(Duration::from_secs(180), async {
            loop {
                assert!(
                    server.child.try_wait().unwrap().is_none(),
                    "the server exited before {action}"
                );
                if cards.borrow().iter().any(|card| card.action == action) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("waiting for Studio's card");
        let card = cards.borrow()[0].clone();
        assert_eq!(
            (card.desk_id.as_str(), card.persona_id.as_str()),
            (paired.desk_id.as_str(), "bob")
        );
        assert_eq!((card.text.as_str(), card.more), (FILE, 0));
        studio
            .remote
            .answer_here(&card.id, DeskAnswer::Once)
            .unwrap();
    }
    assert_eq!(server.read().await, "checked");
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    studio.remote.work_here(Some(DeskMode::Never)).unwrap();
    server.send("revoked").await;
    assert_eq!(server.read().await, "done");
    assert!(server.child.wait().await.unwrap().success());
    assert_eq!(fs::read_to_string(file).unwrap(), expected);
}
