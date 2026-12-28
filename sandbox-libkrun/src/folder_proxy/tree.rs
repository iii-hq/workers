//! C: the node and handle tables and the per-op walk. D uses only this API.
//!
//! ```text
//! node 1 = TOP (synthetic)   node 2+j = root of folder j (permanent)
//! node n >= 2+K = (parent, name, folder, dev, ino), counted by LOOKUP
//!
//! walk(n): openat2(root_j, "a/b") -> parent; identity == record, else STALE
//!          openat2(parent, name)  -> object; identity == record, else STALE
//! macOS:   openat(root_j, "a"), openat(a, "b") -> parent: each identity
//!          == its record, else STALE (`sys/macos.rs`), then the object
//! ```
//!
//! A node's record stays while the worker holds a lookup of it or of a
//! child. A name the worker removed or renamed over keeps its node until
//! FORGET; its walk is then `errno::STALE`, but its open handles stay
//! usable by fd (detached: no walk) once the object has no link left.
//! GETATTR and SETATTR of such a node use a detached fd (the view sends
//! no handle). The worker's own RENAME, UNLINK and RMDIR change the host
//! and the records under one lock that every walk also takes: a walk never
//! sees one without the other. A host move is still `errno::STALE` at the
//! next op.
use super::sys::{self, Stat};
use iii_filesystem::tree_proto::{Attr, TOP, Time, errno};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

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
    /// The parent directory (`sys::O_PATH | O_DIRECTORY`); `None` for a root.
    pub(super) parent: Option<OwnedFd>,
    /// The node's name in `parent`.
    pub(super) name: Vec<u8>,
    /// The node itself (`sys::O_PATH | O_NOFOLLOW`).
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
    folder: Folder,
    writable: bool,
    /// The worker removed or renamed over its last name: used by fd, no
    /// walk.
    detached: bool,
}

struct Dir {
    node: u64,
    dir: Arc<Mutex<sys::DirFd>>,
    id: Id,
    folder: Folder,
    detached: bool,
}

pub(super) struct Tree {
    roots: Vec<Root>,
    root_ids: HashSet<Id>,
    reserved: HashSet<Id>,
    nodes: Mutex<Nodes>,
    /// Read by every walk; written by the worker's host renames and
    /// removals with their record updates.
    moves: RwLock<()>,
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

fn read(m: &RwLock<()>) -> RwLockReadGuard<'_, ()> {
    m.read().unwrap_or_else(|e| e.into_inner())
}

fn write(m: &RwLock<()>) -> RwLockWriteGuard<'_, ()> {
    m.write().unwrap_or_else(|e| e.into_inner())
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
            moves: RwLock::default(),
            next_node: AtomicU64::new(first),
            handles: Mutex::default(),
            dirs: Mutex::default(),
            next_handle: AtomicU64::new(1),
            max_nodes,
        })
    }

    /// Whether `id` is the identity of a folder root (any folder).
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
        let _walks = read(&self.moves);
        self.walk_held(node)
    }

    /// `walk` for a caller that holds the read side of `moves`.
    fn walk_held(&self, node: u64) -> Result<Walked, Errno> {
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
        #[cfg(target_os = "linux")]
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
        #[cfg(target_os = "linux")]
        let parent = if path.is_empty() {
            sys::dup(root.fd.as_fd())?
        } else {
            let fd = sys::open(root.fd.as_fd(), &path, sys::O_PATH | libc::O_DIRECTORY, 0)
                .map_err(stale)?;
            if sys::stat(fd.as_fd())?.id != parent_id {
                return Err(errno::STALE);
            }
            fd
        };
        #[cfg(target_os = "macos")]
        let (root, parent, name, id) = {
            let (root, chain, name, id) = {
                let nodes = lock(&self.nodes);
                let record = nodes.map.get(&node).ok_or(errno::STALE)?;
                let mut chain = Vec::new();
                let mut up = record.parent;
                while self.root_of(up).is_none() {
                    let n = nodes.map.get(&up).ok_or(errno::STALE)?;
                    chain.push((n.name.clone(), n.id));
                    up = n.parent;
                }
                chain.reverse();
                let root = &self.roots[record.folder];
                (root, chain, record.name.clone(), record.id)
            };
            // One name at a time, each step's identity against its record.
            let mut parent = sys::dup(root.fd.as_fd())?;
            for (name, want) in &chain {
                let fd = sys::open(parent.as_fd(), name, sys::O_PATH | libc::O_DIRECTORY, 0)
                    .map_err(stale)?;
                if sys::stat(fd.as_fd())?.id != *want {
                    return Err(errno::STALE);
                }
                parent = fd;
            }
            (root, parent, name, id)
        };
        let object =
            sys::open(parent.as_fd(), &name, sys::O_PATH | libc::O_NOFOLLOW, 0).map_err(stale)?;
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
    /// (`sys::O_PATH | O_NOFOLLOW`); `None` = no such name; `errno::HIDDEN` =
    /// the name exists but is hidden (`.iii`, symlink, special file, inner
    /// mount, reserved identity). macOS: also the object `.iii` names in
    /// `parent`, under any spelling (`hidden_iii`).
    pub(super) fn admit(&self, parent: &OwnedFd, name: &[u8]) -> Result<Option<OwnedFd>, Errno> {
        if is_reserved_name(name) {
            return Err(errno::HIDDEN);
        }
        let fd = match sys::open(parent.as_fd(), name, sys::O_PATH | libc::O_NOFOLLOW, 0) {
            Ok(fd) => fd,
            Err(libc::ENOENT) => return Ok(None),
            // A mount (NO_XDEV) or a link in the way.
            Err(libc::EXDEV | libc::ELOOP) => return Err(errno::HIDDEN),
            Err(e) => return Err(e),
        };
        let st = sys::stat(fd.as_fd())?;
        self.admitted(&st)?;
        if hidden_iii(parent, name, st.id)? {
            return Err(errno::HIDDEN);
        }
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
        Ok(self.policy(node, &st))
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

    /// RENAME: `host` renames on the host and returns the identities it
    /// saw at both names just before (source, target if any); then the node
    /// of `old` is `new` (RENAME_EXCHANGE: both swap), with no walk between.
    /// The open handles of a replaced target are detached (`detach`). Two
    /// links of one file: the host changes nothing, nor do the records.
    pub(super) fn rename(
        &self,
        old: (u64, &[u8]),
        new: (u64, &[u8]),
        exchange: bool,
        host: impl FnOnce() -> Result<(Id, Option<Id>), Errno>,
    ) -> Result<(), Errno> {
        let _moving = write(&self.moves);
        let (source, target) = host()?;
        if !exchange && target == Some(source) {
            return Ok(());
        }
        self.renamed(old, new, exchange);
        if let (Some(id), false) = (target, exchange) {
            self.detach(id);
        }
        Ok(())
    }

    /// The write side of `moves`: no walk, RENAME or UNLINK runs while held.
    #[cfg(target_os = "macos")]
    pub(super) fn hold_moves(&self) -> RwLockWriteGuard<'_, ()> {
        write(&self.moves)
    }

    /// UNLINK or RMDIR: `host` removes `name` on the host and returns the
    /// identity it saw there just before; then the record goes, with no
    /// walk between. Its open handles are detached (`detach`).
    pub(super) fn remove(
        &self,
        parent: u64,
        name: &[u8],
        host: impl FnOnce() -> Result<Id, Errno>,
    ) -> Result<(), Errno> {
        let _moving = write(&self.moves);
        let id = host()?;
        self.removed(parent, name);
        self.detach(id);
        Ok(())
    }

    /// The handles and directories on the object `id`, through any of its
    /// nodes (links), stop walking if the object has no link left: they
    /// keep their fd. A file with another link (outside the folder,
    /// perhaps) keeps walking and is `errno::STALE`.
    fn detach(&self, id: Id) {
        let gone = |fd: BorrowedFd<'_>| sys::stat(fd).is_ok_and(|st| st.nlink == 0);
        for h in lock(&self.handles).values_mut() {
            if h.id == id && gone(h.file.as_fd()) {
                h.detached = true;
            }
        }
        // macOS (R8): APFS keeps a removed directory's nlink (2), but a
        // directory has one name only: removed by name, it is gone.
        #[cfg(target_os = "macos")]
        let gone = |_: BorrowedFd<'_>| true;
        for d in lock(&self.dirs).values_mut() {
            if d.id == id && gone(lock(&d.dir).as_fd()) {
                d.detached = true;
            }
        }
    }

    /// For GETATTR and SETATTR of a node whose walk is stale: the fd of one
    /// of its detached handles (`writable`: opened for write) or, without
    /// `writable`, directories. `None`: there is none.
    pub(super) fn detached(
        &self,
        node: u64,
        writable: bool,
    ) -> Result<Option<(Folder, OwnedFd)>, Errno> {
        let file = lock(&self.handles)
            .values()
            .find(|h| h.node == node && h.detached && (h.writable || !writable))
            .map(|h| (h.folder, h.file.clone()));
        if let Some((folder, file)) = file {
            return Ok(Some((folder, sys::dup(file.as_fd())?)));
        }
        if writable {
            return Ok(None);
        }
        let dir = lock(&self.dirs)
            .values()
            .find(|d| d.node == node && d.detached)
            .map(|d| (d.folder, d.dir.clone()));
        let Some((folder, dir)) = dir else {
            return Ok(None);
        };
        let fd = sys::dup(lock(&dir).as_fd())?;
        Ok(Some((folder, fd)))
    }

    /// After a host rename: the node of `old` now is `new` (RENAME_EXCHANGE:
    /// both swap). A replaced target keeps its record until FORGET.
    fn renamed(&self, old: (u64, &[u8]), new: (u64, &[u8]), exchange: bool) {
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

    /// After a host unlink or rmdir.
    fn removed(&self, parent: u64, name: &[u8]) {
        lock(&self.nodes).names.remove(&(parent, name.to_vec()));
    }

    /// The folder of a recorded node.
    fn folder_of(&self, node: u64) -> Result<Folder, Errno> {
        if let Some(root) = self.root_of(node) {
            return Ok(root.folder);
        }
        let nodes = lock(&self.nodes);
        let r = nodes.map.get(&node).ok_or(errno::STALE)?;
        Ok(self.roots[r.folder].folder)
    }

    /// The policy's attributes of an object: the host mode, set-ID and
    /// write bits too. A chmod of a directory can then send its set-ID bits
    /// back to keep them (rev 3.5; the view mounts are nosuid); a file keeps
    /// only a set-group-ID without group execute (rev 3.5e). A mode-checking
    /// kernel
    /// answers a write in a read-only folder with the mount's EROFS, not
    /// EACCES (rev 3.6b); the ro mount and the proxy refuse every write.
    pub(super) fn attr(&self, node: u64, fd: &OwnedFd) -> Result<Attr, Errno> {
        Ok(self.policy(node, &sys::stat(fd.as_fd())?))
    }

    fn policy(&self, node: u64, st: &Stat) -> Attr {
        Attr {
            node,
            size: st.size,
            blocks: st.blocks,
            atime: time(st.atime),
            mtime: time(st.mtime),
            ctime: time(st.ctime),
            mode: st.mode,
            nlink: st.nlink,
            blksize: st.blksize,
        }
    }

    /// A new handle for an open regular file of `node`.
    pub(super) fn open_handle(&self, node: u64, file: File, writable: bool) -> Result<u64, Errno> {
        let id = sys::stat(file.as_fd())?.id;
        let folder = self.folder_of(node)?;
        let h = self.next_handle.fetch_add(1, Ordering::Relaxed);
        lock(&self.handles).insert(
            h,
            Handle {
                node,
                file: Arc::new(file),
                id,
                folder,
                writable,
                detached: false,
            },
        );
        Ok(h)
    }

    /// The file of `handle`, after re-walking its node and checking that the
    /// walk still names the file's identity (else `errno::STALE`). A
    /// detached handle is its file, with no walk.
    pub(super) fn handle(&self, handle: u64) -> Result<(Folder, Arc<File>), Errno> {
        let _walks = read(&self.moves);
        let (node, file, id, folder, detached) = {
            let handles = lock(&self.handles);
            let h = handles.get(&handle).ok_or(libc::EBADF)?;
            (h.node, h.file.clone(), h.id, h.folder, h.detached)
        };
        if detached {
            return Ok((folder, file));
        }
        self.walked(node, id)?;
        Ok((folder, file))
    }

    /// `node` re-walked (the read side of `moves` held) still names `id`.
    fn walked(&self, node: u64, id: Id) -> Result<(), Errno> {
        let w = self.walk_held(node)?;
        if sys::stat(w.object.as_fd())?.id != id {
            return Err(errno::STALE);
        }
        Ok(())
    }

    /// RELEASE: the handle's file closes when no op still uses it.
    pub(super) fn release(&self, handle: u64) -> Result<(), Errno> {
        lock(&self.handles)
            .remove(&handle)
            .map(drop)
            .ok_or(libc::EBADF)
    }

    /// OPENDIR: `dir` is `node`'s directory, opened for reading. Its lock
    /// keeps the offset (macOS: the listing) of one READDIR page at a time.
    pub(super) fn open_dir(&self, node: u64, dir: OwnedFd) -> Result<u64, Errno> {
        let id = sys::stat(dir.as_fd())?.id;
        let folder = self.folder_of(node)?;
        let h = self.next_handle.fetch_add(1, Ordering::Relaxed);
        lock(&self.dirs).insert(
            h,
            Dir {
                node,
                dir: Arc::new(Mutex::new(sys::dir_fd(dir))),
                id,
                folder,
                detached: false,
            },
        );
        Ok(h)
    }

    /// The directory of `handle` after the same re-walk as `handle`.
    pub(super) fn dir(&self, handle: u64) -> Result<(Folder, Arc<Mutex<sys::DirFd>>), Errno> {
        let _walks = read(&self.moves);
        let (node, dir, id, folder, detached) = {
            let dirs = lock(&self.dirs);
            let d = dirs.get(&handle).ok_or(libc::EBADF)?;
            (d.node, d.dir.clone(), d.id, d.folder, d.detached)
        };
        if !detached {
            self.walked(node, id)?;
        }
        Ok((folder, dir))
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

/// An error of the sealed platform rules as an errno (fail closed: `EIO`).
#[cfg(target_os = "macos")]
fn os(e: std::io::Error) -> Errno {
    e.raw_os_error().unwrap_or(libc::EIO)
}

/// P10 on read (R8). macOS: the entry `name` of `dir` with identity `id`
/// is the object that `.iii` names there, under any spelling (APFS folds
/// case; `platform::hidden_iii`). Linux: the name rule is the whole rule.
#[cfg(target_os = "macos")]
fn hidden_iii(dir: &OwnedFd, name: &[u8], id: Id) -> Result<bool, Errno> {
    crate::sealed::platform::hidden_iii(dir.as_fd(), name, id).map_err(os)
}

#[cfg(target_os = "linux")]
fn hidden_iii(_: &OwnedFd, _: &[u8], _: Id) -> Result<bool, Errno> {
    Ok(false)
}

/// P10 for a new name (CREATE, MKDIR, RENAME target), after `check_name`
/// and the walk of its directory `dir` (R8). macOS: a name the volume
/// folds to `.iii` (`platform::iii_alias`) is `errno::RESERVED`. Linux: the
/// name rule is the whole rule.
#[cfg(target_os = "macos")]
pub(super) fn check_new_name(dir: &OwnedFd, name: &[u8]) -> Result<(), Errno> {
    if crate::sealed::platform::iii_alias(dir.as_fd(), name).map_err(os)? {
        return Err(errno::RESERVED);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn check_new_name(_: &OwnedFd, _: &[u8]) -> Result<(), Errno> {
    Ok(())
}

/// P10 after a create, mkdir or rename into `dir` (R8). macOS: whether
/// `.iii` there is now `made` (a fold the name rule did not foresee); the
/// caller undoes its change and answers `errno::RESERVED`. Linux: never.
#[cfg(target_os = "macos")]
pub(super) fn made_iii(dir: &OwnedFd, made: Id) -> Result<bool, Errno> {
    crate::sealed::platform::is_iii_object(dir.as_fd(), made).map_err(os)
}

#[cfg(target_os = "linux")]
pub(super) fn made_iii(_: &OwnedFd, _: Id) -> Result<bool, Errno> {
    Ok(false)
}

#[cfg(test)]
mod tests;
