//! C: the node and handle tables and the per-op walk. D uses only this API.
use iii_filesystem::tree_proto::Attr;
use std::fs::File;
use std::os::fd::OwnedFd;

pub(super) type Errno = i32;

/// A folder of the run.
#[derive(Clone, Copy)]
pub(super) struct Folder {
    pub(super) index: usize,
    pub(super) read_only: bool,
}

/// A node re-walked from its folder's root: every component's identity
/// matched its record (else `errno::STALE`).
pub(super) struct Walked {
    pub(super) folder: Folder,
    /// The parent directory (`O_PATH | O_DIRECTORY`); `None` for a root.
    pub(super) parent: Option<OwnedFd>,
    /// The node's name in `parent`.
    pub(super) name: Vec<u8>,
    /// The node itself (`O_PATH | O_NOFOLLOW`).
    pub(super) object: OwnedFd,
}

pub(super) struct Tree;

impl Tree {
    /// Re-walk `node` from its root.
    pub(super) fn walk(&self, _node: u64) -> Result<Walked, Errno> {
        todo!("C")
    }
    /// Re-walk directory `parent` and check `name` against the name policy
    /// (`check_name`). The returned fd is the parent (`O_PATH | O_DIRECTORY`).
    pub(super) fn walk_parent(
        &self,
        _parent: u64,
        _name: &[u8],
    ) -> Result<(Folder, OwnedFd), Errno> {
        todo!("C")
    }
    /// Record `name` under `parent` (after LOOKUP, CREATE, MKDIR) and count
    /// one lookup; `fd` is the object. Returns its attributes.
    pub(super) fn remember(
        &self,
        _parent: u64,
        _name: &[u8],
        _fd: &OwnedFd,
    ) -> Result<Attr, Errno> {
        todo!("C")
    }
    /// After a successful rename: the node of `old` now is `new` (RENAME_EXCHANGE: both swap).
    pub(super) fn renamed(&self, _old: (u64, &[u8]), _new: (u64, &[u8]), _exchange: bool) {
        todo!("C")
    }
    /// After a successful unlink or rmdir.
    pub(super) fn removed(&self, _parent: u64, _name: &[u8]) {
        todo!("C")
    }
    /// The policy's attributes of an object in `folder` (set-ID bits
    /// cleared; write bits cleared in a read-only folder).
    pub(super) fn attr(&self, _node: u64, _folder: Folder, _fd: &OwnedFd) -> Result<Attr, Errno> {
        todo!("C")
    }
    /// A new handle for an open regular file of `node`.
    pub(super) fn open_handle(
        &self,
        _node: u64,
        _file: File,
        _writable: bool,
    ) -> Result<u64, Errno> {
        todo!("C")
    }
    /// The file of `handle`, after re-walking its node and checking that the
    /// walk still names the file's identity (else `errno::STALE`).
    pub(super) fn handle(&self, _handle: u64) -> Result<(Folder, std::sync::Arc<File>), Errno> {
        todo!("C")
    }
}

/// `.iii` in any case: `errno::RESERVED` for a new name. Lookups hide it.
pub(super) fn check_name(_name: &[u8]) -> Result<(), Errno> {
    todo!("C")
}
