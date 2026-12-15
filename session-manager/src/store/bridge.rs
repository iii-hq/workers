//! Bridge backend: defer every raw storage operation to a **main**
//! session-manager running on another iii instance, via its internal
//! `session::store::*` protocol (served only by authoritative/fs-mode
//! instances — see `functions::store_protocol`).
//!
//! The bridged instance keeps all domain logic, per-session locks,
//! idempotency and revision rules; the main is pure durable storage.
//! Event propagation rides the same connection (see
//! `events::RemotePublisher` / `events::attach_bridge_relay`).

use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use super::{
    CommitAppendResult, EntrySummary, SessionStore, StoreError, StoredSize, pick_entries,
    summaries_of,
};
use crate::functions::store_protocol;
use crate::types::{AttachmentMeta, SessionEntry, SessionMeta};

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
    /// transcript; an older main without the function is asked for every
    /// entry instead.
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
            return Ok(summaries_of(&self.list_entries(session_id).await?));
        };
        let summaries = v.get("summaries").cloned().ok_or_else(|| {
            StoreError("bridge list_entry_summaries response missing `summaries`".into())
        })?;
        let summaries: Vec<store_protocol::StoredEntrySummary> =
            Self::parse(store_protocol::LIST_ENTRY_SUMMARIES, summaries)?;
        Ok(summaries.into_iter().map(EntrySummary::from).collect())
    }

    /// Only the entries asked for; an older main without the function is
    /// asked for every entry instead.
    async fn get_entries(
        &self,
        session_id: &str,
        entry_ids: &[String],
    ) -> Result<Vec<SessionEntry>, StoreError> {
        let Some(v) = self
            .call_if_served(
                store_protocol::GET_ENTRIES,
                json!({ "session_id": session_id, "entry_ids": entry_ids }),
            )
            .await?
        else {
            return Ok(pick_entries(
                &self.list_entries(session_id).await?,
                entry_ids,
            ));
        };
        let entries = v
            .get("entries")
            .cloned()
            .ok_or_else(|| StoreError("bridge get_entries response missing `entries`".into()))?;
        Self::parse(store_protocol::GET_ENTRIES, entries)
    }

    async fn delete_entries(&self, session_id: &str) -> Result<(), StoreError> {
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

    async fn get_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        let v = self
            .call(
                store_protocol::GET_ATTACHMENT,
                json!({ "session_id": session_id, "attachment_id": attachment_id }),
            )
            .await?;
        if v.is_null() {
            return Ok(None);
        }
        let stored: store_protocol::StoredAttachment =
            Self::parse(store_protocol::GET_ATTACHMENT, v)?;
        let bytes = BASE64.decode(&stored.data).map_err(|e| {
            StoreError(format!(
                "bridge {} returned malformed attachment bytes: {e}",
                store_protocol::GET_ATTACHMENT
            ))
        })?;
        Ok(Some((stored.meta, bytes)))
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
        v.get("deleted")
            .and_then(|d| d.as_bool())
            .ok_or_else(|| StoreError("bridge delete_attachment response missing `deleted`".into()))
    }

    async fn delete_attachments(&self, session_id: &str) -> Result<(), StoreError> {
        self.call(
            store_protocol::DELETE_ATTACHMENTS,
            json!({ "session_id": session_id }),
        )
        .await
        .map(|_| ())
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
        store: crate::store::FsStore,
        legacy: bool,
        calls: std::sync::Mutex<Vec<String>>,
    }

    #[async_trait]
    impl Remote for FakeMain {
        async fn call(&self, request: CallRequest) -> Result<Value, iii_sdk::errors::Error> {
            use iii_sdk::errors::Error;
            let id = request.function_id;
            self.calls.lock().unwrap().push(id.clone());
            let failed = |e: StoreError| Error::Handler(e.0);
            let session_id = request.payload["session_id"].as_str().unwrap().to_string();
            let reply = match id.as_str() {
                store_protocol::LIST_ENTRIES => json!({
                    "entries": self.store.list_entries(&session_id).await.map_err(failed)?
                }),
                store_protocol::LIST_ENTRY_SUMMARIES if !self.legacy => serde_json::to_value(
                    store_protocol::entry_summaries(&self.store, &session_id)
                        .await
                        .map_err(failed)?,
                )
                .unwrap(),
                store_protocol::GET_ENTRIES if !self.legacy => {
                    let req = serde_json::from_value(request.payload).unwrap();
                    serde_json::to_value(
                        store_protocol::entries_by_id(&self.store, &req)
                            .await
                            .map_err(failed)?,
                    )
                    .unwrap()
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
                store: crate::store::FsStore::new(dir.path()).unwrap(),
                legacy,
                calls: Default::default(),
            });
            let bridge = BridgeStore {
                remote: main.clone(),
                timeout_ms: 1_000,
            };
            let mut summaries = bridge.list_entry_summaries("s_1").await.unwrap();
            summaries.sort_by(|a, b| a.id.cmp(&b.id));
            let bodies = bridge.get_entries("s_1", &page).await.unwrap();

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
                assert_eq!(full_reads, 2, "{calls:?}");
            } else {
                assert_eq!(full_reads, 0, "{calls:?}");
                assert_eq!(summaries, expected_summaries, "sizes come from the main");
            }
        }
    }
}
