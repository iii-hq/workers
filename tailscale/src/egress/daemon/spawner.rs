//! Starting route daemons so they cannot outlive the worker.

use std::path::Path;

use super::Daemon;

/// Starts route daemons so they cannot outlive the worker.
///
/// On Linux each daemon asks, between fork and exec, for SIGKILL when its parent goes
/// (`PR_SET_PDEATHSIG`). The kernel sends that when the *thread* that forked it ends, not the
/// process, so the fork happens on a thread of the spawner's own that lives as long as the
/// spawner (the [`super::super::Egress`] that owns it, the life of the worker): never on a
/// runtime thread, which a `block_in_place` anywhere in the process can retire early. Should
/// that thread ever end anyway, every daemon it started is killed with it; the next start makes
/// another thread, and the passes start those daemons again, as they do any daemon that stopped.
/// Not a daemon whose binary is set-user-ID, set-group-ID or has file capabilities: the kernel
/// clears the parent-death signal as it runs one, so it outlives the worker killed outright, and
/// the end of the spawner's thread, like a daemon anywhere but Linux; the worker's own stop and
/// [`super::stop_stale`] still end it. Elsewhere it starts the daemon in place.
///
/// A debug build started with `III_TAILSCALE_TEST_NO_PDEATHSIG` set asks for no parent-death
/// signal, so a test can tell the worker's own kill of its daemons from the kernel's. A release
/// build has no such switch.
#[derive(Default)]
pub struct Spawner {
    #[cfg(target_os = "linux")]
    thread: std::sync::Mutex<Option<std::sync::mpsc::Sender<linux::Request>>>,
}

impl Spawner {
    /// Starts `command` as the daemon of the route in `dir`, which runs as long as the worker
    /// and no longer.
    pub async fn spawn(
        &self,
        dir: &Path,
        command: tokio::process::Command,
    ) -> std::io::Result<Daemon> {
        #[cfg(target_os = "linux")]
        {
            linux::spawn(&self.thread, dir, command).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            let mut command = command;
            super::start(dir, &mut command)
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::mpsc::{SendError, Sender};

    use tokio::process::Command;
    use tokio::sync::oneshot;

    use super::Daemon;

    pub type Request = (PathBuf, Command, oneshot::Sender<std::io::Result<Daemon>>);

    /// The spawner's thread, started on first use with the caller's runtime, which reaps what
    /// it starts. It ends when the spawner is dropped. A daemon whose caller has gone by the
    /// time it started is dropped here, which kills it.
    fn thread(slot: &mut Option<Sender<Request>>) -> std::io::Result<&Sender<Request>> {
        if slot.is_none() {
            let runtime = tokio::runtime::Handle::current();
            let (sender, requests) = std::sync::mpsc::channel::<Request>();
            std::thread::Builder::new()
                .name("egress-daemons".to_string())
                .spawn(move || {
                    let _runtime = runtime.enter();
                    while let Ok((dir, mut command, answer)) = requests.recv() {
                        let _ = answer.send(super::super::start(&dir, &mut command));
                    }
                })?;
            *slot = Some(sender);
        }
        Ok(slot.as_ref().expect("set above"))
    }

    /// Hands `request` to the spawner's thread. A thread that has ended (its end of the channel
    /// gone) took every daemon it started with it, by their parent-death signal, except one whose
    /// binary is set-user-ID, set-group-ID or has file capabilities: it is started again and given
    /// the request once more, so later routes still start, and the passes start the killed
    /// daemons again once they see them exited.
    fn send(slot: &Mutex<Option<Sender<Request>>>, request: Request) -> std::io::Result<()> {
        let mut slot = slot.lock().unwrap();
        let Err(SendError(request)) = thread(&mut slot)?.send(request) else {
            return Ok(());
        };
        tracing::warn!(
            "the route daemons' spawner thread had stopped, which killed every route daemon it had started (except one whose binary is set-user-ID, set-group-ID or has file capabilities); starting it again, and the next passes restart those daemons"
        );
        *slot = None;
        thread(&mut slot)?
            .send(request)
            .map_err(|_| std::io::Error::other("the daemon spawner stopped"))
    }

    pub async fn spawn(
        slot: &Mutex<Option<Sender<Request>>>,
        dir: &Path,
        mut command: Command,
    ) -> std::io::Result<Daemon> {
        // SAFETY: getpid(2) takes nothing.
        let parent = unsafe { libc::getpid() };
        let death_signal = !(cfg!(debug_assertions)
            && std::env::var_os("III_TAILSCALE_TEST_NO_PDEATHSIG").is_some());
        // SAFETY: the hook runs in the forked child before exec. It calls only signal(2),
        // prctl(2) and getppid(2), which are async-signal-safe, reads errno, and builds its
        // errors from raw OS codes, so it allocates nothing and takes no lock.
        unsafe {
            command.pre_exec(move || {
                // The child keeps the worker's SIGTERM handler (tokio's, which writes to the
                // worker's own signal pipe) until exec: a SIGTERM before then must end it, not
                // tell the worker it was signalled.
                if libc::signal(libc::SIGTERM, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
                // SIGKILL, which nothing can catch or ignore, when the worker goes. The kernel
                // clears it again when the daemon's binary is set-user-ID, set-group-ID or has
                // file capabilities (prctl(2)).
                if death_signal && libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                {
                    return Err(std::io::Error::last_os_error());
                }
                // A worker that died before the request took effect sends nothing.
                if libc::getppid() != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        let (answer, answered) = oneshot::channel();
        send(slot, (dir.to_path_buf(), command, answer))?;
        answered
            .await
            .map_err(|_| std::io::Error::other("the daemon spawner stopped"))?
    }

    #[cfg(test)]
    mod tests {
        use std::time::Duration;

        use super::*;
        use crate::egress::daemon::{SERIAL, listed, reaped};

        fn folder(name: &str) -> PathBuf {
            let dir =
                std::env::temp_dir().join(format!("ts-spawner-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        /// A shell that waits until it is killed, with `token` among its arguments, so it can be
        /// found by them. Not `kill_on_drop`: only the [`Daemon`]'s own drop can kill it.
        fn marked_sleep(token: &str) -> Command {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", "while :; do sleep 0.05; done", "sh", token]);
            command
        }

        /// The live processes (not zombies, whose arguments are gone) with `token` among their
        /// arguments.
        fn running_with(token: &str) -> Vec<u32> {
            std::fs::read_dir("/proc")
                .unwrap()
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
                .filter(|pid| {
                    std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|bytes| {
                        bytes.split(|b| *b == 0).any(|arg| arg == token.as_bytes())
                    })
                })
                .collect()
        }

        /// Whether `daemon` is among them within two seconds: a process shows its arguments a
        /// moment after its start returns. Its own child shows them too until it runs `sleep`.
        async fn comes_up_with(token: &str, daemon: &Daemon) -> bool {
            for _ in 0..200 {
                if running_with(token).contains(&daemon.pid.unwrap()) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        }

        async fn none_running_with(token: &str) -> bool {
            for _ in 0..200 {
                if running_with(token).is_empty() {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        }

        #[tokio::test]
        async fn a_spawner_whose_thread_died_starts_another_and_still_spawns() {
            let _serial = SERIAL.lock().await;
            let dir = folder("died");
            // A sender whose receiving thread is gone, as a thread that died leaves it.
            let (dead, gone) = std::sync::mpsc::channel::<Request>();
            drop(gone);
            let slot = Mutex::new(Some(dead));
            let mut daemon = spawn(&slot, &dir, Command::new("true")).await.unwrap();
            let pid = daemon.pid.unwrap();
            assert!(reaped(&mut daemon).await.success());
            // The slot now holds the new thread, which keeps working.
            let mut again = spawn(&slot, &dir, Command::new("true")).await.unwrap();
            let again_pid = again.pid.unwrap();
            assert!(reaped(&mut again).await.success());
            // Reaped as a pass reaps them, so neither is listed any more.
            assert!(!listed().contains_key(&pid) && !listed().contains_key(&again_pid));
            let _ = std::fs::remove_dir_all(dir);
        }

        #[tokio::test]
        async fn a_spawner_thread_that_ends_kills_its_daemons_which_show_as_exited() {
            use std::os::unix::process::ExitStatusExt;
            let _serial = SERIAL.lock().await;
            let dir = folder("thread-ends");
            let token = format!("ts-spawner-thread-ends-{}", std::process::id());
            let slot = Mutex::new(None);
            let mut daemon = spawn(&slot, &dir, marked_sleep(&token)).await.unwrap();
            assert!(comes_up_with(&token, &daemon).await);

            // The thread ends: its channel's only sender goes, and a dead one takes its place,
            // as a thread that died leaves the slot.
            let (dead, gone) = std::sync::mpsc::channel::<Request>();
            drop(gone);
            drop(slot.lock().unwrap().replace(dead));

            // Its daemon got the parent-death SIGKILL, and a pass's `try_wait` sees it exited.
            let mut status = None;
            for _ in 0..200 {
                status = daemon.try_wait().unwrap();
                if status.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let status = status.expect("the daemon of the ended thread exited");
            assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
            assert!(daemon.pid.is_none() && !listed().values().any(|d| d.dir == dir));

            // The next start makes another thread, whose daemon runs.
            let restarted = spawn(&slot, &dir, marked_sleep(&token)).await.unwrap();
            assert!(comes_up_with(&token, &restarted).await);
            drop(restarted);
            assert!(none_running_with(&token).await);
            let _ = std::fs::remove_dir_all(dir);
        }

        #[tokio::test]
        async fn a_start_cancelled_before_its_answer_leaves_no_daemon() {
            let _serial = SERIAL.lock().await;
            let dir = folder("cancelled");
            let token = format!("ts-spawner-cancelled-{}", std::process::id());
            let forked = dir.join("forked");
            let marker = std::ffi::CString::new(forked.to_str().unwrap()).unwrap();
            let mut command = marked_sleep(&token);
            // SAFETY: the hook runs in the forked child before exec and calls only open(2) and
            // close(2), which are async-signal-safe, on a path made before the fork.
            unsafe {
                command.pre_exec(move || {
                    let fd = libc::open(marker.as_ptr(), libc::O_CREAT | libc::O_WRONLY, 0o600);
                    if fd >= 0 {
                        libc::close(fd);
                    }
                    Ok(())
                });
            }
            let slot = Mutex::new(None);
            let mut start = Box::pin(spawn(&slot, &dir, command));
            {
                // The spawner's thread waits for the list to list what it started, so no answer
                // can arrive before the start is dropped.
                let held = listed();
                let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                assert!(
                    start.as_mut().poll(&mut cx).is_pending(),
                    "the start is waiting for its answer"
                );
                drop(start);
                drop(held);
            }
            // A second request is handled after the first, so the first has been started by
            // the time this answers.
            let after = spawn(&slot, &dir, Command::new("true")).await.unwrap();
            drop(after);
            assert!(forked.exists(), "the cancelled start did fork its daemon");
            assert!(
                none_running_with(&token).await,
                "the daemon of a cancelled start still runs: {:?}",
                running_with(&token)
            );
            assert!(
                !listed().values().any(|d| d.dir == dir),
                "and it is not listed"
            );
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
