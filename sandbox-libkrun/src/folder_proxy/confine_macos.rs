// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent C2. The folder proxy's confinement on macOS (design 3.4):
//! Seatbelt in place of Landlock and seccomp (`confine.rs`, Linux).
use std::io;
use std::path::PathBuf;

/// The profile template; [`confine`] appends one rule per root.
pub(super) const PROXY_PROFILE: &str = include_str!("proxy.sb");

/// `sandbox_init` with [`PROXY_PROFILE`] plus, per root `(path, read_only)`,
/// `file-read*` (and `file-write*` when writable) under `path`. The paths
/// come from `sealed::platform::fd_path` of the pinned roots, taken before.
pub(super) fn confine(roots: &[(PathBuf, bool)]) -> io::Result<()> {
    let _ = roots;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "folder proxy confinement on macOS is not implemented yet",
    ))
}
