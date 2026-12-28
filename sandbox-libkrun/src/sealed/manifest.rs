// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Trusted descriptor metadata between the supervisor and its boot child. Neither
//! host paths nor authority tokens cross this interface. The descriptor at the
//! same index is the grant; the identity check must not reopen a pathname.

use serde::{Deserialize, Serialize};

use super::mounts::PinnedMount;
use crate::wire::SealMountKind;
use iii_filesystem::GrantMode;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MountSlot {
    pub(crate) guest_path: String,
    pub(crate) kind: SealMountKind,
    pub(crate) read_only: bool,
    pub(crate) device: u64,
    pub(crate) inode: u64,
}

impl From<&PinnedMount> for MountSlot {
    fn from(mount: &PinnedMount) -> Self {
        Self {
            guest_path: mount.guest_path.clone(),
            kind: mount.kind,
            read_only: mount.mode == GrantMode::ReadOnly,
            device: mount.identity.0,
            inode: mount.identity.1,
        }
    }
}
