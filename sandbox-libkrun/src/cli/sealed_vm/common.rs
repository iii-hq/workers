// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The OS-free parts of the sealed VM (R8), shared by the Linux KVM path
//! (`linux.rs`) and the macOS HVF path (`macos.rs`): the private child frame
//! (`config`), the guest command line check (`cmdline`), the VMM's progress
//! bytes (`startup`, `entry`) and the grant devices (`grants`). Moved from
//! `linux/` unchanged. The VM builder stays in each OS file: its kernel,
//! disk and irqchip settings differ.
use super::attempting;
use super::{VmStage, unsupported};
#[cfg(sealed_vmm_abi)]
use crate::sealed::handoff::ReceivedGrants;
#[cfg(sealed_vmm_abi)]
use iii_supervisor::sealed_gate::MountSpec;

pub(super) mod cmdline;
pub(super) mod config;
pub(super) mod entry;
pub(super) mod grants;
pub(super) mod startup;
