//! Runtime resolution of libkrunfw shared library and iii-init binary locations.
//!
//! macOS looks up no libkrunfw: every VM boots the kernel linked into the
//! binary ([`super::static_kernel`]), and the lookups below find nothing.
//!
//! On Linux, libkrunfw is looked up in order at:
//! 1. `III_LIBKRUNFW_PATH` (a file, loaded as named, or a directory)
//! 2. `~/.iii/lib/` (where the embedded copy is extracted), only when it and
//!    every entry in it are this user's alone to write (Rev 3.6f)
//! 3. System paths (`/usr/lib`, `/usr/local/lib`)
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
/// `__vm-boot` child loads libkrunfw from it by its full path: who can write
/// an entry chooses code that child runs. Round 4: `~/.iii` and the folders
/// above it take the 3.6d rule (`home_folders`), or one who can write there
/// could swap the folder; a link's target must be this user's or root's
/// (`link_fault`); an entry removed during the scan is skipped.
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
        let Ok(entry) = entry else {
            return Some("cannot be read".into());
        };
        #[cfg(test)]
        BEFORE_ENTRY.with(|hook| hook.get().map(|f| f(&entry.path())));
        let m = match entry.metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Some("cannot be read".into()),
            Ok(m) => m,
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let link = m.file_type().is_symlink();
        if !entry_strict(m.uid(), m.mode(), link) {
            return Some(format!(
                "holds `{name}`, which another user owns or the group or others can write; \
                 remove it"
            ));
        }
        if let Some(fault) = link.then(|| link_fault(&entry.path())).flatten() {
            return Some(format!(
                "holds `{name}`, a link whose target {fault}; remove it"
            ));
        }
    }
    None
}

// Test hook: runs before each entry of the firmware folder is read.
#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_ENTRY: std::cell::Cell<Option<fn(&Path)>> =
        const { std::cell::Cell::new(None) };
}

/// Round 4: why the target of `link`, an entry of the firmware folder, is
/// not used, or `None` when it may be (or the link was removed). Review
/// round 3: the link is resolved by the walk of the state folder
/// (`host_file`), never by `canonicalize`: each link on the way, the entry
/// itself first, is read from the proven folder that holds it, so every
/// folder on every chain takes the 3.6d rule, or one who can write there
/// could swap a link or a folder. The file it ends on takes
/// `target_strict`. A link whose target is missing is refused: who can
/// make that path chooses the target.
fn link_fault(link: &Path) -> Option<String> {
    use crate::sandbox_daemon::SandboxError;
    let st = match crate::worker_vm::host_file(
        link,
        "a link target in `~/.iii/lib`",
        "a folder on the path of a link target in `~/.iii/lib`",
    ) {
        Err(SandboxError::StateFolderRefused(why)) => {
            return Some(format!("is in a folder that cannot be used: {why}"));
        }
        Err(_) if std::fs::symlink_metadata(link).is_err() => return None,
        Err(_) => return Some("cannot be resolved".into()),
        Ok(st) => st,
    };
    #[allow(clippy::useless_conversion)]
    let mode = u32::from(st.st_mode);
    if !target_strict(st.st_uid, mode) {
        return Some(
            "is owned by a user other than this one or root, or the group or others can write"
                .into(),
        );
    }
    None
}

/// The target of a link in the firmware folder: this user's or root's (a
/// root file is as trusted as the system library folders), with no group or
/// other write. An entry in the folder itself stays this user's only.
fn target_strict(uid: u32, mode: u32) -> bool {
    mode & 0o022 == 0 && (uid == 0 || entry_strict(uid, mode, false))
}

/// An entry of the firmware folder: this user's, with no group or other
/// write; a link's mode means nothing.
fn entry_strict(uid: u32, mode: u32, link: bool) -> bool {
    crate::cli::rootfs_cache::strict(uid, if link { 0 } else { mode })
}

/// Resolve the libkrunfw file to load: [`libkrunfw_choice`], or `None`
/// (always on macOS).
pub fn resolve_libkrunfw_file() -> Option<PathBuf> {
    libkrunfw_choice().ok()
}

/// The libkrunfw file to load, by its full path, or why there is none (a
/// text that names no path). Checks (in order): the `III_LIBKRUNFW_PATH`
/// override, which must be absolute; `~/.iii/lib/`, only when
/// [`lib_dir_fault`] finds none (its reason goes to the log and the text);
/// the system paths. macOS: never a file ([`STATIC_KERNEL`]).
pub(crate) fn libkrunfw_choice() -> Result<PathBuf, String> {
    if cfg!(target_os = "macos") {
        return Err(STATIC_KERNEL.into());
    }
    let filename = libkrunfw_filename();

    // Build list of paths to check
    let env_path = std::env::var("III_LIBKRUNFW_PATH").ok();
    let lib_dir = dirs::home_dir().map(|h| h.join(".iii").join("lib"));

    let system_paths = [Path::new("/usr/lib"), Path::new("/usr/local/lib")];

    resolve_file_with_paths(
        env_path.as_deref(),
        lib_dir.as_deref(),
        &system_paths,
        &filename,
    )
}

/// macOS: why no libkrunfw file is chosen.
pub(crate) const STATIC_KERNEL: &str = "macOS boots the guest kernel linked into the adapter; \
     no libkrunfw file is looked up or loaded";

/// No libkrunfw, and no reason against `~/.iii/lib`.
pub(crate) const NO_LIBKRUNFW: &str = "libkrunfw is not available: no copy in `~/.iii/lib` that \
     only this user can write, and none in III_LIBKRUNFW_PATH or a system library folder";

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
) -> Result<PathBuf, String> {
    // 1. III_LIBKRUNFW_PATH env var: a bare name would make the loader search.
    // An empty one is unset (Compose expands an unset `${VAR}` to it).
    if let Some(env_val) = env_path.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(env_val);
        if !p.is_absolute() {
            return Err(
                "III_LIBKRUNFW_PATH is not an absolute path; set it to the full \
                 path of libkrunfw or of its folder"
                    .into(),
            );
        }
        if p.is_file() {
            return Ok(p);
        }
        if p.is_dir() && p.join(filename).exists() {
            return Ok(p.join(filename));
        }
    }

    // 2. ~/.iii/lib/, then 3. system paths
    let fault = lib_dir.and_then(|dir| Some((dir, lib_dir_fault(dir)?)));
    if let Some((dir, fault)) = &fault {
        tracing::warn!(path = %dir.display(), "{LIB_DIR} {fault}; not used");
    }
    let found = lib_dir
        .filter(|_| fault.is_none())
        .into_iter()
        .chain(system_paths.iter().copied())
        .map(|dir| dir.join(filename))
        .find(|file| file.exists());
    match (found, fault) {
        (Some(file), _) => Ok(file),
        (None, Some((_, fault))) => Err(format!(
            "libkrunfw is not available: {LIB_DIR} {fault}; no other copy is in \
             III_LIBKRUNFW_PATH or a system library folder"
        )),
        (None, None) => Err(NO_LIBKRUNFW.into()),
    }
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
            resolve_file_with_paths(Some(file_path.to_str().unwrap()), None, &[], &filename).ok();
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
        )
        .ok();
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
        )
        .ok();
        assert_eq!(result, Some(sys.path().join(&filename)));

        std::fs::write(env.path().join(&filename), b"fake").unwrap();
        let result = resolve_file_with_paths(
            Some(env.path().to_str().unwrap()),
            None,
            &[sys.path()],
            &filename,
        )
        .ok();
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
        let found = || resolve_file_with_paths(None, Some(&lib), &[], &filename).ok();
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
        // Root owns a link's target, never an entry in the folder itself.
        assert_eq!(entry_strict(0, 0o100644, false), me == 0);
        assert!(target_strict(0, 0o100644) && !target_strict(0, 0o100664));
    }

    /// Round 4: a link's target is this user's or root's with no group or
    /// other write, and its folders take the 3.6d rule; a link to a missing
    /// target is refused.
    #[test]
    fn a_link_target_takes_the_entry_rule() {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let chmod = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
        let tmp = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let lib = tmp.path().join("lib");
        let out = tmp.path().join("out");
        for dir in [&lib, &out] {
            std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        let target = out.join("libkrunfw.so");
        std::fs::write(&target, b"fake").unwrap();
        chmod(&target, 0o755).unwrap();
        std::os::unix::fs::symlink(&target, lib.join("ext.so")).unwrap();
        assert_eq!(lib_dir_fault(&lib), None);
        chmod(&target, 0o775).unwrap();
        assert_eq!(
            lib_dir_fault(&lib).as_deref(),
            Some(
                "holds `ext.so`, a link whose target is owned by a user other than this one or \
                 root, or the group or others can write; remove it"
            )
        );
        chmod(&target, 0o755).unwrap();
        chmod(&out, 0o1777).unwrap();
        assert_eq!(lib_dir_fault(&lib), None, "sticky");
        chmod(&out, 0o777).unwrap();
        assert_eq!(
            lib_dir_fault(&lib).as_deref(),
            Some(
                "holds `ext.so`, a link whose target is in a folder that cannot be used: a \
                 folder on the path of a link target in `~/.iii/lib` is writable by others \
                 without the sticky bit; check its contents, then chmod o-w; remove it"
            )
        );
        chmod(&out, 0o700).unwrap();
        std::fs::remove_file(&target).unwrap();
        assert_eq!(
            lib_dir_fault(&lib).as_deref(),
            Some("holds `ext.so`, a link whose target cannot be resolved; remove it")
        );
        std::fs::remove_file(lib.join("ext.so")).unwrap();
        // A file of root with no group or other write (0644 on every Linux
        // host) is accepted; one of root that others can write is not.
        use std::os::unix::fs::MetadataExt;
        let root = std::fs::metadata("/etc/passwd").unwrap();
        assert_eq!((root.uid(), root.mode() & 0o022), (0, 0), "/etc/passwd");
        std::os::unix::fs::symlink("/etc/passwd", lib.join("root.so")).unwrap();
        assert_eq!(lib_dir_fault(&lib), None);
        let open = std::fs::metadata("/dev/null").unwrap();
        assert_eq!((open.uid(), open.mode() & 0o022), (0, 0o022), "/dev/null");
        std::os::unix::fs::symlink("/dev/null", lib.join("open.so")).unwrap();
        assert_eq!(
            lib_dir_fault(&lib).as_deref(),
            Some(
                "holds `open.so`, a link whose target is owned by a user other than this one or \
                 root, or the group or others can write; remove it"
            )
        );
    }

    /// Review round 3: every chain of a link's target takes the 3.6d rule,
    /// not only the folder of the file it ends on. A link through another
    /// link, or through a folder link, in a folder that others can write is
    /// refused, though the file it ends on is in a private folder.
    #[test]
    fn every_chain_of_a_link_target_takes_the_rule() {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let chmod = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
        let tmp = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let top = tmp.path().canonicalize().unwrap();
        let (lib, open, safe) = (top.join("lib"), top.join("open"), top.join("safe"));
        for dir in [&lib, &open, &safe] {
            std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        let real = safe.join("real.so");
        std::fs::write(&real, b"fake").unwrap();
        chmod(&real, 0o755).unwrap();
        // An intermediate link in `open`, and a folder link in `open`.
        std::os::unix::fs::symlink(&real, open.join("mid.so")).unwrap();
        std::os::unix::fs::symlink(&safe, open.join("dirlink")).unwrap();
        let entry = lib.join("ext.so");
        for target in [open.join("mid.so"), open.join("dirlink/real.so")] {
            let _ = std::fs::remove_file(&entry);
            std::os::unix::fs::symlink(&target, &entry).unwrap();
            assert_eq!(lib_dir_fault(&lib), None, "{target:?}");
            chmod(&open, 0o777).unwrap();
            let fault = lib_dir_fault(&lib);
            chmod(&open, 0o700).unwrap();
            assert_eq!(
                fault.as_deref(),
                Some(
                    "holds `ext.so`, a link whose target is in a folder that cannot be used: \
                     a folder on the path of a link target in `~/.iii/lib` is writable by \
                     others without the sticky bit; check its contents, then chmod o-w; \
                     remove it"
                ),
                "{target:?}"
            );
        }
    }

    /// An empty III_LIBKRUNFW_PATH (Compose expands an unset `${VAR}` to
    /// it) is no override: the lookup goes on, as before push 2.
    #[test]
    fn an_empty_override_is_unset() {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let filename = libkrunfw_filename();
        let tmp = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let lib = tmp.path().join("lib");
        std::fs::DirBuilder::new().mode(0o700).create(&lib).unwrap();
        std::fs::write(lib.join(&filename), b"fake").unwrap();
        std::fs::set_permissions(lib.join(&filename), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let found = resolve_file_with_paths(Some(""), Some(&lib), &[], &filename);
        assert_eq!(found, Ok(lib.join(&filename)));
    }

    /// Round 4: an entry removed during the scan is skipped, not refused.
    #[test]
    fn an_entry_removed_during_the_scan_is_skipped() {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let tmp = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let lib = tmp.path().join("lib");
        std::fs::DirBuilder::new().mode(0o700).create(&lib).unwrap();
        let gone = lib.join(".libkrunfw.so.1");
        std::fs::write(&gone, b"temp").unwrap();
        std::fs::set_permissions(&gone, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(lib_dir_fault(&lib).is_some());
        BEFORE_ENTRY.set(Some(|p| {
            if p.ends_with(".libkrunfw.so.1") {
                let _ = std::fs::remove_file(p);
            }
        }));
        let fault = lib_dir_fault(&lib);
        BEFORE_ENTRY.set(None);
        assert_eq!(fault, None);
        assert!(!gone.exists());
    }

    #[test]
    fn test_resolve_not_found() {
        let result = resolve_file_with_paths(None, None, &[], &libkrunfw_filename()).ok();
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
