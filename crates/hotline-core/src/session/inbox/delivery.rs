//! Persists and hands off a new colleague item after its caller checks admission.
//!
//! An item for a teammate on a linked desk, whichever way it was made (a
//! `send`, an answer, the result of work), is kept here as this desk's own
//! sent item, waiting for that desk, and the link carries it from there
//! (`inbox/across.rs`): it is never woken, counted as arrived or held for a
//! card on this desk. Its files are kept here beside it for that desk to
//! fetch once it is let in there (`inbox/fetch.rs`); one from a linked desk
//! with files, let in, waits unseen while they are fetched.

use super::held::{Landed, held_key};
use super::{Room, moved};
use crate::contract::{InboxItem, InboxState, TranscriptEvent};
use crate::paths::thread_key;
use std::sync::Arc;
use tokio::sync::oneshot;

pub(super) enum Delivery<'a> {
    Send(&'a [(String, Vec<u8>)]),
    Hold {
        files: &'a [(String, Vec<u8>)],
        prompted: Option<String>,
    },
    /// The exchange already counted a work result; a plain answer counts here.
    Reply {
        count: bool,
    },
    /// The operator's Loop in has its own transcript line, not a sent row.
    LoopIn,
    /// For a teammate on a linked desk: kept here until that desk answers,
    /// and counted on the pair's brake unless what it answers was; its
    /// files kept here for that desk to fetch.
    Out {
        count: bool,
        files: &'a [(String, Vec<u8>)],
    },
    /// From a linked desk, with files, let in at once by an Always: held,
    /// unseen, while its files are fetched; counted and woken once they are.
    Fetch,
}

impl Room {
    /// Keeps the item once, before counting, waking or raising its card. A
    /// held send returns a wait; settling it edits that same item in place.
    pub(super) fn deliver(
        self: &Arc<Self>,
        item: &mut InboxItem,
        via: Delivery<'_>,
    ) -> Result<Option<oneshot::Receiver<Landed>>, String> {
        // Whatever made it, an item for a linked desk goes out by the link.
        let via = if crate::linked::is_linked(&item.to) {
            match via {
                Delivery::Out { count, files } => Delivery::Out { count, files },
                Delivery::Reply { count } => Delivery::Out { count, files: &[] },
                Delivery::Send(_) | Delivery::Hold { .. } | Delivery::LoopIn | Delivery::Fetch => {
                    return Err("An item for a linked desk goes out by the link.".into());
                }
            }
        } else {
            via
        };
        if matches!(via, Delivery::Out { .. }) {
            self.going_out(item)?;
        }
        match &via {
            Delivery::Send(files) => self.with_files(item, files)?,
            Delivery::Hold { files, .. } => {
                item.held = true;
                // One from a linked desk names its files, and holds none here.
                if !files.is_empty() {
                    item.files = self.hold(&held_key(&item.id), files)?;
                    item.files_bytes = files.iter().map(|(_, bytes)| bytes.len() as u64).sum();
                }
            }
            Delivery::Out { files, .. } if !files.is_empty() => {
                item.files = self.hold(&held_key(&item.id), files)?;
                item.far_files = super::fetch::sums(files);
            }
            Delivery::Fetch => {
                item.held = true;
                item.fetching = true;
                item.let_in_by_always = true;
            }
            Delivery::Reply { .. } | Delivery::LoopIn | Delivery::Out { .. } => {}
        }
        if !item.held && item.crossing.is_none() {
            moved(item, InboxState::New, None, None, None);
            item.sender_told = 1;
        }
        self.keep_item(item)?;

        // A send wakes before writing its row; an answer writes the row first.
        let (wait, sent_row, land_after_row) = match via {
            Delivery::Send(_) => {
                self.finish_delivery(item, true);
                (None, true, None)
            }
            Delivery::Hold { prompted, .. } => {
                (Some(self.await_consent(item.clone(), prompted)), true, None)
            }
            Delivery::Reply { count } => (None, true, Some(count)),
            Delivery::LoopIn => (None, false, Some(true)),
            // Counted on the pair's brake as it is sent, as an item here is
            // as it lands; never woken here.
            Delivery::Out { count, .. } => {
                if count && let Some(key) = thread_key(&item.from, &item.to) {
                    self.count_wake(&key, &item.from, &item.to);
                }
                self.forward_linked(item);
                (None, true, None)
            }
            // Its desk is owed `fetching`, and the fetch runs on that desk's
            // task, once this delivery has been answered.
            Delivery::Fetch => {
                if let Some((desk, _)) = crate::linked::split(&item.from) {
                    self.forward_to(desk);
                }
                (None, true, None)
            }
        };
        // A linked desk's teammate has no thread here to write a row in.
        if sent_row && !crate::linked::is_linked(&item.from) {
            self.threads().write(
                &item.from_thread,
                &item.from,
                &TranscriptEvent::InboxSent {
                    id: format!("inbox-sent:{}", item.id),
                    ts: item.ts,
                    item: item.id.clone(),
                    to: item.to.clone(),
                    title: item.title.clone(),
                },
            );
        }
        if let Some(count) = land_after_row {
            self.finish_delivery(item, count);
        }
        Ok(wait)
    }

    /// Counts and wakes only once an item is visible, including after consent.
    pub(super) fn finish_delivery(self: &Arc<Self>, item: &InboxItem, count: bool) {
        if count && let Some(key) = thread_key(&item.from, &item.to) {
            self.count_wake(&key, &item.from, &item.to);
        }
        self.arrived(item);
    }
}
