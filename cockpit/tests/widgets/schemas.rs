//! The functions as their callers know them: each one's description and schemas
//! against `tests/golden/schemas/<id>.json` (`::` is `.`). Regenerate with
//! `UPDATE_GOLDENS=1 cargo test`.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use cockpit::widgets::functions::{Spec, catalog};
use serde_json::json;

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/schemas")
}

fn file(spec: &Spec) -> String {
    format!("{}.json", spec.about.id.replace("::", "."))
}

#[test]
fn every_function_is_as_its_callers_know_it() {
    let update = std::env::var("UPDATE_GOLDENS").is_ok_and(|value| value == "1");
    for spec in catalog() {
        let now = json!({
            "function_id": spec.about.id,
            "description": spec.about.says,
            "request_schema": spec.request_schema,
            "response_schema": spec.response_schema,
        });
        let now = serde_json::to_string_pretty(&now).unwrap() + "\n";
        let golden = folder().join(file(&spec));
        if update {
            fs::create_dir_all(folder()).unwrap();
            fs::write(&golden, &now).unwrap();
        }
        let known = fs::read_to_string(&golden).unwrap_or_default();
        assert!(
            known == now,
            "{} changed: UPDATE_GOLDENS=1 cargo test, then review",
            spec.about.id
        );
    }
    let known: BTreeSet<String> = catalog().iter().map(file).collect();
    let kept = fs::read_dir(folder()).unwrap();
    let kept: BTreeSet<String> = kept
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(kept, known);
}

/// An agent and the iii app both write against these: a field they misspell is
/// refused and not ignored.
#[test]
fn every_request_is_an_object_with_named_fields() {
    for spec in catalog() {
        let id = spec.about.id;
        let request = serde_json::to_value(&spec.request_schema).unwrap();
        assert_eq!(request["type"], "object", "{id}");
        assert!(
            !request["properties"].as_object().unwrap().is_empty(),
            "{id}"
        );
        assert!(spec.about.says.chars().count() <= 400, "{id}");
        if !id.contains("::on-") && !["widget::feed", "widget::native-ui"].contains(&id) {
            assert_eq!(request["additionalProperties"], false, "{id}");
        }
    }
}
