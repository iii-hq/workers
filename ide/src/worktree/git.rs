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

use super::setup::Setup;

pub struct Output {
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

/// The folder git runs in, under the worker's exec settings.
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub dir: &'a Path,
    pub cfg: &'a ShellConfig,
}

/// Started the way `shell::exec` starts a command, so that a hook or a
/// credential helper sees no more of the worker's environment than there.
pub async fn git(at: At<'_>, args: &[&str], limit: Duration) -> Result<Output, FsError> {
    git_for(at, args, limit, None).await
}

/// The same for somebody who waits for it: `setup` hears the percent of the
/// files git writes, and can stop it.
pub async fn git_for(
    at: At<'_>,
    args: &[&str],
    limit: Duration,
    setup: Option<&Setup>,
) -> Result<Output, FsError> {
    let argv: Vec<String> = std::iter::once("git")
        .chain(args.iter().copied())
        .map(str::to_string)
        .collect();
    let mut cmd = build_command(&argv, at.cfg, &ExecOverrides::default())
        .map_err(|e| FsError::new("S216", e))?;
    cmd.current_dir(at.dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_TERMINAL_PROMPT", "0")
        // The messages this module reads; hooks keep the person's locale.
        .env("LANGUAGE", "C");
    if setup.is_some() {
        // Git keeps quiet for two seconds, and in a pipe says nothing at all.
        cmd.env("GIT_PROGRESS_DELAY", "0");
    }
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => FsError::new("S223", "git is not installed"),
        _ => FsError::new("S216", format!("git failed to start: {e}")),
    };
    let mut child = cmd.spawn().map_err(failed)?;
    let pid = child.id();
    let stdout = Pipe::read(child.stdout.take());
    let stderr = Pipe::read(child.stderr.take());
    let stopped = |why: String| Output {
        code: None,
        stdout: String::new(),
        stderr: why,
    };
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
                    setup.percent(stderr.with(written_percent));
                }
            }
        }
    };
    let Some(ended) = ended else {
        kill_group(pid);
        let _ = child.start_kill();
        let _ = child.wait().await;
        return Ok(stopped("it was cancelled".into()));
    };
    match ended {
        Err(_) => {
            kill_group(pid);
            // Where there are no groups, at least git itself.
            let _ = child.start_kill();
            let _ = child.wait().await;
            Ok(stopped(format!(
                "git took longer than {}s",
                limit.as_secs()
            )))
        }
        Ok(Err(e)) => Err(FsError::new("S216", format!("git failed: {e}"))),
        Ok(Ok(status)) => Ok(Output {
            code: status.code(),
            stdout: stdout.text().await,
            stderr: without_progress(&stderr.text().await),
        }),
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
pub async fn hooks_of(repo: At<'_>) -> Result<String, FsError> {
    let args = ["rev-parse", "--path-format=absolute", "--git-path", "hooks"];
    let out = git(repo, &args, QUICK).await?;
    let folder = out.line().ok_or_else(|| out.failure())?;
    Ok(format!("core.hooksPath={folder}"))
}

/// What git printed. A hook can leave a process behind that holds the pipe
/// open for hours, so nobody waits for its end: the rest is read and dropped,
/// which keeps that process from failing on a closed pipe.
struct Pipe {
    /// `None` once the text was taken.
    read: Arc<Mutex<Option<Vec<u8>>>>,
    task: tokio::task::JoinHandle<()>,
}

/// Between git's end and the end of its own output.
const LAST_WORDS: Duration = Duration::from_secs(1);

impl Pipe {
    fn read(pipe: Option<impl AsyncRead + Unpin + Send + 'static>) -> Self {
        let read = Arc::new(Mutex::new(Some(Vec::new())));
        let into = read.clone();
        let task = tokio::spawn(async move {
            let Some(mut pipe) = pipe else { return };
            let mut chunk = [0; 8192];
            while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
                if let Some(text) = &mut *into.lock().unwrap_or_else(PoisonError::into_inner) {
                    text.extend_from_slice(&chunk[..n]);
                }
            }
        });
        Self { read, task }
    }

    /// Looks at what came so far.
    fn with<T>(&self, look: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
        let read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        read.as_deref().and_then(look)
    }

    async fn text(mut self) -> String {
        let _ = tokio::time::timeout(LAST_WORDS, &mut self.task).await;
        let bytes = self
            .read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Nobody reads on: what still comes is dropped, not kept.
impl Drop for Pipe {
    fn drop(&mut self) {
        *self.read.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

fn kill_group(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid.and_then(|pid| i32::try_from(pid).ok()) {
        // SAFETY: a plain syscall on the group `git` started above.
        unsafe { libc::killpg(pid, libc::SIGKILL) };
    }
    #[cfg(not(unix))]
    let _ = pid;
}

type PathLock = Arc<tokio::sync::Mutex<()>>;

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
    static LOCKS: Mutex<Option<HashMap<PathBuf, PathLock>>> = Mutex::new(None);
    let lock = {
        let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
        let locks = locks.get_or_insert_with(HashMap::new);
        locks.retain(|_, lock| Arc::strong_count(lock) > 1);
        locks.entry(path.to_path_buf()).or_default().clone()
    };
    lock.lock_owned().await
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
