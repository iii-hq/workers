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
//! leaf pointer is authoritative. Deleting a session removes its file.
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
//! first access and kept write-through afterwards, for at most
//! [`MAX_LOADED_SESSIONS`] sessions (least recently used goes first).
//! `session::list` never loads a transcript: it reads each file's last
//! metadata line, kept while the file's length and mtime stay the same. Appends are serialized
//! here because several bridged services can share this worker as their
//! storage authority. A truncated trailing line (crash
//! mid-append) is tolerated with a warning; malformed lines are
//! warn-and-skipped.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{CommitAppendResult, SessionStore, StoreError};
use crate::types::{AttachmentMeta, SessionEntry, SessionMeta};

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

/// Most sessions the cache keeps fully loaded. Every session ever read used
/// to stay loaded until a restart, and `session::list` read them all: a dev
/// stack held 1.1 GB for 1,498 sessions after 29 hours.
// ponytail: a count, not bytes; size-weighted eviction if one huge transcript matters.
const MAX_LOADED_SESSIONS: usize = 64;

/// The cache behind the store lock.
#[derive(Default)]
struct Cache {
    sessions: HashMap<String, Cached>,
    /// Bumped on every eviction. A replay that started before one and finds
    /// its session absent cannot tell whether a newer state (an append, a
    /// delete) was cached and evicted meanwhile, so it reads the file again
    /// instead of publishing what it read.
    epoch: u64,
    /// Use counter for least-recently-used eviction.
    tick: u64,
}

struct Cached {
    state: LoadedSession,
    used: u64,
}

impl Cache {
    fn get(&mut self, session_id: &str) -> Option<&mut LoadedSession> {
        self.tick += 1;
        let tick = self.tick;
        self.sessions.get_mut(session_id).map(|cached| {
            cached.used = tick;
            &mut cached.state
        })
    }

    /// Insert an absent session, evicting the least recently used ones to
    /// stay under `max`.
    fn insert(&mut self, session_id: &str, state: LoadedSession, max: usize) {
        while self.sessions.len() >= max.max(1) {
            let Some(victim) = self
                .sessions
                .iter()
                .min_by_key(|(_, cached)| cached.used)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            self.sessions.remove(&victim);
            self.epoch += 1;
        }
        self.tick += 1;
        self.sessions.insert(
            session_id.to_string(),
            Cached {
                state,
                used: self.tick,
            },
        );
    }
}

/// A session's metadata as `session::list` last read it from its file, with
/// the file's `(length, mtime)` at that read.
struct FileMeta {
    stamp: (u64, Option<std::time::SystemTime>),
    meta: Option<SessionMeta>,
}

/// Materialized state of one session file.
#[derive(Debug, Default, Clone)]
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
            Record::Leaf { entry_id } => {
                self.leaf = entry_id;
                self.pending_legacy_append = true;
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

    fn mark_active_path_committed(&mut self) {
        let mut cursor = self.leaf.clone();
        while let Some(id) = cursor {
            if !self.committed.insert(id.clone()) {
                break;
            }
            cursor = self
                .entries
                .get(&id)
                .and_then(|entry| entry.parent_id().map(str::to_string));
        }
    }

    /// All live records, in a stable replayable order.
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
            });
        }
        records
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

pub struct FsStore {
    dir: PathBuf,
    cache: Mutex<Cache>,
    max_loaded: usize,
    /// `session::list` metadata of the sessions on disk, see [`FileMeta`].
    file_metas: Mutex<HashMap<String, FileMeta>>,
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
}

impl FsStore {
    /// Open (and create if needed) the data directory.
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)
            .map_err(|e| StoreError(format!("create data_dir {}: {e}", dir.display())))?;
        Ok(Self {
            dir,
            cache: Mutex::new(Cache::default()),
            max_loaded: MAX_LOADED_SESSIONS,
            file_metas: Mutex::new(HashMap::new()),
            attachment_index: Mutex::new(None),
            #[cfg(test)]
            after_replay: None,
            #[cfg(test)]
            before_commit: None,
            #[cfg(test)]
            after_mutation_write: None,
            #[cfg(test)]
            after_snapshot_write: None,
        })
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

    /// Lock the cache with `session_id` loaded in it. The session can be
    /// evicted between its load and this lock, so load it again until not.
    async fn lock_loaded(
        &self,
        session_id: &str,
    ) -> Result<std::sync::MutexGuard<'_, Cache>, StoreError> {
        loop {
            self.with_loaded(session_id, |_| ()).await?;
            let cache = self.lock();
            if cache.sessions.contains_key(session_id) {
                return Ok(cache);
            }
        }
    }

    /// The metadata of the last `meta` or `append` line of a session file,
    /// which is what a full replay ends with. Missing file -> `None`.
    fn last_meta(path: &Path) -> Result<Option<SessionMeta>, StoreError> {
        let contents = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(StoreError(format!("read {}: {e}", path.display()))),
        };
        for line in contents.lines().rev() {
            match serde_json::from_str::<Record>(line) {
                Ok(Record::Meta { meta } | Record::Append { meta, .. }) => return Ok(Some(meta)),
                _ => continue,
            }
        }
        Ok(None)
    }

    /// A session's metadata for `session::list` without loading its
    /// transcript: the cached state's when the session is loaded, else its
    /// file's last metadata line, read again only after the file changed.
    async fn meta_of(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError> {
        if let Some(cached) = self.lock().sessions.get(session_id) {
            return Ok(cached.state.meta.clone());
        }
        let path = self.file_path(session_id);
        let stamp = match std::fs::metadata(&path) {
            Ok(m) => (m.len(), m.modified().ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(StoreError(format!("stat {}: {e}", path.display()))),
        };
        if let Some(hit) = self
            .file_metas()
            .get(session_id)
            .filter(|hit| hit.stamp == stamp)
        {
            return Ok(hit.meta.clone());
        }
        // The stamp is taken before the read, so a write in between only
        // makes the next list read the file again.
        let meta = tokio::task::spawn_blocking(move || Self::last_meta(&path))
            .await
            .map_err(|e| StoreError(format!("read meta of {session_id}: {e}")))??;
        self.file_metas().insert(
            session_id.to_string(),
            FileMeta {
                stamp,
                meta: meta.clone(),
            },
        );
        Ok(meta)
    }

    fn file_metas(&self) -> std::sync::MutexGuard<'_, HashMap<String, FileMeta>> {
        self.file_metas
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Replay a session file into a [`LoadedSession`]. Missing file ->
    /// empty state. Malformed lines (incl. a truncated trailing line
    /// from a crash mid-append) are skipped with a warning.
    fn replay_file(path: &Path, session_id: &str) -> Result<LoadedSession, StoreError> {
        let contents = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(LoadedSession::default());
            }
            Err(e) => return Err(StoreError(format!("read {}: {e}", path.display()))),
        };

        let mut loaded = LoadedSession::default();
        for (idx, line) in contents.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Record>(line) {
                Ok(record) => loaded.apply(record),
                Err(e) => tracing::warn!(
                    session_id,
                    line = idx + 1,
                    error = %e,
                    "skipping malformed session record (possibly a truncated tail)"
                ),
            }
        }
        Ok(loaded)
    }

    /// Run `f` against the loaded (cached) state of a session,
    /// replaying the file on first access.
    ///
    /// The replay runs on the blocking pool and outside the cache lock: a
    /// multi-MB transcript parsed on the async thread while holding the
    /// `std::Mutex` stalled every other session's append behind it.
    ///
    /// Because the replay is off the lock, a caller's replay can overlap
    /// another caller's mutation of the same session. Two rules keep that
    /// safe. A session already cached when the replay ends wins: whoever
    /// publishes first wins, and a replay that read the file earlier is
    /// dropped rather than overwriting state appended since. And a replay
    /// that finds its session absent after an eviction ([`Cache::epoch`])
    /// reads the file again: a newer state (an append, or a delete's empty
    /// entry) may have been cached and evicted while it ran, and publishing
    /// what it read would lose the append or resurrect the deleted session.
    async fn with_loaded<T>(
        &self,
        session_id: &str,
        f: impl FnOnce(&mut LoadedSession) -> T,
    ) -> Result<T, StoreError> {
        loop {
            let epoch = {
                let mut cache = self.lock();
                if let Some(loaded) = cache.get(session_id) {
                    return Ok(f(loaded));
                }
                cache.epoch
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
            if !cache.sessions.contains_key(session_id) {
                if cache.epoch != epoch {
                    continue;
                }
                cache.insert(session_id, replayed, self.max_loaded);
            }
            let loaded = cache.get(session_id).expect("present or inserted above");
            return Ok(f(loaded));
        }
    }

    /// Append one record to the session's file. A failed prior write may have
    /// left a partial final line; remove only that invalid tail before retrying.
    fn append_record(&self, session_id: &str, record: &Record) -> Result<(), StoreError> {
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
        Ok(())
    }

    async fn append_and_apply(&self, session_id: &str, record: Record) -> Result<(), StoreError> {
        let mut cache = self.lock_loaded(session_id).await?;
        self.append_record(session_id, &record)?;
        #[cfg(test)]
        if let Some(hook) = &self.after_mutation_write {
            hook(session_id);
        }
        cache
            .get(session_id)
            .expect("lock_loaded holds the session")
            .apply(record);
        Ok(())
    }

    async fn mutate_snapshot(
        &self,
        session_id: &str,
        mutate: impl FnOnce(&mut LoadedSession),
    ) -> Result<(), StoreError> {
        let mut cache = self.lock_loaded(session_id).await?;
        let current = cache
            .get(session_id)
            .expect("lock_loaded holds the session");
        let mut next = current.clone();
        mutate(&mut next);
        self.persist_snapshot(session_id, &next)?;
        #[cfg(test)]
        if let Some(hook) = &self.after_snapshot_write {
            hook(session_id);
        }
        *current = next;
        Ok(())
    }

    /// Persist a full snapshot: rewrite the file atomically (tmp +
    /// rename), or remove it when the session state is empty. Used by
    /// the delete paths; appends never rewrite.
    fn persist_snapshot(&self, session_id: &str, loaded: &LoadedSession) -> Result<(), StoreError> {
        let path = self.file_path(session_id);
        if loaded.is_empty() {
            return match std::fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(StoreError(format!("remove {}: {e}", path.display()))),
            };
        }

        let mut body = String::new();
        for record in loaded.snapshot_records() {
            let line = serde_json::to_string(&record)
                .map_err(|e| StoreError(format!("serialize session record: {e}")))?;
            body.push_str(&line);
            body.push('\n');
        }
        let tmp = path.with_extension("jsonl.tmp");
        std::fs::write(&tmp, body)
            .map_err(|e| StoreError(format!("write {}: {e}", tmp.display())))?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            StoreError(format!(
                "rename {} -> {}: {e}",
                tmp.display(),
                path.display()
            ))
        })?;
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

    async fn list_metas(&self) -> Result<Vec<SessionMeta>, StoreError> {
        let on_disk = self.session_ids_on_disk()?;
        let mut metas = Vec::new();
        for session_id in &on_disk {
            if let Some(meta) = self.meta_of(session_id).await? {
                metas.push(meta);
            }
        }
        let on_disk: BTreeSet<&String> = on_disk.iter().collect();
        self.file_metas().retain(|id, _| on_disk.contains(id));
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
        // The fs instance is the storage owner for every bridge. Keep the
        // decision, durable write and cache update under its lock so separate
        // bridge services cannot commit from the same stale leaf or metadata.
        // The session can be evicted between its load and the lock: load again.
        let mut cache = loop {
            self.with_loaded(session_id, |_| ()).await?;
            #[cfg(test)]
            if let Some(hook) = &self.before_commit {
                hook(session_id);
            }
            let cache = self.lock();
            if cache.sessions.contains_key(session_id) {
                break cache;
            }
        };
        let session = cache.get(session_id).expect("held since the loop");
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
        self.append_record(session_id, &record)?;
        session.apply(record);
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
    /// replay is dropped (`entry().or_insert`). A plain `insert` would let a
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
    /// so the late replay finds the slot taken and its stale state is
    /// dropped (when that entry was evicted meanwhile, the replay reads the
    /// file again: see the eviction test below); its callback runs on the emptied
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

    /// The same overlap, with the deleted session's empty entry evicted
    /// before the late replay publishes: the eviction bumps the epoch, so the
    /// replay reads the (now missing) file again instead of resurrecting the
    /// state it read before the delete.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_late_replay_after_an_eviction_does_not_resurrect_a_deleted_session() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};

        let dir = tempfile::tempdir().unwrap();
        seed_session_file(dir.path(), "s_1", "doomed", 3);
        seed_session_file(dir.path(), "s_2", "other", 1);

        let (parked_tx, parked_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(Some(release_rx));
        let first = AtomicBool::new(true);
        let mut store = FsStore::new(dir.path()).unwrap();
        store.max_loaded = 1;
        store.after_replay = Some(Arc::new(move |_id: &str| {
            if first.swap(false, Ordering::SeqCst) {
                parked_tx.send(()).unwrap();
                if let Some(rx) = release_rx.lock().unwrap().take() {
                    rx.recv().unwrap();
                }
            }
        }));
        let store = Arc::new(store);

        let reader = tokio::spawn({
            let store = Arc::clone(&store);
            async move { store.get_meta("s_1").await.unwrap() }
        });
        tokio::task::spawn_blocking(move || parked_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the first replay reached the seam");

        store.delete_entries("s_1").await.unwrap();
        store.delete_active_leaf("s_1").await.unwrap();
        store.delete_meta("s_1").await.unwrap();
        // Loading another session evicts s_1's empty entry (max_loaded = 1).
        assert_eq!(store.get_meta("s_2").await.unwrap().unwrap().title, "other");
        assert!(!store.lock().sessions.contains_key("s_1"));

        release_tx.send(()).unwrap();
        assert!(
            reader.await.unwrap().is_none(),
            "the replay read the file again"
        );
        assert!(
            store.get_meta("s_1").await.unwrap().is_none(),
            "a late replay resurrected a deleted session"
        );
    }

    /// The cache keeps at most `max_loaded` sessions, least recently used
    /// out first, and an evicted session reads back from its file.
    #[tokio::test]
    async fn the_cache_keeps_at_most_max_loaded_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = FsStore::new(dir.path()).unwrap();
        store.max_loaded = 2;
        for id in ["s_1", "s_2", "s_3"] {
            store.put_meta(&meta(id, id)).await.unwrap();
            store
                .commit_append(id, &entry(&format!("e_{id}"), None, id, 0), false)
                .await
                .unwrap();
        }
        let cached: BTreeSet<String> = store.lock().sessions.keys().cloned().collect();
        assert_eq!(
            cached,
            BTreeSet::from(["s_2".to_string(), "s_3".to_string()])
        );

        // s_1 reads back intact, and s_2 (least recently used) leaves.
        assert_eq!(store.list_entries("s_1").await.unwrap().len(), 1);
        assert_eq!(
            store.get_meta("s_1").await.unwrap().unwrap().message_count,
            1
        );
        assert!(!store.lock().sessions.contains_key("s_2"));
        assert_eq!(store.lock().sessions.len(), 2);
    }

    /// `session::list` loads no transcript: it reads each file's last
    /// metadata line, and reads it again only once the file changed.
    #[tokio::test]
    async fn list_metas_reads_files_without_loading_sessions() {
        let dir = tempfile::tempdir().unwrap();
        seed_session_file(dir.path(), "s_1", "first", 20);
        seed_session_file(dir.path(), "s_2", "second", 20);
        let store = FsStore::new(dir.path()).unwrap();

        let titles =
            |metas: Vec<SessionMeta>| metas.into_iter().map(|m| m.title).collect::<BTreeSet<_>>();
        let listed = titles(store.list_metas().await.unwrap());
        assert_eq!(listed, BTreeSet::from(["first".into(), "second".into()]));
        assert!(store.lock().sessions.is_empty(), "list loaded a transcript");

        // A write through another writer changes the file: the next list sees it.
        let path = dir
            .path()
            .join(format!("{}.jsonl", encode_session_id("s_1")));
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str(
            &serde_json::to_string(&Record::Meta {
                meta: meta("s_1", "renamed"),
            })
            .unwrap(),
        );
        text.push('\n');
        std::fs::write(&path, text).unwrap();
        let listed = titles(store.list_metas().await.unwrap());
        assert_eq!(listed, BTreeSet::from(["renamed".into(), "second".into()]));

        // A loaded session lists from the cache, and a deleted one drops out.
        store.put_meta(&meta("s_2", "loaded")).await.unwrap();
        std::fs::remove_file(&path).unwrap();
        let listed = titles(store.list_metas().await.unwrap());
        assert_eq!(listed, BTreeSet::from(["loaded".into()]));
        assert!(!store.file_metas().contains_key("s_1"));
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
        assert!(store.lock().get("s_1").unwrap().committed.is_empty());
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
        assert_eq!(store.lock().sessions.len(), SESSIONS);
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
            store.lock().sessions.is_empty(),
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
