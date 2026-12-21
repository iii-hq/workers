//! Filesystem watch: external changes under the directory roots call the
//! matching `directory::*::on-change` with `{op: "external"}`.
//!
//! Reads are scan-on-demand and never stale — this is purely the push
//! signal for open observers (directory tabs, agents) when a
//! file is pasted, edited, deleted, or renamed outside the worker.
//! Doorbell, not ledger: same shape as the database worker's sqlite
//! watch. Events are debounced into at most one fire per kind per
//! window; worker-mediated writes are suppressed via the recent-writes
//! set `write_file_atomic` feeds. No fallback tick — a missed fs event
//! (NFS and friends) leaves an open tab stale until its next
//! interaction; nothing is lost because every read re-scans.

use crate::fx::{AgentsFolder, LocalSkillsFolder, SkillsFolder};
use iii_sdk::fx::{Fx, Write};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::event::{AccessKind, AccessMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::fs_source::{SourceKind, classify_rel_path};
use crate::sources::take_self_write;

/// Coalescing window: every event inside it folds into one fire per kind.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// Keep the watch alive; dropping the handle stops it.
pub struct FsWatchHandle {
    _watcher: RecommendedWatcher,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchRootKind {
    Directory,
    AgentProfiles,
    AgentSkills,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchRoot {
    pub path: PathBuf,
    pub kind: WatchRootKind,
}

/// Watch `roots` recursively; call `sink(kind)` at most once per kind per
/// debounce window when an external `*.md` change lands under one. Missing
/// writable roots are created rather than skipped: on a fresh install the
/// defaults may not exist yet, and restart-required roots cannot be added
/// later. The read-only agent-skills root is never created here.
pub fn spawn_fs_watch(
    roots: Vec<WatchRoot>,
    sink: impl Fn(SourceKind) + Send + 'static,
) -> Result<FsWatchHandle, String> {
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(tx).map_err(|e| format!("fs watch: {e}"))?;
    let mut watched: Vec<(PathBuf, WatchRoot)> = Vec::new();
    for root in roots {
        if root.kind != WatchRootKind::AgentSkills {
            let _ = std::fs::create_dir_all(&root.path)
                .fx::<Write<SkillsFolder>>()
                .fx::<Write<LocalSkillsFolder>>()
                .fx::<Write<AgentsFolder>>();
        }
        if root.path.is_dir() {
            // FSEvents reports resolved paths (`/var/..` arrives as
            // `/private/var/..`), so events are matched against the resolved
            // root; watching it makes inotify report that same form.
            let resolved = root
                .path
                .canonicalize()
                .unwrap_or_else(|_| root.path.clone());
            watcher
                .watch(&resolved, RecursiveMode::Recursive)
                .map_err(|e| format!("fs watch {}: {e}", root.path.display()))?;
            watched.push((resolved, root));
        }
    }
    if watched.is_empty() {
        return Err("fs watch: no usable roots to watch".into());
    }
    std::thread::Builder::new()
        .name("directory-fs-watch".into())
        .spawn(move || debounce_loop(&rx, &watched, DEBOUNCE, sink))
        .map_err(|e| format!("fs watch thread: {e}"))?;
    Ok(FsWatchHandle { _watcher: watcher })
}

/// Block on the event channel; after the first relevant event, keep
/// collecting for `window`, then fire each collected kind once.
fn debounce_loop(
    rx: &mpsc::Receiver<notify::Result<notify::Event>>,
    roots: &[(PathBuf, WatchRoot)],
    window: Duration,
    sink: impl Fn(SourceKind),
) {
    while let Ok(first) = rx.recv() {
        let mut kinds: HashSet<SourceKind> = HashSet::new();
        // One rename is reported twice (`Name(To)` on the new path, then a
        // `Name(Both)` pairing it with the old), so judge each path once
        // per window: the second sighting would find the self-write mark
        // already consumed and fire our own write back at subscribers.
        // Not airtight — a pair split across the deadline lands in two
        // windows, each with its own `seen`. Marking before the rename (see
        // `write_file_atomic`) is what makes that rare rather than routine.
        let mut seen: HashSet<PathBuf> = HashSet::new();
        collect(first, roots, &mut seen, &mut kinds);
        let deadline = Instant::now() + window;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(ev) => collect(ev, roots, &mut seen, &mut kinds),
                Err(_) => break,
            }
        }
        for kind in kinds {
            sink(kind);
        }
    }
}

/// Fold one notify event into the per-kind set: markdown files only
/// (which also drops our `.<file>.<pid>.<uuid>.tmp` staging files),
/// self-writes suppressed, paths classified relative to whichever root
/// contains them.
fn collect(
    ev: notify::Result<notify::Event>,
    roots: &[(PathBuf, WatchRoot)],
    seen: &mut HashSet<PathBuf>,
    kinds: &mut HashSet<SourceKind>,
) {
    let Ok(ev) = ev else { return };
    // Opens and read-closes are not changes, and inotify reports both.
    // Every list/get re-scans the tree, so firing on a read would loop:
    // fire → subscriber re-lists → fire. `Close(Write)` is kept — an
    // mmap-style editor save can emit `IN_CLOSE_WRITE` with no preceding
    // `IN_MODIFY`, which is the external-editor case this feature is for.
    match ev.kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => {}
        EventKind::Access(_) => return,
        _ => {}
    }
    for path in ev.paths {
        if path.extension().map(|e| e != "md").unwrap_or(true) {
            continue;
        }
        if !seen.insert(path.clone()) {
            continue;
        }
        let matches: Vec<_> = roots
            .iter()
            .filter_map(|(resolved, root)| {
                path.strip_prefix(resolved)
                    .ok()
                    .map(|rel| (resolved.components().count(), root, rel))
            })
            .collect();
        // The deepest root owns the path; several roots at that depth are one
        // directory under several kinds (same path or a symlink), and each
        // kind's subscribers read it.
        let Some(depth) = matches.iter().map(|(depth, _, _)| *depth).max() else {
            continue;
        };
        let owners = || matches.iter().filter(|(d, _, _)| *d == depth);
        // Self-write marks carry the configured path, not the resolved one.
        if owners().any(|(_, root, rel)| take_self_write(&root.path.join(rel))) {
            continue;
        }
        for (_, root, rel) in owners() {
            let kind = match root.kind {
                WatchRootKind::Directory => {
                    classify_rel_path(rel).filter(|kind| *kind != SourceKind::Agent)
                }
                WatchRootKind::AgentProfiles => {
                    (rel.components().count() == 1).then_some(SourceKind::Agent)
                }
                WatchRootKind::AgentSkills => Some(SourceKind::Skill),
            };
            if let Some(kind) = kind {
                kinds.insert(kind);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::fs_source::SourceKind;

    #[test]
    fn root_roles_route_only_canonical_agent_profiles() {
        let skills = tempfile::tempdir().unwrap();
        let agents = tempfile::tempdir().unwrap();
        let agent_skills = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(skills.path().join("legacy/agents")).unwrap();
        std::fs::create_dir_all(agents.path().join("nested")).unwrap();
        std::fs::create_dir_all(agent_skills.path().join("review")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _h = super::spawn_fs_watch(
            vec![
                super::WatchRoot {
                    path: skills.path().to_path_buf(),
                    kind: super::WatchRootKind::Directory,
                },
                super::WatchRoot {
                    path: agents.path().to_path_buf(),
                    kind: super::WatchRootKind::AgentProfiles,
                },
                super::WatchRoot {
                    path: agent_skills.path().to_path_buf(),
                    kind: super::WatchRootKind::AgentSkills,
                },
            ],
            move |kind| {
                let _ = tx.send(kind);
            },
        )
        .unwrap();

        std::fs::write(skills.path().join("legacy/agents/old.md"), "old").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(700)).is_err());

        std::fs::write(agents.path().join("reviewer.md"), "profile").unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            SourceKind::Agent
        );

        std::fs::write(agents.path().join("nested/ignored.md"), "nested").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(700)).is_err());

        std::fs::write(agent_skills.path().join("review/SKILL.md"), "skill").unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            SourceKind::Skill
        );
    }

    #[test]
    fn external_md_write_fires_kind_once_and_self_write_is_suppressed() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("system-prompts")).unwrap();
        std::fs::create_dir_all(tmp.path().join("ns/prompts")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _h = super::spawn_fs_watch(
            vec![super::WatchRoot {
                path: tmp.path().to_path_buf(),
                kind: super::WatchRootKind::Directory,
            }],
            move |k| {
                let _ = tx.send(k);
            },
        )
        .unwrap();

        // External paste → exactly one SystemPrompt fire for the burst.
        std::fs::write(
            tmp.path().join("system-prompts/pasted.md"),
            "---\ndescription: x\n---\nB\n",
        )
        .unwrap();
        let kind = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("external event");
        assert_eq!(kind, SourceKind::SystemPrompt);
        assert!(
            rx.recv_timeout(Duration::from_millis(700)).is_err(),
            "debounce must coalesce the create+write burst into one fire"
        );

        // Non-md noise is ignored.
        std::fs::write(tmp.path().join("system-prompts/noise.txt"), b"x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(700)).is_err());

        // Worker-mediated write (goes through write_file_atomic): suppressed.
        crate::sources::write_file_atomic(
            &tmp.path().join("ns/prompts/own.md"),
            b"---\ndescription: y\n---\nB\n",
        )
        .unwrap();
        assert!(
            rx.recv_timeout(Duration::from_millis(900)).is_err(),
            "self-write must not fire"
        );

        // Reading a watched file is not a change. inotify reports opens and
        // closes too, and every list/get re-scans — firing on those would
        // loop: fire → subscriber re-lists → fire.
        let _ = std::fs::read_to_string(tmp.path().join("system-prompts/pasted.md")).unwrap();
        assert!(
            rx.recv_timeout(Duration::from_millis(700)).is_err(),
            "reads must not fire"
        );

        // Closing positive: the three silences above must mean "suppressed",
        // not "delivery died after the first fire".
        std::fs::write(tmp.path().join("ns/plain.md"), "# S\n").unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3))
                .expect("watch still delivers"),
            SourceKind::Skill
        );
    }

    /// Production watches two roots (global `skills_folder` + local), and
    /// each path must classify against the root that contains it.
    #[test]
    fn two_roots_each_classify_against_their_own_root() {
        let global = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(global.path().join("ns/prompts")).unwrap();
        std::fs::create_dir_all(local.path().join("ns")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _h = super::spawn_fs_watch(
            vec![
                super::WatchRoot {
                    path: global.path().to_path_buf(),
                    kind: super::WatchRootKind::Directory,
                },
                super::WatchRoot {
                    path: local.path().to_path_buf(),
                    kind: super::WatchRootKind::Directory,
                },
            ],
            move |k| {
                let _ = tx.send(k);
            },
        )
        .unwrap();

        std::fs::write(global.path().join("ns/prompts/cmd.md"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(700)).is_err());

        std::fs::write(local.path().join("ns/guide.md"), "x").unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).expect("root 2"),
            SourceKind::Skill
        );
    }

    /// A root reached through a symlink (macOS `/var`, a linked `~/.iii`):
    /// FSEvents reports the resolved path, self-write marks the linked one.
    #[cfg(unix)]
    #[test]
    fn symlinked_root_fires_external_writes_and_suppresses_self_writes() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("real/ns")).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(tmp.path().join("real"), &link).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _h = super::spawn_fs_watch(
            vec![super::WatchRoot {
                path: link.clone(),
                kind: super::WatchRootKind::Directory,
            }],
            move |k| {
                let _ = tx.send(k);
            },
        )
        .unwrap();

        crate::sources::write_file_atomic(&link.join("ns/own.md"), b"# own\n").unwrap();
        assert!(
            rx.recv_timeout(Duration::from_millis(900)).is_err(),
            "self-write through the link must not fire"
        );

        std::fs::write(link.join("ns/pasted.md"), "# pasted\n").unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3))
                .expect("external write through the link"),
            SourceKind::Skill
        );
    }

    /// One directory serving as both a profiles root and an agent-skills
    /// root (same path, or a symlink to it): an edit there must reach every
    /// kind that reads it, not just whichever root was registered last.
    #[cfg(unix)]
    #[test]
    fn shared_profiles_and_agent_skills_dir_notifies_both_kinds() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir_all(real.join("review")).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        for skills_root in [real.clone(), link] {
            let (tx, rx) = std::sync::mpsc::channel();
            let _h = super::spawn_fs_watch(
                vec![
                    super::WatchRoot {
                        path: real.clone(),
                        kind: super::WatchRootKind::AgentProfiles,
                    },
                    super::WatchRoot {
                        path: skills_root.clone(),
                        kind: super::WatchRootKind::AgentSkills,
                    },
                ],
                move |k| {
                    let _ = tx.send(k);
                },
            )
            .unwrap();
            let fired = |rx: &std::sync::mpsc::Receiver<SourceKind>| {
                let mut kinds = vec![rx.recv_timeout(Duration::from_secs(3)).expect("fire")];
                while let Ok(k) = rx.recv_timeout(Duration::from_millis(700)) {
                    kinds.push(k);
                }
                kinds.sort_by_key(|k| format!("{k:?}"));
                kinds
            };

            crate::sources::write_file_atomic(&real.join("own.md"), b"# own\n").unwrap();
            assert!(
                rx.recv_timeout(Duration::from_millis(900)).is_err(),
                "self-write must not fire under either kind ({skills_root:?})"
            );

            std::fs::write(real.join("reviewer.md"), "profile").unwrap();
            assert_eq!(
                fired(&rx),
                [SourceKind::Agent, SourceKind::Skill],
                "profile edit ({skills_root:?})"
            );

            std::fs::write(real.join("review/SKILL.md"), "skill").unwrap();
            assert_eq!(
                fired(&rx),
                [SourceKind::Skill],
                "skill edit ({skills_root:?})"
            );
        }
    }

    #[test]
    fn take_self_write_consumes_the_mark() {
        let p = std::path::Path::new("/nonexistent/x.md");
        assert!(!crate::sources::take_self_write(p));
        crate::sources::mark_self_write_for_tests(p);
        assert!(crate::sources::take_self_write(p));
        assert!(!crate::sources::take_self_write(p), "consumed");
    }
}
