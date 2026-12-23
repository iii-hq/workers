//! Wire-schema snapshots for the `canvas::*` functions and events. `catalog()`
//! is the single source of truth for each one's id, description and schemas;
//! each entry is compared with `tests/golden/schemas/<id>.json` (`::` is `.`).
//! Regenerate with `UPDATE_GOLDENS=1 cargo test`.

mod support;

use std::collections::BTreeSet;

use iii_canvas::functions::{Spec, catalog};
use support::{check_golden, golden_root};

fn golden_file_name(function_id: &str) -> String {
    format!("{}.json", function_id.replace("::", "."))
}

fn pretty(spec: &Spec) -> String {
    let value = serde_json::json!({
        "function_id": spec.function_id,
        "description": spec.description,
        "request_schema": spec.request_schema,
        "response_schema": spec.response_schema,
    });
    let mut out = serde_json::to_string_pretty(&value).unwrap();
    out.push('\n');
    out
}

#[test]
fn every_function_is_as_its_callers_know_it() {
    let catalog = catalog();
    let wrong = catalog.iter().filter_map(|spec| {
        let rel = format!("schemas/{}", golden_file_name(spec.function_id));
        check_golden(&rel, &pretty(spec)).err()
    });
    let wrong: Vec<String> = wrong.collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn no_golden_is_of_a_function_that_is_gone() {
    let known: BTreeSet<String> = catalog()
        .iter()
        .map(|spec| golden_file_name(spec.function_id))
        .collect();
    let kept: BTreeSet<String> = std::fs::read_dir(golden_root().join("schemas"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(kept, known);
}

/// An agent and the iii app both write against these: nothing may be left to
/// guess, and a field they misspell must be refused and not ignored.
#[test]
fn every_request_and_answer_is_an_object_with_named_fields() {
    for spec in catalog() {
        let id = spec.function_id;
        for schema in [&spec.request_schema, &spec.response_schema] {
            let schema = serde_json::to_value(schema).unwrap();
            assert_eq!(schema["type"], "object", "{id}");
            let fields = schema["properties"].as_object().unwrap();
            assert!(!fields.is_empty(), "{id}");
        }
        if !id.starts_with("canvas::on-") {
            let request = serde_json::to_value(&spec.request_schema).unwrap();
            assert_eq!(request["additionalProperties"], false, "{id}");
        }
        assert!(spec.description.chars().count() <= 400, "{id}");
    }
}

/// The check every other test's answers go through.
#[test]
fn an_answer_that_isnt_as_promised_is_caught() {
    let schema = serde_json::json!({
        "type": "object", "required": ["boards"],
        "properties": { "boards": { "type": "array", "items": { "$ref": "#/definitions/Board" } } },
        "definitions": { "Board": { "type": "object", "properties": { "w": { "type": "integer" } } } },
    });
    let keeps = |value: serde_json::Value| support::keeps(&schema, &schema, &value).is_ok();
    assert!(keeps(serde_json::json!({ "boards": [{ "w": 1 }, {}] })));
    assert!(!keeps(serde_json::json!({})));
    assert!(!keeps(serde_json::json!({ "boards": [{ "w": "1" }] })));
    assert!(!keeps(serde_json::json!({ "boards": [{ "h": 1 }] })));
}
