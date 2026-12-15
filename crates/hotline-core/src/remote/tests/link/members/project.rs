//! Exercise the receiving handler over real sealed links and the home
//! handler through a live DM, including its ACP-facing MCP server.
use super::*;
use crate::contract::{DeskGrant, DeskPolicy};
use crate::hands::Input;
use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation},
    transport::streamable_http_client::{
        StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
    },
};
use tokio::sync::Semaphore;

const FILE: &str = "Header.swift";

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
        Self {
            studio,
            home,
            project,
            model,
            gate,
        }
    }

    fn allow(&self, policy: DeskPolicy, writable: bool) -> DeskGrant {
        let choice = self
            .studio
            .remote
            .desk_teammates()
            .into_iter()
            .find(|c| c.persona_id == "bob")
            .unwrap();
        self.studio
            .remote
            .grant_project(
                &choice,
                self.project.path().to_str().unwrap(),
                writable,
                false,
                policy,
            )
            .unwrap()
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
        assert!(tools.offered_names().iter().any(|s| s == "use_desk"));
        tools
    }

    fn read(&self, g: &DeskGrant) -> Value {
        json!({"action":"read","desk":id(&self.studio),"grant":g.id,"path":FILE})
    }

    fn edit(&self, g: &DeskGrant) -> Value {
        json!({"action":"edit","desk":id(&self.studio),"grant":g.id,"path":FILE,"old_text":".padding(8)","new_text":".padding(16)"})
    }

    async fn waiting(&self) -> String {
        until("a local approval is waiting", || {
            self.studio
                .remote
                .desk_access()
                .unwrap()
                .active
                .iter()
                .any(|o| o.pending)
        })
        .await;
        self.studio.remote.desk_access().unwrap().active[0]
            .id
            .clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_turn_reaches_one_project_through_mcp_without_a_second_model() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    let list = json!({"action":"list"});
    let denied = tools.call("use_desk", &list).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&denied).unwrap()["desks"],
        json!([])
    );
    let grant = t.allow(DeskPolicy::Always, true);
    let available = tools.call("use_desk", &list).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&available).unwrap()["desks"][0]["grant"],
        grant.id
    );
    assert!(!available.contains(t.project.path().to_str().unwrap()));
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
    assert!(
        client
            .list_all_tools()
            .await
            .unwrap()
            .iter()
            .any(|t| t.name == "use_desk")
    );
    let called = client
        .peer()
        .call_tool(
            CallToolRequestParams::new("use_desk")
                .with_arguments(t.edit(&grant).as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert_ne!(called.is_error, Some(true), "{called:?}");
    let receipt: Value = serde_json::from_str(&called.content[0].as_text().unwrap().text).unwrap();
    let result=tools.call("use_desk",&json!({"action":"status","operation":receipt["operation"],"desk":id(&t.studio),"grant":grant.id})).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&result).unwrap()["state"],
        "done"
    );
    assert!(
        tools
            .call("use_desk", &t.read(&grant))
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
    // Even if the file changes back, a replay cannot apply twice.
    fs::write(t.project.path().join(FILE), ".padding(8)").unwrap();
    assert!(tools.call("use_desk", &t.edit(&grant)).await.is_err());
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    client.cancel().await.ok();
    t.gate.add_permits(10);
    until("the turn ended", || t.home.room.desk_turn("bob").is_err()).await;
    assert!(tools.call("use_desk", &t.read(&grant)).await.is_err());
}

#[tokio::test]
async fn approval_is_local_one_use_and_never_blocks_other_messages() {
    let t = Trial::new().await;
    let grant = t.allow(DeskPolicy::Ask, true);
    let tools = t.begin().await;
    let edit = t.edit(&grant);
    let run = || {
        let tools = tools.clone();
        let read = t.read(&grant);
        tokio::spawn(async move { tools.call("use_desk", &read).await })
    };
    let activity = t.studio.remote.watch_access();
    assert!(activity.borrow().is_empty());
    let first = run();
    let id = t.waiting().await;
    assert_eq!(activity.borrow()[0].id, id);
    assert_eq!(activity.borrow()[0].name, "Bob");
    let list = tools
        .call("use_desk", &json!({"action":"list"}))
        .await
        .unwrap();
    assert!(list.contains(&grant.id));
    t.studio.remote.decide_project(&id, true).unwrap();
    assert!(first.await.unwrap().unwrap().contains(".padding(8)"));
    assert!(t.studio.remote.decide_project(&id, true).is_err());
    let second = run();
    let fresh = t.waiting().await;
    assert_ne!(fresh, id);
    t.studio.remote.decide_project(&fresh, false).unwrap();
    assert!(second.await.unwrap().is_err());
    let third = run();
    let fresh = t.waiting().await;
    t.studio.remote.stop_project(&fresh).unwrap();
    assert!(third.await.unwrap().is_err());
    let write = tokio::spawn(async move { tools.call("use_desk", &edit).await });
    t.waiting().await;
    assert_eq!(
        activity.borrow()[0].replacement.as_deref(),
        Some(".padding(16)")
    );
    assert_eq!(activity.borrow()[0].detail, ".padding(8)");
    t.studio.remote.revoke_project(&grant.id).unwrap();
    assert!(write.await.unwrap().is_err());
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
    let grant = t.allow(DeskPolicy::Ask, true);
    let tools = t.begin().await;
    let run = || {
        let tools = tools.clone();
        let read = t.read(&grant);
        tokio::spawn(async move { tools.call("use_desk", &read).await })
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
    assert!(t.studio.remote.decide_project(&old, true).is_err());
    let next = run();
    let waiting = t.waiting().await;
    t.home.room.cancel("bob").unwrap();
    assert!(next.await.unwrap().is_err());
    until("cancel reached target", || {
        t.studio.remote.desk_access().unwrap().active.is_empty()
    })
    .await;
    assert!(t.studio.remote.decide_project(&waiting, true).is_err());
}

#[tokio::test]
async fn desk_teammate_path_grant_and_direct_turn_are_all_required() {
    let t = Trial::new().await;
    let third = server("cleo", "Cleo").await;
    linked_by(&t.studio, &third).await;
    until("third desk", || knows_on(&t.studio, &id(&third), "Cleo")).await;
    let g = t.allow(DeskPolicy::Always, false);
    let tools = t.begin().await;
    let args = t.read(&g);
    for other in [
        tools.clone().for_run(),
        tools.clone().for_job("job"),
        tools.clone().for_work("work"),
        TeammateTools::new(&t.home.room, "bob"),
    ] {
        assert!(other.call("use_desk", &args).await.is_err());
    }
    let mut forged = args.clone();
    forged["teammate"] = "other".into();
    assert!(tools.call("use_desk", &forged).await.is_err());
    let input: Input = serde_json::from_value(args.clone()).unwrap();
    let raw = |d: &Linked, who: &str, target: &str, path: &str| {
        let links = d.room.links();
        let mut rpc = input.rpc(&Uuid::new_v4().to_string());
        rpc["params"]["arguments"]["path"] = path.into();
        let params =
            json!({"target":target,"teammate":who,"turn":Uuid::new_v4().to_string(),"request":rpc});
        let to = id(&t.studio);
        async move { links.call(&to, "federation.mcp", params).await }
    };
    for (peer, who, dest, path) in [
        (&third, "bob", id(&t.studio), FILE),
        (&third, "cleo", id(&t.studio), FILE),
        (&t.home, "cleo", id(&t.studio), FILE),
        (&t.home, "bob", id(&t.home), FILE),
        (&t.home, "bob", id(&t.studio), "../Header.swift"),
    ] {
        assert!(matches!(
            raw(peer, who, &dest, path).await,
            Err(linked::CallError::Refused(_))
        ));
    }
    assert!(tools.call("use_desk", &t.edit(&g)).await.is_err());
    let fresh = t.allow(DeskPolicy::Always, false);
    assert!(tools.call("use_desk", &args).await.is_err());
    assert!(tools.call("use_desk", &t.read(&fresh)).await.is_ok());
    t.studio.remote.space_set_comms(false).unwrap();
    assert!(tools.call("use_desk", &t.read(&fresh)).await.is_err());
    t.home.room.cancel("bob").unwrap();
}

#[cfg(target_os = "macos")]
mod clients;
mod continuity;
mod in_process;
mod processes;
mod work;

#[tokio::test]
async fn the_native_agy_approval_mode_cannot_widen_a_remote_project_grant() {
    let mut bob = persona("bob");
    bob.backend_id = "antigravity-acp".into();
    bob.mode_id = Some(crate::driver::acp::modes::AGY_APPROVE.into());
    let t = Trial::for_persona(bob).await;
    let read_only = t.allow(DeskPolicy::Always, false);
    let tools = t.begin().await;
    assert!(tools.call("use_desk", &t.read(&read_only)).await.is_ok());
    assert!(tools.call("use_desk", &t.edit(&read_only)).await.is_err());
    let ask = t.allow(DeskPolicy::Ask, true);
    let edit = t.edit(&ask);
    let action = tokio::spawn(async move { tools.call("use_desk", &edit).await });
    let pending = t.waiting().await;
    t.studio.remote.decide_project(&pending, false).unwrap();
    assert!(action.await.unwrap().is_err());
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test]
async fn dropping_a_member_with_a_pending_edit_also_retires_the_grant() {
    let t = Trial::new().await;
    let grant = t.allow(DeskPolicy::Ask, true);
    let tools = t.begin().await;
    let edit = t.edit(&grant);
    let task = tokio::spawn(async move { tools.call("use_desk", &edit).await });
    let waiting = t.waiting().await;
    let (_, change) = t
        .studio
        .remote
        .remove_member(&desk_key(&t.home), false)
        .unwrap();
    t.studio.remote.members_changed(&change);
    assert!(task.await.unwrap().is_err());
    until("the question disappeared", || {
        t.studio.remote.watch_access().borrow().is_empty()
    })
    .await;
    assert!(t.studio.remote.decide_project(&waiting, true).is_err());
    let access = t.studio.remote.desk_access().unwrap();
    assert_eq!(access.grants, [] as [DeskGrant; 0]);
    assert_eq!(
        t.studio.remote.desk_teammates(),
        [] as [crate::contract::DeskTeammate; 0]
    );
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    t.home.room.cancel("bob").unwrap();
}
