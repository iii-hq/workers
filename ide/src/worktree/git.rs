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

pub struct Output {
    /// `false` when something git started still holds stdout open: there may
    /// be more of it than this.
    whole: bool,
    /// `None` when the command was stopped: by a signal or by `limit`.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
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
    let mut cmd = command(at)?;
    cmd.args(args);
    run(cmd, limit).await
}

/// Runs what [`command`] made to its end, or until `limit`.
pub async fn run(cmd: tokio::process::Command, limit: Duration) -> Result<Output, FsError> {
    run_gently(cmd, limit, Duration::ZERO).await
}

/// The same, but at `limit` git is asked to end and has `grace` for it, in
/// which it takes its locks away. On Windows it is killed at once, with what it
/// started.
pub async fn run_gently(
    mut cmd: tokio::process::Command,
    limit: Duration,
    grace: Duration,
) -> Result<Output, FsError> {
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => FsError::new("S223", "git is not installed"),
        _ => FsError::new("S216", format!("git failed to start: {e}")),
    };
    let mut child = cmd.spawn().map_err(failed)?;
    #[cfg(windows)]
    let tree = crate::repository::windows::Tree::loose(&child);
    let stdout = Pipe::read(child.stdout.take(), ANSWER);
    let stderr = Pipe::read(child.stderr.take(), PART);
    match tokio::time::timeout(limit, child.wait()).await {
        Err(_) => {
            #[cfg(unix)]
            {
                // Not waited for before the last signal: its number stays its
                // own for that long.
                let pid = child.id();
                if !grace.is_zero() {
                    signal_group(pid, libc::SIGTERM);
                    tokio::time::sleep(grace).await;
                }
                signal_group(pid, libc::SIGKILL);
            }
            #[cfg(not(unix))]
            let _ = grace;
            #[cfg(windows)]
            if let Some(tree) = tree {
                tree.end();
            }
            // Where there are no groups, at least git itself.
            let _ = child.start_kill();
            let _ = child.wait().await;
            Ok(Output {
                whole: false,
                code: None,
                stdout: String::new(),
                stderr: format!("git took longer than {}s", limit.as_secs()),
            })
        }
        Ok(Err(e)) => Err(FsError::new("S216", format!("git failed: {e}"))),
        Ok(Ok(status)) => {
            let (stdout, whole) = stdout.answer().await?;
            Ok(Output {
                whole,
                code: status.code(),
                stdout,
                stderr: stderr.text().await,
            })
        }
    }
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
struct Pipe {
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
const PART: usize = 1024 * 1024;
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

    fn text(&self) -> String {
        let between: &[u8] = if self.cut { b"\n[...]\n" } else { b"" };
        let all = [&self.first[..], between, &self.last[..]].concat();
        String::from_utf8_lossy(&all).into_owned()
    }
}

/// Between git's end and the end of its own output.
const LAST_WORDS: Duration = Duration::from_secs(1);

impl Pipe {
    fn read(pipe: Option<impl AsyncRead + Unpin + Send + 'static>, part: usize) -> Self {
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

    /// And whether nothing holds the pipe open any more.
    async fn said(mut self) -> (Said, bool) {
        let ended = tokio::time::timeout(LAST_WORDS, &mut self.task).await;
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let said = read.take().unwrap_or_else(|| Said::new(0));
        (said, matches!(ended, Ok(Ok(()))))
    }

    async fn text(self) -> String {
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

#[cfg(unix)]
fn signal_group(pid: Option<u32>, signal: libc::c_int) {
    if let Some(pid) = pid.and_then(|pid| i32::try_from(pid).ok()) {
        // SAFETY: a plain syscall on the group `git` started above.
        unsafe { libc::killpg(pid, signal) };
    }
}

type PathLock = Arc<tokio::sync::Mutex<()>>;

static LOCKS: Mutex<Option<HashMap<PathBuf, PathLock>>> = Mutex::new(None);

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
