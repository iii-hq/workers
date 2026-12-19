// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The boot owner's record of its VMM in the run's staging folder (P48,
//! macOS). macOS has no cgroup to prove that every process of a run is gone.
//! The VMM cannot fork (Seatbelt), so a later adapter proves the run over
//! when the recorded VMM, boot owner and folder proxy are gone
//! (`worker_vm::mount_claims::ended`). The record has the format of every
//! record there: `{machine, boot, pidns, pid, start}` (`ended::Identity`).
//!
//! The boot owner makes the record EMPTY before it spawns the VMM
//! ([`VmmRecord::expect`]) and writes the VMM's identity right after the
//! spawn, before the VMM gets anything of the run ([`VmmRecord::spawned`]).
//! An empty record keeps the run's claim (the end is not proved), so a VMM
//! never runs unrecorded. A spawn that failed leaves no VMM: the boot owner
//! removes the empty record then ([`VmmRecord::forget`]). Both calls sync
//! the disk: callers on an async runtime run them in `spawn_blocking`. The spawn also tells the memory watchdog (P42)
//! which process to sample ([`spawned_vmm`]).
// R8: the caller is the macOS VMM spawn (agent B1); the integration (gate G3
// in r8-interfaces.md) removes this line.
#![allow(dead_code)]

use crate::sealed::platform;
use nix::fcntl::{OFlag, openat};
use nix::sys::stat::Mode;
use serde::Serialize;
use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::sync::OnceLock;

/// The record's name in the staging folder.
pub(crate) const VMM: &str = ".sealed-vmm-v1";

/// `ended::Identity`, field for field.
#[derive(Serialize)]
struct Record<'a> {
    machine: &'a Option<String>,
    boot: &'a str,
    pidns: u64,
    pid: u32,
    start: u64,
}

/// The run's VMM record, open for its one write, and its staging folder.
pub(crate) struct VmmRecord {
    file: File,
    stage: File,
}

/// The VMM this process spawned: its pid and start (one run per boot owner).
static SPAWNED: OnceLock<platform::ProcId> = OnceLock::new();
static NOTICE: tokio::sync::Notify = tokio::sync::Notify::const_new();

impl VmmRecord {
    /// Makes the empty record in the staging folder `scratch` (the plan's
    /// `workload.scratch`, an absolute path): no link on the way, a folder of
    /// this user that nobody else may use, a new file 0600. Call it before
    /// the VMM's spawn; an error is a start failure.
    pub(crate) fn expect(scratch: &Path) -> io::Result<Self> {
        let rel = scratch
            .strip_prefix("/")
            .map_err(|_| io::Error::other("the staging folder is not an absolute path"))?;
        let stage: File = platform::open_beneath(
            File::open("/")?.as_fd(),
            rel,
            OFlag::O_RDONLY | OFlag::O_DIRECTORY,
            Mode::empty(),
            false,
        )?
        .into();
        let m = stage.metadata()?;
        // SAFETY: geteuid has no preconditions.
        if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
            return Err(io::Error::other("the staging folder is not the adapter's"));
        }
        let flags =
            OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        let file: File = openat(&stage, VMM, flags, Mode::S_IRUSR | Mode::S_IWUSR)?.into();
        // The empty record must outlive a crash of this host, as the VMM may.
        stage.sync_all()?;
        Ok(Self { file, stage })
    }

    /// Removes the empty record: call it only when no VMM of this record
    /// can exist (its spawn failed, which leaves no child). Its claim then
    /// ends with the boot owner's and the proxy's records, as usual.
    pub(crate) fn forget(self) -> io::Result<()> {
        nix::unistd::unlinkat(&self.stage, VMM, nix::unistd::UnlinkatFlags::NoRemoveDir)?;
        self.stage.sync_all()
    }

    /// Writes the identity of the spawned VMM `pid` (a child of this process,
    /// not reaped yet) and tells the memory watchdog. An error is a start
    /// failure: the caller kills and reaps the VMM.
    pub(crate) fn spawned(&self, pid: u32) -> io::Result<()> {
        let host = platform::host_id()?;
        let who = platform::proc_id(pid)?.ok_or_else(|| io::Error::other("the VMM is gone"))?;
        let data = serde_json::to_vec(&Record {
            machine: &host.machine,
            boot: &host.boot,
            pidns: host.pidns,
            pid,
            start: who.start,
        })
        .map_err(io::Error::other)?;
        self.file.write_all_at(&data, 0)?;
        self.file.sync_all()?;
        if SPAWNED.set(who).is_ok() {
            NOTICE.notify_waiters();
        }
        Ok(())
    }
}

/// Whether this boot owner recorded its VMM. An installed VM without a
/// record fails its start: no memory watchdog and no reclaim proof.
pub(crate) fn vmm_recorded() -> bool {
    SPAWNED.get().is_some()
}

/// The VMM this boot owner recorded ([`VmmRecord::spawned`]); waits for its
/// spawn.
pub(crate) async fn spawned_vmm() -> platform::ProcId {
    loop {
        let notified = NOTICE.notified();
        if let Some(vmm) = SPAWNED.get() {
            return *vmm;
        }
        notified.await;
    }
}
