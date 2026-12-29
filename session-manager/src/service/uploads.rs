//! Attachments uploaded in parts (`session::upload-*`): an upload is opened
//! under the name and the id its attachment will have, takes the bytes in
//! order, and becomes the attachment when it is finished. A client that lost
//! the answer of a start sends it again with the same `client_key`.
//!
//! The store stages the bytes, so a client goes on after its connection
//! drops, and after this worker restarts, from the `received` it is told.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use super::{SessionService, attachment_mime, attachment_name};
use crate::error::SessionError;
use crate::functions::put_attachment::PutAttachmentResponse;
use crate::functions::upload_abort::UploadAbortResponse;
use crate::functions::upload_chunk::{UploadChunkRequest, UploadProgress};
use crate::functions::upload_finish::UploadFinishRequest;
use crate::functions::upload_start::{UploadStartRequest, UploadStartResponse};
use crate::functions::upload_status::UploadRequest;
use crate::store::{FinishedUpload, StagedUpload, StartedUpload};

/// The most bytes one `session::upload-chunk` takes: its base64 fits the
/// 16 MiB a phone's or a browser's connection carries in one message.
pub const UPLOAD_CHUNK_BYTES: usize = 8 * 1024 * 1024;

/// An upload no byte reached for this long is removed.
pub const UPLOAD_IDLE_MS: i64 = 24 * 60 * 60 * 1000;

/// The longest `client_key`.
const MAX_CLIENT_KEY_BYTES: usize = 128;

fn progress(upload: &StagedUpload) -> UploadProgress {
    UploadProgress {
        received: upload.received,
        expires_at: upload.touched_at + UPLOAD_IDLE_MS,
    }
}

fn not_found(session_id: &str, upload_id: &str) -> SessionError {
    SessionError::UploadNotFound(format!(
        "session {session_id} has no open upload {upload_id}: finished, aborted, or idle for \
         more than 24 hours; start it again with session::upload-start"
    ))
}

/// A SHA-256 as 64 hex digits.
fn checked_sha256(sha256: &str) -> Result<&str, SessionError> {
    if sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(sha256);
    }
    Err(SessionError::InvalidRequest(
        "sha256 must be the file's SHA-256 as 64 hexadecimal digits".into(),
    ))
}

impl SessionService {
    pub async fn upload_start(
        &self,
        req: UploadStartRequest,
    ) -> Result<UploadStartResponse, SessionError> {
        let name = attachment_name(&req.name)?;
        if let Some(key) = &req.client_key
            && !(1..=MAX_CLIENT_KEY_BYTES).contains(&key.len())
        {
            return Err(SessionError::InvalidRequest(format!(
                "client_key must have from 1 to {MAX_CLIENT_KEY_BYTES} bytes, not {}",
                key.len()
            )));
        }
        let limit = self.config.read().await.max_upload_bytes;
        if req.size > limit {
            return Err(SessionError::AttachmentTooLarge(format!(
                "{name} is {} bytes; an upload takes at most {limit} bytes",
                req.size
            )));
        }

        let _guard = self.lock_session(&req.session_id).await;
        self.meta_or_not_found(&req.session_id).await?;
        let asked = StagedUpload {
            upload_id: self.ids.upload_id(),
            attachment_id: self.ids.attachment_id(),
            name: name.clone(),
            asked_name: name,
            client_key: req.client_key,
            session_id: req.session_id,
            mime: attachment_mime(&req.mime),
            size: req.size,
            received: 0,
            touched_at: self.clock.now_ms(),
            finished: false,
        };
        let upload = match self.store.create_upload(&asked).await? {
            Some(StartedUpload::Open { upload }) => upload,
            Some(StartedUpload::OtherFile { upload }) => {
                return Err(SessionError::InvalidRequest(format!(
                    "client_key is already that of {} ({}, {} bytes) in this session; make one \
                     for each file",
                    upload.asked_name, upload.mime, upload.size
                )));
            }
            Some(StartedUpload::Full { open, in_session }) => {
                let place = if in_session {
                    "this session"
                } else {
                    "all sessions"
                };
                return Err(SessionError::TooManyUploads(format!(
                    "{open} uploads are open in {place}, the most there may be; finish or abort \
                     one first"
                )));
            }
            None => {
                return Err(SessionError::UploadsUnavailable(
                    "the main session-manager this one stores in is older than uploads in parts: \
                     update it, or send a small file with session::put-attachment"
                        .into(),
                ));
            }
        };
        let UploadProgress {
            received,
            expires_at,
        } = progress(&upload);
        Ok(UploadStartResponse {
            upload_id: upload.upload_id,
            name: upload.name,
            chunk_bytes: UPLOAD_CHUNK_BYTES as u64,
            received,
            expires_at,
        })
    }

    /// Takes no session lock: a file on its way must not hold up the
    /// session's messages.
    pub async fn upload_chunk(
        &self,
        req: UploadChunkRequest,
    ) -> Result<UploadProgress, SessionError> {
        let too_long = || {
            SessionError::InvalidRequest(format!(
                "a chunk takes at most {UPLOAD_CHUNK_BYTES} bytes before base64"
            ))
        };
        // Told by its length first: a huge one is refused without decoding it.
        if req.data.len() > UPLOAD_CHUNK_BYTES.div_ceil(3) * 4 {
            return Err(too_long());
        }
        let bytes = BASE64.decode(&req.data).map_err(|e| {
            SessionError::InvalidRequest(format!("chunk data is not valid base64: {e}"))
        })?;
        drop(req.data);
        if bytes.len() > UPLOAD_CHUNK_BYTES {
            return Err(too_long());
        }
        let end = req.offset.saturating_add(bytes.len() as u64);
        let limit = self.config.read().await.max_upload_bytes;
        if end > limit {
            return Err(SessionError::AttachmentTooLarge(format!(
                "the chunk ends at byte {end}; an upload takes at most {limit} bytes"
            )));
        }

        let now = self.clock.now_ms();
        let appended = self
            .store
            .append_upload(&req.session_id, &req.upload_id, req.offset, bytes, now)
            .await?
            .ok_or_else(|| not_found(&req.session_id, &req.upload_id))?;
        let upload = appended.upload;
        if appended.accepted {
            return Ok(progress(&upload));
        }
        if end > upload.size {
            return Err(SessionError::InvalidRequest(format!(
                "the chunk ends at byte {end}; upload {} was started for {} bytes",
                upload.upload_id, upload.size
            )));
        }
        Err(SessionError::UploadOffsetMismatch(format!(
            "upload {} holds {} bytes, and the chunk at {} is not the next one nor one already \
             held; send from offset {}",
            upload.upload_id, upload.received, req.offset, upload.received
        )))
    }

    pub async fn upload_status(&self, req: UploadRequest) -> Result<UploadProgress, SessionError> {
        let uploads = self.store.list_uploads(Some(&req.session_id)).await?;
        uploads
            .iter()
            .find(|upload| upload.upload_id == req.upload_id)
            .map(progress)
            .ok_or_else(|| not_found(&req.session_id, &req.upload_id))
    }

    /// Event-silent, as [`Self::put_attachment`].
    pub async fn upload_finish(
        &self,
        req: UploadFinishRequest,
    ) -> Result<PutAttachmentResponse, SessionError> {
        let sha256 = req.sha256.as_deref().map(checked_sha256).transpose()?;
        let _guard = self.lock_session(&req.session_id).await;
        self.meta_or_not_found(&req.session_id).await?;
        let now = self.clock.now_ms();
        let finished = self
            .store
            .finish_upload(&req.session_id, &req.upload_id, sha256, now)
            .await?;
        crate::memory::release_free_memory();
        match finished {
            FinishedUpload::Done { attachment } => Ok(PutAttachmentResponse {
                block: attachment.to_block(),
                attachment,
            }),
            FinishedUpload::Incomplete { upload } => Err(SessionError::UploadIncomplete(format!(
                "upload {} holds {} of its {} bytes; send the rest from offset {}",
                upload.upload_id, upload.received, upload.size, upload.received
            ))),
            FinishedUpload::Mismatch { sha256 } => Err(SessionError::UploadChecksumMismatch(
                format!("the bytes received have SHA-256 {sha256}, not the one given"),
            )),
            FinishedUpload::Unknown => Err(not_found(&req.session_id, &req.upload_id)),
        }
    }

    pub async fn upload_abort(
        &self,
        req: UploadRequest,
    ) -> Result<UploadAbortResponse, SessionError> {
        let aborted = self
            .store
            .delete_upload(&req.session_id, &req.upload_id)
            .await?;
        Ok(UploadAbortResponse { aborted })
    }

    /// Remove the uploads left idle for longer than [`UPLOAD_IDLE_MS`]; how
    /// many there were. A bridge leaves its main's to the main.
    pub async fn sweep_uploads(&self) -> Result<usize, SessionError> {
        let before = self.clock.now_ms() - UPLOAD_IDLE_MS;
        Ok(self.store.delete_idle_uploads(before).await?)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    use serde_json::json;
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::config::WorkerConfig;
    use crate::functions::get_attachment::GetAttachmentRequest;
    use crate::service::{Clock, UuidIds};
    use crate::store::counting::CountingStore;
    use crate::store::{FsStore, MAX_OPEN, MAX_OPEN_IN_SESSION};

    #[derive(Clone)]
    struct Time(Arc<AtomicI64>);

    impl Clock for Time {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    /// A worker over a data folder that outlives it.
    struct Worker {
        service: SessionService,
        dir: Arc<tempfile::TempDir>,
        time: Time,
    }

    impl Worker {
        async fn new() -> Self {
            let worker = Self::over(
                Arc::new(tempfile::tempdir().unwrap()),
                Time(Arc::new(AtomicI64::new(1_000))),
            );
            worker.ensure("s").await;
            worker
        }

        fn over(dir: Arc<tempfile::TempDir>, time: Time) -> Self {
            let store = Arc::new(FsStore::new(dir.path()).unwrap());
            let cfg = WorkerConfig::default();
            Self {
                service: SessionService::with_parts(
                    store,
                    Arc::new(UuidIds),
                    Arc::new(time.clone()),
                    &cfg,
                ),
                dir,
                time,
            }
        }

        /// The next run of the worker, over the same folder.
        fn restarted(self) -> Self {
            Self::over(self.dir, self.time)
        }

        async fn ensure(&self, session_id: &str) {
            let req = serde_json::from_value(json!({ "session_id": session_id })).unwrap();
            self.service.ensure(req).await.unwrap();
        }

        async fn start_in(
            &self,
            session_id: &str,
            name: &str,
            size: u64,
        ) -> Result<UploadStartResponse, SessionError> {
            self.service
                .upload_start(starting(session_id, name, size, None))
                .await
        }

        /// A start of "n.txt", 4 bytes, in "s", with a key of the client's.
        async fn start_with(&self, key: &str) -> UploadStartResponse {
            let req = starting("s", "n.txt", 4, Some(key));
            self.service.upload_start(req).await.unwrap()
        }

        async fn start(&self, name: &str, size: u64) -> String {
            self.start_in("s", name, size).await.unwrap().upload_id
        }

        async fn chunk(&self, id: &str, offset: u64, bytes: &[u8]) -> Result<u64, SessionError> {
            let progress = self
                .service
                .upload_chunk(UploadChunkRequest {
                    session_id: "s".into(),
                    upload_id: id.into(),
                    offset,
                    data: BASE64.encode(bytes),
                })
                .await?;
            assert_eq!(progress.expires_at, self.time.now_ms() + UPLOAD_IDLE_MS);
            Ok(progress.received)
        }

        async fn status(&self, id: &str) -> Result<u64, SessionError> {
            let progress = self.service.upload_status(request(id)).await?;
            Ok(progress.received)
        }

        async fn finish(
            &self,
            id: &str,
            sha256: Option<&str>,
        ) -> Result<PutAttachmentResponse, SessionError> {
            self.service
                .upload_finish(UploadFinishRequest {
                    session_id: "s".into(),
                    upload_id: id.into(),
                    sha256: sha256.map(str::to_string),
                })
                .await
        }

        async fn abort(&self, id: &str) -> bool {
            let answer = self.service.upload_abort(request(id)).await.unwrap();
            answer.aborted
        }

        async fn put(&self, name: &str, bytes: &[u8]) -> PutAttachmentResponse {
            let req = json!({
                "session_id": "s", "name": name, "mime": "text/plain",
                "data": BASE64.encode(bytes),
            });
            self.service
                .put_attachment(serde_json::from_value(req).unwrap())
                .await
                .unwrap()
        }

        async fn read(&self, attachment_id: &str) -> Option<Vec<u8>> {
            let req: GetAttachmentRequest = serde_json::from_value(json!({
                "session_id": "s", "attachment_id": attachment_id
            }))
            .unwrap();
            let found = self.service.get_attachment(req).await.unwrap()?;
            Some(BASE64.decode(found.data.unwrap()).unwrap())
        }

        async fn names(&self) -> Vec<String> {
            let req = serde_json::from_value(json!({ "session_id": "s" })).unwrap();
            let listed = self.service.list_attachments(req).await.unwrap();
            let mut names: Vec<String> = listed.attachments.into_iter().map(|a| a.name).collect();
            names.sort();
            names
        }

        fn folder(&self) -> PathBuf {
            self.dir.path().join("attachments/s")
        }

        /// The extensions of the files in the session's folder.
        fn files(&self) -> Vec<String> {
            let Ok(files) = std::fs::read_dir(self.folder()) else {
                return Vec::new();
            };
            let extension = |path: &Path| path.extension().unwrap().to_string_lossy().into_owned();
            let mut found: Vec<String> = files.map(|f| extension(&f.unwrap().path())).collect();
            found.sort();
            found
        }
    }

    fn starting(session_id: &str, name: &str, size: u64, key: Option<&str>) -> UploadStartRequest {
        UploadStartRequest {
            session_id: session_id.into(),
            name: name.into(),
            mime: "text/plain".into(),
            size,
            client_key: key.map(str::to_string),
        }
    }

    fn request(id: &str) -> UploadRequest {
        UploadRequest {
            session_id: "s".into(),
            upload_id: id.into(),
        }
    }

    fn sha256(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn code<T: std::fmt::Debug>(result: Result<T, SessionError>) -> &'static str {
        result.unwrap_err().code()
    }

    #[tokio::test]
    async fn a_file_in_chunks_is_the_attachment_a_put_makes() {
        let worker = Worker::new().await;
        // None, less than a chunk, exactly one, exactly two, two and a bit.
        for size in [0, 3, 4, 8, 9] {
            let bytes: Vec<u8> = (0..size).collect();
            let before = worker.names().await;
            let id = worker.start("part.txt", size.into()).await;
            let mut received = 0;
            for chunk in bytes.chunks(4) {
                received = worker.chunk(&id, received, chunk).await.unwrap();
            }
            assert_eq!(received, u64::from(size));
            assert_eq!(worker.names().await, before, "not an attachment yet");

            let done = worker.finish(&id, Some(&sha256(&bytes))).await.unwrap();
            assert_eq!(
                worker.read(&done.attachment.attachment_id).await.unwrap(),
                bytes
            );

            let put = worker.put("put.txt", &bytes).await;
            let plain = |answer: &PutAttachmentResponse| {
                let mut value = serde_json::to_value(answer).unwrap();
                for (part, field) in [
                    ("attachment", "attachment_id"),
                    ("attachment", "name"),
                    ("block", "attachment_id"),
                    ("block", "name"),
                ] {
                    assert!(value[part][field].take().is_string());
                }
                value
            };
            assert_eq!(plain(&done), plain(&put));
            assert_eq!(done.attachment.sha256, sha256(&bytes));
        }
        assert!(!worker.files().contains(&"part".to_string()));
    }

    #[tokio::test]
    async fn a_chunk_takes_eight_mebibytes_and_no_more() {
        let worker = Worker::new().await;
        let full = vec![7; UPLOAD_CHUNK_BYTES];
        let id = worker.start("two.bin", 2 * full.len() as u64).await;
        for over in [1, 2, 1000] {
            let longer = vec![7; full.len() + over];
            assert_eq!(
                code(worker.chunk(&id, 0, &longer).await),
                "session/invalid_request"
            );
        }
        let held = worker.chunk(&id, 0, &full).await.unwrap();
        worker.chunk(&id, held, &full).await.unwrap();
        let done = worker.finish(&id, None).await.unwrap();
        assert_eq!(done.attachment.sha256, sha256(&full.repeat(2)));
    }

    #[tokio::test]
    async fn a_chunk_that_is_not_the_next_one_is_refused_with_what_is_held() {
        let worker = Worker::new().await;
        let id = worker.start("n.txt", 8).await;
        worker.chunk(&id, 0, b"0123").await.unwrap();

        for (offset, bytes) in [
            (5, &b"5"[..]),    // leaves a hole
            (2, &b"2345"[..]), // goes over the end of what is held
            (0, &b"0923"[..]), // held, with other bytes
            (3, &b"9"[..]),    // the same, inside a chunk
        ] {
            let refused = worker.chunk(&id, offset, bytes).await.unwrap_err();
            assert_eq!(refused.code(), "session/upload_offset_mismatch");
            let says = refused.to_string();
            assert!(says.contains("holds 4 bytes"), "{says}");
            assert!(says.ends_with("send from offset 4"), "{says}");
        }
        // Past the size it was started for, or past any size.
        for offset in [4, u64::MAX - 5, u64::MAX] {
            assert_ne!(worker.chunk(&id, offset, b"456789").await, Ok(10));
        }
        assert_eq!(
            code(worker.chunk(&id, 4, b"45678").await),
            "session/invalid_request"
        );
        assert_eq!(worker.status(&id).await, Ok(4), "nothing of them was kept");

        // What is held, sent again: answered again, wherever it was cut.
        for (offset, bytes) in [(0, &b"0123"[..]), (1, &b"12"[..]), (4, &b""[..])] {
            assert_eq!(worker.chunk(&id, offset, bytes).await, Ok(4));
        }
        assert_eq!(worker.chunk(&id, 4, b"4567").await, Ok(8));
        assert_eq!(worker.chunk(&id, 4, b"4567").await, Ok(8));
        let done = worker.finish(&id, None).await.unwrap();
        assert_eq!(done.attachment.sha256, sha256(b"01234567"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn of_chunks_sent_at_once_each_byte_is_kept_once() {
        let worker = Arc::new(Worker::new().await);
        let id = worker.start("n.bin", 4_000).await;
        // The same one, as from a client that did not wait: all are answered.
        let send = |offset, byte: u8| {
            let (worker, id) = (worker.clone(), id.clone());
            tokio::spawn(async move { worker.chunk(&id, offset, &[byte; 2_000]).await })
        };
        let same: Vec<_> = (0..8).map(|_| send(0, 1)).collect();
        for sent in same {
            assert_eq!(sent.await.unwrap(), Ok(2_000));
        }
        // Different ones for the same place: one of them is the file's.
        let different: Vec<_> = (0..8).map(|byte| send(2_000, byte)).collect();
        let mut kept = Vec::new();
        for (byte, sent) in (0..8).zip(different) {
            match sent.await.unwrap() {
                Ok(received) => {
                    assert_eq!(received, 4_000);
                    kept.push(byte);
                }
                Err(e) => assert_eq!(e.code(), "session/upload_offset_mismatch"),
            }
        }
        let [second] = kept[..] else {
            panic!("{kept:?} were all kept in one place")
        };
        let done = worker.finish(&id, None).await.unwrap();
        let bytes = [[1; 2_000], [second; 2_000]].concat();
        assert_eq!(done.attachment.sha256, sha256(&bytes));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_name_taken_at_once_by_several_goes_to_one() {
        let worker = Arc::new(Worker::new().await);
        let tasks: Vec<_> = (0..8)
            .map(|i| {
                let worker = worker.clone();
                tokio::spawn(async move {
                    if i % 2 == 0 {
                        worker.put("Orders.json", b"{}").await.attachment.name
                    } else {
                        worker.start_in("s", "orders.json", 2).await.unwrap().name
                    }
                })
            })
            .collect();
        let mut names = Vec::new();
        for task in tasks {
            names.push(task.await.unwrap().to_lowercase());
        }
        names.sort();
        let mut expected: Vec<String> = (2..=8).map(|n| format!("orders-{n}.json")).collect();
        expected.push("orders.json".into());
        assert_eq!(names, expected);
    }

    #[tokio::test]
    async fn an_open_upload_holds_its_name_until_it_is_gone() {
        let worker = Worker::new().await;
        let first = worker.start("backup.tar.gz", 1).await;
        let put = worker.put("Backup.tar.gz", b"x").await;
        assert_eq!(put.attachment.name, "Backup-2.tar.gz");
        assert_eq!(
            serde_json::to_value(&put.block).unwrap()["name"],
            "Backup-2.tar.gz"
        );
        worker.abort(&first).await;
        let again = worker.start_in("s", "backup.tar.gz", 1).await.unwrap();
        assert_eq!(again.name, "backup.tar.gz");
        // Another session has names of its own.
        worker.ensure("other").await;
        let other = worker.start_in("other", "backup.tar.gz", 1).await.unwrap();
        assert_eq!(other.name, "backup.tar.gz");

        for name in ["", "  \n"] {
            assert_eq!(
                code(worker.start_in("s", name, 1).await),
                "session/invalid_request"
            );
        }
        assert_eq!(
            code(worker.start_in("nobody", "a", 1).await),
            "session/not_found"
        );
    }

    #[tokio::test]
    async fn an_upload_goes_on_after_the_worker_restarts() {
        let worker = Worker::new().await;
        let id = worker.start("n.txt", 10).await;
        worker.chunk(&id, 0, b"0123").await.unwrap();
        let worker = worker.restarted();
        assert_eq!(worker.status(&id).await, Ok(4));
        assert_eq!(worker.chunk(&id, 0, b"0123").await, Ok(4));
        assert_eq!(worker.chunk(&id, 4, b"4567").await, Ok(8));
        // Its name is still taken.
        assert_eq!(worker.put("n.txt", b"x").await.attachment.name, "n-2.txt");
        let worker = worker.restarted();
        assert_eq!(worker.chunk(&id, 8, b"89").await, Ok(10));
        let worker = worker.restarted();
        let done = worker.finish(&id, Some(&sha256(b"0123456789"))).await;
        assert_eq!(done.unwrap().attachment.name, "n.txt");
    }

    /// A worker stopped between a finish's steps: the bytes are already under
    /// the attachment's name, then its metadata too.
    #[tokio::test]
    async fn a_finish_cut_short_is_done_by_the_next_one() {
        let worker = Worker::new().await;
        let id = worker.start("n.txt", 4).await;
        worker.chunk(&id, 0, b"0123").await.unwrap();
        let state = worker.folder().join(format!("{id}.upload"));
        let open: StagedUpload = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
        let bin = worker.folder().join(format!("{}.bin", open.attachment_id));
        std::fs::rename(worker.folder().join(format!("{id}.part")), &bin).unwrap();

        let worker = worker.restarted();
        assert_eq!(worker.names().await, [""; 0]);
        assert_eq!(worker.status(&id).await, Ok(4));
        let done = worker.finish(&id, Some(&sha256(b"0123"))).await.unwrap();
        assert_eq!(done.attachment.attachment_id, open.attachment_id);

        std::fs::write(&state, serde_json::to_vec(&open).unwrap()).unwrap();
        let worker = worker.restarted();
        assert_eq!(
            code(worker.chunk(&id, 4, b"").await),
            "session/upload_not_found"
        );
        assert!(!worker.abort(&id).await, "too late to give it up");
        let again = worker.finish(&id, None).await.unwrap();
        assert_eq!(again.attachment, done.attachment);
        assert_eq!(worker.names().await, ["n.txt"]);
    }

    #[tokio::test]
    async fn a_start_sent_again_with_its_key_is_the_same_upload() {
        let worker = Worker::new().await;
        worker.put("n.txt", b"x").await;
        let first = worker.start_with("k").await;
        assert_eq!((first.name.as_str(), first.received), ("n-2.txt", 0));
        let id = first.upload_id;
        // Lost answers, more than there are places for.
        for _ in 0..MAX_OPEN_IN_SESSION {
            assert_eq!(worker.start_with("k").await.upload_id, id);
        }
        worker.chunk(&id, 0, b"01").await.unwrap();
        // The same name, however it was written, and after a restart too.
        let worker = worker.restarted();
        worker.time.0.fetch_add(5, Ordering::SeqCst);
        let again = starting("s", " n.txt\n", 4, Some("k"));
        let again = worker.service.upload_start(again).await.unwrap();
        assert_eq!((again.upload_id.as_str(), again.received), (&*id, 2));
        assert_eq!(again.name, "n-2.txt");
        assert_eq!(again.expires_at, 1_000 + UPLOAD_IDLE_MS, "no byte arrived");

        // One of another file is a client's mistake, and changes nothing.
        let mut other_mime = starting("s", "n.txt", 4, Some("k"));
        other_mime.mime = "text/html".into();
        for other in [
            starting("s", "m.txt", 4, Some("k")),
            starting("s", "n-2.txt", 4, Some("k")),
            starting("s", "n.txt", 5, Some("k")),
            other_mime,
        ] {
            let refused = worker.service.upload_start(other).await.unwrap_err();
            assert_eq!(refused.code(), "session/invalid_request");
            assert!(refused.to_string().contains("client_key"), "{refused}");
        }
        assert_eq!(worker.status(&id).await, Ok(2));

        // Another key, no key, or another session: another upload.
        assert_eq!(worker.start_with("K").await.name, "n-3.txt");
        for name in ["n-4.txt", "n-5.txt"] {
            assert_eq!(
                worker.start_in("s", "n.txt", 4).await.unwrap().name,
                name,
                "without a key each start is a new one"
            );
        }
        worker.ensure("other").await;
        let other = starting("other", "n.txt", 4, Some("k"));
        assert_eq!(
            worker.service.upload_start(other).await.unwrap().name,
            "n.txt"
        );

        // With every place taken, the one already there is still answered.
        while worker.start_in("s", "more", 1).await.is_ok() {}
        assert_eq!(worker.start_with("k").await.upload_id, id);

        for (length, taken) in [(0, false), (1, true), (128, true), (129, false)] {
            let worker = Worker::new().await;
            let key = "k".repeat(length);
            let started = starting("s", "n.txt", 4, Some(&key));
            let started = worker.service.upload_start(started).await;
            assert_eq!(started.map_err(|e| e.code()).is_ok(), taken, "{length}");
        }
    }

    /// A client that lost the answer of its finish as well knows its key
    /// only: that takes it to the attachment instead of to a second one.
    #[tokio::test]
    async fn a_key_leads_to_the_attachment_for_as_long_as_there_is_one() {
        let worker = Worker::new().await;
        let id = worker.start_with("k").await.upload_id;
        worker.chunk(&id, 0, b"0123").await.unwrap();
        let done = worker.finish(&id, None).await.unwrap().attachment;
        let worker = worker.restarted();
        let again = worker.start_with("k").await;
        assert_eq!((again.upload_id.as_str(), again.received), (&*id, 4));
        assert_eq!(worker.finish(&id, None).await.unwrap().attachment, done);
        assert_eq!(worker.names().await, ["n.txt"]);

        // Deleted, given up, or of other bytes: the next start is a new one.
        let delete = json!({ "session_id": "s", "attachment_id": done.attachment_id });
        let delete = serde_json::from_value(delete).unwrap();
        worker.service.delete_attachment(delete).await.unwrap();
        let second = worker.start_with("k").await;
        assert!(second.upload_id != id && second.name == "n.txt" && second.received == 0);
        // One key, one upload: the first is forgotten.
        assert_eq!(code(worker.status(&id).await), "session/upload_not_found");
        worker.abort(&second.upload_id).await;
        let third = worker.start_with("k").await.upload_id;
        assert_ne!(third, second.upload_id);
        worker.chunk(&third, 0, b"0123").await.unwrap();
        worker
            .finish(&third, Some(&sha256(b"other")))
            .await
            .unwrap_err();
        let fourth = worker.start_with("k").await.upload_id;
        assert_ne!(fourth, third);
        worker.chunk(&fourth, 0, b"0123").await.unwrap();
        worker.finish(&fourth, None).await.unwrap();

        // Forgotten after a day.
        worker
            .time
            .0
            .fetch_add(UPLOAD_IDLE_MS + 1, Ordering::SeqCst);
        worker.service.sweep_uploads().await.unwrap();
        let fifth = worker.start_with("k").await;
        assert_eq!((fifth.name.as_str(), fifth.received), ("n-2.txt", 0));
    }

    #[tokio::test]
    async fn an_attachment_that_does_not_read_stops_no_other_file() {
        let worker = Worker::new().await;
        let good = worker.put("a.txt", b"good").await.attachment.attachment_id;
        let id = worker.start("b.txt", 3).await;
        worker.chunk(&id, 0, b"bad").await.unwrap();
        let bad = worker.finish(&id, None).await.unwrap().attachment;
        // As a power cut can leave it.
        let broken = worker.folder().join(format!("{}.json", bad.attachment_id));
        std::fs::write(broken, "").unwrap();

        assert_eq!(worker.put("a.txt", b"x").await.attachment.name, "a-2.txt");
        let started = worker.start_in("s", "a.txt", 1).await.unwrap();
        assert_eq!(started.name, "a-3.txt");
        assert_eq!(worker.read(&good).await.unwrap(), b"good");
        let found = worker.service.find_attachment_meta(&good, None).await;
        assert_eq!(found.unwrap().unwrap().name, "a.txt");

        // The one asked for says what is wrong with it.
        for include_data in [true, false] {
            let read = worker.service.get_attachment(GetAttachmentRequest {
                session_id: "s".into(),
                attachment_id: bad.attachment_id.clone(),
                include_data: Some(include_data),
                offset: None,
                length: None,
            });
            let refused = read.await.unwrap_err();
            assert_eq!(refused.code(), "session/storage");
            assert!(refused.to_string().contains("malformed"), "{refused}");
        }

        // Forgetting its upload leaves its files for whoever repairs them.
        worker.abort(&started.upload_id).await;
        worker
            .time
            .0
            .fetch_add(UPLOAD_IDLE_MS + 1, Ordering::SeqCst);
        worker.service.sweep_uploads().await.unwrap();
        assert_eq!(
            worker.files(),
            ["bin", "bin", "bin", "json", "json", "json"]
        );
    }

    #[tokio::test]
    async fn a_read_looks_at_the_one_file_it_asks_for() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CountingStore::new(FsStore::new(dir.path()).unwrap()));
        let service = SessionService::new(store.clone(), &WorkerConfig::default());
        let ensure = json!({ "session_id": "s" });
        let ensure = serde_json::from_value(ensure).unwrap();
        service.ensure(ensure).await.unwrap();
        let mut id = String::new();
        for name in ["a", "b", "c"] {
            let put = json!({ "session_id": "s", "name": name, "mime": "", "data": "eA==" });
            let put = service.put_attachment(serde_json::from_value(put).unwrap());
            id = put.await.unwrap().attachment.attachment_id;
        }
        store.attachment_reads();
        for (fields, call) in [
            (json!({}), "get-up-to"),
            (json!({ "include_data": false }), "read"),
            (json!({ "offset": 0, "length": 1 }), "read"),
        ] {
            let mut req = json!({ "session_id": "s", "attachment_id": id });
            req.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            let read = service.get_attachment(serde_json::from_value(req).unwrap());
            assert_eq!(read.await.unwrap().unwrap().attachment.name, "c");
            assert_eq!(store.attachment_reads(), [call], "{fields}");
        }
    }

    #[tokio::test]
    async fn an_unreadable_upload_is_swept_a_day_after_its_last_byte() {
        let worker = Worker::new().await;
        let id = worker.start("n.txt", 4).await;
        worker.chunk(&id, 0, b"01").await.unwrap();
        for (extension, written) in [("upload", 1_000), ("part", 5_000)] {
            let file = worker.folder().join(format!("{id}.{extension}"));
            let file = std::fs::OpenOptions::new().write(true).open(file).unwrap();
            if extension == "upload" {
                file.set_len(0).unwrap();
            }
            let written = std::time::UNIX_EPOCH + std::time::Duration::from_millis(written);
            file.set_modified(written).unwrap();
        }
        let worker = worker.restarted();
        let now = |ms| worker.time.0.store(ms, Ordering::SeqCst);
        now(5_000 + UPLOAD_IDLE_MS);
        assert_eq!(worker.service.sweep_uploads().await, Ok(0), "a day exactly");
        assert_eq!(worker.files(), ["part", "upload"]);
        now(5_001 + UPLOAD_IDLE_MS);
        assert_eq!(worker.service.sweep_uploads().await, Ok(1));
        assert_eq!(worker.files(), [""; 0]);
        assert_eq!(worker.service.sweep_uploads().await, Ok(0));
    }

    #[tokio::test]
    async fn a_sweep_goes_on_past_a_file_it_cannot_remove() {
        let worker = Worker::new().await;
        let mut stuck = Vec::new();
        for name in ["stuck", "unreadable"] {
            let id = worker.start(name, 4).await;
            // A folder is in the place of the bytes: removing a file fails.
            let part = worker.folder().join(format!("{id}.part"));
            std::fs::create_dir(&part).unwrap();
            if name == "unreadable" {
                std::fs::write(part.with_extension("upload"), "").unwrap();
            }
            stuck.push(part);
        }
        for n in 0..4 {
            worker.start(&format!("{n}"), 4).await;
        }
        let worker = worker.restarted();
        // Past the time those files were really written at.
        let now = crate::service::SystemClock.now_ms() + 2 * UPLOAD_IDLE_MS;
        worker.time.0.store(now, Ordering::SeqCst);
        assert_eq!(worker.service.sweep_uploads().await, Ok(4));
        assert_eq!(worker.files(), ["part", "part", "upload", "upload"]);
        for part in stuck {
            std::fs::remove_dir(part).unwrap();
        }
        assert_eq!(worker.service.sweep_uploads().await, Ok(2));
        assert_eq!(worker.files(), [""; 0]);
    }

    #[tokio::test]
    async fn an_unreadable_upload_stops_no_other_file() {
        let worker = Worker::new().await;
        let broken = worker.start("broken.txt", 4).await;
        let id = worker.start("n.txt", 4).await;
        std::fs::write(worker.folder().join(format!("{broken}.upload")), "{").unwrap();
        let worker = worker.restarted();
        assert_eq!(worker.chunk(&id, 0, b"0123").await, Ok(4));
        assert_eq!(worker.put("a.txt", b"x").await.attachment.name, "a.txt");
        assert_eq!(
            code(worker.status(&broken).await),
            "session/upload_not_found"
        );
    }

    #[tokio::test]
    async fn a_finish_checks_that_the_file_is_whole_and_the_same() {
        let worker = Worker::new().await;
        let id = worker.start("n.txt", 4).await;
        worker.chunk(&id, 0, b"01").await.unwrap();
        let missing = worker.finish(&id, None).await.unwrap_err();
        assert_eq!(missing.code(), "session/upload_incomplete");
        assert!(missing.to_string().ends_with("send the rest from offset 2"));
        // It stays open for the rest.
        worker.chunk(&id, 2, b"23").await.unwrap();
        for malformed in ["", "00", &"g".repeat(64)] {
            assert_eq!(
                code(worker.finish(&id, Some(malformed)).await),
                "session/invalid_request"
            );
        }
        let wrong = worker.finish(&id, Some(&sha256(b"other"))).await;
        let wrong = wrong.unwrap_err();
        assert_eq!(wrong.code(), "session/upload_checksum_mismatch");
        assert!(wrong.to_string().contains(&sha256(b"0123")));
        // The bytes are not the file's: nothing of them is kept.
        assert_eq!(worker.files(), [""; 0]);
        assert_eq!(code(worker.status(&id).await), "session/upload_not_found");

        let id = worker.start("n.txt", 4).await;
        worker.chunk(&id, 0, b"0123").await.unwrap();
        let hash = sha256(b"0123").to_uppercase();
        worker.finish(&id, Some(&hash)).await.unwrap();
    }

    #[tokio::test]
    async fn a_finish_sent_again_is_answered_again() {
        let worker = Worker::new().await;
        let id = worker.start("n.txt", 4).await;
        worker.chunk(&id, 0, b"0123").await.unwrap();
        let first = worker.finish(&id, None).await.unwrap();
        worker.time.0.fetch_add(5, Ordering::SeqCst);
        assert_eq!(worker.status(&id).await, Ok(4));
        assert_eq!(
            worker.finish(&id, None).await.unwrap().attachment,
            first.attachment
        );
        let worker = worker.restarted();
        let again = worker.finish(&id, Some(&sha256(b"0123"))).await.unwrap();
        assert_eq!(again.attachment, first.attachment);
        assert_eq!(worker.names().await, ["n.txt"]);
        // Another hash is another file: refused, and this one stays.
        assert_eq!(
            code(worker.finish(&id, Some(&sha256(b"x"))).await),
            "session/upload_checksum_mismatch"
        );
        let attachment_id = &first.attachment.attachment_id;
        assert_eq!(worker.read(attachment_id).await.unwrap(), b"0123");
        assert!(!worker.abort(&id).await);

        let delete = json!({ "session_id": "s", "attachment_id": attachment_id });
        let delete = serde_json::from_value(delete).unwrap();
        worker.service.delete_attachment(delete).await.unwrap();
        assert_eq!(
            code(worker.finish(&id, None).await),
            "session/upload_not_found"
        );
        assert_eq!(worker.put("n.txt", b"x").await.attachment.name, "n.txt");
    }

    #[tokio::test]
    async fn an_aborted_upload_leaves_nothing() {
        let worker = Worker::new().await;
        let id = worker.start("n.txt", 4).await;
        worker.chunk(&id, 0, b"01").await.unwrap();
        assert!(worker.abort(&id).await);
        assert_eq!(worker.files(), [""; 0]);
        assert_eq!(
            code(worker.chunk(&id, 2, b"23").await),
            "session/upload_not_found"
        );
        assert_eq!(
            code(worker.finish(&id, None).await),
            "session/upload_not_found"
        );
        assert!(!worker.abort(&id).await);
        // One session cannot reach into another's.
        let id = worker.start("n.txt", 4).await;
        let mut elsewhere = request(&id);
        elsewhere.session_id = "other".into();
        assert!(
            !worker
                .service
                .upload_abort(elsewhere)
                .await
                .unwrap()
                .aborted
        );
        assert_eq!(worker.status(&id).await, Ok(0));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_session_deleted_while_its_file_arrives_stays_deleted() {
        let worker = Arc::new(Worker::new().await);
        let id = worker.start("n.bin", 1 << 20).await;
        let sender = {
            let (worker, id) = (worker.clone(), id.clone());
            tokio::spawn(async move {
                let mut received = 0;
                loop {
                    match worker.chunk(&id, received, &[0; 64]).await {
                        Ok(held) => received = held,
                        Err(e) => return e,
                    }
                }
            })
        };
        while worker.status(&id).await.unwrap() == 0 {
            tokio::task::yield_now().await;
        }
        let delete = serde_json::from_value(json!({ "session_id": "s" })).unwrap();
        worker.service.delete(delete).await.unwrap();
        assert_eq!(sender.await.unwrap().code(), "session/upload_not_found");
        assert!(!worker.folder().exists());
        worker.ensure("s").await;
        assert_eq!(
            code(worker.finish(&id, None).await),
            "session/upload_not_found"
        );
    }

    #[tokio::test]
    async fn an_upload_idle_for_a_day_is_swept() {
        let worker = Worker::new().await;
        let forward = |ms| worker.time.0.fetch_add(ms, Ordering::SeqCst);
        let idle = worker.start("idle.txt", 4).await;
        worker.chunk(&idle, 0, b"01").await.unwrap();
        let done = worker.start("done.txt", 0).await;
        worker.finish(&done, None).await.unwrap();
        forward(UPLOAD_IDLE_MS / 2);
        let active = worker.start("active.txt", 4).await;
        forward(UPLOAD_IDLE_MS / 2);
        worker.chunk(&active, 0, b"01").await.unwrap();
        assert_eq!(worker.service.sweep_uploads().await, Ok(0), "a day exactly");
        forward(1);

        // As a worker that starts does, from what is on disk.
        let worker = worker.restarted();
        assert_eq!(worker.service.sweep_uploads().await, Ok(1));
        assert_eq!(code(worker.status(&idle).await), "session/upload_not_found");
        assert_eq!(worker.status(&active).await, Ok(2));
        // The finished one is forgotten and its attachment is not.
        assert_eq!(code(worker.status(&done).await), "session/upload_not_found");
        assert_eq!(worker.names().await, ["done.txt"]);
        assert_eq!(worker.files(), ["bin", "json", "part", "upload"]);
    }

    #[tokio::test]
    async fn uploads_have_a_size_and_a_number() {
        let worker = Worker::new().await;
        let limit = WorkerConfig::default().max_upload_bytes;
        assert_eq!(
            code(worker.start_in("s", "big", limit + 1).await),
            "session/attachment_too_large"
        );
        let id = worker.start("just.bin", limit).await;
        // The limit is read at each chunk, so one lowered since holds too.
        *worker.service.config.write().await = Arc::new(WorkerConfig {
            max_upload_bytes: 3,
            ..WorkerConfig::default()
        });
        assert_eq!(worker.chunk(&id, 0, b"012").await, Ok(3));
        assert_eq!(
            code(worker.chunk(&id, 3, b"3").await),
            "session/attachment_too_large"
        );

        for n in 1..MAX_OPEN_IN_SESSION {
            worker.start(&format!("{n}"), 1).await;
        }
        assert_eq!(
            code(worker.start_in("s", "one more", 1).await),
            "session/too_many_uploads"
        );
        worker.abort(&id).await;
        let last = worker.start("empty", 0).await;
        // A finished one is not open.
        worker.finish(&last, None).await.unwrap();
        worker.start("one more", 1).await;

        for n in MAX_OPEN_IN_SESSION..MAX_OPEN {
            let session = format!("s{}", n / 20);
            worker.ensure(&session).await;
            worker.start_in(&session, "n", 1).await.unwrap();
        }
        worker.ensure("last").await;
        let refused = worker.start_in("last", "n", 1).await.unwrap_err();
        assert_eq!(refused.code(), "session/too_many_uploads");
        assert!(refused.to_string().contains("in all sessions"));
    }

    #[tokio::test]
    async fn a_file_over_one_message_is_read_in_pieces_only() {
        let worker = Worker::new().await;
        let done = worker.put("n.txt", b"0123456789").await;
        let id = &done.attachment.attachment_id;
        let get = |fields: serde_json::Value| {
            let mut req = json!({ "session_id": "s", "attachment_id": id });
            req.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            worker
                .service
                .get_attachment(serde_json::from_value(req).unwrap())
        };
        for (fields, offset, piece) in [
            (json!({ "offset": 2, "length": 3 }), 2, "234"),
            (json!({ "offset": 7 }), 7, "789"),
            (json!({ "length": 2 }), 0, "01"),
            (json!({ "offset": 10, "length": 3 }), 10, ""),
        ] {
            let read = get(fields).await.unwrap().unwrap();
            assert_eq!(read.offset, Some(offset));
            assert_eq!(read.data, Some(BASE64.encode(piece)));
            assert_eq!(read.attachment.size, 10);
        }
        assert_eq!(
            code(get(json!({ "length": UPLOAD_CHUNK_BYTES + 1 })).await),
            "session/invalid_request"
        );

        // Grown on disk to what no message carries.
        let grown = |size: u64| {
            let path = worker.folder().join(format!("{id}.json"));
            let mut meta = done.attachment.clone();
            meta.size = size;
            std::fs::write(path, serde_json::to_vec(&meta).unwrap()).unwrap();
            let bin = worker.folder().join(format!("{id}.bin"));
            let bin = std::fs::OpenOptions::new().write(true).open(bin).unwrap();
            bin.set_len(size).unwrap();
        };
        let most = crate::functions::get_attachment::MAX_WHOLE_BYTES;
        grown(most + 1);
        let refused = get(json!({})).await.unwrap_err();
        assert_eq!(refused.code(), "session/attachment_too_large");
        assert!(refused.to_string().contains("offset and length"));
        assert!(get(json!({ "include_data": false })).await.is_ok());
        let end = get(json!({ "offset": most, "length": 5 })).await.unwrap();
        assert_eq!(end.unwrap().data, Some(BASE64.encode(b"\0")));
        grown(most);
        let whole = get(json!({})).await.unwrap().unwrap();
        assert!(whole.data.unwrap().len() < 64 << 20);
        assert_eq!(whole.offset, None);
    }
}
