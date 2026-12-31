//! The newest files of every bucket (`storage::latestObjects`).
//!
//! No provider lists its objects by date, so the worker reads a bucket whole
//! when somebody asks for it and keeps its newest files in memory
//! ([`index::Index`]). Nothing is read while nobody asks. What the worker
//! writes itself, and what a notifications source tells it, enters at once.
//!
//! Every write comes through one of three doors: a cloud or worker bucket's
//! client is wrapped by [`watched::Watched`] ([`Latest::wrote`]); a local
//! bucket's commits and the notifications sources report their object events
//! ([`Latest::committed`], [`Latest::heard`]).
//!
//! A reading belongs to the bucket as it was reached when it began: when a
//! published configuration reaches another one under the same name, be it
//! only that a reference now holds another account ([`Latest::configure`]),
//! what was known is forgotten and the reading ends, so nothing of the old
//! bucket enters the new one.

pub mod changes;
pub mod index;
pub mod page;
pub mod watched;

use crate::backend::{Backend, BackendError, ObjectSummary};
use crate::config::WorkerConfig;
use crate::error::{StorageError, backend_error_to_storage};
use crate::events::normalize::{EventKind, ObjectEventNormalized};
use crate::handlers::error_parts;
use crate::material::BucketError;
use changes::{Announce, Changes};
use chrono::{DateTime, Utc};
use futures_util::FutureExt;
use index::{File, Folder, Index, is_hidden};
use page::{Cursor, Entry, Query};
use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::BuildHasher;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

/// The files counted in one bucket when the configuration does not say
/// (`latest_max_files`).
pub const DEFAULT_MAX_FILES: usize = 50_000;

/// How old what is known of a bucket gets before a question reads it again;
/// ten times what the last reading took, when that is longer.
pub const READ_AGAIN: Duration = Duration::from_secs(5 * 60);
/// How long after a failed reading a question tries again; as long as the
/// reading took, when that is longer.
pub const TRY_AGAIN: Duration = Duration::from_secs(30);
/// A reading ends here with what it found.
const LONGEST_READING: Duration = Duration::from_secs(10 * 60);

/// How long an answer waits for a bucket that is read for the first time
/// when there is something else to show.
const SHORT_WAIT: Duration = Duration::from_millis(300);
/// How long it waits when there is nothing to show yet, or the question asked
/// to read again.
const LONG_WAIT: Duration = Duration::from_millis(1_500);

/// The writes remembered during a reading, so an older page of the listing
/// does not undo them.
const WRITES_KEPT: usize = 20_000;
/// The deletes remembered after a reading, so an event that comes late does
/// not bring a file back.
const DELETES_KEPT: usize = 4_096;

/// A file written or deleted.
#[derive(Debug, Clone)]
pub enum Change {
    Put(File),
    Gone { key: String, at: DateTime<Utc> },
}

impl Change {
    fn key(&self) -> &str {
        match self {
            Self::Put(file) => &file.key,
            Self::Gone { key, .. } => key,
        }
    }
}

/// Where the worker stands with one bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    Reading,
    Failed,
}

/// What is known of one bucket, for the answer.
#[derive(Debug, Clone)]
pub struct Summary {
    pub bucket: String,
    pub state: State,
    /// `None` when nothing is known: the bucket failed.
    pub known: Option<Counts>,
    /// The code and the message, when it failed.
    pub error: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct Counts {
    pub files: u64,
    pub all: bool,
    /// When its last reading ended.
    pub read_at: Option<DateTime<Utc>>,
    pub latest_at: Option<DateTime<Utc>>,
    pub folders: Vec<Folder>,
}

pub struct Latest {
    table: Mutex<Table>,
    /// Told when a reading ends.
    ended: Notify,
    changes: Changes,
    hasher: RandomState,
}

struct Table {
    max_files: usize,
    /// The worker is stopping: no reading begins.
    closed: bool,
    readings: u64,
    buckets: HashMap<String, Bucket>,
}

/// One configured bucket.
#[derive(Default)]
struct Bucket {
    /// Which bucket it is, its references resolved; `None` while it cannot be
    /// used.
    identity: Option<u64>,
    /// What tells its news: a queue or a subscription, and the bucket there.
    source: Option<String>,
    /// A local bucket's directory. Two names may share one.
    directory: Option<PathBuf>,
    /// Why it cannot be used at all.
    unavailable: Option<BucketError>,
    known: Option<Known>,
    failed: Option<Failed>,
    reading: Option<Reading>,
    deletes: Deletes,
}

struct Known {
    index: Index,
    read_at: DateTime<Utc>,
    ended: Instant,
    took: Duration,
}

struct Failed {
    code: String,
    message: String,
    ended: Instant,
    took: Duration,
}

/// A reading under way. Dropping it ends it.
struct Reading {
    id: u64,
    index: Index,
    /// The objects seen, folder markers included.
    visited: usize,
    /// What was written or deleted since the reading began, by the key's
    /// fingerprint.
    writes: HashSet<u64>,
    task: tokio::task::AbortHandle,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// How a change came to be known.
#[derive(Clone, Copy)]
enum Told {
    /// By the commit itself, one after the other.
    Commit,
    /// By the answer to a call of this worker, which began then.
    Answer(DateTime<Utc>),
    /// By an event, which says when it happened.
    Event(DateTime<Utc>),
}

/// The last deletes, by the key's fingerprint.
#[derive(Default)]
struct Deletes {
    last: HashMap<u64, Deleted>,
    order: VecDeque<u64>,
}

struct Deleted {
    at: DateTime<Utc>,
    /// The last one an event told of.
    heard: Option<DateTime<Utc>>,
}

impl Deletes {
    fn add(&mut self, key: u64, at: DateTime<Utc>, told: Told) {
        let heard = matches!(told, Told::Event(_)).then_some(at);
        if let Some(last) = self.last.get_mut(&key) {
            // They may be told in any order.
            last.at = at.max(last.at);
            last.heard = heard.max(last.heard);
            return;
        }
        self.last.insert(key, Deleted { at, heard });
        self.order.push_back(key);
        if self.order.len() > DELETES_KEPT
            && let Some(oldest) = self.order.pop_front()
        {
            self.last.remove(&oldest);
        }
    }
}

impl Default for Latest {
    fn default() -> Self {
        Self::with_changes(Changes::default())
    }
}

impl Latest {
    /// Tells `out` when a bucket's newest files change.
    pub fn new(out: Arc<dyn Announce>) -> Self {
        Self::with_changes(Changes::new(out))
    }

    fn with_changes(changes: Changes) -> Self {
        Self {
            table: Mutex::new(Table {
                max_files: DEFAULT_MAX_FILES,
                closed: false,
                readings: 0,
                buckets: HashMap::new(),
            }),
            ended: Notify::new(),
            changes,
            hasher: RandomState::new(),
        }
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().expect("latest files poisoned")
    }

    /// The configuration being published, under the reconfigure gate: a
    /// bucket that changed is forgotten and its reading ends. `identities`
    /// tells one bucket from another for each that can be used, the values
    /// its references hold included; `sources` names what tells the news of
    /// each that has a notifications source.
    pub fn configure(
        &self,
        config: &WorkerConfig,
        errors: &HashMap<String, BucketError>,
        backends: &HashMap<String, Arc<dyn Backend>>,
        identities: &HashMap<String, u64>,
        sources: &HashMap<String, String>,
    ) {
        let mut touched = Vec::new();
        {
            let mut table = self.table();
            let max_files = config.latest_max_files();
            if table.max_files != max_files {
                table.max_files = max_files;
                touched.extend(table.buckets.drain().map(|(name, _)| name));
            }
            table.buckets.retain(|name, bucket| {
                let configured =
                    config.buckets.contains_key(name) || config.invalid.contains_key(name);
                let same = configured && bucket.identity == identities.get(name).copied();
                if !same {
                    touched.push(name.clone());
                }
                same
            });
            for name in config.buckets.keys().chain(config.invalid.keys()) {
                let unavailable = errors.get(name).cloned();
                let bucket = table.buckets.entry(name.clone()).or_insert_with(|| {
                    touched.push(name.clone());
                    Bucket {
                        identity: identities.get(name).copied(),
                        unavailable: unavailable.clone(),
                        ..Bucket::default()
                    }
                });
                if bucket.unavailable != unavailable {
                    touched.push(name.clone());
                    bucket.unavailable = unavailable;
                    bucket.failed = None;
                }
                bucket.source = sources.get(name).cloned();
                bucket.directory = backends
                    .get(name)
                    .and_then(|backend| backend.directory().map(Path::to_path_buf));
            }
        }
        touched.sort();
        touched.dedup();
        for name in touched {
            self.changes.touch(&name);
        }
    }

    /// Whether the feature is off (`latest_max_files: 0`).
    pub fn is_off(&self) -> bool {
        self.table().max_files == 0
    }

    /// The worker is stopping: every reading ends.
    pub fn close(&self) {
        let mut table = self.table();
        table.closed = true;
        table.buckets.clear();
    }

    /// Somebody asks for `bucket`: read it, unless what is known is recent
    /// enough or a reading is under way. The caller holds the reconfigure
    /// gate, so `backend` is the one of the configuration in force.
    pub fn want(self: &Arc<Self>, bucket: &str, backend: Arc<dyn Backend>, refresh: bool) {
        let mut table = self.table();
        if table.closed || table.max_files == 0 {
            return;
        }
        let (max_files, id) = (table.max_files, table.readings + 1);
        let entry = table.buckets.entry(bucket.to_string()).or_default();
        if entry.reading.is_some() || !(refresh || entry.is_due()) {
            return;
        }
        let (latest, name) = (self.clone(), bucket.to_string());
        // The task waits for this table, so it finds itself in it.
        let task = tokio::spawn(async move { latest.read(&name, id, backend).await });
        entry.failed = None;
        entry.reading = Some(Reading {
            id,
            index: Index::new(max_files, self.hasher.clone()),
            visited: 0,
            writes: HashSet::new(),
            task: task.abort_handle(),
        });
        table.readings = id;
    }

    async fn read(&self, bucket: &str, id: u64, backend: Arc<dyn Backend>) {
        let began = Instant::now();
        let mut visit = |objects| self.found(bucket, id, objects);
        // A provider's client that panics must not leave the bucket "being
        // read" for good.
        let scan = std::panic::AssertUnwindSafe(backend.scan(None, &mut visit)).catch_unwind();
        let outcome = match tokio::time::timeout(LONGEST_READING, scan).await {
            Ok(Ok(Ok(_))) => Ok(true),
            Ok(Ok(Err(error))) => Err(error),
            Ok(Err(_)) => Err(BackendError::Provider {
                inner_code: None,
                message: "listing the bucket failed inside the worker".into(),
            }),
            Err(_) => Ok(false),
        };
        self.end(bucket, id, backend.provider(), outcome, began.elapsed());
    }

    /// A batch of the listing. `Break` when the reading is over: the bucket
    /// changed, or enough files were seen.
    fn found(
        &self,
        bucket: &str,
        id: u64,
        objects: Vec<ObjectSummary>,
    ) -> ControlFlow<Option<String>> {
        let mut table = self.table();
        let max_files = table.max_files;
        let Some(entry) = table.buckets.get_mut(bucket) else {
            return ControlFlow::Break(None);
        };
        let first = entry.known.is_none();
        let Some(reading) = entry.reading.as_mut().filter(|reading| reading.id == id) else {
            return ControlFlow::Break(None);
        };
        let mut flow = ControlFlow::Continue(());
        for object in objects {
            if reading.visited >= max_files {
                reading.index.set_partial();
                flow = ControlFlow::Break(None);
                break;
            }
            reading.visited += 1;
            // Written since, and in the index already: the listing may be
            // older than that. An equal version says nothing of when: the
            // same bytes written again keep it. It does say of what type.
            if reading.writes.contains(&self.hasher.hash_one(&*object.key)) {
                if let Some(file) = reading.index.get(&object.key)
                    && file.content_type.is_none()
                    && file.etag == object.etag
                {
                    let mut file = file.clone();
                    file.content_type = object.content_type;
                    reading.index.put(file);
                }
                continue;
            }
            reading.index.put(File {
                key: object.key.into(),
                etag: object.etag,
                size: object.size,
                last_modified: object.last_modified,
                content_type: object.content_type,
            });
        }
        drop(table);
        if first {
            // What was found so far is already in the answers.
            self.changes.touch(bucket);
        }
        flow
    }

    fn end(
        &self,
        bucket: &str,
        id: u64,
        provider: &'static str,
        outcome: Result<bool, BackendError>,
        took: Duration,
    ) {
        {
            let mut table = self.table();
            let Some(entry) = table.buckets.get_mut(bucket) else {
                return;
            };
            let Some(mut reading) = entry.reading.take_if(|reading| reading.id == id) else {
                return;
            };
            let ended = Instant::now();
            match outcome {
                Ok(complete) => {
                    let empty = Index::new(0, self.hasher.clone());
                    let mut index = std::mem::replace(&mut reading.index, empty);
                    if !complete {
                        index.set_partial();
                    }
                    if let Some(known) = &entry.known {
                        index.take_content_types(&known.index);
                    }
                    tracing::debug!(
                        bucket,
                        files = index.len(),
                        all = index.all(),
                        took_ms = took.as_millis() as u64,
                        "bucket read for its newest files"
                    );
                    entry.known = Some(Known {
                        index,
                        read_at: Utc::now(),
                        ended,
                        took,
                    });
                }
                Err(error) => {
                    // The provider said no, or there is no bucket: what was
                    // known is no longer anybody's to see. After any other
                    // failure it stays.
                    if matches!(error, BackendError::AuthFailed(_) | BackendError::NotFound) {
                        entry.known = None;
                    }
                    let (code, message) = in_words(error, provider, bucket);
                    tracing::warn!(bucket, code, error = %message, "reading a bucket for its newest files failed");
                    entry.failed = Some(Failed {
                        code,
                        message,
                        ended,
                        took,
                    });
                }
            }
        }
        self.ended.notify_waiters();
        self.changes.touch(bucket);
    }

    /// Wait for the readings the answer needs: a bucket nothing is known of
    /// and, with `refresh`, all of them. Never longer than [`LONG_WAIT`], and
    /// only [`SHORT_WAIT`] when there is something to show.
    pub async fn settle(&self, buckets: &[String], refresh: bool) {
        let began = Instant::now();
        loop {
            let ended = self.ended.notified();
            tokio::pin!(ended);
            ended.as_mut().enable();
            let (mut waiting, mut something) = (false, false);
            {
                let table = self.table();
                for entry in buckets.iter().filter_map(|name| table.buckets.get(name)) {
                    waiting |= entry.reading.is_some() && (refresh || entry.known.is_none());
                    something |= entry.index().is_some_and(|index| !index.is_empty());
                }
            }
            let most = if something && !refresh {
                SHORT_WAIT
            } else {
                LONG_WAIT
            };
            let left = most.saturating_sub(began.elapsed());
            if !waiting || left.is_zero() {
                return;
            }
            // Looks again now and then: files found on the way end the long
            // wait without a reading ending.
            let step = left.min(Duration::from_millis(100));
            let _ = tokio::time::timeout(step, ended).await;
        }
    }

    /// The page `query` asks for of what is known of `buckets`, and what is
    /// known of each.
    pub fn answer(
        &self,
        buckets: &[String],
        query: &Query,
    ) -> (Vec<Entry>, Vec<Summary>, Option<Cursor>) {
        let table = self.table();
        let sources: Vec<(&str, &Index)> = buckets
            .iter()
            .filter_map(|name| Some((name.as_str(), table.buckets.get(name)?.index()?)))
            .collect();
        let (entries, next) = page::page(&sources, query);
        let summaries = buckets
            .iter()
            .map(|name| match table.buckets.get(name) {
                Some(entry) => entry.summary(name),
                None => Summary::unknown(name),
            })
            .collect();
        (entries, summaries, next)
    }

    /// A write of this worker through `bucket`'s client, which was built for
    /// the bucket `identity` names. Its call `began` then and was answered
    /// just now.
    pub fn wrote(&self, bucket: &str, identity: u64, change: Change, began: DateTime<Utc>) {
        self.apply(change, Told::Answer(began), |name, entry| {
            name == bucket && entry.identity == Some(identity)
        });
    }

    /// A commit in a local bucket's directory: every bucket name on it has
    /// the change.
    pub fn committed(&self, directory: &Path, event: &ObjectEventNormalized) {
        self.apply(change_of(event), Told::Commit, |_, entry| {
            entry.directory.as_deref() == Some(directory)
        });
    }

    /// What a notifications `source` tells. It may come late or twice, so it
    /// loses against anything newer. An old version's end is no file's: when
    /// it was the last one after all, the next reading says so. A source may
    /// be stopped in the middle of its news: they are of the bucket the name
    /// was then.
    pub fn heard(&self, source: &str, event: &ObjectEventNormalized) {
        if event.old_version {
            return;
        }
        let at = match event.event_kind {
            EventKind::Created => event.created_at,
            EventKind::Deleted => event.deleted_at,
        };
        self.apply(
            change_of(event),
            Told::Event(at.unwrap_or_else(Utc::now)),
            |name, entry| name == event.bucket && entry.source.as_deref() == Some(source),
        );
    }

    /// Put `change` into every bucket `of` chooses.
    fn apply(&self, change: Change, told: Told, of: impl Fn(&str, &Bucket) -> bool) {
        if is_hidden(change.key()) {
            return;
        }
        let key = self.hasher.hash_one(change.key());
        let mut touched = Vec::new();
        {
            let mut table = self.table();
            if table.max_files == 0 {
                return;
            }
            for (name, entry) in &mut table.buckets {
                if of(name, entry) && entry.apply(key, &change, told) {
                    touched.push(name.clone());
                }
            }
        }
        for name in touched {
            self.changes.touch(&name);
        }
    }
}

impl Bucket {
    /// What the answers show: what is known, else what a first reading found
    /// so far.
    fn index(&self) -> Option<&Index> {
        match (&self.known, &self.reading) {
            _ if self.unavailable.is_some() => None,
            (Some(known), _) => Some(&known.index),
            (None, Some(reading)) => Some(&reading.index),
            (None, None) => None,
        }
    }

    /// Whether a question reads the bucket (again).
    fn is_due(&self) -> bool {
        if let Some(failed) = &self.failed {
            return failed.ended.elapsed() >= TRY_AGAIN.max(failed.took);
        }
        self.known.as_ref().is_none_or(|known| {
            let least = if known.index.is_thin() {
                TRY_AGAIN
            } else {
                READ_AGAIN
            };
            known.ended.elapsed() >= least.max(known.took * 10)
        })
    }

    /// Answers whether what is known changed (or may have, when nothing is).
    fn apply(&mut self, key: u64, change: &Change, told: Told) -> bool {
        if self.is_old(key, change, told) {
            return false;
        }
        if let Change::Gone { at, .. } = change {
            self.deletes.add(key, *at, told);
        }
        let mut changed = self.known.is_none();
        if let Some(known) = &mut self.known {
            changed = put_into(&mut known.index, change);
        }
        if let Some(reading) = &mut self.reading {
            put_into(&mut reading.index, change);
            if reading.writes.len() < WRITES_KEPT {
                reading.writes.insert(key);
            }
        }
        changed
    }

    /// Whether something newer than `change` is known already.
    fn is_old(&self, key: u64, change: &Change, told: Told) -> bool {
        let known = self.known.iter().map(|known| &known.index);
        let reading = self.reading.iter().map(|reading| &reading.index);
        let mut files = known
            .chain(reading)
            .filter_map(|index| index.get(change.key()));
        let deleted = self.deletes.last.get(&key);
        match (told, change) {
            (Told::Event(at), Change::Put(put)) => {
                deleted.is_some_and(|deleted| deleted.at >= at)
                    || files.any(|file| {
                        file.last_modified > at
                            || (file.last_modified == at && file.etag == put.etag)
                    })
            }
            (Told::Event(at), Change::Gone { .. }) => files.any(|file| file.last_modified > at),
            // A source told of a delete after the call began, and of no write
            // after that: when there was one, it tells that too. A delete of
            // this worker says nothing here, for no source may ever settle
            // which of the two came last.
            (Told::Answer(began), Change::Put(_)) => {
                let heard = deleted.and_then(|deleted| deleted.heard);
                heard.is_some_and(|heard| heard >= began) && files.next().is_none()
            }
            (Told::Answer(_), Change::Gone { .. }) | (Told::Commit, _) => false,
        }
    }

    fn summary(&self, name: &str) -> Summary {
        let error = match (&self.unavailable, &self.failed) {
            (Some(error), _) => Some(("BUCKET_UNAVAILABLE".to_string(), error.message.clone())),
            (None, Some(failed)) => Some((failed.code.clone(), failed.message.clone())),
            (None, None) => None,
        };
        Summary {
            bucket: name.to_string(),
            state: if error.is_some() {
                State::Failed
            } else if self.reading.is_some() || self.known.is_none() {
                State::Reading
            } else {
                State::Ready
            },
            known: self.index().map(|index| Counts {
                files: index.len() as u64,
                // A first reading has not seen them all until it ends.
                all: index.all() && self.known.is_some(),
                read_at: self.known.as_ref().map(|known| known.read_at),
                latest_at: index.latest_at(),
                folders: index.folders(),
            }),
            error,
        }
    }
}

impl Summary {
    fn unknown(bucket: &str) -> Self {
        let error = StorageError::UnknownBucket {
            bucket: bucket.to_string(),
        };
        Self {
            bucket: bucket.to_string(),
            state: State::Failed,
            known: None,
            error: Some(error_parts(error)),
        }
    }
}

fn put_into(index: &mut Index, change: &Change) -> bool {
    match change {
        Change::Put(file) => index.put(file.clone()),
        Change::Gone { key, .. } => index.remove(key),
    }
}

fn change_of(event: &ObjectEventNormalized) -> Change {
    match event.event_kind {
        EventKind::Created => Change::Put(File {
            key: event.key.as_str().into(),
            etag: as_listed(&event.etag),
            size: event.size,
            last_modified: event.created_at.unwrap_or_else(Utc::now),
            content_type: event.content_type.clone(),
        }),
        EventKind::Deleted => Change::Gone {
            key: event.key.clone(),
            at: event.deleted_at.unwrap_or_else(Utc::now),
        },
    }
}

/// S3 and R2 notifications name a version without the quotes their listings
/// put around it. A GCS one (`CJj…=`) has none anywhere.
fn as_listed(etag: &str) -> String {
    let (digest, parts) = etag.split_once('-').unwrap_or((etag, "1"));
    let bare = digest.len() == 32
        && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        && parts.bytes().all(|byte| byte.is_ascii_digit());
    if bare {
        format!("\"{etag}\"")
    } else {
        etag.to_string()
    }
}

/// A failed listing as the answer says it: what `storage::listBuckets` and
/// `storage::testBucket` would say of the same bucket.
fn in_words(error: BackendError, provider: &str, bucket: &str) -> (String, String) {
    match error {
        BackendError::NotFound => (
            "BUCKET_UNAVAILABLE".to_string(),
            "the bucket does not exist".to_string(),
        ),
        BackendError::Unavailable(message) => ("BUCKET_UNAVAILABLE".to_string(), message),
        other => error_parts(backend_error_to_storage(other, provider, bucket, "")),
    }
}

#[cfg(test)]
mod tests;
