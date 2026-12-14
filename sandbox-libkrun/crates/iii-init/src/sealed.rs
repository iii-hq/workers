//! VM-only PID 1 path. No image executable or ordinary dispatcher participates
//! in installation. Host memory/CPU sizing and egress policy remain outside the VM.

mod mounts;
mod resources;

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::InitError;
use iii_supervisor::{
    env_channel::{ENV_PORT_ENV, ENV_PORT_NAME},
    sealed_gate::{BOOT_ID_ENV, GuestGate, MountSpec, PORT_NAME},
};

pub(crate) use mounts::prepare_workspace;
const VM_WORKER_ID: u32 = 65534;
const TIMEOUT: Duration = Duration::from_secs(60);

fn refused(reason: &'static str) -> InitError {
    InitError::Sealed(io::Error::other(reason))
}

/// Called after pivot, before loading *any* worker env. The boot ID is from
/// trusted init setup, not a frame or a name supplied by the image. Either
/// half of an unmatched announcement is an error, never an ordinary retry.
pub fn after_pivot(ordinary: impl FnOnce() -> Result<(), InitError>) -> Result<(), InitError> {
    let id = std::env::var_os(BOOT_ID_ENV)
        .map(|id| {
            id.into_string()
                .map_err(|_| refused("invalid sealed boot id"))
        })
        .transpose()?;
    let port = if id.is_some() {
        crate::mount::mount_sealed_filesystems()?;
        crate::worker_env::wait_for_port(PORT_NAME, Instant::now() + TIMEOUT)
    } else {
        crate::mount::mount_filesystems()?;
        iii_supervisor::virtio::find_virtio_port_by_name(PORT_NAME)
    };
    route(id, port, run, ordinary)
}

fn route<T>(
    id: Option<String>,
    port: Option<PathBuf>,
    sealed: impl FnOnce(&str, &Path) -> Result<T, InitError>,
    ordinary: impl FnOnce() -> Result<T, InitError>,
) -> Result<T, InitError> {
    match (id, port) {
        (None, None) => ordinary(),
        (Some(id), Some(port)) => sealed(&id, &port),
        _ => Err(refused(
            "sealed boot id and dedicated port must both be present",
        )),
    }
}

fn reserved(k: &str) -> bool {
    [
        "III_SEAL",
        "III_BLOCK_ROOT_",
        "III_INIT_",
        "III_SOURCE_SYNC_",
        "III_SHELL_",
        "KRUN_",
    ]
    .iter()
    .any(|p| k.starts_with(p))
        || matches!(
            k,
            "III_BUILD_EXPORT"
                | "III_VIRTIOFS_MOUNTS"
                | "III_WORKER_WORKDIR"
                | "III_WORKER_MEM_BYTES"
                | "III_WORKER_CMD"
                | ENV_PORT_ENV
        )
}

fn command() -> Result<Command, InitError> {
    // Trust the workdir and env-port announcement only from the initial setup.
    let workdir = std::env::var_os("III_WORKER_WORKDIR").unwrap_or_else(|| "/".into());
    if !Path::new(&workdir).is_absolute() {
        return Err(refused("nonabsolute worker directory"));
    }
    let mut script = std::env::var_os("III_WORKER_CMD");
    let pairs = match std::env::var_os(ENV_PORT_ENV) {
        None => vec![],
        Some(s) if s == ENV_PORT_NAME => crate::worker_env::read_announced_env(ENV_PORT_NAME)?,
        _ => return Err(refused("unexpected sealed worker environment port")),
    };
    let mut command = Command::new("/bin/sh");
    command.env_clear();
    // Some embeddings use only trusted kernel plumbing plus the worker env
    // port. Never export a control name to the child in either case.
    for (key, value) in std::env::vars_os() {
        if key.to_str().is_some_and(|k| !reserved(k)) {
            command.env(key, value);
        }
    }
    for (key, value) in pairs {
        if key == "III_WORKER_CMD" {
            if script.replace(value.into()).is_some() {
                return Err(refused("duplicate worker command"));
            }
        } else if !reserved(&key) {
            command.env(key, value);
        }
    }
    let script = script
        .filter(|s| !s.is_empty())
        .ok_or(InitError::MissingWorkerCmd)?;
    // The privileged supervisor retains its pinned root and port. The workload
    // cannot access its fds, edit cgroups, remount slots or create device nodes.
    // Command::uid also clears supplementary groups. no_new_privs is inherited.
    command
        .arg("-c")
        .arg(script)
        .current_dir(workdir)
        .uid(VM_WORKER_ID)
        .gid(VM_WORKER_ID);
    Ok(command)
}

fn run(id: &str, path: &Path) -> Result<(), InitError> {
    let mut port = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY)
        .open(path)
        .map_err(InitError::Sealed)?;
    if !port
        .metadata()
        .map_err(InitError::Sealed)?
        .file_type()
        .is_char_device()
    {
        return Err(refused("not a virtio device"));
    }
    port.set_permissions(Permissions::from_mode(0o000))
        .map_err(InitError::Sealed)?;
    fs::remove_file(path).map_err(InitError::Sealed)?;
    let stream = Deadline {
        file: &mut port,
        until: Instant::now() + TIMEOUT,
    };
    let released = install_and_wait(stream, id, mounts::install, || {
        if std::env::var("III_BLOCK_ROOT_UPPER").as_deref() != Ok("tmpfs") {
            return Err(refused("sealed workspace requires a private tmpfs upper"));
        }
        prepare_workspace(Path::new("/"), VM_WORKER_ID).map_err(InitError::Sealed)?;
        resources::network()?;
        let prepared = command()?;
        resources::restrict().map_err(InitError::Sealed)?;
        Ok(prepared)
    })?;
    // Keep the unlinked, CLOEXEC port exclusively occupied in PID 1: virtio
    // refuses even an alias open (EBUSY). The host drops its end after ACK.
    // No control read or write occurs again; the worker inherits no endpoint.
    crate::supervisor::run_released(released)
}

fn install_and_wait<S: Read + Write, T>(
    stream: S,
    id: &str,
    mut install: impl FnMut(&MountSpec) -> io::Result<()>,
    prepare: impl FnOnce() -> Result<T, InitError>,
) -> Result<T, InitError> {
    let gate = GuestGate::receive(stream, id).map_err(InitError::Sealed)?;
    for slot in gate.mounts() {
        install(slot).map_err(InitError::Sealed)?;
    }
    let prepared = prepare()?;
    gate.installed_and_wait().map_err(InitError::Sealed)?;
    Ok(prepared)
}

struct Deadline<'a> {
    file: &'a mut File,
    until: Instant,
}
impl Deadline<'_> {
    fn attempt<T>(&mut self, mut op: impl FnMut(&mut File) -> io::Result<T>) -> io::Result<T> {
        loop {
            if Instant::now() >= self.until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match op(self.file) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                result => return result,
            }
        }
    }
}
impl Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.attempt(|f| f.read(buf))
    }
}
impl Write for Deadline<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.attempt(|f| f.write(buf))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.attempt(Write::flush)
    }
}

#[cfg(test)]
mod tests;
