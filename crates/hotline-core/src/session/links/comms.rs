//! Space-wide cross-desk communications switch (Q1).
//!
//! Replaces per-link `paused` / `asked_at` / `declined_at` and the bilateral
//! `federation.ask_comms` card state machine with the single Space-wide
//! `comms` setting (default `true`), while still honoring `held_after_restore`
//! and an older Beta 5–8 peer advertising `LinkSide::Off` during upgrades.

use super::Room;
use crate::contract::{LinkSide, LinkedDelivery};
use crate::linked::{self, CallError, Record};
use serde_json::{Value, json};

/// Which side has cross-desk communications off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::session) enum Shut {
    /// This Space's `comms` switch is off.
    Here,
    /// The other desk said its side is off.
    There,
}

impl Room {
    /// Single Space-wide `comms` setting (from `SpaceSnapshot` if present,
    /// else v1 `members`, defaulting to `true`). Corrupt state fails closed.
    pub(crate) fn space_comms_on(&self) -> bool {
        let verify = &crate::remote::members::verify;
        match crate::members::load_snapshot(&self.log, verify) {
            Ok(Some(snap)) => return snap.comms,
            Ok(None) => {}
            Err(_) => return false,
        }
        match crate::members::members(&self.log, verify) {
            Ok(Some(members)) => members.comms,
            Ok(None) => true,
            Err(_) => false,
        }
    }

    /// Whether the link with `record`'s desk is shut, and by which side.
    pub(in crate::session) fn shut_by(&self, record: &Record) -> Option<Shut> {
        if !self.space_comms_on() {
            return Some(Shut::Here);
        }
        match self.links.theirs(&record.desk_id) {
            None | Some(LinkSide::On) => None,
            Some(LinkSide::Off | LinkSide::Asked | LinkSide::Declined) => Some(Shut::There),
        }
    }

    /// [`Self::shut_by`] for a desk by its id; none for a desk not linked.
    pub(in crate::session) fn comms_shut(&self, desk_id: &str) -> Option<Shut> {
        self.shut_by(&linked::confirmed_record(&self.log, desk_id)?)
    }

    /// This desk's side of the switch, as its roster tells `desk_id`: none
    /// while held after a restore or when `desk_id` is not a confirmed link.
    pub(crate) fn link_side(&self, desk_id: &str) -> Option<LinkSide> {
        if crate::backup::held(self.log.root())
            || linked::confirmed_record(&self.log, desk_id).is_none()
        {
            return None;
        }
        Some(if self.space_comms_on() {
            LinkSide::On
        } else {
            LinkSide::Off
        })
    }

    /// Applies a change to the Space-wide `comms` setting: wakes held items
    /// when turned on; settles cards, stops fetches, and closes unsent mail
    /// when turned off; nudges every link and forwards queued mail.
    pub(crate) async fn apply_space_comms(&self, on: bool) {
        let records = {
            let _door = self.linked_door.lock().await;
            linked::records(&self.log)
        };
        for record in records {
            self.links.nudge(&record.desk_id);
            if on {
                self.linked_wake.notify_waiters();
            } else {
                self.settle_desk_collaboration(&record.desk_id);
                self.stop_fetches(&record.desk_id);
                if record.unconfirmed.is_none() {
                    self.close_unsent(&record, Shut::Here);
                }
            }
            if let Some(room) = self.this() {
                room.forward_to(&record.desk_id);
            }
        }
    }

    /// Every delivery this desk sends over a link goes here: an item, a
    /// receipt, the ask for a piece of a file, the result of a request.
    /// Nothing is sent while `comms` is off here or the peer reports off.
    pub(in crate::session) async fn deliver_over(
        &self,
        desk_id: &str,
        delivery: &LinkedDelivery,
    ) -> Result<Value, CallError> {
        let record = linked::confirmed_record(&self.log, desk_id).ok_or(CallError::Offline)?;
        if self.shut_by(&record).is_some() {
            return Err(CallError::Off);
        }
        self.links
            .call(
                desk_id,
                "federation.deliver",
                json!({ "delivery": delivery }),
            )
            .await
    }
}
