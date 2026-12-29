//! Answers to held calls ([`crate::decisions`]) on the fake engine.

use super::*;
use crate::functions::function_resolve::{
    FunctionResolveRequest, FunctionResolveResponse, handle as resolve,
};
use crate::types::turn::{CallCheckpoint, CallState, HoldAnswer};

/// How often `function` was called.
fn times(calls: &[(String, Value)], function: &str) -> usize {
    calls
        .iter()
        .filter(|(called, _)| called == function)
        .count()
}

/// [`resolve`], called by the worker whose `test::gate` holds the call.
async fn handle(
    deps: &Deps,
    request: FunctionResolveRequest,
) -> Result<FunctionResolveResponse, HarnessError> {
    let gate = called_by(Some("conn-gate"), "gate", false);
    iii_sdk::scope(gate, Box::pin(resolve(deps, request))).await
}

/// Wait until the stored turn has `call` as `there` says.
pub(super) async fn until(deps: &Deps, call: &str, there: impl Fn(&CallCheckpoint) -> bool) {
    let timeout = deps.cfg().await.session_timeout_ms;
    let reached = async {
        loop {
            let turn = crate::state::get_turn_unhydrated(&deps.iii, "s", timeout).await;
            let turn = turn.unwrap().unwrap();
            if turn.calls.get(call).is_some_and(&there) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), reached)
        .await
        .expect("the call never got there");
}

/// Answer a held call as approval-gate does, within a second: a person waits
/// for the reply.
async fn answer(deps: &Deps, call: &str, action: &str) -> FunctionResolveResponse {
    let handled = handle(deps, resolve_request(call, action));
    tokio::time::timeout(Duration::from_secs(1), handled)
        .await
        .expect("the answer waited")
        .unwrap()
}

/// Whoever approves a long function does not wait for it, and neither does
/// whoever answers the next call of the same step meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approval_is_taken_while_the_approved_function_runs() {
    let (answers, calls, turn) = run_on_fake_engine(
        json!({"call_hold": held_call(), "call_next": held_call()}),
        json!([]),
        None,
        json!({"never_answers": "test::hold"}),
        |deps| async move {
            let first = answer(&deps, "call_hold", "execute").await;
            until(&deps, "call_hold", |call| {
                call.state == CallState::Dispatched
            })
            .await;
            [first, answer(&deps, "call_next", "execute").await]
        },
    )
    .await;
    assert!(answers.iter().all(|answer| answer.resolved), "{answers:?}");
    // At the first the turn still waited for `call_next`; after it, for nobody.
    assert_eq!(answers.map(|answer| answer.turn_resumed), [false, true]);
    assert_eq!(times(&calls, "test::hold"), 1, "the first still runs");
    assert_eq!(turn["calls"]["call_next"]["state"], "pending");
}

/// Two people answer one hold at the same moment: the function runs once, and
/// of two different answers one stands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn answers_given_at_once_run_the_function_at_most_once() {
    for (other, both) in [("execute", true), ("deliver", false)] {
        let (answers, calls, _) = run_on_fake_engine(
            json!({"call_hold": held_call()}),
            json!([]),
            None,
            json!({}),
            |deps| async move {
                let answers = tokio::join!(
                    answer(&deps, "call_hold", "execute"),
                    answer(&deps, "call_hold", other)
                );
                until(&deps, "call_hold", |call| call.state == CallState::Done).await;
                [answers.0.resolved, answers.1.resolved]
            },
        )
        .await;
        assert!(answers[0] || answers[1], "{other}");
        assert_eq!(answers[0] && answers[1], both, "{other}: {answers:?}");
        let ran = usize::from(answers[0]);
        assert_eq!(times(&calls, "test::hold"), ran, "{other}: {answers:?}");
        assert_eq!(times(&calls, "session::append"), 1, "{other}");
    }
}

/// The reply to an answer was lost, or two people answered: whoever answers
/// next is told the one that stands, for as long as the call is known. Only a
/// function that answered is said to have run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whoever_answers_next_is_told_the_answer_that_stands() {
    let (released, dispatched, done) = ("execute", CallState::Dispatched, CallState::Done);
    for (first, hooks, fails, state, stands) in [
        (released, json!({}), false, done, HoldAnswer::Ran),
        (released, json!({}), true, done, HoldAnswer::Released),
        (
            released,
            json!({"never_answers": "test::hold"}),
            false,
            dispatched,
            HoldAnswer::Released,
        ),
        ("deliver", json!({}), false, done, HoldAnswer::Delivered),
    ] {
        let case = format!("{first}, {state:?}, fails: {fails}");
        let refuse: fn(&str, &Value) -> bool = match fails {
            true => |function, _| function == "test::hold",
            false => |_, _| false,
        };
        let (told, ..) = run_on_faulty_engine(
            json!({"call_hold": held_call()}),
            json!([]),
            None,
            hooks,
            refuse,
            |deps| async move {
                let ask = async |action: &str, hold: i64| {
                    let mut request = resolve_request("call_hold", action);
                    request.hold = Some(hold);
                    let told = handle(&deps, request).await.unwrap();
                    (told.resolved, told.answer)
                };
                assert_eq!(ask("read", 7).await, (false, None), "nobody answered");
                assert_eq!(ask(first, 7).await, (true, None));
                let at_once = ask("read", 7).await;
                until(&deps, "call_hold", |call| call.state == state).await;
                let other = match first {
                    "execute" => "deliver",
                    _ => "execute",
                };
                [
                    at_once,
                    ask(other, 7).await,
                    ask("read", 7).await,
                    ask("read", 8).await,
                ]
            },
        )
        .await;
        assert!(!told[0].0 && told[0].1.is_some(), "{case}: {told:?}");
        let stands = (false, Some(stands));
        assert_eq!(told[1..], [stands, stands, (false, None)], "{case}");
    }
}

/// The harness died right after it took the answer: the next one carries it
/// out. A call that was already running is not run again, and the turn goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_outlives_the_harness_that_took_it() {
    let request = json!({"session_id": "s", "turn_id": "t1",
        "function_call_id": "call_hold", "action": "execute"});
    for (state, ran) in [("pending", 1), ("dispatched", 0)] {
        let mut held = held_call();
        held["pending_at"] = json!(7);
        held["state"] = json!(state);
        let (left, calls, turn) = run_on_fake_engine(
            json!({"call_hold": held}),
            json!([]),
            None,
            json!({"decisions": {"s/call_hold": {"request": request, "pending_at": 7}}}),
            |deps| async move {
                crate::decisions::recover(&deps).await;
                until(&deps, "call_hold", |call| call.state == CallState::Done).await;
                while deps.deciding.contains("s/call_hold@Some(7)") {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                crate::state::state_list(&deps.iii, crate::decisions::SCOPE, 2_000).await
            },
        )
        .await;
        assert_eq!(
            left.unwrap(),
            json!([]),
            "{state}: the answer is carried out"
        );
        assert_eq!(times(&calls, "test::hold"), ran, "{state}");
        let results: Vec<&Value> = calls
            .iter()
            .filter(|(function, _)| function == "session::append")
            .map(|(_, data)| &data["message"]["details"]["error"])
            .collect();
        assert_eq!(results.len(), 1, "{state}: {results:?}");
        assert_eq!(results[0] == "interrupted", ran == 0, "{state}");
        assert_eq!(turn["step"], 2, "{state}");
        assert_eq!(times(&calls, "harness::turn"), 1, "{state}");
    }
}

/// An answer the store did not take is an error, not an acceptance: the call
/// still waits, and the person can answer again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_is_not_on_record_is_an_error() {
    let (result, calls, turn) = run_on_faulty_engine(
        json!({"call_hold": held_call()}),
        json!([]),
        None,
        json!({}),
        |_, data| data["scope"] == crate::decisions::SCOPE,
        |deps| async move { handle(&deps, resolve_request("call_hold", "execute")).await },
    )
    .await;
    assert!(result.is_err(), "{result:?}");
    assert_eq!(times(&calls, "test::hold"), 0);
    assert_eq!(turn["calls"]["call_hold"]["state"], "pending");
}

/// The gate tells the person of a hold before the step stores it: an answer
/// that quick waits for it, instead of reading that nothing is held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_quicker_than_the_step_that_holds_the_call_is_taken() {
    let (answered, calls, _) =
        run_on_fake_engine(json!({}), json!([]), None, json!({}), |deps| async move {
            let step = deps.locks.guard("s").await;
            let stored = async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let turn = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000).await;
                let mut turn = turn.unwrap().unwrap();
                let held = serde_json::from_value(held_call()).unwrap();
                turn.calls.insert("call_hold".into(), held);
                let put = crate::state::put_turn(&deps.iii, &turn, 2_000).await;
                put.unwrap();
                drop(step);
            };
            let (answered, ()) = tokio::join!(answer(&deps, "call_hold", "execute"), stored);
            until(&deps, "call_hold", |call| call.state == CallState::Done).await;
            answered.resolved
        })
        .await;
    assert!(answered);
    assert_eq!(times(&calls, "test::hold"), 1);
}

/// A call held again (a folder it may not reach) takes its own answer, even
/// while the one that let it run still leaves the record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_answer_to_an_earlier_hold_does_not_answer_the_next() {
    let mut held = held_call();
    held["pending_at"] = json!(9);
    let earlier = json!({"session_id": "s", "turn_id": "t1",
        "function_call_id": "call_hold", "action": "execute"});
    let (answered, calls, _) = run_on_fake_engine(
        json!({"call_hold": held}),
        json!([]),
        None,
        json!({"decisions": {"s/call_hold": {"request": earlier, "pending_at": 7}}}),
        |deps| async move {
            // On its own it releases nothing.
            crate::decisions::recover(&deps).await;
            let answered = answer(&deps, "call_hold", "deliver").await;
            until(&deps, "call_hold", |call| call.state == CallState::Done).await;
            answered.resolved
        },
    )
    .await;
    assert!(answered);
    assert_eq!(
        times(&calls, "test::hold"),
        0,
        "denied, whatever came before"
    );
}
