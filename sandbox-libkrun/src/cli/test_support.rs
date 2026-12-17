// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Test-only helpers shared across `cli/` test modules.
//!
//! Anything in here is gated on `#[cfg(test)]` at the module
//! declaration site (`cli/mod.rs`) so it never ships in production
//! binaries.
//!
//! The central primitive is [`TEST_HOME_LOCK`], a process-wide mutex
//! that every test mutating or reading `HOME` (or `CWD`, which on
//! macOS is derived from `HOME` in several of our resolution paths)
//! must take before entering its body. Without it, `cargo test
//! -- --test-threads=N` lets one test override `HOME` to a long
//! `/var/folders/...` tempdir while another concurrently resolves
//! `dirs::home_dir()` — the concurrent reader then derives a path
//! that blows past macOS's 104-byte `SUN_LEN` limit for Unix socket
//! addresses and the test fails with a misleading bind error.
//!
//! Use [`lock_home`] rather than taking the mutex directly: it
//! transparently recovers from poisoned state (a prior test
//! panicking while holding the lock leaves the mutex poisoned; that
//! is not a correctness problem for our callers, since the lock
//! protects an `()` and is only there to serialize env mutations).
//!
//! Any new test that reads or mutates `HOME` must call `lock_home()`
//! for the whole body — missing the call reintroduces the race.

/// Process-global lock serializing tests that read or mutate
/// `HOME` / `CWD`. See the module docstring for the full rationale.
pub(crate) static TEST_HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Acquire [`TEST_HOME_LOCK`], transparently recovering from a
/// poisoned mutex. Tests should bind the returned guard to `_g` for
/// the whole body so the lock is released on scope exit.
pub(crate) fn lock_home() -> std::sync::MutexGuard<'static, ()> {
    TEST_HOME_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs the test `path` (`module_path!()` and its name) alone in a new
/// process of this test binary, for a test that changes process state: the
/// umask, or a lock held by the process. In that process it is `true`: run
/// the body. In the caller it is `false`, once the child passed.
pub(crate) fn alone(path: &str) -> bool {
    let name = alone_name(path);
    if std::env::var(ALONE_CASE).as_deref() == Ok(name) {
        return true;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .env(ALONE_CASE, name)
        .args(["--exact", name, "--test-threads=1", "--nocapture"])
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

const ALONE_CASE: &str = "III_TEST_ALONE_CASE";

fn alone_name(path: &str) -> &str {
    path.split_once("::").map_or(path, |(_, name)| name)
}

/// [`alone`] with a deadline, for a test that forks without exec: a process
/// still running after `deadline` is killed and reaped and the test fails,
/// so it never hangs the binary. Its output goes to files: a full pipe
/// cannot stall it, and a process it leaves behind holds no pipe open. On a
/// pass its stderr (a skip note) comes through.
#[cfg(target_os = "linux")]
pub(crate) fn alone_within(path: &str, deadline: std::time::Duration) -> bool {
    use std::io::{Read, Seek};
    let name = alone_name(path);
    if std::env::var(ALONE_CASE).as_deref() == Ok(name) {
        return true;
    }
    let mut out = tempfile::tempfile().unwrap();
    let mut err = tempfile::tempfile().unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .env(ALONE_CASE, name)
        .args(["--exact", name, "--test-threads=1", "--nocapture"])
        .stdin(std::process::Stdio::null())
        .stdout(out.try_clone().unwrap())
        .stderr(err.try_clone().unwrap())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if start.elapsed() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = |file: &mut std::fs::File| {
        let mut bytes = Vec::new();
        file.rewind().unwrap();
        file.read_to_end(&mut bytes).unwrap();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let (stdout, stderr) = (text(&mut out), text(&mut err));
    let Some(status) = status else {
        panic!(
            "{name} did not end in {} s: killed and reaped\n{stdout}\n{stderr}",
            deadline.as_secs()
        );
    };
    assert!(
        status.success() && stdout.contains("1 passed"),
        "{stdout}\n{stderr}"
    );
    eprint!("{stderr}");
    false
}

/// A private temporary `HOME` (0700) for the life of the guard, which also
/// holds [`TEST_HOME_LOCK`]: a test that runs code under `~/.iii` never
/// reads or writes the runner's own. The prior `HOME` comes back on drop.
pub(crate) struct TempHome {
    _dir: tempfile::TempDir,
    prior: Option<std::ffi::OsString>,
    // Dropped last: `HOME` is back before another test takes the lock.
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl TempHome {
    pub(crate) fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let lock = lock_home();
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let prior = std::env::var_os("HOME");
        // SAFETY: TEST_HOME_LOCK, held, serializes every HOME change.
        unsafe { std::env::set_var("HOME", dir.path()) };
        Self {
            _dir: dir,
            prior,
            _lock: lock,
        }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        // SAFETY: as in `new`; the lock is still held.
        match self.prior.take() {
            Some(v) => unsafe { std::env::set_var("HOME", v) },
            None => unsafe { std::env::remove_var("HOME") },
        }
    }
}

/// A `fusermount3` mount for a kernel test. Drop stops and reaps the server
/// process, then unmounts lazily if the test did not, so a failed assertion
/// never leaves a mount over a temporary directory that is being removed.
/// Declare it after that directory: locals drop in reverse order.
#[cfg(target_os = "linux")]
pub(crate) struct FuseMount {
    path: std::path::PathBuf,
    server: Option<std::process::Child>,
    mounted: bool,
}
#[cfg(target_os = "linux")]
impl FuseMount {
    /// Mount `path` with `options`: the guard and the FUSE device.
    pub(crate) fn new(path: &std::path::Path, options: &str) -> (Self, std::fs::File) {
        use std::os::{fd::OwnedFd, unix::net::UnixStream, unix::process::CommandExt};
        let (local, comm) = UnixStream::pair().unwrap();
        local
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut mount = std::process::Command::new("/usr/bin/fusermount3");
        mount
            .env_clear()
            .env("_FUSE_COMMFD", "1")
            .args(["-o", options, "--"])
            .arg(path)
            .stdout(OwnedFd::from(comm));
        // SAFETY: async-signal-safe syscall only.
        unsafe {
            mount.pre_exec(|| {
                libc::syscall(
                    libc::SYS_close_range,
                    3u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                );
                Ok(())
            });
        }
        let mut child = mount.spawn().unwrap();
        // Our copy of `comm` closes: a failed fusermount3 is EOF, not a timeout.
        drop(mount);
        let received = crate::sealed::handoff::packet::receive(&local, &mut [0]);
        // Before any assertion: whatever fusermount3 mounted is undone.
        let guard = Self {
            path: path.to_owned(),
            server: None,
            mounted: true,
        };
        let status = child.wait().unwrap();
        let (_, fds) = received.unwrap();
        let [device]: [std::fs::File; 1] = fds.try_into().unwrap();
        assert!(status.success());
        (guard, device)
    }
    /// The process that serves the mount; stopped on an early drop.
    pub(crate) fn serve(&mut self, server: std::process::Child) {
        self.server = Some(server);
    }
    /// The explicit unmount of a passing test: it must succeed. Non-lazy;
    /// tried again for up to 1 s, as a file the test just closed can keep
    /// the mount busy for a moment.
    pub(crate) fn unmount(&mut self) {
        let mut tries = 40;
        loop {
            let out = std::process::Command::new("/usr/bin/fusermount3")
                .env_clear()
                .args(["-u", "--"])
                .arg(&self.path)
                .output()
                .unwrap();
            tries -= 1;
            if out.status.success() {
                break;
            }
            assert!(tries > 0, "{}", String::from_utf8_lossy(&out.stderr));
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        self.mounted = false;
    }
    /// The server, for its exit after `unmount`.
    pub(crate) fn server(&mut self) -> std::process::Child {
        self.server.take().expect("a server process")
    }
}
#[cfg(target_os = "linux")]
impl Drop for FuseMount {
    fn drop(&mut self) {
        if let Some(mut server) = self.server.take() {
            let _ = server.kill();
            let _ = server.wait();
        }
        if self.mounted {
            let _ = std::process::Command::new("/usr/bin/fusermount3")
                .env_clear()
                .args(["-u", "-z", "--"])
                .arg(&self.path)
                .status();
        }
    }
}
