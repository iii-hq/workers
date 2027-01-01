//! Whether an idle conversation's compaction is prepared, or done, while its
//! provider still has it cached: always with `compaction.idle:
//! "before_cache_expires"`, and with `on_return` after a schedule's turn
//! whose next run comes too late for the cache. iii's own conversations have
//! their summary written then ([`super::ahead`]) and stay whole; another
//! agent's gets its own `/compact`, for only the agent can write that summary.
//!
//! In memory: a restart forgets what waits, and the conversation is as with
//! `on_return`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::CallRequest;
use serde_json::{Value, json};

use super::ahead::LEAD_MS;
use crate::autocompact::{self, IDLE_MIN_PAUSE_MS};
use crate::config::IdleCompaction;
use crate::context_snapshot::ContextSnapshotV1;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn;
use crate::functions::harnesses::{Route, resolve_route};
use crate::timer::OneShots;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

const SCHEDULES_FN: &str = "cron::schedules::list";
const SCHEDULE_FN: &str = "cron::schedules::get";
const SCHEDULES_TIMEOUT_MS: u64 = 5_000;

/// How much sooner than an hour after its last answer an agent's conversation
/// may compact: the time runs from the request, and ends [`LEAD_MS`] early.
/// One that is cached for minutes only is left alone, for a person may still
/// be reading its answer.
const SOONER_MS: i64 = 15 * 60_000;

#[derive(Clone, Default)]
pub struct BeforeExpiry {
    /// The last turn a schedule started in each conversation it continues.
    scheduled: Arc<Mutex<HashMap<String, String>>>,
    timers: OneShots,
}

impl BeforeExpiry {
    fn scheduled(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.scheduled.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A schedule's message started `turn_id` in a conversation there was.
    pub fn note_scheduled(&self, session_id: &str, turn_id: &str) {
        self.scheduled()
            .insert(session_id.to_string(), turn_id.to_string());
    }

    pub fn by_a_schedule(&self, session_id: &str, turn_id: &str) -> bool {
        self.scheduled()
            .get(session_id)
            .is_some_and(|scheduled| scheduled == turn_id)
    }

    #[cfg(test)]
    pub(crate) fn is_waiting(&self, session_id: &str) -> bool {
        self.timers.is_armed(session_id)
    }

    /// Somebody else has a part in the turn a schedule started.
    pub(crate) fn joined(&self, session_id: &str) {
        self.scheduled().remove(session_id);
    }

    /// The conversation is gone.
    pub(crate) fn forget(&self, session_id: &str) {
        self.timers.cancel(session_id);
        self.scheduled().remove(session_id);
    }
}

/// `turn_id` ended a while ago and the cache of its last request ends at
/// `ends`: whether this is the moment to use it.
pub(super) async fn is_due(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    last_answer: i64,
    ends: i64,
) -> bool {
    match deps.cfg().await.compaction.idle {
        IdleCompaction::Never => false,
        IdleCompaction::BeforeCacheExpires => true,
        IdleCompaction::OnReturn => {
            // A run within the hour doesn't compact, so it has no use for it.
            let cold = ends.max(last_answer.saturating_add(IDLE_MIN_PAUSE_MS));
            deps.before_expiry.by_a_schedule(session_id, turn_id)
                && next_runs(deps, session_id)
                    .await
                    .is_some_and(|next| !next.is_empty() && next.iter().all(|at| *at > cold))
        }
    }
}

/// When each schedule that goes on in the conversation runs next. `None` when
/// the cron worker doesn't say.
async fn next_runs(deps: &Deps, session_id: &str) -> Option<Vec<i64>> {
    let listed = ask_cron(deps, SCHEDULES_FN, json!({})).await?;
    let mut next = Vec::new();
    for row in listed["schedules"].as_array()? {
        let Some(at) = row["next_at"].as_i64().filter(|_| row["enabled"] == true) else {
            continue;
        };
        let goes_on = match goes_on_in(row, session_id) {
            Some(goes_on) => goes_on,
            // The list leaves out what a function is called with.
            None => {
                let whole = ask_cron(deps, SCHEDULE_FN, json!({ "id": row["id"] })).await?;
                whole["schedule"]["target"]["input"]["session_id"] == session_id
            }
        };
        if goes_on {
            next.push(at);
        }
    }
    Some(next)
}

async fn ask_cron(deps: &Deps, function_id: &str, payload: Value) -> Option<Value> {
    let answer = deps.iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(SCHEDULES_TIMEOUT_MS),
    });
    answer
        .await
        .inspect_err(|error| {
            tracing::warn!(%error, function_id, "nothing is compacted ahead of a schedule");
        })
        .ok()
}

/// A listed schedule's runs are messages to the conversation: an agent's
/// prompt, or a notification to the chat that made it. `None` for a call of
/// `harness::send`, whose input alone says where it goes.
fn goes_on_in(row: &Value, session_id: &str) -> Option<bool> {
    let target = &row["target"];
    if target["function_id"] == crate::functions::SEND_ID {
        return None;
    }
    let session = match target.is_null() {
        true => &row["owner"]["session_id"],
        false => &target["agent"]["chat"],
    };
    Some(session == session_id)
}

/// The transcript row of a `/compact` sent here.
const ROW_PREFIX: &str = "e_idle_compact_";

/// The status reason a turn started here ends with: not news to anybody.
pub(crate) const DONE_REASON: &str = "compacted";

/// `entry_id` is the message of a turn started here.
pub(crate) fn is_ours(entry_id: Option<&str>) -> bool {
    entry_id.is_some_and(|id| id.starts_with(ROW_PREFIX))
}

/// A turn of another agent's conversation completed with the context `last`,
/// and nothing follows it: have the agent compact shortly before its cache
/// ends, when nobody went on by then.
pub(crate) fn foreign_turn_ended(deps: &Deps, last: &ContextSnapshotV1) {
    let Some(ends) = last.cache_expires_at_ms else {
        return;
    };
    let at = ends - LEAD_MS;
    let soonest = last.timestamp + IDLE_MIN_PAUSE_MS - SOONER_MS;
    if autocompact::measure(last) < autocompact::IDLE_MIN_TOKENS || at < soonest {
        return;
    }
    let (session_id, turn_id) = (last.session_id.clone(), last.turn_id.clone());
    let answered = last.timestamp;
    let task = deps.clone();
    let timers = &deps.before_expiry.timers;
    timers.arm(session_id.clone(), at, async move {
        if AgentMessage::now_ms() >= ends
            || !is_due(&task, &session_id, &turn_id, answered, ends).await
        {
            return;
        }
        match Box::pin(compact(&task, &session_id, &turn_id)).await {
            Ok(true) => {
                tracing::info!(%session_id, "the agent compacts before the cache ends");
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%session_id, %error, "not compacted before the cache ends");
            }
        }
    });
}

/// Start the agent's `/compact`, unless somebody went on after `turn_id`, the
/// conversation waits for an answer or is put away, or that turn was a
/// `/compact` itself: one quiet spell compacts once.
async fn compact(deps: &Deps, session_id: &str, turn_id: &str) -> Result<bool, HarnessError> {
    let _guard = deps.locks.guard(session_id).await;
    let last = ext_turn::get_record(deps, session_id).await?;
    let Some(last) = last.filter(|last| {
        last.turn_id == turn_id
            && last.status == TurnStatus::Completed
            && last.parent_session_id.is_none()
            // One held to a policy that asks takes a command only from a person.
            && last.limits.is_none()
    }) else {
        return Ok(false);
    };
    let (Route::Foreign(target), Some(stored)) =
        resolve_route(deps, None, Some(session_id)).await?
    else {
        return Ok(false);
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let put_away = stored.metadata.contains_key("archived_at")
        || crate::functions::send::is_read_only(&stored.metadata);
    if !target.compact
        || put_away
        || crate::ask_store::open_count(deps, session_id).await? > 0
        || !crate::state::list_queued(&deps.iii, session_id, timeout)
            .await?
            .is_empty()
    {
        return Ok(false);
    }
    if let Some(entry_id) = &last.user_entry_id {
        let asked = deps
            .session()
            .await
            .sent_message(session_id, entry_id)
            .await?;
        if asked.is_some_and(|(asked, _)| super::parse_message(&asked).is_some()) {
            return Ok(false);
        }
    }
    ext_turn::start_turn_locked(
        deps,
        &target,
        session_id,
        AgentMessage::user_text(super::COMMAND),
        format!("{ROW_PREFIX}{turn_id}"),
        last.opts(),
        ext_turn::Marks {
            origin: Some(&json!({ "notification": true, "idle_compaction": true })),
            ..Default::default()
        },
    )
    .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows as `cron::schedules::list` answers them.
    #[test]
    fn a_schedule_goes_on_in_the_chat_it_writes_to() {
        let agent = json!({ "agent": { "session_id": "s1", "chat": "s1" } });
        let own_chat = json!({ "agent": { "chat": "s1" } });
        let elsewhere = json!({ "agent": { "chat": "s2" } });
        let sends = json!({ "function_id": "harness::send" });
        let calls = json!({ "function_id": "shell::exec" });
        for (case, target, goes_on) in [
            ("a chat somebody chose", agent, Some(true)),
            ("a chat of its own", own_chat, Some(true)),
            ("another chat", elsewhere, Some(false)),
            ("a send: its input says", sends, None),
            ("another function", calls, Some(false)),
        ] {
            let row = json!({ "target": target, "owner": { "kind": "person" } });
            assert_eq!(goes_on_in(&row, "s1"), goes_on, "{case}");
        }
        let chats = json!({ "owner": { "kind": "chat", "session_id": "s1" } });
        assert_eq!(goes_on_in(&chats, "s1"), Some(true));
        assert_eq!(goes_on_in(&chats, "s2"), Some(false));
    }
}
