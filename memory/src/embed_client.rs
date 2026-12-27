//! Fail-soft client for `router::embed` plus the vector backfill task.
//! Embeddings are derived data: every failure here degrades recall to
//! BM25 + entities (and recall responses say so), never blocks a turn,
//! and never touches memory integrity.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

use crate::config::EmbedTarget;
use crate::deps::Deps;
use crate::providers::embed_providers;
use crate::store::Bank;
use crate::types::Memory;

/// Query-path budget: the pre-generate hook runs inside a 3s harness
/// timeout, so the embed call must fail fast and fail open.
const QUERY_EMBED_TIMEOUT_MS: u64 = 2_000;
/// Backfill batches are off every hot path; give the provider room.
const BACKFILL_TIMEOUT_MS: u64 = 20_000;
const BACKFILL_BATCH: usize = 64;
/// Backfill rounds per pass — caps one pass at ~640 embeddings so a huge
/// legacy bank fills over several passes instead of one giant burst.
const BACKFILL_ROUNDS: usize = 10;

/// One `router::embed` reply: the model the provider REPORTS (what the
/// vectors' space actually is, whatever was requested) and one vector per
/// input, in input order.
pub type Embedded = (String, Vec<Vec<f32>>);

/// The only path to `router::embed`. For a `local_only` target the router is
/// first asked for its embedding providers, on every call: an older router,
/// which would ignore `local_only`, is never sent a text.
pub async fn embed_texts(
    iii: &IIIClient,
    target: &EmbedTarget,
    texts: &[String],
    timeout_ms: u64,
) -> Result<Embedded, String> {
    let mut payload = json!({ "input": texts });
    if !target.model.is_empty() {
        payload["model"] = json!(target.model);
    }
    if !target.provider.is_empty() {
        payload["provider"] = json!(target.provider);
    }
    if target.local_only {
        let listed = embed_providers(iii, true, timeout_ms)
            .await
            .map_err(|e| format!("local-only mode: {e}"))?;
        if target.provider.is_empty() && listed.automatic.is_none() {
            return Err("local-only mode: no embedding provider runs on this machine".into());
        }
        payload["local_only"] = json!(true);
    }
    let reply = iii
        .call(CallRequest {
            function_id: "router::embed".into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map_err(|e| e.to_string())?;
    // The router always names the model; a reply without one cannot be
    // placed in a space, so it is not used.
    let reported = reply
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .ok_or("the reply names no model")?
        .to_string();
    let embeddings: Vec<Vec<f32>> =
        serde_json::from_value(reply.get("embeddings").cloned().unwrap_or(Value::Null))
            .map_err(|e| format!("unreadable embeddings: {e}"))?;
    if embeddings.len() != texts.len() {
        return Err(format!(
            "{} vectors for {} texts",
            embeddings.len(),
            texts.len()
        ));
    }
    learn_model(target, &reported, reply["provider"].as_str());
    Ok((reported, embeddings))
}

/// The model that compares texts by meaning, and where it runs: every
/// question asked by meaning, and every memory, goes there to be embedded.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
pub struct Embedding {
    /// As its provider reports it.
    pub model: String,
    /// The router's name for the provider; null when it gave none.
    pub provider: Option<String>,
    /// True for the engine's own model, which `iii-directory` runs, and for
    /// any one that answers in local-only mode: no text leaves this machine.
    /// Of another one only `memory::providers` can tell.
    pub here: bool,
}

/// The provider `iii-directory` serves the engine's own model as.
const LOCAL_PROVIDER: &str = "minilm";

/// Per configured target (an empty model = the provider's default), the model
/// the provider last reported for it: the space every stored vector must be in.
/// Learned from every embed reply (queries, backfill, canaries), so a
/// provider whose default changes is noticed on its next reply.
fn current_models() -> std::sync::MutexGuard<'static, HashMap<EmbedTarget, Embedding>> {
    static CURRENT: OnceLock<Mutex<HashMap<EmbedTarget, Embedding>>> = OnceLock::new();
    CURRENT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn learn_model(configured: &EmbedTarget, reported: &str, provider: Option<&str>) {
    let mut map = current_models();
    let known = map
        .get(configured)
        .is_some_and(|e| e.model == reported && e.provider.as_deref() == provider);
    if !known {
        let embedding = Embedding {
            model: reported.to_string(),
            provider: provider.map(str::to_string),
            here: configured.local_only || provider == Some(LOCAL_PROVIDER),
        };
        map.insert(configured.clone(), embedding);
    }
}

/// The model that answers for `configured`, once it did.
pub(crate) fn current_embedding(configured: &EmbedTarget) -> Option<Embedding> {
    current_models().get(configured).cloned()
}

pub(crate) fn current_model(configured: &EmbedTarget) -> Option<String> {
    current_embedding(configured).map(|e| e.model)
}

/// The model `provider` reported for `target`, if it is the one that last
/// answered it: another provider's model says nothing about this one.
pub(crate) fn reported_model(target: &EmbedTarget, provider: &str) -> Option<String> {
    current_embedding(target)
        .filter(|e| e.provider.as_deref() == Some(provider))
        .map(|e| e.model)
}

/// A query embedding and the model the provider reported for it: recall
/// compares it only with vectors stored under exactly that model.
#[derive(Clone)]
pub struct QueryVector {
    pub model: String,
    pub v: Vec<f32>,
}

impl QueryVector {
    /// `(vector, model)` as `Bank::recall` takes them; `(None, "")` when the
    /// query was not embedded.
    pub fn split(query: Option<&QueryVector>) -> (Option<&[f32]>, &str) {
        query.map_or((None, ""), |q| (Some(q.v.as_slice()), q.model.as_str()))
    }
}

/// Set while query embeds fail: semantic recall is unavailable.
static SEMANTIC_DOWN: AtomicBool = AtomicBool::new(false);

/// Per target, why its latest query embed failed, until one answers. A query
/// can outlive the configuration it started with, so its answer says nothing
/// about another target.
static QUERY_ERRORS: LazyLock<Mutex<HashMap<EmbedTarget, String>>> = LazyLock::new(Mutex::default);

fn record_query(target: &EmbedTarget, error: Option<&String>) {
    let mut errors = QUERY_ERRORS.lock().unwrap_or_else(|e| e.into_inner());
    match error {
        Some(why) => errors.insert(target.clone(), why.clone()),
        None => errors.remove(target),
    };
}

/// Why recall runs lexical-only under `target`, if its latest query embed
/// failed.
pub(crate) fn query_error(target: &EmbedTarget) -> Option<String> {
    QUERY_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(target)
        .cloned()
}

/// Records whether a query embed `answered`; true only when that flips
/// semantic recall: the first failure since boot or since the last answer,
/// or the first answer after a failure.
fn availability_flips(down: &AtomicBool, answered: bool) -> bool {
    down.swap(!answered, Ordering::Relaxed) == answered
}

/// Embed the query for one recall. `Err` (disabled, router absent, no
/// embed provider, timeout) means lexical-only recall this turn and says
/// why. An outage logs one WARN, its end one INFO, repeats DEBUG.
pub async fn query_vector(deps: &Deps, query: &str) -> Result<QueryVector, String> {
    let cfg = deps.config().await;
    if !cfg.embeddings_enabled {
        return Err("embeddings disabled by config".into());
    }
    let target = cfg.embed_target();
    let embedded = embed_texts(
        &deps.iii,
        &target,
        &[query.to_string()],
        QUERY_EMBED_TIMEOUT_MS,
    )
    .await;
    record_query(&target, embedded.as_ref().err());
    let flips = availability_flips(&SEMANTIC_DOWN, embedded.is_ok());
    match &embedded {
        Err(e) if flips => {
            tracing::warn!(reason = %e, "semantic recall unavailable; recall is lexical-only")
        }
        Err(e) => tracing::debug!(reason = %e, "semantic recall still unavailable"),
        Ok(_) if flips => tracing::info!("semantic recall available again"),
        Ok(_) => {}
    }
    let (model, mut vectors) = embedded?;
    Ok(QueryVector {
        model,
        v: vectors.pop().ok_or("the reply holds no vector")?,
    })
}

/// [`query_vector`] for a question a person tries out (`memory::preview`).
/// The last one's is kept in RAM until another is asked: tried again because
/// a memory changed, it is sent nowhere.
pub async fn question_vector(deps: &Deps, query: &str) -> Result<QueryVector, String> {
    type Last = Option<(EmbedTarget, String, QueryVector)>;
    static LAST: Mutex<Last> = Mutex::new(None);
    let last = || LAST.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = deps.config().await;
    let (enabled, configured) = (cfg.embeddings_enabled, cfg.embed_target());
    drop(cfg);
    let kept = last().as_ref().and_then(|(target, question, vector)| {
        let same = *target == configured
            && question == query
            && current_model(&configured).as_ref() == Some(&vector.model);
        same.then(|| vector.clone())
    });
    if let Some(vector) = kept.filter(|_| enabled) {
        return Ok(vector);
    }
    let vector = query_vector(deps, query).await?;
    *last() = Some((configured, query.to_string(), vector.clone()));
    Ok(vector)
}

/// Embed a bank's new text off the caller's path — after extraction, an
/// explicit save, or a text edit — so it is semantically recallable (and a
/// semantic consolidation candidate) within seconds, not after a restart.
pub fn spawn_backfill(deps: &Deps, bank_name: &str) {
    tokio::spawn(backfill_bank(Arc::new(deps.clone()), bank_name.to_string()));
}

/// One backfill pass over a single bank: embed live memories that have no
/// vector yet, in bounded batches. Spawn-and-forget.
pub async fn backfill_bank(deps: Arc<Deps>, bank_name: String) {
    let cfg = deps.config().await;
    if !cfg.embeddings_enabled {
        return;
    }
    let store = deps.store().await;
    let Ok(bank) = store.bank(&bank_name).await else {
        return;
    };
    let configured = cfg.embed_target();
    let known = current_model(&configured);
    let total = backfill_pass(&bank, known, |texts| {
        let (deps, configured, name) = (deps.clone(), configured.clone(), bank_name.clone());
        async move {
            // Read before every batch: a pass can outlive the configuration it
            // started with, and local-only mode must stop the next call.
            let now = deps.config().await;
            if !now.embeddings_enabled || now.embed_target() != configured {
                return None;
            }
            embed_texts(&deps.iii, &configured, &texts, BACKFILL_TIMEOUT_MS)
                .await
                .inspect_err(|e| {
                    tracing::debug!(error = %e, "router::embed failed");
                    embed_errors().insert(name, (Some(configured), e.clone()));
                })
                .ok()
        }
    })
    .await;
    if total > 0 {
        tracing::info!(bank = %bank_name, embedded = total, "vector backfill pass complete");
    }
    // Covered again: an older failure no longer explains a gap.
    let space = current_model(&configured).unwrap_or_default();
    if bank.unembedded(1, &space).await.is_empty() {
        embed_errors().remove(&bank_name);
    }
}

/// Why a backfill pass failed: `router::embed` with its target, or the write,
/// which is of no target.
type BackfillError = (Option<EmbedTarget>, String);

/// Per bank, the latest failure of a backfill pass, kept until a pass leaves
/// the bank with nothing to embed.
fn embed_errors() -> std::sync::MutexGuard<'static, HashMap<String, BackfillError>> {
    static ERRORS: OnceLock<Mutex<HashMap<String, BackfillError>>> = OnceLock::new();
    ERRORS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Why `bank`'s backfill last failed to embed, while it still has work left.
pub fn last_embed_error(bank: &str) -> Option<String> {
    embed_errors().get(bank).map(|(_, why)| why.clone())
}

/// Why some bank still waits for vectors under `target`, the first by name.
pub(crate) fn backfill_error(target: &EmbedTarget) -> Option<String> {
    embed_errors()
        .iter()
        .filter(|(_, (failed, _))| failed.as_ref().is_none_or(|t| t == target))
        .min_by_key(|(bank, _)| bank.as_str())
        .map(|(bank, (_, why))| format!("bank {bank}: {why}"))
}

/// One mutex per bank name. Parallel saves, extraction, and the boot
/// catch-up each spawn a pass; unserialized, every pass would list and embed
/// the same pending memories. Serialized, a later pass finds them embedded.
fn bank_lock(bank: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(bank.to_string())
        .or_default()
        .clone()
}

/// A text the provider rejects outright (one over a llama.cpp server's batch
/// size, say) fails every batch it is in, so it would otherwise keep every
/// memory of its bank from getting a vector. Such texts are found one at a
/// time and sit out windows for [`REJECT_COOLDOWN`], keyed by memory AND
/// text: an edit that fixes the text is embedded at once.
const REJECT_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(600);
/// Embedded alone after a failed batch to tell "the provider is down"
/// (this fails too) from "the provider rejects a text in the batch".
const CANARY: &str = "ok";

fn rejected() -> &'static Mutex<HashMap<String, std::time::Instant>> {
    static REJECTED: OnceLock<Mutex<HashMap<String, std::time::Instant>>> = OnceLock::new();
    REJECTED.get_or_init(Default::default)
}

fn reject_key(bank: &str, memory: &Memory) -> String {
    format!("{bank}\0{}\0{}", memory.id, memory.text)
}

fn reject(bank: &Bank, memories: &[&Memory]) {
    let mut map = rejected().lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    for memory in memories {
        map.insert(reject_key(&bank.name, memory), now);
    }
}

/// The next window of backfill work: unembedded memories, minus texts the
/// provider rejected within the cooldown (only filtered when this bank has
/// any, so the common case stays a bounded scan).
async fn next_window(bank: &Bank, model: &str) -> Vec<Memory> {
    let fresh: std::collections::HashSet<String> = {
        let mut map = rejected().lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, at| at.elapsed() < REJECT_COOLDOWN);
        let prefix = format!("{}\0", bank.name);
        map.keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect()
    };
    if fresh.is_empty() {
        return bank.unembedded(BACKFILL_BATCH, model).await;
    }
    let mut pending = bank.unembedded(usize::MAX, model).await;
    pending.retain(|m| !fresh.contains(&reject_key(&bank.name, m)));
    pending.truncate(BACKFILL_BATCH);
    pending
}

/// Store one embedding; `Err` when the sidecar write failed (stop the pass).
async fn store(bank: &Bank, model: &str, memory: &Memory, v: Vec<f32>) -> Result<bool, ()> {
    bank.set_vector(&memory.id, model, &memory.text, v)
        .await
        .map_err(|e| not_stored(bank, &e))
}

/// Says why no vector is kept: in the log, and in `memory::doctor`.
fn not_stored(bank: &Bank, e: &crate::error::MemoryError) {
    tracing::warn!(bank = %bank.name, error = %e, "vector write failed");
    let why = format!("vectors not stored: {e}");
    embed_errors().insert(bank.name.clone(), (None, why));
}

/// The backfill loop with the embedder injected (`router::embed` in
/// production). `known` is the model the provider last reported (`None`
/// before any reply): vectors stored under any other model are in another
/// space and get re-embedded. Returns how many vectors it stored.
async fn backfill_pass<F, Fut>(bank: &Bank, known: Option<String>, mut embed: F) -> usize
where
    F: FnMut(Vec<String>) -> Fut,
    Fut: Future<Output = Option<Embedded>>,
{
    let lock = bank_lock(&bank.name);
    let _pass = lock.lock().await;
    // "" = space not known yet: only vectorless memories are work. With
    // vectors stored, ask once which space they must be in.
    let mut current = known.unwrap_or_default();
    if current.is_empty() && bank.vector_count().await > 0 {
        match embed(vec![CANARY.to_string()]).await {
            Some((reported, _)) => current = reported,
            None => return 0,
        }
    }
    let mut total = 0usize;
    for _ in 0..BACKFILL_ROUNDS {
        let pending = next_window(bank, &current).await;
        if pending.is_empty() {
            break;
        }
        // While another process has the sidecar, their vectors would be
        // thrown away, and the same texts sent again a minute later.
        if let Err(e) = bank.takes_vectors().await {
            not_stored(bank, &e);
            return total;
        }
        let texts: Vec<String> = pending.iter().map(|f| f.text.clone()).collect();
        if let Some((reported, vectors)) = embed(texts).await {
            // A new space (the provider's default changed mid-pass): the
            // next round re-lists everything stored under the old one.
            current = reported;
            for (memory, v) in pending.iter().zip(vectors) {
                let Ok(stored) = store(bank, &current, memory, v).await else {
                    return total;
                };
                total += usize::from(stored);
            }
            continue;
        }
        // The batch failed. A failing canary means the provider is down: a
        // later pass retries, and no text is blamed for it.
        match embed(vec![CANARY.to_string()]).await {
            Some((reported, _)) => current = reported,
            None => break,
        }
        // The provider answers, so it rejects some text here: embed one at a
        // time. A failure is blamed on its text only once the provider is
        // seen answering after it (a later success, or a canary at the end
        // or after three failures in a row), so dying mid-loop blames none.
        let mut suspects: Vec<&Memory> = Vec::new();
        for memory in &pending {
            match embed(vec![memory.text.clone()]).await {
                Some((reported, mut v)) if v.len() == 1 => {
                    reject(bank, &suspects);
                    suspects.clear();
                    current = reported;
                    let Ok(stored) = store(bank, &current, memory, v.remove(0)).await else {
                        return total;
                    };
                    total += usize::from(stored);
                }
                _ => {
                    suspects.push(memory);
                    if suspects.len() == 3 {
                        if embed(vec![CANARY.to_string()]).await.is_none() {
                            return total;
                        }
                        reject(bank, &suspects);
                        suspects.clear();
                    }
                }
            }
        }
        if !suspects.is_empty() {
            if embed(vec![CANARY.to_string()]).await.is_none() {
                return total;
            }
            reject(bank, &suspects);
        }
    }
    total
}

/// Backfill sweep across every bank: first 20 s after boot (so llm-router
/// and its providers finish their own boot), then every minute. Event
/// passes (save, edit, extraction) are the fast path; the sweep is what
/// finishes work they leave behind — a failed embed in a bank that then
/// goes quiet, a provider up late, the per-pass cap, a newly pinned
/// `embedding_model`, a reload. With nothing pending it is one RAM scan per
/// bank and no router call; with no embed provider installed, two
/// fast-failing `router::embed` calls (batch and canary) per bank per minute.
pub fn backfill_all(deps: Arc<Deps>) {
    tokio::spawn(async move {
        let mut wait = std::time::Duration::from_secs(20);
        loop {
            tokio::time::sleep(wait).await;
            // ponytail: fixed 1-min retry, no per-bank backoff; add backoff
            // if a persistently failing provider makes the minutely retry
            // costly.
            wait = std::time::Duration::from_secs(60);
            for bank in deps.store().await.bank_names().await {
                backfill_bank(deps.clone(), bank).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use crate::types::{Confidence, Memory, fingerprint, now_ms};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn memory(text: &str) -> Memory {
        Memory {
            id: fingerprint(text),
            text: text.into(),
            entities: vec![],
            tags: vec![],
            confidence: Confidence::Stated,
            corroboration: 0,
            pinned: false,
            source: None,
            created_at: now_ms(),
            updated_at: now_ms(),
            invalid_at: None,
            superseded_by: None,
            revision: 0,
            stated_at: None,
        }
    }

    async fn bank(dir: &tempfile::TempDir, name: &str) -> Arc<Bank> {
        let store = Store::open(dir.path().to_path_buf()).unwrap();
        store.ensure_bank(name, None).await.unwrap().0
    }

    #[tokio::test]
    async fn a_save_and_a_text_edit_become_semantically_recallable() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-save").await;
        let saved = memory("user lives in lisbon");
        bank.commit(saved.clone()).await.unwrap();
        let seen = Mutex::new(Vec::new());
        let embed = |texts: Vec<String>| {
            let v = texts.iter().map(|_| vec![1.0, 0.0]).collect();
            seen.lock().unwrap().extend(texts);
            async move { Some(("m".to_string(), v)) }
        };

        assert_eq!(backfill_pass(&bank, Some("m".into()), embed).await, 1);
        let hits = bank.semantic(&[1.0, 0.0], "m", 5, false).await;
        assert_eq!(hits[0].0.id, saved.id);

        // The edit drops the old text's vector; the next pass embeds the new.
        let mut edited = saved.clone();
        edited.text = "user lives in porto".into();
        edited.revision += 1;
        bank.commit(edited).await.unwrap();
        assert_eq!(backfill_pass(&bank, Some("m".into()), embed).await, 1);
        assert_eq!(
            *seen.lock().unwrap(),
            ["user lives in lisbon", "user lives in porto"]
        );
    }

    #[tokio::test]
    async fn no_text_is_sent_while_another_process_has_the_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-held").await;
        bank.commit(memory("user keeps bees")).await.unwrap();
        let known = || Some("m".to_string());
        let sent = AtomicUsize::new(0);
        let embed = |texts: Vec<String>| {
            sent.fetch_add(texts.len(), Ordering::SeqCst);
            let v = texts.iter().map(|_| vec![1.0, 0.0]).collect();
            async move { Some(("m".to_string(), v)) }
        };
        // A lock is of who opened the file: this is another one.
        let other = std::fs::File::create(bank.dir().join("vectors.lock")).unwrap();
        other.lock().unwrap();
        for _ in 0..2 {
            assert_eq!(backfill_pass(&bank, known(), embed).await, 0);
        }
        assert_eq!(sent.load(Ordering::SeqCst), 0);
        let why = last_embed_error("embed-held").unwrap();
        assert!(why.contains("another process holds vectors.lock"), "{why}");

        // Taken while they are embedded: they are lost, and it says so too.
        other.unlock().unwrap();
        embed_errors().remove("embed-held");
        let taken = |texts: Vec<String>| {
            other.lock().unwrap();
            embed(texts)
        };
        assert_eq!(backfill_pass(&bank, known(), taken).await, 0);
        assert_eq!(sent.load(Ordering::SeqCst), 1);
        assert!(last_embed_error("embed-held").is_some());

        drop(other);
        assert_eq!(backfill_pass(&bank, known(), embed).await, 1);
    }

    #[tokio::test]
    async fn concurrent_passes_embed_each_memory_once() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-concurrent").await;
        bank.commit(memory("user prefers tea")).await.unwrap();
        let embedded = AtomicUsize::new(0);
        let embed = |texts: Vec<String>| {
            embedded.fetch_add(texts.len(), Ordering::SeqCst);
            async move {
                // Yield mid-embed so the other pass runs while this one
                // waits on the "provider".
                tokio::task::yield_now().await;
                Some((
                    "m".to_string(),
                    texts.iter().map(|_| vec![1.0, 0.0]).collect(),
                ))
            }
        };

        let (a, b) = tokio::join!(
            backfill_pass(&bank, Some("m".into()), embed),
            backfill_pass(&bank, Some("m".into()), embed)
        );
        assert_eq!(a + b, 1);
        assert_eq!(embedded.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_edit_during_the_embed_discards_the_old_texts_vector() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-race").await;
        let saved = memory("user lives in lisbon");
        bank.commit(saved.clone()).await.unwrap();
        let mut edited = saved.clone();
        edited.text = "user lives in porto".into();
        edited.revision += 1;
        let edit_pending = std::sync::atomic::AtomicBool::new(true);
        // One axis per city, so the stored vector tells which text it embeds.
        // The edit lands while the provider is still embedding "lisbon".
        let embed = |texts: Vec<String>| {
            let edit = edit_pending
                .swap(false, Ordering::SeqCst)
                .then(|| (bank.clone(), edited.clone()));
            async move {
                if let Some((bank, edited)) = edit {
                    bank.commit(edited).await.unwrap();
                }
                let axis = |t: &String| match t.contains("porto") {
                    true => vec![0.0, 1.0],
                    false => vec![1.0, 0.0],
                };
                Some(("m".to_string(), texts.iter().map(axis).collect()))
            }
        };

        // The stale "lisbon" vector is discarded; the next round embeds porto.
        assert_eq!(backfill_pass(&bank, Some("m".into()), embed).await, 1);
        assert!(bank.semantic(&[1.0, 0.0], "m", 5, false).await.is_empty());
        assert_eq!(bank.semantic(&[0.0, 1.0], "m", 5, false).await.len(), 1);
    }

    #[tokio::test]
    async fn a_failed_embed_leaves_the_memory_for_the_next_pass() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-failed").await;
        bank.commit(memory("user owns a bike")).await.unwrap();

        assert_eq!(
            backfill_pass(&bank, Some("m".into()), |_| async { None }).await,
            0
        );
        assert_eq!(bank.unembedded(10, "m").await.len(), 1);
    }

    /// A provider that rejects any batch holding a "REJECTED" text.
    fn picky(
        calls: &AtomicUsize,
    ) -> impl FnMut(Vec<String>) -> std::future::Ready<Option<Embedded>> + '_ {
        move |texts: Vec<String>| {
            calls.fetch_add(1, Ordering::SeqCst);
            let ok = !texts.iter().any(|t| t.contains("REJECTED"));
            std::future::ready(ok.then(|| {
                (
                    "m".to_string(),
                    texts.iter().map(|_| vec![1.0, 0.0]).collect(),
                )
            }))
        }
    }

    #[tokio::test]
    async fn a_rejected_text_does_not_block_the_rest_of_the_bank() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-rejected").await;
        for t in [
            "REJECTED oversized text",
            "user owns a bike",
            "user likes tea",
        ] {
            bank.commit(memory(t)).await.unwrap();
        }
        let calls = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&calls)).await,
            2
        );

        // A later save: the rejected text sits out, the batch succeeds.
        bank.commit(memory("user plays chess")).await.unwrap();
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&calls)).await,
            1
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one clean batch");
        let left = bank.unembedded(10, "m").await;
        assert_eq!(left.len(), 1);
        assert!(left[0].text.starts_with("REJECTED"));
    }

    #[tokio::test]
    async fn rejected_texts_up_front_cost_no_extra_pass() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-rejected-two").await;
        for t in [
            "REJECTED one",
            "REJECTED two",
            "REJECTED three",
            "user owns a bike",
        ] {
            bank.commit(memory(t)).await.unwrap();
        }
        let calls = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&calls)).await,
            1
        );
        assert_eq!(bank.unembedded(10, "m").await.len(), 3);
    }

    #[tokio::test]
    async fn an_edit_that_fixes_a_rejected_text_is_embedded_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-rejected-edit").await;
        let mut bad = memory("REJECTED oversized text");
        bank.commit(bad.clone()).await.unwrap();
        bank.commit(memory("user owns a bike")).await.unwrap();
        let calls = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&calls)).await,
            1
        );

        bad.text = "user keeps it short".into();
        bad.revision += 1;
        bank.commit(bad).await.unwrap();
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&calls)).await,
            1
        );
        assert!(bank.unembedded(10, "m").await.is_empty());
    }

    #[tokio::test]
    async fn a_lone_rejected_text_sits_out_the_next_pass() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-rejected-lone").await;
        bank.commit(memory("REJECTED alone")).await.unwrap();
        let calls = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&calls)).await,
            0
        );
        // Batch, canary, the text alone (a second chance), canary.
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&calls)).await,
            0
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0, "sits out the cooldown");
    }

    #[tokio::test]
    async fn a_lone_text_survives_one_transient_failure() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-lone-blip").await;
        bank.commit(memory("user owns a bike")).await.unwrap();
        let calls = AtomicUsize::new(0);
        // The batch call blips; everything after it answers.
        let blip = |texts: Vec<String>| {
            let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
            let v = (!first).then(|| {
                (
                    "m".to_string(),
                    texts.iter().map(|_| vec![1.0, 0.0]).collect(),
                )
            });
            async move { v }
        };
        assert_eq!(backfill_pass(&bank, Some("m".into()), blip).await, 1);
    }

    #[tokio::test]
    async fn a_provider_dying_mid_loop_blames_no_text() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-dies").await;
        for t in [
            "user owns a bike",
            "user likes tea",
            "user plays chess",
            "user rows on weekends",
        ] {
            bank.commit(memory(t)).await.unwrap();
        }
        let calls = AtomicUsize::new(0);
        // The batch fails, the canary answers, the provider is gone for the
        // next four calls, then back. Three failed singles must re-check the
        // provider (and stop) rather than blame them on a later success.
        let dying = |texts: Vec<String>| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            let up = n == 1 || n >= 6;
            let v = up.then(|| {
                (
                    "m".to_string(),
                    texts.iter().map(|_| vec![1.0, 0.0]).collect(),
                )
            });
            async move { v }
        };
        assert_eq!(backfill_pass(&bank, Some("m".into()), dying).await, 0);

        // Back up: none of the four sits out, one batch embeds them all.
        let healthy = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&healthy)).await,
            4
        );
        assert_eq!(healthy.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_outage_blames_no_text() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-outage").await;
        bank.commit(memory("user owns a bike")).await.unwrap();
        let calls = AtomicUsize::new(0);
        let down = |_: Vec<String>| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { None }
        };
        for _ in 0..5 {
            assert_eq!(backfill_pass(&bank, Some("m".into()), down).await, 0);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 10, "batch + canary per pass");

        // Back up, with two rejected saves arriving: the good text lands.
        for t in ["REJECTED one", "REJECTED two"] {
            bank.commit(memory(t)).await.unwrap();
        }
        let picky_calls = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), picky(&picky_calls)).await,
            1
        );
    }

    /// A provider whose every reply reports `model`.
    fn reporting<'a>(
        model: &'static str,
        calls: &'a AtomicUsize,
    ) -> impl FnMut(Vec<String>) -> std::future::Ready<Option<Embedded>> + 'a {
        move |texts: Vec<String>| {
            calls.fetch_add(1, Ordering::SeqCst);
            let v = texts.iter().map(|_| vec![0.0, 1.0]).collect();
            std::future::ready(Some((model.to_string(), v)))
        }
    }

    #[tokio::test]
    async fn a_default_model_change_re_embeds_into_the_new_space() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-default-change").await;
        let m = memory("user owns a bike");
        bank.commit(m.clone()).await.unwrap();
        // Embedded while the provider's default was "old-default" (the
        // configured embedding_model was "" both times).
        bank.set_vector(&m.id, "old-default", &m.text, vec![1.0, 0.0])
            .await
            .unwrap();

        // A fresh process: nothing known yet, so one canary learns the space.
        let calls = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, None, reporting("new-default", &calls)).await,
            1
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2, "canary + one batch");
        assert!(
            bank.semantic(&[1.0, 0.0], "new-default", 5, false)
                .await
                .is_empty()
        );
        assert_eq!(
            bank.semantic(&[0.0, 1.0], "new-default", 5, false)
                .await
                .len(),
            1
        );
        assert!(
            bank.semantic(&[1.0, 0.0], "old-default", 5, false)
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_switch_from_a_pinned_model_to_the_default_re_embeds() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-pinned-to-default").await;
        let m = memory("user likes tea");
        bank.commit(m.clone()).await.unwrap();
        // Embedded under the pinned model (and tagged with what the provider
        // reported for it).
        bank.set_vector(&m.id, "text-embedding-3-large", &m.text, vec![1.0, 0.0])
            .await
            .unwrap();
        // embedding_model is now "": the provider default reports another model.
        let calls = AtomicUsize::new(0);
        let known = Some("text-embedding-3-small".to_string());
        assert_eq!(
            backfill_pass(&bank, known, reporting("text-embedding-3-small", &calls)).await,
            1
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1, "space known: no canary");
        let hits = bank
            .semantic(&[0.0, 1.0], "text-embedding-3-small", 5, false)
            .await;
        assert_eq!(hits.len(), 1);
    }

    #[tokio::test]
    async fn vectors_in_the_current_space_cost_no_call() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-current").await;
        let m = memory("user plays chess");
        bank.commit(m.clone()).await.unwrap();
        bank.set_vector(&m.id, "m", &m.text, vec![1.0, 0.0])
            .await
            .unwrap();
        let calls = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, Some("m".into()), reporting("m", &calls)).await,
            0
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_space_change_mid_pass_re_lists_the_old_space() {
        let dir = tempfile::tempdir().unwrap();
        let bank = bank(&dir, "embed-mid-pass").await;
        let old = memory("user rows on weekends");
        bank.commit(old.clone()).await.unwrap();
        bank.set_vector(&old.id, "m1", &old.text, vec![1.0, 0.0])
            .await
            .unwrap();
        bank.commit(memory("user collects stamps")).await.unwrap(); // vectorless
        // The pass believes the space is m1; the provider now answers m2.
        let calls = AtomicUsize::new(0);
        assert_eq!(
            backfill_pass(&bank, Some("m1".into()), reporting("m2", &calls)).await,
            2
        );
        assert_eq!(bank.semantic(&[0.0, 1.0], "m2", 5, false).await.len(), 2);
    }

    #[tokio::test]
    async fn a_pass_that_leaves_nothing_to_embed_forgets_the_embed_error() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::config::WorkerConfig {
            embeddings_enabled: true,
            embedding_model: "forget-test".into(),
            ..Default::default()
        };
        // An empty bank: the pass calls no embedder.
        let deps = crate::deps::offline_deps(dir.path(), cfg);
        deps.store()
            .await
            .ensure_bank("covered", None)
            .await
            .unwrap();
        embed_errors().insert("covered".into(), (None, "router::embed timed out".into()));
        assert!(last_embed_error("covered").is_some());
        backfill_bank(Arc::new(deps), "covered".into()).await;
        assert_eq!(last_embed_error("covered"), None);
    }

    #[test]
    fn the_current_space_is_learned_per_configured_model() {
        let target = |provider: &str, model: &str| EmbedTarget {
            provider: provider.into(),
            model: model.into(),
            local_only: false,
        };
        learn_model(&target("", "pinned-x"), "pinned-x-reported", None);
        learn_model(&target("", ""), "default-reported", None);
        learn_model(&target("minilm", ""), "minilm-reported", None);
        assert_eq!(
            current_model(&target("", "pinned-x")).as_deref(),
            Some("pinned-x-reported")
        );
        assert_eq!(
            current_model(&target("", "")).as_deref(),
            Some("default-reported")
        );
        learn_model(&target("", ""), "default-changed", None);
        assert_eq!(
            current_model(&target("", "")).as_deref(),
            Some("default-changed")
        );
        assert_eq!(
            current_model(&target("minilm", "")).as_deref(),
            Some("minilm-reported"),
            "another provider's default is another space"
        );
        assert_eq!(current_model(&target("", "never-seen")), None);
    }

    #[test]
    fn a_late_answer_for_one_target_keeps_anothers_error() {
        let target = |provider: &str| EmbedTarget {
            provider: provider.into(),
            model: "late-answer-test".into(),
            local_only: false,
        };
        record_query(&target("b"), Some(&"429".to_string()));
        record_query(&target("a"), None);
        assert_eq!(query_error(&target("b")).as_deref(), Some("429"));
        record_query(&target("b"), None);
        assert_eq!(query_error(&target("b")), None);
    }

    #[test]
    fn an_outage_warns_once_until_an_embed_answers() {
        let down = AtomicBool::new(false);
        assert!(!availability_flips(&down, true), "up since boot");
        assert!(availability_flips(&down, false), "the first failure");
        assert!(!availability_flips(&down, false), "a repeat");
        assert!(availability_flips(&down, true), "back");
        assert!(!availability_flips(&down, true));
        assert!(availability_flips(&down, false), "the next outage");
        let boot = AtomicBool::new(false);
        assert!(availability_flips(&boot, false), "failing from boot");
    }
}
