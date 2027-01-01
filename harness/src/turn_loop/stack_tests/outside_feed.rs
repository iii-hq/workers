//! What is observed for a conversation while none of its turns observes it, on the
//! fake engine of the turn's own tests.
use super::outside::{GATE, from_widgets, of, on, runs, the_agent_read_enough};
use super::*;
use crate::functions::outside::feed::{FEED_ID, ON_EVENT_ID, register_judging_every};
use crate::private_form::Held;
use std::sync::atomic::{AtomicBool, Ordering};

const EVALUATE: &str = "approval::evaluate";
const PRE_CALL: &str = crate::hooks::ON_PRE_CALL_FN;
const SOURCE: &str = "photos::on-change";
/// The worker's observer, and the harness's of the source.
const THEIRS: &str = "app-1";
const OURS: &str = "outside-feed-app-1";
const JUDGED_FOR: Duration = Duration::from_millis(150);

/// What `calls` has of the engine's messages of `kind`.
fn told<'a>(calls: &'a [(String, Value)], kind: &str) -> Vec<&'a Value> {
    let of_kind = calls.iter().filter(|(f, _)| f == kind);
    of_kind.map(|(_, message)| message).collect()
}

async fn engine_sends(deps: &Deps, frames: Value) {
    let call = CallRequest::new("test::frames", json!({ "frames": frames }));
    deps.iii.call(call).await.unwrap();
}

/// The worker observes [`SOURCE`] for the conversation `s`.
async fn observes(deps: &Deps, args: Value) {
    observes_judging_every(deps, args, JUDGED_FOR).await;
}

async fn observes_judging_every(deps: &Deps, args: Value, judged_for: Duration) {
    register_judging_every(&Arc::new(deps.clone()), judged_for);
    let mut given = json!({ "session_id": "s", "by": "widget:w1@1", "function_id": SOURCE });
    given
        .as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    let added = json!({ "type": "observeradded", "function_id": FEED_ID, "revision": 2,
        "observer": { "id": THEIRS, "args": given, "filters": {},
            "target": "widgets::on-event", "capture": ["output"] } });
    engine_sends(deps, json!([added])).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
}

/// A delivery of the engine, through the harness's observer of the source.
fn delivery(data: Value) -> Value {
    json!({ "type": "invokefunction", "invocation_id": uuid::Uuid::new_v4().to_string(),
        "function_id": ON_EVENT_ID,
        "activation": { "observer_id": OURS, "activation_id": "a1" }, "data": data })
}

/// One observed call of the source, made by `worker` for `session`.
fn call_of(worker: &str, session: Option<&str>, output: Value) -> Value {
    let metadata = session.map(|session| json!({ "__harness_session": session }));
    delivery(
        json!({ "observer_id": OURS, "activation_id": "a1", "function_id": SOURCE,
        "invocation_id": "i1", "status": "success", "started_at_ms": 1, "duration_ms": 1.0,
        "caller": { "worker_name": worker }, "metadata": metadata, "input": { "n": 1 },
        "output": output }),
    )
}

fn engine() -> Value {
    json!({ "observes": true, FEED_ID: { "observers": [] } })
}

fn passed_on(calls: &[(String, Value)]) -> Vec<Value> {
    let feedings = told(calls, FEED_ID).into_iter();
    feedings
        .map(|feeding| {
            assert_eq!(feeding["observer"], THEIRS);
            feeding["event"].clone()
        })
        .collect()
}

/// Every call the harness makes leaves on one connection, so a source tells of the
/// calls of each conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_another_conversation_was_answered_never_leaves_the_harness() {
    let mut engine = engine();
    let child = |parent: Option<&str>| {
        json!({ "session_id": "s_child", "turn_id": "t9", "status": "running", "step": 1,
            "turn_count": 1, "depth": 1, "options": { "model": "fake", "max_turns": 16 },
            "calls": {}, "created_at": 1, "updated_at": 1,
            "parent": parent.map(|session| json!({ "session_id": session, "turn_id": "t1",
                "function_call_id": "fc" })) })
    };
    engine["other_turns"] = json!({ "s_child": child(Some("s")), "s_b": child(None) });
    let harness = crate::engine_worker_name();
    let (_, calls) = on(engine, |deps| async move {
        let args = json!({ "album": "Lisbon" });
        observes(
            &deps,
            json!({ "args": args, "filters": { "input.n": { "$eq": 1 } } }),
        )
        .await;
        assert!(deps.iii.is_observed(FEED_ID));
        // Anybody can call a function.
        let forged = json!({ "observer_id": OURS, "function_id": SOURCE, "output": "forged" });
        let forged = CallRequest::new(ON_EVENT_ID, forged);
        let _ = deps.iii.call(forged).await;
        let events = json!([
            call_of(&harness, Some("s"), json!("own")),
            call_of(&harness, Some("s_child"), json!("its sub-agent's")),
            call_of(&harness, Some("s_b"), json!("another's")),
            call_of(&harness, None, json!("the harness's own")),
            call_of("photos", None, json!("the worker's")),
            call_of("photos", None, json!("x".repeat(70_000))),
            // A source that delivers by itself sends its event bare.
            { "type": "invokefunction", "invocation_id": uuid::Uuid::new_v4().to_string(),
                "function_id": ON_EVENT_ID, "activation": { "observer_id": OURS },
                "data": { "album": "Lisbon", "_caller_worker_id": "w9" } },
        ]);
        engine_sends(&deps, events).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    })
    .await;
    assert_eq!(
        passed_on(&calls),
        [
            json!("own"),
            json!("its sub-agent's"),
            json!("the worker's"),
            json!({ "album": "Lisbon" })
        ]
    );
    let observed = told(&calls, "observe");
    let ours = observed.iter().find(|one| one["id"] == OURS).unwrap();
    assert_eq!(ours["source"]["function_id"], SOURCE);
    assert_eq!(ours["source"]["args"], json!({ "album": "Lisbon" }));
    assert_eq!(ours["source"]["filters"]["input.n"]["$eq"], 1);
    for part in ["caller", "metadata"] {
        let capture = ours["source"]["capture"].as_array().unwrap();
        assert!(capture.contains(&json!(part)), "{ours}");
    }
}

/// What the harness answered of the worker's observer, a code when it refused it.
fn answered(calls: &[(String, Value)]) -> Vec<Value> {
    let acks = told(calls, "observerack").into_iter();
    acks.filter(|ack| ack["id"] == THEIRS)
        .map(|ack| ack["error"]["code"].clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_turn_would_not_observe_by_itself_is_not_observed() {
    let limited = json!({ "allow": ["photos::*"], "ask": ["*"] });
    let hook = |answer: Value| {
        let mut answer = answer;
        answer["targets"] = json!(["test::other"]);
        json!({ PRE_CALL: answer })
    };
    for (rules, code) in [
        (json!({ "turn_functions": limited }), "would_ask"),
        (
            json!({ "turn_functions": { "allow": ["*"], "deny": ["harness::observe"] } }),
            "not_allowed",
        ),
        (
            json!({ "turn_functions": { "allow": ["*"], "deny": ["photos::*"] } }),
            "not_allowed",
        ),
        (
            hook(json!({ "decision": "deny", "reason": "not today" })),
            "not_allowed",
        ),
        (
            hook(json!({ "decision": "continue",
                "mutations": { "arguments": { "function_id": "http::on-request" } } })),
            "not_allowed",
        ),
    ] {
        let mut engine = engine();
        engine
            .as_object_mut()
            .unwrap()
            .extend(rules.as_object().unwrap().clone());
        let (_, calls) = on(engine, |deps| async move {
            observes(&deps, json!({})).await;
            assert!(!deps.iii.is_observed(FEED_ID));
        })
        .await;
        assert_eq!(answered(&calls), [json!(code)], "{rules}");
        let sources = told(&calls, "observe");
        assert!(sources.iter().all(|one| one["id"] != OURS), "{rules}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rules_made_tighter_end_what_is_observed() {
    let (_, calls) = on(engine(), |deps| async move {
        observes(&deps, json!({})).await;
        engine_sends(&deps, json!([call_of("photos", None, json!("before"))])).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut turn = crate::state::get_turn(&deps.iii, "s", 2_000)
            .await
            .unwrap()
            .unwrap();
        let functions = turn.options.functions.as_mut().unwrap();
        functions.deny.push("photos::*".into());
        let set = json!({ "scope": "harness_turn", "key": "s", "value": turn });
        let set = CallRequest::new("state::set", set);
        deps.iii.call(set).await.unwrap();
        tokio::time::sleep(JUDGED_FOR).await;
        engine_sends(&deps, json!([call_of("photos", None, json!("after"))])).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!deps.iii.is_observed(FEED_ID));
    })
    .await;
    assert_eq!(passed_on(&calls), [json!("before")]);
    assert_eq!(answered(&calls), [Value::Null, json!("not_allowed")]);
    let ended = told(&calls, "unobserve");
    assert!(ended.iter().any(|one| one["id"] == OURS), "{ended:?}");
}

/// What the harness writes itself it doesn't wait to find out: not one of the events
/// that come right after goes out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_harness_changes_counts_at_once() {
    let (_, calls) = on(engine(), |deps| async move {
        observes_judging_every(&deps, json!({}), Duration::from_secs(600)).await;
        engine_sends(&deps, json!([call_of("photos", None, json!("before"))])).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut turn = crate::state::get_turn(&deps.iii, "s", 2_000)
            .await
            .unwrap()
            .unwrap();
        let functions = turn.options.functions.as_mut().unwrap();
        functions.deny.push("photos::*".into());
        crate::state::put_turn(&deps.iii, &turn, 2_000)
            .await
            .unwrap();
        let burst: Vec<_> = (0..60).map(|n| call_of("photos", None, json!(n))).collect();
        engine_sends(&deps, json!(burst)).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!deps.iii.is_observed(FEED_ID));
    })
    .await;
    assert_eq!(passed_on(&calls), [json!("before")]);
    assert_eq!(answered(&calls), [Value::Null, json!("not_allowed")]);
}

/// The gate says what it goes by changed, by its functions having run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_is_asked_again_when_its_rules_change() {
    static AWAY: AtomicBool = AtomicBool::new(false);
    let mut engine = engine();
    engine[PRE_CALL] = json!({ "decision": "continue", "targets": [GATE] });
    engine[EVALUATE] = json!({ "verdict": "allow" });
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        engine,
        |function, _| function == EVALUATE && AWAY.load(Ordering::SeqCst),
        |deps| async move {
            observes_judging_every(&deps, json!({}), Duration::from_secs(600)).await;
            for function in ["approval::set-mode", "approval::on-config-change"] {
                for (away, told, event) in [(true, true, "refused"), (false, false, function)] {
                    AWAY.store(away, Ordering::SeqCst);
                    let mut changed = delivery(json!({ "function_id": function }));
                    changed["activation"]["observer_id"] =
                        json!(format!("outside-rules-{function}"));
                    let event = call_of("photos", None, json!(event));
                    let sent = if told {
                        vec![changed, event]
                    } else {
                        vec![event]
                    };
                    engine_sends(&deps, json!(sent)).await;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
            assert!(deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    let passed = passed_on(&calls);
    assert_eq!(
        passed,
        [
            json!("approval::set-mode"),
            json!("approval::on-config-change")
        ]
    );
    let observed = told(&calls, "observe");
    for function in ["approval::set-mode", "approval::on-config-change"] {
        let ours = format!("outside-rules-{function}");
        let ours = observed
            .iter()
            .find(|one| one["id"] == json!(ours))
            .unwrap();
        assert_eq!(ours["source"]["function_id"], function);
        // The harness hears that it ran, and nothing of what was said.
        assert_eq!(ours["source"]["capture"], json!([]));
    }
}

/// It would be taken for what the source itself sent, and whose it was not asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivery_of_iii_that_cannot_be_read_is_dropped() {
    let harness = crate::engine_worker_name();
    let (_, calls) = on(engine(), |deps| async move {
        observes(&deps, json!({})).await;
        for (field, value) in [
            ("status", json!("replayed")),
            ("started_at_ms", json!(1.5)),
            ("invocation_id", Value::Null),
        ] {
            let mut theirs = call_of(&harness, Some("s_b"), json!("another's"));
            theirs["data"][field] = value;
            engine_sends(&deps, json!([theirs])).await;
        }
        engine_sends(&deps, json!([delivery(json!({ "album": "Lisbon" }))])).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    })
    .await;
    assert_eq!(passed_on(&calls), [json!({ "album": "Lisbon" })]);
}

/// A source that isn't there is waited for, and holds back no other: the engine is
/// answered soon. What the source says later ends it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_source_that_comes_late_may_still_refuse() {
    let mut engine = engine();
    engine["observes"] = json!("pending");
    let (_, calls) = on(engine, |deps| async move {
        observes(&deps, json!({})).await;
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        assert!(deps.iii.is_observed(FEED_ID));
        let refused = json!({ "type": "observerstatechanged", "id": OURS, "state": "error",
            "reason": { "code": "invalid_args", "message": "no such album" }, "fires": 0 });
        engine_sends(&deps, json!([refused])).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!deps.iii.is_observed(FEED_ID));
    })
    .await;
    assert_eq!(answered(&calls), [Value::Null, json!("invalid_args")]);
}

/// What a person typed in a private form, repeated by a worker: in an event, by which
/// of its filters an event matches, and in the reason a source gives. It counts as read
/// by the conversation's widgets, and not by its agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_private_value_reaches_the_code_of_a_widget() {
    const KEY: &str = "qy_live_canary_7f3a91c2";
    let sale = json!({ "key": KEY, "total": 700, "why": format!("{KEY} was refused") });
    for (filters, heard) in [
        (json!({}), true),
        (json!({ "output.total": { "$gte": 500 } }), true),
        (json!({ "output.key": { "$prefix": "qy_live" } }), false),
        (json!({ "output.key": { "$eq": KEY } }), false),
    ] {
        let mut engine = engine();
        engine["private"] = json!(KEY);
        let given = json!({ "filters": filters });
        let events = json!([call_of("photos", None, sale.clone())]);
        let (_, calls) = on(engine, |deps| async move {
            the_agent_read_enough(&deps, KEY).await;
            observes(&deps, given).await;
            engine_sends(&deps, events).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            engine_sends(&deps, json!([refuses(&no_album(KEY))])).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        })
        .await;
        let cut = json!({ "key": "[private]", "total": 700, "why": "[private] was refused" });
        let events = passed_on(&calls);
        assert_eq!(events, if heard { vec![cut] } else { vec![] }, "{filters}");
        assert_eq!(
            reasons(&calls),
            [Value::Null, no_album("[private]")],
            "{filters}"
        );
    }
}

/// What a source says as it refuses or stops, with `key` in the message and in the code:
/// both are words of its own.
fn no_album(key: &str) -> Value {
    json!({ "code": format!("no_album_{key}"), "message": format!("{key} is no album") })
}

fn refuses(reason: &Value) -> Value {
    json!({ "type": "observerstatechanged", "id": OURS, "state": "error", "reason": reason,
        "fires": 1 })
}

/// Why the worker's observer was refused, each time it was answered.
fn reasons(calls: &[(String, Value)]) -> Vec<Value> {
    let acks = told(calls, "observerack").into_iter();
    acks.filter(|ack| ack["id"] == THEIRS)
        .map(|ack| match &ack["error"] {
            Value::Null => Value::Null,
            error => json!({ "code": error["code"], "message": error["message"] }),
        })
        .collect()
}

/// The source refuses at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_private_value_reaches_a_widget_in_why_a_source_refuses_it() {
    const KEY: &str = "qy_live_canary_7f3a91c2";
    let mut engine = engine();
    engine["private"] = json!(KEY);
    engine["observes"] = json!("error");
    engine["refused"] = no_album(KEY);
    let (_, calls) = on(engine, |deps| async move {
        the_agent_read_enough(&deps, KEY).await;
        observes(&deps, json!({})).await;
        assert!(!deps.iii.is_observed(FEED_ID));
    })
    .await;
    let reasons = reasons(&calls);
    assert!(!reasons.is_empty());
    for reason in reasons {
        assert_eq!(reason, no_album("[private]"));
    }
}

/// A code is read like a message, and both at once: they count as one answer. Held back,
/// nothing of the source's is left, its code neither.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_source_says_is_held_back_with_its_code() {
    const KEY: &str = "qy_live_canary_7f3a91c2";
    let in_the_code = json!({ "code": KEY, "message": "No such album." });
    let held = json!({ "code": Held::Again.code(), "message": Held::Again.told() });
    for (before, said, read) in [
        (4, no_album(KEY), no_album("[private]")),
        (5, in_the_code, held),
    ] {
        let mut engine = engine();
        engine["private"] = json!(KEY);
        for n in 0..before {
            let why = json!({ "why": format!("{KEY} was refused by {n}") });
            engine[format!("photos::of-{n}")] = why;
        }
        let (_, calls) = on(engine, |deps| async move {
            for n in 0..before {
                from_widgets(&deps, of(&format!("photos::of-{n}"))).await;
            }
            observes(&deps, json!({})).await;
            engine_sends(&deps, json!([refuses(&said)])).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        })
        .await;
        assert_eq!(reasons(&calls), [Value::Null, read], "after {before}");
    }
}

/// An agent is answered so many things with a private value cut out, and then none. Its
/// widgets have a count of their own: a busy one takes nothing from the agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_widget_is_answered_counts_as_no_answer_of_its_agents() {
    const KEY: &str = "qy_live_canary_7f3a91c2";
    let mut engine = json!({ "private": KEY });
    let ids: Vec<_> = (0..7).map(|n| format!("photos::of-{n}")).collect();
    for id in &ids {
        engine[id] = json!({ "why": format!("{KEY} was refused by {id}") });
    }
    let ((widgets, agents), _) = on(engine, |deps| async move {
        let mut widgets = Vec::new();
        for id in &ids[..6] {
            widgets.push(from_widgets(&deps, of(id)).await);
        }
        let everything: crate::types::turn::FunctionPolicy =
            serde_json::from_value(json!({ "allow": ["*"] })).unwrap();
        let (engine, given) = (deps.engine().await, json!({}));
        let policy = CompiledPolicy::from(Some(&everything));
        let agents = Box::pin(crate::functions::observe::invoke(
            &deps, &engine, &policy, &ids[6], None, &given, "s", false, None,
        ));
        let agents = agents.await;
        (widgets, agents)
    })
    .await;
    for (n, answer) in widgets.iter().enumerate() {
        let said = json!(answer).to_string();
        assert!(!said.contains(KEY), "{said}");
        assert_eq!(said.contains("[private] was refused"), n < 5, "{n}: {said}");
    }
    let said = json!(agents.details).to_string();
    assert!(
        said.contains("[private] was refused by photos::of-6"),
        "{said}"
    );
}

/// Without the gate nothing is passed on, and with it back the rest is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_is_away_for_a_moment_ends_nothing() {
    static AWAY: AtomicBool = AtomicBool::new(false);
    let mut engine = engine();
    engine[PRE_CALL] = json!({ "decision": "continue", "targets": [GATE] });
    engine[EVALUATE] = json!({ "verdict": "allow" });
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        engine,
        |function, _| function == EVALUATE && AWAY.load(Ordering::SeqCst),
        |deps| async move {
            observes(&deps, json!({})).await;
            for (event, away) in [("before", false), ("meanwhile", true), ("after", false)] {
                AWAY.store(away, Ordering::SeqCst);
                tokio::time::sleep(JUDGED_FOR).await;
                engine_sends(&deps, json!([call_of("photos", None, json!(event))])).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    assert_eq!(passed_on(&calls), [json!("before"), json!("after")]);
    // Once as it was observed, and for each event. A test beside this one writes the
    // record of an `s` of its own, which counts as a change of this one.
    assert!(runs(&calls, EVALUATE) >= 4);
}
