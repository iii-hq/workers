//! Route inbound Slack events and interactions: gate harness turns on explicit
//! mention, capture untagged messages as thread context, and resolve approvals.

use iii_activity::channel;
use iii_sdk::errors::Error;

use crate::catch_up;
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
        SlackEvent::AppMention(m) => live(deps, team.as_deref(), Event::Mention, m).await,
        SlackEvent::Message(m) => live(deps, team.as_deref(), Event::Message, m).await,
        SlackEvent::AssistantThreadStarted { assistant_thread } => {
            tracing::info!(
                channel = %assistant_thread.channel_id,
                "assistant thread started"
            );
        }
        SlackEvent::Other => {}
    }
}

/// A message Slack just sent. When nobody took it, the history gives it again.
async fn live(deps: &Deps, team: Option<&str>, event: Event, m: MessageEvent) {
    let ts = m.ts.clone().unwrap_or_default();
    match take(deps, team, event, m, false).await {
        Ok(()) => catch_up::handled(deps, &ts).await,
        Err(error) => {
            tracing::warn!(%error, "nobody took this message; it will be read from the history");
            catch_up::missed(deps, &ts).await;
        }
    }
}

/// Handles a message once, whichever brings it first: its event or the history
/// (`replayed`). `Err` when nobody took it: it is to be handled again.
pub(crate) async fn take(
    deps: &Deps,
    team: Option<&str>,
    event: Event,
    m: MessageEvent,
    replayed: bool,
) -> Result<(), Error> {
    let key = format!(
        "{event:?}:{}:{}",
        m.channel.as_deref().unwrap_or_default(),
        m.ts.as_deref().unwrap_or_default()
    );
    if !record_seen(&deps.runtime.seen_events, &key, std::time::Instant::now()) {
        return Ok(());
    }
    let taken = match event {
        Event::Mention => handle_mention(deps, team, m, replayed).await,
        Event::Message => handle_message(deps, team, m, replayed).await,
    };
    if taken.is_err() {
        deps.runtime.seen_events.remove(&key);
    }
    taken
}

/// Runs the agent's turn. `Err` only when the harness is not there: the
/// message's id is the idempotency key, so it is one turn however often it is
/// sent. The agent does not start on what the history gives a day late.
async fn address(
    deps: &Deps,
    team: Option<&str>,
    channel: &str,
    thread_ts: &str,
    m: &MessageEvent,
    replayed: bool,
) -> Result<(), Error> {
    let ts = m.ts.as_deref().unwrap_or_default();
    if replayed && catch_up::is_stale(ts) {
        tracing::info!(
            channel,
            "a message for the agent is more than a day old; skipped"
        );
        catch_up::skipped(deps);
        return Ok(());
    }
    let text = m.text.as_deref().unwrap_or_default();
    let user = m.user.as_deref();
    match turn::handle_addressed(deps, team, channel, thread_ts, user, text, ts).await {
        Err(error) if iii_activity::channel::unreachable(&error) => Err(error),
        Err(error) => {
            tracing::warn!(%error, channel, "handle_addressed failed");
            Ok(())
        }
        Ok(()) => Ok(()),
    }
}

async fn is_self(deps: &Deps, user: Option<&str>) -> bool {
    match (user, deps.bot_user_id().await) {
        (Some(u), Some(bot)) => u == bot,
        _ => false,
    }
}

async fn handle_mention(
    deps: &Deps,
    team: Option<&str>,
    m: MessageEvent,
    replayed: bool,
) -> Result<(), Error> {
    if m.bot_id.is_some() || is_self(deps, m.user.as_deref()).await {
        return Ok(());
    }
    if inbound::route(deps, team, &m, Event::Mention).await? == Verdict::Taken {
        return Ok(());
    }
    let (Some(channel), Some(ts)) = (m.channel.clone(), m.ts.clone()) else {
        return Ok(());
    };
    let thread_ts = m.thread_ts.clone().unwrap_or(ts);
    address(deps, team, &channel, &thread_ts, &m, replayed).await
}

async fn handle_message(
    deps: &Deps,
    team: Option<&str>,
    m: MessageEvent,
    replayed: bool,
) -> Result<(), Error> {
    // Ignore bot/self messages and edits/joins/etc. (any subtype) ...
    let file_share = m.subtype.as_deref() == Some("file_share");
    if m.bot_id.is_some()
        || (m.subtype.is_some() && !file_share)
        || is_self(deps, m.user.as_deref()).await
    {
        return Ok(());
    }
    // ... except a message with a file, which is a message for the person like
    // any other. The agent never took it, and still does not.
    if file_share {
        inbound::route(deps, team, &m, Event::Message).await?;
        return Ok(());
    }
    let Some(channel) = m.channel.clone() else {
        return Ok(());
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
    .await?
    {
        return Ok(());
    }

    // `start` asks to receive what needs the person here.
    if m.channel_type.as_deref() == Some("im")
        && let Some(user) = m.user.as_deref()
        && crate::channel::on_start(deps, user, &channel, &text).await?
    {
        return Ok(());
    }

    // What is for the person, and what others say to the bot, is reported to the
    // control plane; only what is for the agent goes on.
    if inbound::route(deps, team, &m, Event::Message).await? == Verdict::Taken {
        return Ok(());
    }

    // DMs are implicitly addressed to the bot → run a turn.
    if m.channel_type.as_deref() == Some("im") {
        if let Some(user) = m.user.as_deref()
            && crate::channel::link_first_dm(deps, user, &channel).await
            && inbound::route(deps, team, &m, Event::Message).await? == Verdict::Taken
        {
            return Ok(());
        }
        return address(deps, team, &channel, &thread_ts, &m, replayed).await;
    }

    // Channel message. If it mentions the bot, the app_mention event will drive
    // the turn — don't double-handle here.
    if mentions_bot(deps, &text).await {
        return Ok(());
    }
    // What a channel said while the worker was off starts no turn by itself, and
    // the next mention reads its thread.
    if replayed {
        return Ok(());
    }
    // With require_mention disabled, every channel message runs a turn.
    if !deps.cfg().await.require_mention {
        return address(deps, team, &channel, &thread_ts, &m, replayed).await;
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
    Ok(())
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
        let answer = answer_card(deps, &payload, &action.action_id, call, read);
        kv::alone_with_card(deps, call, answer).await;
    }
}

/// A click on the card of a held call, which shows its hold since `read`.
async fn answer_card(
    deps: &Deps,
    payload: &InteractionPayload,
    action_id: &str,
    call: &str,
    read: Option<i64>,
) {
    let (allow, always) = match action_id {
        "slack_approve" => (true, false),
        "slack_approve_always" => (true, true),
        "slack_reject" => (false, false),
        _ => return,
    };
    let cb = match kv::load_approval_cb(deps, call).await {
        Ok(Some(cb)) => cb,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(error = %e, "approval card not read");
            return crate::channel::ephemeral(deps, payload, channel::NOT_DECIDED).await;
        }
    };
    // On an old card too: only whoever the channel posts to now decides.
    let place = payload.channel.as_ref().map(|c| c.id.as_str());
    let user = payload.user.as_ref().map(|user| user.id.as_str());
    if !crate::channel::may_decide(deps, place.unwrap_or_default(), user).await {
        return crate::channel::ephemeral(deps, payload, channel::CANNOT_ANSWER).await;
    }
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
        return;
    }
    let timeout_ms = deps.cfg().await.timeout_ms;
    let answer = match approval::resolve(&deps.iii, &cb, allow, timeout_ms).await {
        Ok(answer) => answer,
        // The card stays as it is: to try again, and for the end of its hold
        // to close it if the answer counted.
        Err(e) => {
            tracing::warn!(error = %e, "approval resolve failed");
            return crate::channel::ephemeral(deps, payload, channel::unanswered(&e)).await;
        }
    };
    kv::delete_approval_cb(deps, call).await;
    // What was approved may still run.
    let mut said = match (answer.counted, allow, always) {
        (false, ..) => channel::decided_before(answer.standing.as_deref())
            .unwrap_or("Nothing was decided: this request was already answered, or changed."),
        (_, true, true) => "Approved always",
        (_, true, false) => "Approved",
        _ => "Rejected",
    }
    .to_owned();
    // Only an answer that counted makes the rule.
    if answer.counted
        && always
        && let Err(e) = approval::approve_always(
            &deps.iii,
            &cb.session_id,
            &cb.function_id,
            cb.namespace.as_deref(),
            timeout_ms,
        )
        .await
    {
        tracing::warn!(error = %e, "approve always failed");
        said = format!("Approved. {}", channel::rule_not_saved(&e));
    }
    close_card(deps, &cb.channel, &cb.message_ts, &said).await;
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
