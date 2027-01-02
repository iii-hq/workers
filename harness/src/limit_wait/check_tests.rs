use super::*;
use crate::limit_wait::tests::{HOUR, agent, hit, stored};
use crate::limit_wait::{DontWaitRequest, dont_wait};
use serde_json::{Value, json};

const NOW: i64 = 1_000_000;

fn wait(over: Value) -> Wait {
    let mut wait = json!({ "session_id": "s1", "turn_id": "t1", "provider": "openai",
        "model": "gpt-6-sol", "since_ms": 1, "state": "off", "by": "setting",
        "can_carry_on": true, "resets_at_ms": NOW + HOUR });
    let over = over.as_object().unwrap().clone();
    wait.as_object_mut().unwrap().extend(over);
    serde_json::from_value(wait).unwrap()
}

fn asked(over: Value) -> CheckRequest {
    let mut req = json!({ "provider": "openai", "model": "gpt-6-sol" });
    let over = over.as_object().unwrap().clone();
    req.as_object_mut().unwrap().extend(over);
    serde_json::from_value(req).unwrap()
}

// Prevents: a schedule held back by a limit that is not its own, or by a guess.
#[test]
fn a_new_chat_waits_only_for_what_is_certainly_its_own() {
    let ready = |waits: &[Wait], req: Value| answer(waits, asked(req), NOW).ready;
    let known = [wait(json!({}))];
    assert!(!ready(&known, json!({})));
    for other in [
        json!({ "provider": "anthropic" }),
        json!({ "model": "gpt-6-luna" }),
        json!({ "model": null }),
        json!({ "harness": "claude-code" }),
        json!({ "account": "work" }),
    ] {
        assert!(ready(&known, other.clone()), "{other}");
    }
    let of_work = [wait(json!({ "account": "work" }))];
    assert!(ready(&of_work, json!({})), "whose account is not known");
    assert!(!ready(&of_work, json!({ "account": "work" })));
    assert!(ready(&[wait(json!({ "resets_at_ms": NOW }))], json!({})));
}

#[test]
fn the_latest_time_counts() {
    let waits = [
        wait(json!({})),
        wait(json!({ "session_id": "s2", "resets_at_ms": NOW + 9 * HOUR, "met_at_ms": 40 })),
        wait(json!({ "session_id": "s3", "resets_at_ms": null })),
    ];
    let expected = CheckResponse {
        ready: false,
        reason: Some(NotReady::Limit),
        until_ms: Some(NOW + 9 * HOUR),
        provider_named: true,
        met_at_ms: Some(40),
        provider: Some("openai".into()),
        model: Some("gpt-6-sol".into()),
        account: None,
    };
    for id in [None, Some("s1"), Some("s4")] {
        let req = asked(json!({ "session_id": id, "harness": "iii" }));
        assert_eq!(answer(&waits, req, NOW), expected, "{id:?}");
    }
}

// Prevents: a limit without a time looking like none at all.
#[test]
fn a_limit_nobody_gave_a_time_says_when_it_was_met() {
    let untimed = |id: &str, met: i64| {
        wait(
            json!({ "session_id": id, "resets_at_ms": null, "met_at_ms": met,
            "state": "gave_up", "last_tried_at_ms": NOW }),
        )
    };
    let waits = [untimed("s1", 40), untimed("s2", 70)];
    let of = |req| {
        let answer = answer(&waits, asked(req), NOW);
        (answer.ready, answer.met_at_ms)
    };
    assert_eq!(of(json!({})), (true, Some(70)));
    assert_eq!(of(json!({ "session_id": "s1" })), (true, Some(70)));
    assert_eq!(of(json!({ "model": "gpt-6-luna" })), (true, None));
    // Stored before the harness kept it.
    let old = [wait(json!({ "resets_at_ms": null }))];
    assert_eq!(answer(&old, asked(json!({})), NOW).met_at_ms, Some(1));
    // Its time is over: the limit is back.
    let over = [wait(json!({ "resets_at_ms": NOW - 1, "met_at_ms": 40 }))];
    assert_eq!(answer(&over, asked(json!({})), NOW), READY);
}

#[test]
fn an_answer_since_then_lifts_the_limit() {
    let waits = [wait(json!({ "met_at_ms": 40 }))];
    for id in [None, Some("s1")] {
        let ready = |at: i64| {
            let req = json!({ "session_id": id, "answered_at_ms": at });
            answer(&waits, asked(req), NOW).ready
        };
        assert!(!ready(39), "{id:?}");
        assert!(ready(40), "{id:?}");
    }
    // One that waits is held by its wait, whoever got through elsewhere.
    let waiting = [wait(json!({ "state": "waiting", "due_at_ms": NOW + 5 }))];
    let req = json!({ "session_id": "s1", "answered_at_ms": NOW });
    assert!(!answer(&waiting, asked(req), NOW).ready);
}

#[test]
fn a_chat_goes_by_its_own_wait() {
    let of = |over| {
        let req = json!({ "session_id": "s1", "provider": null, "model": null });
        answer(&[wait(over)], asked(req), NOW)
    };
    let waiting = of(json!({ "state": "waiting", "due_at_ms": NOW + 5, "step": 1 }));
    assert_eq!(
        (waiting.until_ms, waiting.provider_named),
        (Some(NOW + 5), false)
    );
    // Its time has passed, and something else holds it.
    let held = of(json!({ "state": "waiting", "due_at_ms": NOW - 5 }));
    assert_eq!((held.ready, held.until_ms), (false, None));
    assert!(!of(json!({ "state": "gave_up" })).ready);
    assert!(of(json!({ "resets_at_ms": null })).ready);
}

// Prevents: a chat sent into the week's limit because its own five hours are over.
#[test]
fn a_chat_whose_own_limit_is_over_goes_by_the_others() {
    let own = json!({ "account": "work", "resets_at_ms": NOW - 1 });
    let week = json!({ "session_id": "s2", "account": "work" });
    let waits = [wait(own), wait(week)];
    let req = json!({ "session_id": "s1", "provider": null, "model": null });
    assert!(!answer(&waits, asked(req), NOW).ready);
}

// Prevents: a schedule that runs into its limit every time, because a send named the
// model with its provider and the two names look like two models.
#[test]
fn a_model_named_with_its_provider_is_the_same_one() {
    let apart = json!({ "provider": "acme", "model": "small" });
    let together = json!({ "provider": null, "model": "acme::small" });
    let both = json!({ "provider": "acme", "model": "acme::small" });
    for met in [&apart, &together, &both] {
        for asked_for in [&apart, &together, &both] {
            for id in [None, Some("s1"), Some("s2")] {
                let mut req = asked_for.clone();
                req["session_id"] = json!(id);
                let answer = answer(&[wait(met.clone())], asked(req), NOW);
                assert!(!answer.ready, "{met} {asked_for} {id:?}");
                let named = (answer.provider.as_deref(), answer.model.as_deref());
                assert_eq!(named, (Some("acme"), Some("small")));
            }
        }
        let other = json!({ "provider": "acme", "model": "large", "session_id": "s1" });
        assert!(answer(&[wait(met.clone())], asked(other), NOW).ready);
    }
    // Of another provider's model by the same name.
    let other = json!({ "provider": "other", "model": "small" });
    assert!(answer(&[wait(together)], asked(other), NOW).ready);
}

// Prevents: a chat started into its account's limit, because it changed the model.
#[test]
fn another_model_does_not_leave_the_limit_of_five_hours() {
    let ready = |window: Value, id: &str| {
        let waits = [wait(json!({ "window": window }))];
        let req = json!({ "session_id": id, "model": "gpt-6-luna" });
        answer(&waits, asked(req), NOW).ready
    };
    for id in ["s1", "s2"] {
        assert!(!ready(json!("five_hour"), id), "{id}");
        assert!(ready(json!("week"), id), "{id}");
        assert!(ready(json!(null), id), "{id}: nobody named the limit");
    }
    // Antigravity has one for each group of models, and doesn't say which is used up.
    for (provider, harness) in [
        ("antigravity", None),
        ("acp-antigravity", Some("acp-antigravity")),
    ] {
        let met = json!({ "window": "five_hour", "provider": provider, "harness": harness,
            "model": "gemini-3-pro" });
        let waits = [wait(met)];
        for id in ["s1", "s2"] {
            let ready = |model: &str| {
                let req = json!({ "session_id": id, "provider": provider, "harness": harness,
                    "model": model });
                answer(&waits, asked(req), NOW).ready
            };
            assert!(!ready("gemini-3-pro"), "{provider}, {id}");
            assert!(ready("claude-sonnet-5"), "{provider}, {id}");
        }
    }
}

// Prevents: a chat held back by the limit of a model it has left.
#[test]
fn a_chat_on_another_model_goes_by_that_model() {
    let own = json!({ "harness": "claude-code", "model": "sonnet" });
    let to = |over: Value, waits: &[Wait]| {
        let mut req = json!({ "session_id": "s1", "model": "opus" });
        let over = over.as_object().unwrap().clone();
        req.as_object_mut().unwrap().extend(over);
        answer(waits, asked(req), NOW).ready
    };
    let mut waits = vec![wait(own)];
    assert!(!to(json!({ "model": "sonnet" }), &waits));
    assert!(!to(json!({ "model": null }), &waits), "not certain");
    assert!(to(json!({}), &waits));
    let same = json!({ "model": "sonnet", "provider": "anthropic" });
    assert!(to(same, &waits), "another provider");
    // Another chat met that one's limit, in the harness this chat runs in.
    let of_opus = json!({ "session_id": "s2", "harness": "claude-code", "model": "opus" });
    waits.push(wait(of_opus));
    assert!(!to(json!({}), &waits));
    // The same model on another account.
    let of_work = [wait(json!({ "account": "work" }))];
    let on = |account: &str| json!({ "model": "gpt-6-sol", "account": account });
    assert!(!to(on("work"), &of_work));
    assert!(to(on("home"), &of_work));
    // The same model in another harness, iii's own loop too.
    let of_claude = [wait(json!({ "harness": "claude-code" }))];
    let through = |harness: Value| json!({ "model": "gpt-6-sol", "harness": harness });
    for (harness, ready) in [
        (json!("claude-code"), false),
        (json!(null), false),
        (json!("iii"), true),
        (json!("codex"), true),
    ] {
        assert_eq!(to(through(harness.clone()), &of_claude), ready, "{harness}");
    }
    let of_iii = [wait(json!({ "session_id": "s2" })), of_claude[0].clone()];
    assert!(
        !to(through(json!("iii")), &of_iii),
        "another chat's limit there"
    );
    // A chat that waits is held by its wait first, which says of which model it is.
    let waiting = [wait(json!({ "state": "waiting", "due_at_ms": NOW + 5 }))];
    assert!(!to(json!({}), &waiting));
    let req = asked(json!({ "session_id": "s1", "model": "opus" }));
    let held = answer(&waiting, req, NOW);
    assert_eq!(held.model.as_deref(), Some("gpt-6-sol"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_at_its_limit_is_not_ready_until_it_is_back() {
    let stack = agent().await;
    let of_s1 = || CheckRequest {
        session_id: Some("s1".into()),
        ..Default::default()
    };
    assert!(check(&stack.deps, of_s1()).await.unwrap().ready);
    hit(&stack).await;
    let due = stored(&stack, "s1").await.unwrap().shown.due_at_ms;
    let answer = check(&stack.deps, of_s1()).await.unwrap();
    assert_eq!((answer.ready, answer.until_ms), (false, due));

    // Also when the person said not to wait: the limit is still there.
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
    assert!(!check(&stack.deps, of_s1()).await.unwrap().ready);
}

// Prevents: every schedule waiting for the others, so that nobody finds out that the
// provider is back.
#[test]
fn a_provider_that_is_away_holds_only_the_chat_that_waits_for_it() {
    let away = wait(
        json!({ "state": "waiting", "by": "send", "reason": "provider_away",
        "resets_at_ms": null, "due_at_ms": NOW + 60, "step": 0, "met_at_ms": 40 }),
    );
    let own = answer(
        std::slice::from_ref(&away),
        asked(json!({ "session_id": "s1" })),
        NOW,
    );
    assert_eq!(
        (own.ready, own.reason, own.until_ms, own.provider_named),
        (false, Some(NotReady::ProviderAway), Some(NOW + 60), false)
    );
    // Nor does it pass for a limit that was met: a schedule would be held for that.
    let of_another = || asked(json!({ "session_id": "s2" }));
    let mut signed_out = away.clone();
    signed_out.shown.reason = NotReady::SignedOut;
    for wait in [&away, &signed_out] {
        assert_eq!(answer(std::slice::from_ref(wait), of_another(), NOW), READY);
    }
    // A limit beside it still counts, and only that.
    let limit = wait(json!({ "session_id": "s3", "resets_at_ms": null, "met_at_ms": 30 }));
    let both = answer(&[away, limit], of_another(), NOW);
    assert_eq!((both.ready, both.met_at_ms), (true, Some(30)));
}

// Prevents: news held back by a limit that is over, or that its chat wouldn't meet, and
// a chat's own try told to wait once more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_limit_that_holds_is_known() {
    let stack = agent().await;
    hit(&stack).await;
    let change = async |over: Value| {
        store::update(&stack.deps, "s1", |wait| {
            let mut stored = serde_json::to_value(wait.unwrap()).unwrap();
            let over = over.as_object().unwrap().clone();
            stored.as_object_mut().unwrap().extend(over);
            Ok(Some(serde_json::from_value(stored).unwrap()))
        })
        .await
        .unwrap();
    };
    change(json!({ "provider": "p", "model": "m" })).await;
    let ran = json!({ "harness": "agent", "provider": "p", "model": "m" });
    let known = async |id: &str, over: Value| {
        let mut req = ran.clone();
        let over = over.as_object().unwrap().clone();
        req.as_object_mut().unwrap().extend(over);
        let req = serde_json::from_value(req).unwrap();
        known_limit(&stack.deps, id, req).await
    };
    let resets = stored(&stack, "s1").await.unwrap().shown.resets_at_ms;
    let limit = known("s2", json!({})).await.unwrap();
    assert_eq!(limit.window.as_deref(), Some("five_hour"));
    assert_eq!(limit.resets_at_ms.map(|at| at as i64), resets);
    assert!(known("s1", json!({})).await.is_some(), "its own counts too");
    for other in [
        json!({ "model": null }),
        json!({ "model": "m2", "provider": "p2" }),
        json!({ "provider": "p2" }),
        json!({ "harness": "another" }),
        json!({ "account": "work" }),
    ] {
        assert!(known("s2", other.clone()).await.is_none(), "{other}");
    }
    // Five hours are the whole account's, a week can be one model's.
    let another = json!({ "model": "m2" });
    for (window, holds) in [("week", false), ("five_hour", true)] {
        change(json!({ "window": window })).await;
        assert!(known("s2", json!({})).await.is_some());
        let known = known("s2", another.clone()).await;
        assert_eq!(known.is_some(), holds, "{window}");
    }

    // What the chat itself does about it: news, and the end of its wait.
    for (trying, held) in [("person", true), ("harness", false)] {
        change(json!({ "trying": trying })).await;
        let own = known("s1", json!({})).await;
        assert_eq!(own.is_some(), held, "{trying}");
        assert!(known("s2", json!({})).await.is_some());
    }

    let now = AgentMessage::now_ms();
    change(json!({ "room_at_ms": now + 1 })).await;
    assert!(known("s2", json!({})).await.is_none(), "there is room");
    change(json!({ "room_at_ms": null, "resets_at_ms": now - 1 })).await;
    assert!(known("s2", json!({})).await.is_none(), "it is over");
    change(json!({ "resets_at_ms": null })).await;
    assert!(
        known("s2", json!({})).await.is_none(),
        "nobody named a time"
    );
}

// Prevents: a schedule that is told for ever of a limit nobody gave a time.
#[test]
fn a_limit_without_a_time_is_forgotten_after_a_month() {
    let met = [wait(json!({ "resets_at_ms": null, "met_at_ms": NOW }))];
    let day = 24 * HOUR;
    for (after, known) in [(day, true), (31 * day, true), (33 * day, false)] {
        let said = answer(&met, asked(json!({})), NOW + after);
        assert!(said.ready);
        assert_eq!(said.met_at_ms.is_some(), known, "{after}");
    }
}
