//! Desk access is granted on the desk that supplies it, a desktop or a
//! server. These views are for the person's own seats there: the desk's
//! window, the owner's phone and a desktop of the Space. None travel in the
//! public roster or across a link.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Whether teammates on other desks of the Space may work on this desk:
/// open files, edit them and run commands. One setting for the whole desk,
/// a desktop or a server. `Ask` raises a card for every operation; `Always`
/// lets any teammate on any other desk of the Space work with no card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum DeskMode {
    Always,
    #[default]
    Ask,
    Never,
}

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
/// An operation running here for a teammate on another desk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskOperation {
    pub id: String,
    pub action: String,
    pub name: String,
    pub desk_name: String,
    pub path: String,
    pub detail: String,
}

/// What this computer lets teammates on other desks do, for its own window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskAccess {
    /// "Teammates on other desks can work here".
    pub mode: DeskMode,
    pub active: Vec<DeskOperation>,
    pub recent: Vec<DeskOutcome>,
}

/// One finished or uncertain operation, named as this desk knows the
/// teammate. `text` is what ran: the command, or a file tool's path,
/// cut to 500 characters, with the `directory` a command started in.
/// Both are kept on the worked-on desk only. `action` is the tool.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskOutcome {
    pub id: String,
    pub name: String,
    pub desk_name: String,
    pub text: Option<String>,
    pub directory: Option<String>,
    pub action: String,
    pub state: String,
    pub at: i64,
    /// Where it ran: in the teammate's own folder on this desk
    /// (`workspace`), or anywhere on it (`machine`), as the teammate's
    /// Whole machine said when it asked. An operation from before reach
    /// travelled with a request reached anywhere, and says `machine`.
    pub reach: crate::Reach,
}

/// A teammate on another desk asking to work on this computer: the one
/// card the person answers. The target chooses a fresh id so an answer
/// is for exactly what the card showed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskAsk {
    /// Effective file flags, including defaults, for write and edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub overwrite: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub replace_all: Option<bool>,
    /// What standing access means on the receiving desk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scope: Option<DeskWorkScope>,
    pub id: String,
    pub desk_id: String,
    pub persona_id: String,
    pub name: String,
    pub desk_name: String,
    /// The tool: `shell`, `ls`, `read`, `grep`, `glob`, `write` or `edit`.
    pub action: String,
    /// The command, or the file or folder, as the teammate sent it: `.`
    /// for the folder a relative path starts in.
    pub text: String,
    /// Where a command starts, and under workspace reach where every
    /// relative path starts: `~`, the home folder, for a command anywhere
    /// on this desk; the teammate's own folder, its home spelled `~`,
    /// under workspace reach. Absent for a file tool anywhere on this
    /// desk, whose relative paths start at the home folder.
    pub directory: Option<String>,
    /// What `grep` searches for, or the glob `glob` matches.
    pub pattern: Option<String>,
    /// The text an edit takes out of the file, and what it puts there; a
    /// write has only `added`, the whole new file.
    pub removed: Option<String>,
    pub added: Option<String>,
    /// How many more operations from this teammate wait on this card.
    pub more: u32,
    pub at: i64,
    /// Where it would run: in the teammate's own folder on this desk
    /// (`workspace`, its Whole machine off), or anywhere on it
    /// (`machine`). The card says which.
    pub reach: crate::Reach,
}

/// "Teammates on other desks can work here" as `desks.work` answers it:
/// the setting, and who last changed it and when, as this desk recorded
/// it. `by` and `at` are absent until someone has chosen, and from a desk
/// without `deskWork` in its hello, whose answer is `{mode}` alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskWork {
    /// What standing access means on the receiving desk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scope: Option<DeskWorkScope>,
    pub mode: DeskMode,
    /// The window, phone or desktop that chose it, by the name this desk
    /// knows it by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub at: Option<i64>,
    /// The teammates a card let work here for a time that is not over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<DeskAllowance>>", optional)]
    pub allowed: Vec<DeskAllowance>,
}

/// One teammate on another desk, let work on this one for a time while the
/// setting says Ask every time. Kept in memory: a restart asks again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskAllowance {
    pub id: String,
    pub desk_id: String,
    pub persona_id: String,
    pub name: String,
    pub desk_name: String,
    pub reach: crate::Reach,
    /// When it ends, in ms.
    pub until: i64,
    /// The window, phone or desktop that gave it, by the name this desk
    /// knows it by.
    pub by: String,
}

/// Where a page of Recent activity starts: the last row of the page
/// before, by its time and id. Absent, the page starts at the newest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct DeskActivityCursor {
    pub at: i64,
    pub id: String,
}

/// One page of Recent activity, newest first, at most twenty rows. `more`
/// says an older page follows; ask for it with the last row's `at` and
/// `id`. Only the twenty newest rows keep what ran (`text`); an older one
/// keeps its tool, outcome and time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskActivity {
    pub rows: Vec<DeskOutcome>,
    pub more: bool,
}

/// A card that was answered, for every seat that showed it: the first
/// answer, and who gave it. The `deskAnswers` view keeps the last sixteen,
/// so a window or phone still showing a card can say who answered it.
/// Setting the desk to Always allow or Never allow answers every card that
/// waited, as `always` or `deny`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskAnswered {
    /// The card's id: the `DeskAsk` it answered.
    pub id: String,
    pub desk_id: String,
    pub persona_id: String,
    pub answer: DeskAnswer,
    /// The window, phone or desktop that answered, by the name this desk
    /// knows it by.
    pub by: String,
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
    /// Runs what this teammate has waiting, and lets this teammate alone
    /// work on this desk without a card for so long: within its own folder
    /// if the card said so, else anywhere the card said ([`DeskAllowance`]).
    Minutes15,
    Hour1,
    Hours8,
    Day1,
    /// Sets this desk to Always allow and runs what waits: every teammate
    /// on every other desk of the Space then works here without a card.
    /// Any of the person's seats may give it.
    Always,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskWorkScope {
    pub space: String,
    pub account: String,
    pub server: bool,
}

/// The host signs its own public listener and the admission of the
/// desktop making this change. No device pairing or private key travels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceRelayOffer {
    pub space: String,
    pub root: String,
    pub seq: u64,
    pub previous: Option<String>,
    pub owner: String,
    pub desk_id: String,
    pub key: String,
    pub admission: String,
    pub base: String,
    pub sig: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceRelayStatus {
    pub revision: Option<String>,
    pub base: Option<String>,
    pub offer: Option<SpaceRelayOffer>,
    pub registered: bool,
    pub ready: Vec<String>,
    pub away: Vec<String>,
    pub affected: Vec<String>,
}

/// Hosting choices of one desk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskTags {
    pub teammates: bool,
    pub computers: bool,
    pub relay_id: Option<String>,
    pub relay_capable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub space_relay: Option<SpaceRelayStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "tag",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[ts(export, export_to = "contract.ts")]
pub enum DeskTagChange {
    Teammates {
        enabled: bool,
    },
    Computers {
        enabled: bool,
    },
    OfferRelay {
        previous: Option<String>,
        base: String,
    },
    ChooseRelay {
        previous: Option<String>,
        route: Option<Box<SpaceRelayOffer>>,
    },
}
