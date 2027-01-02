//! A batch of collected events that is tried again, over the mock of
//! `ext_turn_tests.rs`: `s1` runs in another harness, `sub_1` notifies it.
use super::*;
use crate::functions::ext_turn::tests::{Stack, foreign_session, report_req, start};

/// `sub_1` with its first batch on the way, tried once already.
async fn sending(stack: &Stack, lifecycle: Value) -> Binding {
    let binding: Binding = serde_json::from_value(json!({
        "id": "sub_1", "created_at": 0, "owner": { "session_id": "s1" },
        "source": { "function_id": "state::on-changed" }, "lifecycle": lifecycle,
        "target": { "function_id": crate::functions::SEND_ID },
        "dedup_key": { "collect": true },
        "brake": { "batches": 1, "sending":
            { "number": 1, "events": ["{\"n\":1}"], "count": 1, "attempts": 1 } },
    }))
    .unwrap();
    crate::state::cas_binding(&stack.deps.iii, None, &binding, 1000)
        .await
        .unwrap();
    binding
}

async fn stack() -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack
}

async fn a_turn_ran(stack: &Stack) {
    let turn = start(stack, "hello").await;
    let report = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" });
    crate::functions::ext_turn::report(&stack.deps, report_req(report))
        .await
        .unwrap();
}

/// The first try wrote the notification at `written_at`.
fn written(stack: &Stack, binding: &Binding, written_at: i64) {
    let number = binding.brake.as_ref().unwrap().sending.as_ref().unwrap();
    let entry = json!({
        "entry_id": fire_entry_id("sub_1", number.ordinal()),
        "message": { "role": "user", "content": [], "timestamp": written_at },
    });
    let mut data = stack.data.lock().unwrap();
    data.messages.entry("s1".into()).or_default().push(entry);
}

fn turns(stack: &Stack) -> usize {
    stack.calls("acp-fake::harness::turn").len()
}

/// Prevents: events that stand in the session and that no turn ever reads,
/// because the send broke off after it wrote them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_try_that_wrote_but_started_no_turn_is_no_delivery() {
    for (written_after_the_turn, more) in [(true, 1), (false, 0)] {
        let stack = stack().await;
        a_turn_ran(&stack).await;
        let binding = sending(&stack, json!({})).await;
        let written_at = match written_after_the_turn {
            true => AgentMessage::now_ms() + 1,
            false => 1,
        };
        written(&stack, &binding, written_at);
        let before = turns(&stack);
        try_release(&stack.deps, "sub_1").await.unwrap();
        assert_eq!(turns(&stack), before + more, "{written_after_the_turn}");
        let stored = stack.deps.bindings().await.get("sub_1").await.unwrap();
        let stored = stored.unwrap();
        assert_eq!(stored.fires, 1);
        assert!(stored.brake.unwrap().sending.is_none());
    }
}

/// Prevents: a batch that arrived and was not counted, so that the observer
/// delivers more often than it may.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_counts_once_and_the_last_one_ends_the_observer() {
    let stack = stack().await;
    let binding = sending(&stack, json!({ "max_fires": 2 })).await;
    let store = stack.deps.bindings().await;
    let limits = limits(&stack.deps).await;
    let (last, counted) = store
        .batch_arrived(&binding, 1, 5, limits)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((last, counted.fires), (false, 1));
    // The same one again: its answer was lost.
    let (_, again) = store
        .batch_arrived(&counted, 1, 6, limits)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.fires, 1);
    let mut second = again.clone();
    let brake = second.brake.as_mut().unwrap();
    brake.sending = binding.brake.unwrap().sending;
    crate::state::cas_binding(&stack.deps.iii, Some(&again), &second, 1000)
        .await
        .unwrap();
    let (last, counted) = store
        .batch_arrived(&second, 1, 7, limits)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((last, counted.fires), (true, 2));
}

/// Prevents: the words of another session in the record of a batch, when the
/// right to read it is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_leaves_the_words_out_of_the_record_too() {
    for (gate, says) in [("allow", true), ("needs_approval", false)] {
        let stack = Stack::new().await;
        let stack = stack.with_registry(&["approval::evaluate"]).await;
        // One that iii runs: the turn an end starts asks first, and no other
        // harness would hold it to that.
        let mut turn = crate::types::turn::tests::record();
        turn.session_id = "s1".into();
        turn.status = crate::types::turn::TurnStatus::Completed;
        turn.options.functions = crate::config::WorkerConfig::default().default_functions;
        crate::state::put_turn(&stack.deps.iii, &turn, 1000)
            .await
            .unwrap();
        let gate = [("harness::status".to_string(), gate)].into();
        stack.data.lock().unwrap().gate = Some(gate);
        let mut binding = sending(&stack, json!({})).await;
        let known = binding.clone();
        binding.capability = crate::config::WorkerConfig::default().default_functions;
        binding.source = Some(crate::bindings::SourceSpec {
            function_id: crate::finished::ON_SESSION_FINISHED_FN.into(),
            namespace: None,
            args: Some(json!({ "session_id": "s_other" })),
            filters: None,
        });
        let sending = binding.brake.as_mut().unwrap().sending.as_mut().unwrap();
        let end = json!({ "session_id": "s_other", "outcome": "finished", "result": "a word" });
        sending.events = vec![end.to_string()];
        crate::state::cas_binding(&stack.deps.iii, Some(&known), &binding, 1000)
            .await
            .unwrap();
        try_release(&stack.deps, "sub_1").await.unwrap();
        let entries = stack.appended("s1");
        assert!(
            entries.len() >= 2,
            "a notification and its record: {entries:?}"
        );
        for entry in entries {
            assert_eq!(entry.to_string().contains("a word"), says, "{entry}");
        }
    }
}

/// Prevents: one notification more than `max_fires`, when another event came
/// while the last one was on its way. A batch on its way still arrives.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_the_last_fire_nothing_collected_goes_out() {
    for (on_its_way, more) in [(false, 0), (true, 1)] {
        let stack = stack().await;
        a_turn_ran(&stack).await;
        let first = sending(&stack, json!({ "max_fires": 1 })).await;
        let mut spent = first.clone();
        spent.fires = 1;
        let brake = spent.brake.as_mut().unwrap();
        if !on_its_way {
            brake.sending = None;
        }
        brake.held = Some(crate::bindings::brake::Held {
            events: vec!["{\"n\":2}".into()],
            count: 1,
            release_at: 1,
        });
        crate::state::cas_binding(&stack.deps.iii, Some(&first), &spent, 1000)
            .await
            .unwrap();
        let before = turns(&stack);
        try_release(&stack.deps, "sub_1").await.unwrap();
        assert_eq!(turns(&stack), before + more, "{on_its_way}");
    }
}

/// Prevents: a pass over all observers that puts off what goes out soon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pass_over_the_observers_leaves_a_set_timer() {
    let stack = stack().await;
    let first = sending(&stack, json!({})).await;
    let mut later = first.clone();
    later
        .brake
        .as_mut()
        .unwrap()
        .sending
        .as_mut()
        .unwrap()
        .next_at = i64::MAX / 2;
    crate::state::cas_binding(&stack.deps.iii, Some(&first), &later, 1000)
        .await
        .unwrap();
    let (tell, told) = tokio::sync::oneshot::channel();
    let soon = AgentMessage::now_ms() + 500;
    let timers = &stack.deps.collect_timers;
    timers.arm("sub_1", soon, async move {
        let _ = tell.send(());
    });
    crate::bindings::expiry::sweep(&stack.deps).await;
    let waited = tokio::time::timeout(std::time::Duration::from_secs(10), told).await;
    waited.expect("the timer that was set").unwrap();
    // Without one it sets its own.
    crate::bindings::expiry::sweep(&stack.deps).await;
    assert!(timers.is_armed("sub_1"));
}

/// Prevents: a delivery that drops the rule, or writes it into the event's own
/// text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivery_brings_the_event_and_then_its_rule() {
    let stack = Stack::new().await;
    let mut turn = crate::types::turn::tests::record();
    turn.session_id = "s1".into();
    turn.status = crate::types::turn::TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &turn, 1000)
        .await
        .unwrap();
    let binding: Binding = serde_json::from_value(json!({
        "id": "sub_1", "created_at": 0, "owner": { "session_id": "s1" },
        "source": { "function_id": "state::on-changed" }, "lifecycle": {},
        "target": { "function_id": crate::functions::SEND_ID },
        "dedup_key": { "rule": { "text": "every time it changes, say so", "how": "in one line" } },
    }))
    .unwrap();
    crate::state::cas_binding(&stack.deps.iii, None, &binding, 1000)
        .await
        .unwrap();
    let metadata = json!({ "__binding": "sub_1" });
    let told = handle(&stack.deps, json!({ "n": 1 }), Some(metadata), None).await;
    assert!(told.unwrap().delivered);
    let entries = stack.appended("s1");
    let told: Vec<&Value> = entries.iter().filter(|e| !e["message"].is_null()).collect();
    assert_eq!(told.len(), 1, "{entries:?}");
    let blocks = told[0]["message"]["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert_eq!(blocks[0]["text"], r#"[notification] {"n":1}"#);
    let rule = rule_text("every time it changes, say so", Some("in one line"));
    assert_eq!(blocks[1]["text"], format!("\n{rule}"));
}
