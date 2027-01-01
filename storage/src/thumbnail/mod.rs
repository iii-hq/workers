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
use futures_util::FutureExt;
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use threads::Threads;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::time::Instant;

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

/// How far one being made is.
enum Progress {
    /// It waits for its turn, or for the bucket. Both end by themselves.
    Begun,
    /// A thread has it since then, and nothing stops that.
    Working(Instant),
    Done(Outcome),
}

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
    /// The ones being made, by name, until the work itself ends.
    making: Mutex<HashMap<String, watch::Receiver<Progress>>>,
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
    /// bucket for the object first, so what another call read is only for who
    /// can read it too.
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
                // The same name may come to mean another account's bucket.
                &backend.source(),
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
        let (progress, own) = match kept {
            Ok(Some(kept)) => {
                let done = Progress::Done(Ok(Arc::new(kept)));
                (watch::channel(done).1, false)
            }
            _ => self.make_once(&backend, &of),
        };
        // A HEAD does not ask for the right on the key an object is encrypted
        // with. Who makes the thumbnail reads all of it, the others one byte.
        if !own && head.may_need_key {
            piece(&*backend, &of, 0, 1).await?;
        }
        self.wait(&of, progress).await
    }

    /// Begin to make it, unless somebody did. Answers how far it is, and
    /// whether this call began it.
    fn make_once(
        self: &Arc<Self>,
        backend: &Arc<dyn Backend>,
        of: &Of,
    ) -> (watch::Receiver<Progress>, bool) {
        let mut making = self.making.lock().expect("thumbnails poisoned");
        if let Some(progress) = making.get(&of.name) {
            return (progress.clone(), false);
        }
        let (tell, progress) = watch::channel(Progress::Begun);
        making.insert(of.name.clone(), progress.clone());
        let (thumbnails, backend, of) = (self.clone(), backend.clone(), of.clone());
        // Of its own, so it ends for the others when the first caller is gone
        // or tired of waiting.
        tokio::spawn(async move {
            // A provider's client that panics must not leave it "being made"
            // for good.
            let made = AssertUnwindSafe(thumbnails.make(backend, &of, &tell))
                .catch_unwind()
                .await
                .unwrap_or_else(|_| Err(of.unsupported(UNREADABLE.into())));
            let mut making = thumbnails.making.lock().expect("thumbnails poisoned");
            making.remove(&of.name);
            let _ = tell.send(Progress::Done(made));
        });
        (progress, true)
    }

    async fn wait(&self, of: &Of, mut progress: watch::Receiver<Progress>) -> Outcome {
        let asked = Instant::now();
        loop {
            let until = match &*progress.borrow_and_update() {
                Progress::Done(made) => return made.clone(),
                Progress::Begun => None,
                // Who asks for one under way waits as long as the first did.
                Progress::Working(since) => Some(asked.max(*since) + self.longest),
            };
            let news = progress.changed();
            let news = match until {
                None => news.await,
                Some(until) => match tokio::time::timeout_at(until, news).await {
                    Ok(news) => news,
                    Err(_) => return Err(self.too_long(of)),
                },
            };
            if news.is_err() {
                // The runtime is ending.
                return Err(of.unsupported(UNREADABLE.into()));
            }
        }
    }

    async fn make(
        &self,
        backend: Arc<dyn Backend>,
        of: &Of,
        tell: &watch::Sender<Progress>,
    ) -> Outcome {
        let place = self.places.clone().acquire_owned();
        let Ok(Ok(place)) = tokio::time::timeout(self.longest_wait, place).await else {
            return Err(StorageError::ThumbnailBusy {
                retry_after_seconds: 5,
            });
        };
        let since = Instant::now();
        let ready = tokio::time::timeout(self.longest, self.read(&*backend, of)).await;
        let (bytes, memory) = ready.unwrap_or_else(|_| Err(self.too_long(of)))?;
        let (cache, name, etag, edge) = (
            self.cache.clone(),
            of.name.clone(),
            of.etag.clone(),
            of.edge,
        );
        let made = self.threads.run(move || {
            // Held here, on the thread that does the work: whoever waits may
            // give up, and the work goes on.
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
        let _ = tell.send(Progress::Working(since));
        made.await
            // A decoder that panics met bytes it was not made for.
            .unwrap_or_else(|_| Err(UNREADABLE.to_string()))
            .map_err(|reason| of.unsupported(reason))
    }

    /// The picture's bytes, and the memory it takes to open them.
    async fn read(
        &self,
        backend: &dyn Backend,
        of: &Of,
    ) -> Result<(Arc<Vec<u8>>, OwnedSemaphorePermit), StorageError> {
        let bytes = Arc::new(read(backend, of).await?);
        let (looked, edge) = (bytes.clone(), of.edge);
        let needed = self.threads.run(move || picture::memory(&looked, edge));
        let needed = needed
            .await
            .unwrap_or_else(|_| Err(UNREADABLE.to_string()))
            .map_err(|reason| of.unsupported(reason))?;
        let needed = needed.div_ceil(MIB).min(u64::from(MEMORY_MIB)) as u32;
        // Never two waiting for each other: whoever has some has all it
        // needs, and gives it back.
        let memory = self.memory.clone().acquire_many_owned(needed).await;
        Ok((bytes, memory.expect("never closed")))
    }

    fn too_long(&self, of: &Of) -> StorageError {
        StorageError::ThumbnailTimeout {
            bucket: of.bucket.clone(),
            key: of.key.clone(),
            seconds: self.longest.as_secs(),
        }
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
    let mut bytes = Vec::new();
    while (bytes.len() as u64) < of.size {
        let offset = bytes.len() as u64;
        let piece = piece(backend, of, offset, PIECE.min(of.size - offset)).await?;
        if offset == 0 {
            picture::format(&piece).map_err(|reason| of.unsupported(reason))?;
            bytes.reserve_exact(of.size as usize);
        }
        bytes.extend_from_slice(&piece);
    }
    Ok(bytes)
}

/// At most `length` bytes of the version `of` names, from `offset`.
async fn piece(
    backend: &dyn Backend,
    of: &Of,
    offset: u64,
    length: u64,
) -> Result<Vec<u8>, StorageError> {
    let failed = |error| backend_error_to_storage(error, backend.provider(), &of.bucket, &of.key);
    let piece = backend
        .get(GetReq {
            key: of.key.clone(),
            version_id: None,
            max_inline_bytes: Some(length),
            range: Some(ByteRange {
                offset,
                length: Some(length),
            }),
        })
        .await
        .map_err(failed)?;
    if piece.etag != of.etag || piece.size != of.size || piece.body.is_empty() {
        return Err(failed(BackendError::SourceChanged));
    }
    Ok(piece.body)
}

#[cfg(test)]
mod tests;
