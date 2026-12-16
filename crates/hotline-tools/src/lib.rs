//! The tools a teammate works with on the desk's own machine: reading, searching
//! and editing files inside its reach, and running a shell command confined to
//! it. Each tool checks the session's [`capability::CapabilityLease`] before it
//! acts, so a stopped or re-policied session's handles do nothing. Depends on
//! hotline-contract and hotline-support and no other Hotline crate by design.

// Tests start processes freely: the console-window rule (clippy.toml) is for
// what the app starts, and a test never runs in it.
#![cfg_attr(
    test,
    allow(clippy::disallowed_methods, reason = "tests start processes freely")
)]

pub mod capability;
mod identity;
mod shell;
mod workspace;

use rig::tool::ToolExecutionError;
use std::{
    error::Error,
    fmt::{self, Display},
};

pub use identity::{
    DirectoryId, dir_identity, is_recorded, path_identity, path_is_recorded, rebindable_inode,
};
pub use shell::{CommandOutcome, CommandState, OutputTail, RunCommandArgs, STDERR_LINE};
pub use shell::{RunCommand, RunEnv, ShellSecrets, shell_available};
pub use workspace::{
    EDIT_REPLACES_ALL, EditFile, FindFiles, ListDirectory, ReadFile, SearchFiles, WRITE_OVERWRITES,
    Workspace, WriteFile, call_file_tool, file_tool_schemas, linked_root, not_the_chosen_folder,
};

/// Names of the workspace tools Hotline Agent offers, in the order they are
/// registered on the driver. `shell` is absent from the ledger when it
/// cannot be confined.
pub const BUILTIN: &[&str] = &["ls", "read", "grep", "glob", "write", "edit", "shell"];

#[derive(Debug)]
pub struct ToolError {
    kind: ToolErrorKind,
    message: String,
}

#[derive(Debug)]
enum ToolErrorKind {
    InvalidArguments,
    PermissionDenied,
    Other,
}

impl ToolError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            kind: ToolErrorKind::InvalidArguments,
            message: message.into(),
        }
    }

    pub fn permission_denied(message: impl Into<String>) -> Self {
        Self {
            kind: ToolErrorKind::PermissionDenied,
            message: message.into(),
        }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self {
            kind: ToolErrorKind::Other,
            message: message.into(),
        }
    }

    pub fn into_execution_error(self) -> ToolExecutionError {
        match self.kind {
            ToolErrorKind::InvalidArguments => ToolExecutionError::invalid_args(self.message),
            ToolErrorKind::PermissionDenied => ToolExecutionError::refused(self.message),
            ToolErrorKind::Other => ToolExecutionError::other(self.message),
        }
    }
}

impl Display for ToolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for ToolError {}

impl From<std::io::Error> for ToolError {
    fn from(error: std::io::Error) -> Self {
        Self {
            kind: ToolErrorKind::Other,
            message: error.to_string(),
        }
    }
}
