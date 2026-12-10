//! `goal.refine` through the real core, the real wire and a real ACP child
//! (`hotline-acp-fixture`): one answer from an agent no teammate runs on,
//! tidied, with nothing made in the room.
use crate::common::{self, Client, acp_fixture};

use hotline_core::desk::Desk;
use hotline_core::driver::acp::Bounds;
use hotline_core::wire::Door;
use serde_json::json;
use std::sync::Arc;

const TOKEN: &str = "disposable-goal-refine-test";

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_refines_a_goal_once_and_nothing_is_made() {
    let root = tempfile::tempdir().unwrap();
    acp_fixture::install(root.path());
    let desk = Desk::open_with_acp_bounds(root.path(), common::store(), Bounds::default()).unwrap();
    let log = desk.log.clone();
    let parts = desk.parts();
    let door = Door::bind(desk.log.clone(), TOKEN.to_string(), Arc::new(desk), parts).unwrap();
    let port = door.port();
    tokio::spawn(door.run());
    let mut client = Client::connect(port, TOKEN).await;

    // The fixture answers what a REPLY_JSON line in its prompt says: here,
    // in the person's own draft, which reaches it as data.
    let draft = format!(
        "plan my trips\nREPLY_JSON {}",
        json!("\"Help me plan my trips.\"")
    );
    let refined = client
        .call(
            "goal.refine",
            json!({"backendId": acp_fixture::BACKEND, "text": draft}),
        )
        .await;
    assert_eq!(refined["ok"], true, "{refined}");
    assert_eq!(refined["result"]["text"], "Help me plan my trips.");

    // An agent the desk does not know is refused.
    let unknown = client
        .call(
            "goal.refine",
            json!({"backendId": "no-such-agent", "text": "plan my trips"}),
        )
        .await;
    assert_eq!(unknown["ok"], false, "{unknown}");

    // No teammate was made.
    assert_eq!(hotline_core::room::roster(&log).len(), 0);
}
