//! `git` and `gh` with a time limit, a cap on what they print, and nobody to ask: no terminal, no
//! password prompt, no window. For what runs on a repository's own content, where a filter, a hook
//! or a textconv of the repository must not run (worker.md §5). A file of its folder is read the same way, and only a
//! `.env` may be a pipe (`pipe.rs`).

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::error::{CloudError, Res, cut};
use crate::pipe::{self, Look};

/// A plain file of at most `max` bytes, else nothing. The repository may be anybody's: a link is not
/// followed, and a pipe or a device is neither waited for nor read.
pub fn file(path: &Path, max: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    if pipe::is_one(path) {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > max {
        return None;
    }
    let mut out = Vec::new();
    file.take(max + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= max).then_some(out)
}

/// Bytes of a lock file or another that a tool wrote, which may be long.
pub const LONG: u64 = 64 << 20;
/// Bytes of a file that somebody wrote.
pub const WRITTEN: u64 = 4 << 20;

/// What `std::fs::read` gives of a plain file of at most `max` bytes, through a link too. A pipe or a device, which a
/// link of a repository may lead to, is neither waited for nor read.
pub fn plain(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, Read};
    let not_plain = || Error::other("it is not a plain file");
    // To open a pipe takes its text from whoever it is for, and may ask the person.
    if pipe::is_one(path) {
        return Err(not_plain());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    #[cfg(not(unix))]
    if !std::fs::metadata(path)?.is_file() {
        return Err(not_plain());
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_plain());
    }
    let mut out = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut out)?;
    match out.len() as u64 > max {
        true => Err(Error::other("it is too large")),
        false => Ok(out),
    }
}

/// [`plain`], as `std::fs::read_to_string` gives it.
pub fn text(path: &Path, max: u64) -> std::io::Result<String> {
    let bytes = plain(path, max)?;
    String::from_utf8(bytes).map_err(|_| std::io::Error::other("it is not text"))
}

/// The text of a `.env`, for its values: [`text`], and that of a pipe.
pub fn env(path: &Path, max: u64, look: Look) -> std::io::Result<String> {
    use std::io::Error;
    let Some(told) = pipe::read(path, look).filter(|_| pipe::is_one(path)) else {
        return text(path, max);
    };
    match told.now {
        None => Err(Error::other(NOT_GIVEN)),
        Some((text, more)) if more || text.len() as u64 > max => {
            Err(Error::other("it is a pipe, and it was not given whole"))
        }
        Some((text, _)) => {
            String::from_utf8(text.to_vec()).map_err(|_| Error::other("it is not text"))
        }
    }
}

const NOT_GIVEN: &str = "it is a pipe, and the program that fills it (1Password, for one) gave nothing in 2 seconds. Allow it there and try again";

/// The texts of a `.env` that are hidden: what it holds, and what it held before when it is a pipe. `plain`: how one
/// that isn't a pipe is read.
pub fn held(
    path: &Path,
    max: u64,
    look: Look,
    plain: impl FnOnce(&Path, u64) -> Own,
) -> (Own, Vec<std::sync::Arc<Vec<u8>>>) {
    let Some(told) = pipe::read(path, look) else {
        return (plain(path, max), vec![]);
    };
    let now = match told.now {
        _ if !pipe::is_one(path) => plain(path, max),
        None => Own::Unread,
        Some((text, more)) => {
            let max = usize::try_from(max).unwrap_or(usize::MAX).min(text.len());
            Own::Bytes(text[..max].to_vec(), more || max < text.len())
        }
    };
    (now, told.before)
}

/// A file of the person's own that is looked in for what must be hidden.
pub enum Own {
    /// Nothing is there, or a folder.
    Absent,
    /// Its first bytes, and whether there are more.
    Bytes(Vec<u8>, bool),
    /// It is there and can't be read: a pipe, a device, another user's.
    Unread,
}

/// The first `max` bytes of a plain file. A link is followed, to one of the same user: what is read
/// is only hidden, never told. It is opened without waiting, and looked at once it is open.
pub fn own(path: &Path, max: u64) -> Own {
    use std::io::Read;
    let Ok(named) = std::fs::symlink_metadata(path) else {
        return Own::Absent;
    };
    if pipe::is_one(path) {
        return Own::Unread;
    }
    let read = || {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        #[cfg(not(unix))]
        match std::fs::metadata(path).ok()? {
            meta if meta.is_dir() => return Some(Own::Absent),
            meta if !meta.is_file() => return None,
            _ => {}
        }
        let file = options.open(path).ok()?;
        let meta = file.metadata().ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // The link's own user is who put it there.
            if named.is_symlink() && meta.uid() != named.uid() {
                return None;
            }
        }
        // Python keeps an environment of its own in a folder of that name.
        if meta.is_dir() {
            return Some(Own::Absent);
        }
        if !meta.is_file() {
            return None;
        }
        let mut out = Vec::new();
        file.take(max + 1).read_to_end(&mut out).ok()?;
        let more = out.len() as u64 > max;
        out.truncate(usize::try_from(max).unwrap_or(usize::MAX));
        Some(Own::Bytes(out, more))
    };
    read().unwrap_or(Own::Unread)
}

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

/// The seconds that this thread has worked. A clock counts the turns of the others too, on a machine that is busy.
#[cfg(all(test, unix))]
pub(crate) fn worked() -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let told = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    assert_eq!(told, 0);
    time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
}

/// Held by a test that measures what something takes, or compares two: they run one at a time.
#[cfg(test)]
pub(crate) fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // One that failed is no reason for the next.
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// For what ends by itself: a busy machine takes its time to start a program.
    const FEW: Bounds = Bounds {
        limit: Duration::from_secs(30),
        max_out: 10,
    };

    #[tokio::test]
    async fn a_tool_that_hangs_is_stopped_with_what_it_started() {
        let started = std::time::Instant::now();
        let dir = tempfile::tempdir().unwrap();
        let pid = dir.path().join("pid");
        let script = format!("sleep 30 & echo $! > {}; wait", pid.display());
        let short = Bounds {
            limit: Duration::from_secs(2),
            ..FEW
        };
        let e = run("sh", &["-c", &script], None, &[], None, short)
            .await
            .err()
            .unwrap();
        assert_eq!(e.code, "TOOL_TIMEOUT");
        assert!(started.elapsed() < Duration::from_secs(20));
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
        let done = run("sh", &["-c", "yes"], None, &[], None, FEW)
            .await
            .unwrap();
        assert_eq!((done.stdout.len(), done.cut), (10, true));
    }

    #[tokio::test]
    async fn what_it_is_fed_and_how_it_ends_come_back() {
        let done = run("cat", &[], None, &[], Some(b"hello"), FEW)
            .await
            .unwrap();
        assert_eq!(
            (done.text().as_str(), done.cut, done.ok()),
            ("hello", false, true)
        );
        let done = run("sh", &["-c", "echo no >&2; exit 3"], None, &[], None, FEW)
            .await
            .unwrap();
        assert_eq!((done.code, done.why()), (Some(3), "no"));
        let e = run("no-such-tool-here", &[], None, &[], None, FEW)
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

    /// A repository with these settings, and a program that leaves `ran` there when it is run.
    async fn trapped(settings: &[(&str, &str)]) -> (tempfile::TempDir, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (trap, ran) = (root.join("trap"), root.join("ran"));
        std::fs::write(&trap, format!("#!/bin/sh\ntouch {}\n", ran.display())).unwrap();
        std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
        let made = git(root, &["init", "-q"], None, READ).await.unwrap();
        assert!(made.ok());
        for (key, value) in settings {
            let value = value.replace("TRAP", &trap.display().to_string());
            let args = ["config", key, value.as_str()];
            let set = git(root, &args, None, READ).await.unwrap();
            assert!(set.ok(), "{key}");
        }
        (dir, ran)
    }

    /// What git does with the same words when nobody tells it otherwise: the trap works.
    fn plainly(root: &Path, args: &[&str]) {
        let mut git = std::process::Command::new("git");
        let _ = git.args(args).current_dir(root).output().unwrap();
    }

    #[tokio::test]
    async fn an_object_a_partial_clone_lacks_is_not_asked_from_its_remote() {
        let (dir, ran) = trapped(&[
            ("core.repositoryformatversion", "1"),
            ("extensions.partialClone", "origin"),
            ("remote.origin.url", "."),
            ("remote.origin.promisor", "true"),
            ("remote.origin.uploadpack", "TRAP"),
        ])
        .await;
        let args = ["cat-file", "-p", "5757575757575757575757575757575757575757"];
        let done = git(dir.path(), &args, None, READ).await.unwrap();
        assert!(!done.ok() && !ran.exists());
        plainly(dir.path(), &args);
        assert!(ran.exists(), "nothing to stop");
    }

    #[tokio::test]
    async fn an_address_that_is_a_program_is_not_run() {
        let (dir, ran) = trapped(&[
            ("protocol.ext.allow", "always"),
            ("remote.origin.url", "ext::TRAP"),
        ])
        .await;
        let args = ["ls-remote", "origin"];
        let done = git_remote(Some(dir.path()), &args, READ).await.unwrap();
        assert!(!done.ok() && !ran.exists());
        plainly(dir.path(), &args);
        assert!(ran.exists(), "nothing to stop");
    }

    #[test]
    fn a_link_to_an_own_plain_file_is_read_and_nothing_waits() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let link = |to: &str, name: &str| std::os::unix::fs::symlink(to, at(name)).unwrap();
        std::fs::write(at("a"), "natal").unwrap();
        link("a", "link");
        link("link", "links");
        link("nothing", "broken");
        link("/dev/zero", "zero");
        link("self", "self");
        let pipe = std::ffi::CString::new(at("pipe").to_str().unwrap()).unwrap();
        // SAFETY: a path that ends in zero, and a mode.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        link("pipe", "to-pipe");
        for (name, max, want) in [
            ("a", 5, Ok("natal")),
            ("link", 5, Ok("natal")),
            ("a", 4, Err("too large")),
            ("zero", 5, Err("not a plain file")),
            ("pipe", 5, Err("not a plain file")),
            ("to-pipe", 5, Err("not a plain file")),
            (".", 5, Err("not a plain file")),
        ] {
            let got = plain(&at(name), max).map_err(|e| e.to_string());
            match (&got, want) {
                (Ok(got), Ok(want)) => assert_eq!(got, want.as_bytes(), "{name}"),
                (Err(got), Err(want)) => assert!(got.contains(want), "{name}: {got}"),
                _ => panic!("{name}: {got:?}"),
            }
        }
        for name in ["broken", "none"] {
            let e = plain(&at(name), 5).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{name}");
        }
        std::fs::write(at("bytes"), [0xff, 0xfe]).unwrap();
        assert!(text(&at("bytes"), 5).is_err() && plain(&at("bytes"), 5).is_ok());
        for (name, max, want) in [
            ("a", 5, Some(("natal", false))),
            ("link", 5, Some(("natal", false))),
            ("links", 3, Some(("nat", true))),
            ("broken", 5, None),
            ("zero", 5, None),
            ("self", 5, None),
            ("pipe", 5, None),
            ("to-pipe", 5, None),
        ] {
            let got = match own(&at(name), max) {
                Own::Bytes(b, more) => Some((String::from_utf8(b).unwrap(), more)),
                Own::Unread => None,
                Own::Absent => panic!("{name} is there"),
            };
            assert_eq!(
                got.as_ref().map(|(b, more)| (b.as_str(), *more)),
                want,
                "{name}"
            );
        }
        // A folder is no file that can't be read.
        link(".", "folder");
        for name in ["nothing", ".", "folder"] {
            assert!(matches!(own(&at(name), 5), Own::Absent), "{name}");
        }
        // Another user's, by a link: root's.
        link("/etc/hostname", "theirs");
        // SAFETY: asks who runs this.
        if unsafe { libc::geteuid() } != 0 {
            assert!(matches!(own(&at("theirs"), 100), Own::Unread));
        }
    }

    #[tokio::test]
    async fn only_a_plain_file_is_read_and_no_more_than_was_asked() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::write(at("a"), "natal").unwrap();
        std::os::unix::fs::symlink(at("a"), at("link")).unwrap();
        assert_eq!(file(&at("a"), 5).as_deref(), Some(&b"natal"[..]));
        for (path, max) in [
            (at("a"), 4),
            (at("link"), 5),
            (at("nothing"), 5),
            (dir.path().to_path_buf(), 5),
            ("/dev/zero".into(), 5),
            // Empty, and still no file.
            ("/dev/null".into(), 5),
        ] {
            assert_eq!(file(&path, max), None, "{}", path.display());
        }
    }
}
