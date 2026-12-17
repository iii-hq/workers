//! Runtime resolution of libkrunfw shared library and iii-init binary locations.
//!
//! libkrunfw is looked up in order at:
//! 1. `III_LIBKRUNFW_PATH` (a file, loaded as named, or a directory)
//! 2. `~/.iii/lib/` (where the embedded copy is extracted), only when it and
//!    every entry in it are this user's alone to write (Rev 3.6f)
//! 3. System paths (`/usr/lib`, `/usr/local/lib`, Homebrew on macOS)
//!
//! An on-disk iii-init is only taken from `III_INIT_PATH`.

use std::path::{Path, PathBuf};

use super::constants::libkrunfw_filename;

/// Returns the platform-correct environment variable name for the shared library search path.
///
/// - macOS: `DYLD_LIBRARY_PATH`
/// - Linux: `LD_LIBRARY_PATH`
pub fn lib_path_env_var() -> &'static str {
    if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else {
        "LD_LIBRARY_PATH"
    }
}

/// Resolve the directory containing libkrunfw: the parent of
/// [`resolve_libkrunfw_file`].
pub fn resolve_libkrunfw_dir() -> Option<PathBuf> {
    resolve_libkrunfw_file()?.parent().map(Path::to_path_buf)
}

/// `~/.iii/lib` in refusals: never a host path.
pub(crate) const LIB_DIR: &str = "the firmware folder `~/.iii/lib`";

/// Rev 3.6f: why `dir`, the firmware folder, is not used, or `None` when it
/// may be (or is missing). It must be a folder of this user with no group or
/// other write, and so must every entry in it (a link: this user's). The
/// `__vm-boot` child loads libkrunfw from it, with it first in its library
/// search path: who can write an entry chooses code that child runs. Round
/// 4: `~/.iii` and the folders above it take the 3.6d rule
/// (`home_folders`), or one who can write there could swap the folder.
pub(crate) fn lib_dir_fault(dir: &Path) -> Option<String> {
    use crate::cli::rootfs_cache::strict;
    use std::os::unix::fs::MetadataExt;
    let m = match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        m => m,
    };
    if let Some(iii) = dir.parent()
        && let Err(e) = crate::worker_vm::home_folders(iii)
    {
        return Some(format!("cannot be used: {e}"));
    }
    if !m
        .as_ref()
        .is_ok_and(|m| m.is_dir() && strict(m.uid(), m.mode()))
    {
        return Some("is not a folder that only this user can write".into());
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Some("cannot be read".into());
    };
    for entry in entries {
        let Ok((name, m)) = entry.and_then(|e| Ok((e.file_name(), e.metadata()?))) else {
            return Some("cannot be read".into());
        };
        if !entry_strict(m.uid(), m.mode(), m.file_type().is_symlink()) {
            return Some(format!(
                "holds `{}`, which another user owns or the group or others can write; \
                 remove it",
                name.to_string_lossy()
            ));
        }
    }
    None
}

/// An entry of the firmware folder: this user's, with no group or other
/// write; a link's mode means nothing.
fn entry_strict(uid: u32, mode: u32, link: bool) -> bool {
    crate::cli::rootfs_cache::strict(uid, if link { 0 } else { mode })
}

/// Resolve the libkrunfw file to load.
///
/// Checks (in order): env var override, `~/.iii/lib/` (only when
/// [`lib_dir_fault`] finds none), system paths.
/// Returns `None` if the library is not found in any location.
pub fn resolve_libkrunfw_file() -> Option<PathBuf> {
    let filename = libkrunfw_filename();

    // Build list of paths to check
    let env_path = std::env::var("III_LIBKRUNFW_PATH").ok();
    let lib_dir = dirs::home_dir().map(|h| h.join(".iii").join("lib"));

    let system_paths: Vec<&Path> = if cfg!(target_os = "macos") {
        vec![
            Path::new("/usr/lib"),
            Path::new("/usr/local/lib"),
            Path::new("/opt/homebrew/opt/libkrun/lib"),
        ]
    } else {
        vec![Path::new("/usr/lib"), Path::new("/usr/local/lib")]
    };

    resolve_file_with_paths(
        env_path.as_deref(),
        lib_dir.as_deref(),
        &system_paths,
        &filename,
    )
}

/// The on-disk iii-init named by `III_INIT_PATH`, if it is a file. Release
/// builds embed iii-init instead.
pub fn resolve_init_binary() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("III_INIT_PATH")?);
    p.is_file().then_some(p)
}

/// Internal testable resolution function. A file override keeps its own
/// name; every directory supplies the platform `filename`.
fn resolve_file_with_paths(
    env_path: Option<&str>,
    lib_dir: Option<&Path>,
    system_paths: &[&Path],
    filename: &str,
) -> Option<PathBuf> {
    // 1. III_LIBKRUNFW_PATH env var
    if let Some(env_val) = env_path {
        let p = PathBuf::from(env_val);
        if p.is_file() {
            return Some(p);
        }
        if p.is_dir() && p.join(filename).exists() {
            return Some(p.join(filename));
        }
    }

    // 2. ~/.iii/lib/, then 3. system paths
    lib_dir
        .filter(|dir| lib_dir_fault(dir).is_none())
        .into_iter()
        .chain(system_paths.iter().copied())
        .map(|dir| dir.join(filename))
        .find(|file| file.exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_lib_path_env_var() {
        let var = lib_path_env_var();
        if cfg!(target_os = "macos") {
            assert_eq!(var, "DYLD_LIBRARY_PATH");
        } else {
            assert_eq!(var, "LD_LIBRARY_PATH");
        }
    }

    #[test]
    fn test_resolve_env_var_file_path() {
        let tmp = TempDir::new().unwrap();
        let filename = libkrunfw_filename();
        let file_path = tmp.path().join(&filename);
        std::fs::write(&file_path, b"fake").unwrap();

        let result =
            resolve_file_with_paths(Some(file_path.to_str().unwrap()), None, &[], &filename);
        assert_eq!(result, Some(file_path));
    }

    /// A file override with a non-standard name is loaded as named, not
    /// swapped for the platform filename in its directory.
    #[test]
    fn test_resolve_env_var_file_keeps_its_name() {
        let tmp = TempDir::new().unwrap();
        let file_path = tmp.path().join("custom.so");
        std::fs::write(&file_path, b"fake").unwrap();
        let lib = TempDir::new().unwrap();
        std::fs::write(lib.path().join(libkrunfw_filename()), b"fake").unwrap();

        let result = resolve_file_with_paths(
            Some(file_path.to_str().unwrap()),
            Some(lib.path()),
            &[],
            &libkrunfw_filename(),
        );
        assert_eq!(result, Some(file_path));
    }

    #[test]
    fn test_resolve_dir_override_and_fallbacks_use_platform_filename() {
        let filename = libkrunfw_filename();
        let env = TempDir::new().unwrap();
        let sys = TempDir::new().unwrap();
        std::fs::write(sys.path().join(&filename), b"fake").unwrap();

        // An env dir without the library falls through to the system path.
        let result = resolve_file_with_paths(
            Some(env.path().to_str().unwrap()),
            None,
            &[sys.path()],
            &filename,
        );
        assert_eq!(result, Some(sys.path().join(&filename)));

        std::fs::write(env.path().join(&filename), b"fake").unwrap();
        let result = resolve_file_with_paths(
            Some(env.path().to_str().unwrap()),
            None,
            &[sys.path()],
            &filename,
        );
        assert_eq!(result, Some(env.path().join(&filename)));
    }

    /// Rev 3.6f: `~/.iii/lib` is skipped when it, or an entry in it, is not
    /// this user's alone to write: the chain goes on to the system paths.
    #[test]
    fn a_lib_folder_that_others_could_write_is_skipped() {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let chmod = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
        let filename = libkrunfw_filename();
        // 0700 under any umask: the folders above `lib` take the host rule.
        let tmp = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let lib = tmp.path().join("lib");
        std::fs::DirBuilder::new().mode(0o700).create(&lib).unwrap();
        let file = lib.join(&filename);
        std::fs::write(&file, b"fake").unwrap();
        chmod(&file, 0o755).unwrap();
        std::os::unix::fs::symlink(&filename, lib.join("libkrunfw.so")).unwrap();
        let found = || resolve_file_with_paths(None, Some(&lib), &[], &filename);
        assert_eq!(lib_dir_fault(&lib), None);
        assert_eq!(found(), Some(file.clone()));
        for (path, lax, strict) in [
            (&lib, 0o770, 0o700),
            (&file, 0o775, 0o755),
            (&file, 0o757, 0o755),
        ] {
            chmod(path, lax).unwrap();
            assert!(lib_dir_fault(&lib).is_some(), "{lax:o}");
            assert_eq!(found(), None, "{lax:o}");
            chmod(path, strict).unwrap();
        }
        let stray = lib.join("libc.so.6");
        std::fs::write(&stray, b"planted").unwrap();
        chmod(&stray, 0o666).unwrap();
        let fault = lib_dir_fault(&lib).unwrap();
        assert!(fault.starts_with("holds `libc.so.6`"), "{fault}");
        std::fs::remove_file(&stray).unwrap();
        // A link at `~/.iii/lib` itself is not followed.
        let linked = tmp.path().join("linked");
        std::os::unix::fs::symlink(&lib, &linked).unwrap();
        assert!(lib_dir_fault(&linked).is_some());
        assert_eq!(lib_dir_fault(&tmp.path().join("missing")), None);
        // Another user's entry; a link's own mode means nothing.
        let me = unsafe { libc::geteuid() };
        assert!(!entry_strict(me.wrapping_add(1), 0o100755, false));
        assert!(!entry_strict(me.wrapping_add(1), 0o120777, true));
        assert!(entry_strict(me, 0o120777, true));
        assert!(entry_strict(me, 0o100755, false));
    }

    #[test]
    fn test_resolve_not_found() {
        let result = resolve_file_with_paths(None, None, &[], &libkrunfw_filename());
        assert!(result.is_none());
    }

    #[test]
    fn test_resolve_init_binary_env_var() {
        // Held like every other test that touches III_INIT_PATH, so they do not race.
        let _g = crate::cli::test_support::lock_home();
        let tmp = TempDir::new().unwrap();
        let init_path = tmp.path().join("iii-init");
        std::fs::write(&init_path, b"fake-init").unwrap();

        // SAFETY: the env lock above serializes access to the variable.
        unsafe {
            std::env::set_var("III_INIT_PATH", init_path.to_str().unwrap());
        }
        let result = resolve_init_binary();
        unsafe {
            std::env::remove_var("III_INIT_PATH");
        }

        assert_eq!(result, Some(init_path));
    }
}
