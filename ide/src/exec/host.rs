//! Host-process exec backend. Wraps `tokio::process::Command` with the
//! existing env-scrubbing, bounded-output, and timeout-watchdog logic
//! that lived in the flat `src/exec.rs` before the trait split.

use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

use crate::config::ShellConfig;
use crate::exec::policy::ExecOverrides;
use crate::exec::within::{deadline_of, within};
use crate::exec::{ExecCallResult, ExecOutcome, backend::ExecBackend, error::ExecError};
use crate::quiet_git;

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

/// How long a timed-out command gets to end once it is killed. One in
/// uninterruptible sleep (a network drive that stopped answering) ends only
/// when that read returns, if ever, and the call must not wait for it.
const KILL_GRACE: Duration = Duration::from_secs(5);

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

/// Start the command by `deadline`, or not at all. Its folder or its program
/// can be on a drive that no longer answers, and then starting it never ends.
pub(crate) async fn start(
    argv: &[String],
    cfg: &ShellConfig,
    overrides: &ExecOverrides,
    deadline: Instant,
) -> Result<Child, String> {
    // Name the program: a bare "spawn: No such file or directory" hides
    // WHAT was missing (verify-wake-fix-3: a reviewer probing `python`).
    let program = argv.first().cloned().unwrap_or("<empty argv>".into());
    let folder = overrides.cwd.as_ref().or(cfg.working_dir.as_ref());
    let what = match folder {
        Some(folder) => format!("starting {program:?} in {}", folder.display()),
        None => format!("starting {program:?}"),
    };
    let (argv, cfg, overrides) = (argv.to_vec(), cfg.clone(), overrides.clone());
    let uses = overrides.write_roots.clone();
    let started = within(deadline, what, uses, move || {
        let cmd = build_command(&argv, &cfg, &overrides)?;
        spawn_before(cmd, deadline).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("spawn {program:?}: {e} — program not found; is it installed and on PATH?")
            } else {
                format!("spawn {program:?}: {e}")
            }
        })
    });
    started.await?
}

/// Spawn `cmd`. When its folder answers only after `deadline`, nobody waits for
/// it any more, and it doesn't run then. When its program does, it is killed as
/// it starts.
fn spawn_before(mut cmd: Command, deadline: Instant) -> std::io::Result<Child> {
    #[cfg(unix)]
    // SAFETY: the hook runs in the forked child, in its folder already, before
    // exec. It only reads the clock, which is async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            if Instant::now() < deadline {
                Ok(())
            } else {
                Err(std::io::Error::from_raw_os_error(libc::ETIMEDOUT))
            }
        });
    }
    let child = cmd.spawn()?;
    if Instant::now() >= deadline {
        // Dropping the child would kill it alone.
        kill_process_group(child.id());
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    Ok(child)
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

/// Ask a process group to end (SIGTERM). As with [`kill_process_group`], the
/// caller MUST still own the un-reaped `Child` for `pid`.
#[cfg(unix)]
pub(crate) fn terminate_process_group(pid: Option<u32>) {
    if let Some(pid) = pid {
        // SAFETY: as in `kill_process_group`.
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGTERM);
        }
    }
}

/// Whether `pid` has exited, without reaping it: its number, and the process
/// group's, stay ours. The caller MUST still own the un-reaped `Child`.
#[cfg(unix)]
pub(crate) fn has_exited(pid: u32) -> bool {
    // SAFETY: as in `stop_signal`.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        ) != 0
            || info.si_pid() != 0
    }
}

/// How `pid` ended, without reaping it, as [`has_exited`].
#[cfg(unix)]
pub(crate) fn exit_status(pid: u32) -> Option<std::process::ExitStatus> {
    // SAFETY: as in `stop_signal`.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        let known = libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, options) == 0
            && info.si_pid() != 0;
        // As `wait()` packs them.
        let status = match info.si_code {
            libc::CLD_EXITED => (info.si_status() & 0xff) << 8,
            libc::CLD_DUMPED => info.si_status() | 0x80,
            _ => info.si_status(),
        };
        known.then(|| std::os::unix::process::ExitStatusExt::from_raw(status))
    }
}

#[cfg(not(unix))]
pub(crate) fn exit_status(_pid: u32) -> Option<std::process::ExitStatus> {
    None
}

/// Whether anything runs in the process group `pid` leads, or led: what a
/// command started goes on without it. One that ended and that nobody reaped
/// yet does not run. It looks off the thread the worker answers on: Linux reads
/// every process of the machine for it.
pub(crate) async fn group_runs(pid: u32) -> bool {
    let look = move || any_runs(|| listed(pid), |process| runs_in(process, pid), LOOK_FOR);
    tokio::task::spawn_blocking(look).await.unwrap_or(true)
}

/// How long one look goes on where processes start faster than they are read.
const LOOK_FOR: Duration = Duration::from_secs(1);

/// Whether one of the processes `list` names `runs`. They are named before they
/// are read, so what one that ended in between had just started is in no list
/// yet: only a list with no new name says that nothing runs. One that could not
/// be had says nothing: what runs unseen would be out of the person's reach. Nor
/// does a look that found new names for `long`.
fn any_runs(
    list: impl Fn() -> Option<Vec<u32>>,
    runs: impl Fn(u32) -> bool,
    long: Duration,
) -> bool {
    let began = Instant::now();
    let mut read = std::collections::HashSet::new();
    loop {
        let Some(mut new) = list() else { return true };
        new.retain(|process| read.insert(*process));
        if new.is_empty() {
            return false;
        }
        if new.into_iter().any(&runs) || began.elapsed() >= long {
            return true;
        }
    }
}

/// Resolves when nothing runs in the group `pid` leads, or led. All who wait
/// share one look in `every`, so what finished jobs left running costs the same
/// whatever their number, which needs no limit of its own: each is one task
/// that sleeps and a few open files, far less than the processes it stands for.
#[cfg(unix)]
pub(crate) async fn group_ended(pid: Option<u32>, every: Duration) {
    let Some(pid) = pid else { return };
    loop {
        let (looked_at, seen) = seen_running(pid, every).await;
        // It may have started since that look.
        if !seen && !group_runs(pid).await {
            return;
        }
        tokio::time::sleep(every.saturating_sub(looked_at.elapsed())).await;
    }
}

/// Whether the last look at every group, made now if it is `every` old, found
/// something running in this one, and when that look was.
#[cfg(target_os = "linux")]
async fn seen_running(pid: u32, every: Duration) -> (Instant, bool) {
    type Look = (Instant, Option<std::collections::HashSet<u32>>);
    static LAST: tokio::sync::Mutex<Option<Look>> = tokio::sync::Mutex::const_new(None);
    let mut last = LAST.lock().await;
    let (at, groups) = match last.take() {
        Some(look) if look.0.elapsed() < every => last.insert(look),
        _ => {
            let look = || Some(processes()?.into_iter().filter_map(running_group).collect());
            let groups = tokio::task::spawn_blocking(look).await.ok().flatten();
            last.insert((Instant::now(), groups))
        }
    };
    let seen = groups.as_ref().is_none_or(|groups| groups.contains(&pid));
    (*at, seen)
}

/// A group is asked for by itself here, which costs little.
#[cfg(all(unix, not(target_os = "linux")))]
async fn seen_running(_pid: u32, _every: Duration) -> (Instant, bool) {
    (Instant::now(), false)
}

#[cfg(target_os = "linux")]
fn processes() -> Option<Vec<u32>> {
    #[cfg(test)]
    LOOKS.set(LOOKS.get() + 1);
    let names = std::fs::read_dir("/proc").ok()?;
    let names: Vec<_> = names.collect::<Result<_, _>>().ok()?;
    let number = |name: &std::fs::DirEntry| name.file_name().to_str()?.parse().ok();
    Some(names.iter().filter_map(number).collect())
}

// How often the thread that asks listed every process itself.
#[cfg(all(test, target_os = "linux"))]
thread_local!(pub(crate) static LOOKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });

/// The group of a process, if it runs.
#[cfg(target_os = "linux")]
fn running_group(process: u32) -> Option<u32> {
    // `<pid> (<command>) <state> <parent> <group> …`; a command may hold
    // anything, parentheses and bytes that are no text too.
    let stat = std::fs::read(format!("/proc/{process}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    let mut fields = stat.rsplit_once(')')?.1.split_ascii_whitespace();
    let state = fields.next()?;
    let group = fields.nth(1)?.parse().ok()?;
    (!matches!(state, "Z" | "X")).then_some(group)
}

#[cfg(target_os = "linux")]
fn listed(_group: u32) -> Option<Vec<u32>> {
    processes()
}

#[cfg(target_os = "linux")]
fn runs_in(process: u32, group: u32) -> bool {
    running_group(process) == Some(group)
}

#[cfg(target_os = "macos")]
fn listed(group: u32) -> Option<Vec<u32>> {
    let mut pids = [0u32; 1024];
    // SAFETY: the call writes at most the size of the buffer it is given. A
    // listing that failed says 0, as an empty one does, and why in errno.
    let listed = unsafe {
        let size = std::mem::size_of_val(&pids) as libc::c_int;
        *libc::__error() = 0;
        let listed = libc::proc_listpgrppids(group as libc::pid_t, pids.as_mut_ptr().cast(), size);
        if *libc::__error() == 0 { listed } else { -1 }
    };
    whole_list(&pids, listed)
}

/// The `listed` first `pids`, unless the listing failed or filled its room.
#[cfg(any(target_os = "macos", test))]
fn whole_list(pids: &[u32], listed: libc::c_int) -> Option<Vec<u32>> {
    let listed = usize::try_from(listed).ok().filter(|n| *n < pids.len())?;
    Some(pids[..listed].to_vec())
}

/// One that can't be asked is no proof that it ended, unless it was reaped since
/// the listing.
#[cfg(target_os = "macos")]
fn runs_in(process: u32, _group: u32) -> bool {
    // SAFETY: the call writes at most the size of the struct it is given.
    unsafe {
        let mut info: libc::proc_bsdshortinfo = std::mem::zeroed();
        let size = std::mem::size_of_val(&info) as libc::c_int;
        let into = std::ptr::from_mut(&mut info).cast();
        let flavor = libc::PROC_PIDT_SHORTBSDINFO;
        // The short one: the whole is refused of a setuid program (`ps`, `top`,
        // `sudo`) that ended and was not reaped. 1: such ones are told of too.
        // Without it, the un-reaped command itself is no process here.
        if libc::proc_pidinfo(process as libc::pid_t, flavor, 1, into, size) == size {
            info.pbsi_status != libc::SZOMB
        } else {
            *libc::__error() != libc::ESRCH
        }
    }
}

/// Nothing here says what runs in a group: its leader is what is known.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn listed(group: u32) -> Option<Vec<u32>> {
    Some(vec![group])
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn runs_in(process: u32, _group: u32) -> bool {
    !has_exited(process)
}

#[cfg(not(unix))]
fn runs_in(_process: u32, _group: u32) -> bool {
    true
}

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
pub(crate) fn pump_stdin(child: &mut Child, stdin: &Option<String>) {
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

/// Run a command and return what it printed. A `git --no-optional-locks` read,
/// which is what the pages send again and again for a folder that is open,
/// starts nothing the folder's settings name (see [`quiet_git`]).
pub async fn run_to_completion(
    argv: &[String],
    cfg: &ShellConfig,
    timeout_ms: u64,
    overrides: &ExecOverrides,
) -> Result<ExecOutcome, String> {
    let idle = Duration::from_millis(OUTPUT_IDLE_MS);
    let Some(at) = quiet_git::look(argv) else {
        return run_with_idle(argv, cfg, timeout_ms, overrides, idle).await;
    };
    let mut overrides = overrides.clone();
    let stdin = overrides.stdin.take();
    let env = overrides.env.get_or_insert_default();
    env.extend(quiet_git::QUIET_ENV.map(|(key, value)| (key.to_string(), value.to_string())));
    let list = quiet_git::listing(argv, at);
    let listed = run_with_idle(&list, cfg, timeout_ms, &overrides, idle).await?;
    // It fails where the read itself would: settings git cannot parse, a stop
    // at the timeout.
    if !matches!(listed.exit_code, Some(0 | 1)) {
        return Ok(listed);
    }
    if listed.stdout_truncated {
        return Err("git was not run: this repository has too many settings to list".into());
    }
    // shortcut: a filter, merge driver or hook added since the listing still
    // runs, until git has a setting that switches all of them off at once.
    let mut quiet = quiet_git::quieted(argv, at, &listed.stdout)?;
    if let Some(list) = quiet_git::submodules(argv, at, &listed.stdout) {
        let modules = run_with_idle(&list, cfg, timeout_ms, &overrides, idle).await?;
        quiet.extend(quiet_git::left_out(&listed.stdout, &modules.stdout));
    }
    overrides.stdin = stdin;
    run_with_idle(&quiet, cfg, timeout_ms, &overrides, idle).await
}

/// Run `argv` as it is, with the idle time as an argument, so a test picks
/// its own.
async fn run_with_idle(
    argv: &[String],
    cfg: &ShellConfig,
    timeout_ms: u64,
    overrides: &ExecOverrides,
    idle: Duration,
) -> Result<ExecOutcome, String> {
    let started = Instant::now();
    let mut child = start(argv, cfg, overrides, deadline_of(timeout_ms)).await?;
    pump_stdin(&mut child, &overrides.stdin);

    let stdout_reader = child.stdout.take().ok_or("no stdout pipe")?;
    let stderr_reader = child.stderr.take().ok_or("no stderr pipe")?;

    let limit = cfg.max_output_bytes;
    let timeout = Duration::from_millis(timeout_ms);

    // Dropping `exited_tx` tells the readers the direct child is gone.
    let (exited_tx, exited) = tokio::sync::watch::channel(());
    let deadline = tokio::time::Instant::now() + timeout;
    let stdout_task = tokio::spawn(read_bounded(
        stdout_reader,
        limit,
        exited.clone(),
        deadline,
        idle,
    ));
    let stderr_task = tokio::spawn(read_bounded(stderr_reader, limit, exited, deadline, idle));

    let wait_res = tokio::time::timeout(timeout, child.wait()).await;

    // A command that was killed and has not ended.
    let mut survivor = None;
    let (exit_code, timed_out) = match wait_res {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => return Err(format!("wait: {}", e)),
        Err(_) => {
            // Hard timeout: kill the whole process group (grandchildren too) while
            // we still own the un-reaped child, then reap. start_kill is the
            // non-unix fallback (kill_process_group is a no-op there).
            let pid = child.id();
            kill_process_group(pid);
            let _ = child.start_kill();
            if !ends_within(KILL_GRACE, async move { child.wait().await }).await {
                survivor = pid;
            }
            (None, true)
        }
    };
    drop(exited_tx);

    let (stdout_bytes, stdout_truncated, stdout_open) =
        stdout_task.await.map_err(|e| format!("stdout: {}", e))?;
    let (stderr_bytes, stderr_truncated, stderr_open) =
        stderr_task.await.map_err(|e| format!("stderr: {}", e))?;

    let mut stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
    if let Some(pid) = survivor {
        if !stderr.is_empty() {
            stderr.push('\n');
        }
        stderr.push_str(&still_running_note(pid));
    }

    Ok(ExecOutcome {
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr,
        exit_code,
        duration_ms: started.elapsed().as_millis() as u64,
        timed_out,
        stdout_truncated,
        stderr_truncated,
        output_open: stdout_open || stderr_open,
    })
}

/// Whether `end` comes within `grace`. When it does not, it is awaited on in
/// the background, so that a child that ends later is still reaped.
async fn ends_within<F>(grace: Duration, end: F) -> bool
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    // Dropping the handle at the time-out leaves the task running.
    tokio::time::timeout(grace, tokio::spawn(end)).await.is_ok()
}

fn still_running_note(pid: u32) -> String {
    format!(
        "Process {pid} was killed but has not ended after {}s: it is probably stuck in the \
         system, for example on a drive that no longer answers, and still runs. Starting the \
         command again may get stuck the same way.",
        KILL_GRACE.as_secs()
    )
}

/// Read one stream to its end and keep its first `limit` bytes. Returns them,
/// whether output was cut, and whether the pipe was still open when reading
/// stopped: once `exited` closes, a read that waits `idle` for
/// nothing ends it, and so does `deadline` (or the idle time after the exit,
/// whichever is later).
async fn read_bounded<R: AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
    limit: usize,
    mut exited: tokio::sync::watch::Receiver<()>,
    deadline: tokio::time::Instant,
    idle: Duration,
) -> (Vec<u8>, bool, bool) {
    let mut buf = Vec::with_capacity(limit.min(8192));
    let mut chunk = [0u8; 8192];
    let mut truncated = false;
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
                return (buf, truncated, true);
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
            Ok(n) => {
                if !truncated {
                    if buf.len() + n > limit {
                        let take = limit.saturating_sub(buf.len());
                        buf.extend_from_slice(&chunk[..take]);
                        truncated = true;
                        // Fall through and continue draining; do NOT break.
                        // Dropping the reader here closes the pipe, and the
                        // child's next write() raises SIGPIPE — making
                        // ExitStatus::code() report None on what should have
                        // been a normal-exit-with-truncated-output run.
                    } else {
                        buf.extend_from_slice(&chunk[..n]);
                    }
                }
                // truncated == true: discard everything past `limit`.
            }
            Err(_) => break,
        }
    }
    (buf, truncated, false)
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
    fn nothing_runs_only_when_every_process_was_seen_to_have_ended() {
        const LONG: Duration = Duration::from_secs(60);
        // `lists`, one after the other; the last one stays.
        let any_runs = |lists: &[Option<&[u32]>], runs: &[u32]| {
            let next = std::cell::Cell::new(0);
            let list = || {
                let n = next.replace((next.get() + 1).min(lists.len() - 1));
                lists[n].map(<[u32]>::to_vec)
            };
            super::any_runs(list, |process| runs.contains(&process), LONG)
        };
        assert!(!any_runs(&[Some(&[])], &[]));
        assert!(!any_runs(&[Some(&[7, 8])], &[9]));
        assert!(any_runs(&[Some(&[7, 8])], &[8]));
        assert!(any_runs(&[None], &[]), "they could not be listed");
        // 7 started 8 and ended, and 8 then 9, each while the list was read.
        let lists: [Option<&[u32]>; 3] = [Some(&[7]), Some(&[8]), Some(&[8, 9])];
        assert!(any_runs(&lists[..2], &[8]));
        assert!(any_runs(&lists, &[9]));
        assert!(!any_runs(&lists, &[]));
        assert!(any_runs(&[Some(&[7]), None], &[]));
        // Processes that start faster than they are read.
        let started = std::cell::Cell::new(0);
        let list = || Some(vec![started.replace(started.get() + 1)]);
        assert!(super::any_runs(list, |_| false, Duration::from_millis(20)));
    }

    /// However many wait, the processes are read once in a while for them all.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn who_waits_shares_a_look() {
        let every = Duration::from_millis(50);
        let me = unsafe { libc::getpgrp() } as u32;
        let mut looks = Vec::new();
        let began = Instant::now();
        while began.elapsed() < Duration::from_millis(220) {
            let waiting = (0..50).map(|_| seen_running(me, every));
            for (at, seen) in futures_util::future::join_all(waiting).await {
                assert!(seen, "this test runs");
                looks.push(at);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let asked = looks.len();
        looks.dedup();
        let most = began.elapsed().as_millis() / every.as_millis() + 2;
        assert!(looks.len() as u128 <= most, "{} of {asked}", looks.len());
    }

    /// What macOS answers of a group.
    #[test]
    fn a_list_that_failed_or_filled_its_room_is_none() {
        let pids = [7, 8, 9, 0];
        assert_eq!(whole_list(&pids, 0), Some(vec![]));
        assert_eq!(whole_list(&pids, 2), Some(vec![7, 8]));
        assert_eq!(whole_list(&pids, 3), Some(vec![7, 8, 9]));
        assert_eq!(whole_list(&pids, 4), None, "there may be more");
        assert_eq!(whole_list(&pids, 5), None);
        assert_eq!(whole_list(&pids, -1), None, "it was not listed");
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
            &["sleep".into(), "60".into()],
            &cfg,
            200,
            &ExecOverrides::default(),
        )
        .await
        .unwrap();
        assert!(out.timed_out);
        assert_eq!(out.exit_code, None);
        assert!(!out.output_open, "the group kill closes the pipes");
        // It ended at the kill: nobody waited out the grace, nor says so.
        assert_eq!(out.stderr, "");
        assert!(out.duration_ms < 5_000, "{} ms", out.duration_ms);
    }

    /// Its drive answers after the deadline (here a hook that waits): by then
    /// nobody waits for the command, so it does not run.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_that_could_only_start_late_does_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        let spawn = |within_ms: u64| {
            let mut cmd = Command::new("touch");
            cmd.arg(&ran);
            // SAFETY: sleeping is async-signal-safe.
            unsafe {
                cmd.pre_exec(|| {
                    std::thread::sleep(Duration::from_millis(300));
                    Ok(())
                });
            }
            spawn_before(cmd, Instant::now() + Duration::from_millis(within_ms))
        };

        let error = spawn(100).unwrap_err();
        // The hook's own error: the program was never reached.
        assert_eq!(error.raw_os_error(), Some(libc::ETIMEDOUT));
        assert!(!ran.exists());

        assert!(spawn(60_000).unwrap().wait().await.unwrap().success());
        assert!(ran.exists());
    }

    /// No test can make a process that survives SIGKILL, so this stands for
    /// the wait on one: it is given up after the grace, and still finished.
    #[tokio::test]
    async fn a_wait_that_does_not_end_is_given_up_and_goes_on_behind() {
        let (stuck, released) = tokio::sync::oneshot::channel::<()>();
        let (reaped, was_reaped) = tokio::sync::oneshot::channel::<()>();
        let wait = async move {
            let _ = released.await;
            let _ = reaped.send(());
        };
        assert!(!ends_within(Duration::from_millis(50), wait).await);
        stuck.send(()).unwrap();
        was_reaped
            .await
            .expect("the wait goes on after it is given up");

        assert!(ends_within(Duration::from_secs(5), async {}).await);
        assert!(still_running_note(42).contains("Process 42 was killed but has not ended"));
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
