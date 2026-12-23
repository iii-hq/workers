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

/// This machine, as iii cloud names it.
const MACHINE: &str = "0b6c2a9e-4f1d-4e8a-a3c5-7d9e1f2b4c6a";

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
    gate.register_function(
        "approval::on-answered",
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
    // What each answer said it was for.
    let answers: Arc<Mutex<Vec<Value>>> = Arc::default();
    let (list, gate2, asked) = (held.clone(), gate.clone(), answers.clone());
    gate.register_function(
        "approval::resolve",
        RegisterFunction::new_async(move |input: Value| {
            let (list, gate) = (list.clone(), gate2.clone());
            asked.lock().unwrap().push(input["pending_at"].clone());
            async move {
                let call = input["function_call_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let record = {
                    let mut held = list.lock().unwrap();
                    let at = held.iter().position(|r| {
                        r["function_call_id"] == call.as_str()
                            && (input["pending_at"].is_null()
                                || r["pending_at"].is_null()
                                || r["pending_at"] == input["pending_at"])
                    });
                    at.map(|at| held.remove(at))
                };
                let resolved = record.is_some();
                if let Some(mut record) = record {
                    // As the gate does: what the person said, then the hold's end.
                    let said = json!({
                        "session_id": record["session_id"], "function_call_id": call,
                        "pending_at": record["pending_at"], "decision": input["decision"],
                        "answered_at": now_ms(),
                    });
                    let _ = call_for(&gate, "approval::on-answered", said, 5_000).await;
                    record["resolved_at"] = json!(now_ms());
                    let _ = call_for(&gate, "approval::on-pending-resolved", record, 5_000).await;
                }
                Ok::<_, iii_sdk::Error>(json!({ "resolved": resolved }))
            }
        }),
    );

    router.script("a", vec![Reply::text("done").into()]);
    let project = ok(
        &caller,
        "harness::projects::create",
        json!({ "name": "Shop", "color": "blue", "folders": [stack.root.join("data/work")] }),
    )
    .await["project"]["id"]
        .as_str()
        .expect("the project's id")
        .to_owned();
    send(&caller, "session-w2", "a", Some(&project), &[]).await;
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

    // D-73: the item says what the call does. Held again for something else, under the same ids,
    // it is another item: an answer to the first reaches nothing.
    // The gate holds the call, in place of what it held before; `hold` tells the machine too.
    let held_as = |words: &str| {
        let record = json!({
            "session_id": "session-w2", "function_call_id": "call-again",
            "function_id": "shell::fs::rm", "approved": false,
            "pending_at": now_ms(), "words": words, "words_cut": false,
        });
        *held.lock().unwrap() = vec![record.clone()];
        record
    };
    let hold = async |words: &str| {
        let record = held_as(words);
        call(&gate, "approval::on-pending-created", record)
            .await
            .unwrap();
        let open = async || {
            let open = json!({ "state": "open" });
            ok(&caller, "control-plane::attention::list", open).await["items"].take()
        };
        let alone = until(20, || async {
            let items = open().await;
            let item = &items[0];
            (items[1].is_null() && item["call"]["words"] == words).then(|| item.clone())
        })
        .await;
        match alone {
            Some(item) => item,
            None => panic!("not the held call, with its line, alone: {}", open().await),
        }
    };
    // Since when the call of an item waits: its id says it.
    let since = |item: &Value| -> Value {
        let (_, at) = item["id"].as_str().unwrap().rsplit_once('@').unwrap();
        json!(at.parse::<i64>().unwrap())
    };
    let first = hold("Delete loja-api/dist").await;
    let second = hold("Delete /etc, which needs access to /etc").await;
    assert_ne!(first["id"], second["id"]);
    let approve = |item: &Value| {
        call(
            &caller,
            "control-plane::attention::respond",
            json!({ "item_id": item["id"], "action_id": "approve" }),
        )
    };
    let late = approve(&first).await;
    assert_ne!(
        late.as_ref().map(|answer| answer["status"].clone()).ok(),
        Some(json!("completed")),
        "{late:?}"
    );
    let stays = |held: &Mutex<Vec<Value>>| held.lock().unwrap().len();
    assert_eq!(stays(&held), 1, "the second hold still waits");
    assert_eq!(approve(&second).await.unwrap()["status"], "completed");
    assert_eq!(stays(&held), 0);
    assert_eq!(answers.lock().unwrap().last(), Some(&since(&second)));

    // The same from iii cloud, where the person reads it and answers later. The call was allowed,
    // and asks for something else as it runs: it shows again at once.
    let cloud = connect(&stack.url, "iii-cloud").await;
    cloud.register_function(
        "iii-cloud::machine::status",
        RegisterFunction::new(|_: Value| {
            Ok::<_, iii_sdk::Error>(json!({ "state": "linked", "machine_id": MACHINE }))
        }),
    );
    until(30, || async {
        let set = json!({ "sharing": true, "remote_commands": "respond", "history_sync": true,
                          "projects": { (project.as_str()): true } });
        call(&caller, "control-plane::federation::set", set)
            .await
            .ok()
    })
    .await
    .expect("the project is shared");
    let respond = |item: &Value| {
        let now = now_ms();
        let command = json!({
            "id": format!("cmd-{}", uuid::Uuid::new_v4()), "machine_id": MACHINE,
            "kind": "attention.respond",
            "payload": { "item_id": item["id"], "action_id": "approve" },
            "issued_by": { "platform": "web" }, "issued_at": now, "expires_at": now + 60_000,
        });
        ok(
            &cloud,
            "control-plane::remote::execute",
            json!({ "command": command }),
        )
    };
    let read = hold("Delete loja-api/dist").await;
    // The gate holds the call for something else, and the machine was not told yet: only the
    // hold that was read, sent with the answer, keeps it from being approved.
    let access = "Delete /etc, which needs access to /etc";
    held_as(access);
    let late = respond(&read).await;
    assert_eq!(
        answers.lock().unwrap().last(),
        Some(&since(&read)),
        "{late}"
    );
    assert_eq!(
        (&late["status"], &late["reason"]),
        (&json!("refused"), &json!("item_closed"))
    );
    assert_eq!(stays(&held), 1, "nothing was approved");
    // Told by now: the item that was read is closed, and the new one is another.
    let now_held = hold(access).await;
    let later = respond(&read).await;
    assert_eq!(
        (&later["status"], &later["reason"]),
        (&json!("refused"), &json!("item_closed"))
    );
    assert_eq!(stays(&held), 1);
    let done = respond(&now_held).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(answers.lock().unwrap().last(), Some(&since(&now_held)));
    assert_eq!(stays(&held), 0);

    // The history has every answer since the project is shared, once, with where it came from: the one above, and
    // one given in the Chat, which asks the gate and never the control plane.
    let told = async || {
        let from = json!({ "after_seq": 0 });
        let history = ok(&caller, "control-plane::federation::history", from).await;
        assert!(!history.to_string().contains("loja-api"), "{history}");
        let entries = history["entries"].as_array().unwrap().iter();
        entries
            .filter(|e| e["type"] == "command")
            .map(|e| {
                let word = |key: &str| e["command"][key].as_str().unwrap().to_owned();
                format!("{} {} {}", word("action"), word("origin"), word("status"))
            })
            .collect::<Vec<_>>()
    };
    // The events of a hold are not in order: the end of the last one is heard before the next begins.
    until(20, || async {
        let index = ok(&caller, "harness::needs-you::list", json!({})).await;
        index["items"].as_array().unwrap().is_empty().then_some(())
    })
    .await
    .expect("the machine hears that the last hold ended");
    let in_chat = hold("Delete loja-api/dist").await;
    let refuse = json!({
        "session_id": "session-w2", "function_call_id": "call-again", "decision": "deny",
        "pending_at": since(&in_chat),
    });
    assert_eq!(
        ok(&caller, "approval::resolve", refuse).await["resolved"],
        true
    );
    let all = ["approve cloud completed", "deny local completed"];
    until(20, || async {
        (told().await.len() >= all.len()).then_some(())
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(told().await, all);
}
