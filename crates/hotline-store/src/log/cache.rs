//! Derived state under the log's writer lock. Disk remains the restart record.
//!
//! Three kinds of it. A [`Fold`] is a whole stream folded, kept while the
//! streams held stay inside [`MAX_BYTES`] of heap. A tape's [`Activity`] is
//! what a message, a roster row or a phone's window asks of its tape (the
//! chapter markers, the last thing said, the lines of the few kinds in
//! [`super::KEPT_KINDS`], where each id sits in the fold and where every
//! [`STRIDE`]th place first appears on disk), which is a few bytes an event
//! rather than the event: it is kept whether or not the tape's fold fits, so
//! a teammate whose tape has outgrown the fold cache is not parsed whole on
//! every line said to it or every time a window of it is opened. A thread's
//! [`Head`] is the link at the head of its own stream, so listing a
//! teammate's threads reads no run or side thread whole.
use super::StreamId;
use crate::link::Link;
use hotline_contract::ThreadId;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::mem::size_of;

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_STREAMS: usize = 64;
/// How many threads' heads are kept: each is one link line (a few hundred
/// bytes), and a desk can hold thousands of runs, every one of which a
/// listing of its teammate's threads reads. Past this the least recently
/// read is let go, so a listing smaller than this stays warm.
const MAX_HEADS: usize = 16_384;
/// Every this many places in the fold, where the place's id first appears
/// on disk: what a read of the fold's last lines starts from.
pub(super) const STRIDE: u32 = 64;

pub(super) struct Cache {
    entries: HashMap<StreamId, Fold>,
    activities: HashMap<StreamId, Activity>,
    heads: HashMap<StreamId, Head>,
    /// [`MAX_HEADS`], except in a test of what happens past it.
    head_budget: usize,
    clock: u64,
    /// [`MAX_BYTES`], except in a test that needs a tape over it without
    /// writing 20 MB to disk.
    budget: usize,
}

impl Default for Cache {
    fn default() -> Self {
        Self::with_budget(MAX_BYTES)
    }
}

pub(super) struct Fold {
    pub events: Vec<Value>,
    positions: HashMap<String, usize>,
    chapter: Option<usize>,
    message: Option<usize>,
    bytes: usize,
    used: u64,
}

impl Fold {
    pub fn new(events: Vec<Value>) -> Self {
        let mut fold = Self {
            events: Vec::new(),
            positions: HashMap::new(),
            chapter: None,
            message: None,
            bytes: 0,
            used: 0,
        };
        for event in events {
            fold.append(event);
        }
        fold
    }

    pub fn contains(&self, id: &str) -> bool {
        self.positions.contains_key(id)
    }

    /// The fold from the chapter marker `id` on, the marker first.
    pub fn since_chapter(&self, id: &str) -> Option<Vec<Value>> {
        let &index = self.positions.get(id)?;
        (self.events[index]["kind"] == "chapter").then(|| self.events[index..].to_vec())
    }

    /// Every chapter marker, oldest first.
    pub fn chapters(&self) -> Vec<Value> {
        self.events
            .iter()
            .filter(|event| event["kind"] == "chapter")
            .cloned()
            .collect()
    }

    /// The cards a stop or a restart would expire, in fold order.
    pub fn live_cards(&self) -> Vec<Value> {
        self.events
            .iter()
            .filter(|event| super::orphanable(event))
            .cloned()
            .collect()
    }

    /// The exchange pause cards still pending, in fold order.
    pub fn pending_pauses(&self) -> Vec<Value> {
        self.events
            .iter()
            .filter(|event| super::pending_pause(event))
            .cloned()
            .collect()
    }

    /// The events of these kinds, in fold order.
    pub fn of_kinds(&self, kinds: &[&str]) -> Vec<Value> {
        self.events
            .iter()
            .filter(|event| super::kind_in(event, kinds))
            .cloned()
            .collect()
    }

    /// What [`super::Log::snapshot_glance`] answers: every line of a kept
    /// kind and the last message a preview reads, in fold order.
    pub fn glance(&self) -> Vec<Value> {
        let preview = self.events.iter().rposition(super::previewed);
        self.events
            .iter()
            .enumerate()
            .filter(|(index, event)| Some(*index) == preview || super::kept(event))
            .map(|(_, event)| event.clone())
            .collect()
    }

    /// The fold from where `start` puts it on, `start` being handed the
    /// fold's length and the place of its last message.
    pub fn tail(&self, start: &dyn Fn(usize, Option<usize>) -> usize) -> Vec<Value> {
        let len = self.events.len();
        self.events[start(len, self.message).min(len)..].to_vec()
    }

    pub fn chapter_activity(&self) -> (Option<Value>, Option<i64>) {
        let Some(index) = self.chapter else {
            return (None, None);
        };
        let chapter = &self.events[index];
        if chapter.get("endedAt").is_some() {
            return (None, None);
        }
        let activity = self
            .message
            .filter(|message| *message > index)
            .and_then(|message| self.events[message].get("ts").and_then(Value::as_i64));
        (Some(chapter.clone()), activity)
    }

    fn append(&mut self, event: Value) {
        let Some(id) = event.get("id").and_then(Value::as_str) else {
            return;
        };
        let index = if let Some(&index) = self.positions.get(id) {
            self.bytes -= weight(&self.events[index]);
            index
        } else {
            let index = self.events.len();
            // Include the id index and spare collection capacity in the budget.
            self.bytes += id.len() + 128;
            self.positions.insert(id.to_owned(), index);
            self.events.push(Value::Null);
            index
        };
        self.bytes += weight(&event);
        self.events[index] = event;
        if self.events[index]["kind"] == "chapter" {
            self.chapter = Some(self.chapter.map_or(index, |old| old.max(index)));
        } else if self.chapter == Some(index) {
            self.chapter = self.events.iter().rposition(|e| e["kind"] == "chapter");
        }
        if crate::chapters::is_message(&self.events[index]) {
            self.message = Some(self.message.map_or(index, |old| old.max(index)));
        } else if self.message == Some(index) {
            self.message = self.events.iter().rposition(crate::chapters::is_message);
        }
    }
}

/// Where a line starts on disk: its segment's epoch and its byte offset.
pub(super) type At = (u64, u64);

/// A tape's chapter facts and fold positions, without its events. Kept up
/// line by line as [`Fold`] is, so it answers what a fold would:
/// [`Fold::chapter_activity`], [`Fold::chapters`], [`Fold::live_cards`],
/// [`Fold::pending_pauses`], and, with one read of the file from the marker's first line on,
/// [`Fold::since_chapter`].
pub(super) struct Activity {
    /// Each id's place in the fold, by a 64-bit hash of the id: an id is
    /// tens of bytes, and a tape holds tens of thousands of them.
    positions: HashMap<u64, u32>,
    /// Every chapter marker, by place, as last written.
    markers: Vec<Marker>,
    /// The last message by place, and its timestamp as last written.
    message: Option<(u32, Option<i64>)>,
    /// The last message a preview reads (not `silent`), by place, as last
    /// written.
    preview: Option<(u32, Value)>,
    /// The lines of a kept kind ([`super::KEPT_KINDS`]), by place, as last
    /// written: the cards, the threads' links, the cookie offers.
    kept: BTreeMap<u32, Value>,
    /// Where place `n * STRIDE` first appears on disk, for every `n`.
    starts: Vec<At>,
    used: u64,
}

pub(super) struct Marker {
    index: u32,
    value: Value,
    /// Where the marker's id first appeared, which is where its chapter's
    /// slice starts on disk. `None` for an id first written as something
    /// else, which a tail read then cannot start from.
    at: Option<At>,
}

fn key(id: &str) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

impl Activity {
    pub fn new() -> Self {
        Self {
            positions: HashMap::new(),
            markers: Vec::new(),
            message: None,
            preview: None,
            kept: BTreeMap::new(),
            starts: Vec::new(),
            used: 0,
        }
    }

    /// One line, as [`Fold`]'s own append takes it. False when this can no
    /// longer answer as the fold would (the last message, or the one a
    /// preview reads, was rewritten as something else, so the one before it
    /// is the last now, and that is not kept): a line appended live drops
    /// the activity and the next read builds it again; a build from the
    /// whole file goes on and [`Self::settle`] puts the two right. Every other
    /// fact, the kept lines among them, has taken the line either way.
    pub fn append(&mut self, event: &Value, at: At) -> bool {
        let Some(id) = event.get("id").and_then(Value::as_str) else {
            return true;
        };
        let next = u32::try_from(self.positions.len()).unwrap_or(u32::MAX);
        let index = *self.positions.entry(key(id)).or_insert(next);
        let new = index == next;
        if new && index.is_multiple_of(STRIDE) {
            self.starts.push(at);
        }
        let marker = self
            .markers
            .binary_search_by_key(&index, |marker| marker.index);
        if event["kind"] == "chapter" {
            match marker {
                Ok(found) => self.markers[found].value = event.clone(),
                Err(place) => self.markers.insert(
                    place,
                    Marker {
                        index,
                        value: event.clone(),
                        at: new.then_some(at),
                    },
                ),
            }
        } else if let Ok(found) = marker {
            self.markers.remove(found);
        }
        // Every line is taken in whole before anything says it could not
        // be: a build from the file goes on past a `false` and only the last
        // message and the preview are repaired by [`Self::settle`], so the
        // kept lines (the cards a person answers) must never be skipped.
        if super::kept(event) {
            self.kept.insert(index, event.clone());
        } else {
            self.kept.remove(&index);
        }
        let mut exact = true;
        if crate::chapters::is_message(event) {
            let ts = event.get("ts").and_then(Value::as_i64);
            if self.message.is_none_or(|(last, _)| index >= last) {
                self.message = Some((index, ts));
            }
        } else if self.message.is_some_and(|(last, _)| last == index) {
            exact = false;
        }
        if super::previewed(event) {
            if self.preview.as_ref().is_none_or(|(last, _)| index >= *last) {
                self.preview = Some((index, event.clone()));
            }
        } else if self
            .preview
            .as_ref()
            .is_some_and(|(last, _)| *last == index)
        {
            // The one before it is the preview now, and that is not kept.
            exact = false;
        }
        exact
    }

    /// After a build from the whole file, the last message is the fold's,
    /// whatever was rewritten on the way there.
    pub fn settle(&mut self, fold: &Fold) {
        let place = |index: usize| u32::try_from(index).unwrap_or(u32::MAX);
        self.message = fold.message.map(|index| {
            (
                place(index),
                fold.events[index].get("ts").and_then(Value::as_i64),
            )
        });
        self.preview = fold
            .events
            .iter()
            .rposition(super::previewed)
            .map(|index| (place(index), fold.events[index].clone()));
    }

    pub fn chapter_activity(&self) -> (Option<Value>, Option<i64>) {
        let Some(chapter) = self.markers.last() else {
            return (None, None);
        };
        if chapter.value.get("endedAt").is_some() {
            return (None, None);
        }
        let activity = self
            .message
            .filter(|(message, _)| *message > chapter.index)
            .and_then(|(_, ts)| ts);
        (Some(chapter.value.clone()), activity)
    }

    pub fn chapters(&self) -> Vec<Value> {
        self.markers
            .iter()
            .map(|marker| marker.value.clone())
            .collect()
    }

    pub fn live_cards(&self) -> Vec<Value> {
        self.of(super::orphanable)
    }

    pub fn pending_pauses(&self) -> Vec<Value> {
        self.of(super::pending_pause)
    }

    /// The kept lines `pick` takes, in fold order.
    fn of(&self, pick: impl Fn(&Value) -> bool) -> Vec<Value> {
        self.kept
            .values()
            .filter(|event| pick(event))
            .cloned()
            .collect()
    }

    /// The events of these kinds, in fold order, when every one of them is
    /// kept; `None` when one is not.
    pub fn of_kinds(&self, kinds: &[&str]) -> Option<Vec<Value>> {
        kinds
            .iter()
            .all(|kind| super::KEPT_KINDS.contains(kind))
            .then(|| self.of(|event| super::kind_in(event, kinds)))
    }

    /// [`Fold::glance`], from what is kept.
    pub fn glance(&self) -> Vec<Value> {
        let mut lines: BTreeMap<u32, &Value> = self
            .kept
            .iter()
            .map(|(index, event)| (*index, event))
            .collect();
        if let Some((index, event)) = &self.preview {
            lines.insert(*index, event);
        }
        lines.into_values().cloned().collect()
    }

    /// The place of the last message, as [`Fold::tail`] hands it on.
    pub fn last_message(&self) -> Option<usize> {
        self.message.map(|(index, _)| index as usize)
    }

    /// Where a read of the fold from place `start` on begins: the nearest
    /// place at or before it whose first line's position is known, and that
    /// position. Every id at a later place first appears after it.
    pub fn start_of(&self, start: u32) -> Option<(u32, At)> {
        let stride = start / STRIDE;
        Some((stride * STRIDE, *self.starts.get(stride as usize)?))
    }

    /// Where the chapter `id` starts in the fold and on disk. `Some(None)`
    /// is a marker whose first line is not known.
    pub fn marker(&self, id: &str) -> Option<(u32, Option<At>)> {
        let index = *self.positions.get(&key(id))?;
        let found = self
            .markers
            .binary_search_by_key(&index, |marker| marker.index)
            .ok()?;
        Some((index, self.markers[found].at))
    }

    /// The fold's place of an id, if the tape has it.
    pub fn position(&self, id: &str) -> Option<u32> {
        self.positions.get(&key(id)).copied()
    }

    /// How many ids the fold holds.
    pub fn len(&self) -> u32 {
        u32::try_from(self.positions.len()).unwrap_or(u32::MAX)
    }
}

/// The link at the head of a thread's own stream, as [`Link::find`] finds it
/// in the fold: the first line in fold order that reads as the thread's link.
/// Kept up line by line, and let go (to be read again) when a line could
/// change which one that is in a way it cannot tell.
pub(super) struct Head {
    thread: ThreadId,
    /// The link's id and line as last written, or none on a stream that has
    /// no link of its thread.
    line: Option<(String, Value)>,
    used: u64,
}

impl Head {
    /// One line appended to the thread's stream. False when this can no
    /// longer say which line is the head: a second link of the thread under
    /// another id, whose place against the head's it does not know, or the
    /// head rewritten as something that is not its link.
    fn append(&mut self, event: &Value) -> bool {
        let Some(id) = event.get("id").and_then(Value::as_str) else {
            return true;
        };
        let links = Link::read(event).is_some_and(|link| link.thread == self.thread);
        match &mut self.line {
            Some((held, line)) if held == id => {
                *line = event.clone();
                links
            }
            Some(_) => !links,
            None => {
                if links {
                    self.line = Some((id.to_string(), event.clone()));
                }
                true
            }
        }
    }
}

// A conservative heap estimate, rather than serialized bytes: small JSON
// fields and the fold's id index can cost more than their text on disk.
fn weight(value: &Value) -> usize {
    2 * size_of::<Value>()
        + match value {
            Value::String(text) => text.capacity(),
            Value::Array(values) => values.iter().map(weight).sum(),
            Value::Object(fields) => fields
                .iter()
                .map(|(key, value)| key.capacity() + 128 + weight(value))
                .sum(),
            _ => 0,
        }
}

impl Cache {
    pub fn with_budget(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            activities: HashMap::new(),
            heads: HashMap::new(),
            head_budget: MAX_HEADS,
            clock: 0,
            budget,
        }
    }

    pub fn get(&mut self, stream: &StreamId) -> Option<&Fold> {
        self.clock += 1;
        let entry = self.entries.get_mut(stream)?;
        entry.used = self.clock;
        Some(entry)
    }

    pub fn insert(&mut self, stream: &StreamId, mut fold: Fold) {
        if *stream != StreamId::Room && fold.bytes > self.budget {
            self.entries.remove(stream);
            return;
        }
        self.clock += 1;
        fold.used = self.clock;
        self.entries.insert(stream.clone(), fold);
        self.trim();
    }

    pub fn activity(&mut self, stream: &StreamId) -> Option<&Activity> {
        self.clock += 1;
        let entry = self.activities.get_mut(stream)?;
        entry.used = self.clock;
        Some(entry)
    }

    pub fn insert_activity(&mut self, stream: &StreamId, mut activity: Activity) {
        self.clock += 1;
        activity.used = self.clock;
        self.activities.insert(stream.clone(), activity);
        while self.activities.len() > MAX_STREAMS {
            let oldest = self
                .activities
                .iter()
                .min_by_key(|(_, activity)| activity.used)
                .map(|(id, _)| id.clone());
            match oldest {
                Some(oldest) => self.activities.remove(&oldest),
                None => break,
            };
        }
    }

    pub fn append(&mut self, stream: &StreamId, event: &Value, at: At) {
        if let Some(fold) = self.entries.get_mut(stream) {
            fold.append(event.clone());
            if *stream != StreamId::Room && fold.bytes > self.budget {
                self.entries.remove(stream);
            }
        }
        if let Some(activity) = self.activities.get_mut(stream)
            && !activity.append(event, at)
        {
            self.activities.remove(stream);
        }
        if let Some(head) = self.heads.get_mut(stream)
            && !head.append(event)
        {
            self.heads.remove(stream);
        }
        self.trim();
    }

    /// The link at the head of a thread's stream, when it is known: `Some(None)`
    /// for a stream known to hold none.
    pub fn head(&mut self, stream: &StreamId) -> Option<Option<Link>> {
        self.clock += 1;
        let head = self.heads.get_mut(stream)?;
        head.used = self.clock;
        Some(head.line.as_ref().and_then(|(_, line)| Link::read(line)))
    }

    /// Keeps the link a whole read of the thread's stream found.
    pub fn insert_head(&mut self, stream: &StreamId, thread: ThreadId, line: Option<Value>) {
        let line = line.and_then(|line| {
            let id = line.get("id")?.as_str()?.to_string();
            Some((id, line))
        });
        while self.heads.len() >= self.head_budget.max(1) {
            let oldest = self
                .heads
                .iter()
                .min_by_key(|(_, head)| head.used)
                .map(|(id, _)| id.clone());
            match oldest {
                Some(oldest) => self.heads.remove(&oldest),
                None => break,
            };
        }
        self.clock += 1;
        let used = self.clock;
        self.heads
            .insert(stream.clone(), Head { thread, line, used });
    }

    /// A smaller [`MAX_HEADS`], for a test.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_head_budget(&mut self, heads: usize) {
        self.head_budget = heads;
    }

    pub fn remove(&mut self, stream: &StreamId) {
        self.entries.remove(stream);
        self.activities.remove(stream);
        self.heads.remove(stream);
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.activities.clear();
        self.heads.clear();
    }

    fn trim(&mut self) {
        loop {
            let tapes: Vec<_> = self
                .entries
                .iter()
                .filter(|(id, _)| **id != StreamId::Room)
                .collect();
            if tapes.len() <= MAX_STREAMS
                && tapes.iter().map(|(_, fold)| fold.bytes).sum::<usize>() <= self.budget
            {
                break;
            }
            let oldest = tapes
                .iter()
                .min_by_key(|(_, fold)| fold.used)
                .map(|(id, _)| (*id).clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
