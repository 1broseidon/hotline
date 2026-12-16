//! A Home move is an explicit, one-way appointment. A plan names only
//! the two signed admissions and a digest. Conversation contents never
//! need to cross the UI to move between linked desks.
use super::HostPin;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct HomePlan {
    /// Absent only on a legacy, one-way desk transfer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selection: Option<MoveSelection>,
    pub id: String,
    pub root: String,
    pub from: HostPin,
    pub to: HostPin,
    pub digest: String,
    pub bytes: u32,
    pub teammates: Vec<String>,
    pub messages: u32,
    pub memories: u32,
    pub schedules: u32,
    pub background: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum HomePhase {
    Original,
    Preparing,
    Ready,
    Committed,
    Moved,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct HomeStatus {
    pub root: String,
    pub here: String,
    pub home: Option<String>,
    pub phase: HomePhase,
    pub plan: Option<HomePlan>,
    pub servers: Vec<HostPin>,
    pub backup: Option<String>,
}

/// Two clients of the same signed Space compare these receipts to keep
/// the current conversation open. This is never an invitation or a grant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct HomeChat {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub arrival: Option<String>,
    pub transfer: String,
    pub space: String,
    pub root: String,
    pub persona_id: String,
    pub from: String,
    pub from_key: String,
    pub to: String,
    pub to_key: String,
}

/// The authenticated owner reviews exactly these incarnations and jobs.
/// Each parent is the prior acceptance, or null on the original desk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct MoveSelection {
    pub space: String,
    pub owner: String,
    pub ids: Vec<String>,
    pub parents: Vec<Option<String>>,
    pub agents: Vec<String>,
    /// Only eligible, unpaused future work. The signed selection commits to
    /// each exact job, its original owner, timing, prompt and goal.
    pub running: Vec<crate::ScheduledJob>,
    pub resume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "step", rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub enum MoveAction {
    Status,
    Review {
        desk: String,
        ids: Vec<String>,
        resume: bool,
    },
    Approve {
        plan: Box<HomePlan>,
    },
    Start {
        plan: Box<HomePlan>,
        permit: String,
    },
    Resume {
        transfer: String,
    },
    Cancel {
        transfer: String,
    },
}
