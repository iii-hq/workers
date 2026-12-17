// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Legacy restart watcher and shared host-watch helpers.
//!
//! Virtiofs propagates file content and metadata from the host into the
//! guest VM, but inotify events do NOT cross the FUSE boundary — so
//! watchers inside the VM (tsx watch, node --watch, cargo watch, etc.)
//! never fire on host edits unless they opt into polling. Some runtimes
//! (notably tsx 4.x) don't support a polling fallback at all.
//!
//! New VM launches use `source_sync_host`: it reuses the path filters and
//! watch-tree helpers in this module, then forwards file operations into the
//! guest.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use notify::{RecursiveMode, Watcher};

/// Debounce window: collapse rapid writes (editor save-then-rename,
/// multi-file renames, etc.) into one operation.
pub const DEBOUNCE_MS: u64 = 500;

/// Directories whose contents should NEVER trigger a restart. These are
/// the high-churn artifact directories that tooling writes to during
/// normal operation — including during the restart itself, which would
/// otherwise produce an infinite restart loop.
///
/// These match at any depth; [`ROOT_IGNORED_DIR_NAMES`] only as a directory at
/// the worker's root. Both lists, with `.iii`, are what a `path://` worker's
/// copy into the VM leaves out (`local_worker`): a run never installs, so what
/// the build put there must not be overwritten.
pub const IGNORED_DIR_NAMES: &[&str] = &[
    // Node / TypeScript
    "node_modules",
    ".pnpm-store",
    ".parcel-cache",
    ".turbo",
    ".next",
    ".nuxt",
    ".svelte-kit",
    "dist",
    // Rust, Maven
    "target",
    // Python
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    // Go / PHP / Ruby share "vendor"
    "vendor",
    // Ruby
    ".bundle",
    // JVM (Maven, Gradle)
    ".gradle",
    ".m2",
    // .NET
    ".nuget",
    // Elixir / Erlang
    "_build",
    // Generic caches
    ".cache",
    // VCS
    ".git",
    ".svn",
    ".hg",
    // IDE / OS
    ".idea",
    ".vscode",
    ".DS_Store",
    // Where Compose kept its builds and package copies before it moved them to
    // `.iii/build/<c>` and `.iii/workers/<c>` (`.iii` is left out anyway):
    // still ignored, inside a `path://.` worker
    ".build",
    ".workers",
];

/// Build-output names that projects also use for source in nested dirs
/// (`src/pkg/build/`, a Go `internal/deps/`), and for a script at the root (a
/// `build` file): ignored only as a directory at the worker's root, where they
/// are the tool's output (.NET's `obj`, Elixir's `deps`, generic
/// `build`/`out`/`coverage`).
pub const ROOT_IGNORED_DIR_NAMES: &[&str] = &["build", "out", "obj", "coverage", "deps"];

/// O(1) lookup set for ignore-path classification. Built once; hit on
/// every notify event, which can fire thousands of times per second
/// during bulk operations.
static IGNORED_DIR_SET: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| IGNORED_DIR_NAMES.iter().copied().collect());

/// `.iii` holds the project's token, so it never reaches a guest. In any case:
/// macOS's default filesystem resolves `.III` to it. Also with trailing `.` or
/// ` `: vfat, exFAT and CIFS drop those, so `.iii.` names the same folder there.
// shortcut: ASCII case only, so a filesystem that folds more (HFS+ ignores U+200C
// in a name) still resolves a variant; compare the host inode if one ever matters.
pub(crate) fn is_compose_state(name: &[u8]) -> bool {
    let end = name
        .iter()
        .rposition(|&b| b != b'.' && b != b' ')
        .map_or(0, |i| i + 1);
    name[..end].eq_ignore_ascii_case(b".iii")
}

/// The folders of Compose's state under `iii`, a host root's `.iii`, symlinks
/// resolved: `.iii` itself, its `compose/`, and each folder in that (one per
/// namespace, with the token in its `state.json`). The canonical path and the
/// identity (device, inode) of each that is a folder now.
pub(crate) fn compose_state_dirs(iii: &Path) -> Vec<(PathBuf, (u64, u64))> {
    use std::os::unix::fs::MetadataExt;
    let folder = |path: &Path| {
        let meta = std::fs::metadata(path).ok().filter(|m| m.is_dir())?;
        Some((path.canonicalize().ok()?, (meta.dev(), meta.ino())))
    };
    let Some(state) = folder(iii) else {
        return Vec::new();
    };
    let compose = iii.join("compose");
    let mut dirs = vec![state];
    if let Some(found) = folder(&compose) {
        dirs.push(found);
        if let Ok(entries) = std::fs::read_dir(&compose) {
            dirs.extend(entries.flatten().filter_map(|e| folder(&e.path())));
        }
    }
    dirs
}

/// Whether the entry `name` is ignored; `root_dir` when it is a directory
/// directly in the worker's root, where [`ROOT_IGNORED_DIR_NAMES`] apply too.
fn is_ignored_name(name: &OsStr, root_dir: bool) -> bool {
    name.to_str().is_some_and(|s| {
        IGNORED_DIR_SET.contains(s)
            || is_compose_state(s.as_bytes())
            || (root_dir && ROOT_IGNORED_DIR_NAMES.contains(&s))
    })
}

/// Returns true if a notify event on this path should be ignored.
///
/// A path is ignored when any of its components (after stripping the
/// project root prefix) matches [`IGNORED_DIR_NAMES`] or is Compose's state,
/// or its first component matches [`ROOT_IGNORED_DIR_NAMES`] as a directory: a
/// path below it, or the entry itself unless it is a file or a symlink (one
/// that is gone counts as a directory, so its removal never reaches a guest
/// dir the build filled; a removed root `build` script leaves the guest at the
/// next boot's cleanup). This correctly
/// ignores writes deep inside `node_modules/.cache/...` as well as the
/// directory itself.
///
/// Hidden files at the project root (e.g. `.env.local`) are NOT
/// ignored — users frequently edit those and expect a restart. Only
/// named artifact dirs are filtered.
pub fn should_ignore_path(path: &Path, project_root: &Path) -> bool {
    // Outside the root, no component is the root's own entry.
    let (rel, rooted) = match path.strip_prefix(project_root) {
        Ok(rel) => (rel, true),
        Err(_) => (path, false),
    };
    let names: Vec<&OsStr> = rel
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(os) => Some(os),
            _ => None,
        })
        .collect();
    names.iter().enumerate().any(|(depth, os)| {
        let root_dir = rooted
            && depth == 0
            && (names.len() > 1 || !std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir()));
        is_ignored_name(os, root_dir)
    })
}

/// Register non-recursive watches on every directory under `root`
/// EXCEPT those whose name (or any ancestor's name) matches
/// [`IGNORED_DIR_NAMES`]. This prunes inotify watch registration at
/// setup time, avoiding thousands of useless descriptors inside
/// `node_modules`/`target`/`.git` and cutting per-event filter cost
/// (events from ignored subtrees never fire at all).
///
/// Best-effort: permission errors on subdirs are logged and skipped,
/// not propagated. The watcher stays online for the rest of the tree.
pub(crate) fn watch_pruned(
    watcher: &mut notify::RecommendedWatcher,
    root: &Path,
    registered: &mut HashSet<PathBuf>,
) -> anyhow::Result<()> {
    watch_pruned_under(watcher, root, root, registered)
}

/// [`watch_pruned`] from `start`, a directory under the worker's `root`.
fn watch_pruned_under(
    watcher: &mut notify::RecommendedWatcher,
    root: &Path,
    start: &Path,
    registered: &mut HashSet<PathBuf>,
) -> anyhow::Result<()> {
    use std::collections::VecDeque;

    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    queue.push_back(start.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        match watcher.watch(&dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                registered.insert(dir.clone());
            }
            Err(e) => {
                // Detect inotify ENOSPC (io::ErrorKind::StorageFull on
                // stable) and call it out once with an actionable
                // remediation. notify wraps the OS error in its own
                // variants so we match on the error string rather than
                // plumbing through a platform-specific check.
                //
                // ENOSPC is terminal: the kernel's inotify budget is
                // a per-user counter, so every remaining `inotify_add_watch`
                // for this user will fail the same way. Continuing the
                // walk would burn one syscall per dir on large trees
                // (tens of thousands on a monorepo). Abort the walk —
                // the watcher stays online for already-registered dirs,
                // and the user now has an actionable log line.
                let msg = e.to_string();
                if msg.contains("No space left on device")
                    || msg.contains("watch limit")
                    || msg.contains("ENOSPC")
                {
                    tracing::warn!(
                        path = %dir.display(),
                        error = %e,
                        "source watcher: inotify watch budget exhausted — file changes in \
                         some directories will go undetected. Raise the limit with: \
                         `sudo sysctl fs.inotify.max_user_watches=524288` (persist via \
                         /etc/sysctl.d/). Aborting the rest of the walk to avoid a storm \
                         of failing syscalls."
                    );
                    return Ok(());
                }
                tracing::debug!(
                    path = %dir.display(),
                    error = %e,
                    "watch_pruned: skipping unwatchable dir"
                );
                continue;
            }
        }

        let read = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!(
                    path = %dir.display(),
                    error = %e,
                    "watch_pruned: cannot enumerate, skipping children"
                );
                continue;
            }
        };

        for entry in read.flatten() {
            let ft = match entry.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            if is_ignored_name(&entry.file_name(), dir == root) {
                continue;
            }
            queue.push_back(entry.path());
        }
    }

    Ok(())
}

/// Forget the registrations at and under `gone`, the paths of removed or
/// renamed entries. inotify drops a removed dir's watch, and a renamed dir's
/// watch follows its old inode, so a dir later created at the same path is
/// new to the kernel and must not be skipped by [`register_new_dirs`].
pub(crate) fn forget_watches(registered: &mut HashSet<PathBuf>, gone: &BTreeSet<PathBuf>) {
    // Only directories are registered; most removed paths are files.
    let gone: Vec<&PathBuf> = gone.iter().filter(|p| registered.contains(*p)).collect();
    if !gone.is_empty() {
        registered.retain(|dir| !gone.iter().any(|g| dir.starts_with(g)));
    }
}

/// Register [`watch_pruned`] watches on any paths from a burst that turn
/// out to be non-ignored directories, and on their subdirectories. The
/// initial `watch_pruned` pass only covers directories that exist at
/// startup; this catches post-startup `mkdir` calls so edits inside new
/// subdirs don't go silent on Linux. Paths that aren't directories (files, stat errors,
/// ignored-subtree matches) are skipped. Duplicate registrations are
/// harmless — `notify` treats `watch(existing_path)` as a no-op on
/// inotify. Errors are logged at debug level and swallowed so a single
/// unwatchable dir doesn't tear down the watcher.
///
/// macOS FSEvents is inherently recursive and auto-covers new subdirs
/// already, so this call is a no-op there aside from the logging cost.
pub(crate) fn register_new_dirs(
    watcher: &mut notify::RecommendedWatcher,
    paths: &[PathBuf],
    root: &Path,
    registered: &mut HashSet<PathBuf>,
) {
    // `registered` persists across bursts: it's seeded from `watch_pruned`
    // and grown each time we successfully register a new dir. Skipping
    // already-registered paths collapses per-burst work to O(new unique
    // dirs) instead of O(events) — crucial under IDE-save-heavy loops
    // where the same parent directories appear in every burst.
    for p in paths {
        if registered.contains(p) {
            continue;
        }
        // Cheap rejection first — ignored subtrees (node_modules etc.)
        // must never be watched even if they were just created.
        if should_ignore_path(p, root) {
            continue;
        }
        // Use `symlink_metadata` so a user-placed symlink-to-dir in
        // the project doesn't silently register a watch outside the
        // project root. `watch_pruned` already skips symlinks on the
        // initial walk; match its policy here. Errors from stat
        // (file already gone, permission denied, race with delete)
        // are treated as "not a watchable dir".
        match std::fs::symlink_metadata(p) {
            Ok(md) if md.file_type().is_dir() => {}
            _ => continue,
        }
        // Defense-in-depth bounds check: reject any path that isn't
        // under the canonicalized project root before calling
        // `watcher.watch()`. The existing defenses (ignore-filter +
        // symlink rejection) already close today's attack paths, but
        // if a future notify refactor ever surfaces an out-of-root
        // event path (e.g. FSEvents resolving a mount alias), the
        // filter wouldn't catch it. `starts_with` is O(segments) and
        // uses canonical equality since `root` is already canonical
        // (`root_for_filter`); no additional syscall cost.
        if !p.starts_with(root) {
            continue;
        }
        // Walk it, not just watch it: on Linux a moved-in tree or
        // `mkdir -p a/b/c` reports only its top directory.
        if let Err(e) = watch_pruned_under(watcher, root, p, registered) {
            tracing::debug!(
                path = %p.display(),
                error = %e,
                "source watcher: could not register new dir, skipping"
            );
        }
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        PathBuf::from("/proj")
    }

    #[test]
    fn ignores_node_modules_root() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/node_modules"),
            &root()
        ));
    }

    #[test]
    fn ignores_nested_under_node_modules() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/node_modules/foo/bar.js"),
            &root()
        ));
    }

    #[test]
    fn ignores_target() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/target/debug/build.rs"),
            &root()
        ));
    }

    #[test]
    fn ignores_git_dir() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.git/HEAD"),
            &root()
        ));
    }

    /// For `path://.` the worker's dir is the project root, which holds
    /// Compose's build images and package copies.
    #[test]
    fn ignores_compose_build_and_package_dirs() {
        for path in [
            "/proj/.build/link/image.erofs",
            "/proj/.workers/onboarding/index.js",
            "/proj/.build",
        ] {
            assert!(should_ignore_path(&PathBuf::from(path), &root()), "{path}");
        }
        assert!(!should_ignore_path(
            &PathBuf::from("/proj/.builder/x"),
            &root()
        ));
    }

    #[test]
    fn ignores_compose_state_in_any_case() {
        for path in [
            "/proj/.iii/compose/default/state.json",
            "/proj/.III/compose/default/state.json",
            "/proj/sub/.iIi/compose/default/state.json",
            // vfat, exFAT and CIFS drop trailing `.` and ` `.
            "/proj/.iii./compose/default/state.json",
            "/proj/.III . /compose/default/state.json",
        ] {
            assert!(should_ignore_path(&PathBuf::from(path), &root()), "{path}");
        }
    }

    #[test]
    fn does_not_ignore_a_name_that_only_starts_like_compose_state() {
        for path in [
            "/proj/.iiirc",
            "/proj/.iii-prepared",
            "/proj/sub/.iii.bak/a",
        ] {
            assert!(!should_ignore_path(&PathBuf::from(path), &root()), "{path}");
        }
    }

    /// Build-output names hold source in nested dirs: they are ignored at the
    /// worker's root only. The rest are ignored at any depth.
    #[test]
    fn root_only_names_are_ignored_at_the_root_only() {
        for name in ROOT_IGNORED_DIR_NAMES {
            assert!(
                should_ignore_path(&PathBuf::from(format!("/proj/{name}/x")), &root()),
                "{name}"
            );
            assert!(
                !should_ignore_path(
                    &PathBuf::from(format!("/proj/src/pkg/{name}/x.py")),
                    &root()
                ),
                "{name}"
            );
            assert!(!IGNORED_DIR_NAMES.contains(name), "{name} is in both lists");
        }
        assert!(should_ignore_path(
            &PathBuf::from("/proj/src/pkg/node_modules/x"),
            &root()
        ));
        // A path outside the root has no root entry.
        assert!(!should_ignore_path(
            &PathBuf::from("/other/build/x"),
            &root()
        ));
    }

    #[test]
    fn a_root_only_name_matches_a_directory_and_not_a_file() {
        let proj = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(proj.path()).unwrap();
        std::fs::write(root.join("build"), "#!/bin/sh\n").unwrap();
        std::fs::create_dir(root.join("out")).unwrap();
        std::os::unix::fs::symlink("build", root.join("deps")).unwrap();
        // A root `build` script and a symlink are code: they sync.
        assert!(!should_ignore_path(&root.join("build"), &root));
        assert!(!should_ignore_path(&root.join("deps"), &root));
        assert!(should_ignore_path(&root.join("out"), &root));
        assert!(should_ignore_path(&root.join("out/x"), &root));
        // Deleted: taken for a directory; the next boot's cleanup removes a file.
        assert!(should_ignore_path(&root.join("coverage"), &root));
        // `target` and `dist` match at any depth.
        for path in [
            "target",
            "dist/x",
            "tools/cli/target/release/x",
            "packages/a/dist/i.js",
        ] {
            assert!(should_ignore_path(&root.join(path), &root), "{path}");
        }
    }

    #[test]
    fn a_nested_build_dir_is_watched_and_a_root_one_is_not() {
        let proj = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(proj.path()).unwrap();
        for dir in ["build/cache", "src/pkg/build", "src/node_modules/m"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let mut watcher = notify::recommended_watcher(|_| {}).unwrap();
        let mut registered: HashSet<PathBuf> = HashSet::new();
        watch_pruned(&mut watcher, &root, &mut registered).unwrap();
        assert!(
            registered.contains(&root.join("src/pkg/build")),
            "{registered:?}"
        );
        assert!(!registered.contains(&root.join("build")));
        assert!(!registered.contains(&root.join("src/node_modules")));

        // A subtree registered later keeps the root's rule.
        std::fs::create_dir_all(root.join("lib/out/gen")).unwrap();
        register_new_dirs(&mut watcher, &[root.join("lib")], &root, &mut registered);
        assert!(
            registered.contains(&root.join("lib/out/gen")),
            "{registered:?}"
        );
    }

    #[test]
    fn compose_state_is_never_watched() {
        let proj = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(proj.path()).unwrap();
        std::fs::create_dir_all(root.join(".III/compose")).unwrap();
        std::fs::create_dir(root.join(".iiirc")).unwrap();
        let mut watcher = notify::recommended_watcher(|_| {}).unwrap();
        let mut registered: HashSet<PathBuf> = HashSet::new();
        watch_pruned(&mut watcher, &root, &mut registered).unwrap();
        assert_eq!(
            registered,
            HashSet::from([root.clone(), root.join(".iiirc")])
        );
    }

    #[test]
    fn ignores_python_artifact_dirs() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.venv/bin/python"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/src/__pycache__/mod.cpython.pyc"),
            &root()
        ));
    }

    #[test]
    fn ignores_next_build_dirs() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.next/cache/foo"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/dist/index.js"),
            &root()
        ));
    }

    #[test]
    fn ignores_go_vendor() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/vendor/github.com/pkg/errors/errors.go"),
            &root()
        ));
    }

    #[test]
    fn ignores_jvm_build_dirs() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.gradle/caches/x"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.m2/repository/a/b.jar"),
            &root()
        ));
    }

    #[test]
    fn ignores_dotnet_artifacts() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/obj/Debug/Foo.dll"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.nuget/packages/x"),
            &root()
        ));
    }

    #[test]
    fn ignores_elixir_artifacts() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/_build/dev/lib/app.beam"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/deps/phoenix/mix.exs"),
            &root()
        ));
    }

    #[test]
    fn ignores_ruby_bundle() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.bundle/config"),
            &root()
        ));
    }

    #[test]
    fn ignores_python_extended_caches() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.mypy_cache/3.11/foo.data.json"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.ruff_cache/0.1.0/foo.py"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.tox/py311/lib/x"),
            &root()
        ));
    }

    #[test]
    fn ignores_pnpm_and_parcel_caches() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.pnpm-store/v3/foo"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/.parcel-cache/foo"),
            &root()
        ));
    }

    #[test]
    fn ignores_generic_coverage_and_out() {
        assert!(should_ignore_path(
            &PathBuf::from("/proj/coverage/lcov-report/index.html"),
            &root()
        ));
        assert!(should_ignore_path(
            &PathBuf::from("/proj/out/bundle.js"),
            &root()
        ));
    }

    #[test]
    fn does_not_ignore_bin_directory() {
        // `bin/` is too generic — some projects commit CLI shims there.
        // Never ignore it.
        assert!(!should_ignore_path(
            &PathBuf::from("/proj/bin/cli.ts"),
            &root()
        ));
    }

    #[test]
    fn does_not_ignore_src_files() {
        assert!(!should_ignore_path(
            &PathBuf::from("/proj/src/index.ts"),
            &root()
        ));
    }

    #[test]
    fn does_not_ignore_root_dotfiles() {
        // .env.local, .iii.worker.yaml etc. should trigger restart.
        assert!(!should_ignore_path(
            &PathBuf::from("/proj/.env.local"),
            &root()
        ));
    }

    #[test]
    fn does_not_ignore_file_named_like_artifact_dir() {
        // `node_modules.md` is not `node_modules`.
        assert!(!should_ignore_path(
            &PathBuf::from("/proj/docs/node_modules.md"),
            &root()
        ));
    }

    #[test]
    fn ignores_when_project_root_prefix_does_not_match() {
        // If notify emits an absolute path outside the root (shouldn't
        // normally happen, but be defensive), we still filter by name.
        assert!(should_ignore_path(
            &PathBuf::from("/other/node_modules/pkg/foo.js"),
            &root()
        ));
    }

    /// Regression lock for the `starts_with(root)` bounds check added
    /// at `register_new_dirs` (line ~328). If a path outside the
    /// canonical project root sneaks through the earlier filters
    /// (ignore-set + symlink-metadata), the bounds check MUST still
    /// reject it before `watcher.watch()` is called — otherwise a
    /// future notify-layer refactor could surface cross-root event
    /// paths (e.g. FSEvents resolving a mount alias) and silently
    /// register watches outside the project tree.
    #[test]
    fn register_new_dirs_rejects_out_of_root_paths() {
        // Two independent tempdirs. `root` is the project; `stranger`
        // simulates any path notify might hand us that is a real
        // directory but outside the tree we meant to watch.
        let proj = tempfile::tempdir().unwrap();
        let stranger_tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(proj.path()).unwrap();
        let stranger = std::fs::canonicalize(stranger_tmp.path()).unwrap();

        // Sanity: stranger is NOT under root (the whole point of the
        // fixture). If this fires the tempdir layout changed.
        assert!(!stranger.starts_with(&root));

        let mut watcher = notify::recommended_watcher(|_| {}).unwrap();
        let mut registered: HashSet<PathBuf> = HashSet::new();
        register_new_dirs(
            &mut watcher,
            std::slice::from_ref(&stranger),
            &root,
            &mut registered,
        );

        assert!(
            !registered.contains(&stranger),
            "out-of-root path must be rejected by the bounds check; \
             if this fires, the `starts_with(root)` guard at \
             source_watcher.rs:~328 was weakened or removed"
        );
        assert!(
            registered.is_empty(),
            "no watches should be registered for an out-of-root burst"
        );
    }

    /// Complement: an in-root path (real directory, not ignored) must
    /// still register. Guards against the bounds check being
    /// accidentally inverted or over-tightened.
    #[test]
    fn register_new_dirs_accepts_in_root_paths() {
        let proj = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(proj.path()).unwrap();
        let child = root.join("src");
        std::fs::create_dir_all(&child).unwrap();

        let mut watcher = notify::recommended_watcher(|_| {}).unwrap();
        let mut registered: HashSet<PathBuf> = HashSet::new();
        register_new_dirs(
            &mut watcher,
            std::slice::from_ref(&child),
            &root,
            &mut registered,
        );

        assert!(
            registered.contains(&child),
            "in-root directory must register; got registered set: {:?}",
            registered
        );
    }

    /// On Linux a moved-in tree or `mkdir -p a/b/c` reports only `a`, so the
    /// subdirectories must be registered from that one event (ignored
    /// subtrees still excluded).
    #[test]
    fn register_new_dirs_watches_the_whole_new_subtree() {
        let proj = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(proj.path()).unwrap();
        let top = root.join("a");
        std::fs::create_dir_all(top.join("b/c")).unwrap();
        std::fs::create_dir_all(top.join("node_modules/pkg")).unwrap();

        let mut watcher = notify::recommended_watcher(|_| {}).unwrap();
        let mut registered: HashSet<PathBuf> = HashSet::new();
        register_new_dirs(
            &mut watcher,
            std::slice::from_ref(&top),
            &root,
            &mut registered,
        );

        assert!(registered.contains(&top.join("b/c")), "{registered:?}");
        assert!(!registered.contains(&top.join("node_modules")));
    }

    /// A dir deleted and recreated at the same path (a branch switch) is new
    /// to the kernel, so it must be registered again, with its subtree, not
    /// skipped as already registered.
    #[test]
    fn a_recreated_directory_is_registered_again() {
        let proj = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(proj.path()).unwrap();
        let src = root.join("src");
        std::fs::create_dir(&src).unwrap();
        let mut watcher = notify::recommended_watcher(|_| {}).unwrap();
        let mut registered: HashSet<PathBuf> = HashSet::new();
        watch_pruned(&mut watcher, &root, &mut registered).unwrap();
        assert!(registered.contains(&src));

        std::fs::remove_dir(&src).unwrap();
        std::fs::create_dir_all(src.join("inner")).unwrap();
        forget_watches(&mut registered, &BTreeSet::from([src.clone()]));
        register_new_dirs(
            &mut watcher,
            std::slice::from_ref(&src),
            &root,
            &mut registered,
        );

        assert!(registered.contains(&src.join("inner")), "{registered:?}");
        assert!(registered.contains(&root));
    }

    /// Regression lock for the canonical-root seed: `watch_pruned` is
    /// called with `&root_for_filter` (canonicalized) rather than the
    /// raw user-supplied `project_path`, so the paths inserted into
    /// `registered_dirs` match the canonical form that notify's
    /// per-burst `register_new_dirs` lookup expects. On macOS FSEvents
    /// always emits canonical `/private/var/...` event paths even when
    /// the watch was registered on a symlinked ancestor; seeding with
    /// the raw (non-canonical) path would make every burst miss the
    /// dedup-set and redo `lstat` + `inotify_add_watch` on parents we
    /// already watched.
    ///
    /// Strategy: walk a canonicalized tempdir tree, then verify that
    /// `registered_dirs` contains the canonical root path (not a
    /// symlinked alias). On filesystems where tempdir() paths are
    /// already canonical this degenerates to a presence check — still
    /// useful as a regression fence against any refactor that seeds
    /// with a non-canonical argument.
    #[test]
    fn watch_pruned_seeds_registered_with_canonical_root() {
        let tmp = tempfile::tempdir().unwrap();
        let canonical_root = std::fs::canonicalize(tmp.path()).unwrap();

        let mut watcher = notify::recommended_watcher(|_| {}).unwrap();
        let mut registered: HashSet<PathBuf> = HashSet::new();
        watch_pruned(&mut watcher, &canonical_root, &mut registered).unwrap();

        assert!(
            registered.contains(&canonical_root),
            "watch_pruned must seed `registered` with the canonical root \
             so burst-time lookups from notify hit the dedup set; \
             got registered set: {:?}",
            registered
        );
    }
}
