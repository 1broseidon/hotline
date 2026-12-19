//! MCP servers a desk shares with its Space. The desk that runs a server
//! keeps its command, address, headers, environment and sign-ins. Others
//! see a name, the desk that runs it and whether it can answer now.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::DeskTeammate;

/// Settings → Tools → the Space, as one desk sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceTools {
    /// The Space's name.
    pub space: String,
    pub root: String,
    /// This desk's id.
    pub here: String,
    /// This desk's own servers, shared or not.
    pub local: Vec<LocalTool>,
    /// Servers other desks share with the Space.
    pub shared: Vec<SharedTool>,
    /// Teammates on other desks that this desk can choose now.
    pub choices: Vec<DeskTeammate>,
}

/// One of this desk's servers. Sharing makes it visible; each teammate on
/// another desk is chosen separately.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct LocalTool {
    /// The server's id in this desk's settings.
    pub server: String,
    pub name: String,
    /// The server's id in the Space, while it is shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub state: SpaceToolState,
    pub grants: Vec<SpaceToolGrant>,
}

/// A server another desk runs, by the last word heard from that desk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SharedTool {
    pub id: String,
    pub name: String,
    /// The desk that runs it.
    pub host: String,
    pub host_name: String,
    pub state: SpaceToolState,
    /// This desk's teammates the host has chosen, by id.
    pub teammates: Vec<String>,
    /// Canonical policy id bound to `host`, `admission`, and `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub policy_id: Option<String>,
}

/// One teammate on another desk, chosen for one of this desk's servers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceToolGrant {
    pub id: String,
    pub desk_id: String,
    pub persona_id: String,
    pub name: String,
    pub desk_name: String,
    /// Its desk is connected and still holds the admission it was chosen under.
    pub live: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum SpaceToolState {
    Ready,
    /// The desk that runs it is not connected.
    Offline,
    /// The desk that runs it has no saved sign-in or token for it.
    SignIn,
    /// The desk that runs it is on a Hotline without shared servers.
    NeedsUpdate,
}
