// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Design 3.5 checks 5 and 6, for [`super::super::unavailable`] (the
//! `adapter::info` contract and each start's backend selection), after
//! [`super::prerequisites`]:
//!
//! ```text
//! 5  vmm.sb and proxy.sb compile: a short child of this build per profile
//!    (spawn_clean, `__seatbelt-check <kind>`) applies it with sandbox_init
//!    and writes `S` on fd 3; once per adapter process (cached)
//! 6  the adapter state folders pass the owner, mode and ACL rules
//!    (`worker_vm::home_state_refusal`, the walk each start applies)
//! ```
//!
//! The boot owner does not run them: it has no home (empty environment),
//! and the VMM's own `sandbox_init` is its profile check (stage `F`).

use super::{VMM_PROFILE, confine, unsupported};
use crate::sealed::platform::{self, CleanChild, Spawn};
use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// `argv[1]` of the profile check child.
pub(crate) const PROFILE_CHECK_MODE: &str = "__seatbelt-check";
const VMM: &str = "vmm";
const PROXY: &str = "proxy";
/// The child's report descriptor and its one byte.
const REPORT_FD: RawFd = 3;
const COMPILED: u8 = b'S';
/// A child that has not reported by then is killed: the profile counts as
/// not compiled.
const LIMIT: Duration = Duration::from_secs(5);

/// The first of checks 5 and 6 that fails, as its reason.
pub(in crate::cli::sealed_vm) fn start_checks() -> Option<String> {
    profiles()
        .err()
        .or_else(crate::worker_vm::home_state_refusal)
}

/// Check 5, once per process. A spawn that fails before any child ran is
/// not cached: the next call tries again.
fn profiles() -> Result<(), String> {
    static DONE: OnceLock<Result<(), String>> = OnceLock::new();
    if let Some(done) = DONE.get() {
        return done.clone();
    }
    let mut result = Ok(());
    for kind in [VMM, PROXY] {
        let args = [OsStr::new(kind)];
        match probe(
            platform::spawn_clean,
            OsStr::new(PROFILE_CHECK_MODE),
            &args,
            LIMIT,
        ) {
            Ok(Ok(())) => (),
            Ok(Err(why)) => {
                result = Err(why);
                break;
            }
            Err(e) => return Err(format!("cannot check the {kind} Seatbelt profile ({e})")),
        }
    }
    DONE.get_or_init(|| result).clone()
}

/// Spawns (`spawn`: [`platform::spawn_clean`]) this build in `mode` with
/// `args` and its report pipe on fd 3;
/// `Ok(Ok(()))` when it writes `S` and exits 0 within `limit`. `Ok(Err)`:
/// the child ran and the profile did not compile (or did not report).
/// `Err`: no child ran.
fn probe(
    spawn: impl FnOnce(Spawn<'_>) -> io::Result<CleanChild>,
    mode: &OsStr,
    args: &[&OsStr],
    limit: Duration,
) -> io::Result<Result<(), String>> {
    let kind = args
        .first()
        .and_then(|a| a.to_str())
        .unwrap_or("Seatbelt")
        .to_owned();
    let (read, write) = platform::pipe()?;
    let mut child = spawn(Spawn {
        mode,
        args,
        keep: &[(write.as_fd(), REPORT_FD)],
        new_group: true,
        env: &[],
    })?;
    drop(write);
    let deadline = Instant::now() + limit;
    let reported = read_report(read, deadline);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    Ok(match (reported, status) {
        (true, Some(status)) if status.success() => Ok(()),
        _ => Err(format!(
            "the {kind} Seatbelt profile does not compile or apply on this macOS"
        )),
    })
}

/// Whether the report pipe gives `S` before `deadline`.
fn read_report(read: OwnedFd, deadline: Instant) -> bool {
    let mut poll = libc::pollfd {
        fd: read.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let ms = left.as_millis().min(i32::MAX as u128) as libc::c_int;
        // SAFETY: one live pollfd.
        let n = unsafe { libc::poll(&mut poll, 1, ms) };
        if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if n <= 0 {
            return false;
        }
        let mut byte = [0u8; 1];
        return matches!(std::fs::File::from(read).read(&mut byte), Ok(1) if byte[0] == COMPILED);
    }
}

/// The child (`main`, before any thread): apply the `kind` profile, then
/// write `S` on fd 3. Its exit code: 0 when it reported.
pub(in crate::cli::sealed_vm) fn profile_child(kind: Option<&OsStr>) -> i32 {
    let applied = match kind.and_then(OsStr::to_str) {
        Some(VMM) => confine::apply_profile(VMM_PROFILE),
        Some(PROXY) => crate::folder_proxy::apply_profile_for_check(),
        _ => Err(unsupported("unknown Seatbelt profile")),
    };
    if applied.is_err() {
        return 1;
    }
    report()
}

/// Writes `S` on fd 3 (the report pipe); 0 when written.
fn report() -> i32 {
    // SAFETY: a scalar fcntl; fd 3 is the report pipe the parent kept, and
    // this process owns it from here.
    if unsafe { libc::fcntl(REPORT_FD, libc::F_GETFD) } < 0 {
        return 1;
    }
    let mut pipe = unsafe { std::fs::File::from_raw_fd(REPORT_FD) };
    match io::Write::write_all(&mut pipe, &[COMPILED]) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULE: &str = "cli::sealed_vm::macos::ready::tests::";

    /// The test binary, with the kept descriptor and no cdhash check: in
    /// the full suite another test re-signs the test binary in place, so
    /// [`platform::spawn_clean`] would refuse it (its own tests cover that).
    fn spawn_test(spawn: Spawn<'_>) -> io::Result<CleanChild> {
        use std::os::unix::process::CommandExt;
        let [(fd, to)] = spawn.keep else {
            panic!("one kept descriptor");
        };
        let (from, to) = (fd.as_raw_fd(), *to);
        let mut cmd = std::process::Command::new(std::env::current_exe()?);
        cmd.arg(spawn.mode)
            .args(spawn.args)
            .env_clear()
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // SAFETY: async-signal-safe calls only, in the child.
        unsafe {
            cmd.pre_exec(move || {
                let ok = if from == to {
                    libc::fcntl(to, libc::F_SETFD, 0) == 0
                } else {
                    libc::dup2(from, to) == to
                };
                if ok {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            });
        }
        let _lock = platform::fd_lock();
        CleanChild::from_pid(cmd.spawn()?.id())
    }

    /// [`probe`] of this test binary running the ignored test `child`.
    fn probe_test(child: &str, limit: Duration) -> Result<(), String> {
        let name = format!("{MODULE}{child}");
        let args = [
            OsStr::new("--exact"),
            OsStr::new("--ignored"),
            OsStr::new("--test-threads=1"),
        ];
        probe(spawn_test, OsStr::new(&name), &args, limit).expect("the child runs")
    }

    /// Whether this process is a probe child (fd 3 open).
    fn is_child() -> bool {
        // SAFETY: a scalar fcntl.
        unsafe { libc::fcntl(REPORT_FD, libc::F_GETFD) >= 0 }
    }

    #[test]
    #[ignore = "the child of the_two_profiles_compile"]
    fn child_vmm() {
        if is_child() {
            std::process::exit(profile_child(Some(OsStr::new(VMM))));
        }
    }

    #[test]
    #[ignore = "the child of the_two_profiles_compile"]
    fn child_proxy() {
        if is_child() {
            std::process::exit(profile_child(Some(OsStr::new(PROXY))));
        }
    }

    #[test]
    #[ignore = "the child of a_profile_that_does_not_compile_is_reported"]
    fn child_bad_profile() {
        if is_child() {
            let code = match confine::apply_profile("(version 1)(no-such-rule)") {
                Ok(()) => report(),
                Err(_) => 1,
            };
            std::process::exit(code);
        }
    }

    #[test]
    #[ignore = "the child of a_silent_child_is_killed_at_the_limit"]
    fn child_hangs() {
        if is_child() {
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    #[test]
    #[ignore = "the child of a_profile_that_does_not_compile_is_reported"]
    fn child_unknown() {
        if is_child() {
            std::process::exit(profile_child(Some(OsStr::new("other"))));
        }
    }

    /// Review G6 L1 (design 3.5 check 5): both shipped profiles apply in a
    /// fresh child of this build.
    #[test]
    fn the_two_profiles_compile() {
        assert_eq!(probe_test("child_vmm", LIMIT), Ok(()));
        assert_eq!(probe_test("child_proxy", LIMIT), Ok(()));
    }

    /// A profile that Seatbelt refuses is a reason, not a seal.
    #[test]
    fn a_profile_that_does_not_compile_is_reported() {
        let why = probe_test("child_bad_profile", LIMIT).unwrap_err();
        assert!(why.contains("Seatbelt profile does not compile"), "{why}");
        assert!(probe_test("child_unknown", LIMIT).is_err());
    }

    /// A child that never reports is killed and reaped at the limit.
    #[test]
    fn a_silent_child_is_killed_at_the_limit() {
        let started = Instant::now();
        assert!(probe_test("child_hangs", Duration::from_millis(500)).is_err());
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// Review G6 L1 (design 3.5 check 6): an adapter folder with an ACL
    /// that lets others write it withholds the seal, with the start's
    /// own refusal.
    #[test]
    fn a_state_folder_with_an_open_acl_is_a_reason() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let sandbox = home.path().join(".iii/sandbox");
        std::fs::create_dir_all(sandbox.join("workers")).unwrap();
        crate::worker_vm::TEST_STATE_HOME.with(|h| *h.borrow_mut() = Some(home.path().into()));
        assert_eq!(crate::worker_vm::home_state_refusal(), None);
        let status = std::process::Command::new("/bin/chmod")
            .args(["+a", "everyone allow add_file,add_subdirectory"])
            .arg(&sandbox)
            .status()
            .unwrap();
        assert!(status.success());
        let why = crate::worker_vm::home_state_refusal().expect("refused");
        assert!(why.contains("access control list"), "{why}");
        crate::worker_vm::TEST_STATE_HOME.with(|h| *h.borrow_mut() = None);
    }
}
