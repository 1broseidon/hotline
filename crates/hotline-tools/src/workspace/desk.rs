//! Target-side file operations for an explicitly shared project. No transport
//! is enabled here. The receiving desk supplies the verified caller, local
//! grant and lease separately from anything a model can put in a request.

use super::{
    EditFileArgs, ListDirectoryArgs, Place, Reach, SearchFilesArgs, Workspace,
    normalize_relative_path,
};
use crate::{ToolError, capability::CapabilityLease};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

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

/// Apply the same exclusions to named files, directory listings and search.
/// Source files can still contain secrets. Only share a reviewed project.
pub(super) fn shareable(path: &Path) -> bool {
    path.components().all(|part| match part {
        Component::CurDir => true,
        Component::Normal(name) => name.to_str().is_some_and(|name| {
            let name = name.to_ascii_lowercase();
            !name.starts_with('.')
                && !name.contains([':', '\\'])
                && !name.chars().any(char::is_control)
                && !matches!(
                    name.as_str(),
                    "id_rsa"
                        | "id_dsa"
                        | "id_ed25519"
                        | "id_ecdsa"
                        | "credentials"
                        | "auth.json"
                        | "secrets"
                        | "keychains"
                        | "authorized_keys"
                        | "google-services.json"
                        | "googleservice-info.plist"
                        | "kubeconfig"
                )
                && ![
                    ".key",
                    ".pem",
                    ".p8",
                    ".p12",
                    ".jks",
                    ".keystore",
                    ".kdbx",
                    ".pfx",
                    ".mobileprovision",
                    ".env",
                    ".keychain-db",
                    ".sqlite",
                    ".sqlite3",
                    ".db",
                ]
                .iter()
                .any(|ext| name.ends_with(ext))
                && ![
                    "credentials.",
                    "secrets.",
                    "service-account.",
                    "client_secret",
                ]
                .iter()
                .any(|s| name.starts_with(s))
        }),
        _ => false,
    })
}

/// Another link to a private file is not a project source file.
pub(super) fn regular(meta: &cap_std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        if meta.nlink() != 1 {
            return false;
        }
    }
    meta.is_file() && plain(meta) && meta.len() <= LIMIT as u64
}

// A directory entry on Windows lacks nNumberOfLinks. The handle's
// count refers to the precise file we read, even during a rename.
pub(super) fn opened(file: &cap_std::fs::File) -> std::io::Result<bool> {
    #[cfg(windows)]
    {
        let handle = file.try_clone()?.into_std();
        if winapi_util::file::information(handle)?.number_of_links() != 1 {
            return Ok(false);
        }
    }
    Ok(regular(&file.metadata()?))
}

pub(super) fn listed(entry: &cap_std::fs::DirEntry) -> std::io::Result<bool> {
    let kind = entry.file_type()?;
    if !shareable(Path::new(&entry.file_name())) || kind.is_symlink() {
        return Ok(false);
    }
    let info = entry.metadata()?;
    if kind.is_dir() {
        return Ok(info.is_dir() && plain(&info));
    }
    #[cfg(windows)]
    {
        // An inaccessible file is absent from this view.
        Ok(regular(&info) && entry.open().and_then(|f| opened(&f)).unwrap_or(false))
    }
    #[cfg(not(windows))]
    Ok(regular(&info))
}

#[cfg(windows)]
fn plain(meta: &cap_std::fs::Metadata) -> bool {
    use cap_std::fs::MetadataExt;
    // Includes junctions in addition to ordinary symbolic links.
    const REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & REPARSE_POINT == 0
}

#[cfg(not(windows))]
fn plain(_: &cap_std::fs::Metadata) -> bool {
    true
}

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
        if !shareable(&relative) {
            return Err(denied());
        }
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
        let root = workspace.dir(Place::Root);
        // Never follow an alias to a different file than the one reviewed.
        let mut here = PathBuf::new();
        for part in relative.components() {
            here.push(part);
            let meta = root.symlink_metadata(&here).map_err(|_| denied())?;
            if !(meta.is_dir() && plain(&meta) || regular(&meta)) {
                return Err(denied());
            }
        }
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
