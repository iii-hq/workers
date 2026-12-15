//! `sudo iii-jail install`: the one root step on a host that restricts user
//! namespaces (Ubuntu 24.04 and later). It copies this launcher to two
//! root-owned paths and loads one AppArmor profile per path. Each profile
//! lets only its file create a user namespace with its capabilities.
//!
//! ```text
//! <adapter folder>/iii-jail ─┬─ copy ──> /usr/local/libexec/iii/iii-jail       (root, 0755)
//!                            └─ copy ──> /usr/local/libexec/iii/iii-sealed-vmm (root, 0755)
//! /etc/apparmor.d/iii-jail, /etc/apparmor.d/iii-sealed-vmm ── apparmor_parser -r ──> kernel
//! ```
//!
//! The second copy runs only the sealed VMM's namespace step
//! ([`super::vmm_ns`]); the first never runs it.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::Command;

/// Where the root step puts the launcher. The adapter uses this copy when
/// its bytes are the adapter's own launcher.
pub const INSTALLED: &str = "/usr/local/libexec/iii/iii-jail";
/// The profile the root step writes for [`INSTALLED`].
pub const PROFILE: &str = "/etc/apparmor.d/iii-jail";
/// The second copy: the sealed VMM's namespace step only.
pub const VMM_INSTALLED: &str = "/usr/local/libexec/iii/iii-sealed-vmm";
/// The profile the root step writes for [`VMM_INSTALLED`].
pub const VMM_PROFILE: &str = "/etc/apparmor.d/iii-sealed-vmm";

/// One installed copy and its profile.
pub struct InstalledCopy {
    /// The profile name.
    pub name: &'static str,
    pub installed: &'static str,
    pub profile: &'static str,
    /// What the profile's comment says the copy does.
    what: &'static str,
}

/// Both copies, the jail first.
pub const COPIES: [InstalledCopy; 2] = [
    InstalledCopy {
        name: "iii-jail",
        installed: INSTALLED,
        profile: PROFILE,
        what: "the iii sandbox launcher create a\n# user namespace",
    },
    InstalledCopy {
        name: "iii-sealed-vmm",
        installed: VMM_INSTALLED,
        profile: VMM_PROFILE,
        what: "the iii sealed VMM helper create the\n# VMM's user namespace",
    },
];

/// The profile for `copy`: the same form as the profiles Ubuntu ships for
/// programs that need a user namespace (slirp4netns).
pub fn profile_for(copy: &InstalledCopy) -> String {
    let InstalledCopy {
        name,
        installed,
        what,
        ..
    } = copy;
    format!(
        "# Written by `iii-jail install`. Lets {what} and keep its capabilities there.\n\
         abi <abi/4.0>,\n\
         include <tunables/global>\n\
         \n\
         profile {name} {installed} flags=(unconfined) {{\n  userns,\n\n  include if exists <local/{name}>\n}}\n"
    )
}

/// Run as root: both copies, then their profiles when AppArmor is on.
pub fn install() -> Result<(), String> {
    require_root()?;
    let me = std::fs::read("/proc/self/exe").map_err(|e| format!("read this launcher: {e}"))?;
    let dir = Path::new(INSTALLED).parent().expect("a folder");
    std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod {}: {e}", dir.display()))?;
    for copy in &COPIES {
        publish(Path::new(copy.installed), &me)?;
        println!("installed {}", copy.installed);
    }

    if !apparmor_on() {
        println!("AppArmor is off: no profile needed");
        return Ok(());
    }
    for copy in &COPIES {
        let profile = copy.profile;
        std::fs::write(profile, profile_for(copy)).map_err(|e| format!("write {profile}: {e}"))?;
        let status = Command::new("apparmor_parser")
            .args(["-r", profile])
            .status()
            .map_err(|e| format!("run apparmor_parser: {e}"))?;
        if !status.success() {
            return Err(format!("apparmor_parser -r {profile}: {status}"));
        }
        println!("loaded the AppArmor profile {profile}");
    }
    Ok(())
}

/// Write `bytes` to `dest` with mode 0755 whatever the umask (a root umask
/// of 077 would leave a file the adapter's user cannot run), then rename it
/// in place.
fn publish(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = dest.with_file_name(format!(
        ".{}.tmp.{}",
        dest.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&tmp)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, dest)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("write {}: {e}", dest.display())
    })
}

/// The kernel's list of loaded AppArmor profiles.
const LOADED: &str = "/sys/kernel/security/apparmor/profiles";
/// Write a profile name here to unload it.
const REMOVE: &str = "/sys/kernel/security/apparmor/.remove";

/// Whether the kernel's profile list (`name (mode)` per line) has `name`.
fn loaded_in(list: &str, name: &str) -> bool {
    list.lines().any(|line| {
        line.strip_prefix(name)
            .is_some_and(|rest| rest.starts_with(" ("))
    })
}

/// Undo [`install`]. Each profile is unloaded before its file goes: when an
/// unload fails, the file stays and the error says so, so a second run can
/// try again.
pub fn uninstall() -> Result<(), String> {
    require_root()?;
    for copy in &COPIES {
        uninstall_copy(copy)?;
    }
    Ok(())
}

fn uninstall_copy(copy: &InstalledCopy) -> Result<(), String> {
    let InstalledCopy {
        name,
        installed,
        profile,
        ..
    } = copy;
    // A list that cannot be read is an error, not "not loaded": the file
    // must stay while the profile may still be loaded.
    let loaded = apparmor_on()
        && std::fs::read_to_string(LOADED)
            .map(|list| loaded_in(&list, name))
            .map_err(|e| format!("read {LOADED}: {e}; {profile} stays"))?;
    if loaded {
        if Path::new(profile).exists() {
            let status = Command::new("apparmor_parser")
                .args(["-R", profile])
                .status()
                .map_err(|e| format!("run apparmor_parser: {e}; {profile} stays"))?;
            if !status.success() {
                return Err(format!(
                    "apparmor_parser -R {profile}: {status}; {profile} stays"
                ));
            }
        } else {
            std::fs::write(REMOVE, name).map_err(|e| format!("unload {name} ({REMOVE}): {e}"))?;
        }
        println!("unloaded the AppArmor profile {name}");
    }
    if Path::new(profile).exists() {
        std::fs::remove_file(profile).map_err(|e| format!("remove {profile}: {e}"))?;
        println!("removed {profile}");
    }
    if Path::new(installed).exists() {
        std::fs::remove_file(installed).map_err(|e| format!("remove {installed}: {e}"))?;
        println!("removed {installed}");
    }
    Ok(())
}

fn require_root() -> Result<(), String> {
    // SAFETY: geteuid has no failure mode.
    if unsafe { libc::geteuid() } != 0 {
        return Err("run it as root: sudo <adapter folder>/iii-jail install".into());
    }
    Ok(())
}

fn apparmor_on() -> bool {
    std::fs::read_to_string("/sys/module/apparmor/parameters/enabled")
        .is_ok_and(|v| v.trim() == "Y")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reviewed texts; the R7 controller (`.github/r7-ci/grant.sh`)
    /// compiles the same bytes and compares them with the loaded policy.
    const JAIL_TEXT: &str =
        "# Written by `iii-jail install`. Lets the iii sandbox launcher create a
# user namespace and keep its capabilities there.
abi <abi/4.0>,
include <tunables/global>

profile iii-jail /usr/local/libexec/iii/iii-jail flags=(unconfined) {
  userns,

  include if exists <local/iii-jail>
}
";
    const VMM_TEXT: &str =
        "# Written by `iii-jail install`. Lets the iii sealed VMM helper create the
# VMM's user namespace and keep its capabilities there.
abi <abi/4.0>,
include <tunables/global>

profile iii-sealed-vmm /usr/local/libexec/iii/iii-sealed-vmm flags=(unconfined) {
  userns,

  include if exists <local/iii-sealed-vmm>
}
";

    #[test]
    fn each_profile_names_only_its_installed_copy() {
        assert_eq!(profile_for(&COPIES[0]), JAIL_TEXT);
        assert_eq!(profile_for(&COPIES[1]), VMM_TEXT);
        for copy in &COPIES {
            assert_eq!(
                Path::new(copy.installed).parent(),
                Path::new(INSTALLED).parent()
            );
            assert_eq!(copy.profile, format!("/etc/apparmor.d/{}", copy.name));
            assert!(copy.installed.ends_with(copy.name));
        }
    }

    #[test]
    fn the_loaded_profile_is_found_by_its_exact_name() {
        let list = "slirp4netns (unconfined)\niii-jail (unconfined)\n";
        assert!(loaded_in(list, "iii-jail"));
        assert!(!loaded_in(list, "iii-sealed-vmm"));
        assert!(loaded_in("iii-sealed-vmm (unconfined)\n", "iii-sealed-vmm"));
        assert!(!loaded_in("iii-jail-experiment (unconfined)\n", "iii-jail"));
        assert!(!loaded_in("", "iii-jail"));
    }

    #[test]
    fn the_installed_launcher_is_0755_whatever_the_umask() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("iii-jail");
        // umask is per process: change it in a child only.
        // SAFETY: the child writes one file and exits with _exit.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            unsafe { libc::umask(0o077) };
            let ok = publish(&dest, b"launcher").is_ok();
            unsafe { libc::_exit(if ok { 0 } else { 1 }) };
        }
        assert_eq!(crate::jail::sys::wait_for(pid), 0);
        let mode = std::fs::metadata(&dest).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        assert_eq!(std::fs::read(&dest).unwrap(), b"launcher");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
