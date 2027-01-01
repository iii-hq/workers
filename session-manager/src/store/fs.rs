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
//! {"type":"leaf","entry_id":"e_..."}
//! {"type":"append","entry":{ ...SessionEntry },"meta":{ ...SessionMeta }}
//! ```
//!
//! Mutations append (meta rewrites, entry writes/updates, leaf moves);
//! replay is last-wins per key, so the newest meta / entry revision /
//! leaf pointer is authoritative. A file that is mostly superseded lines is
//! rewritten without them in the background ([`Trim`]). Deleting a session
//! removes its file.
//!
//! Attachments are not part of the log. Each one is a pair of files under
//! `<data_dir>/attachments/<encoded_session_id>/`:
//! `<attachment_id>.bin` (the bytes) and `<attachment_id>.json` (the
//! `AttachmentMeta`), both written atomically (tmp + rename), metadata
//! last so a listed attachment always has its bytes. A `.bin` is never
//! written in place, so a fork's copy is a hard link to it where the file
//! system has them. Uploads in parts are staged in the same folder (see
//! `uploads`). Deleting a session removes the folder. An index from attachment id to the sessions holding
//! it (`attachment_owners`, for lookup by id alone) is built by one walk of
//! `attachments/` on first use and kept by every put and delete.
//!
//! A lazy per-session cache makes reads cheap: the file is replayed on
//! first access and kept write-through afterwards. The cache holds an
//! index, not the entries: per entry, where its latest line sits in the
//! file and an [`EntrySummary`]. Entries are read back from the file
//! (`pread`) when asked for, so a transcript's bodies stay in the OS page
//! cache instead of this process's heap. Appends are serialized
//! here because several bridged services can share this worker as their
//! storage authority. A truncated trailing line (crash
//! mid-append) is tolerated with a warning; malformed lines are
//! warn-and-skipped.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::uploads::Uploads;
use super::{
    AppendedUpload, CommitAppendResult, EntrySummary, FinishedUpload, SessionStore, StagedUpload,
    StartedUpload, StoreError, StoredSize,
};
use crate::types::{AgentMessage, AttachmentMeta, JsonMap, SessionEntry, SessionMeta};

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
    },
    Append {
        entry: SessionEntry,
        meta: SessionMeta,
    },
    Commit {
        entry_id: String,
    },
}

/// Where an entry's latest record sits in its session file: the byte
/// offset of the line and its length without the newline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Loc {
    offset: u64,
    len: u64,
}

/// One entry of the index: where to read it, what it costs the cache, and
/// what readers need of it without reading it.
#[derive(Debug, Clone)]
struct IndexedEntry {
    loc: Loc,
    /// [`index_cost`] of the entry, kept so a replacement or removal can
    /// take it off the session's total.
    cost: u32,
    /// Shared, so listing summaries under the cache lock costs a refcount
    /// per entry; the strings are copied after the lock is released.
    summary: std::sync::Arc<EntrySummary>,
}

/// Materialized state of one session file: everything but the entry
/// bodies, which stay in the file (see [`IndexedEntry`]). Each entry id is
/// one shared string: the map key, its summary, its children's parent link
/// and the committed set all point at it.
#[derive(Debug, Default, Clone)]
struct LoadedSession {
    meta: Option<SessionMeta>,
    entries: BTreeMap<std::sync::Arc<str>, IndexedEntry>,
    leaf: Option<String>,
    committed: BTreeSet<std::sync::Arc<str>>,
    pending_legacy_append: bool,
    /// Sum of the entries' `cost`.
    entry_bytes: u64,
    /// JSONL size of the current meta (a large draft lives there).
    meta_bytes: u64,
    /// The `meta` or `append` line the current meta came from. Without it a
    /// rewrite writes the meta from memory.
    meta_at: Option<Loc>,
    /// Bytes of the entries' latest lines, newlines included.
    line_bytes: u64,
    /// The file holds a whole line that is not in here: one the replay could
    /// not read, maybe of another version, or one another process wrote. A
    /// trim would drop it, so there is none until a replay reads every line.
    unread_lines: bool,
    /// Where the line after the last known one starts.
    next_line: u64,
}

impl LoadedSession {
    fn is_empty(&self) -> bool {
        self.meta.is_none() && self.entries.is_empty() && self.leaf.is_none()
    }

    /// What the session costs the cache: its index and its meta.
    fn live_bytes(&self) -> u64 {
        self.entry_bytes + self.meta_bytes
    }

    /// Count `entry_bytes`, `line_bytes` and `meta_bytes` again from
    /// scratch, after a rewrite dropped entries or the meta, or moved lines.
    fn recount(&mut self) {
        self.entry_bytes = self.entries.values().map(|e| u64::from(e.cost)).sum();
        self.line_bytes = self.entries.values().map(|e| e.loc.len + 1).sum();
        if self.meta.is_none() {
            self.meta_bytes = 0;
        }
    }

    /// The shared id string for `id`: the index's own when it holds the
    /// entry, a new one otherwise.
    fn shared_id(&self, id: &str) -> std::sync::Arc<str> {
        match self.entries.get_key_value(id) {
            Some((key, _)) => key.clone(),
            None => std::sync::Arc::from(id),
        }
    }

    /// Index `entry`, whose latest line sits at `loc`; returns its id.
    fn index(&mut self, entry: &SessionEntry, loc: Loc) -> std::sync::Arc<str> {
        let id = self.shared_id(entry.id());
        let parent_id = entry.parent_id().map(|parent| self.shared_id(parent));
        let cost = index_cost(entry);
        let summary = std::sync::Arc::new(EntrySummary {
            id: id.clone(),
            parent_id,
            size: loc.len,
            ..EntrySummary::of(entry)
        });
        let replaced = self.entries.insert(
            id.clone(),
            IndexedEntry {
                loc,
                cost: u32::try_from(cost).unwrap_or(u32::MAX),
                summary,
            },
        );
        if let Some(old) = replaced {
            self.entry_bytes -= u64::from(old.cost);
            self.line_bytes -= old.loc.len + 1;
        }
        self.entry_bytes += cost;
        self.line_bytes += loc.len + 1;
        id
    }

    /// Apply one record. `loc` is where its line sits in the file; entry
    /// records are indexed by it, and a `meta` record's size is its length.
    fn apply(&mut self, record: Record, loc: Loc) {
        self.next_line = loc.offset + loc.len + 1;
        match record {
            Record::Meta { meta } => {
                self.meta = Some(meta);
                self.meta_bytes = loc.len;
                self.meta_at = Some(loc);
                if self.pending_legacy_append {
                    self.mark_active_path_committed();
                    self.pending_legacy_append = false;
                }
            }
            Record::Entry { entry } => {
                self.index(&entry, loc);
            }
            Record::Leaf { entry_id } => {
                self.leaf = entry_id;
                self.pending_legacy_append = true;
            }
            Record::Append { entry, meta } => {
                let id = self.index(&entry, loc);
                self.leaf = Some(id.to_string());
                self.meta_bytes = json_len(&meta);
                self.meta = Some(meta);
                self.meta_at = Some(loc);
                self.committed.insert(id);
                self.pending_legacy_append = false;
            }
            Record::Commit { entry_id } => {
                let id = self.shared_id(&entry_id);
                self.committed.insert(id);
            }
        }
    }

    fn mark_active_path_committed(&mut self) {
        let mut cursor = self.leaf.as_deref().map(|leaf| self.shared_id(leaf));
        while let Some(id) = cursor {
            if !self.committed.insert(id.clone()) {
                break;
            }
            cursor = self
                .entries
                .get(&*id)
                .and_then(|entry| entry.summary.parent_id.clone());
        }
    }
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

/// The name of a folder of a session's own: [`encode_session_id`], but `.`
/// and `..`, which as a folder are another one, are encoded whole. Deleting
/// the session removes the folder.
pub(super) fn session_folder(id: &str) -> String {
    match id {
        "." | ".." => id.replace('.', "%2E"),
        _ => encode_session_id(id),
    }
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

/// The entries at `wanted` (id and offset) in the file at `path`, in that
/// order. The file is read in offset order (one forward pass, whatever order
/// `wanted` asks in). Each line must hold an entry record for the expected id.
fn read_entries_at(path: &Path, wanted: &[(String, Loc)]) -> std::io::Result<Vec<SessionEntry>> {
    read_entries_from(&open_for_read(path)?, wanted)
}

/// [`read_entries_at`] of an open file.
fn read_entries_from(
    file: &std::fs::File,
    wanted: &[(String, Loc)],
) -> std::io::Result<Vec<SessionEntry>> {
    let mut order: Vec<usize> = (0..wanted.len()).collect();
    order.sort_by_key(|&i| wanted[i].1.offset);
    let mut read: Vec<Option<SessionEntry>> = (0..wanted.len()).map(|_| None).collect();
    for i in order {
        let (id, loc) = &wanted[i];
        let entry = read_entry_at(file, *loc)?;
        if entry.id() != id {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "expected entry {id} at offset {}, found {}",
                    loc.offset,
                    entry.id()
                ),
            ));
        }
        read[i] = Some(entry);
    }
    Ok(read
        .into_iter()
        .map(|entry| entry.expect("every index is read"))
        .collect())
}

/// Open a session file for reading. On Windows the handle allows the file
/// to be deleted or replaced while it is open, so a snapshot rewrite (tmp +
/// rename) never fails because a read is in flight.
fn open_for_read(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
        options.share_mode(0x1 | 0x2 | 0x4);
    }
    options.open(path)
}

/// The line at `loc`, as an `entry` record for `id`, for a snapshot
/// rewrite. An `entry` line is copied as it is, its id checked without
/// building the entry; an `append` line is written again without its meta,
/// as plain JSON, so a field this version does not know stays. A line that
/// holds another entry fails the rewrite rather than store one entry's body
/// under another's id.
fn entry_line_at(file: &std::fs::File, loc: Loc, id: &str) -> std::io::Result<Vec<u8>> {
    #[derive(Deserialize)]
    struct Head {
        #[serde(rename = "type")]
        kind: String,
        entry: Option<IdOnly>,
    }
    #[derive(Deserialize)]
    struct IdOnly {
        id: String,
    }
    let invalid = |message: String| std::io::Error::new(std::io::ErrorKind::InvalidData, message);
    let len = usize::try_from(loc.len).map_err(|e| invalid(e.to_string()))?;
    let mut line = vec![0; len];
    read_exact_at(file, &mut line, loc.offset)?;
    let head: Head = serde_json::from_slice(&line)
        .map_err(|e| invalid(format!("offset {}: {e}", loc.offset)))?;
    let found = head.entry.map(|e| e.id);
    if found.as_deref() != Some(id) {
        return Err(invalid(format!(
            "expected entry {id} at offset {}, found {found:?}",
            loc.offset
        )));
    }
    match head.kind.as_str() {
        "entry" => Ok(line),
        "append" => {
            let mut record: JsonMap = serde_json::from_slice(&line)
                .map_err(|e| invalid(format!("offset {}: {e}", loc.offset)))?;
            record.remove("meta");
            record.insert("type".into(), "entry".into());
            serde_json::to_vec(&record)
                .map_err(|e| invalid(format!("serialize session record: {e}")))
        }
        _ => Err(invalid(format!(
            "offset {} holds no entry record",
            loc.offset
        ))),
    }
}

/// The line at `loc`, which holds `meta`, as a `meta` record for a snapshot
/// rewrite. Like [`entry_line_at`], it keeps the fields this version does not
/// know, and a line that holds another meta fails the rewrite.
fn meta_line_at(file: &std::fs::File, loc: Loc, meta: &SessionMeta) -> std::io::Result<Vec<u8>> {
    let invalid = |message: String| std::io::Error::new(std::io::ErrorKind::InvalidData, message);
    let len = usize::try_from(loc.len).map_err(|e| invalid(e.to_string()))?;
    let mut line = vec![0; len];
    read_exact_at(file, &mut line, loc.offset)?;
    let mut record: JsonMap = serde_json::from_slice(&line)
        .map_err(|e| invalid(format!("offset {}: {e}", loc.offset)))?;
    let stored = record.remove("meta").unwrap_or_default();
    if SessionMeta::deserialize(&stored).ok().as_ref() != Some(meta) {
        return Err(invalid(format!(
            "offset {} does not hold the current meta",
            loc.offset
        )));
    }
    if record.get("type").and_then(serde_json::Value::as_str) == Some("meta") {
        return Ok(line);
    }
    serde_json::to_vec(&serde_json::json!({ "type": "meta", "meta": stored }))
        .map_err(|e| invalid(format!("serialize session record: {e}")))
}

/// The entry of the `entry` or `append` record whose line sits at `loc`.
fn read_entry_at(file: &std::fs::File, loc: Loc) -> std::io::Result<SessionEntry> {
    let invalid = |message: String| std::io::Error::new(std::io::ErrorKind::InvalidData, message);
    let len = usize::try_from(loc.len).map_err(|e| invalid(e.to_string()))?;
    let mut line = vec![0; len];
    read_exact_at(file, &mut line, loc.offset)?;
    match serde_json::from_slice::<Record>(&line) {
        Ok(Record::Entry { entry } | Record::Append { entry, .. }) => Ok(entry),
        Ok(_) => Err(invalid(format!(
            "offset {} holds no entry record",
            loc.offset
        ))),
        Err(e) => Err(invalid(format!("offset {}: {e}", loc.offset))),
    }
}

#[cfg(unix)]
fn read_exact_at(file: &std::fs::File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

#[cfg(windows)]
fn read_exact_at(file: &std::fs::File, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// How many reads overlapping a snapshot rewrite [`FsStore::read_entries`]
/// retries before it reads under the cache lock.
const READ_ATTEMPTS: usize = 3;

/// Test seam: runs on the blocking thread after a replay has read its file
/// and before the result reaches the cache, so a test can park one replay
/// while another caller gets there first.
#[cfg(test)]
type ReplayHook = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

/// Whether the worker has a connection to its engine. Without one another
/// worker may have taken over the folder, and nothing is trimmed.
pub type Connected = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

/// How much session state the cache keeps loaded by default, in bytes of
/// heap: each entry's [`index_cost`] plus the JSONL size of each meta (a
/// large draft lives there). Past it, the least recently used sessions are
/// dropped and replayed again when next touched. The session in use always
/// stays. The `fs` adapter's `index_cache_mb` setting replaces it (see
/// [`FsStore::with_index_cache_bytes`]).
pub const DEFAULT_INDEX_CACHE_BYTES: u64 = 64 * 1024 * 1024;

/// Superseded bytes a session file must hold, and more of them than live
/// ones, before it is rewritten without them.
const TRIM_MIN_DEAD: u64 = 16 * 1024 * 1024;

/// How often a trim copies the lines appended meanwhile without the cache
/// lock, before it copies the rest under it.
const TRIM_ROUNDS: usize = 3;

/// Heap one indexed entry holds, as an allocator counts it: its share of a
/// B-tree node (nodes run about two thirds full), its place in the
/// committed set, the shared summary, and its id string (shared by all of
/// them, and by its children's parent links), each allocation rounded up to
/// a 16-byte size class.
fn index_cost(entry: &SessionEntry) -> u64 {
    use std::mem::size_of;
    let alloc = |bytes: usize| bytes.div_ceil(16) * 16;
    // An `Arc<str>` allocation holds the two reference counts and the text.
    let id = alloc(2 * size_of::<usize>() + entry.id().len());
    let custom_type = match entry {
        SessionEntry::Custom { custom_type, .. } => alloc(custom_type.len()),
        SessionEntry::Message { .. } => 0,
    };
    let shared = size_of::<std::sync::Arc<str>>();
    let node_share = (shared + size_of::<IndexedEntry>()) * 3 / 2;
    let committed = shared * 3 / 2;
    let summary = alloc(2 * size_of::<usize>() + size_of::<EntrySummary>());
    // Growth slack of the nodes the shares above do not model, measured: the
    // sum came 68 bytes per entry short of the real heap of 925 indexed
    // sessions (80k entries).
    let slack = 100;
    (node_share + committed + summary + id + custom_type + slack) as u64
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

/// One cached session, with what the eviction needs.
struct Slot {
    session: LoadedSession,
    /// `session.live_bytes()` when last counted into `Cache::bytes`.
    bytes: u64,
    /// `Cache::clock` at the last touch; the smallest is evicted first.
    used: u64,
}

/// The session cache: write-through, bounded by `budget` (see
/// [`DEFAULT_INDEX_CACHE_BYTES`]).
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
    /// How many times each session's file was replaced or removed (a
    /// snapshot rewrite or a trim). An entry read takes its offsets under
    /// the lock and reads the file after releasing it; it trusts what it
    /// read only if this did not change meanwhile (see
    /// [`FsStore::read_entries`]).
    rewrites: HashMap<String, u64>,
    /// Sessions eviction leaves alone, with how many pins each holds (see
    /// `SessionStore::pin_session`).
    pinned: HashMap<String, usize>,
    /// [`TRIM_MIN_DEAD`], lower in tests.
    trim_min_dead: u64,
    /// A trim is running; there is one at a time.
    trimming: bool,
    /// The file length to try a session's trim again at, after one failed.
    trim_after: HashMap<String, u64>,
    /// The folder is left, or the process stops: no trim starts or swaps
    /// until a store opens the folder again. Set under the cache lock (see
    /// [`FsStore::retire`]); shared, so a running copy sees it without.
    retired: std::sync::Arc<AtomicBool>,
}

impl Cache {
    fn new(budget: u64) -> Self {
        Self {
            slots: HashMap::new(),
            bytes: 0,
            budget,
            clock: 0,
            evictions: HashMap::new(),
            rewrites: HashMap::new(),
            pinned: HashMap::new(),
            trim_min_dead: TRIM_MIN_DEAD,
            trimming: false,
            trim_after: HashMap::new(),
            retired: Default::default(),
        }
    }

    fn rewrites(&self, session_id: &str) -> u64 {
        self.rewrites.get(session_id).copied().unwrap_or(0)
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

    fn insert(&mut self, session_id: &str, session: LoadedSession) {
        self.clock += 1;
        let bytes = session.live_bytes();
        self.bytes += bytes;
        self.slots.insert(
            session_id.to_string(),
            Slot {
                session,
                bytes,
                used: self.clock,
            },
        );
        self.evict_over_budget(session_id);
    }

    /// Count a cached session again after a record was applied to it (a
    /// revision or a draft can grow it), and evict past the budget.
    fn wrote(&mut self, session_id: &str) {
        if let Some(slot) = self.slots.get_mut(session_id) {
            let bytes = slot.session.live_bytes();
            self.bytes = self.bytes - slot.bytes + bytes;
            slot.bytes = bytes;
        }
        self.evict_over_budget(session_id);
    }

    /// Whether a trim of a session's file, `len` bytes long, may start.
    fn may_trim(&self, session_id: &str, len: u64) -> bool {
        !self.trimming
            && !self.retired.load(Ordering::SeqCst)
            && self.trim_after.get(session_id).is_none_or(|at| len >= *at)
    }

    /// Account for a rewrite: entries (and a meta) no longer held stop
    /// counting.
    fn rewrote(&mut self, session_id: &str) {
        *self.rewrites.entry(session_id.to_string()).or_default() += 1;
        self.trim_after.remove(session_id);
        if let Some(slot) = self.slots.get_mut(session_id) {
            slot.session.recount();
            let bytes = slot.session.live_bytes();
            self.bytes = self.bytes - slot.bytes + bytes;
            slot.bytes = bytes;
        }
    }

    /// Drop least recently used sessions until the budget holds, never
    /// `keep` (the session its caller is about to use) nor a pinned one.
    // ponytail: linear scan per eviction; fine for thousands of sessions,
    // an ordered index if it ever shows in profiles.
    fn evict_over_budget(&mut self, keep: &str) {
        while self.bytes > self.budget {
            let Some(victim) = self
                .slots
                .iter()
                .filter(|(id, _)| id.as_str() != keep && !self.pinned.contains_key(id.as_str()))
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

/// The one cache of the stores [`FsStore::open`] opened on `dir`, which exists,
/// whatever spelling of its path each was given (two mounts of one folder
/// count as two folders). It lives as long as a store or a trim uses it. When
/// none does, no trim of this process can reach the folder any more, and what a
/// crash left of one is cleared.
fn folder_cache(dir: &Path) -> std::sync::Arc<Mutex<Cache>> {
    static OPEN: Mutex<BTreeMap<PathBuf, std::sync::Weak<Mutex<Cache>>>> =
        Mutex::new(BTreeMap::new());
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut open = OPEN.lock().unwrap_or_else(|poison| poison.into_inner());
    open.retain(|_, cache| cache.strong_count() > 0);
    if let Some(cache) = open.get(&dir).and_then(std::sync::Weak::upgrade) {
        drop(open);
        lock_cache(&cache).retired.store(false, Ordering::SeqCst);
        return cache;
    }
    remove_leftovers(&dir);
    let cache = std::sync::Arc::new(Mutex::new(Cache::new(DEFAULT_INDEX_CACHE_BYTES)));
    open.insert(dir, std::sync::Arc::downgrade(&cache));
    cache
}

/// Remove the copies that trims and rewrites cut short by a crash left in
/// `dir`. None of this process may run there; one of another process gives up
/// when its copy is gone.
fn remove_leftovers(dir: &Path) {
    let files = match std::fs::read_dir(dir) {
        Ok(files) => files,
        Err(e) => {
            tracing::warn!(dir = %dir.display(), error = %e, "could not look for leftover copies");
            return;
        }
    };
    for file in files.flatten() {
        let name = file.file_name();
        let is_copy = |n: &str| n.ends_with(".jsonl.trim") || n.ends_with(".jsonl.cut");
        if name.to_str().is_some_and(is_copy) {
            remove_leftover(&file.path());
        }
    }
}

/// Remove what a trim or a rewrite cut short by a crash left of the session file
/// at `path`.
fn remove_copies(path: &Path) {
    for left in ["jsonl.trim", "jsonl.cut"] {
        remove_leftover(&path.with_extension(left));
    }
}

/// Remove the unfinished copy at `tmp`, if there is one. It can hold the text
/// of a chat, so a failure is logged; it stops nothing.
fn remove_leftover(tmp: &Path) {
    if let Err(e) = std::fs::remove_file(tmp)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(file = %tmp.display(), error = %e, "could not remove a leftover copy");
    }
}

/// Give `copy` the owner, group and mode of `source`. Fails where the worker
/// may not: a copy that others could read must not take the file's place.
/// Access lists beyond the mode are not copied.
fn copy_access(source: &std::fs::File, copy: &std::fs::File) -> std::io::Result<()> {
    let wanted = source.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let made = copy.metadata()?;
        if (made.uid(), made.gid()) != (wanted.uid(), wanted.gid()) {
            std::os::unix::fs::fchown(copy, Some(wanted.uid()), Some(wanted.gid()))?;
        }
    }
    copy.set_permissions(wanted.permissions())
}

fn lock_cache(cache: &Mutex<Cache>) -> std::sync::MutexGuard<'_, Cache> {
    cache.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// A session file being rewritten without its superseded lines, by the timer
/// (see [`FsStore::trim_files`]). `session` is the index of the file up to
/// `end`; what is appended after that is copied as it is.
///
/// Whenever the process stops, the session's name leads to a complete file:
/// before the rename the old one, which a trim only reads, and after it the
/// new one. A `.trim` file left behind is never listed; the next start, trim or
/// delete removes it.
///
/// The same holds when the machine stops, except for the newest lines. All
/// but the last few lines are synced before the rename. Those, and any
/// appended before the folder is synced, can be missing: no append is ever
/// synced, so the old file did not promise them either.
struct Trim {
    session_id: String,
    path: PathBuf,
    tmp: PathBuf,
    end: u64,
    /// `Cache::rewrites` at `end`: a change means the file was replaced or
    /// deleted meanwhile, and the copy is dropped.
    rewrites: u64,
    session: LoadedSession,
    /// `Cache::retired`.
    retired: std::sync::Arc<AtomicBool>,
    connected: Connected,
    /// The file created at `tmp`, to tell it from another process's.
    own: Option<std::fs::File>,
    #[cfg(test)]
    before_swap: Option<ReplayHook>,
}

/// The new file of a [`Trim`], and the old one it is made from.
struct TrimCopy {
    source: std::fs::File,
    out: std::fs::File,
    /// Where the lines after `Trim::end` start in the new file.
    base: u64,
    /// How much of the old file the new one accounts for.
    copied: u64,
}

impl TrimCopy {
    /// Copy what the old file holds from `copied` up to `to`.
    fn catch_up(&mut self, to: u64) -> std::io::Result<()> {
        let Some(wanted) = to.checked_sub(self.copied) else {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        };
        if wanted == 0 {
            return Ok(());
        }
        self.source.seek(SeekFrom::Start(self.copied))?;
        let copied = std::io::copy(&mut (&self.source).take(wanted), &mut self.out)?;
        if copied != wanted {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.copied = to;
        Ok(())
    }

    /// Whether the old file, `len` bytes long, ends in a whole line. An
    /// append cuts a torn one, so only whole lines are safe to copy without
    /// the cache lock.
    fn ends_whole(&self, len: u64) -> std::io::Result<bool> {
        let mut last = [0u8];
        read_exact_at(&self.source, &mut last, len.saturating_sub(1))?;
        Ok(last == *b"\n")
    }

    /// Whether the old file, `len` bytes long, holds no whole line from
    /// `next_line` on. A torn one may be there.
    fn known_up_to(&self, next_line: u64, len: u64) -> std::io::Result<bool> {
        let Some(rest) = len.checked_sub(next_line) else {
            return Ok(false);
        };
        let mut tail = vec![0; rest as usize];
        read_exact_at(&self.source, &mut tail, next_line)?;
        Ok(!tail.contains(&b'\n'))
    }
}

impl Trim {
    /// `true` when the new file is in place.
    fn run(mut self, cache: &std::sync::Weak<Mutex<Cache>>) -> bool {
        let result = self
            .write(cache, &HashMap::new())
            .and_then(|copy| self.swap(cache, copy));
        let trimmed = matches!(result, Ok(true));
        // First of all: the copy may be what filled the disk.
        if !trimmed {
            self.discard();
        }
        let Some(cache) = cache.upgrade() else {
            return trimmed;
        };
        let mut cache = lock_cache(&cache);
        cache.trimming = false;
        // A retired store stopped the copy; a file replaced or deleted
        // meanwhile explains the failure.
        if let Err(e) = result
            && !self.retired.load(Ordering::SeqCst)
            && cache.rewrites(&self.session_id) == self.rewrites
        {
            let retry = self.end + cache.trim_min_dead;
            cache.trim_after.insert(self.session_id.clone(), retry);
            drop(cache);
            tracing::warn!(
                session_id = %self.session_id,
                error = %e,
                "could not trim the session file; it stays as it is"
            );
        }
        trimmed
    }

    /// Remove the copy, unless the file under its name is another store's.
    fn discard(&mut self) {
        if let Some(own) = self.own.take()
            && names_file(&self.tmp, &own).unwrap_or(false)
        {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }

    /// Write the copy, with the messages in `cut` in the place of those of
    /// the entries they name.
    fn write(
        &mut self,
        cache: &std::sync::Weak<Mutex<Cache>>,
        cut: &HashMap<String, AgentMessage>,
    ) -> Result<TrimCopy, StoreError> {
        let path = &self.path;
        let err = |e: std::io::Error| StoreError(format!("trim {}: {e}", path.display()));
        let source = open_for_read(path).map_err(err)?;
        // A new file, never one somebody still writes to, and only while the
        // cache lives: without it the path may be another cache's. Nobody else
        // can read it until it has the access of the old one.
        let out = {
            let stopped = || StoreError(format!("trim {}: stopped", path.display()));
            let cache = cache.upgrade().ok_or_else(stopped)?;
            let _cache = lock_cache(&cache);
            if self.retired.load(Ordering::SeqCst) {
                return Err(stopped());
            }
            let _ = std::fs::remove_file(&self.tmp);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&self.tmp).map_err(err)?
        };
        self.own = Some(out.try_clone().map_err(err)?);
        copy_access(&source, &out).map_err(err)?;
        let (out, base) =
            write_snapshot(path, &self.tmp, out, &mut self.session, cut, &self.retired)?;
        out.sync_all().map_err(err)?;
        Ok(TrimCopy {
            source,
            out,
            base,
            copied: self.end,
        })
    }

    /// Put the copy in the file's place once it holds every line; `false`
    /// when the file was replaced, deleted or written by another process
    /// meanwhile, the store is retired or gone, or the engine is.
    fn swap(
        &self,
        cache: &std::sync::Weak<Mutex<Cache>>,
        mut copy: TrimCopy,
    ) -> Result<bool, StoreError> {
        let err = |e: std::io::Error| StoreError(format!("trim {}: {e}", self.path.display()));
        #[cfg(test)]
        if let Some(hook) = &self.before_swap {
            hook(&self.session_id);
        }
        let mut rounds = 0;
        loop {
            let Some(cache) = cache.upgrade() else {
                return Ok(false);
            };
            let mut cache = lock_cache(&cache);
            if self.retired.load(Ordering::SeqCst)
                || cache.rewrites(&self.session_id) != self.rewrites
            {
                return Ok(false);
            }
            if !names_file(&self.path, &copy.source).map_err(err)? {
                return Err(StoreError(format!(
                    "trim {}: the file was replaced outside the store",
                    self.path.display()
                )));
            }
            let len = copy.source.metadata().map_err(err)?.len();
            // Another process wrote a line the cached index lacks.
            if let Some(slot) = cache.slots.get(&self.session_id)
                && (slot.session.unread_lines
                    || !copy.known_up_to(slot.session.next_line, len).map_err(err)?)
            {
                return Ok(false);
            }
            if rounds < TRIM_ROUNDS && len > copy.copied && copy.ends_whole(len).map_err(err)? {
                drop(cache);
                copy.catch_up(len).map_err(err)?;
                copy.out.sync_all().map_err(err)?;
                rounds += 1;
                continue;
            }
            // Not synced here, where every session would wait for it.
            copy.catch_up(len).map_err(err)?;
            if !names_file(&self.tmp, &copy.out).map_err(err)? {
                return Err(StoreError(format!(
                    "trim {}: another process took {}",
                    self.path.display(),
                    self.tmp.display()
                )));
            }
            if !(self.connected)() {
                return Ok(false);
            }
            std::fs::rename(&self.tmp, &self.path).map_err(err)?;
            self.reindex(&mut cache, copy.base);
            drop(cache);
            // Closing the old file frees its space, which can take a while.
            let TrimCopy { source, out, .. } = copy;
            drop(source);
            if let Err(e) = out.sync_all().and_then(|()| sync_folder(&self.path)) {
                tracing::warn!(
                    session_id = %self.session_id,
                    error = %e,
                    "could not sync a trimmed session file"
                );
            }
            return Ok(true);
        }
    }

    /// Move the cached index to the new file's offsets.
    fn reindex(&self, cache: &mut Cache, base: u64) {
        match cache.slots.get_mut(&self.session_id) {
            Some(slot) => {
                slot.session.next_line = slot.session.next_line - self.end + base;
                if let Some(at) = slot.session.meta_at
                    && at.offset >= self.end
                {
                    let offset = at.offset - self.end + base;
                    slot.session.meta_at = Some(Loc { offset, ..at });
                } else {
                    slot.session.meta_at = self.session.meta_at;
                    slot.session.meta_bytes = self.session.meta_bytes;
                }
                for (id, indexed) in slot.session.entries.iter_mut() {
                    if indexed.loc.offset >= self.end {
                        indexed.loc.offset = indexed.loc.offset - self.end + base;
                    } else if let Some(copied) = self.session.entries.get(id) {
                        *indexed = copied.clone();
                    }
                }
            }
            // Evicted meanwhile: a replay of the old file must not publish.
            None => {
                *cache.evictions.entry(self.session_id.clone()).or_default() += 1;
            }
        }
        cache.rewrote(&self.session_id);
    }
}

/// A session's file written anew beside it, with some messages cut (see
/// `SessionStore::rewrite`). Dropped without [`Self::put_in_place`], it leaves
/// nothing.
///
/// A crash leaves the old file or the new one under the session's name, each
/// complete: the new one is synced before the rename. A `.cut` file left behind
/// is never listed; the next start, rewrite or delete of the session removes it.
pub struct Rewrite {
    trim: Trim,
    cut: HashMap<String, AgentMessage>,
    copy: Option<TrimCopy>,
    /// The file the messages to cut were chosen from.
    judged: std::sync::Arc<std::fs::File>,
    cache: std::sync::Arc<Mutex<Cache>>,
}

impl Rewrite {
    pub(crate) fn meta(&self) -> Option<&SessionMeta> {
        self.trim.session.meta.as_ref()
    }

    /// Take the replacements with the revisions written into the copy.
    /// Publish them only if the copy is put in place.
    pub(crate) fn take_updates(&mut self) -> Vec<(String, u64, AgentMessage)> {
        let entries = &self.trim.session.entries;
        self.cut
            .drain()
            .filter_map(|(id, message)| {
                let revision = entries.get(id.as_str())?.summary.revision;
                Some((id, revision, message))
            })
            .collect()
    }

    /// Put the new file in the old one's place; `false`, with nothing
    /// changed, when the store is retired, the engine is gone, or the old one
    /// is not to the byte the file the messages were chosen from. Every change of a session, by
    /// a bridged instance too, adds a line or replaces the file, so nothing
    /// written since is lost, and no entry is another one than was judged.
    ///
    /// It waits for the disk: not for an async thread.
    pub fn put_in_place(mut self, connected: &Connected) -> Result<bool, StoreError> {
        let Some(copy) = self.copy.take() else {
            return Ok(false);
        };
        let session_id = self.trim.session_id.clone();
        let path = self.trim.path.clone();
        let err = |e: std::io::Error| StoreError(format!("rewrite {}: {e}", path.display()));
        let shared = self.cache.clone();
        let mut guard = lock_cache(&shared);
        let cache = &mut *guard;
        let end = self.trim.end;
        let index_fits = cache
            .slots
            .get(&session_id)
            .is_none_or(|slot| !slot.session.unread_lines && slot.session.next_line == end);
        if cache.retired.load(Ordering::SeqCst)
            || cache.rewrites(&session_id) != self.trim.rewrites
            || !index_fits
            || !names_file(&path, &self.judged).map_err(err)?
            || self.judged.metadata().map_err(err)?.len() != end
            || !names_file(&self.trim.tmp, &copy.out).map_err(err)?
            || !connected()
        {
            return Ok(false);
        }
        std::fs::rename(&self.trim.tmp, &path).map_err(err)?;
        self.trim.own = None;
        match cache.slots.get_mut(&session_id) {
            Some(slot) => slot.session = std::mem::take(&mut self.trim.session),
            // A replay of the old file must not publish.
            None => *cache.evictions.entry(session_id.clone()).or_default() += 1,
        }
        cache.rewrote(&session_id);
        drop(guard);
        if let Err(e) = sync_folder(&path) {
            tracing::warn!(
                session_id = %session_id,
                error = %e,
                "could not sync the folder of a rewritten session file"
            );
        }
        Ok(true)
    }
}

impl Drop for Rewrite {
    fn drop(&mut self) {
        self.trim.discard();
    }
}

/// Replace the message and its revision, keeping unknown fields.
fn with_message(line: &[u8], message: &AgentMessage, revision: u64) -> Result<Vec<u8>, StoreError> {
    let failed = |e: serde_json::Error| StoreError(format!("cut a stored message: {e}"));
    let mut record: JsonMap = serde_json::from_slice(line).map_err(failed)?;
    let entry = record
        .get_mut("entry")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| StoreError("cut a stored message: missing entry".into()))?;
    let stored = entry
        .get_mut("message")
        .and_then(serde_json::Value::as_object_mut);
    let message = serde_json::to_value(message).map_err(failed)?;
    let (Some(stored), serde_json::Value::Object(fields)) = (stored, message) else {
        return Err(StoreError("cut a stored message: it is none".into()));
    };
    stored.extend(fields);
    entry.insert("revision".into(), revision.into());
    serde_json::to_vec(&record).map_err(failed)
}

/// Write `loaded` as a session file into `out` (the file at `tmp`) and move
/// its index there; returns `out` and its length. Each live entry is copied
/// from its line in the file at `path`, one at a time, in file order, those
/// `cut` names with that message. Fails once `stop` is set.
fn write_snapshot(
    path: &Path,
    tmp: &Path,
    out: std::fs::File,
    loaded: &mut LoadedSession,
    cut: &HashMap<String, AgentMessage>,
    stop: &AtomicBool,
) -> Result<(std::fs::File, u64), StoreError> {
    let write_err = |e: std::io::Error| StoreError(format!("write {}: {e}", tmp.display()));
    let mut out = std::io::BufWriter::new(out);
    let mut offset = 0u64;
    let to_line = |record: &Record| {
        serde_json::to_vec(record).map_err(|e| StoreError(format!("serialize session record: {e}")))
    };
    let mut put = |line: &[u8], out: &mut std::io::BufWriter<std::fs::File>| {
        out.write_all(line).map_err(write_err)?;
        out.write_all(b"\n").map_err(write_err)?;
        let loc = Loc {
            offset,
            len: line.len() as u64,
        };
        offset += line.len() as u64 + 1;
        Ok::<Loc, StoreError>(loc)
    };
    let read_err = |e: std::io::Error| StoreError(format!("read {}: {e}", path.display()));
    let meta = match (&loaded.meta, loaded.meta_at) {
        (Some(meta), Some(loc)) => {
            let source = open_for_read(path).map_err(read_err)?;
            Some(meta_line_at(&source, loc, meta).map_err(read_err)?)
        }
        (Some(meta), None) => Some(to_line(&Record::Meta { meta: meta.clone() })?),
        (None, _) => None,
    };
    if !loaded.entries.is_empty() {
        let source = open_for_read(path).map_err(read_err)?;
        let mut entries: Vec<_> = loaded.entries.iter_mut().collect();
        entries.sort_by_key(|(_, indexed)| indexed.loc.offset);
        for (id, indexed) in entries {
            if stop.load(Ordering::SeqCst) {
                return Err(StoreError(format!("write {}: stopped", tmp.display())));
            }
            let mut line = entry_line_at(&source, indexed.loc, id).map_err(read_err)?;
            // The old summary can still be in the live cache.
            if let Some(message) = cut.get(&**id) {
                let revision = indexed
                    .summary
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| StoreError(format!("revision overflow for {id}")))?;
                line = with_message(&line, message, revision)?;
                std::sync::Arc::make_mut(&mut indexed.summary).revision = revision;
            }
            indexed.loc = put(&line, &mut out)?;
            if indexed.summary.size != indexed.loc.len {
                std::sync::Arc::make_mut(&mut indexed.summary).size = indexed.loc.len;
            }
        }
    }
    for entry_id in &loaded.committed {
        put(
            &to_line(&Record::Commit {
                entry_id: entry_id.to_string(),
            })?,
            &mut out,
        )?;
    }
    // The meta goes last, where a listing finds it at once, unless the leaf
    // is not committed yet: a replay takes a meta after it for its commit.
    let committed = loaded
        .leaf
        .as_deref()
        .is_some_and(|leaf| loaded.committed.contains(leaf));
    let leaf = loaded
        .leaf
        .clone()
        .map(|id| to_line(&Record::Leaf { entry_id: Some(id) }))
        .transpose()?;
    let mut last = [(false, leaf), (true, meta)];
    if !committed {
        last.reverse();
    }
    for (is_meta, line) in last {
        let Some(line) = line else { continue };
        let loc = put(&line, &mut out)?;
        if is_meta {
            loaded.meta_at = Some(loc);
            loaded.meta_bytes = loc.len;
        }
    }
    let out = out.into_inner().map_err(|e| write_err(e.into_error()))?;
    loaded.next_line = offset;
    Ok((out, offset))
}

/// Whether `path` names the open `file`, and not another one put there.
#[cfg(unix)]
fn names_file(path: &Path, file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let (named, open) = (std::fs::metadata(path)?, file.metadata()?);
    Ok((named.dev(), named.ino()) == (open.dev(), open.ino()))
}

/// Without a file identity in std, the lengths have to do.
#[cfg(not(unix))]
fn names_file(path: &Path, file: &std::fs::File) -> std::io::Result<bool> {
    Ok(std::fs::metadata(path)?.len() == file.metadata()?.len())
}

/// Sync the folder of the file at `path`, so a rename in it lasts.
#[cfg(unix)]
fn sync_folder(path: &Path) -> std::io::Result<()> {
    match path.parent() {
        Some(folder) => std::fs::File::open(folder)?.sync_all(),
        None => Ok(()),
    }
}

#[cfg(not(unix))]
fn sync_folder(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

// Individual lookups and listings need only metadata. Keep it independently of transcript eviction,
// with a separate budget so large drafts cannot pin unlimited session data.
const META_INDEX_BUDGET: u64 = 16 * 1024 * 1024;

#[derive(PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl FileStamp {
    fn read(path: &Path) -> Option<Self> {
        let stat = std::fs::metadata(path).ok()?;
        Some(Self {
            len: stat.len(),
            modified: stat.modified().ok()?,
            #[cfg(unix)]
            identity: {
                use std::os::unix::fs::MetadataExt;
                (stat.dev(), stat.ino(), stat.ctime(), stat.ctime_nsec())
            },
        })
    }
}

struct ListedMeta {
    stamp: FileStamp,
    meta: Option<SessionMeta>,
    bytes: u64,
}

#[derive(Default)]
struct IndexedFiles {
    bytes: u64,
    files: HashMap<PathBuf, ListedMeta>,
}

#[derive(Default)]
struct MetaIndex(Mutex<IndexedFiles>);

impl MetaIndex {
    fn lock(&self) -> std::sync::MutexGuard<'_, IndexedFiles> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn cached(&self, path: &Path, stamp: Option<&FileStamp>) -> Option<Option<SessionMeta>> {
        let index = self.lock();
        let item = index.files.get(path)?;
        (Some(&item.stamp) == stamp).then(|| item.meta.clone())
    }

    fn get(
        &self,
        path: &Path,
        read: impl FnOnce(&Path) -> Result<Option<SessionMeta>, StoreError>,
    ) -> Result<Option<SessionMeta>, StoreError> {
        let before = FileStamp::read(path);
        if let Some(meta) = self.cached(path, before.as_ref()) {
            return Ok(meta);
        }
        {
            let mut index = self.lock();
            if let Some(old) = index.files.remove(path) {
                index.bytes -= old.bytes;
            }
        }
        let meta = read(path)?;
        // A concurrent append or replacement may have overtaken the scan.
        if let Some(stamp) = before.filter(|stamp| Some(stamp) == FileStamp::read(path).as_ref()) {
            let bytes = json_len(&meta)
                + path.as_os_str().len() as u64
                + std::mem::size_of::<ListedMeta>() as u64;
            let mut index = self.lock();
            if bytes <= META_INDEX_BUDGET - index.bytes {
                index.bytes += bytes;
                index.files.insert(
                    path.to_owned(),
                    ListedMeta {
                        stamp,
                        meta: meta.clone(),
                        bytes,
                    },
                );
            }
        }
        Ok(meta)
    }

    fn list(
        &self,
        paths: Vec<PathBuf>,
        read: impl Fn(&Path) -> Result<Option<SessionMeta>, StoreError>,
    ) -> Result<Vec<SessionMeta>, StoreError> {
        let live: std::collections::HashSet<_> = paths.iter().collect();
        {
            let IndexedFiles { files, bytes } = &mut *self.lock();
            files.retain(|path, item| {
                if live.contains(path) {
                    true
                } else {
                    *bytes -= item.bytes;
                    false
                }
            });
        }
        let mut metas = Vec::new();
        for path in paths {
            metas.extend(self.get(&path, &read)?);
        }
        Ok(metas)
    }
}

/// One session read apart from the cache, for a pass over every session: it
/// neither loads a session into the cache nor evicts one people use, and
/// takes no lock.
///
/// It stays the file it opened. A rewrite puts a new file under the name and
/// leaves this one whole, and an append only adds lines after those read here,
/// so the index and the bodies always fit together.
pub struct ApartSession {
    file: std::sync::Arc<std::fs::File>,
    session: LoadedSession,
    file_bytes: u64,
    broken_lines: bool,
}

impl ApartSession {
    /// `None` when there is no such file. A malformed line is not logged: a
    /// pass would name every such session again each time.
    fn open(path: &Path) -> Result<Option<Self>, StoreError> {
        let failed = |e: std::io::Error| StoreError(format!("read {}: {e}", path.display()));
        let file = match open_for_read(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(failed(e)),
        };
        let file_bytes = file.metadata().map_err(failed)?.len();
        let mut replay = Replay::new(path, "", file.try_clone().map_err(failed)?);
        let mut broken_lines = false;
        while replay.read_on()? {
            broken_lines |= replay.apply_line().is_err() && replay.line.ends_with(b"\n");
        }
        Ok(Some(Self {
            file: std::sync::Arc::new(file),
            session: replay.loaded,
            file_bytes,
            broken_lines,
        }))
    }

    pub fn meta(&self) -> Option<&SessionMeta> {
        self.session.meta.as_ref()
    }

    pub fn active_leaf(&self) -> Option<&str> {
        self.session.leaf.as_deref()
    }

    /// Every entry, in id order.
    pub fn summaries(&self) -> Vec<&EntrySummary> {
        self.session
            .entries
            .values()
            .map(|entry| &*entry.summary)
            .collect()
    }

    /// Whether every whole line was read. One that was not may be of another
    /// version.
    pub fn is_whole(&self) -> bool {
        !self.session.unread_lines
    }

    /// Whether a line that ends in a newline could not be read, also one that
    /// is no JSON. A whole record can be in it: an older version wrote its next
    /// line right behind a torn one. A rewrite would drop it.
    pub fn has_broken_lines(&self) -> bool {
        self.broken_lines
    }

    /// Bytes of superseded lines, by the count a [`Trim`] goes by.
    pub fn dead_bytes(&self) -> u64 {
        self.file_bytes
            .saturating_sub(self.session.line_bytes + self.session.meta_bytes)
    }

    /// The entries named by `entry_ids`, in that order; an unknown id is left
    /// out.
    pub async fn entries(&self, entry_ids: &[String]) -> Result<Vec<SessionEntry>, StoreError> {
        let wanted: Vec<(String, Loc)> = entry_ids
            .iter()
            .filter_map(|id| Some((id.clone(), self.session.entries.get(id.as_str())?.loc)))
            .collect();
        let file = self.file.clone();
        tokio::task::spawn_blocking(move || read_entries_from(&file, &wanted))
            .await
            .map_err(|e| StoreError(format!("read entries: {e}")))?
            .map_err(|e| StoreError(format!("read entries: {e}")))
    }
}

/// A session file read a line at a time into the state its records leave (see
/// [`FsStore::replay_file`]).
struct Replay<'a> {
    path: &'a Path,
    session_id: &'a str,
    reader: std::io::BufReader<std::fs::File>,
    line: Vec<u8>,
    number: usize,
    offset: u64,
    loaded: LoadedSession,
}

impl<'a> Replay<'a> {
    /// `None` when there is no such file.
    fn of_file(path: &'a Path, session_id: &'a str) -> Result<Option<Self>, StoreError> {
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(StoreError(format!("read {}: {e}", path.display()))),
        };
        Ok(Some(Self::new(path, session_id, file)))
    }

    /// Of an open file at its start.
    fn new(path: &'a Path, session_id: &'a str, file: std::fs::File) -> Self {
        Self {
            path,
            session_id,
            reader: std::io::BufReader::new(file),
            line: Vec::new(),
            number: 0,
            offset: 0,
            loaded: LoadedSession::default(),
        }
    }

    /// Read the next line into `line`; `false` at the end of the file.
    fn read_on(&mut self) -> Result<bool, StoreError> {
        self.line.clear();
        self.reader
            .read_until(b'\n', &mut self.line)
            .map(|read| read > 0)
            .map_err(|e| StoreError(format!("read {}: {e}", self.path.display())))
    }

    /// Apply the line just read, and log it when it is malformed.
    fn take_in(&mut self) {
        if let Err(e) = self.apply_line() {
            tracing::warn!(
                session_id = self.session_id,
                line = self.number,
                error = %e,
                "skipping malformed session record (possibly a truncated tail)"
            );
        }
    }

    /// Apply the line just read. An error says what is wrong with it; the last
    /// line of a file may also lack its newline: an append was cut short there.
    fn apply_line(&mut self) -> Result<(), serde_json::Error> {
        let line = &self.line;
        let loc = Loc {
            offset: self.offset,
            len: line.strip_suffix(b"\n").unwrap_or(line).len() as u64,
        };
        self.offset += line.len() as u64;
        self.number += 1;
        // A torn last line does not count: the next append cuts it.
        if line.ends_with(b"\n") {
            self.loaded.next_line = self.offset;
        }
        if line.trim_ascii().is_empty() {
            return Ok(());
        }
        let record = serde_json::from_slice::<Record>(line).inspect_err(|_| {
            // A torn append is no record: it lacks its newline, or
            // an older version wrote its next line right behind it.
            self.loaded.unread_lines |= line.ends_with(b"\n")
                && serde_json::from_slice::<serde::de::IgnoredAny>(line).is_ok();
        })?;
        self.loaded.apply(record, loc);
        Ok(())
    }
}

pub struct FsStore {
    dir: PathBuf,
    /// Shared with the other stores opened on the folder, and with a running
    /// [`Trim`], which holds it weakly. Every write and every rewrite of a
    /// session file is made under its lock, so none works from an old index.
    cache: std::sync::Arc<Mutex<Cache>>,
    meta_index: std::sync::Arc<MetaIndex>,
    meta_scan: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// attachment id -> the sessions holding it (a fork copies attachments
    /// under the same id), sorted. `None` until the first lookup walks the
    /// attachment folders; afterwards put/delete keep it current.
    attachment_index: Mutex<Option<HashMap<String, Vec<String>>>>,
    uploads: std::sync::Arc<Uploads>,
    #[cfg(test)]
    after_replay: Option<ReplayHook>,
    /// After each line a look read, before it is judged.
    #[cfg(test)]
    after_look_line: Option<ReplayHook>,
    #[cfg(test)]
    before_commit: Option<ReplayHook>,
    /// Between opening the file and writing the line.
    #[cfg(test)]
    before_append_write: Option<ReplayHook>,
    #[cfg(test)]
    after_mutation_write: Option<ReplayHook>,
    #[cfg(test)]
    after_snapshot_write: Option<ReplayHook>,
    #[cfg(test)]
    before_trim_swap: Option<ReplayHook>,
}

impl FsStore {
    /// Open (and create if needed) the data directory. Stores opened on one
    /// folder share their cache: after an adapter change the old one finishes
    /// its requests while the next one may be on the same folder.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let mut store = Self::new(dir)?;
        store.cache = folder_cache(&store.dir);
        Ok(store)
    }

    /// Like [`open`](Self::open), with a cache of its own that knows only what
    /// the files hold: for a folder that no other store is on, and for tests
    /// that read back what one wrote.
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)
            .map_err(|e| StoreError(format!("create data_dir {}: {e}", dir.display())))?;
        Ok(Self {
            uploads: std::sync::Arc::new(Uploads::new(dir.join("attachments"))),
            dir,
            cache: std::sync::Arc::new(Mutex::new(Cache::new(DEFAULT_INDEX_CACHE_BYTES))),
            meta_index: Default::default(),
            meta_scan: Default::default(),
            attachment_index: Mutex::new(None),
            #[cfg(test)]
            after_replay: None,
            #[cfg(test)]
            after_look_line: None,
            #[cfg(test)]
            before_commit: None,
            #[cfg(test)]
            before_append_write: None,
            #[cfg(test)]
            after_mutation_write: None,
            #[cfg(test)]
            after_snapshot_write: None,
            #[cfg(test)]
            before_trim_swap: None,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Cap the index cache at `bytes` of heap (see
    /// [`DEFAULT_INDEX_CACHE_BYTES`]).
    pub fn with_index_cache_bytes(self, bytes: u64) -> Self {
        self.set_index_cache_bytes(bytes);
        self
    }

    /// Change the cap of a live store; sessions past it are evicted now,
    /// least recently used first. The same cap again (a reload that
    /// changed other keys) is a no-op: evicting then would drop an
    /// oversized session that the insert path keeps while it is in use.
    pub fn set_index_cache_bytes(&self, bytes: u64) {
        let mut cache = self.lock();
        if cache.budget == bytes {
            return;
        }
        cache.budget = bytes;
        cache.evict_over_budget("");
    }

    /// Stop trimming, as the folder is left or the process ends: a running
    /// trim gives up, and once this returns none replaces a file. Reads and
    /// writes still work. Opening the folder again allows trims again.
    pub fn retire(&self) {
        self.lock().retired.store(true, Ordering::SeqCst);
    }

    /// Whether both stores were opened on one folder (see [`Self::open`]).
    pub fn shares_folder_with(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.cache, &other.cache)
    }

    #[cfg(test)]
    pub fn index_cache_budget(&self) -> u64 {
        self.lock().budget
    }

    /// Heap the index cache holds now, by the same count its cap uses.
    pub fn index_cache_bytes(&self) -> u64 {
        self.lock().bytes
    }

    fn file_path(&self, session_id: &str) -> PathBuf {
        self.dir
            .join(format!("{}.jsonl", encode_session_id(session_id)))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        lock_cache(&self.cache)
    }

    async fn scan_cold_metas(
        &self,
        paths: Vec<PathBuf>,
        read: impl Fn(&Path) -> Result<Option<SessionMeta>, StoreError> + Send + 'static,
    ) -> Result<Vec<SessionMeta>, StoreError> {
        let scan = self.meta_scan.clone().lock_owned().await;
        let index = self.meta_index.clone();
        tokio::task::spawn_blocking(move || {
            let _scan = scan;
            index.list(paths, read)
        })
        .await
        .map_err(|e| StoreError(format!("list metas: {e}")))?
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
    /// Also returns the live size: the bytes of each entry's last record
    /// and of the current meta. A file of streamed replies is mostly
    /// superseded revisions, so this can be a small part of the file (14 MB
    /// of a 3.7 GB one seen live).
    fn replay_file(path: &Path, session_id: &str) -> Result<LoadedSession, StoreError> {
        let Some(mut replay) = Replay::of_file(path, session_id)? else {
            return Ok(LoadedSession::default());
        };
        while replay.read_on()? {
            replay.take_in();
        }
        Ok(replay.loaded)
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
            let replayed = tokio::task::spawn_blocking(move || {
                let loaded = Self::replay_file(&path, &id);
                #[cfg(test)]
                if let Some(hook) = &after_replay {
                    hook(&id);
                }
                loaded
            })
            .await
            .map_err(|e| StoreError(format!("replay {session_id}: {e}")))??;
            let mut cache = self.lock();
            if cache.touch(session_id).is_some() {
                return Ok(cache);
            }
            if cache.evictions(session_id) == evictions {
                cache.insert(session_id, replayed);
                return Ok(cache);
            }
        }
    }

    /// Append one record to the session's file. A failed prior write may have
    /// left a partial final line; remove only that invalid tail before retrying.
    /// Returns where the record's line landed and the number of bytes written.
    fn append_record(&self, session_id: &str, record: &Record) -> Result<(Loc, u64), StoreError> {
        let path = self.file_path(session_id);
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
            .map_err(|e| StoreError(format!("open {}: {e}", path.display())))?;
        #[cfg(test)]
        if let Some(hook) = &self.before_append_write {
            hook(session_id);
        }
        let len = file
            .metadata()
            .map_err(|e| StoreError(format!("stat {}: {e}", path.display())))?
            .len();
        let mut start = len;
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
                // Only a line no index points at goes: a replay skips a
                // malformed line, and every write lands whole or not at all.
                file.set_len(tail_start)
                    .map_err(|e| StoreError(format!("repair {}: {e}", path.display())))?;
                start = tail_start;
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
        let loc = Loc {
            offset: start + u64::from(needs_separator),
            len: line.len() as u64 - 1,
        };
        Ok((loc, line.len() as u64 + u64::from(needs_separator)))
    }

    async fn append_and_apply(&self, session_id: &str, record: Record) -> Result<(), StoreError> {
        let mut cache = self.loaded(session_id).await?;
        let (loc, _) = self.append_record(session_id, &record)?;
        #[cfg(test)]
        if let Some(hook) = &self.after_mutation_write {
            hook(session_id);
        }
        self.applied(&mut cache, session_id, record, loc);
        Ok(())
    }

    /// Apply the record just appended at `loc` to the cache.
    fn applied(&self, cache: &mut Cache, session_id: &str, record: Record, loc: Loc) {
        let session = cache.session(session_id);
        session.unread_lines |= loc.offset != session.next_line;
        session.apply(record, loc);
        cache.wrote(session_id);
    }

    /// Look at every session file of the folder and trim, one after the
    /// other, those that are mostly superseded lines (see [`Trim`]). Only
    /// [`trim_timer`](crate::trim_timer) calls it, on the blocking pool: no
    /// read or write of a session starts a trim. It ends early once the store
    /// is retired or the worker has lost its engine.
    ///
    /// `seen` holds the length each large file had at the last look. A file is
    /// read again only when that changed, which is enough: lines are only ever
    /// appended, so a file gains no superseded ones without growing, and one
    /// written anew, by a delete, a trim or a [`Rewrite`], starts without any. Should it come
    /// back to the very same length, its next line changes that.
    pub fn trim_files(
        &self,
        seen: &mut HashMap<PathBuf, u64>,
        connected: &Connected,
    ) -> Result<(), StoreError> {
        let (retired, min_dead) = {
            let cache = self.lock();
            (cache.retired.clone(), cache.trim_min_dead)
        };
        let stopped = || retired.load(Ordering::SeqCst) || !connected();
        let mut listed = HashSet::new();
        let err = |e| StoreError(format!("read data_dir {}: {e}", self.dir.display()));
        for dent in std::fs::read_dir(&self.dir).map_err(err)? {
            if stopped() {
                return Ok(());
            }
            let path = dent.map_err(err)?.path();
            let name = path.file_name().and_then(std::ffi::OsStr::to_str);
            let Some(stem) = name.and_then(|name| name.strip_suffix(".jsonl")) else {
                continue;
            };
            // Without a length it was deleted since it was listed.
            let Ok(len) = std::fs::metadata(&path).map(|file| file.len()) else {
                continue;
            };
            if len < min_dead {
                continue;
            }
            if seen.get(&path) != Some(&len) {
                let Some(session_id) = decode_session_id(stem) else {
                    continue;
                };
                let settled = self
                    .trim_if_worth(&session_id, len, connected)
                    .unwrap_or_else(|e| {
                        tracing::warn!(session_id, error = %e, "could not look for superseded lines");
                        true
                    });
                if settled && !stopped() {
                    seen.insert(path.clone(), len);
                }
            }
            listed.insert(path);
        }
        seen.retain(|path, _| listed.contains(path));
        Ok(())
    }

    /// Trim the file of a session, `len` bytes long, when it holds enough
    /// superseded lines, and more of them than live ones. An entry line
    /// outweighs its `commit` line, so a file just trimmed never does.
    /// `false` when the next look must ask again though the length is the
    /// same: the file was left as it is, and for now.
    ///
    /// The index of a session that is not cached is read from the file off the
    /// cache lock, so a write can overlap that read. Two rules keep it true.
    /// It ends at the first line without a newline, which may be half written:
    /// the trim copies all that comes after the index as it is. And, as in
    /// [`loaded`](Self::loaded), it does not count once the session was cached
    /// meanwhile, as every write does: then the cached index is taken, and
    /// after an eviction the file is left for the next look.
    fn trim_if_worth(
        &self,
        session_id: &str,
        len: u64,
        connected: &Connected,
    ) -> Result<bool, StoreError> {
        let path = self.file_path(session_id);
        // Before the lock, to be dropped after it: it can be large. It is not
        // put in the cache, where it could push out sessions in use.
        let mut read = None;
        let mut cache = self.lock();
        if !cache.may_trim(session_id, len) {
            return Ok(false);
        }
        if !cache.slots.contains_key(session_id) {
            let evictions = cache.evictions(session_id);
            let retired = cache.retired.clone();
            drop(cache);
            read = self.read_whole_lines(&path, session_id, &retired)?;
            if read.is_none() {
                return Ok(false);
            }
            cache = self.lock();
            if !cache.slots.contains_key(session_id) && cache.evictions(session_id) != evictions {
                return Ok(false);
            }
        }
        let cached = cache.slots.get(session_id).map(|slot| &slot.session);
        let Some(session) = cached.or(read.as_ref()) else {
            return Ok(false);
        };
        // A cached index lacks what another process wrote.
        if cached.is_some() && (session.unread_lines || session.next_line < len) {
            return Ok(false);
        }
        let live = session.line_bytes + session.meta_bytes;
        let dead = session.next_line.saturating_sub(live);
        if session.unread_lines || dead < cache.trim_min_dead || dead <= live {
            return Ok(true);
        }
        if !cache.may_trim(session_id, len) {
            return Ok(false);
        }
        let end = session.next_line;
        let Some(session) = cached.cloned().or_else(|| read.take()) else {
            return Ok(false);
        };
        cache.trimming = true;
        let trim = Trim {
            session_id: session_id.to_string(),
            tmp: path.with_extension("jsonl.trim"),
            path,
            end,
            rewrites: cache.rewrites(session_id),
            session,
            retired: cache.retired.clone(),
            connected: connected.clone(),
            own: None,
            #[cfg(test)]
            before_swap: self.before_trim_swap.clone(),
        };
        drop(cache);
        drop(read);
        Ok(trim.run(&std::sync::Arc::downgrade(&self.cache)))
    }

    /// The index of the file up to its first line without a newline. `None`
    /// when there is no file, or the store was retired meanwhile.
    fn read_whole_lines(
        &self,
        path: &Path,
        session_id: &str,
        retired: &AtomicBool,
    ) -> Result<Option<LoadedSession>, StoreError> {
        let Some(mut replay) = Replay::of_file(path, session_id)? else {
            return Ok(None);
        };
        while replay.read_on()? {
            #[cfg(test)]
            if let Some(hook) = &self.after_look_line {
                hook(session_id);
            }
            if !replay.line.ends_with(b"\n") {
                break;
            }
            if retired.load(Ordering::SeqCst) {
                return Ok(None);
            }
            replay.take_in();
        }
        #[cfg(test)]
        if let Some(hook) = &self.after_replay {
            hook(session_id);
        }
        Ok(Some(replay.loaded))
    }

    async fn mutate_snapshot(
        &self,
        session_id: &str,
        mutate: impl FnOnce(&mut LoadedSession),
    ) -> Result<(), StoreError> {
        let mut cache = self.loaded(session_id).await?;
        let mut next = cache.session(session_id).clone();
        mutate(&mut next);
        self.persist_snapshot(session_id, &mut next)?;
        #[cfg(test)]
        if let Some(hook) = &self.after_snapshot_write {
            hook(session_id);
        }
        *cache.session(session_id) = next;
        cache.rewrote(session_id);
        Ok(())
    }

    /// Persist a full snapshot: rewrite the file atomically (tmp +
    /// rename), or remove it when the session state is empty. Used by
    /// the delete paths.
    fn persist_snapshot(
        &self,
        session_id: &str,
        loaded: &mut LoadedSession,
    ) -> Result<(), StoreError> {
        let path = self.file_path(session_id);
        // A line the index lacks does not outlive this rewrite.
        loaded.unread_lines = false;
        if loaded.is_empty() {
            remove_copies(&path);
            loaded.next_line = 0;
            return match std::fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(StoreError(format!("remove {}: {e}", path.display()))),
            };
        }

        // A delete works without the recorded meta line too, say when the file
        // is gone; it is then written from memory.
        if let (Some(meta), Some(loc)) = (&loaded.meta, loaded.meta_at)
            && open_for_read(&path)
                .and_then(|file| meta_line_at(&file, loc, meta))
                .is_err()
        {
            loaded.meta_at = None;
        }
        let tmp = path.with_extension("jsonl.tmp");
        let out = std::fs::File::create(&tmp)
            .map_err(|e| StoreError(format!("write {}: {e}", tmp.display())))?;
        write_snapshot(
            &path,
            &tmp,
            out,
            loaded,
            &HashMap::new(),
            &AtomicBool::new(false),
        )?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            StoreError(format!(
                "rename {} -> {}: {e}",
                tmp.display(),
                path.display()
            ))
        })?;
        remove_copies(&path);
        Ok(())
    }

    /// Read entries back from the session file. `pick` chooses them (id and
    /// offset) from the index under the cache lock; the file is read after
    /// the lock is released, on the blocking pool, so a large read never
    /// stalls other sessions. A snapshot rewrite in between moves every
    /// offset, so a read that overlapped one is done again. After
    /// [`READ_ATTEMPTS`] such overlaps (rewrites in a tight loop) the read
    /// is made under the lock, where no rewrite can overlap it.
    async fn read_entries(
        &self,
        session_id: &str,
        pick: impl FnOnce(&LoadedSession) -> Vec<(String, Loc)>,
    ) -> Result<Vec<SessionEntry>, StoreError> {
        let mut pick = Some(pick);
        let mut picked = Vec::new();
        let mut attempt = 0;
        loop {
            attempt += 1;
            let rewrites = {
                let mut cache = self.loaded(session_id).await?;
                let session = cache.session(session_id);
                picked = match pick.take() {
                    Some(pick) => pick(session),
                    // A retry: the same ids, at their offsets now.
                    None => picked
                        .into_iter()
                        .filter_map(|(id, _)| {
                            let loc = session.entries.get(id.as_str())?.loc;
                            Some((id, loc))
                        })
                        .collect(),
                };
                if attempt == READ_ATTEMPTS && !picked.is_empty() {
                    let path = self.file_path(session_id);
                    return read_entries_at(&path, &picked)
                        .map_err(|e| StoreError(format!("read {}: {e}", path.display())));
                }
                cache.rewrites(session_id)
            };
            if picked.is_empty() {
                return Ok(Vec::new());
            }
            let path = self.file_path(session_id);
            let wanted = picked.clone();
            let read = tokio::task::spawn_blocking(move || read_entries_at(&path, &wanted))
                .await
                .map_err(|e| StoreError(format!("read {session_id}: {e}")))?;
            if self.lock().rewrites(session_id) != rewrites {
                continue;
            }
            return read.map_err(|e| {
                StoreError(format!(
                    "read {}: {e}",
                    self.file_path(session_id).display()
                ))
            });
        }
    }

    /// One entry, read while the caller holds the cache lock (so no rewrite
    /// can move it).
    fn read_locked(
        &self,
        session_id: &str,
        id: &str,
        loc: Loc,
    ) -> Result<SessionEntry, StoreError> {
        let path = self.file_path(session_id);
        read_entries_at(&path, &[(id.to_string(), loc)])
            .map(|mut entries| entries.remove(0))
            .map_err(|e| StoreError(format!("read {}: {e}", path.display())))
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
            .join(session_folder(session_id))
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

    /// `session_id` holds `attachment_id` from now on.
    fn index_attachment(&self, session_id: &str, attachment_id: &str) {
        self.update_attachment_index(|index| {
            let owners = index.entry(attachment_id.to_string()).or_default();
            if let Err(at) = owners.binary_search_by(|owner| owner.as_str().cmp(session_id)) {
                owners.insert(at, session_id.to_string());
            }
        });
    }

    async fn on_uploads<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Uploads) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, StoreError> {
        let uploads = self.uploads.clone();
        blocking("uploads", move || f(&uploads)).await
    }
}

/// Run file work that may take long (a large file) off the async threads.
async fn blocking<T: Send + 'static>(
    what: &str,
    f: impl FnOnce() -> Result<T, StoreError> + Send + 'static,
) -> Result<T, StoreError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| StoreError(format!("{what}: {e}")))?
}

#[async_trait]
impl SessionStore for FsStore {
    async fn get_meta(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError> {
        if let Some(session) = self.lock().touch(session_id) {
            return Ok(session.meta.clone());
        }
        let path = self.file_path(session_id);
        let index = self.meta_index.clone();
        let (hit, path) = tokio::task::spawn_blocking(move || {
            let hit = index.cached(&path, FileStamp::read(&path).as_ref());
            (hit, path)
        })
        .await
        .map_err(|e| StoreError(format!("read meta: {e}")))?;
        let meta = match hit {
            Some(meta) => meta,
            None => {
                let scan = self.meta_scan.clone().lock_owned().await;
                let index = self.meta_index.clone();
                tokio::task::spawn_blocking(move || {
                    let _scan = scan;
                    // Another scan may have filled this entry while we waited.
                    index.get(&path, Self::last_meta)
                })
                .await
                .map_err(|e| StoreError(format!("read meta: {e}")))??
            }
        };
        // Prefer a concurrent writer that loaded and updated the session.
        Ok(self
            .lock()
            .touch(session_id)
            .map_or(meta, |s| s.meta.clone()))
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
        // Serialize cold scans without holding the transcript lock or occupying
        // blocking-pool threads while concurrent listings wait.
        metas.extend(self.scan_cold_metas(uncached, Self::last_meta).await?);
        Ok(metas)
    }

    async fn get_entry(
        &self,
        session_id: &str,
        entry_id: &str,
    ) -> Result<Option<SessionEntry>, StoreError> {
        let entries = self
            .read_entries(session_id, |s| {
                s.entries
                    .get(entry_id)
                    .map(|e| (entry_id.to_string(), e.loc))
                    .into_iter()
                    .collect()
            })
            .await?;
        Ok(entries.into_iter().next())
    }

    async fn put_entry(&self, session_id: &str, entry: &SessionEntry) -> Result<(), StoreError> {
        let record = Record::Entry {
            entry: entry.clone(),
        };
        self.append_and_apply(session_id, record).await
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

        if let Some(existing) = session.entries.get(entry.id())
            && session.committed.contains(entry.id())
        {
            let existing = self.read_locked(session_id, entry.id(), existing.loc)?;
            return Ok(CommitAppendResult {
                entry: existing,
                meta,
                committed: false,
            });
        }

        let entry = match session.entries.get(entry.id()).map(|e| e.loc) {
            // Preserve an entry left by the legacy multi-write append.
            Some(loc) => self.read_locked(session_id, entry.id(), loc)?,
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
        let (loc, _) = self.append_record(session_id, &record)?;
        self.applied(&mut cache, session_id, record, loc);
        Ok(CommitAppendResult {
            entry,
            meta,
            committed: true,
        })
    }

    /// Read in file order (one forward pass), returned in id order as the
    /// cache of parsed entries returned them.
    async fn list_entries(&self, session_id: &str) -> Result<Vec<SessionEntry>, StoreError> {
        let mut entries = self
            .read_entries(session_id, |s| {
                let mut all: Vec<(String, Loc)> = s
                    .entries
                    .iter()
                    .map(|(id, e)| (id.to_string(), e.loc))
                    .collect();
                // File order: one forward pass over the file.
                all.sort_by_key(|(_, loc)| loc.offset);
                all
            })
            .await?;
        entries.sort_by(|a, b| a.id().cmp(b.id()));
        Ok(entries)
    }

    async fn list_entry_summaries(
        &self,
        session_id: &str,
    ) -> Result<Vec<EntrySummary>, StoreError> {
        let shared: Vec<std::sync::Arc<EntrySummary>> = self
            .with_loaded(session_id, |s| {
                s.entries.values().map(|e| e.summary.clone()).collect()
            })
            .await?;
        Ok(shared.iter().map(|s| (**s).clone()).collect())
    }

    async fn get_entries(
        &self,
        session_id: &str,
        entry_ids: &[String],
    ) -> Result<Vec<SessionEntry>, StoreError> {
        self.read_entries(session_id, |s| {
            entry_ids
                .iter()
                .filter_map(|id| Some((id.clone(), s.entries.get(id.as_str())?.loc)))
                .collect()
        })
        .await
    }

    fn data_dir(&self) -> Option<&Path> {
        Some(self.dir())
    }

    fn is_retired(&self) -> bool {
        self.lock().retired.load(Ordering::SeqCst)
    }

    async fn rewrite(
        &self,
        session_id: &str,
        chat: ApartSession,
        cut: HashMap<String, AgentMessage>,
    ) -> Result<Rewrite, StoreError> {
        let path = self.file_path(session_id);
        // Only entries that were read are copied. A torn last line is none.
        if chat.broken_lines || chat.file_bytes != chat.session.next_line {
            return Err(StoreError(format!(
                "rewrite {}: it has a line that cannot be read",
                path.display()
            )));
        }
        let (rewrites, retired) = {
            let cache = self.lock();
            (cache.rewrites(session_id), cache.retired.clone())
        };
        let mut rewrite = Rewrite {
            cut,
            trim: Trim {
                session_id: session_id.to_string(),
                tmp: path.with_extension("jsonl.cut"),
                path,
                end: chat.file_bytes,
                rewrites,
                session: chat.session,
                retired,
                // Only a trim asks this one: `put_in_place` is given its own.
                connected: std::sync::Arc::new(|| true),
                own: None,
                #[cfg(test)]
                before_swap: None,
            },
            copy: None,
            judged: chat.file,
            cache: self.cache.clone(),
        };
        tokio::task::spawn_blocking(move || {
            let cache = std::sync::Arc::downgrade(&rewrite.cache);
            rewrite.copy = Some(rewrite.trim.write(&cache, &rewrite.cut)?);
            Ok::<_, StoreError>(rewrite)
        })
        .await
        .map_err(|e| StoreError(format!("rewrite {session_id}: {e}")))?
    }

    async fn get_meta_apart(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError> {
        let path = self.file_path(session_id);
        tokio::task::spawn_blocking(move || Self::last_meta(&path))
            .await
            .map_err(|e| StoreError(format!("read meta: {e}")))?
    }

    async fn open_apart(&self, session_id: &str) -> Result<Option<ApartSession>, StoreError> {
        let path = self.file_path(session_id);
        tokio::task::spawn_blocking(move || ApartSession::open(&path))
            .await
            .map_err(|e| StoreError(format!("open session: {e}")))?
    }

    /// Bodies are read from the file per call, so a pass over a large
    /// session holds one 4 MiB chunk of them at a time.
    fn entry_read_chunk_bytes(&self) -> u64 {
        4 * 1024 * 1024
    }

    fn pin_session(&self, session_id: &str) {
        *self
            .lock()
            .pinned
            .entry(session_id.to_string())
            .or_default() += 1;
    }

    /// The last unpin applies the cap again at once.
    fn unpin_session(&self, session_id: &str) {
        let mut cache = self.lock();
        let Some(pins) = cache.pinned.get_mut(session_id) else {
            return;
        };
        *pins -= 1;
        if *pins == 0 {
            cache.pinned.remove(session_id);
            cache.evict_over_budget("");
        }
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
        };
        self.append_and_apply(session_id, record).await
    }

    /// Appends a `leaf` record clearing the pointer instead of rewriting
    /// the file: `session::delete` clears the leaf before the entries, and
    /// a rewrite would first copy the whole transcript (failing when the
    /// disk is short of that much space) only to remove it next. With no
    /// leaf there is nothing to write, so an unknown session gets no file.
    async fn delete_active_leaf(&self, session_id: &str) -> Result<(), StoreError> {
        let mut cache = self.loaded(session_id).await?;
        if cache.session(session_id).leaf.is_none() {
            return Ok(());
        }
        let record = Record::Leaf { entry_id: None };
        let (loc, _) = self.append_record(session_id, &record)?;
        self.applied(&mut cache, session_id, record, loc);
        Ok(())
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
        write_attachment_meta(&meta_path, meta)?;
        self.index_attachment(&meta.session_id, &meta.attachment_id);
        Ok(())
    }

    async fn add_attachment(
        &self,
        meta: &AttachmentMeta,
        bytes: Vec<u8>,
    ) -> Result<String, StoreError> {
        let added = meta.clone();
        let name = self
            .on_uploads(move |uploads| uploads.add_attachment(added, bytes))
            .await?;
        self.index_attachment(&meta.session_id, &meta.attachment_id);
        Ok(name)
    }

    async fn get_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        let found = self
            .get_attachment_up_to(session_id, attachment_id, u64::MAX)
            .await?;
        Ok(found.map(|(meta, bytes)| (meta, bytes.unwrap_or_default())))
    }

    async fn get_attachment_up_to(
        &self,
        session_id: &str,
        attachment_id: &str,
        most: u64,
    ) -> Result<Option<(AttachmentMeta, Option<Vec<u8>>)>, StoreError> {
        let (meta_path, bin_path) = self.attachment_paths(session_id, attachment_id);
        let of = format!("attachment {attachment_id} of session {session_id}");
        blocking("get attachment", move || {
            let Some(meta) = read_attachment_meta(&meta_path)? else {
                return Ok(None);
            };
            if meta.size > most {
                return Ok(Some((meta, None)));
            }
            match std::fs::read(&bin_path) {
                Ok(bytes) => Ok(Some((meta, Some(bytes)))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    Err(StoreError(format!("{of} has metadata but no bytes")))
                }
                Err(e) => Err(StoreError(format!("read {}: {e}", bin_path.display()))),
            }
        })
        .await
    }

    async fn read_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
        offset: u64,
        length: u64,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        let (meta_path, bin_path) = self.attachment_paths(session_id, attachment_id);
        blocking("read attachment", move || {
            let Some(meta) = read_attachment_meta(&meta_path)? else {
                return Ok(None);
            };
            let length = length.min(meta.size.saturating_sub(offset));
            let mut bytes = Vec::with_capacity(usize::try_from(length).unwrap_or_default());
            if length > 0 {
                std::fs::File::open(&bin_path)
                    .and_then(|mut file| {
                        file.seek(SeekFrom::Start(offset))?;
                        file.take(length).read_to_end(&mut bytes)
                    })
                    .map_err(|e| StoreError(format!("read {}: {e}", bin_path.display())))?;
            }
            Ok(Some((meta, bytes)))
        })
        .await
    }

    /// A hard link to the same bytes, else (another file system, or one
    /// without links) a copy made by the file system.
    async fn copy_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
        to_session: &str,
    ) -> Result<bool, StoreError> {
        let (from_meta, from_bin) = self.attachment_paths(session_id, attachment_id);
        let (to_meta, to_bin) = self.attachment_paths(to_session, attachment_id);
        let dir = self.attachments_dir(to_session);
        let to = to_session.to_string();
        let copied = blocking("copy attachment", move || {
            let Some(meta) = read_attachment_meta(&from_meta)? else {
                return Ok(false);
            };
            std::fs::create_dir_all(&dir)
                .map_err(|e| StoreError(format!("create {}: {e}", dir.display())))?;
            link_or_copy(&from_bin, &to_bin)?;
            let copy = AttachmentMeta {
                session_id: to,
                ..meta
            };
            write_attachment_meta(&to_meta, &copy)?;
            Ok(true)
        })
        .await?;
        if copied {
            self.index_attachment(to_session, attachment_id);
        }
        Ok(copied)
    }

    async fn list_attachments(&self, session_id: &str) -> Result<Vec<AttachmentMeta>, StoreError> {
        attachment_metas(&self.attachments_dir(session_id))?
            .into_iter()
            .collect()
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
        let session = session_id.to_string();
        self.on_uploads(move |uploads| uploads.forget_session(&session))
            .await?;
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

    async fn create_upload(
        &self,
        upload: &StagedUpload,
    ) -> Result<Option<StartedUpload>, StoreError> {
        let upload = upload.clone();
        self.on_uploads(move |uploads| uploads.create(&upload))
            .await
            .map(Some)
    }

    async fn list_uploads(
        &self,
        session_id: Option<&str>,
    ) -> Result<Vec<StagedUpload>, StoreError> {
        let session = session_id.map(str::to_string);
        self.on_uploads(move |uploads| uploads.list(session.as_deref()))
            .await
    }

    async fn append_upload(
        &self,
        session_id: &str,
        upload_id: &str,
        offset: u64,
        bytes: Vec<u8>,
        now: i64,
    ) -> Result<Option<AppendedUpload>, StoreError> {
        let (session, id) = (session_id.to_string(), upload_id.to_string());
        self.on_uploads(move |uploads| uploads.append(&session, &id, offset, &bytes, now))
            .await
    }

    async fn finish_upload(
        &self,
        session_id: &str,
        upload_id: &str,
        sha256: Option<&str>,
        now: i64,
    ) -> Result<FinishedUpload, StoreError> {
        let (session, id) = (session_id.to_string(), upload_id.to_string());
        let sha256 = sha256.map(str::to_string);
        let end = self
            .on_uploads(move |uploads| uploads.finish(&session, &id, sha256.as_deref(), now))
            .await?;
        if let FinishedUpload::Done { attachment } = &end {
            self.index_attachment(session_id, &attachment.attachment_id);
        }
        Ok(end)
    }

    async fn delete_upload(&self, session_id: &str, upload_id: &str) -> Result<bool, StoreError> {
        let (session, id) = (session_id.to_string(), upload_id.to_string());
        self.on_uploads(move |uploads| uploads.delete(&session, &id))
            .await
    }

    async fn delete_idle_uploads(&self, before: i64) -> Result<usize, StoreError> {
        self.on_uploads(move |uploads| uploads.delete_idle(before))
            .await
    }

    async fn attachment_owners(&self, attachment_id: &str) -> Result<Vec<String>, StoreError> {
        self.with_attachment_index(|index| index.get(attachment_id).cloned().unwrap_or_default())
    }

    /// One `stat` of each session's log plus one of each file in its
    /// attachment folder; no log is read.
    async fn stored_sizes(
        &self,
        session_ids: &[String],
    ) -> Result<HashMap<String, StoredSize>, StoreError> {
        let paths: Vec<(String, PathBuf, PathBuf)> = session_ids
            .iter()
            .map(|id| (id.clone(), self.file_path(id), self.attachments_dir(id)))
            .collect();
        tokio::task::spawn_blocking(move || {
            let mut sizes = HashMap::with_capacity(paths.len());
            for (session_id, log, attachments) in paths {
                let transcript_bytes = match std::fs::metadata(&log) {
                    Ok(stat) => stat.len(),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
                    Err(e) => return Err(StoreError(format!("stat {}: {e}", log.display()))),
                };
                let attachment_bytes = folder_bytes(&attachments)?;
                sizes.insert(
                    session_id,
                    StoredSize {
                        transcript_bytes,
                        attachment_bytes,
                    },
                );
            }
            Ok(sizes)
        })
        .await
        .map_err(|e| StoreError(format!("stat sessions: {e}")))?
    }
}

/// The total size of the regular files directly in `dir` (0 when it does
/// not exist): an attachment folder holds each attachment's `.bin` and
/// `.json`, and any temp file a crash left, all of which a delete frees.
fn folder_bytes(dir: &Path) -> Result<u64, StoreError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(StoreError(format!("read {}: {e}", dir.display()))),
    };
    let mut total = 0;
    for dent in entries {
        let dent = dent.map_err(|e| StoreError(format!("read attachments entry: {e}")))?;
        match dent.metadata() {
            Ok(stat) if stat.is_file() => total += stat.len(),
            Ok(_) => {}
            // Removed between the listing and the stat.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(StoreError(format!("stat {}: {e}", dent.path().display())));
            }
        }
    }
    Ok(total)
}

/// `<name>.<ext>.tmp`, not `with_extension`: the `.bin` and `.json` of one
/// attachment must never collapse onto the same temp file.
fn temp_path(path: &Path) -> PathBuf {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    PathBuf::from(tmp)
}

/// Give `to` the bytes of `from`. An attachment id's bytes never change, so
/// a file already there is the same one (and copying onto a link to `from`
/// would empty it).
fn link_or_copy(from: &Path, to: &Path) -> Result<(), StoreError> {
    match std::fs::hard_link(from, to) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
        Err(e) => {
            tracing::debug!(from = %from.display(), error = %e, "no hard link; copying the file");
        }
    }
    copy_file(from, to)
}

fn copy_file(from: &Path, to: &Path) -> Result<(), StoreError> {
    let tmp = temp_path(to);
    std::fs::copy(from, &tmp)
        .and_then(|_| std::fs::rename(&tmp, to))
        .map_err(|e| StoreError(format!("copy {} -> {}: {e}", from.display(), to.display())))
}

/// Write `bytes` to `path` via a sibling temp file + rename, so a reader
/// never observes a half-written file.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let tmp = temp_path(path);
    std::fs::write(&tmp, bytes).map_err(|e| StoreError(format!("write {}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        StoreError(format!(
            "rename {} -> {}: {e}",
            tmp.display(),
            path.display()
        ))
    })
}

pub(super) fn write_attachment_meta(path: &Path, meta: &AttachmentMeta) -> Result<(), StoreError> {
    let json = serde_json::to_vec(meta)
        .map_err(|e| StoreError(format!("serialize attachment meta: {e}")))?;
    write_atomically(path, &json)
}

/// The metadata of every attachment in a session's folder, each as it read,
/// unordered.
pub(super) fn attachment_metas(
    dir: &Path,
) -> Result<Vec<Result<AttachmentMeta, StoreError>>, StoreError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(StoreError(format!("read {}: {e}", dir.display()))),
    };
    let mut metas = Vec::new();
    for dent in entries {
        let dent = dent.map_err(|e| StoreError(format!("read attachments entry: {e}")))?;
        let path = dent.path();
        if path.extension().and_then(|x| x.to_str()) == Some("json") {
            metas.extend(read_attachment_meta(&path).transpose());
        }
    }
    Ok(metas)
}

/// Parse one attachment metadata file; `None` when it does not exist.
pub(super) fn read_attachment_meta(path: &Path) -> Result<Option<AttachmentMeta>, StoreError> {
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

    use crate::types::{AgentMessage, ContentBlock, SessionKind, SessionStatus};

    fn meta(session_id: &str, title: &str) -> SessionMeta {
        SessionMeta {
            session_id: session_id.into(),
            title: title.into(),
            description: String::new(),
            status: SessionStatus::Idle,
            status_reason: None,
            kind: SessionKind::User,
            harness: None,
            earlier_harnesses: None,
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
        // A folder's name too, but for the two that are another folder.
        for (id, folder) in [
            (".", "%2E"),
            ("..", "%2E%2E"),
            ("...", "..."),
            ("s_1", "s_1"),
        ] {
            assert_eq!(session_folder(id), folder);
            assert_eq!(decode_session_id(folder).as_deref(), Some(id));
        }
        // Malformed escapes are rejected, not mangled.
        assert_eq!(decode_session_id("%ZZ"), None);
        assert_eq!(decode_session_id("%4"), None);
    }

    #[tokio::test]
    async fn deleting_a_session_named_dot_or_dot_dot_leaves_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        for id in ["s_1", ".", ".."] {
            store.put_meta(&meta(id, "t")).await.unwrap();
            let file = attachment(id, "a_1", "notes.txt", id.as_bytes());
            store.put_attachment(&file, id.as_bytes()).await.unwrap();
        }

        // Their transcripts are where they always were.
        for log in ["..jsonl", "...jsonl"] {
            assert!(dir.path().join(log).is_file(), "{log}");
        }

        for id in [".", ".."] {
            store.delete_attachments(id).await.unwrap();
            store.delete_meta(id).await.unwrap();
            assert!(store.get_attachment(id, "a_1").await.unwrap().is_none());
        }

        let restarted = FsStore::new(dir.path()).unwrap();
        assert!(restarted.get_meta("s_1").await.unwrap().is_some());
        let (_, bytes) = restarted
            .get_attachment("s_1", "a_1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bytes, b"s_1");
        assert_eq!(restarted.attachment_owners("a_1").await.unwrap(), ["s_1"]);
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
        // The index still holds the entry (its body went with the file).
        let summaries = store.list_entry_summaries("s_1").await.unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(&*summaries[0].id, "e_1");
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
    async fn metadata_lookup_tracks_delete_and_recreate_without_loading_entries() {
        let dir = tempfile::tempdir().unwrap();
        let reader = FsStore::new(dir.path()).unwrap();
        let writer = FsStore::new(dir.path()).unwrap();
        assert!(reader.get_meta("s_1").await.unwrap().is_none());
        for title in ["first", "again"] {
            writer.put_meta(&meta("s_1", title)).await.unwrap();
            assert_eq!(reader.get_meta("s_1").await.unwrap().unwrap().title, title);
            assert!(reader.lock().slots.is_empty());
            writer.delete_meta("s_1").await.unwrap();
            assert!(reader.get_meta("s_1").await.unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn indexed_lookup_completes_while_a_cold_list_scan_is_paused() {
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        let writer = FsStore::new(dir.path()).unwrap();
        writer.put_meta(&meta("warm", "indexed")).await.unwrap();
        writer.put_meta(&meta("cold", "on disk")).await.unwrap();
        let reader = Arc::new(FsStore::new(dir.path()).unwrap());
        reader.get_meta("warm").await.unwrap().unwrap();

        let scanning = Arc::new(tokio::sync::Notify::new());
        let (resume, paused) = mpsc::channel();
        let listing = tokio::spawn({
            let reader = reader.clone();
            let scanning = scanning.clone();
            async move {
                let paths = vec![reader.file_path("warm"), reader.file_path("cold")];
                reader
                    .scan_cold_metas(paths, move |path| {
                        assert_eq!(path.file_stem().unwrap(), "cold");
                        scanning.notify_one();
                        paused.recv().unwrap();
                        FsStore::last_meta(path)
                    })
                    .await
            }
        });
        tokio::time::timeout(Duration::from_secs(5), scanning.notified())
            .await
            .unwrap();
        let lookup = tokio::time::timeout(Duration::from_secs(2), reader.get_meta("warm")).await;
        resume.send(()).unwrap();
        assert_eq!(listing.await.unwrap().unwrap().len(), 2);
        assert_eq!(
            lookup
                .expect("indexed lookup waited for the cold scan")
                .unwrap()
                .unwrap()
                .title,
            "indexed"
        );
    }

    #[tokio::test]
    async fn cold_list_reuses_unchanged_files_and_rescans_replacements() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "old")).await.unwrap();
        let path = store.file_path("s_1");
        let index = MetaIndex::default();
        let scans = std::cell::Cell::new(0);
        let read = |p: &Path| {
            scans.set(scans.get() + 1);
            FsStore::last_meta(p)
        };
        for _ in 0..2 {
            assert_eq!(
                index.list(vec![path.clone()], read).unwrap()[0].title,
                "old"
            );
        }
        assert_eq!(scans.get(), 1);

        store.put_meta(&meta("s_1", "appended")).await.unwrap();
        assert_eq!(
            index.list(vec![path.clone()], read).unwrap()[0].title,
            "appended"
        );
        assert_eq!(scans.get(), 2);
        let replacement = tempfile::tempdir().unwrap();
        let writer = FsStore::new(replacement.path()).unwrap();
        writer.put_meta(&meta("s_1", "new")).await.unwrap();
        std::fs::rename(writer.file_path("s_1"), &path).unwrap();
        assert_eq!(index.list(vec![path], read).unwrap()[0].title, "new");
        assert_eq!(scans.get(), 3);
        assert!(index.list(Vec::new(), read).unwrap().is_empty());
        assert!(index.lock().files.is_empty());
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

        assert_eq!(
            store.get_meta("far").await.unwrap().unwrap().title,
            "far meta"
        );
        assert!(
            store.lock().slots.is_empty(),
            "metadata lookup replayed a transcript"
        );

        // Each matches what a full replay ends with.
        for id in ["far", "renamed", "gone", "single"] {
            let replayed = FsStore::replay_file(&path(id), id).unwrap().meta;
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

    /// A pass over every session neither fills the cache nor evicts what is
    /// in it, and what it opened stays readable when the file is replaced.
    #[tokio::test]
    async fn a_session_read_apart_leaves_the_cache_alone_and_outlives_a_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        seed_session_file(dir.path(), "s_used", "used", 3);
        seed_session_file(dir.path(), "s_other", "other", 50);
        let store = FsStore::new(dir.path()).unwrap();
        store.list_entries("s_used").await.unwrap();
        // Room for the session in use and nothing else.
        let used = store.index_cache_bytes();
        store.set_index_cache_bytes(used);

        let clock = store.lock().clock;
        for session_id in ["s_used", "s_other"] {
            let meta = store.get_meta_apart(session_id).await.unwrap();
            assert_eq!(meta.unwrap().session_id, session_id);
        }
        assert_eq!(store.lock().clock, clock);
        let apart = store.open_apart("s_other").await.unwrap().unwrap();
        assert!(apart.is_whole());
        assert_eq!(apart.summaries().len(), 50);
        assert_eq!(store.index_cache_bytes(), used);
        {
            let cache = store.lock();
            assert!(cache.slots.contains_key("s_used"));
            assert!(!cache.slots.contains_key("s_other"));
        }

        store.delete_entries("s_other").await.unwrap();
        let ids: Vec<String> = apart.summaries().iter().map(|e| e.id.to_string()).collect();
        assert_eq!(apart.entries(&ids).await.unwrap().len(), 50);
        assert!(store.list_entries("s_other").await.unwrap().is_empty());
        assert!(store.open_apart("s_unknown").await.unwrap().is_none());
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
            async move { store.with_loaded("s_1", |s| s.meta.clone()).await.unwrap() }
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
    /// the live size of its last ones, on replay and on write, and that
    /// size is the index's, not the bodies'.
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
        let live: u64 = FsStore::replay_file(&path, "s_1").unwrap().live_bytes();
        assert!(live < 1_000, "the 1000-byte body counted: {live}");
        let store = FsStore::new(dir.path()).unwrap();
        store.list_entry_summaries("s_1").await.unwrap();
        assert_eq!(store.lock().slots["s_1"].bytes, live);
    }

    /// A revision that grows an entry's body leaves the session's size as
    /// it was: the body stays in the file, the index does not grow.
    #[tokio::test]
    async fn a_revision_that_grows_an_entry_keeps_its_index_size() {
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
        assert_eq!(grown, small);
        assert_eq!(
            store
                .get_entry("s_1", "e_1")
                .await
                .unwrap()
                .unwrap()
                .revision(),
            1
        );
        assert_eq!(store.lock().bytes, grown);

        // A delete that drops the entry stops counting it; the meta stays.
        let meta_bytes = store.lock().slots["s_1"].session.meta_bytes;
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
    /// rewrite.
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
            let recount = slot
                .session
                .entries
                .values()
                .map(|e| u64::from(e.cost))
                .sum::<u64>()
                + slot.session.meta_bytes;
            assert_eq!(slot.session.live_bytes(), recount);
            assert_eq!(slot.bytes, recount);
            assert_eq!(cache.bytes, recount);
            let replayed = FsStore::replay_file(&path, "s_1").unwrap();
            assert_eq!(replayed.live_bytes(), recount, "cache and replay disagree");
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
                slot.session.live_bytes(),
                slot.session
                    .entries
                    .values()
                    .map(|e| u64::from(e.cost))
                    .sum::<u64>()
                    + slot.session.meta_bytes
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
        store.list_entries("s_old").await.unwrap();
        store.list_entries("s_new").await.unwrap();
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

    /// The cache drops least recently used sessions past its budget, and a
    /// dropped session replays its writes when next touched.
    #[tokio::test]
    async fn sessions_past_the_budget_are_evicted_and_reload_their_writes() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        for i in 0..4 {
            let id = format!("s_{i}");
            store.put_meta(&meta(&id, "session")).await.unwrap();
            store
                .put_entry(&id, &entry("e_1", None, &"w".repeat(1_000), 0))
                .await
                .unwrap();
            if i == 0 {
                // Room for about two of these sessions.
                let one = store.lock().bytes;
                store.lock().budget = one * 5 / 2;
            }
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
        store.list_entries("s_2").await.unwrap();
        assert!(!store.lock().slots.contains_key("s_1"), "s_1 was evicted");
        store.lock().budget = DEFAULT_INDEX_CACHE_BYTES;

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

    /// A copy shares the bytes on disk and nothing else: either side's
    /// removal leaves the other whole, and copying again changes nothing.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_copied_attachment_shares_its_bytes_and_outlives_the_original() {
        use std::os::unix::fs::MetadataExt as _;
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let meta = attachment("s_1", "a_1", "clip.bin", b"bytes");
        store.put_attachment(&meta, b"bytes").await.unwrap();

        assert!(store.copy_attachment("s_1", "a_1", "s_2").await.unwrap());
        assert!(store.copy_attachment("s_1", "a_1", "s_2").await.unwrap());
        assert!(!store.copy_attachment("s_1", "a_9", "s_2").await.unwrap());

        let bin = |session: &str| store.attachment_paths(session, "a_1").1;
        assert_eq!(
            std::fs::metadata(bin("s_1")).unwrap().ino(),
            std::fs::metadata(bin("s_2")).unwrap().ino()
        );
        assert_eq!(
            store.attachment_owners("a_1").await.unwrap(),
            ["s_1", "s_2"]
        );

        store.delete_attachments("s_1").await.unwrap();
        let (copy, bytes) = store.get_attachment("s_2", "a_1").await.unwrap().unwrap();
        assert_eq!((copy.session_id.as_str(), &*bytes), ("s_2", &b"bytes"[..]));
        assert_eq!(copy.name, "clip.bin");

        // Where there are no links, a file of its own.
        let third = dir.path().join("third.bin");
        copy_file(&bin("s_2"), &third).unwrap();
        assert_eq!(std::fs::read(&third).unwrap(), b"bytes");
        assert_eq!(std::fs::metadata(&third).unwrap().nlink(), 1);
    }

    #[tokio::test]
    async fn a_piece_of_an_attachment_ends_with_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let meta = attachment("s_1", "a_1", "n.txt", b"0123456789");
        store.put_attachment(&meta, b"0123456789").await.unwrap();
        for (offset, length, piece) in [
            (0, 4, "0123"),
            (8, 4, "89"),
            (0, u64::MAX, "0123456789"),
            (10, 4, ""),
            (u64::MAX, u64::MAX, ""),
            (3, 0, ""),
        ] {
            let (_, bytes) = store
                .read_attachment("s_1", "a_1", offset, length)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(bytes, piece.as_bytes(), "{offset} {length}");
            // What a store that only reads whole files answers.
            let whole = b"0123456789".to_vec();
            assert_eq!(super::super::piece_of(whole, offset, length), bytes);
        }
        let unknown = store.read_attachment("s_1", "a_2", 0, 4).await.unwrap();
        assert!(unknown.is_none());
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

    // Prevents: a session or an attachment stored under the file name of the
    // switch of the nightly deletion.
    #[test]
    fn no_id_has_the_file_name_of_the_deletion_switch() {
        use crate::nightly::switch::FILE_NAME;

        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        for id in [FILE_NAME, "tool-output-deletion"] {
            let (sidecar, bytes) = store.attachment_paths("s_1", id);
            for path in [store.file_path(id), sidecar, bytes] {
                assert_ne!(path.file_name().unwrap(), FILE_NAME, "{id}");
            }
        }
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

    /// The log's length as stored (every superseded record included) and
    /// every file of the attachment folder, straight from the disk.
    #[tokio::test]
    async fn stored_sizes_stat_the_log_and_the_attachment_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "first")).await.unwrap();
        store.put_meta(&meta("s_1", "renamed")).await.unwrap();
        store
            .put_entry("s_1", &entry("e_1", None, "hello", 0))
            .await
            .unwrap();
        let data = vec![7u8; 4_096];
        store
            .put_attachment(&attachment("s_1", "a_1", "blob.bin", &data), &data)
            .await
            .unwrap();
        store.put_meta(&meta("s_2", "empty")).await.unwrap();

        let log = std::fs::metadata(store.file_path("s_1")).unwrap().len();
        let folder = store.attachments_dir("s_1");
        let sidecar = std::fs::metadata(folder.join(format!("{}.json", encode_session_id("a_1"))))
            .unwrap()
            .len();
        let sizes = store
            .stored_sizes(&["s_1".into(), "s_2".into(), "s_unknown".into()])
            .await
            .unwrap();
        assert_eq!(
            sizes["s_1"],
            StoredSize {
                transcript_bytes: log,
                attachment_bytes: 4_096 + sidecar,
            }
        );
        assert!(sizes["s_2"].transcript_bytes > 0);
        assert_eq!(sizes["s_2"].attachment_bytes, 0);
        assert_eq!(sizes["s_unknown"], StoredSize::default());

        // Superseded records stay on disk until a delete, so they count.
        store.put_meta(&meta("s_1", "renamed again")).await.unwrap();
        let again = store.stored_sizes(&["s_1".into()]).await.unwrap();
        assert!(again["s_1"].transcript_bytes > log);
    }

    /// Entries are read back from the file at their indexed offsets: after
    /// a torn tail is repaired, after a rewrite moves every offset, and
    /// after a fresh replay of the rewritten file.
    #[tokio::test]
    async fn entries_read_back_after_a_repaired_tail_and_a_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .put_entry("s_1", &entry("e_1", None, "one", 0))
            .await
            .unwrap();
        store
            .put_entry("s_1", &entry("e_2", Some("e_1"), "two", 0))
            .await
            .unwrap();
        store
            .put_entry("s_1", &entry("e_1", None, "one, edited", 1))
            .await
            .unwrap();
        // A crash mid-append left half a line; the next append cuts it.
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(br#"{"type":"entry","entry":{"kind""#)
            .unwrap();
        drop(file);
        store
            .put_entry("s_1", &entry("e_3", Some("e_2"), "three", 0))
            .await
            .unwrap();
        store.set_active_leaf("s_1", "e_3").await.unwrap();

        let check = |entries: Vec<SessionEntry>| {
            let mut seen: Vec<(String, u64)> = entries
                .iter()
                .map(|e| (e.id().to_string(), e.revision()))
                .collect();
            seen.sort();
            assert_eq!(
                seen,
                vec![("e_1".into(), 1), ("e_2".into(), 0), ("e_3".into(), 0)]
            );
        };
        check(store.list_entries("s_1").await.unwrap());

        // A snapshot rewrite (dropping the leaf) moves every line.
        store
            .mutate_snapshot("s_1", |s| s.leaf = None)
            .await
            .unwrap();
        check(store.list_entries("s_1").await.unwrap());
        let ids = vec!["e_3".to_string(), "nope".to_string(), "e_1".to_string()];
        let picked = store.get_entries("s_1", &ids).await.unwrap();
        assert_eq!(
            picked.iter().map(SessionEntry::id).collect::<Vec<_>>(),
            vec!["e_3", "e_1"]
        );

        // A fresh store replays the rewritten file into the same index.
        let fresh = FsStore::new(dir.path()).unwrap();
        check(fresh.list_entries("s_1").await.unwrap());
        assert_eq!(
            fresh
                .get_entry("s_1", "e_2")
                .await
                .unwrap()
                .unwrap()
                .parent_id(),
            Some("e_1")
        );
    }

    /// `list_entries` returns entries in id order, whatever order their
    /// latest lines sit in the file.
    #[tokio::test]
    async fn list_entries_is_in_id_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        for (id, revision) in [("e_b", 0), ("e_a", 0), ("e_c", 0), ("e_a", 1)] {
            store
                .put_entry("s_1", &entry(id, None, "text", revision))
                .await
                .unwrap();
        }
        let ids: Vec<String> = store
            .list_entries("s_1")
            .await
            .unwrap()
            .iter()
            .map(|e| e.id().to_string())
            .collect();
        assert_eq!(ids, vec!["e_a", "e_b", "e_c"]);
    }

    /// A rewrite that finds another entry at an indexed offset (the file
    /// was changed outside the store) fails and leaves the file alone,
    /// rather than save one entry's body under another's id.
    #[tokio::test]
    async fn a_rewrite_refuses_a_line_holding_another_entry() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .put_entry("s_1", &entry("e_1", None, "aaa", 0))
            .await
            .unwrap();
        store
            .put_entry("s_1", &entry("e_2", None, "bbb", 0))
            .await
            .unwrap();
        store.set_active_leaf("s_1", "e_2").await.unwrap();
        // Swap the two entry lines: same lengths, so each indexed offset
        // now holds the other entry.
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        let text = std::fs::read_to_string(&path).unwrap();
        let mut lines: Vec<&str> = text.lines().collect();
        lines.swap(1, 2);
        let swapped = lines.join("\n") + "\n";
        assert_eq!(swapped.len(), text.len());
        std::fs::write(&path, &swapped).unwrap();

        assert!(
            store
                .mutate_snapshot("s_1", |s| s.leaf = None)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), swapped);
        assert!(store.get_entry("s_1", "e_1").await.is_err());
    }

    /// The cap set from configuration bounds the cache: sessions past it
    /// are evicted, and the in-use one stays.
    #[tokio::test]
    async fn the_configured_index_cache_cap_evicts() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap().with_index_cache_bytes(1);
        for i in 0..3 {
            let id = format!("s_{i}");
            store.put_meta(&meta(&id, "session")).await.unwrap();
            store
                .put_entry(&id, &entry("e_1", None, "text", 0))
                .await
                .unwrap();
        }
        {
            let cache = store.lock();
            assert_eq!(cache.budget, 1);
            assert_eq!(cache.slots.len(), 1, "only the session in use stays");
            assert!(cache.slots.contains_key("s_2"));
        }
        assert!(store.index_cache_bytes() > 0);
        assert_eq!(store.list_entries("s_0").await.unwrap().len(), 1);
    }

    /// A reload that keeps the cap (another key changed) evicts nothing:
    /// an oversized session the insert path kept stays cached. A real
    /// change still evicts at once.
    #[tokio::test]
    async fn an_unchanged_index_cache_cap_evicts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap().with_index_cache_bytes(1);
        store.put_meta(&meta("s_0", "session")).await.unwrap();
        store
            .put_entry("s_0", &entry("e_1", None, "text", 0))
            .await
            .unwrap();
        assert!(store.lock().slots.contains_key("s_0"));

        store.set_index_cache_bytes(1);
        assert!(
            store.lock().slots.contains_key("s_0"),
            "the same cap must not evict the session in use"
        );

        store.set_index_cache_bytes(2);
        assert!(store.lock().slots.is_empty(), "a new cap evicts now");
    }

    /// A rewrite stores an `append` line without its meta; the cached
    /// summary then reports the new, shorter size, as a fresh replay does,
    /// and a summary a reader already holds keeps its own.
    #[tokio::test]
    async fn a_rewrite_updates_the_size_of_an_appended_entry() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let mut drafted = meta("s_1", "session");
        drafted.draft = Some("d".repeat(10_000));
        store.put_meta(&drafted).await.unwrap();
        store
            .commit_append("s_1", &entry("e_1", None, "text", 0), false)
            .await
            .unwrap();
        let held = store.list_entry_summaries("s_1").await.unwrap();
        let appended = held[0].size;
        assert!(appended > 10_000, "the append line carries the meta");

        store
            .mutate_snapshot("s_1", |s| s.leaf = None)
            .await
            .unwrap();

        let cached = store.list_entry_summaries("s_1").await.unwrap()[0].size;
        let replayed = FsStore::new(dir.path())
            .unwrap()
            .list_entry_summaries("s_1")
            .await
            .unwrap()[0]
            .size;
        assert!(replayed < 1_000, "{replayed}");
        assert_eq!(cached, replayed);
        assert_eq!(held[0].size, appended, "a held summary is not changed");
    }

    /// `session::delete` clears the leaf before the entries. Clearing it
    /// must append, not rewrite: a rewrite copies every live entry into a
    /// temporary file first, so deleting a large session failed (and kept
    /// failing) when the disk was short of that much space. No snapshot
    /// written during a delete may hold an entry.
    #[tokio::test]
    async fn deleting_a_session_never_copies_its_transcript() {
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        let copied = Arc::new(Mutex::new(Vec::<usize>::new()));
        store.after_snapshot_write = Some(Arc::new({
            let copied = Arc::clone(&copied);
            let path = path.clone();
            move |_| {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let entries = text
                    .lines()
                    .filter(|l| l.contains(r#""type":"entry""#) || l.contains(r#""type":"append""#))
                    .count();
                copied.lock().unwrap().push(entries);
            }
        }));
        let store = Arc::new(store);
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .put_entry("s_1", &entry("e_1", None, &"x".repeat(10_000), 0))
            .await
            .unwrap();
        store
            .commit_append("s_1", &entry("e_2", None, &"y".repeat(10_000), 0), false)
            .await
            .unwrap();

        let service = crate::service::SessionService::new(
            store.clone(),
            &crate::config::WorkerConfig::default(),
        );
        let (deleted, _) = service
            .delete(crate::functions::delete::DeleteRequest {
                session_id: "s_1".into(),
            })
            .await
            .unwrap();

        assert!(deleted.deleted);
        assert!(!path.exists());
        let copied = copied.lock().unwrap().clone();
        assert!(!copied.is_empty(), "the delete wrote snapshots");
        assert!(
            copied.iter().all(|n| *n == 0),
            "a snapshot copied the transcript: {copied:?}"
        );
    }

    /// Clearing the leaf appends one record and reads back as no leaf, the
    /// entries untouched; with no leaf to clear it writes nothing, so an
    /// unknown session gets no file.
    #[tokio::test]
    async fn clearing_the_leaf_appends_without_a_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .commit_append("s_1", &entry("e_1", None, "one", 0), false)
            .await
            .unwrap();
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        let before = std::fs::read_to_string(&path).unwrap();

        store.delete_active_leaf("s_1").await.unwrap();

        let after = std::fs::read_to_string(&path).unwrap();
        assert!(after.starts_with(&before), "the file was rewritten");
        assert_eq!(store.lock().rewrites("s_1"), 0);
        assert_eq!(store.get_active_leaf("s_1").await.unwrap(), None);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(fresh.get_active_leaf("s_1").await.unwrap(), None);
        assert_eq!(fresh.list_entries("s_1").await.unwrap().len(), 1);

        store.delete_active_leaf("s_1").await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), after);
        store.delete_active_leaf("s_unknown").await.unwrap();
        assert!(
            !dir.path()
                .join(format!("{}.jsonl", encode_session_id("s_unknown")))
                .exists()
        );
    }

    /// A fork reads the source a chunk at a time and writes each copy to
    /// the new session. With an index cache too small for both, every
    /// write evicted the source and every chunk replayed it (and the
    /// growing copy) from disk again. The fork now pins the source: it is
    /// replayed once.
    #[tokio::test]
    async fn a_fork_replays_its_source_once_under_a_tiny_index_cache() {
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        {
            let store = FsStore::new(dir.path()).unwrap();
            store.put_meta(&meta("s_1", "session")).await.unwrap();
            // About 3 MiB each: every entry is a chunk of its own.
            for id in ["e_1", "e_2", "e_3"] {
                store
                    .commit_append("s_1", &entry(id, None, &"x".repeat(3 << 20), 0), false)
                    .await
                    .unwrap();
            }
        }
        let replays = Arc::new(Mutex::new(HashMap::<String, usize>::new()));
        let mut store = FsStore::new(dir.path()).unwrap().with_index_cache_bytes(1);
        store.after_replay = Some(Arc::new({
            let replays = Arc::clone(&replays);
            move |id: &str| *replays.lock().unwrap().entry(id.to_string()).or_default() += 1
        }));
        let store = Arc::new(store);
        let service = crate::service::SessionService::new(
            store.clone(),
            &crate::config::WorkerConfig::default(),
        );

        let (forked, _) = service
            .fork(crate::functions::fork::ForkRequest {
                session_id: "s_1".into(),
                entry_id: "e_3".into(),
                title: None,
            })
            .await
            .unwrap();

        assert_eq!(forked.meta.message_count, 3);
        let replays = replays.lock().unwrap().clone();
        assert_eq!(replays.get("s_1"), Some(&1), "source replays: {replays:?}");
        assert!(
            replays.get(&forked.session_id).copied().unwrap_or(0) <= 1,
            "copy replays: {replays:?}"
        );
        assert!(store.lock().pinned.is_empty(), "the fork left a pin behind");
        assert_eq!(
            store.list_entries(&forked.session_id).await.unwrap().len(),
            3
        );
    }

    /// Twenty more revisions of `e_1`. The next look then trims the file.
    async fn supersede(store: &FsStore, session_id: &str) {
        for revision in 1..=20 {
            let text = "r".repeat(1_000);
            store
                .put_entry(session_id, &entry("e_1", None, &text, revision))
                .await
                .unwrap();
        }
        store.lock().trim_min_dead = 5_000;
    }

    /// Session `s_1` with a committed entry and one that is not, its file
    /// mostly superseded lines.
    async fn bloat(store: &FsStore) {
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .commit_append("s_1", &entry("e_1", None, "one", 0), false)
            .await
            .unwrap();
        store
            .put_entry("s_1", &entry("e_2", Some("e_1"), "two", 0))
            .await
            .unwrap();
        supersede(store, "s_1").await;
    }

    /// One append that changes nothing a reader sees.
    async fn touch(store: &FsStore) {
        let same = store.get_meta("s_1").await.unwrap().unwrap();
        store.put_meta(&same).await.unwrap();
    }

    async fn trim_finished(store: &FsStore) {
        for _ in 0..6_000 {
            if !store.lock().trimming {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the trim did not finish");
    }

    fn connected() -> Connected {
        std::sync::Arc::new(|| true)
    }

    /// One look of the timer at the folder.
    fn look(store: &FsStore) {
        store.trim_files(&mut HashMap::new(), &connected()).unwrap();
    }

    /// The same on a thread of its own, for a look that is held.
    fn look_aside(store: &FsStore) -> std::thread::JoinHandle<()> {
        let mut same = FsStore::new(store.dir()).unwrap();
        same.cache = store.cache.clone();
        same.after_replay = store.after_replay.clone();
        same.after_look_line = store.after_look_line.clone();
        same.before_trim_swap = store.before_trim_swap.clone();
        std::thread::spawn(move || look(&same))
    }

    #[derive(Debug, PartialEq)]
    struct Readable {
        meta: Option<SessionMeta>,
        leaf: Option<String>,
        entries: Vec<SessionEntry>,
        committed: Vec<String>,
    }

    /// Everything `s_1` reads back as.
    async fn readable(store: &FsStore) -> Readable {
        Readable {
            meta: store.get_meta("s_1").await.unwrap(),
            leaf: store.get_active_leaf("s_1").await.unwrap(),
            entries: store.list_entries("s_1").await.unwrap(),
            committed: store
                .with_loaded("s_1", |s| {
                    s.committed.iter().map(|id| id.to_string()).collect()
                })
                .await
                .unwrap(),
        }
    }

    /// A hook that reports every call `when` picks, and holds the first of
    /// them until the sender is used.
    fn park(
        when: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> (
        ReplayHook,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (parked_tx, parked) = std::sync::mpsc::channel::<()>();
        let (release, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let hook: ReplayHook = std::sync::Arc::new(move |id: &str| {
            if !when(id) {
                return;
            }
            let _ = parked_tx.send(());
            let waiting = release_rx.lock().unwrap().take();
            if let Some(rx) = waiting {
                let _ = rx.recv();
            }
        });
        (hook, parked, release)
    }

    /// Hold the first trim of `store` before its swap.
    fn park_trim(
        store: &mut FsStore,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (hook, parked, release) = park(|_| true);
        store.before_trim_swap = Some(hook);
        (parked, release)
    }

    /// How long a test waits for another thread, on a busy machine.
    const PATIENCE: Duration = Duration::from_secs(60);

    // Prevents: a chat's file growing without end, or a trim changing what
    // reads answer, now or after a restart.
    #[tokio::test]
    async fn a_mostly_dead_file_is_trimmed_and_reads_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        bloat(&store).await;
        let path = store.file_path("s_1");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let before = readable(&store).await;
        let size = std::fs::metadata(&path).unwrap().len();

        touch(&store).await;
        look(&store);

        assert_eq!(store.lock().rewrites("s_1"), 1);
        assert_eq!(readable(&store).await, before);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, before);
        let trimmed = std::fs::metadata(&path).unwrap();
        assert!(trimmed.len() * 3 < size, "{} of {size}", trimmed.len());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(trimmed.permissions().mode() & 0o777, 0o600);
        }
        assert!(!path.with_extension("jsonl.trim").exists());
    }

    // Prevents: chats a search reads side by side pushing each other's index
    // out of the cache, each then read whole again for every chunk of it.
    #[tokio::test]
    async fn a_search_reads_each_file_for_its_index_once() {
        use crate::service::SessionService;
        let dir = tempfile::tempdir().unwrap();
        let written = FsStore::new(dir.path()).unwrap();
        let mut store = FsStore::new(dir.path()).unwrap().with_index_cache_bytes(0);
        // A chunk holds one entry of this size.
        let text = "walrus ".repeat(store.entry_read_chunk_bytes() as usize / 7 * 2 / 3);
        let ids = ["s_1", "s_2", "s_3", "s_4"];
        for id in ids {
            written.put_meta(&meta(id, "session")).await.unwrap();
            for name in ["e_1", "e_2"] {
                let entry = entry(name, None, &text, 0);
                written.put_entry(id, &entry).await.unwrap();
            }
        }
        let replays = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = replays.clone();
        store.after_replay = Some(std::sync::Arc::new(move |_: &str| {
            counter.fetch_add(1, Ordering::SeqCst);
        }));

        let config = crate::config::WorkerConfig::default();
        let service = SessionService::new(std::sync::Arc::new(store), &config);
        let request = serde_json::from_value(serde_json::json!({ "query": "walrus" })).unwrap();
        let found = service.search(request).await.unwrap();

        assert_eq!(found.results.len(), ids.len());
        assert_eq!(replays.load(Ordering::SeqCst), ids.len());
    }

    /// A store that has only just opened the folder, with the floor of these
    /// tests, and the ids of the files a look reads.
    fn reopened(dir: &Path) -> (FsStore, std::sync::Arc<Mutex<Vec<String>>>) {
        let mut store = FsStore::new(dir).unwrap();
        store.lock().trim_min_dead = 5_000;
        let replays = std::sync::Arc::new(Mutex::new(Vec::new()));
        let seen = replays.clone();
        store.after_replay = Some(std::sync::Arc::new(move |id: &str| {
            seen.lock().unwrap().push(id.to_string());
        }));
        (store, replays)
    }

    // Prevents: a finished sub-agent's file, which nobody writes to or opens
    // again, keeping its superseded lines for good.
    #[tokio::test]
    async fn a_mostly_dead_file_nobody_opens_is_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        bloat(&store).await;
        let path = store.file_path("s_1");
        let before = readable(&store).await;
        let size = std::fs::metadata(&path).unwrap().len();

        let (restarted, _) = reopened(dir.path());
        look(&restarted);

        assert_eq!(restarted.lock().rewrites("s_1"), 1);
        assert!(restarted.lock().slots.is_empty(), "a look caches nothing");
        assert!(std::fs::metadata(&path).unwrap().len() * 3 < size);
        assert_eq!(readable(&restarted).await, before);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, before);
    }

    // Prevents: a read of a chat writing to the folder, or an append doing
    // more than its line.
    #[tokio::test]
    async fn reads_write_nothing_and_an_append_only_its_line() {
        let dir = tempfile::tempdir().unwrap();
        bloat(&FsStore::new(dir.path()).unwrap()).await;
        let files = || {
            let mut files: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|dent| dent.unwrap().path())
                .filter(|path| path.is_file())
                .map(|path| {
                    let written = std::fs::metadata(&path).unwrap().modified().unwrap();
                    (std::fs::read(&path).unwrap(), written, path)
                })
                .collect();
            files.sort();
            files
        };
        let before = files();
        assert_eq!(before.len(), 1);

        let (store, _) = reopened(dir.path());
        for _ in 0..2 {
            store.list_metas().await.unwrap();
            readable(&store).await;
            store.get_entry("s_1", "e_1").await.unwrap().unwrap();
        }
        // Long enough for a write on another thread.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(files(), before);

        touch(&store).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let after = files();
        assert_eq!(after.len(), 1);
        let line = after[0].0.strip_prefix(&before[0].0[..]).unwrap();
        assert_eq!(line.iter().filter(|byte| **byte == b'\n').count(), 1);
    }

    // Prevents: a look reading every large chat again, for as long as the
    // worker runs, or missing one that grew.
    #[tokio::test]
    async fn a_look_reads_a_file_again_only_when_its_length_changed() {
        let dir = tempfile::tempdir().unwrap();
        let writer = FsStore::new(dir.path()).unwrap();
        // Large, small, and large but in the cache of the store that looks.
        for (id, text) in [("s_big", "b"), ("s_small", "s"), ("s_open", "o")] {
            writer.put_meta(&meta(id, "live")).await.unwrap();
            let text = text.repeat(if id == "s_small" { 10 } else { 10_000 });
            for name in ["e_0", "e_1"] {
                let entry = entry(name, None, &text, 0);
                writer.put_entry(id, &entry).await.unwrap();
            }
        }
        let (store, replays) = reopened(dir.path());
        store.list_entries("s_open").await.unwrap();
        replays.lock().unwrap().clear();
        let read = |seen: &mut HashMap<PathBuf, u64>| {
            store.trim_files(seen, &connected()).unwrap();
            std::mem::take(&mut *replays.lock().unwrap())
        };

        let mut seen = HashMap::new();
        assert_eq!(read(&mut seen), ["s_big"]);
        assert_eq!(seen.len(), 2);
        assert!(read(&mut seen).is_empty(), "nothing changed");
        assert_eq!(seen.len(), 2);

        supersede(&writer, "s_big").await;
        assert_eq!(read(&mut seen), ["s_big"]);
        assert_eq!(store.lock().rewrites("s_big"), 1);
        // The new file is another one: it is read once.
        assert_eq!(read(&mut seen), ["s_big"]);
        assert!(read(&mut seen).is_empty(), "nothing changed since the trim");
        let gone: Connected = std::sync::Arc::new(|| false);
        store.trim_files(&mut seen, &gone).unwrap();
        assert!(read(&mut seen).is_empty(), "a look that ended early forgot");

        std::fs::remove_file(store.file_path("s_big")).unwrap();
        assert!(read(&mut seen).is_empty());
        assert_eq!(seen.len(), 1, "a deleted file is forgotten");
        assert_eq!(store.lock().rewrites("s_open"), 0);
    }

    // Prevents: a file whose cached index lacks a line of another store being
    // passed over for good once nobody writes to it.
    #[tokio::test]
    async fn a_file_is_looked_at_again_once_its_whole_index_is_known() {
        for written_since in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let other = FsStore::new(dir.path()).unwrap();
            bloat(&other).await;
            let (store, _) = reopened(dir.path());
            store.list_entries("s_1").await.unwrap();
            let late = entry("e_late", None, "late", 0);
            other.put_entry("s_1", &late).await.unwrap();
            if written_since {
                touch(&store).await;
            }

            let mut seen = HashMap::new();
            store.trim_files(&mut seen, &connected()).unwrap();
            assert_eq!(store.lock().rewrites("s_1"), 0);
            store.set_index_cache_bytes(0);
            store.trim_files(&mut seen, &connected()).unwrap();
            assert_eq!(store.lock().rewrites("s_1"), 1);
            assert!(store.get_entry("s_1", "e_late").await.unwrap().is_some());
        }
    }

    // Prevents: one chat that cannot be read keeping all others from a trim.
    #[tokio::test]
    async fn an_unreadable_file_does_not_end_the_look() {
        let dir = tempfile::tempdir().unwrap();
        bloat(&FsStore::new(dir.path()).unwrap()).await;
        let (store, _) = reopened(dir.path());
        // Folders: nobody can read one as a file. More than one, as a listing
        // has no order.
        for name in ["a.jsonl", "z.jsonl", "%ZZ.jsonl"] {
            let path = dir.path().join(name);
            std::fs::create_dir(&path).unwrap();
        }
        store.lock().trim_min_dead = 1;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 1);
    }

    // Prevents: a stop of the worker, or a change of folder, waiting for all
    // that a look still has to read.
    #[tokio::test]
    async fn a_look_ends_when_its_store_is_retired() {
        let dir = tempfile::tempdir().unwrap();
        let writer = FsStore::new(dir.path()).unwrap();
        bloat(&writer).await;
        std::fs::copy(writer.file_path("s_1"), writer.file_path("s_2")).unwrap();
        let (mut store, _) = reopened(dir.path());
        let replays = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let retired = store.lock().retired.clone();
        store.after_replay = Some(std::sync::Arc::new({
            let replays = replays.clone();
            move |_: &str| {
                replays.fetch_add(1, Ordering::SeqCst);
                retired.store(true, Ordering::SeqCst);
            }
        }));

        let mut seen = HashMap::new();
        store.trim_files(&mut seen, &connected()).unwrap();
        assert_eq!(replays.load(Ordering::SeqCst), 1, "the other file was read");
        for id in ["s_1", "s_2"] {
            assert_eq!(store.lock().rewrites(id), 0);
        }
        // The folder can come back into use: neither file counts as looked at.
        assert!(seen.is_empty());
    }

    // Prevents: a chat that changed while a look read its file being replaced
    // by what the look had read.
    #[tokio::test]
    async fn a_change_while_a_look_reads_the_file_is_kept() {
        for (deleted, evicted) in [(false, false), (false, true), (true, false), (true, true)] {
            let dir = tempfile::tempdir().unwrap();
            bloat(&FsStore::new(dir.path()).unwrap()).await;
            let (mut store, _) = reopened(dir.path());
            let (hook, replayed, go_on) = park(|_| true);
            store.after_replay = Some(hook);
            let looking = look_aside(&store);
            replayed.recv_timeout(PATIENCE).unwrap();

            // On the same cache, without the hook.
            let mut same = FsStore::new(dir.path()).unwrap();
            same.cache = store.cache.clone();
            if deleted {
                same.delete_active_leaf("s_1").await.unwrap();
                same.delete_entries("s_1").await.unwrap();
            }
            let new = entry("e_new", None, "new", 0);
            same.commit_append("s_1", &new, false).await.unwrap();
            let changed = readable(&same).await;
            let rewrites = same.lock().rewrites("s_1");
            if evicted {
                same.set_index_cache_bytes(0);
                assert!(same.lock().slots.is_empty());
            }
            go_on.send(()).unwrap();
            looking.join().unwrap();

            // An index that was read before the change is not used.
            let trims = same.lock().rewrites("s_1") - rewrites;
            assert_eq!(trims, u64::from(!deleted && !evicted));
            assert!(same.lock().trim_after.is_empty(), "no failed trim");
            assert_eq!(readable(&same).await, changed);
            let fresh = FsStore::new(dir.path()).unwrap();
            assert_eq!(readable(&fresh).await, changed);
            let tmp = same.file_path("s_1").with_extension("jsonl.trim");
            assert!(!tmp.exists());

            look(&same);
            assert_eq!(readable(&same).await, changed);
        }
    }

    // Prevents: a message lost in a trim, as the look read the first half of
    // its line, then the rest as a line of its own.
    #[tokio::test]
    async fn a_line_that_a_look_reads_half_written_is_kept() {
        // Half a record, and a whole one that only lacks its newline.
        for missing in [40, 1] {
            let dir = tempfile::tempdir().unwrap();
            bloat(&FsStore::new(dir.path()).unwrap()).await;
            let (mut store, _) = reopened(dir.path());
            let path = store.file_path("s_1");
            let lines = std::fs::read(&path).unwrap();
            let last = lines.iter().filter(|byte| **byte == b'\n').count();
            let record = Record::Append {
                entry: entry("e_late", Some("e_2"), "late", 0),
                meta: meta("s_1", "session"),
            };
            let line = serde_json::to_string(&record).unwrap() + "\n";
            let read = std::sync::atomic::AtomicUsize::new(0);
            store.after_look_line = Some(std::sync::Arc::new({
                let (path, line) = (path.clone(), line.clone());
                move |_: &str| {
                    let (half, rest) = line.split_at(line.len() - missing);
                    // The look has read the last line there is, then half of
                    // the next one.
                    let part = match read.fetch_add(1, Ordering::SeqCst) + 1 {
                        n if n == last => half,
                        n if n == last + 1 => rest,
                        _ => return,
                    };
                    let file = std::fs::OpenOptions::new().append(true).open(&path);
                    file.unwrap().write_all(part.as_bytes()).unwrap();
                }
            }));
            look(&store);

            assert_eq!(store.lock().rewrites("s_1"), 1);
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.ends_with(&line), "missing {missing}: the line is gone");
            let after = readable(&store).await;
            assert_eq!(after.leaf.as_deref(), Some("e_late"));
            assert_eq!(after.entries.len(), 3);
        }
    }

    // Prevents: a worker left behind by its engine rewriting the files of the
    // worker that took over the folder.
    #[tokio::test]
    async fn a_store_without_an_engine_trims_nothing() {
        let dir = tempfile::tempdir().unwrap();
        bloat(&FsStore::new(dir.path()).unwrap()).await;
        let (mut store, replays) = reopened(dir.path());
        let path = store.file_path("s_1");
        let bytes = std::fs::read(&path).unwrap();
        // The engine is back once somebody saw that it was lost.
        let lost = std::sync::Arc::new(AtomicBool::new(true));
        let connected: Connected = {
            let lost = lost.clone();
            std::sync::Arc::new(move || !lost.swap(false, Ordering::SeqCst))
        };

        let mut seen = HashMap::new();
        store.trim_files(&mut seen, &connected).unwrap();
        assert!(replays.lock().unwrap().is_empty(), "nothing is read");

        store.before_trim_swap = Some(std::sync::Arc::new({
            let lost = lost.clone();
            move |_: &str| lost.store(true, Ordering::SeqCst)
        }));
        store.trim_files(&mut seen, &connected).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(!path.with_extension("jsonl.trim").exists());

        store.before_trim_swap = None;
        store.trim_files(&mut seen, &connected).unwrap();
        assert_eq!(store.lock().rewrites("s_1"), 1);
    }

    // Prevents: a stop waiting for the rest of one very large file.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_look_stops_in_the_middle_of_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = reopened(dir.path());
        store.lock().trim_min_dead = 0;
        // A pipe is a file whose end does not come while a writer has it open.
        let path = store.file_path("s_1");
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        let looking = look_aside(&store);
        let mut pipe = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        pipe.write_all(b"\n").unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!looking.is_finished());

        store.retire();
        // Wakes the reader where it waits for a line; it may be gone already.
        let _ = pipe.write_all(b"\n");
        for _ in 0..6_000 {
            if looking.is_finished() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(looking.is_finished(), "the look reads on");
        drop(pipe);
    }

    // Prevents: a second look at the folder beside one that takes longer than
    // the time between two.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_timer_waits_for_a_look_to_end() {
        let dir = tempfile::tempdir().unwrap();
        bloat(&FsStore::new(dir.path()).unwrap()).await;
        let state = crate::configuration::tests::fs_state(dir.path());
        let (mut store, _) = reopened(dir.path());
        let (hook, replayed, go_on) = park(|_| true);
        store.after_replay = Some(hook);
        let store = std::sync::Arc::new(store);
        state.runtime.write().await.fs_store = Some(store.clone());

        let between = Duration::from_millis(1);
        let timer = tokio::spawn(crate::trim_timer::look_every(
            state,
            connected(),
            between,
            between,
        ));
        replayed.recv_timeout(PATIENCE).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(replayed.try_recv().is_err(), "a second look began");

        go_on.send(()).unwrap();
        for _ in 0..6_000 {
            if store.lock().rewrites("s_1") == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(store.lock().rewrites("s_1"), 1);
        timer.abort();
    }

    // Prevents: a line written while a trim runs being lost, or having to
    // wait for the trim.
    #[tokio::test]
    async fn appends_during_a_trim_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        let (parked, release) = park_trim(&mut store);
        bloat(&store).await;
        touch(&store).await;
        look_aside(&store);
        parked.recv_timeout(PATIENCE).unwrap();

        store
            .commit_append("s_1", &entry("e_3", None, "three", 0), false)
            .await
            .unwrap();
        store
            .put_entry("s_1", &entry("e_2", Some("e_1"), "two, edited", 1))
            .await
            .unwrap();
        let during = readable(&store).await;
        assert_eq!(during.entries.len(), 3);
        assert_eq!(store.lock().rewrites("s_1"), 0, "the trim still waits");

        release.send(()).unwrap();
        trim_finished(&store).await;
        assert_eq!(store.lock().rewrites("s_1"), 1);
        assert_eq!(readable(&store).await, during);

        store
            .put_entry("s_1", &entry("e_4", Some("e_3"), "four", 0))
            .await
            .unwrap();
        let after = readable(&store).await;
        assert_eq!(after.entries.len(), 4);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, after);
    }

    // Prevents: a trim that cannot finish damaging the file, or every later
    // append starting it again.
    #[tokio::test]
    async fn a_trim_that_cannot_finish_changes_nothing() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        let path = store.file_path("s_1");
        let trims = Arc::new(AtomicUsize::new(0));
        store.before_trim_swap = Some(Arc::new({
            let trims = Arc::clone(&trims);
            let tmp = path.with_extension("jsonl.trim");
            move |_: &str| {
                trims.fetch_add(1, Ordering::SeqCst);
                std::fs::remove_file(&tmp).unwrap();
            }
        }));
        bloat(&store).await;
        let before = readable(&store).await;
        let bytes = std::fs::read(&path).unwrap();

        touch(&store).await;
        look(&store);
        touch(&store).await;
        look(&store);

        assert_eq!(trims.load(Ordering::SeqCst), 1);
        assert_eq!(store.lock().rewrites("s_1"), 0);
        assert!(std::fs::read(&path).unwrap().starts_with(&bytes));
        assert_eq!(readable(&store).await, before);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, before);
    }

    // Prevents: half a line left by a failed append during a trim breaking
    // the new file, or the append after it.
    #[tokio::test]
    async fn a_torn_last_line_survives_a_trim() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        let path = store.file_path("s_1");
        store.before_trim_swap = Some(std::sync::Arc::new(move |_: &str| {
            std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap()
                .write_all(br#"{"type":"entry","entry":{"kind""#)
                .unwrap();
        }));
        bloat(&store).await;
        let before = readable(&store).await;
        touch(&store).await;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 1);
        assert_eq!(readable(&store).await, before);

        store
            .put_entry("s_1", &entry("e_3", Some("e_2"), "three", 0))
            .await
            .unwrap();
        let after = readable(&store).await;
        assert_eq!(after.entries.len(), 3);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, after);
    }

    // Prevents: a trim bringing a deleted session back, over a new one with
    // the same id.
    #[tokio::test]
    async fn a_delete_during_a_trim_wins() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        let (parked, release) = park_trim(&mut store);
        bloat(&store).await;
        touch(&store).await;
        look_aside(&store);
        parked.recv_timeout(PATIENCE).unwrap();

        // The service's delete order.
        store.delete_active_leaf("s_1").await.unwrap();
        store.delete_entries("s_1").await.unwrap();
        store.delete_meta("s_1").await.unwrap();
        let path = store.file_path("s_1");
        assert!(!path.exists());
        store.put_meta(&meta("s_1", "again")).await.unwrap();
        store
            .commit_append("s_1", &entry("e_new", None, "new", 0), false)
            .await
            .unwrap();
        let again = readable(&store).await;
        assert_eq!(again.entries.len(), 1);
        release.send(()).unwrap();
        trim_finished(&store).await;

        assert!(!path.with_extension("jsonl.trim").exists());
        assert_eq!(readable(&store).await, again);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, again);
    }

    // Prevents: a session evicted during a trim being read at the offsets of
    // the old file, which a replay that began before the swap still has.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_eviction_during_a_trim_reads_the_new_file() {
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        seed_session_file(dir.path(), "s_2", "other", 10);
        let mut store = FsStore::new(dir.path()).unwrap();
        let (parked, release) = park_trim(&mut store);
        let hold = Arc::new(AtomicBool::new(false));
        let (hook, replayed, publish) = park({
            let hold = Arc::clone(&hold);
            move |id| id == "s_1" && hold.load(Ordering::SeqCst)
        });
        store.after_replay = Some(hook);
        let store = Arc::new(store);
        bloat(&store).await;
        let before = readable(&store).await;
        touch(&store).await;
        look_aside(&store);
        parked.recv_timeout(PATIENCE).unwrap();

        store.lock().budget = 0;
        store.list_entries("s_2").await.unwrap();
        assert!(!store.lock().slots.contains_key("s_1"), "s_1 was evicted");
        hold.store(true, Ordering::SeqCst);
        let reader = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.list_entries("s_1").await }
        });
        // The reader has replayed the old file; now the new one replaces it.
        replayed.recv_timeout(PATIENCE).unwrap();
        release.send(()).unwrap();
        trim_finished(&store).await;
        assert_eq!(store.lock().rewrites("s_1"), 1);
        publish.send(()).unwrap();

        assert_eq!(reader.await.unwrap().unwrap(), before.entries);
        assert_eq!(readable(&store).await, before);
    }

    // Prevents: a store that was replaced still renaming its copy over a
    // file the new store has indexed.
    #[tokio::test]
    async fn a_retired_store_trims_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        let (parked, release) = park_trim(&mut store);
        bloat(&store).await;
        let before = readable(&store).await;
        let path = store.file_path("s_1");
        let bytes = std::fs::read(&path).unwrap();
        touch(&store).await;
        look_aside(&store);
        parked.recv_timeout(PATIENCE).unwrap();

        store.retire();
        release.send(()).unwrap();
        trim_finished(&store).await;
        touch(&store).await;
        look(&store);

        assert!(parked.try_recv().is_err(), "a retired store started a trim");
        assert_eq!(store.lock().rewrites("s_1"), 0);
        assert!(std::fs::read(&path).unwrap().starts_with(&bytes));
        assert!(!path.with_extension("jsonl.trim").exists());
        assert_eq!(readable(&store).await, before);
    }

    // Prevents: one store renaming the unfinished copy of another store on
    // the same folder over the chat.
    #[cfg(unix)]
    #[tokio::test]
    async fn two_stores_on_one_folder_never_swap_each_others_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = FsStore::new(dir.path()).unwrap();
        let (first_parked, release_first) = park_trim(&mut first);
        bloat(&first).await;
        let before = readable(&first).await;
        touch(&first).await;
        look_aside(&first);
        first_parked.recv_timeout(PATIENCE).unwrap();

        let mut second = FsStore::new(dir.path()).unwrap();
        let (second_parked, release_second) = park_trim(&mut second);
        second.lock().trim_min_dead = 5_000;
        touch(&second).await;
        look_aside(&second);
        second_parked.recv_timeout(PATIENCE).unwrap();

        // With `s_1` cached, the second store's line would stop it earlier.
        first.set_index_cache_bytes(0);
        release_first.send(()).unwrap();
        trim_finished(&first).await;
        assert_eq!(first.lock().rewrites("s_1"), 0);
        let tmp = first.file_path("s_1").with_extension("jsonl.trim");
        assert!(tmp.exists(), "the second store's copy was removed");

        release_second.send(()).unwrap();
        trim_finished(&second).await;
        assert_eq!(second.lock().rewrites("s_1"), 1);
        assert_eq!(readable(&second).await, before);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, before);
    }

    // Prevents: a retired store whose trim was still queued replacing the
    // copy of the next store with an empty file, which that one then renames.
    #[tokio::test]
    async fn a_retired_store_leaves_the_trim_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        bloat(&store).await;
        let path = store.file_path("s_1");
        let tmp = path.with_extension("jsonl.trim");
        let bytes = std::fs::read(&path).unwrap();
        store.retire();

        for other in [Some("the next store's copy"), None] {
            let _ = std::fs::remove_file(&tmp);
            if let Some(copy) = other {
                std::fs::write(&tmp, copy).unwrap();
            }
            let session = store.lock().session("s_1").clone();
            let retired = store.lock().retired.clone();
            let queued = Trim {
                session_id: "s_1".into(),
                path: path.clone(),
                tmp: tmp.clone(),
                end: bytes.len() as u64,
                rewrites: 0,
                session,
                retired,
                connected: connected(),
                own: None,
                before_swap: None,
            };
            queued.run(&std::sync::Arc::downgrade(&store.cache));
            assert_eq!(std::fs::read_to_string(&tmp).ok().as_deref(), other);
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    // Prevents: a trim dropping a line that another store on the same folder
    // wrote after this one replayed the file.
    #[tokio::test]
    async fn a_late_write_of_another_store_outlives_the_trims() {
        let dir = tempfile::tempdir().unwrap();
        let old = FsStore::new(dir.path()).unwrap();
        bloat(&old).await;
        old.retire();
        let mut store = FsStore::new(dir.path()).unwrap();
        let (parked, release) = park_trim(&mut store);
        store.list_entries("s_1").await.unwrap();

        // Before the append that makes a trim worth it.
        old.put_entry("s_1", &entry("e_late", None, "late", 0))
            .await
            .unwrap();
        supersede(&store, "s_1").await;
        touch(&store).await;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 0);

        // A new replay reads that line, so a trim starts; now one arrives
        // before its swap.
        store.set_index_cache_bytes(0);
        touch(&store).await;
        look_aside(&store);
        parked.recv_timeout(PATIENCE).unwrap();
        old.put_entry("s_1", &entry("e_later", None, "later", 0))
            .await
            .unwrap();
        release.send(()).unwrap();
        trim_finished(&store).await;
        assert_eq!(store.lock().rewrites("s_1"), 0);

        // Read again, the file is trimmed with both lines in it.
        store.set_index_cache_bytes(1);
        touch(&store).await;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 1);
        let fresh = FsStore::new(dir.path()).unwrap();
        for id in ["e_late", "e_later"] {
            assert!(fresh.get_entry("s_1", id).await.unwrap().is_some(), "{id}");
        }
        assert_eq!(readable(&fresh).await, readable(&store).await);
    }

    // Prevents: a line written into a file that a trim of another store on the
    // same folder has just replaced, and reported as stored.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_trim_waits_for_a_line_another_store_is_writing() {
        for cached in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let link = dir.path().join("same");
            std::os::unix::fs::symlink(dir.path(), &link).unwrap();
            let mut store = FsStore::open(dir.path()).unwrap();
            let (parked, release) = park_trim(&mut store);
            bloat(&store).await;
            touch(&store).await;
            look_aside(&store);
            parked.recv_timeout(PATIENCE).unwrap();
            if !cached {
                store.set_index_cache_bytes(0);
            }

            let mut old = FsStore::open(&link).unwrap();
            let (hook, opened, write) = park(|_| true);
            old.before_append_write = Some(hook);
            let late = tokio::spawn(async move {
                old.put_entry("s_1", &entry("e_late", None, "late", 0))
                    .await
            });
            opened.recv_timeout(PATIENCE).unwrap();
            release.send(()).unwrap();
            // Long enough for a trim that does not wait. The append holds the
            // cache lock, so only the file can be asked.
            let path = store.file_path("s_1");
            let size = std::fs::metadata(&path).unwrap().len();
            for _ in 0..100 {
                if std::fs::metadata(&path).unwrap().len() != size {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            write.send(()).unwrap();
            late.await.unwrap().unwrap();
            trim_finished(&store).await;

            assert_eq!(store.lock().rewrites("s_1"), 1);
            let fresh = FsStore::new(dir.path()).unwrap();
            let late = fresh.get_entry("s_1", "e_late").await.unwrap();
            assert!(late.is_some(), "cached: {cached}");
        }
    }

    // Prevents: a request that an adapter change overlaps failing, or dropping
    // lines, as the next store on the folder has written or trimmed meanwhile.
    #[cfg(unix)]
    #[tokio::test]
    async fn stores_opened_on_one_folder_share_their_index() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("same");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let old = FsStore::open(&link).unwrap();
        bloat(&old).await;
        let before = readable(&old).await;
        old.retire();
        let store = FsStore::open(dir.path()).unwrap();
        assert!(store.shares_folder_with(&old));

        // The next store moves every line, and the old one still finds them.
        touch(&store).await;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 1);
        assert_eq!(readable(&old).await, before);

        // A rewrite by the old store keeps what the next one wrote.
        store
            .put_entry("s_1", &entry("e_late", None, "late", 0))
            .await
            .unwrap();
        old.mutate_snapshot("s_1", |s| s.leaf = None).await.unwrap();
        let fresh = FsStore::new(dir.path()).unwrap();
        assert!(fresh.get_entry("s_1", "e_late").await.unwrap().is_some());
        assert_eq!(readable(&fresh).await, readable(&store).await);

        let elsewhere = tempfile::tempdir().unwrap();
        let other = FsStore::open(elsewhere.path()).unwrap();
        assert!(!other.shares_folder_with(&store));
    }

    // Prevents: a trim making a chat readable for others, as the new file would
    // get the group of the folder or of the worker.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_trim_keeps_who_may_read_the_file() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        bloat(&store).await;
        let path = store.file_path("s_1");
        // Another group of whoever runs this. Where there is none it may use,
        // only the mode is tried.
        let own = std::fs::metadata(&path).unwrap().gid();
        let groups = std::process::Command::new("id").arg("-G").output().unwrap();
        let groups = String::from_utf8(groups.stdout).unwrap();
        let other = groups
            .split_whitespace()
            .filter_map(|group| group.parse::<u32>().ok())
            .filter(|group| *group != own)
            .find(|group| std::os::unix::fs::chown(&path, None, Some(*group)).is_ok());
        println!("the file's group: {own}, changed to {other:?}");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let access = || {
            let file = std::fs::metadata(&path).unwrap();
            (file.uid(), file.gid(), file.mode())
        };
        let before = access();

        touch(&store).await;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 1);
        assert_eq!(access(), before);
    }

    // Prevents: a delete that stops halfway dropping a field of the metadata
    // that a newer version wrote, or one that fails as the file is gone.
    #[tokio::test]
    async fn deleting_the_entries_keeps_the_meta_line_where_it_can() {
        for gone in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let newer = meta("s_1", "newer");
            let mut line = serde_json::to_value(Record::Meta {
                meta: newer.clone(),
            })
            .unwrap();
            line["meta"]["later_field"] = "kept".into();
            std::fs::write(dir.path().join("s_1.jsonl"), format!("{line}\n")).unwrap();
            let store = FsStore::new(dir.path()).unwrap();
            store
                .put_entry("s_1", &entry("e_1", None, "one", 0))
                .await
                .unwrap();
            let path = store.file_path("s_1");
            if gone {
                std::fs::remove_file(&path).unwrap();
            }

            store.delete_entries("s_1").await.unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(text.contains(r#""later_field":"kept""#), !gone, "{text}");
            let fresh = FsStore::new(dir.path()).unwrap();
            assert_eq!(fresh.get_meta("s_1").await.unwrap(), Some(newer));
            assert!(fresh.list_entries("s_1").await.unwrap().is_empty());
        }
    }

    // Prevents: a start leaving what a crash left of a trim or a cut on disk,
    // or taking the copy of a store that is still at work.
    #[tokio::test]
    async fn the_first_store_on_a_folder_removes_leftover_copies() {
        for name in ["s_1.jsonl.trim", "s_1.jsonl.cut"] {
            let dir = tempfile::tempdir().unwrap();
            let leftover = dir.path().join(name);
            std::fs::write(&leftover, "left behind").unwrap();
            seed_session_file(dir.path(), "s_1", "kept", 1);

            let first = FsStore::open(dir.path()).unwrap();
            assert!(!leftover.exists(), "{name}");
            assert_eq!(first.list_entries("s_1").await.unwrap().len(), 1);

            std::fs::write(&leftover, "in use").unwrap();
            let second = FsStore::open(dir.path()).unwrap();
            assert!(leftover.exists(), "{name}");

            drop((first, second));
            let _next = FsStore::open(dir.path()).unwrap();
            assert!(!leftover.exists(), "{name}");
        }
    }

    // Prevents: clearing what a crash left of a trim taking an upload in parts
    // with it, which goes on after a restart.
    #[tokio::test]
    async fn an_upload_outlives_the_clearing_of_leftover_copies() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::open(dir.path()).unwrap();
        let upload = StagedUpload {
            upload_id: "u_1".into(),
            session_id: "s_1".into(),
            attachment_id: "a_1".into(),
            name: "clip.bin".into(),
            asked_name: "clip.bin".into(),
            client_key: None,
            mime: "application/octet-stream".into(),
            size: 10,
            received: 0,
            touched_at: 1,
            finished: false,
        };
        store.create_upload(&upload).await.unwrap();
        let first = b"01234".to_vec();
        store
            .append_upload("s_1", "u_1", 0, first, 2)
            .await
            .unwrap();
        let leftover = dir.path().join("s_1.jsonl.trim");
        std::fs::write(&leftover, "left behind").unwrap();
        drop(store);

        let next = FsStore::open(dir.path()).unwrap();
        assert!(!leftover.exists());
        let open = next.list_uploads(Some("s_1")).await.unwrap();
        assert_eq!((open.len(), open[0].received), (1, 5));
        let rest = b"56789".to_vec();
        next.append_upload("s_1", "u_1", 5, rest, 3).await.unwrap();
        next.finish_upload("s_1", "u_1", None, 4).await.unwrap();
        let (_, bytes) = next.get_attachment("s_1", "a_1").await.unwrap().unwrap();
        assert_eq!(bytes, b"0123456789");
    }

    // Prevents: what a crash left of a trim being listed, blocking the next
    // trim, ending up in the chat or outliving it.
    #[tokio::test]
    async fn a_leftover_trim_file_is_replaced_or_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let tmp = store.file_path("s_1").with_extension("jsonl.trim");
        std::fs::write(&tmp, "left behind\n".repeat(1_000)).unwrap();
        bloat(&store).await;
        assert_eq!(store.list_metas().await.unwrap().len(), 1);
        let before = readable(&store).await;

        touch(&store).await;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 1);
        assert!(!tmp.exists());
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, before);

        std::fs::write(&tmp, "left behind").unwrap();
        store.delete_active_leaf("s_1").await.unwrap();
        store.delete_entries("s_1").await.unwrap();
        assert!(!tmp.exists());
        std::fs::write(&tmp, "left behind").unwrap();
        store.delete_meta("s_1").await.unwrap();
        assert!(!tmp.exists());
    }

    // Prevents: a trim marking an append committed that the old three-write
    // path left unfinished, so its retry would not count the message.
    #[tokio::test]
    async fn a_trim_keeps_a_half_done_append_half_done() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        let first = entry("e_1", None, "one", 0);
        store.put_entry("s_1", &first).await.unwrap();
        store.set_active_leaf("s_1", "e_1").await.unwrap();
        supersede(&store, "s_1").await;
        store
            .put_entry("s_1", &entry("e_1", None, "last", 21))
            .await
            .unwrap();
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 1);

        let fresh = FsStore::new(dir.path()).unwrap();
        let retried = fresh.commit_append("s_1", &first, false).await.unwrap();
        assert!(retried.committed);
        assert_eq!(retried.entry.revision(), 21);
        assert_eq!(retried.meta.message_count, 1);
    }

    // Prevents: rewriting files for little gain, over and over.
    #[tokio::test]
    async fn a_small_or_live_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        // Mostly dead, but far below the floor.
        bloat(&store).await;
        store.lock().trim_min_dead = TRIM_MIN_DEAD;
        touch(&store).await;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 0);

        // Just trimmed: what the new file holds besides entries and meta is
        // no reason for another trim.
        store.lock().trim_min_dead = 5_000;
        touch(&store).await;
        look(&store);
        assert_eq!(store.lock().rewrites("s_1"), 1);
        store.lock().trim_min_dead = 1;
        for _ in 0..2 {
            touch(&store).await;
            look(&store);
        }
        assert_eq!(store.lock().rewrites("s_1"), 1);

        // Past the floor, but mostly live.
        store.put_meta(&meta("s_live", "live")).await.unwrap();
        for id in ["e_1", "e_2", "e_3"] {
            store
                .put_entry("s_live", &entry(id, None, "text", 0))
                .await
                .unwrap();
        }
        look(&store);
        assert_eq!(store.lock().rewrites("s_live"), 0);
    }

    // Prevents: a trim dropping a record or a field another version wrote.
    #[tokio::test]
    async fn a_trim_drops_nothing_this_version_cannot_read() {
        let dir = tempfile::tempdir().unwrap();
        // `s_1` holds a record of an unknown type; `s_2` a field this
        // version does not know in an `append` line, a torn line with the
        // next record glued to it, and a torn last line.
        seed_session_file(dir.path(), "s_1", "newer", 1);
        seed_session_file(dir.path(), "s_2", "torn", 1);
        let append = |session_id: &str, text: &str| {
            let path = dir.path().join(format!("{session_id}.jsonl"));
            let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            file.write_all(text.as_bytes()).unwrap();
        };
        let unknown = r#"{"type":"label","label":"kept"}"#;
        append("s_1", &format!("{unknown}\n"));
        let mut newer = serde_json::to_value(Record::Append {
            entry: entry("e_new", None, "new", 0),
            meta: meta("s_2", "torn"),
        })
        .unwrap();
        newer["entry"]["later_field"] = "kept".into();
        append(
            "s_2",
            &format!("{newer}\n{{\"type\":\"ent{newer}\n{{\"type\":\"ent"),
        );

        let store = FsStore::new(dir.path()).unwrap();
        for session_id in ["s_1", "s_2"] {
            supersede(&store, session_id).await;
            store
                .put_entry(session_id, &entry("e_1", None, "last", 21))
                .await
                .unwrap();
            look(&store);
        }

        let text = |id: &str| std::fs::read_to_string(store.file_path(id)).unwrap();
        assert_eq!(store.lock().rewrites("s_1"), 0);
        assert!(text("s_1").contains(unknown));
        assert_eq!(store.lock().rewrites("s_2"), 1);
        assert!(text("s_2").contains(r#""later_field":"kept""#));
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(
            fresh.list_entries("s_2").await.unwrap(),
            store.list_entries("s_2").await.unwrap()
        );
    }

    // Prevents: a trim dropping a field of the metadata that a newer version
    // wrote, whichever line it is in.
    #[tokio::test]
    async fn a_trim_keeps_meta_fields_this_version_does_not_know() {
        for record in [
            Record::Meta {
                meta: meta("s_1", "newer"),
            },
            Record::Append {
                entry: entry("e_new", None, "new", 0),
                meta: meta("s_1", "newer"),
            },
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut newer = serde_json::to_value(record).unwrap();
            newer["meta"]["later_field"] = "kept".into();
            std::fs::write(dir.path().join("s_1.jsonl"), format!("{newer}\n")).unwrap();

            let store = FsStore::new(dir.path()).unwrap();
            // The second trim finds the meta where the first one put it.
            for trims in 1..=2 {
                supersede(&store, "s_1").await;
                store
                    .put_entry("s_1", &entry("e_1", None, "last", 21))
                    .await
                    .unwrap();
                look(&store);
                assert_eq!(store.lock().rewrites("s_1"), trims);
                let text = std::fs::read_to_string(store.file_path("s_1")).unwrap();
                let kept = serde_json::json!({ "type": "meta", "meta": newer["meta"] });
                assert!(
                    text.lines()
                        .any(
                            |line| serde_json::from_str::<serde_json::Value>(line).unwrap() == kept
                        ),
                    "{text}"
                );
            }
            let fresh = FsStore::new(dir.path()).unwrap();
            assert_eq!(readable(&fresh).await, readable(&store).await);
        }
    }

    /// `text` as the result `id`, with a field this version does not know.
    fn stored_result(id: &str, parent: &str, text: &str) -> String {
        let message = serde_json::json!({ "role": "function_result", "function_call_id": "c",
            "function_id": "shell::exec", "content": [{ "type": "text", "text": text }],
            "details": { "exit_code": 0 }, "is_error": false, "timestamp": 1, "later": "m" });
        let entry = serde_json::json!({ "kind": "message", "id": id, "parent_id": parent,
            "timestamp": 1, "message": message, "later": "e" });
        serde_json::json!({ "type": "entry", "entry": entry, "later": "r" }).to_string()
    }

    fn cut_message(text: &str) -> AgentMessage {
        AgentMessage::FunctionResult {
            function_call_id: "c".into(),
            function_id: "shell::exec".into(),
            content: vec![crate::types::ContentBlock::Text { text: text.into() }],
            details: crate::types::RawJson::null(),
            is_error: false,
            timestamp: 1,
        }
    }

    /// `s_1` with a message, the result `r_1` and a message after it, read
    /// apart, with a rewrite that cuts `r_1` ready to be put in place.
    async fn cut_ready(store: &FsStore) -> Rewrite {
        store.put_meta(&meta("s_1", "session")).await.unwrap();
        store
            .commit_append("s_1", &entry("e_1", None, "one", 0), false)
            .await
            .unwrap();
        let path = store.file_path("s_1");
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file, "{}", stored_result("r_1", "e_1", &"x".repeat(9_000))).unwrap();
        // Read the line written past the cache.
        store.lock().slots.clear();
        store
            .commit_append("s_1", &entry("e_2", Some("r_1"), "two", 0), true)
            .await
            .unwrap();
        cut_ready_again(store).await
    }

    async fn cut_ready_again(store: &FsStore) -> Rewrite {
        let chat = store.open_apart("s_1").await.unwrap().unwrap();
        let cut = HashMap::from([("r_1".to_string(), cut_message("gone"))]);
        store.rewrite("s_1", chat, cut).await.unwrap()
    }

    fn left_over(store: &FsStore) -> bool {
        store.file_path("s_1").with_extension("jsonl.cut").exists()
    }

    // Prevents: a cut losing anything but the message it is for, or leaving
    // the cached index at the old offsets.
    #[tokio::test]
    async fn a_rewrite_changes_the_named_message_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let rewrite = cut_ready(&store).await;
        let path = store.file_path("s_1");
        let old = std::fs::read(&path).unwrap();
        let before = readable(&store).await;
        assert!(rewrite.put_in_place(&connected()).unwrap());
        assert!(!left_over(&store));

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.len() < old.len() - 8_000);
        let mut expected: serde_json::Value =
            serde_json::from_str(&stored_result("r_1", "e_1", "gone")).unwrap();
        expected["entry"]["message"]["details"] = serde_json::Value::Null;
        expected["entry"]["revision"] = 1.into();
        let expected = expected.to_string();
        assert!(text.lines().any(|line| line == expected), "{text}");
        assert_eq!(
            store.lock().slots["s_1"].session.entries["r_1"]
                .summary
                .revision,
            1
        );
        let after = readable(&store).await;
        assert_eq!((&after.meta, &after.leaf), (&before.meta, &before.leaf));
        assert_eq!(after.committed, before.committed);
        for (new, old) in after.entries.iter().zip(&before.entries) {
            assert_eq!(new == old, old.id() != "r_1", "{}", old.id());
        }
        // The cache goes on from the new file, as a restart does.
        store
            .commit_append("s_1", &entry("e_3", None, "three", 0), false)
            .await
            .unwrap();
        let cached = readable(&store).await;
        assert_eq!(cached.entries.len(), 4);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, cached);
    }

    // Prevents: a chat nobody has open being read at its old offsets, or as it
    // was, after a cut.
    #[tokio::test]
    async fn a_rewrite_of_a_chat_that_is_not_cached_is_read_afterwards() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let rewrite = cut_ready(&store).await;
        store.set_index_cache_bytes(0);
        assert!(!store.lock().slots.contains_key("s_1"));
        let evictions = store.lock().evictions("s_1");
        assert!(rewrite.put_in_place(&connected()).unwrap());
        // A replay that read the old file does not publish.
        assert_eq!(store.lock().evictions("s_1"), evictions + 1);

        let after = readable(&store).await;
        assert_eq!(after.entries.len(), 3);
        let SessionEntry::Message { message, .. } = &after.entries[2] else {
            panic!("a message");
        };
        assert_eq!(**message, cut_message("gone"));
        assert_eq!(after.entries[2].revision(), 1);
        let summaries = store.list_entry_summaries("s_1").await.unwrap();
        let cut = summaries.iter().find(|s| &*s.id == "r_1").unwrap();
        assert_eq!(cut.revision, 1);
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await, after);
    }

    // Prevents: a trim bringing back what was cut, or a cut bringing back the
    // lines a trim dropped. Whichever is first wins.
    #[tokio::test]
    async fn a_trim_and_a_rewrite_of_one_chat_do_not_undo_each_other() {
        for trim_first in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = FsStore::new(dir.path()).unwrap();
            let (parked, release) = park_trim(&mut store);
            bloat(&store).await;
            look_aside(&store);
            parked.recv_timeout(PATIENCE).unwrap();
            let chat = store.open_apart("s_1").await.unwrap().unwrap();
            let cut = HashMap::from([("e_2".to_string(), cut_message("gone"))]);
            let rewrite = store.rewrite("s_1", chat, cut).await.unwrap();

            if trim_first {
                release.send(()).unwrap();
                trim_finished(&store).await;
            }
            assert_eq!(rewrite.put_in_place(&connected()).unwrap(), !trim_first);
            let path = store.file_path("s_1");
            let placed = std::fs::read(&path).unwrap();
            if !trim_first {
                release.send(()).unwrap();
                trim_finished(&store).await;
            }
            assert_eq!(std::fs::read(&path).unwrap(), placed);
            assert_eq!(store.lock().rewrites("s_1"), 1);
            assert!(!left_over(&store) && !path.with_extension("jsonl.trim").exists());

            let after = readable(&store).await;
            let SessionEntry::Message { message, .. } = &after.entries[1] else {
                panic!("a message");
            };
            assert_eq!(**message == cut_message("gone"), !trim_first);
            let fresh = FsStore::new(dir.path()).unwrap();
            assert_eq!(readable(&fresh).await, after);
        }
    }

    // Prevents: a look that read a chat nobody has open right before a cut, and
    // then trims the new file by the old one's index.
    #[tokio::test]
    async fn a_look_that_read_the_file_before_a_cut_leaves_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        bloat(&store).await;
        let chat = store.open_apart("s_1").await.unwrap().unwrap();
        let cut = HashMap::from([("e_2".to_string(), cut_message("gone"))]);
        let rewrite = store.rewrite("s_1", chat, cut).await.unwrap();
        store.lock().slots.clear();
        let (hook, read, go_on) = park(|_| true);
        store.after_replay = Some(hook);
        let looked = look_aside(&store);
        read.recv_timeout(PATIENCE).unwrap();

        assert!(rewrite.put_in_place(&connected()).unwrap());
        let path = store.file_path("s_1");
        let placed = std::fs::read(&path).unwrap();
        go_on.send(()).unwrap();
        looked.join().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), placed);
        assert!(store.lock().trim_after.is_empty(), "no failed trim");
        let fresh = FsStore::new(dir.path()).unwrap();
        assert_eq!(readable(&fresh).await.entries.len(), 2);
    }

    // Prevents: a rewrite undoing what was written since the chat was read, by
    // whichever way it came in.
    #[tokio::test]
    async fn a_rewrite_gives_way_to_any_change_of_the_file() {
        for change in ["append", "same meta", "delete", "another store", "retire"] {
            let dir = tempfile::tempdir().unwrap();
            let store = FsStore::new(dir.path()).unwrap();
            let rewrite = cut_ready(&store).await;
            match change {
                "append" => {
                    let next = entry("e_3", None, "three", 0);
                    store.commit_append("s_1", &next, false).await.unwrap();
                }
                "same meta" => touch(&store).await,
                "delete" => {
                    store.delete_active_leaf("s_1").await.unwrap();
                    store.delete_entries("s_1").await.unwrap();
                    store.delete_meta("s_1").await.unwrap();
                }
                "another store" => touch(&FsStore::new(dir.path()).unwrap()).await,
                _ => store.retire(),
            }
            let path = store.file_path("s_1");
            let changed = std::fs::read(&path).ok();
            assert_eq!(changed.is_none(), change == "delete");
            assert!(!rewrite.put_in_place(&connected()).unwrap(), "{change}");
            assert_eq!(std::fs::read(&path).ok(), changed, "{change}");
            assert!(!left_over(&store), "{change}");
        }
    }

    #[tokio::test]
    async fn a_rewrite_that_is_dropped_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let rewrite = cut_ready(&store).await;
        let old = std::fs::read(store.file_path("s_1")).unwrap();
        assert!(left_over(&store));
        drop(rewrite);
        assert!(!left_over(&store));
        assert_eq!(std::fs::read(store.file_path("s_1")).unwrap(), old);

        // Nor is it put in place without the engine: another worker may have the
        // folder by now.
        let rewrite = cut_ready_again(&store).await;
        let gone: Connected = std::sync::Arc::new(|| false);
        assert!(!rewrite.put_in_place(&gone).unwrap());
        assert!(!left_over(&store));
        assert_eq!(std::fs::read(store.file_path("s_1")).unwrap(), old);

        // A retired store does not start one.
        let chat = store.open_apart("s_1").await.unwrap().unwrap();
        store.retire();
        assert!(store.rewrite("s_1", chat, HashMap::new()).await.is_err());
        assert!(!left_over(&store));
    }

    // Prevents: a cut dropping a field of the metadata that a newer version
    // wrote.
    #[tokio::test]
    async fn a_rewrite_keeps_meta_fields_this_version_does_not_know() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::new(dir.path()).unwrap();
        let mut newer = serde_json::to_value(Record::Append {
            entry: entry("e_1", None, "one", 0),
            meta: meta("s_1", "newer"),
        })
        .unwrap();
        newer["meta"]["later_field"] = "kept".into();
        let result = stored_result("r_1", "e_1", "long");
        let path = store.file_path("s_1");
        std::fs::write(&path, format!("{newer}\n{result}\n")).unwrap();

        let chat = store.open_apart("s_1").await.unwrap().unwrap();
        let cut = HashMap::from([("r_1".to_string(), cut_message("gone"))]);
        let rewrite = store.rewrite("s_1", chat, cut).await.unwrap();
        assert!(rewrite.put_in_place(&connected()).unwrap());

        let text = std::fs::read_to_string(&path).unwrap();
        let kept = serde_json::json!({ "type": "meta", "meta": newer["meta"] });
        let is_kept = |line| serde_json::from_str::<serde_json::Value>(line).unwrap() == kept;
        assert!(text.lines().any(is_kept), "{text}");
    }

    // Prevents: a line written into a file that a cut has just replaced, by
    // another store on the same folder, and reported as stored.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_rewrite_waits_for_a_line_another_store_is_writing() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("same");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let store = FsStore::open(dir.path()).unwrap();
        let rewrite = cut_ready(&store).await;

        let mut old = FsStore::open(&link).unwrap();
        let (hook, opened, write) = park(|_| true);
        old.before_append_write = Some(hook);
        let late = tokio::spawn(async move {
            old.put_entry("s_1", &entry("e_late", None, "late", 0))
                .await
        });
        opened.recv_timeout(PATIENCE).unwrap();
        let placed = tokio::task::spawn_blocking(move || rewrite.put_in_place(&connected()));
        // Long enough for one that does not wait.
        for _ in 0..100 {
            if placed.is_finished() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        write.send(()).unwrap();
        late.await.unwrap().unwrap();

        assert!(!placed.await.unwrap().unwrap(), "the file had changed");
        let fresh = FsStore::new(dir.path()).unwrap();
        assert!(fresh.get_entry("s_1", "e_late").await.unwrap().is_some());
    }
}
