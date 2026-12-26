// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! macOS bodies of the sealed platform facade (R8). One submodule per owner
//! (`fx-handoff/r8-interfaces.md`): `identity` and `walk` (agent A), `spawn`
//! (agent B1: descriptors, `FD_LOCK`, `posix_spawn`, cdhash), `files` (agent
//! C1: file system allowlist, ACL, privacy, `.iii`). An OS error is an
//! error, never a panic: the sealed start fails closed.

mod files;
mod identity;
mod spawn;
mod walk;

pub(super) use files::{
    fs_refusal, hidden_iii, iii_alias, is_iii_object, others_may_write_acl, privacy_refusal,
};
pub(super) use identity::{host_id, memory_footprint, proc_id};
pub(super) use spawn::{FdGuard, datagram_pair, fd_lock, pipe, recv_fds, spawn_clean, stream_pair};
pub(super) use walk::{fd_path, mount_id, open_beneath};
