//! C: LOOKUP, FORGET, GETATTR, OPEN, READ, RELEASE, OPENDIR, READDIR,
//! RELEASEDIR, STATFS. Every op re-walks its node from the folder's root
//! (`Tree::walk`); a listing shows only what LOOKUP admits. macOS (R8): a
//! listing pages from a directory stream (`sys::DirFd`), and an entry the
//! proxy may not open (no permission) is not listed.
use super::sys;
use super::tree::{Errno, Folder, Tree};
use iii_filesystem::tree_proto::{
    Attr, DirEntry, MAX_DATA, MAX_DIR_PAGE, MAX_NAME, Reply, Statfs, TOP, VERSION, errno,
};
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::FileExt;

/// OPEN flags the protocol allows.
const OPEN_FLAGS: u32 = (libc::O_ACCMODE | libc::O_APPEND | libc::O_TRUNC) as u32;

fn top() -> Attr {
    Attr {
        node: TOP,
        mode: sys::mode::S_IFDIR | 0o555,
        nlink: 2,
        blksize: 4096,
        ..Attr::default()
    }
}

/// TOP's entry `"{j}"`: canonical decimal, below the folder count.
fn entry(t: &Tree, name: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(name).ok()?;
    let j: usize = text.parse().ok()?;
    (j.to_string() == text).then(|| t.root_node(j)).flatten()
}

pub(super) fn hello(t: &Tree, version: u32) -> Result<Reply, Errno> {
    if version != VERSION {
        return Err(libc::EPROTO);
    }
    Ok(Reply::Hello {
        folders: t.folders() as u64,
    })
}

pub(super) fn lookup(t: &Tree, parent: u64, name: &[u8]) -> Result<Reply, Errno> {
    if parent == TOP {
        let node = entry(t, name).ok_or(errno::HIDDEN)?;
        let w = t.walk(node)?;
        return Ok(Reply::Entry(t.attr(node, &w.object)?));
    }
    let w = t.walk(parent)?;
    let fd = t.admit(&w.object, name)?.ok_or(libc::ENOENT)?;
    Ok(Reply::Entry(t.remember(parent, name, &fd)?))
}

pub(super) fn getattr(t: &Tree, node: u64) -> Result<Reply, Errno> {
    if node == TOP {
        return Ok(Reply::Attr(top()));
    }
    match t.walk(node) {
        Ok(w) => Ok(Reply::Attr(t.attr(node, &w.object)?)),
        // Unlinked or renamed over by the worker, still open: its fd (the
        // view sends no handle).
        Err(errno::STALE) => {
            let (_, fd) = t.detached(node, false)?.ok_or(errno::STALE)?;
            Ok(Reply::Attr(t.attr(node, &fd)?))
        }
        Err(e) => Err(e),
    }
}

/// The file of `node` by its name in its parent, checked against the walk:
/// the same identity, a regular file. Never `O_TRUNC` on the host. For a
/// write, a read-only folder (EROFS) and a shared file (EPERM) are refused on
/// the `O_PATH` probe: the host file is never opened for write first.
fn open_file(t: &Tree, node: u64, flags: u32, writes: bool) -> Result<(Folder, File), Errno> {
    if node == TOP {
        return Err(libc::EISDIR);
    }
    let w = t.walk(node)?;
    let st = sys::stat(w.object.as_fd())?;
    if st.is_dir() {
        return Err(libc::EISDIR);
    }
    if !st.is_file() {
        return Err(errno::STALE);
    }
    if writes && w.folder.read_only {
        return Err(errno::READ_ONLY);
    }
    if writes && st.nlink > 1 {
        return Err(errno::SHARED_FILE);
    }
    let parent = w.parent.as_ref().ok_or(libc::EISDIR)?;
    let host = (flags as i32 & (libc::O_ACCMODE | libc::O_APPEND))
        | libc::O_NONBLOCK
        | libc::O_NOFOLLOW
        | libc::O_NOCTTY;
    let fd = sys::open(parent.as_fd(), &w.name, host, 0).map_err(|e| match e {
        libc::ENOENT | libc::ELOOP | libc::EXDEV | libc::ENOTDIR => errno::STALE,
        e => e,
    })?;
    let opened = sys::stat(fd.as_fd())?;
    if opened.id != st.id || !opened.is_file() {
        return Err(errno::STALE);
    }
    // SAFETY: F_SETFL on an owned descriptor.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, host & !libc::O_NONBLOCK) } < 0 {
        return Err(sys::errno());
    }
    Ok((w.folder, File::from(fd)))
}

/// Other bits than `OPEN_FLAGS` are ignored. A write or a truncate goes
/// through the RW part after the checks: EROFS in a read-only folder, EPERM
/// for a shared file, then the truncate.
pub(super) fn open(t: &Tree, node: u64, flags: u32) -> Result<Reply, Errno> {
    let flags = flags & OPEN_FLAGS;
    let access = flags as i32 & libc::O_ACCMODE;
    if access == libc::O_ACCMODE {
        return Err(libc::EINVAL);
    }
    // The checks of a write also hold for `O_RDONLY | O_TRUNC`; the handle
    // is writable only with write access.
    let writes = access != libc::O_RDONLY || flags as i32 & libc::O_TRUNC != 0;
    let (folder, file) = open_file(t, node, flags, writes)?;
    // Again after the open: the probe and the open are two calls.
    if writes {
        super::write::opened_for_write(folder, &file, flags)?;
    }
    let writable = access != libc::O_RDONLY;
    Ok(Reply::Handle(t.open_handle(node, file, writable)?))
}

pub(super) fn read(t: &Tree, handle: u64, offset: u64, size: u32) -> Result<Reply, Errno> {
    let (_, file) = t.handle(handle)?;
    // No host file reaches past i64::MAX: that is the end of the file.
    let room = (i64::MAX as u64).saturating_sub(offset);
    let mut data = vec![0; (size as usize).min(MAX_DATA).min(room as usize)];
    let mut done = 0;
    while done < data.len() {
        match file.read_at(&mut data[done..], offset.saturating_add(done as u64)) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.raw_os_error().unwrap_or(libc::EIO)),
        }
    }
    data.truncate(done);
    Ok(Reply::Data(data))
}

pub(super) fn release(t: &Tree, handle: u64) -> Result<Reply, Errno> {
    t.release(handle).map(|()| Reply::Empty)
}

pub(super) fn opendir(t: &Tree, node: u64) -> Result<Reply, Errno> {
    if node == TOP {
        // Lookup only: the folders are reached by number.
        return Err(libc::EACCES);
    }
    let w = t.walk(node)?;
    let st = sys::stat(w.object.as_fd())?;
    if !st.is_dir() {
        return Err(libc::ENOTDIR);
    }
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let dir = match &w.parent {
        Some(parent) => sys::open(parent.as_fd(), &w.name, flags, 0),
        None => sys::open(w.object.as_fd(), b".", flags, 0),
    }
    .map_err(|e| match e {
        libc::ENOENT | libc::ELOOP | libc::EXDEV | libc::ENOTDIR => errno::STALE,
        e => e,
    })?;
    if sys::stat(dir.as_fd())?.id != st.id {
        return Err(errno::STALE);
    }
    Ok(Reply::Handle(t.open_dir(node, dir)?))
}

/// The bytes of one entry in a `READDIR` reply.
fn encoded(name: &[u8]) -> usize {
    8 + 8 + 1 + 1 + name.len()
}

/// One `getdents64` batch of `dir`: `(d_ino, d_off, name)`. Empty = end.
#[cfg(target_os = "linux")]
fn batch(dir: &OwnedFd, buf: &mut [u8]) -> Result<Vec<(u64, u64, Vec<u8>)>, Errno> {
    // SAFETY: a writable buffer of the stated length.
    let n = unsafe {
        libc::syscall(
            libc::SYS_getdents64,
            dir.as_raw_fd(),
            buf.as_mut_ptr(),
            buf.len(),
        )
    };
    if n < 0 {
        return Err(sys::errno());
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at + 19 <= n as usize {
        let rec = &buf[at..n as usize];
        let ino = u64::from_ne_bytes(rec[0..8].try_into().unwrap());
        let off = u64::from_ne_bytes(rec[8..16].try_into().unwrap());
        let len = u16::from_ne_bytes(rec[16..18].try_into().unwrap()) as usize;
        if len < 19 || len > rec.len() {
            return Err(libc::EIO);
        }
        let name = &rec[19..len];
        let name = &name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())];
        out.push((ino, off, name.to_vec()));
        at += len;
    }
    Ok(out)
}

/// A page of what LOOKUP admits, from `cookie` (a `d_off`; 0 = the start),
/// at most `max` bytes. An empty page is the end.
#[cfg(target_os = "linux")]
pub(super) fn readdir(t: &Tree, handle: u64, cookie: u64, max: u32) -> Result<Reply, Errno> {
    let max = (max as usize).min(MAX_DIR_PAGE);
    if max < encoded(&[0; MAX_NAME]) {
        return Err(libc::EINVAL);
    }
    let (_, dir) = t.dir(handle)?;
    let dir = dir.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: lseek on an owned directory descriptor.
    if unsafe { libc::lseek(dir.as_raw_fd(), cookie as libc::off_t, libc::SEEK_SET) } < 0 {
        return Err(sys::errno());
    }
    let mut page = Vec::new();
    let mut used = 0;
    let mut buf = vec![0u8; 32 << 10];
    loop {
        let entries = batch(&dir, &mut buf)?;
        if entries.is_empty() {
            return Ok(Reply::Dir(page));
        }
        for listing in entries {
            let Some(entry) = listed(t, &dir, listing)? else {
                continue;
            };
            if used + encoded(&entry.name) > max {
                return Ok(Reply::Dir(page));
            }
            used += encoded(&entry.name);
            page.push(entry);
        }
    }
}

/// macOS: a page of what LOOKUP admits from the handle's stream
/// (`sys::DirFd`): cookie `n` resumes after its entry `n`. At most `max`
/// bytes; an empty page is the end.
#[cfg(target_os = "macos")]
pub(super) fn readdir(t: &Tree, handle: u64, cookie: u64, max: u32) -> Result<Reply, Errno> {
    let max = (max as usize).min(MAX_DIR_PAGE);
    if max < encoded(&[0; MAX_NAME]) {
        return Err(libc::EINVAL);
    }
    let (_, dir) = t.dir(handle)?;
    let mut dir = dir.lock().unwrap_or_else(|e| e.into_inner());
    // A removed directory: Linux's own answer (ENOENT); APFS's is ESTALE.
    let removed = |e| if e == libc::ESTALE { libc::ENOENT } else { e };
    dir.seek(cookie).map_err(removed)?;
    let mut page = Vec::new();
    let mut used = 0;
    while let Some((ino, name)) = dir.peek().map_err(removed)?.cloned() {
        let next = dir.pos() + 1;
        let Some(entry) = listed(t, &dir.fd, (ino, next, name))? else {
            dir.advance();
            continue;
        };
        if used + encoded(&entry.name) > max {
            break;
        }
        used += encoded(&entry.name);
        page.push(entry);
        dir.advance();
    }
    Ok(Reply::Dir(page))
}

/// One host entry `(d_ino, d_off, name)` as READDIR shows it. `None`: `.`,
/// `..`, a name over `MAX_NAME` bytes (the codec cannot send it), hidden,
/// or gone since the listing. macOS: also an entry the proxy may not open
/// (no `O_PATH`: `EACCES`); LOOKUP of it fails too.
fn listed(
    t: &Tree,
    dir: &OwnedFd,
    (ino, next, name): (u64, u64, Vec<u8>),
) -> Result<Option<DirEntry>, Errno> {
    if name == b"." || name == b".." || name.len() > MAX_NAME {
        return Ok(None);
    }
    let kind = match t.admit(dir, &name) {
        Ok(Some(fd)) if sys::stat(fd.as_fd())?.is_dir() => libc::DT_DIR,
        Ok(Some(_)) => libc::DT_REG,
        Ok(None) | Err(errno::HIDDEN) => return Ok(None),
        // No search or read permission for the probe: not listed.
        #[cfg(target_os = "macos")]
        Err(libc::EACCES) => return Ok(None),
        #[cfg(target_os = "macos")]
        Err(libc::EPERM) => return refused_entry(dir),
        Err(e) => return Err(e),
    };
    Ok(Some(DirEntry {
        ino: ino.max(1),
        next,
        kind,
        name,
    }))
}

/// macOS: `EPERM` on one entry. Privacy (TCC) or Full Disk Access keeps
/// that entry while its folder still passes Seatbelt: the entry is not
/// listed (its LOOKUP fails too). When the folder itself no longer passes
/// (a host rename of the root moved it out of its path rule), the listing
/// fails closed, as stale.
#[cfg(target_os = "macos")]
fn refused_entry(dir: &OwnedFd) -> Result<Option<DirEntry>, Errno> {
    match sys::open(dir.as_fd(), b".", libc::O_RDONLY | libc::O_DIRECTORY, 0) {
        Ok(_) => Ok(None),
        // A Seatbelt miss on the folder itself; any other error is its own.
        Err(libc::EPERM | libc::EACCES) => Err(errno::STALE),
        Err(e) => Err(e),
    }
}

pub(super) fn releasedir(t: &Tree, handle: u64) -> Result<Reply, Errno> {
    t.release_dir(handle).map(|()| Reply::Empty)
}

// The `statfs` field types differ between targets.
#[allow(clippy::unnecessary_cast)]
pub(super) fn statfs(t: &Tree, node: u64) -> Result<Reply, Errno> {
    let node = if node == TOP {
        t.root_node(0).ok_or(libc::ENOENT)?
    } else {
        node
    };
    let w = t.walk(node)?;
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: an owned descriptor and a writable output read only on success.
    if unsafe { libc::fstatfs(w.object.as_raw_fd(), s.as_mut_ptr()) } != 0 {
        return Err(sys::errno());
    }
    // SAFETY: fstatfs succeeded.
    let s = unsafe { s.assume_init() };
    #[cfg(target_os = "linux")]
    let (namelen, frsize) = (s.f_namelen as u32, s.f_frsize as u32);
    // macOS `statfs` has neither: APFS names are at most 255 bytes, and a
    // fragment is a block.
    #[cfg(target_os = "macos")]
    let (namelen, frsize) = (MAX_NAME as u32, s.f_bsize);
    Ok(Reply::Statfs(Statfs {
        blocks: s.f_blocks as u64,
        bfree: s.f_bfree as u64,
        bavail: s.f_bavail as u64,
        files: s.f_files as u64,
        ffree: s.f_ffree as u64,
        bsize: s.f_bsize as u32,
        namelen,
        frsize,
    }))
}

#[cfg(test)]
mod tests;
