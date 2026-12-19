// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The OS-free parts of the sealed VM (R8), shared by the Linux KVM path
//! (`linux.rs`) and the macOS HVF path (`macos.rs`): the private child frame
//! (`config`), the guest command line check (`cmdline`), the VMM's progress
//! bytes (`startup`, `entry`) and the grant devices (`grants`). Moved from
//! `linux/` unchanged. The VM builder stays in each OS file: its kernel,
//! disk and irqchip settings differ.
//!
//! R8: on macOS only the VMM's side is built until agent A brings the boot
//! owner there: `config`, `entry`, `cmdline::guest_env`, `grants::ExactFds`.
#[cfg(sealed_vmm_abi)]
use super::attempting;
use super::{VmStage, unsupported};
#[cfg(sealed_vmm_abi)]
use crate::sealed::handoff::ReceivedGrants;
#[cfg(sealed_vmm_abi)]
use iii_supervisor::sealed_gate::MountSpec;

// Only `guest_env` is the VMM's.
#[cfg_attr(
    not(sealed_vmm_abi),
    allow(
        dead_code,
        reason = "R8: the macOS boot owner uses it once agent A brings the handoff"
    )
)]
pub(super) mod cmdline;
pub(super) mod config;
pub(super) mod entry;
pub(super) mod grants;
#[cfg(sealed_vmm_abi)]
pub(super) mod startup;
