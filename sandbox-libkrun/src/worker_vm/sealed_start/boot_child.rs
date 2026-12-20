// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The boot owner on macOS (P36, P37): a clean spawn of this build
//! (`platform::spawn_clean`), as the folder proxy and the VMM. It starts
//! suspended and runs only when its cdhash equals the daemon's, so another
//! file at the adapter's path never gets the run's grants. Only the listed
//! descriptors and variables reach it (`POSIX_SPAWN_CLOEXEC_DEFAULT`).
//!
//! ```text
//! spawn_clean(__sealed-boot --control-fd 3 --mounts-fd 4 --lifeline-fd 5)
//!   0 <- stdin pipe (the plan)   1, 2 -> output pipes (the console log)
//!   3 control stream   4 mounts datagrams   5 lifeline read end
//! wait: kqueue NOTE_EXIT (as the proxy), then the reap
//! ```

use super::proxy::child::{Exited, Watch};
use crate::daemon_exit::Lifeline;
use crate::sealed::handoff::BootEndpoints;
use crate::sealed::platform::{self, CleanChild, Spawn};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsFd;
use std::process::ExitStatus;
use std::time::Duration;
use tokio::net::unix::pipe;

/// The boot owner's mode and descriptor numbers.
const MODE: &str = "__sealed-boot";
const CONTROL: i32 = 3;
const MOUNTS: i32 = 4;
const LIFELINE: i32 = 5;

/// What starts one boot owner: its two private ends and its environment
/// (empty, but for the debug watchdog knob).
pub(crate) struct CleanLaunch {
    pub(crate) ends: BootEndpoints,
    pub(crate) env: Vec<(OsString, OsString)>,
}

/// A started boot owner: a child of this process until its reap.
pub(in crate::worker_vm) struct BootChild {
    child: CleanChild,
    /// Kept for its kqueue: readable once the child exits.
    _watch: Watch,
    exited: Exited,
    pub(in crate::worker_vm) stdin: Option<pipe::Sender>,
    pub(in crate::worker_vm) stdout: Option<pipe::Receiver>,
    pub(in crate::worker_vm) stderr: Option<pipe::Receiver>,
}

/// Spawns the boot owner of `launch`, with a new lifeline.
pub(in crate::worker_vm) fn spawn(launch: CleanLaunch) -> io::Result<(Lifeline, BootChild)> {
    spawn_mode(OsStr::new(MODE), None, launch)
}

/// [`spawn`] in `mode`; tests start a probe of this test binary, with its
/// own `args`.
fn spawn_mode(
    mode: &OsStr,
    test_args: Option<&[&OsStr]>,
    launch: CleanLaunch,
) -> io::Result<(Lifeline, BootChild)> {
    let (stdin, stdin_w) = platform::pipe()?;
    let (stdout_r, stdout) = platform::pipe()?;
    let (stderr_r, stderr) = platform::pipe()?;
    let lifeline = Lifeline::new()?;
    let (control, mounts) = launch.ends.into_parts();
    let keep = [
        (stdin.as_fd(), 0),
        (stdout.as_fd(), 1),
        (stderr.as_fd(), 2),
        (control.as_fd(), CONTROL),
        (mounts.as_fd(), MOUNTS),
        (lifeline.read_end(), LIFELINE),
    ];
    let numbers = [CONTROL, MOUNTS, LIFELINE].map(|n| OsString::from(n.to_string()));
    let args = [
        OsStr::new("--control-fd"),
        &numbers[0],
        OsStr::new("--mounts-fd"),
        &numbers[1],
        OsStr::new("--lifeline-fd"),
        &numbers[2],
    ];
    let env: Vec<(&OsStr, &OsStr)> = launch
        .env
        .iter()
        .map(|(k, v)| (k.as_os_str(), v.as_os_str()))
        .collect();
    let mut child = platform::spawn_clean(Spawn {
        mode,
        args: test_args.unwrap_or(&args),
        keep: &keep,
        // Its own group: the daemon's death before the resume always
        // orphans it (`spawn_clean`), as the proxy's and the VMM's.
        new_group: true,
        env: &env,
    })?;
    // The child holds its own copies; ours close here.
    drop((stdin, stdout, stderr, control, mounts));
    let watched = (|| {
        let watch = Watch::of(&child)?;
        let exited = Exited::watching(&watch)?;
        Ok::<_, io::Error>((
            watch,
            exited,
            pipe::Sender::from_owned_fd(stdin_w)?,
            pipe::Receiver::from_owned_fd(stdout_r)?,
            pipe::Receiver::from_owned_fd(stderr_r)?,
        ))
    })();
    match watched {
        Ok((watch, exited, stdin, stdout, stderr)) => Ok((
            lifeline,
            BootChild {
                child,
                _watch: watch,
                exited,
                stdin: Some(stdin),
                stdout: Some(stdout),
                stderr: Some(stderr),
            },
        )),
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

impl BootChild {
    pub(in crate::worker_vm) fn id(&self) -> u32 {
        self.child.id()
    }

    /// `SIGKILL` while it is not reaped.
    pub(in crate::worker_vm) fn start_kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }

    /// Reaps it when it has ended.
    pub(in crate::worker_vm) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// Waits for its end, then reaps it.
    pub(in crate::worker_vm) async fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.try_wait()? {
            return Ok(status);
        }
        self.exited.lost().await;
        // Exited (or the reactor failed: poll then, never spin).
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd};
    use tokio::io::AsyncReadExt;

    const PROBE: &str = "worker_vm::sealed_start::boot_child::tests::probe";
    const PROBE_ENV: &str = "III_BOOT_CHILD_PROBE";

    /// This process's open descriptors, as `(number, kind)`; kind `s` a
    /// stream socket, `d` a datagram socket, `p` a pipe, `o` other.
    fn descriptors() -> Vec<(i32, char)> {
        (0..1024)
            .filter_map(|fd| {
                // SAFETY: a zeroed stat is a valid output buffer.
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                // SAFETY: an integer query on any number.
                if unsafe { libc::fstat(fd, &mut st) } != 0 {
                    return None;
                }
                let kind = match st.st_mode & libc::S_IFMT {
                    libc::S_IFIFO => 'p',
                    libc::S_IFSOCK => {
                        let mut ty: libc::c_int = 0;
                        let mut len = size_of::<libc::c_int>() as libc::socklen_t;
                        // SAFETY: an int option of its size on a live socket.
                        unsafe {
                            libc::getsockopt(
                                fd,
                                libc::SOL_SOCKET,
                                libc::SO_TYPE,
                                (&raw mut ty).cast(),
                                &mut len,
                            )
                        };
                        if ty == libc::SOCK_DGRAM { 'd' } else { 's' }
                    }
                    _ => 'o',
                };
                Some((fd, kind))
            })
            .collect()
    }

    /// The child side: run only as a spawned probe (its variable set), else
    /// a no-op. It writes its descriptors and environment to fd 1.
    #[test]
    #[ignore = "the child of the_boot_owner_holds_only_its_planned_descriptors"]
    fn probe() {
        if std::env::var_os(PROBE_ENV).is_none() {
            return;
        }
        let fds = descriptors();
        // CoreFoundation sets its one variable at load, in any exec.
        let env: Vec<String> = std::env::vars()
            .map(|(k, _)| k)
            .filter(|k| k != "__CF_USER_TEXT_ENCODING")
            .collect();
        // SAFETY: fd 1 is the probe's output pipe; this test owns it.
        let mut out = unsafe { std::fs::File::from_raw_fd(1) };
        writeln!(out, "{fds:?}|{}", env.join(",")).unwrap();
        std::process::exit(0);
    }

    /// M1: the boot owner gets fds 0 to 5 as planned and nothing else of
    /// the daemon, not even a descriptor this process leaves inheritable,
    /// and only the listed variables.
    #[tokio::test]
    async fn the_boot_owner_holds_only_its_planned_descriptors() {
        let (_parent, ends) = crate::sealed::handoff::private_pair().unwrap();
        // A descriptor of the daemon that a plain spawn would pass on.
        let leaked = tempfile::tempfile().unwrap();
        // SAFETY: clears FD_CLOEXEC on our own descriptor.
        assert_eq!(
            unsafe { libc::fcntl(leaked.as_raw_fd(), libc::F_SETFD, 0) },
            0
        );
        let launch = CleanLaunch {
            ends,
            env: vec![(PROBE_ENV.into(), "1".into())],
        };
        let args = [
            OsStr::new("--exact"),
            OsStr::new("--ignored"),
            OsStr::new("--test-threads=1"),
            OsStr::new("-q"),
        ];
        let (_lifeline, mut child) = match spawn_mode(OsStr::new(PROBE), Some(&args), launch) {
            Ok(spawned) => spawned,
            // The full suite re-signs this test binary in place: then the
            // spawn refuses, closed (`spawn.rs` `spawn_this_file`).
            Err(e) if e.to_string().contains("cdhash") => {
                eprintln!("SKIPPED: this test binary was re-signed in place: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let mut report = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut report)
            .await
            .unwrap();
        assert!(child.wait().await.unwrap().success(), "{report}");
        let line = report.lines().find(|l| l.starts_with('[')).expect(&report);
        let (fds, env) = line.split_once('|').unwrap();
        assert_eq!(
            fds, "[(0, 'p'), (1, 'p'), (2, 'p'), (3, 's'), (4, 'd'), (5, 'p')]",
            "{report}"
        );
        assert_eq!(env, PROBE_ENV, "{report}");
        drop(leaked);
    }
}
