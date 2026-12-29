use super::*;

fn starting_fresh(mut definition: Definition) -> Definition {
    let Work::Agent { agent } = &mut definition.target else {
        unreachable!()
    };
    agent.each_run = EachRun::FreshSession;
    definition
}

fn own() -> Definition {
    starting_fresh(schedule(None, None))
}

fn messages(harness: &Harness) -> Vec<Value> {
    harness
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| matches!(call.function_id.as_str(), HARNESS_SEND_FN | fresh::START))
        .map(|call| call.payload.clone())
        .collect()
}

fn done() -> Harness {
    Harness::with(&[json!({ "status": "completed" })])
}

#[tokio::test(start_paused = true)]
async fn only_an_existing_chat_starts_fresh_before_its_prompt() {
    let first = Harness {
        chat: Some(Value::Null),
        ..done()
    };
    assert_eq!(run(&first, &own()).await, Outcome::Ok);
    assert_eq!(messages(&first).len(), 1);
    let prompt = first.sent_but_for_the_time();
    assert_eq!(prompt["session_id"], "cron-s1");
    assert_eq!(prompt["message"], "Look at the failed runs");
    assert_eq!(
        first.calls.lock().unwrap()[0].payload,
        json!({ "function_id": "harness::schedules::start_fresh", "namespace": "jobs" })
    );
    for cleared in [true, false] {
        let harness = Harness {
            clear: Ok(json!({ "cleared": cleared })),
            ..done()
        };
        assert_eq!(run(&harness, &own()).await, Outcome::Ok);
        let sent = messages(&harness);
        assert_eq!(sent.len(), 2);
        assert_eq!(
            sent[0],
            json!({ "session_id": "cron-s1", "schedule_id": "s1" })
        );
        assert_eq!(sent[1], harness.sent());
        assert_eq!(harness.sent_but_for_the_time(), prompt);
    }
}

#[tokio::test(start_paused = true)]
async fn missing_or_uncertain_support_sends_nothing_even_on_the_first_run() {
    let failed = Outcome::Failed("this harness can't start a fresh session in a chat yet; update it, or have each run start a new chat".into());
    let mut wrong = done().info.unwrap();
    wrong["namespace"] = json!("default");
    let mut old = done().info.unwrap();
    old["function_id"] = json!("harness::send");
    for info in [None, Some(wrong), Some(old)] {
        let harness = Harness {
            info,
            chat: Some(Value::Null),
            ..done()
        };
        assert_eq!(run(&harness, &own()).await, failed);
        assert!(messages(&harness).is_empty());
    }
    for chat in [
        None,
        Some(json!({})),
        Some(json!({ "meta": { "session_id": "other" } })),
    ] {
        let harness = Harness { chat, ..done() };
        assert_eq!(run(&harness, &own()).await, failed);
        assert!(messages(&harness).is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn a_move_checks_the_chat_again_and_only_retries_the_prompt() {
    let definition = starting_fresh(in_claude_code(None));
    let chat = |id| Some(json!({ "meta": { "session_id": "cron-s1-claude-code", "harness": id } }));
    let mut harness = Harness {
        chat: chat("claude-code"),
        ..done()
    };
    assert_eq!(run(&harness, &definition).await, Outcome::Ok);
    assert_eq!(messages(&harness).len(), 2);
    harness.chat = chat("acp-codex");
    harness.clear =
        Err(r#"{"code":"clear_refused","reason":"not_clearable","message":"Start a new chat."}"#);
    assert_eq!(
        run(&harness, &definition).await,
        Outcome::Failed("Start a new chat.".into())
    );
    assert_eq!(messages(&harness).len(), 3);
    harness.clear = Ok(json!({ "cleared": true }));
    harness.chat = chat("iii");
    harness.moved = true;
    assert_eq!(run(&harness, &definition).await, Outcome::Ok);
    let sent = messages(&harness);
    assert_eq!(sent.len(), 6);
    assert_eq!(
        sent[3],
        json!({ "session_id": "cron-s1-claude-code", "schedule_id": "s1" })
    );
    assert_eq!(sent[4]["message"], sent[5]["message"]);
    assert!(sent[5].get("harness").is_none());
}

#[tokio::test(start_paused = true)]
async fn a_refusal_stops_at_the_message_that_failed() {
    let refused = Harness {
        clear: Err(
            r#"harness/rejected: {"code":"clear_refused","message":"Answer first.","reason":"open_card"}"#,
        ),
        ..done()
    };
    assert_eq!(
        run(&refused, &own()).await,
        Outcome::Failed("Answer first.".into())
    );
    assert_eq!(
        messages(&refused),
        [json!({ "session_id": "cron-s1", "schedule_id": "s1" })]
    );
    let read_only = Harness {
        clear: Err(
            r#"{"code":"clear_refused","reason":"not_clearable","message":"This chat is read-only."}"#,
        ),
        ..done()
    };
    assert_eq!(
        run(&read_only, &own()).await,
        Outcome::Failed("This chat is read-only.".into())
    );
    assert_eq!(messages(&read_only).len(), 1);
    let unclear = Harness {
        clear: Ok(json!({ "accepted": true })),
        ..done()
    };
    assert!(matches!(run(&unclear, &own()).await, Outcome::Failed(_)));
    assert_eq!(messages(&unclear).len(), 1);
    let refused = Harness {
        sends: Err("no model"),
        ..done()
    };
    assert_eq!(
        run(&refused, &own()).await,
        Outcome::Failed("INVALID_REQUEST: no model".into())
    );
    assert_eq!(messages(&refused).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn only_taking_back_the_prompt_also_asks_for_the_waiting_reset() {
    for (removed, id, count) in [
        (true, Some("clear"), 2),
        (false, Some("clear"), 1),
        (true, None, 1),
    ] {
        let mut definition = own();
        definition.timeout_ms = 10_000;
        let harness = Harness {
            clear: Ok(json!({ "cleared": false, "queued": true, "entry_id": id })),
            ..Harness::queueing(Some(removed), &[json!({ "status": "running" })])
        };
        let outcome = run(&harness, &definition).await;
        let taken = harness.taken_back();
        assert_eq!(taken.len(), count);
        assert_eq!(taken[0]["entry_id"], "e_q_1");
        if count == 2 {
            // The reset's withdrawal fails. The prompt's result stands.
            assert_eq!(taken[1]["entry_id"], "clear");
            assert_eq!(
                outcome,
                Outcome::Failed(
                    "the prompt was not started: its chat was still busy after 10 s".into()
                )
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_queued_reset_does_not_make_the_prompt_a_waiting_one() {
    let harness = Harness {
        clear: Ok(json!({ "cleared": false, "queued": true, "entry_id": "clear" })),
        ..done()
    };
    assert_eq!(run(&harness, &own()).await, Outcome::Ok);
    assert!(harness.taken_back().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_line_before_a_quiet_prompt_is_not_another_message() {
    let status = json!({ "status": "completed", "turn_id": "t-1" });
    for (after, expected) in [
        (nothing(), Outcome::Quiet),
        (
            vec![
                says("user", "And the mail?"),
                says("assistant", "Nothing to report."),
            ],
            Outcome::Ok,
        ),
    ] {
        let harness = Harness {
            before: vec![
                says("user", "Yesterday"),
                json!({
                    "custom": { "custom_type": "compaction", "data": { "cleared": true, "summary": "" } }
                }),
            ],
            ..answering(json!({}), &status, after)
        };
        assert_eq!(run(&harness, &quietly(own())).await, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn checking_and_clearing_spend_the_runs_time() {
    let mut definition = own();
    definition.timeout_ms = 10_000;
    let harness = Harness {
        slow: Duration::from_secs(4),
        ..done()
    };
    let start = Instant::now();
    assert_eq!(
        run(&harness, &definition).await,
        Outcome::Failed("no answer after 10 s".into())
    );
    assert_eq!(start.elapsed(), Duration::from_secs(10));
    assert_eq!(
        messages(&harness),
        [json!({ "session_id": "cron-s1", "schedule_id": "s1" })]
    );
}
