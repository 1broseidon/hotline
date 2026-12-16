//! Commands a teammate leaves running, through the real core and a real Rig
//! route, with a disposable model endpoint that answers from a script.
//!
//! A command still running when the teammate replies is a process its session
//! holds: the turn ends at once, a later turn can stop it, its own end wakes
//! the teammate once, and stopping or revoking the session kills it.
#![allow(clippy::disallowed_methods, reason = "tests start processes freely")]
#![cfg(unix)]
mod common;

use axum::{Router, body::Bytes, routing::post};
use common::Client;
use hotline_core::wire::Door;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{sync::Arc, time::Duration};
use tokio::net::TcpStream;

const TOKEN: &str = "disposable-processes-test";

#[tokio::test(flavor = "multi_thread")]
async fn running_process_a_server_left_running_ends_the_turn_and_a_later_turn_stops_it() {
    common::require("python3");
    let mut desk = Desk::open().await;
    let server = "echo $$ > server.pid; exec python3 -m http.server 0 --bind 127.0.0.1";
    desk.script([
        tool_call("shell", json!({"command": server}), "call_serve"),
        text("It is up."),
    ]);
    desk.prompt("serve the chart").await;
    let ended = desk.turn_end().await;
    assert_eq!(ended["event"]["stopReason"], "end_turn");
    let card = desk
        .client
        .next_where(common::ANSWER, |frame| {
            frame["event"]["kind"] == "tool"
                && frame["event"]["toolKind"] == "shell"
                && frame["event"]["status"] == "completed"
        })
        .await;
    assert!(
        card.to_string().contains("Still running on its own"),
        "{card}"
    );

    let pid = desk.pid("server.pid").await;
    assert!(alive(pid), "the server outlives the turn that started it");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(alive(pid));
    desk.request().await;
    let job_id = receipt(&desk.request().await);

    // A later turn is told the server is up, and stops it.
    desk.script([
        tool_call(
            "cancel_job",
            json!({"job_id": job_id, "reason": "the person is done with it"}),
            "call_stop",
        ),
        text("Stopped."),
    ]);
    desk.prompt("stop the server").await;
    let asked = desk.request().await;
    assert!(
        asked.to_string().contains("http.server"),
        "the running process is in the request: {asked}"
    );
    desk.request().await;
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
    until_dead(pid).await;
    desk.quiet_for(Duration::from_secs(1)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn running_process_that_ends_on_its_own_wakes_the_teammate_once() {
    let mut desk = Desk::open().await;
    // The command cannot end until the test lets it, so the turn ending first
    // is an order, not a race against a clock.
    let build = "while [ ! -e go ]; do sleep 0.05; done; echo done";
    desk.script([
        tool_call("shell", json!({"command": build}), "call_build"),
        text("The build is going."),
        text("The build finished: done."),
    ]);
    desk.prompt("build it").await;
    let asked = desk.request().await;
    assert!(
        !asked
            .to_string()
            .contains("Hotline: your command came back"),
        "the person's own line is no return: {asked}"
    );
    desk.request().await;
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
    std::fs::write(desk.workspace.join("go"), "").unwrap();

    let woke = desk.request().await;
    let said = woke.to_string();
    assert!(
        said.contains("a command you left running has ended"),
        "{said}"
    );
    assert!(said.contains("done"), "{said}");
    assert!(said.contains("succeeded"), "{said}");
    // Nobody waits on it, and Hotline says so with the moment's facts: the
    // turn is quiet, and the one message the teammate has sent since the
    // person wrote.
    assert!(
        said.contains("Hotline: your command came back. This work is for the person. The person sees your final report once, so write the result and nothing after it."),
        "{said}"
    );
    assert!(
        said.contains("You have sent 1 message since the person last wrote."),
        "{said}"
    );
    // The turn is quiet: what the teammate wrote is the turn's path, kept
    // as words it said, and no bubble.
    let ended = desk.turn_end().await;
    assert_eq!(ended["event"]["stopReason"], "end_turn");
    assert_eq!(ended["event"]["quiet"], true, "{ended}");
    desk.client
        .next_where(common::ANSWER, |frame| {
            frame["event"]["kind"] == "thought"
                && frame["event"]["said"] == true
                && frame["event"]["text"] == "The build finished: done."
        })
        .await;
    desk.quiet_for(Duration::from_secs(1)).await;
    let tape = desk
        .log
        .load(&hotline_core::log::StreamId::Tape(desk.persona.clone()));
    assert!(
        !tape
            .iter()
            .any(|event| event.to_string().contains("a command you left running")),
        "the wake is Hotline's line to the teammate, not the person's: {tape:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rig_helper_returns_keep_their_launch_owner_across_hello() {
    let mut desk = Desk::open().await;
    desk.client.subscribe(json!({"view": "roster"})).await;
    let item = desk.take_a_colleagues_item().await;
    desk.script([
        tool_call(
            "subagent",
            json!({"task":"gated-helper-first"}),
            "call_first",
        ),
        text("First helper is running."),
    ]);
    let launched = desk.request().await;
    receipt(&launched);
    desk.client
        .next_where(common::ANSWER, |frame| {
            frame["event"]["text"] == "First helper is running."
        })
        .await;

    session_where(&mut desk, |session| session["awaitingSubagents"] == true).await;
    desk.script([
        tool_call(
            "subagent",
            json!({"task":"gated-helper-second"}),
            "call_second",
        ),
        text("Hello!"),
    ]);
    desk.prompt("Hello").await;
    assert!(desk.request().await.to_string().contains("Hello"));
    let launched = desk.request().await;
    receipt(&launched);
    desk.client
        .next_where(common::ANSWER, |frame| {
            frame["event"]["kind"] == "agent" && frame["event"]["text"] == "Hello!"
        })
        .await;

    session_where(&mut desk, |session| session["awaitingSubagents"] == true).await;
    desk.script([text("First report read."), text("Second report read.")]);
    desk.helpers[0].add_permits(1);
    let first = desk.request().await.to_string();
    assert!(
        first.contains(&format!(
            "your helpers came back. This work is for Pork Chop (item {item}), not the person"
        )),
        "{first}"
    );
    desk.client
        .next_where(common::ANSWER, |frame| {
            frame["event"]["text"] == "First report read."
        })
        .await;
    session_where(&mut desk, |session| session["awaitingSubagents"] == true).await;
    desk.helpers[1].add_permits(1);
    let second = desk.request().await.to_string();
    assert!(
        second.contains("your helpers came back. This work is for the person."),
        "{second}"
    );
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
}

#[tokio::test(flavor = "multi_thread")]
async fn rig_command_returns_keep_their_launch_owner_across_hello() {
    let mut desk = Desk::open().await;
    let item = desk.take_a_colleagues_item().await;
    desk.script([
        tool_call(
            "shell",
            json!({"command":"while [ ! -e first ]; do sleep 0.05; done; echo first"}),
            "call_first",
        ),
        text("First command is running."),
    ]);
    receipt(&desk.request().await);
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
    desk.script([
        tool_call(
            "shell",
            json!({"command":"while [ ! -e second ]; do sleep 0.05; done; echo second"}),
            "call_second",
        ),
        text("Hello!"),
    ]);
    desk.prompt("Hello").await;
    assert!(desk.request().await.to_string().contains("Hello"));
    receipt(&desk.request().await);
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
    desk.script([text("First result read."), text("Second result read.")]);
    std::fs::write(desk.workspace.join("first"), "").unwrap();
    let first = desk.request().await.to_string();
    assert!(
        first.contains(&format!(
            "your command came back. This work is for Pork Chop (item {item}), not the person"
        )),
        "{first}"
    );
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
    std::fs::write(desk.workspace.join("second"), "").unwrap();
    let second = desk.request().await.to_string();
    assert!(
        second.contains("your command came back. This work is for the person."),
        "{second}"
    );
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
}

/// A command's end the teammate tells the person of: the turn is quiet, so
/// its one post is the bubble the person reads, and the words it wrote
/// beside it are the turn's path.
#[tokio::test(flavor = "multi_thread")]
async fn running_process_whose_end_is_posted_reaches_the_chat_by_its_post_alone() {
    let mut desk = Desk::open().await;
    let build = "while [ ! -e go ]; do sleep 0.05; done; echo done";
    desk.script([
        tool_call("shell", json!({"command": build}), "call_build"),
        text("The build is going."),
        tool_call(
            "post_to_chat",
            json!({"text": "The build is done: the new window is ready.", "kind": "result"}),
            "call_post",
        ),
        text("Posted."),
    ]);
    desk.prompt("build it").await;
    desk.request().await;
    desk.request().await;
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
    std::fs::write(desk.workspace.join("go"), "").unwrap();
    desk.request().await;
    let posted = desk.request().await;
    assert!(
        posted.to_string().contains("Posted to the chat."),
        "the quiet turn may post: {posted}"
    );
    let ended = desk.turn_end().await;
    assert_eq!(ended["event"]["quiet"], true, "{ended}");
    desk.quiet_for(Duration::from_secs(1)).await;
    let tape = desk
        .log
        .load(&hotline_core::log::StreamId::Tape(desk.persona.clone()));
    let bubbles: Vec<&str> = tape
        .iter()
        .filter(|event| event["kind"] == "agent")
        .filter_map(|event| event["text"].as_str())
        .collect();
    assert_eq!(
        bubbles,
        [
            "The build is going.",
            "The build is done: the new window is ready."
        ],
        "{tape:?}"
    );
    assert!(
        tape.iter().any(|event| event["kind"] == "thought"
            && event["said"] == true
            && event["text"] == "Posted."),
        "{tape:?}"
    );
}

/// A command's end the teammate answers with nothing: nobody asked, so the
/// turn ends with no bubble, no error, no second request and the teammate at
/// rest.
#[tokio::test(flavor = "multi_thread")]
async fn running_process_whose_end_is_answered_with_nothing_leaves_no_bubble() {
    let mut desk = Desk::open().await;
    let build = "while [ ! -e go ]; do sleep 0.05; done; echo done";
    desk.script([
        tool_call("shell", json!({"command": build}), "call_build"),
        text("The build is going."),
        nothing(),
    ]);
    desk.prompt("build it").await;
    desk.request().await;
    desk.request().await;
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
    desk.client.subscribe(json!({"view": "roster"})).await;
    std::fs::write(desk.workspace.join("go"), "").unwrap();

    let woke = desk.request().await;
    assert!(
        woke.to_string()
            .contains("a command you left running has ended"),
        "{woke}"
    );
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");
    desk.quiet_for(Duration::from_secs(3)).await;
    session_where(&mut desk, |session| session["state"] == "ready").await;
    let tape = desk
        .log
        .load(&hotline_core::log::StreamId::Tape(desk.persona.clone()));
    let said: Vec<&Value> = tape
        .iter()
        .filter(|event| event["kind"] == "agent")
        .collect();
    assert_eq!(said.len(), 1, "only the first turn spoke: {said:?}");
    assert!(
        !tape.iter().any(|event| event["kind"] == "notice"),
        "no error and no notice: {tape:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn running_process_dies_with_its_stopped_session() {
    let mut desk = Desk::open().await;
    let pid = desk.leave_running().await;
    let stopped = desk
        .call("session.stop", json!({"personaId": desk.persona}))
        .await;
    assert_eq!(stopped["ok"], true, "{stopped}");
    until_dead(pid).await;
    desk.quiet_for(Duration::from_secs(1)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn running_process_dies_when_its_grant_is_revoked() {
    let mut desk = Desk::open().await;
    let pid = desk.leave_running().await;
    // A changed grant rebuilds the session, and the old lease goes with it.
    let updated = desk
        .call(
            "persona.update",
            json!({"id": desk.persona, "patch": {"reach": "workspace"}}),
        )
        .await;
    assert_eq!(updated["ok"], true, "{updated}");
    until_dead(pid).await;
    desk.quiet_for(Duration::from_secs(1)).await;
}

/// A probe for GitHub's macOS runners, run by maintenance.yml's `shell-probe` job: the
/// developer shims in /usr/bin find their toolchain through xcode-select, and
/// at 0.39.0 a hosted Mac's `python3 -m http.server` never listened. Each
/// shell, unconfined and Seatbelt, says how long each command took, and the
/// test names any /usr/bin command that hung or failed. The PATH python3 and
/// its `getfqdn`, which `HTTPServer` runs before it listens, are reported only.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "probes a hosted Mac's developer tools; maintenance.yml's shell-probe job runs it"]
async fn developer_shims_run_in_both_shells() {
    let mut desk = Desk::open().await;
    let machine = desk.probe_shims().await;
    let updated = desk
        .call(
            "persona.update",
            json!({"id": desk.persona, "patch": {"reach": "workspace"}}),
        )
        .await;
    assert_eq!(updated["ok"], true, "{updated}");
    let workspace = desk.probe_shims().await;
    let report = format!("machine reach:\n{machine}workspace reach:\n{workspace}");
    println!("{report}");
    let failed: Vec<&str> = report
        .lines()
        .filter(|line| line.contains(": /usr/bin/") && !line.starts_with("exit 0 "))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}\n{report}");
}

/// Each probe runs in the background with an eight second watchdog, so a
/// command that hangs is named rather than stalling the rest. The script
/// waits for `go`, so it always outlives the shell's yield and the turn ends
/// before it does.
#[cfg(target_os = "macos")]
const PROBE_SHIMS: &str = r#"while [ ! -e go ]; do sleep 0.05; done
probe() {
  "$@" > probe.out 2>&1 & pid=$!; tenths=0
  while kill -0 $pid 2>/dev/null; do
    if [ $tenths -ge 80 ]; then
      kill -9 $pid; wait $pid 2>/dev/null
      echo "hung for 8s: $*: $(head -c 300 probe.out)"; return
    fi
    sleep 0.1; tenths=$((tenths + 1))
  done
  wait $pid; status=$?
  echo "exit $status in ~${tenths}00ms: $*: $(head -c 300 probe.out)"
}
{
  echo "DEVELOPER_DIR=${DEVELOPER_DIR-unset} PATH=$PATH"
  probe /usr/bin/xcode-select -p
  probe /usr/bin/python3 -c 'print(1)'
  probe /usr/bin/git --version
  probe python3 -c 'import sys; print(sys.executable)'
  probe python3 -c 'import socket; print(socket.getfqdn("127.0.0.1"))'
} > probe.txt
mv probe.txt probe.done"#;

/// The session as the roster says it, in a snapshot or a later row.
async fn session_where(desk: &mut Desk, wanted: impl Fn(&Value) -> bool) -> Value {
    let persona = desk.persona.clone();
    let matching = |frame: &Value| {
        frame
            .get("event")
            .into_iter()
            .chain(frame["snapshot"].as_array().into_iter().flatten())
            .find(|row| {
                row["persona"]["id"] == persona.as_str()
                    && row["session"].is_object()
                    && wanted(&row["session"])
            })
            .map(|row| row["session"].clone())
    };
    let frame = desk
        .client
        .next_where(common::ANSWER, |frame| matching(frame).is_some())
        .await;
    matching(&frame).unwrap()
}

/// A subscription started after the turn has no later change to wait for.
#[tokio::test(flavor = "multi_thread")]
async fn process_chip_an_existing_process_is_in_the_roster_snapshot() {
    let mut desk = Desk::open().await;
    desk.client.subscribe(json!({"view": "roster"})).await;
    let (pid, id) = desk
        .leave_running_as("echo $$ > sleeper.pid; exec sleep 300")
        .await;
    session_where(&mut desk, |session| {
        session["state"] == "ready" && session["processes"][0]["id"] == id.as_str()
    })
    .await;
    let sub = desk.client.subscribe(json!({"view": "roster"})).await;
    let snapshot = desk
        .client
        .next_where(common::ANSWER, |frame| {
            frame["sub"] == sub && frame["snapshot"].is_array()
        })
        .await;
    assert_eq!(
        snapshot["snapshot"][0]["session"]["processes"][0]["id"],
        id.as_str()
    );
    // Exercise the same reader with only the snapshot available, even when
    // the live subscription also happened to emit a row during startup.
    desk.client.inbox.clear();
    desk.client.inbox.push_back(snapshot);
    let session = session_where(&mut desk, |session| {
        session["processes"][0]["id"] == id.as_str()
    })
    .await;
    assert_eq!(session["processes"][0]["state"], "running");
    assert!(desk.client.inbox.is_empty(), "the snapshot was consumed");
    let stopped = desk
        .call("process.stop", json!({"personaId": desk.persona, "id": id}))
        .await;
    assert_eq!(stopped["ok"], true, "{stopped}");
    until_dead(pid).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn process_chip_a_process_is_on_the_session_until_the_person_stops_it() {
    let mut desk = Desk::open().await;
    desk.client.subscribe(json!({"view": "roster"})).await;
    let pid = desk.leave_running().await;
    // The handover and the end of the turn can appear in the same row.
    // Consume that row once: there need not be another ready update.
    let session = session_where(&mut desk, |session| {
        session["state"] == "ready"
            && session["processes"]
                .as_array()
                .is_some_and(|listed| !listed.is_empty())
    })
    .await;
    let process = &session["processes"][0];
    assert_eq!(process["title"], "echo $$ > sleeper.pid; exec sleep 300");
    assert_eq!(process["state"], "running");
    assert!(process["startedAt"].as_i64().unwrap() > 0, "{process}");
    let id = process["id"].as_str().unwrap().to_owned();

    // Rows from before the process was held say it has none too.
    desk.client.inbox.clear();
    let stopped = desk
        .call("process.stop", json!({"personaId": desk.persona, "id": id}))
        .await;
    assert_eq!(stopped["ok"], true, "{stopped}");
    until_dead(pid).await;
    let gone = session_where(&mut desk, |session| session.get("processes").is_none()).await;
    assert_ne!(gone["state"], "thinking");
    // The person stopped it, so its end wakes nobody.
    desk.quiet_for(Duration::from_secs(1)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn process_chip_stop_is_refused_for_a_teammate_that_does_not_hold_it() {
    let mut desk = Desk::open().await;
    let (pid, job_id) = desk
        .leave_running_as("echo $$ > sleeper.pid; exec sleep 300")
        .await;
    let made = desk
        .call(
            "persona.create",
            json!({"draft": {
                "name": "Other", "goal": "Hold nothing",
                "cwd": desk.workspace.to_string_lossy(), "reach": "machine"
            }}),
        )
        .await;
    let other = made["result"]["id"].as_str().unwrap().to_owned();
    for persona in [other.as_str(), "nobody"] {
        let refused = desk
            .call("process.stop", json!({"personaId": persona, "id": job_id}))
            .await;
        assert_eq!(refused["ok"], false, "{refused}");
        let unread = desk
            .call(
                "process.output",
                json!({"personaId": persona, "id": job_id}),
            )
            .await;
        assert_eq!(unread["ok"], false, "{unread}");
    }
    let started = desk
        .call("session.start", json!({"personaId": other}))
        .await;
    assert_eq!(started["ok"], true, "{started}");
    let refused = desk
        .call("process.stop", json!({"personaId": other, "id": job_id}))
        .await;
    assert_eq!(
        refused["ok"], false,
        "another session's id is not this one's: {refused}"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(alive(pid), "a refused stop stops nothing");

    let stopped = desk
        .call(
            "process.stop",
            json!({"personaId": desk.persona, "id": job_id}),
        )
        .await;
    assert_eq!(stopped["ok"], true, "{stopped}");
    until_dead(pid).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn process_chip_output_is_the_latest_of_what_it_wrote() {
    let mut desk = Desk::open().await;
    let command = "echo $$ > sleeper.pid; for i in $(seq 1 3000); do echo line $i; done; while [ ! -f stdout-read ]; do sleep 0.01; done; echo oops >&2; exec sleep 300";
    let (pid, job_id) = desk.leave_running_as(command).await;
    let output = tokio::time::timeout(common::ANSWER, async {
        loop {
            let read = desk
                .call(
                    "process.output",
                    json!({"personaId": desk.persona, "id": job_id}),
                )
                .await;
            assert_eq!(read["ok"], true, "{read}");
            let tail = read["result"]["tail"].as_str().unwrap();
            if tail.contains("oops") {
                return read["result"].clone();
            }
            // The two pipes drain independently. Let stdout reach the tail
            // before writing stderr, or its marker can be evicted by stdout.
            if tail.contains("line 3000\n") {
                std::fs::write(desk.workspace.join("stdout-read"), "").unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the output arrived while the command runs");
    assert_eq!(output["command"], command);
    let tail = output["tail"].as_str().unwrap();
    assert!(tail.contains("line 3000\n"), "{tail}");
    assert!(
        !tail.contains("line 1\n"),
        "the tail is bounded: {}",
        tail.len()
    );
    assert!(tail.len() <= 16 * 1024);
    assert!(alive(pid));
}

/// The whole of what this is for: the person asks for a page, the teammate
/// serves it, opens it and replies without waiting; the server stays up on
/// its own, the person sees it beside the session, and stopping it there
/// takes its whole process tree and wakes nobody.
#[tokio::test(flavor = "multi_thread")]
async fn running_process_serve_open_and_stop_end_to_end() {
    common::require("perl");
    let opened = common::browser();
    let mut desk = Desk::open().await;
    desk.client.subscribe(json!({"view": "roster"})).await;
    let port = free_port();
    let link = format!("http://127.0.0.1:{port}/chart.html");
    // The shell stays the group's leader and the server its child, so the
    // tree is two processes and the group is the shell's pid. The server is
    // the system perl, a real binary on every Unix runner: on a hosted Mac,
    // `python3 -m http.server` in this unconfined shell started but never
    // listened (`developer_shims_run_in_both_shells` probes why).
    let serve = format!(
        "printf '<h1>The chart</h1>' > chart.html; echo $$ > server.pid; \
         {SERVE} {port} & echo $! > child.pid; wait"
    );
    desk.script([
        tool_call("shell", json!({"command": serve}), "call_serve"),
        tool_call("open_link", json!({"url": link}), "call_open"),
        text("The chart is open in your browser."),
    ]);
    desk.prompt("make me a chart page and open it").await;
    desk.request().await;
    let job_id = receipt(&desk.request().await);
    let answered = desk.request().await;
    assert!(
        answered
            .to_string()
            .contains("Opened in the person's browser"),
        "{answered}"
    );
    assert_eq!(desk.turn_end().await["event"]["stopReason"], "end_turn");

    let session = session_where(&mut desk, |session| {
        session["state"] == "ready"
            && session["processes"]
                .as_array()
                .is_some_and(|listed| !listed.is_empty())
    })
    .await;
    let process = &session["processes"][0];
    assert_eq!(process["id"], job_id.as_str());
    assert_eq!(process["state"], "running");
    let shell = desk.pid("server.pid").await;
    let server = desk.pid("child.pid").await;
    let Some(page) = fetch(port).await else {
        // What the server said is the only account of why it is not there.
        let output = desk
            .call(
                "process.output",
                json!({"personaId": desk.persona, "id": job_id}),
            )
            .await;
        panic!("the server did not answer on port {port}: {output}");
    };
    assert!(page.starts_with("HTTP/1.0 200"), "{page}");
    assert!(page.contains("<h1>The chart</h1>"), "{page}");
    let handed: Vec<String> = std::fs::read_to_string(opened)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    assert!(handed.contains(&link), "the link was opened: {handed:?}");

    desk.client.inbox.clear();
    let stopped = desk
        .call(
            "process.stop",
            json!({"personaId": desk.persona, "id": job_id}),
        )
        .await;
    assert_eq!(stopped["ok"], true, "{stopped}");
    until_dead(server).await;
    until_dead(shell).await;
    assert!(
        !group_alive(shell),
        "no process of the server's group is left"
    );
    assert!(
        TcpStream::connect(("127.0.0.1", port)).await.is_err(),
        "the port is closed"
    );
    let gone = session_where(&mut desk, |session| session.get("processes").is_none()).await;
    assert_eq!(gone["state"], "ready");
    desk.quiet_for(Duration::from_secs(1)).await;
}

/// A static server for `chart.html` on the port it is given, in perl: it
/// says when it is listening, answers each request with the page, and runs
/// until it is killed.
const SERVE: &str = r#"perl -MIO::Socket::INET -e '$| = 1; my $s = IO::Socket::INET->new(LocalAddr => "127.0.0.1", LocalPort => $ARGV[0], Listen => 5, ReuseAddr => 1) or die "cannot listen: $!\n"; print "listening\n"; while (my $c = $s->accept) { <$c>; open(my $f, "<", "chart.html"); print $c "HTTP/1.0 200 OK\r\n\r\n", <$f>; close $c }'"#;

/// A port nothing listens on now, for a server the teammate starts.
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// The page at `/chart.html` as the server answers it, once it is up, or
/// `None` when it has not answered in 15 seconds.
async fn fetch(port: u16) -> Option<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)).await {
                stream
                    .write_all(b"GET /chart.html HTTP/1.0\r\n\r\n")
                    .await
                    .unwrap();
                let mut page = String::new();
                stream.read_to_string(&mut page).await.unwrap();
                return page;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .ok()
}

/// Whether any process is left in the group `leader` made. Signal 0 only asks.
fn group_alive(leader: i32) -> bool {
    // SAFETY: killpg takes no memory.
    unsafe { libc::killpg(leader, 0) == 0 }
}

/// A desk with one teammate on a scripted model, its tape subscribed.
struct Desk {
    client: Client,
    log: hotline_core::log::Log,
    persona: String,
    workspace: PathBuf,
    script: tokio::sync::mpsc::UnboundedSender<Vec<Value>>,
    helpers: Arc<[tokio::sync::Semaphore; 2]>,
    requests: tokio::sync::mpsc::UnboundedReceiver<Value>,
    _root: tempfile::TempDir,
}

impl Desk {
    async fn open() -> Desk {
        let (script, answers) = tokio::sync::mpsc::unbounded_channel::<Vec<Value>>();
        let answers = Arc::new(tokio::sync::Mutex::new(answers));
        let (seen, requests) = tokio::sync::mpsc::unbounded_channel();
        let helpers: Arc<[tokio::sync::Semaphore; 2]> =
            Arc::new(std::array::from_fn(|_| tokio::sync::Semaphore::new(0)));
        let helper_replies = helpers.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |body: Bytes| {
                let request: Value = serde_json::from_slice(&body).unwrap();
                let (answers, seen, helpers) =
                    (answers.clone(), seen.clone(), helper_replies.clone());
                async move {
                    let messages = request["messages"].as_array().unwrap();
                    let helper = messages
                        .iter()
                        .any(|message| {
                            message["role"] == "system"
                                && message["content"]
                                    .to_string()
                                    .contains("This is a subagent run of")
                        })
                        .then(|| {
                            let said = messages.last().unwrap().to_string();
                            ["gated-helper-first", "gated-helper-second"]
                                .iter()
                                .position(|task| said.contains(task))
                                .expect("the gated helper has a task")
                        });
                    let events = if let Some(index) = helper {
                        helpers[index].acquire().await.unwrap().forget();
                        text(if index == 0 {
                            "First gated report."
                        } else {
                            "Second gated report."
                        })
                    } else {
                        seen.send(request).unwrap();
                        tokio::time::timeout(common::ANSWER, answers.lock().await.recv())
                            .await
                            .expect("an unscripted request")
                            .unwrap()
                    };
                    let body: String = events
                        .into_iter()
                        .map(|event| format!("data: {event}\n\n"))
                        .collect();
                    (
                        [("Content-Type", "text/event-stream")],
                        format!("{body}data: [DONE]\n\n"),
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let desk = common::open_desk(root.path()).unwrap();
        let log = desk.log.clone();
        let parts = desk.parts();
        let door = Door::bind(desk.log.clone(), TOKEN.into(), Arc::new(desk), parts).unwrap();
        let port = door.port();
        tokio::spawn(door.run());
        let mut client = Client::connect(port, TOKEN).await;
        let saved = client
            .call(
                "credential.custom_save",
                json!({"draft": {
                    "name": "processes", "baseUrl": base, "api": "chat_completions",
                    "models": ["vendor/coder"]
                }}),
            )
            .await;
        assert_eq!(saved["ok"], true, "{saved}");
        let made = client
            .call(
                "persona.create",
                json!({"draft": {
                    "name": "Goldie", "goal": "Serve what the person asks for",
                    "cwd": workspace.to_string_lossy(), "reach": "machine"
                }}),
            )
            .await;
        let persona = made["result"]["id"].as_str().unwrap().to_owned();
        client.subscribe(json!({"tape": persona})).await;
        let started = client
            .call("session.start", json!({"personaId": persona}))
            .await;
        assert_eq!(started["ok"], true, "{started}");
        Desk {
            client,
            log,
            persona,
            workspace,
            script,
            helpers,
            requests,
            _root: root,
        }
    }

    fn script<const N: usize>(&self, answers: [Vec<Value>; N]) {
        for answer in answers {
            self.script.send(answer).unwrap();
        }
    }

    /// Wake Goldie with a real colleague item and take it in the turn that woke.
    async fn take_a_colleagues_item(&mut self) -> String {
        let made = self
            .call(
                "persona.create",
                json!({"draft": {
                    "name": "Pork Chop", "goal": "Send the test hand-off", "cwd": self.workspace,
                    "reach": "machine"
                }}),
            )
            .await;
        let colleague = made["result"]["id"].as_str().unwrap();
        let started = self
            .call("session.start", json!({"personaId": colleague}))
            .await;
        assert_eq!(started["ok"], true, "{started}");
        self.script([
            tool_call(
                "send",
                json!({"to": [self.persona], "title":"Check launch ownership", "wants":"work"}),
                "call_send",
            ),
            text("Sent."),
        ]);
        let sent = self
            .call(
                "session.prompt",
                json!({"personaId": colleague, "text":"Send Goldie the test hand-off."}),
            )
            .await;
        assert_eq!(sent["ok"], true, "{sent}");
        self.request().await;
        self.request().await;
        let wake = self.request().await.to_string();
        let id = wake
            .split_once("Pork Chop (item ")
            .unwrap_or_else(|| panic!("not a colleague wake: {wake}"))
            .1
            .split(')')
            .next()
            .unwrap()
            .to_owned();
        self.script([tool_call(
            "update_inbox",
            json!({"items":[{"id":id,"state":"taken","in_thread":false}]}),
            "call_take",
        )]);
        let taken = self.request().await.to_string();
        assert!(taken.contains("taken") && taken.contains(&id), "{taken}");
        id
    }

    async fn call(&mut self, cmd: &str, params: Value) -> Value {
        self.client.call(cmd, params).await
    }

    async fn prompt(&mut self, text: &str) {
        let sent = self
            .call(
                "session.prompt",
                json!({"personaId": self.persona, "text": text}),
            )
            .await;
        assert_eq!(sent["ok"], true, "{sent}");
    }

    async fn request(&mut self) -> Value {
        tokio::time::timeout(common::ANSWER, self.requests.recv())
            .await
            .expect("the model was asked nothing")
            .unwrap()
    }

    async fn turn_end(&mut self) -> Value {
        self.client
            .next_where(common::ANSWER, |frame| frame["event"]["kind"] == "turn")
            .await
    }

    /// Nothing more is asked of the model: no process woke it again.
    async fn quiet_for(&mut self, wait: Duration) {
        tokio::time::sleep(wait).await;
        if let Ok(request) = self.requests.try_recv() {
            panic!("the model was asked again: {request}");
        }
    }

    /// The pid a command wrote to `file` in the workspace, once it has.
    async fn pid(&self, file: &str) -> i32 {
        let path = self.workspace.join(file);
        common::until("the command writes its pid", || read_pid(&path).is_some()).await;
        read_pid(&path).unwrap()
    }

    /// What `PROBE_SHIMS` reports in this teammate's shell as it is now.
    #[cfg(target_os = "macos")]
    async fn probe_shims(&mut self) -> String {
        for file in ["go", "probe.done"] {
            let _ = std::fs::remove_file(self.workspace.join(file));
        }
        self.script([
            tool_call("shell", json!({"command": PROBE_SHIMS}), "call_probe"),
            text("Probing."),
            text("Probed."),
        ]);
        self.prompt("probe the developer tools").await;
        self.request().await;
        self.request().await;
        assert_eq!(self.turn_end().await["event"]["stopReason"], "end_turn");
        std::fs::write(self.workspace.join("go"), "").unwrap();
        // The probe's own end wakes the teammate, which says it is done.
        self.request().await;
        assert_eq!(self.turn_end().await["event"]["stopReason"], "end_turn");
        std::fs::read_to_string(self.workspace.join("probe.done")).unwrap()
    }

    /// A turn that leaves a long sleep running and replies; its pid.
    async fn leave_running(&mut self) -> i32 {
        self.leave_running_as("echo $$ > sleeper.pid; exec sleep 300")
            .await
            .0
    }

    /// A turn that leaves `command` running and replies; the pid it wrote
    /// to `sleeper.pid`, and its job id.
    async fn leave_running_as(&mut self, command: &str) -> (i32, String) {
        self.script([
            tool_call("shell", json!({"command": command}), "call_sleep"),
            text("Left it running."),
        ]);
        self.prompt("start the watcher").await;
        self.request().await;
        let job_id = receipt(&self.request().await);
        assert_eq!(self.turn_end().await["event"]["stopReason"], "end_turn");
        let pid = self.pid("sleeper.pid").await;
        assert!(alive(pid));
        (pid, job_id)
    }
}

fn read_pid(path: &Path) -> Option<i32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Whether the process we started is still there. Signal 0 only asks.
fn alive(pid: i32) -> bool {
    // SAFETY: kill takes no memory.
    unsafe { libc::kill(pid, 0) == 0 }
}

async fn until_dead(pid: i32) {
    common::until("the process is killed", || !alive(pid)).await;
}

/// The job id a launch receipt in this request names.
fn receipt(request: &Value) -> String {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .find_map(|message| {
            let content: Value = serde_json::from_str(message["content"].as_str()?).ok()?;
            content["job"]["job_id"].as_str().map(str::to_owned)
        })
        .expect("the request carries the launch receipt")
}

fn text(words: &str) -> Vec<Value> {
    vec![
        json!({"id":"chat_test","object":"chat.completion.chunk","created":1,"model":"vendor/coder","choices":[{"index":0,"delta":{"role":"assistant","content":words},"finish_reason":null}]}),
        json!({"id":"chat_test","object":"chat.completion.chunk","created":1,"model":"vendor/coder","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
    ]
}

/// An answer that says nothing at all.
fn nothing() -> Vec<Value> {
    vec![
        json!({"id":"chat_test","object":"chat.completion.chunk","created":1,"model":"vendor/coder","choices":[{"index":0,"delta":{"role":"assistant"},"finish_reason":"stop"}]}),
    ]
}

fn tool_call(name: &str, arguments: Value, call_id: &str) -> Vec<Value> {
    vec![
        json!({"id":"chat_test","object":"chat.completion.chunk","created":1,"model":"vendor/coder","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":call_id,"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]},"finish_reason":null}]}),
        json!({"id":"chat_test","object":"chat.completion.chunk","created":1,"model":"vendor/coder","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
    ]
}
