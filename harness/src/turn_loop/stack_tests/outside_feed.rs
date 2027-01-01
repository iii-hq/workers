//! What is observed for a conversation while none of its turns observes it, on the
//! fake engine of the turn's own tests.
//!
//! Each test has a conversation of its own: what changes the record of one counts for
//! all that is observed for it in this process. And each waits for what has to come,
//! never for a time: that something doesn't come is seen by what comes after it.
use super::outside::{GATE, from_widgets, of, on, runs, the_agent_read_enough};
use super::*;
use crate::functions::outside::feed::{FEED_ID, ON_EVENT_ID, register_judging_every};
use crate::private_form::Held;
use std::sync::atomic::{AtomicBool, Ordering};

type Calls = [(String, Value)];

const EVALUATE: &str = "approval::evaluate";
const PRE_CALL: &str = crate::hooks::ON_PRE_CALL_FN;
const SCRUB: &str = "secrets::form::scrub";
const SOURCE: &str = "photos::on-change";
/// The worker's observer, and the harness's of the source.
const THEIRS: &str = "app-1";
const OURS: &str = "outside-feed-app-1";
/// How long a yes is good for here, and for ever in a test.
const JUDGED_FOR: Duration = Duration::from_millis(150);
const FOR_EVER: Duration = Duration::from_secs(600);
/// What has to come comes long before.
const COMES: Duration = Duration::from_secs(5);

/// What `calls` has of the engine's messages of `kind`.
fn told<'a>(calls: &'a Calls, kind: &str) -> Vec<&'a Value> {
    let of_kind = calls.iter().filter(|(f, _)| f == kind);
    of_kind.map(|(_, message)| message).collect()
}

/// What came to the engine until now.
async fn now(deps: &Deps) -> Vec<(String, Value)> {
    let calls = CallRequest::new("test::calls", json!({}));
    serde_json::from_value(deps.iii.call(calls).await.unwrap()).unwrap()
}

/// Waits until `came` finds `what` in what came to the engine.
async fn until(deps: &Deps, what: &str, came: impl Fn(&Calls) -> bool) {
    let looks = async {
        while !came(&now(deps).await) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let looked = tokio::time::timeout(COMES, looks).await;
    assert!(looked.is_ok(), "{what} didn't come");
}

/// Waits until the worker's observer is there, or is there no more.
async fn until_observed(deps: &Deps, observed: bool) {
    let looks = async {
        while deps.iii.is_observed(FEED_ID) != observed {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let looked = tokio::time::timeout(COMES, looks).await;
    assert!(looked.is_ok(), "observed: {}", !observed);
}

async fn engine_sends(deps: &Deps, frames: &[Value]) {
    let call = CallRequest::new("test::frames", json!({ "frames": frames }));
    deps.iii.call(call).await.unwrap();
}

/// The engine delivers `events` at once, and the harness has taken them all.
async fn hears(deps: &Deps, events: &[Value]) {
    engine_sends(deps, events).await;
    until(deps, "the harness's answer to an event", |calls| {
        let answers = told(calls, "invocationresult");
        let answered = |event: &Value| {
            let id = &event["invocation_id"];
            answers.iter().any(|answer| answer["invocation_id"] == *id)
        };
        events.iter().all(answered)
    })
    .await;
}

/// The worker observes [`SOURCE`] for `session`, and the harness has said yes or no.
async fn observes(deps: &Deps, session: &str, args: Value) {
    observes_judging_every(deps, session, args, JUDGED_FOR).await;
}

async fn observes_judging_every(deps: &Deps, session: &str, args: Value, judged_for: Duration) {
    register_judging_every(&Arc::new(deps.clone()), judged_for);
    let mut given = json!({ "session_id": session, "by": "widget:w1@1", "function_id": SOURCE });
    given
        .as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    let added = json!({ "type": "observeradded", "function_id": FEED_ID, "revision": 2,
        "observer": { "id": THEIRS, "args": given, "filters": {},
            "target": "widgets::on-event", "capture": ["output"] } });
    engine_sends(deps, &[added]).await;
    until(deps, "the harness's yes or no", |calls| {
        !answered(calls).is_empty()
    })
    .await;
}

/// A call of the harness's function that takes the events.
fn on_event(data: Value) -> Value {
    json!({ "type": "invokefunction", "invocation_id": uuid::Uuid::new_v4().to_string(),
        "function_id": ON_EVENT_ID, "data": data })
}

/// A delivery of the engine, through the harness's observer `ours`.
fn through(ours: &str, data: Value) -> Value {
    let mut delivery = on_event(data);
    delivery["activation"] = json!({ "observer_id": ours, "activation_id": "a1" });
    delivery
}

/// The same, through the one of the source.
fn delivery(data: Value) -> Value {
    through(OURS, data)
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

/// An event of the source's own worker.
fn event(output: Value) -> Value {
    call_of("photos", None, output)
}

/// The engine, where `session` had a turn that may do anything.
fn engine(session: &str) -> Value {
    json!({ "session": session, "observes": true, FEED_ID: { "observers": [] } })
}

/// The same, with a gate that says yes.
fn gated(session: &str) -> Value {
    let mut engine = engine(session);
    engine[PRE_CALL] = json!({ "decision": "continue", "targets": [GATE] });
    engine[EVALUATE] = json!({ "verdict": "allow" });
    engine
}

fn passed_on(calls: &Calls) -> Vec<Value> {
    let feedings = told(calls, FEED_ID).into_iter();
    feedings
        .map(|feeding| {
            assert_eq!(feeding["observer"], THEIRS);
            feeding["event"].clone()
        })
        .collect()
}

/// Waits until `event` was passed on.
async fn until_passed_on(deps: &Deps, event: &Value) {
    until(deps, &event.to_string(), |calls| {
        passed_on(calls).contains(event)
    })
    .await;
}

/// What the harness answered of the worker's observer, a code when it refused it.
fn answered(calls: &Calls) -> Vec<Value> {
    let acks = told(calls, "observerack").into_iter();
    acks.filter(|ack| ack["id"] == THEIRS)
        .map(|ack| ack["error"]["code"].clone())
        .collect()
}

/// Waits until the harness ended what it had said yes to. Whatever it passes on goes
/// out before that, by the same connection.
async fn until_ended(deps: &Deps) {
    until(deps, "the end", |calls| answered(calls).len() == 2).await;
    until_observed(deps, false).await;
}

/// Every call the harness makes leaves on one connection, so a source tells of the
/// calls of each conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_another_conversation_was_answered_never_leaves_the_harness() {
    let (own, sub_agent, another) = ("feed-own", "feed-own-child", "feed-own-another");
    let mut engine = engine(own);
    let turn_of = |session: &str, parent: Option<&str>| {
        json!({ "session_id": session, "turn_id": "t9", "status": "running", "step": 1,
            "turn_count": 1, "depth": 1, "options": { "model": "fake", "max_turns": 16 },
            "calls": {}, "created_at": 1, "updated_at": 1,
            "parent": parent.map(|session| json!({ "session_id": session, "turn_id": "t1",
                "function_call_id": "fc" })) })
    };
    engine["other_turns"] = json!({
        sub_agent: turn_of(sub_agent, Some(own)), another: turn_of(another, None) });
    let harness = crate::engine_worker_name();
    // A source that delivers by itself sends its event bare.
    let bare = json!({ "album": "Lisbon" });
    let (_, calls) = on(engine, |deps| async move {
        let asks = json!({ "args": bare, "filters": { "input.n": { "$eq": 1 } } });
        observes(&deps, own, asks).await;
        until_observed(&deps, true).await;
        let mut of_the_source = bare.clone();
        of_the_source["_caller_worker_id"] = json!("w9");
        for heard in [
            // Anybody can call a function: through no observer, it is no event.
            on_event(json!({ "observer_id": OURS, "function_id": SOURCE, "output": "forged" })),
            call_of(&harness, Some(own), json!("own")),
            call_of(&harness, Some(sub_agent), json!("its sub-agent's")),
            call_of(&harness, Some(another), json!("another's")),
            call_of(&harness, None, json!("the harness's own")),
            event(json!("the worker's")),
            event(json!("x".repeat(70_000))),
            delivery(of_the_source),
        ] {
            hears(&deps, &[heard]).await;
        }
        until_passed_on(&deps, &bare).await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_turn_would_not_observe_by_itself_is_not_observed() {
    let session = "feed-refused";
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
        let mut engine = engine(session);
        engine
            .as_object_mut()
            .unwrap()
            .extend(rules.as_object().unwrap().clone());
        let (_, calls) = on(engine, |deps| async move {
            observes(&deps, session, json!({})).await;
            assert!(!deps.iii.is_observed(FEED_ID));
        })
        .await;
        assert_eq!(answered(&calls), [json!(code)], "{rules}");
        let sources = told(&calls, "observe");
        assert!(sources.iter().all(|one| one["id"] != OURS), "{rules}");
    }
}

/// The turn's record of `session`, with the source denied.
async fn with_the_source_denied(deps: &Deps, session: &str) -> TurnRecord {
    let turn = crate::state::get_turn(&deps.iii, session, 2_000).await;
    let mut turn = turn.unwrap().unwrap();
    let functions = turn.options.functions.as_mut().unwrap();
    functions.deny.push("photos::*".into());
    turn
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rules_made_tighter_end_what_is_observed() {
    let session = "feed-tighter";
    let (_, calls) = on(engine(session), |deps| async move {
        observes(&deps, session, json!({})).await;
        hears(&deps, &[event(json!("before"))]).await;
        until_passed_on(&deps, &json!("before")).await;
        // Written where nobody tells the harness.
        let turn = with_the_source_denied(&deps, session).await;
        let set = json!({ "scope": "harness_turn", "key": session, "value": turn });
        let set = CallRequest::new("state::set", set);
        deps.iii.call(set).await.unwrap();
        // The yes of before is over by then, however slow this machine is.
        tokio::time::sleep(JUDGED_FOR).await;
        hears(&deps, &[event(json!("after"))]).await;
        until_ended(&deps).await;
        until(&deps, "the end of the harness's own observer", |calls| {
            let ended = told(calls, "unobserve");
            ended.iter().any(|one| one["id"] == OURS)
        })
        .await;
    })
    .await;
    assert_eq!(passed_on(&calls), [json!("before")]);
    assert_eq!(answered(&calls), [Value::Null, json!("not_allowed")]);
}

/// What the harness writes itself it doesn't wait to find out: not one of the events
/// that come right after goes out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_harness_changes_counts_at_once() {
    let session = "feed-changed";
    let (_, calls) = on(engine(session), |deps| async move {
        observes_judging_every(&deps, session, json!({}), FOR_EVER).await;
        hears(&deps, &[event(json!("before"))]).await;
        until_passed_on(&deps, &json!("before")).await;
        let turn = with_the_source_denied(&deps, session).await;
        let put = crate::state::put_turn(&deps.iii, &turn, 2_000).await;
        put.unwrap();
        let burst: Vec<_> = (0..60).map(|n| event(json!(n))).collect();
        hears(&deps, &burst).await;
        until_ended(&deps).await;
    })
    .await;
    assert_eq!(passed_on(&calls), [json!("before")]);
    assert_eq!(answered(&calls), [Value::Null, json!("not_allowed")]);
}

/// The harness takes `event` while the gate can't be asked, and has dropped it: the next
/// one may find the gate there again.
async fn hears_without_the_gate(deps: &Deps, event: Value) {
    let asked = runs(&now(deps).await, EVALUATE);
    hears(deps, &[event]).await;
    until(deps, "the question to the gate", |calls| {
        runs(calls, EVALUATE) > asked
    })
    .await;
}

/// The gate says what it goes by changed, by its functions having run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_is_asked_again_when_its_rules_change() {
    static AWAY: AtomicBool = AtomicBool::new(false);
    let session = "feed-gate-changed";
    let changes = ["approval::set-mode", "approval::on-config-change"];
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        gated(session),
        |function, _| function == EVALUATE && AWAY.load(Ordering::SeqCst),
        |deps| async move {
            observes_judging_every(&deps, session, json!({}), FOR_EVER).await;
            for function in changes {
                AWAY.store(true, Ordering::SeqCst);
                let rules = format!("outside-rules-{function}");
                hears(
                    &deps,
                    &[through(&rules, json!({ "function_id": function }))],
                )
                .await;
                hears_without_the_gate(&deps, event(json!("refused"))).await;
                AWAY.store(false, Ordering::SeqCst);
                hears(&deps, &[event(json!(function))]).await;
                until_passed_on(&deps, &json!(function)).await;
            }
            assert!(deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    assert_eq!(passed_on(&calls), changes.map(|function| json!(function)));
    let observed = told(&calls, "observe");
    for function in changes {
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
    let session = "feed-unreadable";
    let harness = crate::engine_worker_name();
    let bare = json!({ "album": "Lisbon" });
    let (_, calls) = on(engine(session), |deps| async move {
        observes(&deps, session, json!({})).await;
        for (field, value) in [
            ("status", json!("replayed")),
            ("started_at_ms", json!(1.5)),
            ("invocation_id", Value::Null),
        ] {
            let mut theirs = call_of(&harness, Some("feed-unreadable-another"), json!("its"));
            theirs["data"][field] = value;
            hears(&deps, &[theirs]).await;
        }
        hears(&deps, &[delivery(bare.clone())]).await;
        until_passed_on(&deps, &bare).await;
    })
    .await;
    assert_eq!(passed_on(&calls), [json!({ "album": "Lisbon" })]);
}

/// A source that isn't there is waited for, and holds back no other: the engine is
/// answered soon. What the source says later ends it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_source_that_comes_late_may_still_refuse() {
    let session = "feed-late";
    let mut engine = engine(session);
    engine["observes"] = json!("pending");
    let (_, calls) = on(engine, |deps| async move {
        observes(&deps, session, json!({})).await;
        until_observed(&deps, true).await;
        let refused = json!({ "type": "observerstatechanged", "id": OURS, "state": "error",
            "reason": { "code": "invalid_args", "message": "no such album" }, "fires": 0 });
        engine_sends(&deps, &[refused]).await;
        until_ended(&deps).await;
    })
    .await;
    assert_eq!(answered(&calls), [Value::Null, json!("invalid_args")]);
}

/// What the person typed in a private form.
const KEY: &str = "qy_live_canary_7f3a91c2";

/// Repeated by a worker: in an event, by which of its filters an event matches, and in
/// the reason a source gives. It counts as read by the conversation's widgets, and not
/// by its agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_private_value_reaches_the_code_of_a_widget() {
    let sale =
        |key: &str, why: &str| json!({ "key": key, "total": 700, "why": format!("{key} {why}") });
    let (first, last) = ("was refused", "was refused again");
    for (n, (filters, heard)) in [
        (json!({}), true),
        (json!({ "output.total": { "$gte": 500 } }), true),
        (json!({ "output.key": { "$prefix": "qy_live" } }), false),
        (json!({ "output.key": { "$eq": KEY } }), false),
    ]
    .into_iter()
    .enumerate()
    {
        let session = format!("feed-private-{n}");
        let mut engine = engine(&session);
        engine["private"] = json!(KEY);
        let given = json!({ "filters": filters });
        let (_, calls) = on(engine, |deps| async move {
            the_agent_read_enough(&deps, &session, KEY).await;
            observes(&deps, &session, given).await;
            hears(&deps, &[event(sale(KEY, first))]).await;
            hears(&deps, &[event(sale(KEY, last))]).await;
            // They are taken one after the other, and what is passed on goes out before
            // the next one is looked at.
            until(&deps, "the last event", |calls| {
                told(calls, SCRUB)
                    .iter()
                    .any(|text| text.to_string().contains(last))
            })
            .await;
            if heard {
                until_passed_on(&deps, &sale("[private]", last)).await;
            }
            engine_sends(&deps, &[refuses(&no_album(KEY))]).await;
            until_ended(&deps).await;
        })
        .await;
        let cut = match heard {
            true => vec![sale("[private]", first), sale("[private]", last)],
            false => vec![],
        };
        assert_eq!(passed_on(&calls), cut, "{filters}");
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
fn reasons(calls: &Calls) -> Vec<Value> {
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
    let session = "feed-private-refused";
    let mut engine = engine(session);
    engine["private"] = json!(KEY);
    engine["observes"] = json!("error");
    engine["refused"] = no_album(KEY);
    let (_, calls) = on(engine, |deps| async move {
        the_agent_read_enough(&deps, session, KEY).await;
        observes(&deps, session, json!({})).await;
        until_observed(&deps, false).await;
    })
    .await;
    let reasons = reasons(&calls);
    assert!(!reasons.is_empty());
    for reason in reasons {
        assert_eq!(reason, no_album("[private]"));
    }
}

/// A call that a widget of `session` makes.
fn asks(session: &str, function: &str) -> crate::functions::outside::CallRequest {
    let mut call = of(function);
    call.session_id = session.into();
    call
}

/// A code is read like a message, and both at once: they count as one answer. Held back,
/// nothing of the source's is left, its code neither.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_source_says_is_held_back_with_its_code() {
    let in_the_code = json!({ "code": KEY, "message": "No such album." });
    let held = json!({ "code": Held::Again.code(), "message": Held::Again.told() });
    for (before, said, read) in [
        (4, no_album(KEY), no_album("[private]")),
        (5, in_the_code, held),
    ] {
        let session = format!("feed-private-after-{before}");
        let mut engine = engine(&session);
        engine["private"] = json!(KEY);
        for n in 0..before {
            let why = json!({ "why": format!("{KEY} was refused by {n}") });
            engine[format!("photos::of-{n}")] = why;
        }
        let (_, calls) = on(engine, |deps| async move {
            for n in 0..before {
                from_widgets(&deps, asks(&session, &format!("photos::of-{n}"))).await;
            }
            observes(&deps, &session, json!({})).await;
            engine_sends(&deps, &[refuses(&said)]).await;
            until_ended(&deps).await;
        })
        .await;
        assert_eq!(reasons(&calls), [Value::Null, read], "after {before}");
    }
}

/// An agent is answered so many things with a private value cut out, and then none. Its
/// widgets have a count of their own: a busy one takes nothing from the agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_widget_is_answered_counts_as_no_answer_of_its_agents() {
    let session = "feed-private-counts";
    let mut engine = json!({ "session": session, "private": KEY });
    let ids: Vec<_> = (0..7).map(|n| format!("photos::of-{n}")).collect();
    for id in &ids {
        engine[id] = json!({ "why": format!("{KEY} was refused by {id}") });
    }
    let ((widgets, agents), _) = on(engine, |deps| async move {
        let mut widgets = Vec::new();
        for id in &ids[..6] {
            widgets.push(from_widgets(&deps, asks(session, id)).await);
        }
        let everything: crate::types::turn::FunctionPolicy =
            serde_json::from_value(json!({ "allow": ["*"] })).unwrap();
        let (engine, given) = (deps.engine().await, json!({}));
        let policy = CompiledPolicy::from(Some(&everything));
        let agents = Box::pin(crate::functions::observe::invoke(
            &deps, &engine, &policy, &ids[6], None, &given, session, false, None,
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
    let session = "feed-gate-away";
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        gated(session),
        |function, _| function == EVALUATE && AWAY.load(Ordering::SeqCst),
        |deps| async move {
            observes(&deps, session, json!({})).await;
            for (says, away) in [("before", false), ("meanwhile", true), ("after", false)] {
                AWAY.store(away, Ordering::SeqCst);
                // The yes of before is over by then, however slow this machine is.
                tokio::time::sleep(JUDGED_FOR).await;
                if away {
                    hears_without_the_gate(&deps, event(json!(says))).await;
                } else {
                    hears(&deps, &[event(json!(says))]).await;
                    until_passed_on(&deps, &json!(says)).await;
                }
            }
            assert!(deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    assert_eq!(passed_on(&calls), [json!("before"), json!("after")]);
    // Once as it was observed, and for each event.
    assert_eq!(runs(&calls, EVALUATE), 4);
}
