//! A person's yes to a call that costs money, as the approval gate has it: it
//! leaves a receipt when one of the connections its settings name allowed
//! exactly this call. The caller's own word is worth nothing.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::screen::{self, Connections};

const CONSUME_FN: &str = "approval::receipt::consume";
const TIMEOUT: Duration = Duration::from_secs(5);

/// Asks the gate. `None` when it doesn't answer, or knows no receipts.
pub type Receipts = Arc<dyn Fn(Value) -> BoxFuture<'static, Option<Value>> + Send + Sync>;

pub fn from_gate(iii: Arc<IIIClient>) -> Receipts {
    Arc::new(move |payload| {
        let iii = iii.clone();
        Box::pin(async move {
            let request = CallRequest {
                function_id: CONSUME_FN.to_string(),
                payload,
                action: None,
                timeout_ms: Some(TIMEOUT.as_millis() as u64),
            };
            let answer = iii.call(request).await;
            answer
                .inspect_err(|error| tracing::warn!(%error, "no receipt for a paid device"))
                .ok()
        })
    })
}

/// Take the receipt for this call: which screen said yes to it, or why it isn't
/// one a person said yes to. `arguments` are those the function got, whole.
pub async fn take(
    receipts: &Receipts,
    connections: &Connections,
    session: &str,
    function: &str,
    arguments: &Value,
) -> Result<String, String> {
    let asked = json!({
        "session_id": session, "function_id": function, "arguments": arguments
    });
    let no = |why: &str| {
        Err(format!(
            "{why}. Nothing was started. Ask the person to open it on the Devices page"
        ))
    };
    let Some(answer) = receipts(asked).await else {
        return no("the approval gate can't say whether a person allowed this");
    };
    if answer["approved"] == true {
        // `iii call` in an agent's own shell can say yes there, too. Whoever
        // pressed a moment ago is still there.
        let by = answer["decided_by"].as_str().unwrap_or_default();
        return match screen::check(connections, by, None).await {
            Ok(()) => Ok(by.to_string()),
            Err(why) => no(&format!("the yes to this doesn't count: {why}")),
        };
    }
    no(match answer["refused"].as_str() {
        Some("decider_not_named") => {
            "the approval gate's `deciders` don't name the console, so its yes proves nothing; add \
             `browser:` there"
        }
        Some("arguments_changed") => "the person allowed something else than this",
        _ => "the approval gate has no yes of a person to exactly this call",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_receipt_from_a_screen_is_a_yes() {
        let said = async |answer: Option<Value>| {
            let receipts: Receipts = Arc::new(move |asked| {
                assert_eq!(asked["session_id"], "s1");
                assert_eq!(asked["function_id"], "devices::open-paid");
                assert_eq!(asked["arguments"], json!({ "cost": "$3.00" }));
                let answer = answer.clone();
                Box::pin(async move { answer })
            });
            let arguments = json!({ "cost": "$3.00" });
            let connections: Connections = Arc::new(|name| {
                let own = "devices::on-list::console-5f2e9a10";
                let function = if name == "browser:0a1b2c3d" {
                    own
                } else {
                    "engine::queue::enqueue"
                };
                let info = json!({
                    "worker": { "id": "w1", "function_count": 1 },
                    "functions": [{ "function_id": function }]
                });
                Box::pin(async move { Some(info) })
            });
            take(
                &receipts,
                &connections,
                "s1",
                "devices::open-paid",
                &arguments,
            )
            .await
        };
        let by = |name: &str| Some(json!({ "approved": true, "decided_by": name }));
        let no = |why: &str| Some(json!({ "approved": false, "refused": why }));
        assert!(said(by("browser:0a1b2c3d")).await.is_ok());
        for (answer, why) in [
            (by("iii-cli:call"), "person's screens"),
            (by("browser:99999999"), "others can call"),
            (by(""), "person's screens"),
            (Some(json!({ "approved": "true" })), "has no yes"),
            (no("decider_not_named"), "`deciders`"),
            (no("arguments_changed"), "something else"),
            (no("no_allow"), "has no yes"),
            (no("used"), "has no yes"),
            (None, "can't say"),
        ] {
            let refused = said(answer).await.unwrap_err();
            assert!(refused.contains(why), "{refused}");
            assert!(refused.contains("Nothing was started"), "{refused}");
        }
    }
}
