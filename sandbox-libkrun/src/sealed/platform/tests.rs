// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Facade checks that need no VM. Linux runs them in CI; the macOS bodies
//! join them as they land (the `sandbox-libkrun-macos` job).

use super::*;
#[cfg(target_os = "linux")]
use std::{fs::File, os::fd::AsFd};

#[cfg(target_os = "linux")]
#[test]
fn identity_of_this_process() {
    let host = host_id().unwrap();
    assert!(!host.boot.is_empty());
    let me = proc_id(std::process::id()).unwrap().unwrap();
    assert_eq!(me.state, ProcState::Live);
    assert_eq!(
        proc_id(std::process::id()).unwrap().unwrap().start,
        me.start
    );
    assert!(memory_footprint(std::process::id()).unwrap().unwrap() > 0);
}

#[cfg(target_os = "linux")]
#[test]
fn descriptors_are_close_on_exec() {
    let cloexec = |fd: BorrowedFd<'_>| {
        nix::fcntl::FdFlag::from_bits_truncate(
            nix::fcntl::fcntl(fd, nix::fcntl::FcntlArg::F_GETFD).unwrap(),
        )
        .contains(nix::fcntl::FdFlag::FD_CLOEXEC)
    };
    let (a, b) = stream_pair().unwrap();
    let (c, d) = datagram_pair().unwrap();
    let (r, w) = pipe().unwrap();
    for fd in [
        a.as_fd(),
        b.as_fd(),
        c.as_fd(),
        d.as_fd(),
        r.as_fd(),
        w.as_fd(),
    ] {
        assert!(cloexec(fd));
    }
    // Not re-entrant on macOS: taken alone, around other spawns.
    let _taken = fd_lock();
}

#[cfg(target_os = "linux")]
#[test]
fn the_beneath_walk_takes_plain_names_only_and_no_link() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("a")).unwrap();
    std::fs::write(dir.path().join("a/f"), b"x").unwrap();
    std::os::unix::fs::symlink("a", dir.path().join("l")).unwrap();
    let root = File::open(dir.path()).unwrap();
    let open = |rel: &str| {
        open_beneath(
            root.as_fd(),
            Path::new(rel),
            OFlag::O_RDONLY,
            Mode::empty(),
            true,
        )
    };
    open("a/f").unwrap();
    open("a/./f").unwrap();
    // A lone `.` reopens the folder itself.
    let again = open(".").unwrap();
    assert!(File::from(again).metadata().unwrap().is_dir());
    for refused in ["", "./a", "..", "a/../a/f", "/etc/hosts", "l/f", "l"] {
        assert!(open(refused).is_err(), "{refused}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn file_rules_on_a_plain_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = File::open(dir.path()).unwrap();
    assert_eq!(fs_refusal(root.as_fd()).unwrap(), None);
    assert!(!others_may_write_acl(root.as_fd()).unwrap());
    assert_eq!(privacy_refusal(dir.path()).unwrap(), None);
    assert!(mount_id(root.as_fd()).is_ok());
    assert_eq!(
        fd_path(root.as_fd()).unwrap(),
        dir.path().canonicalize().unwrap()
    );
    let id = (0, 0);
    for name in [&b".iii"[..], b".III", b".iii.", b".Iii .", b".iii "] {
        assert!(hidden_iii(root.as_fd(), name, id).unwrap(), "{name:?}");
        assert!(iii_alias(root.as_fd(), name).unwrap(), "{name:?}");
    }
    for name in [&b"iii"[..], b".iiii", b"..iii", b"a.iii"] {
        assert!(!hidden_iii(root.as_fd(), name, id).unwrap(), "{name:?}");
        assert!(!iii_alias(root.as_fd(), name).unwrap(), "{name:?}");
    }
    std::fs::create_dir(dir.path().join(".iii")).unwrap();
    let meta = std::fs::metadata(dir.path().join(".iii")).unwrap();
    use std::os::unix::fs::MetadataExt;
    assert!(is_iii_object(root.as_fd(), (meta.dev(), meta.ino())).unwrap());
    assert!(!is_iii_object(root.as_fd(), (meta.dev(), meta.ino() + 1)).unwrap());
}

/// The test binary itself, in a mode that runs no test: it starts, the kept
/// descriptor reaches it (EOF once it exits), and it is reaped once.
#[cfg(target_os = "linux")]
#[test]
fn a_clean_spawn_runs_this_build_and_is_reaped_once() {
    let (r, w) = pipe().unwrap();
    let args = [OsStr::new("no_test_has_this_name")];
    let mut child = spawn_clean(Spawn {
        mode: OsStr::new("--exact"),
        args: &args,
        keep: &[(w.as_fd(), 7)],
        new_group: true,
    })
    .unwrap();
    drop(w);
    assert!(child.wait().unwrap().success());
    assert!(child.wait().unwrap().success());
    child.kill().unwrap();
    // The child's copy of the write end closed at its exit: EOF.
    let mut rest = Vec::new();
    std::io::Read::read_to_end(&mut File::from(r), &mut rest).unwrap();
    assert!(rest.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn a_clean_spawn_refuses_a_bad_keep_list_before_the_fork() {
    let (_r, w) = pipe().unwrap();
    let spawn = |keep: &[(BorrowedFd<'_>, RawFd)]| {
        spawn_clean(Spawn {
            mode: OsStr::new("--exact"),
            args: &[],
            keep,
            new_group: false,
        })
        .map(|_| ())
        .unwrap_err()
        .kind()
    };
    let invalid = io::ErrorKind::InvalidInput;
    assert_eq!(spawn(&[(w.as_fd(), 7), (w.as_fd(), 7)]), invalid);
    assert_eq!(spawn(&[(w.as_fd(), -1)]), invalid);
    // SAFETY: fd 0 outlives the call; it is only compared, never used.
    let stdin = unsafe { BorrowedFd::borrow_raw(0) };
    assert_eq!(spawn(&[(stdin, 7)]), invalid);
}

#[test]
// `CleanChild` reaps it.
#[allow(clippy::zombie_processes)]
fn a_killed_child_ends_by_signal() {
    let child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let mut child = CleanChild::from_pid(child.id()).unwrap();
    assert_eq!(child.try_wait().unwrap(), None);
    child.kill().unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
}

#[test]
fn pid_zero_is_no_child() {
    assert!(CleanChild::from_pid(0).is_err());
    assert!(CleanChild::from_pid(u32::MAX).is_err());
}

#[test]
fn unsupported_is_typed() {
    assert_eq!(unsupported("x").kind(), io::ErrorKind::Unsupported);
}
