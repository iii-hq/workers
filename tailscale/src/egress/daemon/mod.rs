//! A route's `tailscaled`: started so it cannot outlive the worker, stopped in order, and one
//! left running by a worker that was killed.
//!
//! The worker stops a route's daemon when it stops the route or shuts down ([`stop_all`]). Every
//! daemon it started and has not reaped is also kept in one process-wide list ([`Daemon`]), so a
//! shutdown that cannot reach the daemons' handles in time ([`stop_listed`]) and a worker ending at
//! once on a second stop signal ([`kill_listed_and_exit`]) still stop them. Two narrow cases are
//! left to the next start ([`stop_stale`]) or, on Linux, to the parent-death signal: a daemon whose
//! spawn returns just as the list is snapshotted or taken for that exit, and every daemon when the
//! exit cannot take the list within its 200 ms. A worker killed
//! outright (SIGKILL, a crash) gets no say: on Linux each daemon is started with a parent-death
//! SIGKILL ([`Spawner`]), so the kernel stops it with the worker, unless the daemon's binary is
//! set-user-ID, set-group-ID or has file capabilities, for which the kernel drops that signal.
//! Elsewhere, and as a last resort, each daemon's pid is kept in its state folder; before a route
//! starts, a daemon still running under that pid for that same folder is stopped
//! ([`stop_stale`]).
//!
//! On Unix a daemon is stopped with SIGTERM and then SIGKILL. Egress routes start no daemon off
//! Unix (their gate needs a Unix socket to follow the daemon), so the Windows paths here only
//! keep the build whole.

mod spawner;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

pub use spawner::Spawner;

/// How long the daemons being stopped have, together, to exit after SIGTERM before they are
/// killed.
pub const GRACE: Duration = Duration::from_secs(3);

/// How long the daemons killed after [`GRACE`] have, together, to be reaped.
pub const REAP: Duration = Duration::from_secs(1);

/// How often [`stop_all`] and [`stop_listed`] look whether the daemons have exited.
const POLL: Duration = Duration::from_millis(20);

/// How long [`kill_listed_and_exit`] tries for the list's lock before it exits without it.
const EXIT_LOCK: Duration = Duration::from_millis(200);

fn pidfile(dir: &Path) -> PathBuf {
    dir.join("tailscaled.pid")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A daemon's process handle, shared by its [`Daemon`] and, off Unix, its [`Entry`].
type Handle = Arc<Mutex<tokio::process::Child>>;

/// A listed daemon: its state folder and, off Unix, where there is no kill(2), its handle.
#[derive(Clone)]
struct Entry {
    dir: PathBuf,
    #[cfg(not(unix))]
    child: Handle,
}

/// Every route daemon this process started and has not reaped, by pid. A pid is added under
/// this lock once its daemon has started and removed under it as the daemon is reaped, so a pid
/// listed here is always a child of this process (dead or alive, never someone else's): a
/// signal sent to it while the lock is held cannot reach a reused pid. The lock is never held
/// across anything that can block (a spawn, a file, another program): only across kill(2),
/// waitpid(2) without waiting, and the list itself. A daemon's own handle is locked only under
/// it.
static LISTED: Mutex<BTreeMap<u32, Entry>> = Mutex::new(BTreeMap::new());

fn listed() -> MutexGuard<'static, BTreeMap<u32, Entry>> {
    lock(&LISTED)
}

/// How a daemon is told to stop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stop {
    /// SIGTERM on Unix; ends it at once elsewhere.
    Term,
    /// SIGKILL on Unix; ends it at once elsewhere.
    Kill,
}

/// Sends `stop` to the listed daemon `pid`. Only with [`LISTED`]'s lock held and `pid` in it,
/// so it is a child of this process not yet reaped.
fn send(pid: u32, entry: &Entry, stop: Stop) {
    #[cfg(unix)]
    {
        let _ = entry;
        let signal = match stop {
            Stop::Term => libc::SIGTERM,
            Stop::Kill => libc::SIGKILL,
        };
        if let Ok(pid) = libc::pid_t::try_from(pid)
            && pid > 0
        {
            // SAFETY: kill(2) on the positive pid of a listed daemon, the list locked: a child
            // of this process not yet reaped.
            unsafe { libc::kill(pid, signal) };
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, stop);
        let _ = lock(&entry.child).start_kill();
    }
}

/// Whether the listed daemon `pid` has clearly exited. Anything less clear counts as running.
/// The pid is this process's own child, so its arguments are not looked at: on Unix,
/// waitid(2) says whether it has exited without reaping it (its handle still does that), and
/// a pid that is no longer a child of this process has been reaped.
fn has_exited(pid: u32, entry: &Entry) -> bool {
    #[cfg(unix)]
    {
        let _ = entry;
        // SAFETY: siginfo_t is plain data, valid zeroed.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: waitid(2) on one pid, neither waiting (WNOHANG) nor reaping (WNOWAIT), into
        // `info`, which it owns for the call.
        let answered = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if answered == 0 {
            // SAFETY: `info` is the siginfo waitid(2) filled, or left zeroed when the child has
            // not exited.
            return unsafe { info.si_pid() } != 0;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        matches!(lock(&entry.child).try_wait(), Ok(Some(_)))
    }
}

/// A route daemon this worker started. Listed in [`LISTED`] until it is reaped; one dropped
/// unreaped is killed first, so its command is not `kill_on_drop`: dropping this kills it and
/// unlists it under the list's lock.
pub struct Daemon {
    dir: PathBuf,
    /// `None` once reaped.
    pid: Option<u32>,
    child: Handle,
}

/// Starts `command` as the daemon of the route in `dir`: its pid kept in `dir`'s pidfile as soon
/// as its spawn returns, then listed. The list is not locked while it spawns or while the file is
/// written, so nothing that stops the listed daemons waits on either. The pidfile comes first: a
/// daemon whose spawn returns while the worker is already ending on a second stop signal, and is
/// therefore never listed, can still be found and stopped by the next start ([`stop_stale`]).
fn start(dir: &Path, command: &mut tokio::process::Command) -> std::io::Result<Daemon> {
    let child = command.spawn()?;
    let pid = child.id();
    let child: Handle = Arc::new(Mutex::new(child));
    if let Some(pid) = pid {
        let _ = std::fs::write(pidfile(dir), pid.to_string());
        listed().insert(
            pid,
            Entry {
                dir: dir.to_path_buf(),
                #[cfg(not(unix))]
                child: child.clone(),
            },
        );
    }
    Ok(Daemon {
        dir: dir.to_path_buf(),
        pid,
        child,
    })
}

impl Daemon {
    /// Reaps the daemon if it has exited (`Some`), and unlists it as it does. A daemon that
    /// cannot be waited for (`Err`) is unlisted too: its pid may no longer be this process's.
    pub fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let mut listed = listed();
        let status = lock(&self.child).try_wait();
        if !matches!(status, Ok(None))
            && let Some(pid) = self.pid.take()
        {
            listed.remove(&pid);
        }
        status
    }

    /// Sends `stop` to the daemon unless it has been reaped.
    fn send(&self, stop: Stop) {
        let listed = listed();
        if let Some(pid) = self.pid
            && let Some(entry) = listed.get(&pid)
        {
            send(pid, entry, stop);
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // Killed before it is unlisted, so a worker exiting now cannot miss it.
        let killed = {
            let mut listed = listed();
            self.pid.take().inspect(|pid| {
                let _ = lock(&self.child).start_kill();
                listed.remove(pid);
            })
        };
        // Its pidfile goes too, with the list unlocked, unless a later daemon of the route has
        // written its own by now: a daemon dropped as its start was cut short is gone.
        if let Some(pid) = killed {
            let file = pidfile(&self.dir);
            if std::fs::read_to_string(&file).is_ok_and(|text| text.trim() == pid.to_string()) {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

/// Whether `pid` is the daemon of the route in `dir`, alive: a reused pid is someone else's
/// process, another route's folder (`/x/ab` beside `/x/a`) is another route's daemon, and an
/// exited one waiting to be reaped has no arguments left. Only for a pid read from a pidfile,
/// which may be anyone's by now; a listed daemon is known to be this process's own.
fn is_ours(pid: u32, dir: &Path) -> bool {
    let wanted = format!("--statedir={}", dir.display());
    // `/proc` keeps each argument whole.
    if let Ok(bytes) = std::fs::read(format!("/proc/{pid}/cmdline")) {
        return bytes.split(|b| *b == 0).any(|arg| arg == wanted.as_bytes());
    }
    // `ps` joins them with spaces, which a folder may contain too: match it between spaces.
    Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .is_ok_and(|out| {
            format!(" {} ", String::from_utf8_lossy(&out.stdout).trim_end())
                .contains(&format!(" {wanted} "))
        })
}

/// Stops the daemon named in `dir`'s pidfile, if it still runs for `dir`. It blocks, on files and
/// other programs.
pub fn stop_stale(dir: &Path) {
    let file = pidfile(dir);
    let Some(pid) = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
    else {
        return;
    };
    if is_ours(pid, dir) {
        tracing::warn!(pid, dir = %dir.display(), "stopping a route daemon left from before");
        let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
        for _ in 0..20 {
            if !is_ours(pid, dir) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if is_ours(pid, dir) {
            let _ = Command::new("/bin/kill")
                .args(["-9", &pid.to_string()])
                .status();
        }
    }
    let _ = std::fs::remove_file(file);
}

/// Stops the daemons all at once: SIGTERM to every one, up to [`GRACE`] in all for them to exit,
/// then SIGKILL to the rest and up to [`REAP`] in all to reap them. Each one's pidfile goes, so
/// the next start finds nothing to stop. Bounded by `GRACE + REAP` however many there are.
pub async fn stop_all(mut running: Vec<Daemon>) {
    reap_exited(&mut running);
    for daemon in &running {
        daemon.send(Stop::Term);
    }
    reap_within(&mut running, GRACE).await;
    for daemon in &running {
        tracing::warn!(pid = daemon.pid, dir = %daemon.dir.display(), "a route daemon ignored SIGTERM; killing it");
        daemon.send(Stop::Kill);
    }
    reap_within(&mut running, REAP).await;
    for daemon in running {
        tracing::error!(pid = daemon.pid, dir = %daemon.dir.display(), "a killed route daemon was not reaped in time");
        let _ = std::fs::remove_file(pidfile(&daemon.dir));
    }
}

/// Reaps those of `running` that have exited, and removes their pidfiles.
fn reap_exited(running: &mut Vec<Daemon>) {
    running.retain_mut(|daemon| {
        let pid = daemon.pid;
        let exited = pid.is_none()
            || match daemon.try_wait() {
                Ok(status) => status.is_some(),
                Err(error) => {
                    tracing::error!(pid, dir = %daemon.dir.display(), %error, "could not wait for a route daemon");
                    true
                }
            };
        if exited {
            let _ = std::fs::remove_file(pidfile(&daemon.dir));
        }
        !exited
    });
}

/// Reaps `running` as they exit, for up to `limit`.
async fn reap_within(running: &mut Vec<Daemon>, limit: Duration) {
    let until = tokio::time::Instant::now() + limit;
    loop {
        reap_exited(running);
        if running.is_empty() || tokio::time::Instant::now() >= until {
            return;
        }
        tokio::time::sleep_until(until.min(tokio::time::Instant::now() + POLL)).await;
    }
}

/// Those of `daemons` still listed and not clearly exited. The list is locked only to read it;
/// each daemon is looked at with it unlocked.
fn still_running(daemons: Vec<(u32, Entry)>) -> Vec<(u32, Entry)> {
    let listed: Vec<u32> = {
        let listed = listed();
        daemons
            .iter()
            .map(|(pid, _)| *pid)
            .filter(|pid| listed.contains_key(pid))
            .collect()
    };
    daemons
        .into_iter()
        .filter(|(pid, entry)| listed.contains(pid) && !has_exited(*pid, entry))
        .collect()
}

/// Sends `stop` to those of `daemons` still listed, and names them.
fn send_listed(daemons: &[(u32, Entry)], stop: Stop) -> Vec<(u32, PathBuf)> {
    let listed = listed();
    daemons
        .iter()
        .filter(|(pid, _)| listed.contains_key(pid))
        .map(|(pid, entry)| {
            send(*pid, entry, stop);
            (*pid, entry.dir.clone())
        })
        .collect()
}

/// Waits up to `limit` for the daemons in `running` to exit, and names those that have not.
async fn exit_within(mut running: Vec<(u32, Entry)>, limit: Duration) -> Vec<(u32, Entry)> {
    let until = tokio::time::Instant::now() + limit;
    loop {
        running = still_running(running);
        if running.is_empty() || tokio::time::Instant::now() >= until {
            return running;
        }
        tokio::time::sleep_until(until.min(tokio::time::Instant::now() + POLL)).await;
    }
}

/// Stops every listed daemon, for a shutdown that cannot reach their handles (a pass holds them
/// and did not end in time): SIGTERM to every one, up to [`GRACE`] in all for them to exit, then
/// SIGKILL to the rest and up to [`REAP`] in all for them to go. It cannot reap them, since
/// their handles are elsewhere, so it watches them instead. Bounded by `GRACE + REAP`.
pub async fn stop_listed() {
    let snapshot: Vec<(u32, Entry)> = listed()
        .iter()
        .map(|(pid, entry)| (*pid, entry.clone()))
        .collect();
    let running = still_running(snapshot);
    send_listed(&running, Stop::Term);
    let ignored = exit_within(running, GRACE).await;
    if ignored.is_empty() {
        return;
    }
    for (pid, dir) in send_listed(&ignored, Stop::Kill) {
        tracing::warn!(pid, dir = %dir.display(), "a route daemon ignored SIGTERM; killing it");
    }
    for (pid, entry) in exit_within(ignored, REAP).await {
        tracing::error!(pid, dir = %entry.dir.display(), "a killed route daemon did not go in time");
    }
}

/// SIGKILLs every listed daemon and ends the process with `code`, at once. It tries for the
/// list's lock for up to [`EXIT_LOCK`] and exits whether or not it got it; once it has it, the
/// list stays locked until the process has gone, so no daemon is listed in between. It logs each
/// daemon it killed by its pid, once all of them are killed.
pub fn kill_listed_and_exit(code: i32) -> ! {
    let until = std::time::Instant::now() + EXIT_LOCK;
    let listed = loop {
        match LISTED.try_lock() {
            Ok(listed) => break Some(listed),
            Err(TryLockError::Poisoned(poisoned)) => break Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(TryLockError::WouldBlock) => break None,
        }
    };
    if let Some(listed) = &listed {
        for (pid, entry) in listed.iter() {
            send(*pid, entry, Stop::Kill);
        }
        for (pid, entry) in listed.iter() {
            tracing::warn!(pid, dir = %entry.dir.display(), "killed route daemon {pid} on the way out");
        }
    } else {
        tracing::error!("the route daemons' list stayed locked; exiting without killing them");
    }
    std::process::exit(code)
}

/// Serializes the tests that start daemons in this process: [`stop_listed`] stops every listed
/// one, another test's included.
#[cfg(all(test, unix))]
pub static SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// Waits up to two seconds for `daemon` to exit, reaping it through [`Daemon::try_wait`], which
/// unlists it, as a pass does.
#[cfg(all(test, unix))]
pub async fn reaped(daemon: &mut Daemon) -> std::process::ExitStatus {
    for _ in 0..200 {
        if let Some(status) = daemon.try_wait().unwrap() {
            assert!(daemon.pid.is_none(), "a reaped daemon has no pid");
            return status;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the daemon {:?} did not exit", daemon.pid);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A `sh` that runs until it is killed, named as a daemon of `dir`, and writes `dir/ready`
    /// once it runs; with `ignore_term`, it ignores SIGTERM from then on.
    fn stand_in(dir: &Path, ignore_term: bool) -> tokio::process::Command {
        let trap = if ignore_term { "trap '' TERM; " } else { "" };
        let mut command = tokio::process::Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(format!("{trap}: > \"$1\"; while :; do sleep 0.05; done"))
            .arg("sh")
            .arg(dir.join("ready"))
            .arg(format!("--statedir={}", dir.display()));
        command
    }

    async fn ready(dir: &Path) {
        for _ in 0..500 {
            if dir.join("ready").exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{} never ran", dir.display());
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ts-daemon-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn signalled(status: std::process::ExitStatus) -> Option<i32> {
        use std::os::unix::process::ExitStatusExt;
        status.signal()
    }

    #[tokio::test]
    async fn listed_daemons_get_their_grace_and_are_then_killed() {
        let _serial = SERIAL.lock().await;
        let (term, ignores) = (folder("listed-term"), folder("listed-ignores"));
        let mut leaves = start(&term, &mut stand_in(&term, false)).unwrap();
        let mut stays = start(&ignores, &mut stand_in(&ignores, true)).unwrap();
        let (leaves_pid, stays_pid) = (leaves.pid.unwrap(), stays.pid.unwrap());
        assert!(listed().contains_key(&leaves_pid) && listed().contains_key(&stays_pid));
        ready(&term).await;
        ready(&ignores).await;

        let begun = std::time::Instant::now();
        stop_listed().await;
        let took = begun.elapsed();
        assert!(
            took >= GRACE,
            "the one that ignores SIGTERM had its grace: {took:?}"
        );
        assert!(took < GRACE + REAP + Duration::from_secs(1), "{took:?}");
        assert_eq!(signalled(reaped(&mut leaves).await), Some(libc::SIGTERM));
        assert_eq!(signalled(reaped(&mut stays).await), Some(libc::SIGKILL));
        assert!(!listed().contains_key(&leaves_pid) && !listed().contains_key(&stays_pid));
        let _ = std::fs::remove_dir_all(term);
        let _ = std::fs::remove_dir_all(ignores);
    }

    /// Each test's daemons, listed, as [`stop_listed`] sees them.
    fn entry(pid: u32) -> Entry {
        listed().get(&pid).cloned().expect("listed")
    }

    #[tokio::test]
    async fn a_listed_daemon_counts_as_running_until_it_has_clearly_exited() {
        let _serial = SERIAL.lock().await;
        let dir = folder("exited");
        let mut daemon = start(&dir, &mut stand_in(&dir, false)).unwrap();
        let pid = daemon.pid.unwrap();
        ready(&dir).await;
        let listed_as = entry(pid);
        // Running: its arguments are not what says so.
        assert!(!has_exited(pid, &listed_as));
        assert_eq!(still_running(vec![(pid, listed_as.clone())]).len(), 1);
        // Exited and not yet reaped: clearly exited, and still unreaped (waitid left it).
        daemon.send(Stop::Kill);
        let mut seen = false;
        for _ in 0..200 {
            if has_exited(pid, &listed_as) {
                seen = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(seen, "the killed daemon {pid} shows as exited");
        assert!(listed().contains_key(&pid), "and is still listed");
        assert_eq!(signalled(reaped(&mut daemon).await), Some(libc::SIGKILL));
        // Reaped: no longer this process's child, so gone.
        assert!(has_exited(pid, &listed_as));
        assert!(still_running(vec![(pid, listed_as)]).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The stand-in is not `kill_on_drop`, so only [`Daemon`]'s own drop can kill it.
    #[tokio::test]
    async fn a_daemon_dropped_unreaped_is_killed_and_unlisted() {
        let _serial = SERIAL.lock().await;
        let dir = folder("dropped");
        let daemon = start(&dir, &mut stand_in(&dir, true)).unwrap();
        let pid = daemon.pid.unwrap();
        // Its arguments show once it runs, a moment after its start returns.
        ready(&dir).await;
        assert!(is_ours(pid, &dir));
        assert!(pidfile(&dir).exists());
        drop(daemon);
        assert!(!listed().contains_key(&pid));
        assert!(!pidfile(&dir).exists(), "its pidfile went with it");
        let mut gone = false;
        for _ in 0..200 {
            if !is_ours(pid, &dir) {
                gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(gone, "the dropped daemon {pid} still runs");
        let _ = std::fs::remove_dir_all(dir);
    }
}
