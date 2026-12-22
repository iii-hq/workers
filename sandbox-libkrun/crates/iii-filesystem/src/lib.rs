//! `iii-filesystem` provides filesystem backends for iii worker VM sandboxes.
//!
//! The primary backend is `PassthroughFs`, which exposes a host directory to the
//! guest VM via virtio-fs with optional init binary injection.

pub mod backends;
#[cfg(target_os = "linux")]
pub mod fuse_dev;
#[cfg(target_os = "linux")]
mod idle;
pub mod init;
pub mod tree_proto;
#[cfg(target_os = "linux")]
pub use idle::require_idle;
mod set_id;
pub use set_id::grants_set_id;

// Re-export DynFileSystem types from msb_krun (per D-08)
pub use msb_krun::backends::fs::{
    AddDirEntry, AddDirEntryPlus, Context, DirEntry, DynFileSystem, Entry, Extensions, FsOptions,
    GetxattrReply, ListxattrReply, OpenOptions, RemovemappingOne, SetattrValid, ZeroCopyReader,
    ZeroCopyWriter, stat64, statvfs64,
};

// Re-export PassthroughFs backend types
pub use backends::passthroughfs::{
    CachePolicy, PassthroughConfig, PassthroughFs, PassthroughFsBuilder,
};

/// Host-authorized access to a pinned object; never selected by a guest request.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum GrantMode {
    ReadOnly,
    ReadWrite,
}

pub use backends::exact_file::{EXACT_FILE_OPEN_FLAGS, ExactFileFs};

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use backends::tree_view::{TreeViewFs, linux_errno};
