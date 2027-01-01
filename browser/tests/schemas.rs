//! Wire-schema snapshots for the `browser::*` functions of `functions::catalog()`.
//!
//! `browser::functions::catalog()` is the single source of truth for each
//! function's id, registration description, and schemars-derived
//! request/response schemas (generated with the same
//! `SchemaSettings::draft07()` construction iii-sdk uses at registration,
//! from the same input/output structs). Each entry is serialized to pretty
//! JSON and compared against `tests/golden/schemas/<id>.json` (`::` maps to
//! `.` in filenames).
//!
//! These snapshots ARE the product surface consumed by callers and agents;
//! any schema or description change must land as an explicit golden diff.
//! Regenerate with `UPDATE_GOLDENS=1 cargo test`.

mod support;

use browser::functions::{FunctionSpec, catalog};

fn golden_file_name(function_id: &str) -> String {
    format!("schemas/{}.json", function_id.replace("::", "."))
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

/// The catalog must cover exactly the registered functions, in
/// registration order (kept in lockstep with `register_all`).
#[test]
fn catalog_lists_all_functions_in_registration_order() {
    let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
    assert_eq!(
        ids,
        vec![
            "browser::sessions::start",
            "browser::sessions::list",
            "browser::sessions::stop",
            "browser::sessions::take",
            "browser::sessions::give_back",
            "browser::steps::read",
            "browser::sessions::attach",
            "browser::tabs::list",
            "browser::doctor",
            "browser::chromium::status",
            "browser::chromium::install",
            "browser::obscura::install",
            "browser::navigate",
            "browser::snapshot",
            "browser::elements",
            "browser::screenshot",
            "browser::act",
            "browser::run",
            "browser::evaluate",
            "browser::execute",
            "browser::handoff",
            "browser::handoff::confirm",
            "browser::console::read",
            "browser::network::read",
            "browser::history",
            "browser::dom::read",
            "browser::styles::read",
            "browser::styles::write",
            "browser::screencast::start",
            "browser::screencast::stop",
            "browser::frame",
            "browser::stream::start",
            "browser::stream::answer",
            "browser::stream::renew",
            "browser::stream::stop",
            "browser::field::get",
            "browser::field::edit",
            "browser::field::step",
            "browser::ask::get",
            "browser::ask::answer",
            "browser::ask::file",
            "browser::recording::start",
            "browser::recording::stop",
            "browser::recording::list",
            "browser::recording::get",
            "browser::recording::read",
            "browser::recording::delete",
            "browser::recording::keep",
            "browser::wrong::read",
            "browser::wrong::detail",
            "browser::pick::hint",
            "browser::pick::start",
            "browser::pick::resolve",
            "browser::pick::stop",
            "browser::find-in-page",
            "browser::zoom",
            "browser::pdf",
            "browser::render-pdf-page",
            "browser::render-html",
            "browser::history::list",
            "browser::clear-data",
            "browser::clear-browser-data",
            "browser::downloads::list",
            "browser::download",
            "browser::download::remove",
            "browser::upload",
            "browser::resize",
            "browser::cookies::list",
            "browser::cookies::set",
            "browser::cookies::clear",
            "browser::profiles::list",
            "browser::profiles::create",
            "browser::profiles::rename",
            "browser::profiles::set-agents",
            "browser::profiles::remove",
        ]
    );
}

/// Every catalog entry matches its committed golden. Mismatches are
/// collected across ALL functions before failing so one run shows the full
/// drift, not just the first file.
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

/// No function may ship the permissive `AnyValue` schema (the deploy-time
/// "unknown" request/response schema this convention exists to prevent).
/// Every request and response schema must be a typed struct.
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
