//! The public `memory::*` functions.
//!
//! Each `<area>.rs` holds the request/response types (serde +
//! `schemars::JsonSchema`, so the SDK emits request/response schemas) and
//! `pub async fn` handlers the registration closure wraps. Tests call the
//! same handlers directly, so engine-free tests exercise the exact
//! production code path.

pub mod banks;
pub mod correct;
pub mod items;
pub mod journal;
pub mod ops;
pub mod preview;
pub mod providers;
pub mod recall;
pub mod rest;
pub mod rules;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::MemoryError;
use crate::extract::past;
use crate::request::Fits;

pub const BANK_CREATE_ID: &str = "memory::bank::create";
pub const BANK_CREATE_DESC: &str = "Create a named memory bank: an isolated scope of rules and memories, e.g. one per \
     project or persona; its description tells extraction what the bank is for, narrowing \
     what is kept. Idempotent; sessions select it via metadata `memory_bank`.";

pub const BANK_LIST_ID: &str = "memory::bank::list";
pub const BANK_LIST_DESC: &str = "List every memory bank with memory/vector/rule/pin counts, its largest \
     entity and how many entities pass 5 and 4 x recall_limit live memories; with the default \
     bank, how many pinned memories a chat is told, and whether recall goes by meaning too.";

pub const BANK_DELETE_ID: &str = "memory::bank::delete";
pub const BANK_DELETE_DESC: &str =
    "Delete a memory bank: the folder moves to the store's .trash, recoverable by hand.";

pub const SAVE_ID: &str = "memory::save";
pub const SAVE_DESC: &str = "Save one memory explicitly. Content-fingerprinted: re-saving the same text reinforces \
     the existing memory instead of duplicating it. A text a newer memory superseded is \
     refused with `memory_retired`, naming that memory. Called from a turn it is the agent's \
     note: 3 to 500 characters, in the turn's own bank, at most `max_memories_per_turn` new \
     notes per turn, with that session and turn as its source; a pin, another bank, the \
     `user` entity and the `demoted-rule` tag are refused there, and so is a save from an \
     automation or test session. From a turn a repeat adds no corroboration: it restates the \
     turn's own note and leaves any other memory as it is. Needed where the `# Memory` header asks for it (a \
     sub-agent, extraction off): save what a later session would need. With \
     `agent_notes_in_captured` on, the user's own captured session is asked too, for a verified \
     finding its messages do not state.";

pub const GET_ID: &str = "memory::get";
pub const GET_DESC: &str = "Fetch one memory by id, including superseded/tombstoned records.";

pub const LIST_ID: &str = "memory::list";
pub const LIST_DESC: &str = "List a bank's memories page by page, newest first. `include_superseded` shows history \
     too, `titles` names the conversations they came from (outside a turn), and `until` says \
     when those that run out stop being told.";

pub const UPDATE_ID: &str = "memory::update";
pub const UPDATE_DESC: &str = "Revise a memory's text, entities, or pin flag in place (same id, bumped revision; the \
     prior revision stays in the on-disk log). A retired memory is refused with \
     `memory_retired`, naming the memory that replaced it. From a turn: only a note saved \
     from a turn, in the turn's own bank, never a pinned one, never the pin flag. `again` is a \
     person saying it once more: the count goes up, and a forgotten one is told again.";

pub const DELETE_ID: &str = "memory::delete";
pub const DELETE_DESC: &str = "Delete a memory (tombstone: sets invalid_at). It leaves recall immediately but stays \
     on disk, readable with include_superseded. From a turn: a memory the turn reads (its \
     bank's, or one recalled from a bank read under it); a pinned memory is refused.";

pub const PIN_ID: &str = "memory::pin";
pub const PIN_DESC: &str = "Pin or unpin a memory. A pinned memory is shown on every turn that reads its bank, \
     first in the memory message and under a cap (`pinned_limit`, `pinned_max_chars`), ranks \
     higher in recall and is untouchable by every automatic path. Refused from inside a turn.";

pub const SUPERSEDE_ID: &str = "memory::supersede";
pub const SUPERSEDE_DESC: &str = "Retire one memory in favor of another: tombstone with a superseded_by pointer, never a \
     plain delete. The consolidation seam; pinned memories cannot be superseded. reinforce \
     makes it a merge (the non-pinned survivor absorbs the retired record's observations); \
     reason is carried on the memory::on-item-changed events.";

pub const RESTORE_ID: &str = "memory::restore";
pub const RESTORE_DESC: &str = "Internal: take a change back. Each memory named returns to an earlier revision, its count, \
     pin and dates included, or is forgotten when the change made it; refused (`changed`) when \
     one of them changed since. A person's undo, refused from inside a turn.";

pub const MOVE_ID: &str = "memory::move";
pub const MOVE_DESC: &str = "Internal: take a memory to another bank, its count, pin, dates and source kept, and retire \
     it where it was: another set of chats is told it. Into the default bank it is told in every \
     repository. A person's choice, refused from inside a turn.";

pub const TAGS_ID: &str = "memory::tags";
pub const TAGS_DESC: &str = "List the tags across a bank's live memories with usage counts, most used first — the \
     filter source for tag-scoped list/recall.";

pub const PREVIEW_ID: &str = "memory::preview";
pub const PREVIEW_DESC: &str = "Preview the memory injection for a hypothetical chat message: the exact system-prompt \
     memory section a new session gets (rules, budgets, truncation markers; running sessions \
     receive changes as an appended update), the memories the turn would be handed (past \
     the relevance cut and token budget), and the appended message verbatim. Runs the \
     pre-generate hook's own code.";

pub const RECALL_ID: &str = "memory::recall";
pub const RECALL_DESC: &str = "Search a bank's memories relevant to a query (BM25 + entities + corroboration + \
     recency; no LLM). The same scorer the pre-generate hook uses; the hook injects only \
     the hits with evidence, one line per fact and the newer of a stated change, never an \
     unpinned work-item or transient line stated over 7 days ago, and memory::preview shows \
     exactly what it injects. mode lexical/semantic returns one raw \
     arm (plain BM25, or cosine).";

pub const CONVERSATIONS_ID: &str = "memory::conversations";
pub const CONVERSATIONS_DESC: &str = "Search a bank's past conversations for what was said (session-manager's word search; \
     no LLM): the user's and the agent's messages of the top-level user sessions whose turns \
     ran in that bank, never the calling session, a sub-agent, an automation or test session, \
     or function results. Every query word must match (as a word's start or a typo away) \
     somewhere in the session's messages of that bank; one line per session, its best message, which may hold only some of the words, redacted, past 1,000 \
     characters cut around the query's longest word, with the date it was written. When that line \
     does not hold the answer, call again with its session_id and entry_id: the conversation \
     around it comes back, the user's messages first, 500 characters each and 12,000 in all. \
     Lines are quotes, not memories: verify them, and memory::save what should be kept. From a turn: only the turn's own bank, and \
     never from an automation or test session. A bank created again under a deleted bank's \
     name finds only messages written after its latest deletion, and reads around none. retrieval \
     session-search-unavailable (no lines, NOT \"no match\") means session-manager did not \
     answer or cannot filter by bank.";

pub const RULE_LIST_ID: &str = "memory::rule::list";
pub const RULE_LIST_DESC: &str = "List a bank's rules (markdown, injected whole into the system prompt on every turn). \
     Stored as plain files under the bank's rules/ folder; editing them by hand is equivalent. \
     Content is returned redacted, as it is injected.";

pub const RULE_SET_ID: &str = "memory::rule::set";
pub const RULE_SET_DESC: &str = "Create or replace one rule (atomic write; empty content removes it). With `expected`, \
     the write is refused as `rule_changed` when the rule no longer holds that content. Rules \
     are plain markdown files under the bank's rules/ folder.";

pub const DOCTOR_ID: &str = "memory::doctor";
pub const DOCTOR_DESC: &str = "Self-test memory end to end: data-dir writability, a scratch-bank write/read/delete \
     roundtrip, sibling reachability (router, session-manager, state), whether embeddings \
     answer, each bank's vector coverage and the embed error stalling its backfill, whether \
     recent extraction passes failed, which model extraction calls and why, \
     how many extraction jobs wait in the dead-letter queue, and what extraction spent (model \
     calls, tokens, the router's cost) and wrote since boot. Reports degraded states explicitly, not \
     a bare process-up health.";

pub const PROVIDERS_ID: &str = "memory::providers";
pub const PROVIDERS_DESC: &str = "Where extraction and embeddings send data: for each, the provider and model used, why that \
     one, whether it runs on this machine (local, remote or unknown), what blocks it and its \
     latest failure, plus the providers `embedding_provider` can name and the other workers \
     that send memories to a model, which local-only mode does not cover. Reads the live \
     configuration, or a draft of it given as fields. Calls no provider.";

pub const LOCAL_ONLY_ID: &str = "memory::local-only";
pub const LOCAL_ONLY_DESC: &str = "Internal: turn local-only mode on or off and leave the rest of the configuration as it \
     is stored; in force once this answers. `memory::providers` says of a draft where the text \
     would go. A person's choice, refused from inside a turn.";

pub const RELOAD_ID: &str = "memory::reload";
pub const RELOAD_DESC: &str = "Drop all in-RAM state and reload every bank from disk — the recovery hatch after editing \
     bank files by hand.";

/// Register one typed handler under `id`, mapping `MemoryError` into the
/// bus error shape (`code: message`). `title` is what a person calls it;
/// without one it is plumbing, hidden from the discoverable list.
fn register<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    title: Option<&str>,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, MemoryError>> + Send + 'static,
{
    let metadata = match title {
        Some(title) => json!({ "title": title }),
        None => json!({ "internal": true, "trace_hidden": true }),
    };
    register_with(iii, deps, id, description, metadata, handler);
}

/// [`register`] with the metadata as it is given. Its `needs_human` says whether
/// a person must allow each call an agent makes of the function.
fn register_with<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    metadata: Value,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, MemoryError>> + Send + 'static,
{
    let deps = deps.clone();
    let reg = RegisterFunction::new_async(move |req: Fits<Req>| {
        let deps = deps.clone();
        let handler = handler.clone();
        async move { handler(deps, req.get()?).await.map_err(Error::from) }
    })
    .description(description);
    iii.register_function(id, reg.metadata(metadata));
}

pub fn register_all(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    register(
        iii,
        deps,
        BANK_CREATE_ID,
        BANK_CREATE_DESC,
        Some("Make a new place for memories"),
        |d, r| async move { banks::create(&d, r).await },
    );
    register(
        iii,
        deps,
        BANK_LIST_ID,
        BANK_LIST_DESC,
        Some("List the places that hold memories"),
        |d, r| async move { banks::list(&d, r).await },
    );
    register(
        iii,
        deps,
        BANK_DELETE_ID,
        BANK_DELETE_DESC,
        Some("Delete a place and what it holds"),
        |d, r| async move { banks::delete(&d, r).await },
    );
    register(
        iii,
        deps,
        SAVE_ID,
        SAVE_DESC,
        Some("Save something to remember"),
        |d, r| async move { items::save(&d, r).await },
    );
    register(
        iii,
        deps,
        GET_ID,
        GET_DESC,
        Some("See one memory, even a forgotten one"),
        |d, r| async move { items::get(&d, r).await },
    );
    register(
        iii,
        deps,
        LIST_ID,
        LIST_DESC,
        Some("List a place's memories, newest first"),
        |d, r| async move { items::list(&d, r).await },
    );
    register(
        iii,
        deps,
        UPDATE_ID,
        UPDATE_DESC,
        Some("Change what a memory says"),
        |d, r| async move { items::update(&d, r).await },
    );
    register(
        iii,
        deps,
        DELETE_ID,
        DELETE_DESC,
        Some("Forget a memory"),
        |d, r| async move { items::delete(&d, r).await },
    );
    register(
        iii,
        deps,
        PIN_ID,
        PIN_DESC,
        Some("Pin a memory for every chat"),
        |d, r| async move { items::pin(&d, r).await },
    );
    register(
        iii,
        deps,
        SUPERSEDE_ID,
        SUPERSEDE_DESC,
        Some("Replace one memory with another"),
        |d, r| async move { items::supersede(&d, r).await },
    );
    register(
        iii,
        deps,
        TAGS_ID,
        TAGS_DESC,
        Some("List the tags, most used first"),
        |d, r| async move { items::tags(&d, r).await },
    );
    register(
        iii,
        deps,
        PREVIEW_ID,
        PREVIEW_DESC,
        Some("See what a chat would be told"),
        |d, r| async move { preview::preview(&d, r).await },
    );
    register(
        iii,
        deps,
        RECALL_ID,
        RECALL_DESC,
        Some("Find the memories that fit a question"),
        |d, r| async move { recall::recall(&d, r).await },
    );
    register(
        iii,
        deps,
        CONVERSATIONS_ID,
        CONVERSATIONS_DESC,
        Some("Search what was said in past chats"),
        |d, r| async move { past::conversations(&d, r).await },
    );
    register(
        iii,
        deps,
        RULE_LIST_ID,
        RULE_LIST_DESC,
        Some("Read the rules chats are given"),
        |d, r| async move { rules::list(&d, r).await },
    );
    register(
        iii,
        deps,
        RULE_SET_ID,
        RULE_SET_DESC,
        Some("Write or remove a rule"),
        |d, r| async move { rules::set(&d, r).await },
    );
    register(
        iii,
        deps,
        DOCTOR_ID,
        DOCTOR_DESC,
        Some("Check that remembering works"),
        |d, r| async move { ops::doctor(&d, r).await },
    );
    register_with(
        iii,
        deps,
        PROVIDERS_ID,
        PROVIDERS_DESC,
        json!({ "title": "See where the memory's text goes", "needs_human": false }),
        |d, r| async move { providers::providers(&d, r).await },
    );
    register(
        iii,
        deps,
        RELOAD_ID,
        RELOAD_DESC,
        Some("Read memories again from their files"),
        |d, r| async move { ops::reload(&d, r).await },
    );
    // The verify tier's seams: internal, out of `catalog()` and `call_json`.
    register(
        iii,
        deps,
        correct::TRANSCRIPT_ID,
        correct::TRANSCRIPT_DESC,
        None,
        |d, r| async move { correct::transcript(&d, r).await },
    );
    register(
        iii,
        deps,
        correct::CORRECT_ID,
        correct::CORRECT_DESC,
        None,
        |d, r| async move { correct::correct(&d, r).await },
    );
    // A person's pages: what changed, a new place, undo, and where the text
    // may go. As above.
    register(
        iii,
        deps,
        journal::JOURNAL_ID,
        journal::JOURNAL_DESC,
        None,
        |d, r| async move { journal::journal(&d, r).await },
    );
    register(
        iii,
        deps,
        RESTORE_ID,
        RESTORE_DESC,
        None,
        |d, r| async move { items::restore(&d, r).await },
    );
    register(iii, deps, MOVE_ID, MOVE_DESC, None, |d, r| async move {
        items::move_to(&d, r).await
    });
    register(
        iii,
        deps,
        LOCAL_ONLY_ID,
        LOCAL_ONLY_DESC,
        None,
        |d, r| async move { providers::set_local_only(&d, r).await },
    );

    tracing::info!("all memory::* functions registered");
}

/// Run the public function `function_id` on a JSON input, as its
/// registration does: the input is decoded into the function's request
/// type (a mismatch is `invalid_input`) and the result encoded as JSON.
/// `None` when no public function has that id.
pub async fn call_json(
    deps: &Deps,
    function_id: &str,
    input: Value,
) -> Option<Result<Value, MemoryError>> {
    let result = match function_id {
        BANK_CREATE_ID => json_call(input, |r| banks::create(deps, r)).await,
        BANK_LIST_ID => json_call(input, |r| banks::list(deps, r)).await,
        BANK_DELETE_ID => json_call(input, |r| banks::delete(deps, r)).await,
        SAVE_ID => json_call(input, |r| items::save(deps, r)).await,
        GET_ID => json_call(input, |r| items::get(deps, r)).await,
        LIST_ID => json_call(input, |r| items::list(deps, r)).await,
        UPDATE_ID => json_call(input, |r| items::update(deps, r)).await,
        DELETE_ID => json_call(input, |r| items::delete(deps, r)).await,
        PIN_ID => json_call(input, |r| items::pin(deps, r)).await,
        SUPERSEDE_ID => json_call(input, |r| items::supersede(deps, r)).await,
        TAGS_ID => json_call(input, |r| items::tags(deps, r)).await,
        PREVIEW_ID => json_call(input, |r| preview::preview(deps, r)).await,
        RECALL_ID => json_call(input, |r| recall::recall(deps, r)).await,
        CONVERSATIONS_ID => json_call(input, |r| past::conversations(deps, r)).await,
        RULE_LIST_ID => json_call(input, |r| rules::list(deps, r)).await,
        RULE_SET_ID => json_call(input, |r| rules::set(deps, r)).await,
        DOCTOR_ID => json_call(input, |r| ops::doctor(deps, r)).await,
        PROVIDERS_ID => json_call(input, |r| providers::providers(deps, r)).await,
        RELOAD_ID => json_call(input, |r| ops::reload(deps, r)).await,
        _ => return None,
    };
    Some(result)
}

async fn json_call<Req, Resp, F, Fut>(input: Value, handler: F) -> Result<Value, MemoryError>
where
    Req: DeserializeOwned,
    Resp: Serialize,
    F: FnOnce(Req) -> Fut,
    Fut: Future<Output = Result<Resp, MemoryError>>,
{
    let request = crate::request::read(input).map_err(MemoryError::InvalidInput)?;
    let response = handler(request).await?;
    serde_json::to_value(response)
        .map_err(|e| MemoryError::Storage(format!("the response did not serialize: {e}")))
}

/// One function's complete agent-facing wire surface: id, registration
/// description, and the schemars-derived request/response schemas.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Schema generation MUST mirror iii-sdk's internal `json_schema_for`
/// (`SchemaSettings::draft07()` on the handler's request/response types)
/// so a catalog snapshot pins exactly what registration emits.
fn schema_of<T: schemars::JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req, Resp>(function_id: &'static str, description: &'static str) -> FunctionSpec
where
    Req: schemars::JsonSchema,
    Resp: schemars::JsonSchema,
{
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

/// The full wire-surface catalog, in registration order. Golden-tested in
/// `tests/schemas.rs`; keep in lockstep with `register_all`.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<banks::BankCreateRequest, banks::BankCreateResponse>(
            BANK_CREATE_ID,
            BANK_CREATE_DESC,
        ),
        spec::<banks::BankListRequest, banks::BankListResponse>(BANK_LIST_ID, BANK_LIST_DESC),
        spec::<banks::BankDeleteRequest, banks::BankDeleteResponse>(
            BANK_DELETE_ID,
            BANK_DELETE_DESC,
        ),
        spec::<items::SaveRequest, items::SaveResponse>(SAVE_ID, SAVE_DESC),
        spec::<items::GetRequest, items::GetResponse>(GET_ID, GET_DESC),
        spec::<items::ListRequest, items::ListResponse>(LIST_ID, LIST_DESC),
        spec::<items::UpdateRequest, items::MemoryResponse>(UPDATE_ID, UPDATE_DESC),
        spec::<items::DeleteRequest, items::MemoryResponse>(DELETE_ID, DELETE_DESC),
        spec::<items::PinRequest, items::MemoryResponse>(PIN_ID, PIN_DESC),
        spec::<items::SupersedeRequest, items::SupersedeResponse>(SUPERSEDE_ID, SUPERSEDE_DESC),
        spec::<items::TagsRequest, items::TagsResponse>(TAGS_ID, TAGS_DESC),
        spec::<preview::PreviewRequest, preview::PreviewResponse>(PREVIEW_ID, PREVIEW_DESC),
        spec::<recall::RecallRequest, recall::RecallResponse>(RECALL_ID, RECALL_DESC),
        spec::<past::ConversationsRequest, past::ConversationsResponse>(
            CONVERSATIONS_ID,
            CONVERSATIONS_DESC,
        ),
        spec::<rules::RuleListRequest, rules::RuleListResponse>(RULE_LIST_ID, RULE_LIST_DESC),
        spec::<rules::RuleSetRequest, rules::RuleSetResponse>(RULE_SET_ID, RULE_SET_DESC),
        spec::<ops::DoctorRequest, ops::DoctorResponse>(DOCTOR_ID, DOCTOR_DESC),
        spec::<providers::ProvidersRequest, providers::ProvidersResponse>(
            PROVIDERS_ID,
            PROVIDERS_DESC,
        ),
        spec::<ops::ReloadRequest, ops::ReloadResponse>(RELOAD_ID, RELOAD_DESC),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerConfig;
    use crate::types::Memory;

    fn deps(dir: &std::path::Path) -> Deps {
        crate::deps::offline_deps(
            dir,
            WorkerConfig {
                embeddings_enabled: false,
                ..WorkerConfig::default()
            },
        )
    }

    /// `call` made from inside an agent turn: refused as `forbidden`, naming `id`.
    async fn refused<T: std::fmt::Debug>(
        id: &str,
        call: impl Future<Output = Result<T, MemoryError>>,
    ) {
        let err = crate::scope::in_turn("s-agent", "t-agent", call)
            .await
            .unwrap_err();
        assert!(matches!(err, MemoryError::Forbidden(_)), "{err}");
        assert!(err.to_string().contains(id), "{err}");
    }

    async fn saved(deps: &Deps, text: &str) -> Memory {
        let req = items::SaveRequest {
            bank: Some("blog".into()),
            text: text.into(),
            entities: vec![],
            tags: vec![],
            pinned: false,
            session_id: None,
        };
        items::save(deps, req).await.unwrap().memory
    }

    #[tokio::test]
    async fn bank_create_is_refused_from_a_turn_and_runs_outside_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let req = || banks::BankCreateRequest {
            name: "blog".into(),
            description: None,
        };
        refused(BANK_CREATE_ID, banks::create(&deps, req())).await;
        assert!(deps.store().await.bank("blog").await.is_err());
        assert!(banks::create(&deps, req()).await.unwrap().created);
    }

    #[tokio::test]
    async fn bank_delete_is_refused_from_a_turn_and_runs_outside_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let store = deps.store().await;
        store.ensure_bank("blog", None).await.unwrap();
        let req = || banks::BankDeleteRequest {
            name: "blog".into(),
        };
        refused(BANK_DELETE_ID, banks::delete(&deps, req())).await;
        assert!(store.bank("blog").await.is_ok());
        assert!(banks::delete(&deps, req()).await.unwrap().ok);
        assert!(store.bank("blog").await.is_err());
    }

    #[tokio::test]
    async fn rule_set_is_refused_from_a_turn_and_runs_outside_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let req = || rules::RuleSetRequest {
            bank: Some("blog".into()),
            name: "style".into(),
            content: "No em-dashes.".into(),
            expected: None,
        };
        refused(RULE_SET_ID, rules::set(&deps, req())).await;
        assert!(
            deps.store().await.bank("blog").await.is_err(),
            "nothing written, not even the bank"
        );
        assert!(rules::set(&deps, req()).await.unwrap().exists);
        let bank = deps.store().await.bank("blog").await.unwrap();
        assert_eq!(bank.list_rules().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn supersede_is_refused_from_a_turn_and_runs_outside_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let loser = saved(&deps, "The blog deploys on Fridays.").await;
        let winner = saved(&deps, "The blog deploys on Mondays.").await;
        let req = || items::SupersedeRequest {
            bank: Some("blog".into()),
            id: loser.id.clone(),
            superseded_by: winner.id.clone(),
            expected_memory: None,
            expected_superseded_by: None,
            reinforce: false,
            reason: None,
        };
        refused(SUPERSEDE_ID, items::supersede(&deps, req())).await;
        let bank = deps.store().await.bank("blog").await.unwrap();
        assert_eq!(bank.get(&loser.id).await, Some(loser.clone()));
        items::supersede(&deps, req()).await.unwrap();
        let retired = bank.get(&loser.id).await.unwrap();
        assert_eq!(retired.superseded_by, Some(winner.id));
    }

    #[tokio::test]
    async fn correct_is_refused_from_a_turn_and_runs_outside_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let old = saved(&deps, "Amber instruments require copper calibration.").await;
        let req = || correct::CorrectRequest {
            bank: Some("blog".into()),
            id: old.id.clone(),
            text: "Amber instruments require silver calibration.".into(),
            reason: "the source conversation says silver".into(),
            expected_memory: json!({
                "id": old.id,
                "revision": old.revision,
                "updated_at": old.updated_at,
                "text": old.text,
            }),
            keep_count: false,
        };
        refused(correct::CORRECT_ID, correct::correct(&deps, req())).await;
        let bank = deps.store().await.bank("blog").await.unwrap();
        assert_eq!(bank.get(&old.id).await, Some(old.clone()));
        let fixed = correct::correct(&deps, req()).await.unwrap();
        assert!(fixed.corrected, "{:?}", fixed.skipped);
    }

    #[tokio::test]
    async fn a_persons_pages_are_refused_from_a_turn() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let memory = saved(&deps, "The blog deploys on Fridays.").await;
        let item = json!({ "bank": "blog", "id": memory.id, "revision": 0 });
        let restore = || serde_json::from_value(json!({ "memories": [item] })).unwrap();
        let go = json!({
            "id": memory.id, "from": "blog", "to": "main", "expected_memory": { "revision": 0 },
        });
        let go = || serde_json::from_value(go.clone()).unwrap();
        let read = || serde_json::from_value(json!({ "since": 0 })).unwrap();
        refused(RESTORE_ID, items::restore(&deps, restore())).await;
        refused(MOVE_ID, items::move_to(&deps, go())).await;
        refused(journal::JOURNAL_ID, journal::journal(&deps, read())).await;
        let off = providers::LocalOnlyRequest { on: false };
        refused(LOCAL_ONLY_ID, providers::set_local_only(&deps, off)).await;
        let bank = deps.store().await.bank("blog").await.unwrap();
        assert_eq!(bank.get(&memory.id).await, Some(memory));
        assert!(deps.store().await.bank("main").await.is_err());
        // Outside one each runs, and none is on the public surface.
        assert_eq!(journal::journal(&deps, read()).await.unwrap().total, 1);
        assert!(items::move_to(&deps, go()).await.unwrap().moved);
        for id in [RESTORE_ID, MOVE_ID, journal::JOURNAL_ID, LOCAL_ONLY_ID] {
            assert!(catalog().iter().all(|spec| spec.function_id != id));
            assert!(call_json(&deps, id, json!({})).await.is_none());
        }
    }

    #[tokio::test]
    async fn transcript_is_refused_from_a_turn_and_runs_outside_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        deps.store().await.ensure_bank("blog", None).await.unwrap();
        let req = || correct::TranscriptRequest {
            bank: Some("blog".into()),
            id: "nope".into(),
        };
        refused(correct::TRANSCRIPT_ID, correct::transcript(&deps, req())).await;
        let reply = correct::transcript(&deps, req()).await.unwrap();
        assert_eq!(reply.missing.as_deref(), Some("not_found"));
    }

    #[tokio::test]
    async fn reload_is_refused_from_a_turn_and_runs_outside_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        refused(RELOAD_ID, ops::reload(&deps, ops::ReloadRequest {})).await;
        assert!(ops::reload(&deps, ops::ReloadRequest {}).await.unwrap().ok);
    }
}
