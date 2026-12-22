// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Rootfs cache.
//!
//! One content-addressable cache at `~/.iii/cache/<slug>/`, keyed on the
//! OCI reference itself. Worker VMs and sandboxes both go through
//! `ensure_rootfs`, so an image pulled for one satisfies the other without
//! re-pulling.

use std::fs::Permissions;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::cli::oci_ref::{canonical_cache_key, pinned_digest};
use crate::cli::worker_manager::oci::{RegistryLimits, pull_rootfs_image, rootfs_slug_for_image};

/// Canonical cache root. All new pulls land under here, keyed by
/// `rootfs_slug_for_image(oci_ref)`.
fn cache_root() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".iii")
        .join("cache")
}

fn euid() -> u32 {
    // SAFETY: geteuid takes no arguments and has no preconditions.
    unsafe { libc::geteuid() }
}

/// Rev 3.6f: a cache entry (the cache folder, a rootfs folder, its
/// `.digest`, its `.erofs`) is owned by this user, with no group or other
/// write. A group member who replaces a cached rootfs changes the worker's
/// code.
pub(crate) fn strict(uid: u32, mode: u32) -> bool {
    uid == euid() && mode & 0o022 == 0
}

/// The cache folder `root`, made 0700 under any umask. It cannot be made
/// again without every image, so an existing one of this user with group
/// write is set to 0700 with a warning (the shared-group known limit). One
/// of another user, or one others can write, is refused: what they put in
/// it would stay. Round 4: `~/.iii` and the folders above it take the 3.6d
/// rule (`home_folders`), or one who can write there could swap the folder.
pub(crate) fn private_cache_root(root: &Path) -> io::Result<()> {
    private_folder(root, "the image cache folder `~/.iii/cache`")
}

/// [`private_cache_root`] for any own folder of the adapter's under `~/.iii`;
/// `shown` names it in a refusal, with no host path.
pub(crate) fn private_folder(root: &Path, shown: &str) -> io::Result<()> {
    // An I/O error (ELOOP for a link) names the folder kind, never the path.
    let named = |e: io::Error| io::Error::new(e.kind(), format!("{shown}: {e}"));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)
        .map_err(named)?;
    if let Some(iii) = root.parent() {
        crate::worker_vm::home_folders(iii)?;
    }
    let dir = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(root)
        .map_err(named)?;
    let m = dir.metadata().map_err(named)?;
    let refuse = |why: String| {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{shown} {why}"),
        ))
    };
    if m.uid() != euid() {
        return refuse(format!(
            "is owned by another user (uid {}); remove it, or make uid {} its owner",
            m.uid(),
            euid()
        ));
    }
    if m.mode() & 0o002 != 0 {
        return refuse("is writable by others; check its contents, then chmod o-w".into());
    }
    if m.mode() & 0o020 != 0 {
        dir.set_permissions(Permissions::from_mode(0o700))
            .map_err(named)?;
        tracing::warn!(folder = shown, "set a group-writable folder to 0700");
    }
    Ok(())
}

/// Canonical on-disk location for `oci_ref`'s rootfs. Two different
/// flows referencing the same image resolve to the same directory.
/// Digest-pinned refs (`foo:tag@sha256:...`) collapse to the unpinned
/// form's dir via `canonical_cache_key` while that dir's digest sidecar
/// lists the pin, so engine-resolved pins never trigger a re-pull of an
/// image the user already added. While that dir is empty a pin pulls into
/// it, so a later unpinned use reuses that pull. Any other pin gets a dir
/// of its own: a changed pin must miss, not be served another digest's
/// rootfs. A digest-only pin (`foo@sha256:...`) names no tag, so it never
/// shares or fills `foo:latest`'s dir.
// shortcut: per-digest dirs are never evicted, add a cache GC if pin churn grows ~/.iii/cache.
pub fn canonical_path(oci_ref: &str) -> PathBuf {
    let shared = shared_path(oci_ref);
    match pinned_digest(oci_ref) {
        Some(pin) if is_populated(&shared) && !pulled_from(&shared, pin) => {
            cache_root().join(rootfs_slug_for_image(oci_ref))
        }
        _ => shared,
    }
}

/// The dir every variant of `oci_ref`, pinned or not, may share.
fn shared_path(oci_ref: &str) -> PathBuf {
    cache_root().join(rootfs_slug_for_image(canonical_cache_key(oci_ref)))
}

/// `<rootfs>.digest`, beside the rootfs: the manifest digests it was
/// pulled from, one per line.
fn digest_path(rootfs: &Path) -> PathBuf {
    let mut name = rootfs.file_name().unwrap_or_default().to_os_string();
    name.push(".digest");
    rootfs.with_file_name(name)
}

/// True if the rootfs at `rootfs` was pulled from manifest `digest`.
fn pulled_from(rootfs: &Path, digest: &str) -> bool {
    std::fs::read_to_string(digest_path(rootfs))
        .is_ok_and(|digests| digests.lines().any(|d| d.eq_ignore_ascii_case(digest)))
}

/// The manifest digest the cached rootfs of `oci_ref` was pulled from: the one
/// the reference resolved to, the first its sidecar lists. `None` when the
/// cache has no sidecar for it, or one that is not `strict` (Rev 3.6f).
pub fn cached_digest(oci_ref: &str) -> Option<String> {
    let path = digest_path(&canonical_path(oci_ref));
    let m = std::fs::symlink_metadata(&path).ok()?;
    if !m.is_file() || !strict(m.uid(), m.mode()) {
        return None;
    }
    let digests = std::fs::read_to_string(path).ok()?;
    digests
        .lines()
        .map(str::trim)
        .find(|d| d.starts_with("sha256:"))
        .map(str::to_string)
}

/// True if `path` looks like a populated OCI rootfs. The `bin/` check
/// catches stub directories left behind by a failed pull — every sane
/// Linux image ships `/bin/sh`, so a rootfs with no `bin/` is either
/// mid-extract or arch-mismatched.
pub fn is_populated(path: &Path) -> bool {
    path.exists() && path.join("bin").exists()
}

/// The populated cache path for `oci_ref`, or `None` on a miss. Rev 3.6f:
/// a rootfs or `.digest` that is not `strict` is a miss, so `ensure_rootfs`
/// pulls it again with strict modes. Round 4: a cache folder that is
/// refused (`private_cache_root`) is an error, not a miss: its text names
/// the reason and no path.
pub fn resolve_cached(oci_ref: &str) -> io::Result<Option<PathBuf>> {
    let root = cache_root();
    if !root.is_dir() {
        return Ok(None);
    }
    private_cache_root(&root)?;
    let canonical = canonical_path(oci_ref);
    // A pull can fill the shared dir with another digest after a pin chose it as empty: in that
    // dir, the digest of what is there now decides. A miss makes `ensure_rootfs` take the lock.
    let own = canonical == cache_root().join(rootfs_slug_for_image(oci_ref));
    let right = |pin| own || pulled_from(&canonical, pin);
    let hit =
        is_populated(&canonical) && kept(&canonical) && pinned_digest(oci_ref).is_none_or(right);
    Ok(hit.then_some(canonical))
}

/// Round 4: `e`, a cache error whose text names no path, with `what` the
/// adapter tried; `path` goes to the log only.
fn cache_error(what: &str, path: &Path, e: impl std::fmt::Display) -> anyhow::Error {
    tracing::warn!(path = %path.display(), error = %e, "{what}");
    anyhow::anyhow!("{what}: {e}")
}

fn kept(rootfs: &Path) -> bool {
    let entry = |p: &Path| std::fs::symlink_metadata(p).map(|m| strict(m.uid(), m.mode()));
    entry(rootfs).unwrap_or(false)
        && entry(&digest_path(rootfs)).unwrap_or_else(|e| e.kind() == io::ErrorKind::NotFound)
}

/// Rev 3.6f: a pulled rootfs folder is 0755 under any umask (it is the
/// guest's `/`, so it stays readable), and its `.digest` is 0600.
fn finish_pull(dest: &Path, digests: &[String]) -> io::Result<()> {
    std::fs::set_permissions(dest, Permissions::from_mode(0o755))?;
    let digest_file = digest_path(dest);
    // Without the sidecar a pinned ref only misses this dir and pulls its own.
    if let Err(e) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&digest_file)
        .and_then(|mut f| io::Write::write_all(&mut f, digests.join("\n").as_bytes()))
    {
        tracing::warn!(path = %digest_file.display(), error = %e, "failed to record the rootfs digest");
    }
    Ok(())
}

/// Rev 3.6f: a rootfs of another user is never pulled over or removed.
fn refuse_foreign(dest: &Path) -> Result<()> {
    if std::fs::symlink_metadata(dest).is_ok_and(|m| m.uid() != euid()) {
        let name = dest.file_name().unwrap_or_default().to_string_lossy();
        bail!("the cached rootfs `~/.iii/cache/{name}` is owned by another user; remove it");
    }
    Ok(())
}

/// Lock file guarding one image's pull. Lives beside the rootfs
/// directories rather than inside one, because the pull begins by
/// deleting that directory. Pinned and unpinned variants share it, so
/// which dir `canonical_path` picks cannot change while it is held.
fn lock_path_for_image(oci_ref: &str) -> PathBuf {
    let mut path = shared_path(oci_ref);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "rootfs".to_string());
    path.set_file_name(format!("{name}.lock"));
    path
}

/// Take the per-image pull lock, waiting for any other holder to finish.
///
/// Acquired on a blocking thread, like the bundle installer's staging
/// lock: `fslock` blocks on a syscall and the async runtime must not.
/// The lock is released when the guard drops, and by the kernel if the
/// process dies, so a crashed pull does not wedge the next one.
async fn lock_for_image(oci_ref: &str) -> Result<fslock::LockFile> {
    let lock_path = lock_path_for_image(oci_ref);
    if let Some(parent) = lock_path.parent() {
        private_cache_root(parent)
            .map_err(|e| cache_error("could not prepare the image cache folder", parent, e))?;
    }
    tokio::task::spawn_blocking(move || -> Result<fslock::LockFile> {
        let failed = |e| cache_error("could not take the image pull lock", &lock_path, e);
        let mut lock = fslock::LockFile::open(&lock_path).map_err(failed)?;
        lock.lock_with_pid().map_err(failed)?;
        Ok(lock)
    })
    .await
    .context("the rootfs pull lock task panicked")?
}

/// Ensure a populated rootfs exists for `oci_ref`; return its on-disk
/// path. `on_pull_start` fires exactly once, only on a cache miss, right
/// before the network pull begins — use it to log "Pulling..." or
/// surface a progress event to the user.
pub async fn ensure_rootfs(oci_ref: &str, on_pull_start: impl FnOnce()) -> Result<PathBuf> {
    let cached = |oci_ref| {
        resolve_cached(oci_ref)
            .map_err(|e| cache_error("the image cache is refused", &cache_root(), e))
    };
    if let Some(cached) = cached(oci_ref)? {
        return Ok(cached);
    }
    // Past this point we are going to delete and re-extract `dest`, so no
    // second caller may be inside the same image's miss path. Two of them
    // (a prefetch and the spawn it was meant to warm, or simply two `iii`
    // processes) would each `remove_dir_all` a directory the other was
    // extracting into, and the survivor would keep a rootfs with another
    // pull's files spliced through it.
    let lock = lock_for_image(oci_ref).await?;
    // Re-check under the lock: whoever held it before us has very likely
    // just finished this exact pull, and re-pulling would throw away a
    // rootfs that is already complete.
    if let Some(cached) = cached(oci_ref)? {
        return Ok(cached);
    }
    on_pull_start();
    let dest = canonical_path(oci_ref);
    refuse_foreign(&dest)?;
    // The disk work runs on blocking threads, which hold the lock: a caller that goes away does
    // not stop them, and the next pull of the image must wait for them.
    let (lock, dest) = tokio::task::spawn_blocking(move || {
        clear_stale(&dest);
        (lock, dest)
    })
    .await
    .context("the rootfs cleanup task panicked")?;
    let pulled = pull_rootfs_image(oci_ref, &RegistryLimits::DEFAULT).await?;
    tokio::task::spawn_blocking(move || {
        let _lock = lock;
        let digests = pulled.extract(&dest)?;
        finish_pull(&dest, &digests)
            .map_err(|e| cache_error("could not set the modes of the pulled rootfs", &dest, e))?;
        Ok(dest)
    })
    .await
    .context("the rootfs extraction task panicked")?
}

/// Removes what an earlier pull left at `dest`.
fn clear_stale(dest: &Path) {
    // Clean any partial-state stub from a prior failed attempt: a
    // dir-exists-but-empty rootfs can confound tar's overwrite logic
    // and fool `is_populated` on the next call.
    if dest.exists() {
        let _ = std::fs::remove_dir_all(dest);
    }
    // Drop any stale sibling `<slug>.erofs` so the freshly extracted rootfs is
    // never paired with an overlay lower built from the previous contents.
    // (ensure_base_erofs also rebuilds on stale mtime; this is the
    // belt-and-suspenders explicit GC at the re-extract boundary.)
    crate::cli::erofs::remove_base_erofs(dest);
    // A stale sidecar must never vouch for whatever this pull leaves.
    let _ = std::fs::remove_file(digest_path(dest));
}

/// A populated rootfs as a pull leaves it (Rev 3.6f), under any umask.
#[cfg(test)]
pub(crate) fn warm(rootfs: &Path) {
    private_cache_root(rootfs.parent().unwrap()).unwrap();
    std::fs::create_dir(rootfs).unwrap();
    std::fs::set_permissions(rootfs, Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir(rootfs.join("bin")).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn populate(dir: &Path) {
        std::fs::create_dir_all(dir.join("bin")).unwrap();
    }

    fn record(rootfs: &Path, digests: &str) {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(digest_path(rootfs))
            .and_then(|mut f| io::Write::write_all(&mut f, digests.as_bytes()))
            .unwrap();
    }

    #[test]
    fn canonical_path_is_slug_based_and_stable() {
        let _g = crate::cli::test_support::lock_home();
        let a = canonical_path("docker.io/library/python:3.13");
        let b = canonical_path("docker.io/library/python:3.13");
        assert_eq!(a, b);
        assert_ne!(a, canonical_path("docker.io/library/python:3.12"));
    }

    /// A pin shares the tag's dir only while that dir was pulled from the
    /// pinned digest; changing the pin used to keep serving the old rootfs.
    #[test]
    fn a_pin_shares_the_tag_dir_only_while_its_digest_matches() {
        let home = crate::cli::test_support::TempHome::new();

        let tag = "docker.io/iiidev/node:latest";
        let (index, platform, other) = (
            format!("sha256:{}", "a".repeat(64)),
            format!("sha256:{}", "b".repeat(64)),
            format!("sha256:{}", "c".repeat(64)),
        );
        let shared = canonical_path(tag);
        let pinned_before_pull = canonical_path(&format!("{tag}@{index}"));
        warm(&shared);
        record(&shared, &format!("{index}\n{platform}"));
        let hit_index = resolve_cached(&format!("{tag}@{index}")).unwrap();
        let hit_platform = resolve_cached(&format!("{tag}@{platform}")).unwrap();
        let hit_other = resolve_cached(&format!("{tag}@{other}")).unwrap();
        let other_path = canonical_path(&format!("{tag}@{other}"));

        assert_eq!(hit_index.as_ref(), Some(&shared));
        assert_eq!(hit_platform.as_ref(), Some(&shared));
        assert_eq!(
            hit_other, None,
            "a changed pin was served another digest's rootfs"
        );
        assert_ne!(other_path, shared);
        assert_eq!(
            pinned_before_pull, shared,
            "a pin's first pull fills the tag's empty dir"
        );
        assert_eq!(
            lock_path_for_image(tag),
            lock_path_for_image(&format!("{tag}@{other}"))
        );
        drop(home);
    }

    /// A pull of another digest that ends while a pin looks in the cache: the pin chose the shared
    /// dir as empty, and must not take what is there now.
    #[test]
    fn a_pin_never_takes_the_dir_that_another_digest_fills_meanwhile() {
        let home = crate::cli::test_support::TempHome::new();
        let tag = "docker.io/iiidev/node:latest";
        let pinned = format!("{tag}@sha256:{}", "a".repeat(64));
        let shared = canonical_path(tag);
        let staged = shared.with_file_name("staged");
        warm(&staged);
        let done = std::sync::atomic::AtomicBool::new(false);
        let wrong = std::thread::scope(|s| {
            s.spawn(|| {
                for _ in 0..20_000 {
                    std::fs::rename(&staged, &shared).unwrap();
                    std::fs::rename(&shared, &staged).unwrap();
                }
                done.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            let mut wrong = 0;
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                wrong += usize::from(resolve_cached(&pinned).unwrap().is_some());
            }
            wrong
        });
        drop(home);
        assert_eq!(wrong, 0, "the pin was served another digest's rootfs");
    }

    /// A digest-only pin pulled first used to fill `repo:latest`'s empty dir,
    /// so the tag was then served that digest whatever `latest` pointed to.
    #[test]
    fn a_digest_only_pin_never_fills_the_latest_dir() {
        let home = crate::cli::test_support::TempHome::new();

        let digest = format!("sha256:{}", "d".repeat(64));
        let pinned = format!("docker.io/iiidev/node@{digest}");
        let pin_dir = canonical_path(&pinned);
        warm(&pin_dir);
        record(&pin_dir, &digest);
        let pin_hit = resolve_cached(&pinned).unwrap();
        let latest_hit = resolve_cached("docker.io/iiidev/node:latest").unwrap();
        let bare_hit = resolve_cached("docker.io/iiidev/node").unwrap();

        drop(home);
        assert_eq!(pin_hit, Some(pin_dir));
        assert_eq!(
            latest_hit, None,
            "the tag was served a digest-only pin's rootfs"
        );
        assert_eq!(bare_hit, None);
    }

    #[test]
    fn the_cached_digest_is_the_one_the_reference_resolved_to() {
        let home = crate::cli::test_support::TempHome::new();
        let tag = "docker.io/iiidev/node:latest";
        let missing = cached_digest(tag);
        let rootfs = canonical_path(tag);
        warm(&rootfs);
        let (index, platform) = (
            format!("sha256:{}", "a".repeat(64)),
            format!("sha256:{}", "b".repeat(64)),
        );
        record(&rootfs, &format!("{index}\n{platform}"));
        let got = cached_digest(tag);
        drop(home);
        assert_eq!(missing, None);
        assert_eq!(got, Some(index));
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    /// Round 4: an I/O error on the cache folder (a link: ELOOP) names the
    /// folder kind and no path.
    #[test]
    fn a_linked_cache_folder_names_its_kind_and_no_path() {
        let _home = crate::cli::test_support::TempHome::new();
        let root = cache_root();
        let elsewhere = root.with_file_name("elsewhere");
        private_folder(&elsewhere, "elsewhere").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &root).unwrap();
        let text = private_cache_root(&root).unwrap_err().to_string();
        assert!(
            text.starts_with("the image cache folder `~/.iii/cache`: ")
                && !text.contains(dirs::home_dir().unwrap().to_str().unwrap()),
            "{text}"
        );
    }

    /// Round 4: a refused cache folder is an error, not a miss.
    #[test]
    fn a_refused_cache_folder_is_no_miss() {
        let _home = crate::cli::test_support::TempHome::new();
        let tag = "docker.io/iiidev/node:latest";
        let rootfs = canonical_path(tag);
        warm(&rootfs);
        assert_eq!(resolve_cached(tag).unwrap(), Some(rootfs.clone()));
        chmod(rootfs.parent().unwrap(), 0o777);
        let text = resolve_cached(tag).unwrap_err().to_string();
        assert_eq!(
            text,
            "the image cache folder `~/.iii/cache` is writable by others; check its contents, \
             then chmod o-w"
        );
    }

    /// Round 4: the cache holds `~/.iii` and every folder above it to the
    /// 3.6d rule: a sticky folder passes (review F1), and group write with
    /// a private group (decision 3); write by others without the sticky
    /// bit, or another owner, refuse with no path.
    #[test]
    fn the_cache_holds_home_iii_to_the_host_rule() {
        let _home = crate::cli::test_support::TempHome::new();
        let root = cache_root();
        let iii = root.parent().unwrap().to_path_buf();
        let home = dirs::home_dir().unwrap();
        private_cache_root(&root).unwrap();
        let gid = std::fs::metadata(&iii).unwrap().gid();
        let group = crate::worker_vm::private_group(gid);
        for (lax, ok) in [
            (0o775, group),
            (0o777, false),
            (0o1777, true),
            (0o700, true),
        ] {
            chmod(&iii, lax);
            match private_cache_root(&root) {
                Ok(()) => assert!(ok, "{lax:o}"),
                Err(e) => {
                    let text = e.to_string();
                    assert!(!ok, "{lax:o}: {text}");
                    let want = match lax {
                        0o775 => {
                            "`~/.iii` is writable by a group that other users share; run \
                             `chmod g-w ~/.iii`"
                        }
                        _ => {
                            "`~/.iii` is writable by others without the sticky bit; check \
                             its contents, then chmod o-w"
                        }
                    };
                    assert_eq!(text, want);
                }
            }
        }
        if euid() != 0 {
            crate::worker_vm::WALK_EUID.set(Some(euid() + 1));
            let foreign = private_cache_root(&root);
            crate::worker_vm::WALK_EUID.set(None);
            let text = foreign.unwrap_err().to_string();
            assert!(
                text.starts_with("a folder above `~/.iii` is owned by another user"),
                "{text}"
            );
            assert!(!text.contains(home.to_str().unwrap()), "{text}");
        }
    }

    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    /// Rev 3.6f: on the layout a umask 002 extract leaves (a 0775 rootfs),
    /// a pull and the base image build end with strict entries, which
    /// `resolve_cached` then serves. An image already there and
    /// group-writable is built again.
    #[test]
    fn a_pull_on_a_umask_002_layout_leaves_strict_entries() {
        let _home = crate::cli::test_support::TempHome::new();
        let tag = "docker.io/iiidev/node:latest";
        let dest = canonical_path(tag);
        private_cache_root(&cache_root()).unwrap();
        assert_eq!(mode(&cache_root()), 0o700);
        std::fs::create_dir_all(dest.join("bin")).unwrap();
        let digest = format!("sha256:{}", "a".repeat(64));
        // As a umask 002 or 077 extract leaves it: the guest's `/` is 0755.
        chmod(&dest, 0o700);
        finish_pull(&dest, std::slice::from_ref(&digest)).unwrap();
        assert_eq!(mode(&dest), 0o755);
        std::fs::remove_file(digest_path(&dest)).unwrap();
        chmod(&dest, 0o775);
        finish_pull(&dest, std::slice::from_ref(&digest)).unwrap();
        assert_eq!(mode(&dest), 0o755);
        assert_eq!(mode(&digest_path(&dest)), 0o600);
        let slug = dest.file_name().unwrap().to_str().unwrap();
        let image = dest.with_file_name(format!("{slug}.erofs"));
        std::fs::write(&image, b"group member's image").unwrap();
        chmod(&image, 0o664);
        let before = std::fs::metadata(&image).unwrap().ino();
        assert_eq!(crate::cli::erofs::ensure_base_erofs(&dest).unwrap(), image);
        assert_eq!(mode(&image), 0o600);
        assert_ne!(std::fs::metadata(&image).unwrap().ino(), before);
        assert_ne!(std::fs::read(&image).unwrap(), b"group member's image");
        assert_eq!(resolve_cached(tag).unwrap(), Some(dest));
    }

    /// Rev 3.6f: a rootfs or `.digest` with group or other write is a miss
    /// (`ensure_rootfs` pulls it again); the cache folder, which cannot be
    /// pulled again, is set 0700 when only its group can write, and refused
    /// when others can or another user owns it.
    #[test]
    fn lax_cache_entries_miss_and_the_cache_folder_is_kept_private() {
        let _home = crate::cli::test_support::TempHome::new();
        let tag = "docker.io/iiidev/node:latest";
        let dest = canonical_path(tag);
        warm(&dest);
        record(&dest, &format!("sha256:{}", "a".repeat(64)));
        assert_eq!(resolve_cached(tag).unwrap(), Some(dest.clone()));
        assert!(cached_digest(tag).is_some());
        for (entry, lax, strict) in [
            (dest.clone(), 0o775, 0o755),
            (digest_path(&dest), 0o660, 0o600),
        ] {
            chmod(&entry, lax);
            assert_eq!(resolve_cached(tag).unwrap(), None, "{lax:o}");
            assert_eq!(mode(&entry), lax, "a miss changes nothing");
            chmod(&entry, strict);
        }
        // A digest a group member could write vouches for nothing.
        chmod(&digest_path(&dest), 0o664);
        assert_eq!(cached_digest(tag), None);
        chmod(&digest_path(&dest), 0o600);
        let root = cache_root();
        chmod(&root, 0o770);
        assert_eq!(resolve_cached(tag).unwrap(), Some(dest.clone()));
        assert_eq!(mode(&root), 0o700);
        chmod(&root, 0o777);
        // Round 4: a refusal, not a miss.
        assert!(resolve_cached(tag).is_err());
        let refused = private_cache_root(&root).unwrap_err().to_string();
        assert_eq!(
            refused,
            "the image cache folder `~/.iii/cache` is writable by others; check its contents, \
             then chmod o-w"
        );
        assert_eq!(mode(&root), 0o777);
        chmod(&root, 0o700);
        if euid() != 0 {
            let refused = private_cache_root(Path::new("/")).unwrap_err().to_string();
            assert!(
                refused.starts_with(
                    "the image cache folder `~/.iii/cache` is owned by another user (uid 0)"
                ),
                "{refused}"
            );
        }
        assert!(!strict(euid() + 1, 0o40755));
        assert!(strict(euid(), 0o40755) && strict(euid(), 0o100600));
        // A rootfs of another user is never pulled over.
        if euid() != 0 {
            let refused = refuse_foreign(Path::new("/")).unwrap_err().to_string();
            assert!(refused.contains("is owned by another user"), "{refused}");
        }
        refuse_foreign(&dest).unwrap();
    }

    #[test]
    fn is_populated_requires_bin_subdir() {
        let td = tempdir().unwrap();
        assert!(!is_populated(td.path()));
        populate(td.path());
        assert!(is_populated(td.path()));
    }

    #[test]
    fn resolve_cached_returns_none_on_total_miss() {
        // Rev 3.6f: `resolve_cached` may set the cache folder private, so
        // never on the runner's own `$HOME`.
        let _home = crate::cli::test_support::TempHome::new();
        let uniq = format!(
            "nonexistent-{}:{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        );
        assert!(resolve_cached(&uniq).unwrap().is_none());
    }

    /// The lock is what stops a prefetch and the spawn it was warming from
    /// deleting each other's half-extracted rootfs. Two holders of the same
    /// image's lock must not overlap; two different images must not block.
    #[tokio::test]
    async fn the_pull_lock_excludes_one_image_and_not_another() {
        let tmp = tempdir().unwrap();
        let lock_a = tmp.path().join("a.lock");
        let lock_b = tmp.path().join("b.lock");

        let mut first = fslock::LockFile::open(&lock_a).unwrap();
        first.lock_with_pid().unwrap();

        // A second holder of the SAME lock waits. `try_lock` is the
        // non-blocking form of what `lock_for_image` does, so a refusal here
        // is exactly the wait a real second caller would take.
        let mut same = fslock::LockFile::open(&lock_a).unwrap();
        assert!(
            !same.try_lock_with_pid().unwrap(),
            "a second caller took the same image's lock while it was held"
        );

        // A different image is unrelated and must not be serialized behind it.
        let mut other = fslock::LockFile::open(&lock_b).unwrap();
        assert!(
            other.try_lock_with_pid().unwrap(),
            "a different image's pull was blocked by an unrelated lock"
        );

        drop(first);
        let mut after = fslock::LockFile::open(&lock_a).unwrap();
        assert!(
            after.try_lock_with_pid().unwrap(),
            "the lock was not released when its holder dropped"
        );
    }

    #[test]
    fn the_lock_file_sits_beside_the_rootfs_it_guards() {
        let _g = crate::cli::test_support::lock_home();
        let dest = canonical_path("docker.io/iiidev/node:latest");
        let lock = lock_path_for_image("docker.io/iiidev/node:latest");
        // Beside, never inside: the pull begins by deleting `dest`.
        assert_eq!(lock.parent(), dest.parent());
        assert_ne!(lock, dest);
        assert!(!lock.starts_with(&dest));
        // Two references to the same image share one lock; two images do not.
        assert_eq!(lock, lock_path_for_image("iiidev/node:latest"));
        assert_ne!(lock, lock_path_for_image("docker.io/iiidev/python:latest"));
    }
}
