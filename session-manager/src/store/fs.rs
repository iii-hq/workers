//! Filesystem backend: one append-only JSONL file per session.
//!
//! Layout: `<data_dir>/<encoded_session_id>.jsonl`, where the encoding
//! passes `[A-Za-z0-9._-]` through and percent-encodes every other
//! byte (session ids are caller-supplied via `session::ensure`, so the
//! encoding both keeps filenames portable and blocks path traversal).
//!
//! Every record is one line, discriminated by `type`:
//!
//! ```json
//! {"type":"meta","meta":{ ...SessionMeta }}
//! {"type":"entry","entry":{ ...SessionEntry }}
//! {"type":"leaf","entry_id":"e_..."}          // "settled":true from a snapshot
//! {"type":"append","entry":{ ...SessionEntry },"meta":{ ...SessionMeta }}
//! ```
//!
//! Mutations append (meta rewrites, entry writes/updates, leaf moves);
//! replay is last-wins per key, so the newest meta / entry revision /
//! leaf pointer is authoritative. Deleting a session removes its file.
//!
//! A streamed reply appends one revision per update. When the stream ends
//! (its final write), a file mostly made of superseded revisions is
//! rewritten with only its live records ([`FsStore::consolidate`]). Loading
//! prunes the same way, which migrates files older versions wrote.
//!
//! Attachments are not part of the log. Each one is a pair of files under
//! `<data_dir>/attachments/<encoded_session_id>/`:
//! `<attachment_id>.bin` (the bytes) and `<attachment_id>.json` (the
//! `AttachmentMeta`), both written atomically (tmp + rename), metadata
//! last so a listed attachment always has its bytes. Deleting a session
//! removes the folder. An index from attachment id to the sessions holding
//! it (`attachment_owners`, for lookup by id alone) is built by one walk of
//! `attachments/` on first use and kept by every put and delete.
//!
//! A lazy per-session cache makes reads cheap: the file is replayed on
//! first access and kept write-through afterwards. Appends are serialized
//! here because several bridged services can share this worker as their
//! storage authority. A truncated trailing line (crash
//! mid-append) is tolerated with a warning; malformed lines are
//! warn-and-skipped.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{CommitAppendResult, SessionStore, StoreError};
use crate::types::{AgentMessage, AttachmentMeta, SessionEntry, SessionMeta};

/// One JSONL line.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Record {
    Meta {
        meta: SessionMeta,
    },
    Entry {
        entry: SessionEntry,
    },
    Leaf {
        entry_id: Option<String>,
        /// Written by a snapshot when no legacy append was pending: the
        /// leaf does not start one. Omitted when false, so other leaf
        /// lines keep their bytes; a version that does not know it starts
        /// one, as before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        settled: bool,
    },
    Append {
        entry: SessionEntry,
        meta: SessionMeta,
    },
    Commit {
        entry_id: String,
    },
}

/// Materialized state of one session file.
#[derive(Debug, Default, Clone, PartialEq)]
struct LoadedSession {
    meta: Option<SessionMeta>,
    entries: BTreeMap<String, SessionEntry>,
    leaf: Option<String>,
    committed: BTreeSet<String>,
    pending_legacy_append: bool,
}

impl LoadedSession {
    fn is_empty(&self) -> bool {
        self.meta.is_none() && self.entries.is_empty() && self.leaf.is_none()
    }

    fn apply(&mut self, record: Record) {
        match record {
            Record::Meta { meta } => {
                self.meta = Some(meta);
                if self.pending_legacy_append {
                    self.mark_active_path_committed();
                    self.pending_legacy_append = false;
                }
            }
            Record::Entry { entry } => {
                self.entries.insert(entry.id().to_string(), entry);
            }
            Record::Leaf { entry_id, settled } => {
                self.leaf = entry_id;
                self.pending_legacy_append = !settled;
            }
            Record::Append { entry, meta } => {
                let id = entry.id().to_string();
                self.entries.insert(id.clone(), entry);
                self.leaf = Some(id.clone());
                self.meta = Some(meta);
                self.committed.insert(id);
                self.pending_legacy_append = false;
            }
            Record::Commit { entry_id } => {
                self.committed.insert(entry_id);
            }
        }
    }

    /// Mark the active path committed, as a legacy multi-write append
    /// (entry, leaf, meta) implies. Only ids that have an entry: a leaf
    /// whose entry was deleted must not come back committed, or a later
    /// commit of a re-added entry with that id would be taken as done.
    fn mark_active_path_committed(&mut self) {
        for id in self.active_path_to_commit() {
            self.committed.insert(id);
        }
    }

    /// The ids [`Self::mark_active_path_committed`] commits: from the leaf
    /// up through parents, to the first one already committed, missing, or
    /// seen before (a parent cycle in a damaged file).
    fn active_path_to_commit(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut cursor = self.leaf.as_deref();
        while let Some(id) = cursor {
            let Some(entry) = self.entries.get(id) else {
                break;
            };
            if self.committed.contains(id) || !seen.insert(id) {
                break;
            }
            cursor = entry.parent_id();
        }
        seen.into_iter().map(str::to_string).collect()
    }

    /// All live records, in a stable replayable order. The leaf goes last
    /// and carries whether a legacy append is pending (`settled`), so the
    /// flag replays as it was even with no meta after it.
    fn snapshot_records(&self) -> Vec<Record> {
        let mut records = Vec::with_capacity(self.entries.len() + 2);
        if let Some(meta) = &self.meta {
            records.push(Record::Meta { meta: meta.clone() });
        }
        for entry in self.entries.values() {
            records.push(Record::Entry {
                entry: entry.clone(),
            });
        }
        for entry_id in &self.committed {
            records.push(Record::Commit {
                entry_id: entry_id.clone(),
            });
        }
        if self.leaf.is_some() {
            records.push(Record::Leaf {
                entry_id: self.leaf.clone(),
                settled: !self.pending_legacy_append,
            });
        }
        records
    }

    /// The size of the file [`FsStore::write_snapshot`] writes for this
    /// state: what a prune would leave.
    fn snapshot_bytes(&self) -> u64 {
        self.snapshot_records()
            .iter()
            .map(|record| serde_json::to_vec(record).map_or(0, |line| line.len() as u64 + 1))
            .sum()
    }

    /// Whether replaying [`Self::snapshot_records`] gives back exactly this
    /// state, so a file rewritten from it loses nothing.
    fn snapshot_is_faithful(&self) -> bool {
        let mut replayed = LoadedSession::default();
        for record in self.snapshot_records() {
            replayed.apply(record);
        }
        replayed == *self
    }
}

/// A pruned copy of a session file, removed when dropped. Once renamed
/// into place, the remove finds nothing. So a copy is never left behind,
/// even when the load that wrote it is cancelled and its result dropped.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %self.0.display(), error = %e, "could not remove temporary session file");
        }
    }
}

/// Whether `entry` is an assistant reply still streaming (its final write,
/// which sets the stop reason, has not landed yet).
fn is_streaming(entry: &SessionEntry) -> bool {
    matches!(
        entry,
        SessionEntry::Message { message, .. }
            if matches!(**message, AgentMessage::Assistant { streaming: true, .. })
    )
}

fn with_parent(entry: &SessionEntry, parent_id: Option<String>) -> SessionEntry {
    match entry {
        SessionEntry::Message {
            id,
            timestamp,
            revision,
            origin,
            message,
            ..
        } => SessionEntry::Message {
            id: id.clone(),
            parent_id,
            timestamp: *timestamp,
            revision: *revision,
            origin: origin.clone(),
            message: message.clone(),
        },
        SessionEntry::Custom {
            id,
            timestamp,
            revision,
            origin,
            custom_type,
            data,
            ..
        } => SessionEntry::Custom {
            id: id.clone(),
            parent_id,
            timestamp: *timestamp,
            revision: *revision,
            origin: origin.clone(),
            custom_type: custom_type.clone(),
            data: data.clone(),
        },
    }
}

/// Encode a session id into a safe filename stem: `[A-Za-z0-9._-]`
/// pass through, everything else becomes `%XX` (uppercase hex).
pub fn encode_session_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'-' => out.push(byte as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Inverse of [`encode_session_id`]. `None` for malformed escapes.
pub fn decode_session_id(stem: &str) -> Option<String> {
    let bytes = stem.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let hex = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Test seam: runs on the blocking thread after a replay has read its file
/// and before the result reaches the cache, so a test can park one replay
/// while another caller gets there first.
#[cfg(test)]
type ReplayHook = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

/// How much session data the cache keeps loaded, counted in JSONL bytes of
/// the live records (see [`FsStore::replay_file`]). Past it, the least
/// recently used sessions are dropped and replayed again when next touched.
/// The session in use always stays, so a single session larger than this
/// is still loaded whole.
// ponytail: counts serialized bytes, not heap bytes (parsed records take a
// few times more); make it a config key if a host needs another size.
const CACHE_BUDGET_BYTES: u64 = 256 * 1024 * 1024;

/// The live size of a session file: what its loaded state holds, in JSONL
/// bytes. Superseded revisions and metas do not count.
///
/// Keeps a running total, updated by each replaced size, so a write costs
/// O(1) whatever the session holds: streaming revisions and appends never
/// rescan the other entries.
#[derive(Debug, Default)]
struct LiveSizes {
    /// Size of each live entry's last record, as replayed or written. An
    /// `append` record counts here without its embedded meta.
    entries: HashMap<String, u64>,
    /// Size of the current meta: its last `meta` record, or the meta part
    /// of its last `append`. A large draft lives here.
    meta: u64,
    /// The sum of `entries` plus `meta`. Change those only through the
    /// methods below, which keep it.
    total: u64,
}

impl LiveSizes {
    fn total(&self) -> u64 {
        self.total
    }

    /// Set one entry's size, replacing its previous one.
    fn set_entry(&mut self, id: &str, len: u64) {
        let old = match self.entries.get_mut(id) {
            Some(slot) => std::mem::replace(slot, len),
            None => {
                self.entries.insert(id.to_string(), len);
                0
            }
        };
        self.total = self.total - old + len;
    }

    /// Set the meta's size, replacing its previous one.
    fn set_meta(&mut self, len: u64) {
        self.total = self.total - self.meta + len;
        self.meta = len;
    }

    /// Account for one record of the file, `len` bytes long. Each entry and
    /// the meta keep only their latest size.
    fn record(&mut self, record: &Record, len: u64) {
        match record {
            Record::Meta { .. } => self.set_meta(len),
            Record::Entry { entry } => self.set_entry(entry.id(), len),
            Record::Append { entry, meta } => {
                let meta_len = json_len(meta);
                self.set_meta(meta_len);
                self.set_entry(entry.id(), len.saturating_sub(meta_len));
            }
            Record::Leaf { .. } | Record::Commit { .. } => {}
        }
        #[cfg(test)]
        self.assert_consistent();
    }

    /// The live sizes of the file [`FsStore::write_snapshot`] writes for
    /// `session`: what a snapshot rewrite, prune or consolidation leaves.
    fn of_snapshot(session: &LoadedSession) -> Self {
        let mut sizes = Self::default();
        for record in session.snapshot_records() {
            sizes.record(&record, json_len(&record) + 1);
        }
        sizes
    }

    /// Drop what `session` no longer holds.
    fn retain_live(&mut self, session: &LoadedSession) {
        let mut dropped = 0;
        self.entries.retain(|id, len| {
            let live = session.entries.contains_key(id);
            if !live {
                dropped += *len;
            }
            live
        });
        self.total -= dropped;
        if session.meta.is_none() {
            self.set_meta(0);
        }
        #[cfg(test)]
        self.assert_consistent();
    }

    /// The running total matches a full recount.
    #[cfg(test)]
    fn assert_consistent(&self) {
        assert_eq!(
            self.total,
            self.entries.values().sum::<u64>() + self.meta,
            "LiveSizes running total drifted from a recount"
        );
    }
}

/// Serialized JSON length of `value`, without building the string.
fn json_len(value: &impl Serialize) -> u64 {
    struct Count(u64);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len() as u64;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    match serde_json::to_writer(&mut count, value) {
        Ok(()) => count.0,
        Err(_) => 0,
    }
}

/// A session file at least this big is pruned (see [`PRUNE_LIVE_RATIO`]):
/// when a streamed reply ends (see [`FsStore::consolidate`]), and when a
/// file an older version wrote is loaded (see [`FsStore::loaded`]).
const PRUNE_MIN_FILE_BYTES: u64 = 1024 * 1024;
/// Prune when the file is more than this many times the size of its
/// snapshot (all live records: meta, entries, commits and leaf).
const PRUNE_LIVE_RATIO: u64 = 2;

/// What [`FsStore::replay_file`] found.
#[derive(Default)]
struct Replayed {
    session: LoadedSession,
    /// Live sizes: each live entry's last record and the current meta.
    sizes: LiveSizes,
    file_bytes: u64,
    /// Rewriting the file from `session` keeps everything and saves at least
    /// half of it: big enough, no line skipped, the snapshot replays to the
    /// same state, and every live record re-serializes to the same bytes.
    prune: bool,
}

/// One cached session, with what the eviction needs.
struct Slot {
    session: LoadedSession,
    sizes: LiveSizes,
    /// `sizes.total()`: the session's live size.
    bytes: u64,
    /// `Cache::clock` at the last touch; the smallest is evicted first.
    used: u64,
    /// Changes whenever the file is replaced (a snapshot rewrite) or the
    /// session is cached again. A consolidation started at one epoch puts
    /// its copy in place only if the epoch is still the same.
    epoch: u64,
}

/// The session cache: write-through, bounded by `budget` (see
/// [`CACHE_BUDGET_BYTES`]).
struct Cache {
    slots: HashMap<String, Slot>,
    bytes: u64,
    budget: u64,
    clock: u64,
    /// How many times each session was evicted. A replay notes this before
    /// it reads the file and publishes only if it did not change: an
    /// eviction in between may have dropped writes made after that read,
    /// and the stale state must not come back (see [`FsStore::loaded`]).
    evictions: HashMap<String, u64>,
    /// Source of [`Slot::epoch`].
    epochs: u64,
}

impl Cache {
    fn new(budget: u64) -> Self {
        Self {
            slots: HashMap::new(),
            bytes: 0,
            budget,
            clock: 0,
            evictions: HashMap::new(),
            epochs: 0,
        }
    }

    fn next_epoch(&mut self) -> u64 {
        self.epochs += 1;
        self.epochs
    }

    fn epoch(&self, session_id: &str) -> Option<u64> {
        self.slots.get(session_id).map(|slot| slot.epoch)
    }

    fn evictions(&self, session_id: &str) -> u64 {
        self.evictions.get(session_id).copied().unwrap_or(0)
    }

    /// The cached session, marked as just used.
    fn touch(&mut self, session_id: &str) -> Option<&mut LoadedSession> {
        self.clock += 1;
        let slot = self.slots.get_mut(session_id)?;
        slot.used = self.clock;
        Some(&mut slot.session)
    }

    /// The cached session of a caller that got this guard from
    /// [`FsStore::loaded`], which leaves it present.
    fn session(&mut self, session_id: &str) -> &mut LoadedSession {
        &mut self
            .slots
            .get_mut(session_id)
            .expect("FsStore::loaded leaves the session cached")
            .session
    }

    fn insert(&mut self, session_id: &str, session: LoadedSession, sizes: LiveSizes) {
        self.clock += 1;
        let bytes = sizes.total();
        self.bytes += bytes;
        let epoch = self.next_epoch();
        self.slots.insert(
            session_id.to_string(),
            Slot {
                session,
                sizes,
                bytes,
                used: self.clock,
                epoch,
            },
        );
        self.evict_over_budget(session_id);
    }

    /// Account for a record just appended to a cached session's file. An
    /// entry record replaces that entry's size (a revision can grow it); a
    /// meta (or the meta inside an `append`) replaces the meta's size (a
    /// draft can grow it). Leaf and commit records add nothing.
    fn wrote(&mut self, session_id: &str, record: &Record, written: u64) {
        if let Some(slot) = self.slots.get_mut(session_id) {
            slot.sizes.record(record, written);
            let bytes = slot.sizes.total();
            self.bytes = self.bytes - slot.bytes + bytes;
            slot.bytes = bytes;
        }
        self.evict_over_budget(session_id);
    }

    /// Account for a file replaced by a snapshot rewrite or a
    /// consolidation: the session's live sizes become `sizes`, those of the
    /// new file's records (entries and a meta no longer held stop counting;
    /// the current meta still counts), and the file is a new one (a new
    /// epoch).
    fn rewrote(&mut self, session_id: &str, sizes: LiveSizes) {
        let epoch = self.next_epoch();
        if let Some(slot) = self.slots.get_mut(session_id) {
            slot.epoch = epoch;
            slot.sizes = sizes;
            let bytes = slot.sizes.total();
            self.bytes = self.bytes - slot.bytes + bytes;
            slot.bytes = bytes;
        }
    }

    /// Drop least recently used sessions until the budget holds, never
    /// `keep` (the session its caller is about to use).
    // ponytail: linear scan per eviction; fine for thousands of sessions,
    // an ordered index if it ever shows in profiles.
    fn evict_over_budget(&mut self, keep: &str) {
        while self.bytes > self.budget {
            let Some(victim) = self
                .slots
                .iter()
                .filter(|(id, _)| id.as_str() != keep)
                .min_by_key(|(_, slot)| slot.used)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            let slot = self.slots.remove(&victim).expect("victim is cached");
            self.bytes -= slot.bytes;
            *self.evictions.entry(victim).or_default() += 1;
        }
    }
}

pub struct FsStore {
    dir: PathBuf,
    cache: Mutex<Cache>,
    /// attachment id -> the sessions holding it (a fork copies attachments
    /// under the same id), sorted. `None` until the first lookup walks the
    /// attachment folders; afterwards put/delete keep it current.
    attachment_index: Mutex<Option<HashMap<String, Vec<String>>>>,
    #[cfg(test)]
    after_replay: Option<ReplayHook>,
    #[cfg(test)]
    before_commit: Option<ReplayHook>,
    #[cfg(test)]
    after_mutation_write: Option<ReplayHook>,
    #[cfg(test)]
    after_snapshot_write: Option<ReplayHook>,
    #[cfg(test)]
    before_consolidation_swap: Option<ReplayHook>,
}

impl FsStore {
    /// Open (and create if needed) the data directory.
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)
            .map_err(|e| StoreError(format!("create data_dir {}: {e}", dir.display())))?;
        Self::remove_temporary_files(&dir);
        Ok(Self {
            dir,
            cache: Mutex::new(Cache::new(CACHE_BUDGET_BYTES)),
            attachment_index: Mutex::new(None),
            #[cfg(test)]
            after_replay: None,
            #[cfg(test)]
            before_commit: None,
            #[cfg(test)]
            after_mutation_write: None,
            #[cfg(test)]
            after_snapshot_write: None,
            #[cfg(test)]
            before_consolidation_swap: None,
        })
    }

    /// Remove `<session>.jsonl.*.tmp` files a crash left between a
    /// snapshot write and its rename. Nothing else writes the directory
    /// before the store opens, so none of them is in use.
    fn remove_temporary_files(dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.ends_with(".tmp") && name.contains(".jsonl.") {
                drop(TempFile(entry.path()));
            }
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn file_path(&self, session_id: &str) -> PathBuf {
        self.dir
            .join(format!("{}.jsonl", encode_session_id(session_id)))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Replay a session file into a [`LoadedSession`]. Missing file ->
    /// empty state. Malformed lines (incl. a truncated trailing line
    /// from a crash mid-append) are skipped with a warning.
    ///
    /// The file is read one line at a time: a transcript can be several GB,
    /// and holding it whole as a `String` next to its parsed records
    /// doubled the peak. A line that is not valid UTF-8 is skipped like any
    /// other malformed line, rather than failing the whole session.
    ///
    /// Also measures the live size (the bytes of each entry's last record
    /// and of the current meta: see [`LiveSizes`]) and decides whether the
    /// file may be pruned (see [`Replayed`]). A file of streamed replies is
    /// mostly superseded revisions, so the live size can be a small part of
    /// the file (14 MB of a 3.7 GB one seen live).
    fn replay_file(path: &Path, session_id: &str) -> Result<Replayed, StoreError> {
        Self::replay_prefix(path, session_id, u64::MAX)
    }

    /// [`Self::replay_file`] over the first `limit` bytes of the file only:
    /// a consolidation replays the file as it was when the stream ended,
    /// while later appends may land past that point.
    fn replay_prefix(path: &Path, session_id: &str, limit: u64) -> Result<Replayed, StoreError> {
        let read_err = |e: std::io::Error| StoreError(format!("read {}: {e}", path.display()));
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Replayed::default());
            }
            Err(e) => return Err(read_err(e)),
        };
        let file_bytes = file.metadata().map_err(read_err)?.len().min(limit);

        let mut reader = std::io::BufReader::new(file.take(limit));
        let mut loaded = LoadedSession::default();
        let mut sizes = LiveSizes::default();
        // Where each record that can be live was last seen: (offset, len).
        let mut entry_at: HashMap<String, (u64, u64)> = HashMap::new();
        let mut meta_at = None;
        // Records with effects no later record replaces: all are checked.
        let mut lasting_at = Vec::new();
        let mut skipped = 0usize;
        let mut line = Vec::new();
        let mut number = 0usize;
        let mut offset = 0u64;
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line).map_err(read_err)?;
            if read == 0 {
                break;
            }
            let at = (offset, read as u64);
            offset += read as u64;
            number += 1;
            if line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice::<Record>(&line) {
                Ok(record) => {
                    sizes.record(&record, read as u64);
                    match &record {
                        Record::Entry { entry } => {
                            entry_at.insert(entry.id().to_string(), at);
                        }
                        // An append also moves the leaf and commits its
                        // entry, effects later records may not replace.
                        Record::Append { entry, .. } => {
                            entry_at.insert(entry.id().to_string(), at);
                            meta_at = Some(at);
                            lasting_at.push(at);
                        }
                        Record::Meta { .. } => {
                            meta_at = Some(at);
                            // It commits a pending legacy append: lasting,
                            // and so are the entry records whose parents
                            // chose the path it commits.
                            if loaded.pending_legacy_append {
                                lasting_at.push(at);
                                lasting_at.extend(
                                    loaded
                                        .active_path_to_commit()
                                        .iter()
                                        .filter_map(|id| entry_at.get(id).copied()),
                                );
                            }
                        }
                        // A leaf move can commit a path (legacy append).
                        Record::Leaf { .. } => lasting_at.push(at),
                        Record::Commit { .. } => lasting_at.push(at),
                    }
                    loaded.apply(record);
                }
                Err(e) => {
                    skipped += 1;
                    tracing::warn!(
                        session_id,
                        line = number,
                        error = %e,
                        "skipping malformed session record (possibly a truncated tail)"
                    );
                }
            }
        }
        let live_at: Vec<(u64, u64)> = loaded
            .entries
            .keys()
            .filter_map(|id| entry_at.get(id).copied())
            .collect();
        sizes.retain_live(&loaded);
        // The size check counts the whole snapshot (meta, leaf and commits
        // too), so a file that is mostly one large meta is not rewritten
        // to the same size on each load.
        let prune = file_bytes >= PRUNE_MIN_FILE_BYTES
            && skipped == 0
            && !loaded.is_empty()
            && loaded.snapshot_bytes().saturating_mul(PRUNE_LIVE_RATIO) < file_bytes
            && loaded.snapshot_is_faithful()
            && {
                let mut lines: BTreeSet<(u64, u64)> = live_at.into_iter().collect();
                lines.extend(meta_at);
                lines.extend(lasting_at);
                // The handle the replay read: if another reader prunes the
                // path meanwhile, these offsets still match this file.
                Self::lines_round_trip(&mut reader.into_inner().into_inner(), path, &lines)?
            };
        Ok(Replayed {
            session: loaded,
            sizes,
            file_bytes,
            prune,
        })
    }

    /// Whether each line at `(offset, len)` re-serializes to the same bytes.
    /// One that does not holds something this version does not model (a
    /// field added by a newer one, say), and rewriting it would drop that.
    /// Only the live records are checked: what a prune drops is gone anyway.
    fn lines_round_trip(
        file: &mut std::fs::File,
        path: &Path,
        lines: &BTreeSet<(u64, u64)>,
    ) -> Result<bool, StoreError> {
        let read_err = |e: std::io::Error| StoreError(format!("read {}: {e}", path.display()));
        let mut line = Vec::new();
        for &(offset, len) in lines {
            line.resize(len as usize, 0);
            file.seek(SeekFrom::Start(offset))
                .and_then(|_| file.read_exact(&mut line))
                .map_err(read_err)?;
            let exact = serde_json::from_slice::<Record>(&line)
                .ok()
                .and_then(|record| serde_json::to_vec(&record).ok())
                .is_some_and(|bytes| bytes == line.trim_ascii());
            if !exact {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The meta a full replay of the file would end with, read without
    /// replaying it: the last parseable record that carries a meta (`meta`
    /// or `append`), found by reading the file backwards in chunks. Nothing
    /// clears a meta except a snapshot rewrite, which leaves no meta line,
    /// so the last one is the replay's. Missing file -> `None`.
    ///
    /// `list_metas` uses this for sessions not in the cache, so listing
    /// sessions neither parses every transcript nor keeps them all in
    /// memory: the newest record of an active session is usually an
    /// `append`, which ends the scan within the first chunk.
    fn last_meta(path: &Path) -> Result<Option<SessionMeta>, StoreError> {
        // An append that repairs a truncated tail shortens the file, so a
        // scan begun before it can read past the new end. That scan starts
        // over against the file as it is now.
        let mut attempts = 0;
        loop {
            match Self::scan_last_meta(path) {
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && attempts < 3 => {
                    attempts += 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                result => {
                    return result.map_err(|e| StoreError(format!("read {}: {e}", path.display())));
                }
            }
        }
    }

    fn scan_last_meta(path: &Path) -> std::io::Result<Option<SessionMeta>> {
        const CHUNK: u64 = 64 * 1024;

        let mut file = std::fs::File::open(path)?;
        let mut end = file.metadata()?.len();
        // The pieces of a line whose start is in a chunk not read yet, in
        // the order read (so the latest piece in the file comes first).
        // Kept apart and joined once the line is whole: appending each new
        // chunk to them would copy a long line once per chunk.
        let mut tail: Vec<Vec<u8>> = Vec::new();
        let whole = |head: &[u8], tail: &mut Vec<Vec<u8>>| -> Option<SessionMeta> {
            if tail.is_empty() {
                return Self::meta_in(head);
            }
            let mut line = head.to_vec();
            for piece in tail.drain(..).rev() {
                line.extend_from_slice(&piece);
            }
            Self::meta_in(&line)
        };
        loop {
            let start = end.saturating_sub(CHUNK);
            let mut chunk = vec![0; (end - start) as usize];
            file.seek(SeekFrom::Start(start))?;
            file.read_exact(&mut chunk)?;
            let mut cursor = chunk.len();
            while let Some(newline) = chunk[..cursor].iter().rposition(|byte| *byte == b'\n') {
                if let Some(meta) = whole(&chunk[newline + 1..cursor], &mut tail) {
                    return Ok(Some(meta));
                }
                cursor = newline;
            }
            if start == 0 {
                // What is left is the file's first line, now complete.
                return Ok(whole(&chunk[..cursor], &mut tail));
            }
            chunk.truncate(cursor);
            tail.push(chunk);
            end = start;
        }
    }

    /// The meta one JSONL line carries, if it is a record with one.
    /// Blank and malformed lines carry none, as in a replay.
    fn meta_in(line: &[u8]) -> Option<SessionMeta> {
        /// Only the `meta` field is decoded; an entry is skipped unbuilt.
        #[derive(Deserialize)]
        struct MetaOnly {
            meta: Option<SessionMeta>,
        }
        if line.trim_ascii().is_empty() {
            return None;
        }
        serde_json::from_slice::<MetaOnly>(line).ok()?.meta?;
        // Only a line that carries a meta is decoded in full, and only a
        // record replay would accept counts (an `append` without its
        // `entry` is rejected there, so here too).
        match serde_json::from_slice::<Record>(line).ok()? {
            Record::Meta { meta } | Record::Append { meta, .. } => Some(meta),
            _ => None,
        }
    }

    /// Run `f` against the loaded (cached) state of a session,
    /// replaying the file on first access.
    async fn with_loaded<T>(
        &self,
        session_id: &str,
        f: impl FnOnce(&mut LoadedSession) -> T,
    ) -> Result<T, StoreError> {
        let mut cache = self.loaded(session_id).await?;
        Ok(f(cache.session(session_id)))
    }

    /// The cache lock, with `session_id` cached: replayed from its file
    /// first if it was not. The session stays cached while the guard is
    /// held, since only a holder of the lock evicts.
    ///
    /// The replay runs on the blocking pool and outside the cache lock: a
    /// multi-MB transcript parsed on the async thread while holding the
    /// `std::Mutex` stalled every other session's append behind it.
    ///
    /// Because the replay is off the lock, a caller's replay can overlap
    /// another caller's mutation of the same session. Every write reaches
    /// the cache through this lock, so two rules keep that safe. A replay
    /// that finds the session cached when it is done is dropped: whoever
    /// published first wins, and a replay that read the file earlier does
    /// not overwrite state written since. A deleted session keeps an empty
    /// entry, so a replay that read the file before the delete finds it
    /// taken and cannot resurrect the deleted state. And a replay that
    /// finds the session's eviction count changed since it started is
    /// read again: the evicted state may have held writes made after the
    /// read.
    ///
    /// The load also prunes a file that is mostly superseded revisions (see
    /// [`Replayed::prune`]). Since streamed replies are consolidated when
    /// they end ([`Self::consolidate`]), this is the migration path: it
    /// shrinks files older versions wrote, and files whose stream never
    /// ended (the writer died mid-turn). A file this version keeps stays
    /// under the threshold, so its load only measures and moves on.
    async fn loaded(
        &self,
        session_id: &str,
    ) -> Result<std::sync::MutexGuard<'_, Cache>, StoreError> {
        loop {
            let evictions = {
                let mut cache = self.lock();
                if cache.touch(session_id).is_some() {
                    return Ok(cache);
                }
                cache.evictions(session_id)
            };
            let path = self.file_path(session_id);
            let id = session_id.to_string();
            #[cfg(test)]
            let after_replay = self.after_replay.clone();
            let (replayed, pruned) = tokio::task::spawn_blocking({
                let path = path.clone();
                move || {
                    let replayed = Self::replay_file(&path, &id)?;
                    // The pruned file (and its live sizes) are written and
                    // measured here, off the cache lock; under it, only the
                    // rename (see below).
                    let pruned = replayed
                        .prune
                        .then(|| Self::write_pruned(&path, &id, &replayed))
                        .flatten()
                        .map(|tmp| (tmp, LiveSizes::of_snapshot(&replayed.session)));
                    #[cfg(test)]
                    if let Some(hook) = &after_replay {
                        hook(&id);
                    }
                    Ok::<_, StoreError>((replayed, pruned))
                }
            })
            .await
            .map_err(|e| StoreError(format!("replay {session_id}: {e}")))??;
            let mut cache = self.lock();
            // A pruned copy not put in place below is removed on drop.
            if cache.touch(session_id).is_some() {
                return Ok(cache);
            }
            if cache.evictions(session_id) != evictions {
                continue;
            }
            // Nothing wrote the file since it was read: writes go through the
            // cache, the session was not cached, and it was not evicted since.
            // So the replayed state is the file's, and so is the pruned copy.
            // The cache counts the records of the file as it ends up: the
            // pruned copy's if it was put in place, else the replayed ones.
            let mut sizes = replayed.sizes;
            if let Some((tmp, pruned_sizes)) = pruned {
                match Self::replace_file(&tmp.0, &path) {
                    Ok(()) => {
                        sizes = pruned_sizes;
                        tracing::info!(
                            session_id,
                            before = replayed.file_bytes,
                            after = std::fs::metadata(&path).map_or(0, |m| m.len()),
                            "pruned superseded revisions from session file"
                        );
                    }
                    Err(e) => {
                        tracing::warn!(session_id, error = %e, "could not prune session file");
                    }
                }
            }
            cache.insert(session_id, replayed.session, sizes);
            return Ok(cache);
        }
    }

    /// Whether the file of a cached session is worth consolidating now: at
    /// least [`PRUNE_MIN_FILE_BYTES`] and more than [`PRUNE_LIVE_RATIO`]
    /// times its live entries and meta. A cheap estimate (one `stat`);
    /// the replay in [`Self::consolidate`] decides for real. Returns the
    /// session's epoch and the file length to consolidate up to.
    fn consolidation_due(&self, cache: &Cache, session_id: &str) -> Option<(u64, u64)> {
        let slot = cache.slots.get(session_id)?;
        let len = std::fs::metadata(self.file_path(session_id)).ok()?.len();
        // The live size counts the entries and the current meta.
        let live = slot.bytes;
        (len >= PRUNE_MIN_FILE_BYTES && len > live.saturating_mul(PRUNE_LIVE_RATIO))
            .then_some((slot.epoch, len))
    }

    /// Consolidate a session's file once a streamed reply has ended: rewrite
    /// it with only its live records, so the revisions the stream appended
    /// do not outlive the turn. Called from [`SessionStore::put_entry`] when
    /// a write ends a stream and [`Self::consolidation_due`] holds.
    ///
    /// It reuses the load-time prune: off the cache lock, it replays the
    /// first `limit` bytes (the file when the stream ended) with every
    /// lossless check of [`Self::replay_file`], and writes and flushes the
    /// snapshot under a name of its own. Under the lock, it goes ahead only
    /// if the session is still cached at the same `epoch` (no eviction, no
    /// snapshot rewrite, no other consolidation since). Records appended
    /// meanwhile (all appends hold the lock, so they are whole lines past
    /// `limit`) are copied after the snapshot, and the copy is renamed in
    /// place only if replaying it gives exactly the cached state. Anything
    /// else drops the copy (removed on drop) and leaves the file as it was:
    /// failures only log, the write that triggered this already succeeded.
    async fn consolidate(&self, session_id: &str, epoch: u64, limit: u64) {
        let path = self.file_path(session_id);
        let id = session_id.to_string();
        #[cfg(test)]
        let before_swap = self.before_consolidation_swap.clone();
        let work = tokio::task::spawn_blocking({
            let path = path.clone();
            move || {
                let replayed = Self::replay_prefix(&path, &id, limit)?;
                if !replayed.prune {
                    return Ok(None);
                }
                let done = Self::write_pruned(&path, &id, &replayed).map(|tmp| {
                    let sizes = LiveSizes::of_snapshot(&replayed.session);
                    (replayed.session, sizes, tmp)
                });
                #[cfg(test)]
                if let Some(hook) = &before_swap {
                    hook(&id);
                }
                Ok::<_, StoreError>(done)
            }
        })
        .await;
        let (mut state, mut sizes, tmp) = match work {
            Ok(Ok(Some(done))) => done,
            Ok(Ok(None)) => return,
            Ok(Err(e)) => {
                tracing::warn!(session_id, error = %e, "could not consolidate session file");
                return;
            }
            Err(e) => {
                tracing::warn!(session_id, error = %e, "could not consolidate session file");
                return;
            }
        };
        let mut cache = self.lock();
        if cache.epoch(session_id) != Some(epoch) {
            tracing::debug!(session_id, "session changed under a consolidation; skipped");
            return;
        }
        let swapped =
            Self::carry_tail(&path, &tmp.0, limit, &mut state, &mut sizes).and_then(|carried| {
                if carried && state == *cache.session(session_id) {
                    Self::replace_file(&tmp.0, &path).map(|()| true)
                } else {
                    Ok(false)
                }
            });
        match swapped {
            Ok(true) => {
                sizes.retain_live(&state);
                cache.rewrote(session_id, sizes);
                tracing::info!(
                    session_id,
                    before = limit,
                    after = std::fs::metadata(&path).map_or(0, |m| m.len()),
                    "consolidated session file after a streamed reply"
                );
            }
            Ok(false) => {
                tracing::warn!(
                    session_id,
                    "consolidated copy does not match the session; skipped"
                );
            }
            Err(e) => {
                tracing::warn!(session_id, error = %e, "could not consolidate session file");
            }
        }
    }

    /// Copy the records appended to `path` past `limit` to the end of the
    /// consolidated copy `tmp`, applying them to `state` (the copy's
    /// replayed state) and their sizes to `sizes` (the copy's live sizes)
    /// as they go, then flush `tmp`. Called under the cache
    /// lock, so nothing appends meanwhile. `false` if the file shrank below
    /// `limit` or holds a line that does not parse (a failed append's
    /// partial tail): the copy is then not used.
    fn carry_tail(
        path: &Path,
        tmp: &Path,
        limit: u64,
        state: &mut LoadedSession,
        sizes: &mut LiveSizes,
    ) -> Result<bool, StoreError> {
        let read_err = |e: std::io::Error| StoreError(format!("read {}: {e}", path.display()));
        let mut file = std::fs::File::open(path).map_err(read_err)?;
        let len = file.metadata().map_err(read_err)?.len();
        if len < limit {
            return Ok(false);
        }
        let mut tail = vec![0; (len - limit) as usize];
        file.seek(SeekFrom::Start(limit))
            .and_then(|_| file.read_exact(&mut tail))
            .map_err(read_err)?;
        if tail.is_empty() {
            return Ok(true);
        }
        if tail.last() != Some(&b'\n') {
            return Ok(false);
        }
        for line in tail.split(|byte| *byte == b'\n') {
            if line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice::<Record>(line) {
                Ok(record) => {
                    // With its newline, as a replay counts it.
                    sizes.record(&record, line.len() as u64 + 1);
                    state.apply(record);
                }
                Err(_) => return Ok(false),
            }
        }
        let write_err = |e: std::io::Error| StoreError(format!("write {}: {e}", tmp.display()));
        let mut out = std::fs::OpenOptions::new()
            .append(true)
            .open(tmp)
            .map_err(write_err)?;
        out.write_all(&tail).map_err(write_err)?;
        out.sync_all().map_err(write_err)?;
        Ok(true)
    }

    /// Write the pruned copy of a replayed session beside its file, under
    /// a name no other writer uses. `None` (logged) if that fails: the
    /// session is then loaded unpruned.
    fn write_pruned(path: &Path, session_id: &str, replayed: &Replayed) -> Option<TempFile> {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = TempFile(path.with_extension(format!("jsonl.prune-{n}.tmp")));
        match Self::write_snapshot(&tmp.0, &replayed.session) {
            Ok(()) => Some(tmp),
            Err(e) => {
                tracing::warn!(session_id, error = %e, "could not prune session file");
                None
            }
        }
    }

    /// Append one record to the session's file. A failed prior write may have
    /// left a partial final line; remove only that invalid tail before retrying.
    /// Returns the number of bytes written.
    fn append_record(&self, session_id: &str, record: &Record) -> Result<u64, StoreError> {
        let path = self.file_path(session_id);
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
            .map_err(|e| StoreError(format!("open {}: {e}", path.display())))?;
        let len = file
            .metadata()
            .map_err(|e| StoreError(format!("stat {}: {e}", path.display())))?
            .len();
        let needs_separator = if len > 0 {
            file.seek(SeekFrom::End(-1))
                .and_then(|_| {
                    let mut byte = [0];
                    file.read_exact(&mut byte).map(|_| byte[0])
                })
                .map_err(|e| StoreError(format!("read {}: {e}", path.display())))?
                != b'\n'
        } else {
            false
        };
        let needs_separator = if needs_separator {
            let mut end = len;
            let tail_start = loop {
                let start = end.saturating_sub(8192);
                let mut chunk = vec![0; (end - start) as usize];
                file.seek(SeekFrom::Start(start))
                    .and_then(|_| file.read_exact(&mut chunk))
                    .map_err(|e| StoreError(format!("read {}: {e}", path.display())))?;
                if let Some(index) = chunk.iter().rposition(|byte| *byte == b'\n') {
                    break start + index as u64 + 1;
                }
                if start == 0 {
                    break 0;
                }
                end = start;
            };
            let mut tail = vec![0; (len - tail_start) as usize];
            file.seek(SeekFrom::Start(tail_start))
                .and_then(|_| file.read_exact(&mut tail))
                .map_err(|e| StoreError(format!("read {}: {e}", path.display())))?;
            if serde_json::from_slice::<Record>(&tail).is_ok() {
                true
            } else {
                file.set_len(tail_start)
                    .map_err(|e| StoreError(format!("repair {}: {e}", path.display())))?;
                false
            }
        } else {
            false
        };
        let mut line = serde_json::to_string(record)
            .map_err(|e| StoreError(format!("serialize session record: {e}")))?;
        line.push('\n');
        if needs_separator {
            file.write_all(b"\n")
                .map_err(|e| StoreError(format!("append to {}: {e}", path.display())))?;
        }
        file.write_all(line.as_bytes())
            .map_err(|e| StoreError(format!("append to {}: {e}", path.display())))?;
        Ok(line.len() as u64 + u64::from(needs_separator))
    }

    async fn append_and_apply(&self, session_id: &str, record: Record) -> Result<(), StoreError> {
        let mut cache = self.loaded(session_id).await?;
        self.append_locked(&mut cache, session_id, record)
    }

    /// Append `record` to a session the caller holds loaded under `cache`,
    /// then apply it to the cached state.
    fn append_locked(
        &self,
        cache: &mut Cache,
        session_id: &str,
        record: Record,
    ) -> Result<(), StoreError> {
        let written = self.append_record(session_id, &record)?;
        #[cfg(test)]
        if let Some(hook) = &self.after_mutation_write {
            hook(session_id);
        }
        cache.wrote(session_id, &record, written);
        cache.session(session_id).apply(record);
        Ok(())
    }

    async fn mutate_snapshot(
        &self,
        session_id: &str,
        mutate: impl FnOnce(&mut LoadedSession),
    ) -> Result<(), StoreError> {
        let mut cache = self.loaded(session_id).await?;
        let mut next = cache.session(session_id).clone();
        mutate(&mut next);
        self.persist_snapshot(session_id, &next)?;
        #[cfg(test)]
        if let Some(hook) = &self.after_snapshot_write {
            hook(session_id);
        }
        let sizes = LiveSizes::of_snapshot(&next);
        *cache.session(session_id) = next;
        cache.rewrote(session_id, sizes);
        Ok(())
    }

    /// Persist a full snapshot: rewrite the file atomically (tmp +
    /// rename), or remove it when the session state is empty. Used by
    /// the delete paths; the prune and consolidation copies are put in
    /// place with [`Self::replace_file`] directly.
    fn persist_snapshot(&self, session_id: &str, loaded: &LoadedSession) -> Result<(), StoreError> {
        let path = self.file_path(session_id);
        if loaded.is_empty() {
            return match std::fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(StoreError(format!("remove {}: {e}", path.display()))),
            };
        }

        let tmp = TempFile(path.with_extension("jsonl.tmp"));
        Self::write_snapshot(&tmp.0, loaded)?;
        Self::replace_file(&tmp.0, &path)
    }

    /// Write `loaded`'s live records to `tmp` and flush them to the disk
    /// (`sync_all`, which is `F_FULLFSYNC` on macOS) before any rename can
    /// put the file in place.
    fn write_snapshot(tmp: &Path, loaded: &LoadedSession) -> Result<(), StoreError> {
        let mut body = String::new();
        for record in loaded.snapshot_records() {
            let line = serde_json::to_string(&record)
                .map_err(|e| StoreError(format!("serialize session record: {e}")))?;
            body.push_str(&line);
            body.push('\n');
        }
        let write_err = |e: std::io::Error| StoreError(format!("write {}: {e}", tmp.display()));
        let mut file = std::fs::File::create(tmp).map_err(write_err)?;
        file.write_all(body.as_bytes()).map_err(write_err)?;
        file.sync_all().map_err(write_err)
    }

    /// Put a flushed `tmp` in place of `path` (atomic rename), then flush
    /// the directory so the rename itself survives a power loss. A failed
    /// directory flush only logs: the rename is done, and either version
    /// the disk keeps is complete.
    fn replace_file(tmp: &Path, path: &Path) -> Result<(), StoreError> {
        std::fs::rename(tmp, path).map_err(|e| {
            StoreError(format!(
                "rename {} -> {}: {e}",
                tmp.display(),
                path.display()
            ))
        })?;
        #[cfg(unix)]
        if let Some(dir) = path.parent()
            && let Err(e) = std::fs::File::open(dir).and_then(|dir| dir.sync_all())
        {
            tracing::warn!(dir = %dir.display(), error = %e, "could not flush the session directory after a rewrite");
        }
        Ok(())
    }

    /// Session ids present on disk (decoded from filenames).
    fn session_ids_on_disk(&self) -> Result<Vec<String>, StoreError> {
        let mut ids = Vec::new();
        let dir = std::fs::read_dir(&self.dir)
            .map_err(|e| StoreError(format!("read data_dir {}: {e}", self.dir.display())))?;
        for dent in dir {
            let dent = dent.map_err(|e| StoreError(format!("read data_dir entry: {e}")))?;
            let name = dent.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(stem) = name.strip_suffix(".jsonl") else {
                continue;
            };
            match decode_session_id(stem) {
                Some(id) => ids.push(id),
                None => tracing::warn!(file = name, "skipping undecodable session file name"),
            }
        }
        Ok(ids)
    }

    /// Folder holding a session's attachments (`attachments/<encoded id>/`).
    /// Lives beside the `.jsonl` files; `session_ids_on_disk` only reads
    /// `.jsonl` names, so the folder is never mistaken for a session.
    fn attachments_dir(&self, session_id: &str) -> PathBuf {
        self.dir
            .join("attachments")
            .join(encode_session_id(session_id))
    }

    /// `(metadata, bytes)` paths of one attachment. Ids are store-generated,
    /// but they pass through the same encoder as session ids so a hostile
    /// value can never point outside the session's folder.
    fn attachment_paths(&self, session_id: &str, attachment_id: &str) -> (PathBuf, PathBuf) {
        let dir = self.attachments_dir(session_id);
        let stem = encode_session_id(attachment_id);
        (
            dir.join(format!("{stem}.json")),
            dir.join(format!("{stem}.bin")),
        )
    }

    /// Every attachment on disk as `attachment id -> sessions` (sorted): one
    /// walk of `attachments/<encoded session>/<encoded id>.json`.
    fn walk_attachments(&self) -> Result<HashMap<String, Vec<String>>, StoreError> {
        let root = self.dir.join("attachments");
        let mut index: HashMap<String, Vec<String>> = HashMap::new();
        let sessions = match std::fs::read_dir(&root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(index),
            Err(e) => return Err(StoreError(format!("read {}: {e}", root.display()))),
        };
        for dent in sessions {
            let dent = dent.map_err(|e| StoreError(format!("read attachments entry: {e}")))?;
            let Some(session_id) = dent.file_name().to_str().and_then(decode_session_id) else {
                continue;
            };
            let Ok(files) = std::fs::read_dir(dent.path()) else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().and_then(|x| x.to_str()) != Some("json") {
                    continue;
                }
                let Some(id) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(decode_session_id)
                else {
                    continue;
                };
                index.entry(id).or_default().push(session_id.clone());
            }
        }
        for owners in index.values_mut() {
            owners.sort();
            owners.dedup();
        }
        Ok(index)
    }

    /// Run `f` on the attachment index, walking the disk first when it has
    /// not been built yet.
    fn with_attachment_index<T>(
        &self,
        f: impl FnOnce(&mut HashMap<String, Vec<String>>) -> T,
    ) -> Result<T, StoreError> {
        let mut guard = self
            .attachment_index
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if guard.is_none() {
            *guard = Some(self.walk_attachments()?);
        }
        Ok(f(guard.as_mut().expect("index built above")))
    }

    /// Apply `f` to the index only if it is already built (a later walk sees
    /// the disk as it is anyway).
    fn update_attachment_index(&self, f: impl FnOnce(&mut HashMap<String, Vec<String>>)) {
        let mut guard = self
            .attachment_index
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(index) = guard.as_mut() {
            f(index);
        }
    }
}

#[async_trait]
impl SessionStore for FsStore {
    async fn get_meta(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError> {
        self.with_loaded(session_id, |s| s.meta.clone()).await
    }

    async fn put_meta(&self, meta: &SessionMeta) -> Result<(), StoreError> {
        let record = Record::Meta { meta: meta.clone() };
        self.append_and_apply(&meta.session_id, record).await
    }

    async fn delete_meta(&self, session_id: &str) -> Result<(), StoreError> {
        self.mutate_snapshot(session_id, |s| s.meta = None).await
    }

    /// Cached sessions answer from the cache. The others are not replayed
    /// (and so not cached): their meta is read from the end of the file.
    /// Replaying every session here kept every transcript in memory for
    /// good, which on a large data_dir grew the process past the host's RAM.
    async fn list_metas(&self) -> Result<Vec<SessionMeta>, StoreError> {
        let mut metas = Vec::new();
        let mut uncached = Vec::new();
        let session_ids = self.session_ids_on_disk()?;
        {
            let cache = self.lock();
            for session_id in session_ids {
                match cache.slots.get(&session_id) {
                    Some(slot) => metas.extend(slot.session.meta.clone()),
                    None => uncached.push(self.file_path(&session_id)),
                }
            }
        }
        // A session written after the cache check is read from its file,
        // which every write reaches before the cache does.
        let scanned = tokio::task::spawn_blocking(move || {
            uncached
                .iter()
                .map(|path| Self::last_meta(path))
                .collect::<Result<Vec<_>, _>>()
        })
        .await
        .map_err(|e| StoreError(format!("list metas: {e}")))??;
        metas.extend(scanned.into_iter().flatten());
        Ok(metas)
    }

    async fn get_entry(
        &self,
        session_id: &str,
        entry_id: &str,
    ) -> Result<Option<SessionEntry>, StoreError> {
        self.with_loaded(session_id, |s| s.entries.get(entry_id).cloned())
            .await
    }

    /// Appends the revision. A revision that ends a streamed reply (the
    /// stored one is streaming, this one is not: the final write of a
    /// turn's assistant message) then consolidates the file, dropping the
    /// revisions the stream appended (see [`FsStore::consolidate`]).
    async fn put_entry(&self, session_id: &str, entry: &SessionEntry) -> Result<(), StoreError> {
        let record = Record::Entry {
            entry: entry.clone(),
        };
        let due = {
            let mut cache = self.loaded(session_id).await?;
            let ends_stream = !is_streaming(entry)
                && cache
                    .session(session_id)
                    .entries
                    .get(entry.id())
                    .is_some_and(is_streaming);
            self.append_locked(&mut cache, session_id, record)?;
            if ends_stream {
                self.consolidation_due(&cache, session_id)
            } else {
                None
            }
        };
        if let Some((epoch, limit)) = due {
            self.consolidate(session_id, epoch, limit).await;
        }
        Ok(())
    }

    async fn commit_append(
        &self,
        session_id: &str,
        entry: &SessionEntry,
        parent_explicit: bool,
    ) -> Result<CommitAppendResult, StoreError> {
        #[cfg(test)]
        if let Some(hook) = &self.before_commit {
            // Parks racers with the session already cached.
            drop(self.loaded(session_id).await?);
            hook(session_id);
        }

        // The fs instance is the storage owner for every bridge. Keep the
        // decision, durable write and cache update under its lock so separate
        // bridge services cannot commit from the same stale leaf or metadata.
        let mut cache = self.loaded(session_id).await?;
        let session = cache.session(session_id);
        let meta = session
            .meta
            .clone()
            .ok_or_else(|| StoreError(format!("session {session_id} does not exist")))?;

        if let Some(existing) = session.entries.get(entry.id()).cloned()
            && session.committed.contains(existing.id())
        {
            return Ok(CommitAppendResult {
                entry: existing,
                meta,
                committed: false,
            });
        }

        let entry = match session.entries.get(entry.id()).cloned() {
            // Preserve an entry left by the legacy multi-write append.
            Some(existing) => existing,
            None if parent_explicit => {
                if let Some(parent_id) = entry.parent_id()
                    && !session.entries.contains_key(parent_id)
                {
                    return Err(StoreError(format!(
                        "parent entry {parent_id} does not exist in session {session_id}"
                    )));
                }
                entry.clone()
            }
            None => with_parent(entry, session.leaf.clone()),
        };
        let mut meta = meta;
        if matches!(entry, SessionEntry::Message { .. }) {
            meta.message_count += 1;
        }
        meta.updated_at = entry.timestamp();
        let record = Record::Append {
            entry: entry.clone(),
            meta: meta.clone(),
        };
        let written = self.append_record(session_id, &record)?;
        cache.wrote(session_id, &record, written);
        cache.session(session_id).apply(record);
        Ok(CommitAppendResult {
            entry,
            meta,
            committed: true,
        })
    }

    async fn list_entries(&self, session_id: &str) -> Result<Vec<SessionEntry>, StoreError> {
        self.with_loaded(session_id, |s| s.entries.values().cloned().collect())
            .await
    }

    async fn delete_entries(&self, session_id: &str) -> Result<(), StoreError> {
        self.mutate_snapshot(session_id, |s| {
            s.entries.clear();
            s.committed.clear();
            s.pending_legacy_append = false;
        })
        .await
    }

    async fn get_active_leaf(&self, session_id: &str) -> Result<Option<String>, StoreError> {
        self.with_loaded(session_id, |s| s.leaf.clone()).await
    }

    async fn set_active_leaf(&self, session_id: &str, entry_id: &str) -> Result<(), StoreError> {
        let record = Record::Leaf {
            entry_id: Some(entry_id.to_string()),
            settled: false,
        };
        self.append_and_apply(session_id, record).await
    }

    async fn delete_active_leaf(&self, session_id: &str) -> Result<(), StoreError> {
        self.mutate_snapshot(session_id, |s| s.leaf = None).await
    }

    async fn put_attachment(&self, meta: &AttachmentMeta, bytes: &[u8]) -> Result<(), StoreError> {
        let dir = self.attachments_dir(&meta.session_id);
        std::fs::create_dir_all(&dir)
            .map_err(|e| StoreError(format!("create {}: {e}", dir.display())))?;
        let (meta_path, bin_path) = self.attachment_paths(&meta.session_id, &meta.attachment_id);
        // Bytes first, metadata last: the metadata file is what makes an
        // attachment visible, so a crash between the two leaves an orphan
        // blob (harmless, overwritten by a retry) rather than a listed
        // attachment whose bytes are missing.
        write_atomically(&bin_path, bytes)?;
        let json = serde_json::to_vec(meta)
            .map_err(|e| StoreError(format!("serialize attachment meta: {e}")))?;
        write_atomically(&meta_path, &json)?;
        self.update_attachment_index(|index| {
            let owners = index.entry(meta.attachment_id.clone()).or_default();
            if let Err(at) = owners.binary_search(&meta.session_id) {
                owners.insert(at, meta.session_id.clone());
            }
        });
        Ok(())
    }

    async fn get_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        let (meta_path, bin_path) = self.attachment_paths(session_id, attachment_id);
        let Some(meta) = read_attachment_meta(&meta_path)? else {
            return Ok(None);
        };
        let bytes = match std::fs::read(&bin_path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(StoreError(format!(
                    "attachment {attachment_id} of session {session_id} has metadata but no bytes"
                )));
            }
            Err(e) => return Err(StoreError(format!("read {}: {e}", bin_path.display()))),
        };
        Ok(Some((meta, bytes)))
    }

    async fn list_attachments(&self, session_id: &str) -> Result<Vec<AttachmentMeta>, StoreError> {
        let dir = self.attachments_dir(session_id);
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(StoreError(format!("read {}: {e}", dir.display()))),
        };
        let mut metas = Vec::new();
        for dent in entries {
            let dent = dent.map_err(|e| StoreError(format!("read attachments entry: {e}")))?;
            let path = dent.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Some(meta) = read_attachment_meta(&path)? {
                metas.push(meta);
            }
        }
        Ok(metas)
    }

    async fn delete_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<bool, StoreError> {
        let (meta_path, bin_path) = self.attachment_paths(session_id, attachment_id);
        // Metadata first: once it is gone the attachment is invisible to
        // `list`/`get`, so a crash before the blob removal leaves only an
        // orphan `.bin` (swept with the session folder), never a listed
        // attachment with missing bytes.
        let existed = match std::fs::remove_file(&meta_path) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(StoreError(format!("remove {}: {e}", meta_path.display()))),
        };
        match std::fs::remove_file(&bin_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(StoreError(format!("remove {}: {e}", bin_path.display()))),
        }
        if existed {
            self.update_attachment_index(|index| {
                if let Some(owners) = index.get_mut(attachment_id) {
                    owners.retain(|s| s != session_id);
                    if owners.is_empty() {
                        index.remove(attachment_id);
                    }
                }
            });
        }
        Ok(existed)
    }

    async fn delete_attachments(&self, session_id: &str) -> Result<(), StoreError> {
        let dir = self.attachments_dir(session_id);
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(StoreError(format!("remove {}: {e}", dir.display()))),
        }
        self.update_attachment_index(|index| {
            index.retain(|_, owners| {
                owners.retain(|s| s != session_id);
                !owners.is_empty()
            });
        });
        Ok(())
    }

    async fn attachment_owners(&self, attachment_id: &str) -> Result<Vec<String>, StoreError> {
        self.with_attachment_index(|index| index.get(attachment_id).cloned().unwrap_or_default())
    }
}

/// Write `bytes` to `path` via a sibling temp file + rename, so a reader
/// never observes a half-written attachment.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    // `<name>.<ext>.tmp`, not `with_extension`: the `.bin` and `.json` of
    // one attachment must never collapse onto the same temp file.
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|e| StoreError(format!("write {}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        StoreError(format!(
            "rename {} -> {}: {e}",
            tmp.display(),
            path.display()
        ))
    })
}

/// Parse one attachment metadata file; `None` when it does not exist.
fn read_attachment_meta(path: &Path) -> Result<Option<AttachmentMeta>, StoreError> {
    let raw = match std::fs::read(path) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(StoreError(format!("read {}: {e}", path.display()))),
    };
    serde_json::from_slice(&raw)
        .map(Some)
        .map_err(|e| StoreError(format!("malformed attachment meta {}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use crate::types::{ContentBlock, SessionKind, SessionStatus, StopReason};

    fn meta(session_id: &str, title: &str) -> SessionMeta {
        SessionMeta {
            session_id: session_id.into(),
            title: title.into(),
            description: String::new(),
            status: SessionStatus::Idle,
            status_reason: None,
            kind: SessionKind::User,
            harness: None,
            metadata: None,
            forked_from: None,
            draft: None,
            draft_attachments: None,
            created_at: 1,
            updated_at: 1,
            message_count: 0,
        }
    }

    fn entry(id: &str, parent: Option<&str>, text: &str, revision: u64) -> SessionEntry {
        SessionEntry::Message {
            id: id.into(),
            parent_id: parent.map(str::to_string),
            timestamp: 1,
            revision,
            origin: None,
            message: Box::new(AgentMessage::User {
                content: vec![ContentBlock::Text { text: text.into() }],
                timestamp: 1,
            }),
        }
    }

    #[test]
    fn session_id_encoding_roundtrip_and_safety() {
        let hostile = "../etc/passwd: weird id?";
        let encoded = encode_session_id(hostile);
        assert!(!encoded.contains('/'));
        assert!(!encoded.contains(' '));
        assert!(!encoded.contains(':'));
        assert_eq!(decode_session_id(&encoded).as_deref(), Some(hostile));

        // Safe ids pass through unchanged.
        assert_eq!(encode_session_id("s_abc-123.x"), "s_abc-123.x");
        // Malformed escapes are rejected, not mangled.
        assert_eq!(decode_session_id("%ZZ"), None);
        assert_eq!(decode_session_id("%4"), None);
    }

    #[tokio::test]
    async fn roundtrip_and_restart_replay() {
        let dir = tempfile::tempdir().unwrap();

        {
            let store = FsStore::new(dir.path()).unwrap();
            store.put_meta(&meta("s_1", "first")).await.unwrap();
            store
                .put_entry("s_1", &entry("e_1", None, "one", 0))
                .await
                .unwrap();
            store
                .put_entry("s_1", &entry("e_2", Some("e_1"), "two", 0))
                .await
                .unwrap();
            store.set_active_leaf("s_1", "e_2").await.unwrap();
            // Streaming update: same entry id, higher revision.
            store
                .put_entry("s_1", &entry("e_2", Some("e_1"), "two edited", 3))
                .await
                .unwrap();
            // Meta rewrite: title refined later, a composer draft parked.
            let mut renamed = meta("s_1", "renamed");
            renamed.draft = Some("unsent input".into());
            store.put_meta(&renamed).await.unwrap();
        }

        // Fresh store over the same directory = worker restart.
        let store = FsStore::new(dir.path()).unwrap();
        let m = store.get_meta("s_1").await.unwrap().unwrap();
        assert_eq!(m.title, "renamed");
        assert_eq!(m.draft.as_deref(), Some("unsent input"));
        let e2 = store.get_entry("s_1", "e_2").await.unwrap().unwrap();
        assert_eq!(e2.revision(), 3);
        assert_eq!(
            store.get_active_leaf("s_1").await.unwrap().as_deref(),
            Some("e_2")
        );
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 2);
        let metas = store.list_metas().await.unwrap();
        assert_eq!(metas.len(), 1);
        assert_eq!(metas[0].session_id, "s_1");
    }

    #[tokio::test]
    async fn commit_append_recovers_partial_write_and_keeps_replays_noop() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let first = entry("e_1", None, "one", 0);
        store.put_meta(&meta("s_1", "session")).await.unwrap();

        // The old three-write append could fail after put_entry and leave this
        // exact durable state behind.
        store.put_entry("s_1", &first).await.unwrap();
        let recovered = store.commit_append("s_1", &first, false).await.unwrap();
        assert!(recovered.committed);
        assert_eq!(
            store.get_active_leaf("s_1").await.unwrap().as_deref(),
            Some("e_1")
        );
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().message_count,
            1
        );

        let second = entry("e_2", Some("e_1"), "two", 0);
        assert!(
            store
                .commit_append("s_1", &second, true)
                .await
                .unwrap()
                .committed
        );

        // A complete replay returns the original entry without moving the leaf
        // or applying the caller's newly calculated metadata.
        let replay = store
            .commit_append("s_1", &entry("e_1", None, "different", 0), false)
            .await
            .unwrap();
        assert!(!replay.committed);
        assert_eq!(replay.entry, first);
        assert_eq!(
            store.get_active_leaf("s_1").await.unwrap().as_deref(),
            Some("e_2")
        );
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().message_count,
            2
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_bridge_commits_of_the_same_id_commit_once() {
        use std::sync::{Arc, Barrier};

        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        let barrier = Arc::new(Barrier::new(2));
        store.before_commit = Some(Arc::new({
            let barrier = Arc::clone(&barrier);
            move |_| {
                barrier.wait();
            }
        }));
        let store = Arc::new(store);

        let first = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                store
                    .commit_append("s_1", &entry("e_1", None, "first", 0), false)
                    .await
                    .unwrap()
            }
        });
        let second = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                store
                    .commit_append("s_1", &entry("e_1", None, "second", 0), false)
                    .await
                    .unwrap()
            }
        });
        let (first, second) = tokio::join!(first, second);
        let first = first.unwrap();
        let second = second.unwrap();

        assert_ne!(first.committed, second.committed);
        assert_eq!(first.entry, second.entry);
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 1);
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().message_count,
            1
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_bridge_commits_from_the_same_leaf_form_a_chain() {
        use std::sync::{Arc, Barrier};

        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        let mut initial_meta = meta("s_1", "session");
        initial_meta.message_count = 1;
        store.put_meta(&initial_meta).await.unwrap();
        store
            .put_entry("s_1", &entry("e_root", None, "root", 0))
            .await
            .unwrap();
        store.set_active_leaf("s_1", "e_root").await.unwrap();
        let barrier = Arc::new(Barrier::new(2));
        store.before_commit = Some(Arc::new({
            let barrier = Arc::clone(&barrier);
            move |_| {
                barrier.wait();
            }
        }));
        let store = Arc::new(store);

        let first = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                store
                    .commit_append("s_1", &entry("e_1", Some("e_root"), "first", 0), false)
                    .await
                    .unwrap()
            }
        });
        let second = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                store
                    .commit_append("s_1", &entry("e_2", Some("e_root"), "second", 0), false)
                    .await
                    .unwrap()
            }
        });
        let (first, second) = tokio::join!(first, second);
        let first = first.unwrap();
        let second = second.unwrap();

        assert!(first.committed && second.committed);
        let parents = [first.entry.parent_id(), second.entry.parent_id()];
        assert!(parents.contains(&Some("e_root")));
        assert!(parents.contains(&Some("e_1")) || parents.contains(&Some("e_2")));
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 3);
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().message_count,
            3
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn commit_cannot_overtake_a_metadata_write_in_cache() {
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "initial")).await.unwrap();
        let (written_tx, written_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (commit_started_tx, commit_started_rx) = mpsc::channel();
        let release_rx = Mutex::new(Some(release_rx));
        store.after_mutation_write = Some(Arc::new(move |_| {
            written_tx.send(()).unwrap();
            release_rx.lock().unwrap().take().unwrap().recv().unwrap();
        }));
        let store = Arc::new(store);

        let put_meta = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.put_meta(&meta("s_1", "renamed")).await.unwrap() }
        });
        tokio::task::spawn_blocking(move || written_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("metadata write reached the cache seam");

        let commit = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                commit_started_tx.send(()).unwrap();
                store
                    .commit_append("s_1", &entry("e_1", None, "one", 0), false)
                    .await
                    .unwrap();
            }
        });
        tokio::task::spawn_blocking(move || commit_started_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("commit reached the lock seam");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!commit.is_finished());
        release_tx.send(()).unwrap();
        put_meta.await.unwrap();
        commit.await.unwrap();

        let cached = store.get_meta("s_1").await.unwrap().unwrap();
        let reopened = FsStore::new(dir.path())
            .unwrap()
            .get_meta("s_1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cached.title, "renamed");
        assert_eq!(cached.message_count, 1);
        assert_eq!(cached, reopened);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn commit_cannot_overtake_an_active_leaf_write_in_cache() {
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        let mut initial_meta = meta("s_1", "session");
        initial_meta.message_count = 2;
        store.put_meta(&initial_meta).await.unwrap();
        store
            .put_entry("s_1", &entry("e_root", None, "root", 0))
            .await
            .unwrap();
        store
            .put_entry("s_1", &entry("e_branch", Some("e_root"), "branch", 0))
            .await
            .unwrap();
        store.set_active_leaf("s_1", "e_root").await.unwrap();
        let (written_tx, written_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (commit_started_tx, commit_started_rx) = mpsc::channel();
        let release_rx = Mutex::new(Some(release_rx));
        store.after_mutation_write = Some(Arc::new(move |_| {
            written_tx.send(()).unwrap();
            release_rx.lock().unwrap().take().unwrap().recv().unwrap();
        }));
        let store = Arc::new(store);

        let set_leaf = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.set_active_leaf("s_1", "e_branch").await.unwrap() }
        });
        tokio::task::spawn_blocking(move || written_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("leaf write reached the cache seam");

        let commit = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                commit_started_tx.send(()).unwrap();
                store
                    .commit_append("s_1", &entry("e_next", Some("e_root"), "next", 0), false)
                    .await
                    .unwrap();
            }
        });
        tokio::task::spawn_blocking(move || commit_started_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("commit reached the lock seam");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!commit.is_finished());
        release_tx.send(()).unwrap();
        set_leaf.await.unwrap();
        commit.await.unwrap();

        let cached_leaf = store.get_active_leaf("s_1").await.unwrap();
        let reopened = FsStore::new(dir.path()).unwrap();
        assert_eq!(cached_leaf.as_deref(), Some("e_next"));
        assert_eq!(cached_leaf, reopened.get_active_leaf("s_1").await.unwrap());
        assert_eq!(
            store
                .get_entry("s_1", "e_next")
                .await
                .unwrap()
                .unwrap()
                .parent_id(),
            Some("e_branch")
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn commit_cannot_overtake_a_metadata_snapshot_delete() {
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        let (written_tx, written_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (commit_started_tx, commit_started_rx) = mpsc::channel();
        let release_rx = Mutex::new(Some(release_rx));
        store.after_snapshot_write = Some(Arc::new(move |_| {
            written_tx.send(()).unwrap();
            release_rx.lock().unwrap().take().unwrap().recv().unwrap();
        }));
        let store = Arc::new(store);

        let delete = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.delete_meta("s_1").await.unwrap() }
        });
        tokio::task::spawn_blocking(move || written_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("snapshot write reached the cache seam");

        let commit = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                commit_started_tx.send(()).unwrap();
                store
                    .commit_append("s_1", &entry("e_1", None, "one", 0), false)
                    .await
            }
        });
        tokio::task::spawn_blocking(move || commit_started_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("commit started while snapshot cache update was parked");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!commit.is_finished());
        release_tx.send(()).unwrap();
        delete.await.unwrap();
        assert!(commit.await.unwrap().is_err());

        assert!(store.get_meta("s_1").await.unwrap().is_none());
        assert!(
            FsStore::new(dir.path())
                .unwrap()
                .get_meta("s_1")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn failed_snapshot_write_does_not_change_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .put_entry("s_1", &entry("e_1", None, "one", 0))
            .await
            .unwrap();
        std::fs::remove_dir_all(dir.path()).unwrap();

        assert!(store.delete_entries("s_1").await.is_err());
        assert!(store.get_entry("s_1", "e_1").await.unwrap().is_some());
        assert!(store.get_meta("s_1").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn truncated_tail_is_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = FsStore::new(dir.path()).unwrap();
            store.put_meta(&meta("s_1", "ok")).await.unwrap();
            store
                .put_entry("s_1", &entry("e_1", None, "one", 0))
                .await
                .unwrap();
        }
        // Simulate a crash mid-append: garbage half-line at the tail.
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(b"{\"type\":\"entry\",\"entry\":{\"kind\":\"mess")
            .unwrap();
        drop(file);

        let store = FsStore::new(dir.path()).unwrap();
        assert_eq!(store.get_meta("s_1").await.unwrap().unwrap().title, "ok");
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn list_metas_reads_the_replayed_meta_without_caching_the_session() {
        let dir = tempfile::tempdir().unwrap();
        // Bigger than one backward-read chunk, so lines span chunk edges.
        let big = "x".repeat(150 * 1024);
        {
            let store = FsStore::new(dir.path()).unwrap();
            // Meta far from the end, behind entries larger than a chunk.
            store.put_meta(&meta("far", "far meta")).await.unwrap();
            for i in 0..3 {
                let id = format!("e_{i}");
                store
                    .put_entry("far", &entry(&id, None, &big, 0))
                    .await
                    .unwrap();
            }
            // Meta rewritten; the newest one wins.
            store.put_meta(&meta("renamed", "old")).await.unwrap();
            store
                .put_entry("renamed", &entry("e_1", None, &big, 0))
                .await
                .unwrap();
            store.put_meta(&meta("renamed", "new")).await.unwrap();
            // Meta deleted by a snapshot rewrite: listed by neither path.
            store.put_meta(&meta("gone", "gone")).await.unwrap();
            store
                .put_entry("gone", &entry("e_1", None, "one", 0))
                .await
                .unwrap();
            store.delete_meta("gone").await.unwrap();
            // A meta that is the file's only line, with no trailing newline.
            store.put_meta(&meta("single", "single")).await.unwrap();
        }
        let path = |id: &str| dir.path().join(format!("{}.jsonl", encode_session_id(id)));
        let single = std::fs::read(path("single")).unwrap();
        std::fs::write(path("single"), single.trim_ascii_end()).unwrap();
        // A line that is not UTF-8 and a truncated tail after the last meta.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(path("renamed"))
            .unwrap();
        file.write_all(b"\xff\xfe\n{\"type\":\"meta\",\"meta\":{\"sess")
            .unwrap();
        drop(file);

        let store = FsStore::new(dir.path()).unwrap();
        let mut listed: Vec<(String, String)> = store
            .list_metas()
            .await
            .unwrap()
            .into_iter()
            .map(|m| (m.session_id, m.title))
            .collect();
        listed.sort();
        assert_eq!(
            listed,
            [
                ("far", "far meta"),
                ("renamed", "new"),
                ("single", "single")
            ]
            .map(|(id, title)| (id.to_string(), title.to_string()))
        );
        assert!(store.lock().slots.is_empty(), "listing replayed a session");

        // Each matches what a full replay ends with.
        for id in ["far", "renamed", "gone", "single"] {
            let replayed = FsStore::replay_file(&path(id), id).unwrap().session.meta;
            let scanned = FsStore::last_meta(&path(id)).unwrap();
            assert_eq!(scanned.map(|m| m.title), replayed.map(|m| m.title), "{id}");
        }
    }

    #[tokio::test]
    async fn append_repairs_a_partial_tail_before_writing_the_retry() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        let path = store.file_path("s_1");
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"type\":\"append\",\"entry\":")
            .unwrap();

        store
            .commit_append("s_1", &entry("e_1", None, "one", 0), false)
            .await
            .unwrap();

        let reopened = FsStore::new(dir.path()).unwrap();
        assert!(reopened.get_entry("s_1", "e_1").await.unwrap().is_some());
        assert_eq!(
            reopened.get_active_leaf("s_1").await.unwrap().as_deref(),
            Some("e_1")
        );
        assert_eq!(
            reopened
                .get_meta("s_1")
                .await
                .unwrap()
                .unwrap()
                .message_count,
            1
        );
    }

    #[tokio::test]
    async fn append_preserves_a_valid_final_record_without_a_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        std::fs::write(
            &path,
            serde_json::to_vec(&Record::Meta {
                meta: meta("s_1", "session"),
            })
            .unwrap(),
        )
        .unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store
            .commit_append("s_1", &entry("e_1", None, "one", 0), false)
            .await
            .unwrap();

        let reopened = FsStore::new(dir.path()).unwrap();
        assert_eq!(
            reopened.get_meta("s_1").await.unwrap().unwrap().title,
            "session"
        );
        assert!(reopened.get_entry("s_1", "e_1").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn delete_sequence_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "doomed")).await.unwrap();
        store
            .put_entry("s_1", &entry("e_1", None, "one", 0))
            .await
            .unwrap();
        store.set_active_leaf("s_1", "e_1").await.unwrap();

        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        assert!(path.exists());

        // The service's delete order.
        store.delete_entries("s_1").await.unwrap();
        store.delete_active_leaf("s_1").await.unwrap();
        store.delete_meta("s_1").await.unwrap();

        assert!(!path.exists());
        assert!(store.get_meta("s_1").await.unwrap().is_none());
        assert!(store.list_metas().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn hostile_ids_store_and_list_fine() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let id = "../escape attempt/чат 42";
        store.put_meta(&meta(id, "hostile")).await.unwrap();

        // The file landed inside data_dir, encoded.
        let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(entries.len(), 1);

        let metas = store.list_metas().await.unwrap();
        assert_eq!(metas.len(), 1);
        assert_eq!(metas[0].session_id, id);
        assert_eq!(metas[0].title, "hostile");
    }

    #[tokio::test]
    async fn failed_append_leaves_cache_consistent_with_disk() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "before")).await.unwrap();

        // Force the next append to fail: swap the session file for a
        // directory so the append open errors deterministically.
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();

        assert!(store.put_meta(&meta("s_1", "after")).await.is_err());
        assert!(
            store
                .put_entry("s_1", &entry("e_1", None, "one", 0))
                .await
                .is_err()
        );
        assert!(store.set_active_leaf("s_1", "e_1").await.is_err());

        // The cache still reflects the last durable state — a failed
        // write must not leave phantom in-memory state.
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().title,
            "before"
        );
        assert!(store.list_entries("s_1").await.unwrap().is_empty());
        assert!(store.get_active_leaf("s_1").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn unknown_session_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        assert!(store.get_meta("nope").await.unwrap().is_none());
        assert!(store.list_entries("nope").await.unwrap().is_empty());
        assert!(store.get_active_leaf("nope").await.unwrap().is_none());
    }

    /// Write a session file directly: one meta line, then `entries`
    /// message entries. Big enough that a cold replay takes real time.
    fn seed_session_file(dir: &Path, session_id: &str, title: &str, entries: usize) {
        let mut text = serde_json::to_string(&Record::Meta {
            meta: meta(session_id, title),
        })
        .unwrap();
        text.push('\n');
        for i in 0..entries {
            text.push_str(
                &serde_json::to_string(&Record::Entry {
                    entry: entry(&format!("e_seed_{i}"), None, "seed", 0),
                })
                .unwrap(),
            );
            text.push('\n');
        }
        let path = dir.join(format!("{}.jsonl", encode_session_id(session_id)));
        std::fs::write(path, text).unwrap();
    }

    /// The replay runs off the lock, so two callers can miss the cache and
    /// both replay the same session. Whoever inserts first wins; the other's
    /// replay is dropped. Publishing it anyway would let a
    /// replay that read the file BEFORE the winner appended overwrite the
    /// winner's state, losing that entry from the cache until a restart.
    /// The seam parks the first replay between its read and its insert so
    /// the interleaving is exact, not a matter of timing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_replay_that_loses_the_race_does_not_clobber_the_winner() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        seed_session_file(dir.path(), "s_1", "busy", 10);

        let (parked_tx, parked_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let first = AtomicBool::new(true);
        let mut store = FsStore::new(dir.path()).unwrap();
        store.after_replay = Some(Arc::new(move |_id: &str| {
            // Only the first replay parks; the winner's passes straight through.
            if first.swap(false, Ordering::SeqCst) {
                parked_tx.send(()).unwrap();
                if let Some(rx) = release_rx.lock().unwrap().take() {
                    rx.recv().unwrap();
                }
            }
        }));
        let store = Arc::new(store);

        // The loser: reads the 10-entry file, then parks before inserting.
        let loser = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.list_entries("s_1").await.unwrap().len() }
        });
        tokio::task::spawn_blocking(move || parked_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the first replay reached the seam");

        // The winner: appends to disk, replays (its own entry included), and
        // lands in the cache while the loser is still parked.
        store
            .put_entry("s_1", &entry("e_new", None, "new", 0))
            .await
            .unwrap();
        assert!(store.get_entry("s_1", "e_new").await.unwrap().is_some());

        release_tx.send(()).unwrap();
        let seen_by_loser = loser.await.unwrap();

        // The loser's stale replay must not have replaced the winner's state;
        // its own read runs against the cache, so it sees the new entry too.
        assert!(
            store.get_entry("s_1", "e_new").await.unwrap().is_some(),
            "a losing replay clobbered an entry appended while it ran"
        );
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 11);
        assert_eq!(seen_by_loser, 11);
    }

    /// A cold replay that read the file BEFORE a delete must not publish
    /// that state afterwards. The delete leaves an empty cache entry behind,
    /// so the late replay finds the slot taken
    /// and its stale state is dropped; its callback runs on the emptied
    /// session, exactly as if it had arrived after the delete.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_delete_that_overlaps_a_cold_replay_is_not_undone() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        seed_session_file(dir.path(), "s_1", "doomed", 3);
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));

        let (parked_tx, parked_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let first = AtomicBool::new(true);
        let mut store = FsStore::new(dir.path()).unwrap();
        store.after_replay = Some(Arc::new(move |_id: &str| {
            if first.swap(false, Ordering::SeqCst) {
                parked_tx.send(()).unwrap();
                if let Some(rx) = release_rx.lock().unwrap().take() {
                    rx.recv().unwrap();
                }
            }
        }));
        let store = Arc::new(store);

        // The reader replays the live file, then parks before publishing.
        let reader = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.get_meta("s_1").await.unwrap() }
        });
        tokio::task::spawn_blocking(move || parked_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the first replay reached the seam");

        // The service's delete order runs to completion meanwhile.
        store.delete_entries("s_1").await.unwrap();
        store.delete_active_leaf("s_1").await.unwrap();
        store.delete_meta("s_1").await.unwrap();
        assert!(!path.exists());

        release_tx.send(()).unwrap();
        assert!(
            reader.await.unwrap().is_none(),
            "the reader's callback ran on the emptied session"
        );
        assert!(
            store.get_meta("s_1").await.unwrap().is_none(),
            "a late replay resurrected a deleted session"
        );
        assert!(store.list_entries("s_1").await.unwrap().is_empty());
        assert!(!path.exists(), "a late replay must not bring the file back");

        // The id is reusable: the next write starts a fresh file.
        store.put_meta(&meta("s_1", "reborn")).await.unwrap();
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().title,
            "reborn"
        );
        assert!(path.exists());
    }

    /// Superseded revisions do not count: a file of streamed revisions has
    /// the live size of its last ones, on replay and on write.
    #[tokio::test]
    async fn live_size_counts_the_last_revision_of_each_entry() {
        let dir = tempfile::tempdir().unwrap();
        let text = "r".repeat(1_000);
        {
            let store = FsStore::new(dir.path()).unwrap();
            store.put_meta(&meta("s_1", "session")).await.unwrap();
            for revision in 0..50 {
                store
                    .put_entry("s_1", &entry("e_1", None, &text, revision))
                    .await
                    .unwrap();
            }
            let written = store.lock().slots["s_1"].bytes;
            assert!(written < 2_000, "revisions grew the size to {written}");
        }
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        assert!(std::fs::metadata(&path).unwrap().len() > 50_000);
        let live: u64 = FsStore::replay_file(&path, "s_1").unwrap().sizes.total();
        assert!((1_000..2_000).contains(&live), "{live}");
    }

    /// A session file that is one live entry plus many streamed revisions:
    /// over the prune size, and mostly superseded.
    async fn bloated_session(dir: &Path) -> PathBuf {
        let store = FsStore::new(dir).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        let first = store
            .commit_append("s_1", &entry("e_1", None, "first", 0), false)
            .await
            .unwrap();
        assert!(first.committed);
        let text = "r".repeat(20_000);
        for revision in 1..80 {
            store
                .put_entry("s_1", &entry("e_2", Some("e_1"), &text, revision))
                .await
                .unwrap();
        }
        store.set_active_leaf("s_1", "e_2").await.unwrap();
        let path = dir.join(format!("{}.jsonl", encode_session_id("s_1")));
        assert!(std::fs::metadata(&path).unwrap().len() > PRUNE_MIN_FILE_BYTES);
        path
    }

    fn file_len(path: &Path) -> u64 {
        std::fs::metadata(path).unwrap().len()
    }

    #[tokio::test]
    async fn a_file_that_is_mostly_one_large_meta_is_not_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let mut big = meta("s_1", "session");
        big.draft = Some("d".repeat(1_100_000));
        // Short superseded metas, then the large one: the file is over the
        // prune size, but a snapshot would be almost as large.
        store.put_meta(&meta("s_1", "a")).await.unwrap();
        store.put_meta(&meta("s_1", "b")).await.unwrap();
        store.put_meta(&big).await.unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        assert!(file_len(&path) > PRUNE_MIN_FILE_BYTES);
        let replayed = FsStore::replay_file(&path, "s_1").unwrap();
        assert!(replayed.session.entries.is_empty());
        assert!(!replayed.prune, "a prune would not halve this file");
    }

    #[tokio::test]
    async fn a_mostly_superseded_file_is_pruned_on_load_and_keeps_its_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = bloated_session(dir.path()).await;
        let before = FsStore::replay_file(&path, "s_1").unwrap();
        assert!(before.prune);

        let store = FsStore::new(dir.path()).unwrap();
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().title,
            "session"
        );
        assert!(file_len(&path) < 25_000, "pruned to {}", file_len(&path));

        // The pruned file replays to the same state, and is not pruned again.
        let after = FsStore::replay_file(&path, "s_1").unwrap();
        assert_eq!(after.session, before.session);
        assert!(!after.prune);

        // It stays a normal session: writes append, a commit stays idempotent.
        let again = store
            .commit_append("s_1", &entry("e_1", None, "first", 0), false)
            .await
            .unwrap();
        assert!(!again.committed, "the committed entry was forgotten");
        store
            .put_entry("s_1", &entry("e_3", Some("e_2"), "three", 0))
            .await
            .unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_file_with_a_line_this_version_cannot_read_is_not_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let path = bloated_session(dir.path()).await;
        // A record type from a newer version, say.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(b"{\"type\":\"from_the_future\"}\n").unwrap();
        drop(file);
        let len = file_len(&path);

        let store = FsStore::new(dir.path()).unwrap();
        store.get_meta("s_1").await.unwrap();
        assert_eq!(file_len(&path), len);
    }

    /// A state the snapshot cannot rebuild exactly is not pruned. Here a
    /// cleared leaf leaves a legacy append pending, which a snapshot (no
    /// leaf record for an empty leaf) would not carry.
    #[tokio::test]
    async fn a_state_the_snapshot_cannot_rebuild_is_not_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let path = bloated_session(dir.path()).await;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(b"{\"type\":\"leaf\",\"entry_id\":null}\n")
            .unwrap();
        drop(file);

        let replayed = FsStore::replay_file(&path, "s_1").unwrap();
        assert!(!replayed.session.snapshot_is_faithful());
        assert!(!replayed.prune);
    }

    #[tokio::test]
    async fn an_unknown_field_blocks_pruning_only_on_a_live_record() {
        let text = "r".repeat(20_000);
        let line = |revision: u64| {
            let mut value = serde_json::to_value(Record::Entry {
                entry: entry("e_1", None, &text, revision),
            })
            .unwrap();
            value["entry"]["added_by_a_newer_version"] = serde_json::json!(true);
            serde_json::to_string(&value).unwrap()
        };
        let plain = |revision: u64| {
            serde_json::to_string(&Record::Entry {
                entry: entry("e_1", None, &text, revision),
            })
            .unwrap()
        };
        let meta_line = serde_json::to_string(&Record::Meta {
            meta: meta("s_1", "session"),
        })
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));

        // Unknown field on the last revision: rewriting would drop it.
        let mut body = vec![meta_line.clone()];
        body.extend((0..80).map(plain));
        body.push(line(80));
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        assert!(!FsStore::replay_file(&path, "s_1").unwrap().prune);

        // Only on superseded revisions: nothing live is lost.
        let mut body = vec![meta_line];
        body.extend((0..80).map(line));
        body.push(plain(80));
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        assert!(FsStore::replay_file(&path, "s_1").unwrap().prune);
    }

    /// A revision that grows an entry grows the session's size, so many
    /// sessions with growing entries still trigger eviction.
    #[tokio::test]
    async fn a_revision_that_grows_an_entry_counts_toward_the_budget() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .put_entry("s_1", &entry("e_1", None, "small", 0))
            .await
            .unwrap();
        let small = store.lock().slots["s_1"].bytes;
        store
            .put_entry("s_1", &entry("e_1", None, &"g".repeat(10_000), 1))
            .await
            .unwrap();
        let grown = store.lock().slots["s_1"].bytes;
        assert!(grown > small + 9_000, "{small} -> {grown}");
        assert_eq!(store.lock().bytes, grown);

        // A delete that drops the entry stops counting it; the meta stays.
        let meta_bytes = store.lock().slots["s_1"].sizes.meta;
        assert!(meta_bytes > 0);
        store.delete_entries("s_1").await.unwrap();
        assert_eq!(store.lock().slots["s_1"].bytes, meta_bytes);
        assert_eq!(store.lock().bytes, meta_bytes);
        store.delete_meta("s_1").await.unwrap();
        assert_eq!(store.lock().bytes, 0);
    }

    /// The running live-size total always equals a full recount, both in
    /// the cache and against a fresh replay of the file, across appends,
    /// growing revisions, meta rewrites, commits, deletes and a snapshot
    /// rewrite. (`LiveSizes` also checks itself after every change in tests.)
    #[tokio::test]
    async fn live_size_running_total_matches_a_recount() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        let check = |store: &FsStore| {
            let cache = store.lock();
            let slot = &cache.slots["s_1"];
            let recount = slot.sizes.entries.values().sum::<u64>() + slot.sizes.meta;
            assert_eq!(slot.sizes.total(), recount);
            assert_eq!(slot.bytes, recount);
            assert_eq!(cache.bytes, recount);
            let replayed = FsStore::replay_file(&path, "s_1").unwrap().sizes;
            assert_eq!(replayed.total(), recount, "cache and replay disagree");
        };

        store.put_meta(&meta("s_1", "session")).await.unwrap();
        check(&store);
        for i in 0..20 {
            let id = format!("e_{i}");
            store
                .put_entry("s_1", &entry(&id, None, "x", 0))
                .await
                .unwrap();
        }
        check(&store);
        for revision in 1..10 {
            let text = "g".repeat(revision as usize * 500);
            store
                .put_entry("s_1", &entry("e_3", None, &text, revision))
                .await
                .unwrap();
            check(&store);
        }
        let drafted = SessionMeta {
            draft: Some("d".repeat(4_000)),
            ..meta("s_1", "session")
        };
        store.put_meta(&drafted).await.unwrap();
        check(&store);
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        check(&store);
        store
            .commit_append("s_1", &entry("c_1", None, "committed", 0), false)
            .await
            .unwrap();
        check(&store);
        store.set_active_leaf("s_1", "c_1").await.unwrap();
        check(&store);
        // A snapshot rewrite drops every entry; the meta stays.
        store.delete_entries("s_1").await.unwrap();
        check(&store);
        store
            .put_entry("s_1", &entry("e_new", None, "again", 0))
            .await
            .unwrap();
        check(&store);
        store.delete_meta("s_1").await.unwrap();
        let cache = store.lock();
        if let Some(slot) = cache.slots.get("s_1") {
            assert_eq!(
                slot.sizes.total(),
                slot.sizes.entries.values().sum::<u64>() + slot.sizes.meta
            );
            assert_eq!(cache.bytes, slot.bytes);
        }
    }

    /// The current meta counts toward the budget, replacing its previous
    /// size: sessions holding only a large draft still trigger eviction,
    /// both as written and as replayed.
    #[tokio::test]
    async fn draft_only_sessions_count_toward_the_budget() {
        let dir = tempfile::tempdir().unwrap();
        let drafted = |id: &str, size: usize| SessionMeta {
            draft: Some("d".repeat(size)),
            ..meta(id, "session")
        };
        {
            let store = FsStore::new(dir.path()).unwrap();
            store.lock().budget = 15_000;
            store.put_meta(&meta("s_old", "session")).await.unwrap();
            store.put_meta(&meta("s_new", "session")).await.unwrap();
            // Rewriting the draft replaces its size; it does not add up.
            for _ in 0..5 {
                store.put_meta(&drafted("s_old", 6_000)).await.unwrap();
            }
            let old = store.lock().slots["s_old"].bytes;
            assert!((6_000..7_000).contains(&old), "{old}");
            assert!(store.lock().slots.contains_key("s_old"));
            store.put_meta(&drafted("s_new", 10_000)).await.unwrap();
            let cache = store.lock();
            assert!(cache.slots.contains_key("s_new"));
            assert!(
                !cache.slots.contains_key("s_old"),
                "the older draft-only session is evicted"
            );
            assert!(cache.bytes <= cache.budget, "{}", cache.bytes);
        }
        // Reloaded sessions count their meta too.
        let store = FsStore::new(dir.path()).unwrap();
        store.lock().budget = 15_000;
        store.get_meta("s_old").await.unwrap();
        store.get_meta("s_new").await.unwrap();
        let cache = store.lock();
        assert!(cache.slots.contains_key("s_new"));
        assert!(!cache.slots.contains_key("s_old"));
    }

    /// The backward scan accepts only what replay accepts: an `append`
    /// without its `entry` is rejected by both.
    #[tokio::test]
    async fn list_metas_rejects_a_meta_that_replay_rejects() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = FsStore::new(dir.path()).unwrap();
            store.put_meta(&meta("s_1", "valid")).await.unwrap();
        }
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        let broken = serde_json::json!({"type": "append", "meta": meta("s_1", "broken")});
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file, "{broken}").unwrap();
        drop(file);

        let store = FsStore::new(dir.path()).unwrap();
        let listed = store.list_metas().await.unwrap();
        assert_eq!(listed[0].title, "valid");
        assert_eq!(store.get_meta("s_1").await.unwrap().unwrap().title, "valid");
    }

    /// A delete keeps the leaf but drops its entry and the committed ids.
    /// After a reload, the same id must commit again, as it does without one.
    #[tokio::test]
    async fn a_reload_after_delete_entries_does_not_commit_the_deleted_leaf() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = FsStore::new(dir.path()).unwrap();
            store.put_meta(&meta("s_1", "session")).await.unwrap();
            store
                .commit_append("s_1", &entry("e_1", None, "first", 0), false)
                .await
                .unwrap();
            store.delete_entries("s_1").await.unwrap();
            let replayed = FsStore::replay_file(
                &dir.path()
                    .join(format!("{}.jsonl", encode_session_id("s_1"))),
                "s_1",
            )
            .unwrap();
            assert!(
                replayed.session.committed.is_empty(),
                "a deleted leaf came back committed"
            );
        }
        let store = FsStore::new(dir.path()).unwrap();
        let again = store
            .commit_append("s_1", &entry("e_1", None, "again", 0), false)
            .await
            .unwrap();
        assert!(again.committed);
    }

    /// Two cold loads of a bloated file both write a pruned copy; the one
    /// that finds the session cached when it is done removes its copy, so
    /// one prune lands and no temporary file is left.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_prune_that_loses_the_race_removes_its_copy() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let path = bloated_session(dir.path()).await;
        let before = FsStore::replay_file(&path, "s_1").unwrap().session;

        let (parked_tx, parked_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let first = AtomicBool::new(true);
        let mut store = FsStore::new(dir.path()).unwrap();
        store.after_replay = Some(Arc::new(move |_id: &str| {
            if first.swap(false, Ordering::SeqCst) {
                parked_tx.send(()).unwrap();
                if let Some(rx) = release_rx.lock().unwrap().take() {
                    rx.recv().unwrap();
                }
            }
        }));
        let store = Arc::new(store);

        // The loser has replayed and written its pruned copy, then parks.
        let loser = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.list_entries("s_1").await.unwrap().len() }
        });
        tokio::task::spawn_blocking(move || parked_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the first replay reached the seam");
        // The winner prunes and caches the session meanwhile.
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 2);
        assert!(file_len(&path) < PRUNE_MIN_FILE_BYTES);

        release_tx.send(()).unwrap();
        assert_eq!(loser.await.unwrap(), 2);
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "temporary files left: {left:?}");
        assert_eq!(FsStore::replay_file(&path, "s_1").unwrap().session, before);
    }

    #[tokio::test]
    async fn a_cancelled_load_removes_its_pruned_copy() {
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let path = bloated_session(dir.path()).await;
        let bloated = file_len(&path);
        let temporary = |dir: &Path| -> Vec<String> {
            std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.ends_with(".tmp"))
                .collect()
        };

        let (parked_tx, parked_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let mut store = FsStore::new(dir.path()).unwrap();
        store.after_replay = Some(Arc::new(move |_id: &str| {
            parked_tx.send(()).unwrap();
            if let Some(rx) = release_rx.lock().unwrap().take() {
                rx.recv().unwrap();
            }
        }));
        let store = Arc::new(store);

        // The load replays and writes its pruned copy, then parks.
        let load = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.list_entries("s_1").await }
        });
        tokio::task::spawn_blocking(move || parked_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the replay reached the seam");
        assert_eq!(temporary(dir.path()).len(), 1);

        // Its caller goes away; the blocking task finishes and is dropped.
        load.abort();
        assert!(load.await.unwrap_err().is_cancelled());
        release_tx.send(()).unwrap();
        for _ in 0..100 {
            if temporary(dir.path()).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            temporary(dir.path()).is_empty(),
            "temporary files left: {:?}",
            temporary(dir.path())
        );
        assert_eq!(file_len(&path), bloated);
    }

    /// An assistant reply at `revision`, streaming or final.
    fn reply(id: &str, parent: &str, text: &str, revision: u64, streaming: bool) -> SessionEntry {
        SessionEntry::Message {
            id: id.into(),
            parent_id: Some(parent.into()),
            timestamp: 1,
            revision,
            origin: None,
            message: Box::new(AgentMessage::Assistant {
                content: vec![ContentBlock::Text { text: text.into() }],
                stop_reason: StopReason::End,
                native_stop_reason: None,
                error_message: None,
                error_kind: None,
                warnings: None,
                usage: None,
                agent: None,
                streaming,
                model: "m".into(),
                provider: "p".into(),
                timestamp: 1,
            }),
        }
    }

    /// A turn as the harness writes it: the user message, the reply
    /// appended empty and streaming, then `revisions` streamed updates (each
    /// an entry revision and a meta, as `session::update-message` writes),
    /// growing the reply to 20 kB. The final write is left to the caller.
    async fn stream_a_reply(store: &FsStore, revisions: u64) -> PathBuf {
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .commit_append("s_1", &entry("e_1", None, "question", 0), false)
            .await
            .unwrap();
        store
            .commit_append("s_1", &reply("e_2", "e_1", "", 0, true), false)
            .await
            .unwrap();
        for revision in 1..=revisions {
            let text = "r".repeat((20_000 * revision / revisions) as usize);
            store
                .put_entry("s_1", &reply("e_2", "e_1", &text, revision, true))
                .await
                .unwrap();
            let mut updated = meta("s_1", "session");
            updated.updated_at = revision as i64;
            store.put_meta(&updated).await.unwrap();
        }
        store
            .dir()
            .join(format!("{}.jsonl", encode_session_id("s_1")))
    }

    fn cached(store: &FsStore) -> LoadedSession {
        store.lock().slots["s_1"].session.clone()
    }

    /// Lines of the file that are a record of entry `id`.
    fn entry_lines(path: &Path, id: &str) -> usize {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter(|line| line.contains(&format!("\"id\":\"{id}\"")))
            .count()
    }

    #[tokio::test]
    async fn a_streamed_reply_is_consolidated_when_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let path = stream_a_reply(&store, 120).await;
        let streamed = file_len(&path);
        assert!(streamed > PRUNE_MIN_FILE_BYTES, "{streamed}");
        assert_eq!(entry_lines(&path, "e_2"), 121);

        // The final write: stop reason set, stream over.
        let text = "r".repeat(20_000);
        store
            .put_entry("s_1", &reply("e_2", "e_1", &text, 121, false))
            .await
            .unwrap();
        assert!(file_len(&path) < 25_000, "{}", file_len(&path));
        assert_eq!(
            entry_lines(&path, "e_2"),
            1,
            "a superseded revision is left"
        );
        let on_disk = FsStore::replay_file(&path, "s_1").unwrap();
        assert_eq!(on_disk.session, cached(&store));
        assert!(!on_disk.prune);

        // update-message's meta write lands after it, as a normal append.
        let mut last = meta("s_1", "session");
        last.updated_at = 999;
        store.put_meta(&last).await.unwrap();
        let state = cached(&store);
        assert_eq!(FsStore::replay_file(&path, "s_1").unwrap().session, state);

        // A restart reads the same session, and the commits still hold.
        let store = FsStore::new(dir.path()).unwrap();
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().updated_at,
            999
        );
        assert_eq!(cached(&store), state);
        let again = store
            .commit_append("s_1", &reply("e_2", "e_1", "", 0, true), false)
            .await
            .unwrap();
        assert!(!again.committed, "the committed reply was forgotten");
        assert_eq!(again.entry.revision(), 121);
    }

    /// Mid-stream nothing is rewritten, and the last revision is what any
    /// later prune keeps.
    #[tokio::test]
    async fn a_reply_still_streaming_is_not_consolidated() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let path = stream_a_reply(&store, 120).await;
        assert!(file_len(&path) > PRUNE_MIN_FILE_BYTES);
        assert_eq!(entry_lines(&path, "e_2"), 121);
        // A non-final update of another entry does not end the stream.
        store
            .put_entry("s_1", &entry("e_1", None, "question, edited", 1))
            .await
            .unwrap();
        assert_eq!(entry_lines(&path, "e_2"), 121);
        let state = cached(&store);

        // The writer dies mid-turn: the next load prunes (migration path)
        // and keeps the last streamed revision, still streaming.
        drop(store);
        let store = FsStore::new(dir.path()).unwrap();
        let e2 = store.get_entry("s_1", "e_2").await.unwrap().unwrap();
        assert_eq!(e2.revision(), 120);
        assert!(is_streaming(&e2));
        assert_eq!(cached(&store), state);
        assert!(file_len(&path) < 25_000);
    }

    /// A file an older version wrote (no write-time consolidation) is still
    /// pruned when loaded: the one-time migration.
    #[tokio::test]
    async fn a_legacy_bloated_file_is_still_pruned_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let path = stream_a_reply(&store, 120).await;
        // What an older version left: the final write appended too.
        let text = "r".repeat(20_000);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let line = serde_json::to_string(&Record::Entry {
            entry: reply("e_2", "e_1", &text, 121, false),
        })
        .unwrap();
        writeln!(file, "{line}").unwrap();
        drop(file);
        drop(store);
        let before = FsStore::replay_file(&path, "s_1").unwrap();
        assert!(before.prune);

        let store = FsStore::new(dir.path()).unwrap();
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 2);
        assert!(file_len(&path) < 25_000);
        assert_eq!(entry_lines(&path, "e_2"), 1);
        assert_eq!(cached(&store), before.session);
    }

    /// A consolidation or a load-time prune replaces the file, and the
    /// cache then counts the compact file's records: the current meta (here
    /// a large draft) still counts, so a second draft-heavy session evicts
    /// the first.
    #[tokio::test]
    async fn a_consolidated_or_pruned_session_still_counts_its_draft() {
        let dir = tempfile::tempdir().unwrap();
        let draft = |id: &str| SessionMeta {
            draft: Some("d".repeat(40_000)),
            ..meta(id, "session")
        };
        let live = |store: &FsStore, id: &str| {
            let cache = store.lock();
            let slot = &cache.slots[id];
            (slot.bytes, slot.sizes.meta)
        };
        let path = {
            let store = FsStore::new(dir.path()).unwrap();
            let path = stream_a_reply(&store, 120).await;
            store.put_meta(&draft("s_1")).await.unwrap();
            let text = "r".repeat(20_000);
            store
                .put_entry("s_1", &reply("e_2", "e_1", &text, 121, false))
                .await
                .unwrap();
            assert_eq!(entry_lines(&path, "e_2"), 1, "not consolidated");

            // The counted size is the compact file's, meta included.
            let (bytes, meta_bytes) = live(&store, "s_1");
            let on_disk = FsStore::replay_file(&path, "s_1").unwrap().sizes;
            assert_eq!(bytes, on_disk.total());
            assert_eq!(meta_bytes, on_disk.meta);
            assert!(meta_bytes > 40_000, "{meta_bytes}");
            assert_eq!(store.lock().bytes, bytes);

            // A second draft-heavy session over the budget evicts it.
            store.lock().budget = bytes + 30_000;
            store.put_meta(&draft("s_2")).await.unwrap();
            let cache = store.lock();
            assert!(cache.slots.contains_key("s_2"));
            assert!(!cache.slots.contains_key("s_1"), "s_1 is not evicted");
            assert!(cache.bytes <= cache.budget, "{}", cache.bytes);
            path
        };

        // The same through a load-time prune of a file an older version
        // wrote: every revision, then the final write, appended.
        std::fs::remove_file(&path).unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        stream_a_reply(&store, 120).await;
        store.put_meta(&draft("s_1")).await.unwrap();
        drop(store);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let line = serde_json::to_string(&Record::Entry {
            entry: reply("e_2", "e_1", &"r".repeat(20_000), 121, false),
        })
        .unwrap();
        writeln!(file, "{line}").unwrap();
        drop(file);
        assert!(FsStore::replay_file(&path, "s_1").unwrap().prune);

        let store = FsStore::new(dir.path()).unwrap();
        store.get_meta("s_1").await.unwrap();
        assert_eq!(entry_lines(&path, "e_2"), 1, "not pruned");
        let (bytes, meta_bytes) = live(&store, "s_1");
        let on_disk = FsStore::replay_file(&path, "s_1").unwrap().sizes;
        assert_eq!(bytes, on_disk.total());
        assert_eq!(meta_bytes, on_disk.meta);
        assert!(meta_bytes > 40_000, "{meta_bytes}");

        store.lock().budget = bytes + 30_000;
        store.get_meta("s_2").await.unwrap();
        let cache = store.lock();
        assert!(cache.slots.contains_key("s_2"));
        assert!(!cache.slots.contains_key("s_1"), "s_1 is not evicted");
    }

    /// Records appended while the consolidated copy is written off the lock
    /// are carried over into it, not lost.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_write_during_a_consolidation_is_carried_into_the_copy() {
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let (parked_tx, parked_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let mut store = FsStore::new(dir.path()).unwrap();
        store.before_consolidation_swap = Some(Arc::new(move |_id: &str| {
            if let Some(rx) = release_rx.lock().unwrap().take() {
                parked_tx.send(()).unwrap();
                rx.recv().unwrap();
            }
        }));
        let store = Arc::new(store);
        let path = stream_a_reply(&store, 120).await;

        let finisher = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                let text = "r".repeat(20_000);
                store
                    .put_entry("s_1", &reply("e_2", "e_1", &text, 121, false))
                    .await
                    .unwrap();
            }
        });
        tokio::task::spawn_blocking(move || parked_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the consolidation reached the seam");
        // Written after the copy, before the swap.
        let mut renamed = meta("s_1", "renamed meanwhile");
        renamed.updated_at = 7;
        store.put_meta(&renamed).await.unwrap();
        store
            .put_entry("s_1", &entry("e_3", Some("e_2"), "next", 0))
            .await
            .unwrap();
        release_tx.send(()).unwrap();
        finisher.await.unwrap();

        assert!(file_len(&path) < 25_000, "{}", file_len(&path));
        let state = cached(&store);
        assert_eq!(state.meta.as_ref().unwrap().title, "renamed meanwhile");
        assert!(state.entries.contains_key("e_3"));
        assert_eq!(FsStore::replay_file(&path, "s_1").unwrap().session, state);
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "temporary files left: {left:?}");
    }

    /// A snapshot rewrite while the copy is written makes it stale: it is
    /// dropped, and the rewrite stands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_consolidation_that_loses_to_a_rewrite_is_dropped() {
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let (parked_tx, parked_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let mut store = FsStore::new(dir.path()).unwrap();
        store.before_consolidation_swap = Some(Arc::new(move |_id: &str| {
            if let Some(rx) = release_rx.lock().unwrap().take() {
                parked_tx.send(()).unwrap();
                rx.recv().unwrap();
            }
        }));
        let store = Arc::new(store);
        let path = stream_a_reply(&store, 120).await;

        let finisher = tokio::spawn({
            let store = Arc::clone(&store);
            async move {
                store
                    .put_entry("s_1", &reply("e_2", "e_1", "done", 121, false))
                    .await
                    .unwrap();
            }
        });
        tokio::task::spawn_blocking(move || parked_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the consolidation reached the seam");
        store.delete_active_leaf("s_1").await.unwrap();
        let rewritten = std::fs::read(&path).unwrap();
        release_tx.send(()).unwrap();
        finisher.await.unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), rewritten);
        let state = cached(&store);
        assert_eq!(state.leaf, None);
        assert_eq!(FsStore::replay_file(&path, "s_1").unwrap().session, state);
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "temporary files left: {left:?}");
    }

    /// A small session is left alone when its reply ends: below the size
    /// threshold a rewrite would cost more than it saves.
    #[tokio::test]
    async fn a_small_session_is_not_rewritten_when_its_reply_ends() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let path = stream_a_reply(&store, 5).await;
        store
            .put_entry("s_1", &reply("e_2", "e_1", "done", 6, false))
            .await
            .unwrap();
        assert_eq!(entry_lines(&path, "e_2"), 7);
    }

    #[test]
    fn opening_the_store_removes_temporary_files_a_crash_left() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["s_1.jsonl.tmp", "s_1.jsonl.prune-3.tmp"] {
            std::fs::write(dir.path().join(name), "partial").unwrap();
        }
        std::fs::write(dir.path().join("s_1.jsonl"), "").unwrap();
        FsStore::new(dir.path()).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["s_1.jsonl"]);
    }

    /// After `delete_entries` (with or without `delete_meta`), a reload
    /// must not change what later writes do: re-adding the deleted leaf's
    /// id and writing the meta, then committing that id, commits it either
    /// way.
    #[tokio::test]
    async fn a_reload_after_delete_entries_changes_nothing_later_writes_do() {
        async fn run(delete_meta: bool, reload: bool) -> bool {
            let dir = tempfile::tempdir().unwrap();
            let mut store = FsStore::new(dir.path()).unwrap();
            store.put_meta(&meta("s_1", "session")).await.unwrap();
            store
                .commit_append("s_1", &entry("e_1", None, "first", 0), false)
                .await
                .unwrap();
            store.delete_entries("s_1").await.unwrap();
            if delete_meta {
                store.delete_meta("s_1").await.unwrap();
            }
            let cached = store.lock().session("s_1").clone();
            let path = dir
                .path()
                .join(format!("{}.jsonl", encode_session_id("s_1")));
            assert_eq!(FsStore::replay_file(&path, "s_1").unwrap().session, cached);
            if reload {
                store = FsStore::new(dir.path()).unwrap();
            }
            store
                .put_entry("s_1", &entry("e_1", None, "again", 0))
                .await
                .unwrap();
            store.put_meta(&meta("s_1", "session")).await.unwrap();
            store
                .commit_append("s_1", &entry("e_1", None, "again", 0), false)
                .await
                .unwrap()
                .committed
        }
        for delete_meta in [false, true] {
            assert!(run(delete_meta, false).await, "delete_meta={delete_meta}");
            assert!(
                run(delete_meta, true).await,
                "delete_meta={delete_meta}, reloaded"
            );
        }
    }

    /// An `append` keeps supplying the leaf and a commit after later
    /// records replace its entry and meta, so a field this version does not
    /// model on it blocks pruning too.
    #[tokio::test]
    async fn an_unknown_field_on_a_replaced_append_blocks_pruning() {
        let text = "r".repeat(20_000);
        let mut append = serde_json::to_value(Record::Append {
            entry: entry("e_1", None, "first", 0),
            meta: meta("s_1", "session"),
        })
        .unwrap();
        append["added_by_a_newer_version"] = serde_json::json!(true);
        let mut body = vec![serde_json::to_string(&append).unwrap()];
        body.extend((1..80).map(|revision| {
            serde_json::to_string(&Record::Entry {
                entry: entry("e_1", None, &text, revision),
            })
            .unwrap()
        }));
        body.push(
            serde_json::to_string(&Record::Meta {
                meta: meta("s_1", "renamed"),
            })
            .unwrap(),
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        assert!(!FsStore::replay_file(&path, "s_1").unwrap().prune);

        // Without the field, the same file is pruned.
        body[0] = serde_json::to_string(&Record::Append {
            entry: entry("e_1", None, "first", 0),
            meta: meta("s_1", "session"),
        })
        .unwrap();
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        assert!(FsStore::replay_file(&path, "s_1").unwrap().prune);
    }

    #[test]
    fn an_unknown_field_on_a_meta_that_commits_a_legacy_append_blocks_pruning() {
        let text = "r".repeat(20_000);
        let record = |r: Record| serde_json::to_string(&r).unwrap();
        let mut committing = serde_json::to_value(Record::Meta {
            meta: meta("s_1", "session"),
        })
        .unwrap();
        committing["added_by_a_newer_version"] = serde_json::json!(true);
        // A legacy append (entry, leaf, meta), then streamed revisions and
        // a later meta that replaces the committing one.
        let mut body = vec![
            record(Record::Entry {
                entry: entry("e_1", None, "first", 0),
            }),
            record(Record::Leaf {
                entry_id: Some("e_1".into()),
                settled: false,
            }),
            serde_json::to_string(&committing).unwrap(),
        ];
        body.extend((1..80).map(|revision| {
            record(Record::Entry {
                entry: entry("e_1", None, &text, revision),
            })
        }));
        body.push(record(Record::Meta {
            meta: meta("s_1", "renamed"),
        }));
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        let replayed = FsStore::replay_file(&path, "s_1").unwrap();
        assert!(replayed.session.committed.contains("e_1"));
        assert!(!replayed.prune);

        // Without the field, the same file is pruned.
        body[2] = record(Record::Meta {
            meta: meta("s_1", "session"),
        });
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        assert!(FsStore::replay_file(&path, "s_1").unwrap().prune);
    }

    #[test]
    fn a_legacy_commit_stops_at_a_parent_cycle() {
        let record = |r: Record| serde_json::to_string(&r).unwrap();
        // A is its own parent; B and C are each other's.
        for (leaf, entries) in [
            ("e_a", vec![entry("e_a", Some("e_a"), "a", 0)]),
            (
                "e_b",
                vec![
                    entry("e_b", Some("e_c"), "b", 0),
                    entry("e_c", Some("e_b"), "c", 0),
                ],
            ),
        ] {
            let mut body: Vec<String> = entries
                .iter()
                .map(|entry| {
                    record(Record::Entry {
                        entry: entry.clone(),
                    })
                })
                .collect();
            body.push(record(Record::Leaf {
                entry_id: Some(leaf.into()),
                settled: false,
            }));
            body.push(record(Record::Meta {
                meta: meta("s_1", "session"),
            }));
            let dir = tempfile::tempdir().unwrap();
            let path = dir
                .path()
                .join(format!("{}.jsonl", encode_session_id("s_1")));
            std::fs::write(&path, body.join("\n") + "\n").unwrap();
            let replayed = FsStore::replay_file(&path, "s_1").unwrap();
            assert_eq!(replayed.session.committed.len(), entries.len());
        }
    }

    #[test]
    fn an_unknown_field_on_an_entry_a_legacy_commit_walked_blocks_pruning() {
        let text = "r".repeat(20_000);
        let record = |r: Record| serde_json::to_string(&r).unwrap();
        let mut walked = serde_json::to_value(Record::Entry {
            entry: entry("e_c", Some("e_a"), "c", 0),
        })
        .unwrap();
        walked["entry"]["added_by_a_newer_version"] = serde_json::json!(true);
        // A legacy append of C (parent A) commits C and A. Later revisions
        // move C under B, so the first C record is not live, but its
        // parent chose what was committed.
        let mut body = vec![
            record(Record::Entry {
                entry: entry("e_a", None, "a", 0),
            }),
            record(Record::Entry {
                entry: entry("e_b", None, "b", 0),
            }),
            serde_json::to_string(&walked).unwrap(),
            record(Record::Leaf {
                entry_id: Some("e_c".into()),
                settled: false,
            }),
            record(Record::Meta {
                meta: meta("s_1", "session"),
            }),
        ];
        body.extend((1..80).map(|revision| {
            record(Record::Entry {
                entry: entry("e_c", Some("e_b"), &text, revision),
            })
        }));
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        let replayed = FsStore::replay_file(&path, "s_1").unwrap();
        assert!(replayed.session.committed.contains("e_a"));
        assert!(!replayed.session.committed.contains("e_b"));
        assert!(!replayed.prune);

        // Without the field, the same file is pruned.
        body[2] = record(Record::Entry {
            entry: entry("e_c", Some("e_a"), "c", 0),
        });
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        assert!(FsStore::replay_file(&path, "s_1").unwrap().prune);
    }

    /// The cache drops least recently used sessions past its budget, and a
    /// dropped session replays its writes when next touched.
    #[tokio::test]
    async fn sessions_past_the_budget_are_evicted_and_reload_their_writes() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        // Room for about two of these sessions.
        store.lock().budget = 2_500;
        for i in 0..4 {
            let id = format!("s_{i}");
            store.put_meta(&meta(&id, "session")).await.unwrap();
            store
                .put_entry(&id, &entry("e_1", None, &"w".repeat(1_000), 0))
                .await
                .unwrap();
        }
        {
            let cache = store.lock();
            assert!(
                cache.bytes <= cache.budget,
                "{} > {}",
                cache.bytes,
                cache.budget
            );
            assert!(cache.slots.contains_key("s_3"), "the newest session stays");
            assert!(
                !cache.slots.contains_key("s_0"),
                "the oldest session is evicted"
            );
            assert_eq!(
                cache.bytes,
                cache.slots.values().map(|s| s.bytes).sum::<u64>()
            );
        }
        // An evicted session comes back from its file, writes included.
        store
            .put_entry("s_0", &entry("e_2", Some("e_1"), "after", 0))
            .await
            .unwrap();
        assert_eq!(store.list_entries("s_0").await.unwrap().len(), 2);
        assert_eq!(
            store.get_meta("s_0").await.unwrap().unwrap().title,
            "session"
        );
        // A session larger than the whole budget is still served whole.
        store.lock().budget = 10;
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 1);
        assert_eq!(store.lock().slots.len(), 1);
    }

    /// A replay that read the file, then saw the session cached, written
    /// and evicted before it could publish, must not publish what it read:
    /// that state lacks the write. It reads the file again instead.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_replay_that_outlives_an_eviction_reads_the_file_again() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        seed_session_file(dir.path(), "s_1", "busy", 10);
        seed_session_file(dir.path(), "s_2", "other", 10);

        let (parked_tx, parked_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let first = AtomicBool::new(true);
        let mut store = FsStore::new(dir.path()).unwrap();
        store.after_replay = Some(Arc::new(move |_id: &str| {
            if first.swap(false, Ordering::SeqCst) {
                parked_tx.send(()).unwrap();
                if let Some(rx) = release_rx.lock().unwrap().take() {
                    rx.recv().unwrap();
                }
            }
        }));
        let store = Arc::new(store);

        // The late reader: reads the 10-entry file, then parks.
        let reader = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.list_entries("s_1").await.unwrap().len() }
        });
        tokio::task::spawn_blocking(move || parked_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the first replay reached the seam");

        // Meanwhile s_1 is loaded and written, then evicted by loading s_2.
        store
            .put_entry("s_1", &entry("e_new", None, "new", 0))
            .await
            .unwrap();
        store.lock().budget = 0;
        store.get_meta("s_2").await.unwrap();
        assert!(!store.lock().slots.contains_key("s_1"), "s_1 was evicted");
        store.lock().budget = CACHE_BUDGET_BYTES;

        release_tx.send(()).unwrap();
        assert_eq!(reader.await.unwrap(), 11, "the reader saw the write");
        assert!(
            store.get_entry("s_1", "e_new").await.unwrap().is_some(),
            "a replay from before the eviction dropped a write"
        );
    }

    /// Committed ids belong to the entries: deleting the entries forgets them, so they are not
    /// kept in the cache or written back as `Commit` records for a session that may be reused.
    #[tokio::test]
    async fn delete_entries_forgets_committed_ids() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        let first = store
            .commit_append("s_1", &entry("e_1", None, "first", 0), false)
            .await
            .unwrap();
        assert!(first.committed);

        store.delete_entries("s_1").await.unwrap();
        assert!(store.lock().session("s_1").committed.is_empty());
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        assert!(
            !std::fs::read_to_string(path)
                .unwrap()
                .contains("\"commit\"")
        );

        let again = store
            .commit_append("s_1", &entry("e_1", None, "again", 0), false)
            .await
            .unwrap();
        assert!(again.committed);
    }

    /// Cold loads of different sessions run side by side on the blocking
    /// pool; each lands in the cache under its own key.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn many_cold_sessions_load_concurrently() {
        let dir = tempfile::tempdir().unwrap();
        const SESSIONS: usize = 32;
        for i in 0..SESSIONS {
            seed_session_file(dir.path(), &format!("s_{i}"), &format!("title {i}"), 50);
        }

        let store = std::sync::Arc::new(FsStore::new(dir.path()).unwrap());
        let mut tasks = tokio::task::JoinSet::new();
        for i in 0..SESSIONS {
            let store = std::sync::Arc::clone(&store);
            tasks.spawn(async move {
                let id = format!("s_{i}");
                let title = store.get_meta(&id).await.unwrap().unwrap().title;
                let entries = store.list_entries(&id).await.unwrap().len();
                (i, title, entries)
            });
        }
        while let Some(joined) = tasks.join_next().await {
            let (i, title, entries) = joined.unwrap();
            assert_eq!(title, format!("title {i}"));
            assert_eq!(entries, 50);
        }
        assert_eq!(store.lock().slots.len(), SESSIONS);
    }

    /// A replay that fails (here: the session path is a directory, so the
    /// read errors with something other than NotFound) surfaces as an error
    /// and leaves nothing in the cache, so a later successful write is not
    /// shadowed by a poisoned or empty cached state.
    #[tokio::test]
    async fn failed_replay_errors_and_is_not_cached() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        std::fs::create_dir(&path).unwrap();

        let err = store.get_meta("s_1").await.unwrap_err();
        assert!(err.to_string().contains("s_1"), "{err}");
        assert!(store.list_entries("s_1").await.is_err());
        assert!(
            store.lock().slots.is_empty(),
            "a failed replay must not be cached"
        );

        // The operator fixes the disk; the next touch replays for real.
        std::fs::remove_dir(&path).unwrap();
        store.put_meta(&meta("s_1", "recovered")).await.unwrap();
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().title,
            "recovered"
        );
    }

    fn attachment(session_id: &str, id: &str, name: &str, bytes: &[u8]) -> AttachmentMeta {
        AttachmentMeta {
            attachment_id: id.into(),
            session_id: session_id.into(),
            name: name.into(),
            mime: "application/octet-stream".into(),
            size: bytes.len() as u64,
            sha256: "00".into(),
            created_at: 1,
        }
    }

    #[tokio::test]
    async fn attachments_roundtrip_survive_restart_and_list() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = b"%PDF-1.4 not really";
        {
            let store = FsStore::new(dir.path()).unwrap();
            store.put_meta(&meta("s_1", "with files")).await.unwrap();
            store
                .put_attachment(&attachment("s_1", "a_1", "report.pdf", bytes), bytes)
                .await
                .unwrap();
            store
                .put_attachment(&attachment("s_1", "a_2", "notes.txt", b"hi"), b"hi")
                .await
                .unwrap();
        }

        // Worker restart: attachments are plain files, nothing to replay.
        let store = FsStore::new(dir.path()).unwrap();
        let (meta, data) = store.get_attachment("s_1", "a_1").await.unwrap().unwrap();
        assert_eq!(meta.name, "report.pdf");
        assert_eq!(meta.size, bytes.len() as u64);
        assert_eq!(data, bytes);

        let mut listed = store.list_attachments("s_1").await.unwrap();
        listed.sort_by(|a, b| a.attachment_id.cmp(&b.attachment_id));
        let ids: Vec<&str> = listed.iter().map(|m| m.attachment_id.as_str()).collect();
        assert_eq!(ids, vec!["a_1", "a_2"]);

        // The attachments folder must never be mistaken for a session file.
        let metas = store.list_metas().await.unwrap();
        assert_eq!(metas.len(), 1);
        assert_eq!(metas[0].session_id, "s_1");

        assert!(store.get_attachment("s_1", "a_9").await.unwrap().is_none());
        assert!(store.get_attachment("s_x", "a_1").await.unwrap().is_none());
        assert!(store.list_attachments("s_x").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn put_attachment_replaces_and_delete_removes_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store
            .put_attachment(&attachment("s_1", "a_1", "v1.txt", b"one"), b"one")
            .await
            .unwrap();
        store
            .put_attachment(&attachment("s_1", "a_1", "v2.txt", b"two!"), b"two!")
            .await
            .unwrap();
        let (meta, data) = store.get_attachment("s_1", "a_1").await.unwrap().unwrap();
        assert_eq!(meta.name, "v2.txt");
        assert_eq!(data, b"two!");

        // Single removal: gone from get/list, other attachments untouched,
        // a repeat reports `false`.
        store
            .put_attachment(&attachment("s_1", "a_2", "other.txt", b"o"), b"o")
            .await
            .unwrap();
        assert!(store.delete_attachment("s_1", "a_1").await.unwrap());
        assert!(!store.delete_attachment("s_1", "a_1").await.unwrap());
        assert!(store.get_attachment("s_1", "a_1").await.unwrap().is_none());
        assert_eq!(store.list_attachments("s_1").await.unwrap().len(), 1);
        assert!(!store.delete_attachment("s_x", "a_1").await.unwrap());

        let folder = store.attachments_dir("s_1");
        assert!(folder.is_dir());
        store.delete_attachments("s_1").await.unwrap();
        assert!(!folder.exists());
        assert!(store.list_attachments("s_1").await.unwrap().is_empty());
        // Deleting again is a no-op, not an error.
        store.delete_attachments("s_1").await.unwrap();
    }

    #[tokio::test]
    async fn hostile_attachment_ids_stay_inside_the_session_folder() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let id = "../../escape";
        store
            .put_attachment(&attachment("s_1", id, "x", b"x"), b"x")
            .await
            .unwrap();
        let folder = store.attachments_dir("s_1");
        let names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|d| d.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.contains('/')), "{names:?}");
        assert!(store.get_attachment("s_1", id).await.unwrap().is_some());
        assert_eq!(store.attachment_owners(id).await.unwrap(), vec!["s_1"]);
    }

    #[tokio::test]
    async fn attachment_owners_come_from_the_disk_and_follow_puts_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = FsStore::new(dir.path()).unwrap();
            // A fork copies an attachment under the same id.
            for session in ["s_b", "s_a"] {
                store
                    .put_attachment(&attachment(session, "a_1", "r.pdf", b"x"), b"x")
                    .await
                    .unwrap();
            }
            store
                .put_attachment(&attachment("s/odd", "a_2", "n.md", b"y"), b"y")
                .await
                .unwrap();
        }

        // A new process builds the index from the folders, sessions sorted.
        let store = FsStore::new(dir.path()).unwrap();
        assert_eq!(
            store.attachment_owners("a_1").await.unwrap(),
            vec!["s_a", "s_b"]
        );
        assert_eq!(store.attachment_owners("a_2").await.unwrap(), vec!["s/odd"]);
        assert!(store.attachment_owners("a_9").await.unwrap().is_empty());

        // Kept current without another walk.
        store
            .put_attachment(&attachment("s_c", "a_3", "z.zip", b"z"), b"z")
            .await
            .unwrap();
        assert_eq!(store.attachment_owners("a_3").await.unwrap(), vec!["s_c"]);
        assert!(store.delete_attachment("s_a", "a_1").await.unwrap());
        assert_eq!(store.attachment_owners("a_1").await.unwrap(), vec!["s_b"]);
        store.delete_attachments("s_b").await.unwrap();
        assert!(store.attachment_owners("a_1").await.unwrap().is_empty());
        assert_eq!(store.attachment_owners("a_3").await.unwrap(), vec!["s_c"]);
    }
}
