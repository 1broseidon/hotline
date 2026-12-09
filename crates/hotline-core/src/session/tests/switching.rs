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
fn begin(room: &Arc<Room>, target: &str, waiting: bool) -> u64 {
    let previous = room.persona("ada").unwrap();
    let mut moved = previous.clone();
    moved.backend_id = target.to_string();
    moved.model_id = None;
    moved.effort_id = None;
    moved.config_choices.clear();
    moved.updated_at = now_ms();
    room::append_persona(&room.log, &moved).unwrap();
    room.agent_switch_begin("ada", &previous, target, waiting)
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
    let token = begin(&room, "codex-acp", false);
    room.agent_switch_soon("ada", token).await.unwrap();
    assert_eq!(
        settled(&room).await,
        None,
        "landed: the row has nothing to say"
    );
    assert_eq!(room.persona("ada").unwrap().backend_id, "codex-acp");
    assert_eq!(agents.views().last().unwrap().backend_id, "codex-acp");
    assert_eq!(room.info("ada").state, SessionState::Ready);
    assert!(error_notices(&room).is_empty());
}

#[tokio::test]
async fn a_switch_whose_agent_does_not_start_goes_back_to_the_agent_model_and_effort_it_ran_on() {
    let (room, agents) = running_on_hotline("switch-refused-start").await;
    agents.refuse_backend("codex-acp", &never_started());
    let before = tape(&room, "ada").len();
    let token = begin(&room, "codex-acp", false);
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
    let token = begin(&room, "codex-acp", false);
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
    let token = begin(&room, "codex-acp", false);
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
    let first = begin(&room, "codex-acp", true);
    assert!(
        room.info("ada").agent_switch.unwrap().waiting,
        "waiting for the turn"
    );
    let second = begin(&room, "claude-acp", false);
    assert_eq!(
        room.info("ada").agent_switch.unwrap().backend_id,
        "claude-acp"
    );

    // The first one's turn comes and finds it superseded: nothing starts.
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
    let token = begin(&room, "codex-acp", false);
    room.agent_switch_soon("ada", token).await.unwrap();
    // A message sent now starts the teammate the way the window's send does.
    let info = room.start_for_person("ada").await.unwrap();
    assert_eq!(info.state, SessionState::Ready);
    assert_eq!(room.persona("ada").unwrap().backend_id, "hotline");
    assert!(
        room.info("ada").agent_switch.unwrap().failure.is_some(),
        "settled before the message's start"
    );
    assert!(error_notices(&room).is_empty());
}

#[tokio::test]
async fn a_desk_that_restarts_mid_switch_has_the_new_agent_on_record_and_nothing_on_the_row() {
    let (room, agents) = running_on_hotline("switch-restart").await;
    agents.refuse_backend("codex-acp", &never_started());
    let _token = begin(&room, "codex-acp", false);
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
    let _token = begin(&room, "codex-acp", true);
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
