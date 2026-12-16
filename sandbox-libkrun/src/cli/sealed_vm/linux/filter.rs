//! Linux x86-64 native ABI only. Deny unknown calls, compat ABIs, exec,
//! standalone sockets, namespace changes, ptrace, io_uring and device creation.
//! Thread creation and ioctls are argument-filtered. A kernel/VMM needing a
//! different request fails closed; never retry with an unrestricted filter.
use libc::*;
use std::io;
use std::os::fd::RawFd;

type Ins = sock_filter;
const ALLOW: u32 = SECCOMP_RET_ALLOW;
const DENY: u32 = SECCOMP_RET_ERRNO | EPERM as u32;
const ARCH: u32 = 0xc000003e;
const fn ins(code: u16, jt: u8, jf: u8, k: u32) -> Ins {
    Ins { code, jt, jf, k }
}
fn eq(k: u32, jt: u8, jf: u8) -> Ins {
    ins(0x15, jt, jf, k)
}
fn ret(k: u32) -> Ins {
    ins(6, 0, 0, k)
}
fn load(offset: u32) -> Ins {
    ins(0x20, 0, 0, offset)
}
// Exact x86-64 UAPI command words, including direction and operand size. No
// wildcard on KVMIO and no VFIO, device assignment or nested-state requests.
const IOCTLS: &[u32] = &[
    FIONBIO as u32,
    FIONREAD as u32,
    0xae00,
    0xae01,
    0xc004ae02,
    0xae03,
    0xae04,
    0xc008ae05, // system: version, VM, MSR list, capabilities, mmap and CPUID
    0xae41,
    0x4020ae46,
    0xae47,
    0x4008ae48, // vCPU, memory region, TSS, identity map
    0xae60,
    0x4008ae61,
    0x4008ae6a,
    0x4020ae76,
    0x4040ae77,
    0x4040ae79, // IRQ chip, line, routes, IRQFD, PIT2, IOEVENTFD
    0xae80,
    0x8090ae81,
    0x4090ae82,
    0x8138ae83,
    0x4138ae84, // run and registers
    0xc008ae88,
    0x4008ae89,
    0x41a0ae8d,
    0x8400ae8e,
    0x4400ae8f, // MSR, FPU, LAPIC
    0x4008ae90,
    0x4004ae99,
    0x4020aea5,
    0x4068aea3, // CPUID, MP state, MSI, enable cap
    0x4030ae7b,
    0x8030ae7c,
    0x4008ae93,
    0xaea3,
    0xaea2, // clocks, VAPIC, TSC
];
/// The largest view count whose jumps fit (`SO_SNDTIMEO` skips `k + 1`).
const MAX_VIEWS: usize = u8::MAX as usize - 1;
/// `views`: the view streams (the folder proxy's one stream), each with its
/// own deadlines. A jump offset is one byte, so at most `MAX_VIEWS`.
fn policy(pid: u32, views: &[RawFd]) -> io::Result<Vec<Ins>> {
    let mut p = vec![
        load(4),
        eq(ARCH, 1, 0),
        ret(SECCOMP_RET_KILL_PROCESS),
        load(0),
    ];
    for n in [
        SYS_read,
        SYS_write,
        SYS_readv,
        SYS_writev,
        SYS_pread64,
        SYS_pwrite64,
        SYS_preadv,
        SYS_pwritev,
        SYS_lseek,
        SYS_fsync,
        SYS_fdatasync,
        SYS_close,
        SYS_dup,
        SYS_dup2,
        SYS_dup3,
        SYS_open,
        SYS_openat,
        SYS_openat2,
        SYS_stat,
        SYS_fstat,
        SYS_lstat,
        SYS_newfstatat,
        SYS_statx,
        SYS_access,
        SYS_faccessat,
        SYS_faccessat2,
        SYS_fstatfs,
        SYS_statfs,
        SYS_getdents64,
        SYS_readlink,
        SYS_readlinkat,
        SYS_getcwd,
        SYS_fgetxattr,
        SYS_flistxattr,
        SYS_mmap,
        SYS_mprotect,
        SYS_munmap,
        SYS_mremap,
        SYS_madvise,
        SYS_brk,
        SYS_futex,
        SYS_set_robust_list,
        SYS_rseq,
        SYS_rt_sigaction,
        SYS_rt_sigprocmask,
        SYS_rt_sigreturn,
        SYS_sigaltstack,
        SYS_rt_sigtimedwait,
        SYS_restart_syscall,
        SYS_pipe,
        SYS_pipe2,
        SYS_poll,
        SYS_ppoll,
        SYS_select,
        SYS_pselect6,
        SYS_epoll_create1,
        SYS_epoll_ctl,
        SYS_epoll_wait,
        SYS_epoll_pwait,
        SYS_eventfd2,
        SYS_timerfd_create,
        SYS_timerfd_settime,
        SYS_timerfd_gettime,
        SYS_getrandom,
        SYS_sched_getaffinity,
        SYS_sched_yield,
        SYS_clock_gettime,
        SYS_clock_nanosleep,
        SYS_nanosleep,
        SYS_gettimeofday,
        SYS_getrusage,
        SYS_uname,
        SYS_sysinfo,
        SYS_getpid,
        SYS_gettid,
        SYS_getuid,
        SYS_geteuid,
        SYS_getgid,
        SYS_getegid,
        SYS_getrlimit,
        SYS_exit,
        SYS_exit_group,
        SYS_recvfrom,
        SYS_sendto,
        SYS_shutdown,
        SYS_getsockopt,
        SYS_getsockname,
        SYS_getpeername,
    ] {
        p.extend([eq(n as u32, 0, 1), ret(ALLOW)]);
    }
    p.extend([
        eq(SYS_clone3 as u32, 0, 1),
        ret(SECCOMP_RET_ERRNO | ENOSYS as u32),
    ]);
    const THREAD: u32 = (CLONE_VM
        | CLONE_FS
        | CLONE_FILES
        | CLONE_SIGHAND
        | CLONE_THREAD
        | CLONE_SYSVSEM
        | CLONE_SETTLS
        | CLONE_PARENT_SETTID
        | CLONE_CHILD_CLEARTID) as u32;
    for (nr, offset, allowed) in [
        (SYS_clone, 16, &[THREAD][..]),
        (SYS_tgkill, 16, &[pid]),
        (SYS_prlimit64, 16, &[0]),
        (SYS_prctl, 16, &[PR_SET_NAME as u32, PR_GET_NAME as u32]),
        (
            SYS_fcntl,
            24,
            &[
                F_DUPFD as u32,
                F_DUPFD_CLOEXEC as u32,
                F_GETFD as u32,
                F_SETFD as u32,
                F_GETFL as u32,
                F_SETFL as u32,
            ],
        ),
        (SYS_ioctl, 24, IOCTLS),
        // LiveViewFs copies a bounded reply into an anonymous file for the
        // virtio-fs writer. No huge pages, seals or alternate flag combinations.
        (
            SYS_memfd_create,
            24,
            if !views.is_empty() {
                &[MFD_CLOEXEC][..]
            } else {
                &[][..]
            },
        ),
    ] {
        p.push(eq(nr as u32, 0, (allowed.len() * 2 + 5) as u8));
        // seccomp_data args are u64. Do not grant future high clone flags
        // or rely on a multiplexed syscall truncating the high word.
        p.extend([load(offset + 4), eq(0, 1, 0), ret(DENY), load(offset)]);
        for v in allowed {
            p.extend([eq(*v, 0, 1), ret(ALLOW)]);
        }
        p.push(ret(DENY));
    }
    // Preserve SO_SNDBUF for the packet backend. Only the inherited views
    // need per-frame deadlines; never allow creating or connecting sockets.
    p.extend([
        eq(SYS_setsockopt as u32, 1, 0),
        ret(DENY),
        load(24),
        eq(SOL_SOCKET as u32, 1, 0),
        ret(DENY),
        load(32),
        eq(SO_SNDBUF as u32, 0, 1),
        ret(ALLOW),
    ]);
    if !views.is_empty() {
        let k = u8::try_from(views.len())
            .ok()
            .filter(|&k| usize::from(k) <= MAX_VIEWS)
            .ok_or_else(|| super::unsupported("too many sealed folder views"))?;
        p.extend([
            eq(SO_RCVTIMEO as u32, 1, 0),
            eq(SO_SNDTIMEO as u32, 0, k + 1),
            load(16),
        ]);
        // A match skips the other views and the denial, to the length check.
        for (i, &fd) in views.iter().enumerate() {
            p.push(eq(fd as u32, k - i as u8, 0));
        }
        p.extend([
            ret(DENY),
            load(48),
            eq(size_of::<timeval>() as u32, 0, 1),
            ret(ALLOW),
        ]);
    }
    p.push(ret(DENY));
    Ok(p)
}
pub(super) fn install(views: &[RawFd]) -> io::Result<()> {
    let mut code = policy(std::process::id(), views)?;
    let prog = sock_fprog {
        len: code.len().try_into().map_err(io::Error::other)?,
        filter: code.as_mut_ptr(),
    };
    // SAFETY: kernel copies and verifies the program before returning. TSYNC
    // additionally refuses an incompatible pre-existing thread filter tree.
    if unsafe {
        syscall(
            SYS_seccomp,
            SECCOMP_SET_MODE_FILTER,
            SECCOMP_FILTER_FLAG_TSYNC,
            &prog,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    // Interpret only the four classic BPF instructions emitted above. No test
    // changes a thread's privileges, namespace, resource limits or filter.
    fn decide(arch: u32, n: i64, args: [u32; 3]) -> u32 {
        decide_profile(&[], arch, n, args, 0)
    }
    fn decide_profile(views: &[RawFd], arch: u32, n: i64, args: [u32; 3], len: u32) -> u32 {
        let p = policy(42, views).unwrap();
        let mut pc = 0;
        let mut a = 0;
        loop {
            let i = p[pc];
            pc += 1;
            match i.code {
                0x20 => {
                    a = match i.k {
                        0 => n as u32,
                        4 => arch,
                        20 | 28 => 0,
                        16 => args[0],
                        24 => args[1],
                        32 => args[2],
                        48 => len,
                        _ => panic!(),
                    }
                }
                0x15 => {
                    pc += if a == i.k {
                        i.jt as usize
                    } else {
                        i.jf as usize
                    }
                }
                6 => return i.k,
                _ => panic!(),
            }
        }
    }
    #[test]
    fn no_network_or_process_authority() {
        for nr in [
            SYS_socket,
            SYS_bind,
            SYS_connect,
            SYS_listen,
            SYS_unshare,
            SYS_setns,
            SYS_mount,
            SYS_execve,
            SYS_ptrace,
            SYS_io_uring_setup,
            SYS_pidfd_getfd,
            SYS_kill,
            SYS_clone,
        ] {
            assert_eq!(decide(ARCH, nr, [0; 3]), DENY);
        }
        assert_eq!(decide(ARCH, SYS_tgkill, [41, 1, 9]), DENY);
        assert_eq!(decide(ARCH, SYS_tgkill, [42, 1, 9]), ALLOW);
    }
    #[test]
    fn filtered_io_uses_only_endpoint_deadlines_and_cloexec_buffers() {
        let view: &[RawFd] = &[12];
        let none: &[RawFd] = &[];
        let timeout = |view, fd, opt, len| {
            decide_profile(
                view,
                ARCH,
                SYS_setsockopt,
                [fd, SOL_SOCKET as u32, opt],
                len,
            )
        };
        let len = size_of::<timeval>() as u32;
        for opt in [SO_RCVTIMEO as u32, SO_SNDTIMEO as u32] {
            assert_eq!(timeout(view, 12, opt, len), ALLOW);
            assert_eq!(timeout(view, 11, opt, len), DENY);
            assert_eq!(timeout(view, 12, opt, 0), DENY);
            assert_eq!(timeout(none, 12, opt, len), DENY);
        }
        let buf = |view, flags| decide_profile(view, ARCH, SYS_memfd_create, [0, flags, 0], 0);
        assert_eq!(buf(view, MFD_CLOEXEC), ALLOW);
        assert_eq!(buf(view, MFD_CLOEXEC | MFD_HUGETLB), DENY);
        assert_eq!(buf(none, MFD_CLOEXEC), DENY);
        for nr in [
            SYS_socket,
            SYS_connect,
            SYS_sendmsg,
            SYS_recvmsg,
            SYS_mount,
            SYS_execve,
        ] {
            assert_eq!(decide_profile(view, ARCH, nr, [0; 3], 0), DENY);
        }
    }
    /// Every folder's endpoint, and only those, gets its deadlines.
    #[test]
    fn each_folder_view_and_only_those_take_deadlines() {
        let len = size_of::<timeval>() as u32;
        for k in [1, 2, 5, MAX_VIEWS] {
            let views: Vec<RawFd> = (0..k as RawFd).map(|i| 40 + 2 * i).collect();
            let timeout = |fd, opt, len| {
                decide_profile(
                    &views,
                    ARCH,
                    SYS_setsockopt,
                    [fd, SOL_SOCKET as u32, opt],
                    len,
                )
            };
            for opt in [SO_RCVTIMEO as u32, SO_SNDTIMEO as u32] {
                for &fd in &views {
                    assert_eq!(timeout(fd as u32, opt, len), ALLOW, "{k} views, fd {fd}");
                    assert_eq!(timeout(fd as u32, opt, len - 1), DENY);
                    assert_eq!(timeout(fd as u32 + 1, opt, len), DENY);
                }
                assert_eq!(timeout(39, opt, len), DENY);
            }
            // Other options keep their own rule: only SO_SNDBUF, on any socket.
            assert_eq!(timeout(views[0] as u32, SO_RCVBUF as u32, len), DENY);
            assert_eq!(timeout(7, SO_SNDBUF as u32, 0), ALLOW);
        }
        let too_many: Vec<RawFd> = (0..=MAX_VIEWS as RawFd).map(|i| 40 + i).collect();
        assert!(policy(42, &too_many).is_err());
    }
    #[test]
    fn exact_native_requests_only() {
        assert_eq!(decide(ARCH, SYS_ioctl, [0, 0xae80, 0]), ALLOW);
        assert_eq!(decide(ARCH, SYS_ioctl, [0, 0x1000ae80, 0]), DENY);
        assert_eq!(decide(ARCH, SYS_read | 0x40000000, [0; 3]), DENY);
        assert_eq!(
            decide(0x40000003, SYS_read, [0; 3]),
            SECCOMP_RET_KILL_PROCESS
        );
        assert_eq!(
            decide(
                ARCH,
                SYS_setsockopt,
                [0, SOL_SOCKET as u32, SO_SNDBUF as u32]
            ),
            ALLOW
        );
        assert_eq!(decide(ARCH, SYS_setsockopt, [0, 0, SO_SNDBUF as u32]), DENY);
    }
}
