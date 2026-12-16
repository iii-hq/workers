//! `iii-filesystem` provides filesystem backends for iii worker VM sandboxes.
//!
//! The primary backend is `PassthroughFs`, which exposes a host directory to the
//! guest VM via virtio-fs with optional init binary injection.

pub mod backends;
pub mod init;
#[cfg(target_os = "linux")]
#[allow(dead_code)] // No production namespace authority or transport yet.
pub(crate) mod live_read;
pub mod tree_proto;
#[cfg(target_os = "linux")]
pub use live_read::{FlatRead, serve_flat_read};
#[cfg(target_os = "linux")]
pub mod fuse_dev;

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

pub use backends::exact_file::ExactFileFs;

#[cfg(target_os = "linux")]
pub use backends::folder_set::FolderSetFs;
#[cfg(target_os = "linux")]
pub use backends::live_view::{LiveViewFs, require_idle, synthetic_statfs};
#[cfg(target_os = "linux")]
pub use backends::tree_view::TreeViewFs;
