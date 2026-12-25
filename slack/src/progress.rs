//! What a running turn is at, in the thread's status line: the words the model
//! gives each call ("Reading the open pull requests"), then for how long.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::clients::slack;
use crate::deps::{Deps, Step};
use crate::kv;
use crate::types::{AgentMessage, ContentBlock};

/// Slack drops a status after two minutes.
const AGAIN: Duration = Duration::from_secs(60);
const MAX_CHARS: usize = 150;

/// Show the step `message` is at. Words for the person are progress of their
/// own, and an old message that is replayed is not what the turn is at.
pub async fn on_message(deps: &Deps, session_id: &str, message: &AgentMessage) {
    let runs = deps
        .runtime
        .turns
        .get(session_id)
        .is_some_and(|turn| message.timestamp >= turn.started_at);
    if !runs {
        return;
    }
    match message.content.iter().rev().find_map(now) {
        Some(Now::Calls(words)) => show(deps, session_id, &words).await,
        Some(Now::Speaks) => pause(deps, session_id),
        None => {}
    }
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
pub async fn show(deps: &Deps, session_id: &str, words: &str) {
    let same = |step: &Step| step.words == words;
    if deps.runtime.steps.get(session_id).is_some_and(|s| same(&s)) {
        return;
    }
    let Some(target) = kv::session_target(deps, session_id).await else {
        return;
    };
    let since = Instant::now();
    let step = Step {
        words: words.to_string(),
        since,
        target,
    };
    set(deps, &step).await;
    deps.runtime.steps.insert(session_id.to_string(), step);
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(AGAIN).await;
            let step = deps.runtime.steps.get(&session_id).map(|s| s.clone());
            match step {
                Some(step) if step.since == since => set(&deps, &step).await,
                _ => return,
            }
        }
    });
}

/// The step is over, and what comes next shows itself: Slack clears the status
/// when the app writes.
pub fn pause(deps: &Deps, session_id: &str) {
    deps.runtime.steps.remove(session_id);
}

/// The turn is over.
pub async fn clear(deps: &Deps, session_id: &str) {
    if let Some((_, step)) = deps.runtime.steps.remove(session_id) {
        status(deps, &step.target, "", None).await;
    }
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
