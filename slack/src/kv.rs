//! Durable bridge state in `iii-state`: thread↔session mapping, the per-thread
//! pending context buffer, and approval-button callbacks.

use iii_sdk::CallRequest;
use iii_sdk::errors::Error;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::clients::state;
use crate::deps::{Deps, STATE_SCOPE};
use crate::types::ApprovalCallback;

/// Where a session's replies go.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Target {
    pub team: Option<String>,
    pub channel: String,
    pub thread_ts: String,
    /// User who addressed the bot (required to stream into a channel).
    #[serde(default)]
    pub recipient_user_id: Option<String>,
}

/// One captured-but-not-yet-acted-on message in a thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingMsg {
    pub user: Option<String>,
    pub text: String,
}

pub fn thread_key(team: Option<&str>, channel: &str, thread_ts: &str) -> String {
    format!("{}:{}:{}", team.unwrap_or("-"), channel, thread_ts)
}

/// The session id a new thread gets: known before its first
/// `harness::send`, so the first turn's system prompt already names it and
/// every later turn renders the same prompt. Deterministic, so a retried
/// first mention lands in the same session.
pub fn new_thread_session_id(team: Option<&str>, channel: &str, thread_ts: &str) -> String {
    format!("slack-{}-{channel}-{thread_ts}", team.unwrap_or("none"))
}

pub async fn thread_session(
    deps: &Deps,
    team: Option<&str>,
    channel: &str,
    thread_ts: &str,
) -> Option<String> {
    let key = format!("thread:{}:session", thread_key(team, channel, thread_ts));
    state::get_string(&deps.iii, STATE_SCOPE, &key, deps.cfg().await.timeout_ms).await
}

pub async fn set_thread_session(
    deps: &Deps,
    team: Option<&str>,
    channel: &str,
    thread_ts: &str,
    session_id: &str,
    recipient_user_id: Option<&str>,
) -> Result<(), Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let tk = thread_key(team, channel, thread_ts);
    state::set(
        &deps.iii,
        STATE_SCOPE,
        &format!("thread:{tk}:session"),
        json!(session_id),
        timeout,
    )
    .await?;
    let target = Target {
        team: team.map(str::to_string),
        channel: channel.to_string(),
        thread_ts: thread_ts.to_string(),
        recipient_user_id: recipient_user_id.map(str::to_string),
    };
    state::set(
        &deps.iii,
        STATE_SCOPE,
        &format!("session:{session_id}:target"),
        serde_json::to_value(&target).unwrap_or(json!({})),
        timeout,
    )
    .await?;
    Ok(())
}

pub async fn session_target(deps: &Deps, session_id: &str) -> Option<Target> {
    let v = state::get_value(
        &deps.iii,
        STATE_SCOPE,
        &format!("session:{session_id}:target"),
        deps.cfg().await.timeout_ms,
    )
    .await?;
    serde_json::from_value(v).ok()
}

/// The thread a session answers in, or for a sub-agent's session the thread of
/// the one it works for, with that session's id.
pub async fn root_target(deps: &Deps, session_id: &str) -> Option<(String, Target)> {
    let mut session_id = session_id.to_string();
    // More than the harness nests, and an end to a loop.
    for _ in 0..64 {
        if let Some(target) = session_target(deps, &session_id).await {
            return Some((session_id, target));
        }
        let request = CallRequest {
            function_id: "session::get".into(),
            payload: json!({ "session_id": session_id }),
            action: None,
            timeout_ms: Some(deps.cfg().await.timeout_ms),
        };
        let session = deps.iii.call(request).await.ok()?;
        session_id = session["meta"]["metadata"]["parent_session_id"]
            .as_str()?
            .to_string();
    }
    None
}

pub async fn push_pending(
    deps: &Deps,
    team: Option<&str>,
    channel: &str,
    thread_ts: &str,
    msg: PendingMsg,
    max: u32,
) -> Result<(), Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let key = format!("thread:{}:pending", thread_key(team, channel, thread_ts));
    let mut buf: Vec<PendingMsg> = state::get_value(&deps.iii, STATE_SCOPE, &key, timeout)
        .await
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    buf.push(msg);
    let max = max.max(1) as usize;
    if buf.len() > max {
        let drop = buf.len() - max;
        buf.drain(0..drop);
    }
    state::set(
        &deps.iii,
        STATE_SCOPE,
        &key,
        serde_json::to_value(&buf).unwrap_or(json!([])),
        timeout,
    )
    .await
}

pub async fn take_pending(
    deps: &Deps,
    team: Option<&str>,
    channel: &str,
    thread_ts: &str,
) -> Vec<PendingMsg> {
    let timeout = deps.cfg().await.timeout_ms;
    let key = format!("thread:{}:pending", thread_key(team, channel, thread_ts));
    let buf: Vec<PendingMsg> = state::get_value(&deps.iii, STATE_SCOPE, &key, timeout)
        .await
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    if !buf.is_empty() {
        let _ = state::delete(&deps.iii, STATE_SCOPE, &key, timeout).await;
    }
    buf
}

pub async fn store_approval_cb(
    deps: &Deps,
    token: &str,
    cb: &ApprovalCallback,
) -> Result<(), Error> {
    state::set(
        &deps.iii,
        STATE_SCOPE,
        &format!("cb:{token}"),
        serde_json::to_value(cb).unwrap_or(json!({})),
        deps.cfg().await.timeout_ms,
    )
    .await
}

/// `None` when the call has no card waiting for an answer.
pub async fn load_approval_cb(deps: &Deps, token: &str) -> Result<Option<ApprovalCallback>, Error> {
    let v = state::get(
        &deps.iii,
        STATE_SCOPE,
        &format!("cb:{token}"),
        deps.cfg().await.timeout_ms,
    )
    .await?;
    Ok(serde_json::from_value(v).ok())
}

/// Runs `work` while nothing else touches the card of `call`: a click being
/// answered, the end of its hold and a newer card wait for each other.
pub async fn alone_with_card<T>(deps: &Deps, call: &str, work: impl Future<Output = T>) -> T {
    let key = format!("cb:{call}");
    let lock = deps.runtime.stream_lock(&key);
    let out = {
        let _alone = lock.lock().await;
        work.await
    };
    deps.runtime.release_stream_lock(&key, &lock);
    out
}

pub async fn delete_approval_cb(deps: &Deps, token: &str) {
    let _ = state::delete(
        &deps.iii,
        STATE_SCOPE,
        &format!("cb:{token}"),
        deps.cfg().await.timeout_ms,
    )
    .await;
}
