//! The stdio runtime: the child's environment, its spawn in its own process
//! group, the stderr ring and the restart policy.

use std::collections::{BTreeMap, VecDeque};
use std::io::ErrorKind;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(windows)]
use process_wrap::tokio::JobObject;
#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use schemars::JsonSchema;
use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};
use tokio::time::{Instant, timeout};

use crate::config::StdioEntry;
use crate::refs::Resolved;
use crate::server::{Backoff, ErrorCode, ExitInfo, ServerError, Timings, now_ms};
use crate::translate::scrub;

/// The only names a stdio child inherits from the worker's environment.
#[cfg(unix)]
pub const BASE_ENV: &[&str] = &[
    "HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER", "LANG", "LC_ALL", "TMPDIR",
];
#[cfg(windows)]
pub const BASE_ENV: &[&str] = &[
    "APPDATA",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "PATH",
    "PROCESSOR_ARCHITECTURE",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "USERNAME",
    "USERPROFILE",
];

/// The child's whole environment, sorted by name: the `BASE_ENV` names the
/// parent has, then the entry's own `env` over them. A name the entry sets
/// itself is passed as written, `III_*` included.
pub fn child_env(
    parent: &dyn Fn(&str) -> Option<String>,
    entry: &StdioEntry,
    resolved: &Resolved,
) -> Vec<(String, String)> {
    let mut env: BTreeMap<String, String> = BASE_ENV
        .iter()
        .filter_map(|k| parent(k).map(|v| (k.to_string(), v)))
        .collect();
    for (k, v) in &entry.env {
        env.insert(k.clone(), resolved.text(v));
    }
    env.into_iter().collect()
}

/// The file the entry's command runs: found on the child's `PATH` as a start
/// finds it, without following links. As it is written when it has a folder,
/// or is found nowhere.
pub fn program(entry: &StdioEntry, resolved: &Resolved, worker_cwd: &Path) -> String {
    let env = child_env(&|k| std::env::var(k).ok(), entry, resolved);
    // Windows takes `Path` for the same name, and the last one of them.
    let path = env.iter().rfind(|(k, _)| match cfg!(windows) {
        true => k.eq_ignore_ascii_case("PATH"),
        false => k == "PATH",
    });
    let cwd = entry.cwd.as_deref().unwrap_or(worker_cwd);
    find(&entry.command, path.map_or("", |(_, path)| path), cwd)
}

fn find(command: &str, path: &str, cwd: &Path) -> String {
    if command.contains(['/', '\\']) || path.is_empty() {
        return command.to_string();
    }
    // A start on Windows adds the ending to a name that has none.
    let file = match cfg!(windows) && !command.contains('.') {
        true => format!("{command}.exe"),
        false => command.to_string(),
    };
    std::env::split_paths(path)
        // An empty entry is the program's folder on Unix, and nothing on Windows.
        .filter(|folder| cfg!(unix) || !folder.as_os_str().is_empty())
        .map(|folder| cwd.join(folder).join(&file))
        .find(|program| runs(program))
        .map_or_else(|| command.into(), |at| at.to_string_lossy().into_owned())
}

/// What a start passes over on `PATH`: a folder, or a file this user may not run.
fn runs(program: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(name) = std::ffi::CString::new(program.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `name` is a C string that lives through the call.
        program.is_file() && unsafe { libc::access(name.as_ptr(), libc::X_OK) } == 0
    }
    #[cfg(not(unix))]
    program.is_file()
}

/// A started child and its three pipes.
pub struct Spawned {
    pub stdout: ChildStdout,
    pub stdin: ChildStdin,
    pub stderr: ChildStderr,
    pub child: ChildGuard,
    pub pid: Option<u32>,
}

/// Runs the entry's command directly, no shell, in its own process group
/// (a job object on Windows), with `child_env` as its whole environment.
/// `program`: the file [`program`] found, so that the one that runs is the one
/// the server is known by. It sees itself called by the command's own name.
pub fn spawn(
    entry: &StdioEntry,
    program: &str,
    resolved: &Resolved,
    worker_cwd: &Path,
) -> Result<Spawned, ServerError> {
    let failed = |message: String| ServerError::new(ErrorCode::SpawnFailed, message);
    let cwd = entry.cwd.as_deref().unwrap_or(worker_cwd);
    // Checked first: a missing directory is `NotFound` too, like a missing command.
    if !cwd.is_dir() {
        let cwd = cwd.display();
        return Err(failed(format!("working directory `{cwd}` does not exist")));
    }
    let env = child_env(&|k| std::env::var(k).ok(), entry, resolved);
    let mut command = CommandWrap::with_new(program, |c| {
        #[cfg(unix)]
        c.arg0(&entry.command);
        c.args(entry.args.iter().map(|a| resolved.text(a)))
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    });
    command.wrap(KillOnDrop);
    #[cfg(unix)]
    command.wrap(ProcessGroup::leader());
    #[cfg(windows)]
    command.wrap(JobObject);
    let command_name = &entry.command;
    let mut child = command.spawn().map_err(|e| match e.kind() {
        // With `env_clear`, the program is looked up on the child's PATH.
        ErrorKind::NotFound => {
            let path = env
                .iter()
                .find(|(k, _)| k == "PATH")
                .map(|(_, v)| v.as_str());
            let path = path.unwrap_or_default();
            failed(format!(
                "command `{command_name}` not found on PATH `{path}`"
            ))
        }
        _ => failed(format!("could not start `{command_name}`: {e}")),
    })?;
    let pipes = (
        child.stdin().take(),
        child.stdout().take(),
        child.stderr().take(),
    );
    let (Some(stdin), Some(stdout), Some(stderr)) = pipes else {
        unreachable!("all three pipes are piped");
    };
    let pid = child.id();
    Ok(Spawned {
        stdout,
        stdin,
        stderr,
        child: ChildGuard {
            child,
            exited: false,
        },
        pid,
    })
}

/// Owns a started child; dropping it kills the child's whole group.
pub struct ChildGuard {
    child: Box<dyn ChildWrapper>,
    exited: bool,
}

impl ChildGuard {
    /// Waits for the child to exit, then kills what is left of its group.
    pub async fn wait(&mut self) -> ExitInfo {
        let status = self.child.wait().await;
        if !self.exited {
            // A group kill on Unix: a wrapper that dies takes what it started with it.
            let _ = self.child.start_kill();
            self.exited = true;
        }
        match status {
            Ok(status) => ExitInfo {
                code: status.code(),
                #[cfg(unix)]
                signal: std::os::unix::process::ExitStatusExt::signal(&status),
                #[cfg(not(unix))]
                signal: None,
            },
            Err(_) => ExitInfo {
                code: None,
                signal: None,
            },
        }
    }

    /// SIGTERM to the group, `grace` to exit, then SIGKILL to the group. On
    /// Windows, `grace` to exit, then the job is terminated. The caller has
    /// already closed stdin.
    pub async fn stop(mut self, grace: Duration) -> ExitInfo {
        #[cfg(unix)]
        if !self.exited {
            let _ = self.child.signal(libc::SIGTERM);
        }
        if let Ok(exit) = timeout(grace, self.wait()).await {
            return exit;
        }
        let _ = self.child.start_kill();
        self.wait().await
    }
}

impl Drop for ChildGuard {
    /// `KillOnDrop` reaches the one child pid only; the group needs this.
    fn drop(&mut self) {
        if !self.exited {
            let _ = self.child.start_kill();
        }
    }
}

/// Feeds the ring with the child's stderr until EOF. A line is read in
/// chunks of at most `READ_BOUND`, so one without a newline cannot grow the
/// buffer. A longer line keeps only its first chunk: the ring keeps 4 KiB of
/// it anyway, and a later chunk pushed on its own could start with the tail
/// of a secret that no longer matches. `on_line` runs after each push.
pub async fn read_stderr(
    stderr: impl AsyncRead + Unpin,
    ring: Arc<Mutex<StderrRing>>,
    secrets: Vec<String>,
    on_line: impl Fn(),
) {
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();
    // Set while the line being read is longer than the chunk already pushed.
    let mut rest_of_line = false;
    loop {
        buf.clear();
        let mut chunk = (&mut reader).take(READ_BOUND as u64);
        match chunk.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if std::mem::replace(&mut rest_of_line, !buf.ends_with(b"\n")) {
            continue;
        }
        // Lossy: one invalid byte must not end the reader.
        let line = String::from_utf8_lossy(&buf);
        let line = line.strip_suffix('\n').unwrap_or(&line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        ring.lock().unwrap().push(now_ms(), line, &secrets);
        on_line();
    }
}

const RING_LINES: usize = 500;
const LINE_BYTES: usize = 4096;
const READ_BOUND: usize = 16 * LINE_BYTES;

/// One stderr line, already redacted when stored.
#[derive(Debug, Serialize, JsonSchema, Clone)]
pub struct LogLine {
    pub ts: u64,
    pub text: String,
}

pub struct StderrRing {
    lines: VecDeque<LogLine>,
    dropped: u64,
}

impl Default for StderrRing {
    fn default() -> Self {
        Self::new()
    }
}

impl StderrRing {
    pub fn new() -> Self {
        StderrRing {
            lines: VecDeque::with_capacity(RING_LINES),
            dropped: 0,
        }
    }

    /// Redacts first: a cut can leave the head of a secret that no longer matches.
    pub fn push(&mut self, ts: u64, line: &str, secrets: &[String]) {
        let mut text = scrub(line, secrets);
        text.truncate(text.floor_char_boundary(LINE_BYTES));
        if self.lines.len() == RING_LINES {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.push_back(LogLine { ts, text });
    }

    pub fn snapshot(&self) -> (Vec<LogLine>, u64) {
        (self.lines.iter().cloned().collect(), self.dropped)
    }

    pub fn last(&self) -> Option<String> {
        self.lines.back().map(|l| l.text.clone())
    }

    /// Every line ever pushed, the dropped ones included.
    pub fn pushed(&self) -> u64 {
        self.dropped + self.lines.len() as u64
    }
}

pub struct RestartPolicy {
    backoff: Backoff,
    failed: VecDeque<Instant>,
    budget_starts: u32,
    budget_window: Duration,
    cooldown: Duration,
}

impl RestartPolicy {
    pub fn new(t: &Timings) -> Self {
        RestartPolicy {
            backoff: Backoff::new(t.backoff_min, t.backoff_max),
            failed: VecDeque::new(),
            budget_starts: t.budget_starts,
            budget_window: t.budget_window,
            cooldown: t.cooldown,
        }
    }

    /// The wait before the next start: the backoff while the budget holds,
    /// the cooldown once `budget_starts` failed starts fall inside the window.
    pub fn on_failed_start(&mut self, now: Instant) -> Duration {
        while self
            .failed
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) > self.budget_window)
        {
            self.failed.pop_front();
        }
        self.failed.push_back(now);
        let wait = self.backoff.next();
        if self.failed.len() >= self.budget_starts as usize {
            self.cooldown
        } else {
            wait
        }
    }

    pub fn on_stable(&mut self) {
        self.reset();
    }

    pub fn reset(&mut self) {
        self.backoff.reset();
        self.failed.clear();
    }

    pub fn restarts(&self) -> u32 {
        (self.failed.len() as u32).min(self.budget())
    }

    pub fn budget(&self) -> u32 {
        self.budget_starts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::StdioEntry;
    use crate::refs::{Resolved, Text};
    use crate::server::Timings;
    use std::time::Duration;
    use tokio::time::Instant;

    fn entry(env: &[(&str, Text)]) -> StdioEntry {
        StdioEntry {
            command: "x".into(),
            args: vec![],
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            cwd: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_the_file_a_start_finds() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("mcp-program-{}", std::process::id()));
        let file = |folder: &str, mode: u32| {
            let at = root.join(folder);
            std::fs::create_dir_all(&at).unwrap();
            let program = at.join("garden");
            std::fs::write(&program, "").unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(mode)).unwrap();
            program.to_string_lossy().into_owned()
        };
        file("shadow", 0o644);
        std::fs::create_dir_all(root.join("folder/garden")).unwrap();
        let (one, two) = (file("one", 0o755), file("two", 0o755));
        let find = |command: &str, folders: &[&str]| {
            let folders = folders.iter().map(|folder| root.join(folder));
            let path = std::env::join_paths(folders).unwrap();
            super::find(command, path.to_str().unwrap(), &root)
        };
        // A file nobody may run, and a folder, are passed over.
        assert_eq!(find("garden", &["shadow", "folder", "one", "two"]), one);
        assert_eq!(find("garden", &["shadow", "two", "one"]), two);
        // Counted from the folder the program starts in.
        assert_eq!(super::find("garden", "one", &root), one);
        for command in ["garden", "./garden"] {
            assert_eq!(find(command, &["shadow"]), command);
        }
        assert_eq!(super::find("garden", "", &root), "garden");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_program_is_the_file_a_start_finds() {
        let root = std::env::temp_dir().join(format!("mcp-program-{}", std::process::id()));
        let file = |folder: &str, name: &str| {
            let at = root.join(folder);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join(name), "").unwrap();
            at.join(name).to_string_lossy().into_owned()
        };
        // Without an ending it isn't what a start runs.
        file("shadow", "garden");
        let (one, two) = (file("one", "garden.exe"), file("two", "garden.exe"));
        let script = file("two", "garden.cmd");
        let find = |command: &str, folders: &[&str]| {
            let folders = folders.iter().map(|folder| root.join(folder));
            let path = std::env::join_paths(folders).unwrap();
            super::find(command, path.to_str().unwrap(), &root)
        };
        assert_eq!(find("garden", &["shadow", "one", "two"]), one);
        assert_eq!(find("garden", &["shadow", "two", "one"]), two);
        assert_eq!(find("garden.exe", &["one", "two"]), one);
        assert_eq!(find("garden.cmd", &["one", "two"]), script);
        assert_eq!(find("garden", &["shadow"]), "garden");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The one on the child's own `PATH`, by its full path.
    #[cfg(windows)]
    #[tokio::test]
    async fn the_found_file_runs() {
        use tokio::io::AsyncReadExt;
        let mut entry = entry(&[]);
        entry.command = "cmd".into();
        entry.args = ["/c", "echo garden"]
            .map(|arg| Text::Literal(arg.into()))
            .to_vec();
        let folder = std::env::temp_dir();
        let found = program(&entry, &resolved(&[]), &folder);
        assert!(found.to_lowercase().ends_with("\\cmd.exe"), "{found}");
        let mut started = spawn(&entry, &found, &resolved(&[]), &folder).unwrap();
        let mut said = String::new();
        started.stdout.read_to_string(&mut said).await.unwrap();
        assert_eq!(said.trim(), "garden");
        started.child.wait().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_found_file_runs_under_the_commands_own_name() {
        use tokio::io::AsyncReadExt;
        let mut entry = entry(&[]);
        entry.command = "garden".into();
        entry.args = ["-c", "echo $0"]
            .map(|arg| Text::Literal(arg.into()))
            .to_vec();
        let folder = std::env::temp_dir();
        let mut started = spawn(&entry, "/bin/sh", &resolved(&[]), &folder).unwrap();
        let mut said = String::new();
        started.stdout.read_to_string(&mut said).await.unwrap();
        assert_eq!(said.trim(), "garden");
        started.child.wait().await;
    }

    fn resolved(pairs: &[(&str, &str)]) -> Resolved {
        Resolved {
            values: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn child_env_is_base_then_entry_and_inherits_nothing_else() {
        let parent = |k: &str| match k {
            "PATH" => Some("/usr/bin".to_string()),
            "HOME" => Some("/home/u".to_string()),
            "III_URL" => Some("ws://127.0.0.1:49134".to_string()),
            "AWS_SECRET_ACCESS_KEY" => Some("leak".to_string()),
            _ => None,
        };
        let e = entry(&[
            ("FOO", Text::Literal("bar".into())),
            ("GITHUB_TOKEN", Text::parse("secret://GH")),
            ("PATH", Text::Literal("/opt/bin".into())),
            ("III_FOO", Text::Literal("1".into())),
        ]);
        let got = child_env(&parent, &e, &resolved(&[("secret://GH", "tok")]));
        let want: Vec<(String, String)> = [
            ("FOO", "bar"),
            ("GITHUB_TOKEN", "tok"),
            ("HOME", "/home/u"),
            ("III_FOO", "1"),
            ("PATH", "/opt/bin"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn ring_keeps_the_last_500_lines_and_counts_the_dropped() {
        let mut r = StderrRing::new();
        assert_eq!(r.last(), None);
        for i in 0..503u64 {
            r.push(i, &format!("l{i}"), &[]);
        }
        let (lines, dropped) = r.snapshot();
        assert_eq!((lines.len(), dropped), (500, 3));
        assert_eq!((lines[0].ts, lines[0].text.as_str()), (3, "l3"));
        assert_eq!(r.last(), Some("l502".to_string()));
    }

    #[test]
    fn ring_redacts_before_it_cuts() {
        let mut r = StderrRing::new();
        let line = format!("{}s3cr3t-value", "a".repeat(4090));
        r.push(0, &line, &["s3cr3t-value".to_string()]);
        let last = r.last().unwrap();
        assert!(!last.contains("s3cr3t"));
        assert!(last.len() <= 4096);
        assert!(last.ends_with("[redac"));
    }

    #[tokio::test]
    async fn a_line_over_the_read_bound_is_one_entry_and_its_rest_is_dropped() {
        let secret = "s3cr3t-straddles-the-read-bound";
        let mut input = "a".repeat(READ_BOUND - 10);
        input.push_str(secret);
        input.push_str(&"b".repeat(100));
        input.push_str("\nnext line\n");
        let ring = Arc::new(Mutex::new(StderrRing::new()));
        read_stderr(
            input.as_bytes(),
            ring.clone(),
            vec![secret.to_string()],
            || {},
        )
        .await;
        let (lines, dropped) = ring.lock().unwrap().snapshot();
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            (texts.len(), dropped),
            (2, 0),
            "lengths {:?}",
            texts.iter().map(|t| t.len()).collect::<Vec<_>>()
        );
        assert_eq!(texts[0], "a".repeat(LINE_BYTES));
        assert_eq!(texts[1], "next line");
        for i in 0..=secret.len() - 6 {
            let (head, tail) = (&secret[..secret.len() - i], &secret[i..]);
            assert!(texts.iter().all(|t| !t.contains(head) && !t.contains(tail)));
        }
    }

    #[test]
    fn ring_cuts_on_a_char_boundary() {
        let mut r = StderrRing::new();
        r.push(0, &format!("xx{}", "€".repeat(2000)), &[]);
        let last = r.last().unwrap();
        assert_eq!(last.len(), 4094);
        assert_eq!(last.chars().count(), 1366);
    }

    #[test]
    fn ring_redaction_edge_cases() {
        let mut r = StderrRing::new();
        r.push(0, "abc", &[String::new()]);
        assert_eq!(r.last().as_deref(), Some("abc"));
        r.push(
            0,
            "x abcdef y abc",
            &["abc".to_string(), "abcdef".to_string()],
        );
        assert_eq!(r.last().as_deref(), Some("x [redacted] y [redacted]"));
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn budget_of_five_then_cooldown() {
        let mut p = RestartPolicy::new(&Timings::default());
        let t0 = Instant::now();
        let got: Vec<_> = (0..4).map(|n| p.on_failed_start(t0 + secs(n))).collect();
        assert_eq!(got, [secs(1), secs(2), secs(4), secs(8)]);
        assert_eq!((p.restarts(), p.budget()), (4, 5));
        assert_eq!(p.on_failed_start(t0 + secs(4)), secs(300));
        assert_eq!(p.on_failed_start(t0 + secs(304)), secs(300));
        assert_eq!(p.restarts(), 5);
    }

    #[test]
    fn failures_older_than_the_window_stop_counting() {
        let mut p = RestartPolicy::new(&Timings::default());
        let t0 = Instant::now();
        for n in 0..4 {
            p.on_failed_start(t0 + secs(n));
        }
        assert_eq!(p.on_failed_start(t0 + secs(604)), secs(16));
        assert_eq!(p.restarts(), 1);
    }

    #[test]
    fn backoff_doubles_to_sixty_seconds() {
        let t = Timings {
            budget_starts: 100,
            ..Timings::default()
        };
        let mut p = RestartPolicy::new(&t);
        let t0 = Instant::now();
        let got: Vec<_> = (0..8).map(|n| p.on_failed_start(t0 + secs(n))).collect();
        let want: Vec<_> = [1, 2, 4, 8, 16, 32, 60, 60].map(secs).into();
        assert_eq!(got, want);
    }

    #[test]
    fn stable_and_reset_restore_backoff_and_budget() {
        let calls: [fn(&mut RestartPolicy); 2] = [RestartPolicy::on_stable, RestartPolicy::reset];
        for call in calls {
            let mut p = RestartPolicy::new(&Timings::default());
            let t0 = Instant::now();
            for n in 0..5 {
                p.on_failed_start(t0 + secs(n));
            }
            call(&mut p);
            assert_eq!(p.restarts(), 0);
            assert_eq!(p.on_failed_start(t0 + secs(6)), secs(1));
        }
    }
}
