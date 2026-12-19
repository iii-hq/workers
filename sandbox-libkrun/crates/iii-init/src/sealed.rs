//! VM-only PID 1 path. No image executable or ordinary dispatcher participates
//! in installation. Host memory/CPU sizing and egress policy remain outside the VM.

mod mounts;
mod resources;

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::InitError;
use iii_supervisor::{
    env_channel::{ENV_PORT_ENV, ENV_PORT_NAME},
    sealed_gate::{
        ARGV_ENV, BOOT_ID_ENV, GuestGate, InstallRefusal, MountSpec, OUTPUT_PORT_NAME, PORT_NAME,
        VM_WORKER_ID, decode_argv,
    },
};

pub(crate) use mounts::{prepare_workspace, seal_root};
const TIMEOUT: Duration = Duration::from_secs(60);

fn refused(reason: &'static str) -> InitError {
    InitError::Sealed(io::Error::other(reason))
}

/// The confined launcher installs and names /init.sealed.krun as kernel init;
/// ordinary launchers name /init.krun. Linux supplies that path as PID 1's
/// argv[0], before any worker frame is read. Port visibility is not identity.
pub fn after_pivot(ordinary: impl FnOnce() -> Result<(), InitError>) -> Result<(), InitError> {
    let entry = std::env::args_os().next();
    route(
        entry.as_deref(),
        std::env::var_os(BOOT_ID_ENV).as_deref(),
        |id| {
            crate::mount::mount_sealed_filesystems()?;
            let until = Instant::now() + TIMEOUT;
            let port = crate::worker_env::wait_for_port(PORT_NAME, until)
                .ok_or_else(|| refused("missing sealed port"))?;
            // The same console device: both ports appear together.
            let output = crate::worker_env::wait_for_port(OUTPUT_PORT_NAME, until)
                .ok_or_else(|| refused("missing sealed output port"))?;
            run(id, &port, &output)
        },
        || {
            crate::mount::mount_filesystems()?;
            ordinary()
        },
    )
}

fn route<T>(
    entry: Option<&std::ffi::OsStr>,
    id: Option<&std::ffi::OsStr>,
    sealed: impl FnOnce(&str) -> Result<T, InitError>,
    ordinary: impl FnOnce() -> Result<T, InitError>,
) -> Result<T, InitError> {
    match entry.and_then(std::ffi::OsStr::to_str) {
        Some("/init.krun") => ordinary(),
        Some("/init.sealed.krun") => {
            let id = id
                .and_then(std::ffi::OsStr::to_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| refused("missing or invalid sealed boot id"))?;
            sealed(id)
        }
        _ => Err(refused("unknown init entry")),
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
    if std::env::var_os(ENV_PORT_ENV).as_deref() != Some(ENV_PORT_NAME.as_ref())
        || std::env::var_os(ARGV_ENV).is_some()
        || std::env::var_os("III_WORKER_CMD").is_some()
    {
        return Err(refused("unexpected sealed command plumbing"));
    }
    let pairs = crate::worker_env::read_announced_env(ENV_PORT_NAME)?;
    framed_command(pairs, &workdir)
}

fn framed_command(
    mut pairs: Vec<(String, String)>,
    workdir: &std::ffi::OsStr,
) -> Result<Command, InitError> {
    let index = pairs
        .iter()
        .position(|(k, _)| k == ARGV_ENV)
        .ok_or_else(|| refused("missing sealed argv"))?;
    let (_, payload) = pairs.remove(index);
    let argv = decode_argv(&payload).map_err(InitError::Sealed)?;
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]);
    command.env_clear();
    // Some embeddings use only trusted kernel plumbing plus the worker env
    // port. Never export a control name to the child in either case.
    for (key, value) in std::env::vars_os() {
        if key.to_str().is_some_and(|k| !reserved(k)) {
            command.env(key, value);
        }
    }
    for (key, value) in pairs {
        if matches!(
            key.as_str(),
            ARGV_ENV | BOOT_ID_ENV | "III_WORKER_CMD" | ENV_PORT_ENV
        ) {
            return Err(refused("ambiguous sealed command plumbing"));
        } else if !reserved(&key) {
            command.env(key, value);
        }
    }
    // The privileged supervisor retains its pinned root and port. The workload
    // cannot access its fds, edit cgroups, remount slots or create device nodes.
    // Command::uid also clears supplementary groups. no_new_privs is inherited.
    command
        .current_dir(workdir)
        .uid(VM_WORKER_ID)
        .gid(VM_WORKER_ID);
    Ok(command)
}

/// The output port, write only, for the workload's fd 1 and fd 2. Its node
/// goes, as the gate's: no other process opens it again (virtio: EBUSY).
fn open_output(path: &Path) -> io::Result<File> {
    let port = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NOCTTY)
        .open(path)?;
    if !port.metadata()?.file_type().is_char_device() {
        return Err(io::Error::other(
            "sealed output port is not a virtio device",
        ));
    }
    port.set_permissions(Permissions::from_mode(0o000))?;
    fs::remove_file(path)?;
    Ok(port)
}

/// The workload's stdout and stderr: one stream, in the order written.
fn with_output(mut command: Command, output: File) -> io::Result<Command> {
    command.stdout(output.try_clone()?).stderr(output);
    Ok(command)
}

fn run(id: &str, path: &Path, output: &Path) -> Result<(), InitError> {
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
        received: false,
    };
    let released = install_and_wait(stream, id, mounts::install_all, || {
        if std::env::var("III_BLOCK_ROOT_UPPER").as_deref() != Ok("tmpfs") {
            return Err((
                InstallRefusal::Workspace,
                refused("sealed workspace requires a private tmpfs upper"),
            ));
        }
        prepare_workspace(Path::new("/"), VM_WORKER_ID)
            .map_err(|e| (InstallRefusal::Workspace, InitError::Sealed(e)))?;
        resources::network().map_err(|e| (InstallRefusal::Network, e))?;
        // Its node goes before /dev is read-only.
        let output =
            open_output(output).map_err(|e| (InstallRefusal::Command, InitError::Sealed(e)))?;
        // After the last trusted write to the root (network files above).
        seal_root(Path::new("/")).map_err(|e| (InstallRefusal::Workspace, InitError::Sealed(e)))?;
        let prepared = command()
            .and_then(|c| with_output(c, output).map_err(InitError::Sealed))
            .map_err(|e| (InstallRefusal::Command, e))?;
        resources::restrict().map_err(|e| (InstallRefusal::Resources, InitError::Sealed(e)))?;
        Ok(prepared)
    })?;
    // Keep the unlinked, CLOEXEC port exclusively occupied in PID 1: virtio
    // refuses even an alias open (EBUSY). The host drops its end after ACK.
    // No control read or write occurs again; the worker inherits no control
    // endpoint. Its fd 1 and fd 2 are the output port, which only writes.
    crate::supervisor::run_released(released)
}

fn install_and_wait<S: Read + Write, T>(
    stream: S,
    id: &str,
    install: impl FnOnce(&[MountSpec]) -> io::Result<()>,
    prepare: impl FnOnce() -> Result<T, (InstallRefusal, InitError)>,
) -> Result<T, InitError> {
    let gate = GuestGate::receive(stream, id).map_err(InitError::Sealed)?;
    if let Err(error) = install(gate.mounts()) {
        let _ = gate.refuse(InstallRefusal::Mount);
        return Err(InitError::Sealed(error));
    }
    let prepared = match prepare() {
        Ok(value) => value,
        Err((stage, error)) => {
            let _ = gate.refuse(stage);
            return Err(error);
        }
    };
    gate.installed_and_wait().map_err(InitError::Sealed)?;
    Ok(prepared)
}

struct Deadline<S> {
    file: S,
    until: Instant,
    received: bool,
}
impl<S> Deadline<S> {
    fn attempt<T>(&mut self, mut op: impl FnMut(&mut S) -> io::Result<T>) -> io::Result<T> {
        loop {
            if Instant::now() >= self.until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match op(&mut self.file) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                result => return result,
            }
        }
    }
}
impl<S: Read> Read for Deadline<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let connecting = !self.received;
        // The named virtio port can appear before its host peer connects. Only
        // that initial zero is transient; a cut plan or release stays an EOF.
        let n = self.attempt(|f| match f.read(buf) {
            Ok(0) if connecting => Err(io::ErrorKind::WouldBlock.into()),
            other => other,
        })?;
        self.received |= n != 0;
        Ok(n)
    }
}
impl<S: Write> Write for Deadline<S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.attempt(|f| f.write(buf))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.attempt(Write::flush)
    }
}

#[cfg(test)]
mod tests;
