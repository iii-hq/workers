//! The plain jail's syscall filter (`iii-jail run`): no input injected into
//! a terminal (`TIOCSTI`, the bubblewrap CVE-2017-5226 class) and no console
//! control (`TIOCLINUX`), on every ABI the kernel runs for this binary's
//! arch. Everything else is allowed. PID 1 installs it after
//! `no_new_privs`, before the shell dispatcher: every command inherits it.
//!
//! ```text
//! arch ──┬─ native (x86-64 and x32, or aarch64) ─┐
//!        ├─ compat (i386, or arm EABI) ───────────┼─ ioctl? ── request ─┬─ TIOCSTI, TIOCLINUX: EPERM
//!        └─ any other: EPERM                      └─ else: allow        └─ else: allow
//! ```
use libc::{sock_filter as Ins, sock_fprog};
use std::io;

/// asm-generic/ioctls.h: the same values on x86 and arm.
pub(super) const TIOCSTI: u32 = 0x5412;
pub(super) const TIOCLINUX: u32 = 0x541C;

#[cfg(target_arch = "x86_64")]
const X32: u32 = 0x4000_0000;

/// Each audit arch the kernel runs for this binary's arch, with its ioctl
/// numbers.
#[cfg(target_arch = "x86_64")]
const ABIS: [(u32, &[u32]); 2] = [
    // x86-64, and x32: the same arch with `X32` in nr. x32's ioctl is 514;
    // 16 | X32 is no x32 call (ENOSYS), and 514 without the bit reached it
    // before Linux 5.4: both checked all the same.
    (0xc000_003e, &[16, 514, X32 | 16, X32 | 514]),
    // i386: a 32-bit binary, or `int 0x80`.
    (0x4000_0003, &[54]),
];
#[cfg(target_arch = "aarch64")]
const ABIS: [(u32, &[u32]); 2] = [
    (0xc000_00b7, &[29]),
    // arm EABI, on a kernel with 32-bit support.
    (0x4000_0028, &[54]),
];

const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
const DENY: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn policy() -> Vec<Ins> {
    let ins = |code, jt, jf, k| Ins { code, jt, jf, k };
    let load = |offset| ins(0x20, 0, 0, offset); // LD W ABS
    let eq = |v, jt| ins(0x15, jt, 0, v); // JEQ K
    let ret = |v| ins(0x06, 0, 0, v); // RET K
    // The arch dispatch, one block per ABI, then the request check.
    let mut at = 1 + ABIS.len() + 1;
    let blocks: Vec<usize> = ABIS
        .iter()
        .map(|(_, nrs)| {
            let start = at;
            at += 1 + nrs.len() + 1;
            start
        })
        .collect();
    let check = at;
    let jump = |from: usize, to: usize| u8::try_from(to - from - 1).expect("a short program");
    // seccomp_data: nr at 0, audit arch at 4, little-endian args at 16.
    let mut p = vec![load(4)];
    for ((arch, _), start) in ABIS.iter().zip(&blocks) {
        p.push(eq(*arch, jump(p.len(), *start)));
    }
    p.push(ret(DENY));
    for (_, nrs) in ABIS {
        p.push(load(0));
        for nr in nrs {
            p.push(eq(*nr, jump(p.len(), check)));
        }
        p.push(ret(ALLOW));
    }
    assert_eq!(p.len(), check);
    // The request: the low 32 bits of arg 1 (the kernel's `unsigned int`).
    p.extend([
        load(24),
        eq(TIOCSTI, 2),
        eq(TIOCLINUX, 1),
        ret(ALLOW),
        ret(DENY),
    ]);
    p
}

/// Install [`policy`] on the calling thread and all it starts. The caller
/// is single-threaded and has set `no_new_privs`.
pub fn install() -> io::Result<()> {
    #[cfg(all(
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        let mut p = policy();
        let prog = sock_fprog {
            len: p.len() as u16,
            filter: p.as_mut_ptr(),
        };
        // SAFETY: the kernel copies and checks the program before it returns.
        if unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog) } < 0 {
            return Err(io::Error::last_os_error());
        }
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no jail syscall filter for this ABI",
    ))
}

#[cfg(all(
    test,
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod tests {
    use super::*;

    /// Runs the program on synthetic input; no kernel filter.
    fn interpret(arch: u32, nr: u32, request: u64) -> u32 {
        let p = policy();
        let (mut pc, mut acc) = (0usize, 0u32);
        loop {
            let ins = p[pc];
            pc += 1;
            match ins.code {
                0x20 => {
                    acc = match ins.k {
                        0 => nr,
                        4 => arch,
                        24 => request as u32,
                        _ => panic!("unexpected load"),
                    }
                }
                0x15 => pc += usize::from(if acc == ins.k { ins.jt } else { ins.jf }),
                0x06 => break ins.k,
                _ => panic!("unexpected instruction"),
            }
        }
    }

    #[test]
    fn the_libc_values_match() {
        assert_eq!(TIOCSTI, libc::TIOCSTI as u32);
        assert_eq!(TIOCLINUX, libc::TIOCLINUX as u32);
    }

    #[test]
    fn injection_and_console_ioctls_are_eperm_on_every_abi() {
        let refused = [TIOCSTI, TIOCLINUX];
        let allowed = [
            libc::TCGETS as u32,
            libc::TIOCGWINSZ as u32,
            libc::TIOCSCTTY as u32,
            libc::FIONREAD as u32,
        ];
        for (arch, nrs) in ABIS {
            for &nr in nrs {
                for r in refused {
                    assert_eq!(interpret(arch, nr, r.into()), DENY, "{arch:#x} {nr:#x}");
                    // Only the low 32 bits count, as in the kernel.
                    assert_eq!(
                        interpret(arch, nr, 0xffff_0000_0000_0000 | u64::from(r)),
                        DENY
                    );
                }
                for r in allowed {
                    assert_eq!(interpret(arch, nr, r.into()), ALLOW, "{arch:#x} {nr:#x}");
                }
            }
            // Any other call, whatever its arguments.
            for nr in [0, 1, 3, 39, 59, 222, 435] {
                if !nrs.contains(&nr) {
                    assert_eq!(interpret(arch, nr, TIOCSTI.into()), ALLOW);
                }
            }
        }
        #[cfg(target_arch = "x86_64")]
        for nr in [X32 | 39, X32 | 59] {
            assert_eq!(interpret(0xc000_003e, nr, TIOCSTI.into()), ALLOW);
        }
        // An arch the kernel does not run for us: EPERM, never a kill.
        assert_eq!(interpret(0, 16, 0), DENY);
        assert!(
            policy()
                .iter()
                .all(|i| i.code != 0x06 || matches!(i.k, ALLOW | DENY))
        );
    }

    /// In a forked child: the kernel takes the program, and a pty that is
    /// the child's own controlling terminal still refuses TIOCSTI with EPERM
    /// (without the filter: success, or EIO under `legacy_tiocsti=0`).
    #[test]
    fn the_kernel_refuses_tiocsti_on_the_callers_own_terminal() {
        let mut p = policy();
        let prog = sock_fprog {
            len: p.len() as u16,
            filter: p.as_mut_ptr(),
        };
        // SAFETY: the child makes raw syscalls only, then `_exit`.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // SAFETY: raw syscalls on this child's own state.
            unsafe { libc::_exit(child(&prog)) }
        }
        let mut status = 0;
        // SAFETY: valid out pointer.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "{status:#x}");
        assert_eq!(libc::WEXITSTATUS(status), 0, "failed step");
    }

    /// 0, or the number of the step that failed.
    unsafe fn child(prog: &sock_fprog) -> i32 {
        let errno = || io::Error::last_os_error().raw_os_error().unwrap_or(0);
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, prog) != 0
            {
                return 1;
            }
            let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
            let master = libc::open(c"/dev/ptmx".as_ptr(), flags);
            let unlock: libc::c_int = 0;
            if master < 0 || libc::ioctl(master, libc::TIOCSPTLCK, &unlock) != 0 {
                return 2;
            }
            let slave = libc::ioctl(master, libc::TIOCGPTPEER, flags);
            if slave < 0 || libc::setsid() < 0 || libc::ioctl(slave, libc::TIOCSCTTY, 0) != 0 {
                return 3;
            }
            let mut termios: libc::termios = std::mem::zeroed();
            if libc::ioctl(slave, libc::TCGETS, &mut termios) != 0 {
                return 4;
            }
            let byte = b'x';
            if libc::ioctl(slave, libc::TIOCSTI, &byte) == 0 || errno() != libc::EPERM {
                return 5;
            }
            let mut sub = [0u8; 2];
            if libc::ioctl(slave, libc::TIOCLINUX, sub.as_mut_ptr()) == 0 || errno() != libc::EPERM
            {
                return 6;
            }
            #[cfg(target_arch = "x86_64")]
            {
                for nr in [X32 | 514, X32 | 16] {
                    let r = libc::syscall(libc::c_long::from(nr), slave, TIOCSTI, &byte);
                    if r == 0 || errno() != libc::EPERM {
                        return 7;
                    }
                }
                // Another x32 ioctl passes the filter (ENOSYS where the
                // kernel has no x32).
                let r = libc::syscall(libc::c_long::from(X32 | 514), slave, libc::TCGETS, &termios);
                if r != 0 && errno() == libc::EPERM {
                    return 8;
                }
            }
        }
        0
    }
}
