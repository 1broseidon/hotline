//! A desk from 0.50 opened by this build: its Always was the sender's id in
//! the receiver's `allowedSenders` and an informed record beside it, both
//! written as 0.50.2 wrote them.

use super::*;

/// A teammate's record as 0.50.2 wrote it, `allowedSenders` and all.
fn enrol_050(log: &Log, persona: &Persona, allowed: &[&str]) {
    let mut event = serde_json::to_value(persona).unwrap();
    event["kind"] = json!("persona");
    event["allowedSenders"] = json!(allowed);
    log.append(&StreamId::Room, &event).unwrap();
}

/// An informed record as 0.50.2 wrote it: no footings.
fn informed_050(log: &Log, from: &str, to: &str) {
    log.append(
        &StreamId::Room,
        &json!({"kind": INFORMED, "id": informed_id(from, to), "from": from, "to": to}),
    )
    .unwrap();
}

/// One as 0.50.2's agent switch left it.
fn cleared_050(log: &Log, from: &str, to: &str) {
    log.append(
        &StreamId::Room,
        &json!({"kind": INFORMED, "id": informed_id(from, to), "from": from, "to": to,
            "deleted": true, "widened": "agent"}),
    )
    .unwrap();
}

fn teammate(id: &str, backend: &str, reach: Option<Reach>) -> Persona {
    let mut one = persona(id);
    one.name = id.to_string();
    one.backend_id = backend.into();
    one.reach = reach;
    one
}

/// The desk 0.50.2 left: each of the five cases the upgrade settles.
///
/// - Bob on Claude Code allows Ada, both halves: step 1, his agent now.
/// - Cy on Hotline Agent with Whole machine off allows Ada: step 1, the
///   narrower `hotline`.
/// - Dee's record from Ada is live but Dee no longer lists her: the window's
///   Revoke left it behind (step 2).
/// - Eve lists Ada with no record at all (step 3).
/// - Fay's from Ada was cleared by an agent switch (step 5).
fn desk_050(name: &str) -> Log {
    let log = scratch(name);
    enrol_050(
        &log,
        &teammate("ada", "hotline", Some(Reach::Workspace)),
        &[],
    );
    enrol_050(
        &log,
        &teammate("bob", "claude-acp", Some(Reach::Machine)),
        &["ada"],
    );
    enrol_050(
        &log,
        &teammate("cy", "hotline", Some(Reach::Workspace)),
        &["ada"],
    );
    enrol_050(&log, &teammate("dee", "codex-acp", None), &[]);
    enrol_050(&log, &teammate("eve", "codex-acp", None), &["ada"]);
    enrol_050(&log, &teammate("fay", "codex-acp", None), &[]);
    informed_050(&log, "ada", "bob");
    informed_050(&log, "ada", "cy");
    informed_050(&log, "ada", "dee");
    cleared_050(&log, "ada", "fay");
    log
}

/// Each live record and what it covers, and each teammate whose record
/// still lists senders.
fn settled(log: &Log) -> (Vec<(String, Value)>, Vec<String>) {
    let room = log.load(&StreamId::Room);
    let records = room
        .iter()
        .filter(|event| event["kind"] == INFORMED && live(event))
        .map(|event| {
            (
                event["to"].as_str().unwrap().to_string(),
                event["footings"].clone(),
            )
        })
        .collect();
    let listing = room
        .iter()
        .filter(|event| event["kind"] == "persona")
        .filter(|event| {
            event["allowedSenders"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty())
        })
        .map(|event| event["id"].as_str().unwrap().to_string())
        .collect();
    (records, listing)
}

#[test]
fn each_step_of_the_upgrade_from_050_and_the_pass_run_twice() {
    let log = desk_050("upgrade-steps");
    upgrade(&log).unwrap();
    let once = settled(&log);
    assert_eq!(
        once.0,
        [
            ("bob".to_string(), json!(["claude-acp"])),
            ("cy".to_string(), json!(["hotline"])),
        ],
        "step 1 covers where each stands now; step 2 takes Dee's; step 5 leaves Fay's"
    );
    assert_eq!(
        once.1,
        [] as [String; 0],
        "steps 3 and 4: nobody lists senders"
    );
    let room = log.load(&StreamId::Room);
    assert!(
        record(&room, "ada", "eve").is_none(),
        "step 3 writes no record"
    );
    assert_eq!(record(&room, "ada", "dee").unwrap()["deleted"], true);
    assert_eq!(record(&room, "ada", "fay").unwrap()["deleted"], true);

    let lines = log.load(&StreamId::Room).len();
    upgrade(&log).unwrap();
    assert_eq!(settled(&log), once, "the second pass changes nothing");
    assert_eq!(log.load(&StreamId::Room).len(), lines);
}

/// The room this build opens on a 0.50 desk reads its grants as the
/// upgrade says: Ada hands Bob work unasked on the agent he runs on, and
/// her Always for Dee, revoked in the window, asks.
#[tokio::test]
async fn a_050_desk_opens_with_its_live_grants_in_force_where_each_receiver_stands() {
    let log = desk_050("upgrade-room");
    let room = room_on(log);
    let in_force_for = |to: &str| {
        in_force(
            &room.log.load(&StreamId::Room),
            "ada",
            to,
            &footing(&room.persona(to).unwrap()),
        )
    };
    assert!(in_force_for("bob"));
    assert!(in_force_for("cy"));
    assert!(!in_force_for("dee"));
    assert!(!in_force_for("eve"));
    assert!(!in_force_for("fay"), "a grant 0.50 cleared is not restored");
    let ada = room.persona("ada").unwrap();
    assert!(room.collaboration_granted(&ada, &room.persona("bob").unwrap()));
    assert!(!room.collaboration_granted(&ada, &room.persona("dee").unwrap()));
}

/// An Always this build writes keeps the shape 0.50.2 reads it by (kind,
/// id, from, to), and no teammate it writes lists a sender: 0.50.2 needs
/// both halves, so it reads no standing grant and asks, failing closed,
/// rather than letting work through on footings it cannot see.
#[test]
fn an_older_build_reads_this_builds_always_as_no_standing_grant() {
    let log = scratch("upgrade-older-reads");
    enrol(&log, &teammate("bob", "claude-acp", None));
    grant(&log, "ada", "bob", "claude-acp").unwrap();
    let room = log.load(&StreamId::Room);
    let line = record(&room, "ada", "bob").unwrap();
    assert_eq!(line["kind"], INFORMED);
    assert_eq!(line["id"], "collaboration:ada:bob");
    assert_eq!(
        (line["from"].as_str(), line["to"].as_str()),
        (Some("ada"), Some("bob"))
    );
    let bob = room
        .iter()
        .find(|event| event["kind"] == "persona" && event["id"] == "bob")
        .unwrap();
    assert!(
        bob["allowedSenders"].as_array().is_none_or(Vec::is_empty),
        "0.50.2's half of the grant is never written: {bob}"
    );
}

/// What an older build does with this build's record and comes back from:
/// 0.50.2's own Always rewrites the record without footings and lists the
/// sender again, and the next start here settles it as step 1 does.
#[test]
fn a_grant_an_older_build_wrote_over_this_builds_is_settled_at_the_next_start() {
    let log = scratch("upgrade-round-trip");
    let bob = teammate("bob", "claude-acp", None);
    enrol(&log, &bob);
    grant(&log, "ada", "bob", "codex-acp").unwrap();
    informed_050(&log, "ada", "bob");
    enrol_050(&log, &bob, &["ada"]);
    upgrade(&log).unwrap();
    let room = log.load(&StreamId::Room);
    assert!(in_force(&room, "ada", "bob", "claude-acp"));
    assert_eq!(settled(&log).1, [] as [String; 0]);
}
