//! All domain logic. Every mutation returns the response **and** the
//! events to emit ([`EmittableEvent`]), so emission stays at the edge
//! (the function handlers) and the service is fully testable without an
//! engine.
//!
//! Concurrency: the worker is the single writer of its state scopes;
//! mutations are serialized **per session** with an async lock so
//! read-modify-write invariants hold (active leaf, `message_count`,
//! `revision`, idempotent append). Reads take no lock.
//!
//! Determinism hooks: id generation and the clock are injected so tests
//! can assert exact ids and timestamps.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::StreamExt as _;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::archive::{self, ARCHIVED_AT_KEY, Forest};
use crate::config::WorkerConfig;
use crate::configuration::ConfigCell;
use crate::error::SessionError;
use crate::events::{
    EmittableEvent, MessageAddedEvent, MessageUpdatedEvent, MetaUpdatedEvent, SessionCreatedEvent,
    SessionDeletedEvent, SessionEvent, StatusChangedEvent,
};
use crate::functions::append::{AppendRequest, AppendResponse};
use crate::functions::append_many::{AppendManyRequest, AppendManyResponse};
use crate::functions::create::{CreateRequest, CreateResponse};
use crate::functions::delete::{DeleteRequest, DeleteResponse};
use crate::functions::delete_attachment::{DeleteAttachmentRequest, DeleteAttachmentResponse};
use crate::functions::ensure::{EnsureRequest, EnsureResponse};
use crate::functions::fork::{ForkRequest, ForkResponse};
use crate::functions::get::{GetRequest, GetResponse};
use crate::functions::get_attachment::{
    GetAttachmentRequest, GetAttachmentResponse, MAX_LENGTH, MAX_WHOLE_BYTES,
};
use crate::functions::get_message::{GetMessageRequest, GetMessageResponse};
use crate::functions::list::{ListOrder, ListRequest, ListResponse, ListTotals, ListedSession};
use crate::functions::list_attachments::{ListAttachmentsRequest, ListAttachmentsResponse};
use crate::functions::messages::{
    ContentProjection, MessageItem, MessagesRequest, MessagesResponse, PathStart,
};
use crate::functions::messages_range::{MessagesRangeRequest, MessagesRangeResponse};
use crate::functions::messages_tail::{MessagesTailRequest, MessagesTailResponse, TailItem};
use crate::functions::patch_meta::{PatchMetaRequest, PatchMetaResponse};
use crate::functions::put_attachment::{PutAttachmentRequest, PutAttachmentResponse};
use crate::functions::search::{
    self as search_fn, MatchedIn, SearchHit, SearchRequest, SearchResponse,
};
use crate::functions::set_active_leaf::{SetActiveLeafRequest, SetActiveLeafResponse};
use crate::functions::set_draft::{SetDraftRequest, SetDraftResponse};
use crate::functions::set_harness::{SetHarnessRequest, SetHarnessResponse};
use crate::functions::set_meta::{SetMetaRequest, SetMetaResponse};
use crate::functions::set_status::{SetStatusRequest, SetStatusResponse};
use crate::functions::sizes::{SizesRequest, SizesResponse};
use crate::functions::update_message::{UpdateMessageRequest, UpdateMessageResponse};
use crate::names;
use crate::pagination::{self, BlockKind};
use crate::search::{self as text_search, SearchDoc, SearchDocBuilder, Tier};
use crate::store::{EntrySummary, SessionStore, StoreError};
use crate::stored_keys::keep_stored;
use crate::types::{
    AgentMessage, ArchivedFilter, AttachmentMeta, ContentBlock, CustomPayload, RawJson, Role,
    SessionEntry, SessionKind, SessionMeta, SessionSize, SessionStatus, metadata_matches,
    validate_harness_id,
};

mod uploads;

pub use uploads::{UPLOAD_CHUNK_BYTES, UPLOAD_IDLE_MS};

/// Id generation, injected for deterministic tests.
pub trait IdGen: Send + Sync {
    fn session_id(&self) -> String;
    fn entry_id(&self) -> String;
    /// Attachment ids (`a_<uuid>`). Defaulted so deterministic test id
    /// generators that never touch attachments need no change.
    fn attachment_id(&self) -> String {
        format!("a_{}", Uuid::new_v4().simple())
    }
    /// Upload ids (`u_<uuid>`), defaulted like the attachment ids.
    fn upload_id(&self) -> String {
        format!("u_{}", Uuid::new_v4().simple())
    }
}

/// Production ids: `s_<uuid>` / `e_<uuid>` / `a_<uuid>` / `u_<uuid>`.
pub struct UuidIds;

impl IdGen for UuidIds {
    fn session_id(&self) -> String {
        format!("s_{}", Uuid::new_v4().simple())
    }

    fn entry_id(&self) -> String {
        format!("e_{}", Uuid::new_v4().simple())
    }
}

/// Time source, injected for deterministic tests.
pub trait Clock: Send + Sync {
    /// Milliseconds since epoch.
    fn now_ms(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        // Fail fast on a pre-1970 system clock: a 0 fallback would
        // persist bogus epoch timestamps into a durable store.
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock is before UNIX_EPOCH")
            .as_millis() as i64
    }
}

/// How many chats are read from their files at a time, by one search or by all
/// of them together.
const SEARCH_READS: usize = 4;
/// How many function results a search reads to find the one that names a pull
/// request the chat created. It is among the next few, or there is none.
const RESULTS_READ_FOR_A_CALL: usize = 50;

/// Run work that keeps a core busy where it holds up no other request.
async fn off_the_runtime<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, SessionError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| StoreError(format!("search text: {e}")).into())
}

/// One session's search text in [`SearchCache`], with what it was built
/// from: the session's `(updated_at, message_count)` and this instance's
/// write generation for it.
struct CachedSearchDoc {
    stamp: (i64, u64),
    generation: u64,
    doc: SearchDoc,
    bytes: u64,
}

/// `session::search`'s per-session text, bounded by `search_cache_mb`. Past it
/// texts are dropped, and only once none is left whole docs, always those of
/// the chat that changed longest ago. Not of the one searched longest ago:
/// every search visits every chat, so each would go just before its turn.
///
/// What is left of a doc without its texts tells which chats can match; only
/// those are read from their transcripts again.
#[derive(Default)]
struct SearchCache {
    docs: HashMap<String, CachedSearchDoc>,
    bytes: u64,
}

impl SearchCache {
    /// The cached doc, if it was built from this stamp and generation.
    fn get(&self, session_id: &str, stamp: (i64, u64), generation: u64) -> Option<SearchDoc> {
        let cached = self.docs.get(session_id)?;
        (cached.stamp == stamp && cached.generation == generation).then(|| cached.doc.clone())
    }

    fn insert(
        &mut self,
        session_id: &str,
        stamp: (i64, u64),
        generation: u64,
        doc: SearchDoc,
        cap: u64,
    ) {
        let bytes = doc.heap_bytes();
        let cached = CachedSearchDoc {
            stamp,
            generation,
            doc,
            bytes,
        };
        if let Some(old) = self.docs.insert(session_id.to_string(), cached) {
            self.bytes -= old.bytes;
        }
        self.bytes += bytes;
        self.trim(cap);
    }

    /// Drop texts, then docs, until `cap` holds; one doc always stays. Run on
    /// every insert and after every search pass, so a lowered cap applies on
    /// the next search even when every doc was a cache hit.
    fn trim(&mut self, cap: u64) {
        // ponytail: linear scan per victim, fine for thousands of sessions.
        while self.bytes > cap && self.docs.len() > 1 {
            let (id, has_texts) = self
                .docs
                .iter()
                .map(|(id, cached)| (id, cached.doc.has_texts(), cached.stamp.0))
                .min_by_key(|(_, has_texts, changed)| (!has_texts, *changed))
                .map(|(id, has_texts, _)| (id.clone(), has_texts))
                .expect("more than one doc is cached");
            if has_texts && let Some(cached) = self.docs.get_mut(&id) {
                self.bytes -= cached.bytes;
                cached.doc.drop_texts();
                cached.bytes = cached.doc.heap_bytes();
                self.bytes += cached.bytes;
            } else if let Some(gone) = self.docs.remove(&id) {
                self.bytes -= gone.bytes;
            }
        }
    }

    /// Keep only the sessions `keep` accepts.
    fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let mut dropped = 0;
        self.docs.retain(|id, cached| {
            let kept = keep(id);
            if !kept {
                dropped += cached.bytes;
            }
            kept
        });
        self.bytes -= dropped;
    }
}

/// Bumps a session's search generation when dropped, so every exit from a
/// transcript write (success or error, after any partial write) leaves the
/// cached search text stale. Held under the session lock, after the store
/// write, so a search that read entries before the write never caches them
/// under the new generation.
struct SearchDocInvalidation<'a> {
    generations: &'a Mutex<HashMap<String, u64>>,
    session_id: String,
}

impl Drop for SearchDocInvalidation<'_> {
    fn drop(&mut self) {
        let mut generations = self
            .generations
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *generations
            .entry(std::mem::take(&mut self.session_id))
            .or_default() += 1;
    }
}

/// One `session::search` under way, among those of its `searcher`.
struct Searching<'a> {
    searchers: &'a Mutex<HashMap<String, u64>>,
    /// Who asked, and which of their searches this is. `None`: nobody named,
    /// and nothing ends it.
    own: Option<(String, u64)>,
}

impl<'a> Searching<'a> {
    fn begin(searchers: &'a Mutex<HashMap<String, u64>>, searcher: Option<String>) -> Self {
        // Never the same number twice: one that was ended must not pass for a
        // later one.
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let own = searcher.filter(|id| !id.is_empty()).map(|id| {
            let mut newest = searchers.lock().unwrap_or_else(|p| p.into_inner());
            let number = COUNT.fetch_add(1, Ordering::Relaxed);
            newest.insert(id.clone(), number);
            (id, number)
        });
        Self { searchers, own }
    }

    fn is_newest(&self) -> bool {
        let Some((id, number)) = &self.own else {
            return true;
        };
        let newest = self.searchers.lock().unwrap_or_else(|p| p.into_inner());
        newest.get(id) == Some(number)
    }
}

impl Drop for Searching<'_> {
    fn drop(&mut self) {
        let Some((id, number)) = &self.own else {
            return;
        };
        let mut newest = self.searchers.lock().unwrap_or_else(|p| p.into_inner());
        if newest.get(id) == Some(number) {
            newest.remove(id);
        }
    }
}

type ServiceResult<T> = Result<(T, Vec<EmittableEvent>), SessionError>;

/// An attachment's name as it is stored; refused when there is none.
fn attachment_name(name: &str) -> Result<String, SessionError> {
    let name = names::clean_name(name);
    if name.is_empty() {
        return Err(SessionError::InvalidRequest(
            "attachment name must not be empty".into(),
        ));
    }
    Ok(name)
}

/// `mime` trimmed; the type of unknown bytes when empty.
fn attachment_mime(mime: &str) -> String {
    match mime.trim() {
        "" => "application/octet-stream".to_string(),
        mime => mime.to_string(),
    }
}

/// Wrap a config value in a fresh, standalone [`ConfigCell`] (not shared with
/// the configuration-change handler). Used by the non-production constructors.
fn new_config_cell(cfg: &WorkerConfig) -> ConfigCell {
    Arc::new(RwLock::new(Arc::new(cfg.clone())))
}

pub struct SessionService {
    store: Arc<dyn SessionStore>,
    ids: Arc<dyn IdGen>,
    clock: Arc<dyn Clock>,
    /// Hot-swappable config snapshot shared with the configuration-change
    /// handler; `list` / `messages` read the current list limits per call so
    /// a `configuration::set` of the limits applies without a restart.
    config: ConfigCell,
    /// Per-session mutation locks. Entries are kept for the worker
    /// lifetime (tens of bytes per touched session) — never removed, so
    /// two waiters can never end up serialized on different locks.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// `session::search`'s per-session text, keyed by session id and
    /// stamped with the `(updated_at, message_count)` it was built from: a
    /// search re-reads only the sessions that changed since the last one.
    search_docs: Mutex<SearchCache>,
    /// Per-session count of transcript writes on this instance. The stamp
    /// alone misses an edit landing in the same millisecond as the build
    /// (`update_message` keeps `message_count` and may keep `updated_at`).
    search_generations: Mutex<HashMap<String, u64>>,
    /// Per session, held while its search text is built, so that searches at
    /// the same time build each text once and share it. Holds only those in
    /// use (see [`Self::lock_search_build`]).
    search_building: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// [`SEARCH_READS`] permits, for all searches together.
    search_reads: tokio::sync::Semaphore,
    /// The newest search of each `searcher` that has one under way.
    searchers: Mutex<HashMap<String, u64>>,
}

impl SessionService {
    pub fn new(store: Arc<dyn SessionStore>, cfg: &WorkerConfig) -> Self {
        Self::with_config_cell(store, new_config_cell(cfg))
    }

    /// Production constructor: shares the hot-swappable [`ConfigCell`] with the
    /// configuration-change handler, so a live `configuration::set` of the
    /// list limits is picked up without a restart.
    pub fn with_config_cell(store: Arc<dyn SessionStore>, config: ConfigCell) -> Self {
        Self::with_parts_cell(store, Arc::new(UuidIds), Arc::new(SystemClock), config)
    }

    /// Full-injection constructor used by tests. The config is wrapped in a
    /// private cell (tests don't exercise hot-reload).
    pub fn with_parts(
        store: Arc<dyn SessionStore>,
        ids: Arc<dyn IdGen>,
        clock: Arc<dyn Clock>,
        cfg: &WorkerConfig,
    ) -> Self {
        Self::with_parts_cell(store, ids, clock, new_config_cell(cfg))
    }

    fn with_parts_cell(
        store: Arc<dyn SessionStore>,
        ids: Arc<dyn IdGen>,
        clock: Arc<dyn Clock>,
        config: ConfigCell,
    ) -> Self {
        Self {
            store,
            ids,
            clock,
            config,
            locks: Mutex::new(HashMap::new()),
            search_docs: Mutex::new(SearchCache::default()),
            search_generations: Mutex::new(HashMap::new()),
            search_building: Mutex::new(HashMap::new()),
            search_reads: tokio::sync::Semaphore::new(SEARCH_READS),
            searchers: Mutex::new(HashMap::new()),
        }
    }

    async fn lock_session(&self, session_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut map = self
                .locks
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            map.entry(session_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }

    async fn meta_or_not_found(&self, session_id: &str) -> Result<SessionMeta, SessionError> {
        self.store
            .get_meta(session_id)
            .await?
            .ok_or_else(|| SessionError::NotFound(format!("session {session_id} does not exist")))
    }

    async fn clamp_limit(&self, limit: Option<usize>) -> usize {
        let cfg = self.config.read().await;
        limit
            .unwrap_or(cfg.default_list_limit)
            .clamp(1, cfg.max_list_limit)
    }

    // -----------------------------------------------------------------
    // Lifecycle
    // -----------------------------------------------------------------

    pub async fn create(&self, req: CreateRequest) -> ServiceResult<CreateResponse> {
        let harness = checked_harness(req.harness)?;
        archive::refuse_archived_at_write(
            req.metadata
                .iter()
                .flat_map(|m| m.keys())
                .map(String::as_str),
        )?;
        let now = self.clock.now_ms();
        let meta = SessionMeta {
            session_id: self.ids.session_id(),
            title: req.title.unwrap_or_default(),
            description: req.description.unwrap_or_default(),
            status: SessionStatus::Idle,
            status_reason: None,
            kind: req.kind.unwrap_or_default(),
            harness,
            earlier_harnesses: None,
            metadata: req.metadata,
            forked_from: None,
            draft: None,
            draft_attachments: None,
            created_at: now,
            updated_at: now,
            message_count: 0,
        };
        self.store.put_meta(&meta).await?;
        let event = created_event(&meta);
        Ok((
            CreateResponse {
                session_id: meta.session_id.clone(),
                meta,
            },
            vec![event],
        ))
    }

    pub async fn ensure(&self, req: EnsureRequest) -> ServiceResult<EnsureResponse> {
        if req.session_id.is_empty() {
            return Err(SessionError::InvalidRequest(
                "session_id must not be empty".into(),
            ));
        }
        // Checked before the lookup, so a malformed id fails the same way
        // whether or not the session exists.
        let harness = checked_harness(req.harness)?;
        let _guard = self.lock_session(&req.session_id).await;

        if let Some(meta) = self.store.get_meta(&req.session_id).await? {
            return Ok((
                EnsureResponse {
                    session_id: meta.session_id.clone(),
                    meta,
                    created: false,
                },
                vec![],
            ));
        }
        // Only a creation writes the metadata: an existing session ignores
        // it, so a caller repeating a stored map (archived_at in it) passes.
        archive::refuse_archived_at_write(
            req.metadata
                .iter()
                .flat_map(|m| m.keys())
                .map(String::as_str),
        )?;

        let now = self.clock.now_ms();
        let meta = SessionMeta {
            session_id: req.session_id.clone(),
            title: req.title.unwrap_or_default(),
            description: req.description.unwrap_or_default(),
            status: SessionStatus::Idle,
            status_reason: None,
            kind: req.kind.unwrap_or_default(),
            harness,
            earlier_harnesses: None,
            metadata: req.metadata,
            forked_from: None,
            draft: None,
            draft_attachments: None,
            created_at: now,
            updated_at: now,
            message_count: 0,
        };
        self.store.put_meta(&meta).await?;
        let event = created_event(&meta);
        Ok((
            EnsureResponse {
                session_id: meta.session_id.clone(),
                meta,
                created: true,
            },
            vec![event],
        ))
    }

    pub async fn get(&self, req: GetRequest) -> Result<Option<GetResponse>, SessionError> {
        Ok(self
            .store
            .get_meta(&req.session_id)
            .await?
            .map(|meta| GetResponse { meta }))
    }

    /// One session's metadata record (`None` when unknown).
    pub async fn get_meta(&self, session_id: &str) -> Result<Option<SessionMeta>, SessionError> {
        Ok(self.store.get_meta(session_id).await?)
    }

    /// Every session's metadata record, unfiltered and unordered — the
    /// candidate set `session::mention::search` ranks.
    pub async fn all_metas(&self) -> Result<Vec<SessionMeta>, SessionError> {
        Ok(self.store.list_metas().await?)
    }

    /// `session::search`: every session of the asked kinds whose title and
    /// messages hold every query word (exact, prefix or one typo away),
    /// best tier first and newest first within a tier.
    pub async fn search(&self, req: SearchRequest) -> Result<SearchResponse, SessionError> {
        // Before anything is awaited: the last one asked for is the newest.
        let turn = Searching::begin(&self.searchers, req.searcher);
        let Some(query) =
            text_search::Query::parse(&req.query).map_err(SessionError::InvalidRequest)?
        else {
            return Ok(SearchResponse {
                results: Vec::new(),
                archived_matches: None,
                superseded: false,
            });
        };
        let limit = req
            .limit
            .unwrap_or(crate::functions::search::DEFAULT_LIMIT)
            .clamp(1, crate::functions::search::MAX_LIMIT);
        let kinds = req.kinds.unwrap_or_else(|| vec![SessionKind::User]);
        let roots = req.roots == Some(true);
        let origin = req.origin.filter(|want| !want.is_empty());

        let all = self.store.list_metas().await?;
        let all_ids: HashSet<&str> = all.iter().map(|m| m.session_id.as_str()).collect();
        let mut metas: Vec<&SessionMeta> = all.iter().filter(|m| kinds.contains(&m.kind)).collect();
        if roots {
            metas.retain(|m| {
                m.metadata
                    .as_ref()
                    .is_none_or(|metadata| !metadata.contains_key("spawned_by"))
            });
        }
        // Before any transcript is read: a left-out session costs nothing.
        let forest = Forest::new(&all);
        let archived = req.archived.unwrap_or_default();
        let counts = archived == ArchivedFilter::Exclude && req.count_archived == Some(true);
        let count_only = counts.then(|| forest.archived_ids());
        if !counts {
            retain_archived(&mut metas, &forest, archived);
        }
        let mut archived_matches = 0;

        let by_id: HashMap<&str, &SessionMeta> =
            all.iter().map(|m| (m.session_id.as_str(), m)).collect();
        let cache_cap = self.config.read().await.search_cache_bytes();
        let mut built = false;
        let mut hits: Vec<(Tier, SearchHit)> = Vec::new();
        // A chat whose text is not cached is read from its file: a few at a
        // time, answered in the order they were asked for.
        let docs: Vec<_> = metas
            .iter()
            .map(|meta| self.search_doc(meta, &query, origin.is_some(), cache_cap, &turn))
            .collect();
        let mut docs = futures_util::stream::iter(docs).buffered(SEARCH_READS);
        let was_built = |doc: &Result<Option<(SearchDoc, bool)>, SessionError>| {
            matches!(doc, Ok(Some((_, true))))
        };
        for meta in metas {
            let Some(doc) = docs.next().await else {
                break;
            };
            built |= was_built(&doc);
            let doc = match turn.is_newest() {
                true => doc?,
                false => None,
            };
            let Some((doc, _)) = doc else {
                // The chats being read are read to their end: the newer search
                // takes them from the cache. No other is begun.
                while let Some(doc) = docs.next().await {
                    built |= was_built(&doc);
                }
                if built {
                    crate::memory::release_free_memory();
                }
                return Ok(SearchResponse {
                    results: Vec::new(),
                    archived_matches: None,
                    superseded: true,
                });
            };
            let found = match &origin {
                Some(want) => text_search::match_scoped(&query, &doc, want),
                None => text_search::match_session(&query, meta, &doc),
            };
            let Some(found) = found else {
                continue;
            };
            if count_only
                .as_ref()
                .is_some_and(|ids| ids.contains(meta.session_id.as_str()))
            {
                archived_matches += 1;
                continue;
            }
            let matched_in = if found.pull_request.is_some() {
                MatchedIn::PullRequest
            } else if found.branch.is_some() {
                MatchedIn::Branch
            } else if found.snippet.is_some() {
                MatchedIn::Content
            } else {
                MatchedIn::Title
            };
            let (parent, relation) = search_fn::parent_of(meta);
            let parent_session_id = parent.map(str::to_string);
            let root_session_id = search_fn::root_of(meta, |id| by_id.get(id).copied());
            hits.push((
                found.tier,
                SearchHit {
                    session_id: meta.session_id.clone(),
                    title: meta.title.clone(),
                    status: meta.status,
                    kind: meta.kind,
                    updated_at: meta.updated_at,
                    matched_in,
                    title_ranges: found.title_ranges,
                    pull_request: found.pull_request,
                    branch: found.branch,
                    snippet: found.snippet,
                    parent_session_id,
                    root_session_id,
                    relation,
                    match_count: found.match_count,
                },
            ));
        }
        // Forget sessions that are gone, so a deleted chat's text does not
        // linger in memory, and apply a cap lowered since the docs were
        // cached (a pass of cache hits inserts nothing).
        let cache_cap = self.config.read().await.search_cache_bytes();
        {
            let mut docs = self
                .search_docs
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            docs.retain(|id| all_ids.contains(id));
            docs.trim(cache_cap);
        }
        if built {
            // Building text read whole transcripts: hand the memory that
            // reading freed back to the OS instead of keeping it.
            crate::memory::release_free_memory();
        }
        // A newer one may have begun since the last chat was read.
        if !turn.is_newest() {
            return Ok(SearchResponse {
                results: Vec::new(),
                archived_matches: None,
                superseded: true,
            });
        }
        hits.sort_by(|(a_tier, a), (b_tier, b)| {
            a_tier
                .cmp(b_tier)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        hits.truncate(limit);
        Ok(SearchResponse {
            archived_matches: (archived_matches > 0).then_some(archived_matches),
            results: hits.into_iter().map(|(_, hit)| hit).collect(),
            superseded: false,
        })
    }

    /// Wait until no other search builds this session's text.
    async fn lock_search_build(&self, session_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut building = self
                .search_building
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            // Whoever holds or waits for one has it too, and gets it only here.
            building.retain(|_, lock| Arc::strong_count(lock) > 1);
            building.entry(session_id.to_string()).or_default().clone()
        };
        lock.lock_owned().await
    }

    /// The searchable text of one session, rebuilt only when the session
    /// changed since it was last read, or when `query` needs what the cache
    /// dropped of it; `true` with it when it was built now. Building reads the
    /// user and assistant messages, a chunk at a time (as the store reads
    /// best; see `SessionStore::entry_read_chunk_bytes`), so it never holds a
    /// whole large session's bodies at once. `None` when a newer search ended
    /// this one before it began to build.
    async fn search_doc(
        &self,
        meta: &SessionMeta,
        query: &text_search::Query,
        scoped: bool,
        cache_cap: u64,
        turn: &Searching<'_>,
    ) -> Result<Option<(SearchDoc, bool)>, SessionError> {
        if !turn.is_newest() {
            return Ok(None);
        }
        let stamp = (meta.updated_at, meta.message_count);
        let needs_texts = |doc: &SearchDoc| match scoped {
            true => text_search::needs_texts(query, "", doc),
            false => text_search::session_needs_texts(query, meta, doc),
        };
        let cached = |generation| {
            let doc = self
                .search_docs
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get(&meta.session_id, stamp, generation);
            doc.filter(|doc| doc.has_texts() || !needs_texts(doc))
        };
        if let Some(doc) = cached(self.search_generation(&meta.session_id)) {
            return Ok(Some((doc, false)));
        }
        // In this order: who may read never waits for another's build.
        let _building = self.lock_search_build(&meta.session_id).await;
        let _reading = self.search_reads.acquire().await.expect("never closed");
        if !turn.is_newest() {
            return Ok(None);
        }
        // Read before the entries: a write that lands while they load bumps
        // past this value, so the doc built from them is never reused.
        let generation = self.search_generation(&meta.session_id);
        // The search before this one in line may have built it.
        if let Some(doc) = cached(generation) {
            return Ok(Some((doc, false)));
        }
        // The other chats read at the same time must not evict this one's index
        // from the store's cache: every chunk would then read the whole file.
        let _pin = PinnedSession::new(self.store.as_ref(), &meta.session_id);
        let mut builder = SearchDocBuilder::default();
        let mut ids: Vec<(String, u64)> = Vec::new();
        let summaries = self.store.list_entry_summaries(&meta.session_id).await?;
        // Most of a transcript is what tools returned, which no search reads.
        for summary in &summaries {
            match summary.role {
                Some(Role::User | Role::Assistant) => {
                    ids.push((summary.id.to_string(), summary.size));
                }
                _ => builder.pass(&summary.id, summary.parent_id.as_deref()),
            }
        }
        for chunk in size_chunks(&ids, self.store.entry_read_chunk_bytes()) {
            let entries = self.store.get_entries(&meta.session_id, &chunk).await?;
            builder = off_the_runtime(move || {
                entries.iter().for_each(|entry| builder.add(entry));
                builder
            })
            .await?;
        }
        self.add_created_pull_requests(&meta.session_id, &summaries, &mut builder)
            .await?;
        let doc = off_the_runtime(move || builder.finish()).await?;
        self.search_docs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(&meta.session_id, stamp, generation, doc.clone(), cache_cap);
        Ok(Some((doc, true)))
    }

    /// Add the results of the calls that created a pull request, which name
    /// it. A summary doesn't say which call a result answers, and summaries
    /// come in no order. So what follows the call is read, nearest first, until
    /// its result is there or [`RESULTS_READ_FOR_A_CALL`] were read: a call that
    /// waits, or that a fork cut off from its result, has none.
    async fn add_created_pull_requests(
        &self,
        session_id: &str,
        summaries: &[EntrySummary],
        builder: &mut SearchDocBuilder,
    ) -> Result<(), SessionError> {
        let mut made: Vec<(&str, HashSet<String>)> = Vec::new();
        for entry in summaries {
            let calls = builder.create_calls(&entry.id);
            if !calls.is_empty() {
                made.push((&entry.id, calls.iter().cloned().collect()));
            }
        }
        if made.is_empty() {
            return Ok(());
        }
        let mut following: HashMap<&str, Vec<&EntrySummary>> = HashMap::new();
        for entry in summaries {
            if let Some(parent) = entry.parent_id.as_deref() {
                following.entry(parent).or_default().push(entry);
            }
        }
        for (asked, mut waiting) in made {
            let mut results: Vec<(String, u64)> = Vec::new();
            let mut seen = HashSet::from([asked]);
            let mut level = vec![asked];
            while !level.is_empty() && results.len() < RESULTS_READ_FOR_A_CALL {
                let mut below = Vec::new();
                for entry in level.iter().filter_map(|id| following.get(id)).flatten() {
                    if !seen.insert(&entry.id) {
                        continue;
                    }
                    if entry.role == Some(Role::FunctionResult) {
                        results.push((entry.id.to_string(), entry.size));
                    }
                    below.push(&*entry.id);
                }
                level = below;
            }
            results.truncate(RESULTS_READ_FOR_A_CALL);
            self.for_each_entry(session_id, &results, |entry| {
                if let SessionEntry::Message { message, .. } = &entry
                    && let AgentMessage::FunctionResult {
                        function_call_id, ..
                    } = message.as_ref()
                    && waiting.remove(function_call_id)
                {
                    builder.add(&entry);
                }
                !waiting.is_empty()
            })
            .await?;
        }
        Ok(())
    }

    /// Read the entries `ids` names, in that order, a chunk at a time (as
    /// the store reads best; see `SessionStore::entry_read_chunk_bytes`), handing
    /// each to `f` until it returns `false`. A pass over a whole session
    /// then holds one chunk of bodies, not the session. Entries deleted
    /// meanwhile are skipped.
    async fn for_each_entry(
        &self,
        session_id: &str,
        ids: &[(String, u64)],
        mut f: impl FnMut(SessionEntry) -> bool + Send,
    ) -> Result<(), SessionError> {
        for chunk in size_chunks(ids, self.store.entry_read_chunk_bytes()) {
            for entry in self.store.get_entries(session_id, &chunk).await? {
                if !f(entry) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn search_generation(&self, session_id: &str) -> u64 {
        self.search_generations
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(session_id)
            .copied()
            .unwrap_or(0)
    }

    /// The full entries of `wanted` (summaries off a path), in that order:
    /// the readers walk the path over summaries and read only the page
    /// they return. `None` when an entry the path named is gone (a delete
    /// raced this read): the reader then chooses its page again, from
    /// summaries that no longer hold it.
    async fn read_page(
        &self,
        session_id: &str,
        wanted: &[&EntrySummary],
    ) -> Result<Option<Vec<SessionEntry>>, SessionError> {
        if wanted.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let ids: Vec<String> = wanted.iter().map(|e| e.id.to_string()).collect();
        let entries = self.store.get_entries(session_id, &ids).await?;
        Ok((entries.len() == ids.len()).then_some(entries))
    }

    /// Declare right after taking the session lock in every method that
    /// writes transcript entries; see [`SearchDocInvalidation`].
    fn invalidate_search_doc_on_exit(&self, session_id: &str) -> SearchDocInvalidation<'_> {
        SearchDocInvalidation {
            generations: &self.search_generations,
            session_id: session_id.to_string(),
        }
    }

    pub async fn list(&self, req: ListRequest) -> ServiceResult<ListResponse> {
        let order = req.order.unwrap_or_default();
        let include_size = req.include_size == Some(true);
        let include_totals = req.include_totals == Some(true);
        // `limit: 0` with totals is the count alone (the Archived chip).
        let limit = if req.limit == Some(0) && include_totals {
            0
        } else {
            self.clamp_limit(req.limit).await
        };

        let all = self.store.list_metas().await?;
        let forest = Forest::new(&all);
        let mut metas: Vec<&SessionMeta> = all.iter().collect();
        if let Some(status) = req.status {
            metas.retain(|m| m.status == status);
        }
        if let Some(kinds) = &req.kinds {
            metas.retain(|m| kinds.contains(&m.kind));
        }
        if let Some(harnesses) = &req.harnesses {
            metas.retain(|m| harnesses.iter().any(|h| h == m.harness_id()));
        }
        if req.roots == Some(true) {
            metas.retain(|m| {
                m.metadata
                    .as_ref()
                    .is_none_or(|metadata| !metadata.contains_key("spawned_by"))
            });
        }
        if req.side_chats == Some(false) {
            metas.retain(|m| !archive::is_side_chat(m));
        }
        if let Some(want) = &req.metadata {
            metas.retain(|m| metadata_matches(want, m.metadata.as_ref()));
        }
        retain_archived(&mut metas, &forest, req.archived.unwrap_or_default());

        // Sizes only when something reads them, one stat per tree member:
        // the whole filtered set when the order or the totals need it, else
        // (below) only the page's trees.
        let whole_set = order == ListOrder::SizeDesc || (include_size && include_totals);
        let (sizes, union) = if whole_set {
            let targets: HashSet<&str> = metas.iter().map(|m| m.session_id.as_str()).collect();
            let (sizes, union) = self.tree_sizes(&forest, &targets).await?;
            (sizes, Some(union))
        } else {
            (HashMap::new(), None)
        };
        let bytes_of = |m: &SessionMeta| {
            sizes
                .get(m.session_id.as_str())
                .map_or(0, |size| size.bytes)
        };
        metas.sort_by(|a, b| {
            cmp_in_order(
                &sort_key(a, order, bytes_of(a)),
                &sort_key(b, order, bytes_of(b)),
                order,
            )
        });

        let totals = include_totals.then(|| ListTotals {
            count: metas.len() as u64,
            bytes: union.filter(|_| include_size).map(|union| union.bytes),
        });

        let start = match &req.cursor {
            None => 0,
            Some(raw) => {
                let cursor: SessionsCursor = decode_cursor(raw)?;
                if cursor.o != order_tag(order) {
                    return Err(SessionError::InvalidCursor(format!(
                        "cursor was issued for order {} but the request asks for {}",
                        cursor.o,
                        order_tag(order)
                    )));
                }
                let cursor_key = SortKey {
                    k: cursor.k,
                    u: cursor.u.unwrap_or_default(),
                    id: cursor.id.as_str(),
                };
                metas.partition_point(|m| {
                    cmp_in_order(&sort_key(m, order, bytes_of(m)), &cursor_key, order)
                        != std::cmp::Ordering::Greater
                })
            }
        };

        let end = (start + limit).min(metas.len());
        let page = &metas[start..end];
        let page_sizes = if include_size && !whole_set {
            let targets: HashSet<&str> = page.iter().map(|m| m.session_id.as_str()).collect();
            self.tree_sizes(&forest, &targets).await?.0
        } else {
            HashMap::new()
        };
        let size_of = |m: &SessionMeta| {
            sizes
                .get(m.session_id.as_str())
                .or_else(|| page_sizes.get(m.session_id.as_str()))
                .copied()
                .unwrap_or_default()
        };
        let next_cursor = if end < metas.len() {
            page.last().map(|m| {
                let key = sort_key(m, order, bytes_of(m));
                encode_cursor(&SessionsCursor {
                    o: order_tag(order).to_string(),
                    k: key.k,
                    u: (order == ListOrder::ArchivedDesc).then_some(key.u),
                    id: key.id.to_string(),
                })
            })
        } else {
            None
        };

        Ok((
            ListResponse {
                sessions: page
                    .iter()
                    .map(|m| ListedSession {
                        meta: (*m).clone(),
                        size: include_size.then(|| size_of(m)),
                    })
                    .collect(),
                next_cursor,
                totals,
            },
            vec![],
        ))
    }

    /// `session::sizes`: each known session's tree size.
    pub async fn sizes(&self, req: SizesRequest) -> Result<SizesResponse, SessionError> {
        if req.session_ids.len() > crate::functions::sizes::MAX_IDS {
            return Err(SessionError::InvalidRequest(format!(
                "session::sizes takes at most {} session ids, got {}",
                crate::functions::sizes::MAX_IDS,
                req.session_ids.len()
            )));
        }
        let all = self.store.list_metas().await?;
        let forest = Forest::new(&all);
        let targets: HashSet<&str> = req
            .session_ids
            .iter()
            .map(String::as_str)
            .filter(|id| forest.get(id).is_some())
            .collect();
        let (sizes, _) = self.tree_sizes(&forest, &targets).await?;
        Ok(SizesResponse {
            sizes: sizes
                .into_iter()
                .map(|(id, size)| (id.to_string(), size))
                .collect(),
        })
    }

    /// The tree size of each target and of their union, from one store call
    /// over every session in those trees.
    async fn tree_sizes<'a>(
        &self,
        forest: &Forest<'a>,
        targets: &HashSet<&str>,
    ) -> Result<(HashMap<&'a str, SessionSize>, SessionSize), SessionError> {
        if targets.is_empty() {
            return Ok((HashMap::new(), SessionSize::default()));
        }
        let members = forest.tree_members(targets);
        let ids: Vec<String> = members.iter().map(|m| m.session_id.to_string()).collect();
        let stored = self.store.stored_sizes(&ids).await?;
        Ok(archive::tree_sizes(&members, &stored))
    }

    /// `session::archive`: mark a root conversation archived, at `at` (an
    /// import's date, at most now) or now.
    pub async fn archive(
        &self,
        session_id: &str,
        at: Option<i64>,
    ) -> ServiceResult<(SessionMeta, bool)> {
        self.write_archived(session_id, Some(at)).await
    }

    /// `session::unarchive`: remove a root conversation's archive mark.
    pub async fn unarchive(&self, session_id: &str) -> ServiceResult<(SessionMeta, bool)> {
        self.write_archived(session_id, None).await
    }

    /// Set (`archive: Some(at)`) or remove (`None`) `metadata.archived_at`
    /// under the session's write lock — the lock `patch-meta` takes —
    /// keeping `updated_at`. One `session::on-meta-updated` when it changed;
    /// nothing written or emitted otherwise. The clock is read under the
    /// lock, like every other meta write, so a later commit never carries an
    /// earlier event timestamp (two in the same millisecond carry the same).
    async fn write_archived(
        &self,
        session_id: &str,
        archive: Option<Option<i64>>,
    ) -> ServiceResult<(SessionMeta, bool)> {
        let _guard = self.lock_session(session_id).await;
        let now = self.clock.now_ms();
        if let Some(Some(at)) = archive
            && !(0..=now).contains(&at)
        {
            return Err(SessionError::InvalidRequest(format!(
                "at must be an epoch-ms date no later than now ({now}), got {at}"
            )));
        }
        let mut meta = self.meta_or_not_found(session_id).await?;
        if archive::is_child(&meta) {
            return Err(SessionError::InvalidRequest(format!(
                "only a root conversation can be {}; {session_id} is a sub-agent or a side chat \
                 (it counts as archived with its root)",
                if archive.is_some() {
                    "archived"
                } else {
                    "unarchived"
                }
            )));
        }
        let stored = meta.clone();
        let metadata = meta.metadata.get_or_insert_with(Default::default);
        let changed = match archive {
            None => metadata.remove(ARCHIVED_AT_KEY).is_some(),
            // Already archived: the first date stays.
            Some(_) if archive::archived_at_in(metadata).is_some() => false,
            Some(at) => {
                metadata.insert(
                    ARCHIVED_AT_KEY.to_string(),
                    serde_json::json!(at.unwrap_or(now)),
                );
                true
            }
        };
        if !changed {
            return Ok(((stored, false), vec![]));
        }
        self.store.put_meta(&meta).await?;

        let event = EmittableEvent {
            event: SessionEvent::MetaUpdated(MetaUpdatedEvent {
                session_id: meta.session_id.clone(),
                title: meta.title.clone(),
                description: meta.description.clone(),
                metadata: meta.metadata.clone(),
                harness: meta.harness.clone(),
                earlier_harnesses: meta.earlier_harnesses.clone(),
                timestamp: now,
            }),
            session_metadata: meta.metadata.clone(),
        };
        Ok(((meta, true), vec![event]))
    }

    pub async fn set_meta(&self, req: SetMetaRequest) -> ServiceResult<SetMetaResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        let mut meta = self.meta_or_not_found(&req.session_id).await?;

        if req.title.is_none() && req.description.is_none() && req.metadata.is_none() {
            return Ok((SetMetaResponse { meta }, vec![]));
        }

        if let Some(title) = req.title {
            meta.title = title;
        }
        if let Some(description) = req.description {
            meta.description = description;
        }
        if let Some(mut metadata) = req.metadata {
            // A supplied metadata object replaces the stored one, all but the
            // keys that others write while a client holds its copy.
            keep_stored(meta.metadata.as_ref(), &mut metadata);
            meta.metadata = Some(metadata);
        }
        let now = self.clock.now_ms();
        meta.updated_at = now;
        self.store.put_meta(&meta).await?;

        let event = EmittableEvent {
            event: SessionEvent::MetaUpdated(MetaUpdatedEvent {
                session_id: meta.session_id.clone(),
                title: meta.title.clone(),
                description: meta.description.clone(),
                metadata: meta.metadata.clone(),
                harness: meta.harness.clone(),
                earlier_harnesses: meta.earlier_harnesses.clone(),
                timestamp: now,
            }),
            session_metadata: meta.metadata.clone(),
        };
        Ok((SetMetaResponse { meta }, vec![event]))
    }

    /// Merge metadata keys under the session's write lock: each `set` key is
    /// replaced whole, each `unset` key removed, every other key kept. One
    /// `session::on-meta-updated` with the merged map; nothing is written
    /// (and nothing emitted) when the patch changes nothing. `touch: false`
    /// keeps `updated_at`.
    pub async fn patch_meta(&self, req: PatchMetaRequest) -> ServiceResult<PatchMetaResponse> {
        let set = req.set.unwrap_or_default();
        let unset = req.unset.unwrap_or_default();
        if let Some(key) = unset.iter().find(|key| set.contains_key(key.as_str())) {
            return Err(SessionError::InvalidRequest(format!(
                "metadata key `{key}` is named in both `set` and `unset`"
            )));
        }
        archive::refuse_archived_at_write(set.keys().chain(unset.iter()).map(String::as_str))?;
        let _guard = self.lock_session(&req.session_id).await;
        let mut meta = self.meta_or_not_found(&req.session_id).await?;

        let mut next = meta.clone();
        if let Some(title) = req.title {
            next.title = title;
        }
        if let Some(description) = req.description {
            next.description = description;
        }
        if !set.is_empty() || !unset.is_empty() {
            let mut metadata = next.metadata.take().unwrap_or_default();
            for key in &unset {
                metadata.remove(key);
            }
            for (key, value) in set {
                metadata.insert(key, value);
            }
            next.metadata = Some(metadata);
        }
        let unchanged = next.title == meta.title
            && next.description == meta.description
            && next.metadata.clone().unwrap_or_default()
                == meta.metadata.clone().unwrap_or_default();
        if unchanged {
            return Ok((PatchMetaResponse { meta }, vec![]));
        }
        meta = next;
        let now = self.clock.now_ms();
        if req.touch.unwrap_or(true) {
            meta.updated_at = now;
        }
        self.store.put_meta(&meta).await?;

        let event = EmittableEvent {
            event: SessionEvent::MetaUpdated(MetaUpdatedEvent {
                session_id: meta.session_id.clone(),
                title: meta.title.clone(),
                description: meta.description.clone(),
                metadata: meta.metadata.clone(),
                harness: meta.harness.clone(),
                earlier_harnesses: meta.earlier_harnesses.clone(),
                timestamp: now,
            }),
            session_metadata: meta.metadata.clone(),
        };
        Ok((PatchMetaResponse { meta }, vec![event]))
    }

    /// Store a new harness, record the one it replaces in
    /// `earlier_harnesses` when it ran, and remove the `unset` metadata keys,
    /// in one write under the session's write lock. One `session::on-meta-updated`
    /// carrying the new harness; nothing is written (and nothing emitted)
    /// when the call changes nothing.
    pub async fn set_harness(&self, req: SetHarnessRequest) -> ServiceResult<SetHarnessResponse> {
        // Before the lock, as `ensure` does: a malformed id fails the same
        // way whether or not the session exists.
        validate_harness_id(&req.harness).map_err(SessionError::InvalidRequest)?;
        let unset = req.unset.unwrap_or_default();
        archive::refuse_archived_at_write(unset.iter().map(String::as_str))?;
        let _guard = self.lock_session(&req.session_id).await;
        let mut meta = self.meta_or_not_found(&req.session_id).await?;

        let mut next = meta.clone();
        next.move_to_harness(req.harness);
        if !unset.is_empty() {
            let mut metadata = next.metadata.take().unwrap_or_default();
            for key in &unset {
                metadata.remove(key);
            }
            next.metadata = Some(metadata);
        }
        let unchanged = next.harness == meta.harness
            && next.metadata.clone().unwrap_or_default()
                == meta.metadata.clone().unwrap_or_default();
        if unchanged {
            return Ok((SetHarnessResponse { meta }, vec![]));
        }
        meta = next;
        let now = self.clock.now_ms();
        meta.updated_at = now;
        self.store.put_meta(&meta).await?;

        let event = EmittableEvent {
            event: SessionEvent::MetaUpdated(MetaUpdatedEvent {
                session_id: meta.session_id.clone(),
                title: meta.title.clone(),
                description: meta.description.clone(),
                metadata: meta.metadata.clone(),
                harness: meta.harness.clone(),
                earlier_harnesses: meta.earlier_harnesses.clone(),
                timestamp: now,
            }),
            session_metadata: meta.metadata.clone(),
        };
        Ok((SetHarnessResponse { meta }, vec![event]))
    }

    pub async fn set_draft(&self, req: SetDraftRequest) -> ServiceResult<SetDraftResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        let mut meta = self.meta_or_not_found(&req.session_id).await?;

        // Whitespace-only input is "nothing worth keeping" — normalize to a
        // cleared draft so an emptied composer removes the stored record.
        let draft = req.draft.filter(|d| !d.trim().is_empty());
        // Attachments are parked by id and resolved here, so the stored
        // metadata is always the store's own (never client-supplied) and a
        // dangling reference is refused up front. `None` keeps what is parked:
        // a keystroke-cadence text save must not drop the chips.
        let draft_attachments = match req.attachment_ids {
            None => meta.draft_attachments.clone(),
            Some(ids) => self.resolve_draft_attachments(&req.session_id, ids).await?,
        };
        if meta.draft == draft && meta.draft_attachments == draft_attachments {
            return Ok((draft_response(&meta), vec![]));
        }

        // Deliberately no `updated_at` bump and no event: drafts are saved at
        // keystroke cadence, and a save must neither re-order `session::list`
        // nor spam `session::on-meta-updated` observers. Consumers read the draft back
        // from `session::get` / `session::list`.
        meta.draft = draft;
        meta.draft_attachments = draft_attachments;
        self.store.put_meta(&meta).await?;
        Ok((draft_response(&meta), vec![]))
    }

    /// Stored metadata for each requested id, request order, duplicates
    /// dropped; `None` for an empty list. Unknown ids are
    /// `session/invalid_request`.
    async fn resolve_draft_attachments(
        &self,
        session_id: &str,
        ids: Vec<String>,
    ) -> Result<Option<Vec<AttachmentMeta>>, SessionError> {
        if ids.is_empty() {
            return Ok(None);
        }
        let stored = self.store.list_attachments(session_id).await?;
        let mut out: Vec<AttachmentMeta> = Vec::with_capacity(ids.len());
        for id in ids {
            if out.iter().any(|m| m.attachment_id == id) {
                continue;
            }
            let Some(meta) = stored.iter().find(|m| m.attachment_id == id) else {
                return Err(SessionError::InvalidRequest(format!(
                    "unknown attachment {id}; upload it with session::put-attachment or \
                     session::upload-start first"
                )));
            };
            out.push(meta.clone());
        }
        Ok(Some(out))
    }

    pub async fn set_status(&self, req: SetStatusRequest) -> ServiceResult<SetStatusResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        let mut meta = self.meta_or_not_found(&req.session_id).await?;

        // Reason is retained while `working` (live phase detail, e.g.
        // "waiting for <model>"), on `error` (failure cause), and on `done`
        // when the driver needs to distinguish a stopped turn. Idle clears it.
        let new_reason = match req.status {
            SessionStatus::Working | SessionStatus::Done | SessionStatus::Error => req.reason,
            _ => None,
        };

        // Spec-strict no-op: same status AND same stored reason fires no
        // event. A reason change alone re-emits so UIs can render live
        // phase updates within one `working` stretch.
        if meta.status == req.status && meta.status_reason == new_reason {
            return Ok((
                SetStatusResponse {
                    status: meta.status,
                    previous_status: meta.status,
                },
                vec![],
            ));
        }

        let previous_status = meta.status;
        meta.status = req.status;
        meta.status_reason = new_reason;
        let now = self.clock.now_ms();
        meta.updated_at = now;
        self.store.put_meta(&meta).await?;

        let event = EmittableEvent {
            event: SessionEvent::StatusChanged(StatusChangedEvent {
                session_id: meta.session_id.clone(),
                status: meta.status,
                previous_status,
                status_reason: meta.status_reason.clone(),
                timestamp: now,
            }),
            session_metadata: meta.metadata.clone(),
        };
        Ok((
            SetStatusResponse {
                status: meta.status,
                previous_status,
            },
            vec![event],
        ))
    }

    pub async fn delete(&self, req: DeleteRequest) -> ServiceResult<DeleteResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        let _search = self.invalidate_search_doc_on_exit(&req.session_id);

        let Some(meta) = self.store.get_meta(&req.session_id).await? else {
            return Ok((DeleteResponse { deleted: false }, vec![]));
        };

        // The leaf goes first: the readers do not take the session lock, and
        // one landing between the two steps then sees no transcript rather
        // than a leaf whose entries are gone.
        self.store.delete_active_leaf(&req.session_id).await?;
        self.store.delete_entries(&req.session_id).await?;
        self.store.delete_attachments(&req.session_id).await?;
        self.store.delete_meta(&req.session_id).await?;

        let event = EmittableEvent {
            event: SessionEvent::Deleted(SessionDeletedEvent {
                session_id: req.session_id.clone(),
                timestamp: self.clock.now_ms(),
            }),
            // Filters evaluate against the metadata as-of-deletion.
            session_metadata: meta.metadata,
        };
        Ok((DeleteResponse { deleted: true }, vec![event]))
    }

    // -----------------------------------------------------------------
    // Messages
    // -----------------------------------------------------------------

    /// Append one entry. The `session::on-message-added` event is built only
    /// when `wants_event` holds (the sink's [`EventSink::wants`]); otherwise
    /// no event is returned and nothing is copied for one.
    ///
    /// [`EventSink::wants`]: crate::events::EventSink::wants
    pub async fn append(
        &self,
        req: AppendRequest,
        wants_event: bool,
    ) -> ServiceResult<AppendResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        let _search = self.invalidate_search_doc_on_exit(&req.session_id);
        self.meta_or_not_found(&req.session_id).await?;
        let parent_explicit = req.parent_id.is_some();

        enum Body {
            Message(Box<AgentMessage>),
            Custom(CustomPayload),
        }
        let body = match (req.message, req.custom) {
            (Some(m), None) => Body::Message(Box::new(m)),
            (None, Some(c)) => Body::Custom(c),
            _ => {
                return Err(SessionError::InvalidRequest(
                    "exactly one of `message` / `custom` must be supplied".into(),
                ));
            }
        };

        let existing = match &req.entry_id {
            Some(entry_id) => self.store.get_entry(&req.session_id, entry_id).await?,
            None => None,
        };
        let entry = match existing {
            Some(entry) => entry,
            None => {
                let parent_id = match &req.parent_id {
                    Some(parent) => {
                        if self
                            .store
                            .get_entry(&req.session_id, parent)
                            .await?
                            .is_none()
                        {
                            return Err(SessionError::ParentNotFound(format!(
                                "parent entry {parent} does not exist in session {}",
                                req.session_id
                            )));
                        }
                        Some(parent.clone())
                    }
                    None => self.store.get_active_leaf(&req.session_id).await?,
                };
                let entry_id = req.entry_id.unwrap_or_else(|| self.ids.entry_id());
                let now = self.clock.now_ms();
                match body {
                    Body::Message(message) => SessionEntry::Message {
                        id: entry_id,
                        parent_id,
                        timestamp: now,
                        revision: 0,
                        origin: req.origin.clone(),
                        sender: req.sender,
                        message,
                    },
                    Body::Custom(custom) => SessionEntry::Custom {
                        id: entry_id,
                        parent_id,
                        timestamp: now,
                        revision: 0,
                        origin: req.origin.clone(),
                        custom_type: custom.custom_type,
                        data: custom.data,
                    },
                }
            }
        };

        let committed = self
            .store
            .commit_append(&req.session_id, &entry, parent_explicit)
            .await?;
        let meta = committed.meta;
        let entry = committed.entry;
        let response = AppendResponse {
            entry_id: entry.id().to_string(),
            parent_id: entry.parent_id().map(str::to_string),
            timestamp: entry.timestamp(),
        };
        if !committed.committed || !wants_event {
            return Ok((response, vec![]));
        }
        // The stored entry and the metadata move into the event.
        let (event_message, event_custom, origin, sender) = match entry {
            SessionEntry::Message {
                message,
                origin,
                sender,
                ..
            } => (Some(*message), None, origin, sender),
            SessionEntry::Custom {
                custom_type,
                data,
                origin,
                ..
            } => (
                None,
                Some(CustomPayload { custom_type, data }),
                origin,
                None,
            ),
        };

        let event = EmittableEvent {
            event: SessionEvent::MessageAdded(MessageAddedEvent {
                session_id: req.session_id,
                entry_id: response.entry_id.clone(),
                parent_id: response.parent_id.clone(),
                message: event_message,
                custom: event_custom,
                origin,
                sender,
                timestamp: response.timestamp,
            }),
            session_metadata: meta.metadata,
        };
        Ok((response, vec![event]))
    }

    /// Append several messages in order. `wants_event` as for
    /// [`Self::append`].
    pub async fn append_many(
        &self,
        req: AppendManyRequest,
        wants_event: bool,
    ) -> ServiceResult<AppendManyResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        let _search = self.invalidate_search_doc_on_exit(&req.session_id);
        let mut meta = self.meta_or_not_found(&req.session_id).await?;

        if req.messages.is_empty() {
            return Err(SessionError::EmptyBatch(
                "messages must contain at least one message".into(),
            ));
        }

        let mut parent_id = match &req.parent_id {
            Some(parent) => {
                if self
                    .store
                    .get_entry(&req.session_id, parent)
                    .await?
                    .is_none()
                {
                    return Err(SessionError::ParentNotFound(format!(
                        "parent entry {parent} does not exist in session {}",
                        req.session_id
                    )));
                }
                Some(parent.clone())
            }
            None => self.store.get_active_leaf(&req.session_id).await?,
        };

        let now = self.clock.now_ms();
        let mut entry_ids = Vec::with_capacity(req.messages.len());
        let mut events = Vec::with_capacity(if wants_event { req.messages.len() } else { 0 });

        for message in req.messages {
            let entry_id = self.ids.entry_id();
            let entry = SessionEntry::Message {
                id: entry_id.clone(),
                parent_id: parent_id.clone(),
                timestamp: now,
                revision: 0,
                origin: req.origin.clone(),
                sender: None,
                message: Box::new(message),
            };
            self.store.put_entry(&req.session_id, &entry).await?;
            parent_id = Some(entry_id.clone());
            entry_ids.push(entry_id);

            if !wants_event {
                continue;
            }
            // The stored entry moves into the event.
            if let SessionEntry::Message {
                id,
                parent_id: entry_parent_id,
                origin,
                message,
                ..
            } = entry
            {
                events.push(EmittableEvent {
                    event: SessionEvent::MessageAdded(MessageAddedEvent {
                        session_id: req.session_id.clone(),
                        entry_id: id,
                        parent_id: entry_parent_id,
                        message: Some(*message),
                        custom: None,
                        origin,
                        sender: None,
                        timestamp: now,
                    }),
                    session_metadata: meta.metadata.clone(),
                });
            }
        }

        let last_entry_id = entry_ids
            .last()
            .expect("non-empty batch always has a last entry")
            .clone();
        self.store
            .set_active_leaf(&req.session_id, &last_entry_id)
            .await?;
        meta.message_count += entry_ids.len() as u64;
        meta.updated_at = now;
        self.store.put_meta(&meta).await?;

        Ok((
            AppendManyResponse {
                entry_ids,
                last_entry_id,
            },
            events,
        ))
    }

    /// Replace a message entry's content. The `session::on-message-updated`
    /// event is built only when `wants_event` holds: every streaming delta
    /// lands here, and an unobserved one copies neither the message nor the
    /// session metadata.
    pub async fn update_message(
        &self,
        req: UpdateMessageRequest,
        wants_event: bool,
    ) -> ServiceResult<UpdateMessageResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        let _search = self.invalidate_search_doc_on_exit(&req.session_id);
        let mut meta = self.meta_or_not_found(&req.session_id).await?;

        let entry = self
            .store
            .get_entry(&req.session_id, &req.entry_id)
            .await?
            .ok_or_else(|| {
                SessionError::EntryNotFound(format!(
                    "entry {} does not exist in session {}",
                    req.entry_id, req.session_id
                ))
            })?;

        let SessionEntry::Message {
            id,
            parent_id,
            timestamp,
            revision,
            origin,
            sender,
            mut message,
        } = entry
        else {
            return Err(SessionError::InvalidEntryKind(format!(
                "entry {} is a custom entry; session::update-message only applies to messages",
                req.entry_id
            )));
        };

        // Optimistic concurrency: on mismatch nothing is written and the
        // current revision is returned.
        if let Some(expected) = req.expected_revision
            && expected != revision
        {
            return Ok((
                UpdateMessageResponse {
                    updated: false,
                    revision,
                },
                vec![],
            ));
        }

        message.set_content(req.content);
        if let Some(new_timestamp) = req.timestamp {
            message.set_timestamp(new_timestamp);
        }
        if let Some(new_usage) = req.usage
            && !message.set_usage(new_usage)
        {
            return Err(SessionError::InvalidEntryKind(format!(
                "entry {} has role {:?}; `usage` applies only to assistant messages",
                req.entry_id,
                message.role()
            )));
        }
        if req.streaming && !message.mark_streaming() {
            return Err(SessionError::InvalidEntryKind(format!(
                "entry {} has role {:?}; `streaming` applies only to assistant messages",
                req.entry_id,
                message.role()
            )));
        }
        if let Some(reason) = req.stop_reason
            && !message.set_stop_reason(reason)
        {
            return Err(SessionError::InvalidEntryKind(format!(
                "entry {} has role {:?}; `stop_reason` applies only to assistant messages",
                req.entry_id,
                message.role()
            )));
        }
        if (req.provider.is_some() || req.model.is_some())
            && !message.set_served_by(req.provider, req.model)
        {
            return Err(SessionError::InvalidEntryKind(format!(
                "entry {} has role {:?}; `provider` and `model` apply only to assistant messages",
                req.entry_id,
                message.role()
            )));
        }
        if let Some(new_details) = req.details {
            let new_details = RawJson::from_value(&new_details)
                .map_err(|e| SessionError::InvalidRequest(format!("`details`: {e}")))?;
            match message.as_mut() {
                AgentMessage::FunctionResult { details, .. } => *details = new_details,
                AgentMessage::Custom { details, .. } => *details = Some(new_details),
                _ => {
                    return Err(SessionError::DetailsNotSupported(format!(
                        "entry {} has role {:?}; `details` applies to function_result and custom messages",
                        req.entry_id,
                        message.role()
                    )));
                }
            }
        }

        let new_revision = revision + 1;
        let updated_entry = SessionEntry::Message {
            id,
            parent_id,
            timestamp,
            revision: new_revision,
            origin,
            sender,
            message,
        };
        self.store
            .put_entry(&req.session_id, &updated_entry)
            .await?;

        let now = self.clock.now_ms();
        meta.updated_at = now;
        self.store.put_meta(&meta).await?;

        // The stored message and the metadata move into the event.
        let events = match (wants_event, updated_entry) {
            (true, SessionEntry::Message { message, .. }) => vec![EmittableEvent {
                event: SessionEvent::MessageUpdated(MessageUpdatedEvent {
                    session_id: req.session_id,
                    entry_id: req.entry_id,
                    message: *message,
                    revision: new_revision,
                    origin: req.origin,
                    timestamp: now,
                }),
                session_metadata: meta.metadata,
            }],
            _ => vec![],
        };
        Ok((
            UpdateMessageResponse {
                updated: true,
                revision: new_revision,
            },
            events,
        ))
    }

    pub async fn messages(&self, req: MessagesRequest) -> ServiceResult<MessagesResponse> {
        self.meta_or_not_found(&req.session_id).await?;
        for _ in 1..PAGE_ATTEMPTS {
            if let Some(response) = self.messages_attempt(&req).await? {
                return Ok((response, vec![]));
            }
        }
        match self.messages_attempt(&req).await? {
            Some(response) => Ok((response, vec![])),
            None => Err(page_raced(&req.session_id)),
        }
    }

    /// One [`Self::messages`] read; `None` when a delete raced its page.
    async fn messages_attempt(
        &self,
        req: &MessagesRequest,
    ) -> Result<Option<MessagesResponse>, SessionError> {
        let summaries = self.store.list_entry_summaries(&req.session_id).await?;
        let by_id: HashMap<&str, &EntrySummary> = summaries.iter().map(|e| (&*e.id, e)).collect();

        let leaf = match &req.from_entry_id {
            Some(from) => {
                if !by_id.contains_key(from.as_str()) {
                    return Err(SessionError::EntryNotFound(format!(
                        "entry {from} does not exist in session {}",
                        req.session_id
                    )));
                }
                Some(from.clone())
            }
            None => self.store.get_active_leaf(&req.session_id).await?,
        };

        // `start_at` places only a first page: a cursor or a watermark
        // already carries the position.
        let start_at = req
            .start_at
            .as_ref()
            .filter(|_| req.cursor.is_none() && req.after_entry_id.is_none());

        let Some(leaf) = leaf else {
            return Ok(Some(MessagesResponse {
                messages: vec![],
                next_cursor: None,
                start_offset: start_at.map(|_| 0),
            }));
        };

        let path = active_path(&by_id, &leaf)?;
        let start_offset = start_at.map(|start| path_start(&path, start));

        let include_custom = req.include_custom.unwrap_or(false);
        let (positions, filtered): (Vec<usize>, Vec<&EntrySummary>) = path
            .into_iter()
            .enumerate()
            .filter(|(_, entry)| match (&entry.role, &entry.custom_type) {
                (Some(role), _) => match &req.roles {
                    Some(roles) => roles.contains(role),
                    None => true,
                },
                // A `roles` filter is an explicit narrowing to message
                // roles, so it also drops custom entries.
                (None, custom_type) => {
                    include_custom
                        && req.roles.is_none()
                        && req.custom_types.as_ref().is_none_or(|types| {
                            custom_type.as_ref().is_some_and(|t| types.contains(t))
                        })
                }
            })
            .unzip();

        let start = match &req.cursor {
            // `after_entry_id` is a caller-held watermark: resume
            // strictly after it, with the same not-on-path error the
            // cursor path uses so callers share one fallback.
            None => match &req.after_entry_id {
                // The first entry the filters keep at or after the start.
                None => start_offset.map_or(0, |offset| {
                    positions.partition_point(|position| *position < offset)
                }),
                Some(after) => {
                    let position =
                        filtered
                            .iter()
                            .position(|e| *e.id == **after)
                            .ok_or_else(|| {
                                SessionError::InvalidCursor(format!(
                                    "after_entry_id {after} is not on the requested path"
                                ))
                            })?;
                    position + 1
                }
            },
            Some(raw) => {
                let cursor: MessagesCursor = decode_cursor(raw)?;
                let position = filtered
                    .iter()
                    .position(|e| *e.id == *cursor.id)
                    .ok_or_else(|| {
                        SessionError::InvalidCursor(format!(
                            "cursor entry {} is not on the requested path",
                            cursor.id
                        ))
                    })?;
                position + 1
            }
        };

        let limit = self.clamp_limit(req.limit).await;
        let end = (start + limit).min(filtered.len());
        let Some(page) = self
            .read_page(&req.session_id, &filtered[start..end])
            .await?
        else {
            return Ok(None);
        };
        let next_cursor = if end < filtered.len() {
            page.last().map(|e| {
                encode_cursor(&MessagesCursor {
                    id: e.id().to_string(),
                })
            })
        } else {
            None
        };

        // Opt-out, not opt-in: the harness and every existing reader keep
        // getting inline bytes; only a UI that will fetch lazily asks to
        // skip them, and only images that have somewhere else to be loaded
        // from (an `attachment_id`) are blanked.
        let elide_images = !req.include_image_data.unwrap_or(true);
        let usage_only = req.content == Some(ContentProjection::Usage);
        let items = page
            .iter()
            .map(|entry| match entry {
                SessionEntry::Message {
                    id,
                    message,
                    origin,
                    sender,
                    ..
                } => {
                    let mut message = (**message).clone();
                    if usage_only {
                        message.project_usage();
                    } else if elide_images {
                        ContentBlock::elide_image_data(message.content_mut());
                    }
                    MessageItem {
                        entry_id: id.clone(),
                        message: Some(message),
                        custom: None,
                        origin: if usage_only { None } else { origin.clone() },
                        sender: if usage_only { None } else { sender.clone() },
                    }
                }
                SessionEntry::Custom {
                    id,
                    custom_type,
                    data,
                    ..
                } => MessageItem {
                    entry_id: id.clone(),
                    message: None,
                    custom: Some(CustomPayload {
                        custom_type: custom_type.clone(),
                        data: data.clone(),
                    }),
                    origin: None,
                    sender: None,
                },
            })
            .collect();

        Ok(Some(MessagesResponse {
            messages: items,
            next_cursor,
            start_offset,
        }))
    }

    pub async fn get_message(
        &self,
        req: GetMessageRequest,
    ) -> Result<Option<GetMessageResponse>, SessionError> {
        let Some(mut entry) = self.store.get_entry(&req.session_id, &req.entry_id).await? else {
            return Ok(None);
        };
        // Same opt-out as `session::messages`, so a reader that pages the
        // transcript without image bytes can refresh one entry the same way.
        if !req.include_image_data.unwrap_or(true)
            && let SessionEntry::Message { message, .. } = &mut entry
        {
            ContentBlock::elide_image_data(message.content_mut());
        }
        Ok(Some(GetMessageResponse { entry }))
    }

    // -----------------------------------------------------------------
    // Lazy transcript readers (see `pagination`)
    // -----------------------------------------------------------------

    pub async fn messages_tail(
        &self,
        req: MessagesTailRequest,
    ) -> Result<MessagesTailResponse, SessionError> {
        self.meta_or_not_found(&req.session_id).await?;
        // The page is chosen from summaries, then its bodies are read. An
        // update in between (a streamed reply gaining or losing its function
        // calls) can change which entries form an activity run, and with it
        // the page's blocks and boundaries: such a read starts over from the
        // summaries. If entries keep changing, the last attempt keeps every
        // entry whole rather than collapse one by a stale classification.
        const ATTEMPTS: usize = 3;
        for attempt in 1..=ATTEMPTS {
            let summaries = self.store.list_entry_summaries(&req.session_id).await?;
            let by_id: HashMap<&str, &EntrySummary> =
                summaries.iter().map(|e| (&*e.id, e)).collect();
            let Some(leaf) = self.store.get_active_leaf(&req.session_id).await? else {
                return Ok(MessagesTailResponse {
                    messages: vec![],
                    has_more: false,
                    oldest_entry_id: None,
                });
            };
            // Custom entries default to included here: a transcript reader wants
            // compaction markers and observer notification records in place, and dropping them
            // after blocking would leave a page whose blocks no longer match
            // what the caller sees.
            let include_custom = req.include_custom.unwrap_or(true);
            let path: Vec<&EntrySummary> = active_path(&by_id, &leaf)?
                .into_iter()
                .filter(|e| include_custom || e.is_message())
                .collect();
            let members: Vec<bool> = path.iter().map(|e| e.run_member).collect();
            let blocks = pagination::blocks_of(&members);

            // Both anchors name an entry the caller already holds, so "not on
            // the path" means the path changed under it (fork, leaf switch):
            // the same signal `session::messages` gives, so callers share one
            // reload-from-the-top fallback.
            let block_of = |entry_id: &str, what: &str| -> Result<usize, SessionError> {
                let idx = path
                    .iter()
                    .position(|e| &*e.id == entry_id)
                    .ok_or_else(|| {
                        SessionError::InvalidCursor(format!(
                            "{what} {entry_id} is not on the active path"
                        ))
                    })?;
                Ok(pagination::block_index_of(&blocks, idx)
                    .expect("every path index lies in a block"))
            };

            let end = match &req.before_entry_id {
                Some(id) => block_of(id, "before_entry_id")?,
                None => blocks.len(),
            };
            let limit = self.clamp_limit(req.limit).await;
            let mut start = end.saturating_sub(limit);
            if let Some(until) = &req.until_entry_id {
                // Only ever widens the page: a target inside or newer than the
                // page is already covered.
                start = start.min(block_of(until, "until_entry_id")?);
            }

            let elide_images = !req.include_image_data.unwrap_or(true);
            let page_start = blocks.get(start).map_or(0, |b| b.start);
            let page_end = blocks.get(end.wrapping_sub(1)).map_or(0, |b| b.end);
            let page = if start < end {
                match self
                    .read_page(&req.session_id, &path[page_start..page_end])
                    .await?
                {
                    Some(page) => page,
                    None if attempt < ATTEMPTS => continue,
                    None => return Err(page_raced(&req.session_id)),
                }
            } else {
                Vec::new()
            };
            let consistent = page
                .iter()
                .zip(&path[page_start..page_end])
                .all(|(entry, summary)| pagination::is_run_member(entry) == summary.run_member);
            if !consistent && attempt < ATTEMPTS {
                continue;
            }
            let mut messages = Vec::new();
            for block in &blocks[start..end] {
                let run: Vec<&SessionEntry> = page
                    [block.start - page_start..block.end - page_start]
                    .iter()
                    .collect();
                let run = run.as_slice();
                let kept = match block.kind {
                    BlockKind::ActivityRun if consistent => pagination::kept_in_collapsed_run(run),
                    _ => vec![true; run.len()],
                };
                for (entry, keep) in run.iter().zip(kept) {
                    messages.push(tail_item(entry, !keep, elide_images));
                }
            }
            return Ok(MessagesTailResponse {
                has_more: start > 0,
                oldest_entry_id: messages.first().map(|m| m.entry_id.clone()),
                messages,
            });
        }
        unreachable!("the last attempt always returns")
    }

    pub async fn messages_range(
        &self,
        req: MessagesRangeRequest,
    ) -> Result<MessagesRangeResponse, SessionError> {
        self.meta_or_not_found(&req.session_id).await?;
        for _ in 1..PAGE_ATTEMPTS {
            if let Some(response) = self.messages_range_attempt(&req).await? {
                return Ok(response);
            }
        }
        self.messages_range_attempt(&req)
            .await?
            .ok_or_else(|| page_raced(&req.session_id))
    }

    /// One [`Self::messages_range`] read; `None` when a delete raced its page.
    async fn messages_range_attempt(
        &self,
        req: &MessagesRangeRequest,
    ) -> Result<Option<MessagesRangeResponse>, SessionError> {
        let summaries = self.store.list_entry_summaries(&req.session_id).await?;
        let by_id: HashMap<&str, &EntrySummary> = summaries.iter().map(|e| (&*e.id, e)).collect();
        let path: Vec<&EntrySummary> = match self.store.get_active_leaf(&req.session_id).await? {
            Some(leaf) => active_path(&by_id, &leaf)?,
            None => Vec::new(),
        };
        // Same two answers as `session::messages` gives for its anchors: an
        // id nobody ever wrote is `entry_not_found`; one that exists but sits
        // on another branch is `invalid_cursor`, the reload signal.
        let position = |entry_id: &str| -> Result<usize, SessionError> {
            if !by_id.contains_key(entry_id) {
                return Err(SessionError::EntryNotFound(format!(
                    "entry {entry_id} does not exist in session {}",
                    req.session_id
                )));
            }
            path.iter().position(|e| &*e.id == entry_id).ok_or_else(|| {
                SessionError::InvalidCursor(format!("entry {entry_id} is not on the active path"))
            })
        };

        // The selection is a sorted, deduplicated list of path positions;
        // paging then works the same way for a span and for an id list.
        let selected: Vec<usize> =
            match (&req.from_entry_id, &req.to_entry_id, &req.entry_ids) {
                (Some(from), Some(to), None) => {
                    let (first, last) = (position(from)?, position(to)?);
                    if first > last {
                        return Err(SessionError::InvalidRequest(format!(
                            "from_entry_id {from} comes after to_entry_id {to} on the active path"
                        )));
                    }
                    (first..=last).collect()
                }
                (None, None, Some(ids)) => {
                    let mut positions = ids
                        .iter()
                        .map(|id| position(id))
                        .collect::<Result<Vec<_>, _>>()?;
                    positions.sort_unstable();
                    positions.dedup();
                    positions
                }
                _ => return Err(SessionError::InvalidRequest(
                    "exactly one selector is required: from_entry_id + to_entry_id, or entry_ids"
                        .into(),
                )),
            };

        let start = match &req.cursor {
            None => 0,
            Some(raw) => {
                let cursor: MessagesCursor = decode_cursor(raw)?;
                let pos = selected
                    .iter()
                    .position(|&i| *path[i].id == *cursor.id)
                    .ok_or_else(|| {
                        SessionError::InvalidCursor(format!(
                            "cursor entry {} is not in the selection",
                            cursor.id
                        ))
                    })?;
                pos + 1
            }
        };
        let limit = self.clamp_limit(req.limit).await;
        let end = (start + limit).min(selected.len());
        let elide_images = !req.include_image_data.unwrap_or(true);
        let wanted: Vec<&EntrySummary> = selected[start..end].iter().map(|&i| path[i]).collect();
        let Some(page) = self.read_page(&req.session_id, &wanted).await? else {
            return Ok(None);
        };
        let messages: Vec<TailItem> = page
            .iter()
            .map(|entry| tail_item(entry, false, elide_images))
            .collect();
        let next_cursor = if end < selected.len() {
            messages.last().map(|m| {
                encode_cursor(&MessagesCursor {
                    id: m.entry_id.clone(),
                })
            })
        } else {
            None
        };
        Ok(Some(MessagesRangeResponse {
            messages,
            next_cursor,
        }))
    }

    // -----------------------------------------------------------------
    // Attachments
    // -----------------------------------------------------------------

    /// Store original bytes for a session. Event-silent: the attachment
    /// surfaces through the message that embeds the returned `file` block,
    /// and that append calls `session::on-message-added` on its own.
    pub async fn put_attachment(
        &self,
        req: PutAttachmentRequest,
    ) -> Result<PutAttachmentResponse, SessionError> {
        let name = attachment_name(&req.name)?;
        let bytes = BASE64.decode(&req.data).map_err(|e| {
            SessionError::InvalidRequest(format!("attachment data is not valid base64: {e}"))
        })?;
        let max_bytes = self.config.read().await.max_attachment_bytes;
        if bytes.len() as u64 > max_bytes {
            return Err(SessionError::AttachmentTooLarge(format!(
                "attachment {name} is {} bytes; the limit is {max_bytes} bytes",
                bytes.len()
            )));
        }

        let _guard = self.lock_session(&req.session_id).await;
        self.meta_or_not_found(&req.session_id).await?;

        let mut meta = AttachmentMeta {
            attachment_id: self.ids.attachment_id(),
            session_id: req.session_id.clone(),
            name,
            mime: attachment_mime(&req.mime),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            created_at: self.clock.now_ms(),
        };
        meta.name = self.store.add_attachment(&meta, bytes).await?;
        Ok(PutAttachmentResponse {
            block: meta.to_block(),
            attachment: meta,
        })
    }

    /// `None` when the session or attachment is unknown (mirrors
    /// `get_message`). A metadata-only read never loads the bytes, and a
    /// ranged one loads only its piece.
    pub async fn get_attachment(
        &self,
        req: GetAttachmentRequest,
    ) -> Result<Option<GetAttachmentResponse>, SessionError> {
        let include_data = req.include_data.unwrap_or(true);
        if include_data && (req.offset.is_some() || req.length.is_some()) {
            let offset = req.offset.unwrap_or(0);
            let length = req.length.unwrap_or(MAX_LENGTH);
            if length > MAX_LENGTH {
                return Err(SessionError::InvalidRequest(format!(
                    "length is {length}; one read answers at most {MAX_LENGTH} bytes"
                )));
            }
            let piece = self
                .store
                .read_attachment(&req.session_id, &req.attachment_id, offset, length)
                .await?;
            // A file is read as many of these in a row: what the ones before
            // took goes back.
            crate::memory::release_free_memory();
            return Ok(piece.map(|(attachment, bytes)| GetAttachmentResponse {
                attachment,
                data: Some(BASE64.encode(bytes)),
                offset: Some(offset),
            }));
        }

        if !include_data {
            let found = self
                .attachment_meta(&req.session_id, &req.attachment_id)
                .await?;
            return Ok(found.map(|attachment| GetAttachmentResponse {
                attachment,
                data: None,
                offset: None,
            }));
        }
        let found = self
            .store
            .get_attachment_up_to(&req.session_id, &req.attachment_id, MAX_WHOLE_BYTES)
            .await?;
        let Some((attachment, bytes)) = found else {
            return Ok(None);
        };
        let Some(bytes) = bytes else {
            return Err(SessionError::AttachmentTooLarge(format!(
                "attachment {} is {} bytes, more than one message carries whole \
                 ({MAX_WHOLE_BYTES}); read it in pieces with offset and length (at most \
                 {MAX_LENGTH} bytes each)",
                attachment.attachment_id, attachment.size
            )));
        };
        Ok(Some(GetAttachmentResponse {
            attachment,
            data: Some(BASE64.encode(bytes)),
            offset: None,
        }))
    }

    /// One attachment's metadata, without looking at the session's others.
    async fn attachment_meta(
        &self,
        session_id: &str,
        attachment_id: &str,
    ) -> Result<Option<AttachmentMeta>, SessionError> {
        let found = self
            .store
            .read_attachment(session_id, attachment_id, 0, 0)
            .await?;
        Ok(found.map(|(meta, _)| meta))
    }

    /// Remove one attachment nothing in the transcript points at. A `file`
    /// block that lost its bytes would be a dead chip forever, so a
    /// referenced attachment is refused (`session/attachment_in_use`); the
    /// parked draft, being the only other holder, is updated in place.
    pub async fn delete_attachment(
        &self,
        req: DeleteAttachmentRequest,
    ) -> Result<DeleteAttachmentResponse, SessionError> {
        let _guard = self.lock_session(&req.session_id).await;
        let mut meta = self.meta_or_not_found(&req.session_id).await?;

        // In id order, a chunk at a time: the first holder by id, as before.
        let mut ids: Vec<(String, u64)> = self
            .store
            .list_entry_summaries(&req.session_id)
            .await?
            .into_iter()
            .map(|summary| (summary.id.to_string(), summary.size))
            .collect();
        ids.sort_unstable();
        let mut holder: Option<String> = None;
        self.for_each_entry(&req.session_id, &ids, |entry| {
            let holds = match &entry {
                SessionEntry::Message { message, .. } => {
                    ContentBlock::attachment_ids(message.content()).contains(&req.attachment_id)
                }
                SessionEntry::Custom { .. } => false,
            };
            if holds {
                holder = Some(entry.id().to_string());
            }
            !holds
        })
        .await?;
        crate::memory::release_free_memory();
        if let Some(entry_id) = holder {
            return Err(SessionError::AttachmentInUse(format!(
                "attachment {} is referenced by entry {entry_id}",
                req.attachment_id
            )));
        }

        let deleted = self
            .store
            .delete_attachment(&req.session_id, &req.attachment_id)
            .await?;
        if let Some(parked) = meta.draft_attachments.as_mut() {
            let before = parked.len();
            parked.retain(|m| m.attachment_id != req.attachment_id);
            if parked.len() != before {
                if parked.is_empty() {
                    meta.draft_attachments = None;
                }
                self.store.put_meta(&meta).await?;
            }
        }
        Ok(DeleteAttachmentResponse { deleted })
    }

    pub async fn list_attachments(
        &self,
        req: ListAttachmentsRequest,
    ) -> Result<ListAttachmentsResponse, SessionError> {
        self.meta_or_not_found(&req.session_id).await?;
        let mut attachments = self.store.list_attachments(&req.session_id).await?;
        attachments.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.attachment_id.cmp(&b.attachment_id))
        });
        Ok(ListAttachmentsResponse { attachments })
    }

    /// The session holding `attachment_id`: `session_hint` when it holds it,
    /// else the first holder (a fork's copy under the same id is
    /// byte-identical). `None` when no session does. O(1) on the fs store
    /// once its index is warm.
    async fn attachment_owner(
        &self,
        attachment_id: &str,
        session_hint: Option<&str>,
    ) -> Result<Option<String>, SessionError> {
        let owners = self.store.attachment_owners(attachment_id).await?;
        if let Some(hint) = session_hint
            && owners.iter().any(|s| s == hint)
        {
            return Ok(Some(hint.to_string()));
        }
        Ok(owners.into_iter().next())
    }

    /// One attachment's metadata by id alone (`session_hint` picks among a
    /// fork's copies); `None` when unknown. Never loads the bytes.
    pub async fn find_attachment_meta(
        &self,
        attachment_id: &str,
        session_hint: Option<&str>,
    ) -> Result<Option<AttachmentMeta>, SessionError> {
        let Some(owner) = self.attachment_owner(attachment_id, session_hint).await? else {
            return Ok(None);
        };
        self.attachment_meta(&owner, attachment_id).await
    }

    /// The bytes `[offset, offset + length)` of an attachment
    /// [`Self::find_attachment_meta`] found; `None` when it is gone since.
    pub async fn attachment_bytes(
        &self,
        meta: &AttachmentMeta,
        offset: u64,
        length: u64,
    ) -> Result<Option<Vec<u8>>, SessionError> {
        let found = self
            .store
            .read_attachment(&meta.session_id, &meta.attachment_id, offset, length)
            .await?;
        Ok(found.map(|(_, bytes)| bytes))
    }

    /// A session's attachments, newest first; empty for an unknown session
    /// (the `@attachment` menu of a chat that has none yet).
    pub async fn session_attachments(
        &self,
        session_id: &str,
    ) -> Result<Vec<AttachmentMeta>, SessionError> {
        let mut attachments = self.store.list_attachments(session_id).await?;
        attachments.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.attachment_id.cmp(&a.attachment_id))
        });
        Ok(attachments)
    }

    // -----------------------------------------------------------------
    // Branching
    // -----------------------------------------------------------------

    pub async fn fork(&self, req: ForkRequest) -> ServiceResult<ForkResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        let source = self.meta_or_not_found(&req.session_id).await?;
        // Writing the copy must not evict the source from the store's cache:
        // every chunk would then read it from disk again.
        let _pin = PinnedSession::new(self.store.as_ref(), &req.session_id);

        let summaries = self.store.list_entry_summaries(&req.session_id).await?;
        let by_id: HashMap<&str, &EntrySummary> =
            summaries.iter().map(|e| (e.id.as_ref(), e)).collect();
        if !by_id.contains_key(req.entry_id.as_str()) {
            return Err(SessionError::EntryNotFound(format!(
                "entry {} does not exist in session {}",
                req.entry_id, req.session_id
            )));
        }

        // Copy-on-fork: copy every entry on the root -> entry_id path
        // with fresh ids; the parent chain is preserved structurally.
        let path = active_path(&by_id, &req.entry_id)?;

        let new_session_id = self.ids.session_id();
        let now = self.clock.now_ms();
        // Fresh ids for the whole path first, so a custom record may name any
        // entry of the path, earlier or later, and still be remapped.
        let id_map: HashMap<String, String> = path
            .iter()
            .map(|entry| (entry.id.to_string(), self.ids.entry_id()))
            .collect();
        let message_count = path.iter().filter(|entry| entry.is_message()).count() as u64;
        let path_ids: Vec<(String, u64)> = path
            .iter()
            .map(|entry| (entry.id.to_string(), entry.size))
            .collect();

        // The path is read and copied a chunk at a time, so a fork of a
        // large session never holds all of its bodies at once.
        let mut attachment_ids: Vec<String> = Vec::new();
        for chunk in size_chunks(&path_ids, self.store.entry_read_chunk_bytes()) {
            let entries = self.store.get_entries(&req.session_id, &chunk).await?;
            if entries.len() != chunk.len() {
                return Err(page_raced(&req.session_id));
            }
            for entry in &entries {
                for id in referenced_attachment_ids(&[entry]) {
                    if !attachment_ids.contains(&id) {
                        attachment_ids.push(id);
                    }
                }
                let copy = fork_copy(entry, &id_map)?;
                self.store.put_entry(&new_session_id, &copy).await?;
            }
        }
        crate::memory::release_free_memory();

        // The copied messages keep their `file` blocks verbatim, so every
        // attachment they point at is copied under the SAME id into the new
        // session — a fork that dropped them would render dead chips. Only
        // referenced attachments travel; unreferenced uploads stay behind.
        for attachment_id in attachment_ids {
            let copied = self
                .store
                .copy_attachment(&req.session_id, &attachment_id, &new_session_id)
                .await?;
            if !copied {
                tracing::warn!(
                    session_id = %req.session_id,
                    attachment_id = %attachment_id,
                    "fork: message references an attachment the store does not have; skipping"
                );
            }
        }

        let new_leaf = id_map
            .get(&req.entry_id)
            .expect("fork point is on the path")
            .clone();
        self.store
            .set_active_leaf(&new_session_id, &new_leaf)
            .await?;

        let meta = SessionMeta {
            session_id: new_session_id.clone(),
            title: req.title.unwrap_or_else(|| source.title.clone()),
            description: source.description.clone(),
            status: SessionStatus::Idle,
            status_reason: None,
            // A fork of an automation/e2e run is still that kind of run.
            kind: source.kind,
            // A fork continues the same transcript, so the same harness runs it.
            harness: source.harness.clone(),
            earlier_harnesses: source.earlier_harnesses_for_fork(message_count),
            // Tenancy propagates: the fork belongs to the same owner. A fork
            // is a new conversation, so it never starts archived.
            metadata: source.metadata.clone().map(|mut metadata| {
                metadata.remove(ARCHIVED_AT_KEY);
                metadata
            }),
            forked_from: Some(req.session_id.clone()),
            // The draft is the SOURCE session's unsent input, not history.
            draft: None,
            draft_attachments: None,
            created_at: now,
            updated_at: now,
            message_count,
        };
        self.store.put_meta(&meta).await?;

        let event = created_event(&meta);
        Ok((
            ForkResponse {
                session_id: new_session_id,
                meta,
            },
            vec![event],
        ))
    }

    pub async fn set_active_leaf(
        &self,
        req: SetActiveLeafRequest,
    ) -> ServiceResult<SetActiveLeafResponse> {
        let _guard = self.lock_session(&req.session_id).await;
        self.meta_or_not_found(&req.session_id).await?;

        if self
            .store
            .get_entry(&req.session_id, &req.entry_id)
            .await?
            .is_none()
        {
            return Err(SessionError::EntryNotFound(format!(
                "entry {} does not exist in session {}",
                req.entry_id, req.session_id
            )));
        }

        self.store
            .set_active_leaf(&req.session_id, &req.entry_id)
            .await?;
        Ok((
            SetActiveLeafResponse {
                active_leaf: req.entry_id,
            },
            vec![],
        ))
    }
}

/// How many times a transcript reader chooses its page again when a delete
/// races the read of its entries.
const PAGE_ATTEMPTS: usize = 3;

/// The error of a reader whose every page read raced a delete.
fn page_raced(session_id: &str) -> SessionError {
    SessionError::Storage(format!(
        "session {session_id} kept losing entries while a page of it was read"
    ))
}

/// What [`active_path`] walks: an entry, or its [`EntrySummary`].
trait PathNode {
    fn node_id(&self) -> &str;
    fn node_parent(&self) -> Option<&str>;
}

impl PathNode for SessionEntry {
    fn node_id(&self) -> &str {
        self.id()
    }
    fn node_parent(&self) -> Option<&str> {
        self.parent_id()
    }
}

impl PathNode for EntrySummary {
    fn node_id(&self) -> &str {
        &self.id
    }
    fn node_parent(&self) -> Option<&str> {
        self.parent_id.as_deref()
    }
}

/// Where a `session::messages` `start_at` opens `path`: the index of its
/// entry, over summaries only. A custom type with no entry on the path
/// starts at the root, and so does an entry id off the path: a reader
/// probing a boundary it holds (a compaction's kept tail) gets the path it
/// falls back to, not an error, and tells by the first entry's id.
fn path_start(path: &[&EntrySummary], start: &PathStart) -> usize {
    fn of_type(entry: &&EntrySummary, wanted: &str) -> bool {
        entry.custom_type.as_deref() == Some(wanted)
    }
    match start {
        PathStart::LatestCustomType(wanted) => {
            path.iter().rposition(|e| of_type(e, wanted)).unwrap_or(0)
        }
        PathStart::FirstCustomType(wanted) => {
            path.iter().position(|e| of_type(e, wanted)).unwrap_or(0)
        }
        PathStart::EntryId(id) => path.iter().position(|entry| *entry.id == **id).unwrap_or(0),
    }
}

/// The active path: walk parent pointers from `leaf` to the root, then
/// reverse (oldest first). The parent chain **is** the order.
fn active_path<'a, T: PathNode>(
    by_id: &HashMap<&str, &'a T>,
    leaf: &str,
) -> Result<Vec<&'a T>, SessionError> {
    let mut path = Vec::new();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut cursor = Some(leaf.to_string());

    while let Some(id) = cursor {
        let entry = by_id
            .get(id.as_str())
            .ok_or_else(|| SessionError::Storage(format!("path references missing entry {id}")))?;
        if !visited.insert(entry.node_id()) {
            return Err(SessionError::Storage(format!(
                "parent chain contains a cycle at entry {id}"
            )));
        }
        path.push(*entry);
        cursor = entry.node_parent().map(str::to_string);
    }

    path.reverse();
    Ok(path)
}

/// One `session::messages-tail` / `session::messages-range` item. `elide`
/// strips the heavy parts of a message inside a collapsed run (see
/// `pagination::elide_message`); the flag on the wire tells the reader the
/// entry is a placeholder to fetch later, never a message that was that
/// small.
fn tail_item(entry: &SessionEntry, elide: bool, elide_images: bool) -> TailItem {
    match entry {
        SessionEntry::Message {
            id,
            message,
            origin,
            sender,
            ..
        } => {
            let mut message = (**message).clone();
            if elide {
                pagination::elide_message(&mut message);
            }
            if elide_images {
                ContentBlock::elide_image_data(message.content_mut());
            }
            TailItem {
                entry_id: id.clone(),
                message: Some(message),
                custom: None,
                origin: origin.clone(),
                sender: sender.clone(),
                elided: elide.then_some(true),
            }
        }
        SessionEntry::Custom {
            id,
            custom_type,
            data,
            ..
        } => TailItem {
            entry_id: id.clone(),
            message: None,
            custom: Some(CustomPayload {
                custom_type: custom_type.clone(),
                data: data.clone(),
            }),
            origin: None,
            sender: None,
            elided: None,
        },
    }
}

/// The `set-draft` echo of what is parked on `meta`.
fn draft_response(meta: &SessionMeta) -> SetDraftResponse {
    SetDraftResponse {
        draft: meta.draft.clone(),
        attachments: meta.draft_attachments.clone().unwrap_or_default(),
    }
}

/// Copy-on-fork rewrite of the entry ids a custom record stores: the
/// compaction record's `tail_start_entry_id` names the first entry of the
/// verbatim tail, and the harness's `message_order` record names the entries
/// it moved (`moved`) and where (`after`), so each must follow its entry's
/// fresh id. An id not on the copied path is left as it is — readers treat
/// an unknown tail id as "whole path", while `null` means "everything before
/// this entry was summarised".
fn remap_custom_data(
    custom_type: &str,
    data: &serde_json::Value,
    id_map: &HashMap<String, String>,
) -> serde_json::Value {
    let mut data = data.clone();
    let remap = |id: &mut serde_json::Value| {
        if let Some(new_id) = id.as_str().and_then(|old| id_map.get(old)) {
            *id = serde_json::Value::String(new_id.clone());
        }
    };
    match custom_type {
        "compaction" => {
            if let Some(tail) = data.get_mut("tail_start_entry_id") {
                remap(tail);
            }
        }
        "message_order" => {
            if let Some(after) = data.get_mut("after") {
                remap(after);
            }
            if let Some(moved) = data.get_mut("moved").and_then(|m| m.as_array_mut()) {
                moved.iter_mut().for_each(remap);
            }
        }
        _ => {}
    }
    data
}

/// Every attachment id the messages on `path` reference, in first-seen
/// order, deduplicated across entries.
/// `items` (id, stored size) as runs of ids whose sizes add up to at most
/// `budget` bytes each; an entry larger than `budget` gets a run of its own.
fn size_chunks(items: &[(String, u64)], budget: u64) -> Vec<Vec<String>> {
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    let mut bytes = 0u64;
    for (id, size) in items {
        if !current.is_empty() && bytes.saturating_add(*size) > budget {
            chunks.push(std::mem::take(&mut current));
            bytes = 0;
        }
        current.push(id.clone());
        bytes = bytes.saturating_add(*size);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// A [`SessionStore::pin_session`] held until dropped.
struct PinnedSession<'a> {
    store: &'a dyn SessionStore,
    session_id: String,
}

impl<'a> PinnedSession<'a> {
    fn new(store: &'a dyn SessionStore, session_id: &str) -> Self {
        store.pin_session(session_id);
        Self {
            store,
            session_id: session_id.to_string(),
        }
    }
}

impl Drop for PinnedSession<'_> {
    fn drop(&mut self) {
        self.store.unpin_session(&self.session_id);
    }
}

/// A fork's copy of `entry`: its fresh id and parent from `id_map`, a
/// fresh revision space, and custom data whose entry ids follow the map.
fn fork_copy(
    entry: &SessionEntry,
    id_map: &HashMap<String, String>,
) -> Result<SessionEntry, SessionError> {
    let new_id = id_map[entry.id()].clone();
    let new_parent = entry.parent_id().map(|p| {
        id_map
            .get(p)
            .cloned()
            .expect("parents precede children on the path")
    });
    Ok(match entry {
        SessionEntry::Message {
            timestamp,
            origin,
            sender,
            message,
            ..
        } => SessionEntry::Message {
            id: new_id,
            parent_id: new_parent,
            timestamp: *timestamp,
            // Fresh entries start a fresh revision space.
            revision: 0,
            origin: origin.clone(),
            sender: sender.clone(),
            message: message.clone(),
        },
        SessionEntry::Custom {
            timestamp,
            origin,
            custom_type,
            data,
            ..
        } => SessionEntry::Custom {
            id: new_id,
            parent_id: new_parent,
            timestamp: *timestamp,
            revision: 0,
            origin: origin.clone(),
            custom_type: custom_type.clone(),
            data: {
                let storage = |e: String| SessionError::Storage(format!("fork custom data: {e}"));
                let value = data.to_value().map_err(|e| storage(e.to_string()))?;
                RawJson::from_value(&remap_custom_data(custom_type, &value, id_map))
                    .map_err(|e| storage(e.to_string()))?
            },
        },
    })
}

fn referenced_attachment_ids(path: &[&SessionEntry]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for entry in path {
        let SessionEntry::Message { message, .. } = entry else {
            continue;
        };
        for id in ContentBlock::attachment_ids(message.content()) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

/// A `harness` given to create or ensure, checked: `None` stays unrecorded
/// (read as `metadata.agent`, then `iii`; see [`SessionMeta::harness_id`]).
fn checked_harness(harness: Option<String>) -> Result<Option<String>, SessionError> {
    match harness {
        None => Ok(None),
        Some(id) => match validate_harness_id(&id) {
            Ok(()) => Ok(Some(id)),
            Err(message) => Err(SessionError::InvalidRequest(message)),
        },
    }
}

/// The `session::on-created` event for a session's metadata. Shared with the
/// post-reload [`resync`](crate::resync) replay so a swap re-announces sessions
/// through the exact event shape a real create fires.
pub(crate) fn created_event(meta: &SessionMeta) -> EmittableEvent {
    EmittableEvent {
        event: SessionEvent::Created(SessionCreatedEvent {
            session_id: meta.session_id.clone(),
            title: meta.title.clone(),
            description: meta.description.clone(),
            status: meta.status,
            forked_from: meta.forked_from.clone(),
            harness: meta.harness.clone(),
            earlier_harnesses: meta.earlier_harnesses.clone(),
            created_at: meta.created_at,
        }),
        session_metadata: meta.metadata.clone(),
    }
}

// ---------------------------------------------------------------------------
// Cursors & ordering
// ---------------------------------------------------------------------------

/// Opaque cursor for `session::list`: the last item's sort key + id,
/// tagged with the order it was issued for.
#[derive(Debug, Serialize, Deserialize)]
struct SessionsCursor {
    o: String,
    k: i64,
    /// The second key, for the orders that have one (`archived_desc`:
    /// `updated_at`); absent otherwise, so other orders' cursors read as
    /// before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    u: Option<i64>,
    id: String,
}

/// Opaque cursor for `session::messages`: the last returned entry id.
#[derive(Debug, Serialize, Deserialize)]
struct MessagesCursor {
    id: String,
}

fn encode_cursor<T: Serialize>(cursor: &T) -> String {
    BASE64.encode(serde_json::to_vec(cursor).expect("cursors always serialize"))
}

fn decode_cursor<T: DeserializeOwned>(raw: &str) -> Result<T, SessionError> {
    let bytes = BASE64
        .decode(raw)
        .map_err(|e| SessionError::InvalidCursor(format!("cursor is not valid base64: {e}")))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| SessionError::InvalidCursor(format!("cursor payload is malformed: {e}")))
}

fn order_tag(order: ListOrder) -> &'static str {
    match order {
        ListOrder::CreatedAsc => "created_asc",
        ListOrder::CreatedDesc => "created_desc",
        ListOrder::UpdatedDesc => "updated_desc",
        ListOrder::ArchivedDesc => "archived_desc",
        ListOrder::SizeDesc => "size_desc",
    }
}

/// A session's place in a `session::list` order: the main key, a second key
/// (`archived_desc` only, else 0) and the id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SortKey<'a> {
    k: i64,
    u: i64,
    id: &'a str,
}

/// `tree_bytes` is the session's tree size, read only by `size_desc`.
fn sort_key(meta: &SessionMeta, order: ListOrder, tree_bytes: u64) -> SortKey<'_> {
    let (k, u) = match order {
        ListOrder::CreatedAsc | ListOrder::CreatedDesc => (meta.created_at, 0),
        ListOrder::UpdatedDesc => (meta.updated_at, 0),
        // Newest first puts the unarchived (no date) last.
        ListOrder::ArchivedDesc => (
            archive::archived_at(meta).unwrap_or(i64::MIN),
            meta.updated_at,
        ),
        ListOrder::SizeDesc => (i64::try_from(tree_bytes).unwrap_or(i64::MAX), 0),
    };
    SortKey {
        k,
        u,
        id: &meta.session_id,
    }
}

/// Compare two keys in the requested output order. The id tie-break makes
/// pagination deterministic when keys collide.
fn cmp_in_order(a: &SortKey<'_>, b: &SortKey<'_>, order: ListOrder) -> std::cmp::Ordering {
    let natural =
        a.k.cmp(&b.k)
            .then_with(|| a.u.cmp(&b.u))
            .then_with(|| a.id.cmp(b.id));
    match order {
        ListOrder::CreatedAsc => natural,
        ListOrder::CreatedDesc
        | ListOrder::UpdatedDesc
        | ListOrder::ArchivedDesc
        | ListOrder::SizeDesc => natural.reverse(),
    }
}

/// Keep `metas` by archive state ([`ArchivedFilter`]); `any` reads nothing.
fn retain_archived(metas: &mut Vec<&SessionMeta>, forest: &Forest<'_>, filter: ArchivedFilter) {
    if filter == ArchivedFilter::Any {
        return;
    }
    let archived = forest.archived_ids();
    let want = filter == ArchivedFilter::Only;
    metas.retain(|m| archived.contains(m.session_id.as_str()) == want);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::JsonMap;

    /// An [`FsStore`](crate::store::FsStore) that applies `update`, or
    /// deletes the transcript of the session in `clear`, right before its
    /// first `get_entries`: a write landing between the summaries a reader
    /// paged by and the bodies it reads.
    struct UpdateBeforeRead {
        inner: Arc<crate::store::FsStore>,
        update: Mutex<Option<(String, SessionEntry)>>,
        clear: Mutex<Option<String>>,
        /// Runs `session::messages` and `session::messages-tail` once,
        /// right after the first of the two store steps of a
        /// `session::delete`, and records what they returned.
        between_deletes: Mutex<Option<Arc<SessionService>>>,
        seen_between_deletes: Mutex<Vec<Result<usize, String>>>,
    }

    impl UpdateBeforeRead {
        fn new(inner: Arc<crate::store::FsStore>) -> Self {
            Self {
                inner,
                update: Mutex::new(None),
                clear: Mutex::new(None),
                between_deletes: Mutex::new(None),
                seen_between_deletes: Mutex::new(Vec::new()),
            }
        }

        async fn read_between_deletes(&self, session_id: &str) {
            let service = self.between_deletes.lock().unwrap().take();
            let Some(service) = service else {
                return;
            };
            let request = || serde_json::json!({ "session_id": session_id });
            let messages = service
                .messages(serde_json::from_value(request()).unwrap())
                .await
                .map(|(page, _)| page.messages.len());
            let tail = service
                .messages_tail(serde_json::from_value(request()).unwrap())
                .await
                .map(|page| page.messages.len());
            self.seen_between_deletes.lock().unwrap().extend([
                messages.map_err(|e| e.to_string()),
                tail.map_err(|e| e.to_string()),
            ]);
        }
    }

    #[async_trait::async_trait]
    impl SessionStore for UpdateBeforeRead {
        async fn get_entries(
            &self,
            session_id: &str,
            entry_ids: &[String],
        ) -> Result<Vec<SessionEntry>, crate::store::StoreError> {
            let pending = self.update.lock().unwrap().take();
            if let Some((session, entry)) = pending {
                self.inner.put_entry(&session, &entry).await?;
            }
            let clear = self.clear.lock().unwrap().take();
            if let Some(session) = clear {
                self.inner.delete_active_leaf(&session).await?;
                self.inner.delete_entries(&session).await?;
            }
            self.inner.get_entries(session_id, entry_ids).await
        }
        async fn list_entry_summaries(
            &self,
            session_id: &str,
        ) -> Result<Vec<EntrySummary>, crate::store::StoreError> {
            self.inner.list_entry_summaries(session_id).await
        }
        async fn get_meta(&self, s: &str) -> Result<Option<SessionMeta>, crate::store::StoreError> {
            self.inner.get_meta(s).await
        }
        async fn put_meta(&self, m: &SessionMeta) -> Result<(), crate::store::StoreError> {
            self.inner.put_meta(m).await
        }
        async fn delete_meta(&self, s: &str) -> Result<(), crate::store::StoreError> {
            self.inner.delete_meta(s).await
        }
        async fn list_metas(&self) -> Result<Vec<SessionMeta>, crate::store::StoreError> {
            self.inner.list_metas().await
        }
        async fn get_entry(
            &self,
            s: &str,
            e: &str,
        ) -> Result<Option<SessionEntry>, crate::store::StoreError> {
            self.inner.get_entry(s, e).await
        }
        async fn put_entry(
            &self,
            s: &str,
            e: &SessionEntry,
        ) -> Result<(), crate::store::StoreError> {
            self.inner.put_entry(s, e).await
        }
        async fn commit_append(
            &self,
            s: &str,
            e: &SessionEntry,
            explicit: bool,
        ) -> Result<crate::store::CommitAppendResult, crate::store::StoreError> {
            self.inner.commit_append(s, e, explicit).await
        }
        async fn list_entries(
            &self,
            s: &str,
        ) -> Result<Vec<SessionEntry>, crate::store::StoreError> {
            self.inner.list_entries(s).await
        }
        async fn delete_entries(&self, s: &str) -> Result<(), crate::store::StoreError> {
            self.inner.delete_entries(s).await?;
            self.read_between_deletes(s).await;
            Ok(())
        }
        async fn get_active_leaf(
            &self,
            s: &str,
        ) -> Result<Option<String>, crate::store::StoreError> {
            self.inner.get_active_leaf(s).await
        }
        async fn set_active_leaf(&self, s: &str, e: &str) -> Result<(), crate::store::StoreError> {
            self.inner.set_active_leaf(s, e).await
        }
        async fn delete_active_leaf(&self, s: &str) -> Result<(), crate::store::StoreError> {
            self.inner.delete_active_leaf(s).await?;
            self.read_between_deletes(s).await;
            Ok(())
        }
        async fn put_attachment(
            &self,
            m: &AttachmentMeta,
            b: &[u8],
        ) -> Result<(), crate::store::StoreError> {
            self.inner.put_attachment(m, b).await
        }
        async fn get_attachment(
            &self,
            s: &str,
            a: &str,
        ) -> Result<Option<(AttachmentMeta, Vec<u8>)>, crate::store::StoreError> {
            self.inner.get_attachment(s, a).await
        }
        async fn list_attachments(
            &self,
            s: &str,
        ) -> Result<Vec<AttachmentMeta>, crate::store::StoreError> {
            self.inner.list_attachments(s).await
        }
        async fn delete_attachment(
            &self,
            s: &str,
            a: &str,
        ) -> Result<bool, crate::store::StoreError> {
            self.inner.delete_attachment(s, a).await
        }
        async fn delete_attachments(&self, s: &str) -> Result<(), crate::store::StoreError> {
            self.inner.delete_attachments(s).await
        }
        async fn stored_sizes(
            &self,
            ids: &[String],
        ) -> Result<HashMap<String, crate::store::StoredSize>, crate::store::StoreError> {
            self.inner.stored_sizes(ids).await
        }
    }

    /// A delete landing between the summaries and the body read makes the
    /// readers choose their page again, from the now empty transcript,
    /// rather than fail with a storage error.
    #[tokio::test]
    async fn readers_choose_their_page_again_when_a_delete_races_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let store = Arc::new(UpdateBeforeRead::new(inner.clone()));
        let service = SessionService::new(store.clone(), &WorkerConfig::default());
        let (created, _) = service
            .create(CreateRequest {
                title: Some("race".into()),
                description: None,
                kind: None,
                harness: None,
                metadata: None,
            })
            .await
            .expect("create");
        let sid = created.session_id;
        let request = || serde_json::json!({ "session_id": sid });
        for reader in ["messages", "messages_tail"] {
            let entry: SessionEntry = serde_json::from_value(serde_json::json!({
                "kind": "message", "id": "e_u", "parent_id": null, "timestamp": 1,
                "message": { "role": "user", "timestamp": 1,
                    "content": [{ "type": "text", "text": "hi" }] }
            }))
            .expect("entry");
            inner.put_entry(&sid, &entry).await.expect("put");
            inner.set_active_leaf(&sid, "e_u").await.expect("leaf");
            *store.clear.lock().unwrap() = Some(sid.clone());
            let count = match reader {
                "messages" => {
                    let (page, _) = service
                        .messages(serde_json::from_value(request()).unwrap())
                        .await
                        .expect("messages");
                    page.messages.len()
                }
                _ => service
                    .messages_tail(serde_json::from_value(request()).unwrap())
                    .await
                    .expect("messages_tail")
                    .messages
                    .len(),
            };
            assert_eq!(count, 0, "{reader} read the deleted entry");
            assert!(store.clear.lock().unwrap().is_none(), "the delete ran");
        }
    }

    /// `session::delete` takes the active leaf away before the entries, so
    /// a reader landing between the two sees an empty transcript, never a
    /// leaf whose entries are gone (a `path references missing entry`
    /// storage error).
    #[tokio::test]
    async fn readers_between_the_steps_of_a_delete_see_an_empty_transcript() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let store = Arc::new(UpdateBeforeRead::new(inner.clone()));
        let service = Arc::new(SessionService::new(store.clone(), &WorkerConfig::default()));
        let (created, _) = service
            .create(CreateRequest {
                title: Some("race".into()),
                description: None,
                kind: None,
                harness: None,
                metadata: None,
            })
            .await
            .expect("create");
        let sid = created.session_id;
        let entry: SessionEntry = serde_json::from_value(serde_json::json!({
            "kind": "message", "id": "e_u", "parent_id": null, "timestamp": 1,
            "message": { "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": "hi" }] }
        }))
        .expect("entry");
        inner.put_entry(&sid, &entry).await.expect("put");
        inner.set_active_leaf(&sid, "e_u").await.expect("leaf");
        *store.between_deletes.lock().unwrap() = Some(service.clone());

        let (deleted, _) = service
            .delete(DeleteRequest {
                session_id: sid.clone(),
            })
            .await
            .expect("delete");
        assert!(deleted.deleted);
        let seen = std::mem::take(&mut *store.seen_between_deletes.lock().unwrap());
        assert_eq!(seen, vec![Ok(0), Ok(0)], "messages, messages_tail");
    }

    /// An update that takes an assistant message's function calls away
    /// between the summaries and the body read must not leave it collapsed
    /// inside the activity run it no longer belongs to.
    #[tokio::test]
    async fn messages_tail_reclassifies_an_entry_updated_while_it_reads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let store = Arc::new(UpdateBeforeRead::new(inner.clone()));
        let service = SessionService::new(store.clone(), &WorkerConfig::default());
        let (created, _) = service
            .create(CreateRequest {
                title: Some("race".into()),
                description: None,
                kind: None,
                harness: None,
                metadata: None,
            })
            .await
            .expect("create");
        let sid = created.session_id;
        let entry = |id: &str, parent: Option<&str>, revision: u64, message: serde_json::Value| {
            serde_json::from_value::<SessionEntry>(serde_json::json!({
                "kind": "message", "id": id, "parent_id": parent, "timestamp": 1,
                "revision": revision, "message": message
            }))
            .expect("entry")
        };
        let call = |call_id: &str| {
            serde_json::json!({ "role": "assistant", "stop_reason": "function_call",
                "model": "m", "provider": "p", "timestamp": 1,
                "content": [{ "type": "function_call", "id": call_id, "function_id": "f", "arguments": {} }] })
        };
        let result = |call_id: &str| {
            serde_json::json!({ "role": "function_result", "function_call_id": call_id,
                "function_id": "f", "timestamp": 1, "content": [{ "type": "text", "text": "ok" }] })
        };
        let entries = [
            entry(
                "e_u",
                None,
                0,
                serde_json::json!({ "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": "go" }] }),
            ),
            entry("e_a1", Some("e_u"), 0, call("c1")),
            entry("e_r1", Some("e_a1"), 0, result("c1")),
            entry("e_a2", Some("e_r1"), 0, call("c2")),
            entry("e_r2", Some("e_a2"), 0, result("c2")),
        ];
        for e in &entries {
            inner.put_entry(&sid, e).await.expect("put");
        }
        inner.set_active_leaf(&sid, "e_r2").await.expect("leaf");
        // e_a1 becomes prose, with thinking a collapsed run would strip.
        let prose = serde_json::json!({ "role": "assistant", "stop_reason": "end",
            "model": "m", "provider": "p", "timestamp": 1,
            "content": [{ "type": "thinking", "text": "hmm" }, { "type": "text", "text": "done" }] });
        *store.update.lock().unwrap() = Some((sid.clone(), entry("e_a1", Some("e_u"), 1, prose)));

        let tail = service
            .messages_tail(
                serde_json::from_value(serde_json::json!({ "session_id": sid })).unwrap(),
            )
            .await
            .expect("tail");
        let a1 = tail
            .messages
            .iter()
            .find(|m| m.entry_id == "e_a1")
            .expect("e_a1 on the page");
        assert_eq!(
            a1.elided, None,
            "e_a1 was collapsed by its old classification"
        );
        assert_eq!(a1.message.as_ref().unwrap().content().len(), 2);
        assert!(store.update.lock().unwrap().is_none(), "the update ran");
    }

    #[test]
    fn cursor_roundtrip() {
        let cursor = SessionsCursor {
            o: "updated_desc".into(),
            k: 42,
            u: None,
            id: "s_1".into(),
        };
        let encoded = encode_cursor(&cursor);
        let decoded: SessionsCursor = decode_cursor(&encoded).unwrap();
        assert_eq!(decoded.o, "updated_desc");
        assert_eq!(decoded.k, 42);
        assert_eq!(decoded.id, "s_1");
    }

    #[test]
    fn decode_rejects_garbage() {
        assert!(matches!(
            decode_cursor::<SessionsCursor>("!!!not-base64!!!"),
            Err(SessionError::InvalidCursor(_))
        ));
        let not_json = BASE64.encode(b"not json");
        assert!(matches!(
            decode_cursor::<SessionsCursor>(&not_json),
            Err(SessionError::InvalidCursor(_))
        ));
    }

    /// A clock frozen at one millisecond: every write shares a timestamp.
    struct FrozenClock;
    impl Clock for FrozenClock {
        fn now_ms(&self) -> i64 {
            1_000
        }
    }

    fn user_text(text: &str) -> AgentMessage {
        AgentMessage::User {
            content: vec![ContentBlock::Text { text: text.into() }],
            timestamp: 1_000,
        }
    }

    /// Prevents: a cache a little too small for every chat's text helping no
    /// search at all, each chat's text dropped just before its turn.
    #[tokio::test]
    async fn past_its_cap_the_search_cache_drops_the_oldest_texts_first() {
        let doc = |text: &str| {
            let entry = serde_json::json!({
                "kind": "message", "id": "e", "parent_id": null, "timestamp": 1,
                "message": user_text(text)
            });
            SearchDoc::from_entries(&[serde_json::from_value(entry).expect("entry")])
        };
        let one = doc("the walrus plan").heap_bytes();
        let mut cache = SearchCache::default();
        for (id, changed) in [("new", 3), ("oldest", 1), ("old", 2)] {
            cache.insert(id, (changed, 1), 0, doc("the walrus plan"), u64::MAX);
        }
        let texts = |cache: &SearchCache| {
            let mut kept: Vec<&str> = cache
                .docs
                .iter()
                .filter(|(_, cached)| cached.doc.has_texts())
                .map(|(id, _)| id.as_str())
                .collect();
            kept.sort_unstable();
            kept.join(" ")
        };
        assert_eq!(cache.bytes, 3 * one);

        cache.trim(3 * one - 1);
        assert_eq!((cache.docs.len(), texts(&cache).as_str()), (3, "new old"));
        // A search that uses the oldest one last changes nothing.
        assert!(cache.get("oldest", (1, 1), 0).is_some());
        cache.trim(cache.bytes - 1);
        assert_eq!((cache.docs.len(), texts(&cache).as_str()), (3, "new"));
        cache.trim(cache.bytes - 1);
        assert_eq!((cache.docs.len(), texts(&cache).as_str()), (3, ""));
        cache.trim(cache.bytes - 1);
        assert!(!cache.docs.contains_key("oldest"));
        cache.trim(0);
        assert_eq!(cache.docs.len(), 1, "one stays");
        let counted: u64 = cache.docs.values().map(|c| c.doc.heap_bytes()).sum();
        assert_eq!(cache.bytes, counted);
    }

    /// Prevents: a chat whose text was dropped found no more, or read again
    /// by searches it can't answer.
    #[tokio::test]
    async fn a_chat_without_its_cached_text_is_read_again_when_it_can_match() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let service = SessionService::new(store, &WorkerConfig::default());
        for text in ["walrus one", "penguin two"] {
            let request = serde_json::from_value(serde_json::json!({})).unwrap();
            let (created, _) = service.create(request).await.expect("create");
            let request = AppendRequest {
                session_id: created.session_id,
                message: Some(user_text(text)),
                custom: None,
                parent_id: None,
                entry_id: None,
                origin: None,
                sender: None,
            };
            service.append(request, false).await.expect("append");
        }
        let search = async || {
            let request = serde_json::json!({ "query": "walrus" });
            let found = service
                .search(serde_json::from_value(request).expect("request"))
                .await
                .expect("search");
            serde_json::to_value(found).expect("json")
        };
        let whole = search().await;
        assert_eq!(whole["results"].as_array().map(Vec::len), Some(1));

        for cached in service.search_docs.lock().unwrap().docs.values_mut() {
            cached.doc.drop_texts();
        }
        assert_eq!(search().await, whole);
        let docs = service.search_docs.lock().unwrap();
        let with_texts = docs.docs.values().filter(|c| c.doc.has_texts()).count();
        assert_eq!(with_texts, 1, "the other can't match, and isn't read");
    }

    /// Lowering `search_cache_mb` by a reload trims the cached docs on the
    /// next search, even when every session it visits is a cache hit.
    #[tokio::test]
    async fn a_lowered_search_cache_cap_trims_on_the_next_search() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        let service = SessionService::with_config_cell(store, cell.clone());
        for text in ["walrus one", "walrus two"] {
            let (created, _) = service
                .create(serde_json::from_value(serde_json::json!({})).unwrap())
                .await
                .expect("create");
            service
                .append(
                    AppendRequest {
                        session_id: created.session_id,
                        message: Some(user_text(text)),
                        custom: None,
                        parent_id: None,
                        entry_id: None,
                        origin: None,
                        sender: None,
                    },
                    false,
                )
                .await
                .expect("append");
        }
        let cached = |service: &SessionService| service.search_docs.lock().unwrap().docs.len();
        assert_eq!(search_ids(&service, "walrus").await.len(), 2);
        assert_eq!(cached(&service), 2);

        let lowered = WorkerConfig {
            search_cache_mb: 0,
            ..WorkerConfig::default()
        };
        *cell.write().await = Arc::new(lowered);
        // Every doc is a hit now: nothing is built or inserted.
        assert_eq!(search_ids(&service, "walrus").await.len(), 2);
        assert_eq!(cached(&service), 1, "the lowered cap was not applied");
    }

    async fn search_ids(service: &SessionService, query: &str) -> Vec<String> {
        service
            .search(SearchRequest {
                query: query.into(),
                limit: None,
                kinds: None,
                roots: None,
                archived: None,
                count_archived: None,
                origin: None,
                searcher: None,
            })
            .await
            .expect("search")
            .results
            .into_iter()
            .map(|hit| hit.session_id)
            .collect()
    }

    /// An edit in the same millisecond keeps `updated_at` and
    /// `message_count`, so the stamp alone would serve the text from before
    /// it; the write generation is what makes the next search re-read.
    #[tokio::test]
    async fn search_sees_an_edit_made_in_the_same_millisecond() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let service = SessionService::with_parts(
            store,
            Arc::new(UuidIds),
            Arc::new(FrozenClock),
            &WorkerConfig::default(),
        );
        let (created, _) = service
            .create(CreateRequest {
                title: Some("notes".into()),
                description: None,
                kind: None,
                harness: None,
                metadata: None,
            })
            .await
            .expect("create");
        let id = created.session_id;
        let (appended, _) = service
            .append(
                AppendRequest {
                    session_id: id.clone(),
                    message: Some(user_text("the walrus plan")),
                    custom: None,
                    parent_id: None,
                    entry_id: None,
                    origin: None,
                    sender: None,
                },
                false,
            )
            .await
            .expect("append");
        assert_eq!(
            search_ids(&service, "walrus").await,
            std::slice::from_ref(&id)
        );

        service
            .update_message(
                UpdateMessageRequest {
                    session_id: id.clone(),
                    entry_id: appended.entry_id,
                    content: vec![ContentBlock::Text {
                        text: "the narwhal plan".into(),
                    }],
                    details: None,
                    usage: None,
                    stop_reason: None,
                    streaming: false,
                    timestamp: None,
                    provider: None,
                    model: None,
                    expected_revision: None,
                    origin: None,
                },
                false,
            )
            .await
            .expect("update");
        assert_eq!(search_ids(&service, "narwhal").await, [id]);
        assert!(search_ids(&service, "walrus").await.is_empty());
    }

    /// `details` nested deeper than the JSON parser reads back is refused
    /// as an invalid request; storing it panicked when the entry was
    /// written.
    #[tokio::test]
    async fn update_message_refuses_details_too_deep_to_read_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let service = SessionService::new(store, &WorkerConfig::default());
        let (created, _) = service
            .create(serde_json::from_value(serde_json::json!({})).unwrap())
            .await
            .expect("create");
        let result: AgentMessage = serde_json::from_value(serde_json::json!({
            "role": "function_result", "function_call_id": "c", "function_id": "f",
            "timestamp": 1, "content": []
        }))
        .unwrap();
        let (appended, _) = service
            .append(
                serde_json::from_value(serde_json::json!({
                    "session_id": created.session_id, "message": result
                }))
                .unwrap(),
                false,
            )
            .await
            .expect("append");
        let mut deep = serde_json::json!(1);
        for _ in 0..=crate::types::MAX_RAW_JSON_DEPTH {
            deep = serde_json::json!([deep]);
        }
        let mut request: UpdateMessageRequest = serde_json::from_value(serde_json::json!({
            "session_id": created.session_id, "entry_id": appended.entry_id, "content": []
        }))
        .unwrap();
        request.details = Some(deep);

        let refused = service.update_message(request, false).await;
        assert!(
            matches!(refused, Err(SessionError::InvalidRequest(_))),
            "{refused:?}"
        );
    }

    /// The final write records the real stop reason and ends the stream,
    /// in the store and on the event; `streaming: true` reopens it; both
    /// fields refuse a non-assistant entry.
    #[tokio::test]
    async fn update_message_ends_and_reopens_a_stream() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let service = SessionService::new(store, &WorkerConfig::default());
        let (created, _) = service
            .create(CreateRequest {
                title: None,
                description: None,
                kind: None,
                harness: None,
                metadata: None,
            })
            .await
            .expect("create");
        let id = created.session_id;
        let assistant: AgentMessage = serde_json::from_value(serde_json::json!({
            "role": "assistant", "content": [], "stop_reason": "end",
            "streaming": true, "model": "m", "provider": "p", "timestamp": 1
        }))
        .unwrap();
        let mut entry_ids = vec![];
        for message in [assistant, user_text("hi")] {
            let (appended, _) = service
                .append(
                    AppendRequest {
                        session_id: id.clone(),
                        message: Some(message),
                        custom: None,
                        parent_id: None,
                        entry_id: None,
                        origin: None,
                        sender: None,
                    },
                    false,
                )
                .await
                .expect("append");
            entry_ids.push(appended.entry_id);
        }
        let update = |entry_id: &str, stop_reason, streaming| UpdateMessageRequest {
            session_id: id.clone(),
            entry_id: entry_id.into(),
            content: vec![],
            details: None,
            usage: None,
            stop_reason,
            streaming,
            timestamp: None,
            provider: None,
            model: None,
            expected_revision: None,
            origin: None,
        };
        let stored = |entry: SessionEntry| match entry {
            SessionEntry::Message { message, .. } => serde_json::to_value(*message).unwrap(),
            other => panic!("{other:?}"),
        };
        let get = || GetMessageRequest {
            session_id: id.clone(),
            entry_id: entry_ids[0].clone(),
            include_image_data: None,
        };

        let (_, events) = service
            .update_message(
                update(&entry_ids[0], Some(crate::types::StopReason::Length), false),
                true,
            )
            .await
            .expect("final write");
        let SessionEvent::MessageUpdated(event) = &events[0].event else {
            panic!("{:?}", events[0].event);
        };
        let on_event = serde_json::to_value(&event.message).unwrap();
        assert_eq!(on_event["stop_reason"], "length");
        assert!(on_event.get("streaming").is_none());
        let message = stored(service.get_message(get()).await.unwrap().unwrap().entry);
        assert_eq!(message["stop_reason"], "length");
        assert!(message.get("streaming").is_none());

        service
            .update_message(update(&entry_ids[0], None, true), false)
            .await
            .expect("reopen");
        let message = stored(service.get_message(get()).await.unwrap().unwrap().entry);
        assert_eq!(message["streaming"], true);

        for (stop_reason, streaming) in [(Some(crate::types::StopReason::End), false), (None, true)]
        {
            let err = service
                .update_message(update(&entry_ids[1], stop_reason, streaming), false)
                .await
                .expect_err("a user entry has no stream");
            assert!(matches!(err, SessionError::InvalidEntryKind(_)), "{err}");
        }
    }

    /// A reply appended before the router resolved its provider gets the
    /// served provider and model on the final write; an empty value keeps
    /// the stored one; a user entry refuses both.
    #[tokio::test]
    async fn update_message_records_who_served_the_reply() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let service = SessionService::new(store, &WorkerConfig::default());
        let (created, _) = service
            .create(CreateRequest {
                title: None,
                description: None,
                kind: None,
                harness: None,
                metadata: None,
            })
            .await
            .expect("create");
        let id = created.session_id;
        let placeholder: AgentMessage = serde_json::from_value(serde_json::json!({
            "role": "assistant", "content": [], "stop_reason": "end",
            "streaming": true, "model": "claude-code/claude-opus", "provider": "",
            "timestamp": 1
        }))
        .unwrap();
        let mut entry_ids = vec![];
        for message in [placeholder, user_text("hi")] {
            let (appended, _) = service
                .append(
                    AppendRequest {
                        session_id: id.clone(),
                        message: Some(message),
                        custom: None,
                        parent_id: None,
                        entry_id: None,
                        origin: None,
                        sender: None,
                    },
                    false,
                )
                .await
                .expect("append");
            entry_ids.push(appended.entry_id);
        }
        let update = |entry_id: &str, provider: &str, model: &str| UpdateMessageRequest {
            session_id: id.clone(),
            entry_id: entry_id.into(),
            content: vec![],
            details: None,
            usage: None,
            stop_reason: Some(crate::types::StopReason::End),
            streaming: false,
            timestamp: None,
            provider: Some(provider.into()),
            model: Some(model.into()),
            expected_revision: None,
            origin: None,
        };
        let service = &service;
        let stored = || {
            let get = GetMessageRequest {
                session_id: id.clone(),
                entry_id: entry_ids[0].clone(),
                include_image_data: None,
            };
            async move {
                match service.get_message(get).await.unwrap().unwrap().entry {
                    SessionEntry::Message { message, .. } => {
                        serde_json::to_value(*message).unwrap()
                    }
                    other => panic!("{other:?}"),
                }
            }
        };

        service
            .update_message(update(&entry_ids[0], "claude-code", "claude-opus"), false)
            .await
            .expect("final write");
        let message = stored().await;
        assert_eq!(message["provider"], "claude-code");
        assert_eq!(message["model"], "claude-opus");

        service
            .update_message(update(&entry_ids[0], "", ""), false)
            .await
            .expect("empty keeps");
        let message = stored().await;
        assert_eq!(message["provider"], "claude-code");
        assert_eq!(message["model"], "claude-opus");

        let mut on_user = update(&entry_ids[1], "claude-code", "m");
        on_user.stop_reason = None;
        let err = service
            .update_message(on_user, false)
            .await
            .expect_err("a user entry has no provider");
        assert!(matches!(err, SessionError::InvalidEntryKind(_)), "{err}");
    }

    #[tokio::test]
    async fn search_refuses_an_oversized_query() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let service = SessionService::new(store, &WorkerConfig::default());
        let err = service
            .search(SearchRequest {
                query: "word ".repeat(40),
                limit: None,
                kinds: None,
                roots: None,
                archived: None,
                count_archived: None,
                origin: None,
                searcher: None,
            })
            .await
            .expect_err("17+ words are refused");
        assert!(matches!(err, SessionError::InvalidRequest(_)), "{err}");
    }

    /// A clock one millisecond further on every read, so later sessions are
    /// newer.
    struct TickClock(std::sync::atomic::AtomicI64);
    impl Clock for TickClock {
        fn now_ms(&self) -> i64 {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn ticking_service(dir: &tempfile::TempDir) -> SessionService {
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        SessionService::with_parts(
            store,
            Arc::new(UuidIds),
            Arc::new(TickClock(std::sync::atomic::AtomicI64::new(1_000))),
            &WorkerConfig::default(),
        )
    }

    fn bank(name: &str) -> JsonMap {
        serde_json::json!({ "memory_bank": name })
            .as_object()
            .expect("object")
            .clone()
    }

    /// A session titled `title` holding one `(person, answer, bank)`
    /// exchange per row, each answer stamped `{memory_bank, turn_id}`.
    async fn stamped_session(
        service: &SessionService,
        title: &str,
        exchanges: &[(&str, &str, &str)],
    ) -> String {
        let (created, _) = service
            .create(CreateRequest {
                title: Some(title.into()),
                description: None,
                kind: None,
                harness: None,
                metadata: None,
            })
            .await
            .expect("create");
        let id = created.session_id;
        for (turn, &(person, answer, name)) in exchanges.iter().enumerate() {
            let mut origin = bank(name);
            origin.insert("turn_id".into(), format!("t{turn}").into());
            let answer = AgentMessage::Assistant {
                content: vec![ContentBlock::Text {
                    text: answer.into(),
                }],
                stop_reason: crate::types::StopReason::End,
                native_stop_reason: None,
                error_message: None,
                error_kind: None,
                warnings: None,
                usage: None,
                agent: None,
                model: "m".into(),
                provider: "p".into(),
                timestamp: 1_000,
                streaming: false,
            };
            for (message, origin) in [(user_text(person), None), (answer, Some(origin))] {
                service
                    .append(
                        AppendRequest {
                            session_id: id.clone(),
                            message: Some(message),
                            custom: None,
                            parent_id: None,
                            entry_id: None,
                            origin,
                            sender: None,
                        },
                        false,
                    )
                    .await
                    .expect("append");
            }
        }
        id
    }

    async fn search_in(
        service: &SessionService,
        query: &str,
        limit: Option<usize>,
        origin: Option<JsonMap>,
    ) -> Vec<SearchHit> {
        service
            .search(SearchRequest {
                query: query.into(),
                limit,
                kinds: None,
                roots: None,
                archived: None,
                count_archived: None,
                origin,
                searcher: None,
            })
            .await
            .expect("search")
            .results
    }

    #[tokio::test]
    async fn an_origin_filter_returns_only_its_messages_with_proof() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let mixed = stamped_session(
            &service,
            "notes",
            &[
                ("the walrus plan", "noted", "a"),
                ("the walrus budget", "noted", "b"),
            ],
        )
        .await;
        stamped_session(&service, "other", &[("a walrus elsewhere", "ok", "c")]).await;

        let hits = search_in(&service, "walrus", None, Some(bank("b"))).await;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, mixed);
        assert_eq!(hits[0].matched_in, MatchedIn::Content);
        let snippet = hits[0].snippet.as_ref().expect("snippet");
        assert_eq!(snippet.text, "the walrus budget");
        assert_eq!(snippet.origin, Some(bank("b")), "only the filter's keys");

        assert!(
            search_in(&service, "walrus", None, Some(bank("z")))
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_pull_request_finds_its_chat_before_the_ones_that_only_name_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let link = "https://github.com/acme/shop/pull/2616";
        let linked = stamped_session(&service, "till", &[("ship it", link, "a")]).await;
        let named = stamped_session(&service, "notes", &[("after #2616", "ok", "b")]).await;
        stamped_session(&service, "ports", &[("port 2616", "ok", "c")]).await;

        let hits = search_in(&service, "#2616", None, None).await;
        let ids: Vec<&str> = hits.iter().map(|h| h.session_id.as_str()).collect();
        assert_eq!(ids, [&linked, &named], "the newer chat comes second");
        let wire = serde_json::to_value(&hits).expect("serialize");
        assert_eq!(wire[0]["matched_in"], "pull_request");
        assert_eq!(
            wire[0]["pull_request"],
            serde_json::json!({
                "repo": "acme/shop", "number": 2616, "url": link, "source": "mentioned"
            })
        );
        assert_eq!(wire[1]["matched_in"], "content");
        assert!(wire[1].get("pull_request").is_none(), "{wire}");
    }

    /// Prevents: a chat that made a pull request found only as one that names
    /// it, or not at all, since a search reads no other results of functions.
    #[tokio::test]
    async fn a_chat_finds_the_pull_request_it_created_among_its_results() {
        use crate::search::PullRequestSource::{Created, Mentioned};
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let link = "https://github.com/acme/shop/pull/2616";
        let mut created = Vec::new();
        for (title, function_id, arguments) in [
            ("direct", "github::pr::create", serde_json::json!({})),
            (
                "wrapped",
                "agent_call",
                serde_json::json!({ "function": "github::pr::create" }),
            ),
        ] {
            let id = stamped_session(&service, title, &[("ship it", "on it", "a")]).await;
            let call = |id: &str, function_id: &str, arguments: serde_json::Value| {
                serde_json::json!({
                    "type": "function_call", "id": id, "function_id": function_id,
                    "arguments": arguments,
                })
            };
            let asks = |calls: Vec<serde_json::Value>| {
                serde_json::json!({
                    "role": "assistant", "content": calls, "stop_reason": "function_call",
                    "model": "m", "provider": "p", "timestamp": 1_000,
                })
            };
            let result = |id: &str, function_id: &str, url: &str| {
                serde_json::json!({
                    "role": "function_result", "function_call_id": id,
                    "function_id": function_id, "content": [], "details": { "url": url },
                    "is_error": false, "timestamp": 1_000,
                })
            };
            let elsewhere = "https://github.com/acme/shop/pull/7";
            let messages = [
                asks(vec![call("c0", "github::pr::list", serde_json::json!({}))]),
                result("c0", "github::pr::list", elsewhere),
                asks(vec![call("c1", function_id, arguments)]),
                // Another agent's message may come before the answer.
                asks(vec![call("c2", "github::pr::list", serde_json::json!({}))]),
                result("c2", "github::pr::list", elsewhere),
                result("c1", "github::pr::create", link),
            ];
            for (n, message) in messages.into_iter().enumerate() {
                let request = AppendRequest {
                    session_id: id.clone(),
                    message: Some(serde_json::from_value(message).expect("message")),
                    custom: None,
                    parent_id: None,
                    // The store lists them by id: each answer before its call.
                    entry_id: Some(format!("e{}", 9 - n)),
                    origin: None,
                    sender: None,
                };
                service.append(request, false).await.expect("append");
            }
            created.push(id);
        }
        // A fork has the result as a copy, under ids of its own.
        let mut forks = Vec::new();
        for title in ["fork", "another fork", "a third"] {
            let (forked, _) = service
                .fork(ForkRequest {
                    session_id: created[0].clone(),
                    entry_id: "e4".into(),
                    title: Some(title.into()),
                })
                .await
                .expect("fork");
            forks.insert(0, (forked.session_id, Some(Mentioned), false));
        }
        let named = stamped_session(&service, "till", &[("look", link, "b")]).await;

        let found = async || {
            let hits = search_in(&service, "#2616", None, None).await;
            let of = |hit: &SearchHit| {
                let source = hit.pull_request.as_ref().map(|pr| pr.source);
                (hit.session_id.clone(), source, hit.snippet.is_some())
            };
            hits.iter().map(of).collect::<Vec<_>>()
        };
        let mut expected = vec![
            (created[1].clone(), Some(Created), false),
            (created[0].clone(), Some(Created), false),
            (named, Some(Mentioned), true),
        ];
        expected.extend(forks);
        assert_eq!(found().await, expected);
        assert!(search_in(&service, "#7", None, None).await.is_empty());

        // Also once the texts were dropped: only the one with a message to
        // show is read again.
        for cached in service.search_docs.lock().unwrap().docs.values_mut() {
            cached.doc.drop_texts();
        }
        assert_eq!(found().await, expected);
        let docs = service.search_docs.lock().unwrap();
        let with_texts = docs.docs.values().filter(|c| c.doc.has_texts()).count();
        assert_eq!(with_texts, 1);
    }

    fn on_branch(branch: &str) -> serde_json::Value {
        serde_json::json!({
            "fs_scope": { "root": "/work/shop" },
            "git": { "folder": "/work/shop", "root": "/work/shop", "branch": branch, "head": "c" },
        })
    }

    fn found(hits: &[SearchHit]) -> Vec<(&str, MatchedIn)> {
        hits.iter()
            .map(|hit| (hit.title.as_str(), hit.matched_in))
            .collect()
    }

    #[tokio::test]
    async fn a_branch_finds_its_chat_and_an_everyday_word_buries_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let none = serde_json::json!({});
        session_with(&service, "The main menu", none.clone(), &[]).await;
        session_with(
            &service,
            "said",
            none.clone(),
            &["the main fix", "login, then fix"],
        )
        .await;
        session_with(&service, "Review feat/login-fix", none, &[]).await;
        session_with(&service, "on it", on_branch("feat/login-fix"), &[]).await;
        for title in ["newer", "newest"] {
            session_with(&service, title, on_branch("main"), &["hello"]).await;
        }

        let hits = search_in(&service, "main", None, None).await;
        let expected = [
            ("The main menu", MatchedIn::Title),
            ("said", MatchedIn::Content),
            ("newest", MatchedIn::Branch),
            ("newer", MatchedIn::Branch),
        ];
        assert_eq!(found(&hits), expected);

        let hits = search_in(&service, "Feat/Login-fix", None, None).await;
        let expected = [
            ("on it", MatchedIn::Branch),
            ("Review feat/login-fix", MatchedIn::Title),
        ];
        assert_eq!(found(&hits), expected);
        let wire = serde_json::to_value(&hits).expect("serialize");
        assert!(wire[0].get("snippet").is_none(), "{wire}");
        assert_eq!(wire[0]["matched_in"], "branch");
        assert_eq!(wire[0]["branch"], "feat/login-fix");
        assert!(wire[1].get("branch").is_none(), "{wire}");

        let hits = search_in(&service, "login-fix", None, None).await;
        let expected = [
            ("Review feat/login-fix", MatchedIn::Title),
            ("on it", MatchedIn::Branch),
            ("said", MatchedIn::Content),
        ];
        assert_eq!(found(&hits), expected);
    }

    /// `sign-in` is a word too: who wrote about it comes before who only works
    /// on a branch named after it.
    #[tokio::test]
    async fn a_message_with_the_query_beats_a_part_of_a_branch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let none = serde_json::json!({});
        session_with(&service, "asked", none.clone(), &["the sign-in page"]).await;
        session_with(&service, "loose", none, &["sign here, then in"]).await;
        session_with(&service, "on it", on_branch("feat/sign-in"), &["hello"]).await;
        let hits = search_in(&service, "sign-in", None, None).await;
        let expected = [
            ("asked", MatchedIn::Content),
            ("on it", MatchedIn::Branch),
            ("loose", MatchedIn::Content),
        ];
        assert_eq!(found(&hits), expected);
    }

    #[tokio::test]
    async fn a_branch_hit_keeps_the_message_its_words_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let said = ["hello", "a feat: the login gets a fix"];
        session_with(&service, "on it", on_branch("feat/login-fix"), &said).await;
        let hits = search_in(&service, "feat/login-fix", None, None).await;
        assert_eq!(found(&hits), [("on it", MatchedIn::Branch)]);
        assert_eq!(hits[0].branch.as_deref(), Some("feat/login-fix"));
        assert_eq!(hits[0].snippet.as_ref().expect("snippet").text, said[1]);
        assert_eq!(hits[0].match_count, Some(1));
    }

    #[tokio::test]
    async fn a_fork_leaves_its_sources_branch_with_the_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let id = session_with(&service, "source", on_branch("fix/till"), &["hello"]).await;
        let said = search_in(&service, "hello", None, None).await;
        let (fork, _) = service
            .fork(ForkRequest {
                session_id: id,
                entry_id: said[0].snippet.as_ref().expect("snippet").entry_id.clone(),
                title: Some("fork".into()),
            })
            .await
            .expect("fork");
        let hits = search_in(&service, "fix/till", None, None).await;
        assert_eq!(hits.len(), 2, "in the same folder it is on the same branch");
        service
            .patch_meta(PatchMetaRequest {
                session_id: fork.session_id,
                title: None,
                description: None,
                set: serde_json::json!({ "fs_scope": { "root": "/work/shop-2" } })
                    .as_object()
                    .cloned(),
                unset: None,
                touch: None,
            })
            .await
            .expect("patch");
        let hits = search_in(&service, "fix/till", None, None).await;
        assert_eq!(found(&hits), [("source", MatchedIn::Branch)]);
    }

    /// The branch changes with no new message and no new `updated_at`, so a
    /// cached one would stay.
    #[tokio::test]
    async fn a_branch_is_read_live_and_never_under_an_origin_filter() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let id = stamped_session(&service, "notes", &[("hello", "hi", "a")]).await;
        assert!(search_in(&service, "fix/till", None, None).await.is_empty());
        service
            .patch_meta(PatchMetaRequest {
                session_id: id,
                title: None,
                description: None,
                set: on_branch("fix/till").as_object().cloned(),
                unset: None,
                touch: Some(false),
            })
            .await
            .expect("patch");
        let hits = search_in(&service, "fix/till", None, None).await;
        assert_eq!(found(&hits), [("notes", MatchedIn::Branch)]);
        let scoped = search_in(&service, "fix/till", None, Some(bank("a"))).await;
        assert!(scoped.is_empty());
    }

    #[tokio::test]
    async fn a_title_only_match_is_excluded_under_a_filter() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        stamped_session(&service, "walrus", &[("hello", "hi", "a")]).await;
        assert_eq!(search_in(&service, "walrus", None, None).await.len(), 1);
        assert!(
            search_in(&service, "walrus", None, Some(bank("a")))
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn the_filter_applies_before_the_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let old = stamped_session(&service, "s", &[("the walrus plan", "ok", "a")]).await;
        for _ in 0..3 {
            stamped_session(&service, "s", &[("the walrus plan", "ok", "b")]).await;
        }
        let hits = search_in(&service, "walrus", Some(1), Some(bank("a"))).await;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, old);
    }

    #[tokio::test]
    async fn an_empty_or_absent_filter_is_no_filter() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        stamped_session(&service, "walrus", &[("hello", "hi", "a")]).await;
        stamped_session(&service, "notes", &[("the walrus plan", "ok", "b")]).await;
        let json = |hits: Vec<SearchHit>| serde_json::to_value(hits).expect("serialize");
        let none = json(search_in(&service, "walrus", None, None).await);
        let empty = json(search_in(&service, "walrus", None, Some(JsonMap::new())).await);
        assert_eq!(none, empty);
        assert_eq!(none.as_array().map(Vec::len), Some(2));
        assert!(!none.to_string().contains("\"origin\""), "{none}");
    }

    /// A session titled `title` with `metadata`, holding one message per
    /// text (a person's); returns its id.
    async fn session_with(
        service: &SessionService,
        title: &str,
        metadata: serde_json::Value,
        texts: &[&str],
    ) -> String {
        let (created, _) = service
            .create(CreateRequest {
                title: Some(title.into()),
                description: None,
                kind: None,
                harness: None,
                metadata: metadata.as_object().cloned(),
            })
            .await
            .expect("create");
        for text in texts {
            service
                .append(
                    AppendRequest {
                        session_id: created.session_id.clone(),
                        message: Some(user_text(text)),
                        custom: None,
                        parent_id: None,
                        entry_id: None,
                        origin: None,
                        sender: None,
                    },
                    false,
                )
                .await
                .expect("append");
        }
        created.session_id
    }

    fn hit<'a>(hits: &'a [SearchHit], id: &str) -> &'a SearchHit {
        hits.iter()
            .find(|hit| hit.session_id == id)
            .unwrap_or_else(|| panic!("no hit for {id}"))
    }

    #[tokio::test]
    async fn hit_of_subagent_has_parent_root_relation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let root = session_with(
            &service,
            "Lint, TODOs and Node LTS",
            serde_json::json!({}),
            &["check the tsconfig target"],
        )
        .await;
        let child = session_with(
            &service,
            "Node 26 EOL",
            serde_json::json!({"parent_session_id": root, "spawned_by": "agent", "depth": 1}),
            &["Node 26 EOL: your TSCONFIG targets ES2022"],
        )
        .await;
        let grandchild = session_with(
            &service,
            "Read the tsconfig",
            serde_json::json!({"parent_session_id": child, "spawned_by": "agent", "depth": 2}),
            &["the tsconfig extends a base"],
        )
        .await;
        let hits = search_in(&service, "tsconfig", None, None).await;
        assert_eq!(hits.len(), 3);
        let child_hit = hit(&hits, &child);
        assert_eq!(child_hit.parent_session_id.as_deref(), Some(root.as_str()));
        assert_eq!(child_hit.root_session_id, root);
        assert_eq!(child_hit.relation, Some(search_fn::Relation::Subagent));
        let grandchild_hit = hit(&hits, &grandchild);
        assert_eq!(
            grandchild_hit.parent_session_id.as_deref(),
            Some(child.as_str())
        );
        assert_eq!(grandchild_hit.root_session_id, root);
        let wire = serde_json::to_value(child_hit).expect("serialize");
        assert_eq!(wire["relation"], "subagent");

        // A parent without `spawned_by` or `side_chat_of`: no relation, the
        // parent still named; `roots: true` keeps it, as before.
        let linked = session_with(
            &service,
            "Linked notes",
            serde_json::json!({"parent_session_id": root}),
            &["the linked tsconfig notes"],
        )
        .await;
        let hits = search_in(&service, "linked tsconfig", None, None).await;
        let linked_hit = hit(&hits, &linked);
        assert_eq!(linked_hit.parent_session_id.as_deref(), Some(root.as_str()));
        assert_eq!(linked_hit.root_session_id, root);
        assert_eq!(linked_hit.relation, None);
        let wire = serde_json::to_value(linked_hit).expect("serialize");
        assert!(wire.get("relation").is_none(), "{wire}");

        // `roots: true` still leaves the subagents out.
        let roots = service
            .search(SearchRequest {
                query: "tsconfig".into(),
                limit: None,
                kinds: None,
                roots: Some(true),
                archived: None,
                count_archived: None,
                origin: None,
                searcher: None,
            })
            .await
            .expect("search")
            .results;
        let ids: Vec<&str> = roots.iter().map(|hit| hit.session_id.as_str()).collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert!(ids.contains(&root.as_str()) && ids.contains(&linked.as_str()));
    }

    /// A ← B ← C with B deleted: C's walk stops at its unknown parent, so C
    /// is its own root (A is out of reach) and still names B as its parent.
    #[tokio::test]
    async fn middle_ancestor_deleted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let a = session_with(&service, "A", serde_json::json!({}), &["start"]).await;
        let b = session_with(
            &service,
            "B",
            serde_json::json!({"parent_session_id": a, "spawned_by": "agent"}),
            &["middle"],
        )
        .await;
        let c = session_with(
            &service,
            "C",
            serde_json::json!({"parent_session_id": b, "spawned_by": "agent"}),
            &["the walrus at the bottom"],
        )
        .await;
        let hits = search_in(&service, "walrus", None, None).await;
        assert_eq!(hit(&hits, &c).root_session_id, a);
        service
            .delete(DeleteRequest {
                session_id: b.clone(),
            })
            .await
            .expect("delete");
        let hits = search_in(&service, "walrus", None, None).await;
        let c_hit = hit(&hits, &c);
        assert_eq!(c_hit.root_session_id, c);
        assert_eq!(c_hit.parent_session_id.as_deref(), Some(b.as_str()));
        assert_eq!(c_hit.relation, Some(search_fn::Relation::Subagent));
    }

    #[tokio::test]
    async fn hit_of_side_chat_has_side_chat_relation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let root = session_with(
            &service,
            "Retry policy per hook",
            serde_json::json!({}),
            &["hello"],
        )
        .await;
        let side = session_with(
            &service,
            "In one sentence",
            serde_json::json!({"side_chat_of": root}),
            &["why is the walrus retry linear"],
        )
        .await;
        let hits = search_in(&service, "walrus", None, None).await;
        let side_hit = hit(&hits, &side);
        assert_eq!(side_hit.parent_session_id.as_deref(), Some(root.as_str()));
        assert_eq!(side_hit.root_session_id, root);
        assert_eq!(side_hit.relation, Some(search_fn::Relation::SideChat));
        let wire = serde_json::to_value(side_hit).expect("serialize");
        assert_eq!(wire["relation"], "side_chat");
    }

    #[tokio::test]
    async fn hit_of_root_has_null_parent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let root = session_with(
            &service,
            "Webhook retries",
            serde_json::json!({}),
            &["the walrus webhook"],
        )
        .await;
        let hits = search_in(&service, "walrus", None, None).await;
        let wire = serde_json::to_value(hit(&hits, &root)).expect("serialize");
        assert_eq!(wire["parent_session_id"], serde_json::Value::Null);
        assert_eq!(wire["root_session_id"], root.as_str());
        assert!(wire.get("relation").is_none(), "{wire}");

        // A subagent whose parent is unknown, or gone, is its own root.
        let orphan = session_with(
            &service,
            "Orphan",
            serde_json::json!({"spawned_by": "agent"}),
            &["a walrus alone"],
        )
        .await;
        let gone = session_with(
            &service,
            "Gone parent",
            serde_json::json!({"parent_session_id": "deleted-session", "spawned_by": "agent"}),
            &["a walrus left behind"],
        )
        .await;
        let hits = search_in(&service, "walrus", None, None).await;
        let orphan_hit = hit(&hits, &orphan);
        assert_eq!(orphan_hit.parent_session_id, None);
        assert_eq!(orphan_hit.root_session_id, orphan);
        assert_eq!(orphan_hit.relation, Some(search_fn::Relation::Subagent));
        let gone_hit = hit(&hits, &gone);
        assert_eq!(
            gone_hit.parent_session_id.as_deref(),
            Some("deleted-session")
        );
        assert_eq!(gone_hit.root_session_id, gone);
    }

    #[tokio::test]
    async fn deep_chain_capped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        // s0 <- s1 <- ... <- s10: the walk stops eight levels up, at s2.
        let mut chain = vec![session_with(&service, "s0", serde_json::json!({}), &["start"]).await];
        for level in 1..=10 {
            let parent = chain.last().cloned().expect("a parent");
            let text = if level == 10 { "the deep walrus" } else { "x" };
            chain.push(
                session_with(
                    &service,
                    &format!("s{level}"),
                    serde_json::json!({"parent_session_id": parent, "spawned_by": "agent"}),
                    &[text],
                )
                .await,
            );
        }
        let hits = search_in(&service, "walrus", None, None).await;
        assert_eq!(hit(&hits, &chain[10]).root_session_id, chain[2]);

        // A root_session_id in the metadata wins, on the hit or on the way up.
        let stamped = session_with(
            &service,
            "stamped",
            serde_json::json!({"parent_session_id": chain[9], "root_session_id": chain[0]}),
            &["a stamped walrus"],
        )
        .await;
        let below = session_with(
            &service,
            "below",
            serde_json::json!({"parent_session_id": stamped, "spawned_by": "agent"}),
            &["a walrus below"],
        )
        .await;
        let hits = search_in(&service, "walrus", None, None).await;
        assert_eq!(hit(&hits, &stamped).root_session_id, chain[0]);
        assert_eq!(hit(&hits, &below).root_session_id, chain[0]);

        // A parent cycle ends the walk instead of spinning.
        let (a, b) = ("cycle-a", "cycle-b");
        let meta = |id: &str, parent: &str| -> SessionMeta {
            serde_json::from_value(serde_json::json!({
                "session_id": id, "title": id, "description": "", "status": "idle",
                "metadata": { "parent_session_id": parent },
                "created_at": 1, "updated_at": 1, "message_count": 0
            }))
            .expect("meta")
        };
        let (meta_a, meta_b) = (meta(a, b), meta(b, a));
        let root = search_fn::root_of(&meta_a, |id| match id {
            "cycle-a" => Some(&meta_a),
            "cycle-b" => Some(&meta_b),
            _ => None,
        });
        assert_eq!(root, b);
    }

    #[tokio::test]
    async fn match_count_counts_messages() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let id = session_with(
            &service,
            "notes",
            serde_json::json!({}),
            &[
                "check the tsconfig target",
                "node is fine",
                "Node 26: the TSCONFIG target stays",
                "tsconfig node, once more",
                "the tsconfg nodes",
            ],
        )
        .await;
        // Whole words and word starts count ("nodes" for "node"); a typo
        // ("tsconfg") does not.
        let hits = search_in(&service, "tsconfig node", None, None).await;
        assert_eq!(hit(&hits, &id).match_count, Some(2));
        let hits = search_in(&service, "tsconfig", None, None).await;
        assert_eq!(hit(&hits, &id).match_count, Some(3));
        let hits = search_in(&service, "nod", None, None).await;
        assert_eq!(hit(&hits, &id).match_count, Some(4));
        // A content hit by typos alone counts none.
        let typo = session_with(&service, "x", serde_json::json!({}), &["the walrsu plan"]).await;
        let hits = search_in(&service, "walrus", None, None).await;
        assert_eq!(hit(&hits, &typo).match_count, Some(0));

        // A title-only hit has none.
        let titled = session_with(&service, "walrus plans", serde_json::json!({}), &["hi"]).await;
        let hits = search_in(&service, "walrus", None, None).await;
        let wire = serde_json::to_value(hit(&hits, &titled)).expect("serialize");
        assert!(wire.get("match_count").is_none(), "{wire}");
    }

    #[tokio::test]
    async fn snippet_has_created_at() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let (created, _) = service
            .create(CreateRequest {
                title: Some("notes".into()),
                description: None,
                kind: None,
                harness: None,
                metadata: None,
            })
            .await
            .expect("create");
        let mut stamps = Vec::new();
        for text in ["hello", "the walrus plan"] {
            let (appended, _) = service
                .append(
                    AppendRequest {
                        session_id: created.session_id.clone(),
                        message: Some(user_text(text)),
                        custom: None,
                        parent_id: None,
                        entry_id: None,
                        origin: None,
                        sender: None,
                    },
                    false,
                )
                .await
                .expect("append");
            stamps.push(appended);
        }
        let hits = search_in(&service, "walrus", None, None).await;
        let snippet = hits[0].snippet.as_ref().expect("snippet");
        assert_eq!(snippet.entry_id, stamps[1].entry_id);
        assert_eq!(snippet.created_at, Some(stamps[1].timestamp));
        let wire = serde_json::to_value(&hits[0]).expect("serialize");
        assert_eq!(wire["snippet"]["created_at"], stamps[1].timestamp);
    }

    #[test]
    fn ordering_ties_break_by_id() {
        use std::cmp::Ordering;
        let key = |k, id| SortKey { k, u: 0, id };
        assert_eq!(
            cmp_in_order(&key(5, "a"), &key(5, "b"), ListOrder::CreatedAsc),
            Ordering::Less
        );
        assert_eq!(
            cmp_in_order(&key(5, "a"), &key(5, "b"), ListOrder::CreatedDesc),
            Ordering::Greater
        );
        assert_eq!(
            cmp_in_order(&key(4, "z"), &key(5, "a"), ListOrder::UpdatedDesc),
            Ordering::Greater
        );
        // archived_desc: the date, then updated_at, then the id.
        let archived = |k, u, id| SortKey { k, u, id };
        assert_eq!(
            cmp_in_order(
                &archived(9, 1, "a"),
                &archived(9, 2, "b"),
                ListOrder::ArchivedDesc
            ),
            Ordering::Greater
        );
        assert_eq!(
            cmp_in_order(
                &archived(i64::MIN, 9, "a"),
                &archived(1, 0, "b"),
                ListOrder::ArchivedDesc
            ),
            Ordering::Greater
        );
        assert_eq!(
            cmp_in_order(&key(10, "a"), &key(3, "b"), ListOrder::SizeDesc),
            Ordering::Less
        );
    }

    // ---------------------------------------------------------------------
    // Archive (chat-archive contract §1–§4)
    // ---------------------------------------------------------------------

    fn list_req(json: serde_json::Value) -> ListRequest {
        serde_json::from_value(json).expect("list request")
    }

    async fn list_ids(service: &SessionService, json: serde_json::Value) -> Vec<String> {
        let (resp, _) = service.list(list_req(json)).await.expect("list");
        resp.sessions
            .into_iter()
            .map(|s| s.meta.session_id)
            .collect()
    }

    async fn put_bytes(service: &SessionService, session_id: &str, len: usize) {
        service
            .put_attachment(PutAttachmentRequest {
                session_id: session_id.into(),
                name: "blob.bin".into(),
                mime: "application/octet-stream".into(),
                data: BASE64.encode(vec![1u8; len]),
            })
            .await
            .expect("put attachment");
    }

    /// A tree: `root` with a sub-agent, the sub-agent's own sub-agent and a
    /// side chat; plus an unrelated `other` conversation. Returns
    /// `(root, sub, subsub, side, other)`.
    async fn conversation_tree(
        service: &SessionService,
    ) -> (String, String, String, String, String) {
        let root = session_with(service, "root", serde_json::json!({}), &["plan"]).await;
        let sub = session_with(
            service,
            "sub",
            serde_json::json!({ "parent_session_id": root, "root_session_id": root, "spawned_by": "agent", "depth": 1 }),
            &["lint"],
        )
        .await;
        let subsub = session_with(
            service,
            "subsub",
            serde_json::json!({ "parent_session_id": sub, "root_session_id": root, "spawned_by": "agent", "depth": 2 }),
            &["deeper"],
        )
        .await;
        let side = session_with(
            service,
            "side",
            serde_json::json!({ "side_chat_of": root }),
            &["aside"],
        )
        .await;
        let other = session_with(service, "other", serde_json::json!({}), &["hello"]).await;
        (root, sub, subsub, side, other)
    }

    #[tokio::test]
    async fn archive_marks_the_root_keeps_updated_at_and_emits_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let (root, ..) = conversation_tree(&service).await;
        let before = service.get_meta(&root).await.unwrap().unwrap();

        let ((meta, changed), events) = service.archive(&root, None).await.expect("archive");
        assert!(changed);
        assert_eq!(events.len(), 1);
        assert_eq!(
            meta.updated_at, before.updated_at,
            "archive is not activity"
        );
        let at = archive::archived_at(&meta).expect("archived_at");
        let SessionEvent::MetaUpdated(event) = &events[0].event else {
            panic!("expected a meta update, got {:?}", events[0].event);
        };
        assert_eq!(
            event.metadata.as_ref().and_then(|m| m.get(ARCHIVED_AT_KEY)),
            Some(&serde_json::json!(at))
        );

        // Again: the first date stays, nothing is written or emitted.
        let ((again, changed), events) = service.archive(&root, None).await.expect("archive");
        assert!(!changed);
        assert!(events.is_empty());
        assert_eq!(archive::archived_at(&again), Some(at));

        let ((back, changed), events) = service.unarchive(&root).await.expect("unarchive");
        assert!(changed);
        assert_eq!(events.len(), 1);
        assert_eq!(archive::archived_at(&back), None);
        assert_eq!(back.updated_at, before.updated_at);
        let stored = service.get_meta(&root).await.unwrap().unwrap();
        assert_eq!(
            stored.metadata, before.metadata,
            "unarchive leaves the rest alone"
        );

        let ((_, changed), events) = service.unarchive(&root).await.expect("unarchive");
        assert!(!changed);
        assert!(events.is_empty());
    }

    /// Review (CodeRabbit 4923816922): the event's time is read under the
    /// session's write lock, so an archive that waited for another write
    /// never carries a time from before that write's commit.
    #[tokio::test]
    async fn archive_reads_the_clock_under_the_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let (root, ..) = conversation_tree(&service).await;
        for archiving in [true, false] {
            let guard = service.lock_session(&root).await;
            let write = async {
                if archiving {
                    service.archive(&root, None).await
                } else {
                    service.unarchive(&root).await
                }
            };
            let other_commit = async {
                // `write` is parked on the lock by now.
                tokio::task::yield_now().await;
                let committed_at = service.clock.now_ms();
                drop(guard);
                committed_at
            };
            let (result, committed_at) = tokio::join!(write, other_commit);
            let ((_, changed), events) = result.expect("archive write");
            assert!(changed);
            let SessionEvent::MetaUpdated(event) = &events[0].event else {
                panic!("expected a meta update, got {:?}", events[0].event);
            };
            assert!(
                event.timestamp > committed_at,
                "archiving={archiving}: event at {} predates the commit it waited for ({committed_at})",
                event.timestamp
            );
        }
    }

    #[tokio::test]
    async fn archive_refuses_children_and_unknown_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let (_, sub, _, side, _) = conversation_tree(&service).await;
        for child in [&sub, &side] {
            for result in [
                service.archive(child, None).await,
                service.unarchive(child).await,
            ] {
                let err = result.expect_err("a child is refused");
                assert!(matches!(err, SessionError::InvalidRequest(_)), "{err}");
                assert!(
                    err.to_string().contains("only a root conversation"),
                    "{err}"
                );
            }
        }
        let err = service
            .archive("s_missing", None)
            .await
            .expect_err("unknown");
        assert!(matches!(err, SessionError::NotFound(_)), "{err}");
    }

    #[tokio::test]
    async fn the_archived_filter_follows_the_tree() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let (root, sub, subsub, side, other) = conversation_tree(&service).await;
        service.archive(&root, None).await.expect("archive");

        let mut only = list_ids(&service, serde_json::json!({ "archived": "only" })).await;
        only.sort();
        let mut tree = vec![root.clone(), sub, subsub, side];
        tree.sort();
        assert_eq!(only, tree);
        assert_eq!(
            list_ids(&service, serde_json::json!({ "archived": "exclude" })).await,
            vec![other.clone()]
        );
        // `roots: true` reads only spawned_by: the side chat stays a row.
        let roots_only = list_ids(
            &service,
            serde_json::json!({ "archived": "only", "roots": true, "order": "created_asc" }),
        )
        .await;
        assert_eq!(roots_only.len(), 2);
        assert_eq!(roots_only[0], root);
        assert_eq!(
            list_ids(&service, serde_json::json!({})).await.len(),
            5,
            "the default is any"
        );
    }

    #[tokio::test]
    async fn a_cycle_of_parents_neither_loops_nor_archives() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let a = session_with(&service, "a", serde_json::json!({}), &[]).await;
        let b = session_with(
            &service,
            "b",
            serde_json::json!({ "parent_session_id": a }),
            &[],
        )
        .await;
        service
            .patch_meta(PatchMetaRequest {
                session_id: a.clone(),
                title: None,
                description: None,
                set: serde_json::json!({ "parent_session_id": b })
                    .as_object()
                    .cloned(),
                unset: None,
                touch: Some(false),
            })
            .await
            .expect("make a cycle");
        assert_eq!(
            list_ids(&service, serde_json::json!({ "archived": "exclude" }))
                .await
                .len(),
            2
        );
        assert!(
            list_ids(&service, serde_json::json!({ "archived": "only" }))
                .await
                .is_empty()
        );
        let sizes = service
            .sizes(SizesRequest {
                session_ids: vec![a.clone()],
            })
            .await
            .expect("sizes");
        assert_eq!(sizes.sizes[&a].sessions, 2);
    }

    #[tokio::test]
    async fn archived_desc_orders_by_date_then_updated_and_pages() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let mut ids = Vec::new();
        for title in ["a", "b", "c", "d"] {
            ids.push(session_with(&service, title, serde_json::json!({}), &[]).await);
        }
        let active = session_with(&service, "active", serde_json::json!({}), &[]).await;
        // b and c share a date: the newer updated_at (c) goes first.
        for (id, at) in [
            (&ids[0], 100),
            (&ids[1], 300),
            (&ids[2], 300),
            (&ids[3], 200),
        ] {
            service
                .archive(id, Some(at))
                .await
                .expect("archive at a past date");
        }
        let expected = vec![
            ids[2].clone(),
            ids[1].clone(),
            ids[3].clone(),
            ids[0].clone(),
            active,
        ];
        assert_eq!(
            list_ids(&service, serde_json::json!({ "order": "archived_desc" })).await,
            expected
        );
        let mut paged = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut req = serde_json::json!({ "order": "archived_desc", "limit": 2 });
            if let Some(c) = &cursor {
                req["cursor"] = serde_json::json!(c);
            }
            let (resp, _) = service.list(list_req(req)).await.expect("page");
            paged.extend(resp.sessions.into_iter().map(|s| s.meta.session_id));
            cursor = resp.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(paged, expected);
    }

    #[tokio::test]
    async fn size_desc_sizes_and_totals_cover_the_tree() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let (root, sub, _, side, other) = conversation_tree(&service).await;
        put_bytes(&service, &root, 30_000).await;
        put_bytes(&service, &sub, 20_000).await;
        put_bytes(&service, &side, 1_000).await;
        put_bytes(&service, &other, 40_000).await;
        service.archive(&root, None).await.expect("archive");
        service.archive(&other, None).await.expect("archive");

        let sizes = service
            .sizes(SizesRequest {
                session_ids: vec![root.clone(), sub.clone(), "s_missing".into()],
            })
            .await
            .expect("sizes")
            .sizes;
        assert_eq!(sizes.len(), 2, "an unknown id is left out");
        let tree = sizes[&root];
        assert_eq!(tree.sessions, 4);
        assert_eq!(tree.bytes, tree.transcript_bytes + tree.attachment_bytes);
        assert!(tree.attachment_bytes > 51_000, "{tree:?}");
        assert!(tree.transcript_bytes > 0);
        assert_eq!(sizes[&sub].sessions, 2);

        // root's tree (51 KB of attachments) outweighs other's 40 KB.
        let (resp, _) = service
            .list(list_req(serde_json::json!({
                "archived": "only", "roots": true, "order": "size_desc",
                "include_size": true, "include_totals": true, "limit": 1
            })))
            .await
            .expect("list");
        assert_eq!(resp.sessions.len(), 1);
        assert_eq!(resp.sessions[0].meta.session_id, root);
        assert_eq!(resp.sessions[0].size, Some(tree));
        let other_size = service
            .sizes(SizesRequest {
                session_ids: vec![other.clone()],
            })
            .await
            .expect("sizes")
            .sizes[&other];
        let totals = resp.totals.expect("totals");
        assert_eq!(totals.count, 3, "the side chat is a root row too");
        let (rows, _) = service
            .list(list_req(serde_json::json!({
                "archived": "only", "roots": true, "side_chats": false,
                "limit": 0, "include_totals": true, "include_size": true
            })))
            .await
            .expect("list");
        assert_eq!(
            rows.totals,
            Some(ListTotals {
                count: 2,
                bytes: Some(tree.bytes + other_size.bytes),
            }),
            "side_chats: false counts rows; the side chat's bytes stay in its root's tree"
        );
        assert_eq!(totals.bytes, Some(tree.bytes + other_size.bytes));
        let wire = serde_json::to_value(&resp.sessions[0]).expect("serialize");
        assert_eq!(wire["session_id"], serde_json::json!(root), "{wire}");
        assert_eq!(wire["size"]["sessions"], serde_json::json!(4), "{wire}");

        // The next page keeps the order the first page's sizes set.
        let (next, _) = service
            .list(list_req(serde_json::json!({
                "archived": "only", "roots": true, "order": "size_desc",
                "limit": 5, "cursor": resp.next_cursor.expect("more")
            })))
            .await
            .expect("next page");
        let next_ids: Vec<String> = next
            .sessions
            .into_iter()
            .map(|s| s.meta.session_id)
            .collect();
        assert_eq!(next_ids, vec![other.clone(), side.clone()]);

        // Without include_size there is no size anywhere.
        let (bare, _) = service
            .list(list_req(
                serde_json::json!({ "order": "size_desc", "include_totals": true }),
            ))
            .await
            .expect("list");
        assert!(bare.sessions.iter().all(|s| s.size.is_none()));
        assert_eq!(bare.totals.expect("totals").bytes, None);
        let wire = serde_json::to_value(&bare.sessions[0]).expect("serialize");
        assert!(wire.get("size").is_none(), "{wire}");
    }

    #[tokio::test]
    async fn limit_zero_with_totals_is_the_count_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let (root, ..) = conversation_tree(&service).await;
        let lone = session_with(&service, "lone", serde_json::json!({}), &[]).await;
        service.archive(&root, None).await.expect("archive");
        service.archive(&lone, None).await.expect("archive");
        let (resp, _) = service
            .list(list_req(serde_json::json!({
                "archived": "only", "roots": true, "limit": 0, "include_totals": true
            })))
            .await
            .expect("list");
        assert!(resp.sessions.is_empty());
        assert!(resp.next_cursor.is_none());
        assert_eq!(
            resp.totals,
            Some(ListTotals {
                count: 3,
                bytes: None
            })
        );
        // Without totals, 0 still clamps to one row, as before.
        let (resp, _) = service
            .list(list_req(serde_json::json!({ "limit": 0 })))
            .await
            .expect("list");
        assert_eq!(resp.sessions.len(), 1);
        assert!(resp.totals.is_none());
    }

    #[tokio::test]
    async fn search_filters_hits_by_their_tree() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let root = session_with(
            &service,
            "walrus",
            serde_json::json!({}),
            &["the walrus plan"],
        )
        .await;
        let sub = session_with(
            &service,
            "sub",
            serde_json::json!({ "parent_session_id": root, "spawned_by": "agent" }),
            &["walrus details"],
        )
        .await;
        let live = session_with(&service, "live", serde_json::json!({}), &["walrus live"]).await;
        service.archive(&root, None).await.expect("archive");
        let search = |archived: Option<ArchivedFilter>, count_archived, limit| {
            let service = &service;
            async move {
                let reply = service
                    .search(SearchRequest {
                        query: "walrus".into(),
                        limit,
                        kinds: None,
                        roots: None,
                        archived,
                        count_archived,
                        origin: None,
                        searcher: None,
                    })
                    .await
                    .expect("search");
                let mut ids: Vec<String> = reply
                    .results
                    .into_iter()
                    .map(|hit| hit.session_id)
                    .collect();
                ids.sort();
                (ids, reply.archived_matches)
            }
        };
        let exclude = Some(ArchivedFilter::Exclude);
        // Also where the archived matches alone would fill the limit.
        for limit in [None, Some(1)] {
            assert_eq!(
                search(exclude, Some(true), limit).await,
                (vec![live.clone()], Some(2))
            );
        }
        assert_eq!(
            search(exclude, None, None).await,
            (vec![live.clone()], None)
        );
        let mut archived = vec![root, sub];
        archived.sort();
        // Nothing is left out there, so nothing is counted.
        assert_eq!(
            search(Some(ArchivedFilter::Only), Some(true), None).await,
            (archived.clone(), None)
        );
        archived.push(live);
        archived.sort();
        for any in [None, Some(ArchivedFilter::Any)] {
            assert_eq!(
                search(any, Some(true), None).await,
                (archived.clone(), None)
            );
        }
    }

    /// P1: a whole-map write from a client holding an old copy neither
    /// unarchives nor re-archives.
    #[tokio::test]
    async fn set_meta_keeps_the_stored_archive_mark() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let id = session_with(&service, "c", serde_json::json!({ "model": "a" }), &[]).await;
        let ((archived, _), _) = service.archive(&id, None).await.expect("archive");
        let at = archive::archived_at(&archived).expect("archived");
        let set = |metadata: serde_json::Value| SetMetaRequest {
            session_id: id.clone(),
            title: None,
            description: None,
            metadata: metadata.as_object().cloned(),
        };
        let (resp, _) = service
            .set_meta(set(serde_json::json!({ "model": "b" })))
            .await
            .expect("set-meta");
        assert_eq!(archive::archived_at(&resp.meta), Some(at));
        assert_eq!(resp.meta.metadata.as_ref().unwrap()["model"], "b");

        service.unarchive(&id).await.expect("unarchive");
        let (resp, _) = service
            .set_meta(set(serde_json::json!({ "model": "c", "archived_at": at })))
            .await
            .expect("set-meta");
        assert_eq!(archive::archived_at(&resp.meta), None);
    }

    /// A whole-map write from a client that holds an old copy, or that has
    /// never heard of the key, leaves `context_kept` as it is; `patch-meta`
    /// changes it and removes it.
    #[tokio::test]
    async fn set_meta_keeps_what_is_kept_in_the_context() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let id = session_with(&service, "c", serde_json::json!({ "model": "a" }), &[]).await;
        let set = |metadata: serde_json::Value| SetMetaRequest {
            session_id: id.clone(),
            title: None,
            description: None,
            metadata: metadata.as_object().cloned(),
        };
        let patch = |set: serde_json::Value, unset: Option<Vec<String>>| PatchMetaRequest {
            session_id: id.clone(),
            title: None,
            description: None,
            set: set.as_object().cloned(),
            unset,
            touch: None,
        };
        let is = |meta: &SessionMeta, metadata: serde_json::Value| {
            assert_eq!(serde_json::json!(meta.metadata), metadata);
        };
        let (one, two) = (
            serde_json::json!([{ "kind": "note", "id": "n_1" }]),
            serde_json::json!([{ "kind": "note", "id": "n_1" }, { "kind": "note", "id": "n_2" }]),
        );

        // None is stored: the map of a client whose copy still has one
        // doesn't bring it back.
        let (resp, _) = service
            .set_meta(set(
                serde_json::json!({ "model": "b", "context_kept": one }),
            ))
            .await
            .expect("set-meta");
        is(&resp.meta, serde_json::json!({ "model": "b" }));

        let (resp, _) = service
            .patch_meta(patch(serde_json::json!({ "context_kept": two }), None))
            .await
            .expect("patch-meta");
        let stored = serde_json::json!({ "model": "b", "context_kept": two });
        is(&resp.meta, stored);

        // Without the key, and with another value: both as stored.
        for given in [
            serde_json::json!({ "model": "c" }),
            serde_json::json!({ "model": "c", "context_kept": one }),
            serde_json::json!({ "model": "c", "context_kept": null }),
        ] {
            let (resp, _) = service.set_meta(set(given)).await.expect("set-meta");
            let stored = serde_json::json!({ "model": "c", "context_kept": two });
            is(&resp.meta, stored);
        }

        let (resp, _) = service
            .patch_meta(patch(serde_json::json!({ "context_kept": one }), None))
            .await
            .expect("patch-meta");
        let stored = serde_json::json!({ "model": "c", "context_kept": one });
        is(&resp.meta, stored);
        let (resp, _) = service
            .patch_meta(patch(
                serde_json::json!({}),
                Some(vec!["context_kept".to_string()]),
            ))
            .await
            .expect("patch-meta");
        is(&resp.meta, serde_json::json!({ "model": "c" }));
    }

    #[tokio::test]
    async fn a_fork_of_an_archived_conversation_starts_active() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let id = session_with(
            &service,
            "c",
            serde_json::json!({ "owner": "u_1" }),
            &["hi"],
        )
        .await;
        service.archive(&id, None).await.expect("archive");
        let entry_id = service
            .store
            .get_active_leaf(&id)
            .await
            .unwrap()
            .expect("leaf");
        let (forked, _) = service
            .fork(ForkRequest {
                session_id: id.clone(),
                entry_id,
                title: None,
            })
            .await
            .expect("fork");
        assert_eq!(archive::archived_at(&forked.meta), None);
        assert_eq!(forked.meta.metadata.as_ref().unwrap()["owner"], "u_1");
    }

    /// Chats about a walrus in a store that counts what is read of it.
    async fn walrus_chats(
        dir: &tempfile::TempDir,
        titles: &[&str],
    ) -> (Arc<crate::store::counting::CountingStore>, SessionService) {
        let inner = crate::store::FsStore::new(dir.path()).expect("store");
        let store = Arc::new(crate::store::counting::CountingStore::new(inner));
        let clock = Arc::new(TickClock(std::sync::atomic::AtomicI64::new(1_000)));
        let config = WorkerConfig::default();
        let service = SessionService::with_parts(store.clone(), Arc::new(UuidIds), clock, &config);
        for title in titles {
            session_with(&service, title, serde_json::json!({}), &["a walrus"]).await;
        }
        (store, service)
    }

    fn searched_by(searcher: Option<&str>) -> SearchRequest {
        let request = serde_json::json!({ "query": "walrus", "searcher": searcher });
        serde_json::from_value(request).expect("request")
    }

    /// Prevents: every letter typed after a restart reading all chats again
    /// beside the search that reads them already.
    #[tokio::test]
    async fn searches_at_the_same_time_build_a_chats_text_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (store, service) = walrus_chats(&dir, &["one", "two"]).await;
        let metas = store.list_metas().await.expect("metas");
        let turn = Searching::begin(&service.searchers, None);
        let query = text_search::Query::parse("walrus").unwrap().unwrap();

        let building = service.lock_search_build(&metas[0].session_id).await;
        let doc = || service.search_doc(&metas[0], &query, false, u64::MAX, &turn);
        let (first, second, ()) = tokio::join!(doc(), doc(), async {
            tokio::task::yield_now().await;
            drop(building);
        });

        let (_, built) = first.expect("read").expect("newest");
        let (shared, built_again) = second.expect("read").expect("newest");
        assert_eq!((built, built_again), (true, false));
        assert!(shared.has_texts());
    }

    /// Prevents: an ended search still building the text it waited to build.
    #[tokio::test]
    async fn a_search_that_was_ended_while_it_waited_builds_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (store, service) = walrus_chats(&dir, &["one", "two"]).await;
        let metas = store.list_metas().await.expect("metas");
        let begin = || Searching::begin(&service.searchers, Some("box".into()));
        let older = begin();
        let query = text_search::Query::parse("walrus").unwrap().unwrap();

        let building = service.lock_search_build(&metas[0].session_id).await;
        let doc = service.search_doc(&metas[0], &query, false, u64::MAX, &older);
        let (doc, newer) = tokio::join!(doc, async {
            let newer = begin();
            tokio::task::yield_now().await;
            drop(building);
            newer
        });

        assert!(doc.expect("read").is_none());
        assert!(service.search_docs.lock().unwrap().docs.is_empty());
        // The older one's end leaves the newer one in its place.
        drop(older);
        assert!(newer.is_newest());
    }

    /// Prevents: searches nobody waits for any more going on to their end,
    /// and a search of somebody else ended with them.
    #[tokio::test]
    async fn a_newer_search_ends_the_older_one_of_the_same_searcher() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (store, service) = walrus_chats(&dir, &["one", "two"]).await;

        let search = |by| service.search(searched_by(by));
        // Nobody gets to a chat's text before all of them have begun.
        let mut building = Vec::new();
        for meta in store.list_metas().await.expect("metas") {
            building.push(service.lock_search_build(&meta.session_id).await);
        }
        let (older, other, unnamed, newer, ()) = tokio::join!(
            search(Some("box")),
            search(Some("another box")),
            search(None),
            search(Some("box")),
            async {
                tokio::task::yield_now().await;
                drop(building);
            }
        );

        let older = older.expect("search");
        assert_eq!((older.results.len(), older.superseded), (0, true));
        for answer in [other, unnamed, newer] {
            let answer = answer.expect("search");
            assert_eq!((answer.results.len(), answer.superseded), (2, false));
        }
        assert!(service.searchers.lock().unwrap().is_empty());
        // One after the other, none ends the other.
        for _ in 0..2 {
            let answer = search(Some("box")).await.expect("search");
            assert_eq!(answer.results.len(), 2);
        }
    }

    /// Prevents: a search that had read every chat answering as the newest one,
    /// after a newer one had begun.
    #[tokio::test]
    async fn a_search_is_ended_until_it_answers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (store, service) = walrus_chats(&dir, &["one"]).await;
        let held = store.hold_entries().await;
        let before = store.reads().1;
        let (older, _newer) = tokio::join!(service.search(searched_by(Some("box"))), async {
            while store.reads().1 == before {
                tokio::task::yield_now().await;
            }
            // Its next look at the settings is its last wait: it has every
            // chat then.
            let config = service.config.write().await;
            drop(held);
            while service.search_docs.lock().unwrap().docs.is_empty() {
                tokio::task::yield_now().await;
            }
            let newer = Searching::begin(&service.searchers, Some("box".into()));
            drop(config);
            newer
        });

        let older = older.expect("search");
        assert_eq!((older.results.len(), older.superseded), (0, true));
    }

    /// Prevents: a search that ends while it reads several chats throwing away
    /// what it read of them, or going on to the others.
    #[tokio::test]
    async fn a_search_ended_among_several_chats_finishes_only_those_it_reads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let titles = ["one", "two", "three", "four", "five", "six"];
        let (store, service) = walrus_chats(&dir, &titles).await;
        let before = store.reads().1;
        let reads = || store.reads().1 - before;

        let held = store.hold_entries().await;
        let search = || service.search(searched_by(Some("box")));
        let (older, newer) = tokio::join!(search(), async {
            while reads() < SEARCH_READS {
                tokio::task::yield_now().await;
            }
            let newer = Searching::begin(&service.searchers, Some("box".into()));
            drop(held);
            newer
        });

        let older = older.expect("search");
        assert_eq!((older.results.len(), older.superseded), (0, true));
        let kept = service.search_docs.lock().unwrap().docs.len();
        assert_eq!(kept, SEARCH_READS);

        drop(newer);
        let answer = search().await.expect("search");
        assert_eq!((answer.results.len(), answer.superseded), (6, false));
        // Each chat once: what it holds, then its messages.
        assert_eq!(reads(), 2 * titles.len());
    }

    /// Prevents: a chat whose text was dropped found no more by another
    /// spelling of its words, or by a word inside a text without spaces.
    #[tokio::test]
    async fn a_chat_without_its_cached_text_is_found_by_every_spelling() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        for text in ["im Café, über uns", "この検索を直す", "a penguin"] {
            session_with(&service, "chat", serde_json::json!({}), &[text]).await;
        }
        assert_eq!(search_ids(&service, "penguin").await.len(), 1);

        for (asked, said) in [("cafe", "Café"), ("ueber", "über"), ("検索", "検索")] {
            for cached in service.search_docs.lock().unwrap().docs.values_mut() {
                cached.doc.drop_texts();
            }
            let request = serde_json::json!({ "query": asked });
            let found = service
                .search(serde_json::from_value(request).expect("request"))
                .await
                .expect("search");
            assert_eq!(found.results.len(), 1, "{asked}");
            let snippet = found.results[0].snippet.as_ref().expect("a message");
            let [from, to] = snippet.ranges[0];
            let units: Vec<u16> = snippet.text.encode_utf16().collect();
            assert_eq!(String::from_utf16_lossy(&units[from..to]), said);
            let docs = service.search_docs.lock().unwrap();
            let with_texts = docs.docs.values().filter(|c| c.doc.has_texts()).count();
            assert_eq!(
                with_texts, 1,
                "{asked}: only the chat that can match is read"
            );
        }
    }

    #[tokio::test]
    async fn sizes_refuses_more_than_500_ids() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let err = service
            .sizes(SizesRequest {
                session_ids: (0..501).map(|n| format!("s_{n}")).collect(),
            })
            .await
            .expect_err("too many");
        assert!(matches!(err, SessionError::InvalidRequest(_)), "{err}");
    }

    /// `include_size` alone stats only the page's trees; `size_desc` and
    /// sizes with totals need the whole filtered set (chat-archive review C).
    #[tokio::test]
    async fn sizes_on_rows_stat_only_the_page_unless_the_whole_set_is_needed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::counting::CountingStore::new(
            crate::store::FsStore::new(dir.path()).expect("store"),
        ));
        let service = SessionService::with_parts(
            store.clone(),
            Arc::new(UuidIds),
            Arc::new(TickClock(std::sync::atomic::AtomicI64::new(1_000))),
            &WorkerConfig::default(),
        );
        let root = session_with(&service, "root", serde_json::json!({}), &[]).await;
        session_with(
            &service,
            "sub",
            serde_json::json!({ "parent_session_id": root, "spawned_by": "agent" }),
            &[],
        )
        .await;
        for title in ["a", "b", "c"] {
            session_with(&service, title, serde_json::json!({}), &[]).await;
        }
        let asked = |json| {
            let service = &service;
            let store = store.clone();
            async move {
                let before = store.sized();
                let (resp, _) = service.list(list_req(json)).await.expect("list");
                (store.sized() - before, resp)
            }
        };
        // The newest two rows (c, b): their trees alone.
        let (n, resp) =
            asked(serde_json::json!({ "roots": true, "limit": 2, "include_size": true })).await;
        assert_eq!(n, 2);
        assert!(resp.sessions.iter().all(|s| s.size.is_some()));
        // The root's page counts its sub-agent too.
        let (n, _) = asked(serde_json::json!({ "roots": true, "order": "created_asc", "limit": 1, "include_size": true })).await;
        assert_eq!(n, 2);
        // The order or the totals read every tree.
        let (n, _) =
            asked(serde_json::json!({ "roots": true, "limit": 2, "order": "size_desc" })).await;
        assert_eq!(n, 5);
        let (n, resp) = asked(serde_json::json!({ "roots": true, "limit": 2, "include_size": true, "include_totals": true })).await;
        assert_eq!(n, 5);
        assert_eq!(resp.totals.expect("totals").count, 4);
        // Totals without sizes, and no sizes at all: no stat.
        let (n, _) =
            asked(serde_json::json!({ "roots": true, "limit": 0, "include_totals": true })).await;
        assert_eq!(n, 0);
        let (n, _) = asked(serde_json::json!({ "roots": true })).await;
        assert_eq!(n, 0);
    }

    /// D16: `archived_at` has one writer pair; `archive { at }` dates an
    /// import, never in the future.
    #[tokio::test]
    async fn only_archive_and_unarchive_write_the_mark() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = ticking_service(&dir);
        let id = session_with(&service, "root", serde_json::json!({}), &[]).await;
        let patch = |set: serde_json::Value, unset: Option<Vec<String>>| PatchMetaRequest {
            session_id: id.clone(),
            title: None,
            description: None,
            set: set.as_object().cloned(),
            unset,
            touch: None,
        };
        for req in [
            patch(serde_json::json!({ "archived_at": 5 }), None),
            patch(serde_json::json!({}), Some(vec!["archived_at".into()])),
        ] {
            let err = service.patch_meta(req).await.expect_err("refused");
            assert!(
                err.to_string()
                    .contains("archived_at is written by session::archive and session::unarchive"),
                "{err}"
            );
        }
        let create: CreateRequest =
            serde_json::from_value(serde_json::json!({ "metadata": { "archived_at": 5 } }))
                .expect("create request");
        assert!(matches!(
            service.create(create).await,
            Err(SessionError::InvalidRequest(_))
        ));
        let ensure = |session_id: &str| -> EnsureRequest {
            serde_json::from_value(serde_json::json!({
                "session_id": session_id,
                "metadata": { "archived_at": 5 }
            }))
            .expect("ensure request")
        };
        assert!(matches!(
            service.ensure(ensure("new")).await,
            Err(SessionError::InvalidRequest(_))
        ));
        // An existing session ignores ensure's metadata: nothing to refuse.
        let (existing, _) = service.ensure(ensure(&id)).await.expect("existing");
        assert!(!existing.created);
        assert_eq!(archive::archived_at(&existing.meta), None);

        // archive { at }: the past is recorded, the future refused.
        assert!(matches!(
            service.archive(&id, Some(i64::MAX)).await,
            Err(SessionError::InvalidRequest(_))
        ));
        assert!(matches!(
            service.archive(&id, Some(-1)).await,
            Err(SessionError::InvalidRequest(_))
        ));
        let ((meta, changed), _) = service.archive(&id, Some(42)).await.expect("archive");
        assert!(changed);
        assert_eq!(archive::archived_at(&meta), Some(42));
        let ((meta, changed), _) = service.archive(&id, Some(7)).await.expect("again");
        assert!(!changed);
        assert_eq!(archive::archived_at(&meta), Some(42));
    }

    /// Cursors of the orders that existed before the second key read and
    /// write exactly as they did.
    #[test]
    fn a_cursor_without_a_second_key_keeps_its_shape() {
        let old = BASE64.encode(br#"{"o":"updated_desc","k":7,"id":"s_1"}"#);
        let decoded: SessionsCursor = decode_cursor(&old).unwrap();
        assert_eq!(decoded.u, None);
        let again = encode_cursor(&decoded);
        assert_eq!(again, old);
    }

    /// Reads every page of `request` (its `start_at` on the first only, as
    /// the cursor then carries the position): the entry ids, the bytes of
    /// the items as sent, and the first page's `start_offset`.
    async fn read_all(
        service: &SessionService,
        request: serde_json::Value,
    ) -> (Vec<String>, usize, Option<usize>) {
        let mut ids = Vec::new();
        let mut bytes = 0;
        let mut cursor: Option<String> = None;
        let mut offset = None;
        loop {
            let mut page_request = request.clone();
            if let Some(cursor) = &cursor {
                page_request["cursor"] = serde_json::json!(cursor);
            }
            let (page, _) = service
                .messages(serde_json::from_value(page_request).unwrap())
                .await
                .expect("messages");
            if cursor.is_none() {
                offset = page.start_offset;
            }
            for item in &page.messages {
                bytes += serde_json::to_vec(item).unwrap().len();
                ids.push(item.entry_id.clone());
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => return (ids, bytes, offset),
            }
        }
    }

    async fn fs_session(service: &SessionService) -> String {
        let (created, _) = service
            .create(serde_json::from_value(serde_json::json!({})).unwrap())
            .await
            .expect("create");
        created.session_id
    }

    async fn append_json(service: &SessionService, session_id: &str, entry: serde_json::Value) {
        let mut request = entry;
        request["session_id"] = serde_json::json!(session_id);
        service
            .append(serde_json::from_value(request).unwrap(), false)
            .await
            .expect("append");
    }

    fn user_entry(id: &str, text: &str) -> serde_json::Value {
        serde_json::json!({ "entry_id": id, "message": {
            "role": "user", "timestamp": 1, "content": [{ "type": "text", "text": text }] } })
    }

    fn custom_entry(id: &str, custom_type: &str, data: serde_json::Value) -> serde_json::Value {
        serde_json::json!({ "entry_id": id, "custom": { "custom_type": custom_type, "data": data } })
    }

    /// `start_at` opens the first page at the latest / first entry of a
    /// custom type or at an entry, skips what the filters drop, falls back
    /// to the root when no entry has the type, rejects an entry off the
    /// path, and leaves a cursor's or a watermark's position alone.
    #[tokio::test]
    async fn start_at_opens_the_path_where_asked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let service = SessionService::new(store, &WorkerConfig::default());
        let id = fs_session(&service).await;
        for entry in [
            user_entry("u1", "one"),
            custom_entry("rc", "runtime_context", serde_json::json!({ "aid": "a" })),
            user_entry("u2", "two"),
            custom_entry("c1", "compaction", serde_json::json!({ "summary": "s1" })),
            user_entry("u3", "three"),
            custom_entry("c2", "compaction", serde_json::json!({ "summary": "s2" })),
            user_entry("u4", "four"),
        ] {
            append_json(&service, &id, entry).await;
        }
        let read = |start_at: serde_json::Value, include_custom: bool| {
            read_all(
                &service,
                serde_json::json!({ "session_id": id, "include_custom": include_custom,
                    "limit": 2, "start_at": start_at }),
            )
        };
        let (ids, _, offset) = read(
            serde_json::json!({ "latest_custom_type": "compaction" }),
            true,
        )
        .await;
        assert_eq!((ids, offset), (vec!["c2".into(), "u4".into()], Some(5)));
        // Without custom entries the read opens at the first message after it.
        let (ids, _, offset) = read(
            serde_json::json!({ "latest_custom_type": "compaction" }),
            false,
        )
        .await;
        assert_eq!((ids, offset), (vec!["u4".to_string()], Some(5)));
        let (ids, _, offset) = read(
            serde_json::json!({ "first_custom_type": "compaction" }),
            true,
        )
        .await;
        assert_eq!(ids, ["c1", "u3", "c2", "u4"]);
        assert_eq!(offset, Some(3));
        let (ids, _, _) = read(serde_json::json!({ "entry_id": "u2" }), true).await;
        assert_eq!(ids, ["u2", "c1", "u3", "c2", "u4"]);
        // No entry of the type: the whole path, from the root.
        let (ids, _, offset) =
            read(serde_json::json!({ "latest_custom_type": "missing" }), true).await;
        assert_eq!((ids.len(), offset), (7, Some(0)));
        // An entry off the path opens at the root too, with no error: the
        // first entry is not the one asked for.
        let (ids, _, offset) = read(serde_json::json!({ "entry_id": "ghost" }), true).await;
        assert_eq!((ids.len(), ids[0].as_str(), offset), (7, "u1", Some(0)));
        // A watermark keeps its own position and reports no start.
        let (watermarked, _) = service
            .messages(
                serde_json::from_value(serde_json::json!({ "session_id": id,
                    "include_custom": true, "after_entry_id": "u1",
                    "start_at": { "latest_custom_type": "compaction" } }))
                .unwrap(),
            )
            .await
            .expect("messages");
        assert_eq!(watermarked.messages[0].entry_id, "rc");
        assert_eq!(watermarked.start_offset, None);
        // Two keys are not one start.
        assert!(
            serde_json::from_value::<MessagesRequest>(serde_json::json!({ "session_id": id,
                "start_at": { "entry_id": "u1", "latest_custom_type": "compaction" } }))
            .is_err()
        );
    }

    /// What a turn's context read costs on a long compacted chat: every page
    /// of the active path, against the path from the latest compaction
    /// record (and from a kept tail that starts before it).
    #[tokio::test]
    async fn reading_from_the_latest_compaction_skips_the_history_before_it() {
        const TURNS: usize = 600;
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let service = SessionService::new(store, &WorkerConfig::default());
        let id = fs_session(&service).await;
        let body = "lorem ipsum dolor sit amet ".repeat(40);
        append_json(&service, &id, user_entry("u0", "hello")).await;
        append_json(
            &service,
            &id,
            custom_entry("rc", "runtime_context", serde_json::json!({ "aid": body })),
        )
        .await;
        for turn in 1..=TURNS {
            append_json(&service, &id, user_entry(&format!("u{turn}"), &body)).await;
            append_json(
                &service,
                &id,
                serde_json::json!({ "entry_id": format!("a{turn}"), "message": {
                "role": "assistant", "timestamp": 1, "provider": "p", "model": "m",
                "stop_reason": "end", "content": [{ "type": "text", "text": body.repeat(2) }] } }),
            )
            .await;
            // An earlier compaction, and the latest one keeping the last
            // 20 turns before it.
            if turn == TURNS / 2 || turn == TURNS - 20 {
                append_json(&service, &id, custom_entry(&format!("c{turn}"), "compaction",
                    serde_json::json!({ "summary": body, "tail_start_entry_id": format!("u{}", turn - 19) }))).await;
            }
        }
        let base = serde_json::json!({ "session_id": id, "include_custom": true, "limit": 500 });
        let (full, full_bytes, offset) = read_all(&service, base.clone()).await;
        assert_eq!(offset, None);
        let mut from_marker = base.clone();
        from_marker["start_at"] = serde_json::json!({ "latest_custom_type": "compaction" });
        let (marker, marker_bytes, marker_offset) = read_all(&service, from_marker).await;
        let mut from_tail = base;
        from_tail["start_at"] = serde_json::json!({ "entry_id": format!("u{}", TURNS - 39) });
        let (tail, tail_bytes, _) = read_all(&service, from_tail).await;
        eprintln!(
            "context read on a {}-entry compacted chat: whole path {} entries / {} bytes; \
             from the latest compaction {} entries / {} bytes; from its kept tail {} entries / {} bytes",
            full.len(),
            full.len(),
            full_bytes,
            marker.len(),
            marker_bytes,
            tail.len(),
            tail_bytes
        );
        // The path from the marker is exactly the whole path's suffix.
        assert_eq!(marker_offset, Some(full.len() - marker.len()));
        assert_eq!(full[full.len() - marker.len()..], marker[..]);
        assert_eq!(full[full.len() - tail.len()..], tail[..]);
        assert_eq!(marker.len(), 1 + 2 * 20);
        assert_eq!(tail.len(), 1 + 2 * 40);
        assert!(tail_bytes * 10 < full_bytes);
    }
}
