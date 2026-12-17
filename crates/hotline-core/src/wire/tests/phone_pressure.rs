use super::super::queue::{self, Frame};
use super::*;
use tokio::io::DuplexStream;
use tokio_tungstenite::tungstenite::protocol::Role;

pub(super) type PhoneSocket = WebSocketStream<DuplexStream>;

pub(super) async fn phone_socket(
    log: Log,
    quiet: Arc<Quiet>,
    seat: Seat,
) -> (PhoneSocket, tokio::task::JoinHandle<Result<(), Error>>) {
    // A tiny transport buffer makes a stopped reader block the real writer,
    // without depending on a kernel's TCP buffer size or cellular timings.
    let (client, server) = tokio::io::duplex(1024);
    let server = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
    let client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
    let serving = tokio::spawn(super::super::socket::seated(
        server,
        seat,
        crate::wire::Agents {
            log,
            room: quiet,
            parts: Parts::default(),
        },
    ));
    (client, serving)
}

pub(super) async fn write(socket: &mut PhoneSocket, frame: Value) {
    socket.send(Message::text(frame.to_string())).await.unwrap();
}

pub(super) async fn next(socket: &mut PhoneSocket) -> Value {
    let frame = tokio::time::timeout(Duration::from_secs(30), socket.next())
        .await
        .expect("the phone receives a frame")
        .expect("the phone stays connected")
        .unwrap();
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

async fn until(what: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !condition() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never: {what}"));
}

#[tokio::test]
async fn dropping_a_seat_drops_its_blocked_writer_before_returning() {
    use tokio::io::AsyncReadExt;

    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let (mut phone, serving) = phone_socket(log.clone(), Arc::new(Quiet::new()), Seat::Owner).await;
    write(&mut phone, json!({"id":1,"sub":"room"})).await;
    assert_eq!(next(&mut phone).await["ok"], true);
    assert!(next(&mut phone).await["snapshot"].is_array());
    log.append(
        &StreamId::Room,
        &json!({"kind":"setting","id":"large","value":"x".repeat(65536)}),
    )
    .unwrap();
    let transport = phone.get_mut();
    // One byte proves the writer started a frame larger than the 1 KiB pipe.
    tokio::time::timeout(Duration::from_secs(30), transport.read_u8())
        .await
        .expect("the writer starts the large frame")
        .unwrap();
    serving.abort();
    assert!(serving.await.unwrap_err().is_cancelled());
    let mut remaining = Vec::new();
    tokio::time::timeout(
        Duration::from_secs(30),
        transport.read_to_end(&mut remaining),
    )
    .await
    .expect("the cancelled seat owns no live transport")
    .unwrap();
    assert!(
        remaining.len() <= 1024,
        "a detached writer kept sending after the seat ended: {} bytes",
        remaining.len()
    );
}

#[tokio::test]
async fn a_burst_of_1000_tool_updates_keeps_a_slow_phone_connected() {
    for seat in [Seat::Phone, Seat::Owner] {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        log.append(
            &StreamId::Room,
            &json!({
                "kind":"persona", "id":"ada", "name":"Ada", "goal":"Help",
                "backendId":"hotline", "cwd":root.path(),
                "mcpPolicy":{"mode":"none","serverIds":[]},
                "sessionCheckpoints":[], "lastSessionId":null, "createdAt":1, "updatedAt":1
            }),
        )
        .unwrap();
        let quiet = Arc::new(Quiet::new());
        quiet.set_info(thinking("ada"));
        let (mut phone, serving) = phone_socket(log.clone(), quiet.clone(), seat).await;
        write(
            &mut phone,
            json!({"id":1,"cmd":"client.hello","params":{"capabilities":["lean","rosterOptions"]}}),
        )
        .await;
        assert_eq!(next(&mut phone).await["ok"], true);
        for (id, target) in [(2, json!({"tape":"ada"})), (3, json!({"view":"roster"}))] {
            write(&mut phone, json!({"id":id,"sub":target})).await;
            assert_eq!(next(&mut phone).await["ok"], true);
            assert!(next(&mut phone).await["snapshot"].is_array());
        }

        let tape = StreamId::Tape("ada".into());
        for n in 0..1000 {
            let reads = quiet.info_reads.lock().unwrap().len();
            log.append(
                &tape,
                &json!({
                    "kind":"tool", "id":format!("tool-{n}"), "toolCallId":format!("call-{n}"),
                    "ts":n, "title":format!("Read file {n}"), "status":"in_progress"
                }),
            )
            .unwrap();
            // Wait for each roster projection without reading the phone.
            // This exercises both sources of pressure, not just a queue API.
            until("the tool reaches the roster", || {
                quiet.info_reads.lock().unwrap().len() > reads || serving.is_finished()
            })
            .await;
            assert!(!serving.is_finished(), "tool {n} dropped {seat:?}");
        }
        log.append(
            &tape,
            &json!({"kind":"agent","id":"answer","ts":1001,"text":"Done"}),
        )
        .unwrap();
        log.append(&tape, &json!({"kind":"permission","id":"card","ts":1002,"requestId":"ask","title":"Review","options":[]})).unwrap();
        write(&mut phone, json!({"id":4,"cmd":"ping"})).await;

        let (mut answer, mut card, mut pong, mut tool_frames) = (false, false, false, 0);
        while !answer || !card || !pong {
            let frame = next(&mut phone).await;
            assert!(
                frame.get("snapshot").is_none(),
                "no reconnect or lag snapshot: {frame}"
            );
            answer |= frame["event"]["id"] == "answer";
            card |= frame["event"]["id"] == "card";
            pong |= frame["id"] == 4 && frame["ok"] == true;
            tool_frames += usize::from(frame["event"]["kind"] == "tool");
        }
        assert!(tool_frames < 1000, "the slow link must shed tool frames");
        assert!(!serving.is_finished());
        serving.abort();
    }
}

#[tokio::test]
async fn a_lagging_phone_is_resnapshotted_with_its_full_phone_window() {
    for seat in [Seat::Phone, Seat::Owner, Seat::Desk] {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        crate::session::tests::enrol(&log, &crate::session::tests::persona("ada"));
        let tape = StreamId::Tape("ada".into());
        for n in 0..300 {
            log.append(
                &tape,
                &json!({"kind":"user","id":format!("m{n}"),"ts":n,"text":"line"}),
            )
            .unwrap();
        }
        let (mut phone, serving) = phone_socket(log.clone(), Arc::new(Quiet::new()), seat).await;
        if seat == Seat::Owner {
            write(
                &mut phone,
                json!({"id":1,"cmd":"client.hello","params":{"capabilities":["lean"]}}),
            )
            .await;
            assert_eq!(next(&mut phone).await["ok"], true);
        }
        write(&mut phone, json!({"id":2,"sub":{"tape":"ada"},"window":40})).await;
        assert_eq!(next(&mut phone).await["ok"], true);
        let seed = next(&mut phone).await;
        assert_eq!(
            seed["snapshot"].as_array().unwrap().len(),
            if seat == Seat::Desk { 300 } else { 40 }
        );

        // No await: on this current-thread runtime the subscriber cannot run
        // before the log's 1024-entry broadcast has definitely overflowed.
        for n in 300..1500 {
            log.append(
                &tape,
                &json!({"kind":"user","id":format!("m{n}"),"ts":n,"text":"line"}),
            )
            .unwrap();
        }
        let recovered = next(&mut phone).await;
        let lines = recovered["snapshot"].as_array().unwrap();
        let window = if seat == Seat::Desk {
            400
        } else {
            super::super::phone::PHONE_WINDOW
        };
        assert_eq!(lines.len(), window);
        assert_eq!(lines[0]["id"], format!("m{}", 1500 - window));
        assert_eq!(lines.last().unwrap()["id"], "m1499");
        log.append(
            &tape,
            &json!({"kind":"agent","id":"after","ts":1501,"text":"still live"}),
        )
        .unwrap();
        assert_eq!(
            next(&mut phone).await["event"]["id"],
            "after",
            "recovery must not replay stale broadcast entries"
        );
        serving.abort();
    }
}

#[tokio::test]
async fn the_phone_queue_preserves_required_frames_and_its_bound() {
    let (tx, mut rx) = queue::channel();
    tx.send(Frame::Required("snapshot".into()), usize::MAX)
        .unwrap();
    for n in 0..1000 {
        tx.send(Frame::Droppable(format!("tool {n}")), usize::MAX)
            .unwrap();
    }
    tx.send(Frame::Required("reply".into()), usize::MAX)
        .unwrap();
    drop(tx);
    let mut frames = Vec::new();
    while let Some(frame) = rx.recv().await {
        frames.push(frame);
    }
    assert_eq!(frames.len(), queue::CAPACITY);
    assert_eq!(frames.first().unwrap(), "snapshot");
    assert_eq!(frames.last().unwrap(), "reply");
    assert!(frames.contains(&"tool 999".into()));

    let (tx, receiver) = queue::channel();
    for _ in 0..queue::CAPACITY {
        tx.send(Frame::Required("message".into()), usize::MAX)
            .unwrap();
    }
    assert!(tx.send(Frame::Droppable("tool".into()), usize::MAX).is_ok());
    assert!(
        tx.send(Frame::Required("message".into()), usize::MAX)
            .is_err()
    );
    assert!(tx.send(Frame::Droppable("too large".into()), 1).is_err());
    drop(receiver);
    assert!(
        tx.send(Frame::Droppable("tool".into()), usize::MAX)
            .is_err()
    );
}

#[tokio::test]
async fn coalesced_roster_rows_keep_catalogs_without_crossing_a_snapshot() {
    let (tx, mut rx) = queue::channel();
    let row = |sub, id, session| Frame::Roster {
        sub,
        row: json!({"persona":{"id":id},"session":session}),
    };
    tx.send(
        row(
            1,
            "ada",
            json!({"models":["a"],"slashCommands":["b"],"state":"idle"}),
        ),
        usize::MAX,
    )
    .unwrap();
    tx.send(
        row(2, "ada", json!({"models":[],"slashCommands":[]})),
        usize::MAX,
    )
    .unwrap();
    tx.send(
        row(1, "bob", json!({"models":[],"slashCommands":[]})),
        usize::MAX,
    )
    .unwrap();
    tx.send(row(1, "ada", json!({"state":"thinking"})), usize::MAX)
        .unwrap();
    tx.send(
        row(1, "ada", json!({"models":[],"state":"idle"})),
        usize::MAX,
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&rx.recv().await.unwrap()).unwrap()["sub"],
        2
    );
    assert_eq!(
        serde_json::from_str::<Value>(&rx.recv().await.unwrap()).unwrap()["event"]["persona"]["id"],
        "bob"
    );
    let merged: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
    assert_eq!(
        merged["event"]["session"],
        json!({"models":[],"slashCommands":["b"],"state":"idle"})
    );

    tx.send(row(1, "ada", json!({"models":["old"]})), usize::MAX)
        .unwrap();
    tx.send(
        Frame::Required("snapshot with new catalogs".into()),
        usize::MAX,
    )
    .unwrap();
    tx.send(row(1, "ada", json!({"state":"thinking"})), usize::MAX)
        .unwrap();
    assert!(rx.recv().await.unwrap().contains("old"));
    assert_eq!(rx.recv().await.unwrap(), "snapshot with new catalogs");
    let after: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
    assert!(after["event"]["session"].get("models").is_none());
}

#[tokio::test]
async fn a_paired_phone_subscribing_to_the_room_gets_settings_older_than_its_window() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    log.append(
        &StreamId::Room,
        &json!({"kind":"setting","id":"voice","value":{"speaker":"kept"}}),
    )
    .unwrap();
    for n in 0..2_000 {
        log.append(
            &StreamId::Room,
            &json!({"kind":"schedule","id":format!("s{n}"),"ts":n}),
        )
        .unwrap();
    }
    // A companion is never sent the room; a paired phone is an owner that
    // names `lean`, and is sent the phone's window of it.
    let (mut phone, serving) = phone_socket(log, Arc::new(Quiet::new()), Seat::Owner).await;
    write(
        &mut phone,
        json!({"id":1,"cmd":"client.hello","params":{"capabilities":["lean"]}}),
    )
    .await;
    assert_eq!(next(&mut phone).await["ok"], true);
    // A small background seed still carries the settings.
    write(&mut phone, json!({"id":2,"sub":"room","window":40})).await;
    assert_eq!(next(&mut phone).await["ok"], true);
    let seed = next(&mut phone).await;
    let lines = seed["snapshot"].as_array().unwrap();
    assert_eq!(lines.len(), 41);
    assert_eq!(lines[0]["value"]["speaker"], "kept");
    assert_eq!(lines.last().unwrap()["id"], "s1999");
    serving.abort();
}

/// A long tape, the way a working teammate's is: steps rewritten as they
/// finish, messages now and then, a link to a run, a line far up rewritten.
fn long_tape(log: &Log, tape: &StreamId, lines: usize) {
    for n in 0..lines {
        let event = match n % 9 {
            0 => json!({"kind":"user","id":format!("u{n}"),"ts":n,"text":"look at this"}),
            4 => json!({"kind":"agent","id":format!("a{n}"),"ts":n,"text":"x".repeat(200)}),
            7 => {
                json!({"kind":"link","id":format!("link:run:r{n}"),"ts":n,"thread":format!("r{n}"),
                "threadKind":"run","title":"Work","state":"live"})
            }
            _ => json!({"kind":"tool","id":format!("t{n}"),"ts":n,"toolCallId":format!("t{n}"),
                "title":"Read","status":"completed","output":"y".repeat(300)}),
        };
        log.append(tape, &event).unwrap();
    }
    log.append(
        tape,
        &json!({"kind":"user","id":"u0","ts":0,"text":"look at this","receipt":"read"}),
    )
    .unwrap();
}

/// Opening a long tape on a phone (or the desk) reads the window off disk,
/// not the tape: with the tape's activity warm, nothing is parsed whole, and
/// the snapshot is exactly what shaping the whole fold would have sent.
#[tokio::test]
async fn a_phone_opening_a_long_tape_reads_no_whole_tape_when_the_cache_is_warm() {
    for (seat, window) in [
        (Seat::Phone, None),
        (Seat::Phone, Some(40)),
        (Seat::Owner, None),
        (Seat::Desk, None),
    ] {
        let root = tempfile::tempdir().unwrap();
        // Over the fold budget, as a 50 MB tape is on a desk.
        let log = Log::open(root.path()).with_fold_budget(0);
        crate::session::tests::enrol(&log, &crate::session::tests::persona("ada"));
        let tape = StreamId::Tape("ada".into());
        long_tape(&log, &tape, 1500);
        // Anything that read the tape once since the desk opened warms it.
        log.chapter_activity(&tape);
        log.take_parse_counts();

        let (mut phone, serving) = phone_socket(log.clone(), Arc::new(Quiet::new()), seat).await;
        let mut sub = json!({"id":2,"sub":{"tape":"ada"}});
        if let Some(window) = window {
            sub["window"] = json!(window);
        }
        write(&mut phone, sub).await;
        assert_eq!(next(&mut phone).await["ok"], true);
        let seed = next(&mut phone).await;
        assert_eq!(
            log.take_parse_counts().get(&tape),
            None,
            "{seat:?} {window:?}: the window must not parse the whole tape"
        );
        let (shaped, _) = super::super::phone::snapshot_shaped(
            log.load(&tape),
            &tape,
            seat == Seat::Phone,
            window.filter(|_| seat == Seat::Phone),
            false,
        );
        assert_eq!(seed["snapshot"], json!(shaped), "{seat:?} {window:?}");
        serving.abort();
    }
}

/// A phone that opens a tape while the teammate is writing to it is sent
/// every line once: each line is in the snapshot or comes as an event after
/// it, never both and never neither, the one written while the snapshot was
/// being taken included.
///
/// The teammate writes no further ahead of what the phone has been sent
/// than [`AHEAD`] lines. A message is a frame the desk never sheds, and a
/// phone with more than the queue's 256 of them unread is a phone too slow
/// to keep, which the desk lets go (see
/// `the_phone_queue_preserves_required_frames_and_its_bound`): an unpaced
/// writer of 400 lines in a few milliseconds trips that whenever this test's
/// reader is starved of CPU, which is the test's timing and not the rule.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tape_opened_while_it_is_written_to_loses_and_repeats_no_line() {
    /// Lines the writer may be ahead of the reader: half the queue, and far
    /// more than are written while one snapshot is taken.
    const AHEAD: usize = 128;
    for round in 0..20 {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path()).with_fold_budget(0);
        crate::session::tests::enrol(&log, &crate::session::tests::persona("ada"));
        let tape = StreamId::Tape("ada".into());
        long_tape(&log, &tape, 600);
        log.chapter_activity(&tape);
        // One past the newest live line the phone has been handed.
        let received = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let writer = {
            let (log, tape, received) = (log.clone(), tape.clone(), received.clone());
            std::thread::spawn(move || {
                for n in 0..400 {
                    let deadline = std::time::Instant::now() + Duration::from_secs(60);
                    while n >= received.load(std::sync::atomic::Ordering::Acquire) + AHEAD {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "the phone stopped reading"
                        );
                        std::thread::sleep(Duration::from_micros(100));
                    }
                    log.append(
                        &tape,
                        &json!({"kind":"agent","id":format!("live{n}"),"ts":n,"text":"on"}),
                    )
                    .unwrap();
                    if n % 20 == 0 {
                        std::thread::sleep(Duration::from_micros(200));
                    }
                }
                log.append(
                    &tape,
                    &json!({"kind":"agent","id":"done","ts":0,"text":"end"}),
                )
                .unwrap();
            })
        };
        let (mut phone, serving) =
            phone_socket(log.clone(), Arc::new(Quiet::new()), Seat::Phone).await;
        write(
            &mut phone,
            json!({"id":2,"sub":{"tape":"ada"},"window":200}),
        )
        .await;
        assert_eq!(next(&mut phone).await["ok"], true);
        let mut seen: Vec<String> = Vec::new();
        let handed = |id: &str| {
            if let Some(n) = id
                .strip_prefix("live")
                .and_then(|n| n.parse::<usize>().ok())
            {
                received.fetch_max(n + 1, std::sync::atomic::Ordering::Release);
            }
        };
        let ids = |lines: &Value| -> Vec<String> {
            lines
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line["id"].as_str().unwrap().to_string())
                .inspect(|id| handed(id))
                .collect()
        };
        seen.extend(ids(&next(&mut phone).await["snapshot"]));
        // Read as the lines come, as a phone does: a phone that stops
        // reading is dropped once its queue is full.
        loop {
            let frame = next(&mut phone).await;
            if let Some(snapshot) = frame.get("snapshot") {
                // A lagging phone is sent its window again in place of the one before.
                seen = ids(snapshot);
                continue;
            }
            let id = frame["event"]["id"].as_str().unwrap().to_string();
            handed(&id);
            let done = id == "done";
            seen.push(id);
            if done {
                break;
            }
        }
        writer.join().unwrap();
        let written = log.load(&tape);
        let all: Vec<String> = written
            .iter()
            .map(|line| line["id"].as_str().unwrap().to_string())
            .collect();
        let first = all.iter().position(|id| *id == seen[0]).unwrap();
        assert_eq!(
            seen,
            all[first..],
            "round {round}: every line once, in order"
        );
        assert!(
            seen.iter().any(|id| id == "live399"),
            "round {round}: the snapshot's window reaches the live lines"
        );
        serving.abort();
    }
}

/// Scrolling up a long tape reads the page and the lines below it, not the
/// whole tape: with the tape's activity warm, a page near the end parses
/// nothing whole, and is the page the whole fold gives.
#[test]
fn a_page_of_a_long_tape_reads_no_whole_tape_when_the_cache_is_warm() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path()).with_fold_budget(0);
    let tape = StreamId::Tape("ada".into());
    long_tape(&log, &tape, 1500);
    log.chapter_activity(&tape);
    log.take_parse_counts();
    let page =
        super::super::subscribe::thread_page(&log, &tape, "u1494", Some(100), Some("u1404"), false);
    assert_eq!(log.take_parse_counts().get(&tape), None);
    let all = log.load(&tape);
    let end = all.iter().position(|e| e["id"] == "u1494").unwrap();
    let start = all.iter().position(|e| e["id"] == "u1404").unwrap() - 40;
    let sent: Vec<Value> = all[start..end]
        .iter()
        .cloned()
        .map(|line| super::super::phone::link_as_sent(line, false))
        .collect();
    assert_eq!(page, json!({"events": sent, "more": true}));
}
