//! The trusted launcher owns the only staging namespace. No path to a publisher
//! or a filtered endpoint is an input to these mount operations.
use super::{
    View,
    filesystem::{descriptor, mount},
    frame, step, unsupported,
};
use crate::jail::sys;
use iii_supervisor::sealed_gate::{FILES_TAG, FOLDERS_TAG, entry_name};
use nix::{
    fcntl::{OFlag, OpenHow, ResolveFlag, openat2},
    sys::{
        stat::Mode,
        statvfs::{FsFlags, fstatvfs},
    },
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
/// A stage's or a bind's flags: `FLAGS`, without `MS_RDONLY` for a
/// read-write slot.
pub(super) fn flags(read_only: bool) -> libc::c_ulong {
    if read_only {
        FLAGS
    } else {
        FLAGS & !libc::MS_RDONLY
    }
}
/// A path-only open. Not std's `custom_flags` with `O_PATH`: musl's
/// `O_ACCMODE` includes `O_PATH`, so std masks it out there and the call is
/// a read open (on a FUSE root, an OPENDIR, which the exact-file export
/// refuses).
fn path_only(p: &Path, flags: OFlag) -> io::Result<File> {
    Ok(nix::fcntl::open(p, OFlag::O_PATH | OFlag::O_CLOEXEC | flags, Mode::empty())?.into())
}
fn pin(p: &Path) -> io::Result<File> {
    path_only(p, OFlag::O_NOFOLLOW | OFlag::O_DIRECTORY)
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
    let old = path_only(Path::new(&descriptor(fd)), OFlag::O_DIRECTORY)?;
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
/// Every `flags(read_only)` restriction: `ST_RDONLY` exactly when the slot
/// is read-only.
fn restricted(flags: FsFlags, read_only: bool) -> bool {
    flags.contains(FsFlags::ST_NOEXEC | FsFlags::ST_NODEV | FsFlags::ST_NOSUID)
        && flags.contains(FsFlags::ST_RDONLY) == read_only
}
/// A FUSE mount with every `flags(read_only)` restriction.
fn restricted_fuse(f: &File, read_only: bool) -> io::Result<bool> {
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(f.as_raw_fd(), s.as_mut_ptr()) } != 0 {
        return at("statfs", Err(io::Error::last_os_error()));
    }
    Ok(unsafe { s.assume_init() }.f_type == 0x65735546
        && restricted(
            at("statvfs", fstatvfs(f).map_err(io::Error::from))?.flags(),
            read_only,
        ))
}
pub(super) fn verify_root(f: &File, read_only: bool) -> io::Result<()> {
    if !restricted_fuse(f, read_only)? || !at("root attributes", f.metadata())?.is_dir() {
        return Err(unsupported(
            "expected restricted FUSE directory of the slot's mode",
        ));
    }
    Ok(())
}
struct Slot {
    name: &'static str,
    under: File,
    root: File,
    path: PathBuf,
    read_only: bool,
}
/// One stage of a `View`: its directory, FUSE source and superblock mode.
fn plan(view: &View) -> Vec<(&'static str, &'static str, bool)> {
    let mut stages = Vec::new();
    if view.folders > 0 {
        stages.push((FOLDERS_TAG, "iii-folders", true));
    }
    if !view.files.is_empty() {
        // The superblock is read-only iff every file is; each bind has its own.
        stages.push((FILES_TAG, "iii-files", view.files.iter().all(|&ro| ro)));
    }
    stages
}
/// The roots of A's stages, reopened in PID 1's mount namespace.
#[derive(Default)]
pub(super) struct Roots {
    pub folders: Option<File>,
    pub files: Option<File>,
}
/// A's private FUSE stages, `<scratch>/jail-grant-stage/{folders,files}`:
/// one read-only folders stage whose entries are the folders, and one files
/// stage whose entries are the exact files, each in its slot's mode.
pub(super) struct Stage {
    scratch: File,
    slots: Vec<Slot>,
    dir: PathBuf,
}
impl Stage {
    pub fn create(scratch: RawFd, ctl: RawFd, view: &View) -> io::Result<Self> {
        let stages = plan(view);
        if stages.is_empty() {
            return Err(unsupported("no private view to stage"));
        }
        mount(
            "none",
            Path::new("/"),
            None,
            libc::MS_PRIVATE | libc::MS_REC,
            None,
        )?;
        let scratch = at("stage scratch", local_dir(scratch))?;
        let dir = Path::new(&descriptor(scratch.as_raw_fd())).join("jail-grant-stage");
        at("stage directory", fs::create_dir(&dir))?;
        // This directory's contents are visible only inside A's mount namespace.
        mount(
            "tmpfs",
            &dir,
            Some("tmpfs"),
            FLAGS & !libc::MS_RDONLY,
            Some("size=64k,mode=0700"),
        )?;
        // Every device first, folders then files: a root's attributes wait
        // for its server, which starts with every device in hand.
        let mut mounted = Vec::with_capacity(stages.len());
        for (name, source, read_only) in stages {
            let path = dir.join(name);
            at(
                format_args!("{name} stage directory"),
                fs::create_dir(&path),
            )?;
            let under = at(format_args!("{name} stage underlay"), pin(&path))?;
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
            mount(source, &path, Some("fuse"), flags(read_only), Some(&opts)).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("private user namespace FUSE mount: {e}"),
                )
            })?;
            at(
                format_args!("send {name} stage device"),
                sys::send_fd(ctl, frame::DEVICE, device.as_raw_fd()),
            )?;
            drop(device); // helper loss must disconnect kernel requests
            mounted.push((name, path, under, read_only));
        }
        let slots = mounted
            .into_iter()
            .map(|(name, path, under, read_only)| {
                let root = at(format_args!("{name} stage root open"), pin(&path))?;
                at(
                    format_args!("{name} stage root"),
                    verify_root(&root, read_only),
                )?;
                if at(format_args!("{name} stage mount"), mnt(&root))? == mnt(&under)? {
                    return Err(unsupported("no distinct stage mount"));
                }
                Ok(Slot {
                    name,
                    under,
                    root,
                    path,
                    read_only,
                })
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
    /// The stage roots, reopened in PID 1's own mount namespace.
    pub fn enter_guest(&self, args: &super::Args) -> io::Result<Roots> {
        // A retains its staging namespace for the non-lazy unmount.
        step(sys::check(
            unsafe { libc::unshare(libc::CLONE_NEWNS) },
            "private guest mount namespace",
        ))?;
        Self::prepare_dirs(args)?;
        let mut roots = Roots::default();
        for s in &self.slots {
            let name = s.name;
            let root = at(
                format_args!("guest {name} stage"),
                local_dir(s.root.as_raw_fd()),
            )?;
            at(
                format_args!("guest {name} stage root"),
                verify_root(&root, s.read_only),
            )?;
            if mnt(&root)? == mnt(&s.root)? {
                return Err(unsupported("stage mount was not cloned privately"));
            }
            if name == FOLDERS_TAG {
                roots.folders = Some(root);
            } else {
                roots.files = Some(root);
            }
        }
        Ok(roots)
    }
    /// Every stage, non-lazily, in order: the first failure is the result.
    pub fn remove(self) -> io::Result<()> {
        let Self {
            scratch,
            slots,
            dir,
        } = self;
        for Slot {
            under, root, path, ..
        } in slots
        {
            if mnt(&pin(&path)?)? != mnt(&root)? {
                return Err(unsupported("refuse to unmount a substituted stage"));
            }
            drop(root);
            unmount(&path)?;
            let now = pin(&path)?;
            if mnt(&now)? != mnt(&under)? || identity(&now)? != identity(&under)? {
                return Err(unsupported(
                    "stage did not uncover its pinned underlay",
                ));
            }
        }
        unmount(&dir)?;
        fs::remove_dir(&dir)?;
        drop(scratch);
        Ok(())
    }
}
/// Entry `index` of a stage: a regular file (files) or a directory
/// (folders) on that very FUSE mount, opened path-only without following a
/// link.
pub(super) fn entry(root: &File, index: u32, file: bool) -> io::Result<File> {
    let kind = if file {
        OFlag::empty()
    } else {
        OFlag::O_DIRECTORY
    };
    let entry: File = at(
        format_args!("stage entry {index} lookup"),
        openat2(
            root,
            entry_name(index).as_str(),
            OpenHow::new()
                .flags(OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | kind)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        )
        .map_err(io::Error::from),
    )?
    .into();
    let m = at(
        format_args!("stage entry {index} attributes"),
        entry.metadata(),
    )?;
    if (if file { !m.is_file() } else { !m.is_dir() }) || mnt(&entry)? != mnt(root)? {
        return Err(unsupported(
            "stage entry is not its slot's kind on the stage",
        ));
    }
    Ok(entry)
}
/// As the VM guest: the target shows the leaf's inode on a new, restricted
/// FUSE mount of the slot's mode.
pub(super) fn verify_leaf_bind(leaf: &File, dst: &Path, read_only: bool) -> io::Result<()> {
    let actual = at("exact file target", path_only(dst, OFlag::O_NOFOLLOW))?;
    if !restricted_fuse(&actual, read_only)?
        || !actual.metadata()?.is_file()
        || identity(leaf)? != identity(&actual)?
        || mnt(leaf)? == mnt(&actual)?
    {
        return Err(unsupported("wrong exact file bind identity"));
    }
    Ok(())
}
/// A folder: the target shows the entry's directory on a new, restricted,
/// read-only FUSE mount.
pub(super) fn verify_bind(source: &File, dst: &Path) -> io::Result<()> {
    let actual = pin(dst)?;
    verify_root(&actual, true)?;
    if identity(source)? != identity(&actual)? || mnt(source)? == mnt(&actual)? {
        return Err(unsupported("wrong folder bind identity"));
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
        assert!(args.view.is_empty());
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
    /// This crate runs on musl, whose `O_ACCMODE` includes `O_PATH`: std's
    /// `custom_flags` drops it there. CI also runs these tests on musl; this
    /// check catches the plain form on glibc too.
    #[test]
    fn no_path_only_open_goes_through_std_custom_flags() {
        let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut checked = 0;
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap();
                for call in text.split("custom_flags(").skip(1) {
                    let args = &call[..call.find(')').unwrap_or(call.len())];
                    assert!(
                        !args.contains("O_PATH"),
                        "{}: custom_flags({args})",
                        path.display()
                    );
                }
                checked += 1;
            }
        }
        assert!(checked > 10);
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
        assert!(verify_root(&local, true).is_err());
        assert!(verify_root(&local, false).is_err());
    }
    #[test]
    fn one_stage_per_kind_folders_first_read_only_iff_every_entry_is() {
        let view = |folders, files: &[bool]| View {
            folders,
            files: files.to_vec(),
        };
        assert!(plan(&view(0, &[])).is_empty());
        assert_eq!(plan(&view(32, &[])), [(FOLDERS_TAG, "iii-folders", true)]);
        assert_eq!(
            plan(&view(2, &[true, false])),
            [
                (FOLDERS_TAG, "iii-folders", true),
                (FILES_TAG, "iii-files", false)
            ]
        );
        assert_eq!(
            plan(&view(0, &[true; 1024])),
            [(FILES_TAG, "iii-files", true)]
        );
    }
    #[test]
    fn a_stage_or_bind_has_exactly_its_slots_mode() {
        let always = FsFlags::ST_NOEXEC | FsFlags::ST_NODEV | FsFlags::ST_NOSUID;
        let ro = always | FsFlags::ST_RDONLY;
        assert!(restricted(ro, true));
        assert!(restricted(always, false));
        // A writable mount for a read-only slot, and the reverse.
        assert!(!restricted(always, true));
        assert!(!restricted(ro, false));
        // Each restriction is required in both modes.
        for flag in [FsFlags::ST_NOEXEC, FsFlags::ST_NODEV, FsFlags::ST_NOSUID] {
            assert!(!restricted(ro - flag, true));
            assert!(!restricted(always - flag, false));
        }
        assert_eq!(flags(true), FLAGS);
        assert_eq!(flags(false), FLAGS & !libc::MS_RDONLY);
        assert_eq!(flags(false) & libc::MS_RDONLY, 0);
    }
}
