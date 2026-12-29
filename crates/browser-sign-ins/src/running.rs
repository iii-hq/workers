// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! Whether a browser runs and holds a profile. A lock left behind by a crash
//! doesn't count; one that can't be judged does.

use std::path::Path;

use crate::host::{Host, Os};
use crate::sources::{Browser, Engine};

pub(crate) fn is_running(host: &Host, browser: &Browser, profile: &Path) -> bool {
    match (browser.engine, host.os) {
        // Safari replaces its file in one step, so it may stay open.
        (Engine::Safari, _) => false,
        (Engine::Firefox, Os::Windows) => windows_holds(&profile.join("parent.lock")),
        (Engine::Firefox, _) => firefox_holds(profile),
        // Listed as blocked, never read.
        (Engine::Chromium, Os::Windows) => false,
        // One lock for all profiles, in the folder above them.
        (Engine::Chromium, _) => profile.parent().is_some_and(chromium_holds),
    }
}

/// Windows leaves the file behind, but refuses to open a held one: a sharing
/// or a lock violation.
fn windows_holds(lock: &Path) -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .open(lock)
        .is_err_and(|error| matches!(error.raw_os_error(), Some(32 | 33)))
}

/// `SingletonLock` is a link that points to `<computer>-<process>`.
fn chromium_holds(root: &Path) -> bool {
    match std::fs::read_link(root.join("SingletonLock")) {
        Ok(target) => target
            .to_str()
            .and_then(|target| target.rsplit_once('-'))
            .is_none_or(|(computer, process)| {
                // A home folder can be shared: another computer's process
                // can't be looked at from here.
                computer != unix::computer_name() || unix::may_be_alive(process)
            }),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// `lock` is a link that points to `<address>:<process>`, with a `+` before
/// the process when it also holds a file lock on `.parentlock`.
fn firefox_holds(profile: &Path) -> bool {
    let link = std::fs::read_link(profile.join("lock")).is_ok_and(|target| {
        target
            .to_str()
            .and_then(|target| target.rsplit_once(':'))
            .is_none_or(|(address, process)| {
                !is_this_computer(address)
                    || unix::may_be_alive(process.strip_prefix('+').unwrap_or(process))
            })
    });
    link || unix::is_locked(&profile.join(".parentlock"))
}

/// Only an address of this computer can be bound.
fn is_this_computer(address: &str) -> bool {
    address
        .parse::<std::net::IpAddr>()
        .is_ok_and(|address| std::net::UdpSocket::bind((address, 0)).is_ok())
}

#[cfg(unix)]
mod unix {
    use std::os::fd::AsRawFd;
    use std::path::Path;

    pub(super) fn computer_name() -> String {
        let mut name = [0u8; 256];
        // SAFETY: the buffer is as long as said, one byte of it kept for the
        // zero at the end.
        let result = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
        if result != 0 {
            return String::new();
        }
        let end = name.iter().position(|&byte| byte == 0).unwrap_or(0);
        String::from_utf8_lossy(&name[..end]).into_owned()
    }

    /// Only "no such process" proves a lock old.
    pub(super) fn may_be_alive(process: &str) -> bool {
        let Some(process) = process.parse::<libc::pid_t>().ok().filter(|&id| id > 0) else {
            return true;
        };
        // SAFETY: signal 0 sends nothing, it only checks.
        let result = unsafe { libc::kill(process, 0) };
        result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }

    /// Asks who holds the lock and takes none.
    pub(super) fn is_locked(path: &Path) -> bool {
        let Ok(file) = std::fs::File::open(path) else {
            return false;
        };
        // SAFETY: all zeroes is a valid `flock`: the whole file.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        lock.l_type = libc::F_WRLCK as libc::c_short;
        lock.l_whence = libc::SEEK_SET as libc::c_short;
        // SAFETY: the descriptor is open and `lock` outlives the call.
        let result = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &raw mut lock) };
        result == 0 && lock.l_type != libc::F_UNLCK as libc::c_short
    }
}

/// Never reached: on Windows neither lock is looked at.
#[cfg(not(unix))]
mod unix {
    use std::path::Path;

    pub(super) fn computer_name() -> String {
        String::new()
    }

    pub(super) fn may_be_alive(_: &str) -> bool {
        true
    }

    pub(super) fn is_locked(_: &Path) -> bool {
        false
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// Above every system's highest process number.
    const NOBODY: &str = "2147483646";

    #[test]
    fn a_chromium_lock_counts_unless_its_process_is_gone() {
        let me = std::process::id().to_string();
        let here = unix::computer_name();
        for (target, held) in [
            (format!("{here}-{me}"), true),
            (format!("{here}-{NOBODY}"), false),
            (format!("made-up-computer-{NOBODY}"), true),
            (format!("{here}-x"), true),
            ("nonsense".to_string(), true),
        ] {
            let root = tempfile::tempdir().unwrap();
            symlink(&target, root.path().join("SingletonLock")).unwrap();
            assert_eq!(chromium_holds(root.path()), held, "{target}");
        }
        let root = tempfile::tempdir().unwrap();
        assert!(!chromium_holds(root.path()));
    }

    #[test]
    fn a_firefox_link_counts_unless_its_process_is_gone() {
        let me = std::process::id().to_string();
        for (target, held) in [
            (format!("127.0.0.1:+{me}"), true),
            (format!("127.0.0.1:{me}"), true),
            (format!("127.0.0.1:+{NOBODY}"), false),
            // An address kept for documentation: no computer has it.
            (format!("192.0.2.1:+{NOBODY}"), true),
        ] {
            let profile = tempfile::tempdir().unwrap();
            symlink(&target, profile.path().join("lock")).unwrap();
            assert_eq!(firefox_holds(profile.path()), held, "{target}");
        }
    }

    #[test]
    fn a_firefox_lock_file_alone_says_nothing() {
        let profile = tempfile::tempdir().unwrap();
        std::fs::write(profile.path().join(".parentlock"), "").unwrap();
        assert!(!firefox_holds(profile.path()));
    }
}
