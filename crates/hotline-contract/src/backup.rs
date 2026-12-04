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
    /// What was in the room but not carried, and why: a link or a device in
    /// a workspace, or a name another system cannot hold.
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
}
