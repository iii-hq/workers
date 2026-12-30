// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! macOS bodies of the sealed platform facade. The submodules: `identity`
//! and `walk`, `spawn`
//! (descriptors, `FD_LOCK`, `posix_spawn`, cdhash), `files` (file system
//! allowlist, ACL, privacy, `.iii`). An OS error is an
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
