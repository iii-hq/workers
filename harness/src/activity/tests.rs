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
    assert_eq!(kind.capabilities, ["stop", "inspect"]);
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
        risk: crate::needs_you::Risk::High,
        subagent: None,
        quick: None,
    };
    let attention = attention::record("default", &item, Some("prj_01J".into()), None).unwrap();
    println!("{}", serde_json::to_string_pretty(&attention).unwrap());
}
