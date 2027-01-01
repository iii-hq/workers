//! End-to-end coverage against a running engine: `state::*` functions called
//! and `state::on-changed` observed through the REAL bus path
//! (`IIIClient::call` / `IIIClient::observe`), the same path every other
//! worker uses.
//!
//! It writes to the engine it runs on, so it runs only against the one
//! `III_ENGINE_WS_URL` names, never a default, and not on port 49134 unless
//! `III_E2E_ALLOW_DEFAULT_PORT=1` (see `common::engine`). A test that writes
//! configuration writes an entry of its own (`e2e-state-*`), never `state`,
//! and each test deletes the keys of its public scopes at the end.
//!
//! Connect-or-skip like every e2e suite (see `common::engine`). Every test
//! uses a DEDICATED connection (`engine::connect_fresh`), never the shared
//! one: `boot::start` registers fixed function ids (`state::set`,
//! `state::get`, ...) on every call, and the SDK panics if the same id is
//! registered twice on one client.

mod common;

use std::time::Duration;

use common::engine;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use iii_state::config::{EARLIER_EVENTS_KEY, StateConfig};
use iii_state::configuration;
use iii_state::functions::ConfigCell;
use iii_state::on_changed::ON_CHANGED_FN;
use serde_json::{Value, json};
use serial_test::serial;
use uuid::Uuid;

/// A fresh, uuid-suffixed scope/key namespace per test so reruns (and, within
/// a test, sibling scopes) never collide.
fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4())
}

/// Boot config for e2e: the shipped default store_method is file_based, so an
/// unpinned boot would write `./data/state` in the test cwd and leak state
/// across tests and runs. Every boot here pins in_memory.
fn in_memory_config() -> StateConfig {
    // Extend the default (keeping events_enabled etc.) rather than building
    // from bare JSON, which would drop the default knobs to None.
    StateConfig {
        adapter: Some(
            serde_json::from_value(json!({"name": "kv", "config": {"store_method": "in_memory"}}))
                .expect("valid in-memory adapter config"),
        ),
        ..StateConfig::default()
    }
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(5_000),
    })
    .await
}

/// Register `target` as a sink that forwards the event of every call it
/// receives: the envelope's `output`.
/// A configuration entry of the test's own. Never `state` (nor `default-state`):
/// that is the entry an engine's own State worker reads, and a compose adopts
/// a bare `state` entry as its `default-state`. The configuration worker has
/// no delete, so the entry stays in the engine the test ran on; under this
/// name nothing reads it.
fn own_config_entry(what: &str) -> String {
    unique(&format!("e2e-state-{what}"))
}

/// Deletes every key the test left in `scopes`, so the engine it ran on keeps
/// none of them (a scope with no keys is not listed). Best effort, at the end
/// of a test: a failure is said, not raised.
async fn forget(iii: &IIIClient, scopes: &[&str]) {
    for scope in scopes {
        loop {
            let page = match call(
                iii,
                "state::entries",
                json!({"scope": scope, "limit": 1000}),
            )
            .await
            {
                Ok(page) => page,
                Err(error) => {
                    eprintln!("[cleanup] could not list {scope}: {error}");
                    break;
                }
            };
            let keys: Vec<String> = page["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| entry["key"].as_str().map(str::to_string))
                .collect();
            if keys.is_empty() {
                break;
            }
            for key in keys {
                if let Err(error) =
                    call(iii, "state::delete", json!({"scope": scope, "key": key})).await
                {
                    eprintln!("[cleanup] could not delete {scope}/{key}: {error}");
                    return;
                }
            }
        }
    }
}

fn event_sink(iii: &IIIClient, target: &str) -> tokio::sync::mpsc::UnboundedReceiver<Value> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    iii.register_function(
        target,
        RegisterFunction::new_async(move |payload: Value| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(payload["output"].clone());
                Ok::<Value, Error>(json!({"ok": true}))
            }
        }),
    );
    rx
}

/// Observe `state::on-changed` with `filters`, capturing the event (its output)
/// for `target`, and wait until the observer is active: observing is
/// asynchronous (engine -> host -> ack), so a write before that would race.
async fn observe_changes(iii: &IIIClient, filters: Value, target: &str) -> ObserverHandle {
    let handle = iii.observe(
        Source::function(ON_CHANGED_FN)
            .filters(filters)
            .capture([Capture::Output]),
        target,
    );
    tokio::time::timeout(Duration::from_secs(5), handle.ready())
        .await
        .expect("observer never became active")
        .expect("observing state::on-changed");
    handle
}

/// Poll the live config cell until `max_value_bytes` matches `expected`.
async fn wait_for_max_value_bytes(config: &ConfigCell, expected: Option<usize>) {
    for _ in 0..40 {
        if config.read().await.max_value_bytes == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("max_value_bytes reload never propagated to the config cell");
}

/// Poll the live config cell until `events_enabled` matches `expected`.
async fn wait_for_events_enabled(config: &ConfigCell, expected: Option<bool>) {
    for _ in 0..40 {
        if config.read().await.events_enabled == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("events_enabled reload never propagated to the config cell");
}

#[tokio::test]
#[serial]
async fn set_then_get_roundtrip_with_old_value_parity() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let scope = unique("roundtrip");
    let key = "k";

    let first = call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": key, "value": {"name": "Alice"}}),
    )
    .await
    .expect("first set");
    assert_eq!(first["old_value"], Value::Null);
    assert_eq!(first["new_value"], json!({"name": "Alice"}));

    let second = call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": key, "value": 2}),
    )
    .await
    .expect("second set");
    assert_eq!(second["old_value"], json!({"name": "Alice"}));
    assert_eq!(second["new_value"], json!(2));

    let got = call(&iii, "state::get", json!({"scope": scope, "key": key}))
        .await
        .expect("get");
    assert_eq!(got, json!(2));

    let missing = call(
        &iii,
        "state::get",
        json!({"scope": scope, "key": "missing"}),
    )
    .await
    .expect("get missing");
    assert_eq!(missing, Value::Null);

    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn set_accepts_data_alias() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let scope = unique("alias");
    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "k", "data": "hello"}),
    )
    .await
    .expect("set via data alias");

    let got = call(&iii, "state::get", json!({"scope": scope, "key": "k"}))
        .await
        .expect("get");
    assert_eq!(got, json!("hello"));

    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn delete_returns_old_value_and_missing_is_null() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let scope = unique("delete");
    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "k", "value": {"n": 1}}),
    )
    .await
    .expect("set");

    let deleted = call(&iii, "state::delete", json!({"scope": scope, "key": "k"}))
        .await
        .expect("delete");
    assert_eq!(deleted, json!({"n": 1}));

    let got = call(&iii, "state::get", json!({"scope": scope, "key": "k"}))
        .await
        .expect("get after delete");
    assert_eq!(got, Value::Null);

    let deleted_again = call(&iii, "state::delete", json!({"scope": scope, "key": "k"}))
        .await
        .expect("delete of missing key must not error");
    assert_eq!(deleted_again, Value::Null);

    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn update_applies_ops_and_reports_errors() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let scope = unique("update");

    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "k", "value": {"count": 0}}),
    )
    .await
    .expect("set");

    let updated = call(
        &iii,
        "state::update",
        json!({"scope": scope, "key": "k", "ops": [{"type": "increment", "path": "count", "by": 2}]}),
    )
    .await
    .expect("update increment");
    assert_eq!(updated["new_value"]["count"], 2);
    assert!(
        updated.get("errors").is_none(),
        "no errors expected: {updated:?}"
    );

    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "bad", "value": {"count": "not-a-number"}}),
    )
    .await
    .expect("seed bad value");

    let failed = call(
        &iii,
        "state::update",
        json!({"scope": scope, "key": "bad", "ops": [{"type": "increment", "path": "count", "by": 1}]}),
    )
    .await
    .expect("update on a non-numeric path still succeeds the call, with errors[]");
    let errors = failed["errors"].as_array().expect("errors array present");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["code"], "increment.not_number");
    // The failed op leaves the value untouched.
    assert_eq!(failed["new_value"]["count"], "not-a-number");

    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn list_and_list_groups() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let main_scope = unique("list-main");
    for k in ["a", "b", "c"] {
        call(
            &iii,
            "state::set",
            json!({"scope": main_scope, "key": k, "value": k}),
        )
        .await
        .expect("set for list");
    }
    let listed = call(&iii, "state::list", json!({"scope": main_scope}))
        .await
        .expect("list");
    assert_eq!(listed.as_array().expect("array").len(), 3);

    let alpha = unique("alpha");
    let beta = unique("beta");
    let gamma = unique("gamma");
    // Two writes into `alpha` — list_groups must still dedup it to one entry.
    call(
        &iii,
        "state::set",
        json!({"scope": alpha, "key": "k1", "value": 1}),
    )
    .await
    .expect("set alpha 1");
    call(
        &iii,
        "state::set",
        json!({"scope": alpha, "key": "k2", "value": 2}),
    )
    .await
    .expect("set alpha 2");
    call(
        &iii,
        "state::set",
        json!({"scope": beta, "key": "k1", "value": 1}),
    )
    .await
    .expect("set beta");
    call(
        &iii,
        "state::set",
        json!({"scope": gamma, "key": "k1", "value": 1}),
    )
    .await
    .expect("set gamma");

    let groups_val = call(&iii, "state::list_groups", json!({}))
        .await
        .expect("list_groups");
    let mut groups: Vec<String> = groups_val["groups"]
        .as_array()
        .expect("groups array")
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let mut expected = vec![
        main_scope.clone(),
        alpha.clone(),
        beta.clone(),
        gamma.clone(),
    ];
    expected.sort();
    groups.sort();
    assert_eq!(groups, expected, "expected sorted, deduped groups");

    forget(&iii, &[&main_scope, &alpha, &beta, &gamma]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn entries_page_a_scope_and_scopes_count_it() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let scope = unique("entries");
    let other = unique("other");
    for (scope, key, value) in [
        (&scope, "order/2", json!({"total": 2})),
        (&scope, "order/1", json!({"total": 1})),
        (&scope, "note", Value::Null),
        (&other, "only", json!(true)),
    ] {
        call(
            &iii,
            "state::set",
            json!({"scope": scope, "key": key, "value": value}),
        )
        .await
        .expect("seed");
    }

    // The place of the read is this moment's: every page says one.
    let timeless = |mut page: Value| {
        let order = page.as_object_mut().and_then(|page| page.remove("order"));
        assert!(order.is_some_and(|order| order.is_u64()), "{page}");
        page
    };
    let first = call(&iii, "state::entries", json!({"scope": scope, "limit": 2}))
        .await
        .map(timeless)
        .expect("first page");
    assert_eq!(
        first,
        json!({
            "entries": [
                {"key": "note", "value": null},
                {"key": "order/1", "value": {"total": 1}},
            ],
            "next_cursor": "order/1",
            "total": 3,
        })
    );
    let last = call(
        &iii,
        "state::entries",
        json!({"scope": scope, "limit": 2, "cursor": first["next_cursor"]}),
    )
    .await
    .map(timeless)
    .expect("last page");
    assert_eq!(
        last,
        json!({"entries": [{"key": "order/2", "value": {"total": 2}}], "total": 3})
    );
    let newest = call(
        &iii,
        "state::entries",
        json!({"scope": scope, "limit": 2, "reverse": true}),
    )
    .await
    .map(timeless)
    .expect("the greatest keys first");
    assert_eq!(
        newest,
        json!({
            "entries": [
                {"key": "order/2", "value": {"total": 2}},
                {"key": "order/1", "value": {"total": 1}},
            ],
            "next_cursor": "order/1",
            "total": 3,
        })
    );
    let oldest = call(
        &iii,
        "state::entries",
        json!({"scope": scope, "reverse": true, "cursor": newest["next_cursor"]}),
    )
    .await
    .map(timeless)
    .expect("the page below");
    assert_eq!(
        oldest,
        json!({"entries": [{"key": "note", "value": null}], "total": 3})
    );
    let by_prefix = call(
        &iii,
        "state::entries",
        json!({"scope": scope, "prefix": "order/", "limit": 0}),
    )
    .await
    .expect("a page has at least one entry");
    assert_eq!(by_prefix["entries"].as_array().unwrap().len(), 1);
    assert_eq!(by_prefix["total"], 2);

    let named = call(
        &iii,
        "state::entries",
        json!({"scope": scope, "keys": ["order/2", "gone", "note"], "prefix": "x", "limit": 1}),
    )
    .await
    .map(timeless)
    .expect("keys by name");
    assert_eq!(
        named,
        json!({
            "entries": [{"key": "note", "value": null}, {"key": "order/2", "value": {"total": 2}}],
            "total": 3,
        })
    );
    let many: Vec<String> = (0..501).map(|n| n.to_string()).collect();
    let err = call(
        &iii,
        "state::entries",
        json!({"scope": scope, "keys": many}),
    )
    .await
    .expect_err("more keys than a page holds")
    .to_string();
    assert!(err.contains("INVALID_KEYS"), "{err}");

    let scopes = call(&iii, "state::scopes", json!({}))
        .await
        .expect("scopes");
    assert_eq!(
        scopes,
        json!({"scopes": [{"name": scope, "keys": 3}, {"name": other, "keys": 1}]}),
        "sorted by name"
    );
    let options = call(&iii, "state::scope-options", json!({}))
        .await
        .expect("scope options");
    assert_eq!(
        options,
        json!({"options": [
            {"value": scope, "label": scope, "detail": "3 keys"},
            {"value": other, "label": other, "detail": "1 key"},
        ]}),
        "the most keys first"
    );
    let ledger = iii_state::functions::CLAIMS_SCOPE;
    expect_reserved(&iii, "state::entries", json!({"scope": ledger})).await;

    forget(&iii, &[&scope, &other]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn observers_receive_each_change_event() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let scope = unique("events");
    let key = "k";

    let mut rx = event_sink(&iii, "e2e::on_state");
    let observer = observe_changes(
        &iii,
        json!({"input.scope": {"$eq": scope}}),
        "e2e::on_state",
    )
    .await;

    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": key, "value": null}),
    )
    .await
    .expect("first set");
    call(
        &iii,
        "state::compare-and-set",
        json!({"scope": scope, "key": key, "value": {"name": "Bob"}}),
    )
    .await
    .expect("compare-and-set over stored null");
    call(&iii, "state::delete", json!({"scope": scope, "key": key}))
        .await
        .expect("delete");

    // Written from inside a function: the event names it as the writer.
    let name = unique("e2e-writer");
    let Some(writer) = engine::connect_fresh_named(&name).await else {
        return;
    };
    let write_id = format!("{name}::write");
    writer.register_function(
        &write_id,
        RegisterFunction::new_async({
            let client = writer.clone();
            move |payload: Value| {
                let client = client.clone();
                async move { call(&client, "state::set", payload).await }
            }
        }),
    );
    // Called on its own connection, which registered it first.
    call(
        &writer,
        &write_id,
        json!({"scope": scope, "key": "nested", "value": 1}),
    )
    .await
    .expect("write from a function");
    writer.shutdown_async().await;

    let mut by_type = std::collections::HashMap::new();
    let mut nested = None;
    for _ in 0..4 {
        let payload = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("event delivery timed out")
            .expect("channel closed");
        if payload["key"] == "nested" {
            nested = Some(payload);
            continue;
        }
        let event_type = payload["event_type"].as_str().unwrap().to_string();
        by_type.insert(event_type, payload);
    }
    assert_eq!(
        nested.expect("the function's write")["writer"],
        json!({"function_id": write_id, "worker_name": name})
    );

    let created = &by_type["state:created"];
    assert_eq!(created["type"], "state");
    assert_eq!(created["scope"], scope);
    assert_eq!(created["key"], key);
    assert_eq!(created["old_value"], Value::Null);
    assert_eq!(created["new_value"], Value::Null);
    // This test writes from no function: only its worker has a name.
    assert!(created["writer"]["worker_name"].is_string(), "{created}");
    assert_eq!(created["writer"].get("function_id"), None);

    let updated = &by_type["state:updated"];
    assert_eq!(updated["old_value"], Value::Null);
    assert_eq!(updated["new_value"], json!({"name": "Bob"}));

    let deleted = &by_type["state:deleted"];
    assert_eq!(deleted["old_value"], json!({"name": "Bob"}));
    assert_eq!(deleted["new_value"], Value::Null);

    // `state::on-changed` is private: another worker cannot forge a change.
    if let Some(other) = engine::connect_fresh().await {
        let err = call(
            &other,
            ON_CHANGED_FN,
            json!({"type": "state", "event_type": "state:created", "scope": scope,
                   "key": "forged", "old_value": null, "new_value": 1}),
        )
        .await
        .expect_err("a call from another worker must be refused")
        .to_string();
        assert!(err.contains("FORBIDDEN"), "{err}");
        other.shutdown_async().await;
    }
    let forged = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await;
    assert!(forged.is_err(), "a refused call reaches no observer");

    observer.dispose().await.expect("dispose observer");
    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

/// Writes awaited one after the other are delivered in any order: `order` is
/// what tells which came last, on every adapter.
#[tokio::test]
#[serial]
async fn the_order_of_an_event_tells_which_write_came_last() {
    let redis = match common::redis::connect().await {
        Some(_) => vec![json!({
            "name": "redis", "config": {"redis_url": common::redis::redis_url()}
        })],
        None => vec![],
    };
    let kv = json!({"name": "kv", "config": {"store_method": "in_memory"}});
    for adapter in std::iter::once(kv).chain(redis) {
        let Some(iii) = engine::connect_fresh().await else {
            return;
        };
        let config = StateConfig {
            adapter: Some(serde_json::from_value(adapter.clone()).expect("adapter config")),
            ..StateConfig::default()
        };
        let boot = iii_state::boot::start(iii.clone(), config)
            .await
            .expect("state worker should boot");
        let scope = unique("order");
        let mut rx = event_sink(&iii, "e2e::on_order");
        let observer = observe_changes(
            &iii,
            json!({"input.scope": {"$eq": scope}}),
            "e2e::on_order",
        )
        .await;

        // Every way to write, each awaited before the next, over two keys.
        let key = |n: usize| format!("k{}", n % 2);
        let mut wrote = Vec::new();
        for n in 0..60 {
            let (function, payload) = match n % 10 {
                // The key is there by now, also after its deletion.
                8 | 9 => ("state::delete", json!({})),
                3 | 6 => (
                    "state::update",
                    json!({"ops": [{"type": "set", "path": "", "value": n}]}),
                ),
                4 | 5 => (
                    "state::compare-and-set",
                    json!({"value": n, "expected": wrote[n - 2]}),
                ),
                _ => ("state::set", json!({"value": n})),
            };
            let mut payload = payload;
            payload["scope"] = json!(scope);
            payload["key"] = json!(key(n));
            let answer = call(&iii, function, payload).await.expect(function);
            if function == "state::compare-and-set" {
                assert_eq!(answer["swapped"], true, "{n}: {answer}");
            }
            wrote.push(if n % 10 > 7 { Value::Null } else { json!(n) });
        }
        // A read after them has them all, and says up to where.
        let read = call(&iii, "state::entries", json!({"scope": scope}))
            .await
            .expect("entries");

        let mut heard = Vec::new();
        for _ in 0..wrote.len() {
            let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("event delivery timed out")
                .expect("channel closed");
            heard.push(event);
        }
        let place = |event: &Value| {
            event["order"]
                .as_u64()
                .unwrap_or_else(|| panic!("no order on {}: {event}", adapter["name"]))
        };
        heard.sort_by_key(place);
        let values: Vec<Value> = heard.iter().map(|e| e["new_value"].clone()).collect();
        assert_eq!(values, wrote, "{}", adapter["name"]);
        let places: Vec<u64> = heard.iter().map(place).collect();
        assert!(places.windows(2).all(|two| two[0] < two[1]), "{places:?}");
        // Microseconds since the epoch, which JavaScript holds exactly.
        assert!(places[0] > 1_767_225_600_000_000 && places[59] < (1 << 53) - 1);
        assert!(read["order"].as_u64().expect("the read's order") >= places[59]);

        // What each change begins from is where the one before it ended.
        for n in 2..heard.len() {
            assert_eq!(heard[n]["old_value"], wrote[n - 2], "{n}: {}", heard[n]);
        }

        observer.dispose().await.expect("dispose observer");
        forget(&iii, &[&scope]).await;
        boot.shutdown().await;
        iii.shutdown_async().await;
    }
}

#[tokio::test]
#[serial]
async fn filters_select_events_by_key_and_event_type() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let scope = unique("filters");

    let mut status_rx = event_sink(&iii, "e2e::on_status");
    let mut deleted_rx = event_sink(&iii, "e2e::on_deleted");
    let by_key = observe_changes(
        &iii,
        json!({"input.scope": {"$eq": scope}, "input.key": {"$eq": "status"}}),
        "e2e::on_status",
    )
    .await;
    let by_type = observe_changes(
        &iii,
        json!({"input.scope": {"$eq": scope}, "input.event_type": {"$eq": "state:deleted"}}),
        "e2e::on_deleted",
    )
    .await;

    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "status", "value": "pending"}),
    )
    .await
    .expect("set status");
    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "other", "value": 1}),
    )
    .await
    .expect("set other");
    call(
        &iii,
        "state::delete",
        json!({"scope": scope, "key": "other"}),
    )
    .await
    .expect("delete other");

    let status = tokio::time::timeout(Duration::from_secs(3), status_rx.recv())
        .await
        .expect("status event timed out")
        .expect("channel closed");
    assert_eq!(status["key"], "status");
    assert_eq!(status["event_type"], "state:created");

    let deleted = tokio::time::timeout(Duration::from_secs(3), deleted_rx.recv())
        .await
        .expect("deleted event timed out")
        .expect("channel closed");
    assert_eq!(deleted["key"], "other");
    assert_eq!(deleted["old_value"], json!(1));

    // Nothing else matched either observer.
    let extra_status = tokio::time::timeout(Duration::from_millis(300), status_rx.recv()).await;
    assert!(extra_status.is_err(), "only key `status` reaches by_key");
    let extra_deleted = tokio::time::timeout(Duration::from_millis(100), deleted_rx.recv()).await;
    assert!(extra_deleted.is_err(), "only deletes reach by_type");

    by_key.dispose().await.expect("dispose observer");
    by_type.dispose().await.expect("dispose observer");
    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

/// The rows of `state::watchers` whose target is this test's, as
/// `(target without the prefix, exact)`: the engine may hold observers of
/// others, which an unfiltered one makes everybody's.
async fn watchers_of(iii: &IIIClient, prefix: &str, payload: Value) -> Vec<(String, bool)> {
    let answer = call(iii, "state::watchers", payload)
        .await
        .expect("state::watchers");
    let rows = answer["watchers"].as_array().expect("watchers array");
    assert_eq!(answer["total"], rows.len(), "{answer}");
    rows.iter()
        .filter_map(|row| {
            let target = row["target"].as_str()?.strip_prefix(prefix)?;
            Some((target.to_string(), row["exact"].as_bool()?))
        })
        .collect()
}

#[tokio::test]
#[serial]
async fn watchers_tell_who_a_write_reaches() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");
    // Somebody else's worker, whose functions observe the store.
    let shop = unique("e2e-shop");
    let Some(other) = engine::connect_fresh_named(&shop).await else {
        return;
    };
    let scope = unique("orders");
    let prefix = format!("{shop}::");
    let here = json!({"$eq": scope});

    let mut sinks = Vec::new();
    let mut observers = Vec::new();
    for (name, filters) in [
        ("every", json!({"input.scope": here})),
        (
            "key",
            json!({"input.scope": here, "input.key": {"$eq": "4821"}}),
        ),
        (
            "paid",
            json!({"input.scope": here, "input.new_value.status": {"$eq": "paid"}}),
        ),
        (
            "deleted",
            json!({"input.scope": here, "input.event_type": {"$eq": "state:deleted"}}),
        ),
        (
            "elsewhere",
            json!({"input.scope": {"$eq": format!("{scope}-not")}}),
        ),
    ] {
        let target = format!("{prefix}{name}");
        sinks.push((name, event_sink(&other, &target)));
        observers.push((name, observe_changes(&other, filters, &target).await));
    }
    // Functions that observe not the changes but a function that writes.
    for (name, function, filters) in [
        ("set", "state::set", json!({"input.scope": here})),
        ("update", "state::update", json!({})),
        (
            "delete",
            "state::delete",
            json!({"input.scope": here, "input.key": {"$eq": "9"}}),
        ),
        (
            "swap",
            "state::compare-and-set",
            json!({"input.scope": here, "output.swapped": {"$eq": true}}),
        ),
    ] {
        let target = format!("{prefix}{name}");
        sinks.push((name, event_sink(&other, &target)));
        let handle = other.observe(Source::function(function).filters(filters), &target);
        tokio::time::timeout(Duration::from_secs(5), handle.ready())
            .await
            .expect("observer never became active")
            .expect(function);
        observers.push((name, handle));
    }
    // A terminal running `iii observe`.
    let terminal = format!("cli::observe::{shop}");
    let _terminal_rx = event_sink(&other, &terminal);
    let _terminal = observe_changes(&other, json!({"input.scope": here}), &terminal).await;
    // An open page of the ADE, and an agent.
    let screen = format!("iii::state-ui::events::{shop}");
    let _screen_rx = event_sink(&other, &screen);
    let _screen = observe_changes(&other, json!({"input.scope": here}), &screen).await;
    let agent = "harness::observer::deliver";
    let _agent_rx = event_sink(&other, agent);
    let _agent = observe_changes(&other, json!({"input.scope": here}), agent).await;

    let answer = call(
        &iii,
        "state::watchers",
        json!({"scope": scope, "key": "4821"}),
    )
    .await
    .expect("state::watchers");
    let row = |target: &str| {
        answer["watchers"]
            .as_array()
            .expect("watchers array")
            .iter()
            .find(|row| row["target"] == target)
            .cloned()
    };
    assert_eq!(
        row(&format!("{prefix}key")),
        Some(json!({"target": format!("{prefix}key"), "worker": shop, "exact": true}))
    );
    assert_eq!(
        row(agent),
        Some(json!({
            "target": agent, "worker": shop, "label": "An agent in a chat", "exact": false,
        }))
    );
    assert_eq!(row(&screen), None, "an open screen reacts to nothing");
    assert_eq!(row(&terminal), None, "nor does a terminal");

    let rows = |rows: &[(&str, bool)]| -> Vec<(String, bool)> {
        rows.iter()
            .map(|(name, exact)| (name.to_string(), *exact))
            .collect()
    };
    let ask = |key: &str| json!({"scope": scope, "key": key});
    assert_eq!(
        watchers_of(&iii, &prefix, ask("4821")).await,
        rows(&[
            ("every", true),
            ("key", true),
            ("deleted", false),
            ("paid", false),
            ("set", false),
            ("swap", false),
            ("update", false),
        ]),
    );
    assert_eq!(
        watchers_of(&iii, &prefix, ask("9")).await,
        rows(&[
            ("every", true),
            ("delete", false),
            ("deleted", false),
            ("paid", false),
            ("set", false),
            ("swap", false),
            ("update", false),
        ]),
    );
    assert_eq!(
        watchers_of(&iii, &prefix, json!({"scope": scope})).await,
        rows(&[
            ("every", true),
            ("delete", false),
            ("deleted", false),
            ("key", false),
            ("paid", false),
            ("set", false),
            ("swap", false),
            ("update", false),
        ]),
        "without a key, the one of a single key only may react"
    );

    // What was said is what iii delivers.
    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "4821", "value": {"status": "paid"}}),
    )
    .await
    .expect("set");
    for (name, rx) in &mut sinks {
        let delivered = tokio::time::timeout(Duration::from_millis(500), rx.recv())
            .await
            .is_ok();
        let reached = ["every", "key", "paid", "set"].contains(name);
        assert_eq!(delivered, reached, "{name}");
    }

    // Disposed, it listens no more; and neither does a worker that left.
    let (_, every) = observers.remove(0);
    every.dispose().await.expect("dispose");
    assert_eq!(
        watchers_of(&iii, &prefix, ask("4821")).await,
        rows(&[
            ("key", true),
            ("deleted", false),
            ("paid", false),
            ("set", false),
            ("swap", false),
            ("update", false),
        ]),
    );
    other.shutdown_async().await;
    let mut left = Vec::new();
    for _ in 0..40 {
        left = watchers_of(&iii, &prefix, ask("4821")).await;
        if left.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(left, rows(&[]), "a worker that left reacts to nothing");

    let ledger = iii_state::functions::CLAIMS_SCOPE;
    expect_reserved(&iii, "state::watchers", json!({"scope": ledger})).await;

    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn max_value_bytes_rejects_oversized_set() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    // Its own entry, which the worker under test reads and reloads.
    let entry = own_config_entry("limits");
    configuration::register_config_as(&iii, &entry, None)
        .await
        .expect("register state configuration schema");
    let config_observer = configuration::observe_config_changes_of(
        &iii,
        boot.ctx.clone(),
        boot.apply_lock.clone(),
        &entry,
    );
    tokio::time::timeout(Duration::from_secs(5), config_observer.ready())
        .await
        .expect("configuration observer never became active")
        .expect("observing configuration::on-updated");

    let scope = unique("config");

    // A listener wired up before any config changes, so the events-disabled
    // assertion later actually proves something (rather than being
    // vacuously true because nothing was listening).
    let mut rx = event_sink(&iii, "e2e::on_state_cfg");
    let observer = observe_changes(
        &iii,
        json!({"input.scope": {"$eq": scope}}),
        "e2e::on_state_cfg",
    )
    .await;

    // Flip `max_value_bytes` to 10 via the bus and wait for the reload to
    // land on the live config cell.
    call(
        &iii,
        "configuration::set",
        json!({"id": entry, "value": {"max_value_bytes": 10}}),
    )
    .await
    .expect("configuration::set max_value_bytes");
    wait_for_max_value_bytes(&boot.config, Some(10)).await;

    // Oversized value (well over 10 serialized bytes) is rejected.
    let oversized = call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "big", "value": {"payload": "abcdefghijklmnopqrstuvwxyz"}}),
    )
    .await;
    let err = oversized
        .expect_err("oversized value must be rejected")
        .to_string();
    assert!(
        err.contains("VALUE_TOO_LARGE"),
        "unexpected error message: {err}"
    );

    // A small value still fits and gets written.
    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "small", "value": 5}),
    )
    .await
    .expect("small value should still be written");

    // Drain the events produced by the sets above before asserting silence
    // under the disabled gate.
    while tokio::time::timeout(Duration::from_millis(50), rx.recv())
        .await
        .is_ok()
    {}

    // Disable the change events entirely via the bus; the running worker
    // must apply it live (no restart).
    call(
        &iii,
        "configuration::set",
        json!({"id": entry, "value": {"events_enabled": false}}),
    )
    .await
    .expect("configuration::set events_enabled=false");
    wait_for_events_enabled(&boot.config, Some(false)).await;
    let watchers = call(&iii, "state::watchers", json!({"scope": scope}))
        .await
        .expect("watchers while events are disabled");
    assert_eq!(
        watchers,
        json!({"watchers": [], "total": 0}),
        "a change that is never told reaches nobody"
    );

    call(
        &iii,
        "state::set",
        json!({"scope": scope, "key": "silent", "value": 1}),
    )
    .await
    .expect("set while events are disabled");
    let silence = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await;
    assert!(
        silence.is_err(),
        "no event should be emitted while events_enabled=false"
    );

    // Back to the defaults, applied live too; the entry stays (there is no
    // delete), holding what a fresh one would.
    call(
        &iii,
        "configuration::set",
        json!({"id": entry, "value": in_memory_config().to_json()}),
    )
    .await
    .expect("restore default configuration");
    wait_for_events_enabled(&boot.config, Some(true)).await;
    wait_for_max_value_bytes(&boot.config, None).await;

    observer.dispose().await.expect("dispose observer");
    config_observer
        .dispose()
        .await
        .expect("dispose configuration observer");
    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

/// An entry an earlier release left in the configuration worker: its own
/// schema, and the events knob under [`EARLIER_EVENTS_KEY`].
async fn store_earlier_release_entry(iii: &IIIClient, id: &str, value: Value) {
    call(
        iii,
        "configuration::ensure",
        json!({
            "id": id,
            "name": "State",
            "description": "the entry as an earlier state release registered it",
            "schema": {"type": "object"},
            "initial_value": value,
        }),
    )
    .await
    .expect("configuration::ensure the earlier entry");
}

#[tokio::test]
#[serial]
async fn an_entry_stored_by_an_earlier_release_loads_through_the_configuration_worker() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };

    // The knob under its earlier name only: it becomes `events_enabled`.
    let id = own_config_entry("upgrade");
    store_earlier_release_entry(
        &iii,
        &id,
        json!({ EARLIER_EVENTS_KEY: false, "max_value_bytes": 64 }),
    )
    .await;
    configuration::register_config_as(&iii, &id, None)
        .await
        .expect("registering over the earlier entry");
    let loaded = configuration::fetch_config_from(&iii, &id)
        .await
        .expect("the earlier entry loads through configuration::get");
    assert_eq!(loaded.events_enabled, Some(false));
    assert_eq!(loaded.max_value_bytes, Some(64));
    let stored = call(&iii, "configuration::get", json!({"id": id, "raw": true}))
        .await
        .expect("raw configuration::get");
    assert_eq!(
        stored["value"],
        json!({"events_enabled": false, "max_value_bytes": 64}),
        "the stored entry is rewritten to the published schema"
    );
    let schema = call(&iii, "configuration::schema", json!({"id": id}))
        .await
        .expect("configuration::schema");
    assert_eq!(
        schema["schema"]["additionalProperties"],
        json!(false),
        "the published schema stays closed: {schema}"
    );

    // Both names: `events_enabled` wins and the earlier key goes.
    let both = own_config_entry("upgrade-both");
    store_earlier_release_entry(
        &iii,
        &both,
        json!({ EARLIER_EVENTS_KEY: true, "events_enabled": false }),
    )
    .await;
    configuration::register_config_as(&iii, &both, None)
        .await
        .expect("registering over an entry naming both knobs");
    let loaded = configuration::fetch_config_from(&iii, &both)
        .await
        .expect("an entry naming both knobs loads");
    assert_eq!(loaded.events_enabled, Some(false));

    // A current entry stays as stored.
    let current = own_config_entry("current");
    store_earlier_release_entry(&iii, &current, json!({"events_enabled": false})).await;
    configuration::register_config_as(&iii, &current, None)
        .await
        .expect("registering over a current entry");
    let stored = call(
        &iii,
        "configuration::get",
        json!({"id": current, "raw": true}),
    )
    .await
    .expect("raw configuration::get");
    assert_eq!(stored["value"], json!({"events_enabled": false}));

    iii.shutdown_async().await;
}

/// The `## Functions` section of the worker's README.
fn readme_functions_section() -> &'static str {
    const README: &str = include_str!("../README.md");
    let start = README
        .find("\n## Functions\n")
        .expect("the README has a Functions section");
    let rest = &README[start + 1..];
    let end = rest[3..].find("\n## ").map_or(rest.len(), |at| at + 3);
    &rest[..end]
}

#[tokio::test]
#[serial]
async fn the_readme_lists_every_function_the_worker_registers() {
    // A named connection: the engine lists each function with the name of
    // the worker hosting it, and a claim is granted to that name only.
    let name = unique("e2e-readme");
    let Some(iii) = engine::connect_fresh_named(&name).await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");
    let config_observer = configuration::observe_config_changes_of(
        &iii,
        boot.ctx.clone(),
        boot.apply_lock.clone(),
        &own_config_entry("readme"),
    );
    // A claim registers the namespace's accessors.
    call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": name, "scopes": [unique("readme-private")]}),
    )
    .await
    .expect("claim a namespace");

    let section = readme_functions_section();
    let accessor_prefix = format!("{name}::");
    let mut registered = Vec::new();
    for _ in 0..40 {
        // Internal functions (`metadata.internal`) are listed on request.
        let listed = call(
            &iii,
            "engine::functions::list",
            json!({"worker": name, "include_internal": true}),
        )
        .await
        .expect("engine::functions::list");
        registered = listed["functions"]
            .as_array()
            .expect("functions array")
            .iter()
            .filter(|function| function["worker_name"] == json!(name))
            .filter_map(|function| function["function_id"].as_str())
            .map(str::to_string)
            .collect::<Vec<_>>();
        if registered.iter().any(|id| id.starts_with(&accessor_prefix)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Shut down before asserting: a failed assertion would leave this
    // connection hosting state::* for every later test.
    config_observer
        .dispose()
        .await
        .expect("dispose configuration observer");
    boot.shutdown().await;
    iii.shutdown_async().await;

    for expected in [
        "state::set",
        "state::ui-content",
        "state::compare-and-set",
        "state::barrier",
        "state::claim-namespace",
        "state::on-config-change",
    ] {
        assert!(
            registered.iter().any(|id| id == expected),
            "{expected} is registered: {registered:?}"
        );
    }
    // Boot also restores the accessors of namespaces claimed earlier in this
    // process: every `<prefix>::state::*` is one README row.
    let missing: Vec<String> = registered
        .iter()
        .map(|id| match id.split_once("::state::") {
            Some((_, accessor)) => format!("`<prefix>::state::{accessor}`"),
            None => format!("`{id}`"),
        })
        .filter(|listed| !section.contains(listed.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "the README Functions table leaves out {missing:?}"
    );
}

/// Assert a public `state::*` call is locked out of a reserved scope.
async fn expect_reserved(iii: &iii_sdk::IIIClient, function_id: &str, payload: Value) {
    let err = call(iii, function_id, payload)
        .await
        .expect_err(&format!("{function_id} must reject the reserved scope"))
        .to_string();
    assert!(err.contains("RESERVED_SCOPE"), "{function_id}: {err}");
}

#[tokio::test]
#[serial]
async fn claim_namespace_lifecycle() {
    // The claim is authorized by worker identity, so this test's connection
    // carries an explicit name — the only namespace it may claim.
    let name = unique("e2e-claimant");
    let Some(iii) = engine::connect_fresh_named(&name).await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let private_scope = unique("private");

    // Malformed claims are rejected before any identity work.
    let err = call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": "bad prefix!", "scopes": [private_scope]}),
    )
    .await
    .expect_err("a prefix must be a function-id segment")
    .to_string();
    assert!(err.contains("INVALID_PREFIX"), "{err}");
    let err = call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": name, "scopes": [""]}),
    )
    .await
    .expect_err("empty scopes are meaningless")
    .to_string();
    assert!(err.contains("INVALID_SCOPE"), "{err}");

    // A namespace that is not the caller's own name is forbidden, and the
    // error names the identity the engine actually saw.
    let err = call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": "someone-else", "scopes": [private_scope]}),
    )
    .await
    .expect_err("claiming a foreign namespace must fail")
    .to_string();
    assert!(err.contains("FORBIDDEN") && err.contains(&name), "{err}");

    // State-worker bookkeeping scopes cannot be claimed by anyone.
    let err = call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": name, "scopes": [iii_state::functions::CLAIMS_SCOPE]}),
    )
    .await
    .expect_err("the claims ledger itself must be unclaimable")
    .to_string();
    assert!(err.contains("RESERVED_SCOPE"), "{err}");

    // The real claim: reserves the scope and registers the accessors.
    let claimed = call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": name, "scopes": [private_scope]}),
    )
    .await
    .expect("claiming your own namespace");
    assert_eq!(claimed["claimed"], json!(true));
    let get_id = format!("{name}::state::get");
    let list_id = format!("{name}::state::list");
    let cas_id = format!("{name}::state::compare-and-set");
    let functions: Vec<&str> = claimed["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(functions, vec![&get_id, &list_id, &cas_id]);

    // An observer of the private scope: private writes must NEVER reach
    // `state::on-changed` (asserted at the end).
    let mut rx = event_sink(&iii, "e2e::on_private");
    let observer = observe_changes(
        &iii,
        json!({"input.scope": {"$eq": private_scope}}),
        "e2e::on_private",
    )
    .await;

    // Every public verb is locked out of the claimed scope.
    expect_reserved(
        &iii,
        "state::set",
        json!({"scope": private_scope, "key": "k", "value": 1}),
    )
    .await;
    expect_reserved(
        &iii,
        "state::get",
        json!({"scope": private_scope, "key": "k"}),
    )
    .await;
    expect_reserved(
        &iii,
        "state::update",
        json!({"scope": private_scope, "key": "k", "ops": [{"type": "increment", "path": "n", "by": 1}]}),
    )
    .await;
    expect_reserved(
        &iii,
        "state::delete",
        json!({"scope": private_scope, "key": "k"}),
    )
    .await;
    expect_reserved(&iii, "state::list", json!({"scope": private_scope})).await;
    expect_reserved(&iii, "state::entries", json!({"scope": private_scope})).await;
    // Nor is it told that somebody tried to listen to it.
    expect_reserved(&iii, "state::watchers", json!({"scope": private_scope})).await;
    expect_reserved(
        &iii,
        "state::compare-and-set",
        json!({"scope": private_scope, "key": "k", "value": 1}),
    )
    .await;

    // The accessors DO reach it: claim a slot, miss on a stale expectation,
    // read it back, list the scope.
    let swap = call(
        &iii,
        &cas_id,
        json!({"scope": private_scope, "key": "slot", "value": {"owner": "a"}}),
    )
    .await
    .expect("accessor set-if-absent");
    assert_eq!(swap["swapped"], json!(true));

    // It holds a key now, and the public counts still leave it out.
    let scopes = call(&iii, "state::scopes", json!({}))
        .await
        .expect("scopes");
    assert!(
        !scopes["scopes"]
            .as_array()
            .expect("scopes array")
            .iter()
            .any(|scope| scope["name"] == json!(private_scope)),
        "{scopes}"
    );

    let miss = call(
        &iii,
        &cas_id,
        json!({"scope": private_scope, "key": "slot", "expected": {"owner": "z"}, "value": {"owner": "b"}}),
    )
    .await
    .expect("accessor CAS miss still answers");
    assert_eq!(miss["swapped"], json!(false));
    assert_eq!(miss["current"], json!({"owner": "a"}));

    let got = call(
        &iii,
        &get_id,
        json!({"scope": private_scope, "key": "slot"}),
    )
    .await
    .expect("accessor get");
    assert_eq!(got, json!({"owner": "a"}));

    let listed = call(&iii, &list_id, json!({"scope": private_scope}))
        .await
        .expect("accessor list");
    assert_eq!(listed.as_array().expect("array").len(), 1);

    // Hard-scoped: the accessor cannot leave its own namespace.
    let err = call(&iii, &get_id, json!({"scope": "agent_state", "key": "k"}))
        .await
        .expect_err("an accessor must not read foreign scopes")
        .to_string();
    assert!(err.contains("INVALID_SCOPE"), "{err}");

    // Re-claiming what is already owned is a no-op…
    let again = call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": name, "scopes": [private_scope]}),
    )
    .await
    .expect("re-claim");
    assert_eq!(again["claimed"], json!(false));

    // …and growing the claim reserves only the new scope, with the existing
    // accessors serving it immediately (no re-registration).
    let extra_scope = unique("private-extra");
    let grown = call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": name, "scopes": [extra_scope]}),
    )
    .await
    .expect("grow the claim");
    assert_eq!(grown["claimed"], json!(true));
    assert_eq!(grown["scopes"].as_array().expect("scopes").len(), 2);
    let empty = call(&iii, &get_id, json!({"scope": extra_scope, "key": "k"}))
        .await
        .expect("accessor covers the grown scope");
    assert_eq!(empty, Value::Null);

    // Claimed scopes stay out of public listings.
    let visible_scope = unique("visible");
    call(
        &iii,
        "state::set",
        json!({"scope": visible_scope, "key": "k", "value": 1}),
    )
    .await
    .expect("public set");
    let groups = call(&iii, "state::list_groups", json!({}))
        .await
        .expect("list_groups");
    let groups: Vec<&str> = groups["groups"]
        .as_array()
        .expect("groups array")
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(groups.contains(&visible_scope.as_str()));
    assert!(!groups.contains(&private_scope.as_str()));
    assert!(!groups.contains(&iii_state::functions::CLAIMS_SCOPE));

    // And none of the private writes above reached the observer.
    let silence = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await;
    assert!(
        silence.is_err(),
        "private writes must not emit state::on-changed"
    );

    observer.dispose().await.expect("dispose observer");
    forget(&iii, &[&visible_scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}

/// A claimant reads `durable` and `volatile` apart: the first acknowledges the
/// flush it asked for, whatever the adapter; the second says the adapter keeps
/// nothing past the process.
#[tokio::test]
#[serial]
async fn a_private_write_is_acknowledged_by_every_adapter_and_only_memory_is_volatile() {
    let dir = std::env::temp_dir().join(unique("state-e2e-volatile"));
    let mut adapters = vec![
        (
            json!({"name": "kv", "config": {"store_method": "in_memory"}}),
            true,
        ),
        (
            json!({"name": "kv", "config": {"store_method": "file_based", "file_path": dir}}),
            false,
        ),
    ];
    // Redis only where one is named for the tests (`III_REDIS_URL`).
    if common::redis::connect().await.is_some() {
        adapters.push((
            json!({"name": "redis", "config": {"redis_url": common::redis::redis_url()}}),
            false,
        ));
    }
    for (adapter, volatile) in adapters {
        let name = unique("e2e-volatile");
        let Some(iii) = engine::connect_fresh_named(&name).await else {
            return;
        };
        let config = serde_json::from_value(json!({ "adapter": adapter })).expect("config");
        let boot = iii_state::boot::start(iii.clone(), config)
            .await
            .expect("state worker should boot");
        let scope = unique("volatile");
        for (key, value) in [("deleted", Value::Null), ("kept", json!(1))] {
            let seed = json!({"scope": scope, "key": key, "value": value});
            call(&iii, "state::set", seed).await.expect("seed");
        }
        let claim = call(
            &iii,
            "state::claim-namespace",
            json!({"functions_prefix": name, "scopes": [scope]}),
        )
        .await
        .expect("claim");
        assert_eq!(claim["durable"], json!(!volatile), "{adapter}");

        let answer = call(
            &iii,
            &format!("{name}::state::compare-and-set"),
            json!({"scope": scope, "key": "k", "value": 1, "durable": true}),
        )
        .await
        .expect("durable write");
        let expected = if volatile {
            json!({"swapped": true, "durable": true, "volatile": true})
        } else {
            json!({"swapped": true, "durable": true})
        };
        assert_eq!(answer, expected, "{adapter}");

        // The accessor has no delete: a swap to `null` is one. A null stored
        // before the claim is gone as well.
        let listed = async || {
            let id = format!("{name}::state::list");
            call(&iii, &id, json!({"scope": scope}))
                .await
                .expect("list")
        };
        assert_eq!(listed().await, json!([1, 1]), "{adapter}");
        for key in ["k", "kept"] {
            let answer = call(
                &iii,
                &format!("{name}::state::compare-and-set"),
                json!({"scope": scope, "key": key, "expected": 1, "value": null, "durable": true}),
            )
            .await
            .expect("durable removal");
            assert_eq!(answer, expected, "{adapter}");
        }
        assert_eq!(listed().await, json!([]), "{adapter}");
        let read = json!({"scope": scope, "key": "k"});
        let got = call(&iii, &format!("{name}::state::get"), read).await;
        assert_eq!(got.expect("get"), Value::Null, "{adapter}");

        boot.shutdown().await;
        iii.shutdown_async().await;
    }
    std::fs::remove_dir_all(dir).expect("remove the store");
}

#[tokio::test]
#[serial]
async fn claims_survive_a_state_restart() {
    let name = unique("e2e-phoenix");
    let dir = std::env::temp_dir().join(unique("state-e2e-store"));
    let file_config = || {
        serde_json::from_value::<StateConfig>(json!({
            "adapter": {"name": "kv", "config": {
                "store_method": "file_based",
                "file_path": dir.to_string_lossy(),
                "save_interval_ms": 100,
            }},
        }))
        .expect("file-backed state config")
    };

    // First life: claim, then wait for the ledger to flush to disk (the
    // claim is the only write, so any file in the dir is the ledger).
    let Some(iii) = engine::connect_fresh_named(&name).await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), file_config())
        .await
        .expect("state worker should boot");
    let scope = unique("phoenix");
    let claimed = call(
        &iii,
        "state::claim-namespace",
        json!({"functions_prefix": name, "scopes": [scope]}),
    )
    .await
    .expect("claim");
    assert_eq!(claimed["claimed"], json!(true));
    for _ in 0..50 {
        if std::fs::read_dir(&dir)
            .map(|d| d.count() >= 1)
            .unwrap_or(false)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        std::fs::read_dir(&dir)
            .map(|d| d.count() >= 1)
            .unwrap_or(false),
        "the claims ledger never flushed to {}",
        dir.display()
    );
    boot.shutdown().await;
    iii.shutdown_async().await;

    // Second life: a fresh connection and a fresh boot over the same store.
    // Restoration must re-reserve the scope and re-register the accessors
    // without anyone re-claiming.
    let Some(iii2) = engine::connect_fresh().await else {
        return;
    };
    let boot2 = iii_state::boot::start(iii2.clone(), file_config())
        .await
        .expect("state worker should boot again");
    expect_reserved(&iii2, "state::get", json!({"scope": scope, "key": "k"})).await;
    let restored = call(
        &iii2,
        &format!("{name}::state::get"),
        json!({"scope": scope, "key": "k"}),
    )
    .await
    .expect("the restored accessor must serve without a re-claim");
    assert_eq!(restored, Value::Null);

    boot2.shutdown().await;
    iii2.shutdown_async().await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
#[serial]
async fn cas_misses_and_barrier_fan_in_via_bus() {
    let Some(iii) = engine::connect_fresh().await else {
        return;
    };
    let boot = iii_state::boot::start(iii.clone(), in_memory_config())
        .await
        .expect("state worker should boot");

    let scope = unique("cas");

    // Set-if-absent creates…
    let created = call(
        &iii,
        "state::compare-and-set",
        json!({"scope": scope, "key": "counter", "value": 1}),
    )
    .await
    .expect("set-if-absent");
    assert_eq!(created["swapped"], json!(true));

    // …a `null` is as good as absent to it, and not to `create`, which refuses
    // to be told what to expect…
    let null = json!({"scope": scope, "key": "null", "value": null});
    call(&iii, "state::set", null).await.expect("set null");
    for (input, swapped) in [
        (
            json!({"scope": scope, "key": "null", "value": 1, "create": true}),
            false,
        ),
        (json!({"scope": scope, "key": "null", "value": 1}), true),
        (
            json!({"scope": scope, "key": "new", "value": 1, "create": true}),
            true,
        ),
    ] {
        let answer = call(&iii, "state::compare-and-set", input.clone())
            .await
            .expect("create");
        assert_eq!(answer["swapped"], json!(swapped), "{input}");
    }
    let both = json!({"scope": scope, "key": "n", "expected": 1, "value": 2, "create": true});
    let err = call(&iii, "state::compare-and-set", both)
        .await
        .expect_err("`create` takes no `expected`")
        .to_string();
    assert!(err.contains("INVALID_INPUT"), "{err}");

    // …a stale expectation misses and returns the truth to retry against…
    let miss = call(
        &iii,
        "state::compare-and-set",
        json!({"scope": scope, "key": "counter", "expected": 9, "value": 2}),
    )
    .await
    .expect("a CAS miss answers rather than erroring");
    assert_eq!(miss["swapped"], json!(false));
    assert_eq!(miss["current"], json!(1));

    // …and the retry with the returned current succeeds.
    let hit = call(
        &iii,
        "state::compare-and-set",
        json!({"scope": scope, "key": "counter", "expected": 1, "value": 2}),
    )
    .await
    .expect("retry with the observed value");
    assert_eq!(hit["swapped"], json!(true));
    let got = call(
        &iii,
        "state::get",
        json!({"scope": scope, "key": "counter"}),
    )
    .await
    .expect("get");
    assert_eq!(got, json!(2));

    // A barrier invoked without its condition_config is a usage error.
    let err = call(&iii, "state::barrier", json!({"event": {}}))
        .await
        .expect_err("a barrier needs condition_config")
        .to_string();
    assert!(err.contains("BARRIER_CONFIG"), "{err}");

    // Fan-in of two arrivals: skip, then allow EXACTLY once with both
    // payloads, then skip again for late arrivals.
    let barrier_id = unique("join");
    let arrive = |key: &str, value: i64| {
        let iii = iii.clone();
        let barrier_id = barrier_id.clone();
        let key = key.to_string();
        async move {
            call(
                &iii,
                "state::barrier",
                json!({
                    "condition_config": {"id": barrier_id, "expect": 2},
                    "event": {"key": key, "new_value": value},
                }),
            )
            .await
        }
    };

    let first = arrive("a", 1).await.expect("first arrival");
    assert_eq!(first["decision"], json!("skip"));
    assert!(
        first["reason"].as_str().unwrap().contains("waiting"),
        "{first}"
    );

    let second = arrive("b", 2).await.expect("completing arrival");
    assert_eq!(second["decision"], json!("allow"));
    let results = &second["payload"]["results"];
    assert_eq!(results["a"]["new_value"], json!(1));
    assert_eq!(results["b"]["new_value"], json!(2));

    let late = arrive("c", 3).await.expect("late arrival");
    assert_eq!(late["decision"], json!("skip"));
    assert!(
        late["reason"]
            .as_str()
            .unwrap()
            .contains("already complete"),
        "{late}"
    );

    forget(&iii, &[&scope]).await;
    boot.shutdown().await;
    iii.shutdown_async().await;
}
