//! A `.env` that is a pipe: a program (1Password, for one) gives its text to whoever opens it, and may ask the person
//! first. So it is opened when somebody asked for something, by one reader at a time, and what it gave is kept: in
//! memory, never in a record, a log or an error, and until the person signs out or forgets a project.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::ctx::Ctx;

/// How long it has to give all of it.
const GIVES: Duration = Duration::from_secs(2);
/// How long nothing is asked of one that gave nothing. The person may be saying yes to it meanwhile.
const AGAIN: Duration = Duration::from_secs(3);
/// Seconds that what one gave is good for, for what nobody asked.
const ALONE: u64 = 3600;
/// Bytes read of one, whoever asks.
const MOST: usize = crate::bounded::WRITTEN as usize;
/// Bytes kept of what it gave before.
const BEFORE: usize = MOST;
/// Pipes read at the same time.
const AT_ONCE: usize = 32;

tokio::task_local! {
    /// The call this is part of.
    static CALL: Call;
}

#[derive(Clone, Copy)]
struct Call {
    began: Instant,
    /// Nobody asked for it.
    alone: bool,
}

/// One call of a function: whatever of it needs a pipe opens it once. Of what goes on in another task too.
pub fn call<T>(of: impl Future<Output = T>) -> impl Future<Output = T> {
    began(is_alone(), of)
}

/// What this worker does without being asked: it opens no pipe that nobody asked to open before.
pub fn unasked<T>(of: impl Future<Output = T>) -> impl Future<Output = T> {
    began(true, of)
}

/// What a page of the person's reads by itself (`unasked`): it opens no pipe either. For whoever else says so nothing
/// changes, for what is hidden from an agent is what a pipe holds now, and not what it held an hour ago.
pub(crate) async fn for_page<T>(
    ctx: &Ctx,
    unasked: Option<bool>,
    of: impl Future<Output = T>,
) -> T {
    let alone = unasked == Some(true) && Box::pin(crate::settings::are_open(ctx)).await;
    began(alone || is_alone(), of).await
}

fn began<T>(alone: bool, of: impl Future<Output = T>) -> impl Future<Output = T> {
    let began = Instant::now();
    CALL.scope(Call { began, alone }, of)
}

fn is_alone() -> bool {
    CALL.try_with(|call| call.alone).unwrap_or(false)
}

/// What a `.env` is read for: how old what a pipe gave may be, and whether it is opened for it.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    began: Instant,
    age: Duration,
    /// Nobody asked for anything: one is opened only when it gave its text before.
    alone: bool,
}

impl Look {
    fn new(age: u64, alone: bool) -> Self {
        let alone = alone || is_alone();
        let age = if alone { ALONE } else { age };
        Self {
            began: Instant::now(),
            age: Duration::from_secs(age),
            alone,
        }
    }

    /// For its values: a check, a value to save, a run.
    pub fn to_use() -> Self {
        Self::new(10, false)
    }

    /// To hide its values in what somebody asked to read.
    pub fn to_hide() -> Self {
        Self::new(60, false)
    }

    /// What this worker does by itself, or for a screen that keeps asking.
    pub fn by_itself() -> Self {
        Self::new(ALONE, true)
    }

    /// What was read at `at` is new enough: since this call began, or not longer ago than `age`.
    fn takes(&self, at: Instant, age: Duration) -> bool {
        at >= self.began
            || CALL.try_with(|call| at >= call.began).unwrap_or(false)
            || self.began.duration_since(at) <= age
    }
}

/// What a pipe holds, as far as it is known.
pub struct Told {
    /// Its first bytes, and whether there are more. None: it gave nothing.
    pub now: Option<(Arc<Vec<u8>>, bool)>,
    /// What it held before.
    pub before: Vec<Arc<Vec<u8>>>,
}

#[derive(Default)]
struct Known {
    /// When it gave its text, that text, and whether there is more of it.
    gave: Option<(Instant, Arc<Vec<u8>>, bool)>,
    /// When it was last opened and gave nothing, if that was after it.
    failed: Option<Instant>,
    before: Vec<Arc<Vec<u8>>>,
}

#[derive(Default)]
struct Pipe {
    /// Held while it is read. The program behind it has one text for one reader.
    turn: Mutex<()>,
    known: Mutex<Known>,
}

type Pipes = Mutex<HashMap<PathBuf, Arc<Pipe>>>;

fn pipes() -> &'static Pipes {
    static PIPES: OnceLock<Pipes> = OnceLock::new();
    PIPES.get_or_init(Default::default)
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// Forgets what every pipe gave, and tells it: to forget wherever it was put to be hidden.
pub fn forget() -> Vec<Vec<u8>> {
    let all = std::mem::take(&mut *lock(pipes()));
    let mut out = Vec::new();
    for pipe in all.into_values() {
        let known = std::mem::take(&mut *lock(&pipe.known));
        let gave = known.gave.map(|(_, text, _)| text);
        let texts = known.before.into_iter().chain(gave);
        out.extend(texts.map(|text| text.to_vec()));
    }
    out
}

/// The pipe a `.env` is, by one name whatever leads there. A link of a repository may lead anywhere: it does here only to
/// another `.env`, of the same user. `Err`: a pipe that isn't opened.
#[cfg(unix)]
fn at(path: &Path) -> Option<Result<PathBuf, ()>> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let meta = std::fs::metadata(path).ok()?;
    if !meta.file_type().is_fifo() {
        return None;
    }
    let named = std::fs::symlink_metadata(path).ok()?;
    let Ok(real) = path.canonicalize() else {
        return Some(Err(()));
    };
    let name = real.file_name().unwrap_or_default().to_string_lossy();
    let own = named.uid() == meta.uid() && name.to_ascii_lowercase().contains(".env");
    Some(match named.is_symlink() && !own {
        true => Err(()),
        false => Ok(real),
    })
}

#[cfg(not(unix))]
fn at(_: &Path) -> Option<Result<PathBuf, ()>> {
    None
}

/// What the pipe at `path` holds. None: no pipe is there, nor was, or it is one that isn't opened.
pub fn read(path: &Path, look: Look) -> Option<Told> {
    match at(path) {
        Some(Ok(real)) => {
            let pipe = lock(pipes()).entry(real.clone()).or_default().clone();
            Some(pipe.read(&real, look))
        }
        Some(Err(())) => None,
        // It was one, and what it gave may be in what was written then.
        None => {
            let name = path.file_name()?;
            let real = path.parent()?.canonicalize().ok()?.join(name);
            let pipe = lock(pipes()).get(&real).cloned()?;
            let before = pipe.told(false).before;
            (!before.is_empty()).then_some(Told { now: None, before })
        }
    }
}

/// Whether the pipe at `path` was never opened, and isn't for `look`.
pub fn is_unopened(path: &Path, look: Look) -> bool {
    let opened = |real: &Path| {
        let pipe = lock(pipes()).get(real).cloned();
        pipe.is_some_and(|pipe| {
            let known = lock(&pipe.known);
            known.gave.is_some() || known.failed.is_some()
        })
    };
    look.alone && matches!(at(path), Some(Ok(real)) if !opened(&real))
}

/// Whether a pipe is at `path`.
pub fn is_one(path: &Path) -> bool {
    at(path).is_some()
}

/// Opens those of `paths` that are pipes and aren't known, at the same time: together they have as long as one.
pub fn read_all(paths: &[PathBuf], look: Look) {
    if look.alone {
        return;
    }
    let mut found: Vec<PathBuf> = paths.iter().filter_map(|p| at(p)?.ok()).collect();
    found.sort();
    found.dedup();
    let known = |path: &PathBuf| lock(pipes()).entry(path.clone()).or_default().clone();
    let mut found: Vec<_> = found.into_iter().map(|p| (known(&p), p)).collect();
    found.retain(|(pipe, _)| pipe.enough(look).is_none());
    if found.len() < 2 {
        return;
    }
    let (many, until) = (found.len().min(AT_ONCE), Instant::now() + GIVES);
    let next = Mutex::new(found.into_iter());
    let one = || {
        while let Some((pipe, path)) = { lock(&next).next() } {
            match Instant::now() < until {
                true => drop(pipe.read(&path, look)),
                false => lock(&pipe.known).failed = Some(Instant::now()),
            }
        }
    };
    waiting(|| {
        std::thread::scope(|threads| {
            for _ in 0..many {
                threads.spawn(one);
            }
        })
    });
}

impl Pipe {
    /// What is known. `now`: also as what it holds.
    fn told(&self, now: bool) -> Told {
        let known = lock(&self.known);
        let mut before = known.before.clone();
        let gave = known.gave.as_ref();
        let now = gave.filter(|_| now).map(|g| (g.1.clone(), g.2));
        if now.is_none() {
            before.extend(gave.map(|g| g.1.clone()));
        }
        Told { now, before }
    }

    /// The same, when nothing has to be opened for it.
    fn enough(&self, look: Look) -> Option<Told> {
        let (gave, failed) = {
            let known = lock(&self.known);
            (known.gave.as_ref().map(|g| g.0), known.failed)
        };
        let gives = gave.is_some_and(|at| look.takes(at, look.age));
        let now = match look.alone {
            // It is the last word there is: whoever only looks on doesn't try it again.
            true if gave.is_none() || failed.is_some() => false,
            _ if gives => true,
            true => return None,
            false if failed.is_some_and(|at| look.takes(at, AGAIN)) => false,
            false => return None,
        };
        Some(self.told(now))
    }

    fn read(&self, path: &Path, look: Look) -> Told {
        if let Some(told) = self.enough(look) {
            return told;
        }
        waiting(|| {
            let turn = match look.alone {
                false => Some(lock(&self.turn)),
                // Somebody reads it now: what was known does.
                true => self.turn.try_lock().ok(),
            };
            if turn.is_none() {
                return self.told(true);
            }
            // Whoever waited has what was read meanwhile.
            if let Some(told) = self.enough(look) {
                return told;
            }
            let found = drain(path, Instant::now() + GIVES);
            let now = Instant::now();
            {
                let mut known = lock(&self.known);
                match &found {
                    None => known.failed = Some(now),
                    Some((text, more)) => {
                        known.failed = None;
                        let old = known.gave.replace((now, Arc::new(text.clone()), *more));
                        if let Some(old) = old.filter(|old| *old.1 != *text) {
                            known.keep(old.1);
                        }
                    }
                }
            }
            self.told(found.is_some())
        })
    }
}

impl Known {
    /// One more text of the time before, the newest last: the oldest go when they are too many.
    fn keep(&mut self, text: Arc<Vec<u8>>) {
        self.before.retain(|b| *b != text);
        self.before.push(text);
        let mut room = BEFORE;
        let kept = self.before.iter().rev();
        let kept = kept.take_while(|t| {
            let fits = t.len() <= room;
            room = room.saturating_sub(t.len());
            fits
        });
        let gone = self.before.len() - kept.count();
        self.before.drain(..gone);
    }
}

/// Waits without the other calls of this thread waiting too.
pub(crate) fn waiting<T>(work: impl FnOnce() -> T) -> T {
    use tokio::runtime::{Handle, RuntimeFlavor};
    let many = Handle::try_current().map(|h| h.runtime_flavor());
    match many {
        Ok(RuntimeFlavor::MultiThread) => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// The text of the pipe at `path`, from when somebody writes to it until they close it, and whether there is more: too
/// much for `MOST`, or for the time until `until`. It is opened and read without waiting.
fn drain(path: &Path, until: Instant) -> Option<(Vec<u8>, bool)> {
    use std::io::{ErrorKind, Read};
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_NOFOLLOW);
    }
    let mut file = options.open(path).ok()?;
    let is_pipe = |file: &std::fs::File| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;
            file.metadata().is_ok_and(|m| m.file_type().is_fifo())
        }
        #[cfg(not(unix))]
        {
            let _ = file;
            false
        }
    };
    // It may be another file by now.
    if !is_pipe(&file) {
        return None;
    }
    let mut out = Vec::new();
    let mut part = vec![0; 64 << 10];
    let whole = loop {
        match file.read(&mut part) {
            // Nobody writes: not yet, or not any more.
            Ok(0) if !out.is_empty() => break true,
            Ok(0) => {}
            Ok(n) => {
                out.extend_from_slice(&part[..n]);
                if out.len() > MOST {
                    out.truncate(MOST);
                    break false;
                }
                if Instant::now() < until {
                    continue;
                }
            }
            // Somebody has it open, and has more to say.
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break false,
        }
        if Instant::now() >= until {
            break false;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let (out, twice) = once(out);
    (!out.is_empty()).then_some((out, !whole && !twice))
}

/// A program that is quick to open it again for the next reader writes the same text to this one: it is told once.
/// And whether it was there twice, which makes it whole.
fn once(mut text: Vec<u8>) -> (Vec<u8>, bool) {
    // How much of what ends at each place is also how the text begins.
    let mut begins: Vec<u32> = vec![0; text.len()];
    for at in 1..text.len() {
        let mut same = begins[at - 1];
        while same > 0 && text[at] != text[same as usize] {
            same = begins[same as usize - 1];
        }
        begins[at] = same + u32::from(text[at] == text[same as usize]);
    }
    let one = text.len() - begins.last().map_or(0, |n| *n as usize);
    let twice = text.len() >= 2 * one && !text.is_empty() && text[..one].contains(&b'=');
    if twice {
        text.truncate(one);
    }
    (text, twice)
}
