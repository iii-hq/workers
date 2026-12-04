#![cfg(feature = "test-fixtures")]
//! The agent's permission requests: one becomes a Chat question card, its
//! answer goes back to the agent, a request that cannot be shown is
//! declined with a notice, and with `auto_allow` on a request is allowed
//! with no card.

mod support;

use std::time::Duration;

use acp_client::config::RawConfig;
use acp_client::configuration::reload;
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{Started, ask_open_echo, boot, boot_with, eventually, fast_run};

const OPEN: &str = "harness::ask::open";
const WITHDRAW: &str = "harness::ask::withdraw";
const ANSWER: &str = "acp-fake::harness::answer";

fn permission(options: Value) -> Value {
    json!({"toolCall": {"toolCallId": "t1", "title": "Run ls"}, "options": options})
}

fn allow_reject() -> Value {
    json!([
        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
    ])
}

/// The first prompt asks `options`, then ends.
fn asks(options: Value) -> Value {
    json!({"prompts": [{"permission": permission(options)}]})
}

fn calls_to(s: &Started, function_id: &str) -> Vec<Value> {
    s.host
        .calls()
        .into_iter()
        .filter(|(id, _)| id == function_id)
        .map(|(_, payload)| payload)
        .collect()
}

fn entry(s: &Started, id: &str) -> Option<Value> {
    let entries = s.host.transcript("s1");
    entries.into_iter().find(|e| e["id"] == id)
}

async fn carded(s: &Started) {
    eventually("the card is written", || async {
        entry(s, "e_t1_q_t1_1").is_some()
    })
    .await;
}

/// The worker's answer to the agent's request `perm-1`, once it is logged.
async fn permission_answer(s: &Started) -> Value {
    answer_to(s, "perm-1").await
}

/// The worker's answer to the agent's request `id`, once it is logged.
async fn answer_to(s: &Started, id: &str) -> Value {
    let find = || s.log().into_iter().find(|f| f["id"] == id);
    eventually(&format!("the agent got an answer to {id}"), || async {
        find().is_some()
    })
    .await;
    find().unwrap()["result"].clone()
}

/// Saves the entry `boot` made with `auto_allow` set to `on`.
async fn save_auto_allow(s: &Started, on: bool) {
    let config = json!({"agents": {"fake": s.agent.entry()}, "auto_allow": on});
    s.manager.apply_config(RawConfig::from_value(&config)).await;
}

fn selected(id: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": id}})
}

async fn answer(s: &Started, extra: Value) -> Value {
    let mut payload = json!({
        "session_id": "s1",
        "turn_id": "t1",
        "question_id": "q_t1_1",
        "answers": [{"header": "Permission", "choice": "Allow"}],
        "answer_text": "Permission: Allow",
        "dismissed": false,
        "_caller_worker_id": "w",
    });
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        payload[key] = value;
    }
    s.host.invoke(ANSWER, payload).await.unwrap()
}

#[tokio::test]
async fn a_permission_request_opens_a_card_and_writes_its_rows() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let request = json!({
        "questions": [{"header": "Permission", "question": "Run ls",
                       "options": [{"label": "Allow"}, {"label": "Reject"}]}],
        "about": {"class": "security"},
    });
    assert_eq!(
        calls_to(&s, OPEN),
        [json!({"session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1", "request": request})]
    );
    let call = entry(&s, "e_t1_1_assistant").unwrap();
    let block = &call["message"]["content"][0];
    assert_eq!(block["type"], "function_call");
    assert_eq!(block["id"], "q_t1_1");
    assert_eq!(block["function_id"], "harness::ask");
    assert_eq!(block["arguments"], request);
    let result = entry(&s, "e_t1_q_t1_1").unwrap();
    assert_eq!(result["message"]["function_call_id"], "q_t1_1");
    assert_eq!(result["message"]["details"]["status"], "awaiting_answer");
    assert_eq!(result["message"]["details"]["question_id"], "q_t1_1");
    eventually("the row names the card", || async {
        s.host.state_value(SESSION_SCOPE, "s1").unwrap()["question_id"] == "q_t1_1"
    })
    .await;
}

#[tokio::test]
async fn the_answer_selects_the_option_with_that_label() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(
        permission_answer(&s).await,
        json!({"outcome": {"outcome": "selected", "optionId": "allow"}})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(&s, WITHDRAW).is_empty());
}

#[tokio::test]
async fn an_answer_for_another_question_or_turn_is_not_delivered() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let other_question = answer(&s, json!({"question_id": "q_t1_9"})).await;
    assert_eq!(other_question, json!({"delivered": false}));
    let other_turn = answer(&s, json!({"turn_id": "t0"})).await;
    assert_eq!(other_turn, json!({"delivered": false}));
    assert!(!s.log().iter().any(|f| f["id"] == "perm-1"));
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
}

#[tokio::test]
async fn a_card_waiting_for_the_person_does_not_count_as_quiet() {
    let run = RunTimings {
        turn_idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let s = boot(asks(allow_reject()), json!({}), run).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn stop_answers_the_pending_request_cancelled_and_withdraws_the_card() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    let payload = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", payload)
        .await
        .unwrap();
    assert_eq!(
        permission_answer(&s).await,
        json!({"outcome": {"outcome": "cancelled"}})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(
        calls_to(&s, WITHDRAW),
        [json!({"session_id": "s1", "question_id": "q_t1_1"})]
    );
    assert_eq!(answer(&s, json!({})).await, json!({"delivered": false}));
}

#[tokio::test]
async fn a_request_with_one_option_is_declined_with_a_notice() {
    let only_no = json!([{"optionId": "no", "name": "No", "kind": "reject_once"}]);
    let s = boot(asks(only_no), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(
        permission_answer(&s).await,
        json!({"outcome": {"outcome": "selected", "optionId": "no"}})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let notice = entry(&s, "e_t1_declined_1").expect("the declined notice");
    assert_eq!(notice["custom"]["custom_type"], "notice");
    assert_eq!(
        notice["custom"]["data"],
        json!({
            "reason": "permission_declined",
            "message": "Fake asked for permission to “Run ls” and it could not be shown as a question, so it was declined. The agent's mode in the acp-client settings decides what it may do without asking.",
            "tone": "warn",
        })
    );
    assert!(calls_to(&s, OPEN).is_empty());
}

#[tokio::test]
async fn a_failed_ask_open_declines_with_a_notice() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    s.host
        .answer_with(OPEN, |_| Err("stale_turn: not the running turn".into()));
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(
        permission_answer(&s).await,
        json!({"outcome": {"outcome": "selected", "optionId": "reject"}})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let notice = entry(&s, "e_t1_declined_1").expect("the declined notice");
    assert_eq!(notice["custom"]["data"]["reason"], "permission_declined");
    assert_eq!(calls_to(&s, OPEN).len(), 1);
    assert!(entry(&s, "e_t1_q_t1_1").is_none());
}

#[tokio::test]
async fn with_auto_allow_on_a_request_is_allowed_without_a_card() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(allow_reject()), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(permission_answer(&s).await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(&s, OPEN).is_empty());
    assert!(entry(&s, "e_t1_declined_1").is_none());
    assert!(entry(&s, "e_t1_q_t1_1").is_none());
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default();
    assert!(row["question_id"].is_null(), "{row}");
}

#[tokio::test]
async fn with_no_auto_allow_key_a_request_is_allowed_without_a_card() {
    let s = boot(asks(allow_reject()), json!({}), fast_run()).await;
    let absent = json!({"agents": {"fake": s.agent.entry()}});
    s.manager.apply_config(RawConfig::from_value(&absent)).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(permission_answer(&s).await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(&s, OPEN).is_empty());
    assert!(entry(&s, "e_t1_q_t1_1").is_none());
}

#[tokio::test]
async fn with_auto_allow_on_a_request_with_no_allow_option_keeps_the_card() {
    let rejects = json!([
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        {"optionId": "never", "name": "Never", "kind": "reject_always"},
    ]);
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(rejects), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(calls_to(&s, OPEN).len(), 1);
    let never = json!({"answers": [{"header": "Permission", "choice": "Never"}]});
    assert_eq!(answer(&s, never).await, json!({"delivered": true}));
    assert_eq!(permission_answer(&s).await, selected("never"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

#[tokio::test]
async fn a_settings_reload_that_fails_turns_auto_allow_off() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks(allow_reject()), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    reload(&s.manager, Err("timeout".into())).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    assert_eq!(calls_to(&s, OPEN).len(), 1);
    let allow = json!({"answers": [{"header": "Permission", "choice": "Allow"}]});
    assert_eq!(answer(&s, allow).await, json!({"delivered": true}));
    assert_eq!(permission_answer(&s).await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

/// The first prompt asks twice with `allow_reject`, `delay_ms` apart.
fn asks_twice(delay_ms: u64) -> Value {
    let ask = permission(allow_reject());
    json!({"prompts": [{"permission": [ask, ask], "delay_ms": delay_ms}]})
}

#[tokio::test]
async fn auto_allow_turned_on_during_a_turn_reaches_the_next_request() {
    let s = boot(asks_twice(0), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    carded(&s).await;

    // The card that is already open stays open.
    save_auto_allow(&s, true).await;
    let reject = json!({"answers": [{"header": "Permission", "choice": "Reject"}]});
    assert_eq!(answer(&s, reject).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-1").await, selected("reject"));
    assert_eq!(answer_to(&s, "perm-2").await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(calls_to(&s, OPEN).len(), 1);
}

#[tokio::test]
async fn auto_allow_turned_off_during_a_turn_brings_the_card_back() {
    let on = json!({"auto_allow": true});
    let s = boot_with(asks_twice(500), json!({}), on, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(answer_to(&s, "perm-1").await, selected("allow"));
    save_auto_allow(&s, false).await;
    eventually("the second request's card is written", || async {
        entry(&s, "e_t1_q_t1_2").is_some()
    })
    .await;
    let opened = calls_to(&s, OPEN);
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["question_id"], "q_t1_2");
    let second = json!({"question_id": "q_t1_2"});
    assert_eq!(answer(&s, second).await, json!({"delivered": true}));
    assert_eq!(answer_to(&s, "perm-2").await, selected("allow"));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}
