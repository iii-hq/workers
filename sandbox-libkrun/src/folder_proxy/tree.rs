//! C: the node and handle tables and the per-op walk. D uses only this API.
//!
//! ```text
//! node 1 = TOP (synthetic)   node 2+j = root of folder j (permanent)
//! node n >= 2+K = (parent, name, folder, dev, ino), counted by LOOKUP
//!
//! walk(n): openat2(root_j, "a/b") -> parent; identity == record, else STALE
//!          openat2(parent, name)  -> object; identity == record, else STALE
//! ```
//!
//! A node's record stays while the worker holds a lookup of it or of a
//! child. A name the worker removed or renamed over keeps its node until
//! FORGET; its walk is then `errno::STALE`.
use super::sys::{self, Stat};
use iii_filesystem::tree_proto::{Attr, TOP, Time, errno};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub(super) type Errno = i32;
type Id = (u64, u64);

/// A folder of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Folder {
    pub(super) index: usize,
    pub(super) read_only: bool,
}

/// A node re-walked from its root: every component's identity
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

struct Root {
    fd: OwnedFd,
    folder: Folder,
    id: Id,
}

struct Node {
    parent: u64,
    name: Vec<u8>,
    folder: usize,
    id: Id,
    lookups: u64,
    children: u64,
}

#[derive(Default)]
struct Nodes {
    map: HashMap<u64, Node>,
    /// The node that each `(parent, name)` names now.
    names: HashMap<(u64, Vec<u8>), u64>,
}

struct Handle {
    node: u64,
    file: Arc<File>,
    id: Id,
}

struct Dir {
    node: u64,
    dir: Arc<Mutex<OwnedFd>>,
    id: Id,
}

pub(super) struct Tree {
    roots: Vec<Root>,
    root_ids: HashSet<Id>,
    reserved: HashSet<Id>,
    nodes: Mutex<Nodes>,
    next_node: AtomicU64,
    handles: Mutex<HashMap<u64, Handle>>,
    dirs: Mutex<HashMap<u64, Dir>>,
    next_handle: AtomicU64,
    max_nodes: usize,
}

/// The first node of folder 0's root.
const FIRST_ROOT: u64 = 2;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A walk that does not reach its recorded object.
fn stale(e: Errno) -> Errno {
    match e {
        libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::EXDEV => errno::STALE,
        e => e,
    }
}

fn time((sec, nsec): (i64, u32)) -> Time {
    Time { sec, nsec }
}

impl Tree {
    /// The run's folders in order: each pinned root (any directory fd) and
    /// whether it is read-only. `reserved` objects stay hidden at any depth.
    pub(super) fn new(
        roots: Vec<(OwnedFd, bool)>,
        reserved: HashSet<Id>,
        max_nodes: usize,
    ) -> Result<Self, Errno> {
        let roots = roots
            .into_iter()
            .enumerate()
            .map(|(index, (fd, read_only))| {
                let st = sys::stat(fd.as_fd())?;
                if !st.is_dir() {
                    return Err(libc::ENOTDIR);
                }
                Ok(Root {
                    fd,
                    folder: Folder { index, read_only },
                    id: st.id,
                })
            })
            .collect::<Result<Vec<_>, Errno>>()?;
        let first = FIRST_ROOT + roots.len() as u64;
        Ok(Self {
            root_ids: roots.iter().map(|r| r.id).collect(),
            roots,
            reserved,
            nodes: Mutex::default(),
            next_node: AtomicU64::new(first),
            handles: Mutex::default(),
            dirs: Mutex::default(),
            next_handle: AtomicU64::new(1),
            max_nodes,
        })
    }

    /// Whether `id` is the identity of a folder root (any folder).
    #[allow(dead_code)] // D: EBUSY on RENAME and RMDIR (rev 3.2).
    pub(super) fn is_root(&self, id: Id) -> bool {
        self.root_ids.contains(&id)
    }

    pub(super) fn folders(&self) -> usize {
        self.roots.len()
    }

    /// The node of folder `j`'s root.
    pub(super) fn root_node(&self, j: usize) -> Option<u64> {
        (j < self.roots.len()).then_some(FIRST_ROOT + j as u64)
    }

    fn root_of(&self, node: u64) -> Option<&Root> {
        let j = node.checked_sub(FIRST_ROOT)?;
        self.roots.get(usize::try_from(j).ok()?)
    }

    /// Re-walk `node` from its root.
    pub(super) fn walk(&self, node: u64) -> Result<Walked, Errno> {
        if node == TOP {
            return Err(errno::ROOT);
        }
        if let Some(root) = self.root_of(node) {
            return Ok(Walked {
                folder: root.folder,
                parent: None,
                name: Vec::new(),
                object: sys::dup(root.fd.as_fd())?,
            });
        }
        let (root, path, parent_id, name, id) = {
            let nodes = lock(&self.nodes);
            let record = nodes.map.get(&node).ok_or(errno::STALE)?;
            let root = &self.roots[record.folder];
            let mut names = Vec::new();
            let mut up = record.parent;
            let parent_id = match self.root_of(up) {
                Some(r) => r.id,
                None => nodes.map.get(&up).ok_or(errno::STALE)?.id,
            };
            while self.root_of(up).is_none() {
                let n = nodes.map.get(&up).ok_or(errno::STALE)?;
                names.push(n.name.as_slice());
                up = n.parent;
            }
            names.reverse();
            (
                root,
                names.join(&b'/'),
                parent_id,
                record.name.clone(),
                record.id,
            )
        };
        let parent = if path.is_empty() {
            sys::dup(root.fd.as_fd())?
        } else {
            let fd = sys::open(root.fd.as_fd(), &path, libc::O_PATH | libc::O_DIRECTORY, 0)
                .map_err(stale)?;
            if sys::stat(fd.as_fd())?.id != parent_id {
                return Err(errno::STALE);
            }
            fd
        };
        let object =
            sys::open(parent.as_fd(), &name, libc::O_PATH | libc::O_NOFOLLOW, 0).map_err(stale)?;
        if sys::stat(object.as_fd())?.id != id {
            return Err(errno::STALE);
        }
        Ok(Walked {
            folder: root.folder,
            parent: Some(parent),
            name,
            object,
        })
    }

    /// Re-walk directory `parent` and check `name` against the name policy
    /// (`check_name`). The returned fd is the parent (`O_PATH | O_DIRECTORY`).
    /// `TOP` is `errno::ROOT`.
    pub(super) fn walk_parent(&self, parent: u64, name: &[u8]) -> Result<(Folder, OwnedFd), Errno> {
        check_name(name)?;
        let w = self.walk(parent)?;
        if !sys::stat(w.object.as_fd())?.is_dir() {
            return Err(libc::ENOTDIR);
        }
        Ok((w.folder, w.object))
    }

    /// LOOKUP's admission of `name` in the directory `parent`, with no node
    /// recorded: `Some` = an admitted regular file or directory
    /// (`O_PATH | O_NOFOLLOW`); `None` = no such name; `errno::HIDDEN` = the
    /// name exists but is hidden (`.iii`, symlink, special file, inner
    /// mount, reserved identity).
    pub(super) fn admit(&self, parent: &OwnedFd, name: &[u8]) -> Result<Option<OwnedFd>, Errno> {
        if is_reserved_name(name) {
            return Err(errno::HIDDEN);
        }
        let fd = match sys::open(parent.as_fd(), name, libc::O_PATH | libc::O_NOFOLLOW, 0) {
            Ok(fd) => fd,
            Err(libc::ENOENT) => return Ok(None),
            // A mount (NO_XDEV) or a link in the way.
            Err(libc::EXDEV | libc::ELOOP) => return Err(errno::HIDDEN),
            Err(e) => return Err(e),
        };
        self.admitted(&sys::stat(fd.as_fd())?)?;
        Ok(Some(fd))
    }

    fn admitted(&self, st: &Stat) -> Result<(), Errno> {
        if !(st.is_file() || st.is_dir()) || st.mount_root || self.reserved.contains(&st.id) {
            return Err(errno::HIDDEN);
        }
        Ok(())
    }

    /// Record `name` under `parent` (after LOOKUP, CREATE, MKDIR) and count
    /// one lookup; `fd` is the object. Returns its attributes.
    pub(super) fn remember(&self, parent: u64, name: &[u8], fd: &OwnedFd) -> Result<Attr, Errno> {
        if parent == TOP {
            return Err(errno::ROOT);
        }
        let st = sys::stat(fd.as_fd())?;
        self.admitted(&st)?;
        let mut nodes = lock(&self.nodes);
        let folder = match self.root_of(parent) {
            Some(root) => root.folder,
            None => {
                let p = nodes.map.get(&parent).ok_or(errno::STALE)?;
                self.roots[p.folder].folder
            }
        };
        let key = (parent, name.to_vec());
        let known = nodes
            .names
            .get(&key)
            .copied()
            .filter(|n| nodes.map.get(n).is_some_and(|r| r.id == st.id));
        let node = match known {
            Some(n) => {
                let r = nodes.map.get_mut(&n).ok_or(errno::STALE)?;
                r.lookups = r.lookups.checked_add(1).ok_or(errno::NODES)?;
                n
            }
            None => {
                if nodes.map.len() >= self.max_nodes {
                    return Err(errno::NODES);
                }
                let n = self.next_node.fetch_add(1, Ordering::Relaxed);
                nodes.map.insert(
                    n,
                    Node {
                        parent,
                        name: name.to_vec(),
                        folder: folder.index,
                        id: st.id,
                        lookups: 1,
                        children: 0,
                    },
                );
                if let Some(p) = nodes.map.get_mut(&parent) {
                    p.children += 1;
                }
                // A former node of this name keeps its record until FORGET.
                nodes.names.insert(key, n);
                n
            }
        };
        Ok(self.policy(node, folder, &st))
    }

    /// FORGET: `count` fewer lookups. At 0, with no child recorded, the
    /// record goes. `TOP` and the roots are permanent.
    pub(super) fn forget(&self, node: u64, count: u64) {
        let mut nodes = lock(&self.nodes);
        let Some(r) = nodes.map.get_mut(&node) else {
            return;
        };
        r.lookups = r.lookups.saturating_sub(count);
        Self::collect(&mut nodes, node);
    }

    /// Drop `node` and then its ancestors while each is unused.
    fn collect(nodes: &mut Nodes, mut node: u64) {
        while let Some(r) = nodes.map.get(&node) {
            if r.lookups > 0 || r.children > 0 {
                return;
            }
            let r = nodes.map.remove(&node).expect("present");
            let key = (r.parent, r.name);
            if nodes.names.get(&key) == Some(&node) {
                nodes.names.remove(&key);
            }
            match nodes.map.get_mut(&key.0) {
                Some(p) => {
                    p.children -= 1;
                    node = key.0;
                }
                None => return,
            }
        }
    }

    /// After a successful rename: the node of `old` now is `new` (RENAME_EXCHANGE: both swap).
    pub(super) fn renamed(&self, old: (u64, &[u8]), new: (u64, &[u8]), exchange: bool) {
        let mut nodes = lock(&self.nodes);
        let old_key = (old.0, old.1.to_vec());
        let new_key = (new.0, new.1.to_vec());
        let a = nodes.names.remove(&old_key);
        let b = nodes.names.remove(&new_key);
        // Without EXCHANGE a replaced target keeps its record until FORGET.
        let moves = [(a, &new_key)]
            .into_iter()
            .chain(exchange.then_some((b, &old_key)));
        let mut emptied = Vec::new();
        for (node, to) in moves {
            let Some(node) = node else { continue };
            let Some(r) = nodes.map.get_mut(&node) else {
                continue;
            };
            let from = std::mem::replace(&mut r.parent, to.0);
            r.name = to.1.clone();
            nodes.names.insert(to.clone(), node);
            if from != to.0 {
                if let Some(p) = nodes.map.get_mut(&to.0) {
                    p.children += 1;
                }
                if let Some(p) = nodes.map.get_mut(&from) {
                    p.children -= 1;
                    emptied.push(from);
                }
            }
        }
        for node in emptied {
            Self::collect(&mut nodes, node);
        }
    }

    /// After a successful unlink or rmdir.
    pub(super) fn removed(&self, parent: u64, name: &[u8]) {
        lock(&self.nodes).names.remove(&(parent, name.to_vec()));
    }

    /// The policy's attributes of an object in `folder` (set-ID bits
    /// cleared; write bits cleared in a read-only folder).
    pub(super) fn attr(&self, node: u64, folder: Folder, fd: &OwnedFd) -> Result<Attr, Errno> {
        Ok(self.policy(node, folder, &sys::stat(fd.as_fd())?))
    }

    fn policy(&self, node: u64, folder: Folder, st: &Stat) -> Attr {
        let mut mode = st.mode & !(libc::S_ISUID | libc::S_ISGID);
        if folder.read_only {
            mode &= !0o222;
        }
        Attr {
            node,
            size: st.size,
            blocks: st.blocks,
            atime: time(st.atime),
            mtime: time(st.mtime),
            ctime: time(st.ctime),
            mode,
            nlink: st.nlink,
            blksize: st.blksize,
        }
    }

    /// A new handle for an open regular file of `node`.
    pub(super) fn open_handle(&self, node: u64, file: File, _writable: bool) -> Result<u64, Errno> {
        let id = sys::stat(file.as_fd())?.id;
        let h = self.next_handle.fetch_add(1, Ordering::Relaxed);
        lock(&self.handles).insert(
            h,
            Handle {
                node,
                file: Arc::new(file),
                id,
            },
        );
        Ok(h)
    }

    /// The file of `handle`, after re-walking its node and checking that the
    /// walk still names the file's identity (else `errno::STALE`).
    pub(super) fn handle(&self, handle: u64) -> Result<(Folder, Arc<File>), Errno> {
        let (node, file, id) = {
            let handles = lock(&self.handles);
            let h = handles.get(&handle).ok_or(libc::EBADF)?;
            (h.node, h.file.clone(), h.id)
        };
        let w = self.walk(node)?;
        if sys::stat(w.object.as_fd())?.id != id {
            return Err(errno::STALE);
        }
        Ok((w.folder, file))
    }

    /// RELEASE: the handle's file closes when no op still uses it.
    pub(super) fn release(&self, handle: u64) -> Result<(), Errno> {
        lock(&self.handles)
            .remove(&handle)
            .map(drop)
            .ok_or(libc::EBADF)
    }

    /// OPENDIR: `dir` is `node`'s directory, opened for reading. Its lock
    /// keeps the offset of one READDIR page at a time.
    pub(super) fn open_dir(&self, node: u64, dir: OwnedFd) -> Result<u64, Errno> {
        let id = sys::stat(dir.as_fd())?.id;
        let h = self.next_handle.fetch_add(1, Ordering::Relaxed);
        lock(&self.dirs).insert(
            h,
            Dir {
                node,
                dir: Arc::new(Mutex::new(dir)),
                id,
            },
        );
        Ok(h)
    }

    /// The directory of `handle` after the same re-walk as `handle`.
    pub(super) fn dir(&self, handle: u64) -> Result<(Folder, Arc<Mutex<OwnedFd>>), Errno> {
        let (node, dir, id) = {
            let dirs = lock(&self.dirs);
            let d = dirs.get(&handle).ok_or(libc::EBADF)?;
            (d.node, d.dir.clone(), d.id)
        };
        let w = self.walk(node)?;
        if sys::stat(w.object.as_fd())?.id != id {
            return Err(errno::STALE);
        }
        Ok((w.folder, dir))
    }

    pub(super) fn release_dir(&self, handle: u64) -> Result<(), Errno> {
        lock(&self.dirs)
            .remove(&handle)
            .map(drop)
            .ok_or(libc::EBADF)
    }

    /// The drain: every handle and directory closes.
    pub(super) fn close_all(&self) {
        lock(&self.handles).clear();
        lock(&self.dirs).clear();
    }

    #[cfg(test)]
    pub(super) fn recorded(&self) -> usize {
        lock(&self.nodes).map.len()
    }
}

/// `.iii` in any ASCII case, also with trailing `.` or ` `: vfat, exFAT and
/// CIFS drop those, so `.iii.` names the same folder there.
fn is_reserved_name(name: &[u8]) -> bool {
    let end = name
        .iter()
        .rposition(|&b| b != b'.' && b != b' ')
        .map_or(0, |i| i + 1);
    crate::cli::source_watcher::is_compose_state(&name[..end])
}

/// A reserved name (`is_reserved_name`): `errno::RESERVED` for a new name.
/// Lookups and listings hide it.
pub(super) fn check_name(name: &[u8]) -> Result<(), Errno> {
    if is_reserved_name(name) {
        Err(errno::RESERVED)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
