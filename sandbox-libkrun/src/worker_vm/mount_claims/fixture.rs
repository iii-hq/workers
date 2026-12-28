// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

/// macOS has no shared-memory file system: a private folder in `TMPDIR`.
#[cfg(target_os = "macos")]
pub(in crate::worker_vm) fn area() -> tempfile::TempDir {
    crate::worker_vm::state_dir::private_tempdir()
}

/// An ordinary directory on the existing Linux tmpfs. No mount operation, synthetic
/// mount ID, or dependency on the runner's checkout/TMPDIR ancestor permissions.
#[cfg(target_os = "linux")]
pub(in crate::worker_vm) fn area() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/dev/shm")
        .expect("create private test directory on Linux shared-memory filesystem")
}

pub(in crate::worker_vm) fn directory(path: impl AsRef<Path>) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .expect("create private fixture directory");
}
