//! The trusted launcher owns the only staging namespace. No path to a publisher
//! or a filtered endpoint is an input to these mount operations.
use super::{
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
fn local_dir(fd: RawFd) -> io::Result<File> {
    let old = File::open(descriptor(fd))?;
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
pub(super) fn verify_root(f: &File) -> io::Result<()> {
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(f.as_raw_fd(), s.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let flags = FsFlags::ST_RDONLY | FsFlags::ST_NOEXEC | FsFlags::ST_NODEV | FsFlags::ST_NOSUID;
    if unsafe { s.assume_init() }.f_type != 0x65735546
        || !f.metadata()?.is_dir()
        || !fstatvfs(f)?.flags().contains(flags)
    {
        return Err(unsupported("expected restricted read-only FUSE directory"));
    }
    Ok(())
}
pub(super) struct Stage {
    scratch: File,
    under: File,
    root: File,
    path: PathBuf,
}
impl Stage {
    pub fn create(scratch: RawFd, ctl: RawFd) -> io::Result<Self> {
        mount(
            "none",
            Path::new("/"),
            None,
            libc::MS_PRIVATE | libc::MS_REC,
            None,
        )?;
        let scratch = local_dir(scratch)?;
        let dir = Path::new(&descriptor(scratch.as_raw_fd())).join("jail-read-stage");
        fs::create_dir(&dir)?;
        // This directory's contents are visible only inside A's mount namespace.
        mount(
            "tmpfs",
            &dir,
            Some("tmpfs"),
            FLAGS & !libc::MS_RDONLY,
            Some("size=64k,mode=0700"),
        )?;
        let path = dir.join("root");
        fs::create_dir(&path)?;
        let under = pin(&path)?;
        let device = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open("/dev/fuse")?;
        let m = device.metadata()?;
        if !m.file_type().is_char_device() || m.rdev() != libc::makedev(10, 229) {
            return Err(unsupported("expected kernel /dev/fuse"));
        }
        let opts = format!(
            "fd={},rootmode=40555,user_id=0,group_id=0,default_permissions",
            device.as_raw_fd()
        );
        mount("iii-filtered", &path, Some("fuse"), FLAGS, Some(&opts)).map_err(|e| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                format!("private user namespace FUSE mount: {e}"),
            )
        })?;
        sys::send_fd(ctl, frame::DEVICE, device.as_raw_fd())?;
        drop(device); // helper loss must disconnect kernel requests
        let root = pin(&path)?;
        verify_root(&root)?;
        if mnt(&root)? == mnt(&under)? {
            return Err(unsupported("no distinct filtered mount"));
        }
        Ok(Self {
            scratch,
            under,
            root,
            path,
        })
    }
    pub fn keep(&self) -> [RawFd; 3] {
        [
            self.scratch.as_raw_fd(),
            self.under.as_raw_fd(),
            self.root.as_raw_fd(),
        ]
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
    pub fn enter_guest(&self, args: &super::Args) -> io::Result<File> {
        // A retains its staging namespace for the non-lazy unmount.
        step(sys::check(
            unsafe { libc::unshare(libc::CLONE_NEWNS) },
            "private guest mount namespace",
        ))?;
        Self::prepare_dirs(args)?;
        let root = local_dir(self.root.as_raw_fd())?;
        verify_root(&root)?;
        if mnt(&root)? == mnt(&self.root)? {
            return Err(unsupported("filtered mount was not cloned privately"));
        }
        Ok(root)
    }
    pub fn remove(self) -> io::Result<()> {
        let Self {
            scratch,
            under,
            root,
            path,
        } = self;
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
        drop((under, now));
        let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        unmount(dir)?;
        fs::remove_dir(dir)?;
        drop(scratch);
        Ok(())
    }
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
        assert!(!args.filtered && args.grants.is_empty());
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
    #[test]
    fn ordinary_directory_is_not_a_filtered_mount() {
        let d = tempfile::tempdir().unwrap();
        let original = pin(d.path()).unwrap();
        let local = local_dir(original.as_raw_fd()).unwrap();
        assert_eq!(identity(&original).unwrap(), identity(&local).unwrap());
        assert!(verify_root(&local).is_err());
    }
}
