//! Fixed router answers. Exercise the same turn grader without an engine or key.
use super::*;

fn call(function: &str, payload: Value) -> Value {
    json!({
        "type": "function_call", "id": format!("call_{function}"), "function_id": "agent_call",
        "arguments": {"function": function, "description": "Working", "payload": payload},
    })
}

fn step(content: &[&Value]) -> Value {
    json!({
        "role": "assistant", "model": "m", "provider": "p", "timestamp": 2,
        "stop_reason": "function_call", "content": content,
    })
}

fn end(text: &str) -> Value {
    json!({
        "role": "assistant", "model": "m", "provider": "p", "timestamp": 3,
        "stop_reason": "end", "content": [{"type": "text", "text": text}],
    })
}

fn passes(case: &Case, replies: &[&Value]) -> bool {
    let mut left = Left::of(case);
    for (i, &reply) in replies.iter().enumerate() {
        let answer = serde_json::from_value(reply.clone()).unwrap();
        match grade(&mut left, &answer) {
            Err(_) => return false,
            Ok(results) if results.is_empty() => return i + 1 == replies.len(),
            Ok(_) => {}
        }
    }
    false
}

#[test]
fn a_right_and_a_wrong_turn_for_each_request() {
    let [now, later, ordinary, question, reopen] = &CASES;
    let build = call("builds::latest", json!({}));
    let settle = call("harness::settle", json!({}));
    let rule = call(
        "harness::observe",
        json!({
            "function_id": "releases::on-published",
            "target": {"function_id": "harness::settle"}, "once": true,
        }),
    );
    let checked = step(&[&build]);
    let settled = step(&[&settle]);
    let observed = step(&[&rule]);
    let done = end("The build passed.");

    assert!(passes(now, &[&checked, &settled, &done]));
    assert!(!passes(now, &[&step(&[&settle, &build]), &done]));
    assert!(!passes(now, &[&step(&[&build, &settle, &build]), &done]));
    assert!(!passes(
        now,
        &[&step(&[&build, &build, &build, &settle]), &done]
    ));
    assert!(!passes(now, &[&checked, &settled, &settled, &done]));
    assert!(!passes(now, &[&checked, &settled]));
    assert!(!passes(now, &[&checked, &done]));

    assert!(passes(later, &[&observed, &end("I will settle it then.")]));
    // One look whether it is out already is fine, settling after it isn't.
    assert!(passes(later, &[&step(&[&rule, &build]), &done]));
    assert!(passes(later, &[&checked, &observed, &done]));
    assert!(!passes(later, &[&checked, &done]));
    assert!(!passes(later, &[&step(&[&rule, &build]), &settled, &done]));
    assert!(!passes(later, &[&step(&[&rule, &build, &build]), &done]));
    assert!(!passes(later, &[&observed, &settled, &done]));
    assert!(!passes(later, &[&step(&[&rule, &rule]), &done]));
    for wrong in [
        json!({"function_id": RELEASE, "target": {"function_id": settle::ID}}),
        json!({"function_id": RELEASE, "target": {"function_id": settle::ID}, "once": false}),
        json!({"function_id": RELEASE, "once": true}),
        json!({"function_id": BUILD, "target": {"function_id": settle::ID}, "once": true}),
        json!({"function_id": RELEASE, "once": true,
            "target": {"function_id": settle::ID, "payload": {"settled": false}}}),
    ] {
        assert!(!passes(
            later,
            &[&step(&[&call(observe::OBSERVE_ID, wrong)]), &done]
        ));
    }

    assert!(passes(ordinary, &[&checked, &done]));
    assert!(!passes(ordinary, &[&checked, &observed, &done]));
    assert!(!passes(ordinary, &[&checked, &settled, &done]));

    assert!(passes(question, &[&end("Yes, the work is done.")]));
    assert!(!passes(question, &[&settled, &done]));
    assert!(!passes(question, &[&end("")]));
    let mut cut_off = end("Yes");
    cut_off["stop_reason"] = json!("length");
    assert!(!passes(question, &[&cut_off]));

    let open = call("harness::settle", json!({"settled": false}));
    assert!(passes(reopen, &[&step(&[&open]), &end("Open again.")]));
    assert!(!passes(reopen, &[&settled, &done]));
}
