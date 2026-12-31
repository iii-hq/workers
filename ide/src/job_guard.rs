//! Ends the background jobs of a worker that died without a clean stop.
//!
//! A job leads a session of its own ([`crate::exec::host::build_command`]), so
//! nothing ends it when the worker is killed or crashes: it would run on, seen by
//! nobody, and hold its memory and its port. A clean stop ends the running jobs
//! ([`crate::jobs::kill_running_host_jobs`]). The guard does the same after any
//! other end, and no more.
//!
//! It is a second process of this program, and reads from a pipe that only the
//! worker holds open. The worker names each job there when it starts. The system
//! closes the pipe however the worker ends. Then the guard ends the named jobs whose
//! command still runs, and itself. iii Compose has the same for the workers it
//! starts.
//!
//! It keeps nothing on disk, so it knows of no other worker's jobs. Linux and
//! macOS, where a process can be told from a later one with its number.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::process::Child;
use std::sync::{Mutex, OnceLock, PoisonError};

use iii_processes::{is_running, start_token};

/// What this program is started with to be the guard.
const ARG: &str = "job-guard";

/// The guard, with the worker's end of its pipe. Without one nobody is told
/// anything.
static GUARD: OnceLock<Mutex<Child>> = OnceLock::new();

/// Whether this process was started to be the guard.
pub fn requested() -> bool {
    std::env::args_os().nth(1).is_some_and(|arg| arg == ARG)
}

/// The guard's whole life.
pub fn run() {
    let left = left_running(std::io::stdin().lock());
    for pid in &left {
        // It was the job's process a moment ago, and leads its group.
        crate::exec::host::kill_process_group(Some(*pid));
    }
    // Only now: perhaps nobody reads this any more, and then it can block or fail.
    let mut log = std::io::stderr();
    for pid in &left {
        let _ = writeln!(
            log,
            "ide job-guard: the worker is gone, so its background job with process {pid} got SIGKILL"
        );
    }
}

/// Starts the guard. Call it before anything else is started: a program that got
/// the worker's end of the pipe with it would keep the pipe open.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn start() {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let guard = std::env::current_exe().and_then(|program| {
        Command::new(program)
            .arg(ARG)
            // With the worker's variables it would be taken for a second worker.
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            // The worker's own, which Compose keeps: here it says which jobs it ended.
            .stderr(Stdio::inherit())
            // Ctrl+C and Compose signal the worker's group, and this one stays.
            .process_group(0)
            .spawn()
    });
    match guard {
        Ok(guard) => {
            let _ = GUARD.set(Mutex::new(guard));
        }
        Err(error) => {
            tracing::warn!(%error, "no job guard: background jobs would outlive a crash of this worker");
        }
    }
}

/// Names a job: its process is `pid` and started at `start`
/// (`iii_processes::start_token`). Its end needs no word, the guard looks. Whether the
/// guard was told.
pub fn name(pid: u32, start: u64) -> bool {
    let Some(guard) = GUARD.get() else {
        return false;
    };
    let mut guard = guard.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(pipe) = guard.stdin.as_mut() else {
        return false;
    };
    let told = pipe.write_all(format!("{pid} {start}\n").as_bytes());
    if let Err(error) = &told {
        tracing::warn!(%error, "the job guard is gone: background jobs would outlive a crash of this worker");
    }
    told.is_ok()
}

/// Reads what the worker says until the pipe closes. The jobs that were named and
/// whose process still runs then.
fn left_running(said: impl BufRead) -> Vec<u32> {
    let named: HashSet<_> = said
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| job(&line))
        .collect();
    let left = named.into_iter().filter(still_runs);
    left.map(|(pid, _)| pid).collect()
}

fn job(named: &str) -> Option<(u32, u64)> {
    let (pid, start) = named.split_once(' ')?;
    // 0 and 1 don't name a group to `kill`, but its own and everybody's.
    let pid = pid.parse().ok().filter(|pid| *pid > 1)?;
    Some((pid, start.parse().ok()?))
}

/// Whether the job's process itself runs. When it has ended, the job is over, and
/// what it left in its group is not touched, as after a clean stop.
fn still_runs(&(pid, start): &(u32, u64)) -> bool {
    start_token(pid) == Some(start) && is_running(pid)
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    use super::*;

    fn group() -> (Child, u64) {
        let mut sleep = Command::new("sleep");
        let child = sleep.arg("30").process_group(0).spawn().unwrap();
        let start = start_token(child.id()).unwrap();
        (child, start)
    }

    #[test]
    fn only_a_job_whose_own_process_still_runs_is_left() {
        let (mut named, start) = group();
        let (mut ended, ended_start) = group();
        // Ended, and not waited for: the number is still taken.
        ended.kill().unwrap();
        while is_running(ended.id()) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (pid, ended_pid) = (named.id(), ended.id());
        let said = [
            // An earlier job had the number.
            format!("{pid} {}", start - 1),
            format!("{pid} {start}"),
            format!("{ended_pid} {ended_start}"),
            // A later process has the number.
            format!("{} 1", std::process::id()),
            // Cut off, and no job at all.
            pid.to_string(),
            "1 1".to_string(),
            "0 0".to_string(),
            String::new(),
        ];
        let left = left_running(said.join("\n").as_bytes());
        for child in [&mut named, &mut ended] {
            let _ = child.kill();
            child.wait().unwrap();
        }
        assert_eq!(left, vec![pid]);
    }
}
