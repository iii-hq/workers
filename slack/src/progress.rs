//! What a running turn is at, in the thread's status line: the words the model
//! gives each call ("Reading the open pull requests"), then for how long. Every
//! change is made under the session's stream lock, so a status on its way to Slack
//! does not land after the one that follows it.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::clients::slack;
use crate::deps::{Deps, Step};
use crate::kv;
use crate::types::{AgentMessage, ContentBlock};

/// Slack drops a status after two minutes.
const AGAIN: Duration = Duration::from_secs(60);
const MAX_CHARS: usize = 150;

/// Show the step `message`, the transcript's `entry_id`, is at. Words for the
/// person are progress of their own, and an old message that is replayed is not
/// what the turn is at.
pub async fn on_message(deps: &Deps, session_id: &str, entry_id: &str, message: &AgentMessage) {
    let at = message.timestamp;
    if !runs(deps, session_id, at) {
        return;
    }
    match message.content.iter().rev().find_map(now) {
        Some(Now::Calls(words)) => show(deps, session_id, entry_id, at, &words).await,
        Some(Now::Speaks) => pause(deps, session_id, Some(at)).await,
        None => {}
    }
}

/// Whether what was written at `at` is of the session's running turn.
fn runs(deps: &Deps, session_id: &str, at: i64) -> bool {
    let turn = deps.runtime.turns.get(session_id);
    turn.is_some_and(|turn| at >= turn.started_at)
}

enum Now {
    Calls(String),
    Speaks,
}

fn now(block: &ContentBlock) -> Option<Now> {
    match block {
        ContentBlock::Text { text } if !text.trim().is_empty() => Some(Now::Speaks),
        ContentBlock::FunctionCall {
            function_id,
            arguments,
        } if function_id == "agent_call" => {
            // Arguments still being written have no last word yet.
            if arguments.get("_partial").is_some() {
                return None;
            }
            let words = arguments.get("description")?.as_str()?.trim();
            (!words.is_empty()).then(|| Now::Calls(words.chars().take(MAX_CHARS).collect()))
        }
        _ => None,
    }
}

/// Show `words` until the next step, and again before Slack drops them.
async fn show(deps: &Deps, session_id: &str, entry_id: &str, at: i64, words: &str) {
    // Said before, or older than what is shown: events of two entries can swap.
    let old = || {
        let step = deps.runtime.steps.get(session_id);
        step.is_some_and(|step| match step.entry_id == entry_id {
            true => step.words == words,
            false => at < step.at,
        })
    };
    if old() {
        return;
    }
    let Some(target) = kv::session_target(deps, session_id).await else {
        return;
    };
    let step = Step {
        entry_id: entry_id.to_string(),
        at,
        words: words.to_string(),
        since: Instant::now(),
        paused: false,
        target,
    };
    let lock = deps.runtime.stream_lock(session_id);
    let _guard = lock.lock().await;
    if !old() && runs(deps, session_id, at) {
        keep(deps, session_id, step).await;
    }
    deps.runtime.release_stream_lock(session_id, &lock);
}

/// Show `step`, and again each minute. The caller holds the session's lock.
async fn keep(deps: &Deps, session_id: &str, step: Step) {
    let since = step.since;
    set(deps, &step).await;
    deps.runtime.steps.insert(session_id.to_string(), step);
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(AGAIN).await;
            let lock = deps.runtime.stream_lock(&session_id);
            let _guard = lock.lock().await;
            let step = deps.runtime.steps.get(&session_id).map(|s| s.clone());
            let step = step.filter(|step| step.since == since && !step.paused);
            if let Some(step) = &step {
                set(&deps, step).await;
            }
            deps.runtime.release_stream_lock(&session_id, &lock);
            if step.is_none() {
                return;
            }
        }
    });
}

/// The step is not what the thread waits for: a person has to decide, or the
/// message written at `at` speaks. Slack clears the status when the app writes.
pub async fn pause(deps: &Deps, session_id: &str, at: Option<i64>) {
    if !deps.runtime.steps.contains_key(session_id) {
        return;
    }
    let lock = deps.runtime.stream_lock(session_id);
    let _guard = lock.lock().await;
    if let Some(mut step) = deps.runtime.steps.get_mut(session_id)
        && at.is_none_or(|at| at > step.at)
    {
        step.paused = true;
    }
    deps.runtime.release_stream_lock(session_id, &lock);
}

/// The person decided: the paused step goes on, or else `words`.
pub async fn resume(deps: &Deps, session_id: &str, words: &str) {
    let lock = deps.runtime.stream_lock(session_id);
    let guard = lock.lock().await;
    let step = deps.runtime.steps.get(session_id).map(|s| s.clone());
    let none = step.is_none();
    if let Some(step) = step.filter(|step| step.paused && runs(deps, session_id, step.at)) {
        let step = Step {
            since: Instant::now(),
            paused: false,
            ..step
        };
        keep(deps, session_id, step).await;
    }
    drop(guard);
    deps.runtime.release_stream_lock(session_id, &lock);
    let turn = deps.runtime.turns.get(session_id).map(|t| t.started_at);
    if let (true, Some(at)) = (none, turn) {
        show(deps, session_id, "", at, words).await;
    }
}

/// The turn is over.
pub async fn clear(deps: &Deps, session_id: &str) {
    let lock = deps.runtime.stream_lock(session_id);
    let _guard = lock.lock().await;
    if let Some((_, step)) = deps.runtime.steps.remove(session_id) {
        status(deps, &step.target, "", None).await;
    }
    deps.runtime.release_stream_lock(session_id, &lock);
}

async fn set(deps: &Deps, step: &Step) {
    let words = match step.since.elapsed().as_secs() / 60 {
        0 => step.words.clone(),
        minutes => format!("{} ({minutes} min)", step.words),
    };
    status(deps, &step.target, "is working…", Some(words)).await;
}

async fn status(deps: &Deps, target: &kv::Target, status: &str, words: Option<String>) {
    let mut params = json!({ "channel_id": target.channel, "thread_ts": target.thread_ts,
        "status": status });
    if let Some(words) = words {
        params["loading_messages"] = json!([words]);
    }
    if let Err(error) = slack::call(deps, "assistant.threads.setStatus", params).await {
        tracing::debug!(%error, "the thread's status was not set");
    }
}
