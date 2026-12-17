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
//! A kernel older than Linux 4.3 has no ambient set and refuses the call as
//! unknown (EINVAL): there is nothing to clear, and the server starts. Any
//! other refusal, or an ambient set still not empty afterwards, stops the
//! server before it starts anything, since a teammate's program could
//! otherwise start holding the capability. This file uses only `std` and
//! `libc`, so the same code can be built alone to be tried in a container.

use std::io;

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
/// thread's `/proc/self/status` where it could be read.
pub fn judge(result: io::Result<()>, status: Option<&str>) -> Result<(), String> {
    let left = status.and_then(ambient_set).filter(|set| *set != 0);
    match result {
        Ok(()) | Err(_) if left.is_some() => Err(format!(
            "the server's ambient capabilities ({:#x}) are still there after clearing them, so it does not start: every program teammates run would get them",
            left.unwrap_or_default()
        )),
        Ok(()) => Ok(()),
        Err(error) if error.raw_os_error() == Some(libc::EINVAL) => Ok(()),
        Err(error) => Err(format!(
            "the server could not keep its ambient capabilities from the programs teammates run ({error}), so it does not start; a unit that grants none (no AmbientCapabilities=, a port above 1023) needs no clearing"
        )),
    }
}

/// The `CapAmb:` line of a `/proc/<pid>/status`, none on a kernel without it.
fn ambient_set(status: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("CapAmb:"))
        .and_then(|value| u64::from_str_radix(value.trim(), 16).ok())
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
        assert_eq!(judge(Ok(()), None), Ok(()));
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
}
