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
                && runs_after(&schedules(deps).await, session_id, cold)
        }
    }
}

/// Every schedule there is, as the cron worker lists them; none when it does
/// not answer.
async fn schedules(deps: &Deps) -> Value {
    let listed = deps.iii.call(CallRequest {
        function_id: SCHEDULES_FN.into(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(SCHEDULES_TIMEOUT_MS),
    });
    listed.await.unwrap_or_else(|error| {
        tracing::warn!(%error, "could not read the schedules: nothing is compacted ahead of them");
        Value::Null
    })
}

/// A schedule goes on in `session_id`, and none does before `cold`.
fn runs_after(listed: &Value, session_id: &str, cold: i64) -> bool {
    let rows = listed["schedules"].as_array().into_iter().flatten();
    let mut next = rows
        .filter(|row| row["enabled"] == true && goes_on_in(row, session_id))
        .filter_map(|row| row["next_at"].as_i64())
        .peekable();
    next.peek().is_some() && next.all(|at| at > cold)
}

/// Its runs are messages to the conversation: an agent's prompt that names
/// it, a call of `harness::send`, or a notification to the chat that made it.
fn goes_on_in(row: &Value, session_id: &str) -> bool {
    let target = &row["target"];
    let session = if target.is_null() {
        &row["owner"]["session_id"]
    } else if target["function_id"] == crate::functions::SEND_ID {
        &target["input"]["session_id"]
    } else {
        &target["agent"]["session_id"]
    };
    session == session_id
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
        let asked = deps.session().await.message(session_id, entry_id).await?;
        if asked.is_some_and(|asked| super::parse_message(&asked).is_some()) {
            return Ok(false);
        }
    }
    ext_turn::start_turn_locked(
        deps,
        &target,
        session_id,
        AgentMessage::user_text(super::COMMAND),
        format!("e_idle_compact_{turn_id}"),
        last.opts(),
        Some(&json!({ "notification": true, "idle_compaction": true })),
    )
    .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(next_at: Option<i64>, target: Value) -> Value {
        json!({ "enabled": true, "next_at": next_at, "target": target,
                "owner": { "kind": "person" } })
    }

    #[test]
    fn a_schedule_must_go_on_in_the_conversation_and_none_before_it_is_cold() {
        let here = json!({ "agent": { "session_id": "s1" } });
        let sends = json!({ "function_id": "harness::send", "input": { "session_id": "s1" } });
        let elsewhere = json!({ "agent": { "session_id": "s2" } });
        let calls = json!({ "function_id": "shell::exec", "input": { "session_id": "s1" } });
        let mut paused = row(Some(900), here.clone());
        paused["enabled"] = json!(false);
        let mine = json!({ "enabled": true, "next_at": 900,
            "owner": { "kind": "chat", "session_id": "s1" } });
        for (case, rows, due) in [
            ("none", vec![], false),
            (
                "an agent's prompt",
                vec![row(Some(900), here.clone())],
                true,
            ),
            ("a send", vec![row(Some(900), sends)], true),
            ("a chat's own", vec![mine], true),
            ("another chat", vec![row(Some(900), elsewhere)], false),
            ("another function", vec![row(Some(900), calls)], false),
            ("paused", vec![paused], false),
            ("over", vec![row(None, here.clone())], false),
            ("still cached", vec![row(Some(500), here.clone())], false),
            (
                "another one uses the cache",
                vec![row(Some(900), here.clone()), row(Some(400), here)],
                false,
            ),
        ] {
            let listed = json!({ "schedules": rows });
            assert_eq!(runs_after(&listed, "s1", 500), due, "{case}");
        }
        assert!(!runs_after(&Value::Null, "s1", 500), "cron is away");
    }
}
