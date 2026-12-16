//! The one `folders` device of a sealed run (R7 rev 3): a FUSE client of the
//! folder proxy over one TreeFs stream (`crate::tree_proto`). FUSE inode =
//! proxy node; inode 1 = `TOP`, entry `"{j}"` = root of folder `j`. Entry
//! and attribute TTL 0; `AUTO_INVAL_DATA`; no `DIRECT_IO`, no writeback
//! cache; at most `tree_proto::MAX_DATA` per READ or WRITE. SYMLINK, LINK
//! and MKNOD give `EPERM`. The proxy enforces every rule; this view only
//! translates.
#![allow(dead_code)] // TODO(C): implement; the VMM and `__jail-view folders` export it.

use crate::DynFileSystem;
use std::os::unix::net::UnixStream;

pub struct TreeViewFs {
    stream: UnixStream,
}

impl TreeViewFs {
    /// Sends `HELLO` and checks the reply before it returns.
    pub fn new(stream: UnixStream) -> std::io::Result<Self> {
        let _ = &stream;
        todo!("C: connect")
    }
}

impl DynFileSystem for TreeViewFs {}
