//! Pluggable storage backends.
//!
//! Two backends implement the same trait:
//!
//! - [`FsStore`] (default) — one append-only JSONL file per session
//!   under `data_dir` (`<encoded_session_id>.jsonl`), replayed
//!   last-wins on first access, plus one blob + metadata file per
//!   attachment under `data_dir/attachments/<encoded_session_id>/`, where
//!   the uploads in parts are staged too (`uploads`).
//! - [`BridgeStore`] — defers every raw operation to a **main**
//!   session-manager on another iii instance via its internal
//!   `session::store::*` protocol (see `functions::store_protocol`).
//!   The main atomically resolves and commits appends so concurrent
//!   bridged instances share one authoritative leaf and message count.
//!
//! A future SQL/blob backend can implement the same interface.

mod bridge;
#[cfg(test)]
pub(crate) mod counting;
mod fs;
mod uploads;

pub use bridge::{BridgeStore, request_scope};
pub(crate) use fs::write_atomically;
pub use fs::{
    ApartSession, Connected, DEFAULT_INDEX_CACHE_BYTES, FsStore, Rewrite, decode_session_id,
    encode_session_id,
};
#[cfg(test)]
pub(crate) use uploads::{MAX_OPEN, MAX_OPEN_IN_SESSION};

use async_trait::async_trait;

use crate::error::SessionError;
use crate::names::unique_name;
use crate::types::{AgentMessage, AttachmentMeta, Role, SessionEntry, SessionMeta};

/// What the transcript readers need of an entry without its body: the
/// parent link the path walk follows, and what `session::messages` filters
/// on and `session::messages-tail` groups by. A store can answer this from
/// an index and read whole entries only for the page it returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrySummary {
    /// Shared with the store's index (one string per entry id).
    pub id: std::sync::Arc<str>,
    pub parent_id: Option<std::sync::Arc<str>>,
    /// The revision on the indexed line.
    pub revision: u64,
    /// The message's role; `None` for a `kind: "custom"` entry.
    pub role: Option<Role>,
    /// A `kind: "custom"` entry's type; `None` for a message.
    pub custom_type: Option<String>,
    /// Part of an activity run (see `pagination::activity_blocks`).
    pub run_member: bool,
    /// Bytes of the entry as stored, to size reads; 0 when the store does
    /// not know.
    pub size: u64,
}

impl EntrySummary {
    pub fn of(entry: &SessionEntry) -> Self {
        Self {
            id: std::sync::Arc::from(entry.id()),
            parent_id: entry.parent_id().map(std::sync::Arc::from),
            revision: entry.revision(),
            role: entry.role(),
            custom_type: match entry {
                SessionEntry::Custom { custom_type, .. } => Some(custom_type.clone()),
                SessionEntry::Message { .. } => None,
            },
            run_member: crate::pagination::is_run_member(entry),
            size: 0,
        }
    }

    pub fn is_message(&self) -> bool {
        self.role.is_some()
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct CommitAppendResult {
    pub entry: SessionEntry,
    pub meta: SessionMeta,
    pub committed: bool,
}

/// The disk space one session takes as stored, apart from its tree
/// (`session::sizes` adds its sub-agents and side chats).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub struct StoredSize {
    /// The session log's length as stored, superseded records included.
    pub transcript_bytes: u64,
    /// The size of every file in the session's attachment folder (data,
    /// sidecars and what the open uploads hold so far).
    pub attachment_bytes: u64,
}

/// An upload in parts (`session::upload-*`) as the store keeps it.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct StagedUpload {
    pub upload_id: String,
    pub session_id: String,
    /// The id the attachment gets when the upload is finished.
    pub attachment_id: String,
    /// The name the attachment gets.
    pub name: String,
    /// The name asked for at the start, before any number.
    pub asked_name: String,
    /// The client's own key for this upload, by which a start sent again
    /// finds it.
    pub client_key: Option<String>,
    pub mime: String,
    /// The whole file's size, as declared at the start.
    pub size: u64,
    /// Bytes held so far.
    pub received: u64,
    /// When the last byte arrived (the start, before any), in milliseconds
    /// since epoch.
    pub touched_at: i64,
    /// The attachment exists; kept for a while so that a finish sent again
    /// is answered again.
    pub finished: bool,
}

/// How [`SessionStore::create_upload`] ended.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum StartedUpload {
    /// Opened now, under a name of its own, or the one an earlier start with
    /// the same client key opened.
    Open { upload: StagedUpload },
    /// The client key is that of an upload of another file.
    OtherFile { upload: StagedUpload },
    /// As many uploads are open as there may be, in the session or in all.
    Full { open: usize, in_session: bool },
}

/// What [`SessionStore::append_upload`] made of a chunk.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct AppendedUpload {
    /// The bytes are held: written now, or already there and the same.
    /// `false`: they start somewhere else than where the upload stands.
    pub accepted: bool,
    pub upload: StagedUpload,
}

/// How [`SessionStore::finish_upload`] ended.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum FinishedUpload {
    /// The attachment exists, from this call or from an earlier one.
    Done { attachment: AttachmentMeta },
    /// Bytes are missing; nothing changed.
    Incomplete { upload: StagedUpload },
    /// The bytes have this SHA-256, not the one asked for; an upload that
    /// was not finished yet is gone.
    Mismatch { sha256: String },
    /// No such upload, or its attachment was deleted since.
    Unknown,
}

/// Storage-level failure; the service maps it to `session/storage`.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct StoreError(pub String);

impl From<StoreError> for SessionError {
    fn from(e: StoreError) -> Self {
        SessionError::Storage(e.0)
    }
}

/// [`EntrySummary`] of each of `entries`.
pub(crate) fn summaries_of(entries: &[SessionEntry]) -> Vec<EntrySummary> {
    entries.iter().map(EntrySummary::of).collect()
}

/// The entries of `entries` named by `entry_ids`, in that order; an
/// unknown id is left out.
pub(crate) fn pick_entries(entries: &[SessionEntry], entry_ids: &[String]) -> Vec<SessionEntry> {
    let by_id: std::collections::HashMap<&str, &SessionEntry> =
        entries.iter().map(|e| (e.id(), e)).collect();
    entry_ids
        .iter()
        .filter_map(|id| by_id.get(id.as_str()).map(|e| (*e).clone()))
        .collect()
}

/// `bytes[offset..offset + length]`, cut at the end.
fn piece_of(mut bytes: Vec<u8>, offset: u64, length: u64) -> Vec<u8> {
    let within = |at: u64| usize::try_from(at).map_or(bytes.len(), |at| at.min(bytes.len()));
    let (start, end) = (within(offset), within(offset.saturating_add(length)));
    bytes.truncate(end);
    bytes.drain(..start);
    bytes
}

/// [`SessionStore::copy_attachment`] for a store that cannot do better.
async fn copy_in_memory<S: SessionStore + ?Sized>(
    store: &S,
    session_id: &str,
    attachment_id: &str,
    to_session: &str,
) -> Result<bool, StoreError> {
    let Some((meta, bytes)) = store.get_attachment(session_id, attachment_id).await? else {
        return Ok(false);
    };
    let copy = AttachmentMeta {
        session_id: to_session.to_string(),
        ..meta
    };
    store.put_attachment(&copy, &bytes).await?;
    Ok(true)
}

/// [`SessionStore::add_attachment`] for a store that cannot do better: another
/// caller can take the name between the listing and the write.
async fn add_by_listing<S: SessionStore + ?Sized>(
    store: &S,
    meta: &AttachmentMeta,
    bytes: &[u8],
) -> Result<String, StoreError> {
    let mut meta = meta.clone();
    match store.list_attachments(&meta.session_id).await {
        Ok(stored) => {
            let taken = stored.iter().map(|other| other.name.as_str());
            meta.name = unique_name(&meta.name, taken);
        }
        // One file that does not read must not stop the next ones.
        Err(e) => tracing::warn!(error = %e, "storing an attachment under the name asked for"),
    }
    store.put_attachment(&meta, bytes).await?;
    Ok(meta.name)
}

/// Persistence interface for sessions.
#[async_trait]
pub trait SessionStore: Send + Sync {
    async fn get_meta(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError>;
    async fn put_meta(&self, meta: &SessionMeta) -> Result<(), StoreError>;
    async fn delete_meta(&self, session_id: &str) -> Result<(), StoreError>;
    /// All session metas (metas carry `session_id` inline).
    async fn list_metas(&self) -> Result<Vec<SessionMeta>, StoreError>;

    async fn get_entry(
        &self,
        session_id: &str,
        entry_id: &str,
    ) -> Result<Option<SessionEntry>, StoreError>;
    async fn put_entry(&self, session_id: &str, entry: &SessionEntry) -> Result<(), StoreError>;
    /// Atomically persist an append's entry, active leaf and updated metadata.
    /// Returns the stored entry and whether this call completed the append.
    async fn commit_append(
        &self,
        session_id: &str,
        entry: &SessionEntry,
        parent_explicit: bool,
    ) -> Result<CommitAppendResult, StoreError>;
    /// All entries of a session, unordered (entries carry `id` inline).
    async fn list_entries(&self, session_id: &str) -> Result<Vec<SessionEntry>, StoreError>;
    /// [`EntrySummary`] of every entry of a session, unordered.
    async fn list_entry_summaries(
        &self,
        session_id: &str,
    ) -> Result<Vec<EntrySummary>, StoreError> {
        Ok(summaries_of(&self.list_entries(session_id).await?))
    }
    /// The entries named by `entry_ids`, in that order; an unknown id is
    /// left out.
    async fn get_entries(
        &self,
        session_id: &str,
        entry_ids: &[String],
    ) -> Result<Vec<SessionEntry>, StoreError> {
        Ok(pick_entries(
            &self.list_entries(session_id).await?,
            entry_ids,
        ))
    }
    /// How many bytes of entries (by [`EntrySummary::size`]) a whole-session
    /// pass (search text, fork, an attachment check) asks for per
    /// [`Self::get_entries`] call. The default reads everything in one call,
    /// for a backend where a call is costly (the bridge's is a round trip
    /// to the main instance).
    fn entry_read_chunk_bytes(&self) -> u64 {
        u64::MAX
    }
    /// The folder with the sessions' files, if this store holds them itself. A
    /// bridged instance's does not: its main does.
    fn data_dir(&self) -> Option<&std::path::Path> {
        None
    }
    /// Whether this store holds the sessions' files itself.
    fn holds_files(&self) -> bool {
        self.data_dir().is_some()
    }
    /// Whether work on the files that can wait has to stop: the folder is
    /// left, or the process ends.
    fn is_retired(&self) -> bool {
        false
    }
    /// Read a session apart from the cache (see [`ApartSession`]); `None` for
    /// one there is no file of, and always where [`Self::holds_files`] is
    /// false.
    async fn open_apart(&self, _session_id: &str) -> Result<Option<ApartSession>, StoreError> {
        Ok(None)
    }
    /// Write the file of `chat`, as it was opened, anew with the messages in
    /// `cut` in the place of those of the entries they name. Nothing changes
    /// before [`Rewrite::put_in_place`]. Only a store that
    /// [`Self::holds_files`] can, and only for a file whose every line was
    /// read.
    async fn rewrite(
        &self,
        session_id: &str,
        _chat: ApartSession,
        _cut: std::collections::HashMap<String, AgentMessage>,
    ) -> Result<Rewrite, StoreError> {
        Err(StoreError(format!(
            "rewrite {session_id}: this store holds no files"
        )))
    }
    /// [`Self::get_meta`], but a cached session does not count as used for
    /// it: a pass over every session must not decide which one goes next.
    async fn get_meta_apart(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError> {
        self.get_meta(session_id).await
    }
    /// Keep the session's cached state (an index) cached until the
    /// matching [`Self::unpin_session`], even past the cache's cap: a pass
    /// over one session that writes another (a fork, chunk by chunk) would
    /// otherwise evict it and read it from disk again for every chunk.
    /// Pins nest. The default, for a store with no cache, does nothing.
    fn pin_session(&self, _session_id: &str) {}
    /// Undo one [`Self::pin_session`].
    fn unpin_session(&self, _session_id: &str) {}
    /// Remove every entry of the session.
    async fn delete_entries(&self, session_id: &str) -> Result<(), StoreError>;

    async fn get_active_leaf(&self, session_id: &str) -> Result<Option<String>, StoreError>;
    async fn set_active_leaf(&self, session_id: &str, entry_id: &str) -> Result<(), StoreError>;
    async fn delete_active_leaf(&self, session_id: &str) -> Result<(), StoreError>;

    /// Write one attachment (bytes + metadata) under `meta.session_id` as it
    /// is, its name included, taken or not. Writing an `attachment_id` that
    /// already exists replaces it.
    async fn put_attachment(&self, meta: &AttachmentMeta, bytes: &[u8]) -> Result<(), StoreError>;
    /// Store a new attachment under `meta.name` or, when an attachment or an
    /// open upload of the session has it, its first numbered form none has;
    /// the name it got. A store shared by several instances chooses and takes
    /// the name in one step; the default lists, then writes.
    async fn add_attachment(
        &self,
        meta: &AttachmentMeta,
        bytes: Vec<u8>,
    ) -> Result<String, StoreError> {
        add_by_listing(self, meta, &bytes).await
    }
    /// One attachment's metadata and bytes; `None` when unknown.
    async fn get_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError>;
    /// [`Self::get_attachment`] with the bytes only of a file of at most
    /// `most` of them. The default loads a larger one too.
    async fn get_attachment_up_to(
        &self,
        session_id: &str,
        attachment_id: &str,
        most: u64,
    ) -> Result<Option<(AttachmentMeta, Option<Vec<u8>>)>, StoreError> {
        let found = self.get_attachment(session_id, attachment_id).await?;
        Ok(found.map(|(meta, bytes)| {
            let bytes = (meta.size <= most).then_some(bytes);
            (meta, bytes)
        }))
    }
    /// One attachment's metadata and its bytes `[offset, offset + length)`,
    /// cut at the end of the file (none for a `length` of 0); `None` when
    /// unknown. The default loads the whole file.
    async fn read_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
        offset: u64,
        length: u64,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        let found = self.get_attachment(session_id, attachment_id).await?;
        Ok(found.map(|(meta, bytes)| (meta, piece_of(bytes, offset, length))))
    }
    /// Give `to_session` its own copy of an attachment, under the same id;
    /// `false` when `session_id` does not hold it. The default goes through
    /// memory.
    async fn copy_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
        to_session: &str,
    ) -> Result<bool, StoreError> {
        copy_in_memory(self, session_id, attachment_id, to_session).await
    }
    /// Metadata of every attachment of a session (no bytes), unordered.
    async fn list_attachments(&self, session_id: &str) -> Result<Vec<AttachmentMeta>, StoreError>;
    /// Remove one attachment; `true` when it existed.
    async fn delete_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<bool, StoreError>;
    /// Remove every attachment of the session, and every upload.
    async fn delete_attachments(&self, session_id: &str) -> Result<(), StoreError>;

    // Uploads in parts. The defaults are a store that stages none.

    /// Open an upload under the first free form of `upload.name` (as
    /// [`Self::add_attachment`] does, and in one step with it), or find the
    /// one its client key opened before. `None` when this store cannot stage
    /// one (a main instance from before them).
    async fn create_upload(
        &self,
        _upload: &StagedUpload,
    ) -> Result<Option<StartedUpload>, StoreError> {
        Ok(None)
    }
    /// The uploads of `session_id`, or of every session, unordered and with
    /// the finished ones the store still remembers.
    async fn list_uploads(
        &self,
        _session_id: Option<&str>,
    ) -> Result<Vec<StagedUpload>, StoreError> {
        Ok(Vec::new())
    }
    /// Write `bytes` at `offset`, which is where the upload stands or, for
    /// bytes sent again, before it. `None` when there is no such open
    /// upload.
    async fn append_upload(
        &self,
        _session_id: &str,
        _upload_id: &str,
        _offset: u64,
        _bytes: Vec<u8>,
        _now: i64,
    ) -> Result<Option<AppendedUpload>, StoreError> {
        Ok(None)
    }
    /// Make a complete upload an attachment, checking its bytes against
    /// `sha256` (hex) when given.
    async fn finish_upload(
        &self,
        _session_id: &str,
        _upload_id: &str,
        _sha256: Option<&str>,
        _now: i64,
    ) -> Result<FinishedUpload, StoreError> {
        Ok(FinishedUpload::Unknown)
    }
    /// Remove an open upload and its bytes; `true` when there was one.
    async fn delete_upload(&self, _session_id: &str, _upload_id: &str) -> Result<bool, StoreError> {
        Ok(false)
    }
    /// Remove every upload no byte reached since `before`, and forget the
    /// ones finished before it; the number of open ones removed.
    async fn delete_idle_uploads(&self, _before: i64) -> Result<usize, StoreError> {
        Ok(0)
    }

    /// What each session takes on disk, read from the file system (never by
    /// replaying a log). Every asked id is answered; one the store holds
    /// nothing for answers zeros.
    async fn stored_sizes(
        &self,
        session_ids: &[String],
    ) -> Result<std::collections::HashMap<String, StoredSize>, StoreError>;

    /// Every session holding `attachment_id`, in a stable order; empty when
    /// no session does. Ids are store-generated and unique per upload, but
    /// `session::fork` copies the attachments its path references under the
    /// SAME id, so one id can live (byte-identical) in several sessions.
    ///
    /// The default walks every session (`list_metas` + `list_attachments`,
    /// oldest session first): O(sessions), what a bridged instance pays per
    /// lookup. [`FsStore`] answers from an index built by one walk of its
    /// attachment folders and kept by put/delete.
    async fn attachment_owners(&self, attachment_id: &str) -> Result<Vec<String>, StoreError> {
        let mut metas = self.list_metas().await?;
        metas.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        let mut owners = Vec::new();
        for meta in metas {
            let held = self
                .list_attachments(&meta.session_id)
                .await?
                .iter()
                .any(|a| a.attachment_id == attachment_id);
            if held {
                owners.push(meta.session_id);
            }
        }
        Ok(owners)
    }
}
