//! Ending one of Claude Code's background tasks for real (H26's `stop`).
//!
//! Claude Code starts each background shell and monitor in a process group
//! (and session) of its own, so a signal to that group ends the task and
//! everything it started, and nothing else. The hard part is naming the
//! group, never another one:
//!
//! - **A shell** writes its output straight into its `.output` file (its
//!   stdout and stderr are that file, which is named after the task id). The
//!   groups whose leader holds that very file open for writing are the
//!   task's; a group whose leader is gone counts only when its members are in
//!   a session of the group's own (Claude Code's `setsid`).
//! - **A monitor**'s stdout is a pipe to Claude Code, which writes the file
//!   itself. Its group is the one whose leader leads its own session, runs
//!   the monitor's command (`eval '<command>'`, as Claude Code starts it),
//!   does not write a task's `.output` (a background shell with the same
//!   command does), and whose environment names the conversation's Claude
//!   Code session (`CLAUDE_CODE_SESSION_ID`). Exactly one such group, or
//!   nothing is sent.
//!
//! This worker's own group is never signalled, and neither is group 1 or 0.
//! The group gets SIGTERM, then SIGKILL after 3 s if any member still runs
//! (found again, by the same test, before the second signal).
//!
//! Linux reads `/proc`; macOS asks `lsof` and `ps`. Elsewhere nothing is
//! found.

use std::path::Path;
use std::time::{Duration, Instant};

/// How long a group has after SIGTERM, then after SIGKILL.
const TERM_WAIT: Duration = Duration::from_secs(3);
const KILL_WAIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(100);

/// What names a task's process group.
#[derive(Debug, Clone)]
pub enum Target {
    /// A shell: its `.output` file (absolute, as Claude Code named it).
    Shell { output: std::path::PathBuf },
    /// A monitor: its command, and the Claude Code session that runs it.
    Monitor { command: String, session: String },
}

/// A process, as far as the search needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    /// Its session; the group when the system does not say (macOS).
    pub sid: i32,
    /// A zombie: it ended and waits to be reaped.
    pub zombie: bool,
}

/// The process groups of `target`.
pub fn groups(target: &Target) -> Result<Vec<i32>, String> {
    let own = own_group();
    let procs = sys::procs();
    match target {
        Target::Shell { output } => Ok(shell_groups(&procs, &sys::writers(output), own)),
        Target::Monitor { command, session } => {
            let found = monitor_groups(&procs, own, |pid| {
                sys::runs(pid, command)
                    && !sys::stdout(pid).as_deref().is_some_and(is_task_output)
                    && sys::env(pid, "CLAUDE_CODE_SESSION_ID") == Some(session.clone())
            });
            match found.len() {
                0 | 1 => Ok(found),
                n => Err(format!(
                    "{n} processes run this monitor's command in the session; none was stopped"
                )),
            }
        }
    }
}

/// Names the process groups of `target`, comparable with what other workers of this
/// machine name. Empty when none is found. Blocking.
pub fn group_keys(target: &Target) -> Vec<String> {
    let groups = groups(target).unwrap_or_default();
    let ids = groups.into_iter().filter_map(|g| u32::try_from(g).ok());
    ids.filter_map(iii_processes::group_key).collect()
}

/// The groups among `procs` whose leader is one of `writers` (the
/// processes that hold the shell's file open for writing), or whose leader is
/// gone while a writer is in a session of the group's own.
pub fn shell_groups(procs: &[Proc], writers: &[i32], own: i32) -> Vec<i32> {
    let mut out = Vec::new();
    for pid in writers {
        let Some(p) = procs.iter().find(|p| p.pid == *pid) else {
            continue;
        };
        if p.pgid <= 1 || p.pgid == own || out.contains(&p.pgid) {
            continue;
        }
        let leader = procs.iter().find(|q| q.pid == p.pgid);
        let ok = match leader {
            Some(leader) => writers.contains(&leader.pid),
            None => p.sid == p.pgid,
        };
        if ok {
            out.push(p.pgid);
        }
    }
    out
}

/// The groups among `procs` whose leader leads its own session (and is not
/// this worker's group) and passes `matches`.
pub fn monitor_groups(procs: &[Proc], own: i32, matches: impl Fn(i32) -> bool) -> Vec<i32> {
    procs
        .iter()
        .filter(|p| p.pid > 1 && p.pid == p.pgid && p.pid == p.sid && p.pgid != own && !p.zombie)
        .filter(|p| matches(p.pid))
        .map(|p| p.pgid)
        .collect()
}

/// Whether a process of the group `pgid` still runs (a zombie does not).
fn alive(pgid: i32) -> bool {
    // SAFETY: signal 0 only checks that the group exists.
    if unsafe { libc::kill(-pgid, 0) } != 0 {
        return false;
    }
    sys::procs().iter().any(|p| p.pgid == pgid && !p.zombie)
}

fn wait_gone(groups: &[i32], wait: Duration) -> bool {
    let until = Instant::now() + wait;
    loop {
        if groups.iter().all(|g| !alive(*g)) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// How a stop went.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The task's group got the signals and no member runs any more.
    Ended,
    /// No process of the task was found: it may have ended already.
    NotFound,
}

/// Ends the task's process group: SIGTERM, then SIGKILL to what still
/// runs after [`TERM_WAIT`] and is still the task's. Blocking.
pub fn stop(target: &Target) -> Result<Outcome, String> {
    let found = groups(target)?;
    if found.is_empty() {
        return Ok(Outcome::NotFound);
    }
    for g in &found {
        // SAFETY: a negative pid signals the whole group `g`, which the
        // search above tied to this task.
        unsafe { libc::kill(-*g, libc::SIGTERM) };
    }
    if wait_gone(&found, TERM_WAIT) {
        return Ok(Outcome::Ended);
    }
    // Only what is still the task's: a group that ended and whose id came
    // back for something else is not found again.
    let again: Vec<i32> = groups(target)
        .unwrap_or_default()
        .into_iter()
        .filter(|g| found.contains(g))
        .collect();
    for g in &again {
        // SAFETY: as above, found again by the same test.
        unsafe { libc::kill(-*g, libc::SIGKILL) };
    }
    if wait_gone(&found, KILL_WAIT) {
        Ok(Outcome::Ended)
    } else {
        Err("the task's processes still run after SIGKILL".into())
    }
}

fn own_group() -> i32 {
    // SAFETY: getpgrp cannot fail.
    unsafe { libc::getpgrp() }
}

/// The ways Claude Code may have quoted `command` inside `eval '…'`.
fn quoted_forms(command: &str) -> Vec<String> {
    let mut forms = vec![
        command.replace('\'', "'\"'\"'"),
        command.replace('\'', "'\\''"),
    ];
    if !command.contains('\'') {
        forms.truncate(1);
    }
    forms.into_iter().map(|q| format!("eval '{q}'")).collect()
}

/// Whether `path` is a task's `.output` file (`…/tasks/<id>.output`).
pub fn is_task_output(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "output")
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|d| d == "tasks")
}

/// Whether a process's command line (its arguments joined with spaces)
/// runs `command` as Claude Code starts a monitor.
pub fn cmdline_runs(cmdline: &str, command: &str) -> bool {
    !command.trim().is_empty()
        && quoted_forms(command)
            .iter()
            .any(|f| cmdline.contains(f.as_str()))
}

#[cfg(target_os = "linux")]
mod sys {
    use super::Proc;
    use std::path::Path;

    fn pids() -> Vec<i32> {
        std::fs::read_dir("/proc")
            .map(|d| {
                d.flatten()
                    .filter_map(|e| e.file_name().to_str()?.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `/proc/<pid>/stat`: the fields after the command's closing paren.
    fn stat(pid: i32) -> Option<Proc> {
        let raw = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = &raw[raw.rfind(')')? + 1..];
        let mut f = rest.split_whitespace();
        let state = f.next()?;
        let ppid = f.next()?.parse().ok()?;
        let pgid = f.next()?.parse().ok()?;
        let sid = f.next()?.parse().ok()?;
        Some(Proc {
            pid,
            ppid,
            pgid,
            sid,
            zombie: state == "Z" || state == "X",
        })
    }

    pub fn procs() -> Vec<Proc> {
        pids().into_iter().filter_map(stat).collect()
    }

    /// The processes that hold `target` open for writing.
    pub fn writers(target: &Path) -> Vec<i32> {
        let Ok(target) = std::fs::canonicalize(target) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for pid in pids() {
            let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
                continue;
            };
            for fd in fds.flatten() {
                if std::fs::read_link(fd.path()).ok().as_deref() != Some(target.as_path()) {
                    continue;
                }
                let info = std::fs::read_to_string(format!(
                    "/proc/{pid}/fdinfo/{}",
                    fd.file_name().to_string_lossy()
                ))
                .unwrap_or_default();
                let flags = info
                    .lines()
                    .find_map(|l| l.strip_prefix("flags:"))
                    .and_then(|v| u32::from_str_radix(v.trim(), 8).ok());
                // O_WRONLY or O_RDWR.
                if flags.is_some_and(|f| f & 0o3 != 0) {
                    out.push(pid);
                    break;
                }
            }
        }
        out
    }

    pub fn runs(pid: i32, command: &str) -> bool {
        std::fs::read(format!("/proc/{pid}/cmdline"))
            .map(|raw| {
                let line: String = String::from_utf8_lossy(&raw).replace('\0', " ");
                super::cmdline_runs(&line, command)
            })
            .unwrap_or(false)
    }

    /// Where the process's stdout goes, when it is a path.
    pub fn stdout(pid: i32) -> Option<std::path::PathBuf> {
        std::fs::read_link(format!("/proc/{pid}/fd/1")).ok()
    }

    pub fn env(pid: i32, key: &str) -> Option<String> {
        let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        let prefix = format!("{key}=");
        raw.split(|b| *b == 0)
            .filter_map(|kv| std::str::from_utf8(kv).ok())
            .find_map(|kv| kv.strip_prefix(prefix.as_str()).map(str::to_string))
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::Proc;
    use std::path::Path;
    use std::process::Command;

    fn output(cmd: &mut Command) -> String {
        cmd.output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }

    /// Every process: `ps` gives no session id, so the group stands for it.
    pub fn procs() -> Vec<Proc> {
        output(Command::new("ps").args(["-axo", "pid=,ppid=,pgid=,stat="]))
            .lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                let pid = f.next()?.parse().ok()?;
                let ppid = f.next()?.parse().ok()?;
                let pgid = f.next()?.parse().ok()?;
                let stat = f.next().unwrap_or_default();
                Some(Proc {
                    pid,
                    ppid,
                    pgid,
                    sid: pgid,
                    zombie: stat.starts_with('Z'),
                })
            })
            .collect()
    }

    /// `lsof -F pa`: a `p<pid>` line, then an `a<mode>` line per file.
    pub fn writers(target: &Path) -> Vec<i32> {
        let text = output(
            Command::new("lsof")
                .args(["-nP", "-w", "-F", "pa", "--"])
                .arg(target),
        );
        let mut out = Vec::new();
        let mut pid = None;
        for line in text.lines() {
            if let Some(p) = line.strip_prefix('p') {
                pid = p.parse().ok();
            } else if let Some(mode) = line.strip_prefix('a')
                && (mode.contains('w') || mode.contains('u'))
                && let Some(p) = pid
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
        out
    }

    pub fn runs(pid: i32, command: &str) -> bool {
        let line = output(
            Command::new("ps")
                .args(["-ww", "-o", "command=", "-p"])
                .arg(pid.to_string()),
        );
        super::cmdline_runs(&line, command)
    }

    /// `lsof -d 1 -F n`: the file of the process's stdout.
    pub fn stdout(pid: i32) -> Option<std::path::PathBuf> {
        let text = output(
            Command::new("lsof")
                .args(["-nP", "-w", "-a", "-d", "1", "-F", "n", "-p"])
                .arg(pid.to_string()),
        );
        text.lines()
            .find_map(|l| l.strip_prefix('n'))
            .map(std::path::PathBuf::from)
    }

    /// `ps -E` prints the environment after the command.
    pub fn env(pid: i32, key: &str) -> Option<String> {
        let line = output(
            Command::new("ps")
                .args(["-E", "-ww", "-o", "command=", "-p"])
                .arg(pid.to_string()),
        );
        let prefix = format!(" {key}=");
        let at = line.find(&prefix)? + prefix.len();
        line[at..].split_whitespace().next().map(str::to_string)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod sys {
    use super::Proc;
    use std::path::Path;

    pub fn procs() -> Vec<Proc> {
        Vec::new()
    }
    pub fn writers(_: &Path) -> Vec<i32> {
        Vec::new()
    }
    pub fn runs(_: i32, _: &str) -> bool {
        false
    }
    pub fn env(_: i32, _: &str) -> Option<String> {
        None
    }
    pub fn stdout(_: i32) -> Option<std::path::PathBuf> {
        None
    }
}

/// Whether some process holds `path` open for writing.
pub fn has_writer(path: &Path) -> bool {
    !sys::writers(path).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    fn p(pid: i32, pgid: i32, sid: i32) -> Proc {
        Proc {
            pid,
            ppid: 1,
            pgid,
            sid,
            zombie: false,
        }
    }

    #[test]
    fn a_shell_group_is_one_whose_leader_writes_the_file() {
        let procs = vec![
            p(100, 100, 100), // the task's shell, its own session
            p(101, 100, 100), // its child
            p(200, 200, 200), // something else
            p(300, 50, 50),   // writes the file, but its leader (50) does not
            p(50, 50, 50),
        ];
        assert_eq!(shell_groups(&procs, &[100, 101], 7), vec![100]);
        // A writer in a group whose leader holds nothing is left alone.
        assert_eq!(shell_groups(&procs, &[300], 7), Vec::<i32>::new());
        // This worker's own group never.
        assert_eq!(shell_groups(&procs, &[100], 100), Vec::<i32>::new());
        // A leader gone: only a writer in the group's own session counts.
        let gone = vec![p(501, 500, 500), p(601, 600, 1)];
        assert_eq!(shell_groups(&gone, &[501, 601], 7), vec![500]);
    }

    #[test]
    fn a_monitor_group_leads_its_own_session() {
        let procs = vec![p(10, 10, 10), p(11, 10, 10), p(20, 20, 5), p(30, 30, 30)];
        let found = monitor_groups(&procs, 30, |_| true);
        assert_eq!(found, vec![10]);
    }

    #[test]
    fn the_command_is_found_as_claude_code_quotes_it() {
        let line = "/usr/bin/zsh -c source snap.sh && eval 'while true; do echo hb; sleep 4; done' < /dev/null";
        assert!(cmdline_runs(line, "while true; do echo hb; sleep 4; done"));
        assert!(!cmdline_runs(line, "while true; do echo hb; done"));
        assert!(!cmdline_runs(line, "  "));
        let quoted = "zsh -c eval 'echo '\"'\"'hi'\"'\"''";
        assert!(cmdline_runs(quoted, "echo 'hi'"));
    }

    /// `sh -c script` in a session (and group) of its own, its output in
    /// `out` when given.
    fn spawn(script: &str, out: Option<&Path>, env: &[(&str, &str)]) -> Child {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg(script).stdin(Stdio::null());
        match out {
            Some(file) => {
                let f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(file)
                    .unwrap();
                cmd.stdout(f.try_clone().unwrap()).stderr(f);
            }
            None => {
                cmd.stdout(Stdio::piped()).stderr(Stdio::null());
            }
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        // SAFETY: setsid in the child before exec, as Claude Code does.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        cmd.spawn().unwrap()
    }

    /// Reaps `child` in the background, as Claude Code reaps its tasks.
    fn reap(mut child: Child) -> std::thread::JoinHandle<Option<std::process::ExitStatus>> {
        std::thread::spawn(move || child.wait().ok())
    }

    fn running(pid: i32) -> bool {
        // SAFETY: signal 0 checks only.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn stop_ends_the_shell_that_writes_the_file_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let tasks = dir.path().join("tasks");
        std::fs::create_dir_all(&tasks).unwrap();
        let out = tasks.join("bk1test.output");
        let other = tasks.join("bk2test.output");
        let task = spawn("echo start; sleep 300 & wait", Some(&out), &[]);
        let bystander = spawn("sleep 300", Some(&other), &[]);
        let (task_pid, by_pid) = (task.id() as i32, bystander.id() as i32);
        let (task, bystander) = (reap(task), reap(bystander));
        // Until the shell has the file open.
        let until = Instant::now() + Duration::from_secs(5);
        while !has_writer(&out) && Instant::now() < until {
            std::thread::sleep(POLL);
        }
        let target = Target::Shell {
            output: out.clone(),
        };
        assert_eq!(groups(&target).unwrap(), vec![task_pid]);
        // What the shell worker calls the same group.
        let key = iii_processes::group_key(task_pid as u32).unwrap();
        assert_eq!(group_keys(&target), [key]);

        assert_eq!(stop(&target).unwrap(), Outcome::Ended);
        assert!(task.join().unwrap().is_some());
        assert!(!running(task_pid));
        assert!(running(by_pid), "another task's shell was signalled");
        // Nothing left to stop.
        assert_eq!(stop(&target).unwrap(), Outcome::NotFound);

        // SAFETY: the bystander is this test's own child.
        unsafe { libc::kill(-by_pid, libc::SIGKILL) };
        bystander.join().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stop_ends_the_monitor_of_the_session_only() {
        let session = format!("test-{}", uuid::Uuid::new_v4());
        let other = format!("test-{}", uuid::Uuid::new_v4());
        let command = format!("while true; do echo {session}; sleep 1; done");
        let script = format!("eval '{command}'");
        let monitor = spawn(&script, None, &[("CLAUDE_CODE_SESSION_ID", &session)]);
        let foreign = spawn(&script, None, &[("CLAUDE_CODE_SESSION_ID", &other)]);
        // A background shell of the same session with the same command
        // writes its task's `.output`: not the monitor.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tasks")).unwrap();
        let shell = spawn(
            &script,
            Some(&dir.path().join("tasks").join("bshell1.output")),
            &[("CLAUDE_CODE_SESSION_ID", &session)],
        );
        let (m_pid, f_pid, s_pid) = (monitor.id() as i32, foreign.id() as i32, shell.id() as i32);
        let (monitor, foreign, shell) = (reap(monitor), reap(foreign), reap(shell));
        std::thread::sleep(Duration::from_millis(200));
        let target = Target::Monitor {
            command: command.clone(),
            session: session.clone(),
        };
        assert_eq!(groups(&target).unwrap(), vec![m_pid]);
        assert_eq!(stop(&target).unwrap(), Outcome::Ended);
        assert!(monitor.join().unwrap().is_some());
        assert!(running(f_pid), "another session's monitor was signalled");
        assert!(
            running(s_pid),
            "a shell with the same command was signalled"
        );
        // SAFETY: this test's own child.
        unsafe { libc::kill(-s_pid, libc::SIGKILL) };
        shell.join().unwrap();

        // Two monitors with the same command in one session: neither.
        let twin = spawn(&script, None, &[("CLAUDE_CODE_SESSION_ID", &other)]);
        let t_pid = twin.id() as i32;
        let twin = reap(twin);
        std::thread::sleep(Duration::from_millis(200));
        let both = Target::Monitor {
            command,
            session: other,
        };
        assert!(stop(&both).is_err());
        assert!(running(f_pid) && running(t_pid));
        for pid in [f_pid, t_pid] {
            // SAFETY: this test's own children.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
        foreign.join().unwrap();
        twin.join().unwrap();
    }
}
