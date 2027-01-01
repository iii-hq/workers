//! Running git for the worktree functions: no inherited `GIT_*` pointers, no
//! prompt, killed with all it started when it takes too long. And one lock
//! per path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::config::ShellConfig;
use crate::exec::host::build_command;
use crate::exec::policy::ExecOverrides;
use crate::fs::error::FsError;
use crate::quiet_git;

use super::setup::Setup;

pub struct Output {
    /// `false` when something git started still holds stdout open: there may
    /// be more of it than this.
    whole: bool,
    /// `None` when the command was stopped: by a signal or by `limit`.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// Without a `code`: what became of the folder it was to make, see [`git_for`].
    pub left: Left,
}

/// What a stopped git left at the path of the folder it was to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// Nothing: what may be there is somebody else's.
    Nothing,
    /// The very folder that was there while git still ran.
    TheSame,
    /// Something that wasn't there then, or couldn't be looked at.
    Unclear,
}

impl Output {
    /// Of a git that did not come to its end, and left nothing.
    pub fn stopped(why: impl Into<String>) -> Self {
        Self {
            whole: false,
            code: None,
            stdout: String::new(),
            stderr: why.into(),
            left: Left::Nothing,
        }
    }

    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// For a question git answers with 0 for yes and 1 for no. Anything else
    /// is a failure, never a "no".
    pub fn yes(&self) -> Result<bool, FsError> {
        match self.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(self.failure()),
        }
    }

    /// All that a successful run printed.
    pub fn all(&self) -> Result<&str, FsError> {
        if !self.ok() {
            return Err(self.failure());
        }
        if !self.whole {
            return Err(FsError::new("S216", "git's answer did not come to its end"));
        }
        Ok(&self.stdout)
    }

    pub fn failure(&self) -> FsError {
        FsError::new("S216", format!("git failed: {}", self.stderr.trim()))
    }

    /// The trimmed stdout of a successful run that printed something.
    pub fn line(&self) -> Option<&str> {
        let text = self.stdout.trim();
        (self.ok() && !text.is_empty()).then_some(text)
    }
}

/// Reading refs and config takes milliseconds; a slow disk gets a while.
pub const QUICK: Duration = Duration::from_secs(30);

/// Looking at every file of a large repository.
pub const LOOK_LIMIT: Duration = Duration::from_secs(120);

/// The folder git runs in, under the worker's exec settings.
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub dir: &'a Path,
    pub cfg: &'a ShellConfig,
}

/// `git` in `at`, started the way `shell::exec` starts a command, so that a
/// hook or a credential helper sees no more of the worker's environment than
/// there. The arguments are the caller's to add.
pub fn command(at: At<'_>) -> Result<tokio::process::Command, FsError> {
    let mut cmd = build_command(&["git".to_string()], at.cfg, &ExecOverrides::default())
        .map_err(|e| FsError::new("S216", e))?;
    cmd.current_dir(at.dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env("GIT_TERMINAL_PROMPT", "0")
        // The messages this module reads; hooks keep the person's locale.
        .env("LANGUAGE", "C");
    // Without it nothing finds a server on Windows, whatever `env.allow` says.
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root);
    }
    Ok(cmd)
}

pub async fn git(at: At<'_>, args: &[&str], limit: Duration) -> Result<Output, FsError> {
    git_for(at, args, limit, None, None).await
}

/// A git that only looks, at a folder others write in: it starts none of the
/// programs the settings there name, and fetches nothing (see [`quiet_git`]).
/// Files with a filter are compared as they are on disk.
pub async fn look(at: At<'_>, args: &[&str], limit: Duration) -> Result<Output, FsError> {
    let argv: Vec<String> = ["git", "--no-optional-locks"]
        .iter()
        .chain(args)
        .map(|arg| arg.to_string())
        .collect();
    let Some(verb) = quiet_git::look(&argv) else {
        return Err(FsError::new("S216", format!("git {args:?} is no look")));
    };
    // It exits 1 when there are none. Settings git cannot read fail the look too.
    let listed = quiet(at, &quiet_git::listing(&argv, verb), limit).await?;
    let names = if listed.code == Some(1) {
        ""
    } else {
        listed.all()?
    };
    let argv = quiet_git::quieted(&argv, verb, names).map_err(|e| FsError::new("S216", e))?;
    quiet(at, &argv, limit).await
}

async fn quiet(at: At<'_>, argv: &[String], limit: Duration) -> Result<Output, FsError> {
    let mut cmd = command(at)?;
    cmd.args(&argv[1..]).envs(quiet_git::QUIET_ENV);
    run_for(cmd, limit, None, None).await
}

/// The same as [`git`] for somebody who waits for it: `setup` hears the percent
/// of the files git writes, and can stop it. `makes` is the folder it makes,
/// looked at in the moment a stopped git has ended: what is there later is
/// somebody else's.
pub async fn git_for(
    at: At<'_>,
    args: &[&str],
    limit: Duration,
    setup: Option<&Setup>,
    makes: Option<&Path>,
) -> Result<Output, FsError> {
    let mut cmd = command(at)?;
    cmd.args(args);
    if setup.is_some() {
        // Git keeps quiet for two seconds, and in a pipe says nothing at all.
        cmd.env("GIT_PROGRESS_DELAY", "0");
    }
    run_for(cmd, limit, setup, makes).await
}

async fn run_for(
    cmd: tokio::process::Command,
    limit: Duration,
    setup: Option<&Setup>,
    makes: Option<&Path>,
) -> Result<Output, FsError> {
    let (mut child, stdout, stderr) = started(cmd)?;
    #[cfg(windows)]
    let tree = crate::repository::windows::Tree::loose(&child);
    let pid = child.id();
    let ended = {
        let ended = tokio::time::timeout(limit, child.wait());
        tokio::pin!(ended);
        loop {
            let Some(setup) = setup else {
                break Some(ended.await);
            };
            tokio::select! {
                biased;
                ended = &mut ended => break Some(ended),
                () = setup.cancelled() => break None,
                () = tokio::time::sleep(LOOK_AGAIN) => {
                    setup.percent(written_percent(&stderr.newest(NEWEST)));
                }
            }
        }
    };
    let (code, why) = match ended {
        Some(Ok(Ok(status))) => (status.code(), "git was killed".to_string()),
        Some(Ok(Err(e))) => return Err(FsError::new("S216", format!("git failed: {e}"))),
        Some(Err(_)) => (None, format!("git took longer than {}s", limit.as_secs())),
        None => (None, "it was cancelled".to_string()),
    };
    // Killed by somebody else, or for want of memory, git took nothing back either.
    let (code, left) = match code {
        Some(_) => (code, Left::Nothing),
        None => {
            #[cfg(windows)]
            if let Some(tree) = tree {
                tree.end();
            }
            end(&mut child, pid, limit, makes).await
        }
    };
    if code.is_none() {
        return Ok(Output {
            left,
            ..Output::stopped(why)
        });
    }
    let (stdout, whole) = stdout.answer().await?;
    Ok(Output {
        whole,
        code,
        stdout,
        stderr: without_progress(&stderr.text().await),
        left,
    })
}

/// Starts what [`command`] made, and reads what it prints.
fn started(
    mut cmd: tokio::process::Command,
) -> Result<(tokio::process::Child, Pipe, Pipe), FsError> {
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => FsError::new("S223", "git is not installed"),
        _ => FsError::new("S216", format!("git failed to start: {e}")),
    };
    let mut child = cmd.spawn().map_err(failed)?;
    let stdout = Pipe::read(child.stdout.take(), ANSWER);
    let stderr = Pipe::read(child.stderr.take(), PART);
    Ok((child, stdout, stderr))
}

/// Runs what [`command`] made to its end, or until `limit`.
pub async fn run(cmd: tokio::process::Command, limit: Duration) -> Result<Output, FsError> {
    run_gently(cmd, limit, Duration::ZERO).await
}

/// The same, but at `limit` git is asked to end and has `grace` for it, in
/// which it takes its locks away. On Windows it is killed at once, with what it
/// started.
pub async fn run_gently(
    cmd: tokio::process::Command,
    limit: Duration,
    grace: Duration,
) -> Result<Output, FsError> {
    let (mut child, stdout, stderr) = started(cmd)?;
    #[cfg(windows)]
    let tree = crate::repository::windows::Tree::loose(&child);
    match tokio::time::timeout(limit, child.wait()).await {
        Err(_) => {
            // Not waited for before the last signal: its number stays its own
            // for that long.
            let pid = child.id();
            if !grace.is_zero() && signal_group(pid, ASK) {
                tokio::time::sleep(grace).await;
            }
            signal_group(pid, KILL);
            #[cfg(windows)]
            if let Some(tree) = tree {
                tree.end();
            }
            // Where there are no groups, at least git itself.
            let _ = child.start_kill();
            let _ = child.wait().await;
            Ok(Output::stopped(format!(
                "git took longer than {}s",
                limit.as_secs()
            )))
        }
        Ok(Err(e)) => Err(FsError::new("S216", format!("git failed: {e}"))),
        Ok(Ok(status)) => {
            let (stdout, whole) = stdout.answer().await?;
            Ok(Output {
                whole,
                code: status.code(),
                stdout,
                stderr: stderr.text().await,
                left: Left::Nothing,
            })
        }
    }
}

/// Between two looks at how far git is.
const LOOK_AGAIN: Duration = Duration::from_millis(100);

const WRITING: &str = "Updating files:";

/// Where git draws its percent; a hook behind it can print without an end.
const NEWEST: usize = 4096;

/// The newest `Updating files:  43% (1290/3000)`, which git draws over itself,
/// so these end in a bare `\r`. `None` once they are written: what lasts then
/// is a hook.
fn written_percent(stderr: &[u8]) -> Option<u8> {
    let newest = &stderr[stderr.len().saturating_sub(NEWEST)..];
    let text = String::from_utf8_lossy(newest);
    // One without its sign is cut off in the middle, and the one before counts.
    let (number, rest) = text
        .rmatch_indices(WRITING)
        .find_map(|(at, _)| text[at + WRITING.len()..].split_once('%'))?;
    let line = rest.split(['\r', '\n']).next().unwrap_or_default();
    let number: Option<u8> = number.trim().parse().ok();
    number.filter(|percent| *percent <= 100 && !line.contains("done"))
}

/// What git said, without how far it was: each line as it looked in the end.
fn without_progress(stderr: &str) -> String {
    if !stderr.contains(WRITING) {
        return stderr.to_string();
    }
    let lines = stderr.split_inclusive('\n').map(|line| {
        let (text, end) = line.strip_suffix('\n').map_or((line, ""), |l| (l, "\n"));
        let text = text.strip_suffix('\r').unwrap_or(text);
        (text.rsplit('\r').next().unwrap_or(text), end)
    });
    let said = lines.filter(|(text, _)| !text.starts_with(WRITING));
    said.flat_map(|(text, end)| [text, end]).collect()
}

/// The setting that makes git take its hooks from `repo`, the main checkout,
/// also for what it does in a worktree. `core.hooksPath` is often a folder in
/// the repository itself: git looks a relative one up in the checkout it works
/// in, so a new worktree's would come from the branch it starts from.
///
/// Set to nothing, it turns hooks off: git has no folder to name then, and
/// that setting is handed on as it is.
pub async fn hooks_of(repo: At<'_>) -> Result<String, FsError> {
    let set = git(repo, &["config", "core.hooksPath"], QUICK).await?;
    if set.ok() && set.stdout.trim_end_matches(['\r', '\n']).is_empty() {
        return Ok("core.hooksPath=".into());
    }
    let args = ["rev-parse", "--path-format=absolute", "--git-path", "hooks"];
    let out = git(repo, &args, QUICK).await?;
    // Only the end of the line goes: a folder's name can end in a space.
    let folder = out.stdout.trim_end_matches(['\r', '\n']);
    if !out.ok() || folder.is_empty() {
        return Err(out.failure());
    }
    Ok(format!("core.hooksPath={folder}"))
}

/// What git printed. A hook can leave a process behind that holds the pipe
/// open for hours, so nobody waits for its end: the rest is read and dropped,
/// which keeps that process from failing on a closed pipe.
pub(super) struct Pipe {
    /// `None` once the text was taken.
    read: Arc<Mutex<Option<Said>>>,
    task: tokio::task::JoinHandle<()>,
}

/// The first and the last part of what a command printed. A hook can print
/// without an end, and what counts stands at one of the two.
struct Said {
    /// How much of each part is kept.
    part: usize,
    first: Vec<u8>,
    last: Vec<u8>,
    /// Something between the two was dropped.
    cut: bool,
}

/// For stderr, where hooks print, also what they print on their stdout.
pub(super) const PART: usize = 1024 * 1024;
/// For git's own answer on stdout: far more than the longest list needs. A
/// longer one is an error.
const ANSWER: usize = 64 * 1024 * 1024;

impl Said {
    fn new(part: usize) -> Self {
        Self {
            part,
            first: Vec::new(),
            last: Vec::new(),
            cut: false,
        }
    }

    fn add(&mut self, mut chunk: &[u8]) {
        let room = self.part.saturating_sub(self.first.len()).min(chunk.len());
        self.first.extend_from_slice(&chunk[..room]);
        chunk = &chunk[room..];
        self.last.extend_from_slice(chunk);
        // Not at every chunk: moving it costs as much as reading it.
        if self.last.len() > self.part.saturating_mul(2) {
            self.last.drain(..self.last.len() - self.part);
            self.cut = true;
        }
    }

    fn newest(&self, most: usize) -> Vec<u8> {
        let all = self.first.len() + self.last.len();
        let both = self.first.iter().chain(&self.last);
        both.skip(all.saturating_sub(most)).copied().collect()
    }

    fn text(&self) -> String {
        let between: &[u8] = if self.cut { b"\n[...]\n" } else { b"" };
        let all = [&self.first[..], between, &self.last[..]].concat();
        String::from_utf8_lossy(&all).into_owned()
    }
}

/// Between git's end and the end of its own output.
const LAST_WORDS: Duration = Duration::from_secs(1);

impl Pipe {
    pub(super) fn read(pipe: Option<impl AsyncRead + Unpin + Send + 'static>, part: usize) -> Self {
        let read = Arc::new(Mutex::new(Some(Said::new(part))));
        let into = read.clone();
        let task = tokio::spawn(async move {
            let Some(mut pipe) = pipe else { return };
            let mut chunk = [0; 8192];
            while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
                if let Some(text) = &mut *into.lock().unwrap_or_else(PoisonError::into_inner) {
                    text.add(&chunk[..n]);
                }
            }
        });
        Self { read, task }
    }

    /// The last bytes that came so far, at most `most`.
    fn newest(&self, most: usize) -> Vec<u8> {
        let read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        read.as_ref()
            .map_or_else(Vec::new, |said| said.newest(most))
    }

    /// And whether nothing holds the pipe open any more.
    async fn said(mut self) -> (Said, bool) {
        let ended = tokio::time::timeout(LAST_WORDS, &mut self.task).await;
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let said = read.take().unwrap_or_else(|| Said::new(0));
        (said, matches!(ended, Ok(Ok(()))))
    }

    pub(super) async fn text(self) -> String {
        self.said().await.0.text()
    }

    /// The same, but all of it: a list that was cut would be read as a shorter
    /// one. And whether that was the end of it.
    async fn answer(self) -> Result<(String, bool), FsError> {
        let (said, whole) = self.said().await;
        if said.cut {
            return Err(FsError::new("S216", "git's answer is too long to read"));
        }
        Ok((said.text(), whole))
    }
}

/// Nobody reads on: what still comes is dropped, not kept.
impl Drop for Pipe {
    fn drop(&mut self) {
        *self.read.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// For what git started, once git is gone: a hook has nothing to take back here.
const LAST_CHANCE: Duration = Duration::from_secs(2);

/// Ends git and all that it started: asked first, and killed if that is not enough.
/// Asked, git takes its lock files back, and a worktree it is still filling, which
/// lasts as long as deleting the files does: it gets `limit` for that, as for the
/// command. Killed in the middle, it leaves a folder it no longer knows.
///
/// Answers with git's exit code when it had just ended by itself, which has the last
/// word: a folder it found taken is somebody else's. And with what is left of
/// `makes`, looked at when git itself had ended.
async fn end(
    child: &mut tokio::process::Child,
    pid: Option<u32>,
    limit: Duration,
    makes: Option<&Path>,
) -> (Option<i32>, Left) {
    // Before git is asked: what is there now can still be told from what somebody
    // puts there once git has cleaned up, even on the same branch.
    let before = makes.and_then(Seen::at);
    let there = || match makes {
        Some(folder) if folder.symlink_metadata().is_ok() => match &before {
            Some(seen) if seen.is_at(folder) => Left::TheSame,
            Some(_) => Left::Nothing,
            None => Left::Unclear,
        },
        _ => Left::Nothing,
    };
    let mut group = Group(pid);
    if signal_group(pid, ASK) {
        let ended = tokio::time::timeout(limit, child.wait()).await;
        // Before the wait for the others: the path is free for anybody now.
        let left = there();
        let others = async {
            while signal_group(pid, IS_THERE) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        if tokio::time::timeout(LAST_CHANCE, others).await.is_ok() {
            group.0 = None;
        }
        if let Ok(ended) = ended {
            return (ended.ok().and_then(|status| status.code()), left);
        }
    }
    drop(group);
    // Where there are no groups, at least git itself.
    let _ = child.start_kill();
    let _ = child.wait().await;
    (None, there())
}

/// A folder as it was once seen. Kept open, so that no other one gets its number.
#[cfg(unix)]
struct Seen(std::fs::File);

#[cfg(unix)]
impl Seen {
    /// Only a folder itself: no link is followed, and a pipe holds nobody up.
    fn at(folder: &Path) -> Option<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let mut open = std::fs::OpenOptions::new();
        open.read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
        open.open(folder).ok().map(Self)
    }

    fn is_at(&self, folder: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let (Ok(seen), Ok(now)) = (self.0.metadata(), folder.symlink_metadata()) else {
            return false;
        };
        (seen.dev(), seen.ino()) == (now.dev(), now.ino())
    }
}

/// Folders have no number here that `std` can read: being there is all that counts.
#[cfg(not(unix))]
struct Seen;

#[cfg(not(unix))]
impl Seen {
    fn at(folder: &Path) -> Option<Self> {
        folder.symlink_metadata().is_ok().then_some(Self)
    }

    fn is_at(&self, folder: &Path) -> bool {
        folder.symlink_metadata().is_ok()
    }
}

/// Killed when it goes, also when the worker does while it waits in `end`.
struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        signal_group(self.0, KILL);
    }
}

const IS_THERE: i32 = 0;
const KILL: i32 = 9;
const ASK: i32 = 15;

/// To everyone in the group that `git` started above. `false` when nobody is
/// left in it, and where there are no groups.
#[cfg(unix)]
fn signal_group(pid: Option<u32>, signal: i32) -> bool {
    let Some(pid) = pid.and_then(|pid| i32::try_from(pid).ok()) else {
        return false;
    };
    // SAFETY: a plain syscall; the group is git's own.
    unsafe { libc::killpg(pid, signal) == 0 }
}

#[cfg(not(unix))]
fn signal_group(_pid: Option<u32>, _signal: i32) -> bool {
    false
}

type PathLock = Arc<tokio::sync::Mutex<()>>;

static LOCKS: Mutex<Option<HashMap<PathBuf, PathLock>>> = Mutex::new(None);

/// [`hold`], or `None` when `setup` was cancelled while it waited.
pub async fn hold_for(
    path: &Path,
    setup: Option<&Setup>,
) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    let Some(setup) = setup else {
        return Some(hold(path).await);
    };
    tokio::select! {
        biased;
        () = setup.cancelled() => None,
        held = hold(path) => Some(held),
    }
}

/// Lets one caller at a time work on `path`; the others wait.
pub async fn hold(path: &Path) -> tokio::sync::OwnedMutexGuard<()> {
    lock_of(path).lock_owned().await
}

/// The same, but `None` when somebody else has it.
pub fn try_hold(path: &Path) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    lock_of(path).try_lock_owned().ok()
}

fn lock_of(path: &Path) -> PathLock {
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    let locks = locks.get_or_insert_with(HashMap::new);
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    locks.entry(path.to_path_buf()).or_default().clone()
}

/// Returns once somebody waits for `path` while another caller holds it.
#[cfg(test)]
pub async fn somebody_waits(path: &Path) {
    // The map has one, the holder one, and each caller that waits one.
    let has = || {
        let locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
        let lock = locks.as_ref().and_then(|locks| locks.get(path));
        lock.map_or(0, Arc::strong_count)
    };
    let waits = async {
        while has() < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(60), waits).await;
    waited.expect("nobody waits for the folder");
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a hook that prints without an end taking all the memory.
    #[test]
    fn only_the_first_and_the_last_part_are_kept() {
        let mut said = Said::new(PART);
        said.add(b"first\n");
        for _ in 0..1000 {
            said.add(&[b'x'; 8192]);
        }
        said.add(b"\nlast");
        assert!(said.first.len() + said.last.len() <= 3 * PART);
        let text = said.text();
        assert!(text.starts_with("first\n") && text.ends_with("\nlast"));
        assert!(text.contains("\n[...]\n"));
        assert!(said.cut);
        let mut whole = Said::new(ANSWER);
        for _ in 0..1000 {
            whole.add(&[b'x'; 8192]);
        }
        assert!(!whole.cut);
        assert_eq!(whole.text().len(), 1000 * 8192);
    }

    #[test]
    fn the_newest_percent_counts() {
        let said = b"Preparing worktree\nUpdating files:   1% (30/3000)\rUpdating files:  43% (1290/3000)\r";
        assert_eq!(written_percent(said), Some(43));
        // Cut in the middle of a write.
        let cut = b"Updating files:  43% (1290/3000)\rUpdating files:  4";
        assert_eq!(written_percent(cut), Some(43));
        assert_eq!(written_percent(b"Updating files:  4"), None);
        // Written, and a hook goes on.
        let hook = b"Updating files:  99% (9/9)\rUpdating files: 100% (9/9), done.\nnpm install";
        assert_eq!(written_percent(hook), None);
        let loud = [&hook[..], &vec![b'x'; 2 * NEWEST]].concat();
        assert_eq!(written_percent(&loud), None);
        assert_eq!(written_percent(b"Updating files:"), None);
        assert_eq!(written_percent(b"Preparing worktree\n"), None);
    }

    #[test]
    fn endless_output_keeps_its_first_and_last_words() {
        let mut said = Said::new(PART);
        said.add(b"first ");
        said.add(b"words");
        assert_eq!(said.text(), "first words");
        assert_eq!(said.newest(5), b"words");
        for _ in 0..10 * PART / 8192 {
            said.add(&[b'x'; 8192]);
            assert!(said.first.len() + said.last.len() <= 3 * PART + 8192);
        }
        said.add(b"Updating files:  43% (1290/3000)\r");
        assert_eq!(written_percent(&said.newest(NEWEST)), Some(43));
        let text = said.text();
        assert!(text.starts_with("first words") && text.ends_with("(1290/3000)\r"));
        assert!(text.contains("[...]"));
    }

    #[test]
    fn what_git_said_stays_whole_without_its_percents() {
        let said = "Preparing worktree\nUpdating files:   1% (1/90)\rUpdating files: 100% (90/90)\rUpdating files: 100% (90/90), done.\nfatal: a branch named 'a' already exists\n";
        assert_eq!(
            without_progress(said),
            "Preparing worktree\nfatal: a branch named 'a' already exists\n"
        );
        let stopped = "Updating files:   1% (1/90)\rfatal: no space left\n";
        assert_eq!(without_progress(stopped), "fatal: no space left\n");
        assert_eq!(without_progress("a\r\nb"), "a\r\nb");
    }

    // Prevents: a link's target or a pipe taken for the folder, or waited for.
    #[cfg(unix)]
    #[test]
    fn only_a_folder_itself_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let [folder, other, link, pipe] =
            ["folder", "other", "link", "pipe"].map(|n| dir.path().join(n));
        std::fs::create_dir(&folder).unwrap();
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert!(Seen::at(&link).is_none() && Seen::at(&pipe).is_none());
        let seen = Seen::at(&folder).unwrap();
        assert!(seen.is_at(&folder) && !seen.is_at(&link));
        // Another one in its place, also when the first is gone for good.
        std::fs::remove_dir(&folder).unwrap();
        std::fs::create_dir(&folder).unwrap();
        assert!(!seen.is_at(&folder));
        std::fs::rename(&folder, &other).unwrap();
        assert!(!seen.is_at(&folder) && !seen.is_at(&other));
    }

    // Prevents: the beginning of a list taken for the whole list.
    #[tokio::test]
    async fn an_answer_that_was_cut_is_an_error() {
        let long = [b'x'; 100];
        for (part, fits) in [(10, false), (100, true)] {
            let answer = Pipe::read(Some(std::io::Cursor::new(long)), part).answer();
            assert_eq!(answer.await.is_ok(), fits);
        }
    }
}
