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

    /// The kernel's numbers, written out (not taken from `ABIS`): a wrong or
    /// missing entry fails here.
    #[test]
    fn each_abi_refuses_by_the_kernels_numbers() {
        let (sti, linux, tcgets) = (0x5412, 0x541C, libc::TCGETS as u32);
        #[cfg(target_arch = "x86_64")]
        let cases = [
            // x86-64 ioctl, then x32 (514, the bit) and pre-5.4 x32 (514).
            (0xc000_003e, 16, sti, DENY),
            (0xc000_003e, 16, linux, DENY),
            (0xc000_003e, 16, tcgets, ALLOW),
            (0xc000_003e, 514, sti, DENY),
            (0xc000_003e, 0x4000_0202, sti, DENY),
            (0xc000_003e, 0x4000_0202, linux, DENY),
            (0xc000_003e, 0x4000_0202, tcgets, ALLOW),
            (0xc000_003e, 0x4000_0010, sti, DENY),
            (0xc000_003e, 0, sti, ALLOW),
            // i386 ioctl is 54; read is 3.
            (0x4000_0003, 54, sti, DENY),
            (0x4000_0003, 54, linux, DENY),
            (0x4000_0003, 54, tcgets, ALLOW),
            (0x4000_0003, 3, sti, ALLOW),
        ];
        #[cfg(target_arch = "aarch64")]
        let cases = [
            // aarch64 ioctl is 29, read 63; arm EABI ioctl 54, read 3.
            (0xc000_00b7, 29, sti, DENY),
            (0xc000_00b7, 29, linux, DENY),
            (0xc000_00b7, 29, tcgets, ALLOW),
            (0xc000_00b7, 63, sti, ALLOW),
            (0x4000_0028, 54, sti, DENY),
            (0x4000_0028, 54, linux, DENY),
            (0x4000_0028, 54, tcgets, ALLOW),
            (0x4000_0028, 3, sti, ALLOW),
        ];
        for (arch, nr, request, expected) in cases {
            assert_eq!(
                interpret(arch, nr, u64::from(request)),
                expected,
                "{arch:#x} {nr:#x} {request:#x}"
            );
        }
        assert!(ABIS[0].1.contains(&(libc::SYS_ioctl as u32)));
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

    /// The i386 ABI from this 64-bit process (`int 0x80`) under the real
    /// filter. Skipped where the kernel has no IA32 emulation.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_kernel_refuses_tiocsti_through_int_0x80() {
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
            unsafe { libc::_exit(i386_child(&prog)) }
        }
        let mut status = 0;
        // SAFETY: valid out pointer.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        if libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGSEGV {
            eprintln!("no IA32 emulation: int 0x80 step skipped");
            return;
        }
        assert!(libc::WIFEXITED(status), "{status:#x}");
        match libc::WEXITSTATUS(status) {
            0 => {}
            NO_IA32 => eprintln!("no IA32 emulation: int 0x80 step skipped"),
            step => panic!("failed step {step}"),
        }
    }

    #[cfg(target_arch = "x86_64")]
    const NO_IA32: i32 = 9;

    /// 0, `NO_IA32`, or the number of the step that failed.
    #[cfg(target_arch = "x86_64")]
    unsafe fn i386_child(prog: &sock_fprog) -> i32 {
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, prog) != 0
            {
                return 1;
            }
            // i386 getpid (20) passes the filter, and probes the ABI.
            match int80(20, 0, 0) {
                r if r == -libc::ENOSYS => return NO_IA32,
                r if r <= 0 => return 2,
                _ => {}
            }
            // ioctl (54) on fd -1: EBADF without the filter.
            if int80(54, u32::MAX, TIOCSTI) != -libc::EPERM {
                return 3;
            }
            if int80(54, u32::MAX, TIOCLINUX) != -libc::EPERM {
                return 4;
            }
            if int80(54, u32::MAX, libc::TCGETS as u32) != -libc::EBADF {
                return 5;
            }
        }
        0
    }

    /// One i386 syscall: eax = `nr`, ebx = `a`, ecx = `b`, edx = 0.
    #[cfg(target_arch = "x86_64")]
    unsafe fn int80(nr: i32, a: u32, b: u32) -> i32 {
        let ret: i32;
        // SAFETY: rbx is LLVM's, so it is swapped around the trap; the
        // kernel can zero r8-r11 on this path.
        unsafe {
            std::arch::asm!(
                "xchg {a}, rbx",
                "int 0x80",
                "xchg {a}, rbx",
                a = inout(reg) u64::from(a) => _,
                inlateout("eax") nr => ret,
                in("ecx") b,
                in("edx") 0u32,
                lateout("r8") _,
                lateout("r9") _,
                lateout("r10") _,
                lateout("r11") _,
            );
        }
        ret
    }
}
