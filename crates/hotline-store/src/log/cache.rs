//! Derived state under the log's writer lock. Disk remains the restart record.
//!
//! Two kinds of it. A [`Fold`] is a whole stream folded, kept while the
//! streams held stay inside [`MAX_BYTES`] of heap. A tape's [`Activity`] is
//! what a message asks of its tape (the chapter markers, the last thing said,
//! the cards still live, the exchange pauses still pending) and where each id sits in the fold, which is a few
//! bytes an event rather than the event: it is kept whether or not the
//! tape's fold fits, so a teammate whose tape has outgrown the fold cache is
//! not parsed whole on every line said to it.
use super::StreamId;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::mem::size_of;

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_STREAMS: usize = 64;

pub(super) struct Cache {
    entries: HashMap<StreamId, Fold>,
    activities: HashMap<StreamId, Activity>,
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
    /// The cards still live, by place, as last written.
    cards: BTreeMap<u32, Value>,
    /// The exchange pause cards still pending, by place, as last written.
    pauses: BTreeMap<u32, Value>,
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
            cards: BTreeMap::new(),
            pauses: BTreeMap::new(),
            used: 0,
        }
    }

    /// One line, as [`Fold`]'s own append takes it. False when this can no
    /// longer answer as the fold would (the last message was rewritten as
    /// something else, so the one before it is the last now, and that is not
    /// kept): the caller drops it and the next read builds it again.
    pub fn append(&mut self, event: &Value, at: At) -> bool {
        let Some(id) = event.get("id").and_then(Value::as_str) else {
            return true;
        };
        let next = u32::try_from(self.positions.len()).unwrap_or(u32::MAX);
        let index = *self.positions.entry(key(id)).or_insert(next);
        let new = index == next;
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
        if crate::chapters::is_message(event) {
            let ts = event.get("ts").and_then(Value::as_i64);
            if self.message.is_none_or(|(last, _)| index >= last) {
                self.message = Some((index, ts));
            }
        } else if self.message.is_some_and(|(last, _)| last == index) {
            return false;
        }
        if super::orphanable(event) {
            self.cards.insert(index, event.clone());
        } else {
            self.cards.remove(&index);
        }
        if super::pending_pause(event) {
            self.pauses.insert(index, event.clone());
        } else {
            self.pauses.remove(&index);
        }
        true
    }

    /// After a build from the whole file, the last message is the fold's,
    /// whatever was rewritten on the way there.
    pub fn settle(&mut self, fold: &Fold) {
        self.message = fold.message.map(|index| {
            (
                u32::try_from(index).unwrap_or(u32::MAX),
                fold.events[index].get("ts").and_then(Value::as_i64),
            )
        });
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
        self.cards.values().cloned().collect()
    }

    pub fn pending_pauses(&self) -> Vec<Value> {
        self.pauses.values().cloned().collect()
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
        self.trim();
    }

    pub fn remove(&mut self, stream: &StreamId) {
        self.entries.remove(stream);
        self.activities.remove(stream);
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.activities.clear();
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
