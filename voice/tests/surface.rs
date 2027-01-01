//! The wire surface, pinned: function ids, their order, and the manifest the
//! publish pipeline reads. A change here is a change callers see.

use voice::config::WorkerConfig;
use voice::functions;
use voice::manifest;

#[test]
fn the_catalog_lists_every_public_function_in_order() {
    let ids: Vec<&str> = functions::catalog().iter().map(|s| s.function_id).collect();
    assert_eq!(
        ids,
        [
            "voice::dictation::start",
            "voice::dictation::push",
            "voice::dictation::stop",
            "voice::dictation::list",
            "voice::call::start",
            "voice::call::push",
            "voice::call::cut",
            "voice::call::stop",
            "voice::talk::options",
            "voice::talk::start",
            "voice::talk::push",
            "voice::talk::hush",
            "voice::talk::stop",
            "voice::transcribe",
            "voice::cleanup",
            "voice::setup::detect_language",
            "voice::speak",
            "voice::speech::prepare",
            "voice::speech::summarize",
            "voice::speak::stop",
            "voice::models::list",
            "voice::models::inspect_custom",
            "voice::models::download",
            "voice::models::remove",
            "voice::doctor",
            "voice::settings::get",
            "voice::settings::set",
            "voice::presets::list",
            "voice::presets::get",
            "voice::presets::set",
            "voice::presets::remove",
            "voice::choices::list",
            "voice::choices::set",
            "voice::choices::check",
            "voice::choices::cancel",
            "voice::choices::remove",
            "voice::voices::list",
            "voice::voices::sample",
        ]
    );
}

/// The rules an agent meets, in the worker's own file and in the repository's.
#[test]
fn an_agent_may_look_and_never_spends() {
    let rules = |file: &str| -> Vec<String> {
        let file: serde_json::Value = serde_yaml_ng::from_str(file).unwrap();
        let rules = file["rules"].as_array().unwrap().iter();
        let ours = rules.filter_map(|rule| rule.as_str());
        ours.filter(|rule| rule.trim_start_matches('!').starts_with("voice::"))
            .map(String::from)
            .collect()
    };
    let own = rules(include_str!("../iii-permissions.yaml"));
    assert_eq!(
        own,
        [
            "!voice::choices::check",
            "!voice::voices::sample",
            "!voice::talk::*",
            "voice::choices::list",
            "voice::voices::list",
            "voice::doctor",
            "!voice::on-settings-changed",
        ]
    );
    assert_eq!(rules(include_str!("../../iii-permissions.yaml")), own);
}

#[test]
fn the_event_functions_are_pinned() {
    let ids: Vec<&str> = voice::events::EventKind::all()
        .iter()
        .map(|kind| kind.function_id())
        .collect();
    assert_eq!(
        ids,
        [
            "voice::on-transcript",
            "voice::on-session-started",
            "voice::on-session-stopped",
            "voice::on-call",
            "voice::on-model-progress",
            "voice::on-hotkey",
            "voice::on-settings-changed",
            "voice::on-choice",
        ]
    );
}

/// The engine adds `_caller_worker_id` to a call: a request that refuses what
/// it does not know refuses every call.
#[test]
fn every_request_takes_a_field_it_does_not_know() {
    for spec in functions::catalog() {
        let schema = serde_json::to_value(&spec.request_schema).unwrap();
        assert_ne!(
            schema["additionalProperties"],
            serde_json::json!(false),
            "{}",
            spec.function_id
        );
    }
}

#[test]
fn request_schemas_name_their_required_fields() {
    let by_id: std::collections::HashMap<&str, _> = functions::catalog()
        .into_iter()
        .map(|s| (s.function_id, s))
        .collect();
    let push = &by_id["voice::dictation::push"];
    let required = push
        .request_schema
        .schema
        .object
        .as_ref()
        .unwrap()
        .required
        .clone();
    assert!(required.contains("session_id"));
    assert!(required.contains("seq"));
    assert!(required.contains("pcm16_base64"));
    let start = &by_id["voice::dictation::start"];
    let required = start
        .request_schema
        .schema
        .object
        .as_ref()
        .unwrap()
        .required
        .clone();
    assert!(required.contains("output_function_id"));
}

/// Apps are built against these names, and against those of the end of a
/// dictation: an app that has both reads one answer.
#[test]
fn a_clean_up_answers_what_the_end_of_a_dictation_does() {
    let specs = functions::catalog();
    let of = |id: &str| specs.iter().find(|spec| spec.function_id == id).unwrap();
    let schema = |schema| serde_json::to_value(schema).unwrap();
    let cleanup = of("voice::cleanup");
    let (asks, answers) = (
        schema(&cleanup.request_schema),
        schema(&cleanup.response_schema),
    );
    let names = |schema: &serde_json::Value| -> Vec<String> {
        let fields = schema["properties"].as_object().unwrap();
        fields.keys().cloned().collect()
    };
    assert_eq!(names(&asks), ["agreed", "cleanup", "hints", "text"]);
    assert_eq!(asks["required"], serde_json::json!(["text"]));
    let fields = names(&answers);
    assert_eq!(
        fields,
        [
            "cleanup_error",
            "cleanup_model",
            "cleanup_problem",
            "raw_text",
            "text"
        ]
    );
    assert_eq!(answers["required"], serde_json::json!(["text"]));
    let stop = schema(&of("voice::dictation::stop").response_schema);
    for field in fields {
        let kind = |schema: &serde_json::Value| {
            let field = &schema["properties"][&field];
            (field["type"].clone(), field["anyOf"].clone())
        };
        assert_eq!(kind(&answers), kind(&stop), "{field}");
    }
}

#[test]
fn speech_text_format_defaults_to_markdown_but_supports_literal_text() {
    use voice::speech_text::{TextFormat, prepare};
    let req: functions::speak::Request =
        serde_json::from_value(serde_json::json!({"text": "**Olá**"})).unwrap();
    assert_eq!(prepare(&req.text, req.text_format, 100).unwrap(), "Olá");
    let req: functions::speak::Request =
        serde_json::from_value(serde_json::json!({"text": "**literal**", "text_format": "plain"}))
            .unwrap();
    assert!(matches!(req.text_format, TextFormat::Plain));
    assert_eq!(
        prepare(&req.text, req.text_format, 100).unwrap(),
        "**literal**"
    );
    assert!(
        serde_json::from_value::<functions::speak::Request>(
            serde_json::json!({"text": "Hello", "text_format": "html"})
        )
        .is_err()
    );
}

#[test]
fn the_manifest_default_config_round_trips() {
    let manifest = manifest::build_manifest();
    let parsed = WorkerConfig::from_json(&manifest.default_config).expect("default config parses");
    assert_eq!(parsed, WorkerConfig::default());
}
