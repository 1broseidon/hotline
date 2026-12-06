//! Backups: one file holding a desk's teammates, conversations and settings,
//! and a restore that puts a desk back as such a file left it
//! (`docs/backup.md`). Secrets, pairings, links and the desk's identity are
//! never in one.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// What a backup holds, counted from the archive's own content rather than
/// from anything its manifest claims.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct BackupSummary {
    /// The name of the computer the desk ran on when the backup was made.
    pub desk_name: String,
    /// When it was made, in milliseconds since the epoch.
    pub created_at: i64,
    /// The version of Hotline that made it.
    pub app_version: String,
    pub teammates: i64,
    /// Teammates' main conversations.
    pub conversations: i64,
    /// Every other thread: between teammates, side threads, jobs, runs, calls.
    pub threads: i64,
    /// Schedules and loops still waiting to fire.
    pub schedules: i64,
    pub skills: i64,
    pub tool_sources: i64,
    pub inbound_sources: i64,
    /// Files teammates sent, received or keep in their default workspaces.
    pub files: i64,
    /// Every file's bytes, unpacked.
    pub bytes: i64,
    /// The programs its tool sources start on the computer that restores it,
    /// so the person sees them before saying yes.
    pub programs: Vec<String>,
    /// The SHA-256 of the archive file read, so a restore can refuse a file
    /// that changed after the person was shown this.
    pub digest: String,
    /// Whether this desk wrote this very file (its digest is one this desk
    /// recorded). A file not made here may have been made or changed by
    /// anyone, so a restore brings its teammates back without the grants
    /// that reach this desk's secrets, folders and programs.
    #[serde(default)]
    pub made_here: bool,
    /// What of this desk a restore of the file could not keep: a link or a
    /// device in a workspace, or a name another system cannot hold, which the
    /// backup made before restoring cannot carry. A part that cannot be read
    /// is named first, and refuses the restore until it can be. Empty from a
    /// backup's own answer.
    #[serde(default)]
    pub lost_here: Vec<String>,
}

/// What `backup.create` made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct BackupMade {
    /// Where the archive was written.
    pub path: String,
    /// The archive's size on disk.
    pub size: i64,
    pub summary: BackupSummary,
    /// What was in the room but not carried, and why: a part that cannot be
    /// read, named first, a link or a device in a workspace, or a name
    /// another system cannot hold.
    pub left_out: Vec<String>,
}

/// The last restore this desk made, once it is done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct RestoreDone {
    /// When the restore was applied, in milliseconds since the epoch.
    pub at: i64,
    /// The archive's file name.
    pub file: String,
    pub summary: BackupSummary,
    /// The backup of the desk as it was just before, written by the restore.
    pub safety_backup: String,
    /// Whether the file was one this desk made. When it was not, teammates
    /// came back without reach, secret grants, folders, container folders or
    /// background work; schedules came back ended, programs that tool sources
    /// start were left out, and inbound sources came back muted.
    #[serde(default)]
    pub made_here: bool,
}

/// A restore that was found waiting and was not made: a plan that did not
/// hold up, or a swap undone. The desk opened as it was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct RestoreProblem {
    pub at: i64,
    pub message: String,
}

/// `backup.status`: when this desk last made a backup, and its last restore.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub struct BackupStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_backup: Option<BackupMade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_restore: Option<RestoreDone>,
    /// The last restore that was not made, until a restore is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_problem: Option<RestoreProblem>,
    /// Since when the teammates a file not made here brought have been held:
    /// nothing they bring starts a turn by itself until the person lets them
    /// work (`backup.release`). Kept by the desk, never in the room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_since: Option<i64>,
}
