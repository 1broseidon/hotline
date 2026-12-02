//! Where every process Hotline starts is made. On Windows a console program
//! started from the windowed app opens a console window of its own unless its
//! creation flags say not to, so every `docker ps` or `npm view` would flash
//! one on screen. These make the command with `CREATE_NO_WINDOW` already set;
//! elsewhere they are the plain constructors.
//!
//! `clippy.toml` refuses `Command::new` everywhere else, so a new spawn cannot
//! skip this by accident. A child that must start suspended inside a
//! kill-on-close job is made here too, then given `process_windows::prepare`,
//! which keeps the flag.

use std::ffi::OsStr;

/// A tokio command for `program` that opens no console window on Windows.
pub fn command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a tokio command is made"
    )]
    let mut command = tokio::process::Command::new(program);
    no_window(command.as_std_mut());
    command
}

/// A blocking command for `program` that opens no console window on Windows.
pub fn std_command(program: impl AsRef<OsStr>) -> std::process::Command {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a std command is made"
    )]
    let mut command = std::process::Command::new(program);
    no_window(&mut command);
    command
}

#[cfg(windows)]
fn no_window(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_: &mut std::process::Command) {}
