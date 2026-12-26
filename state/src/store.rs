//! The key-value store abstraction and its scope/persistence semantics.

use std::{
    collections::HashMap,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use indexmap::IndexMap;

use crate::disk_format;
use crate::entries::{EntriesPage, Fit, PageBudget, Selection};
use crate::fx::Entry;
use crate::order::{Order, Ordered, clock};
use crate::structs::{StateEntriesResult, StateEntry, StateScope, StateValue};
use crate::update_ops::{apply_update_ops, check_stored};
use anyhow::Context as _;
#[cfg(test)]
use iii_helpers::stream::StreamDeleteResult;
use iii_helpers::stream::{StreamSetResult, StreamUpdateResult, UpdateOp};
use iii_sdk::fx::{Delete, Fx, Read, Write};
use serde_json::Value;
use tokio::sync::RwLock;

const KEY_FILE_EXTENSION: &str = "bin";
/// What a scope is written to first, before it takes the place of its file.
const TEMP_FILE_EXTENSION: &str = "tmp";
/// The longest name the usual filesystems give a file, in bytes.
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

#[derive(Clone, Copy, Debug)]
enum DirtyOp {
    Upsert,
    Delete,
}

fn encode_index(index: &str) -> String {
    let mut out = String::with_capacity(index.len());
    for byte in index.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

fn decode_index(encoded: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut iter = encoded.as_bytes().iter().copied();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let high = iter.next()?;
            let low = iter.next()?;
            let high = (high as char).to_digit(16)? as u8;
            let low = (low as char).to_digit(16)? as u8;
            bytes.push((high << 4) | low);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

fn index_file_name(index: &str) -> String {
    format!("{}.{}", encode_index(index), KEY_FILE_EXTENSION)
}

fn index_from_path(path: &Path) -> Option<String> {
    let file_name = path.file_name()?.to_string_lossy();
    let file_name = file_name.strip_suffix(&format!(".{}", KEY_FILE_EXTENSION))?;
    decode_index(file_name)
}

fn load_store_from_dir(dir: &Path) -> HashMap<String, Scope> {
    let mut store = HashMap::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::info!(error = ?err, "storage directory not found, starting empty");
            return store;
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        // Not `extension()`: `.bin`, the file of the scope "", has none.
        let name = entry.file_name();
        if !name.to_string_lossy().ends_with(&index_file_name("")) {
            continue;
        }
        let index = match index_from_path(&path) {
            Some(index) => index,
            None => {
                tracing::warn!(path = %path.display(), "invalid index filename, skipping");
                continue;
            }
        };
        let value = match disk_format::read_scope::<Scope>(&path).fx::<Read<Entry>>() {
            Ok(value) => value,
            Err(err) => {
                tracing::warn!(error = format!("{err:#}"), path = %path.display(), "failed to load index file");
                continue;
            }
        };
        store.insert(index, value);
    }

    store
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
                discard(&self.temp_path);
                Err(error)
            }
            _ => self.publish(),
        }
    }

    fn to_sync(&self) -> ToSync {
        (Arc::clone(&self.file), self.temp_path.clone())
    }
}

/// Writes the last place given to its temporary file, next to the scopes'.
fn write_order(dir: &Path, last: u64) -> std::io::Result<Temp> {
    let temp_path = dir.join(format!("{ORDER_FILE}.tmp"));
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
    index: String,
    op: DirtyOp,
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
fn write_temp_file(dir: &Path, index: &str, op: DirtyOp, value: &Scope) -> anyhow::Result<Pending> {
    std::fs::create_dir_all(dir).fx::<Write<Entry>>()?;
    let file_name = index_file_name(index);
    let path = dir.join(&file_name);
    let temp_path = dir.join(format!("{file_name}.{TEMP_FILE_EXTENSION}"));
    let json = serde_json::to_string(value)?;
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
        index: index.to_owned(),
        op,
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
    let pending = write_temp_file(dir, index, DirtyOp::Upsert, value)?;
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

fn delete_index_from_disk(dir: &Path, index: &str) -> anyhow::Result<()> {
    let path = dir.join(index_file_name(index));
    match std::fs::remove_file(&path).fx::<Delete<Entry>>() {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

/// Re-mark a scope dirty after a failed disk operation — but never on top of
/// a NEWER one. The scope left the dirty map before the write started, so a
/// concurrent `set`/`delete` may have queued fresh intent for it meanwhile;
/// overwriting that would persist the stale intent instead (a failed delete
/// landing on a fresh upsert deletes live data on the next flush).
fn requeue(dirty: &Arc<RwLock<HashMap<String, DirtyOp>>>, index: String, op: DirtyOp) {
    dirty.blocking_write().entry(index).or_insert(op);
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
    dirty: Arc<RwLock<HashMap<String, DirtyOp>>>,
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
    dirty: Arc<RwLock<HashMap<String, DirtyOp>>>,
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
        let dirty: Vec<String> = self.dirty.read().await.keys().cloned().collect();
        if dirty.is_empty() && !self.is_order_due(force) && !self.are_names_due(force) {
            return Ok(());
        }
        let mut left = dirty.into_iter();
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
        let mut pending = Vec::new();
        let mut bytes = 0;
        for index in indexes.take(BATCH_SCOPES) {
            // Not dirty any more: another flush wrote it first.
            let Some(op) = self.take_dirty(&index, force) else {
                continue;
            };
            // DirtyOp records work that must be retried; it may be stale by the
            // time the flush owns the writer. Derive the disk action from the
            // current scope so a stale delete cannot remove a live scope, and a
            // stale upsert cannot resurrect an empty or absent one.
            let snapshot = self.store.blocking_read().get(&index).cloned();
            // Drop the read lock before serializing or touching disk.
            match snapshot {
                Some(value) if !value.is_empty() => {
                    match write_temp_file(&self.dir, &index, op, &value) {
                        Ok(file) => {
                            bytes += file.json_len;
                            pending.push(file);
                        }
                        Err(error) => flushed.failed += self.settle(&index, op, Err(error)),
                    }
                }
                _ => {
                    let removed = delete_index_from_disk(&self.dir, &index);
                    self.names.moved.fetch_add(1, Ordering::AcqRel);
                    flushed.failed += self.settle(&index, op, removed);
                }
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
        let mut to_sync: Vec<_> = pending.iter().map(|file| file.temp.to_sync()).collect();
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
        for (file, synced) in pending.into_iter().zip(scopes) {
            let (index, op) = (file.index, file.op);
            let confirmed = synced.is_some();
            let result = file
                .temp
                .publish_synced(synced)
                .with_context(|| format!("failed to persist {}-byte scope JSON", file.json_len));
            if result.is_ok() && !confirmed {
                // Still owed to whoever asks for it to be durable.
                requeue(&self.dirty, index.clone(), op);
                flushed.unsynced += 1;
            }
            flushed.failed += self.settle(&index, op, result);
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

    /// Takes the dirty intent of a scope. `None` when it is not dirty, or when
    /// its retry is not due yet: then the intent stays queued.
    fn take_dirty(&self, index: &str, force: bool) -> Option<DirtyOp> {
        if !force {
            let waiting = lock_backoff(&self.backoff)
                .get(index)
                .is_some_and(|retry| !retry.is_due());
            if waiting {
                return None;
            }
        }
        self.dirty.blocking_write().remove(index)
    }

    /// Records how writing a scope went, and returns how many failed: 0 or 1.
    fn settle(&self, index: &str, op: DirtyOp, result: anyhow::Result<()>) -> usize {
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
        // Preserve any newer mutation intent queued since it was taken;
        // otherwise retry this operation next time.
        requeue(&self.dirty, index.to_owned(), op);
        1
    }
}

/// What a scope owes the disk after it lost a key. A scope exists while it
/// holds one: the empty map goes too, or `list_groups` keeps naming the scope
/// until the next restart reloads from disk.
fn settle_removal(store: &mut HashMap<String, Scope>, index: &str) -> DirtyOp {
    if store.get(index).is_some_and(|scope| !scope.is_empty()) {
        return DirtyOp::Upsert;
    }
    store.remove(index);
    DirtyOp::Delete
}

/// The settings the built-in store reads, for the log: it shows nothing else of
/// the adapter's `config`, which can hold the settings of another adapter.
fn settings_read(config: Option<&Value>) -> String {
    ["store_method", "file_path", "save_interval_ms"]
        .iter()
        .filter_map(|key| Some(format!(" {key}={}", config?.get(key)?)))
        .collect()
}

impl KvStore {
    pub fn new(config: Option<Value>) -> Self {
        let settings = settings_read(config.as_ref());
        tracing::debug!("Initializing KvStore of the kv adapter:{settings}");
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

        let data_from_disk = match &file_store_dir {
            Some(dir) => load_store_from_dir(dir),
            None => HashMap::new(),
        };
        let last_order = file_store_dir.as_deref().map_or(0, load_order);
        let store = Arc::new(RwLock::new(data_from_disk));
        let dirty = Arc::new(RwLock::new(HashMap::new()));

        let kv = Self {
            store,
            order: Arc::new(Order::after(last_order)),
            kept_order: Arc::new(AtomicU64::new(last_order)),
            order_retry: Arc::default(),
            names: Arc::default(),
            file_store_dir,
            dirty,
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
            dirty: Arc::clone(&self.dirty),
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

    /// Refuses a new scope that could never be saved: its file would have a name
    /// the disk does not take.
    pub(crate) async fn check_scope(&self, index: &str) -> anyhow::Result<()> {
        // `.bin.tmp`: the scope is written there first.
        let longest = MAX_FILE_NAME - KEY_FILE_EXTENSION.len() - TEMP_FILE_EXTENSION.len() - 2;
        let bytes = encode_index(index).len();
        anyhow::ensure!(
            bytes <= longest
                || self.keeps_no_files()
                || self.store.read().await.contains_key(index),
            "the scope's name takes {bytes} bytes as a file name; the disk takes at most {longest} \
             (a character other than A-Z a-z 0-9 - _ . takes 3 for each of its bytes)"
        );
        Ok(())
    }

    /// An in-memory store keeps nothing past the process.
    pub fn keeps_no_files(&self) -> bool {
        self.file_store_dir.is_none()
    }

    pub async fn set(&self, index: String, key: String, data: Value) -> Ordered<StreamSetResult> {
        let (old, order) = {
            let mut store = self.store.write().await;
            let old = store
                .entry(index.clone())
                .or_default()
                .insert(key, Arc::new(data.clone()));
            (old, self.order.of_change(clock()))
        };
        if self.file_store_dir.is_some() {
            self.dirty.write().await.insert(index, DirtyOp::Upsert);
        }
        Ordered {
            result: StreamSetResult {
                old_value: old.map(Arc::unwrap_or_clone),
                new_value: data,
            },
            order: Some(order),
        }
    }

    /// Return the selected immutable version; callers serialize or inspect it
    /// directly instead of deep-cloning before the JSON response is built.
    pub async fn get(&self, index: String, key: String) -> Option<StateValue> {
        self.store
            .read()
            .await
            .get(&index)
            .and_then(|scope| scope.get(&key))
            .map(|value| StateValue(Arc::clone(value)))
    }

    pub(crate) async fn remove_shared(
        &self,
        index: String,
        key: String,
    ) -> Ordered<Option<Arc<Value>>> {
        let (removed, dirty_op, order) = {
            let mut store = self.store.write().await;
            let removed = store
                .get_mut(&index)
                .and_then(|index_map| index_map.shift_remove(&key));
            let dirty_op = removed
                .is_some()
                .then(|| settle_removal(&mut store, &index));
            (removed, dirty_op, self.order.of_change(clock()))
        };

        self.mark_dirty(index, dirty_op).await;
        Ordered {
            result: removed,
            order: Some(order),
        }
    }

    /// Queue a scope for the save loop, when there is one and it changed.
    async fn mark_dirty(&self, index: String, op: Option<DirtyOp>) {
        if self.file_store_dir.is_some()
            && let Some(op) = op
        {
            self.dirty.write().await.insert(index, op);
        }
    }

    /// Remove the keys of a scope that hold `null`, under one lock.
    pub async fn remove_nulls(&self, index: &str) -> usize {
        let (removed, dirty_op) = {
            let mut store = self.store.write().await;
            let removed = store.get_mut(index).map_or(0, |index_map| {
                let before = index_map.len();
                index_map.retain(|_, value| !value.is_null());
                before - index_map.len()
            });
            let dirty_op = (removed > 0).then(|| settle_removal(&mut store, index));
            (removed, dirty_op)
        };
        self.mark_dirty(index.to_owned(), dirty_op).await;
        removed
    }

    #[cfg(test)]
    pub async fn delete(&self, index: String, key: String) -> StreamDeleteResult {
        let removed = self.remove_shared(index, key).await.result;
        StreamDeleteResult {
            old_value: removed.map(Arc::unwrap_or_clone),
        }
    }

    /// Swap `key` from `expected` to `value`, atomically; `None` removes it.
    /// Returns the observed old value on success, or the current value when the
    /// expectation missed.
    ///
    /// The whole point is the read and the write happening under ONE lock. A
    /// caller doing `get` then `set` cannot tell "nobody touched it" from "two
    /// of us read the same value and both wrote", which is how two concurrent
    /// consumers of the same counter each believe they claimed slot N.
    pub async fn compare_and_set(
        &self,
        index: String,
        key: String,
        expected: Option<&Value>,
        value: Option<Value>,
    ) -> crate::adapters::CompareAndSetOutcome {
        let mut store = self.store.write().await;
        let current = store
            .get(&index)
            .and_then(|index_map| index_map.get(&key))
            .map(|value| value.as_ref().clone());

        // `expected: None` means "I expect this key to be absent" — the
        // set-if-absent form a claim needs. A stored `null` counts as absent so
        // a deleted-and-rewritten key behaves the same as a never-written one.
        if !crate::adapters::cas_matches(expected, current.as_ref()) {
            return crate::adapters::CompareAndSetOutcome::NotSwapped {
                current: current.unwrap_or(Value::Null),
            };
        }

        let dirty_op = match value {
            Some(value) => {
                store
                    .entry(index.clone())
                    .or_default()
                    .insert(key, Arc::new(value));
                Some(DirtyOp::Upsert)
            }
            None => store
                .get_mut(&index)
                .and_then(|index_map| index_map.shift_remove(&key))
                .map(|_| settle_removal(&mut store, &index)),
        };
        let order = self.order.of_change(clock());
        drop(store);

        self.mark_dirty(index, dirty_op).await;
        crate::adapters::CompareAndSetOutcome::Swapped {
            old_value: current,
            order: Some(order),
        }
    }

    /// Write a key the scope does not have. A stored `null` is there, unlike
    /// for [`KvStore::compare_and_set`].
    pub async fn create(
        &self,
        index: String,
        key: String,
        value: Value,
    ) -> crate::adapters::CompareAndSetOutcome {
        let mut store = self.store.write().await;
        if let Some(current) = store.get(&index).and_then(|index_map| index_map.get(&key)) {
            return crate::adapters::CompareAndSetOutcome::NotSwapped {
                current: current.as_ref().clone(),
            };
        }
        store
            .entry(index.clone())
            .or_default()
            .insert(key, Arc::new(value));
        let order = self.order.of_change(clock());
        drop(store);

        self.mark_dirty(index, Some(DirtyOp::Upsert)).await;
        crate::adapters::CompareAndSetOutcome::Swapped {
            old_value: None,
            order: Some(order),
        }
    }

    /// Apply one barrier arrival under the SAME write lock `update` uses.
    ///
    /// Atomicity is the whole point: a barrier is a read-modify-write on one
    /// key, and two children completing at once would otherwise each read
    /// "n-1 arrived" and both answer `allow`, spawning the downstream twice.
    /// Holding the lock across the decision makes the completing arrival
    /// unambiguous.
    pub async fn barrier_arrive(
        &self,
        index: String,
        key: String,
        cfg: &crate::barrier::BarrierConfig,
        event: &Value,
    ) -> Result<crate::barrier::Decision, String> {
        let mut store = self.store.write().await;
        let current = store
            .get(&index)
            .and_then(|index_map| index_map.get(&key))
            .map(|value| value.as_ref().clone());

        let (next, decision) = crate::barrier::arrive(current.as_ref(), cfg, event)?;
        let encoded =
            serde_json::to_value(&next).map_err(|e| format!("barrier state serialize: {e}"))?;
        let unchanged = match current.as_ref() {
            None | Some(Value::Null) => next.arrived.is_empty() && !next.complete,
            Some(current) => current == &encoded,
        };
        if unchanged {
            return Ok(decision);
        }
        check_stored(&encoded).map_err(|e| format!("barrier `{}`: {e}", cfg.id))?;
        store
            .entry(index.clone())
            .or_insert_with(IndexMap::new)
            .insert(key, Arc::new(encoded));
        drop(store);

        if self.file_store_dir.is_some() {
            self.dirty.write().await.insert(index, DirtyOp::Upsert);
        }
        Ok(decision)
    }

    pub async fn update(
        &self,
        index: String,
        key: String,
        ops: Vec<UpdateOp>,
    ) -> anyhow::Result<Ordered<StreamUpdateResult>> {
        let mut store = self.store.write().await;

        // Only one working copy is needed. Keep the original map entry until
        // update completes, then reuse that displaced version in the response
        // when no in-flight persistence/list snapshot still shares it.
        let current = store
            .get(&index)
            .and_then(|index_map| index_map.get(&key))
            .map(|value| value.as_ref().clone());
        let (updated_value, errors) = apply_update_ops(current, &ops);
        check_stored(&updated_value)?;
        let previous = store
            .entry(index.clone())
            .or_default()
            .insert(key, Arc::new(updated_value.clone()));

        let order = self.order.of_change(clock());
        drop(store);

        if self.file_store_dir.is_some() {
            self.dirty
                .write()
                .await
                .insert(index.clone(), DirtyOp::Upsert);
        }

        Ok(Ordered {
            result: StreamUpdateResult {
                old_value: previous.map(Arc::unwrap_or_clone),
                new_value: updated_value,
                errors,
            },
            order: Some(order),
        })
    }

    /// Capture membership, order and immutable versions under the read lock.
    /// Values stay shared until serialization; no second owned-list path exists.
    pub async fn list(&self, index: String) -> Vec<StateValue> {
        self.store
            .read()
            .await
            .get(&index)
            .map_or_else(Vec::new, |scope| {
                scope
                    .values()
                    .map(|value| StateValue(Arc::clone(value)))
                    .collect()
            })
    }

    pub async fn list_keys(&self, index: String) -> Vec<String> {
        let store = self.store.read().await;
        store
            .get(&index)
            .map_or(vec![], |topic| topic.keys().cloned().collect())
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
            let bytes = crate::json_budget::size_within(&value.0, usize::MAX).unwrap_or(usize::MAX);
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
            .filter(|(_, scope)| !scope.is_empty())
            .map(|(name, scope)| StateScope {
                name: name.clone(),
                keys: scope.len() as u64,
            })
            .collect()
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

    #[test]
    fn the_log_of_a_new_store_has_only_the_settings_it_reads() {
        let config = serde_json::json!({
            "store_method": "in_memory",
            "save_interval_ms": 500,
            "redis_url": "redis://user:made-up@host",
        });
        assert_eq!(
            settings_read(Some(&config)),
            r#" store_method="in_memory" save_interval_ms=500"#
        );
        assert_eq!(settings_read(None), "");
    }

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
            again.get("s".into(), "k".into()).await.as_deref(),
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

        let loaded = kv_store.get(index.to_string(), key.to_string()).await;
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

    /// A failed write must never bury newer intent for the same scope.
    /// Ordering: a `Delete` is drained and its disk op fails; meanwhile a
    /// `set` queues an `Upsert`. Requeueing the failed `Delete` with a plain
    /// `insert` would overwrite that `Upsert`, and the next flush would then
    /// delete a scope the store still holds — silent data loss.
    #[test]
    fn requeue_never_overwrites_newer_intent() {
        let dirty: Arc<RwLock<HashMap<String, DirtyOp>>> = Arc::new(RwLock::new(HashMap::new()));

        dirty
            .blocking_write()
            .insert("scope".to_string(), DirtyOp::Upsert);
        requeue(&dirty, "scope".to_string(), DirtyOp::Delete);
        assert!(
            matches!(dirty.blocking_read().get("scope"), Some(DirtyOp::Upsert)),
            "the newer Upsert must survive the failed Delete's requeue"
        );

        // With nothing newer queued, the failed op is restored so the next
        // flush retries it.
        dirty.blocking_write().clear();
        requeue(&dirty, "scope".to_string(), DirtyOp::Delete);
        assert!(matches!(
            dirty.blocking_read().get("scope"),
            Some(DirtyOp::Delete)
        ));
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
            store.dirty.read().await.contains_key(index),
            "the failed scope stays dirty so a later flush retries it"
        );

        std::fs::remove_dir(dir.join(index_file_name(index))).unwrap();
        store.flush().await.unwrap();
        assert!(store.dirty.read().await.is_empty());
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
            store.get("users".into(), "user-1".into()).await,
            Some(StateValue::from(serde_json::json!({"name": "Alice"})))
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
        let set = store
            .compare_and_set("s".into(), "k".into(), None, Some(json!(2)))
            .await;
        assert!(matches!(set, Swapped { .. }));
        assert_eq!(create(json!(3)).await, NotSwapped { current: json!(2) });
    }

    #[tokio::test]
    async fn a_swap_happens_only_when_the_expectation_holds() {
        let store = in_memory_store();
        // Absent → set-if-absent succeeds.
        assert!(matches!(
            store
                .compare_and_set("s".into(), "k".into(), None, Some(json!(1)))
                .await,
            Swapped {
                old_value: None,
                ..
            }
        ));
        // Absent again → now occupied, so the same call reports what is there.
        assert_eq!(
            store
                .compare_and_set("s".into(), "k".into(), None, Some(json!(2)))
                .await,
            NotSwapped { current: json!(1) }
        );
        // Correct expectation swaps.
        assert!(matches!(
            store
                .compare_and_set("s".into(), "k".into(), Some(&json!(1)), Some(json!(2)))
                .await,
            Swapped { old_value: Some(old), .. } if old == json!(1)
        ));
        // Stale expectation does not, and hands back the current value so the
        // caller can recompute instead of re-reading.
        assert_eq!(
            store
                .compare_and_set("s".into(), "k".into(), Some(&json!(1)), Some(json!(3)))
                .await,
            NotSwapped { current: json!(2) }
        );
        assert_eq!(
            store.get("s".into(), "k".into()).await.as_deref(),
            Some(&json!(2))
        );
    }

    #[tokio::test]
    async fn failed_or_ignored_atomic_operations_do_not_create_scopes() {
        let store = in_memory_store();
        assert_eq!(
            store
                .compare_and_set(
                    "phantom".into(),
                    "k".into(),
                    Some(&json!(1)),
                    Some(json!(2))
                )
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
            .compare_and_set("claims".into(), "counter".into(), None, Some(json!(0)))
            .await;

        let mut handles = Vec::new();
        for _ in 0..N {
            let store = store.clone();
            handles.push(tokio::spawn(async move {
                // Retry until this claimer wins a slot — the loop a caller
                // writes on top of the primitive.
                loop {
                    let current = store
                        .get("claims".into(), "counter".into())
                        .await
                        .unwrap_or_else(|| StateValue::from(json!(0)));
                    let next = current.as_u64().unwrap_or(0) + 1;
                    if matches!(
                        store
                            .compare_and_set(
                                "claims".into(),
                                "counter".into(),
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
            store
                .get("claims".into(), "counter".into())
                .await
                .as_deref(),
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
                .compare_and_set("s".into(), "k".into(), None, Some(json!("claimed")))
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
