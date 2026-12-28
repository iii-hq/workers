// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent B1. The second layer of the sealed VMM on macOS (P30-P35,
//! P39, P45): what namespaces, seccomp and the cgroup do on Linux.
use super::unsupported;
use std::ffi::{CStr, CString, OsStr};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

unsafe extern "C" {
    fn sandbox_init(
        profile: *const libc::c_char,
        flags: u64,
        errorbuf: *mut *mut libc::c_char,
    ) -> libc::c_int;
    fn sandbox_free_error(errorbuf: *mut libc::c_char);
    fn issetugid() -> libc::c_int;
}

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// `main`'s first statement for `__sealed-vmm`: `ptrace(PT_DENY_ATTACH)`,
/// stderr to `/dev/null`, refuse euid 0 and a set-ID binary. `false` only
/// when a step fails (the caller exits 1). Other modes: `true`, no change.
pub(in crate::cli::sealed_vm) fn deny_attach_first(arg1: Option<&OsStr>) -> bool {
    if arg1 != Some(OsStr::new(crate::cli::sealed_vm::VMM_MODE)) {
        return true;
    }
    // SAFETY: raw syscalls on this process only, before any other code runs.
    unsafe {
        // A process already traced is ended by the kernel here (ENOTSUP
        // exit); any other failure is refused by the caller.
        libc::ptrace(libc::PT_DENY_ATTACH, 0, std::ptr::null_mut(), 0) == 0
            && quiet_stderr()
            && unprivileged()
    }
}

/// No root, and no set-ID exec (P34): the VMM runs as the plain user.
fn unprivileged() -> bool {
    // SAFETY: scalar identity queries.
    unsafe {
        let (uid, euid, gid, egid) = (
            libc::getuid(),
            libc::geteuid(),
            libc::getgid(),
            libc::getegid(),
        );
        uid != 0 && euid != 0 && uid == euid && gid == egid && issetugid() == 0
    }
}

/// fd 2 on /dev/null, inherited by nothing else.
///
/// # Safety
/// Raw syscalls that replace fd 2; call before any other code uses it.
unsafe fn quiet_stderr() -> bool {
    // SAFETY: open, dup2 and close on descriptors this function owns.
    unsafe {
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
        if null < 0 {
            return false;
        }
        if null == 2 {
            // fd 2 was closed: the new descriptor is fd 2 itself.
            return libc::fcntl(2, libc::F_SETFD, 0) == 0;
        }
        let moved = libc::dup2(null, 2) == 2;
        libc::close(null);
        moved
    }
}

/// P39: kqueue `EVFILT_PROC NOTE_EXIT` on `parent`, then `getppid()` must
/// still be `parent`. The returned kqueue is the VMM's parent watch.
pub(in crate::cli::sealed_vm) fn watch_parent(parent: i32) -> io::Result<OwnedFd> {
    if parent <= 1 {
        return Err(unsupported("sealed VMM parent watch"));
    }
    // SAFETY: kqueue makes a new descriptor; nothing else owns it.
    let kq = unsafe { libc::kqueue() };
    check(kq)?;
    // SAFETY: kqueue returned a fresh descriptor.
    let kq = unsafe { OwnedFd::from_raw_fd(kq) };
    // SAFETY: scalar fcntl on our own descriptor. One thread: no exec races.
    check(unsafe { libc::fcntl(kq.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) })?;
    // SAFETY: kevent is plain data.
    let mut ev: libc::kevent = unsafe { std::mem::zeroed() };
    ev.ident = parent as usize;
    ev.filter = libc::EVFILT_PROC;
    ev.flags = libc::EV_ADD | libc::EV_ONESHOT;
    ev.fflags = libc::NOTE_EXIT;
    // SAFETY: one change, no event list.
    let armed = unsafe {
        libc::kevent(
            kq.as_raw_fd(),
            &ev,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    // ESRCH: the parent is gone already.
    check(armed)?;
    // Armed first, then checked: a parent that died before the arm is seen
    // here (reparented), one that dies after is seen by the kqueue.
    // SAFETY: scalar query.
    if unsafe { libc::getppid() } != parent {
        return Err(io::Error::other("sealed boot owner disconnected"));
    }
    Ok(kq)
}

/// Blocks until the parent watched by `kq` exits, or the kqueue fails.
fn wait_parent_exit(kq: &OwnedFd) {
    loop {
        // SAFETY: kevent is plain data.
        let mut out: libc::kevent = unsafe { std::mem::zeroed() };
        // SAFETY: one writable event, no changes, no timeout.
        let n = unsafe {
            libc::kevent(
                kq.as_raw_fd(),
                std::ptr::null(),
                0,
                &mut out,
                1,
                std::ptr::null(),
            )
        };
        if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return;
    }
}

/// A thread that ends the VMM (`_exit`) when the parent exits, or when its
/// kqueue fails. Start it after the descriptor and thread checks.
pub(in crate::cli::sealed_vm) fn exit_with_parent(kq: OwnedFd) -> io::Result<()> {
    std::thread::Builder::new()
        .name("parent-watch".into())
        .spawn(move || {
            wait_parent_exit(&kq);
            // SAFETY: _exit runs no handlers: the VM ends with its parent.
            unsafe { libc::_exit(1) };
        })
        .map(drop)
}

/// P45: `RLIMIT_CORE 0`, `RLIMIT_NOFILE 2048` + `held` (the workspace
/// snapshot's files; or the hard limit, when lower). Both soft and hard:
/// the VMM cannot raise them again.
pub(in crate::cli::sealed_vm) fn limits(held: usize) -> io::Result<()> {
    let set = |resource, value: libc::rlim_t| {
        // SAFETY: rlimit is plain data.
        let mut now: libc::rlimit = unsafe { std::mem::zeroed() };
        // SAFETY: a writable rlimit.
        check(unsafe { libc::getrlimit(resource, &mut now) })?;
        let value = value.min(now.rlim_max);
        let new = libc::rlimit {
            rlim_cur: value,
            rlim_max: value,
        };
        // SAFETY: a valid rlimit.
        check(unsafe { libc::setrlimit(resource, &new) })
    };
    set(libc::RLIMIT_CORE, 0)?;
    set(libc::RLIMIT_NOFILE, 2048 + held as libc::rlim_t)
}

/// Lowers `RLIMIT_NOFILE` (soft and hard) to 2048 + `held`: once the
/// snapshot is read, the room left for it goes (P45).
pub(in crate::cli::sealed_vm) fn lower_nofile(held: usize) -> io::Result<()> {
    // SAFETY: rlimit is plain data.
    let mut now: libc::rlimit = unsafe { std::mem::zeroed() };
    // SAFETY: a writable rlimit.
    check(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut now) })?;
    let value = (2048 + held as libc::rlim_t).min(now.rlim_max);
    let new = libc::rlimit {
        rlim_cur: value,
        rlim_max: value,
    };
    // SAFETY: a valid rlimit.
    check(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &new) })
}

/// The VMM's open descriptors (`PROC_PIDLISTFDS`), sorted.
pub(in crate::cli::sealed_vm) fn open_fds() -> io::Result<Vec<RawFd>> {
    let size = std::mem::size_of::<libc::proc_fdinfo>();
    let mut room = 64;
    loop {
        // SAFETY: proc_fdinfo is plain data.
        let mut list: Vec<libc::proc_fdinfo> = vec![unsafe { std::mem::zeroed() }; room];
        let bytes = (room * size) as libc::c_int;
        // SAFETY: a writable buffer of `bytes` bytes for this process.
        let got = unsafe {
            libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDLISTFDS,
                0,
                list.as_mut_ptr().cast(),
                bytes,
            )
        };
        if got <= 0 {
            return Err(io::Error::last_os_error());
        }
        if got < bytes {
            let mut fds: Vec<RawFd> = list[..got as usize / size]
                .iter()
                .map(|f| f.proc_fd)
                .collect();
            fds.sort_unstable();
            return Ok(fds);
        }
        room *= 2;
        if room > 4096 {
            return Err(unsupported("unaccounted VMM descriptors"));
        }
    }
}

/// The VMM's thread count (`PROC_PIDTASKINFO`).
pub(in crate::cli::sealed_vm) fn threads() -> io::Result<i32> {
    // SAFETY: proc_taskinfo is plain data.
    let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    // SAFETY: a writable proc_taskinfo for this process.
    let got = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTASKINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    if got != size {
        return Err(io::Error::last_os_error());
    }
    Ok(info.pti_threadnum)
}

/// `sandbox_init` with `profile` (Seatbelt SBPL text). A failure is the
/// `F` stage (`VmStage::Seccomp`): no VM runs.
pub(in crate::cli::sealed_vm) fn apply_profile(profile: &str) -> io::Result<()> {
    let text = CString::new(profile).map_err(|_| unsupported("invalid Seatbelt profile"))?;
    let mut error: *mut libc::c_char = std::ptr::null_mut();
    // SAFETY: a NUL-terminated profile and a writable error pointer.
    let rc = unsafe { sandbox_init(text.as_ptr(), 0, &mut error) };
    if rc == 0 {
        return Ok(());
    }
    let why = if error.is_null() {
        "unknown".to_owned()
    } else {
        // SAFETY: sandbox_init set a NUL-terminated message it owns.
        let why = unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: the buffer came from sandbox_init.
        unsafe { sandbox_free_error(error) };
        why
    };
    Err(io::Error::other(format!(
        "Seatbelt refused the sealed VMM profile: {why}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In a forked child (one thread, raw syscalls): `step`'s exit code.
    fn in_child(step: impl FnOnce() -> i32) -> i32 {
        // SAFETY: the child runs `step` and `_exit`.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork");
        if pid == 0 {
            let code = step();
            unsafe { libc::_exit(code) };
        }
        let mut status = 0;
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "child status {status:#x}");
        libc::WEXITSTATUS(status)
    }

    #[test]
    fn only_the_vmm_mode_denies_attach_and_moves_stderr() {
        let stderr_is_null = || {
            let (mut fd2, mut null) = unsafe {
                (
                    std::mem::zeroed::<libc::stat>(),
                    std::mem::zeroed::<libc::stat>(),
                )
            };
            let ok = unsafe {
                libc::fstat(2, &mut fd2) == 0 && libc::stat(c"/dev/null".as_ptr(), &mut null) == 0
            };
            ok && fd2.st_rdev == null.st_rdev && fd2.st_mode & libc::S_IFMT == libc::S_IFCHR
        };
        let vmm = OsStr::new(crate::cli::sealed_vm::VMM_MODE);
        let code = in_child(|| {
            // fd 2 a pipe first.
            let mut p = [0; 2];
            if unsafe { libc::pipe(p.as_mut_ptr()) } != 0 || unsafe { libc::dup2(p[1], 2) } != 2 {
                return 8;
            }
            if !deny_attach_first(Some(vmm)) {
                return 9;
            }
            // A second PT_DENY_ATTACH still succeeds; a tracer cannot attach
            // (proved on the Mac by the ptrace probe, not here).
            if stderr_is_null() { 0 } else { 1 }
        });
        assert_eq!(code, 0);
        for other in [None, Some("__sealed-boot"), Some("serve")] {
            let code = in_child(|| {
                let mut p = [0; 2];
                if unsafe { libc::pipe(p.as_mut_ptr()) } != 0 || unsafe { libc::dup2(p[1], 2) } != 2
                {
                    return 8;
                }
                if !deny_attach_first(other.map(OsStr::new)) {
                    return 9;
                }
                if stderr_is_null() { 0 } else { 1 }
            });
            assert_eq!(code, 1, "{other:?}");
        }
    }

    #[test]
    fn a_snapshot_gets_room_for_its_files() {
        let code = in_child(|| {
            if limits(64 * 1024).is_err() {
                return 9;
            }
            let mut r: libc::rlimit = unsafe { std::mem::zeroed() };
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) };
            // The hard limit of the runner can be lower.
            if r.rlim_cur < 2048 || r.rlim_max != r.rlim_cur {
                return 1;
            }
            let before = r.rlim_cur;
            if lower_nofile(10).is_err() {
                return 2;
            }
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) };
            if r.rlim_cur != 2058.min(before) || r.rlim_max != r.rlim_cur {
                return 3;
            }
            0
        });
        assert_eq!(code, 0);
    }

    #[test]
    fn limits_are_hard_and_low() {
        let code = in_child(|| {
            if limits(0).is_err() {
                return 9;
            }
            let mut r: libc::rlimit = unsafe { std::mem::zeroed() };
            unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut r) };
            if r.rlim_cur != 0 || r.rlim_max != 0 {
                return 1;
            }
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) };
            if r.rlim_cur > 2048 || r.rlim_max > 2048 {
                return 2;
            }
            // Raising it again is refused.
            let up = libc::rlimit {
                rlim_cur: 4096,
                rlim_max: 4096,
            };
            if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &up) } == 0 {
                return 3;
            }
            0
        });
        assert_eq!(code, 0);
    }

    #[test]
    fn the_parent_watch_needs_the_real_parent() {
        let me = unsafe { libc::getpid() };
        let code = in_child(|| {
            let ok = watch_parent(me).is_ok();
            // Not our parent: refused after arming.
            let other = watch_parent(1).is_err();
            let gone = watch_parent(i32::MAX).is_err();
            if ok && other && gone { 0 } else { 1 }
        });
        assert_eq!(code, 0);
    }

    #[test]
    fn the_watch_wakes_when_the_parent_exits() {
        // A middle process forks the watcher, then exits; the watcher
        // reports through a pipe whether it was still alive later.
        let mut p = [0; 2];
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        let code = in_child(|| {
            let middle = unsafe { libc::getpid() };
            let pid = unsafe { libc::fork() };
            if pid == 0 {
                unsafe { libc::close(p[0]) };
                let Ok(kq) = watch_parent(middle) else {
                    unsafe { libc::_exit(7) };
                };
                unsafe { libc::write(p[1], b"a".as_ptr().cast(), 1) };
                // No thread in a forked test child: wait here, as the
                // watch thread does. Returns only once the middle exited.
                wait_parent_exit(&kq);
                let parent = unsafe { libc::getppid() };
                let byte = if parent == middle { b"z" } else { b"x" };
                unsafe { libc::write(p[1], byte.as_ptr().cast(), 1) };
                unsafe { libc::_exit(0) };
            }
            // Let the watch arm, then die.
            let mut b = [0u8; 1];
            unsafe { libc::read(p[0], b.as_mut_ptr().cast(), 1) };
            0
        });
        assert_eq!(code, 0);
        unsafe { libc::close(p[1]) };
        let mut rest = Vec::new();
        let mut f = unsafe { std::fs::File::from_raw_fd(p[0]) };
        io::Read::read_to_end(&mut f, &mut rest).unwrap();
        // The watcher woke only after its parent was gone (reparented).
        assert_eq!(rest, b"x");
    }

    #[test]
    fn inventory_and_threads_are_read() {
        let fds = open_fds().unwrap();
        assert!(fds.contains(&0) || fds.contains(&1) || fds.contains(&2));
        assert!(threads().unwrap() >= 1);
    }

    #[test]
    fn a_bad_profile_is_refused_with_its_reason() {
        let code = in_child(|| match apply_profile("(version 1)(no-such-rule)") {
            Err(e) if e.to_string().contains("Seatbelt") => 0,
            _ => 1,
        });
        assert_eq!(code, 0);
        // The real profile compiles and holds: the child cannot read a file.
        let code = in_child(|| {
            if apply_profile(crate::cli::sealed_vm::macos::VMM_PROFILE).is_err() {
                return 9;
            }
            let fd = unsafe { libc::open(c"/etc/hosts".as_ptr(), libc::O_RDONLY) };
            if fd >= 0 { 1 } else { 0 }
        });
        assert_eq!(code, 0);
    }
}
