// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The jail boundary on the adapter's side: how to start the `iii-jail`
//! launcher, whether it works on this host, and the launcher of a sandbox.
//!
//! ```text
//! JailLauncher::boot ── spawn ─> sandbox-libkrun __jail-boot
//!                                 (the VM's stack and shell relay)
//!                                 └─ exec ─> iii-jail run ─> PID 1 of the jail
//!                                    (restricting host: iii-door v1 jail <image> <sig> -- run …)
//! ```
//!
//! The launcher is embedded in this binary (`embed-init`, Linux) and written
//! beside it as `iii-jail`. A host that restricts user namespaces (Ubuntu
//! 24.04 and later) runs it only through the signed door: the root step
//! `sudo <adapter folder>/iii-door install` installs `iii-door`, and every
//! mode (`run`, `build`, `probe`, `__managed-v1`) starts as `iii-door v1 jail
//! <payload-fd> <sig-fd> -- <mode> …` with a sealed memfd of the embedded
//! bytes ([`Launcher::Door`]). Elsewhere the adapter runs the copy beside
//! it ([`Launcher::File`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::sandbox_daemon::create::{BootHandle, BootParams};
use crate::sandbox_daemon::errors::SandboxError;

/// The launcher's file name, beside the adapter binary.
pub const LAUNCHER_NAME: &str = "iii-jail";
/// A launcher to run in place of the embedded one (tests, local runs). Refused
/// on a host that restricts user namespaces: there only the door runs one.
pub const LAUNCHER_ENV: &str = "III_JAIL_LAUNCHER";
/// The `__jail-boot` and `__jail-build` flag for [`Launcher::Door`].
pub const THROUGH_DOOR: &str = "--through-door";

/// How long a failed probe is trusted before the next try: a root step run
/// while the adapter runs shows up without a restart.
const RETRY_FAILED_PROBE: Duration = Duration::from_secs(10);
/// How long a passed probe through the door is trusted: an uninstalled door
/// or a changed trust file shows up without a restart.
const RECHECK_DOOR: Duration = Duration::from_secs(60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// Descriptors the door child keeps sit at or above this, so a caller's
/// `dup2` to 3 or 4 cannot replace one.
#[cfg(target_os = "linux")]
const DOOR_FD_FLOOR: libc::c_int = 10;

/// How this adapter starts `iii-jail`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launcher {
    /// This file: the copy beside the adapter on a host that needs no door,
    /// or [`LAUNCHER_ENV`].
    File(PathBuf),
    /// Through the installed signed door, role `jail`, with a sealed memfd of
    /// the embedded launcher.
    Door,
}

impl Launcher {
    /// The flags that name it to `__jail-boot` and `__jail-build`.
    pub fn args(&self) -> Vec<OsString> {
        match self {
            Launcher::File(path) => vec!["--launcher".into(), path.into()],
            Launcher::Door => vec![THROUGH_DOOR.into()],
        }
    }

    /// The launcher those flags name: exactly one of the two.
    pub fn from_args(launcher: Option<&Path>, through_door: bool) -> Result<Launcher, String> {
        match (launcher, through_door) {
            (Some(path), false) => Ok(Launcher::File(path.to_path_buf())),
            (None, true) => Ok(Launcher::Door),
            _ => Err(format!("give exactly one of --launcher and {THROUGH_DOOR}")),
        }
    }
}

/// The launcher to run: through the door on a host that restricts user
/// namespaces (or why the door cannot run it), else [`LAUNCHER_ENV`], else
/// the copy beside this binary (written if it is missing or another
/// build's). The copy is written on every host: the root step's
/// `--trust-build` pins it.
pub fn resolve_launcher() -> Result<Launcher, String> {
    let needed = door_needed();
    if let Some(path) = std::env::var_os(LAUNCHER_ENV).filter(|p| !p.is_empty()) {
        if needed {
            return Err(format!(
                "{LAUNCHER_ENV} is for tests and is refused on a host that restricts user \
                 namespaces: there the launcher runs only through iii-door"
            ));
        }
        let path = PathBuf::from(path);
        return if path.is_file() {
            Ok(Launcher::File(path))
        } else {
            Err(format!("{LAUNCHER_ENV}={} is not a file", path.display()))
        };
    }
    let embedded = iii_filesystem::init::JAIL_BYTES;
    if embedded.is_empty() {
        return Err("this build of sandbox-libkrun has no jail launcher \
                    (Linux release builds embed it with embed-init)"
            .into());
    }
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let folder = exe.parent().ok_or("the adapter binary has no folder")?;
    let sibling = folder.join(LAUNCHER_NAME);
    let written = write_if_different(&sibling, embedded);
    match door_launcher(folder) {
        // The door runs the memfd: the copy matters only to `--trust-build`.
        Some(door) => {
            if let Err(e) = written {
                tracing::warn!(error = %e, "cannot write the jail launcher beside the adapter");
            }
            door
        }
        None => written.map(|()| Launcher::File(sibling)),
    }
}

/// Whether this host runs the launcher only through the door.
fn door_needed() -> bool {
    #[cfg(target_os = "linux")]
    return crate::sealed::door::needed();
    #[cfg(not(target_os = "linux"))]
    false
}

/// [`Launcher::Door`] when the door runs this adapter's launcher, the
/// door's reason when it cannot, `None` on a host that needs no door.
fn door_launcher(folder: &Path) -> Option<Result<Launcher, String>> {
    #[cfg(target_os = "linux")]
    {
        use crate::sealed::door::{DoorReadiness, door_ready};
        match door_ready(iii_door::Role::Jail) {
            DoorReadiness::NotNeeded => None,
            DoorReadiness::Ready { .. } => Some(Ok(Launcher::Door)),
            DoorReadiness::Unready(why) => Some(Err(why.reason(folder))),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = folder;
        None
    }
}

/// Write `bytes` to `path` with mode 0755, whatever the umask, unless it holds
/// them already (then only the mode is made 0755). Atomic: a running launcher
/// keeps its old file.
fn write_if_different(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let executable = || std::fs::Permissions::from_mode(0o755);
    if std::fs::read(path).is_ok_and(|have| have == bytes) {
        let mode = std::fs::metadata(path).map_or(0, |m| m.permissions().mode());
        if mode & 0o777 == 0o755 {
            return Ok(());
        }
        return std::fs::set_permissions(path, executable())
            .map_err(|e| format!("chmod the jail launcher {}: {e}", path.display()));
    }
    let tmp = path.with_file_name(format!(".{LAUNCHER_NAME}.{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&tmp)?;
        // The mode of open() is masked by the umask: set it explicitly.
        file.set_permissions(executable())?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("write the jail launcher {}: {e}", path.display())
    })
}

/// A command that runs `iii-jail <mode> <args…>`, and what its child keeps.
/// The caller sets the env and stdio, adds its own `pre_exec` step with
/// [`LaunchCommand::pre_exec`], and keeps this value until the spawn.
pub(crate) struct LaunchCommand {
    pub(crate) command: std::process::Command,
    /// Through the door: the start (the pinned door, the signature memfd),
    /// the door's copy the command runs, and the payload and signature
    /// descriptors, all at or above [`DOOR_FD_FLOOR`] (the numbers in the
    /// command).
    #[cfg(target_os = "linux")]
    door: Option<DoorFds>,
}

impl LaunchCommand {
    /// Whether the command runs the launcher through the door.
    pub(crate) fn through_door(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.door.is_some();
        #[cfg(not(target_os = "linux"))]
        false
    }

    /// The descriptors the child keeps open for the door (none for a file).
    pub(crate) fn keep(&self) -> Vec<std::os::fd::RawFd> {
        #[cfg(target_os = "linux")]
        if let Some(door) = &self.door {
            use std::os::fd::AsRawFd;
            return door.keep.iter().map(AsRawFd::as_raw_fd).collect();
        }
        Vec::new()
    }

    /// The child's `pre_exec`: through the door, first the state the door
    /// needs (`door_pre_exec`: no inherited capabilities, `no_new_privs`,
    /// `PDEATHSIG`, every other descriptor close-on-exec), then `step`.
    ///
    /// # Safety
    /// `step` runs between fork and exec: async-signal-safe calls only.
    pub(crate) unsafe fn pre_exec<F>(&mut self, mut step: F)
    where
        F: FnMut() -> std::io::Result<()> + Send + Sync + 'static,
    {
        use std::os::unix::process::CommandExt;
        let (door, keep) = (self.through_door(), self.keep());
        // SAFETY: the door's step and `step` are async-signal-safe.
        unsafe {
            self.command.pre_exec(move || {
                #[cfg(target_os = "linux")]
                if door {
                    crate::sealed::door::door_pre_exec(&keep)?;
                }
                #[cfg(not(target_os = "linux"))]
                let _ = (door, &keep);
                step()
            });
        }
    }
}

/// The command for `mode` of `launcher`, with `args` after the mode.
pub(crate) fn launch_command(
    launcher: &Launcher,
    mode: &str,
    args: &[OsString],
) -> Result<LaunchCommand, String> {
    match launcher {
        Launcher::File(path) => {
            let mut command = std::process::Command::new(path);
            command.arg(mode).args(args);
            Ok(LaunchCommand {
                command,
                #[cfg(target_os = "linux")]
                door: None,
            })
        }
        #[cfg(target_os = "linux")]
        Launcher::Door => {
            use crate::sealed::door;
            match door::start(iii_door::Role::Jail) {
                Ok(Some(start)) => door_command(start, mode, args)
                    .map_err(|e| format!("start iii-jail through iii-door: {e}")),
                Ok(None) => Err("this host no longer restricts user namespaces: \
                                 start the jail again"
                    .into()),
                Err(why) => {
                    door::forget_readiness();
                    Err(why.reason(&adapter_folder()))
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        Launcher::Door => Err("a jail needs Linux".into()),
    }
}

/// What a command through the door holds until its spawn.
#[cfg(target_os = "linux")]
struct DoorFds {
    _start: crate::sealed::door::DoorStart,
    /// The door's descriptor the command runs (`/proc/self/fd/<n>`).
    _door: crate::sealed::door::InstalledDoor,
    /// The payload and signature, kept open in the child.
    keep: Vec<std::os::fd::OwnedFd>,
}

/// `mode` through the door of `start`. The door, payload and signature
/// descriptors are copied to [`DOOR_FD_FLOOR`] or above: a caller's `dup2`
/// to 3 or 4 in `pre_exec` replaces none of them.
#[cfg(target_os = "linux")]
fn door_command(
    start: crate::sealed::door::DoorStart,
    mode: &str,
    args: &[OsString],
) -> std::io::Result<LaunchCommand> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    let high = |fd: RawFd| -> std::io::Result<OwnedFd> {
        // SAFETY: fcntl on an open descriptor; the copy is owned here.
        let new = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, DOOR_FD_FLOOR) };
        if new < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a new descriptor, owned here.
        Ok(unsafe { OwnedFd::from_raw_fd(new) })
    };
    let door = crate::sealed::door::InstalledDoor {
        fd: high(start.door.fd.as_raw_fd())?,
        abi: start.door.abi.clone(),
    };
    let payload = high(start.payload.as_raw_fd())?;
    let signature = start
        .signature
        .as_ref()
        .map(|s| high(s.as_raw_fd()))
        .transpose()?;
    let command = crate::sealed::door::exec_through_door(
        &door,
        iii_door::Role::Jail,
        payload.as_raw_fd(),
        signature.as_ref().map(AsRawFd::as_raw_fd),
        mode,
        args,
    );
    let keep = std::iter::once(payload).chain(signature).collect();
    Ok(LaunchCommand {
        command,
        door: Some(DoorFds {
            _start: start,
            _door: door,
            keep,
        }),
    })
}

/// The last probe: a launcher that works, or why none does and when.
static PROBED: Mutex<Option<(Instant, Result<Launcher, String>)>> = Mutex::new(None);

/// The launcher, if a jail works on this host now. A success with a file is
/// kept for the adapter's life, one through the door for [`RECHECK_DOOR`]; a
/// failure for [`RETRY_FAILED_PROBE`].
pub fn usable() -> Result<Launcher, String> {
    let mut probed = PROBED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, result)) = probed.as_ref()
        && at.elapsed() < kept_for(result)
    {
        return result.clone();
    }
    let result = resolve_launcher().and_then(|launcher| probe(&launcher).map(|()| launcher));
    if let Err(e) = &result {
        tracing::info!(reason = %e, "the jail boundary is not available");
    }
    *probed = Some((Instant::now(), result.clone()));
    result
}

/// How long a probe's result is trusted.
fn kept_for(result: &Result<Launcher, String>) -> Duration {
    match result {
        Ok(Launcher::File(_)) => Duration::MAX,
        Ok(Launcher::Door) => RECHECK_DOOR,
        Err(_) => RETRY_FAILED_PROBE,
    }
}

/// Forget the last probe: a start the door refused probes again.
pub(crate) fn forget_probe() {
    #[cfg(test)]
    PROBE_FORGOTTEN.with(|n| n.set(n.get() + 1));
    *PROBED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

// How often this thread forgot the probe (tests share `PROBED`).
#[cfg(test)]
thread_local! {
    pub(crate) static PROBE_FORGOTTEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// `iii-jail probe` in a folder of the sandbox root, where sandboxes put
/// their overlay.
fn probe(launcher: &Launcher) -> Result<(), String> {
    let root = crate::sandbox_daemon::overlay::sandbox_root();
    crate::sandbox_daemon::overlay::ensure_private_root(&root)
        .map_err(|e| format!("sandbox root {}: {e}", root.display()))?;
    // The probe makes this folder and refuses one that exists: a probe that
    // the timeout below killed can leave it.
    let dir = root.join(format!("probe-{}", std::process::id()));
    let _ = crate::sandbox_daemon::overlay::remove_tree(&dir);
    let mut launch = launch_command(launcher, "probe", &["--dir".into(), dir.clone().into()])?;
    launch
        .command
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    // SAFETY: no step of its own.
    unsafe { launch.pre_exec(|| Ok(())) };
    let what = describe(launcher);
    let mut child = launch
        .command
        .spawn()
        .map_err(|e| format!("run {what}: {e}"))?;
    drop(launch);
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = crate::sandbox_daemon::overlay::remove_tree(&dir);
                return Err(format!("{what} probe did not finish"));
            }
            Err(e) => return Err(format!("wait for the probe: {e}")),
        }
    };
    if status.success() {
        return Ok(());
    }
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = std::io::Read::read_to_string(&mut pipe, &mut stderr);
    }
    Err(probe_failure(launcher, &status.to_string(), &stderr))
}

/// What a failed probe says. A refusal of the door itself (`iii-door:
/// <token>: …` on stderr) gives the door's reason and drops its cache.
fn probe_failure(launcher: &Launcher, status: &str, stderr: &str) -> String {
    #[cfg(target_os = "linux")]
    if *launcher == Launcher::Door
        && let Some(token) = door_token(stderr)
    {
        use crate::sealed::door;
        door::forget_readiness();
        return door::DoorUnready::from_check_token(token).reason(&adapter_folder());
    }
    format!(
        "{} probe failed ({status}): {}",
        describe(launcher),
        stderr.trim()
    )
}

/// The token of the door's own refusal line, `iii-door: <token>: <text>`,
/// the first line of a stderr only trusted code writes.
#[cfg(target_os = "linux")]
pub(crate) fn door_token(stderr: &str) -> Option<&str> {
    let rest = stderr.lines().next()?.strip_prefix("iii-door: ")?;
    let (token, _) = rest.split_once(':')?;
    (!token.is_empty()
        && token
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
    .then_some(token)
}

/// This binary's folder, for a reason line (`<adapter folder>` if unknown).
#[cfg(target_os = "linux")]
fn adapter_folder() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("<adapter folder>"))
}

/// The launcher, for a message.
fn describe(launcher: &Launcher) -> String {
    match launcher {
        Launcher::File(path) => path.display().to_string(),
        Launcher::Door => "iii-jail (through iii-door)".into(),
    }
}

/// `__jail-boot` arguments for one sandbox. Its folder is the sandbox's
/// directory, beside `shell.sock`.
pub(crate) fn jail_boot_args(params: &BootParams, launcher: &Launcher) -> Vec<OsString> {
    let dir = params
        .shell_sock
        .parent()
        .map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    let mut args = launcher.args();
    args.extend::<[OsString; 8]>([
        "--rootfs".into(),
        params.base_rootfs.clone().into(),
        "--state".into(),
        dir.join("jail").into(),
        "--shell-sock".into(),
        params.shell_sock.clone().into(),
        "--tmpfs-mb".into(),
        params.memory_mb.to_string().into(),
    ]);
    if params.network {
        use crate::sandbox_daemon::registry::{
            net_activity_path, net_events_path, net_policy_path,
        };
        args.push("--network".into());
        args.push("--net-activity-file".into());
        args.push(net_activity_path(&params.shell_sock).into());
        args.push("--net-events-file".into());
        args.push(net_events_path(&params.shell_sock).into());
        args.push("--net-policy-file".into());
        args.push(net_policy_path(&params.shell_sock).into());
    }
    args.push("--env-stdin".into());
    args
}

/// The launcher of a jail sandbox.
pub struct JailLauncher;

impl JailLauncher {
    pub fn preflight(&self) -> Result<(), SandboxError> {
        usable()
            .map(|_| ())
            .map_err(SandboxError::BoundaryUnavailable)
    }

    pub async fn boot(&self, params: &BootParams) -> Result<BootHandle, SandboxError> {
        if !cfg!(target_os = "linux") {
            return Err(SandboxError::BoundaryUnavailable(
                "a jail needs Linux".into(),
            ));
        }
        let launcher = usable().map_err(SandboxError::BoundaryUnavailable)?;
        let args = jail_boot_args(params, &launcher);
        let booted =
            crate::sandbox_daemon::adapters::spawn_boundary("__jail-boot", args, params).await;
        match booted {
            Err(failed) if launcher == Launcher::Door => {
                // The door's check runs processes: not on a runtime thread.
                let refused = tokio::task::spawn_blocking(door_refusal)
                    .await
                    .ok()
                    .flatten();
                Err(refused.unwrap_or(failed))
            }
            booted => booted,
        }
    }
}

/// After a failed start through the door: the door's own check again (not
/// the child's log, which the workload may write). Its reason when it now
/// refuses, so a jail never reads as a failed VM boot.
fn door_refusal() -> Option<SandboxError> {
    forget_probe();
    #[cfg(target_os = "linux")]
    {
        crate::sealed::door::forget_readiness();
        if let Some(Err(reason)) = door_launcher(&adapter_folder()) {
            return Some(SandboxError::BoundaryUnavailable(reason));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(network: bool) -> BootParams {
        BootParams {
            rootfs: PathBuf::from("/tmp/iii-sandbox-1/sb/root"),
            base_rootfs: PathBuf::from("/home/u/.iii/cache/img"),
            workdir: PathBuf::from("/tmp/iii-sandbox-1/sb/merged"),
            shell_sock: PathBuf::from("/tmp/iii-sandbox-1/sb/shell.sock"),
            cpus: 1,
            memory_mb: 256,
            env: vec!["A=1".into()],
            network,
            boundary: crate::wire::BOUNDARY_JAIL,
        }
    }

    fn strings(args: Vec<std::ffi::OsString>) -> Vec<String> {
        args.into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// The image cache is the lower, the sandbox dir holds the rest, and the
    /// env goes on stdin, never argv.
    #[test]
    fn jail_boot_args_name_the_image_and_the_sandbox_dir() {
        let file = Launcher::File(PathBuf::from("/x/iii-jail"));
        let args = strings(jail_boot_args(&params(false), &file));
        assert_eq!(
            args,
            [
                "--launcher",
                "/x/iii-jail",
                "--rootfs",
                "/home/u/.iii/cache/img",
                "--state",
                "/tmp/iii-sandbox-1/sb/jail",
                "--shell-sock",
                "/tmp/iii-sandbox-1/sb/shell.sock",
                "--tmpfs-mb",
                "256",
                "--env-stdin"
            ]
        );
        let with_net = strings(jail_boot_args(&params(true), &file));
        for want in [
            "--network",
            "/tmp/iii-sandbox-1/sb/net-events.jsonl",
            "/tmp/iii-sandbox-1/sb/net-policy.json",
            "/tmp/iii-sandbox-1/sb/net-activity",
        ] {
            assert!(with_net.iter().any(|a| a == want), "{want}: {with_net:?}");
        }
        assert!(!with_net.iter().any(|a| a.contains("A=1")));
    }

    /// The door's flag in place of `--launcher`, first; the rest the same.
    #[test]
    fn jail_boot_args_name_the_door() {
        let file = strings(jail_boot_args(
            &params(true),
            &Launcher::File(PathBuf::from("/x/iii-jail")),
        ));
        let door = strings(jail_boot_args(&params(true), &Launcher::Door));
        assert_eq!(door[0], THROUGH_DOOR);
        assert!(!door.iter().any(|a| a == "--launcher"));
        assert_eq!(door[1..], file[2..]);
        for launcher in [Launcher::Door, Launcher::File("/x/iii-jail".into())] {
            let args = launcher.args();
            let path = args.get(1).map(PathBuf::from);
            let door = args[0] == THROUGH_DOOR;
            assert_eq!(
                Launcher::from_args(path.as_deref(), door),
                Ok(launcher.clone())
            );
        }
        assert!(Launcher::from_args(None, false).is_err());
        assert!(Launcher::from_args(Some(Path::new("/x")), true).is_err());
    }

    /// A passed probe through the door is checked again after a minute.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_probe_through_the_door_is_kept_a_minute() {
        assert_eq!(kept_for(&Ok(Launcher::Door)), RECHECK_DOOR);
        assert_eq!(kept_for(&Ok(Launcher::File("/x".into()))), Duration::MAX);
        assert_eq!(kept_for(&Err("no".into())), RETRY_FAILED_PROBE);
        assert_eq!(RECHECK_DOOR, crate::sealed::door::READY_TTL);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_doors_own_refusal_is_found_by_its_token() {
        assert_eq!(
            door_token("iii-door: unknown-key: the key is not trusted\n"),
            Some("unknown-key")
        );
        assert_eq!(
            door_token("iii-door: seccomp: a filter\nmore"),
            Some("seccomp")
        );
        for not in [
            "iii-jail: unshare: EPERM\n",
            "iii-door:  x: y",
            "iii-door: Bad: y",
            "warning\niii-door: seccomp: x",
            "",
        ] {
            assert_eq!(door_token(not), None, "{not:?}");
        }
        let said = probe_failure(
            &Launcher::Door,
            "exit status: 3",
            "iii-door: unknown-key: no such key\n",
        );
        assert_eq!(
            said,
            crate::sealed::door::DoorUnready::KeyNotTrusted.reason(&adapter_folder())
        );
        // The launcher's own failure through the door keeps its text.
        let said = probe_failure(
            &Launcher::Door,
            "exit status: 111",
            "iii-jail: mount: EPERM\n",
        );
        assert!(said.ends_with("probe failed (exit status: 111): iii-jail: mount: EPERM"));
    }

    /// The door's readiness decides: no door needed, the door, or its reason.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_door_readiness_picks_the_launcher() {
        use crate::sealed::door::{DoorReadiness, DoorUnready, set_test_readiness};
        let role = iii_door::Role::Jail;
        let folder = Path::new("/opt/iii");
        set_test_readiness(role, Some(DoorReadiness::NotNeeded));
        assert_eq!(door_launcher(folder), None);
        set_test_readiness(role, Some(DoorReadiness::Unready(DoorUnready::Absent)));
        let said = door_launcher(folder).unwrap().unwrap_err();
        assert!(
            said.starts_with("root step needed: sudo /opt/iii/iii-door install"),
            "{said}"
        );
        set_test_readiness(
            role,
            Some(DoorReadiness::Ready {
                door: std::sync::Arc::new(fake_door()),
                signature: None,
            }),
        );
        assert_eq!(door_launcher(folder), Some(Ok(Launcher::Door)));
        set_test_readiness(role, None);
    }

    #[cfg(target_os = "linux")]
    fn fake_door() -> crate::sealed::door::InstalledDoor {
        crate::sealed::door::InstalledDoor {
            fd: std::fs::File::open("/dev/null").unwrap().into(),
            abi: iii_door::abi::AbiLine::current(),
        }
    }

    /// Through the door: `/proc/self/fd/<door> v1 jail <payload> <sig> --
    /// <mode> <args>`, and the door, payload and signature at 10 or above
    /// (a caller's dup2 to 3 and 4 leaves them); payload and signature kept.
    #[cfg(target_os = "linux")]
    #[test]
    fn through_the_door_the_mode_follows_the_doors_grammar() {
        use std::os::fd::{AsFd, OwnedFd};
        let payload: &'static std::fs::File =
            Box::leak(Box::new(std::fs::File::open("/dev/null").unwrap()));
        let signature: OwnedFd = std::fs::File::open("/dev/null").unwrap().into();
        let door = std::sync::Arc::new(fake_door());
        let start = crate::sealed::door::DoorStart {
            door,
            role: iii_door::Role::Jail,
            payload: payload.as_fd(),
            signature: Some(signature),
        };
        let launch = door_command(
            start,
            "run",
            &[
                "--ctl-fd".into(),
                "3".into(),
                "--shell-fd".into(),
                "4".into(),
            ],
        )
        .unwrap();
        assert!(launch.through_door());
        let keep = launch.keep();
        assert_eq!(keep.len(), 2);
        assert!(keep.iter().all(|&fd| fd >= DOOR_FD_FLOOR), "{keep:?}");
        let cmd = &launch.command;
        let program = cmd.get_program().to_str().unwrap();
        let door_fd: i32 = program
            .strip_prefix("/proc/self/fd/")
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            door_fd >= DOOR_FD_FLOOR && !keep.contains(&door_fd),
            "{program}"
        );
        let argv: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let (p, s) = (keep[0].to_string(), keep[1].to_string());
        assert_eq!(
            argv,
            [
                "v1",
                "jail",
                &p,
                &s,
                "--",
                "run",
                "--ctl-fd",
                "3",
                "--shell-fd",
                "4"
            ]
        );
        assert_eq!(cmd.get_args().count(), 10);
    }

    #[test]
    fn the_launcher_is_written_once_and_replaced_when_it_differs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LAUNCHER_NAME);
        write_if_different(&path, b"one").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"one");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        write_if_different(&path, b"one").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
        write_if_different(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        // Same bytes without the execute bits: fixed in place.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_if_different(&path, b"two").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn the_launcher_is_executable_whatever_the_umask() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LAUNCHER_NAME);
        // umask is per process: change it in a child only.
        // SAFETY: the child writes one file and exits with _exit.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            unsafe { libc::umask(0o111) };
            let ok = write_if_different(&path, b"jail").is_ok();
            unsafe { libc::_exit(if ok { 0 } else { 1 }) };
        }
        let mut status = 0;
        // SAFETY: waiting for the child just forked.
        unsafe { libc::waitpid(pid, &mut status, 0) };
        assert_eq!(status, 0);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}
