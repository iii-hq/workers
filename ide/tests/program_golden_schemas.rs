//! Wire-schema snapshots of `shell::program::*`, which other workers are
//! written against. Regenerate with `UPDATE_GOLDENS=1 cargo test`.

mod support;

use ide::program::catalog;

#[test]
fn program_schemas_match_goldens() {
    let mut failures = Vec::new();
    for spec in catalog() {
        let value = serde_json::json!({
            "function_id": spec.function_id,
            "description": spec.description,
            "request_schema": spec.request_schema,
            "response_schema": spec.response_schema,
        });
        let text = format!("{}\n", serde_json::to_string_pretty(&value).unwrap());
        let file = format!("program/{}.json", spec.function_id.replace("::", "."));
        failures.extend(support::check_golden(&file, &text).err());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
