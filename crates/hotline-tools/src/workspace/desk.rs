//! Target-side file operations for an explicitly shared project. No transport
//! is enabled here. The receiving desk supplies the verified caller, local
//! grant and lease separately from anything a model can put in a request.

use super::{
    EditFileArgs, ListDirectoryArgs, Place, Reach, SearchFilesArgs, Workspace,
    normalize_relative_path,
};
use crate::{ToolError, capability::CapabilityLease};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Stable identities from the authenticated session, never tool arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub space: String,
    pub home_desk: String,
    pub teammate: String,
}

/// A particular grant on a particular desk, never a directory name.
/// Replacing a grant must issue a new ID and retire the old lease.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub desk: String,
    pub grant: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub target: Target,
    pub path: String,
    pub action: Action,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Read {},
    List {},
    Search { pattern: String },
    Edit { old_text: String, new_text: String },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub target: Target,
    pub path: String,
    /// Only reads return contents. An edit never echoes the local path or file.
    pub text: Option<String>,
}

pub struct ProjectGrant {
    pub caller: Caller,
    pub target: Target,
    pub root: PathBuf,
    pub identity: String,
    pub writable: bool,
    pub lease: CapabilityLease,
}

const LIMIT: usize = 64 * 1024;

impl ProjectGrant {
    /// Called with the receiving desk's current grant and a lease tied to
    /// both membership and this permission. No fallback to the home folder.
    pub fn apply(&self, peer: &Caller, request: Request) -> Result<Receipt, ToolError> {
        let denied = || ToolError::permission_denied("This desk has not granted that action.");
        self.lease.check().map_err(|_| denied())?;
        let Request {
            target,
            path,
            action,
        } = request;
        if &self.caller != peer
            || self.target != target
            || peer.home_desk == target.desk
            || [
                &peer.space,
                &peer.home_desk,
                &peer.teammate,
                &target.desk,
                &target.grant,
                &self.identity,
            ]
            .iter()
            .any(|id| id.trim().is_empty())
            || !self.root.is_absolute()
            || self.root.parent().is_none()
            || (!self.writable && matches!(action, Action::Edit { .. }))
        {
            return Err(denied());
        }

        if path.len() > 1024 || path.chars().any(char::is_control) {
            return Err(denied());
        }
        let directory = matches!(action, Action::List {} | Action::Search { .. });
        let relative = normalize_relative_path(&path, directory)?;
        // Reopen against the granted directory identity on every request.
        // Neither operation uses the workspace's overflow file namespace.
        let mut workspace = Workspace::open_with_capability(
            self.root.clone(),
            Reach::Workspace,
            self.root.clone(),
            &[],
            Some(&self.identity),
            Some(self.lease.clone()),
        )
        .map_err(|_| denied())?;
        std::sync::Arc::get_mut(&mut workspace.inner)
            .ok_or_else(denied)?
            .project_limit = Some(LIMIT);
        let text = match action {
            Action::List {} => Some(workspace.list_directory(ListDirectoryArgs {
                path: Some(path.clone()),
            })?),
            Action::Search { pattern } => Some(workspace.search_files(SearchFilesArgs {
                pattern,
                path: Some(path.clone()),
                literal: Some(true),
                case_insensitive: None,
                include_hidden: Some(false),
                glob: None,
                max_results: Some(25),
            })?),
            Action::Read {} => {
                let bytes = workspace
                    .read_optional(Place::Root, &relative)?
                    .ok_or_else(|| ToolError::new("File is unavailable."))?;
                if bytes.len() > LIMIT {
                    return Err(ToolError::new("Choose a text file of at most 64 KiB."));
                }
                let text = String::from_utf8(bytes)
                    .map_err(|_| ToolError::new("Choose a UTF-8 text file."))?;
                workspace.check_capability()?;
                Some(text)
            }
            Action::Edit { old_text, new_text } => {
                if old_text.contains('\0')
                    || new_text.contains('\0')
                    || old_text.len() > LIMIT
                    || new_text.len() > LIMIT
                {
                    return Err(ToolError::new("Edit exceeds 64 KiB."));
                }
                let change = workspace.prepare_edit(EditFileArgs {
                    path: path.clone(),
                    old_text,
                    new_text,
                    replace_all: Some(false),
                })?;
                workspace.commit_mutation(change)?;
                None
            }
        };
        workspace.check_capability()?;
        if text
            .as_ref()
            .is_some_and(|t| t.len() > LIMIT || t.contains('\0'))
        {
            return Err(ToolError::new("Choose text of at most 64 KiB."));
        }
        Ok(Receipt { target, path, text })
    }
}

#[cfg(test)]
mod tests;
