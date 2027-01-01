//! Native filesystem-backed local object storage.
//!
//! Objects are stored under the configured data directory without an S3
//! sidecar. Small RPC reads/writes use the normal [`Backend`] interface; an
//! optional Axum server streams signed downloads, raw signed PUTs (backward
//! compatibility), and multipart presigned POST uploads for large files.

use super::*;
use crate::config::{LocalHttpConfig, LocalProviderConfig};
use crate::events::dispatcher::EventDispatcher;
use crate::events::normalize::{EventKind, ObjectEventNormalized};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Display;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock as StdRwLock};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, RwLock, oneshot};
use tokio::task::{AbortHandle, JoinHandle};
use tokio_util::io::ReaderStream;
use tower_http::cors::{Any, CorsLayer};
use url::Url;

type HmacSha256 = Hmac<Sha256>;

const OBJECTS_DIR: &str = "objects";
const TMP_SUFFIX: &str = ".upload";
/// A staging file untouched for this long belongs to no upload in progress
/// (every write touches it, and a relay session expires after an hour
/// idle): one left by a crash or a kill is removed when its bucket opens.
const STALE_UPLOAD_AGE: std::time::Duration = std::time::Duration::from_secs(2 * 60 * 60);

/// What every local bucket on one directory shares, across aliases (two
/// bucket names on one `bucket:`) and configuration generations: the lock
/// commits are serialized under, and whether writes are refused. A
/// create-only write or a `read_only` flag cannot be bypassed through an
/// alias or a write that started before a reconfiguration.
#[derive(Default)]
struct RootState {
    commit_lock: Mutex<()>,
    read_only: std::sync::atomic::AtomicBool,
    /// The shards whose own names are on the disk, as far as this process
    /// has seen to it.
    named_shards: std::sync::Mutex<HashSet<PathBuf>>,
}

impl RootState {
    /// Read under the commit lock before anything is committed.
    fn read_only(&self) -> bool {
        self.read_only.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Set under the commit lock: a commit is over before the flag is set,
    /// or refused by it.
    async fn set_read_only(&self, read_only: bool) {
        let _guard = self.commit_lock.lock().await;
        self.read_only
            .store(read_only, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The [`RootState`] of every bucket directory this process has opened,
/// by canonical path.
type Roots = Arc<std::sync::Mutex<HashMap<PathBuf, Arc<RootState>>>>;

#[derive(Clone)]
pub struct LocalBackendCtx {
    service: Arc<LocalService>,
}

impl LocalBackendCtx {
    /// Put the read-only flags of the buckets built with this context (see
    /// [`build_bucket`]) into force. Every name and generation on their
    /// directories follows them.
    pub async fn publish_read_only(&self) {
        let staged = std::mem::take(
            &mut *self
                .service
                .staged_read_only
                .lock()
                .expect("local read-only flags poisoned"),
        );
        for (root, read_only) in staged {
            root.set_read_only(read_only).await;
        }
    }
}

pub struct PreparedLocalService {
    pub context: LocalBackendCtx,
    listener: Option<TcpListener>,
}

pub struct LocalHttpHandle {
    pub addr: SocketAddr,
    control: LocalHttpControl,
}

impl LocalHttpHandle {
    pub fn shutdown(self) {
        stop_old_http(self.control);
    }
}

type ActiveLocalService = Arc<RwLock<Option<Arc<LocalService>>>>;

#[derive(Clone)]
struct LocalHttpState {
    active: ActiveLocalService,
    reconfigure_gate: Arc<RwLock<()>>,
}

struct LocalHttpControl {
    addr: SocketAddr,
    graceful: oneshot::Sender<()>,
    abort: AbortHandle,
    join: JoinHandle<()>,
}

struct LocalHttpRuntimeState {
    bind_address: Option<String>,
    control: Option<LocalHttpControl>,
}

/// Long-lived native-local runtime. Each configuration application prepares a
/// fresh service generation, while the HTTP listener reads the active
/// generation per request. This lets data directories, bucket mappings,
/// browser-facing URLs, and the listener itself change without a restart.
pub struct LocalRuntime {
    dispatcher: Arc<dyn EventDispatcher>,
    signing_secret: [u8; 32],
    roots: Roots,
    active: ActiveLocalService,
    http: Mutex<LocalHttpRuntimeState>,
    reconfigure_gate: Arc<RwLock<()>>,
}

/// Fallible local resources prepared before a configuration is made visible.
/// Dropping this value before `commit` closes any newly-bound listener and
/// leaves the running generation untouched.
pub struct PreparedLocalUpdate {
    context: Option<LocalBackendCtx>,
    service: Option<Arc<LocalService>>,
    listener: Option<TcpListener>,
    bind_address: Option<String>,
    keep_listener: bool,
}

impl PreparedLocalUpdate {
    pub fn context(&self) -> Option<&LocalBackendCtx> {
        self.context.as_ref()
    }
}

impl LocalRuntime {
    pub fn new(dispatcher: Arc<dyn EventDispatcher>, reconfigure_gate: Arc<RwLock<()>>) -> Self {
        let mut signing_secret = [0_u8; 32];
        rand::thread_rng().fill_bytes(&mut signing_secret);
        Self {
            dispatcher,
            signing_secret,
            roots: Roots::default(),
            active: Arc::new(RwLock::new(None)),
            http: Mutex::new(LocalHttpRuntimeState {
                bind_address: None,
                control: None,
            }),
            reconfigure_gate,
        }
    }

    /// Resolve all fallible local resources for a candidate configuration.
    /// When the bind address is unchanged, the existing socket is retained and
    /// only the per-request service generation is replaced.
    pub async fn prepare_update(
        &self,
        config: Option<&LocalProviderConfig>,
        needs_local_backend: bool,
    ) -> Result<PreparedLocalUpdate, BackendError> {
        let needs_service = needs_local_backend || config.is_some();
        if !needs_service {
            return Ok(PreparedLocalUpdate {
                context: None,
                service: None,
                listener: None,
                bind_address: None,
                keep_listener: false,
            });
        }

        let data_dir = config
            .map(|value| value.data_dir.as_str())
            .unwrap_or("data/storage");
        let root = iii_worker_paths::resolve_path(data_dir);
        tokio::fs::create_dir_all(&root).await.map_err(|error| {
            provider_error(format!("create local data dir {}: {error}", root.display()))
        })?;

        // Signed transfers need the HTTP listener; when the operator did not
        // configure one, fall back to a free loopback port instead of leaving
        // presign calls to fail with PRESIGN_UNSUPPORTED.
        let default_http = LocalHttpConfig::default();
        let desired_http = Some(
            config
                .and_then(|value| value.http.as_ref())
                .unwrap_or(&default_http),
        );
        let desired_bind = desired_http.map(|http| http.bind_address.clone());
        let (current_bind, current_addr, current_running) = {
            let current = self.http.lock().await;
            (
                current.bind_address.clone(),
                current.control.as_ref().map(|control| control.addr),
                current
                    .control
                    .as_ref()
                    .is_some_and(|control| !control.join.is_finished()),
            )
        };
        let keep_listener = desired_bind.is_some()
            && desired_bind == current_bind
            && current_addr.is_some()
            && current_running;

        let (listener, resolved_addr) = match desired_http {
            Some(_) if keep_listener => (None, current_addr),
            Some(http) => {
                let listener = TcpListener::bind(&http.bind_address)
                    .await
                    .map_err(|error| {
                        provider_error(format!(
                            "bind local HTTP server at {}: {error}",
                            http.bind_address
                        ))
                    })?;
                let addr = listener
                    .local_addr()
                    .map_err(|error| provider_error(format!("read local HTTP address: {error}")))?;
                (Some(listener), Some(addr))
            }
            None => (None, None),
        };

        let public_url = match desired_http {
            Some(http) => Some(match http.public_url.as_deref() {
                Some(value) => normalize_public_url(value)?,
                None => normalize_public_url(&format!(
                    "http://{}",
                    browser_address(resolved_addr.expect("HTTP listener address resolved"))
                ))?,
            }),
            None => None,
        };
        let service = Arc::new(LocalService {
            root,
            public_url,
            signing_secret: self.signing_secret,
            stores: StdRwLock::new(HashMap::new()),
            staged_read_only: std::sync::Mutex::default(),
            roots: self.roots.clone(),
            dispatcher: self.dispatcher.clone(),
        });

        Ok(PreparedLocalUpdate {
            context: Some(LocalBackendCtx {
                service: service.clone(),
            }),
            service: Some(service),
            listener,
            bind_address: desired_bind,
            keep_listener,
        })
    }

    /// Publish a fully-prepared local generation. Callers hold the shared
    /// reconfiguration write gate while also swapping RPC backends, so neither
    /// signed HTTP requests nor RPC calls can observe a half-applied config.
    pub async fn commit(&self, mut prepared: PreparedLocalUpdate) {
        if let Some(context) = prepared.context() {
            context.publish_read_only().await;
        }
        *self.active.write().await = prepared.service.take();

        let mut current = self.http.lock().await;
        if prepared.keep_listener {
            current.bind_address = prepared.bind_address;
            return;
        }

        let replacement = prepared.listener.take().map(|listener| {
            spawn_http_server(
                listener,
                LocalHttpState {
                    active: self.active.clone(),
                    reconfigure_gate: self.reconfigure_gate.clone(),
                },
            )
        });
        let old = std::mem::replace(&mut current.control, replacement);
        current.bind_address = prepared.bind_address;
        drop(current);
        if let Some(old) = old {
            stop_old_http(old);
        }
    }

    pub async fn current_addr(&self) -> Option<SocketAddr> {
        self.http
            .lock()
            .await
            .control
            .as_ref()
            .map(|control| control.addr)
    }

    pub async fn shutdown(&self) {
        *self.active.write().await = None;
        if let Some(control) = self.http.lock().await.control.take() {
            let _ = control.graceful.send(());
            let _ = control.join.await;
        }
    }
}

/// Prepare the native local store and, when configured, bind its HTTP socket.
/// Binding happens before backends are built so startup fails cleanly instead
/// of handing out signed URLs for a server that never became reachable.
pub async fn prepare(
    config: Option<&LocalProviderConfig>,
    dispatcher: Arc<dyn EventDispatcher>,
) -> Result<PreparedLocalService, BackendError> {
    let data_dir = config
        .map(|value| value.data_dir.as_str())
        .unwrap_or("data/storage");
    let root = iii_worker_paths::resolve_path(data_dir);
    tokio::fs::create_dir_all(&root).await.map_err(|error| {
        provider_error(format!("create local data dir {}: {error}", root.display()))
    })?;

    let default_http = LocalHttpConfig::default();
    let (listener, public_url) = match Some(
        config
            .and_then(|value| value.http.as_ref())
            .unwrap_or(&default_http),
    ) {
        Some(http) => {
            let listener = TcpListener::bind(&http.bind_address)
                .await
                .map_err(|error| {
                    provider_error(format!(
                        "bind local HTTP server at {}: {error}",
                        http.bind_address
                    ))
                })?;
            let addr = listener
                .local_addr()
                .map_err(|error| provider_error(format!("read local HTTP address: {error}")))?;
            let public_url = match http.public_url.as_deref() {
                Some(value) => normalize_public_url(value)?,
                None => normalize_public_url(&format!("http://{}", browser_address(addr)))?,
            };
            (Some(listener), Some(public_url))
        }
        None => (None, None),
    };

    let mut signing_secret = [0_u8; 32];
    rand::thread_rng().fill_bytes(&mut signing_secret);
    let service = Arc::new(LocalService {
        root,
        public_url,
        signing_secret,
        stores: StdRwLock::new(HashMap::new()),
        staged_read_only: std::sync::Mutex::default(),
        roots: Roots::default(),
        dispatcher,
    });
    Ok(PreparedLocalService {
        context: LocalBackendCtx { service },
        listener,
    })
}

/// Start serving a prepared listener. Returns `None` when local HTTP was not
/// configured; inline local storage remains fully functional in that case.
pub fn start_http(prepared: &mut PreparedLocalService) -> Option<LocalHttpHandle> {
    let listener = prepared.listener.take()?;
    let addr = listener.local_addr().ok()?;
    let active = Arc::new(RwLock::new(Some(prepared.context.service.clone())));
    let reconfigure_gate = Arc::new(RwLock::new(()));
    let control = spawn_http_server(
        listener,
        LocalHttpState {
            active,
            reconfigure_gate,
        },
    );
    Some(LocalHttpHandle { addr, control })
}

fn local_http_router(state: LocalHttpState) -> Router {
    Router::new()
        .route(
            "/v1/objects/download",
            get(download_handler).head(download_handler),
        )
        .route(
            "/v1/objects/upload",
            put(put_upload_handler).post(post_upload_handler),
        )
        .layer(DefaultBodyLimit::disable())
        // Signed URLs are often consumed by the Console on another local
        // origin. The signature remains the authorization boundary; CORS
        // only lets browsers send the already-authorized request.
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods([Method::GET, Method::HEAD, Method::PUT, Method::POST])
                .allow_headers([header::CONTENT_TYPE, header::RANGE, header::IF_RANGE])
                .expose_headers([
                    header::CONTENT_LENGTH,
                    header::CONTENT_TYPE,
                    header::ETAG,
                    header::ACCEPT_RANGES,
                    header::CONTENT_RANGE,
                    header::CONTENT_DISPOSITION,
                    header::LAST_MODIFIED,
                ]),
        )
        .with_state(state)
}

fn spawn_http_server(listener: TcpListener, state: LocalHttpState) -> LocalHttpControl {
    let addr = listener
        .local_addr()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
    let app = local_http_router(state);
    let (graceful, shutdown_rx) = oneshot::channel();
    let join = tokio::spawn(async move {
        tracing::info!(address = %addr, "native local storage HTTP server listening");
        if let Err(error) = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await
        {
            tracing::error!(error = %error, "local storage HTTP server stopped unexpectedly");
        }
    });
    let abort = join.abort_handle();
    LocalHttpControl {
        addr,
        graceful,
        abort,
        join,
    }
}

fn stop_old_http(old: LocalHttpControl) {
    let _ = old.graceful.send(());
    let abort = old.abort;
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        abort.abort();
    });
}

pub fn build(
    ctx: &LocalBackendCtx,
    worker_bucket: String,
    underlying_bucket: String,
) -> Result<Arc<dyn Backend>, BackendError> {
    build_bucket(ctx, worker_bucket, underlying_bucket, Some(false))
}

/// As [`build`], saying whether the bucket's directory is read-only (`None`
/// leaves it as it is). The flag comes into force when the configuration it
/// belongs to is published ([`LocalBackendCtx::publish_read_only`]), not
/// before: from then on the local listener and every commit refuse writes to
/// a read-only directory, whichever bucket name or signed URL they came
/// through.
pub fn build_bucket(
    ctx: &LocalBackendCtx,
    worker_bucket: String,
    underlying_bucket: String,
    read_only: Option<bool>,
) -> Result<Arc<dyn Backend>, BackendError> {
    ctx.service
        .backend(worker_bucket, underlying_bucket, read_only)
}

pub struct LocalService {
    root: PathBuf,
    public_url: Option<String>,
    signing_secret: [u8; 32],
    stores: StdRwLock<HashMap<String, Arc<LocalBackend>>>,
    /// The read-only flags this generation brings, until it is published.
    staged_read_only: std::sync::Mutex<Vec<(Arc<RootState>, bool)>>,
    roots: Roots,
    dispatcher: Arc<dyn EventDispatcher>,
}

impl LocalService {
    fn backend(
        self: &Arc<Self>,
        worker_bucket: String,
        underlying_bucket: String,
        read_only: Option<bool>,
    ) -> Result<Arc<dyn Backend>, BackendError> {
        if let Some(existing) = self
            .stores
            .read()
            .expect("local store registry poisoned")
            .get(&worker_bucket)
            .cloned()
        {
            if existing.store.underlying_bucket != underlying_bucket {
                return Err(provider_error(format!(
                    "local bucket alias `{worker_bucket}` was already bound to `{}`",
                    existing.store.underlying_bucket
                )));
            }
            self.stage_read_only(&existing.store.root, read_only);
            return Ok(existing);
        }
        let bucket_root = self.root.join("buckets").join(&underlying_bucket);
        std::fs::create_dir_all(bucket_root.join(OBJECTS_DIR)).map_err(|error| {
            provider_error(format!(
                "create local bucket directory {}: {error}",
                bucket_root.display()
            ))
        })?;
        // The names of the folders above the objects, which may be new.
        for folder in bucket_root.ancestors().take(5) {
            if let Err(error) = sync_folder(folder) {
                tracing::debug!(folder = %folder.display(), %error, "could not sync a folder");
            }
        }
        sweep_stale_uploads(bucket_root.join(OBJECTS_DIR));
        let canonical = std::fs::canonicalize(&bucket_root).unwrap_or_else(|_| bucket_root.clone());
        let root = self
            .roots
            .lock()
            .expect("local root registry poisoned")
            .entry(canonical)
            .or_default()
            .clone();
        self.stage_read_only(&root, read_only);
        let backend = Arc::new(LocalBackend {
            service: self.clone(),
            store: Arc::new(LocalStore {
                worker_bucket: worker_bucket.clone(),
                underlying_bucket,
                bucket_root,
                root,
            }),
        });
        self.stores
            .write()
            .expect("local store registry poisoned")
            .insert(worker_bucket, backend.clone());
        Ok(backend)
    }

    fn stage_read_only(&self, root: &Arc<RootState>, read_only: Option<bool>) {
        if let Some(read_only) = read_only {
            self.staged_read_only
                .lock()
                .expect("local read-only flags poisoned")
                .push((root.clone(), read_only));
        }
    }

    fn resolve_backend(&self, worker_bucket: &str) -> Option<Arc<LocalBackend>> {
        self.stores
            .read()
            .expect("local store registry poisoned")
            .get(worker_bucket)
            .cloned()
    }

    fn issue_token(&self, operation: &SignedOperation) -> Result<String, BackendError> {
        let payload = serde_json::to_vec(operation)
            .map_err(|error| provider_error(format!("serialize signed operation: {error}")))?;
        let encoded = URL_SAFE_NO_PAD.encode(payload);
        let mut mac = HmacSha256::new_from_slice(&self.signing_secret)
            .map_err(|error| provider_error(format!("initialize URL signer: {error}")))?;
        mac.update(encoded.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        Ok(format!("{encoded}.{signature}"))
    }

    fn verify_token(
        &self,
        token: &str,
        expected_kind: SignedKind,
    ) -> Result<SignedOperation, StatusCode> {
        let (encoded, signature) = token.split_once('.').ok_or(StatusCode::UNAUTHORIZED)?;
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| StatusCode::UNAUTHORIZED)?;
        let mut mac = HmacSha256::new_from_slice(&self.signing_secret)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        mac.update(encoded.as_bytes());
        mac.verify_slice(&signature)
            .map_err(|_| StatusCode::UNAUTHORIZED)?;
        let payload = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| StatusCode::UNAUTHORIZED)?;
        let operation: SignedOperation =
            serde_json::from_slice(&payload).map_err(|_| StatusCode::UNAUTHORIZED)?;
        if operation.kind != expected_kind || operation.expires_at < Utc::now().timestamp() {
            return Err(StatusCode::UNAUTHORIZED);
        }
        Ok(operation)
    }

    fn signed_url(&self, route: &str, operation: &SignedOperation) -> Result<String, BackendError> {
        let base = self.public_url.as_deref().ok_or_else(|| {
            BackendError::PresignUnsupported(
                "local signed transfers require providers.local.http configuration".into(),
            )
        })?;
        let token = self.issue_token(operation)?;
        let mut url = Url::parse(&format!("{}{}", base.trim_end_matches('/'), route))
            .map_err(|error| provider_error(format!("build signed local URL: {error}")))?;
        url.query_pairs_mut().append_pair("token", &token);
        Ok(url.into())
    }

    /// Under the commit lock of `directory`, so the changes of one key are
    /// told in the order they were made.
    fn emit(&self, directory: &Path, event: ObjectEventNormalized) {
        self.dispatcher.committed(directory, &event);
        let dispatcher = self.dispatcher.clone();
        tokio::spawn(async move {
            if !dispatcher.dispatch(event).await {
                tracing::warn!("one or more local object event subscribers did not acknowledge");
            }
        });
    }
}

pub struct LocalBackend {
    service: Arc<LocalService>,
    store: Arc<LocalStore>,
}

struct LocalStore {
    worker_bucket: String,
    underlying_bucket: String,
    bucket_root: PathBuf,
    /// Shared with every other bucket name and generation on this
    /// directory.
    root: Arc<RootState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredMetadata {
    key: String,
    data_file: String,
    content_type: String,
    cache_control: Option<String>,
    metadata: HashMap<String, String>,
    etag: String,
    size: u64,
    last_modified: DateTime<Utc>,
}

struct PendingUpload {
    file: File,
    temp: TempFile,
    data_path: PathBuf,
    metadata_path: PathBuf,
    hasher: Sha256,
    size: u64,
}

/// A staging file, removed when dropped unless it was committed: an upload
/// dropped mid-way (a client that disconnects, a cancelled call, a failed
/// write) leaves nothing in the objects directory.
struct TempFile {
    path: PathBuf,
    committed: bool,
}

impl TempFile {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            committed: false,
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// The file was renamed into place: nothing to remove.
    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl LocalBackend {
    /// An object's metadata and an open descriptor on its bytes, read under
    /// the commit lock so an overwrite cannot retire the data file between
    /// the two. Once open, the descriptor keeps this version readable.
    async fn open_object(&self, key: &str) -> Result<(StoredMetadata, File), BackendError> {
        let _guard = self.store.root.commit_lock.lock().await;
        let metadata = self.metadata(key).await?;
        let data_path = self.store.data_path(&metadata.data_file);
        let file = File::open(&data_path).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                BackendError::NotFound
            } else {
                provider_error(format!("read object {}: {error}", data_path.display()))
            }
        })?;
        Ok((metadata, file))
    }

    async fn metadata(&self, key: &str) -> Result<StoredMetadata, BackendError> {
        let metadata_path = self.store.metadata_path(key);
        let bytes = tokio::fs::read(&metadata_path).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                BackendError::NotFound
            } else {
                provider_error(format!(
                    "read metadata {}: {error}",
                    metadata_path.display()
                ))
            }
        })?;
        let metadata: StoredMetadata = serde_json::from_slice(&bytes).map_err(|error| {
            provider_error(format!(
                "parse local object metadata {}: {error}",
                metadata_path.display()
            ))
        })?;
        if metadata.key != key {
            return Err(provider_error("local object metadata key mismatch"));
        }
        Ok(metadata)
    }

    async fn begin_upload(&self, key: &str) -> Result<PendingUpload, BackendError> {
        let metadata_path = self.store.metadata_path(key);
        let parent = metadata_path
            .parent()
            .ok_or_else(|| provider_error("local object path has no parent"))?;
        tokio::fs::create_dir_all(parent).await.map_err(|error| {
            provider_error(format!("create object shard {}: {error}", parent.display()))
        })?;
        let mut nonce = [0_u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let digest = digest_of(key);
        let data_file = format!("{digest}-{}.data", hex::encode(nonce));
        let data_path = parent.join(&data_file);
        let temp_path = parent.join(format!("{data_file}-{TMP_SUFFIX}"));
        let file = File::create(&temp_path).await.map_err(|error| {
            provider_error(format!(
                "create upload temp file {}: {error}",
                temp_path.display()
            ))
        })?;
        // Held while the file is open: a sweep of stale staging files (this
        // process or another one on the same directory) skips it.
        let file = file.into_std().await;
        if let Err(error) = file.try_lock() {
            tracing::debug!(error = %error, "could not lock a local staging file");
        }
        let file = File::from_std(file);
        Ok(PendingUpload {
            file,
            temp: TempFile::new(temp_path),
            data_path,
            metadata_path,
            hasher: Sha256::new(),
            size: 0,
        })
    }

    async fn write_chunk(
        pending: &mut PendingUpload,
        chunk: &[u8],
        max_size_bytes: Option<u64>,
    ) -> Result<(), BackendError> {
        let next_size = pending.size.saturating_add(chunk.len() as u64);
        if max_size_bytes.is_some_and(|limit| next_size > limit) {
            return Err(BackendError::ObjectTooLarge {
                actual_size: next_size,
                cap: max_size_bytes.unwrap_or_default(),
            });
        }
        pending
            .file
            .write_all(chunk)
            .await
            .map_err(|error| provider_error(format!("write local upload: {error}")))?;
        pending.hasher.update(chunk);
        pending.size = next_size;
        Ok(())
    }

    /// Make a pending upload the object at `key`. With `if_none_match` the
    /// commit is refused (`AlreadyExists`) when the key holds an object,
    /// checked under the commit lock so two such writes cannot both win.
    async fn commit_upload(
        &self,
        mut pending: PendingUpload,
        key: String,
        content_type: String,
        cache_control: Option<String>,
        metadata: HashMap<String, String>,
        if_none_match: bool,
    ) -> Result<StoredMetadata, BackendError> {
        pending
            .file
            .flush()
            .await
            .map_err(|error| provider_error(format!("flush local upload: {error}")))?;
        pending
            .file
            .sync_data()
            .await
            .map_err(|error| provider_error(format!("sync local upload: {error}")))?;
        let stored = StoredMetadata {
            key: key.clone(),
            data_file: pending
                .data_path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| provider_error("local data path is not valid UTF-8"))?
                .to_string(),
            content_type,
            cache_control,
            metadata,
            etag: format!("\"{}\"", hex::encode(pending.hasher.finalize())),
            size: pending.size,
            last_modified: Utc::now(),
        };
        let encoded = serde_json::to_vec(&stored)
            .map_err(|error| provider_error(format!("serialize local object metadata: {error}")))?;
        let metadata_temp = TempFile::new(
            pending
                .metadata_path
                .with_extension(format!("json-{}-{TMP_SUFFIX}", rand::random::<u64>())),
        );
        write_synced(metadata_temp.path(), encoded)
            .await
            .map_err(|error| {
                provider_error(format!(
                    "write metadata temp file {}: {error}",
                    metadata_temp.path().display()
                ))
            })?;

        let guard = self.store.root.commit_lock.lock().await;
        if self.store.root.read_only() {
            return Err(BackendError::ReadOnly);
        }
        if if_none_match {
            self.refuse_taken(&pending.metadata_path).await?;
        }
        let previous = tokio::fs::read(&pending.metadata_path)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice::<StoredMetadata>(&bytes).ok());
        tokio::fs::rename(pending.temp.path(), &pending.data_path)
            .await
            .map_err(|error| {
                provider_error(format!(
                    "commit object {}: {error}",
                    pending.data_path.display()
                ))
            })?;
        pending.temp.commit();
        tokio::fs::rename(metadata_temp.path(), &pending.metadata_path)
            .await
            .map_err(|error| {
                provider_error(format!(
                    "commit metadata {}: {error}",
                    pending.metadata_path.display()
                ))
            })?;
        metadata_temp.commit();
        self.emit_created(&stored);
        drop(guard);
        let replaced = previous.filter(|previous| previous.data_file != stored.data_file);
        self.store
            .sync_shard(&pending.metadata_path, replaced.map(|old| old.data_file))
            .await?;
        Ok(stored)
    }

    fn emit_created(&self, metadata: &StoredMetadata) {
        let event = ObjectEventNormalized {
            bucket: self.store.worker_bucket.clone(),
            key: metadata.key.clone(),
            size: metadata.size,
            etag: metadata.etag.clone(),
            content_type: Some(metadata.content_type.clone()),
            created_at: Some(metadata.last_modified),
            deleted_at: None,
            event_kind: EventKind::Created,
            old_version: false,
            raw_event_id: random_event_id(),
        };
        self.service.emit(&self.store.bucket_root, event);
    }

    fn emit_deleted(&self, key: String) {
        let event = ObjectEventNormalized {
            bucket: self.store.worker_bucket.clone(),
            key,
            size: 0,
            etag: String::new(),
            content_type: None,
            created_at: None,
            deleted_at: Some(Utc::now()),
            event_kind: EventKind::Deleted,
            old_version: false,
            raw_event_id: random_event_id(),
        };
        self.service.emit(&self.store.bucket_root, event);
    }

    async fn abort_upload(pending: PendingUpload) {
        let PendingUpload { file, temp, .. } = pending;
        drop(file);
        let _ = tokio::fs::remove_file(temp.path()).await;
    }

    /// Refuse a key that holds an object. Who wrote it and got no answer
    /// takes this for one, so the disk has to hold it first.
    async fn refuse_taken(&self, metadata_path: &Path) -> Result<(), BackendError> {
        if self.exists(metadata_path).await? {
            self.store.sync_shard(metadata_path, None).await?;
            return Err(BackendError::AlreadyExists);
        }
        Ok(())
    }

    /// Whether a metadata file is there.
    async fn exists(&self, metadata_path: &Path) -> Result<bool, BackendError> {
        tokio::fs::try_exists(metadata_path)
            .await
            .map_err(|error| provider_error(format!("stat local object: {error}")))
    }

    async fn stream_into_pending<S, E>(
        &self,
        stream: S,
        key: String,
        content_type: String,
        max_size_bytes: Option<u64>,
        if_none_match: bool,
    ) -> Result<StoredMetadata, BackendError>
    where
        S: Stream<Item = Result<Bytes, E>>,
        E: Display,
    {
        // Refuse before reading a byte when the key is already taken; the
        // commit checks again under the lock.
        if if_none_match {
            self.refuse_taken(&self.store.metadata_path(&key)).await?;
        }
        let mut pending = self.begin_upload(&key).await?;
        futures_util::pin_mut!(stream);
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(error) => {
                    Self::abort_upload(pending).await;
                    return Err(provider_error(format!("read upload stream: {error}")));
                }
            };
            if let Err(error) = Self::write_chunk(&mut pending, &chunk, max_size_bytes).await {
                Self::abort_upload(pending).await;
                return Err(error);
            }
        }
        self.commit_upload(
            pending,
            key,
            content_type,
            None,
            HashMap::new(),
            if_none_match,
        )
        .await
    }

    /// Another handle on the same bucket, for work that outlives `&self`.
    fn handle(&self) -> LocalBackend {
        LocalBackend {
            service: self.service.clone(),
            store: self.store.clone(),
        }
    }
}

/// A relay upload into a local bucket: a pending file in the objects
/// directory, committed like any other upload.
struct LocalRelayUpload {
    backend: LocalBackend,
    pending: Option<PendingUpload>,
    /// The staging file of an upload that was given up, until it is removed.
    given_up: Option<TempFile>,
    key: String,
    content_type: String,
    if_none_match: bool,
}

#[async_trait]
impl RelayUpload for LocalRelayUpload {
    /// Every write goes straight to the staging file.
    fn buffer_bytes(&self) -> u64 {
        0
    }
    async fn write(&mut self, bytes: &[u8]) -> Result<(), BackendError> {
        let pending = self
            .pending
            .as_mut()
            .ok_or_else(|| provider_error("the local upload is closed"))?;
        LocalBackend::write_chunk(pending, bytes, None).await
    }

    async fn finish(&mut self) -> Result<PutResp, BackendError> {
        let pending = self
            .pending
            .take()
            .ok_or_else(|| provider_error("the local upload is closed"))?;
        let stored = self
            .backend
            .commit_upload(
                pending,
                self.key.clone(),
                self.content_type.clone(),
                None,
                HashMap::new(),
                self.if_none_match,
            )
            .await?;
        Ok(PutResp {
            etag: stored.etag,
            size: stored.size,
            version_id: None,
        })
    }

    async fn abort(&mut self) -> Result<(), BackendError> {
        if let Some(PendingUpload { file, temp, .. }) = self.pending.take() {
            drop(file);
            self.given_up = Some(temp);
        }
        if let Some(temp) = &self.given_up {
            match tokio::fs::remove_file(temp.path()).await {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(provider_error(format!(
                        "remove staging file {}: {error}",
                        temp.path().display()
                    )));
                }
                _ => self.given_up = None,
            }
        }
        Ok(())
    }
}

impl LocalStore {
    fn metadata_path(&self, key: &str) -> PathBuf {
        let digest = digest_of(key);
        let directory = self.bucket_root.join(OBJECTS_DIR).join(&digest[..2]);
        directory.join(format!("{digest}.json"))
    }

    fn data_path(&self, data_file: &str) -> PathBuf {
        let shard = data_file.get(..2).unwrap_or("__");
        self.bucket_root
            .join(OBJECTS_DIR)
            .join(shard)
            .join(data_file)
    }

    /// Have the disk hold what was renamed or removed in the shard of
    /// `metadata_path`, and the name of the shard itself, which may be new.
    /// Only then `retired` goes, a data file that no metadata names any more:
    /// a power cut before could bring back the metadata that did. All of it
    /// is done when the caller goes away in the middle, too.
    async fn sync_shard(
        &self,
        metadata_path: &Path,
        retired: Option<String>,
    ) -> Result<(), BackendError> {
        let Some(shard) = metadata_path.parent().map(Path::to_path_buf) else {
            return Ok(());
        };
        let retired = retired.map(|data_file| self.data_path(&data_file));
        let root = self.root.clone();
        let synced = tokio::task::spawn_blocking(move || {
            match sync_folder(&shard) {
                // Nothing was ever in it.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                synced => synced?,
            }
            let named = || root.named_shards.lock().expect("named shards poisoned");
            if !named().contains(&shard) {
                sync_folder(shard.parent().unwrap_or(&shard))?;
                named().insert(shard);
            }
            if let Some(retired) = retired {
                let _ = std::fs::remove_file(retired);
            }
            Ok::<_, std::io::Error>(())
        });
        synced
            .await
            .map_err(std::io::Error::from)
            .and_then(|synced| synced)
            .map_err(|error| provider_error(format!("sync local object folder: {error}")))
    }

    async fn all_metadata(&self) -> Result<Vec<StoredMetadata>, BackendError> {
        let root = self.bucket_root.join(OBJECTS_DIR);
        tokio::task::spawn_blocking(move || scan_metadata(&root))
            .await
            .map_err(|error| provider_error(format!("join local metadata scan: {error}")))?
    }
}

#[async_trait]
impl Backend for LocalBackend {
    async fn put(&self, req: PutReq) -> Result<PutResp, BackendError> {
        let mut pending = self.begin_upload(&req.key).await?;
        if let Err(error) = Self::write_chunk(&mut pending, &req.body, None).await {
            Self::abort_upload(pending).await;
            return Err(error);
        }
        let stored = self
            .commit_upload(
                pending,
                req.key,
                req.content_type,
                req.cache_control,
                req.metadata,
                req.if_none_match,
            )
            .await?;
        Ok(PutResp {
            etag: stored.etag,
            size: stored.size,
            version_id: None,
        })
    }

    async fn get(&self, req: GetReq) -> Result<GetResp, BackendError> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        reject_version(req.version_id.as_deref())?;
        // Keep an overwrite from retiring the referenced data file between
        // reading its metadata and opening its bytes.
        let (metadata, file) = {
            let _guard = self.store.root.commit_lock.lock().await;
            let metadata = self.metadata(&req.key).await?;
            let (start, end) = match req.range {
                Some(range) => range.span(metadata.size)?,
                None => (0, metadata.size),
            };
            ByteRange::check_cap(start, end, req.max_inline_bytes)?;
            let data_path = self.store.data_path(&metadata.data_file);
            let file = File::open(&data_path).await.map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    BackendError::NotFound
                } else {
                    provider_error(format!("read object {}: {error}", data_path.display()))
                }
            })?;
            (metadata, (file, start, end))
        };
        // Once open, the descriptor keeps this version readable even if an
        // overwrite retires its directory entry.
        let (mut file, start, end) = file;
        if start > 0 {
            file.seek(std::io::SeekFrom::Start(start))
                .await
                .map_err(|error| provider_error(format!("seek local object: {error}")))?;
        }
        let mut body = Vec::with_capacity((end - start) as usize);
        file.take(end - start)
            .read_to_end(&mut body)
            .await
            .map_err(|error| provider_error(format!("read local object: {error}")))?;
        Ok(GetResp {
            body,
            content_type: metadata.content_type,
            etag: metadata.etag,
            last_modified: metadata.last_modified,
            size: metadata.size,
            offset: start,
            headers: Some(ObjectHeaders {
                cache_control: metadata.cache_control,
                metadata: metadata.metadata,
            }),
        })
    }

    async fn head(&self, req: HeadReq) -> Result<HeadResp, BackendError> {
        reject_version(req.version_id.as_deref())?;
        if req.checksum_mode {
            return Err(BackendError::PresignUnsupported(
                "checksum-enabled HEAD is unsupported".into(),
            ));
        }
        let metadata = self.metadata(&req.key).await?;
        Ok(HeadResp {
            metadata: (!metadata.metadata.is_empty()).then_some(metadata.metadata),
            checksum_sha256: None,
            checksum_type: None,
            content_type: metadata.content_type,
            cache_control: metadata.cache_control,
            etag: metadata.etag,
            last_modified: metadata.last_modified,
            size: metadata.size,
            may_need_key: false,
        })
    }

    async fn delete(&self, req: DeleteReq) -> Result<DeleteResp, BackendError> {
        reject_version(req.version_id.as_deref())?;
        let metadata_path = self.store.metadata_path(&req.key);
        let guard = self.store.root.commit_lock.lock().await;
        if self.store.root.read_only() {
            return Err(BackendError::ReadOnly);
        }
        if !self.exists(&metadata_path).await? {
            // An earlier delete may have got no answer.
            self.store.sync_shard(&metadata_path, None).await?;
            return Ok(DeleteResp { deleted: false });
        }
        let metadata = self.metadata(&req.key).await?;
        tokio::fs::remove_file(&metadata_path)
            .await
            .map_err(|error| provider_error(format!("delete object metadata: {error}")))?;
        self.emit_deleted(req.key);
        drop(guard);
        self.store
            .sync_shard(&metadata_path, Some(metadata.data_file))
            .await?;
        Ok(DeleteResp { deleted: true })
    }

    /// One pass over the bucket's metadata, a shard after another by name. Its
    /// pages would each read all of it again.
    async fn scan(
        &self,
        from: Option<String>,
        visit: &mut (dyn FnMut(Vec<ObjectSummary>) -> ControlFlow<Option<String>> + Send),
    ) -> Result<Option<String>, BackendError> {
        let root = self.store.bucket_root.join(OBJECTS_DIR);
        let (batches, mut next) = tokio::sync::mpsc::channel(1);
        // The objects go by the digest of their keys, which names their files: a
        // scan goes on after the digest of the last one that was seen.
        let walk = tokio::task::spawn_blocking(move || {
            let mut batch: Vec<ObjectSummary> = Vec::with_capacity(SCAN_BATCH);
            let from = from.as_deref();
            let walked = shards_from(&root, from).and_then(|(shards, listed)| {
                let mut whole = listed;
                for shard in shards {
                    let walked = each_in_shard(&shard, from, &mut |metadata| {
                        batch.push(metadata.into());
                        // Closed: nobody reads any more, whatever the bucket
                        // holds.
                        if batch.len() < SCAN_BATCH {
                            return match batches.is_closed() {
                                true => ControlFlow::Break(()),
                                false => ControlFlow::Continue(()),
                            };
                        }
                        let full = std::mem::replace(&mut batch, Vec::with_capacity(SCAN_BATCH));
                        match batches.blocking_send(full) {
                            Ok(()) => ControlFlow::Continue(()),
                            Err(_) => ControlFlow::Break(()),
                        }
                    });
                    match walked {
                        Ok(ControlFlow::Continue(())) => {}
                        Ok(ControlFlow::Break(())) => return whole,
                        Err(error) => whole = whole.and(gone_is_fine(error)),
                    }
                }
                whole
            });
            if !batch.is_empty() {
                let _ = batches.blocking_send(batch);
            }
            walked
        });
        let mut stopped = None;
        while let Some(batch) = next.recv().await {
            let last = batch.last().map(|object| object.key.clone());
            if let ControlFlow::Break(after) = visit(batch) {
                stopped = after.or(last).map(|key| digest_of(&key));
                break;
            }
        }
        drop(next);
        walk.await
            .map_err(|error| provider_error(format!("join local metadata scan: {error}")))?
            .map_err(|error| provider_error(format!("read the local bucket: {error}")))?;
        Ok(stopped)
    }

    async fn list(&self, req: ListReq) -> Result<ListResp, BackendError> {
        let all = self.store.all_metadata().await?;
        let delimiter = req.delimiter.as_deref();
        let mut entries: BTreeMap<(String, u8), ListEntry> = BTreeMap::new();
        for metadata in all {
            if !metadata.key.starts_with(&req.prefix) {
                continue;
            }
            let remainder = &metadata.key[req.prefix.len()..];
            if let Some(delimiter) = delimiter
                && let Some(index) = remainder.find(delimiter)
            {
                let prefix = format!("{}{}", req.prefix, &remainder[..index + delimiter.len()]);
                entries
                    .entry((prefix.clone(), 0))
                    .or_insert(ListEntry::Prefix(prefix));
                continue;
            }
            let key = metadata.key.clone();
            entries.insert((key, 1), ListEntry::Object(metadata));
        }

        let cursor = req.cursor.as_deref().map(decode_cursor).transpose()?;
        let mut filtered = entries
            .into_iter()
            .filter(|(entry_cursor, _)| cursor.as_ref().is_none_or(|value| entry_cursor > value));
        let mut selected = Vec::new();
        for _ in 0..req.limit.max(1) {
            if let Some(entry) = filtered.next() {
                selected.push(entry);
            } else {
                break;
            }
        }
        let has_more = filtered.next().is_some();
        let next_cursor = has_more
            .then(|| selected.last().map(|(cursor, _)| encode_cursor(cursor)))
            .flatten();
        let mut objects = Vec::new();
        let mut common_prefixes = Vec::new();
        for (_, entry) in selected {
            match entry {
                ListEntry::Prefix(prefix) => common_prefixes.push(prefix),
                ListEntry::Object(metadata) => objects.push(metadata.into()),
            }
        }
        Ok(ListResp {
            objects,
            common_prefixes,
            next_cursor,
        })
    }

    async fn presign(&self, req: PresignReq) -> Result<PresignResp, BackendError> {
        let expires_at = Utc::now() + chrono::Duration::seconds(req.expires_in_seconds as i64);
        let kind = match req.method {
            PresignMethod::Get => SignedKind::Download,
            PresignMethod::Put => SignedKind::Put,
        };
        // The listener checks the PUT's Content-Type against the signed one
        // (octet-stream when none was signed); `if_none_match` rides in the
        // token and is checked when the upload commits.
        let headers = match kind {
            SignedKind::Put => HashMap::from([(
                "Content-Type".to_string(),
                req.content_type
                    .clone()
                    .unwrap_or_else(|| "application/octet-stream".to_string()),
            )]),
            _ => HashMap::new(),
        };
        let operation = SignedOperation {
            kind,
            bucket: self.store.worker_bucket.clone(),
            key: req.key,
            expires_at: expires_at.timestamp(),
            content_type: req.content_type,
            max_size_bytes: None,
            response_content_disposition: req.response_content_disposition,
            response_content_type: req.response_content_type,
            if_none_match: kind == SignedKind::Put && req.if_none_match,
        };
        let route = if kind == SignedKind::Download {
            "/v1/objects/download"
        } else {
            "/v1/objects/upload"
        };
        Ok(PresignResp {
            url: self.service.signed_url(route, &operation)?,
            expires_at,
            headers,
        })
    }

    async fn presign_post(&self, req: PresignPostReq) -> Result<PresignPostResp, BackendError> {
        let expires_at = Utc::now() + chrono::Duration::seconds(req.expires_in_seconds as i64);
        let operation = SignedOperation {
            kind: SignedKind::Post,
            bucket: self.store.worker_bucket.clone(),
            key: req.key.clone(),
            expires_at: expires_at.timestamp(),
            content_type: Some(req.content_type.clone()),
            max_size_bytes: req.max_size_bytes,
            response_content_disposition: None,
            response_content_type: None,
            if_none_match: false,
        };
        Ok(PresignPostResp {
            url: self.service.signed_url("/v1/objects/upload", &operation)?,
            fields: HashMap::from([
                ("key".to_string(), req.key),
                ("Content-Type".to_string(), req.content_type),
            ]),
            expires_at,
        })
    }

    async fn copy_from(
        &self,
        source: &dyn Backend,
        req: &CopyReq,
    ) -> Result<Option<CopyResp>, BackendError> {
        use tokio::io::AsyncReadExt;
        let Some(source) = source.as_any().downcast_ref::<LocalBackend>() else {
            return Ok(None);
        };
        let (metadata, mut file) = source.open_object(&req.source_key).await?;
        let mut pending = self.begin_upload(&req.key).await?;
        let mut buffer = vec![0_u8; 1024 * 1024];
        loop {
            let read = match file.read(&mut buffer).await {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) => {
                    Self::abort_upload(pending).await;
                    return Err(provider_error(format!("read local object: {error}")));
                }
            };
            if let Err(error) = Self::write_chunk(&mut pending, &buffer[..read], None).await {
                Self::abort_upload(pending).await;
                return Err(error);
            }
        }
        if pending.size != metadata.size {
            let copied = pending.size;
            Self::abort_upload(pending).await;
            return Err(provider_error(format!(
                "local object {} has {copied} bytes, its metadata says {}",
                req.source_key, metadata.size
            )));
        }
        let cache_control = if req.keeps_headers() {
            metadata.cache_control
        } else {
            req.cache_control.clone()
        };
        let stored = self
            .commit_upload(
                pending,
                req.key.clone(),
                req.content_type.clone().unwrap_or(metadata.content_type),
                cache_control,
                req.metadata.clone().unwrap_or(metadata.metadata),
                req.if_none_match,
            )
            .await?;
        Ok(Some(CopyResp {
            etag: stored.etag,
            size: stored.size,
            version_id: None,
        }))
    }

    /// A rename: the source's bytes get a second name (a hard link) under
    /// the destination, its metadata is written there, and the source is
    /// removed, all under the commit lock. No byte is copied. `Ok(None)`
    /// when the filesystem cannot link (the handler copies instead).
    async fn move_object(&self, req: &MoveReq) -> Result<Option<MoveResp>, BackendError> {
        if req.source_key == req.key {
            return Err(BackendError::Provider {
                inner_code: Some("InvalidRequest".into()),
                message: "the source and the destination are the same key".into(),
            });
        }
        let source_path = self.store.metadata_path(&req.source_key);
        let target_path = self.store.metadata_path(&req.key);
        let parent = target_path
            .parent()
            .ok_or_else(|| provider_error("local object path has no parent"))?
            .to_path_buf();
        tokio::fs::create_dir_all(&parent).await.map_err(|error| {
            provider_error(format!("create object shard {}: {error}", parent.display()))
        })?;
        let guard = self.store.root.commit_lock.lock().await;
        if self.store.root.read_only() {
            return Err(BackendError::ReadOnly);
        }
        let source = self.metadata(&req.source_key).await?;
        if req.if_none_match {
            self.refuse_taken(&target_path).await?;
        }
        let previous = tokio::fs::read(&target_path)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice::<StoredMetadata>(&bytes).ok());
        let mut nonce = [0_u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let digest = digest_of(&req.key);
        let data_file = format!("{digest}-{}.data", hex::encode(nonce));
        let data_path = parent.join(&data_file);
        if let Err(error) =
            tokio::fs::hard_link(self.store.data_path(&source.data_file), &data_path).await
        {
            tracing::debug!(error = %error, "local move falls back to a copy: no hard link");
            return Ok(None);
        }
        let linked = TempFile::new(data_path);
        let stored = StoredMetadata {
            key: req.key.clone(),
            data_file,
            last_modified: Utc::now(),
            ..source.clone()
        };
        let encoded = serde_json::to_vec(&stored)
            .map_err(|error| provider_error(format!("serialize local object metadata: {error}")))?;
        let metadata_temp = TempFile::new(
            target_path.with_extension(format!("json-{}-{TMP_SUFFIX}", rand::random::<u64>())),
        );
        write_synced(metadata_temp.path(), encoded)
            .await
            .map_err(|error| provider_error(format!("write metadata temp file: {error}")))?;
        tokio::fs::rename(metadata_temp.path(), &target_path)
            .await
            .map_err(|error| {
                provider_error(format!(
                    "commit metadata {}: {error}",
                    target_path.display()
                ))
            })?;
        metadata_temp.commit();
        linked.commit();
        self.emit_created(&stored);
        // Before the source goes.
        self.store
            .sync_shard(&target_path, previous.map(|old| old.data_file))
            .await?;
        // Still under the lock: the source is the version that was linked.
        let source_removal = match tokio::fs::remove_file(&source_path).await {
            Ok(()) => {
                self.emit_deleted(req.source_key.clone());
                let gone = self.store.sync_shard(&source_path, Some(source.data_file));
                if let Err(error) = gone.await {
                    tracing::warn!(%error, "a power cut may bring a moved object's source back");
                }
                SourceRemoval::deleted(SourceCheck::Conditional)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.emit_deleted(req.source_key.clone());
                SourceRemoval::deleted(SourceCheck::Conditional)
            }
            Err(error) => SourceRemoval::failed(
                SourceCheck::Conditional,
                provider_error(format!("remove the moved source's metadata: {error}")),
            ),
        };
        drop(guard);
        Ok(Some(MoveResp {
            etag: stored.etag,
            size: stored.size,
            version_id: None,
            source: source_removal,
        }))
    }

    async fn begin_relay_upload(
        &self,
        req: RelayUploadReq,
    ) -> Result<Box<dyn RelayUpload>, BackendError> {
        let pending = self.begin_upload(&req.key).await?;
        Ok(Box::new(LocalRelayUpload {
            backend: self.handle(),
            pending: Some(pending),
            given_up: None,
            key: req.key,
            content_type: req.content_type,
            if_none_match: req.if_none_match,
        }))
    }

    fn directory(&self) -> Option<&Path> {
        Some(&self.store.bucket_root)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn provider(&self) -> &'static str {
        "local"
    }

    fn source(&self) -> String {
        super::source_name("local", None, &[&self.store.bucket_root.to_string_lossy()])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SignedKind {
    Download,
    Put,
    Post,
}

#[derive(Debug, Serialize, Deserialize)]
struct SignedOperation {
    kind: SignedKind,
    bucket: String,
    key: String,
    expires_at: i64,
    content_type: Option<String>,
    max_size_bytes: Option<u64>,
    response_content_disposition: Option<String>,
    response_content_type: Option<String>,
    /// A PUT that commits only when the key holds no object (412 else).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    if_none_match: bool,
}

#[derive(Deserialize)]
struct TokenQuery {
    token: String,
}

async fn download_handler(
    State(state): State<LocalHttpState>,
    Query(query): Query<TokenQuery>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let Some(service) = active_service(&state).await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let operation = match service.verify_token(&query.token, SignedKind::Download) {
        Ok(value) => value,
        Err(status) => return status.into_response(),
    };
    let backend = match service.resolve_backend(&operation.bucket) {
        Some(value) => value,
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    // Open the version referenced by the metadata while overwrites are
    // excluded. Once open, the stream owns the file descriptor even if a
    // later overwrite retires the old directory entry.
    let (metadata, file) = {
        let _guard = backend.store.root.commit_lock.lock().await;
        let metadata = match backend.metadata(&operation.key).await {
            Ok(value) => value,
            Err(error) => return backend_error_response(error),
        };
        let data_path = backend.store.data_path(&metadata.data_file);
        let file = match File::open(&data_path).await {
            Ok(value) => value,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return StatusCode::NOT_FOUND.into_response();
            }
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        (metadata, file)
    };
    let content_type = operation
        .response_content_type
        .as_deref()
        .unwrap_or(&metadata.content_type);
    let last_modified = metadata.last_modified.to_rfc2822();

    // `If-Range` only lets the range through when it names this version.
    let range_header = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    let if_range_matches = headers
        .get(header::IF_RANGE)
        .and_then(|value| value.to_str().ok())
        .is_none_or(|value| {
            let value = value.trim();
            value == metadata.etag || value == last_modified
        });
    let range = match range_header.filter(|_| if_range_matches) {
        Some(value) => parse_range_header(value, metadata.size),
        None => RangeRequest::Full,
    };
    let (status, start, length) = match range {
        RangeRequest::Full => (StatusCode::OK, 0, metadata.size),
        RangeRequest::Partial { start, end } => {
            (StatusCode::PARTIAL_CONTENT, start, end - start + 1)
        }
        RangeRequest::Unsatisfiable => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{}", metadata.size))
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };

    let mut response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, length.to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, metadata.etag.clone())
        .header(header::LAST_MODIFIED, last_modified)
        // Objects are data, never pages of the listener's origin: no type
        // sniffing, and anything a browser renders runs sandboxed.
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "sandbox");
    if status == StatusCode::PARTIAL_CONTENT {
        response = response.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{}", start + length - 1, metadata.size),
        );
    }
    if let Some(disposition) = operation.response_content_disposition {
        let Ok(value) = HeaderValue::from_str(&disposition) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        response = response.header(header::CONTENT_DISPOSITION, value);
    }
    if method == Method::HEAD {
        return response
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    let mut file = file;
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    response
        .body(Body::from_stream(ReaderStream::new(file.take(length))))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// What a `Range` request header asks of an object of a given size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeRequest {
    /// No usable range: answer 200 with the whole object. Also for a
    /// malformed header, another unit, and several ranges (`bytes=0-1,5-6`):
    /// RFC 9110 lets a server ignore Range, and players never ask for more
    /// than one.
    Full,
    /// `start..=end`, clamped to the object.
    Partial { start: u64, end: u64 },
    /// 416 with `Content-Range: bytes */size`: the range starts at or past
    /// the end, or is the empty suffix `bytes=-0` (any range of an empty
    /// object).
    Unsatisfiable,
}

/// Parse `bytes=a-b`, `bytes=a-` and `bytes=-n` against `size`.
pub fn parse_range_header(value: &str, size: u64) -> RangeRequest {
    let Some((unit, spec)) = value.trim().split_once('=') else {
        return RangeRequest::Full;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return RangeRequest::Full;
    }
    let spec = spec.trim();
    if spec.contains(',') {
        return RangeRequest::Full;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return RangeRequest::Full;
    };
    let (first, last) = (first.trim(), last.trim());
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match (first.is_empty(), last.is_empty()) {
        // `-n`: the last n bytes.
        (true, false) => {
            let Some(n) = digits(last).then(|| last.parse::<u64>().ok()).flatten() else {
                return RangeRequest::Full;
            };
            if n == 0 || size == 0 {
                return RangeRequest::Unsatisfiable;
            }
            RangeRequest::Partial {
                start: size.saturating_sub(n),
                end: size - 1,
            }
        }
        // `a-` or `a-b`.
        (false, _) => {
            let Some(start) = digits(first).then(|| first.parse::<u64>().ok()).flatten() else {
                return RangeRequest::Full;
            };
            let end = if last.is_empty() {
                None
            } else {
                match digits(last).then(|| last.parse::<u64>().ok()).flatten() {
                    Some(end) if end >= start => Some(end),
                    // `b < a` or garbage: an invalid range set is ignored.
                    _ => return RangeRequest::Full,
                }
            };
            if start >= size {
                return RangeRequest::Unsatisfiable;
            }
            RangeRequest::Partial {
                start,
                end: end.map_or(size - 1, |end| end.min(size - 1)),
            }
        }
        (true, true) => RangeRequest::Full,
    }
}

async fn put_upload_handler(
    State(state): State<LocalHttpState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let Some(service) = active_service(&state).await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let operation = match service.verify_token(&query.token, SignedKind::Put) {
        Ok(value) => value,
        Err(status) => return status.into_response(),
    };
    let backend = match service.resolve_backend(&operation.bucket) {
        Some(value) => value,
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    // A URL signed before the bucket became read-only is refused too (the
    // commit checks again, under the lock, for an upload already running).
    if backend.store.root.read_only() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let content_type = operation
        .content_type
        .unwrap_or_else(|| "application/octet-stream".to_string());
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some(content_type.as_str())
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match backend
        .stream_into_pending(
            body.into_data_stream(),
            operation.key,
            content_type,
            operation.max_size_bytes,
            operation.if_none_match,
        )
        .await
    {
        Ok(stored) => upload_response(stored),
        Err(error) => backend_error_response(error),
    }
}

async fn post_upload_handler(
    State(state): State<LocalHttpState>,
    Query(query): Query<TokenQuery>,
    mut multipart: Multipart,
) -> Response {
    let Some(service) = active_service(&state).await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let operation = match service.verify_token(&query.token, SignedKind::Post) {
        Ok(value) => value,
        Err(status) => return status.into_response(),
    };
    let backend = match service.resolve_backend(&operation.bucket) {
        Some(value) => value,
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    if backend.store.root.read_only() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let expected_content_type = operation
        .content_type
        .clone()
        .unwrap_or_else(|| "application/octet-stream".to_string());
    let mut form_key = None;
    let mut form_content_type = None;
    let mut stored = None;
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(value)) => value,
            Ok(None) => break,
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        };
        let name = field.name().unwrap_or_default().to_string();
        match name.as_str() {
            "key" => match field.text().await {
                Ok(value) => form_key = Some(value),
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            },
            "Content-Type" => match field.text().await {
                Ok(value) => form_content_type = Some(value),
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            },
            "file" => {
                if stored.is_some() {
                    return StatusCode::BAD_REQUEST.into_response();
                }
                if form_key.as_deref() != Some(operation.key.as_str())
                    || form_content_type.as_deref() != Some(expected_content_type.as_str())
                {
                    // Require policy fields before `file`, matching the fields
                    // order returned by presignPost and preventing an invalid
                    // multipart request from committing any bytes.
                    return StatusCode::BAD_REQUEST.into_response();
                }
                match backend
                    .stream_into_pending(
                        field,
                        operation.key.clone(),
                        expected_content_type.clone(),
                        operation.max_size_bytes,
                        operation.if_none_match,
                    )
                    .await
                {
                    Ok(value) => stored = Some(value),
                    Err(error) => return backend_error_response(error),
                }
            }
            _ => {}
        }
    }
    if form_key.as_deref() != Some(operation.key.as_str())
        || form_content_type.as_deref() != Some(expected_content_type.as_str())
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match stored {
        Some(value) => upload_response(value),
        None => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn active_service(state: &LocalHttpState) -> Option<Arc<LocalService>> {
    let _gate = state.reconfigure_gate.read().await;
    state.active.read().await.clone()
}

fn upload_response(stored: StoredMetadata) -> Response {
    (
        StatusCode::CREATED,
        Json(serde_json::json!({
            "etag": stored.etag,
            "size": stored.size,
            "key": stored.key,
        })),
    )
        .into_response()
}

fn backend_error_response(error: BackendError) -> Response {
    match error {
        BackendError::NotFound => StatusCode::NOT_FOUND.into_response(),
        BackendError::AlreadyExists => StatusCode::PRECONDITION_FAILED.into_response(),
        BackendError::ReadOnly => StatusCode::FORBIDDEN.into_response(),
        BackendError::SourceChanged => StatusCode::PRECONDITION_FAILED.into_response(),
        BackendError::ObjectTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        BackendError::AuthFailed(_) => StatusCode::UNAUTHORIZED.into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

enum ListEntry {
    Prefix(String),
    Object(StoredMetadata),
}

impl From<StoredMetadata> for ObjectSummary {
    fn from(metadata: StoredMetadata) -> Self {
        Self {
            key: metadata.key,
            etag: metadata.etag,
            size: metadata.size,
            last_modified: metadata.last_modified,
            content_type: Some(metadata.content_type),
        }
    }
}

fn scan_metadata(root: &Path) -> Result<Vec<StoredMetadata>, BackendError> {
    let mut out = Vec::new();
    // What cannot be read is left out of a listing.
    let _ = each_metadata(root, &mut |metadata| {
        out.push(metadata);
        ControlFlow::Continue(())
    });
    Ok(out)
}

/// Show `visit` the metadata of every object under `root`, until it answers
/// `Break`. A folder that cannot be read leaves its objects out; the others
/// are shown all the same, and the failure is the answer in the end.
fn each_metadata(
    root: &Path,
    visit: &mut dyn FnMut(StoredMetadata) -> ControlFlow<()>,
) -> std::io::Result<()> {
    let (shards, mut whole) = shards_from(root, None)?;
    for shard in shards {
        match each_in_shard(&shard, None, visit) {
            Ok(ControlFlow::Continue(())) => {}
            Ok(ControlFlow::Break(())) => return Ok(()),
            Err(error) => whole = whole.and(gone_is_fine(error)),
        }
    }
    whole
}

/// The digest of a key: `<its first two digits>/<all of it>.json` holds the
/// object's metadata.
fn digest_of(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

/// The shards of `root` that hold a digest after `from`, in order, and whether
/// all of them could be listed.
fn shards_from(
    root: &Path,
    from: Option<&str>,
) -> std::io::Result<(Vec<std::fs::DirEntry>, std::io::Result<()>)> {
    let mut whole = Ok(());
    let mut shards = Vec::new();
    let first = from.map(|from| from.get(..2).unwrap_or(from));
    for shard in std::fs::read_dir(root)? {
        match shard {
            Ok(shard) if first.is_none_or(|first| *shard.file_name() >= *first) => {
                shards.push(shard)
            }
            Ok(_) => {}
            Err(error) => whole = whole.and(gone_is_fine(error)),
        }
    }
    shards.sort_by_key(std::fs::DirEntry::file_name);
    Ok((shards, whole))
}

/// What was removed since the directory above it was read is no failure.
fn gone_is_fine(error: std::io::Error) -> std::io::Result<()> {
    match error.kind() {
        std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(error),
    }
}

/// Show `visit` the metadata of the objects of `shard`, by their digests and
/// only those after `from`.
fn each_in_shard(
    shard: &std::fs::DirEntry,
    from: Option<&str>,
    visit: &mut dyn FnMut(StoredMetadata) -> ControlFlow<()>,
) -> std::io::Result<ControlFlow<()>> {
    if !shard.file_type()?.is_dir() {
        return Ok(ControlFlow::Continue(()));
    }
    let mut files = Vec::new();
    let mut whole = Ok(ControlFlow::Continue(()));
    for file in std::fs::read_dir(shard.path())? {
        let path = match file {
            Ok(file) => file.path(),
            Err(error) => {
                whole = Err(error);
                break;
            }
        };
        let metadata = path.extension().and_then(|value| value.to_str()) == Some("json");
        let digest = path.file_stem().and_then(|value| value.to_str());
        if metadata && from.is_none_or(|from| digest.is_some_and(|digest| digest > from)) {
            files.push(path);
        }
    }
    files.sort_unstable();
    for path in files {
        match std::fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                serde_json::from_slice::<StoredMetadata>(&bytes).map_err(|error| error.to_string())
            }) {
            Ok(metadata) => {
                if visit(metadata).is_break() {
                    return Ok(ControlFlow::Break(()));
                }
            }
            // Removed since the directory was read.
            Err(_) if !path.exists() => {}
            Err(error) => {
                tracing::warn!(path = %path.display(), error = %error, "skipping corrupt local object metadata")
            }
        }
    }
    whole
}

/// Write a new file whose bytes are on the disk when this returns. A rename
/// can reach the disk before the bytes do, and would name an empty file.
async fn write_synced(path: &Path, bytes: Vec<u8>) -> std::io::Result<()> {
    use std::io::Write as _;
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::create(path)?;
        file.write_all(&bytes)?;
        file.sync_data()
    })
    .await?
}

/// Have the disk hold the names in `folder`. A rename is atomic, but it is
/// lost in a power cut until then.
#[cfg(unix)]
fn sync_folder(folder: &Path) -> std::io::Result<()> {
    /// From a filesystem that cannot do this for a folder (some network
    /// disks) and decides itself when.
    const CANNOT: [i32; 5] = [
        libc::EINVAL,
        libc::ENOSYS,
        libc::ENOTSUP,
        libc::ENOTTY,
        libc::EOPNOTSUPP,
    ];
    match std::fs::File::open(folder)?.sync_all() {
        Err(error)
            if error
                .raw_os_error()
                .is_some_and(|code| CANNOT.contains(&code)) =>
        {
            Ok(())
        }
        synced => synced,
    }
}

/// Only Unix opens a folder like a file.
#[cfg(not(unix))]
fn sync_folder(_: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Remove the staging files (`*.upload`) older than [`STALE_UPLOAD_AGE`]
/// under a bucket's objects directory, off the async threads.
fn sweep_stale_uploads(objects: PathBuf) {
    let sweep = move || {
        let removed = remove_stale_uploads(&objects, STALE_UPLOAD_AGE);
        if removed > 0 {
            tracing::info!(removed, path = %objects.display(), "removed stale local upload files");
        }
    };
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => {
            runtime.spawn_blocking(sweep);
        }
        Err(_) => sweep(),
    }
}

/// Remove the `*.upload` files under `objects/<shard>/` whose last write is
/// older than `age`; returns how many went.
fn remove_stale_uploads(objects: &Path, age: std::time::Duration) -> usize {
    let mut removed = 0;
    let Ok(shards) = std::fs::read_dir(objects) else {
        return 0;
    };
    for shard in shards.flatten() {
        if !shard.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(shard.path()) else {
            continue;
        };
        for file in files.flatten() {
            let stale = file.file_name().to_string_lossy().ends_with(TMP_SUFFIX)
                && file
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|elapsed| elapsed > age);
            // A staging file an upload still has open is locked: whatever
            // its age, it is in use (a stalled client, another process).
            if stale
                && std::fs::File::open(file.path()).is_ok_and(|open| open.try_lock().is_ok())
                && std::fs::remove_file(file.path()).is_ok()
            {
                removed += 1;
            }
        }
    }
    removed
}

fn encode_cursor(cursor: &(String, u8)) -> String {
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(cursor).expect("cursor serializes"))
}

fn decode_cursor(cursor: &str) -> Result<(String, u8), BackendError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| provider_error("invalid local list cursor"))?;
    serde_json::from_slice(&bytes).map_err(|_| provider_error("invalid local list cursor"))
}

fn reject_version(version_id: Option<&str>) -> Result<(), BackendError> {
    if version_id.is_some() {
        return Err(BackendError::Provider {
            inner_code: Some("LOCAL_VERSIONS_UNSUPPORTED".into()),
            message: "the native local backend does not support object versions".into(),
        });
    }
    Ok(())
}

fn normalize_public_url(input: &str) -> Result<String, BackendError> {
    let parsed = Url::parse(input)
        .map_err(|error| provider_error(format!("invalid local public_url `{input}`: {error}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(provider_error("local public_url must use http or https"));
    }
    Ok(input.trim_end_matches('/').to_string())
}

fn browser_address(addr: SocketAddr) -> SocketAddr {
    match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => {
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), addr.port())
        }
        IpAddr::V6(ip) if ip.is_unspecified() => {
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), addr.port())
        }
        _ => addr,
    }
}

fn random_event_id() -> String {
    format!("local-{:016x}", rand::random::<u64>())
}

fn provider_error(message: impl Into<String>) -> BackendError {
    BackendError::Provider {
        inner_code: Some("LOCAL_IO".into()),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::dispatcher::EventDispatcher;
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    struct RecordingDispatcher(StdMutex<Vec<ObjectEventNormalized>>);

    #[async_trait::async_trait]
    impl EventDispatcher for RecordingDispatcher {
        async fn dispatch(&self, event: ObjectEventNormalized) -> bool {
            self.0.lock().unwrap().push(event);
            true
        }
    }

    async fn backend(http: bool) -> (tempfile::TempDir, Arc<dyn Backend>, PreparedLocalService) {
        let temp = tempfile::tempdir().unwrap();
        let config = LocalProviderConfig {
            data_dir: temp.path().to_string_lossy().to_string(),
            http: http.then(|| crate::config::LocalHttpConfig {
                bind_address: "127.0.0.1:0".into(),
                public_url: None,
            }),
        };
        let prepared = prepare(Some(&config), Arc::new(RecordingDispatcher::default()))
            .await
            .unwrap();
        let backend = build(&prepared.context, "scratch".into(), "scratch".into()).unwrap();
        (temp, backend, prepared)
    }

    #[tokio::test]
    async fn head_rejects_checksum_mode_but_preserves_plain_metadata() {
        let (_temp, backend, _prepared) = backend(false).await;
        let put = backend
            .put(PutReq {
                key: "key".into(),
                body: b"hello".to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::from([("source".into(), "test".into())]),
                if_none_match: false,
            })
            .await
            .unwrap();
        let head = backend
            .head(HeadReq {
                key: "key".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(head.size, 5);
        assert_eq!(head.content_type, "text/plain");
        assert_eq!(head.etag, put.etag);
        assert_eq!(head.metadata.unwrap()["source"], "test");
        assert!(head.checksum_sha256.is_none() && head.checksum_type.is_none());
        for key in ["key", "missing"] {
            assert!(matches!(
                backend
                    .head(HeadReq {
                        key: key.into(),
                        checksum_mode: true,
                        ..Default::default()
                    })
                    .await,
                Err(BackendError::PresignUnsupported(_))
            ));
        }
    }

    /// A reading for the newest files says it could not see them all; a
    /// listing still answers what it can.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_that_cannot_be_read_fails_the_scan() {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, backend, prepared) = backend(false).await;
        for n in 0..20 {
            backend
                .put(PutReq {
                    key: format!("{n}.txt"),
                    body: b"x".to_vec(),
                    content_type: "text/plain".into(),
                    cache_control: None,
                    metadata: HashMap::new(),
                    if_none_match: false,
                })
                .await
                .unwrap();
        }
        let scan = async || {
            let mut seen = 0;
            let mut visit = |objects: Vec<ObjectSummary>| {
                seen += objects.len();
                ControlFlow::Continue(())
            };
            let done = backend.scan(None, &mut visit).await;
            (done, seen)
        };
        assert!(matches!(scan().await, (Ok(None), 20)));
        let objects = backend.directory().unwrap().join(OBJECTS_DIR);
        let shards = std::fs::read_dir(objects).unwrap().flatten();
        let shard = shards.map(|shard| shard.path()).find(|path| path.is_dir());
        let shard = shard.unwrap();
        let mode = |mode| {
            std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o000);
        // Root reads it all the same.
        let closed = std::fs::read_dir(&shard).is_err();
        let (done, _) = scan().await;
        let listed = backend
            .list(ListReq {
                limit: 100,
                prefix: String::new(),
                cursor: None,
                delimiter: None,
            })
            .await;
        mode(0o755);
        drop(prepared);
        if closed {
            assert!(
                matches!(done, Err(BackendError::Provider { .. })),
                "{done:?}"
            );
            let listed = listed.unwrap().objects.len();
            assert!((1..20).contains(&listed), "{listed}");
        }
    }

    #[tokio::test]
    async fn a_scan_goes_on_from_where_it_stopped() {
        let (_temp, backend, _prepared) = backend(false).await;
        for n in 0..1_200 {
            backend
                .put(PutReq {
                    key: format!("{n}.txt"),
                    body: b"x".to_vec(),
                    content_type: "text/plain".into(),
                    cache_control: None,
                    metadata: HashMap::new(),
                    if_none_match: false,
                })
                .await
                .unwrap();
        }
        let (mut from, mut seen, mut calls) = (None, Vec::new(), 0);
        loop {
            let mut visit = |objects: Vec<ObjectSummary>| {
                // Now and then it stops inside a batch.
                let some = objects
                    .len()
                    .min(if calls % 2 == 0 { 70 } else { usize::MAX });
                let whole = some == objects.len();
                let took = objects.into_iter().take(some).map(|object| object.key);
                seen.extend(took);
                ControlFlow::Break(seen.last().filter(|_| !whole).cloned())
            };
            from = backend.scan(from, &mut visit).await.unwrap();
            calls += 1;
            if from.is_none() {
                break;
            }
        }
        assert!(calls > 1);
        assert_eq!(seen.len(), 1_200);
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 1_200);
    }

    #[tokio::test]
    async fn round_trip_and_directory_listing() {
        let (_temp, backend, _prepared) = backend(false).await;
        backend
            .put(PutReq {
                key: "reports/2026/a.txt".into(),
                body: b"hello".to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap();
        let got = backend
            .get(GetReq {
                key: "reports/2026/a.txt".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(got.body, b"hello");
        let root = backend
            .list(ListReq {
                prefix: String::new(),
                delimiter: Some("/".into()),
                cursor: None,
                limit: 100,
            })
            .await
            .unwrap();
        assert_eq!(root.common_prefixes, vec!["reports/"]);
        let reports = backend
            .list(ListReq {
                prefix: "reports/2026/".into(),
                delimiter: Some("/".into()),
                cursor: None,
                limit: 100,
            })
            .await
            .unwrap();
        assert_eq!(reports.objects[0].key, "reports/2026/a.txt");
    }

    #[tokio::test]
    async fn signed_post_and_download_stream() {
        let (_temp, backend, mut prepared) = backend(true).await;
        let handle = start_http(&mut prepared).unwrap();
        let post = backend
            .presign_post(PresignPostReq {
                key: "large.bin".into(),
                content_type: "application/octet-stream".into(),
                expires_in_seconds: 60,
                max_size_bytes: None,
            })
            .await
            .unwrap();
        let form = reqwest::multipart::Form::new()
            .text("key", post.fields["key"].clone())
            .text("Content-Type", post.fields["Content-Type"].clone())
            .part(
                "file",
                reqwest::multipart::Part::bytes(b"streamed".to_vec())
                    .mime_str("application/octet-stream")
                    .unwrap(),
            );
        let upload = reqwest::Client::new()
            .post(post.url)
            .header(header::ORIGIN, "http://127.0.0.1:3113")
            .multipart(form)
            .send()
            .await
            .unwrap();
        assert_eq!(upload.status(), StatusCode::CREATED);
        assert_eq!(
            upload
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|value| value.to_str().ok()),
            Some("*")
        );

        let download = backend
            .presign(PresignReq {
                key: "large.bin".into(),
                method: PresignMethod::Get,
                content_type: None,
                expires_in_seconds: 60,
                response_content_disposition: None,
                response_content_type: None,
                if_none_match: false,
            })
            .await
            .unwrap();
        let bytes = reqwest::get(download.url)
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(&bytes[..], b"streamed");
        handle.shutdown();
    }

    #[test]
    fn range_headers_parse_with_their_edge_cases() {
        use RangeRequest::*;
        assert_eq!(
            parse_range_header("bytes=0-9", 100),
            Partial { start: 0, end: 9 }
        );
        assert_eq!(
            parse_range_header("bytes=90-", 100),
            Partial { start: 90, end: 99 }
        );
        assert_eq!(
            parse_range_header("bytes=-10", 100),
            Partial { start: 90, end: 99 }
        );
        assert_eq!(
            parse_range_header("bytes=-1000", 100),
            Partial { start: 0, end: 99 }
        );
        assert_eq!(
            parse_range_header("bytes=50-1000", 100),
            Partial { start: 50, end: 99 }
        );
        assert_eq!(
            parse_range_header("bytes=99-99", 100),
            Partial { start: 99, end: 99 }
        );
        assert_eq!(
            parse_range_header(" Bytes = 1 - 2 ", 100),
            Partial { start: 1, end: 2 }
        );
        // Unsatisfiable: the empty suffix, a start at or past the end, any
        // range of an empty object.
        assert_eq!(parse_range_header("bytes=-0", 100), Unsatisfiable);
        assert_eq!(parse_range_header("bytes=100-", 100), Unsatisfiable);
        assert_eq!(parse_range_header("bytes=100-200", 100), Unsatisfiable);
        assert_eq!(parse_range_header("bytes=0-", 0), Unsatisfiable);
        assert_eq!(parse_range_header("bytes=-5", 0), Unsatisfiable);
        // Ignored (the whole object): several ranges, another unit, junk,
        // an end before the start.
        assert_eq!(parse_range_header("bytes=0-1,5-6", 100), Full);
        assert_eq!(parse_range_header("items=0-1", 100), Full);
        assert_eq!(parse_range_header("bytes=a-b", 100), Full);
        assert_eq!(parse_range_header("bytes=5-2", 100), Full);
        assert_eq!(parse_range_header("bytes=-", 100), Full);
        assert_eq!(parse_range_header("bytes=+1-2", 100), Full);
        assert_eq!(parse_range_header("bytes", 100), Full);
        assert_eq!(
            parse_range_header("bytes=99999999999999999999-", 100),
            Full,
            "an unparseable number is junk"
        );
    }

    #[tokio::test]
    async fn copies_between_local_buckets_keeping_or_replacing_headers() {
        let (_temp, staging, prepared) = backend(false).await;
        let cdn = build(&prepared.context, "cdn".into(), "cdn".into()).unwrap();
        let body: Vec<u8> = (0..3 * 1024 * 1024 + 7).map(|i| (i % 251) as u8).collect();
        staging
            .put(PutReq {
                key: "staging/1/app.dmg".into(),
                body: body.clone(),
                content_type: "application/octet-stream".into(),
                cache_control: Some("no-store".into()),
                metadata: HashMap::from([("sha".to_string(), "1".to_string())]),
                if_none_match: false,
            })
            .await
            .unwrap();

        let kept = cdn
            .copy_from(
                staging.as_ref(),
                &CopyReq {
                    source_key: "staging/1/app.dmg".into(),
                    key: "kept.dmg".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .expect("local buckets copy server-side");
        assert_eq!(kept.size, body.len() as u64);
        let read = cdn
            .get(GetReq {
                key: "kept.dmg".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(read.body, body);
        assert_eq!(read.etag, kept.etag);
        assert_eq!(read.content_type, "application/octet-stream");
        let head = cdn
            .head(HeadReq {
                key: "kept.dmg".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(head.metadata.unwrap().get("sha").unwrap(), "1");

        cdn.copy_from(
            staging.as_ref(),
            &CopyReq {
                source_key: "staging/1/app.dmg".into(),
                key: "workers/app/1/app.dmg".into(),
                content_type: Some("application/x-apple-diskimage".into()),
                cache_control: Some("public, max-age=31536000, immutable".into()),
                metadata: None,
                if_none_match: false,
            },
        )
        .await
        .unwrap()
        .unwrap();
        let head = cdn
            .head(HeadReq {
                key: "workers/app/1/app.dmg".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(head.content_type, "application/x-apple-diskimage");
        assert_eq!(head.size, body.len() as u64);
        assert_eq!(head.metadata.unwrap().get("sha").unwrap(), "1");

        // The source stays; a missing one is NotFound and writes nothing.
        assert!(
            staging
                .head(HeadReq {
                    key: "staging/1/app.dmg".into(),
                    ..Default::default()
                })
                .await
                .is_ok()
        );
        let missing = cdn
            .copy_from(
                staging.as_ref(),
                &CopyReq {
                    source_key: "gone".into(),
                    key: "never".into(),
                    ..Default::default()
                },
            )
            .await;
        assert!(matches!(missing, Err(BackendError::NotFound)));
        assert!(matches!(
            cdn.head(HeadReq {
                key: "never".into(),
                ..Default::default()
            })
            .await,
            Err(BackendError::NotFound)
        ));
    }

    #[tokio::test]
    async fn a_local_bucket_does_not_copy_from_another_provider() {
        let (_temp, local, _prepared) = backend(false).await;
        let other = crate::backend::mock::MockBackend::default();
        let copied = local
            .copy_from(
                &other,
                &CopyReq {
                    source_key: "a".into(),
                    key: "b".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(copied.is_none());
    }

    /// A folder that lets nobody list it takes new names and cannot be
    /// synced. So these calls come as far as the sync, which a test cannot
    /// see otherwise: they answer with an error, and nothing that a power cut
    /// may bring back has lost its bytes yet.
    #[cfg(unix)]
    #[tokio::test]
    async fn nothing_is_confirmed_or_replaced_before_the_folder_is_synced() {
        use std::os::unix::fs::PermissionsExt;
        let (temp, backend, _prepared) = backend(false).await;
        let store = &backend
            .as_any()
            .downcast_ref::<LocalBackend>()
            .unwrap()
            .store;
        let mode = |folder: &Path, mode| {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let data = || files_ending(temp.path(), ".data");
        let put = async |key: &str, body: &[u8]| {
            let req = PutReq {
                key: key.into(),
                body: body.to_vec(),
                content_type: "text/plain".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            };
            backend.put(req).await
        };
        let delete = async || {
            let req = DeleteReq {
                key: "a".into(),
                version_id: None,
            };
            backend.delete(req).await
        };
        put("a", b"first").await.unwrap();
        let first = data();
        let shard = store.metadata_path("a").parent().unwrap().to_path_buf();
        mode(&shard, 0o300);
        // Root lists it all the same.
        if std::fs::read_dir(&shard).is_ok() {
            mode(&shard, 0o755);
            return;
        }

        let replaced = put("a", b"second").await;
        mode(&shard, 0o755);
        assert!(replaced.is_err());
        assert_eq!(data().len(), 2);
        assert!(data().contains(&first[0]), "the replaced version is gone");

        mode(&shard, 0o300);
        // Nor is it confirmed the second time, when it is gone already.
        let deleted = [delete().await, delete().await];
        mode(&shard, 0o755);
        assert!(deleted.iter().all(Result::is_err), "{deleted:?}");
        assert_eq!(data().len(), 2, "the deleted object's bytes are gone");
        assert!(!delete().await.unwrap().deleted);

        // A new shard's own name is in the folder above.
        let objects = shard.parent().unwrap();
        let new = (0..).map(|n| format!("new-{n}"));
        let mut new = new.filter(|key| !store.metadata_path(key).parent().unwrap().exists());
        let key = new.next().unwrap();
        mode(objects, 0o300);
        let first_there = put(&key, b"x").await;
        mode(objects, 0o755);
        assert!(first_there.is_err());
        put(&key, b"x").await.unwrap();

        // A move keeps its source until the new name is there.
        let target = new.next().unwrap();
        let folder = store.metadata_path(&target).parent().unwrap().to_path_buf();
        std::fs::create_dir(&folder).unwrap();
        mode(&folder, 0o300);
        let moved = backend
            .move_object(&MoveReq {
                source_key: key.clone(),
                key: target,
                if_none_match: false,
            })
            .await;
        mode(&folder, 0o755);
        assert!(moved.is_err());
        assert_eq!(body_of(&backend, &key).await.unwrap(), b"x");
    }

    async fn put_text(backend: &Arc<dyn Backend>, key: &str, body: &[u8]) {
        backend
            .put(PutReq {
                key: key.into(),
                body: body.to_vec(),
                content_type: "video/mp4".into(),
                cache_control: None,
                metadata: HashMap::new(),
                if_none_match: false,
            })
            .await
            .unwrap();
    }

    async fn download_url(backend: &Arc<dyn Backend>, key: &str) -> String {
        backend
            .presign(PresignReq {
                key: key.into(),
                method: PresignMethod::Get,
                content_type: None,
                expires_in_seconds: 60,
                response_content_disposition: Some("attachment; filename=\"v.mp4\"".into()),
                response_content_type: None,
                if_none_match: false,
            })
            .await
            .unwrap()
            .url
    }

    #[tokio::test]
    async fn signed_downloads_serve_ranges_and_head() {
        let (_temp, backend, mut prepared) = backend(true).await;
        let handle = start_http(&mut prepared).unwrap();
        put_text(&backend, "v.mp4", b"0123456789").await;
        let url = download_url(&backend, "v.mp4").await;
        let client = reqwest::Client::new();

        let full = client.get(&url).send().await.unwrap();
        assert_eq!(full.status(), StatusCode::OK);
        assert_eq!(full.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(&full.bytes().await.unwrap()[..], b"0123456789");

        let part = client
            .get(&url)
            .header(header::RANGE, "bytes=2-5")
            .send()
            .await
            .unwrap();
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.headers()[header::CONTENT_RANGE], "bytes 2-5/10");
        assert_eq!(part.headers()[header::CONTENT_LENGTH], "4");
        assert_eq!(
            part.headers()[header::CONTENT_DISPOSITION],
            "attachment; filename=\"v.mp4\""
        );
        assert_eq!(&part.bytes().await.unwrap()[..], b"2345");

        let tail = client
            .get(&url)
            .header(header::RANGE, "bytes=-3")
            .send()
            .await
            .unwrap();
        assert_eq!(tail.headers()[header::CONTENT_RANGE], "bytes 7-9/10");
        assert_eq!(&tail.bytes().await.unwrap()[..], b"789");

        let open = client
            .get(&url)
            .header(header::RANGE, "bytes=8-")
            .send()
            .await
            .unwrap();
        assert_eq!(&open.bytes().await.unwrap()[..], b"89");

        let past = client
            .get(&url)
            .header(header::RANGE, "bytes=10-")
            .send()
            .await
            .unwrap();
        assert_eq!(past.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(past.headers()[header::CONTENT_RANGE], "bytes */10");

        let multi = client
            .get(&url)
            .header(header::RANGE, "bytes=0-1,4-5")
            .send()
            .await
            .unwrap();
        assert_eq!(
            multi.status(),
            StatusCode::OK,
            "several ranges get the whole object"
        );
        assert_eq!(multi.bytes().await.unwrap().len(), 10);

        // If-Range with another version's ETag: the whole (current) object.
        let stale = client
            .get(&url)
            .header(header::RANGE, "bytes=0-1")
            .header(header::IF_RANGE, "\"not-this-version\"")
            .send()
            .await
            .unwrap();
        assert_eq!(stale.status(), StatusCode::OK);
        let etag = stale.headers()[header::ETAG].to_str().unwrap().to_string();
        let fresh = client
            .get(&url)
            .header(header::RANGE, "bytes=0-1")
            .header(header::IF_RANGE, etag)
            .send()
            .await
            .unwrap();
        assert_eq!(fresh.status(), StatusCode::PARTIAL_CONTENT);

        let head = client.head(&url).send().await.unwrap();
        assert_eq!(head.status(), StatusCode::OK);
        assert_eq!(head.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(head.headers()[header::CONTENT_SECURITY_POLICY], "sandbox");
        assert_eq!(head.headers()[header::CONTENT_LENGTH], "10");
        assert_eq!(head.headers()[header::ACCEPT_RANGES], "bytes");
        assert!(head.bytes().await.unwrap().is_empty());
        let head_part = client
            .head(&url)
            .header(header::RANGE, "bytes=0-0")
            .send()
            .await
            .unwrap();
        assert_eq!(head_part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(head_part.headers()[header::CONTENT_RANGE], "bytes 0-0/10");

        // An empty object: whole reads work, every range is unsatisfiable.
        put_text(&backend, "empty", b"").await;
        let url = download_url(&backend, "empty").await;
        let whole = client.get(&url).send().await.unwrap();
        assert_eq!(whole.status(), StatusCode::OK);
        let ranged = client
            .get(&url)
            .header(header::RANGE, "bytes=0-")
            .send()
            .await
            .unwrap();
        assert_eq!(ranged.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(ranged.headers()[header::CONTENT_RANGE], "bytes */0");

        // A CORS preflight may ask for Range.
        let preflight = client
            .request(Method::OPTIONS, &url)
            .header(header::ORIGIN, "http://127.0.0.1:3113")
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
            .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "range")
            .send()
            .await
            .unwrap();
        assert!(preflight.status().is_success());
        handle.shutdown();
    }

    #[tokio::test]
    async fn ranged_gets_seek_and_respect_bounds() {
        let (_temp, backend, _prepared) = backend(false).await;
        put_text(&backend, "k", b"0123456789").await;
        let read = |offset: u64, length: Option<u64>, cap: Option<u64>| {
            let backend = backend.clone();
            async move {
                backend
                    .get(GetReq {
                        key: "k".into(),
                        version_id: None,
                        max_inline_bytes: cap,
                        range: Some(ByteRange { offset, length }),
                    })
                    .await
            }
        };
        let got = read(3, Some(4), None).await.unwrap();
        assert_eq!(
            (got.body.as_slice(), got.offset, got.size),
            (&b"3456"[..], 3, 10)
        );
        assert_eq!(read(8, Some(50), None).await.unwrap().body, b"89");
        assert_eq!(read(6, None, None).await.unwrap().body, b"6789");
        assert!(read(10, None, None).await.unwrap().body.is_empty());
        assert!(read(4, Some(0), None).await.unwrap().body.is_empty());
        assert!(matches!(
            read(11, None, None).await,
            Err(BackendError::InvalidRange {
                offset: 11,
                size: 10
            })
        ));
        // The cap is on the bytes returned.
        assert_eq!(read(0, Some(4), Some(4)).await.unwrap().body, b"0123");
        assert!(matches!(
            read(0, None, Some(4)).await,
            Err(BackendError::ObjectTooLarge {
                actual_size: 10,
                cap: 4
            })
        ));
    }

    #[tokio::test]
    async fn signed_post_enforces_streaming_size_cap_without_committing() {
        let (_temp, backend, mut prepared) = backend(true).await;
        let handle = start_http(&mut prepared).unwrap();
        let post = backend
            .presign_post(PresignPostReq {
                key: "limited.bin".into(),
                content_type: "application/octet-stream".into(),
                expires_in_seconds: 60,
                max_size_bytes: Some(4),
            })
            .await
            .unwrap();
        let form = reqwest::multipart::Form::new()
            .text("key", post.fields["key"].clone())
            .text("Content-Type", post.fields["Content-Type"].clone())
            .part(
                "file",
                reqwest::multipart::Part::bytes(b"too large".to_vec())
                    .mime_str("application/octet-stream")
                    .unwrap(),
            );
        let upload = reqwest::Client::new()
            .post(post.url)
            .multipart(form)
            .send()
            .await
            .unwrap();
        assert_eq!(upload.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert!(matches!(
            backend
                .head(HeadReq {
                    key: "limited.bin".into(),
                    version_id: None,
                    checksum_mode: false,
                })
                .await,
            Err(BackendError::NotFound)
        ));
        handle.shutdown();
    }

    #[tokio::test]
    async fn runtime_keeps_socket_for_same_bind_and_updates_public_url() {
        let first_dir = tempfile::tempdir().unwrap();
        let second_dir = tempfile::tempdir().unwrap();
        let gate = Arc::new(RwLock::new(()));
        let runtime = LocalRuntime::new(Arc::new(RecordingDispatcher::default()), gate.clone());
        let first = LocalProviderConfig {
            data_dir: first_dir.path().to_string_lossy().to_string(),
            http: Some(crate::config::LocalHttpConfig {
                bind_address: "127.0.0.1:0".into(),
                public_url: None,
            }),
        };
        let prepared = runtime.prepare_update(Some(&first), true).await.unwrap();
        let backend = build(
            prepared.context().unwrap(),
            "scratch".into(),
            "scratch".into(),
        )
        .unwrap();
        {
            let _publish = gate.write().await;
            runtime.commit(prepared).await;
        }
        let first_addr = runtime.current_addr().await.unwrap();
        let first_url = backend
            .presign(PresignReq {
                key: "first.txt".into(),
                method: PresignMethod::Get,
                content_type: None,
                expires_in_seconds: 60,
                response_content_disposition: None,
                response_content_type: None,
                if_none_match: false,
            })
            .await
            .unwrap()
            .url;
        assert!(first_url.starts_with(&format!("http://{first_addr}/")));

        let second = LocalProviderConfig {
            data_dir: second_dir.path().to_string_lossy().to_string(),
            http: Some(crate::config::LocalHttpConfig {
                bind_address: "127.0.0.1:0".into(),
                public_url: Some("http://storage.vpn.test:49200".into()),
            }),
        };
        let prepared = runtime.prepare_update(Some(&second), true).await.unwrap();
        let backend = build(
            prepared.context().unwrap(),
            "scratch".into(),
            "scratch".into(),
        )
        .unwrap();
        assert!(prepared.keep_listener);
        {
            let _publish = gate.write().await;
            runtime.commit(prepared).await;
        }
        assert_eq!(runtime.current_addr().await, Some(first_addr));
        let second_url = backend
            .presign(PresignReq {
                key: "second.txt".into(),
                method: PresignMethod::Get,
                content_type: None,
                expires_in_seconds: 60,
                response_content_disposition: None,
                response_content_type: None,
                if_none_match: false,
            })
            .await
            .unwrap()
            .url;
        assert!(second_url.starts_with("http://storage.vpn.test:49200/"));
        runtime.shutdown().await;
    }

    #[tokio::test]
    async fn failed_rebind_keeps_the_running_listener() {
        let data_dir = tempfile::tempdir().unwrap();
        let gate = Arc::new(RwLock::new(()));
        let runtime = LocalRuntime::new(Arc::new(RecordingDispatcher::default()), gate.clone());
        let initial = LocalProviderConfig {
            data_dir: data_dir.path().to_string_lossy().to_string(),
            http: Some(crate::config::LocalHttpConfig {
                bind_address: "127.0.0.1:0".into(),
                public_url: None,
            }),
        };
        let prepared = runtime.prepare_update(Some(&initial), true).await.unwrap();
        build(
            prepared.context().unwrap(),
            "scratch".into(),
            "scratch".into(),
        )
        .unwrap();
        {
            let _publish = gate.write().await;
            runtime.commit(prepared).await;
        }
        let running_addr = runtime.current_addr().await.unwrap();

        let occupied = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let occupied_addr = occupied.local_addr().unwrap();
        let rejected = LocalProviderConfig {
            data_dir: data_dir.path().to_string_lossy().to_string(),
            http: Some(crate::config::LocalHttpConfig {
                bind_address: occupied_addr.to_string(),
                public_url: None,
            }),
        };
        assert!(runtime.prepare_update(Some(&rejected), true).await.is_err());
        assert_eq!(runtime.current_addr().await, Some(running_addr));
        runtime.shutdown().await;
    }

    /// Every file under `root` whose name ends with `suffix`.
    fn files_ending(root: &Path, suffix: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.to_string_lossy().ends_with(suffix) {
                    found.push(path);
                }
            }
        }
        found
    }

    fn put_req(key: &str, body: &[u8], if_none_match: bool) -> PutReq {
        PutReq {
            key: key.into(),
            body: body.to_vec(),
            content_type: "text/plain".into(),
            cache_control: None,
            metadata: HashMap::new(),
            if_none_match,
        }
    }

    async fn body_of(backend: &Arc<dyn Backend>, key: &str) -> Result<Vec<u8>, BackendError> {
        backend
            .get(GetReq {
                key: key.into(),
                ..Default::default()
            })
            .await
            .map(|got| got.body)
    }

    #[tokio::test]
    async fn conditional_writes_refuse_a_taken_key_and_leave_nothing_behind() {
        let (temp, backend, _prepared) = backend(false).await;
        backend.put(put_req("a.txt", b"first", true)).await.unwrap();
        assert!(matches!(
            backend.put(put_req("a.txt", b"second", true)).await,
            Err(BackendError::AlreadyExists)
        ));
        assert_eq!(body_of(&backend, "a.txt").await.unwrap(), b"first");
        backend
            .put(put_req("b.txt", b"other", false))
            .await
            .unwrap();
        let copy = CopyReq {
            source_key: "b.txt".into(),
            key: "a.txt".into(),
            if_none_match: true,
            ..Default::default()
        };
        assert!(matches!(
            backend.copy_from(backend.as_ref(), &copy).await,
            Err(BackendError::AlreadyExists)
        ));
        assert_eq!(body_of(&backend, "a.txt").await.unwrap(), b"first");
        assert!(files_ending(temp.path(), TMP_SUFFIX).is_empty());
        assert_eq!(files_ending(temp.path(), ".data").len(), 2);
    }

    #[tokio::test]
    async fn a_move_renames_without_copying_the_bytes() {
        let (temp, backend, _prepared) = backend(false).await;
        backend
            .put(put_req("a.txt", b"moved", false))
            .await
            .unwrap();
        backend
            .put(put_req("taken.txt", b"keep", false))
            .await
            .unwrap();
        let refused = backend
            .move_object(&MoveReq {
                source_key: "a.txt".into(),
                key: "taken.txt".into(),
                if_none_match: true,
            })
            .await;
        assert!(matches!(refused, Err(BackendError::AlreadyExists)));
        assert_eq!(body_of(&backend, "a.txt").await.unwrap(), b"moved");
        assert_eq!(body_of(&backend, "taken.txt").await.unwrap(), b"keep");

        let moved = backend
            .move_object(&MoveReq {
                source_key: "a.txt".into(),
                key: "dir/b.txt".into(),
                if_none_match: true,
            })
            .await
            .unwrap()
            .expect("a local bucket moves server-side");
        assert!(moved.source.deleted);
        assert_eq!(moved.source.check, crate::backend::SourceCheck::Conditional);
        assert_eq!(moved.size, 5);
        assert_eq!(body_of(&backend, "dir/b.txt").await.unwrap(), b"moved");
        assert!(matches!(
            body_of(&backend, "a.txt").await,
            Err(BackendError::NotFound)
        ));
        // Onto a taken key without the condition: replaced, its old bytes
        // removed.
        backend
            .move_object(&MoveReq {
                source_key: "dir/b.txt".into(),
                key: "taken.txt".into(),
                if_none_match: false,
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(body_of(&backend, "taken.txt").await.unwrap(), b"moved");
        assert_eq!(files_ending(temp.path(), ".data").len(), 1);
        assert_eq!(files_ending(temp.path(), ".json").len(), 1);
        assert!(files_ending(temp.path(), TMP_SUFFIX).is_empty());
        assert!(matches!(
            backend
                .move_object(&MoveReq {
                    source_key: "missing".into(),
                    key: "x".into(),
                    if_none_match: false,
                })
                .await,
            Err(BackendError::NotFound)
        ));
    }

    #[tokio::test]
    async fn a_relay_upload_is_invisible_until_it_finishes() {
        let (temp, backend, _prepared) = backend(false).await;
        let mut upload = backend
            .begin_relay_upload(RelayUploadReq {
                key: "big.bin".into(),
                content_type: "application/octet-stream".into(),
                size: 6,
                if_none_match: true,
            })
            .await
            .unwrap();
        upload.write(b"abc").await.unwrap();
        upload.write(b"def").await.unwrap();
        assert!(matches!(
            body_of(&backend, "big.bin").await,
            Err(BackendError::NotFound)
        ));
        let done = upload.finish().await.unwrap();
        assert_eq!(done.size, 6);
        assert_eq!(body_of(&backend, "big.bin").await.unwrap(), b"abcdef");

        let mut taken = backend
            .begin_relay_upload(RelayUploadReq {
                key: "big.bin".into(),
                content_type: "application/octet-stream".into(),
                size: 1,
                if_none_match: true,
            })
            .await
            .unwrap();
        taken.write(b"x").await.unwrap();
        assert!(matches!(
            taken.finish().await,
            Err(BackendError::AlreadyExists)
        ));
        let mut aborted = backend
            .begin_relay_upload(RelayUploadReq {
                key: "gone.bin".into(),
                content_type: "application/octet-stream".into(),
                size: 3,
                if_none_match: false,
            })
            .await
            .unwrap();
        aborted.write(b"abc").await.unwrap();
        let staged = files_ending(temp.path(), TMP_SUFFIX);
        assert_eq!(staged.len(), 1);
        // Something that `remove_file` cannot remove, whoever runs the test.
        std::fs::remove_file(&staged[0]).unwrap();
        std::fs::create_dir(&staged[0]).unwrap();
        for _ in 0..2 {
            let error = aborted.abort().await.unwrap_err();
            assert!(error.to_string().contains("staging file"), "{error}");
        }
        std::fs::remove_dir(&staged[0]).unwrap();
        std::fs::write(&staged[0], b"abc").unwrap();
        aborted.abort().await.unwrap();
        assert!(files_ending(temp.path(), TMP_SUFFIX).is_empty());
        assert_eq!(body_of(&backend, "big.bin").await.unwrap(), b"abcdef");
    }

    #[tokio::test]
    async fn a_put_dropped_mid_body_leaves_no_staging_file() {
        use tokio::io::AsyncWriteExt;
        let (temp, backend, mut prepared) = backend(true).await;
        let handle = start_http(&mut prepared).unwrap();
        let signed = backend
            .presign(PresignReq {
                key: "cancelled.bin".into(),
                method: PresignMethod::Put,
                content_type: Some("application/octet-stream".into()),
                expires_in_seconds: 60,
                response_content_disposition: None,
                response_content_type: None,
                if_none_match: false,
            })
            .await
            .unwrap();
        let url = Url::parse(&signed.url).unwrap();
        let target = format!("{}?{}", url.path(), url.query().unwrap());
        let mut stream = tokio::net::TcpStream::connect(handle.addr).await.unwrap();
        let head = format!(
            "PUT {target} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: 1048576\r\n\r\n",
            handle.addr
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(&[7_u8; 64 * 1024]).await.unwrap();
        stream.flush().await.unwrap();
        // The bytes reach the staging file, then the client goes away.
        let mut staged = false;
        for _ in 0..100 {
            if !files_ending(temp.path(), TMP_SUFFIX).is_empty() {
                staged = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(staged, "the upload never started");
        drop(stream);
        let mut left = files_ending(temp.path(), TMP_SUFFIX);
        for _ in 0..100 {
            if left.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            left = files_ending(temp.path(), TMP_SUFFIX);
        }
        assert!(left.is_empty(), "{left:?}");
        assert!(matches!(
            body_of(&backend, "cancelled.bin").await,
            Err(BackendError::NotFound)
        ));
        handle.shutdown();
    }

    /// The listener drops a request's future when its client goes away
    /// (cancelled, timed out) while the upload is still running.
    #[tokio::test]
    async fn an_upload_dropped_mid_way_leaves_no_staging_file() {
        let (temp, backend, _prepared) = backend(false).await;
        let local = backend.as_any().downcast_ref::<LocalBackend>().unwrap();
        let body =
            futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(b"abc"))])
                .chain(futures_util::stream::pending());
        let upload = local.stream_into_pending(body, "k".into(), "text/plain".into(), None, false);
        let dropped = tokio::time::timeout(std::time::Duration::from_millis(200), upload).await;
        assert!(dropped.is_err(), "the body never ends");
        assert!(files_ending(temp.path(), TMP_SUFFIX).is_empty());
    }

    #[tokio::test]
    async fn a_create_only_signed_put_answers_412_on_a_taken_key() {
        let (_temp, backend, mut prepared) = backend(true).await;
        let handle = start_http(&mut prepared).unwrap();
        let signed = backend
            .presign(PresignReq {
                key: "once.txt".into(),
                method: PresignMethod::Put,
                content_type: Some("text/plain".into()),
                expires_in_seconds: 60,
                response_content_disposition: None,
                response_content_type: None,
                if_none_match: true,
            })
            .await
            .unwrap();
        assert_eq!(
            signed.headers,
            HashMap::from([("Content-Type".to_string(), "text/plain".to_string())])
        );
        let client = reqwest::Client::new();
        let send = |body: &'static str| {
            let mut request = client.put(&signed.url).body(body);
            for (name, value) in &signed.headers {
                request = request.header(name, value);
            }
            request.send()
        };
        assert_eq!(send("first").await.unwrap().status(), StatusCode::CREATED);
        assert_eq!(
            send("second").await.unwrap().status(),
            StatusCode::PRECONDITION_FAILED
        );
        assert_eq!(body_of(&backend, "once.txt").await.unwrap(), b"first");
        handle.shutdown();
    }

    #[test]
    fn stale_staging_files_are_removed_and_fresh_ones_kept() {
        let temp = tempfile::tempdir().unwrap();
        let shard = temp.path().join("ab");
        std::fs::create_dir_all(&shard).unwrap();
        let stale = shard.join(format!("abc-1.data-{TMP_SUFFIX}"));
        let fresh = shard.join(format!("abc-2.data-{TMP_SUFFIX}"));
        let data = shard.join("abc-3.data");
        for path in [&stale, &fresh, &data] {
            std::fs::write(path, b"x").unwrap();
        }
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 60 * 60);
        for path in [&stale, &data] {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        assert_eq!(remove_stale_uploads(temp.path(), STALE_UPLOAD_AGE), 1);
        assert!(!stale.exists() && fresh.exists() && data.exists());
    }

    #[test]
    fn a_staging_file_an_upload_holds_open_is_never_swept() {
        let temp = tempfile::tempdir().unwrap();
        let shard = temp.path().join("ab");
        std::fs::create_dir_all(&shard).unwrap();
        let held = shard.join(format!("abc-1.data-{TMP_SUFFIX}"));
        let left = shard.join(format!("abc-2.data-{TMP_SUFFIX}"));
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 60 * 60);
        for path in [&held, &left] {
            std::fs::write(path, b"x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        // A stalled upload (or another process) still has it open, locked.
        let open = std::fs::File::options().write(true).open(&held).unwrap();
        open.try_lock().unwrap();
        assert_eq!(remove_stale_uploads(temp.path(), STALE_UPLOAD_AGE), 1);
        assert!(held.exists() && !left.exists());
        drop(open);
        assert_eq!(remove_stale_uploads(temp.path(), STALE_UPLOAD_AGE), 1);
        assert!(!held.exists());
    }

    #[tokio::test]
    async fn a_url_signed_before_the_bucket_became_read_only_is_refused() {
        let (_temp, backend, mut prepared) = backend(true).await;
        let handle = start_http(&mut prepared).unwrap();
        let signed = backend
            .presign(PresignReq {
                key: "late.txt".into(),
                method: PresignMethod::Put,
                content_type: Some("text/plain".into()),
                expires_in_seconds: 60,
                response_content_disposition: None,
                response_content_type: None,
                if_none_match: false,
            })
            .await
            .unwrap();
        // The configuration marks the bucket read-only after the URL went out.
        build_bucket(
            &prepared.context,
            "scratch".into(),
            "scratch".into(),
            Some(true),
        )
        .unwrap();
        prepared.context.publish_read_only().await;
        let sent = reqwest::Client::new()
            .put(&signed.url)
            .header("Content-Type", "text/plain")
            .body("late")
            .send()
            .await
            .unwrap();
        assert_eq!(sent.status(), StatusCode::FORBIDDEN);
        assert!(matches!(
            body_of(&backend, "late.txt").await,
            Err(BackendError::NotFound)
        ));
        // RPC writes, moves and deletes are refused under the lock too.
        assert!(matches!(
            backend.put(put_req("rpc.txt", b"x", false)).await,
            Err(BackendError::ReadOnly)
        ));
        handle.shutdown();
    }

    #[tokio::test]
    async fn an_upload_running_when_the_bucket_becomes_read_only_is_not_committed() {
        let (_temp, backend, prepared) = backend(false).await;
        let mut upload = backend
            .begin_relay_upload(RelayUploadReq {
                key: "running.bin".into(),
                content_type: "application/octet-stream".into(),
                size: 4,
                if_none_match: false,
            })
            .await
            .unwrap();
        upload.write(b"data").await.unwrap();
        build_bucket(
            &prepared.context,
            "scratch".into(),
            "scratch".into(),
            Some(true),
        )
        .unwrap();
        prepared.context.publish_read_only().await;
        assert!(matches!(upload.finish().await, Err(BackendError::ReadOnly)));
        upload.abort().await.unwrap();
        assert!(files_ending(_temp.path(), TMP_SUFFIX).is_empty());
    }

    #[tokio::test]
    async fn two_names_on_one_directory_share_the_commit_lock() {
        let (_temp, first, prepared) = backend(false).await;
        let second = build(&prepared.context, "alias".into(), "scratch".into()).unwrap();
        for round in 0..20 {
            let key = format!("race-{round}.txt");
            let (a, b) = tokio::join!(
                first.put(put_req(&key, b"first", true)),
                second.put(put_req(&key, b"second", true)),
            );
            assert!(
                a.is_ok() != b.is_ok(),
                "round {round}: exactly one create-only write wins"
            );
            let lost = if a.is_ok() { b } else { a };
            assert!(matches!(lost, Err(BackendError::AlreadyExists)));
        }
    }

    #[tokio::test]
    async fn a_read_only_flag_waits_for_its_configuration_to_be_published() {
        let temp = tempfile::tempdir().unwrap();
        let config = LocalProviderConfig {
            data_dir: temp.path().to_string_lossy().into_owned(),
            http: Some(LocalHttpConfig {
                bind_address: "127.0.0.1:0".into(),
                public_url: None,
            }),
        };
        let runtime = LocalRuntime::new(Arc::new(RecordingDispatcher::default()), Arc::default());
        let generation = |read_only: bool| {
            let (runtime, config) = (&runtime, &config);
            async move {
                let prepared = runtime.prepare_update(Some(config), true).await.unwrap();
                let backend = build_bucket(
                    prepared.context().unwrap(),
                    "scratch".into(),
                    "scratch".into(),
                    Some(read_only),
                )
                .unwrap();
                (prepared, backend)
            }
        };
        let (first, live) = generation(false).await;
        runtime.commit(first).await;
        // Prepared and given up: the live configuration still takes writes.
        let (rejected, _) = generation(true).await;
        drop(rejected);
        live.put(put_req("a", b"x", false)).await.unwrap();
        // Prepared, then published: no write after that, through either.
        let (second, replacement) = generation(true).await;
        live.put(put_req("b", b"x", false)).await.unwrap();
        runtime.commit(second).await;
        for backend in [&live, &replacement] {
            let refused = backend.put(put_req("c", b"x", false)).await;
            assert!(matches!(refused, Err(BackendError::ReadOnly)));
        }
        // And writable again only once that is published too.
        let (third, _) = generation(false).await;
        assert!(replacement.put(put_req("c", b"x", false)).await.is_err());
        runtime.commit(third).await;
        replacement.put(put_req("c", b"x", false)).await.unwrap();
        runtime.shutdown().await;
    }

    #[tokio::test]
    async fn a_probe_never_changes_a_directory_s_read_only_flag() {
        let (_temp, backend, prepared) = backend(false).await;
        build_bucket(
            &prepared.context,
            "scratch".into(),
            "scratch".into(),
            Some(true),
        )
        .unwrap();
        prepared.context.publish_read_only().await;
        build_bucket(&prepared.context, "probe".into(), "scratch".into(), None).unwrap();
        assert!(matches!(
            backend.put(put_req("x", b"x", false)).await,
            Err(BackendError::ReadOnly)
        ));
    }

    #[tokio::test]
    async fn delete_many_reports_every_key() {
        let (_temp, backend, _prepared) = backend(false).await;
        backend.put(put_req("a", b"1", false)).await.unwrap();
        backend.put(put_req("b", b"2", false)).await.unwrap();
        let keys = vec!["a".to_string(), "missing".to_string(), "b".to_string()];
        let outcomes = backend.delete_many(&keys).await.unwrap();
        let summary: Vec<(String, bool)> = outcomes
            .into_iter()
            .map(|outcome| (outcome.key, outcome.result.unwrap()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("a".to_string(), true),
                ("missing".to_string(), false),
                ("b".to_string(), true)
            ]
        );
        assert!(matches!(
            body_of(&backend, "a").await,
            Err(BackendError::NotFound)
        ));
    }
}
