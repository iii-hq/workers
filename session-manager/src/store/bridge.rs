//! Bridge backend: defer every raw storage operation to a **main**
//! session-manager running on another iii instance, via its internal
//! `session::store::*` protocol (served only by authoritative/fs-mode
//! instances — see `functions::store_protocol`).
//!
//! The bridged instance keeps all domain logic, per-session locks,
//! idempotency and revision rules; the main is pure durable storage.
//! Event propagation rides the same connection (see
//! `events::RemotePublisher` / `events::attach_bridge_relay`).

use std::cell::RefCell;
use std::future::Future;
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use super::{
    AppendedUpload, CommitAppendResult, EntrySummary, FinishedUpload, SessionStore, StagedUpload,
    StartedUpload, StoreError, StoredSize, add_by_listing, copy_in_memory, pick_entries, piece_of,
    summaries_of,
};
use crate::functions::changes::ChangesResponse;
use crate::functions::store_protocol;
use crate::types::{AttachmentMeta, SessionEntry, SessionMeta};

/// The most bytes one call moves of a file read or uploaded in parts: small
/// enough for the call to end within the bridge's timeout on a slow link.
const PIECE_BYTES: usize = 1024 * 1024;

/// What the bridge needs of its connection to the main: a call. A trait
/// so tests can stand in for a main.
#[async_trait]
pub(crate) trait Remote: Send + Sync {
    async fn call(&self, request: CallRequest) -> Result<Value, iii_sdk::errors::Error>;
}

#[async_trait]
impl Remote for IIIClient {
    async fn call(&self, request: CallRequest) -> Result<Value, iii_sdk::errors::Error> {
        IIIClient::call(self, request).await
    }
}

tokio::task_local! {
    /// The transcript an older main's `list-entries` returned for the
    /// fallback during the current request, by session id. Only the request
    /// that downloaded it reads it, so it is never staler than a read that
    /// request already made.
    static FALLBACK_TRANSCRIPT: RefCell<Option<(String, Arc<Vec<SessionEntry>>)>>;
}

/// Run one request so that, against an older main, its summary read and
/// the body reads after it share one `list-entries` download instead of
/// making one each. Outside a scope every fallback downloads again.
pub async fn request_scope<F: Future>(request: F) -> F::Output {
    FALLBACK_TRANSCRIPT.scope(RefCell::new(None), request).await
}

fn remember_transcript(session_id: &str, entries: Arc<Vec<SessionEntry>>) {
    let _ = FALLBACK_TRANSCRIPT.try_with(|slot| {
        *slot.borrow_mut() = Some((session_id.to_string(), entries));
    });
}

fn remembered_transcript(session_id: &str) -> Option<Arc<Vec<SessionEntry>>> {
    FALLBACK_TRANSCRIPT
        .try_with(|slot| match &*slot.borrow() {
            Some((id, entries)) if id == session_id => Some(entries.clone()),
            _ => None,
        })
        .ok()
        .flatten()
}

/// Called by every write to a session's entries, so a request never reads
/// back a transcript from before its own write.
fn forget_transcript(session_id: &str) {
    let _ = FALLBACK_TRANSCRIPT.try_with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|(id, _)| id == session_id) {
            *slot = None;
        }
    });
}

/// A reply's yes or no.
fn flag(function_id: &str, reply: &Value, name: &str) -> Result<bool, StoreError> {
    reply
        .get(name)
        .and_then(Value::as_bool)
        .ok_or_else(|| StoreError(format!("bridge {function_id} response missing `{name}`")))
}

pub struct BridgeStore {
    remote: Arc<dyn Remote>,
    timeout_ms: u64,
}

impl BridgeStore {
    /// `remote` is a connection to the main instance's engine.
    pub fn new(remote: Arc<IIIClient>, timeout_ms: u64) -> Self {
        Self { remote, timeout_ms }
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, StoreError> {
        self.remote
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await
            .map_err(|e| StoreError(format!("bridge {function_id} failed: {e}")))
    }

    /// [`Self::call`] for a protocol function an older main may not serve:
    /// `None` when the main answers `function_not_found`.
    async fn call_if_served(
        &self,
        function_id: &str,
        payload: Value,
    ) -> Result<Option<Value>, StoreError> {
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(self.timeout_ms),
        };
        match self.remote.call(request).await {
            Ok(value) => Ok(Some(value)),
            Err(iii_sdk::errors::Error::Remote { code, .. }) if code == "function_not_found" => {
                Ok(None)
            }
            Err(e) => Err(StoreError(format!("bridge {function_id} failed: {e}"))),
        }
    }

    fn parse<T: serde::de::DeserializeOwned>(
        function_id: &str,
        value: Value,
    ) -> Result<T, StoreError> {
        serde_json::from_value(value)
            .map_err(|e| StoreError(format!("bridge {function_id} returned malformed data: {e}")))
    }

    fn parse_attachment(
        function_id: &str,
        value: Value,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        if value.is_null() {
            return Ok(None);
        }
        let stored: store_protocol::StoredAttachment = Self::parse(function_id, value)?;
        let bytes = BASE64.decode(&stored.data).map_err(|e| {
            StoreError(format!(
                "bridge {function_id} returned malformed attachment bytes: {e}"
            ))
        })?;
        Ok(Some((stored.meta, bytes)))
    }

    /// The bytes `[offset, offset + length)` of an attachment, piece by piece
    /// ([`PIECE_BYTES`] a call); `None` for them when the file has more than
    /// `most`, which the first piece tells.
    async fn read_pieces(
        &self,
        session_id: &str,
        attachment_id: &str,
        (offset, length): (u64, u64),
        most: u64,
    ) -> Result<Option<(AttachmentMeta, Option<Vec<u8>>)>, StoreError> {
        let mut bytes = Vec::new();
        loop {
            let at = offset.saturating_add(bytes.len() as u64);
            let ask = (length - bytes.len() as u64).min(PIECE_BYTES as u64);
            let reply = self
                .call_if_served(
                    store_protocol::READ_ATTACHMENT,
                    json!({
                        "session_id": session_id, "attachment_id": attachment_id,
                        "offset": at, "length": ask,
                    }),
                )
                .await?;
            let Some(reply) = reply else {
                return self
                    .read_from_older_main(session_id, attachment_id, (offset, length))
                    .await;
            };
            let piece = Self::parse_attachment(store_protocol::READ_ATTACHMENT, reply)?;
            let Some((meta, piece)) = piece else {
                return Ok(None);
            };
            if meta.size > most {
                return Ok(Some((meta, None)));
            }
            bytes.extend_from_slice(&piece);
            let end = offset.saturating_add(length).min(meta.size);
            if piece.is_empty() || offset.saturating_add(bytes.len() as u64) >= end {
                return Ok(Some((meta, Some(bytes))));
            }
        }
    }

    /// A main from before `read-attachment` answers an attachment's metadata
    /// only in a listing of the session's, and its bytes only all at once.
    async fn read_from_older_main(
        &self,
        session_id: &str,
        attachment_id: &str,
        (offset, length): (u64, u64),
    ) -> Result<Option<(AttachmentMeta, Option<Vec<u8>>)>, StoreError> {
        if length == 0 {
            let mut metas = self.list_attachments(session_id).await?.into_iter();
            let found = metas.find(|meta| meta.attachment_id == attachment_id);
            return Ok(found.map(|meta| (meta, Some(Vec::new()))));
        }
        let whole = self
            .call(
                store_protocol::GET_ATTACHMENT,
                json!({ "session_id": session_id, "attachment_id": attachment_id }),
            )
            .await?;
        let whole = Self::parse_attachment(store_protocol::GET_ATTACHMENT, whole)?;
        Ok(whole.map(|(meta, bytes)| (meta, Some(piece_of(bytes, offset, length)))))
    }
}

#[async_trait]
impl SessionStore for BridgeStore {
    async fn get_meta(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError> {
        let v = self
            .call(
                store_protocol::GET_META,
                json!({ "session_id": session_id }),
            )
            .await?;
        if v.is_null() {
            return Ok(None);
        }
        Self::parse(store_protocol::GET_META, v).map(Some)
    }

    async fn put_meta(&self, meta: &SessionMeta) -> Result<(), StoreError> {
        self.call(store_protocol::PUT_META, json!({ "meta": meta }))
            .await
            .map(|_| ())
    }

    async fn delete_meta(&self, session_id: &str) -> Result<(), StoreError> {
        self.call(
            store_protocol::DELETE_META,
            json!({ "session_id": session_id }),
        )
        .await
        .map(|_| ())
    }

    /// The main keeps the log; an older one has none. Any other failure is
    /// `reset` too: `list` asks here on its way, and its rows don't need this.
    async fn changes(
        &self,
        since: Option<&str>,
        limit: usize,
    ) -> Result<ChangesResponse, StoreError> {
        let payload = json!({ "since": since, "limit": limit });
        let answer = self.call_if_served(store_protocol::CHANGES, payload).await;
        Ok(answer
            .and_then(|answer| match answer {
                Some(answer) => Self::parse(store_protocol::CHANGES, answer),
                None => Ok(ChangesResponse::cannot_tell()),
            })
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "the main could not say what changed");
                ChangesResponse::cannot_tell()
            }))
    }

    async fn list_metas(&self) -> Result<Vec<SessionMeta>, StoreError> {
        let v = self.call(store_protocol::LIST_METAS, json!({})).await?;
        let metas = v
            .get("metas")
            .cloned()
            .ok_or_else(|| StoreError("bridge list_metas response missing `metas`".into()))?;
        Self::parse(store_protocol::LIST_METAS, metas)
    }

    async fn get_entry(
        &self,
        session_id: &str,
        entry_id: &str,
    ) -> Result<Option<SessionEntry>, StoreError> {
        let v = self
            .call(
                store_protocol::GET_ENTRY,
                json!({ "session_id": session_id, "entry_id": entry_id }),
            )
            .await?;
        if v.is_null() {
            return Ok(None);
        }
        Self::parse(store_protocol::GET_ENTRY, v).map(Some)
    }

    async fn put_entry(&self, session_id: &str, entry: &SessionEntry) -> Result<(), StoreError> {
        forget_transcript(session_id);
        self.call(
            store_protocol::PUT_ENTRY,
            json!({ "session_id": session_id, "entry": entry }),
        )
        .await
        .map(|_| ())
    }

    async fn commit_append(
        &self,
        session_id: &str,
        entry: &SessionEntry,
        parent_explicit: bool,
    ) -> Result<CommitAppendResult, StoreError> {
        forget_transcript(session_id);
        let value = self
            .call(
                store_protocol::COMMIT_APPEND,
                json!({
                    "session_id": session_id,
                    "entry": entry,
                    "parent_explicit": parent_explicit
                }),
            )
            .await?;
        Self::parse(store_protocol::COMMIT_APPEND, value)
    }

    async fn list_entries(&self, session_id: &str) -> Result<Vec<SessionEntry>, StoreError> {
        let v = self
            .call(
                store_protocol::LIST_ENTRIES,
                json!({ "session_id": session_id }),
            )
            .await?;
        let entries = v
            .get("entries")
            .cloned()
            .ok_or_else(|| StoreError("bridge list_entries response missing `entries`".into()))?;
        Self::parse(store_protocol::LIST_ENTRIES, entries)
    }

    /// Summaries only, so a page read never downloads the whole
    /// transcript. An older main without the function is asked for every
    /// entry instead, kept for the rest of the request (see
    /// [`request_scope`]).
    async fn list_entry_summaries(
        &self,
        session_id: &str,
    ) -> Result<Vec<EntrySummary>, StoreError> {
        let Some(v) = self
            .call_if_served(
                store_protocol::LIST_ENTRY_SUMMARIES,
                json!({ "session_id": session_id }),
            )
            .await?
        else {
            let entries = Arc::new(self.list_entries(session_id).await?);
            let summaries = summaries_of(&entries);
            remember_transcript(session_id, entries);
            return Ok(summaries);
        };
        let summaries = v.get("summaries").cloned().ok_or_else(|| {
            StoreError("bridge list_entry_summaries response missing `summaries`".into())
        })?;
        let summaries: Vec<store_protocol::StoredEntrySummary> =
            Self::parse(store_protocol::LIST_ENTRY_SUMMARIES, summaries)?;
        Ok(summaries.into_iter().map(EntrySummary::from).collect())
    }

    /// Only the entries asked for. With an older main, the transcript this
    /// request already downloaded when it holds them all, else every entry
    /// again.
    async fn get_entries(
        &self,
        session_id: &str,
        entry_ids: &[String],
    ) -> Result<Vec<SessionEntry>, StoreError> {
        if let Some(entries) = remembered_transcript(session_id) {
            let picked = pick_entries(&entries, entry_ids);
            if picked.len() == entry_ids.len() {
                return Ok(picked);
            }
        }
        let Some(v) = self
            .call_if_served(
                store_protocol::GET_ENTRIES,
                json!({ "session_id": session_id, "entry_ids": entry_ids }),
            )
            .await?
        else {
            let entries = Arc::new(self.list_entries(session_id).await?);
            let picked = pick_entries(&entries, entry_ids);
            remember_transcript(session_id, entries);
            return Ok(picked);
        };
        let entries = v
            .get("entries")
            .cloned()
            .ok_or_else(|| StoreError("bridge get_entries response missing `entries`".into()))?;
        Self::parse(store_protocol::GET_ENTRIES, entries)
    }

    async fn delete_entries(&self, session_id: &str) -> Result<(), StoreError> {
        forget_transcript(session_id);
        self.call(
            store_protocol::DELETE_ENTRIES,
            json!({ "session_id": session_id }),
        )
        .await
        .map(|_| ())
    }

    async fn get_active_leaf(&self, session_id: &str) -> Result<Option<String>, StoreError> {
        let v = self
            .call(
                store_protocol::GET_ACTIVE_LEAF,
                json!({ "session_id": session_id }),
            )
            .await?;
        match v.get("entry_id") {
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(Value::Null) | None => Ok(None),
            Some(other) => Err(StoreError(format!(
                "bridge get_active_leaf returned malformed entry_id: {other}"
            ))),
        }
    }

    async fn set_active_leaf(&self, session_id: &str, entry_id: &str) -> Result<(), StoreError> {
        self.call(
            store_protocol::SET_ACTIVE_LEAF,
            json!({ "session_id": session_id, "entry_id": entry_id }),
        )
        .await
        .map(|_| ())
    }

    async fn delete_active_leaf(&self, session_id: &str) -> Result<(), StoreError> {
        self.call(
            store_protocol::DELETE_ACTIVE_LEAF,
            json!({ "session_id": session_id }),
        )
        .await
        .map(|_| ())
    }

    async fn put_attachment(&self, meta: &AttachmentMeta, bytes: &[u8]) -> Result<(), StoreError> {
        self.call(
            store_protocol::PUT_ATTACHMENT,
            json!({ "meta": meta, "data": BASE64.encode(bytes) }),
        )
        .await
        .map(|_| ())
    }

    /// Named by the main, in one step with the write. An older main names
    /// nothing: numbered here, from what it lists just before.
    async fn add_attachment(
        &self,
        meta: &AttachmentMeta,
        bytes: Vec<u8>,
    ) -> Result<String, StoreError> {
        let reply = self
            .call_if_served(
                store_protocol::ADD_ATTACHMENT,
                json!({ "meta": meta, "data": BASE64.encode(&bytes) }),
            )
            .await?;
        let Some(reply) = reply else {
            return add_by_listing(self, meta, &bytes).await;
        };
        let added: store_protocol::AddedResponse =
            Self::parse(store_protocol::ADD_ATTACHMENT, reply)?;
        Ok(added.name)
    }

    async fn get_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        self.read_attachment(session_id, attachment_id, 0, u64::MAX)
            .await
    }

    async fn get_attachment_up_to(
        &self,
        session_id: &str,
        attachment_id: &str,
        most: u64,
    ) -> Result<Option<(AttachmentMeta, Option<Vec<u8>>)>, StoreError> {
        self.read_pieces(session_id, attachment_id, (0, u64::MAX), most)
            .await
    }

    async fn read_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
        offset: u64,
        length: u64,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        let found = self
            .read_pieces(session_id, attachment_id, (offset, length), u64::MAX)
            .await?;
        Ok(found.map(|(meta, bytes)| (meta, bytes.unwrap_or_default())))
    }

    /// The main copies its own file; an older one sends it here and back.
    async fn copy_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
        to_session: &str,
    ) -> Result<bool, StoreError> {
        let reply = self
            .call_if_served(
                store_protocol::COPY_ATTACHMENT,
                json!({
                    "session_id": session_id, "attachment_id": attachment_id,
                    "to_session": to_session,
                }),
            )
            .await?;
        match reply {
            Some(reply) => flag(store_protocol::COPY_ATTACHMENT, &reply, "copied"),
            None => copy_in_memory(self, session_id, attachment_id, to_session).await,
        }
    }

    async fn list_attachments(&self, session_id: &str) -> Result<Vec<AttachmentMeta>, StoreError> {
        let v = self
            .call(
                store_protocol::LIST_ATTACHMENTS,
                json!({ "session_id": session_id }),
            )
            .await?;
        let attachments = v.get("attachments").cloned().ok_or_else(|| {
            StoreError("bridge list_attachments response missing `attachments`".into())
        })?;
        Self::parse(store_protocol::LIST_ATTACHMENTS, attachments)
    }

    async fn delete_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<bool, StoreError> {
        let v = self
            .call(
                store_protocol::DELETE_ATTACHMENT,
                json!({ "session_id": session_id, "attachment_id": attachment_id }),
            )
            .await?;
        flag(store_protocol::DELETE_ATTACHMENT, &v, "deleted")
    }

    async fn delete_attachments(&self, session_id: &str) -> Result<(), StoreError> {
        self.call(
            store_protocol::DELETE_ATTACHMENTS,
            json!({ "session_id": session_id }),
        )
        .await
        .map(|_| ())
    }

    async fn create_upload(
        &self,
        upload: &StagedUpload,
    ) -> Result<Option<StartedUpload>, StoreError> {
        let reply = self
            .call_if_served(store_protocol::CREATE_UPLOAD, json!({ "upload": upload }))
            .await?;
        reply.map_or(Ok(None), |reply| {
            Self::parse(store_protocol::CREATE_UPLOAD, reply)
        })
    }

    async fn list_uploads(
        &self,
        session_id: Option<&str>,
    ) -> Result<Vec<StagedUpload>, StoreError> {
        let Some(v) = self
            .call_if_served(
                store_protocol::LIST_UPLOADS,
                json!({ "session_id": session_id }),
            )
            .await?
        else {
            return Ok(Vec::new());
        };
        let uploads = v
            .get("uploads")
            .cloned()
            .ok_or_else(|| StoreError("bridge list_uploads response missing `uploads`".into()))?;
        Self::parse(store_protocol::LIST_UPLOADS, uploads)
    }

    /// Piece by piece ([`PIECE_BYTES`] a call). When a call fails halfway,
    /// the main keeps the pieces before it, and the whole chunk sent again
    /// goes on from there.
    async fn append_upload(
        &self,
        session_id: &str,
        upload_id: &str,
        offset: u64,
        bytes: Vec<u8>,
        now: i64,
    ) -> Result<Option<AppendedUpload>, StoreError> {
        let mut sent = 0;
        loop {
            let piece = &bytes[sent..bytes.len().min(sent + PIECE_BYTES)];
            let reply = self
                .call(
                    store_protocol::APPEND_UPLOAD,
                    json!({
                        "session_id": session_id, "upload_id": upload_id,
                        "offset": offset.saturating_add(sent as u64),
                        "data": BASE64.encode(piece), "now": now,
                    }),
                )
                .await?;
            let appended: Option<AppendedUpload> =
                Self::parse(store_protocol::APPEND_UPLOAD, reply)?;
            sent += piece.len();
            if sent == bytes.len() || !appended.as_ref().is_some_and(|a| a.accepted) {
                return Ok(appended);
            }
        }
    }

    async fn finish_upload(
        &self,
        session_id: &str,
        upload_id: &str,
        sha256: Option<&str>,
        now: i64,
    ) -> Result<FinishedUpload, StoreError> {
        let v = self
            .call(
                store_protocol::FINISH_UPLOAD,
                json!({
                    "session_id": session_id, "upload_id": upload_id,
                    "sha256": sha256, "now": now,
                }),
            )
            .await?;
        Self::parse(store_protocol::FINISH_UPLOAD, v)
    }

    async fn delete_upload(&self, session_id: &str, upload_id: &str) -> Result<bool, StoreError> {
        let v = self
            .call(
                store_protocol::DELETE_UPLOAD,
                json!({ "session_id": session_id, "upload_id": upload_id }),
            )
            .await?;
        flag(store_protocol::DELETE_UPLOAD, &v, "deleted")
    }

    /// The main stats its own files: a bridge never guesses a size. Asked
    /// page by page, [`store_protocol::STORED_SIZES_MAX_IDS`] ids a call.
    async fn stored_sizes(
        &self,
        session_ids: &[String],
    ) -> Result<std::collections::HashMap<String, StoredSize>, StoreError> {
        let mut all = std::collections::HashMap::with_capacity(session_ids.len());
        for page in session_ids.chunks(store_protocol::STORED_SIZES_MAX_IDS) {
            let v = self
                .call(store_protocol::STORED_SIZES, json!({ "session_ids": page }))
                .await?;
            let sizes = v
                .get("sizes")
                .cloned()
                .ok_or_else(|| StoreError("bridge stored_sizes response missing `sizes`".into()))?;
            let sizes: std::collections::HashMap<String, StoredSize> =
                Self::parse(store_protocol::STORED_SIZES, sizes)?;
            all.extend(sizes);
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_sdk::{InitOptions, register_worker};

    /// An unreachable main must surface as a storage error (which the
    /// service maps to `session/storage`) — never a panic or a hang.
    #[tokio::test]
    async fn unreachable_remote_maps_to_storage_error() {
        // Port 9 (discard) — nothing listens there.
        let remote = Arc::new(register_worker("ws://127.0.0.1:9", InitOptions::default()));
        let store = BridgeStore::new(remote.clone(), 300);
        let err = store.get_meta("s_x").await.unwrap_err();
        assert!(
            err.0.contains("session::store::get-meta"),
            "error should name the failing protocol call: {}",
            err.0
        );
        let session_err: crate::error::SessionError = err.into();
        assert_eq!(session_err.code(), "session/storage");
        remote.shutdown_async().await;
    }

    /// A main served by an [`crate::store::FsStore`]; `legacy` answers
    /// `function_not_found` for the functions added after `list-entries`,
    /// as a main from before them does. Records every function called.
    struct FakeMain {
        store: Arc<crate::store::FsStore>,
        legacy: bool,
        calls: std::sync::Mutex<Vec<String>>,
    }

    impl FakeMain {
        fn over(dir: &tempfile::TempDir, legacy: bool) -> Arc<Self> {
            Arc::new(Self {
                store: Arc::new(crate::store::FsStore::new(dir.path()).unwrap()),
                legacy,
                calls: Default::default(),
            })
        }

        /// The functions called since the last time, each with its count.
        fn called(&self) -> std::collections::BTreeMap<String, usize> {
            let mut counts = std::collections::BTreeMap::new();
            for call in std::mem::take(&mut *self.calls.lock().unwrap()) {
                let name = call.rsplit("::").next().unwrap().to_string();
                *counts.entry(name).or_default() += 1;
            }
            counts
        }

        /// The protocol's own answer to an attachment or upload function of a
        /// main of today.
        async fn attachments(
            &self,
            id: &str,
            payload: &Value,
        ) -> Option<Result<Value, iii_sdk::errors::Error>> {
            async fn answer<Req, Resp, Fut>(
                main: &FakeMain,
                payload: &Value,
                function: impl Fn(Arc<dyn SessionStore>, Req) -> Fut,
            ) -> Option<Result<Value, iii_sdk::errors::Error>>
            where
                Req: serde::de::DeserializeOwned,
                Resp: serde::Serialize,
                Fut: Future<Output = Result<Resp, iii_sdk::errors::Error>>,
            {
                let req = serde_json::from_value(payload.clone()).unwrap();
                let reply = function(main.store.clone(), req).await;
                Some(reply.map(|reply| json!(reply)))
            }
            use store_protocol as sp;
            match id {
                sp::GET_ATTACHMENT => answer(self, payload, sp::get_attachment).await,
                sp::ADD_ATTACHMENT => answer(self, payload, sp::add_attachment).await,
                sp::READ_ATTACHMENT => answer(self, payload, sp::read_attachment).await,
                sp::COPY_ATTACHMENT => answer(self, payload, sp::copy_attachment).await,
                sp::CREATE_UPLOAD => answer(self, payload, sp::create_upload).await,
                sp::LIST_UPLOADS => answer(self, payload, sp::list_uploads).await,
                sp::APPEND_UPLOAD => answer(self, payload, sp::append_upload).await,
                sp::FINISH_UPLOAD => answer(self, payload, sp::finish_upload).await,
                sp::DELETE_UPLOAD => answer(self, payload, sp::delete_upload).await,
                _ => None,
            }
        }
    }

    #[async_trait]
    impl Remote for FakeMain {
        async fn call(&self, request: CallRequest) -> Result<Value, iii_sdk::errors::Error> {
            use iii_sdk::errors::Error;
            let id = request.function_id;
            self.calls.lock().unwrap().push(id.clone());
            let failed = |e: StoreError| Error::Handler(e.0);
            if !self.legacy
                && let Some(reply) = self.attachments(&id, &request.payload).await
            {
                return reply;
            }
            let field = |name: &str| request.payload[name].as_str().unwrap_or_default();
            let session_id = field("session_id").to_string();
            let reply = match id.as_str() {
                store_protocol::GET_META => {
                    json!(self.store.get_meta(&session_id).await.map_err(failed)?)
                }
                store_protocol::PUT_META => {
                    let meta = serde_json::from_value(request.payload["meta"].clone()).unwrap();
                    self.store.put_meta(&meta).await.map_err(failed)?;
                    Value::Null
                }
                store_protocol::LIST_ATTACHMENTS => json!({
                    "attachments": self.store.list_attachments(&session_id).await.map_err(failed)?
                }),
                store_protocol::PUT_ATTACHMENT => {
                    let meta = serde_json::from_value(request.payload["meta"].clone()).unwrap();
                    let bytes = BASE64.decode(field("data")).unwrap();
                    self.store
                        .put_attachment(&meta, &bytes)
                        .await
                        .map_err(failed)?;
                    Value::Null
                }
                store_protocol::GET_ATTACHMENT => json!(
                    self.store
                        .get_attachment(&session_id, field("attachment_id"))
                        .await
                        .map_err(failed)?
                        .map(|(meta, bytes)| json!({ "meta": meta, "data": BASE64.encode(bytes) }))
                ),
                store_protocol::LIST_ENTRIES => json!({
                    "entries": self.store.list_entries(&session_id).await.map_err(failed)?
                }),
                store_protocol::PUT_ENTRY => {
                    let entry: SessionEntry =
                        serde_json::from_value(request.payload["entry"].clone()).unwrap();
                    self.store
                        .put_entry(&session_id, &entry)
                        .await
                        .map_err(failed)?;
                    Value::Null
                }
                store_protocol::LIST_ENTRY_SUMMARIES if !self.legacy => serde_json::to_value(
                    store_protocol::entry_summaries(&*self.store, &session_id)
                        .await
                        .map_err(failed)?,
                )
                .unwrap(),
                store_protocol::GET_ENTRIES if !self.legacy => {
                    let req = serde_json::from_value(request.payload).unwrap();
                    serde_json::to_value(
                        store_protocol::entries_by_id(&*self.store, &req)
                            .await
                            .map_err(failed)?,
                    )
                    .unwrap()
                }
                store_protocol::CHANGES if !self.legacy => {
                    let req: store_protocol::StoredChangesRequest =
                        serde_json::from_value(request.payload).unwrap();
                    let answer = self.store.changes(req.since.as_deref(), req.limit).await;
                    serde_json::to_value(answer.map_err(failed)?).unwrap()
                }
                _ => {
                    return Err(Error::Remote {
                        code: "function_not_found".into(),
                        message: "Function not found".into(),
                        stacktrace: None,
                    });
                }
            };
            Ok(reply)
        }
    }

    /// A main that refuses this one function must not cost a client its list.
    #[tokio::test]
    async fn a_refused_changes_call_says_reset() {
        struct Refuses;
        #[async_trait]
        impl Remote for Refuses {
            async fn call(&self, _: CallRequest) -> Result<Value, iii_sdk::errors::Error> {
                Err(iii_sdk::errors::Error::Remote {
                    code: "forbidden".into(),
                    message: "not allowed".into(),
                    stacktrace: None,
                })
            }
        }
        let bridge = BridgeStore {
            remote: Arc::new(Refuses),
            timeout_ms: 1_000,
        };
        let answer = bridge.changes(None, 0).await.unwrap();
        assert_eq!(answer, ChangesResponse::cannot_tell());
        assert!(bridge.list_metas().await.is_err());
    }

    /// The main numbers the changes, whichever instance made them. An older
    /// main can't: a client of this bridge lists everything, as before.
    #[tokio::test]
    async fn changes_come_from_the_main() {
        for legacy in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let main = Arc::new(FakeMain {
                store: crate::store::FsStore::new(dir.path()).unwrap().into(),
                legacy,
                calls: Default::default(),
            });
            let bridge = BridgeStore {
                remote: main.clone(),
                timeout_ms: 1_000,
            };
            let first = bridge.changes(None, 10).await.unwrap();
            assert!(first.reset);
            assert_eq!(first.cursor.is_none(), legacy);

            let meta: SessionMeta = serde_json::from_value(json!({
                "session_id": "s_1", "title": "t", "description": "", "status": "idle",
                "created_at": 1, "updated_at": 1, "message_count": 0
            }))
            .unwrap();
            main.store.put_meta(&meta).await.unwrap();
            let next = bridge.changes(first.cursor.as_deref(), 10).await.unwrap();
            assert_eq!(next.reset, legacy);
            assert_eq!(next.sessions, if legacy { vec![] } else { vec![meta] });
        }
    }

    /// A page read (summaries, then the page's bodies) used to download the
    /// whole transcript twice. Against a main serving the targeted
    /// functions it downloads none of it; against an older main it falls
    /// back to `list-entries` with the same result.
    #[tokio::test]
    async fn a_page_read_asks_the_main_for_only_what_it_needs() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::FsStore::new(dir.path()).unwrap();
        let meta: SessionMeta = serde_json::from_value(json!({
            "session_id": "s_1", "title": "t", "description": "", "status": "idle",
            "created_at": 1, "updated_at": 1, "message_count": 0
        }))
        .unwrap();
        store.put_meta(&meta).await.unwrap();
        for (id, parent) in [("e_1", None), ("e_2", Some("e_1")), ("e_3", Some("e_2"))] {
            let entry: SessionEntry = serde_json::from_value(json!({
                "kind": "message", "id": id, "parent_id": parent, "timestamp": 1,
                "message": { "role": "user", "timestamp": 1,
                    "content": [{ "type": "text", "text": id }] }
            }))
            .unwrap();
            store.put_entry("s_1", &entry).await.unwrap();
        }
        let expected_summaries = {
            let mut all = store.list_entry_summaries("s_1").await.unwrap();
            all.sort_by(|a, b| a.id.cmp(&b.id));
            all
        };
        drop(store);
        let page = vec!["e_3".to_string(), "nope".to_string(), "e_1".to_string()];

        for legacy in [false, true] {
            let main = Arc::new(FakeMain {
                store: Arc::new(crate::store::FsStore::new(dir.path()).unwrap()),
                legacy,
                calls: Default::default(),
            });
            let bridge = BridgeStore {
                remote: main.clone(),
                timeout_ms: 1_000,
            };
            let (mut summaries, bodies) = request_scope(async {
                let summaries = bridge.list_entry_summaries("s_1").await.unwrap();
                (summaries, bridge.get_entries("s_1", &page).await.unwrap())
            })
            .await;
            summaries.sort_by(|a, b| a.id.cmp(&b.id));

            let ids: Vec<&str> = summaries.iter().map(|s| &*s.id).collect();
            assert_eq!(ids, ["e_1", "e_2", "e_3"], "legacy: {legacy}");
            assert_eq!(
                bodies.iter().map(SessionEntry::id).collect::<Vec<_>>(),
                ["e_3", "e_1"],
                "legacy: {legacy}"
            );
            let calls = main.calls.lock().unwrap().clone();
            let full_reads = calls
                .iter()
                .filter(|c| c.as_str() == store_protocol::LIST_ENTRIES)
                .count();
            if legacy {
                // The page names an id the downloaded transcript lacks, so
                // the main is asked again in case it was written since; a
                // page the transcript holds is read once (see the next test).
                assert_eq!(full_reads, 2, "{calls:?}");
            } else {
                assert_eq!(full_reads, 0, "{calls:?}");
                assert_eq!(summaries, expected_summaries, "sizes come from the main");
            }
        }
    }

    fn message(id: &str, parent: Option<&str>) -> SessionEntry {
        serde_json::from_value(json!({
            "kind": "message", "id": id, "parent_id": parent, "timestamp": 1,
            "message": { "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": id }] }
        }))
        .unwrap()
    }

    /// Against an older main, a request's body reads reuse the transcript
    /// its summary read downloaded, until the request writes an entry of
    /// that session; another request downloads its own.
    #[tokio::test]
    async fn an_older_main_is_read_once_per_request_until_it_writes() {
        let dir = tempfile::tempdir().unwrap();
        let main = Arc::new(FakeMain {
            store: Arc::new(crate::store::FsStore::new(dir.path()).unwrap()),
            legacy: true,
            calls: Default::default(),
        });
        main.store
            .put_entry("s_1", &message("e_1", None))
            .await
            .unwrap();
        let bridge = BridgeStore {
            remote: main.clone(),
            timeout_ms: 1_000,
        };
        let full_reads = || {
            main.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.as_str() == store_protocol::LIST_ENTRIES)
                .count()
        };
        let ids = |entries: Vec<SessionEntry>| -> Vec<String> {
            entries.iter().map(|e| e.id().to_string()).collect()
        };
        let both = vec!["e_1".to_string(), "e_2".to_string()];

        request_scope(async {
            bridge.list_entry_summaries("s_1").await.unwrap();
            let first = ["e_1".to_string()];
            assert_eq!(
                ids(bridge.get_entries("s_1", &first).await.unwrap()),
                ["e_1"]
            );
            assert_eq!(
                ids(bridge.get_entries("s_1", &first).await.unwrap()),
                ["e_1"]
            );
            assert_eq!(full_reads(), 1);

            bridge
                .put_entry("s_1", &message("e_2", Some("e_1")))
                .await
                .unwrap();
            assert_eq!(
                ids(bridge.get_entries("s_1", &both).await.unwrap()),
                ["e_1", "e_2"],
                "a request reads its own write"
            );
            assert_eq!(full_reads(), 2);
        })
        .await;

        request_scope(async {
            bridge.get_entries("s_1", &both).await.unwrap();
        })
        .await;
        assert_eq!(full_reads(), 3, "a new request downloads again");
    }

    fn service_over(main: &Arc<FakeMain>) -> crate::service::SessionService {
        let bridge = BridgeStore {
            remote: main.clone(),
            timeout_ms: 1_000,
        };
        crate::service::SessionService::new(Arc::new(bridge), &Default::default())
    }

    fn typed<T: serde::de::DeserializeOwned>(value: Value) -> T {
        serde_json::from_value(value).unwrap()
    }

    /// Two and a half pieces: what a chunk and a read are cut into.
    fn some_bytes() -> Vec<u8> {
        (0..PIECE_BYTES * 5 / 2).map(|i| (i % 251) as u8).collect()
    }

    #[tokio::test]
    async fn an_upload_through_a_bridge_moves_in_pieces_and_is_kept_by_the_main() {
        let dir = tempfile::tempdir().unwrap();
        let main = FakeMain::over(&dir, false);
        let service = service_over(&main);
        service
            .ensure(typed(json!({ "session_id": "s_1" })))
            .await
            .unwrap();
        let bytes = some_bytes();
        let started = service
            .upload_start(typed(json!({
                "session_id": "s_1", "name": "a.bin", "mime": "", "size": bytes.len()
            })))
            .await
            .unwrap();
        let id = started.upload_id;
        let chunk = |offset: usize, bytes: &[u8]| {
            service.upload_chunk(typed(json!({
                "session_id": "s_1", "upload_id": id, "offset": offset,
                "data": BASE64.encode(bytes),
            })))
        };
        // The connection dropped after the first piece of the chunk: sent
        // again whole, it goes on from the second.
        let first = bytes[..PIECE_BYTES].to_vec();
        main.store
            .append_upload("s_1", &id, 0, first, 1)
            .await
            .unwrap();
        main.called();
        let progress = chunk(0, &bytes).await.unwrap();
        assert_eq!(progress.received, bytes.len() as u64);
        assert_eq!(main.called(), [("append-upload".to_string(), 3)].into());
        let refused = chunk(5, b"other").await.unwrap_err();
        assert_eq!(refused.code(), "session/upload_offset_mismatch");

        let finish = json!({ "session_id": "s_1", "upload_id": id });
        let done = service.upload_finish(typed(finish)).await.unwrap();
        let attachment_id = done.attachment.attachment_id;
        let kept = main.store.get_attachment("s_1", &attachment_id).await;
        assert!(kept.unwrap().unwrap().1 == bytes);

        // Read back in as many pieces, or only the one asked for.
        let get = |fields: Value| {
            let mut req = json!({ "session_id": "s_1", "attachment_id": attachment_id });
            req.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            service.get_attachment(typed(req))
        };
        main.called();
        let whole = get(json!({})).await.unwrap().unwrap();
        assert!(whole.data == Some(BASE64.encode(&bytes)));
        assert_eq!(main.called()["read-attachment"], 3);
        let piece = get(json!({ "offset": 7, "length": 9 })).await;
        assert_eq!(
            piece.unwrap().unwrap().data,
            Some(BASE64.encode(&bytes[7..16]))
        );
        assert_eq!(main.called(), [("read-attachment".to_string(), 1)].into());

        // A copy never leaves the main.
        let bridge = BridgeStore {
            remote: main.clone(),
            timeout_ms: 1_000,
        };
        let copied = bridge.copy_attachment("s_1", &attachment_id, "s_2").await;
        assert!(copied.unwrap());
        assert_eq!(main.called(), [("copy-attachment".to_string(), 1)].into());

        let started = service
            .upload_start(typed(json!({
                "session_id": "s_1", "name": "a.bin", "mime": "", "size": 1
            })))
            .await
            .unwrap();
        assert_eq!(started.name, "a-2.bin");
        let abort = json!({ "session_id": "s_1", "upload_id": started.upload_id });
        let aborted = service.upload_abort(typed(abort)).await.unwrap();
        assert!(aborted.aborted);
    }

    #[tokio::test]
    async fn an_older_main_keeps_small_files_and_refuses_an_upload_in_parts() {
        let dir = tempfile::tempdir().unwrap();
        let main = FakeMain::over(&dir, true);
        let service = service_over(&main);
        service
            .ensure(typed(json!({ "session_id": "s_1" })))
            .await
            .unwrap();
        let bytes = some_bytes();
        let put = || {
            service.put_attachment(typed(json!({
                "session_id": "s_1", "name": "a.bin", "mime": "", "data": BASE64.encode(&bytes),
            })))
        };
        let first = put().await.unwrap().attachment;
        let second = put().await.unwrap().attachment;
        assert_eq!(second.name, "a-2.bin");
        // Only the metadata: its file is not sent here for that.
        main.called();
        let get = json!({
            "session_id": "s_1", "attachment_id": second.attachment_id, "include_data": false
        });
        let read = service.get_attachment(typed(get)).await.unwrap().unwrap();
        assert_eq!(read.attachment, second);
        assert!(!main.called().contains_key("get-attachment"));
        let refused = service
            .upload_start(typed(json!({
                "session_id": "s_1", "name": "b.bin", "mime": "", "size": 1
            })))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "session/uploads_unavailable");

        for (fields, data) in [
            (json!({}), &bytes[..]),
            (json!({ "offset": 7, "length": 9 }), &bytes[7..16]),
        ] {
            let mut req = json!({ "session_id": "s_1", "attachment_id": first.attachment_id });
            req.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            let read = service.get_attachment(typed(req)).await.unwrap().unwrap();
            assert!(read.data == Some(BASE64.encode(data)));
        }
        let bridge = BridgeStore {
            remote: main.clone(),
            timeout_ms: 1_000,
        };
        let id = &first.attachment_id;
        assert!(bridge.copy_attachment("s_1", id, "s_2").await.unwrap());
        let copy = main.store.get_attachment("s_2", id).await.unwrap().unwrap();
        assert!(copy.0.session_id == "s_2" && copy.1 == bytes);

        // It fails the whole listing for one file that does not read: the
        // next file is stored all the same, under the name asked for.
        let broken = dir.path().join("attachments/s_1");
        let broken = broken.join(format!("{}.json", second.attachment_id));
        std::fs::write(broken, "").unwrap();
        assert_eq!(put().await.unwrap().attachment.name, "a.bin");
    }

    /// A main and a bridge over one store, each with its own session locks:
    /// only the store can tell which file came first.
    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn files_named_through_two_instances_at_once_get_different_names() {
        let dir = tempfile::tempdir().unwrap();
        let main = FakeMain::over(&dir, false);
        let services = [
            Arc::new(service_over(&main)),
            Arc::new(crate::service::SessionService::new(
                main.store.clone(),
                &Default::default(),
            )),
        ];
        let session = json!({ "session_id": "s_1" });
        services[0].ensure(typed(session.clone())).await.unwrap();
        let tasks: Vec<_> = (0..200)
            .map(|i| {
                let service = services[i % 2].clone();
                // As many uploads as may be open; both kinds from both sides.
                let in_parts = i % 14 < 2;
                tokio::spawn(async move {
                    let name = if i % 4 < 2 { "a.txt" } else { "A.TXT" };
                    if in_parts {
                        let start = json!({
                            "session_id": "s_1", "name": name, "mime": "", "size": 1
                        });
                        service.upload_start(typed(start)).await.unwrap().name
                    } else {
                        let put = json!({
                            "session_id": "s_1", "name": name, "mime": "", "data": "eA=="
                        });
                        let put = service.put_attachment(typed(put)).await.unwrap();
                        put.attachment.name
                    }
                })
            })
            .collect();
        let mut told = Vec::new();
        for task in tasks {
            told.push(task.await.unwrap());
        }
        told.sort();
        // What each caller was told is what the store has.
        let uploads = main.store.list_uploads(None).await.unwrap();
        assert_eq!(uploads.len(), 30);
        let stored = main.store.list_attachments("s_1").await.unwrap();
        let mut kept: Vec<String> = uploads.into_iter().map(|upload| upload.name).collect();
        kept.extend(stored.into_iter().map(|meta| meta.name));
        kept.sort();
        assert_eq!(told, kept);
        let different: std::collections::BTreeSet<String> =
            told.iter().map(|name| name.to_lowercase()).collect();
        assert_eq!(different.len(), 200, "{told:?}");

        // One start sent again and again, on both sides: one upload.
        let session = json!({ "session_id": "s_2" });
        services[0].ensure(typed(session)).await.unwrap();
        let tasks: Vec<_> = (0..40)
            .map(|i| {
                let service = services[i % 2].clone();
                tokio::spawn(async move {
                    let start = json!({
                        "session_id": "s_2", "name": "a", "mime": "", "size": 1, "client_key": "k"
                    });
                    service.upload_start(typed(start)).await.unwrap().upload_id
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(main.store.list_uploads(Some("s_2")).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_file_through_a_bridge_takes_one_call() {
        let dir = tempfile::tempdir().unwrap();
        let main = FakeMain::over(&dir, false);
        let service = service_over(&main);
        let session = json!({ "session_id": "s_1" });
        service.ensure(typed(session)).await.unwrap();
        let mut put = json!({ "session_id": "s_1", "name": "a", "mime": "", "data": "eA==" });
        service.put_attachment(typed(put.clone())).await.unwrap();
        main.called();
        let calls = |name: &str| std::collections::BTreeMap::from([(name.to_string(), 1)]);
        let and_meta = |name: &str| {
            let mut calls = calls(name);
            calls.insert("get-meta".into(), 1);
            calls
        };

        let done = service.put_attachment(typed(put.clone())).await.unwrap();
        assert_eq!(done.attachment.name, "a-2");
        assert_eq!(main.called(), and_meta("add-attachment"));
        put["size"] = json!(9);
        put["client_key"] = json!("k");
        let started = service.upload_start(typed(put.clone())).await.unwrap();
        assert_eq!(started.name, "a-3");
        assert_eq!(main.called(), and_meta("create-upload"));

        // The upload is the main's: its key is known on every side.
        let direct = crate::service::SessionService::new(main.store.clone(), &Default::default());
        let again = direct.upload_start(typed(put.clone())).await.unwrap();
        assert_eq!(again.upload_id, started.upload_id);

        let id = done.attachment.attachment_id;
        let get = |data: bool| {
            let get = json!({ "session_id": "s_1", "attachment_id": id, "include_data": data });
            service.get_attachment(typed(get))
        };
        for data in [true, false] {
            let read = get(data).await.unwrap().unwrap();
            assert_eq!(read.data, data.then(|| "eA==".to_string()));
            assert_eq!(main.called(), calls("read-attachment"));
        }
        // Too large for one message: told by the first piece, not the last.
        let mut large = main
            .store
            .get_attachment("s_1", &id)
            .await
            .unwrap()
            .unwrap();
        large.0.size = store_protocol::tests::OVER_ONE_MESSAGE;
        main.store.put_attachment(&large.0, &large.1).await.unwrap();
        let refused = get(true).await.unwrap_err();
        assert_eq!(refused.code(), "session/attachment_too_large");
        assert_eq!(main.called(), calls("read-attachment"));
    }

    /// A bridge from before the main named files sends the name it was given
    /// and never reads the reply. It cannot be told another, so its file keeps
    /// that one, as its caller believes; every later file goes around it.
    #[tokio::test]
    async fn an_older_bridges_file_keeps_the_name_its_caller_was_told() {
        let dir = tempfile::tempdir().unwrap();
        let main = FakeMain::over(&dir, false);
        let service = service_over(&main);
        let session = json!({ "session_id": "s_1" });
        service.ensure(typed(session)).await.unwrap();
        let put = || {
            let put = json!({ "session_id": "s_1", "name": "a", "mime": "", "data": "eA==" });
            service.put_attachment(typed(put))
        };
        let mut meta = put().await.unwrap().attachment;
        for id in ["a_old", "a_older"] {
            meta.attachment_id = id.into();
            let request = CallRequest {
                function_id: store_protocol::PUT_ATTACHMENT.into(),
                payload: json!({ "meta": meta, "data": "eA==" }),
                action: None,
                timeout_ms: None,
            };
            main.call(request).await.unwrap();
        }
        assert_eq!(put().await.unwrap().attachment.name, "a-2");
        let stored = main.store.list_attachments("s_1").await.unwrap();
        let mut names: Vec<&str> = stored.iter().map(|meta| meta.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["a", "a", "a", "a-2"]);
    }
}
