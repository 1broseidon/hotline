//! The settings a Space keeps: real desks, real signatures, the real wire
//! handler. A desk hears another the way a link between members hands the
//! list over (`hears`); the rules that pick a value, over every order of
//! arrival, are `hotline_room::members`'s tests.
use super::space_members::{admit, ask, can, founded, hears, key, list, private, seated, served};
use super::*;
use crate::contract::SpaceSetting;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Map;

/// A desk as it is after a start: it has offered whatever it had to offer,
/// which a desk in no Space's list does not.
async fn booted(h: Harness) -> Harness {
    h.remote.publish_space_settings().unwrap();
    h
}

fn room(h: &Harness) -> Map<String, Value> {
    crate::room::settings(&h.desk.log)
}

fn space_name(h: &Harness) -> String {
    crate::spaces::stored(&h.desk.log).unwrap().unwrap().name
}

/// The room-setting keys the Space keeps, as a desk's room holds them.
fn held(h: &Harness) -> Vec<Option<Value>> {
    SpaceSetting::ALL
        .into_iter()
        .filter(|setting| *setting != SpaceSetting::Name)
        .map(|setting| crate::room::set_value(&h.desk.log, setting.key()))
        .collect()
}

/// A setting written straight to a desk's room, as builds before Spaces
/// kept them wrote it.
fn set_locally(h: &Harness, key: &str, value: Value) {
    h.desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({"kind": "setting", "id": key, "value": value}),
        )
        .unwrap();
}

/// B1, B2, B8, B9, A1: a change made through one desk's own handler, the
/// way the window writes through the desk it chose, reaches a desk that
/// was off by way of a third, and every reader of the room there reads it.
/// A desk's own settings stay its own, link previews among them, a rename
/// travels the same way, and a server signs a change of its own too.
#[tokio::test]
async fn a_change_through_any_desk_reaches_every_desk_and_every_reader() {
    let studio = booted(Harness::new().await).await;
    let mini = booted(Harness::new().await).await;
    let server = booted(served().await).await;
    founded(&studio);
    admit(&studio, &mini);
    admit(&studio, &server);
    hears(&mini, &studio);
    hears(&server, &studio);

    let (mut socket, hello) = seated(&mini, &private(&studio)).await.unwrap();
    assert!(can(&hello, "spaceSettings"), "{hello}");
    let patch = json!({
        "personName": "Sam",
        "accent": "iris",
        "chapterIdleHours": 4,
        "inboxKeepDays": 9,
        "quietTurnsPerHour": 7,
        "archiveAfterDays": 30,
        "linkPreviews": false,
        "defaultModelId": "the-minis-own",
    });
    let reply = ask(&mut socket, 1, "settings.update", json!({ "patch": patch })).await;
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(
        reply["result"]["accent"], "iris",
        "the answer is the room as before"
    );
    let refused = ask(
        &mut socket,
        2,
        "settings.update",
        json!({"patch": {"chapterIdleHours": 400}}),
    )
    .await;
    assert_eq!(refused["ok"], false, "{refused}");

    // The studio was off: it hears the server, which heard the mini.
    assert_eq!(room(&studio).get("accent"), None);
    hears(&server, &mini);
    hears(&studio, &server);
    for desk in [&studio, &mini, &server] {
        let settings = room(desk);
        assert_eq!(settings["personName"], "Sam");
        assert_eq!(settings["accent"], "iris");
        assert_eq!(settings["chapterIdleHours"], 4);
        assert_eq!(settings["inboxKeepDays"], 9);
        assert_eq!(settings["quietTurnsPerHour"], 7);
        assert_eq!(crate::room::archive_after_days(&desk.desk.log), Some(30));
    }
    // Link previews are each desk's own (A1): off on the mini alone.
    assert!(!crate::room::link_previews(&mini.desk.log));
    assert!(crate::room::link_previews(&studio.desk.log));
    assert!(crate::room::link_previews(&server.desk.log));
    assert_eq!(room(&mini)["defaultModelId"], "the-minis-own");
    assert_eq!(
        crate::room::set_value(&studio.desk.log, "defaultModelId"),
        None
    );

    let renamed = ask(&mut socket, 3, "spaces.rename", json!({"name": " Home "})).await;
    assert_eq!(renamed["result"]["name"], "Home", "{renamed}");
    hears(&studio, &mini);
    let status = ask(&mut socket, 4, "spaces.status", json!({})).await;
    assert_eq!(status["result"]["name"], "Home");
    assert_eq!(space_name(&studio), "Home");

    // A server signs a change of its own, and it travels as any other.
    assert!(
        server
            .remote
            .set_space_settings_here(&[(SpaceSetting::Accent, Some(json!("rose")))])
            .unwrap()
    );
    hears(&studio, &server);
    assert_eq!(room(&studio)["accent"], "rose");
}

/// B6, B7: two desks that change one setting apart end with one of the two
/// values on every desk, and two that change different settings apart
/// keep both. Clearing a setting travels like any change.
#[tokio::test]
async fn changes_made_apart_settle_on_one_value_and_a_clear_travels() {
    let studio = booted(Harness::new().await).await;
    let mini = booted(Harness::new().await).await;
    let den = booted(Harness::new().await).await;
    founded(&studio);
    admit(&studio, &mini);
    admit(&studio, &den);
    hears(&mini, &studio);
    let set = |h: &Harness, setting, value: Value| {
        assert!(
            h.remote
                .set_space_settings_here(&[(setting, Some(value))])
                .unwrap()
        );
    };
    set(&studio, SpaceSetting::PersonName, json!("Sam"));
    set(&mini, SpaceSetting::PersonName, json!("Samantha"));
    set(&studio, SpaceSetting::Accent, json!("sky"));
    set(&mini, SpaceSetting::InboxKeepDays, json!(14));
    assert_eq!(
        list(&studio).next_seq(SpaceSetting::PersonName.key()),
        list(&mini).next_seq(SpaceSetting::PersonName.key()),
        "the two changes are at one counter"
    );
    for (desk, from) in [
        (&den, &mini),
        (&den, &studio),
        (&studio, &den),
        (&mini, &den),
    ] {
        hears(desk, from);
    }
    let name = room(&den)["personName"].clone();
    assert!(name == "Sam" || name == "Samantha", "{name}");
    for desk in [&studio, &mini, &den] {
        assert_eq!(room(desk)["personName"], name, "never a default");
        assert_eq!(room(desk)["accent"], "sky");
        assert_eq!(room(desk)["inboxKeepDays"], 14);
    }

    set(&studio, SpaceSetting::ArchiveAfterDays, json!(60));
    hears(&mini, &studio);
    assert_eq!(crate::room::archive_after_days(&mini.desk.log), Some(60));
    assert!(
        mini.remote
            .set_space_settings_here(&[(SpaceSetting::ArchiveAfterDays, None)])
            .unwrap()
    );
    hears(&studio, &mini);
    assert_eq!(crate::room::archive_after_days(&studio.desk.log), None);
    assert_eq!(held(&studio), held(&mini));
}

/// B3, B4, B5: a desk that joins takes the Space's values and drops its own
/// for the keys the Space keeps, as the join path runs it; a desk removed
/// keeps the values it last had as its own; a desk in no Space's list
/// changes only its own room.
#[tokio::test]
async fn a_desk_that_joins_takes_the_spaces_values_and_one_that_leaves_keeps_them() {
    let studio = booted(Harness::new().await).await;
    let laptop = booted(Harness::new().await).await;
    founded(&studio);
    assert!(
        studio
            .remote
            .set_space_settings_here(&[
                (SpaceSetting::Accent, Some(json!("orchid"))),
                (SpaceSetting::PersonName, Some(json!("Sam"))),
            ])
            .unwrap()
    );
    set_locally(&laptop, "accent", json!("rose"));
    set_locally(&laptop, "archiveAfterDays", json!(5));
    set_locally(&laptop, "defaultBackendId", json!("codex"));
    assert!(
        !laptop
            .remote
            .set_space_settings_here(&[(SpaceSetting::Accent, Some(json!("mint")))])
            .unwrap(),
        "a desk in no Space's list keeps its settings its own"
    );

    let space = crate::spaces::stored(&studio.desk.log).unwrap().unwrap();
    crate::spaces::join(&laptop.desk.log, &space).unwrap();
    studio
        .remote
        .admit_member(laptop.remote.member_subject().unwrap())
        .unwrap();
    let change = laptop
        .remote
        .join_members(list(&studio).root(), list(&studio).records())
        .unwrap();
    laptop.remote.members_changed(&change);
    assert_eq!(room(&laptop)["accent"], "orchid");
    assert_eq!(room(&laptop)["personName"], "Sam");
    assert_eq!(crate::room::archive_after_days(&laptop.desk.log), None);
    assert_eq!(
        room(&laptop)["defaultBackendId"],
        "codex",
        "a desk setting stays"
    );

    studio.remote.remove_member(&key(&laptop), false).unwrap();
    hears(&laptop, &studio);
    tokio::time::timeout(ANSWER, async {
        while crate::spaces::stored(&laptop.desk.log).unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the removed desk leaves");
    assert!(
        studio
            .remote
            .set_space_settings_here(&[(SpaceSetting::Accent, Some(json!("teal")))])
            .unwrap()
    );
    assert_eq!(
        room(&laptop)["accent"],
        "orchid",
        "it keeps what it last had"
    );
    assert_eq!(room(&laptop)["personName"], "Sam");
}

/// M1-M3: the first time desks run with Spaces keeping these settings,
/// each offers the values it set for the settings its Space holds nothing
/// for, and its Space's name; desks that did so apart settle on one value
/// for each; it is done once per desk.
#[tokio::test]
async fn desks_offer_their_own_values_once_and_settle_on_one_each() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    set_locally(&studio, "personName", json!("Sam"));
    set_locally(&studio, "accent", json!("teal"));
    set_locally(&mini, "personName", json!("Al"));
    set_locally(&mini, "inboxKeepDays", json!(12));
    set_locally(&mini, "archiveAfterDays", json!(40));
    crate::spaces::rename(&mini.desk.log, "Den").unwrap();
    // Until a desk has offered its own, hearing the Space drops none of them.
    hears(&mini, &studio);
    assert_eq!(room(&mini)["personName"], "Al");
    studio.remote.publish_space_settings().unwrap();
    mini.remote.publish_space_settings().unwrap();
    hears(&studio, &mini);
    hears(&mini, &studio);
    for desk in [&studio, &mini] {
        assert_eq!(room(desk)["accent"], "teal");
        assert_eq!(room(desk)["inboxKeepDays"], 12);
        assert_eq!(crate::room::archive_after_days(&desk.desk.log), Some(40));
    }
    assert_eq!(room(&studio)["personName"], room(&mini)["personName"]);
    assert_eq!(space_name(&studio), space_name(&mini));
    assert!(["Personal", "Den"].contains(&space_name(&studio).as_str()));
    assert_eq!(studio.remote.space_settings(), mini.remote.space_settings());

    let before = list(&studio).records().len();
    set_locally(&studio, "quietTurnsPerHour", json!(3));
    studio.remote.publish_space_settings().unwrap();
    assert_eq!(list(&studio).records().len(), before, "once per desk");
    assert_eq!(
        crate::room::set_value(&studio.desk.log, "quietTurnsPerHour"),
        None,
        "and its room follows the Space at every start"
    );
    assert!(studio.desk.log.migrated("space-settings-published"));
}

/// An older phone app takes only desktops' records, and refuses the whole
/// list for one a server signed: a phone would then never learn of a desk
/// added later. The settings are left out of what it is served, on every
/// desk that holds them, and the records its check needs are not.
#[tokio::test]
async fn the_list_a_phone_is_served_holds_no_setting_a_server_signed() {
    let studio = booted(Harness::new().await).await;
    let server = served().await;
    founded(&studio);
    admit(&studio, &server);
    studio.remote.space_set_comms(false).unwrap();
    hears(&server, &studio);
    set_locally(&server, "accent", json!("rose"));
    server.remote.publish_space_settings().unwrap();
    hears(&studio, &server);
    for desk in [&studio, &server] {
        assert!(
            list(desk).settings.contains_key(&SpaceSetting::Accent),
            "the desk holds what the server signed"
        );
        let answer = desk.remote.space_members_served().unwrap();
        let kept: Vec<_> = answer
            .records
            .iter()
            .map(|record| (record.record_type, record.subject.id.as_str()))
            .filter(|(kind, _)| *kind == crate::contract::SpaceMemberType::Setting)
            .map(|(_, id)| id)
            .collect();
        assert_eq!(kept, [crate::members::COMMS]);
        assert_eq!(answer.members.desks.len(), 2);
        let admitted = answer
            .records
            .iter()
            .filter(|record| record.record_type == crate::contract::SpaceMemberType::Desk);
        assert_eq!(admitted.count(), 2);
    }
}

/// A1: a server changes only the name, the person's name, the accent and
/// when a new chapter starts; for the other three, set or cleared, alone or
/// with others, it is told to change them on a desktop and signs nothing.
/// What it may change persists and spreads with no desktop to hear it, and
/// it offers only those four the first time it runs.
#[tokio::test]
async fn a_server_signs_only_its_four_settings_and_spreads_them_with_no_desktop() {
    let studio = booted(Harness::new().await).await;
    let mini = Harness::new().await;
    let server = served().await;
    founded(&studio);
    admit(&studio, &mini);
    admit(&studio, &server);
    hears(&server, &studio);
    set_locally(&server, "accent", json!("rose"));
    set_locally(&server, "inboxKeepDays", json!(1));
    set_locally(&server, "quietTurnsPerHour", json!(1000));
    server.remote.publish_space_settings().unwrap();
    let offered = server.remote.space_settings().unwrap();
    assert_eq!(
        offered.get(&SpaceSetting::Accent),
        Some(&Some(json!("rose")))
    );
    assert!(!offered.contains_key(&SpaceSetting::InboxKeepDays));
    assert!(!offered.contains_key(&SpaceSetting::QuietTurnsPerHour));

    let before = list(&server).records().len();
    for change in [
        vec![(SpaceSetting::InboxKeepDays, Some(json!(1)))],
        vec![(SpaceSetting::ArchiveAfterDays, Some(json!(1)))],
        vec![(SpaceSetting::QuietTurnsPerHour, Some(json!(1000)))],
        vec![(SpaceSetting::InboxKeepDays, None)],
        vec![
            (SpaceSetting::PersonName, Some(json!("Sam"))),
            (SpaceSetting::ArchiveAfterDays, None),
        ],
    ] {
        assert_eq!(
            server.remote.set_space_settings_here(&change).unwrap_err(),
            "Change this on a desktop.",
            "{change:?}"
        );
    }
    assert_eq!(list(&server).records().len(), before, "nothing was signed");

    // Through its own handler, as a phone owner's window writes to it.
    let (mut socket, _) = seated(&server, &private(&studio)).await.unwrap();
    let refused = ask(
        &mut socket,
        1,
        "settings.update",
        json!({"patch": {"inboxKeepDays": 1}}),
    )
    .await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "Change this on a desktop.", "{refused}");
    // A rule, for the window to show as it stands, not to match by its words.
    assert_eq!(refused["code"], "rule", "{refused}");
    let renamed = ask(&mut socket, 2, "spaces.rename", json!({"name": "Rack"})).await;
    assert_eq!(renamed["ok"], true, "{renamed}");
    let changed = ask(
        &mut socket,
        3,
        "settings.update",
        json!({"patch": {"personName": "Sam", "accent": "teal", "chapterIdleHours": 2}}),
    )
    .await;
    assert_eq!(changed["ok"], true, "{changed}");

    // No desktop is on: the mini, off until now, hears only the server.
    let held_by_server = list(&server).records();
    hears(&mini, &server);
    mini.remote.publish_space_settings().unwrap();
    assert_eq!(room(&mini)["personName"], "Sam");
    assert_eq!(room(&mini)["accent"], "teal");
    assert_eq!(room(&mini)["chapterIdleHours"], 2);
    assert_eq!(space_name(&mini), "Rack");
    // And the server kept it: what it holds now is what it held before the
    // mini heard it, read again from its room.
    assert_eq!(
        crate::members::members(&server.desk.log, &crate::remote::members::verify)
            .unwrap()
            .unwrap()
            .records(),
        held_by_server
    );
}

/// A1 on receipt: a record a server signed for a desktop's setting is no
/// record. A desk handed one refuses it, does not store it and does not let
/// it win, however high it counts.
#[tokio::test]
async fn a_servers_record_of_a_desktops_setting_is_refused_where_it_arrives() {
    let studio = booted(Harness::new().await).await;
    let server = served().await;
    founded(&studio);
    admit(&studio, &server);
    hears(&server, &studio);
    assert!(
        studio
            .remote
            .set_space_settings_here(&[(SpaceSetting::QuietTurnsPerHour, Some(json!(20)))])
            .unwrap()
    );
    // Signed straight, past the server's own refusal.
    let members = list(&server);
    let space = crate::spaces::stored(&server.desk.log).unwrap().unwrap();
    let forged = server
        .remote
        .sign_member_in(
            &space.id,
            &members,
            crate::contract::SpaceMemberType::Setting,
            crate::contract::SpaceMemberSubject {
                id: SpaceSetting::QuietTurnsPerHour.key().into(),
                key: String::new(),
                sign_key: None,
                name: None,
                reach: None,
                kind: None,
            },
            serde_json::from_value(json!({"value": 1000})).unwrap(),
            false,
        )
        .unwrap();
    let change = studio.remote.merge_members(vec![forged]).unwrap();
    assert!(!change.stored);
    assert_eq!(change.dropped, 1);
    assert_eq!(room(&studio)["quietTurnsPerHour"], 20);
    assert_eq!(
        studio.remote.space_settings().unwrap()[&SpaceSetting::QuietTurnsPerHour],
        Some(json!(20))
    );
}

/// A member's counter may run minutes ahead of the clock. Until the clock
/// passes it no desk can sign a change that outranks it, and the person is
/// told to wait, not that their desk has no say in its Space.
#[tokio::test]
async fn a_change_behind_a_leapt_counter_says_to_wait_and_signs_nothing() {
    let studio = booted(Harness::new().await).await;
    let mini = Harness::new().await;
    let space = founded(&studio);
    admit(&studio, &mini);
    hears(&mini, &studio);
    // Signed straight, a minute ahead, past the desk's own count.
    let mut leapt = mini
        .remote
        .sign_member_in(
            &space.id,
            &list(&mini),
            crate::contract::SpaceMemberType::Setting,
            crate::contract::SpaceMemberSubject {
                id: SpaceSetting::Accent.key().into(),
                key: String::new(),
                sign_key: None,
                name: None,
                reach: None,
                kind: None,
            },
            serde_json::from_value(json!({"value": "rose"})).unwrap(),
            false,
        )
        .unwrap();
    leapt.ts += 60_000;
    leapt.seq = u64::try_from(leapt.ts).unwrap();
    let leapt = mini.remote.signed(leapt).unwrap();
    assert!(studio.remote.merge_members(vec![leapt]).unwrap().stored);
    let refused = studio
        .remote
        .set_space_settings_here(&[(SpaceSetting::Accent, Some(json!("teal")))])
        .unwrap_err();
    assert_eq!(refused, crate::remote::space_settings::AHEAD);
    assert_eq!(
        studio.remote.space_settings().unwrap()[&SpaceSetting::Accent],
        Some(json!("rose"))
    );
    // Every other setting is changed as ever.
    assert!(
        studio
            .remote
            .set_space_settings_here(&[(SpaceSetting::PersonName, Some(json!("Sam")))])
            .unwrap()
    );
}

/// A4: a desk signs about one change a second, ten at once, and the same
/// value again signs nothing and costs nothing.
#[tokio::test]
async fn changes_are_limited_to_a_burst_and_repeats_sign_nothing() {
    let studio = booted(Harness::new().await).await;
    founded(&studio);
    let set = |hours: i64| {
        studio
            .remote
            .set_space_settings_here(&[(SpaceSetting::ChapterIdleHours, Some(json!(hours)))])
    };
    for _ in 0..50 {
        assert!(
            set(3).unwrap(),
            "a repeat signs nothing and is never refused"
        );
    }
    let mut refused = None;
    for hours in 4..30 {
        if let Err(error) = set(hours) {
            refused = Some((hours, error));
            break;
        }
    }
    let (at, error) = refused.expect("a burst ends");
    assert_eq!(error, "Wait a moment, then try again.");
    assert!(
        (13..=15).contains(&at),
        "about ten in a burst: refused at {at}"
    );
    assert!(
        list(&studio).records().len() <= 1 + 11,
        "the root and one change of this desk's kept"
    );
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    assert!(set(40).unwrap());
}

/// Raises a name card for a teammate of `h`'s, as `set_person_name` does,
/// and gives back its teammate, its card and the authority it was asked
/// under, which lives as long as the test holds it.
async fn name_card(
    h: &Harness,
    name: &str,
) -> (String, String, hotline_tools::capability::CapabilityEpoch) {
    use crate::mcp::server::TeammateTools;
    let create: crate::contract::Command = serde_json::from_value(json!({
        "cmd": "persona.create",
        "params": {"draft": {"name": "Mack", "goal": "Keep the build green",
            "cwd": h.desk.log.root().to_str().unwrap()}},
    }))
    .unwrap();
    let handle: Arc<dyn crate::wire::RoomHandle> = h.desk.clone();
    let persona = crate::wire::commands::run(create, &h.desk.log, &handle, &h.desk.parts())
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let epoch = hotline_tools::capability::CapabilityEpoch::default();
    let tools =
        TeammateTools::new(&h.desk.test_room(), persona.clone()).with_capability(epoch.lease());
    tools
        .call("set_person_name", &json!({ "name": name }))
        .await
        .unwrap();
    let card = h
        .desk
        .log
        .load(&crate::log::StreamId::Tape(persona.clone()))
        .into_iter()
        .rev()
        .find(|event| event["kind"] == "human_action" && event["status"] == "pending")
        .unwrap()["actionId"]
        .as_str()
        .unwrap()
        .to_string();
    (persona, card, epoch)
}

/// A2, and the name card: a phone the Space admitted changes the Space's
/// settings through a desk of it, with `settings.update`, `spaces.rename`
/// and a yes to the name card; its hello says so. A phone paired with that
/// desk alone, a grant from before kinds and a companion change nothing of
/// the Space by any of the three, and the card waits on. Once the Space no
/// longer holds the phone, its open seat is refused too.
#[tokio::test]
async fn only_a_phone_the_space_holds_changes_it_and_the_name_card_is_checked_the_same() {
    use crate::contract::PairKind;
    let studio = booted(Harness::new().await).await;
    let mini = booted(Harness::new().await).await;
    let space = founded(&studio);
    admit(&studio, &mini);
    hears(&mini, &studio);
    let qr = studio
        .remote
        .space_phone(space.id.clone(), "local", vec![])
        .unwrap();
    let (owned, owned_public) = sealed::keypair().unwrap();
    sealed_network::claim(&studio, &qr, &owned).await.unwrap();
    assert_eq!(list(&studio).devices.len(), 1, "the Space holds the phone");
    let alone = studio
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Phone))
        .unwrap();
    let (standalone, _) = sealed::keypair().unwrap();
    sealed_network::claim(&studio, &alone, &standalone)
        .await
        .unwrap();
    let legacy = studio.pair().await;
    let companion = studio.pair_companion().await;

    let (mut phone, hello) = seated(&studio, &owned).await.unwrap();
    assert!(can(&hello, "spaceSettings"), "{hello}");
    let mut others = Vec::new();
    for (name, key) in [
        ("standalone", standalone),
        ("legacy", legacy.private),
        ("companion", companion.private),
    ] {
        let (socket, hello) = seated(&studio, &key).await.unwrap();
        assert!(!can(&hello, "spaceSettings"), "{name}: {hello}");
        others.push((name, socket));
    }

    let (persona, card, _asked) = name_card(&studio, "George").await;
    for (name, socket) in &mut others {
        for (id, cmd, params) in [
            (
                1,
                "settings.update",
                json!({"patch": {"personName": "Mallory"}}),
            ),
            (2, "spaces.rename", json!({"name": "Mallory"})),
            (
                3,
                "human.answer",
                json!({"personaId": persona, "actionId": card, "status": "done"}),
            ),
        ] {
            let reply = ask(socket, id, cmd, params).await;
            assert_eq!(reply["ok"], false, "{name} {cmd}: {reply}");
            // A phone renames nothing at all ("Do this at a desk."), and a
            // companion changes no setting; past those, the Space's own check.
            if cmd == "human.answer" || (cmd == "settings.update" && *name != "companion") {
                assert!(
                    reply["error"].as_str().is_some_and(
                        |error| error.contains("desktop of the Space or from your own phone")
                    ),
                    "{name} {cmd}: {reply}"
                );
            }
            if cmd == "settings.update" && *name != "companion" {
                assert_eq!(reply["code"], "rule", "{name} {cmd}: {reply}");
            }
        }
    }
    // A setting of the desk's own is still a legacy grant's to change.
    let (_, legacy_socket) = &mut others[1];
    let own = ask(
        legacy_socket,
        4,
        "settings.update",
        json!({"patch": {"defaultModelId": "the-studios-own"}}),
    )
    .await;
    assert_eq!(own["ok"], true, "{own}");
    assert_eq!(room(&studio).get("personName"), None);
    assert_ne!(space_name(&studio), "Mallory");

    let reply = ask(
        &mut phone,
        1,
        "human.answer",
        json!({"personaId": persona, "actionId": card, "status": "done"}),
    )
    .await;
    assert_eq!(
        reply["ok"], true,
        "the card waited for this answer: {reply}"
    );
    // A desktop of the Space renames it, from another desk of it.
    let (mut desktop, _) = seated(&mini, &private(&studio)).await.unwrap();
    let reply = ask(&mut desktop, 1, "spaces.rename", json!({"name": "Home"})).await;
    assert_eq!(reply["ok"], true, "{reply}");
    hears(&studio, &mini);
    let reply = ask(
        &mut phone,
        3,
        "settings.update",
        json!({"patch": {"accent": "teal"}}),
    )
    .await;
    assert_eq!(reply["ok"], true, "{reply}");
    hears(&mini, &studio);
    assert_eq!(room(&mini)["personName"], "George");
    assert_eq!(room(&mini)["accent"], "teal");
    assert_eq!(space_name(&mini), "Home");

    // The Space lets the phone go: the seat it still has open is refused.
    let phone_key = URL_SAFE_NO_PAD.encode(owned_public);
    studio.remote.remove_member(&phone_key, true).unwrap();
    let reply = ask(
        &mut phone,
        4,
        "settings.update",
        json!({"patch": {"accent": "rose"}}),
    )
    .await;
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(room(&studio)["accent"], "teal");
}

/// Shield round 3, item 5: the Space lets a phone go after its change has
/// passed the first check and before it is committed. The commit checks the
/// phone against the very list it writes to, so nothing is signed for it.
#[tokio::test]
async fn a_phone_let_go_between_the_check_and_the_commit_changes_nothing() {
    let studio = booted(Harness::new().await).await;
    let space = founded(&studio);
    let qr = studio
        .remote
        .space_phone(space.id.clone(), "local", vec![])
        .unwrap();
    let (private, public) = sealed::keypair().unwrap();
    sealed_network::claim(&studio, &qr, &private).await.unwrap();
    let (mut phone, _) = seated(&studio, &private).await.unwrap();
    let change = |accent: &str| json!({"patch": {"accent": accent}});
    let reply = ask(&mut phone, 1, "settings.update", change("teal")).await;
    assert_eq!(reply["ok"], true, "{reply}");

    let (remote, key) = (studio.remote.clone(), URL_SAFE_NO_PAD.encode(public));
    crate::remote::space_settings::BEFORE_COMMIT.set(Some(Box::new(move || {
        remote.remove_member(&key, true).unwrap();
    })));
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        ask(&mut phone, 2, "settings.update", change("rose")),
    )
    .await;
    assert!(
        crate::remote::space_settings::BEFORE_COMMIT
            .take()
            .is_none(),
        "the removal landed inside the change"
    );
    assert_eq!(list(&studio).devices, []);
    assert_eq!(
        studio.remote.space_settings().unwrap()[&SpaceSetting::Accent],
        Some(json!("teal"))
    );
    assert_eq!(room(&studio)["accent"], "teal");
}

/// A2 on a call: a yes said on a call is the yes of the seat that started
/// it, so a call from a seat the Space does not hold cannot save a name for
/// the Space, and the card waits on.
#[tokio::test]
async fn a_yes_on_a_call_from_a_seat_the_space_does_not_hold_saves_no_name() {
    use crate::remote::space_settings::{Writer, as_writer_now};
    let studio = booted(Harness::new().await).await;
    founded(&studio);
    let (persona, card, _asked) = name_card(&studio, "George").await;
    let room_ = studio.desk.test_room();
    let refused = as_writer_now(Writer::Seat(None), || {
        room_.answer_human(&persona, &card, crate::contract::HumanAnswer::Done, None)
    });
    assert_eq!(
        refused.unwrap_err(),
        "Answer this from a desktop of the Space or from your own phone."
    );
    assert_eq!(room(&studio).get("personName"), None);
    // Nor does a yes that does not say whose it is.
    room_
        .answer_human(&persona, &card, crate::contract::HumanAnswer::Done, None)
        .unwrap_err();
    // Which seat a call's yes is: `wire/tests/owner_handler.rs`.
    // The desk's own yes saves it for the Space.
    as_writer_now(Writer::Here, || {
        room_.answer_human(&persona, &card, crate::contract::HumanAnswer::Done, None)
    })
    .unwrap();
    assert_eq!(room(&studio)["personName"], "George");
    assert_eq!(
        studio.remote.space_settings().unwrap()[&SpaceSetting::PersonName],
        Some(json!("George"))
    );
}

/// A3: a desk restores, offline, its own backup from an earlier epoch of
/// its Space, and one from before its Space had a snapshot. Its snapshot,
/// its member list and the counters of the Space's settings stay as they
/// are now; nothing is dropped and nothing is offered again; and the room
/// copy of the Space's settings is the Space's current value before the
/// desk opens, not an older one from the file.
// The restore here is made with the desk still open, as these tests need it
// for what follows, and Windows will not swap a room whose files are open:
// the restore is refused there before anything this test is about happens.
// The desk itself makes a restore as it starts, with nothing open.
#[tokio::test]
#[cfg_attr(windows, ignore = "Windows will not swap a room whose files are open")]
async fn an_offline_restore_rolls_back_no_snapshot_counter_or_record_and_offers_nothing_again() {
    let studio = booted(Harness::new().await).await;
    let mini = booted(Harness::new().await).await;
    let out = tempfile::tempdir().unwrap();
    // No snapshot, nor any list: a backup from before the Space.
    set_locally(&studio, "personName", json!("Before"));
    let before_any = out.path().join("before-any.hotlinebackup");
    crate::backup::create(&studio.desk.log, &before_any).unwrap();
    founded(&studio);
    admit(&studio, &mini);
    hears(&mini, &studio);
    let set = |value: &str| {
        assert!(
            studio
                .remote
                .set_space_settings_here(&[(SpaceSetting::PersonName, Some(json!(value)))])
                .unwrap()
        );
    };
    set("Sam");
    let first = studio.remote.ensure_snapshot().unwrap().unwrap();
    // Epoch N-1, then N.
    set("Al");
    let earlier = out.path().join("earlier.hotlinebackup");
    crate::backup::create(&studio.desk.log, &earlier).unwrap();
    let now = studio
        .remote
        .update_snapshot(|_, _| Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(now.epoch, first.epoch + 1);
    set("George");
    let records = list(&studio).records();
    let counter = list(&studio).next_seq(SpaceSetting::PersonName.key());

    for archive in [&earlier, &before_any] {
        let root = studio.desk.log.root().to_path_buf();
        crate::backup::stage(&studio.desk.log, archive, None).unwrap();
        let held = crate::room_lock::RoomLock::take(&root).unwrap();
        crate::backup::apply(&root, &held).unwrap().unwrap();
        drop(held);
        // As the desk opens after the restore: a fresh room, read before
        // anything else is.
        let log = crate::log::Log::open(&root);
        let restored = crate::room::set_value(&log, "personName");
        assert_ne!(restored, Some(json!("George")), "the file's copy came back");
        // The desk opening on it reads the Space's value before its room
        // opens and its sweeps start.
        let store: Arc<dyn SecretStore> = studio.store.clone();
        let opening = crate::desk::Desk::open_with_store(&root, store).unwrap();
        assert_eq!(
            crate::room::set_value(&opening.log, "personName"),
            Some(json!("George")),
            "{archive:?}"
        );
        drop(opening);
        crate::remote::space_settings::rebuild_room_copy(&log).unwrap();
        assert_eq!(
            crate::room::set_value(&log, "personName"),
            Some(json!("George"))
        );
        let opened = crate::log::Log::open(&root);
        let kept = crate::members::members(&opened, &crate::remote::members::verify)
            .unwrap()
            .unwrap();
        assert_eq!(kept.records(), records, "no record rolled back or dropped");
        assert_eq!(kept.next_seq(SpaceSetting::PersonName.key()), counter);
        let snapshot =
            crate::members::load_snapshot(&opened, &crate::remote::members::verify).unwrap();
        assert_eq!(snapshot.map(|snapshot| snapshot.epoch), Some(now.epoch));
        assert!(
            opened.migrated("space-settings-published"),
            "the first offer is not made again"
        );
    }
}

/// A closed item in `persona`'s inbox, closed `days` ago, as this build
/// keeps it; its id is `id`.
fn closed_item(log: &crate::log::Log, persona: &str, id: &str, days: i64) {
    let at = crate::session::now_ms() - days * 24 * 3_600_000;
    let line = json!({
        "kind": "inbox_item", "id": id, "ts": at, "from": "ada",
        "fromThread": {"kind": "dm", "key": "ada"}, "to": persona,
        "title": id, "body": "", "wants": "answer", "state": "closed",
        "outcome": "noted", "receipts": [{"state": "closed", "at": at}],
        "senderTold": 0,
    });
    log.append(&crate::log::StreamId::Inbox(persona.into()), &line)
        .unwrap();
}

/// The ids of the items in `persona`'s inbox file, in order.
fn inbox_ids(root: &std::path::Path, persona: &str) -> Vec<String> {
    std::fs::read_to_string(root.join(format!("inbox/{persona}.jsonl")))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|line| line["id"].as_str().map(str::to_string))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Shield round 3, item 1: a desk restored from a backup whose room copy
/// keeps closed items a week, while its Space keeps them a year, whose
/// rebuild of that copy fails as it opens, removes nothing by the week:
/// the item the Space keeps stays while the copy is not the Space's, and
/// once a later try rebuilds it, only what the Space's year lets go goes.
// The restore here is made with the desk still open, as these tests need it
// for what follows, and Windows will not swap a room whose files are open:
// the restore is refused there before anything this test is about happens.
// The desk itself makes a restore as it starts, with nothing open.
#[tokio::test]
#[cfg_attr(windows, ignore = "Windows will not swap a room whose files are open")]
async fn a_restore_whose_rebuild_fails_removes_nothing_until_the_copy_is_the_spaces() {
    use crate::remote::space_settings::{copy_ready, fail_follows};
    let studio = booted(Harness::new().await).await;
    founded(&studio);
    let bob = crate::session::tests::persona("bob");
    crate::session::tests::enrol(&studio.desk.log, &bob);
    let keep = |days: i64| {
        assert!(
            studio
                .remote
                .set_space_settings_here(&[(SpaceSetting::InboxKeepDays, Some(json!(days)))])
                .unwrap()
        );
    };
    keep(7);
    let out = tempfile::tempdir().unwrap();
    let stale = out.path().join("stale.hotlinebackup");
    crate::backup::create(&studio.desk.log, &stale).unwrap();
    keep(365);

    let root = studio.desk.log.root().to_path_buf();
    crate::backup::stage(&studio.desk.log, &stale, None).unwrap();
    let held = crate::room_lock::RoomLock::take(&root).unwrap();
    crate::backup::apply(&root, &held).unwrap().unwrap();
    drop(held);
    let log = crate::log::Log::open(&root);
    assert_eq!(
        crate::room::set_value(&log, "inboxKeepDays"),
        Some(json!(7)),
        "the file's shorter period came back"
    );
    // Closed a month ago: the Space keeps it, the file's week would not.
    closed_item(&log, "bob", "kept-by-the-space", 30);
    // Closed over a year ago: past both.
    closed_item(&log, "bob", "past-both", 400);

    fail_follows(&root, true);
    let store: Arc<dyn SecretStore> = studio.store.clone();
    let opening = crate::desk::Desk::open_with_store(&root, store).unwrap();
    assert_eq!(
        crate::room::set_value(&opening.log, "inboxKeepDays"),
        Some(json!(7)),
        "the rebuild failed, so the room still holds the file's copy"
    );
    assert!(!copy_ready(&opening.log));
    let room_ = opening.test_room();
    room_.tidy_inbox_now(crate::session::now_ms());
    room_.sweep_archive(crate::session::now_ms()).await;
    assert_eq!(
        inbox_ids(&root, "bob"),
        ["kept-by-the-space", "past-both"],
        "nothing is removed before the copy is the Space's"
    );

    // The failure passes: the next tidy rebuilds the copy first.
    fail_follows(&root, false);
    room_.tidy_inbox_now(crate::session::now_ms());
    assert!(copy_ready(&opening.log));
    assert_eq!(
        crate::room::set_value(&opening.log, "inboxKeepDays"),
        Some(json!(365))
    );
    assert_eq!(inbox_ids(&root, "bob"), ["kept-by-the-space"]);
}

/// Shield round 3, item 2: a change is in the list before the room follows
/// it. A tidy that runs between the two goes by the list, so an item the
/// Space has just said to keep for longer is not removed by the older period.
#[tokio::test]
async fn a_tidy_between_a_change_and_its_follow_goes_by_the_change() {
    let studio = booted(Harness::new().await).await;
    let mini = booted(Harness::new().await).await;
    founded(&studio);
    admit(&studio, &mini);
    let keep = |days: i64| {
        studio
            .remote
            .set_space_settings_here(&[(SpaceSetting::InboxKeepDays, Some(json!(days)))])
            .unwrap();
    };
    keep(7);
    hears(&mini, &studio);
    assert_eq!(room(&mini)["inboxKeepDays"], 7);
    let bob = crate::session::tests::persona("bob");
    crate::session::tests::enrol(&mini.desk.log, &bob);
    closed_item(&mini.desk.log, "bob", "kept-by-the-space", 30);
    closed_item(&mini.desk.log, "bob", "past-both", 400);

    keep(365);
    mini.remote.merge_members(list(&studio).records()).unwrap();
    assert_eq!(
        room(&mini)["inboxKeepDays"],
        7,
        "the list has the change and the room has not followed"
    );
    mini.desk
        .test_room()
        .tidy_inbox_now(crate::session::now_ms());
    assert_eq!(
        inbox_ids(mini.desk.log.root(), "bob"),
        ["kept-by-the-space"]
    );
}

/// Shield round 3, item 2: followers that overlap, each after its own
/// change lands, leave the room holding the list's newest value, with no
/// further sync: each reads the list under the lock it writes under, so
/// none writes an older list over a newer one.
#[tokio::test]
async fn overlapping_followers_leave_the_room_at_the_lists_newest_value() {
    let studio = booted(Harness::new().await).await;
    let mini = booted(Harness::new().await).await;
    founded(&studio);
    admit(&studio, &mini);
    hears(&mini, &studio);
    // Studio's changes one by one, each the newest accent record then.
    let mut changes = Vec::new();
    for accent in [
        "teal", "rose", "iris", "teal", "rose", "iris", "teal", "rose",
    ] {
        assert!(
            studio
                .remote
                .set_space_settings_here(&[(SpaceSetting::Accent, Some(json!(accent)))])
                .unwrap()
        );
        let newest = list(&studio)
            .records()
            .into_iter()
            .filter(|record| record.subject.id == SpaceSetting::Accent.key())
            .max_by_key(|record| record.seq)
            .unwrap();
        changes.push(newest);
    }
    let start = std::sync::Barrier::new(changes.len());
    std::thread::scope(|scope| {
        for change in &changes {
            let (start, mini) = (&start, &mini);
            scope.spawn(move || {
                start.wait();
                mini.remote.merge_members(vec![change.clone()]).unwrap();
                mini.remote.follow_space_settings().unwrap();
            });
        }
    });
    let winner = list(&mini).settings[&SpaceSetting::Accent].clone();
    assert_eq!(winner, Some(json!("rose")));
    assert_eq!(
        room(&mini)["accent"],
        json!("rose"),
        "no sync after the race"
    );
}

/// Shield round 3, item 3, on real desks: a desk removed as compromised
/// whose record of the Space's name was the only one leaves the Space with
/// no name; the desk that removes it signs the name it shows, so every desk
/// shows one name rather than whatever each had.
#[tokio::test]
async fn a_compromised_desks_name_is_signed_again_by_the_desk_that_removes_it() {
    let studio = booted(Harness::new().await).await;
    let mini = booted(Harness::new().await).await;
    let space = founded(&studio);
    admit(&studio, &mini);
    hears(&mini, &studio);
    // Only mini's record names the Space: studio offered none of its own.
    let named = list(&studio).settings.contains_key(&SpaceSetting::Name);
    assert!(
        mini.remote
            .set_space_settings_here(&[(SpaceSetting::Name, Some(json!("Ours")))])
            .unwrap()
    );
    hears(&studio, &mini);
    assert_eq!(space_name(&studio), "Ours");
    let mini_key = key(&mini);
    studio.remote.remove_member(&mini_key, true).unwrap();
    let held = list(&studio).settings[&SpaceSetting::Name].clone();
    assert_eq!(
        held,
        Some(json!("Ours")),
        "the remover signs the name it shows (studio offered one of its own: {named})"
    );
    assert_eq!(space_name(&studio), "Ours");
    let _ = space;
}

/// Each sentence a change to the Space's settings is refused by goes out
/// with `code: "rule"`, and an ordinary failure does not: the window shows
/// a rule's sentence by its code, never by matching its words.
#[test]
fn each_rule_a_space_setting_is_refused_by_is_a_rule() {
    use crate::remote::space_settings::{
        AHEAD, NOT_THIS_SPACE, SETTINGS_AT_A_DESKTOP, SPACE_OWNER_ONLY, TOO_FAST, is_rule,
    };
    for rule in [
        AHEAD,
        SETTINGS_AT_A_DESKTOP,
        SPACE_OWNER_ONLY,
        TOO_FAST,
        NOT_THIS_SPACE,
        crate::members::FULL,
    ] {
        assert!(is_rule(rule), "{rule}");
    }
    assert!(!is_rule("The room could not be written."));
    assert!(!is_rule(""));
}
