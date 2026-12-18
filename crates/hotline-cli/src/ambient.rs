//! The ambient capability a unit may grant so the server can listen on port
//! 443 as an ordinary user, kept from every program the server runs.
//!
//! The installer grants `CAP_NET_BIND_SERVICE` as an ambient capability for
//! a port below 1024. An ambient capability passes to every program the
//! process runs, which here is every teammate's shell and tool, so `serve`
//! clears its ambient set before it starts anything. It keeps the
//! capability itself, in its permitted and effective sets, and its children
//! get none. Capabilities belong to each thread, so this runs before the
//! runtime makes any.
//!
//! The kernel's word is not taken for it: afterwards the thread's ambient
//! set is read from `/proc/self/status`, and only a set read as empty lets
//! the server start. A kernel older than Linux 4.3 has no ambient set at all
//! (no `CapAmb:` line) and refuses the call as unknown (EINVAL): there is
//! nothing to clear, and the server starts. Any other refusal, a set still
//! not empty, or a set that cannot be read stops the server before it starts
//! anything, since a teammate's program could otherwise start holding the
//! capability. This file uses only `std` and `libc`, so the same code can be
//! built alone to be tried in a container.

use std::io;

/// Bytes only a release that clears its ambient set carries in its binary.
/// The installer and `hotline update` look for them in a release before
/// giving it a port below 1024 or `--tls letsencrypt`, so what decides is the
/// binary itself, not a version number that may or may not have shipped
/// with this file. Never change or remove them while this file clears.
pub const MARK: &str = "hotline/clears-ambient-capabilities/1";

/// Clears this thread's ambient capabilities, or says why the server must
/// not start.
#[cfg(target_os = "linux")]
pub fn clear() -> Result<(), String> {
    // SAFETY: PR_CAP_AMBIENT_CLEAR_ALL takes no pointers; it changes only
    // this thread's ambient set.
    let cleared = unsafe {
        libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_CLEAR_ALL,
            0,
            0,
            0,
        )
    };
    let result = if cleared == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    };
    judge(
        result,
        std::fs::read_to_string("/proc/self/status").ok().as_deref(),
    )
}

/// Whether the server may start after the clear's `result`, given this
/// thread's `/proc/self/status` where it could be read. Only a set read as
/// empty, or no ambient set at all on a kernel that refused the call as
/// unknown, lets it start: a call that says it cleared is not taken for it
/// (a filter can make any call return 0), and what cannot be read is not
/// taken for empty.
pub fn judge(result: io::Result<()>, status: Option<&str>) -> Result<(), String> {
    const NO_CLEARING: &str =
        "a unit that grants none (no AmbientCapabilities=, a port above 1023) needs no clearing";
    let Some(status) = status else {
        return Err(format!(
            "the server could not read /proc/self/status to see that its ambient capabilities are gone, so it does not start; {NO_CLEARING}"
        ));
    };
    let set = ambient_set(status).map_err(|line| {
        format!(
            "the server could not read its ambient capabilities from /proc/self/status ({line:?}), so it does not start; {NO_CLEARING}"
        )
    })?;
    match (result, set) {
        (_, Some(left)) if left != 0 => Err(format!(
            "the server's ambient capabilities ({left:#x}) are still there after clearing them, so it does not start: every program teammates run would get them"
        )),
        (Ok(()), Some(_)) => Ok(()),
        // Linux before 4.3: no ambient set, and the call unknown to it.
        (Err(error), None) if error.raw_os_error() == Some(libc::EINVAL) => Ok(()),
        // Refused as unknown, but the set is there and read as empty.
        (Err(error), Some(_)) if error.raw_os_error() == Some(libc::EINVAL) => Ok(()),
        (Ok(()), None) => Err(format!(
            "the kernel said it cleared the server's ambient capabilities but shows no ambient set to check, so it does not start; {NO_CLEARING}"
        )),
        (Err(error), _) => Err(format!(
            "the server could not keep its ambient capabilities from the programs teammates run ({error}), so it does not start; {NO_CLEARING}"
        )),
    }
}

/// The ambient set in a `/proc/<pid>/status`: none on a kernel without one
/// (no `CapAmb:` line), or the line itself when it is not one hex number.
fn ambient_set(status: &str) -> Result<Option<u64>, String> {
    let mut lines = status
        .lines()
        .filter_map(|line| line.strip_prefix("CapAmb:"));
    let Some(value) = lines.next() else {
        return Ok(None);
    };
    let value = value.trim();
    if lines.next().is_some() || value.is_empty() || value.len() > 16 {
        return Err(value.to_string());
    }
    u64::from_str_radix(value, 16)
        .map(Some)
        .map_err(|_| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAR: &str = "Name:\thotline\nCapInh:\t0000000000000400\nCapAmb:\t0000000000000000\n";
    const HELD: &str = "Name:\thotline\nCapAmb:\t0000000000000400\n";
    const OLD: &str = "Name:\thotline\nCapInh:\t0000000000000000\n";

    #[test]
    fn only_a_kernel_without_ambient_capabilities_may_refuse_the_clear() {
        let refused = |errno| Err(io::Error::from_raw_os_error(errno));
        assert_eq!(judge(Ok(()), Some(CLEAR)), Ok(()));
        // Linux before 4.3: no ambient set, so the call is unknown.
        assert_eq!(judge(refused(libc::EINVAL), Some(OLD)), Ok(()));
        // Denied, by seccomp or a security module: the server stops.
        for errno in [libc::EPERM, libc::EACCES, libc::ENOSYS] {
            let stopped = judge(refused(errno), Some(CLEAR)).unwrap_err();
            assert!(stopped.contains("does not start"), "{stopped}");
        }
        // Whatever the call said, a set still holding the capability stops it.
        for result in [Ok(()), refused(libc::EINVAL)] {
            let stopped = judge(result, Some(HELD)).unwrap_err();
            assert!(stopped.contains("0x400"), "{stopped}");
        }
    }

    #[test]
    fn a_set_that_cannot_be_read_is_never_taken_for_empty() {
        let refused = |errno| Err(io::Error::from_raw_os_error(errno));
        let unreadable = [
            None,
            Some("Name:\thotline\nCapAmb:\tzz00000000000400\n"),
            Some("Name:\thotline\nCapAmb:\t\n"),
            Some("Name:\thotline\nCapAmb:\t00000000000000000400\n"),
            Some("CapAmb:\t0000000000000000\nCapAmb:\t0000000000000400\n"),
        ];
        for status in unreadable {
            for result in [Ok(()), refused(libc::EINVAL)] {
                let stopped = judge(result, status).unwrap_err();
                assert!(stopped.contains("does not start"), "{status:?}: {stopped}");
            }
        }
        // A call that says it cleared, on a kernel that shows no set: a
        // filter answering 0 for it looks just like this.
        assert!(judge(Ok(()), Some(OLD)).is_err());
    }
}
