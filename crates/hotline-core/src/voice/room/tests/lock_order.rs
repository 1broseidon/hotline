use super::*;
use crate::contract::ThreadId;
use std::sync::mpsc as std_mpsc;

/// How long the two sides have to finish before the test calls it a hang.
const HANG: Duration = Duration::from_secs(10);
/// How many calls are started, each replacing the one before.
const STARTS: usize = 300;

/// A second call to a teammate never leaves the desk waiting on itself.
/// Starting a call writes its link into the teammate's chat, a write that
/// reads the room's voice slot, and the room reads that slot to ask the
/// call list about a thread whenever a turn runs. Neither holds what the
/// other waits on. Here both happen at once and over and over: calls started to
/// Mack, each replacing the last, while the room keeps asking whether the
/// lead is on a call. Both sides finish. Each side runs on a thread of its
/// own and reports back, so a desk stuck on its locks fails this test
/// rather than hanging the run.
#[test]
fn calls_started_while_the_room_asks_about_them_never_wait_on_each_other() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let (root, desk, calls, persona) = runtime.block_on(async {
        let (root, desk, calls) = desk(services());
        let persona = mack(&desk).await;
        (root, desk, calls, persona)
    });
    // The one teammate leads, so asking about a lead's call reads the calls.
    assert_eq!(
        hotline_room::room::team_lead(&desk.log).as_deref(),
        Some(persona.as_str())
    );
    let stop = Arc::new(AtomicBool::new(false));
    let asks = Arc::new(AtomicUsize::new(0));
    let (done, finished) = std_mpsc::channel::<(&'static str, usize)>();

    let asker = {
        let (room, persona, stop, asks, done) = (
            desk.test_room(),
            persona.clone(),
            stop.clone(),
            asks.clone(),
            done.clone(),
        );
        std::thread::spawn(move || {
            let thread = ThreadId::call(Uuid::new_v4().to_string());
            while !stop.load(Ordering::SeqCst) {
                room.lead_call(&persona, &thread);
                asks.fetch_add(1, Ordering::SeqCst);
            }
            let _ = done.send(("asked", asks.load(Ordering::SeqCst)));
        })
    };
    let starter = {
        let calls = calls.clone();
        let handle = runtime.handle().clone();
        std::thread::spawn(move || {
            let _runtime = handle.enter();
            for _ in 0..STARTS {
                calls
                    .start_target(
                        &Uuid::new_v4().to_string(),
                        Some(persona.clone()),
                        false,
                        desk.clone(),
                    )
                    .unwrap();
            }
            let _ = done.send(("started", STARTS));
        })
    };

    let started = finished.recv_timeout(HANG);
    // On a hang, whether the room is still asking tells two sides waiting
    // on each other from one side kept out by the other.
    let asking = started.is_err().then(|| {
        let before = asks.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(1));
        (before, asks.load(Ordering::SeqCst) - before)
    });
    stop.store(true, Ordering::SeqCst);
    let asked = finished.recv_timeout(Duration::from_secs(2));
    let (Ok(first), Ok(second)) = (started, asked) else {
        // A stuck thread cannot be ended from here: the runtime and both
        // threads are let go of, so the test fails instead of waiting on them.
        runtime.shutdown_background();
        let (before, more) = asking.unwrap_or_default();
        panic!(
            "starting calls and asking about them waited on each other for {}s: \
             the room asked {before} times, and {more} more in the next second",
            HANG.as_secs(),
        );
    };
    let mut sides = [first, second];
    sides.sort_unstable();
    assert_eq!(sides[1], ("started", STARTS));
    assert!(sides[0].1 > 0, "the room never asked: {sides:?}");
    asker.join().unwrap();
    starter.join().unwrap();

    // Every call but the last was replaced, and the last is still going.
    assert!(calls.is_up(&calls.quiet()[0].0));
    assert_eq!(calls.quiet().len(), 1);
    runtime.shutdown_timeout(Duration::from_secs(5));
    drop(root);
}

/// A second call to a teammate replaces the first as it did when a start
/// wrote with the call list held: the first ends as replaced and its end is
/// kept on its thread, and each call has its own link in the teammate's chat.
#[tokio::test]
async fn a_second_call_to_a_teammate_ends_the_first_and_keeps_both_on_record() {
    let (_root, desk, calls, first, persona, _rx, _fake) = direct_call().await;
    let second = Uuid::new_v4().to_string();
    calls
        .start_target(&second, Some(persona.clone()), false, desk.clone())
        .unwrap();
    assert!(matches!(
        calls.subscribe(&first).unwrap().0,
        VoiceEvent::State {
            state: VoiceState::Ended,
            reason: Some(VoiceEndReason::Replaced),
            ..
        }
    ));
    assert!(calls.is_up(&second));
    until("the first call's end is recorded", || {
        desk.log
            .load(&StreamId::Call(first.clone()))
            .iter()
            .any(|event| {
                event["kind"] == "notice"
                    && event["text"] == "Voice disconnected. This thread stays open."
            })
    })
    .await;
    let linked: Vec<_> = desk
        .log
        .load(&StreamId::Tape(persona.clone()))
        .into_iter()
        .filter(|event| event["kind"] == "link" && event["threadKind"] == "call")
        .map(|event| event["thread"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(linked, [first, second.clone()]);
    calls.end(&second).unwrap();
}
