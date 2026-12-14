//! Space computers and their storage. Only an owner of a desk sees this
//! view. A peer sees at most whether a single computer fits there.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceComputers {
    pub space: String,
    pub root: String,
    pub home: Option<String>,
    pub here: String,
    pub offering: bool,
    pub hosts: Vec<ComputeHost>,
    pub teammates: Vec<ComputerChoice>,
    pub hosted: Vec<HostedComputer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct ComputeHost {
    pub id: String,
    pub name: String,
    pub admission: String,
    pub state: HostState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum HostState {
    Available,
    InUse,
    Occupied,
    Paused,
    Offline,
    Unsupported,
    NotShared,
    RuntimeNeeded,
    Full,
    StorageUnavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct ComputerChoice {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub pin: Option<String>,
    pub host: Option<String>,
    pub workload: Option<String>,
    pub reason: Option<String>,
    /// The teammate runs its own computer on this desk. Placing a Space
    /// computer replaces it; its files stay where they are.
    #[serde(default)]
    pub own: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct HostedComputer {
    pub workload: String,
    pub name: String,
    pub running: bool,
    pub paused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct HostPin {
    pub desk: String,
    pub admission: String,
}
