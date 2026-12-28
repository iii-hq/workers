//! Writes a summary ahead and keeps it.

use std::sync::Arc;

use super::StepRequest;
use super::slots::{Claim, Prepared, Slot, contents_of, latest_record, order_of, rest_after};
use crate::clients::session::LoadedEntry;
use crate::compaction::{Request, Summarised, Summary, summarise_entries};
use crate::deps::Deps;

/// A summary to write.
pub(super) struct Start {
    pub(super) request: Request,
    /// The step's own request, to ask inside it.
    pub(super) chat_request: Option<StepRequest>,
    pub(super) turn_id: String,
    /// The context's size, and the one it compacts at.
    pub(super) size: u64,
    pub(super) due: u64,
    /// For a quiet conversation ([`super::idle`]): only inside `chat_request`, and
    /// a failure holds no later one back.
    pub(super) quiet: bool,
}

pub(super) async fn write(deps: &Deps, claim: Claim, start: Start) {
    let Start {
        request,
        chat_request,
        turn_id,
        size,
        due,
        quiet,
    } = start;
    let started = std::time::Instant::now();
    let session = deps.session().await;
    let (session_id, id) = (claim.session_id.clone(), claim.id.clone());
    // Its own lease: a `/compact` with guidance is not kept waiting by it.
    let lease = format!("{session_id}#ahead");
    let mut entries = match session.messages(&session_id, true).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(session_id, %error, "no summary ahead: the conversation could not be read");
            if !quiet {
                claim.end(rest_after(size, due));
            }
            return;
        }
    };
    let chat_request = match chat_request.and_then(StepRequest::fitting) {
        Some(chat) if chat.cut(&mut entries) => Some(chat.into_request()),
        _ => None,
    };
    if quiet && chat_request.is_none() {
        // The conversation is no longer what the request was built from.
        return;
    }
    let summarised = summarise_entries(
        deps,
        &request,
        Some(&turn_id),
        &entries,
        lease,
        chat_request,
    );
    let slot = match summarised.await {
        Summarised::Done(summary) => {
            let record = latest_record(&entries).map(str::to_string);
            let covered = covered(&session_id, &entries, &summary);
            let covers = covered.iter().map(|entry| entry.entry_id.clone()).collect();
            Slot::Ready(Arc::new(Prepared {
                id,
                summary,
                model: request.model.clone(),
                record,
                covers,
                contents: contents_of(covered),
                read_to: entries.last().map(|entry| entry.entry_id.clone()),
                size,
                quiet,
                instructions: request.instructions.clone(),
            }))
        }
        Summarised::Failed(reason, _) => {
            tracing::warn!(
                session_id,
                reason,
                "no summary ahead: the summariser failed"
            );
            rest_after(size, due)
        }
        Summarised::Busy | Summarised::Empty | Summarised::Cancelled => rest_after(size, due),
    };
    let ready = matches!(slot, Slot::Ready(_));
    if quiet && !ready {
        return;
    }
    let kept = claim.end(slot);
    let ms = started.elapsed().as_millis() as u64;
    tracing::info!(session_id, ready, kept, ms, "the summary ahead ended");
}

/// The entries `summary` replaces, from the window's first one, up to the
/// one its verbatim tail opens at (or the last one read, without a tail).
/// Every one read when messages were moved: the tail's first one then says
/// nothing about which others were summarised.
pub(super) fn covered<'a>(
    session_id: &str,
    entries: &'a [LoadedEntry],
    summary: &Summary,
) -> &'a [LoadedEntry] {
    let start = crate::turn_loop::compaction_anchor(session_id, entries).window_start;
    let last = summary
        .tail_start_entry_id
        .as_ref()
        .or(summary.read_up_to.as_ref());
    let end = entries
        .iter()
        .position(|entry| Some(&entry.entry_id) == last)
        .filter(|_| !entries.iter().skip(start).any(|e| order_of(e).is_some()))
        .unwrap_or(entries.len().saturating_sub(1));
    entries.get(start..=end).unwrap_or_default()
}
