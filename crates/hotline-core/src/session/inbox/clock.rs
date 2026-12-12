//! The inbox's clock: what is set aside is offered again on its own time,
//! and what nobody picks up expires (`docs/design/agent-inbox.md`).
//!
//! - **Offered again.** An item a pick-up offered that is still set aside
//!   (`pick_up.rs`) carries when it is offered next (`offer_again`): an hour
//!   after its first pick-up ([`again_after_first`]), then a day after each
//!   ([`again_every`]). When that time has come and the main conversation is
//!   idle with nothing queued, one quiet pick-up turn offers every item that
//!   is due. A busy conversation is offered it at the clock's first look
//!   once it is idle again: a turn's end never offers an item a pick-up has
//!   offered before. The times are the items' own, so no turn arms the next
//!   and a pick-up's turn still arms nothing.
//! - **Expired.** An item left open (unread, read and unsorted, or `later`)
//!   for [`expire_after`] since it arrived closes by itself as `expired`,
//!   with its receipt; a `taken` one never does. One held for the person's
//!   first-contact card expires the same time after it was sent, and its
//!   card is taken down when nothing else waits on it. Its sender gets one
//!   item back, Hotline's notice (`notice: expired`, a reply to it that
//!   wants nothing and gives the receiver's last reason for later), which
//!   wakes an idle sender quietly as any item does. The receiver is not
//!   woken: it finds the item among its closed ones. A notice that expires
//!   sends none.
//! - **When it looks.** Once when the desk opens ([`Room::inbox_at_start`],
//!   after the room has handed on what it resumes): what expired while the
//!   desk was closed closes first, then each teammate is offered what it set
//!   aside once (the pick-up at start, which also counts as the offer due),
//!   and from then on every [`LOOK_EVERY_MS`]. A look after a gap of more
//!   than three, or the first, is the desk starting or waking, and it has
//!   listened ([`Room::listened`]) once it has looked on for
//!   [`send_margin`] after that.
//!
//! A unit test's room uses shorter times, and a test reads the clock at a
//! time it chooses ([`Room::inbox_due`]).

use super::{Room, kept, moved, now_ms, title_of};
use crate::contract::{InboxItem, InboxNotice, InboxOutcome, InboxState, InboxWants, ThreadId};
use std::sync::Arc;
use std::time::Duration;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// After an item's first pick-up, how long until it is offered again.
const AGAIN_AFTER_FIRST_MS: i64 = if cfg!(test) { 60_000 } else { HOUR_MS };

/// After each later offer, how long until the next.
const AGAIN_EVERY_MS: i64 = if cfg!(test) { 120_000 } else { DAY_MS };

/// How long an item may stay open since it arrived before it expires.
const EXPIRE_AFTER_MS: i64 = if cfg!(test) { 300_000 } else { 3 * DAY_MS };

/// How long after a linked desk said it holds an item for its person's
/// card the sending desk stops waiting to hear what became of it. That
/// desk's own clock closes the item three days after it arrived there and
/// says so by a receipt; this is only for a desk that never comes back, so
/// it is two days longer: a desk asleep or offline when its three days ran
/// out, or whose clock runs behind this one's, has time to say so first.
const HELD_THERE_BACKSTOP_MS: i64 = if cfg!(test) { 500_000 } else { 5 * DAY_MS };

/// How long before its expiry an item waiting for a linked desk stops
/// being sent: longer than a delivery waits for its answer (30 seconds)
/// and the clock's look, so it never lands there as this desk gives up.
const SEND_MARGIN_MS: i64 = if cfg!(test) { 10_000 } else { 5 * 60_000 };

/// How often the clock looks: fine enough for an hour, cheap enough to
/// read every inbox each time.
const LOOK_EVERY_MS: u64 = if cfg!(test) { 1_000 } else { 30_000 };

/// A look longer than this after the last one, or the first, is the desk
/// starting or waking from a sleep: three looks' worth.
const WOKE_AFTER_MS: i64 = 3 * LOOK_EVERY_MS as i64;

/// After an item's first pick-up, how long until it is offered again: an
/// hour.
pub(super) fn again_after_first() -> i64 {
    AGAIN_AFTER_FIRST_MS
}

/// After each later offer, how long until the next: a day.
pub(super) fn again_every() -> i64 {
    AGAIN_EVERY_MS
}

/// How long an item may stay open since it arrived: three days.
pub(in crate::session) fn expire_after() -> i64 {
    EXPIRE_AFTER_MS
}

/// How long after a linked desk said it holds an item for the card there
/// this desk closes its copy, having heard nothing: five days.
pub(in crate::session) fn held_there_backstop() -> i64 {
    HELD_THERE_BACKSTOP_MS
}

/// How long before its expiry an item for a linked desk is last sent: five
/// minutes.
pub(in crate::session) fn send_margin() -> i64 {
    SEND_MARGIN_MS
}

/// A span as a notice says it: "3 days", "1 hour", "45 minutes".
fn span_words(ms: i64) -> String {
    let (count, unit) = if ms >= DAY_MS && ms % DAY_MS == 0 {
        (ms / DAY_MS, "day")
    } else if ms >= HOUR_MS && ms % HOUR_MS == 0 {
        (ms / HOUR_MS, "hour")
    } else if ms >= 60_000 {
        (ms / 60_000, "minute")
    } else {
        (ms / 1_000, "second")
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// When an item arrived: when it was let in (its last `new`), else sent.
pub(in crate::session) fn arrived_at(item: &InboxItem) -> i64 {
    item.receipts
        .iter()
        .rev()
        .find(|receipt| receipt.state == InboxState::New)
        .map_or(item.ts, |receipt| receipt.at)
}

/// Whether an item is open in a way that expires: held for its card, or
/// in the inbox and not taken; never closed.
fn may_expire(item: &InboxItem) -> bool {
    matches!(
        item.state,
        InboxState::New | InboxState::Noticed | InboxState::Seen | InboxState::Later
    ) || (item.held && item.state != InboxState::Closed)
}

/// The last reason the receiver gave for leaving an item for later.
fn last_later_reason(item: &InboxItem) -> Option<String> {
    item.receipts
        .iter()
        .rev()
        .find(|receipt| receipt.state == InboxState::Later)
        .and_then(|receipt| receipt.reason.clone())
        .filter(|reason| !reason.trim().is_empty())
}

impl Room {
    /// The desk has opened and handed on what it resumes: what expired while
    /// it was closed closes, each teammate is offered what it set aside once,
    /// and the clock starts. Once per room.
    pub(in crate::session) fn inbox_at_start(self: &Arc<Self>) {
        if self
            .inbox_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        self.looked(now_ms());
        self.expire_overdue(now_ms());
        self.expire_unsent(now_ms());
        self.look_at_waiting_jobs(now_ms());
        self.pick_up_at_start();
        let room = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(LOOK_EVERY_MS)).await;
                let Some(room) = room.upgrade() else {
                    return;
                };
                if !room.closing() {
                    room.inbox_due(now_ms()).await;
                }
            }
        });
    }

    /// The clock read at `now`: what has expired closes, a job's last run
    /// whose wait is over hears what came of it or ends
    /// (`job_thread/waiting.rs`), and each teammate is offered, in one quiet
    /// turn, what of its set aside has come due.
    pub(in crate::session) async fn inbox_due(self: &Arc<Self>, now: i64) {
        self.looked(now);
        self.inbox_tidy(now, false);
        self.expire_overdue(now);
        self.expire_unsent(now);
        // What waits to cross a link, and what a linked desk is owed, goes
        // whenever its channel is open.
        for record in crate::linked::records(&self.log) {
            if self.links.is_open(&record.desk_id) {
                self.forward_to(&record.desk_id);
            }
        }
        self.look_at_waiting_jobs(now);
        for persona in crate::room::roster(&self.log) {
            self.post_ended_call_inbox(&persona.id);
            self.retry_due_inbox_wakes(&persona.id, now);
            self.offer_again(&persona.id, now).await;
        }
    }

    /// Notes a look at `now`. The first, or one after a gap of more than a
    /// few looks, is the desk starting or waking, and its listening starts
    /// again then. A look at an earlier time than one already made, as a
    /// test's clock and the real one can interleave, notes nothing.
    fn looked(&self, now: i64) {
        use std::sync::atomic::Ordering;
        let last = self.inbox_looked.fetch_max(now, Ordering::SeqCst);
        if now - last > WOKE_AFTER_MS {
            self.inbox_listening.store(now, Ordering::SeqCst);
        }
    }

    /// Whether the desk has been listening at `now` for [`send_margin`]
    /// since it last started or woke: long enough for a linked desk that is
    /// up to have said what became of an item it holds, so this desk's
    /// silence about it means no word came.
    pub(in crate::session) fn listened(&self, now: i64) -> bool {
        now - self
            .inbox_listening
            .load(std::sync::atomic::Ordering::SeqCst)
            >= send_margin()
    }

    /// Closes as `expired` every item open longer than [`expire_after`]
    /// since it arrived, and tells each one's sender with Hotline's notice.
    fn expire_overdue(self: &Arc<Self>, now: i64) {
        let blocked = self.blocked_mail();
        let after = expire_after();
        for persona in crate::room::roster(&self.log) {
            // Every item, held ones too: one held for its card expires.
            for item in kept::of(&self.log, &persona.id) {
                if !may_expire(&item) || arrived_at(&item) + after > now || blocked(&item) {
                    continue;
                }
                // One a linked desk sent, let in, whose files never all came:
                // its clock runs from when it arrived, which may be long
                // before the person let it in.
                let reason = if item.fetching {
                    "It expired before its files had all arrived.".to_string()
                } else if item.held {
                    format!("Not allowed by the person in {}.", span_words(after))
                } else {
                    format!("Not picked up in {}.", span_words(after))
                };
                let expired = self.change_item(&persona.id, &item.id, |kept| {
                    if !may_expire(kept) {
                        return false;
                    }
                    moved(
                        kept,
                        InboxState::Closed,
                        Some(reason),
                        Some(InboxOutcome::Expired),
                        None,
                    );
                    true
                });
                if let Some(expired) = expired.as_ref().filter(|expired| expired.held) {
                    self.held_expired(expired);
                }
                // A notice that expires sends none: no notice of a notice.
                if let Some(expired) = expired
                    && expired.notice.is_none()
                    && let Err(error) = self.notify_expired(&expired, after)
                {
                    eprintln!("an expired item's sender could not be told: {error}");
                }
            }
        }
    }

    /// Hotline's notice to an expired item's sender: an item in its inbox
    /// that answers the one that expired, wants nothing, and is marked as
    /// the desk's (`notice`), from the receiver it is about. It is no
    /// teammate's message, so it counts on no brake.
    fn notify_expired(self: &Arc<Self>, expired: &InboxItem, after: i64) -> Result<(), String> {
        if self.persona(&expired.from).is_err() {
            return Ok(());
        }
        let receiver = self.persona(&expired.to)?;
        let name = self.name_of(&receiver.id);
        // The title and the reason are teammates' words inside Hotline's:
        // quoted, so neither can end its quote and speak as the notice.
        let mut body = if expired.held {
            format!(
                "This is Hotline's notice, not {name}'s words. Your item {} to {name} waited {} for the person to allow it on their card and expired: Hotline closed it unsent, and {name} never saw it.",
                crate::fence::quoted(&expired.title),
                span_words(after)
            )
        } else {
            format!(
                "This is Hotline's notice, not {name}'s words. Your item {} to {name} was not picked up and expired after {}: Hotline closed it unanswered.",
                crate::fence::quoted(&expired.title),
                span_words(after)
            )
        };
        let because = last_later_reason(expired).map_or_else(String::new, |reason| {
            format!(
                " {name}'s last reason for leaving it for later: {}.",
                crate::fence::quoted(&reason)
            )
        });
        // Only an item that wanted something finishes an ask, and so only
        // it gets the turn the person reads (`inbox/asked.rs`).
        let tell = if super::asked::may_finish_ask(expired) {
            format!(
                " You sent it for something the person asked of you: once everything you sent for it is finished, Hotline gives you a turn they read, and you tell them then, in one line, that {name} never picked it up."
            )
        } else {
            " Tell the person only if it is theirs to know.".to_string()
        };
        body.push_str(&because);
        body.push_str(" Nothing more comes of it unless you send it again.");
        body.push_str(&tell);
        let mut notice = super::item(
            &receiver,
            &ThreadId::dm(&receiver.id),
            &expired.from,
            title_of(&format!("Expired: {}", expired.title))?,
            body,
            InboxWants::Nothing,
        );
        notice.notice = Some(InboxNotice::Expired);
        notice.reply_to = Some(expired.id.clone());
        notice.about = self.reply_about(expired);
        moved(&mut notice, InboxState::New, None, None, None);
        notice.sender_told = 1;
        self.keep_item(&notice)?;
        self.arrived(&notice);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_says_a_span_in_the_largest_whole_unit() {
        assert_eq!(span_words(3 * DAY_MS), "3 days");
        assert_eq!(span_words(HOUR_MS), "1 hour");
        assert_eq!(span_words(300_000), "5 minutes");
    }
}
