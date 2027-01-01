//! Route inbound Slack events and interactions: gate harness turns on explicit
//! mention, capture untagged messages as thread context, and resolve approvals.

use crate::access;
use crate::approvals;
use crate::attached;
use crate::deps::Deps;
use crate::kv::{self, PendingMsg};
use crate::turn;
use crate::types::{EventCallback, InteractionPayload, MessageEvent, SlackEvent};

/// Slack retries a failed delivery for a few minutes; keep the dedupe window a
/// bit longer, and evict beyond it so the map cannot grow unbounded.
const DEDUPE_WINDOW: std::time::Duration = std::time::Duration::from_secs(600);
const DEDUPE_EVICT_AT: usize = 2048;

/// Returns true if this `event_id` is new (and records it).
fn first_time(deps: &Deps, event_id: Option<&str>) -> bool {
    let Some(id) = event_id else {
        return true;
    };
    record_seen(&deps.runtime.seen_events, id, std::time::Instant::now())
}

/// Record an `event_id`, returning whether it was newly seen, and evict entries
/// older than the dedupe window once the map grows past the cap (bounds memory).
fn record_seen(
    seen: &dashmap::DashMap<String, std::time::Instant>,
    id: &str,
    now: std::time::Instant,
) -> bool {
    let is_new = seen.insert(id.to_string(), now).is_none();
    if seen.len() > DEDUPE_EVICT_AT {
        seen.retain(|_, t| now.duration_since(*t) < DEDUPE_WINDOW);
    }
    is_new
}

pub async fn process_event(deps: &Deps, cb: EventCallback) {
    if !first_time(deps, cb.event_id.as_deref()) {
        return;
    }
    if let SlackEvent::AppMention(m) | SlackEvent::Message(m) = &cb.event {
        crate::messages::from_bridge(deps, m);
    }
    let team = cb.team_id.clone();
    match cb.event {
        SlackEvent::AppMention(m) => {
            handle_mention(deps, team.as_deref(), m).await;
        }
        SlackEvent::Message(m) => {
            handle_message(deps, team.as_deref(), m).await;
        }
        SlackEvent::AssistantThreadStarted { assistant_thread } => {
            tracing::info!(
                channel = %assistant_thread.channel_id,
                "assistant thread started"
            );
        }
        SlackEvent::Other => {}
    }
}

async fn is_self(deps: &Deps, user: Option<&str>) -> bool {
    match (user, deps.bot_user_id().await) {
        (Some(u), Some(bot)) => u == bot,
        _ => false,
    }
}

async fn handle_mention(deps: &Deps, team: Option<&str>, m: MessageEvent) {
    if m.bot_id.is_some() || is_self(deps, m.user.as_deref()).await {
        return;
    }
    let (Some(channel), Some(ts)) = (m.channel.clone(), m.ts.clone()) else {
        return;
    };
    let thread_ts = m.thread_ts.clone().unwrap_or(ts.clone());
    let text = m.text.clone().unwrap_or_default();
    if let Err(e) = turn::handle_addressed(
        deps,
        team,
        &channel,
        &thread_ts,
        m.user.as_deref(),
        &text,
        &m.files,
        &ts,
    )
    .await
    {
        tracing::warn!(error = %e, "handle_addressed (mention) failed");
    }
}

/// Whether a person said it: an edit or a join is not said, a message with files is.
pub(crate) fn is_said(subtype: Option<&str>) -> bool {
    subtype.is_none_or(|kind| kind == "file_share")
}

async fn handle_message(deps: &Deps, team: Option<&str>, m: MessageEvent) {
    // Ignore bot/self messages and edits/joins/etc.
    let said = is_said(m.subtype.as_deref());
    if m.bot_id.is_some() || !said || is_self(deps, m.user.as_deref()).await {
        return;
    }
    let Some(channel) = m.channel.clone() else {
        return;
    };
    let ts = m.ts.clone().unwrap_or_default();
    let thread_ts = m.thread_ts.clone().unwrap_or_else(|| ts.clone());
    let text = m.text.clone().unwrap_or_default();

    // DMs are implicitly addressed to the bot → run a turn.
    if m.channel_type.as_deref() == Some("im") {
        if let Err(e) = turn::handle_addressed(
            deps,
            team,
            &channel,
            &thread_ts,
            m.user.as_deref(),
            &text,
            &m.files,
            &ts,
        )
        .await
        {
            tracing::warn!(error = %e, "handle_addressed (im) failed");
        }
        return;
    }

    // Channel message. If it mentions the bot, the app_mention event will drive
    // the turn — don't double-handle here.
    if mentions_bot(deps, &text).await {
        return;
    }
    // With require_mention disabled, every channel message runs a turn; and a turn
    // that runs is stopped without a mention.
    if !deps.cfg().await.require_mention || turn::stops(deps, &channel, &thread_ts, &text).await {
        if let Err(e) = turn::handle_addressed(
            deps,
            team,
            &channel,
            &thread_ts,
            m.user.as_deref(),
            &text,
            &m.files,
            &ts,
        )
        .await
        {
            tracing::warn!(error = %e, "handle_addressed (channel) failed");
        }
        return;
    }
    // Otherwise capture it as context for the next mention.
    let _ = kv::push_pending(
        deps,
        team,
        &channel,
        &thread_ts,
        PendingMsg {
            user: m.user.clone(),
            text: text + &attached::names(&m.files),
        },
        deps.cfg().await.backfill_max_messages,
    )
    .await;
}

async fn mentions_bot(deps: &Deps, text: &str) -> bool {
    match deps.bot_user_id().await {
        Some(id) => text.contains(&format!("<@{id}>")),
        None => false,
    }
}

pub async fn process_interaction(deps: &Deps, payload: InteractionPayload) {
    if payload.kind != "block_actions" {
        return;
    }
    let cfg = deps.cfg().await;
    if cfg.internal_only {
        let user = payload.user.as_ref().map(|u| u.id.as_str());
        let Some(channel) = payload.channel.as_ref().map(|c| c.id.as_str()) else {
            return;
        };
        if let Err(refusal) = access::check(deps, user, channel).await {
            tracing::info!(channel, ?refusal, "approval refused (internal_only)");
            let message = payload.message.as_ref().and_then(|m| m.ts.as_deref());
            access::tell(deps, refusal, user, channel, message.unwrap_or_default()).await;
            return;
        }
    }
    let message = payload.message.as_ref().and_then(|m| m.ts.as_deref());
    for action in &payload.actions {
        let Some(token) = action.value.clone() else {
            continue;
        };
        let user = payload.user.as_ref().map(|user| user.id.as_str());
        approvals::decide(deps, &action.action_id, &token, message, user).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dashmap::DashMap;
    use std::time::{Duration, Instant};

    #[test]
    fn record_seen_dedupes() {
        let seen = DashMap::new();
        let now = Instant::now();
        assert!(record_seen(&seen, "Ev1", now)); // first time -> new
        assert!(!record_seen(&seen, "Ev1", now)); // retry -> not new
        assert!(record_seen(&seen, "Ev2", now)); // different id -> new
    }

    #[test]
    fn record_seen_evicts_old_entries_past_cap() {
        let seen: DashMap<String, Instant> = DashMap::new();
        let now = Instant::now();
        // An entry older than the dedupe window.
        let aged = now.checked_sub(Duration::from_secs(700)).unwrap();
        seen.insert("OLD".to_string(), aged);
        // Cross the eviction cap with fresh entries.
        for i in 0..=DEDUPE_EVICT_AT {
            record_seen(&seen, &format!("Ev{i}"), now);
        }
        // The aged entry (older than DEDUPE_WINDOW) is evicted; fresh ones remain.
        assert!(!seen.contains_key("OLD"));
        assert!(seen.contains_key("Ev0"));
    }
}
