//! The namespace step of a door payload, with the shortest dumpable window.
//!
//! Every payload sets `PR_SET_DUMPABLE 0` first (design section 12, "Payload
//! memory"), and role `jail` is non-dumpable from its exec anyway (the door
//! runs a mode-0100 copy). But a non-dumpable task cannot write its own
//! `/proc/self/{uid_map,setgroups,gid_map}` after `unshare(CLONE_NEWUSER)`:
//! the kernel (`task_dump_owner`) gives those files to the root of the user
//! namespace of the task's exec (the initial one), which the new namespace
//! never maps, so `open` is EACCES. These functions make the task dumpable
//! for the namespace step only:
//!
//! ```text
//! map lines built (no allocation) ─ dumpable 1 ─ unshare(flags) ─ uid_map ─ setgroups deny ─ gid_map
//!                                        └─ every exit, also on error: dumpable 0, PR_GET_DUMPABLE == 0 or SIGKILL
//! ```
//!
//! Under Yama `ptrace_scope` 1 only an ancestor can attach in that window;
//! an ancestor can already trace the caller before the door's exec, which is
//! the owner-accepted residual. The kernel needs `setgroups` written before
//! `gid_map` only; `uid_map` goes first.

use std::ffi::CStr;
use std::fmt;
use std::io;

/// Why [`enter_user_ns_scoped_dumpable`] failed. The task is non-dumpable
/// whichever it is.
#[derive(Debug)]
pub enum ScopedUserNsError {
    /// `unshare` failed, or `flags` has no `CLONE_NEWUSER` (EINVAL).
    Unshare(io::Error),
    /// An open or write of `uid_map`, `setgroups` or `gid_map` failed.
    Maps(io::Error),
    /// `PR_SET_DUMPABLE 1` failed: no window, nothing else done.
    Dumpable(io::Error),
}

impl fmt::Display for ScopedUserNsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScopedUserNsError::Unshare(e) => write!(f, "unshare (new user namespace): {e}"),
            ScopedUserNsError::Maps(e) => write!(f, "write the id maps: {e}"),
            ScopedUserNsError::Dumpable(e) => write!(f, "prctl(PR_SET_DUMPABLE, 1): {e}"),
        }
    }
}

impl std::error::Error for ScopedUserNsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ScopedUserNsError::Unshare(e)
            | ScopedUserNsError::Maps(e)
            | ScopedUserNsError::Dumpable(e) => Some(e),
        }
    }
}

/// New namespaces (`flags`, which must have `CLONE_NEWUSER`) in which the
/// caller's `uid` and `gid` are 0 and nothing else is mapped (`0 <uid> 1`,
/// `0 <gid> 1`, setgroups `deny`). The caller is single-threaded. On return,
/// whatever the result, the task is non-dumpable.
pub fn enter_user_ns_scoped_dumpable(
    flags: libc::c_int,
    uid: libc::uid_t,
    gid: libc::gid_t,
) -> Result<(), ScopedUserNsError> {
    let uid_line = MapLine::new(0, uid);
    let gid_line = MapLine::new(0, gid);
    scoped(
        flags,
        &[
            (c"/proc/self/uid_map", uid_line.bytes()),
            (c"/proc/self/setgroups", b"deny"),
            (c"/proc/self/gid_map", gid_line.bytes()),
        ],
    )
}

/// A new user namespace that maps the caller's `uid` to itself
/// (`<uid> <uid> 1`) and leaves `setgroups` and `gid_map` to another process
/// (the boot owner's setuid `newgidmap`, which writes the map of a
/// non-dumpable task). The caller is single-threaded. On return, whatever the
/// result, the task is non-dumpable.
pub fn enter_user_ns_own_uid_scoped_dumpable(uid: libc::uid_t) -> Result<(), ScopedUserNsError> {
    let uid_line = MapLine::new(uid, uid);
    scoped(
        libc::CLONE_NEWUSER,
        &[(c"/proc/self/uid_map", uid_line.bytes())],
    )
}

/// The window: dumpable 1, `unshare(flags)`, each write, and nothing more.
fn scoped(flags: libc::c_int, writes: &[(&CStr, &[u8])]) -> Result<(), ScopedUserNsError> {
    let _closed = NonDumpableOnReturn;
    if flags & libc::CLONE_NEWUSER == 0 {
        return Err(ScopedUserNsError::Unshare(io::Error::from_raw_os_error(
            libc::EINVAL,
        )));
    }
    // SAFETY: plain prctl.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 1, 0, 0, 0) } != 0 {
        return Err(ScopedUserNsError::Dumpable(io::Error::last_os_error()));
    }
    // SAFETY: plain unshare.
    if unsafe { libc::unshare(flags) } != 0 {
        return Err(ScopedUserNsError::Unshare(io::Error::last_os_error()));
    }
    for (path, bytes) in writes {
        write_once(path, bytes).map_err(ScopedUserNsError::Maps)?;
    }
    Ok(())
}

/// `bytes` to `path` in one `write` (an id map takes exactly one).
fn write_once(path: &CStr, bytes: &[u8]) -> io::Result<()> {
    // SAFETY: a NUL-terminated path; the fd is closed below.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid buffer of that length; our fd.
    let n = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
    let result = if n < 0 {
        Err(io::Error::last_os_error())
    } else if n as usize != bytes.len() {
        Err(io::ErrorKind::WriteZero.into())
    } else {
        Ok(())
    };
    // SAFETY: our fd.
    unsafe { libc::close(fd) };
    result
}

/// Sets the task non-dumpable when dropped, and kills the process if it
/// stays dumpable: no code runs after the window with the task dumpable.
struct NonDumpableOnReturn;

impl Drop for NonDumpableOnReturn {
    fn drop(&mut self) {
        // SAFETY: plain prctl calls.
        let closed = unsafe {
            libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0
                && libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) == 0
        };
        if !closed {
            const MSG: &[u8] = b"iii: cannot make this process non-dumpable again; killed\n";
            // SAFETY: a static buffer to stderr, then SIGKILL to this
            // process: no core dump of a dumpable process (abort would).
            unsafe {
                libc::write(2, MSG.as_ptr().cast(), MSG.len());
                libc::kill(libc::getpid(), libc::SIGKILL);
                libc::_exit(127);
            }
        }
    }
}

/// `<inside> <outside> 1`, in a buffer built before the window.
struct MapLine {
    buf: [u8; 32],
    len: usize,
}

impl MapLine {
    fn new(inside: u32, outside: u32) -> MapLine {
        let mut line = MapLine {
            buf: [0; 32],
            len: 0,
        };
        line.number(inside);
        line.push(b' ');
        line.number(outside);
        line.push(b' ');
        line.push(b'1');
        line
    }

    fn push(&mut self, byte: u8) {
        self.buf[self.len] = byte;
        self.len += 1;
    }

    fn number(&mut self, mut n: u32) {
        let mut digits = [0u8; 10];
        let mut count = 0;
        loop {
            digits[count] = b'0' + (n % 10) as u8;
            count += 1;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        for i in (0..count).rev() {
            self.push(digits[i]);
        }
    }

    fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_lines_are_decimal_triples() {
        assert_eq!(MapLine::new(0, 1000).bytes(), b"0 1000 1");
        assert_eq!(MapLine::new(0, 0).bytes(), b"0 0 1");
        assert_eq!(MapLine::new(1000, 1000).bytes(), b"1000 1000 1");
        assert_eq!(
            MapLine::new(u32::MAX, u32::MAX).bytes(),
            b"4294967295 4294967295 1"
        );
    }

    /// The child's results, by exit code.
    const MAPPED: i32 = 0;
    /// The window opened, and the host refused the map itself: EPERM under
    /// Ubuntu's AppArmor restriction (no capability in the new namespace).
    const MAP_REFUSED: i32 = 1;
    /// `open` of `uid_map` was EACCES: the task was non-dumpable at the open.
    const NO_WINDOW: i32 = 2;
    const OTHER: i32 = 3;
    const STILL_DUMPABLE: i32 = 4;
    const NO_USERNS: i32 = 5;
    const NOT_NON_DUMPABLE_AT_START: i32 = 6;
    const WRONG_MAP: i32 = 7;
    const EINVAL_REFUSED: i32 = 8;
    /// Added to the result of the mode-0100 copy: an exit 0 of a copy that
    /// ran no test is not [`MAPPED`].
    const COPY_RAN: i32 = 40;

    /// In a forked child (the test harness has threads): `PR_SET_DUMPABLE 0`
    /// first, as every payload, then `step`; the exit code says what happened.
    fn in_child(step: fn() -> Result<(), ScopedUserNsError>, want_map: Option<String>) -> i32 {
        // SAFETY: the child makes plain syscalls, then `_exit`s.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // SAFETY: syscalls on this child's own state, then `_exit`.
            unsafe {
                if libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
                    || libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) != 0
                {
                    libc::_exit(NOT_NON_DUMPABLE_AT_START);
                }
                let result = step();
                if libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) != 0 {
                    libc::_exit(STILL_DUMPABLE);
                }
                let code = match result {
                    Ok(()) => match &want_map {
                        Some(want)
                            if std::fs::read_to_string("/proc/self/uid_map")
                                .map(|m| m.split_whitespace().collect::<Vec<_>>().join(" "))
                                .ok()
                                .as_deref()
                                != Some(want.as_str()) =>
                        {
                            WRONG_MAP
                        }
                        _ => MAPPED,
                    },
                    Err(ScopedUserNsError::Maps(e)) => match e.raw_os_error() {
                        Some(libc::EPERM) => MAP_REFUSED,
                        Some(libc::EACCES) => NO_WINDOW,
                        _ => OTHER,
                    },
                    Err(ScopedUserNsError::Unshare(e))
                        if matches!(e.raw_os_error(), Some(libc::EPERM | libc::ENOSPC)) =>
                    {
                        NO_USERNS
                    }
                    Err(ScopedUserNsError::Unshare(e))
                        if e.raw_os_error() == Some(libc::EINVAL) =>
                    {
                        EINVAL_REFUSED
                    }
                    Err(_) => OTHER,
                };
                libc::_exit(code)
            }
        }
        let mut status = 0;
        // SAFETY: our child; a valid out pointer.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "{status:#x}");
        libc::WEXITSTATUS(status)
    }

    fn uid_gid() -> (u32, u32) {
        // SAFETY: no failure mode.
        unsafe { (libc::getuid(), libc::getgid()) }
    }

    /// From a non-dumpable start the window lets the task open its own
    /// `uid_map`: the map is written (a host that gives user namespaces), or
    /// the host refuses the map itself (EPERM, Ubuntu's restriction without
    /// the door's label), never EACCES at the open. Non-dumpable after.
    #[test]
    fn the_window_lets_a_non_dumpable_task_map_itself() {
        let (uid, _) = uid_gid();
        let code = in_child(
            || {
                let (uid, gid) = uid_gid();
                enter_user_ns_scoped_dumpable(libc::CLONE_NEWUSER | libc::CLONE_NEWNS, uid, gid)
            },
            Some(format!("0 {uid} 1")),
        );
        if code == NO_USERNS {
            eprintln!("[skip] no user namespace here");
            return;
        }
        assert!(matches!(code, MAPPED | MAP_REFUSED), "child result {code}");

        let code = in_child(
            || enter_user_ns_own_uid_scoped_dumpable(uid_gid().0),
            Some(format!("{uid} {uid} 1")),
        );
        assert!(matches!(code, MAPPED | MAP_REFUSED), "child result {code}");
    }

    /// Without the window (the task stays non-dumpable), the same open is
    /// EACCES: what the window fixes. Only where this test runs in the
    /// initial user namespace (not in a container's): elsewhere the root of
    /// the exec's namespace can be this uid.
    #[test]
    fn without_the_window_a_non_dumpable_task_cannot_open_its_map() {
        let map = std::fs::read_to_string("/proc/self/uid_map").unwrap_or_default();
        if map.split_whitespace().collect::<Vec<_>>() != ["0", "0", "4294967295"] {
            eprintln!("[skip] not in the initial user namespace");
            return;
        }
        // A non-dumpable task's /proc files belong to kuid 0: root still opens them.
        if uid_gid().0 == 0 {
            eprintln!("[skip] runs as root");
            return;
        }
        let code = in_child(
            || {
                // SAFETY: plain unshare in the single-threaded child.
                if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0 {
                    return Err(ScopedUserNsError::Unshare(io::Error::last_os_error()));
                }
                let line = MapLine::new(0, uid_gid().0);
                write_once(c"/proc/self/uid_map", line.bytes()).map_err(ScopedUserNsError::Maps)
            },
            None,
        );
        if code == NO_USERNS {
            eprintln!("[skip] no user namespace here");
            return;
        }
        assert_eq!(code, NO_WINDOW);
    }

    const PROBE_ENV: &str = "III_USERNS_PROBE_0100";

    /// The door's role `jail` case: this test binary, copied to a memfd of
    /// mode 0100 (as the door's private copy) and run from it, starts
    /// non-dumpable by the kernel's rule (an unreadable image), and the
    /// window still lets it map itself. The copy runs only this test, sees
    /// [`PROBE_ENV`] (the same name is in its env below) and exits with the
    /// child result.
    #[test]
    fn a_mode_0100_copy_starts_non_dumpable_and_still_maps() {
        if std::env::var_os(PROBE_ENV).is_some() {
            // SAFETY: syscalls on this process's own state, then `_exit`.
            unsafe {
                if libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) == 1 {
                    libc::_exit(COPY_RAN + NOT_NON_DUMPABLE_AT_START);
                }
                libc::_exit(
                    COPY_RAN
                        + in_child(
                            || {
                                let (uid, gid) = uid_gid();
                                enter_user_ns_scoped_dumpable(libc::CLONE_NEWUSER, uid, gid)
                            },
                            Some(format!("0 {} 1", uid_gid().0)),
                        ),
                );
            }
        }
        let suid_dumpable = std::fs::read_to_string("/proc/sys/fs/suid_dumpable");
        if suid_dumpable.as_deref().map(str::trim).ok() == Some("1") {
            eprintln!("[skip] fs.suid_dumpable=1: an unreadable image stays dumpable");
            return;
        }
        let me = std::fs::read("/proc/self/exe").unwrap();
        // SAFETY: a NUL-terminated name; the fd is owned below.
        let mut raw = unsafe {
            libc::memfd_create(c"userns-probe".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_EXEC)
        };
        if raw < 0 {
            // Before Linux 6.3 there is no MFD_EXEC, and every memfd runs.
            // SAFETY: as above.
            raw = unsafe { libc::memfd_create(c"userns-probe".as_ptr(), libc::MFD_CLOEXEC) };
        }
        assert!(raw >= 0, "memfd_create: {}", io::Error::last_os_error());
        // SAFETY: a fresh fd this test owns.
        let image = unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(raw) };
        let mut file = std::fs::File::from(image);
        std::io::Write::write_all(&mut file, &me).unwrap();
        std::fs::File::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o100))
            .unwrap();
        let argv = [
            c"userns-probe".as_ptr(),
            c"--exact".as_ptr(),
            c"userns::tests::a_mode_0100_copy_starts_non_dumpable_and_still_maps".as_ptr(),
            c"--test-threads=1".as_ptr(),
            std::ptr::null(),
        ];
        let envp = [c"III_USERNS_PROBE_0100=1".as_ptr(), std::ptr::null()];
        let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
        // SAFETY: the child only execs or `_exit`s.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // SAFETY: valid NUL-terminated arrays; then `_exit` on failure.
            unsafe {
                libc::syscall(
                    libc::SYS_execveat,
                    fd,
                    c"".as_ptr(),
                    argv.as_ptr(),
                    envp.as_ptr(),
                    libc::AT_EMPTY_PATH,
                );
                libc::_exit(100);
            }
        }
        let mut status = 0;
        // SAFETY: our child; a valid out pointer.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "{status:#x}");
        match libc::WEXITSTATUS(status) - COPY_RAN {
            n if n == 100 - COPY_RAN => {
                eprintln!("[skip] this host does not run a memfd (vm.memfd_noexec)")
            }
            NO_USERNS => eprintln!("[skip] no user namespace here"),
            code => assert!(matches!(code, MAPPED | MAP_REFUSED), "copy's result {code}"),
        }
    }

    /// No `CLONE_NEWUSER`: EINVAL before any window; non-dumpable after.
    #[test]
    fn flags_without_a_user_namespace_are_refused() {
        let code = in_child(
            || enter_user_ns_scoped_dumpable(libc::CLONE_NEWNS, 0, 0),
            None,
        );
        assert_eq!(code, EINVAL_REFUSED);
    }

    /// A start from a dumpable task ends non-dumpable too.
    #[test]
    fn a_dumpable_caller_ends_non_dumpable() {
        // SAFETY: the child makes plain syscalls, then `_exit`s.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // SAFETY: syscalls on this child's own state, then `_exit`.
            unsafe {
                libc::prctl(libc::PR_SET_DUMPABLE, 1, 0, 0, 0);
                let _ = enter_user_ns_scoped_dumpable(libc::CLONE_NEWNS, 0, 0);
                let _ = enter_user_ns_scoped_dumpable(libc::CLONE_NEWUSER, u32::MAX, u32::MAX);
                libc::_exit(libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0));
            }
        }
        let mut status = 0;
        // SAFETY: our child; a valid out pointer.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "{status:#x}");
        assert_eq!(libc::WEXITSTATUS(status), 0);
    }
}
