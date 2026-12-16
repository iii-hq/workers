//! C: the proxy's confinement, after the roots check and before `READY`.
//!
//! ```text
//! Landlock (ABI >= 3): read beneath RO roots; read, write, create, remove,
//!   truncate, refer beneath RW roots; nothing else by path
//! threads start (they inherit the domain)
//! seccomp (TSYNC, every thread): the calls of serving, nothing more
//! ```
//!
//! Without Landlock ABI 3 the proxy runs on the filter and its `openat2`
//! rules alone (one line on stderr). The filter allows no new process, no
//! socket, no exec and no executable memory; any other call fails with EPERM.
use libc::*;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

type Ins = sock_filter;
const ALLOW: u32 = SECCOMP_RET_ALLOW;
const DENY: u32 = SECCOMP_RET_ERRNO | EPERM as u32;
/// `clone3` cannot be checked by its flags: glibc then tries `clone`.
const NOSYS: u32 = SECCOMP_RET_ERRNO | ENOSYS as u32;
#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xc000_003e; // AUDIT_ARCH_X86_64
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xc000_00b7; // AUDIT_ARCH_AARCH64
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("the folder proxy filter knows the x86-64 and aarch64 ABIs only");
#[cfg(target_endian = "big")]
compile_error!("the folder proxy filter knows little-endian ABIs only");

const fn ins(code: u16, jt: u8, jf: u8, k: u32) -> Ins {
    Ins { code, jt, jf, k }
}
const fn load(offset: u32) -> Ins {
    ins(0x20, 0, 0, offset)
}
const fn eq(k: u32, jt: u8, jf: u8) -> Ins {
    ins(0x15, jt, jf, k)
}
const fn set(k: u32, jt: u8, jf: u8) -> Ins {
    ins(0x45, jt, jf, k)
}
const fn ret(k: u32) -> Ins {
    ins(6, 0, 0, k)
}
/// The low word of argument `n` in `seccomp_data`.
const fn arg(n: u32) -> u32 {
    16 + 8 * n
}

/// `fchmodat2` (Linux 6.6), the same number on x86-64 and aarch64.
const SYS_FCHMODAT2: c_long = 452;

/// Serving: the held stream, control and stderr, the host calls of the
/// operations (each beneath a held root), memory, locks and exit.
pub(super) const CALLS: &[c_long] = &[
    // Held descriptors and the stream.
    SYS_read,
    SYS_write,
    SYS_close,
    SYS_recvfrom,
    SYS_sendto,
    SYS_shutdown,
    SYS_setsockopt,
    SYS_fcntl,
    // The operations (C: read; D: write).
    SYS_openat2,
    SYS_statx,
    SYS_newfstatat,
    SYS_fstat,
    SYS_fstatfs,
    SYS_getdents64,
    SYS_lseek,
    SYS_pread64,
    SYS_pwrite64,
    SYS_ftruncate,
    SYS_fsync,
    SYS_fdatasync,
    SYS_mkdirat,
    SYS_unlinkat,
    SYS_renameat2,
    SYS_fchmod,
    SYS_fchmodat,
    SYS_FCHMODAT2,
    SYS_utimensat,
    // Memory, locks, signals, time, exit.
    SYS_munmap,
    SYS_mremap,
    SYS_brk,
    SYS_madvise,
    SYS_futex,
    SYS_sched_yield,
    SYS_clock_gettime,
    SYS_getrandom,
    SYS_rt_sigreturn,
    SYS_rt_sigprocmask,
    SYS_sigaltstack,
    SYS_restart_syscall,
    SYS_exit,
    SYS_exit_group,
];

pub(super) fn policy() -> Vec<Ins> {
    let mut p = vec![
        load(4),
        eq(ARCH, 1, 0),
        ret(SECCOMP_RET_KILL_PROCESS),
        load(0),
    ];
    for &n in CALLS {
        p.extend([eq(n as u32, 0, 1), ret(ALLOW)]);
    }
    p.extend([eq(SYS_clone3 as u32, 0, 1), ret(NOSYS)]);
    // Memory, never executable.
    for nr in [SYS_mmap, SYS_mprotect] {
        p.extend([
            load(0),
            eq(nr as u32, 0, 3),
            load(arg(2)),
            set(PROT_EXEC as u32, 1, 0),
            ret(ALLOW),
        ]);
    }
    p.push(ret(DENY));
    p
}

const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1;
const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
/// WRITE_FILE, REMOVE_DIR, REMOVE_FILE, MAKE_DIR, MAKE_REG, REFER, TRUNCATE.
const WRITES: u64 = (1 << 1) | (1 << 4) | (1 << 5) | (1 << 7) | (1 << 8) | (1 << 13) | (1 << 14);

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}
#[repr(C, packed)]
struct PathBeneath {
    allowed_access: u64,
    parent_fd: i32,
}

/// The highest Landlock ABI whose rights this code knows. A newer kernel
/// gets the rights of this one: never a guessed right.
const KNOWN_ABI: u32 = 8;

/// Every right Landlock ABI `abi` (>= 3, at most `KNOWN_ABI`) handles, and
/// the attribute size.
fn ruleset(abi: u32) -> (RulesetAttr, usize) {
    let abi = abi.min(KNOWN_ABI);
    let fs_rights = match abi {
        3 | 4 => 15,
        _ => 16,
    };
    let attr = RulesetAttr {
        handled_access_fs: (1 << fs_rights) - 1,
        handled_access_net: if abi >= 4 { 3 } else { 0 },
        scoped: if abi >= 6 { 3 } else { 0 },
    };
    let size = match abi {
        3 => 8,
        4 | 5 => 16,
        _ => size_of::<RulesetAttr>(),
    };
    (attr, size)
}

fn version() -> Result<u32, i32> {
    // SAFETY: the version query reads no attribute.
    let abi = unsafe {
        syscall(
            SYS_landlock_create_ruleset,
            std::ptr::null::<RulesetAttr>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    };
    if abi < 0 {
        return Err(io::Error::last_os_error().raw_os_error().unwrap_or(EINVAL));
    }
    u32::try_from(abi).map_err(|_| EINVAL)
}

/// Landlock for this thread and the threads it starts later: each root
/// with its rights, nothing else by path. `None` when the kernel has no
/// Landlock ABI 3 (one line on stderr).
pub(super) fn landlock(roots: &[(OwnedFd, bool)]) -> io::Result<Option<u32>> {
    let abi = match version() {
        Ok(abi) if abi >= 3 => abi,
        Ok(abi) => return Ok(skip(&format!("ABI {abi}"))),
        Err(e @ (ENOSYS | EOPNOTSUPP | EPERM)) => {
            return Ok(skip(&io::Error::from_raw_os_error(e).to_string()));
        }
        Err(e) => return Err(io::Error::from_raw_os_error(e)),
    };
    let (attr, size) = ruleset(abi);
    // SAFETY: `attr` outlives the call; the kernel reads `size` bytes of it.
    let raw = unsafe { syscall(SYS_landlock_create_ruleset, &attr, size, 0u32) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new ruleset descriptor that nothing else owns.
    let ruleset = unsafe { OwnedFd::from_raw_fd(raw as RawFd) };
    for (fd, read_only) in roots {
        let rule = PathBeneath {
            allowed_access: READ_FILE | READ_DIR | if *read_only { 0 } else { WRITES },
            parent_fd: fd.as_raw_fd(),
        };
        // SAFETY: a packed rule that outlives the call, on our descriptors.
        let rc = unsafe {
            syscall(
                SYS_landlock_add_rule,
                ruleset.as_raw_fd(),
                LANDLOCK_RULE_PATH_BENEATH,
                &rule,
                0u32,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: plain prctl, then the domain on our own ruleset.
    unsafe {
        if prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || syscall(SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0u32) < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(Some(abi))
}

fn skip(why: &str) -> Option<u32> {
    let _ = writeln!(
        io::stderr(),
        "iii folder proxy: Landlock unavailable ({why}); openat2 and the filter alone hold the roots"
    );
    None
}

/// The filter on every thread of the process (TSYNC), or an error.
pub(super) fn seccomp() -> io::Result<()> {
    let mut code = policy();
    let prog = sock_fprog {
        len: code.len().try_into().map_err(io::Error::other)?,
        filter: code.as_mut_ptr(),
    };
    // SAFETY: plain prctl; the kernel copies and checks the program.
    let rc = unsafe {
        if prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(io::Error::last_os_error());
        }
        syscall(
            SYS_seccomp,
            SECCOMP_SET_MODE_FILTER,
            SECCOMP_FILTER_FLAG_TSYNC,
            &prog,
        )
    };
    match rc {
        0 => Ok(()),
        tid if tid > 0 => Err(io::Error::other(format!(
            "seccomp TSYNC: thread {tid} did not sync"
        ))),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_landlock_abi_gets_only_the_known_rights() {
        let (known, known_size) = ruleset(KNOWN_ABI);
        assert_eq!(known.handled_access_fs, (1 << 16) - 1);
        for abi in [KNOWN_ABI + 1, 40] {
            let (attr, size) = ruleset(abi);
            assert_eq!(attr.handled_access_fs, known.handled_access_fs);
            assert_eq!(attr.handled_access_net, known.handled_access_net);
            assert_eq!(attr.scoped, known.scoped);
            assert_eq!(size, known_size);
        }
        assert_eq!(ruleset(3).0.handled_access_fs, (1 << 15) - 1);
    }
}
