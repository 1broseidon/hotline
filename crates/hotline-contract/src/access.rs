//! Desk access is granted on the computer that supplies it. These views
//! are for that computer's own window, and the one card for the seats that
//! may answer it. None travel in the public roster.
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

/// What this computer lets teammates on other desks do, for its own window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskAccess {
    /// "Let teammates on other desks work here". Off until the person
    /// turns it on, on this computer or their own phone.
    pub allowed: bool,
    /// The teammates the person answered Always allow for. Kept while the
    /// switch is off, and counted only while it is on.
    pub always: Vec<DeskAlways>,
    /// Folder grants saved before the switch. They work as they did.
    pub grants: Vec<DeskGrant>,
    pub active: Vec<DeskOperation>,
    pub recent: Vec<DeskOutcome>,
}

/// One finished or uncertain operation, named as this desk knows the
/// teammate. `folder` is the granted folder, or none for the whole computer.
/// `text` is what ran under the switch: the command, or a file action's
/// path, cut to 500 characters, with the command's `directory` when it
/// named one. Both are kept on the worked-on desk only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskOutcome {
    pub id: String,
    pub name: String,
    pub desk_name: String,
    pub folder: Option<String>,
    pub text: Option<String>,
    pub directory: Option<String>,
    pub action: String,
    pub state: String,
    pub at: i64,
}

/// A teammate on another desk the person answered Always allow for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct DeskAlways {
    pub id: String,
    pub desk_id: String,
    pub persona_id: String,
    pub name: String,
    pub desk_name: String,
}

/// A teammate on another desk asking to work on this computer: the one
/// card the person answers. Its id is the waiting operation's, so an answer
/// is for exactly what the card showed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskAsk {
    pub id: String,
    pub desk_id: String,
    pub persona_id: String,
    pub name: String,
    pub desk_name: String,
    /// `run`, `read`, `ls`, `search`, `edit` or `preview`.
    pub action: String,
    /// The command, or the file or folder, as the teammate sent it.
    pub text: String,
    /// Where a command starts, when it named a directory: the home folder
    /// otherwise.
    pub directory: Option<String>,
    /// What a search looks for.
    pub pattern: Option<String>,
    /// The text an edit takes out of the file, and what it puts there.
    pub removed: Option<String>,
    pub added: Option<String>,
    /// How many more operations from this teammate wait on this card.
    pub more: u32,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum DeskAnswer {
    /// Refuses what waits on the card. A later ask raises a card again.
    Deny,
    /// Runs the one operation the card shows. The next asks again.
    Once,
    /// Runs what waits, and this teammate works here without a card until
    /// it is removed from the list.
    Always,
}
