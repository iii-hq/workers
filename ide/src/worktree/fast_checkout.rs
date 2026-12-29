// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! Fills a new worktree from a checkout kept for that, copy-on-write, instead
//! of writing every file again.
//!
//! Git wrote each kept checkout itself, into a folder nobody works in:
//! `<cache>/<repository>/<tree>-<settings>/{files,index,seal}`. A new worktree
//! gets a clone of the closest one, and git moves it on when its tree is
//! another. Whatever this cannot reproduce exactly is left to plain git.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use super::clone_dir::{
    Staging, blocking, clash_after, clashes_before, is_hex, kept_in, place, probe, same_volume,
    seal, stage, tidy, touch,
};
use super::disk::on_disk;
use super::git::{At, PART, Pipe, command, hooks_of};
use super::index_stat::{Index, os_path};
use super::list::listed;
use crate::config::ShellConfig;
use crate::exec::host::kill_process_group;

/// Moving a clone over fewer files than this is cheaper than keeping, and
/// later deleting, one more checkout.
const FAR: usize = 500;
const GIT_LIMIT: Duration = Duration::from_secs(600);
/// The first git that names its own attributes files.
const OLDEST_GIT: (u32, u32) = (2, 42);
/// The settings that change what a checkout writes, or that rule this out.
const SETTINGS: &str = "^(core\\.(autocrlf|eol|symlinks|safecrlf|checkroundtripencoding|precomposeunicode|ignorecase|filemode|attributesfile|sparsecheckout)|extensions\\.|attr\\.tree$|hook\\..*\\.event$)";
/// For git's work on a kept checkout: the one index format read here.
const PLAIN_INDEX: [&str; 6] = [
    "index.version=2",
    "index.skipHash=false",
    "core.splitIndex=false",
    "core.untrackedCache=false",
    "core.fsmonitor=false",
    "core.sparseCheckout=false",
];
/// Nothing of the repository's own runs, and submodules stay alone.
const QUIET: [&str; 2] = ["core.hooksPath=/dev/null", "submodule.recurse=false"];

/// Whether [`CheckoutCache::fill`] did the checkout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filled {
    /// Every file is there and git's index matches. So many bytes are the
    /// worktree's own, as the kept checkout had these files otherwise.
    Yes { own: u64 },
    /// The worktree is unusable now: take it back and use plain git.
    No,
}

pub struct CheckoutCache {
    pub(super) dir: PathBuf,
    /// One checkout is written at a time.
    writing: tokio::sync::Mutex<()>,
}

/// What a worktree has to hold, and where its kept checkouts are.
struct Target {
    tree: String,
    settings: String,
    bucket: PathBuf,
    index: PathBuf,
    /// `post-index-change` would run while git writes the index.
    hook: PathBuf,
}

struct Kept {
    dir: PathBuf,
    tree: String,
}

/// What differs between two trees.
#[derive(Default)]
struct Changes {
    count: usize,
    /// Git leaves a file alone whose attributes changed but not its content.
    attributes: bool,
    added: Vec<Vec<u8>>,
    /// Added or changed: what git writes itself.
    written: Vec<Vec<u8>>,
}

impl CheckoutCache {
    /// `dir` should be on the volume the worktrees are on.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            writing: tokio::sync::Mutex::new(()),
        }
    }

    /// Checks out HEAD in `worktree`, which was just registered with
    /// `git worktree add --no-checkout`. Runs no hooks: `post-checkout` is
    /// the caller's.
    pub async fn fill(&self, worktree: &Path, cfg: &ShellConfig) -> Filled {
        match self.try_fill(At { dir: worktree, cfg }).await {
            Some(own) => Filled::Yes { own },
            None => Filled::No,
        }
    }

    /// Keeps a checkout of this worktree's HEAD tree for the next one, unless
    /// a close one is kept already. Writes a whole checkout: for a background
    /// task.
    pub async fn remember(&self, worktree: &Path, cfg: &ShellConfig) {
        let _one_at_a_time = self.writing.lock().await;
        let _ = self.keep(At { dir: worktree, cfg }).await;
        let dir = self.dir.clone();
        blocking("tidying", move || {
            tidy(&dir);
            Ok(())
        })
        .await;
    }

    /// Where a repository's are kept, by its canonical common folder.
    pub(super) fn bucket(&self, common: &Path) -> PathBuf {
        self.dir
            .join(digest([common.as_os_str().as_encoded_bytes()]))
    }

    async fn try_fill(&self, worktree: At<'_>) -> Option<u64> {
        // Never a main checkout, whose `.git` is the repository.
        if !worktree.dir.join(".git").symlink_metadata().ok()?.is_file() {
            return None;
        }
        let target = self.target(worktree).await?;
        let (base, changes) = closest(worktree, target.kept(), &target.tree).await?;
        touch(&base.dir);
        touch(&target.bucket);
        let from = base.dir.clone();
        let staged = blocking("cloning a kept checkout", move || stage(&from)).await??;
        let (to, index) = (worktree.dir.to_path_buf(), target.index.clone());
        let staged = blocking("placing a clone", move || place(staged, &to, &index)).await?;
        // The files may have brought the hook, in a tracked hooks folder.
        if target.hook.exists() {
            return None;
        }
        let Some(changes) = changes else {
            return Some(0);
        };
        if clashes_before(worktree.dir, &staged.index, &changes.added)
            || writes_with_filter(worktree, &changes.written).await?
        {
            return None;
        }
        let mut args: Vec<&str> = QUIET.iter().flat_map(|set| ["-c", *set]).collect();
        args.extend(["read-tree", "-m", "-u", &base.tree, &target.tree]);
        git(worktree, &args, None, None).await?;
        if target.hook.exists() || clash_after(worktree.dir, &changes.added) {
            return None;
        }
        let files = changes.written.iter().map(|path| os_path(path));
        let files = files.filter_map(|path| worktree.dir.join(path).symlink_metadata().ok());
        Some(files.map(|file| on_disk(file.len())).sum())
    }

    async fn keep(&self, worktree: At<'_>) -> Option<()> {
        // Made here, as `target` looks at what this folder's disk can do.
        blocking("making the cache folder", {
            let dir = self.dir.clone();
            move || fs::create_dir_all(dir)
        })
        .await?;
        let target = self.target(worktree).await?;
        let kept = target.kept();
        if kept.iter().any(|kept| kept.tree == target.tree) {
            return None;
        }
        let mut base = None;
        for kept in kept {
            match changes(worktree, &kept.tree, &target.tree).await {
                Some(changes) if changes.attributes => {}
                Some(changes) if changes.count < FAR => return None,
                Some(_) => base = base.or(Some(kept)),
                None => {}
            }
        }
        fs::create_dir_all(&target.bucket).ok()?;
        if uses_filter(worktree, &target).await? {
            return None;
        }
        let moved = match base {
            Some(base) => moved(worktree, &base, &target.tree).await,
            None => None,
        };
        let staging = match moved {
            Some(staging) => staging,
            None => {
                let staging = Staging::new(&target.bucket).ok()?;
                fs::create_dir(staging.files()).ok()?;
                let args = ["read-tree", "--reset", "-u", &target.tree];
                private_git(worktree, &staging, &args, None).await?;
                staging
            }
        };
        let to = target
            .bucket
            .join(format!("{}-{}", target.tree, target.settings));
        blocking("keeping a checkout", move || {
            // The files' own times; git leaves out those it wrote just now.
            let unfit = || io::Error::other("its index does not fit its files");
            let mut index = Index::parse(fs::read(staging.index())?).ok_or_else(unfit)?;
            if !index.restat(&staging.files(), false)? {
                return Err(unfit());
            }
            fs::write(staging.index(), index.bytes())?;
            seal(&staging.files(), &index.folders(), &staging.0.join("seal"))?;
            fs::rename(&staging.0, to)
        })
        .await
    }

    /// `None` for every setup this cannot reproduce.
    async fn target(&self, worktree: At<'_>) -> Option<Target> {
        // The main checkout's hooks count, as when git does it: a relative
        // `core.hooksPath` would lead into this worktree.
        let all = listed(worktree).await.ok()?;
        let main = At {
            dir: &all.first()?.path,
            ..worktree
        };
        let hooks = hooks_of(main).await.ok()?;
        let refs = [
            "-c",
            &hooks,
            "rev-parse",
            "--path-format=absolute",
            "--show-object-format",
            "--git-common-dir",
            "--git-path",
            "index",
            "--git-path",
            "hooks/post-index-change",
            "HEAD^{tree}",
        ];
        let settings = ["config", "--null", "--get-regexp", SETTINGS];
        let (version, refs, settings, system, global) = tokio::join!(
            git(worktree, &["version"], None, None),
            git(worktree, &refs, None, None),
            asked(worktree, &settings),
            asked(worktree, &["var", "GIT_ATTR_SYSTEM"]),
            asked(worktree, &["var", "GIT_ATTR_GLOBAL"]),
        );
        if !new_enough(&String::from_utf8_lossy(&version?)) {
            return None;
        }
        let refs = refs?;
        let lines: Vec<&[u8]> = refs.trim_ascii_end().split(|b| *b == b'\n').collect();
        let [b"sha1", common, index, hook, tree] = lines[..] else {
            return None;
        };
        let tree = String::from_utf8(tree.to_vec()).ok()?;
        let (common, hook) = (os_path(common), os_path(hook));
        if !is_hex(&tree, 40) || hook.exists() {
            return None;
        }
        let settings = settings?.unwrap_or_default();
        if !reproducible(&settings) {
            return None;
        }
        let common = common.canonicalize().ok()?;

        let mut attributes = vec![common.join("info/attributes")];
        for file in [system?, global?].into_iter().flatten() {
            let file = os_path(file.trim_ascii_end());
            // Read from each checkout, so it is another file in each.
            if !file.is_absolute() {
                return None;
            }
            attributes.push(file);
        }
        if !same_volume(&self.dir, worktree.dir) {
            return None;
        }
        let attributes = attributes.iter().map(fs::read);
        let mut parts = vec![probe(&self.dir)?.into_bytes(), settings];
        parts.extend(attributes.map(Result::unwrap_or_default));
        Some(Target {
            tree,
            settings: digest(parts.iter().map(Vec::as_slice)),
            bucket: self.bucket(&common),
            index: os_path(index),
            hook,
        })
    }
}

impl Target {
    /// The kept checkouts with these settings, the last used first.
    fn kept(&self) -> Vec<Kept> {
        kept_in(&self.bucket)
            .into_iter()
            .filter_map(|dir| {
                let name = dir.file_name()?.to_str()?;
                let tree = name.strip_suffix(&self.settings)?.strip_suffix('-')?;
                let tree = tree.to_string();
                Some(Kept { dir, tree })
            })
            .collect()
    }
}

/// A private copy of `base` that git moved to `tree`.
async fn moved(worktree: At<'_>, base: &Kept, tree: &str) -> Option<Staging> {
    let from = base.dir.clone();
    let staging = blocking("cloning a kept checkout", move || {
        let Some(staged) = stage(&from)? else {
            return Ok(None);
        };
        fs::write(staged.staging.index(), staged.index.bytes())?;
        Ok(Some(staged.staging))
    })
    .await??;
    let args = ["read-tree", "-m", "-u", &base.tree, tree];
    private_git(worktree, &staging, &args, None).await?;
    Some(staging)
}

/// The first that git can move to `tree`; one that is there already wins.
async fn closest(
    worktree: At<'_>,
    mut kept: Vec<Kept>,
    tree: &str,
) -> Option<(Kept, Option<Changes>)> {
    if let Some(same) = kept.iter().position(|kept| kept.tree == tree) {
        return Some((kept.swap_remove(same), None));
    }
    for kept in kept {
        match changes(worktree, &kept.tree, tree).await {
            Some(changes) if !changes.attributes => return Some((kept, Some(changes))),
            _ => {}
        }
    }
    None
}

async fn changes(worktree: At<'_>, from: &str, to: &str) -> Option<Changes> {
    let how = ["diff-tree", "-r", "-z", "--name-status", "--no-renames"];
    let args = [&how[..], &[from, to]].concat();
    let out = git(worktree, &args, None, None).await?;
    let fields: Vec<&[u8]> = out.split(|b| *b == 0).collect();
    let mut changes = Changes::default();
    for [status, path] in fields.as_chunks::<2>().0 {
        changes.count += 1;
        changes.attributes |= *path == b".gitattributes" || path.ends_with(b"/.gitattributes");
        if *status == b"A" {
            changes.added.push(path.to_vec());
        }
        if *status != b"D" {
            changes.written.push(path.to_vec());
        }
    }
    Some(changes)
}

/// What a filter such as Git LFS writes can depend on the network and more.
async fn uses_filter(worktree: At<'_>, target: &Target) -> Option<bool> {
    // An index of the tree alone, for the attributes the tree has.
    let staging = Staging::new(&target.bucket).ok()?;
    // Stays empty, but git wants its work tree to be there.
    fs::create_dir(staging.files()).ok()?;
    private_git(worktree, &staging, &["read-tree", &target.tree], None).await?;
    let files = private_git(worktree, &staging, &["ls-files", "-z"], None).await?;
    let args = ["check-attr", "--cached", "--all", "-z", "--stdin"];
    let out = private_git(worktree, &staging, &args, Some(&files)).await?;
    Some(names_filter(&out))
}

/// Here the attributes are those of the clone, which the move leaves alone.
async fn writes_with_filter(worktree: At<'_>, files: &[Vec<u8>]) -> Option<bool> {
    let list: Vec<u8> = files
        .iter()
        .flat_map(|f| [f.as_slice(), &[0]].concat())
        .collect();
    let args = ["check-attr", "--all", "-z", "--stdin"];
    let out = git(worktree, &args, None, Some(&list)).await?;
    Some(names_filter(&out))
}

/// `<path> <attribute> <value>`. Any value counts: `unset` can name a driver.
fn names_filter(attributes: &[u8]) -> bool {
    attributes
        .split(|b| *b == 0)
        .skip(1)
        .step_by(3)
        .any(|name| name == b"filter")
}

fn new_enough(version: &str) -> bool {
    let mut numbers = version
        .trim_start_matches("git version ")
        .split('.')
        .map_while(|number| number.trim().parse().ok());
    matches!((numbers.next(), numbers.next()), (Some(a), Some(b)) if (a, b) >= OLDEST_GIT)
}

/// Whether nothing in `git config --null` output rules a kept checkout out.
fn reproducible(settings: &[u8]) -> bool {
    let settings = String::from_utf8_lossy(settings);
    let mut sparse = false;
    for setting in settings.split_terminator('\0') {
        let (key, value) = setting.split_once('\n').unwrap_or((setting, "true"));
        let value = value.to_ascii_lowercase();
        match key {
            "core.sparsecheckout" => {
                sparse = !matches!(value.as_str(), "false" | "no" | "off" | "0");
            }
            // Attributes from a branch, which moves on.
            "attr.tree" => return false,
            // `core.hooksPath` does not turn off a hook from the settings.
            _ if key.starts_with("hook.") && value == "post-index-change" => return false,
            _ => {}
        }
    }
    !sparse
}

pub(super) fn digest<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    format!("{:x}", hash.finalize())[..16].to_string()
}

/// Git on the index and files in `staging`, away from the worktree's own.
async fn private_git(
    worktree: At<'_>,
    staging: &Staging,
    args: &[&str],
    input: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let mut work_tree = std::ffi::OsString::from("--work-tree=");
    work_tree.push(staging.files());
    let settings = PLAIN_INDEX.iter().chain(&QUIET);
    let settings = settings.flat_map(|set| ["-c", *set]);
    let mut all: Vec<&OsStr> = settings.map(OsStr::new).collect();
    all.push(&work_tree);
    all.extend(args.iter().map(OsStr::new));
    git(worktree, &all, Some(&staging.index()), input).await
}

/// What a successful git printed. Started as `super::git` starts it: a filter
/// or a helper sees no more of the worker's environment than there.
async fn git<S: AsRef<OsStr>>(
    at: At<'_>,
    args: &[S],
    index: Option<&Path>,
    input: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let (code, answer, said) = run(at, args, index, input).await?;
    if code != 0 {
        let step = step(args);
        tracing::warn!(code, said = %printable(&said), "fast checkout: git {step} failed");
        return None;
    }
    Some(answer)
}

/// For a question that git may have no answer to, which it says with 1:
/// `Some(None)`. `None` when it could not be asked, as an older git does not
/// know every question.
async fn asked(at: At<'_>, args: &[&str]) -> Option<Option<Vec<u8>>> {
    match run(at, args, None, None).await? {
        (0, answer, _) => Some(Some(answer)),
        (1, ..) => Some(None),
        (code, _, said) => {
            let step = step(args);
            tracing::debug!(code, said = %printable(&said), "fast checkout: git {step} has no answer");
            None
        }
    }
}

/// Git's own name for what it was told to do.
fn step<S: AsRef<OsStr>>(args: &[S]) -> String {
    let words = args.iter().map(|arg| arg.as_ref().to_string_lossy());
    let mut words = words.filter(|word| !word.starts_with('-') && !word.contains('='));
    words.next().unwrap_or_default().into_owned()
}

/// What git said, for the log. A line with an address stays out: that can hold
/// a password, and a partial clone asks its remote for files. The rest can hold
/// a file's name, which can be anything.
fn printable(said: &str) -> String {
    let lines = said.lines().map(str::trim);
    let lines =
        lines.filter(|line| !line.is_empty() && !line.contains("://") && !line.contains('@'));
    let shown = |line: &str| {
        let mut shown = String::new();
        for c in line.chars().take(300) {
            match c {
                '\'' | '"' => shown.push(c),
                c => shown.extend(c.escape_debug()),
            }
        }
        shown
    };
    lines.take(5).map(shown).collect::<Vec<_>>().join("; ")
}

/// Git's exit code and answer, and what it said when it failed.
async fn run<S: AsRef<OsStr>>(
    at: At<'_>,
    args: &[S],
    index: Option<&Path>,
    input: Option<&[u8]>,
) -> Option<(i32, Vec<u8>, String)> {
    let mut command = command(at).ok()?;
    command.args(args);
    run_for(GIT_LIMIT, command, index, input).await
}

async fn run_for(
    limit: Duration,
    mut command: Command,
    index: Option<&Path>,
    input: Option<&[u8]>,
) -> Option<(i32, Vec<u8>, String)> {
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let mut child = command.spawn().ok()?;
    let pid = child.id();
    #[cfg(windows)]
    let tree = crate::repository::windows::Tree::loose(&child);
    let (stdin, mut stdout) = (child.stdin.take(), child.stdout.take()?);
    // Nobody waits for its end: an ssh that git started for a partial clone can
    // stay for the next connection, and holds it open.
    let said = Pipe::read(child.stderr.take(), PART);
    let feed = async move {
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            let _ = stdin.write_all(input).await;
        }
    };
    let answer = async {
        let mut answer = Vec::new();
        // Both at once: git answers while it still reads.
        let (_, read) = tokio::join!(feed, stdout.read_to_end(&mut answer));
        read.ok()?;
        // Only now: the number of a git that was waited for can be another's.
        Some((child.wait().await.ok()?.code()?, answer))
    };
    if let Ok(answer) = tokio::time::timeout(limit, answer).await {
        let (code, answer) = answer?;
        let said = match code {
            0 => String::new(),
            _ => said.text().await,
        };
        return Some((code, answer, said));
    }
    // With what git started, such as a file watcher.
    kill_process_group(pid);
    #[cfg(windows)]
    if let Some(tree) = tree {
        tree.end();
    }
    // Where there are no groups, at least git itself.
    let _ = child.start_kill();
    // One that hangs in the system, on a drive that is gone, never ends.
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    let args: Vec<&OsStr> = command.as_std().get_args().collect();
    tracing::warn!("fast checkout: git {} took too long", step(&args));
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a file watcher that goes on writing after git was given up.
    #[cfg(unix)]
    #[tokio::test]
    async fn what_git_started_ends_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = ShellConfig::default();
        let at = At {
            dir: dir.path(),
            cfg: &cfg,
        };
        let mut git = command(at).unwrap();
        git.args([
            "-c",
            "alias.w=!echo $PPID > git; sh -c 'sleep 2; echo late > late' & wait",
            "w",
        ]);
        let limit = Duration::from_millis(500);
        assert!(run_for(limit, git, None, None).await.is_none());
        let git = std::fs::read_to_string(dir.path().join("git")).unwrap();
        // SAFETY: signal 0 only asks whether the process is there.
        let there = unsafe { libc::kill(git.trim().parse().unwrap(), 0) } == 0;
        assert!(!there, "git was not waited for");
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(!dir.path().join("late").exists());
    }

    #[test]
    fn only_git_that_names_its_attributes_files_is_used() {
        for (version, enough) in [
            ("git version 2.41.9", false),
            ("git version 2.42.0\n", true),
            ("git version 2.54.0 (Apple Git-157)", true),
            ("git version 3.0.rc1", true),
            ("git version 1.99", false),
            ("something else", false),
        ] {
            assert_eq!(new_enough(version), enough, "{version}");
        }
    }

    #[test]
    fn a_failure_is_named_without_any_address() {
        let args = ["-c", "core.hooksPath=/dev/null", "read-tree", "-m", "-u"];
        assert_eq!(step(&args), "read-tree");
        let said = "warning: one\n\nfatal: unable to access 'https://me:secret@example.com/r.git/': no\ngit@example.com: denied\nerror: 'two'\n";
        assert_eq!(printable(said), "warning: one; error: 'two'");
        assert_eq!(
            printable("a\u{1b}[31mred\u{202e}b"),
            r"a\u{1b}[31mred\u{202e}b"
        );
        let many = "fatal: again\n".repeat(1000);
        assert_eq!(printable(&many).matches("again").count(), 5);
        assert_eq!(printable(&"x".repeat(1000)).len(), 300);
    }

    // Prevents: ten minutes of waiting for a stream that what git started keeps.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_process_git_leaves_behind_holds_nothing_up() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = ShellConfig::default();
        let at = At {
            dir: dir.path(),
            cfg: &cfg,
        };
        let began = std::time::Instant::now();
        for code in [0, 3] {
            // Only the error stream stays open.
            let left = format!(
                "alias.left=!sleep 60 </dev/null >/dev/null & echo answer; echo said >&2; exit {code}"
            );
            let (ended, answer, said) = run(at, &["-c", &left, "left"], None, None).await.unwrap();
            assert_eq!((ended, &answer[..]), (code, &b"answer\n"[..]));
            assert_eq!(said.trim(), if code == 0 { "" } else { "said" });
        }
        assert!(began.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn settings_that_cannot_be_reproduced_are_refused() {
        assert!(reproducible(b""));
        assert!(reproducible(
            b"core.sparsecheckout\ntrue\0core.sparsecheckout\nfalse\0"
        ));
        assert!(reproducible(b"hook.lint.event\npre-commit\0"));
        assert!(!reproducible(b"core.sparsecheckout\0"));
        assert!(!reproducible(b"attr.tree\nmain\0"));
        assert!(!reproducible(b"hook.x.event\npost-index-change\0"));
    }
}
