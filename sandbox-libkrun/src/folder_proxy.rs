// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The folder proxy (`__folder-proxy`, R7 rev 3): one confined process per
//! sealed run serves every granted host folder over one TreeFs stream
//! (`iii_filesystem::tree_proto`). It holds the pinned roots; the VMM and
//! the jail hold only the stream. Nothing of a folder's content is kept in
//! memory: every operation re-walks the real directory with `openat2`
//! (`RESOLVE_BENEATH | NO_SYMLINKS | NO_XDEV | NO_MAGICLINKS`).
//!
//! Start (fd 0, a Unix stream from the manager): one `ProxyStart` frame
//! (u32 length, JSON), then the root fds in order, at most
//! `FDS_PER_MESSAGE` per SCM_RIGHTS message. fd 1 is the TreeFs stream.
//! After the roots check, the proxy writes `K` on fd 0 (ready). An `R` byte
//! or a hang-up on fd 0 revokes: no new op is admitted, the ops in flight
//! end, every handle closes, and the process exits 0 (the drain receipt).
#![allow(dead_code)] // TODO(C): the proxy and its RO operations; TODO(D): `write`.

mod read; // C
mod serve; // C
mod tree; // C
mod write; // D

use crate::wire::SealRun;
use serde::{Deserialize, Serialize};

pub(crate) const MODE: &str = "__folder-proxy";
/// Below the kernel's SCM_MAX_FD (253).
pub(crate) const FDS_PER_MESSAGE: usize = 250;
/// Metadata only: nodes the worker holds. Not a limit on folder contents.
pub(crate) const MAX_NODES: usize = 1 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProxyStart {
    pub(crate) run: SealRun,
    /// In plan order; folder `j` is `TOP`'s entry `"{j}"`.
    pub(crate) folders: Vec<ProxyRoot>,
    /// `(dev, ino)` of objects that stay hidden at any depth (iii state).
    pub(crate) reserved: Vec<(u64, u64)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProxyRoot {
    pub(crate) read_only: bool,
    /// The admitted pin's identity; the received fd must match it.
    pub(crate) device: u64,
    pub(crate) inode: u64,
}

/// C: the `__folder-proxy` entry.
pub(crate) fn run_inherited() -> std::io::Result<()> {
    todo!("C: receive ProxyStart and the roots, confine, serve fd 1")
}
