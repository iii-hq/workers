//! D: the writable folder's operations. Each re-walks with `Tree` and acts
//! through the parent fd (`openat2`, `mkdirat`, `unlinkat`, `renameat2`
//! with both parents; macOS: `sys::open`, `renameatx_np`), or on the walked
//! object itself (chmod, utimes).
//! Refused: `.iii` names, symlinks, hard links, device files and FIFOs (not
//! in the protocol), and a write or a SETATTR on a regular file with more
//! than one link (`errno::SHARED_FILE`): each would change the same file
//! outside the folder. Create and mkdir clear the set-ID bits they are
//! asked for (a new directory keeps a set-group-ID its parent passes on).
//! A setattr of a non-directory with set-user-ID, or set-group-ID with
//! group execute, is EPERM; one of a directory may keep or clear its own
//! bits, never add one (rev 3.5e).
//! Writes are write-through: the reply follows the host `pwrite`.
//! macOS (R8): a new name the volume folds to `.iii` is refused too
//! (`check_new_name`), and a create, mkdir or rename that still made `.iii`
//! is undone (`made_iii`): `errno::RESERVED`.
use super::sys::{self, Stat};
use super::tree::{Errno, Folder, Tree, Walked};
use iii_filesystem::tree_proto::{RENAME_EXCHANGE, RENAME_NOREPLACE, Reply, TOP, Time, errno, set};
use std::ffi::CString;
use std::fs::{File, Permissions};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{FileExt, PermissionsExt};

#[cfg(test)]
mod tests;

/// `__NR_fchmodat2` (Linux 6.6) on x86_64 and aarch64; `libc` lacks it on
/// aarch64.
#[cfg(target_os = "linux")]
const SYS_FCHMODAT2: libc::c_long = 452;
const SET_KNOWN: u32 =
    set::MODE | set::SIZE | set::ATIME | set::MTIME | set::ATIME_NOW | set::MTIME_NOW;
const SET_TIMES: u32 = set::ATIME | set::MTIME | set::ATIME_NOW | set::MTIME_NOW;
/// The open of an existing name: never a link, a terminal or a blocking
/// FIFO open.
const BY_NAME: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;

fn io(e: std::io::Error) -> Errno {
    e.raw_os_error().unwrap_or(libc::EIO)
}

fn check(r: libc::c_int) -> Result<(), Errno> {
    if r == 0 { Ok(()) } else { Err(sys::errno()) }
}

fn cname(name: &[u8]) -> Result<CString, Errno> {
    CString::new(name).map_err(|_| libc::EINVAL)
}

fn stat(fd: &impl AsFd) -> Result<Stat, Errno> {
    sys::stat(fd.as_fd())
}

fn writable(folder: Folder) -> Result<(), Errno> {
    if folder.read_only {
        return Err(errno::READ_ONLY);
    }
    Ok(())
}

fn unshared(st: &Stat) -> Result<(), Errno> {
    if st.is_file() && st.nlink > 1 {
        return Err(errno::SHARED_FILE);
    }
    Ok(())
}

/// `(writes, truncates)`. `O_RDONLY | O_TRUNC` truncates nothing: that
/// handle cannot write.
fn open_mode(flags: u32) -> Result<(bool, bool), Errno> {
    let access = flags & libc::O_ACCMODE as u32;
    if access == libc::O_ACCMODE as u32 {
        return Err(libc::EINVAL);
    }
    let writes = access != libc::O_RDONLY as u32;
    Ok((writes, writes && flags & libc::O_TRUNC as u32 != 0))
}

/// The access mode and `O_APPEND` of `flags`; nothing else reaches the host.
fn access(flags: u32) -> i32 {
    (flags & (libc::O_ACCMODE | libc::O_APPEND) as u32) as i32
}

/// A folder root, its own or another folder's (roots may overlap), cannot
/// be removed, moved or replaced.
fn not_root(t: &Tree, st: &Stat) -> Result<(), Errno> {
    if t.is_root(st.id) {
        return Err(errno::ROOT);
    }
    Ok(())
}

/// A name to act on (unlink, rmdir, rename source): `.iii` is hidden.
fn source(name: &[u8]) -> Result<(), Errno> {
    super::tree::check_name(name).map_err(|_| errno::HIDDEN)
}

/// C's OPEN calls this when it opened a regular file for write or with
/// `O_TRUNC` (never passed to the host open): the folder must be writable
/// and the file unshared; then `O_TRUNC` truncates.
pub(super) fn opened_for_write(folder: Folder, file: &File, flags: u32) -> Result<(), Errno> {
    let (writes, truncate) = open_mode(flags)?;
    if !writes && flags & libc::O_TRUNC as u32 == 0 {
        return Ok(());
    }
    writable(folder)?;
    unshared(&stat(file)?)?;
    if truncate {
        file.set_len(0).map_err(io)?;
    }
    Ok(())
}

/// Regular files only, `mode & 0o777`. A new name is made with
/// `O_CREAT | O_EXCL`, so that open never reaches an existing object; an
/// existing name opens only as a regular file LOOKUP admits (else
/// `errno::RESERVED`). `flags`: the access mode, `O_APPEND`, `O_TRUNC`,
/// `O_EXCL`.
pub(super) fn create(
    t: &Tree,
    parent: u64,
    name: &[u8],
    mode: u32,
    flags: u32,
) -> Result<Reply, Errno> {
    if parent == TOP {
        return Err(errno::READ_ONLY);
    }
    let (folder, dir) = t.walk_parent(parent, name)?;
    writable(folder)?;
    super::tree::check_new_name(&dir, name)?;
    let (writes, truncate) = open_mode(flags)?;
    // The same rule as OPEN: O_TRUNC counts as a write for the checks.
    let checked = writes || flags & libc::O_TRUNC as u32 != 0;
    let mode = mode & 0o777;
    // macOS: owner read and write until the mode is set, so an undo can
    // still open the new file (its mode is exactly `mode` after).
    #[cfg(target_os = "macos")]
    let first = mode | 0o600;
    #[cfg(not(target_os = "macos"))]
    let first = mode;
    let made = sys::open(
        dir.as_fd(),
        name,
        access(flags) | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
        first,
    );
    let (file, new) = match made {
        Ok(fd) => {
            let file = File::from(fd);
            // macOS (R8): no `.iii` made under another spelling.
            #[cfg(target_os = "macos")]
            undo_if_iii(t, &dir, name, &stat(&file)?, 0)?;
            // macOS: the inherited ACL goes first, before the mode.
            #[cfg(target_os = "macos")]
            if let Err(e) = sys::no_inherited_acl(file.as_fd()) {
                if let Ok(st) = stat(&file) {
                    undo_new(&dir, name, &st, 0);
                }
                return Err(e);
            }
            // Exactly the asked mode: the proxy's umask plays no part.
            if let Err(e) = file.set_permissions(Permissions::from_mode(mode)) {
                if let Ok(st) = stat(&file) {
                    undo_new(&dir, name, &st, 0);
                }
                return Err(io(e));
            }
            (file, true)
        }
        Err(libc::EEXIST) if flags & libc::O_EXCL as u32 == 0 => {
            let file = existing(t, &dir, name, access(flags), checked)?;
            if truncate {
                file.set_len(0).map_err(io)?;
            }
            (file, false)
        }
        Err(libc::EEXIST) => return Err(taken(t, &dir, name)),
        Err(e) => return Err(e),
    };
    let st = stat(&file)?;
    let undo = || {
        if new {
            undo_new(&dir, name, &st, 0);
        }
    };
    let fd = OwnedFd::from(file);
    let attr = t.remember(parent, name, &fd).inspect_err(|_| undo())?;
    match t.open_handle(attr.node, File::from(fd), writes) {
        Ok(handle) => Ok(Reply::Created(attr, handle)),
        Err(e) => {
            t.forget(attr.node, 1);
            undo();
            Err(e)
        }
    }
}

/// EEXIST for a new name: a hidden object there is `errno::RESERVED`.
fn taken(t: &Tree, dir: &OwnedFd, name: &[u8]) -> Errno {
    match t.admit(dir, name) {
        Err(errno::HIDDEN) => errno::RESERVED,
        _ => libc::EEXIST,
    }
}

/// An existing name for CREATE, as C's OPEN: LOOKUP's admission with
/// `O_PATH`, then an open by name and the same identity again. For a
/// write (`checked`), a shared file is refused before the host open.
fn existing(
    t: &Tree,
    dir: &OwnedFd,
    name: &[u8],
    access: i32,
    checked: bool,
) -> Result<File, Errno> {
    let probe = match t.admit(dir, name) {
        Ok(Some(probe)) => probe,
        Ok(None) => return Err(libc::ENOENT),
        Err(errno::HIDDEN) => return Err(errno::RESERVED),
        Err(e) => return Err(e),
    };
    let want = stat(&probe)?;
    if want.is_dir() {
        return Err(libc::EISDIR);
    }
    if checked {
        unshared(&want)?;
    }
    let file = File::from(sys::open(dir.as_fd(), name, access | BY_NAME, 0)?);
    let got = stat(&file)?;
    if got.id != want.id || !got.is_file() {
        return Err(errno::STALE);
    }
    if checked {
        unshared(&got)?;
    }
    blocking(&file)?;
    Ok(file)
}

/// Clear the `O_NONBLOCK` of an open by name.
fn blocking(file: &File) -> Result<(), Errno> {
    let fd = file.as_raw_fd();
    // SAFETY: a live descriptor; F_GETFL takes no argument.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(sys::errno());
    }
    // SAFETY: a live descriptor; F_SETFL takes an int.
    check(unsafe { libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) })
}

/// macOS (R8): when `.iii` in `dir` is now `made` (a fold the name rule did
/// not foresee), remove it: `errno::RESERVED`. `how` as `undo_new`.
///
/// Only an object this op made (`O_CREAT | O_EXCL`, `mkdirat`) comes here,
/// never one that was there: a `.iii` already there makes the create
/// `EEXIST`. The removal takes `name` only while it still names `made`, and
/// holds the write side of `moves`, so no RENAME or UNLINK of the guest
/// puts another object under `name` between the check and the unlink.
fn undo_if_iii(
    t: &Tree,
    dir: &OwnedFd,
    name: &[u8],
    made: &Stat,
    how: libc::c_int,
) -> Result<(), Errno> {
    #[cfg(target_os = "macos")]
    let _moving = t.hold_moves();
    #[cfg(target_os = "linux")]
    let _ = t;
    match super::tree::made_iii(dir, made.id) {
        Ok(false) => Ok(()),
        Ok(true) => {
            undo_new(dir, name, made, how);
            Err(errno::RESERVED)
        }
        Err(e) => {
            undo_new(dir, name, made, how);
            Err(e)
        }
    }
}

/// When this op's reply is an error, remove what it made, if the name still
/// names it. `how` is 0 or `AT_REMOVEDIR`.
fn undo_new(dir: &OwnedFd, name: &[u8], made: &Stat, how: libc::c_int) {
    let still =
        sys::open(dir.as_fd(), name, sys::O_PATH | libc::O_NOFOLLOW, 0).and_then(|fd| stat(&fd));
    if still.is_ok_and(|st| st.id == made.id)
        && let Ok(name) = cname(name)
    {
        // SAFETY: a live directory fd and a C string.
        unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), how) };
    }
}

/// `mode & 0o1777`: the asked set-ID bits go. A set-group-ID the host
/// gives the new directory from a set-group-ID parent stays: host
/// inheritance, not the worker's addition (rev 3.5d).
pub(super) fn mkdir(t: &Tree, parent: u64, name: &[u8], mode: u32) -> Result<Reply, Errno> {
    if parent == TOP {
        return Err(errno::READ_ONLY);
    }
    let (folder, dir) = t.walk_parent(parent, name)?;
    writable(folder)?;
    super::tree::check_new_name(&dir, name)?;
    let mode = mode & 0o1777;
    let c = cname(name)?;
    // `mode_t` is u16 on macOS; the mode is at most 0o1777.
    #[allow(clippy::unnecessary_cast)]
    let host_mode = mode as libc::mode_t;
    // macOS (R8): the probe below needs a permission (`sys/macos.rs`): made
    // with owner rwx, then the chmod below sets the asked mode.
    #[cfg(target_os = "macos")]
    let host_mode = host_mode | 0o700;
    // SAFETY: a live directory fd and a C string.
    if unsafe { libc::mkdirat(dir.as_raw_fd(), c.as_ptr(), host_mode) } != 0 {
        return Err(match sys::errno() {
            libc::EEXIST => taken(t, &dir, name),
            e => e,
        });
    }
    let flags = sys::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let made = sys::open(dir.as_fd(), name, flags, 0).and_then(|fd| Ok((stat(&fd)?, fd)));
    let (st, fd) = match made {
        Ok(made) => made,
        Err(e) => {
            // Not named again (EMFILE, a host race): the new directory goes
            // if it is still empty, before its mode could be set.
            // SAFETY: a live directory fd and a C string.
            unsafe { libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), libc::AT_REMOVEDIR) };
            return Err(e);
        }
    };
    undo_if_iii(t, &dir, name, &st, libc::AT_REMOVEDIR)?;
    let undo = || undo_new(&dir, name, &st, libc::AT_REMOVEDIR);
    // macOS: the inherited ACL goes first, before the mode.
    #[cfg(target_os = "macos")]
    sys::no_inherited_acl(fd.as_fd()).inspect_err(|_| undo())?;
    let inherited = st.mode & sys::mode::S_ISGID;
    // A chmod by a user outside the directory's group clears its
    // set-group-ID, so none when mkdir gave the mode (the proxy's umask is
    // 0; a default ACL on the parent can still make one needed).
    if st.mode & 0o7777 != mode | inherited {
        chmod(fd.as_fd(), mode | inherited).inspect_err(|_| undo())?;
    }
    let attr = t.remember(parent, name, &fd).inspect_err(|_| undo())?;
    Ok(Reply::Entry(attr))
}

/// One write, through to the host: the reply follows the `pwrite`.
pub(super) fn write(t: &Tree, handle: u64, offset: u64, data: &[u8]) -> Result<Reply, Errno> {
    let (folder, file) = t.handle(handle)?;
    writable(folder)?;
    unshared(&stat(&*file)?)?;
    match offset.checked_add(data.len() as u64) {
        Some(end) if end <= i64::MAX as u64 => (),
        _ => return Err(libc::EFBIG),
    }
    // macOS (R8): `pwrite` ignores O_APPEND there; Linux appends. An
    // append handle writes at the end, as on Linux.
    #[cfg(target_os = "macos")]
    let append = {
        // SAFETY: F_GETFL on a live descriptor.
        let fl = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        fl >= 0 && fl & libc::O_APPEND != 0
    };
    let mut done = 0;
    while done < data.len() {
        #[cfg(target_os = "macos")]
        let wrote = if append {
            std::io::Write::write(&mut &*file, &data[done..])
        } else {
            file.write_at(&data[done..], offset + done as u64)
        };
        #[cfg(target_os = "linux")]
        let wrote = file.write_at(&data[done..], offset + done as u64);
        match wrote {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => (),
            Err(e) if done == 0 => return Err(io(e)),
            Err(_) => break,
        }
    }
    Ok(Reply::Written(done as u32))
}

const SET_ID: u32 = sys::mode::S_ISUID | sys::mode::S_ISGID;

/// Rev 3.5e: a directory takes no new set-ID bit; any other object no mode
/// that grants one (`iii_filesystem::grants_set_id`, the exact files' rule
/// too: set-user-ID, or set-group-ID with group execute).
fn set_id_refused(st: &Stat, mode: u32) -> bool {
    if st.mode & sys::mode::S_IFMT == sys::mode::S_IFDIR {
        mode & SET_ID & !st.mode != 0
    } else {
        iii_filesystem::grants_set_id(mode)
    }
}

/// SIZE, MODE, then ATIME and MTIME (a truncation sets mtime; a chmod
/// could refuse the open for write). No owner or group. Any change to a
/// regular file with more than one link is `errno::SHARED_FILE`. Before any
/// change, a MODE is EPERM (rev 3.5e) when the object is not a directory
/// and the mode has set-user-ID, or set-group-ID with group execute (no
/// chmod can put back a bit a write just cleared), or when it adds a
/// set-ID bit a directory lacks now; a directory keeps or clears its own
/// as asked. The guest's SETATTR after a write to a set-ID file (its
/// set-user-ID cleared, a set-group-ID without group execute kept) passes.
/// `valid` 0 is a GETATTR.
#[allow(clippy::too_many_arguments)]
pub(super) fn setattr(
    t: &Tree,
    node: u64,
    valid: u32,
    mode: u32,
    size: u64,
    atime: Time,
    mtime: Time,
) -> Result<Reply, Errno> {
    if valid & !SET_KNOWN != 0 {
        return Err(libc::EINVAL);
    }
    if node == TOP {
        return Err(errno::READ_ONLY);
    }
    // A node the worker unlinked or renamed over, still open: its fd (the
    // view sends no handle). A truncate needs one opened for write.
    let target = match t.walk(node) {
        Ok(w) => Target::Walked(w),
        Err(errno::STALE) => {
            let (folder, fd) = t
                .detached(node, valid & set::SIZE != 0)?
                .ok_or(errno::STALE)?;
            Target::Detached(folder, fd)
        }
        Err(e) => return Err(e),
    };
    let (folder, fd) = target.parts();
    if valid != 0 {
        writable(folder)?;
        let st = stat(fd)?;
        unshared(&st)?;
        if valid & set::MODE != 0 && set_id_refused(&st, mode) {
            return Err(libc::EPERM);
        }
        if valid & set::SIZE != 0 {
            truncate(&target, &st, size)?;
        }
        if valid & set::MODE != 0 {
            chmod(fd.as_fd(), mode & 0o7777)?;
        }
        if valid & SET_TIMES != 0 {
            utimes(fd.as_fd(), valid, atime, mtime)?;
        }
    }
    Ok(Reply::Attr(t.attr(node, fd)?))
}

/// What SETATTR acts on: the walked node, or a detached fd of it.
enum Target {
    Walked(Walked),
    Detached(Folder, OwnedFd),
}

impl Target {
    fn parts(&self) -> (Folder, &OwnedFd) {
        match self {
            Self::Walked(w) => (w.folder, &w.object),
            Self::Detached(folder, fd) => (*folder, fd),
        }
    }
}

/// `ftruncate` of a walked file, opened for write by name and checked to
/// be the same unshared file; or of a detached fd opened for write.
fn truncate(target: &Target, st: &Stat, size: u64) -> Result<(), Errno> {
    if st.is_dir() {
        return Err(libc::EISDIR);
    }
    if !st.is_file() {
        return Err(libc::EINVAL);
    }
    if size > i64::MAX as u64 {
        return Err(libc::EFBIG);
    }
    let w = match target {
        Target::Walked(w) => w,
        Target::Detached(_, fd) => {
            return File::from(sys::dup(fd.as_fd())?).set_len(size).map_err(io);
        }
    };
    let parent = w.parent.as_ref().ok_or(libc::EISDIR)?;
    let file = File::from(sys::open(
        parent.as_fd(),
        &w.name,
        libc::O_WRONLY | BY_NAME,
        0,
    )?);
    let got = stat(&file)?;
    if got.id != st.id {
        return Err(errno::STALE);
    }
    unshared(&got)?;
    file.set_len(size).map_err(io)
}

/// chmod on the walked object: `fchmodat2(AT_EMPTY_PATH)`; on a kernel
/// without it (ENOSYS: before 6.6), chmod through `/proc/self/fd`.
#[cfg(target_os = "linux")]
fn chmod(object: BorrowedFd<'_>, mode: u32) -> Result<(), Errno> {
    // SAFETY: a live descriptor and an empty C string.
    let r = unsafe {
        libc::syscall(
            SYS_FCHMODAT2,
            object.as_raw_fd(),
            c"".as_ptr(),
            mode as libc::mode_t,
            libc::AT_EMPTY_PATH,
        )
    };
    if r == 0 {
        return Ok(());
    }
    match sys::errno() {
        libc::ENOSYS => chmod_proc(object, mode),
        e => Err(e),
    }
}

/// chmod on the walked object (macOS): `fchmod` of its probe fd.
#[cfg(target_os = "macos")]
fn chmod(object: BorrowedFd<'_>, mode: u32) -> Result<(), Errno> {
    // SAFETY: a live descriptor; fchmod takes a scalar mode.
    check(unsafe { libc::fchmod(object.as_raw_fd(), mode as libc::mode_t) })
}

/// The magic link names `object` itself, the identity the walk checked.
/// `fchmodat`, not `chmod(2)`: the proxy's seccomp filter has only the
/// former, and glibc's `chmod` is syscall `chmod` on x86_64.
#[cfg(target_os = "linux")]
fn chmod_proc(object: BorrowedFd<'_>, mode: u32) -> Result<(), Errno> {
    let path = cname(format!("/proc/self/fd/{}", object.as_raw_fd()).as_bytes())?;
    // SAFETY: a C string; fchmodat takes no flags here.
    let r = unsafe {
        libc::syscall(
            libc::SYS_fchmodat,
            libc::AT_FDCWD,
            path.as_ptr(),
            mode as libc::mode_t,
        )
    };
    if r == 0 { Ok(()) } else { Err(sys::errno()) }
}

/// utimes on the walked object (`utimensat(AT_EMPTY_PATH)`; macOS:
/// `futimens`).
fn utimes(object: BorrowedFd<'_>, valid: u32, atime: Time, mtime: Time) -> Result<(), Errno> {
    let spec = |now: u32, given: u32, t: Time| {
        let (tv_sec, tv_nsec) = if valid & now != 0 {
            (0, libc::UTIME_NOW)
        } else if valid & given != 0 {
            (t.sec, libc::c_long::from(t.nsec))
        } else {
            (0, libc::UTIME_OMIT)
        };
        libc::timespec { tv_sec, tv_nsec }
    };
    let times = [
        spec(set::ATIME_NOW, set::ATIME, atime),
        spec(set::MTIME_NOW, set::MTIME, mtime),
    ];
    // SAFETY: a live descriptor, an empty C string and two timespecs.
    #[cfg(target_os = "linux")]
    return check(unsafe {
        libc::utimensat(
            object.as_raw_fd(),
            c"".as_ptr(),
            times.as_ptr(),
            libc::AT_EMPTY_PATH,
        )
    });
    // SAFETY: a live descriptor and two timespecs.
    #[cfg(target_os = "macos")]
    return check(unsafe { libc::futimens(object.as_raw_fd(), times.as_ptr()) });
}

/// Both ends in one writable folder (else `errno::CROSS_FOLDER`); a hidden
/// source is `errno::HIDDEN`, a hidden or `.iii` target `errno::RESERVED`,
/// a folder root at either end `errno::ROOT`.
/// `flags`: `RENAME_NOREPLACE` or `RENAME_EXCHANGE` only.
pub(super) fn rename(
    t: &Tree,
    old: (u64, &[u8]),
    new: (u64, &[u8]),
    flags: u32,
) -> Result<Reply, Errno> {
    if flags & !(RENAME_NOREPLACE | RENAME_EXCHANGE) != 0
        || flags == RENAME_NOREPLACE | RENAME_EXCHANGE
    {
        return Err(libc::EINVAL);
    }
    if old.0 == TOP || new.0 == TOP {
        return Err(errno::ROOT);
    }
    source(old.1)?;
    let (from, old_dir) = t.walk_parent(old.0, old.1)?;
    let (to, new_dir) = t.walk_parent(new.0, new.1)?;
    if from.index != to.index {
        return Err(errno::CROSS_FOLDER);
    }
    writable(from)?;
    super::tree::check_new_name(&new_dir, new.1)?;
    let source = t.admit(&old_dir, old.1)?.ok_or(libc::ENOENT)?;
    not_root(t, &stat(&source)?)?;
    let exchange = flags & RENAME_EXCHANGE != 0;
    match t.admit(&new_dir, new.1) {
        Ok(None) if exchange => return Err(libc::ENOENT),
        Ok(None) => (),
        Ok(Some(target)) => not_root(t, &stat(&target)?)?,
        Err(errno::HIDDEN) => return Err(errno::RESERVED),
        Err(e) => return Err(e),
    }
    let (a, b) = (cname(old.1)?, cname(new.1)?);
    t.rename(old, new, exchange, || {
        // Under the tree's lock: the identities the rename acts on.
        let source = identity(&old_dir, old.1)?.ok_or(libc::ENOENT)?;
        let target = identity(&new_dir, new.1)?;
        rename_at((&old_dir, &a), (&new_dir, &b), flags)?;
        // macOS (R8): `.iii` now names a moved object (a fold the name rule
        // did not foresee): put it back.
        let made = super::tree::made_iii(&new_dir, source).and_then(|iii| {
            Ok(iii
                || exchange && target.map_or(Ok(false), |t| super::tree::made_iii(&old_dir, t))?)
        });
        // Not sure (the check failed): put it back too.
        let why = match made {
            Ok(false) => return Ok((source, target)),
            Ok(true) => errno::RESERVED,
            Err(e) => e,
        };
        let back = if exchange {
            RENAME_EXCHANGE
        } else {
            RENAME_NOREPLACE
        };
        match rename_at((&new_dir, &b), (&old_dir, &a), back) {
            Ok(()) => Err(why),
            // The name may stay: never an orderly answer.
            Err(_) => Err(libc::EIO),
        }
    })?;
    Ok(Reply::Empty)
}

/// One host rename of `a` in `from` to `b` in `to`; `flags`: TreeFs
/// `RENAME_NOREPLACE` or `RENAME_EXCHANGE` (Linux values).
#[cfg(target_os = "linux")]
fn rename_at(
    (from, a): (&OwnedFd, &CString),
    (to, b): (&OwnedFd, &CString),
    flags: u32,
) -> Result<(), Errno> {
    // The raw syscall: glibc's `renameat2` calls `renameat` for flags
    // 0, which the proxy's seccomp filter does not allow.
    // SAFETY: live directory fds, C strings and Linux RENAME_* flags.
    let r = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            from.as_raw_fd(),
            a.as_ptr(),
            to.as_raw_fd(),
            b.as_ptr(),
            flags,
        )
    };
    if r == 0 { Ok(()) } else { Err(sys::errno()) }
}

/// macOS: `renameatx_np`, `RENAME_NOREPLACE` as `RENAME_EXCL` and
/// `RENAME_EXCHANGE` as `RENAME_SWAP`.
#[cfg(target_os = "macos")]
fn rename_at(
    (from, a): (&OwnedFd, &CString),
    (to, b): (&OwnedFd, &CString),
    flags: u32,
) -> Result<(), Errno> {
    let mut host = 0;
    if flags & RENAME_NOREPLACE != 0 {
        host |= libc::RENAME_EXCL;
    }
    if flags & RENAME_EXCHANGE != 0 {
        host |= libc::RENAME_SWAP;
    }
    // SAFETY: live directory fds, C strings and Darwin RENAME_* flags.
    check(unsafe {
        libc::renameatx_np(
            from.as_raw_fd(),
            a.as_ptr(),
            to.as_raw_fd(),
            b.as_ptr(),
            host,
        )
    })
}

/// The identity of `name` in `dir` now; `None` if no such name.
fn identity(dir: &OwnedFd, name: &[u8]) -> Result<Option<(u64, u64)>, Errno> {
    match sys::open(dir.as_fd(), name, sys::O_PATH | libc::O_NOFOLLOW, 0) {
        Ok(fd) => Ok(Some(stat(&fd)?.id)),
        Err(libc::ENOENT) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Regular files only; a hidden name is `errno::HIDDEN`.
pub(super) fn unlink(t: &Tree, parent: u64, name: &[u8]) -> Result<Reply, Errno> {
    remove(t, parent, name, false)
}

/// Directories only; one that holds hidden entries stays (ENOTEMPTY).
pub(super) fn rmdir(t: &Tree, parent: u64, name: &[u8]) -> Result<Reply, Errno> {
    remove(t, parent, name, true)
}

fn remove(t: &Tree, parent: u64, name: &[u8], dir: bool) -> Result<Reply, Errno> {
    if parent == TOP {
        return Err(errno::ROOT);
    }
    source(name)?;
    let (folder, at) = t.walk_parent(parent, name)?;
    writable(folder)?;
    let object = stat(&t.admit(&at, name)?.ok_or(libc::ENOENT)?)?;
    not_root(t, &object)?;
    let how = match (object.is_dir(), dir) {
        (true, true) => libc::AT_REMOVEDIR,
        (false, false) => 0,
        (true, false) => return Err(libc::EISDIR),
        (false, true) => return Err(libc::ENOTDIR),
    };
    let c = cname(name)?;
    t.remove(parent, name, || {
        // Under the tree's lock: the identity the removal acts on.
        let id = identity(&at, name)?.ok_or(libc::ENOENT)?;
        // SAFETY: a live directory fd and a C string.
        check(unsafe { libc::unlinkat(at.as_raw_fd(), c.as_ptr(), how) })?;
        Ok(id)
    })?;
    Ok(Reply::Empty)
}

/// `fsync`/`fdatasync` on the handle; nothing to sync in a read-only folder.
pub(super) fn fsync(t: &Tree, handle: u64, datasync: bool) -> Result<Reply, Errno> {
    let (folder, file) = t.handle(handle)?;
    if !folder.read_only {
        if datasync {
            file.sync_data()
        } else {
            file.sync_all()
        }
        .map_err(io)?;
    }
    Ok(Reply::Empty)
}
