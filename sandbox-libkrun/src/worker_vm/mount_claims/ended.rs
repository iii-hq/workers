// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The end of a sealed run whose adapter is gone (smoke case 47). The run's
//! staging folder is named by its write claim's generation. In it the adapter
//! records itself, then each helper before it can serve the run (the folder
//! proxy, the boot owner; on macOS the boot owner records its VMM too). A
//! later reservation releases the claim, and removes that folder, only when
//! every recorded process is gone and, on Linux, the boot owner's witnesses
//! show no cgroup leaf and no jail stage left (a jail stage drain that failed
//! at the run's end counts with the run's leaf retired after it:
//! `drain::ended_without_leaf`). macOS has no cgroup (P48): the VMM cannot
//! fork (Seatbelt), so the run is drained when its recorded VMM, boot owner
//! and proxy are gone. Any other state keeps the claim: the refusal of its
//! key tells why.

use super::*;
use nix::fcntl::{OFlag, openat};
use nix::sys::stat::Mode;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt};
use uuid::Uuid;

/// The adapter that holds the run's claim.
pub(in crate::worker_vm) const OWNER: &str = ".sealed-owner-v1";
/// The run's folder proxy.
pub(in crate::worker_vm) const PROXY: &str = ".sealed-proxy-v1";
/// The run's boot owner.
pub(in crate::worker_vm) const BOOT: &str = ".sealed-boot-v1";
/// The run's VMM, recorded by its boot owner (macOS only; the Linux drain
/// proof is the cgroup leaf).
/// The same name as `sealed::staging::record::VMM`.
pub(in crate::worker_vm) const VMM: &str = ".sealed-vmm-v1";
/// More than any record here.
const RECORD_LIMIT: u64 = 4096;

/// The staging folder of the run that holds the claim of `generation`.
pub(in crate::worker_vm) fn stage_name(generation: Uuid) -> String {
    format!(".sealed-stage-{generation}")
}

/// One process, by facts a later pid cannot repeat: the machine, the boot,
/// the pid namespace of `/proc`, the pid and its start time in clock ticks.
/// macOS (`sealed::platform`): `IOPlatformUUID`, `kern.bootsessionuuid`,
/// pid namespace 0, the start time in microseconds. The boot owner writes
/// the same record of its VMM (`sealed::staging::record`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Identity {
    /// `/etc/machine-id` (macOS: `IOPlatformUUID`); `None` where there is none.
    machine: Option<String>,
    boot: String,
    pidns: u64,
    pid: u32,
    start: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Life {
    /// The host booted again since.
    Rebooted,
    Gone,
    Alive,
    /// No fact proves either.
    Unknown,
}

/// This machine, this boot and the pid namespace of `/proc`, which must be
/// this process's.
#[cfg(not(target_os = "macos"))]
fn host() -> io::Result<(Option<String>, String, u64)> {
    let machine = std::fs::read_to_string("/etc/machine-id")
        .ok()
        .map(|m| m.trim().to_owned())
        .filter(|m| !m.is_empty());
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let own = std::fs::read_link("/proc/self")?;
    if own.to_str().and_then(|p| p.parse().ok()) != Some(std::process::id()) {
        return Err(io::Error::other("/proc is not of this pid namespace"));
    }
    let pidns = std::fs::metadata("/proc/self/ns/pid")?.ino();
    Ok((machine, boot.trim().to_owned(), pidns))
}

/// This machine, this boot, and pid namespace 0 (macOS has none).
#[cfg(target_os = "macos")]
fn host() -> io::Result<(Option<String>, String, u64)> {
    let host = crate::sealed::platform::host_id()?;
    Ok((host.machine, host.boot, host.pidns))
}

/// Whether `pid` is gone, or `ESRCH` said so.
#[cfg(not(target_os = "macos"))]
fn missing(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

/// The state (as `/proc` writes it: `Z` a zombie) and the start time of
/// `pid`; `None` when it does not exist.
#[cfg(target_os = "macos")]
fn stat(pid: u32) -> io::Result<Option<(char, u64)>> {
    use crate::sealed::platform::{ProcState, proc_id};
    Ok(proc_id(pid)?.map(|p| {
        let state = match p.state {
            ProcState::Live => 'R',
            ProcState::Zombie => 'Z',
            ProcState::Dead => 'X',
        };
        (state, p.start)
    }))
}

/// The state and the start time of `pid`; `None` when it does not exist.
#[cfg(not(target_os = "macos"))]
fn stat(pid: u32) -> io::Result<Option<(char, u64)>> {
    let bytes = match std::fs::read(format!("/proc/{pid}/stat")) {
        Err(e) if missing(&e) => return Ok(None),
        bytes => bytes?,
    };
    // `comm` can hold any byte, `)` too: the fields follow its last `)`.
    let rest = bytes
        .iter()
        .rposition(|&b| b == b')')
        .and_then(|at| std::str::from_utf8(&bytes[at + 1..]).ok())
        .ok_or_else(|| io::Error::other("unrecognized process stat"))?;
    let mut fields = rest.split_whitespace();
    let state = fields.next().and_then(|s| s.chars().next());
    // `starttime` is field 22; `state` was field 3.
    let start = fields.nth(18).and_then(|s| s.parse().ok());
    match (state, start) {
        (Some(state), Some(start)) => Ok(Some((state, start))),
        _ => Err(io::Error::other("unrecognized process stat")),
    }
}

impl Identity {
    pub(super) fn of(pid: u32) -> io::Result<Self> {
        let (machine, boot, pidns) = host()?;
        let (_, start) = stat(pid)?.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(Self {
            machine,
            boot,
            pidns,
            pid,
            start,
        })
    }

    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    pub(super) fn life(&self) -> Life {
        let Ok((machine, boot, pidns)) = host() else {
            return Life::Unknown;
        };
        if boot != self.boot {
            // Another boot of this machine; not another kernel that shares
            // the state folder (a network home, a VM's shared folder).
            return match (machine, &self.machine) {
                (Some(now), Some(then)) if now == *then => Life::Rebooted,
                _ => Life::Unknown,
            };
        }
        if pidns != self.pidns {
            return Life::Unknown;
        }
        match stat(self.pid) {
            Ok(None) => Life::Gone,
            // The pid is another process's now.
            Ok(Some((_, start))) if start != self.start => Life::Gone,
            Ok(Some(('X' | 'x', _))) => Life::Gone,
            // A zombie holds no descriptor, once its other threads ended too:
            // one of them can still be in a write.
            #[cfg(not(target_os = "macos"))]
            Ok(Some(('Z', _))) => match std::fs::read_dir(format!("/proc/{}/task", self.pid)) {
                Err(e) if missing(&e) => Life::Gone,
                Err(_) => Life::Unknown,
                Ok(tasks) => match tasks.count() {
                    0 | 1 => Life::Gone,
                    _ => Life::Alive,
                },
            },
            // A macOS zombie (`SZOMB`) has no thread left.
            #[cfg(target_os = "macos")]
            Ok(Some(('Z', _))) => Life::Gone,
            Ok(Some(_)) => Life::Alive,
            Err(_) => Life::Unknown,
        }
    }
}

fn create(stage: &File, name: &str) -> io::Result<File> {
    let flags =
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    Ok(openat(stage, name, flags, Mode::S_IRUSR | Mode::S_IWUSR)?.into())
}

fn encode(who: &Identity) -> io::Result<Vec<u8>> {
    serde_json::to_vec(who).map_err(io::Error::other)
}

/// Makes the run's staging folder (0700) and records this adapter in it,
/// durably: after a host crash the new boot proves the run over. Without that
/// record the claim is never released by a later adapter, so a failed record
/// is no start failure.
pub(in crate::worker_vm) fn make_stage(path: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(path)?;
    let owner = (|| {
        let stage = File::open(path)?;
        let file = create(&stage, OWNER)?;
        file.write_all_at(&encode(&Identity::of(std::process::id())?)?, 0)?;
        file.sync_all()?;
        stage.sync_all()?;
        File::open(path.parent().unwrap_or(path))?.sync_all()
    })();
    if let Err(e) = owner {
        tracing::warn!(error = %e, "cannot record the adapter in a sealed run's staging folder; a later adapter cannot release its write claim");
    }
    Ok(())
}

/// A helper of the run, recorded before it is spawned: an empty record keeps
/// the claim until `spawned` writes the helper. Write it before the helper
/// gets anything of the run.
pub(in crate::worker_vm) struct Helper(File);
impl Helper {
    pub(in crate::worker_vm) fn expect(stage: &Path, name: &str) -> io::Result<Self> {
        create(&File::open(stage)?, name).map(Self)
    }
    pub(in crate::worker_vm) fn spawned(&self, pid: u32) {
        if let Err(e) = self.record(pid) {
            tracing::warn!(error = %e, pid, "cannot record a helper of a sealed run; a later adapter cannot release its write claim");
        }
    }
    /// Writes the identity of `pid` into the record.
    pub(super) fn record(&self, pid: u32) -> io::Result<()> {
        Identity::of(pid)
            .and_then(|who| encode(&who))
            .and_then(|data| self.0.write_all_at(&data, 0))
    }
}

/// Why a claim is kept: the text of the refusal of its key.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Held {
    /// The adapter that holds it runs.
    Owner(u32),
    /// A helper of its run runs.
    Helper(u32),
    /// The adapter cannot prove that its run ended.
    Unproved(&'static str),
}

impl Held {
    /// The refusal of a sealed start of the claim's key, VM `vm`, whose
    /// claim is of `generation`.
    fn refusal(&self, vm: &str, generation: Uuid) -> String {
        const HELD: &str = "state key already has a write generation";
        match self {
            Self::Owner(pid) => format!(
                "{HELD}: the adapter process {pid} that holds it still runs; \
                 stop the run there, or restart that adapter, then start again"
            ),
            Self::Helper(pid) => format!(
                "{HELD}: a process of its run (pid {pid}) still runs; \
                 start again when it has ended"
            ),
            Self::Unproved(why) => format!(
                "{HELD}: the adapter cannot prove that its run ended ({why}); \
                 when no process of that run is left, delete \
                 `~/.iii/sandbox/workers/{SEALS}/{vm}` and, if it is there, the folder \
                 `~/.iii/sandbox/workers/{}`, then start again",
                stage_name(generation)
            ),
        }
    }
}

/// A record of `stage`: `None` when there is none, `Some(None)` when it
/// holds no identity yet (a helper whose spawn was not recorded).
pub(super) fn recorded(stage: &File, name: &str) -> Result<Option<Option<Identity>>, Held> {
    let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
    let file: File = match openat(stage, name, flags, Mode::empty()) {
        Err(nix::errno::Errno::ENOENT) => return Ok(None),
        Err(_) => return Err(Held::Unproved("a record of its run cannot be read")),
        Ok(fd) => fd.into(),
    };
    let m = file
        .metadata()
        .map_err(|_| Held::Unproved("a record of its run cannot be read"))?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
    {
        return Err(Held::Unproved("a record of its run is not the adapter's"));
    }
    let mut data = Vec::new();
    file.take(RECORD_LIMIT)
        .read_to_end(&mut data)
        .map_err(|_| Held::Unproved("a record of its run cannot be read"))?;
    Ok(Some(serde_json::from_slice(&data).ok()))
}

/// Whether every helper recorded in the staging folder `stage` is gone.
/// No VMM record (Linux, or a run that spawned no VMM: the boot owner
/// makes the record before the spawn) passes as no proxy record does.
fn helpers_ended(stage: &File) -> Result<(), Held> {
    for name in [PROXY, BOOT, VMM] {
        let helper = match recorded(stage, name)? {
            None => continue,
            Some(None) => return Err(Held::Unproved("a helper of its run was not recorded")),
            Some(Some(helper)) => helper,
        };
        match helper.life() {
            Life::Rebooted | Life::Gone => (),
            Life::Alive => return Err(Held::Helper(helper.pid)),
            Life::Unknown => return Err(Held::Unproved("a helper of its run cannot be checked")),
        }
    }
    Ok(())
}

/// macOS (P48): whether the folder proxy, boot owner and VMM recorded in
/// the run's staging folder `stage` are all gone, the drain proof of a run
/// with no cgroup. The adapter's stop checks it before it releases the
/// run's claim.
#[cfg(sealed_hvf)]
pub(in crate::worker_vm) fn helpers_gone(stage: &Path) -> bool {
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    nix::fcntl::open(stage, flags, Mode::empty())
        .map(File::from)
        .is_ok_and(|stage| helpers_ended(&stage).is_ok())
}

/// Whether the run of the claim of `generation` for VM `vm` is over: its
/// staging folder, if the claim is released, else why it is kept.
pub(super) fn run_over(base: &Path, vm: &str, generation: Uuid) -> Result<PathBuf, Held> {
    let path = base.join(stage_name(generation));
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    // No folder: an adapter of an earlier release, or one that ended (or
    // is still starting) before it made the folder.
    let stage: File = match nix::fcntl::open(&path, flags, Mode::empty()) {
        Err(nix::errno::Errno::ENOENT) => {
            return Err(Held::Unproved("its run has no staging folder"));
        }
        Err(_) => return Err(Held::Unproved("its staging folder cannot be read")),
        Ok(fd) => fd.into(),
    };
    let m = stage
        .metadata()
        .map_err(|_| Held::Unproved("its staging folder cannot be read"))?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(Held::Unproved("its staging folder is not the adapter's"));
    }
    let Some(Some(owner)) = recorded(&stage, OWNER)? else {
        return Err(Held::Unproved("its adapter is not recorded"));
    };
    match owner.life() {
        // A new boot ends every process and cgroup of the last one.
        Life::Rebooted => return Ok(path),
        Life::Gone => (),
        Life::Alive => return Err(Held::Owner(owner.pid)),
        Life::Unknown => return Err(Held::Unproved("its adapter process cannot be checked")),
    }
    helpers_ended(&stage)?;
    // The boot owner is gone: its witnesses are final. macOS: no cgroup and
    // no jail; the VMM cannot fork, so its record above is the drain proof.
    #[cfg(target_os = "linux")]
    crate::cli::sealed_jail::drain::ended_without_leaf(&stage, vm).map_err(Held::Unproved)?;
    #[cfg(not(target_os = "linux"))]
    let _ = vm;
    Ok(path)
}

/// The staging folders of released claims, removed when this drops: after
/// the base lock, as a large folder takes time. Declare it before the lock.
#[derive(Default)]
pub(super) struct Released(Vec<PathBuf>);
impl Drop for Released {
    fn drop(&mut self) {
        for stage in self.0.drain(..) {
            if let Err(e) = crate::sandbox_daemon::overlay::remove_tree(&stage) {
                tracing::warn!(error = %e, path = %stage.display(), "cannot remove the staging folder of an ended sealed run");
            }
        }
    }
}

/// Under the base lock: releases every sealed write claim whose run is over
/// (`run_over`); its staging folder goes to `released`. Returns each claim
/// kept, by VM, with the refusal of a sealed start of its key.
pub(super) fn reclaim(
    base: &Path,
    released: &mut Released,
) -> Result<Vec<(String, String)>, SandboxError> {
    let mut kept = Vec::new();
    for record in ledger::seals(base)? {
        let generation = record.generation();
        match run_over(base, &record.vm, generation) {
            Ok(stage) => {
                if let Err(e) = ledger::forget(base, &record) {
                    tracing::warn!(error = %e, vm_id = %record.vm, "cannot release the write claim of an ended sealed run");
                    let why = Held::Unproved("its claim cannot be removed");
                    kept.push((why.refusal(&record.vm, generation), record.vm));
                    continue;
                }
                tracing::warn!(
                    vm_id = %record.vm,
                    "released the write claim of a sealed run that ended with its adapter"
                );
                released.0.push(stage);
            }
            Err(why) => kept.push((why.refusal(&record.vm, generation), record.vm)),
        }
    }
    Ok(kept)
}

#[cfg(all(test, any(target_os = "linux", sealed_hvf)))]
mod life_tests;
#[cfg(all(test, target_os = "linux"))]
mod tests;
