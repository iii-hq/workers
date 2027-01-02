//! Runs git with an eye on time, size and the disk, and ends it with all it
//! started when a limit is reached or somebody says stop.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::{oneshot, watch};

use super::failure::{Failure, Reason, of_git};
use super::lines::Lines;
use super::process::Process;
use super::progress::Progress;
use super::redirect::{Location, is_moved};
use crate::config::ShellConfig;
use crate::exec::host::kill_process_group;
use crate::worktree::disk::{MB, size};
use crate::worktree::usage::{UsageResponse, measure};

/// How often the limits are looked at, and how often every file is.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1_000 });
const MEASURE: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 5_000 });
/// For one look at every file, and for the last one, which has to see all.
const SOME: Duration = Duration::from_secs(120);
const ALL: Duration = Duration::from_secs(1_800);
/// Between git's end and that of what it started, when that says nothing.
const LAST_WORDS: Duration = Duration::from_secs(1);
/// So long an answer is read. Longer ones are counted, not kept.
const ANSWER: usize = 64 * 1024;

/// Why a clone ends before git does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Asked,
    /// The worker ends.
    Closing,
}

pub type Stopped = watch::Receiver<Option<Stop>>;
pub type Tell<'a> = dyn Fn(Progress) + Send + Sync + 'a;
/// Notes the git that was just started, before it is waited for.
pub type Note<'a> = dyn Fn(Process) -> std::io::Result<()> + Send + Sync + 'a;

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

/// Bytes free for this user on the disk of `folder`.
fn free(folder: &Path) -> Option<u64> {
    #[cfg(test)]
    if let Some(free) = FREE.get() {
        return Some(free);
    }
    crate::worktree::disk::free_bytes(folder)
}

#[cfg(test)]
thread_local! {
    /// What a test wants the disk to say.
    pub static FREE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Room for more on the disk of `folder`, by `worktrees.keep_free_mb`.
pub fn room(folder: &Path, cfg: &ShellConfig) -> Result<(), Failure> {
    let keep = cfg.worktrees.keep_free_mb.saturating_mul(MB);
    match free(folder) {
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

fn too_slow(message: String) -> Failure {
    Failure::new(Reason::TooSlow, message)
}

fn too_long(total: u64) -> Failure {
    too_slow(format!(
        "It took longer than {total} seconds (setting repositories.max_secs)."
    ))
}

fn too_large(bytes: u64, cfg: &ShellConfig) -> Option<Failure> {
    let most = cfg.repositories.max_size_mb.saturating_mul(MB);
    (most > 0 && bytes > most).then(|| {
        let message = format!(
            "The repository is larger than {} (setting repositories.max_size_mb).",
            size(most)
        );
        Failure::new(Reason::TooLarge, message)
    })
}

/// Of the last look at all files. One that did not see all says nothing.
fn judged(usage: &UsageResponse, cfg: &ShellConfig) -> Result<(), Failure> {
    match too_large(usage.frees_bytes + usage.linked_bytes, cfg) {
        Some(large) => Err(large),
        None if usage.complete => Ok(()),
        None => Err(Failure::failed("its size could not be measured to the end")),
    }
}

/// Which of git's pipes is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listen {
    Answer,
    Words,
}

/// What a piece of it meant.
#[derive(Default)]
pub struct Heard {
    pub over: Option<Failure>,
    /// It came further. That is any counter, the server's own too: an honest
    /// one can pack for long before it sends. One that makes them up is ended
    /// by `repositories.max_secs`.
    pub moved: bool,
}

/// How a git that was to fetch ended, when it did not fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Whole,
    /// The server leads to another address, and git did not go there.
    Moved,
}

type Hear<'a> = dyn FnMut(&[u8]) -> Heard + Send + 'a;

pub struct Follow<'a> {
    place: &'a Path,
    cfg: &'a ShellConfig,
    stop: &'a mut Stopped,
    note: &'a Note<'a>,
    began: Instant,
    /// When something last moved.
    sign: Instant,
    bytes: u64,
    measured: Instant,
    measuring: Option<oneshot::Receiver<UsageResponse>>,
}

impl<'a> Follow<'a> {
    pub fn new(
        place: &'a Path,
        cfg: &'a ShellConfig,
        stop: &'a mut Stopped,
        note: &'a Note<'a>,
    ) -> Self {
        let now = Instant::now();
        Self {
            place,
            cfg,
            stop,
            note,
            began: now,
            sign: now,
            bytes: 0,
            measured: now,
            measuring: None,
        }
    }

    /// Runs git to its end. Whether it succeeded.
    async fn git(
        &mut self,
        mut git: Command,
        to: Listen,
        hear: &mut Hear<'_>,
    ) -> Result<bool, Failure> {
        let (stdout, stderr) = match to {
            Listen::Answer => (Stdio::piped(), Stdio::null()),
            Listen::Words => (Stdio::null(), Stdio::piped()),
        };
        git.stdout(stdout).stderr(stderr);
        let mut child = git
            .spawn()
            .map_err(|_| Failure::failed("git could not be started"))?;
        // Git with all it starts ends when this goes, on every way out of here.
        #[cfg(windows)]
        let _all = super::windows::Tree::of(&child).or_else(|| {
            tracing::warn!("what git starts for a clone cannot be ended together with it");
            None
        });
        let pid = child.id();
        let process = Process::of(pid);
        if let Some(process) = process.clone()
            && let Err(e) = (self.note)(process)
        {
            kill_process_group(pid);
            // Where there are no process groups, git itself.
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Err(Failure::failed(e));
        }
        let mut pipe: Box<dyn AsyncRead + Send + Unpin> = match to {
            Listen::Answer => Box::new(child.stdout.take().ok_or_else(unheard)?),
            Listen::Words => Box::new(child.stderr.take().ok_or_else(unheard)?),
        };
        let mut chunk = [0; 8192];
        let mut open = true;
        let mut look = tokio::time::interval(LOOK);
        let status = loop {
            let over = tokio::select! {
                read = pipe.read(&mut chunk), if open => match read {
                    Ok(n @ 1..) => {
                        let heard = hear(&chunk[..n]);
                        if heard.moved {
                            self.sign = Instant::now();
                        }
                        heard.over
                    }
                    _ => {
                        open = false;
                        None
                    }
                },
                status = child.wait() => break status,
                _ = look.tick() => self.over(),
                why = stopped(self.stop) => Some(why),
            };
            if let Some(why) = over {
                kill_process_group(pid);
                // Where there are no process groups, git itself.
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(why);
            }
        };
        // The rest, unless something git started holds the pipe and is silent.
        let mut silent = tokio::time::Instant::now() + LAST_WORDS;
        while open {
            let over = tokio::select! {
                read = pipe.read(&mut chunk) => match read {
                    Ok(n @ 1..) => {
                        silent = tokio::time::Instant::now() + LAST_WORDS;
                        hear(&chunk[..n]).over
                    }
                    _ => {
                        open = false;
                        None
                    }
                },
                () = tokio::time::sleep_until(silent) => {
                    open = false;
                    (to == Listen::Answer).then(unheard)
                }
                _ = look.tick() => self.over(),
                why = stopped(self.stop) => Some(why),
            };
            if let Some(why) = over {
                // Git has ended, so its number alone says nothing any more.
                if let Some(process) = process {
                    let place = self.place.to_path_buf();
                    let end = move || process.end(&place);
                    let _ = tokio::task::spawn_blocking(end).await;
                }
                return Err(why);
            }
        }
        Ok(status.is_ok_and(|status| status.success()))
    }

    /// Runs git and tells its counters. Over `https` git itself says that the
    /// server leads elsewhere.
    pub async fn counters(
        &mut self,
        git: Command,
        tell: &Tell<'_>,
        https: bool,
    ) -> Result<Ended, Failure> {
        let mut lines = Lines::default();
        let mut last = None;
        let cfg = self.cfg;
        let mut hear = |bytes: &[u8]| {
            let mut heard = Heard::default();
            if let Some(progress) = lines.feed(bytes).last() {
                // A speed that is drawn again is no way further.
                let at = (progress.stage, progress.count, progress.received_bytes);
                heard.moved = last != Some(at);
                last = Some(at);
                tell(*progress);
                heard.over = progress.received_bytes.and_then(|b| too_large(b, cfg));
            }
            heard
        };
        let done = self.git(git, Listen::Words, &mut hear).await?;
        lines.line_ends();
        match done {
            true => Ok(Ended::Whole),
            false if https && is_moved(&lines.printed) => Ok(Ended::Moved),
            false => Err(of_git(&lines.printed)),
        }
    }

    /// Runs git, which prints the server's answers, and gives where the last one
    /// leads.
    pub async fn location(&mut self, git: Command) -> Result<Option<String>, Failure> {
        let mut location = Location::default();
        let mut hear = |bytes: &[u8]| {
            let much = || Failure::failed("the server says more than it should");
            let over = (!location.feed(bytes)).then(much);
            Heard { over, moved: true }
        };
        self.git(git, Listen::Words, &mut hear).await?;
        Ok(location.to)
    }

    /// Runs git and gives its answer to `hear`, however long it is. This is
    /// this computer's own work, so all of it is a way further.
    pub async fn stream(
        &mut self,
        git: Command,
        mut hear: impl FnMut(&[u8]) -> Option<Failure> + Send,
    ) -> Result<bool, Failure> {
        let mut hear = |bytes: &[u8]| Heard {
            over: hear(bytes),
            moved: true,
        };
        self.git(git, Listen::Answer, &mut hear).await
    }

    /// A short answer. `None` when git says no.
    pub async fn answer(&mut self, git: Command) -> Result<Option<String>, Failure> {
        let mut answer = Vec::new();
        let done = self
            .stream(git, |bytes| {
                answer.extend_from_slice(bytes);
                let long = answer.len() > ANSWER;
                long.then(|| Failure::failed("git says more than it should"))
            })
            .await?;
        Ok(done.then(|| String::from_utf8_lossy(&answer).into_owned()))
    }

    fn over(&mut self) -> Option<Failure> {
        let limits = &self.cfg.repositories;
        let (stall, total) = (limits.stall_secs, limits.max_secs);
        if total > 0 && self.began.elapsed() > Duration::from_secs(total) {
            return Some(too_long(total));
        }
        if let Err(full) = room(self.place, self.cfg) {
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
            if let Some(large) = too_large(bytes, self.cfg) {
                return Some(large);
            }
        } else if self.measuring.is_none() && self.measured.elapsed() >= MEASURE {
            self.measuring = Some(self.measure(SOME));
        }
        if stall > 0 && self.sign.elapsed() > Duration::from_secs(stall) {
            return Some(too_slow(format!(
                "Nothing moved for {stall} seconds (setting repositories.stall_secs)."
            )));
        }
        None
    }

    fn measure(&self, limit: Duration) -> oneshot::Receiver<UsageResponse> {
        let (done, measured) = oneshot::channel();
        let place = self.place.to_path_buf();
        tokio::task::spawn_blocking(move || done.send(measure(&place, limit)));
        measured
    }

    /// The size of all of it, at the end.
    pub async fn whole(&mut self) -> Result<(), Failure> {
        let total = self.cfg.repositories.max_secs;
        let left = Duration::from_secs(total).saturating_sub(self.began.elapsed());
        if total > 0 && left.is_zero() {
            return Err(too_long(total));
        }
        let measured = self.measure(ALL);
        tokio::select! {
            biased;
            why = stopped(self.stop) => Err(why),
            () = tokio::time::sleep(left), if total > 0 => Err(too_long(total)),
            usage = measured => match usage {
                Ok(usage) => judged(&usage, self.cfg),
                Err(_) => Err(Failure::failed("its size cannot be told")),
            },
        }
    }
}

fn unheard() -> Failure {
    Failure::failed("git could not be heard to the end")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last look at the size: neither a stop nor half an answer is lost.
    #[tokio::test]
    async fn the_last_look_can_be_stopped_and_has_to_see_all() {
        let cfg = super::super::testing::cfg();
        let half = UsageResponse {
            complete: false,
            ..UsageResponse::default()
        };
        assert!(judged(&half, &cfg).is_err());
        let all = UsageResponse {
            complete: true,
            ..half
        };
        assert!(judged(&all, &cfg).is_ok());

        let dir = tempfile::tempdir().unwrap();
        let (say, mut stop) = watch::channel(None);
        let note = |_: Process| Ok(());
        let mut follow = Follow::new(dir.path(), &cfg, &mut stop, &note);
        follow.whole().await.unwrap();
        say.send(Some(Stop::Asked)).unwrap();
        let stopped = follow.whole().await.unwrap_err();
        assert_eq!(stopped.reason, Reason::Stopped);

        let (_say, mut stop) = watch::channel(None);
        let mut cfg = cfg;
        cfg.repositories.max_secs = 1;
        let mut follow = Follow::new(dir.path(), &cfg, &mut stop, &note);
        follow.began = follow.began.checked_sub(Duration::from_secs(2)).unwrap();
        let late = follow.whole().await.unwrap_err();
        assert_eq!(late.reason, Reason::TooSlow);
    }

    /// Git has ended, but something it started goes on talking.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn a_helper_that_talks_on_is_ended_too() {
        let mut cfg = super::super::testing::cfg();
        for asked in [true, false] {
            cfg.repositories.max_secs = if asked { 0 } else { 2 };
            let dir = tempfile::tempdir().unwrap();
            let (say, mut stop) = watch::channel(None);
            let note = |_: Process| Ok(());
            let at = crate::worktree::git::At {
                dir: dir.path(),
                cfg: &cfg,
            };
            let mut git = crate::worktree::git::command(at).unwrap();
            let talk = "!(while :; do echo on >&2; echo on >> talked; sleep 0.1; done) & exit 0";
            git.args(["-c", &format!("alias.talk={talk}"), "talk"]);
            let mut follow = Follow::new(dir.path(), &cfg, &mut stop, &note);
            let mut hear = |_: &[u8]| Heard::default();
            if asked {
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    let _ = say.send(Some(Stop::Asked));
                });
            }
            let ended = follow.git(git, Listen::Words, &mut hear);
            let limit = Duration::from_secs(20);
            let why = tokio::time::timeout(limit, ended).await.unwrap();
            let reason = if asked {
                Reason::Stopped
            } else {
                Reason::TooSlow
            };
            assert_eq!(why.unwrap_err().reason, reason);
            let talked = || std::fs::read(dir.path().join("talked")).unwrap().len();
            let until_now = talked();
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!(talked(), until_now);
        }
    }
}
