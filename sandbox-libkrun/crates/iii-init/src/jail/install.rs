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
    let tmp = format!("{INSTALLED}.tmp.{}", std::process::id());
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(&tmp)
        .map_err(|e| format!("create {tmp}: {e}"))?;
    file.write_all(&me)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("write {tmp}: {e}"))?;
    std::fs::rename(&tmp, INSTALLED).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {tmp}: {e}")
    })?;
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

/// Undo [`install`].
pub fn uninstall() -> Result<(), String> {
    require_root()?;
    if Path::new(PROFILE).exists() {
        if apparmor_on() {
            let _ = Command::new("apparmor_parser")
                .args(["-R", PROFILE])
                .status();
        }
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
}
