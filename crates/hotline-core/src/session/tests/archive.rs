//! Archiving: a teammate kept whole and off the roster, and put back; and
//! the desk's own archiving of a teammate left quiet.

use super::*;
use crate::contract::ScheduleKind;

const DAY_MS: i64 = 24 * 3_600_000;

fn named(id: &str, name: &str) -> Persona {
    let mut teammate = persona(id);
    teammate.name = name.to_string();
    teammate
}

fn team(name: &str, agents: Arc<Fake>, ids: &[(&str, &str)]) -> Arc<Room> {
    let log = scratch(name);
    for (id, name) in ids {
        enrol(&log, &named(id, name));
    }
    // No runtime and no releases endpoint: nothing here reaches the network.
    Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        agents,
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    )
}

fn on_the_roster(room: &Room) -> Vec<String> {
    crate::room::roster(&room.log)
        .into_iter()
        .map(|persona| persona.id)
        .collect()
}

fn set(room: &Room, key: &str, value: Value) {
    room.log
        .append(
            &StreamId::Room,
            &json!({"kind": "setting", "id": key, "value": value}),
        )
        .unwrap();
}

/// Archived, a teammate is stopped and refused a start by name, and its
/// record and conversation are as they were; restored, it is the same
/// teammate with the same conversation, and starts.
#[tokio::test]
async fn an_archived_teammate_is_stopped_and_kept_and_starts_again_once_restored() {
    let room = room("archive", Fake::new(Scripted::new(spoken_turn())));
    room.start("ada").await.unwrap();
    room.prompt("ada", "what is here?", None, None)
        .await
        .unwrap();
    let said = settled(&room, "ada", 5).await;
    until("the turn is over", || {
        room.info("ada").state == SessionState::Ready
    })
    .await;
    let record = room.persona("ada").unwrap();

    room.archive("ada").await.unwrap();
    assert_eq!(on_the_roster(&room), [] as [String; 0]);
    let kept = crate::room::archived(&room.log);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].archived_at.is_some());
    assert_eq!(
        Persona {
            archived_at: None,
            ..kept[0].clone()
        },
        record,
        "archiving changed the record beyond its stamp"
    );
    assert!(
        lock(&room.sessions).get("ada").is_none(),
        "the agent kept running"
    );
    let refused = crate::room::archived_words("Ada");
    assert_eq!(room.start("ada").await.unwrap_err(), refused);
    assert_eq!(
        room.prompt("ada", "still there?", None, None)
            .await
            .unwrap_err(),
        refused
    );
    assert_eq!(
        settled(&room, "ada", 5).await[..said.len()],
        said[..],
        "the conversation was not kept as it was"
    );
    // A press repeated after a lost answer is not an error.
    room.archive("ada").await.unwrap();

    // A desk that has restarted holds every authority open again, and the
    // stamp on the record alone still refuses, in the same words. Nothing is
    // said into the conversation on the way.
    room.capability_epoch("ada").activate();
    assert_eq!(room.start("ada").await.unwrap_err(), refused);
    assert_eq!(
        room.prompt("ada", "and now?", None, None)
            .await
            .unwrap_err(),
        refused
    );
    assert!(lock(&room.sessions).get("ada").is_none());
    assert_eq!(settled(&room, "ada", 5).await.len(), said.len());
    room.capability_epoch("ada").invalidate();

    room.restore("ada").await.unwrap();
    let back = room.persona("ada").unwrap();
    assert_eq!(
        Persona {
            updated_at: record.updated_at,
            ..back
        },
        record,
        "it came back as another teammate"
    );
    room.restore("ada").await.unwrap();
    room.start("ada").await.unwrap();
    assert_eq!(room.info("ada").state, SessionState::Ready);
    assert_eq!(settled(&room, "ada", 5).await[..said.len()], said[..]);
}

/// An archived lead is no lead, as a removed one is not, and restoring it
/// does not hand the role back: the lead is the person's to give.
#[tokio::test]
async fn archiving_the_lead_clears_the_lead() {
    let room = team(
        "archive-lead",
        Fake::new(Scripted::new(Vec::new())),
        &[("ada", "Ada"), ("bob", "Bob"), ("cy", "Cy")],
    );
    crate::room::write_lead(&room.log, Some("ada")).unwrap();

    room.archive("ada").await.unwrap();
    assert_eq!(crate::room::team_lead(&room.log), None);
    room.restore("ada").await.unwrap();
    assert_eq!(crate::room::team_lead(&room.log), None);
    assert_eq!(on_the_roster(&room), ["ada", "bob", "cy"]);
}

/// An archived teammate's due job neither fires nor is cleared away as a
/// removed teammate's is. Restored, a loop several intervals late fires
/// once, by the clock's rule for missed times, not once for each.
#[tokio::test]
async fn an_archived_teammates_job_waits_and_fires_once_when_it_is_restored() {
    let log = scratch("archive-job");
    let mut away = persona("ada");
    away.archived_at = Some(now_ms());
    enrol(&log, &away);
    let now = now_ms();
    let job = ScheduledJob {
        id: "job-away".to_string(),
        persona_id: "ada".to_string(),
        kind: ScheduleKind::Loop,
        when: None,
        every: Some(15_000),
        calendar: None,
        prompt: "sweep the harbour".to_string(),
        quiet: None,
        reminder: None,
        goal: None,
        until: None,
        times: None,
        without: None,
        dispatching: None,
        paused_on_move: None,
        operator_created: false,
        next_at: now - 5 * 15_000,
        created_at: now - 6 * 15_000,
        last_post: None,
        ended_at: None,
        final_firing: None,
        awaiting: None,
        from_item: None,
        skipped: None,
    };
    crate::room::append_schedule(&log, &job).unwrap();
    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(saying("s", "caught up"))),
    );
    let firings = || {
        room.log
            .load(&StreamId::Job("job-away".to_string()))
            .into_iter()
            .filter(|event| event["kind"] == "user")
            .count()
    };

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(firings(), 0, "an archived teammate's job fired");
    assert_eq!(
        crate::room::schedules(&room.log),
        [job],
        "the job was not kept as it was"
    );

    room.restore("ada").await.unwrap();
    until("the job fires", || firings() == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(firings(), 1, "the missed intervals were caught up");
}

/// A colleague's `send` to an archived teammate is refused with why, by
/// name or by id, and `list_teammates` does not list it.
#[tokio::test]
async fn a_colleague_cannot_send_to_an_archived_teammate_or_see_it_listed() {
    let room = team(
        "archive-send",
        Fake::new(Scripted::new(Vec::new())),
        &[("ada", "Ada"), ("bob", "Bob")],
    );
    room.archive("bob").await.unwrap();
    let tools = TeammateTools::new(&room, "ada");

    for to in ["Bob", "bob"] {
        let refused = tools
            .call("send", &json!({"to": [to], "message": "Are you there?"}))
            .await
            .unwrap_err();
        assert!(
            refused.starts_with("Bob is archived, so nothing can be sent to it."),
            "{refused}"
        );
    }
    assert!(
        crate::store::inbox::of(&room.log, "bob").is_empty(),
        "an item was kept for an archived teammate"
    );
    let listed = tools.call("list_teammates", &json!({})).await.unwrap();
    assert!(!listed.contains("Bob"), "{listed}");
}

/// With the setting unset nothing is archived, however long a teammate has
/// been quiet. Set, a teammate is archived once it has been quiet that long
/// and not before, counted from the newest line of its conversation.
#[tokio::test]
async fn a_teammate_is_archived_by_the_desk_only_after_the_quiet_the_person_chose() {
    let room = team(
        "archive-quiet",
        Fake::new(Scripted::new(Vec::new())),
        &[("ada", "Ada"), ("bob", "Bob"), ("cy", "Cy")],
    );
    crate::room::write_lead(&room.log, Some("cy")).unwrap();
    let now = now_ms();
    write_tape(
        &room.log,
        "bob",
        &[spoken("user", "u1", now - 3 * DAY_MS, "any news?")],
    );

    room.sweep_archive(now).await;
    assert_eq!(on_the_roster(&room), ["ada", "bob", "cy"], "never is never");

    set(&room, crate::room::ARCHIVE_AFTER_DAYS, json!(14));
    room.sweep_archive(now).await;
    assert_eq!(
        on_the_roster(&room),
        ["bob", "cy"],
        "Ada has said nothing since she was made, long ago; Bob spoke three days ago"
    );
    room.sweep_archive(now + 12 * DAY_MS).await;
    assert_eq!(on_the_roster(&room), ["cy"], "Bob has been quiet 15 days");

    // Restoring is the latest thing done with a teammate: the next look
    // leaves it, and its quiet is counted again from there.
    room.restore("ada").await.unwrap();
    room.sweep_archive(now_ms()).await;
    assert_eq!(on_the_roster(&room), ["ada", "cy"]);
}

/// However quiet, the desk leaves the lead, a pinned teammate, one with a
/// job still to run, one a card waits on the person for and one that is
/// working; a teammate with none of these goes.
#[tokio::test]
async fn the_desk_never_archives_a_teammate_the_person_still_has_use_for() {
    let gate = Arc::new(Semaphore::new(0));
    let room = team(
        "archive-exempt",
        Fake::new(Scripted::new(spoken_turn()).gated(gate.clone())),
        &[
            ("lead", "Lead"),
            ("pinned", "Pinned"),
            ("jobbed", "Jobbed"),
            ("asked", "Asked"),
            ("busy", "Busy"),
            ("quiet", "Quiet"),
        ],
    );
    crate::room::write_lead(&room.log, Some("lead")).unwrap();
    set(&room, "pinnedTeammates", json!(["pinned"]));
    set(&room, crate::room::ARCHIVE_AFTER_DAYS, json!(14));
    let now = now_ms();
    room.schedule_create(
        "jobbed",
        Brief::job(
            ScheduleKind::Schedule,
            Some(now + 20 * DAY_MS),
            None,
            None,
            None,
            "check the crane",
            false,
        )
        .unwrap(),
        false,
    )
    .unwrap();
    write_tape(
        &room.log,
        "asked",
        &[json!({
            "kind": "human_action", "id": "human:1", "ts": now, "actionId": "1",
            "reason": "Tap the prompt on your phone", "status": "pending",
        })],
    );
    room.start("busy").await.unwrap();
    room.prompt("busy", "keep going", None, None).await.unwrap();
    until("Busy is working", || {
        room.info("busy").state == SessionState::Thinking
    })
    .await;

    // A month on, with nothing said by anyone since.
    room.sweep_archive(now + 30 * DAY_MS).await;

    assert_eq!(
        on_the_roster(&room),
        ["lead", "pinned", "jobbed", "asked", "busy"]
    );
    let archived: Vec<String> = crate::room::archived(&room.log)
        .into_iter()
        .map(|persona| persona.id)
        .collect();
    assert_eq!(archived, ["quiet"]);
    gate.add_permits(100);
}
