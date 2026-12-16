//! How a snapshot is shaped for the seat that reads it: a phone's window and budget.

use super::RoomHandle;
use crate::contract::SessionConfigCategory;
use crate::log::StreamId;
use crate::thread::Link;
use serde_json::{Value, json};
use std::sync::Arc;

/// A stream's fold, then its events, and on a tape the deltas that are never
/// written beside them. A thread's link is sent as the marker its kind has
/// always had (see [`Link::wire`]), or as itself to a client that declared
/// `threads2` (see [`Link::threads2`]).
fn public_snapshot(events: Vec<Value>, stream: &StreamId, threads2: bool) -> Vec<Value> {
    if *stream == StreamId::Room {
        events
            .into_iter()
            .map(crate::mcp::public_room_event)
            .collect()
    } else {
        events
            .into_iter()
            .map(|event| link_as_sent(event, threads2))
            .collect()
    }
}

/// An event as this client is sent it: a thread's link as the one `link` shape
/// when it declared `threads2`, and as the marker its kind has always had when
/// it did not.
pub(super) fn link_as_sent(event: Value, threads2: bool) -> Value {
    if threads2 {
        Link::threads2(event)
    } else {
        Link::wire(event)
    }
}

/// A computer frame the phone can afford: no wider than this, a JPEG at
/// this quality, and only when that comes out under this many bytes.
/// Otherwise the frame is stripped as before and the desktop keeps the
/// full picture.
const PHONE_FRAME_WIDTH: u32 = 720;
const PHONE_FRAME_QUALITY: u8 = 60;
const PHONE_FRAME_BYTES: usize = 96 * 1024;

/// The phone-sized copy of a frame's data URL, when one fits the budget.
fn phone_frame(data_url: &str) -> Option<String> {
    use base64::{Engine, prelude::BASE64_STANDARD};
    let (_, encoded) = data_url.split_once(";base64,")?;
    let decoded = image::load_from_memory(&BASE64_STANDARD.decode(encoded).ok()?).ok()?;
    let sized = if decoded.width() > PHONE_FRAME_WIDTH {
        decoded.resize(
            PHONE_FRAME_WIDTH,
            u32::MAX,
            image::imageops::FilterType::Triangle,
        )
    } else {
        decoded
    };
    let mut out = std::io::Cursor::new(Vec::new());
    sized
        .to_rgb8()
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut out,
            PHONE_FRAME_QUALITY,
        ))
        .ok()?;
    let jpeg = out.into_inner();
    (jpeg.len() <= PHONE_FRAME_BYTES)
        .then(|| format!("data:image/jpeg;base64,{}", BASE64_STANDARD.encode(jpeg)))
}

// The phone shows a bounded recent window; full history remains on desktop.
/// Whether this config is the one a phone may set: a model's effort, by the
/// category the session reports rather than by the name a harness gave it,
/// or for a teammate at rest the category its agent last offered it under.
pub(super) fn effort_config(
    log: &crate::log::Log,
    room: &Arc<dyn RoomHandle>,
    persona_id: &str,
    config_id: &str,
) -> bool {
    super::roster::offered_info(log, room, persona_id)
        .configs
        .iter()
        .any(|config| {
            config.id == config_id && config.category == Some(SessionConfigCategory::Effort)
        })
}

pub(super) fn phone_event(mut event: Value) -> Value {
    let mut truncated = false;
    if let Some(text) = event.get("text").and_then(Value::as_str)
        && text.len() > 8192
    {
        let short: String = text.chars().take(2000).collect();
        event["text"] = json!(format!("{short}\n[Continue reading on desktop]"));
        truncated = true;
    }
    // A frame whose capture the desk kept carries a thumbnail already
    // smaller than the phone's copy would be, and the phone is sent it as
    // it is (`sent/capture.rs`).
    let thumbnail = event.get("whole").is_some();
    if let Some(data_url) = event.get("dataUrl").and_then(Value::as_str)
        && !thumbnail
    {
        if let Some(small) = phone_frame(data_url) {
            event["dataUrl"] = json!(small);
        } else {
            event
                .as_object_mut()
                .expect("an event with a dataUrl is an object")
                .remove("dataUrl");
            truncated = true;
        }
    }
    if event.get("output").is_some() {
        event
            .as_object_mut()
            .expect("an event with an output is an object")
            .remove("output");
        truncated = true;
    }
    if truncated {
        event["mobileTruncated"] = json!(true);
    }
    event
}
/// How many of a tape's lines the window's subscription opens with. A busy
/// teammate's tape runs to thousands of lines and megabytes; the window draws
/// the last of them and asks for older ones with `tape.page` as you scroll.
const DESK_TAPE_WINDOW: usize = 400;

/// Where a tape's window starts: `len` lines from the end, or further back
/// to the last thing said when those are all steps. A turn that has run for a
/// long time is tool calls and thoughts alone, and a window with no message
/// in it draws a blank chat until the turn ends.
fn window_start(events: &[Value], len: usize) -> usize {
    let said = events.iter().rposition(|event| {
        matches!(
            event.get("kind").and_then(Value::as_str),
            Some("user" | "agent")
        )
    });
    tape_window_start(events.len(), said, len)
}

/// [`window_start`] from the fold's length and the place of its last
/// message alone, which is all it reads: `len` lines from the end, or the
/// last thing said when that is further back.
fn tape_window_start(lines: usize, said: Option<usize>, len: usize) -> usize {
    let start = lines.saturating_sub(len);
    said.map_or(start, |said| said.min(start))
}

/// Where the lines a seat opens a stream with start, from the fold's length
/// and the place of its last message: the cut [`snapshot_shaped`] makes, so
/// the log can hand over those lines alone and not the whole stream. `None`
/// when the seat is sent the whole stream (the desk's room and threads, and
/// a phone's room, which carries every live setting however old). A link
/// is sent as another link kind and never as a message, so the place of the
/// last message is the same before and after [`public_snapshot`].
pub(super) fn opening_start(
    stream: &StreamId,
    phone: bool,
    window: Option<usize>,
) -> Option<impl Fn(usize, Option<usize>) -> usize + use<>> {
    let tape = matches!(stream, StreamId::Tape(_));
    let window = if phone {
        if *stream == StreamId::Room {
            return None;
        }
        window.unwrap_or(PHONE_WINDOW).min(PHONE_WINDOW)
    } else if tape {
        DESK_TAPE_WINDOW
    } else {
        return None;
    };
    Some(move |lines: usize, said: Option<usize>| {
        if tape {
            tape_window_start(lines, said, window)
        } else {
            lines.saturating_sub(window)
        }
    })
}

/// How many lines a phone's window opens with, and the most it may ask for.
pub(super) const PHONE_WINDOW: usize = 200;
/// The most a phone's snapshot or page carries, in bytes of JSON.
const PHONE_BYTES: usize = 512 * 1024;
/// The most a desk or owner seat's opening of a thread, or page of older
/// lines, carries, in bytes of JSON. A capture of a screen is a line of up to
/// a couple of megabytes, so a window of 400 lines can run past what one
/// frame may carry (32 MB on the sealed link between desks, its bridge and an
/// owner's socket) and would never arrive. This is well under all of them,
/// and a slow desk (a Raspberry Pi) sends it in a moment.
pub(super) const DESK_BYTES: usize = 8 * 1024 * 1024;

/// Events cut for a desk or owner seat, newest kept first until
/// [`DESK_BYTES`] is spent, and always at least the newest. Each event is
/// measured once, as it is written out, and none past the budget is. True
/// when older lines were left out, which are then still above.
pub(super) fn desk_budget(events: Vec<Value>) -> (Vec<Value>, bool) {
    let total = events.len();
    let mut used = 0;
    let mut kept = Vec::new();
    for event in events.into_iter().rev() {
        used += json_len(&event);
        if used > DESK_BYTES && !kept.is_empty() {
            break;
        }
        kept.push(event);
    }
    let cut = kept.len() < total;
    kept.reverse();
    (kept, cut)
}

/// The length of an event's JSON, counted as it is written and not kept.
fn json_len(event: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // Writing a `Value` to a sink that cannot fail does not fail.
    let _ = serde_json::to_writer(&mut count, event);
    count.0
}

/// Events cut for a phone, newest kept first until the budget is spent:
/// what a page of older lines or a window comes to on a phone's link.
pub(super) fn phone_budget(events: Vec<Value>) -> Vec<Value> {
    let mut used = 0;
    let mut kept = Vec::new();
    for event in events.into_iter().rev() {
        let event = phone_event(event);
        used += event.to_string().len();
        if used > PHONE_BYTES && !kept.is_empty() {
            break;
        }
        kept.push(event);
    }
    kept.reverse();
    kept
}

/// What a phone's room snapshot always carries, and what it never does.
///
/// A folded setting keeps the slot it was first written in, so an old one
/// (calls, servers, models) sits far behind the window. The phone folds its
/// settings from the snapshot, so one left out reads as its default and a
/// write from the phone would then rebuild it from that default. Every live
/// setting is sent ahead of the window, uncut, whatever its age.
///
/// The phone reads no `exchange_pair`: that bookkeeping only takes window
/// slots, so it is left out.
fn phone_room(events: Vec<Value>, window: usize) -> Vec<Value> {
    let mut settings = Vec::new();
    let mut rest = Vec::new();
    for event in events {
        let deleted = event.get("deleted") == Some(&Value::Bool(true));
        match event.get("kind").and_then(Value::as_str) {
            Some("setting") if !deleted => settings.push(event),
            Some("setting" | "exchange_pair") => {}
            _ => rest.push(event),
        }
    }
    let skip = rest.len().saturating_sub(window);
    settings.extend(phone_budget(rest.into_iter().skip(skip).collect()));
    settings
}

/// A stream's opening lines as this socket is sent them, and whether older
/// lines were left out for [`DESK_BYTES`]. A phone gets a window of `window`
/// lines (or [`PHONE_WINDOW`]), cut and within budget; on the room, every
/// live setting besides (see [`phone_room`]). A desk or owner seat gets a
/// tape's last lines, and a thread's within [`DESK_BYTES`].
pub(super) fn snapshot_shaped(
    events: Vec<Value>,
    stream: &StreamId,
    phone: bool,
    window: Option<usize>,
    threads2: bool,
) -> (Vec<Value>, bool) {
    let events = public_snapshot(events, stream, threads2);
    if !phone {
        // The desk and its owner device open a tape on its last lines and
        // page back with `tape.page`; a whole tape is too much to draw.
        let events = if matches!(stream, StreamId::Tape(_)) && events.len() > DESK_TAPE_WINDOW {
            let skip = window_start(&events, DESK_TAPE_WINDOW);
            events.into_iter().skip(skip).collect()
        } else {
            events
        };
        // The threads whose lines can carry a capture of a screen.
        return match stream {
            StreamId::Tape(_) | StreamId::Side(_) | StreamId::Run(_) | StreamId::Job(_) => {
                desk_budget(events)
            }
            _ => (events, false),
        };
    }
    let window = window.unwrap_or(PHONE_WINDOW).min(PHONE_WINDOW);
    if *stream == StreamId::Room {
        return (phone_room(events, window), false);
    }
    let skip = if matches!(stream, StreamId::Tape(_)) {
        window_start(&events, window)
    } else {
        events.len().saturating_sub(window)
    };
    (phone_budget(events.into_iter().skip(skip).collect()), false)
}
