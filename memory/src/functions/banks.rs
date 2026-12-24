//! `memory::bank::*` — banks as first-class named objects.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::embed_client::Embedding;
use crate::error::MemoryError;
use crate::store::Bank;
use crate::types::BankInfo;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BankCreateRequest {
    /// Bank name, `[a-z0-9][a-z0-9_-]{0,63}` (it becomes a folder name).
    pub name: String,
    /// Human description shown in listings and the console, and told to
    /// extraction as what this bank is for: it narrows what is kept.
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BankCreateResponse {
    pub bank: BankInfo,
    /// False when the bank already existed (create is idempotent).
    pub created: bool,
}

pub async fn create(
    deps: &Deps,
    req: BankCreateRequest,
) -> Result<BankCreateResponse, MemoryError> {
    crate::scope::human_only(super::BANK_CREATE_ID)?;
    let store = deps.store().await;
    let (bank, created) = store
        .ensure_bank(&req.name, req.description.as_deref())
        .await?;
    if created {
        deps.emitter.bank("created", &req.name).await;
    }
    Ok(BankCreateResponse {
        bank: info(deps, &bank).await,
        created,
    })
}

/// `bank`'s summary row: its counts, vector coverage and entity shape.
async fn info(deps: &Deps, bank: &Bank) -> BankInfo {
    let cfg = deps.config().await;
    let (memories, pinned) = bank.counts().await;
    let space = crate::embed_client::current_model(&cfg.embed_target()).unwrap_or_default();
    // Most used first, ties by name.
    let mut sizes = bank.entities(|_| true).await;
    sizes.retain(|(e, _)| e != crate::scope::LAYER_ENTITY);
    let over = |limit: usize| sizes.iter().filter(|(_, n)| *n > limit).count();
    let (largest_entity, largest_entity_memories) = sizes.first().cloned().unwrap_or_default();
    BankInfo {
        name: bank.name.clone(),
        description: bank.description.clone(),
        memories,
        vectors: bank.vector_coverage(&space).await.0,
        pinned,
        rules: bank.list_rules().map(|b| b.len()).unwrap_or(0),
        entities_over_link: over(crate::hooks::LINK_MAX_TAGGED),
        entities_over_pool: over(crate::hooks::POOL_PER_SLOT * cfg.recall_limit),
        largest_entity,
        largest_entity_memories,
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct BankListRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BankListResponse {
    pub banks: Vec<BankInfo>,
    /// The bank read under every repository's: what is about the user.
    pub default_bank: String,
    /// Pinned memories a chat is told first, at most.
    pub pinned_limit: usize,
    /// Whether recall also goes by meaning: an embedding model answered
    /// since this worker started. False: by words and labels alone.
    pub semantic: bool,
    /// Which model, and where; null while `semantic` is false.
    pub embedding: Option<Embedding>,
    /// Whether it is set to learn from conversations (`extraction_enabled`).
    /// False: it keeps only what is saved into it. Whether a model can do it
    /// now, and which: `memory::providers`.
    pub learns: bool,
}

pub async fn list(deps: &Deps, _req: BankListRequest) -> Result<BankListResponse, MemoryError> {
    let store = deps.store().await;
    let mut banks = Vec::new();
    for name in store.bank_names().await {
        let Ok(bank) = store.bank(&name).await else {
            continue;
        };
        banks.push(info(deps, &bank).await);
    }
    let cfg = deps.config().await;
    let embedding = crate::embed_client::current_embedding(&cfg.embed_target())
        .filter(|_| cfg.embeddings_enabled);
    Ok(BankListResponse {
        banks,
        default_bank: cfg.default_bank.clone(),
        pinned_limit: cfg.pinned_limit,
        semantic: embedding.is_some(),
        embedding,
        learns: cfg.extraction_enabled,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BankDeleteRequest {
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BankDeleteResponse {
    pub ok: bool,
    /// Where the bank folder was moved (under the store's `.trash/`).
    pub trashed_to: String,
}

pub async fn delete(
    deps: &Deps,
    req: BankDeleteRequest,
) -> Result<BankDeleteResponse, MemoryError> {
    crate::scope::human_only(super::BANK_DELETE_ID)?;
    let store = deps.store().await;
    let trashed_to = store
        .trash_bank(&req.name, &deps.config().await.default_bank)
        .await?;
    deps.emitter.bank("trashed", &req.name).await;
    Ok(BankDeleteResponse {
        ok: true,
        trashed_to,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerConfig;
    use crate::types::{Confidence, Memory, fingerprint, now_ms};

    fn line(text: &str, entities: &[&str]) -> Memory {
        Memory {
            id: fingerprint(text),
            text: text.into(),
            entities: entities.iter().map(|e| e.to_string()).collect(),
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

    #[tokio::test]
    async fn list_shows_the_vector_gap_and_the_largest_entity() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = WorkerConfig {
            embeddings_enabled: false,
            // A space no other test learns: any stored vector counts.
            embedding_model: "bank-list-test".into(),
            ..WorkerConfig::default()
        };
        let deps = crate::deps::offline_deps(dir.path(), cfg);
        let (bank, _) = deps.store().await.ensure_bank("main", None).await.unwrap();
        let mut lines: Vec<Memory> = (0..30)
            .map(|i| line(&format!("payments-api fact {i}"), &["payments-api", "user"]))
            .collect();
        lines.extend((0..5).map(|i| line(&format!("ledger fact {i}"), &["ledger"])));
        lines.push(line("the user prefers tabs", &["user"]));
        for m in &lines {
            bank.commit(m.clone()).await.unwrap();
        }

        // The provider is down: nothing is embedded yet.
        let info = list(&deps, BankListRequest {})
            .await
            .unwrap()
            .banks
            .remove(0);
        assert_eq!((info.memories, info.vectors), (36, 0));
        // `user`, on 31 lines, is no subject; `ledger` at 5 is not past the link limit.
        assert_eq!(info.largest_entity, "payments-api");
        assert_eq!(info.largest_entity_memories, 30);
        assert_eq!((info.entities_over_link, info.entities_over_pool), (1, 1));

        // The sweep re-embeds: the gap closes.
        for m in &lines {
            bank.set_vector(&m.id, "m", &m.text, vec![0.5])
                .await
                .unwrap();
        }
        let info = list(&deps, BankListRequest {})
            .await
            .unwrap()
            .banks
            .remove(0);
        assert_eq!(info.vectors, 36);
    }
}
