#![cfg(feature = "test-fixtures")]
//! What a turn used: in its completed report and on its last message.

mod support;

use std::time::Duration;

use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{Started, boot, eventually, fast_run};

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

/// The session's cost so far.
fn cost(amount: f64) -> Value {
    json!({"sessionUpdate": "usage_update", "used": 10, "size": 1000,
        "cost": {"amount": amount, "currency": "USD"}})
}

fn call() -> Value {
    json!({"sessionUpdate": "token_usage", "model": "m-1", "usage": {
        "totalTokens": 50, "inputTokens": 40, "cachedReadTokens": 30, "outputTokens": 10}})
}

async fn usage_of(s: &Started, turn: &str) -> Value {
    s.turn("s1", turn, json!({})).await.unwrap();
    let report = s.completed("s1", turn).await;
    assert_eq!(report["status"], "completed");
    report["usage"].clone()
}

/// The `usage` the messages of `turn` were closed with.
fn on_messages(s: &Started, turn: &str) -> Vec<Value> {
    let of_turn = format!("e_{turn}_");
    s.host
        .calls()
        .into_iter()
        .filter(|(id, p)| {
            id == "session::update-message" && p["entry_id"].as_str().unwrap().starts_with(&of_turn)
        })
        .filter_map(|(_, p)| p.get("usage").cloned())
        .collect()
}

#[tokio::test]
async fn a_turn_reports_its_calls_and_what_the_cost_grew_by() {
    let script = json!({"prompts": [
        {"updates": [msg("one"), call(), call(), cost(0.25), cost(0.5)]},
        {"updates": [msg("two"), cost(0.75)]},
        {"updates": [msg("three")]},
    ]});
    let s = boot(script, json!({}), fast_run()).await;

    let counters = json!({"input": 20, "output": 20, "cache_read": 60, "cost_usd": 0.5});
    let mut reported = counters.clone();
    reported["model"] = json!("m-1");
    assert_eq!(usage_of(&s, "t1").await, reported);
    assert_eq!(on_messages(&s, "t1"), [counters]);
    assert_eq!(
        usage_of(&s, "t2").await,
        json!({"model": "fake-smart", "cost_usd": 0.25})
    );
    assert_eq!(usage_of(&s, "t3").await, json!({"model": "fake-smart"}));
    assert_eq!(on_messages(&s, "t3"), Vec::<Value>::new());
}

#[tokio::test]
async fn a_session_opened_again_goes_on_from_the_cost_it_had() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let script = json!({"prompts": [{"updates": [msg("one"), cost(2.0)]}]});
    let s = boot(script, json!({}), run).await;
    assert_eq!(
        usage_of(&s, "t1").await,
        json!({"model": "fake-smart", "cost_usd": 2.0})
    );
    let row = || s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    eventually("the row keeps the total", || async {
        row()["cost_total"] == 2.0
    })
    .await;
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;

    // The next process says the whole session's cost again.
    s.agent.rewrite(json!({
        "before": {"session/resume": [cost(2.0)]},
        "prompts": [{"updates": [msg("two"), cost(2.5)]}],
    }));
    assert_eq!(usage_of(&s, "t2").await["cost_usd"], 0.5);
}

#[tokio::test]
async fn a_prompts_total_at_its_end_is_read() {
    let end = json!({"stopReason": "end_turn",
        "usage": {"totalTokens": 50, "inputTokens": 10, "cachedReadTokens": 30, "outputTokens": 10},
        "_meta": {"quota": {"model_usage": [{"model": "gpt-5.5"}]}}});
    let script = json!({"answers": {"session/prompt": {"result": end}}});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(
        usage_of(&s, "t1").await,
        json!({"model": "gpt-5.5", "input": 10, "output": 10, "cache_read": 30})
    );
}
