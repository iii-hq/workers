//! The one `folders` device of a sealed run: root inode 1 (0555, lookup
//! only); entry `"{j}"` is the live root of folder `j`. Outer inodes and
//! handles are `((j + 1) << 48) | inner`; an inner value of 2^48 or more is
//! `EIO`, never a wrapped id. Always read-only; folder `j` never sees `k`.
#![allow(dead_code)] // R7 rev 3: replaced by `TreeViewFs`; removed at integration.

use super::live_view::LiveViewFs;
use crate::DynFileSystem;

/// Bits of an outer inode or handle that carry the inner value.
pub const INNER_BITS: u32 = 48;

pub struct FolderSetFs {
    folders: Vec<LiveViewFs>,
}

impl FolderSetFs {
    /// 1 to 32 folders, in plan order.
    pub fn new(folders: Vec<LiveViewFs>) -> std::io::Result<Self> {
        let _ = &folders;
        todo!("C: compose the folders")
    }
}

impl DynFileSystem for FolderSetFs {}
