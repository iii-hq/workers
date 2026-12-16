//! `__jail-view` confinement, applied after the issuer admits the view and
//! before the first kernel request. Worker requests reach the vendored FUSE
//! decoder in this host process, so it keeps only what serving needs: read
//! and write its FUSE device, bounded frames on the issuer endpoint, memory.
//!
//! ```text
//! connect (issuer admits) -> Landlock: no rule -> seccomp: allow-list -> serve
//! ```
//!
//! The filter refuses every path-based call, so no path access holds even
//! without Landlock. Landlock, the second layer, refuses reading, writing,
//! creating, removing and executing by path (not `O_PATH`, stat, access,
//! readlink, chdir, chmod, chown, xattr or utime). Held fds stay usable.
//! Without Landlock (ENOSYS; EOPNOTSUPP when off; EPERM from an outer
//! filter) the view runs on the filter alone. The filter is native ABI only
//! (x86-64, aarch64): any other call fails with EPERM. Never retry without it.
use libc::*;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

type Ins = sock_filter;
const ALLOW: u32 = SECCOMP_RET_ALLOW;
const DENY: u32 = SECCOMP_RET_ERRNO | EPERM as u32;
#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xc000_003e; // AUDIT_ARCH_X86_64
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xc000_00b7; // AUDIT_ARCH_AARCH64
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("the jail view filter knows the x86-64 and aarch64 ABIs only");
// `ARCH` and the argument word offsets are little-endian.
#[cfg(target_endian = "big")]
compile_error!("the jail view filter knows little-endian ABIs only");

const fn ins(code: u16, jt: u8, jf: u8, k: u32) -> Ins {
    Ins { code, jt, jf, k }
}
const fn load(offset: u32) -> Ins {
    ins(0x20, 0, 0, offset) // BPF_LD | BPF_W | BPF_ABS
}
const fn eq(k: u32, jt: u8, jf: u8) -> Ins {
    ins(0x15, jt, jf, k) // BPF_JMP | BPF_JEQ | BPF_K
}
const fn set(k: u32, jt: u8, jf: u8) -> Ins {
    ins(0x45, jt, jf, k) // BPF_JMP | BPF_JSET | BPF_K
}
const fn ge(k: u32, jt: u8, jf: u8) -> Ins {
    ins(0x35, jt, jf, k) // BPF_JMP | BPF_JGE | BPF_K
}
const fn and(k: u32) -> Ins {
    ins(0x54, 0, 0, k) // BPF_ALU | BPF_AND | BPF_K
}
const fn ret(k: u32) -> Ins {
    ins(6, 0, 0, k) // BPF_RET | BPF_K
}
/// seccomp_data: nr at 0, arch at 4, the low word of argument `n` at 16 + 8n.
const fn arg(n: u32) -> u32 {
    16 + 8 * n
}

/// The futex operations of std and libc locks; only the private and clock
/// flags may be set (the kernel's mask also passes the robust-list flags).
const FUTEX_OPS: [c_int; 4] = [FUTEX_WAIT, FUTEX_WAKE, FUTEX_WAIT_BITSET, FUTEX_WAKE_BITSET];
const FUTEX_FLAGS: c_int = FUTEX_PRIVATE_FLAG | FUTEX_CLOCK_REALTIME;

/// Calls whose arguments reach nothing the process does not hold: IO on held
/// descriptors (the device, the reply copy `preadv` reads), allocation, its
/// own signal return, mask and stack, its clock and randomness, and exit.
const PLAIN: &[c_long] = &[
    SYS_read,
    SYS_preadv,
    SYS_write,
    SYS_close,
    SYS_munmap,
    SYS_mremap,
    SYS_brk,
    SYS_madvise,
    SYS_clock_gettime,
    SYS_getrandom,
    SYS_rt_sigreturn,
    SYS_rt_sigprocmask,
    SYS_sigaltstack,
    SYS_restart_syscall,
    SYS_exit,
    SYS_exit_group,
];

/// The exact-file client waits on its two held lanes (glibc `poll`: the
/// poll call on x86-64, ppoll on aarch64).
#[cfg(target_arch = "x86_64")]
const WAIT: &[c_long] = &[SYS_poll, SYS_ppoll];
#[cfg(target_arch = "aarch64")]
const WAIT: &[c_long] = &[SYS_ppoll];

/// What a confined view serves, so which calls beyond its devices it makes.
#[derive(Clone, Copy)]
pub(super) enum Serves {
    /// The folders view: bounded frames on its issuer endpoints, the fds
    /// `first..first + count`, one per folder.
    Folders { first: RawFd, count: usize },
    /// Exact files: reads and writes on the two mediated lanes, and waits.
    Files,
}

fn policy(serves: Serves) -> Vec<Ins> {
    let mut p = vec![
        load(4),
        eq(ARCH, 1, 0),
        ret(SECCOMP_RET_KILL_PROCESS),
        load(0),
    ];
    for &n in PLAIN {
        p.extend([eq(n as u32, 0, 1), ret(ALLOW)]);
    }
    let endpoints = match serves {
        Serves::Folders { first, count } => {
            let first = first as u32;
            Some((first, first.saturating_add(count as u32)))
        }
        Serves::Files => {
            for &n in WAIT {
                p.extend([eq(n as u32, 0, 1), ret(ALLOW)]);
            }
            None
        }
    };
    if let Some(fds) = endpoints {
        endpoint_calls(&mut p, fds);
    }
    // Each block reloads the number; a mismatch inside one falls to the next.
    let mut block = |nr: c_long, checks: &[(u32, u32)]| {
        let n = checks.len() as u8;
        p.extend([load(0), eq(nr as u32, 0, 2 * n + 1)]);
        for (i, &(offset, value)) in checks.iter().enumerate() {
            p.extend([load(offset), eq(value, 0, 2 * (n - 1 - i as u8) + 1)]);
        }
        p.push(ret(ALLOW));
    };
    if endpoints.is_some() {
        // `LiveViewFs::read` copies a bounded reply into an anonymous file for
        // the server's writer. No huge pages, seals or other flags.
        block(SYS_memfd_create, &[(arg(1), MFD_CLOEXEC)]);
    }
    // std's debug check that a dropped descriptor is still open.
    block(SYS_fcntl, &[(arg(1), F_GETFD as u32)]);
    // Wait and wake only: no PI, requeue or wake-op.
    let skip = FUTEX_OPS.len() as u8 + 4;
    p.extend([
        load(0),
        eq(SYS_futex as u32, 0, skip),
        load(arg(1)),
        and(!FUTEX_FLAGS as u32),
    ]);
    for (i, op) in FUTEX_OPS.into_iter().enumerate() {
        p.push(eq(op as u32, (FUTEX_OPS.len() - i) as u8, 0));
    }
    p.push(ret(DENY));
    p.push(ret(ALLOW));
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

/// The calls of the folders view on its endpoints, the fds `lo..hi` only:
/// the issuer frame deadlines (`Frame::read`, `Frame::write`), the frames
/// themselves, and the shutdown after a lost frame.
fn endpoint_calls(p: &mut Vec<Ins>, (lo, hi): (u32, u32)) {
    // One call: `nr`, its fd argument in `lo..hi`, then `checks` equal. A
    // mismatch anywhere falls to the next block.
    let mut block = |nr: c_long, checks: &[(u32, u32)]| {
        // 2 (nr) + 3 (range) + 2 per check, then the return at `len`. A
        // jump from index `i` past the return is `len - i`.
        let len = 5 + 2 * checks.len() as u8;
        p.extend([
            load(0),
            eq(nr as u32, 0, len - 1),
            load(arg(0)),
            ge(lo, 0, len - 3),
            ge(hi, len - 4, 0),
        ]);
        for (i, &(offset, value)) in checks.iter().enumerate() {
            p.extend([load(offset), eq(value, 0, len - 6 - 2 * i as u8)]);
        }
        p.push(ret(ALLOW));
    };
    for opt in [SO_RCVTIMEO, SO_SNDTIMEO] {
        block(
            SYS_setsockopt,
            &[
                (arg(1), SOL_SOCKET as u32),
                (arg(2), opt as u32),
                (arg(4), size_of::<timeval>() as u32),
            ],
        );
    }
    block(SYS_shutdown, &[]);
    // `UnixStream::read`: recv(fd, buf, len, 0) from the peer only.
    block(
        SYS_recvfrom,
        &[
            (arg(3), 0),
            (arg(4), 0),
            (arg(4) + 4, 0),
            (arg(5), 0),
            (arg(5) + 4, 0),
        ],
    );
    // `UnixStream::write`: send(fd, buf, len, MSG_NOSIGNAL) to the peer only.
    block(
        SYS_sendto,
        &[
            (arg(3), MSG_NOSIGNAL as u32),
            (arg(4), 0),
            (arg(4) + 4, 0),
            (arg(5), 0),
        ],
    );
}

const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1;
/// `struct landlock_ruleset_attr` (ABI 6 size).
#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

/// Every right Landlock ABI `abi` handles, and the attribute size it reads.
/// A newer ABI gets the newest rights known here, which it accepts.
fn ruleset(abi: u32) -> (RulesetAttr, usize) {
    let fs_rights = match abi {
        1 => 13,     // EXECUTE .. MAKE_SYM
        2 => 14,     // + REFER
        3 | 4 => 15, // + TRUNCATE
        5..=8 => 16, // + IOCTL_DEV
        _ => 17,     // + RESOLVE_UNIX (ABI 9)
    };
    let attr = RulesetAttr {
        handled_access_fs: (1 << fs_rights) - 1,
        // BIND_TCP | CONNECT_TCP (ABI 4).
        handled_access_net: if abi >= 4 { 3 } else { 0 },
        // ABSTRACT_UNIX_SOCKET | SIGNAL (ABI 6).
        scoped: if abi >= 6 { 3 } else { 0 },
    };
    let size = match abi {
        1..=3 => 8,
        4 | 5 => 16,
        _ => size_of::<RulesetAttr>(),
    };
    (attr, size)
}

/// Version-query errors that mean the view runs without Landlock: none in
/// the kernel (ENOSYS), switched off (EOPNOTSUPP), or refused by an outer
/// filter of a container runtime or service manager (EPERM).
const UNAVAILABLE: [(i32, &str); 3] = [
    (ENOSYS, "ENOSYS"),
    (EOPNOTSUPP, "EOPNOTSUPP"),
    (EPERM, "EPERM"),
];

/// The one stderr line when the view runs without Landlock.
fn skipped(name: &str) -> String {
    format!("iii jail view: Landlock unavailable ({name}); the syscall filter alone refuses paths")
}
/// The one stderr line when the view must not start.
fn refused(errno: i32) -> String {
    format!(
        "iii jail view: Landlock query failed: {}; the view does not start",
        io::Error::from_raw_os_error(errno)
    )
}
fn unavailable(errno: i32) -> Option<&'static str> {
    UNAVAILABLE
        .iter()
        .find(|&&(e, _)| e == errno)
        .map(|&(_, name)| name)
}

/// The kernel's Landlock ABI version, or the version query's errno.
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

/// What a version query means for the view: `Ok(None)` Landlock applies,
/// `Ok(Some(notice))` the view runs on the filter alone, `Err(line)` the
/// view would refuse to start.
fn probe_for(query: Result<u32, i32>) -> Result<Option<String>, String> {
    match query {
        Ok(_) => Ok(None),
        Err(errno) => unavailable(errno)
            .map(|name| Some(skipped(name)))
            .ok_or_else(|| refused(errno)),
    }
}

/// The trusted side's probe: the boot owner prints its line before it
/// starts `__jail-view`, whose own stderr stays /dev/null.
pub(super) fn probe() -> Result<Option<String>, String> {
    probe_for(version())
}

/// Landlock with no rule: no read, write, create, remove or execute by
/// path, no TCP bind or connect, and (ABI 6) no abstract socket or signal
/// outside the domain. `None` when Landlock is unavailable; then the notice
/// goes to this process's stderr.
fn landlock() -> io::Result<Option<u32>> {
    let abi = match version() {
        Ok(abi) => abi,
        Err(errno) => {
            let Some(name) = unavailable(errno) else {
                return Err(io::Error::from_raw_os_error(errno));
            };
            use std::io::Write;
            let _ = writeln!(io::stderr(), "{}", skipped(name));
            return Ok(None);
        }
    };
    let (attr, size) = ruleset(abi);
    // SAFETY: `attr` outlives the call; the kernel reads `size` bytes of it.
    let raw = unsafe { syscall(SYS_landlock_create_ruleset, &attr, size, 0u32) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new ruleset descriptor that nothing else owns.
    let ruleset = unsafe { OwnedFd::from_raw_fd(raw as RawFd) };
    use std::os::fd::AsRawFd;
    // SAFETY: plain syscall on our descriptor; no-new-privileges is set.
    if unsafe { syscall(SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0u32) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(abi))
}

fn seccomp(serves: Serves) -> io::Result<()> {
    let mut code = policy(serves);
    let prog = sock_fprog {
        len: code.len().try_into().map_err(io::Error::other)?,
        filter: code.as_mut_ptr(),
    };
    // SAFETY: the kernel copies and checks the program before it returns.
    // TSYNC applies it to every thread, or fails.
    let rc = unsafe {
        syscall(
            SYS_seccomp,
            SECCOMP_SET_MODE_FILTER,
            SECCOMP_FILTER_FLAG_TSYNC,
            &prog,
        )
    };
    match rc {
        0 => Ok(()),
        // A TSYNC failure returns the thread that could not sync, no errno.
        tid if tid > 0 => Err(io::Error::other(format!(
            "seccomp TSYNC: thread {tid} did not sync"
        ))),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Confine this process for serving. The Landlock ABI is returned (`None`:
/// the kernel has no Landlock).
pub(super) fn confine(serves: Serves) -> io::Result<Option<u32>> {
    // SAFETY: plain prctl; required before an unprivileged filter or domain.
    if unsafe { prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let abi = landlock()?;
    seccomp(serves)?;
    Ok(abi)
}

#[cfg(test)]
mod tests;
