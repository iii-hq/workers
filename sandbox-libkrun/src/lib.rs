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
#[cfg(target_os = "linux")]
pub(crate) mod folder_proxy;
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

/// The hidden FUSE server execs of this binary: the jail's views
/// (`__jail-view`) and the folder host's notes mount (`__folder-publisher`).
/// `__jail-view folders <K>` serves every folder on the device at fd 1 from
/// the issuer endpoints at fds 3.. (`serve_folders`); `__jail-view files ..`
/// serves exact files: fd 0 and fd 1 are the mediated lanes and the devices
/// follow (`serve_files`). The publisher has its data connection on fd 0
/// and its device on fd 1. `None` for any other exec.
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub fn try_fuse_server_early() -> Option<i32> {
    use std::os::fd::{FromRawFd, OwnedFd};
    let mut args = std::env::args_os().skip(1);
    let mode = args.next()?;
    let mode = mode.to_str()?;
    if mode != cli::sealed_jail::VIEW_MODE && mode != folder_host::PUBLISHER_MODE {
        return None;
    }
    let rest: Vec<_> = args.collect();
    // SAFETY: fresh exec, single-threaded; the parent set fd 0 and fd 1 for
    // this mode and nothing else in this process owns them.
    let (zero, one) = unsafe { (OwnedFd::from_raw_fd(0), OwnedFd::from_raw_fd(1)) };
    Some(match (mode, rest.is_empty()) {
        (cli::sealed_jail::VIEW_MODE, false) if rest.first().is_some_and(|w| w == "folders") => {
            cli::sealed_jail::serve_folders(zero, one, &rest)
        }
        // A view without a mode word is not a view: never the publisher.
        (cli::sealed_jail::VIEW_MODE, true) => 2,
        (cli::sealed_jail::VIEW_MODE, false) => cli::sealed_jail::serve_files(zero, one, &rest),
        (_, true) => folder_host::serve_publisher(zero, one),
        (_, false) => 2,
    })
}

/// Entry point of the per-run folder proxy exec (`__folder-proxy`) only.
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub fn run_inherited_folder_proxy() -> std::io::Result<()> {
    folder_proxy::run_inherited()
}

/// Entry point for the dedicated, explicitly provisioned folder-host exec only.
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub fn run_inherited_folder_host() -> std::io::Result<()> {
    folder_host::service::run_inherited()
}
