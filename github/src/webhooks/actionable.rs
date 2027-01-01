//! The rules of the `agent_actionable` profile: what needs somebody, told once,
//! as one digest per watch.

use super::edits;
use super::notifications::*;
use super::review_bots::{self, Notice};
use super::standing::{ALL_PASSED, NOT_REPORTED, REQUIRED_PASSED, is_standing};
use super::types::*;

/// Only these CI outcomes need an agent action. Success, progress, skipped and
/// cancelled (usually superseded by a newer push) are never delivered.
const ACTIONABLE_CI: &[&str] = &["failure", "timed_out", "startup_failure", "action_required"];
/// A run of a fork, or a job of a protected environment, that somebody has to
/// let go on. A run that waits only repeats its job.
fn needs_approval(source: &str, result: &str) -> bool {
    result == "action_required" || (source == "check_run" && result == "waiting")
}

/// An event that needs somebody, and what tells it from one told before.
pub(super) struct Actionable {
    pub item: DigestItem,
    pub semantic: String,
    /// A failed job replaces the failure of its workflow.
    supersedes_workflow: bool,
    /// A bot's edit, which may not be its last one.
    may_change: bool,
}

/// How the failed checks of one bot summary are remembered.
fn failed_checks_told(entity: &str) -> String {
    format!("failed-checks:{entity}:")
}

/// What `event` is to an `agent_actionable` observer, or nothing.
pub(super) fn actionable(event: &PrEvent, policy: &NotificationPolicy) -> Option<Actionable> {
    let mut item = DigestItem {
        event_id: event.event_id.clone(),
        category: event.category,
        kind: event.kind.clone(),
        head_sha: event.snapshot.head_sha.clone(),
        detail: None,
        failure: None,
        body_truncated: false,
    };
    let mut supersedes_workflow = false;
    let mut may_change = false;
    if event.category == Category::Issue {
        item.detail = compact(event, policy).detail;
    }
    let semantic = if event.final_event {
        // A watch that was started again can end the same way again.
        hash(("final", &event.event_id))
    } else if is_standing(&event.kind) {
        let kind = event.kind.as_str();
        let of_checks = matches!(kind, ALL_PASSED | REQUIRED_PASSED | NOT_REPORTED);
        if of_checks && !policy.notify_all_passed {
            return None;
        }
        // Which ones are required stands nowhere else.
        if matches!(kind, REQUIRED_PASSED | NOT_REPORTED) {
            item.detail = Some(event.detail.clone());
        }
        // Raised once per commit already; again only when it came back.
        hash(("standing", &event.event_id))
    } else if event.category == Category::Ci {
        let source = event.kind.split(':').next().unwrap_or("");
        let ci = event
            .snapshot
            .ci
            .get(&format!("{source}:{}", event.entity))?;
        let result = outcome(ci);
        let approval = needs_approval(source, result);
        if !approval && !ACTIONABLE_CI.contains(&result) {
            return None;
        }
        // A failed workflow repeats the failure of its job; keep the specific job.
        let repeats = |c: &CiEntity| {
            let result = outcome(c);
            if approval {
                needs_approval("check_run", result)
            } else {
                ACTIONABLE_CI.contains(&result)
            }
        };
        if source == "workflow_run"
            && event
                .snapshot
                .ci
                .iter()
                .any(|(key, c)| key.starts_with("check_run:") && c.sha == ci.sha && repeats(c))
        {
            return None;
        }
        supersedes_workflow = source == "check_run";
        item.kind = "ci.failed".into();
        item.failure = Some(CiFailure {
            entity: event.entity.chars().take(256).collect(),
            name: ci
                .name
                .as_deref()
                .unwrap_or(&event.entity)
                .chars()
                .take(200)
                .collect(),
            conclusion: result.into(),
            attempt: ci.attempt,
            html_url: ci.html_url.as_ref().map(|s| s.chars().take(1024).collect()),
            event_id: event.event_id.clone(),
            needs_approval: approval,
        });
        hash((source, &event.entity, ci.attempt, &ci.updated_at, result))
    } else if matches!(event.category, Category::Comments | Category::Reviews) {
        let notice = review_bots::notice(event);
        // People edit to put a word right. Some bots edit to report: the comment
        // that said "running" becomes the result.
        let bot = event
            .detail
            .actor
            .as_deref()
            .is_some_and(|a| a.ends_with("[bot]"));
        let result = review_bots::reports_in_place(event, notice.as_ref());
        let reports =
            event.kind == "issue_comment:edited" && (result || (bot && policy.notify_bot_edits));
        let edited = event.kind.ends_with(":edited") && !reports;
        may_change = reports && !result;
        let noise = match &notice {
            Some(notice) => *notice == Notice::Acknowledgement,
            None => bot_noise(event),
        };
        if edited || is_self(event, policy) || !review_notice(event, policy, noise) {
            return None;
        }
        let (event, semantic, cut) = match notice {
            Some(Notice::FailedChecks { digest, text }) => {
                // The rest of such a summary is long, and in event-detail.
                let mut event = event.clone();
                event.detail.body = Some(text);
                let told = failed_checks_told(&event.entity);
                let semantic = format!("{told}{digest}");
                (std::borrow::Cow::Owned(event), semantic, true)
            }
            _ => {
                let kind = event.kind.split(':').next();
                let semantic = hash((&event.category, kind, &event.entity, &event.detail));
                (std::borrow::Cow::Borrowed(event), semantic, false)
            }
        };
        let compacted = compact(&event, policy);
        item.detail = compacted.detail;
        item.body_truncated = compacted.body_truncated || cut;
        semantic
    } else if event.category == Category::Issue {
        if event.kind == "snapshot" || is_self(event, policy) {
            return None;
        }
        hash((&event.kind, &event.entity))
    } else if event.kind == "pull_request:closed" {
        hash((&event.kind, &event.snapshot.updated_at))
    } else {
        // Pushes, edits, labels, assignments and snapshots need no action.
        return None;
    };
    Some(Actionable {
        item,
        semantic,
        supersedes_workflow,
        may_change,
    })
}

/// Where an observer's digest remembers what it told of a watch.
pub(crate) fn state_key(subscriber: &str, watch_id: &str) -> String {
    hash((subscriber, watch_id, DIGEST_KIND))
}

/// Takes an event out of what was told: it was routed, but never delivered.
pub(crate) fn forget_told(
    state: &mut NotificationState,
    event: &PrEvent,
    policy: &NotificationPolicy,
) {
    if let Some(actionable) = actionable(event, policy) {
        state.seen.remove(&actionable.semantic);
        state.seen.remove(&edits::told_mark(event));
    }
}

/// Actionable-only routing. Dropped events stay retrievable via event-detail.
pub(super) fn route(
    data: &mut Data,
    event: &PrEvent,
    sub: &Subscriber,
    policy: &NotificationPolicy,
    now: i64,
) {
    let state_key = state_key(&sub.id, &event.watch_id);
    if review_bots::checks_settled(event)
        && let Some(state) = data.notification_state.get_mut(&state_key)
    {
        let told = failed_checks_told(&event.entity);
        state.seen.retain(|semantic| !semantic.starts_with(&told));
    }
    if event.final_event {
        edits::let_all_out(data, &event.watch_id, sub, policy, now);
    }
    if edits::is_outdated(data, event, sub) {
        return;
    }
    match actionable(event, policy) {
        Some(found) if found.may_change => edits::wait(data, event, sub, policy, now, found),
        found => {
            edits::forget(data, event, sub);
            if let Some(found) = found {
                tell(data, event, sub, policy, now, found);
            }
        }
    }
}

/// Puts what was `found` in `event` into the digest of `sub`, unless it was told.
pub(super) fn tell(
    data: &mut Data,
    event: &PrEvent,
    sub: &Subscriber,
    policy: &NotificationPolicy,
    now: i64,
    found: Actionable,
) {
    let state_key = state_key(&sub.id, &event.watch_id);
    let Actionable {
        item,
        semantic,
        supersedes_workflow,
        ..
    } = found;
    let state = data
        .notification_state
        .entry(state_key.clone())
        .or_insert_with(|| NotificationState {
            created_at: now,
            ..Default::default()
        });
    // Of one summary only the last list of failed checks counts as told.
    let list = failed_checks_told(&event.entity);
    if semantic.starts_with(&list) {
        state
            .seen
            .retain(|s| *s == semantic || !s.starts_with(&list));
    }
    if !state.seen.insert(semantic) {
        return;
    }
    state.created_at = now;
    if state.seen.len() > 4096 {
        state.seen.pop_first();
    }
    let quiet_due = now.saturating_add(policy.quiet_ms as i64);
    let id = format!("digest:{state_key}");
    if let Some(Job::ReviewNotify {
        payload,
        due_at,
        first_at,
        ..
    }) = data.jobs.get_mut(&id)
    {
        if supersedes_workflow {
            let ci = &event.snapshot.ci;
            let approval = item.failure.as_ref().is_some_and(|f| f.needs_approval);
            payload.items.retain(|i| {
                !i.failure.as_ref().is_some_and(|f| {
                    f.needs_approval == approval
                        && ci.contains_key(&format!("workflow_run:{}", f.entity))
                })
            });
        }
        push_item(payload, item, policy.max_items, event.final_event);
        payload.final_event |= event.final_event;
        payload.head_sha = event.snapshot.head_sha.clone();
        let deadline = first_at
            .unwrap_or(now)
            .saturating_add(policy.max_wait_ms as i64);
        *due_at = if payload.final_event {
            now
        } else {
            quiet_due.min(deadline)
        };
        return;
    }
    let mut payload = digest_of(event);
    push_item(&mut payload, item, policy.max_items, true);
    data.jobs.insert(
        id,
        Job::ReviewNotify {
            event: Box::new(event.clone()),
            target: Box::new(sub.clone()),
            payload: Box::new(payload),
            due_at: if event.final_event { now } else { quiet_due },
            first_at: Some(now),
        },
    );
}

/// A digest that starts with `event`, still without an item.
pub(super) fn digest_of(event: &PrEvent) -> CompactEvent {
    CompactEvent {
        event_id: event.event_id.clone(),
        watch_id: event.watch_id.clone(),
        repo: event.repo.clone(),
        number: event.number,
        head_sha: event.snapshot.head_sha.clone(),
        category: event.category,
        kind: DIGEST_KIND.into(),
        final_event: event.final_event,
        detail: None,
        failures: vec![],
        omitted_failures: 0,
        selected_checks: 0,
        body_truncated: false,
        items: vec![],
        omitted_items: 0,
        stopped_because: None,
    }
}
