//! `shell::on-changed` — a system-level workspace watch, owned by this worker.
//!
//! An observer passes `args: { path }` and the worker puts an OS file
//! watcher (FSEvents on macOS, inotify on Linux) on that directory tree.
//! Every change is one call of the function, whoever made it: a harness
//! agent calling `coder::*`, a `shell::exec` command's side effects, or an
//! editor outside the engine entirely. No harness coupling, no polling.
//!
//! One watcher per root (and `include_ignored`), shared by its observers and
//! torn down when the last is removed (the console page observes per open
//! pane and disposes the observer with the pane). Raw OS events storm, so
//! each watcher coalesces per path in a short window before calling.
//! Calls are best-effort: a slow or absent target must never delay anything.
//!
//! The function's match hook files each observer under the key of its watch,
//! `<root>|<include_ignored>`, and each call carries the key of the watch
//! that produced it in its metadata, so an observer hears its own watch and
//! no other.
//!
//! The watch is bounded (`DirWatch`): set up off the runtime, one
//! non-recursive inotify watch per directory, `.git`, symlinks and — unless
//! the observer sets `include_ignored` — gitignored trees left out. A root
//! with more such directories than `CHANGED_WATCH_BUDGET` (or the host's
//! share) is watched breadth-first up to it, never refused. On macOS one
//! recursive FSEvents watch covers the root instead.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{
    AddedHook, Call, CallAction, CallRequest, IIIClient, Keys, Match, ObserveRejection, Observer,
    RegisterFunction, RemovedHook,
};
use notify::{RecursiveMode, Watcher};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::Sender;
use tokio::sync::mpsc::error::TrySendError;

use crate::code::path::PathResolver;
use crate::code::state::ResolverCell;
use crate::quiet_git;

/// The function a surface observes to watch a directory change.
pub const ON_CHANGED_FN: &str = "shell::on-changed";

/// The call metadata field naming the watch that produced a call.
const WATCH_META: &str = "watch";

/// `args.path` cannot be watched: outside the jail, denied, missing, or not
/// a directory.
pub const INVALID_PATH: &str = "INVALID_PATH";
/// The OS watcher did not start.
pub const WATCH_FAILED: &str = "WATCH_FAILED";

/// How long a watcher batches raw OS events before calling — long enough
/// to fold an editor's write-rename dance into one event, short enough to
/// read as live.
const COALESCE_MS: u64 = 200;
/// Directories one `shell::on-changed` watch may hold, one inotify watch
/// each, out of a per-user budget shared with editors and every other
/// watcher: a sixteenth of the 524288 many distributions set, and
/// `host_budget` cuts it to a sixteenth of a smaller limit. A tree with more
/// is watched breadth-first from the root up to it (VS Code and JetBrains
/// degrade the same way), and the log says so once.
const CHANGED_WATCH_BUDGET: usize = 32_768;

/// An observer's args: the directory to watch.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangedArgs {
    /// The directory to watch, jail-checked like every `coder::*` path.
    pub path: String,
    /// Also deliver paths the root ignores (git-ignored, or the built-in
    /// engine-owned set outside a repository) and watch inside ignored
    /// trees. Off by default: an observer of a project root would otherwise
    /// hear the engine's own `data/observability` and `data/session-manager`
    /// writes, its own transcript. The workspace UI turns it on to count
    /// them.
    #[serde(default)]
    pub include_ignored: bool,
}

/// What changed. Lean by design: a consumer that wants content asks
/// `coder::read-file`; one that wants the diff asks git.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangedEvent {
    /// Path relative to `root`.
    pub path: String,
    /// `created`, `modified`, or `deleted`.
    pub kind: String,
    /// The watched directory this event is relative to.
    pub root: String,
    /// True when the path is a directory — a consumer that opens files
    /// must skip these. Deleted paths can't be probed and report false.
    pub dir: bool,
    /// True when git ignores the path under `root` — build output, a
    /// dependency tree, a worker's own store. A root that is not a
    /// repository reports false for everything.
    pub ignored: bool,
}

/// The match key of the watch on `root` with `include_ignored`.
fn watch_key(root: &Path, include_ignored: bool) -> String {
    format!("{}|{include_ignored}", root.display())
}

/// The key of the watch that made `call`, from its metadata.
fn call_watch_key(call: &Call) -> Option<&str> {
    call.metadata
        .as_ref()
        .and_then(|metadata| metadata.get(WATCH_META))
        .and_then(Value::as_str)
}

/// The observers one watch serves, by id.
type Members = Arc<Mutex<HashSet<String>>>;

/// One watch, shared by every observer on its root and `include_ignored`.
struct WatchEntry {
    observers: Members,
    /// `Some(started)` once the setup is over.
    ready: tokio::sync::watch::Receiver<Option<bool>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for WatchEntry {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `shell::on-changed`'s hooks: an observer's first on a root (and
/// `include_ignored`) starts its watch, the last to go stops it.
#[derive(Clone)]
struct ChangedSource {
    iii: IIIClient,
    watches: Arc<Mutex<HashMap<(PathBuf, bool), WatchEntry>>>,
    /// The watch key of each accepted observer, by observer id: what the
    /// match hook files it under.
    keys: Arc<Mutex<HashMap<String, String>>>,
    /// The coder surface's path policy — a watch is a read of every
    /// filename under a tree, so it obeys the SAME jail and denylist as
    /// `coder::*`/`shell::fs::*` (hot-reload aware through the cell).
    resolver: ResolverCell,
    /// Directories one watch may hold: `CHANGED_WATCH_BUDGET`.
    budget: usize,
}

/// The maps are plain data: a panic elsewhere must not silently drop an
/// observer (an entry's Drop aborts its pump) while we still accept it.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Resolve and validate the watched directory of an observer's args —
/// through the shared path policy: jail containment, operator denylist,
/// canonicalization. Watching `/` or a denied tree fails exactly like
/// reading it would.
fn watch_root(path: &str, resolver: &PathResolver) -> Result<PathBuf, ObserveRejection> {
    let canon = resolver.resolve(path).map_err(|e| {
        ObserveRejection::new(
            INVALID_PATH,
            format!("{ON_CHANGED_FN} cannot watch {path}: {e}"),
        )
    })?;
    if !canon.is_dir() {
        return Err(ObserveRejection::new(
            INVALID_PATH,
            format!(
                "{ON_CHANGED_FN} args.path is not a directory: {}",
                canon.display()
            ),
        ));
    }
    Ok(canon)
}

/// Map a notify event kind onto the wire vocabulary.
pub(crate) fn kind_of(kind: &notify::EventKind) -> &'static str {
    use notify::EventKind;
    match kind {
        EventKind::Create(_) => "created",
        EventKind::Remove(_) => "deleted",
        _ => "modified",
    }
}

/// Reads and bare metadata touches are not workspace changes — reporting
/// them would turn every `cat` and `chmod` into a phantom modification.
/// Content writes carry their own Data events regardless.
pub(crate) fn is_noise_kind(kind: &notify::EventKind) -> bool {
    use notify::EventKind;
    use notify::event::ModifyKind;
    matches!(
        kind,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_))
    )
}

/// Git internals churn constantly during any git operation and mean
/// nothing to a workspace surface — the visible outcome arrives as
/// worktree events of its own.
pub(crate) fn is_git_internal(path: &Path) -> bool {
    path.components()
        .any(|c| c.as_os_str().to_str() == Some(".git"))
}

/// This worker's own atomic-write machinery: sibling temp files that
/// exist for a moment between write and rename (`coder::update-file`'s
/// `.coder-tmp-`, the fs backend's `.iii-tmp-` and `.tmp.<uuid>`).
/// Reporting them would hand every write a phantom neighbor — and the
/// rename lands as an event on the REAL path regardless.
pub(crate) fn is_own_temp(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.contains(".coder-tmp-")
        || name.contains(".iii-tmp-")
        || name
            .rsplit_once(".tmp.")
            .is_some_and(|(_, id)| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Fold two kinds seen for one path in one window. A create followed by
/// the write that fills the file is still a creation; a deletion
/// supersedes what came before it; a creation after a deletion is a
/// creation again.
pub(crate) fn merge_kinds(prev: &'static str, next: &'static str) -> &'static str {
    match (prev, next) {
        ("created", "modified") => "created",
        _ => next,
    }
}

/// What a coalesced change amounts to once the window closes. `born` says the
/// path was created inside this window; a born path that is gone again never
/// existed for an observer (atomic-write temps arrive as create+rename or
/// create+delete), so it emits nothing regardless of the merged kind. A
/// pre-existing path that vanished mid-window is a real deletion.
pub(crate) fn resolve_kind(kind: &'static str, on_disk: bool, born: bool) -> Option<&'static str> {
    match (kind, on_disk) {
        (_, false) if born => None,
        ("created", false) => None,
        ("deleted", _) => Some("deleted"),
        (_, false) => Some("deleted"),
        (kind, true) => Some(kind),
    }
}

/// The subset of root-relative `paths` the watch treats as ignored. Inside a
/// git repository git itself decides. Outside one (compose template projects
/// are plain directories), fall back to the root `.gitignore` plus a small
/// built-in set for engine-owned directories — otherwise every internal
/// state/queue write floods the change feed as reviewable work.
pub(crate) async fn ignored_under<'a>(
    root: &Path,
    paths: impl Iterator<Item = &'a String> + Clone,
) -> HashSet<String> {
    if in_repo(root) {
        return git_ignored(root, paths).await;
    }
    let Some(matcher) = plain_ignores(root) else {
        return HashSet::new();
    };
    paths
        .filter(|rel| {
            let is_dir = root.join(rel.as_str()).is_dir();
            matcher
                .matched_path_or_any_parents(rel.as_str(), is_dir)
                .is_ignore()
        })
        .cloned()
        .collect()
}

/// A watch root inside a repository (any ancestor owns a `.git`) is git's
/// domain too: `git -C root check-ignore` resolves the containing
/// repository and its parent .gitignore rules from a subdirectory.
fn in_repo(root: &Path) -> bool {
    root.ancestors().any(|dir| dir.join(".git").exists())
}

/// What a root outside any repository ignores: its `.gitignore` plus the
/// built-in engine-owned directories.
fn plain_ignores(root: &Path) -> Option<ignore::gitignore::Gitignore> {
    let mut builder = ignore::gitignore::GitignoreBuilder::new(root);
    for line in ["data/", "config/", ".iii/", "node_modules/", ".git/"] {
        let _ = builder.add_line(None, line);
    }
    let gitignore = root.join(".gitignore");
    if gitignore.is_file() {
        let _ = builder.add(&gitignore);
    }
    builder.build().ok()
}

/// A bounded workspace watch: one non-recursive OS watch per directory
/// kept. notify's recursive inotify watch walks every directory under the
/// root, symlinks followed and gitignored trees included; on a monorepo
/// root that held the worker for 44 s and nearly every inotify watch the
/// user had.
pub(crate) struct DirWatch {
    watcher: notify::RecommendedWatcher,
    root: PathBuf,
    /// What is under watch. A directory deleted or moved away leaves
    /// notify's map at once and this one when the budget is reached, so a
    /// tree replaced or renamed does not count twice.
    pub(crate) watched: HashSet<PathBuf>,
    /// How many directories `watched` may hold.
    budget: usize,
    /// Gitignored trees are watched too (an observer's `include_ignored`).
    all: bool,
    /// The budget ran out once, and the log said so.
    spent: bool,
    /// Directories made (`true`) or moved in whose event the full channel
    /// dropped, the root when the kernel's queue overflowed: what
    /// `watch_new_dirs` must still take.
    missed: Arc<Mutex<HashMap<PathBuf, bool>>>,
}

impl DirWatch {
    /// Blocking: watch `root` and the directories the walk keeps under it
    /// (gitignored ones too with `all`), up to `budget` of them and the
    /// host's share. `None` when the watcher will not start.
    pub(crate) fn open(
        root: &Path,
        tx: Sender<notify::Event>,
        budget: usize,
        all: bool,
    ) -> Option<Self> {
        let missed = Arc::new(Mutex::new(HashMap::new()));
        let (dropped, overflow_root) = (missed.clone(), root.to_path_buf());
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            use notify::event::{EventKind, ModifyKind};
            let Ok(event) = res else { return };
            // Reads and metadata touches must not take a slot from a change.
            if is_noise_kind(&event.kind) {
                return;
            }
            if event.need_rescan() {
                lock(&dropped).insert(overflow_root.clone(), false);
            }
            // A full channel drops the event; a directory's is the only
            // trace of it, so the directory is kept for the pump to watch.
            let Err(TrySendError::Full(event)) = tx.try_send(event) else {
                return;
            };
            let made = matches!(event.kind, EventKind::Create(_));
            if made || matches!(event.kind, EventKind::Modify(ModifyKind::Name(_))) {
                let mut missed = lock(&dropped);
                for path in event.paths {
                    // The pump and the walk skip .git; so must this way in.
                    if !is_git_internal(&path) && path.symlink_metadata().is_ok_and(|m| m.is_dir())
                    {
                        *missed.entry(path).or_default() |= made;
                    }
                }
            }
        });
        let max_user_watches = std::fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
            .ok()
            .and_then(|max| max.trim().parse().ok());
        let mut watch = match watcher {
            Ok(watcher) => Self {
                watcher,
                root: root.to_path_buf(),
                watched: HashSet::new(),
                budget: host_budget(budget, max_user_watches),
                all,
                spent: false,
                missed,
            },
            Err(e) => {
                tracing::warn!(error = %e, "watcher start failed");
                return None;
            }
        };
        if cfg!(target_os = "macos") {
            // FSEvents watches a tree natively at no cost per directory,
            // while each NonRecursive watch restarts its stream over every
            // path (quadratic for a tree). One recursive watch: the pumps
            // filter what it reports, and it covers directories made later.
            if let Err(e) = watch.watcher.watch(root, RecursiveMode::Recursive) {
                tracing::warn!(error = %e, "watcher start failed");
                return None;
            }
            watch.watched.insert(root.to_path_buf());
        } else {
            watch.add_tree(root, false, &mut false);
        }
        Some(watch)
    }

    /// Blocking: watch `dir` and the directories `walk` keeps under it,
    /// breadth-first while the budget lasts, so a tree too big for it keeps
    /// the directories nearest its top (what a file tree shows first). Each
    /// is watched before the walk reads it, so what is made there meanwhile
    /// is walked or reported. With `files`, returns the files met: written
    /// before their directory had a watch, no event names them. `pruned`
    /// says gone directories were already dropped from the count.
    fn add_tree(&mut self, dir: &Path, files: bool, pruned: &mut bool) -> Vec<PathBuf> {
        let (mut level, mut found) = (vec![dir.to_path_buf()], Vec::new());
        while !level.is_empty() {
            let (mut read, mut full) = (Vec::new(), false);
            for path in level {
                if !self.watched.contains(&path) && self.watched.len() >= self.budget {
                    // Directories deleted or moved away still count: drop them.
                    if !*pruned {
                        self.watched.retain(|dir| dir.is_dir());
                        *pruned = true;
                    }
                    if self.watched.len() >= self.budget {
                        if !self.spent {
                            self.spent = true;
                            tracing::warn!(
                                root = %self.root.display(),
                                budget = self.budget,
                                "too many directories to watch; those deepest under the root go unwatched"
                            );
                        }
                        full = true;
                        break;
                    }
                }
                match self.watcher.watch(&path, RecursiveMode::NonRecursive) {
                    Ok(()) => {
                        self.watched.insert(path.clone());
                        read.push(path);
                    }
                    // Out of inotify watches: the rest would fail too.
                    Err(e) if matches!(e.kind, notify::ErrorKind::MaxFilesWatch) => {
                        tracing::warn!(error = %e, root = %self.root.display(), "watch failed");
                        full = true;
                        break;
                    }
                    // Gone since the walk, or unreadable: nothing to watch.
                    Err(_) => {}
                }
            }
            if read.is_empty() {
                break;
            }
            let mut next = Vec::new();
            for entry in walk(&self.root, &read, files, self.all) {
                let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
                let path = entry.into_path();
                if is_dir {
                    next.push(path);
                } else {
                    found.push(path);
                }
            }
            if full {
                break;
            }
            level = next;
        }
        found
    }
}

/// `budget`, cut to a sixteenth of the user's inotify watches
/// (`fs.inotify.max_user_watches`): one watch leaves the rest to editors, dev
/// servers and this worker's other watches. 32768 of the 524288 many
/// distributions set, 512 of the 8192 kernels before 5.11 default to.
fn host_budget(budget: usize, max_user_watches: Option<usize>) -> usize {
    max_user_watches.map_or(budget, |max| budget.min(max / 16))
}

/// One level of the walk a watch takes: the entries right under `dirs`
/// (not empty), sorted by name. By `root`'s ignore rules unless `all`:
/// gitignored trees (outside a repository, what `ignored_under` ignores)
/// stay out. `.git` and symlinks always do; regular files come along with
/// `files`.
fn walk(
    root: &Path,
    dirs: &[PathBuf],
    files: bool,
    all: bool,
) -> impl Iterator<Item = ignore::DirEntry> + use<> {
    let plain = if all || in_repo(root) {
        None
    } else {
        plain_ignores(root)
    };
    let mut walker = ignore::WalkBuilder::new(&dirs[0]);
    for dir in &dirs[1..] {
        walker.add(dir);
    }
    walker
        .max_depth(Some(1))
        .sort_by_file_name(|a, b| a.cmp(b))
        .follow_links(false)
        .standard_filters(!all)
        .hidden(false)
        .ignore(false)
        .filter_entry(move |entry| {
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            (is_dir || (files && entry.file_type().is_some_and(|t| t.is_file())))
                && entry.file_name() != ".git"
                && !plain
                    .as_ref()
                    .is_some_and(|m| m.matched(entry.path(), is_dir).is_ignore())
        });
    walker.build().flatten().filter(|entry| entry.depth() == 1)
}

/// Watch the trees of directories that appeared under a watch — `true`
/// for one made, `false` for one moved in — plus those whose event the
/// channel dropped, gitignored ones left out unless the watch takes them,
/// off the runtime: a tree copied in can be big. Returns the files already
/// inside the ones made: a tool writes into a directory it just made before
/// a watch can exist. Called for every batch, new directories or not.
pub(crate) async fn watch_new_dirs(
    root: &Path,
    mut watch: DirWatch,
    mut dirs: HashMap<PathBuf, bool>,
) -> Option<(DirWatch, Vec<PathBuf>)> {
    for (dir, made) in lock(&watch.missed).drain() {
        *dirs.entry(dir).or_default() |= made;
    }
    // FSEvents: the root's recursive watch covers them, files included.
    if dirs.is_empty() || cfg!(target_os = "macos") {
        return Some((watch, Vec::new()));
    }
    if !watch.all {
        let rels: Vec<String> = dirs.keys().filter_map(|dir| rel_to(root, dir)).collect();
        let ignored = ignored_under(root, rels.iter()).await;
        dirs.retain(|dir, _| {
            dir == root || rel_to(root, dir).is_some_and(|rel| !ignored.contains(&rel))
        });
    }
    tokio::task::spawn_blocking(move || {
        let (mut found, mut pruned) = (Vec::new(), false);
        for (dir, made) in dirs {
            found.extend(watch.add_tree(&dir, made, &mut pruned));
        }
        (watch, found)
    })
    .await
    .ok()
}

/// How long the watch waits for git to say what is ignored. The rules can be
/// a file git never gets to the end of, such as a pipe.
const IGNORED_TIMEOUT: Duration = Duration::from_secs(10);

/// The subset of root-relative `paths` git ignores under `root`. A root
/// that is not a repository, a host without git, or a git that does not
/// answer ignores nothing. It runs for every change under a watched root, so
/// git is a quiet one.
pub(crate) async fn git_ignored<'a>(
    root: &Path,
    paths: impl Iterator<Item = &'a String>,
) -> HashSet<String> {
    let mut input = Vec::new();
    for rel in paths {
        input.extend_from_slice(rel.as_bytes());
        input.push(0);
    }
    if input.is_empty() {
        return HashSet::new();
    }
    let Ok(mut child) = tokio::process::Command::new("git")
        .args(quiet_git::QUIET)
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "--stdin", "-z"])
        .envs(quiet_git::QUIET_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    else {
        return HashSet::new();
    };
    let stdin = child.stdin.take();
    let writer = tokio::spawn(async move {
        if let Some(mut stdin) = stdin {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(&input).await;
            let _ = stdin.shutdown().await;
        }
    });
    let output = tokio::time::timeout(IGNORED_TIMEOUT, child.wait_with_output()).await;
    let _ = writer.await;
    let Ok(Ok(out)) = output else {
        return HashSet::new();
    };
    out.stdout
        .split(|b| *b == 0)
        .filter_map(|chunk| std::str::from_utf8(chunk).ok())
        .filter(|rel| !rel.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Relative to the watched root; `None` for the root itself or paths
/// outside it.
fn rel_to(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let s = rel.to_string_lossy();
    if s.is_empty() {
        return None;
    }
    Some(s.into_owned())
}

/// Consume raw watcher events, coalesce per path, and call the function once
/// per change, carrying this watch's key. Owns the watcher: aborting this
/// task tears the watch down.
async fn pump(
    iii: IIIClient,
    root: PathBuf,
    include_ignored: bool,
    mut watch: DirWatch,
    mut rx: tokio::sync::mpsc::Receiver<notify::Event>,
) {
    let root_str = root.to_string_lossy().into_owned();
    let key = watch_key(&root, include_ignored);
    let metadata = json!({ WATCH_META: key });
    let probe = Call {
        metadata: Some(metadata.clone()),
        ..Call::default()
    };
    loop {
        let Some(first) = rx.recv().await else {
            return; // channel closed — the watch is gone
        };
        // Coalesce the storm: kinds for one path merge across the window
        // (macOS reports a create and the write that fills it separately).
        let mut batch: HashMap<String, &'static str> = HashMap::new();
        let mut born: HashSet<String> = HashSet::new();
        let mut new_dirs: HashMap<PathBuf, bool> = HashMap::new();
        let mut fold = |event: notify::Event| {
            let kind = kind_of(&event.kind);
            for p in &event.paths {
                if is_git_internal(p) || is_own_temp(p) {
                    continue;
                }
                if let Some(rel) = rel_to(&root, p) {
                    if kind != "deleted" && p.is_dir() && !p.is_symlink() {
                        // Made or moved in under a watched directory: a
                        // recursive watch would cover it, so this one does.
                        *new_dirs.entry(p.clone()).or_default() |= kind == "created";
                    }
                    if kind == "created" {
                        born.insert(rel.clone());
                    }
                    batch
                        .entry(rel)
                        .and_modify(|prev| *prev = merge_kinds(prev, kind))
                        .or_insert(kind);
                }
            }
        };
        fold(first);
        let window = tokio::time::sleep(Duration::from_millis(COALESCE_MS));
        tokio::pin!(window);
        loop {
            tokio::select! {
                more = rx.recv() => match more {
                    Some(event) => fold(event),
                    None => break,
                },
                () = &mut window => break,
            }
        }
        let Some((grown, found)) = watch_new_dirs(&root, watch, new_dirs).await else {
            return;
        };
        watch = grown;
        // The watch lives as long as its observers; between the last going
        // and the watch closing there is nobody to build events for.
        if !iii.is_observed_for(ON_CHANGED_FN, &probe) {
            continue;
        }
        for rel in found
            .iter()
            .filter(|p| !is_own_temp(p))
            .filter_map(|p| rel_to(&root, p))
        {
            born.insert(rel.clone());
            batch.insert(rel, "created");
        }
        let ignored_paths = ignored_under(&root, batch.keys()).await;
        for (path, kind) in batch.drain() {
            let on_disk = root.join(&path).exists();
            let Some(kind) = resolve_kind(kind, on_disk, born.contains(&path)) else {
                continue;
            };
            let ignored = ignored_paths.contains(&path);
            if ignored && !include_ignored {
                tracing::debug!(
                    path = %path,
                    "{ON_CHANGED_FN} skipped an ignored path (observe with include_ignored: true to receive it)"
                );
                continue;
            }
            let dir = kind != "deleted" && root.join(&path).is_dir();
            let event = ChangedEvent {
                path,
                kind: kind.to_string(),
                root: root_str.clone(),
                dir,
                ignored,
            };
            let payload = match serde_json::to_value(&event) {
                Ok(v) => v,
                Err(_) => continue,
            };
            // Calls ride their own tasks: awaiting them here would let one
            // hung call stop the pump from draining `rx`, fill the channel,
            // and silently drop distinct events.
            let iii = iii.clone();
            let request = CallRequest::new(ON_CHANGED_FN, payload)
                .metadata(metadata.clone())
                .action(CallAction::Void);
            tokio::spawn(async move {
                if let Err(e) = iii.call(request).await {
                    tracing::warn!(error = %e, path = %event.path, "{ON_CHANGED_FN} call failed");
                } else {
                    tracing::debug!(path = %event.path, kind = %event.kind, "{ON_CHANGED_FN} called");
                }
            });
        }
    }
}

/// Start the watch a first observer on `root` needs. The walk and the
/// watches go on a blocking thread: the SDK runs every hook on one runtime
/// thread. The caller puts the entry in the map before the walk ends, so a
/// removal landing meanwhile drops the watch too.
fn start_watch(
    iii: IIIClient,
    root: PathBuf,
    include_ignored: bool,
    observers: Members,
    open: impl FnOnce(&Path, Sender<notify::Event>) -> Option<DirWatch> + Send + 'static,
) -> WatchEntry {
    let (started, ready) = tokio::sync::watch::channel(None);
    let task = tokio::spawn(async move {
        let (tx, rx) = tokio::sync::mpsc::channel::<notify::Event>(1024);
        let walk_root = root.clone();
        let Ok(Some(watch)) = tokio::task::spawn_blocking(move || open(&walk_root, tx)).await
        else {
            started.send_replace(Some(false));
            return;
        };
        started.send_replace(Some(true));
        pump(iii, root, include_ignored, watch, rx).await;
    });
    WatchEntry {
        observers,
        ready,
        task,
    }
}

impl AddedHook for ChangedSource {
    async fn on_added(&self, obs: Observer) -> Result<(), ObserveRejection> {
        let args: ChangedArgs = obs.args()?;
        let (budget, all) = (self.budget, args.include_ignored);
        self.add(obs.id(), &args, move |root, tx| {
            DirWatch::open(root, tx, budget, all)
        })
        .await
    }
}

impl RemovedHook for ChangedSource {
    async fn on_removed(&self, obs: Observer) {
        tracing::info!(function_id = ON_CHANGED_FN, observer_id = %obs.id(), "watch released");
        self.release(obs.id());
    }
}

impl ChangedSource {
    /// Take an observer off its watch, and the watch down with its last.
    fn release(&self, id: &str) {
        lock(&self.keys).remove(id);
        lock(&self.watches).retain(|_, entry| {
            let mut observers = lock(&entry.observers);
            observers.remove(id);
            !observers.is_empty()
        });
    }

    /// The match key `id` is filed under: its watch's.
    fn key_of(&self, id: &str) -> Option<String> {
        lock(&self.keys).get(id).cloned()
    }

    /// The added hook with the watch setup handed in: resolve the root,
    /// join or start its watch, and wait for the watch to start.
    async fn add(
        &self,
        id: &str,
        args: &ChangedArgs,
        open: impl FnOnce(&Path, Sender<notify::Event>) -> Option<DirWatch> + Send + 'static,
    ) -> Result<(), ObserveRejection> {
        let resolver = self.resolver.read().await.clone();
        let root = watch_root(&args.path, &resolver)?;
        let shown = root.display().to_string();
        let include_ignored = args.include_ignored;
        // An observer added again (its args changed) may name another root.
        self.release(id);
        let mut ready = {
            let mut watches = lock(&self.watches);
            let key = (root.clone(), include_ignored);
            // A pump that died (a panic) must not swallow every later
            // observer: its replacement serves the observers it had too.
            let orphans = match watches.get(&key) {
                Some(entry) if entry.task.is_finished() => {
                    watches.remove(&key).map(|e| e.observers.clone())
                }
                _ => None,
            };
            let entry = watches.entry(key).or_insert_with(|| {
                start_watch(
                    self.iii.clone(),
                    root.clone(),
                    include_ignored,
                    orphans.unwrap_or_default(),
                    open,
                )
            });
            lock(&entry.observers).insert(id.to_string());
            entry.ready.clone()
        };
        // A removal landing mid-setup drops the sender: not a failure.
        let failed = ready
            .wait_for(Option::is_some)
            .await
            .is_ok_and(|started| *started == Some(false));
        if failed {
            self.release(id);
            return Err(ObserveRejection::new(
                WATCH_FAILED,
                format!("{ON_CHANGED_FN} cannot watch {shown}: the watcher did not start"),
            ));
        }
        lock(&self.keys).insert(id.to_string(), watch_key(&root, include_ignored));
        tracing::info!(
            function_id = ON_CHANGED_FN,
            observer_id = %id,
            root = %shown,
            include_ignored,
            "watch observed"
        );
        Ok(())
    }
}

/// Register `shell::on-changed` and its hooks. The hooks are set by id
/// before the function is registered, so they run for every observer.
pub fn register_changed(iii: &IIIClient, resolver: ResolverCell) {
    let source = ChangedSource {
        iii: iii.clone(),
        watches: Arc::new(Mutex::new(HashMap::new())),
        keys: Arc::new(Mutex::new(HashMap::new())),
        resolver,
        budget: CHANGED_WATCH_BUDGET,
    };
    let keys = source.clone();
    iii.on_observer_added_for(ON_CHANGED_FN, source.clone())
        .on_observer_removed_for(ON_CHANGED_FN, source)
        .on_observation_match_for(
            ON_CHANGED_FN,
            Match::keys(
                move |obs| Keys::from(keys.key_of(obs.id())),
                |call| Keys::from(call_watch_key(call)),
            ),
        );
    iii.register_function(
        ON_CHANGED_FN,
        RegisterFunction::new(|event: ChangedEvent| Ok::<_, Error>(event))
            .description(format!(
                "Called once for each change under a watched directory, whoever made it; \
                 observers receive the change {{ path, kind, root, dir, ignored }}. Observe \
                 with args {{ path }} naming the directory (jail-checked like every coder::* \
                 path; INVALID_PATH otherwise, WATCH_FAILED when the watcher does not \
                 start). Ignored paths (git-ignored; outside a repository data/, config/, \
                 .iii/, node_modules/) are skipped unless args also set include_ignored: \
                 true, which also watches inside ignored trees. Symlinks are not followed. \
                 A tree holding more than {CHANGED_WATCH_BUDGET} directories (fewer on a \
                 host with a low inotify limit) is watched breadth-first from the top for \
                 that many: changes deeper down go unreported."
            ))
            .args_format::<ChangedArgs>()
            .private(),
    );
    tracing::info!(
        function_id = ON_CHANGED_FN,
        "registered the workspace change feed"
    );
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn fallback_defers_to_git_from_a_subdirectory_watch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let paths = [
            "build.log".to_string(),
            "data/keep.txt".to_string(),
            "src/main.rs".to_string(),
        ];
        let ignored = super::ignored_under(&root.join("sub"), paths.iter()).await;
        assert!(ignored.contains("build.log"));
        assert!(!ignored.contains("data/keep.txt"));
        assert!(!ignored.contains("src/main.rs"));
    }

    #[test]
    fn resolve_kind_folds_transient_writes_and_real_deletions() {
        assert_eq!(super::resolve_kind("created", false, true), None);
        assert_eq!(super::resolve_kind("deleted", false, true), None);
        assert_eq!(super::resolve_kind("created", false, false), None);
        assert_eq!(
            super::resolve_kind("deleted", false, false),
            Some("deleted")
        );
        assert_eq!(
            super::resolve_kind("modified", false, false),
            Some("deleted")
        );
        assert_eq!(
            super::resolve_kind("modified", true, false),
            Some("modified")
        );
        assert_eq!(super::resolve_kind("created", true, true), Some("created"));
    }

    #[tokio::test]
    async fn fallback_ignores_engine_dirs_and_root_gitignore_outside_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        let paths = [
            "data/state/a.bin.tmp".to_string(),
            "config/shell-ui.yaml.tmp".to_string(),
            "todo/node_modules/x/index.js".to_string(),
            "build.log".to_string(),
            "src/main.rs".to_string(),
        ];
        let ignored = super::ignored_under(root, paths.iter()).await;
        assert!(ignored.contains("data/state/a.bin.tmp"));
        assert!(ignored.contains("config/shell-ui.yaml.tmp"));
        assert!(ignored.contains("todo/node_modules/x/index.js"));
        assert!(ignored.contains("build.log"));
        assert!(!ignored.contains("src/main.rs"));
    }

    #[tokio::test]
    async fn fallback_defers_to_git_inside_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(status.success());
        let paths = ["data/a.jsonl".to_string()];
        let ignored = super::ignored_under(root, paths.iter()).await;
        assert!(ignored.is_empty());
    }

    #[tokio::test]
    async fn git_ignored_reports_only_the_ignored_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(root)
                .args(args)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(
            root.join(".gitignore"),
            "data/
*.log
",
        )
        .unwrap();
        let paths = [
            "data/session-manager/a.jsonl".to_string(),
            "build.log".to_string(),
            "src/main.rs".to_string(),
        ];
        let ignored = super::git_ignored(root, paths.iter()).await;
        assert!(ignored.contains("data/session-manager/a.jsonl"));
        assert!(ignored.contains("build.log"));
        assert!(!ignored.contains("src/main.rs"));
    }

    /// It runs for every change under a watched root, so it asks for the
    /// ignore rules and nothing else.
    #[cfg(unix)]
    #[tokio::test]
    async fn git_ignored_runs_nothing_the_folder_names() {
        use crate::quiet_git::testing::{Programs, git, partial_clone, plain, repository};
        let dir = tempfile::tempdir().unwrap();
        let programs = Programs::new();
        let (origin, root) = (dir.path().join("origin"), dir.path().join("work"));
        repository(&origin, &[(".gitignore", "*.log\n"), ("a.txt", "a\n")]);
        partial_clone(&origin, &root, &programs.add("fetch", "exit 1"));
        // A rule file that a sparse checkout left out and the clone lacks.
        let rules = git(&origin, &["rev-parse", "HEAD:.gitignore"]);
        let entry = format!("100644,{rules},.gitignore");
        git(&root, &["update-index", "--add", "--cacheinfo", &entry]);
        git(&root, &["update-index", "--skip-worktree", ".gitignore"]);
        let watch = programs.add("watch", "printf '1\\0/\\0'");
        git(&root, &["config", "core.fsmonitor", &watch]);
        std::fs::write(root.join(".git/info/exclude"), "data/\n").unwrap();
        programs.ran();
        plain(
            &root,
            &["check-ignore", "--stdin", "-z"],
            "data/a.jsonl\0a.txt\0",
        );
        assert_eq!(programs.ran(), ["fetch", "watch"]);

        let paths = ["data/a.jsonl".to_string(), "a.txt".to_string()];
        let ignored = super::git_ignored(&root, paths.iter()).await;
        assert_eq!(programs.ran(), Vec::<String>::new());
        assert_eq!(ignored, HashSet::from(["data/a.jsonl".to_string()]));
    }

    /// The watch goes on without the answer. Time is paused, so it runs to
    /// the limit as soon as there is only git left to wait for.
    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn git_ignored_does_not_wait_for_a_git_that_does_not_answer() {
        let dir = tempfile::tempdir().unwrap();
        crate::quiet_git::testing::repository(dir.path(), &[("a.txt", "a\n")]);
        // Rules that never come: nothing writes to this pipe.
        let made = std::process::Command::new("mkfifo")
            .arg(dir.path().join(".gitignore"))
            .status();
        assert!(made.unwrap().success());
        let paths = ["a.txt".to_string(), "b.txt".to_string()];
        let ignored = super::git_ignored(dir.path(), paths.iter());
        let ignored = tokio::time::timeout(Duration::from_secs(600), ignored).await;
        assert_eq!(ignored.expect("still waiting for git"), HashSet::new());
    }

    #[tokio::test]
    async fn git_ignored_is_empty_outside_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["data/a.jsonl".to_string()];
        let ignored = super::git_ignored(dir.path(), paths.iter()).await;
        assert!(ignored.is_empty());
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn notify_kinds_map_onto_the_wire_vocabulary() {
        use notify::event::{CreateKind, EventKind, ModifyKind, RemoveKind};
        assert_eq!(kind_of(&EventKind::Create(CreateKind::File)), "created");
        assert_eq!(kind_of(&EventKind::Remove(RemoveKind::File)), "deleted");
        assert_eq!(kind_of(&EventKind::Modify(ModifyKind::Any)), "modified");
    }

    #[test]
    fn reads_and_metadata_touches_are_noise() {
        use notify::event::{
            AccessKind, CreateKind, DataChange, EventKind, MetadataKind, ModifyKind,
        };
        assert!(is_noise_kind(&EventKind::Access(AccessKind::Any)));
        assert!(is_noise_kind(&EventKind::Modify(ModifyKind::Metadata(
            MetadataKind::Any
        ))));
        assert!(!is_noise_kind(&EventKind::Modify(ModifyKind::Data(
            DataChange::Any
        ))));
        assert!(!is_noise_kind(&EventKind::Create(CreateKind::File)));
    }

    #[test]
    fn kinds_merge_toward_the_visible_outcome() {
        assert_eq!(merge_kinds("created", "modified"), "created");
        assert_eq!(merge_kinds("created", "deleted"), "deleted");
        assert_eq!(merge_kinds("deleted", "created"), "created");
        assert_eq!(merge_kinds("modified", "modified"), "modified");
    }

    #[test]
    fn git_internals_are_filtered() {
        assert!(is_git_internal(Path::new("/repo/.git/objects/ab")));
        assert!(!is_git_internal(Path::new("/repo/src/.gitignore")));
        assert!(!is_git_internal(Path::new("/repo/src/main.rs")));
    }

    #[test]
    fn own_atomic_write_temps_are_filtered() {
        assert!(is_own_temp(Path::new(
            "/w/index.html.coder-tmp-58416-681434000"
        )));
        assert!(is_own_temp(Path::new(
            "/w/a.txt.iii-tmp-1f2e3d4c-0000-0000-0000-000000000000"
        )));
        assert!(is_own_temp(Path::new(
            "/w/a.txt.tmp.0123456789abcdef0123456789abcdef"
        )));
        assert!(!is_own_temp(Path::new("/w/index.html")));
        assert!(!is_own_temp(Path::new("/w/notes.tmp.md")));
        assert!(!is_own_temp(Path::new("/w/archive.tmp.backup")));
    }

    #[test]
    fn rel_to_strips_the_root_and_skips_the_root_itself() {
        let root = Path::new("/srv/app");
        assert_eq!(
            rel_to(root, Path::new("/srv/app/a.rs")).as_deref(),
            Some("a.rs")
        );
        assert_eq!(
            rel_to(root, Path::new("/srv/app/x/y.rs")).as_deref(),
            Some("x/y.rs")
        );
        assert!(rel_to(root, Path::new("/srv/app")).is_none());
        assert!(rel_to(root, Path::new("/elsewhere/b.rs")).is_none());
    }

    #[test]
    fn args_need_a_path_and_include_ignored_is_opt_in() {
        let args: ChangedArgs = serde_json::from_value(json!({ "path": "/tmp/x" })).unwrap();
        assert!(!args.include_ignored, "ignored paths are opt-in");
        assert!(serde_json::from_value::<ChangedArgs>(json!({})).is_err());
        let schema = serde_json::to_value(schemars::schema_for!(ChangedArgs)).unwrap();
        assert_eq!(schema["required"], json!(["path"]));
    }

    /// Two watches on one root, one with include_ignored, both see a plain
    /// change: each call names the watch that made it, so an observer hears
    /// its own watch's calls once and never the other's.
    #[test]
    fn a_call_names_the_watch_that_made_it() {
        let root = Path::new("/w");
        let (plain, all) = (watch_key(root, false), watch_key(root, true));
        assert_eq!(plain, "/w|false");
        assert_ne!(plain, all);
        let call = Call {
            metadata: Some(json!({ WATCH_META: plain })),
            ..Call::default()
        };
        assert_eq!(call_watch_key(&call), Some("/w|false"));
        assert_eq!(call_watch_key(&Call::default()), None);
    }

    fn resolver_rooted_at(root: &Path) -> PathResolver {
        let cfg = crate::code::config::CoderConfig {
            base_paths: vec![root.to_path_buf()],
            ..Default::default()
        };
        PathResolver::new(&cfg).unwrap()
    }

    fn open_watch(
        root: &Path,
        budget: usize,
        all: bool,
    ) -> (DirWatch, tokio::sync::mpsc::Receiver<notify::Event>) {
        let (tx, rx) = tokio::sync::mpsc::channel(1024);
        (DirWatch::open(root, tx, budget, all).unwrap(), rx)
    }

    /// The directories a watch holds, relative to `root`, sorted.
    fn watched_dirs(watch: &DirWatch, root: &Path) -> Vec<String> {
        let mut names: Vec<String> = watch
            .watched
            .iter()
            .map(|dir| {
                dir.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    /// Whether `rx` names `path` within half a second.
    async fn saw(rx: &mut tokio::sync::mpsc::Receiver<notify::Event>, path: &Path) -> bool {
        let seen = async {
            while let Some(event) = rx.recv().await {
                if event.paths.iter().any(|p| p == path) {
                    return true;
                }
            }
            false
        };
        tokio::time::timeout(Duration::from_millis(500), seen)
            .await
            .unwrap_or(false)
    }

    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "FSEvents watches the root recursively")]
    async fn the_watch_walk_leaves_out_ignored_trees_git_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().canonicalize().unwrap().join("repo");
        for sub in [".git/objects", ".github", "src/deep", "target/debug"] {
            std::fs::create_dir_all(repo.join(sub)).unwrap();
        }
        std::fs::write(repo.join(".gitignore"), "target/\n*.log\n").unwrap();
        std::fs::write(repo.join("src/a.rs"), "").unwrap();
        std::fs::write(repo.join("src/b.log"), "").unwrap();
        std::os::unix::fs::symlink(repo.join("src"), repo.join("link")).unwrap();
        let (watch, _rx) = open_watch(&repo, 64, false);
        assert_eq!(
            watched_dirs(&watch, &repo),
            ["", ".github", "src", "src/deep"]
        );
        let made = HashMap::from([(repo.join("src"), true)]);
        let (_, found) = watch_new_dirs(&repo, watch, made).await.unwrap();
        assert_eq!(found, [repo.join("src/a.rs")]);
        // With include_ignored: ignored trees too, never .git or a symlink.
        let (watch, _rx) = open_watch(&repo, 64, true);
        assert_eq!(
            watched_dirs(&watch, &repo),
            ["", ".github", "src", "src/deep", "target", "target/debug"]
        );
        // Outside a repository: what `ignored_under` ignores there.
        let plain = dir.path().canonicalize().unwrap().join("plain");
        for sub in ["node_modules/pkg", ".iii/state", "app"] {
            std::fs::create_dir_all(plain.join(sub)).unwrap();
        }
        let (watch, _rx) = open_watch(&plain, 64, false);
        assert_eq!(watched_dirs(&watch, &plain), ["", "app"]);
        let (watch, _rx) = open_watch(&plain, 64, true);
        assert_eq!(
            watched_dirs(&watch, &plain),
            [
                "",
                ".iii",
                ".iii/state",
                "app",
                "node_modules",
                "node_modules/pkg"
            ]
        );
    }

    /// The IDE page observes with include_ignored to follow build output and
    /// dependency trees: its watch must reach inside them, when it starts and
    /// for directories made there later. A plain observer's must not.
    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "FSEvents watches the root recursively")]
    async fn only_an_include_ignored_watch_sees_inside_ignored_trees() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::create_dir(root.join("target")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        for all in [false, true] {
            let (watch, mut rx) = open_watch(&root, 64, all);
            let file = root.join(format!("target/{all}.txt"));
            std::fs::write(&file, "x").unwrap();
            assert_eq!(saw(&mut rx, &file).await, all, "include_ignored: {all}");

            let made = root.join(format!("target/made-{all}"));
            std::fs::create_dir(&made).unwrap();
            std::fs::write(made.join("y.txt"), "y").unwrap();
            let new_dirs = HashMap::from([(made.clone(), true)]);
            let (watch, found) = watch_new_dirs(&root, watch, new_dirs).await.unwrap();
            assert_eq!(watch.watched.contains(&made), all, "include_ignored: {all}");
            assert_eq!(found == [made.join("y.txt")], all, "include_ignored: {all}");
        }
    }

    /// A new directory is found only through its event. A build fills the
    /// channel, and the event of a directory made meanwhile is dropped: the
    /// watch must still take it, and the files written into it.
    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "FSEvents watches the root recursively")]
    async fn a_directory_made_while_the_channel_is_full_is_still_watched() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let watch = DirWatch::open(&root, tx, 64, true).unwrap();
        for i in 0..16 {
            std::fs::write(root.join(format!("f{i}.txt")), "x").unwrap();
        }
        let late = root.join("late");
        std::fs::create_dir(&late).unwrap();
        std::fs::write(late.join("x.txt"), "x").unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        while let Ok(event) = rx.try_recv() {
            assert!(!event.paths.contains(&late), "the channel had room");
        }
        let (watch, found) = watch_new_dirs(&root, watch, HashMap::new()).await.unwrap();
        assert!(watch.watched.contains(&late));
        assert_eq!(found, [late.join("x.txt")]);
        let file = late.join("y.txt");
        std::fs::write(&file, "y").unwrap();
        assert!(saw(&mut rx, &file).await);

        // The kernel's own queue overflowed: the tree is walked again from
        // the root, a plain watch's too, its files not reported as made.
        let (watch, _rx) = open_watch(&root, 64, false);
        std::fs::create_dir(root.join("unseen")).unwrap();
        lock(&watch.missed).insert(root.clone(), false);
        let (watch, found) = watch_new_dirs(&root, watch, HashMap::new()).await.unwrap();
        assert!(watch.watched.contains(&root.join("unseen")));
        assert!(found.is_empty(), "{found:?}");
    }

    /// One watch leaves most of the user's inotify watches to everyone
    /// else, whatever the host's limit: older kernels default to 8192.
    #[test]
    fn a_watch_takes_a_sixteenth_of_the_host_inotify_watches() {
        assert_eq!(host_budget(CHANGED_WATCH_BUDGET, Some(8_192)), 512);
        assert_eq!(host_budget(CHANGED_WATCH_BUDGET, Some(524_288)), 32_768);
        assert_eq!(host_budget(CHANGED_WATCH_BUDGET, Some(1_048_576)), 32_768);
        assert_eq!(host_budget(64, None), 64);
    }

    fn source_at(root: &Path, budget: usize) -> ChangedSource {
        ChangedSource {
            iii: IIIClient::new("ws://127.0.0.1:1"),
            watches: Default::default(),
            keys: Default::default(),
            resolver: Arc::new(tokio::sync::RwLock::new(Arc::new(resolver_rooted_at(root)))),
            budget,
        }
    }

    fn args(path: &Path, include_ignored: bool) -> ChangedArgs {
        ChangedArgs {
            path: path.to_string_lossy().into_owned(),
            include_ignored,
        }
    }

    /// What the added hook does for observer `id` with these args.
    async fn observe(
        source: &ChangedSource,
        id: &str,
        path: &Path,
        all: bool,
    ) -> Result<(), ObserveRejection> {
        let budget = source.budget;
        source
            .add(id, &args(path, all), move |root, tx| {
                DirWatch::open(root, tx, budget, all)
            })
            .await
    }

    /// A tree past the budget is watched from its top down as far as the
    /// budget goes — what a file tree shows first — and its observer is
    /// accepted: refusing it left the page with no live updates at all.
    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "FSEvents watches the root recursively")]
    async fn a_root_past_the_budget_keeps_its_top_and_is_still_observed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for sub in ["a/b/c", "e", "f"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        let (watch, _rx) = open_watch(&root, 4, false);
        assert_eq!(watched_dirs(&watch, &root), ["", "a", "e", "f"]);
        // A directory made once the budget is spent stays out.
        std::fs::create_dir(root.join("g")).unwrap();
        let made = HashMap::from([(root.join("g"), true)]);
        let (watch, _) = watch_new_dirs(&root, watch, made).await.unwrap();
        assert!(!watch.watched.contains(&root.join("g")));

        let source = source_at(&root, 4);
        observe(&source, "o1", &root, false).await.unwrap();
        assert_eq!(source.key_of("o1"), Some(watch_key(&root, false)));
    }

    /// A directory whose create event found the channel full is kept for
    /// the pump to watch, but never a .git: the pump and the walk skip it.
    #[tokio::test]
    #[cfg_attr(target_os = "macos", ignore = "FSEvents watches the root recursively")]
    async fn a_dropped_git_directory_is_not_kept_for_watching() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        let watch = DirWatch::open(&root, tx, 64, true).unwrap();
        std::fs::write(root.join("fill"), "x").unwrap(); // the one slot
        std::thread::sleep(Duration::from_millis(200));
        std::fs::create_dir(root.join(".git")).unwrap();
        std::fs::create_dir(root.join("sub")).unwrap();
        let missed = || lock(&watch.missed).keys().cloned().collect::<HashSet<_>>();
        for _ in 0..50 {
            if missed().contains(&root.join("sub")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(missed().contains(&root.join("sub")), "{:?}", missed());
        assert!(!missed().contains(&root.join(".git")), "{:?}", missed());
    }

    /// A watch whose pump died is replaced on the next observer, and the
    /// replacement keeps serving every observer the dead one had.
    #[tokio::test]
    async fn a_replaced_watch_keeps_the_observers_of_the_dead_one() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let source = source_at(&root, 64);
        observe(&source, "o1", &root, false).await.unwrap();
        lock(&source.watches)
            .values()
            .for_each(|entry| entry.task.abort());
        while lock(&source.watches)
            .values()
            .any(|entry| !entry.task.is_finished())
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        observe(&source, "o2", &root, false).await.unwrap();
        let watches = lock(&source.watches);
        assert_eq!(watches.len(), 1);
        let entry = watches.values().next().unwrap();
        assert!(!entry.task.is_finished());
        let mut served: Vec<String> = lock(&entry.observers).iter().cloned().collect();
        served.sort();
        assert_eq!(served, ["o1", "o2"]);
    }

    /// Every open pane observes its root: one watch per root (and
    /// include_ignored) serves them all, and lives until the last goes.
    /// Each observer is filed under its own watch's key.
    #[tokio::test]
    async fn observers_of_one_root_share_one_watch_until_the_last_goes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        let source = source_at(&root, 64);
        for (id, all) in [("o1", false), ("o2", false), ("o3", true)] {
            observe(&source, id, &root, all).await.unwrap();
            assert_eq!(source.key_of(id), Some(watch_key(&root, all)), "{id}");
        }
        let live = || {
            let watches = source.watches.lock().unwrap();
            watches.values().filter(|w| !w.task.is_finished()).count()
        };
        assert_eq!(live(), 2, "one watch per root and include_ignored");
        for (id, left) in [("o1", 2), ("o2", 1), ("o3", 0)] {
            source.release(id);
            assert_eq!(live(), left, "after removing {id}");
            assert_eq!(source.key_of(id), None, "{id}");
        }
    }

    /// The SDK runs every hook on one current-thread runtime, as this
    /// test does: the walk must not hold it, and a removal landing mid-walk
    /// drops the watch instead of leaking it.
    #[tokio::test]
    async fn an_observer_sets_its_watch_up_off_the_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let source = source_at(&root, 64);
        let (started, walking) = tokio::sync::oneshot::channel::<()>();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let open = move |root: &Path, tx| {
            let _ = started.send(());
            let _ = gate.recv_timeout(Duration::from_secs(10));
            DirWatch::open(root, tx, 64, false)
        };
        let begun = std::time::Instant::now();
        let observed = args(&root, false);
        let (added, ()) = tokio::join!(source.add("o1", &observed, open), async {
            walking.await.unwrap();
            source.release("o1");
            release.send(()).unwrap();
        });
        added.unwrap();
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "the walk held the runtime"
        );
        assert!(source.watches.lock().unwrap().is_empty());
    }

    #[test]
    fn watch_root_validates_existence_kind_and_jail() {
        let tmp = tempfile::tempdir().unwrap();
        let jail = tmp.path().canonicalize().unwrap();
        let resolver = resolver_rooted_at(&jail);

        let err = watch_root("/definitely/not/here-xyz", &resolver).unwrap_err();
        assert_eq!(err.code, INVALID_PATH);
        assert!(err.message.contains("cannot watch"), "{err}");

        let sub = jail.join("watched");
        std::fs::create_dir(&sub).unwrap();
        let ok = watch_root(&sub.to_string_lossy(), &resolver).unwrap();
        assert!(ok.is_dir());

        let file = jail.join("f.txt");
        std::fs::write(&file, "x").unwrap();
        let err = watch_root(&file.to_string_lossy(), &resolver).unwrap_err();
        assert_eq!(err.code, INVALID_PATH);
        assert!(err.message.contains("not a directory"), "{err}");

        // The jail holds: an existing directory OUTSIDE the allowed root
        // is refused exactly like reading it would be.
        let outside = tempfile::tempdir().unwrap();
        let err = watch_root(&outside.path().to_string_lossy(), &resolver).unwrap_err();
        assert_eq!(err.code, INVALID_PATH);
        assert!(err.message.contains("cannot watch"), "{err}");
    }

    /// A rejected observer is not filed and holds no watch.
    #[tokio::test]
    async fn a_rejected_observer_holds_no_watch() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let source = source_at(&root, 64);
        let err = source
            .add("o1", &args(&root, false), |_, _| None)
            .await
            .unwrap_err();
        assert_eq!(err.code, WATCH_FAILED);
        assert_eq!(source.key_of("o1"), None);
        assert!(source.watches.lock().unwrap().is_empty());
    }
}
