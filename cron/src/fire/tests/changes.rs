use super::*;

fn looks(harness: &Harness) -> usize {
    harness
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| call.function_id == HARNESS_STATUS_FN)
        .count()
}

#[tokio::test(start_paused = true)]
async fn a_turn_ending_does_not_answer_for_the_prompt_in_the_queue() {
    let mut harness = Harness::queueing(
        Some(false),
        &[
            json!({"turn_id": "earlier", "status": "running"}),
            json!({"turn_id": "ours", "status": "completed"}),
        ],
    );
    harness.sends.as_mut().unwrap()["turn_id"] = json!("earlier");
    let saved = schedule(Some("ours"), None);
    let mut run = std::pin::pin!(run(&harness, &saved));
    let moment = Duration::from_millis(100);
    assert!(tokio::time::timeout(moment, &mut run).await.is_err());
    harness
        .changes
        .signal("elsewhere", crate::chats::TURN_COMPLETED);
    assert!(tokio::time::timeout(moment, &mut run).await.is_err());
    assert_eq!(looks(&harness), 0);

    // The earlier turn's completion can arrive before status catches up.
    harness.changes.signal("ours", crate::chats::TURN_COMPLETED);
    assert!(tokio::time::timeout(moment, &mut run).await.is_err());
    assert_eq!(looks(&harness), 1);
    assert!(harness.taken_back().is_empty());

    // The next completion was lost. Follow the message out of the queue.
    let from = Instant::now();
    assert_eq!(run.await, Outcome::Ok);
    assert!(from.elapsed() < FIRST_LOOK + moment);
    assert_eq!(harness.taken_back().len(), 1);
    assert_eq!(looks(&harness), 3);
}

#[tokio::test(start_paused = true)]
async fn changes_during_send_and_during_a_look_are_not_lost_or_counted_twice() {
    let harness = Harness {
        slow: Duration::from_secs(1),
        ..Harness::with(&[
            json!({"status": "running"}),
            json!({"status": "running"}),
            json!({"status": "completed"}),
        ])
    };
    let saved = schedule(Some("chat"), None);
    let mut run = std::pin::pin!(run(&harness, &saved));
    let second = Duration::from_secs(1);
    assert!(tokio::time::timeout(second / 2, &mut run).await.is_err());
    harness.changes.signal("chat", crate::chats::TURN_COMPLETED);
    assert!(tokio::time::timeout(second, &mut run).await.is_err());
    assert_eq!(looks(&harness), 1);
    for _ in 0..100 {
        harness.changes.signal("chat", crate::chats::TURN_COMPLETED);
    }
    assert!(tokio::time::timeout(second * 2, &mut run).await.is_err());
    assert_eq!(looks(&harness), 2);
    harness.changes.signal("chat", crate::chats::TURN_COMPLETED);
    assert_eq!(
        tokio::time::timeout(second * 2, run).await.unwrap(),
        Outcome::Ok
    );
    assert_eq!(looks(&harness), 3);
}

#[tokio::test(start_paused = true)]
async fn half_an_hour_without_events() {
    let harness = Harness::with(&[json!({"status": "running"})]);
    let saved = schedule(None, None);
    let mut run = std::pin::pin!(run(&harness, &saved));
    let half_hour = Duration::from_secs(30 * 60);
    assert!(tokio::time::timeout(half_hour, &mut run).await.is_err());
    // 5, 15, 35 and 75 seconds, then once a minute.
    assert_eq!(looks(&harness), 32);
    *harness.statuses.lock().unwrap() = [json!({"status":"completed"})].into();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(60), run)
            .await
            .unwrap(),
        Outcome::Ok
    );
}

#[tokio::test(start_paused = true)]
async fn the_last_look_is_before_the_deadline() {
    let mut saved = schedule(None, None);
    saved.timeout_ms = 30 * 60 * 1000;
    let harness = Harness::with(&[json!({"status": "running"})]);
    let start = Instant::now();
    let outcome = run(&harness, &saved).await;
    assert!(matches!(outcome, Outcome::Failed(_)));
    assert_eq!(start.elapsed(), Duration::from_secs(30 * 60));
    // 31 looks through 28:15, then nine closer together as time runs out.
    assert_eq!(looks(&harness), 40);
}

/// Prevents: a run over while the chat's next turn is just about to start,
/// because two events came right behind each other.
#[tokio::test(start_paused = true)]
async fn the_second_look_at_a_turn_that_is_over_keeps_its_distance() {
    let old = json!({ "observer_id": "o1", "created_at": 1 });
    let over = json!({
        "status": "completed", "turn_id": "t-1", "observing": true, "observers": [old],
    });
    let harness = Harness::with(&[over]);
    let saved = schedule(Some("chat"), None);
    let mut run = std::pin::pin!(run(&harness, &saved));
    let moment = Duration::from_millis(100);
    assert!(tokio::time::timeout(moment, &mut run).await.is_err());
    harness.changes.signal("chat", crate::chats::TURN_COMPLETED);
    assert!(tokio::time::timeout(moment, &mut run).await.is_err());
    harness.changes.signal("chat", crate::chats::TURN_COMPLETED);
    let nearly = FIRST_LOOK - 3 * moment;
    assert!(tokio::time::timeout(nearly, &mut run).await.is_err());
    let outcome = tokio::time::timeout(3 * moment, run).await;
    assert_eq!(outcome.unwrap(), Outcome::Ok);
}
