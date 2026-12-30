//! A settled conversation in which something waits for the person counts as
//! open: `session-manager` keeps the mark, what waits only the harness knows.
//! So the mark goes at both edges: when something begins to wait, and when a
//! conversation is settled while something does.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clients::session::REOPEN;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observed::{Delivered, delivered_event};

/// The pauses before a try that failed is made again; then it is given up. A
/// session-manager that restarts is back within them.
#[cfg(not(test))]
const AGAIN_AFTER: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(10),
    Duration::from_secs(60),
];
#[cfg(test)]
const AGAIN_AFTER: [Duration; 3] = [Duration::from_millis(10); 3];

/// `session::on-settled-changed` event (only the fields we read).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SettledChangedEvent {
    pub session_id: String,
    pub settled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SettledChangedAck {
    /// It is opened again: something in it waits for the person.
    pub reopens: bool,
}

pub async fn handle_delivered(
    deps: &Deps,
    delivered: Delivered<SettledChangedEvent>,
) -> Result<SettledChangedAck, HarnessError> {
    let reopens = delivered_event(delivered)
        .filter(|event| event.settled && deps.needs_you.holds_open(&event.session_id));
    if let Some(event) = &reopens {
        reopen(deps, &event.session_id);
    }
    Ok(SettledChangedAck {
        reopens: reopens.is_some(),
    })
}

/// Something waits for the person in the conversation. In the background:
/// nobody waits for it, and what is open already stays so.
pub(crate) fn reopen(deps: &Deps, conversation: &str) {
    let (deps, conversation) = (deps.clone(), conversation.to_string());
    tokio::spawn(async move {
        let mut failed = None;
        for again in std::iter::once(None).chain(AGAIN_AFTER.map(Some)) {
            if let Some(pause) = again {
                tokio::time::sleep(pause).await;
                // Answered meanwhile, and perhaps settled since.
                if !deps.needs_you.holds_open(&conversation) {
                    return;
                }
            }
            if deps.function_known_absent(REOPEN).await {
                continue;
            }
            match deps.session().await.reopen(&conversation).await {
                Ok(()) => return,
                Err(error) if crate::snooze::is_final(&error) => return,
                Err(error) => failed = Some(error),
            }
        }
        if let Some(error) = failed {
            tracing::warn!(session_id = %conversation, %error, "a settled conversation may still look done though something in it waits for the person");
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::side_chat::tests::{Fake, MAIN};

    async fn settled(fake: &Fake, settled: bool) -> bool {
        let event = json!({ "session_id": MAIN, "settled": settled });
        let envelope = crate::observed::envelope("session::on-settled-changed", event);
        let delivered = serde_json::from_value(envelope).unwrap();
        handle_delivered(&fake.deps, delivered)
            .await
            .unwrap()
            .reopens
    }

    async fn reopened(fake: &Fake) -> Vec<Value> {
        for _ in 0..100 {
            let calls = fake.calls_to(REOPEN);
            if !calls.is_empty() {
                return calls;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Vec::new()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_waits_holds_a_conversation_open() {
        let fake = Fake::with_conversation().await;
        assert!(!settled(&fake, true).await, "nothing waits");
        fake.deps.needs_you.wait_in_tests(MAIN);
        assert!(!settled(&fake, false).await, "it was opened");
        assert!(fake.calls_to(REOPEN).is_empty());
        assert!(settled(&fake, true).await);
        assert_eq!(reopened(&fake).await, [json!({ "session_id": MAIN })]);
    }
}
