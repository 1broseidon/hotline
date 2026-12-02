use super::*;
use crate::log::{Log, fold, parse_lines};
use serde_json::json;
use std::{fs, io::Write, time::Instant};

#[test]
fn warm_revisions_keep_fold_order_and_chapter_activity_across_restart() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let stream = StreamId::Tape("ada".into());
    assert_eq!(log.load(&stream), [] as [Value; 0]);
    let mut written = Vec::new();
    for event in [
        json!({"id":"c1", "kind":"chapter", "ts":1}),
        json!({"id":"u1", "kind":"user", "ts":2}),
        json!({"id":"a1", "kind":"agent", "ts":3}),
        json!({"id":"u1", "kind":"user", "ts":20}),
        json!({"id":"tool", "kind":"tool", "ts":40}),
        json!({"id":"c1", "kind":"chapter", "ts":1, "endedAt":50}),
        json!({"id":"c2", "kind":"chapter", "ts":60}),
        json!({"id":"a2", "kind":"agent", "ts":70}),
        json!({"id":"a2", "kind":"notice", "ts":80}),
        json!({"id":"c2", "kind":"notice", "ts":90}),
        json!({"id":"c1", "kind":"chapter", "ts":1}),
    ] {
        log.clone().append(&stream, &event).unwrap();
        written.push(event);
        let expected = fold(written.clone().into_iter());
        assert_eq!(log.load(&stream), expected);
        let chapter = crate::chapters::open_chapter(&expected);
        let activity = chapter
            .and_then(|c| crate::chapters::last_activity(crate::chapters::slice_of(&expected, c)));
        assert_eq!(log.chapter_activity(&stream), (chapter.cloned(), activity));
        assert_eq!(Log::open(root.path()).load(&stream), expected);
    }
    let expected = log.load(&stream);
    assert_eq!(log.compact(&stream).unwrap(), Some(1));
    assert_eq!(log.load(&stream), expected);
    assert_eq!(Log::open(root.path()).load(&stream), expected);
}

#[test]
fn cache_is_warm_bounded_and_keeps_the_room() {
    let mut cache = Cache::default();
    cache.insert(&StreamId::Room, Fold::new(vec![json!({"id":"room"})]));
    for i in 0..MAX_STREAMS {
        cache.insert(&StreamId::Tape(i.to_string()), Fold::new(vec![]));
    }
    cache.get(&StreamId::Tape("0".into())).unwrap();
    cache.insert(&StreamId::Side("new".into()), Fold::new(vec![]));
    assert!(cache.get(&StreamId::Tape("1".into())).is_none());
    assert!(cache.get(&StreamId::Tape("0".into())).is_some());
    let large = Fold::new(vec![json!({"id":"large", "text":"x".repeat(MAX_BYTES)})]);
    cache.insert(&StreamId::Tape("large".into()), large);
    assert!(cache.get(&StreamId::Tape("large".into())).is_none());
    assert!(cache.get(&StreamId::Room).is_some());
}

#[test]
fn migrations_replace_warm_folds_and_legacy_segments_remain_compatible() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("transcripts")).unwrap();
    fs::write(
        root.path().join("transcripts/ada.jsonl"),
        "{\"id\":\"c\",\"kind\":\"chapter\",\"backendId\":\"toad\"}\n",
    )
    .unwrap();
    let log = Log::open(root.path());
    let stream = StreamId::Tape("ada".into());
    assert_eq!(log.load(&stream)[0]["backendId"], "toad");
    log.migrate_backend_id().unwrap();
    assert_eq!(log.load(&stream)[0]["backendId"], "hotline");
    log.append(&stream, &json!({"id":"u", "kind":"user", "ts":2}))
        .unwrap();
    assert!(!root.path().join("transcripts/ada.jsonl").exists());
    assert_eq!(log.load(&stream), Log::open(root.path()).load(&stream));
    log.append(
        &StreamId::Room,
        &json!({"id":"mcpServers", "kind":"setting", "value":"old"}),
    )
    .unwrap();
    log.load(&StreamId::Room);
    log.migrate_mcp_settings(|_| Ok(json!("protected")))
        .unwrap();
    assert_eq!(log.load(&StreamId::Room)[0]["value"], "protected");
}

#[test]
fn recovery_and_failed_writes_never_leave_a_cached_partial_fold() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("room.jsonl");
    fs::write(&file, "{\"id\":\"old\",\"kind\":\"setting\"}").unwrap();
    let log = Log::open(root.path());
    assert_eq!(log.load(&StreamId::Room).len(), 1);
    assert!(log.writer.lock().unwrap().get(&StreamId::Room).is_none());
    log.append(&StreamId::Room, &json!({"id":"new", "kind":"setting"}))
        .unwrap();
    assert_eq!(
        log.load(&StreamId::Room),
        Log::open(root.path()).load(&StreamId::Room)
    );
    assert!(log.try_load_strict(&StreamId::Room).is_err());
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(log.try_load(&StreamId::Room).is_err());
    assert!(
        log.append(&StreamId::Room, &json!({"id":"failed"}))
            .is_err()
    );
    assert!(log.writer.lock().unwrap().get(&StreamId::Room).is_none());
}

#[test]
#[ignore = "needs an explicit 29 MB tape performance run"]
fn measure_29mb_tape() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("transcripts/ada");
    fs::create_dir_all(&directory).unwrap();
    let file = directory.join("1.jsonl");
    let mut output = fs::File::create(&file).unwrap();
    writeln!(
        output,
        "{}",
        json!({"id":"chapter", "kind":"chapter", "ts":1})
    )
    .unwrap();
    let body = "representative tool output and conversation text ".repeat(85);
    for i in 0..7100 {
        writeln!(
            output,
            "{}",
            json!({"id":format!("message-{i}"), "kind":"agent", "ts":i+2, "text":body})
        )
        .unwrap();
    }
    drop(output);
    let start = Instant::now();
    let text = fs::read_to_string(&file).unwrap();
    let expected = fold(parse_lines(&text));
    let uncached = start.elapsed();
    let log = Log::open(root.path());
    let stream = StreamId::Tape("ada".into());
    let start = Instant::now();
    assert_eq!(log.load(&stream), expected);
    let cold = start.elapsed();
    assert!(log.writer.lock().unwrap().get(&stream).is_some());
    let start = Instant::now();
    for _ in 0..10 {
        std::hint::black_box(log.load(&stream));
    }
    let warm = start.elapsed() / 10;
    let start = Instant::now();
    for _ in 0..10000 {
        std::hint::black_box(log.chapter_activity(&stream));
    }
    let activity = start.elapsed() / 10000;
    eprintln!(
        "tape={} bytes uncached={uncached:?} cold={cold:?} warm={warm:?} chapter={activity:?}",
        fs::metadata(file).unwrap().len()
    );
}

#[test]
fn compaction_preserves_revisions_across_segments() {
    let root = tempfile::tempdir().unwrap();
    let segments = root.path().join("transcripts/ada");
    fs::create_dir_all(&segments).unwrap();
    let old = json!({"id":"tool", "kind":"tool", "status":"pending"});
    let other = json!({"id":"other", "kind":"notice"});
    let revised = json!({"id":"tool", "kind":"tool", "status":"completed"});
    fs::write(segments.join("1.jsonl"), format!("{old}\n{other}\n")).unwrap();
    fs::write(segments.join("2.jsonl"), format!("{old}\n{revised}\n")).unwrap();
    let log = Log::open(root.path());
    let stream = StreamId::Tape("ada".into());
    let expected = vec![revised, other];
    assert_eq!(log.load(&stream), expected);
    assert_eq!(log.compact(&stream).unwrap(), Some(2));
    assert_eq!(log.load(&stream), expected);
    assert_eq!(Log::open(root.path()).load(&stream), expected);
    assert_eq!(
        fs::read_to_string(segments.join("1.jsonl")).unwrap(),
        format!("{old}\n{}\n", expected[1])
    );
}

#[test]
fn clones_serialize_cold_reads_and_appends_without_losing_a_revision() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let stream = StreamId::Room;
    std::thread::scope(|scope| {
        for writer in 0..4 {
            let log = log.clone();
            let stream = &stream;
            scope.spawn(move || {
                let writer = writer.to_string();
                for revision in 0..50 {
                    log.append(
                        stream,
                        &json!({"id":writer, "kind":"setting", "value":revision}),
                    )
                    .unwrap();
                    let snapshot = log.load(stream);
                    assert_eq!(
                        snapshot.iter().find(|e| e["id"] == writer).unwrap()["value"],
                        revision
                    );
                }
            });
        }
    });
    let expected = log.load(&stream);
    assert_eq!(expected.len(), 4);
    assert!(expected.iter().all(|e| e["value"] == 49));
    assert_eq!(Log::open(root.path()).load(&stream), expected);
}

#[test]
fn a_poisoned_writer_discards_derived_state() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let event = json!({"id":"kept", "kind":"setting", "value":1});
    log.append(&StreamId::Room, &event).unwrap();
    log.load(&StreamId::Room);
    let _ = std::panic::catch_unwind(|| {
        let mut cache = log.writer.lock().unwrap();
        cache.append(
            &StreamId::Room,
            &json!({"id":"unsaved", "kind":"setting"}),
            (1, 0),
        );
        panic!("interrupted cache update");
    });
    assert_eq!(log.load(&StreamId::Room), vec![event]);
    assert!(!log.writer.is_poisoned());
}

#[test]
fn warm_reads_need_no_disk_but_authoritative_reads_still_report_io_errors() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let event = json!({"id":"kept", "kind":"setting", "value":1});
    log.append(&StreamId::Room, &event).unwrap();
    assert_eq!(log.load(&StreamId::Room), vec![event.clone()]);
    // Fault injection: make disk unreadable after the successful cold read.
    let file = root.path().join("room.jsonl");
    let saved = root.path().join("saved");
    fs::rename(&file, &saved).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(log.load(&StreamId::Room), vec![event.clone()]);
    assert!(log.try_load(&StreamId::Room).is_err());
    assert!(log.writer.lock().unwrap().get(&StreamId::Room).is_none());
    fs::remove_dir(&file).unwrap();
    fs::rename(&saved, &file).unwrap();
    assert_eq!(log.load(&StreamId::Room), vec![event]);
}

#[test]
fn an_id_is_found_on_its_stream_across_revisions_compaction_and_restart() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let stream = StreamId::Tape("ada".into());
    assert!(!log.contains(&stream, "u1"));
    log.append(&stream, &json!({"id":"u1", "kind":"user", "ts":1}))
        .unwrap();
    log.append(&stream, &json!({"id":"u1", "kind":"user", "ts":2}))
        .unwrap();
    assert!(log.contains(&stream, "u1"));
    assert!(!log.contains(&stream, "u2"));
    assert!(!log.contains(&StreamId::Tape("bob".into()), "u1"));
    log.compact(&stream).unwrap();
    assert!(log.contains(&stream, "u1"));
    assert!(Log::open(root.path()).contains(&stream, "u1"));
}

#[test]
fn thread_links_follow_revisions_compaction_and_restart() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let thread = hotline_contract::ThreadId::side("work");
    let stream = StreamId::Side("work".into());
    assert!(log.thread_link(&thread).is_none());
    let mut link = json!({"kind":"link", "id":"link:side:work", "ts":1,
        "thread":"work", "threadKind":"side", "personaId":"ada",
        "title":"First", "state":"parked"});
    log.append(&stream, &link).unwrap();
    assert_eq!(log.thread_link(&thread).unwrap().title, "First");
    log.append(
        &stream,
        &json!({"kind":"agent", "id":"answer", "ts":2, "text":"Done"}),
    )
    .unwrap();
    link["title"] = json!("Revised");
    log.append(&stream, &link).unwrap();
    assert_eq!(log.thread_link(&thread).unwrap().title, "Revised");
    log.compact(&stream).unwrap();
    let expected = crate::link::Link::find(&log.load(&stream), &thread);
    assert_eq!(log.thread_link(&thread), expected);
    assert_eq!(Log::open(root.path()).thread_link(&thread), expected);
}

/// A tape's chapter answers: the open marker and its activity, the markers,
/// the live cards, the fold from each marker on, and the exchange pauses
/// still pending.
type Answers = (
    Value,
    Vec<Value>,
    Vec<Value>,
    Vec<Option<Vec<Value>>>,
    Vec<Value>,
);

/// What a fold of `written` answers, the way the activity must answer it.
fn expected_answers(written: &[Value]) -> Answers {
    let folded = fold(written.iter().cloned());
    let open = crate::chapters::open_chapter(&folded);
    let activity = open.and_then(|chapter| {
        // The fold's own rule: the last message placed after the marker.
        let at = folded
            .iter()
            .position(|e| e["id"] == chapter["id"])
            .unwrap();
        folded[at + 1..]
            .iter()
            .rev()
            .find(|e| crate::chapters::is_message(e))
            .and_then(|e| e["ts"].as_i64())
    });
    let chapters: Vec<Value> = crate::chapters::chapters_of(&folded)
        .into_iter()
        .cloned()
        .collect();
    let tails = chapters
        .iter()
        .map(|chapter| {
            let at = folded.iter().position(|e| e["id"] == chapter["id"])?;
            Some(folded[at..].to_vec())
        })
        .collect();
    (
        json!([open, activity]),
        chapters,
        crate::log::expire_orphaned_permissions(&folded, 0)
            .iter()
            .map(|expired| {
                folded
                    .iter()
                    .find(|e| e["id"] == expired["id"])
                    .unwrap()
                    .clone()
            })
            .collect(),
        tails,
        folded
            .iter()
            .filter(|e| e["kind"] == "exchange_paused" && e["status"] == "pending")
            .cloned()
            .collect(),
    )
}

fn answers(log: &Log, stream: &StreamId) -> Answers {
    let (open, activity) = log.chapter_activity(stream);
    let chapters = log.chapters(stream);
    let tails = chapters
        .iter()
        .map(|chapter| log.since_chapter(stream, chapter["id"].as_str().unwrap()))
        .collect();
    (
        json!([open, activity]),
        chapters,
        log.live_cards(stream),
        tails,
        log.pending_pauses(stream),
    )
}

/// A tape over the fold budget is never folded whole in the cache, and
/// still answers its chapter questions as the fold would, with no parse
/// after the first: across a chapter's close, its marker rewritten by id
/// (the note), a reopen of an older marker, a line rewriting something from
/// before the open marker, cards and exchange pauses opened and settled, a
/// second segment, a restart and a compaction.
#[test]
fn an_over_budget_tape_answers_chapter_questions_from_its_activity_without_a_parse() {
    let root = tempfile::tempdir().unwrap();
    let stream = StreamId::Tape("ada".into());
    let log = Log::open(root.path()).with_fold_budget(0);
    let steps = [
        json!({"id":"u0", "kind":"user", "ts":1, "text":"before"}),
        json!({"id":"c1", "kind":"chapter", "ts":2}),
        json!({"id":"u1", "kind":"user", "ts":3}),
        json!({"id":"perm:1", "kind":"permission", "ts":4, "requestId":"1"}),
        json!({"id":"a1", "kind":"agent", "ts":5}),
        json!({"id":"t1", "kind":"tool", "ts":6, "status":"pending"}),
        json!({"id":"perm:1", "kind":"permission", "ts":7, "requestId":"1", "decision":"allow"}),
        json!({"id":"u1", "kind":"user", "ts":3, "receipt":"read"}),
        json!({"id":"c1", "kind":"chapter", "ts":2, "endedAt":8, "title":"First"}),
        json!({"id":"c2", "kind":"chapter", "ts":9}),
        // The receipt of a line from the chapter before: it stays there.
        json!({"id":"a1", "kind":"agent", "ts":10, "receipt":"read"}),
        json!({"id":"t1", "kind":"tool", "ts":11, "status":"completed"}),
        json!({"id":"h1", "kind":"human_action", "ts":12, "status":"pending"}),
        json!({"id":"x1", "kind":"exchange_paused", "ts":12, "status":"pending"}),
        json!({"id":"x2", "kind":"exchange_paused", "ts":12, "status":"pending"}),
        json!({"id":"x1", "kind":"exchange_paused", "ts":12, "status":"resumed"}),
        // The note lands on the closed marker after the next one opened.
        json!({"id":"c1", "kind":"chapter", "ts":2, "endedAt":8, "title":"Noted", "note":"n"}),
        json!({"id":"u2", "kind":"user", "ts":13}),
        json!({"id":"c2", "kind":"chapter", "ts":9, "sessionId":"s"}),
        json!({"id":"c2", "kind":"chapter", "ts":9, "sessionId":"s", "endedAt":14}),
        json!({"id":"c3", "kind":"chapter", "ts":15, "resumedFrom":"c1"}),
        json!({"id":"h1", "kind":"human_action", "ts":16, "status":"done"}),
        json!({"id":"a3", "kind":"agent", "ts":17}),
    ];
    let mut written = Vec::new();
    for event in &steps {
        log.append(&stream, event).unwrap();
        written.push(event.clone());
        let expected = expected_answers(&written);
        assert_eq!(answers(&log, &stream), expected, "after {event}");
        // A desk opened on the same files answers the same, from scratch.
        assert_eq!(
            answers(&Log::open(root.path()).with_fold_budget(0), &stream),
            expected
        );
    }
    // One parse built the activity; every answer since came from it.
    assert_eq!(log.take_parse_counts().get(&stream), Some(&1));
    assert!(log.writer.lock().unwrap().get(&stream).is_none());

    // A restart reads the tape once, then not again.
    let restarted = Log::open(root.path()).with_fold_budget(0);
    let expected = expected_answers(&written);
    assert_eq!(answers(&restarted, &stream), expected);
    assert_eq!(answers(&restarted, &stream), expected);
    assert_eq!(restarted.take_parse_counts().get(&stream), Some(&1));

    // A compaction rewrites the file the offsets point into: the activity
    // is built again from what it wrote, with no read of the file after.
    assert!(restarted.compact(&stream).unwrap().is_some());
    assert_eq!(answers(&restarted, &stream), expected);
    restarted
        .append(&stream, &json!({"id":"u4", "kind":"user", "ts":18}))
        .unwrap();
    written.push(json!({"id":"u4", "kind":"user", "ts":18}));
    assert_eq!(answers(&restarted, &stream), expected_answers(&written));
    assert_eq!(restarted.take_parse_counts().get(&stream), None);

    // A later segment: the tail read crosses from one file into the next.
    let segments = root.path().join("transcripts/ada");
    let more = [
        json!({"id":"c3", "kind":"chapter", "ts":15, "resumedFrom":"c1", "endedAt":19}),
        json!({"id":"c4", "kind":"chapter", "ts":20}),
        json!({"id":"u5", "kind":"user", "ts":21}),
    ];
    fs::write(segments.join("2.jsonl"), format!("{}\n", more[0])).unwrap();
    written.push(more[0].clone());
    let crossing = Log::open(root.path()).with_fold_budget(0);
    for event in &more[1..] {
        crossing.append(&stream, event).unwrap();
        written.push(event.clone());
    }
    assert_eq!(answers(&crossing, &stream), expected_answers(&written));
    assert_eq!(crossing.take_parse_counts().get(&stream), Some(&1));
}

/// A file changed behind the log's back is not answered from the activity:
/// the tail read finds lines it has no place for, and the tape is read whole.
#[test]
fn a_tail_that_does_not_match_the_activity_is_read_whole_instead() {
    let root = tempfile::tempdir().unwrap();
    let stream = StreamId::Tape("ada".into());
    let log = Log::open(root.path()).with_fold_budget(0);
    for event in [
        json!({"id":"c1", "kind":"chapter", "ts":1}),
        json!({"id":"u1", "kind":"user", "ts":2}),
    ] {
        log.append(&stream, &event).unwrap();
    }
    assert_eq!(log.since_chapter(&stream, "c1").unwrap().len(), 2);
    let file = root.path().join("transcripts/ada/1.jsonl");
    let mut handle = fs::OpenOptions::new().append(true).open(&file).unwrap();
    writeln!(handle, "{}", json!({"id":"u2", "kind":"user", "ts":3})).unwrap();
    drop(handle);
    log.take_parse_counts();
    assert_eq!(
        log.since_chapter(&stream, "c1").unwrap(),
        fold(parse_lines(&fs::read_to_string(&file).unwrap()))
    );
    assert_eq!(log.take_parse_counts().get(&stream), Some(&1));
}

/// A tape written the way a long one is: messages, runs of steps rewritten
/// as they finish, cards and links, a message marked `silent`, and lines
/// that rewrite something far up the tape, across several [`STRIDE`]s.
fn long_tape() -> Vec<Value> {
    let mut written = Vec::new();
    for n in 0..300u32 {
        let ts = i64::from(n);
        match n % 10 {
            0 => written.push(json!({"id":format!("u{n}"), "kind":"user", "ts":ts, "text":"hi"})),
            1 => written.push(json!({"id":format!("a{n}"), "kind":"agent", "ts":ts, "text":"yes"})),
            7 => written.push(json!({"id":format!("perm:{n}"), "kind":"permission", "ts":ts})),
            8 => written.push(
                json!({"id":format!("link:run:r{n}"), "kind":"link", "ts":ts,
                "thread":format!("r{n}"), "threadKind":"run", "title":"T", "state":"live"}),
            ),
            _ => {
                written.push(
                    json!({"id":format!("t{n}"), "kind":"tool", "ts":ts, "status":"pending"}),
                );
                written.push(
                    json!({"id":format!("t{n}"), "kind":"tool", "ts":ts, "status":"completed"}),
                );
            }
        }
        if n % 37 == 0 && n > 0 {
            // A receipt on a line long ago, and a card settled late.
            written.push(json!({"id":"u0", "kind":"user", "ts":0, "text":"hi", "receipt":"read"}));
            written.push(json!({"id":format!("perm:{}", n / 37 * 10 + 7), "kind":"permission", "ts":ts, "decision":"allow"}));
        }
    }
    // A long turn of steps alone, and a silent line before it.
    written.push(json!({"id":"quiet", "kind":"user", "ts":400, "text":"x", "silent":true}));
    for n in 0..150u32 {
        written
            .push(json!({"id":format!("long{n}"), "kind":"tool", "ts":500, "status":"completed"}));
    }
    written
}

/// What the log must answer, computed from the fold of `written` alone.
fn expected_tail(written: &[Value], start: &dyn Fn(usize, Option<usize>) -> usize) -> Vec<Value> {
    let folded = fold(written.iter().cloned());
    let said = folded.iter().rposition(crate::chapters::is_message);
    folded[start(folded.len(), said).min(folded.len())..].to_vec()
}

fn expected_glance(written: &[Value]) -> Vec<Value> {
    let folded = fold(written.iter().cloned());
    let preview = folded
        .iter()
        .rposition(|e| crate::chapters::is_message(e) && e["silent"] != true);
    folded
        .iter()
        .enumerate()
        .filter(|(at, e)| {
            Some(*at) == preview
                || crate::log::KEPT_KINDS.contains(&e["kind"].as_str().unwrap_or(""))
        })
        .map(|(_, e)| e.clone())
        .collect()
}

/// Where a read of a fold's last lines starts, from its length and its last message.
type Start = Box<dyn Fn(usize, Option<usize>) -> usize>;

/// The windows a phone and the desk open a tape on, and some at the edges.
fn windows() -> Vec<Start> {
    let mut starts: Vec<Start> = Vec::new();
    for window in [0usize, 1, 5, 63, 64, 65, 129, 200, 400, 10_000] {
        starts.push(Box::new(move |len, _| len.saturating_sub(window)));
        starts.push(Box::new(move |len, said: Option<usize>| {
            let start = len.saturating_sub(window);
            said.map_or(start, |said| said.min(start))
        }));
    }
    starts
}

/// A window of a tape over the fold budget comes from its activity, read off
/// disk from the place it starts, and is exactly the fold's last lines: across
/// rewrites of lines far above the window, a window that reaches back to the
/// last thing said, a second segment, a restart and a compaction. Nothing is
/// parsed whole after the first read; the glance and the kinds asked for agree
/// with the fold too.
#[test]
fn an_over_budget_tape_hands_over_its_last_lines_without_a_parse() {
    let root = tempfile::tempdir().unwrap();
    let stream = StreamId::Tape("ada".into());
    let log = Log::open(root.path()).with_fold_budget(0);
    let check = |log: &Log, written: &[Value]| {
        for start in windows() {
            let (tail, _) = log.snapshot_tail(&stream, &start);
            assert_eq!(tail, expected_tail(written, &start));
        }
        assert_eq!(
            log.snapshot_glance(&stream, |lines| lines).0,
            expected_glance(written)
        );
        let kinds = ["link", "permission"];
        assert_eq!(
            log.of_kinds(&stream, &kinds),
            fold(written.iter().cloned())
                .into_iter()
                .filter(|e| kinds.contains(&e["kind"].as_str().unwrap()))
                .collect::<Vec<_>>()
        );
    };
    let mut written = Vec::new();
    for event in long_tape() {
        log.append(&stream, &event).unwrap();
        written.push(event);
        if written.len() % 97 == 0 {
            check(&log, &written);
        }
    }
    check(&log, &written);
    assert_eq!(log.take_parse_counts().get(&stream), Some(&1));
    assert!(log.writer.lock().unwrap().get(&stream).is_none());

    // A restart reads it once; a compaction seeds the activity from what it
    // wrote, so it is not read again.
    let restarted = Log::open(root.path()).with_fold_budget(0);
    check(&restarted, &written);
    assert!(restarted.compact(&stream).unwrap().is_some());
    check(&restarted, &written);
    for n in 0..80 {
        let event = json!({"id":format!("after{n}"), "kind":"tool", "ts":600});
        restarted.append(&stream, &event).unwrap();
        written.push(event);
    }
    check(&restarted, &written);
    assert_eq!(restarted.take_parse_counts().get(&stream), Some(&1));

    // A second segment: a window crosses from one file into the next.
    let more = json!({"id":"seg2", "kind":"agent", "ts":700, "text":"next"});
    fs::write(
        root.path().join("transcripts/ada/2.jsonl"),
        format!("{more}\n"),
    )
    .unwrap();
    written.push(more);
    let crossing = Log::open(root.path()).with_fold_budget(0);
    for n in 0..70 {
        let event = json!({"id":format!("t2-{n}"), "kind":"tool", "ts":800});
        crossing.append(&stream, &event).unwrap();
        written.push(event);
    }
    check(&crossing, &written);
    assert_eq!(crossing.take_parse_counts().get(&stream), Some(&1));
}

/// A window read off disk that finds a line its activity has no place for
/// (the file changed behind the log's back) is not trusted: the tape is read
/// whole, and the window is the new fold's.
#[test]
fn a_window_that_does_not_match_the_activity_is_read_whole_instead() {
    let root = tempfile::tempdir().unwrap();
    let stream = StreamId::Tape("ada".into());
    let log = Log::open(root.path()).with_fold_budget(0);
    let mut written = long_tape();
    for event in &written {
        log.append(&stream, event).unwrap();
    }
    let last = |len: usize, _| len.saturating_sub(10);
    assert_eq!(
        log.snapshot_tail(&stream, last).0,
        expected_tail(&written, &last)
    );
    let file = root.path().join("transcripts/ada/1.jsonl");
    let behind = json!({"id":"behind", "kind":"user", "ts":9});
    writeln!(
        fs::OpenOptions::new().append(true).open(&file).unwrap(),
        "{behind}"
    )
    .unwrap();
    written.push(behind);
    log.take_parse_counts();
    assert_eq!(
        log.snapshot_tail(&stream, last).0,
        expected_tail(&written, &last)
    );
    assert_eq!(log.take_parse_counts().get(&stream), Some(&1));
}

/// A desk that has just opened compacts each stream; the compaction leaves the
/// fold and the activity it wrote behind, so the first read after it parses
/// nothing. A tape with older segments is left to be read.
#[test]
fn a_compaction_leaves_the_stream_warm() {
    let root = tempfile::tempdir().unwrap();
    let stream = StreamId::Tape("ada".into());
    let written = long_tape();
    {
        let log = Log::open(root.path());
        for event in &written {
            log.append(&stream, event).unwrap();
        }
    }
    for budget in [0, usize::MAX / 2] {
        let log = Log::open(root.path()).with_fold_budget(budget);
        log.compact(&stream).unwrap();
        assert_eq!(log.load(&stream).len(), fold(written.iter().cloned()).len());
        let (open, _) = log.chapter_activity(&stream);
        assert!(open.is_none());
        let parses = log.take_parse_counts().get(&stream).copied();
        // Over the budget the load parses (no fold is kept); the activity
        // answered the rest. Inside it, the fold answered everything.
        assert_eq!(parses, (budget == 0).then_some(1));
        assert_eq!(
            log.snapshot_glance(&stream, |l| l).0,
            expected_glance(&written)
        );
        assert_eq!(log.take_parse_counts().get(&stream), None);
    }
}

/// A thread's link is read once from its stream and then kept as its head,
/// across the link rewritten, other lines, and a stream with no link yet;
/// a second link of the same thread under another id, or the head rewritten
/// as something else, sends the next read back to the stream.
#[test]
fn a_threads_link_is_kept_as_its_head_and_follows_its_rewrites() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path()).with_fold_budget(0);
    let thread = hotline_contract::ThreadId::run("r1");
    let stream = StreamId::Run("r1".into());
    let link = |id: &str, state: &str| json!({"id":id, "kind":"link", "ts":1, "thread":"r1", "threadKind":"run", "title":"Work", "state":state});
    let expected = |log: &Log| crate::link::Link::find(&log.load(&stream), &thread);
    let steps = [
        json!({"id":"task", "kind":"user", "ts":0, "text":"go"}),
        link("link:run:r1", "live"),
        json!({"id":"t1", "kind":"tool", "ts":2}),
        link("link:run:r1", "parked"),
        // Another thread's link on this stream is not this one's head.
        json!({"id":"other", "kind":"link", "ts":3, "thread":"r2", "threadKind":"run", "title":"x", "state":"live"}),
        link("link:run:r1", "live"),
    ];
    assert_eq!(log.thread_link(&thread), None);
    assert_eq!(log.take_parse_counts().get(&stream), Some(&1));
    for event in &steps {
        log.append(&stream, event).unwrap();
        let answer = log.thread_link(&thread);
        let parses = log.take_parse_counts().get(&stream).copied();
        assert_eq!(answer, expected(&log), "after {event}");
        log.take_parse_counts();
        assert_eq!(parses, None, "no read of the stream after {event}");
    }
    for event in [
        link("second", "closed"),
        json!({"id":"link:run:r1", "kind":"notice", "ts":4}),
    ] {
        log.append(&stream, &event).unwrap();
        assert_eq!(log.thread_link(&thread), expected(&log), "after {event}");
        log.take_parse_counts();
    }
    log.compact(&stream).unwrap();
    assert_eq!(log.thread_link(&thread), expected(&log));
}

/// A message rewritten as a card, and a card rewritten as a message: a tape
/// built from its file, where those lines are read past without the activity
/// being dropped, keeps every card the fold has, and answers its cards, its
/// glance and its window as the fold does; so does a tape the lines are
/// appended to live.
#[test]
fn a_message_rewritten_as_a_card_and_back_is_kept_as_the_fold_has_it() {
    let lines = [
        json!({"id":"u1", "kind":"user", "ts":1, "text":"hi"}),
        json!({"id":"perm:1", "kind":"permission", "ts":2}),
        json!({"id":"a1", "kind":"agent", "ts":3, "text":"asking"}),
        // The last message, and the one a preview reads, becomes a card.
        json!({"id":"a1", "kind":"human_action", "ts":3, "status":"pending", "actionId":"1"}),
        // A card becomes a message.
        json!({"id":"perm:1", "kind":"agent", "ts":4, "text":"no card after all"}),
        json!({"id":"u2", "kind":"user", "ts":5, "text":"well"}),
        // The newest message becomes a cookie card, and then a credential one.
        json!({"id":"u2", "kind":"cookie_ask", "ts":5, "status":"pending"}),
        json!({"id":"u2", "kind":"credential_ask", "ts":5, "status":"pending", "actionId":"2"}),
    ];
    let stream = StreamId::Tape("ada".into());
    let cards = ["human_action", "permission", "cookie_ask", "credential_ask"];
    let check = |log: &Log, written: &[Value]| {
        let folded = fold(written.iter().cloned());
        assert_eq!(
            log.of_kinds(&stream, &cards),
            folded
                .iter()
                .filter(|e| cards.contains(&e["kind"].as_str().unwrap()))
                .cloned()
                .collect::<Vec<_>>(),
            "after {}",
            written.last().unwrap()
        );
        assert_eq!(
            log.snapshot_glance(&stream, |l| l).0,
            expected_glance(written)
        );
        let last = |len: usize, said: Option<usize>| said.map_or(len, |said| said.min(len));
        assert_eq!(
            log.snapshot_tail(&stream, last).0,
            expected_tail(written, &last)
        );
    };

    // Live: each line appended, the activity answering after every one.
    let root = tempfile::tempdir().unwrap();
    let live = Log::open(root.path()).with_fold_budget(0);
    let mut written = Vec::new();
    for line in &lines {
        live.append(&stream, line).unwrap();
        written.push(line.clone());
        check(&live, &written);
    }

    // Built: every prefix of the lines written to a file, then read by a
    // desk that has just opened.
    for upto in 1..=lines.len() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("transcripts/ada");
        fs::create_dir_all(&dir).unwrap();
        let text: String = lines[..upto].iter().map(|l| format!("{l}\n")).collect();
        fs::write(dir.join("1.jsonl"), text).unwrap();
        let opened = Log::open(root.path()).with_fold_budget(0);
        // Build the activity from the file with a chapter question first.
        opened.chapter_activity(&stream);
        check(&opened, &lines[..upto]);
        assert_eq!(opened.take_parse_counts().get(&stream), Some(&1));
    }
}

/// Past the number of threads' links it keeps, the log lets go of the one
/// read longest ago, not of every one: the newest stay warm, and reading the
/// threads again reads only the ones let go.
#[test]
fn past_its_limit_the_log_lets_go_of_the_oldest_threads_links_only() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path()).with_head_budget(4);
    let runs: Vec<String> = (0..6).map(|n| format!("r{n}")).collect();
    for run in &runs {
        log.append(
            &StreamId::Run(run.clone()),
            &json!({"id":format!("link:run:{run}"), "kind":"link", "ts":1, "thread":run,
                "threadKind":"run", "title":"Work", "state":"live"}),
        )
        .unwrap();
    }
    // Every fold of a run is let go too, so a head is all that is warm.
    let log = Log::open(root.path())
        .with_fold_budget(0)
        .with_head_budget(4);
    let read = |run: &str| {
        let link = log.thread_link(&hotline_contract::ThreadId::run(run));
        assert_eq!(link.map(|link| link.thread.key), Some(run.to_string()));
    };
    let parsed = |log: &Log| {
        let mut runs: Vec<String> = log
            .take_parse_counts()
            .into_keys()
            .map(|stream| match stream {
                StreamId::Run(run) => run,
                other => panic!("{other:?}"),
            })
            .collect();
        runs.sort();
        runs
    };
    for run in &runs {
        read(run);
    }
    assert_eq!(parsed(&log).len(), 6, "each read once");
    // The four read last are kept.
    for run in &runs[2..] {
        read(run);
    }
    assert_eq!(parsed(&log), [] as [String; 0], "the newest four stay warm");
    // The two let go are read again, and only they.
    for run in &runs[..2] {
        read(run);
    }
    assert_eq!(parsed(&log), ["r0", "r1"]);
    // Which let go of the two read longest ago, r2 and r3, and kept r4, r5.
    for run in &runs[4..] {
        read(run);
    }
    assert_eq!(parsed(&log), [] as [String; 0]);
}

/// A page of older lines of a tape over the fold budget is read from where
/// it starts, placed by the activity, and is the fold's: before a line near
/// the end, in the middle and at the top, reaching back to a line further
/// up, with rewrites below the page, and nothing parsed whole once warm. A
/// line the tape does not have is no page.
#[test]
fn a_page_of_older_lines_is_the_folds_without_a_parse() {
    let root = tempfile::tempdir().unwrap();
    let stream = StreamId::Tape("ada".into());
    let log = Log::open(root.path()).with_fold_budget(0);
    let written = long_tape();
    for event in &written {
        log.append(&stream, event).unwrap();
    }
    let folded = fold(written.iter().cloned());
    let expected = |before: &str, limit: usize, through: Option<&str>| {
        let end = folded.iter().position(|e| e["id"] == before)?;
        let reach = through
            .and_then(|t| folded[..end].iter().position(|e| e["id"] == t))
            .map(|at| at.saturating_sub(40));
        let start = reach.unwrap_or_else(|| end.saturating_sub(limit));
        Some((folded[start..end].to_vec(), start > 0))
    };
    log.chapter_activity(&stream);
    log.take_parse_counts();
    let id = |at: usize| folded[at]["id"].as_str().unwrap().to_string();
    let last = folded.len() - 1;
    for before in [
        id(last),
        id(last - 70),
        id(200),
        id(65),
        id(64),
        id(1),
        id(0),
    ] {
        for limit in [1, 10, 63, 64, 400] {
            for through in [None, Some(id(3)), Some(id(130)), Some(id(last))] {
                assert_eq!(
                    log.page(&stream, &before, limit, through.as_deref(), 40),
                    expected(&before, limit, through.as_deref()),
                    "before {before}, {limit}, through {through:?}"
                );
            }
        }
    }
    assert_eq!(log.page(&stream, "nobody", 10, None, 40), None);
    assert_eq!(log.take_parse_counts().get(&stream), None);
}
