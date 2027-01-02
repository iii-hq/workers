//! The agent process: its environment, its spawn in its own session (a job
//! object on Windows), the ring that keeps the end of its stderr, and its stop.

use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(windows)]
use process_wrap::tokio::JobObject;
#[cfg(unix)]
use process_wrap::tokio::ProcessSession;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::builtin::names_package;
use crate::cache::AgentInfo;
use crate::codex::{bridge, server};
use crate::codex_folder::Folder;
use crate::route::Direct;
use crate::rpc::{Inbound, MAX_FRAME_BYTES, RpcClient};

/// The only names an agent inherits from the worker's environment. Agent
/// CLIs keep their sign-in under the XDG folders, and a keyring is reached
/// over D-Bus; anything one agent needs beyond this goes in its entry's `env`.
#[cfg(unix)]
pub const BASE_ENV: &[&str] = &[
    "HOME",
    "LOGNAME",
    "PATH",
    "SHELL",
    "TERM",
    "USER",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
];
/// Copied from `mcp-client/src/stdio.rs`.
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

/// What a browser sign-in needs to open a page on the worker's display.
/// Only a sign-in's process gets them, through `SpawnSpec::also`.
pub const DISPLAY_ENV: &[&str] = &[
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "BROWSER",
];

pub const STOP_GRACE: Duration = Duration::from_secs(3);

/// How long `wait` lets the stderr reader reach EOF after the agent exits,
/// so the tail holds the agent's last words. Bounded: a process outside the
/// group may still hold the pipe.
const STDERR_DRAIN: Duration = Duration::from_secs(1);

/// An entry `env` value at least this long is redacted from the stderr tail.
const SECRET_MIN_CHARS: usize = 8;
const REDACTED: &str = "[redacted]";

/// The agent's whole environment, sorted by name: the `BASE_ENV` and `also`
/// names the parent has, `III_URL` and `iii_env` (with `"{III_URL}"` filled in) when
/// `engine_url` is given, `III_SESSION_ID` and `III_HARNESS_ID` when
/// `session` (the iii session id, the harness id) is given, then the
/// entry's own `env` over them, so an entry can point its agent at another
/// address. Copied from `mcp-client/src/stdio.rs`.
pub fn child_env(
    parent: &dyn Fn(&str) -> Option<String>,
    entry_env: &BTreeMap<String, String>,
    engine_url: Option<&str>,
    iii_env: &[(&str, &str)],
    session: Option<(&str, &str)>,
    also: &[&str],
) -> Vec<(String, String)> {
    let mut env: BTreeMap<String, String> = BASE_ENV
        .iter()
        .chain(also)
        .filter_map(|k| parent(k).map(|v| (k.to_string(), v)))
        .collect();
    if let Some(url) = engine_url {
        env.insert("III_URL".into(), url.into());
        // A value may carry the address inside JSON: written as a JSON string.
        let quoted = serde_json::Value::String(url.into()).to_string();
        env.extend(
            iii_env
                .iter()
                .map(|(k, v)| (k.to_string(), v.replace("\"{III_URL}\"", &quoted))),
        );
    }
    if let Some((session_id, harness_id)) = session {
        env.insert("III_SESSION_ID".into(), session_id.into());
        env.insert("III_HARNESS_ID".into(), harness_id.into());
    }
    env.extend(entry_env.iter().map(|(k, v)| (k.clone(), v.clone())));
    env.into_iter().collect()
}

/// The PATH in an agent's environment, which its command is looked up on.
/// Windows names are case-insensitive: the child gets the last of `PATH`,
/// `Path`, ... in `env`'s order.
fn path_of(env: &[(String, String)]) -> &str {
    env.iter()
        .rev()
        .find(|(k, _)| same_name(k, "PATH"))
        .map_or("", |(_, v)| v.as_str())
}

/// Whether two names are of one variable: on Windows also in another case.
fn same_name(a: &str, b: &str) -> bool {
    a == b || (cfg!(windows) && a.eq_ignore_ascii_case(b))
}

/// The worker's environment as an agent inherits it: `PATH` is the agent
/// PATH (`None`: no `PATH`), every other name the worker's own.
fn parent_env(agent_path: Option<&str>) -> impl Fn(&str) -> Option<String> + '_ {
    move |k| match k {
        "PATH" => agent_path.map(str::to_string),
        _ => std::env::var(k).ok(),
    }
}

/// Whether `program` is an executable file on the PATH an agent with
/// `entry_env` and `agent_path` is started with in `cwd`; `Err` holds that
/// PATH. Relative and empty entries are resolved in `cwd`, as the agent's
/// shell resolves them.
pub fn find_on_agent_path(
    program: &str,
    entry_env: &BTreeMap<String, String>,
    agent_path: Option<&str>,
    cwd: &Path,
) -> Result<(), String> {
    let env = child_env(&parent_env(agent_path), entry_env, None, &[], None, &[]);
    let path = path_of(&env);
    // No PATH at all is no lookup, not a lookup in `cwd`.
    let found = !path.is_empty()
        && std::env::split_paths(path).any(|dir| is_executable(&cwd.join(dir).join(program)));
    if found { Ok(()) } else { Err(path.to_string()) }
}

#[cfg(unix)]
pub(crate) fn is_executable(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    file.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub(crate) fn is_executable(file: &Path) -> bool {
    file.is_file() || file.with_extension("exe").is_file()
}

/// How long a read waits to reap its program after the group kill at the deadline.
pub(crate) const REAP_WAIT: Duration = Duration::from_secs(1);

/// Runs `program` like an agent (its own session, `env` as its whole
/// environment, standard input and error null) and returns what it printed:
/// everything up to EOF, or up to a line `end_marker` when one comes first, so
/// a background child that keeps standard output open does not hold the read.
/// Then the program gets the rest of `timeout` to exit, and its group is
/// killed. At the deadline the output counts only when `end_marker` came.
/// The `Err` text is the reason, never the output.
pub(crate) async fn read_output(
    program: &Path,
    args: &[&str],
    env: &[(String, String)],
    cwd: &Path,
    max_bytes: usize,
    timeout: Duration,
    end_marker: &str,
) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut command = reading(program, args, env, cwd, Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start: {e}"))?;
    let Some(mut stdout) = child.stdout().take() else {
        unreachable!("stdout is piped");
    };
    let mut guard = ChildGuard {
        child,
        exited: false,
    };
    let end = format!("{end_marker}\n").into_bytes();
    let mut out = Vec::new();
    let mut ended = false;
    let read = async {
        let mut chunk = [0u8; 8192];
        loop {
            // A read error ends the output like EOF.
            let n = stdout.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                return Ok(());
            }
            out.extend_from_slice(&chunk[..n]);
            if out.len() > max_bytes {
                return Err(format!("printed more than {} KiB", max_bytes / 1024));
            }
            if out.windows(end.len()).any(|w| w == end.as_slice()) {
                ended = true;
                return Ok(());
            }
        }
    };
    let read = tokio::time::timeout_at(deadline, read).await;
    // Waited for, not killed at once: a shell killed while it exits can cut
    // its history file. `wait` kills what is left of the group after.
    let exited = match read {
        Ok(Ok(())) => tokio::time::timeout_at(deadline, guard.wait())
            .await
            .is_ok(),
        _ => false,
    };
    if !exited {
        let _ = guard.child.start_kill();
        // Reaped, so no zombie keeps the group alive.
        let _ = tokio::time::timeout(REAP_WAIT, guard.wait()).await;
    }
    drop(guard);
    match read {
        Ok(Err(too_much)) => Err(too_much),
        _ if exited || ended => Ok(String::from_utf8_lossy(&out).into_owned()),
        _ => Err(format!("timed out after {} s", timeout.as_secs_f64())),
    }
}

/// Like [`read_output`], for a program that ends by itself and whose answer
/// counts only as a whole. It prints into a file: in a pipe, the end of a long
/// answer is lost when the program exits before somebody has read it.
pub(crate) async fn read_whole(
    program: &Path,
    args: &[&str],
    env: &[(String, String)],
    cwd: &Path,
    max_bytes: usize,
    timeout: Duration,
) -> Result<String, String> {
    let no_file = |e: std::io::Error| format!("no file for its answer: {e}");
    let mut printed = tempfile::tempfile().map_err(no_file)?;
    let out = printed.try_clone().map_err(no_file)?;
    let mut command = reading(program, args, env, cwd, Stdio::from(out));
    let child = command
        .spawn()
        .map_err(|e| format!("could not start: {e}"))?;
    let mut guard = ChildGuard {
        child,
        exited: false,
    };
    let Ok(exit) = tokio::time::timeout(timeout, guard.wait()).await else {
        let _ = guard.child.start_kill();
        // Reaped, so no zombie keeps the group alive.
        let _ = tokio::time::timeout(REAP_WAIT, guard.wait()).await;
        return Err(format!("timed out after {} s", timeout.as_secs_f64()));
    };
    if exit.code != Some(0) {
        return Err(match exit.code {
            Some(code) => format!("ended with code {code}"),
            None => "was stopped".to_string(),
        });
    }
    // The program's writing moved the place we read from too.
    printed.seek(SeekFrom::Start(0)).map_err(no_file)?;
    let mut text = Vec::new();
    let most = max_bytes as u64 + 1;
    printed.take(most).read_to_end(&mut text).map_err(no_file)?;
    if text.len() > max_bytes {
        return Err(format!("printed more than {} KiB", max_bytes / 1024));
    }
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// `program` as both reads start it, with `out` as its standard output.
fn reading(
    program: &Path,
    args: &[&str],
    env: &[(String, String)],
    cwd: &Path,
    out: Stdio,
) -> CommandWrap {
    let mut command = CommandWrap::with_new(program, |c| {
        c.args(args)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(Stdio::null());
    });
    as_agent(&mut command);
    command
}

/// Killed when dropped, in its own session (unix) or job object (windows),
/// so a stop reaches the whole group.
fn as_agent(command: &mut CommandWrap) {
    command.wrap(KillOnDrop);
    #[cfg(unix)]
    command.wrap(ProcessSession);
    #[cfg(windows)]
    command.wrap(JobObject);
}

/// The whole environment of the process `spec` starts, and what it says there
/// about its folder.
pub(crate) fn env_of(spec: &SpawnSpec) -> (Vec<(String, String)>, Folder) {
    let mut env = child_env(
        &parent_env(spec.path),
        spec.env,
        spec.engine_url,
        spec.iii_env,
        spec.session,
        spec.also,
    );
    for (name, value) in told_at_start(spec) {
        if !env.iter().any(|(k, _)| same_name(k, name)) {
            env.push((name.to_string(), value.to_string()));
        }
    }
    let folder = Folder::tell(spec, &mut env);
    (env, folder)
}

/// What a known program has to be told in its environment, under the entry's
/// own `env`. `kilo acp` names its client only once Kilo has read that, so
/// Kilo offers its model the question tool. That tool asks no ACP client, and
/// the turn waits for an answer nobody can give.
fn told_at_start(spec: &SpawnSpec) -> &'static [(&'static str, &'static str)] {
    let kilo = kilo_command(spec.command)
        // `npx`, or Node itself, runs the package named in its arguments.
        || spec.args.iter().any(|arg| names_package(arg, "@kilocode/cli"));
    match kilo {
        true => &[("KILO_CLIENT", "acp")],
        false => &[],
    }
}

/// Use the same client for both lists and the chat. Kilo offers different
/// tools to other clients.
pub(crate) fn kilo_asks(env: &mut BTreeMap<String, String>) {
    env.retain(|name, _| !same_name(name, "KILO_CLIENT"));
    env.insert("KILO_CLIENT".into(), "acp".into());
}

pub(crate) fn kilo_command(command: &str) -> bool {
    let program = Path::new(command)
        .file_name()
        .and_then(|name| name.to_str());
    let program = program.unwrap_or_default();
    // On Windows a program from npm is a `.cmd`.
    let bare = [".exe", ".cmd"]
        .iter()
        .find_map(|end| program.strip_suffix(end));
    matches!(bare.unwrap_or(program), "kilo" | "kilocode")
}

pub struct SpawnSpec<'a> {
    pub command: &'a str,
    pub args: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    /// Set as `III_URL`, under the entry's own `env`.
    pub engine_url: Option<&'a str>,
    /// Set with `III_URL`, under the entry's own `env`.
    pub iii_env: &'a [(&'a str, &'a str)],
    /// The iii session id and harness id the process serves, set as
    /// `III_SESSION_ID` and `III_HARNESS_ID` under the entry's own `env`; a
    /// probe has none.
    pub session: Option<(&'a str, &'a str)>,
    /// The agent PATH, under the entry's own `env`; `None` is no `PATH`.
    pub path: Option<&'a str>,
    pub cwd: &'a Path,
    /// More names the process inherits from the worker's environment, under the entry's own `env`.
    pub also: &'a [&'a str],
}

#[derive(Debug, Clone, PartialEq)]
pub enum SpawnError {
    /// The command is not on the child's PATH.
    NotFound(String),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

pub struct AgentProcess {
    pub rpc: RpcClient,
    pub(crate) pi_rpc: bool,
    /// When set, only this resume error means the session is gone.
    pub(crate) missing_session: Option<i64>,
    folder: Folder,
    child: ChildGuard,
    stderr: Arc<Mutex<StderrRing>>,
    /// `None` once `wait` has drained it.
    stderr_task: Option<JoinHandle<()>>,
    pid: Option<u32>,
}

/// Runs the command directly, no shell, with `env_of` as its whole
/// environment. On unix it runs in its own session (setsid): with no
/// controlling terminal a lost login fails fast instead of waiting on a TTY
/// (`provider-antigravity/src/acp.rs`), and signals reach its whole group.
pub fn spawn(spec: &SpawnSpec) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
    start(spec, false, |stdout, stdin, _| {
        RpcClient::start(stdout, stdin, MAX_FRAME_BYTES)
    })
}

/// Each bridge owns its arguments. Without one, use the entry as written.
pub(crate) fn spawn_direct(
    spec: &SpawnSpec,
    direct: Option<Direct>,
    resume: Option<&str>,
    asks: bool,
) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
    match direct {
        Some(Direct::Codex(command)) => spawn_codex(spec, command),
        Some(Direct::Pi(program)) => {
            let args = crate::pi::args(spec, resume);
            let command = crate::pi::program(program, spec.env);
            let spec = SpawnSpec {
                command,
                args: &args,
                ..*spec
            };
            let (mut agent, inbound) = start(&spec, false, |stdout, stdin, _| {
                crate::pi::bridge::connect(stdout, stdin, &spec)
            })?;
            agent.pi_rpc = true;
            Ok((agent, inbound))
        }
        Some(Direct::OpenCode(_)) => crate::opencode::spawn(spec, asks),
        None => spawn(spec),
    }
}

fn spawn_codex(
    spec: &SpawnSpec,
    command: &str,
) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
    let args = server::ARGS.map(str::to_string);
    let spec = SpawnSpec {
        command,
        args: &args,
        // It is the adapter's; the app server gets it per thread.
        iii_env: &[],
        ..*spec
    };
    let options = bridge::Options {
        iii_url: spec.engine_url.map(str::to_string),
    };
    start(&spec, false, |stdout, stdin, _| {
        bridge::connect(stdout, stdin, options)
    })
}

/// A server may announce its address on either pipe. The bridge drains both
/// in that case, and none of its output goes into the stderr tail.
pub(crate) fn start(
    spec: &SpawnSpec,
    both: bool,
    connect: impl FnOnce(
        ChildStdout,
        ChildStdin,
        Option<(ChildStderr, u32)>,
    ) -> (RpcClient, UnboundedReceiver<Inbound>),
) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
    // Checked first: a missing directory is `NotFound` too, like a missing command.
    if !spec.cwd.is_dir() {
        let cwd = spec.cwd.display();
        return Err(SpawnError::Failed(format!(
            "working directory `{cwd}` does not exist"
        )));
    }
    let (env, folder) = env_of(spec);
    let mut command = CommandWrap::with_new(spec.command, |c| {
        c.args(spec.args)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .current_dir(spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    });
    as_agent(&mut command);
    let name = spec.command;
    let mut child = command.spawn().map_err(|e| match e.kind() {
        // With `env_clear`, the program is looked up on the child's PATH.
        ErrorKind::NotFound => {
            let path = path_of(&env);
            SpawnError::NotFound(format!("command `{name}` not found on PATH `{path}`"))
        }
        _ => SpawnError::Failed(format!("could not start `{name}`: {e}")),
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
    let mut secrets: Vec<String> = spec
        .env
        .values()
        .filter(|v| v.chars().count() >= SECRET_MIN_CHARS)
        .cloned()
        .collect();
    // Longest first, so a value that contains another is replaced whole.
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let ring = Arc::new(Mutex::new(StderrRing::default()));
    let (stderr_task, extra) = if both {
        (
            None,
            Some((stderr, pid.expect("a just started process has an id"))),
        )
    } else {
        (
            Some(tokio::spawn(read_stderr(stderr, ring.clone(), secrets))),
            None,
        )
    };
    let (rpc, inbound) = connect(stdout, stdin, extra);
    let process = AgentProcess {
        rpc,
        pi_rpc: false,
        missing_session: None,
        folder,
        child: ChildGuard {
            child,
            exited: false,
        },
        stderr: ring,
        stderr_task,
        pid,
    };
    Ok((process, inbound))
}

impl AgentProcess {
    /// [`Folder::check`], before a session opens in the process's folder.
    pub(crate) fn check_folder(&self, agent: Option<&AgentInfo>) -> Result<Option<String>, String> {
        self.folder.check(agent)
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// The last `lines` lines of stderr, `\n`-joined, entry `env` values redacted.
    pub fn stderr_tail(&self, lines: usize) -> String {
        self.stderr.lock().unwrap().tail(lines)
    }

    /// Waits for the agent to exit, then kills what is left of its group.
    pub async fn wait(&mut self) -> ExitInfo {
        let exit = self.child.wait().await;
        if let Some(task) = self.stderr_task.as_mut() {
            let _ = timeout(STDERR_DRAIN, task).await;
            // Cleared at once: a finished handle must not be polled again.
            self.stderr_task = None;
        }
        exit
    }

    /// Closes stdin, then SIGTERM to the group, `grace` to exit, then SIGKILL
    /// to the group: the order of `provider-antigravity/src/acp.rs`.
    pub async fn stop(self, grace: Duration) -> ExitInfo {
        // pi exits immediately at EOF, even in the middle of cleanup.
        if !self.pi_rpc || !cfg!(unix) {
            self.rpc.close_input();
        }
        self.child.stop(grace).await
    }
}

/// Owns a started child; dropping it kills the child's whole group. Copied
/// from `mcp-client/src/stdio.rs`.
struct ChildGuard {
    child: Box<dyn ChildWrapper>,
    exited: bool,
}

impl ChildGuard {
    /// Waits for the child to exit, then kills what is left of its group.
    async fn wait(&mut self) -> ExitInfo {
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
    /// Windows, `grace` to exit, then the job is terminated.
    async fn stop(mut self, grace: Duration) -> ExitInfo {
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

const RING_LINES: usize = 500;
const LINE_BYTES: usize = 4096;
const READ_BOUND: usize = 16 * LINE_BYTES;

/// Copied from `mcp-client/src/stdio.rs`, without timestamps or counts.
#[derive(Default)]
struct StderrRing {
    lines: VecDeque<String>,
}

impl StderrRing {
    /// Redacts first: a cut can leave the head of a secret that no longer matches.
    fn push(&mut self, line: &str, secrets: &[String]) {
        let mut text = secrets.iter().fold(line.to_string(), |text, secret| {
            text.replace(secret, REDACTED)
        });
        text.truncate(text.floor_char_boundary(LINE_BYTES));
        if self.lines.len() == RING_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(text);
    }

    fn tail(&self, lines: usize) -> String {
        let skip = self.lines.len().saturating_sub(lines);
        let tail: Vec<&str> = self.lines.iter().skip(skip).map(String::as_str).collect();
        tail.join("\n")
    }
}

/// Feeds the ring until EOF; copied from `mcp-client/src/stdio.rs`. A line is
/// read in chunks of at most `READ_BOUND`, and a longer one keeps only its
/// first chunk: a later chunk pushed on its own could start with the tail of
/// a secret that no longer matches.
async fn read_stderr(
    stderr: impl AsyncRead + Unpin,
    ring: Arc<Mutex<StderrRing>>,
    secrets: Vec<String>,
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
        ring.lock().unwrap().push(line, &secrets);
    }
}

/// Asks whether the group `pgid` still has a member, for up to 5 s: a child
/// the group's leader left behind is reaped by init, not by the test.
#[cfg(all(test, unix))]
pub(crate) async fn group_is_gone(pgid: libc::pid_t) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        // SAFETY: signal 0 sends nothing; it only asks whether the group has a member.
        if unsafe { libc::kill(-pgid, 0) } == -1 {
            return true;
        }
        if std::time::Instant::now() > deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn child_env_is_the_base_names_then_the_entry_and_nothing_else() {
        let parent = map(&[
            ("HOME", "/home/me"),
            ("PATH", "/usr/bin"),
            ("XDG_CONFIG_HOME", "/home/me/.config"),
            ("III_URL", "ws://localhost:49134"),
            ("SECRET", "s3cr3t-value"),
        ]);
        let entry = map(&[("PATH", "/opt/agent/bin"), ("AGENT_KEY", "k")]);
        let env = child_env(&|k| parent.get(k).cloned(), &entry, None, &[], None, &[]);
        let expected = map(&[
            ("AGENT_KEY", "k"),
            ("HOME", "/home/me"),
            ("PATH", "/opt/agent/bin"),
            ("XDG_CONFIG_HOME", "/home/me/.config"),
        ]);
        assert_eq!(env, expected.into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn the_engine_url_is_in_the_agents_environment_under_the_entrys_own() {
        let parent = map(&[("PATH", "/usr/bin"), ("III_URL", "ws://parent:1")]);
        let parent = |k: &str| parent.get(k).cloned();
        let engine = Some("ws://engine:49134");
        let entry = map(&[("ZED", "z")]);
        let iii = [("CODEX_CONFIG", "{}")];
        assert_eq!(
            child_env(&parent, &entry, engine, &iii, None, &[]),
            vec![
                ("CODEX_CONFIG".to_string(), "{}".to_string()),
                ("III_URL".to_string(), "ws://engine:49134".to_string()),
                ("PATH".to_string(), "/usr/bin".to_string()),
                ("ZED".to_string(), "z".to_string()),
            ]
        );
        let own = map(&[("III_URL", "ws://rbac-proxy:1"), ("CODEX_CONFIG", "mine")]);
        let env = child_env(&parent, &own, engine, &iii, None, &[]);
        assert!(env.contains(&("III_URL".into(), "ws://rbac-proxy:1".into())));
        assert!(env.contains(&("CODEX_CONFIG".into(), "mine".into())));
        assert_eq!(env.len(), 3);
        let env = child_env(&parent, &entry, None, &iii, None, &[]);
        let named = |k: &String| k == "III_URL" || k == "CODEX_CONFIG";
        assert!(!env.iter().any(|(k, _)| named(k)), "{env:?}");
    }

    #[test]
    fn the_session_and_harness_ids_are_in_the_agents_environment_under_the_entrys_own() {
        let parent = map(&[("PATH", "/usr/bin"), ("III_SESSION_ID", "parent")]);
        let parent = |k: &str| parent.get(k).cloned();
        let session = Some(("s1", "acp-codex"));
        assert_eq!(
            child_env(&parent, &BTreeMap::new(), None, &[], session, &[]),
            vec![
                ("III_HARNESS_ID".to_string(), "acp-codex".to_string()),
                ("III_SESSION_ID".to_string(), "s1".to_string()),
                ("PATH".to_string(), "/usr/bin".to_string()),
            ]
        );
        let own = map(&[("III_SESSION_ID", "mine")]);
        let env = child_env(&parent, &own, None, &[], session, &[]);
        assert!(env.contains(&("III_SESSION_ID".into(), "mine".into())));
        assert_eq!(env.len(), 3);
    }

    // Prevents: a Kilo turn that waits for the answer to a question nobody saw.
    #[test]
    fn kilo_is_told_its_client_unless_the_entry_says_another() {
        let client = |line: &str, own: &[(&str, &str)]| {
            let mut words = line.split(' ').map(str::to_string);
            let command = words.next().unwrap();
            let env = env_of(&SpawnSpec {
                command: &command,
                args: &words.collect::<Vec<_>>(),
                env: &map(own),
                engine_url: None,
                iii_env: &[],
                session: None,
                path: None,
                cwd: Path::new("/"),
                also: &[],
            })
            .0;
            let named = env.into_iter().filter(|(k, _)| k == "KILO_CLIENT");
            named.map(|(_, v)| v).collect::<Vec<_>>()
        };
        for line in [
            "kilo acp",
            "/opt/kilo/kilo acp",
            "kilo.exe acp",
            "kilocode.cmd acp",
            "npx -y @kilocode/cli@7.8.32 acp",
            "node /opt/node_modules/@kilocode/cli/bin/kilo acp",
        ] {
            assert_eq!(client(line, &[]), ["acp"], "{line}");
        }
        assert_eq!(client("kilo", &[("KILO_CLIENT", "cli")]), ["cli"]);
        if cfg!(windows) {
            assert_eq!(client("kilo", &[("Kilo_Client", "cli")]).len(), 0);
        }
        for line in ["opencode acp", "kilo-other", "/kilo/agent", "npx cli acp"] {
            assert!(client(line, &[]).is_empty(), "{line}");
        }
    }

    /// `name` as an executable file in `dir`.
    #[cfg(unix)]
    fn executable(dir: &Path, name: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let file = dir.join(name);
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn relative_and_empty_path_entries_are_resolved_in_the_agents_folder() {
        let agent_cwd = tempfile::tempdir().unwrap();
        executable(&agent_cwd.path().join("bin"), "iii-probe");
        let path = std::env::var("PATH").ok();
        let entry = map(&[("PATH", "/nonexistent:bin")]);
        assert_eq!(
            find_on_agent_path("iii-probe", &entry, path.as_deref(), agent_cwd.path()),
            Ok(())
        );
        executable(agent_cwd.path(), "iii-here");
        let entry = map(&[("PATH", "/nonexistent:")]);
        assert_eq!(
            find_on_agent_path("iii-here", &entry, path.as_deref(), agent_cwd.path()),
            Ok(())
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_agent_path_is_the_childs_path_under_the_entrys_own() {
        let dir = tempfile::tempdir().unwrap();
        executable(dir.path(), "iii-probe");
        let agent_path = dir.path().to_str();
        let cwd = std::env::temp_dir();
        assert_eq!(
            find_on_agent_path("iii-probe", &BTreeMap::new(), agent_path, &cwd),
            Ok(())
        );
        let other = tempfile::tempdir().unwrap();
        let own = other.path().to_str().unwrap();
        let entry = map(&[("PATH", own)]);
        assert_eq!(
            find_on_agent_path("iii-probe", &entry, agent_path, &cwd),
            Err(own.to_string())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_path_entry_is_not_resolved_in_the_workers_folder() {
        // Under the worker's own working directory, removed on drop.
        let worker_side = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        executable(worker_side.path(), "iii-probe");
        let relative = worker_side.path().file_name().unwrap().to_str().unwrap();
        let entry = map(&[("PATH", relative)]);
        let agent_cwd = tempfile::tempdir().unwrap();
        let path = std::env::var("PATH").ok();
        assert_eq!(
            find_on_agent_path("iii-probe", &entry, path.as_deref(), agent_cwd.path()),
            Err(relative.to_string())
        );
    }

    #[test]
    fn the_ring_redacts_before_it_cuts_and_keeps_the_last_lines() {
        let mut ring = StderrRing::default();
        let secrets = vec!["abcdefgh123".to_string()];
        let long = format!("{}abcdefgh123", "x".repeat(LINE_BYTES - 4));
        ring.push(&long, &secrets);
        assert_eq!(ring.tail(1), "x".repeat(LINE_BYTES - 4) + "[red");
        for n in 0..RING_LINES {
            ring.push(&n.to_string(), &secrets);
        }
        assert_eq!(ring.lines.len(), RING_LINES);
        assert_eq!(
            ring.tail(2),
            format!("{}\n{}", RING_LINES - 2, RING_LINES - 1)
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_process_gets_the_extra_names_the_worker_has() {
        const HAS: &str = "ACP_CLIENT_TEST_ALSO_HAS";
        const LACKS: &str = "ACP_CLIENT_TEST_ALSO_LACKS";
        const OWN: &str = "ACP_CLIENT_TEST_ALSO_OWN";
        // SAFETY: names no other test reads, and std's env lock orders this
        // against the other tests' `std::env::var`.
        unsafe {
            std::env::set_var(HAS, "worker");
            std::env::set_var(OWN, "worker");
        }
        let args = [
            "-c".to_string(),
            format!("echo \"${{{HAS}-none}} ${{{LACKS}-none}} ${{{OWN}-none}}\" >&2"),
        ];
        let env = map(&[(OWN, "entry")]);
        let cwd = std::env::temp_dir();
        let path = std::env::var("PATH").ok();
        let printed = async |also: &[&str]| {
            let spec = SpawnSpec {
                command: "sh",
                args: &args,
                env: &env,
                engine_url: None,
                iii_env: &[],
                session: None,
                path: path.as_deref(),
                cwd: &cwd,
                also,
            };
            let (mut process, _inbound) = spawn(&spec).unwrap();
            timeout(Duration::from_secs(5), process.wait())
                .await
                .unwrap();
            process.stderr_tail(1)
        };
        assert_eq!(printed(&[HAS, LACKS, OWN]).await, "worker none entry");
        assert_eq!(printed(&[]).await, "none none entry");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_long_answer_is_read_whole_and_only_from_a_program_that_went_well() {
        let env = [("PATH".to_string(), std::env::var("PATH").unwrap())];
        let cwd = std::env::temp_dir();
        let read = async |script: &str, most: usize, wait: Duration| {
            read_whole(Path::new("sh"), &["-c", script], &env, &cwd, most, wait).await
        };
        let (most, wait) = (1024 * 1024, Duration::from_secs(20));
        let long = read(
            "head -c 300000 /dev/zero | tr '\\0' x; printf end",
            most,
            wait,
        )
        .await;
        let long = long.unwrap();
        assert_eq!(long.len(), 300_003);
        assert!(long.ends_with("xend"));
        let failed = read("printf '[1]'; exit 3", most, wait).await;
        assert_eq!(failed.unwrap_err(), "ended with code 3");
        let much = read("head -c 5000 /dev/zero", 2048, wait).await;
        assert_eq!(much.unwrap_err(), "printed more than 2 KiB");
        let late = read("printf '[1]'; sleep 30", most, Duration::from_millis(300)).await;
        assert_eq!(late.unwrap_err(), "timed out after 0.3 s");
    }

    /// A shell that ignores SIGTERM, as does the `sleep` it leaves in its group.
    #[cfg(unix)]
    #[tokio::test]
    async fn stop_sends_sigkill_to_the_group_after_the_grace() {
        let args = [
            "-c".to_string(),
            "trap '' TERM; echo ready >&2; sleep 30".to_string(),
        ];
        let env = BTreeMap::new();
        let cwd = std::env::temp_dir();
        let path = std::env::var("PATH").ok();
        let spec = SpawnSpec {
            command: "sh",
            args: &args,
            env: &env,
            engine_url: None,
            iii_env: &[],
            session: None,
            path: path.as_deref(),
            cwd: &cwd,
            also: &[],
        };
        let (process, _inbound) = spawn(&spec).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while process.stderr_tail(1) != "ready" {
            assert!(
                std::time::Instant::now() < deadline,
                "the shell never started"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let pid = process.pid().unwrap() as libc::pid_t;
        let grace = Duration::from_millis(200);
        let started = std::time::Instant::now();
        let exit = timeout(Duration::from_secs(5), process.stop(grace))
            .await
            .unwrap();
        assert!(started.elapsed() >= grace);
        assert_eq!(exit.signal, Some(libc::SIGKILL));
        assert!(group_is_gone(pid).await, "the group outlived stop");
    }
}
