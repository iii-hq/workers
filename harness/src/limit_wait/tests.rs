//! Chats at a usage limit over the isolated SDK transport of
//! `ext_turn_tests.rs`: a harness of its own that can run a failed answer
//! again, and iii's loop. The rules are in `decide_tests.rs`, the loop is in
//! `run_tests.rs`.
use super::*;
use crate::deps::Deps;
use crate::functions::ext_turn::tests::{Stack, report_req, start, stop_req};
use crate::functions::ext_turn::{TurnEnd, finalize_locked, report};
use crate::types::message::AgentMessage;
use crate::types::turn::{TurnFailure, TurnFailureDetails, TurnRecord, TurnStatus};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) const TURN: &str = "agent::harness::turn";
pub(super) const HOUR: i64 = 3_600_000;

pub(super) async fn set_carry_on(deps: &Deps, carry_on: bool) {
    let mut cfg = (*deps.cfg().await).clone();
    cfg.limits.carry_on = carry_on;
    *deps.config.write().await = Arc::new(cfg);
}

pub(super) fn describe(stack: &Stack, capabilities: Value) {
    let mut data = stack.data.lock().unwrap();
    data.harness = json!("agent");
    data.describe.insert(
        "agent".into(),
        json!({ "id": "agent", "name": "Agent", "worker": "agent-worker", "state": "ready",
            "capabilities": capabilities }),
    );
}

/// Sessions that run in another harness, the setting on.
pub(super) async fn agent() -> Stack {
    let stack = Stack::new()
        .await
        .with_registry(&["agent::harness::describe", TURN])
        .await;
    describe(
        &stack,
        json!({ "stop": true, "retry": true, "compact": true }),
    );
    set_carry_on(&stack.deps, true).await;
    stack
}

pub(super) async fn end(stack: &Stack, session_id: &str, turn_id: &str, how: Value) {
    let mut body = json!({ "session_id": session_id, "turn_id": turn_id, "kind": "completed" });
    let how = how.as_object().unwrap().clone();
    body.as_object_mut().unwrap().extend(how);
    let running = stack.record(session_id).await;
    let answer = report(&stack.deps, report_req(body)).await.unwrap();
    let (last, status) = (running.turn_id, running.status);
    assert!(
        answer.ok,
        "the end of {turn_id}: {answer:?}; the chat's last turn was {last}, {status:?}"
    );
}

pub(super) fn at_limit(resets_at_ms: i64) -> Value {
    json!({ "status": "failed", "reason": "usage limit",
        "failure": { "code": "llm.usage_limit", "retryable": false,
            "details": { "usage_limit": true, "window": "five_hour",
                "resets_at_ms": resets_at_ms } } })
}

/// `s1` sent a message whose answer hit the limit, back in an hour: its turn.
pub(super) async fn hit(stack: &Stack) -> String {
    let turn = start(stack, "hello").await;
    end(stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
    turn
}

pub(super) async fn stored(stack: &Stack, session_id: &str) -> Option<Wait> {
    store::get(&stack.deps, session_id).await.unwrap()
}

pub(super) async fn state(stack: &Stack) -> Option<WaitState> {
    stored(stack, "s1").await.map(|wait| wait.shown.state)
}

/// The time the chat waits for was `ago` ms ago.
pub(super) async fn came(stack: &Stack, session_id: &str, ago: i64) {
    let due = AgentMessage::now_ms() - ago;
    store::update(&stack.deps, session_id, |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.shown.due_at_ms = Some(due);
        wait.shown.last_tried_at_ms = None;
        Ok(Some(wait))
    })
    .await
    .unwrap();
}

pub(super) fn limit_failure(resets_at_ms: Option<u64>) -> TurnFailure {
    TurnFailure {
        code: crate::accounts::USAGE_LIMIT_CODE.into(),
        retryable: false,
        details: Some(TurnFailureDetails {
            usage_limit: true,
            window: Some("week".into()),
            resets_at_ms,
            ..Default::default()
        }),
    }
}

// Prevents: "stopped" on screen and a start underneath, and a setting that
// brings back what the person stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_ends_the_wait_and_the_setting_does_not_bring_it_back() {
    let stack = agent().await;
    let turn = hit(&stack).await;
    crate::functions::stop::handle(&stack.deps, stop_req(Some("another")))
        .await
        .unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));
    crate::functions::stop::handle(&stack.deps, stop_req(None))
        .await
        .unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    let refused = starting(&stack.deps, "s1", Trier::Harness).await;
    assert!(refused.is_err(), "the loop's start loses to the press");
    setting_changed(&stack.deps, true).await.unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Off));

    // The person can still ask for it, and then the setting has no say.
    let asked = CarryOnRequest {
        session_id: "s1".into(),
        turn_id: turn,
    };
    let wait = carry_on(&stack.deps, asked).await.unwrap();
    assert_eq!((wait.state, wait.by), (WaitState::Waiting, AskedBy::Person));
    assert_eq!(wait.due_at_ms, wait.resets_at_ms);
    setting_changed(&stack.deps, false).await.unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));
}

// Prevents: a Stop that says it worked, and a chat that starts hours later all
// the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_cannot_end_the_wait_says_so() {
    let foreign = agent().await;
    hit(&foreign).await;
    let own = Stack::new().await;
    set_carry_on(&own.deps, true).await;
    let failed = failed_at_limit("s1", "t1");
    put_turn(&own, &failed).await;
    turn_ended(&own.deps, &failed).await;
    for stack in [foreign, own] {
        let stop = || crate::functions::stop::handle(&stack.deps, stop_req(None));
        stack.data.lock().unwrap().fail_limit_swap = true;
        let refused = stop().await.unwrap_err().to_string();
        assert!(refused.contains("state unavailable"), "{refused}");
        assert_eq!(state(&stack).await, Some(WaitState::Waiting));

        stack.data.lock().unwrap().fail_limit_swap = false;
        stop().await.unwrap();
        assert_eq!(state(&stack).await, Some(WaitState::Off));
    }
}

// Prevents: a run given up on by whoever asks just between a failed turn and the
// note that the chat goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whoever_asks_as_the_turn_fails_hears_that_the_chat_goes_on() {
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    let ending = stack.deps.locks.guard("s1").await;
    let failed = failed_at_limit("s1", "t1");
    put_turn(&stack, &failed).await;
    let deps = stack.deps.clone();
    let asked = tokio::spawn(async move {
        let request = crate::functions::status::StatusRequest {
            session_id: "s1".into(),
            verbose: false,
        };
        crate::functions::status::handle(&deps, request).await
    });
    let waits = async {
        while !stack.deps.locks.wanted("s1") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let waits = tokio::time::timeout(Duration::from_secs(10), waits).await;
    waits.expect("it waits for the turn's end");
    turn_ended(&stack.deps, &failed).await;
    drop(ending);
    let report = asked.await.unwrap().unwrap().unwrap();
    assert_eq!(report.status, TurnStatus::Failed);
    assert!(report.waiting_for_limit.is_some() && report.observing);

    let session_id = "s1".to_string();
    dont_wait(
        &stack.deps,
        DontWaitRequest {
            session_id,
            by: None,
        },
    )
    .await
    .unwrap();
    let request = crate::functions::status::StatusRequest {
        session_id: "s1".into(),
        verbose: false,
    };
    let report = crate::functions::status::handle(&stack.deps, request).await;
    assert!(!report.unwrap().unwrap().observing, "now it is the end");
}

// Prevents: a chat that is told as finished while it waits for its usage limit and carries
// on by itself; and, once nobody waits any more, one that never hears it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_waits_for_its_limit_is_not_finished() {
    use crate::finished::{self, ON_SESSION_FINISHED_FN, WaitsFor};
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    finished::follow_observers(&stack.deps);
    stack.deps.finished.add("s1", "watcher");
    let failed = failed_at_limit("s1", "t1");
    put_turn(&stack, &failed).await;
    turn_ended(&stack.deps, &failed).await;
    let waits_for = async || finished::waits_for(&stack.deps, "s1").await.unwrap();
    assert_eq!(waits_for().await, Some(WaitsFor::Limit));
    finished::look(&stack.deps, "s1");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(stack.calls(ON_SESSION_FINISHED_FN).is_empty());

    let session_id = "s1".to_string();
    let stop = DontWaitRequest {
        session_id,
        by: None,
    };
    dont_wait(&stack.deps, stop).await.unwrap();
    assert_eq!(waits_for().await, None);
    let told = async {
        while stack.calls(ON_SESSION_FINISHED_FN).is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let told = tokio::time::timeout(Duration::from_secs(10), told).await;
    told.expect("whoever observes its end hears it");
}

// Prevents: a schedule that ends at an expired sign-in because the provider has a code
// of its own for it, in iii's loop or from another harness's agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_is_known_whatever_its_code() {
    for signed_out in [true, false] {
        let stack = Stack::new().await;
        let mut failed = failed_at_limit("s1", "t1");
        failed.options.carry_on = true;
        failed.failure = Some(TurnFailure {
            code: "invalid_api_key".into(),
            retryable: false,
            details: Some(TurnFailureDetails {
                signed_out,
                ..Default::default()
            }),
        });
        put_turn(&stack, &failed).await;
        turn_ended(&stack.deps, &failed).await;
        let reason = stored(&stack, "s1").await.map(|wait| wait.shown.reason);
        assert_eq!(reason, signed_out.then_some(NotReady::SignedOut));
    }

    let stack = agent().await;
    let sent = crate::functions::ext_turn::tests::request(json!({
        "session_id": "s1", "message": "every morning", "options": { "carry_on": true } }));
    let sent = crate::functions::send::handle(&stack.deps, sent).await;
    let refused = json!({ "status": "failed", "reason": "sign in", "error_kind": "auth_required",
        "failure": { "code": "invalid_api_key", "retryable": false } });
    end(&stack, "s1", &sent.unwrap().turn_id, refused).await;
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!(wait.reason, NotReady::SignedOut);
    let failure = stack.record("s1").await.failure.unwrap();
    assert_eq!(failure.code, "invalid_api_key");
}

// Prevents: a chat in another harness that a list calls failed, and that rings, for the
// moment until the harness has noted that it waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_waits_is_known_to_before_its_status_says_error() {
    let stack = agent().await;
    hit(&stack).await;
    let calls = stack.data.lock().unwrap().calls.clone();
    let noted = calls.iter().position(|(function, payload)| {
        function == "harness::state::compare-and-set" && payload["scope"] == SCOPE
    });
    let failed = calls.iter().position(|(function, payload)| {
        function == "session::set-status" && payload["status"] == "error"
    });
    let (noted, failed) = (noted.expect("noted"), failed.expect("its status"));
    assert!(noted < failed, "noted at {noted}, failed at {failed}");
}

// Prevents: a run closed as failed by whoever goes by its events, while the chat
// carries on, and one that nobody closes when it does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_that_waits_is_over_once_the_wait_is() {
    let foreign = agent().await;
    let turn = hit(&foreign).await;
    let ends = |stack: &Stack| {
        let ends = stack.calls(crate::events::ON_TURN_COMPLETED_FN);
        let end = |end: &Value| {
            let waits = end["waiting_for_limit"].is_object();
            (end["turn_id"].clone(), end["terminal"].clone(), waits)
        };
        ends.iter().map(end).collect::<Vec<_>>()
    };
    // An event gets no answer. This call does, and only after the event before it.
    assert_eq!(state(&foreign).await, Some(WaitState::Waiting));
    assert_eq!(ends(&foreign), [(json!(turn), json!(false), true)]);

    let own = Stack::new().await;
    set_carry_on(&own.deps, true).await;
    let failed = failed_at_limit("s1", "t1");
    put_turn(&own, &failed).await;
    turn_ended(&own.deps, &failed).await;
    for (stack, turn) in [(foreign, turn), (own, "t1".into())] {
        let before = ends(&stack).len();
        let said = stack.calls("session::set-status").len();
        let session_id = "s1".to_string();
        dont_wait(
            &stack.deps,
            DontWaitRequest {
                session_id,
                by: None,
            },
        )
        .await
        .unwrap();
        let told = async {
            while ends(&stack).len() == before {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let told = tokio::time::timeout(Duration::from_secs(10), told).await;
        told.expect("the end is told once more");
        assert_eq!(ends(&stack)[before..], [(json!(turn), json!(true), false)]);
        let statuses = stack.calls("session::set-status");
        let statuses: Vec<_> = statuses[said..].iter().map(|s| &s["status"]).collect();
        assert_eq!(statuses, ["working", "error"]);
    }

    // One that observes something too is not over with its wait.
    let stack = Stack::new().await;
    let mut parked = failed_at_limit("s1", "t1");
    let mut say = async |finished: bool| {
        parked.exchange_finished = finished;
        let turn = crate::child_report::ChildTurn::Iii(Box::new(parked.clone()));
        crate::child_report::say_over(&stack.deps, &turn).await;
        // Answered only once the event before it has arrived.
        put_turn(&stack, &parked).await;
        ends(&stack).len()
    };
    assert_eq!(say(false).await, 0);
    assert_eq!(say(true).await, 1);
}

// Prevents: a setting that says on and a chat that stays put, a deleted chat that
// leaves its wait behind, and a wait that nobody hears of after a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_that_is_away_for_a_moment_loses_nothing() {
    let stack = agent().await;
    set_carry_on(&stack.deps, false).await;
    let turn = hit(&stack).await;
    set_carry_on(&stack.deps, true).await;
    let writes = |fail| stack.data.lock().unwrap().fail_limit_swap = fail;
    writes(true);
    assert!(setting_changed(&stack.deps, true).await.is_err());
    writes(false);
    setting_changed(&stack.deps, true).await.unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));

    // A harness that starts knows of no chat before it has read them.
    let mut deps = stack.deps.clone();
    deps.limit_waits = LimitWaits::default();
    stack.data.lock().unwrap().fail_scope = Some(SCOPE);
    recover(&deps).await;
    assert!(
        waiting(&deps, "s1", &turn, TurnStatus::Failed)
            .await
            .is_err(),
        "not: it is over"
    );
    stack.data.lock().unwrap().fail_scope = None;
    assert!(
        waiting(&deps, "s1", &turn, TurnStatus::Failed)
            .await
            .unwrap()
            .is_some()
    );
    recover(&deps).await;
    assert!(
        !deps.limit_waits.has("s2"),
        "and then it reads no other chat's"
    );

    writes(true);
    assert!(forget(&stack.deps, "s1").await.is_err());
    writes(false);
    forget(&stack.deps, "s1").await.unwrap();
    assert_eq!(state(&stack).await, None);
}

// Prevents: a stop pressed while the answer is just failing at the limit, which
// finds no turn to stop and no wait yet, and a chat that starts hours later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_comes_while_the_turn_ends_at_the_limit_counts() {
    let stack = agent().await;
    let turn = start(&stack, "hello").await;
    let ending = stack.deps.locks.guard("s1").await;
    let deps = stack.deps.clone();
    let stop = tokio::spawn(async move {
        crate::functions::stop::handle(&deps, stop_req(None))
            .await
            .unwrap()
    });
    let waits = async {
        while !stack.deps.locks.wanted("s1") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let waits = tokio::time::timeout(Duration::from_secs(10), waits).await;
    waits.expect("the stop waits for the turn's end");
    let resets_at_ms = u64::try_from(AgentMessage::now_ms() + HOUR).ok();
    let end = TurnEnd {
        status: TurnStatus::Failed,
        reason: Some("usage limit".into()),
        result_error: None,
        error_notice: None,
        context: None,
        harness_ended: false,
        failure: Some(limit_failure(resets_at_ms)),
        phase: None,
        detail: None,
        undelivered: false,
        refused: false,
    };
    finalize_locked(&stack.deps, "s1", &turn, end)
        .await
        .unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));
    drop(ending);
    stop.await.unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Off));

    // In iii's loop a stop waits for no lock: the end reads that it came.
    let stack = Stack::new().await;
    set_carry_on(&stack.deps, true).await;
    let cancels = &stack.deps.cancels;
    cancels.note_stop("s1", cancels.tick(None), None);
    turn_ended(&stack.deps, &failed_at_limit("s1", "t1")).await;
    assert_eq!(state(&stack).await, Some(WaitState::Off));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_setting_reaches_the_chats_that_stand_at_a_limit() {
    let stack = agent().await;
    set_carry_on(&stack.deps, false).await;
    hit(&stack).await;
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    setting_changed(&stack.deps, true).await.unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));
    setting_changed(&stack.deps, false).await.unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    // One whose limit is back already does not start by it.
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.shown.resets_at_ms = Some(AgentMessage::now_ms() - 1);
        Ok(Some(wait))
    })
    .await
    .unwrap();
    setting_changed(&stack.deps, true).await.unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Off));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_functions_answer_what_the_chat_does() {
    let stack = agent().await;
    let dont = || {
        let session_id = "s1".to_string();
        dont_wait(
            &stack.deps,
            DontWaitRequest {
                session_id,
                by: None,
            },
        )
    };
    let carry = |turn_id: &str| {
        let (session_id, turn_id) = ("s1".to_string(), turn_id.to_string());
        let request = CarryOnRequest {
            session_id,
            turn_id,
        };
        carry_on(&stack.deps, request)
    };
    let code = |error: crate::error::HarnessError| error.rejected_code().unwrap();
    assert_eq!(dont().await.unwrap(), None);
    assert_eq!(code(carry("t").await.unwrap_err()), "limit_changed");

    let turn = hit(&stack).await;
    let waits = stored(&stack, "s1").await.unwrap().shown;
    let said = status(&stack).await.unwrap();
    assert_eq!(Some(said.until_ms), waits.resets_at_ms);
    assert!(said.provider_named);
    let off = dont().await.unwrap();
    assert_eq!(status(&stack).await, None, "the failure is the end");
    assert_eq!(off.as_ref().unwrap().state, WaitState::Off);
    assert_eq!(dont().await.unwrap(), off, "safe to repeat");
    let listed = list(&stack.deps, LimitsListRequest::default())
        .await
        .unwrap();
    assert_eq!(listed.waits, [off.unwrap()]);
    let other = LimitsListRequest {
        session_id: Some("s2".into()),
    };
    assert!(list(&stack.deps, other).await.unwrap().waits.is_empty());

    assert_eq!(code(carry("old").await.unwrap_err()), "limit_changed");
    carry(&turn).await.unwrap();
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.shown.resets_at_ms = Some(AgentMessage::now_ms() - 1);
        Ok(Some(wait))
    })
    .await
    .unwrap();
    assert_eq!(code(carry(&turn).await.unwrap_err()), "limit_is_back");
}

// Prevents: a chat that stands at its limit for good, because the message that
// was to follow could not start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_limit_counts_when_the_message_behind_it_cannot_start() {
    let stack = agent().await;
    let turn = start(&stack, "hello").await;
    start(&stack, "and this").await;
    stack.data.lock().unwrap().fail_append = true;
    let mut body = at_limit(AgentMessage::now_ms() + HOUR);
    body["session_id"] = json!("s1");
    body["turn_id"] = json!(turn);
    body["kind"] = json!("completed");
    assert!(report(&stack.deps, report_req(body)).await.is_err());
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));
}

// Prevents: a promise a harness can't keep.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_without_retry_only_says_when_the_limit_is_back() {
    let stack = agent().await;
    describe(&stack, json!({ "stop": true }));
    let turn_id = hit(&stack).await;
    let wait = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!((wait.state, wait.can_carry_on), (WaitState::Off, false));
    let asked = CarryOnRequest {
        session_id: "s1".into(),
        turn_id,
    };
    let refused = carry_on(&stack.deps, asked).await.unwrap_err();
    assert_eq!(
        refused.rejected_code().as_deref(),
        Some("unsupported_by_harness")
    );
}

// Prevents: a `/compact` that hits the limit, and then runs again for hours.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_compaction_at_the_limit_waits_for_nothing() {
    let stack = agent().await;
    let turn = start(&stack, "/compact").await;
    let resets = AgentMessage::now_ms() + HOUR;
    end(&stack, "s1", &turn, at_limit(resets)).await;
    assert_eq!(state(&stack).await, None);

    // One in a chat that already waits for an answer leaves it waiting.
    hit(&stack).await;
    let before = stored(&stack, "s1").await.unwrap().shown;
    let turn = start(&stack, "/compact").await;
    end(&stack, "s1", &turn, at_limit(resets + HOUR)).await;
    let after = stored(&stack, "s1").await.unwrap().shown;
    assert_eq!(
        (after.state, after.due_at_ms),
        (before.state, before.due_at_ms)
    );
    assert_eq!((after.turn_id, after.trying), (turn, None));

    // One the worker never took is what would start then: nothing does.
    let turn = start(&stack, "/compact").await;
    let mut refused = at_limit(resets);
    refused["undelivered"] = json!(true);
    end(&stack, "s1", &turn, refused).await;
    assert_eq!(state(&stack).await, None);
}

pub(super) fn failed_at_limit(session_id: &str, turn_id: &str) -> TurnRecord {
    let mut record = crate::types::turn::tests::record();
    record.session_id = session_id.into();
    record.turn_id = turn_id.into();
    record.status = TurnStatus::Failed;
    record.updated_at = AgentMessage::now_ms() + 1;
    record.exchange_finished = true;
    let resets_at_ms = u64::try_from(AgentMessage::now_ms() + HOUR).ok();
    record.failure = Some(limit_failure(resets_at_ms));
    record
}

pub(super) async fn put_turn(stack: &Stack, record: &TurnRecord) {
    crate::state::put_turn(&stack.deps.iii, record, 1000)
        .await
        .unwrap();
}

/// Lets a sub-agent's end reach the engine, where [`told`] counts it.
pub(super) async fn hear_ends(stack: &Stack) {
    crate::child_report::register(&stack.deps.iii, &stack.deps);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !stack.deps.iii.is_observed(crate::child_report::SOURCE_ID) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the report event's observer activates");
}

/// The end of a sub-agent was told `times` times, and is not told again.
pub(super) async fn told(stack: &Stack, times: usize) {
    let count = || stack.calls(crate::child_report::SOURCE_ID).len();
    for _ in 0..500 {
        if count() >= times {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count(), times);
}

/// What `harness::status` says of `s1`'s wait.
pub(super) async fn status(stack: &Stack) -> Option<WaitingForLimit> {
    let request = crate::functions::status::StatusRequest {
        session_id: "s1".into(),
        verbose: false,
    };
    let report = crate::functions::status::handle(&stack.deps, request)
        .await
        .unwrap()
        .unwrap();
    report.waiting_for_limit
}

// Prevents: a parent told at every refused try that its sub-agent failed, or
// never told that it no longer waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chat_above_hears_once_when_the_sub_agent_no_longer_waits() {
    let stack = agent().await;
    hear_ends(&stack).await;
    let link = crate::types::turn::ParentLink {
        session_id: "s1".into(),
        turn_id: "e_spawn_1".into(),
        function_call_id: "c1".into(),
    };
    crate::child_report::add_report(&stack.deps, &link, None, "c1", "Reader")
        .await
        .unwrap();
    let mut child = failed_at_limit("c1", "t_c1");
    child.display_parent_session_id = Some("s1".into());
    put_turn(&stack, &child).await;
    turn_ended(&stack.deps, &child).await;

    let id = crate::ids::child_report_binding_id("e_spawn_1", "c1");
    let held = crate::child_report::catch_up(&stack.deps, &id)
        .await
        .unwrap();
    assert!(!held.delivered, "{held:?}");
    assert!(stack.calls(TURN).is_empty());
    // Whether it waits can't be read: the report is not sent, and tried again.
    let fails = |scope| stack.data.lock().unwrap().fail_scope = scope;
    fails(Some(SCOPE));
    let unread = crate::child_report::catch_up(&stack.deps, &id).await;
    assert_eq!(unread.unwrap().gate.as_deref(), Some("store"));
    fails(None);
    told(&stack, 0).await;

    // The wait is over only once: a failed read then must not lose the report.
    fails(Some(crate::state::TURN_SCOPE));
    let session_id = "c1".to_string();
    dont_wait(
        &stack.deps,
        DontWaitRequest {
            session_id,
            by: None,
        },
    )
    .await
    .unwrap();
    told(&stack, 0).await;
    fails(None);
    told(&stack, 1).await;
    let heard = crate::child_report::catch_up(&stack.deps, &id)
        .await
        .unwrap();
    assert!(heard.delivered, "{heard:?}");
    assert!(
        crate::child_report::catch_up(&stack.deps, &id)
            .await
            .is_none()
    );
}

// Prevents: a schedule that names only its model waiting an hour for its next try, though
// somebody has signed in; and one tried again at any other provider's change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_sign_in_wakes_the_chats_that_wait_for_it() {
    let stack = agent().await;
    hit(&stack).await;
    let looks = async |over: Value, by: &str, op: &str| {
        let due = AgentMessage::now_ms() + HOUR;
        store::update(&stack.deps, "s1", |wait| {
            let mut wait = serde_json::to_value(wait.cloned().unwrap()).unwrap();
            wait["reason"] = json!("signed_out");
            wait["due_at_ms"] = json!(due);
            for field in ["harness", "provider", "model"] {
                wait[field] = over[field].clone();
            }
            Ok(Some(serde_json::from_value(wait).unwrap()))
        })
        .await
        .unwrap();
        sign_in_changed(&stack.deps, by, op).await;
        stored(&stack, "s1").await.unwrap().shown.due_at_ms.unwrap() < due
    };
    let wakes = async |over: Value, by: &str| looks(over, by, "register").await;
    let named = json!({ "provider": "openai", "model": "gpt" });
    // A look for its models says so only when it worked.
    for (outcome, looked) in [("authentication", false), ("success", true)] {
        stack.data.lock().unwrap().discovery = Some(outcome);
        assert_eq!(looks(named.clone(), "openai", "discovery").await, looked);
    }
    assert!(wakes(named.clone(), "openai").await);
    assert!(!wakes(named, "anthropic").await);
    let in_one = json!({ "model": "openai::gpt" });
    assert!(wakes(in_one.clone(), "openai").await);
    assert!(!wakes(in_one, "anthropic").await);
    // Only the model, and llm-router doesn't say whose it is.
    let model = json!({ "model": "gpt" });
    assert!(wakes(model.clone(), "openai").await);
    stack.data.lock().unwrap().picked_provider = Some("openai");
    assert!(wakes(model.clone(), "openai").await);
    assert!(!wakes(model, "anthropic").await);
    // Another agent's model is none of llm-router's.
    let agents = json!({ "harness": "agent", "model": "gpt" });
    assert!(!wakes(agents, "openai").await);
}

// Prevents: a chat that waits for ever, because the store was away as its turn ended, or
// wrote the wait and nobody heard of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_whose_write_failed_is_not_lost() {
    for wrote in [false, true] {
        let stack = agent().await;
        stack.data.lock().unwrap().limit_swap_errors = vec![wrote];
        let turn = hit(&stack).await;
        let wait = stored(&stack, "s1").await.unwrap().shown;
        assert_eq!((wait.state, wait.turn_id), (WaitState::Waiting, turn));
        assert!(stack.deps.limit_waits.has("s1"));
        let changed = stack.deps.limit_waits.changed.notified();
        let told = tokio::time::timeout(Duration::from_secs(5), changed).await;
        told.expect("the loop looks again");
        let says = async {
            let events = || stack.calls(ON_CHANGED_FN);
            while !events().iter().any(|event| event["wait"].is_object()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let says = tokio::time::timeout(Duration::from_secs(5), says).await;
        says.expect("whoever shows the chat hears of it");
    }
}

// Prevents: a run that whoever follows it waits for in vain, because the answer to the
// write that ended its wait got lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_whose_write_got_no_answer_is_told_all_the_same() {
    let stack = agent().await;
    let turn = hit(&stack).await;
    stack.data.lock().unwrap().limit_swap_errors = vec![true];
    crate::functions::stop::handle(&stack.deps, stop_req(None))
        .await
        .unwrap();
    assert_eq!(state(&stack).await, Some(WaitState::Off));
    let over = |end: &Value| end["turn_id"] == turn && end["terminal"] == true;
    let told = async {
        let ends = || stack.calls(crate::events::ON_TURN_COMPLETED_FN);
        while !ends().iter().any(over) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let told = tokio::time::timeout(Duration::from_secs(10), told).await;
    told.expect("the end is told");
}

// Prevents: a chat that starts again hours after somebody ended its wait, because the
// answer to the write that dropped it got lost, and it looked like a new one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_that_is_over_stays_over_when_its_write_got_no_answer() {
    let stack = agent().await;
    let away = json!({ "status": "failed", "reason": "it is down",
        "failure": { "code": "llm.transient", "retryable": true } });
    let sent = crate::functions::ext_turn::tests::request(json!({
        "session_id": "s1", "message": "every morning", "options": { "carry_on": true } }));
    let sent = crate::functions::send::handle(&stack.deps, sent).await;
    end(&stack, "s1", &sent.unwrap().turn_id, away.clone()).await;
    came(&stack, "s1", 0).await;
    let retry = crate::accounts::RetryRequest {
        session_id: "s1".into(),
        report_to_parent: None,
    };
    crate::accounts::retry_locked(&stack.deps, &retry, Trier::Harness)
        .await
        .unwrap();
    // While it tries, somebody says not to wait.
    let session_id = "s1".to_string();
    let stop = DontWaitRequest {
        session_id,
        by: None,
    };
    dont_wait(&stack.deps, stop).await.unwrap();
    stack.data.lock().unwrap().limit_swap_errors = vec![true];
    let turn = stack.record("s1").await.turn_id;
    end(&stack, "s1", &turn, away).await;
    assert!(stack.data.lock().unwrap().limit_swap_errors.is_empty());
    assert!(stored(&stack, "s1").await.is_none());
}
