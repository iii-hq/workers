//! One clone: git fetches, then writes the files, each step with an eye on
//! time, size and the disk.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{oneshot, watch};

use super::address::Address;
use super::failure::{Failure, Reason, of_git};
use super::guard::{Guard, Through};
use super::place::Made;
use super::progress::{Progress, Stage, progress_of};
use crate::config::ShellConfig;
use crate::exec::host::kill_process_group;
use crate::worktree::disk::{MB, free_bytes, size};
use crate::worktree::git::{At, LOOK_LIMIT, QUICK};
use crate::worktree::usage::{UsageResponse, measure};

/// How often the limits are looked at, and how often every file is.
const LOOK: Duration = Duration::from_secs(1);
const MEASURE: Duration = Duration::from_secs(5);
/// So much of what git prints is kept for the reason it failed.
const PRINTED: usize = 16 * 1024;
/// So many submodules are named.
const NAMED: usize = 100;

/// Why a clone ends before git does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Asked,
    /// The worker ends.
    Closing,
}

pub type Stopped = watch::Receiver<Option<Stop>>;

/// Waits until somebody says so.
pub async fn stopped(stop: &mut Stopped) -> Failure {
    let why = stop.wait_for(|why| why.is_some()).await.map(|why| *why);
    match why {
        Ok(Some(Stop::Asked)) => Failure::new(Reason::Stopped, "The clone was stopped."),
        Ok(Some(Stop::Closing)) => interrupted(),
        // Nobody is left to say it.
        _ => std::future::pending().await,
    }
}

pub fn interrupted() -> Failure {
    let message = "The worker ended while the repository was being cloned.";
    Failure::new(Reason::Interrupted, message)
}

/// What came with the repository.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Found {
    /// The branch that is checked out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// It has no commit yet.
    pub empty: bool,
    /// The folders of repositories inside it, up to 100. They are not fetched:
    /// this repository chooses their addresses.
    pub submodules: Vec<String>,
    /// How many there are.
    pub submodule_count: usize,
    /// How many files are placeholders, as Git LFS downloads nothing here.
    /// Left out when git is too old to tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholders: Option<usize>,
    /// The server led to another address: the repository has a new name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<String>,
}

pub struct Job<'a> {
    pub address: &'a Address,
    /// The empty folder to fill.
    pub made: &'a Made,
    /// Older versions of files come when they are needed.
    pub older_files_later: bool,
    pub cfg: &'a ShellConfig,
    pub through: Option<&'a Through>,
}

/// Room for more on the disk of `folder`, by `worktrees.keep_free_mb`.
pub fn room(folder: &std::path::Path, cfg: &ShellConfig) -> Result<(), Failure> {
    let keep = cfg.worktrees.keep_free_mb.saturating_mul(MB);
    match free_bytes(folder) {
        Some(free) if keep > 0 && free < keep => Err(Failure::new(
            Reason::NoRoom,
            format!(
                "There is no room for this repository: {} are free, and {} have to stay free \
                 (setting worktrees.keep_free_mb).",
                size(free),
                size(keep)
            ),
        )),
        _ => Ok(()),
    }
}

pub async fn run(
    job: &Job<'_>,
    tell: &(dyn Fn(Progress) + Send + Sync),
    stop: &mut Stopped,
) -> Result<Found, Failure> {
    let at = At {
        dir: &job.made.place,
        cfg: job.cfg,
    };
    let mut limits = Limits::new(job);
    let guard = Guard::new(at, job.address, job.through).await?;
    let address = job.address.to_string();
    let mut args = vec![
        "clone",
        "--progress",
        "--no-checkout",
        "--no-recurse-submodules",
        "--template=",
        "--origin",
        "origin",
    ];
    if job.older_files_later {
        args.push("--filter=blob:none");
    }
    args.extend(["--", &address, "."]);
    let printed = limits.follow(guard.command(at, &args)?, tell, stop).await?;

    // Files are written without anything of a relay's around.
    let guard = match job.through {
        Some(_) => Guard::new(at, job.address, None).await?,
        None => guard,
    };
    let whole = guard.ask(at, &["rev-parse", "--git-dir"], QUICK).await;
    if whole.is_none() {
        return Err(Failure::failed("what git made cannot be read"));
    }
    let head = ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"];
    let empty = guard.ask(at, &head, QUICK).await.is_none();
    if !empty {
        tell(step(Stage::Checkout));
        let args = ["checkout", "--force", "--progress", "HEAD", "--"];
        limits.follow(guard.command(at, &args)?, tell, stop).await?;
    }
    tell(step(Stage::Finishing));
    limits.whole().await?;
    let mut found = found(&guard, at).await;
    found.empty = empty;
    found.renamed_to = renamed(&printed, job.address);
    Ok(found)
}

pub fn step(stage: Stage) -> Progress {
    Progress {
        stage,
        percent: None,
        received_bytes: None,
        bytes_per_second: None,
    }
}

/// `warning: redirecting to <address>` is all git says of a new name.
fn renamed(printed: &str, address: &Address) -> Option<String> {
    let to = |line: &str| {
        let to = line.trim().strip_prefix("warning: redirecting to ")?;
        Address::parse(to).ok()
    };
    let new = printed.lines().filter_map(to).next_back()?;
    (!new.same_as(address)).then(|| new.to_string())
}

async fn found(guard: &Guard, at: At<'_>) -> Found {
    let branch = guard.ask(at, &["symbolic-ref", "--short", "HEAD"], QUICK);
    let folders = [
        "config",
        "--null",
        "--blob",
        "HEAD:.gitmodules",
        "--get-regexp",
        "^submodule\\..*\\.path$",
    ];
    let folders = guard.ask(at, &folders, QUICK);
    let large = ["ls-files", "-z", "--", ":(attr:filter=lfs)"];
    let large = guard.ask(at, &large, LOOK_LIMIT);
    let (branch, folders, large) = tokio::join!(branch, folders, large);
    let folders = folders.unwrap_or_default();
    // `submodule.<name>.path`, a line break, and the folder.
    let folders = folders.split_terminator('\0').filter_map(|entry| {
        let (_, folder) = entry.split_once('\n')?;
        Some(folder.chars().take(200).collect::<String>())
    });
    let folders: Vec<String> = folders.collect();
    Found {
        branch: branch.map(|name| name.trim().to_string()),
        submodule_count: folders.len(),
        submodules: folders.into_iter().take(NAMED).collect(),
        placeholders: large.map(|files| files.split_terminator('\0').count()),
        ..Found::default()
    }
}

struct Limits {
    place: PathBuf,
    cfg: ShellConfig,
    began: Instant,
    /// When something last moved.
    sign: Instant,
    bytes: u64,
    measured: Instant,
    measuring: Option<oneshot::Receiver<UsageResponse>>,
}

fn too_slow(message: String) -> Failure {
    Failure::new(Reason::TooSlow, message)
}

impl Limits {
    fn new(job: &Job<'_>) -> Self {
        let now = Instant::now();
        Self {
            place: job.made.place.clone(),
            cfg: job.cfg.clone(),
            began: now,
            sign: now,
            bytes: 0,
            measured: now,
            measuring: None,
        }
    }

    /// Runs git to its end and gives what it printed besides its counters.
    /// A limit or a stop ends it with everything it started.
    async fn follow(
        &mut self,
        mut git: Command,
        tell: &(dyn Fn(Progress) + Send + Sync),
        stop: &mut Stopped,
    ) -> Result<String, Failure> {
        git.stdout(Stdio::null());
        let mut child = git
            .spawn()
            .map_err(|_| Failure::failed("git could not be started"))?;
        let pid = child.id();
        let Some(mut stderr) = child.stderr.take() else {
            return Err(Failure::failed("git could not be followed"));
        };
        let mut lines = Lines::default();
        let mut chunk = [0; 8192];
        let mut open = true;
        let mut look = tokio::time::interval(LOOK);
        let status = loop {
            let over = tokio::select! {
                read = stderr.read(&mut chunk), if open => match read {
                    Ok(n @ 1..) => {
                        self.sign = Instant::now();
                        self.heard(lines.feed(&chunk[..n]), tell)
                    }
                    _ => {
                        open = false;
                        None
                    }
                },
                status = child.wait() => break status,
                _ = look.tick() => self.over(),
                why = stopped(stop) => Some(why),
            };
            if let Some(why) = over {
                kill_process_group(pid);
                let _ = child.wait().await;
                return Err(why);
            }
        };
        // The last words, unless something git started holds the pipe.
        while open {
            let read = tokio::time::timeout(LOOK, stderr.read(&mut chunk)).await;
            match read {
                Ok(Ok(n @ 1..)) => {
                    let _ = self.heard(lines.feed(&chunk[..n]), tell);
                }
                _ => open = false,
            }
        }
        let printed = lines.end();
        match status {
            Ok(status) if status.success() => Ok(printed),
            _ => Err(of_git(&printed)),
        }
    }

    fn heard(
        &self,
        heard: Vec<Progress>,
        tell: &(dyn Fn(Progress) + Send + Sync),
    ) -> Option<Failure> {
        let last = heard.last()?;
        tell(*last);
        self.too_large(last.received_bytes?)
    }

    fn too_large(&self, bytes: u64) -> Option<Failure> {
        let most = self.cfg.repositories.max_size_mb.saturating_mul(MB);
        (most > 0 && bytes > most).then(|| {
            let message = format!(
                "The repository is larger than {} (setting repositories.max_size_mb).",
                size(most)
            );
            Failure::new(Reason::TooLarge, message)
        })
    }

    fn over(&mut self) -> Option<Failure> {
        let limits = &self.cfg.repositories;
        let (stall, total) = (limits.stall_secs, limits.max_secs);
        if total > 0 && self.began.elapsed() > Duration::from_secs(total) {
            return Some(too_slow(format!(
                "It took longer than {total} seconds (setting repositories.max_secs)."
            )));
        }
        if let Err(full) = room(&self.place, &self.cfg) {
            return Some(full);
        }
        if let Some(usage) = self.measuring.as_mut().and_then(|m| m.try_recv().ok()) {
            self.measuring = None;
            self.measured = Instant::now();
            let bytes = usage.frees_bytes + usage.linked_bytes;
            // Git is silent about some of its work.
            if bytes != self.bytes {
                self.sign = Instant::now();
            }
            self.bytes = bytes;
            if let Some(large) = self.too_large(bytes) {
                return Some(large);
            }
        } else if self.measuring.is_none() && self.measured.elapsed() >= MEASURE {
            self.measuring = Some(self.measure());
        }
        if stall > 0 && self.sign.elapsed() > Duration::from_secs(stall) {
            return Some(too_slow(format!(
                "Nothing moved for {stall} seconds (setting repositories.stall_secs)."
            )));
        }
        None
    }

    fn measure(&self) -> oneshot::Receiver<UsageResponse> {
        let (done, measured) = oneshot::channel();
        let place = self.place.clone();
        tokio::task::spawn_blocking(move || done.send(measure(&place, LOOK_LIMIT)));
        measured
    }

    /// The size of all of it, at the end.
    async fn whole(&self) -> Result<(), Failure> {
        let Ok(usage) = self.measure().await else {
            return Err(Failure::failed("its size cannot be told"));
        };
        match self.too_large(usage.frees_bytes + usage.linked_bytes) {
            Some(large) => Err(large),
            None => Ok(()),
        }
    }
}

/// Git draws a counter again and again in one line, with `\r` in between.
#[derive(Default)]
struct Lines {
    line: Vec<u8>,
    printed: String,
}

impl Lines {
    fn feed(&mut self, bytes: &[u8]) -> Vec<Progress> {
        let mut heard = Vec::new();
        for byte in bytes {
            if matches!(byte, b'\r' | b'\n') {
                heard.extend(self.line_ends());
            } else if self.line.len() < PRINTED {
                self.line.push(*byte);
            }
        }
        heard
    }

    fn line_ends(&mut self) -> Option<Progress> {
        let line = std::mem::take(&mut self.line);
        let line = String::from_utf8_lossy(&line);
        let progress = progress_of(&line);
        if progress.is_none() {
            self.printed.push_str(&line);
            self.printed.push('\n');
            // The reason comes last, and a server can say a lot before it.
            while self.printed.len() > PRINTED {
                let first = self
                    .printed
                    .find('\n')
                    .map_or(self.printed.len(), |end| end + 1);
                self.printed.drain(..first);
            }
        }
        progress
    }

    fn end(mut self) -> String {
        self.line_ends();
        self.printed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_name_is_told_and_another_way_to_write_it_is_not() {
        let address = Address::parse("https://github.com/acme/web").unwrap();
        let to = |new: &str| {
            renamed(
                &format!("Cloning\nwarning: redirecting to {new}\n"),
                &address,
            )
        };
        let new = to("https://octocat:hunter2@github.com/acme/site/");
        assert_eq!(new.as_deref(), Some("https://github.com/acme/site"));
        assert_eq!(to("https://github.com/Acme/web.git/"), None);
        assert_eq!(
            renamed("remote: warning: redirecting to https://a.b/c", &address),
            None
        );
    }

    #[test]
    fn counters_are_heard_and_the_last_words_are_kept() {
        let mut lines = Lines::default();
        assert!(lines.feed(b"Receiving objects:  10% (1/1").is_empty());
        let heard = lines.feed(b"0)\rReceiving objects:  20% (2/10)\rremote: hi\n");
        let percent: Vec<_> = heard.iter().map(|p| p.percent).collect();
        assert_eq!(percent, [Some(10), Some(20)]);
        for _ in 0..2000 {
            lines.feed(b"remote: a server can say a lot\n");
        }
        lines.feed(b"fatal: the reason");
        let printed = lines.end();
        assert!(printed.len() <= PRINTED && printed.ends_with("fatal: the reason\n"));
    }
}
