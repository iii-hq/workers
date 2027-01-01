//! @engine steps: drive the registered production surface through a
//! live iii engine. Every step soft-skips (early-returns) when no
//! engine is reachable, so `cargo test --test bdd` stays green on
//! hosts without `iii`.

use std::sync::Arc;
use std::time::Duration;

use cucumber::gherkin::Step;
use cucumber::{given, then, when};
use iii_sdk::{CallRequest, Capture, IIIClient, Source};
use serde_json::{Value, json};

use session_manager::events::EventKind;

use super::common_steps::{lookup_path, parse_expected};
use crate::common::engine::{outsider, received_by, register_recorder_function, worker_named};
use crate::common::world::{EngineObserver, SessionWorld};

#[given("the iii engine is reachable")]
async fn engine_reachable(_world: &mut SessionWorld) {
    // Soft marker: each step below guards on world.engine itself.
}

#[given(regex = r#"^over the engine I call "([^"]+)" with:$"#)]
#[when(regex = r#"^over the engine I call "([^"]+)" with:$"#)]
async fn engine_call(world: &mut SessionWorld, function: String, step: &Step) {
    let iii = world.engine.clone();
    call(world, iii, function, step, Value::Null).await;
}

/// The same call with the mark the harness puts on an agent's.
#[when(regex = r#"^over the engine an agent calls "([^"]+)" with:$"#)]
async fn engine_call_by_an_agent(world: &mut SessionWorld, function: String, step: &Step) {
    let mark = json!({ "__harness_session": "s-agent" });
    let iii = world.engine.clone();
    call(world, iii, function, step, mark).await;
}

/// The same call without the mark, from a worker the engine knows by `name`.
#[when(regex = r#"^over the engine the worker "([^"]+)" calls "([^"]+)" with:$"#)]
async fn engine_call_by_a_worker(
    world: &mut SessionWorld,
    name: String,
    function: String,
    step: &Step,
) {
    if world.engine.is_none() {
        return;
    }
    let worker = worker_named(&name).await;
    call(world, Some(worker.clone()), function, step, Value::Null).await;
    worker.shutdown();
}

/// With `null` metadata it is a call without any.
async fn call(
    world: &mut SessionWorld,
    iii: Option<Arc<IIIClient>>,
    function: String,
    step: &Step,
    metadata: Value,
) {
    let Some(iii) = iii else {
        return;
    };
    let raw = world.substitute(step.docstring.as_deref().unwrap_or("{}"));
    let payload: Value = serde_json::from_str(raw.trim())
        .unwrap_or_else(|e| panic!("payload docstring must be valid JSON: {e}"));
    let request = CallRequest {
        function_id: function,
        payload,
        action: None,
        timeout_ms: Some(10_000),
    };
    match iii.call(request.metadata(metadata)).await {
        Ok(v) => {
            world.last_response = Some(v);
            world.last_error = None;
        }
        Err(e) => {
            world.last_response = None;
            world.last_error = Some(e.to_string());
        }
    }
}

#[then("the engine call succeeds")]
async fn engine_call_succeeds(world: &mut SessionWorld) {
    if world.engine.is_none() {
        return;
    }
    if let Some(err) = &world.last_error {
        panic!("expected engine call to succeed, got: {err}");
    }
    assert!(world.last_response.is_some(), "no engine call was made");
}

#[then(regex = r#"^the engine call fails with code "([^"]+)"$"#)]
async fn engine_call_fails(world: &mut SessionWorld, code: String) {
    if world.engine.is_none() {
        return;
    }
    let err = world
        .last_error
        .as_ref()
        .unwrap_or_else(|| panic!("expected engine failure with {code} but the call succeeded"));
    assert!(
        err.contains(&code),
        "expected engine error containing `{code}`, got `{err}`"
    );
}

#[then(regex = r#"^the engine response field "([^"]+)" is (.+)$"#)]
async fn engine_response_field(world: &mut SessionWorld, path: String, raw: String) {
    if world.engine.is_none() {
        return;
    }
    let expected = parse_expected(&world.substitute(&raw));
    let response = world
        .last_response
        .as_ref()
        .expect("no engine call was made");
    let actual = lookup_path(response, &path)
        .unwrap_or_else(|| panic!("engine response has no field `{path}`: {response}"));
    assert_eq!(
        actual, &expected,
        "engine response field `{path}` is {actual}, expected {expected}"
    );
}

#[then(regex = r#"^the engine response has no field "([^"]+)"$"#)]
async fn engine_response_field_absent(world: &mut SessionWorld, path: String) {
    if world.engine.is_none() {
        return;
    }
    let response = world
        .last_response
        .as_ref()
        .expect("no engine call was made");
    let found = lookup_path(response, &path);
    assert!(
        found.is_none(),
        "expected `{path}` to be absent, got {found:?}"
    );
}

#[then(regex = r#"^the engine response field "([^"]+)" has length (\d+)$"#)]
async fn engine_response_field_length(world: &mut SessionWorld, path: String, expected: usize) {
    if world.engine.is_none() {
        return;
    }
    let response = world
        .last_response
        .as_ref()
        .expect("no engine call was made");
    let value = lookup_path(response, &path)
        .unwrap_or_else(|| panic!("engine response has no field `{path}`: {response}"));
    let len = value
        .as_array()
        .unwrap_or_else(|| panic!("field `{path}` is not an array: {value}"))
        .len();
    assert_eq!(
        len, expected,
        "field `{path}` has length {len}, expected {expected}"
    );
}

#[then("the engine response is null")]
async fn engine_response_null(world: &mut SessionWorld) {
    if world.engine.is_none() {
        return;
    }
    let response = world
        .last_response
        .as_ref()
        .expect("no engine call was made");
    assert!(
        response.is_null(),
        "expected null engine response, got {response}"
    );
}

#[given(regex = r#"^over the engine I alias the response field "([^"]+)" as "([^"]+)"$"#)]
#[when(regex = r#"^over the engine I alias the response field "([^"]+)" as "([^"]+)"$"#)]
#[then(regex = r#"^over the engine I alias the response field "([^"]+)" as "([^"]+)"$"#)]
async fn engine_alias(world: &mut SessionWorld, path: String, alias: String) {
    if world.engine.is_none() {
        return;
    }
    let response = world
        .last_response
        .as_ref()
        .expect("no engine call was made");
    let value = lookup_path(response, &path)
        .unwrap_or_else(|| panic!("engine response has no field `{path}`: {response}"));
    let rawval = match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    world.aliases.insert(alias, rawval);
}

// ---------------------------------------------------------------------------
// Engine observers
// ---------------------------------------------------------------------------

/// Observe a session event function over the engine with a recorder
/// function as the target, the event delivered as output, and wait until
/// the observer is active.
#[given(regex = r#"^an engine observer "([^"]+)" of "([^"]+)" with filters:$"#)]
async fn engine_observer(world: &mut SessionWorld, alias: String, source: String, step: &Step) {
    let Some(iii) = world.engine.clone() else {
        return;
    };
    assert!(
        EventKind::from_function_id(&source).is_some(),
        "{source} is not a session event function"
    );
    let raw = world.substitute(step.docstring.as_deref().unwrap_or("{}"));
    let filters: Value = serde_json::from_str(raw.trim())
        .unwrap_or_else(|e| panic!("filters docstring must be valid JSON: {e}"));

    let target = register_recorder_function(&iii);
    let handle = iii.observe(
        Source::function(source.as_str())
            .filters(filters)
            .capture([Capture::Output]),
        target.as_str(),
    );
    match tokio::time::timeout(Duration::from_secs(10), handle.ready()).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => panic!("engine observer {alias} of {source} was refused: {e}"),
        Err(_) => panic!("engine observer {alias} of {source} did not become active within 10s"),
    }

    world
        .engine_observers
        .insert(alias, EngineObserver { target, handle });
}

fn observer_target(world: &SessionWorld, alias: &str) -> String {
    world
        .engine_observers
        .get(alias)
        .unwrap_or_else(|| panic!("no engine observer aliased `{alias}`"))
        .target
        .clone()
}

#[then(
    regex = r#"^within (\d+) seconds the engine observer "([^"]+)" receives at least (\d+) deliver(?:y|ies)$"#
)]
async fn engine_receives_at_least(
    world: &mut SessionWorld,
    secs: u64,
    alias: String,
    expected: usize,
) {
    if world.engine.is_none() {
        return;
    }
    let function_id = observer_target(world, &alias);
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let got = received_by(&function_id);
        if got.len() >= expected {
            return;
        }
        if std::time::Instant::now() > deadline {
            panic!(
                "engine observer {alias} received {} deliveries within {secs}s, expected at least {expected}: {got:#?}",
                got.len()
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[then(
    regex = r#"^after (\d+) seconds? the engine observer "([^"]+)" has received exactly (\d+) deliver(?:y|ies)$"#
)]
async fn engine_receives_exactly(
    world: &mut SessionWorld,
    secs: u64,
    alias: String,
    expected: usize,
) {
    if world.engine.is_none() {
        return;
    }
    let function_id = observer_target(world, &alias);
    tokio::time::sleep(Duration::from_secs(secs)).await;
    let got = received_by(&function_id);
    assert_eq!(
        got.len(),
        expected,
        "engine observer {alias} received {} deliveries, expected exactly {expected}: {got:#?}",
        got.len()
    );
}

#[then(regex = r#"^some engine delivery to "([^"]+)" has "([^"]+)" = (.+)$"#)]
async fn some_engine_delivery_has(
    world: &mut SessionWorld,
    alias: String,
    path: String,
    raw: String,
) {
    if world.engine.is_none() {
        return;
    }
    let expected = parse_expected(&world.substitute(&raw));
    let function_id = observer_target(world, &alias);
    let got = received_by(&function_id);
    assert!(
        got.iter().any(|p| lookup_path(p, &path) == Some(&expected)),
        "no delivery to {alias} has `{path}` = {expected}: {got:#?}"
    );
}

#[then(regex = r#"^every engine delivery to "([^"]+)" has "([^"]+)" = (.+)$"#)]
async fn every_engine_delivery_has(
    world: &mut SessionWorld,
    alias: String,
    path: String,
    raw: String,
) {
    if world.engine.is_none() {
        return;
    }
    let expected = parse_expected(&world.substitute(&raw));
    let function_id = observer_target(world, &alias);
    let got = received_by(&function_id);
    assert!(!got.is_empty(), "no deliveries to {alias} at all");
    for (i, p) in got.iter().enumerate() {
        assert_eq!(
            lookup_path(p, &path),
            Some(&expected),
            "delivery {i} to {alias} field `{path}` mismatch: {p}"
        );
    }
}

// ---------------------------------------------------------------------------
// Event function registration: private, no args
// ---------------------------------------------------------------------------

/// `engine::functions::info` reports the registration options the engine
/// holds for `function`.
#[then(regex = r#"^the engine lists "([^"]+)" as private with no args_format$"#)]
async fn engine_lists_private_without_args(world: &mut SessionWorld, function: String) {
    let Some(iii) = world.engine.clone() else {
        return;
    };
    let info = iii
        .call(CallRequest {
            function_id: "engine::functions::info".to_string(),
            payload: json!({ "function_id": function }),
            action: None,
            timeout_ms: Some(10_000),
        })
        .await
        .unwrap_or_else(|e| panic!("engine::functions::info for {function} failed: {e}"));
    assert_eq!(info["function_id"], json!(function), "{info:#}");
    assert_eq!(
        info["private"],
        json!(true),
        "{function} must be private (only session-manager calls it): {info:#}"
    );
    assert!(
        info.get("args_format").is_none(),
        "{function} takes no args, so it declares no args_format: {info:#}"
    );
}

/// Call `function` from a connection that hosts none of session-manager's
/// functions, as another worker would.
#[when(regex = r#"^another engine connection calls "([^"]+)" with:$"#)]
async fn outsider_call(world: &mut SessionWorld, function: String, step: &Step) {
    if world.engine.is_none() {
        return;
    }
    let outsider = outsider()
        .await
        .expect("a second engine connection while the first one is connected");
    let raw = world.substitute(step.docstring.as_deref().unwrap_or("{}"));
    let payload: Value = serde_json::from_str(raw.trim())
        .unwrap_or_else(|e| panic!("payload docstring must be valid JSON: {e}"));
    match outsider
        .call(CallRequest {
            function_id: function,
            payload,
            action: None,
            timeout_ms: Some(10_000),
        })
        .await
    {
        Ok(v) => {
            world.last_response = Some(v);
            world.last_error = None;
        }
        Err(e) => {
            world.last_response = None;
            world.last_error = Some(e.to_string());
        }
    }
}

/// Observe `source` from the second connection, with no args, and wait
/// until the observer is active.
#[then(regex = r#"^another engine connection can observe "([^"]+)"$"#)]
async fn outsider_observes(world: &mut SessionWorld, source: String) {
    let Some(iii) = world.engine.clone() else {
        return;
    };
    let outsider = outsider()
        .await
        .expect("a second engine connection while the first one is connected");
    let target = register_recorder_function(&iii);
    let handle = outsider.observe(
        Source::function(source.as_str()).capture([Capture::Output]),
        target.as_str(),
    );
    match tokio::time::timeout(Duration::from_secs(10), handle.ready()).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => panic!("another connection's observer of {source} was refused: {e}"),
        Err(_) => panic!("another connection's observer of {source} stayed inactive for 10s"),
    }
    world.engine_observers.insert(
        format!("outsider:{source}"),
        EngineObserver { target, handle },
    );
}

/// Observe `source` passing `args`; the outcome (active, or the refusal)
/// is checked by the next step.
#[when(regex = r#"^an engine observer of "([^"]+)" passes the args:$"#)]
async fn engine_observer_with_args(world: &mut SessionWorld, source: String, step: &Step) {
    let Some(iii) = world.engine.clone() else {
        return;
    };
    let raw = world.substitute(step.docstring.as_deref().unwrap_or("{}"));
    let args: Value = serde_json::from_str(raw.trim())
        .unwrap_or_else(|e| panic!("args docstring must be valid JSON: {e}"));
    let target = register_recorder_function(&iii);
    let handle = iii.observe(
        Source::function(source.as_str())
            .args(args)
            .capture([Capture::Output]),
        target.as_str(),
    );
    match tokio::time::timeout(Duration::from_secs(10), handle.ready()).await {
        Ok(Ok(())) => {
            world.last_response = Some(json!({ "observer": handle.id() }));
            world.last_error = None;
        }
        Ok(Err(e)) => {
            world.last_response = None;
            world.last_error = Some(e.to_string());
        }
        Err(_) => panic!("the observer of {source} with args neither activated nor failed in 10s"),
    }
    world
        .engine_observers
        .insert(format!("args:{source}"), EngineObserver { target, handle });
}

#[then(regex = r#"^the observer is refused with code "([^"]+)"$"#)]
async fn observer_refused(world: &mut SessionWorld, code: String) {
    if world.engine.is_none() {
        return;
    }
    let err = world
        .last_error
        .as_ref()
        .unwrap_or_else(|| panic!("expected the observer to be refused with {code}, it is active"));
    assert!(
        err.contains(&code),
        "expected an observer refusal with `{code}`, got `{err}`"
    );
}

// ---------------------------------------------------------------------------
// Main-store JSONL readback (the in-process fs-mode registration's
// data_dir — see common::workers::Shared)
// ---------------------------------------------------------------------------

fn main_store_file(world: &SessionWorld, session_id: &str) -> std::path::PathBuf {
    let shared = crate::common::workers::shared().expect("engine registration ran");
    let session_id = world.substitute(session_id);
    shared.data_dir.join(format!(
        "{}.jsonl",
        session_manager::store::encode_session_id(&session_id)
    ))
}

/// All parsed records of one session file, in file (append) order.
fn main_store_records(world: &SessionWorld, session_id: &str) -> Vec<Value> {
    let path = main_store_file(world, session_id);
    let contents = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read main store file {}: {e}", path.display()));
    contents
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("malformed JSONL line: {e}")))
        .collect()
}

#[then(regex = r#"^the main store file for session "([^"]+)" exists$"#)]
async fn main_store_file_exists(world: &mut SessionWorld, session_id: String) {
    if world.engine.is_none() {
        return;
    }
    let path = main_store_file(world, &session_id);
    assert!(path.exists(), "expected {} to exist", path.display());
}

#[then(regex = r#"^the main store file for session "([^"]+)" does not exist$"#)]
async fn main_store_file_absent(world: &mut SessionWorld, session_id: String) {
    if world.engine.is_none() {
        return;
    }
    let path = main_store_file(world, &session_id);
    assert!(!path.exists(), "expected {} to be gone", path.display());
}

#[then(regex = r#"^the latest meta record for session "([^"]+)" has "([^"]+)" = (.+)$"#)]
async fn latest_meta_record(
    world: &mut SessionWorld,
    session_id: String,
    path: String,
    raw: String,
) {
    if world.engine.is_none() {
        return;
    }
    let expected = parse_expected(&world.substitute(&raw));
    let records = main_store_records(world, &session_id);
    let meta = records
        .iter()
        .rfind(|r| r["type"] == "meta" || r["type"] == "append")
        .unwrap_or_else(|| panic!("no meta record in session file: {records:#?}"));
    let actual = lookup_path(&meta["meta"], &path)
        .unwrap_or_else(|| panic!("meta record has no field `{path}`: {meta}"));
    assert_eq!(
        actual, &expected,
        "latest meta record field `{path}` mismatch"
    );
}

#[then(
    regex = r#"^the latest record for entry "([^"]+)" of session "([^"]+)" has "([^"]+)" = (.+)$"#
)]
async fn latest_entry_record(
    world: &mut SessionWorld,
    entry_id: String,
    session_id: String,
    path: String,
    raw: String,
) {
    if world.engine.is_none() {
        return;
    }
    let entry_id = world.substitute(&entry_id);
    let expected = parse_expected(&world.substitute(&raw));
    let records = main_store_records(world, &session_id);
    let entry = records
        .iter()
        .rfind(|r| {
            (r["type"] == "entry" || r["type"] == "append") && r["entry"]["id"] == entry_id.as_str()
        })
        .unwrap_or_else(|| panic!("no record for entry {entry_id}: {records:#?}"));
    let actual = lookup_path(&entry["entry"], &path)
        .unwrap_or_else(|| panic!("entry record has no field `{path}`: {entry}"));
    assert_eq!(
        actual, &expected,
        "latest record for entry {entry_id} field `{path}` mismatch"
    );
}

#[then(regex = r#"^the latest leaf record for session "([^"]+)" is "([^"]+)"$"#)]
async fn latest_leaf_record(world: &mut SessionWorld, session_id: String, expected: String) {
    if world.engine.is_none() {
        return;
    }
    let expected = world.substitute(&expected);
    let records = main_store_records(world, &session_id);
    let leaf = records
        .iter()
        .rfind(|r| r["type"] == "leaf" || r["type"] == "append")
        .unwrap_or_else(|| panic!("no leaf record in session file: {records:#?}"));
    let actual = if leaf["type"] == "append" {
        &leaf["entry"]["id"]
    } else {
        &leaf["entry_id"]
    };
    assert_eq!(actual, &Value::String(expected), "latest leaf mismatch");
}
