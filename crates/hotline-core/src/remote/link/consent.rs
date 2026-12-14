//! Short-lived permission measured by both clocks on the receiving desk.
//! A system can suspend its monotonic clock while asleep. A wall clock
//! adjustment must not extend an approval either. Never trust peer time.
use std::time::{Duration, SystemTime};
use tokio::time::Instant;

#[derive(Clone, Copy)]
pub(super) struct ConsentWindow {
    pub(super) started: Instant,
    wall: SystemTime,
    limit: Duration,
}

impl ConsentWindow {
    pub(super) fn new(limit: Duration) -> Self {
        Self {
            started: Instant::now(),
            wall: SystemTime::now(),
            limit,
        }
    }

    fn remaining(self) -> Duration {
        let Ok(wall) = self.wall.elapsed() else {
            return Duration::ZERO;
        };
        self.limit.saturating_sub(wall.max(self.started.elapsed()))
    }

    pub(super) fn expired(self) -> bool {
        self.remaining().is_zero()
    }

    /// Refresh an unanswered card soon after a wake, even if no other
    /// events arrive. The actual decision always checks again.
    pub(super) async fn wait(self) {
        loop {
            let left = self.remaining();
            if left.is_zero() {
                return;
            }
            tokio::time::sleep(left.min(Duration::from_secs(1))).await;
        }
    }

    #[cfg(test)]
    pub(super) fn simulate_sleep(&mut self) {
        self.wall -= Duration::from_mins(15);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn either_clock_can_end_an_approval_and_neither_can_extend_it() {
        let mut open = ConsentWindow::new(Duration::from_secs(60));
        assert!(!open.expired());
        let mut asleep = open;
        asleep.simulate_sleep();
        assert!(asleep.expired());
        asleep.wait().await;
        let mut reversed = open;
        reversed.wall += Duration::from_mins(1);
        assert!(reversed.expired());
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(open.expired());
        open.wall = SystemTime::now();
        assert!(open.expired());
    }
}
