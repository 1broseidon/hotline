//! Updating a harness whose CLI a teammate's session runs, on a machine
//! that cannot replace a running program's file (Windows) and on one that
//! can: the room lets go of the agents between turns first, refuses while
//! one works, and touches nothing anywhere else.

use super::*;
use crate::contract::HarnessUpdateState;
use crate::driver::acp::updates::{Harness, Scripted as Machine};

const INSTALL: &str = "/nodejs/npm.cmd install -g @google/gemini-cli@latest";

/// Gemini CLI, a native agent its sessions run as `gemini --acp`, installed
/// under an npm prefix on a Windows machine.
fn gemini_machine(moves: bool) -> Machine {
    let machine = Machine::new()
        .found("gemini", "/nodejs/gemini.cmd")
        .link(
            "/nodejs/gemini.cmd",
            "/nodejs/node_modules/@google/gemini-cli/dist/index.js",
        )
        .file("/nodejs/npm.cmd")
        .says("/nodejs/gemini.cmd --version", Ok("0.8.0"))
        .says(
            "/nodejs/npm.cmd view @google/gemini-cli version",
            Ok("0.9.0"),
        )
        .says(INSTALL, Ok("changed 1 package"));
    if moves {
        machine.then_says("/nodejs/gemini.cmd --version", "0.9.0")
    } else {
        machine
    }
}

/// Goldie on Gemini CLI, Huck on Codex, both up and between turns, Goldie
/// having said something so her conversation has a session to reopen.
async fn desk(name: &str, driver: Scripted) -> (Arc<Room>, Arc<Fake>) {
    let agents = Fake::new(driver);
    agents.reporting("s-1", false);
    let log = scratch(name);
    let mut goldie = persona("goldie");
    goldie.name = "Goldie".into();
    goldie.backend_id = "gemini".into();
    let mut huck = persona("huck");
    huck.name = "Huck".into();
    huck.backend_id = "codex-acp".into();
    enrol(&log, &goldie);
    enrol(&log, &huck);
    let room = Room::with_agents(log, Arc::new(DeskKeys), agents.clone());
    room.start("goldie").await.unwrap();
    room.start("huck").await.unwrap();
    (room, agents)
}

fn turns() -> Scripted {
    Scripted::turns(vec![
        saying("one", "Hello."),
        saying("two", "Still here."),
        saying("three", "And again."),
    ])
}

async fn said_hello(room: &Arc<Room>) {
    room.prompt("goldie", "hello", None, None).await.unwrap();
    settled(room, "goldie", 2).await;
    until("Goldie's session is kept to reopen", || {
        room.persona("goldie")
            .unwrap()
            .session_checkpoints
            .iter()
            .any(|kept| kept.backend_id == "gemini" && kept.session_id == "s-1")
    })
    .await;
}

fn gemini(room: &Room, machine: &Arc<Machine>) {
    room.harness_world(machine.clone());
    room.harness_updates.seed(vec![Harness {
        id: "gemini".into(),
        name: "Gemini CLI".into(),
        cli: Some("gemini".into()),
        package: None,
        release: None,
    }]);
}

/// Goldie's next message, the way the window sends one to a teammate that
/// is not running: started on the way, then said.
async fn next_message(room: &Arc<Room>, agents: &Fake, text: &str) {
    room.start_for_person("goldie").await.unwrap();
    room.prompt("goldie", text, None, None).await.unwrap();
    until("the line is answered", || {
        agents.prompts().iter().any(|heard| heard == text)
    })
    .await;
    let reopened = agents.views().last().unwrap().session_checkpoints.clone();
    assert!(
        reopened
            .iter()
            .any(|kept| kept.backend_id == "gemini" && kept.session_id == "s-1"),
        "her conversation is reopened where it was: {reopened:?}"
    );
}

#[tokio::test]
async fn on_windows_an_idle_teammate_is_let_go_of_before_its_cli_is_replaced() {
    let (room, agents) = desk("harness-let-go", turns()).await;
    said_hello(&room).await;
    let gate = Arc::new(Semaphore::new(0));
    let machine = Arc::new(gemini_machine(true).locking().gated(gate.clone()));
    gemini(&room, &machine);
    room.harness_updates.check_seeded(room.log.root(), 1).await;
    let built = agents.views().len();

    let updating = tokio::spawn({
        let room = room.clone();
        async move { room.harness_update("gemini").await }
    });
    // Held before its step runs: by then Goldie's agent is gone.
    until("Goldie is let go of", || !room.has_session("goldie")).await;
    assert!(!machine.ran().contains(&INSTALL.to_string()));
    assert_eq!(
        room.info("goldie").state,
        SessionState::Idle,
        "at rest as after a restart"
    );
    assert!(room.has_session("huck"), "another harness is not touched");
    gate.add_permits(1);
    let done = updating.await.unwrap().unwrap();
    assert_eq!(done.state, HarnessUpdateState::Updated);
    assert_eq!(done.version.as_deref(), Some("0.9.0"));
    assert_eq!(machine.waits(), [Duration::from_secs(2)]);
    assert!(
        !room.has_session("goldie"),
        "not started again by the update"
    );
    assert_eq!(agents.views().len(), built, "nothing was started");
    assert!(
        !notices(&room, "goldie")
            .iter()
            .any(|notice| notice.contains("stopped")),
        "nothing on her conversation says she was stopped"
    );

    next_message(&room, &agents, "are you there?").await;
    assert!(room.has_session("goldie"));
}

#[tokio::test]
async fn on_windows_a_teammate_mid_turn_refuses_the_update_and_nothing_is_stopped() {
    let held = Arc::new(Semaphore::new(0));
    let (room, agents) = desk("harness-mid-turn", turns().gated(held.clone())).await;
    let machine = Arc::new(gemini_machine(true).locking());
    gemini(&room, &machine);
    let checked = room.harness_updates.check_seeded(room.log.root(), 1).await;
    room.prompt("goldie", "hello", None, None).await.unwrap();
    until_state(&room, "goldie", SessionState::Thinking).await;

    let refused = room.harness_update("gemini").await.unwrap_err();
    assert_eq!(
        refused,
        "Gemini CLI is working for Goldie. Update when it is idle."
    );
    assert!(room.has_session("goldie"));
    assert!(room.has_session("huck"));
    assert!(!machine.ran().contains(&INSTALL.to_string()));
    assert_eq!(machine.waits(), Vec::<Duration>::new());
    assert_eq!(
        room.harness_updates.view(),
        checked,
        "the harness stands as it was"
    );
    assert_eq!(agents.cancel_count(), 0, "nothing was interrupted");
    held.add_permits(16);
    settled(&room, "goldie", 2).await;
}

#[tokio::test]
async fn on_windows_a_cli_still_in_use_fails_plainly_and_the_teammate_starts_at_its_next_message() {
    let (room, agents) = desk("harness-in-use", turns()).await;
    said_hello(&room).await;
    let machine = Arc::new(
        gemini_machine(false)
            .locking()
            .says(INSTALL, Err("EBUSY: resource busy or locked, rename 'C:\\nodejs\\node_modules\\@google\\gemini-cli'")),
    );
    gemini(&room, &machine);
    room.harness_updates.check_seeded(room.log.root(), 1).await;

    let failed = room.harness_update("gemini").await.unwrap();
    assert_eq!(failed.state, HarnessUpdateState::Failed);
    assert_eq!(
        failed.detail.as_deref(),
        Some(
            "Gemini CLI is in use and could not be replaced. Close anything else running it, or restart Hotline, and update again."
        )
    );
    assert_eq!(
        machine.ran().iter().filter(|line| *line == INSTALL).count(),
        3
    );
    assert!(!room.has_session("goldie"));
    next_message(&room, &agents, "still there?").await;
}

/// On a Mac or Linux nothing is let go of, and the update runs exactly the
/// commands it always ran.
#[tokio::test]
async fn where_a_running_cli_can_be_replaced_nothing_is_stopped() {
    let (room, _agents) = desk("harness-no-lock", turns()).await;
    said_hello(&room).await;
    let machine = Arc::new(gemini_machine(true));
    gemini(&room, &machine);
    room.harness_updates.check_seeded(room.log.root(), 1).await;
    let done = room.harness_update("gemini").await.unwrap();
    assert_eq!(done.state, HarnessUpdateState::Updated);
    assert!(room.has_session("goldie"));
    assert!(room.has_session("huck"));
    assert_eq!(machine.waits(), Vec::<Duration>::new());
    assert_eq!(
        machine.ran(),
        [
            "/nodejs/gemini.cmd --version",
            "/nodejs/npm.cmd view @google/gemini-cli version",
            INSTALL,
            "/nodejs/gemini.cmd --version",
            "/nodejs/npm.cmd view @google/gemini-cli version",
        ]
    );
}

/// A work thread between turns is parked the way the idle sweep parks one,
/// and comes back at its next line; a helper or command the harness runs
/// for the teammate is work, and the update waits for it.
#[tokio::test]
async fn on_windows_a_work_thread_is_parked_and_a_running_helper_refuses() {
    let (room, _agents) = desk("harness-side", turns()).await;
    let machine = Arc::new(gemini_machine(true).locking());
    gemini(&room, &machine);
    room.harness_updates.check_seeded(room.log.root(), 1).await;
    let summary = room
        .start_side("goldie", "Look at the winch")
        .await
        .unwrap();
    let thread = ThreadId::side(&summary.side_id);
    until("the thread's turn is over", || {
        room.sides
            .get(&thread.key)
            .is_some_and(|side| !side.working())
    })
    .await;
    let helper = crate::contract::RunningSubagent {
        run_id: "r1".into(),
        title: "Check the crane".into(),
        started_at: 1,
        kind: crate::contract::RunKind::Shell,
        last_step: None,
        steps: 0,
        command: Some("tail -f crane.log".into()),
        model: None,
        stoppable: false,
    };
    room.list_subagent("goldie", helper.clone(), true, None);
    assert_eq!(
        room.harness_update("gemini").await.unwrap_err(),
        "Gemini CLI is working for Goldie. Update when it is idle."
    );
    assert!(room.sides.get(&thread.key).is_some());
    assert!(room.has_session("goldie"));

    room.list_subagent("goldie", helper, false, None);
    let done = room.harness_update("gemini").await.unwrap();
    assert_eq!(done.state, HarnessUpdateState::Updated);
    assert!(!room.has_session("goldie"));
    until("the thread's agent is let go of", || {
        room.sides.get(&thread.key).is_none()
    })
    .await;
    assert_eq!(
        room.link_of(&thread).unwrap().state,
        crate::thread::ThreadState::Parked,
        "and the thread stays open, to come back at its next line"
    );
    assert!(room.has_session("huck"));
}
