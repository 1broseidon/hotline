//! Updates to the agent harnesses a desk runs: one row per harness, however
//! many parts it is made of (its CLI, the adapter that speaks ACP for it, a
//! release Hotline fetched).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Where one harness stands. The parts behind it are the desk's business:
/// the person sees one harness, behind or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum HarnessUpdateState {
    /// Being looked at now.
    Checking,
    UpToDate,
    /// A newer version of some part is published, and Hotline can fetch it.
    Available,
    /// Not every part could be checked; none is known to be behind.
    Unknown,
    /// An update is running.
    Updating,
    /// The last update finished. A teammate on the harness gets it at its
    /// next start.
    Updated,
    /// The last check or update failed; `detail` says why.
    Failed,
}

/// One harness on the Updates screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct HarnessUpdate {
    pub backend_id: String,
    pub name: String,
    pub state: HarnessUpdateState,
    /// The version installed, as the person knows the harness by: its CLI's,
    /// else its adapter's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The newest version of that same part, when it is newer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// Whether the Update button runs anything: a harness Hotline can only
    /// check, not install, is shown without one.
    pub can_update: bool,
    /// One sentence: why a check or an update failed, or what an update
    /// changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// What Update switches the harness to, when it is another program with
    /// its own sign-in rather than a newer version: "Grok Build 2.0" for a
    /// legacy Grok or Cursor CLI. The button says Switch, not Update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_to: Option<String>,
}

/// Every harness this desk runs, with when they were last checked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct HarnessUpdates {
    pub harnesses: Vec<HarnessUpdate>,
    /// When the last full check finished, ms since the epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<i64>,
}

/// Where Hotline's own copy of a harness's CLI stands: the one it installs
/// when the owner asks, for a person with no copy of their own new enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum HarnessSetupState {
    /// The person's own CLI is new enough, and always runs: nothing to set up.
    Own,
    /// No copy yet; `harness.setup` installs one.
    Missing,
    /// Downloading and checking it; `receivedBytes` says how far.
    Installing,
    /// Hotline's copy is in place; `version` is it, and `latest` a newer one
    /// the vendor publishes, which `harness.setup` installs.
    Installed,
    /// The last set-up failed; `error` says why, in a few words.
    Failed,
    /// The vendor publishes nothing Hotline installs for this computer.
    Unavailable,
}

/// `harness.setup` and `harness.setup_status`'s answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct HarnessSetup {
    pub backend_id: String,
    pub state: HarnessSetupState,
    /// Hotline's copy's version, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// A newer version the vendor publishes, when the daily check saw one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// How much of the download has arrived, while installing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub received_bytes: Option<u64>,
    /// Why the last set-up failed, in three to five words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
