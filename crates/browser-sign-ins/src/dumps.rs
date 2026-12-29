//! A crash dump is a copy of the memory on the disk, with every cookie and key
//! that is in it.

use std::io;

/// Switches crash dumps of this process off, for good.
///
/// On Linux it also keeps other programs of the same person from looking into
/// this one's memory: the limit alone isn't enough there, since it isn't asked
/// when a dump goes to a program (`core_pattern`). On Windows this does
/// nothing yet.
pub fn no_crash_dumps() -> io::Result<()> {
    #[cfg(unix)]
    {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: the limit is read during the call only.
        if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const none) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(target_os = "linux")]
    {
        let off: libc::c_ulong = 0;
        // SAFETY: this option takes one number and changes a flag of this process.
        if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, off, off, off, off) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn this_process_leaves_no_dump() {
        super::no_crash_dumps().unwrap();
        // SAFETY: it only asks for the flag.
        assert_eq!(unsafe { libc::prctl(libc::PR_GET_DUMPABLE) }, 0);
        let mut limit = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        // SAFETY: `limit` outlives the call.
        let result = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &raw mut limit) };
        assert_eq!((result, limit.rlim_cur, limit.rlim_max), (0, 0, 0));
    }
}
