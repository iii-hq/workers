//! Queue store implementations.
//!
//! The engine builtin stores waiting job ids, delayed job ids, and DLQ entries
//! separately. This worker keeps the same behavioral model behind a smaller
//! store interface: normal queues contain both ready and delayed jobs, DLQs are
//! per topic. Retry backoff mirrors the builtin's exponential curve:
//! `backoff_ms * 2^(attempts - 1)`.
//!
//! File-backed mode appends every mutation to a journal as one JSON line, and a
//! background task folds the journal into the snapshot every `save_interval_ms`,
//! so a mutation costs the same at any queue depth. A compaction renames the
//! active journal to a segment named after the snapshot revision it leads to,
//! and `FileStore::open_dir` replays the snapshot, the segments in numeric order
//! and the active journal, applying only entries newer than what it already
//! has. Like the snapshot rename, this survives process death but not power
//! loss: nothing is fsynced.
//!
//! An entry starts with its newline, so a line that a failed write cut short
//! ends at the next entry instead of swallowing it, and replay skips it. A
//! complete entry that replay cannot read stops `FileStore::open_dir`, as an
//! unreadable snapshot does, and the journal stays on disk.
//!
//! Consumers never poll the store. Every mutation that can make a job
//! dequeueable (or move a queue's earliest due time) fires that queue's
//! [`QueueStore::ready_signal`], and a consumer that finds nothing ready parks
//! on that signal, plus a one-shot timer for the earliest delayed job
//! ([`QueueStore::next_ready_delay`]) when a retry backoff is pending.
//!
//! The file-backed store also keeps which subscriptions each topic routes to
//! ([`QueueStore::save_routes`]), in a file of its own: an older binary, which
//! does not know the file, still opens the directory.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::slice::from_ref;
use std::sync::{Arc, Mutex as StdMutex, PoisonError, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use iii_sdk::fx::{Delete, Fx, Read, Write};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Mutex, Notify};
use tokio::time::MissedTickBehavior;
use uuid::Uuid;

use crate::adapters::builtin::has_envelope;
use crate::fx::Jobs;
use crate::tries::Try;

const STORE_FILE_NAME: &str = "queue_store.json";
const JOURNAL_FILE_NAME: &str = "queue_store.journal";
const ROUTES_FILE_NAME: &str = "queue_routes.json";

/// The ids of the subscriptions each topic routes to.
pub type TopicRoutes = BTreeMap<String, BTreeSet<String>>;

/// Held by a compaction from start to finish and by `FileStore::open_dir` while it
/// reads the directory: the last compaction of a dropped store outlives the drop.
static DIRECTORY_CHANGES: Mutex<()> = Mutex::const_new(());

/// Who wrote what a job holds. A message that is published can hold anything,
/// what this worker writes for a call among it, so it is not told by its looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrittenBy {
    /// This worker, for a call through a named queue: the payload says which
    /// function runs.
    Worker,
    /// Whoever published it: the payload is data, whatever it looks like.
    Publisher,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub payload: Value,
    pub attempts: u32,
    pub enqueued_at_ms: u64,
    #[serde(default)]
    pub(crate) ready_at_ms: u64,
    /// The deliveries that failed since it was sent or put back, oldest
    /// first. Empty on a message that failed before they were kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tries: Vec<Try>,
    /// `None` only in a file of a version that didn't keep it, until
    /// `FileStore::open` has read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) written_by: Option<WrittenBy>,
}

impl Job {
    /// Whether its payload is this worker's own envelope of a call.
    pub(crate) fn is_call(&self) -> bool {
        self.written_by == Some(WrittenBy::Worker)
    }
}

/// Which of the jobs that wait a reading brings.
#[derive(Debug, Clone, Copy)]
pub enum Look<'a> {
    /// So many, the first to go first.
    First(usize),
    /// The ones with these ids, wherever they are in the line.
    Ids(&'a [String]),
}

/// What waits in a queue, and how many of its jobs run now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Waiting {
    /// The ids of the jobs handed out and not settled yet, without the ones
    /// that wait all the same (see [`QueueStore::runs`]).
    pub running: Vec<String>,
    /// When the oldest of `running` began, epoch ms.
    pub running_since: Option<u64>,
    pub waiting: u64,
    /// How many of `waiting` failed before and wait for their next try.
    pub retrying: u64,
    /// The ones to be tried again first, the soonest first, then the others
    /// in line.
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicStats {
    pub depth: u64,
    pub dlq_depth: u64,
    pub delivered: u64,
    pub failed: u64,
    /// When `dlq_depth` was counted.
    #[serde(default)]
    pub dlq_counted: Counted,
}

impl TopicStats {
    /// How many dead letters there are, or were at the last count; `None` when
    /// they can't be counted now and never were.
    pub fn known_dlq_depth(&self) -> Option<u64> {
        (self.dlq_counted != Counted::Never).then_some(self.dlq_depth)
    }

    /// When they were counted, epoch ms; `None` when it was just now.
    pub fn dlq_counted_at(&self) -> Option<u64> {
        match self.dlq_counted {
            Counted::At(Reverse(at)) => Some(at),
            Counted::Now | Counted::Never => None,
        }
    }
}

/// When something was counted, where that can't always be done at once. The
/// greater of two is the older one: a sum of two counts is as old as that.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Counted {
    #[default]
    Now,
    /// Epoch ms: it can't be counted now, and this is the last count.
    At(Reverse<u64>),
    /// It can't be counted now, and never was.
    Never,
}

/// Makes the new payload of a dead letter. An error refuses, and nothing
/// changes.
pub type FixPayload<'a> = dyn Fn(&Job) -> anyhow::Result<Value> + Send + Sync + 'a;

#[async_trait]
pub trait QueueStore: Send + Sync + 'static {
    /// Store what somebody published.
    async fn enqueue(&self, topic: &str, payload: Value) -> anyhow::Result<String>;
    /// Store a call through a named queue: `envelope` is this worker's own.
    async fn enqueue_call(&self, queue: &str, envelope: Value) -> anyhow::Result<String>;
    /// Hand out the next ready job, moving it in flight. An error means the
    /// move could not be made durable: no job is handed out and the store is
    /// unchanged.
    async fn dequeue(&self, topic: &str) -> anyhow::Result<Option<Job>>;
    /// Acknowledge an in-flight job. An error means the ACK was not recorded:
    /// the job stays in flight (redelivered after a restart) and the
    /// `delivered` counter is unchanged.
    async fn ack_job(&self, topic: &str, job_id: &str) -> anyhow::Result<()>;
    /// Schedule an in-flight job for retry, or dead-letter it once its attempts
    /// are exhausted. An error means nothing changed: the job stays in flight.
    async fn nack_job(
        &self,
        topic: &str,
        job: Job,
        max_retries: u32,
        backoff_ms: u64,
    ) -> anyhow::Result<()>;
    /// Return an in-flight job to the front of its queue without consuming a
    /// retry attempt. Used when a function-queue consumer is replaced or
    /// shut down before it can acknowledge buffered deliveries. An error means
    /// the job was not returned and stays in flight.
    async fn requeue_job(&self, topic: &str, job: Job) -> anyhow::Result<()>;
    /// Wake-up signal for `topic`. The store calls `notify_waiters` on it after
    /// every mutation that can make a job dequeueable or move the queue's
    /// earliest due time: enqueue, a retrying nack, requeue, and DLQ redrive.
    ///
    /// To avoid a lost wake-up, a consumer creates (and `enable`s) its
    /// `Notified` future BEFORE the `dequeue` that comes back empty, then
    /// waits on it — a mutation landing between the emptiness check and the
    /// wait still wakes it.
    fn ready_signal(&self, topic: &str) -> Arc<Notify>;
    /// How long until the earliest waiting job of `topic` becomes
    /// dequeueable: `Some(Duration::ZERO)` when one is ready now, `None`
    /// when nothing is waiting at all. Lets an idle consumer sleep until
    /// exactly that due time (a retry backoff) instead of re-checking.
    async fn next_ready_delay(&self, topic: &str) -> Option<Duration>;
    async fn topic_stats(&self, topic: &str) -> TopicStats;
    async fn dlq_messages(&self, topic: &str, limit: u64) -> Vec<Job>;
    /// DLQ operations either commit durably or return an error and change
    /// nothing.
    async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64>;
    async fn redrive_dlq_message(&self, topic: &str, job_id: &str) -> anyhow::Result<bool>;
    async fn discard_dlq_message(&self, topic: &str, job_id: &str) -> anyhow::Result<bool>;
    /// What [`Self::save_routes`] last saved. Empty in a store that ends with
    /// the process, as its jobs do.
    async fn saved_routes(&self) -> anyhow::Result<TopicRoutes> {
        Ok(TopicRoutes::new())
    }
    /// Keep `routes` for the next process.
    async fn save_routes(&self, _routes: &TopicRoutes) -> anyhow::Result<()> {
        Ok(())
    }
    /// Put the dead letters with these ids back in line, in this order.
    /// Answers the ones that were there; the others change nothing.
    async fn redrive_dlq_messages(
        &self,
        topic: &str,
        job_ids: &[String],
    ) -> anyhow::Result<Vec<String>>;
    /// As [`Self::redrive_dlq_messages`], for good.
    async fn discard_dlq_messages(
        &self,
        topic: &str,
        job_ids: &[String],
    ) -> anyhow::Result<Vec<String>>;
    /// The dead letters with these ids that are there, wherever they are in
    /// the list.
    async fn find_dlq_messages(&self, topic: &str, job_ids: &[String]) -> Vec<Job>;
    /// The queues that hold something: messages in line, or dead letters.
    async fn holding(&self) -> Vec<String>;
    /// Put a dead letter back in line with the payload `fixed` makes of its
    /// own, as one change: there is no moment with both contents, nor with
    /// neither. `false` when it is not there any more, an error when `fixed`
    /// refuses: it stays as it was.
    async fn replace_dlq_message(
        &self,
        topic: &str,
        job_id: &str,
        fixed: &FixPayload<'_>,
    ) -> anyhow::Result<bool>;
    /// What waits in `topic`, with the jobs `look` asks for.
    async fn waiting(&self, topic: &str, look: Look<'_>) -> Waiting;
    /// Whether a job handed out runs, as one does until this says otherwise,
    /// or counts as waiting: its function is not called yet. Counts only: the
    /// job stays handed out.
    fn runs(&self, topic: &str, job_id: &str, runs: bool);
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct StoreData {
    #[serde(default)]
    revision: u64,
    queues: HashMap<String, VecDeque<Job>>,
    /// Jobs that have been dequeued but not yet acknowledged. Persisting this
    /// set makes the file-backed store at-least-once across worker restarts.
    #[serde(default)]
    inflight: HashMap<String, Vec<Job>>,
    dlqs: HashMap<String, Vec<Job>>,
    stats: HashMap<String, TopicStats>,
}

/// One change to the store, carrying exact values so a replay never reads the
/// clock.
#[derive(Debug, Serialize, Deserialize)]
enum Mutation {
    Enqueue {
        topic: String,
        job: Job,
    },
    Dequeue {
        topic: String,
        job_id: String,
    },
    Ack {
        topic: String,
        job_id: String,
    },
    /// `job` already carries its new `attempts` and `ready_at_ms`.
    Nack {
        topic: String,
        job: Job,
        retrying: bool,
    },
    Requeue {
        topic: String,
        job: Job,
    },
    RedriveDlq {
        topic: String,
        ready_at_ms: u64,
    },
    RedriveDlqMessage {
        topic: String,
        job_id: String,
        ready_at_ms: u64,
    },
    DiscardDlqMessage {
        topic: String,
        job_id: String,
    },
    /// Only ids that are there.
    RedriveDlqMessages {
        topic: String,
        job_ids: Vec<String>,
        ready_at_ms: u64,
    },
    DiscardDlqMessages {
        topic: String,
        job_ids: Vec<String>,
    },
    ReplaceDlqMessage {
        topic: String,
        job_id: String,
        payload: Value,
        ready_at_ms: u64,
    },
}

/// One journal line.
#[derive(Serialize, Deserialize)]
struct JournalEntry<M> {
    revision: u64,
    mutation: M,
}

#[derive(Debug)]
struct SharedStore {
    inner: Mutex<StoreData>,
    file_dir: Option<PathBuf>,
    /// Per-queue wake-up signals (see [`QueueStore::ready_signal`]). Created
    /// on demand by a waiting consumer; an entry no consumer holds any more is
    /// dropped the next time its queue is signalled.
    signals: StdMutex<HashMap<String, Arc<Notify>>>,
    /// Since when each job in flight runs, epoch ms, by its queue and its id;
    /// `None` for one that waits all the same. In memory only: a restart puts
    /// them all back in line.
    handed_out: StdMutex<HashMap<String, HashMap<String, Option<u64>>>>,
}

impl SharedStore {
    fn new(data: StoreData, file_dir: Option<PathBuf>) -> Self {
        Self {
            inner: Mutex::new(data),
            file_dir,
            signals: StdMutex::new(HashMap::new()),
            handed_out: StdMutex::default(),
        }
    }

    fn handed_out(&self, topic: &str, job_id: &str, at: u64) {
        self.handed_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(topic.to_string())
            .or_default()
            .insert(job_id.to_string(), Some(at));
    }

    fn runs(&self, topic: &str, job_id: &str, runs: bool) {
        let mut all = self
            .handed_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(since) = all.get_mut(topic).and_then(|jobs| jobs.get_mut(job_id)) {
            *since = runs.then(|| since.unwrap_or_else(now_ms));
        }
    }

    /// The job is settled, or back in line.
    fn taken_back(&self, topic: &str, job_id: &str) {
        let mut all = self
            .handed_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(jobs) = all.get_mut(topic) {
            jobs.remove(job_id);
            if jobs.is_empty() {
                all.remove(topic);
            }
        }
    }

    /// The jobs of a queue in flight, with since when each one runs.
    fn in_flight(&self, topic: &str) -> HashMap<String, Option<u64>> {
        let all = self
            .handed_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        all.get(topic).cloned().unwrap_or_default()
    }

    fn ready_signal(&self, topic: &str) -> Arc<Notify> {
        self.signals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(topic.to_string())
            .or_default()
            .clone()
    }

    /// Wake every consumer parked on `topic`. Called after the mutation is
    /// visible under the store lock, so a woken consumer's next `dequeue`
    /// observes it.
    fn notify_ready(&self, topic: &str) {
        let mut signals = self.signals.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((topic, signal)) = signals.remove_entry(topic) {
            signal.notify_waiters();
            // It goes back only while a consumer holds it.
            let held = Arc::strong_count(&signal) > 1;
            signals.extend(held.then_some((topic, signal)));
        }
    }
}

#[derive(Debug, Clone)]
pub struct InMemoryStore {
    shared: Arc<SharedStore>,
}

#[derive(Debug, Clone)]
pub struct FileStore {
    shared: Arc<SharedStore>,
}

impl InMemoryStore {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(SharedStore::new(StoreData::default(), None)),
        }
    }
}

impl Default for InMemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl FileStore {
    pub async fn open_dir(path: impl AsRef<Path>, save_interval_ms: u64) -> anyhow::Result<Self> {
        let dir = path.as_ref().to_path_buf();
        std::fs::create_dir_all(&dir).fx::<Write<Jobs>>()?;
        let data = {
            let _directory = DIRECTORY_CHANGES.lock().await;
            load_store(&dir)?
        };
        let snapshot_revision = data.revision;
        let shared = Arc::new(SharedStore::new(data, Some(dir.clone())));
        spawn_compactor(
            Arc::downgrade(&shared),
            dir,
            save_interval_ms,
            snapshot_revision,
        );
        Ok(Self { shared })
    }
}

#[async_trait]
impl QueueStore for InMemoryStore {
    async fn enqueue(&self, topic: &str, payload: Value) -> anyhow::Result<String> {
        enqueue(&self.shared, topic, payload, WrittenBy::Publisher).await
    }

    async fn enqueue_call(&self, queue: &str, envelope: Value) -> anyhow::Result<String> {
        enqueue(&self.shared, queue, envelope, WrittenBy::Worker).await
    }

    async fn dequeue(&self, topic: &str) -> anyhow::Result<Option<Job>> {
        dequeue(&self.shared, topic).await
    }

    async fn ack_job(&self, topic: &str, job_id: &str) -> anyhow::Result<()> {
        ack(&self.shared, topic, job_id).await
    }

    async fn nack_job(
        &self,
        topic: &str,
        job: Job,
        max_retries: u32,
        backoff_ms: u64,
    ) -> anyhow::Result<()> {
        nack(&self.shared, topic, job, max_retries, backoff_ms).await
    }

    async fn requeue_job(&self, topic: &str, job: Job) -> anyhow::Result<()> {
        requeue(&self.shared, topic, job).await
    }

    fn ready_signal(&self, topic: &str) -> Arc<Notify> {
        self.shared.ready_signal(topic)
    }

    async fn next_ready_delay(&self, topic: &str) -> Option<Duration> {
        next_ready_delay(&self.shared, topic).await
    }

    async fn topic_stats(&self, topic: &str) -> TopicStats {
        topic_stats(&self.shared, topic).await
    }

    async fn dlq_messages(&self, topic: &str, limit: u64) -> Vec<Job> {
        dlq_messages(&self.shared, topic, limit).await
    }

    async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64> {
        redrive_dlq(&self.shared, topic).await
    }

    async fn redrive_dlq_message(&self, topic: &str, job_id: &str) -> anyhow::Result<bool> {
        redrive_dlq_message(&self.shared, topic, job_id).await
    }

    async fn discard_dlq_message(&self, topic: &str, job_id: &str) -> anyhow::Result<bool> {
        discard_dlq_message(&self.shared, topic, job_id).await
    }

    async fn redrive_dlq_messages(
        &self,
        topic: &str,
        job_ids: &[String],
    ) -> anyhow::Result<Vec<String>> {
        redrive_dlq_messages(&self.shared, topic, job_ids).await
    }

    async fn discard_dlq_messages(
        &self,
        topic: &str,
        job_ids: &[String],
    ) -> anyhow::Result<Vec<String>> {
        discard_dlq_messages(&self.shared, topic, job_ids).await
    }

    async fn find_dlq_messages(&self, topic: &str, job_ids: &[String]) -> Vec<Job> {
        find_dlq_messages(&self.shared, topic, job_ids).await
    }

    async fn holding(&self) -> Vec<String> {
        holding(&self.shared).await
    }

    async fn replace_dlq_message(
        &self,
        topic: &str,
        job_id: &str,
        fixed: &FixPayload<'_>,
    ) -> anyhow::Result<bool> {
        replace_dlq_message(&self.shared, topic, job_id, fixed).await
    }

    async fn waiting(&self, topic: &str, look: Look<'_>) -> Waiting {
        waiting(&self.shared, topic, look).await
    }

    fn runs(&self, topic: &str, job_id: &str, runs: bool) {
        self.shared.runs(topic, job_id, runs);
    }
}

#[async_trait]
impl QueueStore for FileStore {
    async fn enqueue(&self, topic: &str, payload: Value) -> anyhow::Result<String> {
        enqueue(&self.shared, topic, payload, WrittenBy::Publisher).await
    }

    async fn enqueue_call(&self, queue: &str, envelope: Value) -> anyhow::Result<String> {
        enqueue(&self.shared, queue, envelope, WrittenBy::Worker).await
    }

    async fn dequeue(&self, topic: &str) -> anyhow::Result<Option<Job>> {
        dequeue(&self.shared, topic).await
    }

    async fn ack_job(&self, topic: &str, job_id: &str) -> anyhow::Result<()> {
        ack(&self.shared, topic, job_id).await
    }

    async fn nack_job(
        &self,
        topic: &str,
        job: Job,
        max_retries: u32,
        backoff_ms: u64,
    ) -> anyhow::Result<()> {
        nack(&self.shared, topic, job, max_retries, backoff_ms).await
    }

    async fn requeue_job(&self, topic: &str, job: Job) -> anyhow::Result<()> {
        requeue(&self.shared, topic, job).await
    }

    fn ready_signal(&self, topic: &str) -> Arc<Notify> {
        self.shared.ready_signal(topic)
    }

    async fn next_ready_delay(&self, topic: &str) -> Option<Duration> {
        next_ready_delay(&self.shared, topic).await
    }

    async fn topic_stats(&self, topic: &str) -> TopicStats {
        topic_stats(&self.shared, topic).await
    }

    async fn dlq_messages(&self, topic: &str, limit: u64) -> Vec<Job> {
        dlq_messages(&self.shared, topic, limit).await
    }

    async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64> {
        redrive_dlq(&self.shared, topic).await
    }

    async fn redrive_dlq_message(&self, topic: &str, job_id: &str) -> anyhow::Result<bool> {
        redrive_dlq_message(&self.shared, topic, job_id).await
    }

    async fn discard_dlq_message(&self, topic: &str, job_id: &str) -> anyhow::Result<bool> {
        discard_dlq_message(&self.shared, topic, job_id).await
    }

    async fn saved_routes(&self) -> anyhow::Result<TopicRoutes> {
        let Some(dir) = &self.shared.file_dir else {
            return Ok(TopicRoutes::new());
        };
        let path = dir.join(ROUTES_FILE_NAME);
        match std::fs::read(&path).fx::<Read<Jobs>>() {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(TopicRoutes::new()),
            // A file with damage must not stop the worker: its jobs are all there.
            bytes => match serde_json::from_slice(&bytes?) {
                Ok(routes) => Ok(routes),
                Err(error) => {
                    let kept = path.with_extension(format!("damaged-{}", now_ms()));
                    std::fs::rename(&path, &kept).fx::<Write<Jobs>>()?;
                    tracing::error!(error = %error, kept = %kept.display(), "the saved subscribers of the topics are damaged: the file is kept under this name, and a message published before a subscriber is back does not reach it");
                    Ok(TopicRoutes::new())
                }
            },
        }
    }

    async fn save_routes(&self, routes: &TopicRoutes) -> anyhow::Result<()> {
        match &self.shared.file_dir {
            Some(dir) => replace_file(dir, ROUTES_FILE_NAME, &serde_json::to_vec(routes)?),
            None => Ok(()),
        }
    }

    async fn redrive_dlq_messages(
        &self,
        topic: &str,
        job_ids: &[String],
    ) -> anyhow::Result<Vec<String>> {
        redrive_dlq_messages(&self.shared, topic, job_ids).await
    }

    async fn discard_dlq_messages(
        &self,
        topic: &str,
        job_ids: &[String],
    ) -> anyhow::Result<Vec<String>> {
        discard_dlq_messages(&self.shared, topic, job_ids).await
    }

    async fn find_dlq_messages(&self, topic: &str, job_ids: &[String]) -> Vec<Job> {
        find_dlq_messages(&self.shared, topic, job_ids).await
    }

    async fn holding(&self) -> Vec<String> {
        holding(&self.shared).await
    }

    async fn replace_dlq_message(
        &self,
        topic: &str,
        job_id: &str,
        fixed: &FixPayload<'_>,
    ) -> anyhow::Result<bool> {
        replace_dlq_message(&self.shared, topic, job_id, fixed).await
    }

    async fn waiting(&self, topic: &str, look: Look<'_>) -> Waiting {
        waiting(&self.shared, topic, look).await
    }

    fn runs(&self, topic: &str, job_id: &str, runs: bool) {
        self.shared.runs(topic, job_id, runs);
    }
}

async fn enqueue(
    shared: &SharedStore,
    topic: &str,
    payload: Value,
    written_by: WrittenBy,
) -> anyhow::Result<String> {
    let now = now_ms();
    let job = Job {
        id: Uuid::new_v4().to_string(),
        payload,
        attempts: 0,
        enqueued_at_ms: now,
        ready_at_ms: now,
        tries: Vec::new(),
        written_by: Some(written_by),
    };
    let id = job.id.clone();
    let mutation = Mutation::Enqueue {
        topic: topic.to_string(),
        job,
    };

    // Nothing applies until the journal line is written, so a rejected publish
    // cannot leave a runnable in-memory "ghost" job.
    let mut data = shared.inner.lock().await;
    commit(shared, &mut data, &mutation)?;
    drop(data);
    shared.notify_ready(topic);
    Ok(id)
}

async fn dequeue(shared: &SharedStore, topic: &str) -> anyhow::Result<Option<Job>> {
    let now = now_ms();
    let mut data = shared.inner.lock().await;
    let Some(job) = data
        .queues
        .get(topic)
        .and_then(|queue| queue.iter().find(|job| job.ready_at_ms <= now))
        .cloned()
    else {
        return Ok(None);
    };
    let mutation = Mutation::Dequeue {
        topic: topic.to_string(),
        job_id: job.id.clone(),
    };
    // A job whose move to in-flight was not journaled is not handed out: it
    // stays waiting, exactly as a restart would find it.
    commit(shared, &mut data, &mutation)?;
    shared.handed_out(topic, &job.id, now);
    Ok(Some(job))
}

async fn ack(shared: &SharedStore, topic: &str, job_id: &str) -> anyhow::Result<()> {
    let mutation = Mutation::Ack {
        topic: topic.to_string(),
        job_id: job_id.to_string(),
    };
    settle(shared, topic, job_id, &mutation).await
}

/// Commits what takes a job out of flight. Whoever settles one that isn't there
/// any more comes too late: what came first holds, or a message that was
/// delivered would be delivered again.
async fn settle(
    shared: &SharedStore,
    topic: &str,
    job_id: &str,
    mutation: &Mutation,
) -> anyhow::Result<()> {
    // Under the lock to the end: handed out again, it begins again.
    let mut data = shared.inner.lock().await;
    let running = data.inflight.get(topic);
    if running.is_some_and(|jobs| jobs.iter().any(|job| job.id == job_id)) {
        commit(shared, &mut data, mutation)?;
        shared.taken_back(topic, job_id);
    }
    Ok(())
}

async fn nack(
    shared: &SharedStore,
    topic: &str,
    mut job: Job,
    max_retries: u32,
    backoff_ms: u64,
) -> anyhow::Result<()> {
    job.attempts = job.attempts.saturating_add(1);
    let retrying = job.attempts < max_retries;
    if retrying {
        let delay = exponential_backoff_ms(backoff_ms, job.attempts);
        job.ready_at_ms = now_ms().saturating_add(delay);
    }
    let id = job.id.clone();
    let mutation = Mutation::Nack {
        topic: topic.to_string(),
        job,
        retrying,
    };
    settle(shared, topic, &id, &mutation).await?;
    if retrying {
        // The retry is delayed, but waiters must still learn the queue's new
        // earliest due time so they can arm a timer for it.
        shared.notify_ready(topic);
    }
    Ok(())
}

async fn requeue(shared: &SharedStore, topic: &str, mut job: Job) -> anyhow::Result<()> {
    job.ready_at_ms = now_ms();
    let id = job.id.clone();
    let mutation = Mutation::Requeue {
        topic: topic.to_string(),
        job,
    };
    settle(shared, topic, &id, &mutation).await?;
    shared.notify_ready(topic);
    Ok(())
}

async fn next_ready_delay(shared: &SharedStore, topic: &str) -> Option<Duration> {
    let data = shared.inner.lock().await;
    let earliest = data
        .queues
        .get(topic)?
        .iter()
        .map(|job| job.ready_at_ms)
        .min()?;
    Some(Duration::from_millis(earliest.saturating_sub(now_ms())))
}

fn remove_inflight(data: &mut StoreData, topic: &str, job_id: &str) {
    let jobs = data.inflight.entry(topic.to_string()).or_default();
    jobs.retain(|job| job.id != job_id);
    if jobs.is_empty() {
        data.inflight.remove(topic);
    }
}

async fn topic_stats(shared: &SharedStore, topic: &str) -> TopicStats {
    let data = shared.inner.lock().await;
    let mut stats = data.stats.get(topic).cloned().unwrap_or_default();
    let held = shared.in_flight(topic);
    let held = held.values().filter(|since| since.is_none()).count();
    stats.depth = (data.queues.get(topic).map_or(0, VecDeque::len) + held) as u64;
    stats.dlq_depth = data.dlqs.get(topic).map_or(0, |q| q.len() as u64);
    stats
}

async fn dlq_messages(shared: &SharedStore, topic: &str, limit: u64) -> Vec<Job> {
    let data = shared.inner.lock().await;
    data.dlqs
        .get(topic)
        .map(|jobs| jobs.iter().take(limit as usize).cloned().collect())
        .unwrap_or_default()
}

async fn redrive_dlq(shared: &SharedStore, topic: &str) -> anyhow::Result<u64> {
    let mutation = Mutation::RedriveDlq {
        topic: topic.to_string(),
        ready_at_ms: now_ms(),
    };
    let count = {
        let mut data = shared.inner.lock().await;
        let count = data.dlqs.get(topic).map_or(0, |jobs| jobs.len() as u64);
        commit(shared, &mut data, &mutation)?;
        count
    };
    if count > 0 {
        shared.notify_ready(topic);
    }
    Ok(count)
}

async fn redrive_dlq_message(
    shared: &SharedStore,
    topic: &str,
    job_id: &str,
) -> anyhow::Result<bool> {
    let mutation = Mutation::RedriveDlqMessage {
        topic: topic.to_string(),
        job_id: job_id.to_string(),
        ready_at_ms: now_ms(),
    };
    {
        let mut data = shared.inner.lock().await;
        if !dlq_contains(&data, topic, job_id) {
            return Ok(false);
        }
        commit(shared, &mut data, &mutation)?;
    }
    shared.notify_ready(topic);
    Ok(true)
}

async fn discard_dlq_message(
    shared: &SharedStore,
    topic: &str,
    job_id: &str,
) -> anyhow::Result<bool> {
    let mut data = shared.inner.lock().await;
    if !dlq_contains(&data, topic, job_id) {
        return Ok(false);
    }
    let mutation = Mutation::DiscardDlqMessage {
        topic: topic.to_string(),
        job_id: job_id.to_string(),
    };
    commit(shared, &mut data, &mutation)?;
    Ok(true)
}

/// The ids of `asked` that are dead letters of `topic`, once each, in the
/// order they were asked.
fn dlq_present(data: &StoreData, topic: &str, asked: &[String]) -> Vec<String> {
    let mut there: HashSet<&str> = data
        .dlqs
        .get(topic)
        .into_iter()
        .flatten()
        .map(|job| job.id.as_str())
        .collect();
    asked
        .iter()
        .filter(|id| there.remove(id.as_str()))
        .cloned()
        .collect()
}

async fn redrive_dlq_messages(
    shared: &SharedStore,
    topic: &str,
    job_ids: &[String],
) -> anyhow::Result<Vec<String>> {
    let found = {
        let mut data = shared.inner.lock().await;
        let found = dlq_present(&data, topic, job_ids);
        if found.is_empty() {
            return Ok(found);
        }
        let mutation = Mutation::RedriveDlqMessages {
            topic: topic.to_string(),
            job_ids: found.clone(),
            ready_at_ms: now_ms(),
        };
        commit(shared, &mut data, &mutation)?;
        found
    };
    shared.notify_ready(topic);
    Ok(found)
}

async fn discard_dlq_messages(
    shared: &SharedStore,
    topic: &str,
    job_ids: &[String],
) -> anyhow::Result<Vec<String>> {
    let mut data = shared.inner.lock().await;
    let found = dlq_present(&data, topic, job_ids);
    if !found.is_empty() {
        let mutation = Mutation::DiscardDlqMessages {
            topic: topic.to_string(),
            job_ids: found.clone(),
        };
        commit(shared, &mut data, &mutation)?;
    }
    Ok(found)
}

async fn find_dlq_messages(shared: &SharedStore, topic: &str, job_ids: &[String]) -> Vec<Job> {
    let asked: HashSet<&str> = job_ids.iter().map(String::as_str).collect();
    let data = shared.inner.lock().await;
    data.dlqs
        .get(topic)
        .into_iter()
        .flatten()
        .filter(|job| asked.contains(job.id.as_str()))
        .cloned()
        .collect()
}

async fn holding(shared: &SharedStore) -> Vec<String> {
    let data = shared.inner.lock().await;
    let waiting = data.queues.iter().filter(|(_, jobs)| !jobs.is_empty());
    let dead = data.dlqs.iter().filter(|(_, jobs)| !jobs.is_empty());
    let mut names = waiting
        .map(|(name, _)| name)
        .chain(dead.map(|(name, _)| name))
        .cloned()
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

async fn replace_dlq_message(
    shared: &SharedStore,
    topic: &str,
    job_id: &str,
    fixed: &FixPayload<'_>,
) -> anyhow::Result<bool> {
    {
        let mut data = shared.inner.lock().await;
        let Some(job) = data
            .dlqs
            .get(topic)
            .and_then(|jobs| jobs.iter().rfind(|job| job.id == job_id))
        else {
            return Ok(false);
        };
        let mutation = Mutation::ReplaceDlqMessage {
            topic: topic.to_string(),
            job_id: job_id.to_string(),
            payload: fixed(job)?,
            ready_at_ms: now_ms(),
        };
        commit(shared, &mut data, &mutation)?;
    }
    shared.notify_ready(topic);
    Ok(true)
}

async fn waiting(shared: &SharedStore, topic: &str, look: Look<'_>) -> Waiting {
    let (limit, ids) = match look {
        Look::First(limit) => (limit, None),
        Look::Ids(ids) => (usize::MAX, Some(ids.iter().collect::<HashSet<_>>())),
    };
    let now = now_ms();
    let data = shared.inner.lock().await;
    let queue = data.queues.get(topic);
    let mut later = queue
        .into_iter()
        .flatten()
        .filter(|job| job.ready_at_ms > now)
        .collect::<Vec<_>>();
    later.sort_by_key(|job| job.ready_at_ms);
    let ready = queue
        .into_iter()
        .flatten()
        .filter(|job| job.ready_at_ms <= now);
    let since = shared.in_flight(topic);
    let in_flight = data.inflight.get(topic).into_iter().flatten();
    // Handed out before the ones in line: they go first.
    let (held, running): (Vec<_>, Vec<_>) =
        in_flight.partition(|job| since.get(&job.id) == Some(&None));
    let line = || queue.into_iter().flatten().chain(held.iter().copied());
    Waiting {
        running: running.iter().map(|job| job.id.clone()).collect(),
        running_since: since.values().copied().flatten().min(),
        waiting: line().count() as u64,
        retrying: line().filter(|job| job.attempts > 0).count() as u64,
        jobs: later
            .into_iter()
            .chain(held.iter().copied())
            .chain(ready)
            .filter(|job| ids.as_ref().is_none_or(|ids| ids.contains(&job.id)))
            .take(limit)
            .cloned()
            .collect(),
    }
}

fn dlq_contains(data: &StoreData, topic: &str, job_id: &str) -> bool {
    data.dlqs
        .get(topic)
        .is_some_and(|jobs| jobs.iter().any(|job| job.id == job_id))
}

/// The only code that changes a [`StoreData`]: the live path and replay share
/// it. A missing target is not an error, because a failed append can leave a
/// gap in the journal.
fn apply(data: &mut StoreData, mutation: &Mutation) {
    match mutation {
        Mutation::Enqueue { topic, job } => {
            data.queues
                .entry(topic.clone())
                .or_default()
                .push_back(job.clone());
            sync_depths(data, topic);
        }
        Mutation::Dequeue { topic, job_id } => {
            let queue = data.queues.entry(topic.clone()).or_default();
            let place = queue.iter().position(|job| job.id == *job_id);
            let job = place.and_then(|place| queue.remove(place));
            if queue.is_empty() {
                data.queues.remove(topic);
            }
            if let Some(job) = job {
                data.inflight.entry(topic.clone()).or_default().push(job);
                sync_depths(data, topic);
            }
        }
        Mutation::Ack { topic, job_id } => {
            remove_inflight(data, topic, job_id);
            data.stats.entry(topic.clone()).or_default().delivered += 1;
        }
        Mutation::Nack {
            topic,
            job,
            retrying,
        } => {
            remove_inflight(data, topic, &job.id);
            if *retrying {
                data.queues
                    .entry(topic.clone())
                    .or_default()
                    .push_back(job.clone());
            } else {
                data.dlqs
                    .entry(topic.clone())
                    .or_default()
                    .push(job.clone());
                data.stats.entry(topic.clone()).or_default().failed += 1;
            }
            sync_depths(data, topic);
        }
        Mutation::Requeue { topic, job } => {
            remove_inflight(data, topic, &job.id);
            data.queues
                .entry(topic.clone())
                .or_default()
                .push_front(job.clone());
            sync_depths(data, topic);
        }
        Mutation::RedriveDlq { topic, ready_at_ms } => {
            let jobs = data.dlqs.remove(topic).unwrap_or_default();
            put_back(data, topic, jobs, *ready_at_ms);
        }
        Mutation::RedriveDlqMessage {
            topic,
            job_id,
            ready_at_ms,
        } => {
            let jobs = take_dlq_messages(data, topic, from_ref(job_id));
            put_back(data, topic, jobs, *ready_at_ms);
        }
        Mutation::DiscardDlqMessage { topic, job_id } => {
            take_dlq_messages(data, topic, from_ref(job_id));
            sync_depths(data, topic);
        }
        Mutation::RedriveDlqMessages {
            topic,
            job_ids,
            ready_at_ms,
        } => {
            let jobs = take_dlq_messages(data, topic, job_ids);
            put_back(data, topic, jobs, *ready_at_ms);
        }
        Mutation::DiscardDlqMessages { topic, job_ids } => {
            take_dlq_messages(data, topic, job_ids);
            sync_depths(data, topic);
        }
        Mutation::ReplaceDlqMessage {
            topic,
            job_id,
            payload,
            ready_at_ms,
        } => {
            let mut jobs = take_dlq_messages(data, topic, from_ref(job_id));
            for job in &mut jobs {
                job.payload = payload.clone();
            }
            put_back(data, topic, jobs, *ready_at_ms);
        }
    }
}

/// Puts dead letters back in the queue, as new ones, in this order.
fn put_back(data: &mut StoreData, topic: &str, jobs: Vec<Job>, ready_at_ms: u64) {
    for mut job in jobs {
        job.attempts = 0;
        job.tries.clear();
        job.ready_at_ms = ready_at_ms;
        let queue = data.queues.entry(topic.to_string()).or_default();
        queue.push_back(job);
        sync_depths(data, topic);
    }
}

/// Takes them out in one pass, and gives them in the order of `job_ids`. A gap
/// in the journal can leave a job there two times: the last one is given, which
/// has what somebody replaced in it.
fn take_dlq_messages(data: &mut StoreData, topic: &str, job_ids: &[String]) -> Vec<Job> {
    let place: HashMap<&str, usize> = job_ids
        .iter()
        .enumerate()
        .map(|(place, id)| (id.as_str(), place))
        .collect();
    let asked = |job: &mut Job| place.contains_key(job.id.as_str());
    let mut taken: Vec<Job> = data
        .dlqs
        .get_mut(topic)
        .into_iter()
        .flat_map(|jobs| jobs.extract_if(.., asked))
        .collect();
    taken.reverse();
    taken.sort_by_key(|job| place[job.id.as_str()]);
    taken.dedup_by_key(|job| place[job.id.as_str()]);
    taken
}

fn sync_depths(data: &mut StoreData, topic: &str) {
    let depth = data.queues.get(topic).map_or(0, |queue| queue.len() as u64);
    let dlq_depth = data.dlqs.get(topic).map_or(0, |jobs| jobs.len() as u64);
    let stats = data.stats.entry(topic.to_string()).or_default();
    stats.depth = depth;
    stats.dlq_depth = dlq_depth;
}

/// Journal `mutation`, then apply it. Nothing changes when the append fails, so
/// the live state never runs ahead of what a restart replays: the error tells
/// the caller the transition did not happen.
fn commit(shared: &SharedStore, data: &mut StoreData, mutation: &Mutation) -> anyhow::Result<()> {
    let revision = data.revision.saturating_add(1);
    append_journal(shared, revision, mutation)?;
    apply(data, mutation);
    data.revision = revision;
    Ok(())
}

fn append_journal(shared: &SharedStore, revision: u64, mutation: &Mutation) -> anyhow::Result<()> {
    let Some(dir) = &shared.file_dir else {
        return Ok(());
    };
    let mut line = vec![b'\n'];
    serde_json::to_writer(&mut line, &JournalEntry { revision, mutation })?;
    let path = dir.join(JOURNAL_FILE_NAME);
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    // Opened per append: a held handle would keep writing into a directory that
    // has been replaced instead of failing.
    let mut file = match options.open(&path).fx::<Write<Jobs>>() {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            std::fs::create_dir_all(dir).fx::<Write<Jobs>>()?;
            options.open(&path).fx::<Write<Jobs>>()?
        }
        file => file?,
    };
    file.write_all(&line).fx::<Write<Jobs>>()?;
    Ok(())
}

/// Well above [`crate::functions::MAX_DATA_DEPTH`]: a file written before that
/// limit can hold deeper jobs. The bound keeps the recursion within a thread's
/// stack.
const MAX_STORED_DEPTH: usize = 512;

fn read_stored<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    if nesting(bytes) <= MAX_STORED_DEPTH {
        reader.disable_recursion_limit();
    }
    let value = T::deserialize(&mut reader)?;
    reader.end()?;
    Ok(value)
}

/// The most arrays and objects open at once in `json`.
fn nesting(json: &[u8]) -> usize {
    let (mut open, mut most) = (0_usize, 0);
    let (mut in_string, mut escaped) = (false, false);
    for &byte in json {
        if in_string {
            in_string = escaped || byte != b'"';
            escaped = !escaped && byte == b'\\';
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                open += 1;
                most = most.max(open);
            }
            b']' | b'}' => open = open.saturating_sub(1),
            _ => {}
        }
    }
    most
}

fn load_store(dir: &Path) -> anyhow::Result<StoreData> {
    let snapshot = dir.join(STORE_FILE_NAME);
    let has_snapshot = snapshot.exists();
    let mut data: StoreData = if has_snapshot {
        read_stored(&std::fs::read(snapshot).fx::<Read<Jobs>>()?)?
    } else {
        StoreData::default()
    };
    let mut journals = journal_segments(dir)?
        .into_iter()
        .map(|(_, path)| path)
        .collect::<Vec<_>>();
    let active = dir.join(JOURNAL_FILE_NAME);
    if active.exists() {
        journals.push(active);
    }
    for journal in &journals {
        replay_journal(&mut data, journal)?;
    }
    let restores_jobs = !data.inflight.is_empty();
    // A previous process can only leave entries in `inflight` by terminating
    // before ack/nack. Restore them ahead of waiting jobs so they are delivered
    // again in their original dequeue order.
    for (topic, mut jobs) in std::mem::take(&mut data.inflight) {
        let queue = data.queues.entry(topic.clone()).or_default();
        while let Some(mut job) = jobs.pop() {
            job.ready_at_ms = now_ms();
            queue.push_front(job);
        }
        data.stats.entry(topic).or_default().depth = queue.len() as u64;
    }
    let told = tell_who_wrote(&mut data);
    // The next replay starts from this snapshot, so it must hold the restored
    // order and who wrote each job, and only then can the journals it covers go.
    if !has_snapshot || !journals.is_empty() || restores_jobs || told {
        write_snapshot(dir, &data)?;
        for journal in &journals {
            std::fs::remove_file(journal).fx::<Delete<Jobs>>()?;
        }
    }
    Ok(data)
}

/// Jobs of a version that didn't keep who wrote them: the ones in an envelope
/// were calls to it, and still are, or the queues would lose what waits in them
/// over the update. Whether there were any. From then on each says it itself.
fn tell_who_wrote(data: &mut StoreData) -> bool {
    let waiting = data.queues.values_mut().flatten();
    let mut told = false;
    for job in waiting.chain(data.dlqs.values_mut().flatten()) {
        if job.written_by.is_none() {
            job.written_by = Some(match has_envelope(&job.payload) {
                true => WrittenBy::Worker,
                false => WrittenBy::Publisher,
            });
            told = true;
        }
    }
    told
}

fn replay_journal(data: &mut StoreData, path: &Path) -> anyhow::Result<()> {
    let bytes = std::fs::read(path).fx::<Read<Jobs>>()?;
    for line in bytes.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        let entry: JournalEntry<Mutation> = match read_stored(line) {
            Ok(entry) => entry,
            Err(error) if error.is_eof() => {
                tracing::warn!(path = %path.display(), "ignoring a queue journal line cut short by a failed write or a crash");
                continue;
            }
            Err(error) => anyhow::bail!(
                "unreadable entry in queue journal {}: {error}",
                path.display()
            ),
        };
        if entry.revision > data.revision {
            apply(data, &entry.mutation);
            data.revision = entry.revision;
        }
    }
    Ok(())
}

/// Rotated journal segments by revision, oldest first.
fn journal_segments(dir: &Path) -> std::io::Result<Vec<(u64, PathBuf)>> {
    let prefix = format!("{JOURNAL_FILE_NAME}.");
    let mut segments = Vec::new();
    for entry in std::fs::read_dir(dir).fx::<Read<Jobs>>()? {
        let entry = entry?;
        let revision = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix))
            .and_then(|revision| revision.parse().ok());
        if let Some(revision) = revision {
            segments.push((revision, entry.path()));
        }
    }
    segments.sort();
    Ok(segments)
}

fn rotate_journal(dir: &Path, revision: u64) -> std::io::Result<()> {
    let segment = dir.join(format!("{JOURNAL_FILE_NAME}.{revision}"));
    // A retry at an unchanged revision: the segment holds the entries, and the
    // active file can only hold what a rejected publish left.
    if segment.exists() {
        return Ok(());
    }
    let renamed = std::fs::rename(dir.join(JOURNAL_FILE_NAME), segment).fx::<Write<Jobs>>();
    match renamed {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn write_snapshot(dir: &Path, data: &StoreData) -> anyhow::Result<()> {
    replace_file(dir, STORE_FILE_NAME, &serde_json::to_vec(data)?)
}

/// Write the file `name` in one step: a reader finds the old bytes or the new.
fn replace_file(dir: &Path, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir).fx::<Write<Jobs>>()?;
    let tmp = dir.join(format!("{name}.tmp"));
    std::fs::write(&tmp, bytes).fx::<Write<Jobs>>()?;
    std::fs::rename(tmp, dir.join(name)).fx::<Write<Jobs>>()?;
    Ok(())
}

/// Fold the journal into the snapshot every `save_interval_ms` until the store
/// is dropped.
fn spawn_compactor(
    store: Weak<SharedStore>,
    dir: PathBuf,
    save_interval_ms: u64,
    mut snapshot_revision: u64,
) {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(Duration::from_millis(save_interval_ms.max(1)));
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // The first tick completes immediately; compaction starts one interval in.
        ticks.tick().await;
        loop {
            ticks.tick().await;
            let _directory = DIRECTORY_CHANGES.lock().await;
            let Some(shared) = store.upgrade() else {
                return;
            };
            match compact(&shared, &dir, snapshot_revision).await {
                Ok(revision) => snapshot_revision = revision,
                Err(error) => {
                    tracing::warn!(error = %error, "queue store compaction failed; keeping the journal and retrying on the next tick");
                }
            }
        }
    });
}

/// Returns the revision the snapshot on disk now holds. The rotation and the
/// clone happen under the store lock so the segment holds exactly the entries
/// up to that revision; nothing else in here blocks mutations.
async fn compact(shared: &SharedStore, dir: &Path, snapshot_revision: u64) -> anyhow::Result<u64> {
    let data = {
        let data = shared.inner.lock().await;
        if data.revision == snapshot_revision {
            return Ok(snapshot_revision);
        }
        rotate_journal(dir, data.revision)?;
        data.clone()
    };
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        write_snapshot(&dir, &data)?;
        for (revision, path) in journal_segments(&dir)? {
            if revision <= data.revision {
                std::fs::remove_file(path).fx::<Delete<Jobs>>()?;
            }
        }
        Ok(data.revision)
    })
    .await?
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time is before UNIX_EPOCH")
        .as_millis() as u64
}

fn exponential_backoff_ms(backoff_ms: u64, attempts: u32) -> u64 {
    backoff_ms.saturating_mul(2_u64.saturating_pow(attempts.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::builtin::BuiltinAdapter;
    use crate::test_invoker::{TestInvoker, test_invoker};
    use serde_json::json;
    use std::future::Future;
    use std::pin::Pin;
    use tokio::time::{Duration, sleep};

    type StoreFuture = Pin<Box<dyn Future<Output = Arc<dyn QueueStore>> + Send>>;

    fn temp_store_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("queue_store_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    async fn for_each_backend<F>(test: F)
    where
        F: Fn(Arc<dyn QueueStore>) -> StoreFuture,
    {
        test(Arc::new(InMemoryStore::new())).await;
        let dir = temp_store_dir();
        let store = Arc::new(FileStore::open_dir(&dir, 5).await.unwrap());
        test(store).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_older_of_two_counts_is_the_greater_one() {
        let at = |at| Counted::At(Reverse(at));
        assert_eq!(at(1_000).max(at(2_000)), at(1_000));
        assert_eq!(at(2_000).max(at(1_000)), at(1_000));
        assert_eq!(Counted::Now.max(at(1_000)), at(1_000));
        assert_eq!(Counted::Never.max(at(1_000)), Counted::Never);
        assert_eq!(Counted::Now.max(Counted::Now), Counted::Now);
        assert_eq!(
            serde_json::to_value(at(1_000)).unwrap(),
            json!({ "At": 1_000 })
        );
    }

    #[test]
    fn a_signal_goes_when_no_consumer_holds_it() {
        let shared = SharedStore::new(StoreData::default(), None);
        let held = shared.ready_signal("demo");
        shared.notify_ready("demo");
        assert!(shared.signals.lock().unwrap().contains_key("demo"));
        drop(held);
        shared.notify_ready("demo");
        assert!(shared.signals.lock().unwrap().is_empty());
    }

    /// Lets messages come, fail, end and come back at random, with failed
    /// writes, compactions cut short and restarts between, and compares what
    /// the store has with `proofs/queue.trace`. `proofs/check.sh` asks the
    /// model in `proofs/Queue.lean`, of which the promises of this queue are
    /// proved, whether it has the same. Regenerate with `UPDATE_PROOFS=1`, and
    /// then run that script.
    #[tokio::test]
    async fn the_store_does_what_the_proven_model_does() {
        const LATER: u64 = 3_600_000;
        let dir = temp_store_dir();
        let open = || FileStore::open_dir(&dir, LATER);
        let mut store = open().await.unwrap();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut any = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        let (mut ids, mut handed_out): (Vec<String>, HashMap<String, Job>) = Default::default();
        let (mut trace, mut places) = (String::new(), [0; 3]);
        for _ in 0..3_000 {
            let some = any(ids.len().clamp(1, 12));
            let some = ids.len().checked_sub(some + 1);
            let id = some.map(|some| ids[some].clone()).unwrap_or_default();
            let some = some.unwrap_or(0);
            let job = handed_out.get(&id).cloned();
            let did = match (any(20), job) {
                (0..=3, _) if places.iter().sum::<usize>() < 8 => {
                    ids.push(store.enqueue("q", json!(ids.len())).await.unwrap());
                    format!("enqueue {}", ids.len() - 1)
                }
                (4..=8, _) => {
                    if let Some(job) = store.dequeue("q").await.unwrap() {
                        handed_out.insert(job.id.clone(), job);
                    }
                    "dequeue".to_string()
                }
                (9..=10, _) => {
                    store.ack_job("q", &id).await.unwrap();
                    format!("ack {some}")
                }
                (11..=13, Some(job)) => {
                    let (retries, first) = (any(4) as u32, [0, 0, 0, LATER][any(4)]);
                    store.nack_job("q", job, retries, first).await.unwrap();
                    format!("nack {some} {retries} {first}")
                }
                (14, Some(job)) => {
                    store.requeue_job("q", job).await.unwrap();
                    format!("requeue {some}")
                }
                (15, _) => {
                    store.redrive_dlq_message("q", &id).await.unwrap();
                    format!("redrive {some}")
                }
                (16, _) => {
                    store.discard_dlq_message("q", &id).await.unwrap();
                    format!("discard {some}")
                }
                // A line cut short, as a full disk leaves it.
                (17, _) => {
                    let mut journal = OpenOptions::new();
                    let journal = journal.create(true).append(true);
                    let mut journal = journal.open(dir.join(JOURNAL_FILE_NAME)).unwrap();
                    journal.write_all(b"\n{\"revision\":9999,\"mutati").unwrap();
                    "failed".to_string()
                }
                (18, _) => {
                    compact(&store.shared, &dir, u64::MAX).await.unwrap();
                    "compact".to_string()
                }
                (19, _) => {
                    let moment = any(3);
                    let data = store.shared.inner.lock().await.clone();
                    if moment > 0 {
                        rotate_journal(&dir, data.revision).unwrap();
                    }
                    if moment > 1 {
                        write_snapshot(&dir, &data).unwrap();
                    }
                    store = open().await.unwrap();
                    format!("killed {moment}")
                }
                _ => continue,
            };
            let data = store.shared.inner.lock().await;
            let now = now_ms();
            let show = |jobs: Vec<&Job>| {
                let jobs = jobs.into_iter().map(|job| {
                    let place = ids.iter().position(|id| *id == job.id).unwrap();
                    let waits = if job.ready_at_ms > now { "+" } else { "" };
                    format!("{place}:{}{waits}", job.attempts)
                });
                jobs.collect::<Vec<_>>().join(" ")
            };
            let waiting = show(data.queues.get("q").into_iter().flatten().collect());
            let in_flight = show(data.inflight.get("q").into_iter().flatten().collect());
            let dead = show(data.dlqs.get("q").into_iter().flatten().collect());
            places = [&waiting, &in_flight, &dead].map(|jobs| jobs.split_whitespace().count());
            trace += &format!("{did} | {waiting} | {in_flight} | {dead}\n");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let kept = concat!(env!("CARGO_MANIFEST_DIR"), "/proofs/queue.trace");
        if std::env::var_os("UPDATE_PROOFS").is_some() {
            std::fs::write(kept, &trace).unwrap();
        }
        let kept = std::fs::read_to_string(kept).unwrap();
        for (place, (kept, did)) in kept.lines().zip(trace.lines()).enumerate() {
            assert_eq!(did, kept, "line {}", place + 1);
        }
        assert_eq!(trace.lines().count(), kept.lines().count());
    }

    #[tokio::test]
    async fn enqueue_dequeue_ack_removes_ready_job() {
        for_each_backend(|store| {
            Box::pin(async move {
                let id = store.enqueue("demo", json!({"x": 1})).await.unwrap();
                let job = store.dequeue("demo").await.unwrap().unwrap();
                assert_eq!(job.id, id);
                assert_eq!(job.payload, json!({"x": 1}));
                store.ack_job("demo", &job.id).await.unwrap();
                assert!(store.dequeue("demo").await.unwrap().is_none());
                assert_eq!(store.topic_stats("demo").await.delivered, 1);
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn nack_requeues_after_exponential_backoff() {
        for_each_backend(|store| {
            Box::pin(async move {
                store.enqueue("demo", json!("job")).await.unwrap();
                let job = store.dequeue("demo").await.unwrap().unwrap();
                // The backoff must dwarf CI scheduling + FileStore persist
                // stalls: the store reads the wall clock, so if more than the
                // backoff elapses between nack and the next dequeue, the job
                // is already ready and the is_none assert flakes.
                store.nack_job("demo", job, 3, 500).await.unwrap();
                assert!(store.dequeue("demo").await.unwrap().is_none());
                sleep(Duration::from_millis(600)).await;
                let retry = store.dequeue("demo").await.unwrap().unwrap();
                assert_eq!(retry.attempts, 1);
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn exhausted_nack_moves_to_dlq() {
        for_each_backend(|store| {
            Box::pin(async move {
                store.enqueue("demo", json!("job")).await.unwrap();
                let job = store.dequeue("demo").await.unwrap().unwrap();
                store.nack_job("demo", job, 1, 1).await.unwrap();
                assert!(store.dequeue("demo").await.unwrap().is_none());
                let messages = store.dlq_messages("demo", 10).await;
                assert_eq!(messages.len(), 1);
                assert_eq!(messages[0].attempts, 1);
                let stats = store.topic_stats("demo").await;
                assert_eq!(stats.dlq_depth, 1);
                assert_eq!(stats.failed, 1);
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn redrive_dlq_moves_all_back_with_attempts_reset() {
        for_each_backend(|store| {
            Box::pin(async move {
                for n in 0..2 {
                    store.enqueue("demo", json!(n)).await.unwrap();
                    let job = store.dequeue("demo").await.unwrap().unwrap();
                    store.nack_job("demo", job, 1, 1).await.unwrap();
                }
                assert_eq!(store.redrive_dlq("demo").await.unwrap(), 2);
                assert!(store.dlq_messages("demo", 10).await.is_empty());
                let first = store.dequeue("demo").await.unwrap().unwrap();
                let second = store.dequeue("demo").await.unwrap().unwrap();
                assert_eq!(first.attempts, 0);
                assert_eq!(second.attempts, 0);
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn redrive_single_dlq_message_operates_by_id() {
        for_each_backend(|store| {
            Box::pin(async move {
                store.enqueue("demo", json!("a")).await.unwrap();
                let job = store.dequeue("demo").await.unwrap().unwrap();
                store.nack_job("demo", job, 1, 1).await.unwrap();
                let id = store.dlq_messages("demo", 10).await[0].id.clone();
                assert!(!store.redrive_dlq_message("demo", "missing").await.unwrap());
                assert!(store.redrive_dlq_message("demo", &id).await.unwrap());
                assert_eq!(store.dequeue("demo").await.unwrap().unwrap().id, id);
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn discard_single_dlq_message_operates_by_id() {
        for_each_backend(|store| {
            Box::pin(async move {
                store.enqueue("demo", json!("a")).await.unwrap();
                let job = store.dequeue("demo").await.unwrap().unwrap();
                store.nack_job("demo", job, 1, 1).await.unwrap();
                let id = store.dlq_messages("demo", 10).await[0].id.clone();
                assert!(!store.discard_dlq_message("demo", "missing").await.unwrap());
                assert!(store.discard_dlq_message("demo", &id).await.unwrap());
                assert!(store.dlq_messages("demo", 10).await.is_empty());
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn topics_and_stats_reflect_depths() {
        for_each_backend(|store| {
            Box::pin(async move {
                store.enqueue("demo", json!("ready")).await.unwrap();
                store.enqueue("demo", json!("still-ready")).await.unwrap();
                store.enqueue("other", json!("ready")).await.unwrap();
                let job = store.dequeue("demo").await.unwrap().unwrap();
                store.nack_job("demo", job, 1, 1).await.unwrap();
                let demo = store.topic_stats("demo").await;
                assert_eq!(demo.depth, 1);
                assert_eq!(demo.dlq_depth, 1);
                store
            })
        })
        .await;
    }

    /// Every mutation that can make a job dequeueable — or move the queue's
    /// earliest due time — wakes consumers parked on the queue's signal.
    #[tokio::test]
    async fn ready_signal_fires_on_every_mutation_that_can_make_a_job_ready() {
        use futures::FutureExt;

        async fn assert_signals<F: Future>(store: &Arc<dyn QueueStore>, what: &str, op: F) {
            let signal = store.ready_signal("demo");
            let notified = signal.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            op.await;
            assert!(
                notified.as_mut().now_or_never().is_some(),
                "{what} must wake consumers parked on the queue"
            );
        }

        for_each_backend(|store| {
            Box::pin(async move {
                assert_signals(&store, "enqueue", async {
                    store.enqueue("demo", json!("a")).await.unwrap();
                })
                .await;
                let job = store.dequeue("demo").await.unwrap().unwrap();
                assert_signals(&store, "retrying nack", async {
                    store.nack_job("demo", job, 3, 10_000).await.unwrap();
                })
                .await;

                // The backed-off "a" is skipped; "b" is the ready job.
                store.enqueue("demo", json!("b")).await.unwrap();
                let job = store.dequeue("demo").await.unwrap().unwrap();
                assert_eq!(job.payload, json!("b"));
                assert_signals(&store, "requeue", async {
                    store.requeue_job("demo", job).await.unwrap();
                })
                .await;

                let job = store.dequeue("demo").await.unwrap().unwrap();
                store.nack_job("demo", job, 1, 1).await.unwrap();
                assert_signals(&store, "dlq redrive", async {
                    assert_eq!(store.redrive_dlq("demo").await.unwrap(), 1);
                })
                .await;

                let job = store.dequeue("demo").await.unwrap().unwrap();
                store.nack_job("demo", job, 1, 1).await.unwrap();
                let id = store.dlq_messages("demo", 1).await[0].id.clone();
                assert_signals(&store, "single-message redrive", async {
                    assert!(store.redrive_dlq_message("demo", &id).await.unwrap());
                })
                .await;
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn next_ready_delay_reports_the_earliest_due_time() {
        for_each_backend(|store| {
            Box::pin(async move {
                assert_eq!(store.next_ready_delay("demo").await, None);
                store.enqueue("demo", json!("job")).await.unwrap();
                assert_eq!(store.next_ready_delay("demo").await, Some(Duration::ZERO));

                let job = store.dequeue("demo").await.unwrap().unwrap();
                store.nack_job("demo", job, 3, 10_000).await.unwrap();
                let due_in = store.next_ready_delay("demo").await.unwrap();
                assert!(
                    due_in > Duration::from_secs(9) && due_in <= Duration::from_secs(10),
                    "a backed-off retry is due after its backoff, got {due_in:?}"
                );

                store.enqueue("demo", json!("ready")).await.unwrap();
                assert_eq!(
                    store.next_ready_delay("demo").await,
                    Some(Duration::ZERO),
                    "a ready job behind a delayed one is due now"
                );
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn file_store_message_survives_restart() {
        let dir = temp_store_dir();
        {
            let store = FileStore::open_dir(&dir, 5).await.unwrap();
            store
                .enqueue("demo", json!({"survives": true}))
                .await
                .unwrap();
        }
        let reopened = FileStore::open_dir(&dir, 5).await.unwrap();
        let job = reopened.dequeue("demo").await.unwrap().unwrap();
        assert_eq!(job.payload, json!({"survives": true}));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn file_store_restores_unacknowledged_jobs_ahead_of_waiting_jobs() {
        let dir = temp_store_dir();
        let first_id = {
            let store = FileStore::open_dir(&dir, 5).await.unwrap();
            let first_id = store.enqueue("demo", json!("first")).await.unwrap();
            store.enqueue("demo", json!("second")).await.unwrap();
            let delivery = store.dequeue("demo").await.unwrap().unwrap();
            assert_eq!(delivery.id, first_id);
            first_id
        };

        let reopened = FileStore::open_dir(&dir, 5).await.unwrap();
        let first = reopened.dequeue("demo").await.unwrap().unwrap();
        let second = reopened.dequeue("demo").await.unwrap().unwrap();
        assert_eq!(first.id, first_id);
        assert_eq!(first.payload, json!("first"));
        assert_eq!(second.payload, json!("second"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn file_store_failed_enqueue_does_not_leave_runnable_job() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, 5).await.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, b"not a directory").unwrap();

        let result = store.enqueue("demo", json!("ghost")).await;
        assert!(result.is_err());
        assert!(store.dequeue("demo").await.unwrap().is_none());
        assert_eq!(store.topic_stats("demo").await.depth, 0);

        let _ = std::fs::remove_file(dir);
    }

    const HUGE_INTERVAL_MS: u64 = 3_600_000;
    /// What a write stopped mid-line leaves in the journal.
    const CUT_SHORT_ENTRY: &[u8] =
        b"\n{\"revision\":2,\"mutation\":{\"Enqueue\":{\"topic\":\"demo\",\"jo";

    async fn state(store: &FileStore) -> StoreData {
        store.shared.inner.lock().await.clone()
    }

    fn snapshot_on_disk(dir: &Path) -> StoreData {
        serde_json::from_slice(&std::fs::read(dir.join(STORE_FILE_NAME)).unwrap()).unwrap()
    }

    async fn payloads_in_order(store: &FileStore, topic: &str) -> Vec<Value> {
        let mut payloads = Vec::new();
        while let Some(job) = store.dequeue(topic).await.unwrap() {
            payloads.push(job.payload);
        }
        payloads
    }

    #[tokio::test]
    async fn every_mutation_replayed_from_the_journal_alone_matches_the_live_store() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        for payload in ["acked", "retried", "requeued", "one", "discarded", "all"] {
            store.enqueue("demo", json!(payload)).await.unwrap();
        }
        let mut many = Vec::new();
        for payload in ["first", "second", "third", "fourth"] {
            store.enqueue("many", json!(payload)).await.unwrap();
            let job = store.dequeue("many").await.unwrap().unwrap();
            many.push(job.id.clone());
            store.nack_job("many", job, 1, 1).await.unwrap();
        }
        store.enqueue("other", json!("untouched")).await.unwrap();

        let acked = store.dequeue("demo").await.unwrap().unwrap();
        store.ack_job("demo", &acked.id).await.unwrap();
        let retried = store.dequeue("demo").await.unwrap().unwrap();
        store.nack_job("demo", retried, 3, 60_000).await.unwrap();
        let requeued = store.dequeue("demo").await.unwrap().unwrap();
        store.requeue_job("demo", requeued).await.unwrap();
        let mut dead = Vec::new();
        for _ in 0..4 {
            let job = store.dequeue("demo").await.unwrap().unwrap();
            dead.push(job.id.clone());
            store.nack_job("demo", job, 1, 1).await.unwrap();
        }
        assert!(store.redrive_dlq_message("demo", &dead[1]).await.unwrap());
        assert!(store.discard_dlq_message("demo", &dead[2]).await.unwrap());
        assert_eq!(store.redrive_dlq("demo").await.unwrap(), 2);
        let back = [many[2].clone(), many[0].clone()];
        assert_eq!(
            store.redrive_dlq_messages("many", &back).await.unwrap(),
            back
        );
        let away = [many[1].clone()];
        assert_eq!(
            store.discard_dlq_messages("many", &away).await.unwrap(),
            away
        );

        let live = state(&store).await;
        assert!(
            live.inflight.is_empty(),
            "restoration must have nothing to do"
        );
        let journal = std::fs::read_to_string(dir.join(JOURNAL_FILE_NAME)).unwrap();
        for variant in [
            "Enqueue",
            "Dequeue",
            "Ack",
            "Nack",
            "Requeue",
            "RedriveDlq",
            "RedriveDlqMessage",
            "DiscardDlqMessage",
            "RedriveDlqMessages",
            "DiscardDlqMessages",
        ] {
            assert!(journal.contains(&format!("\"{variant}\"")), "{variant}");
        }
        assert_eq!(snapshot_on_disk(&dir).revision, 0, "nothing was compacted");
        drop(store);

        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(state(&reopened).await, live);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// One, many, all or a changed one: each goes behind what waits.
    #[tokio::test]
    async fn dead_letters_go_back_behind_what_waits_in_the_order_of_the_calls() {
        for_each_backend(|store| {
            Box::pin(async move {
                let mut ids = Vec::new();
                for payload in ["a", "b", "c", "d", "e"] {
                    ids.push(dead_letter(store.as_ref(), json!(payload)).await);
                }
                store.enqueue("demo", json!("waits")).await.unwrap();
                assert!(store.redrive_dlq_message("demo", &ids[2]).await.unwrap());
                store
                    .replace_dlq_message("demo", &ids[0], &|_| Ok(json!("a, changed")))
                    .await
                    .unwrap();
                let many = [ids[4].clone(), ids[1].clone()];
                store.redrive_dlq_messages("demo", &many).await.unwrap();
                assert_eq!(store.redrive_dlq("demo").await.unwrap(), 1);
                for payload in ["waits", "c", "a, changed", "e", "b", "d"] {
                    let job = store.dequeue("demo").await.unwrap().unwrap();
                    assert_eq!(job.payload, json!(payload));
                }
                store
            })
        })
        .await;
    }

    struct Nobody;

    #[async_trait]
    impl TestInvoker for Nobody {
        async fn call(&self, _: &str, _: Value) -> Result<Option<Value>, String> {
            Ok(None)
        }
    }
    test_invoker!(Nobody);

    /// What the worker answers after it read `journal`, and the file after a
    /// compaction. `known` has a job and a dead letter, `never` had none.
    async fn after(journal: &[Value]) -> (Vec<Value>, StoreData) {
        use crate::adapter::{FunctionQueueConfig, FunctionQueues as _, SwappableAdapter};
        use crate::functions::*;
        use crate::overview::{OverviewInput, Recorder, overview};

        let dir = temp_store_dir();
        let snapshot = json!({
            "revision": 1,
            "queues": { "known": [gap_job("waits")] },
            "dlqs": { "known": [gap_job("dead")] },
            "stats": { "known": { "depth": 1, "dlq_depth": 1, "delivered": 2, "failed": 1 } },
        });
        std::fs::write(dir.join(STORE_FILE_NAME), snapshot.to_string()).unwrap();
        let lines = journal.iter().zip(2..).map(|(mutation, revision)| {
            json!({ "revision": revision, "mutation": mutation }).to_string()
        });
        let lines = lines.collect::<Vec<_>>().join("\n");
        std::fs::write(dir.join(JOURNAL_FILE_NAME), lines).unwrap();

        let store = Arc::new(FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap());
        let builtin = BuiltinAdapter::new(store.clone(), Arc::new(Nobody));
        let config = FunctionQueueConfig::default();
        for queue in ["known", "never"] {
            builtin.setup_function_queue(queue, &config).await.unwrap();
        }
        let adapter = Arc::new(SwappableAdapter::new(Arc::new(builtin), "builtin"));
        let mut answers = vec![
            json!(list_topics(adapter.clone()).await.unwrap()),
            json!(dlq_topics(adapter.clone()).await.unwrap()),
        ];
        for topic in ["known", "never", "nobody"] {
            let topic = json!({ "topic": topic });
            let input = || serde_json::from_value(topic.clone()).unwrap();
            for config in [None, Some(&config)] {
                let stats = topic_stats(adapter.clone(), config, input()).await;
                answers.push(json!(stats.unwrap()));
            }
            let input = serde_json::from_value(topic.clone()).unwrap();
            answers.push(json!(dlq_messages(adapter.clone(), input).await.unwrap()));
        }
        let (rules, own) = (std::collections::BTreeMap::new(), HashSet::new());
        let recorder = Recorder::default();
        let all = overview(adapter, &rules, &recorder, &own, OverviewInput::default());
        answers.push(json!(all.await.unwrap().queues));

        store.enqueue("last", json!(1)).await.unwrap();
        compact(&store.shared, &dir, 0).await.unwrap();
        let mut file = snapshot_on_disk(&dir);
        file.queues.remove("last");
        file.stats
            .retain(|name, stats| name != "last" && *stats != TopicStats::default());
        file.revision = 0;
        let _ = std::fs::remove_dir_all(dir);
        (answers, file)
    }

    fn gap_job(id: &str) -> Value {
        json!({ "id": id, "payload": id, "attempts": 1, "enqueued_at_ms": 1, "ready_at_ms": 1 })
    }

    /// A failed append can leave a gap in the journal: a later line is of a job
    /// that is not there. What the worker says is as if that line did only the
    /// part that it can do, and no empty list goes into the file.
    #[tokio::test]
    async fn a_journal_with_a_gap_leaves_nothing_behind() {
        let as_it_was = after(&[]).await;
        for topic in ["known", "never", "nobody"] {
            let (id, ids, at) = ("gone", ["gone"], 5);
            let mut nothing_to_do = vec![
                json!({ "Dequeue": { "topic": topic, "job_id": id } }),
                json!({ "RedriveDlqMessage": { "topic": topic, "job_id": id, "ready_at_ms": at } }),
                json!({ "RedriveDlqMessages": { "topic": topic, "job_ids": ids, "ready_at_ms": at } }),
                json!({ "ReplaceDlqMessage": { "topic": topic, "job_id": id, "payload": 1, "ready_at_ms": at } }),
                json!({ "DiscardDlqMessage": { "topic": topic, "job_id": id } }),
                json!({ "DiscardDlqMessages": { "topic": topic, "job_ids": ids } }),
            ];
            if topic != "known" {
                nothing_to_do.push(json!({ "RedriveDlq": { "topic": topic, "ready_at_ms": at } }));
            }
            for gap in nothing_to_do {
                assert_eq!(after(std::slice::from_ref(&gap)).await, as_it_was, "{gap}");
            }

            // The end of a job whose start is not in the journal.
            let job = gap_job(id);
            for end in [
                json!({ "Ack": { "topic": topic, "job_id": id } }),
                json!({ "Nack": { "topic": topic, "job": job, "retrying": true } }),
                json!({ "Nack": { "topic": topic, "job": job, "retrying": false } }),
                json!({ "Requeue": { "topic": topic, "job": job } }),
            ] {
                let whole = [
                    json!({ "Enqueue": { "topic": topic, "job": job } }),
                    json!({ "Dequeue": { "topic": topic, "job_id": id } }),
                    end.clone(),
                ];
                let (answers, file) = after(std::slice::from_ref(&end)).await;
                let lists = file.queues.values().map(VecDeque::len);
                let lists = lists.chain(file.dlqs.values().map(Vec::len));
                assert!(lists.min() > Some(0) && file.inflight.is_empty(), "{end}");
                assert_eq!((answers, file), after(&whole).await, "{end}");
            }
        }
    }

    #[tokio::test]
    async fn a_dead_letter_that_is_there_two_times_goes_back_once() {
        for way in ["one", "many", "replace"] {
            let store = InMemoryStore::new();
            let copy = |data: &str| {
                let mut job: Job = serde_json::from_value(gap_job("twice")).unwrap();
                job.payload = json!(data);
                job
            };
            let copies = vec![copy("old"), copy("new")];
            let mut data = store.shared.inner.lock().await;
            data.dlqs.insert("demo".into(), copies);
            drop(data);

            let ids = ["twice".to_string()];
            let as_it_is = |job: &Job| Ok(job.payload.clone());
            match way {
                "one" => assert!(store.redrive_dlq_message("demo", "twice").await.unwrap()),
                "many" => {
                    let back = store.redrive_dlq_messages("demo", &ids).await.unwrap();
                    assert_eq!(back, ids);
                }
                _ => {
                    let replaced = store.replace_dlq_message("demo", "twice", &as_it_is).await;
                    assert!(replaced.unwrap());
                }
            }

            let data = store.shared.inner.lock().await;
            let back: Vec<&Value> = data.queues["demo"].iter().map(|job| &job.payload).collect();
            assert_eq!(back, [&json!("new")], "{way}");
            assert!(data.dlqs["demo"].is_empty(), "{way}");
        }
    }

    #[tokio::test]
    async fn torn_final_journal_line_is_ignored_and_the_store_stays_usable() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        store.enqueue("demo", json!("first")).await.unwrap();
        store.enqueue("demo", json!("second")).await.unwrap();
        drop(store);
        let mut journal = OpenOptions::new()
            .append(true)
            .open(dir.join(JOURNAL_FILE_NAME))
            .unwrap();
        journal.write_all(CUT_SHORT_ENTRY).unwrap();
        drop(journal);

        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(reopened.topic_stats("demo").await.depth, 2);
        reopened.enqueue("demo", json!("third")).await.unwrap();
        drop(reopened);

        let again = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(
            payloads_in_order(&again, "demo").await,
            vec![json!("first"), json!("second"), json!("third")],
            "an entry written after the torn line must survive another reopen"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn current_format_snapshot_without_a_journal_loads_unchanged() {
        let dir = temp_store_dir();
        let fixture = r#"{
  "revision": 7,
  "queues": {
    "demo": [
      { "id": "waiting", "payload": { "n": 1 }, "attempts": 0, "enqueued_at_ms": 1, "ready_at_ms": 1 }
    ]
  },
  "inflight": {
    "demo": [
      { "id": "unacked", "payload": { "n": 0 }, "attempts": 2, "enqueued_at_ms": 1, "ready_at_ms": 1 }
    ]
  },
  "dlqs": {
    "demo": [
      { "id": "dead", "payload": "x", "attempts": 3, "enqueued_at_ms": 1, "ready_at_ms": 1 }
    ]
  },
  "stats": {
    "demo": { "depth": 1, "dlq_depth": 1, "delivered": 4, "failed": 1 }
  }
}"#;
        std::fs::write(dir.join(STORE_FILE_NAME), fixture).unwrap();

        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(state(&store).await.revision, 7);
        assert_eq!(snapshot_on_disk(&dir), state(&store).await);
        assert_eq!(store.dlq_messages("demo", 10).await[0].id, "dead");
        let stats = store.topic_stats("demo").await;
        assert_eq!((stats.delivered, stats.failed), (4, 1));
        let unacked = store.dequeue("demo").await.unwrap().unwrap();
        assert_eq!((unacked.id.as_str(), unacked.attempts), ("unacked", 2));
        assert_eq!(store.dequeue("demo").await.unwrap().unwrap().id, "waiting");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn segments_and_active_journal_replay_in_numeric_order_after_a_crash_before_the_snapshot()
    {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        for n in 0..9 {
            store.enqueue("demo", json!(n)).await.unwrap();
        }
        rotate_journal(&dir, 9).unwrap();
        store.enqueue("demo", json!(9)).await.unwrap();
        rotate_journal(&dir, 10).unwrap();
        store.enqueue("demo", json!(10)).await.unwrap();
        drop(store);

        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(state(&reopened).await.revision, 11);
        assert_eq!(
            payloads_in_order(&reopened, "demo").await,
            (0..=10).map(|n| json!(n)).collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn entries_at_or_below_the_snapshot_revision_are_not_applied_twice() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        store.enqueue("demo", json!("in snapshot")).await.unwrap();
        // A crash between the snapshot rename and the journal delete.
        write_snapshot(&dir, &state(&store).await).unwrap();
        store.enqueue("demo", json!("journal only")).await.unwrap();
        drop(store);

        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(
            payloads_in_order(&reopened, "demo").await,
            vec![json!("in snapshot"), json!("journal only")]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A mutation must not cost a snapshot rewrite: that made the cost grow with
    /// depth until a busy queue could never catch up.
    #[tokio::test]
    async fn enqueues_leave_the_snapshot_untouched_and_grow_only_the_journal() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        let snapshot = std::fs::read(dir.join(STORE_FILE_NAME)).unwrap();
        for n in 0..1000 {
            store.enqueue("demo", json!(n)).await.unwrap();
        }
        assert_eq!(std::fs::read(dir.join(STORE_FILE_NAME)).unwrap(), snapshot);
        let journal = std::fs::read_to_string(dir.join(JOURNAL_FILE_NAME)).unwrap();
        assert_eq!(journal.trim_start().lines().count(), 1000);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn compaction_folds_the_journal_into_the_snapshot_and_skips_when_nothing_moved() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        store.enqueue("demo", json!("job")).await.unwrap();
        store.dequeue("demo").await.unwrap().unwrap();

        let revision = compact(&store.shared, &dir, 0).await.unwrap();
        assert_eq!(revision, 2);
        assert_eq!(snapshot_on_disk(&dir), state(&store).await);
        assert!(!dir.join(JOURNAL_FILE_NAME).exists());
        assert!(journal_segments(&dir).unwrap().is_empty());

        std::fs::remove_file(dir.join(STORE_FILE_NAME)).unwrap();
        assert_eq!(compact(&store.shared, &dir, 2).await.unwrap(), 2);
        assert!(!dir.join(STORE_FILE_NAME).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn failed_snapshot_keeps_the_segment_and_the_next_compaction_recovers() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        store.enqueue("demo", json!("kept")).await.unwrap();
        let blocker = dir.join(format!("{STORE_FILE_NAME}.tmp"));
        std::fs::create_dir(&blocker).unwrap();

        assert!(compact(&store.shared, &dir, 0).await.is_err());
        assert_eq!(snapshot_on_disk(&dir).revision, 0);
        assert_eq!(journal_segments(&dir).unwrap().len(), 1);

        std::fs::remove_dir(&blocker).unwrap();
        assert_eq!(compact(&store.shared, &dir, 0).await.unwrap(), 1);
        assert!(journal_segments(&dir).unwrap().is_empty());
        drop(store);
        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(
            payloads_in_order(&reopened, "demo").await,
            vec![json!("kept")]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// At an unchanged revision the active journal holds only what a rejected
    /// publish left, and renaming that over the segment a failed snapshot kept
    /// would destroy the only copy of those entries.
    #[tokio::test]
    async fn retried_compaction_keeps_the_segment_a_failed_snapshot_left() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        store.enqueue("demo", json!("kept")).await.unwrap();
        let blocker = dir.join(format!("{STORE_FILE_NAME}.tmp"));
        std::fs::create_dir(&blocker).unwrap();

        assert!(compact(&store.shared, &dir, 0).await.is_err());
        std::fs::write(dir.join(JOURNAL_FILE_NAME), CUT_SHORT_ENTRY).unwrap();
        assert!(compact(&store.shared, &dir, 0).await.is_err());
        store.enqueue("demo", json!("later")).await.unwrap();
        drop(store);
        std::fs::remove_dir(&blocker).unwrap();

        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(
            payloads_in_order(&reopened, "demo").await,
            vec![json!("kept"), json!("later")]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A full disk can stop a write mid-line. That publish was rejected, but the
    /// ones acknowledged after it must not be appended onto its partial line.
    #[tokio::test]
    async fn acknowledged_entries_after_a_write_cut_short_survive_a_restart() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        store.enqueue("demo", json!("before")).await.unwrap();
        let mut journal = OpenOptions::new()
            .append(true)
            .open(dir.join(JOURNAL_FILE_NAME))
            .unwrap();
        journal.write_all(CUT_SHORT_ENTRY).unwrap();
        drop(journal);
        store.enqueue("demo", json!("after")).await.unwrap();
        store.enqueue("demo", json!("last")).await.unwrap();
        drop(store);

        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(
            payloads_in_order(&reopened, "demo").await,
            vec![json!("before"), json!("after"), json!("last")]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An update from a version that didn't keep who wrote a job: what waits in
    /// a named queue still runs, and from then on a job's looks say nothing.
    #[tokio::test]
    async fn a_store_of_an_older_version_keeps_its_calls_and_learns_who_wrote_what() {
        let dir = temp_store_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let call = json!({
            "function_id": "harness::turn", "data": {}, "message_id": "m1",
            "max_retries": 3, "backoff_ms": 1,
        });
        let job = |id: &str, payload: &Value| json!({"id": id, "payload": payload, "attempts": 0, "enqueued_at_ms": 1});
        let snapshot = json!({
            "revision": 1, "stats": {}, "dlqs": {"turns": [job("dead", &call)]},
            "queues": {"turns": [job("waits", &call), job("other", &json!({"to": "x"}))]},
            "inflight": {"turns": [job("ran", &call)]},
        });
        std::fs::write(dir.join(STORE_FILE_NAME), snapshot.to_string()).unwrap();
        let entry = json!({
            "revision": 2,
            "mutation": {"Enqueue": {"topic": "turns", "job": job("last", &call)}},
        });
        std::fs::write(dir.join(JOURNAL_FILE_NAME), format!("\n{entry}")).unwrap();

        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        // Published after the update, in the same words.
        store.enqueue("turns", call.clone()).await.unwrap();
        drop(store);
        for _ in 0..2 {
            let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
            let line = store.waiting("turns", Look::First(9)).await.jobs;
            let calls: Vec<bool> = line.iter().map(Job::is_call).collect();
            assert_eq!(calls, [true, true, false, true, false], "{line:?}");
            assert!(store.dlq_messages("turns", 9).await[0].is_call());
        }
        let written = std::fs::read_to_string(dir.join(STORE_FILE_NAME)).unwrap();
        assert_eq!(written.matches("written_by").count(), 6, "{written}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The same where nothing but the snapshot is there, and nothing in it has
    /// to run again: what was learnt is written down at once. A dead letter that
    /// is fixed into the looks of a call then stays a message.
    #[tokio::test]
    async fn what_an_older_snapshot_teaches_outlives_a_crash() {
        let dir = temp_store_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let snapshot = json!({
            "revision": 1, "stats": {}, "queues": {}, "inflight": {},
            "dlqs": {"turns": [{"id": "dead", "payload": {}, "attempts": 0, "enqueued_at_ms": 1}]},
        });
        std::fs::write(dir.join(STORE_FILE_NAME), snapshot.to_string()).unwrap();

        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        let forged = json!({
            "function_id": "harness::turn", "data": {}, "message_id": "m1",
            "max_retries": 3, "backoff_ms": 1,
        });
        let fixed = store
            .replace_dlq_message("turns", "dead", &|_| Ok(forged.clone()))
            .await;
        assert!(fixed.unwrap());
        drop(store);

        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        let line = store.waiting("turns", Look::First(9)).await.jobs;
        assert_eq!(line[0].payload, forged);
        assert!(!line[0].is_call(), "{line:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Replay skips only a line that ends early, so a write cut short at any byte
    /// has to read that way or it would refuse the whole store.
    #[test]
    fn every_prefix_of_a_journal_entry_reads_as_cut_short() {
        let mutation = Mutation::Nack {
            topic: "demo".to_string(),
            job: Job {
                id: "job".to_string(),
                payload: json!({"text": "\"\u{e9}\n\u{1}", "values": [-1.5e3, 0.5, true, null]}),
                attempts: 1,
                enqueued_at_ms: 2,
                ready_at_ms: 3,
                tries: vec![Try {
                    at: 2,
                    took_ms: 1,
                    error: "no \"reply\"\u{e9}".to_string(),
                }],
                written_by: Some(WrittenBy::Worker),
            },
            retrying: true,
        };
        let line = serde_json::to_vec(&JournalEntry {
            revision: 1,
            mutation: &mutation,
        })
        .unwrap();
        assert!(serde_json::from_slice::<JournalEntry<Mutation>>(&line).is_ok());
        for end in 1..line.len() {
            let error = serde_json::from_slice::<JournalEntry<Mutation>>(&line[..end])
                .err()
                .unwrap_or_else(|| panic!("a prefix of {end} bytes parsed"));
            assert!(error.is_eof(), "{end} bytes: {error}");
        }
    }

    /// A complete entry that replay cannot read is not a torn tail: skipping it
    /// would lose an acknowledged job, and deleting the journal would hide that.
    #[tokio::test]
    async fn a_complete_entry_replay_cannot_read_refuses_to_open_and_keeps_the_journal() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        let mut beyond_the_parser_limit = json!(1);
        for _ in 0..MAX_STORED_DEPTH {
            beyond_the_parser_limit = json!([beyond_the_parser_limit]);
        }
        store.enqueue("demo", json!("before")).await.unwrap();
        store
            .enqueue("demo", beyond_the_parser_limit)
            .await
            .unwrap();
        store.enqueue("demo", json!("after")).await.unwrap();
        drop(store);
        let journal = std::fs::read(dir.join(JOURNAL_FILE_NAME)).unwrap();

        assert!(FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.is_err());
        assert_eq!(std::fs::read(dir.join(JOURNAL_FILE_NAME)).unwrap(), journal);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Replay cannot rebuild an order that lives only in memory: a dequeue of a
    /// restored job is a no-op on the snapshot, so a requeue would jump the queue.
    #[tokio::test]
    async fn restored_jobs_keep_their_order_when_one_is_requeued_before_a_restart() {
        let dir = temp_store_dir();
        let job = |id: &str| json!({"id": id, "payload": id, "attempts": 0, "enqueued_at_ms": 1, "ready_at_ms": 1});
        let snapshot = json!({
            "revision": 7,
            "queues": {"demo": [job("waiting")]},
            "inflight": {"demo": [job("r1"), job("r2"), job("r3")]},
            "dlqs": {},
            "stats": {},
        });
        std::fs::write(dir.join(STORE_FILE_NAME), snapshot.to_string()).unwrap();

        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        let first = store.dequeue("demo").await.unwrap().unwrap();
        assert_eq!(first.id, "r1");
        store.requeue_job("demo", first).await.unwrap();
        drop(store);

        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(
            payloads_in_order(&reopened, "demo").await,
            vec![json!("r1"), json!("r2"), json!("r3"), json!("waiting")]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The last compaction of a dropped store outlives the drop, and a reopen
    /// reading the directory under it could fail or miss a segment.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn reopen_right_after_a_drop_waits_for_the_last_compaction() {
        for iteration in 0..200 {
            let dir = temp_store_dir();
            let store = FileStore::open_dir(&dir, 1).await.unwrap();
            for n in 0..10 {
                store.enqueue("demo", json!(n)).await.unwrap();
            }
            if iteration % 2 == 0 {
                sleep(Duration::from_millis(1)).await;
            } else {
                tokio::task::yield_now().await;
            }
            for n in 10..20 {
                store.enqueue("demo", json!(n)).await.unwrap();
            }
            drop(store);

            let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
            assert_eq!(reopened.topic_stats("demo").await.depth, 20);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn open_starts_a_compactor_that_honours_the_interval() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, 1).await.unwrap();
        store.enqueue("demo", json!("job")).await.unwrap();
        tokio::time::timeout(Duration::from_secs(30), async {
            while snapshot_on_disk(&dir).revision == 0 {
                sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the compactor must fold the journal into the snapshot");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn no_reply(at: u64) -> Try {
        Try {
            at,
            took_ms: 30,
            error: "no reply".to_string(),
        }
    }

    async fn dead_letter(store: &dyn QueueStore, payload: Value) -> String {
        let id = store.enqueue("demo", payload).await.unwrap();
        let mut job = store.dequeue("demo").await.unwrap().unwrap();
        job.tries.push(no_reply(7));
        store.nack_job("demo", job, 1, 1).await.unwrap();
        id
    }

    #[tokio::test]
    async fn a_dead_letter_keeps_its_tries_and_a_put_back_begins_without_them() {
        for_each_backend(|store| {
            Box::pin(async move {
                let id = dead_letter(store.as_ref(), json!(1)).await;
                assert_eq!(store.dlq_messages("demo", 1).await[0].tries, [no_reply(7)]);
                assert!(store.redrive_dlq_message("demo", &id).await.unwrap());
                let job = store.dequeue("demo").await.unwrap().unwrap();
                assert_eq!((job.attempts, job.tries.len()), (0, 0));
                store.ack_job("demo", &job.id).await.unwrap();

                dead_letter(store.as_ref(), json!(2)).await;
                assert_eq!(store.redrive_dlq("demo").await.unwrap(), 1);
                let job = store.dequeue("demo").await.unwrap().unwrap();
                assert!(job.tries.is_empty());
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn a_replaced_dead_letter_is_in_line_once_with_its_new_payload() {
        for_each_backend(|store| {
            Box::pin(async move {
                let id = dead_letter(store.as_ref(), json!({"to": "casa-lume"})).await;
                let fixed = json!({"to": "casa-lume.com.br"});
                assert!(
                    store
                        .replace_dlq_message("demo", &id, &|_| Ok(fixed.clone()))
                        .await
                        .unwrap()
                );
                // A second tap finds nothing: the message exists once.
                assert!(
                    !store
                        .replace_dlq_message("demo", &id, &|_| Ok(fixed.clone()))
                        .await
                        .unwrap()
                );
                let stats = store.topic_stats("demo").await;
                assert_eq!((stats.depth, stats.dlq_depth), (1, 0));
                let job = store.dequeue("demo").await.unwrap().unwrap();
                assert_eq!((job.id, job.payload), (id, fixed));
                assert_eq!((job.attempts, job.tries.len()), (0, 0));
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn a_replaced_dead_letter_survives_a_restart_once() {
        let dir = temp_store_dir();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        let id = dead_letter(&store, json!("wrong")).await;
        store
            .replace_dlq_message("demo", &id, &|was| Ok(json!([was.payload, "right"])))
            .await
            .unwrap();
        drop(store);
        let reopened = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        assert_eq!(
            payloads_in_order(&reopened, "demo").await,
            vec![json!(["wrong", "right"])]
        );
        assert_eq!(reopened.topic_stats("demo").await.dlq_depth, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// As many as asked for in one change: in the order asked, and the ones
    /// that are not there said apart.
    #[tokio::test]
    async fn many_dead_letters_go_back_in_order_and_the_gone_are_left_out() {
        for_each_backend(|store| {
            Box::pin(async move {
                let mut ids = Vec::new();
                for i in 0..6 {
                    ids.push(dead_letter(store.as_ref(), json!(i)).await);
                }
                assert!(store.discard_dlq_message("demo", &ids[1]).await.unwrap());
                let asked: Vec<String> = [4, 1, 0, 4, 3].map(|i| ids[i].clone()).to_vec();
                let found = store.redrive_dlq_messages("demo", &asked).await.unwrap();
                assert_eq!(found, [4, 0, 3].map(|i| ids[i].clone()));
                assert_eq!(store.topic_stats("demo").await.dlq_depth, 2);
                for payload in [4, 0, 3] {
                    let job = store.dequeue("demo").await.unwrap().unwrap();
                    assert_eq!(job.payload, json!(payload));
                    assert_eq!((job.attempts, job.tries.len()), (0, 0));
                }
                // Asked again, nothing is there and nothing changes.
                assert!(
                    store
                        .redrive_dlq_messages("demo", &asked)
                        .await
                        .unwrap()
                        .is_empty()
                );
                let last = [ids[5].clone(), ids[0].clone()];
                assert_eq!(store.find_dlq_messages("demo", &last).await.len(), 1);
                let gone = store.discard_dlq_messages("demo", &last).await.unwrap();
                assert_eq!(gone, [ids[5].clone()]);
                let left = store.dlq_messages("demo", 9).await;
                assert_eq!(
                    left.iter().map(|job| &job.id).collect::<Vec<_>>(),
                    [&ids[2]]
                );
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn a_refused_fix_leaves_the_dead_letter_as_it_was() {
        for_each_backend(|store| {
            Box::pin(async move {
                let id = dead_letter(store.as_ref(), json!("wrong")).await;
                let refused = store
                    .replace_dlq_message("demo", &id, &|_| anyhow::bail!("not like this"))
                    .await;
                assert!(refused.unwrap_err().to_string().contains("not like this"));
                let dead = store.dlq_messages("demo", 9).await;
                assert_eq!((dead.len(), &dead[0].payload), (1, &json!("wrong")));
                assert_eq!(dead[0].tries, [no_reply(7)]);
                assert_eq!(store.topic_stats("demo").await.depth, 0);
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn a_queue_that_holds_something_is_known_by_name() {
        for_each_backend(|store| {
            Box::pin(async move {
                dead_letter(store.as_ref(), json!(1)).await;
                store.enqueue("line", json!(1)).await.unwrap();
                store.enqueue("done", json!(1)).await.unwrap();
                let job = store.dequeue("done").await.unwrap().unwrap();
                store.ack_job("done", &job.id).await.unwrap();
                assert_eq!(store.holding().await, ["demo", "line"]);
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn one_handed_out_that_does_not_run_yet_waits() {
        for_each_backend(|store| {
            Box::pin(async move {
                let all = || async { store.waiting("demo", Look::First(9)).await };
                let depth = || async { store.topic_stats("demo").await.depth };
                for payload in ["first", "second", "third"] {
                    store.enqueue("demo", json!(payload)).await.unwrap();
                }
                let first = store.dequeue("demo").await.unwrap().unwrap();
                let second = store.dequeue("demo").await.unwrap().unwrap();
                assert_eq!((all().await.waiting, depth().await), (1, 1));

                // It keeps its place: before the ones not handed out.
                store.runs("demo", &first.id, false);
                let now = all().await;
                assert_eq!(now.running, std::slice::from_ref(&second.id));
                assert_eq!((now.waiting, depth().await), (2, 2));
                let line: Vec<_> = now.jobs.iter().map(|job| job.payload.clone()).collect();
                assert_eq!(line, ["first", "third"]);
                store.runs("demo", &second.id, false);
                assert_eq!((all().await.running_since, depth().await), (None, 3));

                // It is nobody else's meanwhile, and runs from when it does.
                let third = store.dequeue("demo").await.unwrap().unwrap();
                assert_eq!(third.payload, "third");
                store.ack_job("demo", &third.id).await.unwrap();
                let before = now_ms();
                store.runs("demo", &first.id, true);
                let since = all().await.running_since.unwrap();
                assert!(since >= before);
                tokio::time::sleep(Duration::from_millis(5)).await;
                store.runs("demo", &first.id, true);
                assert_eq!(all().await.running_since, Some(since));

                // Settled or back in line, there is nothing to say of it.
                store.ack_job("demo", &first.id).await.unwrap();
                store.requeue_job("demo", second.clone()).await.unwrap();
                store.runs("demo", &first.id, false);
                store.runs("demo", &second.id, true);
                let now = all().await;
                assert_eq!((now.running.len(), now.waiting), (0, 1));
                assert_eq!((now.running_since, depth().await), (None, 1));
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn waiting_says_since_when_the_oldest_one_runs() {
        for_each_backend(|store| {
            Box::pin(async move {
                let since = || async {
                    let all = store.waiting("demo", Look::First(0)).await;
                    (all.running.len(), all.running_since)
                };
                for payload in ["first", "second", "third"] {
                    store.enqueue("demo", json!(payload)).await.unwrap();
                }
                assert_eq!(since().await, (0, None));
                let before = now_ms();
                let first = store.dequeue("demo").await.unwrap().unwrap();
                let between = now_ms();
                tokio::time::sleep(Duration::from_millis(5)).await;
                let second = store.dequeue("demo").await.unwrap().unwrap();
                let (running, oldest) = since().await;
                assert_eq!(running, 2);
                assert!((before..=between).contains(&oldest.unwrap()));
                // The one that began later is the oldest once the first is done.
                store.ack_job("demo", &first.id).await.unwrap();
                assert!(since().await.1.unwrap() > between);
                // Taken again, it begins again.
                store.requeue_job("demo", second).await.unwrap();
                assert_eq!(since().await, (0, None));
                tokio::time::sleep(Duration::from_millis(5)).await;
                let again = now_ms();
                let second = store.dequeue("demo").await.unwrap().unwrap();
                assert!(since().await.1.unwrap() >= again);
                store.nack_job("demo", second, 1, 0).await.unwrap();
                assert_eq!(since().await, (0, None));
                store
            })
        })
        .await;
    }

    #[tokio::test]
    async fn waiting_says_what_runs_and_what_is_tried_next() {
        for_each_backend(|store| {
            Box::pin(async move {
                for payload in ["later", "sooner", "runs"] {
                    store.enqueue("demo", json!(payload)).await.unwrap();
                }
                for backoff in [90_000, 60_000] {
                    let mut job = store.dequeue("demo").await.unwrap().unwrap();
                    job.tries.push(no_reply(7));
                    store.nack_job("demo", job, 5, backoff).await.unwrap();
                }
                let runs = store.dequeue("demo").await.unwrap().unwrap().id;
                store.enqueue("demo", json!("in line")).await.unwrap();

                let all = store.waiting("demo", Look::First(10)).await;
                assert_eq!((all.waiting, all.retrying), (3, 2));
                assert_eq!(all.running, [runs]);
                let payloads = |waiting: &Waiting| {
                    waiting
                        .jobs
                        .iter()
                        .map(|job| job.payload.clone())
                        .collect::<Vec<_>>()
                };
                assert_eq!(payloads(&all), ["sooner", "later", "in line"]);
                assert_eq!(all.jobs[0].tries.len(), 1);
                let one = store.waiting("demo", Look::First(1)).await;
                assert_eq!((one.waiting, payloads(&one)), (3, vec![json!("sooner")]));
                // By its id, one is found however far back it is.
                let last = [all.jobs[2].id.clone(), "nope".to_string()];
                let found = store.waiting("demo", Look::Ids(&last)).await;
                assert_eq!(
                    (found.waiting, payloads(&found)),
                    (3, vec![json!("in line")])
                );
                let none = store.waiting("nothing", Look::First(10)).await;
                assert_eq!(none, Waiting::default());
                store
            })
        })
        .await;
    }

    /// A store from before the tries were kept reads as it did.
    #[tokio::test]
    async fn a_dead_letter_from_before_has_no_tries() {
        let dir = temp_store_dir();
        let job = json!({"id": "old", "payload": 1, "attempts": 5, "enqueued_at_ms": 9, "ready_at_ms": 9});
        let snapshot = json!({
            "revision": 1, "queues": {}, "dlqs": {"demo": [job.clone()]}, "stats": {},
        });
        std::fs::write(dir.join(STORE_FILE_NAME), snapshot.to_string()).unwrap();
        let store = FileStore::open_dir(&dir, HUGE_INTERVAL_MS).await.unwrap();
        let read = store.dlq_messages("demo", 1).await.remove(0);
        assert!(read.tries.is_empty());
        // And without them it is written as it was, with who wrote it.
        let mut written = job;
        written["written_by"] = json!("publisher");
        assert_eq!(serde_json::to_value(read).unwrap(), written);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nesting_counts_no_bracket_inside_a_string() {
        assert_eq!(nesting(br#"{"a\"[[":["]{\\",{}]}"#), 3);
    }
}
