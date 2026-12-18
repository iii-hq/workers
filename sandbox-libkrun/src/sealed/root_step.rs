//! What the sealed backends take from the root step `sudo <adapter
//! folder>/iii-jail install`: a pinned copy of this build's launcher, or, on a
//! host that restricts user namespaces, a typed refusal before any exec.
//!
//! ```text
//! pin(path) ── root-owned regular file, no group/world write, no set-ID,
//!              executable, bytes == JAIL_BYTES ──> Some(descriptor)
//! required(path) ── no such copy, and AppArmor restricts userns ──> RootStep (S300; private hint 18)
//!                └─ no such copy, no restriction ──> None (run without it)
//! ```
use crate::sealed::control::StartupFailure;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

/// The root step's VMM copy. It runs only [`VMM_MODE`]. Only the sealed VM
/// backend uses it.
#[cfg(any(sealed_vmm_abi, test))]
#[cfg_attr(not(sealed_vmm_abi), allow(dead_code))]
pub(crate) const VMM_HELPER: &str = "/usr/local/libexec/iii/iii-sealed-vmm";
/// The VMM copy's one mode (`vmm_ns.rs` in iii-init).
#[cfg(any(sealed_vmm_abi, test))]
pub(crate) const VMM_MODE: &str = "__vmm-ns-v1";

// The v1 root step below is used only by the sealed VM until the vm part
// moves it to the door; the jail no longer uses it.
#[cfg_attr(not(sealed_vmm_abi), allow(dead_code))]
const ENABLED: &str = "/sys/module/apparmor/parameters/enabled";
#[cfg_attr(not(sealed_vmm_abi), allow(dead_code))]
const RESTRICT: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";

/// The copy at `path` when its bytes are `bytes`, pinned by descriptor: the
/// exec goes through this descriptor, never a second path lookup.
#[cfg_attr(not(sealed_vmm_abi), allow(dead_code))]
pub(crate) fn pin(path: &str, bytes: &[u8]) -> io::Result<Option<File>> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let Ok(mut file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return Ok(None);
    };
    let m = file.metadata()?;
    if !(m.is_file()
        && m.uid() == 0
        && m.mode() & 0o6022 == 0
        && m.mode() & 0o111 != 0
        && m.len() == bytes.len() as u64)
    {
        return Ok(None);
    }
    let mut actual = Vec::new();
    (&mut file)
        .take(bytes.len() as u64 + 1)
        .read_to_end(&mut actual)?;
    Ok((actual == bytes).then_some(file))
}

/// AppArmor is on and a new user namespace keeps no capabilities unless a
/// profile allows it (Ubuntu 24.04 and later).
#[cfg_attr(not(sealed_vmm_abi), allow(dead_code))]
pub(crate) fn userns_restricted() -> bool {
    let read = |path| std::fs::read_to_string(path).ok();
    restricted(read(ENABLED).as_deref(), read(RESTRICT).as_deref())
}

#[cfg_attr(not(sealed_vmm_abi), allow(dead_code))]
fn restricted(enabled: Option<&str>, restrict: Option<&str>) -> bool {
    enabled.map(str::trim) == Some("Y") && restrict.map(str::trim) == Some("1")
}

/// [`pin`], or [`StartupFailure::RootStep`] on a restricting host. `None`:
/// this host needs no copy.
#[cfg_attr(not(sealed_vmm_abi), allow(dead_code))]
pub(crate) fn required(path: &str, bytes: &[u8]) -> io::Result<Option<File>> {
    match pin(path, bytes)? {
        Some(file) => Ok(Some(file)),
        None if userns_restricted() => Err(refused(crate::sealed::door::DoorUnready::Absent)),
        None => Ok(None),
    }
}

/// The typed refusal of a boot owner on a restricting host when the signed
/// door cannot run its payload (S300, with the reason `adapter::info` gives).
pub(crate) fn refused(unready: crate::sealed::door::DoorUnready) -> io::Error {
    io::Error::other(StartupFailure::RootStep(unready.into()))
}

/// The typed refusal inside an I/O error, if it is one.
pub(crate) fn refusal(error: &io::Error) -> Option<StartupFailure> {
    error
        .get_ref()
        .and_then(|e| e.downcast_ref::<StartupFailure>())
        .copied()
        .filter(|f| matches!(f, StartupFailure::RootStep(_)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_paths_and_mode_are_the_launchers() {
        let vmm = include_str!("../../crates/iii-init/src/jail/vmm_ns.rs");
        assert!(vmm.contains(&format!("pub const MODE: &str = \"{VMM_MODE}\";")));
    }

    #[test]
    fn only_apparmor_with_the_userns_restriction_restricts() {
        assert!(restricted(Some("Y\n"), Some("1\n")));
        for (enabled, restrict) in [
            (Some("N\n"), Some("1\n")),
            (Some("Y\n"), Some("0\n")),
            (None, Some("1\n")),
            (Some("Y\n"), None),
            (None, None),
        ] {
            assert!(!restricted(enabled, restrict), "{enabled:?} {restrict:?}");
        }
    }

    #[test]
    fn only_a_root_owned_exact_copy_is_pinned() {
        // A root-owned system binary stands in for an installed copy.
        let path = [
            "/usr/bin/env",
            "/usr/bin/true",
            "/bin/true",
            "/usr/bin/gnutrue",
        ]
        .into_iter()
        .find(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| {
                m.is_file() && m.uid() == 0 && m.mode() & 0o6022 == 0 && m.mode() & 0o111 != 0
            })
        })
        .expect("a root-owned system binary");
        let bytes = std::fs::read(path).unwrap();
        assert!(pin(path, &bytes).unwrap().is_some());
        let mut other = bytes.clone();
        other[0] ^= 1;
        assert!(pin(path, &other).unwrap().is_none());
        assert!(pin(path, &bytes[1..]).unwrap().is_none());
        assert!(pin(path, &[]).unwrap().is_none());
        assert!(
            pin("/nonexistent/iii-sealed-vmm", &bytes)
                .unwrap()
                .is_none()
        );
        // A copy that the service owns, or a link, is not the root step's.
        let dir = tempfile::tempdir().unwrap();
        let mine = dir.path().join("iii-sealed-vmm");
        std::fs::write(&mine, &bytes).unwrap();
        std::fs::set_permissions(&mine, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(pin(mine.to_str().unwrap(), &bytes).unwrap().is_none());
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(path, &link).unwrap();
        assert!(pin(link.to_str().unwrap(), &bytes).unwrap().is_none());
    }

    #[test]
    fn only_the_root_step_refusal_is_recovered_from_an_io_error() {
        use crate::sealed::{control::RootStepReason, door::DoorUnready};
        let refused = refused(DoorUnready::KeyNotTrusted);
        let typed = StartupFailure::RootStep(RootStepReason::KeyNotTrusted);
        assert_eq!(refusal(&refused), Some(typed));
        assert_eq!(refusal(&io::Error::other(StartupFailure::Network)), None);
        assert_eq!(refusal(&io::Error::other("private text")), None);
        assert_eq!(refusal(&io::Error::from(io::ErrorKind::Unsupported)), None);
        assert!(
            refused
                .to_string()
                .starts_with("this host restricts unprivileged user namespaces: root step needed again: the door does not trust this adapter's key: sudo "),
            "{refused}"
        );
    }
}
