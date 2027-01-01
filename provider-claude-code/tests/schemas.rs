//! Wire-schema snapshots for the `provider::claude-code::*` functions, and
//! (on Linux and macOS) the Chat harness's `claude-code::*` ones
//! (`provider_claude_code::cli::surface::catalog()`).
//!
//! `provider_claude_code::surface::catalog()` is the single source of truth for
//! each function's id, registration description, and schemars-derived
//! request/response schemas (generated with the same `SchemaSettings::draft07()`
//! construction iii-sdk uses at registration, from the same input/output
//! structs). Each entry is serialized to pretty JSON and compared against
//! `tests/golden/schemas/<id>.json` (`::` maps to `.` in filenames).
//!
//! These snapshots ARE the product surface consumed by the router and agents —
//! any schema or description change must land as an explicit golden diff.
//! Regenerate with `UPDATE_GOLDENS=1 cargo test`.

mod support;

use provider_claude_code::surface::{FunctionSpec, catalog};

/// Every function the worker registers: the provider's, then the harness's.
fn all() -> Vec<FunctionSpec> {
    #[allow(unused_mut)]
    let mut specs = catalog();
    #[cfg(unix)]
    specs.extend(provider_claude_code::cli::surface::catalog());
    specs
}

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

/// The catalog must cover exactly the registered functions, in registration
/// order (kept in lockstep with `register::register_provider`, then
/// `register::register_install`).
#[test]
fn catalog_lists_all_functions_in_registration_order() {
    let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
    assert_eq!(
        ids,
        vec![
            "provider::claude-code::stream",
            "provider::claude-code::abort",
            "provider::claude-code::refresh_models",
            "provider::claude-code::on_router_ready",
            "provider::claude-code::count_tokens",
            "provider::claude-code::auth::status",
            "provider::claude-code::install",
            "provider::claude-code::install::status",
            "provider::claude-code::install::on-changed",
        ]
    );
}

/// The harness's functions, in registration order (kept in lockstep with
/// `cli::worker`'s registration).
#[cfg(unix)]
#[test]
fn the_harness_catalog_lists_its_functions_in_registration_order() {
    let ids: Vec<&str> = provider_claude_code::cli::surface::catalog()
        .iter()
        .map(|s| s.function_id)
        .collect();
    assert_eq!(
        ids,
        vec![
            "claude-code::harness::describe",
            "claude-code::harness::turn",
            "claude-code::harness::cancel",
            "claude-code::harness::answer",
            "claude-code::harness::steer",
            "claude-code::harness::adopt",
            "claude-code::harness::models",
            "claude-code::harness::commands",
            "claude-code::on-session-deleted",
            "claude-code::sessions::list",
            "claude-code::background::list",
            "claude-code::background::read",
            "claude-code::background::stop",
            "claude-code::background::on-changed",
            "claude-code::permissions::list",
            "claude-code::permissions::on-changed",
            "claude-code::permissions::check",
            "claude-code::permissions::remove",
            "claude-code::permissions::retry-relay",
            "claude-code::inbox::get",
            "claude-code::inbox::set",
            "claude-code::terminal::needs",
            "claude-code::accounts::switch-now",
            "claude-code::accounts::stop-holders",
            "claude-code::terminals::list",
            "claude-code::terminals::set",
            "claude-code::terminals::on-changed",
        ]
    );
}

/// Every catalog entry matches its committed golden. Mismatches are collected
/// across ALL functions before failing so one run shows the full drift.
#[test]
fn wire_schema_snapshots_match_goldens() {
    let mut failures = Vec::new();
    for spec in all() {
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

/// No function may ship the permissive `AnyValue` schema — the deploy-time
/// "unknown" request/response schema this convention exists to prevent.
#[test]
fn every_function_has_typed_request_and_response_schemas() {
    for spec in all() {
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

/// No stale goldens: every file under tests/golden/schemas/ must correspond to
/// a current catalog entry (catches renames/removals that forget the snapshot).
#[test]
fn no_orphan_schema_goldens() {
    let dir = support::golden_root().join("schemas");
    let expected: Vec<String> = all()
        .iter()
        .map(|s| format!("{}.json", s.function_id.replace("::", ".")))
        .collect();
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        // The harness's goldens, where it is not built.
        if cfg!(not(unix)) && name.starts_with("claude-code.") {
            continue;
        }
        assert!(
            expected.iter().any(|e| e == &name),
            "orphan golden tests/golden/schemas/{name}: no catalog entry \
             produces it. Delete it or fix the catalog."
        );
    }
}
