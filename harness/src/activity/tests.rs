use super::*;
use crate::observed::envelope;
use serde_json::json;

fn delivered<T: serde::de::DeserializeOwned>(function_id: &str, output: Value) -> Delivered<T> {
    serde_json::from_value(envelope(function_id, output)).expect("an observer envelope")
}

#[test]
fn a_status_event_of_session_manager_is_read_with_its_reason() {
    let event: Delivered<StatusEvent> = delivered(
        STATUS_SOURCE,
        json!({
            "session_id": "s_1", "status": "done", "previous_status": "working",
            "status_reason": "stopped", "timestamp": 5,
            "session_metadata": { "project_id": "prj_1" },
        }),
    );
    let event = delivered_event(event).unwrap();
    assert_eq!(event.session_id, "s_1");
    assert_eq!(event.status, "done");
    assert_eq!(event.status_reason.as_deref(), Some("stopped"));
    assert_eq!(event.timestamp, 5);
}

#[test]
fn a_meta_event_keeps_the_title_and_the_metadata_it_carries() {
    let event: Delivered<MetaEvent> = delivered(
        META_SOURCE,
        json!({
            "session_id": "s_1", "title": "Fix the build", "description": "",
            "metadata": { "fs_scope": { "root": "/w" } }, "timestamp": 5,
        }),
    );
    let event = delivered_event(event).unwrap();
    assert_eq!(event.title, "Fix the build");
    assert_eq!(event.metadata.unwrap()["fs_scope"]["root"], "/w");
    assert_eq!(event.harness, None);
}

#[test]
fn the_provider_declares_what_it_sends() {
    let manifest = ProviderManifest::new(context::PROVIDER, "1.24.0").kind(record::kind_manifest());
    let kind = &manifest.kinds[0];
    assert_eq!(kind.kind, "agent.session");
    assert_eq!(kind.label, "Agent session");
    assert!(!kind.process);
    assert_eq!(kind.capabilities, ["stop", "inspect", "message"]);
}

/// Prints one record and one attention item as they go on the wire
/// (`cargo test sample_wire_shapes -- --nocapture`).
#[test]
fn sample_wire_shapes() {
    let facts = Facts {
        title: "Fix the flaky build".into(),
        harness: Some("iii".into()),
        status: "working".into(),
        created_at: 1_766_096_350_123,
        updated_at: 1_766_096_351_000,
        usage: Some(Usage {
            input_tokens: 1200,
            output_tokens: 340,
            cost_usd: Some(0.0123),
        }),
        metadata: json!({
            "project_id": "prj_01J",
            "parent_session_id": "s_parent",
            "activity_context": {
                "activity_id": "default:harness:agent.session:s_parent",
                "root_activity_id": "default:harness:agent.session:s_parent",
            },
        })
        .as_object()
        .cloned()
        .unwrap(),
        ..Facts::default()
    };
    let record = record::build_record("s_child", &facts, Waiting::default());
    println!("{}", serde_json::to_string_pretty(&record).unwrap());
    let item = crate::needs_you::Item {
        id: "ny_a_7_s_child.call_7".into(),
        revision: 4,
        kind: ItemKind::Approval,
        session_id: "s_child".into(),
        root_session_id: "s_parent".into(),
        parent_session_id: Some("s_parent".into()),
        reference: crate::needs_you::ItemRef {
            question_id: None,
            function_call_id: Some("call_7".into()),
            function_id: Some("github::pr::create".into()),
        },
        since_ms: 1_766_096_352_000,
        harness: "iii".into(),
        title: Some("Fix the flaky build".into()),
        summary: "Call github::pr::create".into(),
        words: None,
        words_cut: false,
        risk: crate::needs_you::Risk::High,
        subagent: None,
        quick: None,
    };
    let attention = attention::record("default", &item, Some("prj_01J".into()), None).unwrap();
    println!("{}", serde_json::to_string_pretty(&attention).unwrap());
}

// --- respond routing (C6) ------------------------------------------------

fn needs_you_target(item_id: &str) -> attention::Target {
    attention::Target::NeedsYou {
        item_id: item_id.into(),
        since_ms: Some(7),
    }
}

fn ask_target() -> attention::Target {
    attention::Target::Ask {
        session_id: "s_1".into(),
        question_id: "q_1".into(),
    }
}

#[test]
fn approve_and_deny_go_to_the_approval_gate() {
    assert_eq!(
        route(needs_you_target("ny_a_3_s_1.call_1"), "approve"),
        Route::Resolve {
            item_id: "ny_a_3_s_1.call_1".into(),
            since_ms: Some(7),
            allow: true
        }
    );
    assert_eq!(
        route(needs_you_target("ny_a_3_s_1.call_1"), "deny"),
        Route::Resolve {
            item_id: "ny_a_3_s_1.call_1".into(),
            since_ms: Some(7),
            allow: false
        }
    );
    assert_eq!(
        resolve_payload("s_1", "call_1", true, Some("acme".into()), Some(7)),
        json!({
            "session_id": "s_1", "function_call_id": "call_1",
            "decision": "allow", "namespace": "acme", "pending_at": 7,
        })
    );
    assert_eq!(
        resolve_payload("s_1", "call_1", false, None, None),
        json!({ "session_id": "s_1", "function_call_id": "call_1", "decision": "deny" })
    );
}

#[test]
fn answer_and_dismiss_go_to_the_ask_store_and_nothing_else_is_taken() {
    let ask = |action| route(ask_target(), action);
    assert!(
        matches!(ask("answer"), Route::Answer { ref session_id, ref question_id }
        if session_id == "s_1" && question_id == "q_1")
    );
    assert!(matches!(ask("dismiss"), Route::Dismiss { .. }));
    // An ask is not approved, and an approval is not answered.
    assert_eq!(ask("approve"), Route::Unsupported);
    assert_eq!(
        route(needs_you_target("ny_a_3_s_1.call_1"), "answer"),
        Route::Unsupported
    );
    assert_eq!(
        route(needs_you_target("ny_a_3_s_1.call_1"), "dismiss"),
        Route::Unsupported
    );
}

/// Another answer came first: the control plane hears which, when the gate
/// says it, and an older gate changes nothing.
#[test]
fn an_answer_that_came_second_says_which_one_stands() {
    let told = |answer: Value| {
        let refusal = Refusal::decided_before(&answer);
        assert_eq!(refusal.reason, "not_open");
        (refusal.standing, refusal.message)
    };
    assert_eq!(
        told(json!({ "resolved": false, "standing": "ran" })),
        (
            Some("ran".into()),
            "It was already approved, and it ran.".into()
        )
    );
    assert_eq!(
        told(json!({ "resolved": false })),
        (None, "the approval is no longer waiting".into())
    );
}

/// What the control plane, and through it a channel, tells the person.
#[test]
fn an_answer_nobody_took_says_what_happened_and_never_the_error() {
    let gate = |inner: &str| iii_sdk::Error::Remote {
        code: "invocation_failed".into(),
        message: format!(
            "handler error: approval/harness_unavailable: harness::function::resolve failed: {inner}"
        ),
        stacktrace: None,
    };
    for (refusal, reason, said) in [
        (
            Refusal::unanswered(&gate("remote error (function_not_found): no such function")),
            "failed",
            "Nothing was decided",
        ),
        (
            HarnessError::State("disk full".into()).into(),
            "failed",
            "Nothing was decided",
        ),
        // Out of time here, or in the gate's own call: it may have counted.
        (
            Refusal::unanswered(&iii_sdk::Error::Timeout),
            "no_answer",
            "may or may not have counted",
        ),
        (
            Refusal::unanswered(&gate("invocation timed out")),
            "no_answer",
            "may or may not have counted",
        ),
    ] {
        assert_eq!(refusal.reason, reason);
        let text = &refusal.message;
        assert!(text.contains(said) && text.contains("ry again"), "{text}");
        for raw in ["::", "error", "invocation", "disk"] {
            assert!(!text.contains(raw), "{text}");
        }
    }
}

#[test]
fn an_answer_from_the_activity_page_says_so_and_names_the_person() {
    let by = answer_by(&Some("u_1".into()));
    assert_eq!(by.channel, crate::ask_store::Channel::ControlPlane);
    assert_eq!(by.user.as_deref(), Some("u_1"));
    assert_eq!(answer_by(&None).user, None);
    // On the wire, the channel is the one the README names.
    assert_eq!(
        serde_json::to_value(&by).unwrap()["channel"],
        "control-plane"
    );
}

#[test]
fn a_refusal_names_why_a_card_is_no_longer_open() {
    let gone: Refusal = HarnessError::InvalidRequest("already answered by chat".into()).into();
    assert_eq!(gone.reason, "not_open");
    let failed: Refusal = HarnessError::Dependency("x".into()).into();
    assert_eq!(failed.reason, "failed");
}

// --- snapshot scope ------------------------------------------------------------

#[test]
fn a_snapshot_with_since_reads_back_to_it_and_without_it_reads_no_finished_session() {
    assert!(updated_since(5, None));
    assert!(updated_since(100, Some(100)));
    assert!(updated_since(101, Some(100)));
    assert!(!updated_since(99, Some(100)));
}

#[test]
fn pages_are_offsets_of_the_sorted_ids() {
    assert_eq!(page_bounds(0, None, None), (0, 0));
    assert_eq!(page_bounds(1200, None, None), (0, 500));
    assert_eq!(page_bounds(1200, Some("500"), Some(500)), (500, 1000));
    assert_eq!(page_bounds(1200, Some("1000"), Some(500)), (1000, 1200));
    // A limit past the maximum is cut, a zero limit still moves on, and a
    // cursor past the end or not a number is the end or the start.
    assert_eq!(page_bounds(5000, None, Some(9999)), (0, 1000));
    assert_eq!(page_bounds(5, None, Some(0)), (0, 1));
    assert_eq!(page_bounds(5, Some("99"), None), (5, 5));
    assert_eq!(page_bounds(5, Some("junk"), None), (0, 5));
}

// --- what a fix did ------------------------------------------------------------

/// Only what the gate said the fix did, and only what came of it.
#[test]
fn what_a_fix_did_is_counted_by_what_came_of_it() {
    let by = |did: &str| {
        let annotations = json!({ "without_ok": { "did": did, "handoff_id": "h_1" } });
        annotations.as_object().unwrap().clone()
    };
    let gave = |details: Value, is_error: bool| ResultData {
        content: vec![],
        is_error,
        details,
    };
    let count = |function: &str, by: &Map<String, Value>, arguments: Value, data: ResultData| {
        done_by_a_fix(function, by, &arguments, &data)
            .filter(|(_, times)| *times > 0)
            .map(|(op, times)| (serde_json::to_value(op).unwrap(), times))
    };
    let changed = || by("file_changed_by_the_fix");
    let word = |times| Some((json!("file_changed_by_the_fix"), times));
    let one = || json!({ "path": "a.ts" });
    let done = || {
        let rows = json!({ "results": [{ "path": "a.ts", "success": true }] });
        gave(rows, false)
    };
    assert_eq!(
        count("coder::update-file", &changed(), one(), done()),
        word(1)
    );
    let two = json!({ "paths": ["a.ts", "b.ts"] });
    let rows = json!({ "results": [
        { "path": "a.ts", "success": true, "removed": true },
        { "path": "b.ts", "success": false, "removed": false },
    ]});
    assert_eq!(
        count("coder::delete-file", &changed(), two, gave(rows, false)),
        word(1)
    );
    let failed = gave(json!({ "error": "x" }), true);
    assert_eq!(count("coder::update-file", &changed(), one(), failed), None);

    let push = "iii-cloud::handoff::push";
    let sent = |sent: bool| gave(json!({ "commit": "abc", "sent": sent }), false);
    let sends = by("sent_by_the_fix");
    assert_eq!(
        count(push, &sends, json!({}), sent(true)),
        Some((json!("sent_by_the_fix"), 1))
    );
    assert_eq!(count(push, &sends, json!({}), sent(false)), None);

    // A person approved it, or the word is not one of these.
    assert_eq!(
        count("coder::update-file", &Map::new(), one(), done()),
        None
    );
    for other in ["upsert", "attention_clear", "approve", ""] {
        assert_eq!(count(push, &by(other), json!({}), sent(true)), None);
    }
}
