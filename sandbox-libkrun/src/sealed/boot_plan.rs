// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Private same-build launch handoff, written by the authenticated adapter, never decoded
//! from a worker request directly. Resource paths point only inside trusted, instance-owned
//! staging or to an adapter-owned immutable artifact. Explicit mount grants use a separate
//! descriptor channel. No authentication token or caller-selectable public boundary here.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::wire::{SealBoundary, SealDestination, SealRun};

mod codec;

// Do not derive Debug: worker environment and command arguments may contain credentials.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BootPlan {
    pub(crate) run: SealRun,
    pub(crate) selected: SealBoundary,
    pub(crate) network: Vec<SealDestination>,
    pub(crate) workload: Workload,
    pub(crate) hidden_dirs: Vec<(u64, u64)>,
    /// Host folders, read-only or writable, in order. The handoff (`FRV3`)
    /// carries the folder proxy's one run-bound stream, never a directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) folders: Vec<FolderSlot>,
    /// Exact files, read-only or read-write, in order. The handoff (`EFM1`,
    /// after `FRV3`) carries two connected sockets, never a host file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) mediated_files: Vec<ExactSlot>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FolderSlot {
    pub(crate) guest_path: String,
    /// R7 rev 3: a folder grant is read-only or writable.
    pub(crate) read_only: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExactSlot {
    pub(crate) guest_path: String,
    pub(crate) read_only: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Workload {
    /// A fresh, host-private per-run directory; not a guest-writable share.
    pub(crate) scratch: PathBuf,
    /// Prepared lower for this backend. Never substitute a different image for an admitted build.
    pub(crate) lower: Lower,
    /// Optional private, immutable copy-in source at /mnt/host-src; never a live source tree.
    pub(crate) workspace: Option<PathBuf>,
    pub(crate) argv: Vec<String>,
    pub(crate) workdir: String,
    pub(crate) env: BTreeMap<String, String>,
    pub(crate) memory_mib: u32,
    pub(crate) vcpus: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Lower {
    Erofs(PathBuf),
    Directory(PathBuf),
}
