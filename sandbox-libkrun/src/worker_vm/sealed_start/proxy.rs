// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! R7 rev 3 (E): the manager's side of the folder proxy. Replaces the
//! publisher deployment (`VerifiedFolder`, `verify_read_folders`, F11).
#![allow(dead_code)] // TODO(E): implement; TODO(B): call it from the start.

use super::folder::Health;
use super::*;
use crate::wire::SealMount;
use std::os::unix::net::UnixStream;

/// One `__folder-proxy` child that serves every folder of one run. It
/// holds the pinned roots; the manager holds only the control end.
pub(super) struct FolderProxy {
    control: UnixStream,
}

impl WorkerVms {
    /// Pins each folder's host directory (in mount order), spawns
    /// `__folder-proxy`, sends `ProxyStart` and the roots, and waits for its
    /// ready byte. Returns the TreeFs stream end for `FRV3`. All or none.
    pub(super) async fn start_folder_proxy(
        &self,
        _run: &SealRun,
        _folders: &[&SealMount],
    ) -> Result<(FolderProxy, UnixStream), SandboxError> {
        todo!("E")
    }
}

impl FolderProxy {
    /// Lost when the proxy exits or closes its control end.
    pub(super) fn watch(&mut self) -> Result<Arc<Health>, SandboxError> {
        todo!("E")
    }
    /// Sends the revoke byte: no new operation starts.
    pub(super) fn revoke(&mut self) -> io::Result<()> {
        todo!("E")
    }
    /// Waits (bounded) for exit 0 after `revoke`: every operation done,
    /// every handle closed. Anything else is not drained.
    pub(super) async fn drain(self) -> io::Result<()> {
        todo!("E")
    }
}
