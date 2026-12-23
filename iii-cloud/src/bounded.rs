//! `git` and `gh` with a time limit, a cap on what they print, and nobody to ask: no terminal, no
//! password prompt, no window. For what runs on a repository's own content, where a filter, a hook
//! or a textconv of the repository must not run (worker.md §5).

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::error::{CloudError, Res, cut};

/// What a tool may take and print.
#[derive(Clone, Copy)]
pub struct Bounds {
    pub limit: Duration,
    /// Bytes of stdout kept; a tool that prints more is stopped (`Done.cut`).
    pub max_out: usize,
}

/// A local read of a repository.
pub const READ: Bounds = Bounds {
    limit: Duration::from_secs(10),
    max_out: 8 << 20,
};
/// A round trip to the remote.
pub const NETWORK: Bounds = Bounds {
    limit: Duration::from_secs(30),
    max_out: 8 << 20,
};

pub struct Done {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
    /// It printed more than `max_out`, and was stopped there.
    pub cut: bool,
}

impl Done {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// The tool's own line that says why it failed.
    pub fn why(&self) -> &str {
        let lines = || self.stderr.lines().map(str::trim).filter(|l| !l.is_empty());
        lines()
            .find(|l| l.starts_with("fatal:"))
            .or_else(|| lines().next())
            .unwrap_or("")
    }
}

/// Stops the tool and what it started when the call is given up.
struct Group(Option<i32>);

impl Group {
    /// Ask the tool and what it started to stop, or (`now`) kill them.
    fn stop(&self, now: bool) {
        #[cfg(unix)]
        if let Some(pid) = self.0 {
            let signal = if now { libc::SIGKILL } else { libc::SIGTERM };
            // SAFETY: a plain syscall on the process group this module made.
            unsafe { libc::kill(-pid, signal) };
        }
        #[cfg(not(unix))]
        let _ = now;
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.stop(true);
    }
}

/// Up to `max` bytes of `pipe`; true when there was more.
async fn read_up_to(pipe: Option<impl AsyncRead + Unpin>, max: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let Some(pipe) = pipe else {
        return (out, false);
    };
    let _ = pipe.take(max as u64 + 1).read_to_end(&mut out).await;
    let more = out.len() > max;
    out.truncate(max);
    (out, more)
}

/// Run `bin args`. `TOOL_MISSING` when it can't start, `TOOL_TIMEOUT` past the limit: it is asked
/// to stop first (git takes back what it was making), then killed with what it started.
pub async fn run(
    bin: &str,
    args: &[&str],
    cwd: Option<&Path>,
    env: &[(&str, &str)],
    stdin: Option<&[u8]>,
    bounds: Bounds,
) -> Res<Done> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "false")
        .env("SSH_ASKPASS", "false")
        .env("GCM_INTERACTIVE", "never")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .envs(env.iter().copied())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd.spawn().map_err(|e| {
        CloudError::new(
            "TOOL_MISSING",
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("`{bin}` is not installed or not on PATH.")
            } else {
                format!("could not start `{bin}`: {e}")
            },
        )
    })?;
    let mut group = Group(child.id().and_then(|id| i32::try_from(id).ok()));
    let (mut input, output, errors) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let work = async {
        let feed = async {
            if let (Some(data), Some(pipe)) = (stdin, input.as_mut()) {
                let _ = pipe.write_all(data).await;
            }
            input.take();
        };
        let printed = async {
            let (out, more) = read_up_to(output, bounds.max_out).await;
            if more {
                group.stop(true);
            }
            (out, more)
        };
        let (_, (stdout, cut), (stderr, _)) =
            tokio::join!(feed, printed, read_up_to(errors, 64 << 10));
        (stdout, cut, stderr)
    };
    let ended =
        tokio::time::timeout(bounds.limit, async { (work.await, child.wait().await) }).await;
    match ended {
        Ok(((stdout, cut, stderr), status)) => {
            group.0 = None;
            Ok(Done {
                code: status.ok().and_then(|s| s.code()),
                stdout,
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
                cut,
            })
        }
        Err(_) => {
            group.stop(false);
            let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
            Err(CloudError::new(
                "TOOL_TIMEOUT",
                format!(
                    "`{bin}` took more than {} s and was stopped.",
                    bounds.limit.as_secs().max(1)
                ),
            ))
        }
    }
}

/// What every `git` here is told first: no watcher, no hook, no helper of the repository.
const QUIET: [&str; 13] = [
    "--no-pager",
    "-c",
    "core.fsmonitor=",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "gc.auto=0",
    "-c",
    "maintenance.auto=false",
    "-c",
    "log.showSignature=false",
];

/// `git` on a repository's objects. It never goes to the network by itself (a partial clone).
pub async fn git(repo: &Path, args: &[&str], stdin: Option<&[u8]>, bounds: Bounds) -> Res<Done> {
    let all: Vec<&str> = QUIET.iter().chain(args).copied().collect();
    let env = [("GIT_NO_LAZY_FETCH", "1"), ("GIT_OPTIONAL_LOCKS", "0")];
    run("git", &all, Some(repo), &env, stdin, bounds).await
}

/// `git` that talks to the remote (fetch, push, clone, ls-remote), with the person's own way in.
pub async fn git_remote(repo: Option<&Path>, args: &[&str], bounds: Bounds) -> Res<Done> {
    // ssh asks on the terminal by itself: told not to, on top of the person's own command for it.
    let own = match std::env::var("GIT_SSH_COMMAND") {
        Ok(own) if !own.trim().is_empty() => own,
        _ => {
            let asked = run(
                "git",
                &["config", "--get", "core.sshCommand"],
                repo,
                &[],
                None,
                READ,
            );
            asked
                .await
                .ok()
                .map(|d| d.text().trim().to_string())
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| "ssh".into())
        }
    };
    let ssh = format!("{own} -oBatchMode=yes");
    let all: Vec<&str> = QUIET.iter().chain(args).copied().collect();
    run(
        "git",
        &all,
        repo,
        &[("GIT_SSH_COMMAND", &ssh)],
        None,
        bounds,
    )
    .await
}

/// `git` that must succeed: its stdout as text, else `GIT_FAILED` with its own line.
pub async fn git_text(repo: &Path, args: &[&str], bounds: Bounds) -> Res<String> {
    let done = git(repo, args, None, bounds).await?;
    if done.ok() {
        Ok(done.text())
    } else {
        Err(CloudError::new(
            "GIT_FAILED",
            format!(
                "git {}: {}",
                args.iter().find(|a| !a.starts_with('-')).unwrap_or(&""),
                cut(done.why(), 300)
            ),
        ))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const SHORT: Bounds = Bounds {
        limit: Duration::from_millis(400),
        max_out: 10,
    };

    #[tokio::test]
    async fn a_tool_that_hangs_is_stopped_with_what_it_started() {
        let started = std::time::Instant::now();
        let dir = tempfile::tempdir().unwrap();
        let pid = dir.path().join("pid");
        let script = format!("sleep 30 & echo $! > {}; wait", pid.display());
        let e = run("sh", &["-c", &script], None, &[], None, SHORT)
            .await
            .err()
            .unwrap();
        assert_eq!(e.code, "TOOL_TIMEOUT");
        assert!(started.elapsed() < Duration::from_secs(5));
        let child: i32 = std::fs::read_to_string(pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // The grandchild too: gone, or a zombie nobody has reaped yet.
        for _ in 0..100 {
            let state = std::fs::read_to_string(format!("/proc/{child}/stat")).unwrap_or_default();
            if state.is_empty() || state.contains(") Z ") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the grandchild still runs");
    }

    #[tokio::test]
    async fn a_tool_that_prints_too_much_is_cut_where_the_cap_is() {
        let done = run("sh", &["-c", "yes"], None, &[], None, SHORT)
            .await
            .unwrap();
        assert_eq!((done.stdout.len(), done.cut), (10, true));
    }

    #[tokio::test]
    async fn what_it_is_fed_and_how_it_ends_come_back() {
        let done = run("cat", &[], None, &[], Some(b"hello"), SHORT)
            .await
            .unwrap();
        assert_eq!(
            (done.text().as_str(), done.cut, done.ok()),
            ("hello", false, true)
        );
        let done = run("sh", &["-c", "echo no >&2; exit 3"], None, &[], None, SHORT)
            .await
            .unwrap();
        assert_eq!((done.code, done.why()), (Some(3), "no"));
        let e = run("no-such-tool-here", &[], None, &[], None, SHORT)
            .await
            .err()
            .unwrap();
        assert_eq!(e.code, "TOOL_MISSING");
    }

    /// A hook and a watcher set in the repository run for a plain `git`, and not for this one.
    #[tokio::test]
    async fn nothing_set_in_the_repository_runs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        let trap = dir.path().join("trap.sh");
        std::fs::write(&trap, format!("#!/bin/sh\necho x >> {}\n", ran.display())).unwrap();
        std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let plain = |args: &[&str]| {
            let id = ["-c", "user.name=t", "-c", "user.email=t@example.test"];
            let out = std::process::Command::new("git")
                .args(id)
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} {out:?}");
        };
        plain(&["init", "-q"]);
        plain(&["commit", "-q", "--allow-empty", "-m", "a"]);
        plain(&["config", "core.fsmonitor", &trap.to_string_lossy()]);
        std::fs::create_dir_all(repo.join(".git/hooks")).unwrap();
        std::fs::copy(&trap, repo.join(".git/hooks/reference-transaction")).unwrap();
        for args in [
            &["status"][..],
            &["update-ref", "refs/heads/one", "HEAD"],
            &["fetch", "-q", ".", "HEAD:refs/heads/two"],
        ] {
            assert!(git(&repo, args, None, READ).await.unwrap().ok(), "{args:?}");
            assert!(!ran.exists(), "{args:?}");
        }
        plain(&["status"]);
        let watched = std::fs::read_to_string(&ran).unwrap().len();
        plain(&["update-ref", "refs/heads/three", "HEAD"]);
        assert!(std::fs::read_to_string(&ran).unwrap().len() > watched);
    }
}
