//! Exercise the queued step, including its dependency retries.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

const CHAT: &str = "router::chat";
const GET: &str = "router::models::get";

async fn turn(deps: Deps) -> Result<TurnStepResult, HarnessError> {
    let payload =
        serde_json::from_value(json!({"session_id": "s", "turn_id": "t1", "step": 1})).unwrap();
    Box::pin(crate::functions::turn::handle(&deps, payload)).await
}

async fn budgeted_turn(deps: Deps) -> Result<TurnStepResult, HarnessError> {
    let mut record = crate::state::get_turn(&deps.iii, "s", 2_000)
        .await?
        .unwrap();
    record.options.max_transient_resumes = 0;
    record.options.max_total_tokens = Some(10_000);
    crate::budget::prepare_root(&deps, "s", &mut record.options, None, None).await?;
    crate::state::put_turn(&deps.iii, &record, 2_000).await?;
    turn(deps).await
}

fn last_budget(calls: &[(String, Value)]) -> &Value {
    let (_, data) = calls
        .iter()
        .rev()
        .find(|(f, data)| f == "state::set" && data["scope"] == "harness_budget")
        .unwrap();
    &data["value"]
}

// Prevents a slow registration from losing the turn or billing more than one answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_router_that_registers_a_second_late_answers_once() {
    let mut first = None;
    let answers = Arc::new(AtomicUsize::new(0));
    let accepted = answers.clone();
    let (result, calls, record) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        Some(text_reply(0.25)["message"].clone()),
        json!({"wait_for_chat": true}),
        move |function, _| {
            if function != CHAT {
                return false;
            }
            if first.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(1) {
                return true;
            }
            accepted.fetch_add(1, Ordering::Relaxed);
            false
        },
        |_, _| false,
        json!({"code": "function_not_found",
            "message": "Function router::chat not found in namespace default."}),
        None,
        budgeted_turn,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{record}");
    assert_eq!(answers.load(Ordering::Relaxed), 1);
    assert_eq!(record["result"], "done");
    assert_eq!(record["turn_count"], 3);
    assert_eq!(last_budget(&calls)["used_tokens"], 12);
    assert_eq!(last_budget(&calls)["reserved_tokens"], 0);
}

// Prevents an absent router from blaming the provider or exhausting a token budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_router_leaves_a_retryable_failure() {
    let (result, calls, record) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        Some(text_reply(0.25)["message"].clone()),
        json!({"wait_for_chat": true}),
        |function, _| function == CHAT,
        |_, _| false,
        json!({"code": "function_not_found", "message": "Function not found"}),
        None,
        budgeted_turn,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Failed, "{record}");
    assert_eq!(record["result_error"], "iii's model router isn't running.");
    assert_eq!(record["failure"]["retryable"], true);
    assert_eq!(record["failure"]["code"], "harness.router_unavailable");
    assert_eq!(calls.iter().filter(|(f, _)| f == CHAT).count(), 11);
    assert!(
        calls
            .iter()
            .any(|(f, data)| { ends_the_reply(f, data) && data["stop_reason"] == "error" })
    );
    assert_eq!(last_budget(&calls)["used_tokens"], 0);
    assert_eq!(last_budget(&calls)["reserved_tokens"], 0);
    assert!(!queues_a_step(&calls));
}

// Prevents replaying a chat the router took before finding a missing provider function.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_provider_function_stays_a_provider_failure() {
    let (result, calls, record) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        Some(text_reply(0.25)["message"].clone()),
        json!({"wait_for_chat": true}),
        |function, _| function == CHAT,
        |_, _| false,
        json!({"code": "function_not_found",
            "message": "Function provider::fake::stream not found in namespace default."}),
        None,
        turn,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Failed, "{record}");
    assert_eq!(
        record["result_error"],
        "The provider rejected this request."
    );
    assert_eq!(record["failure"]["retryable"], false);
    assert_eq!(record["failure"]["code"], "function_not_found");
    assert_eq!(calls.iter().filter(|(f, _)| f == CHAT).count(), 1);
}

// Prevents a price lookup from ending a turn during restart or allowing an unpriced send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cost_cap_waits_for_the_catalog_and_still_requires_pricing() {
    let mut missing = true;
    let (result, calls, record) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        None,
        json!({}),
        move |function, _| function == GET && std::mem::take(&mut missing),
        |_, _| false,
        json!({"code": "function_not_found", "message": "Function router::models::get not found"}),
        None,
        |deps| async move {
            let mut record = crate::state::get_turn(&deps.iii, "s", 2_000)
                .await?
                .unwrap();
            record.options.max_cost_usd = Some(1.0);
            record.options.budget_root_session_id = Some("s".into());
            crate::state::put_turn(&deps.iii, &record, 2_000).await?;
            turn(deps).await
        },
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Failed, "{record}");
    assert_eq!(calls.iter().filter(|(f, _)| f == GET).count(), 2);
    assert_eq!(record["failure"]["code"], "harness.budget_unavailable");
    assert!(!calls.iter().any(|(f, _)| f == CHAT));
}

// Prevents Stop from waiting for the next half-second retry or dispatching another chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_interrupts_the_wait_for_the_router() {
    let missed = Arc::new(tokio::sync::Notify::new());
    let signal = missed.clone();
    let (result, calls, record) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        Some(text_reply(0.25)["message"].clone()),
        json!({"wait_for_chat": true}),
        move |function, _| {
            if function != CHAT {
                return false;
            }
            signal.notify_one();
            true
        },
        |_, _| false,
        json!({"code": "function_not_found", "message": "Function not found"}),
        None,
        |deps| async move {
            let running = tokio::spawn(turn(deps.clone()));
            missed.notified().await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            let started = Instant::now();
            Box::pin(stop(&deps)).await;
            let result = running.await.unwrap();
            assert!(started.elapsed() < Duration::from_millis(400));
            result
        },
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Cancelled, "{record}");
    assert_eq!(record["status"], "cancelled");
    assert!(record["failure"].is_null());
    assert_eq!(calls.iter().filter(|(f, _)| f == CHAT).count(), 1);
    assert!(!queues_a_step(&calls));
}

// Prevents a router restart from spending provider retries or reporting a spurious recovery.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_router_wait_leaves_the_full_provider_retry_budget() {
    let mut missing = true;
    let (result, calls, record) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        Some(text_reply(0.25)["message"].clone()),
        json!({"wait_for_chat": true}),
        move |function, _| function == CHAT && std::mem::take(&mut missing),
        |_, _| false,
        json!({"code": "function_not_found", "message": "Function not found"}),
        None,
        turn,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{record}");
    assert_eq!(calls.iter().filter(|(f, _)| f == CHAT).count(), 2);
    assert_eq!(record["options"]["max_transient_resumes"], 3);
    assert_eq!(record["transient_resumes"], 0);
    assert_eq!(record["transient_resumes_total"], 0);
    assert_eq!(record["turn_count"], 3);
    assert!(!calls.iter().any(|(f, data)| {
        f == "session::append"
            && matches!(
                data["custom"]["custom_type"].as_str(),
                Some("recovery" | "error")
            )
    }));
}
