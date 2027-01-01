//! A bucket's client that tells [`Latest`] what was written through it.
//!
//! The one place every write of a cloud or worker bucket passes, whichever
//! function asked for it: puts, copies, moves, deletes, relay and multipart
//! uploads. A local bucket is not wrapped: its commits report themselves,
//! those of its own HTTP listener included.

use super::index::File;
use super::{Change, Latest};
use crate::backend::*;
use crate::handlers::multipart;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// How long the end of a multipart upload waits for the object's own size.
const LONGEST_HEAD: Duration = Duration::from_secs(2);

pub struct Watched {
    inner: Arc<dyn Backend>,
    writes: Writes,
}

/// Where the writes of one bucket go.
#[derive(Clone)]
struct Writes {
    bucket: String,
    /// The bucket the client was built for ([`Latest::configure`]).
    identity: u64,
    latest: Arc<Latest>,
}

impl Writes {
    /// The write of a call that `began` then and was just answered.
    fn put(
        &self,
        began: DateTime<Utc>,
        key: &str,
        etag: &str,
        size: u64,
        content_type: Option<&str>,
    ) {
        let file = File {
            key: key.into(),
            etag: etag.to_string(),
            size,
            // The provider keeps the instant to itself until the next
            // reading.
            last_modified: Utc::now(),
            content_type: content_type.map(str::to_string),
        };
        self.latest
            .wrote(&self.bucket, self.identity, Change::Put(file), began);
    }

    fn gone(&self, key: &str) {
        let at = Utc::now();
        let change = Change::Gone {
            key: key.to_string(),
            at,
        };
        self.latest.wrote(&self.bucket, self.identity, change, at);
    }
}

impl Watched {
    pub fn new(
        bucket: String,
        identity: u64,
        inner: Arc<dyn Backend>,
        latest: Arc<Latest>,
    ) -> Self {
        Self {
            inner,
            writes: Writes {
                bucket,
                identity,
                latest,
            },
        }
    }
}

// A method left to the trait's default would change what the bucket does.
#[deny(clippy::missing_trait_methods)]
#[async_trait]
impl Backend for Watched {
    async fn put(&self, req: PutReq) -> Result<PutResp, BackendError> {
        let (key, content_type) = (req.key.clone(), req.content_type.clone());
        let began = Utc::now();
        let done = self.inner.put(req).await?;
        self.writes
            .put(began, &key, &done.etag, done.size, Some(&content_type));
        Ok(done)
    }

    async fn delete(&self, req: DeleteReq) -> Result<DeleteResp, BackendError> {
        // A delete that names a version may leave another one in its place:
        // the next reading says which.
        let key = req.version_id.is_none().then(|| req.key.clone());
        let done = self.inner.delete(req).await?;
        if let Some(key) = key {
            self.writes.gone(&key);
        }
        Ok(done)
    }

    async fn delete_many(&self, keys: &[String]) -> Result<Vec<DeleteOutcome>, BackendError> {
        let outcomes = self.inner.delete_many(keys).await?;
        for outcome in outcomes.iter().filter(|outcome| outcome.result.is_ok()) {
            self.writes.gone(&outcome.key);
        }
        Ok(outcomes)
    }

    async fn copy_from(
        &self,
        source: &dyn Backend,
        req: &CopyReq,
    ) -> Result<Option<CopyResp>, BackendError> {
        let began = Utc::now();
        let done = self.inner.copy_from(source, req).await?;
        if let Some(copy) = &done {
            self.writes.put(
                began,
                &req.key,
                &copy.etag,
                copy.size,
                req.content_type.as_deref(),
            );
        }
        Ok(done)
    }

    async fn move_object(&self, req: &MoveReq) -> Result<Option<MoveResp>, BackendError> {
        let began = Utc::now();
        let done = self.inner.move_object(req).await?;
        if let Some(moved) = &done {
            self.writes
                .put(began, &req.key, &moved.etag, moved.size, None);
            if moved.source.deleted {
                self.writes.gone(&req.source_key);
            }
        }
        Ok(done)
    }

    async fn begin_relay_upload(
        &self,
        req: RelayUploadReq,
    ) -> Result<Box<dyn RelayUpload>, BackendError> {
        let (key, content_type) = (req.key.clone(), req.content_type.clone());
        Ok(Box::new(WatchedUpload {
            inner: self.inner.begin_relay_upload(req).await?,
            writes: self.writes.clone(),
            key,
            content_type,
        }))
    }

    async fn multipart_complete(
        &self,
        req: &multipart::CompleteReq,
    ) -> Result<multipart::CompleteResp, BackendError> {
        let began = Utc::now();
        let done = self.inner.multipart_complete(req).await?;
        // The sizes in the call are the caller's word: no provider looks at
        // them. The object says its own.
        let head = self.inner.head(HeadReq {
            key: req.key.clone(),
            ..HeadReq::default()
        });
        match tokio::time::timeout(LONGEST_HEAD, head).await {
            Ok(Ok(head)) => {
                self.writes.put(
                    began,
                    &req.key,
                    &head.etag,
                    head.size,
                    Some(&head.content_type),
                );
            }
            // No answer, or no right to ask: what the call said, until the
            // next reading.
            _ => {
                let size = req.parts.iter().map(|part| part.size).sum();
                self.writes.put(began, &req.key, &done.etag, size, None);
            }
        }
        Ok(done)
    }

    // The rest writes nothing.

    async fn head_bucket(&self) -> Result<(), BackendError> {
        self.inner.head_bucket().await
    }

    async fn multipart_create(
        &self,
        req: &multipart::CreateReq,
    ) -> Result<multipart::CreateResp, BackendError> {
        self.inner.multipart_create(req).await
    }

    async fn multipart_presign(
        &self,
        req: &multipart::PresignReq,
    ) -> Result<multipart::PresignResp, BackendError> {
        self.inner.multipart_presign(req).await
    }

    async fn multipart_list(
        &self,
        req: &multipart::Identity,
    ) -> Result<multipart::ListResp, BackendError> {
        self.inner.multipart_list(req).await
    }

    async fn multipart_abort(&self, req: &multipart::Identity) -> Result<(), BackendError> {
        self.inner.multipart_abort(req).await
    }

    async fn get(&self, req: GetReq) -> Result<GetResp, BackendError> {
        self.inner.get(req).await
    }

    async fn head(&self, req: HeadReq) -> Result<HeadResp, BackendError> {
        self.inner.head(req).await
    }

    async fn list(&self, req: ListReq) -> Result<ListResp, BackendError> {
        self.inner.list(req).await
    }

    async fn scan(
        &self,
        from: Option<String>,
        visit: &mut (dyn FnMut(Vec<ObjectSummary>) -> ControlFlow<Option<String>> + Send),
    ) -> Result<Option<String>, BackendError> {
        self.inner.scan(from, visit).await
    }

    async fn presign(&self, req: PresignReq) -> Result<PresignResp, BackendError> {
        self.inner.presign(req).await
    }

    async fn presign_post(&self, req: PresignPostReq) -> Result<PresignPostResp, BackendError> {
        self.inner.presign_post(req).await
    }

    fn max_put_bytes(&self) -> Option<u64> {
        self.inner.max_put_bytes()
    }

    /// The client behind it: a server-side copy looks for its own kind.
    fn as_any(&self) -> &dyn std::any::Any {
        self.inner.as_any()
    }

    fn provider(&self) -> &'static str {
        self.inner.provider()
    }

    fn source(&self) -> String {
        self.inner.source()
    }

    fn directory(&self) -> Option<&Path> {
        self.inner.directory()
    }

    fn direct_downloads(&self) -> bool {
        self.inner.direct_downloads()
    }

    async fn probe(&self) -> Result<(), ProbeFailure> {
        self.inner.probe().await
    }

    async fn ensure_bucket(&self) -> Result<bool, BackendError> {
        self.inner.ensure_bucket().await
    }
}

struct WatchedUpload {
    inner: Box<dyn RelayUpload>,
    writes: Writes,
    key: String,
    content_type: String,
}

#[deny(clippy::missing_trait_methods)]
#[async_trait]
impl RelayUpload for WatchedUpload {
    fn buffer_bytes(&self) -> u64 {
        self.inner.buffer_bytes()
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), BackendError> {
        self.inner.write(bytes).await
    }

    async fn prepare_finish(&mut self) -> Result<(), BackendError> {
        self.inner.prepare_finish().await
    }

    async fn finish(&mut self) -> Result<PutResp, BackendError> {
        let began = Utc::now();
        let done = self.inner.finish().await?;
        self.writes.put(
            began,
            &self.key,
            &done.etag,
            done.size,
            Some(&self.content_type),
        );
        Ok(done)
    }

    async fn abort(&mut self) -> Result<(), BackendError> {
        self.inner.abort().await
    }
}
