//! Browser telemetry settings for the console SPA.
//!
//! The browser has no process environment, so `GET /runtime` carries what
//! posthog-js needs: whether it may run at all, and which PostHog person its
//! events belong to. The engine decides: `iii-telemetry::settings` returns
//! the result of its own opt-out check, which also sees the engine config
//! (`enabled: false` on the telemetry worker), and the engine's `device_id`,
//! key and host, so console events join the same person as the engine and
//! harness events.
//!
//! Without an answer (no engine, a timeout, an engine without the function,
//! which every engine this worker supports has) the console does not report:
//! it never turns on where the engine did not say so.

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

const SETTINGS_FN: &str = "iii-telemetry::settings";
const SETTINGS_TIMEOUT_MS: u64 = 2000;

/// The `telemetry` object of `GET /runtime`: the engine's answer, or off.
pub async fn runtime(iii: Option<&IIIClient>) -> Value {
    let Some(iii) = iii else {
        return off();
    };
    let answer = iii
        .call(
            CallRequest {
                function_id: SETTINGS_FN.to_string(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(SETTINGS_TIMEOUT_MS),
            }
            .namespace("default"),
        )
        .await;
    answer.map_or_else(|_| off(), |answer| from_engine(&answer))
}

fn off() -> Value {
    json!({ "enabled": false })
}

/// The engine's answer when it says `enabled: true`, else off. Only the
/// fields the browser needs are passed on.
fn from_engine(answer: &Value) -> Value {
    match answer.get("enabled").and_then(Value::as_bool) {
        Some(true) => json!({
            "enabled": true,
            "distinct_id": answer["distinct_id"],
            "api_key": answer["api_key"],
            "host": answer["host"],
        }),
        _ => off(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_answer_wins_when_it_says_off() {
        assert_eq!(from_engine(&json!({ "enabled": false })), off());
    }

    #[test]
    fn the_engine_answer_wins_when_it_says_on() {
        let value = from_engine(&json!({
            "enabled": true,
            "distinct_id": "dev-1",
            "api_key": "phc_engine",
            "host": "https://eu.i.posthog.com",
            "extra": "dropped",
        }));
        assert_eq!(
            value,
            json!({
                "enabled": true,
                "distinct_id": "dev-1",
                "api_key": "phc_engine",
                "host": "https://eu.i.posthog.com",
            })
        );
    }

    #[test]
    fn an_answer_without_a_boolean_enabled_is_off() {
        for answer in [json!({}), json!(null), json!({ "enabled": "yes" })] {
            assert_eq!(from_engine(&answer), off(), "{answer}");
        }
    }

    #[tokio::test]
    async fn no_engine_is_off() {
        assert_eq!(runtime(None).await, off());
    }

    // The case the fail-closed rule is about: a client whose call fails (here nothing listens, so it never
    // connects) must not turn telemetry on from the ade's own environment.
    #[tokio::test]
    async fn a_call_that_fails_is_off() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let iii = iii_sdk::register_worker(
            &format!("ws://127.0.0.1:{port}"),
            iii_sdk::InitOptions::default(),
        );
        assert_eq!(runtime(Some(&iii)).await, off());
    }
}
