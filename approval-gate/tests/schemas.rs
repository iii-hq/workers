//! Wire-schema snapshots for the `approval::*` functions and event functions.
//!
//! `approval_gate::functions::catalog()` is the single source of truth for
//! each function's id, registration description, and schemars-derived
//! request/response schemas (generated with the same
//! `SchemaSettings::draft07()` construction iii-sdk uses at registration,
//! from the same input/output structs). Each entry is serialized to pretty
//! JSON and compared against `tests/golden/schemas/<id>.json` (`::` maps to
//! `.` in filenames).
//!
//! `approval_gate::functions::event_catalog()` covers the two event
//! functions (`approval::on-pending-created`, `approval::on-pending-resolved`)
//! with the same pattern.
//!
//! These snapshots ARE the product surface consumed by callers and agents —
//! any schema or description change must land as an explicit golden diff.
//! Regenerate with `UPDATE_GOLDENS=1 cargo test`.

mod support;

use approval_gate::functions::{FunctionSpec, catalog, event_catalog};

fn golden_file_name(id: &str) -> String {
    format!("schemas/{}.json", id.replace("::", "."))
}

fn spec_to_pretty_json(spec: &FunctionSpec) -> String {
    let value = serde_json::json!({
        "function_id": spec.function_id,
        "description": spec.description,
        "request_schema": spec.request_schema,
        "response_schema": spec.response_schema,
    });
    let mut pretty = serde_json::to_string_pretty(&value).expect("spec serializes");
    pretty.push('\n');
    pretty
}

/// The catalog must cover all registered functions, in
/// registration order (kept in lockstep with `register_all`). The internal
/// `approval::on-config-change` handler is registered separately via
/// `configuration::observe_config_changes` (mirroring session-manager /
/// context-manager), so it is not part of this public catalog.
#[test]
fn catalog_lists_all_functions_in_registration_order() {
    let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
    assert_eq!(
        ids,
        vec![
            "approval::gate",
            "approval::filesystem-access-watch",
            "approval::resolve",
            "approval::evaluate",
            "approval::list-pending",
            "approval::get-pending",
            "approval::set-mode",
            "approval::confirm-move",
            "approval::confirmed-move",
            "approval::add-always-allow",
            "approval::remove-always-allow",
            "approval::approve-always",
            "approval::let-through",
            "approval::get-settings",
            "approval::clear-grants",
            "approval::clear-settings",
            "approval::on-session-deleted",
            "approval::on-turn-completed",
        ]
    );
}

/// The event catalog must cover exactly the 2 event functions, in
/// registration order (kept in lockstep with `events::register_functions`).
#[test]
fn event_catalog_lists_both_event_functions_in_registration_order() {
    let ids: Vec<&str> = event_catalog().iter().map(|s| s.function_id).collect();
    assert_eq!(
        ids,
        vec![
            "approval::on-pending-created",
            "approval::on-pending-resolved"
        ]
    );
}

/// Every catalog entry matches its committed golden. Mismatches are
/// collected across ALL functions before failing so one run shows the
/// full drift, not just the first file.
#[test]
fn wire_schema_snapshots_match_goldens() {
    let mut failures = Vec::new();
    for spec in catalog() {
        let rel = golden_file_name(spec.function_id);
        let actual = spec_to_pretty_json(&spec);
        if let Err(msg) = support::check_golden(&rel, &actual) {
            failures.push(msg);
        }
    }
    assert!(
        failures.is_empty(),
        "{} wire-schema golden(s) drifted:\n\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Every event catalog entry matches its committed golden, and its handler
/// returns its input, so the request and response schemas are one schema.
#[test]
fn event_schema_snapshots_match_goldens() {
    let mut failures = Vec::new();
    for spec in event_catalog() {
        assert_eq!(
            spec.request_schema, spec.response_schema,
            "{}: an event function returns the event it is called with",
            spec.function_id
        );
        let rel = golden_file_name(spec.function_id);
        let actual = spec_to_pretty_json(&spec);
        if let Err(msg) = support::check_golden(&rel, &actual) {
            failures.push(msg);
        }
    }
    assert!(
        failures.is_empty(),
        "{} event wire-schema golden(s) drifted:\n\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// No function may ship the permissive `AnyValue` schema — the deploy-time
/// "unknown" request/response schema this convention exists to prevent. Every
/// request and response schema must be a typed struct.
#[test]
fn every_function_has_typed_request_and_response_schemas() {
    for spec in catalog() {
        support::assert_typed_schema(
            &format!("{} request_schema", spec.function_id),
            &spec.request_schema,
        );
        support::assert_typed_schema(
            &format!("{} response_schema", spec.function_id),
            &spec.response_schema,
        );
    }
}

/// Request schemas that carry field-level doc comments must keep them — a
/// rename or accidental removal of `///` comments is a breaking API change
/// even if types still compile. Only the functions whose request types
/// actually have doc-commented fields are checked here; the full wire surface
/// is already pinned by the golden snapshots above.
#[test]
fn schemas_carry_field_descriptions() {
    // Functions whose request types carry at least one "description" key in
    // their generated schema (struct-level or field-level doc comments):
    let must_have_descriptions = [
        "approval::gate",
        "approval::filesystem-access-watch",
        "approval::resolve",
        "approval::evaluate",
        "approval::list-pending",
        "approval::get-pending",
        "approval::confirm-move",
        "approval::confirmed-move",
        "approval::on-session-deleted",
        "approval::on-turn-completed",
    ];
    for spec in catalog() {
        if !must_have_descriptions.contains(&spec.function_id) {
            continue;
        }
        let rendered = serde_json::to_string(&spec.request_schema).expect("schema serializes");
        assert!(
            rendered.contains("description"),
            "{}: request schema lost its field descriptions",
            spec.function_id
        );
    }
}
