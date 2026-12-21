//! Private, preconnected exact-file lane. The generation key is a trusted
//! binding to the run and attempt, not an authentication secret. Slot order
//! and modes on the client must come from the matching trusted manifest.
//! Register the generation before acquiring grants; keep its owner until
//! revocation and explicit drain. Neither a socket nor drain proves install.

mod client;
#[cfg(target_os = "macos")]
mod end;
mod export;
mod host;
mod sqlite;

pub(crate) use client::Client;
#[cfg(sealed_hvf)]
pub(crate) use client::require_idle;
#[cfg(sealed_hvf)]
pub(crate) use end::prove as prove_end;
#[cfg_attr(sealed_hvf, allow(unused_imports))] // R8: the macOS manager lands with D.
pub(crate) use host::Owner;
pub(crate) use sqlite::{HostLock, in_use, lock_databases};

/// Raise this process's soft `RLIMIT_NOFILE` to its hard limit before the
/// pins of `files` exact files. The manager holds a pin and an owner copy of
/// each, so the run needs `2 * files + 256` descriptors: refuses, before any
/// pin, when the hard limit is lower. The error text is the typed
/// `BoundaryUnavailable` refusal.
pub(crate) fn reserve_descriptors(files: usize) -> std::io::Result<()> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes one rlimit we own.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // macOS: the kernel holds no more than `kern.maxfilesperproc` whatever
    // the hard limit says (often unlimited), and clamps a higher soft one.
    #[cfg(target_os = "macos")]
    {
        limit.rlim_max = limit.rlim_max.min(max_files_per_process()?);
    }
    let soft = raised(limit.rlim_cur, limit.rlim_max, files)?;
    if soft != limit.rlim_cur {
        limit.rlim_cur = soft;
        // SAFETY: setrlimit reads one rlimit we own.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn max_files_per_process() -> std::io::Result<libc::rlim_t> {
    let mut max: libc::c_int = 0;
    let mut len = size_of::<libc::c_int>();
    // SAFETY: a C name and an int-sized output with its length.
    if unsafe {
        libc::sysctlbyname(
            c"kern.maxfilesperproc".as_ptr(),
            (&raw mut max).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    libc::rlim_t::try_from(max).map_err(|_| std::io::Error::other("kern.maxfilesperproc"))
}

/// The new soft limit (the hard one), or the refusal.
fn raised(soft: u64, hard: u64, files: usize) -> std::io::Result<u64> {
    let need = (files as u64).saturating_mul(2).saturating_add(256);
    if hard < need {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            format!(
                "sealed exact files need {need} open descriptors (2 per file + 256); \
                 the host's hard RLIMIT_NOFILE is {hard}"
            ),
        ));
    }
    Ok(soft.max(hard))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod limit_tests {
    use super::*;
    #[test]
    fn the_soft_limit_rises_to_the_hard_one_or_the_run_is_refused() {
        // The many-files lane: soft 1024, a hard limit well above the need.
        assert_eq!(raised(1024, 524288, 1024).unwrap(), 524288);
        assert_eq!(raised(1024, 2304, 1024).unwrap(), 2304);
        assert_eq!(raised(4096, 4096, 1).unwrap(), 4096);
        // A hard 1024 still serves 384 files, never 385.
        assert_eq!(raised(1024, 1024, 384).unwrap(), 1024);
        let refused = raised(1024, 1024, 385).unwrap_err();
        assert!(refused.to_string().contains("RLIMIT_NOFILE"), "{refused}");
        assert!(raised(1024, 2303, 1024).is_err());
        // This process: the soft limit is the hard one afterwards.
        let mut before = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes one rlimit we own.
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut before) },
            0
        );
        // macOS: the kernel's per-process cap bounds the hard limit.
        #[cfg(target_os = "macos")]
        {
            before.rlim_max = before.rlim_max.min(max_files_per_process().unwrap());
        }
        if before.rlim_max >= 2 * 1024 + 256 {
            reserve_descriptors(1024).unwrap();
            let mut after = before;
            // SAFETY: as above.
            assert_eq!(
                unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut after) },
                0
            );
            assert_eq!(after.rlim_cur, before.rlim_max);
        }
    }
}
