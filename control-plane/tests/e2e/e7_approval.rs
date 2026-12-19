//! W-2: an approval answered through `control-plane::attention::respond` ends
//! `resolved` in `control-plane::attention::list`.
//!
//! The approval-gate is a fake worker here (its four functions); the engine,
//! the harness, session-manager and the control plane are the branch's.

use std::sync::{Arc, Mutex};

use iii_sdk::RegisterFunction;
use serde_json::{Value, json};

use crate::support::router::Reply;
use crate::support::*;

#[tokio::test(flavor = "multi_thread")]
async fn an_answered_approval_ends_resolved() {
    let Some(mut stack) = Stack::start("e7", Parts::all()).await else {
        return;
    };
    let router_client = connect(&stack.url, "e2e-router").await;
    let router = router::Router::start(&router_client);
    let caller = stack.start_control_plane().await;
    let gate = connect(&stack.url, "approval-gate").await;

    let held: Arc<Mutex<Vec<Value>>> = Arc::default();
    gate.register_function(
        "approval::on-pending-created",
        RegisterFunction::new_async(|input: Value| async move { Ok::<_, iii_sdk::Error>(input) }),
    );
    gate.register_function(
        "approval::on-pending-resolved",
        RegisterFunction::new_async(|input: Value| async move { Ok::<_, iii_sdk::Error>(input) }),
    );
    let list = held.clone();
    gate.register_function(
        "approval::list-pending",
        RegisterFunction::new_async(move |_: Value| {
            let list = list.clone();
            async move { Ok::<_, iii_sdk::Error>(json!({ "pending": *list.lock().unwrap() })) }
        }),
    );
    let (list, gate2) = (held.clone(), gate.clone());
    gate.register_function(
        "approval::resolve",
        RegisterFunction::new_async(move |input: Value| {
            let (list, gate) = (list.clone(), gate2.clone());
            async move {
                let call = input["function_call_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let record = {
                    let mut held = list.lock().unwrap();
                    let at = held
                        .iter()
                        .position(|r| r["function_call_id"] == call.as_str());
                    at.map(|at| held.remove(at))
                };
                if let Some(record) = record {
                    let _ = call_for(&gate, "approval::on-pending-resolved", record, 5_000).await;
                }
                Ok::<_, iii_sdk::Error>(json!({ "ok": true }))
            }
        }),
    );

    router.script("a", vec![Reply::text("done").into()]);
    send(&caller, "session-w2", "a", None, &[]).await;
    wait_turn_done(&caller, "session-w2", 60).await;

    for n in 0..5 {
        let record = json!({
            "session_id": "session-w2", "function_call_id": format!("call-{n}"),
            "function_id": "shell::exec_bg", "approved": false,
        });
        held.lock().unwrap().push(record.clone());
        call(&gate, "approval::on-pending-created", record)
            .await
            .unwrap();
    }
    let open = until(30, || async {
        let got = call(
            &caller,
            "control-plane::attention::list",
            json!({ "state": "open" }),
        )
        .await
        .ok()?;
        (got["items"].as_array().map(Vec::len) == Some(5)).then_some(got)
    })
    .await
    .expect("five open approvals");
    for item in open["items"].as_array().unwrap() {
        let answered = call(
            &caller,
            "control-plane::attention::respond",
            json!({ "item_id": item["id"], "action_id": "approve" }),
        )
        .await;
        assert_eq!(answered.expect("the respond")["status"], "completed");
    }
    // Resolved by the harness's clear events, however the control plane
    // receives them (they are delivered concurrently).
    let left = until(20, || async {
        let got = call(
            &caller,
            "control-plane::attention::list",
            json!({ "state": "open" }),
        )
        .await
        .ok()?;
        (got["items"].as_array().map(Vec::len) == Some(0)).then_some(got)
    })
    .await;
    let still = call(
        &caller,
        "control-plane::attention::list",
        json!({ "state": "open" }),
    )
    .await;
    assert!(left.is_some(), "still open: {still:?}");
}
