//! Wire-schema snapshots for the agent-facing `harness::*` functions.
//!
//! `harness::surface::catalog()` is the single source of truth for each
//! function's id and schemars-derived request/response schemas (generated with
//! the same `SchemaSettings::draft07()` construction iii-sdk uses at
//! registration). Each entry is serialized to pretty JSON and compared against
//! `tests/golden/schemas/<id>.json` (`::` maps to `.` in filenames).
//!
//! Regenerate with `UPDATE_GOLDENS=1 cargo test`.

mod support;

use harness::surface::{FunctionSpec, catalog};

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

#[test]
fn deletion_event_schema_matches_golden() {
    let snapshot =
        harness::surface::schema_value::<harness::functions::delete_session_tree::Snapshot>();
    let actual = serde_json::json!({
        "function_id": harness::deletion_events::ON_SESSION_TREE_DELETION_FN,
        "request_format": snapshot,
        "response_format": snapshot,
    });
    support::check_golden(
        "schemas/harness.on-session-tree-deletion.json",
        &(serde_json::to_string_pretty(&actual).unwrap() + "\n"),
    )
    .unwrap();
}

#[test]
fn ask_event_schemas_match_goldens() {
    let entry = harness::surface::schema_value::<harness::events::AskEvent>();
    for function_id in [
        harness::events::ON_ASK_FN,
        harness::events::ON_ASK_SETTLED_FN,
    ] {
        let actual = serde_json::json!({
            "function_id": function_id,
            "request_format": entry.clone(),
            "response_format": entry.clone(),
        });
        support::check_golden(
            &golden_file_name(function_id),
            &(serde_json::to_string_pretty(&actual).unwrap() + "\n"),
        )
        .unwrap();
    }
}

#[test]
fn ask_relay_needs_you_and_accounts_event_schemas_match_goldens() {
    for (function_id, format) in [
        (
            harness::events::ON_ASK_RELAY_FN,
            harness::surface::schema_value::<harness::events::AskRelayEvent>(),
        ),
        (
            harness::events::ON_NEEDS_YOU_FN,
            harness::surface::schema_value::<harness::events::NeedsYouEvent>(),
        ),
        (
            harness::accounts_facade::ON_CHANGED_ID,
            harness::surface::schema_value::<harness::accounts_facade::wire::ChangedEvent>(),
        ),
        (
            harness::background::ON_CHANGED_ID,
            harness::surface::schema_value::<harness::background::Notice>(),
        ),
    ] {
        let actual = serde_json::json!({
            "function_id": function_id,
            "request_format": format.clone(),
            "response_format": format,
        });
        support::check_golden(
            &golden_file_name(function_id),
            &(serde_json::to_string_pretty(&actual).unwrap() + "\n"),
        )
        .unwrap();
    }
}

#[test]
fn catalog_lists_all_functions_in_registration_order() {
    let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
    assert_eq!(
        ids,
        vec![
            "harness::send",
            "harness::compact",
            "harness::spawn",
            "harness::ask",
            "harness::ask::answer",
            "harness::ask::dismiss",
            "harness::ask::withdraw",
            "harness::ask::list",
            "harness::ask::relay",
            "harness::needs-you::list",
            "iii::background::list",
            "iii::background::read",
            "iii::background::stop",
            "harness::link-card",
            "harness::chat-key::register",
            "harness::chat-key::revoke",
            "harness::chat-key::check",
            "harness::observe",
            "harness::unobserve",
            "harness::turn",
            "harness::function::call",
            "harness::function::resolve",
            "harness::stop",
            "harness::delete-session-tree",
            "harness::delete-session-tree-status",
            "harness::status",
            "harness::context-policy",
            "harness::system-prompt::get",
            "harness::session-tree",
            "harness::metrics",
            "harness::observers::list",
            "harness::observers::dispose",
            "harness::set-description",
            "harness::agent::extend",
            "harness::todo",
            "harness::folders::list",
            "harness::folders::upsert",
            "harness::folders::delete",
            "harness::projects::list",
            "harness::projects::create",
            "harness::projects::update",
            "harness::projects::delete",
            "harness::projects::assign",
            "harness::projects::upsert",
            "harness::context-items",
            "harness::chat-settings::get",
            "harness::chat-settings::set",
            "harness::side-chat::open",
            "harness::side-chat::close",
            "harness::side-chat::keep",
            "harness::side-chat::summarize",
            "harness::side-chat::source::search",
            "harness::side-chat::source::read",
            "harness::side-chat::consult",
            "harness::side-chat::digest",
            "harness::side-chat::said",
            "harness::side-chat::settle",
            "harness::side-chat::take-back",
            "harness::limits::check",
            "harness::limits::get",
            "harness::limits::forget",
            "harness::limits::always",
            "harness::retry",
            "harness::metrics::account-split",
            "harness::metrics::usage",
            "harness::autocompact::models",
            "harness::autocompact::log",
            "harness::budget::get",
            "harness::budget::raise",
            "harness::budget::delete",
            "harness::harnesses::list",
            "harness::harnesses::models",
            "harness::harnesses::commands",
            "harness::hooks::list",
            "harness::turn::report",
            "harness::ask::open",
            "harness::agent-named",
            "harness::handoff::render",
            "harness::switch",
            "harness::accounts::list",
            "harness::accounts::usage::read",
            "harness::accounts::pins",
            "harness::accounts::sign_in::start",
            "harness::accounts::sign_in::status",
            "harness::accounts::sign_in::input",
            "harness::accounts::sign_in::cancel",
            "harness::accounts::set_default",
            "harness::accounts::switch_now",
            "harness::accounts::pin",
            "harness::accounts::update",
            "harness::accounts::remove",
            "harness::accounts::rules",
            "harness::accounts::dismiss",
            "harness::accounts::resolve",
        ]
    );
}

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

#[test]
fn metrics_request_schema_accepts_exactly_one_session_id_spelling() {
    use harness::functions::metrics::SessionMetricsRequestV1;
    use serde_json::json;

    let spec = catalog()
        .into_iter()
        .find(|spec| spec.function_id == "harness::metrics")
        .unwrap();
    let schema = serde_json::to_value(spec.request_schema).unwrap();
    let validator = jsonschema::JSONSchema::compile(&schema).unwrap();
    for (payload, valid) in [
        (json!({"root_session_id": "s_root"}), true),
        (json!({"session_id": "s_child"}), true),
        (json!({"session_id": "s_child", "extra": true}), true),
        (json!({}), false),
        (
            json!({"root_session_id": "s_root", "session_id": "s_root"}),
            false,
        ),
        (
            json!({"root_session_id": "s_root", "session_id": "s_child"}),
            false,
        ),
        (json!({"root_session_id": null}), false),
        (json!({"session_id": null}), false),
        (json!({"root_session_id": 42}), false),
        (json!({"session_id": 42}), false),
        (
            json!({"root_session_id": "s_root", "omit_context": true}),
            true,
        ),
        (
            json!({"session_id": "s_child", "omit_context": false}),
            true,
        ),
        (
            json!({"root_session_id": "s_root", "omit_context": "yes"}),
            false,
        ),
        (json!({"omit_context": true}), false),
        (
            json!({"session_id": "s_child", "subtree": true, "omit_traces": true}),
            true,
        ),
        (json!({"session_id": "s_child", "subtree": "yes"}), false),
        (json!({"session_id": "s_child", "omit_traces": 1}), false),
    ] {
        assert_eq!(
            validator.is_valid(&payload),
            valid,
            "schema validation for {payload}"
        );
        assert_eq!(
            serde_json::from_value::<SessionMetricsRequestV1>(payload.clone()).is_ok(),
            valid,
            "deserialization for {payload}"
        );
    }
}

#[test]
fn metrics_response_schema_requires_counters_but_accepts_null_and_measured_values() {
    use harness::functions::metrics::SessionMetricsResponseV1;
    use serde_json::json;

    let spec = catalog()
        .into_iter()
        .find(|spec| spec.function_id == "harness::metrics")
        .unwrap();
    let schema = serde_json::to_value(spec.response_schema).unwrap();
    let validator = jsonschema::JSONSchema::compile(&schema).unwrap();
    let counters = [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
        "cost_usd",
    ];
    for value in [json!(null), json!(0), json!(7)] {
        let mut response = json!({
            "root_session_id": "s_root",
            "complete": true,
            "totals": {
                "sessions": 1,
                "turns": 1,
                "function_calls": 0,
                "function_call_errors": 0
            },
            "by_session": [{
                "session_id": "s_root",
                "depth": 0,
                "turns": 1,
                "function_calls": 0,
                "function_call_errors": 0
            }]
        });
        for counter in counters {
            response["totals"][counter] = value.clone();
            response["by_session"][0][counter] = value.clone();
        }
        let response = serde_json::to_value(
            serde_json::from_value::<SessionMetricsResponseV1>(response).unwrap(),
        )
        .unwrap();
        assert!(
            validator.is_valid(&response),
            "response with {value} counters"
        );
        for object in ["/totals", "/by_session/0"] {
            for counter in counters {
                let mut missing = response.clone();
                missing
                    .pointer_mut(object)
                    .unwrap()
                    .as_object_mut()
                    .unwrap()
                    .remove(counter);
                assert!(
                    !validator.is_valid(&missing),
                    "{object}/{counter} must be present even when null"
                );
            }
        }
    }
}

#[test]
fn deletion_snapshot_schema_rejects_zero_attempt() {
    use harness::functions::delete_session_tree::Snapshot;
    use serde_json::json;

    let spec = catalog()
        .into_iter()
        .find(|spec| spec.function_id == "harness::delete-session-tree")
        .unwrap();
    let schema = serde_json::to_value(spec.response_schema).unwrap();
    let validator = jsonschema::JSONSchema::compile(&schema).unwrap();
    let valid = json!({"operation_id":"op", "attempt":1, "session_id":"s", "status":"deleting", "deleted_session_ids":[]});
    let invalid = json!({"operation_id":"op", "attempt":0, "session_id":"s", "status":"deleting", "deleted_session_ids":[]});
    assert!(validator.is_valid(&valid));
    assert!(!validator.is_valid(&invalid));
    assert!(serde_json::from_value::<Snapshot>(invalid).is_err());
}

/// Each hook function publishes its point's input as `request_format` and
/// `response_format` (what observers observe), and `HookArgs` as
/// `args_format`.
#[test]
fn hook_function_formats_match_goldens() {
    use harness::hooks::{HookArgs, HookPoint};
    let mut failures = Vec::new();
    for point in HookPoint::all() {
        let actual = serde_json::json!({
            "function_id": point.function_id(),
            "request_format": point.input_format(),
            "response_format": point.input_format(),
            "args_format": harness::surface::schema_value::<HookArgs>(),
        });
        if let Err(msg) = support::check_golden(
            &golden_file_name(point.function_id()),
            &(serde_json::to_string_pretty(&actual).unwrap() + "\n"),
        ) {
            failures.push(msg);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The inputs the harness calls the hook functions with validate against
/// the formats those functions publish.
#[test]
fn hook_inputs_validate_against_their_published_formats() {
    use harness::hooks::HookPoint;
    use serde_json::{Value, json};

    let call = json!({ "id": "c_1", "function_id": "shell::run", "namespace": "laptop",
        "implicit_namespace": "default", "arguments": { "cmd": "ls" } });
    let task = json!({ "label": "ship", "status": "completed" });
    let switch = json!({ "from": { "model": "a", "provider": "p" }, "to": { "model": "b" } });
    let cases: [(HookPoint, Value); 22] = [
        (
            HookPoint::PostInstall,
            json!({ "version": "2", "first": false }),
        ),
        (
            HookPoint::PreCommand,
            json!({ "command": { "name": "compact", "arguments": "keep the ids", "harness": "iii" } }),
        ),
        (HookPoint::PreModelSwitch, json!({ "switch": switch })),
        (HookPoint::PostModelSwitch, json!({ "switch": switch })),
        (
            HookPoint::PreTurn,
            json!({ "prompt": [{ "entry_id": "e_1", "text": "hi", "origin": { "notification": true },
                "attachments": [{ "id": "a_1", "name": "a.pdf", "mime": "application/pdf" }] }] }),
        ),
        (
            HookPoint::PostFileChange,
            json!({ "files": [
                { "path": "/work/p/a.rs", "writer": { "session_id": "s_2" }, "changed_at": 1_765_200_000_000_i64 },
                { "path": "/work/p/b.rs", "changed_at": 1_765_200_000_000_i64 },
            ] }),
        ),
        (
            HookPoint::PostFolderOpened,
            json!({ "folder": { "path": "/work/p" } }),
        ),
        (
            HookPoint::PostSessionStart,
            json!({ "session": { "model": "m", "working_directory": "/work/p" } }),
        ),
        (
            HookPoint::PreGenerate,
            json!({ "generate": {
                "system_prompt": "base",
                "messages": [{ "role": "user", "content": "hi" }],
                "model": "m",
                "provider": "p",
                "functions_generation": 3,
                "tools": [{ "name": "shell::run" }],
                "expose": "agent_call",
            },
            "parent": { "session_id": "s_p", "turn_id": "t_p", "function_call_id": "fc" },
            "parent_session_id": "s_root" }),
        ),
        (
            HookPoint::PostGenerate,
            json!({ "generated": { "message": { "role": "assistant" } } }),
        ),
        (
            HookPoint::PreMessageShown,
            json!({ "message": { "entry_id": "e_1", "text": "It is 42." } }),
        ),
        (
            HookPoint::PreCall,
            json!({ "call": call, "resume_after": "gate::hold" }),
        ),
        (
            HookPoint::PostCall,
            json!({ "call": call, "result": {
                "function_call_id": "c_1",
                "function_id": "shell::run",
                "content": [{ "type": "text", "text": "ok" }],
                "is_error": false,
                "details": null,
            } }),
        ),
        (
            HookPoint::PostCallBatch,
            json!({ "calls": [{ "id": "c_1", "function_id": "shell::run", "namespace": "default",
                "arguments": {}, "is_error": false, "content": [] }] }),
        ),
        (
            HookPoint::PostFolderChange,
            json!({ "folder": { "from": "/work/p", "to": "/work/p.feature" } }),
        ),
        (
            HookPoint::PreSubagent,
            json!({ "subagent": { "task": "Fix it", "harness": "iii" } }),
        ),
        (
            HookPoint::PreTaskCreate,
            json!({ "tasks": [task], "items": [task] }),
        ),
        (
            HookPoint::PreTaskComplete,
            json!({ "tasks": [task], "items": [task] }),
        ),
        (
            HookPoint::PostCallRefused,
            json!({
                "call": call,
                "refusal": { "by": "holder", "held_by": "approval::gate", "reason": "No." },
            }),
        ),
        (HookPoint::PostTurn, json!({ "result": { "rows": 4 } })),
        (
            HookPoint::PostTurnFailed,
            json!({ "failure": { "outcome": "failed", "reason": "The model is overloaded.",
                "code": "router/provider_transient", "retryable": true, "continues": false } }),
        ),
        (
            HookPoint::PreCompact,
            json!({ "compact": { "compaction_id": "cmp_1", "trigger": "auto", "model": "m" } }),
        ),
    ];
    for (point, extra) in cases {
        let mut input = json!({
            "point": point.input_name(),
            "session_id": "s_1",
            "turn_id": "t_1",
            "step": 2,
            "depth": 1,
            "metadata": { "tenant": "acme" },
            "own_namespace": "default",
            "agent_id": "workflow",
        });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let schema = point.input_format();
        let validator = jsonschema::JSONSchema::compile(&schema).unwrap();
        assert!(
            validator.is_valid(&input),
            "{} input {input} against {schema}",
            point.function_id()
        );
        if point != HookPoint::PreTurn {
            // The point's own field is required.
            let mut bare = input.clone();
            for key in extra.as_object().unwrap().keys() {
                if key != "resume_after" {
                    bare.as_object_mut().unwrap().remove(key);
                }
            }
            assert!(
                !validator.is_valid(&bare),
                "{} without {extra}",
                point.function_id()
            );
        }
    }
}
