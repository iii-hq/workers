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
    /// Also why: the words each recalled memory was matched by, and the
    /// memories that came close and are not told.
    #[serde(default)]
    pub explain: bool,
    /// Look for the question by its words alone, on this engine: it is sent
    /// to no embedding model, and what only its meaning would bring is
    /// missing. Default false: by meaning too, as a turn does.
    #[serde(default)]
    pub by_words: bool,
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
    /// With `explain`: the question's words it was matched by. Empty: it is
    /// close in meaning alone. Absent on a pinned one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Vec<hooks::Matched>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PreviewLeftOut {
    pub memory: Memory,
    /// The bank holding it, when not `bank`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<String>,
    pub reason: hooks::LeftOut,
    /// The question's words it does hold.
    pub by: Vec<hooks::Matched>,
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
    /// `none` when none did: no question, a bank with nothing yet, or
    /// memories that are not injected).
    pub retrieval: String,
    /// Whether sessions here are given memories at all (`inject_memories`);
    /// false for a deleted bank too.
    pub injects_memories: bool,
    /// With `explain`: the closest memories the turn is not given, best
    /// first, 20 at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_out: Option<Vec<PreviewLeftOut>>,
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
    let mut why = hooks::Explained {
        by_words: req.by_words,
        ..Default::default()
    };
    let injected = if deleted {
        hooks::Injection::none()
    } else {
        // A hypothetical message has no window: nothing was injected yet.
        let seen = std::collections::HashSet::new();
        let layers = scope.layers(&cfg.default_bank);
        hooks::injection_explained(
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
            Some(&mut why),
        )
        .await
    };
    let other = |held: String| (held != bank_name).then_some(held);
    let (mut by, left_out) = if req.explain {
        (Some(why.by), Some(why.left_out))
    } else {
        (None, None)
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
                by: by.as_mut().and_then(|by| by.remove(&memory.id)),
                memory,
                score,
                bank: other(held),
            })
            .collect(),
        pinned_skipped: injected.pinned_skipped,
        message: injected.message,
        retrieval: injected.retrieval.into(),
        injects_memories: cfg.inject_memories && !deleted,
        left_out: left_out.map(|left_out| {
            left_out
                .into_iter()
                .map(|left| PreviewLeftOut {
                    memory: left.memory,
                    bank: other(left.bank),
                    reason: left.why,
                    by: left.by,
                })
                .collect()
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::{LeftOut, Matched};
    use crate::types::{Confidence, TRANSIENT_MAX_AGE_DAYS, fingerprint, now_ms};

    fn line(text: &str, entity: &str, days_ago: u64) -> Memory {
        let at = now_ms() - days_ago * 86_400_000;
        Memory {
            id: fingerprint(text),
            text: text.into(),
            entities: vec![entity.into()],
            tags: vec![],
            confidence: Confidence::Extracted,
            corroboration: 0,
            pinned: false,
            source: None,
            created_at: at,
            updated_at: at,
            invalid_at: None,
            superseded_by: None,
            revision: 0,
            stated_at: Some(at),
        }
    }

    #[tokio::test]
    async fn no_question_is_not_memories_off() {
        let said = async |inject_memories, bank: &str, query: &str| {
            let dir = tempfile::tempdir().unwrap();
            let cfg = crate::config::WorkerConfig {
                embeddings_enabled: false,
                inject_memories,
                ..Default::default()
            };
            let deps = crate::deps::offline_deps(dir.path(), cfg);
            let store = deps.store().await;
            for name in ["shop", "gone"] {
                store.ensure_bank(name, None).await.unwrap();
            }
            store.trash_bank("gone", "main").await.unwrap();
            let request = PreviewRequest {
                bank: Some(bank.into()),
                query: query.into(),
                explain: true,
                by_words: true,
            };
            let told = preview(&deps, request).await.unwrap();
            (told.retrieval, told.injects_memories)
        };
        let none = |injects| ("none".to_string(), injects);
        assert_eq!(said(true, "shop", "").await, none(true));
        assert!(said(true, "shop", "sync").await.1);
        // A new install has no bank yet: nothing to look in, and not off.
        assert_eq!(said(true, "main", "sync").await, none(true));
        assert_eq!(said(true, "gone", "sync").await, none(false));
        assert_eq!(said(false, "shop", "sync").await, none(false));
        assert_eq!(said(false, "shop", "").await, none(false));
    }

    #[tokio::test]
    async fn explain_says_why_each_line_is_told_or_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::config::WorkerConfig {
            embeddings_enabled: false,
            ..Default::default()
        };
        let deps = crate::deps::offline_deps(dir.path(), cfg);
        let bank = deps.store().await.ensure_bank("shop", None).await.unwrap();
        for m in [
            line("The stock sync always retries three times.", "sync", 1),
            line("The sync has a labels printer.", "stock", 2),
            line("A returned item counts as stock.", "returns", 3),
            line(
                "The stock sync broke in #466.",
                "sync",
                TRANSIENT_MAX_AGE_DAYS + 2,
            ),
            line("Leo owns billing.", "billing", 1),
            Memory {
                pinned: true,
                ..line("Ana wants small pull requests.", "reviews", 1)
            },
        ] {
            bank.0.commit(m).await.unwrap();
        }
        let ask = async |explain| {
            preview(
                &deps,
                PreviewRequest {
                    bank: Some("shop".into()),
                    query: "Why did the stock sync fail?".into(),
                    explain,
                    by_words: false,
                },
            )
            .await
            .unwrap()
        };
        let why = ask(true).await;
        let words = |by: &[Matched]| -> Vec<(String, bool)> {
            by.iter().map(|w| (w.word.clone(), w.near)).collect()
        };
        let told: Vec<_> = why
            .memories
            .iter()
            .map(|m| (m.memory.text.as_str(), m.by.as_deref().map(words)))
            .collect();
        let own = |word: &str| (word.to_string(), false);
        assert_eq!(told[0], ("Ana wants small pull requests.", None), "pinned");
        assert!(told.contains(&(
            "The stock sync always retries three times.",
            Some(vec![own("stock"), own("sync")])
        )));
        assert!(
            told.contains(&(
                "The sync has a labels printer.",
                Some(vec![own("sync"), ("stock".to_string(), true)])
            )),
            "a word only its label holds is near: {told:?}"
        );
        let left: Vec<_> = why
            .left_out
            .unwrap()
            .into_iter()
            .map(|l| (l.memory.text, l.reason, words(&l.by)))
            .collect();
        assert!(left.contains(&(
            "A returned item counts as stock.".into(),
            LeftOut::OneWord,
            vec![own("stock")]
        )));
        assert!(left.contains(&(
            "The stock sync broke in #466.".into(),
            LeftOut::Ended,
            vec![own("stock"), own("sync")]
        )));
        assert_eq!(left.len(), 2, "one far from it is not close: {left:?}");

        // Not asked: the answer is as it was, and the same lines are told.
        let plain = ask(false).await;
        assert!(plain.left_out.is_none() && plain.memories.iter().all(|m| m.by.is_none()));
        assert_eq!(plain.message, why.message);
    }
}
