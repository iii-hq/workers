//! The summary written ahead (`compaction.background` in the Chat settings,
//! off by default): so that nobody waits for "compacting context", the
//! conversation's summary is written beside the turn and swapped in when it
//! is due.
//!
//! - **Start** ([`after_reply`]): once a step's reply is stored and the
//!   context passed 85 % of the point where it would compact. A
//!   task asks `context::compact` for the summary of what is there, as
//!   `/compact` does beside a running turn. The transcript, the status line
//!   and the subscribers hear nothing of it. The step's own request goes
//!   along ([`StepRequest`]), so that the provider can read the
//!   conversation from its cache.
//! - **Swap**: between two steps or at a turn's start ([`before_step`]), or at
//!   a turn's end ([`at_turn_end`]), the kept summary becomes the
//!   `compaction` record. What was written since it was started stays word for
//!   word. The end of a turn never waits for one still being written; a step
//!   does only when the next request may not fit without it.
//! - **`/compact`** without guidance and the compaction before a returning
//!   person's message take it too ([`for_command`]).
//! - **Dropped** when the conversation no longer holds what it summarises (an
//!   edit, a branch switch, another compaction), when it would not make
//!   enough room any more, and when the setting is turned off. The
//!   conversation then compacts as without it.
//!
//! With `compaction.idle: "before_cache_expires"` one is also written for a
//! long conversation that goes quiet, shortly before its provider's cache
//! ends ([`idle`]).
//!
//! Kept in memory, at most one per conversation: a restart loses it, and the
//! conversation compacts as without it. The call goes to the conversation's
//! own model and account, and its tokens are spent whether or not the
//! summary is used.

mod idle;
mod limits;
mod slots;
mod step_request;

use std::sync::Arc;

use tokio::sync::watch;

use self::limits::{added_since, limits, starts_at};
pub use self::slots::Ahead;
use self::slots::{Claim, Prepared, Slot, contents_of, latest_record, order_of, rest_after};
pub use self::step_request::StepRequest;
use super::{Outcome, Request, Status, Summarised, Summary, Trigger};
use crate::autocompact::{self, Rule, TurnAutocompact};
use crate::clients::SessionClient;
use crate::clients::session::LoadedEntry;
use crate::config::IdleCompaction;
use crate::context_snapshot;
use crate::deps::Deps;
use crate::ids;
use crate::types::turn::TurnRecord;

// ── start ──

/// A step's reply is stored: start the summary when the context is close to
/// the point where it compacts. Returns at once.
pub async fn after_reply(
    deps: &Deps,
    record: &TurnRecord,
    goes_on: bool,
    chat_request: Option<StepRequest>,
) {
    let cfg = deps.cfg().await;
    if !cfg.compaction.writes_ahead() {
        return;
    }
    // A sub-agent whose turn ends here has no next request.
    let sub_agent = record.parent.is_some() || record.depth > 0;
    if record.abort || (sub_agent && !goes_on) {
        return;
    }
    let Some(snapshot) = &record.context_snapshot else {
        return;
    };
    let setting = record.autocompact.as_ref();
    let due = limits(setting.and_then(|s| s.setting_tokens), snapshot.usable).due;
    let size = autocompact::measure(snapshot);
    let request = Request {
        instructions: autocompact::global_instructions(&cfg.autocompact),
        ..request_of(record, Trigger::Auto, None, None)
    };
    let start = Start {
        request,
        chat_request,
        turn_id: record.turn_id.clone(),
        size,
        due,
        only_inside: false,
    };
    if cfg.compaction.background && is_due_soon(deps, record, size, due) {
        let ahead = &deps.ahead;
        if let Some(claim) = ahead.claim(&record.session_id, size, &record.options.model) {
            tracing::info!(session_id = %record.session_id, size, due, "a summary is written ahead");
            let deps = deps.clone();
            tokio::spawn(async move { write(&deps, claim, start).await });
        }
        return;
    }
    let idle = cfg.compaction.idle == IdleCompaction::BeforeCacheExpires;
    if idle && !goes_on {
        idle::arm(deps, snapshot, start);
    } else if !idle
        && size < starts_at(due)
        && !matches!(
            deps.ahead.get(&record.session_id),
            Some(Slot::Writing { .. })
        )
    {
        // Shorter than when one was started: it was compacted or rolled back.
        deps.ahead.forget(&record.session_id);
    }
}

/// The context is close to the point where it compacts, and nothing speaks
/// against a summary now.
fn is_due_soon(deps: &Deps, record: &TurnRecord, size: u64, due: u64) -> bool {
    let setting = record.autocompact.as_ref();
    let held = setting
        .and_then(|setting| setting.backoff.as_ref())
        .is_some_and(|backoff| !backoff.allows(size, due));
    size >= starts_at(due) && !held && !deps.compactions.is_running(&record.session_id)
}

/// A summary to write.
struct Start {
    request: Request,
    /// The step's own request, to ask inside it.
    chat_request: Option<StepRequest>,
    turn_id: String,
    /// The context's size, and the one it compacts at.
    size: u64,
    due: u64,
    /// Not without the cache: only inside `chat_request`.
    only_inside: bool,
}

async fn write(deps: &Deps, claim: Claim, start: Start) {
    let Start {
        request,
        chat_request,
        turn_id,
        size,
        due,
        only_inside,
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
            claim.end(rest_after(size, due));
            return;
        }
    };
    let chat_request = match chat_request.and_then(StepRequest::fitting) {
        Some(chat) if chat.cut(&mut entries) => Some(chat.into_request()),
        _ => None,
    };
    if only_inside && chat_request.is_none() {
        // The conversation is no longer what the request was built from.
        return;
    }
    let summarised = super::summarise_entries(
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
    let kept = claim.end(slot);
    let ms = started.elapsed().as_millis() as u64;
    tracing::info!(session_id, ready, kept, ms, "the summary ahead ended");
}

/// The entries `summary` replaces, from the window's first one, up to the
/// one its verbatim tail opens at (or the last one read, without a tail).
/// Every one read when messages were moved: the tail's first one then says
/// nothing about which others were summarised.
fn covered<'a>(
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

fn request_of(
    record: &TurnRecord,
    trigger: Trigger,
    threshold_tokens: Option<u64>,
    rule: Option<Rule>,
) -> Request {
    let provider_options = record.options.provider_options.as_ref();
    Request {
        trigger,
        threshold_tokens,
        rule,
        provider_options: provider_options.and_then(|options| serde_json::to_value(options).ok()),
        account: record.account.as_ref().map(|account| account.id.clone()),
        ..Request::command(
            record.session_id.clone(),
            record.options.model.clone(),
            record.options.provider.clone(),
        )
    }
}

// ── swap ──

/// What a step finds after [`before_step`].
#[derive(Debug, PartialEq, Eq)]
pub enum BeforeStep {
    /// The entries it read are still the conversation's.
    Unchanged,
    /// Read the conversation again: the summary was swapped in, or time
    /// passed waiting for one.
    Reread,
    /// The turn was stopped while it waited.
    Stopped,
}

/// Before a step builds its request from `entries`: swap the summary in when
/// the request would pass the size the conversation compacts at. Waits for
/// one still being written only when the request may not fit without it.
pub async fn before_step(
    deps: &Deps,
    session: &SessionClient,
    record: &TurnRecord,
    entries: &[LoadedEntry],
) -> BeforeStep {
    let session_id = &record.session_id;
    let Some(slot) = deps.ahead.get(session_id) else {
        return BeforeStep::Unchanged;
    };
    let cfg = deps.cfg().await;
    if !cfg.compaction.writes_ahead() {
        deps.ahead.forget(session_id);
        return BeforeStep::Unchanged;
    }
    let last = match &record.context_snapshot {
        Some(snapshot) => Some(snapshot.clone()),
        None => context_snapshot::get(&deps.iii, session_id, cfg.session_timeout_ms)
            .await
            .ok()
            .flatten(),
    };
    // Another model has another limit: assembly decides, as without this.
    let Some(last) = last.filter(|last| last.model == record.options.model) else {
        return BeforeStep::Unchanged;
    };
    let autocompact = record.autocompact.as_ref();
    let setting = autocompact.and_then(|autocompact| autocompact.setting_tokens);
    let limits = limits(setting, last.usable);
    let next = autocompact::measure(&last) + added_since(entries, &last);
    if next < limits.due {
        return BeforeStep::Unchanged;
    }
    let (prepared, waited) = match slot {
        Slot::Ready(prepared) => (prepared, false),
        Slot::Writing { ended, .. } if next >= limits.hard => {
            crate::session_status::write_phase(deps, record, super::STATUS_REASON).await;
            tokio::select! {
                () = written(ended) => {}
                () = super::stopped(deps, session_id, &record.turn_id) => {
                    return BeforeStep::Stopped;
                }
            }
            match deps.ahead.get(session_id) {
                Some(Slot::Ready(prepared)) => (prepared, true),
                _ => return BeforeStep::Reread,
            }
        }
        Slot::Writing { .. } | Slot::Resting { .. } => return BeforeStep::Unchanged,
    };
    let effective = autocompact::effective_tokens(setting, last.usable);
    let rule = autocompact.map(|autocompact: &TurnAutocompact| autocompact.rule.clone());
    let request = match effective {
        Some(at) => request_of(record, Trigger::Inline, Some(at), rule),
        None => request_of(record, Trigger::Limit, None, None),
    };
    match swap(deps, session, request, &prepared, next, limits.due).await {
        Some(outcome) => {
            autocompact::log_compaction(deps, session, &outcome).await;
            BeforeStep::Reread
        }
        None if waited => BeforeStep::Reread,
        None => BeforeStep::Unchanged,
    }
}

/// How the end of a turn past its threshold goes on.
pub enum AtTurnEnd {
    /// The summary was there: the conversation is compacted.
    Swapped(Box<Outcome>),
    /// It is being written: the turn ends now, and a later step takes it.
    Written,
    /// None: compact now, as without it.
    None,
}

/// The end of a turn whose context of `before` tokens passed `effective`.
pub async fn at_turn_end(
    deps: &Deps,
    session: &SessionClient,
    record: &TurnRecord,
    effective: u64,
    rule: &Rule,
    before: u64,
) -> AtTurnEnd {
    let session_id = &record.session_id;
    let prepared = match deps.ahead.get(session_id) {
        Some(_) if !deps.cfg().await.compaction.writes_ahead() => {
            deps.ahead.forget(session_id);
            return AtTurnEnd::None;
        }
        Some(Slot::Ready(prepared)) => prepared,
        Some(Slot::Writing { .. }) => return AtTurnEnd::Written,
        Some(Slot::Resting { .. }) | None => return AtTurnEnd::None,
    };
    let request = request_of(record, Trigger::Auto, Some(effective), Some(rule.clone()));
    match swap(deps, session, request, &prepared, before, effective).await {
        Some(outcome) => AtTurnEnd::Swapped(Box::new(outcome)),
        None => AtTurnEnd::None,
    }
}

/// A plain `/compact`, or the compaction before a returning person's message,
/// which brings the settings' instructions that this one had too.
fn takes_one(req: &Request) -> bool {
    match req.trigger {
        Trigger::Command => req.instructions.is_none() && !req.force,
        Trigger::Return => true,
        _ => false,
    }
}

/// Wait for a summary `req` could take: one being written is further along
/// than a new one.
pub(super) async fn settled(deps: &Deps, req: &Request) {
    if takes_one(req)
        && deps.cfg().await.compaction.writes_ahead()
        && let Some(Slot::Writing { ended, model, .. }) = deps.ahead.get(&req.session_id)
        && model == req.model
    {
        written(ended).await;
    }
}

/// The summary written ahead for `req`, if it fits the conversation's
/// `entries`. One that another model wrote does not: a smaller one may not
/// hold what stays word for word after it.
pub(super) async fn for_command(
    deps: &Deps,
    req: &Request,
    entries: &[LoadedEntry],
) -> Option<Summary> {
    let cfg = deps.cfg().await;
    if !takes_one(req) || !cfg.compaction.writes_ahead() {
        return None;
    }
    let Some(Slot::Ready(prepared)) = deps.ahead.get(&req.session_id) else {
        return None;
    };
    let usable = prepared.model == req.model
        && prepared.instructions == autocompact::global_instructions(&cfg.autocompact)
        && prepared.still_holds(entries)
        && deps.ahead.take(&req.session_id, &prepared.id);
    usable.then(|| prepared.summary.clone())
}

/// Until the summary being written ended, either way.
async fn written(mut ended: watch::Receiver<()>) {
    while ended.changed().await.is_ok() {}
}

/// Write the `compaction` record from `prepared` for a context of `size`
/// tokens; `None` when it was not used.
async fn swap(
    deps: &Deps,
    session: &SessionClient,
    request: Request,
    prepared: &Prepared,
    size: u64,
    due: u64,
) -> Option<Outcome> {
    let session_id = request.session_id.clone();
    // A `/compact` that runs now writes the newer summary.
    let _running = deps.compactions.begin(&session_id, &prepared.id)?;
    if !deps.ahead.take(&session_id, &prepared.id) {
        return None;
    }
    let guidance = autocompact::global_instructions(&deps.cfg().await.autocompact);
    if prepared.instructions != guidance {
        tracing::info!(
            session_id,
            "the summary ahead was dropped: what a summary keeps was changed"
        );
        return None;
    }
    // As it is now: a branch switch or a `/compact` may have come meanwhile.
    let entries = session.messages(&session_id, true).await;
    if !entries.is_ok_and(|entries| prepared.still_holds(&entries)) {
        tracing::info!(
            session_id,
            "the summary ahead was dropped: the conversation changed"
        );
        return None;
    }
    if !prepared.makes_room(size, due) {
        // Nor would a new one now: what follows it fills the context.
        deps.ahead.put(&session_id, rest_after(size, due));
        tracing::info!(
            session_id,
            size,
            due,
            "the summary ahead was dropped: it makes too little room"
        );
        return None;
    }
    let started = std::time::Instant::now();
    let entry = ids::compaction_outcome_entry_id(&prepared.id);
    let summarised = Summarised::Done(prepared.summary.clone());
    let outcome = super::persist(
        deps,
        session,
        &request,
        &prepared.id,
        &entry,
        summarised,
        Some(size),
    )
    .await;
    if outcome.status != Status::Ok {
        tracing::warn!(session_id, message = %outcome.message, "the summary ahead could not be saved");
        deps.ahead.put(&session_id, rest_after(size, due));
        return None;
    }
    let ms = started.elapsed().as_millis() as u64;
    tracing::info!(session_id, size, ms, "the summary ahead was swapped in");
    let after = outcome.context_after.unwrap_or_default();
    deps.ahead.put(&session_id, rest_after(after, due));
    let outcome = Outcome {
        entry_ids: vec![entry],
        ..outcome
    };
    let event = super::event_payload("completed", &outcome);
    deps.events.emit_compaction(&session_id, event).await;
    Some(outcome)
}

#[cfg(test)]
mod tests;
