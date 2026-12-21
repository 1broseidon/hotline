//! The log: everything the room remembers, as events on a stream.
//!
//! A stream is an append-only JSONL file — one event per line — folded by
//! `id` when it is read. Some events are written more than once: a tool call
//! moves from pending to completed, a permission card is answered, a teammate
//! is renamed. A later line with the same `id` supersedes the earlier one and
//! keeps its place, so the fold is the whole state of a stream, and a
//! compaction is that fold written back over the file.
//!
//! Eight streams, one rule for all of them:
//!
//! - [`StreamId::Room`] is the room itself — the roster, the settings, the
//!   schedules — in `room.jsonl`. One file, no epochs.
//! - [`StreamId::Tape`] is one teammate's conversation, in
//!   `transcripts/<id>/<epoch>.jsonl`, with the legacy flat file standing in
//!   for epoch 1. Byte-for-byte what the previous edition writes, so importing
//!   its data directory copies tapes unchanged.
//! - [`StreamId::Pair`] is one pair of teammates' conversation, in
//!   `threads/<key>.jsonl` beside a sidecar naming the two sides.
//! - [`StreamId::Run`] is one subagent's run, in `runs/<id>.jsonl`: the task
//!   it was handed and everything it did with it. Nobody replicates it.
//! - [`StreamId::Side`] is one side thread, in `sides/<id>.jsonl`: a second
//!   conversation with a teammate, led by the person, kept apart from its
//!   tape. Its first line is the thread's own marker, rewritten as it goes.
//! - [`StreamId::Call`] is one voice call with a teammate, in
//!   `calls/<id>.jsonl`: what the person and the voice said, and the call's own
//!   marker. It is kept after the call ends.
//! - [`StreamId::Job`] is one job's thread, in `jobs/<id>.jsonl`: each firing
//!   of a scheduled job is a turn on it, and the person can talk in it. Its
//!   first line is the thread's own marker.
//! - [`StreamId::Asides`] is what other threads have left one teammate, in
//!   `asides/<id>.jsonl`: one line per aside, rewritten once a turn has
//!   heard it. Not a conversation, and no thread's stream.
//! - [`StreamId::Inbox`] is the items sent to one teammate, in
//!   `inbox/<id>.jsonl`: one line per item, rewritten each time its state
//!   changes. Not a conversation either.
//! - [`StreamId::Loops`] is one teammate's living open loops, in
//!   `loops/<id>.jsonl`: one line per loop, rewritten each time its state or
//!   summary changes. Not a conversation either.
//!
//! [`Log`] is the only door to all of them, and the only writer. A reader that
//! wants history calls [`Log::load`]; a reader that wants to keep up calls
//! [`Log::subscribe`] and is handed every event appended after it asked.
//! There is no cursor and no "from" on the subscription: history and the live
//! feed are two questions, and putting the two answers in order belongs to
//! the wire, which is the part that knows what its client has already seen.

pub mod thread;

mod cache;
mod tape;

pub use tape::{open_epoch, segments_of};

use hotline_contract::{ThreadId, ThreadKind};
use hotline_support::paths::{room_path, transcripts_dir};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::fs::OpenOptions;
use std::io::{self, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::broadcast;

/// How far behind a subscriber may fall before it starts missing events.
///
/// A subscriber is one socket's pump, which does nothing but forward, so the
/// depth only has to cover a burst — a streaming turn writing faster than a
/// socket drains. One that falls further behind than this is told it lagged
/// and reloads the fold; that is cheaper for everybody than a queue the log
/// grows without bound.
const SUBSCRIPTION_DEPTH: usize = 1024;

/// Which stream. The room's belongs to the room, a tape's to one teammate,
/// a pair's to two teammates — the key from [`hotline_support::paths::thread_key`] — and a
/// run's to one subagent run, by its id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum StreamId {
    Room,
    Tape(String),
    Pair(String),
    Run(String),
    Side(String),
    Call(String),
    Job(String),
    Asides(String),
    Inbox(String),
    Loops(String),
}

impl StreamId {
    /// The stream a thread's events are on.
    pub fn of_thread(thread: &ThreadId) -> Option<Self> {
        let key = thread.key.clone();
        match thread.kind {
            ThreadKind::Dm => Some(Self::Tape(key)),
            ThreadKind::Side => Some(Self::Side(key)),
            ThreadKind::Pair => Some(Self::Pair(key)),
            ThreadKind::Run => Some(Self::Run(key)),
            ThreadKind::Call => Some(Self::Call(key)),
            ThreadKind::Job => Some(Self::Job(key)),
        }
    }
}

/// One write, as replication sees it: which bytes landed where. The bytes are
/// the serialized line, newline included.
///
/// `append` hands this back rather than ringing a seam: the log must not know
/// about wires, and a return value is the version with one fewer moving part.
/// The caller with a mesh to feed pushes it; the caller with none drops it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appended {
    /// The segment the line landed in. Only a tape has more than one, so for
    /// the room and for a thread this is always 1.
    pub epoch: u64,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

/// The log over one data directory.
///
/// Cloning is cheap and shares the subscribers, so a clone is the same log:
/// the session that appends and the wire that listens hold their own copies
/// and still meet on every event.
#[derive(Clone)]
pub struct Log {
    root: PathBuf,
    #[cfg(feature = "test-support")]
    loads: Arc<Mutex<HashMap<StreamId, usize>>>,
    #[cfg(any(test, feature = "test-support"))]
    parses: Arc<Mutex<HashMap<StreamId, usize>>>,
    subscribers: Arc<Mutex<HashMap<StreamId, broadcast::Sender<Value>>>>,
    /// The one writer. Held for the whole of an append and the whole of a
    /// compaction, because both are read-then-write: an append measures the
    /// file to say where its bytes landed and may relocate a legacy flat file
    /// on the way, and a compaction rewrites the file it just read. A tape has
    /// several writers above it — the line a person typed, the turn it
    /// started, the idle sweep, a colleague's delivery — and this is where
    /// they become one.
    writer: Arc<Mutex<cache::Cache>>,
    moving: Arc<AtomicBool>,
    importing: Arc<AtomicBool>,
    /// Once retired, an identity cannot be revived by a stale writer on
    /// this desk. None means a recovery fence failed to load.
    retired: Arc<Mutex<Option<HashSet<String>>>>,
}

/// A Home move holds the room idle and seals the log against concurrent
/// edits from paired windows until the snapshot or cutover is complete.
/// Reading remains available. Only this guard may append during the move.
pub struct MoveWriter<'a>(&'a Log);

impl MoveWriter<'_> {
    pub fn append(&self, stream: &StreamId, event: &Value) -> io::Result<()> {
        self.0.append_inner(stream, event, true).map(|_| ())
    }
}

impl Drop for MoveWriter<'_> {
    fn drop(&mut self) {
        self.0.moving.store(false, Ordering::Release);
    }
}

impl Log {
    /// Called before startup and under the move guard at retirement.
    pub fn fence_retired(&self, ids: Option<&[String]>) {
        let mut retired = self.retired.lock().unwrap_or_else(PoisonError::into_inner);
        match (retired.as_mut(), ids) {
            (Some(all), Some(more)) => all.extend(more.iter().cloned()),
            _ => *retired = None,
        }
    }

    /// A broken retirement record disables work as well as appends.
    pub fn move_blocked(&self) -> bool {
        self.retired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
    }

    /// A restore must never expose a retired identity or an incomplete import.
    pub fn can_restore_teammate(&self, id: &str) -> bool {
        !self.importing.load(Ordering::Acquire)
            && self
                .retired
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .is_some_and(|ids| !ids.contains(id))
    }

    fn is_retired(&self, stream: &StreamId, event: &Value) -> bool {
        let fence = self.retired.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(ids) = fence.as_ref() else {
            return true;
        };
        if ids.is_empty() {
            return false;
        }
        match stream {
            StreamId::Room => {
                event["id"].as_str().is_some_and(|id| ids.contains(id))
                    || (event["kind"] == "schedule"
                        && event["personaId"]
                            .as_str()
                            .is_some_and(|id| ids.contains(id)))
            }
            StreamId::Tape(id)
            | StreamId::Run(id)
            | StreamId::Side(id)
            | StreamId::Call(id)
            | StreamId::Job(id)
            | StreamId::Loops(id)
            | StreamId::Inbox(id)
            | StreamId::Asides(id) => ids.contains(id),
            StreamId::Pair(key) => hotline_support::paths::thread_participants(key)
                .is_some_and(|(a, b)| ids.contains(a) || ids.contains(b)),
        }
    }

    /// Persisted import intent can outlive a MoveWriter. Keep partial
    /// streams read-only until recovery has verified the complete copy.
    pub fn hold_import(&self, on: bool) {
        self.importing.store(on, Ordering::Release);
    }

    pub fn begin_move(&self) -> io::Result<MoveWriter<'_>> {
        let _writer = self.lock_cache();
        if self.moving.swap(true, Ordering::AcqRel) {
            return Err(io::Error::other("A teammate move is in progress."));
        }
        Ok(MoveWriter(self))
    }

    /// Opening touches nothing: a stream's file is made when something is
    /// appended to it, and an empty data directory is a room with no history
    /// rather than an error.
    pub fn open(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            #[cfg(feature = "test-support")]
            loads: Arc::default(),
            #[cfg(any(test, feature = "test-support"))]
            parses: Arc::default(),
            subscribers: Arc::new(Mutex::new(HashMap::new())),
            writer: Arc::new(Mutex::new(cache::Cache::default())),
            moving: Arc::default(),
            importing: Arc::default(),
            retired: Arc::new(Mutex::new(Some(HashSet::new()))),
        }
    }

    /// The same log with a fold budget of `bytes` instead of 64 MiB, so a
    /// test can have a tape outgrow the fold cache without writing tens of
    /// megabytes. Before the log is cloned: a clone keeps the cache it had.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn with_fold_budget(mut self, bytes: usize) -> Self {
        self.writer = Arc::new(Mutex::new(cache::Cache::with_budget(bytes)));
        self
    }

    /// The same log keeping at most `heads` threads' links
    /// ([`cache::Head`]), so a test can go past the limit.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn with_head_budget(self, heads: usize) -> Self {
        self.lock_cache().set_head_budget(heads);
        self
    }

    /// Drain how many times each stream was read and parsed whole.
    #[cfg(any(test, feature = "test-support"))]
    pub fn take_parse_counts(&self) -> HashMap<StreamId, usize> {
        std::mem::take(
            &mut *self
                .parses
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    fn lock_cache(&self) -> MutexGuard<'_, cache::Cache> {
        self.writer.lock().unwrap_or_else(|poisoned| {
            let mut cache = poisoned.into_inner();
            // A panic may have interrupted an incremental fold. Rebuild from
            // the durable bytes before trusting any derived state again.
            cache.clear();
            self.writer.clear_poison();
            cache
        })
    }

    /// The data directory this log is the log of. What lives beside the
    /// streams — the search index, a teammate's workspace — is named from
    /// here.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The whole stream, folded. A stream nobody has written to is empty.
    pub fn load(&self, stream: &StreamId) -> Vec<Value> {
        #[cfg(feature = "test-support")]
        {
            *self
                .loads
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(stream.clone())
                .or_default() += 1;
        }
        self.with_fold(stream, false, |fold| fold.events.clone())
            .expect("a tolerant load skips unreadable files")
    }

    /// Whether an event with this id is on the stream, without copying it.
    pub fn contains(&self, stream: &StreamId, id: &str) -> bool {
        self.with_fold(stream, false, |fold| fold.contains(id))
            .expect("a tolerant load skips unreadable files")
    }

    /// Read just a thread's own link from the shared fold, without cloning its history.
    ///
    /// Once a stream has been read whole, its link is kept as a thread's
    /// [`cache::Head`], so a listing of a teammate's threads (every run it
    /// started, every side thread) reads none of their streams again while
    /// they stay as they are, whether or not their folds fit the cache.
    pub fn thread_link(&self, thread: &hotline_contract::ThreadId) -> Option<crate::link::Link> {
        let stream = StreamId::of_thread(thread)?;
        let mut cache = self.lock_cache();
        if let Some(head) = cache.head(&stream) {
            return head;
        }
        let (line, cacheable) = self
            .fold_in(&mut cache, &stream, false, |fold| {
                fold.events
                    .iter()
                    .find(|event| {
                        crate::link::Link::read(event).is_some_and(|link| link.thread == *thread)
                    })
                    .cloned()
            })
            .expect("a tolerant load skips unreadable files");
        let link = line.as_ref().and_then(crate::link::Link::read);
        if cacheable {
            cache.insert_head(&stream, thread.clone(), line);
        }
        link
    }

    /// A read of the whole stream, folded, without copying it: `read` is
    /// handed the events in place. It runs under the log's lock, so it must
    /// be quick and must not use the log. The room's fold is always cached,
    /// so a question about the roster or a setting costs a pass over it and
    /// not a copy of every line the room holds.
    pub fn read<T>(&self, stream: &StreamId, read: impl FnOnce(&[Value]) -> T) -> T {
        self.with_fold(stream, false, |fold| read(&fold.events))
            .expect("a tolerant load skips unreadable files")
    }

    /// A page of the stream's lines before the line `before`, oldest first:
    /// the `limit` lines above it, or back to `context` lines above `through`
    /// when that line is further up; and whether any are left above the
    /// page. `None` when the stream has no line `before`.
    ///
    /// A tape over the fold budget is read from where the page starts to its
    /// end (a later line may rewrite one in the page), placed by its
    /// activity: a page near the end costs a page, one near the top close to
    /// the whole tape.
    pub fn page(
        &self,
        stream: &StreamId,
        before: &str,
        limit: usize,
        through: Option<&str>,
        context: usize,
    ) -> Option<(Vec<Value>, bool)> {
        let mut cache = self.lock_cache();
        let whole = |fold: &cache::Fold| {
            let end = fold.place(before)?;
            let reach = through
                .and_then(|through| fold.place(through))
                .filter(|at| *at < end)
                .map(|at| at.saturating_sub(context));
            let start = reach.unwrap_or_else(|| end.saturating_sub(limit));
            Some((fold.events[start..end].to_vec(), start > 0))
        };
        if let Some(fold) = cache.get(stream) {
            return whole(fold);
        }
        if let Some(activity) = cache.activity(stream) {
            let end = activity.position(before)?;
            let through_at = through
                .and_then(|through| Some((through, activity.position(through)?)))
                .filter(|(_, at)| *at < end);
            let start = through_at.map_or_else(
                || end.saturating_sub(u32::try_from(limit).unwrap_or(u32::MAX)),
                |(_, at)| at.saturating_sub(u32::try_from(context).unwrap_or(u32::MAX)),
            );
            let files = self.readable_segments(stream);
            let read = activity.start_of(start).and_then(|(base, at)| {
                let events = Self::read_from(activity, &files, base, at)?;
                let line = |place: u32| events.get((place - base) as usize);
                // The places are by a hash of the id: the lines found there
                // must be the ones asked for.
                let found = line(end).is_some_and(|line| line["id"] == before)
                    && through_at.is_none_or(|(through, at)| {
                        line(at).is_some_and(|line| line["id"] == through)
                    });
                found.then(|| {
                    (
                        events[(start - base) as usize..(end - base) as usize].to_vec(),
                        start > 0,
                    )
                })
            });
            if read.is_some() {
                return read;
            }
            // Rebuilt from the whole stream below.
            cache.remove(stream);
        }
        self.with_fold_in(&mut cache, stream, false, whole)
            .expect("a tolerant load skips unreadable files")
    }

    /// What the latest line of `id` on the stream is, for a reader that
    /// hands out a file on its word: a message (with its `attachments`, or
    /// null when it has none), some other line, or nothing.
    ///
    /// As [`Self::try_load`], an unreadable file is an error and never a
    /// cached answer. The cache answers only while the stream's files are
    /// what the log last read or wrote (each one's length and time) and each
    /// still opens; anything else is a whole read from disk. So a tape the
    /// log keeps up costs a look at its files, not a parse, and one changed
    /// behind the log's back is read again before it is answered for.
    pub fn attached(&self, stream: &StreamId, id: &str) -> io::Result<Attached> {
        let mut cache = self.lock_cache();
        let segments = self.readable_segments(stream);
        let unchanged = cache.stamps(stream).is_some_and(|stamps| {
            stamps_of(&segments).as_deref() == Some(stamps)
                && segments
                    .iter()
                    .all(|(_, file)| fs::File::open(file).is_ok())
        });
        if unchanged {
            if let Some(fold) = cache.get(stream) {
                return Ok(Attached::of(fold.find(id)));
            }
            if let Some(activity) = cache.activity(stream) {
                return Ok(activity.attached(id));
            }
        }
        self.fold_in(&mut cache, stream, true, |fold| Attached::of(fold.find(id)))
            .map(|(answer, _)| answer)
    }

    /// The events of these kinds on the stream, as last written, in fold
    /// order. A tape over the fold budget answers from its activity when
    /// every kind asked for is one of [`KEPT_KINDS`].
    pub fn of_kinds(&self, stream: &StreamId, kinds: &[&str]) -> Vec<Value> {
        let mut cache = self.lock_cache();
        if let Some(fold) = cache.get(stream) {
            return fold.of_kinds(kinds);
        }
        if let Some(answer) = cache
            .activity(stream)
            .and_then(|activity| activity.of_kinds(kinds))
        {
            return answer;
        }
        self.with_fold_in(&mut cache, stream, false, |fold| fold.of_kinds(kinds))
            .expect("a tolerant load skips unreadable files")
    }

    /// Drain whole-history copy counts for an isolated handler measurement.
    #[cfg(feature = "test-support")]
    pub fn take_load_counts(&self) -> HashMap<StreamId, usize> {
        std::mem::take(
            &mut *self
                .loads
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Like `load`, but an unreadable file is an error, never a cached partial fold.
    pub fn try_load(&self, stream: &StreamId) -> io::Result<Vec<Value>> {
        self.with_fold(stream, true, |fold| fold.events.clone())
    }

    /// The open marker and last message timestamp within it, without copying
    /// the tape. Revisions retain their original position, including activity.
    ///
    /// A tape too long for the fold cache still answers this without a parse,
    /// from its [`cache::Activity`], once it has been read once since the
    /// desk opened or the file was last rewritten.
    pub fn chapter_activity(&self, stream: &StreamId) -> (Option<Value>, Option<i64>) {
        self.with_activity(stream, cache::Fold::chapter_activity, |activity, _| {
            Some(activity.chapter_activity())
        })
    }

    /// Every chapter marker on the stream as last written, oldest first,
    /// without the events between them.
    pub fn chapters(&self, stream: &StreamId) -> Vec<Value> {
        self.with_activity(stream, cache::Fold::chapters, |activity, _| {
            Some(activity.chapters())
        })
    }

    /// The cards a stop would expire ([`expire_orphaned_permissions`]), in
    /// the order the stream folds them, without the rest of it.
    pub fn live_cards(&self, stream: &StreamId) -> Vec<Value> {
        self.with_activity(stream, cache::Fold::live_cards, |activity, _| {
            Some(activity.live_cards())
        })
    }

    /// The exchange pause cards still pending on the stream, as last written,
    /// in fold order, without the rest of it. A person's every line settles
    /// these, so a tape over the fold budget answers from its activity rather
    /// than being parsed whole for a card it almost never has.
    pub fn pending_pauses(&self, stream: &StreamId) -> Vec<Value> {
        self.with_activity(stream, cache::Fold::pending_pauses, |activity, _| {
            Some(activity.pending_pauses())
        })
    }

    /// The stream folded from the chapter marker `id` on, the marker first:
    /// that chapter, the ones after it, and everything said in them. `None`
    /// when no chapter has that id.
    ///
    /// A tape too long for the fold cache is read from the marker's first
    /// line on, not from the start, and placed by the positions its
    /// [`cache::Activity`] keeps: a line further down that rewrites
    /// something from before the marker is left where the fold leaves it.
    pub fn since_chapter(&self, stream: &StreamId, id: &str) -> Option<Vec<Value>> {
        self.with_activity(
            stream,
            |fold| fold.since_chapter(id),
            |activity, files| match activity.marker(id) {
                None => Some(None),
                Some((index, Some(at))) => Self::read_from(activity, files, index, at).map(Some),
                Some((_, None)) => None,
            },
        )
    }

    /// The fold from place `start` on, read from where it starts on disk.
    /// `None` when the files do not hold what the positions say they do,
    /// which is a file changed behind the log's back.
    fn read_from(
        activity: &cache::Activity,
        files: &[(u64, PathBuf)],
        start: u32,
        (epoch, offset): cache::At,
    ) -> Option<Vec<Value>> {
        let mut placed: Vec<Option<Value>> =
            vec![None; (activity.len().checked_sub(start)?) as usize];
        for (segment, file) in files.iter().filter(|(segment, _)| *segment >= epoch) {
            let text = if *segment == epoch {
                let mut opened = fs::File::open(file).ok()?;
                opened.seek(io::SeekFrom::Start(offset)).ok()?;
                io::read_to_string(opened).ok()?
            } else {
                fs::read_to_string(file).ok()?
            };
            for (_, event) in parse_at(&text) {
                let Some(id) = event.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let index = activity.position(id)?;
                if let Some(slot) = index.checked_sub(start) {
                    *placed.get_mut(slot as usize)? = Some(event);
                }
            }
        }
        placed.into_iter().collect()
    }

    /// A read answered by the stream's fold when it is cached, by its
    /// activity when that is, and by reading the stream whole (which caches
    /// both) when neither is or the activity cannot answer. The activity is
    /// handed the stream's files, oldest first, for a read that needs them.
    fn with_activity<T>(
        &self,
        stream: &StreamId,
        from_fold: impl FnOnce(&cache::Fold) -> T,
        from_activity: impl FnOnce(&cache::Activity, &[(u64, PathBuf)]) -> Option<T>,
    ) -> T {
        let mut cache = self.lock_cache();
        if let Some(fold) = cache.get(stream) {
            return from_fold(fold);
        }
        if let Some(activity) = cache.activity(stream) {
            let files = self.readable_segments(stream);
            if let Some(answer) = from_activity(activity, &files) {
                return answer;
            }
            // Rebuilt from the whole stream below, so nothing stale is
            // left behind if that read cannot be cached.
            cache.remove(stream);
        }
        self.with_fold_in(&mut cache, stream, false, from_fold)
            .expect("a tolerant load skips unreadable files")
    }

    fn with_fold<T>(
        &self,
        stream: &StreamId,
        fail_on_io: bool,
        read: impl FnOnce(&cache::Fold) -> T,
    ) -> io::Result<T> {
        let mut cache = self.lock_cache();
        self.with_fold_in(&mut cache, stream, fail_on_io, read)
    }

    /// `with_fold` for a caller already holding the writer lock, which the
    /// cache lives under: locking it again would deadlock.
    fn with_fold_in<T>(
        &self,
        cache: &mut cache::Cache,
        stream: &StreamId,
        fail_on_io: bool,
        read: impl FnOnce(&cache::Fold) -> T,
    ) -> io::Result<T> {
        self.fold_in(cache, stream, fail_on_io, read)
            .map(|(answer, _)| answer)
    }

    /// `with_fold_in`, saying too whether what `read` was handed is what the
    /// files durably say: a cached fold, or a whole read that could be cached.
    fn fold_in<T>(
        &self,
        cache: &mut cache::Cache,
        stream: &StreamId,
        fail_on_io: bool,
        read: impl FnOnce(&cache::Fold) -> T,
    ) -> io::Result<(T, bool)> {
        // Failure-sensitive readers deliberately recheck disk; a cached fold
        // cannot certify that the durable record is still readable.
        if fail_on_io {
            cache.remove(stream);
        } else if let Some(fold) = cache.get(stream) {
            return Ok((read(fold), true));
        }
        let mut events = Vec::new();
        let mut cacheable = true;
        // Only a tape is long enough to outgrow the fold cache.
        let mut activity = matches!(stream, StreamId::Tape(_)).then(cache::Activity::new);
        let segments = self.readable_segments(stream);
        let before = stamps_of(&segments);
        for (epoch, file) in segments.clone() {
            match fs::read_to_string(&file) {
                Ok(text) => {
                    // Appending to an unterminated line can change its parse.
                    // Leave such recovery files cold until a rewrite repairs them.
                    cacheable &= text.is_empty() || text.ends_with('\n');
                    for (offset, event) in parse_at(&text) {
                        if let Some(activity) = activity.as_mut() {
                            activity.append(&event, (epoch, offset));
                        }
                        events.push(event);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) if fail_on_io => return Err(error),
                Err(_) => cacheable = false,
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            *self
                .parses
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(stream.clone())
                .or_default() += 1;
        }
        let fold = cache::Fold::new(events);
        let result = read(&fold);
        if cacheable {
            if let Some(mut activity) = activity {
                activity.settle(&fold);
                cache.insert_activity(stream, activity);
            }
            cache.insert(stream, fold);
            // The files as they were read: only when nothing changed them
            // while they were being read.
            if let Some(stamps) =
                before.filter(|before| Some(before) == stamps_of(&segments).as_ref())
            {
                cache.stamp(stream, stamps);
            }
        }
        Ok((result, cacheable))
    }

    pub fn try_load_strict(&self, stream: &StreamId) -> io::Result<Vec<Value>> {
        let _writer = self.lock_cache();
        let mut events = Vec::new();
        for file in self.readable_files(stream) {
            let text = match fs::read_to_string(&file) {
                Ok(text) => text,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
                let event: Value = serde_json::from_str(line).map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "The room stream contains an unreadable event.",
                    )
                })?;
                if event
                    .get("id")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
                    || event.get("kind").and_then(Value::as_str).is_none()
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "The room stream contains an invalid event.",
                    ));
                }
                events.push(event);
            }
        }
        Ok(fold(events.into_iter()))
    }

    /// Adds one event to the end of the stream, then hands it to whoever is
    /// listening.
    pub fn append(&self, stream: &StreamId, event: &Value) -> io::Result<Appended> {
        self.append_inner(stream, event, false)
    }

    fn append_inner(
        &self,
        stream: &StreamId,
        event: &Value,
        exclusive: bool,
    ) -> io::Result<Appended> {
        let mut cache = self.lock_cache();
        if !exclusive && self.is_retired(stream, event) {
            return Err(io::Error::other(
                "This teammate moved. Reconnect to its new desk.",
            ));
        }
        if !exclusive
            && (self.moving.load(Ordering::Acquire) || self.importing.load(Ordering::Acquire))
        {
            return Err(io::Error::other(
                "This desk is moving teammates. Try again when the move finishes.",
            ));
        }
        let (file, epoch) = self.writable_file(stream)?;
        let offset = fs::metadata(&file).map_or(0, |file| file.len());
        let bytes = format!("{event}\n").into_bytes();
        let write = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .and_then(|mut file| file.write_all(&bytes));
        if let Err(error) = write {
            cache.remove(stream);
            return Err(error);
        }
        cache.append(stream, event, (epoch, offset));
        cache.restamp(stream, &file);
        self.publish(stream, event);
        Ok(Appended {
            epoch,
            offset,
            bytes,
        })
    }

    /// Ensure an idle room's already-written events reach disk before the
    /// desktop replaces its executable. This never rewrites stream bytes.
    pub fn sync(&self, stream: &StreamId) -> io::Result<()> {
        let _writer = self.lock_cache();
        for path in self.readable_files(stream) {
            // Windows refuses to flush a handle that was opened without write
            // access, so the file is opened for writing and never written.
            match fs::OpenOptions::new().write(true).open(path) {
                Ok(file) => file.sync_all()?,
                // A new installation has no room stream until its first edit.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Runs `still` while no append and no compaction can land on any stream
    /// of this log, so files it reads under the data directory are each as one
    /// moment left them, and agree with each other. A backup copies the
    /// streams in here; anything slower than a copy stalls every writer.
    pub fn hold_still<T>(&self, still: impl FnOnce(&Path) -> T) -> T {
        let _writer = self.lock_cache();
        still(&self.root)
    }

    /// The core alone migrates credential-bearing settings. Replace the room
    /// with its fold so superseded MCP arguments cannot remain in history.
    /// The callback must durably protect values before returning references.
    pub fn migrate_mcp_settings(
        &self,
        protect: impl FnOnce(&Value) -> io::Result<Value>,
    ) -> io::Result<()> {
        let mut cache = self.lock_cache();
        cache.remove(&StreamId::Room);
        let file = self.root.join("room.jsonl");
        let before = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let parsed = before.lines().filter(|line| !line.trim().is_empty())
            .map(serde_json::from_str::<Value>).collect::<Result<Vec<_>, _>>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "The room contains an incomplete record; credential migration left it unchanged."))?;
        if !parsed
            .iter()
            .any(|event| event["kind"] == "setting" && event["id"] == "mcpServers")
        {
            return Ok(());
        }
        let mut events = fold(parsed.into_iter());
        let mut changed = None;
        let current = events
            .iter_mut()
            .find(|event| event["kind"] == "setting" && event["id"] == "mcpServers");
        if let Some(event) = current
            && event["deleted"] != true
        {
            let value = protect(&event["value"])?;
            if value != event["value"] {
                event["value"] = value;
                changed = Some(event.clone());
            }
        }
        let after = events
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        if after != before {
            hotline_support::credentials::atomic_write(&file, after.as_bytes())?;
        }
        if let Some(event) = changed {
            self.publish(&StreamId::Room, &event);
        }
        Ok(())
    }

    /// The built-in agent's stored backend id was `pi`, then `toad`; it is
    /// `hotline`, with no alias anywhere that reads. Records written before
    /// the rename are rewritten in place, once: every room and tape file, line
    /// for line, so nothing is folded, reordered, or dropped, and a torn line
    /// stays torn. Runs at open, before any subscriber or mirror exists, and
    /// leaves its name in `.migrations` so later opens read nothing.
    ///
    /// The marker is the second of its name. The first pass shipped in 0.14.0
    /// looking only for `pi`, so a room moved over from Toad kept every
    /// teammate on `toad` and recorded the pass as done; this one runs on such
    /// a room once more.
    /// Whether a one-time pass of `name` has run on this data directory:
    /// its name is a line of `.migrations`.
    pub fn migrated(&self, name: &str) -> bool {
        fs::read_to_string(self.root.join(".migrations"))
            .unwrap_or_default()
            .lines()
            .any(|line| line == name)
    }

    /// Records that the one-time pass of `name` has run, durably, so the
    /// next open skips it.
    pub fn mark_migrated(&self, name: &str) -> io::Result<()> {
        let mut record = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join(".migrations"))?;
        writeln!(record, "{name}")?;
        record.sync_all()
    }

    pub fn migrate_backend_id(&self) -> io::Result<()> {
        const NAME: &str = "backend-id-hotline-2";
        let mut cache = self.lock_cache();
        cache.clear();
        let marker = self.root.join(".migrations");
        let done = fs::read_to_string(&marker).unwrap_or_default();
        if done.lines().any(|line| line == NAME) {
            return Ok(());
        }
        let mut files = vec![room_path(&self.root)];
        if let Ok(personas) = fs::read_dir(transcripts_dir(&self.root)) {
            for entry in personas.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "jsonl") {
                    files.push(path);
                } else if let Ok(segments) = fs::read_dir(&path) {
                    files.extend(
                        segments
                            .flatten()
                            .map(|entry| entry.path())
                            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl")),
                    );
                }
            }
        }
        for file in files {
            let before = match fs::read_to_string(&file) {
                Ok(text) => text,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let mut changed = false;
            let lines: Vec<String> = before
                .lines()
                .map(|line| {
                    let Ok(mut event) = serde_json::from_str::<Value>(line) else {
                        return line.to_string();
                    };
                    if rename_backend(&mut event) {
                        changed = true;
                        event.to_string()
                    } else {
                        line.to_string()
                    }
                })
                .collect();
            if changed {
                let mut after = lines.join("\n");
                if before.ends_with('\n') {
                    after.push('\n');
                }
                hotline_support::credentials::atomic_write(&file, after.as_bytes())?;
            }
        }
        fs::create_dir_all(&self.root)?;
        let mut record = OpenOptions::new().create(true).append(true).open(&marker)?;
        writeln!(record, "{NAME}")?;
        record.sync_all()
    }

    /// Cursor became Grok Build on 2026-11-30, and Cursor's CLI merged into
    /// Grok Build's: a teammate stored on `cursor`, and a desk whose default
    /// agent is `cursor`, are moved to `grok-build`, once, in the room file,
    /// line for line, as [`Log::migrate_backend_id`] does. Everything else on
    /// the record stays as it was: its model, effort and mode are tried on
    /// Grok Build and any it does not offer falls to its own default, and its
    /// Cursor session checkpoint is kept under `cursor`, where nothing reads
    /// it, rather than handed to a CLI that did not issue it. Tapes are
    /// history and keep the agent each chapter ran on. Runs at open; a desk
    /// that never had Cursor writes only its marker.
    pub fn migrate_grok_build(&self) -> io::Result<()> {
        const NAME: &str = "backend-id-grok-build";
        let mut cache = self.lock_cache();
        let marker = self.root.join(".migrations");
        let done = fs::read_to_string(&marker).unwrap_or_default();
        if done.lines().any(|line| line == NAME) {
            return Ok(());
        }
        cache.clear();
        let file = room_path(&self.root);
        match fs::read_to_string(&file) {
            Ok(before) => {
                let mut changed = false;
                let mut moved: Vec<String> = Vec::new();
                let lines: Vec<String> = before
                    .lines()
                    .map(|line| {
                        let Ok(mut event) = serde_json::from_str::<Value>(line) else {
                            return line.to_string();
                        };
                        if rename_renamed_backend(&mut event) {
                            changed = true;
                            if event["kind"] == "persona"
                                && let Some(id) = event["id"].as_str()
                                && !moved.iter().any(|one| one == id)
                            {
                                moved.push(id.to_string());
                            }
                            event.to_string()
                        } else {
                            line.to_string()
                        }
                    })
                    .collect();
                if changed {
                    let mut after = lines.join("\n");
                    if before.ends_with('\n') {
                        after.push('\n');
                    }
                    // Who moved: for the legacy CLI each runs on, and the
                    // line each says at its first Grok Build session. Marked
                    // before the room file is written, so a crash between
                    // the two leaves marks and an unmoved file, which the
                    // next open moves again.
                    for id in &moved {
                        for fact in ["from-cursor", "untold-move"] {
                            let mark =
                                hotline_support::paths::grok_build_mark(&self.root, fact, id);
                            if let Some(folder) = mark.parent() {
                                fs::create_dir_all(folder)?;
                            }
                            fs::write(&mark, b"")?;
                        }
                    }
                    hotline_support::credentials::atomic_write(&file, after.as_bytes())?;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::create_dir_all(&self.root)?;
        let mut record = OpenOptions::new().create(true).append(true).open(&marker)?;
        writeln!(record, "{NAME}")?;
        record.sync_all()
    }

    /// Rewrites the file this stream is written to with its fold, and answers
    /// the epoch it rewrote. A tape's older segments are closed history and
    /// are left alone, duplicates and all.
    ///
    /// A fold that changes nothing skips the write and answers `None`,
    /// because announcing a rewrite costs every mirror its copy of the epoch,
    /// and a rewrite nobody made is not worth that.
    pub fn compact(&self, stream: &StreamId) -> io::Result<Option<u64>> {
        let mut cache = self.lock_cache();
        let (file, epoch) = self.writable_file(stream)?;
        if !file.exists() {
            return Ok(None);
        }
        let before = fs::read_to_string(&file)?;
        let events = fold(parse_lines(&before));
        if events.is_empty() {
            return Ok(None);
        }
        let lines = events
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<String>>();
        let lengths: Vec<u64> = lines.iter().map(|line| line.len() as u64 + 1).collect();
        let after = lines.join("\n") + "\n";
        if after == before {
            self.seed(&mut cache, stream, (&file, epoch), events, &lengths);
            return Ok(None);
        }
        cache.remove(stream);
        fs::write(&file, &after)?;
        self.seed(&mut cache, stream, (&file, epoch), events, &lengths);
        Ok(Some(epoch))
    }

    /// After a compaction has read the stream's one file and holds its fold
    /// as written, the fold and (for a tape) its activity are cached from
    /// that, so the first window, roster row or message after the desk opens
    /// does not read the stream whole again. A tape with older segments is
    /// left to its next read: those segments were not read here.
    /// `lengths` are the bytes each event's line takes in the file, newline
    /// included.
    fn seed(
        &self,
        cache: &mut cache::Cache,
        stream: &StreamId,
        (file, epoch): (&Path, u64),
        events: Vec<Value>,
        lengths: &[u64],
    ) {
        if cache.get(stream).is_some() {
            return;
        }
        let segments = self.readable_segments(stream);
        if !matches!(segments.as_slice(), [(only, path)] if *only == epoch && path == file) {
            return;
        }
        let mut activity = matches!(stream, StreamId::Tape(_)).then(cache::Activity::new);
        if let Some(activity) = activity.as_mut() {
            let mut offset = 0u64;
            for (event, length) in events.iter().zip(lengths) {
                activity.append(event, (epoch, offset));
                offset += length;
            }
        }
        let fold = cache::Fold::new(events);
        if let Some(mut activity) = activity {
            activity.settle(&fold);
            cache.insert_activity(stream, activity);
        }
        cache.insert(stream, fold);
        if let Some(stamps) = stamps_of(&segments) {
            cache.stamp(stream, stamps);
        }
    }

    /// Rewrites the file this stream is written to with each id's latest
    /// line, byte for byte as it was written, in the order the ids first
    /// appeared, leaving out the ids whose latest line `keep` refuses; a
    /// line with no id, or one that is not JSON, stays as it is. So a line
    /// some other build wrote, which the caller cannot read, keeps its every
    /// byte unless `keep` refuses it. Answers the epoch it rewrote, or `None`
    /// when nothing would change.
    pub fn tidy(
        &self,
        stream: &StreamId,
        keep: impl Fn(&Value) -> bool,
    ) -> io::Result<Option<u64>> {
        let mut cache = self.lock_cache();
        let (file, epoch) = self.writable_file(stream)?;
        if !file.exists() {
            return Ok(None);
        }
        let before = fs::read_to_string(&file)?;
        let lines: Vec<(&str, Option<Value>)> = before
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| (line, serde_json::from_str::<Value>(line.trim()).ok()))
            .collect();
        let id_of = |value: &Option<Value>| {
            value
                .as_ref()
                .and_then(|value| value.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let mut latest: HashMap<String, usize> = HashMap::new();
        for (at, (_, value)) in lines.iter().enumerate() {
            if let Some(id) = id_of(value) {
                latest.insert(id, at);
            }
        }
        let mut placed = std::collections::HashSet::new();
        let mut kept = Vec::new();
        for (_, value) in &lines {
            let Some(id) = id_of(value) else {
                continue;
            };
            if !placed.insert(id.clone()) {
                continue;
            }
            let (line, value) = &lines[latest[&id]];
            if value.as_ref().is_some_and(&keep) {
                kept.push(*line);
            }
        }
        // What has no id is kept as it is, after the lines kept by id.
        kept.extend(
            lines
                .iter()
                .filter(|(_, value)| id_of(value).is_none())
                .map(|(line, _)| *line),
        );
        let after = if kept.is_empty() {
            String::new()
        } else {
            kept.join("\n") + "\n"
        };
        if after == before {
            return Ok(None);
        }
        cache.remove(stream);
        fs::write(&file, after)?;
        Ok(Some(epoch))
    }

    /// A fold and the events strictly after it, with no write between them.
    /// Derived views use this boundary both on opening and after lag.
    pub fn snapshot(&self, stream: &StreamId) -> (Vec<Value>, broadcast::Receiver<Value>) {
        self.snapshot_with(stream, |events| events)
    }

    /// The fold's last lines and the events strictly after them, with no
    /// write between: the fold from place `start(len, last_message)` on,
    /// where `len` is how many ids the fold holds and `last_message` the
    /// place of its last `user` or `agent` line.
    ///
    /// A tape over the fold budget answers from its activity: the lines from
    /// the nearest known place before the start are read off disk and placed
    /// by the activity's positions, so the cost is the window's, not the
    /// tape's, and the lock appends wait on is held for that long only.
    pub fn snapshot_tail(
        &self,
        stream: &StreamId,
        start: impl Fn(usize, Option<usize>) -> usize,
    ) -> (Vec<Value>, broadcast::Receiver<Value>) {
        let mut cache = self.lock_cache();
        let events = self.tail_in(&mut cache, stream, &start);
        let receiver = self.subscribe(stream);
        drop(cache);
        (events, receiver)
    }

    fn tail_in(
        &self,
        cache: &mut cache::Cache,
        stream: &StreamId,
        start: &dyn Fn(usize, Option<usize>) -> usize,
    ) -> Vec<Value> {
        if let Some(fold) = cache.get(stream) {
            return fold.tail(start);
        }
        if let Some(activity) = cache.activity(stream) {
            let len = activity.len();
            let from = u32::try_from(start(len as usize, activity.last_message()))
                .unwrap_or(u32::MAX)
                .min(len);
            if from == len {
                return Vec::new();
            }
            let files = self.readable_segments(stream);
            let read = activity.start_of(from).and_then(|(base, at)| {
                let mut events = Self::read_from(activity, &files, base, at)?;
                Some(events.split_off((from - base) as usize))
            });
            if let Some(events) = read {
                return events;
            }
            // Rebuilt from the whole stream below.
            cache.remove(stream);
        }
        self.with_fold_in(cache, stream, false, |fold| fold.tail(start))
            .expect("a tolerant load skips unreadable files")
    }

    /// What a glance at a stream needs, and the events strictly after it,
    /// with no write between: every line of a kind in [`KEPT_KINDS`] (its
    /// cards, its threads' links) and its last message not marked `silent`,
    /// as last written and in fold order. `project` is handed those alone,
    /// so a reader that folds them gets what folding the whole stream would
    /// give it for those kinds and that preview. A tape over the fold budget
    /// answers from its activity, without a parse.
    pub fn snapshot_glance<T>(
        &self,
        stream: &StreamId,
        project: impl FnOnce(Vec<Value>) -> T,
    ) -> (T, broadcast::Receiver<Value>) {
        let mut cache = self.lock_cache();
        let lines = if let Some(fold) = cache.get(stream) {
            fold.glance()
        } else if let Some(activity) = cache.activity(stream) {
            activity.glance()
        } else {
            self.with_fold_in(&mut cache, stream, false, cache::Fold::glance)
                .expect("a tolerant load skips unreadable files")
        };
        let receiver = self.subscribe(stream);
        drop(cache);
        (project(lines), receiver)
    }

    /// Seed a derived view while writes are excluded. Some projections also
    /// need raw append order, which an id fold deliberately does not retain.
    pub fn snapshot_with<T>(
        &self,
        stream: &StreamId,
        project: impl FnOnce(Vec<Value>) -> T,
    ) -> (T, broadcast::Receiver<Value>) {
        // Appends publish under this lock, so no write falls between the
        // fold and the subscription.
        let mut cache = self.lock_cache();
        let events = self
            .with_fold_in(&mut cache, stream, false, |fold| fold.events.clone())
            .expect("a tolerant load skips unreadable files");
        let receiver = self.subscribe(stream);
        drop(cache);
        (project(events), receiver)
    }

    /// Every event appended after this call, live.
    ///
    /// Nothing already on disk comes back this way — a subscriber that wants
    /// history loads it. A receiver that falls [`SUBSCRIPTION_DEPTH`] events
    /// behind is told it lagged, which is its own problem to recover from.
    pub fn subscribe(&self, stream: &StreamId) -> broadcast::Receiver<Value> {
        let mut subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A stream nobody is listening to any more is a channel holding a
        // ring of [`SUBSCRIPTION_DEPTH`] slots and never using them. The wire
        // lets a client name any stream it likes, including one no teammate
        // has, so this map has to let go of what has gone quiet or a socket
        // can grow it for as long as it stays open.
        subscribers.retain(|_, sender| sender.receiver_count() > 0);
        subscribers
            .entry(stream.clone())
            .or_insert_with(|| broadcast::channel(SUBSCRIPTION_DEPTH).0)
            .subscribe()
    }

    /// Drops every live broadcast. A test of the wire uses this to end a
    /// subscription without unsubscribing: the task sees a closed channel and
    /// returns, and the id must then be free to reuse. Not behind
    /// `cfg(test)`, because that test is in `hotline-core`, which builds this
    /// crate without it.
    pub fn close_broadcasts(&self) {
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// After the bytes are on disk, never before: a subscriber that acted on
    /// an event the log then failed to write would be acting on a fact the
    /// next load does not have.
    fn publish(&self, stream: &StreamId, event: &Value) {
        let subscribers = self
            .subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(sender) = subscribers.get(stream) {
            // No receivers left is not a failure; the last one hung up.
            let _ = sender.send(event.clone());
        }
    }

    /// The file an append goes to, and the epoch that file is, making the
    /// directories it needs on the way.
    fn writable_file(&self, stream: &StreamId) -> io::Result<(PathBuf, u64)> {
        match stream {
            StreamId::Room => {
                fs::create_dir_all(&self.root)?;
                Ok((room_path(&self.root), 1))
            }
            StreamId::Tape(persona_id) => tape::writable_segment(&self.root, persona_id),
            StreamId::Pair(key) => {
                let file = thread::file(&self.root, key)?;
                fs::create_dir_all(hotline_support::paths::threads_dir(&self.root))?;
                Ok((file, 1))
            }
            StreamId::Run(id) => {
                let file = hotline_support::paths::run_path(&self.root, id)
                    .ok_or_else(|| io::Error::other(format!("Invalid run id: {id}")))?;
                fs::create_dir_all(hotline_support::paths::runs_dir(&self.root))?;
                Ok((file, 1))
            }
            StreamId::Side(id) => {
                let file = hotline_support::paths::side_path(&self.root, id)
                    .ok_or_else(|| io::Error::other(format!("Invalid side id: {id}")))?;
                fs::create_dir_all(hotline_support::paths::sides_dir(&self.root))?;
                Ok((file, 1))
            }
            StreamId::Call(id) => {
                let file = hotline_support::paths::call_path(&self.root, id)
                    .ok_or_else(|| io::Error::other(format!("Invalid call id: {id}")))?;
                fs::create_dir_all(hotline_support::paths::calls_dir(&self.root))?;
                Ok((file, 1))
            }
            StreamId::Job(id) => {
                let file = hotline_support::paths::job_path(&self.root, id)
                    .ok_or_else(|| io::Error::other(format!("Invalid job id: {id}")))?;
                fs::create_dir_all(hotline_support::paths::jobs_dir(&self.root))?;
                Ok((file, 1))
            }
            StreamId::Asides(persona_id) => {
                let file = hotline_support::paths::asides_path(&self.root, persona_id).ok_or_else(
                    || io::Error::other(format!("Invalid teammate id: {persona_id}")),
                )?;
                fs::create_dir_all(hotline_support::paths::asides_dir(&self.root))?;
                Ok((file, 1))
            }
            StreamId::Inbox(persona_id) => {
                let file = hotline_support::paths::inbox_path(&self.root, persona_id).ok_or_else(
                    || io::Error::other(format!("Invalid teammate id: {persona_id}")),
                )?;
                fs::create_dir_all(hotline_support::paths::inbox_dir(&self.root))?;
                Ok((file, 1))
            }
            StreamId::Loops(persona_id) => {
                let file = hotline_support::paths::loops_path(&self.root, persona_id).ok_or_else(
                    || io::Error::other(format!("Invalid teammate id: {persona_id}")),
                )?;
                fs::create_dir_all(hotline_support::paths::loops_dir(&self.root))?;
                Ok((file, 1))
            }
        }
    }

    /// Every file the stream is spread over, oldest first, with the epoch
    /// each is. Only a tape has more than one; every other stream's file is
    /// epoch 1, as [`Appended`] says.
    fn readable_segments(&self, stream: &StreamId) -> Vec<(u64, PathBuf)> {
        match stream {
            StreamId::Tape(persona_id) => tape::segments_of(&self.root, persona_id),
            _ => self
                .readable_files(stream)
                .into_iter()
                .map(|file| (1, file))
                .collect(),
        }
    }

    /// Every file the stream is spread over, oldest first. Reading makes
    /// nothing and moves nothing: a tape's legacy flat file stays where it is
    /// until somebody writes.
    fn readable_files(&self, stream: &StreamId) -> Vec<PathBuf> {
        match stream {
            StreamId::Room => vec![room_path(&self.root)],
            StreamId::Tape(persona_id) => tape::segments_of(&self.root, persona_id)
                .into_iter()
                .map(|(_, path)| path)
                .collect(),
            StreamId::Pair(key) => thread::file(&self.root, key).into_iter().collect(),
            StreamId::Run(id) => hotline_support::paths::run_path(&self.root, id)
                .into_iter()
                .collect(),
            StreamId::Side(id) => hotline_support::paths::side_path(&self.root, id)
                .into_iter()
                .collect(),
            StreamId::Call(id) => hotline_support::paths::call_path(&self.root, id)
                .into_iter()
                .collect(),
            StreamId::Job(id) => hotline_support::paths::job_path(&self.root, id)
                .into_iter()
                .collect(),
            StreamId::Asides(persona_id) => {
                hotline_support::paths::asides_path(&self.root, persona_id)
                    .into_iter()
                    .collect()
            }
            StreamId::Inbox(persona_id) => {
                hotline_support::paths::inbox_path(&self.root, persona_id)
                    .into_iter()
                    .collect()
            }
            StreamId::Loops(persona_id) => {
                hotline_support::paths::loops_path(&self.root, persona_id)
                    .into_iter()
                    .collect()
            }
        }
    }
}

/// Every place a stored record names the built-in backend, renamed. Text a
/// person typed is untouched: only the id fields are looked at.
fn rename_backend(event: &mut Value) -> bool {
    const OLD: [&str; 2] = ["pi", "toad"];
    const NEW: &str = "hotline";
    let is_old = |value: &Value| OLD.iter().any(|old| value == old);
    let mut changed = false;
    if is_old(&event["backendId"]) {
        event["backendId"] = Value::from(NEW);
        changed = true;
    }
    if event["kind"] == "setting" && event["id"] == "defaultBackendId" && is_old(&event["value"]) {
        event["value"] = Value::from(NEW);
        changed = true;
    }
    if let Some(checkpoints) = event
        .get_mut("sessionCheckpoints")
        .and_then(Value::as_array_mut)
    {
        for checkpoint in checkpoints {
            if is_old(&checkpoint["backendId"]) {
                checkpoint["backendId"] = Value::from(NEW);
                changed = true;
            }
        }
    }
    changed
}

/// A teammate's or the desk default's backend id, moved off one that was
/// renamed ([`hotline_contract::RENAMED_BACKENDS`]). Session checkpoints are
/// left under the id that issued them.
fn rename_renamed_backend(event: &mut Value) -> bool {
    let renamed = |value: &Value| {
        hotline_contract::RENAMED_BACKENDS
            .iter()
            .find(|(was, _)| value == was)
            .map(|(_, now)| Value::from(*now))
    };
    if event["kind"] == "persona"
        && let Some(now) = renamed(&event["backendId"])
    {
        event["backendId"] = now;
        return true;
    }
    if event["kind"] == "setting"
        && event["id"] == "defaultBackendId"
        && let Some(now) = renamed(&event["value"])
    {
        event["value"] = now;
        return true;
    }
    false
}

/// One line is one event; a torn final line from an unclean exit is skipped.
pub fn parse_lines(text: &str) -> impl Iterator<Item = Value> + '_ {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
}

/// [`parse_lines`], with the byte offset each line starts at in `text`.
fn parse_at(text: &str) -> impl Iterator<Item = (u64, Value)> + '_ {
    text.split_inclusive('\n')
        .scan(0u64, |offset, line| {
            let at = *offset;
            *offset += line.len() as u64;
            Some((at, line.trim()))
        })
        .filter(|(_, line)| !line.is_empty())
        .filter_map(|(at, line)| Some((at, serde_json::from_str(line).ok()?)))
}

/// Later lines win by `id`, and each id keeps the place it first appeared.
pub fn fold(events: impl Iterator<Item = Value>) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut by_id: HashMap<String, Value> = HashMap::new();
    for event in events {
        let Some(id) = event.get("id").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        if !by_id.contains_key(&id) {
            order.push(id.clone());
        }
        by_id.insert(id, event);
    }
    order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect()
}

/// The permission and human-action cards a restart orphaned, superseded as
/// expired.
///
/// A resolver only exists in the process that received the request, so a card
/// that still claims to be live after a restart is a button nobody is behind.
/// It is a free function over events because tapes and threads both carry
/// cards and there should be one copy of the rule: the caller appends what
/// this answers and then compacts, which is the whole startup fold.
///
/// A permission with a `decision` of `null` is left alone — a decision
/// somebody wrote is a decision. A human-action card that is no longer
/// `pending` is the same fact. So is one that `delivers`: its answer goes to
/// the tape, not to a resolver, so a restart leaves it as live as it was.
pub fn expire_orphaned_permissions(events: &[Value], ts: i64) -> Vec<Value> {
    events
        .iter()
        .filter(|event| orphanable(event))
        .filter_map(|event| {
            let mut expired = event.as_object()?.clone();
            expired.insert("ts".into(), Value::from(ts));
            let field = if event["kind"] == "permission" {
                "decision"
            } else {
                "status"
            };
            expired.insert(field.into(), Value::from("expired"));
            Some(Value::Object(expired))
        })
        .collect()
}

/// A card [`expire_orphaned_permissions`] expires: a permission nobody
/// decided, or a pending human action whose answer goes to a resolver.
fn orphanable(event: &Value) -> bool {
    match event.get("kind").and_then(Value::as_str) {
        Some("permission") => event.get("decision").is_none(),
        Some("human_action") => {
            event.get("status").and_then(Value::as_str) == Some("pending")
                && event.get("delivers").and_then(Value::as_bool) != Some(true)
        }
        _ => false,
    }
}

/// What [`Log::attached`] found under an id.
#[derive(Clone, Debug, PartialEq)]
pub enum Attached {
    /// No line has the id.
    Absent,
    /// Its latest line is the person's, with these `attachments`.
    User(Value),
    /// Its latest line is the teammate's, with these `attachments`.
    Agent(Value),
    /// Its latest line is neither.
    Other,
}

impl Attached {
    fn of(line: Option<&Value>) -> Self {
        let Some(line) = line else {
            return Self::Absent;
        };
        let attachments = line.get("attachments").cloned().unwrap_or(Value::Null);
        match line["kind"].as_str() {
            Some("user") => Self::User(attachments),
            Some("agent") => Self::Agent(attachments),
            _ => Self::Other,
        }
    }
}

/// Each file's stamp, or none when one cannot be looked at.
fn stamps_of(segments: &[(u64, PathBuf)]) -> Option<Vec<cache::Stamp>> {
    segments
        .iter()
        .map(|(_, file)| cache::Stamp::of(file))
        .collect()
}

/// The kinds a tape's activity keeps every line of, as last written: the
/// cards a person answers, the threads' links and the cookie offers. Few on
/// any tape, and what the roster, a teammate's threads and the room's sweeps
/// ask of it.
pub const KEPT_KINDS: &[&str] = &[
    "permission",
    "human_action",
    "credential_ask",
    "passkey_ask",
    "secret_use_ask",
    "cookie_ask",
    "cookie_offer",
    "exchange_paused",
    "quiet_paused",
    crate::link::KIND,
    "side",
    "subagent",
];

fn kind_in(event: &Value, kinds: &[&str]) -> bool {
    event
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|kind| kinds.contains(&kind))
}

fn kept(event: &Value) -> bool {
    kind_in(event, KEPT_KINDS)
}

/// A message a preview reads: one either side said, not marked `silent`.
fn previewed(event: &Value) -> bool {
    crate::chapters::is_message(event) && event["silent"] != true
}

/// An exchange pause card still waiting on the person: Keep going or Stop
/// settles it, and so does their next line to one of the two
/// ([`Log::pending_pauses`]).
fn pending_pause(event: &Value) -> bool {
    event.get("kind").and_then(Value::as_str) == Some("exchange_paused")
        && event.get("status").and_then(Value::as_str) == Some("pending")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::sync::broadcast::error::TryRecvError;

    fn scratch(name: &str) -> Log {
        let root =
            std::env::temp_dir().join(format!("hotline-core-log-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Log::open(root)
    }

    fn setting(key: &str, value: i64) -> Value {
        json!({"kind": "setting", "id": key, "value": value})
    }

    /// A tidy keeps each id's latest line byte for byte, in the order the ids
    /// first appeared, leaves out the ids `keep` refuses, and writes nothing
    /// when nothing would change.
    #[test]
    fn a_tidy_keeps_each_ids_latest_line_as_written_and_leaves_out_what_it_is_told_to() {
        let log = scratch("tidy");
        let stream = StreamId::Inbox("bob".into());
        let file = log.root().join("inbox/bob.jsonl");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        // As another build spaced its line, and an item that moved twice.
        let written = "{\"id\":\"a\",\"state\":\"new\"}\n{ \"id\" : \"newer\", \"state\": \"parked\" }\n{\"id\":\"a\",\"state\":\"seen\"}\n{\"id\":\"gone\",\"state\":\"closed\"}\n";
        fs::write(&file, written).unwrap();
        assert_eq!(
            log.tidy(&stream, |line| line["id"] != "gone").unwrap(),
            Some(1)
        );
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "{\"id\":\"a\",\"state\":\"seen\"}\n{ \"id\" : \"newer\", \"state\": \"parked\" }\n"
        );
        assert_eq!(log.load(&stream).len(), 2);
        assert_eq!(log.tidy(&stream, |_| true).unwrap(), None);
    }

    #[test]
    fn the_room_is_one_file_that_folds_like_every_other_stream() {
        let log = scratch("room-file");
        log.append(&StreamId::Room, &setting("chapterIdleHours", 8))
            .unwrap();
        let second = log
            .append(&StreamId::Room, &setting("chapterIdleHours", 2))
            .unwrap();

        assert_eq!(log.load(&StreamId::Room), [setting("chapterIdleHours", 2)]);
        assert_eq!(second.epoch, 1);
        assert_eq!(
            fs::read_to_string(room_path(log.root())).unwrap(),
            format!(
                "{}\n{}\n",
                setting("chapterIdleHours", 8),
                setting("chapterIdleHours", 2)
            )
        );

        assert_eq!(log.compact(&StreamId::Room).unwrap(), Some(1));
        assert_eq!(
            fs::read_to_string(room_path(log.root())).unwrap(),
            format!("{}\n", setting("chapterIdleHours", 2))
        );
    }

    #[test]
    fn two_subscribers_both_see_an_append_and_a_third_stream_hears_nothing() {
        let log = scratch("subscribers");
        let ada = StreamId::Tape("ada".into());
        let mut first = log.subscribe(&ada);
        let mut second = log.subscribe(&ada);
        let mut elsewhere = log.subscribe(&StreamId::Tape("bob".into()));

        let event = json!({"kind": "user", "id": "u1", "ts": 1, "text": "hi"});
        log.append(&ada, &event).unwrap();

        assert_eq!(first.try_recv().unwrap(), event);
        assert_eq!(second.try_recv().unwrap(), event);
        assert!(matches!(elsewhere.try_recv(), Err(TryRecvError::Empty)));
    }

    #[test]
    fn a_subscriber_hears_only_what_lands_after_it_asked() {
        let log = scratch("late-subscriber");
        let earlier = json!({"kind": "user", "id": "u1", "ts": 1, "text": "before"});
        let later = json!({"kind": "user", "id": "u2", "ts": 2, "text": "after"});
        log.append(&StreamId::Room, &earlier).unwrap();

        let mut listener = log.subscribe(&StreamId::Room);
        assert!(matches!(listener.try_recv(), Err(TryRecvError::Empty)));

        log.append(&StreamId::Room, &later).unwrap();
        assert_eq!(listener.try_recv().unwrap(), later);
        // History is loaded, not replayed: both lines are still in the fold.
        assert_eq!(log.load(&StreamId::Room), [earlier, later]);
    }

    /// The wire lets a client name any stream, so a socket that subscribed
    /// and unsubscribed in a loop used to leave one channel behind per name
    /// it had ever said.
    #[test]
    fn a_stream_nobody_is_listening_to_stops_being_remembered() {
        let log = scratch("subscriber-map");
        let kept = log.subscribe(&StreamId::Room);
        for n in 0..200 {
            let _gone = log.subscribe(&StreamId::Tape(format!("teammate-{n}")));
        }
        let subscribers = log
            .subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(subscribers.len(), 2, "one live tape and the room");
        drop(subscribers);
        drop(kept);
    }

    /// A tape has several writers above it — the line a person typed, the turn
    /// it started, the idle sweep, a colleague's delivery — and the
    /// offsets the log answers with are what a mirror will ship the bytes by.
    /// Two of them measuring the same file before either has written would
    /// each be told the same place.
    #[test]
    fn appends_from_many_threads_land_at_the_offsets_they_were_told() {
        let log = scratch("one-writer");
        let landed: Vec<Appended> = std::thread::scope(|scope| {
            let writers: Vec<_> = (0..8)
                .map(|writer| {
                    let log = log.clone();
                    scope.spawn(move || {
                        (0..40)
                            .map(|n| {
                                log.append(&StreamId::Room, &setting(&format!("{writer}-{n}"), n))
                                    .unwrap()
                            })
                            .collect::<Vec<Appended>>()
                    })
                })
                .collect();
            writers
                .into_iter()
                .flat_map(|writer| writer.join().unwrap())
                .collect()
        });

        let mut by_offset = landed;
        by_offset.sort_by_key(|appended| appended.offset);
        let mut end = 0;
        for appended in &by_offset {
            assert_eq!(
                appended.offset, end,
                "an append was told an offset another one had already taken"
            );
            end += appended.bytes.len() as u64;
        }
        assert_eq!(fs::metadata(room_path(log.root())).unwrap().len(), end);
        assert_eq!(log.load(&StreamId::Room).len(), 8 * 40);
    }

    #[test]
    fn the_old_backend_id_is_renamed_on_disk_once_and_prose_is_left_alone() {
        let log = scratch("rename");
        let root = log.root().to_path_buf();
        let room = root.join("room.jsonl");
        fs::write(
            &room,
            concat!(
                r#"{"kind":"persona","id":"ada","backendId":"pi","goal":"say pi","sessionCheckpoints":[{"backendId":"pi","sessionId":"s1"},{"backendId":"cursor","sessionId":"s2"}]}"#, "\n",
                r#"{"kind":"setting","id":"defaultBackendId","value":"pi"}"#, "\n",
                r#"{"kind":"setting","id":"theme","value":"pi"}"#, "\n",
            ),
        )
        .unwrap();
        let segments = root.join("transcripts").join("ada");
        fs::create_dir_all(&segments).unwrap();
        fs::write(
            segments.join("1.jsonl"),
            concat!(
                r#"{"kind":"chapter","id":"c1","ts":1,"backendId":"pi"}"#,
                "\n",
                r#"{"kind":"user","id":"u1","text":"the value of pi"}"#,
                "\n",
                r#"{"kind":"chapter","id":"c2","ts":2,"backendId":"pi"#,
            ),
        )
        .unwrap();
        fs::write(
            root.join("transcripts").join("bob.jsonl"),
            concat!(
                r#"{"kind":"chapter","id":"c1","ts":1,"backendId":"pi"}"#,
                "\n"
            ),
        )
        .unwrap();
        log.migrate_backend_id().unwrap();

        let room_after = fs::read_to_string(&room).unwrap();
        assert_eq!(room_after.lines().count(), 3);
        assert!(!room_after.contains(r#""backendId":"pi""#));
        assert!(room_after.contains(r#""goal":"say pi""#));
        assert!(room_after.contains(r#"{"backendId":"cursor","sessionId":"s2"}"#));
        assert!(room_after.contains(r#""id":"defaultBackendId","value":"hotline""#));
        assert!(room_after.contains(r#""id":"theme","value":"pi""#));
        let tape_after = fs::read_to_string(segments.join("1.jsonl")).unwrap();
        assert_eq!(
            tape_after,
            concat!(
                r#"{"kind":"chapter","id":"c1","ts":1,"backendId":"hotline"}"#,
                "\n",
                r#"{"kind":"user","id":"u1","text":"the value of pi"}"#,
                "\n",
                r#"{"kind":"chapter","id":"c2","ts":2,"backendId":"pi"#,
            )
        );
        assert!(
            fs::read_to_string(root.join("transcripts").join("bob.jsonl"))
                .unwrap()
                .contains(r#""backendId":"hotline""#)
        );
        assert_eq!(log.load(&StreamId::Room)[0]["backendId"], "hotline");

        // A second open reads nothing: the marker says so, and a record that
        // says `pi` afterwards is somebody's business, not the migrator's.
        fs::write(
            &room,
            concat!(r#"{"kind":"persona","id":"cy","backendId":"pi"}"#, "\n"),
        )
        .unwrap();
        Log::open(&root).migrate_backend_id().unwrap();
        assert!(
            fs::read_to_string(&room)
                .unwrap()
                .contains(r#""backendId":"pi""#)
        );
        assert_eq!(
            fs::read_to_string(root.join(".migrations")).unwrap(),
            "backend-id-hotline-2\n"
        );
        // An empty directory is a finished migration too.
        scratch("rename-empty").migrate_backend_id().unwrap();
    }

    /// Cursor teammates as 0.51 stored them: the whole record, with the
    /// model, effort and mode Cursor offered, and a Cursor session.
    #[test]
    fn cursor_teammates_and_the_default_move_to_grok_build_once() {
        let log = scratch("grok-build");
        let root = log.root().to_path_buf();
        let room = root.join("room.jsonl");
        let before = concat!(
            r#"{"kind":"persona","id":"cy","name":"Cy","backendId":"cursor","modelId":"claude-opus-5-5","effortId":"high","modeId":"run-everything","goal":"use cursor","sessionCheckpoints":[{"backendId":"cursor","sessionId":"c-1"},{"backendId":"claude-acp","sessionId":"k-1"}],"createdAt":1,"updatedAt":2}"#,
            "\n",
            r#"{"kind":"persona","id":"gro","name":"Gro","backendId":"grok-build","modelId":"grok-4.7","sessionCheckpoints":[{"backendId":"grok-build","sessionId":"g-1"}],"createdAt":1,"updatedAt":2}"#,
            "\n",
            r#"{"kind":"persona","id":"ada","backendId":"claude-acp","goal":"not cursor","createdAt":1,"updatedAt":2}"#,
            "\n",
            r#"{"kind":"setting","id":"defaultBackendId","value":"cursor"}"#,
            "\n",
            r#"{"kind":"setting","id":"theme","value":"cursor"}"#,
            "\n",
            r#"{"kind":"persona","id":"torn","backendId":"cursor"#,
        );
        fs::write(&room, before).unwrap();
        let tape = root.join("transcripts").join("cy.jsonl");
        fs::create_dir_all(tape.parent().unwrap()).unwrap();
        let chapter = concat!(
            r#"{"kind":"chapter","id":"c1","ts":1,"backendId":"cursor"}"#,
            "\n"
        );
        fs::write(&tape, chapter).unwrap();

        log.migrate_grok_build().unwrap();

        let after = fs::read_to_string(&room).unwrap();
        let lines: Vec<&str> = after.lines().collect();
        assert_eq!(lines.len(), 6, "line for line: {after}");
        let cy: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(cy["backendId"], "grok-build");
        // Its choices ride along, to be tried on Grok Build.
        assert_eq!(cy["modelId"], "claude-opus-5-5");
        assert_eq!(cy["effortId"], "high");
        assert_eq!(cy["modeId"], "run-everything");
        assert_eq!(cy["goal"], "use cursor");
        // Cursor's session stays Cursor's; nothing hands it to another CLI.
        assert_eq!(
            cy["sessionCheckpoints"],
            serde_json::json!([{"backendId":"cursor","sessionId":"c-1"},{"backendId":"claude-acp","sessionId":"k-1"}])
        );
        assert_eq!(
            lines[1],
            before.lines().nth(1).unwrap(),
            "a Grok Build teammate is untouched"
        );
        assert_eq!(lines[2], before.lines().nth(2).unwrap());
        assert!(lines[3].contains(r#""value":"grok-build""#));
        assert_eq!(
            lines[4],
            r#"{"kind":"setting","id":"theme","value":"cursor"}"#
        );
        assert_eq!(
            lines[5], r#"{"kind":"persona","id":"torn","backendId":"cursor"#,
            "a torn line stays torn"
        );
        assert!(!after.ends_with('\n'), "the file keeps its ending");
        assert_eq!(
            fs::read_to_string(&tape).unwrap(),
            chapter,
            "history is not rewritten"
        );
        assert_eq!(log.load(&StreamId::Room)[0]["backendId"], "grok-build");
        // Who moved, for the CLI it runs on and the one line at its first
        // Grok Build session; the torn line's teammate is not read.
        for fact in ["from-cursor", "untold-move"] {
            let marked =
                |id: &str| hotline_support::paths::grok_build_mark(&root, fact, id).exists();
            assert!(marked("cy"), "{fact}");
            assert!(
                !marked("gro") && !marked("ada") && !marked("torn"),
                "{fact}"
            );
        }

        // Once: a record that says `cursor` later is not the migrator's.
        fs::write(
            &room,
            concat!(r#"{"kind":"persona","id":"cy","backendId":"cursor"}"#, "\n"),
        )
        .unwrap();
        Log::open(&root).migrate_grok_build().unwrap();
        assert!(
            fs::read_to_string(&room)
                .unwrap()
                .contains(r#""backendId":"cursor""#)
        );
        assert_eq!(
            fs::read_to_string(root.join(".migrations")).unwrap(),
            "backend-id-grok-build\n"
        );
    }

    /// A desk that never ran Cursor, or has no room yet, only records the pass.
    #[test]
    fn a_desk_that_never_had_cursor_is_left_as_it_was() {
        let log = scratch("grok-build-none");
        let root = log.root().to_path_buf();
        log.migrate_grok_build().unwrap();
        assert!(!root.join("room.jsonl").exists());
        let room = root.join("room.jsonl");
        let line = concat!(
            r#"{"kind":"persona","id":"ada","backendId":"claude-acp"}"#,
            "\n"
        );
        let other = scratch("grok-build-other");
        let other_room = other.root().join("room.jsonl");
        fs::write(&other_room, line).unwrap();
        let written = fs::metadata(&other_room).unwrap().modified().unwrap();
        other.migrate_grok_build().unwrap();
        assert_eq!(fs::read_to_string(&other_room).unwrap(), line);
        assert_eq!(
            fs::metadata(&other_room).unwrap().modified().unwrap(),
            written
        );
        assert!(
            fs::read_to_string(other.root().join(".migrations"))
                .unwrap()
                .contains("backend-id-grok-build")
        );
        assert!(!room.exists());
        assert!(!other.root().join("grok-build").exists());
        assert!(!root.join("grok-build").exists());
    }

    /// A room moved over from Toad 0.13: its records say `toad`, and 0.14.0's
    /// pass, which looked only for `pi`, has already recorded itself as done.
    /// The pass runs regardless and renames everything, tapes included.
    #[test]
    fn a_toad_room_is_renamed_even_after_the_first_pass_recorded_itself() {
        let log = scratch("rename-toad");
        let root = log.root().to_path_buf();
        let room = root.join("room.jsonl");
        fs::write(
            root.join(".migrations"),
            "backend-id-toad\nbackend-id-hotline\n",
        )
        .unwrap();
        fs::write(
            &room,
            concat!(
                r#"{"kind":"persona","id":"ada","backendId":"toad","goal":"a toad","sessionCheckpoints":[{"backendId":"toad","sessionId":"s1"}]}"#, "\n",
                r#"{"kind":"persona","id":"bob","backendId":"pi"}"#, "\n",
                r#"{"kind":"persona","id":"cy","backendId":"cursor"}"#, "\n",
                r#"{"kind":"setting","id":"defaultBackendId","value":"toad"}"#, "\n",
            ),
        )
        .unwrap();
        let segments = root.join("transcripts").join("ada");
        fs::create_dir_all(&segments).unwrap();
        fs::write(
            segments.join("1.jsonl"),
            concat!(
                r#"{"kind":"chapter","id":"c1","ts":1,"backendId":"toad"}"#,
                "\n",
                r#"{"kind":"user","id":"u1","text":"toad-core/"}"#,
                "\n",
            ),
        )
        .unwrap();
        log.migrate_backend_id().unwrap();

        let room_after = fs::read_to_string(&room).unwrap();
        assert_eq!(room_after.lines().count(), 4);
        assert!(!room_after.contains(r#""backendId":"toad""#));
        assert!(!room_after.contains(r#""backendId":"pi""#));
        assert!(room_after.contains(r#""goal":"a toad""#));
        assert!(room_after.contains(r#"{"backendId":"hotline","sessionId":"s1"}"#));
        assert!(room_after.contains(r#""id":"cy","backendId":"cursor""#));
        assert!(room_after.contains(r#""id":"defaultBackendId","value":"hotline""#));
        assert_eq!(
            fs::read_to_string(segments.join("1.jsonl")).unwrap(),
            concat!(
                r#"{"kind":"chapter","id":"c1","ts":1,"backendId":"hotline"}"#,
                "\n",
                r#"{"kind":"user","id":"u1","text":"toad-core/"}"#,
                "\n",
            )
        );
        assert_eq!(
            fs::read_to_string(root.join(".migrations")).unwrap(),
            "backend-id-toad\nbackend-id-hotline\nbackend-id-hotline-2\n"
        );
    }

    #[test]
    fn a_clone_of_the_log_is_the_same_log() {
        let log = scratch("clone");
        let mut listener = log.subscribe(&StreamId::Room);
        let event = json!({"kind": "setting", "id": "defaultBackendId", "value": "hotline"});
        #[expect(
            clippy::redundant_clone,
            reason = "the test is that a clone appends to the log it was cloned from"
        )]
        log.clone().append(&StreamId::Room, &event).unwrap();
        assert_eq!(listener.try_recv().unwrap(), event);
    }
}
