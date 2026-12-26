// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

pub(crate) mod app;
pub mod bundle_download;
pub(crate) mod erofs;
pub mod firmware;
#[cfg(target_os = "linux")]
pub mod jail_boot;
#[cfg(target_os = "linux")]
pub mod jail_build;
pub mod local_worker;
pub(crate) mod npm_lock;
pub(crate) mod oci_ref;
pub(crate) mod overlay;
pub mod project;
pub(crate) mod rootfs;
pub mod rootfs_cache;
mod sealed_boot;
#[cfg(target_os = "linux")]
pub(crate) mod sealed_jail;
#[cfg(any(target_os = "linux", sealed_hvf))]
mod sealed_names;
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) mod sealed_vm;
#[doc(hidden)]
pub use sealed_boot::{exit_code as sealed_boot_exit_code, try_sealed_boot_early};

#[cfg(any(target_os = "linux", sealed_hvf))]
#[doc(hidden)]
pub fn undumpable_first() {
    sealed_vm::undumpable_first()
}

#[cfg(any(target_os = "linux", sealed_hvf))]
#[doc(hidden)]
pub fn try_vmm_early() -> Option<i32> {
    sealed_vm::try_vmm_early()
}

pub(crate) mod shell_relay;
pub(crate) mod source_sync_host;
pub(crate) mod source_watcher;
#[cfg(test)]
pub(crate) mod test_support;
pub mod upper;
pub mod vm_boot;
pub mod worker_manager;
pub(crate) mod worker_manifest;
