//! D: the writable folder's operations. Each re-walks with `Tree` and acts
//! through the parent fd (`openat2`, `mkdirat`, `unlinkat`, `renameat2`
//! with both parents). Refused: `.iii` names, symlinks, hard links, device
//! files and FIFOs (not in the protocol), and a write to a file with more
//! than one link (`errno::SHARED_FILE`). Set-user-ID and set-group-ID are
//! cleared on create, mkdir and setattr.
use super::tree::{Errno, Tree};
use iii_filesystem::tree_proto::{Reply, Time};

pub(super) fn create(
    _t: &Tree,
    _parent: u64,
    _name: &[u8],
    _mode: u32,
    _flags: u32,
) -> Result<Reply, Errno> {
    todo!("D")
}
pub(super) fn mkdir(_t: &Tree, _parent: u64, _name: &[u8], _mode: u32) -> Result<Reply, Errno> {
    todo!("D")
}
pub(super) fn write(_t: &Tree, _handle: u64, _offset: u64, _data: &[u8]) -> Result<Reply, Errno> {
    todo!("D")
}
#[allow(clippy::too_many_arguments)]
pub(super) fn setattr(
    _t: &Tree,
    _node: u64,
    _valid: u32,
    _mode: u32,
    _size: u64,
    _atime: Time,
    _mtime: Time,
) -> Result<Reply, Errno> {
    todo!("D")
}
pub(super) fn rename(
    _t: &Tree,
    _old: (u64, &[u8]),
    _new: (u64, &[u8]),
    _flags: u32,
) -> Result<Reply, Errno> {
    todo!("D")
}
pub(super) fn unlink(_t: &Tree, _parent: u64, _name: &[u8]) -> Result<Reply, Errno> {
    todo!("D")
}
pub(super) fn rmdir(_t: &Tree, _parent: u64, _name: &[u8]) -> Result<Reply, Errno> {
    todo!("D")
}
pub(super) fn fsync(_t: &Tree, _handle: u64, _datasync: bool) -> Result<Reply, Errno> {
    todo!("D")
}
