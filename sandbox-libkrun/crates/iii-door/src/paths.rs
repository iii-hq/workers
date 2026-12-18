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
#[cfg(target_os = "linux")]
pub fn check_root_path(path: &std::path::Path) -> Result<std::fs::Metadata, RootPath> {
    let _ = path;
    unimplemented!("iii-door crate: root-owned path chain check")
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
}
