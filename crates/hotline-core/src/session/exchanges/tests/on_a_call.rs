//! A teammate stopped while the person is talking on a call: what the stop
//! ends of the teammates' exchanges and what the call keeps of the person's
//! words never wait on each other.

use super::*;
use crate::contract::VoiceInputMode;
use crate::session::peers::COLLAB_REQUEST_PREFIX;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc as std_mpsc;
use std::time::Instant;

/// How long the two sides have to finish before the test calls it a hang.
const HANG: Duration = Duration::from_secs(10);

/// Ada with her own folders and Bob with the whole machine, so Ada's item
/// to Bob waits on the person's first-contact card; the desk's calls wired
/// to the room.
fn up_room_with_calls(name: &str) -> (Arc<Room>, Arc<crate::voice::Calls>) {
    let log = scratch(name);
    let mut ada = persona("ada");
    ada.name = "Ada".to_string();
    ada.reach = None;
    enrol(&log, &ada);
    let mut bob = persona("bob");
    bob.name = "Bob".to_string();
    bob.reach = Some(crate::contract::Reach::Machine);
    enrol(&log, &bob);
    let room = Room::with_agents(log, Arc::new(DeskKeys), answering());
    let vault = Arc::new(
        crate::vault::Vault::open_with_store(
            room.log.root(),
            room.log.clone(),
            Arc::new(crate::credentials::MemoryStore::default()),
        )
        .unwrap(),
    );
    let calls = crate::voice::Calls::new(
        room.log.clone(),
        crate::voice::room::RoomSide::new(Arc::downgrade(&room), vault),
        Some(crate::voice::tests::services()),
    );
    room.set_voice(&calls);
    (room, calls)
}

/// Whether Ada's first-contact card to Bob is still up, unanswered.
fn card_up(room: &Room) -> bool {
    room.tape("ada").into_iter().any(|event| {
        event["kind"] == "permission"
            && event["requestId"]
                .as_str()
                .is_some_and(|id| id.starts_with(COLLAB_REQUEST_PREFIX))
            && event.get("decision").is_none()
    })
}

/// The person talks to Ada on a call, line after line, while Bob is stopped
/// with Ada's first-contact card to him still up and a request between the
/// two pending. The stop expires the card while it holds the exchanges, and
/// each of the person's lines counts as heard for the exchanges while the
/// call keeps it. Both finish. Each side runs on a thread of its own and
/// reports back, so a desk stuck on its locks fails this test rather than
/// hanging the run.
#[test]
fn stopping_a_teammate_while_the_person_talks_on_a_call_never_waits_on_the_call() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let (room, calls, call) = runtime.block_on(async {
        let (room, calls) = up_room_with_calls("stop-while-on-a-call");
        let call = uuid::Uuid::new_v4().to_string();
        calls
            .start_with_input(
                &call,
                Some("ada".into()),
                false,
                VoiceInputMode::Text,
                Arc::new(crate::wire::tests::CoreHandle { room: room.clone() }),
            )
            .unwrap();
        crate::session::tests::send_past_card(
            &room,
            "ada",
            json!({"to":["bob"],"title":"look","message":"look","wants":"answer"}),
        )
        .await
        .unwrap();
        until("Ada's first-contact card is up", || card_up(&room)).await;
        let mut pair = room.exchange_pair("ada~bob").unwrap_or(Pair {
            id: "ada~bob".into(),
            a: "ada".into(),
            b: "bob".into(),
            exchanges: 0,
            paused: false,
            stopped: false,
            requests: Vec::new(),
            newer: Newer::default(),
        });
        pair.requests
            .push(saved_request("pending", Intent::Handoff, Phase::Queued));
        room.save_pair(&pair).unwrap();
        (room, calls, call)
    });

    let stop = Arc::new(AtomicBool::new(false));
    let heard = Arc::new(AtomicUsize::new(0));
    let (done, finished) = std_mpsc::channel::<&'static str>();
    let talker = {
        let (calls, stop, heard, done) = (calls, stop.clone(), heard.clone(), done.clone());
        let handle = runtime.handle().clone();
        std::thread::spawn(move || {
            let _runtime = handle.enter();
            while !stop.load(Ordering::SeqCst) {
                calls.front_heard(&call, "Is the harbour plan ready?");
                heard.fetch_add(1, Ordering::SeqCst);
            }
            let _ = done.send("talked");
        })
    };
    let stopper = {
        let (room, heard, done) = (room.clone(), heard.clone(), done);
        let handle = runtime.handle().clone();
        std::thread::spawn(move || {
            let _runtime = handle.enter();
            let started = Instant::now();
            while heard.load(Ordering::SeqCst) < 3 && started.elapsed() < HANG {
                std::thread::yield_now();
            }
            room.invalidate("bob").unwrap();
            let _ = done.send("stopped");
        })
    };

    let stopped = finished.recv_timeout(HANG);
    let talking = stopped.is_err().then(|| {
        let before = heard.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(1));
        (before, heard.load(Ordering::SeqCst) - before)
    });
    stop.store(true, Ordering::SeqCst);
    let talked = finished.recv_timeout(Duration::from_secs(2));
    let (Ok(first), Ok(second)) = (stopped, talked) else {
        // A stuck thread cannot be ended from here: the runtime and both
        // threads are let go of, so the test fails instead of waiting on them.
        runtime.shutdown_background();
        let (before, more) = talking.unwrap_or_default();
        panic!(
            "stopping Bob and keeping the person's lines waited on each other for {}s: \
             {before} lines kept, and {more} more in the next second",
            HANG.as_secs(),
        );
    };
    assert_eq!((first, second), ("stopped", "talked"));
    talker.join().unwrap();
    stopper.join().unwrap();
    assert!(!card_up(&room), "the stop expired Ada's card");
    assert_eq!(
        room.exchange_pair("ada~bob")
            .unwrap()
            .requests
            .last()
            .unwrap()
            .phase(),
        Phase::Stopped
    );
    runtime.shutdown_timeout(Duration::from_secs(5));
}

/// What the person says on a call to Ada counts as hearing from her, as a
/// typed line does: it clears the count of the teammates' exchanges. It
/// counts once the call has kept the line, not as the room writes it, and
/// what the call says to the person counts for nothing.
#[tokio::test]
async fn a_line_the_person_says_on_a_call_counts_as_hearing_from_them() {
    let (room, calls) = up_room_with_calls("heard-on-a-call");
    let call = uuid::Uuid::new_v4().to_string();
    calls
        .start_with_input(
            &call,
            Some("ada".into()),
            false,
            VoiceInputMode::Text,
            Arc::new(crate::wire::tests::CoreHandle { room: room.clone() }),
        )
        .unwrap();
    seed(
        &room,
        saved_request("counted", Intent::Handoff, Phase::Done),
        5,
        false,
    );
    let count = || room.exchange_pair("ada~bob").unwrap().exchanges;
    calls.front_said(&call, "The build is green.");
    room.call_said(
        &ThreadId::call(&call),
        "ada",
        &json!({"kind":"user","id":"typed","ts":now_ms(),"text":"Written by the room alone."}),
    );
    assert_eq!(
        count(),
        5,
        "neither the call's words nor the room's write count"
    );
    calls.front_heard(&call, "Is the harbour plan ready?");
    assert_eq!(count(), 0, "the person's line on the call counts");
    calls.end(&call).unwrap();
}
