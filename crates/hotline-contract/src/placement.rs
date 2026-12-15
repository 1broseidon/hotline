//! Space computers and their storage. Only an owner of a desk sees these
//! views. A peer sees at most whether a single computer fits there.
//! [`SpaceComputers`] is a desk as a host, and names no teammate.
//! [`ComputerPlace`] is one teammate's computer and where it runs.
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

/// A computer this desk keeps for a teammate of the Space, named by the
/// desk that teammate lives on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct HostedComputer {
    pub workload: String,
    pub controller: String,
    pub running: bool,
    pub paused: bool,
}

/// Where one teammate's computer runs, for the teammate's own settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct ComputerPlace {
    pub space: String,
    pub root: String,
    /// The desk the teammate lives on.
    pub here: String,
    /// Its Space computer, when its computer is one.
    pub workload: Option<String>,
    /// The desk chosen by hand. None is Automatic.
    pub chosen: Option<String>,
    /// The desk its computer and its files are on. None until Automatic
    /// has chosen, which it does when the computer first starts.
    pub on: Option<String>,
    /// Why the computer cannot run where it is, in one sentence.
    pub reason: Option<String>,
    /// The desks to choose from: each that can run this computer now, and
    /// any that cannot but keeps its files. Its own desk comes first.
    pub desks: Vec<PlaceDesk>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct PlaceDesk {
    pub id: String,
    pub name: String,
    pub admission: String,
    pub state: HostState,
    /// This desk keeps files of this teammate's computer.
    pub files: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct HostPin {
    pub desk: String,
    pub admission: String,
}
