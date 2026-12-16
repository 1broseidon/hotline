//! Closing the destination desk or leaving a local request unattended
//! never blocks chat, switches to the local checkout or queues an edit.
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_can_start_offline_and_discover_the_desk_after_wake() {
    let mut t = Trial::new().await;
    t.allow(DeskMode::Always);
    let host = id(&t.studio);
    let peer = id(&t.home);
    let change = t.edit();
    let sleeping = put_to_sleep(t.studio, &[&peer]).await;
    until("the project host is offline", || {
        t.home.room.links().live_generation(&host).is_none()
    })
    .await;
    tokio::time::timeout(PROMPTLY, async {
        t.home.room.start("bob").await.unwrap();
        t.home
            .room
            .prompt("bob", "Please check Studio.", None, None)
            .await
            .unwrap();
    })
    .await
    .expect("a disconnected desk must not delay a new chat");
    until("the direct turn started", || {
        t.home.room.desk_turn("bob").is_ok()
    })
    .await;
    let tools = t.model.tools().last().unwrap().clone();
    let list = json!({"tool":"list"});
    let before = tools.desk(&list).await.unwrap();
    let before: Value = serde_json::from_str(&before).unwrap();
    assert_eq!(
        (&before["desks"][0]["canWork"], &before["desks"][0]["why"]),
        (&json!(false), &json!("It is offline."))
    );
    assert!(tools.desk(&change).await.is_err());
    t.studio = sleeping.wake().await;
    until("both desks recognize each other after wake", || {
        knows_on(&t.studio, &peer, "Bob") && knows_on(&t.home, &host, "Ada")
    })
    .await;
    // The setting was saved on Studio, and is read again after the wake.
    t.studio.remote.set_work_home(t.project.path());
    assert_eq!(t.studio.remote.work_here(None), Ok(DeskMode::Always));
    assert!(t.listed(&tools).await);
    assert!(tools.desk(&t.read()).await.unwrap().contains(".padding(8)"));
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    assert_eq!(
        fs::read_to_string(t.home.root.path().join("decoy").join(FILE)).unwrap(),
        "home copy"
    );
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test]
async fn a_late_click_after_sleep_cannot_authorize_an_edit_even_before_the_timer_runs() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let edit = t.edit();
    let actor = tools.clone();
    let write = tokio::spawn(async move { actor.desk(&edit).await });
    let old = t.waiting().await;
    t.studio.remote.sleep_through_ask(&old);
    assert!(t.answer(&old, DeskAnswer::Once).is_err());
    assert!(write.await.unwrap().is_err());
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    // A card nobody answered counts as a no for the next minute.
    t.studio.remote.a_minute_later();
    let read = t.read();
    let fresh = tokio::spawn(async move { tools.desk(&read).await });
    let question = t.waiting().await;
    t.answer(&question, DeskAnswer::Once).unwrap();
    assert!(fresh.await.unwrap().unwrap().contains(".padding(8)"));
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "wall clock trial with two live desks and no destination UI for 15 minutes"]
async fn unattended_desk_expires_the_question_and_stays_connected_for_fifteen_minutes() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let edit = t.edit();
    let actor = tools.clone();
    let start = tokio::time::Instant::now();
    let request = tokio::spawn(async move { actor.desk(&edit).await });
    let question = t.waiting().await;
    assert!(request.await.unwrap().is_err());
    // The card waits five minutes for a person who may be away.
    assert!(start.elapsed() >= Duration::from_secs(299));
    assert!(t.answer(&question, DeskAnswer::Once).is_err());
    eprintln!("Unanswered approval expired after {:?}", start.elapsed());
    tokio::time::sleep_until(start + Duration::from_mins(15)).await;
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    assert!(t.answer(&question, DeskAnswer::Once).is_err());
    let ask = t.read();
    let request = tokio::spawn(async move { tools.desk(&ask).await });
    let fresh = t.waiting().await;
    assert_ne!(fresh, question);
    t.answer(&fresh, DeskAnswer::Once).unwrap();
    assert!(request.await.unwrap().unwrap().contains(".padding(8)"));
    assert!(!t.studio.room.has_session("ada"));
    t.home.room.cancel("bob").unwrap();
    eprintln!("Fresh decision at {:?}", start.elapsed());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_beta_four_roster_still_works_but_never_offers_new_tools() {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let links = t.home.room.links();
    let studio = id(&t.studio);
    let before = links.roster(&studio).unwrap();
    // Same signed member, same channel. A Beta 4 roster advertises
    // membership and inbox delivery but no remote resource protocols.
    let legacy = [
        "asides",
        linked::INBOX,
        linked::COMMS,
        linked::DIALS_BACK,
        linked::MEMBERS,
    ];
    links.set_roster(
        &studio,
        before,
        legacy.into_iter().map(str::to_string).collect(),
        Some(crate::contract::LinkSide::On),
    );
    assert!(knows_on(&t.home, &studio, "Ada"));
    assert_eq!(links.takes(&studio, linked::DESK_MCP), Some(false));
    let list = tools.desk(&json!({"tool":"list"})).await.unwrap();
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(
        (&list["desks"][0]["canWork"], &list["desks"][0]["why"]),
        (&json!(false), &json!("It needs a Hotline update."))
    );
    assert!(tools.desk(&t.edit()).await.is_err());
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    assert_eq!(links.takes(&studio, linked::INBOX), Some(true));
    t.home.room.cancel("bob").unwrap();
}

/// Start the unoccupied server before the person's laptop. Move the
/// teammate, then use the old Home as a project host and a compute host.
/// Neither capability should follow the appointment on its own.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn the_new_home_works_on_the_old_desk_and_uses_its_computer_only_by_fresh_consent() {
    use super::super::{compute, home};

    let gate = Arc::new(Semaphore::new(0));
    let model = Fake::new(answers("Bob").gated(gate.clone()));
    let server = serve_with(
        tempfile::tempdir().unwrap(),
        Arc::new(MemoryStore::default()),
        loopback(),
        model.clone(),
    )
    .await;
    let studio = desk("bob", "Bob").await;
    crate::spaces::ensure(&studio.log).unwrap();
    studio.remote.found_members().unwrap();
    linked_by(&studio, &server).await;
    until("the empty server can be Home", || {
        studio
            .remote
            .home_status()
            .is_ok_and(|s| s.servers.len() == 1)
            && knows_on(&server, &id(&studio), "Bob")
    })
    .await;
    let target = studio.remote.home_status().unwrap().servers.remove(0);
    let plan = home::staged(&studio, &server, target).await;
    studio.remote.finish_home(&plan.id, true).await.unwrap();
    until(
        "Bob appears back on the laptop as a remote teammate",
        || knows_on(&studio, &id(&server), "Bob"),
    )
    .await;
    assert!(studio.room.start("bob").await.is_err());
    let project = tempfile::Builder::new().prefix("Studio").tempdir().unwrap();
    fs::write(project.path().join(FILE), ".padding(8)").unwrap();
    let window = Some(studio.remote.answering());
    let t = Trial {
        studio,
        home: server,
        model,
        gate,
        project,
        window,
    };
    // A teammate arrives at its new Home with Whole machine off. The
    // person turns it on there, so it may work anywhere on the laptop.
    let mut bob = crate::room::roster(&t.home.log)
        .into_iter()
        .find(|persona| persona.id == "bob")
        .unwrap();
    assert_eq!(bob.reach, None);
    bob.reach = Some(crate::contract::Reach::Machine);
    crate::room::append_persona(&t.home.log, &bob).unwrap();
    // Moving the teammate allowed nothing: the laptop still asks.
    t.studio.remote.set_work_home(t.project.path());
    assert_eq!(t.studio.remote.work_here(None), Ok(DeskMode::Ask));
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let edit = t.edit();
    let request = tokio::spawn(async move { tools.desk(&edit).await });
    let question = t.waiting().await;
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    t.answer(&question, DeskAnswer::Once).unwrap();
    request.await.unwrap().unwrap();
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(16)"
    );
    assert!(!t.studio.room.has_session("bob"));
    t.gate.add_permits(10);
    until("the server finished", || {
        t.home.room.desk_turn("bob").is_err()
    })
    .await;
    t.allow(DeskMode::Never);

    let runtime = compute::fake(&t.studio).await;
    // Chosen by hand: Automatic keeps a computer on the desk it lives on.
    let studio = t
        .home
        .remote
        .member_pin(&t.studio.remote.status_desktop_id());
    let (bob, work) = compute::configure(&t.home, &plan.root, Some(studio)).await;
    assert_eq!(bob.id, "bob");
    assert!(t.home.remote.computer_route(&bob, &work).await.is_err());
    t.studio.remote.offer_space(&plan.root, true).await.unwrap();
    let route = t.home.remote.computer_route(&bob, &work).await.unwrap();
    assert!(compute::list(&route).await.unwrap().contains("tools"));
    // Offering the computer to the Space is not the setting for teammates.
    assert_eq!(t.studio.remote.work_here(None), Ok(DeskMode::Never));
    t.studio
        .remote
        .offer_space(&plan.root, false)
        .await
        .unwrap();
    assert!(compute::list(&route).await.is_err());
    runtime.abort();
}

#[tokio::test]
async fn new_asks_wait_behind_the_card_already_being_read() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let mut calls = Vec::new();
    for i in 0..4 {
        fs::write(t.project.path().join(format!("view-{i}.swift")), "view").unwrap();
        let tools = tools.clone();
        let mut input = t.read();
        input["path"] = json!(format!("view-{i}.swift"));
        calls.push(tokio::spawn(async move { tools.desk(&input).await }));
        until("the ask joined the card", || {
            t.cards()
                .first()
                .is_some_and(|card| card.more as usize == i)
        })
        .await;
        // One card for the teammate, and it stays the first thing asked.
        let cards = t.cards();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].text, "view-0.swift");
    }
    // Nothing that waits is listed as running.
    assert_eq!(t.studio.remote.desk_access().unwrap().active, []);
    let mut calls = calls.into_iter();
    // Allow once lets through the one shown, and the next is shown in turn.
    for i in 0..2 {
        let card = t.card().await;
        assert_eq!(
            (card.text.clone(), card.more as usize),
            (format!("view-{i}.swift"), 3 - i)
        );
        t.answer(&card.id, DeskAnswer::Once).unwrap();
        assert!(calls.next().unwrap().await.unwrap().is_ok());
    }
    // Deny answers everything still waiting behind the card.
    let card = t.card().await;
    assert_eq!((card.text.as_str(), card.more), ("view-2.swift", 1));
    t.answer(&card.id, DeskAnswer::Deny).unwrap();
    for call in calls {
        assert!(call.await.unwrap().is_err());
    }
    assert_eq!(t.cards(), []);
    t.home.room.cancel("bob").unwrap();
}
