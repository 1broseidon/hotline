//! How long a desk that could not be reached waits before it is dialled
//! again: a paired desk's owner session (`client.rs`) and a linked desk's
//! channel (`link.rs`) both keep to it.
//!
//! The first tries come quickly, half a second and then twice as long each
//! time, up to thirty seconds, so a desk that only restarted is back at
//! once. A desk still away after five minutes is likely gone for a while (a
//! server switched off, a tunnel closed): it is dialled every five minutes
//! from then on, never given up on, so one that comes back reconnects by
//! itself. Each wait is jittered by a fifth either way, so desks and windows
//! that lost the same server do not all dial it at the same moment. A
//! connection that stood ten seconds starts the schedule over when it closes;
//! one that drops at once keeps its place in it. A linked desk dialled back
//! where it said opens and closes its channels, and says where, at will, so
//! on that side only a channel that stood five minutes starts it over, and
//! nothing it says does (security review R2).
use std::time::Duration;
// Tokio's clock, so a test can pause it and walk the schedule at once.
use tokio::time::Instant;

/// The first wait after a failed dial.
pub(super) const FIRST: Duration = Duration::from_millis(500);
/// The longest wait while the desk has been away only a little while.
pub(super) const FAST_MOST: Duration = Duration::from_secs(30);
/// How long a desk fails continuously before it is dialled slowly.
pub(super) const SETTLE_AFTER: Duration = Duration::from_mins(5);
/// The wait once it has settled.
pub(super) const SLOW: Duration = Duration::from_mins(5);
/// How long a connection must stand before its closing starts the schedule
/// over: one that opens and drops at once is a desk failing, not returning.
pub(super) const STOOD: Duration = Duration::from_secs(10);

/// How long after a failed dial an owner session dials again when it hears
/// that desk ([`heard`]). A linked desk opens and closes its channels at
/// will, so hearing it never has it dialled more often than this.
pub(super) const HEARD_AFTER: Duration = Duration::from_secs(10);

/// Desk ids said to whoever in this process waits to dial them.
type Said = tokio::sync::broadcast::Sender<String>;

/// The desks this process has just reached, by id: an owner session that
/// opened says so here, and a link dialer waiting out its slow cadence to
/// the same desk dials now instead (security review L5). Only a wait is cut
/// short; nothing is dialled that was not going to be.
fn reached_desks() -> &'static Said {
    static REACHED: std::sync::OnceLock<Said> = std::sync::OnceLock::new();
    REACHED.get_or_init(|| tokio::sync::broadcast::channel(16).0)
}

/// The desks whose link to this one has just opened, whichever dialled it:
/// the other way round from [`reached_desks`], for the owner session. The
/// link dialers never hear it (R2), but an owner session it wakes that opens
/// wakes them ([`reached`]), so a desk that keeps opening its link and hanging
/// up has itself dialled about every [`HEARD_AFTER`], and never oftener.
fn heard_desks() -> &'static Said {
    static HEARD: std::sync::OnceLock<Said> = std::sync::OnceLock::new();
    HEARD.get_or_init(|| tokio::sync::broadcast::channel(16).0)
}

/// An owner session reached `desk_id`.
pub(super) fn reached(desk_id: &str) {
    let _ = reached_desks().send(desk_id.to_string());
}

/// The link to `desk_id` opened.
pub(super) fn heard(desk_id: &str) {
    let _ = heard_desks().send(desk_id.to_string());
}

/// Ends when `desk_id` is said; never, if nothing can say so.
async fn said(said: &mut tokio::sync::broadcast::Receiver<String>, desk_id: &str) {
    loop {
        match said.recv().await {
            Ok(id) if id == desk_id => return,
            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                return std::future::pending().await;
            }
        }
    }
}

/// Whoever waits to dial `desk_id`: [`Self::reached`] ends when another
/// session reaches it. Taken before the wait, so a reach during it counts.
pub(super) struct Reach(tokio::sync::broadcast::Receiver<String>);

impl Reach {
    pub(super) fn watch() -> Self {
        Self(reached_desks().subscribe())
    }

    pub(super) async fn reached(&mut self, desk_id: &str) {
        said(&mut self.0, desk_id).await;
    }
}

/// An owner session waiting to dial `desk_id`: [`Self::heard`] ends when its
/// link opens. Taken before the dial, so one that opens during it counts.
pub(super) struct Heard(tokio::sync::broadcast::Receiver<String>);

impl Heard {
    pub(super) fn watch() -> Self {
        Self(heard_desks().subscribe())
    }

    pub(super) async fn heard(&mut self, desk_id: &str) {
        said(&mut self.0, desk_id).await;
    }
}

/// How one dial of [`keep_dialing`] ended.
pub(super) enum Dialled {
    /// The dialer is done: the link ended, or nothing is left to dial.
    Stop,
    /// It opened, and closed after standing this long.
    Stood(Duration),
    /// As [`Self::Stood`], on the desk that dials a linked desk back where
    /// that desk said: the schedule starts over only after a channel that
    /// stood [`SETTLE_AFTER`].
    StoodBack(Duration),
    /// It failed.
    Failed,
    /// There was nothing to dial, and something changed that may give it
    /// somewhere: it looks again at once, keeping its place in the schedule.
    Waited,
    /// The other desk answered, and is under the version floor (task-606):
    /// it is dialled again only on the slow schedule, never the fast one,
    /// so it is heard of once it is updated.
    Outdated,
}

/// Dials `desk_id` with `dial` for as long as it says to go on, waiting out
/// the schedule between dials. A wait ends early when an owner session
/// reaches the same desk, counting one that did so while the dial before it
/// was still failing (a dial to a down desk can take half a minute to fail).
pub(super) async fn keep_dialing<F>(
    desk_id: &str,
    cancel: &tokio_util::sync::CancellationToken,
    mut dial: impl FnMut() -> F,
) where
    F: Future<Output = Dialled>,
{
    let mut backoff = Backoff::default();
    loop {
        // Taken before the dial, so a reach while it is in flight counts.
        let mut reach = Reach::watch();
        let dialled = dial().await;
        let outdated = matches!(dialled, Dialled::Outdated);
        match dialled {
            Dialled::Stop => return,
            // One that stood a while starts the backoff over; one closed at
            // once is a desk refusing, and waits longer. A reach while it
            // stood is old news: only one after it closed counts.
            Dialled::Stood(open_for) => {
                backoff.closed_after(open_for);
                reach = Reach::watch();
            }
            Dialled::StoodBack(open_for) => {
                backoff.closed_after_standing(open_for, SETTLE_AFTER);
                reach = Reach::watch();
            }
            Dialled::Failed | Dialled::Outdated => {}
            // Never the schedule over: the other desk says nowhere, then
            // somewhere, as often as it likes.
            Dialled::Waited => continue,
        }
        let wait = if outdated {
            Backoff::outdated()
        } else {
            backoff.failed()
        };
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
            () = reach.reached(desk_id) => {}
        }
    }
}

/// The first wait after a member desk refused this desk's member key with
/// no removal (`OpenError::NotAdmitted`).
pub(super) const REFUSED_FIRST: Duration = Duration::from_secs(2);
/// The longest wait between two dials of such a desk at first.
pub(super) const REFUSED_MOST: Duration = Duration::from_mins(1);
/// How many refusals in a row, about twelve minutes of them, before the
/// desk is taken to refuse for a while and dialled slowly.
pub(super) const REFUSED_SETTLE_AFTER: u32 = 16;
/// The wait once it has settled.
pub(super) const REFUSED_SLOW: Duration = Duration::from_mins(5);

/// A member desk's refusals of this desk's member key in a row: it may not
/// have heard of the admission yet, which reaches it when a desk that has
/// syncs with it. It is dialled again two seconds on, then twice as long
/// each time, up to a minute; after [`REFUSED_SETTLE_AFTER`] refusals every
/// five minutes, never given up on. Each wait is jittered a fifth either
/// way, and a dial that is not refused starts the count over.
#[derive(Debug, Default)]
pub(super) struct Refusals {
    tries: u32,
}

impl Refusals {
    /// Refused now: how long to wait before the next dial.
    pub(super) fn refused(&mut self) -> Duration {
        let roll = f64::from(uuid::Uuid::new_v4().as_bytes()[0]) / 255.0;
        self.refused_at(roll)
    }

    /// [`Self::refused`], `roll` (0 to 1) placing it in the jitter.
    pub(super) fn refused_at(&mut self, roll: f64) -> Duration {
        let planned = if self.tries >= REFUSED_SETTLE_AFTER {
            REFUSED_SLOW
        } else {
            REFUSED_FIRST
                .saturating_mul(1u32 << self.tries.min(10))
                .min(REFUSED_MOST)
        };
        self.tries = self.tries.saturating_add(1);
        jitter(planned, roll)
    }
}

/// Applies ±20% jitter so reconnects across desks and windows do not synchronize.
fn jitter(duration: Duration, roll: f64) -> Duration {
    duration.mul_f64(0.8 + 0.4 * roll.clamp(0.0, 1.0))
}

/// Exponential retry wait starting at `first`, capped at `max`, jittered ±20%.
pub fn jittered_retry(tries: u32, first: Duration, max: Duration) -> Duration {
    let roll = f64::from(uuid::Uuid::new_v4().as_bytes()[0]) / 255.0;
    jitter(first.saturating_mul(1u32 << tries.min(10)).min(max), roll)
}

/// One desk's schedule of dials, from its first failure until a dial opens.
#[derive(Debug, Default)]
pub(super) struct Backoff {
    tries: u32,
    failing_since: Option<Instant>,
}

impl Backoff {
    /// How long to wait before looking at a desk under the version floor
    /// again: the slow wait, jittered, whatever the schedule.
    pub(super) fn outdated() -> Duration {
        let roll = f64::from(uuid::Uuid::new_v4().as_bytes()[0]) / 255.0;
        jitter(SLOW, roll)
    }

    /// A dial failed now: how long to wait before the next, at a random
    /// point of the jitter.
    pub(super) fn failed(&mut self) -> Duration {
        let roll = f64::from(uuid::Uuid::new_v4().as_bytes()[0]) / 255.0;
        self.failed_at(Instant::now(), roll)
    }

    /// A dial failed at `now`: how long to wait before the next, `roll`
    /// (0 to 1) placing it in the jitter, a fifth either side of the plan.
    pub(super) fn failed_at(&mut self, now: Instant, roll: f64) -> Duration {
        let since = *self.failing_since.get_or_insert(now);
        let planned = if now.saturating_duration_since(since) >= SETTLE_AFTER {
            SLOW
        } else {
            FIRST
                .saturating_mul(1u32 << self.tries.min(10))
                .min(FAST_MOST)
        };
        self.tries = self.tries.saturating_add(1);
        jitter(planned, roll)
    }

    /// Whether the desk has been away long enough to be dialled slowly.
    #[cfg(test)]
    fn settled(&self, now: Instant) -> bool {
        self.failing_since
            .is_some_and(|since| now.saturating_duration_since(since) >= SETTLE_AFTER)
    }

    /// A connection that was open for `open_for` closed: if it stood longer
    /// than [`STOOD`], the next failure starts the schedule over. One that
    /// said hello and dropped at once keeps the schedule where it was, or a
    /// desk doing that would be dialled twice a second for ever.
    pub(super) fn closed_after(&mut self, open_for: Duration) {
        self.closed_after_standing(open_for, STOOD);
    }

    /// [`Self::closed_after`], for a connection that must stand longer than
    /// `needed` to start the schedule over.
    pub(super) fn closed_after_standing(&mut self, open_for: Duration, needed: Duration) {
        if open_for > needed {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_desk_that_refused_is_dialled_from_two_seconds_to_a_minute_then_every_five() {
        let mut refusals = Refusals::default();
        let secs: Vec<f64> = (0..REFUSED_SETTLE_AFTER)
            .map(|_| refusals.refused_at(0.5).as_secs_f64())
            .collect();
        assert_eq!(&secs[..7], &[2.0, 4.0, 8.0, 16.0, 32.0, 60.0, 60.0]);
        assert!(secs[5..].iter().all(|wait| *wait == 60.0));
        // About twelve minutes of refusals, then every five minutes.
        let refusing: f64 = secs.iter().sum();
        assert!((600.0..900.0).contains(&refusing), "{refusing}");
        for _ in 0..100 {
            assert_eq!(refusals.refused_at(0.5), REFUSED_SLOW);
        }
        // A fifth either way, never outside it.
        let mut fresh = Refusals::default();
        assert_eq!(fresh.refused_at(0.0), Duration::from_millis(1600));
        assert_eq!(refusals.refused_at(7.0), Duration::from_secs(360));
        assert_eq!(refusals.refused_at(0.0), Duration::from_secs(240));
    }

    /// Walks the schedule on a paused clock, failing at once each time:
    /// every wait, and the clock when it was planned.
    fn walk(
        backoff: &mut Backoff,
        start: Instant,
        roll: f64,
        for_: Duration,
    ) -> Vec<(Duration, Duration)> {
        let mut now = start;
        let mut waits = Vec::new();
        while now.saturating_duration_since(start) < for_ {
            let wait = backoff.failed_at(now, roll);
            waits.push((now.saturating_duration_since(start), wait));
            now += wait;
        }
        waits
    }

    #[tokio::test(start_paused = true)]
    async fn quick_at_first_then_every_thirty_seconds_then_every_five_minutes_after_five_minutes_away()
     {
        let start = Instant::now();
        let mut backoff = Backoff::default();
        let waits = walk(&mut backoff, start, 0.5, Duration::from_hours(1));
        let secs: Vec<f64> = waits.iter().map(|(_, wait)| wait.as_secs_f64()).collect();
        // Doubling from half a second to thirty.
        assert_eq!(&secs[..8], &[0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 30.0, 30.0]);
        // Thirty seconds apart until the desk has been away five minutes...
        let fast: Vec<_> = waits.iter().filter(|(at, _)| *at < SETTLE_AFTER).collect();
        assert!(fast.iter().all(|(_, wait)| *wait <= FAST_MOST));
        assert_eq!(fast.len(), 15, "{waits:?}");
        // ...then five minutes apart, for as long as it stays away.
        let slow: Vec<_> = waits.iter().filter(|(at, _)| *at >= SETTLE_AFTER).collect();
        assert!(slow.iter().all(|(_, wait)| *wait == SLOW), "{slow:?}");
        // An hour away is 26 dials, not the 120 of a dial every thirty seconds.
        assert_eq!(waits.len(), 26);
        assert!(backoff.settled(start + Duration::from_hours(1)));
    }

    #[tokio::test(start_paused = true)]
    async fn each_wait_is_jittered_a_fifth_either_way_and_never_stops() {
        let start = Instant::now();
        for roll in [0.0, 0.25, 1.0] {
            let mut backoff = Backoff::default();
            let waits = walk(&mut backoff, start, roll, Duration::from_hours(24));
            let (first, last) = (waits[0].1, waits.last().unwrap().1);
            assert_eq!(first, FIRST.mul_f64(0.8 + 0.4 * roll));
            assert_eq!(last, SLOW.mul_f64(0.8 + 0.4 * roll));
            // Never more than six minutes between two dials, a day on.
            assert!(
                waits
                    .iter()
                    .all(|(_, wait)| *wait <= Duration::from_mins(6))
            );
        }
        // A roll from outside the range stays inside the jitter.
        assert_eq!(Backoff::default().failed_at(start, 7.0), FIRST.mul_f64(1.2));
        // The real roll lands between the two ends.
        let wait = Backoff::default().failed();
        assert!(
            wait >= FIRST.mul_f64(0.8) && wait <= FIRST.mul_f64(1.2),
            "{wait:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_dial_that_opens_starts_it_over() {
        let start = Instant::now();
        let mut backoff = Backoff::default();
        walk(&mut backoff, start, 0.5, Duration::from_mins(20));
        let now = start + Duration::from_mins(20);
        assert!(backoff.settled(now));
        assert_eq!(backoff.failed_at(now, 0.5), SLOW);
        // Open for a moment and closed again: still slow.
        backoff.closed_after(Duration::from_secs(1));
        assert!(backoff.settled(now));
        assert_eq!(backoff.failed_at(now, 0.5), SLOW);
        backoff.closed_after(STOOD);
        assert!(backoff.settled(now));
        // Stood longer than that: over from the start.
        backoff.closed_after(STOOD + Duration::from_millis(1));
        assert!(!backoff.settled(now));
        assert_eq!(backoff.failed_at(now, 0.5), FIRST);
        assert_eq!(backoff.failed_at(now + FIRST, 0.5), FIRST * 2);
    }

    /// Security review L2: a desk that says hello and drops at once each
    /// time is dialled on the same schedule as one that never answers, not
    /// twice a second.
    #[tokio::test(start_paused = true)]
    async fn a_desk_that_opens_and_drops_at_once_is_dialled_no_faster_than_one_that_never_answers()
    {
        let start = tokio::time::Instant::now();
        let mut backoff = Backoff::default();
        let mut dials = 0;
        while start.elapsed() < Duration::from_hours(1) {
            dials += 1;
            // It opens, says hello, and is gone a second later.
            tokio::time::advance(Duration::from_secs(1)).await;
            backoff.closed_after(Duration::from_secs(1));
            let wait = backoff.failed_at(tokio::time::Instant::now(), 0.5);
            tokio::time::advance(wait).await;
        }
        assert!(dials <= 26, "{dials} dials in an hour");
        assert!(backoff.settled(tokio::time::Instant::now()));
    }

    /// Security review R2: a linked desk this one dials back where it said,
    /// which for an hour opens a channel to this desk, says where it can be
    /// dialled (somewhere, then nowhere, in turn) and closes the channel
    /// again, every second; and the same with channels that stand eleven
    /// seconds of every twelve, past [`STOOD`]. Neither holds the dial back
    /// on the fast schedule: it is dialled no faster than a desk that never
    /// answers.
    #[tokio::test(start_paused = true)]
    async fn a_peer_cycling_reach_and_channels_cannot_hold_dial_back_on_the_fast_schedule() {
        use std::sync::{Arc, Mutex};
        for (every, open) in [
            (Duration::from_secs(1), Duration::from_millis(500)),
            (Duration::from_secs(12), Duration::from_secs(11)),
        ] {
            let cancel = tokio_util::sync::CancellationToken::new();
            let start = Instant::now();
            let dials = Arc::new(Mutex::new(0u32));
            let dialer = tokio::spawn({
                let (cancel, dials) = (cancel.clone(), dials.clone());
                async move {
                    keep_dialing("a-cycling-desk", &cancel, || {
                        let dials = dials.clone();
                        async move {
                            // Where the peer is in its cycle, as the real
                            // dialer would find it (`link.rs`, `dial`).
                            let at = start.elapsed();
                            let cycle = at.as_nanos() / every.as_nanos();
                            let into = at.saturating_sub(every * u32::try_from(cycle).unwrap());
                            let next = start + every * u32::try_from(cycle + 1).unwrap();
                            // Its channel is open: this side waits for it to close.
                            if into < open {
                                let since = Instant::now();
                                tokio::time::sleep(open.saturating_sub(into)).await;
                                return Dialled::StoodBack(since.elapsed());
                            }
                            // It said nowhere this time: this side waits until
                            // it says something again.
                            if cycle.is_multiple_of(2) {
                                tokio::time::sleep_until(next).await;
                                return Dialled::Waited;
                            }
                            // Somewhere: dialled back there, and it fails.
                            *dials.lock().unwrap() += 1;
                            Dialled::Failed
                        }
                    })
                    .await;
                }
            });
            tokio::time::sleep(Duration::from_hours(1)).await;
            cancel.cancel();
            dialer.await.unwrap();
            let dials = *dials.lock().unwrap();
            assert!(
                dials <= 40,
                "{dials} dial-backs in an hour, channels open {open:?} of every {every:?}"
            );
        }
    }

    /// The version floor (task-606): a linked desk that answers every dial
    /// as one on 0.52 or older is dialled no faster than every four minutes,
    /// from its first answer on: never on the fast schedule.
    #[tokio::test(start_paused = true)]
    async fn a_desk_under_the_floor_is_dialled_only_on_the_slow_schedule() {
        use std::sync::{Arc, Mutex};
        let cancel = tokio_util::sync::CancellationToken::new();
        let start = Instant::now();
        let dials: Arc<Mutex<Vec<Duration>>> = Arc::default();
        let dialer = tokio::spawn({
            let (cancel, dials) = (cancel.clone(), dials.clone());
            async move {
                keep_dialing("an-older-desk", &cancel, || {
                    dials.lock().unwrap().push(start.elapsed());
                    async { Dialled::Outdated }
                })
                .await;
            }
        });
        tokio::time::sleep(Duration::from_hours(1)).await;
        cancel.cancel();
        dialer.await.unwrap();
        let dials = dials.lock().unwrap();
        assert!(dials.len() <= 16, "{} dials in an hour", dials.len());
        assert!(dials.len() >= 10, "{} dials in an hour", dials.len());
        for pair in dials.windows(2) {
            assert!(
                pair[1].saturating_sub(pair[0]) >= SLOW.mul_f64(0.8),
                "{dials:?}"
            );
        }
    }

    /// Security review L5: a link dialer waiting out five minutes dials as
    /// soon as an owner session reaches the same desk; another desk's reach
    /// does not wake it.
    #[tokio::test(start_paused = true)]
    async fn a_wait_ends_when_an_owner_session_reaches_that_desk() {
        let mut reach = Reach::watch();
        let start = tokio::time::Instant::now();
        let waiting = tokio::spawn(async move {
            tokio::select! {
                () = tokio::time::sleep(SLOW) => false,
                () = reach.reached("grizzly") => true,
            }
        });
        tokio::time::advance(Duration::from_secs(60)).await;
        reached("attic");
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(!waiting.is_finished());
        reached("grizzly");
        assert!(waiting.await.unwrap(), "woken by the reach, not the timer");
        assert!(start.elapsed() < SLOW);
    }

    /// Review N1: a link to a desk long down, whose dial takes twenty seconds
    /// to fail. The owner session reaches the desk ten seconds into that
    /// dial: the link dials again as soon as its dial has failed, not after
    /// its five-minute wait.
    #[tokio::test(start_paused = true)]
    async fn an_owner_session_that_reaches_the_desk_while_the_links_dial_is_failing_has_it_dial_again_at_once()
     {
        use std::sync::{Arc, Mutex};
        let cancel = tokio_util::sync::CancellationToken::new();
        let start = Instant::now();
        let dials: Arc<Mutex<Vec<Duration>>> = Arc::default();
        let seen = dials.clone();
        let dialer = tokio::spawn({
            let cancel = cancel.clone();
            async move {
                keep_dialing("grizzly", &cancel, || {
                    seen.lock().unwrap().push(start.elapsed());
                    async {
                        tokio::time::sleep(Duration::from_secs(20)).await;
                        Dialled::Failed
                    }
                })
                .await;
            }
        });
        // Away an hour: well into the five-minute cadence.
        tokio::time::sleep(Duration::from_hours(1)).await;
        let before = dials.lock().unwrap().len();
        // The next dial starts, and ten seconds into it the owner session opens.
        while dials.lock().unwrap().len() == before {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let in_flight = *dials.lock().unwrap().last().unwrap();
        tokio::time::sleep_until(start + in_flight + Duration::from_secs(10)).await;
        reached("grizzly");
        // It fails at twenty seconds, and the next dial follows at once.
        tokio::time::sleep_until(start + in_flight + Duration::from_secs(21)).await;
        let after = *dials.lock().unwrap().last().unwrap();
        assert_eq!(
            after.saturating_sub(in_flight),
            Duration::from_secs(20),
            "the next dial follows the failed one at once (started {:?} after it)",
            after.saturating_sub(in_flight)
        );
        cancel.cancel();
        dialer.await.unwrap();
    }
}
