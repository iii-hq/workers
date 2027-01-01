//! Test support: a store that counts its listings, the sizes it stats and
//! what it is asked of attachments, and fails to write one session's metadata
//! or to list any on demand.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use async_trait::async_trait;

use super::{CommitAppendResult, FsStore, SessionStore, StoreError, StoredSize};
use crate::types::{AttachmentMeta, SessionEntry, SessionMeta};

/// An [`FsStore`] that counts the listings a resync makes and the sessions
/// a size read stats, and notes the attachment reads.
pub(crate) struct CountingStore {
    inner: FsStore,
    list_metas: AtomicUsize,
    list_entries: AtomicUsize,
    sized: AtomicUsize,
    broken: Mutex<Option<String>>,
    lists_fail: AtomicBool,
    attachment_reads: Mutex<Vec<&'static str>>,
}

impl CountingStore {
    pub(crate) fn new(inner: FsStore) -> Self {
        Self {
            inner,
            list_metas: AtomicUsize::new(0),
            list_entries: AtomicUsize::new(0),
            sized: AtomicUsize::new(0),
            broken: Mutex::default(),
            lists_fail: AtomicBool::new(false),
            attachment_reads: Mutex::default(),
        }
    }

    /// From now on `put_meta` fails for this session, or for none.
    pub(crate) fn fail_meta_of(&self, session_id: Option<&str>) {
        *self.broken.lock().unwrap() = session_id.map(str::to_owned);
    }

    /// Whether `list_metas` fails from now on.
    pub(crate) fn fail_lists(&self, fail: bool) {
        self.lists_fail.store(fail, Ordering::SeqCst);
    }

    /// The attachment reads since the last time, by the name of each call.
    pub(crate) fn attachment_reads(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.attachment_reads.lock().unwrap())
    }

    fn read_attachments(&self, call: &'static str) {
        self.attachment_reads.lock().unwrap().push(call);
    }

    /// How many session ids `stored_sizes` was asked for so far.
    pub(crate) fn sized(&self) -> usize {
        self.sized.load(Ordering::SeqCst)
    }

    /// `(list_metas calls, list_entries calls)` so far.
    pub(crate) fn reads(&self) -> (usize, usize) {
        (
            self.list_metas.load(Ordering::SeqCst),
            self.list_entries.load(Ordering::SeqCst),
        )
    }
}

#[async_trait]
impl SessionStore for CountingStore {
    async fn get_meta(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError> {
        self.inner.get_meta(session_id).await
    }
    async fn put_meta(&self, meta: &SessionMeta) -> Result<(), StoreError> {
        if self.broken.lock().unwrap().as_ref() == Some(&meta.session_id) {
            return Err(StoreError("disk full".into()));
        }
        self.inner.put_meta(meta).await
    }
    async fn delete_meta(&self, session_id: &str) -> Result<(), StoreError> {
        self.inner.delete_meta(session_id).await
    }
    async fn list_metas(&self) -> Result<Vec<SessionMeta>, StoreError> {
        self.list_metas.fetch_add(1, Ordering::SeqCst);
        if self.lists_fail.load(Ordering::SeqCst) {
            return Err(StoreError("disk full".into()));
        }
        self.inner.list_metas().await
    }
    async fn get_entry(
        &self,
        session_id: &str,
        entry_id: &str,
    ) -> Result<Option<SessionEntry>, StoreError> {
        self.inner.get_entry(session_id, entry_id).await
    }
    async fn put_entry(&self, session_id: &str, entry: &SessionEntry) -> Result<(), StoreError> {
        self.inner.put_entry(session_id, entry).await
    }
    async fn commit_append(
        &self,
        session_id: &str,
        entry: &SessionEntry,
        parent_explicit: bool,
    ) -> Result<CommitAppendResult, StoreError> {
        self.inner
            .commit_append(session_id, entry, parent_explicit)
            .await
    }
    async fn list_entries(&self, session_id: &str) -> Result<Vec<SessionEntry>, StoreError> {
        self.list_entries.fetch_add(1, Ordering::SeqCst);
        self.inner.list_entries(session_id).await
    }
    async fn delete_entries(&self, session_id: &str) -> Result<(), StoreError> {
        self.inner.delete_entries(session_id).await
    }
    async fn get_active_leaf(&self, session_id: &str) -> Result<Option<String>, StoreError> {
        self.inner.get_active_leaf(session_id).await
    }
    async fn set_active_leaf(&self, session_id: &str, entry_id: &str) -> Result<(), StoreError> {
        self.inner.set_active_leaf(session_id, entry_id).await
    }
    async fn delete_active_leaf(&self, session_id: &str) -> Result<(), StoreError> {
        self.inner.delete_active_leaf(session_id).await
    }
    async fn put_attachment(&self, meta: &AttachmentMeta, bytes: &[u8]) -> Result<(), StoreError> {
        self.inner.put_attachment(meta, bytes).await
    }
    async fn get_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        self.read_attachments("get");
        self.inner.get_attachment(session_id, attachment_id).await
    }
    async fn get_attachment_up_to(
        &self,
        session_id: &str,
        attachment_id: &str,
        most: u64,
    ) -> Result<Option<(AttachmentMeta, Option<Vec<u8>>)>, StoreError> {
        self.read_attachments("get-up-to");
        self.inner
            .get_attachment_up_to(session_id, attachment_id, most)
            .await
    }
    async fn read_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
        offset: u64,
        length: u64,
    ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, StoreError> {
        self.read_attachments("read");
        self.inner
            .read_attachment(session_id, attachment_id, offset, length)
            .await
    }
    async fn list_attachments(&self, session_id: &str) -> Result<Vec<AttachmentMeta>, StoreError> {
        self.read_attachments("list");
        self.inner.list_attachments(session_id).await
    }
    async fn delete_attachment(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<bool, StoreError> {
        self.inner
            .delete_attachment(session_id, attachment_id)
            .await
    }
    async fn delete_attachments(&self, session_id: &str) -> Result<(), StoreError> {
        self.inner.delete_attachments(session_id).await
    }
    async fn attachment_owners(&self, attachment_id: &str) -> Result<Vec<String>, StoreError> {
        self.inner.attachment_owners(attachment_id).await
    }
    async fn stored_sizes(
        &self,
        session_ids: &[String],
    ) -> Result<std::collections::HashMap<String, StoredSize>, StoreError> {
        self.sized.fetch_add(session_ids.len(), Ordering::SeqCst);
        self.inner.stored_sizes(session_ids).await
    }
}
