//! What the conversation above hears of a sub-agent's wait, over the stand-ins of the
//! parent's `tests.rs`. `s1` started `c1`, which runs in iii's own loop.
use std::collections::HashMap;

use super::*;
use crate::child_report::Mode;
use crate::functions::ext_turn::tests::{Stack, start};
use crate::limit_wait::tests::{
    HOUR, TURN, agent, end, failed_at_limit, limit_failure, put_turn, set_carry_on, stored,
};
use crate::limit_wait::turn_ended;
use crate::types::turn::{ParentLink, TurnRecord};

const MINUTE: i64 = 60_000;

async fn round(stack: &Stack) -> Option<i64> {
    run::pass(&stack.deps, &mut HashMap::new()).await
}

/// `s1`'s report on `c1`: its id.
async fn report_owed(stack: &Stack) -> String {
    let link = ParentLink {
        session_id: "s1".into(),
        turn_id: "e_spawn_1".into(),
        function_call_id: "c1".into(),
    };
    child_report::add_report(&stack.deps, &link, None, "c1", "Reader", None)
        .await
        .unwrap();
    crate::ids::child_report_binding_id("e_spawn_1", "c1")
}

fn child(turn_id: &str) -> TurnRecord {
    let mut child = failed_at_limit("c1", turn_id);
    child.options.provider = Some("p".into());
    child.display_parent_session_id = Some("s1".into());
    child
}

/// `c1`'s turn `turn_id` hits the limit, back in `ahead` ms.
async fn limited(stack: &Stack, turn_id: &str, ahead: i64) {
    let mut child = child(turn_id);
    let resets_at_ms = u64::try_from(AgentMessage::now_ms() + ahead).ok();
    child.failure = Some(limit_failure(resets_at_ms));
    put_turn(stack, &child).await;
    turn_ended(&stack.deps, &child).await;
}

/// `s1` in iii's own loop, its last turn on the model `model`.
async fn in_iiis_loop(model: &str, status: TurnStatus) -> Stack {
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    let mut last = failed_at_limit("s1", "t_s1");
    (last.status, last.failure) = (status, None);
    last.exchange_finished = false;
    last.options.model = model.into();
    last.options.provider = Some("p".into());
    put_turn(&stack, &last).await;
    stack
}

/// What `s1` read of the wait, once it was told `times` times and not again.
async fn heard(stack: &Stack, times: usize) -> Vec<String> {
    let texts = || -> Vec<String> {
        let entries = stack.appended("s1").into_iter();
        let news = entries.filter(|entry| {
            let id = entry["entry_id"].as_str().unwrap_or_default();
            id.starts_with("e_notify_limit_")
        });
        news.map(|entry| {
            assert_eq!(entry["origin"]["notification"], true);
            let text = entry["message"]["content"][0]["text"].as_str();
            text.unwrap_or_default().to_string()
        })
        .collect()
    };
    for _ in 0..500 {
        if texts().len() >= times {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let texts = texts();
    assert_eq!(texts.len(), times, "{texts:?}");
    texts
}

// Prevents: a parent that hears nothing for hours, hears it at each try, or gets the news
// in place of the result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_hears_once_and_gets_its_report_all_the_same() {
    let stack = agent().await;
    let turn = start(&stack, "hello").await;
    end(&stack, "s1", &turn, json!({})).await;
    let id = report_owed(&stack).await;
    limited(&stack, "t1", HOUR).await;
    round(&stack).await;
    // Kept before it is sent, so a harness that starts anew doesn't say it again.
    let wait = stored(&stack, "c1").await.unwrap();
    assert_eq!((wait.to_tell, wait.told.as_deref()), (None, Some("s1")));
    let texts = heard(&stack, 1).await;
    let opening = "[notification] child Reader waits: the model of session c1 (m) is at its";
    assert!(texts[0].starts_with(opening), "{texts:?}");
    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["session_id"], "s1");
    let report = stack.deps.bindings().await.get(&id).await.unwrap();
    assert_eq!(report.unwrap().fires, 0, "still owed");

    let turn = stack.record("s1").await.turn_id;
    end(&stack, "s1", &turn, json!({})).await;
    limited(&stack, "t2", 2 * HOUR).await;
    round(&stack).await;
    heard(&stack, 1).await;

    let mut done = child("t3");
    (done.status, done.failure) = (TurnStatus::Completed, None);
    done.result = Some(json!("42"));
    put_turn(&stack, &done).await;
    turn_ended(&stack.deps, &done).await;
    assert!(stored(&stack, "c1").await.is_none());
    let delivered = child_report::catch_up(&stack.deps, &id).await.unwrap();
    assert!(delivered.delivered, "{delivered:?}");
}

// Prevents: a turn for a limit that is over before the parent has read of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_short_wait_is_kept_quiet() {
    let stack = in_iiis_loop("other", TurnStatus::Completed).await;
    report_owed(&stack).await;
    limited(&stack, "t1", 4 * MINUTE).await;
    round(&stack).await;
    heard(&stack, 0).await;
}

// Prevents: a parent started into the very limit it is told of, and a park that ends with
// the news.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_at_the_same_limit_is_not_started_into_it() {
    for (model, times) in [("m", 0), ("other", 1)] {
        let stack = in_iiis_loop(model, TurnStatus::Completed).await;
        report_owed(&stack).await;
        limited(&stack, "t1", HOUR).await;
        round(&stack).await;
        heard(&stack, times).await;
        let wait = stored(&stack, "c1").await.unwrap();
        assert_eq!(wait.told.is_some(), times == 1, "{model}");
        assert_eq!(wait.to_tell, None, "{model}");
        let turn = crate::state::get_turn(&stack.deps.iii, "s1", 1000).await;
        let turn = turn.unwrap().unwrap();
        assert_eq!(turn.turn_id != "t_s1", times == 1, "{model}");
        assert!(crate::bindings::session_observing(&stack.deps, &turn).await);
    }
}

// Prevents: the same where the provider named no time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_limit_without_a_time_is_the_same_one_too() {
    let stack = in_iiis_loop("m", TurnStatus::Completed).await;
    report_owed(&stack).await;
    limited(&stack, "t1", HOUR).await;
    store::update(&stack.deps, "c1", |wait| {
        let mut wait = wait.cloned().unwrap();
        (wait.shown.resets_at_ms, wait.shown.step) = (None, Some(2));
        Ok(Some(wait))
    })
    .await
    .unwrap();
    round(&stack).await;
    heard(&stack, 0).await;
}

// Prevents: a conversation that somebody stopped or put away started by news, and one that
// waits for no report told of a chat that is not its business.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_parent_that_waits_for_the_report_is_told() {
    for case in ["stopped", "archived", "under an archived one", "not owed"] {
        let status = match case {
            "stopped" => TurnStatus::Cancelled,
            _ => TurnStatus::Completed,
        };
        let stack = in_iiis_loop("other", status).await;
        let metadata = match case {
            "archived" => json!({ "archived_at": 1 }),
            "under an archived one" => json!({ "parent_session_id": "root" }),
            _ => json!({}),
        };
        for (id, metadata) in [("s1", metadata), ("root", json!({ "archived_at": 1 }))] {
            let row = json!({ "session_id": id, "harness": null, "metadata": metadata });
            let mut data = stack.data.lock().unwrap();
            data.sessions.insert(id.into(), row);
        }
        if case != "not owed" {
            report_owed(&stack).await;
        }
        limited(&stack, "t1", HOUR).await;
        round(&stack).await;
        heard(&stack, 0).await;
        let wait = stored(&stack, "c1").await.unwrap();
        assert_eq!((wait.to_tell, wait.told), (None, None), "{case}");
    }
}

// Prevents: a parent that waits on its own observer and hears nothing, or one started though
// it is done waiting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_that_hears_only_of_failures_is_told_while_it_waits() {
    for (status, times) in [
        (TurnStatus::AwaitingFunctions, 1),
        (TurnStatus::Completed, 0),
    ] {
        let stack = in_iiis_loop("other", status).await;
        let id = report_owed(&stack).await;
        child_report::report_failures_only(&stack.deps, "s1", 0).await;
        let report = stack.deps.bindings().await.get(&id).await.unwrap().unwrap();
        assert_eq!(child_report::mode(&report), Some(Mode::Failures));
        limited(&stack, "t1", HOUR).await;
        round(&stack).await;
        let texts = heard(&stack, times).await;
        let through = |text: &String| text.contains("through your observer");
        assert!(texts.iter().all(through), "{texts:?}");
    }
}

// Prevents: news that waits behind a long turn of another harness and starts one of its own
// when the limit is long over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_whose_turn_runs_in_another_harness_hears_after_it() {
    let stack = agent().await;
    let turn = start(&stack, "hello").await;
    report_owed(&stack).await;
    limited(&stack, "t1", HOUR).await;
    let next = round(&stack).await.unwrap();
    assert!(next <= AgentMessage::now_ms() + LOOK_AGAIN_MS);
    heard(&stack, 0).await;
    end(&stack, "s1", &turn, json!({})).await;
    round(&stack).await;
    heard(&stack, 1).await;
}

// Prevents: hundreds of writes a second while the store is away, each waking the loop
// that made it, here to note that the parent has heard.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_write_that_fails_does_not_wake_the_loop_at_once() {
    let stack = agent().await;
    let turn = start(&stack, "hello").await;
    end(&stack, "s1", &turn, json!({})).await;
    report_owed(&stack).await;
    limited(&stack, "t1", HOUR).await;
    stack.data.lock().unwrap().fail_limit_swap = true;
    let writes = || {
        let calls = stack.calls("harness::state::compare-and-set");
        let scope = crate::limit_wait::SCOPE;
        calls.iter().filter(|call| call["scope"] == scope).count()
    };
    let before = writes();
    let looks = tokio::spawn(run::run(std::sync::Arc::new(stack.deps.clone())));
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let tried = writes() - before;
    assert!((2..=6).contains(&tried), "{tried} writes");
    stack.data.lock().unwrap().fail_limit_swap = false;
    let told = heard(&stack, 1).await;
    looks.abort();
    assert!(told[0].contains("child Reader waits"), "{told:?}");
}
