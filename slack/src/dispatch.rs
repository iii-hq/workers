//! Route inbound Slack events and interactions: gate harness turns on explicit
//! mention, capture untagged messages as thread context, and resolve approvals.

use crate::clients::{approval, slack};
use crate::deps::Deps;
use crate::inbound::{self, Event, Verdict};
use crate::kv::{self, PendingMsg};
use crate::turn;
use crate::types::{ApprovalCallback, EventCallback, InteractionPayload, MessageEvent, SlackEvent};
use serde_json::json;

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
pub(crate) fn record_seen(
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
    if inbound::route(deps, team, &m, Event::Mention).await == Verdict::Taken {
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
        &ts,
    )
    .await
    {
        tracing::warn!(error = %e, "handle_addressed (mention) failed");
    }
}

async fn handle_message(deps: &Deps, team: Option<&str>, m: MessageEvent) {
    // Ignore bot/self messages and edits/joins/etc. (any subtype) ...
    let file_share = m.subtype.as_deref() == Some("file_share");
    if m.bot_id.is_some()
        || (m.subtype.is_some() && !file_share)
        || is_self(deps, m.user.as_deref()).await
    {
        return;
    }
    // ... except a message with a file, which is a message for the person like
    // any other. The agent never took it, and still does not.
    if file_share {
        inbound::route(deps, team, &m, Event::Message).await;
        return;
    }
    let Some(channel) = m.channel.clone() else {
        return;
    };
    let ts = m.ts.clone().unwrap_or_default();
    let thread_ts = m.thread_ts.clone().unwrap_or_else(|| ts.clone());
    let text = m.text.clone().unwrap_or_default();

    // A reply in the thread of an item that needs the person, in a DM or a
    // channel, belongs to the attention channel, not to the harness.
    if crate::channel::on_thread_reply(
        deps,
        team,
        m.user.as_deref(),
        &channel,
        &text,
        &ts,
        m.thread_ts.as_deref(),
    )
    .await
    {
        return;
    }

    // What is for the person, and what others say to the bot, is reported to the
    // control plane; only what is for the agent goes on.
    if inbound::route(deps, team, &m, Event::Message).await == Verdict::Taken {
        return;
    }

    // DMs are implicitly addressed to the bot → run a turn.
    if m.channel_type.as_deref() == Some("im") {
        if let Some(user) = m.user.as_deref() {
            crate::channel::link_first_dm(deps, user, &channel).await;
        }
        if let Err(e) = turn::handle_addressed(
            deps,
            team,
            &channel,
            &thread_ts,
            m.user.as_deref(),
            &text,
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
    // With require_mention disabled, every channel message runs a turn.
    if !deps.cfg().await.require_mention {
        if let Err(e) = turn::handle_addressed(
            deps,
            team,
            &channel,
            &thread_ts,
            m.user.as_deref(),
            &text,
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
            text,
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
    for action in &payload.actions {
        let Some(token) = action.value.clone() else {
            continue;
        };
        // The buttons of an item delivered by the control plane.
        if crate::channel::is_channel_action(&action.action_id) {
            crate::channel::on_click(deps, &payload, &action.action_id, &token).await;
            continue;
        }
        let (call, read) = ApprovalCallback::read(&token);
        let Some(cb) = kv::load_approval_cb(deps, call).await else {
            continue;
        };
        // The call is held again, for something else, and a newer card asks
        // for it: this click was on what the older one showed.
        if read != cb.pending_at {
            if let (Some(channel), Some(ts)) = (
                payload.channel.as_ref(),
                payload.message.as_ref().and_then(|m| m.ts.as_deref()),
            ) {
                close_card(
                    deps,
                    &channel.id,
                    ts,
                    "Nothing was decided: this request changed. Answer the newer one.",
                )
                .await;
            }
            continue;
        }
        let allow = match action.action_id.as_str() {
            "slack_approve" | "slack_approve_always" => true,
            "slack_reject" => false,
            _ => continue,
        };
        // Before the call runs: held again while it does, its newer card
        // stores its own callback here.
        kv::delete_approval_cb(deps, call).await;
        let result = approval::resolve(&deps.iii, &cb, allow, cfg.timeout_ms).await;
        if action.action_id == "slack_approve_always"
            && let Err(e) = approval::approve_always(
                &deps.iii,
                &cb.session_id,
                &cb.function_id,
                cb.namespace.as_deref(),
                cfg.timeout_ms,
            )
            .await
        {
            tracing::warn!(error = %e, "approve always failed");
        }
        let said = match result {
            Ok(false) => {
                "Nothing was decided: this request was already answered, or changed.".to_owned()
            }
            result => {
                if let Err(e) = result {
                    tracing::warn!(error = %e, "approval resolve failed");
                }
                format!(
                    "Approval resolved: {}",
                    action.action_id.trim_start_matches("slack_")
                )
            }
        };
        close_card(deps, &cb.channel, &cb.message_ts, &said).await;
    }
}

/// Takes the buttons off an approval card and says what came of it.
async fn close_card(deps: &Deps, channel: &str, ts: &str, text: &str) {
    let _ = slack::call(
        deps,
        "chat.update",
        json!({ "channel": channel, "ts": ts, "text": text, "blocks": [] }),
    )
    .await;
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
