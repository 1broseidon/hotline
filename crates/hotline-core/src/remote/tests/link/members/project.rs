//! Exercise the receiving handler over real sealed links and the home
//! handler through a live DM, including its ACP-facing MCP server.
use super::*;
use crate::contract::{DeskAnswer, DeskAsk, DeskMode};
use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation},
    transport::streamable_http_client::{
        StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
    },
};
use tokio::sync::Semaphore;

const FILE: &str = "Header.swift";

/// A `desk_` tool called as a test writes it: `tool` names it without the
/// prefix, and the rest are its arguments.
trait DeskTools {
    async fn desk(&self, call: &Value) -> Result<String, String>;
}

impl DeskTools for TeammateTools {
    async fn desk(&self, call: &Value) -> Result<String, String> {
        let mut args = call.as_object().unwrap().clone();
        let tool = args.remove("tool").unwrap();
        self.call(
            &format!("desk_{}", tool.as_str().unwrap()),
            &Value::Object(args),
        )
        .await
    }
}

struct Trial {
    studio: Linked,
    home: Linked,
    project: tempfile::TempDir,
    model: Arc<Fake>,
    gate: Arc<Semaphore>,
    /// Studio's own window, open on its cards: someone is there to ask.
    window: Option<crate::remote::link::Answering>,
}

impl Trial {
    async fn new() -> Self {
        Self::for_persona(persona("bob")).await
    }

    async fn for_persona(mut bob: crate::contract::Persona) -> Self {
        let studio = desk("ada", "Ada").await;
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        bob.name = "Bob".into();
        bob.cwd = root.path().join("decoy").display().to_string();
        fs::create_dir_all(&bob.cwd).unwrap();
        fs::write(Path::new(&bob.cwd).join(FILE), "home copy").unwrap();
        enrol(&log, &bob);
        let gate = Arc::new(Semaphore::new(0));
        let model = Fake::new(answers("Bob").gated(gate.clone()));
        let home = serve_with(
            root,
            Arc::new(MemoryStore::default()),
            loopback(),
            model.clone(),
        )
        .await;
        linked_by(&studio, &home).await;
        until("both rosters", || {
            knows_on(&studio, &id(&home), "Bob") && knows_on(&home, &id(&studio), "Ada")
        })
        .await;
        let project = tempfile::Builder::new().prefix("Studio").tempdir().unwrap();
        fs::write(project.path().join(FILE), ".padding(8)").unwrap();
        // Studio's home folder is a scratch folder, so no command or file
        // of a test touches the real one.
        studio.remote.set_work_home(project.path());
        let window = Some(studio.remote.answering());
        Self {
            studio,
            home,
            project,
            model,
            gate,
            window,
        }
    }

    /// Bob on a desktop, Home, works on Cleo's server, Studio here: a
    /// server has no window, so nobody of the person's watches its cards
    /// until a test seats one.
    async fn on_server(mut bob: crate::contract::Persona) -> Self {
        let studio = server("cleo", "Cleo").await;
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        bob.name = "Bob".into();
        bob.cwd = root.path().join("decoy").display().to_string();
        fs::create_dir_all(&bob.cwd).unwrap();
        enrol(&log, &bob);
        let gate = Arc::new(Semaphore::new(0));
        let model = Fake::new(answers("Bob").gated(gate.clone()));
        let home = open_with(
            root,
            Arc::new(MemoryStore::default()),
            loopback(),
            model.clone(),
        )
        .await;
        linked_by(&home, &studio).await;
        until("both rosters", || {
            knows_on(&studio, &id(&home), "Bob") && knows_on(&home, &id(&studio), "Cleo")
        })
        .await;
        let project = tempfile::Builder::new().prefix("Server").tempdir().unwrap();
        fs::write(project.path().join(FILE), ".padding(8)").unwrap();
        studio.remote.set_work_home(project.path());
        Self {
            studio,
            home,
            project,
            model,
            gate,
            window: None,
        }
    }

    /// The person closes Studio's window: nobody watches its cards.
    fn close_window(&mut self) {
        self.window.take();
    }

    /// Sets Studio's one setting. A desktop starts on Ask every time.
    fn allow(&self, mode: DeskMode) {
        self.studio.remote.set_work_home(self.project.path());
        assert_eq!(self.studio.remote.work_here(Some(mode)), Ok(mode));
    }

    /// Waits until Studio has nothing new to tell Home, so a roster Home
    /// is made to hear from it holds. Studio has one more to send once it
    /// has heard Home take dialling back: the same roster, now saying where
    /// Home can dial it, which would put back any word a test took away. A
    /// channel publishes before each call it sends, so once Home has
    /// answered a call from Studio, that roster has landed before it.
    async fn studio_has_said_all(&self) {
        let home = id(&self.home);
        until("Studio has heard Home take dialling back", || {
            self.studio.room.links().takes(&home, linked::DIALS_BACK) == Some(true)
        })
        .await;
        let rpc = json!({"jsonrpc":"2.0","id":Uuid::new_v4().to_string(),"method":"tools/list"});
        let params =
            json!({"target":home,"teammate":"bob","turn":Uuid::new_v4().to_string(),"request":rpc});
        // Its answer, or refusal, is only the sign that it crossed.
        let _ = self
            .studio
            .room
            .links()
            .call(&home, "federation.mcp", params)
            .await;
    }

    async fn begin(&self) -> TeammateTools {
        self.home.room.start("bob").await.unwrap();
        self.home
            .room
            .prompt(
                "bob",
                "Please change padding in the Studio checkout.",
                None,
                None,
            )
            .await
            .unwrap();
        until("direct turn", || self.home.room.desk_turn("bob").is_ok()).await;
        let tools = self.model.tools().last().unwrap().clone();
        let offered = tools.offered_names();
        for name in [
            "desk_list",
            "desk_ls",
            "desk_read",
            "desk_grep",
            "desk_glob",
            "desk_write",
            "desk_edit",
            "desk_shell",
        ] {
            assert!(offered.iter().any(|s| s == name), "{name}");
        }
        assert!(!offered.iter().any(|s| s == "use_desk"));
        tools
    }

    /// Studio as `desk_list` says it to Bob.
    async fn entry(&self, tools: &TeammateTools) -> Value {
        let listed = tools.desk(&json!({"tool":"list"})).await.unwrap();
        let listed: Value = serde_json::from_str(&listed).unwrap();
        listed["desks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == self.studio_name())
            .cloned()
            .expect("Studio is a desk of the Space")
    }

    /// Studio's name as Home shows it.
    fn studio_name(&self) -> String {
        linked::confirmed_record(self.home.room.log(), &id(&self.studio))
            .unwrap()
            .shown()
    }

    /// Whether `desk_list` says Bob can work on Studio now.
    async fn listed(&self, tools: &TeammateTools) -> bool {
        self.entry(tools).await["canWork"] == true
    }

    fn read(&self) -> Value {
        json!({"tool":"read","desk":id(&self.studio),"path":FILE})
    }

    fn edit(&self) -> Value {
        json!({"tool":"edit","desk":id(&self.studio),"path":FILE,"old_text":".padding(8)","new_text":".padding(16)"})
    }

    fn cards(&self) -> Vec<DeskAsk> {
        self.studio.remote.watch_asks().borrow().clone()
    }

    async fn card(&self) -> DeskAsk {
        until("a card is waiting", || !self.cards().is_empty()).await;
        self.cards().remove(0)
    }

    /// The id of the card waiting on Studio.
    async fn waiting(&self) -> String {
        self.card().await.id
    }

    fn answer(&self, ask: &str, answer: DeskAnswer) -> Result<(), String> {
        self.studio.remote.answer_here(ask, answer)
    }
}

/// One of the person's own seats on a desk, served by the real wire over
/// an in-memory socket: a phone they paired, or the window of a desktop of
/// the Space. It reads what the desk sends as a client does.
struct OwnerSeat {
    socket: tokio_tungstenite::WebSocketStream<tokio::io::DuplexStream>,
    serving: tokio::task::JoinHandle<()>,
    next: i64,
    replies: HashMap<i64, Value>,
    /// The latest snapshot of each subscription, by its id.
    snapshots: HashMap<i64, Value>,
}

impl OwnerSeat {
    /// A phone called `name` paired with `desk` under `role`, as the
    /// person scans its code there.
    async fn phone(desk: &Linked, signer: &Linked, name: &str, role: DeviceRole) -> Self {
        Self::paired(desk, Some(signer), name, role).await
    }

    async fn paired(desk: &Linked, signer: Option<&Linked>, name: &str, role: DeviceRole) -> Self {
        let pairing = desk.remote.pairing_as(role, Some(PairKind::Phone)).unwrap();
        let (_, public) = sealed::keypair().unwrap();
        let claim =
            serde_json::to_vec(&json!({"secret": pairing.payload.secret, "name": name})).unwrap();
        assert!(matches!(
            desk.remote.claim_v2(&public, &claim, None),
            Ok(crate::remote::v2::Claimed::Granted(..))
        ));
        if role == DeviceRole::Owner
            && let Some(signer) = signer
        {
            use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
            let key = URL_SAFE_NO_PAD.encode(public);
            let device = desk
                .remote
                .devices()
                .into_iter()
                .find(|d| d.public_key.as_deref() == Some(&key))
                .unwrap();
            signer.remote.admit_space_phone_member(&device).unwrap();
            desk.remote.merge_members(records_of(signer)).unwrap();
        }
        let phone = desk
            .remote
            .authenticate_v2(&public)
            .expect("its grant seats it");
        let wire = match role {
            DeviceRole::Companion => crate::remote::WireRole::Companion,
            _ => crate::remote::WireRole::Owner,
        };
        Self::seat(desk, phone, wire).await
    }

    /// The window of `of`, a desktop of the Space, on `desk`: seated by
    /// the member list alone, with no pairing of its own.
    async fn window_of(desk: &Linked, of: &Linked) -> Self {
        let phone = desk
            .remote
            .member_seat(&desk_key(of))
            .expect("a desktop of the Space opens every desk of it");
        Self::seat(desk, phone, crate::remote::WireRole::Owner).await
    }

    async fn seat(
        desk: &Linked,
        phone: crate::remote::Phone,
        role: crate::remote::WireRole,
    ) -> Self {
        use tokio_tungstenite::tungstenite::protocol::Role;
        let mut agents = desk.remote.agents().unwrap().clone();
        agents.parts.remote = Arc::downgrade(&desk.remote);
        let (client, server) = tokio::io::duplex(1 << 20);
        let server =
            tokio_tungstenite::WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let socket =
            tokio_tungstenite::WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let id = desk.remote.status_desktop_id();
        let serving = tokio::spawn(async move {
            let _ = crate::wire::seated_phone_v2(server, agents, phone, role, &id).await;
        });
        let mut seat = Self {
            socket,
            serving,
            next: 0,
            replies: HashMap::new(),
            snapshots: HashMap::new(),
        };
        let hello = seat.frame().await;
        assert_eq!(hello["type"], "hello", "{hello}");
        seat
    }

    async fn frame(&mut self) -> Value {
        use futures_util::StreamExt;
        let frame = tokio::time::timeout(Duration::from_secs(30), self.socket.next())
            .await
            .expect("the desk sends a frame")
            .expect("the seat stays connected")
            .unwrap();
        serde_json::from_str(frame.to_text().unwrap()).unwrap()
    }

    /// Reads one frame into the replies or the snapshots.
    async fn read(&mut self) {
        let frame = self.frame().await;
        if let Some(sub) = frame["sub"].as_i64() {
            if let Some(snapshot) = frame.get("snapshot") {
                self.snapshots.insert(sub, snapshot.clone());
            }
        } else if let Some(id) = frame["id"].as_i64() {
            self.replies.insert(id, frame);
        }
    }

    async fn send(&mut self, frame: Value) -> Result<Value, String> {
        use futures_util::SinkExt;
        self.next += 1;
        let id = self.next;
        let mut frame = frame;
        frame["id"] = json!(id);
        self.socket
            .send(tokio_tungstenite::tungstenite::Message::text(
                frame.to_string(),
            ))
            .await
            .unwrap();
        loop {
            if let Some(reply) = self.replies.remove(&id) {
                return if reply["ok"] == true {
                    Ok(reply.get("result").cloned().unwrap_or(Value::Null))
                } else {
                    Err(reply["error"].as_str().unwrap_or_default().to_owned())
                };
            }
            self.read().await;
        }
    }

    async fn command(&mut self, cmd: &str, params: Value) -> Result<Value, String> {
        self.send(json!({"cmd": cmd, "params": params})).await
    }

    /// Subscribes to a view, answering its id.
    async fn watch(&mut self, view: &str) -> Result<i64, String> {
        let id = self.next + 1;
        self.send(json!({"sub": {"view": view}})).await.map(|_| id)
    }

    /// The subscription's snapshot once `wanted` holds of it.
    async fn until(&mut self, sub: i64, wanted: impl Fn(&Value) -> bool) -> Value {
        loop {
            if let Some(snapshot) = self.snapshots.get(&sub)
                && wanted(snapshot)
            {
                return snapshot.clone();
            }
            self.read().await;
        }
    }

    /// The person closes this seat's app.
    fn close(self) {
        self.serving.abort();
    }
}

/// A desk that does not answer its listing in time is listed as silent,
/// whichever of the two deadlines on the way ends the wait first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_desk_that_does_not_answer_its_listing_is_listed_as_silent() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    // Studio answers a listing only once it has read its setting, under
    // this lock: held here, it says nothing for four seconds.
    let (studio, (taken, held)) = (t.studio.remote.clone(), std::sync::mpsc::channel());
    let holder = std::thread::spawn(move || {
        let _access = lock(&studio.access);
        taken.send(()).unwrap();
        std::thread::sleep(Duration::from_secs(4));
    });
    held.recv().unwrap();
    assert_eq!(
        t.entry(&tools).await,
        json!({"name": t.studio_name(), "canWork": false, "why": "It did not answer."})
    );
    tokio::task::spawn_blocking(move || holder.join().unwrap())
        .await
        .unwrap();
    assert!(t.listed(&tools).await);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_turn_reaches_the_other_desk_through_mcp_without_a_second_model() {
    let t = Trial::new().await;
    t.allow(DeskMode::Never);
    let tools = t.begin().await;
    // A desk that never allows it is listed with the reason, by name.
    assert_eq!(
        t.entry(&tools).await,
        json!({"name": t.studio_name(), "canWork": false, "why": "It does not let teammates on other desks work there. The person can change that in Settings › Space, on that desk's row (Teammates on other desks can work here), from any desktop of the Space or from their phone."})
    );
    t.allow(DeskMode::Always);
    assert_eq!(
        t.entry(&tools).await,
        json!({"name": t.studio_name(), "canWork": true})
    );
    let listed = tools.desk(&json!({"tool":"list"})).await.unwrap();
    assert!(!listed.contains(t.project.path().to_str().unwrap()));
    let served = crate::mcp::server::serve(tools.clone()).await.unwrap();
    let client = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("desk-test", "1"),
    )
    .serve(StreamableHttpClientTransport::with_client(
        reqwest::Client::default(),
        StreamableHttpClientTransportConfig::with_uri(served.url()).auth_header(served.token()),
    ))
    .await
    .unwrap();
    // Each tool is offered with its own arguments and the desk it runs on.
    let offered = client.list_all_tools().await.unwrap();
    assert!(!offered.iter().any(|t| t.name == "use_desk"));
    for (name, schema) in crate::hands::schemas() {
        let tool = offered
            .iter()
            .find(|t| t.name == format!("desk_{name}"))
            .unwrap_or_else(|| panic!("desk_{name}"));
        let theirs = Value::Object(tool.input_schema.as_ref().clone());
        let mut ours = schema;
        ours["properties"]["desk"] = theirs["properties"]["desk"].clone();
        assert_eq!(theirs["properties"], ours["properties"], "{name}");
        assert_eq!(theirs["required"][0], "desk", "{name}");
        let says = tool.description.as_deref().unwrap();
        assert!(says.contains("on another desk of this Space"), "{says}");
        assert!(says.contains("as that desk's user"), "{says}");
        assert!(says.contains("may be asked to allow it"), "{says}");
    }
    // The desk is named as the list shows it.
    let mut edit = t.edit();
    edit["desk"] = json!(t.studio_name());
    let mut edit = edit.as_object().unwrap().clone();
    edit.remove("tool");
    let called = client
        .peer()
        .call_tool(CallToolRequestParams::new("desk_edit").with_arguments(edit))
        .await
        .unwrap();
    assert_ne!(called.is_error, Some(true), "{called:?}");
    assert!(
        tools
            .desk(&t.read())
            .await
            .unwrap()
            .contains(".padding(16)")
    );
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(16)"
    );
    assert_eq!(
        fs::read_to_string(t.home.root.path().join("decoy").join(FILE)).unwrap(),
        "home copy"
    );
    assert!(!t.studio.room.has_session("ada"));
    assert_eq!(t.cards(), []);
    // A desk that is not in the Space is no desk, and the old tool is gone.
    let mut nowhere = t.read();
    nowhere["desk"] = json!("Nowhere");
    assert!(
        tools
            .desk(&nowhere)
            .await
            .unwrap_err()
            .starts_with("No desk in this Space")
    );
    assert!(
        tools
            .call("use_desk", &json!({"action":"list"}))
            .await
            .is_err()
    );
    client.cancel().await.ok();
    t.gate.add_permits(10);
    until("the turn ended", || t.home.room.desk_turn("bob").is_err()).await;
    assert!(tools.desk(&t.read()).await.is_err());
}

#[tokio::test]
async fn approval_is_local_one_use_and_never_blocks_other_messages() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let edit = t.edit();
    let run = || {
        let tools = tools.clone();
        let read = t.read();
        tokio::spawn(async move { tools.desk(&read).await })
    };
    let activity = t.studio.remote.watch_access();
    let first = run();
    let card = t.card().await;
    assert_eq!(
        (card.name.as_str(), card.action.as_str(), card.text.as_str()),
        ("Bob", "read", FILE)
    );
    // What waits on a card has not started, and is not listed as running.
    assert!(activity.borrow().is_empty());
    assert!(t.listed(&tools).await);
    t.answer(&card.id, DeskAnswer::Once).unwrap();
    assert!(first.await.unwrap().unwrap().contains(".padding(8)"));
    assert!(t.answer(&card.id, DeskAnswer::Once).is_err());
    let second = run();
    let fresh = t.waiting().await;
    assert_ne!(fresh, card.id);
    t.answer(&fresh, DeskAnswer::Deny).unwrap();
    assert!(second.await.unwrap().is_err());
    t.studio.remote.a_minute_later();
    let write = tokio::spawn(async move { tools.desk(&edit).await });
    let card = t.card().await;
    assert_eq!(
        (card.removed.as_deref(), card.added.as_deref()),
        (Some(".padding(8)"), Some(".padding(16)"))
    );
    // Stop is for what runs. The setting ends what waits.
    assert!(t.studio.remote.stop_project(&card.id).is_err());
    t.allow(DeskMode::Never);
    assert!(write.await.unwrap().is_err());
    assert_eq!(t.cards(), []);
    assert!(activity.borrow().is_empty());
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test]
async fn closing_a_turn_or_reconnecting_drops_the_open_question() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let run = || {
        let tools = tools.clone();
        let read = t.read();
        tokio::spawn(async move { tools.desk(&read).await })
    };
    let read = run();
    let old = t.waiting().await;
    let links = t.studio.room.links();
    let peer = id(&t.home);
    let generation = links.live_generation(&peer).unwrap();
    links.reopen(&peer);
    assert!(read.await.unwrap().is_err());
    // Each end takes the other's hello on the new channel by itself, in
    // either order: Home asks only once it has Studio's too, or its read is
    // refused there, before it is sent, and no card comes.
    let studio = id(&t.studio);
    let home = t.home.room.links();
    until("next authenticated channel at both ends", || {
        links
            .live_generation(&peer)
            .is_some_and(|g| g != generation)
            && links.takes(&peer, linked::DESK_MCP) == Some(true)
            && home.live_generation(&studio).is_some()
            && home.takes(&studio, linked::DESK_MCP) == Some(true)
            && home.takes(&studio, linked::DESK_WORK) == Some(true)
            && knows_on(&t.home, &studio, "Ada")
    })
    .await;
    assert!(t.listed(&tools).await);
    assert!(t.answer(&old, DeskAnswer::Once).is_err());
    // Both ends dial after a drop, and where both get through the link keeps
    // one channel and closes the other: a read sent on that one is refused,
    // and is asked again.
    let next = loop {
        let next = run();
        until("a card is waiting, or the read was refused", || {
            !t.cards().is_empty() || next.is_finished()
        })
        .await;
        if !t.cards().is_empty() {
            break next;
        }
        assert!(next.await.unwrap().is_err());
    };
    let waiting = t.waiting().await;
    t.home.room.cancel("bob").unwrap();
    assert!(next.await.unwrap().is_err());
    until("cancel reached target", || t.cards().is_empty()).await;
    assert!(t.answer(&waiting, DeskAnswer::Once).is_err());
}

#[tokio::test]
async fn desk_teammate_and_direct_turn_are_all_required() {
    let t = Trial::new().await;
    let third = server("cleo", "Cleo").await;
    linked_by(&t.studio, &third).await;
    until("third desk", || knows_on(&t.studio, &id(&third), "Cleo")).await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let args = t.read();
    for other in [
        tools.clone().for_run(),
        tools.clone().for_job("job"),
        tools.clone().for_work("work"),
        TeammateTools::new(&t.home.room, "bob"),
    ] {
        assert!(other.desk(&args).await.is_err());
    }
    let mut forged = args.clone();
    forged["teammate"] = "other".into();
    assert!(tools.desk(&forged).await.is_err());
    let input = crate::hands::Call::new("read", &json!({"path": FILE})).unwrap();
    let raw = |d: &Linked, who: &str, target: &str| {
        let links = d.room.links();
        let rpc = input.rpc(
            &Uuid::new_v4().to_string(),
            Some(crate::contract::Reach::Machine),
        );
        let params =
            json!({"target":target,"teammate":who,"turn":Uuid::new_v4().to_string(),"request":rpc});
        let to = id(&t.studio);
        async move { links.call(&to, "federation.mcp", params).await }
    };
    // Another desk cannot ask as Bob, nobody asks as a teammate its desk
    // does not have, and a request for another desk is not run here.
    // (Cleo asking from her own desk is a teammate of the Space like Bob.)
    for (peer, who, dest) in [
        (&third, "bob", id(&t.studio)),
        (&t.home, "cleo", id(&t.studio)),
        (&t.home, "bob", id(&t.home)),
    ] {
        assert!(matches!(
            raw(peer, who, &dest).await,
            Err(linked::CallError::Refused(_))
        ));
    }
    assert!(tools.desk(&args).await.is_ok());
    t.studio.remote.space_set_comms(false).unwrap();
    assert!(tools.desk(&args).await.is_err());
    assert_eq!(t.cards(), []);
    t.home.room.cancel("bob").unwrap();
}

#[cfg(target_os = "macos")]
mod clients;
mod continuity;
mod in_process;
mod processes;
#[cfg(unix)]
mod reach;
mod server;
mod work;

#[tokio::test]
async fn the_native_agy_approval_mode_does_not_answer_the_other_desks_card() {
    let mut bob = persona("bob");
    bob.backend_id = "antigravity-acp".into();
    bob.mode_id = Some(crate::driver::acp::modes::AGY_APPROVE.into());
    let t = Trial::for_persona(bob).await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let edit = t.edit();
    let action = tokio::spawn(async move { tools.desk(&edit).await });
    let pending = t.waiting().await;
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    t.answer(&pending, DeskAnswer::Deny).unwrap();
    assert!(action.await.unwrap().is_err());
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test]
async fn dropping_a_member_with_a_pending_edit_ends_its_card() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let edit = t.edit();
    let actor = tools.clone();
    let task = tokio::spawn(async move { actor.desk(&edit).await });
    let waiting = t.waiting().await;
    let (_, change) = t
        .studio
        .remote
        .remove_member(&desk_key(&t.home), false)
        .unwrap();
    t.studio.remote.members_changed(&change);
    assert!(task.await.unwrap().is_err());
    until("the card disappeared", || t.cards().is_empty()).await;
    assert!(t.answer(&waiting, DeskAnswer::Once).is_err());
    // A desk that is no longer a member is not listed the computer, and
    // the id it held opens nothing.
    assert!(tools.desk(&t.read()).await.is_err());
    assert_eq!(t.cards(), []);
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    t.home.room.cancel("bob").unwrap();
}
