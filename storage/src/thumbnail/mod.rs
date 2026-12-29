//! Light copies of pictures (`storage::thumbnail`).
//!
//! Two are made at a time, on two threads of their own. A place is held by the
//! work itself, not by the call that asked for it: a caller that gave up, or
//! a picture that took too long, leaves nothing running behind the count.

pub mod cache;
#[cfg(test)]
mod crafted;
mod headers;
mod held;
pub mod picture;
mod threads;

use crate::backend::{Backend, BackendError, ByteRange, GetReq, HeadReq};
use crate::error::{StorageError, backend_error_to_storage};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use cache::Cache;
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use threads::Threads;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

/// The largest file a thumbnail is made of.
pub const MAX_BYTES: u64 = 40 * 1000 * 1000;
/// How many are made at a time.
const AT_A_TIME: usize = 2;
/// The memory they may take together. One picture may need all of it.
const MEMORY_MIB: u32 = (picture::MAX_MEMORY / MIB) as u32;
const MIB: u64 = 1024 * 1024;
/// How long one may take, from the first byte read.
const LONGEST: Duration = Duration::from_secs(20);
/// How long a call waits for its turn. With [`LONGEST`], less than the 30
/// seconds a caller gives a call by default.
const LONGEST_WAIT: Duration = Duration::from_secs(8);
/// The bytes read at a time: what every provider answers in one call.
const PIECE: u64 = crate::handlers::INLINE_BODY_CAP;

/// A picture's light copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Thumbnail {
    /// `image/jpeg`, or `image/png` when the picture has transparency.
    pub content_type: String,
    pub body_base64: String,
    pub width: u32,
    pub height: u32,
    /// The picture's own size, turned upright as the thumbnail is.
    pub source_width: u32,
    pub source_height: u32,
    /// The version of the object it was made of.
    pub etag: String,
}

type Outcome = Result<Arc<Thumbnail>, StorageError>;

const UNREADABLE: &str = "it could not be read";

/// The object a thumbnail is made of, as its HEAD told.
#[derive(Clone)]
struct Of {
    bucket: String,
    key: String,
    etag: String,
    size: u64,
    edge: u32,
    /// The name it is kept under.
    name: String,
}

pub struct Thumbnails {
    cache: Arc<Cache>,
    places: Arc<Semaphore>,
    threads: Threads,
    /// In MiB.
    memory: Arc<Semaphore>,
    /// The ones being made, by name.
    making: Mutex<HashMap<String, watch::Receiver<Option<Outcome>>>>,
    longest: Duration,
    longest_wait: Duration,
}

impl Default for Thumbnails {
    fn default() -> Self {
        Self::new(iii_worker_paths::project_path("data/storage/thumbnails"))
    }
}

impl Thumbnails {
    /// Kept in `folder`, which is created when the first one is.
    pub fn new(folder: PathBuf) -> Self {
        Self {
            cache: Arc::new(Cache::new(folder, cache::MAX_BYTES)),
            places: Arc::new(Semaphore::new(AT_A_TIME)),
            threads: Threads::new(AT_A_TIME),
            memory: Arc::new(Semaphore::new(MEMORY_MIB as usize)),
            making: Mutex::default(),
            longest: LONGEST,
            longest_wait: LONGEST_WAIT,
        }
    }

    /// The thumbnail of `key` with its longest side at most `edge`. Asks the
    /// bucket for the object first, so a kept one is only for who can still
    /// read it.
    pub async fn get(
        self: &Arc<Self>,
        backend: Arc<dyn Backend>,
        bucket: &str,
        key: &str,
        edge: u32,
    ) -> Outcome {
        let head = backend
            .head(HeadReq {
                key: key.to_string(),
                ..Default::default()
            })
            .await
            .map_err(|error| backend_error_to_storage(error, backend.provider(), bucket, key))?;
        let of = Of {
            bucket: bucket.to_string(),
            key: key.to_string(),
            name: Cache::name(&[
                bucket,
                key,
                &head.etag,
                &head.size.to_string(),
                &head.last_modified.to_rfc3339(),
                &edge.to_string(),
            ]),
            etag: head.etag,
            size: head.size,
            edge,
        };
        if of.size == 0 {
            return Err(of.unsupported("it is empty".into()));
        }
        if of.size > MAX_BYTES {
            return Err(of.unsupported(format!(
                "it is {} MB, over {} MB",
                of.size.div_ceil(1_000_000),
                MAX_BYTES / 1_000_000
            )));
        }
        let (cache, name) = (self.cache.clone(), of.name.clone());
        let kept = tokio::task::spawn_blocking(move || cache.get(&name)).await;
        if let Ok(Some(kept)) = kept {
            return Ok(Arc::new(kept));
        }
        self.make_once(backend, of).await
    }

    /// Make it, or wait for the one who is making it already.
    async fn make_once(self: &Arc<Self>, backend: Arc<dyn Backend>, of: Of) -> Outcome {
        let mut outcome = {
            let mut making = self.making.lock().expect("thumbnails poisoned");
            match making.get(&of.name) {
                Some(outcome) => outcome.clone(),
                None => {
                    let (tell, outcome) = watch::channel(None);
                    making.insert(of.name.clone(), outcome.clone());
                    let (thumbnails, of) = (self.clone(), of.clone());
                    // Of its own, so it ends for the others when the first
                    // caller is gone.
                    tokio::spawn(async move {
                        let made = thumbnails.make(backend, &of).await;
                        let mut making = thumbnails.making.lock().expect("thumbnails poisoned");
                        making.remove(&of.name);
                        let _ = tell.send(Some(made));
                    });
                    outcome
                }
            }
        };
        match outcome.wait_for(Option::is_some).await {
            Ok(made) => made.clone().expect("waited for it"),
            // The task went without a word: it panicked.
            Err(_) => Err(of.unsupported(UNREADABLE.into())),
        }
    }

    async fn make(&self, backend: Arc<dyn Backend>, of: &Of) -> Outcome {
        let place = self.places.clone().acquire_owned();
        let Ok(Ok(place)) = tokio::time::timeout(self.longest_wait, place).await else {
            return Err(StorageError::ThumbnailBusy {
                retry_after_seconds: 5,
            });
        };
        match tokio::time::timeout(self.longest, self.read_and_shrink(backend, of, place)).await {
            Ok(made) => made,
            Err(_) => Err(StorageError::ThumbnailTimeout {
                bucket: of.bucket.clone(),
                key: of.key.clone(),
                seconds: self.longest.as_secs(),
            }),
        }
    }

    async fn read_and_shrink(
        &self,
        backend: Arc<dyn Backend>,
        of: &Of,
        place: OwnedSemaphorePermit,
    ) -> Outcome {
        let bytes = Arc::new(read(&*backend, of).await?);
        let edge = of.edge;
        let looked = bytes.clone();
        let needed = self.threads.run(move || picture::memory(&looked, edge));
        let needed = needed
            .await
            .unwrap_or_else(|_| Err(UNREADABLE.to_string()))
            .map_err(|reason| of.unsupported(reason))?;
        let needed = needed.div_ceil(MIB).min(u64::from(MEMORY_MIB)) as u32;
        // Never two waiting for each other: whoever has some has all it
        // needs, and gives it back.
        let memory = self.memory.clone().acquire_many_owned(needed).await;
        let (cache, name, etag) = (self.cache.clone(), of.name.clone(), of.etag.clone());
        let made = self.threads.run(move || {
            // Held here, on the thread that does the work: a timeout ends the
            // wait for it, not the work.
            let _held = (place, memory);
            let small = picture::shrink(&bytes, edge)?;
            if let Err(error) = cache.put(&name, &small, &etag) {
                tracing::warn!(error = %error, "a thumbnail could not be kept on disk");
            }
            Ok(Arc::new(Thumbnail {
                content_type: small.content_type.to_string(),
                body_base64: STANDARD.encode(&small.bytes),
                width: small.width,
                height: small.height,
                source_width: small.source_width,
                source_height: small.source_height,
                etag,
            }))
        });
        made.await
            // A decoder that panics met bytes it was not made for.
            .unwrap_or_else(|_| Err(UNREADABLE.to_string()))
            .map_err(|reason| of.unsupported(reason))
    }
}

impl Of {
    fn unsupported(&self, reason: String) -> StorageError {
        StorageError::ThumbnailUnsupported {
            bucket: self.bucket.clone(),
            key: self.key.clone(),
            reason,
        }
    }
}

/// The object's bytes, [`PIECE`] at a time, all of the version `of` names.
/// Stops at the first piece when it is no picture.
async fn read(backend: &dyn Backend, of: &Of) -> Result<Vec<u8>, StorageError> {
    let failed = |error| backend_error_to_storage(error, backend.provider(), &of.bucket, &of.key);
    let mut bytes = Vec::new();
    while (bytes.len() as u64) < of.size {
        let offset = bytes.len() as u64;
        let piece = backend
            .get(GetReq {
                key: of.key.clone(),
                version_id: None,
                max_inline_bytes: Some(PIECE),
                range: Some(ByteRange {
                    offset,
                    length: Some(PIECE.min(of.size - offset)),
                }),
            })
            .await
            .map_err(failed)?;
        if piece.etag != of.etag || piece.size != of.size || piece.body.is_empty() {
            return Err(failed(BackendError::SourceChanged));
        }
        if offset == 0 {
            picture::format(&piece.body).map_err(|reason| of.unsupported(reason))?;
            bytes.reserve_exact(of.size as usize);
        }
        bytes.extend_from_slice(&piece.body);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
