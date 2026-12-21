// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent C1. The file rules of a sealed grant on macOS (design
//! section 3.4): local APFS only (P9), the ACL rule (P17), the privacy (TCC)
//! probe, and `.iii` by identity on a case-insensitive volume (P10).

use crate::sealed::mounts::ObjectIdentity;
use std::ffi::{CStr, OsStr};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

fn statfs(fd: BorrowedFd<'_>) -> io::Result<libc::statfs> {
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: a live descriptor and a writable statfs buffer.
    if unsafe { libc::fstatfs(fd.as_raw_fd(), fs.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstatfs succeeded.
    Ok(unsafe { fs.assume_init() })
}

fn fstat(fd: BorrowedFd<'_>) -> io::Result<libc::stat> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: a live descriptor and a writable stat buffer.
    if unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstat succeeded.
    Ok(unsafe { st.assume_init() })
}

// ---------------------------------------------------------------------------
// P9: a local APFS volume only
// ---------------------------------------------------------------------------

/// `fstatfs`: `f_fstypename == "apfs"` and `MNT_LOCAL`, else
/// `Some(f_fstypename)`. APFS has exact inode numbers and link counts and no
/// short names; its only aliases are case and Unicode normalization, which
/// the `.iii` rule below covers. Every other type is refused, read-only
/// grants too: `hfs` (an older fold table, folder hard links), `exfat`,
/// `msdos`, `smbfs`, `nfs` (FUSE-T too), `afpfs`, `webdav`, `macfuse`,
/// `osxfuse`, `lifs` (FSKit), ...
pub(in crate::sealed::platform) fn fs_refusal(fd: BorrowedFd<'_>) -> io::Result<Option<String>> {
    let fs = statfs(fd)?;
    // SAFETY: the kernel ends `f_fstypename` with a NUL inside its 16 bytes.
    let kind = unsafe { CStr::from_ptr(fs.f_fstypename.as_ptr()) };
    Ok(local_apfs_refusal(&kind.to_string_lossy(), fs.f_flags))
}

fn local_apfs_refusal(kind: &str, flags: u32) -> Option<String> {
    let local = flags & libc::MNT_LOCAL as u32 != 0;
    match kind {
        "apfs" if local => None,
        "apfs" => Some("apfs (not a local volume)".into()),
        "" => Some("a file system without a name".into()),
        kind => Some(kind.into()),
    }
}

// ---------------------------------------------------------------------------
// P17: no access control list lets another user write
// ---------------------------------------------------------------------------

#[allow(non_camel_case_types)]
type acl_t = *mut libc::c_void;
#[allow(non_camel_case_types)]
type acl_entry_t = *mut libc::c_void;
#[allow(non_camel_case_types)]
type acl_permset_t = *mut libc::c_void;

// <sys/acl.h>
const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;
const ACL_FIRST_ENTRY: libc::c_int = 0;
const ACL_NEXT_ENTRY: libc::c_int = -1;
const ACL_EXTENDED_ALLOW: libc::c_int = 1;
const ACL_EXTENDED_DENY: libc::c_int = 2;
/// The kernel's limit on entries in one list (`KAUTH_ACL_MAX_ENTRIES`).
const ACL_MAX_ENTRIES: usize = 128;

/// The write class of `acl_perm_t` (`<sys/acl.h>`, the `kauth` bits): write
/// data or add a file, delete, append or add a folder, delete a child, write
/// attributes, write extended attributes, write security, change owner.
const WRITE_CLASS: [libc::c_int; 8] = [
    1 << 2,
    1 << 4,
    1 << 5,
    1 << 6,
    1 << 8,
    1 << 10,
    1 << 12,
    1 << 13,
];

// libSystem (`acl(3)`, `mbr_uid_to_uuid(3)`); the `libc` crate has no
// bindings for them.
unsafe extern "C" {
    fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> acl_t;
    fn acl_get_entry(acl: acl_t, entry_id: libc::c_int, entry: *mut acl_entry_t) -> libc::c_int;
    fn acl_get_tag_type(entry: acl_entry_t, tag: *mut libc::c_int) -> libc::c_int;
    fn acl_get_permset(entry: acl_entry_t, permset: *mut acl_permset_t) -> libc::c_int;
    fn acl_get_perm_np(permset: acl_permset_t, perm: libc::c_int) -> libc::c_int;
    fn acl_get_qualifier(entry: acl_entry_t) -> *mut libc::c_void;
    fn acl_free(object: *mut libc::c_void) -> libc::c_int;
    fn mbr_uid_to_uuid(uid: libc::uid_t, uuid: *mut u8) -> libc::c_int;
}

/// Frees one object that `acl_get_fd_np` or `acl_get_qualifier` returned.
struct AclObject(*mut libc::c_void);
impl Drop for AclObject {
    fn drop(&mut self) {
        // SAFETY: an object of the acl API that nothing else frees.
        unsafe { acl_free(self.0) };
    }
}

/// `acl_get_fd_np(ACL_TYPE_EXTENDED)`: an allow entry that gives a
/// write-class right (`WRITE_CLASS`) to anyone but the object's owner (a
/// user other than its owner, or any group, `everyone` too). Deny entries
/// pass (macOS sets "everyone deny delete" on `~/Documents`). An entry that
/// only children inherit counts too: what the worker or the adapter makes
/// there would inherit it. A file system without lists (`ENOTSUP`) has none.
pub(in crate::sealed::platform) fn others_may_write_acl(fd: BorrowedFd<'_>) -> io::Result<bool> {
    let owner = fstat(fd)?.st_uid;
    let mut owner_uuid = [0u8; 16];
    // SAFETY: a scalar and a writable 16-byte `uuid_t`.
    let rc = unsafe { mbr_uid_to_uuid(owner, owner_uuid.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc));
    }
    // SAFETY: a live descriptor; the result is checked before use.
    let acl = unsafe { acl_get_fd_np(fd.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let e = io::Error::last_os_error();
        return match e.raw_os_error() {
            Some(libc::ENOENT | libc::ENOTSUP | libc::EOPNOTSUPP) => Ok(false),
            _ => Err(e),
        };
    }
    let acl = AclObject(acl);
    let last = io::Error::last_os_error;
    let mut which = ACL_FIRST_ENTRY;
    for _ in 0..=ACL_MAX_ENTRIES {
        let mut entry: acl_entry_t = std::ptr::null_mut();
        // SAFETY: a live list and a writable entry pointer.
        if unsafe { acl_get_entry(acl.0, which, &mut entry) } != 0 {
            let e = last();
            // EINVAL: no more entries.
            return if e.raw_os_error() == Some(libc::EINVAL) {
                Ok(false)
            } else {
                Err(e)
            };
        }
        which = ACL_NEXT_ENTRY;
        let mut tag = 0;
        // SAFETY: an entry of the live list and a writable tag.
        if unsafe { acl_get_tag_type(entry, &mut tag) } != 0 {
            return Err(last());
        }
        if tag == ACL_EXTENDED_DENY {
            continue;
        }
        let mut perms: acl_permset_t = std::ptr::null_mut();
        // SAFETY: an entry of the live list and a writable pointer.
        if unsafe { acl_get_permset(entry, &mut perms) } != 0 {
            return Err(last());
        }
        let mut writes = false;
        for perm in WRITE_CLASS {
            // SAFETY: the entry's own permission set.
            match unsafe { acl_get_perm_np(perms, perm) } {
                0 => {}
                1 => writes = true,
                _ => return Err(last()),
            }
        }
        if !writes {
            continue;
        }
        // Any other tag than allow, with a write right, fails closed.
        if tag != ACL_EXTENDED_ALLOW {
            return Ok(true);
        }
        // SAFETY: an entry of the live list; the copy is freed below.
        let who = unsafe { acl_get_qualifier(entry) };
        if who.is_null() {
            return Ok(true);
        }
        let who = AclObject(who);
        // SAFETY: an extended entry's qualifier is a 16-byte `guid_t`.
        let uuid = unsafe { *(who.0 as *const [u8; 16]) };
        if uuid != owner_uuid {
            return Ok(true);
        }
    }
    Err(io::Error::other(
        "an access control list with too many entries",
    ))
}

// ---------------------------------------------------------------------------
// Privacy (TCC)
// ---------------------------------------------------------------------------

/// How long the privacy probe waits. A grant that macOS lets this process
/// read answers in milliseconds; one it keeps answers `EPERM` at once when
/// no prompt can show (ssh, no screen). A grant behind a prompt does not
/// answer: it is refused when this time is over.
const PRIVACY_PROBE: Duration = Duration::from_secs(2);
/// Probes that still wait (a prompt nobody answers). Past this many, a
/// grant is refused without a new probe: the waiting threads stay bounded.
const PRIVACY_PENDING: usize = 8;
static PENDING: AtomicUsize = AtomicUsize::new(0);

/// What the probe of one grant found.
#[derive(Debug, PartialEq, Eq)]
enum Access {
    Granted,
    /// `EPERM`: macOS privacy keeps the path from this process.
    Denied,
    /// No answer in `PRIVACY_PROBE` (a prompt waits).
    NoAnswer,
    /// `PRIVACY_PENDING` earlier probes still wait: no new one starts.
    Busy,
    /// Any other result (a missing path, a link, a special file): the
    /// admission refuses it with its own reason.
    Other,
}

/// Probes `path` on a thread of its own with a deadline: the caller never
/// waits for a privacy prompt longer than `PRIVACY_PROBE`. `Some` is the
/// S305 text, which names the protected folder class and the remedy.
/// A grant that holds a protected folder of the account (a grant of the
/// home, for example) probes that folder too: the folder proxy reads in it
/// later, and must never meet a prompt there.
///
/// A path the admission refuses anyway (not absolute, a `.`, `..` or `.iii`
/// part, under `/dev` or on `devfs`) is never probed: an open of
/// `/dev/fd/N` would act on this process's own descriptor.
pub(in crate::sealed::platform) fn privacy_refusal(path: &Path) -> io::Result<Option<String>> {
    if !probe_allowed(path)? {
        return Ok(None);
    }
    let mut paths = vec![path.to_path_buf()];
    if let Some(home) = account_home() {
        match protected_below(path, &resolved_home(&home)) {
            Ok(below) => paths.extend(below),
            Err(folder) => return Ok(Some(app_data_text(&folder))),
        }
    }
    for path in paths {
        let text = match probe(path.clone(), PRIVACY_PROBE, touch)? {
            Access::Granted | Access::Other => continue,
            Access::Denied => protected_text(&path, None),
            Access::NoAnswer => protected_text(&path, Some(PRIVACY_PROBE)),
            Access::Busy => format!(
                "the privacy check of {PRIVACY_PENDING} earlier grants has no answer yet (a \
                 privacy prompt, or a volume that does not answer): answer or close the \
                 prompt, or unmount the volume, then start again"
            ),
        };
        return Ok(Some(text));
    }
    Ok(None)
}

/// The admission's own path rule (`plain_names`), before any probe: an
/// absolute path of plain names, no `.iii` part, not under `/dev`, and its
/// folder on no `devfs` or `fdesc` (a link to `/dev` on the way). A folder
/// that is not there needs no probe (admission refuses it); any other
/// `statfs` error is the check's error, never a pass.
fn probe_allowed(path: &Path) -> io::Result<bool> {
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Ok(false);
    }
    let mut names = 0;
    for part in parts {
        match part {
            Component::Normal(name) if !iii_name(name.as_bytes()) => names += 1,
            _ => return Ok(false),
        }
        if names == 1 && part.as_os_str() == "dev" {
            return Ok(false);
        }
    }
    let Some(folder) = path.parent().filter(|_| names > 0) else {
        return Ok(false);
    };
    let Ok(folder) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
        return Ok(false);
    };
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: a C string and a writable statfs buffer read only on success.
    if unsafe { libc::statfs(folder.as_ptr(), fs.as_mut_ptr()) } != 0 {
        let err = io::Error::last_os_error();
        return match err.raw_os_error() {
            Some(libc::ENOENT | libc::ENOTDIR) => Ok(false),
            _ => Err(err),
        };
    }
    // SAFETY: statfs succeeded; the kernel ends the name with a NUL.
    let kind = unsafe { CStr::from_ptr(fs.assume_init_ref().f_fstypename.as_ptr()) };
    Ok(!matches!(kind.to_bytes(), b"devfs" | b"fdesc"))
}

/// Where a protected folder of the account is, under its home.
const PROTECTED: [&str; 12] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Library/Mobile Documents",
    "Library/CloudStorage",
    // Full Disk Access class: `EPERM` at once, no prompt.
    "Library/Mail",
    "Library/Messages",
    "Library/Safari",
    "Library/Calendars",
    "Library/Application Support/AddressBook",
    "Library/Application Support/com.apple.TCC",
    "Pictures/Photos Library.photoslibrary",
];
/// Folders whose own listing is open, but whose children (one per app or
/// app group) macOS guards as other apps' data (macOS 14+), each with its
/// own prompt: no probe can stand for all of them, so a grant that holds one
/// is refused. A grant inside one is probed itself.
const APP_DATA: [&str; 2] = ["Library/Containers", "Library/Group Containers"];

/// The protected folders of the account at or under `path`, by identity:
/// `/users/x` and `/System/Volumes/Data/Users/x` hold `~/Documents` as
/// `/Users/x` does. A folder is held when `path` is it or a folder on its
/// `..` chain; a chain that cannot be read counts as held. Only existing
/// folders count; their own metadata, and their parent's (never a protected
/// folder), need no privacy right. `Err` names an `APP_DATA` folder the
/// grant holds. A grant under a protected folder is the probe of the grant
/// itself: macOS guards the object, whatever its spelling.
fn protected_below(path: &Path, home: &Path) -> Result<Vec<PathBuf>, PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let Ok(grant) = std::fs::symlink_metadata(path) else {
        return Ok(Vec::new());
    };
    if !grant.is_dir() {
        return Ok(Vec::new());
    }
    let grant = (grant.dev(), grant.ino());
    let mut found = Vec::new();
    for rel in PROTECTED.iter().chain(&APP_DATA).copied() {
        let folder = home.join(rel);
        let Ok(meta) = std::fs::symlink_metadata(&folder) else {
            continue;
        };
        let id = (meta.dev(), meta.ino());
        let held = id == grant
            || folder
                .parent()
                .is_some_and(|up| lineage(up).map_or(true, |chain| chain.contains(&grant)));
        if !meta.is_dir() || !held {
            continue;
        }
        if APP_DATA.contains(&rel) {
            return Err(folder);
        }
        if id != grant {
            // The grant itself: its own probe covers it.
            found.push(folder);
        }
    }
    Ok(found)
}

/// `home` with its links resolved (a home may be `/Users/x ->
/// /Volumes/Homes/x`), so the `..` walk of its folders, which never
/// follows a link, can run; as given when it cannot be resolved.
fn resolved_home(home: &Path) -> PathBuf {
    home.canonicalize().unwrap_or_else(|_| home.to_path_buf())
}

/// The refusal of a grant that holds other apps' data.
fn app_data_text(folder: &Path) -> String {
    format!(
        "the grant holds {}, where macOS protects (TCC) the data of each other app with its \
         own privacy prompt: grant a folder that does not hold it",
        folder.display()
    )
}

/// `dir` and every folder on its `..` chain to `/`, by identity. Opened
/// for search only, never through a link.
fn lineage(dir: &Path) -> io::Result<Vec<ObjectIdentity>> {
    use nix::fcntl::{OFlag, open, openat};
    use nix::sys::stat::Mode;
    let flags = OFlag::from_bits_retain(libc::O_SEARCH | libc::O_NOFOLLOW_ANY) | OFlag::O_CLOEXEC;
    let mut here = open(dir, flags, Mode::empty())?;
    let id = |fd: &std::os::fd::OwnedFd| fstat(fd.as_fd()).map(|st| (st.st_dev as u64, st.st_ino));
    let mut chain = vec![id(&here)?];
    // A path holds at most PATH_MAX / 2 parts.
    for _ in 0..libc::PATH_MAX / 2 {
        let up = openat(&here, "..", flags, Mode::empty())?;
        let up_id = id(&up)?;
        if chain.last() == Some(&up_id) {
            return Ok(chain);
        }
        chain.push(up_id);
        here = up;
    }
    Err(io::Error::other("no top folder above the folder"))
}

/// `access` on a thread of its own; `NoAnswer` when it does not end in
/// `deadline` (the thread then ends whenever the prompt is answered).
fn probe(path: PathBuf, deadline: Duration, access: fn(&Path) -> Access) -> io::Result<Access> {
    if PENDING.fetch_add(1, Ordering::SeqCst) >= PRIVACY_PENDING {
        PENDING.fetch_sub(1, Ordering::SeqCst);
        return Ok(Access::Busy);
    }
    let (tx, rx) = mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("privacy-probe".into())
        .spawn(move || {
            let found = access(&path);
            PENDING.fetch_sub(1, Ordering::SeqCst);
            let _ = tx.send(found);
        });
    if let Err(e) = spawned {
        PENDING.fetch_sub(1, Ordering::SeqCst);
        return Err(e);
    }
    match rx.recv_timeout(deadline) {
        Ok(access) => Ok(access),
        Err(mpsc::RecvTimeoutError::Timeout) => Ok(Access::NoAnswer),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(io::Error::other(
            "the privacy probe ended without an answer",
        )),
    }
}

/// What macOS privacy guards: the metadata, a folder's listing, a file's
/// bytes. Only a folder or a regular file is read; never a special file (an
/// open could block or act), and never through a link (`O_NOFOLLOW_ANY`).
fn touch(path: &Path) -> Access {
    use std::os::unix::fs::OpenOptionsExt;
    let found = |r: io::Result<()>| match r {
        Ok(()) => Access::Granted,
        Err(e) if e.raw_os_error() == Some(libc::EPERM) => Access::Denied,
        Err(_) => Access::Other,
    };
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) => return found(Err(e)),
    };
    let open = |flags: libc::c_int| {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags | libc::O_NONBLOCK | libc::O_NOFOLLOW_ANY)
            .open(path)
    };
    if meta.is_dir() {
        found(open(libc::O_DIRECTORY).and_then(|dir| {
            let mut dir = nix::dir::Dir::from_fd(dir.into()).map_err(io::Error::from)?;
            dir.iter().next().transpose().map(drop).map_err(Into::into)
        }))
    } else if meta.is_file() {
        found(open(0).and_then(|f| std::io::Read::read(&mut &f, &mut [0u8; 1]).map(drop)))
    } else {
        Access::Other
    }
}

/// The owner's text: "the grant is in a folder that macOS protects (TCC):
/// give Full Disk Access to <app>, or move the folder".
fn protected_text(path: &Path, waited: Option<Duration>) -> String {
    let mut text = format!(
        "the grant is in a folder that macOS protects (TCC): give Full Disk Access to {}, \
         or move the folder",
        responsible_app()
    );
    if let Some(class) = account_home().and_then(|home| protected_class(path, &home)) {
        text.push_str(" out of ");
        text.push_str(class);
    }
    if let Some(waited) = waited {
        text.push_str(&format!(
            " (no answer in {} s: a privacy prompt may be waiting)",
            waited.as_secs()
        ));
    }
    text
}

/// The account's home (`getpwuid_r`), not `$HOME`: privacy guards the real
/// one, and Compose may give the adapter another `HOME`.
fn account_home() -> Option<PathBuf> {
    // SAFETY: a scalar query.
    let uid = unsafe { libc::geteuid() };
    nix::unistd::User::from_uid(nix::unistd::Uid::from_raw(uid))
        .ok()
        .flatten()
        .map(|u| u.dir)
}

/// The class of folder that macOS privacy guards which holds `path`, for
/// the text only (the probe decides). Names compare in any ASCII case.
fn protected_class(path: &Path, home: &Path) -> Option<&'static str> {
    let parts = |p: &Path| -> Vec<Vec<u8>> {
        p.components()
            .filter_map(|c| match c {
                Component::Normal(n) => Some(n.as_bytes().to_ascii_lowercase()),
                _ => None,
            })
            .collect()
    };
    // `/System/Volumes/Data` is where the data volume holds `/Users`.
    let mut path = parts(path);
    if path.starts_with(&[b"system".to_vec(), b"volumes".to_vec(), b"data".to_vec()]) {
        path.drain(..3);
    }
    if path.first().is_some_and(|p| p == b"volumes") && path.len() > 1 {
        return Some("a removable or network volume");
    }
    let rest = path.strip_prefix(parts(home).as_slice())?;
    let first = |names: &[&str]| {
        rest.len() >= names.len()
            && names
                .iter()
                .zip(rest)
                .all(|(n, p)| n.as_bytes().eq_ignore_ascii_case(p))
    };
    [
        (&["desktop"][..], "Desktop"),
        (&["documents"][..], "Documents"),
        (&["downloads"][..], "Downloads"),
        (&["library", "mobile documents"][..], "iCloud Drive"),
        (&["library", "cloudstorage"][..], "a cloud storage folder"),
        (&["library", "containers"][..], "the data of other apps"),
        (
            &["library", "group containers"][..],
            "the data of other apps",
        ),
        (&["library", "mail"][..], "Mail data"),
        (&["library", "messages"][..], "Messages data"),
        (&["library", "safari"][..], "Safari data"),
        (&["library", "calendars"][..], "Calendar data"),
        (
            &["library", "application support", "addressbook"][..],
            "Contacts data",
        ),
        (
            &["library", "application support", "com.apple.tcc"][..],
            "the privacy settings",
        ),
        (
            &["pictures", "photos library.photoslibrary"][..],
            "the Photos library",
        ),
    ]
    .into_iter()
    .find(|(names, _)| first(names))
    .map(|(_, class)| class)
}

/// The app that macOS privacy holds responsible for this process, for the
/// text: the outermost `.app` bundle up the parent chain; for an ssh
/// session, the Remote Login setting. Public `libproc` calls only.
fn responsible_app() -> String {
    // SAFETY: a scalar query.
    let mut pid = unsafe { libc::getppid() };
    for _ in 0..64 {
        if pid <= 1 {
            break;
        }
        if let Some(path) = pid_path(pid) {
            if let Some(app) = app_of(&path) {
                return app;
            }
            if path
                .file_name()
                .is_some_and(|n| n.as_bytes().starts_with(b"sshd"))
            {
                return "remote users (System Settings > General > Sharing > Remote Login)".into();
            }
        }
        match parent_of(pid) {
            Some(parent) if parent != pid => pid = parent,
            _ => break,
        }
    }
    "the app that runs Compose".into()
}

fn pid_path(pid: libc::pid_t) -> Option<PathBuf> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: a buffer of the size given.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    let n = usize::try_from(n).ok().filter(|&n| n > 0)?;
    buf.truncate(n);
    Some(PathBuf::from(OsStr::from_bytes(&buf)))
}

fn parent_of(pid: libc::pid_t) -> Option<libc::pid_t> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: a writable record of the size given.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    // SAFETY: proc_pidinfo filled the whole record.
    libc::pid_t::try_from(unsafe { info.assume_init() }.pbi_ppid).ok()
}

/// `Visual Studio Code` of `/Applications/Visual Studio Code.app/Contents/
/// Frameworks/Code Helper.app/...`: the outermost bundle.
fn app_of(path: &Path) -> Option<String> {
    path.components().find_map(|c| match c {
        Component::Normal(n) => n
            .to_str()?
            .strip_suffix(".app")
            .filter(|n| !n.is_empty())
            .map(str::to_owned),
        _ => None,
    })
}

// ---------------------------------------------------------------------------
// P10: `.iii` by identity
// ---------------------------------------------------------------------------

/// The ASCII rule of Linux (`folder_proxy/tree.rs` `is_reserved_name`):
/// `.iii` in any ASCII case, also with trailing `.` or ` `.
fn iii_name(name: &[u8]) -> bool {
    crate::cli::source_watcher::is_compose_state(name)
}

/// The ASCII rule, or `entry` is what `.iii` resolves to in `dir`: on a
/// case-insensitive volume `.III` and `.Iii` are that one object, so it is
/// hidden under any spelling the file system maps to it.
pub(in crate::sealed::platform) fn hidden_iii(
    dir: BorrowedFd<'_>,
    name: &[u8],
    entry: ObjectIdentity,
) -> io::Result<bool> {
    Ok(iii_name(name) || is_iii_object(dir, entry)?)
}

/// The ASCII rule is the whole Unicode rule for `.iii`: under canonical
/// decomposition (NFD) and full case folding (Unicode 15.1 `CaseFolding`
/// C+F), only U+002E, U+0049 and U+0069 fold into the letters `.` and `i`
/// (the test `only_ascii_case_folds_to_iii` keeps the derivation). So a name
/// whose NFD + fold without trailing `.` and ` ` is `.iii` is `.iii` in
/// ASCII case, on a case-insensitive volume and on a case-sensitive one
/// (there it refuses more, never less). Look-alikes such as `.ııı` (U+0131)
/// or `.ⅲ` (compatibility forms) are other names on APFS and stay allowed.
/// A fold APFS makes that Unicode does not is caught after the create by
/// `is_iii_object`, and on read by `hidden_iii`.
///
/// Then, as no table can follow every APFS version, the volume answers for
/// itself: a `name` that already resolves to the object `.iii` resolves to
/// is `.iii` (a RENAME onto it or an `O_CREAT` open of it never reaches it).
pub(in crate::sealed::platform) fn iii_alias(dir: BorrowedFd<'_>, name: &[u8]) -> io::Result<bool> {
    if iii_name(name) {
        return Ok(true);
    }
    let name = std::ffi::OsStr::from_bytes(name);
    match nix::sys::stat::fstatat(dir, name, nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW) {
        // `dev_t` is an `i32` here: the same widening as `MetadataExt::dev`.
        Ok(st) => is_iii_object(dir, (st.st_dev as u64, st.st_ino)),
        Err(nix::errno::Errno::ENOENT) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// `fstatat(dir, ".iii", AT_SYMLINK_NOFOLLOW)` is `entry`.
pub(in crate::sealed::platform) fn is_iii_object(
    dir: BorrowedFd<'_>,
    entry: ObjectIdentity,
) -> io::Result<bool> {
    match nix::sys::stat::fstatat(dir, ".iii", nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW) {
        // `dev_t` is an `i32` here: the same widening as `MetadataExt::dev`.
        Ok(st) => Ok((st.st_dev as u64, st.st_ino) == entry),
        Err(nix::errno::Errno::ENOENT) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests;
