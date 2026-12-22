//! One desk's own MCP server shared with its Space over real sealed links:
//! the host keeps the server and what it signs in with, a teammate it
//! chose on another desk calls it through a door on that desk, and nobody
//! else gets through.
use super::*;
use crate::contract::{PolicyMode, SpaceToolState, SpaceTools};
use crate::hands::journal::Journal;
use crate::log::StreamId;
use crate::mcp::{HttpAuth, McpTransport};
use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation},
    service::RunningService,
    transport::streamable_http_client::{
        StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
    },
};

const SECRET: &str = "sk-space-tools-must-stay-on-studio";
const CALLS: &str = "space-tool-calls.sqlite3";
const DENIED: &str = "This shared server is not available to this teammate.";

/// Studio, a desktop, runs Search and shares it; Cleo on Beastie is the
/// teammate it may choose; Bob on Powerhouse is in the Space and never is.
struct Trial {
    studio: Linked,
    powerhouse: Linked,
    beastie: Linked,
    cleo: Arc<Fake>,
    calls: PathBuf,
    _scratch: tempfile::TempDir,
}

/// A served desk with one teammate whose agents the test can read.
async fn served(id: &str, name: &str, mcp: PolicyMode) -> (Linked, Arc<Fake>) {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let mut teammate = persona(id);
    teammate.name = name.into();
    teammate.mcp_policy.mode = mcp;
    enrol(&log, &teammate);
    let model = Fake::new(answers(name));
    let desk = serve_with(
        root,
        Arc::new(MemoryStore::default()),
        loopback(),
        model.clone(),
    )
    .await;
    (desk, model)
}

impl Trial {
    async fn new() -> Self {
        Self::with(PolicyMode::All).await
    }

    /// The trial with Cleo's own MCP servers set to `mcp`.
    async fn with(mcp: PolicyMode) -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let calls = scratch.path().join("calls");
        let search = json!({
            "id": "search", "name": "Search",
            "command": crate::test_support::echo_command(), "args": [],
            "env": {"HOTLINE_ECHO_RECORD": calls, "HOTLINE_ECHO_SECRET": SECRET},
        });
        Self::of(desk("ada", "Ada").await, search, mcp, scratch).await
    }

    /// The trial with `search` as the server `studio` runs.
    async fn of(
        studio: Linked,
        search: Value,
        mcp: PolicyMode,
        scratch: tempfile::TempDir,
    ) -> Self {
        let calls = scratch.path().join("calls");
        studio
            .log
            .append(
                &StreamId::Room,
                &json!({"kind": "setting", "id": "mcpServers", "value": [search]}),
            )
            .unwrap();
        let powerhouse = server("bob", "Bob").await;
        let (beastie, cleo) = served("cleo", "Cleo", mcp).await;
        linked_by(&studio, &powerhouse).await;
        linked_by(&studio, &beastie).await;
        until("both servers know Studio's teammate", || {
            knows_on(&powerhouse, &id(&studio), "Ada") && knows_on(&beastie, &id(&studio), "Ada")
        })
        .await;
        until("Studio knows both teammates", || {
            knows_on(&studio, &id(&powerhouse), "Bob") && knows_on(&studio, &id(&beastie), "Cleo")
        })
        .await;
        Self {
            studio,
            powerhouse,
            beastie,
            cleo,
            calls,
            _scratch: scratch,
        }
    }

    async fn view(desk: &Linked) -> SpaceTools {
        desk.remote.space_tools().await.unwrap()
    }

    /// Shares Search with the Space. Each teammate's local `mcpPolicy` decides access.
    async fn share_with_cleo(&self) -> String {
        self.studio.remote.share_tool("search", true).unwrap();
        let view = Self::view(&self.studio).await;
        let search = view.local.iter().find(|s| s.server == "search").unwrap();
        search.id.clone().unwrap()
    }

    /// Waits until `desk`'s view of the Space's tools, or its lack of one,
    /// says what `holds` wants.
    async fn until_view(desk: &Linked, what: &str, holds: impl Fn(Option<&SpaceTools>) -> bool) {
        let deadline = tokio::time::Instant::now() + crate::test_support::PATIENCE;
        while !holds(desk.remote.space_tools().await.ok().as_ref()) {
            assert!(tokio::time::Instant::now() < deadline, "never: {what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Until `desk` has heard Search from Studio, granted to `who`.
    async fn until_heard(desk: &Linked, who: Option<&str>) {
        Self::until_view(desk, "Search heard", |view| {
            view.is_some_and(|view| {
                view.shared.iter().any(|s| {
                    s.name == "Search"
                        && s.state == SpaceToolState::Ready
                        && s.teammates.iter().map(String::as_str).eq(who)
                })
            })
        })
        .await;
    }

    /// Cleo's door to Search, from the start Beastie made, connected.
    async fn door(&self) -> RunningService<rmcp::RoleClient, ClientConfig> {
        let search = self
            .cleo
            .latest_mcps()
            .into_iter()
            .find(|s| s.name == "Search")
            .expect("Cleo's start has Search");
        assert!(search.id.starts_with("space:"));
        assert!(crate::remote::is_shared_server_id(&search.id));
        let McpTransport::Http {
            url,
            auth: HttpAuth::Bearer { token },
        } = search.transport
        else {
            panic!("a shared server is a loopback door");
        };
        assert!(url.starts_with("http://127.0.0.1:"), "{url}");
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("space-tools-test", "1"),
        )
        .serve(StreamableHttpClientTransport::with_client(
            reqwest::Client::default(),
            StreamableHttpClientTransportConfig::with_uri(url).auth_header(token),
        ))
        .await
        .unwrap()
    }

    /// The lines Search's process saw, one a call.
    fn ran(&self) -> Vec<String> {
        fs::read_to_string(&self.calls)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// A question put straight on `from`'s channel to Studio, as a desk
    /// that ignores its own checks would.
    async fn raw(
        &self,
        from: &Linked,
        who: &str,
        params: Value,
    ) -> Result<Value, linked::CallError> {
        let op = Uuid::new_v4().to_string();
        let request =
            json!({"jsonrpc": "2.0", "id": op, "method": "hotline/tools", "params": params});
        let envelope = json!({"target": id(&self.studio), "teammate": who,
            "turn": Uuid::new_v4().to_string(), "request": request});
        from.room
            .links()
            .call(&id(&self.studio), "federation.mcp", envelope)
            .await
    }
}

fn said(result: &rmcp::model::CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|block| block.as_text().map(|text| text.text.clone()))
        .collect()
}

async fn shout(
    door: &RunningService<rmcp::RoleClient, ClientConfig>,
    text: &str,
) -> rmcp::model::CallToolResult {
    let arguments = json!({"text": text}).as_object().unwrap().clone();
    door.call_tool(CallToolRequestParams::new("shout").with_arguments(arguments))
        .await
        .unwrap()
}

fn refused(answer: Result<Value, linked::CallError>) -> String {
    match answer {
        Err(linked::CallError::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

/// Every file under `root`, read as bytes, for what must never be there.
fn every_file(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if let Ok(bytes) = fs::read(&path) {
                files.push((path, bytes));
            }
        }
    }
    files
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chosen_teammate_calls_a_shared_server_and_nobody_else_gets_through() {
    let t = Trial::new().await;
    let shared = t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    // Q2: sharing exposes the server to all Space desks; each teammate's local mcpPolicy governs access.
    Trial::until_heard(&t.powerhouse, Some("bob")).await;
    t.beastie.room.start("cleo").await.unwrap();
    let door = t.door().await;
    let tools = door.list_all_tools().await.unwrap();
    assert_eq!(
        tools.iter().map(|t| t.name.as_ref()).collect::<Vec<_>>(),
        ["shout"]
    );
    let answer = shout(&door, "hello").await;
    assert_eq!(said(&answer), "HELLO");
    assert_ne!(answer.is_error, Some(true));
    // Studio's process has what it signs in with; Beastie never held it.
    assert_eq!(said(&shout(&door, "secret-set").await), "true");
    assert_eq!(t.ran(), ["hello", "secret-set"]);
    let list = json!({"action": "list", "server": shared, "revision": 0});
    let view = Trial::view(&t.studio).await;
    assert_eq!(view.local[0].grants, []);
    let catalog = t
        .raw(&t.beastie, "space", json!({"action": "catalog"}))
        .await
        .unwrap();
    // Never project peer rosters into Offer.granted.
    assert_eq!(catalog["result"]["servers"][0]["granted"], json!([]));
    let revision = catalog["result"]["servers"][0]["revision"]
        .as_u64()
        .unwrap();
    let call = |server: &str, revision: u64| {
        json!({"action": "call", "server": server, "revision": revision,
            "tool": "shout", "arguments": {"text": "forged"}})
    };
    let bob_reply = t
        .raw(&t.powerhouse, "bob", call(&shared, revision))
        .await
        .unwrap();
    assert_eq!(bob_reply["result"]["text"], "FORGED");
    // A teammate Beastie does not have, named by Beastie's channel.
    assert_eq!(
        refused(t.raw(&t.beastie, "bob", call(&shared, revision)).await),
        DENIED
    );
    // A revision Studio has moved past.
    assert!(
        refused(t.raw(&t.beastie, "cleo", call(&shared, revision + 1)).await).contains("changed")
    );
    // A server by its settings id, or one never shared, is nothing.
    for server in ["search", &Uuid::new_v4().to_string()] {
        assert_eq!(
            refused(t.raw(&t.beastie, "cleo", call(server, revision)).await),
            DENIED
        );
    }
    // Fields past the four a call has are refused whole.
    let mut extra = list.clone();
    extra["path"] = "/etc".into();
    assert_eq!(refused(t.raw(&t.beastie, "cleo", extra).await), DENIED);
    assert_eq!(t.ran(), ["hello", "secret-set", "forged"]);
    // With comms off nothing crosses, and nothing runs.
    t.studio.remote.space_set_comms(false).unwrap();
    let off = shout(&door, "while-off").await;
    assert_eq!(off.is_error, Some(true));
    t.studio.remote.space_set_comms(true).unwrap();
    assert_eq!(t.ran(), ["hello", "secret-set", "forged"]);
    // Each answered call is settled at both ends.
    let (studio_calls, beastie_calls) = (
        Journal::at(t.studio.root.path(), CALLS).unwrap(),
        Journal::at(t.beastie.root.path(), CALLS).unwrap(),
    );
    assert_eq!(studio_calls.states(true)[..3], ["done", "done", "done"]);
    // The call made with comms off was refused here or there, never run.
    let here = beastie_calls.states(false);
    assert_eq!(here[..2], ["done", "done"]);
    assert!(here[2..].iter().all(|state| state == "denied"), "{here:?}");
    // Neither what Search signs in with nor where it runs left Studio.
    let command = crate::test_support::echo_command();
    for desk in [&t.beastie, &t.powerhouse] {
        for (path, bytes) in every_file(desk.root.path()) {
            assert!(!holds(&bytes, SECRET), "{path:?}");
            assert!(!holds(&bytes, &command), "{path:?}");
        }
    }
    for (path, bytes) in every_file(t.studio.root.path()) {
        if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("space-tool")
        {
            assert!(!holds(&bytes, SECRET), "{path:?}");
        }
    }
    for desk in [&t.studio, &t.beastie, &t.powerhouse] {
        let view = serde_json::to_string(&Trial::view(desk).await).unwrap();
        assert!(!view.contains(SECRET) && !view.contains(&command), "{view}");
    }
    door.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_or_unsharing_restarts_the_teammate_without_it_and_closes_the_door() {
    let t = Trial::new().await;
    let shared = t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    t.beastie.room.start("cleo").await.unwrap();
    let door = t.door().await;
    assert_eq!(said(&shout(&door, "before").await), "BEFORE");
    t.studio.remote.share_tool("search", false).unwrap();
    until("Cleo restarted without Search", || {
        !t.cleo.latest_mcps().iter().any(|s| s.name == "Search")
    })
    .await;
    // The old door is closed with the start it belonged to.
    assert!(door.list_all_tools().await.is_err());
    assert_eq!(t.ran(), ["before"]);
    Trial::until_view(&t.beastie, "Search unheard", |view| {
        view.is_some_and(|view| view.shared.is_empty())
    })
    .await;
    assert!(Trial::view(&t.studio).await.local[0].id.is_none());
    let call = json!({"action": "call", "server": shared, "revision": 0,
        "tool": "shout", "arguments": {"text": "unshared"}});
    assert_eq!(refused(t.raw(&t.beastie, "cleo", call).await), DENIED);
    assert_eq!(t.ran(), ["before"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_reply_reads_outcome_unknown_and_the_call_runs_once() {
    let t = Trial::new().await;
    t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    t.beastie.room.start("cleo").await.unwrap();
    let door = Arc::new(t.door().await);
    let slow = tokio::spawn({
        let door = door.clone();
        async move { shout(&door, "slow").await }
    });
    until("Search is running the slow call", || t.ran() == ["slow"]).await;
    let links = t.beastie.room.links();
    links.reopen(&id(&t.studio));
    let answer = slow.await.unwrap();
    let text = said(&answer);
    assert_eq!(answer.is_error, Some(true));
    assert!(text.starts_with("Outcome unknown."), "{text}");
    assert!(text.contains("It was not repeated."), "{text}");
    let call = text
        .trim_end_matches('.')
        .rsplit("Call ")
        .next()
        .unwrap()
        .to_owned();
    assert!(crate::hands::uuid(&call), "{text}");
    // Only the host's answer settles a call; this desk never had one.
    let here = Journal::at(t.beastie.root.path(), CALLS).unwrap();
    assert_eq!(here.state_of(&call, false).as_deref(), Some("uncertain"));
    // The channel comes back and nothing ran a second time.
    until("the channel is back", || {
        links.takes(&id(&t.studio), linked::SPACE_MCP) == Some(true)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(t.ran(), ["slow"]);
    assert_eq!(said(&shout(&door, "next").await), "NEXT");
    assert_eq!(t.ran(), ["slow", "next"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_desk_loses_its_teammates_grants_for_good() {
    let t = Trial::new().await;
    let shared = t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    let catalog = t
        .raw(&t.beastie, "space", json!({"action": "catalog"}))
        .await
        .unwrap();
    // Never project peer rosters into Offer.granted.
    assert_eq!(catalog["result"]["servers"][0]["granted"], json!([]));
    let revision = catalog["result"]["servers"][0]["revision"]
        .as_u64()
        .unwrap();
    let (_, change) = t
        .studio
        .remote
        .remove_member(&desk_key(&t.beastie), false)
        .unwrap();
    t.studio.remote.members_changed(&change);
    let view = Trial::view(&t.studio).await;
    assert_eq!(
        view.local[0].grants,
        [] as [crate::contract::SpaceToolGrant; 0]
    );
    assert!(view.choices.iter().all(|c| c.persona_id != "cleo"));
    let call = json!({"action": "call", "server": shared, "revision": revision,
        "tool": "shout", "arguments": {"text": "removed"}});
    assert!(t.raw(&t.beastie, "cleo", call).await.is_err());
    Trial::until_view(&t.beastie, "Beastie forgot Search", |view| {
        view.is_none_or(|view| view.shared.is_empty())
    })
    .await;
    assert_eq!(t.ran(), [] as [String; 0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_teammate_with_its_mcp_servers_off_starts_without_shared_ones() {
    let t = Trial::with(PolicyMode::None).await;
    t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    t.beastie.room.start("cleo").await.unwrap();
    let names: Vec<String> = t.cleo.latest_mcps().into_iter().map(|s| s.name).collect();
    assert_eq!(names, [] as [String; 0]);
    assert_eq!(t.ran(), [] as [String; 0]);
}

/// Every desk in a Space runs this loop for as long as it is up. With
/// nothing changing, it must leave the disk alone: a server on an SD card
/// would otherwise take a write every two seconds for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_space_at_rest_writes_nothing_about_shared_servers() {
    let t = Trial::new().await;
    t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    Trial::until_heard(&t.powerhouse, Some("bob")).await;
    let written = |desk: &Linked| {
        ["space-tools-heard.json", "space-tools.json"].map(|name| {
            fs::metadata(desk.root.path().join(name))
                .and_then(|m| m.modified())
                .ok()
        })
    };
    // The Space is at rest once every desk has heard both others' catalogs,
    // Powerhouse and Beastie each other's too over their own link, and
    // Beastie has Cleo's tools: until then a write is news, not churn.
    let desks = [&t.studio, &t.powerhouse, &t.beastie];
    let heard = |desk: &Linked| -> Value {
        fs::read(desk.root.path().join("space-tools-heard.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    };
    until("every desk has heard every other and Cleo's tools", || {
        desks.iter().all(|desk| {
            let hosts = &heard(desk)["hosts"];
            desks
                .iter()
                .filter(|other| id(other) != id(desk))
                .all(|other| hosts.get(id(other)).is_some())
        }) && heard(&t.beastie)["hosts"][id(&t.studio)]["tools"]
            .as_object()
            .is_some_and(|tools| tools.len() == 1)
    })
    .await;
    // Let a write already under way land, then watch several ticks go by.
    tokio::time::sleep(Duration::from_millis(600)).await;
    let before = desks.map(written);
    assert!(before[2][0].is_some(), "Beastie kept what it heard");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(desks.map(written), before);
}

fn beta8_features() -> Vec<String> {
    linked::FEATURES
        .iter()
        .copied()
        .filter(|feature| *feature != linked::SPACE_MCP_POLICY)
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_space_tools_book_is_disabled_on_upgrade_for_all_peers() {
    let t = Trial::new().await;
    let standing = t.studio.remote.membership().unwrap();
    let here = standing.1.trusts(&standing.2).unwrap().clone();
    let legacy_id = Uuid::new_v4().to_string();
    let legacy = json!({
        "revision": 5,
        "shared": [{
            "id": legacy_id,
            "server": "search",
            "name": "Search",
            "revision": 4,
            "fingerprint": "stale",
            "space": standing.0.id,
            "root": standing.1.root(),
            "admission": here.admission,
        }],
        "grants": [{
            "id": "g-alice",
            "tool": legacy_id,
            "desk_id": id(&t.beastie),
            "persona_id": "alice",
            "name": "Alice",
            "desk_name": "Beastie",
        }],
    });
    fs::write(
        t.studio.root.path().join("space-tools.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();

    // Settling drops the legacy share and advances the revision so neither a
    // Beta 9 peer nor a Beta 8 peer inherits access to it.
    let studio_view = Trial::view(&t.studio).await;
    assert!(studio_view.local[0].id.is_none());
    let saved: Value =
        serde_json::from_slice(&fs::read(t.studio.root.path().join("space-tools.json")).unwrap())
            .unwrap();
    assert_eq!(saved["revision"], 6);
    assert_eq!(saved["shared"], json!([]));

    let catalog = t
        .raw(&t.beastie, "space", json!({"action": "catalog"}))
        .await
        .unwrap();
    assert_eq!(catalog["result"]["servers"], json!([]));
    let call = json!({"action": "call", "server": legacy_id, "revision": 4,
        "tool": "shout", "arguments": {"text": "legacy"}});
    assert_eq!(
        refused(t.raw(&t.beastie, "cleo", call.clone()).await),
        DENIED
    );

    let links = t.studio.room.links();
    let roster = links.roster(&id(&t.powerhouse)).unwrap_or_default();
    let comms = links.theirs(&id(&t.powerhouse));
    links.set_roster(&id(&t.powerhouse), roster, beta8_features(), comms);
    let beta8_catalog = t
        .raw(&t.powerhouse, "space", json!({"action": "catalog"}))
        .await
        .unwrap();
    assert_eq!(beta8_catalog["result"]["servers"], json!([]));
    assert_eq!(refused(t.raw(&t.powerhouse, "bob", call).await), DENIED);
    assert_eq!(t.ran(), [] as [String; 0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn space_mcp_v2_enforces_peer_capability_and_selected_local_policy() {
    let t = Trial::with(PolicyMode::Some).await;
    let shared = t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;

    // A Beta 8 peer (without space-mcp-v2) gets an empty catalog and DENIED on
    // list and call.
    let links = t.studio.room.links();
    let roster = links.roster(&id(&t.powerhouse)).unwrap_or_default();
    let comms = links.theirs(&id(&t.powerhouse));
    links.set_roster(&id(&t.powerhouse), roster, beta8_features(), comms);
    let beta8_catalog = t
        .raw(&t.powerhouse, "space", json!({"action": "catalog"}))
        .await
        .unwrap();
    assert_eq!(beta8_catalog["result"]["servers"], json!([]));
    let list = json!({"action": "list", "server": shared, "revision": 1});
    assert_eq!(refused(t.raw(&t.powerhouse, "bob", list).await), DENIED);
    let call = json!({"action": "call", "server": shared, "revision": 1,
        "tool": "shout", "arguments": {"text": "beta8"}});
    assert_eq!(refused(t.raw(&t.powerhouse, "bob", call).await), DENIED);
    assert_eq!(t.ran(), [] as [String; 0]);

    // PolicyMode::Some with unselected id excludes the shared server.
    t.beastie.room.start("cleo").await.unwrap();
    assert!(
        t.cleo
            .latest_mcps()
            .iter()
            .all(|server| server.name != "Search")
    );

    // Raw UUID and hostless `space-<uuid>` must NOT match in PolicyMode::Some.
    let mut cleo = crate::room::roster(&t.beastie.log)
        .into_iter()
        .find(|p| p.id == "cleo")
        .unwrap();
    for rejected in [shared.clone(), format!("space-{shared}")] {
        cleo.mcp_policy.server_ids = vec![rejected];
        crate::room::append_persona(&t.beastie.log, &cleo).unwrap();
        t.beastie.room.reattach("cleo").await.unwrap();
        assert!(
            t.cleo
                .latest_mcps()
                .iter()
                .all(|server| server.name != "Search")
        );
    }

    // Selecting the canonical host+admission+uuid `policy_id` exposes Search.
    let policy_id = Trial::view(&t.beastie)
        .await
        .shared
        .into_iter()
        .find(|s| s.id == shared)
        .and_then(|s| s.policy_id)
        .expect("canonical policy_id present");
    cleo.mcp_policy.server_ids = vec![policy_id.clone()];
    crate::room::append_persona(&t.beastie.log, &cleo).unwrap();
    t.beastie.room.reattach("cleo").await.unwrap();
    let door = t.door().await;
    assert_eq!(said(&shout(&door, "selected").await), "SELECTED");
    assert_eq!(t.ran(), ["selected"]);
    assert_eq!(
        t.cleo
            .latest_mcps()
            .into_iter()
            .find(|s| s.name == "Search")
            .unwrap()
            .id,
        policy_id
    );
    door.cancel().await.unwrap();
}

/// A change to a teammate's servers restarts it, and the look at what moved
/// may have queued a restart for the same change behind that one. The queued
/// one finds the teammate up to date and leaves it be, so what it has begun
/// since is not cut off. One thread, so the look is always the second.
#[tokio::test]
async fn a_teammate_already_restarted_for_a_change_is_not_restarted_again() {
    let t = Trial::with(PolicyMode::Some).await;
    let shared = t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    t.beastie.room.start("cleo").await.unwrap();
    let policy_id = Trial::view(&t.beastie)
        .await
        .shared
        .into_iter()
        .find(|s| s.id == shared)
        .and_then(|s| s.policy_id)
        .unwrap();
    let mut cleo = crate::room::roster(&t.beastie.log)
        .into_iter()
        .find(|p| p.id == "cleo")
        .unwrap();
    cleo.mcp_policy.server_ids = vec![policy_id];
    crate::room::append_persona(&t.beastie.log, &cleo).unwrap();
    t.beastie.remote.restart_moved();
    t.beastie.room.reattach("cleo").await.unwrap();
    let door = t.door().await;
    // Time for the queued restart to have its turn.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(said(&shout(&door, "once").await), "ONCE");
    door.cancel().await.unwrap();
}

/// A side thread, a job or a call starts an agent of its own, with the
/// grants of that moment. That says nothing of the teammate's main agent,
/// which is still owed its restart for a change made before the thread.
#[tokio::test]
async fn a_side_threads_start_does_not_stand_for_the_teammates_own() {
    let t = Trial::with(PolicyMode::Some).await;
    let shared = t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    t.beastie.room.start("cleo").await.unwrap();
    let mut cleo = crate::room::roster(&t.beastie.log)
        .into_iter()
        .find(|p| p.id == "cleo")
        .unwrap();
    cleo.mcp_policy.server_ids = vec![
        Trial::view(&t.beastie)
            .await
            .shared
            .into_iter()
            .find(|s| s.id == shared)
            .and_then(|s| s.policy_id)
            .unwrap(),
    ];
    crate::room::append_persona(&t.beastie.log, &cleo).unwrap();
    let has_search = |servers: &[crate::mcp::McpServer]| servers.iter().any(|s| s.name == "Search");
    assert!(!has_search(&t.cleo.latest_mcps()));
    t.beastie
        .room
        .start_side("cleo", "Look this up")
        .await
        .unwrap();
    until("the side thread's agent has Search", || {
        has_search(&t.cleo.latest_mcps())
    })
    .await;
    let agents = t.cleo.every_mcps().len();
    t.beastie.remote.restart_moved();
    until("Cleo's own agent is started again, with Search", || {
        let every = t.cleo.every_mcps();
        every.len() > agents && has_search(every.last().unwrap())
    })
    .await;
}

/// A teammate switched to no MCP servers is restarted by that switch, and
/// its start without any is what the next look compares: it is not
/// restarted once more for servers an earlier start had.
#[tokio::test]
async fn a_teammate_switched_to_no_servers_is_restarted_once() {
    let t = Trial::new().await;
    t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    t.beastie.room.start("cleo").await.unwrap();
    let mut cleo = crate::room::roster(&t.beastie.log)
        .into_iter()
        .find(|p| p.id == "cleo")
        .unwrap();
    cleo.mcp_policy.mode = PolicyMode::None;
    crate::room::append_persona(&t.beastie.log, &cleo).unwrap();
    t.beastie.room.reattach("cleo").await.unwrap();
    assert!(t.cleo.latest_mcps().iter().all(|s| s.name != "Search"));
    let starts = t.cleo.every_mcps().len();
    t.beastie.remote.restart_moved();
    // Time for a restart to have its turn.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(t.cleo.every_mcps().len(), starts);
}

/// A server on the web: what it was last asked with, how many calls it ran,
/// and two tools, one a link carries and one whose name it does not.
#[derive(Clone, Default)]
struct Web {
    asked_with: Arc<Mutex<Option<String>>>,
    ran: Arc<std::sync::atomic::AtomicUsize>,
}

impl rmcp::handler::server::ServerHandler for Web {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        rmcp::model::ServerConfig::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .build(),
        )
    }

    async fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, rmcp::ErrorData> {
        let schema = Arc::new(json!({"type": "object"}).as_object().unwrap().clone());
        Ok(rmcp::model::ListToolsResult::with_all_items(
            ["notes.search", "shout"]
                .map(|name| rmcp::model::Tool::new(name, "A tool.", schema.clone()))
                .to_vec(),
        ))
    }

    async fn call_tool(
        &self,
        _request: CallToolRequestParams,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        self.ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(
            rmcp::model::CallToolResult::success(vec![rmcp::model::ContentBlock::text("done")])
                .into(),
        )
    }
}

impl Web {
    /// Serves on a loopback port until the test ends, and answers its address.
    async fn listen(&self) -> String {
        use rmcp::transport::streamable_http_server::{
            StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
        };
        let (web, asked_with) = (self.clone(), self.asked_with.clone());
        let service: StreamableHttpService<Web, LocalSessionManager> = StreamableHttpService::new(
            move || Ok(web.clone()),
            Arc::default(),
            StreamableHttpServerConfig::default(),
        );
        let router =
            axum::Router::new()
                .nest_service("/mcp", service)
                .layer(axum::middleware::from_fn(
                    move |request: axum::extract::Request, next: axum::middleware::Next| {
                        if let Some(with) = request.headers().get("authorization") {
                            *lock(&asked_with) = with.to_str().ok().map(str::to_owned);
                        }
                        next.run(request)
                    },
                ));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        url
    }
}

/// A desk that shares a server on the web asks it with the token it holds
/// now: one replaced is not used again for another desk's teammate, and one
/// removed ends the calls. A tool a link cannot carry is left out, and the
/// server's others are offered.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_web_server_is_asked_with_the_token_its_desk_holds_now() {
    let web = Web::default();
    let url = web.listen().await;
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let log = Log::open(root.path());
    let mut ada = persona("ada");
    ada.name = "Ada".into();
    enrol(&log, &ada);
    let vault = Arc::new(
        crate::vault::Vault::open_with_store(root.path(), log.clone(), store.clone()).unwrap(),
    );
    vault.set_mcp_secret("search", &url, "first").unwrap();
    let model = Fake::new(answers("Ada"));
    let studio = open_over(root, store, loopback(), model, log, Some(vault.clone())).await;
    let search = json!({"id": "search", "name": "Search", "type": "http", "url": url,
        "auth": {"mode": "bearer"}});
    let t = Trial::of(
        studio,
        search,
        PolicyMode::All,
        tempfile::tempdir().unwrap(),
    )
    .await;
    t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;
    t.beastie.room.start("cleo").await.unwrap();
    let door = t.door().await;
    let tools = door.list_all_tools().await.unwrap();
    assert_eq!(
        tools.iter().map(|t| t.name.as_ref()).collect::<Vec<_>>(),
        ["shout"]
    );
    assert_eq!(said(&shout(&door, "one").await), "done");
    assert_eq!(lock(&web.asked_with).as_deref(), Some("Bearer first"));

    vault.set_mcp_secret("search", &url, "second").unwrap();
    assert_eq!(said(&shout(&door, "two").await), "done");
    assert_eq!(lock(&web.asked_with).as_deref(), Some("Bearer second"));

    vault.clear_mcp_oauth("search").unwrap();
    let answer = shout(&door, "three").await;
    assert_eq!(answer.is_error, Some(true), "{answer:?}");
    let ran = web.ran.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(ran, 2, "nothing runs with a removed token");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn selected_shared_id_binds_host_admission_and_filters_before_cap() {
    let t = Trial::with(PolicyMode::Some).await;
    let shared_uuid = t.share_with_cleo().await;
    Trial::until_heard(&t.beastie, Some("cleo")).await;

    let studio_id = id(&t.studio);
    let powerhouse_id = id(&t.powerhouse);
    let studio_adm = t
        .beastie
        .remote
        .list()
        .unwrap()
        .desks
        .into_iter()
        .find(|d| d.subject.id == studio_id)
        .unwrap()
        .admission;
    let powerhouse_adm = t
        .beastie
        .remote
        .list()
        .unwrap()
        .desks
        .into_iter()
        .find(|d| d.subject.id == powerhouse_id)
        .unwrap()
        .admission;
    let powerhouse_key = desk_key(&t.powerhouse);
    let studio_policy_id = format!("space:{studio_id}:{studio_adm}:{shared_uuid}");
    let powerhouse_policy_id = format!("space:{powerhouse_id}:{powerhouse_adm}:{shared_uuid}");
    assert_ne!(studio_policy_id, powerhouse_policy_id);

    // Inject Powerhouse into Beastie's heard catalog sharing the SAME offer UUID
    // plus 64 filler offers sorted ahead of Studio so an unfiltered `.take(64)`
    // cap would drop Studio's server.
    let heard_path = t.beastie.root.path().join("space-tools-heard.json");
    let mut heard: Value = serde_json::from_slice(&fs::read(&heard_path).unwrap()).unwrap();
    let mut servers = vec![json!({
        "id": shared_uuid,
        "name": "Search",
        "revision": 1,
        "state": "ready",
        "granted": [],
    })];
    for _ in 0..64 {
        servers.push(json!({
            "id": Uuid::new_v4().to_string(),
            "name": "Filler",
            "revision": 1,
            "state": "ready",
            "granted": [],
        }));
    }
    let root_id = heard["root"].as_str().unwrap().to_string();
    heard["hosts"][&powerhouse_id] = json!({
        "key": powerhouse_key,
        "admission": powerhouse_adm,
        "name": "Powerhouse",
        "revision": 1,
        "servers": servers,
        "tools": {},
    });
    crate::credentials::atomic_write(&heard_path, &serde_json::to_vec(&heard).unwrap()).unwrap();
    assert_eq!(heard["root"], root_id);

    // Zero local servers; select ONLY Studio's canonical id (plus rejected raw/hostless ids).
    assert_eq!(
        crate::mcp::servers(&crate::room::settings(&t.beastie.log)),
        [] as [crate::mcp::McpServer; 0]
    );
    let mut cleo = crate::room::roster(&t.beastie.log)
        .into_iter()
        .find(|p| p.id == "cleo")
        .unwrap();
    cleo.mcp_policy.server_ids = vec![
        studio_policy_id.clone(),
        shared_uuid.clone(),
        format!("space-{shared_uuid}"),
    ];
    crate::room::append_persona(&t.beastie.log, &cleo).unwrap();

    // Save `mcpServers: []` through settings.update -> keeps only Studio's canonical id.
    let desk = Arc::new(Desk::with_room(
        t.beastie.log.clone(),
        t.beastie.room.clone(),
    ));
    let handle: Arc<dyn crate::wire::RoomHandle> = desk.clone();
    let parts = desk.parts();
    let mut patch = serde_json::Map::new();
    patch.insert("mcpServers".into(), json!([]));
    crate::wire::commands::run(
        crate::contract::Command::SettingsUpdate { patch },
        &t.beastie.log,
        &handle,
        &parts,
    )
    .await
    .unwrap();
    let after = crate::room::roster(&t.beastie.log)
        .into_iter()
        .find(|p| p.id == "cleo")
        .unwrap();
    assert_eq!(after.mcp_policy.server_ids, vec![studio_policy_id.clone()]);

    // Ensure Studio's server is selected even past the 64-server cap and Powerhouse
    // with the exact same UUID is NOT attached.
    t.beastie.room.start("cleo").await.unwrap();
    let attached = t.cleo.latest_mcps();
    assert_eq!(
        attached.len(),
        1,
        "only Studio's server should attach: {attached:?}"
    );
    assert_eq!(attached[0].id, studio_policy_id);
    assert_ne!(attached[0].id, powerhouse_policy_id);
    let door = t.door().await;
    assert_eq!(said(&shout(&door, "bound").await), "BOUND");
    assert_eq!(t.ran(), ["bound"]);
    door.cancel().await.unwrap();
}
