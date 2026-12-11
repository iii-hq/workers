//! `sudo iii-jail install`: the one root step of the jail on a host that
//! restricts user namespaces (Ubuntu 24.04 and later). It copies this
//! launcher to a root-owned path and loads an AppArmor profile that lets
//! only that file create a user namespace with its capabilities.
//!
//! ```text
//! <adapter folder>/iii-jail ── copy ──> /usr/local/libexec/iii/iii-jail (root, 0755)
//! /etc/apparmor.d/iii-jail  ── apparmor_parser -r ──> kernel
//! ```

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::Command;

/// Where the root step puts the launcher. The adapter uses this copy when
/// its bytes are the adapter's own launcher.
pub const INSTALLED: &str = "/usr/local/libexec/iii/iii-jail";
/// The profile the root step writes.
pub const PROFILE: &str = "/etc/apparmor.d/iii-jail";

/// The profile for the launcher at `path`: the same form as the profiles
/// Ubuntu ships for programs that need a user namespace (slirp4netns).
pub fn profile_for(path: &str) -> String {
    format!(
        "# Written by `iii-jail install`. Lets the iii sandbox launcher create a\n\
         # user namespace and keep its capabilities there.\n\
         abi <abi/4.0>,\n\
         include <tunables/global>\n\
         \n\
         profile iii-jail {path} flags=(unconfined) {{\n  userns,\n\n  include if exists <local/iii-jail>\n}}\n"
    )
}

/// Run as root: copy, then the profile when AppArmor is on.
pub fn install() -> Result<(), String> {
    require_root()?;
    let me = std::fs::read("/proc/self/exe").map_err(|e| format!("read this launcher: {e}"))?;
    let dir = Path::new(INSTALLED).parent().expect("a folder");
    std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod {}: {e}", dir.display()))?;
    publish(Path::new(INSTALLED), &me)?;
    println!("installed {INSTALLED}");

    if !apparmor_on() {
        println!("AppArmor is off: no profile needed");
        return Ok(());
    }
    std::fs::write(PROFILE, profile_for(INSTALLED)).map_err(|e| format!("write {PROFILE}: {e}"))?;
    let status = Command::new("apparmor_parser")
        .args(["-r", PROFILE])
        .status()
        .map_err(|e| format!("run apparmor_parser: {e}"))?;
    if !status.success() {
        return Err(format!("apparmor_parser -r {PROFILE}: {status}"));
    }
    println!("loaded the AppArmor profile {PROFILE}");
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
/// The name in [`profile_for`].
const NAME: &str = "iii-jail";

/// Whether the kernel's profile list (`name (mode)` per line) has ours.
fn loaded_in(list: &str) -> bool {
    list.lines().any(|line| {
        line.strip_prefix(NAME)
            .is_some_and(|rest| rest.starts_with(" ("))
    })
}

/// Undo [`install`]. The profile is unloaded before its file goes: when the
/// unload fails, the file stays and the error says so, so a second run can
/// try again.
pub fn uninstall() -> Result<(), String> {
    require_root()?;
    // A list that cannot be read is an error, not "not loaded": the file
    // must stay while the profile may still be loaded.
    let loaded = apparmor_on()
        && std::fs::read_to_string(LOADED)
            .map(|list| loaded_in(&list))
            .map_err(|e| format!("read {LOADED}: {e}; {PROFILE} stays"))?;
    if loaded {
        if Path::new(PROFILE).exists() {
            let status = Command::new("apparmor_parser")
                .args(["-R", PROFILE])
                .status()
                .map_err(|e| format!("run apparmor_parser: {e}; {PROFILE} stays"))?;
            if !status.success() {
                return Err(format!(
                    "apparmor_parser -R {PROFILE}: {status}; {PROFILE} stays"
                ));
            }
        } else {
            std::fs::write(REMOVE, NAME).map_err(|e| format!("unload {NAME} ({REMOVE}): {e}"))?;
        }
        println!("unloaded the AppArmor profile {NAME}");
    }
    if Path::new(PROFILE).exists() {
        std::fs::remove_file(PROFILE).map_err(|e| format!("remove {PROFILE}: {e}"))?;
        println!("removed {PROFILE}");
    }
    if Path::new(INSTALLED).exists() {
        std::fs::remove_file(INSTALLED).map_err(|e| format!("remove {INSTALLED}: {e}"))?;
        println!("removed {INSTALLED}");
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

    #[test]
    fn the_profile_names_only_the_installed_launcher() {
        let profile = profile_for(INSTALLED);
        assert!(
            profile
                .contains("profile iii-jail /usr/local/libexec/iii/iii-jail flags=(unconfined) {")
        );
        assert!(profile.contains("  userns,\n"));
        assert!(profile.starts_with("# Written by `iii-jail install`"));
    }

    #[test]
    fn the_loaded_profile_is_found_by_its_exact_name() {
        assert!(loaded_in(
            "slirp4netns (unconfined)\niii-jail (unconfined)\n"
        ));
        assert!(!loaded_in("iii-jail-experiment (unconfined)\n"));
        assert!(!loaded_in(""));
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
