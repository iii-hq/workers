// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent B1. The sealed VM on Hypervisor.framework (R8, design
//! section 3.3 with the S0 order). The boot owner keeps the Linux flow
//! (progress pipe, gate, release, reap, end proof); the VMM is
//! `__sealed-vmm` of this same build, spawned with
//! `sealed::platform::spawn_clean` (cdhash checked before any grant).
//!
//! VMM order in `vmm()`: `confine::deny_attach_first` (from `main`) →
//! `confine::watch_parent` → `confine::limits` → descriptor inventory and one
//! thread (before `enter()`; msb_krun adds ~65 pipes and 3 kqueues after) →
//! every input from held fds → `VmBuilder::build()` (opens the disk) →
//! `confine::apply_profile(VMM_PROFILE)` → `enter()`.
use super::{BootPlan, InstalledBackend, ReceivedGrants, SealJournal, unsupported};
use std::{io, sync::Arc};

mod confine;

/// The VMM's Seatbelt profile: deny default, an empty allow list (S0).
pub(super) const VMM_PROFILE: &str = include_str!("macos/vmm.sb");

/// Design section 3.5, first failure wins: `kern.hv_support == 1`; this
/// binary has `com.apple.security.hypervisor`; the embedded init with
/// `iii.seal` and the static kernel; both Seatbelt profiles compile (a short
/// child, cached); the adapter state folders pass the owner, mode and ACL
/// rules. Apple Silicon is the `sealed_hvf` cfg itself.
pub(super) fn prerequisites() -> io::Result<()> {
    Err(unsupported("sealed VM on macOS is not implemented yet"))
}

/// The boot owner's install on macOS: the same contract as
/// `linux::install` (stages, progress bytes, `StartupFailure`), with the
/// memory watchdog (`sealed::limits::watch_memory`) on the VMM's pid.
pub(super) async fn install(
    plan: BootPlan,
    grants: ReceivedGrants,
    journal: Arc<SealJournal>,
) -> io::Result<Box<dyn InstalledBackend>> {
    let _ = (plan, grants, journal);
    Err(unsupported("sealed VM on macOS is not implemented yet"))
}

/// The `__sealed-vmm` exec on macOS. Never prints the private plan.
pub(super) fn vmm() -> io::Result<()> {
    Err(unsupported("sealed VMM on macOS is not implemented yet"))
}
