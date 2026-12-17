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
        let studio = desk("ada", "Ada").await;
        studio
            .log
            .append(
                &StreamId::Room,
                &json!({"kind": "setting", "id": "mcpServers", "value": [{
                    "id": "search", "name": "Search",
                    "command": crate::test_support::echo_command(), "args": [],
                    "env": {"HOTLINE_ECHO_RECORD": calls, "HOTLINE_ECHO_SECRET": SECRET},
                }]}),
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

    /// Search shared, and Cleo chosen for it. Answers its shared id.
    async fn share_with_cleo(&self) -> String {
        self.studio.remote.share_tool("search", true).unwrap();
        let view = Self::view(&self.studio).await;
        let search = view.local.iter().find(|s| s.server == "search").unwrap();
        let shared = search.id.clone().unwrap();
        let cleo = view
            .choices
            .iter()
            .find(|c| c.persona_id == "cleo")
            .unwrap()
            .clone();
        self.studio.remote.grant_tool(&shared, &cleo).unwrap();
        shared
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
        assert!(search.id.starts_with("space-"));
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
    // Sharing shows the server to the Space; it chooses nobody.
    Trial::until_heard(&t.powerhouse, None).await;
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
    // Bob is in the Space, on a linked desk, and was never chosen.
    let list = json!({"action": "list", "server": shared, "revision": 0});
    let view = Trial::view(&t.studio).await;
    assert!(view.local[0].grants.iter().all(|g| g.persona_id == "cleo"));
    let catalog = t
        .raw(&t.beastie, "space", json!({"action": "catalog"}))
        .await
        .unwrap();
    let revision = catalog["result"]["servers"][0]["revision"]
        .as_u64()
        .unwrap();
    let call = |server: &str, revision: u64| {
        json!({"action": "call", "server": server, "revision": revision,
            "tool": "shout", "arguments": {"text": "forged"}})
    };
    assert_eq!(
        refused(t.raw(&t.powerhouse, "bob", call(&shared, revision)).await),
        DENIED
    );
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
    assert_eq!(t.ran(), ["hello", "secret-set"]);
    // With comms off nothing crosses, and nothing runs.
    t.studio.remote.space_set_comms(false).unwrap();
    let off = shout(&door, "while-off").await;
    assert_eq!(off.is_error, Some(true));
    t.studio.remote.space_set_comms(true).unwrap();
    assert_eq!(t.ran(), ["hello", "secret-set"]);
    // Each answered call is settled at both ends.
    let (studio_calls, beastie_calls) = (
        Journal::at(t.studio.root.path(), CALLS).unwrap(),
        Journal::at(t.beastie.root.path(), CALLS).unwrap(),
    );
    assert_eq!(studio_calls.states(true)[..2], ["done", "done"]);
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
    let grant = Trial::view(&t.studio).await.local[0].grants[0].id.clone();
    t.studio.remote.revoke_tool(&grant).unwrap();
    until("Cleo restarted without Search", || {
        !t.cleo.latest_mcps().iter().any(|s| s.name == "Search")
    })
    .await;
    // The old door is closed with the start it belonged to.
    assert!(door.list_all_tools().await.is_err());
    assert_eq!(t.ran(), ["before"]);
    // Chosen again, then unshared: the same.
    let cleo = Trial::view(&t.studio)
        .await
        .choices
        .into_iter()
        .find(|c| c.persona_id == "cleo")
        .unwrap();
    t.studio.remote.grant_tool(&shared, &cleo).unwrap();
    until("Cleo restarted with Search", || {
        t.cleo.latest_mcps().iter().any(|s| s.name == "Search")
    })
    .await;
    t.studio.remote.share_tool("search", false).unwrap();
    until("Cleo restarted without Search again", || {
        !t.cleo.latest_mcps().iter().any(|s| s.name == "Search")
    })
    .await;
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
    Trial::until_heard(&t.powerhouse, None).await;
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
