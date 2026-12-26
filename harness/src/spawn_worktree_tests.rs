//! The spawn paths themselves are tested in `delegation_worktree_tests.rs`
//! and `functions/spawn_worktree_turn_tests.rs`.
use super::*;
use crate::functions::ext_turn::tests::Stack;
use crate::policy::CallKind;
use iii_sdk::errors::Error;

fn call(arguments: Value) -> PlannedCall {
    PlannedCall {
        id: "call-1".into(),
        function_id: crate::functions::SPAWN_ID.into(),
        arguments,
        kind: CallKind::Call,
        namespace: None,
    }
}

/// Only a spawn that will make a worktree is stored as dispatched first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spawn_is_checkpointed_before_its_worktree_is_made() {
    let stack = Stack::new().await;
    let mut record = crate::types::turn::tests::record();
    record.calls.clear();
    for (options, stored) in [
        (json!({}), false),
        (json!({ "isolation": "shared" }), false),
        (json!({ "isolation": "worktree" }), true),
    ] {
        let call = call(json!({ "task": "fix it", "options": options }));
        checkpoint(&stack.deps, 1000, &mut record, &call, &call.arguments)
            .await
            .unwrap();
        let saved = crate::state::get_turn(&stack.deps.iii, &record.session_id, 1000)
            .await
            .unwrap();
        let state = saved.and_then(|turn| Some(turn.calls.get("call-1")?.state));
        assert_eq!(state, stored.then_some(CallState::Dispatched));
    }
}

#[test]
fn isolation_is_one_of_two_words() {
    let read = |options: Value| {
        serde_json::from_value::<SpawnRequest>(json!({ "task": "x", "options": options }))
    };
    assert!(!asked(&read(json!({})).unwrap()));
    assert!(!asked(&read(json!({ "isolation": "shared" })).unwrap()));
    assert!(asked(&read(json!({ "isolation": "worktree" })).unwrap()));
    assert!(read(json!({ "isolation": "container" })).is_err());
}

#[test]
fn a_failure_is_one_plain_sentence_of_why() {
    let gone = Error::Remote {
        code: "function_not_found".into(),
        message: "function not found".into(),
        stacktrace: None,
    };
    let text = failed(&reason(&gone)).to_string();
    assert!(
        text.contains("older than this harness. Nothing was started."),
        "{text}"
    );
    let said = Error::Remote {
        code: "S223".into(),
        message: "worktrees need git 2.36 or newer.".into(),
        stacktrace: None,
    };
    let text = failed(&reason(&said)).to_string();
    assert!(
        text.contains("git 2.36 or newer. Nothing was started."),
        "{text}"
    );
}
