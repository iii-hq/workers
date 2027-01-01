//! Several form requests can arrive together. The last, unsupported
//! request tells the test that the worker read all preceding ones.

use super::*;

async fn questions(count: usize, extra: Vec<Value>, end: bool) -> Started {
    let mut raw: Vec<_> = (1..=count)
        .map(|i| raw_question(&format!("e{i}"), Some("fake-1")))
        .collect();
    raw.extend(extra);
    raw.push(url_question("marker"));
    let mut step = json!({"raw":raw,"then":"stall"});
    if end {
        step["then"] = json!("end");
        step["delay_ms"] = json!(500);
        step["updates"] = json!([cancel_request("other")]);
    }
    let s = boot(json!({"prompts":[step]}), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(answer_to(&s, "marker").await, cancel());
    assert_eq!(calls_to(&s, OPEN).len(), 1);
    s
}

async fn choose(s: &Started, n: usize, choice: &str) {
    let id = format!("q_t1_{n}");
    has_entry(s, &format!("e_t1_{id}")).await;
    let req = json!({"question_id": id, "answers": [{"header": "DB", "choice": choice}]});
    assert_eq!(answer(s, req).await, json!({"delivered":true}));
    assert_eq!(
        answer_to(s, &format!("e{n}")).await,
        accept(json!({"question_0":choice}))
    );
}

#[tokio::test]
async fn the_next_question_waits_for_its_own_card_and_answer() {
    let s = questions(2, vec![], false).await;
    assert!(s.log().iter().all(|f| f["id"] != "e2"));
    choose(&s, 1, "Postgres").await;
    let second = opened(&s, 2).await;
    assert_eq!(second, "q_t1_2");
    assert_eq!(
        answer(&s, pick(json!([{"header":"DB","choice":"Postgres"}]))).await,
        json!({"delivered":false})
    );
    choose(&s, 2, "Redis").await;
    assert!(entry(&s, "e_t1_unshown_2").is_none());
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn stop_and_the_end_of_a_turn_cancel_every_waiting_form() {
    for end in [false, true] {
        let s = questions(3, vec![], end).await;
        if !end {
            cancel_turn(&s).await;
        }
        let status = if end { "completed" } else { "cancelled" };
        assert_eq!(s.completed("s1", "t1").await["status"], status);
        for id in ["e1", "e2", "e3"] {
            assert_eq!(answer_to(&s, id).await, cancel());
            assert_eq!(s.log().iter().filter(|f| f["id"] == id).count(), 1);
        }
        assert_eq!(calls_to(&s, OPEN).len(), 1);
        assert_eq!(
            calls_to(&s, WITHDRAW),
            [json!({"session_id":"s1","question_id":"q_t1_1"})]
        );
    }
}

#[tokio::test]
async fn a_request_taken_back_while_waiting_gets_no_card() {
    let s = questions(3, vec![cancel_request("e2")], false).await;
    assert_eq!(answer_to(&s, "e2").await, cancel());
    choose(&s, 1, "Redis").await;
    choose(&s, 3, "Postgres").await;
    assert_eq!(calls_to(&s, OPEN).len(), 2);
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn a_fifth_waiting_form_is_cancelled_with_a_notice() {
    let s = questions(6, vec![], false).await;
    assert_eq!(answer_to(&s, "e6").await, cancel());
    has_entry(&s, "e_t1_unshown_6").await;
    for i in 1..=5 {
        choose(&s, i, "Redis").await;
    }
    assert_eq!(calls_to(&s, OPEN).len(), 5);
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn a_waiting_form_that_fails_to_open_does_not_block_the_next_one() {
    let s = questions(3, vec![], false).await;
    s.host.answer_with(OPEN, |p| {
        if p["question_id"] == "q_t1_2" {
            Err("could not open".into())
        } else {
            Ok(p.clone())
        }
    });
    choose(&s, 1, "Postgres").await;
    assert_eq!(answer_to(&s, "e2").await, cancel());
    has_entry(&s, "e_t1_unshown_2").await;
    choose(&s, 3, "Redis").await;
    cancel_turn(&s).await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}
