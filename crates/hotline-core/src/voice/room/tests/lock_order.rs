use super::*;
use crate::contract::ThreadId;
use std::sync::mpsc as std_mpsc;

/// How long the starts may go without one finishing before the test calls
/// it a hang. Starts that are still finishing are slow, not stuck: a busy
/// Windows runner takes ten seconds or more for all of them.
const HANG: Duration = Duration::from_secs(10);
/// The longest the starts are given in all, however steadily they finish.
const LONGEST: Duration = Duration::from_mins(2);
/// How many calls are started, each replacing the one before.
const STARTS: usize = 300;

/// A second call to a teammate never leaves the desk waiting on itself.
/// Starting a call writes its link into the teammate's chat, a write that
/// reads the room's voice slot, and the room reads that slot to ask the
/// call list about a thread whenever a turn runs. Neither holds what the
/// other waits on. Here both happen at once and over and over: calls
/// started to Mack, each replacing the last, while the room keeps asking
/// whether the lead is on a call. Both sides finish.
#[test]
fn calls_started_while_the_room_asks_about_them_never_wait_on_each_other() {
    started_while_the_room_asks(1, false);
}

/// Two starts at once take their turns: each call started from either side
/// replaces the one before it, whichever that was, and each has its link in
/// the teammate's chat, while the room keeps asking as above.
#[test]
fn calls_started_from_two_sides_at_once_take_their_turns() {
    started_while_the_room_asks(2, false);
}

/// As above, with each call asking the desk to end the person's turns and a
/// local front set with no address of its own: a start then makes the call's
/// listener under `starting`, asking the call list whether the call is up
/// first, and reads the room's connected providers for the front's server
/// with the call list let go of. Each call has its listener.
#[test]
fn calls_started_from_two_sides_with_the_desk_ending_turns_take_their_turns() {
    started_while_the_room_asks(2, true);
}

/// `starters` threads each start [`STARTS`] calls to Mack while another asks
/// the room whether the lead is on a call. Each side runs on a thread of its
/// own and reports back, so a desk stuck on its locks fails the test rather
/// than hanging the run. With `desk_ends_turns`, each call is a text call
/// whose turns the desk ends, on a desk with a local front set.
fn started_while_the_room_asks(starters: usize, desk_ends_turns: bool) {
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
    if desk_ends_turns {
        // A model and no address: the front's server is looked for among
        // the room's connected providers, and none is found.
        desk.log
            .append(
                &StreamId::Room,
                &crate::room::room_event(
                    "setting",
                    json!({"id": "voice", "value": {"localFront": {"model": "gemma-test"}}}),
                ),
            )
            .unwrap();
    }
    let listened = Arc::new(AtomicUsize::new(0));
    let made = Arc::new(AtomicUsize::new(0));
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
    let starting: Vec<_> = (0..starters)
        .map(|_| {
            let (calls, desk, persona, done, listened, made) = (
                calls.clone(),
                desk.clone(),
                persona.clone(),
                done.clone(),
                listened.clone(),
                made.clone(),
            );
            let handle = runtime.handle().clone();
            std::thread::spawn(move || {
                let _runtime = handle.enter();
                for _ in 0..STARTS {
                    let id = Uuid::new_v4().to_string();
                    let started = if desk_ends_turns {
                        let request = CallRequest {
                            target: Some(persona.clone()),
                            thread: None,
                            stream_audio: false,
                            input_mode: VoiceInputMode::Text,
                            mode: VoiceCallMode::Pipeline,
                            mic_rate: None,
                            endpoint: true,
                            locale: Some("en-US".into()),
                        };
                        calls.start_call(&id, request, desk.clone())
                    } else {
                        calls.start_target(&id, Some(persona.clone()), false, desk.clone())
                    };
                    if started.unwrap().endpoint {
                        listened.fetch_add(1, Ordering::SeqCst);
                    }
                    made.fetch_add(1, Ordering::SeqCst);
                }
                let _ = done.send(("started", STARTS));
            })
        })
        .collect();
    drop(done);

    // Waited on for as long as starts keep finishing: only [`HANG`] with
    // none finished, or [`LONGEST`] in all, is a hang.
    let ceiling = Instant::now() + LONGEST;
    let mut last = (0, Instant::now());
    let mut sides = Vec::new();
    let started: Result<Vec<_>, ()> = loop {
        if sides.len() == starters {
            break Ok(sides);
        }
        match finished.recv_timeout(Duration::from_millis(250)) {
            Ok(side) => sides.push(side),
            Err(std_mpsc::RecvTimeoutError::Timeout) => {
                let so_far = made.load(Ordering::SeqCst);
                if so_far != last.0 {
                    last = (so_far, Instant::now());
                } else if last.1.elapsed() >= HANG || Instant::now() >= ceiling {
                    break Err(());
                }
            }
            Err(std_mpsc::RecvTimeoutError::Disconnected) => break Err(()),
        }
    };
    // On a hang, whether the room is still asking tells two sides waiting
    // on each other from one side kept out by the other.
    let asking = started.is_err().then(|| {
        let before = asks.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(1));
        (before, asks.load(Ordering::SeqCst) - before)
    });
    stop.store(true, Ordering::SeqCst);
    let asked = finished.recv_timeout(Duration::from_secs(2));
    let (Ok(started), Ok(asked)) = (started, asked) else {
        // A stuck thread cannot be ended from here: the runtime and the
        // threads are let go of, so the test fails instead of waiting on them.
        runtime.shutdown_background();
        let (before, more) = asking.unwrap_or_default();
        panic!(
            "starting calls and asking about them waited on each other: {} of {} \
             started, none in the last {}s or past {}s in all; the room asked \
             {before} times, and {more} more in the next second",
            made.load(Ordering::SeqCst),
            STARTS * starters,
            HANG.as_secs(),
            LONGEST.as_secs(),
        );
    };
    assert!(started.iter().all(|side| *side == ("started", STARTS)));
    let each = if desk_ends_turns {
        STARTS * starters
    } else {
        0
    };
    assert_eq!(
        listened.load(Ordering::SeqCst),
        each,
        "each call has its listener"
    );
    assert_eq!(asked.0, "asked");
    assert!(asked.1 > 0, "the room never asked");
    asker.join().unwrap();
    for starter in starting {
        starter.join().unwrap();
    }

    // Every call but the last was replaced, and the last is still going.
    let up = calls.quiet();
    assert_eq!(up.len(), 1);
    assert!(calls.is_up(&up[0].0));
    let links = desk
        .log
        .load(&StreamId::Tape(persona))
        .into_iter()
        .filter(|event| event["kind"] == "link" && event["threadKind"] == "call")
        .count();
    assert_eq!(links, STARTS * starters, "each call has its own link");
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
