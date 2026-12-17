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
        | CLONE_VFORK;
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
    // no kernel filter, namespace, process or socket is created by this test.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn filter_requires_native_abi_and_recognized_calls_and_arguments() {
        #[cfg(target_arch = "x86_64")]
        let arch = 0xc000003e;
        #[cfg(target_arch = "aarch64")]
        let arch = 0xc00000b7;
        let p = policy();
        let interpret = |abi, nr, arg0, arg1, arg2| {
            let (mut pc, mut acc) = (0usize, 0u32);
            loop {
                let ins = p[pc];
                pc += 1;
                match ins.code {
                    0x20 => {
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
                    0x06 => break ins.k,
                    _ => panic!("unexpected instruction"),
                }
            }
        };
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
        // A static musl peer: truncate() and rename() by path (R7 folder lanes).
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
