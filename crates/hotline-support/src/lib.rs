//! The utilities Hotline stands on that know nothing of its state: the
//! records secrets are kept behind, the data directory's layout, the lock that
//! keeps a second desk off it, the desk's own log file, images and their
//! thumbnails, the fence a quoted body is wrapped in, the lines an edit
//! added and removed, the ports this process listens on, the words a provider's
//! model listing says a model is for, a Windows path as people write it, the
//! one place a process is made (so none opens a console window on Windows),
//! and the Windows job a command's processes are held in.
//!
//! A crate of its own so that the crates above it can stand on these without
//! the core: it must never depend on another Hotline crate, not even
//! `hotline-contract`. `hotline-core` re-exports each module under its old
//! name, so every `crate::paths` there still holds.

// Tests start processes freely: the console-window rule (clippy.toml) is for
// what the app starts, and a test never runs in it.
#![cfg_attr(
    test,
    allow(clippy::disallowed_methods, reason = "tests start processes freely")
)]

pub mod credentials;
pub mod fence;
#[cfg(target_os = "linux")]
pub mod file_identity_linux;
#[cfg(target_os = "macos")]
pub mod file_identity_macos;
#[cfg(windows)]
pub mod file_identity_windows;
pub mod images;
pub mod lines;
pub mod listening;
pub mod log_file;
pub mod model_kind;
pub mod paths;
pub mod plain_path;
pub mod process;
#[cfg(windows)]
pub mod process_windows;
pub mod room_lock;
pub mod thumbs;
