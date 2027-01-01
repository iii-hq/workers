//! `shell::on-worktree-changed`: a git worktree was made, moved or removed,
//! by whatever way (a terminal, an editor, an agent, a worker), so that
//! somebody can run their own setup or cleanup.
//!
//! It shares the watches of [`crate::git_events`]. Git lists a repository's
//! linked worktrees in `<common_dir>/worktrees/<name>/`; the pump keeps a copy
//! of that list from when its watch opened and compares it after every batch
//! that touched it. No git process, only file reads.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::git_events::{GitChangedArgs, Layout, lock};

/// The function to observe for a setup or a cleanup per worktree.
pub const ON_WORKTREE_CHANGED_FN: &str = "shell::on-worktree-changed";

/// What happened to a worktree.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeChange {
    /// It is there and its checkout is complete.
    Created,
    /// It is in another folder now.
    Moved,
    /// Git no longer lists it.
    Removed,
}

/// One worktree that was made, moved or removed.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct WorktreeChangedEvent {
    /// This change; the same for every observer of the repository.
    pub event_id: String,
    /// The watched directory: the observer's `path`, canonical.
    pub path: String,
    pub change: WorktreeChange,
    /// Git's name for the worktree, its directory in `<repository>/worktrees`.
    pub name: String,
    /// The worktree's folder; gone already when it was removed.
    pub folder: String,
    /// Where it was before it moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_folder: Option<String>,
    /// The branch it is on, without `refs/heads/`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The commit it is on when its HEAD is detached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The repository's common dir (`common_dir` of `shell::on-git-changed`).
    pub repository: String,
}

/// One worktree as git lists it.
#[derive(Debug)]
struct Entry {
    folder: PathBuf,
    branch: Option<String>,
    head: Option<String>,
    /// When `commondir` was written. Git writes it once, so it tells a
    /// worktree from a later one of the same name.
    made: u64,
    /// When `gitdir` was written, which every move does.
    placed: u64,
    /// Its checkout is complete.
    ready: bool,
}

/// A repository with more linked worktrees than this is not followed from the
/// start, and its observers are refused. One that grows past it while it is
/// followed stays followed: nobody goes unheard.
const MOST: usize = 500;

/// Names and paths come from the repository, so whoever shows one must not be
/// tricked by it: characters that show nothing or turn the text around them are
/// written out (`\u{202e}`).
fn written_out(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    text.chars()
        .flat_map(|c| {
            let out = hidden(c).then(|| c.escape_unicode());
            let plain = out.is_none().then_some(c);
            out.into_iter().flatten().chain(plain)
        })
        .collect()
}

/// When `file` was last written, in nanoseconds since the epoch.
fn written(file: &Path) -> Option<u64> {
    let at = std::fs::metadata(file).ok()?.modified().ok()?;
    Some(at.duration_since(UNIX_EPOCH).ok()?.as_nanos() as u64)
}

/// The worktree's folder from its `gitdir` file, which names the worktree's
/// `.git`, absolute or relative to `entry`. Resolved as text: a folder deleted
/// by hand must keep its name, or it would look moved.
fn folder_of(entry: &Path, gitdir: &str) -> Option<PathBuf> {
    if gitdir.is_empty() {
        return None;
    }
    let mut dot = PathBuf::new();
    for part in entry.join(gitdir).components() {
        match part {
            Component::ParentDir => {
                dot.pop();
            }
            part => dot.push(part),
        }
    }
    dot.parent().map(Path::to_path_buf)
}

/// Read one entry; `None` while a file of it is missing or half written.
fn read_entry(dir: &Path) -> Option<Entry> {
    let text = |file: &str| std::fs::read_to_string(dir.join(file)).ok();
    let folder = folder_of(dir, text("gitdir")?.trim_end())?;
    let head = text("HEAD")?;
    let (branch, head) = match head.trim() {
        "" => return None,
        head => match head.strip_prefix("ref:") {
            // With reftable refs the file always names `.invalid`.
            Some(name) => (
                name.trim()
                    .strip_prefix("refs/heads/")
                    .filter(|branch| *branch != ".invalid")
                    .map(str::to_string),
                None,
            ),
            None => (None, Some(head.to_string())),
        },
    };
    // `git worktree add` locks what it is still making. It translates that
    // word, and `--lock` puts another reason there, so the first checkout is
    // also known by its `index.lock` while there is no `index` yet.
    let making = text("locked").is_some_and(|reason| reason.trim() == "initializing")
        || (dir.join("index.lock").exists() && !dir.join("index").exists());
    Some(Entry {
        folder,
        branch,
        head,
        made: written(&dir.join("commondir"))?,
        placed: written(&dir.join("gitdir"))?,
        ready: !making,
    })
}

/// The directories in which git keeps a repository's linked worktrees, by name.
fn entries(common_dir: &Path) -> std::io::Result<BTreeMap<String, PathBuf>> {
    let dirs = match std::fs::read_dir(common_dir.join("worktrees")) {
        Ok(dirs) => dirs,
        // Git removes `worktrees/` with the last one.
        Err(e) if e.kind() == ErrorKind::NotFound && common_dir.is_dir() => {
            return Ok(BTreeMap::new());
        }
        Err(e) => return Err(e),
    };
    let mut out = BTreeMap::new();
    for dir in dirs {
        let dir = dir?;
        if dir.path().is_dir() {
            out.insert(dir.file_name().to_string_lossy().into_owned(), dir.path());
        }
    }
    Ok(out)
}

/// The worktrees one watch knows of.
pub(crate) struct Worktrees {
    /// The watched directory, as events name it.
    path: String,
    common_dir: Option<PathBuf>,
    known: BTreeMap<String, Entry>,
    /// The repository that isn't followed, and why: it has more than [`MOST`],
    /// or its list can't be read.
    not_followed: Option<(PathBuf, String)>,
    /// The last look could not read the list of the repository it follows.
    unread: bool,
}

impl Worktrees {
    /// Blocking: what is there now, which nobody is told about. Read it after
    /// the watch opened, so that whatever comes later raises an event. One
    /// still being made is left out and told once it is complete. A list that
    /// can't be read leaves `common_dir` empty, so the next look starts anew
    /// instead of telling every worktree as created, and [`Self::follow`]
    /// refuses an observer until then.
    pub(crate) fn open(path: String, layout: Option<&Layout>) -> Self {
        Self::start(path, layout.map(|layout| layout.common_dir.clone()), MOST)
    }

    fn start(path: String, common_dir: Option<PathBuf>, most: usize) -> Self {
        let mut worktrees = Self {
            path,
            common_dir: None,
            known: BTreeMap::new(),
            not_followed: None,
            unread: false,
        };
        let Some(common_dir) = common_dir else {
            return worktrees;
        };
        let shown = |dir: &Path| written_out(&dir.to_string_lossy());
        let entries = match entries(&common_dir) {
            Ok(entries) if entries.len() > most => {
                let why = format!(
                    "{} lists more than {MOST} linked worktrees. Remove some with `git worktree \
                     remove`, or run `git worktree prune` when their folders are gone already",
                    shown(&common_dir)
                );
                worktrees.not_followed = Some((common_dir, why));
                return worktrees;
            }
            Ok(entries) => entries,
            Err(error) => {
                let why = format!(
                    "git's list of worktrees in {} can't be read ({error}). Let this worker read \
                     that folder, then observe again",
                    shown(&common_dir.join("worktrees"))
                );
                worktrees.not_followed = Some((common_dir, why));
                return worktrees;
            }
        };
        worktrees.known = entries
            .into_iter()
            .filter_map(|(name, dir)| Some((name, read_entry(&dir).filter(|entry| entry.ready)?)))
            .collect();
        worktrees.common_dir = Some(common_dir);
        worktrees
    }

    /// Blocking: whether an observer will be told what happens from now on.
    /// `Err` says why not and what helps.
    pub(crate) fn follow(&mut self) -> Result<(), String> {
        // It may have fewer by now, or be readable again.
        if let Some((common_dir, _)) = self.not_followed.take() {
            *self = Self::start(std::mem::take(&mut self.path), Some(common_dir), MOST);
        }
        match &self.not_followed {
            None => Ok(()),
            Some((_, why)) => Err(why.clone()),
        }
    }

    /// Blocking: what changed since the last look. When the watch now follows
    /// another repository, its worktrees become the new start.
    fn update(&mut self, layout: Option<&Layout>) -> Vec<WorktreeChangedEvent> {
        let events = self.compare();
        let now = layout.map(|layout| &layout.common_dir);
        if self.common_dir.as_ref() != now {
            // Whoever is told already isn't cut off by a number.
            let most = if self.common_dir.is_some() {
                usize::MAX
            } else {
                MOST
            };
            let before = self.not_followed.take();
            *self = Self::start(std::mem::take(&mut self.path), now.cloned(), most);
            // Observers that were accepted have no other way to hear of it. The
            // next look tries again, so it is said once per reason.
            if let Some((_, why)) = &self.not_followed
                && self.not_followed != before
            {
                tracing::warn!(
                    path = %written_out(&self.path),
                    why,
                    "the worktrees here are not followed any more: observers of \
                     shell::on-worktree-changed hear of no change until this is settled"
                );
            }
        }
        events
    }

    fn compare(&mut self) -> Vec<WorktreeChangedEvent> {
        let Some(common_dir) = self.common_dir.as_deref() else {
            return Vec::new();
        };
        // What is known stays, so the next look tells what happened meanwhile.
        let entries = match entries(common_dir) {
            Ok(entries) => entries,
            Err(error) => {
                if !std::mem::replace(&mut self.unread, true) {
                    tracing::warn!(
                        path = %written_out(&self.path),
                        %error,
                        "git's list of worktrees can't be read: observers of \
                         shell::on-worktree-changed hear of changes once it can"
                    );
                }
                return Vec::new();
            }
        };
        self.unread = false;
        // `None` for one that can't be read right now.
        let seen: BTreeMap<String, Option<Entry>> = entries
            .into_iter()
            .map(|(name, dir)| (name, read_entry(&dir)))
            .collect();
        let path = &self.path;
        let shown = |p: &Path| written_out(&p.to_string_lossy());
        let event = |change: WorktreeChange, name: &str, entry: &Entry, from: Option<&Path>| {
            let place = from.map(|_| (shown(&entry.folder), entry.placed));
            let id = json!([shown(common_dir), name, change, entry.made, place]).to_string();
            WorktreeChangedEvent {
                event_id: format!("{:x}", Sha256::digest(id.as_bytes())),
                path: path.clone(),
                change,
                name: written_out(name),
                folder: shown(&entry.folder),
                previous_folder: from.map(shown),
                branch: entry.branch.as_deref().map(written_out),
                head: entry.head.as_deref().map(written_out),
                repository: shown(common_dir),
            }
        };
        let mut events = Vec::new();
        self.known.retain(|name, was| {
            let there = match seen.get(name) {
                Some(Some(now)) => now.made == was.made,
                // Being rewritten or removed: what follows raises an event.
                Some(None) => true,
                None => false,
            };
            if !there {
                events.push(event(WorktreeChange::Removed, name, was, None));
            }
            there
        });
        for (name, now) in seen {
            let Some(now) = now else { continue };
            match self.known.get_mut(&name) {
                Some(was) => {
                    if was.folder != now.folder {
                        let from = Some(was.folder.as_path());
                        events.push(event(WorktreeChange::Moved, &name, &now, from));
                    }
                    *was = now;
                }
                None if now.ready => {
                    events.push(event(WorktreeChange::Created, &name, &now, None));
                    self.known.insert(name, now);
                }
                None => {}
            }
        }
        events
    }
}

/// What one batch did to the worktrees. `rebuilt` says that the watch was set
/// up again: what happened meanwhile may be in no batch, so it always looks.
pub(crate) async fn changes(
    worktrees: &Arc<Mutex<Worktrees>>,
    batch: &[notify::Event],
    layout: Option<&Layout>,
    rebuilt: bool,
) -> Vec<WorktreeChangedEvent> {
    let dir = layout.map(|layout| layout.common_dir.join("worktrees"));
    let touched = dir.is_some_and(|dir| {
        let mut paths = batch.iter().flat_map(|event| &event.paths);
        paths.any(|path| path.starts_with(&dir))
    });
    if !touched && !rebuilt {
        return Vec::new();
    }
    let (worktrees, layout) = (worktrees.clone(), layout.cloned());
    tokio::task::spawn_blocking(move || lock(&worktrees).update(layout.as_ref()))
        .await
        .unwrap_or_default()
}

/// Register the function; its hooks are set with `shell::on-git-changed`'s.
pub(crate) fn register(iii: &IIIClient) {
    iii.register_function(
        ON_WORKTREE_CHANGED_FN,
        RegisterFunction::new(|event: WorktreeChangedEvent| Ok::<_, Error>(event))
            .description(
                "Called when a linked worktree of a git repository was made, moved or removed, by \
                 whatever way (a terminal, an editor, an agent); observers receive { event_id, \
                 path, change, name, folder, previous_folder?, branch?, head?, repository }, one \
                 call per worktree. Observe with args { path } naming any directory in the \
                 repository (jail-checked like every coder::* path; INVALID_PATH otherwise, \
                 WATCH_FAILED when the watcher does not start, git's list can't be read or has more \
                 than 500 linked worktrees). `change` is created (its checkout \
                 is complete, so a setup finds the files), moved or removed (git no longer lists \
                 it: a folder deleted by hand counts once git worktree prune ran). Worktrees made \
                 before the watch opened and changes while the worker is away are not told: git \
                 worktree list has what is there now. It runs nothing itself.",
            )
            .args_format::<GitChangedArgs>()
            .private(),
    );
    tracing::info!(
        function_id = ON_WORKTREE_CHANGED_FN,
        "registered the worktree feed"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prevents: a branch or folder name that turns the text around it, or
    /// starts a new line, where somebody shows it.
    #[test]
    fn hidden_characters_are_written_out() {
        assert_eq!(written_out("/repo/fix ü 修"), "/repo/fix ü 修");
        assert_eq!(
            written_out("a\nb\u{202e}c\u{200b}"),
            "a\\u{a}b\\u{202e}c\\u{200b}"
        );
    }

    /// Prevents: an observer that is accepted and never told anything, because
    /// the repository has too many worktrees, or got too many meanwhile.
    #[test]
    fn a_repository_with_too_many_worktrees_is_refused_not_silent() {
        let tmp = tempfile::tempdir().unwrap();
        let common = tmp.path().join("repo/.git");
        let dir = |n: usize| common.join(format!("worktrees/w{n}"));
        let make = |n: usize| {
            std::fs::create_dir_all(dir(n)).unwrap();
            let folder = tmp.path().join(format!("w{n}/.git"));
            std::fs::write(dir(n).join("gitdir"), folder.to_str().unwrap()).unwrap();
            std::fs::write(dir(n).join("HEAD"), "ref: refs/heads/topic\n").unwrap();
            std::fs::write(dir(n).join("commondir"), "../..\n").unwrap();
        };
        (0..=MOST).for_each(make);
        let mut worktrees = Worktrees::start("repo".into(), Some(common.clone()), MOST);
        let why = worktrees.follow().unwrap_err();
        assert!(why.contains("git worktree prune"), "{why}");
        assert!(why.contains(&MOST.to_string()), "{why}");

        // One fewer, and the next observer is told what comes.
        std::fs::remove_dir_all(dir(0)).unwrap();
        assert_eq!(worktrees.follow(), Ok(()));
        assert!(worktrees.compare().is_empty());
        (MOST + 1..MOST + 4).for_each(make);
        let events = worktrees.compare();
        assert_eq!(events.len(), 3, "past the limit too");
        assert!(events.iter().all(|e| e.change == WorktreeChange::Created));
        assert_eq!(worktrees.follow(), Ok(()));
    }

    /// Prevents: an observer accepted while git's list can't be read, whose
    /// changes until it can are lost without a word.
    #[test]
    fn a_list_that_cannot_be_read_is_refused_until_it_can() {
        let tmp = tempfile::tempdir().unwrap();
        let common = tmp.path().join(".git");
        std::fs::create_dir(&common).unwrap();
        // No folder, so reading it fails for every user.
        std::fs::write(common.join("worktrees"), "").unwrap();
        let mut worktrees = Worktrees::start("repo".into(), Some(common.clone()), MOST);
        let why = worktrees.follow().unwrap_err();
        assert!(why.contains("can't be read"), "{why}");
        assert!(why.contains("worktrees"), "{why}");
        std::fs::remove_file(common.join("worktrees")).unwrap();
        assert_eq!(worktrees.follow(), Ok(()));
    }

    /// Prevents: a repository that takes the place of the one an accepted
    /// observer follows, and is not followed, or a list that can't be read any
    /// more, with nothing in the log that says so.
    #[test]
    fn what_stops_an_accepted_observer_is_logged_once() {
        #[derive(Clone, Default)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let lines = || {
            let text = String::from_utf8(std::mem::take(&mut *log.0.lock().unwrap())).unwrap();
            text.lines().map(str::to_string).collect::<Vec<_>>()
        };
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let tmp = tempfile::tempdir().unwrap();
        let layout = |name: &str| {
            let top = tmp.path().join(name);
            let git_dir = top.join(".git");
            std::fs::create_dir_all(&git_dir).unwrap();
            Layout {
                top,
                common_dir: git_dir.clone(),
                git_dir,
            }
        };
        let (first, next) = (layout("first"), layout("next"));
        // No folder, so reading it fails for every user.
        std::fs::write(next.common_dir.join("worktrees"), "").unwrap();
        let mut worktrees = Worktrees::open("repo".into(), Some(&first));
        assert_eq!(worktrees.follow(), Ok(()));
        worktrees.update(Some(&first));
        assert_eq!(lines(), Vec::<String>::new());

        worktrees.update(Some(&next));
        worktrees.update(Some(&next));
        let said = lines();
        assert_eq!(said.len(), 1, "{said:?}");
        for part in ["WARN", "repo", "can't be read", "not followed any more"] {
            assert!(said[0].contains(part), "{part}: {said:?}");
        }

        std::fs::remove_file(next.common_dir.join("worktrees")).unwrap();
        worktrees.update(Some(&next));
        assert_eq!(worktrees.follow(), Ok(()));
        assert_eq!(lines(), Vec::<String>::new());
        std::fs::write(next.common_dir.join("worktrees"), "").unwrap();
        worktrees.update(Some(&next));
        worktrees.update(Some(&next));
        let said = lines();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("hear of changes once it can"), "{said:?}");
    }
}
