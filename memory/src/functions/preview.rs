//! `memory::preview` — the full injection dry-run. Where `memory::recall`
//! ranks memories, preview composes the ENTIRE memory payload a turn on
//! this bank would receive: the rules section exactly as it lands in the
//! system prompt (same budget, same truncation markers, same on/off
//! switches), the pinned memories every turn opens with and the recalled
//! ones AFTER the relevance cut and token budget, and the appended
//! `<memory>` message verbatim. Built by the
//! pre-generate hook's own [`hooks::injection`] — it cannot drift.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::MemoryError;
use crate::hooks;
use crate::types::Memory;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewRequest {
    /// Bank to preview; a directory's bank (`<name>-<6 hex>`) reads
    /// `default_bank` under it, as its turns do. Omitted: the calling
    /// session's bank with its layers (its agent profile's bank too), else
    /// the configured default.
    #[serde(default)]
    pub bank: Option<String>,
    /// The hypothetical user message (what someone would type in chat).
    pub query: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PreviewMemory {
    pub memory: Memory,
    /// Recall score; 0 for a pinned line, shown whatever the message asks.
    pub score: f32,
    /// The bank holding it, when not `bank`: the default bank, read under
    /// a bank the session's directory chose, or its agent profile's bank.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PreviewResponse {
    pub bank: String,
    /// The memory section appended to the system prompt (ambient header +
    /// rules) as the user's own session gets it, truncation markers included;
    /// a sub-agent's or automation session's header says nothing is captured.
    pub system_prompt_section: String,
    /// Rules included, and whether any were cut by `max_rule_chars`.
    pub rules: usize,
    pub rules_truncated: bool,
    /// Memories the turn would be handed, in injection order: the pinned
    /// ones first (`pinned_limit`, `pinned_max_chars`), then the recalled
    /// ones past the relevance cut and token budget.
    pub memories: Vec<PreviewMemory>,
    /// Pinned memories past the cap, by id: the least recently updated.
    pub pinned_skipped: Vec<String>,
    /// The appended `<memory>` message body, verbatim. With rules it can hold
    /// only the rules reminder while `memories` is empty; absent when neither
    /// a memory fits the budget nor a reminder applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Retrieval mode that ran (`bm25-entity` or `bm25-entity-semantic`;
    /// `none` when memories are not injected).
    pub retrieval: String,
}

pub async fn preview(deps: &Deps, req: PreviewRequest) -> Result<PreviewResponse, MemoryError> {
    let cfg = deps.capture_config().await;
    let explicit = req.bank.is_some();
    let mut scope = crate::scope::request_scope(deps, req.bank).await?;
    // A directory's bank named by the console previews as its turns read it.
    scope.derived |= explicit && crate::scope::directory_shaped(&scope.bank);
    let bank_name = scope.bank.as_str();
    crate::store::validate_name(bank_name)?;
    let store = deps.store().await;
    // A deleted bank gives a session no memory at all (`scope`), not the
    // header an unknown one gets.
    let deleted = store.bank(bank_name).await.is_err()
        && bank_name != cfg.default_bank
        && store.is_deleted(bank_name);
    let injected = if deleted {
        hooks::Injection::none()
    } else {
        // A hypothetical message has no window: nothing was injected yet.
        let seen = std::collections::HashSet::new();
        let layers = scope.layers(&cfg.default_bank);
        hooks::injection(
            deps,
            &cfg,
            bank_name,
            &layers,
            true,
            if !cfg.extraction_enabled {
                hooks::Capture::Save
            } else if cfg.agent_notes_in_captured {
                hooks::Capture::Noted
            } else {
                hooks::Capture::Extracted
            },
            Some(&req.query),
            &seen,
        )
        .await
    };
    Ok(PreviewResponse {
        bank: bank_name.to_string(),
        system_prompt_section: injected.section,
        rules: injected.rules,
        rules_truncated: injected.rules_truncated,
        memories: injected
            .memories
            .into_iter()
            .map(|(memory, score, held)| PreviewMemory {
                memory,
                score,
                bank: (held != bank_name).then_some(held),
            })
            .collect(),
        pinned_skipped: injected.pinned_skipped,
        message: injected.message,
        retrieval: injected.retrieval.into(),
    })
}
