//! Provisioning of libkrunfw and iii-init binaries.
//!
//! Both come from a local override or the compile-time embeds, and fail closed
//! (no download).

use std::path::PathBuf;

use super::constants::{LIBKRUNFW_VERSION, libkrunfw_filename};
use super::resolve::{LIB_DIR, lib_dir_fault, resolve_init_binary, resolve_libkrunfw_dir};
use super::symlinks;

/// Ensure libkrunfw is available.
///
/// Resolution order:
/// 1. Check local resolution chain (env var, `~/.iii/lib/`, system paths)
/// 2. Extract from embedded bytes (compile-time `embed-libkrunfw` feature)
///
/// A copy in `~/.iii/lib/` that differs from the embedded bytes (another build's
/// firmware; the macOS name carries no version) is replaced by the embedded one.
///
/// Rev 3.6f: `~/.iii/lib` is this user's: a group-writable one is set to
/// 0700 with a warning; one of another user, or writable by others, is
/// refused. A copy there that is not strict ([`lib_dir_fault`]) is never
/// loaded: the embedded bytes replace it, or the start is refused.
///
/// Fails closed when neither has it; nothing is downloaded.
///
/// macOS: the kernel is linked into the binary
/// ([`super::static_kernel`]); this only checks that it is, and writes
/// nothing (no `~/.iii/lib`).
pub async fn ensure_libkrunfw() -> anyhow::Result<()> {
    if cfg!(target_os = "macos") {
        return super::static_kernel::require().map_err(anyhow::Error::msg);
    }
    ensure_libkrunfw_from(super::libkrunfw_bytes::LIBKRUNFW_BYTES)
        .await
        .map(drop)
}

async fn ensure_libkrunfw_from(bytes: &[u8]) -> anyhow::Result<PathBuf> {
    // Concurrent first boots in one process would share the pid-named temp file.
    static PROVISIONING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _provisioning = PROVISIONING.lock().await;

    let home_lib = dirs::home_dir().map(|h| h.join(".iii").join("lib"));
    let filename = libkrunfw_filename();
    let private = |dir: &std::path::Path| crate::cli::rootfs_cache::private_folder(dir, LIB_DIR);

    if let Some(lib) = home_lib.as_deref().filter(|d| d.symlink_metadata().is_ok()) {
        private(lib)?;
        remove_stale_copies(lib);
    }
    // Rev 3.6f: a copy there that is not strict; the resolution chain skips it.
    let lax = home_lib
        .as_deref()
        .filter(|d| d.join(&filename).symlink_metadata().is_ok())
        .and_then(lib_dir_fault);

    if let Some(dir) = resolve_libkrunfw_dir().filter(|_| lax.is_none() || bytes.is_empty()) {
        let ours = !bytes.is_empty() && Some(&dir) == home_lib.as_ref();
        if !ours || tokio::fs::read(dir.join(&filename)).await.ok().as_deref() == Some(bytes) {
            tracing::debug!(dir = %dir.display(), "libkrunfw found via resolution chain");
            return Ok(dir);
        }
        tracing::info!(dir = %dir.display(), "replacing libkrunfw extracted by another build");
    }

    if !bytes.is_empty() {
        let lib_dir = home_lib.ok_or_else(|| anyhow::anyhow!("cannot determine home directory"))?;
        private(&lib_dir)?;

        let dest = lib_dir.join(&filename);
        // Write aside, then rename: a running VM keeps the old inode, and macOS kills a
        // process that loads a signed dylib rewritten in place.
        let tmp = lib_dir.join(format!(".{filename}.{}", std::process::id()));

        tracing::info!("extracting embedded libkrunfw to {}", dest.display());
        {
            use std::io::Write;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let _ = std::fs::remove_file(&tmp);
            // 0600 from its creation, under any umask: a crash leaves no
            // entry that the group could write.
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(bytes)?;
            file.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        }
        tokio::fs::rename(&tmp, &dest).await?;

        #[cfg(unix)]
        symlinks::create_libkrunfw_symlinks(&lib_dir);

        if let Some(fault) = lib_dir_fault(&lib_dir) {
            anyhow::bail!("{LIB_DIR} {fault}");
        }

        tracing::debug!(
            version = LIBKRUNFW_VERSION,
            path = %lib_dir.display(),
            "libkrunfw extracted"
        );

        return Ok(lib_dir);
    }

    if let Some(fault) = lax {
        anyhow::bail!("{LIB_DIR} {fault}; libkrunfw is not embedded in this build to replace it");
    }
    Err(NotEmbedded.into())
}

/// [`ensure_libkrunfw`] found no copy, and this build embeds none: the one
/// failure that a rebuild or a copy in `~/.iii/lib` fixes.
#[derive(Debug, thiserror::Error)]
#[error(
    "libkrunfw is not embedded in this build and was not found locally; \
     rebuild with --features embed-libkrunfw"
)]
pub(crate) struct NotEmbedded;

/// Round 4: removes the temporary copies and links
/// (`.libkrunfw.<name>.<pid>`) that an earlier start of this adapter left in
/// `lib`, a private folder, when their process is gone or is this one. An
/// older adapter made the copies under the umask; one the group can write,
/// or a link whose target is gone, would refuse every later start.
fn remove_stale_copies(lib: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(lib) else {
        return;
    };
    let own = std::process::id();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.starts_with(".libkrunfw."))
            .and_then(|n| n.rsplit_once('.'))
            .and_then(|(_, pid)| pid.parse::<i32>().ok())
            .filter(|pid| *pid > 0)
        else {
            continue;
        };
        let gone = || {
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None)
                == Err(nix::errno::Errno::ESRCH)
        };
        let temp = entry
            .file_type()
            .is_ok_and(|t| t.is_file() || t.is_symlink());
        if temp && (pid as u32 == own || gone()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Ensure the iii-init binary is available.
///
/// Resolution order:
/// 1. Check if init is embedded in iii-filesystem (compile-time `embed-init` feature)
/// 2. `III_INIT_PATH`
///
/// Fails closed when neither has it; nothing is downloaded.
///
/// Returns the path to the iii-init binary.
pub async fn ensure_init_binary() -> anyhow::Result<PathBuf> {
    // 1. Check if embedded init is available (non-empty INIT_BYTES)
    if iii_filesystem::init::has_init() {
        tracing::debug!("iii-init is embedded in this build");
        // When embedded, we don't need a file path — the filesystem serves it from memory.
        // Return a sentinel path to indicate "embedded" mode.
        return Ok(PathBuf::from("__embedded__"));
    }

    // 2. III_INIT_PATH
    if let Some(path) = resolve_init_binary() {
        tracing::debug!(path = %path.display(), "iii-init found via resolution chain");
        eprintln!("  \u{2713} Found iii-init at {}", path.display());
        return Ok(path);
    }

    anyhow::bail!(
        "iii-init is not embedded in this build and III_INIT_PATH names no file; \
         run BUILD_TARGET=<host target triple> scripts/build-init.sh and rebuild \
         with --features embed-init"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `f` under a private temporary `HOME` (`TempHome`, which holds the
    /// HOME lock) with both override vars unset, restoring them after.
    fn with_clean_env<T>(f: impl FnOnce() -> T) -> T {
        let _home = crate::cli::test_support::TempHome::new();
        let keys = ["III_LIBKRUNFW_PATH", "III_INIT_PATH"];
        let prior: Vec<_> = keys.iter().map(std::env::var_os).collect();
        // SAFETY: `TempHome` holds TEST_HOME_LOCK, which serializes all env mutation.
        unsafe {
            std::env::remove_var("III_LIBKRUNFW_PATH");
            std::env::remove_var("III_INIT_PATH");
        }
        let out = f();
        for (k, v) in keys.iter().zip(prior) {
            match v {
                Some(v) => unsafe { std::env::set_var(k, v) },
                None => unsafe { std::env::remove_var(k) },
            }
        }
        out
    }

    /// `~/.iii/lib` as the adapter makes it, under any umask.
    #[cfg(not(target_os = "macos"))]
    fn lib_dir() -> std::path::PathBuf {
        let lib = dirs::home_dir().unwrap().join(".iii").join("lib");
        crate::cli::rootfs_cache::private_folder(&lib, LIB_DIR).unwrap();
        lib
    }

    #[cfg(not(target_os = "macos"))]
    fn mode(path: &std::path::Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    }

    #[cfg(not(target_os = "macos"))]
    fn chmod(path: &std::path::Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f)
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn ensure_libkrunfw_replaces_a_copy_extracted_by_another_build() {
        use std::os::unix::fs::MetadataExt;
        with_clean_env(|| {
            let lib = lib_dir();
            let file = lib.join(libkrunfw_filename());
            std::fs::write(&file, b"old firmware").unwrap();
            chmod(&file, 0o755);

            assert_eq!(
                block_on(ensure_libkrunfw_from(b"new firmware")).unwrap(),
                lib
            );
            assert_eq!(std::fs::read(&file).unwrap(), b"new firmware");
            // A matching copy is left alone.
            let ino = std::fs::metadata(&file).unwrap().ino();
            block_on(ensure_libkrunfw_from(b"new firmware")).unwrap();
            assert_eq!(std::fs::metadata(&file).unwrap().ino(), ino);
        });
    }

    /// Two first boots in one daemon provision at once; neither may fail or
    /// leave a temp file behind.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn concurrent_ensure_libkrunfw_calls_all_succeed() {
        with_clean_env(|| {
            // Seeded, so a system-wide libkrunfw cannot satisfy the lookup instead.
            let lib = lib_dir();
            std::fs::write(lib.join(libkrunfw_filename()), b"old firmware").unwrap();
            chmod(&lib.join(libkrunfw_filename()), 0o755);
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()
                .unwrap();
            let results = rt.block_on(async {
                let calls: Vec<_> = (0..16)
                    .map(|_| tokio::spawn(ensure_libkrunfw_from(b"new firmware")))
                    .collect();
                futures::future::join_all(calls).await
            });
            for result in results {
                assert_eq!(result.unwrap().unwrap(), lib);
            }
            assert_eq!(
                std::fs::read(lib.join(libkrunfw_filename())).unwrap(),
                b"new firmware"
            );
            let leftovers: Vec<_> = std::fs::read_dir(&lib)
                .unwrap()
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|name| name.starts_with('.'))
                .collect();
            assert!(leftovers.is_empty(), "{leftovers:?}");
        });
    }

    /// Rev 3.6f: a group-writable `~/.iii/lib` is set to 0700 and kept; a
    /// copy in it that the group or others can write is never loaded but
    /// replaced from the embedded bytes, 0755; one that others can write
    /// with no embedded bytes is refused, unless the system has its own.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_lib_copy_that_others_could_write_is_never_loaded() {
        use std::os::unix::fs::MetadataExt;
        with_clean_env(|| {
            let lib = lib_dir();
            let file = lib.join(libkrunfw_filename());
            std::fs::write(&file, b"new firmware").unwrap();
            chmod(&file, 0o755);
            chmod(&lib, 0o775);
            let ino = std::fs::metadata(&file).unwrap().ino();
            assert_eq!(
                block_on(ensure_libkrunfw_from(b"new firmware")).unwrap(),
                lib
            );
            assert_eq!(mode(&lib), 0o700);
            assert_eq!(
                std::fs::metadata(&file).unwrap().ino(),
                ino,
                "a strict copy loads"
            );
            for lax in [0o775, 0o757] {
                chmod(&file, lax);
                assert_ne!(resolve_libkrunfw_dir(), Some(lib.clone()), "{lax:o}");
                // The copy of this pass: a freed inode of an earlier pass may
                // be given to the new copy, but not this live one.
                let before = std::fs::metadata(&file).unwrap().ino();
                assert_eq!(
                    block_on(ensure_libkrunfw_from(b"new firmware")).unwrap(),
                    lib
                );
                assert_ne!(std::fs::metadata(&file).unwrap().ino(), before, "{lax:o}");
                assert_eq!(mode(&file), 0o755);
            }
            chmod(&file, 0o757);
            let system = resolve_libkrunfw_dir().is_some();
            let refused = block_on(ensure_libkrunfw_from(b""));
            if !system {
                let text = refused.unwrap_err().to_string();
                assert!(
                    text.starts_with("the firmware folder `~/.iii/lib` holds `")
                        && text.ends_with("not embedded in this build to replace it"),
                    "{text}"
                );
            }
        });
    }

    /// Rev 3.6f: a `~/.iii/lib` that others can write, or of another user, is
    /// refused with a text that names no host path, and is left as it is.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_lib_folder_of_others_is_refused() {
        with_clean_env(|| {
            let lib = lib_dir();
            chmod(&lib, 0o777);
            let text = block_on(ensure_libkrunfw_from(b"new firmware"))
                .unwrap_err()
                .to_string();
            assert_eq!(
                text,
                "the firmware folder `~/.iii/lib` is writable by others; check its \
                 contents, then chmod o-w"
            );
            assert_eq!(mode(&lib), 0o777);
            assert!(std::fs::read_dir(&lib).unwrap().next().is_none());
        });
        if unsafe { libc::geteuid() } != 0 {
            let text = crate::cli::rootfs_cache::private_folder(std::path::Path::new("/"), LIB_DIR)
                .unwrap_err()
                .to_string();
            assert!(
                text.starts_with(
                    "the firmware folder `~/.iii/lib` is owned by another user (uid 0)"
                ),
                "{text}"
            );
        }
    }

    /// Round 4: a temporary copy that an earlier start left, which the group
    /// can write, is removed before the scan; one of a live process stays.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_stale_temporary_copy_does_not_block_a_start() {
        with_clean_env(|| {
            let lib = lib_dir();
            let file = lib.join(libkrunfw_filename());
            std::fs::write(&file, b"new firmware").unwrap();
            chmod(&file, 0o755);
            let mut child = std::process::Command::new("true").spawn().unwrap();
            let dead = child.id();
            child.wait().unwrap();
            let temp = |pid: u32| lib.join(format!(".libkrunfw.so.0.0.0.{pid}"));
            for pid in [dead, std::process::id()] {
                std::fs::write(temp(pid), b"old").unwrap();
                chmod(&temp(pid), 0o664);
            }
            // A temporary link left with its target gone.
            let link = lib.join(format!(".libkrunfw.so.{dead}"));
            std::os::unix::fs::symlink("gone", &link).unwrap();
            // One of a live process of another user: kept, so the start is refused.
            let live = temp(1);
            std::fs::write(&live, b"old").unwrap();
            chmod(&live, 0o664);
            let refused = block_on(ensure_libkrunfw_from(b""));
            assert!(!temp(dead).exists() && !temp(std::process::id()).exists());
            assert!(!link.is_symlink());
            assert!(live.exists());
            if resolve_libkrunfw_dir().is_none() {
                let text = refused.unwrap_err().to_string();
                assert!(text.contains("holds `.libkrunfw.so.0.0.0.1`"), "{text}");
            }
            std::fs::remove_file(&live).unwrap();
            assert_eq!(block_on(ensure_libkrunfw_from(b"")).unwrap(), lib);
        });
    }

    /// Round 4: `~/.iii` and every folder above it take the 3.6d rule on the
    /// lib path too. A sticky `~/.iii` passes (review F1), and group write
    /// with a private group (decision 3); one that others can write, or
    /// another owner above, and no copy there is loaded or made.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_lib_path_holds_home_iii_to_the_host_rule() {
        with_clean_env(|| {
            let lib = lib_dir();
            let file = lib.join(libkrunfw_filename());
            std::fs::write(&file, b"new firmware").unwrap();
            chmod(&file, 0o755);
            let iii = lib.parent().unwrap().to_path_buf();
            let check = |ok: bool, why: &str| {
                assert_eq!(lib_dir_fault(&lib).is_none(), ok, "{why}");
                assert_eq!(resolve_libkrunfw_dir() == Some(lib.clone()), ok, "{why}");
                let made = block_on(ensure_libkrunfw_from(b"new firmware"));
                assert_eq!(made.is_ok(), ok, "{why}: {made:?}");
            };
            let gid = std::os::unix::fs::MetadataExt::gid(&std::fs::metadata(&iii).unwrap());
            let group = crate::worker_vm::private_group(gid);
            for (lax, ok) in [
                (0o775, group),
                (0o777, false),
                (0o1777, true),
                (0o700, true),
            ] {
                chmod(&iii, lax);
                check(ok, &format!("{lax:o}"));
            }
            let me = unsafe { libc::geteuid() };
            if me != 0 {
                crate::worker_vm::WALK_EUID.set(Some(me + 1));
                check(false, "another owner");
                crate::worker_vm::WALK_EUID.set(None);
            }
        });
    }

    #[cfg(all(not(has_libkrunfw), not(target_os = "macos")))]
    #[test]
    fn ensure_libkrunfw_fails_closed_without_an_embed() {
        let (found, result) = with_clean_env(|| {
            (
                resolve_libkrunfw_dir().is_some(),
                block_on(ensure_libkrunfw()),
            )
        });
        // A system-wide libkrunfw (e.g. Homebrew) legitimately satisfies the lookup.
        if !found {
            let e = result.unwrap_err();
            assert!(e.to_string().contains("not embedded") && e.is::<NotEmbedded>());
        }
    }

    /// macOS: the kernel linked into the binary is the only one. A start
    /// writes nothing in `~/.iii/lib`, and `III_LIBKRUNFW_PATH`, a copy in
    /// `~/.iii/lib` or a system copy changes nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_provisions_no_file_and_reads_no_override() {
        with_clean_env(|| {
            let lib = dirs::home_dir().unwrap().join(".iii/lib");
            let fresh = block_on(ensure_libkrunfw()).map_err(|e| e.to_string());
            assert!(!lib.exists(), "a start made `~/.iii/lib`");
            let bad = dirs::home_dir().unwrap().join("bad.dylib");
            std::fs::write(&bad, b"not a dylib").unwrap();
            // SAFETY: `with_clean_env` holds the HOME lock and restores the variable.
            unsafe { std::env::set_var("III_LIBKRUNFW_PATH", &bad) };
            assert_eq!(super::super::resolve::resolve_libkrunfw_file(), None);
            let overridden = block_on(ensure_libkrunfw()).map_err(|e| e.to_string());
            assert_eq!(fresh, overridden);
            assert_eq!(fresh.is_ok(), cfg!(has_static_kernel), "{fresh:?}");
            assert!(!lib.exists());
        });
    }

    #[cfg(not(feature = "embed-init"))]
    #[test]
    fn ensure_init_binary_fails_closed_without_an_embed() {
        let result = with_clean_env(|| block_on(ensure_init_binary()));
        let err = result.unwrap_err().to_string();
        assert!(err.contains("not embedded") && err.contains("BUILD_TARGET="));
    }
}
