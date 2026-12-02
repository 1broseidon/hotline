//! A compaction an ACP agent runs by itself between turns, through the real
//! core and the real wire, with the fixture agent as a real child.
//!
//! Claude's adapter compacts an idle session shortly before its prompt cache
//! expires. The desk took that as work the agent started: a quiet turn whose
//! note, steered in, aborted the compaction and became a model turn of its
//! own, about once an hour (`driver/acp/compaction.rs`). Here the compaction
//! is one row on the tape, and nothing else happens: no turn, and the
//! teammate never shows as working.
use crate::common::{self, Client, acp_fixture};

use hotline_core::log::{Log, StreamId};
use hotline_core::wire::Door;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const TOKEN: &str = "disposable-acp-compaction-test";

/// Both ways an agent reports it: the tool call Claude's 0.113 sends a
/// client without ACP's compaction signal, and that signal itself.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_compaction_is_one_row_on_the_tape_and_no_turn() {
    for directive in ["COMPACT_LATER", "COMPACT_LATER protocol"] {
        compacts_idle(directive).await;
    }
}

async fn compacts_idle(directive: &str) {
    let root = tempfile::tempdir().unwrap();
    acp_fixture::install(root.path());
    let workspace = root.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let desk = common::open_desk(root.path()).unwrap();
    let log: Log = desk.log.clone();
    let parts = desk.parts();
    let door = Door::bind(desk.log.clone(), TOKEN.into(), Arc::new(desk), parts).unwrap();
    let port = door.port();
    tokio::spawn(door.run());
    let mut client = Client::connect(port, TOKEN).await;

    let created = client
        .call(
            "persona.create",
            json!({"draft": {
                "name": "Ada", "goal": "Keep the harbour.",
                "cwd": workspace.to_string_lossy(), "backendId": acp_fixture::BACKEND,
            }}),
        )
        .await;
    assert_eq!(created["ok"], true, "{created}");
    let ada = created["result"]["id"].as_str().unwrap().to_owned();
    let tape = client.subscribe(json!({"tape": ada})).await;
    let roster = client.subscribe(json!({"view": "roster"})).await;
    let started = client
        .call("session.start", json!({"personaId": ada}))
        .await;
    assert_eq!(started["ok"], true, "{started}");
    let sent = client
        .call(
            "session.prompt",
            json!({"personaId": ada, "text": format!("Tidy up when you are idle.\n{directive}")}),
        )
        .await;
    assert_eq!(sent["ok"], true, "{sent}");
    client
        .live_or_snapshot(tape, |event| event["kind"] == "turn")
        .await;
    let states = |client: &Client| -> Vec<Value> {
        client
            .inbox
            .iter()
            .filter(|frame| {
                frame["sub"] == roster && frame["event"]["persona"]["id"] == ada.as_str()
            })
            .map(|frame| frame["event"]["session"]["state"].clone())
            .collect()
    };
    // The turn has ended on the roster too, before the compaction begins a
    // second after it was answered: what the roster says from here on is
    // the compaction's.
    let rest = tokio::time::Instant::now() + common::ANSWER;
    loop {
        client.replied(-1).await;
        if states(&client).last().is_some_and(|state| state == "ready") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < rest,
            "{directive}: never at rest"
        );
    }
    client.inbox.retain(|frame| frame["sub"] != roster);

    let row = client
        .live_or_snapshot(tape, |event| {
            event["id"] == "tool:idle-compaction" && event["status"] == "completed"
        })
        .await;
    assert_eq!(row["title"], "Compact conversation", "{directive}: {row}");
    assert_eq!(row["toolKind"], "think", "{directive}: {row}");

    // A moment for anything the compaction might have set off.
    tokio::time::sleep(Duration::from_millis(500)).await;
    client.replied(-1).await;
    let shown = states(&client);
    assert!(
        !shown.iter().any(|state| state == "thinking"),
        "{directive}: the compaction showed the teammate working: {shown:?}"
    );
    let written = log.load(&StreamId::Tape(ada.clone()));
    let turns = written
        .iter()
        .filter(|event| event["kind"] == "turn")
        .count();
    assert_eq!(
        turns, 1,
        "{directive}: the compaction was taken as a turn: {written:?}"
    );
    let rows: Vec<&Value> = written
        .iter()
        .filter(|event| event["id"] == "tool:idle-compaction")
        .collect();
    assert_eq!(
        rows.last().unwrap()["status"],
        "completed",
        "{directive}: {rows:?}"
    );
}
