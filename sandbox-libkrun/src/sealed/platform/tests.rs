// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Facade checks that need no VM. Linux runs them in CI; the macOS bodies
//! join them as they land (the `sandbox-libkrun-macos` job).

use super::*;
use std::{fs::File, os::fd::AsFd};

#[test]
fn identity_of_this_process() {
    let host = host_id().unwrap();
    assert!(!host.boot.is_empty());
    assert_eq!(host_id().unwrap(), host);
    #[cfg(target_os = "macos")]
    {
        assert_eq!(host.pidns, 0);
        // `IOPlatformUUID`: 36 characters, upper-case hex and hyphens.
        let machine = host.machine.as_deref().unwrap();
        assert_eq!(machine.len(), 36, "{machine}");
        assert!(
            machine
                .bytes()
                .all(|b| b == b'-' || b.is_ascii_digit() || b.is_ascii_uppercase())
        );
    }
    // The same machine and boot as `ioreg` and `sysctl` show them.
    #[cfg(target_os = "macos")]
    {
        let run = |cmd: &str, args: &[&str]| {
            let out = std::process::Command::new(cmd).args(args).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        let ioreg = run("/usr/sbin/ioreg", &["-rd1", "-c", "IOPlatformExpertDevice"]);
        let line = ioreg
            .lines()
            .find(|l| l.contains("\"IOPlatformUUID\""))
            .unwrap();
        assert!(line.contains(host.machine.as_deref().unwrap()), "{line}");
        let boot = run("/usr/sbin/sysctl", &["-n", "kern.bootsessionuuid"]);
        assert_eq!(boot.trim(), host.boot);
    }
    let me = proc_id(std::process::id()).unwrap().unwrap();
    assert_eq!(me.state, ProcState::Live);
    assert_eq!(me.pid, std::process::id());
    assert_eq!(
        proc_id(std::process::id()).unwrap().unwrap().start,
        me.start
    );
    assert!(memory_footprint(std::process::id()).unwrap().unwrap() > 0);
}

/// A child, its zombie, then no process: `Zombie`, then `None`; its start
/// stays while it is a zombie; another process has another start.
#[test]
// Reaped below, by hand.
#[allow(clippy::zombie_processes)]
fn identity_of_a_child_through_its_end() {
    let child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let pid = child.id();
    let live = proc_id(pid).unwrap().unwrap();
    assert_eq!(live.state, ProcState::Live);
    assert_ne!(
        live.start,
        proc_id(std::process::id()).unwrap().unwrap().start
    );
    let mut child = CleanChild::from_pid(pid).unwrap();
    child.kill().unwrap();
    // A zombie until the reap: same start, state `Zombie`.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let now = proc_id(pid).unwrap().unwrap();
        assert_eq!(now.start, live.start);
        if now.state == ProcState::Zombie {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no zombie");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.wait().unwrap();
    assert_eq!(proc_id(pid).unwrap(), None);
    assert_eq!(memory_footprint(pid).unwrap(), None);
}

#[test]
fn no_process_has_pid_zero_or_a_huge_pid() {
    assert_eq!(proc_id(0).unwrap(), None);
    assert_eq!(memory_footprint(0).unwrap(), None);
    assert_eq!(proc_id(u32::MAX).unwrap(), None);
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
    for refused in [
        "",
        "./a",
        "..",
        "a/../a/f",
        "/etc/hosts",
        "l/f",
        "l",
        "a/f/g",
    ] {
        assert!(open(refused).is_err(), "{refused}");
    }
    // A folder this user may search but not read is on the way (no
    // `O_PATH` on macOS: `O_SEARCH`); one it may not search is refused.
    use std::os::unix::fs::PermissionsExt;
    let a = dir.path().join("a");
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o100)).unwrap();
    let searched = open("a/f");
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o600)).unwrap();
    let unsearchable = open("a/f");
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o700)).unwrap();
    searched.unwrap();
    // Root searches every folder.
    if unsafe { libc::geteuid() } != 0 {
        assert_eq!(unsearchable.unwrap_err().raw_os_error(), Some(libc::EACCES));
    }
    // A create beneath, with its mode; never through a link.
    let made = open_beneath(
        root.as_fd(),
        Path::new("a/new"),
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL,
        Mode::from_bits_truncate(0o600),
        true,
    )
    .unwrap();
    use std::os::unix::fs::MetadataExt;
    assert_eq!(File::from(made).metadata().unwrap().mode() & 0o777, 0o600);
    assert!(
        open_beneath(
            root.as_fd(),
            Path::new("l/new"),
            OFlag::O_WRONLY | OFlag::O_CREAT,
            Mode::from_bits_truncate(0o600),
            false,
        )
        .is_err()
    );
}

/// A link anywhere on the way is `ELOOP` (Linux `RESOLVE_NO_SYMLINKS`;
/// Darwin says `ENOTDIR` for a link opened as a folder); a file on the way
/// is `ENOTDIR`.
#[test]
fn a_link_on_the_way_is_a_loop() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("data")).unwrap();
    std::fs::write(dir.path().join("data/item"), b"x").unwrap();
    std::os::unix::fs::symlink("data", dir.path().join("via-dir")).unwrap();
    let root = File::open(dir.path()).unwrap();
    let open = |rel: &str, flags| {
        open_beneath(root.as_fd(), Path::new(rel), flags, Mode::empty(), true)
            .unwrap_err()
            .raw_os_error()
    };
    let eloop = Some(libc::ELOOP);
    assert_eq!(open("via-dir/item", OFlag::O_RDONLY), eloop);
    assert_eq!(open("via-dir", OFlag::O_RDONLY | OFlag::O_DIRECTORY), eloop);
    assert_eq!(open("via-dir", OFlag::O_RDONLY), eloop);
    assert_eq!(open("data/item/x", OFlag::O_RDONLY), Some(libc::ENOTDIR));
    // A last `/` names a folder.
    assert_eq!(open("data/item/", OFlag::O_RDONLY), Some(libc::ENOTDIR));
}

/// Another file system is refused with `same_fs`; `devfs` is never entered
/// on macOS (`/dev/fd/N` reopens a descriptor).
#[test]
fn the_beneath_walk_stays_on_its_file_system() {
    let root = File::open("/").unwrap();
    let open = |rel: &str, same_fs| {
        open_beneath(
            root.as_fd(),
            Path::new(rel),
            OFlag::O_RDONLY,
            Mode::empty(),
            same_fs,
        )
    };
    assert_eq!(
        open("dev/null", true).unwrap_err().raw_os_error(),
        Some(libc::EXDEV)
    );
    #[cfg(target_os = "macos")]
    {
        assert_eq!(
            open("dev/fd/0", false).unwrap_err().raw_os_error(),
            Some(libc::EXDEV)
        );
        // Not from `devfs` itself either.
        let dev = File::open("/dev").unwrap();
        let from_dev = open_beneath(
            dev.as_fd(),
            Path::new("fd/0"),
            OFlag::O_RDONLY,
            Mode::empty(),
            false,
        );
        assert_eq!(from_dev.unwrap_err().raw_os_error(), Some(libc::EXDEV));
    }
    #[cfg(target_os = "linux")]
    assert!(open("proc/self/fd/0", false).is_err());
}

#[test]
fn path_and_mount_view_of_a_held_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("a")).unwrap();
    let root = File::open(dir.path()).unwrap();
    let a = File::open(dir.path().join("a")).unwrap();
    assert_eq!(
        fd_path(root.as_fd()).unwrap(),
        dir.path().canonicalize().unwrap()
    );
    // A rename moves the path the descriptor reports.
    std::fs::rename(dir.path().join("a"), dir.path().join("b")).unwrap();
    assert_eq!(
        fd_path(a.as_fd()).unwrap(),
        dir.path().canonicalize().unwrap().join("b")
    );
    assert_eq!(
        mount_id(root.as_fd()).unwrap(),
        mount_id(a.as_fd()).unwrap()
    );
    let dev = File::open("/dev").unwrap();
    assert_ne!(
        mount_id(root.as_fd()).unwrap(),
        mount_id(dev.as_fd()).unwrap()
    );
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
// The test reaps it behind `CleanChild`'s back.
#[allow(clippy::zombie_processes)]
fn a_child_reaped_elsewhere_is_never_signalled_again() {
    let child = {
        let _lock = fd_lock();
        std::process::Command::new("true").spawn().unwrap()
    };
    let pid = child.id();
    let mut status = 0;
    // SAFETY: our own child and a writable status word.
    assert_eq!(
        unsafe { libc::waitpid(pid as libc::pid_t, &mut status, 0) },
        pid as libc::pid_t
    );
    let mut child = CleanChild::from_pid(pid).unwrap();
    let lost = child.wait().unwrap_err();
    assert_eq!(lost.raw_os_error(), Some(libc::ECHILD));
    // Lost for good: no waitpid, no signal to a pid that may be reused.
    assert_eq!(
        child.try_wait().unwrap_err().raw_os_error(),
        Some(libc::ECHILD)
    );
    child.kill().unwrap();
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
