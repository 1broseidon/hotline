//! Moving a teammate to another agent (owner's answer 1, 2026-12-08): a
//! switch whose agent starts lands; one whose agent does not start puts the
//! teammate back on the agent, model and effort it ran on, says why on the
//! switcher's row and in one quiet line, and never writes the failed start's
//! card on the conversation.

use super::*;
use crate::contract::AgentSwitch;

/// What `session.set_backend` does before it hands over: the record moved
/// to `target`, its own model and effort, and the switch begun. Answers the
/// token.
fn begin(room: &Arc<Room>, target: &str) -> u64 {
    let previous = room.persona("ada").unwrap();
    let mut moved = previous.clone();
    moved.backend_id = target.to_string();
    moved.model_id = None;
    moved.effort_id = None;
    moved.config_choices.clear();
    moved.mode_id = None;
    moved.updated_at = now_ms();
    room::append_persona(&room.log, &moved).unwrap();
    room.agent_switch_begin("ada", &previous, target)
}

/// Until the switch is settled: landed (none left) or failed.
async fn settled(room: &Room) -> Option<AgentSwitch> {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let now = room.info("ada").agent_switch;
        if now.as_ref().is_none_or(|switch| switch.failure.is_some()) {
            return now;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the switch never settled: {now:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Ada on Hotline Agent, on a model and effort of her own, up and running.
async fn running_on_hotline(name: &str) -> (Arc<Room>, Arc<Fake>) {
    let agents = Fake::new(Scripted::new(Vec::new()));
    let room = room(name, agents.clone());
    let mut ada = room.persona("ada").unwrap();
    ada.model_id = Some("anthropic/claude-sonnet-5".to_string());
    ada.effort_id = Some("high".to_string());
    ada.config_choices
        .insert("fast".to_string(), "on".to_string());
    room::append_persona(&room.log, &ada).unwrap();
    room.start("ada").await.unwrap();
    (room, agents)
}

fn error_notices(room: &Room) -> Vec<String> {
    tape(room, "ada")
        .iter()
        .filter(|event| event["kind"] == "notice" && event["level"] == "error")
        .map(|event| event["text"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Why a harness's start is refused, as an agent that never finished coming up says it.
fn never_started() -> String {
    crate::driver::failure::Failure::startup("codex-acp never answered.".to_string()).notice()
}

/// A start on Codex with this notice, as a signed-out harness comes up.
const SIGNED_OUT: &str = "Agent sign-in expired: Sign in to Codex again.\n\n{\"hotlineFailure\":{\"kind\":\"agent_auth\",\"title\":\"Agent sign-in expired\"}}";

#[tokio::test]
async fn a_switch_whose_agent_starts_lands_on_it_and_leaves_nothing_on_the_row() {
    let (room, agents) = running_on_hotline("switch-lands").await;
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();
    assert_eq!(
        settled(&room).await,
        None,
        "landed: the row has nothing to say"
    );
    assert_eq!(room.persona("ada").unwrap().backend_id, "codex-acp");
    assert_eq!(agents.views().last().unwrap().backend_id, "codex-acp");
    assert_eq!(room.info("ada").state, SessionState::Ready);
    assert_eq!(error_notices(&room), Vec::<String>::new());
}

#[tokio::test]
async fn a_switch_whose_agent_does_not_start_goes_back_to_the_agent_model_and_effort_it_ran_on() {
    let (room, agents) = running_on_hotline("switch-refused-start").await;
    agents.refuse_backend("codex-acp", &never_started());
    let before = tape(&room, "ada").len();
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();

    let failed = settled(&room).await.expect("the row says why");
    assert_eq!(failed.backend_id, "codex-acp");
    assert_eq!(failed.failure.as_deref(), Some("startup"));
    assert_eq!(failed.said.as_deref(), never_started().split("\n\n").next());
    // The record is back as it was: agent, model, effort and settings.
    let back = room.persona("ada").unwrap();
    assert_eq!(back.backend_id, "hotline");
    assert_eq!(back.model_id.as_deref(), Some("anthropic/claude-sonnet-5"));
    assert_eq!(back.effort_id.as_deref(), Some("high"));
    assert_eq!(
        back.config_choices.get("fast").map(String::as_str),
        Some("on")
    );
    // Up again on the agent it ran on.
    assert_eq!(room.info("ada").state, SessionState::Ready);
    assert_eq!(agents.views().last().unwrap().backend_id, "hotline");
    // One quiet line, nothing worse.
    let said: Vec<Value> = tape(&room, "ada")[before..].to_vec();
    let lines: Vec<(&str, &str)> = said
        .iter()
        .filter(|event| event["kind"] == "notice")
        .map(|event| {
            (
                event["level"].as_str().unwrap(),
                event["text"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(lines, vec![("info", "Codex didn't start")]);
}

#[tokio::test]
async fn a_switch_to_a_signed_out_agent_goes_back_too_and_its_sign_in_card_is_not_written() {
    let (room, agents) = running_on_hotline("switch-signed-out").await;
    agents.sign_out_backend("codex-acp", SIGNED_OUT);
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();

    let failed = settled(&room).await.expect("the row says why");
    assert_eq!(failed.failure.as_deref(), Some("agent_auth"));
    assert_eq!(
        failed.said.as_deref(),
        Some("Agent sign-in expired: Sign in to Codex again.")
    );
    assert_eq!(room.persona("ada").unwrap().backend_id, "hotline");
    assert_eq!(room.info("ada").state, SessionState::Ready);
    assert!(
        error_notices(&room).is_empty(),
        "{:?}",
        error_notices(&room)
    );
}

#[tokio::test]
async fn when_the_agent_it_ran_on_does_not_start_either_it_stays_there_with_its_error() {
    let (room, agents) = running_on_hotline("switch-both-fail").await;
    agents.refuse_backend("codex-acp", &never_started());
    agents.refuse_backend("hotline", "Hotline Agent unavailable: connect a provider.");
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();

    let failed = settled(&room).await.expect("the row says why");
    assert_eq!(failed.backend_id, "codex-acp");
    // On the agent it ran on, stopped with that agent's own reason, said
    // as a failed restart is said: once, on the conversation.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while error_notices(&room).is_empty() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(room.persona("ada").unwrap().backend_id, "hotline");
    let info = room.info("ada");
    assert_eq!(info.state, SessionState::Stopped);
    assert_eq!(
        info.error.as_deref(),
        Some("Hotline Agent unavailable: connect a provider.")
    );
    assert_eq!(
        error_notices(&room),
        vec!["Ada did not start: Hotline Agent unavailable: connect a provider.".to_string()]
    );
}

#[tokio::test]
async fn a_later_switch_supersedes_one_on_its_way_and_still_goes_back_to_the_agent_that_ran() {
    let (room, agents) = running_on_hotline("switch-superseded").await;
    agents.refuse_backend("claude-acp", "Agent did not start: claude never answered.");
    let first = begin(&room, "codex-acp");
    let second = begin(&room, "claude-acp");
    assert_eq!(
        room.info("ada").agent_switch.unwrap().backend_id,
        "claude-acp"
    );

    // The first one's work comes and finds it superseded: nothing starts.
    room.agent_switch_soon("ada", first).await.unwrap();
    room.agent_switch_soon("ada", second).await.unwrap();
    let failed = settled(&room).await.expect("the row says why");
    assert_eq!(failed.backend_id, "claude-acp");
    assert!(
        agents
            .views()
            .iter()
            .all(|view| view.backend_id != "codex-acp"),
        "Codex was never started"
    );
    // Back on the agent that ran, not the one it was only moving to.
    assert_eq!(room.persona("ada").unwrap().backend_id, "hotline");
}

#[tokio::test]
async fn a_start_asked_for_right_after_the_switch_waits_for_it_and_finds_the_agent_it_settled_on() {
    let (room, agents) = running_on_hotline("switch-queued").await;
    agents.refuse_backend("codex-acp", &never_started());
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();
    // A message sent now starts the teammate the way the window's send does.
    let info = room.start_for_person("ada").await.unwrap();
    assert_eq!(info.state, SessionState::Ready);
    assert_eq!(room.persona("ada").unwrap().backend_id, "hotline");
    assert!(
        room.info("ada").agent_switch.unwrap().failure.is_some(),
        "settled before the message's start"
    );
    assert_eq!(error_notices(&room), Vec::<String>::new());
}

#[tokio::test]
async fn a_desk_that_restarts_mid_switch_has_the_new_agent_on_record_and_nothing_on_the_row() {
    let (room, agents) = running_on_hotline("switch-restart").await;
    agents.refuse_backend("codex-acp", &never_started());
    let _token = begin(&room, "codex-acp");
    let log = room.log.clone();
    drop(room);
    // The desk comes back on the same log: the record names the new agent,
    // and a start there fails the way a failed start always has.
    let reopened = Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        agents.clone(),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    );
    assert_eq!(reopened.persona("ada").unwrap().backend_id, "codex-acp");
    assert_eq!(reopened.info("ada").agent_switch, None);
    assert!(reopened.start_for_person("ada").await.is_err());
    assert_eq!(
        error_notices(&reopened),
        vec![format!("Ada did not start: {}", never_started())]
    );
}

#[tokio::test]
async fn a_refusal_before_anything_changed_is_said_on_the_row_and_leaves_a_switch_on_its_way_be() {
    let (room, _agents) = running_on_hotline("switch-refusal").await;
    room.agent_switch_refused(
        "ada",
        "grok-build",
        "not_ready",
        "Grok Build is not ready: Not installed",
    );
    let refused = room.info("ada").agent_switch.unwrap();
    assert_eq!(
        (refused.backend_id.as_str(), refused.failure.as_deref()),
        ("grok-build", Some("not_ready"))
    );
    let _token = begin(&room, "codex-acp");
    room.agent_switch_refused(
        "ada",
        "grok-build",
        "not_ready",
        "Grok Build is not ready: Not installed",
    );
    let pending = room.info("ada").agent_switch.unwrap();
    assert_eq!(
        (pending.backend_id.as_str(), pending.failure),
        ("codex-acp", None)
    );
}

/// Ada's reply to one line, a turn of its own.
fn reply(text: &str) -> Vec<Update> {
    vec![
        Update::Message {
            kind: MessageKind::Agent,
            id: text.to_string(),
            text: text.to_string(),
        },
        Update::Turn {
            stop_reason: "end_turn".into(),
            usage: None,
        },
    ]
}

/// Ada on Hotline Agent, caught in the middle of a turn that only a cancel
/// ends: its next update waits on `gate`, which nothing opens.
async fn mid_turn(name: &str) -> (Arc<Room>, Arc<Fake>, Arc<Semaphore>) {
    let gate = Arc::new(Semaphore::new(0));
    let agents =
        Fake::new(Scripted::turns(vec![reply("first"), reply("second")]).gated(gate.clone()));
    let room = room(name, agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "first", None, None).await.unwrap();
    until("the turn is going", || {
        room.info("ada").state == SessionState::Thinking
    })
    .await;
    (room, agents, gate)
}

fn notices(room: &Room) -> Vec<String> {
    tape(room, "ada")
        .iter()
        .filter(|event| event["kind"] == "notice")
        .filter_map(|event| event["text"].as_str().map(str::to_string))
        .collect()
}

/// Picking another agent while a turn runs stops that run the way the
/// person's Stop does, says so in one line, and moves the teammate at once:
/// nothing waits for a turn that may never end by itself.
#[tokio::test]
async fn picking_another_agent_mid_turn_stops_the_run_and_moves_at_once() {
    let (room, agents, _gate) = mid_turn("switch-mid-turn").await;
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();
    assert_eq!(settled(&room).await, None, "landed without the turn ending");
    until("up on the new agent", || {
        room.info("ada").state == SessionState::Ready
            && agents
                .views()
                .last()
                .is_some_and(|view| view.backend_id == "codex-acp")
    })
    .await;
    assert!(agents.cancel_count() >= 1, "the run was stopped");
    assert_eq!(
        notices(&room),
        vec!["Stopped Hotline Agent's run to switch to Codex.".to_string()]
    );
    assert_eq!(error_notices(&room), Vec::<String>::new());
}

/// The stop and the move are the room's, not any agent's: they hold between
/// every pair of the agents the switcher leads with, each named as the
/// conversation names it. Copilot is Hotline Agent on a Copilot model.
#[tokio::test]
async fn every_pair_of_agents_stops_the_run_and_moves_at_once() {
    const AGENTS: [(&str, &str); 6] = [
        ("hotline", "Hotline Agent"),
        ("claude-acp", "Claude Code"),
        ("codex-acp", "Codex"),
        ("antigravity-acp", "Google Antigravity"),
        ("grok-build", "Grok Build"),
        ("muse-acp", "Muse Code"),
    ];
    for (from, from_name) in AGENTS {
        for (to, to_name) in AGENTS.iter().copied().filter(|(to, _)| *to != from) {
            let gate = Arc::new(Semaphore::new(0));
            let agents = Fake::new(Scripted::turns(vec![reply("first")]).gated(gate));
            let room = room(&format!("switch-pair-{from}-{to}"), agents.clone());
            let mut ada = room.persona("ada").unwrap();
            ada.backend_id = from.to_string();
            room::append_persona(&room.log, &ada).unwrap();
            room.start("ada").await.unwrap();
            room.prompt("ada", "first", None, None).await.unwrap();
            until("the turn is going", || {
                room.info("ada").state == SessionState::Thinking
            })
            .await;
            let token = begin(&room, to);
            room.agent_switch_soon("ada", token).await.unwrap();
            assert_eq!(settled(&room).await, None, "{from} to {to}");
            until("up on the new agent", || {
                room.info("ada").state == SessionState::Ready
                    && room.info("ada").backend_id.as_deref() == Some(to)
            })
            .await;
            assert_eq!(
                notices(&room),
                vec![format!("Stopped {from_name}'s run to switch to {to_name}.")],
                "{from} to {to}"
            );
        }
    }
}

/// A line said right after the switch goes to the new agent, never into the
/// run the switch stopped.
#[tokio::test]
async fn a_line_said_right_after_a_switch_mid_turn_is_answered_by_the_new_agent() {
    let (room, agents, gate) = mid_turn("switch-line-after").await;
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();
    gate.add_permits(64);
    room.prompt("ada", "second", None, None).await.unwrap();
    until("the new agent answered", || agents.prompts_on().len() == 2).await;
    assert_eq!(
        agents.prompts_on(),
        vec![
            ("hotline".to_string(), "first".to_string()),
            ("codex-acp".to_string(), "second".to_string()),
        ]
    );
    assert!(
        agents.steered().is_empty(),
        "nothing joined the stopped run"
    );
    assert_eq!(room.persona("ada").unwrap().backend_id, "codex-acp");
}

/// Stop reaches the run that is live, whatever the record names: pressed
/// while the switch still waits for the start gate, it stops the old
/// agent's run, and the switch then lands without saying it stopped one.
#[tokio::test]
async fn stop_while_a_switch_is_on_its_way_stops_the_run_that_is_live() {
    let (room, agents, _gate) = mid_turn("switch-stop-live").await;
    let held = room.start_gate("ada").lock_owned().await;
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();
    room.interrupt("ada").unwrap();
    until("the run stopped", || {
        room.info("ada").state != SessionState::Thinking
    })
    .await;
    assert_eq!(agents.cancel_count(), 1);
    drop(held);
    assert_eq!(settled(&room).await, None);
    until("up on the new agent", || {
        room.info("ada").state == SessionState::Ready
            && agents
                .views()
                .last()
                .is_some_and(|view| view.backend_id == "codex-acp")
    })
    .await;
    assert!(
        notices(&room)
            .iter()
            .all(|text| !text.starts_with("Stopped")),
        "{:?}",
        notices(&room)
    );
}

/// While a switch is on its way the session still up is the old agent's:
/// it says which agent that is, so nothing draws its models, modes or
/// settings as the new agent's (`wire/roster.rs` `offered`).
#[tokio::test]
async fn a_live_session_says_which_agent_it_runs_on() {
    let (room, _agents, _gate) = mid_turn("switch-says-agent").await;
    assert_eq!(room.info("ada").backend_id.as_deref(), Some("hotline"));
    let held = room.start_gate("ada").lock_owned().await;
    let token = begin(&room, "codex-acp");
    room.agent_switch_soon("ada", token).await.unwrap();
    assert_eq!(room.persona("ada").unwrap().backend_id, "codex-acp");
    assert_eq!(room.info("ada").backend_id.as_deref(), Some("hotline"));
    drop(held);
    settled(&room).await;
    until("up on the new agent", || {
        room.info("ada").backend_id.as_deref() == Some("codex-acp")
    })
    .await;
}

/// The review's edge: a record that cannot be put back is not said to have
/// gone back. The row says the agent did not start and the teammate is
/// still on it, and nothing else is started.
#[cfg(unix)]
#[tokio::test]
async fn a_record_that_cannot_be_put_back_is_said_on_the_row_as_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let (room, agents) = running_on_hotline("switch-not-back").await;
    agents.refuse_backend("codex-acp", &never_started());
    let token = begin(&room, "codex-acp");
    // The room's record can no longer be written.
    let record = hotline_support::paths::room_path(room.log.root());
    assert!(record.exists(), "{}", record.display());
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o444)).unwrap();
    if std::fs::OpenOptions::new()
        .append(true)
        .open(&record)
        .is_ok()
    {
        // Run as a user no permission stops: nothing to show here.
        std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o644)).unwrap();
        return;
    }
    let started = agents.views().len();
    room.agent_switch_soon("ada", token).await.unwrap();
    let failed = settled(&room).await.expect("the row says why");
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(failed.backend_id, "codex-acp");
    assert_eq!(failed.failure.as_deref(), Some("not_back"));
    let said = failed.said.unwrap();
    assert!(
        said.starts_with(never_started().split("\n\n").next().unwrap()),
        "{said}"
    );
    assert!(said.contains("could not go back"), "{said}");
    assert_eq!(room.persona("ada").unwrap().backend_id, "codex-acp");
    assert!(
        agents.views()[started..]
            .iter()
            .all(|view| view.backend_id == "codex-acp"),
        "the agent it ran on was not started under a record naming another"
    );
}

/// The review's L1: going back is a change of agent like any other. Ada on
/// Claude, which runs as the person, with her computer and a key granted
/// to it protected; moved to Hotline Agent, confined, her computer is
/// handed that key as Hotline Agent starts. It does not start, and going
/// back to Claude stops the computer before Claude is started, as moving
/// her there by hand would, so the key is gone; Claude's start holds it back.
#[cfg(unix)]
#[tokio::test]
async fn going_back_to_an_agent_that_runs_as_the_person_stops_the_computer_a_key_reached() {
    let fixture = computer_room("switch-back-keys", Some("0.13.0"), TWO_RELEASES, true).await;
    let room = fixture.room.clone();
    room.vault
        .as_ref()
        .unwrap()
        .set_shared(
            "GITHUB_TOKEN",
            crate::vault::StoredSecret::Variable {
                value: "ghp_notarealtoken00000000000000000000001".into(),
                r#use: Some(
                    crate::vault::resolve_used_with(&crate::contract::UsedWith {
                        service: "github".into(),
                        host: None,
                    })
                    .unwrap(),
                ),
            },
        )
        .unwrap();
    let mut ada = room.persona("ada").unwrap();
    ada.backend_id = "claude-acp".to_string();
    ada.reach = Some(crate::contract::Reach::Workspace);
    ada.secrets = Some(vec!["GITHUB_TOKEN".to_string()]);
    ada.secret_grants = Some(vec![crate::contract::SecretGrant {
        name: "GITHUB_TOKEN".to_string(),
        readable: false,
        on: None,
    }]);
    enrol(&room.log, &ada);
    room.start("ada").await.unwrap();
    let state = || std::fs::read_to_string(fixture.root.join("state")).unwrap();
    assert_eq!(state().trim(), "running");
    let handed = |set: &std::collections::BTreeMap<String, Value>| set.contains_key("GITHUB_TOKEN");
    assert!(
        !fixture.taken.sets().iter().any(handed),
        "on Claude the protected key is held back"
    );
    let commands = || {
        std::fs::read_to_string(fixture.root.join("argv.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let seen = commands().len();
    let sets = fixture.taken.sets().len();

    fixture
        .agents
        .refuse_backend("hotline", "Hotline Agent unavailable: connect a provider.");
    let token = begin(&room, "hotline");
    room.agent_switch_soon("ada", token).await.unwrap();
    let failed = settled(&room).await.expect("the row says why");
    assert_eq!(failed.backend_id, "hotline");
    until("back up on Claude", || {
        room.info("ada").state == SessionState::Ready
            && fixture
                .agents
                .views()
                .last()
                .is_some_and(|view| view.backend_id == "claude-acp")
    })
    .await;
    assert_eq!(room.persona("ada").unwrap().backend_id, "claude-acp");

    // The failed start got as far as the computer, and handed it the key.
    let after: Vec<_> = fixture.taken.sets()[sets..].to_vec();
    let first_with = after.iter().position(handed);
    assert!(
        first_with.is_some(),
        "Hotline Agent's start handed the key: {after:?}"
    );
    // Going back stopped it, before Claude's start started it again.
    let since = commands()[seen..].to_vec();
    let stop = since
        .iter()
        .position(|line| line.starts_with("stop "))
        .unwrap_or_else(|| panic!("the computer was stopped going back: {since:?}"));
    assert!(
        since[stop..].iter().any(|line| line.starts_with("start ")),
        "and started again for Claude after the stop: {since:?}"
    );
    // Claude's own start holds the key back again.
    assert!(!handed(after.last().unwrap()), "{after:?}");
}

/// Going back puts back a mode only when the person picked it on the agent
/// it goes back to: not one the record holds from another writer, and not
/// one picked on another agent.
#[tokio::test]
async fn going_back_restores_only_the_mode_the_person_picked_on_that_agent() {
    for (case, picked_on) in [
        ("picked", Some("hotline")),
        ("unpicked", None),
        ("elsewhere", Some("codex-acp")),
    ] {
        let (room, agents) = running_on_hotline(&format!("switch-mode-{case}")).await;
        let mut ada = room.persona("ada").unwrap();
        ada.mode_id = Some("plan".to_string());
        room::append_persona(&room.log, &ada).unwrap();
        if let Some(backend) = picked_on {
            crate::session::switch::mode_chosen(room.log.root(), "ada", backend, "plan");
        }
        agents.refuse_backend("codex-acp", &never_started());
        let token = begin(&room, "codex-acp");
        assert_eq!(
            room.persona("ada").unwrap().mode_id,
            None,
            "{case}: the new agent's default"
        );
        room.agent_switch_soon("ada", token).await.unwrap();
        settled(&room).await.expect("the row says why");
        let back = room.persona("ada").unwrap();
        assert_eq!(back.backend_id, "hotline");
        assert_eq!(
            back.mode_id.as_deref(),
            (case == "picked").then_some("plan"),
            "{case}"
        );
    }
}

/// Back in the mode that approves everything, which the person picked
/// there, the conversation is told again that no card will appear, once the
/// agent is up in it. It is said from what was started: a launch mode that
/// asks first (Ask first), or Always approve that the agent's own settings
/// barred so its process was started without the flag, says nothing.
#[tokio::test]
async fn going_back_into_always_approve_says_again_that_cards_are_skipped() {
    use crate::driver::acp::modes::{ASK_FIRST, RUN_EVERYTHING, relaunches};
    let always = ["cursor", "grok-build"]
        .into_iter()
        .find(|backend| relaunches(backend, RUN_EVERYTHING))
        .expect("an agent whose Always approve is a launch");
    for (case, mode, launched) in [
        ("always", RUN_EVERYTHING, true),
        ("ask-first", ASK_FIRST, false),
        ("barred", RUN_EVERYTHING, false),
    ] {
        let (room, agents) = running_on_hotline(&format!("switch-mode-{case}")).await;
        if launched {
            agents.launch_in_mode(always, mode);
        }
        if case == "barred" {
            agents.launch_in_mode(always, mode);
            agents.bar_mode(always, mode);
        }
        let mut ada = room.persona("ada").unwrap();
        ada.backend_id = always.to_string();
        ada.mode_id = Some(mode.to_string());
        room::append_persona(&room.log, &ada).unwrap();
        crate::session::switch::mode_chosen(room.log.root(), "ada", always, mode);
        agents.refuse_backend("codex-acp", &never_started());
        let token = begin(&room, "codex-acp");
        room.agent_switch_soon("ada", token).await.unwrap();
        settled(&room).await.expect("the row says why");
        // The switch holds the start gate until the agent it went back to is
        // up and anything it says of that is said.
        drop(room.start_gate("ada").lock().await);
        // A barred mode is not kept: the start that was refused it clears it.
        let barred = case == "barred";
        assert_eq!(
            room.persona("ada").unwrap().mode_id.as_deref(),
            (!barred).then_some(mode),
            "{case}"
        );
        let name = crate::driver::acp::registry::name_of(room.log.root(), always).unwrap();
        let told: Vec<String> = tape(&room, "ada")
            .iter()
            .filter(|event| event["kind"] == "notice")
            .filter_map(|event| event["text"].as_str().map(str::to_string))
            .collect();
        let count = |said: &str| told.iter().filter(|text| *text == said).count();
        assert_eq!(
            count(&format!("{name} skips permission cards")),
            usize::from(launched),
            "{case}: {told:?}"
        );
        assert_eq!(
            count(crate::driver::acp::ALWAYS_APPROVE_BLOCKED),
            usize::from(barred),
            "{case}: {told:?}"
        );
    }
}

/// A teammate in a mode its agent's own settings bar (Grok Build's Always
/// approve under `disable_bypass_permissions_mode`) is started without it;
/// its record stops naming it, it is not kept as the pick to restore, and
/// the conversation is told once, not at every start.
#[tokio::test]
async fn a_start_barred_from_always_approve_clears_it_and_says_so_once() {
    use crate::driver::acp::modes::RUN_EVERYTHING;
    let (room, agents) = running_on_hotline("barred-always").await;
    agents.launch_in_mode("grok-build", RUN_EVERYTHING);
    agents.bar_mode("grok-build", RUN_EVERYTHING);
    let mut ada = room.persona("ada").unwrap();
    ada.backend_id = "grok-build".to_string();
    ada.mode_id = Some(RUN_EVERYTHING.to_string());
    room::append_persona(&room.log, &ada).unwrap();
    crate::session::switch::mode_chosen(room.log.root(), "ada", "grok-build", RUN_EVERYTHING);
    room.reattach("ada").await.unwrap();
    room.reattach("ada").await.unwrap();
    assert_eq!(room.persona("ada").unwrap().mode_id, None);
    assert_eq!(room.launched_mode("ada"), None);
    assert_eq!(
        crate::session::switch::chosen_mode(room.log.root(), "ada"),
        None
    );
    let blocked = tape(&room, "ada")
        .iter()
        .filter(|event| event["kind"] == "notice")
        .filter(|event| event["text"] == crate::driver::acp::ALWAYS_APPROVE_BLOCKED)
        .count();
    assert_eq!(blocked, 1);
}

/// Stop on an agent that does not answer its cancel: within the grace the
/// turn is still the agent's to end; past it Hotline ends the agent, says
/// so in one line, and the teammate is up again in the same conversation,
/// answering the next line. Any agent: the room does it, not the driver.
#[tokio::test]
async fn stop_on_an_agent_that_does_not_stop_ends_it_and_the_teammate_answers_straight_after() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![reply("first"), reply("second")])
            .gated(gate.clone())
            .ignoring_cancel(),
    );
    let room = room("force-stop", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "first", None, None).await.unwrap();
    until("the turn is going", || {
        room.info("ada").state == SessionState::Thinking
    })
    .await;
    let started = agents.views().len();
    room.interrupt("ada").unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        room.info("ada").state,
        SessionState::Thinking,
        "in the grace"
    );
    assert_eq!(agents.views().len(), started);
    until("ended and up again", || {
        room.info("ada").state == SessionState::Ready && agents.views().len() == started + 1
    })
    .await;
    assert_eq!(
        notices(&room),
        vec!["Hotline Agent didn't stop, so Hotline ended it.".to_string()]
    );
    gate.add_permits(64);
    room.prompt("ada", "second", None, None).await.unwrap();
    until("the next line is answered", || {
        agents.prompts_on().len() == 2
    })
    .await;
    assert_eq!(room.info("ada").state, SessionState::Ready);
}

/// An agent that ends its turn within the grace is left be: no line, no
/// restart, even with a next turn already running when the grace is over.
#[tokio::test]
async fn a_turn_that_stops_in_time_is_not_ended_by_hotline() {
    let gate = Arc::new(Semaphore::new(0));
    let agents =
        Fake::new(Scripted::turns(vec![reply("first"), reply("second")]).gated(gate.clone()));
    let room = room("stops-in-time", agents.clone());
    room.start("ada").await.unwrap();
    room.prompt("ada", "first", None, None).await.unwrap();
    until("the turn is going", || {
        room.info("ada").state == SessionState::Thinking
    })
    .await;
    let started = agents.views().len();
    room.interrupt("ada").unwrap();
    until("stopped", || room.info("ada").state == SessionState::Ready).await;
    room.prompt("ada", "second", None, None).await.unwrap();
    until("the next turn is going", || {
        room.info("ada").state == SessionState::Thinking
    })
    .await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(room.info("ada").state, SessionState::Thinking);
    assert_eq!(agents.views().len(), started);
    assert!(notices(&room).is_empty(), "{:?}", notices(&room));
}
