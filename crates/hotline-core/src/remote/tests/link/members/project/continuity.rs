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
