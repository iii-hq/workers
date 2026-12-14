// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::fs::{DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

/// An ordinary directory on the existing Linux tmpfs. No mount operation, synthetic
/// mount ID, or dependency on the runner's checkout/TMPDIR ancestor permissions.
pub(in crate::worker_vm) fn area() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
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
