//! A deleted teammate's conversation stays on disk, for backups, and no seat
//! reads it: not by subscribing, not by a stream left open when it was
//! deleted, and not by a stream that fell behind and asks for its lines again.

use super::phone_pressure::{next, phone_socket, write};
use super::*;

/// A line of a thread `persona_id` owns, at the head of its own stream.
fn link(kind: &str, key: &str, persona_id: &str) -> Value {
    json!({
        "kind": "link", "id": format!("link:{kind}:{key}"), "ts": 5, "thread": key,
        "threadKind": kind, "personaId": persona_id, "title": "Mend the crane",
        "state": "live"
    })
}

/// Archives a teammate as `persona.archive` records it: the same record,
/// stamped `archivedAt`.
fn archive(log: &Log, persona_id: &str) {
    let mut kept = room::roster(log)
        .into_iter()
        .find(|persona| persona.id == persona_id)
        .unwrap();
    kept.archived_at = Some(1);
    crate::session::tests::enrol(log, &kept);
}

/// Ada is deleted, Bob archived and Cy kept: Ada's conversation and the work
/// threads whose links name her are refused to the desk, an owner and a
/// phone, as her files are, and stay on disk; Bob's and Cy's still open.
#[tokio::test]
async fn a_deleted_teammates_conversation_is_refused_to_every_seat() {
    let (_root, log, port) = door("deleted-tape");
    let mut socket = desk(port).await;
    let mut ids = Vec::new();
    for (n, name) in [(1, "Ada"), (2, "Bob"), (3, "Cy")] {
        ids.push(
            create(&mut socket, n, name).await["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let [ada, bob, cy] = [&ids[0], &ids[1], &ids[2]];
    for (persona_id, side, run, job) in [
        (ada, "s1", "r1", "j1"),
        (bob, "s2", "r2", "j2"),
        (cy, "s3", "r3", "j3"),
    ] {
        let said = json!({"kind": "user", "id": "u1", "ts": 1, "text": "hello"});
        log.append(&StreamId::Tape(persona_id.clone()), &said)
            .unwrap();
        log.append(
            &StreamId::Side(side.into()),
            &link("side", side, persona_id),
        )
        .unwrap();
        log.append(&StreamId::Run(run.into()), &link("run", run, persona_id))
            .unwrap();
        log.append(&StreamId::Job(job.into()), &link("job", job, persona_id))
            .unwrap();
    }
    archive(&log, bob);
    ask(
        &mut socket,
        json!({ "id": 5, "cmd": "persona.delete", "params": { "id": ada } }),
    )
    .await;
    assert_eq!(answered(&mut socket, 5).await["ok"], true);

    let targets = |persona_id: &str, side: &str, run: &str, job: &str| {
        [
            json!({ "tape": persona_id }),
            json!({ "threadId": { "kind": "dm", "key": persona_id } }),
            json!({ "side": side }),
            json!({ "threadId": { "kind": "side", "key": side } }),
            json!({ "run": run }),
            json!({ "threadId": { "kind": "run", "key": run } }),
            json!({ "threadId": { "kind": "job", "key": job } }),
        ]
    };
    let room: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    for seat in [Seat::Desk, Seat::Owner, Seat::Phone] {
        for target in targets(ada, "s1", "r1", "j1") {
            let frame = json!({ "id": 9, "sub": target });
            let refused = remote_control_answer(seat, &room, &log, &Parts::default(), frame).await;
            assert_eq!(refused["ok"], false, "{seat:?} {target}: {refused}");
            assert_eq!(
                refused["code"], "unknown_teammate",
                "{seat:?} {target}: {refused}"
            );
            assert_eq!(refused["error"], format!("There is no teammate {ada}."));
        }
        for target in targets(bob, "s2", "r2", "j2")
            .into_iter()
            .chain(targets(cy, "s3", "r3", "j3"))
        {
            let frame = json!({ "id": 9, "sub": target });
            let opened = remote_control_answer(seat, &room, &log, &Parts::default(), frame).await;
            assert_eq!(opened["ok"], true, "{seat:?} {target}: {opened}");
        }
    }
    // Refused, not erased: the tape and its threads are still on disk.
    assert_eq!(log.load(&StreamId::Tape(ada.clone())).len(), 1);
    assert_eq!(log.load(&StreamId::Side("s1".into())).len(), 1);
}

/// What a seat hears on subscription `sub` next, `snapshot` or `removed`,
/// passing over the live lines between.
async fn next_on(socket: &mut super::phone_pressure::PhoneSocket, sub: i64) -> Value {
    loop {
        let frame = next(socket).await;
        if frame["sub"] == sub && frame.get("event").is_none() {
            return frame;
        }
    }
}

/// A tape and a side thread open when their teammate is deleted end with
/// `removed`, as its schedules do, and hear nothing written afterwards; the
/// id is free again, and opening it again is refused. A teammate archived
/// meanwhile is kept, and its tape keeps running.
#[tokio::test]
async fn a_conversation_open_when_its_teammate_is_deleted_ends() {
    for seat in [Seat::Phone, Seat::Owner, Seat::Desk] {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        for persona_id in ["ada", "bob"] {
            crate::session::tests::enrol(&log, &crate::session::tests::persona(persona_id));
            let said = json!({"kind": "user", "id": "u1", "ts": 1, "text": "hello"});
            log.append(&StreamId::Tape(persona_id.into()), &said)
                .unwrap();
        }
        log.append(&StreamId::Side("s1".into()), &link("side", "s1", "ada"))
            .unwrap();
        let (mut phone, serving) = phone_socket(log.clone(), Arc::new(Quiet::new()), seat).await;
        for (id, target) in [
            (2, json!({"tape": "ada"})),
            (3, json!({"side": "s1"})),
            (4, json!({"tape": "bob"})),
        ] {
            write(&mut phone, json!({ "id": id, "sub": target })).await;
            assert_eq!(
                next(&mut phone).await,
                json!({ "id": id, "ok": true }),
                "{seat:?}"
            );
            assert!(next(&mut phone).await["snapshot"].is_array(), "{seat:?}");
        }

        archive(&log, "bob");
        write(
            &mut phone,
            json!({"id": 6, "cmd": "persona.delete", "params": {"id": "ada"}}),
        )
        .await;
        let mut ended = Vec::new();
        let mut answered = false;
        while !(answered && ended.len() == 2) {
            let frame = next(&mut phone).await;
            if frame["id"] == 6 {
                assert_eq!(frame["ok"], true, "{seat:?}: {frame}");
                answered = true;
            } else if frame.get("removed").is_some() {
                assert_eq!(frame["removed"], "ada", "{seat:?}: {frame}");
                ended.push(frame["sub"].as_i64().unwrap());
            } else {
                assert!(frame.get("snapshot").is_none(), "{seat:?}: {frame}");
            }
        }
        ended.sort_unstable();
        assert_eq!(ended, [2, 3], "{seat:?}");

        // Written after the delete: Bob's line arrives, Ada's never does.
        let later = |id: &str| json!({"kind": "agent", "id": id, "ts": 2, "text": "later"});
        log.append(&StreamId::Tape("ada".into()), &later("a2"))
            .unwrap();
        log.append(&StreamId::Side("s1".into()), &later("s2"))
            .unwrap();
        log.append(&StreamId::Tape("bob".into()), &later("b2"))
            .unwrap();
        let heard = next(&mut phone).await;
        assert_eq!(heard["sub"], 4, "{seat:?}: {heard}");
        assert_eq!(heard["event"]["id"], "b2", "{seat:?}: {heard}");

        write(&mut phone, json!({"id": 2, "sub": {"tape": "ada"}})).await;
        let again = next(&mut phone).await;
        assert_eq!(again["code"], "unknown_teammate", "{seat:?}: {again}");
        serving.abort();
    }
}

/// A tape that fell too far behind is sent its lines again, but not once
/// its teammate is deleted: it ends with `removed` and never a snapshot.
/// Each round deletes and overflows together, so the stream finds the
/// overflow first in some rounds and the tombstone first in others.
#[tokio::test]
async fn a_lagging_tape_whose_teammate_was_deleted_is_not_sent_again() {
    for round in 0..16 {
        for seat in [Seat::Phone, Seat::Owner, Seat::Desk] {
            let root = tempfile::tempdir().unwrap();
            let log = Log::open(root.path());
            crate::session::tests::enrol(&log, &crate::session::tests::persona("ada"));
            let tape = StreamId::Tape("ada".into());
            let line =
                |n: i32| json!({"kind": "user", "id": format!("m{n}"), "ts": n, "text": "line"});
            log.append(&tape, &line(0)).unwrap();
            let (mut phone, serving) =
                phone_socket(log.clone(), Arc::new(Quiet::new()), seat).await;
            write(&mut phone, json!({"id": 2, "sub": {"tape": "ada"}})).await;
            assert_eq!(next(&mut phone).await["ok"], true);
            assert!(next(&mut phone).await["snapshot"].is_array());

            // No await: on this current-thread runtime the stream cannot run
            // before the log's 1024-entry broadcast has overflowed, and the
            // tombstone is the one `persona.delete` writes.
            for n in 1..1200 {
                log.append(&tape, &line(n)).unwrap();
            }
            log.append(
                &StreamId::Room,
                &json!({"kind": "persona", "id": "ada", "deleted": true}),
            )
            .unwrap();
            let ended = next_on(&mut phone, 2).await;
            assert_eq!(
                ended,
                json!({"sub": 2, "removed": "ada"}),
                "round {round} {seat:?}"
            );
            serving.abort();
        }
    }
}

/// A tape that falls behind while its teammate is kept is still sent its
/// lines again, an archived teammate's included.
#[tokio::test]
async fn a_lagging_tape_of_a_kept_teammate_is_sent_again() {
    for archived in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        let mut ada = crate::session::tests::persona("ada");
        if archived {
            ada.archived_at = Some(1);
        }
        crate::session::tests::enrol(&log, &ada);
        let tape = StreamId::Tape("ada".into());
        let line = |n: i32| json!({"kind": "user", "id": format!("m{n}"), "ts": n, "text": "line"});
        log.append(&tape, &line(0)).unwrap();
        let (mut phone, serving) =
            phone_socket(log.clone(), Arc::new(Quiet::new()), Seat::Phone).await;
        write(&mut phone, json!({"id": 2, "sub": {"tape": "ada"}})).await;
        assert_eq!(next(&mut phone).await["ok"], true);
        assert!(next(&mut phone).await["snapshot"].is_array());
        for n in 1..1200 {
            log.append(&tape, &line(n)).unwrap();
        }
        let recovered = next_on(&mut phone, 2).await;
        assert!(
            recovered["snapshot"].is_array(),
            "archived {archived}: {recovered}"
        );
        serving.abort();
    }
}

/// Paging is reading too: `thread.page` on a side thread, run, job or call
/// whose link names a teammate deleted, or moved to another desk, is refused
/// on every seat that may page it, as `tape.page` on its DM is, while an
/// archived teammate's and a kept one's still page.
#[tokio::test]
async fn a_deleted_or_moved_teammates_threads_are_not_paged() {
    let log = Log::open(scratch("deleted-pages"));
    let said = json!({"kind": "user", "id": "u1", "ts": 1, "text": "hello"});
    for persona_id in ["ada", "bob", "cy", "dee"] {
        crate::session::tests::enrol(&log, &crate::session::tests::persona(persona_id));
        log.append(&StreamId::Tape(persona_id.into()), &said)
            .unwrap();
        for (kind, stream) in [
            ("side", StreamId::Side(format!("s-{persona_id}"))),
            ("run", StreamId::Run(format!("r-{persona_id}"))),
            ("job", StreamId::Job(format!("j-{persona_id}"))),
            ("call", StreamId::Call(format!("c-{persona_id}"))),
        ] {
            let key = format!("{}-{persona_id}", &kind[..1]);
            log.append(&stream, &link(kind, &key, persona_id)).unwrap();
            log.append(&stream, &said).unwrap();
        }
    }
    // Ada deleted, Bob moved home to another desk, Cy archived, Dee kept.
    log.append(
        &StreamId::Room,
        &json!({"kind": "persona", "id": "ada", "deleted": true}),
    )
    .unwrap();
    log.append(
        &StreamId::Room,
        &json!({"kind": "persona", "id": "bob", "deleted": true, "homeMove": "plan-1"}),
    )
    .unwrap();
    archive(&log, "cy");

    let pages = |persona_id: &str, seat: Seat| {
        let mut pages = vec![
            json!({"cmd": "tape.page", "params": {"personaId": persona_id, "before": ""}}),
            json!({"cmd": "thread.page", "params": {"thread": {"kind": "dm", "key": persona_id}, "before": ""}}),
        ];
        for kind in ["side", "run", "job", "call"] {
            // A call is a voice surface the phone is not seated on.
            if kind == "call" && seat == Seat::Phone {
                continue;
            }
            let key = format!("{}-{persona_id}", &kind[..1]);
            pages.push(json!({"cmd": "thread.page", "params": {"thread": {"kind": kind, "key": key}, "before": ""}}));
        }
        pages
    };
    let room: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    for seat in [Seat::Desk, Seat::Owner, Seat::Phone] {
        for persona_id in ["ada", "bob"] {
            for mut frame in pages(persona_id, seat) {
                frame["id"] = json!(1);
                let refused =
                    remote_control_answer(seat, &room, &log, &Parts::default(), frame.clone())
                        .await;
                assert_eq!(refused["ok"], false, "{seat:?} {frame}: {refused}");
                assert_eq!(
                    refused["error"],
                    format!("There is no teammate {persona_id}."),
                    "{seat:?} {frame}"
                );
            }
        }
        for persona_id in ["cy", "dee"] {
            for mut frame in pages(persona_id, seat) {
                frame["id"] = json!(1);
                let paged =
                    remote_control_answer(seat, &room, &log, &Parts::default(), frame.clone())
                        .await;
                assert_eq!(paged["ok"], true, "{seat:?} {frame}: {paged}");
            }
        }
    }
}

/// A delete that lands while a stream that fell behind is reading its window
/// again: the window read is held there, the teammate deleted, and the stream
/// let go. It ends with `removed`, and the window it read is never sent.
#[tokio::test]
async fn a_delete_while_a_window_is_read_again_sends_no_window() {
    for seat in [Seat::Phone, Seat::Owner, Seat::Desk] {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        crate::session::tests::enrol(&log, &crate::session::tests::persona("ada"));
        let tape = StreamId::Tape("ada".into());
        let line = |n: i32| json!({"kind": "user", "id": format!("m{n}"), "ts": n, "text": "line"});
        log.append(&tape, &line(0)).unwrap();
        let hold = super::super::subscribe::hold::set(log.root());
        let (mut phone, serving) = phone_socket(log.clone(), Arc::new(Quiet::new()), seat).await;
        write(&mut phone, json!({"id": 2, "sub": {"tape": "ada"}})).await;
        assert_eq!(next(&mut phone).await["ok"], true);
        assert!(next(&mut phone).await["snapshot"].is_array());

        // No await: the stream falls behind the broadcast before it runs.
        for n in 1..1200 {
            log.append(&tape, &line(n)).unwrap();
        }
        tokio::time::timeout(Duration::from_secs(30), hold.reached.notified())
            .await
            .expect("the stream reads its window again");
        log.append(
            &StreamId::Room,
            &json!({"kind": "persona", "id": "ada", "deleted": true}),
        )
        .unwrap();
        hold.resume.notify_one();

        assert_eq!(
            next(&mut phone).await,
            json!({"sub": 2, "removed": "ada"}),
            "{seat:?}"
        );
        // Nothing after it: the next frame is the answer to a ping.
        write(&mut phone, json!({"id": 3, "cmd": "ping"})).await;
        assert_eq!(next(&mut phone).await["id"], 3, "{seat:?}");
        serving.abort();
    }
}

/// A line and a word already waiting when the teammate is deleted are not
/// sent ahead of the delete: the stream finds all three ready at once, and
/// whichever it takes first, it ends with `removed` and sends neither.
#[tokio::test]
async fn a_line_and_a_word_queued_behind_a_delete_are_never_sent() {
    for round in 0..64 {
        for seat in [Seat::Phone, Seat::Owner, Seat::Desk] {
            let root = tempfile::tempdir().unwrap();
            let log = Log::open(root.path());
            crate::session::tests::enrol(&log, &crate::session::tests::persona("ada"));
            let tape = StreamId::Tape("ada".into());
            log.append(
                &tape,
                &json!({"kind": "user", "id": "m0", "ts": 0, "text": "hello"}),
            )
            .unwrap();
            let quiet = Arc::new(Quiet::new());
            let deltas = quiet.deltas.clone();
            let (mut phone, serving) = phone_socket(log.clone(), quiet, seat).await;
            write(&mut phone, json!({"id": 2, "sub": {"tape": "ada"}})).await;
            assert_eq!(next(&mut phone).await["ok"], true);
            assert!(next(&mut phone).await["snapshot"].is_array());

            // No await between them: on this current-thread runtime the
            // stream wakes to all three waiting.
            log.append(
                &tape,
                &json!({"kind": "agent", "id": "a1", "ts": 1, "text": "secret"}),
            )
            .unwrap();
            let _ = deltas.send(StreamDelta::ThreadDelta {
                thread: ThreadId::dm("ada"),
                message_id: "a2".to_string(),
                kind: DeltaKind::Text,
                text: "secr".to_string(),
            });
            log.append(
                &StreamId::Room,
                &json!({"kind": "persona", "id": "ada", "deleted": true}),
            )
            .unwrap();

            assert_eq!(
                next(&mut phone).await,
                json!({"sub": 2, "removed": "ada"}),
                "round {round} {seat:?}"
            );
            write(&mut phone, json!({"id": 3, "cmd": "ping"})).await;
            assert_eq!(next(&mut phone).await["id"], 3, "round {round} {seat:?}");
            serving.abort();
        }
    }
}

/// A deleted teammate's words are not read another way either: searching its
/// conversation, its chapters, its side threads' summaries and what its
/// threads told it are refused, and a search across everyone leaves its hits
/// out, as a kept teammate's thread list leaves out a work thread it handed
/// the deleted one. An archived teammate's are still read, and a kept one's searched.
#[tokio::test]
async fn a_deleted_teammates_words_are_not_searched_or_listed() {
    let log = Log::open(scratch("deleted-listings"));
    for persona_id in ["ada", "cy", "dee"] {
        crate::session::tests::enrol(&log, &crate::session::tests::persona(persona_id));
    }
    let mut index = crate::store::search::Indexer::open(&log).unwrap();
    for (persona_id, id) in [("ada", "a1"), ("dee", "d1")] {
        let said = json!({"kind": "user", "id": id, "ts": 1, "text": "the harbour crane"});
        log.append(&StreamId::Tape(persona_id.into()), &said)
            .unwrap();
        index.index_event(persona_id, &said).unwrap();
    }
    // A side thread of Ada's that Dee handed her, listed under Dee too, and
    // one of Dee's own.
    let mut handed = link("side", "s-handed", "ada");
    handed["openerId"] = json!("dee");
    handed["openerName"] = json!("Dee");
    handed["state"] = json!("parked");
    log.append(&StreamId::Side("s-handed".into()), &handed)
        .unwrap();
    let mut own = link("side", "s-own", "dee");
    own["state"] = json!("parked");
    log.append(&StreamId::Side("s-own".into()), &own).unwrap();
    let listed = |log: &Log| {
        let room: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
        let listed = super::super::threads::list(log, &room, Some("dee"), false).unwrap();
        listed
            .as_array()
            .unwrap()
            .iter()
            .map(|thread| thread["thread"]["key"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert!(
        listed(&log).contains(&"s-handed".to_string()),
        "{:?}",
        listed(&log)
    );
    log.append(
        &StreamId::Room,
        &json!({"kind": "persona", "id": "ada", "deleted": true}),
    )
    .unwrap();
    archive(&log, "cy");
    let after = listed(&log);
    assert!(!after.contains(&"s-handed".to_string()), "{after:?}");
    assert!(after.contains(&"s-own".to_string()), "{after:?}");

    let room: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    let reads = |persona_id: &str, seat: Seat| {
        let mut reads = vec![
            json!({"cmd": "side.list", "params": {"personaId": persona_id}}),
            json!({"cmd": "aside.list", "params": {"personaId": persona_id}}),
        ];
        // Search and chapters are the desk's and an owner's, not a phone's.
        if seat != Seat::Phone {
            reads.push(json!({"cmd": "search.thread", "params": {"personaId": persona_id, "query": "harbour"}}));
            reads.push(json!({"cmd": "chapter.list", "params": {"personaId": persona_id}}));
        }
        reads
    };
    for seat in [Seat::Desk, Seat::Owner, Seat::Phone] {
        for mut frame in reads("ada", seat) {
            frame["id"] = json!(1);
            let refused =
                remote_control_answer(seat, &room, &log, &Parts::default(), frame.clone()).await;
            assert_eq!(
                refused["error"], "There is no teammate ada.",
                "{seat:?} {frame}: {refused}"
            );
        }
        for persona_id in ["cy", "dee"] {
            for mut frame in reads(persona_id, seat) {
                frame["id"] = json!(1);
                let read =
                    remote_control_answer(seat, &room, &log, &Parts::default(), frame.clone())
                        .await;
                assert_eq!(read["ok"], true, "{seat:?} {frame}: {read}");
            }
        }
        if seat == Seat::Phone {
            continue;
        }
        let frame = json!({"id": 1, "cmd": "search.thread", "params": {"personaId": "dee", "query": "harbour"}});
        let found = remote_control_answer(seat, &room, &log, &Parts::default(), frame).await;
        assert_eq!(found["result"]["hits"][0]["eventId"], "d1", "{found}");
        let frame = json!({"id": 1, "cmd": "search.all", "params": {"query": "harbour"}});
        let everyone = remote_control_answer(seat, &room, &log, &Parts::default(), frame).await;
        let hits: Vec<&str> = everyone["result"]["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["personaId"].as_str().unwrap())
            .collect();
        assert_eq!(hits, ["dee"], "{seat:?}: {everyone}");
    }
}
