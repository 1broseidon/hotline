//! The funnel's own rules: what a line carries, and how a job fires on its
//! own thread rather than the DM's.

use super::*;
use crate::contract::{End, ScheduleKind, ThreadId};
use crate::session::Brief;

/// The index is written as the tape is, and a search finds the turn without
/// anything having asked for a rebuild.
#[tokio::test]
async fn what_is_appended_is_indexed() {
    let room = room("index", Fake::new(Scripted::new(spoken_turn())));
    room.start("ada").await.unwrap();
    room.prompt("ada", "what is here?", None, None)
        .await
        .unwrap();
    settled(&room, "ada", 5).await;

    let found = crate::store::search::search(room.log.root(), "ada", "here", None).unwrap();
    assert_eq!(
        found["hits"][0]["excerpt"], "what is here?",
        "the user's line was never indexed: {found}"
    );
}

fn attachment(name: &str, path: &str) -> Attachment {
    Attachment {
        created: None,
        kind: AttachmentKind::File,
        name: name.to_string(),
        path: path.to_string(),
        mime_type: None,
        size: None,
        width: None,
        height: None,
        origin: None,
    }
}

fn brief(
    kind: ScheduleKind,
    when: Option<i64>,
    every: Option<i64>,
    prompt: &str,
    quiet: bool,
) -> Brief {
    Brief::job(kind, when, every, None, None, prompt, quiet).unwrap()
}

/// Creating, silencing and cancelling a job go through the room, not around
/// it. A cancelled job that never ran ends without a post, and is listed as
/// ended until it is cancelled again.
#[tokio::test]
async fn a_job_is_created_silenced_and_cancelled_on_the_room() {
    let room = room("schedule-api", Fake::new(Scripted::new(Vec::new())));
    let when = now_ms() + 60_000;
    let job = room
        .schedule_create(
            "ada",
            brief(
                ScheduleKind::Schedule,
                Some(when),
                None,
                "check the crane",
                true,
            ),
            false,
        )
        .unwrap();
    assert_eq!(job.prompt, "check the crane");
    assert_eq!(job.quiet, Some(true));
    assert_eq!(job.when, Some(when));
    assert_eq!(room.schedule_list().len(), 1);

    room.schedule_set_quiet(&job.id, false).unwrap();
    assert_eq!(room.schedule_list()[0].quiet, None);

    room.schedule_cancel(&job.id).unwrap();
    assert_eq!(room.schedule_list(), [] as [ScheduledJob; 0]);
    let ended = crate::room::all_jobs(&room.log);
    assert_eq!(ended.len(), 1);
    assert!(ended[0].ended_at.is_some());
    assert!(
        tape(&room, "ada")
            .iter()
            .all(|event| event["kind"] != "agent"),
        "a job that never ran has nothing to say for itself"
    );

    room.schedule_cancel(&job.id).unwrap();
    assert_eq!(crate::room::all_jobs(&room.log), [] as [ScheduledJob; 0]);
}

/// The one schema refuses what a job cannot be: a subagent's trigger, an
/// end on a one-shot, an empty count.
#[tokio::test]
async fn a_job_is_a_brief_that_runs_later() {
    let room = room("schedule-brief", Fake::new(Scripted::new(Vec::new())));
    let refused = room
        .schedule_create(
            "ada",
            Brief::subagent("check now".to_string(), Vec::new()),
            false,
        )
        .unwrap_err();
    assert!(refused.contains("subagent runs now"), "{refused}");
    let mut once = brief(
        ScheduleKind::Schedule,
        Some(now_ms() + 60_000),
        None,
        "once",
        false,
    );
    once.ends.after = Some(2);
    assert!(room.schedule_create("ada", once, false).is_err());
    let mut never = brief(ScheduleKind::Loop, None, Some(60_000), "loop", false);
    never.ends.after = Some(0);
    assert!(room.schedule_create("ada", never, false).is_err());
}

/// A job that is already due, planted on the stream before the room opens so
/// the clock's first look fires it — the same path a missed tick takes after
/// Hotline was closed.
fn due_job(
    id: &str,
    kind: ScheduleKind,
    prompt: &str,
    quiet: bool,
    overdue_by: i64,
) -> ScheduledJob {
    let now = now_ms();
    ScheduledJob {
        id: id.to_string(),
        persona_id: "ada".to_string(),
        kind,
        when: (kind == ScheduleKind::Schedule).then_some(now - overdue_by),
        every: (kind == ScheduleKind::Loop).then_some(15_000),
        calendar: None,
        prompt: prompt.to_string(),
        quiet: quiet.then_some(true),
        reminder: None,
        goal: None,
        until: None,
        times: None,
        without: None,
        dispatching: None,
        paused_on_move: None,
        operator_created: false,
        next_at: now - overdue_by,
        created_at: now - overdue_by - 60_000,
        last_post: None,
        ended_at: None,
        final_firing: None,
        awaiting: None,
        from_item: None,
        skipped: None,
    }
}

fn room_due(name: &str, agents: Arc<Fake>, job: ScheduledJob) -> Arc<Room> {
    room_due_with_grant(name, agents, job, true)
}

fn room_due_with_grant(
    name: &str,
    agents: Arc<Fake>,
    job: ScheduledJob,
    background_work: bool,
) -> Arc<Room> {
    let log = scratch(name);
    let mut teammate = persona("ada");
    teammate.background_work = background_work;
    enrol(&log, &teammate);
    crate::room::append_schedule(&log, &job).unwrap();
    Room::with_agents(log, Arc::new(DeskKeys), agents)
}

/// What a job's thread holds, its link left out, once it holds `count`.
async fn job_thread(room: &Room, job_id: &str, count: usize) -> Vec<Value> {
    let events = || -> Vec<Value> {
        room.log
            .load(&StreamId::Job(job_id.to_string()))
            .into_iter()
            .filter(|event| event["kind"] != "link")
            .collect()
    };
    until(&format!("the job's thread reaches {count} events"), || {
        events().len() >= count
    })
    .await;
    events()
}

/// The job's thread as its link says it stands.
fn job_state(room: &Room, job_id: &str) -> Option<crate::thread::ThreadState> {
    crate::thread::ThreadStore::new(&room.log)
        .load(&ThreadId::job(job_id))
        .map(|thread| thread.state)
}

/// A loop fires on its own thread: the bare prompt stamped with the job, and
/// the agent's turn. The DM's tape holds none of it but the report, posted
/// as the teammate's message from the job; and the job is parked after.
#[tokio::test]
async fn a_loop_fires_on_its_own_thread_and_its_report_is_posted() {
    let agents = Fake::new(Scripted::new(saying("s", "nothing changed")));
    let prompts = agents.driver.prompts.clone();
    let job = due_job("job-loop", ScheduleKind::Loop, "check the crane", false, 1);
    let room = room_due("schedule-loop-fire", agents, job);

    let events = job_thread(&room, "job-loop", 3).await;
    assert_eq!(kinds(&events), ["user", "agent", "turn"]);
    assert_eq!(events[0]["text"], "check the crane");
    assert_eq!(events[0]["scheduled"]["jobId"], "job-loop");
    assert_eq!(events[0]["scheduled"]["kind"], "loop");
    let heard = heard(&prompts, 1).await;
    assert!(
        heard[0].contains(
            "loop · check the crane\n\nHotline runs this job again by itself until it ends (Every 15s): nothing needs scheduling or re-arming."
        ),
        "{heard:?}"
    );

    let posted = settled(&room, "ada", 1).await;
    assert_eq!(kinds(&posted), ["agent"], "only the report reached the DM");
    assert_eq!(posted[0]["text"], "nothing changed");
    assert_eq!(posted[0]["scheduled"]["jobId"], "job-loop");
    assert_eq!(posted[0]["from"]["kind"], "job");
    assert_eq!(
        room.info("ada").state,
        SessionState::Idle,
        "the DM never woke"
    );

    until("the job is parked", || {
        job_state(&room, "job-loop") == Some(crate::thread::ThreadState::Parked)
    })
    .await;
    let living = crate::room::schedules(&room.log);
    assert_eq!(living.len(), 1);
    assert!(
        living[0].next_at > now_ms(),
        "a loop re-arms into the future, not onto the tick it just fired"
    );
    assert_eq!(
        living[0].last_post.as_ref().map(|post| post.text.as_str()),
        Some("nothing changed")
    );
}

/// A quiet job's words stay in its thread: a firing that finds nothing puts
/// nothing in the chat.
#[tokio::test]
async fn a_quiet_jobs_words_stay_in_its_thread() {
    let agents = Fake::new(Scripted::new(saying("quiet", "No change.")));
    let job = due_job(
        "job-quiet",
        ScheduleKind::Loop,
        "check the order page",
        true,
        1,
    );
    let room = room_due("schedule-quiet-fire", agents, job);

    let events = job_thread(&room, "job-quiet", 3).await;
    assert_eq!(kinds(&events), ["user", "agent", "turn"]);
    assert_eq!(events[0]["scheduled"]["quiet"], true);
    assert_eq!(events[1]["text"], "No change.");
    until("the job is parked", || {
        job_state(&room, "job-quiet") == Some(crate::thread::ThreadState::Parked)
    })
    .await;
    assert!(tape(&room, "ada").is_empty(), "{:?}", tape(&room, "ada"));
}

/// A one-shot fires once and ends; it stays on the list, ended, and its
/// thread is closed and kept.
#[tokio::test]
async fn a_one_shot_fires_once_and_ends() {
    let agents = Fake::new(Scripted::new(saying("s", "the word")));
    let job = due_job("job-once", ScheduleKind::Schedule, "say the word", false, 1);
    let room = room_due("schedule-once-fire", agents, job);

    let events = job_thread(&room, "job-once", 3).await;
    assert_eq!(events[0]["text"], "say the word");
    assert_eq!(events[0]["scheduled"]["kind"], "schedule");
    until("the one-shot's thread is closed", || {
        matches!(
            job_state(&room, "job-once"),
            Some(crate::thread::ThreadState::Closed(End::Done))
        )
    })
    .await;
    until("the one-shot's record ends", || {
        crate::room::schedules(&room.log).is_empty()
    })
    .await;
    let listed = crate::room::all_jobs(&room.log);
    assert_eq!(listed.len(), 1);
    assert!(listed[0].ended_at.is_some());
}

/// A plain reminder does no work: it is one post to the DM, stamped with its
/// job, and no agent is asked anything.
#[tokio::test]
async fn a_reminder_is_one_post_and_no_work() {
    let agents = Fake::new(Scripted::new(saying("s", "should not run")));
    let prompts = agents.driver.prompts.clone();
    let mut job = due_job("job-remind", ScheduleKind::Schedule, "Call Sam.", false, 1);
    job.reminder = Some(true);
    let room = room_due("schedule-reminder", agents, job);

    let posted = settled(&room, "ada", 1).await;
    assert_eq!(posted[0]["kind"], "agent");
    assert_eq!(posted[0]["text"], "Call Sam.");
    assert_eq!(posted[0]["scheduled"]["jobId"], "job-remind");
    assert!(posted[0].get("from").is_none(), "{posted:?}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(lock(&prompts).is_empty(), "a reminder asked an agent");
    assert!(
        room.log
            .load(&StreamId::Job("job-remind".to_string()))
            .is_empty(),
        "a reminder has no thread"
    );
}

/// Jobs missed while Hotline was closed fire once at startup, not once per
/// missed interval. A loop five intervals overdue is still one firing.
#[tokio::test]
async fn a_missed_job_fires_once_at_startup() {
    let agents = Fake::new(Scripted::new(saying("s", "caught up")));
    let job = due_job(
        "job-missed",
        ScheduleKind::Loop,
        "sweep the harbour",
        false,
        5 * 15_000,
    );
    let room = room_due("schedule-missed-fire", agents, job);

    job_thread(&room, "job-missed", 3).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let firings = room
        .log
        .load(&StreamId::Job("job-missed".to_string()))
        .into_iter()
        .filter(|event| event["kind"] == "user")
        .count();
    assert_eq!(
        firings, 1,
        "the clock did not catch up the intervals it slept through"
    );
}

/// An agent-created due job stays on the room stream while its standing grant
/// is off. Regranting it wakes the clock and fires the same job once.
#[tokio::test]
async fn a_due_agent_job_waits_for_a_grant_then_fires_once() {
    let agents = Fake::new(Scripted::new(saying("s", "the word")));
    let prompts = agents.driver.prompts.clone();
    let job = due_job(
        "job-paused",
        ScheduleKind::Schedule,
        "say the word",
        false,
        1,
    );
    let room = room_due_with_grant("schedule-paused", agents, job, false);

    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(lock(&prompts).is_empty(), "a paused job was dispatched");
    assert_eq!(crate::room::schedules(&room.log).len(), 1);

    let mut teammate = persona("ada");
    teammate.background_work = true;
    enrol(&room.log, &teammate);
    room.reattach("ada").await.unwrap();

    let events = job_thread(&room, "job-paused", 3).await;
    assert_eq!(events[0]["text"], "say the word");
    assert_eq!(events[0]["scheduled"]["operatorCreated"], false);
    assert_eq!(heard(&prompts, 1).await.len(), 1);
    assert_eq!(crate::room::schedules(&room.log), [] as [ScheduledJob; 0]);
}

/// A job the operator entered from the desk remains runnable when the
/// teammate's autonomous background grant is off.
#[tokio::test]
async fn a_due_operator_job_runs_without_a_background_grant() {
    let agents = Fake::new(Scripted::new(saying("s", "the word")));
    let mut job = due_job(
        "job-operator",
        ScheduleKind::Schedule,
        "say the word",
        false,
        1,
    );
    job.operator_created = true;
    let room = room_due_with_grant("schedule-operator", agents, job, false);

    let events = job_thread(&room, "job-operator", 3).await;
    assert_eq!(events[0]["text"], "say the word");
    assert_eq!(events[0]["scheduled"]["operatorCreated"], true);
    assert_eq!(crate::room::schedules(&room.log), [] as [ScheduledJob; 0]);
}

/// The person talks to a job's thread: a turn on it like a firing's, and
/// nothing in the DM.
#[tokio::test]
async fn the_person_talks_to_a_jobs_thread() {
    let agents = Fake::new(Scripted::turns(vec![
        saying("fired", "Order still processing."),
        saying("asked", "Will skip the next check."),
    ]));
    let prompts = agents.driver.prompts.clone();
    let job = due_job("job-talk", ScheduleKind::Loop, "check the order", true, 1);
    let room = room_due("schedule-talk", agents, job);
    job_thread(&room, "job-talk", 3).await;
    until("the job is parked", || {
        job_state(&room, "job-talk") == Some(crate::thread::ThreadState::Parked)
    })
    .await;

    room.prompt_job("job-talk", "skip the next one", None)
        .await
        .unwrap();
    let events = job_thread(&room, "job-talk", 6).await;
    assert_eq!(events[3]["text"], "skip the next one");
    assert_eq!(events[4]["text"], "Will skip the next check.");
    let heard = heard(&prompts, 2).await;
    assert!(
        heard[1].contains("Order still processing.") && heard[1].ends_with("skip the next one"),
        "a parked job's fresh agent is told where it stood: {heard:?}"
    );
    assert_eq!(
        tape(&room, "ada"),
        [] as [Value; 0],
        "nothing reached the DM"
    );
}

/// A job asks the person on its own thread: the `request_human` card is on
/// the job's stream, not the DM's tape, and the person's answer comes back
/// to the job as a turn on that thread, read once.
#[tokio::test]
async fn a_jobs_card_is_raised_and_answered_on_its_own_thread() {
    let agents = Fake::new(Scripted::new(saying("answered", "Using the blue crane.")));
    let prompts = agents.driver.prompts.clone();
    let mut job = due_job("job-ask", ScheduleKind::Loop, "check the cranes", false, 0);
    job.next_at = now_ms() + 3_600_000;
    let room = room_due("schedule-ask", agents, job);
    let tools = TeammateTools::new(&room, "ada")
        .with_capability(room.capability_lease("ada"))
        .for_job("job-ask");

    let asked = tools
        .call("request_human", &json!({"reason": "Which crane is mine?"}))
        .await
        .unwrap();
    assert!(asked.starts_with("Asked."), "{asked}");
    let card = job_thread(&room, "job-ask", 1).await;
    assert_eq!(kinds(&card), ["human_action"]);
    assert_eq!(card[0]["status"], "pending");
    assert_eq!(tape(&room, "ada"), [] as [Value; 0], "not on the DM");
    let action = card[0]["actionId"].as_str().unwrap().to_string();

    room.answer_human(
        "ada",
        &action,
        HumanAnswer::Done,
        Some("the blue one".to_string()),
    )
    .unwrap();
    let heard = heard(&prompts, 1).await;
    assert!(heard[0].contains("the blue one"), "{heard:?}");
    let events = job_thread(&room, "job-ask", 4).await;
    assert_eq!(
        kinds(&events),
        ["human_action", "delivery", "agent", "turn"]
    );
    let delivery = events
        .iter()
        .rfind(|event| event["kind"] == "delivery")
        .unwrap();
    assert_eq!(
        delivery["from"],
        json!({"thread": "job-ask", "kind": "job", "request": action})
    );
    until("the delivery is read", || {
        job_thread_now(&room, "job-ask")
            .iter()
            .rfind(|event| event["kind"] == "delivery")
            .is_some_and(|event| event["receipt"] == "read")
    })
    .await;
    assert!(
        job_thread_now(&room, "job-ask")
            .iter()
            .any(|event| event["kind"] == "human_action" && event["status"] == "done")
    );
    assert_eq!(
        tape(&room, "ada"),
        [] as [Value; 0],
        "nothing reached the DM"
    );
}

/// A job's question waits on the person where a work thread's does: the
/// teammate's roster row says so as the card lands, which lights the
/// conversation's menu key, and still does once the job has ended with it
/// up, as a one-time job that asked and finished does. The answer then
/// reaches the main conversation, and nothing waits any more.
#[tokio::test]
async fn a_jobs_question_waits_on_the_person_in_the_roster_until_answered() {
    let agents = Fake::new(Scripted::new(Vec::new()));
    let mut job = due_job("job-q", ScheduleKind::Schedule, "book the crane", false, 0);
    job.next_at = now_ms() + 3_600_000;
    job.when = Some(job.next_at);
    let room = room_due("schedule-question", agents, job.clone());
    let tools = TeammateTools::new(&room, "ada")
        .with_capability(room.capability_lease("ada"))
        .for_job("job-q");
    assert!(!room.threads_waiting("ada"), "nothing asked yet");
    let mut infos = room.info_changes.subscribe();

    tools
        .call("ask_question", &json!({"question": "Book the blue crane?"}))
        .await
        .unwrap();
    let card = job_thread(&room, "job-q", 1).await;
    assert_eq!(kinds(&card), ["human_action"]);
    assert!(
        std::iter::from_fn(|| infos.try_recv().ok()).any(|info| info.persona_id == "ada"),
        "the roster row is told as the card lands"
    );
    assert!(
        room.threads_waiting("ada"),
        "the job's card waits on the person"
    );

    // The job ran its one firing and ended, its question still up.
    job.ended_at = Some(now_ms());
    crate::room::append_schedule(&room.log, &job).unwrap();
    assert!(
        room.threads_waiting("ada"),
        "an ended job's card still waits on the person"
    );

    let action = card[0]["actionId"].as_str().unwrap().to_string();
    room.answer_human("ada", &action, HumanAnswer::Done, None)
        .unwrap();
    assert!(!room.threads_waiting("ada"), "answered, so not waiting");
}

/// A job is a clone of the home agent: it has the teammate's computer, as a
/// work thread does, unless the teammate made it without.
#[cfg(unix)]
#[tokio::test]
async fn a_job_has_the_computer_unless_it_was_made_without_it() {
    let ComputerRoom { room, agents, .. } =
        computer_room("job-computer", Some("0.10.3"), TWO_RELEASES, true).await;
    let computer = |view: &Persona| view.computer.as_ref().is_some_and(|c| c.enabled);
    let mut built = Vec::new();
    for (id, without) in [
        ("job-whole", None),
        ("job-narrow", Some(vec![crate::contract::Ability::Computer])),
    ] {
        let mut job = due_job(id, ScheduleKind::Loop, "look at the screen", false, 0);
        job.next_at = now_ms() + 3_600_000;
        job.operator_created = true;
        job.without = without;
        crate::room::append_schedule(&room.log, &job).unwrap();
        let before = lock(&agents.views).len();
        room.fire_job(&job).unwrap();
        until("the job's agent is built", || {
            lock(&agents.views).len() > before
        })
        .await;
        built.push(lock(&agents.views).last().cloned().unwrap());
    }
    assert!(computer(&built[0]), "a job has its teammate's computer");
    assert!(!computer(&built[1]), "unless it was made without");
}

/// What a job's thread holds now, its link left out.
fn job_thread_now(room: &Room, job_id: &str) -> Vec<Value> {
    room.log
        .load(&StreamId::Job(job_id.to_string()))
        .into_iter()
        .filter(|event| event["kind"] != "link")
        .collect()
}

/// A firing can wait behind a turn the person started in the job's thread.
/// The check as its turn begins still reads the live grant, and drops an
/// agent-created firing that lost permission while it waited.
#[tokio::test]
async fn a_queued_firing_is_dropped_when_background_work_is_revoked() {
    let gate = Arc::new(Semaphore::new(0));
    let mut driver = Scripted::turns(vec![
        saying("asked", "Looking."),
        saying("fired", "No change."),
    ]);
    driver.gate = Some(gate.clone());
    let agents = Fake::new(driver);
    let prompts = agents.driver.prompts.clone();
    let mut job = due_job(
        "job-revoked",
        ScheduleKind::Loop,
        "check the crane",
        true,
        0,
    );
    job.next_at = now_ms() + 3_600_000;
    let room = room_due("schedule-queue-revoked", agents, job.clone());

    room.prompt_job("job-revoked", "how is it going?", None)
        .await
        .unwrap();
    heard(&prompts, 1).await;
    room.fire_job(&job).unwrap();
    job_thread(&room, "job-revoked", 2).await;

    let mut teammate = persona("ada");
    teammate.background_work = false;
    enrol(&room.log, &teammate);
    // One permit lets out one update; the firing's turn would need its own.
    gate.add_permits(10);
    until("the person's turn ended", || {
        room.log
            .load(&StreamId::Job("job-revoked".to_string()))
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(
        lock(&prompts).len(),
        1,
        "the firing never reached the agent"
    );
    let firings = room
        .log
        .load(&StreamId::Job("job-revoked".to_string()))
        .into_iter()
        .filter(|event| event["kind"] == "user" && event.get("scheduled").is_some())
        .count();
    assert_eq!(
        firings, 1,
        "the firing remains a durable fact though no turn ran"
    );
}

/// A job's agent whose lease went stale while it ran (its teammate's main
/// conversation turned over, say) is not handed the next line because more
/// lines wait behind it: that line gets an agent of its own, under the
/// authority there is then.
#[tokio::test]
async fn a_stale_job_agent_is_rebuilt_for_the_next_line_whatever_waits_behind_it() {
    let gate = Arc::new(Semaphore::new(0));
    let mut driver = Scripted::new(saying("said", "Noted."));
    driver.gate = Some(gate.clone());
    let agents = Fake::new(driver);
    let prompts = agents.driver.prompts.clone();
    let mut job = due_job("job-stale", ScheduleKind::Loop, "check the crane", true, 0);
    job.next_at = now_ms() + 3_600_000;
    let room = room_due("schedule-stale-agent", agents.clone(), job);

    room.prompt_job("job-stale", "first", None).await.unwrap();
    heard(&prompts, 1).await;
    for line in ["second", "third"] {
        room.prompt_job("job-stale", line, None).await.unwrap();
    }
    assert_eq!(agents.tools().len(), 1);
    room.stop_with_capability("ada");
    // The first turn's three updates, and no more: the second waits at the
    // gate once it has begun.
    gate.add_permits(3);
    heard(&prompts, 2).await;
    assert_eq!(
        agents.tools().len(),
        2,
        "the second line's turn runs on a fresh agent"
    );
    gate.add_permits(10);
    heard(&prompts, 3).await;
}

/// A helper of a scheduled job's agent still waits on the person when the
/// firing's turn ends: the job keeps its agent, so the card on its thread can
/// be answered, and lets it go at the sweep once it has been.
#[tokio::test]
async fn a_jobs_helper_that_waits_on_the_person_keeps_the_agent_until_it_is_answered() {
    let (driver, asides) = Scripted::new(saying("said", "A helper is on it.")).with_asides();
    let agents = Fake::new(driver);
    agents.awaiting("h1");
    let job = due_job(
        "job-helper",
        ScheduleKind::Loop,
        "check the crane",
        false,
        0,
    );
    let room = room_due("schedule-helper-card", agents, job);
    asides
        .send(Update::Permission {
            request_id: "h1".to_string(),
            title: "Run cargo publish".to_string(),
            options: vec![PermissionOption {
                option_id: "once".to_string(),
                name: "Allow once".to_string(),
                kind: None,
            }],
        })
        .unwrap();
    let thread = || room.log.load(&StreamId::Job("job-helper".to_string()));
    until("the firing's turn is over", || {
        thread().iter().any(|event| event["kind"] == "turn")
    })
    .await;
    let id = ThreadId::job("job-helper");
    until("the job is at rest with its agent", || {
        room.idle_jobs()
            .iter()
            .any(|(thread, _, working)| *thread == id && !working)
    })
    .await;
    assert!(room.job_cards_waiting("ada"));
    room.park_job("job-helper");
    room.answer_job_permission("job-helper", "h1", "once")
        .unwrap();
    let card = thread()
        .into_iter()
        .find(|event| event["id"] == "perm:h1")
        .unwrap();
    assert_eq!(card["decision"], "once");
    room.park_job("job-helper");
    assert!(room.idle_jobs().iter().all(|(thread, ..)| *thread != id));
}

/// A job cancelled while its turn asks for something leaves no open question
/// in the thread it closes: its agent is gone.
#[tokio::test]
async fn a_cancelled_jobs_open_card_expires_with_it() {
    let gate = Arc::new(Semaphore::new(1));
    let agents = Fake::new(
        Scripted::new(vec![
            Update::Permission {
                request_id: "r1".to_string(),
                title: "Run cargo publish".to_string(),
                options: vec![PermissionOption {
                    option_id: "once".to_string(),
                    name: "Allow once".to_string(),
                    kind: None,
                }],
            },
            Update::Turn {
                stop_reason: "end_turn".to_string(),
                usage: None,
            },
        ])
        .gated(gate),
    );
    let job = due_job("job-cancelled", ScheduleKind::Loop, "check", false, 0);
    let room = room_due("schedule-cancelled-card", agents, job);
    let decision = || {
        room.log
            .load(&StreamId::Job("job-cancelled".to_string()))
            .into_iter()
            .find(|event| event["id"] == "perm:r1")
            .map(|card| card["decision"].clone())
    };
    until("the card is up", || decision() == Some(Value::Null)).await;
    room.schedule_cancel("job-cancelled").unwrap();
    until("the card expires", || {
        decision() == Some(Value::from("expired"))
    })
    .await;
}

/// What a message answers is on the line it is written as, and a mark that has
/// gone stale is claimed by nothing.
#[tokio::test]
async fn a_reply_is_stamped_on_its_own_line_and_only_while_the_mark_is_fresh() {
    let room = room("reply", Fake::new(Scripted::new(Vec::new())));
    room.start("ada").await.unwrap();

    room.prompt("ada", "this one", Some("a1".to_string()), None)
        .await
        .unwrap();
    let events = settled(&room, "ada", 1).await;
    assert_eq!(events[0]["replyTo"], "a1");

    let session = room.session("ada").unwrap();
    *lock(&session.pending_reply) = Some(Mark {
        value: "a1".to_string(),
        until: now_ms() - 1,
    });
    room.prompt("ada", "and this one", None, None)
        .await
        .unwrap();
    let events = settled(&room, "ada", 2).await;
    assert_eq!(
        events[1].get("replyTo"),
        None,
        "an expired mark is not claimed by a later, unrelated message"
    );
}

/// The record keeps what was attached, and the driver is handed the same
/// files beside the words rather than inside them — because how an attachment
/// reaches an agent is the driver's answer and not the room's.
#[tokio::test]
async fn attachments_land_on_the_line_and_beside_what_the_driver_hears() {
    let agents = Fake::new(Scripted::new(Vec::new()));
    let prompts = agents.driver.prompts.clone();
    let handed = agents.driver.attachments.clone();
    let room = room("attachments", agents);
    room.start("ada").await.unwrap();

    room.prompt(
        "ada",
        "read these",
        None,
        Some(vec![
            attachment("note.txt", "/tmp/note.txt"),
            attachment("shot.png", "/tmp/shot.png"),
        ]),
    )
    .await
    .unwrap();

    let events = settled(&room, "ada", 1).await;
    assert_eq!(events[0]["attachments"][0]["name"], "note.txt");
    assert_eq!(events[0]["attachments"][1]["path"], "/tmp/shot.png");
    assert_eq!(heard(&prompts, 1).await, ["read these"]);
    let handed = lock(&handed).clone();
    assert_eq!(
        handed[0]
            .iter()
            .map(|attachment| attachment.path.as_str())
            .collect::<Vec<_>>(),
        ["/tmp/note.txt", "/tmp/shot.png"]
    );
}

/// Hotline's own words to a running teammate: the driver hears them, and the
/// conversation has no line saying anybody spoke.
#[tokio::test]
async fn a_nudge_reaches_the_driver_and_never_the_tape() {
    let agents = Fake::new(Scripted::new(vec![Update::Turn {
        stop_reason: "end_turn".to_string(),
        usage: None,
    }]));
    let prompts = agents.driver.prompts.clone();
    let room = room("nudge", agents);
    room.start("ada").await.unwrap();

    room.nudge("ada", "while you were away the user asked you to hurry")
        .unwrap();
    assert_eq!(
        heard(&prompts, 1).await,
        ["while you were away the user asked you to hurry"]
    );

    let events = settled(&room, "ada", 1).await;
    assert_eq!(
        kinds(&events),
        ["turn"],
        "the turn it ran is on the tape; the words that started it are not"
    );
}

/// The job's latest link event, as the stream holds it.
fn job_link(room: &Room, job_id: &str) -> Value {
    room.log
        .load(&StreamId::Job(job_id.to_string()))
        .into_iter()
        .rfind(|event| event["kind"] == "link")
        .unwrap_or_default()
}

/// A job that ends itself in the middle of its first firing, on an agent that
/// reports a session of its own: the turn that finishes afterwards must not
/// reopen the thread the end closed, and the agent's report stays in the link.
#[tokio::test]
async fn a_job_that_ends_itself_on_its_first_firing_keeps_its_report_in_its_closing_link() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(Scripted::new(saying("s", "wrapping up")).gated(gate.clone()));
    agents.reporting("child-1", false);
    let prompts = agents.driver.prompts.clone();
    let log = scratch("job-self-end");
    let mut teammate = persona("ada");
    teammate.backend_id = "claude".to_string();
    enrol(&log, &teammate);
    let job = due_job("job-self", ScheduleKind::Loop, "watch the order", false, 1);
    crate::room::append_schedule(&log, &job).unwrap();
    let room = Room::with_agents(log, Arc::new(DeskKeys), agents);

    heard(&prompts, 1).await;
    room.schedule_done("job-self", "The order shipped.")
        .unwrap();
    gate.add_permits(3);
    until("the turn that ended it is written", || {
        room.log
            .load(&StreamId::Job("job-self".to_string()))
            .iter()
            .any(|event| event["kind"] == "turn")
    })
    .await;
    until("the job lets go of its thread", || {
        lock(&room.job_threads).is_empty()
    })
    .await;

    let last = job_link(&room, "job-self");
    assert_eq!(last["state"], "closed", "{last:#}");
    assert_eq!(
        last["end"], "agent",
        "the end the job made is the end the link keeps: {last:#}"
    );
    assert_eq!(last["outcome"], "The order shipped.", "{last:#}");
}

/// A one-shot is not ended while its one firing runs: the person can still
/// talk to its thread, and the record ends when the firing does.
#[tokio::test]
async fn a_jobs_last_firing_is_not_ended_until_it_is_over() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::turns(vec![saying("a", "working"), saying("b", "ok")]).gated(gate.clone()),
    );
    let prompts = agents.driver.prompts.clone();
    let job = due_job("job-last", ScheduleKind::Schedule, "do the thing", false, 1);
    let room = room_due("schedule-last-running", agents, job);

    heard(&prompts, 1).await;
    let running = crate::room::all_jobs(&room.log);
    assert_eq!(running[0].ended_at, None, "the firing is still running");
    room.prompt_job("job-last", "how is it going?", None)
        .await
        .expect("a job whose last firing runs still hears the person");
    assert!(room.job_lives("job-last"));

    gate.add_permits(10);
    until("the record ends with the last firing", || {
        crate::room::all_jobs(&room.log)[0].ended_at.is_some()
    })
    .await;
    assert_eq!(crate::room::schedules(&room.log), [] as [ScheduledJob; 0]);
}

/// A record written before the last firing was marked loads as it did.
#[test]
fn a_job_record_from_before_the_final_firing_marker_loads() {
    let old = json!({
        "kind": "schedule", "id": "old", "personaId": "ada", "prompt": "p",
        "nextAt": 5, "createdAt": 1, "every": 60000,
    });
    let jobs = crate::room::jobs(&[old]);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].ended_at, None);
}

/// The sweep found a job idle, but a turn was claimed before it acted: the
/// agent of that turn is not let go of.
#[tokio::test]
async fn the_sweep_does_not_park_an_agent_whose_turn_has_begun() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(Scripted::new(saying("s", "working")).gated(gate.clone()));
    let prompts = agents.driver.prompts.clone();
    let job = due_job("job-sweep", ScheduleKind::Loop, "check", false, 1);
    let room = room_due("schedule-sweep-recheck", agents, job);

    heard(&prompts, 1).await;
    room.park_job("job-sweep");
    let live = lock(&room.job_threads).get("job-sweep").cloned().unwrap();
    assert!(
        live.has_agent(),
        "a turn that has begun keeps the agent it runs on"
    );
    gate.add_permits(10);
}

/// Two hours and some, the most a loop's run may be late, and more.
const TOO_LATE: i64 = 3 * 3_600_000;
/// Late, but not too late.
const LATE: i64 = 2 * 3_600_000 - 5 * 60_000;

/// The job once the clock has done with its missed time: the loop's latest
/// skip is on it, or a firing is on its thread.
async fn skipped(room: &Room, job_id: &str) -> ScheduledJob {
    until("the clock skips the late run", || {
        crate::room::schedules(&room.log)
            .iter()
            .any(|job| job.id == job_id && job.skipped.is_some())
    })
    .await;
    crate::room::schedules(&room.log)
        .into_iter()
        .find(|job| job.id == job_id)
        .expect("the loop is still on the stream")
}

fn firings(room: &Room, job_id: &str) -> usize {
    room.log
        .load(&StreamId::Job(job_id.to_string()))
        .into_iter()
        .filter(|event| event["kind"] == "user")
        .count()
}

/// A loop whose time passed more than two hours before the desk could run
/// it, as when the desk was closed or the machine asleep, does not run: it
/// moves to its next time, its count unspent, and keeps which time it
/// skipped and when.
#[tokio::test]
async fn a_loop_run_more_than_two_hours_late_is_skipped_to_its_next_time() {
    let agents = Fake::new(Scripted::new(saying("s", "should not run")));
    let prompts = agents.driver.prompts.clone();
    let mut job = due_job("job-stale", ScheduleKind::Loop, "sweep", false, TOO_LATE);
    job.times = Some(2);
    let slot = job.next_at;
    let started = now_ms();
    let room = room_due("schedule-too-late", agents, job);

    let job = skipped(&room, "job-stale").await;
    let skip = job.skipped.expect("the skip is kept");
    assert_eq!(skip.slot, slot);
    assert!(skip.at >= started);
    assert!(job.next_at > skip.at, "the loop waits for its next time");
    assert_eq!(job.times, Some(2), "a skipped run spends no count");
    assert_eq!(job.ended_at, None);
    assert_eq!(firings(&room, "job-stale"), 0);
    assert!(lock(&prompts).is_empty());
}

/// Late by less than two hours, a loop's missed time runs, once.
#[tokio::test]
async fn a_loop_run_less_than_two_hours_late_runs_once() {
    let agents = Fake::new(Scripted::new(saying("s", "caught up")));
    let job = due_job("job-late", ScheduleKind::Loop, "sweep", false, LATE);
    let room = room_due("schedule-late", agents, job);

    let events = job_thread(&room, "job-late", 3).await;
    assert_eq!(events[0]["text"], "sweep");
    let living = crate::room::schedules(&room.log);
    assert_eq!(living[0].skipped, None);
    assert!(living[0].next_at > now_ms());
    assert_eq!(firings(&room, "job-late"), 1);
}

/// A calendar loop missed by more than two hours moves to its next time of
/// day, not to an interval after the skip.
#[tokio::test]
async fn a_calendar_loop_missed_by_more_than_two_hours_waits_for_its_next_time() {
    use chrono::TimeZone;
    let agents = Fake::new(Scripted::new(saying("s", "should not run")));
    let mut job = due_job("job-noon", ScheduleKind::Loop, "lunch", false, TOO_LATE);
    job.every = Some(86_400_000);
    job.calendar = Some(crate::contract::Calendar {
        at: "12:00".to_string(),
        days: vec![
            crate::contract::CalendarDay::Mon,
            crate::contract::CalendarDay::Tue,
            crate::contract::CalendarDay::Wed,
            crate::contract::CalendarDay::Thu,
            crate::contract::CalendarDay::Fri,
            crate::contract::CalendarDay::Sat,
            crate::contract::CalendarDay::Sun,
        ],
    });
    let room = room_due("schedule-calendar-too-late", agents, job);

    let job = skipped(&room, "job-noon").await;
    let next = chrono::Local.timestamp_millis_opt(job.next_at).unwrap();
    assert_eq!(next.format("%H:%M").to_string(), "12:00");
    assert!(job.next_at > now_ms());
    assert_eq!(firings(&room, "job-noon"), 0);
}

/// A one-shot has no next time to wait for: however late, it runs once.
#[tokio::test]
async fn a_one_shot_runs_once_however_late() {
    let agents = Fake::new(Scripted::new(saying("s", "done late")));
    let job = due_job(
        "job-once-late",
        ScheduleKind::Schedule,
        "say the word",
        false,
        TOO_LATE,
    );
    let room = room_due("schedule-once-too-late", agents, job);

    let events = job_thread(&room, "job-once-late", 3).await;
    assert_eq!(events[0]["text"], "say the word");
    assert_eq!(firings(&room, "job-once-late"), 1);
}

/// Background work switched off past a loop's time and on again more than
/// two hours later skips that run rather than running it late.
#[tokio::test]
async fn a_loop_paused_past_its_time_by_more_than_two_hours_skips_it_when_resumed() {
    let agents = Fake::new(Scripted::new(saying("s", "should not run")));
    let prompts = agents.driver.prompts.clone();
    let job = due_job("job-resumed", ScheduleKind::Loop, "sweep", false, TOO_LATE);
    let room = room_due_with_grant("schedule-resumed", agents, job, false);
    assert_eq!(
        crate::room::schedules(&room.log)[0].skipped,
        None,
        "a paused loop is left as it was"
    );

    let mut teammate = persona("ada");
    teammate.background_work = true;
    enrol(&room.log, &teammate);
    room.reattach("ada").await.unwrap();

    let job = skipped(&room, "job-resumed").await;
    assert!(job.next_at > now_ms());
    assert_eq!(firings(&room, "job-resumed"), 0);
    assert!(lock(&prompts).is_empty());
}

/// What a job's run is told, its preamble and its firing's line, names only
/// Hotline tools its agent is served, and leaves out none it is served that
/// a teammate's own conversation is told of. A loop's firing says Hotline
/// repeats it; a one-shot's that it is the only run.
#[tokio::test]
async fn a_jobs_run_is_told_only_the_tools_it_has_and_that_it_repeats_by_itself() {
    use crate::mcp::server::{TeammateTools, how_to_use, tools_named};
    let room = room("job-told", Fake::new(Scripted::new(Vec::new())));
    let offered = TeammateTools::new(&room, "ada")
        .for_job("job-told")
        .offered_names();
    for lacking in ["schedule", "loop", "react", "open_link", "new_chapter"] {
        assert!(
            !offered.iter().any(|name| name == lacking),
            "a job is served no {lacking}: {offered:?}"
        );
    }
    let mut weekdays = due_job("job-told", ScheduleKind::Loop, "read the alerts", true, 0);
    weekdays.calendar = Some(crate::contract::Calendar {
        at: "09:00".to_string(),
        days: vec![
            crate::contract::CalendarDay::Mon,
            crate::contract::CalendarDay::Tue,
            crate::contract::CalendarDay::Wed,
            crate::contract::CalendarDay::Thu,
            crate::contract::CalendarDay::Fri,
        ],
    });
    let once = due_job("job-once", ScheduleKind::Schedule, "say the word", false, 0);
    let looping =
        super::job_thread::firing_text(&weekdays, &super::schedule::run_of(&weekdays), false, None);
    let only = super::job_thread::firing_text(&once, &super::schedule::run_of(&once), true, None);
    assert!(
        looping.contains("Hotline runs this job again by itself until it ends (Weekdays at 09:00): nothing needs scheduling or re-arming."),
        "{looping}"
    );
    assert!(only.contains("This is the job's only run"), "{only}");

    let everything = tools_named(&how_to_use(&|_| true));
    // On a desk with a browser of its own, a job is served `browser` too,
    // and is told of it; this room has none, so that desk is this one with
    // `browser` added.
    for desk_browser in [false, true] {
        let mut served = offered.clone();
        if desk_browser {
            served.push("browser".to_string());
        }
        let has = |name: &str| served.iter().any(|tool| tool == name);
        let told = format!(
            "{}\n\n{looping}\n\n{only}",
            super::job_thread::job_preamble(
                &persona("ada"),
                Some(Reach::Workspace),
                &[],
                desk_browser,
                &served,
            )
        );
        let named = tools_named(&told);
        for name in &named {
            assert!(has(name), "a job's run is told of `{name}`, which it lacks");
        }
        for name in everything.iter().filter(|name| has(name)) {
            assert!(
                named.contains(name),
                "a job's run has `{name}` and is not told of it"
            );
        }
    }
}

const NEVER_CONNECTED: crate::driver::ToolsSeen = crate::driver::ToolsSeen {
    connected: false,
    listed: false,
    called: false,
};

/// One firing of a loop on an agent that says it did `seen` with Hotline's
/// tools, run to its end.
async fn fired_seeing(name: &str, seen: &[crate::driver::ToolsSeen]) -> (Arc<Room>, Arc<Fake>) {
    let agents = Fake::new(Scripted::new(saying("s", "checked")).seeing(seen));
    let job = due_job(name, ScheduleKind::Loop, "check the crane", false, 1);
    let room = room_due(name, agents.clone(), job);
    turn_ended(&room, name, 1).await;
    (room, agents)
}

async fn turn_ended(room: &Room, job_id: &str, turns: usize) {
    until("the job's turn ends", || {
        room.log
            .load(&StreamId::Job(job_id.to_string()))
            .iter()
            .filter(|event| event["kind"] == "turn")
            .count()
            >= turns
    })
    .await;
}

fn notices(room: &Room, job_id: &str) -> Vec<Value> {
    room.log
        .load(&StreamId::Job(job_id.to_string()))
        .into_iter()
        .filter(|event| event["kind"] == "notice")
        .collect()
}

/// A run whose agent listed Hotline's tools had them, whether or not it
/// used one; one that called a tool without listing them had them too.
/// Neither says anything.
#[tokio::test]
async fn a_run_whose_agent_listed_or_called_hotlines_tools_says_nothing_of_them() {
    let listed = crate::driver::ToolsSeen {
        connected: true,
        listed: true,
        called: false,
    };
    let (room, _) = fired_seeing("job-listed", &[listed]).await;
    assert_eq!(notices(&room, "job-listed"), [] as [Value; 0]);

    let called = crate::driver::ToolsSeen {
        connected: true,
        listed: false,
        called: true,
    };
    let (room, _) = fired_seeing("job-called", &[called]).await;
    assert_eq!(notices(&room, "job-called"), [] as [Value; 0]);
}

/// A run whose agent opened a session on its endpoint and never listed or
/// called the tools says what was seen, once, quietly, and claims no more:
/// the harness may hold a list from before and have needed none.
#[tokio::test]
async fn a_run_whose_agent_connected_but_never_listed_hotlines_tools_says_so_once() {
    let connected = crate::driver::ToolsSeen {
        connected: true,
        listed: false,
        called: false,
    };
    let (room, agents) = fired_seeing("job-connected", &[connected]).await;
    let said = notices(&room, "job-connected");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0]["level"], "info");
    assert_eq!(
        said[0]["text"],
        "This run's agent connected to Hotline's tools but never listed or used them."
    );
    assert_eq!(
        lock(&agents.driver.prompts).len(),
        1,
        "the firing is not run again"
    );
    assert!(crate::room::schedules(&room.log)[0].next_at > now_ms());
}

/// A run whose agent never came to its endpoint says that instead.
#[tokio::test]
async fn a_run_whose_agent_never_connected_to_hotlines_tools_says_so_once() {
    let (room, agents) = fired_seeing("job-unconnected", &[NEVER_CONNECTED]).await;
    let said = notices(&room, "job-unconnected");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(
        said[0]["text"],
        "This run's agent never connected to Hotline's tools, so it could not use them. Its next run starts a new session."
    );
    assert_eq!(
        lock(&agents.driver.prompts).len(),
        1,
        "the firing is not run again"
    );
    assert!(crate::room::schedules(&room.log)[0].next_at > now_ms());
}

/// A firing's line goes to its agent as soon as the agent is up: what it
/// did with Hotline's tools is asked only once the turn is over.
#[tokio::test]
async fn a_firings_line_is_sent_without_waiting_on_hotlines_tools() {
    let (_, agents) = fired_seeing("job-prompt-first", &[NEVER_CONNECTED]).await;
    assert_eq!(
        lock(&agents.driver.prompts_at_seen).first().copied(),
        Some(1),
        "the line was sent before the tools were asked about"
    );
}

/// A firing the person stopped moments after it began had no time to take
/// the tools: it is not said to have lacked them.
#[tokio::test]
async fn a_firing_stopped_soon_after_it_began_is_not_said_to_lack_hotlines_tools() {
    let gate = Arc::new(Semaphore::new(0));
    let agents = Fake::new(
        Scripted::new(saying("s", "checked"))
            .gated(gate)
            .on_cancel(vec![Update::Turn {
                stop_reason: "cancelled".into(),
                usage: None,
            }])
            .seeing(&[NEVER_CONNECTED]),
    );
    let prompts = agents.driver.prompts.clone();
    let job = due_job("job-stopped-soon", ScheduleKind::Loop, "check", false, 1);
    let room = room_due("job-stopped-soon", agents, job);
    heard(&prompts, 1).await;
    room.cancel_job_turn("job-stopped-soon").unwrap();
    turn_ended(&room, "job-stopped-soon", 1).await;
    until("the stop is said", || {
        !notices(&room, "job-stopped-soon").is_empty()
    })
    .await;
    let said: Vec<Value> = notices(&room, "job-stopped-soon")
        .into_iter()
        .map(|notice| notice["text"].clone())
        .collect();
    assert_eq!(
        said,
        [json!(
            "Stopped. The job keeps its schedule and runs again at its next time."
        )]
    );
}

/// The sessions each agent of a job was opened on: one firing whose agent
/// did `seen` with Hotline's tools, then two lines the person says in the
/// thread, each to an agent built afresh. The thread's saved session at the
/// start is `saved-session`; each child reopens what it is handed and calls
/// its own session `child-session`.
async fn sessions_after(name: &str, seen: crate::driver::ToolsSeen) -> Vec<Vec<String>> {
    let agents = Fake::new(
        Scripted::turns(vec![
            saying("a", "checked"),
            saying("b", "noted"),
            saying("c", "noted again"),
        ])
        .seeing(&[seen]),
    );
    agents.reporting("child-session", true);
    let job = due_job(name, ScheduleKind::Loop, "check the crane", false, 1);
    let log = scratch(name);
    let mut teammate = persona("ada");
    teammate.background_work = true;
    teammate.backend_id = "codex-acp".to_string();
    enrol(&log, &teammate);
    crate::room::append_schedule(&log, &job).unwrap();
    log.append(
        &StreamId::Job(name.to_string()),
        &crate::thread::Link {
            id: "link".to_string(),
            ts: job.created_at,
            thread: ThreadId::job(name),
            persona_id: Some("ada".to_string()),
            title: "check the crane".to_string(),
            state: crate::thread::ThreadState::Parked,
            outcome: None,
            at: None,
            note: None,
            binding: Some(crate::thread::AgentBinding {
                backend_id: "codex-acp".to_string(),
                session_id: "saved-session".to_string(),
            }),
            elapsed_ms: None,
            opener: None,
            handoff_ended: false,
            asked_in: None,
            request: None,
            run_kind: None,
            from_item: None,
        }
        .event(),
    )
    .unwrap();
    let room = Room::with_agents(log, Arc::new(DeskKeys), agents.clone());
    turn_ended(&room, name, 1).await;
    until("the firing's agent is let go of", || {
        lock(&room.job_threads)
            .get(name)
            .is_none_or(|live| !live.has_agent())
    })
    .await;
    room.prompt_job(name, "anything new?", None).await.unwrap();
    turn_ended(&room, name, 2).await;
    room.park_job(name);
    room.prompt_job(name, "and now?", None).await.unwrap();
    turn_ended(&room, name, 3).await;
    lock(&agents.views)
        .iter()
        .map(|view| {
            view.session_checkpoints
                .iter()
                .map(|checkpoint| checkpoint.session_id.clone())
                .collect()
        })
        .collect()
}

/// After a run whose agent never connected to Hotline's tools, the job's
/// next agent opens a new session rather than the saved one; that new
/// session is then the one saved, and the agent after reopens it. The rule
/// makes one fresh start, not a habit.
#[tokio::test]
async fn the_run_after_one_that_never_connected_opens_a_new_session_once() {
    assert_eq!(
        sessions_after("job-new-session", NEVER_CONNECTED).await,
        [
            vec!["saved-session".to_string()],
            Vec::new(),
            vec!["child-session".to_string()],
        ]
    );
}

/// A run whose agent connected and never listed or called the tools keeps
/// its saved session: the next agent reopens it.
#[tokio::test]
async fn the_run_after_one_that_connected_but_never_listed_reopens_its_session() {
    let connected = crate::driver::ToolsSeen {
        connected: true,
        listed: false,
        called: false,
    };
    assert_eq!(
        sessions_after("job-kept-session", connected).await,
        [
            vec!["saved-session".to_string()],
            vec!["child-session".to_string()],
            vec!["child-session".to_string()],
        ]
    );
}
