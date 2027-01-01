//! What is observed for a conversation while none of its turns observes it, on the
//! fake engine of the turn's own tests.
use super::outside::{GATE, from_widgets, of, on, runs, the_agent_read_enough};
use super::*;
use crate::functions::outside::feed::{FEED_ID, ON_EVENT_ID, register_judging_every};
use crate::functions::outside::{Decision, JudgeRequest, judge};
use crate::private_form::Held;
use std::collections::BTreeSet;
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

/// A source that is not an event: an observer hears what others ask of it.
const READ: &str = "photos::read";

/// A call of [`READ`] that `worker` made with `input`. What it answered is `input` too.
fn read_by(worker: &str, input: Value) -> Value {
    let mut call = call_of(worker, None, input.clone());
    call["data"]["function_id"] = json!(READ);
    call["data"]["input"] = input;
    call
}

async fn observes_reads(deps: &Deps, judged_for: Duration) {
    observes_judging_every(deps, json!({ "function_id": READ }), judged_for).await;
}

/// The events go by, one after the other.
async fn come(deps: &Deps, events: &[Value]) {
    engine_sends(deps, json!(events)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
}

/// A project with a gate that allows what `asks_about` doesn't name.
fn gated(asks_about: Value) -> Value {
    let mut engine = engine();
    engine[PRE_CALL] = json!({ "decision": "continue", "targets": [GATE] });
    engine[EVALUATE] = json!({ "verdict": "allow" });
    engine["asks_about"] = asks_about;
    engine
}

/// What the gate was asked about [`READ`]: the arguments.
fn asked_of_reads(calls: &[(String, Value)]) -> Vec<&Value> {
    let asked = told(calls, EVALUATE).into_iter();
    asked
        .filter(|asked| asked["function_id"] == READ)
        .map(|asked| &asked["arguments"])
        .collect()
}

/// Longer than a test: what the rules said as it was observed holds on.
const FOREVER: Duration = Duration::from_secs(600);

/// The gate allows the agent's own `harness::observe`, and asks the person about the
/// function that it would hear.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_function_the_gate_asks_about_is_not_observed() {
    let engine = gated(json!([{ "function_id": READ }]));
    let (judged, calls) = on(engine, |deps| async move {
        observes_reads(&deps, FOREVER).await;
        assert!(!deps.iii.is_observed(FEED_ID));
        let observe = JudgeRequest {
            session_id: "s".into(),
            function_id: READ.into(),
            observe: true,
            ..JudgeRequest::default()
        };
        judge(&deps, observe).await.unwrap()
    })
    .await;
    assert_eq!(answered(&calls), [json!("not_allowed")]);
    let sources = told(&calls, "observe");
    assert!(sources.iter().all(|one| one["id"] != OURS), "{sources:?}");
    assert_eq!(judged.decision, Decision::Deny, "{judged:?}");
    let reason = judged.reason.unwrap();
    for part in [
        "needs_approval",
        "no rule allows it",
        "<worker>::on-<event>",
    ] {
        assert!(reason.contains(part), "{reason}");
    }
}

/// The gate words its reason itself, also about a function that it is asked about for
/// what a widget would hear.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_private_value_reaches_a_widget_in_why_a_function_is_not_observed() {
    const KEY: &str = "qy_live_canary_7f3a91c2";
    let mut engine = gated(json!([{ "function_id": READ }]));
    engine["private"] = json!(KEY);
    engine["asks_because"] = json!(format!("{KEY} is no album"));
    let (_, calls) = on(engine, |deps| async move {
        observes_reads(&deps, FOREVER).await;
    })
    .await;
    let said = json!(reasons(&calls)).to_string();
    assert!(said.contains("[private] is no album"), "{said}");
    assert!(!said.contains(KEY), "{said}");
}

/// A rule can allow a function for some arguments alone, so the gate judges the very
/// call. One that it would ask about is not passed on, and takes nothing of the next.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_is_passed_on_when_the_gate_allows_it_with_its_own_arguments() {
    let given = ["Lisbon", "Private", "Porto"].map(|album| json!({ "album": album }));
    let [lisbon, private, porto] = &given;
    let engine = gated(json!([{ "function_id": READ, "arguments": private }]));
    let events = given.clone().map(|input| read_by("ade", input));
    let (_, calls) = on(engine, |deps| async move {
        observes_reads(&deps, FOREVER).await;
        come(&deps, &events).await;
        assert!(deps.iii.is_observed(FEED_ID));
    })
    .await;
    assert_eq!(passed_on(&calls), [lisbon.clone(), porto.clone()]);
    let asked = asked_of_reads(&calls);
    assert_eq!(asked[0], &json!({}), "as it is observed there is no call");
    for input in &given {
        assert!(asked.contains(&input), "{asked:?}");
    }
    assert_eq!(answered(&calls), [Value::Null]);
}

/// The widgets are told of a private value, cut out, only so many times. A call that the
/// gate keeps back is none of them. The gate is a worker too, and is asked without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_kept_back_uses_up_nothing_the_widgets_may_read() {
    const KEY: &str = "qy_live_canary_7f3a91c2";
    let private = json!({ "album": "Private" });
    let lisbon = json!({ "album": "Lisbon", "key": KEY });
    let mut engine = gated(json!([{ "function_id": READ, "arguments": private }]));
    engine["private"] = json!(KEY);
    let answered = |input: &Value, n: usize| {
        let mut call = read_by("ade", input.clone());
        call["data"]["output"] = json!({ "n": n, "key": KEY });
        call
    };
    let mut events: Vec<_> = (0..9).map(|n| answered(&private, n)).collect();
    events.push(answered(&lisbon, 9));
    let (_, calls) = on(engine, |deps| async move {
        observes_reads(&deps, FOREVER).await;
        come(&deps, &events).await;
    })
    .await;
    assert_eq!(passed_on(&calls), [json!({ "n": 9, "key": "[private]" })]);
    let asked = asked_of_reads(&calls);
    let cut = json!({ "album": "Lisbon", "key": "[private]" });
    assert_eq!(asked.last(), Some(&&cut), "{asked:?}");
}

/// The gate reads the conversation's settings to answer. Told of that, this would ask
/// it again, so its call asks nobody, also when it is time to.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_of_the_gates_own_is_not_passed_on() {
    let input = json!({ "album": "Lisbon" });
    for (worker, hears) in [("approval-gate", false), ("ade", true)] {
        let event = read_by(worker, input.clone());
        let (_, calls) = on(gated(json!([])), |deps| async move {
            observes_reads(&deps, JUDGED_FOR).await;
            tokio::time::sleep(JUDGED_FOR).await;
            come(&deps, &[event]).await;
            assert!(deps.iii.is_observed(FEED_ID));
        })
        .await;
        assert_eq!(passed_on(&calls).contains(&input), hears, "{worker}");
        let asked = asked_of_reads(&calls);
        assert_eq!(asked.len() > 1, hears, "{worker}: {asked:?}");
    }
}

/// The record of the conversation is another now, and the harness isn't told.
async fn record_becomes(deps: &Deps, change: impl FnOnce(&mut Value)) {
    let turn = crate::state::get_turn(&deps.iii, "s", 2_000).await;
    let mut turn = json!(turn.unwrap().unwrap());
    change(&mut turn);
    let set = json!({ "scope": "harness_turn", "key": "s", "value": turn });
    let set = CallRequest::new("state::set", set);
    deps.iii.call(set).await.unwrap();
}

/// A no to one call keeps that one back. When the rules say no to the function, or the
/// conversation is gone, the observer ends, and the widget reads why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_function_no_longer_allowed_ends_what_is_observed() {
    let limits = |deny: &str| json!({ "allow": ["*"], "ask": ["mail::*"], "deny": [deny] });
    // The gate says it whatever the arguments, by whether the conversation has limits.
    let asks_when = |limited: bool| json!([{ "function_id": READ, "limited": limited }]);
    for (functions, asks_about, then, code) in [
        (
            json!({ "allow": ["*"] }),
            json!([]),
            Some(limits("photos::*")),
            "not_allowed",
        ),
        (
            json!({ "allow": ["*"] }),
            asks_when(true),
            Some(limits("mail::burn")),
            "not_allowed",
        ),
        (limits("mail::burn"), asks_when(false), None, "no_turn"),
    ] {
        let case = format!("{functions} {asks_about} {then:?}");
        let mut engine = gated(asks_about);
        engine["turn_functions"] = functions;
        let [before, after] = ["before", "after"].map(|n| read_by("ade", json!({ "n": n })));
        let (_, calls) = on(engine, |deps| async move {
            observes_reads(&deps, JUDGED_FOR).await;
            come(&deps, &[before]).await;
            record_becomes(&deps, |turn| match then {
                Some(functions) => turn["options"]["functions"] = functions,
                None => *turn = Value::Null,
            })
            .await;
            tokio::time::sleep(JUDGED_FOR).await;
            come(&deps, &[after]).await;
            assert!(!deps.iii.is_observed(FEED_ID));
        })
        .await;
        assert_eq!(passed_on(&calls), [json!({ "n": "before" })], "{case}");
        assert_eq!(answered(&calls), [Value::Null, json!(code)], "{case}");
        let ended = told(&calls, "unobserve");
        assert!(ended.iter().any(|one| one["id"] == OURS), "{case}");
    }
}

/// What was said as it was observed still holds, and each call is held to the limits
/// that the conversation has by then: by its lists, and by the gate, which is told that
/// it has them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_is_held_to_the_limits_the_conversation_has_by_then() {
    let [before, after] = ["before", "after"].map(|n| json!({ "n": n }));
    let this_one = json!([{ "function_id": READ, "arguments": after, "limited": true }]);
    for (limits, asks_about) in [
        (
            json!({ "allow": ["harness::*"], "ask": ["photos::*"] }),
            json!([]),
        ),
        (json!({ "allow": ["*"], "ask": ["mail::*"] }), this_one),
    ] {
        let case = format!("{limits} {asks_about}");
        let events = [&before, &after].map(|input| read_by("ade", input.clone()));
        let (_, calls) = on(gated(asks_about), |deps| async move {
            observes_reads(&deps, FOREVER).await;
            come(&deps, &events).await;
            record_becomes(&deps, |turn| turn["options"]["functions"] = limits).await;
            come(&deps, &events[1..]).await;
        })
        .await;
        let heard = [before.clone(), after.clone()];
        assert_eq!(passed_on(&calls), heard, "the second came again: {case}");
    }
}

/// Nobody can say that the gate allows a call when it isn't known what it was made
/// with: a list and a plain value name no argument, and a source that delivers by
/// itself doesn't say. In a project without a gate there is nobody to ask.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_whose_arguments_are_unknown_is_passed_on_only_without_a_gate() {
    let unknown = [json!("all"), json!([{ "album": "Lisbon" }])];
    let bare = json!({ "album": "Porto" });
    // Called with nothing, which is known.
    let known = [Value::Null, json!({ "album": "Faro" })];
    for (engine, has_gate) in [(gated(json!([])), true), (engine(), false)] {
        let mut events: Vec<_> = unknown.clone().map(|input| read_by("ade", input)).into();
        events.push(delivery(bare.clone()));
        events.extend(known.clone().map(|input| read_by("ade", input)));
        let (_, calls) = on(engine, |deps| async move {
            observes_reads(&deps, FOREVER).await;
            come(&deps, &events).await;
            assert!(deps.iii.is_observed(FEED_ID));
        })
        .await;
        let mut expected = known.to_vec();
        if !has_gate {
            expected.splice(0..0, [&unknown[0], &unknown[1], &bare].map(Value::clone));
        }
        assert_eq!(passed_on(&calls), expected, "has a gate: {has_gate}");
    }
}

/// Whether it is about the very call or about the function, as the rules are asked
/// again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_cannot_be_asked_about_a_call_drops_that_one_alone() {
    static AWAY_FOR: Mutex<Value> = Mutex::new(Value::Null);
    let call = json!({ "n": 1 });
    let asked = [Value::Null, call.clone(), json!({}), Value::Null];
    let given = call.clone();
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        gated(json!([])),
        |function, data| {
            function == EVALUATE
                && data["function_id"] == READ
                && data["arguments"] == *AWAY_FOR.lock().unwrap()
        },
        |deps| async move {
            observes_reads(&deps, JUDGED_FOR).await;
            for (at, away_for) in asked.into_iter().enumerate() {
                *AWAY_FOR.lock().unwrap() = away_for;
                tokio::time::sleep(JUDGED_FOR).await;
                let mut event = read_by("ade", given.clone());
                event["data"]["output"] = json!(at);
                come(&deps, &[event]).await;
            }
            assert!(deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    assert_eq!(passed_on(&calls), [json!(0), json!(3)]);
    assert_eq!(answered(&calls), [Value::Null]);
}

/// The gate's yes to a call is good for no longer than the rules it went by: they may
/// change while it is asked about the call, or about the function after that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_is_asked_about_again_when_the_rules_change_meanwhile() {
    static CHANGE_AT: Mutex<Value> = Mutex::new(Value::Null);
    static CHANGED: AtomicBool = AtomicBool::new(false);
    let (function, call) = (json!({}), json!({ "n": 1 }));
    for (change_at, judged_for) in [(&call, FOREVER), (&function, JUDGED_FOR)] {
        *CHANGE_AT.lock().unwrap() = Value::Null;
        CHANGED.store(false, Ordering::SeqCst);
        let (event, at) = (read_by("ade", call.clone()), change_at.clone());
        let (_, calls, _) = run_on_faulty_engine(
            json!({}),
            json!([]),
            None,
            gated(json!([])),
            |function, data| {
                if function != EVALUATE || data["function_id"] != READ {
                    return false;
                }
                let about_the_call = data["arguments"] == json!({ "n": 1 });
                let refused = about_the_call && CHANGED.load(Ordering::SeqCst);
                // This answer is a yes, and the rules change before it is heard. From
                // then on the call is refused.
                if data["arguments"] == *CHANGE_AT.lock().unwrap() {
                    crate::state::turn_changes("s_asked").fetch_add(1, Ordering::SeqCst);
                    CHANGED.store(true, Ordering::SeqCst);
                }
                refused
            },
            |deps| async move {
                // By a name of its own, as in the test below: each question is then asked
                // exactly once.
                let args = json!({ "function_id": READ, "session_id": "s_asked" });
                observes_judging_every(&deps, args, judged_for).await;
                *CHANGE_AT.lock().unwrap() = at;
                come(&deps, &[event]).await;
                assert!(deps.iii.is_observed(FEED_ID));
            },
        )
        .await;
        assert_eq!(passed_on(&calls), [] as [Value; 0], "{change_at}");
        let expected = [&function, &call, &function, &call, &function];
        assert_eq!(asked_of_reads(&calls), expected, "{change_at}");
    }
}

/// What the rules said runs out while the gate thinks about the call, and nobody told
/// the harness that they changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_answer_about_a_call_does_not_outlive_the_rules() {
    const GOOD_FOR: Duration = Duration::from_millis(600);
    let call = read_by("ade", json!({ "n": 1 }));
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        gated(json!([])),
        |function, data| {
            if function == EVALUATE && data["arguments"] == json!({ "n": 1 }) {
                std::thread::sleep(GOOD_FOR);
            }
            false
        },
        |deps| async move {
            // By a name of its own: what a test beside this one writes of its `s` would
            // count as a change that the harness is told of.
            let args = json!({ "function_id": READ, "session_id": "s_slow" });
            observes_judging_every(&deps, args, GOOD_FOR).await;
            // Without an `ask` list, which the answer about the call would go by too.
            let denied = json!({ "allow": ["*"], "deny": ["photos::*"] });
            record_becomes(&deps, |turn| turn["options"]["functions"] = denied).await;
            come(&deps, &[call]).await;
            tokio::time::sleep(GOOD_FOR).await;
            assert!(!deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    assert_eq!(passed_on(&calls), [] as [Value; 0]);
    assert_eq!(answered(&calls), [Value::Null, json!("not_allowed")]);
    // The gate allowed the call: it is the rules that kept it back.
    assert_eq!(asked_of_reads(&calls), [&json!({}), &json!({ "n": 1 })]);
}

/// The same while the private values are cut out of it, which comes after the yes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_is_slow_to_read_does_not_outlive_the_rules() {
    const GOOD_FOR: Duration = Duration::from_millis(600);
    static CHANGED: AtomicBool = AtomicBool::new(false);
    let given = json!({ "n": 1 });
    let call = read_by("ade", given.clone());
    let mut engine = gated(json!([]));
    engine["private"] = json!("qy_live_canary_7f3a91c2");
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        engine,
        |function, data| {
            if function == "secrets::form::scrub" && data["value"] == json!({ "n": 1 }) {
                std::thread::sleep(GOOD_FOR);
                CHANGED.store(true, Ordering::SeqCst);
            }
            function == EVALUATE && CHANGED.load(Ordering::SeqCst)
        },
        |deps| async move {
            observes_reads(&deps, GOOD_FOR).await;
            come(&deps, &[call]).await;
            tokio::time::sleep(GOOD_FOR).await;
            assert!(deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    assert!(CHANGED.load(Ordering::SeqCst));
    assert_eq!(passed_on(&calls), [] as [Value; 0]);
    assert!(asked_of_reads(&calls).contains(&&given));
}

/// What the rules say is good for no time at all here, so that every answer takes
/// longer. Asked again for that, the gate would be asked for ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_is_always_too_slow_still_lets_a_call_through() {
    let given = json!({ "n": 1 });
    let call = read_by("ade", given.clone());
    let (_, calls) = on(gated(json!([])), |deps| async move {
        observes_reads(&deps, Duration::ZERO).await;
        come(&deps, &[call]).await;
        assert!(deps.iii.is_observed(FEED_ID));
    })
    .await;
    assert_eq!(passed_on(&calls), [given]);
}

/// An event is there to be observed: nobody asks whether the agent may call it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_is_asked_about_a_function_and_not_about_an_event() {
    for (source, about) in [
        (SOURCE, vec!["harness::observe"]),
        (READ, vec!["harness::observe", READ]),
    ] {
        let mut event = read_by("ade", json!({ "n": 1 }));
        event["data"]["function_id"] = json!(source);
        let (_, calls) = on(gated(json!([])), |deps| async move {
            observes(&deps, json!({ "function_id": source })).await;
            tokio::time::sleep(JUDGED_FOR).await;
            come(&deps, &[event]).await;
        })
        .await;
        assert_eq!(passed_on(&calls), [json!({ "n": 1 })], "{source}");
        let asked = told(&calls, EVALUATE).into_iter();
        let asked: BTreeSet<_> = asked
            .map(|asked| asked["function_id"].as_str().unwrap())
            .collect();
        assert_eq!(asked, about.into_iter().collect(), "{source}");
    }
}
