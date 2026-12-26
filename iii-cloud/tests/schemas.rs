//! Wire-schema snapshots for the `iii-cloud::*` functions. `catalog()` is the
//! single source of truth for each function's id, description and schemas;
//! each entry is compared with `tests/golden/schemas/<id>.json` (`::` is `.`).
//! Regenerate with `UPDATE_GOLDENS=1 cargo test`.

mod support;

use iii_cloud::functions::{FunctionSpec, catalog};

fn golden_file_name(function_id: &str) -> String {
    format!("schemas/{}.json", function_id.replace("::", "."))
}

fn pretty(spec: &FunctionSpec) -> String {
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
fn catalog_lists_the_public_ids_in_registration_order() {
    let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
    assert_eq!(
        ids,
        vec![
            "iii-cloud::connect",
            "iii-cloud::disconnect",
            "iii-cloud::status",
            "iii-cloud::folders",
            "iii-cloud::clone",
            "iii-cloud::project::resolve",
            "iii-cloud::project::status",
            "iii-cloud::project::checkout",
            "iii-cloud::project::use",
            "iii-cloud::project::forget",
            "iii-cloud::project::create",
            "iii-cloud::project::create_environment",
            "iii-cloud::environments::options",
            "iii-cloud::api",
            "iii-cloud::api::write",
            "iii-cloud::check",
            "iii-cloud::check::cancel",
            "iii-cloud::check::get",
            "iii-cloud::check::read",
            "iii-cloud::secret",
            "iii-cloud::secret::provide",
            "iii-cloud::secret::generate",
            "iii-cloud::deploy",
            "iii-cloud::auto::deploy",
            "iii-cloud::auto::fill",
            "iii-cloud::auto::rollback",
            "iii-cloud::auto::retry",
            "iii-cloud::auto::cancel",
            "iii-cloud::auto::restart",
            "iii-cloud::auto::set",
            "iii-cloud::publish",
            "iii-cloud::promote",
            "iii-cloud::version::changes",
            "iii-cloud::version::file",
            "iii-cloud::propose",
            "iii-cloud::watch",
            "iii-cloud::handoff",
            "iii-cloud::handoff::stop",
            "iii-cloud::handoff::bind",
            "iii-cloud::handoff::reach",
            "iii-cloud::handoffs",
            "iii-cloud::handoff::changes",
            "iii-cloud::handoff::file",
            "iii-cloud::handoff::progress",
            "iii-cloud::handoff::brief",
            "iii-cloud::handoff::push",
            "iii-cloud::handoff::allows",
            "iii-cloud::handoff::check_again",
            "iii-cloud::handoff::worktree",
            "iii-cloud::agent::feed",
            "iii-cloud::agent::send",
            "iii-cloud::agent::answer",
            "iii-cloud::values",
            "iii-cloud::values::save",
            "iii-cloud::values::skip",
            "iii-cloud::problem::skip",
            "iii-cloud::config::import",
            "iii-cloud::override::choose",
            "iii-cloud::logs::follow",
            "iii-cloud::logs::unfollow",
            "iii-cloud::logs::said",
            "iii-cloud::logs::lines",
            "iii-cloud::stream::follow",
            "iii-cloud::stream::unfollow",
            "iii-cloud::alerts",
            "iii-cloud::alerts::dismiss",
            "iii-cloud::state::reset::dismiss",
            "iii-cloud::site::preview",
            "iii-cloud::machine::status",
            "iii-cloud::on-change",
            "iii-cloud::on-log",
            "iii-cloud::on-stream",
        ]
    );
}

#[test]
fn wire_schema_snapshots_match_goldens() {
    let failures: Vec<String> = catalog()
        .iter()
        .filter_map(|s| support::check_golden(&golden_file_name(s.function_id), &pretty(s)).err())
        .collect();
    assert!(
        failures.is_empty(),
        "{} golden(s) drifted:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn every_function_has_typed_schemas() {
    for s in catalog() {
        support::assert_typed_schema(&format!("{} request", s.function_id), &s.request_schema);
        support::assert_typed_schema(&format!("{} response", s.function_id), &s.response_schema);
    }
}

/// The key connect path takes the secret's name alone; the ids are a fallback.
#[test]
fn connect_api_key_ids_are_optional() {
    let connect = &catalog()[0];
    let text = serde_json::to_string(&connect.request_schema).unwrap();
    assert!(text.contains("\"secret\""));
    let api_key = connect
        .request_schema
        .schema
        .subschemas
        .as_ref()
        .and_then(|s| s.one_of.as_ref())
        .unwrap()
        .iter()
        .map(|s| serde_json::to_value(s).unwrap())
        .find(|v| v.pointer("/properties/secret").is_some())
        .unwrap();
    assert_eq!(api_key["required"], serde_json::json!(["method", "secret"]));
}

/// The agent's calls follow these rules, and a function they don't name waits for the person's OK.
/// That is right for the one that writes on their GitHub, and an oversight for any other.
#[test]
fn the_permission_rules_name_every_function_but_the_one_that_asks() {
    for rules in [
        include_str!("../../iii-permissions.yaml"),
        include_str!("../iii-permissions.yaml"),
    ] {
        let unnamed: Vec<&str> = catalog()
            .iter()
            .map(|s| s.function_id)
            .filter(|id| {
                !["", "!"]
                    .iter()
                    .any(|sign| rules.contains(&format!("\n  - '{sign}{id}'\n")))
            })
            .collect();
        assert_eq!(unnamed, ["iii-cloud::handoff::push"]);
    }
}
