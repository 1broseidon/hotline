//! Files across a link (0.51, `docs/design/agent-inbox.md`, Files across a
//! link): an item for a teammate on a linked desk may carry files, and no
//! byte of one crosses before the person on that desk lets the item in.
//!
//! - **The sending desk keeps them.** A `send` with files to a linked
//!   teammate reads them as one to a teammate here is read, at most ten
//!   coming to at most 25 MB, and keeps them on this desk
//!   (`files-between/inbox-<id>/`) beside its sent item. The item names
//!   them (name, size, SHA-256) and carries none of their bytes. They are
//!   let go of once the item is in the receiver's inbox there, or closed
//!   here, and by the start's sweep after either. A piece is given only to
//!   the desk the item was sent to, while it is open here and not yet in.
//! - **The receiving desk fetches them**, once its person's card or an
//!   Always lets the item in, and not before: the item is then `fetching`,
//!   still held and unseen by its receiver, and this desk asks the sending
//!   desk for each file a piece at a time ([`CHUNK_BYTES`], so a piece and
//!   its answer fit in one of the link's frames), as a `fetch` delivery
//!   inside `federation.deliver`. Each piece must be exactly as long as
//!   asked; a file can be no longer than the item said, the files no more
//!   than ten and 25 MB together, by this desk's own count of what it
//!   wrote; each must hash as the item said. Pieces are written under the
//!   item's own key and their place in it (`0`, `1`, …), never a name the
//!   other desk wrote. Whole and checked, each file is received through
//!   `Workspace::receive_file` into the receiver's received folder, under
//!   a name made plain here and never over a file, and only then is the
//!   item in its receiver's inbox, saying where they are.
//! - **Anything else ends it.** A piece of the wrong length, a file of the
//!   wrong size or hash, a refusal from the sending desk, or a file that
//!   cannot be kept here closes the item as dropped, with why, and every
//!   piece and every file landed for it is removed; the sending desk is
//!   told `dropped`. A channel that closes leaves what was fetched, and the
//!   fetch goes on from there when the channel is back, across a restart
//!   too. Turning messages from that desk off stops it and removes what was
//!   fetched; on again, it starts over. Unlinking, or the item expiring by
//!   this desk's clock, closes it and removes what was fetched.

use super::across::from_desk;
use super::held::held_key;
use super::{Room, kept, lock, moved};
use crate::contract::{
    InboxCrossing, InboxItem, InboxOutcome, InboxState, LinkedChunk, LinkedDelivery, LinkedFetch,
    LinkedItemFile,
};
use crate::linked::{self, CallError};
use crate::session::files_between::{FILES_COUNT_MAX, FILES_MAX, held_file, held_piece};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Arc;

/// The most of a file one piece carries. As base64 in the answer's frame it
/// is under 700 KB, inside the link's 1 MiB.
pub(in crate::session) const CHUNK_BYTES: u32 = 512 * 1024;

/// The most bytes of a name a file is kept under here.
const NAME_BYTES: usize = 200;

/// Each file's name, size and SHA-256, in order.
pub(super) fn sums(files: &[(String, Vec<u8>)]) -> Vec<LinkedItemFile> {
    files
        .iter()
        .map(|(name, bytes)| LinkedItemFile {
            name: name.clone(),
            size: bytes.len() as u64,
            sha256: sha256(bytes),
        })
        .collect()
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The name this desk keeps a file a linked desk named under: that name as
/// one plain line, with no separator, no leading dot and nothing a
/// filesystem reads as more than a name (a Windows device name gains a
/// `_`), cut short; `file-<n>` when nothing of it is left. Never a path.
pub(in crate::session) fn landing_name(name: &str, at: usize) -> String {
    let line: String = linked::plain(name, 120)
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c => c,
        })
        .collect();
    let mut plain = line
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    while plain.len() > NAME_BYTES {
        plain.pop();
    }
    let plain = plain.trim_end_matches(['.', ' ']).to_string();
    if plain.is_empty() {
        return format!("file-{}", at + 1);
    }
    let stem = plain
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if device { format!("_{plain}") } else { plain }
}

/// What a linked desk says of an item's files, held to this desk's caps:
/// at most [`FILES_COUNT_MAX`], coming to at most [`FILES_MAX`], each hash
/// 64 lowercase hexadecimal digits, each name made plain here. None when it
/// says more than that, and the item is refused whole.
pub(super) fn declared(files: &[LinkedItemFile]) -> Option<Vec<LinkedItemFile>> {
    if files.len() > FILES_COUNT_MAX {
        return None;
    }
    let mut total = 0u64;
    files
        .iter()
        .enumerate()
        .map(|(at, file)| {
            total = total.checked_add(file.size)?;
            let hashed = file.sha256.len() == 64
                && file
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            (total <= FILES_MAX && hashed).then(|| LinkedItemFile {
                name: landing_name(&file.name, at),
                size: file.size,
                sha256: file.sha256.clone(),
            })
        })
        .collect()
}

/// Why a fetch stopped short of landing an item's files.
enum Stopped {
    /// The channel is gone: the fetch goes on from here when it is back.
    Offline,
    /// It is not to be fetched now: closed, or messages from that desk off.
    NotNow,
    /// It cannot come as it is: the item closes, saying why.
    Failed(&'static str),
}

impl Room {
    // -----------------------------------------------------------------
    // The sending desk
    // -----------------------------------------------------------------

    /// A linked desk's ask for a piece of a file an item this desk sent it
    /// carries: only an item this desk sent that desk, open and not yet in
    /// there, and only a piece of a file it named, inside that file, no
    /// longer than [`CHUNK_BYTES`]. It reads what this desk keeps and
    /// changes nothing, so the same ask again is answered the same. That
    /// desk lets the item in, and asks only then; its answer to the
    /// delivery may not have been read here yet, so an item still waiting
    /// here is served too: only the desk it was delivered to knows its id.
    pub(crate) fn serve_chunk(&self, desk_id: &str, fetch: &LinkedFetch) -> Result<Value, String> {
        let item = self
            .outbox(desk_id)
            .into_iter()
            .find(|item| item.id == fetch.id && item.crossing.is_some())
            .ok_or("This desk sent no such item.")?;
        if item.state == InboxState::Closed || item.crossing == Some(InboxCrossing::In) {
            return Err("That item's files are not to be had.".into());
        }
        let at = usize::try_from(fetch.file).unwrap_or(usize::MAX);
        let (Some(file), Some(name)) = (item.far_files.get(at), item.files.get(at)) else {
            return Err("That item has no such file.".into());
        };
        let end = fetch.at.checked_add(u64::from(fetch.len));
        if fetch.len == 0 || fetch.len > CHUNK_BYTES || end.is_none_or(|end| end > file.size) {
            return Err("That is not a piece of the file.".into());
        }
        let read = || -> std::io::Result<Vec<u8>> {
            let path = held_file(self.log.root(), &held_key(&item.id), name)
                .ok_or_else(|| std::io::Error::other("not a plain name"))?;
            let mut kept = std::fs::File::open(path)?;
            kept.seek(SeekFrom::Start(fetch.at))?;
            let mut piece = vec![0; fetch.len as usize];
            kept.read_exact(&mut piece)?;
            Ok(piece)
        };
        let piece = read().map_err(|_| "This desk no longer holds that file.".to_string())?;
        Ok(json!(LinkedChunk {
            data: STANDARD.encode(piece),
        }))
    }

    // -----------------------------------------------------------------
    // The receiving desk
    // -----------------------------------------------------------------

    /// Fetches the files of every item from `desk_id` that its person let
    /// in, one item at a time, oldest first, and lands each item whose
    /// files have all come whole. False when the channel closed on the way,
    /// so the pass that called it stops.
    pub(super) async fn fetch_pass(self: &Arc<Self>, desk_id: &str) -> bool {
        let mut fetching: Vec<InboxItem> = crate::room::roster(&self.log)
            .iter()
            .flat_map(|persona| kept::of(&self.log, &persona.id))
            .filter(|item| from_desk(item, desk_id) && fetching(item))
            .collect();
        fetching.sort_by_key(|item| item.ts);
        for item in fetching {
            if self.closing() {
                return false;
            }
            if self.always_gone(&item) {
                self.back_to_card(&item);
                continue;
            }
            match self.fetch_one(desk_id, &item).await {
                Ok(()) => {}
                // Its Always taken away mid-fetch: back to its card.
                Err(Stopped::NotNow) if self.always_gone(&item) => self.back_to_card(&item),
                Err(Stopped::NotNow) => {}
                Err(Stopped::Offline) => return false,
                Err(Stopped::Failed(why)) => self.fetch_failed(&item, desk_id, why),
            }
        }
        true
    }

    /// Whether an item an Always let in has lost it: revoked, or suspended
    /// by the receiver moving to another footing. One the person let in on
    /// its card has no Always behind it.
    fn always_gone(&self, item: &InboxItem) -> bool {
        item.let_in_by_always
            && !match (self.participant(&item.from), self.persona(&item.to)) {
                (Ok(sender), Ok(receiver)) => self.collaboration_granted(&sender, &receiver),
                _ => false,
            }
    }

    /// An item an Always let in that lost it mid-fetch goes back to held for
    /// the person's card, as one sent after the Revoke would be: what was
    /// fetched is let go of, and the card's yes fetches it again from the
    /// start.
    fn back_to_card(self: &Arc<Self>, item: &InboxItem) {
        let held = self.change_item(&item.to, &item.id, |kept| {
            if !fetching(kept) {
                return false;
            }
            kept.fetching = false;
            kept.let_in_by_always = false;
            true
        });
        self.let_go_of_files(&item.id);
        if let Some(held) = held {
            drop(self.await_consent(held, None));
        }
    }

    /// Whether `item` is still to be fetched from `desk_id` now: open, let
    /// in and fetching, that desk still linked and its messages on, the two
    /// teammates not at their brake, and the Always that let it in, if one
    /// did, still in force.
    fn still_fetching(&self, item: &InboxItem, desk_id: &str) -> bool {
        !self.always_gone(item)
            && linked::confirmed_record(&self.log, desk_id).is_some()
            && self.space_comms_on()
            && crate::paths::thread_key(&item.from, &item.to)
                .is_some_and(|key| self.brake(&key).is_none())
            && kept::of(&self.log, &item.to)
                .iter()
                .any(|kept| kept.id == item.id && fetching(kept))
    }

    /// Fetches what is still missing of one item's files, from where each
    /// stands, and lands them once all are whole.
    async fn fetch_one(self: &Arc<Self>, desk_id: &str, item: &InboxItem) -> Result<(), Stopped> {
        let far_id = item.far_id.clone().ok_or(Stopped::NotNow)?;
        let key = held_key(&item.id);
        let root = self.log.root().to_path_buf();
        // This desk's own count of what it wrote, never the other's word.
        let mut written = 0u64;
        for (at, file) in item.far_files.iter().enumerate() {
            let path = held_piece(&root, &key, at);
            let mut have = std::fs::metadata(&path).map_or(0, |kept| kept.len());
            if have > file.size {
                return Err(Stopped::Failed("a file came to more than the item said."));
            }
            written += have;
            while have < file.size {
                if !self.still_fetching(item, desk_id) {
                    return Err(Stopped::NotNow);
                }
                let len = u32::try_from((file.size - have).min(u64::from(CHUNK_BYTES)))
                    .unwrap_or(CHUNK_BYTES);
                let asked = LinkedDelivery::Fetch(LinkedFetch {
                    id: far_id.clone(),
                    file: u32::try_from(at).unwrap_or(u32::MAX),
                    at: have,
                    len,
                });
                let answer = self.deliver_over(desk_id, &asked).await;
                let piece = match answer {
                    Ok(answer) => serde_json::from_value::<LinkedChunk>(answer)
                        .ok()
                        .and_then(|chunk| STANDARD.decode(chunk.data).ok())
                        .ok_or(Stopped::Failed(
                            "the other desk sent a piece this desk could not read.",
                        ))?,
                    Err(CallError::Offline) => return Err(Stopped::Offline),
                    // Either side's switch is off: what was fetched is kept,
                    // and the fetch goes on from it once both are on.
                    Err(CallError::Off) => return Err(Stopped::NotNow),
                    Err(CallError::Refused(why)) if why == linked::COMMS_OFF => {
                        return Err(Stopped::NotNow);
                    }
                    Err(CallError::Refused(why)) => {
                        eprintln!("[link] {desk_id} refused a piece of item {far_id}: {why}");
                        return Err(Stopped::Failed("the other desk no longer gives them."));
                    }
                };
                if piece.len() != len as usize {
                    return Err(Stopped::Failed(
                        "the other desk sent a piece of another length than asked.",
                    ));
                }
                written += u64::from(len);
                if written > FILES_MAX {
                    return Err(Stopped::Failed("the files came to more than 25 MB."));
                }
                // Written only while it is still let in and fetching, its desk
                // linked and taking items: a pause, an unlink or a close lets
                // go of what was fetched under this same lock.
                let _writing = lock(&self.fetch_files);
                if !self.still_fetching(item, desk_id) {
                    return Err(Stopped::NotNow);
                }
                // What is on disk is not what this fetch counted (let go of
                // meanwhile, by messages turned off and on again): the next
                // pass starts from what is there.
                if std::fs::metadata(&path).map_or(0, |kept| kept.len()) != have {
                    return Err(Stopped::NotNow);
                }
                let wrote =
                    std::fs::create_dir_all(path.parent().unwrap_or(&root)).and_then(|()| {
                        let mut staged = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path)?;
                        staged.write_all(&piece)?;
                        staged.sync_data()
                    });
                if wrote.is_err() {
                    return Err(Stopped::Failed("this desk could not keep them."));
                }
                have += u64::from(len);
            }
        }
        let mut files = Vec::new();
        for (at, file) in item.far_files.iter().enumerate() {
            // An empty file has no piece to fetch, so nothing was written.
            let bytes = match std::fs::read(held_piece(&root, &key, at)) {
                Ok(bytes) => bytes,
                Err(error) if file.size == 0 && error.kind() == std::io::ErrorKind::NotFound => {
                    Vec::new()
                }
                Err(_) => return Err(Stopped::Failed("this desk could not keep them.")),
            };
            if bytes.len() as u64 != file.size {
                return Err(Stopped::Failed(
                    "a file came to another size than the item said.",
                ));
            }
            if sha256(&bytes) != file.sha256 {
                return Err(Stopped::Failed("a file was not what the item said it was."));
            }
            files.push((file.name.clone(), bytes));
        }
        self.land_fetched(item, desk_id, &files)
    }

    /// Receives an item's fetched files into its receiver's received folder
    /// and lets the item in, saying where they are. One that closed or was
    /// paused meanwhile lands nothing.
    fn land_fetched(
        self: &Arc<Self>,
        item: &InboxItem,
        desk_id: &str,
        files: &[(String, Vec<u8>)],
    ) -> Result<(), Stopped> {
        if !self.still_fetching(item, desk_id) {
            return Err(Stopped::NotNow);
        }
        let mut landed = Vec::new();
        for file in files {
            match self.deliver_files(&item.from, &item.to, std::slice::from_ref(file)) {
                Ok(paths) => landed.extend(paths),
                Err(error) => {
                    eprintln!("files fetched from {desk_id} could not be kept: {error}");
                    remove_all(&landed);
                    return Err(Stopped::Failed("this desk could not keep them."));
                }
            }
        }
        let sender = self.participant(&item.from).map_or_else(
            |_| item.from.clone(),
            |persona| crate::session::links::shown(&persona),
        );
        let line = crate::session::files_between::files_line(&sender, &landed);
        let released = self.change_item(&item.to, &item.id, |kept| {
            if !fetching(kept) {
                return false;
            }
            kept.held = false;
            kept.fetching = false;
            kept.files.clear();
            kept.body = if kept.body.is_empty() {
                line
            } else {
                format!("{}\n\n{line}", kept.body)
            };
            moved(kept, InboxState::New, None, None, None);
            true
        });
        self.let_go_of_files(&item.id);
        let Some(released) = released else {
            remove_all(&landed);
            return Err(Stopped::NotNow);
        };
        self.finish_delivery(&released, true);
        Ok(())
    }

    /// Closes an item whose files could not be fetched as dropped, with
    /// why in this desk's words, and lets go of what was fetched for it.
    /// Its desk is owed `dropped`.
    fn fetch_failed(self: &Arc<Self>, item: &InboxItem, desk_id: &str, why: &str) {
        let desk = linked::confirmed_record(&self.log, desk_id)
            .map_or_else(|| desk_id.to_string(), |record| record.shown());
        self.close_item(
            &item.to,
            &item.id,
            InboxOutcome::Dropped,
            Some(format!("Its files could not be fetched from {desk}: {why}")),
        );
        self.let_go_of_files(&item.id);
    }

    /// Lets go of every file held on this desk for the item `id`: kept for
    /// a linked desk to fetch, or fetched from one.
    pub(super) fn let_go_of_files(&self, id: &str) {
        let _writing = lock(&self.fetch_files);
        self.drop_held(&held_key(id));
    }

    /// Messages from `desk_id` are off: what was fetched for its items is
    /// let go of, and each fetch starts over once they are on again.
    pub(in crate::session) fn stop_fetches(&self, desk_id: &str) {
        for persona in crate::room::roster(&self.log) {
            for item in kept::of(&self.log, &persona.id) {
                if from_desk(&item, desk_id) && fetching(&item) {
                    self.let_go_of_files(&item.id);
                }
            }
        }
    }

    /// The person stopped two teammates: an item between them that was let
    /// in and waits on its files goes with the stop, as one held for its
    /// card does, closed as dropped in the person's words, and what was
    /// fetched for it is let go of. Its desk is owed `dropped`.
    pub(in crate::session) fn stop_pair_fetches(&self, a: &str, b: &str) {
        for (from, to) in [(a, b), (b, a)] {
            if linked::is_linked(to) {
                continue;
            }
            for item in kept::of(&self.log, to) {
                if item.from != from || !fetching(&item) {
                    continue;
                }
                self.close_item(
                    to,
                    &item.id,
                    InboxOutcome::Dropped,
                    Some(crate::session::peers::STOPPED_BY_THE_PERSON.to_string()),
                );
                self.let_go_of_files(&item.id);
                if let (Some((desk, _)), Some(room)) = (linked::split(from), self.this()) {
                    room.forward_to(desk);
                }
            }
        }
    }

    /// A linked item with files, let in: it stays held and unseen while
    /// they are fetched (`fetching`), and its desk is owed `fetching`.
    pub(super) fn let_in_to_fetch(self: &Arc<Self>, item: &InboxItem) -> bool {
        let changed = self
            .change_item(&item.to, &item.id, |kept| {
                if !kept.held || kept.fetching || kept.state == InboxState::Closed {
                    return false;
                }
                kept.fetching = true;
                kept.let_in_by_always = false;
                true
            })
            .is_some();
        if let Some((desk, _)) = linked::split(&item.from) {
            self.forward_to(desk);
        }
        changed
    }
}

/// Whether an item was let in and waits on its files.
fn fetching(item: &InboxItem) -> bool {
    item.fetching && item.held && item.state != InboxState::Closed
}

/// Removes files landed for an item that is not let in after all.
fn remove_all(paths: &[std::path::PathBuf]) {
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}
