//! The trusted launcher owns the only staging namespace. No path to a publisher
//! or a filtered endpoint is an input to these mount operations.
use super::{
    View,
    filesystem::{descriptor, mount},
    frame, step, unsupported,
};
use crate::jail::sys;
use nix::{
    fcntl::{OFlag, OpenHow, ResolveFlag, openat2},
    sys::statvfs::{FsFlags, fstatvfs},
};
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io,
    os::{
        fd::{AsRawFd, RawFd},
        unix::{
            ffi::OsStrExt,
            fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
};

pub(super) const FLAGS: libc::c_ulong =
    libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
fn pin(p: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(p)
}
fn identity(f: &File) -> io::Result<(u64, u64)> {
    let m = f.metadata()?;
    Ok((m.dev(), m.ino()))
}
fn mnt(f: &File) -> io::Result<u64> {
    fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd()))?
        .lines()
        .find_map(|s| s.strip_prefix("mnt_id:")?.trim().parse().ok())
        .ok_or_else(|| unsupported("missing pinned mount ID"))
}
// A proc magic link keeps the *old* vfsmount across unshare. Reopen only a
// trusted staging directory in the cloned namespace; corroborate the held pin.
// Path-only: a read open of a FUSE root is an OPENDIR, which the exact-file
// export refuses.
fn local_dir(fd: RawFd) -> io::Result<File> {
    let old = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(descriptor(fd))?;
    let name = fs::read_link(descriptor(fd))?;
    let local: File = openat2(
        &File::open("/")?,
        name.strip_prefix("/")
            .map_err(|_| unsupported("staging path is not absolute"))?,
        OpenHow::new()
            .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?
    .into();
    if identity(&old)? != identity(&local)? {
        return Err(unsupported(
            "staging identity changed across mount namespaces",
        ));
    }
    Ok(local)
}
fn unmount(p: &Path) -> io::Result<()> {
    let p = CString::new(p.as_os_str().as_bytes())?;
    // Non-lazy: busy is a failure, not evidence of removal.
    if unsafe { libc::umount2(p.as_ptr(), 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
/// The failing step's name in the launcher's one error line.
pub(super) fn at<T>(what: impl std::fmt::Display, r: io::Result<T>) -> io::Result<T> {
    r.map_err(|e| io::Error::new(e.kind(), format!("{what}: {e}")))
}
/// For a stage root that does not open: what a statfs, a stat and a second
/// path-only open of the same path say, so one failed start names the
/// failing FUSE request.
fn probed(path: &Path, e: io::Error) -> io::Error {
    let errno = |ok: bool| {
        if ok {
            0
        } else {
            io::Error::last_os_error().raw_os_error().unwrap_or(-1)
        }
    };
    let c = CString::new(path.as_os_str().as_bytes()).unwrap_or_default();
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: a valid C path and writable outputs.
    let statfs = errno(unsafe { libc::statfs(c.as_ptr(), fs.as_mut_ptr()) } == 0);
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: as above.
    let stat = errno(unsafe { libc::stat(c.as_ptr(), st.as_mut_ptr()) } == 0);
    let again = pin(path).err().and_then(|e| e.raw_os_error()).unwrap_or(0);
    // The same open as a raw syscall, path-only and as a directory read.
    let raw = |flags: libc::c_int| {
        // SAFETY: a valid C path; a returned descriptor is closed at once.
        let fd = unsafe { libc::syscall(libc::SYS_openat, libc::AT_FDCWD, c.as_ptr(), flags, 0) };
        if fd >= 0 {
            // SAFETY: the descriptor this call just returned.
            unsafe { libc::close(fd as RawFd) };
        }
        errno(fd >= 0)
    };
    let path_only = raw(libc::O_PATH | libc::O_CLOEXEC);
    let read = raw(libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC);
    io::Error::new(
        e.kind(),
        format!(
            "{e} (statfs {statfs}, stat {stat}, again {again}, raw O_PATH {path_only}, raw read {read})"
        ),
    )
}
/// A FUSE mount with every `FLAGS` restriction.
fn restricted_fuse(f: &File) -> io::Result<bool> {
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(f.as_raw_fd(), s.as_mut_ptr()) } != 0 {
        return at("statfs", Err(io::Error::last_os_error()));
    }
    let flags = FsFlags::ST_RDONLY | FsFlags::ST_NOEXEC | FsFlags::ST_NODEV | FsFlags::ST_NOSUID;
    Ok(unsafe { s.assume_init() }.f_type == 0x65735546
        && at("statvfs", fstatvfs(f).map_err(io::Error::from))?
            .flags()
            .contains(flags))
}
pub(super) fn verify_root(f: &File) -> io::Result<()> {
    if !restricted_fuse(f)? || !at("root attributes", f.metadata())?.is_dir() {
        return Err(unsupported("expected restricted read-only FUSE directory"));
    }
    Ok(())
}
struct Slot {
    under: File,
    root: File,
    path: PathBuf,
}
/// A's private FUSE stages: one read-only folder view, or one read-only
/// directory per exact file (its one entry, `file`, is the grant).
pub(super) struct Stage {
    scratch: File,
    slots: Vec<Slot>,
    dir: PathBuf,
}
impl Stage {
    pub fn create(scratch: RawFd, ctl: RawFd, view: View) -> io::Result<Self> {
        let (name, source, count) = match view {
            View::Filtered => ("jail-read-stage", "iii-filtered", 1),
            View::Files(n) => ("jail-file-stage", "iii-exact", n),
            View::None => return Err(unsupported("no private view to stage")),
        };
        mount(
            "none",
            Path::new("/"),
            None,
            libc::MS_PRIVATE | libc::MS_REC,
            None,
        )?;
        let scratch = at("stage scratch", local_dir(scratch))?;
        let dir = Path::new(&descriptor(scratch.as_raw_fd())).join(name);
        at("stage directory", fs::create_dir(&dir))?;
        // This directory's contents are visible only inside A's mount namespace.
        mount(
            "tmpfs",
            &dir,
            Some("tmpfs"),
            FLAGS & !libc::MS_RDONLY,
            Some("size=64k,mode=0700"),
        )?;
        let mut mounted = Vec::with_capacity(count);
        for i in 0..count {
            let path = dir.join(match view {
                View::Filtered => "root".to_owned(),
                _ => i.to_string(),
            });
            at(format_args!("stage {i} directory"), fs::create_dir(&path))?;
            let under = at(format_args!("stage {i} underlay"), pin(&path))?;
            let device = at(
                "open /dev/fuse",
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NOFOLLOW)
                    .open("/dev/fuse"),
            )?;
            let m = at("/dev/fuse attributes", device.metadata())?;
            if !m.file_type().is_char_device() || m.rdev() != libc::makedev(10, 229) {
                return Err(unsupported("expected kernel /dev/fuse"));
            }
            let opts = format!(
                "fd={},rootmode=40555,user_id=0,group_id=0,default_permissions",
                device.as_raw_fd()
            );
            mount(source, &path, Some("fuse"), FLAGS, Some(&opts)).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("private user namespace FUSE mount: {e}"),
                )
            })?;
            at(
                format_args!("send stage {i} device"),
                sys::send_fd(ctl, frame::DEVICE, device.as_raw_fd()),
            )?;
            drop(device); // helper loss must disconnect kernel requests
            mounted.push((path, under));
        }
        // Only now: a root's attributes wait for the server, which starts
        // with every device in hand.
        let slots = mounted
            .into_iter()
            .enumerate()
            .map(|(i, (path, under))| {
                let root = at(
                    format_args!("stage {i} root open"),
                    pin(&path).map_err(|e| probed(&path, e)),
                )?;
                at(format_args!("stage {i} root"), verify_root(&root))?;
                if at(format_args!("stage {i} mount"), mnt(&root))? == mnt(&under)? {
                    return Err(unsupported("no distinct filtered mount"));
                }
                Ok(Slot { under, root, path })
            })
            .collect::<io::Result<_>>()?;
        Ok(Self {
            scratch,
            slots,
            dir,
        })
    }
    pub fn keep(&self) -> Vec<RawFd> {
        let mut fds = vec![self.scratch.as_raw_fd()];
        for s in &self.slots {
            fds.extend([s.under.as_raw_fd(), s.root.as_raw_fd()]);
        }
        fds
    }
    pub fn prepare_dirs(args: &super::Args) -> io::Result<()> {
        for fd in [Some(args.scratch), Some(args.lower), args.workspace]
            .into_iter()
            .flatten()
        {
            let local = local_dir(fd)?;
            step(sys::check(
                unsafe { libc::dup3(local.as_raw_fd(), fd, libc::O_CLOEXEC) },
                "pin guest staging directory",
            ))?;
        }
        Ok(())
    }
    /// The stage roots, reopened in PID 1's own mount namespace, in order.
    pub fn enter_guest(&self, args: &super::Args) -> io::Result<Vec<File>> {
        // A retains its staging namespace for the non-lazy unmount.
        step(sys::check(
            unsafe { libc::unshare(libc::CLONE_NEWNS) },
            "private guest mount namespace",
        ))?;
        Self::prepare_dirs(args)?;
        self.slots
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let root = at(
                    format_args!("guest stage {i}"),
                    local_dir(s.root.as_raw_fd()),
                )?;
                at(format_args!("guest stage {i} root"), verify_root(&root))?;
                if mnt(&root)? == mnt(&s.root)? {
                    return Err(unsupported("filtered mount was not cloned privately"));
                }
                Ok(root)
            })
            .collect()
    }
    /// Every stage, non-lazily, in order: the first failure is the result.
    pub fn remove(self) -> io::Result<()> {
        let Self {
            scratch,
            slots,
            dir,
        } = self;
        for Slot { under, root, path } in slots {
            if mnt(&pin(&path)?)? != mnt(&root)? {
                return Err(unsupported("refuse to unmount a substituted filtered view"));
            }
            drop(root);
            unmount(&path)?;
            let now = pin(&path)?;
            if mnt(&now)? != mnt(&under)? || identity(&now)? != identity(&under)? {
                return Err(unsupported(
                    "filtered stage did not uncover its pinned underlay",
                ));
            }
        }
        unmount(&dir)?;
        fs::remove_dir(&dir)?;
        drop(scratch);
        Ok(())
    }
}
/// The one entry of an exact-file stage: a regular file on that very FUSE
/// mount, opened without following a link.
pub(super) fn leaf(root: &File) -> io::Result<File> {
    let leaf: File = at(
        "exact file lookup",
        openat2(
            root,
            "file",
            OpenHow::new()
                .flags(OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        )
        .map_err(io::Error::from),
    )?
    .into();
    if !at("exact file attributes", leaf.metadata())?.is_file() || mnt(&leaf)? != mnt(root)? {
        return Err(unsupported(
            "exact file stage does not serve one regular file",
        ));
    }
    Ok(leaf)
}
/// As the VM guest: the target shows the leaf's inode on a new, restricted
/// read-only FUSE mount.
pub(super) fn verify_leaf_bind(leaf: &File, dst: &Path) -> io::Result<()> {
    let actual = at(
        "exact file target",
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(dst),
    )?;
    if !restricted_fuse(&actual)?
        || !actual.metadata()?.is_file()
        || identity(leaf)? != identity(&actual)?
        || mnt(leaf)? == mnt(&actual)?
    {
        return Err(unsupported("wrong exact file bind identity"));
    }
    Ok(())
}
pub(super) fn verify_bind(source: &File, dst: &Path) -> io::Result<()> {
    let actual = pin(dst)?;
    verify_root(&actual)?;
    if identity(source)? != identity(&actual)? || mnt(source)? == mnt(&actual)? {
        return Err(unsupported("wrong filtered bind identity"));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_only_prepares_local_directory_pins_without_mounts() {
        let d = tempfile::tempdir().unwrap();
        let scratch = File::open(d.path()).unwrap();
        let lower = File::open(d.path()).unwrap();
        let args = format!("0123456789abcdef0123456789abcdef 100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500 128 3000 3001 3002 {} {} -", lower.as_raw_fd(), scratch.as_raw_fd()).split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let args = super::super::Args::parse(&args).unwrap();
        assert_eq!(args.view, View::None);
        Stage::prepare_dirs(&args).unwrap();
        for pin in [&scratch, &lower] {
            assert_ne!(
                unsafe { libc::fcntl(pin.as_raw_fd(), libc::F_GETFL) } & libc::O_PATH,
                0
            );
            assert_eq!(
                identity(pin).unwrap(),
                identity(&File::open(d.path()).unwrap()).unwrap()
            );
        }
    }
    /// A stage root is never opened for reading: here a directory nobody
    /// may read (unless the tests run with CAP_DAC_OVERRIDE).
    #[test]
    fn a_stage_root_is_reopened_by_path_only() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("stage");
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).unwrap();
        let original = pin(&root).unwrap();
        let local = local_dir(original.as_raw_fd());
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            identity(&original).unwrap(),
            identity(&local.unwrap()).unwrap()
        );
    }
    #[test]
    fn ordinary_directory_is_not_a_filtered_mount() {
        let d = tempfile::tempdir().unwrap();
        let original = pin(d.path()).unwrap();
        let local = local_dir(original.as_raw_fd()).unwrap();
        assert_eq!(identity(&original).unwrap(), identity(&local).unwrap());
        assert!(verify_root(&local).is_err());
    }
}
