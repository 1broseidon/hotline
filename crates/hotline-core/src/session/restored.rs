//! A desk held after restoring a file it did not make (`backup::held`).
//!
//! The desk does things unasked as it opens and as its clocks tick: it
//! wakes a teammate for an inbox item no turn was offered, hands on a
//! delivery nobody read and what came back to a job, drives queued exchanges
//! between teammates, offers what was set aside, fires schedules, hands an
//! expired card's answer to its teammate, sends a stale chapter to a model
//! for its closing note, offers a teammate what it set aside after a turn,
//! sends the outbox for a linked desk and takes in what is fetching from
//! one, deletes a saved login when a sign-in card's hour is up, shows linked
//! desks its teammates, takes what a linked desk sends, and fetches link
//! previews. Each reads the restored streams, so each is
//! held: it returns early while the desk is held, and runs once when the
//! person lets the teammates work. A message the person sends a teammate
//! runs that turn as ever; only what starts by itself waits.

use super::{Room, now_ms};
use std::sync::Arc;

impl Room {
    /// Whether what a restored file brought may not start a turn by itself.
    pub(crate) fn held_after_restore(&self) -> bool {
        self.log.move_blocked()
            || crate::backup::held(self.log.root())
            || crate::remote::home_pending(self.log.root())
    }

    /// The person lets the held teammates work: the hold goes, and what the
    /// desk would have done unasked at its start runs now, once.
    pub(crate) async fn let_them_work(self: &Arc<Self>) -> Result<(), String> {
        if !crate::backup::release(self.log.root())? {
            return Ok(());
        }
        self.schedule_changed.notify_one();
        self.resume_job_deliveries().await;
        self.recover_exchanges().await;
        self.expire_stale_asks(now_ms());
        // A turn the person started while held left its pick-up armed.
        for persona in crate::room::roster(&self.log) {
            self.arm_pick_up(&persona.id);
        }
        // What waits to cross a link, and what is fetching from one.
        for record in crate::linked::records(&self.log) {
            if self.links.is_open(&record.desk_id) {
                self.forward_to(&record.desk_id);
            }
        }
        Ok(())
    }
}
