//! A laptop and a headless server move a real signed Space over their sealed link.
use super::*;
use crate::contract::{HomePhase, HomePlan, HostPin, ScheduleKind};
use crate::log::StreamId;
use crate::session::{Brief, now_ms};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
fn desktop(server: &Linked) -> Phone {
    let device = server
        .remote
        .devices()
        .into_iter()
        .find(|d| d.kind == Some(PairKind::Desktop))
        .unwrap();
    let public = URL_SAFE_NO_PAD.decode(device.public_key.unwrap()).unwrap();
    server.remote.authenticate_v2(&public).unwrap()
}

async fn permit(server: &Linked, plan: &HomePlan) -> String {
    desktop(server)
        .allow_home(plan.clone())
        .await
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}

fn has_ada(desk: &Linked) -> bool {
    crate::room::roster(&desk.log).iter().any(|p| p.id == "ada")
}

fn tape() -> StreamId {
    StreamId::Tape("ada".into())
}

fn history(laptop: &Linked) {
    for event in [
        json!({"kind":"user","id":"user-1","ts":1,"text":"Keep the sky blue.","attachments":[{"path":"/private/secret"}]}),
        json!({"kind":"agent","id":"agent-1","ts":2,"text":"Of course.","sessionId":"raw-agent-session"}),
        json!({"kind":"chapter","id":"chapter-1","ts":3,"title":"The sky","note":"Use the blue.","sessionId":"raw-provider-session"}),
    ] {
        laptop.log.append(&tape(), &event).unwrap();
    }
    // Keep this loop current through the test. A background sweep may
    // legitimately change old loops, invalidating the reviewed digest.
    let now = now_ms();
    laptop.log.append(&StreamId::Loops("ada".into()), &json!({"kind":"open_loop","id":"loop-1","key":"sky","summary":"Check the blue.","state":"active","source":"chapter","createdAt":now,"updatedAt":now,"ts":now})).unwrap();
}

pub(super) async fn staged(laptop: &Linked, server: &Linked, target: HostPin) -> HomePlan {
    let people = |desk: &Linked| {
        crate::room::roster(&desk.log)
            .into_iter()
            .map(|p| p.id)
            .collect::<Vec<_>>()
    };
    let before = (people(laptop), people(server));
    assert!(before.0.iter().all(|id| !before.1.contains(id)));
    let plan = laptop.remote.preview_home(target).await.unwrap();
    let token = permit(server, &plan).await;
    let ready = laptop
        .remote
        .prepare_home(plan.clone(), token)
        .await
        .unwrap();
    assert_eq!(ready.phase, HomePhase::Ready);
    assert_eq!(
        (people(laptop), people(server)),
        before,
        "a prepared copy has no effect on either roster"
    );
    plan
}

#[tokio::test]
async fn a_signed_move_keeps_identity_text_and_memory_but_no_local_grants() {
    let (laptop, server, _, target, root) = super::fixture::pair().await;
    history(&laptop);
    let old = crate::room::roster(&laptop.log).remove(0);
    let plan = staged(&laptop, &server, target).await;
    assert_eq!(plan.root, root);
    assert_eq!(plan.teammates, ["Ada"]);
    assert_eq!((plan.messages, plan.memories), (2, 2));
    let moved = laptop.remote.finish_home(&plan.id, true).await.unwrap();
    assert_eq!(moved.phase, HomePhase::Moved);
    assert_eq!(moved.home, Some(id(&server)));
    let active = server.remote.home_status().unwrap();
    assert_eq!(active.home, moved.home);
    assert_eq!(
        server.remote.space_computers().await.unwrap().home,
        moved.home
    );
    for (desk, status) in [(&laptop, moved), (&server, active)] {
        let file = status.backup.unwrap();
        let path = std::path::Path::new(&file);
        crate::backup::inspect(desk.root.path(), path).unwrap();
        assert!(
            crate::backup::stage(&desk.log, path, None)
                .err()
                .unwrap()
                .contains("after its latest move")
        );
    }
    assert!(!has_ada(&laptop));
    assert!(crate::room::append_persona(&laptop.log, &old).is_err());
    assert!(
        laptop
            .log
            .append(&tape(), &json!({"id":"oops","kind":"agent","text":"stale"}))
            .is_err()
    );
    let ada = crate::room::roster(&server.log)
        .into_iter()
        .find(|p| p.id == "ada")
        .unwrap();
    assert_eq!(ada.name, "Ada");
    assert_ne!(ada.reach, Some(crate::contract::Reach::Machine));
    assert_ne!(ada.cwd, old.cwd);
    assert!(ada.computer.is_none());
    assert!(ada.folders.as_ref().is_none_or(Vec::is_empty));
    let messages = server.log.load(&tape());
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0]["id"], "user-1");
    assert!(
        messages[0]["text"]
            .as_str()
            .unwrap()
            .contains("Keep the sky blue.")
    );
    assert!(!format!("{messages:?}").contains("secret"));
    assert!(!format!("{messages:?}").contains("raw-"));
    assert_eq!(messages[2]["note"], "Use the blue.");
    assert_eq!(
        crate::store::loops::of(&server.log, "ada")[0].summary,
        "Check the blue."
    );
    laptop.remote.finish_home(&plan.id, true).await.unwrap();
    assert_eq!(messages, server.log.load(&tape()));
}

/// An archived teammate does not hold a move: it travels with the team and
/// arrives archived, with the stamp it had, its conversation and its memory,
/// and on neither desk's roster. A question it left waiting cannot be
/// answered while it is archived, so that does not hold the move either,
/// and like every card it stays behind.
#[tokio::test]
async fn an_archived_teammate_moves_home_and_arrives_archived() {
    let (laptop, server, _, target, _root) = super::fixture::pair().await;
    history(&laptop);
    laptop
        .log
        .append(
            &tape(),
            &json!({"kind":"human_action","id":"human:q1","ts":4,"actionId":"q1","reason":"Blue or green?","question":true,"status":"pending"}),
        )
        .unwrap();
    assert_ne!(laptop.log.live_cards(&tape()).len(), 0);
    let mut ada = crate::room::roster(&laptop.log).remove(0);
    ada.archived_at = Some(1_700_000_000_000);
    crate::room::append_persona(&laptop.log, &ada).unwrap();
    assert!(!has_ada(&laptop));

    let plan = laptop.remote.preview_home(target).await.unwrap();
    assert_eq!(plan.teammates, ["Ada"]);
    let token = permit(&server, &plan).await;
    laptop
        .remote
        .prepare_home(plan.clone(), token)
        .await
        .unwrap();
    let moved = laptop.remote.finish_home(&plan.id, true).await.unwrap();
    assert_eq!(moved.phase, HomePhase::Moved);

    assert!(!has_ada(&server), "it arrived on the team");
    let kept = crate::room::archived(&server.log);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, "ada");
    assert_eq!(kept[0].archived_at, Some(1_700_000_000_000));
    let messages = server.log.load(&tape());
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert_eq!(server.log.live_cards(&tape()).len(), 0);
    assert_eq!(
        crate::store::loops::of(&server.log, "ada")[0].summary,
        "Check the blue."
    );
    assert_eq!(crate::room::archived(&laptop.log).len(), 0);
}

#[tokio::test]
async fn cancellation_and_a_changed_snapshot_never_retire_the_laptop() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let plan = staged(&laptop, &server, target.clone()).await;
    history(&laptop);
    assert!(laptop.remote.finish_home(&plan.id, true).await.is_err());
    assert!(has_ada(&laptop) && !has_ada(&server));
    assert_eq!(server.log.load(&tape()), [] as [serde_json::Value; 0]);
    let cancelled = laptop.remote.cancel_home(&plan.id).await.unwrap();
    assert_eq!(cancelled.phase, HomePhase::Original);
    assert!(laptop.remote.finish_home(&plan.id, true).await.is_err());
    let fresh = staged(&laptop, &server, target).await;
    assert_ne!(plan.digest, fresh.digest);
    laptop.remote.cancel_home(&fresh.id).await.unwrap();
    assert!(has_ada(&laptop) && !has_ada(&server));
}

#[tokio::test]
async fn a_replayed_or_cancelled_owner_ticket_and_a_foreign_root_cannot_stage() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let plan = laptop.remote.preview_home(target).await.unwrap();
    let mut wrong = plan.clone();
    wrong.root.push('!');
    assert!(desktop(&server).allow_home(wrong).await.is_err());
    let owner = desktop(&server).pairing_cancel();
    let token = permit(&server, &plan).await;
    owner.cancel();
    assert!(
        laptop
            .remote
            .prepare_home(plan.clone(), token.clone())
            .await
            .is_err()
    );
    laptop.remote.cancel_home(&plan.id).await.unwrap();
    assert!(
        laptop
            .remote
            .prepare_home(plan.clone(), token)
            .await
            .is_err()
    );
    assert!(has_ada(&laptop) && !has_ada(&server));
}

#[tokio::test]
async fn a_server_asleep_through_the_upload_window_needs_a_fresh_ticket() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let plan = laptop.remote.preview_home(target.clone()).await.unwrap();
    let expired = permit(&server, &plan).await;
    server.remote.sleep_through_upload();
    assert!(
        laptop
            .remote
            .prepare_home(plan.clone(), expired)
            .await
            .is_err()
    );
    assert!(has_ada(&laptop) && !has_ada(&server));
    laptop.remote.cancel_home(&plan.id).await.unwrap();
    let fresh = staged(&laptop, &server, target).await;
    laptop.remote.cancel_home(&fresh.id).await.unwrap();
    assert!(has_ada(&laptop) && !has_ada(&server));
}

#[tokio::test]
async fn server_collisions_leave_both_people_untouched() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let mut other = persona("ada");
    other.name = "Already here".into();
    enrol(&server.log, &other);
    let plan = laptop.remote.preview_home(target).await.unwrap();
    let token = permit(&server, &plan).await;
    assert!(
        laptop
            .remote
            .prepare_home(plan.clone(), token)
            .await
            .is_err()
    );
    assert!(has_ada(&laptop));
    assert!(
        crate::room::roster(&server.log)
            .iter()
            .any(|p| p.name == "Already here")
    );
    assert!(laptop.remote.finish_home(&plan.id, true).await.is_err());
}

#[tokio::test]
async fn cold_restart_between_retirement_and_acceptance_fires_one_reminder() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let old = crate::room::roster(&laptop.log).remove(0);
    let (from, to) = (id(&laptop), id(&server));
    let job = laptop
        .room
        .schedule_create(
            "ada",
            Brief::job(
                ScheduleKind::Schedule,
                Some(now_ms() + 6000),
                None,
                None,
                None,
                "Only one post.",
                false,
            )
            .unwrap(),
            true,
        )
        .unwrap();
    let plan = staged(&laptop, &server, target).await;
    assert_eq!(plan.schedules, 1);
    // The wire must enforce this even for a client that omits the switch.
    let error =
        super::fixture::owner_command(&laptop, "spaces.finishHome", json!({"transfer":plan.id}))
            .await
            .unwrap_err();
    assert!(error.contains("background work"), "{error}");
    assert!(has_ada(&laptop) && !has_ada(&server));
    assert_eq!(laptop.room.schedule_list()[0].id, job.id);
    assert_eq!(laptop.remote.home_status().unwrap().phase, HomePhase::Ready);
    laptop.remote.retire_for_trial(&plan.id).await.unwrap();
    assert!(!has_ada(&laptop) && !has_ada(&server));
    assert_eq!(
        laptop.remote.home_status().unwrap().phase,
        HomePhase::Committed
    );
    assert!(laptop.remote.cancel_home(&plan.id).await.is_err());
    let sleeping = put_to_sleep(laptop, &[&to]).await;
    let laptop = sleeping.wake().await;
    until("staged server reappears", || knows_on(&laptop, &to, "Bob")).await;
    assert!(!has_ada(&laptop) && !has_ada(&server));
    assert!(crate::room::append_persona(&laptop.log, &old).is_err());
    laptop.remote.finish_home(&plan.id, false).await.unwrap();
    assert!(!has_ada(&laptop) && has_ada(&server));
    assert_eq!(
        laptop.room.schedule_list(),
        [] as [hotline_contract::ScheduledJob; 0]
    );
    assert_eq!(server.room.schedule_list()[0].id, job.id);
    laptop.remote.finish_home(&plan.id, true).await.unwrap();
    let server = put_to_sleep(server, &[&from]).await.wake_server().await;
    assert!(has_ada(&server));
    assert_eq!(server.remote.home_status().unwrap().home, Some(to));
    let posts = |d: &Linked| {
        d.log
            .load(&tape())
            .iter()
            .filter(|e| e["scheduled"]["jobId"] == job.id)
            .count()
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while posts(&server) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!((posts(&laptop), posts(&server)), (0, 1));
}

#[tokio::test]
async fn revoked_desktop_approval_blocks_retirement_and_allows_discard() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let plan = staged(&laptop, &server, target).await;
    let grant = desktop(&server);
    server.remote.revoke(&grant.id).unwrap();
    assert!(laptop.remote.finish_home(&plan.id, true).await.is_err());
    assert!(has_ada(&laptop) && !has_ada(&server));
    laptop.remote.cancel_home(&plan.id).await.unwrap();
}

#[tokio::test]
async fn a_pair_transcript_is_carried_without_its_private_driver_log() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let mut other = persona("pip");
    other.name = "Pip".to_string();
    enrol(&laptop.log, &other);
    let key = crate::paths::thread_key("ada", "pip").unwrap();
    crate::log::thread::ensure(laptop.root.path(), &key).unwrap();
    let stream = StreamId::Pair(key);
    laptop
        .log
        .append(
            &stream,
            &json!({"kind":"agent","id":"pair-1","ts":1,"text":"Blue birds","sessionId":"private"}),
        )
        .unwrap();
    let plan = staged(&laptop, &server, target).await;
    assert_eq!(plan.teammates.len(), 2);
    laptop.remote.finish_home(&plan.id, true).await.unwrap();
    let pair = server.log.load(&stream);
    assert_eq!(pair[0]["text"], "Blue birds");
    assert!(pair[0].get("sessionId").is_none());
    let path = server.root.path().join("safe-after.hotlinebackup");
    crate::backup::write_backup(&server.log, &path, true).unwrap();
    crate::backup::stage(&server.log, &path, None).unwrap();
}

#[tokio::test]
async fn an_unreadable_schedule_never_becomes_an_empty_schedule_list() {
    let (laptop, _server, _, target, _) = super::fixture::pair().await;
    laptop
        .log
        .append(
            &StreamId::Room,
            &json!({"kind":"schedule","id":"invalid","personaId":"ada"}),
        )
        .unwrap();
    assert!(laptop.remote.preview_home(target).await.is_err());
    assert!(has_ada(&laptop));
}

async fn wire_reply(conn: &mut client::Connection, frame: &Value) -> Value {
    let n = frame["id"].as_i64().unwrap();
    conn.send(Message::text(frame.to_string())).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(8), answered(conn, n))
        .await
        .unwrap()
        .unwrap()
}

async fn snapshot(conn: &mut client::Connection, n: i64, sub: Value) -> Vec<Value> {
    let reply = wire_reply(conn, &json!({"id":n,"sub":sub})).await;
    assert_eq!(reply["ok"], true, "{reply}");
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        while let Some(Ok(message)) = conn.next().await {
            if let Message::Text(text) = message
                && let Ok(frame) = serde_json::from_str::<Value>(&text)
                && let Some(data) = frame["snapshot"].as_array()
            {
                return data.clone();
            }
        }
        panic!("No snapshot on the authenticated connection")
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_space_pairing_follows_the_same_id_to_the_new_server_without_repairing() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    history(&laptop);
    let space = crate::spaces::ensure(&laptop.log).unwrap();
    let pair = laptop
        .remote
        .space_phone(space.id, "local", vec![])
        .unwrap();
    let (phone, public) = sealed::keypair().unwrap();
    let claim = json!({"secret":pair.payload.secret,"name":"One phone"});
    client::claim_as(&pair.payload, &phone, &claim)
        .await
        .unwrap();
    let key = URL_SAFE_NO_PAD.encode(public);
    until("the server knows the phone key", || {
        server.remote.member(&key).is_some()
    })
    .await;
    let mut mobile = client::open_as(&link_door(&laptop), &phone).await.unwrap();
    let history = snapshot(&mut mobile, 1, json!({"tape":"ada"})).await;
    assert!(history.iter().any(|e| e["id"] == "user-1"));
    let mut observer = client::open_as(&link_door(&server), &phone).await.unwrap();
    let source = crate::remote::relay::paired(laptop.root.path())
        .into_iter()
        .find(|d| d.desk_id == id(&server))
        .unwrap();
    let mut window = client::Client::new(laptop.store.clone())
        .open(&source, None)
        .await
        .unwrap();
    let plan =
        super::fixture::owner_command(&laptop, "spaces.previewHome", json!({"target":target}))
            .await
            .unwrap();
    let approval = json!({"id":2,"cmd":"spaces.allowHome","params":{"plan":plan}});
    assert_eq!(wire_reply(&mut observer, &approval).await["ok"], false);
    assert_eq!(
        wire_reply(
            &mut mobile,
            &json!({"id":3,"cmd":"spaces.finishHome","params":{"transfer":plan["id"]}})
        )
        .await["ok"],
        false
    );
    let ticket = wire_reply(&mut window, &approval).await;
    assert_eq!(ticket["ok"], true);
    let ready = super::fixture::owner_command(
        &laptop,
        "spaces.prepareHome",
        json!({"plan":plan,"permit":ticket["result"]}),
    )
    .await
    .unwrap();
    assert_eq!(ready["phase"], "ready");
    let route = json!({"id":21,"cmd":"spaces.chatMove","params":{"personaId":"ada"}});
    assert!(wire_reply(&mut mobile, &route).await["result"].is_null());
    assert!(wire_reply(&mut observer, &route).await["result"].is_null());
    assert_eq!(wire_reply(&mut window, &approval).await["result"], "staged");
    let moved = super::fixture::owner_command(
        &laptop,
        "spaces.finishHome",
        json!({"transfer":plan["id"], "resumeBackground":true}),
    )
    .await
    .unwrap();
    assert_eq!(moved["phase"], "moved");
    let route = json!({"id":22,"cmd":"spaces.chatMove","params":{"personaId":"ada"}});
    let left = wire_reply(&mut mobile, &route).await;
    let right = wire_reply(&mut observer, &route).await;
    assert_eq!(left["ok"], true);
    assert_eq!(left["result"], right["result"]);
    let proof = &left["result"];
    assert_eq!(proof["transfer"], plan["id"]);
    assert_eq!(proof["fromKey"], desk_key(&laptop));
    assert_eq!(proof["toKey"], desk_key(&server));
    assert_eq!(proof["from"], id(&laptop));
    assert_eq!(proof["to"], id(&server));
    assert_eq!(proof["personaId"], "ada");
    assert_eq!(proof.as_object().unwrap().len(), 8);
    assert!(server.remote.chat_move("bob").await.is_none());
    let after = snapshot(&mut observer, 4, json!({"tape":"ada"})).await;
    assert!(after.iter().any(|e| {
        e["id"] == "user-1"
            && e["text"]
                .as_str()
                .is_some_and(|s| s.contains("Keep the sky blue."))
    }));
    drop((mobile, observer, window));
    let mut mobile = client::open_as(&link_door(&laptop), &phone).await.unwrap();
    let mut observer = client::open_as(&link_door(&server), &phone).await.unwrap();
    let present = |events: &[Value]| {
        events
            .iter()
            .any(|e| e["id"] == "ada" && e["kind"] == "persona" && e["deleted"] != true)
    };
    assert!(!present(&snapshot(&mut mobile, 5, json!("room")).await));
    assert!(present(&snapshot(&mut observer, 6, json!("room")).await));
    assert_eq!(
        wire_reply(
            &mut mobile,
            &json!({"id":7,"cmd":"session.start","params":{"personaId":"ada"}})
        )
        .await["ok"],
        false
    );
}

#[tokio::test]
async fn the_third_desk_gets_only_the_appointment_and_never_elects_itself() {
    let (laptop, server, peer) = studio_and_two_servers().await;
    history(&laptop);
    let home = id(&server);
    let target = laptop
        .remote
        .home_status()
        .unwrap()
        .servers
        .into_iter()
        .find(|s| s.desk == home)
        .unwrap();
    let plan = staged(&laptop, &server, target).await;
    assert_eq!(peer.remote.home_status().unwrap().home, Some(id(&laptop)));
    laptop.remote.finish_home(&plan.id, true).await.unwrap();
    until("third desk hears the co-signed appointment", || {
        peer.remote.home_status().unwrap().home.as_ref() == Some(&home)
    })
    .await;
    assert!(peer.remote.chat_move("ada").await.is_none());
    let row = peer.remote.home_status().unwrap();
    assert_eq!(row.phase, HomePhase::Moved);
    assert!(row.plan.is_none() && row.backup.is_none());
    assert!(peer.log.load(&tape()).is_empty() && !has_ada(&peer));
    let p = id(&peer);
    let source = id(&laptop);
    let sleeping = put_to_sleep(server, &[&source, &p]).await;
    until("Home disconnects", || !knows_on(&peer, &home, "Bob")).await;
    assert_eq!(
        peer.remote.home_status().unwrap().home.as_ref(),
        Some(&home)
    );
    assert!(peer.remote.preview_home(plan.to).await.is_err());
    let server = sleeping.wake_server().await;
    until("same identity appears on the new server", || {
        knows_on(&peer, &id(&server), "Ada")
    })
    .await;
}

#[tokio::test]
async fn an_interrupted_import_finishes_the_exact_prefix_then_replays_only_the_receipt() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    history(&laptop);
    let plan = staged(&laptop, &server, target).await;
    let (old, new) = (id(&laptop), id(&server));
    server
        .remote
        .home
        .cut_install
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(laptop.remote.finish_home(&plan.id, true).await.is_err());
    assert!(!has_ada(&laptop) && !has_ada(&server));
    assert_eq!(server.log.load(&tape()).len(), 1);
    assert!(
        server
            .log
            .append(&tape(), &json!({"id":"bad","kind":"user","text":"race"}))
            .is_err()
    );
    assert!(server.room.start("ada").await.is_err());
    let server = put_to_sleep(server, &[&old]).await.wake_server().await;
    assert!(has_ada(&server));
    assert!(!has_ada(&laptop));
    let after = server.log.load(&tape());
    assert_eq!(after.len(), 3);
    let hits = crate::store::search::search(server.root.path(), "ada", "sky", None).unwrap();
    assert!(
        hits["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["eventId"] == "user-1")
    );
    until("source finds the committed new Home", || {
        knows_on(&laptop, &new, "Ada")
    })
    .await;
    laptop.remote.finish_home(&plan.id, true).await.unwrap();
    assert_eq!(after, server.log.load(&tape()));
    assert_eq!(server.remote.home_status().unwrap().home, Some(new));
    assert_eq!(laptop.remote.home_status().unwrap().phase, HomePhase::Moved);
}

#[tokio::test]
async fn incoming_work_cannot_be_left_behind_unnoticed() {
    let (laptop, _server, _, target, _) = super::fixture::pair().await;
    laptop
        .log
        .append(
            &StreamId::Inbox("ada".into()),
            &json!({"kind":"inbox_item","id":"inbox-1","ts":1,"state":"new"}),
        )
        .unwrap();
    assert!(laptop.remote.preview_home(target).await.is_err());
    assert!(has_ada(&laptop));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_missing_appointment_cannot_promote_the_retired_home() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let plan = staged(&laptop, &server, target).await;
    laptop.remote.finish_home(&plan.id, true).await.unwrap();
    for desk in [&laptop, &server] {
        let receipt = desk.root.path().join("space-home.json");
        std::fs::rename(&receipt, desk.root.path().join("missing-proof")).unwrap();
        assert!(desk.remote.chat_move("ada").await.is_none());
        let status = desk.remote.home_status().unwrap();
        assert_eq!(status.phase, HomePhase::Unavailable);
        assert!(status.home.is_none() && status.servers.is_empty());
        let placement = desk.remote.space_computers().await.unwrap();
        assert!(placement.home.is_none());
    }
    assert!(!has_ada(&laptop) && has_ada(&server));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recreated_persona_cannot_inherit_a_chat_move() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let plan = staged(&laptop, &server, target).await;
    laptop.remote.finish_home(&plan.id, true).await.unwrap();
    let mut arrived = crate::room::roster(&server.log)
        .into_iter()
        .find(|p| p.id == "ada")
        .unwrap();
    assert!(server.remote.chat_move("ada").await.is_some());
    arrived.name = "Ada edited".into();
    crate::room::append_persona(&server.log, &arrived).unwrap();
    assert!(server.remote.chat_move("ada").await.is_none());
    server
        .log
        .append(
            &StreamId::Room,
            &json!({"kind":"persona", "id":"ada", "deleted":true}),
        )
        .unwrap();
    assert!(server.remote.chat_move("ada").await.is_none());
    crate::room::append_persona(&server.log, &arrived).unwrap();
    assert!(server.remote.chat_move("ada").await.is_none());
}

#[tokio::test]
async fn a_server_installed_first_can_be_home_without_importing_any_people() {
    let server = server("sol", "Sol").await;
    let laptop = super::super::open(
        tempfile::tempdir().unwrap(),
        Arc::new(MemoryStore::default()),
    )
    .await;
    crate::spaces::ensure(&laptop.log).unwrap();
    laptop.remote.found_members().unwrap();
    linked_by(&laptop, &server).await;
    until("the laptop recognizes its own server", || {
        laptop
            .remote
            .home_status()
            .is_ok_and(|s| s.servers.len() == 1)
            && knows_on(&laptop, &id(&server), "Sol")
    })
    .await;
    let pin = laptop.remote.home_status().unwrap().servers.remove(0);
    let plan = staged(&laptop, &server, pin).await;
    assert_eq!(plan.teammates, [] as [String; 0]);
    assert_eq!(plan.messages, 0);
    let finished = laptop.remote.finish_home(&plan.id, false).await.unwrap();
    assert_eq!(finished.phase, HomePhase::Moved);
    assert_eq!(finished.home, Some(id(&server)));
    assert_eq!(server.remote.home_status().unwrap().home, finished.home);
    assert_eq!(
        crate::room::roster(&laptop.log),
        [] as [crate::contract::Persona; 0]
    );
    assert_eq!(
        crate::room::roster(&server.log)
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["sol"]
    );
}

#[tokio::test]
async fn an_owner_can_prepare_during_a_roster_gap_but_a_revoked_owner_cannot() {
    let (laptop, server, _, target, _) = super::fixture::pair().await;
    let plan = laptop.remote.preview_home(target).await.unwrap();
    let links = server.room.links();
    let peer = id(&laptop);
    let features = || linked::FEATURES.iter().map(ToString::to_string).collect();
    let hide = || {
        links.set_roster(&peer, Vec::new(), features(), None);
    };
    let show = || {
        links.set_roster(
            &peer,
            Vec::new(),
            features(),
            Some(crate::contract::LinkSide::On),
        );
    };
    hide();
    let owner = desktop(&server);
    let mut first = std::pin::pin!(owner.allow_home(plan.clone()));
    assert!(futures_util::poll!(&mut first).is_pending());
    show();
    assert!(first.await.unwrap().as_str().is_some_and(|s| s.len() == 64));

    hide();
    let mut second = std::pin::pin!(owner.allow_home(plan));
    assert!(futures_util::poll!(&mut second).is_pending());
    owner.pairing_cancel().cancel();
    show();
    assert!(second.await.is_err());
    assert!(has_ada(&laptop) && !has_ada(&server));
}

mod moves;
