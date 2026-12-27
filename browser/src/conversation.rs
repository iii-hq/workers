//! Which chat a tab was opened from (`iii_calling_chat` has the order of the
//! three places it is read from).
//!
//! This decides only what a tab strip SHOWS first. It is not a permission:
//! the input is whatever the caller wrote, every caller can use every tab, and
//! no function may be allowed or refused because of it.

use iii_calling_chat::{Call, SESSION_STAMP, calling_chat};

/// The session the current call comes from, if any. Read it in the handler task:
/// a spawned task has no invocation.
///
/// A sub-agent's tab is the sub-agent's, a side chat's the side chat's. The
/// page looks up which chat they are part of and shows the tab there too
/// (`ui/src/lib/chat-paths.ts`), so nothing has to be looked up to open a tab.
pub fn of_call(input: Option<&str>) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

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
}
