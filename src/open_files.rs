//! Lets the process hold as many connections as `max_connections` promises.
//!
//! A program on macOS may open 256 files unless it asks for more. Beyond that the system throws
//! away waiting connections, and accepted ones find no way to their upstream.

use crate::log;

/// A request holds the connection of its client and one to an upstream.
const FILES_PER_CONNECTION: u64 = 2;
/// Listeners, metrics readers, health checks and files that are being read.
const OTHER_FILES: u64 = 64;

pub fn make_room_for(max_connections: u32) {
    let needed = u64::from(max_connections) * FILES_PER_CONNECTION + OTHER_FILES;
    if let Err(problem) = system::allow(needed) {
        log::problem(&format!("warning: `max_connections` may need {needed} open files, but {problem}"));
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::c_int;
    use std::io;

    /// From `sys/resource.h`.
    const RLIMIT_NOFILE: c_int = 8;

    #[repr(C)]
    struct FileLimit {
        current: u64,
        highest_allowed: u64,
    }

    unsafe extern "C" {
        fn getrlimit(resource: c_int, limit: *mut FileLimit) -> c_int;
        fn setrlimit(resource: c_int, limit: *const FileLimit) -> c_int;
    }

    pub fn allow(needed: u64) -> Result<(), String> {
        let mut limit = FileLimit { current: 0, highest_allowed: 0 };
        // SAFETY: `limit` has the layout of `struct rlimit` and lives through the call.
        check(unsafe { getrlimit(RLIMIT_NOFILE, &raw mut limit) })?;
        if limit.current >= needed {
            return Ok(());
        }
        limit.current = needed.min(limit.highest_allowed);
        // SAFETY: as above, and the call only reads `limit`.
        check(unsafe { setrlimit(RLIMIT_NOFILE, &raw const limit) })?;
        if limit.current < needed {
            return Err(format!("the system allows only {}", limit.highest_allowed));
        }
        Ok(())
    }

    fn check(result: c_int) -> Result<(), String> {
        if result == 0 { Ok(()) } else { Err(format!("the system refuses: {}", io::Error::last_os_error())) }
    }
}

/// Other systems are left as their administrator set them.
#[cfg(not(target_os = "macos"))]
mod system {
    pub fn allow(_needed: u64) -> Result<(), String> {
        Ok(())
    }
}
