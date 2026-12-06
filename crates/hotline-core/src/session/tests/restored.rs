//! A desk held after restoring a file it did not make (`session/restored.rs`):
//! the idle sweep's model call and the schedule clock wait for the person.

use super::*;

/// A restored chapter gone stale is not sent to a model for its note while
/// the desk is held; once the person lets go, the sweep closes it.
#[tokio::test]
async fn a_held_desk_sends_no_restored_chapter_for_its_note_until_let_go() {
    let log = scratch("held-sweep");
    enrol(&log, &persona("ada"));
    let stale = now_ms() - 10 * 3_600_000;
    write_tape(
        &log,
        "ada",
        &[
            json!({"kind": "chapter", "id": "c-ada", "ts": stale, "backendId": "hotline"}),
            spoken("user", "u1", stale + 1_000, "did the crane jam?"),
            spoken("agent", "a1", stale + 2_000, "It jammed."),
        ],
    );
    crate::backup::hold(log.root(), "theirs.hotlinebackup").unwrap();
    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::answering(Scripted::new(Vec::new()), note_json("Crane jam")),
    );

    room.sweep(now_ms(), &mut HashMap::new()).await;
    assert!(markers(&room, "ada")[0].get("closedBy").is_none(), "held");

    room.let_them_work().await.unwrap();
    room.sweep(now_ms(), &mut HashMap::new()).await;
    assert_eq!(markers(&room, "ada")[0]["closedBy"], "idle");
}

/// A job due at the start, the person's own, does not fire while the desk is
/// held; it is due again once the person lets go.
#[tokio::test]
async fn a_held_desk_fires_no_schedule_until_let_go() {
    let log = scratch("held-schedule");
    enrol(&log, &persona("ada"));
    log.append(
        &StreamId::Room,
        &json!({"kind": "schedule", "id": "s1", "personaId": "ada", "when": 1, "prompt": "check",
                "nextAt": 1, "createdAt": 1, "operatorCreated": true}),
    )
    .unwrap();
    crate::backup::hold(log.root(), "theirs.hotlinebackup").unwrap();
    let room = Room::with_agents(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(Vec::new())),
    );
    let jobs = crate::room::schedules(&room.log);
    assert_eq!(jobs.len(), 1);
    assert!(
        super::schedule::due(&room, &jobs, now_ms()).is_empty(),
        "held"
    );

    room.let_them_work().await.unwrap();
    assert_eq!(super::schedule::due(&room, &jobs, now_ms()).len(), 1);
}
