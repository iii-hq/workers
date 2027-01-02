//! What is observed for a conversation while none of its turns observes it, on the
//! fake engine of the turn's own tests.
//!
//! Each test has a conversation of its own: what changes the record of one counts for
//! all that is observed for it in this process. And each waits for what has to come,
//! never for a time: that something doesn't come is seen by what comes after it.
use super::outside::{GATE, from_widgets, of, on, runs, the_agent_read_enough};
use super::*;
use crate::functions::outside::feed::{FEED_ID, ON_EVENT_ID, register_judging_every};
use crate::functions::outside::{Decision, JudgeRequest, judge};
use crate::private_form::Held;
use std::collections::BTreeSet;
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
            "target": "cockpit::widgets::on-event", "capture": ["output"] } });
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
            // Anybody can call a function: through no observer, it is no event, though it reads as one.
            on_event(event(json!("forged"))["data"].clone()),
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
    // Once as it was observed, and for each event: no yes runs out here.
    assert_eq!(runs(&calls, EVALUATE), 1 + 2 * changes.len());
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
                let asked = runs(&now(&deps).await, EVALUATE);
                if away {
                    hears_without_the_gate(&deps, event(json!(says))).await;
                } else {
                    hears(&deps, &[event(json!(says))]).await;
                    until_passed_on(&deps, &json!(says)).await;
                }
                // Not how often: a yes that runs out meanwhile is asked for again.
                assert!(runs(&now(&deps).await, EVALUATE) > asked, "{says}");
            }
            assert!(deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    assert_eq!(passed_on(&calls), [json!("before"), json!("after")]);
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

async fn observes_reads(deps: &Deps, session: &str, judged_for: Duration) {
    let args = json!({ "function_id": READ });
    observes_judging_every(deps, session, args, judged_for).await;
}

/// The harness takes `events` one after the other. Of those sent at once any may be first.
async fn hears_each(deps: &Deps, events: &[Value]) {
    for event in events {
        hears(deps, std::slice::from_ref(event)).await;
    }
}

/// The same as [`gated`], but the gate asks the person about what `asks_about` names.
fn gated_asking(session: &str, asks_about: Value) -> Value {
    let mut engine = gated(session);
    engine["asks_about"] = asks_about;
    engine
}

/// What the gate was asked about [`READ`]: the arguments.
fn asked_of_reads(calls: &Calls) -> Vec<&Value> {
    let asked = told(calls, EVALUATE).into_iter();
    asked
        .filter(|asked| asked["function_id"] == READ)
        .map(|asked| &asked["arguments"])
        .collect()
}

/// The same, until it was asked about the call with `arguments`: nothing that came before
/// that call is asked about any more by then.
fn asked_before<'a>(calls: &'a Calls, arguments: &Value) -> Vec<&'a Value> {
    let asked = asked_of_reads(calls).into_iter();
    asked.take_while(|asked| *asked != arguments).collect()
}

/// The gate allows the agent's own `harness::observe`, and asks the person about the
/// function that it would hear.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_function_the_gate_asks_about_is_not_observed() {
    let session = "feed-asked-about";
    let engine = gated_asking(session, json!([{ "function_id": READ }]));
    let (judged, calls) = on(engine, |deps| async move {
        observes_reads(&deps, session, FOR_EVER).await;
        assert!(!deps.iii.is_observed(FEED_ID));
        let observe = JudgeRequest {
            session_id: session.into(),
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
    let session = "feed-private-asked-about";
    let mut engine = gated_asking(session, json!([{ "function_id": READ }]));
    engine["private"] = json!(KEY);
    engine["asks_because"] = json!(format!("{KEY} is no album"));
    let (_, calls) = on(engine, |deps| async move {
        observes_reads(&deps, session, FOR_EVER).await;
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
    let session = "feed-own-arguments";
    let given = ["Lisbon", "Private", "Porto"].map(|album| json!({ "album": album }));
    let [lisbon, private, porto] = &given;
    let asks_about = json!([{ "function_id": READ, "arguments": private }]);
    let events = given.clone().map(|input| read_by("ade", input));
    let (_, calls) = on(gated_asking(session, asks_about), |deps| async move {
        observes_reads(&deps, session, FOR_EVER).await;
        hears_each(&deps, &events).await;
        until_passed_on(&deps, porto).await;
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
    let session = "feed-private-kept-back";
    let private = json!({ "album": "Private" });
    let lisbon = json!({ "album": "Lisbon", "key": KEY });
    let asks_about = json!([{ "function_id": READ, "arguments": private }]);
    let mut engine = gated_asking(session, asks_about);
    engine["private"] = json!(KEY);
    let answered = |input: &Value, n: usize| {
        let mut call = read_by("ade", input.clone());
        call["data"]["output"] = json!({ "n": n, "key": KEY });
        call
    };
    let mut events: Vec<_> = (0..9).map(|n| answered(&private, n)).collect();
    events.push(answered(&lisbon, 9));
    let last = &json!({ "n": 9, "key": "[private]" });
    let (_, calls) = on(engine, |deps| async move {
        observes_reads(&deps, session, FOR_EVER).await;
        hears_each(&deps, &events).await;
        until_passed_on(&deps, last).await;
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
    let [input, last] = &["Lisbon", "Porto"].map(|album| json!({ "album": album }));
    for (worker, heard) in [("approval-gate", false), ("ade", true)] {
        let session = format!("feed-called-by-{worker}");
        let engine = gated(&session);
        let events = [(worker, input), ("ade", last)].map(|(by, input)| read_by(by, input.clone()));
        let (_, calls) = on(engine, |deps| async move {
            observes_reads(&deps, &session, JUDGED_FOR).await;
            // The yes of before is over by then, however slow this machine is.
            tokio::time::sleep(JUDGED_FOR).await;
            hears_each(&deps, &events).await;
            until_passed_on(&deps, last).await;
            assert!(deps.iii.is_observed(FEED_ID));
        })
        .await;
        assert_eq!(passed_on(&calls).contains(input), heard, "{worker}");
        let asked = asked_before(&calls, last);
        assert_eq!(asked.len() > 1, heard, "{worker}: {asked:?}");
    }
}

/// The record of the conversation is another now, and the harness isn't told.
async fn record_becomes(deps: &Deps, session: &str, change: impl FnOnce(&mut Value)) {
    let turn = crate::state::get_turn(&deps.iii, session, 2_000).await;
    let mut turn = json!(turn.unwrap().unwrap());
    change(&mut turn);
    let set = json!({ "scope": "harness_turn", "key": session, "value": turn });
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
    for (n, (functions, asks_about, then, code)) in [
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
    ]
    .into_iter()
    .enumerate()
    {
        let case = &format!("{functions} {asks_about} {then:?}");
        let session = format!("feed-no-longer-{n}");
        let mut engine = gated_asking(&session, asks_about);
        engine["turn_functions"] = functions;
        let before = &json!({ "n": "before" });
        let (_, calls) = on(engine, |deps| async move {
            observes_reads(&deps, &session, JUDGED_FOR).await;
            hears(&deps, &[read_by("ade", before.clone())]).await;
            until_passed_on(&deps, before).await;
            record_becomes(&deps, &session, |turn| match then {
                Some(functions) => turn["options"]["functions"] = functions,
                None => *turn = Value::Null,
            })
            .await;
            // The yes of before is over by then, however slow this machine is.
            tokio::time::sleep(JUDGED_FOR).await;
            hears(&deps, &[read_by("ade", json!({ "n": "after" }))]).await;
            until_ended(&deps).await;
            let what = format!("the end of the harness's own observer: {case}");
            until(&deps, &what, |calls| {
                let ended = told(calls, "unobserve");
                ended.iter().any(|one| one["id"] == OURS)
            })
            .await;
        })
        .await;
        assert_eq!(passed_on(&calls), [json!({ "n": "before" })], "{case}");
        assert_eq!(answered(&calls), [Value::Null, json!(code)], "{case}");
    }
}

/// What was said as it was observed still holds, and each call is held to the limits
/// that the conversation has by then: by its lists, and by the gate, which is told that
/// it has them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_is_held_to_the_limits_the_conversation_has_by_then() {
    let [before, after, last] = &["before", "after", "last"].map(|n| json!({ "n": n }));
    let this_one = json!([{ "function_id": READ, "arguments": after, "limited": true }]);
    let records = |calls: &Calls| {
        let of_records = calls
            .iter()
            .filter(|(_, data)| data["scope"] == "harness_turn");
        of_records.count()
    };
    for (n, (limits, asks_about)) in [
        (
            json!({ "allow": ["harness::*"], "ask": ["photos::*"] }),
            json!([]),
        ),
        (json!({ "allow": ["*"], "ask": ["mail::*"] }), this_one),
    ]
    .into_iter()
    .enumerate()
    {
        let case = format!("{limits} {asks_about}");
        let session = format!("feed-limits-by-then-{n}");
        let engine = gated_asking(&session, asks_about);
        let (_, calls) = on(engine, |deps| async move {
            observes_reads(&deps, &session, FOR_EVER).await;
            let events = [before, after].map(|input| read_by("ade", input.clone()));
            hears_each(&deps, &events).await;
            until_passed_on(&deps, after).await;
            record_becomes(&deps, &session, |turn| {
                turn["options"]["functions"] = limits;
            })
            .await;
            let read = records(&now(&deps).await);
            hears(&deps, &events[1..]).await;
            // The limits it is held to are the ones that were read for it: with none again,
            // the next one goes out.
            until(&deps, "the look at the limits", |calls| {
                records(calls) > read
            })
            .await;
            record_becomes(&deps, &session, |turn| {
                turn["options"]["functions"] = json!({ "allow": ["*"] });
            })
            .await;
            hears(&deps, &[read_by("ade", last.clone())]).await;
            until_passed_on(&deps, last).await;
        })
        .await;
        let heard = [before, after, last].map(Value::clone);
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
    let known = &[Value::Null, json!({ "album": "Faro" })];
    for has_gate in [true, false] {
        let session = format!("feed-arguments-unknown-{has_gate}");
        let engine = match has_gate {
            true => gated(&session),
            false => engine(&session),
        };
        let mut events: Vec<_> = unknown.clone().map(|input| read_by("ade", input)).into();
        events.push(delivery(bare.clone()));
        events.extend(known.clone().map(|input| read_by("ade", input)));
        let (_, calls) = on(engine, |deps| async move {
            observes_reads(&deps, &session, FOR_EVER).await;
            hears_each(&deps, &events).await;
            until_passed_on(&deps, &known[1]).await;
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
    let session = "feed-gate-away-for-one";
    let call = json!({ "n": 1 });
    let asked = [Value::Null, call.clone(), json!({}), Value::Null];
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        gated(session),
        |function, data| {
            function == EVALUATE
                && data["function_id"] == READ
                && data["arguments"] == *AWAY_FOR.lock().unwrap()
        },
        |deps| async move {
            observes_reads(&deps, session, JUDGED_FOR).await;
            for (at, away_for) in asked.into_iter().enumerate() {
                let heard = away_for.is_null();
                *AWAY_FOR.lock().unwrap() = away_for;
                // The yes of before is over by then, however slow this machine is.
                tokio::time::sleep(JUDGED_FOR).await;
                let mut event = read_by("ade", call.clone());
                event["data"]["output"] = json!(at);
                let asked = asked_of_reads(&now(&deps).await).len();
                hears(&deps, &[event]).await;
                if heard {
                    until_passed_on(&deps, &json!(at)).await;
                } else {
                    // About the call, and then about the function. It is dropped by that.
                    until(&deps, "both questions to the gate", |calls| {
                        asked_of_reads(calls).len() >= asked + 2
                    })
                    .await;
                }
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
    const SESSION: &str = "feed-asked-again";
    static CHANGE_AT: Mutex<Value> = Mutex::new(Value::Null);
    static CHANGED: AtomicBool = AtomicBool::new(false);
    let (function, call, last) = (&json!({}), &json!({ "n": 1 }), &json!({ "n": 2 }));
    let expected = [function, call, function, call, function];
    for (change_at, judged_for) in [(call, FOR_EVER), (function, JUDGED_FOR)] {
        *CHANGE_AT.lock().unwrap() = Value::Null;
        CHANGED.store(false, Ordering::SeqCst);
        let (_, calls, _) = run_on_faulty_engine(
            json!({}),
            json!([]),
            None,
            gated(SESSION),
            |function, data| {
                if function != EVALUATE || data["function_id"] != READ {
                    return false;
                }
                let about_the_call = data["arguments"] == json!({ "n": 1 });
                let refused = about_the_call && CHANGED.load(Ordering::SeqCst);
                // This answer is a yes, and the rules change before it is heard. From
                // then on the call is refused.
                if data["arguments"] == *CHANGE_AT.lock().unwrap() {
                    crate::state::turn_changes(SESSION).fetch_add(1, Ordering::SeqCst);
                    CHANGED.store(true, Ordering::SeqCst);
                }
                refused
            },
            |deps| async move {
                observes_reads(&deps, SESSION, judged_for).await;
                // The yes of before is over by then, however slow this machine is.
                tokio::time::sleep(JUDGED_FOR).await;
                *CHANGE_AT.lock().unwrap() = change_at.clone();
                hears(&deps, &[read_by("ade", call.clone())]).await;
                until(&deps, "the last question about the call", |calls| {
                    asked_of_reads(calls).len() >= expected.len()
                })
                .await;
                // No rule changes any more, or the next one is asked about for ever.
                *CHANGE_AT.lock().unwrap() = Value::Null;
                hears(&deps, &[read_by("ade", last.clone())]).await;
                until_passed_on(&deps, last).await;
                assert!(deps.iii.is_observed(FEED_ID));
            },
        )
        .await;
        assert_eq!(passed_on(&calls), [json!({ "n": 2 })], "{change_at}");
        assert_eq!(asked_before(&calls, last), expected, "{change_at}");
    }
}

/// What the rules said runs out while the gate thinks about the call, and nobody told
/// the harness that they changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_answer_about_a_call_does_not_outlive_the_rules() {
    const GOOD_FOR: Duration = Duration::from_millis(600);
    let session = "feed-slow-answer";
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        gated(session),
        |function, data| {
            if function == EVALUATE && data["arguments"] == json!({ "n": 1 }) {
                std::thread::sleep(GOOD_FOR);
            }
            false
        },
        |deps| async move {
            observes_reads(&deps, session, GOOD_FOR).await;
            // Without an `ask` list, which the answer about the call would go by too.
            let denied = json!({ "allow": ["*"], "deny": ["photos::*"] });
            record_becomes(&deps, session, |turn| {
                turn["options"]["functions"] = denied;
            })
            .await;
            hears(&deps, &[read_by("ade", json!({ "n": 1 }))]).await;
            until_ended(&deps).await;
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
    const ANSWER: &str = "read slowly";
    static CHANGED: AtomicBool = AtomicBool::new(false);
    let session = "feed-slow-to-read";
    let [given, last] = &[1, 2].map(|n| json!({ "n": n }));
    // Not the arguments again: those are cut before the gate is asked.
    let mut call = read_by("ade", given.clone());
    call["data"]["output"] = json!(ANSWER);
    let mut engine = gated(session);
    engine["private"] = json!(KEY);
    let (_, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        engine,
        |function, data| {
            if function == SCRUB && data["value"] == ANSWER {
                std::thread::sleep(GOOD_FOR);
                CHANGED.store(true, Ordering::SeqCst);
            }
            function == EVALUATE && CHANGED.load(Ordering::SeqCst)
        },
        |deps| async move {
            observes_reads(&deps, session, GOOD_FOR).await;
            hears(&deps, &[call]).await;
            // The rules are asked last. With no answer it is dropped, and the next one may
            // find the gate there again.
            until(&deps, "the question about the rules", |calls| {
                let mut since = calls
                    .iter()
                    .skip_while(|(function, data)| function != SCRUB || data["value"] != ANSWER);
                since.any(|(function, data)| {
                    function == EVALUATE && data["function_id"] == "harness::observe"
                })
            })
            .await;
            assert!(CHANGED.swap(false, Ordering::SeqCst));
            hears(&deps, &[read_by("ade", last.clone())]).await;
            until_passed_on(&deps, last).await;
            assert!(deps.iii.is_observed(FEED_ID));
        },
    )
    .await;
    assert_eq!(passed_on(&calls), [json!({ "n": 2 })]);
    assert!(asked_of_reads(&calls).contains(&given));
}

/// What the rules say is good for no time at all here, so that every answer takes
/// longer. Asked again for that, the gate would be asked for ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_is_always_too_slow_still_lets_a_call_through() {
    let session = "feed-gate-too-slow";
    let given = &json!({ "n": 1 });
    let (_, calls) = on(gated(session), |deps| async move {
        observes_reads(&deps, session, Duration::ZERO).await;
        hears(&deps, &[read_by("ade", given.clone())]).await;
        until_passed_on(&deps, given).await;
        assert!(deps.iii.is_observed(FEED_ID));
    })
    .await;
    assert_eq!(passed_on(&calls), [json!({ "n": 1 })]);
}

/// An event is there to be observed: nobody asks whether the agent may call it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_is_asked_about_a_function_and_not_about_an_event() {
    let given = &json!({ "n": 1 });
    for (source, about) in [
        (SOURCE, vec!["harness::observe"]),
        (READ, vec!["harness::observe", READ]),
    ] {
        let session = format!("feed-asked-of-{source}");
        let engine = gated(&session);
        let mut event = read_by("ade", given.clone());
        event["data"]["function_id"] = json!(source);
        let (_, calls) = on(engine, |deps| async move {
            observes(&deps, &session, json!({ "function_id": source })).await;
            // The yes of before is over by then, however slow this machine is.
            tokio::time::sleep(JUDGED_FOR).await;
            hears(&deps, &[event]).await;
            until_passed_on(&deps, given).await;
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
