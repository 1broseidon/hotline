//! Desk access is granted on the computer that supplies it. These views
//! are for that computer's own window. None travel in the public roster.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum DeskPolicy {
    Ask,
    Always,
}

/// A selection from a current, authenticated roster. If either admission
/// changes while the chooser is open, the desk must ask for a new selection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct DeskTeammate {
    pub desk_id: String,
    pub persona_id: String,
    pub name: String,
    pub desk_name: String,
    pub stamp: String,
}

/// A scope has a fresh id even when replacing a grant to the same teammate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct DeskGrant {
    pub id: String,
    pub desk_id: String,
    pub persona_id: String,
    pub name: String,
    pub desk_name: String,
    pub folder: String,
    pub writable: bool,
    #[serde(default)]
    pub preview: bool,
    pub policy: DeskPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskOperation {
    pub id: String,
    pub grant: String,
    pub action: String,
    pub name: String,
    pub desk_name: String,
    pub folder: String,
    pub path: String,
    pub detail: String,
    pub replacement: Option<String>,
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskAccess {
    pub preview_available: bool,
    pub choices: Vec<DeskTeammate>,
    pub grants: Vec<DeskGrant>,
    pub active: Vec<DeskOperation>,
    pub recent: Vec<DeskOutcome>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskOutcome {
    pub id: String,
    pub grant: String,
    pub action: String,
    pub state: String,
    pub at: i64,
}
