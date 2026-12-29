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
//! One is also written for a long conversation that goes quiet, shortly
//! before its provider's cache ends ([`idle`]): with `compaction.idle:
//! "before_cache_expires"`, and with `on_return` after a schedule's turn.
//!
//! Kept in memory, at most one per conversation: a restart loses it, and the
//! conversation compacts as without it. The call goes to the conversation's
//! own model and account, and its tokens are spent whether or not the
//! summary is used.

mod idle;
mod limits;
mod slots;
mod step_request;
mod writing;

use tokio::sync::watch;

pub(super) use self::idle::LEAD_MS;
pub use self::idle::turn_ended;
use self::limits::{added_since, limits, starts_at};
pub use self::slots::Ahead;
use self::slots::{Prepared, Slot, rest_after};
pub use self::step_request::StepRequest;
use self::writing::{Start, write};
use super::{Outcome, Request, Status, Summarised, Summary, Trigger};
use crate::autocompact::{self, Rule, TurnAutocompact};
use crate::clients::SessionClient;
use crate::clients::session::LoadedEntry;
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
    let scheduled = deps
        .before_expiry
        .by_a_schedule(&record.session_id, &record.turn_id);
    let idle = cfg.compaction.before_cache_ends(scheduled);
    if !cfg.compaction.background && !idle {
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
        quiet: false,
    };
    let ahead = &deps.ahead;
    let session_id = &record.session_id;
    if cfg.compaction.background && is_due_soon(deps, record, size, due) {
        ahead.goes_on(session_id);
        // One from a quiet hour long ago keeps no newer one from being written.
        if matches!(ahead.get(session_id), Some(Slot::Ready(kept)) if !kept.does_for(size)) {
            ahead.drop_kept(session_id);
        }
        if let Some(claim) = ahead.claim(session_id, size, &record.options.model, false) {
            tracing::info!(session_id, size, due, "a summary is written ahead");
            let deps = deps.clone();
            tokio::spawn(async move { write(&deps, claim, start).await });
        }
        return;
    }
    if size < starts_at(due) {
        match ahead.get(session_id) {
            None | Some(Slot::Writing { .. }) => {}
            Some(Slot::Ready(kept)) if idle && kept.quiet => {}
            // Shorter than when one was started: it was compacted or rolled back.
            Some(_) => ahead.drop_kept(session_id),
        }
    }
    if idle && !sub_agent {
        ahead.quiet.keep(snapshot, start);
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
    deps.ahead.goes_on(session_id);
    let Some(slot) = deps.ahead.get(session_id) else {
        return BeforeStep::Unchanged;
    };
    let cfg = deps.cfg().await;
    if !slot.is_wanted(&cfg.compaction) {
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
        Some(slot) if !slot.is_wanted(&deps.cfg().await.compaction) => {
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
        && let Some(slot) = deps.ahead.get(&req.session_id)
        && slot.is_wanted(&deps.cfg().await.compaction)
        && let Slot::Writing { ended, model, .. } = slot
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
    if !takes_one(req) {
        return None;
    }
    let slot = deps.ahead.get(&req.session_id)?;
    if !slot.is_wanted(&cfg.compaction) {
        return None;
    }
    let Slot::Ready(prepared) = slot else {
        return None;
    };
    if prepared.quiet {
        let now = super::context_before(deps, req, cfg.session_timeout_ms).await;
        if now.is_some_and(|size| !prepared.does_for(size)) {
            deps.ahead.drop_kept(&req.session_id);
            return None;
        }
    }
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
    if !prepared.does_for(size) {
        tracing::info!(
            session_id,
            size,
            then = prepared.size,
            "the summary ahead was dropped: much was said since"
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
