//! Where every process Hotline starts is made. On Windows a console program
//! started from the windowed app opens a console window of its own unless its
//! creation flags say not to, so every `docker ps` or `npm view` would flash
//! one on screen. These make the command with `CREATE_NO_WINDOW` already set.
//! Elsewhere they make one that is given none of the desk's open connections
//! or files ([`only_standard_streams`]).
//!
//! `clippy.toml` refuses `Command::new` everywhere else, so a new spawn cannot
//! skip this by accident. A child that must start suspended inside a
//! kill-on-close job is made here too, then given `process_windows::prepare`,
//! which keeps the flag.

use std::ffi::OsStr;

/// A tokio command for `program` that opens no console window on Windows and,
/// elsewhere, is given only its standard streams.
pub fn command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a tokio command is made"
    )]
    let mut command = tokio::process::Command::new(program);
    no_window(command.as_std_mut());
    #[cfg(unix)]
    only_standard_streams(command.as_std_mut());
    command
}

/// A blocking command for `program` that opens no console window on Windows
/// and, elsewhere, is given only its standard streams.
pub fn std_command(program: impl AsRef<OsStr>) -> std::process::Command {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a std command is made"
    )]
    let mut command = std::process::Command::new(program);
    no_window(&mut command);
    #[cfg(unix)]
    only_standard_streams(&mut command);
    command
}

#[cfg(windows)]
fn no_window(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_: &mut std::process::Command) {}

/// Closes every descriptor above standard error as the program starts. macOS
/// makes a socket and marks it close-on-exec in two calls, so a program
/// started between them kept the socket for life: a listener of the desk's
/// is one it could answer on, the door the phone and the window come in by
/// among them. Here the child marks its own copies, alone after the fork,
/// when nothing can open another.
///
/// It is the first thing the child does, so a caller that hands a descriptor
/// over on purpose clears the mark in a `pre_exec` of its own, which runs
/// after this one.
#[cfg(unix)]
fn only_standard_streams(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs in the forked child before exec. It makes
    // plain system calls on descriptor numbers and its own stack, allocates
    // nothing and takes no lock.
    unsafe {
        command.pre_exec(|| {
            if !mark_listed() {
                mark_up_to_limit();
            }
            Ok(())
        });
    }
}

/// Marks every open descriptor above standard error close-on-exec in one
/// call. False on a kernel older than Linux 5.11, which has no such call.
#[cfg(target_os = "linux")]
fn mark_listed() -> bool {
    // The first descriptor past standard error, as the unsigned int the call reads.
    const FIRST: libc::c_uint = 3;
    // SAFETY: the call takes numbers alone.
    unsafe {
        libc::syscall(
            libc::SYS_close_range,
            FIRST,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        ) == 0
    }
}

/// Marks each descriptor the kernel lists for this process. False when it
/// lists none or more than there is room for.
#[cfg(target_os = "macos")]
fn mark_listed() -> bool {
    const ROOM: usize = 1024;
    const EACH: usize = std::mem::size_of::<libc::proc_fdinfo>();
    let mut open = [std::mem::MaybeUninit::<libc::proc_fdinfo>::uninit(); ROOM];
    // SAFETY: the kernel writes no more than the size given into the buffer.
    let wrote = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDLISTFDS,
            0,
            open.as_mut_ptr().cast(),
            (ROOM * EACH) as libc::c_int,
        )
    };
    let count = usize::try_from(wrote).unwrap_or(0) / EACH;
    if count == 0 || count >= ROOM {
        return false;
    }
    for one in &open[..count] {
        // SAFETY: the kernel filled the first `count`.
        mark(unsafe { one.assume_init_ref() }.proc_fd);
    }
    true
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn mark_listed() -> bool {
    false
}

/// Marks every number a descriptor can have, as far as is worth the wait: a
/// limit of a million would hold up each start by a tenth of a second.
#[cfg(unix)]
fn mark_up_to_limit() {
    // SAFETY: takes nothing and answers a number.
    let limit = unsafe { libc::getdtablesize() }.clamp(256, 65_536);
    (3..limit).for_each(mark);
}

#[cfg(unix)]
fn mark(fd: std::os::fd::RawFd) {
    if fd > 2 {
        // SAFETY: a flag on a descriptor of this process's own; a number that
        // is not open is an error, which changes nothing.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    /// A listener whose close-on-exec is not set: what a child forked between
    /// macOS making a socket and marking it would be handed.
    fn unmarked_listener() -> std::net::TcpListener {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // SAFETY: a flag on a descriptor this function owns.
        let cleared = unsafe { libc::fcntl(listener.as_raw_fd(), libc::F_SETFD, 0) };
        assert_eq!(cleared, 0);
        listener
    }

    /// Prints the descriptors above standard error its shell was started with.
    const LIST: &str = if cfg!(target_os = "linux") {
        "for fd in /proc/$$/fd/*; do [ ${fd##*/} -gt 2 ] && readlink $fd; done; true"
    } else {
        "/usr/sbin/lsof -nP -a -p $$ -d 3-65535; true"
    };

    #[tokio::test]
    async fn a_program_is_given_no_open_connection() {
        let _listener = unmarked_listener();
        let given = command("/bin/sh")
            .args(["-c", LIST])
            .output()
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&given.stdout), "");
        let given = std_command("/bin/sh").args(["-c", LIST]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&given.stdout), "");
    }

    /// Each way of marking, alone: with both in one start, the second would
    /// cover for a first that never worked. In the child, so no other test's
    /// descriptors are marked.
    #[test]
    fn each_way_of_marking_works_alone() {
        use std::os::unix::process::CommandExt;
        let _listener = unmarked_listener();
        let by_number = || {
            mark_up_to_limit();
            true
        };
        for mark_all in [mark_listed as fn() -> bool, by_number] {
            let mut sh = std::process::Command::new("/bin/sh");
            sh.args(["-c", LIST]);
            // SAFETY: both ways make system calls alone, as in a real start.
            unsafe {
                sh.pre_exec(move || {
                    if mark_all() {
                        Ok(())
                    } else {
                        Err(std::io::Error::from_raw_os_error(libc::ENOSYS))
                    }
                });
            }
            let given = sh.output().expect("the kernel lists them");
            assert_eq!(String::from_utf8_lossy(&given.stdout), "");
        }
    }

    #[test]
    fn a_descriptor_handed_over_on_purpose_is_kept_and_no_other() {
        use std::os::unix::process::CommandExt;
        let listener = unmarked_listener();
        let given = std::fs::File::open("/dev/null").unwrap();
        let fd = given.as_raw_fd();
        assert_ne!(fd, listener.as_raw_fd());
        let mut sh = std_command("/bin/sh");
        sh.args(["-c", LIST]);
        // SAFETY: a flag on a descriptor `given` keeps open.
        unsafe {
            sh.pre_exec(move || {
                libc::fcntl(fd, libc::F_SETFD, 0);
                Ok(())
            });
        }
        let said = String::from_utf8(sh.output().unwrap().stdout).unwrap();
        assert!(said.contains("/dev/null"), "{said}");
        assert!(!said.contains("TCP") && !said.contains("socket"), "{said}");
    }
}
