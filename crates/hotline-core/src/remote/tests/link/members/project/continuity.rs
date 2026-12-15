//! Closing the destination desk or leaving a local request unattended
//! never blocks chat, switches to the local checkout or queues an edit.
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_can_start_offline_and_discover_the_same_grant_after_wake() {
    let mut t = Trial::new().await;
    let grant = t.allow(DeskPolicy::Always, true);
    let host = id(&t.studio);
    let peer = id(&t.home);
    let change = t.edit(&grant);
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
    let list = json!({"action":"list"});
    let before = tools.call("use_desk", &list).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&before).unwrap()["desks"],
        json!([])
    );
    assert!(tools.call("use_desk", &change).await.is_err());
    t.studio = sleeping.wake().await;
    until("both desks recognize each other after wake", || {
        knows_on(&t.studio, &peer, "Bob") && knows_on(&t.home, &host, "Ada")
    })
    .await;
    let available = tools.call("use_desk", &list).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&available).unwrap()["desks"][0]["grant"],
        grant.id
    );
    assert!(
        tools
            .call("use_desk", &t.read(&grant))
            .await
            .unwrap()
            .contains(".padding(8)")
    );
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
    let grant = t.allow(DeskPolicy::Ask, true);
    let tools = t.begin().await;
    let edit = t.edit(&grant);
    let actor = tools.clone();
    let write = tokio::spawn(async move { actor.call("use_desk", &edit).await });
    let old = t.waiting().await;
    t.studio.remote.sleep_through_decision(&old);
    assert!(t.studio.remote.decide_project(&old, true).is_err());
    assert!(write.await.unwrap().is_err());
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    let read = t.read(&grant);
    let fresh = tokio::spawn(async move { tools.call("use_desk", &read).await });
    let question = t.waiting().await;
    t.studio.remote.decide_project(&question, true).unwrap();
    assert!(fresh.await.unwrap().unwrap().contains(".padding(8)"));
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "wall clock trial with two live desks and no destination UI for 15 minutes"]
async fn unattended_desk_expires_the_question_and_stays_connected_for_fifteen_minutes() {
    let t = Trial::new().await;
    let grant = t.allow(DeskPolicy::Ask, true);
    let tools = t.begin().await;
    let edit = t.edit(&grant);
    let actor = tools.clone();
    let start = tokio::time::Instant::now();
    let request = tokio::spawn(async move { actor.call("use_desk", &edit).await });
    let question = t.waiting().await;
    assert!(request.await.unwrap().is_err());
    assert!(start.elapsed() >= Duration::from_secs(59));
    assert!(t.studio.remote.decide_project(&question, true).is_err());
    eprintln!("Unanswered approval expired after {:?}", start.elapsed());
    tokio::time::sleep_until(start + Duration::from_mins(15)).await;
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    assert!(t.studio.remote.decide_project(&question, true).is_err());
    let ask = t.read(&grant);
    let request = tokio::spawn(async move { tools.call("use_desk", &ask).await });
    let fresh = t.waiting().await;
    assert_ne!(fresh, question);
    t.studio.remote.decide_project(&fresh, true).unwrap();
    assert!(request.await.unwrap().unwrap().contains(".padding(8)"));
    assert!(!t.studio.room.has_session("ada"));
    t.home.room.cancel("bob").unwrap();
    eprintln!("Fresh decision at {:?}", start.elapsed());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_beta_four_roster_still_works_but_never_offers_new_tools() {
    let t = Trial::new().await;
    let grant = t.allow(DeskPolicy::Always, true);
    let tools = t.begin().await;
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
    let list = tools
        .call("use_desk", &json!({"action":"list"}))
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&list).unwrap()["desks"],
        json!([])
    );
    assert!(tools.call("use_desk", &t.edit(&grant)).await.is_err());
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
async fn the_new_home_can_use_the_old_desks_project_and_computer_only_by_fresh_consent() {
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
        || {
            knows_on(&studio, &id(&server), "Bob")
                && studio
                    .remote
                    .desk_access()
                    .is_ok_and(|a| a.choices.iter().any(|c| c.persona_id == "bob"))
        },
    )
    .await;
    assert!(studio.room.start("bob").await.is_err());
    let project = tempfile::Builder::new().prefix("Studio").tempdir().unwrap();
    fs::write(project.path().join(FILE), ".padding(8)").unwrap();
    let t = Trial {
        studio,
        home: server,
        model,
        gate,
        project,
    };
    let tools = t.begin().await;
    let empty = tools
        .call("use_desk", &json!({"action":"list"}))
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&empty).unwrap()["desks"],
        json!([])
    );
    let grant = t.allow(DeskPolicy::Ask, true);
    let edit = t.edit(&grant);
    let request = tokio::spawn(async move { tools.call("use_desk", &edit).await });
    let question = t.waiting().await;
    t.studio.remote.decide_project(&question, true).unwrap();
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
    t.studio.remote.revoke_project(&grant.id).unwrap();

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
    assert_eq!(
        t.studio.remote.desk_access().unwrap().grants,
        [] as [DeskGrant; 0]
    );
    t.studio
        .remote
        .offer_space(&plan.root, false)
        .await
        .unwrap();
    assert!(compute::list(&route).await.is_err());
    runtime.abort();
}

#[tokio::test]
async fn new_questions_stay_behind_the_ones_already_being_reviewed() {
    let t = Trial::new().await;
    let grant = t.allow(DeskPolicy::Ask, true);
    let tools = t.begin().await;
    let watching = t.studio.remote.watch_access();
    let mut questions = Vec::new();
    let mut calls = Vec::new();
    for i in 0..4 {
        let tools = tools.clone();
        let mut input = t.read(&grant);
        input["path"] = json!(format!("view-{i}.swift"));
        calls.push(tokio::spawn(
            async move { tools.call("use_desk", &input).await },
        ));
        until("the local question appeared", || {
            watching.borrow().len() == i + 1
        })
        .await;
        let queue = watching.borrow().clone();
        assert_eq!(queue, t.studio.remote.desk_access().unwrap().active);
        assert_eq!(queue[i].path, format!("view-{i}.swift"));
        assert_eq!(&queue[..i], questions.as_slice());
        questions.push(queue[i].clone());
    }
    for q in questions {
        assert_eq!(watching.borrow().first(), Some(&q));
        t.studio.remote.decide_project(&q.id, false).unwrap();
        until("the answered question disappeared", || {
            !watching.borrow().iter().any(|op| op.id == q.id)
        })
        .await;
    }
    for call in calls {
        assert!(call.await.unwrap().is_err());
    }
    t.home.room.cancel("bob").unwrap();
}
