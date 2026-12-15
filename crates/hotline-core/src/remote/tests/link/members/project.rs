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
        Self {
            studio,
            home,
            project,
            model,
            gate,
        }
    }

    /// Sets Studio's one setting. A desktop starts on Ask every time.
    fn allow(&self, mode: DeskMode) {
        self.studio.remote.set_work_home(self.project.path());
        assert_eq!(self.studio.remote.desk_work(Some(mode)), Ok(mode));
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
        self.studio.remote.answer_work(ask, answer)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_turn_reaches_the_other_desk_through_mcp_without_a_second_model() {
    let t = Trial::new().await;
    t.allow(DeskMode::Never);
    let tools = t.begin().await;
    // A desk that never allows it is listed with the reason, by name.
    assert_eq!(
        t.entry(&tools).await,
        json!({"name": t.studio_name(), "canWork": false, "why": "It does not let teammates on other desks work there. The person can change that in Settings, under Devices, on that desk."})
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
    until("next authenticated channel", || {
        links
            .live_generation(&peer)
            .is_some_and(|g| g != generation)
            && links.takes(&peer, linked::DESK_MCP) == Some(true)
            && knows_on(&t.home, &id(&t.studio), "Ada")
    })
    .await;
    assert!(t.answer(&old, DeskAnswer::Once).is_err());
    let next = run();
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
