//! Whose words a turn goes by ([`TurnRecord::by_person`]), as each call of its
//! agent says it (`clients::engine::TURN_STAMP`), on the fake engine.

use super::*;
use crate::state::QueuedMessage;

const PERSON: Option<bool> = Some(true);
const OTHER: Option<bool> = Some(false);
/// An observer's fire, a sub-agent's report.
const NOTICE: Option<bool> = None;

async fn go_by(deps: &Deps, by_person: bool) {
    let mut turn = stored(deps).await;
    turn.by_person = by_person;
    crate::state::put_turn(&deps.iii, &turn, 1_000)
        .await
        .unwrap();
}

async fn stored(deps: &Deps) -> TurnRecord {
    let turn = crate::state::get_turn_unhydrated(&deps.iii, "s", 1_000).await;
    turn.unwrap().unwrap()
}

/// Messages that wait for the turn, in this order.
async fn wait(deps: &Deps, rows: &[Option<bool>]) {
    for (at, by_person) in rows.iter().enumerate() {
        let row = QueuedMessage {
            // Unlike those of another call: a row is written by its id.
            id: format!("q_{at}_{}", uuid::Uuid::new_v4()),
            session_id: "s".into(),
            message: AgentMessage::user_text("Deploy the fix"),
            entry_id: format!("e_q_{at}"),
            origin: None,
            channel: None,
            written_at: None,
            by_person: *by_person,
            turn_opts: None,
            voice: None,
            queued_at: at as i64 + 1,
        };
        crate::state::enqueue_message(&deps.iii, &row, 1_000)
            .await
            .unwrap();
    }
}

/// What the call to `test::hold` says of its turn.
fn marks(calls: &[(String, Value)]) -> Vec<&Value> {
    let of_hold = |(function, _): &&(String, Value)| function == "metadata of test::hold";
    let marks = calls.iter().filter(of_hold);
    marks.map(|(_, marks)| &marks["__harness_turn"]).collect()
}

/// What the hook before the step says of its turn.
fn heard(calls: &[(String, Value)]) -> Vec<&Value> {
    let of_hook = |(function, _): &&(String, Value)| function == "harness::hook::on-pre-generate";
    calls
        .iter()
        .filter(of_hook)
        .map(|(_, input)| &input["by_person"])
        .collect()
}

/// The step reads everything from the stored record, as after a restart, and what waited in the queue.
/// Who hears it before the agent (`harness::hook::on-pre-generate`) is told the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_call_says_whose_words_came_last() {
    let cases: [(bool, &[Option<bool>], &str); 8] = [
        (true, &[], "person"),
        (false, &[], "other"),
        // In the middle of a turn: the person's words count, somebody else's end theirs.
        (false, &[PERSON], "person"),
        (true, &[OTHER], "other"),
        (true, &[OTHER, PERSON], "person"),
        (false, &[PERSON, OTHER], "other"),
        // A notice has nobody's.
        (true, &[NOTICE], "person"),
        (false, &[NOTICE], "other"),
    ];
    for (before, rows, says) in cases {
        let reply = hold_reply()["message"].clone();
        let hears = json!({"harness::hook::on-pre-generate": {"decision": "continue"}});
        let (result, calls, turn) = run_on_fake_engine(
            json!({}),
            json!([]),
            Some(reply),
            hears,
            |deps| async move {
                go_by(&deps, before).await;
                wait(&deps, rows).await;
                step_one(deps).await
            },
        )
        .await;
        assert_eq!(result.unwrap().next_step, Some(2), "{before} {rows:?}");
        assert_eq!(marks(&calls), [says], "{before} {rows:?}");
        let by_person = says == "person";
        assert_eq!(turn["by_person"] == true, by_person, "{before} {rows:?}");
        assert_eq!(heard(&calls), [by_person], "{before} {rows:?}");
    }
}

/// What joins the turn while its model request is in flight is on the record too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_that_join_during_generation_stay_known() {
    let reply = hold_reply()["message"].clone();
    let joins = json!({ "during_generate": { "by_person": true } });
    let (result, _, turn) = generate_observed(reply, joins).await;
    assert_eq!(result.unwrap().next_step, Some(2));
    assert_eq!(turn["by_person"], true);
}

/// A call that waits for the person's OK is the one they were asked about: it
/// goes by the words it was made by, whatever is written meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_released_from_a_hold_goes_by_the_words_it_was_made_by() {
    for (made, meanwhile, says) in [(true, false, "person"), (false, true, "other")] {
        // The step that makes the call, which a gate holds.
        let gate =
            json!({"harness::hook::on-pre-call": {"decision": "hold", "held_by": "test::gate"}});
        let reply = hold_reply()["message"].clone();
        let (result, calls, turn) =
            run_on_fake_engine(json!({}), json!([]), Some(reply), gate, |deps| async move {
                go_by(&deps, made).await;
                step_one(deps).await
            })
            .await;
        assert_eq!(result.unwrap().status, TurnStatus::AwaitingFunctions);
        assert!(marks(&calls).is_empty(), "it waits");
        let held = turn["calls"].clone();
        assert_eq!(held["call_hold"]["state"], "pending");

        // The person's OK, by then with other words on the turn.
        let (released, calls, _) =
            run_on_fake_engine(held, json!([]), None, json!({}), |deps| async move {
                go_by(&deps, meanwhile).await;
                crate::deferred::resolve(&deps, resolve_request("call_hold", "execute")).await
            })
            .await;
        assert!(released.unwrap().resolved);
        assert_eq!(marks(&calls), [says]);
    }
}

/// What waited as the turn ended opens the next one, which goes by it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_turn_goes_by_the_words_that_open_it() {
    let cases: [(bool, &[Option<bool>], bool); 7] = [
        (false, &[PERSON], true),
        (true, &[OTHER], false),
        // An observer or a sub-agent began it, however the one before did.
        (true, &[NOTICE], false),
        (false, &[PERSON, NOTICE], true),
        (true, &[NOTICE, OTHER], false),
        (true, &[PERSON, OTHER], false),
        (false, &[OTHER, PERSON], true),
    ];
    for failed in [false, true] {
        for (before, rows, by_person) in cases {
            let (next, ..) =
                run_on_fake_engine(json!({}), json!([]), None, json!({}), |deps| async move {
                    go_by(&deps, before).await;
                    wait(&deps, rows).await;
                    let mut turn = stored(&deps).await;
                    let session = deps.session().await;
                    let ended = match failed {
                        true => {
                            finalize_failed(&deps, &session, &mut turn, "boom", INTERNAL_FAILURE)
                                .await
                        }
                        false => finalize_completed(&deps, &session, &mut turn, None).await,
                    };
                    assert!(ended.unwrap().status.is_terminal());
                    stored(&deps).await
                })
                .await;
            assert_ne!(next.turn_id, "t1", "another turn began");
            assert_eq!(next.by_person, by_person, "{failed} {before} {rows:?}");
        }
    }
}

/// The second look at the queue, once the turn is over, adds to the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notice_that_comes_late_leaves_the_persons_words() {
    for (late, by_person) in [(NOTICE, true), (OTHER, false)] {
        let (turn, ..) =
            run_on_fake_engine(json!({}), json!([]), None, json!({}), |deps| async move {
                let session = deps.session().await;
                let mut turn = stored(&deps).await;
                for row in [PERSON, late] {
                    wait(&deps, &[row]).await;
                    turn.continues |=
                        drain_queued_best_effort(&deps, &session, &mut turn, None).await;
                }
                turn
            })
            .await;
        assert!(turn.continues);
        assert_eq!(turn.by_person, by_person, "{late:?}");
    }
}
