//! Host-process exec backend. Wraps `tokio::process::Command` with the
//! existing env-scrubbing, bounded-output, and timeout-watchdog logic
//! that lived in the flat `src/exec.rs` before the trait split.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::calls::CallFwd;
use crate::config::ShellConfig;
use crate::exec::policy::ExecOverrides;
use crate::exec::scrub::{Active, ScrubStream};
use crate::exec::secret_env::SecretEnv;
use crate::exec::{ExecCallResult, ExecOutcome, backend::ExecBackend, error::ExecError};

pub fn parse_argv(command: &str, args: Option<&Vec<String>>) -> Result<Vec<String>, String> {
    if let Some(args) = args {
        let mut v = vec![command.to_string()];
        v.extend(args.iter().cloned());
        Ok(v)
    } else {
        shell_words::split(command).map_err(|e| format!("parse command: {}", e))
    }
}

/// The engine's telemetry opt-outs: `III_TELEMETRY_*` and every CI marker it
/// checks (`CI_ENV_VARS` in the engine's `workers/telemetry/environment.rs`).
/// Forwarded even with `env.inherit: false`, so an `iii` a command starts does
/// not report for a user or a CI run that opted out.
const TELEMETRY_ENV_KEYS: &[&str] = &[
    "III_TELEMETRY_ENABLED",
    "III_TELEMETRY_DEV",
    "CI",
    "GITHUB_ACTIONS",
    "GITLAB_CI",
    "CIRCLECI",
    "JENKINS_URL",
    "TRAVIS",
    "BUILDKITE",
    "TF_BUILD",
    "CODEBUILD_BUILD_ID",
    "BITBUCKET_BUILD_NUMBER",
    "DRONE",
    "TEAMCITY_VERSION",
];

/// How long a stream may stay silent after the command's direct child has
/// exited before the call stops reading it. A process the command left in the
/// background can inherit the pipe and hold it open forever; without this the
/// call would wait for it instead of returning when the command exits. One
/// that keeps writing is cut at the call's timeout instead.
const OUTPUT_IDLE_MS: u64 = 1_000;

/// Whether [`build_command`] starts the program with a value for `name`.
pub fn has_variable(
    argv: &[String],
    cfg: &ShellConfig,
    overrides: &ExecOverrides,
    name: &str,
) -> bool {
    let Ok(cmd) = build_command(argv, cfg, overrides) else {
        return false;
    };
    let value = match cmd.as_std().get_envs().find(|(key, _)| *key == name) {
        Some((_, value)) => value.map(ToOwned::to_owned),
        None if cfg.env.inherit => std::env::var_os(name),
        None => None,
    };
    value.is_some_and(|value| !value.is_empty())
}

/// Build the host `Command`. `overrides` carries the already-validated per-call
/// `cwd`/`env` (see `crate::exec::policy`): when both are `None` (the common
/// case) this is byte-for-byte the prior behaviour. Per-call values are applied
/// AFTER the config-derived defaults so an override wins for that one key /
/// directory; the argv itself is unchanged (the denylist already ran
/// in the handler).
pub fn build_command(
    argv: &[String],
    cfg: &ShellConfig,
    overrides: &ExecOverrides,
) -> Result<Command, String> {
    let program = argv.first().ok_or_else(|| "empty command".to_string())?;
    let mut cmd = Command::new(program);
    if argv.len() > 1 {
        cmd.args(&argv[1..]);
    }
    if !cfg.env.inherit {
        cmd.env_clear();
        let allow = cfg.env.allow.iter().map(String::as_str);
        for k in allow.chain(TELEMETRY_ENV_KEYS.iter().copied()) {
            if let Ok(v) = std::env::var(k) {
                cmd.env(k, v);
            }
        }
    }
    // Identity keys never reach a child (see IDENTITY_ENV_KEYS); the per-call
    // overrides below may still set them on purpose.
    for k in crate::exec::policy::IDENTITY_ENV_KEYS {
        cmd.env_remove(k);
    }
    // Nor COMPOSE_ENV_KEYS, unless env.allow names the key (case ignored, as Windows env lookups do).
    for k in crate::exec::policy::COMPOSE_ENV_KEYS {
        if !cfg.env.allow.iter().any(|a| a.eq_ignore_ascii_case(k)) {
            cmd.env_remove(k);
        }
    }
    // Per-call env overrides are applied LAST so a permitted key's per-call
    // value wins over the config-forwarded value. Keys were already gated
    // against DANGEROUS_ENV_KEYS in the handler (deny-only — env.allow plays
    // no role here), so this loop trusts the validated map. Note: when
    // env.inherit is true the child already inherits the worker's full env;
    // the override still sets these keys explicitly on top.
    if let Some(env) = &overrides.env {
        for (k, v) in env {
            cmd.env(k, v);
        }
    }
    // Per-call cwd (already jail-confined to a canonical, existing dir) wins
    // over cfg.working_dir; absent, fall back to the config default (prior
    // behaviour).
    if let Some(dir) = &overrides.cwd {
        cmd.current_dir(dir);
    } else if let Some(dir) = &cfg.working_dir {
        cmd.current_dir(dir);
    }
    // stdin is piped when the caller supplied bytes (the spawn site writes them
    // then closes the pipe so the child sees EOF); otherwise /dev/null, the
    // prior default, so a command that reads stdin doesn't block forever.
    cmd.stdin(if overrides.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Tokio's Command does NOT kill children on drop by default. Both the
        // foreground exec path and the background spawn build via this helper;
        // on shutdown the runtime drops the detached tasks owning each Child,
        // so without this they would become orphaned processes outliving the
        // worker. This is the backstop; main() also runs an explicit kill sweep.
        .kill_on_drop(true);
    // Start the child in its own session (it leads a new process group, so
    // pgid == pid). Termination then signals the WHOLE group via `-pid`, killing
    // any grandchildren the command spawned — not just the direct child, which
    // `start_kill`/`kill_on_drop` alone would leave orphaned. The group kill is
    // always issued while the caller still owns the un-reaped Child, so the pgid
    // cannot have been reused.
    //
    // The session also leaves the worker's controlling terminal behind. In the
    // worker's session, a command that touches /dev/tty (ssh, sudo, a git
    // credential prompt) is a background job: SIGTTIN stops the whole group and
    // wait() never returns. Without a terminal, it cannot stop on one.
    #[cfg(unix)]
    // SAFETY: the hook runs in the forked child before exec and only calls
    // setsid, which is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    // A scoped exec under `fs.exec_confinement: landlock` may write only under
    // its roots. Fails closed: no confinement, no command.
    if let Some(roots) = &overrides.write_roots {
        crate::exec::confine::apply(&mut cmd, roots)?;
    }
    Ok(cmd)
}

/// SIGKILL an entire process group by its leader pid. The caller MUST still own
/// the un-reaped `Child` for `pid` when calling this, so the pid (and therefore
/// the pgid, since each child leads the session it is spawned in) cannot have been
/// reused by the OS — this is what makes signalling by number safe. The negated
/// pid targets the whole group, terminating grandchildren too. No-op on non-unix;
/// a vanished process (ESRCH) is ignored.
#[cfg(unix)]
pub(crate) fn kill_process_group(pid: Option<u32>) {
    if let Some(pid) = pid {
        // SAFETY: see the doc above — `pid` is an un-reaped child we own, and the
        // negative value signals its process group.
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
    }
}

#[cfg(not(unix))]
pub(crate) fn kill_process_group(_pid: Option<u32>) {}

/// The signal holding `pid` stopped, if it is stopped. `wait()` does not report
/// a stop, so a stopped child otherwise looks like a running one. As with
/// [`kill_process_group`], the caller MUST still own the un-reaped `Child`.
/// WNOWAIT leaves the status in place for the next look.
#[cfg(unix)]
pub(crate) fn stop_signal(pid: u32) -> Option<i32> {
    // SAFETY: waitid only writes the zeroed struct it is given, and the siginfo
    // accessors read the fields it filled in.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WSTOPPED | libc::WNOHANG | libc::WNOWAIT,
        ) == 0;
        (found && info.si_pid() != 0).then(|| info.si_status())
    }
}

#[cfg(not(unix))]
pub(crate) fn stop_signal(_pid: u32) -> Option<i32> {
    None
}

/// Feed `stdin` (if any) to the child's stdin pipe, then close it so the child
/// sees EOF. Runs in a detached task so a child that interleaves reading stdin
/// with writing stdout cannot deadlock against our stdout/stderr drains
/// (each side would otherwise block on a full pipe). Best-effort: a child that
/// exited before consuming its input just makes the write fail, which we ignore.
pub(crate) fn pump_stdin(child: &mut tokio::process::Child, stdin: &Option<String>) {
    if let Some(data) = stdin
        && let Some(mut sin) = child.stdin.take()
    {
        let bytes = data.clone().into_bytes();
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let _ = sin.write_all(&bytes).await;
            let _ = sin.shutdown().await;
        });
    }
}

pub async fn run_to_completion(
    argv: &[String],
    cfg: &ShellConfig,
    timeout_ms: u64,
    overrides: &ExecOverrides,
) -> Result<ExecOutcome, String> {
    let idle = Duration::from_millis(OUTPUT_IDLE_MS);
    run_with_idle(argv, cfg, timeout_ms, overrides, idle).await
}

/// [`run_to_completion`] with the idle time as an argument, so a test picks
/// its own.
async fn run_with_idle(
    argv: &[String],
    cfg: &ShellConfig,
    timeout_ms: u64,
    overrides: &ExecOverrides,
    idle: Duration,
) -> Result<ExecOutcome, String> {
    let cmd = build_command(argv, cfg, overrides)?;
    run_command(cmd, argv, cfg, timeout_ms, overrides, idle, None).await
}

/// [`run_to_completion`] with the values of `secret_env` in the program's
/// environment and out of its output. They are read last, once the command is
/// ready to start, so a call refused before that reads nothing.
pub async fn run_with_secret_env(
    argv: &[String],
    cfg: &ShellConfig,
    timeout_ms: u64,
    overrides: &ExecOverrides,
    secret_env: &SecretEnv,
    secrets: &dyn CallFwd,
) -> ExecCallResult<ExecOutcome> {
    let mut cmd = build_command(argv, cfg, overrides).map_err(host_exec_error)?;
    let values = secret_env.resolve(secrets, &|| false).await?;
    let active = Some(values.give_to(&mut cmd));
    let idle = Duration::from_millis(OUTPUT_IDLE_MS);
    run_command(cmd, argv, cfg, timeout_ms, overrides, idle, active)
        .await
        .map_err(host_exec_error)
}

/// How often a group is looked at that outlives its command, and how long the
/// values in its environment stay out of the output after it: another command
/// may have read them, and its output may still be on the way.
const GROUP_POLL: Duration = Duration::from_secs(1);

/// Drop `active` once the process group that `pid` led is gone.
pub(crate) fn release_after_group(active: Option<Active>, pid: Option<u32>) {
    let Some(active) = active else {
        return;
    };
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(GROUP_POLL).await;
            if !group_lives(pid) {
                break;
            }
        }
        drop(active);
    });
}

#[cfg(unix)]
fn group_lives(pid: Option<u32>) -> bool {
    pid.is_some_and(|pid| {
        // SAFETY: signal 0 sends nothing, it only asks whether the group exists.
        let answer = unsafe { libc::kill(-(pid as libc::pid_t), 0) };
        // A group of another user's processes exists as well.
        answer == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    })
}

#[cfg(not(unix))]
fn group_lives(_pid: Option<u32>) -> bool {
    false
}

/// Start the command [`build_command`] made of `argv` and collect its output.
async fn run_command(
    mut cmd: Command,
    argv: &[String],
    cfg: &ShellConfig,
    timeout_ms: u64,
    overrides: &ExecOverrides,
    idle: Duration,
    active: Option<Active>,
) -> Result<ExecOutcome, String> {
    let started = std::time::Instant::now();
    let mut child = cmd.spawn().map_err(|e| {
        // Name the program: a bare "spawn: No such file or directory" hides
        // WHAT was missing (verify-wake-fix-3: a reviewer probing `python`).
        let program = argv.first().map(String::as_str).unwrap_or("<empty argv>");
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("spawn {program:?}: {e} — program not found; is it installed and on PATH?")
        } else {
            format!("spawn {program:?}: {e}")
        }
    })?;
    let pid = child.id();
    pump_stdin(&mut child, &overrides.stdin);

    let stdout_reader = child.stdout.take().ok_or("no stdout pipe")?;
    let stderr_reader = child.stderr.take().ok_or("no stderr pipe")?;

    let own = active.as_ref().map(Active::own);
    let kept = || Kept::new(cfg.max_output_bytes, ScrubStream::new(own.clone()));
    let timeout = Duration::from_millis(timeout_ms);

    // Dropping `exited_tx` tells the readers the direct child is gone.
    let (exited_tx, exited) = tokio::sync::watch::channel(());
    let deadline = tokio::time::Instant::from_std(started) + timeout;
    let stdout_task = tokio::spawn(read_bounded(
        stdout_reader,
        kept(),
        exited.clone(),
        deadline,
        idle,
    ));
    let stderr_task = tokio::spawn(read_bounded(stderr_reader, kept(), exited, deadline, idle));

    let wait_res = tokio::time::timeout(timeout, child.wait()).await;

    let (exit_code, timed_out) = match wait_res {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => return Err(format!("wait: {}", e)),
        Err(_) => {
            // Hard timeout: kill the whole process group (grandchildren too) while
            // we still own the un-reaped child, then reap. start_kill is the
            // non-unix fallback (kill_process_group is a no-op there).
            kill_process_group(child.id());
            let _ = child.start_kill();
            let _ = child.wait().await;
            (None, true)
        }
    };
    drop(exited_tx);

    let (stdout_bytes, stdout_truncated, stdout_open) =
        stdout_task.await.map_err(|e| format!("stdout: {}", e))?;
    let (stderr_bytes, stderr_truncated, stderr_open) =
        stderr_task.await.map_err(|e| format!("stderr: {}", e))?;
    release_after_group(active, pid);

    Ok(ExecOutcome {
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        exit_code,
        duration_ms: started.elapsed().as_millis() as u64,
        timed_out,
        stdout_truncated,
        stderr_truncated,
        output_open: stdout_open || stderr_open,
    })
}

/// The first `limit` bytes of one stream, without the values of `secret_env`.
struct Kept {
    bytes: Vec<u8>,
    limit: usize,
    truncated: bool,
    scrub: ScrubStream,
}

impl Kept {
    fn new(limit: usize, scrub: ScrubStream) -> Self {
        Self {
            bytes: Vec::with_capacity(limit.min(8192)),
            limit,
            truncated: false,
            scrub,
        }
    }

    /// Scrubs before it cuts: a cut could leave the beginning of a value that
    /// no longer matches. Everything past `limit` is dropped.
    fn push(&mut self, bytes: &[u8]) {
        if !self.truncated {
            let clean = self.scrub.push(bytes);
            self.keep(&clean);
        }
    }

    fn keep(&mut self, bytes: &[u8]) {
        let take = bytes.len().min(self.limit.saturating_sub(self.bytes.len()));
        self.bytes.extend_from_slice(&bytes[..take]);
        self.truncated |= take < bytes.len();
    }

    /// The kept bytes and whether output was cut.
    fn finish(mut self) -> (Vec<u8>, bool) {
        if !self.truncated {
            let rest = self.scrub.finish();
            self.keep(&rest);
        }
        (self.bytes, self.truncated)
    }
}

/// Read one stream to its end and keep its first bytes in `kept`. Returns them,
/// whether output was cut, and whether the pipe was still open when reading
/// stopped: once `exited` closes, a read that waits `idle` for
/// nothing ends it, and so does `deadline` (or the idle time after the exit,
/// whichever is later).
async fn read_bounded<R: AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
    mut kept: Kept,
    mut exited: tokio::sync::watch::Receiver<()>,
    deadline: tokio::time::Instant,
    idle: Duration,
) -> (Vec<u8>, bool, bool) {
    let mut chunk = [0u8; 8192];
    let mut cut_off = None;
    loop {
        // `read` is cancel-safe: a read that loses the race has taken no bytes.
        let read = if let Some(cut_off) = cut_off {
            let now = tokio::time::Instant::now();
            // Checked here too: a read that always has data ready returns
            // before its timer is looked at.
            let read = if now >= cut_off {
                None
            } else {
                let until = (now + idle).min(cut_off);
                tokio::time::timeout_at(until, reader.read(&mut chunk))
                    .await
                    .ok()
            };
            let Some(read) = read else {
                // Keep the pipe drained: a closed one would fail the
                // background process's next write (EPIPE/SIGPIPE).
                tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut reader, &mut tokio::io::sink()).await;
                });
                let (bytes, truncated) = kept.finish();
                return (bytes, truncated, true);
            };
            read
        } else {
            tokio::select! {
                read = reader.read(&mut chunk) => read,
                _ = exited.changed() => {
                    cut_off = Some(deadline.max(tokio::time::Instant::now() + idle));
                    continue;
                }
            }
        };
        match read {
            Ok(0) => break,
            // Past the limit, continue draining; do NOT break. Dropping the
            // reader here closes the pipe, and the child's next write() raises
            // SIGPIPE — making ExitStatus::code() report None on what should
            // have been a normal-exit-with-truncated-output run.
            Ok(n) => kept.push(&chunk[..n]),
            Err(_) => break,
        }
    }
    let (bytes, truncated) = kept.finish();
    (bytes, truncated, false)
}

pub struct HostExecBackend {
    cfg: Arc<ShellConfig>,
}

impl HostExecBackend {
    pub fn new(cfg: Arc<ShellConfig>) -> Self {
        Self { cfg }
    }
}

#[async_trait]
impl ExecBackend for HostExecBackend {
    async fn run(
        &self,
        argv: &[String],
        timeout_ms: u64,
        overrides: &ExecOverrides,
    ) -> ExecCallResult<ExecOutcome> {
        // S216 is the generic "shell-internal error" code in the
        // S2xx range. We deliberately do NOT use S300 here even
        // though it visually parallels SandboxExecBackend's S300
        // path: in iii's S-code taxonomy, S300 is reserved for "VM
        // boot failed" (no virt host). Wrapping host-side spawn or
        // wait failures as S300 would make a "command not found" on
        // the host indistinguishable from a missing /dev/kvm to
        // callers that branch on the code.
        run_to_completion(argv, &self.cfg, timeout_ms, overrides)
            .await
            .map_err(host_exec_error)
    }
}

/// Lift a host exec failure to its S-code: the confinement refusal carries its
/// own (see `confine::unavailable`), everything else is the generic S216.
fn host_exec_error(e: String) -> ExecError {
    let code = crate::exec::confine::UNAVAILABLE_CODE;
    match e
        .strip_prefix(code)
        .and_then(|rest| rest.strip_prefix(": "))
    {
        Some(message) => ExecError::new(code, message),
        None => ExecError::new("S216", format!("host exec: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_variable_is_what_the_program_gets() {
        let argv = ["true".to_string()];
        let has = |inherit: bool, value: Option<&str>, name: &str| {
            let mut cfg = ShellConfig::default();
            cfg.env.inherit = inherit;
            cfg.env.allow.clear();
            let overrides = ExecOverrides {
                env: value.map(|value| {
                    std::collections::BTreeMap::from([("SHOP_TOKEN".into(), value.into())])
                }),
                ..Default::default()
            };
            has_variable(&argv, &cfg, &overrides, name)
        };
        assert!(has(false, Some("x"), "SHOP_TOKEN"));
        assert!(!has(false, Some(""), "SHOP_TOKEN"));
        assert!(!has(false, None, "SHOP_TOKEN"));
        assert!(!has(true, None, "SHOP_TOKEN"));
        // Set for the worker: the program has it only where it inherits.
        assert!(has(true, None, "PATH"));
        assert!(!has(false, None, "PATH"));
    }

    fn test_cfg() -> ShellConfig {
        let mut c = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 4096,
            ..Default::default()
        };
        c.compile_denylist().unwrap();
        c
    }

    #[test]
    fn test_parse_argv_with_args_field() {
        let got = parse_argv("echo", Some(&vec!["hello".into(), "world".into()])).unwrap();
        assert_eq!(got, vec!["echo", "hello", "world"]);
    }

    #[test]
    fn test_parse_argv_from_shell_words() {
        let got = parse_argv(r#"echo "hello world""#, None).unwrap();
        assert_eq!(got, vec!["echo", "hello world"]);
    }

    #[test]
    fn test_parse_argv_bad_quoting() {
        assert!(parse_argv(r#"echo "unterminated"#, None).is_err());
    }

    #[tokio::test]
    async fn test_run_echo() {
        let cfg = test_cfg();
        let out = run_to_completion(
            &["echo".into(), "hi".into()],
            &cfg,
            5000,
            &ExecOverrides::default(),
        )
        .await
        .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.stdout.trim(), "hi");
        assert!(!out.timed_out);
        assert!(!out.stdout_truncated && !out.stderr_truncated);
        assert!(!out.output_open);
    }

    #[tokio::test]
    async fn test_run_nonexistent_command() {
        let cfg = test_cfg();
        let err = run_to_completion(
            &["_nope_no_exist_".into()],
            &cfg,
            1000,
            &ExecOverrides::default(),
        )
        .await;
        assert!(err.is_err());
    }

    #[tokio::test]
    async fn test_timeout_kills() {
        let cfg = test_cfg();
        let out = run_to_completion(
            &["sleep".into(), "5".into()],
            &cfg,
            200,
            &ExecOverrides::default(),
        )
        .await
        .unwrap();
        assert!(out.timed_out);
        assert_eq!(out.exit_code, None);
        assert!(!out.output_open, "the group kill closes the pipes");
    }

    /// A process the command leaves in the background inherits the pipes and
    /// holds them open; the call still returns once the command exits.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_background_process_holding_the_pipes_does_not_hold_the_call() {
        let out = run_with_idle(
            &["sh".into(), "-c".into(), "sleep 5 & echo hi".into()],
            &test_cfg(),
            10_000,
            &ExecOverrides::default(),
            Duration::from_millis(200),
        )
        .await
        .unwrap();
        assert_eq!(out.stdout, "hi\n");
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.timed_out);
        // Open, so the call returned before `sleep` ended and closed the pipe.
        assert!(out.output_open);
    }

    /// Output that arrives within the idle time after the command exits is
    /// kept, and a pipe that then closes is not reported open. The idle time
    /// is long here so a stalled runner cannot lose the late line.
    #[cfg(unix)]
    #[tokio::test]
    async fn output_written_just_after_the_command_exits_is_kept() {
        let out = run_with_idle(
            &[
                "sh".into(),
                "-c".into(),
                "(sleep 0.1; echo late) & echo early".into(),
            ],
            &test_cfg(),
            10_000,
            &ExecOverrides::default(),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        assert_eq!(out.stdout, "early\nlate\n");
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.output_open);
    }

    /// A background process that keeps writing never goes idle; the call is
    /// cut at its timeout instead of waiting for it (here a 10 s loop).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_chatty_background_process_is_cut_at_the_timeout() {
        let script = "i=0; while [ $i -lt 100 ]; do echo x; sleep 0.1; i=$((i+1)); done & echo hi";
        let out = run_to_completion(
            &["sh".into(), "-c".into(), script.into()],
            &test_cfg(),
            2_000,
            &ExecOverrides::default(),
        )
        .await
        .unwrap();
        // Counted, not timed: a stalled runner still leaves the loop unfinished.
        let lines = out.stdout.matches("x\n").count();
        assert!(lines > 0 && lines < 100, "{out:?}");
        assert!(out.stdout.contains("hi\n"));
        assert!(out.output_open);
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.timed_out);
    }

    #[tokio::test]
    async fn test_output_truncation() {
        let mut cfg = test_cfg();
        cfg.max_output_bytes = 16;
        let out = run_to_completion(
            &[
                "sh".into(),
                "-c".into(),
                "printf 'x%.0s' $(seq 1 100)".into(),
            ],
            &cfg,
            3000,
            &ExecOverrides::default(),
        )
        .await
        .unwrap();
        assert!(out.stdout_truncated);
        assert_eq!(out.stdout.len(), 16);
    }

    #[tokio::test]
    async fn host_backend_runs_via_trait() {
        let cfg = Arc::new(test_cfg());
        let backend = HostExecBackend::new(cfg);
        let out = backend
            .run(
                &["echo".into(), "via-trait".into()],
                5000,
                &ExecOverrides::default(),
            )
            .await
            .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.stdout.trim(), "via-trait");
    }

    /// A jail-confined `cwd` actually changes the child's working directory:
    /// `pwd` prints the override, not the worker's cwd or `cfg.working_dir`.
    /// Engine-free host path, reusing the existing harness.
    #[tokio::test]
    async fn cwd_override_runs_command_in_that_directory() {
        let root = std::env::temp_dir().join(format!("shell-cwd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("workdir")).unwrap();
        let mut cfg = test_cfg();
        cfg.fs.host_roots = vec![root.clone()];

        let overrides = crate::exec::policy::build_overrides(
            Some("workdir"),
            None,
            None,
            None,
            crate::fs::FsBoundary::Workspace,
            &cfg,
        )
        .expect("workdir is inside the jail");
        let out = run_to_completion(&["pwd".into()], &cfg, 5000, &overrides)
            .await
            .unwrap();
        let expected = root.join("workdir").canonicalize().unwrap();
        assert_eq!(out.stdout.trim(), expected.to_string_lossy());
        assert_eq!(out.exit_code, Some(0));
        std::fs::remove_dir_all(&root).ok();
    }

    /// A per-call `scope_root` with NO explicit `cwd` makes the session directory
    /// the child's working directory: `pwd` prints scope_root, not the worker's
    /// cwd or `cfg.working_dir`. Proves exec both confines to AND cwds at
    /// scope_root.
    #[tokio::test]
    async fn scope_root_becomes_child_working_directory() {
        let root = std::env::temp_dir().join(format!("shell-cwd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("session")).unwrap();
        let mut cfg = test_cfg();
        cfg.fs.host_roots = vec![root.clone()];
        let base = root.join("session").to_string_lossy().into_owned();

        let overrides = crate::exec::policy::build_overrides(
            None,
            None,
            Some(&base),
            None,
            crate::fs::FsBoundary::Workspace,
            &cfg,
        )
        .expect("session is inside the jail");
        let out = run_to_completion(&["pwd".into()], &cfg, 5000, &overrides)
            .await
            .unwrap();
        let expected = root.join("session").canonicalize().unwrap();
        assert_eq!(out.stdout.trim(), expected.to_string_lossy());
        assert_eq!(out.exit_code, Some(0));
        std::fs::remove_dir_all(&root).ok();
    }

    /// Removes the named process env vars on drop, even if the test body
    /// panics between `set_var` and where a plain cleanup call would have
    /// run — an assertion failure without this leaks the var into every
    /// later test in the binary. Unique per-test var names (see the caller)
    /// keep the residual risk to a logical leak, not a data race: full
    /// concurrent-mutation safety would need a process-wide env mutex shared
    /// with `code/config.rs`'s `CODER_TEST_ROOT` test, a larger change than
    /// this test warrants on its own.
    static ENV_TEST_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Holds [`ENV_TEST_MUTEX`] for its whole lifetime AND
    /// removes the named process env vars on drop, even if the test body
    /// panics between `set_var` and where a plain cleanup call would have
    /// run. The mutex serializes against every other test in the crate that
    /// touches process env (see that constant's doc comment for why); the
    /// Drop cleanup handles the panic case the mutex alone doesn't cover.
    /// Held across `.await` below — fine under the default `#[tokio::test]`
    /// current-thread flavor, where the outer test future need not be
    /// `Send`.
    struct EnvVarGuard {
        keys: &'static [&'static str],
        _lock: std::sync::MutexGuard<'static, ()>,
    }
    impl EnvVarGuard {
        fn new(keys: &'static [&'static str]) -> Self {
            let lock = ENV_TEST_MUTEX
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Self { keys, _lock: lock }
        }
    }
    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            for k in self.keys {
                // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
                unsafe { std::env::remove_var(k) };
            }
        }
    }

    /// With `env.inherit: false`, the child env is scrubbed to the `env.allow`
    /// keys (plus [`TELEMETRY_ENV_KEYS`]): an allowed worker var round-trips, a non-allowed one
    /// never reaches the child. (Unit twin of the e2e scrub/passthrough cases.)
    #[tokio::test]
    async fn inherit_false_forwards_only_allow_keys() {
        const ALLOWED: &str = "SHELL_DX_ALLOWED_9F3A";
        const BLOCKED: &str = "SHELL_DX_BLOCKED_9F3A";
        // Guard acquired BEFORE set_var: it holds the cross-test env mutex,
        // so the sets below can't race with another test's env mutation.
        let _guard = EnvVarGuard::new(&[ALLOWED, BLOCKED]);
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var(ALLOWED, "allowed-value") };
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var(BLOCKED, "blocked-value") };

        let mut cfg = test_cfg();
        cfg.env.inherit = false;
        cfg.env.allow = vec!["PATH".into(), ALLOWED.into()];

        let out = run_to_completion(
            &["env".into()],
            &cfg,
            5000,
            &crate::exec::policy::ExecOverrides::default(),
        )
        .await
        .unwrap();
        assert!(
            out.stdout.contains("SHELL_DX_ALLOWED_9F3A=allowed-value"),
            "allowed key forwarded: {}",
            out.stdout
        );
        assert!(
            !out.stdout.contains("SHELL_DX_BLOCKED_9F3A"),
            "non-allowed key scrubbed: {}",
            out.stdout
        );
    }

    /// The engine's telemetry opt-outs reach a scrubbed child even when
    /// `env.allow` does not list them.
    #[tokio::test]
    async fn inherit_false_still_forwards_the_telemetry_opt_outs() {
        const KEYS: &[&str] = &["III_TELEMETRY_ENABLED", "TEAMCITY_VERSION"];
        let _guard = EnvVarGuard::new(KEYS);
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var("III_TELEMETRY_ENABLED", "false") };
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var("TEAMCITY_VERSION", "2026.1") };

        let mut cfg = test_cfg();
        cfg.env.inherit = false;
        cfg.env.allow = vec!["PATH".into()];

        let out = run_to_completion(
            &["env".into()],
            &cfg,
            5000,
            &crate::exec::policy::ExecOverrides::default(),
        )
        .await
        .unwrap();
        for line in ["III_TELEMETRY_ENABLED=false", "TEAMCITY_VERSION=2026.1"] {
            assert!(
                out.stdout.lines().any(|l| l == line),
                "{line} forwarded: {}",
                out.stdout
            );
        }
    }

    /// The worker's own identity never reaches a child even with the
    /// inheriting default: an `iii` CLI or SDK script started from here
    /// would otherwise connect AS this worker and be refused. A per-call
    /// override still wins, so a script that wants a name can ask for one.
    #[tokio::test]
    async fn identity_env_stripped_even_when_inherit_true() {
        const KEY: &str = "III_WORKER_NAME";
        let _guard = EnvVarGuard::new(&[KEY]);
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var(KEY, "shell") };
        let cfg = test_cfg();
        assert!(cfg.env.inherit, "the test targets the inheriting default");

        // One key, not `env`: a CI runner's whole environment outgrows the output cap.
        let printenv = vec!["printenv".to_string(), KEY.to_string()];
        let out = run_to_completion(
            &printenv,
            &cfg,
            5000,
            &crate::exec::policy::ExecOverrides::default(),
        )
        .await
        .unwrap();
        assert_eq!(out.stdout.trim(), "", "identity stripped");

        let overrides = crate::exec::policy::ExecOverrides {
            env: Some(std::collections::BTreeMap::from([(
                KEY.to_string(),
                "explicit".to_string(),
            )])),
            ..Default::default()
        };
        let out = run_to_completion(&printenv, &cfg, 5000, &overrides)
            .await
            .unwrap();
        assert_eq!(out.stdout.trim(), "explicit", "explicit override lands");
    }

    /// The engine address and Compose project keys the worker got from
    /// Compose do not reach a command, so a dev `iii compose --up` there does
    /// not attach to this worker's engine. A call's own `env` still lands and
    /// an `env.allow` entry keeps the worker's value, whatever `inherit` says.
    #[tokio::test]
    async fn compose_env_stripped_unless_allowed_or_passed() {
        const KEYS: &[&str] = &["III_URL", "III_COMPOSE_FILE"];
        let _guard = EnvVarGuard::new(KEYS);
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var("III_URL", "ws://127.0.0.1:49134") };
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var("III_COMPOSE_FILE", "/live/iii.compose.yaml") };
        let printenv = |key: &str| vec!["printenv".to_string(), key.to_string()];
        let none = crate::exec::policy::ExecOverrides::default();
        let mut cfg = test_cfg();
        assert!(cfg.env.inherit, "the test targets the inheriting default");

        for key in KEYS {
            let out = run_to_completion(&printenv(key), &cfg, 5000, &none)
                .await
                .unwrap();
            assert_eq!(out.stdout.trim(), "", "{key} stripped");
        }

        let overrides = crate::exec::policy::ExecOverrides {
            env: Some(std::collections::BTreeMap::from([(
                "III_URL".to_string(),
                "ws://127.0.0.1:1".to_string(),
            )])),
            ..Default::default()
        };
        let out = run_to_completion(&printenv("III_URL"), &cfg, 5000, &overrides)
            .await
            .unwrap();
        assert_eq!(out.stdout.trim(), "ws://127.0.0.1:1", "call env lands");

        cfg.env.allow = vec!["PATH".into(), "III_URL".into()];
        for inherit in [true, false] {
            cfg.env.inherit = inherit;
            let out = run_to_completion(&printenv("III_URL"), &cfg, 5000, &none)
                .await
                .unwrap();
            assert_eq!(
                out.stdout.trim(),
                "ws://127.0.0.1:49134",
                "allow-listed III_URL kept (inherit: {inherit})"
            );
            let out = run_to_completion(&printenv("III_COMPOSE_FILE"), &cfg, 5000, &none)
                .await
                .unwrap();
            assert_eq!(out.stdout.trim(), "", "unlisted key still stripped");
        }
    }

    /// A per-call `env` key is visible to the child process, EVEN THOUGH
    /// env.allow is empty — deny-only, matching the exec/fs command policy.
    /// We forward `printenv NODE_ENV`.
    #[tokio::test]
    async fn env_override_is_visible_to_child() {
        let mut cfg = test_cfg();
        cfg.env.allow = vec![]; // deliberately empty: proves env.allow is irrelevant here

        let mut env = std::collections::BTreeMap::new();
        env.insert("NODE_ENV".to_string(), "from-override".to_string());
        let overrides = crate::exec::policy::build_overrides(
            None,
            Some(&env),
            None,
            None,
            crate::fs::FsBoundary::Workspace,
            &cfg,
        )
        .expect("non-dangerous key accepted regardless of env.allow");

        let out = run_to_completion(
            &["printenv".into(), "NODE_ENV".into()],
            &cfg,
            5000,
            &overrides,
        )
        .await
        .unwrap();
        assert_eq!(out.stdout.trim(), "from-override");
    }

    /// LD_PRELOAD is rejected (S210) through the full build_overrides path —
    /// the dangerous-key denylist is unconditional, there is no env.allow to
    /// consult or widen.
    #[tokio::test]
    async fn dangerous_env_key_always_rejected_on_host_path() {
        let mut cfg = test_cfg();
        cfg.env.allow = vec![];
        let mut env = std::collections::BTreeMap::new();
        env.insert("LD_PRELOAD".to_string(), "/tmp/evil.so".to_string());
        let err = crate::exec::policy::build_overrides(
            None,
            Some(&env),
            None,
            None,
            crate::fs::FsBoundary::Workspace,
            &cfg,
        )
        .expect_err("LD_PRELOAD must always reject");
        assert_eq!(err.code, "S210");
        assert!(err.message.contains("LD_PRELOAD"));
    }

    /// A `cwd` resolving outside the jail is rejected S215 on the host path.
    #[tokio::test]
    async fn cwd_escaping_jail_rejected_s215_on_host_path() {
        let root = std::env::temp_dir().join(format!("shell-cwd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = test_cfg();
        cfg.fs.host_roots = vec![root.clone()];
        let err = crate::exec::policy::build_overrides(
            Some("../../etc"),
            None,
            None,
            None,
            crate::fs::FsBoundary::Workspace,
            &cfg,
        )
        .expect_err("escape must reject");
        assert_eq!(err.code, "S215");
        std::fs::remove_dir_all(&root).ok();
    }

    /// The fail-closed refusal keeps its own code on `shell::exec` instead of
    /// collapsing into the generic S216.
    #[test]
    fn confinement_refusal_keeps_its_code() {
        let err = host_exec_error(crate::exec::confine::unavailable("ENOSYS"));
        assert_eq!(err.code, "S222");
        assert!(
            err.message
                .starts_with("exec confinement unavailable: ENOSYS"),
            "{}",
            err.message
        );
        let err = host_exec_error("spawn \"x\": boom".into());
        assert_eq!(err.code, "S216");
        assert_eq!(err.message, "host exec: spawn \"x\": boom");
    }

    /// The Landlock tests skip only where the kernel lacks it (CI kernels).
    #[cfg(target_os = "linux")]
    fn landlock_available() -> bool {
        match crate::exec::confine::landlock::abi() {
            Ok(_) => true,
            Err(e) => {
                eprintln!("skipping: Landlock unavailable ({e})");
                false
            }
        }
    }

    /// A directory under none of the default writable roots (`/tmp`, `~/.cache`,
    /// ...), so a confined write there must fail.
    #[cfg(target_os = "linux")]
    fn outside_dir() -> tempfile::TempDir {
        tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap()
    }

    /// The incident: a scoped exec under `landlock` writes inside its root and
    /// `/tmp`, and a write anywhere else fails with nothing created.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_confined_exec_cannot_write_outside_its_roots() {
        if !landlock_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let outside = outside_dir();
        let in_tmp =
            std::path::Path::new("/tmp").join(format!("confined-{}", uuid::Uuid::new_v4()));
        let mut cfg = test_cfg();
        cfg.fs.exec_confinement = crate::config::ExecConfinement::Landlock;
        let overrides = crate::exec::policy::build_overrides(
            None,
            None,
            Some(root.path().to_str().unwrap()),
            None,
            crate::fs::FsBoundary::Workspace,
            &cfg,
        )
        .unwrap();
        let argv: Vec<String> = [
            "sh",
            "-c",
            r#"touch in && touch "$1" && touch "$2/out""#,
            "sh",
            in_tmp.to_str().unwrap(),
            outside.path().to_str().unwrap(),
        ]
        .map(String::from)
        .into();
        let out = run_to_completion(&argv, &cfg, 5000, &overrides)
            .await
            .unwrap();
        let tmp_written = in_tmp.exists();
        std::fs::remove_file(&in_tmp).ok();

        assert!(root.path().join("in").exists(), "root is writable: {out:?}");
        assert!(tmp_written, "/tmp is writable: {out:?}");
        assert!(!outside.path().join("out").exists(), "outside write landed");
        assert_ne!(out.exit_code, Some(0));
        assert!(out.stderr.contains("Permission denied"), "{}", out.stderr);
    }

    /// `shell::exec_bg` spawns through the same `build_command`, so a
    /// background job is confined the same way.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn exec_bg_is_confined_too() {
        if !landlock_available() {
            return;
        }
        let _gauge_gate = crate::jobs::GAUGE_TEST_GUARD.lock().await;
        let root = tempfile::tempdir().unwrap();
        let outside = outside_dir();
        let root_canon = root.path().canonicalize().unwrap();
        let overrides = ExecOverrides {
            cwd: Some(root_canon.clone()),
            write_roots: Some(vec![root_canon]),
            ..Default::default()
        };
        let argv: Vec<String> = [
            "sh",
            "-c",
            r#"touch in; touch "$1/out""#,
            "sh",
            outside.path().to_str().unwrap(),
        ]
        .map(String::from)
        .into();
        let resp = crate::functions::exec_bg::spawn_host_job(
            None,
            None,
            Arc::new(test_cfg()),
            argv,
            overrides,
        )
        .await
        .unwrap();
        let started = std::time::Instant::now();
        loop {
            let handle = crate::jobs::get(&resp.job_id).await.expect("job exists");
            if handle.lock().await.record.finished_at_ms.is_some() {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "job never finished"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        crate::jobs::JOBS.map.lock().await.remove(&resp.job_id);

        assert!(root.path().join("in").exists(), "root is writable");
        assert!(!outside.path().join("out").exists(), "outside write landed");
    }

    /// Omitting both cwd and env preserves prior behaviour: the empty override
    /// runs the command exactly as before (no cwd change, no extra env).
    #[tokio::test]
    async fn empty_overrides_preserve_default_behaviour() {
        let cfg = test_cfg();
        let out = run_to_completion(
            &["echo".into(), "default".into()],
            &cfg,
            5000,
            &ExecOverrides::default(),
        )
        .await
        .unwrap();
        assert_eq!(out.stdout.trim(), "default");
        assert_eq!(out.exit_code, Some(0));
    }
}
