//! Which chat a tab was opened from (`iii_calling_chat` has the order of the
//! three places it is read from).
//!
//! This decides only what a tab strip SHOWS first. It is not a permission:
//! the input is whatever the caller wrote, every caller can use every tab, and
//! no function may be allowed or refused because of it.

use std::time::Duration;

use iii_calling_chat::{Call, SESSION_STAMP, calling_chat, visible_chat};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

/// The chat the current call comes from, if any. Read it in the handler task: a
/// spawned task has no invocation.
fn of_call(input: Option<&str>) -> Option<String> {
    let call = iii_sdk::current_invocation();
    let stamp = call
        .as_ref()
        .and_then(|call| call.metadata.as_ref()?.get(SESSION_STAMP)?.as_str());
    calling_chat(Call {
        stamp,
        baggage: call.as_ref().and_then(|call| call.baggage.as_deref()),
        input,
    })
}

/// How long a tab waits to learn whose chat it is before it opens, over all
/// the parents asked.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

/// The chat a person has on screen for the current call: what a sub-agent or
/// a side chat opens belongs to the chat it is part of. It may take
/// `LOOKUP_TIMEOUT`, so ask once the call is known to be allowed.
pub async fn shown_in(iii: &IIIClient, input: Option<&str>) -> Option<String> {
    let chat = of_call(input)?;
    let lookup = |id: String| async move {
        let request = CallRequest {
            function_id: "session::get".to_string(),
            payload: json!({ "session_id": id }),
            action: None,
            timeout_ms: Some(LOOKUP_TIMEOUT.as_millis() as u64),
        };
        iii.call(request).await.ok()
    };
    Some(visible_or_own(chat, lookup).await)
}

/// The visible chat for `chat`. One that can't be looked up in time (an unsent
/// draft, no session-manager) keeps its own id.
async fn visible_or_own<F, Fut>(chat: String, lookup: F) -> String
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<Value>>,
{
    let walk = tokio::time::timeout(LOOKUP_TIMEOUT, visible_chat(&chat, lookup)).await;
    walk.ok().flatten().unwrap_or(chat)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn within(metadata: Option<Value>, baggage: Option<&str>) -> Option<String> {
        let call = iii_sdk::InvocationCtx {
            function_id: "browser::sessions::start".to_string(),
            invocation_id: "i1".to_string(),
            caller: None,
            activation: None,
            observe_depth: 0,
            metadata,
            traceparent: None,
            baggage: baggage.map(str::to_string),
        };
        iii_sdk::scope(call, async { of_call(Some("chat-c")) }).await
    }

    #[tokio::test]
    async fn the_invocation_wins_over_the_input() {
        let turn = Some("iii.session.id=chat-b");
        let stamp = json!({ SESSION_STAMP: "chat-a" });
        assert_eq!(within(Some(stamp), turn).await.as_deref(), Some("chat-a"));
        assert_eq!(within(None, turn).await.as_deref(), Some("chat-b"));
        assert_eq!(within(None, None).await.as_deref(), Some("chat-c"));
    }

    #[test]
    fn outside_a_call_only_the_input_counts() {
        assert_eq!(of_call(Some("chat-c")).as_deref(), Some("chat-c"));
        assert_eq!(of_call(None), None);
    }

    /// `session::get` for chats named after how many parents they have, each
    /// answer taking `delay`.
    async fn walked_from(chat: &str, delay: Duration) -> String {
        visible_or_own(chat.to_string(), |id| async move {
            tokio::time::sleep(delay).await;
            let metadata = match id.parse::<u32>().ok()? {
                0 => json!({}),
                above => json!({ "parent_session_id": (above - 1).to_string() }),
            };
            Some(json!({ "meta": { "metadata": metadata } }))
        })
        .await
    }

    #[tokio::test(start_paused = true)]
    async fn a_part_of_a_chat_opens_for_that_chat() {
        assert_eq!(walked_from("3", Duration::from_millis(10)).await, "0");
        assert_eq!(walked_from("0", Duration::from_millis(10)).await, "0");
        // Unknown: an unsent draft, or no session-manager.
        let unknown = walked_from("draft", Duration::from_millis(10)).await;
        assert_eq!(unknown, "draft");
    }

    #[tokio::test(start_paused = true)]
    async fn the_whole_walk_has_one_limit() {
        let started = tokio::time::Instant::now();
        // Each answer is in time, all of them together are not.
        assert_eq!(walked_from("6", Duration::from_millis(900)).await, "6");
        let took = started.elapsed();
        assert!(took < LOOKUP_TIMEOUT * 2, "{took:?}");
    }
}
