//! The pass that deletes old tool output for good. It is the only code that
//! does. No function starts it: [`crate::nightly`] does, once a night while the
//! setting is on.
//!
//! What goes is what [`Plan::judge`](crate::cleanup::Plan::judge) and
//! [`cut_output`] say, as in the report. This decides when nothing goes. A pass
//! ends at the first [`Stop`]; one chat it cannot be sure of is left for the
//! next night.
//!
//! Each chat is read and its new file written beside the old one without
//! holding anybody up. Then, under the session's lock and within [`LAST_LOOK`],
//! everything is asked again ([`SessionService::may_still_cut`]), and the new file replaces the old
//! one only if that is still the very file the results were judged in (see
//! [`Rewrite::put_in_place`](crate::store::Rewrite::put_in_place)). That covers
//! the entries and the chat's idle age, and also a bridged instance, which
//! writes without this lock.

use std::collections::HashMap;
use std::time::Duration;

use super::{SessionService, size_chunks};
use crate::archive::Forest;
use crate::cleanup::{Others, Waiting, cut_output, question_card, settled_cards};
use crate::functions::tool_output_report::{DeletionPass, OutputAmount};
use crate::nightly;
use crate::store::{ApartSession, StoreError};
use crate::types::{Role, SessionEntry};

/// How long the whole of [`SessionService::may_still_cut`] may take. The chat
/// takes no message meanwhile, and the harness gives up on one after 10
/// seconds.
const LAST_LOOK: Duration = Duration::from_secs(3);

/// Why a pass did nothing, or ended early.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Stop {
    #[error("the chats are stored in another session-manager")]
    Bridged,
    #[error("a report or another pass is running")]
    Busy,
    #[error("the setting is off, or could not be read")]
    SwitchedOff,
    #[error("the chats take too little space in all")]
    TooSmall,
    #[error("it is not known which chats wait for a person: {0}")]
    CannotAsk(String),
    #[error("the worker stops, or its storage adapter changed")]
    Closing,
    #[error("the chats could not be listed: {0}")]
    Storage(String),
}

impl From<StoreError> for Stop {
    fn from(error: StoreError) -> Self {
        Stop::Storage(error.0)
    }
}

impl SessionService {
    /// Go over every chat once and cut the output the rules let go, if the
    /// setting is on and the transcripts take `min_transcript_bytes` in all.
    /// It logs one line for each chat it cut, and the totals, which the report
    /// says too.
    pub async fn delete_old_tool_output(
        &self,
        others: &dyn Others,
        min_transcript_bytes: u64,
    ) -> DeletionPass {
        let mut pass = DeletionPass {
            at: self.clock.now_ms(),
            ..DeletionPass::default()
        };
        let ended = self
            .cut_all_chats(others, min_transcript_bytes, &mut pass)
            .await;
        pass.stopped = ended.err().map(|stop| stop.to_string());
        tracing::info!(
            chats = pass.chats,
            results = pass.results,
            bytes = pass.bytes,
            stopped = pass.stopped.as_deref().unwrap_or("no"),
            "deleted old tool output"
        );
        *self
            .last_deletion
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(pass.clone());
        crate::memory::release_free_memory();
        pass
    }

    async fn cut_all_chats(
        &self,
        others: &dyn Others,
        min_transcript_bytes: u64,
        pass: &mut DeletionPass,
    ) -> Result<(), Stop> {
        if !self.store.holds_files() {
            return Err(Stop::Bridged);
        }
        let Ok(_alone) = self.whole_store.try_lock() else {
            return Err(Stop::Busy);
        };
        self.may_go_on(others).await?;
        let metas = self.store.list_metas().await?;
        let ids: Vec<String> = metas.iter().map(|m| m.session_id.clone()).collect();
        let sizes = self.store.stored_sizes(&ids).await?;
        let stored: u64 = sizes.values().map(|size| size.transcript_bytes).sum();
        if stored < min_transcript_bytes {
            return Err(Stop::TooSmall);
        }
        let waiting = Waiting::read(others).await.map_err(Stop::CannotAsk)?;
        let forest = Forest::new(&metas);
        for meta in &metas {
            self.may_go_on(others).await?;
            let lineage = forest.lineage(meta);
            if lineage.iter().any(|id| waiting.has(id)) {
                continue;
            }
            if let Some(cut) = self.cut_chat(others, &lineage, &waiting).await? {
                // Which results: each says itself that its output is gone, and
                // since when.
                tracing::info!(
                    session_id = %meta.session_id,
                    results = cut.results,
                    bytes = cut.bytes,
                    "deleted old tool output of a chat"
                );
                pass.chats += 1;
                pass.results += cut.results;
                pass.bytes += cut.bytes;
            }
        }
        Ok(())
    }

    async fn may_go_on(&self, others: &dyn Others) -> Result<(), Stop> {
        if self.store.is_retired() {
            return Err(Stop::Closing);
        }
        if !nightly::is_on(others).await {
            return Err(Stop::SwitchedOff);
        }
        Ok(())
    }

    /// Cut one chat, the first of `lineage`; the others are those above it.
    /// `waiting` is what waited when the pass began. `None` when nothing in it
    /// goes, or not tonight.
    async fn cut_chat(
        &self,
        others: &dyn Others,
        lineage: &[&str],
        waiting: &Waiting,
    ) -> Result<Option<OutputAmount>, Stop> {
        let session_id = lineage[0];
        let now = self.clock.now_ms();
        let mut amount = OutputAmount::default();
        let mut cut = HashMap::new();
        let judged = self
            .judge_chat(session_id, &lineage[1..], now, |entry, verdict| {
                let (Some(found), SessionEntry::Message { id, message, .. }) = (verdict.cut, entry)
                else {
                    return;
                };
                if let Some(short) = cut_output(message, now) {
                    amount.count(found.bytes);
                    cut.insert(id.clone(), short);
                }
            })
            .await;
        let Ok(chat) = judged else {
            return Ok(None);
        };
        // The report counts a chat with a broken line. A rewrite would drop the
        // line, and nobody knows what is in it.
        if cut.is_empty() || chat.has_broken_lines() {
            return Ok(None);
        }
        let failed = |error: StoreError| {
            tracing::warn!(
                session_id = %session_id,
                error = %error,
                "could not cut old tool output; the chat stays as it is"
            );
            None
        };
        let chunk_bytes = self.store.entry_read_chunk_bytes();
        let cards = match question_cards(&chat, chunk_bytes).await {
            Ok(cards) => cards,
            Err(error) => return Ok(failed(error)),
        };
        // Before the copy: a chat whose card never closes would be copied every
        // night.
        if !all_closed(others, session_id, &cards, waiting).await? {
            return Ok(None);
        }
        let rewrite = match self.store.rewrite(session_id, chat, cut).await {
            Ok(rewrite) => rewrite,
            // Told to stop, the copy fails too.
            Err(_) if self.store.is_retired() => return Err(Stop::Closing),
            Err(error) => return Ok(failed(error)),
        };

        // The text kept for search has no results in it, so it stays right.
        let _guard = self.lock_session(session_id).await;
        let last_look = self.may_still_cut(others, lineage, &cards);
        match tokio::time::timeout(LAST_LOOK, last_look).await {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => return Ok(None),
            Ok(Err(stop)) => return Err(stop),
            Err(_) => return Err(Stop::CannotAsk("no answer in time".to_string())),
        }
        let connected = others.connected();
        let placed = tokio::task::spawn_blocking(move || rewrite.put_in_place(&connected))
            .await
            .unwrap_or_else(|e| Err(StoreError(format!("replace {session_id}: {e}"))));
        Ok(match placed {
            Ok(true) => Some(amount),
            // Something was written to the chat since it was read.
            Ok(false) => None,
            Err(error) => failed(error),
        })
    }

    /// Ask everything again, right before the write: the setting, both lists for
    /// the chat and those above it, the question `cards` in its transcript, and
    /// the state they are all in.
    async fn may_still_cut(
        &self,
        others: &dyn Others,
        lineage: &[&str],
        cards: &[String],
    ) -> Result<bool, Stop> {
        let session_id = lineage[0];
        self.may_go_on(others).await?;
        let waiting = Waiting::read_for(others, lineage)
            .await
            .map_err(Stop::CannotAsk)?;
        if lineage.iter().any(|id| waiting.has(id))
            || !all_closed(others, session_id, cards, &waiting).await?
        {
            return Ok(false);
        }
        let at_rest = self.ancestors_at_rest(session_id, &lineage[1..]).await;
        Ok(at_rest.is_ok())
    }
}

/// Whether nobody has to answer any of the `cards` in a chat's transcript any
/// more, by the list `waiting` was read from or by the chat's settlements,
/// which also have cards from before that list.
///
/// A fork has copies of its source's cards, and both know them only as the
/// source's. So such a fork is not cut until somebody answers or dismisses the
/// copies in it.
async fn all_closed(
    others: &dyn Others,
    session_id: &str,
    cards: &[String],
    waiting: &Waiting,
) -> Result<bool, Stop> {
    let listed = |card: &String| waiting.is_closed(session_id, card);
    if cards.iter().all(listed) {
        return Ok(true);
    }
    let settled = settled_cards(others, session_id)
        .await
        .map_err(Stop::CannotAsk)?;
    Ok(cards
        .iter()
        .all(|card| listed(card) || settled.contains(card)))
}

/// The question cards in a chat, on every branch.
async fn question_cards(chat: &ApartSession, chunk_bytes: u64) -> Result<Vec<String>, StoreError> {
    let results: Vec<(String, u64)> = chat
        .summaries()
        .into_iter()
        .filter(|entry| entry.role == Some(Role::FunctionResult))
        .map(|entry| (entry.id.to_string(), entry.size))
        .collect();
    let mut cards = Vec::new();
    for chunk in size_chunks(&results, chunk_bytes) {
        let entries = chat.entries(&chunk).await?;
        cards.extend(entries.iter().filter_map(question_card));
    }
    Ok(cards)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use serde_json::{Value, json};

    use super::*;
    use crate::config::WorkerConfig;
    use crate::store::counting::CountingStore;
    use crate::store::{FsStore, SessionStore};

    /// The setting is on, and nobody else is there.
    struct Nobody;

    #[async_trait]
    impl Others for Nobody {
        async fn setting(&self) -> Result<Value, String> {
            Ok(json!({ "delete_old_tool_output": true }))
        }

        async fn call(&self, function_id: &str, _payload: Value) -> Result<Value, String> {
            Err(format!("{function_id} is not registered"))
        }
    }

    async fn stopped(service: &SessionService) -> Option<String> {
        service.delete_old_tool_output(&Nobody, 0).await.stopped
    }

    #[tokio::test]
    async fn a_pass_needs_the_files_and_runs_alone() {
        let dir = tempfile::tempdir().unwrap();
        let service =
            |store: Arc<dyn SessionStore>| SessionService::new(store, &WorkerConfig::default());

        let bridged = service(Arc::new(CountingStore::new(
            FsStore::new(dir.path()).unwrap(),
        )));
        assert_eq!(stopped(&bridged).await, Some(Stop::Bridged.to_string()));

        let files = Arc::new(FsStore::new(dir.path()).unwrap());
        let service = service(files.clone());
        let running = service.whole_store.lock().await;
        assert_eq!(stopped(&service).await, Some(Stop::Busy.to_string()));
        drop(running);

        // It gets as far as the questions, and there is no harness to ask.
        let why = stopped(&service).await.expect("a reason");
        assert!(
            why.contains("harness::ask::list is not registered"),
            "{why}"
        );
        let report = service.report_tool_output().await.unwrap();
        assert_eq!(report.last_deletion.unwrap().stopped, Some(why));

        files.retire();
        assert_eq!(stopped(&service).await, Some(Stop::Closing.to_string()));
    }
}
