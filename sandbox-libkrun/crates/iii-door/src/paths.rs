//! Fixed paths, the AppArmor profile, and the safety check of root-owned
//! paths (design sections 3, 4, 12).
//!
//! ```text
//! /usr/local/libexec/iii/               root:root 0755 (install sets owner and mode)
//!   iii-door                            root:root 0711 (execute only: non-dumpable after exec)
//!   iii-door.trust                      root:root 0644
//! /etc/apparmor.d/iii-door              root:root 0644, PROFILE_TEXT
//! v1 leftovers removed by install/uninstall (profile unloaded before its file is removed):
//!   /usr/local/libexec/iii/iii-jail        /etc/apparmor.d/iii-jail        profile iii-jail
//!   /usr/local/libexec/iii/iii-sealed-vmm  /etc/apparmor.d/iii-sealed-vmm  profile iii-sealed-vmm
//! ```

/// The folder of the installed door.
pub const INSTALL_DIR: &str = "/usr/local/libexec/iii";
/// The installed door.
pub const INSTALLED: &str = "/usr/local/libexec/iii/iii-door";
/// The mode of [`INSTALLED`].
pub const INSTALLED_MODE: u32 = 0o711;
/// The trust file.
pub const TRUST_FILE: &str = "/usr/local/libexec/iii/iii-door.trust";
/// The mode of [`TRUST_FILE`].
pub const TRUST_FILE_MODE: u32 = 0o644;
/// The mode of [`INSTALL_DIR`].
pub const INSTALL_DIR_MODE: u32 = 0o755;

/// The door's file name beside the adapter (written there 0755 from
/// `DOOR_BYTES`), and the AppArmor profile and label name.
pub const DOOR_NAME: &str = "iii-door";
/// The AppArmor profile (and label) name. `iii-jail` reads its own label to
/// know it runs under the door (design section 12, review M2).
pub const PROFILE_NAME: &str = "iii-door";
/// The profile file.
pub const PROFILE_PATH: &str = "/etc/apparmor.d/iii-door";
/// The profile, byte for byte: the form Ubuntu ships for programs that need
/// a user namespace.
pub const PROFILE_TEXT: &str = "\
# Written by `iii-door install`. Lets the iii signed door, and the signed
# payloads it runs in place, create a user namespace and keep its
# capabilities there.
abi <abi/4.0>,
include <tunables/global>

profile iii-door /usr/local/libexec/iii/iii-door flags=(unconfined) {
  userns,

  include if exists <local/iii-door>
}
";
/// `apparmor_parser`, by absolute path, run with an empty environment.
pub const APPARMOR_PARSER: &str = "/usr/sbin/apparmor_parser";
/// The kernel's list of loaded profiles (`name (mode)` per line).
pub const APPARMOR_PROFILES: &str = "/sys/kernel/security/apparmor/profiles";
/// Write a profile name here to unload it.
pub const APPARMOR_REMOVE: &str = "/sys/kernel/security/apparmor/.remove";
/// `Y` when AppArmor is on.
pub const APPARMOR_ENABLED: &str = "/sys/module/apparmor/parameters/enabled";
/// `1` when unprivileged user namespaces need a profile: the host needs the door.
pub const RESTRICT_USERNS: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
/// `0` lets `aa-exec -p iii-door` give the label to any program (design
/// section 1, review L3): `adapter::info` adds a note.
pub const RESTRICT_UNCONFINED: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_unconfined";
/// `2` forbids every memfd exec (`DoorError::MemfdNoexec`).
pub const MEMFD_NOEXEC: &str = "/proc/sys/vm/memfd_noexec";
/// `1` makes the door dumpable (`DoorError::Dumpable`).
pub const SUID_DUMPABLE: &str = "/proc/sys/fs/suid_dumpable";
/// The process's own AppArmor label: the new interface first, then the old.
pub const LABEL_FILES: [&str; 2] = [
    "/proc/self/attr/apparmor/current",
    "/proc/self/attr/current",
];

/// A v1 root-step copy that `install` and `uninstall` remove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V1Copy {
    /// The profile name.
    pub name: &'static str,
    pub installed: &'static str,
    pub profile: &'static str,
}

/// The v1 copies (`iii-init` `jail/install.rs` `COPIES`).
pub const V1_COPIES: [V1Copy; 2] = [
    V1Copy {
        name: "iii-jail",
        installed: "/usr/local/libexec/iii/iii-jail",
        profile: "/etc/apparmor.d/iii-jail",
    },
    V1Copy {
        name: "iii-sealed-vmm",
        installed: "/usr/local/libexec/iii/iii-sealed-vmm",
        profile: "/etc/apparmor.d/iii-sealed-vmm",
    },
];

/// Why a path that must be root's is not safe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootPath {
    /// The path does not exist (`ENOENT` on the last part only).
    Absent,
    /// The last part is not a regular file, or is a symlink.
    NotRegular,
    /// The file is not owned by uid 0.
    NotRootOwned,
    /// The file has a group or other write bit.
    Writable,
    /// The file has a set-ID bit.
    SetId,
    /// A folder from `/` down is not root-owned, has a group or other write
    /// bit, or is a symlink.
    UnsafeFolder,
    /// Another error (`EACCES`, `EIO`, …).
    Unreadable,
}

/// Check `path` (absolute) and every folder above it: each folder is a real
/// folder (no symlink), owned by uid 0, with no group or other write bit; the
/// last part is a regular file (`O_NOFOLLOW`), owned by uid 0, with no group or
/// other write bit and no set-ID bit. Used by the door on [`TRUST_FILE`] and
/// by the adapter on [`INSTALLED`] (review M4). `mode & 0o111` is the
/// caller's to check.
///
/// The walk opens each part with `O_PATH|O_NOFOLLOW` relative to the folder
/// above it (no second lookup of the whole path). A part that does not exist
/// under folders that passed is [`RootPath::Absent`]: only root could create
/// it there. A path that is not absolute, or has a `..` part, is
/// [`RootPath::Unreadable`].
#[cfg(target_os = "linux")]
pub fn check_root_path(path: &std::path::Path) -> Result<std::fs::Metadata, RootPath> {
    let (folder, name) = walk::split(path).ok_or(RootPath::Unreadable)?;
    let dir = walk::folders(std::path::Path::new("/"), &folder, 0)?;
    let file = walk::open_last(&dir, name)?;
    let meta = file.metadata().map_err(|_| RootPath::Unreadable)?;
    {
        use std::os::unix::fs::MetadataExt;
        root_file_decision(meta.mode(), meta.uid(), 0)?;
    }
    Ok(meta)
}

#[cfg(any(target_os = "linux", test))]
/// The decision on a folder of the chain: `mode` and `uid` from `fstat`,
/// `owner` the uid that must own it (0 outside tests).
pub(crate) fn root_folder_decision(mode: u32, uid: u32, owner: u32) -> Result<(), RootPath> {
    let is_dir = mode & libc_mode::S_IFMT == libc_mode::S_IFDIR;
    if !is_dir || uid != owner || mode & 0o022 != 0 {
        return Err(RootPath::UnsafeFolder);
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
/// The decision on the last part: regular, owned by `owner`, no group or
/// other write bit, no set-ID bit, in that order.
pub(crate) fn root_file_decision(mode: u32, uid: u32, owner: u32) -> Result<(), RootPath> {
    if mode & libc_mode::S_IFMT != libc_mode::S_IFREG {
        return Err(RootPath::NotRegular);
    }
    if uid != owner {
        return Err(RootPath::NotRootOwned);
    }
    if mode & 0o022 != 0 {
        return Err(RootPath::Writable);
    }
    if mode & 0o6000 != 0 {
        return Err(RootPath::SetId);
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
/// The file type bits (the same on every Unix the crate builds for).
mod libc_mode {
    pub const S_IFMT: u32 = 0o170000;
    pub const S_IFDIR: u32 = 0o040000;
    pub const S_IFREG: u32 = 0o100000;
}

/// The descriptor walk behind [`check_root_path`]; `install` uses it with a
/// test-only base folder and owner.
#[cfg(target_os = "linux")]
pub(crate) mod walk {
    use super::{RootPath, root_folder_decision};
    use std::ffi::{CString, OsStr};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Component, Path};

    /// The folder parts and the last part of an absolute path without `.`
    /// or `..` parts.
    pub(crate) fn split(path: &Path) -> Option<(Vec<&OsStr>, &OsStr)> {
        let mut parts = Vec::new();
        let mut components = path.components();
        if components.next() != Some(Component::RootDir) {
            return None;
        }
        for c in components {
            match c {
                Component::Normal(p) => parts.push(p),
                _ => return None,
            }
        }
        let last = parts.pop()?;
        Some((parts, last))
    }

    /// `openat(dir, name, flags)`; `dir` `None` opens `name` as given.
    pub(crate) fn openat(
        dir: Option<&OwnedFd>,
        name: &OsStr,
        flags: i32,
    ) -> std::io::Result<OwnedFd> {
        let name = CString::new(name.as_bytes())
            .map_err(|_| std::io::Error::from_raw_os_error(libc::EINVAL))?;
        let dirfd = dir.map_or(libc::AT_FDCWD, |d| d.as_raw_fd());
        // SAFETY: a NUL-terminated name; the result is checked.
        let fd = unsafe { libc::openat(dirfd, name.as_ptr(), flags | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a descriptor this call just opened.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// `fstat` of a descriptor: (mode, uid).
    pub(crate) fn mode_uid(fd: &OwnedFd) -> std::io::Result<(u32, u32)> {
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fstat writes the whole struct on success.
        if unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: fstat succeeded.
        let st = unsafe { st.assume_init() };
        Ok((st.st_mode, st.st_uid))
    }

    /// Open `base` and each of `folders` below it with
    /// `O_PATH|O_DIRECTORY|O_NOFOLLOW` (`base` itself may not be a symlink
    /// either), checking each with [`root_folder_decision`] for `owner`.
    /// Returns the last folder. A missing part is [`RootPath::Absent`].
    pub(crate) fn folders(
        base: &Path,
        folders: &[&OsStr],
        owner: u32,
    ) -> Result<OwnedFd, RootPath> {
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut dir = openat(None, base.as_os_str(), flags).map_err(folder_error)?;
        check(&dir, owner)?;
        for name in folders {
            dir = openat(Some(&dir), name, flags).map_err(folder_error)?;
            check(&dir, owner)?;
        }
        Ok(dir)
    }

    fn check(dir: &OwnedFd, owner: u32) -> Result<(), RootPath> {
        let (mode, uid) = mode_uid(dir).map_err(|_| RootPath::Unreadable)?;
        root_folder_decision(mode, uid, owner)
    }

    fn folder_error(e: std::io::Error) -> RootPath {
        match e.raw_os_error() {
            Some(libc::ENOENT) => RootPath::Absent,
            // A symlink (O_NOFOLLOW) or a file where a folder must be.
            Some(libc::ELOOP | libc::ENOTDIR) => RootPath::UnsafeFolder,
            _ => RootPath::Unreadable,
        }
    }

    /// The last part, `O_PATH|O_NOFOLLOW`: a symlink is opened as itself
    /// (and then refused as not regular).
    pub(crate) fn open_last(dir: &OwnedFd, name: &OsStr) -> Result<std::fs::File, RootPath> {
        match openat(Some(dir), name, libc::O_PATH | libc::O_NOFOLLOW) {
            Ok(fd) => Ok(std::fs::File::from(fd)),
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Err(RootPath::Absent),
            Err(_) => Err(RootPath::Unreadable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_names_the_installed_door() {
        assert!(PROFILE_TEXT.contains(&format!(
            "profile {PROFILE_NAME} {INSTALLED} flags=(unconfined) {{\n  userns,\n"
        )));
        assert!(PROFILE_TEXT.contains(&format!("include if exists <local/{PROFILE_NAME}>")));
        assert_eq!(
            std::path::Path::new(INSTALLED).parent().unwrap().to_str(),
            Some(INSTALL_DIR)
        );
        assert_eq!(
            std::path::Path::new(TRUST_FILE).parent().unwrap().to_str(),
            Some(INSTALL_DIR)
        );
    }

    #[test]
    fn folder_decisions() {
        let dir = 0o040000;
        assert_eq!(root_folder_decision(dir | 0o755, 0, 0), Ok(()));
        assert_eq!(root_folder_decision(dir | 0o700, 0, 0), Ok(()));
        for (mode, uid) in [
            (dir | 0o775, 0),
            (dir | 0o757, 0),
            (dir | 0o1777, 0),
            (dir | 0o755, 1000),
            (0o100755, 0),
            (0o120777, 0),
        ] {
            assert_eq!(
                root_folder_decision(mode, uid, 0),
                Err(RootPath::UnsafeFolder),
                "{mode:o} {uid}"
            );
        }
        assert_eq!(root_folder_decision(dir | 0o755, 1000, 1000), Ok(()));
    }

    #[test]
    fn file_decisions() {
        let reg = 0o100000;
        assert_eq!(root_file_decision(reg | 0o644, 0, 0), Ok(()));
        assert_eq!(root_file_decision(reg | 0o711, 0, 0), Ok(()));
        assert_eq!(root_file_decision(reg | 0o600, 0, 0), Ok(()));
        let cases = [
            (0o120777, 0, RootPath::NotRegular),
            (0o040755, 0, RootPath::NotRegular),
            (0o010644, 0, RootPath::NotRegular),
            (reg | 0o644, 1000, RootPath::NotRootOwned),
            (reg | 0o664, 0, RootPath::Writable),
            (reg | 0o646, 0, RootPath::Writable),
            (reg | 0o4755, 0, RootPath::SetId),
            (reg | 0o2755, 0, RootPath::SetId),
            // The order: type, then owner, then write, then set-ID.
            (reg | 0o4777, 1000, RootPath::NotRootOwned),
            (reg | 0o4777, 0, RootPath::Writable),
        ];
        for (mode, uid, want) in cases {
            assert_eq!(
                root_file_decision(mode, uid, 0),
                Err(want),
                "{mode:o} {uid}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn real_paths() {
        use std::path::Path;
        // Root-owned files in root-owned folders (every Linux CI host).
        assert!(check_root_path(Path::new("/etc/passwd")).is_ok());
        assert_eq!(
            check_root_path(Path::new("/etc/iii-door-test-absent")).unwrap_err(),
            RootPath::Absent
        );
        assert_eq!(
            check_root_path(Path::new("/iii-door-test-absent/x")).unwrap_err(),
            RootPath::Absent
        );
        assert_eq!(
            check_root_path(Path::new("/etc")).unwrap_err(),
            RootPath::NotRegular
        );
        for bad in ["etc/passwd", "/etc/../etc/passwd", "/"] {
            assert_eq!(
                check_root_path(Path::new(bad)).unwrap_err(),
                RootPath::Unreadable,
                "{bad}"
            );
        }
        // /proc/self is a symlink: a folder link is refused.
        assert_eq!(
            check_root_path(Path::new("/proc/self/status")).unwrap_err(),
            RootPath::UnsafeFolder
        );
        // A world-writable sticky folder.
        if std::fs::symlink_metadata("/tmp").is_ok_and(|m| m.is_dir()) {
            assert_eq!(
                check_root_path(Path::new("/tmp/iii-door-test")).unwrap_err(),
                RootPath::UnsafeFolder
            );
        }
        // A user's own file: its folders are not root's.
        let dir = std::env::temp_dir().join(format!("iii-door-paths-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("f");
        std::fs::write(&file, b"x").unwrap();
        let got = check_root_path(&file).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        // SAFETY: geteuid has no failure mode.
        if unsafe { libc::geteuid() } != 0 {
            assert_eq!(got, RootPath::UnsafeFolder);
        }
        // A root-owned symlink as the last part.
        for link in ["/etc/localtime", "/etc/mtab", "/etc/os-release"] {
            if std::fs::symlink_metadata(link).is_ok_and(|m| m.file_type().is_symlink()) {
                assert_eq!(
                    check_root_path(Path::new(link)).unwrap_err(),
                    RootPath::NotRegular,
                    "{link}"
                );
            }
        }
        // A set-ID root program, when there is one.
        for setid in ["/usr/bin/passwd", "/usr/bin/su", "/usr/bin/sudo"] {
            let m = std::fs::symlink_metadata(setid);
            if m.is_ok_and(|m| {
                use std::os::unix::fs::MetadataExt;
                m.is_file() && m.uid() == 0 && m.mode() & 0o6022 != 0 && m.mode() & 0o022 == 0
            }) {
                assert_eq!(
                    check_root_path(Path::new(setid)).unwrap_err(),
                    RootPath::SetId,
                    "{setid}"
                );
            }
        }
    }
}
