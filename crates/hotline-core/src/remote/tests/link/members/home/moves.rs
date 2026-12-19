//! One authenticated window controls three isolated desks.
use super::*;
use crate::contract::MoveAction;

async fn command(window: &Linked, here: &Linked, action: MoveAction) -> Result<Value, String> {
    if id(window) == id(here) {
        here.remote.move_teammates(action, None).await
    } else {
        desktop(here).move_teammates(action).await
    }
}

async fn review(window: &Linked, from: &Linked, to: &Linked, who: &str) -> HomePlan {
    let action = MoveAction::Review {
        desk: id(to),
        ids: vec![who.into()],
        resume: false,
    };
    serde_json::from_value(command(window, from, action).await.unwrap()).unwrap()
}

async fn consent(window: &Linked, to: &Linked, plan: &HomePlan) -> String {
    // Approval runs on the destination. After a restart the source can
    // already see it while the reverse roster is still in flight.
    let from = &plan.from.desk;
    until("the destination sees the source on the move link", || {
        let links = to.room.links();
        links.members_root(from).as_deref() == Some(plan.root.as_str())
            && links.theirs(from) == Some(crate::contract::LinkSide::On)
            && links.takes(from, linked::SPACE_HOME) == Some(true)
    })
    .await;
    command(
        window,
        to,
        MoveAction::Approve {
            plan: Box::new(plan.clone()),
        },
    )
    .await
    .unwrap()
    .as_str()
    .unwrap()
    .to_owned()
}

async fn send_one(window: &Linked, from: &Linked, to: &Linked, who: &str) -> String {
    let plan = review(window, from, to, who).await;
    let selection = plan.selection.as_ref().unwrap();
    assert_eq!(selection.ids, [who]);
    assert_eq!(selection.parents[0].is_some(), who != "ada");
    // The idle sweep may come round while the owner approves. It leaves
    // the reviewed teammate's memory as the plan has it, stale or not.
    from.room.sweep_persona_loops(who, now_ms());
    let permit = consent(window, to, &plan).await;
    let start = MoveAction::Start {
        plan: Box::new(plan),
        permit,
    };
    command(window, from, start.clone()).await.unwrap();
    assert!(command(window, from, start).await.is_err());
    assert!(crate::room::roster(&from.log).iter().all(|p| p.id != who));
    let new = crate::room::roster(&to.log)
        .into_iter()
        .find(|p| p.name == "Ada")
        .unwrap();
    assert_ne!(new.id, who);
    assert!(!new.background_work);
    assert_ne!(new.reach, Some(crate::contract::Reach::Machine));
    let tape = to
        .log
        .try_load_strict(&StreamId::Tape(new.id.clone()))
        .unwrap();
    let text = json!(tape).to_string();
    assert!(text.contains("Keep the sky blue."));
    for denied in ["raw-agent-session", "/private/secret", "sibling-secret"] {
        assert!(!text.contains(denied));
    }
    new.id
}

#[test]
fn one_teammate_visits_a_desktop_and_a_server_and_returns_with_fresh_local_ids() {
    // Restore runs at cold start. Stop every link and background writer
    // before swapping the room, including tasks finishing after disconnect.
    let runtime = || {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    };
    let (asleep, old, back) = runtime().block_on(async {
        let a = desk("ada", "Ada").await;
        let b = desk("bob", "Bob").await;
        let c = server("cleo", "Cleo").await;
        history(&a);
        let mut sibling = persona("sibling");
        sibling.name = "Sibling".into();
        enrol(&a.log, &sibling);
        a.log
            .append(
                &StreamId::Tape("sibling".into()),
                &json!({"kind":"user","id":"private","text":"sibling-secret","ts":12}),
            )
            .unwrap();
        crate::spaces::ensure(&a.log).unwrap();
        a.remote.found_members().unwrap();
        linked_by(&a, &b).await;
        linked_by(&a, &c).await;
        until("three admitted desks", || {
            knows_on(&b, &id(&c), "Cleo")
                && knows_on(&c, &id(&b), "Bob")
                && desktop(&b).owns_work()
                && desktop(&c).owns_work()
        })
        .await;
        let old = crate::room::roster(&a.log)
            .into_iter()
            .find(|p| p.id == "ada")
            .unwrap();
        let at_b = send_one(&a, &a, &b, "ada").await;
        assert_eq!(crate::room::roster(&a.log).len(), 1);
        assert_eq!(crate::room::roster(&a.log)[0].id, "sibling");
        let intermediate = a.root.path().join("between.hotlinebackup");
        crate::backup::write_backup(&a.log, &intermediate, true).unwrap();
        let at_c = send_one(&a, &b, &c, &at_b).await;
        let back = send_one(&a, &c, &a, &at_c).await;
        assert_ne!(back, "ada");
        assert_ne!(back, at_b);
        assert!(crate::room::append_persona(&a.log, &old).is_err());
        let reopened = Log::open(a.root.path());
        crate::remote::load_home_fence(&reopened);
        assert!(crate::room::append_persona(&reopened, &old).is_err());
        assert!(crate::room::append_persona(&reopened, &sibling).is_ok());
        assert!(crate::backup::stage(&a.log, &intermediate, None).is_err());
        let latest = a.root.path().join("latest.hotlinebackup");
        crate::backup::write_backup(&a.log, &latest, true).unwrap();
        crate::backup::stage(&a.log, &latest, None).unwrap();
        let asleep = put_to_sleep(a, &[&id(&b), &id(&c)]).await;
        (asleep, old, back)
    });
    let held = crate::room_lock::RoomLock::take(asleep.root.path()).unwrap();
    assert!(
        crate::backup::apply(asleep.root.path(), &held)
            .unwrap()
            .is_some()
    );
    drop(held);
    runtime().block_on(async {
        let a = asleep.wake().await;
        assert!(crate::room::append_persona(&a.log, &old).is_err());
        assert!(crate::room::roster(&a.log).iter().any(|p| p.id == back));
        job_on(&a, "sibling", "Still working");
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_partial_arrival_resumes_after_restart_and_only_the_reviewed_reminder_fires() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    history(&a);
    // Due well after the test: the source never reaches it, and the
    // destination is told below when to fire it.
    let task = Brief::job(
        ScheduleKind::Schedule,
        Some(now_ms() + 300_000),
        None,
        None,
        None,
        "Only at the destination.",
        false,
    )
    .unwrap();
    a.room.schedule_create("ada", task, true).unwrap();
    let action = MoveAction::Review {
        desk: id(&b),
        ids: vec!["ada".into()],
        resume: true,
    };
    let plan: HomePlan = serde_json::from_value(command(&a, &a, action).await.unwrap()).unwrap();
    assert_eq!(
        plan.selection.as_ref().unwrap().running[0].prompt,
        "Only at the destination."
    );
    let permit = consent(&a, &b, &plan).await;
    b.remote
        .home
        .cut_install
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        command(
            &a,
            &a,
            MoveAction::Start {
                plan: Box::new(plan.clone()),
                permit
            }
        )
        .await
        .is_err()
    );
    assert!(a.room.schedule_list().is_empty() && b.room.schedule_list().is_empty());
    assert!(a.remote.cancel_home(&plan.id).await.is_err());
    let b = put_to_sleep(b, &[&id(&a)]).await.wake_server().await;
    until("source sees the arrival", || knows_on(&a, &id(&b), "Ada")).await;
    let resume = MoveAction::Resume {
        transfer: plan.id.clone(),
    };
    command(&a, &a, resume.clone()).await.unwrap();
    command(&a, &a, resume).await.unwrap();
    let job = b.room.schedule_list().remove(0);
    let at = b.remote.chat_move(&job.persona_id).await.unwrap();
    assert_eq!(a.remote.chat_move("ada").await, Some(at.clone()));
    assert_eq!(at.arrival, Some(job.persona_id.clone()));
    let posts = || {
        b.log
            .load(&StreamId::Tape(job.persona_id.clone()))
            .iter()
            .filter(|e| e["scheduled"]["jobId"] == job.id)
            .count()
    };
    assert_eq!(posts(), 0);
    let mut due = job.clone();
    due.next_at = now_ms() - 1;
    crate::room::append_schedule(&b.log, &due).unwrap();
    b.room.home_changed();
    let ended = || {
        crate::room::all_jobs(&b.log)
            .into_iter()
            .find(|j| j.id == job.id)
            .and_then(|j| j.ended_at)
            .is_some()
    };
    crate::test_support::until("the moved reminder ends", ended).await;
    assert_eq!(posts(), 1);
    assert_eq!(crate::room::all_jobs(&a.log), []);
}

#[tokio::test]
async fn selection_changes_and_a_replayed_permit_do_not_retire_the_source() {
    use crate::contract::DeskTagChange;
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    history(&a);
    let plan = review(&a, &a, &b, "ada").await;
    let permit = consent(&a, &b, &plan).await;
    let off = DeskTagChange::Teammates { enabled: false };
    assert!(
        b.remote
            .desk_tags(Some(&off), None)
            .unwrap_err()
            .contains("Finish the move")
    );
    a.log
        .append(
            &tape(),
            &json!({"kind":"user","id":"late","text":"Updated","ts":20}),
        )
        .unwrap();
    assert!(
        command(
            &a,
            &a,
            MoveAction::Start {
                plan: Box::new(plan.clone()),
                permit: permit.clone()
            }
        )
        .await
        .is_err()
    );
    assert!(has_ada(&a));
    let new = review(&a, &a, &b, "ada").await;
    assert!(
        command(
            &a,
            &a,
            MoveAction::Start {
                plan: Box::new(new.clone()),
                permit
            }
        )
        .await
        .is_err()
    );
    assert!(has_ada(&a));
    command(&a, &a, MoveAction::Cancel { transfer: new.id })
        .await
        .unwrap();
    let duplicate = MoveAction::Review {
        desk: id(&b),
        ids: vec!["ada".into(), "ada".into()],
        resume: false,
    };
    assert!(command(&a, &a, duplicate).await.is_err());
}

#[tokio::test]
async fn explicit_all_has_no_background_grant_and_a_pre_move_backup_cannot_restore_it() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    let mut sibling = persona("sibling");
    sibling.name = "Sibling".into();
    enrol(&a.log, &sibling);
    let task = Brief::job(
        ScheduleKind::Schedule,
        Some(now_ms() + 30000),
        None,
        None,
        None,
        "Keep paused.",
        false,
    )
    .unwrap();
    a.room.schedule_create("ada", task, true).unwrap();
    let review = MoveAction::Review {
        desk: id(&b),
        ids: vec!["sibling".into(), "ada".into()],
        resume: false,
    };
    let plan: HomePlan = serde_json::from_value(command(&a, &a, review).await.unwrap()).unwrap();
    let permit = consent(&a, &b, &plan).await;
    command(
        &a,
        &a,
        MoveAction::Start {
            plan: Box::new(plan.clone()),
            permit,
        },
    )
    .await
    .unwrap();
    assert_eq!(crate::room::roster(&a.log).len(), 0);
    assert_eq!(crate::room::roster(&b.log).len(), 3);
    let job = b.room.schedule_list().remove(0);
    assert!(!job.operator_created);
    assert_eq!(job.paused_on_move, Some(true));
    let mut moved = crate::room::roster(&b.log)
        .into_iter()
        .find(|p| p.id == job.persona_id)
        .unwrap();
    moved.background_work = true;
    enrol(&b.log, &moved);
    assert!(crate::session::schedule::background_work_allowed(
        &b.log,
        &job.persona_id
    ));
    assert!(!crate::session::schedule::scheduled_job_allowed(
        &b.log,
        &job.persona_id,
        &job.id
    ));
    for d in [&a, &b] {
        let backup = moved_backup(d, &plan.id);
        assert!(crate::backup::stage(&d.log, Path::new(&backup), None).is_err());
    }
    let path = a.root.path().join("teammate-moves.json");
    let mut proofs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    proofs[&plan.id]["proof"]["accepted"] = json!("corrupt");
    fs::write(path, serde_json::to_vec(&proofs).unwrap()).unwrap();
    let opened = Log::open(a.root.path());
    crate::remote::load_home_fence(&opened);
    assert!(opened.move_blocked());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prepared_selection_cannot_be_committed_by_resume_or_legacy_finish() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    history(&a);
    let plan = review(&a, &a, &b, "ada").await;
    let permit = consent(&a, &b, &plan).await;
    a.remote
        .home
        .cut_prepared
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        command(
            &a,
            &a,
            MoveAction::Start {
                plan: Box::new(plan.clone()),
                permit
            }
        )
        .await
        .is_err()
    );
    assert_eq!(a.remote.home_status().unwrap().phase, HomePhase::Ready);
    let a = put_to_sleep(a, &[&id(&b)]).await.wake().await;
    until("both desks after staging", || {
        let to = id(&b);
        knows_on(&a, &to, "Bob")
            && a.room.links().theirs(&to) == Some(crate::contract::LinkSide::On)
            && a.room.links().takes(&to, linked::SPACE_HOME) == Some(true)
    })
    .await;
    assert!(
        command(
            &a,
            &a,
            MoveAction::Resume {
                transfer: plan.id.clone()
            }
        )
        .await
        .is_err()
    );
    assert!(a.remote.finish_home(&plan.id, true).await.is_err());
    command(&a, &a, MoveAction::Cancel { transfer: plan.id })
        .await
        .unwrap();
    assert!(has_ada(&a) && !has_ada(&b));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupted_retirement_then_lost_ack_resumes_once_across_two_restarts() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    history(&a);
    let old = crate::room::roster(&a.log).remove(0);
    let job = Brief::job(
        ScheduleKind::Schedule,
        Some(now_ms() + 60000),
        None,
        None,
        None,
        "Do not run",
        false,
    )
    .unwrap();
    a.room.schedule_create("ada", job, true).unwrap();
    let plan = review(&a, &a, &b, "ada").await;
    let permit = consent(&a, &b, &plan).await;
    a.remote
        .home
        .cut_retire
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        command(
            &a,
            &a,
            MoveAction::Start {
                plan: Box::new(plan.clone()),
                permit
            }
        )
        .await
        .is_err()
    );
    assert_eq!(a.remote.home_status().unwrap().phase, HomePhase::Committed);
    assert_eq!(a.room.schedule_list().len(), 0);
    assert!(a.room.working().is_err());
    assert!(crate::room::append_persona(&a.log, &old).is_err());
    let a = put_to_sleep(a, &[&id(&b)]).await.wake().await;
    until("desk resumed retirement", || {
        let to = id(&b);
        knows_on(&a, &to, "Bob")
            && !has_ada(&a)
            && a.room.links().theirs(&to) == Some(crate::contract::LinkSide::On)
            && a.room.links().takes(&to, linked::SPACE_HOME) == Some(true)
    })
    .await;
    assert!(a.remote.cancel_home(&plan.id).await.is_err());
    assert_eq!(consent(&a, &b, &plan).await, "staged");
    a.remote
        .home
        .cut_ack
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let resume = MoveAction::Resume { transfer: plan.id };
    assert!(command(&a, &a, resume.clone()).await.is_err());
    assert_eq!(a.remote.home_status().unwrap().phase, HomePhase::Committed);
    // One teammate arriving does not make the whole desk a moved one.
    assert_eq!(b.remote.home_status().unwrap().phase, HomePhase::Original);
    let job = b.room.schedule_list().remove(0);
    let b = put_to_sleep(b, &[&id(&a)]).await.wake_server().await;
    until("receiver replays its original acceptance", || {
        let to = id(&b);
        knows_on(&a, &to, "Ada")
            && a.room.links().theirs(&to) == Some(crate::contract::LinkSide::On)
            && a.room.links().takes(&to, linked::SPACE_HOME) == Some(true)
    })
    .await;
    command(&a, &a, resume.clone()).await.unwrap();
    command(&a, &a, resume).await.unwrap();
    assert_eq!(b.room.schedule_list(), [job]);
    assert_eq!(crate::room::roster(&b.log).len(), 2);
    assert!(crate::room::append_persona(&a.log, &old).is_err());
}

/// The backup a finished move made on this desk, as its history keeps it.
fn moved_backup(d: &Linked, transfer: &str) -> String {
    let path = d.root.path().join("teammate-moves.json");
    let all: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    all[transfer]["record"]["backup"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn job_on(d: &Linked, who: &str, words: &str) -> crate::contract::ScheduledJob {
    let task = Brief::job(
        ScheduleKind::Schedule,
        Some(now_ms() + 300_000),
        None,
        None,
        None,
        words,
        false,
    )
    .unwrap();
    d.room.schedule_create(who, task, false).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_move_can_resume_only_active_reviewed_jobs_and_preserves_completed_history() {
    let a = desk("ada", "Ada").await;
    let b = desk("bob", "Bob").await;
    let c = server("cleo", "Cleo").await;
    history(&a);
    crate::spaces::ensure(&a.log).unwrap();
    a.remote.found_members().unwrap();
    linked_by(&a, &b).await;
    linked_by(&a, &c).await;
    until("all three rosters", || {
        knows_on(&b, &id(&c), "Cleo")
            && knows_on(&c, &id(&b), "Bob")
            && desktop(&b).owns_work()
            && desktop(&c).owns_work()
    })
    .await;
    let paused = job_on(&a, "ada", "Stay paused");
    for (key, job) in [("own", paused.id.as_str()), ("other", "missing")] {
        a.log.append(&StreamId::Loops("ada".into()),&json!({
            "id":key,"kind":"open_loop","key":key,"summary":"Follow the job","state":"active","source":"chapter","createdAt":1,"updatedAt":2,"jobId":job
        })).unwrap();
    }
    let at_b = send_one(&a, &a, &b, "ada").await;
    let memory = b.log.load(&StreamId::Loops(at_b.clone()));
    let found = |key: &str| memory.iter().find(|e| e["id"] == key).unwrap()["jobId"].clone();
    assert_eq!(found("own"), b.room.schedule_list()[0].id);
    assert_eq!(found("other"), Value::Null);
    let mut denied = job_on(&b, &at_b, "No grant");
    denied.operator_created = false;
    crate::room::append_schedule(&b.log, &denied).unwrap();
    let mut ended = job_on(&b, &at_b, "Completed");
    ended.ended_at = Some(now_ms());
    ended.final_firing = ended.ended_at;
    crate::room::append_schedule(&b.log, &ended).unwrap();
    let mut claimed = job_on(&b, &at_b, "Ambiguous");
    claimed.dispatching = Some(claimed.next_at);
    crate::room::append_schedule(&b.log, &claimed).unwrap();
    let mut active = job_on(&b, &at_b, "Review status");
    active.kind = ScheduleKind::Loop;
    active.when = None;
    active.every = Some(86_400_000);
    active.calendar =
        Some(serde_json::from_value(json!({"at":"11:00","days":["mon","wed"]})).unwrap());
    active.goal = Some("Stop when the report is complete".into());
    crate::room::append_schedule(&b.log, &active).unwrap();
    let action = MoveAction::Review {
        desk: id(&c),
        ids: vec![at_b],
        resume: true,
    };
    let plan: HomePlan = serde_json::from_value(command(&a, &b, action).await.unwrap()).unwrap();
    assert_eq!(plan.schedules, 1);
    let jobs = &plan.selection.as_ref().unwrap().running;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].id, active.id);
    assert_eq!(jobs[0].goal, active.goal);
    let permit = consent(&a, &c, &plan).await;
    command(
        &a,
        &b,
        MoveAction::Start {
            plan: Box::new(plan),
            permit,
        },
    )
    .await
    .unwrap();
    let arrived = crate::room::all_jobs(&c.log);
    assert_eq!(arrived.len(), 5);
    for job in arrived {
        if job.prompt == "Completed" {
            assert_eq!(job.ended_at, ended.ended_at);
            assert!(job.final_firing.is_none());
        } else if job.prompt == active.prompt {
            assert_eq!(job.calendar, active.calendar);
            assert!(job.operator_created && job.paused_on_move.is_none());
        } else {
            assert!(!job.operator_created && job.paused_on_move == Some(true));
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sibling_reminders_work_after_a_failed_checkpoint_and_a_successful_move() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    let mut sibling = persona("sibling");
    sibling.name = "Sibling".into();
    enrol(&a.log, &sibling);
    history(&a);
    let plan = review(&a, &a, &b, "ada").await;
    let permit = consent(&a, &b, &plan).await;
    a.remote
        .home
        .cut_backup
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        command(
            &a,
            &a,
            MoveAction::Start {
                plan: Box::new(plan.clone()),
                permit
            }
        )
        .await
        .is_err()
    );
    assert_eq!(a.remote.home_status().unwrap().phase, HomePhase::Ready);
    command(&a, &a, MoveAction::Cancel { transfer: plan.id })
        .await
        .unwrap();
    assert!(has_ada(&a));
    for words in ["After failed backup", "After successful move"] {
        let brief = Brief::job(
            ScheduleKind::Schedule,
            Some(now_ms() + 1500),
            None,
            None,
            None,
            words,
            false,
        )
        .unwrap();
        let job = a.room.schedule_create("sibling", brief, true).unwrap();
        until("the sibling posts its scheduled reminder", || {
            a.log
                .load(&StreamId::Tape("sibling".into()))
                .iter()
                .any(|e| e["scheduled"]["jobId"] == job.id)
        })
        .await;
        if has_ada(&a) {
            send_one(&a, &a, &b, "ada").await;
        }
    }
}

/// The turns a teammate finished, counted on its own tape. A restarted
/// desk's scripted agent reuses its reply ids, so the turns are counted.
fn turns(d: &Linked, who: &str) -> usize {
    d.log
        .load(&StreamId::Tape(who.into()))
        .iter()
        .filter(|e| e["kind"] == "turn")
        .count()
}

/// The sibling takes a turn and its reminder posts; the moved teammate
/// can do neither, and its rows cannot be written again.
async fn only_the_sibling_works(d: &Linked, old: &crate::contract::Persona, round: &str) {
    let before = turns(d, "sibling");
    d.room.start("sibling").await.unwrap();
    d.room
        .prompt("sibling", &format!("Hello {round}"), None, None)
        .await
        .unwrap();
    until("the sibling answers", || turns(d, "sibling") > before).await;
    let brief = Brief::job(
        ScheduleKind::Schedule,
        Some(now_ms() + 1500),
        None,
        None,
        None,
        round,
        false,
    )
    .unwrap();
    let job = d.room.schedule_create("sibling", brief, true).unwrap();
    until("the sibling posts its reminder", || {
        d.log
            .load(&StreamId::Tape("sibling".into()))
            .iter()
            .any(|e| e["scheduled"]["jobId"] == job.id)
    })
    .await;
    assert!(d.room.start("ada").await.is_err());
    assert!(
        d.room
            .prompt("ada", "Still there?", None, None)
            .await
            .is_err()
    );
    assert!(crate::room::append_persona(&d.log, old).is_err());
    let mut revived = job.clone();
    revived.id = uuid::Uuid::new_v4().to_string();
    revived.persona_id = "ada".into();
    assert!(crate::room::append_schedule(&d.log, &revived).is_err());
    assert!(
        d.room
            .schedule_list()
            .iter()
            .all(|j| j.persona_id == "sibling")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn siblings_work_while_a_released_move_waits_on_an_unreachable_destination() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    let mut sibling = persona("sibling");
    sibling.name = "Sibling".into();
    enrol(&a.log, &sibling);
    history(&a);
    let old = crate::room::roster(&a.log)
        .into_iter()
        .find(|p| p.id == "ada")
        .unwrap();
    let plan = review(&a, &a, &b, "ada").await;
    let permit = consent(&a, &b, &plan).await;
    a.remote
        .home
        .cut_prepared
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let start = MoveAction::Start {
        plan: Box::new(plan.clone()),
        permit,
    };
    assert!(command(&a, &a, start).await.is_err());
    // Retired and released, and the release never sent.
    a.remote.retire_for_trial(&plan.id).await.unwrap();
    let to = id(&b);
    let b = put_to_sleep(b, &[&id(&a)]).await;
    assert_eq!(a.remote.home_status().unwrap().phase, HomePhase::Committed);
    assert!(!crate::remote::home_pending(a.root.path()));
    only_the_sibling_works(&a, &old, "Before the restart").await;

    let a = put_to_sleep(a, &[&to]).await.wake().await;
    assert_eq!(a.remote.home_status().unwrap().phase, HomePhase::Committed);
    only_the_sibling_works(&a, &old, "After the restart").await;

    // The destination comes back, and only this move can go on.
    let b = b.wake_server().await;
    until("the destination is back", || {
        knows_on(&a, &to, "Bob")
            && a.room.links().theirs(&to) == Some(crate::contract::LinkSide::On)
            && a.room.links().takes(&to, linked::SPACE_HOME) == Some(true)
    })
    .await;
    // Its owner's approval was held in memory, so it is given again.
    assert_eq!(consent(&a, &b, &plan).await, "staged");
    command(&a, &a, MoveAction::Resume { transfer: plan.id })
        .await
        .unwrap();
    assert!(crate::room::roster(&b.log).iter().any(|p| p.name == "Ada"));
    assert!(crate::room::append_persona(&a.log, &old).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_finishes_retirement_with_comms_off_and_the_destination_away() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    let mut sibling = persona("sibling");
    sibling.name = "Sibling".into();
    enrol(&a.log, &sibling);
    history(&a);
    let old = crate::room::roster(&a.log)
        .into_iter()
        .find(|p| p.id == "ada")
        .unwrap();
    let plan = review(&a, &a, &b, "ada").await;
    let permit = consent(&a, &b, &plan).await;
    a.remote
        .home
        .cut_retire
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let start = MoveAction::Start {
        plan: Box::new(plan.clone()),
        permit,
    };
    assert!(command(&a, &a, start).await.is_err());
    assert!(crate::remote::home_pending(a.root.path()));
    assert!(a.room.working().is_err());
    let to = id(&b);
    let b = put_to_sleep(b, &[&id(&a)]).await;
    a.remote.space_set_comms(false).unwrap();
    let a = put_to_sleep(a, &[&to]).await.wake().await;
    assert!(!crate::remote::home_pending(a.root.path()));
    assert_eq!(a.remote.home_status().unwrap().phase, HomePhase::Committed);
    only_the_sibling_works(&a, &old, "Comms off").await;

    a.remote.space_set_comms(true).unwrap();
    let b = b.wake_server().await;
    until("the destination is back", || {
        knows_on(&a, &to, "Bob")
            && a.room.links().theirs(&to) == Some(crate::contract::LinkSide::On)
            && a.room.links().takes(&to, linked::SPACE_HOME) == Some(true)
    })
    .await;
    assert_eq!(consent(&a, &b, &plan).await, "staged");
    command(&a, &a, MoveAction::Resume { transfer: plan.id })
        .await
        .unwrap();
    assert!(crate::room::roster(&b.log).iter().any(|p| p.name == "Ada"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_move_frees_the_desk_and_keeps_its_teammate_fenced() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    let mut sibling = persona("sibling");
    sibling.name = "Sibling".into();
    enrol(&a.log, &sibling);
    history(&a);
    let old = crate::room::roster(&a.log)
        .into_iter()
        .find(|p| p.id == "ada")
        .unwrap();
    send_one(&a, &a, &b, "ada").await;
    for d in [&a, &b] {
        let status = d.remote.home_status().unwrap();
        assert_ne!(status.phase, HomePhase::Moved);
        assert!(status.plan.is_none() && status.backup.is_none());
        assert!(!d.root.path().join("home-move.json").exists());
    }

    let plan = review(&a, &a, &b, "sibling").await;
    let permit = consent(&a, &b, &plan).await;
    let start = MoveAction::Start {
        plan: Box::new(plan.clone()),
        permit,
    };
    command(&a, &a, start).await.unwrap();
    assert_eq!(crate::room::roster(&a.log), []);
    assert!(
        crate::room::roster(&b.log)
            .iter()
            .any(|p| p.name == "Sibling")
    );
    assert!(crate::room::append_persona(&a.log, &old).is_err());
    assert!(crate::room::append_persona(&a.log, &sibling).is_err());
    let resume = MoveAction::Resume { transfer: plan.id };
    command(&a, &a, resume).await.unwrap();

    let a = put_to_sleep(a, &[&id(&b)]).await.wake().await;
    assert!(!a.log.move_blocked());
    assert_ne!(a.remote.home_status().unwrap().phase, HomePhase::Moved);
    assert!(crate::room::append_persona(&a.log, &old).is_err());
    assert!(crate::room::append_persona(&a.log, &sibling).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_move_keeps_only_the_newest_three_move_backups() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    history(&a);
    let older: Vec<_> = (1..=4u64)
        .map(|n| {
            let path = a
                .root
                .path()
                .join(format!("before-home-{n}.{}", crate::backup::EXTENSION));
            fs::write(&path, b"an earlier move").unwrap();
            let at = std::time::SystemTime::now() - Duration::from_secs(n * 3600);
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(at)
                .unwrap();
            path
        })
        .collect();
    let plan = review(&a, &a, &b, "ada").await;
    let permit = consent(&a, &b, &plan).await;
    let start = MoveAction::Start {
        plan: Box::new(plan.clone()),
        permit,
    };
    command(&a, &a, start).await.unwrap();
    let this = PathBuf::from(moved_backup(&a, &plan.id));
    assert!(this.exists() && Path::new(&moved_backup(&b, &plan.id)).exists());
    let left: Vec<bool> = older.iter().map(|p| p.exists()).collect();
    assert_eq!(left, [true, true, false, false]);
}

/// A reminder for `who`, due in `ms`.
fn due_in(d: &Linked, who: &str, ms: i64, words: &str) -> crate::contract::ScheduledJob {
    let brief = Brief::job(
        ScheduleKind::Schedule,
        Some(now_ms() + ms),
        None,
        None,
        None,
        words,
        false,
    )
    .unwrap();
    d.room.schedule_create(who, brief, true).unwrap()
}

fn posted(d: &Linked, job: &crate::contract::ScheduledJob) -> bool {
    d.log
        .load(&StreamId::Tape(job.persona_id.clone()))
        .iter()
        .any(|e| e["scheduled"]["jobId"] == job.id)
}

/// Reviews moving Ada, then lets a reminder of hers and a later one of the
/// sibling's come due: the sibling's posts, and hers, due first, waits.
async fn held_while_reviewed(
    a: &Linked,
    b: &Linked,
    round: &str,
) -> (HomePlan, crate::contract::ScheduledJob) {
    let plan = review(a, a, b, "ada").await;
    let held = due_in(a, "ada", 1200, &format!("Ada {round}"));
    let sibling = due_in(a, "sibling", 1800, &format!("Sibling {round}"));
    until("the sibling's reminder posts", || posted(a, &sibling)).await;
    assert!(!posted(a, &held));
    let job = a
        .room
        .schedule_list()
        .into_iter()
        .find(|j| j.id == held.id)
        .unwrap();
    assert_eq!(job.dispatching, None);
    (plan, held)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_holds_its_teammates_own_work_until_it_starts_ends_or_the_desk_restarts() {
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    let mut sibling = persona("sibling");
    sibling.name = "Sibling".into();
    enrol(&a.log, &sibling);
    history(&a);
    for who in ["ada", "sibling"] {
        a.log.append(&StreamId::Loops(who.into()), &json!({"kind":"open_loop","id":"old","key":"old","summary":"Long ago.","state":"active","source":"chapter","createdAt":1,"updatedAt":2,"ts":2})).unwrap();
    }
    let loops = |who: &str| a.log.load(&StreamId::Loops(who.into()));

    // Held: the sweep leaves her memory alone, and a failed start ends it.
    let (plan, held) = held_while_reviewed(&a, &b, "first").await;
    let before = loops("ada");
    a.room.sweep_persona_loops("ada", now_ms());
    a.room.sweep_persona_loops("sibling", now_ms());
    assert_eq!(loops("ada"), before);
    assert!(loops("sibling").iter().any(|e| e["state"] == "archived"));
    let start = MoveAction::Start {
        plan: Box::new(plan),
        permit: "not a permit".into(),
    };
    assert!(command(&a, &a, start).await.is_err());
    until("her reminder posts once the start failed", || {
        posted(&a, &held)
    })
    .await;

    // A cancel ends it.
    let (plan, held) = held_while_reviewed(&a, &b, "second").await;
    let cancel = MoveAction::Cancel { transfer: plan.id };
    assert!(command(&a, &a, cancel).await.is_err());
    until("her reminder posts once cancelled", || posted(&a, &held)).await;

    // So does the end of the review's window.
    let (_, held) = held_while_reviewed(&a, &b, "third").await;
    a.room.sleep_through_move_hold();
    a.room.home_changed();
    until("her reminder posts once the window ends", || {
        posted(&a, &held)
    })
    .await;

    // And a restart.
    let (_, held) = held_while_reviewed(&a, &b, "fourth").await;
    let a = put_to_sleep(a, &[&id(&b)]).await.wake().await;
    until("her reminder posts after the restart", || posted(&a, &held)).await;
}

/// Each finished move's proof is checked once while it stays as it was.
/// One that no longer checks out closes the whole desk at its next start:
/// it cannot say which teammates it fences, so a teammate that arrived,
/// started and was bound before gets no driver, prompt, reminder, restore
/// or onward move, and neither does any teammate beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_proof_is_checked_once_and_one_that_fails_closes_the_whole_desk() {
    const CLOSED: &str = "Teammates are moving. Finish the move in Settings → Devices.";
    let (a, b, _, _, _) = super::super::fixture::pair().await;
    history(&a);
    let plan = review(&a, &a, &b, "ada").await;
    let permit = consent(&a, &b, &plan).await;
    let start = MoveAction::Start {
        plan: Box::new(plan.clone()),
        permit,
    };
    command(&a, &a, start).await.unwrap();
    for _ in 0..3 {
        assert!(a.remote.chat_move("ada").await.is_some());
        crate::remote::load_home_fence(&Log::open(a.root.path()));
        let status = MoveAction::Status;
        command(&a, &a, status).await.unwrap();
    }
    assert_eq!(a.remote.proofs_checked(&plan.id), 1);

    // On the destination she starts, is bound to her folder and answers.
    let arrived = crate::room::roster(&b.log)
        .into_iter()
        .find(|p| p.name == "Ada")
        .unwrap();
    b.room.start(&arrived.id).await.unwrap();
    b.room
        .prompt(&arrived.id, "Hello from here", None, None)
        .await
        .unwrap();
    until("she answers on her new desk", || turns(&b, &arrived.id) > 0).await;
    let answered = turns(&b, &arrived.id);

    let path = b.root.path().join("teammate-moves.json");
    let mut proofs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    proofs[&plan.id]["proof"]["accepted"] = json!("corrupt");
    fs::write(&path, serde_json::to_vec(&proofs).unwrap()).unwrap();
    // Reminders written before the restart, due after it.
    let due: Vec<_> = [arrived.id.as_str(), "bob"]
        .into_iter()
        .map(|who| due_in(&b, who, 4000, &format!("{who} after the restart")))
        .collect();
    let b = put_to_sleep(b, &[&id(&a)]).await.wake_server().await;
    assert!(b.log.move_blocked());
    let latest = b.root.path().join("latest.hotlinebackup");
    crate::backup::write_backup(&b.log, &latest, true).unwrap();
    assert!(crate::backup::stage(&b.log, &latest, None).is_err());
    for who in [arrived.id.as_str(), "bob"] {
        let before = turns(&b, who);
        assert_eq!(b.room.start(who).await.err().as_deref(), Some(CLOSED));
        assert_eq!(
            b.room
                .prompt(who, "Still there?", None, None)
                .await
                .err()
                .as_deref(),
            Some(CLOSED)
        );
        assert!(due_in_fails(&b, who));
        assert!(!b.log.can_restore_teammate(who));
        let onward = MoveAction::Review {
            desk: id(&a),
            ids: vec![who.into()],
            resume: false,
        };
        assert!(command(&a, &b, onward).await.is_err());
        assert_eq!(turns(&b, who), before);
    }
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(due.iter().all(|job| !posted(&b, job)));
    assert_eq!(turns(&b, &arrived.id), answered);
}

/// Whether a new reminder for `who` is refused here.
fn due_in_fails(d: &Linked, who: &str) -> bool {
    let brief = Brief::job(
        ScheduleKind::Schedule,
        Some(now_ms() + 60_000),
        None,
        None,
        None,
        "Refused",
        false,
    )
    .unwrap();
    d.room.schedule_create(who, brief, true).is_err()
}
