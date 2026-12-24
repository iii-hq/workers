//! Running git for the worktree functions: no inherited `GIT_*` pointers, no
//! prompt, killed when it takes too long. And one lock per path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::fs::error::FsError;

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

pub async fn git(cwd: &Path, args: &[&str], limit: Duration) -> Result<Output, FsError> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_TERMINAL_PROMPT", "0")
        // The messages this module reads; hooks keep the person's locale.
        .env("LANGUAGE", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // A group of its own: `git worktree add` writes the files in a child,
    // which would go on writing after git alone was killed.
    #[cfg(unix)]
    cmd.process_group(0);
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => FsError::new("S223", "git is not installed"),
        _ => FsError::new("S216", format!("git failed to start: {e}")),
    };
    let mut child = cmd.spawn().map_err(failed)?;
    let pid = child.id();
    let stdout = Pipe::read(child.stdout.take());
    let stderr = Pipe::read(child.stderr.take());
    match tokio::time::timeout(limit, child.wait()).await {
        Err(_) => {
            kill_group(pid);
            let _ = child.wait().await;
            Ok(Output {
                code: None,
                stdout: String::new(),
                stderr: format!("git took longer than {}s", limit.as_secs()),
            })
        }
        Ok(Err(e)) => Err(FsError::new("S216", format!("git failed: {e}"))),
        Ok(Ok(status)) => Ok(Output {
            code: status.code(),
            stdout: stdout.text().await,
            stderr: stderr.text().await,
        }),
    }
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

    async fn text(self) -> String {
        let _ = tokio::time::timeout(LAST_WORDS, self.task).await;
        let bytes = self
            .read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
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
