// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Library facade for `sandbox-libkrun`, the libkrun sandbox adapter.
//!
//! Exposes the VM substrate so integration tests exercise the real code
//! instead of duplicate copies.

pub mod cli;
pub(crate) mod core;
pub mod daemon_exit;
#[cfg(target_os = "linux")]
pub(crate) mod folder_host;
pub mod sandbox_daemon;
pub(crate) mod sealed;
pub mod wire;
pub mod worker_vm;

pub use cli::app::{Cli, Commands};
pub use cli::vm_boot::VmBootArgs;

/// Clears this thread's inheritable and ambient capability sets. Call it
/// first in `main`, before any other thread exists: every later thread and
/// child then starts without them.
#[cfg(target_os = "linux")]
pub fn drop_inherited_capabilities() {
    sealed::inherited::drop_inherited();
}

/// Entry point for the dedicated, explicitly provisioned folder-host exec only.
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub fn run_inherited_folder_host() -> std::io::Result<()> {
    folder_host::service::run_inherited()
}
