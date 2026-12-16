//! A desk or owner seat's opening of a thread, and a page of older lines,
//! stay within [`DESK_BYTES`]: a tape full of screen captures would otherwise
//! outgrow what one frame may carry, and never arrive.

use super::super::phone::{DESK_BYTES, desk_budget, snapshot_shaped};
use super::super::subscribe::{desk_page, thread_page};
use super::*;

/// A capture of a screen as big as a real one: about a megabyte and a half.
const FRAME: usize = 3 * DESK_BYTES / 16;

fn frame(n: usize) -> Value {
    json!({
        "kind": "computer_frame", "id": format!("f{n}"), "ts": n,
        "dataUrl": format!("data:image/png;base64,{}", "A".repeat(FRAME)),
    })
}

fn said(n: usize) -> Value {
    json!({ "kind": "agent", "id": format!("a{n}"), "ts": n, "text": "Done." })
}

/// A said line and a capture, `pairs` times: twice as many lines.
fn captures(pairs: usize) -> Vec<Value> {
    (0..pairs)
        .flat_map(|n| [said(2 * n), frame(2 * n + 1)])
        .collect()
}

fn bytes(events: &[Value]) -> usize {
    events.iter().map(|event| event.to_string().len()).sum()
}

fn ids(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .map(|event| event["id"].as_str().unwrap())
        .collect()
}

#[test]
fn the_budget_keeps_the_newest_lines_and_says_older_ones_were_left_out() {
    let all = captures(20);
    assert!(bytes(&all) > 3 * DESK_BYTES);
    let (kept, cut) = desk_budget(all.clone());
    assert!(cut);
    assert!(bytes(&kept) <= DESK_BYTES, "{} bytes", bytes(&kept));
    // The newest, in order, and as many as fit: one more would not.
    assert_eq!(kept[..], all[all.len() - kept.len()..]);
    let one_more = &all[all.len() - kept.len() - 1..];
    assert!(bytes(one_more) > DESK_BYTES);
}

#[test]
fn the_budget_keeps_one_line_however_big() {
    let huge = json!({
        "kind": "computer_frame", "id": "f", "ts": 1,
        "dataUrl": "A".repeat(DESK_BYTES + 1),
    });
    let (kept, cut) = desk_budget(vec![said(0), huge.clone()]);
    assert_eq!(kept, vec![huge.clone()]);
    assert!(cut);
    let (alone, cut) = desk_budget(vec![huge.clone()]);
    assert_eq!(alone, vec![huge]);
    assert!(!cut);
}

#[test]
fn a_thread_within_the_budget_is_sent_whole() {
    let small = captures(2);
    assert_eq!(desk_budget(small.clone()), (small.clone(), false));
    assert_eq!(desk_budget(Vec::new()), (Vec::new(), false));
    for stream in [
        StreamId::Tape("ada".into()),
        StreamId::Side("s1".into()),
        StreamId::Run("r1".into()),
        StreamId::Job("j1".into()),
    ] {
        let (sent, more) = snapshot_shaped(small.clone(), &stream, false, None, true);
        assert_eq!((sent, more), (small.clone(), false), "{stream:?}");
    }
}

#[test]
fn a_desk_opens_a_thread_of_captures_on_its_newest_lines_within_the_budget() {
    let all = captures(20);
    for stream in [
        StreamId::Tape("ada".into()),
        StreamId::Side("s1".into()),
        StreamId::Run("r1".into()),
        StreamId::Job("j1".into()),
    ] {
        let (sent, more) = snapshot_shaped(all.clone(), &stream, false, None, true);
        assert!(more, "{stream:?}");
        assert!(bytes(&sent) <= DESK_BYTES, "{stream:?}");
        assert_eq!(sent[..], all[all.len() - sent.len()..], "{stream:?}");
    }
    // The room is never cut, and a phone is cut by its own budget as before.
    let (room, more) = snapshot_shaped(all.clone(), &StreamId::Room, false, None, true);
    assert_eq!((room.len(), more), (all.len(), false));
    let (_, more) = snapshot_shaped(all, &StreamId::Tape("ada".into()), true, None, true);
    assert!(!more);
}

#[test]
fn a_page_of_captures_is_cut_to_the_budget_and_says_more_are_above() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let tape = StreamId::Tape("ada".into());
    let all = captures(20);
    for event in &all {
        log.append(&tape, event).unwrap();
    }
    log.append(&tape, &said(99)).unwrap();

    // The page reaches the tape's first line, so the log says none are above.
    let page = thread_page(&log, &tape, "a99", None, None, true);
    assert_eq!(page["more"], false);
    assert_eq!(page["events"].as_array().unwrap().len(), all.len());
    let page = desk_page(page);
    let events = page["events"].as_array().unwrap();
    assert_eq!(page["more"], true, "the lines left out are still above");
    assert!(bytes(events) <= DESK_BYTES);
    assert_eq!(events[..], all[all.len() - events.len()..]);

    // A page within the budget is as the log gave it.
    let small = thread_page(&log, &tape, "a2", None, None, true);
    assert_eq!(ids(small["events"].as_array().unwrap()), ["a0", "f1"]);
    assert_eq!(desk_page(small.clone()), small);
}

/// Over a desk's socket: the snapshot of a tape of captures arrives, within
/// the budget and saying older lines are above, a short tape's snapshot is the
/// frame it always was, and a page asked for is cut the same way.
#[tokio::test]
async fn a_desk_seat_is_sent_a_tape_of_captures_within_the_budget() {
    let (_root, log, port) = door("desk-budget");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let bob = create(&mut socket, 5, "Bob").await;
    let short_id = ada["id"].as_str().unwrap().to_string();
    let persona_id = bob["id"].as_str().unwrap().to_string();
    log.append(&StreamId::Tape(short_id.clone()), &said(0))
        .unwrap();
    let tape = StreamId::Tape(persona_id.clone());
    for event in captures(20) {
        log.append(&tape, &event).unwrap();
    }
    log.append(&tape, &said(99)).unwrap();

    ask(&mut socket, json!({ "id": 2, "sub": { "tape": short_id } })).await;
    let short = heard_where(&mut socket, |frame| {
        frame["sub"] == 2 && frame["snapshot"].is_array()
    })
    .await;
    assert_eq!(short, json!({ "sub": 2, "snapshot": [said(0)] }));

    ask(
        &mut socket,
        json!({ "id": 3, "sub": { "tape": persona_id } }),
    )
    .await;
    let long = heard_where(&mut socket, |frame| {
        frame["sub"] == 3 && frame["snapshot"].is_array()
    })
    .await;
    assert_eq!(long["more"], true);
    let lines = long["snapshot"].as_array().unwrap();
    assert!(bytes(lines) <= DESK_BYTES);
    assert_eq!(lines.last().unwrap()["id"], "a99");

    ask(
        &mut socket,
        json!({ "id": 4, "cmd": "thread.page", "params": {
            "thread": { "kind": "dm", "key": persona_id }, "before": "a99"
        } }),
    )
    .await;
    let page = answered(&mut socket, 4).await;
    assert_eq!(page["ok"], true, "{page}");
    assert_eq!(page["result"]["more"], true);
    let events = page["result"]["events"].as_array().unwrap();
    assert!(bytes(events) <= DESK_BYTES);
    assert_eq!(events.last().unwrap()["id"], "f39");
}
