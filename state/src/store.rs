//! The key-value store abstraction and its scope/persistence semantics.

use std::{
    collections::{HashMap, HashSet},
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use indexmap::IndexMap;

use crate::adapters::CompareAndSetOutcome;
use crate::decide::files::{self, Bytes, Disk, File, Files, Synced, Text};
use crate::decide::kept::{self, Done, Entries, Next, Scopes, Step, Values};
#[cfg(test)]
use crate::decide::{Edited, Put, Swap, Take};
use crate::disk_format;
use crate::entries::{EntriesPage, Fit, PageBudget, Selection};
use crate::fx::Entry;
use crate::order::{Order, clock};
use crate::structs::{StateEntriesResult, StateEntry, StateScope, StateValue};
use anyhow::Context as _;
#[cfg(test)]
use iii_helpers::stream::{StreamDeleteResult, StreamSetResult, StreamUpdateResult};
use iii_sdk::fx::{Delete, Fx, Read, Write};
use serde_json::Value;
use tokio::sync::RwLock;

/// Of a file with the name of its scope.
const NAMED_FILE: &str = ".bin";
/// Of a file with a number, which holds the name of its scope too. Workers before this skip it.
const NUMBERED_FILE: &str = ".scope";
/// Of a file that is not in its place yet.
const TEMP_FILE: &str = ".tmp";
/// The longest name that file systems take, in bytes.
const MAX_FILE_NAME: usize = 255;
/// Next to the scope files: the last place given to a change or a read (see
/// [`crate::order`]), written with them.
const ORDER_FILE: &str = "last-order";

// Values are immutable once installed. A persistence snapshot clones only keys
// and Arc handles, not every JSON tree; replacing a key preserves older snapshots.
type Scope = IndexMap<String, Arc<Value>>;
type Store = Arc<RwLock<HashMap<String, Scope>>>;

/// Default persistence flush cadence (ms) for file-backed stores. Used when no
/// `save_interval_ms` is configured at construction.
const DEFAULT_SAVE_INTERVAL_MS: u64 = 5000;

/// Floor for the save cadence (ms). A value below this — e.g. a hand-edited
/// adapter config that bypasses the configuration schema's `minimum: 100` — is
/// clamped up so it can never drive the save loop into a tight busy-loop.
const MIN_SAVE_INTERVAL_MS: u64 = 100;

/// First retry delay after a scope fails to persist; doubles per consecutive
/// failure up to [`RETRY_MAX_DELAY`]. A failed write re-serializes the whole
/// scope, so a scope that keeps failing must not be retried on every tick.
const RETRY_BASE_DELAY: std::time::Duration = std::time::Duration::from_secs(5);
const RETRY_MAX_DELAY: std::time::Duration = std::time::Duration::from_secs(300);

/// Retry schedule of a scope whose last disk operation failed.
#[derive(Clone, Copy, Debug)]
struct RetryBackoff {
    failures: u32,
    next_attempt: std::time::Instant,
}

impl RetryBackoff {
    /// It failed once more, after `last`: when it is tried again.
    fn after(last: Option<Self>) -> (Self, std::time::Duration) {
        let failures = last.map_or(0, |retry| retry.failures).saturating_add(1);
        let delay = retry_delay(failures);
        let next_attempt = std::time::Instant::now() + delay;
        (
            Self {
                failures,
                next_attempt,
            },
            delay,
        )
    }

    fn is_due(&self) -> bool {
        self.next_attempt <= std::time::Instant::now()
    }
}

/// The same schedule for what a save owes besides its scopes: the last place
/// given, and the sync of the directory.
#[derive(Default)]
struct Retry(std::sync::Mutex<Option<RetryBackoff>>);

impl Retry {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<RetryBackoff>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn is_due(&self) -> bool {
        self.lock().is_none_or(|retry| retry.is_due())
    }

    /// Returns how long it is not tried again for.
    fn failed(&self) -> std::time::Duration {
        let mut last = self.lock();
        let (next, delay) = RetryBackoff::after(*last);
        *last = Some(next);
        delay
    }

    fn went_well(&self) {
        *self.lock() = None;
    }
}

type Backoff = Arc<std::sync::Mutex<HashMap<String, RetryBackoff>>>;

fn retry_delay(failures: u32) -> std::time::Duration {
    let doublings = failures.saturating_sub(1).min(16);
    RETRY_BASE_DELAY
        .saturating_mul(1 << doublings)
        .min(RETRY_MAX_DELAY)
}

fn lock_backoff(backoff: &Backoff) -> std::sync::MutexGuard<'_, HashMap<String, RetryBackoff>> {
    backoff
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Scopes written under one hold of the flush lock, and threads that wait for
/// the disk at once. A durable write waits for the batch in flight: about one
/// sync more than alone.
const BATCH_SCOPES: usize = 64;
/// A batch ends past this many bytes of JSON too: a few large scopes take as
/// long as many small ones.
const BATCH_BYTES: usize = 8 << 20;
/// How long the last save waits for the disk. Compose kills a worker 10 s after
/// it asks it to stop: past this, the rest is written without a sync, which a
/// power cut may tear but an ordinary stop does not.
const STOP_SYNC_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The directory of the scopes: how many times files came to their place in it
/// or went, and how many of those a sync of it is known to have. Another flush's
/// sync still under way is not known to have any.
#[derive(Default)]
struct Names {
    moved: AtomicU64,
    synced: AtomicU64,
    retry: Retry,
}

impl Names {
    fn are_owed(&self) -> bool {
        self.moved.load(Ordering::Acquire) > self.synced.load(Ordering::Acquire)
    }
}

/// What became of the scopes of a flush.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Flushed {
    /// Could not be written, and were queued again.
    failed: usize,
    /// Written, but the stop did not wait for the disk to say so.
    unsynced: usize,
    /// The last place given could not be kept: the next save tries again.
    order_failed: bool,
}

/// The scopes that the disk is owed. Whoever changes one says so with the store still locked, so
/// this lock is held for a moment only, and nothing waits under it.
#[derive(Default)]
struct Owed(std::sync::Mutex<HashSet<String>>);

impl Owed {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Bytes for std::str::Bytes<'_> {
    fn next(&mut self) -> Option<u8> {
        Iterator::next(self)
    }
}

/// Of an encoded name, which is ASCII.
impl Text for String {
    fn add(&mut self, byte: u8) {
        self.push(char::from(byte));
    }
}

impl Text for Vec<u8> {
    fn add(&mut self, byte: u8) {
        self.push(byte);
    }
}

fn encode_index(index: &str) -> String {
    files::encode(index.bytes(), String::with_capacity(index.len()))
}

fn decode_index(encoded: &str) -> Option<String> {
    let bytes = files::decode(encoded.bytes(), Vec::with_capacity(encoded.len()))?;
    String::from_utf8(bytes).ok()
}

fn file_name(index: &str, file: File) -> String {
    match file {
        File::Named => encode_index(index) + NAMED_FILE,
        File::Numbered(number) => format!("{number}{NUMBERED_FILE}"),
    }
}

#[cfg(test)]
fn index_file_name(index: &str) -> String {
    file_name(index, File::Named)
}

/// The file of each scope that has one.
#[derive(Default)]
struct Taken {
    files: HashMap<String, File>,
    /// The named ones, in small letters: a disk can take `a` and `A` for the same.
    named: HashMap<String, usize>,
    /// The last number given.
    last: u64,
}

impl Taken {
    /// The scope has no file any more.
    fn remove(&mut self, scope: &str) {
        if self.files.remove(scope) != Some(File::Named) {
            return;
        }
        let name = encode_index(scope).to_ascii_lowercase();
        if let std::collections::hash_map::Entry::Occupied(mut alike) = self.named.entry(name) {
            *alike.get_mut() -= 1;
            if *alike.get() == 0 {
                alike.remove();
            }
        }
    }
}

impl Files<str> for Taken {
    fn of(&self, scope: &str) -> Option<File> {
        self.files.get(scope).copied()
    }
    fn fits(&self, scope: &str) -> bool {
        encode_index(scope).len() + NAMED_FILE.len() + TEMP_FILE.len() <= MAX_FILE_NAME
    }
    fn is_named(&self, scope: &str) -> bool {
        let name = encode_index(scope).to_ascii_lowercase();
        self.named.contains_key(&name)
    }
    fn free(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
    fn add(&mut self, scope: &str, file: &File) {
        match file {
            File::Named => {
                let name = encode_index(scope).to_ascii_lowercase();
                *self.named.entry(name).or_default() += 1;
            }
            File::Numbered(number) => self.last = self.last.max(*number),
        }
        self.files.insert(scope.to_owned(), *file);
    }
}

/// One file of the directory, if it is one of a scope: the scope, and what it holds unless it
/// could not be read.
fn load_file(path: &Path) -> Option<(String, File, Option<Scope>)> {
    let name = path.file_name()?.to_str()?;
    let unread = |error: anyhow::Error| {
        tracing::warn!(error = format!("{error:#}"), path = %path.display(), "failed to load index file");
    };
    if let Some(encoded) = name.strip_suffix(NAMED_FILE) {
        let Some(index) = decode_index(encoded) else {
            tracing::warn!(path = %path.display(), "invalid index filename, skipping");
            return None;
        };
        let read = disk_format::read_scope::<Scope>(path).fx::<Read<Entry>>();
        return Some((index, File::Named, read.map_err(unread).ok()));
    }
    let number: u64 = name.strip_suffix(NUMBERED_FILE)?.parse().ok()?;
    match disk_format::read_scope::<(String, Scope)>(path).fx::<Read<Entry>>() {
        Ok((index, scope)) => Some((index, File::Numbered(number), Some(scope))),
        Err(error) => {
            unread(error);
            None
        }
    }
}

fn load_store_from_dir(dir: &Path) -> (HashMap<String, Scope>, Taken) {
    let mut store = HashMap::new();
    let mut taken = Taken::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::info!(error = ?err, "storage directory not found, starting empty");
            return (store, taken);
        }
    };
    let mut paths: HashMap<String, PathBuf> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some((index, file, scope)) = load_file(&path) else {
            continue;
        };
        // Two files of one scope: the older one was removed or replaced, and a power cut undid
        // that. It is set aside, so that it does not come back when the scope is deleted.
        if let Some(other) = paths.get(&index) {
            let is_newer = modified(&path) > modified(other);
            let old = if is_newer {
                other.clone()
            } else {
                path.clone()
            };
            set_aside(&old);
            if !is_newer {
                continue;
            }
            taken.remove(&index);
            store.remove(&index);
        }
        taken.add(&index, &file);
        if let Some(scope) = scope {
            store.insert(index.clone(), scope);
        }
        paths.insert(index, path);
    }
    // A name that was encoded in another way than ours, such as `%61.bin`, gets ours.
    for (index, path) in paths {
        if let Some(file) = taken.of(&index) {
            let ours = dir.join(file_name(&index, file));
            if path != ours
                && let Err(error) = std::fs::rename(&path, &ours).fx::<Write<Entry>>()
            {
                tracing::warn!(%error, path = %path.display(), "failed to rename a scope file");
            }
        }
    }
    (store, taken)
}

fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path)
        .and_then(|data| data.modified())
        .ok()
}

fn set_aside(path: &Path) {
    let mut aside = path.as_os_str().to_owned();
    aside.push(".replaced");
    match std::fs::rename(path, &aside).fx::<Write<Entry>>() {
        Ok(()) => {
            tracing::warn!(path = %path.display(), "an older file of the same scope, set aside")
        }
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "failed to set an older scope file aside");
        }
    }
}

/// The last place this store gave, as its files keep it; 0 when they don't.
fn load_order(dir: &Path) -> u64 {
    match std::fs::read_to_string(dir.join(ORDER_FILE)).fx::<Read<Entry>>() {
        Ok(text) => text.trim().parse().unwrap_or_else(|_| {
            tracing::warn!(path = %dir.join(ORDER_FILE).display(), "the last place is not a number, starting from the clock");
            0
        }),
        Err(err) if err.kind() == ErrorKind::NotFound => 0,
        Err(err) => {
            tracing::warn!(error = %err, "failed to read the last place, starting from the clock");
            0
        }
    }
}

/// A temporary file, written whole but not yet in the place of the last good
/// one. Between the two it is synced: the filesystem may put the rename on the
/// disk before the bytes, and a power cut would then leave a file empty or torn.
struct Temp {
    file: Arc<std::fs::File>,
    temp_path: PathBuf,
    path: PathBuf,
}

impl Temp {
    /// Puts it in the place of the last good file.
    fn publish(self) -> std::io::Result<()> {
        drop(self.file);
        std::fs::rename(&self.temp_path, self.path)
            .fx::<Write<Entry>>()
            .inspect_err(|_| discard(&self.temp_path))
    }

    /// Puts it in its place unless its sync failed. `None`: nobody waited for
    /// that, and it is written all the same.
    fn publish_synced(self, synced: Option<std::io::Result<()>>) -> std::io::Result<()> {
        match synced {
            Some(Err(error)) => {
                self.discard();
                Err(error)
            }
            _ => self.publish(),
        }
    }

    fn discard(self) {
        drop(self.file);
        discard(&self.temp_path);
    }

    fn to_sync(&self) -> ToSync {
        (Arc::clone(&self.file), self.temp_path.clone())
    }
}

/// Writes the last place given to its temporary file, next to the scopes'.
fn write_order(dir: &Path, last: u64) -> std::io::Result<Temp> {
    let temp_path = dir.join(format!("{ORDER_FILE}{TEMP_FILE}"));
    let write = || -> std::io::Result<std::fs::File> {
        std::fs::create_dir_all(dir)?;
        let file = std::fs::File::create(&temp_path)?;
        std::io::Write::write_all(&mut &file, format!("{last}\n").as_bytes())?;
        Ok(file)
    };
    let file = write()
        .fx::<Write<Entry>>()
        .inspect_err(|_| discard(&temp_path))?;
    Ok(Temp {
        file: Arc::new(file),
        temp_path,
        path: dir.join(ORDER_FILE),
    })
}

/// A scope's temporary file.
struct Pending {
    json_len: usize,
    temp: Temp,
}

/// Removes the temporary file of a scope that could not be written.
fn discard(temp_path: &Path) {
    match std::fs::remove_file(temp_path).fx::<Delete<Entry>>() {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(error = %err, path = %temp_path.display(), "failed to remove temporary scope file");
        }
    }
}

/// Writes `value` to the scope's temporary file. Neither a failure nor a kill
/// touches the last good file; the temporary one is removed on failure.
fn write_temp_file(dir: &Path, index: &str, file: File, value: &Scope) -> anyhow::Result<Pending> {
    std::fs::create_dir_all(dir).fx::<Write<Entry>>()?;
    let file_name = file_name(index, file);
    let path = dir.join(&file_name);
    let temp_path = dir.join(file_name + TEMP_FILE);
    let json = match file {
        File::Named => serde_json::to_string(value)?,
        File::Numbered(_) => serde_json::to_string(&(index, value))?,
    };
    let json_len = json.len();
    let write = || -> anyhow::Result<std::fs::File> {
        let mut buffered = std::io::BufWriter::new(std::fs::File::create(&temp_path)?);
        disk_format::write_scope(&mut buffered, json)?;
        // BufWriter::drop hides write failures: into_inner flushes and tells.
        Ok(buffered.into_inner()?)
    };
    let file = write()
        .fx::<Write<Entry>>()
        .inspect_err(|_| discard(&temp_path))
        .with_context(|| format!("failed to persist {json_len}-byte scope JSON"))?;
    Ok(Pending {
        json_len,
        temp: Temp {
            file: Arc::new(file),
            temp_path,
            path,
        },
    })
}

#[cfg(test)]
fn persist_index_to_disk(dir: &Path, index: &str, value: &Scope) -> anyhow::Result<()> {
    let pending = write_temp_file(dir, index, File::Named, value)?;
    pending.temp.publish().context("scope JSON")
}

/// When to stop waiting for the disk, once the worker is asked to stop.
type StopBy = Arc<std::sync::OnceLock<std::time::Instant>>;

fn is_past(stop_by: &StopBy) -> bool {
    stop_by
        .get()
        .is_some_and(|at| std::time::Instant::now() >= *at)
}

/// An open file, and the path it was opened at.
type ToSync = (Arc<std::fs::File>, PathBuf);

/// Syncs the files side by side, a thread for each of the batch: the filesystem
/// puts them all on the disk in about the time of one. `None` for a file that
/// was not synced when `stop_by` passed; its thread is left waiting. The caller
/// never syncs one itself, which nothing could cut short: with fewer threads
/// than files the ones there are take the rest. With none it is a failure, and
/// no reason to lose the last good file; a stop goes on without the sync.
fn sync_files(files: Vec<ToSync>, stop_by: &StopBy) -> Vec<Option<std::io::Result<()>>> {
    let mut synced: Vec<_> = files.iter().map(|_| None).collect();
    if is_past(stop_by) {
        return synced;
    }
    let count = files.len();
    let left = Arc::new(std::sync::Mutex::new(files.into_iter().enumerate()));
    let (done, results) = std::sync::mpsc::channel();
    for thread in 0..count {
        let (left, done) = (Arc::clone(&left), done.clone());
        let next = move || {
            left.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .next()
        };
        let work = move || {
            while let Some((at, (file, path))) = next() {
                let _ = done.send((at, sync(&file, &path)));
            }
        };
        if let Err(error) = start_thread(work) {
            tracing::warn!(%error, "no more threads to sync the files of a save with");
            if thread == 0 && stop_by.get().is_none() {
                let failed =
                    || std::io::Error::other(format!("no thread to sync it with: {error}"));
                return (0..count).map(|_| Some(Err(failed()))).collect();
            }
            break;
        }
    }
    // The wait below ends with the last thread's sender.
    drop(done);
    while !is_past(stop_by) {
        // Looks up now and then: the stop may be asked for while this waits.
        match results.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok((at, result)) => synced[at] = Some(result),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    synced
}

fn start_thread(work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    #[cfg(test)]
    memory_tests::on_thread()?;
    std::thread::Builder::new()
        .name("state-sync".into())
        .spawn(work)
        .map(drop)
}

/// Waits until `file`, opened at `path`, is on stable storage.
fn sync(file: &std::fs::File, path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    memory_tests::on_sync(path)?;
    let _ = path;
    file.sync_all()
}

/// Waits until the names in `dir` (its last renames and removals) are on stable
/// storage, `stop_by` at most: `false` when it stopped waiting. Windows opens no
/// directory for this, and some filesystems refuse to sync one: there, nothing
/// more can be waited for.
fn sync_dir(dir: &Path, stop_by: &StopBy) -> anyhow::Result<bool> {
    #[cfg(unix)]
    {
        let synced = std::fs::File::open(dir)
            .map(|file| sync_files(vec![(Arc::new(file), dir.to_owned())], stop_by).remove(0));
        match synced {
            Ok(None) => return Ok(false),
            Ok(Some(Err(err))) | Err(err)
                if !matches!(err.kind(), ErrorKind::InvalidInput | ErrorKind::Unsupported) =>
            {
                return Err(err).with_context(|| format!("failed to sync {}", dir.display()));
            }
            _ => {}
        }
    }
    #[cfg(not(unix))]
    let _ = (dir, stop_by);
    Ok(true)
}

fn remove_scope_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path).fx::<Delete<Entry>>() {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

pub struct KvStore {
    store: Store,
    /// Moves only with `store` locked.
    order: Arc<Order>,
    /// The last place on the disk.
    kept_order: Arc<AtomicU64>,
    order_retry: Arc<Retry>,
    names: Arc<Names>,
    file_store_dir: Option<PathBuf>,
    /// Moves only with `flush_lock` held.
    taken: Arc<std::sync::Mutex<Taken>>,
    owed: Arc<Owed>,
    /// Stop signal for the current save-loop instance. Replaced (and the prior
    /// loop signalled to exit) when `save_interval_ms` is hot-reconfigured via
    /// [`KvStore::reconfigure`]. `None` for in-memory stores, which run
    /// no save loop.
    save_loop_stop: Arc<std::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    /// Held while a batch of scopes is written. A scope leaves the dirty map
    /// before its write starts, so without it the shutdown flush can find the
    /// map already empty while the save loop's write is still in flight — and
    /// process exit then cancels that write, losing precisely the update this
    /// store is here to keep. Taken per batch, and handed out in order: a
    /// durable flush waits for the batch in flight, not for all the save loop
    /// has left.
    flush_lock: Arc<tokio::sync::Mutex<()>>,
    /// Set when the worker stops, for the flush in flight too.
    stop_by: StopBy,
    /// Retry schedule of scopes whose last disk operation failed. The save
    /// loop skips a scope until its next attempt is due; the shutdown flush
    /// retries every scope regardless. `order_retry` and `names` have theirs.
    backoff: Backoff,
    /// The boot-configured save cadence (ms, already floored). A reconfigure
    /// that clears `save_interval_ms` reverts to this rather than to the global
    /// default, so clearing the runtime knob restores the adapter's configured
    /// cadence instead of silently dropping to 5000.
    default_interval: u64,
}

/// Writes the dirty scopes to disk, for the save loop, the durable writes and
/// the stop alike.
#[derive(Clone)]
struct DiskWriter {
    dir: PathBuf,
    store: Store,
    order: Arc<Order>,
    kept_order: Arc<AtomicU64>,
    order_retry: Arc<Retry>,
    names: Arc<Names>,
    taken: Arc<std::sync::Mutex<Taken>>,
    owed: Arc<Owed>,
    flush_lock: Arc<tokio::sync::Mutex<()>>,
    stop_by: StopBy,
    backoff: Backoff,
}

impl DiskWriter {
    /// Write the scopes that are dirty now to disk, batch by batch. Failed
    /// entries are re-marked dirty so a later flush retries them, and the count
    /// of failures comes back as an error so the shutdown path can report that
    /// the final persistence attempt did not fully succeed. What failed (a
    /// scope, the last place given, the sync of the directory) is retried with
    /// an exponential backoff unless `force` is set (the shutdown flush). Two at
    /// once share the work.
    async fn flush_dirty(&self, force: bool) -> anyhow::Result<()> {
        // Taken before looking: shutdown must still wait for a write in flight,
        // whose scope has already left the dirty map.
        let mut first = Some(Arc::clone(&self.flush_lock).lock_owned().await);
        // Empty ticks need neither Arc clones nor a blocking task.
        let owed: Vec<String> = self.owed.lock().iter().cloned().collect();
        if owed.is_empty() && !self.is_order_due(force) && !self.are_names_due(force) {
            return Ok(());
        }
        let mut left = owed.into_iter();
        let mut total = Flushed::default();
        let names = loop {
            let guard = match first.take() {
                Some(guard) => guard,
                None => Arc::clone(&self.flush_lock).lock_owned().await,
            };
            let writer = self.clone();
            // The lock moves into the blocking task BEFORE it takes the dirty
            // intents. Aborting this future cannot let another flush overtake
            // the writer or let shutdown return while a previous write still
            // owns the temp files.
            let (rest, written, names) = tokio::task::spawn_blocking(move || {
                let _guard = guard;
                let written = writer.flush_batch(&mut left, force);
                // Once for all the batches, after the last rename.
                let names = (left.len() == 0).then(|| {
                    if writer.are_names_due(force) {
                        writer.sync_names()
                    } else {
                        Ok(true)
                    }
                });
                (left, written, names)
            })
            .await?;
            left = rest;
            total.failed += written.failed;
            total.unsynced += written.unsynced;
            total.order_failed |= written.order_failed;
            if let Some(names) = names {
                break names;
            }
        };
        if total.unsynced > 0 || matches!(names, Ok(false)) {
            tracing::warn!(
                scopes = total.unsynced,
                "the disk is too slow for this stop: it was not waited for, and a power cut now may lose what was saved"
            );
        }
        let names = names.map(drop);
        if total.failed > 0 {
            anyhow::bail!(
                "{} scope(s) failed to persist and were requeued",
                total.failed
            );
        }
        if total.order_failed {
            anyhow::bail!("the last place given was not kept, and a later save tries again");
        }
        names
    }

    /// Whether a place was given that the disk does not have.
    fn is_order_ahead(&self) -> bool {
        self.order.last() > self.kept_order.load(Ordering::Acquire)
    }

    fn is_order_due(&self, force: bool) -> bool {
        self.is_order_ahead() && (force || self.order_retry.is_due())
    }

    fn are_names_due(&self, force: bool) -> bool {
        self.names.are_owed() && (force || self.names.retry.is_due())
    }

    /// Write the next scopes of `indexes`, as many as make a batch. The caller
    /// holds `flush_lock`.
    ///
    /// The scopes are written one at a time, so only one is in memory as JSON;
    /// then synced side by side, and the last place given with them; then each
    /// takes the place of its old file.
    fn flush_batch(&self, indexes: &mut impl Iterator<Item = String>, force: bool) -> Flushed {
        let mut flushed = Flushed::default();
        let mut disk = Save {
            writer: self,
            force,
            said: None,
        };
        let mut pending = Vec::new();
        let mut bytes = 0;
        for index in indexes.take(BATCH_SCOPES) {
            let file = files::begin(&mut disk, index.as_str());
            match (file, disk.said()) {
                (Some(file), _) => {
                    bytes += file.json_len;
                    pending.push((index, file));
                }
                (None, Some(said)) => flushed.failed += self.settle(&index, said),
                // Not owed any more, for another flush wrote it first, or not due yet.
                (None, None) => {}
            }
            if bytes >= BATCH_BYTES {
                break;
            }
        }
        // Read after the scopes and put in its place before them, so it is past
        // every change they hold: a store started again after its clock went
        // back goes on after it.
        let order = self.is_order_due(force).then(|| {
            let last = self.order.last();
            (last, write_order(&self.dir, last))
        });
        let renames = order.is_some() || !pending.is_empty();
        let mut to_sync: Vec<_> = (pending.iter().map(|(_, file)| file.temp.to_sync())).collect();
        if let Some((_, Ok(order))) = &order {
            to_sync.push(order.to_sync());
        }
        let mut synced = sync_files(to_sync, &self.stop_by).into_iter();
        let scopes: Vec<_> = synced.by_ref().take(pending.len()).collect();
        if let Some((last, written)) = order {
            let synced = synced.next().flatten();
            let confirmed = synced.is_some();
            match written.and_then(|order| order.publish_synced(synced)) {
                Ok(()) if confirmed => {
                    self.kept_order.fetch_max(last, Ordering::AcqRel);
                    self.order_retry.went_well();
                }
                // Still owed, as the scopes are.
                Ok(()) => {}
                Err(error) => {
                    let delay = self.order_retry.failed();
                    tracing::warn!(
                        error = format!("{error:#}"),
                        retry_in_secs = delay.as_secs(),
                        "failed to keep the last place given"
                    );
                    flushed.order_failed = true;
                }
            }
        }
        for ((index, file), synced) in pending.into_iter().zip(scopes) {
            let (synced, failed) = match synced {
                Some(Ok(())) => (Synced::Yes, None),
                Some(Err(error)) => (Synced::Failed, Some(error)),
                None => (Synced::Unknown, None),
            };
            let len = file.json_len;
            let there = files::end(&mut disk, index.as_str(), file, synced);
            if there && synced == Synced::Unknown {
                flushed.unsynced += 1;
            }
            let said = match failed {
                Some(error) => Err(error.into()),
                None => disk.said().unwrap_or(Ok(())),
            };
            let said = said.with_context(|| format!("failed to persist {len}-byte scope JSON"));
            flushed.failed += self.settle(&index, said);
        }
        self.names.moved.fetch_add(renames.into(), Ordering::AcqRel);
        flushed
    }

    /// [`sync_dir`], owed until it goes well.
    fn sync_names(&self) -> anyhow::Result<bool> {
        // Read before: a rename made meanwhile may not be in this sync.
        let moved = self.names.moved.load(Ordering::Acquire);
        let synced = sync_dir(&self.dir, &self.stop_by).inspect_err(|error| {
            let delay = self.names.retry.failed();
            tracing::error!(
                error = format!("{error:#}"),
                retry_in_secs = delay.as_secs(),
                "a power cut may undo the last saves"
            );
        })?;
        if synced {
            self.names.synced.fetch_max(moved, Ordering::AcqRel);
            self.names.retry.went_well();
        }
        Ok(synced)
    }

    /// Records how writing a scope went, and returns how many failed: 0 or 1.
    fn settle(&self, index: &str, result: anyhow::Result<()>) -> usize {
        let Err(error) = result else {
            lock_backoff(&self.backoff).remove(index);
            return 0;
        };
        let (failures, delay) = {
            let mut retries = lock_backoff(&self.backoff);
            let (retry, delay) = RetryBackoff::after(retries.get(index).copied());
            retries.insert(index.to_owned(), retry);
            (retry.failures, delay)
        };
        tracing::error!(
            error = format!("{error:#}"),
            index = %index,
            failures,
            retry_in_secs = delay.as_secs(),
            "failed to persist index"
        );
        1
    }
}

/// One save, for `decide::files`.
struct Save<'a> {
    writer: &'a DiskWriter,
    force: bool,
    /// How the last scope went, when it was its turn.
    said: Option<anyhow::Result<()>>,
}

impl Save<'_> {
    fn said(&mut self) -> Option<anyhow::Result<()>> {
        self.said.take()
    }

    fn taken(&self) -> std::sync::MutexGuard<'_, Taken> {
        (self.writer.taken.lock()).unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Disk<str, Scope, Pending> for Save<'_> {
    /// One whose retry is not due yet stays owed.
    fn take_owed(&mut self, scope: &str) -> bool {
        if !self.force {
            let waiting = lock_backoff(&self.writer.backoff)
                .get(scope)
                .is_some_and(|retry| !retry.is_due());
            if waiting {
                return false;
            }
        }
        let was_owed = self.writer.owed.lock().remove(scope);
        self.said = was_owed.then_some(Ok(()));
        was_owed
    }

    fn owe(&mut self, scope: &str) {
        self.writer.owed.lock().insert(scope.to_owned());
    }

    fn now(&mut self, scope: &str) -> Option<Scope> {
        // Drops the read lock before anything is serialized or touches the disk.
        let entries = self.writer.store.blocking_read().get(scope).cloned();
        entries.filter(|entries| !entries.is_empty())
    }

    fn write(&mut self, scope: &str, entries: Scope) -> Option<Pending> {
        let file = files::file_of(&mut *self.taken(), scope);
        write_temp_file(&self.writer.dir, scope, file, &entries)
            .map_err(|error| self.said = Some(Err(error)))
            .ok()
    }

    fn publish(&mut self, _scope: &str, file: Pending) -> bool {
        let published = file.temp.publish();
        let is_there = published.is_ok();
        self.said = Some(published.map_err(Into::into));
        is_there
    }

    fn abandon(&mut self, file: Pending) {
        file.temp.discard();
    }

    fn erase(&mut self, scope: &str) -> bool {
        let Some(file) = self.taken().of(scope) else {
            return true;
        };
        let removed = remove_scope_file(&self.writer.dir.join(file_name(scope, file)));
        self.writer.names.moved.fetch_add(1, Ordering::AcqRel);
        let is_gone = removed.is_ok();
        if is_gone {
            self.taken().remove(scope);
        }
        self.said = Some(removed.map_err(Into::into));
        is_gone
    }
}

impl Entries<str, Arc<Value>, usize> for Scope {
    fn find(&self, key: &str) -> Option<usize> {
        self.get_index_of(key)
    }
    fn held(&self, at: &usize) -> Option<&Arc<Value>> {
        self.get_index(*at).map(|(_, value)| value)
    }
    fn replace(&mut self, at: usize, value: Arc<Value>) -> Option<Arc<Value>> {
        self.get_index_mut(at)
            .map(|(_, held)| std::mem::replace(held, value))
    }
    fn add(&mut self, key: &str, value: Arc<Value>) {
        self.insert(key.to_owned(), value);
    }
    fn take(&mut self, at: usize) -> Option<Arc<Value>> {
        self.shift_remove_index(at).map(|(_, value)| value)
    }
    fn is_empty(&self) -> bool {
        IndexMap::is_empty(self)
    }
}

impl Values<Vec<Arc<Value>>> for Scope {
    fn values(&self) -> Vec<Arc<Value>> {
        IndexMap::values(self).cloned().collect()
    }
}

impl Scopes<str, Scope> for HashMap<String, Scope> {
    fn scope(&self, name: &str) -> Option<&Scope> {
        self.get(name)
    }
    fn scope_mut(&mut self, name: &str) -> Option<&mut Scope> {
        self.get_mut(name)
    }
    fn open(&mut self, name: &str, entries: Scope) {
        self.insert(name.to_owned(), entries);
    }
    fn close(&mut self, name: &str) {
        self.remove(name);
    }
}

/// The step of a private namespace: a swap whose `None` takes the entry.
struct PrivateSwap<'a> {
    expected: Option<&'a Value>,
    value: Option<Arc<Value>>,
}

/// What it finds is what is there, when that stays.
impl Step<Arc<Value>, Option<Arc<Value>>> for PrivateSwap<'_> {
    fn next(self, held: Option<&Arc<Value>>) -> (Next<Arc<Value>>, Option<Arc<Value>>) {
        // A stored `null` counts as absent, so a deleted-and-rewritten key behaves the same as a
        // never-written one.
        if !crate::adapters::cas_matches(self.expected, held.map(Arc::as_ref)) {
            return (Next::Keep, held.cloned());
        }
        (self.value.map_or(Next::Take, Next::Put), None)
    }
}

impl KvStore {
    pub fn new(config: Option<Value>) -> Self {
        tracing::debug!("Initializing KvStore with config: {:?}", config);
        let store_method = config
            .clone()
            .and_then(|cfg| {
                cfg.get("store_method")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| "file_based".to_string());

        if store_method == "in_memory" {
            tracing::warn!(
                "DO NOT USE IN_MEMORY STORE_METHOD IN PRODUCTION - DATA WILL BE LOST ON SHUTDOWN"
            );
        }

        let configured_path = config
            .clone()
            .and_then(|cfg| {
                cfg.get("file_path")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| iii_worker_paths::default_path("data/state"));
        let file_path = iii_worker_paths::resolve_path(configured_path);

        let interval = config
            .clone()
            .and_then(|cfg| cfg.get("save_interval_ms").and_then(|v| v.as_u64()))
            .filter(|&n| n > 0)
            .unwrap_or(DEFAULT_SAVE_INTERVAL_MS)
            .max(MIN_SAVE_INTERVAL_MS);

        let file_store_dir = match store_method.as_str() {
            "file_based" => {
                let dir = file_path;
                if let Err(err) = std::fs::create_dir_all(&dir).fx::<Write<Entry>>() {
                    tracing::error!(error = ?err, path = %dir.display(), "failed to create storage directory");
                }
                Some(dir)
            }
            "in_memory" => None,
            other => {
                tracing::warn!(store_method = %other, "Unknown store_method, defaulting to in_memory");
                None
            }
        };

        let (data_from_disk, taken) = match &file_store_dir {
            Some(dir) => load_store_from_dir(dir),
            None => Default::default(),
        };
        let last_order = file_store_dir.as_deref().map_or(0, load_order);
        let store = Arc::new(RwLock::new(data_from_disk));

        let kv = Self {
            store,
            order: Arc::new(Order::after(last_order)),
            kept_order: Arc::new(AtomicU64::new(last_order)),
            order_retry: Arc::default(),
            names: Arc::default(),
            file_store_dir,
            taken: Arc::new(std::sync::Mutex::new(taken)),
            owed: Arc::default(),
            save_loop_stop: Arc::new(std::sync::Mutex::new(None)),
            flush_lock: Arc::new(tokio::sync::Mutex::new(())),
            stop_by: StopBy::default(),
            backoff: Arc::default(),
            default_interval: interval,
        };

        // File-backed stores run a background save loop; in-memory stores have
        // nothing to persist. `spawn_save_loop` is a no-op when not file-backed.
        kv.spawn_save_loop(interval);

        kv
    }

    /// What writes this store to disk. `None` for in-memory stores.
    fn writer(&self) -> Option<DiskWriter> {
        Some(DiskWriter {
            dir: self.file_store_dir.clone()?,
            store: Arc::clone(&self.store),
            order: Arc::clone(&self.order),
            kept_order: Arc::clone(&self.kept_order),
            order_retry: Arc::clone(&self.order_retry),
            names: Arc::clone(&self.names),
            taken: Arc::clone(&self.taken),
            owed: Arc::clone(&self.owed),
            flush_lock: Arc::clone(&self.flush_lock),
            stop_by: Arc::clone(&self.stop_by),
            backoff: Arc::clone(&self.backoff),
        })
    }

    /// (Re)start the background save loop at `interval_ms`, signalling any prior
    /// instance to exit so only the newest cadence persists. No-op for
    /// in-memory stores. Called once from `new` and again from `reconfigure`.
    fn spawn_save_loop(&self, interval_ms: u64) {
        let Some(writer) = self.writer() else {
            return;
        };

        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        if let Some(previous) = self
            .save_loop_stop
            .lock()
            .expect("save_loop_stop mutex poisoned")
            .replace(stop_tx)
        {
            let _ = previous.send(true);
        }

        tokio::spawn(Self::save_loop(writer, interval_ms, stop_rx));
    }

    /// Hot-reconfigure the store. Currently honors `save_interval_ms`: when the
    /// store is file-backed, respawn the save loop at the new cadence. A clear /
    /// invalid value reverts to the boot-configured cadence (`default_interval`),
    /// and any value is floored to `MIN_SAVE_INTERVAL_MS`. No-op for in-memory
    /// stores.
    pub fn reconfigure(&self, config: &Value) {
        if self.file_store_dir.is_none() {
            return;
        }
        let interval = config
            .get("save_interval_ms")
            .and_then(|v| v.as_u64())
            .filter(|&n| n > 0)
            .unwrap_or(self.default_interval)
            .max(MIN_SAVE_INTERVAL_MS);
        tracing::info!(
            save_interval_ms = interval,
            "[KvStore] respawning save loop at new cadence"
        );
        self.spawn_save_loop(interval);
    }

    async fn save_loop(
        writer: DiskWriter,
        polling_interval: u64,
        mut stop_rx: tokio::sync::watch::Receiver<bool>,
    ) {
        let mut interval =
            tokio::time::interval(std::time::Duration::from_millis(polling_interval));
        loop {
            tokio::select! {
                changed = stop_rx.changed() => {
                    // Sender dropped (Err) or signalled `true` → this instance
                    // was replaced by a reconfigure (or the store was dropped).
                    // Exit so only the newest loop persists.
                    if changed.is_err() || *stop_rx.borrow() {
                        tracing::debug!("[KvStore] save loop stopped");
                        break;
                    }
                }
                _ = interval.tick() => {
                    // Every failure is already logged and requeued per scope;
                    // the aggregate is only actionable on the shutdown path.
                    let _ = writer.flush_dirty(false).await;
                    // The interval is the rest between two saves: one that
                    // outlasts it is not followed by the ticks it missed.
                    interval.reset();
                }
            }
        }
    }

    /// Flush pending dirty scopes to disk immediately. No-op for in-memory
    /// stores.
    pub async fn flush(&self) -> anyhow::Result<()> {
        match self.writer() {
            Some(writer) => writer.flush_dirty(true).await,
            None => Ok(()),
        }
    }

    /// The flush of a worker that is stopping, so a stop right after a write
    /// doesn't lose the last save window. It waits for the disk for
    /// [`STOP_SYNC_LIMIT`] at most, the save in flight included.
    pub async fn flush_to_stop(&self) -> anyhow::Result<()> {
        self.stop_by
            .get_or_init(|| std::time::Instant::now() + STOP_SYNC_LIMIT);
        self.flush().await
    }

    /// What `index` holds survives a power cut once this returns: its file is
    /// synced, by this flush or by the one that wrote it before, and so is the
    /// directory that names it. The other dirty scopes are left to the save
    /// loop, and a failure to write one of them is not this caller's.
    /// No-op for in-memory stores.
    pub async fn flush_durable(&self, index: &str) -> anyhow::Result<()> {
        let Some(writer) = self.writer() else {
            return Ok(());
        };
        let guard = Arc::clone(&self.flush_lock).lock_owned().await;
        let index = index.to_owned();
        tokio::task::spawn_blocking(move || {
            let written = writer.flush_batch(&mut std::iter::once(index), true);
            drop(guard);
            // Not for the last place given: that is in the log, and owed by the
            // next save.
            if written.failed + written.unsynced > 0 {
                anyhow::bail!("the scope is not on the disk: {written:?}");
            }
            // Also with nothing written: a save under way may owe the name.
            if !writer.sync_names()? {
                anyhow::bail!("the disk did not say that the scope is on it");
            }
            Ok(())
        })
        .await?
    }

    /// An in-memory store keeps nothing past the process.
    pub fn is_volatile(&self) -> bool {
        self.file_store_dir.is_none()
    }

    /// Does `step` to one entry. The read, the decision and the write are under ONE lock. A caller
    /// doing `get` then `set` cannot tell "nobody touched it" from "two of us read the same value
    /// and both wrote", which is how two concurrent consumers of the same counter each believe
    /// they claimed slot N.
    ///
    /// Nothing waits between the step and the note that the disk is owed its scope, so a call that
    /// is dropped halfway cannot leave a change that is never saved.
    pub async fn step<A>(
        &self,
        scope: &str,
        key: &str,
        step: impl Step<Arc<Value>, A>,
    ) -> Done<Arc<Value>, A> {
        let mut store = self.store.write().await;
        let mut done = kept::step(&mut *store, scope, key, step);
        if done.stepped {
            done.order = Some(self.order.of_change(clock()));
        }
        if done.changed {
            self.owe(scope);
        }
        done
    }

    /// Queue a scope for the save loop, when there is one. The caller holds the store.
    fn owe(&self, scope: &str) {
        if self.file_store_dir.is_some() {
            self.owed.lock().insert(scope.to_owned());
        }
    }

    /// Return the selected immutable version; callers serialize or inspect it
    /// directly instead of deep-cloning before the JSON response is built.
    pub async fn get(&self, scope: &str, key: &str) -> Option<Arc<Value>> {
        kept::get(&*self.store.read().await, scope, key)
    }

    /// Remove the keys of a scope that hold `null`, under one lock.
    pub async fn remove_nulls(&self, index: &str) -> usize {
        let mut store = self.store.write().await;
        let Some(scope) = store.get_mut(index) else {
            return 0;
        };
        let before = scope.len();
        scope.retain(|_, value| !value.is_null());
        let removed = before - scope.len();
        if scope.is_empty() {
            store.remove(index);
        }
        if removed > 0 {
            self.owe(index);
        }
        removed
    }

    /// Swap `key` from `expected` to `value`; `None` removes it.
    /// Returns the observed old value on success, or the current value when the
    /// expectation missed.
    pub async fn compare_and_set(
        &self,
        scope: &str,
        key: &str,
        expected: Option<&Value>,
        value: Option<Value>,
    ) -> CompareAndSetOutcome {
        let swap = PrivateSwap {
            expected,
            value: value.map(Arc::new),
        };
        let done = self.step(scope, key, swap).await;
        if done.stepped {
            CompareAndSetOutcome::Swapped {
                old_value: done.old.map(Arc::unwrap_or_clone),
                order: done.order,
            }
        } else {
            CompareAndSetOutcome::NotSwapped {
                current: done.seen.map_or(Value::Null, Arc::unwrap_or_clone),
            }
        }
    }

    /// The values of a scope, the oldest key first. They stay shared until serialization; no
    /// second owned-list path exists.
    pub async fn list(&self, scope: &str) -> Vec<Arc<Value>> {
        kept::values(&*self.store.read().await, scope)
    }

    pub async fn list_keys(&self, scope: &str) -> Vec<String> {
        let store = self.store.read().await;
        store
            .get(scope)
            .map_or(vec![], |entries| entries.keys().cloned().collect())
    }

    pub async fn list_groups(&self) -> Vec<String> {
        let store = self.store.read().await;
        store.keys().cloned().collect()
    }

    /// One page of a scope, in byte order of the keys. The lock is held only
    /// to pick the page; its values are measured from their shared versions.
    pub async fn entries(
        &self,
        index: &str,
        page: &EntriesPage,
    ) -> anyhow::Result<StateEntriesResult> {
        let (picked, mut more, total, order) = {
            let store = self.store.read().await;
            let order = self.order.of_read(clock());
            let scope = store.get(index);
            let Selection {
                picked,
                more,
                total,
            } = match &page.keys {
                Some(keys) => Selection {
                    total: scope.map_or(0, |scope| scope.len()),
                    ..page.select(keys.iter().filter_map(|key| {
                        let value = scope?.get(key)?;
                        Some((key.as_str(), value))
                    }))
                },
                None => page.select(
                    scope
                        .into_iter()
                        .flat_map(|scope| scope.iter().map(|(key, value)| (key.as_str(), value))),
                ),
            };
            let picked: Vec<(String, StateValue)> = picked
                .into_iter()
                .map(|(key, value)| (key.to_owned(), StateValue(Arc::clone(value))))
                .collect();
            (picked, more, total, order)
        };

        let mut budget = PageBudget::default();
        let mut entries = Vec::with_capacity(picked.len());
        for (key, value) in picked {
            let bytes = crate::json_budget::size_within(&value, usize::MAX)?.unwrap_or(usize::MAX);
            let (value, omitted_bytes) = match budget.fit(&key, bytes) {
                Fit::Send => (value, None),
                Fit::Omit => (StateValue::from(Value::Null), Some(bytes as u64)),
                Fit::Cut => {
                    more = true;
                    break;
                }
            };
            entries.push(StateEntry {
                key,
                value,
                omitted_bytes,
            });
        }
        Ok(StateEntriesResult {
            next_cursor: entries
                .last()
                .filter(|_| more)
                .map(|entry| entry.key.clone()),
            entries,
            total: total as u64,
            order: Some(order),
        })
    }

    pub async fn scopes(&self) -> Vec<StateScope> {
        let store = self.store.read().await;
        store
            .iter()
            .map(|(name, scope)| StateScope {
                name: name.clone(),
                keys: scope.len() as u64,
            })
            .collect()
    }
}

/// The steps by themselves, and their results as the replies have them.
#[cfg(test)]
impl KvStore {
    async fn set(&self, scope: String, key: String, value: Value) -> Said<StreamSetResult> {
        let value = Arc::new(value);
        let put = Put {
            value: value.clone(),
        };
        let done = self.step(&scope, &key, put).await;
        Said {
            result: StreamSetResult {
                old_value: done.old.map(Arc::unwrap_or_clone),
                new_value: Arc::unwrap_or_clone(value),
            },
            order: done.order,
        }
    }

    async fn update(
        &self,
        scope: String,
        key: String,
        ops: Vec<iii_helpers::stream::UpdateOp>,
    ) -> Said<StreamUpdateResult> {
        let edit = crate::update_ops::Ops(ops);
        let done = self.step(&scope, &key, Edited { edit }).await;
        let (new, errors) = done.seen;
        Said {
            result: StreamUpdateResult {
                old_value: done.old.map(Arc::unwrap_or_clone),
                new_value: Arc::unwrap_or_clone(new),
                errors,
            },
            order: done.order,
        }
    }

    async fn remove_shared(&self, scope: String, key: String) -> Said<Option<Arc<Value>>> {
        let done = self.step(&scope, &key, Take).await;
        Said {
            result: done.old,
            order: done.order,
        }
    }

    async fn delete(&self, scope: String, key: String) -> StreamDeleteResult {
        let old = self.remove_shared(scope, key).await.result;
        StreamDeleteResult {
            old_value: old.map(Arc::unwrap_or_clone),
        }
    }

    async fn create(&self, scope: String, key: String, value: Value) -> CompareAndSetOutcome {
        let swap = Swap {
            expected: None,
            value: Arc::new(value),
            create: true,
        };
        let done = self.step(&scope, &key, &swap).await;
        match done.seen {
            None => CompareAndSetOutcome::Swapped {
                old_value: None,
                order: done.order,
            },
            Some(current) => CompareAndSetOutcome::NotSwapped {
                current: Arc::unwrap_or_clone(current),
            },
        }
    }

    async fn barrier_arrive(
        &self,
        scope: String,
        key: String,
        cfg: &crate::barrier::BarrierConfig,
        event: &Value,
    ) -> Result<crate::barrier::Decision, String> {
        let arrival = crate::barrier::Arrival { cfg, event };
        self.step(&scope, &key, arrival).await.seen
    }
}

#[cfg(test)]
#[derive(Debug)]
struct Said<T> {
    result: T,
    order: Option<u64>,
}

#[cfg(test)]
impl<T> std::ops::Deref for Said<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.result
    }
}

/// The default store_method is file_based — tests that don't exercise
/// persistence pin in_memory so they never touch `./data/state`.
#[cfg(test)]
fn in_memory_store() -> KvStore {
    KvStore::new(Some(serde_json::json!({"store_method": "in_memory"})))
}

#[cfg(test)]
mod test {
    use super::*;

    fn temp_store_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kv_store_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Its clock went back an hour while it was stopped: as if the last place
    /// it gave were an hour ahead of the clock.
    #[tokio::test(flavor = "multi_thread")]
    async fn places_go_on_after_a_restart_whatever_the_clock_does() {
        let dir = temp_store_dir();
        let config = serde_json::json!({
            "store_method": "file_based",
            "file_path": dir.to_string_lossy(),
            "save_interval_ms": 60_000
        });
        let kv_store = KvStore::new(Some(config.clone()));
        let given = kv_store
            .set("s".into(), "k".into(), serde_json::json!(1))
            .await
            .order
            .unwrap();
        kv_store.flush().await.unwrap();
        let kept = std::fs::read_to_string(dir.join("last-order")).unwrap();
        assert_eq!(
            kept.trim().parse::<u64>().unwrap(),
            given,
            "kept with the scopes"
        );
        drop(kv_store);

        let ahead = given + 3_600_000_000;
        std::fs::write(dir.join("last-order"), format!("{ahead}\n")).unwrap();
        let again = KvStore::new(Some(config));
        let page = EntriesPage {
            after: None,
            prefix: None,
            keys: None,
            limit: 10,
            reverse: false,
        };
        let read = again.entries("s", &page).await.unwrap().order.unwrap();
        assert_eq!(read, ahead, "everything before it is in the page");
        let changed = again
            .set("s".into(), "k".into(), serde_json::json!(2))
            .await
            .order
            .unwrap();
        assert_eq!(changed, ahead + 1);
        assert_eq!(
            again.get("s", "k").await.as_deref(),
            Some(&serde_json::json!(2))
        );
        // The save loop's first tick can come late on a busy machine and write
        // while the folder is removed; once flushed, it has nothing to write.
        again.flush().await.unwrap();
        drop(again);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_file_based_load_set_delete() {
        let dir = temp_store_dir();
        let index = "test";
        let key = "test_group::item1";
        let data = serde_json::json!({"key": "value"});
        let index_data = IndexMap::from([(key.to_string(), Arc::new(data.clone()))]);
        let file_path = dir.join(index_file_name(index));

        persist_index_to_disk(&dir, index, &index_data).unwrap();

        let config = serde_json::json!({
            "store_method": "file_based",
            "file_path": dir.to_string_lossy(),
            "save_interval_ms": 5
        });
        let kv_store = KvStore::new(Some(config));

        let loaded = kv_store.get(index, key).await;
        assert_eq!(loaded.as_deref(), Some(&data));

        let updated = serde_json::json!({"key": "updated"});
        kv_store
            .set(index.to_string(), key.to_string(), updated.clone())
            .await;

        let timeout = std::time::Duration::from_secs(5);
        let start = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            let on_disk: IndexMap<String, Value> = disk_format::read_scope(&file_path).unwrap();
            if on_disk.get(key) == Some(&updated) {
                break;
            }
            assert!(
                start.elapsed() < timeout,
                "Timed out waiting for updated value to be persisted to disk"
            );
        }

        kv_store.delete(index.to_string(), key.to_string()).await;
        let start = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            if !file_path.exists() {
                break;
            }
            assert!(
                start.elapsed() < timeout,
                "Timed out waiting for file to be deleted from disk"
            );
        }

        // The save that removed it may still be writing the last place given.
        kv_store.flush().await.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A failing disk write has to reach the caller: `BootHandle::shutdown`
    /// logs a warning off this result, and it was unreachable while `flush`
    /// returned `()`. A directory sitting where the index file belongs makes
    /// the write fail without touching permissions.
    #[tokio::test(flavor = "multi_thread")]
    async fn flush_reports_failure_and_requeues_the_scope() {
        let dir = temp_store_dir();
        let index = "blocked";
        // Tokio intervals tick immediately, even with a long cadence. Keep
        // the periodic writer out of this explicit flush/requeue assertion.
        let store = super::memory_tests::manual_store(&dir);

        std::fs::create_dir_all(dir.join(index_file_name(index))).unwrap();
        store
            .set(index.to_string(), "k".to_string(), serde_json::json!(1))
            .await;

        assert!(
            store.flush().await.is_err(),
            "a failed persist must surface, not just log"
        );
        assert!(
            store.owed.lock().contains(index),
            "the failed scope stays dirty so a later flush retries it"
        );

        std::fs::remove_dir(dir.join(index_file_name(index))).unwrap();
        store.flush().await.unwrap();
        assert!(store.owed.lock().is_empty());
        assert!(dir.join(index_file_name(index)).is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_reconfigure_respawns_save_loop() {
        let dir = temp_store_dir();
        let index = "recfg";
        let key = "k1";
        let config = serde_json::json!({
            "store_method": "file_based",
            "file_path": dir.to_string_lossy(),
            "save_interval_ms": 1000
        });
        let kv_store = KvStore::new(Some(config));

        // Retune to a much faster cadence; the prior loop is signalled to exit
        // and a fresh one takes over. A stop sender must remain registered.
        kv_store.reconfigure(&serde_json::json!({ "save_interval_ms": 5 }));
        assert!(
            kv_store
                .save_loop_stop
                .lock()
                .expect("save_loop_stop mutex")
                .is_some()
        );

        let data = serde_json::json!({ "v": 1 });
        kv_store
            .set(index.to_string(), key.to_string(), data.clone())
            .await;

        // The respawned loop must still persist writes to disk.
        let file_path = dir.join(index_file_name(index));
        let timeout = std::time::Duration::from_secs(5);
        let start = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            if let Ok(on_disk) = disk_format::read_scope::<IndexMap<String, Value>>(&file_path)
                && on_disk.get(key) == Some(&data)
            {
                break;
            }
            assert!(
                start.elapsed() < timeout,
                "value not persisted after reconfigure respawn"
            );
        }

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_reconfigure_reverts_to_boot_interval_when_cleared() {
        let dir = temp_store_dir();
        let config = serde_json::json!({
            "store_method": "file_based",
            "file_path": dir.to_string_lossy(),
            "save_interval_ms": 250
        });
        let kv_store = KvStore::new(Some(config));
        assert_eq!(kv_store.default_interval, 250);

        // Clearing the knob reverts to the boot cadence (250), NOT the global
        // default; the loop stays alive.
        kv_store.reconfigure(&serde_json::json!({}));
        assert!(
            kv_store
                .save_loop_stop
                .lock()
                .expect("save_loop_stop mutex")
                .is_some()
        );
        assert_eq!(kv_store.default_interval, 250);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_boot_interval_is_floored() {
        let dir = temp_store_dir();
        // A sub-floor value (e.g. hand-edited adapter config bypassing the
        // schema) is clamped up so it cannot drive a tight save loop.
        let config = serde_json::json!({
            "store_method": "file_based",
            "file_path": dir.to_string_lossy(),
            "save_interval_ms": 1
        });
        let kv_store = KvStore::new(Some(config));
        assert_eq!(kv_store.default_interval, MIN_SAVE_INTERVAL_MS);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_reconfigure_in_memory_is_noop() {
        let kv_store = in_memory_store(); // in-memory: no save loop
        kv_store.reconfigure(&serde_json::json!({ "save_interval_ms": 100 }));
        assert!(
            kv_store
                .save_loop_stop
                .lock()
                .expect("save_loop_stop mutex")
                .is_none(),
            "in-memory store must not spawn a save loop"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_kv_store_invalid_store_method() {
        // when this happens it should default to in_memory
        let config = serde_json::json!({
            "store_method": "unknown_method"
        });
        let kv_store = KvStore::new(Some(config));
        assert!(kv_store.store.read().await.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn loads_a_directory_written_by_the_builtin_format() {
        // A file persisted with persist_index_to_disk IS the builtin's format
        // (same rkyv KeyStorage + percent-encoded name); a fresh store must load it.
        let dir = temp_store_dir();
        let data = IndexMap::from([(
            "user-1".to_string(),
            Arc::new(serde_json::json!({"name": "Alice"})),
        )]);
        persist_index_to_disk(&dir, "users", &data).unwrap();

        let store = KvStore::new(Some(serde_json::json!({
            "store_method": "file_based",
            "file_path": dir.to_string_lossy(),
        })));
        assert_eq!(
            store.get("users", "user-1").await,
            Some(Arc::new(serde_json::json!({"name": "Alice"})))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod barrier_tests {
    use super::*;
    use crate::barrier::{BarrierConfig, Decision, Expect};

    /// The property the barrier exists for: N producers finishing at the same
    /// moment must produce ONE completion, not N. A get-then-set from outside
    /// the store fails this — every racer reads "not yet complete" and every
    /// racer answers `allow`, so the downstream runs N times.
    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn concurrent_arrivals_complete_a_barrier_exactly_once() {
        const N: usize = 32;
        let store = Arc::new(in_memory_store());
        let cfg = Arc::new(BarrierConfig {
            id: "race".into(),
            expect: Expect::Count(N as u64),
            key_from: Some("/key".into()),
            carry: None,
        });

        let mut handles = Vec::new();
        for i in 0..N {
            let store = store.clone();
            let cfg = cfg.clone();
            handles.push(tokio::spawn(async move {
                let event = serde_json::json!({ "key": format!("w{i}") });
                store
                    .barrier_arrive("state_barrier".into(), cfg.id.clone(), &cfg, &event)
                    .await
                    .unwrap()
            }));
        }

        let mut allows = 0;
        for h in handles {
            if matches!(h.await.unwrap(), Decision::Allow { .. }) {
                allows += 1;
            }
        }
        assert_eq!(allows, 1, "exactly one arrival may complete the barrier");
    }

    /// Redelivery is the normal case with at-least-once delivery: the same
    /// arrival racing itself must still count once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn duplicate_arrivals_racing_do_not_over_count() {
        let store = Arc::new(in_memory_store());
        let cfg = Arc::new(BarrierConfig {
            id: "dupes".into(),
            expect: Expect::Count(2),
            key_from: Some("/key".into()),
            carry: None,
        });

        // Eight deliveries of the SAME single arrival: the barrier expects two
        // distinct producers, so none of these may complete it.
        let mut handles = Vec::new();
        for _ in 0..8 {
            let store = store.clone();
            let cfg = cfg.clone();
            handles.push(tokio::spawn(async move {
                let event = serde_json::json!({ "key": "only-one" });
                store
                    .barrier_arrive("state_barrier".into(), cfg.id.clone(), &cfg, &event)
                    .await
                    .unwrap()
            }));
        }
        for h in handles {
            assert!(
                matches!(h.await.unwrap(), Decision::Skip { .. }),
                "one producer delivered eight times is still one arrival"
            );
        }
    }
}

#[cfg(test)]
mod cas_tests {
    use super::*;
    use crate::adapters::CompareAndSetOutcome::{NotSwapped, Swapped};
    use serde_json::json;

    #[tokio::test]
    async fn a_key_is_created_once_and_a_null_is_one() {
        let store = in_memory_store();
        let create = |value| store.create("s".into(), "k".into(), value);
        assert!(matches!(
            create(Value::Null).await,
            Swapped {
                old_value: None,
                order: Some(_)
            }
        ));
        assert_eq!(
            create(json!(1)).await,
            NotSwapped {
                current: Value::Null
            }
        );
        // The set-if-absent form still takes it for absent.
        let set = store.compare_and_set("s", "k", None, Some(json!(2))).await;
        assert!(matches!(set, Swapped { .. }));
        assert_eq!(create(json!(3)).await, NotSwapped { current: json!(2) });
    }

    #[tokio::test]
    async fn a_swap_happens_only_when_the_expectation_holds() {
        let store = in_memory_store();
        // Absent → set-if-absent succeeds.
        assert!(matches!(
            store.compare_and_set("s", "k", None, Some(json!(1))).await,
            Swapped {
                old_value: None,
                ..
            }
        ));
        // Absent again → now occupied, so the same call reports what is there.
        assert_eq!(
            store.compare_and_set("s", "k", None, Some(json!(2))).await,
            NotSwapped { current: json!(1) }
        );
        // Correct expectation swaps.
        assert!(matches!(
            store
                .compare_and_set("s", "k", Some(&json!(1)), Some(json!(2)))
                .await,
            Swapped { old_value: Some(old), .. } if old == json!(1)
        ));
        // Stale expectation does not, and hands back the current value so the
        // caller can recompute instead of re-reading.
        assert_eq!(
            store
                .compare_and_set("s", "k", Some(&json!(1)), Some(json!(3)))
                .await,
            NotSwapped { current: json!(2) }
        );
        assert_eq!(store.get("s", "k").await.as_deref(), Some(&json!(2)));
    }

    #[tokio::test]
    async fn failed_or_ignored_atomic_operations_do_not_create_scopes() {
        let store = in_memory_store();
        assert_eq!(
            store
                .compare_and_set("phantom", "k", Some(&json!(1)), Some(json!(2)))
                .await,
            NotSwapped {
                current: Value::Null
            }
        );

        let cfg = crate::barrier::BarrierConfig {
            id: "invalid".into(),
            expect: crate::barrier::Expect::Count(0),
            key_from: None,
            carry: None,
        };
        assert!(
            store
                .barrier_arrive(
                    crate::barrier::BARRIER_SCOPE.into(),
                    cfg.id.clone(),
                    &cfg,
                    &json!({ "key": "a" }),
                )
                .await
                .is_err()
        );

        let cfg = crate::barrier::BarrierConfig {
            id: "ignored".into(),
            expect: crate::barrier::Expect::Keys(vec!["expected".into()]),
            key_from: None,
            carry: None,
        };
        assert!(matches!(
            store
                .barrier_arrive(
                    crate::barrier::BARRIER_SCOPE.into(),
                    cfg.id.clone(),
                    &cfg,
                    &json!({ "key": "unexpected" }),
                )
                .await,
            Ok(crate::barrier::Decision::Skip { .. })
        ));
        assert!(store.list_groups().await.is_empty());
    }

    /// The bug this exists for: N consumers claiming slots off one counter must
    /// produce N distinct slots. With `get` then `set` they collide — two read
    /// the same value, both write, and both believe they hold that slot.
    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn concurrent_claimers_each_get_a_distinct_slot() {
        const N: usize = 40;
        let store = Arc::new(in_memory_store());
        store
            .compare_and_set("claims", "counter", None, Some(json!(0)))
            .await;

        let mut handles = Vec::new();
        for _ in 0..N {
            let store = store.clone();
            handles.push(tokio::spawn(async move {
                // Retry until this claimer wins a slot — the loop a caller
                // writes on top of the primitive.
                loop {
                    let current = store
                        .get("claims", "counter")
                        .await
                        .unwrap_or_else(|| Arc::new(json!(0)));
                    let next = current.as_u64().unwrap_or(0) + 1;
                    if matches!(
                        store
                            .compare_and_set("claims", "counter",
                                Some(&current),
                                Some(json!(next)),
                            )
                            .await,
                        Swapped { .. }
                    ) {
                        return next;
                    }
                }
            }));
        }

        let mut slots = Vec::new();
        for h in handles {
            slots.push(h.await.unwrap());
        }
        slots.sort_unstable();
        let distinct: std::collections::HashSet<_> = slots.iter().collect();
        assert_eq!(distinct.len(), N, "every claimer must hold its own slot");
        assert_eq!(slots, (1..=N as u64).collect::<Vec<_>>());
        assert_eq!(
            store.get("claims", "counter").await.as_deref(),
            Some(&json!(N))
        );
    }

    #[tokio::test]
    async fn a_stored_null_counts_as_absent() {
        // A deleted-then-rewritten key must behave like a never-written one, or
        // set-if-absent would refuse forever after the first delete.
        let store = in_memory_store();
        store.set("s".into(), "k".into(), Value::Null).await;
        assert!(matches!(
            store
                .compare_and_set("s", "k", None, Some(json!("claimed")))
                .await,
            Swapped {
                old_value: Some(Value::Null),
                ..
            }
        ));
    }
}

#[cfg(test)]
#[path = "store_memory_tests.rs"]
mod memory_tests;
