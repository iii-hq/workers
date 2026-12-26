// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

// Each test binary uses a different subset of `common`.
#![allow(dead_code)]

//! Test homes seeded as the adapter makes them, under any umask: the image
//! cache and `~/.iii/lib` take strict modes (Rev 3.6f), and `~/.iii` and the
//! folders above it the 3.6d rule.

use std::fs::{DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// A temporary folder for a test home, 0700 under any umask.
pub fn private_tempdir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

/// `path` and every missing folder above it, 0700 under any umask.
fn private_dir(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap();
    std::fs::set_permissions(path, Permissions::from_mode(0o700)).unwrap();
}

/// A populated rootfs as a pull leaves it: the cache folder 0700, the
/// rootfs 0755 with `bin`.
pub fn warm_rootfs(rootfs: &Path) {
    private_dir(rootfs.parent().unwrap());
    std::fs::create_dir(rootfs).unwrap();
    std::fs::set_permissions(rootfs, Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir(rootfs.join("bin")).unwrap();
}

/// `<home>/.iii/lib` as the adapter makes it: 0700, with `name` 0755.
pub fn seed_lib(home: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let lib = home.join(".iii").join("lib");
    private_dir(&lib);
    std::fs::write(lib.join(name), bytes).unwrap();
    std::fs::set_permissions(lib.join(name), Permissions::from_mode(0o755)).unwrap();
    lib
}
