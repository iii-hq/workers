use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};

#[cfg(minilm)]
use fastembed::{
    InitOptionsUserDefined, OnnxSource, Pooling, RerankInitOptionsUserDefined, RerankResult,
    TextEmbedding, TextRerank, TokenizerFiles, UserDefinedEmbeddingModel,
    UserDefinedRerankingModel,
};

use super::search_index::{ToolSchema, canonical_tools, searchable_text, tool_fingerprint};

pub(crate) const MINILM_REPOSITORY: &str = "sentence-transformers/all-MiniLM-L6-v2";
pub(crate) const MINILM_REVISION: &str = "c9745ed1d9f207416be6d2e6f8de32d1f16199bf";
pub(crate) const MINILM_DIMENSIONS: usize = 384;
pub(crate) const MINILM_MODEL_SHA256: &str =
    "6fd5d72fe4589f189f8ebc006442dbb529bb7ce38f8082112682524616046452";
pub(crate) const MINILM_TOKENIZER_SHA256: &str =
    "be50c3628f2bf5bb5e3a7f17b1f74611b2561a3a27eeab05e5aa30f411572037";
const MINILM_MODEL_SIZE: u64 = 90_405_214;
const MINILM_TOKENIZER_SIZE: u64 = 466_247;
const MINILM_INTRA_THREADS: usize = 2;
const MINILM_MAX_LENGTH: usize = 512;
/// Texts encoded per hold of the model lock, so a query waiting on a
/// catalog rebuild or an embed batch waits for one chunk, not the whole
/// call. Catalog documents and queries are short (~220 ms per 32);
/// `router::embed` callers send memories of up to ~2000 B, so the embed
/// surface takes 8 (~370 ms), well inside memory's 2 s recall budget.
const ENCODE_CHUNK: usize = 32;
const EMBED_CHUNK: usize = 8;
/// How long a load failure other than a verification mismatch stands
/// before the next call retries it (each retry re-hashes 90 MB).
const LOAD_RETRY: Duration = Duration::from_secs(30);

pub(crate) const RERANKER_REPOSITORY: &str = "cross-encoder/ms-marco-MiniLM-L6-v2";
pub(crate) const RERANKER_REVISION: &str = "233902d25c440f23af6f7d6e94d2946bac0bee0a";
pub(crate) const RERANKER_MODEL_SHA256: &str =
    "5d3e70fd0c9ff14b9b5169a51e957b7a9c74897afd0a35ce4bd318150c1d4d4a";
pub(crate) const RERANKER_TOKENIZER_SHA256: &str =
    "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66";
const RERANKER_MAX_LENGTH: usize = 512;
const RERANKER_BATCH_SIZE: usize = 8;

const MINILM_FILES: [(&str, u64, &str); 5] = [
    ("onnx/model.onnx", MINILM_MODEL_SIZE, MINILM_MODEL_SHA256),
    (
        "tokenizer.json",
        MINILM_TOKENIZER_SIZE,
        MINILM_TOKENIZER_SHA256,
    ),
    (
        "config.json",
        612,
        "953f9c0d463486b10a6871cc2fd59f223b2c70184f49815e7efbcab5d8908b41",
    ),
    (
        "special_tokens_map.json",
        112,
        "303df45a03609e4ead04bc3dc1536d0ab19b5358db685b6f3da123d05ec200e3",
    ),
    (
        "tokenizer_config.json",
        350,
        "acb92769e8195aabd29b7b2137a9e6d6e25c476a4f15aa4355c233426c61576b",
    ),
];

const RERANKER_FILES: [(&str, u64, &str); 5] = [
    ("onnx/model.onnx", 91_011_230, RERANKER_MODEL_SHA256),
    ("tokenizer.json", 711_396, RERANKER_TOKENIZER_SHA256),
    (
        "config.json",
        794,
        "380e02c93f431831be65d99a4e7e5f67c133985bf2e77d9d4eba46847190bacc",
    ),
    (
        "special_tokens_map.json",
        132,
        "3c3507f36dff57bce437223db3b3081d1e2b52ec3e56ee55438193ecb2c94dd6",
    ),
    (
        "tokenizer_config.json",
        1_330,
        "a5c2e5a7b1a29a0702cd28c08a399b5ecc110c263009d17f7e3b415f25905fd8",
    ),
];

#[derive(Debug, thiserror::Error)]
#[error("semantic search unavailable: {0}")]
pub(crate) struct SemanticUnavailable(String);

/// FIFO-fair, so a caller looping over chunks cannot barge ahead of a
/// waiting query. Locked with `blocking_lock`: every encode runs on a
/// blocking thread.
#[cfg(minilm)]
struct LoadedModel(tokio::sync::Mutex<TextEmbedding>);
#[cfg(not(minilm))]
struct LoadedModel;

impl LoadedModel {
    /// One vector per text, in order, `chunk` texts per model lock (and
    /// per ONNX batch).
    #[cfg(minilm)]
    fn encode(&self, texts: &[String], chunk: usize) -> Result<Vec<Vec<f32>>, SemanticUnavailable> {
        let mut vectors = encode_chunked(texts, chunk, |batch| {
            let mut model = self.0.blocking_lock();
            catch_encoding(|| model.embed(batch, Some(chunk)))?
                .map_err(|error| unavailable(format!("MiniLM embedding failed: {error}")))
        })?;
        for vector in &mut vectors {
            normalize_minilm_embedding(vector)?;
        }
        Ok(vectors)
    }

    #[cfg(not(minilm))]
    fn encode(
        &self,
        _texts: &[String],
        _chunk: usize,
    ) -> Result<Vec<Vec<f32>>, SemanticUnavailable> {
        Err(unavailable("MiniLM is not compiled for this target"))
    }
}

/// `encode` over `texts` `chunk` at a time, the results concatenated in order.
fn encode_chunked(
    texts: &[String],
    chunk: usize,
    mut encode: impl FnMut(&[String]) -> Result<Vec<Vec<f32>>, SemanticUnavailable>,
) -> Result<Vec<Vec<f32>>, SemanticUnavailable> {
    let mut vectors = Vec::with_capacity(texts.len());
    for batch in texts.chunks(chunk) {
        vectors.extend(encode(batch)?);
    }
    Ok(vectors)
}

#[derive(Clone, Default)]
pub struct SemanticSearch {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    disabled: AtomicBool,
    /// [`download_until_ready`] has not succeeded yet: a missing bundle is
    /// still coming, not unprovisioned.
    downloading: AtomicBool,
    model_dir: Option<PathBuf>,
    model: RwLock<Option<Arc<LoadedModel>>>,
    #[cfg(minilm)]
    reranker: RwLock<Option<Arc<Mutex<TextRerank>>>>,
    active: RwLock<Option<Arc<DenseIndex>>>,
    desired_catalog: Mutex<Option<String>>,
    rebuild: tokio::sync::Mutex<()>,
    /// One model load at a time (a catalog rebuild and the embed surface).
    load: tokio::sync::Mutex<()>,
    /// The last failed load, the bundle's [`bundle_stamp`] it saw and when
    /// it may be retried: the failure stands, without re-hashing 90 MB per
    /// call, until a file's length or mtime changes (someone re-provisioned
    /// the bundle) or, for anything but a verification mismatch (I/O, ORT
    /// init, a failed task, all of which may clear), [`LOAD_RETRY`] passes.
    failed_load: Mutex<Option<(BundleStamp, Option<Instant>, String)>>,
    /// Vectors by searchable text ([`document_vectors`]). The observer and
    /// skill lanes rank the same documents on every search, and a worker
    /// that reconnects brings the same functions back to the catalog.
    /// ponytail: cleared whole past [`DOCUMENT_CACHE_MAX`]; an LRU if the
    /// corpus outgrows it.
    document_vectors: Mutex<HashMap<String, Vec<f32>>>,
}

/// Document vectors kept between searches and rebuilds (384 floats each).
const DOCUMENT_CACHE_MAX: usize = 4_096;

struct DenseIndex {
    catalog_fingerprint: String,
    model_revision: &'static str,
    function_ids: Vec<String>,
    searchable_texts: Vec<String>,
    vectors: Vec<Vec<f32>>,
}

impl SemanticSearch {
    /// Gate background rebuilds when a hot-reloaded search mode no longer uses MiniLM.
    /// Work already in progress may finish, but cannot start another model stage.
    pub fn set_enabled(&self, enabled: bool) {
        self.inner.disabled.store(!enabled, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn requested_fingerprint(&self) -> Option<String> {
        self.inner.desired_catalog.lock().unwrap().clone()
    }

    pub fn new(model_dir: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                model_dir,
                ..Inner::default()
            }),
        }
    }

    /// A model directory is configured (`null` disables the lane). Whether
    /// the bundle loads is decided lazily; every failure falls back to BM25.
    pub(crate) fn is_production_minilm(&self) -> bool {
        self.inner.model_dir.is_some()
    }

    pub(crate) fn model_revision(&self) -> &'static str {
        MINILM_REVISION
    }

    pub(crate) fn model_repository(&self) -> &'static str {
        MINILM_REPOSITORY
    }

    pub(crate) fn reranker_repository(&self) -> &'static str {
        RERANKER_REPOSITORY
    }

    pub(crate) fn reranker_revision(&self) -> &'static str {
        RERANKER_REVISION
    }

    pub fn rebuild(&self, tools: Arc<Vec<ToolSchema>>) {
        if self.inner.disabled.load(Ordering::Acquire) {
            return;
        }
        let fingerprint = tool_fingerprint(&tools);
        *self.inner.desired_catalog.lock().expect("desired catalog") = Some(fingerprint.clone());
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let _rebuild = inner.rebuild.lock().await;
            if !is_desired(&inner, &fingerprint) {
                return;
            }
            if inner.model_dir.is_none() {
                return;
            }
            let model = match ensure_model(&inner).await {
                Ok(model) => model,
                Err(error) => {
                    tracing::warn!(%error, "semantic model unavailable");
                    return;
                }
            };
            if !is_desired(&inner, &fingerprint) {
                return;
            }
            let corpus = canonical_tools(&tools);
            let function_ids: Vec<String> = corpus.iter().map(|tool| tool.name.clone()).collect();
            let documents: Vec<String> = corpus.iter().map(searchable_text).collect();
            let encode_inner = inner.clone();
            let encoded = tokio::task::spawn_blocking(move || {
                let vectors = document_vectors(&encode_inner, &documents, |missing| {
                    model.encode(missing, ENCODE_CHUNK)
                })?;
                Ok::<_, SemanticUnavailable>((documents, vectors))
            })
            .await;
            let (searchable_texts, vectors) = match encoded {
                Ok(Ok(encoded)) => encoded,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "semantic catalog encoding failed");
                    return;
                }
                Err(error) => {
                    tracing::warn!(%error, "semantic catalog encoding task failed");
                    return;
                }
            };
            let index = DenseIndex {
                catalog_fingerprint: fingerprint.clone(),
                model_revision: MINILM_REVISION,
                function_ids,
                searchable_texts,
                vectors,
            };
            #[cfg(minilm)]
            {
                let reranker = match inner.reranker.read() {
                    Ok(current) => current.clone(),
                    Err(_) => None,
                };
                // The reranker is optional: without it the lane serves the
                // fused BM25+dense order (see production_minilm_assemble), so a
                // missing or broken `reranker/` bundle must not hold back the
                // dense index.
                if reranker.is_none()
                    && is_desired(&inner, &fingerprint)
                    && let Some(reranker_root) =
                        inner.model_dir.clone().map(|path| path.join("reranker"))
                {
                    match tokio::task::spawn_blocking(move || {
                        load_verified_reranker(&reranker_root)
                    })
                    .await
                    {
                        Ok(Ok(loaded)) => match inner.reranker.write() {
                            Ok(mut slot) => *slot = Some(Arc::new(Mutex::new(loaded))),
                            Err(_) => tracing::warn!(
                                "semantic reranker lock poisoned; hybrid search runs without the cross-encoder"
                            ),
                        },
                        Ok(Err(error)) => tracing::warn!(
                            %error,
                            "semantic reranker unavailable; hybrid search runs without the cross-encoder"
                        ),
                        Err(error) => tracing::warn!(
                            %error,
                            "semantic reranker load task failed; hybrid search runs without the cross-encoder"
                        ),
                    }
                }
            }
            publish_if_desired(&inner, &fingerprint, index);
        });
    }

    /// Embed `texts` with the pinned MiniLM: one L2-normalized
    /// [`MINILM_DIMENSIONS`]-dim vector per text, in order. Loads the model
    /// on first use whatever the search mode: `disabled` gates catalog
    /// rebuilds only. Backs `provider::minilm::embed`.
    pub(crate) async fn embed(&self, texts: Vec<String>) -> Result<Vec<Vec<f32>>, EmbedError> {
        if !cfg!(minilm) {
            return Err(EmbedError::Unconfigured(
                "MiniLM is not compiled for this target".into(),
            ));
        }
        let Some(dir) = self.inner.model_dir.as_deref() else {
            return Err(EmbedError::Unconfigured(
                "function_search_model_path is null".into(),
            ));
        };
        let loaded = self.inner.model.read().expect("semantic model").is_some();
        if !loaded && !minilm_artifact_contract_matches(dir) {
            // Transient, so the router returns it instead of moving callers
            // to another embedder's vector space.
            if self.inner.downloading.load(Ordering::Acquire) {
                return Err(EmbedError::Failed(format!(
                    "the MiniLM bundle at {} is still downloading",
                    dir.display()
                )));
            }
            return Err(EmbedError::Unconfigured(format!(
                "the MiniLM bundle at {} is not provisioned",
                dir.display()
            )));
        }
        // A bundle that fails to load reads as not provisioned: one that
        // fails verification stays so until someone re-provisions it, any
        // other failure for up to `LOAD_RETRY`.
        let model = ensure_model(&self.inner)
            .await
            .map_err(|error| EmbedError::Unconfigured(error.to_string()))?;
        let count = texts.len();
        let vectors = tokio::task::spawn_blocking(move || model.encode(&texts, EMBED_CHUNK))
            .await
            .map_err(|error| EmbedError::Failed(format!("embed task failed: {error}")))?
            .map_err(|error| EmbedError::Failed(error.to_string()))?;
        validate_vectors(&vectors, count, MINILM_DIMENSIONS)
            .map_err(|error| EmbedError::Failed(error.to_string()))?;
        Ok(vectors)
    }

    /// Cosine of every query against the `held` copies (one per id) only.
    pub(crate) async fn rank(
        &self,
        catalog_fingerprint: &str,
        held: &[ToolSchema],
        queries: &[String],
        minimum_cosine: f32,
    ) -> Result<Vec<Vec<(String, f64)>>, SemanticUnavailable> {
        let index = self
            .inner
            .active
            .read()
            .expect("semantic index")
            .clone()
            .ok_or_else(|| unavailable("index absent"))?;
        if index.catalog_fingerprint != catalog_fingerprint
            || index.model_revision != MINILM_REVISION
        {
            return Err(unavailable("index stale"));
        }
        let model = self
            .inner
            .model
            .read()
            .expect("semantic model")
            .clone()
            .ok_or_else(|| unavailable("model absent"))?;
        let queries = queries.to_vec();
        let query_count = queries.len();
        let encoded = tokio::task::spawn_blocking(move || model.encode(&queries, ENCODE_CHUNK))
            .await
            .map_err(|error| unavailable(format!("query task failed: {error}")))??;
        validate_vectors(&encoded, query_count, MINILM_DIMENSIONS)?;
        if index.function_ids.len() != index.vectors.len() {
            return Err(unavailable("index stale or incomplete"));
        }
        let rows = held_rows(&index, held);
        let ids: Vec<&str> = rows
            .iter()
            .map(|row| index.function_ids[*row].as_str())
            .collect();
        let vectors: Vec<&[f32]> = rows
            .iter()
            .map(|row| index.vectors[*row].as_slice())
            .collect();
        encoded
            .iter()
            .map(|query| {
                rank_vectors(
                    &index.catalog_fingerprint,
                    catalog_fingerprint,
                    &ids,
                    &vectors,
                    query,
                    minimum_cosine,
                )
            })
            .collect()
    }

    /// Rank ad-hoc documents (registry contracts, registry worker
    /// descriptions) against `queries` with the loaded model: encode both on
    /// the fly, cosine, `minimum_cosine` floor. No catalog index is involved,
    /// so this serves anything not (yet) installed.
    pub(crate) async fn rank_documents(
        &self,
        queries: &[String],
        documents: &[ToolSchema],
        minimum_cosine: f32,
    ) -> Result<Vec<Vec<(String, f64)>>, SemanticUnavailable> {
        let model = self
            .inner
            .model
            .read()
            .expect("semantic model")
            .clone()
            .ok_or_else(|| unavailable("model absent"))?;
        if documents.is_empty() {
            return Ok(vec![Vec::new(); queries.len()]);
        }
        let corpus = canonical_tools(documents);
        let ids: Vec<String> = corpus.iter().map(|tool| tool.name.clone()).collect();
        let texts: Vec<String> = corpus.iter().map(searchable_text).collect();
        let queries = queries.to_vec();
        let query_count = queries.len();
        let inner = self.inner.clone();
        let (query_vectors, document_vectors) = tokio::task::spawn_blocking(move || {
            let documents = document_vectors(&inner, &texts, |missing| {
                model.encode(missing, ENCODE_CHUNK)
            })?;
            let queries = model.encode(&queries, ENCODE_CHUNK)?;
            Ok::<_, SemanticUnavailable>((queries, documents))
        })
        .await
        .map_err(|error| unavailable(format!("document rank task failed: {error}")))??;
        validate_vectors(&query_vectors, query_count, MINILM_DIMENSIONS)?;
        query_vectors
            .iter()
            .map(|query| {
                rank_vectors(
                    "ad-hoc",
                    "ad-hoc",
                    &ids,
                    &document_vectors,
                    query,
                    minimum_cosine,
                )
            })
            .collect()
    }

    /// Cross-encoder scores of each lane's candidates, each read as its
    /// `held` copy (one per id).
    #[cfg(minilm)]
    pub(crate) async fn rerank(
        &self,
        catalog_fingerprint: &str,
        held: &[ToolSchema],
        queries: &[String],
        candidate_ids: &[Vec<String>],
    ) -> Result<Vec<Vec<(String, f64)>>, SemanticUnavailable> {
        if queries.len() != candidate_ids.len() {
            return Err(unavailable("production MiniLM reranker unavailable"));
        }
        let index = self
            .inner
            .active
            .read()
            .map_err(|_| unavailable("semantic index lock poisoned"))?
            .clone()
            .ok_or_else(|| unavailable("index absent"))?;
        if index.catalog_fingerprint != catalog_fingerprint
            || index.model_revision != MINILM_REVISION
        {
            return Err(unavailable("index stale"));
        }
        let positions: HashMap<&str, usize> = held_rows(&index, held)
            .into_iter()
            .map(|position| (index.function_ids[position].as_str(), position))
            .collect();
        let mut lanes = Vec::with_capacity(candidate_ids.len());
        for (query, candidates) in queries.iter().zip(candidate_ids) {
            let mut seen = std::collections::HashSet::new();
            let documents = candidates
                .iter()
                .map(|id| {
                    if !seen.insert(id.as_str()) {
                        return Err(unavailable("duplicate rerank candidate"));
                    }
                    positions
                        .get(id.as_str())
                        .map(|position| index.searchable_texts[*position].clone())
                        .ok_or_else(|| unavailable("unknown rerank candidate"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            lanes.push((query.clone(), candidates.clone(), documents));
        }
        let reranker = self
            .inner
            .reranker
            .read()
            .map_err(|_| unavailable("semantic reranker lock poisoned"))?
            .clone()
            .ok_or_else(|| unavailable("reranker absent"))?;
        tokio::task::spawn_blocking(move || {
            let mut reranker = reranker
                .lock()
                .map_err(|_| unavailable("reranker model lock poisoned"))?;
            lanes
                .into_iter()
                .map(|(query, ids, documents)| {
                    if documents.is_empty() {
                        return Ok(Vec::new());
                    }
                    let results = catch_encoding(|| {
                        reranker.rerank(query, documents, false, Some(RERANKER_BATCH_SIZE))
                    })?
                    .map_err(|error| unavailable(format!("reranking failed: {error}")))?;
                    map_rerank_results(&ids, &results)
                })
                .collect()
        })
        .await
        .map_err(|error| unavailable(format!("rerank task failed: {error}")))?
    }

    #[cfg(not(minilm))]
    pub(crate) async fn rerank(
        &self,
        _catalog_fingerprint: &str,
        _held: &[ToolSchema],
        _queries: &[String],
        _candidate_ids: &[Vec<String>],
    ) -> Result<Vec<Vec<(String, f64)>>, SemanticUnavailable> {
        Err(unavailable("MiniLM is not compiled for this target"))
    }

    #[cfg(test)]
    fn set_desired_for_test(&self, fingerprint: &str) {
        *self.inner.desired_catalog.lock().expect("desired catalog") = Some(fingerprint.into());
    }

    #[cfg(test)]
    fn publish_for_test(
        &self,
        fingerprint: &str,
        function_ids: Vec<String>,
        vectors: Vec<Vec<f32>>,
    ) -> bool {
        publish_if_desired(
            &self.inner,
            fingerprint,
            DenseIndex {
                catalog_fingerprint: fingerprint.into(),
                model_revision: MINILM_REVISION,
                searchable_texts: function_ids.clone(),
                function_ids,
                vectors,
            },
        )
    }

    #[cfg(test)]
    fn active_fingerprint_for_test(&self) -> Option<String> {
        self.inner
            .active
            .read()
            .expect("semantic index")
            .as_ref()
            .map(|index| index.catalog_fingerprint.clone())
    }
}

/// The model `embed` reports: the repository at its pinned revision, so a
/// caller that keys stored vectors by model re-embeds when the pin moves.
pub(crate) fn embedding_model_id() -> String {
    format!("{MINILM_REPOSITORY}@{}", &MINILM_REVISION[..12])
}

/// Why [`SemanticSearch::embed`] could not serve.
#[derive(Debug, PartialEq)]
pub(crate) enum EmbedError {
    /// Lasts until someone provisions the model (or the target gains a
    /// pinned runtime): a caller may move on to another embedder.
    Unconfigured(String),
    /// Anything else.
    Failed(String),
}

/// The loaded model, loading the verified bundle first when no one has yet.
async fn ensure_model(inner: &Inner) -> Result<Arc<LoadedModel>, SemanticUnavailable> {
    if let Some(model) = inner.model.read().expect("semantic model").clone() {
        return Ok(model);
    }
    let _load = inner.load.lock().await;
    if let Some(model) = inner.model.read().expect("semantic model").clone() {
        return Ok(model);
    }
    let dir = inner
        .model_dir
        .clone()
        .ok_or_else(|| unavailable("no model directory configured"))?;
    let stamp = bundle_stamp(&dir);
    if let Some((failed, retry_at, error)) = &*inner.failed_load.lock().expect("failed load")
        && *failed == stamp
        && retry_at.is_none_or(|at| Instant::now() < at)
    {
        return Err(unavailable(error.clone()));
    }
    let model = tokio::task::spawn_blocking(move || load_verified_minilm(&dir))
        .await
        .unwrap_or_else(|error| {
            Err(unavailable(format!(
                "semantic model load task failed: {error}"
            )))
        })
        .inspect_err(|error| {
            let retry_at =
                (!error.0.starts_with(ARTIFACT_MISMATCH)).then(|| Instant::now() + LOAD_RETRY);
            *inner.failed_load.lock().expect("failed load") =
                Some((stamp, retry_at, error.0.clone()));
        })?;
    let model = Arc::new(model);
    *inner.model.write().expect("semantic model") = Some(model.clone());
    Ok(model)
}

/// `(length, mtime)` of every MiniLM file under a bundle root, `None` for
/// one that cannot be read.
type BundleStamp = Vec<Option<(u64, SystemTime)>>;

fn bundle_stamp(root: &Path) -> BundleStamp {
    MINILM_FILES
        .iter()
        .map(|(name, _, _)| {
            let metadata = root.join(name).symlink_metadata().ok()?;
            Some((metadata.len(), metadata.modified().ok()?))
        })
        .collect()
}

fn unavailable(message: impl Into<String>) -> SemanticUnavailable {
    SemanticUnavailable(message.into())
}

fn is_desired(inner: &Inner, fingerprint: &str) -> bool {
    !inner.disabled.load(Ordering::Acquire)
        && inner
            .desired_catalog
            .lock()
            .expect("desired catalog")
            .as_deref()
            == Some(fingerprint)
}

/// The index rows of the copies a search holds, at most one per id. The
/// index has a row per distinct copy of an id, so a row is matched on its id
/// and its text; the held copies go through the same `canonical_tools` the
/// index was built with.
fn held_rows(index: &DenseIndex, held: &[ToolSchema]) -> Vec<usize> {
    let held: HashMap<String, String> = canonical_tools(held)
        .into_iter()
        .map(|tool| (searchable_text(&tool), tool.name))
        .collect();
    // Two catalog rows can still share a canonical text: the 160-byte cut
    // can erase where they differed.
    let mut ids = std::collections::HashSet::new();
    index
        .function_ids
        .iter()
        .zip(&index.searchable_texts)
        .enumerate()
        .filter(|(_, (id, text))| held.get(text.as_str()) == Some(*id) && ids.insert(id.as_str()))
        .map(|(row, _)| row)
        .collect()
}

fn publish_if_desired(inner: &Inner, fingerprint: &str, index: DenseIndex) -> bool {
    let desired = inner.desired_catalog.lock().expect("desired catalog");
    if inner.disabled.load(Ordering::Acquire)
        || desired.as_deref() != Some(fingerprint)
        || index.searchable_texts.len() != index.function_ids.len()
        || validate_vectors(&index.vectors, index.function_ids.len(), MINILM_DIMENSIONS).is_err()
    {
        return false;
    }
    *inner.active.write().expect("semantic index") = Some(Arc::new(index));
    true
}

fn catch_encoding<T>(encode: impl FnOnce() -> T) -> Result<T, SemanticUnavailable> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(encode))
        .map_err(|_| unavailable("encoding panicked"))
}

/// One vector per text, in order, running `encode` only over the texts that
/// neither the cache nor the active index (which outlives a cleared cache)
/// has a vector for. Encoding every document again cost ~1.5 s per search
/// and ~60 CPU-seconds per worker reconnect.
fn document_vectors(
    inner: &Inner,
    texts: &[String],
    encode: impl FnOnce(&[String]) -> Result<Vec<Vec<f32>>, SemanticUnavailable>,
) -> Result<Vec<Vec<f32>>, SemanticUnavailable> {
    let active = inner.active.read().expect("semantic index").clone();
    let indexed: HashMap<&str, &Vec<f32>> = active
        .iter()
        .flat_map(|index| {
            index
                .searchable_texts
                .iter()
                .map(String::as_str)
                .zip(&index.vectors)
        })
        .collect();
    let cache = || {
        inner
            .document_vectors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    };
    let cached: Vec<Option<Vec<f32>>> = {
        let cache = cache();
        texts
            .iter()
            .map(|text| {
                cache
                    .get(text)
                    .or_else(|| indexed.get(text.as_str()).copied())
                    .cloned()
            })
            .collect()
    };
    let missing: Vec<String> = texts
        .iter()
        .zip(&cached)
        .filter(|(_, vector)| vector.is_none())
        .map(|(text, _)| text.clone())
        .collect();
    let encoded = encode(&missing)?;
    validate_vectors(&encoded, missing.len(), MINILM_DIMENSIONS)?;
    Ok(fill_document_vectors(
        &mut cache(),
        cached,
        texts,
        missing.into_iter().zip(encoded).collect(),
    ))
}

/// `texts`' vectors in order: the `cached` ones read before encoding, the
/// rest from `fresh`. `fresh` then joins `cache`, which is cleared first when
/// it would pass [`DOCUMENT_CACHE_MAX`].
fn fill_document_vectors(
    cache: &mut HashMap<String, Vec<f32>>,
    cached: Vec<Option<Vec<f32>>>,
    texts: &[String],
    fresh: HashMap<String, Vec<f32>>,
) -> Vec<Vec<f32>> {
    let vectors = cached
        .into_iter()
        .zip(texts)
        .map(|(vector, text)| vector.unwrap_or_else(|| fresh[text].clone()))
        .collect();
    if cache.len() + fresh.len() > DOCUMENT_CACHE_MAX {
        cache.clear();
    }
    cache.extend(fresh);
    vectors
}

fn validate_vectors(
    vectors: &[Vec<f32>],
    expected_count: usize,
    expected_dimensions: usize,
) -> Result<(), SemanticUnavailable> {
    if vectors.len() != expected_count
        || vectors.iter().any(|vector| {
            vector.len() != expected_dimensions || vector.iter().any(|value| !value.is_finite())
        })
    {
        return Err(unavailable("invalid vector dimensions or values"));
    }
    Ok(())
}

fn cosine(left: &[f32], right: &[f32]) -> Result<f64, SemanticUnavailable> {
    if left.len() != right.len()
        || left.is_empty()
        || left.iter().chain(right).any(|value| !value.is_finite())
    {
        return Err(unavailable("invalid cosine vectors"));
    }
    let dot: f64 = left
        .iter()
        .zip(right)
        .map(|(a, b)| f64::from(*a) * f64::from(*b))
        .sum();
    let left_norm: f64 = left
        .iter()
        .map(|value| f64::from(*value).powi(2))
        .sum::<f64>()
        .sqrt();
    let right_norm: f64 = right
        .iter()
        .map(|value| f64::from(*value).powi(2))
        .sum::<f64>()
        .sqrt();
    if left_norm == 0.0 || right_norm == 0.0 {
        return Err(unavailable("zero-length cosine vector"));
    }
    Ok(dot / (left_norm * right_norm))
}

fn rank_vectors(
    index_fingerprint: &str,
    requested_fingerprint: &str,
    function_ids: &[impl AsRef<str>],
    vectors: &[impl AsRef<[f32]>],
    query: &[f32],
    minimum_cosine: f32,
) -> Result<Vec<(String, f64)>, SemanticUnavailable> {
    if index_fingerprint != requested_fingerprint || function_ids.len() != vectors.len() {
        return Err(unavailable("index stale or incomplete"));
    }
    let mut ranked = function_ids
        .iter()
        .zip(vectors)
        .map(|(id, vector)| Ok((id.as_ref().to_string(), cosine(query, vector.as_ref())?)))
        .collect::<Result<Vec<_>, SemanticUnavailable>>()?;
    ranked.retain(|(_, score)| *score >= f64::from(minimum_cosine));
    ranked.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| left.0.cmp(&right.0))
    });
    Ok(ranked)
}

pub(crate) fn weighted_rrf(
    lexical: &[(String, f64)],
    semantic: &[(String, f64)],
    semantic_weight: f64,
) -> Vec<(String, f64)> {
    #[derive(Default)]
    struct Rank {
        lexical: Option<usize>,
        semantic: Option<usize>,
    }
    let mut ranks: HashMap<String, Rank> = HashMap::new();
    let mut lexical_rank = 0;
    for (id, _) in lexical {
        let entry = ranks.entry(id.clone()).or_default();
        if entry.lexical.is_none() {
            lexical_rank += 1;
            entry.lexical = Some(lexical_rank);
        }
    }
    let mut semantic_rank = 0;
    for (id, _) in semantic {
        let entry = ranks.entry(id.clone()).or_default();
        if entry.semantic.is_none() {
            semantic_rank += 1;
            entry.semantic = Some(semantic_rank);
        }
    }
    let mut fused: Vec<(String, f64, Option<usize>, Option<usize>)> = ranks
        .into_iter()
        .map(|(id, rank)| {
            let score = rank
                .lexical
                .map_or(0.0, |value| 1.0 / (60.0 + value as f64))
                + rank
                    .semantic
                    .map_or(0.0, |value| semantic_weight / (60.0 + value as f64));
            (id, score, rank.lexical, rank.semantic)
        })
        .collect();
    fused.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| {
                left.2
                    .unwrap_or(usize::MAX)
                    .cmp(&right.2.unwrap_or(usize::MAX))
            })
            .then_with(|| {
                left.3
                    .unwrap_or(usize::MAX)
                    .cmp(&right.3.unwrap_or(usize::MAX))
            })
            .then_with(|| left.0.cmp(&right.0))
    });
    fused
        .into_iter()
        .map(|(id, score, _, _)| (id, score))
        .collect()
}

fn sha256(path: &Path) -> Result<String, SemanticUnavailable> {
    let mut file = File::open(path).map_err(|error| unavailable(error.to_string()))?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| unavailable(error.to_string()))?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Whether the complete pinned MiniLM bundle (embedding files at `root`,
/// reranker files under `root/reranker`) is present with the expected byte
/// lengths. Cheap (metadata only); `load_verified_*` still hashes every file
/// before use.
pub fn bundle_complete(root: &Path) -> bool {
    minilm_artifact_contract_matches(root)
        && RERANKER_FILES.iter().all(|(name, expected_size, _)| {
            root.join("reranker")
                .join(name)
                .symlink_metadata()
                .is_ok_and(|metadata| {
                    metadata.file_type().is_file() && metadata.len() == *expected_size
                })
        })
}

fn bundle_url(repository: &str, revision: &str, file: &str) -> String {
    format!("https://huggingface.co/{repository}/resolve/{revision}/{file}")
}

/// One pinned artifact set: target directory, repository, revision, files.
type BundleSet<'a> = (&'a Path, &'a str, &'a str, &'a [(&'a str, u64, &'a str)]);

/// Download the pinned MiniLM bundle into `root`, one file at a time, each
/// verified by byte length and SHA-256 before it is renamed into place.
/// Files that already verify are left alone, so a partial earlier run
/// resumes. Any mismatch leaves the previous state untouched and fails.
pub async fn download_bundle(root: &Path) -> Result<(), String> {
    download_bundle_inner(root)
        .await
        .map_err(|error| error.to_string())
}

/// The pause after the first failed download; it doubles per failure up to
/// [`DOWNLOAD_RETRY_MAX`].
const DOWNLOAD_RETRY_FIRST: Duration = Duration::from_secs(30);
const DOWNLOAD_RETRY_MAX: Duration = Duration::from_secs(600);

/// Run `attempt` (a [`download_bundle`] into `root`) until it succeeds,
/// pausing [`DOWNLOAD_RETRY_FIRST`] after the first failure and doubling up
/// to [`DOWNLOAD_RETRY_MAX`]. Each retry resumes: files that verify are
/// kept. Until then `semantic` answers embeds with "still downloading".
pub async fn download_until_ready<F, Fut>(semantic: &SemanticSearch, root: &Path, mut attempt: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    semantic.inner.downloading.store(true, Ordering::Release);
    let mut delay = DOWNLOAD_RETRY_FIRST;
    let mut attempts = 1u32;
    while let Err(error) = attempt().await {
        tracing::warn!(
            %error,
            attempt = attempts,
            retry_in_secs = delay.as_secs(),
            path = %root.display(),
            "MiniLM search bundle download failed; BM25 serves and provider::minilm::embed \
             answers \"still downloading\" until a retry succeeds"
        );
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(DOWNLOAD_RETRY_MAX);
        attempts += 1;
    }
    semantic.inner.downloading.store(false, Ordering::Release);
    tracing::info!(path = %root.display(), attempts, "MiniLM search bundle ready");
}

async fn download_bundle_inner(root: &Path) -> Result<(), SemanticUnavailable> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("iii-directory/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|error| unavailable(format!("build download client: {error}")))?;
    let sets: [BundleSet<'_>; 2] = [
        (root, MINILM_REPOSITORY, MINILM_REVISION, &MINILM_FILES),
        (
            &root.join("reranker"),
            RERANKER_REPOSITORY,
            RERANKER_REVISION,
            &RERANKER_FILES,
        ),
    ];
    for (dir, repository, revision, files) in sets {
        for (name, expected_size, expected_sha256) in files {
            let target = dir.join(name);
            if verify_artifacts(dir, &[(name, *expected_size, expected_sha256)]).is_ok() {
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| {
                    unavailable(format!("create {}: {error}", parent.display()))
                })?;
            }
            let url = bundle_url(repository, revision, name);
            tracing::info!(%url, bytes = expected_size, "downloading search model artifact");
            let partial = target.with_extension("part");
            let result =
                stream_verified(&client, &url, &partial, *expected_size, expected_sha256).await;
            if let Err(error) = result {
                let _ = std::fs::remove_file(&partial);
                return Err(error);
            }
            std::fs::rename(&partial, &target)
                .map_err(|error| unavailable(format!("publish {}: {error}", target.display())))?;
        }
    }
    Ok(())
}

/// Log a progress line whenever the download crosses another 10% of the
/// file; files under 1 MiB finish before a line would help.
const PROGRESS_LOG_MIN_BYTES: u64 = 1 << 20;

/// Tenths of `total` covered by `received` (0..=10).
fn progress_step(received: u64, total: u64) -> u64 {
    if total == 0 {
        return 10;
    }
    ((u128::from(received) * 10) / u128::from(total)).min(10) as u64
}

/// Stream `url` into `partial`, hashing as it goes, and reject the file
/// unless its length and SHA-256 match the pinned manifest. Never holds
/// the whole artifact in memory.
async fn stream_verified(
    client: &reqwest::Client,
    url: &str,
    partial: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<(), SemanticUnavailable> {
    use std::io::Write;

    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| unavailable(format!("fetch {url}: {error}")))?;
    let mut file = std::fs::File::create(partial)
        .map_err(|error| unavailable(format!("create {}: {error}", partial.display())))?;
    let mut hasher = Sha256::new();
    let mut received: u64 = 0;
    let mut last_step = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| unavailable(format!("read {url}: {error}")))?
    {
        received += chunk.len() as u64;
        if received > expected_size {
            return Err(unavailable(format!(
                "{url}: exceeded the pinned length of {expected_size} bytes"
            )));
        }
        file.write_all(&chunk)
            .map_err(|error| unavailable(format!("write {}: {error}", partial.display())))?;
        hasher.update(&chunk);
        let step = progress_step(received, expected_size);
        if expected_size >= PROGRESS_LOG_MIN_BYTES && step > last_step {
            last_step = step;
            tracing::info!(
                %url,
                percent = step * 10,
                received_mb = received / (1 << 20),
                total_mb = expected_size / (1 << 20),
                "search model download progress"
            );
        }
    }
    file.flush()
        .map_err(|error| unavailable(format!("flush {}: {error}", partial.display())))?;
    if received != expected_size {
        return Err(unavailable(format!(
            "{url}: expected {expected_size} bytes, got {received}"
        )));
    }
    if format!("{:x}", hasher.finalize()) != expected_sha256 {
        return Err(unavailable(format!("{url}: SHA-256 mismatch")));
    }
    Ok(())
}

fn minilm_artifact_contract_matches(path: &Path) -> bool {
    MINILM_FILES.iter().all(|(name, expected_size, _)| {
        path.join(name).symlink_metadata().is_ok_and(|metadata| {
            metadata.file_type().is_file() && metadata.len() == *expected_size
        })
    })
}

/// Prefixes [`verify_artifacts`]' size or SHA-256 mismatch, the one load
/// failure that lasts as long as the bundle files stay as they are.
const ARTIFACT_MISMATCH: &str = "artifact failed verification";

fn verify_artifacts(root: &Path, files: &[(&str, u64, &str)]) -> Result<(), SemanticUnavailable> {
    for (name, expected_size, expected_sha256) in files {
        let artifact = root.join(name);
        let metadata = artifact
            .symlink_metadata()
            .map_err(|error| unavailable(format!("inspect {}: {error}", artifact.display())))?;
        if !metadata.file_type().is_file()
            || metadata.len() != *expected_size
            || sha256(&artifact)? != *expected_sha256
        {
            return Err(unavailable(format!(
                "{ARTIFACT_MISMATCH}: {}",
                artifact.display()
            )));
        }
    }
    Ok(())
}

#[cfg(minilm)]
fn tokenizer_files(root: &Path) -> Result<TokenizerFiles, SemanticUnavailable> {
    let read = |name: &str| {
        let path = root.join(name);
        std::fs::read(&path)
            .map_err(|error| unavailable(format!("read {}: {error}", path.display())))
    };
    Ok(TokenizerFiles {
        tokenizer_file: read("tokenizer.json")?,
        config_file: read("config.json")?,
        special_tokens_map_file: read("special_tokens_map.json")?,
        tokenizer_config_file: read("tokenizer_config.json")?,
    })
}

#[cfg(minilm)]
fn load_verified_minilm(path: &Path) -> Result<LoadedModel, SemanticUnavailable> {
    verify_artifacts(path, &MINILM_FILES)?;
    let onnx = std::fs::read(path.join("onnx/model.onnx"))
        .map_err(|error| unavailable(format!("read MiniLM model: {error}")))?;
    let user_model =
        UserDefinedEmbeddingModel::new(onnx, tokenizer_files(path)?).with_pooling(Pooling::Mean);
    let model = TextEmbedding::try_new_from_user_defined(
        user_model,
        InitOptionsUserDefined::new()
            .with_max_length(MINILM_MAX_LENGTH)
            .with_intra_threads(MINILM_INTRA_THREADS),
    )
    .map_err(|error| unavailable(format!("initialize MiniLM: {error}")))?;
    let loaded = LoadedModel(tokio::sync::Mutex::new(model));
    let probe = loaded.encode(&["model verification".into()], ENCODE_CHUNK)?;
    validate_vectors(&probe, 1, MINILM_DIMENSIONS)?;
    Ok(loaded)
}

#[cfg(not(minilm))]
fn load_verified_minilm(_path: &Path) -> Result<LoadedModel, SemanticUnavailable> {
    Err(unavailable("MiniLM is not compiled for this target"))
}

#[cfg(minilm)]
fn load_verified_reranker(path: &Path) -> Result<TextRerank, SemanticUnavailable> {
    verify_artifacts(path, &RERANKER_FILES)?;
    let onnx = std::fs::read(path.join("onnx/model.onnx"))
        .map_err(|error| unavailable(format!("read reranker model: {error}")))?;
    let user_model =
        UserDefinedRerankingModel::new(OnnxSource::Memory(onnx), tokenizer_files(path)?);
    TextRerank::try_new_from_user_defined(
        user_model,
        RerankInitOptionsUserDefined::new()
            .with_max_length(RERANKER_MAX_LENGTH)
            .with_intra_threads(MINILM_INTRA_THREADS),
    )
    .map_err(|error| unavailable(format!("initialize reranker: {error}")))
}

#[cfg(minilm)]
fn map_rerank_results(
    candidate_ids: &[String],
    results: &[RerankResult],
) -> Result<Vec<(String, f64)>, SemanticUnavailable> {
    if results.len() != candidate_ids.len() {
        return Err(unavailable("reranker returned the wrong result count"));
    }
    let mut seen = vec![false; candidate_ids.len()];
    results
        .iter()
        .map(|result| {
            if !result.score.is_finite()
                || result.index >= candidate_ids.len()
                || seen[result.index]
            {
                return Err(unavailable("reranker returned invalid output"));
            }
            seen[result.index] = true;
            Ok((candidate_ids[result.index].clone(), f64::from(result.score)))
        })
        .collect()
}

#[cfg(minilm)]
fn normalize_minilm_embedding(embedding: &mut [f32]) -> Result<(), SemanticUnavailable> {
    if embedding.len() != MINILM_DIMENSIONS || embedding.iter().any(|value| !value.is_finite()) {
        return Err(unavailable("invalid MiniLM embedding dimensions or values"));
    }
    let norm_squared: f32 = embedding.iter().map(|value| value * value).sum();
    if !norm_squared.is_finite() || norm_squared <= f32::EPSILON {
        return Err(unavailable("invalid zero-length MiniLM embedding"));
    }
    let inverse_norm = norm_squared.sqrt().recip();
    for value in embedding {
        *value *= inverse_norm;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disabled_semantic_search_does_not_schedule_rebuilds() {
        let semantic = SemanticSearch::default();
        let tools = Arc::new(Vec::new());
        semantic.set_enabled(false);
        semantic.rebuild(tools.clone());
        assert!(semantic.inner.desired_catalog.lock().unwrap().is_none());
        semantic.set_enabled(true);
        semantic.rebuild(tools.clone());
        let fingerprint = tool_fingerprint(&tools);
        assert!(is_desired(&semantic.inner, &fingerprint));
        semantic.set_enabled(false);
        assert!(!is_desired(&semantic.inner, &fingerprint));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_download_retries_with_a_capped_backoff_until_it_succeeds() {
        let semantic = SemanticSearch::default();
        let mut calls = Vec::new();
        download_until_ready(&semantic, Path::new("bundle"), || {
            calls.push(tokio::time::Instant::now());
            assert!(semantic.inner.downloading.load(Ordering::Acquire));
            let succeed = calls.len() == 8;
            async move {
                if succeed {
                    Ok(())
                } else {
                    Err("offline".into())
                }
            }
        })
        .await;
        let pauses: Vec<u64> = calls.windows(2).map(|w| (w[1] - w[0]).as_secs()).collect();
        assert_eq!(pauses, [30, 60, 120, 240, 480, 600, 600]);
        assert!(!semantic.inner.downloading.load(Ordering::Acquire));
    }

    #[test]
    fn bundle_url_targets_the_pinned_revision() {
        assert_eq!(
            bundle_url(MINILM_REPOSITORY, MINILM_REVISION, "onnx/model.onnx"),
            format!(
                "https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/{MINILM_REVISION}/onnx/model.onnx"
            )
        );
    }

    #[test]
    fn progress_step_counts_tenths_and_saturates() {
        assert_eq!(progress_step(0, 100), 0);
        assert_eq!(progress_step(9, 100), 0);
        assert_eq!(progress_step(10, 100), 1);
        assert_eq!(progress_step(55, 100), 5);
        assert_eq!(progress_step(100, 100), 10);
        assert_eq!(progress_step(150, 100), 10, "never past 100%");
        assert_eq!(progress_step(0, 0), 10, "empty file is complete");
        assert_eq!(progress_step(u64::MAX, u64::MAX), 10, "no overflow");
    }

    #[test]
    fn bundle_complete_needs_every_pinned_file_at_its_size() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!bundle_complete(dir.path()));
        // Sparse files of the pinned lengths satisfy the metadata check
        // (the loader hashes them later; this predicate only gates download).
        for (sub, files) in [("", &MINILM_FILES[..]), ("reranker", &RERANKER_FILES[..])] {
            for (name, size, _) in files {
                let path = dir.path().join(sub).join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::File::create(&path)
                    .unwrap()
                    .set_len(*size)
                    .unwrap();
            }
        }
        assert!(bundle_complete(dir.path()));
        std::fs::File::create(dir.path().join("reranker/tokenizer.json"))
            .unwrap()
            .set_len(1)
            .unwrap();
        assert!(
            !bundle_complete(dir.path()),
            "a short file breaks completeness"
        );
    }

    /// Network: fetches ~180 MB from Hugging Face. Proves the pinned URLs,
    /// lengths and hashes still agree.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "downloads the pinned MiniLM bundle from Hugging Face"]
    async fn downloads_and_verifies_the_pinned_bundle() {
        // Show the progress lines under --nocapture.
        let _ = tracing_subscriber::fmt().with_env_filter("info").try_init();
        let dir = tempfile::tempdir().unwrap();
        download_bundle(dir.path())
            .await
            .expect("download + verify");
        assert!(bundle_complete(dir.path()));
        verify_artifacts(dir.path(), &MINILM_FILES).expect("embedding files verify");
        verify_artifacts(&dir.path().join("reranker"), &RERANKER_FILES)
            .expect("reranker files verify");
        // A second run is a no-op: everything already verifies.
        download_bundle(dir.path()).await.expect("idempotent");
    }

    #[test]
    fn vectors_require_exact_finite_dimensions() {
        assert!(validate_vectors(&[vec![0.0; MINILM_DIMENSIONS]], 1, MINILM_DIMENSIONS).is_ok());
        assert!(
            validate_vectors(&[vec![0.0; MINILM_DIMENSIONS - 1]], 1, MINILM_DIMENSIONS).is_err()
        );
        let mut non_finite = vec![0.0; MINILM_DIMENSIONS];
        non_finite[0] = f32::NAN;
        assert!(validate_vectors(&[non_finite], 1, MINILM_DIMENSIONS).is_err());
    }

    #[test]
    fn document_vectors_come_from_the_cache_or_the_fresh_encodes_in_order() {
        let texts = vec!["a".to_string(), "b".to_string(), "a".to_string()];
        let mut cache = HashMap::from([("b".to_string(), vec![2.0])]);
        let cached = vec![None, Some(vec![2.0]), None];
        let fresh = HashMap::from([("a".to_string(), vec![1.0])]);
        let vectors = fill_document_vectors(&mut cache, cached, &texts, fresh);
        assert_eq!(vectors, vec![vec![1.0], vec![2.0], vec![1.0]]);
        assert_eq!(cache.len(), 2);

        // Past the cap the cache restarts from this search's encodes.
        let mut full: HashMap<String, Vec<f32>> = (0..DOCUMENT_CACHE_MAX)
            .map(|i| (i.to_string(), vec![0.0]))
            .collect();
        let fresh = HashMap::from([("new".to_string(), vec![3.0])]);
        let vectors = fill_document_vectors(&mut full, vec![None], &["new".into()], fresh);
        assert_eq!(vectors, vec![vec![3.0]]);
        assert_eq!(full.len(), 1);
    }

    #[test]
    fn a_rebuild_encodes_only_texts_without_a_vector() {
        let encode = |text: &String| {
            let mut vector = vec![0.0; MINILM_DIMENSIONS];
            for (i, byte) in text.bytes().enumerate() {
                vector[i] = f32::from(byte);
            }
            vector
        };
        // A rebuild's encode-and-publish: the texts it encoded, after
        // comparing its vectors with a full encode's.
        let rebuild = |semantic: &SemanticSearch, texts: &[String]| {
            let mut encoded = Vec::new();
            let vectors = document_vectors(&semantic.inner, texts, |missing| {
                encoded = missing.to_vec();
                Ok(missing.iter().map(encode).collect())
            })
            .unwrap();
            assert_eq!(vectors, texts.iter().map(encode).collect::<Vec<_>>());
            semantic.set_desired_for_test("catalog");
            assert!(semantic.publish_for_test("catalog", texts.to_vec(), vectors));
            encoded
        };
        let semantic = SemanticSearch::default();
        let all: Vec<String> = (0..10).map(|i| format!("worker::fn{i}")).collect();
        assert_eq!(rebuild(&semantic, &all), all, "a first build encodes all");
        assert!(rebuild(&semantic, &all[3..]).is_empty(), "three left");
        assert!(rebuild(&semantic, &all).is_empty(), "and came back");
        let mut changed = all.clone();
        changed[4] = "worker::fn4 reworded".into();
        assert_eq!(rebuild(&semantic, &changed), [changed[4].clone()]);

        // The ad-hoc lanes may clear the cache, and a catalog may outgrow it:
        // the functions of the current index still keep their vectors.
        semantic.inner.document_vectors.lock().unwrap().clear();
        assert!(rebuild(&semantic, &changed).is_empty());

        // Vectors that fail validation are not kept.
        let bad = ["bad".to_string()];
        assert!(document_vectors(&semantic.inner, &bad, |_| Ok(vec![vec![1.0]])).is_err());
        assert_eq!(rebuild(&semantic, &bad), bad);
    }

    #[test]
    fn cosine_rank_is_ordered_thresholded_stable_and_rejects_stale_data() {
        let ids = ["b::same", "a::best", "c::low"];
        let vectors: [Vec<f32>; 3] = [vec![1.0, 0.0], vec![1.0, 0.0], vec![0.0, 1.0]];
        assert!(rank_vectors("old", "new", &ids, &vectors, &[1.0, 0.0], 0.5).is_err());
        assert_eq!(
            rank_vectors("new", "new", &ids, &vectors, &[1.0, 0.0], 0.5).unwrap(),
            vec![("a::best".into(), 1.0), ("b::same".into(), 1.0)]
        );
        assert!(rank_vectors("new", "new", &ids, &vectors, &[0.0, 0.0], 0.0).is_err());
    }

    #[test]
    fn a_search_ranks_only_the_index_rows_of_the_copies_it_holds() {
        let tool = |name: &str, description: &str| ToolSchema {
            name: name.into(),
            description: description.into(),
            parameters: serde_json::json!({ "type": "object", "properties": { "to": {}, "body": {} } }),
            namespaces: vec!["default".into()],
        };
        let default = tool("ops::run", "Resize an image. Keeps the aspect ratio.");
        let laptop = tool("ops::run", "Send email messages. Over smtp.");
        let mail = tool("mail::send", "Send mail.");
        // Cut at 160 bytes right after a space: the index's canonical text
        // drops that space, the raw copy's text keeps it.
        let long = tool("long::fn", &format!("{} tail", "x".repeat(159)));
        let corpus =
            canonical_tools(&[default.clone(), laptop.clone(), mail.clone(), long.clone()]);
        let index = DenseIndex {
            catalog_fingerprint: "catalog".into(),
            model_revision: MINILM_REVISION,
            function_ids: corpus.iter().map(|tool| tool.name.clone()).collect(),
            searchable_texts: corpus.iter().map(searchable_text).collect(),
            vectors: vec![vec![1.0]; corpus.len()],
        };
        let rows = |held: &[ToolSchema]| {
            let mut texts: Vec<&str> = held_rows(&index, held)
                .into_iter()
                .map(|row| index.searchable_texts[row].as_str())
                .collect();
            texts.sort_unstable();
            texts
        };
        assert_eq!(
            rows(&[laptop.clone(), mail.clone()]),
            [
                "mail::send Send mail. body to",
                "ops::run Send email messages. body to"
            ]
        );
        assert_eq!(
            rows(std::slice::from_ref(&laptop)),
            ["ops::run Send email messages. body to"]
        );
        assert_eq!(
            rows(std::slice::from_ref(&default)),
            ["ops::run Resize an image. body to"]
        );
        assert_eq!(rows(std::slice::from_ref(&long)).len(), 1);
        // A second copy whose text only the 160-byte cut made equal.
        let twin = tool("long::fn", &format!("{} other", "x".repeat(159)));
        let twins = DenseIndex {
            catalog_fingerprint: "catalog".into(),
            model_revision: MINILM_REVISION,
            function_ids: vec!["long::fn".into(); 2],
            searchable_texts: canonical_tools(&[long.clone(), twin])
                .iter()
                .map(searchable_text)
                .collect(),
            vectors: vec![vec![1.0]; 2],
        };
        assert_eq!(held_rows(&twins, &[long]), [0]);
        assert!(rows(&[tool("ops::run", "Something else.")]).is_empty());
    }

    #[test]
    fn weighted_rrf_uses_first_rank_and_deterministic_ties() {
        let fused = weighted_rrf(
            &[("a".into(), 9.0), ("a".into(), 8.0), ("b".into(), 7.0)],
            &[("b".into(), 1.0), ("c".into(), 0.5)],
            0.5,
        );
        let scores: std::collections::HashMap<_, _> = fused.iter().cloned().collect();
        assert!((scores["a"] - 1.0 / 61.0).abs() < 1e-12);
        assert!((scores["b"] - (1.0 / 62.0 + 0.5 / 61.0)).abs() < 1e-12);
        assert_eq!(fused.iter().filter(|(id, _)| id == "a").count(), 1);

        let tied = weighted_rrf(&[("b".into(), 1.0)], &[("a".into(), 1.0)], 1.0);
        assert_eq!(tied[0].0, "b");
    }

    #[test]
    fn chunked_encoding_keeps_order_and_length() {
        let texts: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let mut batches = Vec::new();
        let mut fake = |batch: &[String]| {
            batches.push(batch.len());
            Ok(batch
                .iter()
                .map(|t| vec![t.parse::<f32>().unwrap()])
                .collect())
        };
        let chunked = encode_chunked(&texts, EMBED_CHUNK, &mut fake).unwrap();
        let whole = encode_chunked(&texts, texts.len(), &mut fake).unwrap();
        assert_eq!(chunked, whole);
        assert_eq!(chunked.len(), texts.len());
        assert!(
            encode_chunked(&[], EMBED_CHUNK, &mut fake)
                .unwrap()
                .is_empty()
        );
        assert_eq!(batches, [8, 8, 4, 20]);
        assert!(encode_chunked(&texts, EMBED_CHUNK, |_| Err(unavailable("boom"))).is_err());
    }

    #[cfg(minilm)]
    #[tokio::test]
    async fn a_failed_verification_stands_until_the_bundle_changes() {
        let dir = tempfile::tempdir().unwrap();
        for (name, _, _) in MINILM_FILES {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        let semantic = SemanticSearch::new(Some(dir.path().into()));
        assert!(ensure_model(&semantic.inner).await.is_err());
        {
            let mut failed = semantic.inner.failed_load.lock().unwrap();
            let failed = failed.as_mut().unwrap();
            assert!(failed.1.is_none(), "no retry while the files stay");
            // Swap in a marker: only the cache can answer with it.
            failed.2 = "cached".into();
        }
        let cached = ensure_model(&semantic.inner).await.err().unwrap();
        assert_eq!(cached.0, "cached", "unchanged bundle: no reload");

        let tokenizer = std::fs::File::options()
            .write(true)
            .open(dir.path().join("tokenizer.json"))
            .unwrap();
        let mtime = tokenizer.metadata().unwrap().modified().unwrap();
        tokenizer
            .set_modified(mtime + std::time::Duration::from_secs(1))
            .unwrap();
        let reloaded = ensure_model(&semantic.inner).await.err().unwrap();
        assert_ne!(reloaded.0, "cached", "a touched file reloads");
    }

    #[tokio::test]
    async fn any_other_load_failure_is_retried_at_a_bounded_rate() {
        // An unreadable bundle (here: none) fails on I/O, not verification.
        let dir = tempfile::tempdir().unwrap();
        let semantic = SemanticSearch::new(Some(dir.path().into()));
        assert!(ensure_model(&semantic.inner).await.is_err());
        // Swap in a marker (only the cache can answer with it), expired or not.
        let mark = |expired: bool| {
            let mut failed = semantic.inner.failed_load.lock().unwrap();
            let failed = failed.as_mut().unwrap();
            assert!(failed.1.is_some(), "retried later");
            if expired {
                failed.1 = Some(Instant::now());
            }
            failed.2 = "cached".into();
        };
        mark(false);
        let cached = ensure_model(&semantic.inner).await.err().unwrap();
        assert_eq!(cached.0, "cached", "within LOAD_RETRY: no reload");

        mark(true);
        let retried = ensure_model(&semantic.inner).await.err().unwrap();
        assert_ne!(retried.0, "cached", "past LOAD_RETRY: reloads");
    }

    #[test]
    fn encoding_panics_are_contained() {
        assert!(catch_encoding(|| -> Vec<Vec<f32>> { panic!("tokenizer") }).is_err());
    }

    #[test]
    fn only_complete_latest_catalog_can_publish() {
        let semantic = SemanticSearch::default();
        semantic.set_desired_for_test("new");
        assert!(!semantic.publish_for_test(
            "old",
            vec!["old::fn".into()],
            vec![vec![0.0; MINILM_DIMENSIONS]]
        ));
        assert!(semantic.publish_for_test(
            "new",
            vec!["new::fn".into()],
            vec![vec![0.0; MINILM_DIMENSIONS]]
        ));
        assert_eq!(
            semantic.active_fingerprint_for_test().as_deref(),
            Some("new")
        );
        assert!(!semantic.publish_for_test("new", vec!["broken::fn".into()], Vec::new()));
    }

    #[cfg(minilm)]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires III_DIRECTORY_MINILM_MODEL_PATH and the pinned ONNX runtime"]
    async fn real_production_minilm_retrieval_and_reranker_round_trip() {
        let Ok(path) = std::env::var("III_DIRECTORY_MINILM_MODEL_PATH") else {
            return;
        };
        let tools = Arc::new(vec![
            ToolSchema {
                name: "web::fetch".into(),
                description: "Fetch a web page by URL and return its contents.".into(),
                parameters: serde_json::json!({"type": "object", "properties": {"url": {"type": "string"}}}),
                namespaces: Vec::new(),
            },
            ToolSchema {
                name: "email::send".into(),
                description: "Send an email message to a recipient.".into(),
                parameters: serde_json::json!({"type": "object", "properties": {"to": {"type": "string"}}}),
                namespaces: Vec::new(),
            },
            ToolSchema {
                name: "calendar::list".into(),
                description: "List calendar events in a time range.".into(),
                parameters: serde_json::json!({"type": "object"}),
                namespaces: Vec::new(),
            },
            // Two copies of one id that describe different things.
            ToolSchema {
                name: "ops::run".into(),
                description: "Resize an image to a given width.".into(),
                parameters: serde_json::json!({"type": "object"}),
                namespaces: vec!["default".into()],
            },
            ToolSchema {
                name: "ops::run".into(),
                description: "Send an email message to a recipient.".into(),
                parameters: serde_json::json!({"type": "object"}),
                namespaces: vec!["laptop".into()],
            },
        ]);
        let fingerprint = tool_fingerprint(&tools);
        let semantic = SemanticSearch::new(Some(path.into()));
        assert!(semantic.is_production_minilm());
        semantic.rebuild(tools.clone());
        let held = &tools[..3];

        let queries = vec!["download the contents of a web page".to_owned()];
        let ranked = tokio::time::timeout(std::time::Duration::from_secs(120), async {
            loop {
                if let Ok(ranked) = semantic.rank(&fingerprint, held, &queries, -1.0).await {
                    break ranked;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("MiniLM catalog preparation timed out");
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].len(), 3);
        let candidates = vec![ranked[0].iter().map(|(id, _)| id.clone()).collect()];
        let reranked = semantic
            .rerank(&fingerprint, held, &queries, &candidates)
            .await
            .unwrap();
        assert_eq!(reranked.len(), 1);
        assert_eq!(reranked[0].len(), 3);
        assert_eq!(reranked[0][0].0, "web::fetch");

        // Each search reads the copy of `ops::run` it holds: laptop's
        // (email) leads and outscores default's (image resizing).
        let email = vec!["send an email".to_owned()];
        let score = |lanes: &[Vec<(String, f64)>]| {
            lanes[0]
                .iter()
                .find(|(id, _)| id == "ops::run")
                .map(|(_, score)| *score)
                .unwrap()
        };
        let mut scores = Vec::new();
        for copy in [&tools[4], &tools[3]] {
            let held = vec![tools[0].clone(), tools[2].clone(), copy.clone()];
            let ranked = semantic
                .rank(&fingerprint, &held, &email, -1.0)
                .await
                .unwrap();
            assert_eq!(ranked[0].len(), 3);
            let candidates = vec![ranked[0].iter().map(|(id, _)| id.clone()).collect()];
            let reranked = semantic
                .rerank(&fingerprint, &held, &email, &candidates)
                .await
                .unwrap();
            if scores.is_empty() {
                assert_eq!(ranked[0][0].0, "ops::run", "{ranked:?}");
                assert_eq!(reranked[0][0].0, "ops::run", "{reranked:?}");
            }
            scores.push((score(&ranked), score(&reranked)));
        }
        assert!(scores[0].0 > scores[1].0, "{scores:?}");
        assert!(scores[0].1 > scores[1].1, "{scores:?}");

        // The embed surface's chunks give exactly the vectors of one batch.
        let texts: Vec<String> = (0..20)
            .map(|i| format!("memory {i}: {}", "the user brews coffee ".repeat(i)))
            .collect();
        let chunked = semantic.embed(texts.clone()).await.unwrap();
        let model = ensure_model(&semantic.inner).await.unwrap();
        let whole = tokio::task::spawn_blocking(move || model.encode(&texts, texts.len()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(chunked, whole);

        // A catalog that grows from a part ends with a full build's vectors.
        let index = |semantic: &SemanticSearch| semantic.inner.active.read().unwrap().clone();
        let grown = SemanticSearch::new(semantic.inner.model_dir.clone());
        for part in [&tools[1..3], &tools[..]] {
            grown.rebuild(Arc::new(part.to_vec()));
            let fingerprint = tool_fingerprint(part);
            tokio::time::timeout(std::time::Duration::from_secs(120), async {
                while grown.active_fingerprint_for_test().as_ref() != Some(&fingerprint) {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            })
            .await
            .expect("MiniLM catalog preparation timed out");
        }
        let (full, grown) = (index(&semantic).unwrap(), index(&grown).unwrap());
        assert_eq!(grown.function_ids, full.function_ids);
        assert_eq!(grown.searchable_texts, full.searchable_texts);
        // ONNX rounds a text's vector differently by the batch it shares.
        let drift = grown
            .vectors
            .iter()
            .flatten()
            .zip(full.vectors.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(drift < 1e-6, "{drift}");
    }
}
