// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{MetadataExt, PermissionsExt},
};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::linux::{Result, check, directory, io_error, limit, rejected, unsupported};
#[cfg(target_os = "linux")]
use super::snapshot::proc_fd;
use super::snapshot::{pin, private_file, readable, transfer};
use super::{SandboxError, SealBoundary};
use crate::cli::project::WORKER_MANIFEST;
use crate::cli::{
    erofs::reader::{ErofsEntryKind as Kind, ErofsReader},
    oci_ref,
    worker_manager::oci,
};
use crate::sealed::boot_plan::Lower;
use crate::wire::{WorkerBuildRef, WorkerSource};
use sha2::{Digest, Sha256};

const MAX_IMAGE: u64 = 4 << 30;
const MAX_ENTRIES: usize = 128 * 1024;
const MAX_CONFIG: u64 = 128 * 1024;

use super::header::Header;

// A jail lowers only owners it can show: 0:0, or the adapter's euid:egid,
// which the managed jail maps to guest root. A VM build and the native cache
// record that host owner for base files; a jail build writes 0:0. The adapter
// creates every lowered file itself, so neither gives an id it does not have.
// Any other owner is refused.
fn owner_supported(uid: u32, gid: u32) -> bool {
    // SAFETY: getegid takes no arguments and has no preconditions.
    (uid == 0 && gid == 0)
        || (uid == super::linux::effective_uid() && gid == unsafe { libc::getegid() })
}
fn version(f: &File) -> Result<(u64, u64, i64, i64)> {
    let m = f.metadata().map_err(io_error)?;
    Ok((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
}

type ImageEnv = Vec<(String, String)>;

fn digest(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|h| {
        h.len() == 64
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Rev 3.6f: a cache entry is this user's, with no group or other write. A
/// sealed start cannot fetch or extract it again, so a group-writable one is
/// set to `private` with a warning that names no path (the shared-group
/// known limit). Another owner, or write by others, is refused.
pub(super) fn cache_entry(f: &File, entry: &'static str, private: u32) -> bool {
    let Ok(m) = f.metadata() else {
        return false;
    };
    if m.uid() != super::linux::effective_uid() || m.mode() & 0o002 != 0 {
        return false;
    }
    if m.mode() & 0o020 != 0 {
        #[cfg(target_os = "linux")]
        let set = fs::set_permissions(proc_fd(f), fs::Permissions::from_mode(private));
        // macOS: the pin is a real open, so `fchmod` takes it.
        #[cfg(target_os = "macos")]
        let set = f.set_permissions(fs::Permissions::from_mode(private));
        if set.is_err() {
            return false;
        }
        tracing::warn!(entry, "set a group-writable image cache entry private");
    }
    true
}

/// A folder's mode without group and other write: a rootfs folder's mode is
/// the guest's `/`, so it stays readable.
fn unwritable(f: &File) -> u32 {
    f.metadata().map_or(0o700, |m| m.mode() & 0o7777 & !0o022)
}

// This is the adapter's own provisioned cache, not a user-supplied image
// pathname. A completed pull's sidecar must vouch for the selected variant.
// No pull, executable, extractor or fallback to another tag/kind on a miss.
pub(super) fn cached(home: &Path, kind: &str, base: Option<&str>) -> Result<File> {
    let reference = oci::base_image_ref(kind, base);
    if reference.parse::<oci_client::Reference>().is_err() {
        return Err(unsupported());
    }
    let cache = home.join(".iii/cache");
    // Rev 3.6d: `~/.iii`, `$HOME` and the folders above them are the host's
    // (`home_folders`, the one walk of that rule); group write is allowed.
    crate::worker_vm::home_folders(&home.join(".iii")).map_err(|_| unsupported())?;
    if !pin(&cache, true).is_ok_and(|d| cache_entry(&d, "image cache folder", 0o700)) {
        return Err(unsupported());
    }
    let pin_digest = oci_ref::pinned_digest(&reference);
    for key in [oci_ref::canonical_cache_key(&reference), reference.as_str()] {
        let slug = oci::rootfs_slug_for_image(key);
        let Ok(root) = pin(&cache.join(&slug), true) else {
            continue;
        };
        let Ok(sidecar) = pin(&cache.join(format!("{slug}.digest")), false) else {
            continue;
        };
        // Before `version`: a mode change is a ctime change.
        if !cache_entry(&root, "rootfs folder", unwritable(&root))
            || !cache_entry(&sidecar, "rootfs digest", 0o600)
        {
            return Err(unsupported());
        }
        let (root_version, sidecar_version) = (version(&root)?, version(&sidecar)?);
        let mut ids = String::new();
        readable(&sidecar)
            .map_err(|_| unsupported())?
            .take(1025)
            .read_to_string(&mut ids)
            .map_err(|_| unsupported())?;
        if ids.len() > 1024 || ids.is_empty() || !ids.lines().all(digest) {
            return Err(unsupported());
        }
        if pin_digest.is_some_and(|id| !ids.lines().any(|s| s == id)) {
            continue;
        }
        let image = pin(&cache.join(format!("{slug}.erofs")), false).map_err(|_| unsupported())?;
        if !cache_entry(&image, "rootfs image", 0o600)
            || image
                .metadata()
                .and_then(|m| m.modified())
                .map_err(io_error)?
                < root
                    .metadata()
                    .and_then(|m| m.modified())
                    .map_err(io_error)?
        {
            return Err(unsupported());
        }
        // The puller may atomically republish this tag while we select it.
        // Recheck both witnesses after pinning the exact image inode.
        let same =
            |path: PathBuf, dir, v| pin(&path, dir).ok().and_then(|f| version(&f).ok()) == Some(v);
        if !same(cache.join(&slug), true, root_version)
            || !same(cache.join(format!("{slug}.digest")), false, sidecar_version)
        {
            return Err(unsupported());
        }
        return readable(&image).map_err(|_| unsupported());
    }
    Err(unsupported())
}

// A built bundle/binary gets no host code overlay. Confirm that the manifest
// used for command/env admission is the one the image actually contains, and
// that a binary still has an executable regular inode at the admitted path.
pub(super) struct Package {
    manifest: Option<Vec<u8>>,
    executable: Option<PathBuf>,
    package: bool,
}
impl Package {
    pub(super) fn expected(source: &WorkerSource, built: bool, dir: &Path) -> Result<Self> {
        let package = built && !matches!(source, WorkerSource::Local { .. });
        let manifest = if package && dir.join(WORKER_MANIFEST).exists() {
            Some(fs::read(dir.join(WORKER_MANIFEST)).map_err(io_error)?)
        } else {
            None
        };
        let executable = match source {
            WorkerSource::Binary { executable, .. } => {
                Some(Path::new("workspace").join(executable))
            }
            _ => None,
        };
        Ok(Self {
            manifest,
            executable,
            package,
        })
    }
}

pub(super) fn lower(
    image: Option<&Path>,
    build: Option<&WorkerBuildRef>,
    cached_base: impl FnOnce() -> Result<File>,
    stage: &Path,
    boundary: SealBoundary,
    stop: &AtomicBool,
    package: Package,
) -> Result<(Lower, ImageEnv)> {
    let mismatch =
        || SandboxError::BuildMismatch("admitted image does not match the sealed build".into());
    let input = match (image, build) {
        (Some(p), Some(b)) if digest(b.build_id.trim()) => {
            readable(&pin(p, false).map_err(|_| mismatch())?).map_err(|_| mismatch())?
        }
        (None, None) => cached_base()?,
        _ => return Err(mismatch()),
    };
    let len = input.metadata().map_err(io_error)?.len();
    if len > MAX_IMAGE {
        return Err(limit());
    }
    let path = stage.join("lower.erofs");
    let mut hash = Sha256::new();
    let selected_version = version(&input)?;
    let output = stage_lower(&input, &path, len, &mut hash, stop)?;
    if selected_version != version(&input)? {
        return Err(mismatch());
    }
    if let Some(b) = build
        && format!("sha256:{}", hex::encode(hash.finalize())) != b.build_id.trim()
    {
        return Err(mismatch());
    }
    output
        .set_permissions(fs::Permissions::from_mode(0o400))
        .map_err(io_error)?;
    drop(output);
    let file = File::open(&path).map_err(io_error)?;
    let header = Header::read(&file)?;
    let mut reader = ErofsReader::new(file).map_err(|_| unsupported())?;
    if reader.entry_info("/").map_err(|_| unsupported())?.kind != Kind::Directory {
        return Err(unsupported());
    }
    let jail = matches!(boundary, SealBoundary::Jail).then(|| stage.join("lower"));
    if let Some(root) = &jail {
        if !owner_supported(header.uid, header.gid) || header.mode & 0o6700 != 0o700 {
            return Err(unsupported());
        }
        directory(root)?;
    }
    let env = inspect(&mut reader, &header, jail.as_deref(), stop, package)?;
    let lower = if let Some(root) = jail {
        fs::set_permissions(&root, fs::Permissions::from_mode(header.mode)).map_err(io_error)?;
        filetime::set_file_mtime(&root, header.mtime).map_err(io_error)?;
        fs::remove_file(path).map_err(io_error)?;
        Lower::Directory(root)
    } else {
        Lower::Erofs(path)
    };
    Ok((lower, env))
}

/// The private copy of the lower at `path`, with its SHA-256 in `hash`.
/// macOS: an APFS clone (`fclonefileat`, one point in time), hashed from the
/// clone; a copy where the volume cannot clone.
fn stage_lower(
    input: &File,
    path: &Path,
    len: u64,
    hash: &mut Sha256,
    stop: &AtomicBool,
) -> Result<File> {
    #[cfg(target_os = "macos")]
    if let Some(clone) = clone_file(input, path).map_err(io_error)? {
        struct Hashing<'a>(&'a mut Sha256);
        impl Write for Hashing<'_> {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                self.0.update(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        transfer(&clone, Hashing(hash), len, stop)?;
        return Ok(clone);
    }
    let mut output = private_file(path).map_err(io_error)?;
    struct Tee<'a>(&'a mut File, &'a mut Sha256);
    impl Write for Tee<'_> {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            let n = self.0.write(b)?;
            self.1.update(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
    transfer(input, Tee(&mut output, hash), len, stop)?;
    Ok(output)
}

/// `input` cloned to the new file `path` and opened to read; `None` where
/// the volume cannot clone (not APFS, or another volume).
#[cfg(target_os = "macos")]
fn clone_file(input: &File, path: &Path) -> io::Result<Option<File>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::other("not a file path"));
    };
    let dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(parent)?;
    let name = std::ffi::CString::new(name.as_bytes())?;
    // SAFETY: two live descriptors and a NUL-terminated name; no flags.
    if unsafe { libc::fclonefileat(input.as_raw_fd(), dir.as_raw_fd(), name.as_ptr(), 0) } != 0 {
        let e = io::Error::last_os_error();
        return match e.raw_os_error() {
            Some(libc::ENOTSUP | libc::EXDEV) => Ok(None),
            _ => Err(e),
        };
    }
    let clone = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    // The clone is this user's, like a copy, private before its hash: the
    // clone took the source's mode and access control list.
    if clone.metadata()?.uid() != super::linux::effective_uid() {
        return Err(io::Error::other("the clone is not this user's"));
    }
    clone.set_permissions(fs::Permissions::from_mode(0o600))?;
    no_acl(&clone)?;
    Ok(Some(clone))
}

/// Replaces the extended access control list of `file` with an empty one.
#[cfg(target_os = "macos")]
fn no_acl(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // <sys/acl.h>; the libc crate has no Apple ACL calls.
    const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;
    unsafe extern "C" {
        fn acl_init(count: libc::c_int) -> *mut libc::c_void;
        fn acl_set_fd_np(fd: libc::c_int, acl: *mut libc::c_void, kind: libc::c_int)
        -> libc::c_int;
        fn acl_free(obj: *mut libc::c_void) -> libc::c_int;
    }
    // SAFETY: a new empty ACL, set on a live descriptor, then freed once.
    unsafe {
        let acl = acl_init(0);
        if acl.is_null() {
            return Err(io::Error::last_os_error());
        }
        let set = acl_set_fd_np(file.as_raw_fd(), acl, ACL_TYPE_EXTENDED);
        let e = io::Error::last_os_error();
        acl_free(acl);
        if set != 0 {
            return Err(e);
        }
    }
    Ok(())
}

struct ImageError(SandboxError);
impl From<SandboxError> for ImageError {
    fn from(e: SandboxError) -> Self {
        Self(e)
    }
}
impl From<io::Error> for ImageError {
    fn from(_: io::Error) -> Self {
        Self(unsupported())
    }
}

// The adapter's flat EROFS codec, not a privileged mount or an external tool.
// Create only regular files/directories/hard links; defer symlinks until ALL
// host path writes are finished. Unsupported ownership, metadata or node
// types are an error, never a lossy reconstruction passed off as this build.
fn inspect(
    reader: &mut ErofsReader,
    header: &Header,
    jail: Option<&Path>,
    stop: &AtomicBool,
    package: Package,
) -> Result<ImageEnv> {
    let mut entries = 0;
    let mut names = 0usize;
    let mut bytes = 0u64;
    let mut env = Vec::new();
    let mut seen = HashSet::new();
    let mut hard = HashMap::<u32, PathBuf>::new();
    let mut manifest_present = false;
    let mut executable_present = false;
    let mut links = Vec::new();
    let mut dirs = Vec::new();
    reader
        .walk_entries::<ImageError, _>(|r, e| {
            check(stop)?;
            header.check_inode(e.nid)?;
            entries += 1;
            let path = &e.path;
            let raw = path.as_os_str().as_bytes();
            names += raw.len();
            if entries > MAX_ENTRIES
                || names > 16 << 20
                || raw.len() > 4095
                || path.components().count() > 48
            {
                return Err(limit().into());
            }
            if raw.contains(&0)
                || raw
                    .split(|&b| b == b'/')
                    .any(|n| n.is_empty() || n == b"." || n == b".." || n.len() > 255)
                || !seen.insert(path.clone())
            {
                return Err(rejected().into());
            }
            if e.kind == Kind::Directory && e.size > 8 << 20 {
                return Err(limit().into());
            }
            if package.package && path == Path::new("workspace/iii.worker.yaml") {
                let wanted = package.manifest.as_deref().ok_or_else(rejected)?;
                if e.kind != Kind::RegularFile || e.size != wanted.len() as u64 {
                    return Err(rejected().into());
                }
                let mut actual = Vec::new();
                transfer(r.file_data_reader(e.nid)?, &mut actual, e.size, stop)?;
                if wanted != actual {
                    return Err(rejected().into());
                }
                manifest_present = true;
            }
            if Some(path.as_path()) == package.executable.as_deref() {
                if e.kind != Kind::RegularFile || e.metadata.mode & 0o111 == 0 {
                    return Err(rejected().into());
                }
                executable_present = true;
            }
            if path == Path::new(".oci-config.json") {
                if e.kind != Kind::RegularFile || e.size > MAX_CONFIG {
                    return Err(unsupported().into());
                }
                let mut config = Vec::new();
                transfer(r.file_data_reader(e.nid)?, &mut config, e.size, stop)?;
                let config = std::str::from_utf8(&config).map_err(|_| unsupported())?;
                env = oci::oci_env_from_config(config);
            }
            let Some(root) = jail else {
                return Ok(());
            };
            let p = root.join(path);
            let mode = u32::from(e.metadata.mode) & 0o7777;
            if !e.xattrs.is_empty()
                || !owner_supported(e.metadata.uid, e.metadata.gid)
                || mode & 0o6000 != 0
            {
                return Err(unsupported().into());
            }
            if e.metadata.mtime_nsec >= 1_000_000_000 {
                return Err(unsupported().into());
            }
            let time = filetime::FileTime::from_unix_time(
                i64::try_from(e.metadata.mtime).map_err(|_| unsupported())?,
                e.metadata.mtime_nsec,
            );
            match e.kind {
                Kind::Directory if mode & 0o700 == 0o700 => {
                    directory(&p)?;
                    dirs.push((p, mode, time));
                }
                Kind::RegularFile => {
                    if let Some(prev) = hard.get(&e.nid) {
                        fs::hard_link(prev, &p)?;
                    } else {
                        bytes = bytes.checked_add(e.size).ok_or_else(limit)?;
                        if bytes > MAX_IMAGE {
                            return Err(limit().into());
                        }
                        let file = private_file(&p)?;
                        transfer(r.file_data_reader(e.nid)?, &file, e.size, stop)?;
                        file.set_permissions(fs::Permissions::from_mode(mode))?;
                        filetime::set_file_handle_times(&file, None, Some(time))?;
                        hard.insert(e.nid, p);
                    }
                }
                Kind::Symlink if e.size <= 4095 => {
                    let to = r.read_link_by_nid(e.nid)?;
                    if to.is_empty() || to.contains(&0) {
                        return Err(unsupported().into());
                    }
                    names += to.len();
                    links.push((p, to, time));
                }
                _ => return Err(unsupported().into()),
            }
            Ok(())
        })
        .map_err(|e| e.0)?;
    if package.manifest.is_some() != manifest_present
        || package.executable.is_some() != executable_present
    {
        return Err(rejected());
    }
    // No directory ever came from a link. Require every pending link's
    // parent to be an already-created directory BEFORE creating any links.
    for (p, _, _) in &links {
        if !p.parent().is_some_and(Path::is_dir) {
            return Err(unsupported());
        }
    }
    for (p, to, time) in links {
        check(stop)?;
        std::os::unix::fs::symlink(OsStr::from_bytes(&to), &p).map_err(io_error)?;
        filetime::set_symlink_file_times(&p, time, time).map_err(io_error)?;
    }
    for (p, mode, time) in dirs.into_iter().rev() {
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).map_err(io_error)?;
        filetime::set_file_mtime(&p, time).map_err(io_error)?;
    }
    Ok(env)
}
