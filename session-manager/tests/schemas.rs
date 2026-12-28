//! Wire-schema snapshots for every `session::*` function this worker registers.
//!
//! `session_manager::surface::catalog()` is the single source of truth for each
//! function's id and schemars-derived request/response schemas (generated with
//! the same `SchemaSettings::draft07()` construction iii-sdk uses at
//! registration, from the same input/output structs). Each entry is serialized
//! to pretty JSON and compared against `tests/golden/schemas/<id>.json` (`::`
//! maps to `.` in filenames).
//!
//! These snapshots ARE the product surface consumed by callers and agents —
//! any schema change must land as an explicit golden diff. Regenerate with
//! `UPDATE_GOLDENS=1 cargo test`.

mod support;

use session_manager::surface::{FunctionSpec, catalog};

fn golden_file_name(function_id: &str) -> String {
    format!("schemas/{}.json", function_id.replace("::", "."))
}

fn spec_to_pretty_json(spec: &FunctionSpec) -> String {
    let value = serde_json::json!({
        "function_id": spec.function_id,
        "request_schema": spec.request_schema,
        "response_schema": spec.response_schema,
    });
    let mut pretty = serde_json::to_string_pretty(&value).expect("spec serializes");
    pretty.push('\n');
    pretty
}

/// The catalog must cover exactly the registered functions, in registration
/// order (event functions, then the store protocol, then session::*, then the
/// configuration handlers — kept in lockstep with the boot sequence in
/// `main.rs`).
#[test]
fn catalog_lists_all_functions_in_registration_order() {
    let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
    assert_eq!(
        ids,
        vec![
            "session::on-created",
            "session::on-message-added",
            "session::on-message-updated",
            "session::on-status-changed",
            "session::on-meta-updated",
            "session::on-deleted",
            "session::store::on-events",
            "session::store::get-meta",
            "session::store::put-meta",
            "session::store::delete-meta",
            "session::store::list-metas",
            "session::store::get-entry",
            "session::store::put-entry",
            "session::store::commit-append",
            "session::store::list-entries",
            "session::store::list-entry-summaries",
            "session::store::get-entries",
            "session::store::delete-entries",
            "session::store::get-active-leaf",
            "session::store::set-active-leaf",
            "session::store::delete-active-leaf",
            "session::store::put-attachment",
            "session::store::get-attachment",
            "session::store::list-attachments",
            "session::store::delete-attachment",
            "session::store::delete-attachments",
            "session::store::add-attachment",
            "session::store::read-attachment",
            "session::store::copy-attachment",
            "session::store::create-upload",
            "session::store::list-uploads",
            "session::store::append-upload",
            "session::store::finish-upload",
            "session::store::delete-upload",
            "session::store::stored-sizes",
            "session::store::publish-events",
            "session::create",
            "session::ensure",
            "session::get",
            "session::list",
            "session::set-meta",
            "session::patch-meta",
            "session::archive",
            "session::unarchive",
            "session::set-harness",
            "session::set-draft",
            "session::set-status",
            "session::delete",
            "session::append",
            "session::append-many",
            "session::update-message",
            "session::messages",
            "session::get-message",
            "session::messages-tail",
            "session::messages-range",
            "session::fork",
            "session::set-active-leaf",
            "session::put-attachment",
            "session::upload-start",
            "session::upload-chunk",
            "session::upload-status",
            "session::upload-finish",
            "session::upload-abort",
            "session::get-attachment",
            "session::list-attachments",
            "session::delete-attachment",
            "session::read-attachment",
            "session::search",
            "session::sizes",
            "session::mention::search",
            "session::mention::get",
            "session::attachments::mention::search",
            "session::attachments::mention::get",
            "session::on-config-change",
            "session::config-status",
        ]
    );
}

/// Every catalog entry matches its committed golden. Mismatches are collected
/// across ALL functions before failing so one run shows the full drift.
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

/// No function may ship the permissive `AnyValue` schema — the deploy-time
/// "unknown" request/response schema this convention exists to prevent.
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

/// No stale goldens: every file under tests/golden/schemas/ must correspond to
/// a current catalog entry (catches renames/removals that forget the snapshot).
#[test]
fn no_orphan_schema_goldens() {
    let dir = support::golden_root().join("schemas");
    let expected: Vec<String> = catalog()
        .iter()
        .map(|s| format!("{}.json", s.function_id.replace("::", ".")))
        .collect();
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            expected.iter().any(|e| e == &name),
            "orphan golden tests/golden/schemas/{name}: no catalog entry \
             produces it. Delete it or fix the catalog."
        );
    }
}

/// Every answer that holds a session's record. A new one belongs here once
/// its handler passes the record through `Deps::told`, which leaves the draft
/// out for an agent. A session just made has none, and the store protocol
/// carries the records between instances.
#[test]
fn the_answers_that_can_hold_a_draft_are_known() {
    let holding: Vec<&str> = catalog()
        .iter()
        .filter(|spec| {
            let schema = serde_json::to_string(&spec.response_schema).unwrap();
            schema.contains("draft_attachments")
        })
        .map(|spec| spec.function_id)
        .collect();
    assert_eq!(
        holding,
        [
            "session::store::get-meta",
            "session::store::list-metas",
            "session::store::commit-append",
            "session::create",
            "session::ensure",
            "session::get",
            "session::list",
            "session::set-meta",
            "session::patch-meta",
            "session::archive",
            "session::unarchive",
            "session::set-harness",
            "session::fork",
        ]
    );
}
