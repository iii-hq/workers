use super::*;

fn starting_fresh(mut definition: Definition) -> Definition {
    let Work::Agent { agent } = &mut definition.target else {
        unreachable!()
    };
    agent.each_run = Some(EachRun::FreshSession);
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
        chat_answer: Some(Ok(Value::Null)),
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
async fn an_uncertain_answer_is_not_advice_to_update() {
    let mut wrong = done().info.unwrap();
    wrong["namespace"] = json!("default");
    let mut old = done().info.unwrap();
    old["function_id"] = json!("harness::send");
    for harness in [
        Harness {
            info: Some(wrong),
            ..done()
        },
        Harness {
            info: Some(old),
            ..done()
        },
        Harness {
            chat_answer: Some(Ok(json!({}))),
            ..done()
        },
        Harness {
            chat_answer: Some(Ok(json!({ "meta": { "session_id": "other" } }))),
            ..done()
        },
    ] {
        let Outcome::Failed(why) = run(&harness, &own()).await else {
            panic!("expected failure")
        };
        assert!(!why.contains("update"), "{why}");
        assert!(messages(&harness).is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_or_connection_keeps_its_reason() {
    for harness in [
        Harness {
            info: None,
            ..done()
        },
        Harness {
            chat_answer: Some(Err(Error::Timeout)),
            ..done()
        },
    ] {
        assert_eq!(
            run(&harness, &own()).await,
            Outcome::Failed("no answer after 10 s".into())
        );
        assert!(messages(&harness).is_empty());
    }
    let offline = Harness {
        offline: true,
        ..done()
    };
    assert_eq!(
        run(&offline, &own()).await,
        Outcome::Interrupted("the engine is not there".into())
    );
    assert!(messages(&offline).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_first_run_in_another_harness_checks_clear_before_sending() {
    let mut definition = starting_fresh(in_claude_code(None));
    let first = || Harness {
        chat_answer: Some(Ok(Value::Null)),
        ..done()
    };
    let harness = first();
    assert_eq!(run(&harness, &definition).await, Outcome::Ok);
    assert_eq!(messages(&harness), [harness.sent()]);
    assert_eq!(harness.sent()["harness"], "claude-code");

    let Work::Agent { agent } = &mut definition.target else {
        unreachable!()
    };
    agent.harness = Some("acp-codex".into());
    let harness = first();
    assert_eq!(run(&harness, &definition).await, Outcome::Failed(
        "this harness can't start a fresh session in a chat yet; update it, or have each run start a new chat".into()
    ));
    assert!(messages(&harness).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_move_checks_the_chat_again_and_only_retries_the_prompt() {
    let definition = starting_fresh(in_claude_code(None));
    let chat = |id| {
        Some(Ok(
            json!({ "meta": { "session_id": "cron-s1-claude-code", "harness": id } }),
        ))
    };
    let mut harness = Harness {
        chat_answer: chat("claude-code"),
        ..done()
    };
    assert_eq!(run(&harness, &definition).await, Outcome::Ok);
    assert_eq!(messages(&harness).len(), 2);
    harness.chat_answer = chat("acp-codex");
    harness.clear =
        Err(r#"{"code":"clear_refused","reason":"not_clearable","message":"Start a new chat."}"#);
    assert_eq!(
        run(&harness, &definition).await,
        Outcome::Failed("Start a new chat.".into())
    );
    assert_eq!(messages(&harness).len(), 3);
    harness.clear = Ok(json!({ "cleared": true }));
    harness.chat_answer = chat("iii");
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
    for answer in [
        json!({ "accepted": true }),
        json!({ "cleared": false, "queued": true }),
        json!({ "cleared": true, "busy": true }),
    ] {
        let unclear = Harness {
            clear: Ok(answer),
            ..done()
        };
        assert!(matches!(run(&unclear, &own()).await, Outcome::Failed(_)));
        assert_eq!(messages(&unclear).len(), 1);
    }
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
async fn a_busy_chat_is_asked_again_before_sending_one_prompt() {
    let harness = Harness {
        clear_busy: Mutex::new(2),
        ..done()
    };
    let started = Instant::now();
    assert_eq!(run(&harness, &own()).await, Outcome::Ok);
    // Without events, wait five then ten seconds, then five for the first look.
    assert_eq!(started.elapsed().as_secs(), 20);
    let sent = messages(&harness);
    let request = json!({ "session_id": "cron-s1", "schedule_id": "s1" });
    assert_eq!(
        sent,
        [request.clone(), request.clone(), request, harness.sent()]
    );
    assert!(harness.taken_back().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_chat_that_stays_busy_gets_no_prompt_or_queue_changes() {
    for seconds in [10, 12] {
        let mut definition = own();
        definition.timeout_ms = seconds * 1000;
        let harness = Harness {
            clear_busy: Mutex::new(usize::MAX),
            ..done()
        };
        let started = Instant::now();
        assert_eq!(
            run(&harness, &definition).await,
            Outcome::Failed(format!(
                "the prompt was not started: its chat was still busy after {seconds} s"
            ))
        );
        assert_eq!(started.elapsed(), Duration::from_secs(seconds));
        let calls = harness.calls.lock().unwrap();
        // Leave room for one last answer even on a short run.
        let tries: Vec<_> = calls
            .iter()
            .filter(|call| call.function_id == fresh::START)
            .collect();
        assert!(tries.len() > 2 && tries.len() < 10);
        let last = tries.last().unwrap().timeout;
        assert!(last > Duration::ZERO && last <= Duration::from_millis(250));
        assert!(calls.iter().all(|call| matches!(
            call.function_id.as_str(),
            FUNCTION_INFO_FN | "session::get" | fresh::START
        )));
    }
}

#[tokio::test(start_paused = true)]
async fn a_prompt_queued_after_the_reset_can_still_be_taken_back() {
    let mut definition = own();
    definition.timeout_ms = 10_000;
    let harness = Harness::queueing(Some(true), &[json!({ "status": "running" })]);
    assert!(matches!(
        run(&harness, &definition).await,
        Outcome::Failed(_)
    ));
    assert_eq!(
        harness.taken_back(),
        [json!({ "session_id": "cron-s1", "entry_id": "e_q_1" })]
    );
    assert_eq!(messages(&harness).len(), 2);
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

#[tokio::test(start_paused = true)]
async fn a_busy_send_repeats_neither_the_check_nor_the_reset() {
    let definition = quietly(starting_fresh(checked()));
    let empty = Harness {
        check: Ok(json!(false)),
        ..done()
    };
    assert_eq!(run(&empty, &definition).await, Outcome::NothingToDo(None));
    assert_eq!(empty.calls.lock().unwrap().len(), 1);

    for by_hand in [false, true] {
        let status = json!({ "status": "completed", "turn_id": "t-1" });
        let harness = Harness {
            check: Ok(json!({ "context": "Two orders" })),
            clear_busy: Mutex::new(1),
            busy: Mutex::new([1].into()),
            ..answering(json!({}), &status, nothing())
        };
        let firing = Firing {
            definition: &definition,
            authority: None,
            run_id: "r1",
            chat: Some("cron-s1"),
            scheduled_at: Utc::now().timestamp_millis(),
            waited: false,
            by_hand,
            newer: &|_| None,
            on_carried: &|_| (),
        };
        assert_eq!(firing.run(&harness).await, Outcome::Quiet);
        let calls = harness.calls.lock().unwrap();
        let steps: Vec<_> = calls
            .iter()
            .map(|c| c.function_id.as_str())
            .filter(|id| matches!(*id, CHECK | fresh::START | HARNESS_SEND_FN))
            .collect();
        let mut expected = vec![fresh::START, fresh::START, HARNESS_SEND_FN, HARNESS_SEND_FN];
        if !by_hand {
            expected.insert(0, CHECK);
        }
        assert_eq!(steps, expected);
        for call in calls.iter().filter(|c| c.function_id == HARNESS_SEND_FN) {
            let sent = &call.payload;
            assert_eq!(sent["options"]["when_free"], true);
            assert_eq!(sent["options"]["time_zone"], "UTC");
            assert_eq!(sent["session"]["metadata"]["cron_schedule"], "s1");
            assert!(
                sent["session"]["metadata"]
                    .get("cron_schedule_run")
                    .is_none()
            );
            let text = sent["message"].as_str().unwrap();
            assert_eq!(text.contains("Two orders"), !by_hand);
            assert_eq!(text.matches("Nothing to report.").count(), 1);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn only_a_turn_ending_in_this_chat_brings_the_reset_forward() {
    let harness = Harness {
        clear_busy: Mutex::new(1),
        ..done()
    };
    let saved = own();
    let mut run = std::pin::pin!(run(&harness, &saved));
    let moment = Duration::from_millis(100);
    assert!(tokio::time::timeout(moment, &mut run).await.is_err());
    assert_eq!(messages(&harness).len(), 1);
    harness
        .changes
        .signal("elsewhere", crate::chats::TURN_COMPLETED);
    harness
        .changes
        .signal("cron-s1", "harness::on-turn-started");
    assert!(tokio::time::timeout(moment, &mut run).await.is_err());
    assert_eq!(messages(&harness).len(), 1);
    harness
        .changes
        .signal("cron-s1", crate::chats::TURN_COMPLETED);
    assert!(tokio::time::timeout(moment, &mut run).await.is_err());
    assert_eq!(messages(&harness).len(), 3);
    assert_eq!(messages(&harness)[2], harness.sent());
    harness
        .changes
        .signal("cron-s1", crate::chats::TURN_COMPLETED);
    assert_eq!(
        tokio::time::timeout(moment, run).await.unwrap(),
        Outcome::Ok
    );
}

#[tokio::test(start_paused = true)]
async fn a_pause_stops_the_wait_without_another_reset_attempt() {
    let harness = Harness {
        clear_busy: Mutex::new(usize::MAX),
        ..done()
    };
    let definition = own();
    let began = Instant::now();
    let why = "the schedule was paused before its message was sent";
    let firing = Firing {
        definition: &definition,
        authority: None,
        run_id: "r1",
        chat: Some("cron-s1"),
        scheduled_at: Utc::now().timestamp_millis(),
        waited: false,
        by_hand: false,
        newer: &|_| (began.elapsed() >= Duration::from_secs(36)).then_some(why),
        on_carried: &|_| (),
    };
    assert_eq!(firing.run(&harness).await, Outcome::Failed(why.into()));
    assert_eq!(began.elapsed().as_secs(), 40);
    // Only at 0, 5, 15 and 35 seconds.
    assert_eq!(messages(&harness).len(), 4);
    assert!(
        messages(&harness)
            .iter()
            .all(|call| call.get("message").is_none())
    );
}
