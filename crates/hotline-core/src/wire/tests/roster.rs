use super::*;

#[tokio::test]
async fn a_subscription_is_the_fold_and_then_every_event_that_lands_after_it() {
    let (_root, log, port) = door("subscribe");
    let mut socket = desk(port).await;

    let already = json!({ "kind": "setting", "id": "chapterIdleHours", "value": 2 });
    log.append(&StreamId::Room, &already).unwrap();

    ask(&mut socket, json!({ "id": 7, "sub": "room" })).await;
    assert_eq!(heard(&mut socket).await, json!({ "id": 7, "ok": true }));
    assert_eq!(
        heard(&mut socket).await,
        json!({ "sub": 7, "snapshot": [already] })
    );

    let later = json!({ "kind": "setting", "id": "theme", "value": "dark" });
    log.append(&StreamId::Room, &later).unwrap();
    assert_eq!(
        heard(&mut socket).await,
        json!({ "sub": 7, "event": later })
    );

    ask(&mut socket, json!({ "id": 8, "unsub": 7 })).await;
    assert_eq!(heard(&mut socket).await, json!({ "id": 8, "ok": true }));
}

#[tokio::test]
async fn the_roster_is_one_row_per_living_teammate_and_a_tombstone_takes_one_away() {
    let (_root, _log, port) = door("roster");
    let mut socket = desk(port).await;

    let ada = create(&mut socket, 1, "Ada").await;
    let bob = create(&mut socket, 2, "Bob").await;

    ask(&mut socket, json!({ "id": 3, "sub": { "view": "roster" } })).await;
    let snapshot = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    let rows = snapshot["snapshot"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["persona"], ada);
    assert_eq!(rows[0]["session"]["state"], "idle");
    assert!(rows[0]["preview"].is_null(), "{snapshot}");
    assert_eq!(rows[1]["persona"], bob);

    ask(
        &mut socket,
        json!({ "id": 4, "cmd": "persona.delete", "params": { "id": bob["id"] } }),
    )
    .await;
    let removed = heard_where(&mut socket, |frame| frame["removed"].is_string()).await;
    assert_eq!(removed, json!({ "sub": 3, "removed": bob["id"] }));
}

/// Archived, a teammate leaves the roster as a removed one does, which is
/// all a client from before archiving needs to read, and the pins close up
/// behind it. Restored, its row is sent again with the pin it had.
#[tokio::test]
async fn an_archived_teammate_leaves_the_roster_view_and_a_restored_one_is_listed_again() {
    let (_root, log, port, _room) = core_door("roster-archive");
    let mut socket = desk(port).await;
    let (ada, bob) = (json!({ "id": "ada" }), json!({ "id": "bob" }));
    for (id, who, slot) in [(3, &ada, 0), (4, &bob, 1)] {
        ask(
            &mut socket,
            json!({ "id": id, "cmd": "persona.pin", "params": { "id": who["id"], "slot": slot } }),
        )
        .await;
        assert_eq!(
            heard_where(&mut socket, |f| f["id"] == id).await["ok"],
            true
        );
    }
    ask(&mut socket, json!({ "id": 5, "sub": { "view": "roster" } })).await;
    let snapshot = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    assert_eq!(snapshot["snapshot"][1]["pin"], 1, "{snapshot}");

    ask(
        &mut socket,
        json!({ "id": 6, "cmd": "persona.archive", "params": { "id": ada["id"] } }),
    )
    .await;
    let [answer, removed, closed_up] = heard_each(
        &mut socket,
        [&|f| f["id"] == 6, &|f| f["removed"].is_string(), &|f| {
            f["event"]["persona"]["id"] == bob["id"] && f["event"]["pin"] == 0
        }],
    )
    .await;
    assert_eq!(answer, json!({ "id": 6, "ok": true }));
    assert_eq!(removed, json!({ "sub": 5, "removed": ada["id"] }));
    assert_eq!(closed_up["event"]["pin"], 0);
    assert_eq!(room::archived(&log)[0].name, "Ada");

    // A second window opening now is sent the roster without it.
    let mut second = desk(port).await;
    ask(&mut second, json!({ "id": 1, "sub": { "view": "roster" } })).await;
    let snapshot = heard_where(&mut second, |frame| frame["snapshot"].is_array()).await;
    let rows = snapshot["snapshot"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{snapshot}");
    assert_eq!(rows[0]["persona"]["id"], bob["id"]);

    ask(
        &mut socket,
        json!({ "id": 7, "cmd": "persona.restore", "params": { "id": ada["id"] } }),
    )
    .await;
    for heard_by in [&mut socket, &mut second] {
        let back = heard_where(heard_by, |f| {
            f["event"]["persona"]["id"] == ada["id"] && f["event"]["pin"] == 0
        })
        .await;
        assert_eq!(back["event"]["persona"]["name"], "Ada");
        assert!(
            back["event"]["persona"].get("archivedAt").is_none(),
            "{back}"
        );
    }
}

/// What is asked of an archived teammate is refused with why, and with how
/// to have it back.
#[tokio::test]
async fn a_command_for_an_archived_teammate_says_it_is_archived() {
    let (_root, _log, port, _room) = core_door("archived-refusals");
    let mut socket = desk(port).await;
    let ada = json!({ "id": "ada" });
    ask(
        &mut socket,
        json!({ "id": 3, "cmd": "persona.archive", "params": { "id": ada["id"] } }),
    )
    .await;
    assert_eq!(heard_where(&mut socket, |f| f["id"] == 3).await["ok"], true);

    let why = room::archived_words("Ada");
    for (id, cmd, params) in [
        (4, "session.start", json!({ "personaId": ada["id"] })),
        (
            5,
            "session.prompt",
            json!({ "personaId": ada["id"], "text": "hello" }),
        ),
        (
            6,
            "persona.update",
            json!({ "id": ada["id"], "patch": { "name": "Ada Lovelace" } }),
        ),
        (7, "persona.pin", json!({ "id": ada["id"] })),
        (8, "persona.lead", json!({ "id": ada["id"] })),
    ] {
        ask(
            &mut socket,
            json!({ "id": id, "cmd": cmd, "params": params }),
        )
        .await;
        let refused = heard_where(&mut socket, |f| f["id"] == id).await;
        assert_eq!(refused["error"], why.as_str(), "{cmd}: {refused}");
    }
    ask(
        &mut socket,
        json!({ "id": 10, "sub": { "schedules": ada["id"] } }),
    )
    .await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 10).await["ok"],
        false,
        "an archived teammate's jobs are not a list a client reads"
    );

    // Its conversation is kept to be read, so its lines are still paged and
    // its main thread still opens.
    ask(
        &mut socket,
        json!({ "id": 11, "cmd": "tape.page", "params": { "personaId": ada["id"], "before": "" } }),
    )
    .await;
    let paged = heard_where(&mut socket, |f| f["id"] == 11).await;
    assert_eq!(paged["ok"], true, "{paged}");
    ask(
        &mut socket,
        json!({ "id": 12, "sub": { "threadId": { "kind": "dm", "key": ada["id"] } } }),
    )
    .await;
    let opened = heard_where(&mut socket, |f| f["id"] == 12).await;
    assert_eq!(opened["ok"], true, "{opened}");
}

/// An archived teammate is deleted from where it is, with no restore first,
/// and is then as gone as one deleted from the team: a tombstone on the
/// room, in neither list, and its id free to be asked about and refused.
#[tokio::test]
async fn an_archived_teammate_is_deleted_without_being_restored_first() {
    let (_root, log, port, _room) = core_door("archived-delete");
    let mut socket = desk(port).await;
    ask(&mut socket, json!({ "id": 1, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |f| f["snapshot"].is_array()).await;
    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "persona.archive", "params": { "id": "ada" } }),
    )
    .await;
    assert_eq!(heard_where(&mut socket, |f| f["id"] == 2).await["ok"], true);
    assert_eq!(room::archived(&log).len(), 1);

    ask(
        &mut socket,
        json!({ "id": 3, "cmd": "persona.delete", "params": { "id": "ada" } }),
    )
    .await;
    let deleted = heard_where(&mut socket, |f| f["id"] == 3).await;
    assert_eq!(deleted["ok"], true, "{deleted}");
    assert_eq!(room::archived(&log), []);
    assert!(room::roster(&log).iter().all(|persona| persona.id != "ada"));
    let last = log
        .load(&StreamId::Room)
        .into_iter()
        .rfind(|event| event["kind"] == "persona" && event["id"] == "ada")
        .unwrap();
    assert_eq!(last["deleted"], true, "{last}");

    // Gone, it is neither restored nor deleted again.
    for (id, cmd) in [(4, "persona.restore"), (5, "persona.delete")] {
        ask(
            &mut socket,
            json!({ "id": id, "cmd": cmd, "params": { "id": "ada" } }),
        )
        .await;
        let refused = heard_where(&mut socket, |f| f["id"] == id).await;
        assert_eq!(refused["ok"], false, "{cmd}: {refused}");
    }
}

#[tokio::test]
async fn pinning_orders_the_desks_pins_and_the_roster_rows_carry_their_slot() {
    let (_root, log, port) = door("pins");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let bob = create(&mut socket, 2, "Bob").await;
    let cy = create(&mut socket, 3, "Cy").await;
    let di = create(&mut socket, 4, "Di").await;

    ask(&mut socket, json!({ "id": 5, "sub": { "view": "roster" } })).await;
    let snapshot = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    assert!(snapshot["snapshot"][0]["pin"].is_null(), "{snapshot}");

    let pin = |id: i64, who: &Value, slot: Value| json!({ "id": id, "cmd": "persona.pin", "params": { "id": who["id"], "slot": slot } });
    ask(&mut socket, pin(6, &ada, json!(0))).await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 6).await["result"],
        json!([ada["id"]])
    );
    let row = heard_where(&mut socket, |f| f["event"]["persona"]["id"] == ada["id"]).await;
    assert_eq!(row["event"]["pin"], 0, "{row}");

    // Inserting at a slot shifts the rest along; a slot past the end appends.
    ask(&mut socket, pin(7, &bob, json!(0))).await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 7).await["result"],
        json!([bob["id"], ada["id"]])
    );
    let row = heard_where(&mut socket, |f| {
        f["event"]["persona"]["id"] == ada["id"] && f["event"]["pin"] == 1
    })
    .await;
    assert_eq!(row["event"]["pin"], 1, "{row}");
    ask(&mut socket, pin(8, &cy, json!(9))).await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 8).await["result"],
        json!([bob["id"], ada["id"], cy["id"]])
    );

    // A fourth is refused and says why; moving a pinned one is not a fourth.
    ask(&mut socket, pin(9, &di, json!(0))).await;
    let refused = heard_where(&mut socket, |f| f["id"] == 9).await;
    assert_eq!(refused["ok"], false);
    assert_eq!(
        refused["error"],
        "A desk pins up to 3 teammates. Unpin one first."
    );
    ask(&mut socket, pin(10, &cy, json!(0))).await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 10).await["result"],
        json!([cy["id"], bob["id"], ada["id"]])
    );

    ask(&mut socket, pin(11, &bob, Value::Null)).await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 11).await["result"],
        json!([cy["id"], ada["id"]])
    );
    let row = heard_where(&mut socket, |f| {
        f["event"]["persona"]["id"] == bob["id"] && f["event"]["pin"].is_null()
    })
    .await;
    assert!(row["event"]["pin"].is_null(), "{row}");
    assert_eq!(
        room::pinned_teammates(&log),
        vec![cy["id"].as_str().unwrap(), ada["id"].as_str().unwrap()]
    );

    ask(&mut socket, pin(12, &json!({ "id": "nobody" }), json!(0))).await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 12).await["error"],
        "There is no teammate nobody."
    );
}

#[tokio::test]
async fn deleting_a_pinned_teammate_frees_its_slot() {
    let (_root, log, port) = door("pins-delete");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let bob = create(&mut socket, 2, "Bob").await;
    for (id, who) in [(3, &ada), (4, &bob)] {
        ask(
            &mut socket,
            json!({ "id": id, "cmd": "persona.pin", "params": { "id": who["id"], "slot": 9 } }),
        )
        .await;
        assert_eq!(
            heard_where(&mut socket, |f| f["id"] == id).await["ok"],
            true
        );
    }
    ask(
        &mut socket,
        json!({ "id": 5, "cmd": "persona.delete", "params": { "id": ada["id"] } }),
    )
    .await;
    assert_eq!(heard_where(&mut socket, |f| f["id"] == 5).await["ok"], true);
    assert_eq!(room::settings(&log)["pinnedTeammates"], json!([bob["id"]]));
}

#[test]
fn only_a_desk_or_owner_seat_may_pin() {
    let pin = Command::PersonaPin {
        id: "ada".to_string(),
        slot: Some(0),
    };
    assert!(Seat::Desk.permits(&pin));
    assert!(Seat::Owner.permits(&pin));
    assert!(!Seat::Phone.permits(&pin));
}

/// The desk's order is the owner's to set, as its pins are: a companion
/// phone is refused through the real handler and the order stays.
#[tokio::test]
async fn only_a_desk_or_owner_seat_may_arrange_the_team() {
    let quiet: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let parts = Parts::default();
    let mut ids = Vec::new();
    for (id, name) in [(1, "Ada"), (2, "Bob")] {
        let made = remote_control_answer(
            Seat::Desk,
            &quiet,
            &log,
            &parts,
            json!({
                "id": id, "cmd": "persona.create", "params": { "draft": { "name": name } }
            }),
        )
        .await;
        ids.push(made["result"]["id"].clone());
    }
    let arrange = |id: i64, order: Value| json!({ "id": id, "cmd": "persona.arrange", "params": { "ids": order } });
    for (id, seat, order) in [
        (3, Seat::Desk, json!([ids[1], ids[0]])),
        (4, Seat::Owner, json!([ids[0], ids[1]])),
    ] {
        let answer =
            remote_control_answer(seat, &quiet, &log, &parts, arrange(id, order.clone())).await;
        assert_eq!(answer["result"], order, "{answer}");
    }
    let refused = remote_control_answer(
        Seat::Phone,
        &quiet,
        &log,
        &parts,
        arrange(5, json!([ids[1], ids[0]])),
    )
    .await;
    assert_eq!(refused["code"], FORBIDDEN, "{refused}");
    assert_eq!(
        room::settings(&log)[room::TEAM_ORDER],
        json!([ids[0], ids[1]])
    );
}

#[tokio::test]
async fn the_lead_is_set_moved_and_cleared_and_the_roster_rows_carry_it() {
    let (_root, log, port) = door("lead");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;

    ask(&mut socket, json!({ "id": 2, "sub": { "view": "roster" } })).await;
    let snapshot = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    assert_eq!(snapshot["snapshot"][0]["lead"], true, "{snapshot}");

    // A desk of one keeps its lead: clearing it there is refused.
    let lead = |id: i64, who: Option<&Value>| match who {
        Some(who) => json!({ "id": id, "cmd": "persona.lead", "params": { "id": who["id"] } }),
        None => json!({ "id": id, "cmd": "persona.lead", "params": {} }),
    };
    ask(&mut socket, lead(3, None)).await;
    let refused = heard_where(&mut socket, |f| f["id"] == 3).await;
    assert_eq!(
        refused["error"],
        "A desk with one teammate has it as its lead."
    );

    ask(
        &mut socket,
        json!({ "id": 4, "cmd": "persona.create", "params": { "draft": { "name": "Bob" } } }),
    )
    .await;
    let [answer, row] = heard_each(
        &mut socket,
        [&|f| f["id"] == 4, &|f| {
            f["event"]["persona"]["name"] == "Bob"
        }],
    )
    .await;
    let bob = answer["result"].clone();
    assert!(row["event"].get("lead").is_none(), "{row}");

    // Making Bob lead moves the role: both rows are sent again.
    ask(&mut socket, lead(5, Some(&bob))).await;
    let [answer, _, _] = heard_each(
        &mut socket,
        [
            &|f| f["id"] == 5,
            &|f| f["event"]["persona"]["id"] == bob["id"] && f["event"]["lead"] == true,
            &|f| f["event"]["persona"]["id"] == ada["id"] && f["event"].get("lead").is_none(),
        ],
    )
    .await;
    assert_eq!(answer["result"], bob["id"]);
    assert_eq!(room::team_lead(&log).as_deref(), bob["id"].as_str());

    ask(&mut socket, lead(6, None)).await;
    let [answer, _] = heard_each(
        &mut socket,
        [&|f| f["id"] == 6, &|f| {
            f["event"]["persona"]["id"] == bob["id"] && f["event"].get("lead").is_none()
        }],
    )
    .await;
    assert_eq!(answer["result"], Value::Null);
    assert_eq!(room::team_lead(&log), None);

    ask(&mut socket, lead(7, Some(&json!({ "id": "nobody" })))).await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 7).await["error"],
        "There is no teammate nobody."
    );

    // A settings patch cannot name a lead around those rules.
    ask(
        &mut socket,
        json!({ "id": 8, "cmd": "settings.update", "params": { "patch": { "teamLead": ada["id"] } } }),
    )
    .await;
    assert_eq!(
        heard_where(&mut socket, |f| f["id"] == 8).await["error"],
        "The lead is set with persona.lead."
    );
    assert_eq!(room::team_lead(&log), None);
}

/// One frame for each of `wanted`, in whatever order they come. A command's
/// answer and the roster rows it causes are queued by different tasks, and
/// `heard_where` drops what it passes over, so waiting for them one by one
/// would wait forever for a row that came before the answer.
async fn heard_each<const N: usize>(
    socket: &mut Socket,
    wanted: [&dyn Fn(&Value) -> bool; N],
) -> [Value; N] {
    let mut found: [Option<Value>; N] = std::array::from_fn(|_| None);
    for _ in 0..16 {
        if found.iter().all(Option::is_some) {
            break;
        }
        let frame = heard(socket).await;
        if let Some(at) = (0..N).find(|&at| found[at].is_none() && wanted[at](&frame)) {
            found[at] = Some(frame);
        }
    }
    found.map(|frame| frame.expect("a frame this test was waiting for never arrived"))
}

#[tokio::test]
async fn deleting_the_lead_clears_it_unless_one_teammate_is_left_to_lead() {
    let (_root, log, port) = door("lead-delete");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let bob = create(&mut socket, 2, "Bob").await;
    let cy = create(&mut socket, 3, "Cy").await;
    assert_eq!(room::team_lead(&log).as_deref(), ada["id"].as_str());

    let delete = |id: i64, who: &Value| json!({ "id": id, "cmd": "persona.delete", "params": { "id": who["id"] } });
    ask(&mut socket, delete(4, &ada)).await;
    assert_eq!(heard_where(&mut socket, |f| f["id"] == 4).await["ok"], true);
    assert_eq!(room::team_lead(&log), None);
    assert!(!room::is_set(&log, room::TEAM_LEAD));

    ask(&mut socket, delete(5, &cy)).await;
    assert_eq!(heard_where(&mut socket, |f| f["id"] == 5).await["ok"], true);
    assert_eq!(room::team_lead(&log).as_deref(), bob["id"].as_str());
}

/// Archiving lets go of less than deleting, which a companion phone may
/// do, so it may archive. Restoring puts a teammate's whole standing reach
/// back, and is the person's own seats'.
#[test]
fn a_phone_may_archive_a_teammate_and_only_the_persons_own_seats_restore_one() {
    let archive = Command::PersonaArchive {
        id: "ada".to_string(),
    };
    let restore = Command::PersonaRestore {
        id: "ada".to_string(),
    };
    for own in [
        Seat::Desk,
        Seat::Owner,
        Seat::PhoneOwner,
        Seat::DesktopOwner,
    ] {
        assert!(own.permits(&archive), "{own:?}");
        assert!(own.permits(&restore), "{own:?}");
    }
    assert!(Seat::Phone.permits(&archive));
    assert!(!Seat::Phone.permits(&restore));
    for other in [&archive, &restore] {
        assert!(!Seat::Link.permits(other));
    }
}

#[test]
fn only_a_desk_or_owner_seat_may_change_the_lead() {
    for lead in [
        Command::PersonaLead {
            id: Some("ada".to_string()),
        },
        Command::PersonaLead { id: None },
    ] {
        assert!(Seat::Desk.permits(&lead));
        assert!(Seat::Owner.permits(&lead));
        assert!(!Seat::Phone.permits(&lead));
        assert!(!Seat::Link.permits(&lead));
    }
}

#[tokio::test]
async fn a_line_in_a_tape_is_the_rosters_preview_of_that_teammate() {
    let (_root, log, port) = door("roster-preview");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let persona_id = ada["id"].as_str().unwrap().to_string();

    ask(&mut socket, json!({ "id": 2, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;

    log.append(
        &StreamId::Tape(persona_id.clone()),
        &json!({ "kind": "user", "id": "u1", "ts": 5, "text": "morning" }),
    )
    .unwrap();

    let row = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(
        row["event"]["preview"],
        json!({ "from": "me", "text": "morning", "at": 5 })
    );
    assert_eq!(row["event"]["latest"], 5);
}

#[tokio::test]
async fn a_card_waiting_on_the_person_marks_the_row_until_it_is_answered() {
    let (_root, log, port) = door("roster-waiting");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let persona_id = ada["id"].as_str().unwrap().to_string();

    ask(&mut socket, json!({ "id": 2, "sub": { "view": "roster" } })).await;
    let snapshot = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    assert_eq!(snapshot["snapshot"][0]["waiting"], false, "{snapshot}");

    let tape = StreamId::Tape(persona_id);
    let card = |decision: Option<&str>| {
        let mut card = json!({
            "kind": "permission", "id": "p1", "ts": 5, "requestId": "r1",
            "title": "Run make", "options": [{ "optionId": "allow", "name": "Allow" }],
        });
        if let Some(decision) = decision {
            card["decision"] = json!(decision);
        }
        card
    };
    log.append(&tape, &card(None)).unwrap();
    let asked = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(asked["event"]["waiting"], true, "{asked}");

    log.append(&tape, &card(Some("allow"))).unwrap();
    let answered = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(answered["event"]["waiting"], false, "{answered}");

    log.append(
        &tape,
        &json!({
            "kind": "human_action", "id": "h1", "ts": 6, "actionId": "a1",
            "reason": "Tap the 2FA prompt", "status": "pending",
        }),
    )
    .unwrap();
    let human = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(human["event"]["waiting"], true, "{human}");
}

#[tokio::test]
async fn a_card_waiting_in_a_side_thread_marks_the_row_though_the_tape_has_none() {
    let room = Arc::new(Quiet::new());
    let (_root, _log, port) = door_with("roster-thread-waiting", room.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let persona_id = ada["id"].as_str().unwrap().to_string();
    ask(&mut socket, json!({ "id": 2, "sub": { "view": "roster" } })).await;
    let snapshot = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    assert_eq!(snapshot["snapshot"][0]["waiting"], false, "{snapshot}");

    room.thread_cards.lock().unwrap().insert(persona_id.clone());
    room.set_info(idle(&persona_id));
    let asked = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(asked["event"]["waiting"], true, "{asked}");
}

#[tokio::test]
async fn an_exchange_pause_updates_the_live_roster_until_resumed_or_stopped() {
    let (_root, log, port) = door("roster-exchange-pause");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let tape = StreamId::Tape(ada["id"].as_str().unwrap().to_string());
    ask(&mut socket, json!({ "id": 2, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;

    for status in ["pending", "resumed", "pending", "stopped"] {
        log.append(
            &tape,
            &json!({
                "kind": "exchange_paused", "id": "pause-1", "ts": 5,
                "withPersonaId": "mack", "withName": "Mack", "exchanges": 12,
                "status": status,
            }),
        )
        .unwrap();
        let row = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
        assert_eq!(row["event"]["waiting"], status == "pending", "{row}");
    }
}

#[tokio::test]
async fn the_rosters_latest_is_the_last_message_ts_and_a_tool_does_not_move_it() {
    let (_root, log, port) = door("roster-latest");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let persona_id = ada["id"].as_str().unwrap().to_string();

    ask(&mut socket, json!({ "id": 2, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;

    log.append(
        &StreamId::Tape(persona_id.clone()),
        &json!({ "kind": "user", "id": "u1", "ts": 5, "text": "morning" }),
    )
    .unwrap();
    let first = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(first["event"]["latest"], 5);

    log.append(
        &StreamId::Tape(persona_id.clone()),
        &json!({
            "kind": "tool", "id": "t1", "ts": 8, "toolCallId": "c1",
            "title": "Read main.rs", "status": "in_progress",
        }),
    )
    .unwrap();
    let tool = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(tool["event"]["latest"], 5);
    assert!(tool["event"].get("activity").is_none(), "{tool}");

    log.append(
        &StreamId::Tape(persona_id),
        &json!({ "kind": "agent", "id": "a1", "ts": 9, "text": "on it" }),
    )
    .unwrap();
    let second = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(second["event"]["latest"], 9);
}

#[tokio::test(flavor = "current_thread")]
async fn the_roster_recovers_a_session_update_lost_to_lag() {
    let quiet = Arc::new(Quiet::new());
    let (_root, _log, port) = door_with("roster-session-lag", quiet.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let bob = create(&mut socket, 2, "Bob").await;
    let ada_id = ada["id"].as_str().unwrap();
    let bob_id = bob["id"].as_str().unwrap();
    quiet.set_info(thinking(ada_id));

    ask(&mut socket, json!({ "id": 3, "sub": { "view": "roster" } })).await;
    let initial = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    let ada_row = initial["snapshot"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["persona"]["id"] == ada_id)
        .unwrap();
    assert_eq!(ada_row["session"]["state"], "thinking");

    // No await on this single-threaded runtime: Ada's final update falls out
    // of the 16-slot channel before the roster can receive it. Only Bob's
    // updates remain, so replaying those cannot repair Ada's stale state.
    quiet.set_info(idle(ada_id));
    for _ in 0..32 {
        quiet.set_info(thinking(bob_id));
    }

    let recovered = heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    assert_eq!(recovered["sub"], 3);
    let rows = recovered["snapshot"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (persona_id, state) in [(ada_id, "idle"), (bob_id, "thinking")] {
        let row = rows
            .iter()
            .find(|row| row["persona"]["id"] == persona_id)
            .unwrap();
        assert_eq!(row["session"]["state"], state);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_roster_tape_burst_reads_each_dirty_teammate_once() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("roster-burst", quiet.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let bob = create(&mut socket, 2, "Bob").await;
    let ids = [ada["id"].as_str().unwrap(), bob["id"].as_str().unwrap()];
    ask(&mut socket, json!({ "id": 3, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    quiet.info_reads.lock().unwrap().clear();

    // Overrun both tape receivers without letting their pumps or the view
    // run. Only the final state matters, not the thousand nudges per row.
    for n in 0..1000 {
        for persona_id in ids {
            log.append(
                &StreamId::Tape(persona_id.to_string()),
                &json!({
                    "kind": "agent", "id": format!("a{n}"), "ts": n, "text": format!("line {n}")
                }),
            )
            .unwrap();
        }
    }
    for _ in 0..2 {
        let frame = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            heard_where(&mut socket, |frame| frame["event"].is_object()),
        )
        .await
        .unwrap();
        assert_eq!(frame["event"]["preview"]["text"], "line 999");
        assert_eq!(frame["event"]["latest"], 999);
    }
    let mut reads = quiet.info_reads.lock().unwrap().clone();
    reads.sort();
    let mut expected = ids.map(str::to_string);
    expected.sort();
    assert_eq!(reads, expected);
}

#[tokio::test(flavor = "current_thread")]
async fn a_roster_session_burst_refreshes_each_teammate_once() {
    let quiet = Arc::new(Quiet::new());
    let (_root, _log, port) = door_with("roster-session-burst", quiet.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let bob = create(&mut socket, 2, "Bob").await;
    let ids = [ada["id"].as_str().unwrap(), bob["id"].as_str().unwrap()];
    ask(&mut socket, json!({ "id": 3, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    quiet.info_reads.lock().unwrap().clear();
    for _ in 0..8 {
        for id in ids {
            quiet.set_info(thinking(id));
        }
    }
    for _ in 0..2 {
        let row = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
        assert_eq!(row["event"]["session"]["state"], "thinking");
    }
    let mut reads = quiet.info_reads.lock().unwrap().clone();
    reads.sort();
    let mut expected = ids.map(str::to_string);
    expected.sort();
    assert_eq!(reads, expected);
}

#[tokio::test]
async fn roster_updates_use_the_cached_persona_after_a_room_edit() {
    let quiet = Arc::new(Quiet::new());
    let (root, log, port) = door_with("roster-cached-persona", quiet.clone());
    let mut socket = desk(port).await;
    let mut ada = create(&mut socket, 1, "Ada").await;
    let id = ada["id"].as_str().unwrap().to_string();
    ask(&mut socket, json!({ "id": 2, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    ada["kind"] = json!("persona");
    ada["name"] = json!("Ada updated");
    log.append(&StreamId::Room, &ada).unwrap();
    let updated = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(updated["event"]["persona"]["name"], "Ada updated");

    // Make another room read impossible; a session hint should need only
    // the retained persona and the tape tail, not the room file again.
    std::fs::rename(root.join("room.jsonl"), root.join("room.saved")).unwrap();
    quiet.set_info(thinking(&id));
    let row = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        heard_where(&mut socket, |frame| frame["event"].is_object()),
    )
    .await
    .unwrap();
    assert_eq!(row["event"]["persona"]["name"], "Ada updated");
    assert_eq!(row["event"]["session"]["state"], "thinking");
    std::fs::rename(root.join("room.saved"), root.join("room.jsonl")).unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn room_lag_rebuilds_cached_personas_and_late_hints_cannot_restore_a_deletion() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("roster-room-lag", quiet.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let mut bob = create(&mut socket, 2, "Bob").await;
    let ada_id = ada["id"].as_str().unwrap();
    let bob_id = bob["id"].as_str().unwrap().to_string();
    ask(&mut socket, json!({ "id": 3, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;
    bob["kind"] = json!("persona");
    bob["name"] = json!("Bob updated");
    log.append(&StreamId::Room, &bob).unwrap();
    log.append(
        &StreamId::Room,
        &json!({"kind": "persona", "id": ada_id, "deleted": true}),
    )
    .unwrap();
    for n in 0..1_200 {
        log.append(
            &StreamId::Room,
            &json!({"kind": "setting", "id": "noise", "value": n}),
        )
        .unwrap();
    }
    let recovered = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        heard_where(&mut socket, |frame| frame["snapshot"].is_array()),
    )
    .await
    .unwrap();
    let rows = recovered["snapshot"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["persona"]["name"], "Bob updated");
    quiet.info_reads.lock().unwrap().clear();
    quiet.set_info(thinking(ada_id));
    log.append(
        &StreamId::Tape(ada_id.to_string()),
        &json!({"kind": "agent", "id": "late", "text": "late", "ts": 1}),
    )
    .unwrap();
    quiet.set_info(thinking(&bob_id));
    let row = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(row["event"]["persona"]["id"], bob_id);
    assert_eq!(*quiet.info_reads.lock().unwrap(), [bob_id]);
}

#[tokio::test]
async fn search_failures_are_wire_errors_instead_of_empty_results() {
    let (root, log, port) = door("search-unavailable");
    // A teammate the room keeps, whose conversation would be searched.
    crate::session::tests::enrol(&log, &crate::session::tests::persona("ada"));
    let mut socket = desk(port).await;
    for (id, command) in [(1, "search.thread"), (2, "search.all")] {
        ask(
            &mut socket,
            json!({"id": id, "cmd": command,
            "params": {"personaId": "ada", "query": "harbour"}}),
        )
        .await;
        let answer = heard_where(&mut socket, |frame| frame["id"] == id).await;
        assert_eq!(answer["ok"], false);
        assert_eq!(
            answer["error"],
            "Search is unavailable right now. Please try again."
        );
        assert!(answer.get("result").is_none());
    }
    assert!(!paths::index_path(&root).exists());
}

/// While the session works, the row always says something: the teammate's
/// own words when it gave some, else what the desk knows of the turn. A
/// tool's title is never said.
#[tokio::test]
async fn the_rosters_activity_is_the_teammates_words_or_what_the_turn_shows() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("roster-activity", quiet.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let persona_id = ada["id"].as_str().unwrap().to_string();
    let tape = StreamId::Tape(persona_id.clone());

    ask(&mut socket, json!({ "id": 2, "sub": { "view": "roster" } })).await;
    heard_where(&mut socket, |frame| frame["snapshot"].is_array()).await;

    quiet.set_info(thinking(&persona_id));
    let row = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(row["event"]["activity"], "Getting started", "{row}");

    for (line, words) in [
        (
            json!({"kind":"user", "id":"u1", "ts":1, "text":"read it", "receipt":"sent"}),
            "Getting started",
        ),
        (
            json!({"kind":"thought", "id":"th", "ts":2, "text":"The lease first."}),
            "Thinking",
        ),
        (
            json!({"kind":"tool", "id":"t1", "ts":3, "toolCallId":"c1", "title":"Read main.rs", "status":"in_progress"}),
            "Working on it",
        ),
        (
            json!({"kind":"tool", "id":"t1", "ts":4, "toolCallId":"c1", "title":"Read main.rs", "status":"completed"}),
            "Thinking",
        ),
        (
            json!({"kind":"activity", "id":"d", "ts":5, "type":"reading", "message":"Reading the lease"}),
            "Reading the lease",
        ),
        (
            json!({"kind":"tool", "id":"t2", "ts":6, "toolCallId":"c2", "title":"Edit lib.rs", "status":"in_progress"}),
            "Reading the lease",
        ),
        (
            json!({"kind":"turn", "id":"tu1", "ts":7, "stopReason":"end_turn"}),
            "Getting started",
        ),
    ] {
        log.append(&tape, &line).unwrap();
        let row = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
        assert_eq!(row["event"]["activity"], words, "after {line}: {row}");
    }

    quiet.set_info(idle(&persona_id));
    let idle_row = heard_where(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(idle_row["event"]["session"]["state"], "idle");
    assert!(idle_row["event"].get("activity").is_none(), "{idle_row}");
}

/// A long tape is seeded once. The same tool burst used to walk its tail
/// and reach back for the message on every row; neither read is live work.
#[tokio::test(flavor = "current_thread")]
async fn live_roster_tools_do_not_read_tails_and_restart_recovers_the_same_row() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let quiet = Arc::new(Quiet::new());
    let door = Door::bind(
        log.clone(),
        "desk-token".into(),
        quiet.clone(),
        Parts::default(),
    )
    .unwrap();
    let port = door.port();
    let server = tokio::spawn(door.run());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let persona_id = ada["id"].as_str().unwrap();
    let tape = StreamId::Tape(persona_id.to_string());
    quiet.set_info(thinking(persona_id));
    for n in 0..384 {
        log.append(
            &tape,
            &json!({"kind":"thought", "id":format!("old-{n}"), "ts":n, "text":"x".repeat(79_000)}),
        )
        .unwrap();
    }
    log.append(&tape, &json!({"kind":"agent", "id":"last", "ts":500, "text":"The result", "from":{"kind":"call","key":"call-1"}})).unwrap();
    let mut card = json!({"kind":"human_action", "id":"card", "ts":501, "actionId":"action", "reason":"Review result", "status":"pending", "delivers":true});
    log.append(&tape, &card).unwrap();
    // Put the last message outside the small tail, but inside its next reach.
    log.append(
        &tape,
        &json!({"kind":"thought", "id":"padding", "ts":502, "text":"x".repeat(100_000)}),
    )
    .unwrap();
    let old_tail = crate::store::previews::tail(root.path(), persona_id);
    let expected =
        crate::store::previews::preview_reaching(root.path(), persona_id, &old_tail).unwrap();
    let reads_before = crate::store::previews::reads::count(root.path());
    let started = std::time::Instant::now();
    ask(&mut socket, json!({"id":2, "sub":{"view":"roster"}})).await;
    let first = roster_frame(&mut socket, |frame| frame["snapshot"].is_array()).await;
    let seed_time = started.elapsed();
    let reads_after_seed = crate::store::previews::reads::count(root.path());
    assert_eq!(first["snapshot"][0]["preview"], expected);
    assert_eq!(first["snapshot"][0]["waiting"], true);
    let started = std::time::Instant::now();
    for n in 0..100 {
        let (status, words) = if n % 2 == 0 {
            ("in_progress", "Working on it")
        } else {
            ("completed", "Thinking")
        };
        log.append(&tape, &json!({"kind":"tool", "id":"tool", "ts":600+n, "toolCallId":"call", "title":format!("Read {n}"), "status":status})).unwrap();
        let row = roster_frame(&mut socket, |frame| frame["event"]["activity"] == words).await;
        assert_eq!(row["event"]["preview"], expected);
        assert_eq!(row["event"]["latest"], 500);
        assert_eq!(row["event"]["waiting"], true);
    }
    let live_time = started.elapsed();
    assert_eq!(
        crate::store::previews::reads::count(root.path()),
        reads_after_seed,
        "ordinary tool updates must never read a tape tail"
    );
    card["status"] = json!("done");
    log.append(&tape, &card).unwrap();
    let settled = roster_frame(&mut socket, |frame| frame["event"]["waiting"] == false).await;
    let settled = settled["event"].clone();
    socket.close(None).await.unwrap();
    server.abort();
    let _ = server.await;

    // A new Log has neither live projections nor any warmed folds.
    let restarted = Log::open(root.path());
    let door = Door::bind(restarted, "desk-token".into(), quiet, Parts::default()).unwrap();
    let port = door.port();
    let server = tokio::spawn(door.run());
    let mut socket = desk(port).await;
    ask(&mut socket, json!({"id":3, "sub":{"view":"roster"}})).await;
    let recovered = roster_frame(&mut socket, |frame| frame["snapshot"].is_array()).await;
    assert_eq!(recovered["snapshot"][0], settled);
    eprintln!(
        "29 MB roster: seed {seed_time:?}, 100 acknowledged tool rows {live_time:?}, live tail reads 0 (old seed used {reads_before} tail windows)"
    );
    socket.close(None).await.unwrap();
    server.abort();
}

#[tokio::test(flavor = "current_thread")]
async fn a_lagged_tape_projection_recovers_messages_tools_and_cards() {
    let (root, log, port) = door("roster-projection-lag");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let tape = StreamId::Tape(ada["id"].as_str().unwrap().to_string());
    ask(&mut socket, json!({"id":2, "sub":{"view":"roster"}})).await;
    roster_frame(&mut socket, |frame| frame["snapshot"].is_array()).await;
    for n in 0..1_200 {
        log.append(
            &tape,
            &json!({"kind":"user", "id":format!("u{n}"), "ts":n, "text":format!("line {n}")}),
        )
        .unwrap();
    }
    log.append(&tape, &json!({"kind":"human_action", "id":"card", "ts":1201, "actionId":"action", "reason":"Review", "status":"pending"})).unwrap();
    let recovered = roster_frame(&mut socket, |frame| frame["event"]["waiting"] == true).await;
    assert_eq!(recovered["event"]["preview"]["text"], "line 1199");
    assert_eq!(
        crate::store::previews::reads::count(&root),
        1,
        "only lag recovery reads a nonempty tape tail"
    );
}

#[tokio::test]
async fn roster_catalogs_are_sent_on_change_and_on_every_snapshot() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("roster-catalogs", quiet.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let persona_id = ada["id"].as_str().unwrap();
    ask(
        &mut socket,
        json!({"id":2, "cmd":"client.hello", "params":{"capabilities":["rosterOptions"]}}),
    )
    .await;
    let hello = roster_frame(&mut socket, |frame| frame["id"] == 2).await;
    assert!(
        hello["result"]["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("rosterOptions"))
    );
    ask(&mut socket, json!({"id":3, "sub":{"view":"roster"}})).await;
    let first = roster_frame(&mut socket, |frame| frame["snapshot"].is_array()).await;
    assert_eq!(first["snapshot"][0]["session"]["models"], json!([]));
    assert_eq!(first["snapshot"][0]["session"]["slashCommands"], json!([]));
    let mut info = thinking(persona_id);
    info.models = serde_json::from_value(json!([{"id":"model", "name":"A model"}])).unwrap();
    info.slash_commands =
        serde_json::from_value(json!([{"name":"help", "description":"Help"}])).unwrap();
    quiet.set_info(info.clone());
    let changed = roster_frame(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(changed["event"]["session"]["models"], json!(info.models));
    assert_eq!(
        changed["event"]["session"]["slashCommands"],
        json!(info.slash_commands)
    );
    log.append(
        &StreamId::Tape(persona_id.to_string()),
        &json!({"kind":"user", "id":"u", "ts":1, "text":"Hi"}),
    )
    .unwrap();
    let unchanged = roster_frame(&mut socket, |frame| frame["event"].is_object()).await;
    assert!(unchanged["event"]["session"].get("models").is_none());
    assert!(unchanged["event"]["session"].get("slashCommands").is_none());
    info.models.clear();
    quiet.set_info(info.clone());
    let cleared = roster_frame(&mut socket, |frame| frame["event"].is_object()).await;
    assert_eq!(cleared["event"]["session"]["models"], json!([]));
    assert!(cleared["event"]["session"].get("slashCommands").is_none());
    ask(&mut socket, json!({"id":4, "sub":{"view":"roster"}})).await;
    let fresh = roster_frame(&mut socket, |frame| {
        frame["sub"] == 4 && frame["snapshot"].is_array()
    })
    .await;
    assert_eq!(
        fresh["snapshot"][0]["session"]["slashCommands"],
        json!(info.slash_commands)
    );
}

async fn roster_frame(socket: &mut Socket, wanted: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(
        std::time::Duration::from_secs(20),
        heard_where(socket, wanted),
    )
    .await
    .expect("the roster frame arrives")
}
