//! Native ABI only. Unknown syscalls (including future namespace APIs and
//! multiplexors such as io_uring) are not implicitly granted. Return ENOSYS for
//! clone3 so libc can fall back to inspectable clone flags. No compat ABI.
use super::unsupported;
use libc::{sock_filter as Ins, sock_fprog};
use std::io;

/// Linux UAPI asm-generic/unistd.h: __NR_renameat. AArch64 keeps it (musl's
/// rename() uses it); the locked libc release omits the symbol.
#[cfg(target_arch = "aarch64")]
const NR_RENAMEAT: libc::c_long = 38;

/// The service gid, after the Uid and Gid rules.
fn service_ids(status: &str) -> io::Result<u32> {
    let ids = |key| -> io::Result<u32> {
        let words: Vec<_> = field(status, key)?.split_whitespace().collect();
        let [real, effective, saved, fs] = words.as_slice() else {
            return Err(unsupported("invalid service identity"));
        };
        let id = real
            .parse::<u32>()
            .map_err(|_| unsupported("invalid service identity"))?;
        if id == 0 || real != effective || real != saved || real != fs {
            return Err(unsupported("privileged or mixed service identity"));
        }
        Ok(id)
    };
    ids("Uid:")?;
    ids("Gid:")
}
fn field<'a>(status: &'a str, key: &str) -> io::Result<&'a str> {
    status
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .ok_or_else(|| unsupported("missing service credentials"))
}
/// Whether Groups holds a group other than `gid`.
fn other_groups(status: &str, gid: u32) -> io::Result<bool> {
    let mut other = false;
    for g in field(status, "Groups:")?.split_whitespace() {
        let g = g
            .parse::<u32>()
            .map_err(|_| unsupported("unexpected supplementary service group"))?;
        other |= g != gid;
    }
    Ok(other)
}
fn service_identity(status: &str) -> io::Result<()> {
    if other_groups(status, service_ids(status)?)? {
        return Err(unsupported("unexpected supplementary service group"));
    }
    Ok(())
}
pub fn verify_entry(status: &str) -> io::Result<()> {
    service_identity(status)?;
    verify_capabilities(status)
}
/// Every entry rule but the Groups one. `Some(gid)`: Groups holds another
/// group, which A drops first (`groups::drop_extra`), then `verify_entry` runs
/// unchanged. `None`: `verify_entry` holds now.
pub fn deferred_groups(status: &str) -> io::Result<Option<u32>> {
    let gid = service_ids(status)?;
    if !other_groups(status, gid)? {
        verify_entry(status)?;
        return Ok(None);
    }
    verify_capabilities(status)?;
    Ok(Some(gid))
}
fn verify_capabilities(status: &str) -> io::Result<()> {
    verify(status, &["CapPrm", "CapEff", "NoNewPrivs"])?;
    // The adapter clears both before this exec; name the cause if one is left.
    verify(status, &["CapInh", "CapAmb"])
        .map_err(|_| unsupported("inheritable or ambient capabilities present"))
}
/// PID 1, inside the jail: every capability set empty, no_new_privs, and
/// no group but the jail's one gid, shown as `0` (as often as the host list
/// held it), or none (`--clear-groups`). Any other group shows as itself or
/// as 65534.
pub fn verify_drop(status: &str) -> io::Result<()> {
    if !field(status, "Groups:")?
        .split_whitespace()
        .all(|g| g == "0")
    {
        return Err(unsupported("PID 1 holds a group other than the jail's"));
    }
    verify(
        status,
        &[
            "CapInh",
            "CapPrm",
            "CapEff",
            "CapBnd",
            "CapAmb",
            "NoNewPrivs",
        ],
    )
}
fn verify(status: &str, keys: &[&str]) -> io::Result<()> {
    for &key in keys {
        let val = status.lines().find_map(|s| {
            s.split_once(':')
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| v.trim())
        });
        let expected = u64::from(key == "NoNewPrivs");
        if val.and_then(|v| u64::from_str_radix(v, 16).ok()) != Some(expected) {
            return Err(unsupported("capability/NoNewPrivs verification failed"));
        }
    }
    Ok(())
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn policy() -> Vec<Ins> {
    use libc::*;
    const ALLOW: u32 = SECCOMP_RET_ALLOW;
    const NO: u32 = SECCOMP_RET_ERRNO | EPERM as u32;
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc00000b7;
    // seccomp_data: native nr at 0, audit arch at 4, little-endian args at 16.
    let ins = |code, jt, jf, k| Ins { code, jt, jf, k };
    let load = |offset| ins(0x20, 0, 0, offset); // LD W ABS
    let eq = |v, jt, jf| ins(0x15, jt, jf, v);
    let ret = |v| ins(0x06, 0, 0, v);
    let mut p = vec![
        load(4),
        eq(ARCH, 1, 0),
        ret(SECCOMP_RET_KILL_PROCESS),
        load(0),
    ];
    let mut simple = |nr: c_long| p.extend([eq(nr as u32, 0, 1), ret(ALLOW)]);
    for nr in [
        SYS_read,
        SYS_write,
        SYS_readv,
        SYS_writev,
        SYS_pread64,
        SYS_pwrite64,
        SYS_close,
        SYS_close_range,
        SYS_lseek,
        SYS_fcntl,
        SYS_fstat,
        SYS_newfstatat,
        SYS_statx,
        SYS_fstatfs,
        SYS_statfs,
        SYS_getdents64,
        SYS_getcwd,
        SYS_chdir,
        SYS_fchdir,
        SYS_openat,
        SYS_readlinkat,
        SYS_faccessat,
        SYS_faccessat2,
        SYS_mkdirat,
        SYS_unlinkat,
        SYS_renameat2,
        SYS_symlinkat,
        SYS_linkat,
        SYS_utimensat,
        SYS_fchownat,
        SYS_fchown,
        SYS_copy_file_range,
        SYS_getxattr,
        SYS_fgetxattr,
        SYS_listxattr,
        SYS_fsync,
        SYS_fdatasync,
        SYS_ftruncate,
        SYS_truncate,
        SYS_umask,
        SYS_dup,
        SYS_dup3,
        SYS_pipe2,
        SYS_ppoll,
        SYS_pselect6,
        SYS_epoll_create1,
        SYS_epoll_ctl,
        SYS_epoll_pwait,
        SYS_eventfd2,
        SYS_timerfd_create,
        SYS_timerfd_settime,
        SYS_timerfd_gettime,
        SYS_getrandom,
        SYS_mmap,
        SYS_mprotect,
        SYS_munmap,
        SYS_mremap,
        SYS_madvise,
        SYS_brk,
        SYS_rt_sigaction,
        SYS_rt_sigprocmask,
        SYS_rt_sigreturn,
        SYS_sigaltstack,
        SYS_rt_sigsuspend,
        SYS_futex,
        SYS_set_tid_address,
        SYS_set_robust_list,
        SYS_rseq,
        SYS_restart_syscall,
        SYS_getpid,
        SYS_getppid,
        SYS_gettid,
        SYS_getuid,
        SYS_geteuid,
        SYS_getgid,
        SYS_getegid,
        SYS_getgroups,
        SYS_getpgid,
        SYS_setpgid,
        SYS_getsid,
        SYS_setsid,
        SYS_sched_yield,
        SYS_sched_getaffinity,
        SYS_clock_gettime,
        SYS_clock_nanosleep,
        SYS_nanosleep,
        SYS_gettimeofday,
        SYS_times,
        SYS_getrusage,
        SYS_uname,
        SYS_prlimit64,
        SYS_execve,
        SYS_exit,
        SYS_exit_group,
        SYS_wait4,
        SYS_waitid,
        SYS_kill,
        SYS_tgkill,
        SYS_connect,
        SYS_bind,
        SYS_listen,
        SYS_accept4,
        SYS_shutdown,
        SYS_sendto,
        SYS_recvfrom,
        SYS_sendmsg,
        SYS_recvmsg,
        // Batches of sendmsg and recvmsg. glibc's getaddrinfo(AF_UNSPEC)
        // sends its A and AAAA queries in one sendmmsg (EPERM: EAI_AGAIN);
        // UDP stacks that batch receives use recvmmsg.
        SYS_sendmmsg,
        SYS_recvmmsg,
        SYS_getsockname,
        SYS_getpeername,
        SYS_getsockopt,
        SYS_setsockopt,
        SYS_sendfile,
    ] {
        simple(nr);
    }
    #[cfg(target_arch = "x86_64")]
    for nr in [
        SYS_arch_prctl,
        SYS_access,
        SYS_open,
        SYS_stat,
        SYS_lstat,
        SYS_readlink,
        SYS_mkdir,
        SYS_rmdir,
        SYS_utimes,
        SYS_chown,
        SYS_lchown,
        SYS_link,
        SYS_symlink,
        SYS_renameat,
        SYS_unlink,
        SYS_rename,
        SYS_dup2,
        SYS_pipe,
        SYS_poll,
        SYS_select,
        SYS_epoll_wait,
        SYS_fork,
        SYS_vfork,
        SYS_getrlimit,
        SYS_time,
        // glibc's getpgrp(): the same as getpgid(0). bash exits without it.
        SYS_getpgrp,
    ] {
        simple(nr);
    }
    #[cfg(target_arch = "aarch64")]
    simple(NR_RENAMEAT);
    p.extend([
        eq(SYS_clone3 as u32, 0, 1),
        ret(SECCOMP_RET_ERRNO | ENOSYS as u32),
    ]);
    // Unknown clone flags are denied, not classified as thread creation. The
    // low byte is the exit signal (1..=64, so no CLONE_NEWTIME bit).
    let allowed_clone = 0x7f
        | CLONE_VM
        | CLONE_FS
        | CLONE_FILES
        | CLONE_SIGHAND
        | CLONE_THREAD
        | CLONE_SYSVSEM
        | CLONE_SETTLS
        | CLONE_PARENT_SETTID
        | CLONE_CHILD_SETTID
        | CLONE_CHILD_CLEARTID
        | CLONE_VFORK
        // musl's pthread_create sets it. Legacy clone() ignores it: its only
        // use is EINVAL with CLONE_PIDFD (refused here), and clone3 is ENOSYS.
        | CLONE_DETACHED;
    p.extend([
        eq(SYS_clone as u32, 0, 4),
        load(16),
        ins(0x45, 0, 1, !allowed_clone as u32),
        ret(NO),
        ret(ALLOW),
    ]);
    // The snapshot copy preserves ordinary mode bits. Never grant set-ID mode
    // changes on a writable host file object.
    #[cfg(target_arch = "x86_64")]
    let chmod = [
        (SYS_fchmod, 24),
        (SYS_fchmodat, 32),
        (SYS_fchmodat2, 32),
        (SYS_chmod, 24),
    ];
    #[cfg(target_arch = "aarch64")]
    let chmod = {
        // Linux UAPI asm-generic/unistd.h: __NR_fchmodat2. The locked libc
        // release omits the AArch64 symbol; keep the same mode-bit check.
        const NR_FCHMODAT2: libc::c_long = 452;
        [(SYS_fchmod, 24), (SYS_fchmodat, 32), (NR_FCHMODAT2, 32)]
    };
    for (nr, offset) in chmod {
        p.extend([
            eq(nr as u32, 0, 4),
            load(offset),
            ins(0x45, 0, 1, 0o6000),
            ret(NO),
            ret(ALLOW),
        ]);
    }
    // Narrow multiplexed interfaces. In particular no raw packet, netlink or
    // non-IP host service families. Only anonymous local socketpairs exist on Linux.
    for (nr, offset, values) in [
        (SYS_socketpair, 16, &[AF_UNIX as u32][..]),
        (SYS_socket, 16, &[AF_UNIX as u32, AF_INET as u32][..]),
        (
            SYS_prctl,
            16,
            &[
                PR_SET_NAME as u32,
                PR_GET_NAME as u32,
                PR_GET_NO_NEW_PRIVS as u32,
            ][..],
        ),
        (
            SYS_ioctl,
            24,
            &[
                FIONBIO as u32,
                FIONREAD as u32,
                TIOCGWINSZ as u32,
                TCGETS as u32,
                // The close-on-exec flag, as fcntl(F_SETFD); CPython sets it so.
                FIOCLEX as u32,
                FIONCLEX as u32,
            ][..],
        ),
    ] {
        p.extend([eq(nr as u32, 0, (values.len() * 2 + 2) as u8), load(offset)]);
        for v in values {
            p.extend([eq(*v, 0, 1), ret(ALLOW)]);
        }
        p.push(ret(NO));
    }
    p.push(ret(NO));
    p
}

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
        // Single-threaded PID 1. Kernel copies and verifies the program before returning.
        if unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog) } < 0 {
            return Err(io::Error::last_os_error());
        }
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err(unsupported("no jail syscall policy for this ABI"))
}

#[cfg(test)]
mod tests {
    use super::*;
    // Interpret only our four classic-BPF instructions against synthetic input;
    // no kernel filter, namespace, process or socket is created by this.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn run(p: &[Ins], abi: u32, nr: u32, args: [u32; 3]) -> u32 {
        traced(p, abi, nr, args).0
    }

    /// The decision, and whether an argument was read on the way.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn traced(p: &[Ins], abi: u32, nr: u32, [arg0, arg1, arg2]: [u32; 3]) -> (u32, bool) {
        let (mut pc, mut acc, mut read) = (0usize, 0u32, false);
        loop {
            let ins = p[pc];
            pc += 1;
            match ins.code {
                0x20 => {
                    read |= ins.k >= 16;
                    acc = match ins.k {
                        0 => nr,
                        4 => abi,
                        16 => arg0,
                        24 => arg1,
                        32 => arg2,
                        _ => panic!("unexpected load"),
                    }
                }
                0x15 | 0x45 => {
                    let yes = if ins.code == 0x15 {
                        acc == ins.k
                    } else {
                        acc & ins.k != 0
                    };
                    pc += usize::from(if yes { ins.jt } else { ins.jf });
                }
                0x06 => break (ins.k, read),
                _ => panic!("unexpected instruction"),
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc00000b7;

    /// Exactly these syscalls pass whatever their arguments, exactly these
    /// read an argument (each has an exact sweep below), and only clone3 is
    /// ENOSYS. A path that reads no argument cannot depend on one.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn exactly_the_listed_syscalls_pass() {
        use libc::*;
        use std::collections::BTreeSet;
        let p = policy();
        let mut always = vec![
            SYS_read,
            SYS_write,
            SYS_readv,
            SYS_writev,
            SYS_pread64,
            SYS_pwrite64,
            SYS_close,
            SYS_close_range,
            SYS_lseek,
            SYS_fcntl,
            SYS_fstat,
            SYS_newfstatat,
            SYS_statx,
            SYS_fstatfs,
            SYS_statfs,
            SYS_getdents64,
            SYS_getcwd,
            SYS_chdir,
            SYS_fchdir,
            SYS_openat,
            SYS_readlinkat,
            SYS_faccessat,
            SYS_faccessat2,
            SYS_mkdirat,
            SYS_unlinkat,
            SYS_renameat2,
            SYS_symlinkat,
            SYS_linkat,
            SYS_utimensat,
            SYS_fchownat,
            SYS_fchown,
            SYS_copy_file_range,
            SYS_getxattr,
            SYS_fgetxattr,
            SYS_listxattr,
            SYS_fsync,
            SYS_fdatasync,
            SYS_ftruncate,
            SYS_truncate,
            SYS_umask,
            SYS_dup,
            SYS_dup3,
            SYS_pipe2,
            SYS_ppoll,
            SYS_pselect6,
            SYS_epoll_create1,
            SYS_epoll_ctl,
            SYS_epoll_pwait,
            SYS_eventfd2,
            SYS_timerfd_create,
            SYS_timerfd_settime,
            SYS_timerfd_gettime,
            SYS_getrandom,
            SYS_mmap,
            SYS_mprotect,
            SYS_munmap,
            SYS_mremap,
            SYS_madvise,
            SYS_brk,
            SYS_rt_sigaction,
            SYS_rt_sigprocmask,
            SYS_rt_sigreturn,
            SYS_sigaltstack,
            SYS_rt_sigsuspend,
            SYS_futex,
            SYS_set_tid_address,
            SYS_set_robust_list,
            SYS_rseq,
            SYS_restart_syscall,
            SYS_getpid,
            SYS_getppid,
            SYS_gettid,
            SYS_getuid,
            SYS_geteuid,
            SYS_getgid,
            SYS_getegid,
            SYS_getgroups,
            SYS_getpgid,
            SYS_setpgid,
            SYS_getsid,
            SYS_setsid,
            SYS_sched_yield,
            SYS_sched_getaffinity,
            SYS_clock_gettime,
            SYS_clock_nanosleep,
            SYS_nanosleep,
            SYS_gettimeofday,
            SYS_times,
            SYS_getrusage,
            SYS_uname,
            SYS_prlimit64,
            SYS_execve,
            SYS_exit,
            SYS_exit_group,
            SYS_wait4,
            SYS_waitid,
            SYS_kill,
            SYS_tgkill,
            SYS_connect,
            SYS_bind,
            SYS_listen,
            SYS_accept4,
            SYS_shutdown,
            SYS_sendto,
            SYS_recvfrom,
            SYS_sendmsg,
            SYS_recvmsg,
            SYS_sendmmsg,
            SYS_recvmmsg,
            SYS_getsockname,
            SYS_getpeername,
            SYS_getsockopt,
            SYS_setsockopt,
            SYS_sendfile,
        ];
        #[cfg(target_arch = "x86_64")]
        always.extend([
            SYS_arch_prctl,
            SYS_access,
            SYS_open,
            SYS_stat,
            SYS_lstat,
            SYS_readlink,
            SYS_mkdir,
            SYS_rmdir,
            SYS_utimes,
            SYS_chown,
            SYS_lchown,
            SYS_link,
            SYS_symlink,
            SYS_renameat,
            SYS_unlink,
            SYS_rename,
            SYS_dup2,
            SYS_pipe,
            SYS_poll,
            SYS_select,
            SYS_epoll_wait,
            SYS_fork,
            SYS_vfork,
            SYS_getrlimit,
            SYS_time,
            SYS_getpgrp,
        ]);
        #[cfg(target_arch = "aarch64")]
        always.push(NR_RENAMEAT);
        // 452 is fchmodat2 on both ABIs.
        let checked = [
            SYS_clone,
            SYS_fchmod,
            SYS_fchmodat,
            452,
            SYS_socketpair,
            SYS_socket,
            SYS_prctl,
            SYS_ioctl,
            #[cfg(target_arch = "x86_64")]
            SYS_chmod,
        ];
        let set = |v: &[c_long]| v.iter().map(|&nr| nr as u32).collect::<BTreeSet<_>>();
        let mut sweep: BTreeSet<u32> = (0..1024).collect();
        // x32 numbers share the x86-64 audit arch.
        #[cfg(target_arch = "x86_64")]
        sweep.extend((0..1024).map(|nr| 0x4000_0000 | nr));
        sweep.extend(p.iter().map(|i| i.k));
        sweep.insert(u32::MAX);
        let (mut allowed, mut read, mut enosys) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for nr in sweep {
            match traced(&p, ARCH, nr, [0; 3]) {
                (_, true) => read.insert(nr),
                (SECCOMP_RET_ALLOW, false) => allowed.insert(nr),
                (d, false) if d == SECCOMP_RET_ERRNO | ENOSYS as u32 => enosys.insert(nr),
                (d, false) => {
                    assert_eq!(d, SECCOMP_RET_ERRNO | EPERM as u32, "syscall {nr}");
                    false
                }
            };
        }
        assert_eq!(allowed, set(&always));
        assert_eq!(read, set(&checked));
        assert_eq!(enosys, set(&[SYS_clone3]));
    }

    /// Each of the 32 single bits of the clone flags and of the chmod mode;
    /// the masked (JSET) check makes this sweep complete.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn exactly_the_listed_clone_flags_and_mode_bits_pass() {
        use libc::*;
        let p = policy();
        let passing = |nr: c_long| {
            (0..32)
                .map(|b| 1u32 << b)
                .filter(|&bit| run(&p, ARCH, nr as u32, [bit; 3]) == SECCOMP_RET_ALLOW)
                .fold(0u32, |all, bit| all | bit)
        };
        // The exit signal byte below CLONE_NEWTIME (0x80), and thread flags.
        let clone = 0x7f
            | CLONE_VM
            | CLONE_FS
            | CLONE_FILES
            | CLONE_SIGHAND
            | CLONE_THREAD
            | CLONE_SYSVSEM
            | CLONE_SETTLS
            | CLONE_PARENT_SETTID
            | CLONE_CHILD_SETTID
            | CLONE_CHILD_CLEARTID
            | CLONE_VFORK
            | CLONE_DETACHED;
        assert_eq!(passing(SYS_clone), clone as u32);
        let chmod = [
            SYS_fchmod,
            SYS_fchmodat,
            452,
            #[cfg(target_arch = "x86_64")]
            SYS_chmod,
        ];
        for nr in chmod {
            assert_eq!(passing(nr), !0o6000, "syscall {nr}");
        }
    }

    /// The matched argument values. A JEQ chain can pass only a value it
    /// names, so every k in the program is a complete sweep; ioctl also
    /// sweeps 0..=0xffff.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn exactly_the_listed_argument_values_pass() {
        use libc::*;
        use std::collections::BTreeSet;
        let p = policy();
        let named: BTreeSet<u32> = p.iter().map(|i| i.k).collect();
        let passing = |nr: c_long, values: &BTreeSet<u32>| {
            values
                .iter()
                .copied()
                .filter(|&v| run(&p, ARCH, nr as u32, [v; 3]) == SECCOMP_RET_ALLOW)
                .collect::<BTreeSet<_>>()
        };
        let set = |v: &[u32]| v.iter().copied().collect::<BTreeSet<_>>();
        assert_eq!(passing(SYS_socketpair, &named), set(&[AF_UNIX as u32]));
        assert_eq!(
            passing(SYS_socket, &named),
            set(&[AF_UNIX as u32, AF_INET as u32])
        );
        let prctl = [PR_SET_NAME, PR_GET_NAME, PR_GET_NO_NEW_PRIVS];
        assert_eq!(passing(SYS_prctl, &named), prctl.map(|o| o as u32).into());
        let mut requests = named.clone();
        requests.extend(0..=0xffff);
        let ioctl = [FIONBIO, FIONREAD, TIOCGWINSZ, TCGETS, FIOCLEX, FIONCLEX];
        assert_eq!(
            passing(SYS_ioctl, &requests),
            ioctl.map(|r| r as u32).into()
        );
    }

    /// Calls the same as allowed ones: glibc's getpgrp() (getpgid(0)) and
    /// the close-on-exec ioctls (fcntl(F_SETFD)). Their neighbours stay out.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn getpgrp_and_the_cloexec_ioctls_pass_and_their_neighbours_do_not() {
        #[cfg(target_arch = "x86_64")]
        let arch = 0xc000003e;
        #[cfg(target_arch = "aarch64")]
        let arch = 0xc00000b7;
        let p = policy();
        let decide =
            |nr: libc::c_long, arg1: libc::c_ulong| run(&p, arch, nr as u32, [0, arg1 as u32, 0]);
        let deny = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
        #[cfg(target_arch = "x86_64")]
        {
            assert_eq!(decide(libc::SYS_getpgrp, 0), libc::SECCOMP_RET_ALLOW);
            assert_eq!(decide(libc::SYS_setreuid, 0), deny);
        }
        assert_eq!(decide(libc::SYS_getpgid, 0), libc::SECCOMP_RET_ALLOW);
        for request in [libc::FIOCLEX, libc::FIONCLEX] {
            assert_eq!(
                decide(libc::SYS_ioctl, request as _),
                libc::SECCOMP_RET_ALLOW
            );
        }
        for request in [libc::FIOASYNC, libc::TCSETS, libc::TIOCSTI] {
            assert_eq!(decide(libc::SYS_ioctl, request as _), deny);
        }
    }

    /// The thread flags of glibc (after clone3's ENOSYS) and musl pass; other
    /// flags, and CLONE_DETACHED with CLONE_PIDFD, stay out.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn libc_thread_clones_pass_and_other_clone_flags_do_not() {
        use libc::*;
        #[cfg(target_arch = "x86_64")]
        let arch = 0xc000003e;
        #[cfg(target_arch = "aarch64")]
        let arch = 0xc00000b7;
        let p = policy();
        let clone = |flags: c_int| run(&p, arch, SYS_clone as u32, [flags as u32, 0, 0]);
        let deny = SECCOMP_RET_ERRNO | EPERM as u32;
        let glibc = CLONE_VM
            | CLONE_FS
            | CLONE_FILES
            | CLONE_SIGHAND
            | CLONE_THREAD
            | CLONE_SYSVSEM
            | CLONE_SETTLS
            | CLONE_PARENT_SETTID
            | CLONE_CHILD_CLEARTID;
        let musl = glibc | CLONE_DETACHED;
        assert_eq!(clone(glibc), SECCOMP_RET_ALLOW);
        assert_eq!(clone(musl), SECCOMP_RET_ALLOW);
        for other in [CLONE_PIDFD, CLONE_NEWUSER, CLONE_NEWNS, CLONE_PTRACE] {
            assert_eq!(clone(musl | other), deny);
            assert_eq!(clone(glibc | other), deny);
        }
    }

    /// glibc's resolver sends the A and AAAA queries of getaddrinfo(AF_UNSPEC)
    /// in one sendmmsg; without it a declared name does not resolve
    /// (EAI_AGAIN). recvmmsg is recvmsg in a batch.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn the_batch_socket_calls_pass() {
        let p = policy();
        for nr in [libc::SYS_sendmmsg, libc::SYS_recvmmsg] {
            assert_eq!(
                run(&p, ARCH, nr as u32, [0; 3]),
                libc::SECCOMP_RET_ALLOW,
                "syscall {nr}"
            );
        }
    }

    /// A thread starts and joins. The test below runs it again under the
    /// policy; in the musl lane this test binary is static musl.
    #[test]
    fn a_thread_starts_and_joins() {
        assert_eq!(std::thread::spawn(|| 7).join().unwrap(), 7);
    }

    /// Two datagrams go in one sendmmsg (with MSG_NOSIGNAL, as glibc's
    /// resolver sends them) and come back in one recvmmsg. The test below
    /// runs it again under the policy. Raw syscalls: 64-bit musl's
    /// sendmmsg() is a loop of sendmsg. Its zeroed pads make the headers the
    /// kernel's on these little-endian ABIs.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn a_datagram_batch_goes_and_comes_back() {
        use std::net::UdpSocket;
        use std::os::fd::AsRawFd;
        fn batch(bufs: &mut [Vec<u8>]) -> (Vec<libc::iovec>, Vec<libc::mmsghdr>) {
            let mut iov: Vec<_> = bufs
                .iter_mut()
                .map(|b| libc::iovec {
                    iov_base: b.as_mut_ptr().cast(),
                    iov_len: b.len(),
                })
                .collect();
            let msgs = iov
                .iter_mut()
                .map(|v| {
                    // SAFETY: an all-zero mmsghdr is valid (no name, no control).
                    let mut m: libc::mmsghdr = unsafe { std::mem::zeroed() };
                    m.msg_hdr.msg_iov = v;
                    m.msg_hdr.msg_iovlen = 1;
                    m
                })
                .collect();
            (iov, msgs)
        }
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        tx.connect(rx.local_addr().unwrap()).unwrap();
        let mut queries = [b"A query".to_vec(), b"AAAA query".to_vec()];
        let (_iov, mut out) = batch(&mut queries);
        // SAFETY: each header points to one live iovec over a live buffer.
        let sent = unsafe {
            libc::syscall(
                libc::SYS_sendmmsg,
                tx.as_raw_fd(),
                out.as_mut_ptr(),
                2 as libc::c_uint,
                libc::MSG_NOSIGNAL,
            )
        };
        assert_eq!(sent, 2, "sendmmsg: {}", io::Error::last_os_error());
        let mut answers = [vec![0u8; 32], vec![0u8; 32]];
        let (_iov, mut inbox) = batch(&mut answers);
        // SAFETY: as above; no timeout (SO_RCVTIMEO bounds each wait).
        let got = unsafe {
            libc::syscall(
                libc::SYS_recvmmsg,
                rx.as_raw_fd(),
                inbox.as_mut_ptr(),
                2 as libc::c_uint,
                0 as libc::c_int,
                std::ptr::null_mut::<libc::timespec>(),
            )
        };
        assert_eq!(got, 2, "recvmmsg: {}", io::Error::last_os_error());
        for ((m, answer), query) in inbox.iter().zip(&answers).zip(&queries) {
            assert_eq!(&answer[..m.msg_len as usize], &query[..]);
        }
    }

    /// The policy on real programs: bash starts (glibc's getpgrp on x86_64),
    /// CPython opens its script (FIOCLEX), and this test binary starts a
    /// thread (musl's CLONE_DETACHED) and sends and receives a datagram batch
    /// (glibc's resolver). A missing program is skipped.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn real_programs_run_under_the_policy() {
        use std::ffi::OsStr;
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Output, Stdio};
        let run = |program: &str, args: &[&OsStr]| -> Option<Output> {
            let mut p = policy();
            let mut cmd = Command::new(program);
            cmd.args(args)
                .env_clear()
                .env("PATH", "/usr/local/bin:/usr/bin:/bin")
                .stdin(Stdio::null());
            // SAFETY: two prctl(2) calls between fork and exec; the program
            // was built before the fork.
            unsafe {
                cmd.pre_exec(move || {
                    let prog = sock_fprog {
                        len: p.len() as u16,
                        filter: p.as_mut_ptr(),
                    };
                    if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                        || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog) != 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            match cmd.output() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    assert!(std::env::var_os("CI").is_none(), "no {program} in CI");
                    eprintln!("skipped: no {program}");
                    None
                }
                output => Some(output.unwrap()),
            }
        };
        let said = |o: &Output| format!("{:?}: {}", o.status, String::from_utf8_lossy(&o.stderr));
        // A pipe, a subshell and a command substitution.
        let shell = r#"x=$(echo a | cat); (test "$x" = a)"#;
        if let Some(o) = run("bash", &["-c".as_ref(), shell.as_ref()]) {
            assert!(o.status.success(), "bash: {}", said(&o));
        }
        let dir = tempfile::tempdir().unwrap();
        let (script, out) = (dir.path().join("main.py"), dir.path().join("x"));
        std::fs::write(&script, "import sys\nopen(sys.argv[1], 'w').write('1')\n").unwrap();
        let args = [
            "-I".as_ref(),
            "-B".as_ref(),
            script.as_os_str(),
            out.as_os_str(),
        ];
        if let Some(o) = run("python3", &args) {
            assert!(o.status.success(), "python3: {}", said(&o));
            assert_eq!(std::fs::read_to_string(&out).unwrap(), "1");
        }
        let me = std::env::current_exe().unwrap();
        for test in [
            "a_thread_starts_and_joins",
            "a_datagram_batch_goes_and_comes_back",
        ] {
            let name = format!("jail::managed::security::tests::{test}");
            let args = [
                name.as_ref(),
                "--exact".as_ref(),
                "--test-threads=1".as_ref(),
            ];
            let o = run(me.to_str().unwrap(), &args).expect("this test binary");
            let out = String::from_utf8_lossy(&o.stdout);
            assert!(o.status.success(), "{test}: {}\n{out}", said(&o));
            assert!(out.contains("1 passed"), "{test}: {out}");
        }
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn filter_requires_native_abi_and_recognized_calls_and_arguments() {
        #[cfg(target_arch = "x86_64")]
        let arch = 0xc000003e;
        #[cfg(target_arch = "aarch64")]
        let arch = 0xc00000b7;
        let p = policy();
        let interpret = |abi, nr, arg0, arg1, arg2| run(&p, abi, nr, [arg0, arg1, arg2]);
        let deny = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
        let decision = |abi, nr, a, b| interpret(abi, nr, a, b, 0);
        // Linux UAPI number 452 on both supported native ABIs.
        for nr in [libc::SYS_fchmodat as u32, 452] {
            assert_eq!(
                interpret(arch, nr, 0, 0o6000, 0o640),
                libc::SECCOMP_RET_ALLOW
            );
            for mode in [0o4640, 0o2640, 0o6640] {
                assert_eq!(interpret(arch, nr, 0, 0, mode), deny);
            }
        }
        assert_eq!(
            decision(arch, libc::SYS_read as u32, 0, 0),
            libc::SECCOMP_RET_ALLOW
        );
        // A static musl peer: truncate() and rename() by path (folder platform tests).
        #[cfg(target_arch = "x86_64")]
        let renameat = libc::SYS_renameat as u32;
        #[cfg(target_arch = "aarch64")]
        let renameat = NR_RENAMEAT as u32;
        for nr in [
            libc::SYS_truncate as u32,
            renameat,
            libc::SYS_renameat2 as u32,
        ] {
            assert_eq!(decision(arch, nr, 0, 0), libc::SECCOMP_RET_ALLOW);
        }
        assert_eq!(
            decision(0, libc::SYS_read as u32, 0, 0),
            libc::SECCOMP_RET_KILL_PROCESS
        );
        assert_eq!(decision(arch, u32::MAX, 0, 0), deny);
        assert_eq!(
            decision(arch, libc::SYS_socket as u32, libc::AF_INET as u32, 0),
            libc::SECCOMP_RET_ALLOW
        );
        assert_eq!(decision(arch, libc::SYS_socket as u32, u32::MAX, 0), deny);
        assert_eq!(
            decision(arch, libc::SYS_clone3 as u32, 0, 0),
            libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32
        );
        // No input injected into a terminal, no console control (the
        // bubblewrap CVE-2017-5226 class); the ioctls a shell needs pass.
        let ioctl = libc::SYS_ioctl as u32;
        for request in [libc::TIOCSTI, libc::TIOCLINUX] {
            assert_eq!(decision(arch, ioctl, 0, request as u32), deny);
            // x32's ioctl on x86-64: not a native number, so refused too.
            #[cfg(target_arch = "x86_64")]
            assert_eq!(decision(arch, 0x4000_0000 | 514, 0, request as u32), deny);
        }
        for request in [libc::TCGETS, libc::TIOCGWINSZ] {
            assert_eq!(
                decision(arch, ioctl, 0, request as u32),
                libc::SECCOMP_RET_ALLOW
            );
        }
    }

    #[test]
    fn service_groups_must_match_the_primary_identity() {
        let status = "Uid: 10 10 10 10\nGid: 20 20 20 20\nGroups:";
        for suffix in ["", " 20"] {
            assert!(service_identity(&format!("{status}{suffix}")).is_ok());
        }
        // Every group counts, not only the first or the last.
        for suffix in [
            " 20 21",
            " 21",
            " invalid",
            " 21 20",
            " 21 20 20",
            " 20 21 20",
        ] {
            assert!(service_identity(&format!("{status}{suffix}")).is_err());
        }
        assert!(service_identity(&status.replace("Groups:", "")).is_err());
        assert!(service_identity(&status.replace("10 10 10 10", "10 10 0 10")).is_err());
    }
    const ENTRY: &str = "Uid:\t10\t10\t10\t10\nGid:\t20\t20\t20\t20\nGroups:\t20\n\
                         CapInh: 0\nCapPrm: 0\nCapEff: 0\nCapBnd: 1ff\nCapAmb: 0\nNoNewPrivs: 1\n";
    /// The entry refuses any other group; only the drop path defers it.
    #[test]
    fn the_entry_refuses_other_groups_and_the_drop_path_defers_only_them() {
        let extra = ENTRY.replace("Groups:\t20", "Groups:\t4 20 27");
        assert!(verify_entry(ENTRY).is_ok());
        assert_eq!(deferred_groups(ENTRY).unwrap(), None);
        let refused = verify_entry(&extra).unwrap_err();
        assert!(refused.to_string().contains("supplementary service group"));
        assert_eq!(deferred_groups(&extra).unwrap(), Some(20));
        // Every other entry rule still holds on the drop path.
        for (from, to) in [
            ("CapEff: 0", "CapEff: 1"),
            ("CapPrm: 0", "CapPrm: 1"),
            ("CapInh: 0", "CapInh: 1"),
            ("CapAmb: 0", "CapAmb: 1"),
            ("NoNewPrivs: 1", "NoNewPrivs: 0"),
            ("Uid:\t10\t10\t10\t10", "Uid:\t0\t0\t0\t0"),
            ("Gid:\t20\t20\t20\t20", "Gid:\t20\t20\t21\t20"),
            ("Groups:\t4 20 27", "Groups:\t4 x"),
            ("Groups:\t4 20 27", ""),
        ] {
            let bad = extra.replace(from, to);
            assert!(deferred_groups(&bad).is_err(), "{from} -> {to}");
            assert!(verify_entry(&bad).is_err(), "{from} -> {to}");
        }
        // The usual path (no other group) holds every entry rule too.
        for (from, to) in [
            ("CapEff: 0", "CapEff: 1"),
            ("CapPrm: 0", "CapPrm: 1"),
            ("CapInh: 0", "CapInh: 1"),
            ("CapAmb: 0", "CapAmb: 1"),
            ("NoNewPrivs: 1", "NoNewPrivs: 0"),
            ("Uid:\t10\t10\t10\t10", "Uid:\t0\t0\t0\t0"),
            ("Gid:\t20\t20\t20\t20", "Gid:\t20\t20\t21\t20"),
            ("Groups:\t20", "Groups:\t20 x"),
        ] {
            let bad = ENTRY.replace(from, to);
            assert!(deferred_groups(&bad).is_err(), "entry: {from} -> {to}");
        }
    }
    #[test]
    fn every_capability_set_and_no_new_privileges_are_required() {
        let good =
            "Groups:\t\nCapInh: 0\nCapPrm: 0\nCapEff: 0\nCapBnd: 0\nCapAmb: 0\nNoNewPrivs: 1\n";
        assert!(verify_drop(good).is_ok());
        assert!(verify_drop(&good.replace("CapBnd: 0", "CapBnd: 200")).is_err());
        assert!(verify_drop(&good.replace("NoNewPrivs: 1", "")).is_err());
    }
    /// PID 1 keeps no group but the jail's: none (`--clear-groups`) or `0`,
    /// the gid mapped to 0, once or more (the entry rule takes `20 20` too).
    /// The kernel may end the list with a space.
    #[test]
    fn pid_1_holds_no_group_but_the_jails() {
        let caps = "CapInh: 0\nCapPrm: 0\nCapEff: 0\nCapBnd: 0\nCapAmb: 0\nNoNewPrivs: 1\n";
        for groups in [
            "Groups:\t\n",
            "Groups:\n",
            "Groups:\t0\n",
            "Groups:\t0 \n",
            "Groups:\t0 0\n",
        ] {
            assert!(
                verify_drop(&format!("{groups}{caps}")).is_ok(),
                "{groups:?}"
            );
        }
        for groups in [
            "Groups:\t65534\n",
            "Groups:\t0 65534\n",
            "Groups:\t65534 0\n",
            "Groups:\t0 0 65534\n",
            "Groups:\t00\n",
            "Groups:\t20\n",
            "Groups:\t1\n",
            "Groups:\tx\n",
        ] {
            let e = verify_drop(&format!("{groups}{caps}")).unwrap_err();
            assert!(
                e.to_string().contains("group other than"),
                "{groups:?}: {e}"
            );
        }
        assert!(verify_drop(caps).is_err(), "no Groups line");
    }
    #[test]
    fn inherited_capabilities_at_entry_are_named() {
        let status = "Uid:\t10\t10\t10\t10\nGid:\t10\t10\t10\t10\nGroups:\t10\n\
                      CapInh: 0\nCapPrm: 0\nCapEff: 0\nCapBnd: 1ff\nCapAmb: 0\nNoNewPrivs: 1\n";
        assert!(verify_entry(status).is_ok());
        let message = |s: &str| verify_entry(s).unwrap_err().to_string();
        for (from, to) in [("CapInh: 0", "CapInh: 200100"), ("CapAmb: 0", "CapAmb: 1")] {
            let inherited = status.replace(from, to);
            assert!(message(&inherited).contains("inheritable or ambient capabilities"));
            let privileged = inherited.replace("CapEff: 0", "CapEff: 1");
            assert!(!message(&privileged).contains("inheritable"));
        }
        assert!(
            !message(&status.replace("NoNewPrivs: 1", "NoNewPrivs: 0")).contains("inheritable")
        );
    }
}
