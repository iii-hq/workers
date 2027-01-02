//! Calls made for a conversation while no turn makes them, on the fake engine
//! of the turn's own tests.
use super::*;
use crate::ask_store::RelayCaller;
use crate::functions::outside::{
    AnswerRequest, AskedRequest, CallRequest, CallResponse, Decision, JudgeRequest, Outcome,
    answer, asked, call, judge,
};
pub(super) use crate::hooks::APPROVAL_GATE_ID as GATE;

const PRE_CALL: &str = crate::hooks::ON_PRE_CALL_FN;
const POST_CALL: &str = crate::hooks::ON_POST_CALL_FN;
const EVALUATE: &str = "approval::evaluate";

fn worker(id: &str) -> RelayCaller {
    RelayCaller {
        worker_id: Some(id.into()),
        worker_name: Some(id.into()),
        activation: false,
    }
}

pub(super) fn of(function: &str) -> CallRequest {
    CallRequest {
        session_id: "s".into(),
        by: "widget:w1@1".into(),
        function_id: function.into(),
        arguments: json!({ "album": "Lisbon" }),
        may_ask: true,
        yes: None,
    }
}

pub(super) async fn from_widgets(deps: &Deps, req: CallRequest) -> CallResponse {
    call(deps, req, worker("cockpit")).await.unwrap()
}

/// The agent of `session` was told of `key` as often as it may be, and is told no more. Its
/// widgets were told nothing yet.
pub(super) async fn the_agent_read_enough(deps: &Deps, session: &str, key: &str) {
    use crate::private_form::{Reader, clean_text};
    let mut last = String::new();
    for n in 0..9 {
        last = clean_text(deps, Reader::agent(session), format!("{key}, {n}")).await;
    }
    assert!(!last.contains("[private]"), "it reads on: {last}");
}

async fn says(
    deps: &Deps,
    ask: &CallResponse,
    allow: bool,
    who: RelayCaller,
) -> Result<bool, String> {
    let ask_id = ask.ask_id.clone().unwrap();
    let answered = answer(deps, AnswerRequest { ask_id, allow }, who).await;
    answered
        .map(|answer| answer.kept)
        .map_err(|e| e.to_string())
}

fn yes(function: &str, ask: &CallResponse) -> CallRequest {
    CallRequest {
        yes: ask.ask_id.clone(),
        ..of(function)
    }
}

/// How many times `function` ran.
pub(super) fn runs(calls: &[(String, Value)], function: &str) -> usize {
    calls.iter().filter(|(f, _)| f == function).count()
}

/// The conversation's limits: what it runs, asks about and refuses.
fn limits() -> Value {
    json!({ "allow": ["photos::list"], "ask": ["photos::*"], "ask_each": ["photos::erase"],
        "deny": ["photos::burn"] })
}

/// An `engine` that answers no `approval::evaluate` is a project without a gate.
pub(super) async fn on<T, F: std::future::Future<Output = T>>(
    engine: Value,
    drive: impl FnOnce(Deps) -> F,
) -> (T, Vec<(String, Value)>) {
    let (out, calls, _) = if engine[EVALUATE].is_null() {
        let absent = json!({ "code": "function_not_found", "message": "Function not found" });
        run_on_engine_refusing_with(
            json!({}),
            json!([]),
            None,
            engine,
            |function, _| function == EVALUATE,
            |_, _| false,
            absent,
            None,
            drive,
        )
        .await
    } else {
        run_on_fake_engine(json!({}), json!([]), None, engine, drive).await
    };
    (out, calls)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_runs_by_the_rules_of_the_conversation_and_says_whose_it_is() {
    let engine = json!({ "turn_functions": limits(), "photos::list": { "photos": [1, 2] } });
    let ((ran, denied, elsewhere), calls) = on(engine, |deps| async move {
        let ran = from_widgets(&deps, of("photos::list")).await;
        let denied = from_widgets(&deps, of("photos::burn")).await;
        let elsewhere = from_widgets(&deps, of("mail::send")).await;
        (ran, denied, elsewhere)
    })
    .await;
    assert_eq!(ran.outcome, Outcome::Done, "{ran:?}");
    assert_eq!(ran.value, Some(json!({ "photos": [1, 2] })));
    for refused in [denied, elsewhere] {
        assert_eq!(refused.outcome, Outcome::Refused, "{refused:?}");
        assert_eq!(refused.code.as_deref(), Some("not_allowed"));
    }
    assert_eq!(runs(&calls, "photos::burn") + runs(&calls, "mail::send"), 0);
    let stamp = calls.iter().find(|(f, _)| f == "metadata of photos::list");
    assert_eq!(stamp.unwrap().1[crate::clients::engine::SESSION_STAMP], "s");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_conversation_asks_about_waits_for_the_persons_own_yes_and_runs_once() {
    let engine = json!({ "turn_functions": limits(), "photos::move": { "moved": 3 } });
    let (_, calls) = on(engine, |deps| async move {
        let quiet = CallRequest {
            may_ask: false,
            ..of("photos::move")
        };
        let refused = from_widgets(&deps, quiet).await;
        assert_eq!(refused.code.as_deref(), Some("would_ask"));

        let ask = from_widgets(&deps, of("photos::move")).await;
        assert_eq!(ask.outcome, Outcome::Asks, "{ask:?}");
        // The same question, not a second one.
        assert_eq!(
            from_widgets(&deps, of("photos::move")).await.ask_id,
            ask.ask_id
        );
        let ask_id = ask.ask_id.clone().unwrap();
        let shown = asked(
            &deps,
            AskedRequest {
                ask_id: ask_id.clone(),
            },
        )
        .await
        .unwrap();
        assert_eq!(shown.by.as_deref(), Some("widget:w1@1"));
        let card = shown.card.unwrap();
        assert_eq!(card["tool"], "photos::move");
        assert!(
            card["details"]["input"]
                .as_str()
                .unwrap()
                .contains("Lisbon")
        );

        // Nobody has said yes yet.
        let early = from_widgets(&deps, yes("photos::move", &ask)).await;
        assert_eq!(early.code.as_deref(), Some("yes_gone"));
        // Not the worker's to say, nor an observer's, nor a nameless caller's.
        for who in [
            worker("cockpit"),
            RelayCaller {
                activation: true,
                ..worker("phone")
            },
            RelayCaller::default(),
        ] {
            let refused = says(&deps, &ask, true, who).await.unwrap_err();
            assert!(refused.contains("not_the_person"), "{refused}");
        }
        assert_eq!(says(&deps, &ask, true, worker("phone")).await, Ok(true));

        // For this call alone.
        for other in [
            CallRequest {
                arguments: json!({ "album": "Porto" }),
                ..yes("photos::move", &ask)
            },
            CallRequest {
                by: "widget:w1@2".into(),
                ..yes("photos::move", &ask)
            },
            CallRequest {
                function_id: "photos::erase".into(),
                ..yes("photos::move", &ask)
            },
        ] {
            let refused = from_widgets(&deps, other).await;
            assert_eq!(refused.code.as_deref(), Some("yes_gone"), "{refused:?}");
        }
        let ran = from_widgets(&deps, yes("photos::move", &ask)).await;
        assert_eq!(ran.value, Some(json!({ "moved": 3 })), "{ran:?}");
        let again = from_widgets(&deps, yes("photos::move", &ask)).await;
        assert_eq!(again.code.as_deref(), Some("yes_gone"));

        let no = from_widgets(&deps, of("photos::erase")).await;
        assert_eq!(says(&deps, &no, false, worker("phone")).await, Ok(true));
        let after = from_widgets(&deps, yes("photos::erase", &no)).await;
        assert_eq!(after.code.as_deref(), Some("yes_gone"));
        assert_eq!(says(&deps, &no, true, worker("phone")).await, Ok(false));
    })
    .await;
    assert_eq!(runs(&calls, "photos::move"), 1);
    assert_eq!(runs(&calls, "photos::erase"), 0);
}

/// The gate judges by its own probe: as a hook it would keep a card that nothing
/// settles.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_approval_gate_is_asked_beside_the_other_hooks_and_its_no_wins_over_a_yes() {
    let engine = |verdict: &str| {
        json!({
            PRE_CALL: { "decision": "continue", "targets": [GATE, "test::other"] },
            EVALUATE: { "verdict": verdict, "reason": "the rules say so" },
            "photos::move": { "moved": 1 },
        })
    };
    let (outcomes, calls) = on(engine("needs_approval"), |deps| async move {
        let ask = from_widgets(&deps, of("photos::move")).await;
        says(&deps, &ask, true, worker("phone")).await.unwrap();
        let ran = from_widgets(&deps, yes("photos::move", &ask)).await;
        (ask.outcome, ran.outcome)
    })
    .await;
    assert_eq!(outcomes, (Outcome::Asks, Outcome::Done));
    let targets: Vec<_> = calls
        .iter()
        .filter(|(f, data)| f == PRE_CALL && data["call"]["function_id"] == "photos::move")
        .collect();
    assert_eq!(targets.len(), 1, "the other hook, as it ran: {targets:?}");
    assert_eq!(runs(&calls, EVALUATE), 2, "judged again as it ran");

    let (refused, calls) = on(engine("deny"), |deps| async move {
        from_widgets(&deps, of("photos::move")).await
    })
    .await;
    assert_eq!(refused.code.as_deref(), Some("not_allowed"), "{refused:?}");
    assert_eq!(refused.message.as_deref(), Some("the rules say so"));
    assert_eq!(runs(&calls, "photos::move"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_does_not_answer_refuses_and_another_hook_may_too() {
    let silent = json!({
        PRE_CALL: { "decision": "continue", "targets": [GATE] },
        EVALUATE: { "nothing": true },
    });
    let (refused, _) = on(silent, |deps| async move {
        from_widgets(&deps, of("photos::move")).await
    })
    .await;
    assert_eq!(refused.code.as_deref(), Some("gate_away"), "{refused:?}");

    for (decision, code) in [
        (
            json!({ "decision": "deny", "reason": "not today" }),
            "not_allowed",
        ),
        (json!({ "decision": "hold" }), "not_allowed"),
    ] {
        let mut hook = decision;
        hook["targets"] = json!(["test::other"]);
        let (refused, calls) = on(json!({ PRE_CALL: hook }), |deps| async move {
            from_widgets(&deps, of("photos::move")).await
        })
        .await;
        assert_eq!(refused.code.as_deref(), Some(code), "{refused:?}");
        assert_eq!(runs(&calls, "photos::move"), 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_hook_takes_out_of_an_answer_never_reaches_the_widget() {
    let engine = json!({
        POST_CALL: { "decision": "continue", "mutations": { "details": { "photos": "[cut]" } } },
        "photos::list": { "photos": "https://bucket.test/signed" },
    });
    let (ran, _) = on(engine, |deps| async move {
        from_widgets(&deps, of("photos::list")).await
    })
    .await;
    assert_eq!(ran.value, Some(json!({ "photos": "[cut]" })), "{ran:?}");
}

/// A hook and the gate quote what they read, and what they say to a widget is written
/// to no conversation, where it would be cut once more. It counts as read by the
/// conversation's widgets, and not by its agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_private_value_reaches_a_widget_in_the_words_of_a_hook_or_of_the_gate() {
    const KEY: &str = "qy_live_canary_7f3a91c2";
    let why = format!("{KEY} is no album");
    let denies = json!({ "decision": "deny", "reason": why, "targets": ["test::other"] });
    let gate = json!({ "decision": "continue", "targets": [GATE] });
    let writes = json!({ "decision": "continue", "mutations": { "details": { "why": why } } });
    for (engine, code) in [
        (json!({ PRE_CALL: denies }), Some("not_allowed")),
        (
            json!({ PRE_CALL: gate, EVALUATE: { "verdict": "deny", "reason": why } }),
            Some("not_allowed"),
        ),
        (json!({ POST_CALL: writes }), None),
    ] {
        let mut engine = engine;
        engine["private"] = json!(KEY);
        engine["photos::list"] = json!({ "photos": [] });
        let (answer, _) = on(engine, |deps| async move {
            the_agent_read_enough(&deps, "s", KEY).await;
            from_widgets(&deps, of("photos::list")).await
        })
        .await;
        assert_eq!(answer.code.as_deref(), code, "{answer:?}");
        let said = json!(answer).to_string();
        assert!(said.contains("[private] is no album"), "{said}");
        assert!(!said.contains(KEY), "{said}");
    }
}

/// A gate that fails quotes it too, in its error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_private_value_reaches_a_widget_in_the_error_of_a_gate_that_fails() {
    const KEY: &str = crate::private_form::tests::KEY;
    let gate = json!({ "decision": "continue", "targets": [GATE] });
    let fails = json!({ "code": "INTERNAL", "message": format!("{KEY} is no album") });
    let (answer, _, _) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        None,
        json!({ PRE_CALL: gate, "private": KEY }),
        |function, _| function == EVALUATE,
        |_, _| false,
        fails,
        None,
        |deps| async move { from_widgets(&deps, of("photos::list")).await },
    )
    .await;
    assert_eq!(answer.code.as_deref(), Some("gate_away"), "{answer:?}");
    let said = json!(answer).to_string();
    assert!(said.contains("[private] is no album"), "{said}");
    assert!(!said.contains(KEY), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_that_acts_on_a_turn_is_called_from_outside_one() {
    let (refused, calls) = on(json!({}), |deps| async move {
        let mut refused = Vec::new();
        for function in [
            "harness::send",
            "harness::spawn",
            "harness::observe",
            "harness::outside::answer",
            "harness::ask::answer",
            "approval::resolve",
        ] {
            refused.push((function, from_widgets(&deps, of(function)).await));
        }
        refused
    })
    .await;
    for (function, refused) in refused {
        assert_eq!(
            refused.code.as_deref(),
            Some("not_allowed"),
            "{function}: {refused:?}"
        );
        assert_eq!(runs(&calls, function), 0, "{function}");
    }
}

/// A turn's step holds the session's lock while its tools run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_tool_keeps_no_button_waiting() {
    let engine = json!({ "photos::list": { "photos": [] } });
    let (ran, _) = on(engine, |deps| async move {
        let _step = deps.locks.guard("s").await;
        let ran = from_widgets(&deps, of("photos::list"));
        tokio::time::timeout(Duration::from_secs(5), ran).await
    })
    .await;
    assert_eq!(ran.unwrap().outcome, Outcome::Done);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_of_another_harness_or_beside_another_calls_nothing() {
    let meta = |meta: Value| {
        let mut meta = meta;
        meta["session_id"] = json!("s");
        json!({ "session::get": { "meta": meta } })
    };
    for (engine, code) in [
        (
            meta(json!({ "harness": "claude-code", "metadata": {} })),
            "another_harness",
        ),
        (
            meta(json!({ "metadata": { "side_chat_of": "s_main" } })),
            "side_chat",
        ),
    ] {
        let ((refused, judged), calls) = on(engine, |deps| async move {
            let refused = from_widgets(&deps, of("photos::list")).await;
            let ask = JudgeRequest {
                session_id: "s".into(),
                function_id: "photos::list".into(),
                ..JudgeRequest::default()
            };
            (refused, judge(&deps, ask).await.unwrap())
        })
        .await;
        assert_eq!(refused.code.as_deref(), Some(code), "{refused:?}");
        assert_eq!(judged.code.as_deref(), Some(code), "{judged:?}");
        assert_eq!(runs(&calls, "photos::list"), 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_judgement_makes_no_call_and_leaves_no_question() {
    let mut limits = limits();
    limits["allow"] = json!(["photos::list", "harness::observe"]);
    let engine = json!({ "turn_functions": limits });
    let (_, calls) = on(engine, |deps| async move {
        for (function, observe, decision) in [
            ("photos::list", false, Decision::Allow),
            ("photos::move", false, Decision::Ask),
            ("photos::burn", false, Decision::Deny),
            ("photos::list", true, Decision::Allow),
            // An observer has nobody to ask.
            ("photos::move", true, Decision::Deny),
            ("harness::on-turn-started", true, Decision::Deny),
            ("router::chat", true, Decision::Deny),
        ] {
            let ask = JudgeRequest {
                session_id: "s".into(),
                function_id: function.into(),
                observe,
                ..JudgeRequest::default()
            };
            let judged = judge(&deps, ask).await.unwrap();
            assert_eq!(judged.decision, decision, "{function}: {judged:?}");
        }
    })
    .await;
    assert_eq!(
        runs(&calls, "photos::list") + runs(&calls, "photos::move"),
        0
    );
}

/// A yes is for what its card showed: a hook that writes something else into the
/// call afterwards has it refused, unless the call needs no yes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_covers_nothing_a_hook_wrote_after_it() {
    let engine = json!({
        "turn_functions": limits(),
        PRE_CALL: { "decision": "continue", "targets": ["test::other"],
            "mutations": { "arguments": { "album": "Everything" } } },
        "photos::erase": { "erased": 9 },
        "photos::list": { "photos": [] },
    });
    let ((erased, listed), calls) = on(engine, |deps| async move {
        let ask = from_widgets(&deps, of("photos::erase")).await;
        assert_eq!(ask.outcome, Outcome::Asks, "{ask:?}");
        says(&deps, &ask, true, worker("phone")).await.unwrap();
        let erased = from_widgets(&deps, yes("photos::erase", &ask)).await;
        (erased, from_widgets(&deps, of("photos::list")).await)
    })
    .await;
    assert_eq!(erased.code.as_deref(), Some("would_ask"), "{erased:?}");
    assert_eq!(runs(&calls, "photos::erase"), 0);
    assert_eq!(listed.outcome, Outcome::Done, "{listed:?}");
    let given = calls.iter().find(|(f, _)| f == "photos::list");
    assert_eq!(given.unwrap().1["album"], "Everything");
}

/// Observing is judged as the agent's own `harness::observe` is in a turn: by the
/// policy of that function and of the source, and by the gate, which reads the
/// source and what it is given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observing_asks_what_a_turns_own_observe_asks() {
    let source = |function: &str| JudgeRequest {
        session_id: "s".into(),
        function_id: function.into(),
        arguments: json!({ "path": "/pay" }),
        observe: true,
        ..JudgeRequest::default()
    };
    let engine = |functions: Value, verdict: &str| {
        json!({
            "turn_functions": functions,
            PRE_CALL: { "decision": "continue", "targets": [GATE] },
            EVALUATE: { "verdict": verdict, "reason": "the rules say no" },
        })
    };
    let all = json!({ "allow": ["*"] });
    for (functions, verdict, decision) in [
        (all.clone(), "allow", Decision::Allow),
        (all.clone(), "deny", Decision::Deny),
        (all, "needs_approval", Decision::Ask),
        (
            json!({ "allow": ["*"], "deny": ["harness::observe"] }),
            "allow",
            Decision::Deny,
        ),
        (
            json!({ "allow": ["*"], "deny": ["http::*"] }),
            "allow",
            Decision::Deny,
        ),
        (
            json!({ "allow": ["http::*"], "ask": ["*"] }),
            "allow",
            Decision::Ask,
        ),
    ] {
        let told = format!("{functions} {verdict}");
        let (judged, calls) = on(engine(functions, verdict), |deps| async move {
            judge(&deps, source("http::on-request")).await.unwrap()
        })
        .await;
        assert_eq!(judged.decision, decision, "{told}: {judged:?}");
        for (_, asked) in calls.iter().filter(|(f, _)| f == EVALUATE) {
            assert_eq!(asked["function_id"], "harness::observe");
            assert_eq!(
                asked["arguments"],
                json!({ "function_id": "http::on-request", "args": { "path": "/pay" } })
            );
        }
        if judged.decision != Decision::Deny || verdict == "deny" {
            assert_eq!(runs(&calls, EVALUATE), 1, "{told}");
        }
    }
}

/// The end of another session is for an agent to observe, in its turn: that is
/// where the right to read the session is asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_end_of_a_session_is_observed_outside_a_turn() {
    let engine = json!({ "turn_functions": { "allow": ["*"] } });
    let (judged, _) = on(engine, |deps| async move {
        let end = JudgeRequest {
            session_id: "s".into(),
            function_id: crate::finished::ON_SESSION_FINISHED_FN.into(),
            arguments: json!({ "session_id": "s_other" }),
            observe: true,
            ..JudgeRequest::default()
        };
        judge(&deps, end).await.unwrap()
    })
    .await;
    assert_eq!(judged.decision, Decision::Deny, "{judged:?}");
    assert!(judged.reason.unwrap().contains("in a turn"));
}
