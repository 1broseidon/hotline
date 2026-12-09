//! The Updates screen's harnesses: where each stands, a check, an update
//! (`driver::acp::updates`). The person's action, on the desk's own
//! authority: a companion seat reaches none of it.

use super::*;
use crate::contract::{HarnessSetup, HarnessUpdate, HarnessUpdates};

impl Room {
    /// Where each harness stands, as last checked. A check six hours old, or
    /// none yet, starts one in the background; this answers at once.
    pub fn harness_updates(self: &Arc<Self>) -> HarnessUpdates {
        if self.harness_updates.due(now_ms()) {
            let room = self.clone();
            tokio::spawn(async move {
                room.harness_updates_check().await;
            });
        }
        self.harness_updates.view()
    }

    /// Checks every harness now.
    pub async fn harness_updates_check(&self) -> HarnessUpdates {
        self.harness_updates
            .check(self.log.root(), &self.backends_in_use(), now_ms())
            .await
    }

    /// Updates one harness. A running session keeps the version it started
    /// with; its teammate gets the new one at its next start.
    /// `at_desk` is whether the desk's own seat asked: an update that would
    /// set Hotline's own copy of a CLI up again is refused anywhere else.
    pub async fn harness_update(
        &self,
        backend_id: &str,
        at_desk: bool,
    ) -> Result<HarnessUpdate, String> {
        self.harness_updates
            .update(self.log.root(), backend_id, at_desk)
            .await
    }

    /// The harnesses the roster's teammates are set to.
    fn backends_in_use(&self) -> Vec<String> {
        let mut used: Vec<String> = room::roster(&self.log)
            .into_iter()
            .map(|persona| persona.backend_id)
            .collect();
        used.sort();
        used.dedup();
        used
    }

    /// Starts installing Hotline's own copy of a harness's CLI, when the
    /// person has none new enough (`driver::acp::managed`). The owner's, at
    /// the desk only: the wire refuses it from any other seat.
    pub fn harness_setup(&self, backend_id: &str) -> Result<HarnessSetup, String> {
        self.harness_updates
            .setups()
            .start(self.log.root(), backend_id)
    }

    /// Where Hotline's own copy of a harness's CLI stands.
    pub fn harness_setup_status(&self, backend_id: &str) -> Result<HarnessSetup, String> {
        self.harness_updates
            .setups()
            .status(self.log.root(), backend_id)
    }

    /// Checks and updates harnesses on a scripted machine.
    #[cfg(test)]
    pub(crate) fn harness_world(&self, world: Arc<dyn crate::driver::acp::updates::World>) {
        self.harness_updates.use_world(world);
    }

    /// Has the Updates screen hold `harnesses`, checked, standing for the
    /// registry's listing.
    #[cfg(test)]
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "used only by tests that run on unix")
    )]
    pub(crate) async fn harness_seed(&self, harnesses: Vec<crate::driver::acp::updates::Harness>) {
        self.harness_updates.seed(harnesses);
        self.harness_updates
            .check_seeded(self.log.root(), now_ms())
            .await;
    }

    /// Sets harnesses' CLIs up on a scripted machine.
    #[cfg(test)]
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "used only by tests that run on unix")
    )]
    pub(crate) fn harness_reach(&self, reach: Arc<dyn crate::driver::acp::managed::Reach>) {
        self.harness_updates.setups().use_reach(reach);
    }
}
