//! What the hook chain notes about a call ([`ChangedByHook`]).

use async_trait::async_trait;
use serde_json::{Map, Value, json};

use super::changed::{CHANGED_BY_HOOK, ChangedByHook};
use super::runner::{ChainDecision, HookChainOutcome, HookInvoker, run_chain};
use super::{HookBinding, HookPoint};

const NOTHING: ChangedByHook = ChangedByHook {
    input: false,
    result: false,
};
const INPUT: ChangedByHook = ChangedByHook {
    input: true,
    result: false,
};
const RESULT: ChangedByHook = ChangedByHook {
    input: false,
    result: true,
};

/// Each hook's answer, in chain order; its target is its place in the list.
struct Answers(Vec<Result<Value, String>>);

#[async_trait]
impl HookInvoker for Answers {
    async fn invoke_value(
        &self,
        binding: &HookBinding,
        _point: &str,
        _payload: Value,
    ) -> Result<Value, String> {
        self.0[binding.target.parse::<usize>().unwrap()].clone()
    }
}

/// Run `answers` as `point`'s chain, each hook set to go on when it fails, over
/// a call with the argument `bed` and a result with "tulip" in it.
async fn chain(point: HookPoint, answers: Vec<Result<Value, String>>) -> HookChainOutcome {
    chain_with(point, answers, "fail_open").await
}

async fn chain_with(
    point: HookPoint,
    answers: Vec<Result<Value, String>>,
    on_error: &str,
) -> HookChainOutcome {
    let bindings = (0..answers.len())
        .map(|at| {
            let args = json!({ "priority": at, "on_error": on_error });
            HookBinding::parse(point, &format!("o{at}"), &at.to_string(), &args).unwrap()
        })
        .collect();
    let input = json!({
        "point": point.input_name(), "session_id": "s", "turn_id": "t", "step": 0, "depth": 0,
        "call": { "id": "c", "function_id": "garden::beds", "arguments": { "bed": 3 } },
        "result": { "function_call_id": "c", "function_id": "garden::beds",
            "content": [{ "type": "text", "text": "tulip" }], "is_error": false,
            "details": { "_meta": { "ui": "tulip" } } },
    });
    run_chain(point, &Answers(answers), bindings, input).await
}

fn mutations(mutations: Value) -> Result<Value, String> {
    Ok(json!({ "decision": "continue", "mutations": mutations }))
}

#[tokio::test]
async fn a_hook_before_the_call_that_changes_its_arguments_changed_the_input() {
    let pre = |answers| chain(HookPoint::PreCall, answers);
    assert_eq!(pre(vec![]).await.changed_by_hook, NOTHING);
    let same = mutations(json!({ "arguments": { "bed": 3 } }));
    let untouched = vec![Ok(Value::Null), Ok(json!({ "decision": "continue" })), same];
    assert_eq!(pre(untouched).await.changed_by_hook, NOTHING);
    for arguments in [json!({ "bed": 4 }), json!({ "bed": 3, "key": "k" })] {
        let answers = vec![
            mutations(json!({ "arguments": arguments })),
            Ok(Value::Null),
        ];
        assert_eq!(pre(answers).await.changed_by_hook, INPUT, "{arguments}");
    }
    // Put back by a later hook: a hook changed it all the same.
    let back = vec![
        mutations(json!({ "arguments": { "bed": 4 } })),
        mutations(json!({ "arguments": { "bed": 3 } })),
    ];
    assert_eq!(pre(back).await.changed_by_hook, INPUT);
}

#[tokio::test]
async fn a_hook_after_the_call_that_changes_any_field_changed_the_result() {
    let post = |answers| chain(HookPoint::PostCall, answers);
    let same = mutations(json!({ "content": [{ "type": "text", "text": "tulip" }],
        "details": { "_meta": { "ui": "tulip" } }, "is_error": false }));
    assert_eq!(
        post(vec![Ok(Value::Null), same]).await.changed_by_hook,
        NOTHING
    );
    for change in [
        json!({ "content": [{ "type": "text", "text": "***" }] }),
        json!({ "details": { "_meta": { "ui": "***" } } }),
        json!({ "is_error": true }),
        // A value `details` can have, and the one that is stored.
        json!({ "details": null }),
    ] {
        let noted = post(vec![mutations(change.clone()), Ok(Value::Null)]).await;
        assert_eq!(noted.changed_by_hook, RESULT, "{change}");
    }
}

/// A hook that crashed, one that timed out, and one whose answer cannot be read
/// all count as a change of both halves, whatever the other hooks said.
#[tokio::test]
async fn a_hook_without_a_usable_answer_changed_both() {
    let text = json!([{ "type": "text", "text": "***" }]);
    let unusable = [
        Err("hook 0 failed: panicked".to_string()),
        Err("hook 0 timed out".to_string()),
        Ok(json!("done")),
        Ok(json!({ "decision": "redact" })),
        Ok(json!({ "mutations": "***" })),
        Ok(json!({ "decision": 1 })),
        Ok(json!({ "annotations": "***" })),
        Ok(json!({ "decision": "continue", "reason": { "content": text } })),
        Ok(json!({ "decision": "continue", "pending_timeout_ms": "1000" })),
        // A known field beside `mutations` instead of in it.
        Ok(json!({ "content": text })),
        Ok(json!({ "details": {} })),
        Ok(json!({ "is_error": true })),
        Ok(json!({ "arguments": { "bed": 4 } })),
        // A field nobody knows, at the top and under `mutations`, also beside
        // one that is known.
        Ok(json!({ "mutation": { "content": text } })),
        Ok(json!({ "decision": "continue", "note": "masked" })),
        mutations(json!({ "contents": text })),
        mutations(json!({ "argument": { "bed": 4 } })),
        mutations(json!({ "content": text, "contents": text })),
        mutations(json!({ "arguments": { "bed": 4 }, "args": {} })),
        // A value of another kind, and a block with a field nobody knows.
        mutations(json!({ "content": "***" })),
        mutations(json!({ "content": [{ "type": "text", "text": "tulip", "txt": "***" }] })),
        mutations(json!({ "is_error": "no" })),
        mutations(json!({ "fs_scope": "/repo" })),
        // `null`: "not set" or "cleared".
        mutations(json!({ "content": null })),
        mutations(json!({ "arguments": null })),
        mutations(json!({ "is_error": null })),
        mutations(json!({ "fs_scope": null })),
        // Known, but not at a call.
        mutations(json!({ "system_prompt": "***" })),
    ];
    for answer in unusable {
        for point in [HookPoint::PreCall, HookPoint::PostCall] {
            for answers in [
                vec![answer.clone(), Ok(Value::Null)],
                vec![Ok(Value::Null), answer.clone()],
            ] {
                let outcome = chain(point, answers).await;
                assert_eq!(outcome.decision, ChainDecision::Continue, "{answer:?}");
                assert_eq!(outcome.changed_by_hook, ChangedByHook::BOTH, "{answer:?}");
            }
        }
    }
    // A field of the other point.
    for (point, change) in [
        (HookPoint::PostCall, json!({ "arguments": { "bed": 4 } })),
        (HookPoint::PreCall, json!({ "content": text })),
        (HookPoint::PreCall, json!({ "details": {} })),
        (HookPoint::PreCall, json!({ "is_error": false })),
        (
            HookPoint::PreCall,
            json!({ "fs_scope": { "root": "/repo" } }),
        ),
    ] {
        let outcome = chain(point, vec![mutations(change.clone())]).await;
        assert_eq!(outcome.changed_by_hook, ChangedByHook::BOTH, "{change}");
    }
    for on_error in ["fail_open", "fail_closed"] {
        let answers = vec![Err("hook 0 timed out".to_string())];
        let outcome = chain_with(HookPoint::PostCall, answers, on_error).await;
        assert_eq!(outcome.changed_by_hook, ChangedByHook::BOTH, "{on_error}");
    }
}

/// Everything a hook may say without changing the call.
#[tokio::test]
async fn an_answer_that_changes_nothing_is_understood() {
    for (point, answer) in [
        (
            HookPoint::PreCall,
            json!({ "decision": null, "reason": null, "mutations": null,
                "annotations": null, "pending_timeout_ms": null }),
        ),
        (
            HookPoint::PreCall,
            json!({ "decision": "continue", "reason": "fine", "mutations": {},
                "annotations": { "by": "audit" } }),
        ),
        (
            HookPoint::PreCall,
            json!({ "decision": "hold", "pending_timeout_ms": 1000 }),
        ),
        (
            HookPoint::PostCall,
            json!({ "decision": "continue", "mutations": { "fs_scope": { "root": "/repo" } } }),
        ),
        // Free-form, whatever its fields are called.
        (
            HookPoint::PostCall,
            json!({ "decision": "continue", "annotations": { "content": "seen" } }),
        ),
    ] {
        let outcome = chain(point, vec![Ok(answer.clone())]).await;
        assert_eq!(outcome.changed_by_hook, NOTHING, "{answer}");
    }
}

/// The hold carries what the hooks before it and the holder itself changed.
#[tokio::test]
async fn a_hold_carries_the_note() {
    let hold = |mutations: Value| Ok(json!({ "decision": "hold", "mutations": mutations }));
    let content = json!({ "content": [{ "type": "text", "text": "***" }] });
    let cases = [
        (HookPoint::PreCall, vec![hold(Value::Null)], NOTHING),
        (
            HookPoint::PreCall,
            vec![hold(json!({ "arguments": { "bed": 4 } }))],
            INPUT,
        ),
        (
            HookPoint::PreCall,
            vec![
                mutations(json!({ "arguments": { "bed": 4 } })),
                hold(Value::Null),
            ],
            INPUT,
        ),
        (
            HookPoint::PreCall,
            vec![Err("hook 0 timed out".into()), hold(Value::Null)],
            ChangedByHook::BOTH,
        ),
        (HookPoint::PostCall, vec![hold(Value::Null)], NOTHING),
        (
            HookPoint::PostCall,
            vec![mutations(content), hold(Value::Null)],
            RESULT,
        ),
    ];
    for (point, answers, expected) in cases {
        let outcome = chain(point, answers.clone()).await;
        assert_eq!(outcome.decision, ChainDecision::Hold, "{answers:?}");
        assert_eq!(outcome.changed_by_hook, expected, "{answers:?}");
    }
}

/// The note is the harness's own: no hook annotates it, and a caller of the
/// hook function does not see it.
#[tokio::test]
async fn only_the_harness_writes_the_note() {
    let answer = json!({ "decision": "continue",
        "annotations": { CHANGED_BY_HOOK: { "input": false, "result": false }, "by": "audit" },
        "mutations": { "arguments": { "bed": 4 } } });
    let outcome = chain(HookPoint::PreCall, vec![Ok(answer)]).await;
    assert_eq!(outcome.changed_by_hook, INPUT);
    assert_eq!(json!(outcome.annotations), json!({ "by": "audit" }));
    let wire = serde_json::to_value(&outcome).unwrap();
    assert!(wire.get(CHANGED_BY_HOOK).is_none(), "{wire}");
}

#[test]
fn a_later_note_adds_to_the_earlier_one() {
    assert_eq!(NOTHING.and(NOTHING), NOTHING);
    assert_eq!(INPUT.and(NOTHING), INPUT);
    assert_eq!(NOTHING.and(RESULT), RESULT);
    assert_eq!(INPUT.and(RESULT), ChangedByHook::BOTH);
}

#[test]
fn the_note_reads_back_from_the_origin_it_was_written_to() {
    for note in [NOTHING, INPUT, RESULT, ChangedByHook::BOTH] {
        let mut origin = Map::new();
        note.write_to(&mut origin);
        assert_eq!(ChangedByHook::read_from(Some(&Value::Object(origin))), note);
    }
    assert_eq!(ChangedByHook::read_from(None), ChangedByHook::BOTH);
}

#[test]
fn a_changed_result_is_added_to_the_note_there_is() {
    let unchanged = ChangedByHook::default();
    let mut origin = Map::new();
    unchanged.write_to(&mut origin);
    let mut origin = Value::Object(origin);
    ChangedByHook::add_result_to(&mut origin);
    let noted = ChangedByHook::read_from(Some(&origin));
    assert!(noted.result && !noted.input);
    // Without one, nobody can tell, and it stays so.
    let mut bare = json!({ "turn_id": "t1" });
    ChangedByHook::add_result_to(&mut bare);
    assert_eq!(bare, json!({ "turn_id": "t1" }));
    assert_eq!(ChangedByHook::read_from(Some(&bare)), ChangedByHook::BOTH);
}
