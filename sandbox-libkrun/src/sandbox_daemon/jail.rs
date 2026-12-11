// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The jail boundary on the adapter's side: which `iii-jail` launcher to
//! run, whether it works on this host, and the launcher of a sandbox.
//!
//! ```text
//! JailLauncher::boot ── spawn ─> sandbox-libkrun __jail-boot
//!                                 (the VM's stack and shell relay)
//!                                 └─ exec ─> iii-jail run ─> PID 1 of the jail
//! ```
//!
//! The launcher is embedded in this binary (`embed-init`, Linux) and written
//! beside it as `iii-jail`. A host that restricts user namespaces (Ubuntu
//! 24.04 and later) needs the root step `sudo <adapter folder>/iii-jail
//! install`, which copies it to [`INSTALLED`] under an AppArmor profile; the
//! adapter then runs that copy, when its bytes are the embedded ones.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::sandbox_daemon::create::{BootHandle, BootParams};
use crate::sandbox_daemon::errors::SandboxError;

/// The launcher's file name, beside the adapter binary.
pub const LAUNCHER_NAME: &str = "iii-jail";
/// Where `iii-jail install` puts the launcher.
pub const INSTALLED: &str = "/usr/local/libexec/iii/iii-jail";
/// A launcher to run in place of the embedded one (tests, local runs).
pub const LAUNCHER_ENV: &str = "III_JAIL_LAUNCHER";

/// How long a failed probe is trusted before the next try: a root step run
/// while the adapter runs shows up without a restart.
const RETRY_FAILED_PROBE: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// The launcher to run: [`LAUNCHER_ENV`], else the installed copy when it is
/// this build's launcher, else the copy beside this binary (written if it is
/// missing or another build's).
pub fn resolve_launcher() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os(LAUNCHER_ENV).filter(|p| !p.is_empty()) {
        let path = PathBuf::from(path);
        return if path.is_file() {
            Ok(path)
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
    if std::fs::read(INSTALLED).is_ok_and(|bytes| bytes == embedded) {
        return Ok(PathBuf::from(INSTALLED));
    }
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let sibling = exe
        .parent()
        .ok_or("the adapter binary has no folder")?
        .join(LAUNCHER_NAME);
    write_if_different(&sibling, embedded)?;
    Ok(sibling)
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

/// The last probe: a launcher that works, or why none does and when.
static PROBED: Mutex<Option<(Instant, Result<PathBuf, String>)>> = Mutex::new(None);

/// The launcher, if a jail works on this host now. A success is kept for the
/// adapter's life; a failure for [`RETRY_FAILED_PROBE`].
pub fn usable() -> Result<PathBuf, String> {
    let mut probed = PROBED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, result)) = probed.as_ref()
        && (result.is_ok() || at.elapsed() < RETRY_FAILED_PROBE)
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

/// `iii-jail probe` in a folder of the sandbox root, where sandboxes put
/// their overlay.
fn probe(launcher: &Path) -> Result<(), String> {
    let root = crate::sandbox_daemon::overlay::sandbox_root();
    crate::sandbox_daemon::overlay::ensure_private_root(&root)
        .map_err(|e| format!("sandbox root {}: {e}", root.display()))?;
    // The probe makes this folder and refuses one that exists: a probe that
    // the timeout below killed can leave it.
    let dir = root.join(format!("probe-{}", std::process::id()));
    let _ = crate::sandbox_daemon::overlay::remove_tree(&dir);
    let mut child = std::process::Command::new(launcher)
        .arg("probe")
        .arg("--dir")
        .arg(&dir)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("run {}: {e}", launcher.display()))?;
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = crate::sandbox_daemon::overlay::remove_tree(&dir);
                return Err(format!("{} probe did not finish", launcher.display()));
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
    Err(format!(
        "{} probe failed ({status}): {}; on a host that restricts user \
         namespaces run the root step: sudo {} install",
        launcher.display(),
        stderr.trim(),
        sibling_hint(launcher)
    ))
}

/// The path the root step names: the copy beside the adapter.
fn sibling_hint(launcher: &Path) -> String {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(LAUNCHER_NAME)))
        .unwrap_or_else(|| launcher.to_path_buf())
        .display()
        .to_string()
}

/// `__jail-boot` arguments for one sandbox. Its folder is the sandbox's
/// directory, beside `shell.sock`.
pub(crate) fn jail_boot_args(params: &BootParams, launcher: &Path) -> Vec<std::ffi::OsString> {
    let dir = params
        .shell_sock
        .parent()
        .map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    let mut args: Vec<std::ffi::OsString> = vec![
        "--launcher".into(),
        launcher.into(),
        "--rootfs".into(),
        params.base_rootfs.clone().into(),
        "--state".into(),
        dir.join("jail").into(),
        "--shell-sock".into(),
        params.shell_sock.clone().into(),
        "--tmpfs-mb".into(),
        params.memory_mb.to_string().into(),
    ];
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
        crate::sandbox_daemon::adapters::spawn_boundary("__jail-boot", args, params).await
    }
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
        let args = strings(jail_boot_args(&params(false), Path::new("/x/iii-jail")));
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
        let with_net = strings(jail_boot_args(&params(true), Path::new("/x/iii-jail")));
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
