// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Cross-module coordination for child process exits.
//!
//! iii-init is PID 1 and reaps every exited process via `waitpid(-1)`
//! inside `supervisor::run_worker`.
//! Without coordination, that loop consumes exit codes belonging to
//! **other** subsystems in iii-init — notably `shell_dispatcher`,
//! which spawns its own short-lived children for `sandbox::exec`
//! and needs their exit statuses to emit terminal `Exited` frames.
//!
//! Design: a process-wide registry of `pid → mpsc::Sender<i32>`.
//! Owners (currently only `shell_dispatcher`) register a sender for
//! each pid they spawn; PID 1's reap loop calls
//! [`dispatch_exit`] after every `waitpid` observation. If the pid is
//! registered, its exit code is forwarded to the owner and removed
//! from the map — the caller should treat the exit as "handled" and
//! not apply its own termination logic. If the pid is unknown, PID 1
//! keeps its existing semantics (main-worker exit → terminate, else
//! → orphan reap).
//!
//! Race window: the owner must register **before** the spawn returns,
//! otherwise a fast-exiting child can be reaped by PID 1 before the
//! owner inserts its sender. Callers do this by holding the registry
//! lock for the span `spawn + insert` via [`register_spawn`].

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use std::sync::mpsc::{SyncSender, sync_channel};

/// Fixed-capacity channel used for one exit code delivery. Capacity 1
/// so the PID-1 reap loop never blocks when a waiter thread hasn't
/// received yet — the exit code sits buffered until the waiter picks
/// it up.
type ExitSender = SyncSender<i32>;

/// Process-wide registry. Lazily initialized on first touch.
static REGISTRY: OnceLock<Mutex<HashMap<u32, ExitSender>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<u32, ExitSender>> {
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Register ownership of a child's exit. Returns a receiver that
/// produces the exit code exactly once, when PID 1's reap loop
/// observes the child exiting.
///
/// Use [`register_spawn`] instead when spawning — it closes the race
/// window by holding the lock across the spawn.
pub fn register(pid: u32) -> std::sync::mpsc::Receiver<i32> {
    let (tx, rx) = sync_channel::<i32>(1);
    registry()
        .lock()
        .expect("child_exits registry mutex poisoned")
        .insert(pid, tx);
    rx
}

/// Race-free registration around a spawn. The caller's closure runs
/// with the registry lock held; its return value (pid) is inserted
/// into the map before the lock is released, so PID 1 cannot observe
/// and discard the child's exit before we've claimed it.
///
/// `spawn_fn` must return the child pid (or `None` to indicate spawn
/// failed — in which case no entry is inserted and `None` is
/// returned).
pub fn register_spawn<F>(spawn_fn: F) -> Option<(u32, std::sync::mpsc::Receiver<i32>)>
where
    F: FnOnce() -> Option<u32>,
{
    let mut guard = registry()
        .lock()
        .expect("child_exits registry mutex poisoned");
    let pid = spawn_fn()?;
    let (tx, rx) = sync_channel::<i32>(1);
    guard.insert(pid, tx);
    Some((pid, rx))
}

/// PID 1's reap: wait for any child to exit, then reap it under the registry
/// lock. The child is only peeked (`WNOWAIT`) until the lock is held, because
/// [`register_spawn`] holds it across `Command::spawn`, and when the exec fails
/// std waits for that child itself and panics if it was already reaped.
#[cfg(target_os = "linux")]
pub fn wait_any() -> nix::Result<nix::sys::wait::WaitStatus> {
    use nix::sys::wait::{Id, WaitPidFlag, WaitStatus, waitid, waitpid};
    loop {
        let peeked = waitid(Id::All, WaitPidFlag::WEXITED | WaitPidFlag::WNOWAIT)?;
        let Some(pid) = peeked.pid() else { continue };
        let _held = registry()
            .lock()
            .expect("child_exits registry mutex poisoned");
        match waitpid(pid, Some(WaitPidFlag::WNOHANG)) {
            // A failed spawn reaped it while we waited for the lock.
            Err(nix::Error::ECHILD) | Ok(WaitStatus::StillAlive) => continue,
            reaped => return reaped,
        }
    }
}

/// Tests' reap: reap the registered children that have exited, and no other.
/// A test reaper that took any child (`wait_any`) would take the children
/// that other tests fork and wait for themselves.
#[cfg(all(test, target_os = "linux"))]
pub fn reap_registered() -> usize {
    use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
    use nix::unistd::Pid;
    let pids: Vec<u32> = registry()
        .lock()
        .expect("child_exits registry mutex poisoned")
        .keys()
        .copied()
        .collect();
    let mut reaped = 0;
    for pid in pids {
        let code = match waitpid(Pid::from_raw(pid as i32), Some(WaitPidFlag::WNOHANG)) {
            Ok(WaitStatus::Exited(_, code)) => code,
            Ok(WaitStatus::Signaled(_, sig, _)) => 128 + sig as i32,
            // Alive, stopped, or not a child of this process.
            _ => continue,
        };
        dispatch_exit(pid as i32, code);
        reaped += 1;
    }
    reaped
}

/// Called from PID 1's reap loop after every `waitpid` observation.
/// Returns `true` if the pid was registered and its exit code was
/// dispatched — the caller should treat the exit as handled and not
/// apply its own termination logic.
///
/// Returns `false` for unknown pids; the caller falls back to its
/// existing behavior (main-worker exit → terminate, else → orphan).
pub fn dispatch_exit(pid: i32, code: i32) -> bool {
    let Ok(pid_u32) = u32::try_from(pid) else {
        return false;
    };
    let mut guard = registry()
        .lock()
        .expect("child_exits registry mutex poisoned");
    if let Some(tx) = guard.remove(&pid_u32) {
        // `try_send` would avoid blocking but the capacity-1 channel
        // shouldn't ever be full — we only send one value per pid.
        let _ = tx.send(code);
        true
    } else {
        false
    }
}

/// Best-effort unregister for the case where a caller abandons a
/// session without waiting. Used by `shell_dispatcher::spawn_tty_session`
/// when post-spawn setup (master fd clone) fails: we've already
/// registered the pid, so we must remove the entry before letting PID
/// 1's reap loop observe the exit, otherwise a waiterless sender would
/// silently buffer the exit code in the channel.
pub fn unregister(pid: u32) {
    let _ = registry()
        .lock()
        .expect("child_exits registry mutex poisoned")
        .remove(&pid);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn the_test_reap_takes_only_registered_children() {
        // Not registered: its owner waits for it, as the jail tests do.
        let mut own = std::process::Command::new("true").spawn().unwrap();
        let (_, rx) = register_spawn(|| {
            std::process::Command::new("true")
                .spawn()
                .ok()
                .map(|child| child.id())
        })
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let code = loop {
            reap_registered();
            if let Ok(code) = rx.try_recv() {
                break code;
            }
            assert!(std::time::Instant::now() < deadline, "no exit dispatched");
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(code, 0);
        assert!(own.wait().unwrap().success());
    }

    #[test]
    fn register_and_dispatch_roundtrip() {
        let rx = register(12345);
        assert!(dispatch_exit(12345, 7));
        assert_eq!(rx.recv().unwrap(), 7);
    }

    #[test]
    fn dispatch_unknown_pid_returns_false() {
        assert!(!dispatch_exit(99999, 0));
    }

    /// A spawn whose exec fails must survive PID 1's reap loop. std waits for
    /// that child itself and panicked when the loop had reaped it first, which
    /// poisoned the registry and took PID 1, and the VM, down with it.
    /// Run the test `name` alone, in a new process of this test binary, and
    /// return true; in that process, return false so the test body runs. For
    /// a test whose reap loop takes any child of its process: other tests
    /// fork children and wait for them themselves.
    #[cfg(target_os = "linux")]
    fn in_own_process(name: &str) -> bool {
        const ALONE: &str = "III_INIT_TEST_ALONE";
        if std::env::var_os(ALONE).is_some() {
            return false;
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--test-threads", "1"])
            .env(ALONE, "1")
            .status()
            .unwrap();
        assert!(status.success(), "{name} in its own process: {status}");
        true
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_spawns_survive_a_concurrent_reap_loop() {
        use nix::sys::wait::WaitStatus;
        if in_own_process("child_exits::tests::failed_spawns_survive_a_concurrent_reap_loop") {
            return;
        }
        // Like the worker under PID 1: a live child keeps the loop blocked in its wait.
        let mut worker = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        std::thread::spawn(|| {
            while let Ok(status) = wait_any() {
                if let WaitStatus::Exited(pid, code) = status {
                    dispatch_exit(pid.as_raw(), code);
                }
            }
        });
        for _ in 0..500 {
            let mut command = std::process::Command::new("/nonexistent/iii-init-test");
            // As the dispatcher does (setpgid/setsid): a `pre_exec` makes std fork
            // and wait for the failed child itself, instead of `posix_spawn`.
            unsafe {
                std::os::unix::process::CommandExt::pre_exec(&mut command, || Ok(()));
            }
            let spawned = register_spawn(|| match command.spawn() {
                Ok(mut child) => child.wait().ok().map(|_| child.id()),
                Err(_) => None,
            });
            assert!(spawned.is_none());
        }
        let _ = worker.kill();
        // The loop above usually reaps it first; then this fails with ECHILD.
        let _ = worker.wait();
    }

    #[test]
    fn second_dispatch_for_same_pid_is_noop() {
        let _rx = register(54321);
        assert!(dispatch_exit(54321, 0));
        assert!(!dispatch_exit(54321, 0));
    }
}
