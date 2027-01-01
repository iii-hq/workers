//! Stored harness configurations upgraded through the real configuration authority.

#[path = "support/engine.rs"]
mod engine;

use std::time::Duration;

use engine::{isolated_engine, worker_options};
use harness::config::WorkerConfig;
use harness::configuration;
use harness::types::turn::ExposeMode;
use iii_sdk::{CallRequest, IIIClient, register_worker};
use serde_json::{Value, json};

async fn call(iii: &IIIClient, function: &str, payload: Value) -> Value {
    iii.call(CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(5_000),
    })
    .await
    .unwrap_or_else(|error| panic!("{function} failed: {error}"))
}

async fn upgrade_stored_policy(current_schema: bool) {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is not available");
        return;
    };
    let iii = register_worker(&engine.url, worker_options("configuration-upgrade"));
    iii.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("test worker registers");
    let id = configuration::config_id();
    let stored = json!({
        "default_functions": {
            "allow": ["state::get", "session::list"],
            "deny": ["state::set"],
            "expose": "agent_trigger"
        },
        "default_max_turns": "${HARNESS_UPGRADE_TEST_MAX_TURNS:37}"
    });
    let mut previous_schema = WorkerConfig::json_schema();
    previous_schema["definitions"]["ExposeMode"]["enum"] = json!(["agent_trigger", "native"]);
    call(
        &iii,
        "configuration::ensure",
        json!({
            "id": id,
            "name": "Harness",
            "description": "Harness configuration from the previous release.",
            "schema": previous_schema,
            "initial_value": stored
        }),
    )
    .await;
    if current_schema {
        // A failed upgrade may already have published the new schema while
        // keeping the stored value. Even the initial legacy probe must be raw.
        call(
            &iii,
            "configuration::ensure",
            json!({
                "id": id,
                "name": "Harness",
                "description": "Harness configuration after a failed upgrade.",
                "schema": WorkerConfig::json_schema()
            }),
        )
        .await;
    }

    configuration::register_config(&iii, None)
        .await
        .expect("the stored policy is migrated before schema-validated reads");
    let loaded = configuration::fetch_config(&iii)
        .await
        .expect("the upgraded configuration loads through the authority");
    assert_eq!(
        loaded.default_functions.expect("stored policy").expose,
        ExposeMode::AgentCall
    );
    assert_eq!(loaded.default_max_turns, 37);
    let mut expected = stored;
    expected["default_functions"]["expose"] = json!("agent_call");
    let raw = call(&iii, "configuration::get", json!({"id": id, "raw": true})).await;
    assert_eq!(raw["value"], expected, "only the exposure name changes");

    configuration::register_config(&iii, None)
        .await
        .expect("a second boot is idempotent");
    assert_eq!(
        call(&iii, "configuration::get", json!({"id": id, "raw": true})).await["value"],
        expected
    );
    let schema = call(&iii, "configuration::schema", json!({"id": id})).await;
    assert_eq!(schema["schema"], WorkerConfig::json_schema());
    iii.shutdown_async().await;
}

#[tokio::test]
async fn legacy_exposure_loads_through_the_configuration_authority() {
    upgrade_stored_policy(false).await;
}

#[tokio::test]
async fn legacy_exposure_recovers_after_the_current_schema_was_registered() {
    upgrade_stored_policy(true).await;
}

/// A pre-release build kept `default_model` and `folder_preload` in its own
/// entry, where a harness older than 1.15 refuses them (rollback). Booting
/// this one moves them to the chat entry, and both entries load back.
#[tokio::test]
async fn the_chat_settings_move_out_of_the_harness_entry() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is not available");
        return;
    };
    let iii = register_worker(&engine.url, worker_options("configuration-chat-entry"));
    iii.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("test worker registers");
    let id = configuration::config_id();
    let chat_id = configuration::chat_config_id();
    let model = json!({ "model": "anthropic::claude-haiku-5-5", "thinking_level": "low" });
    call(
        &iii,
        "configuration::ensure",
        json!({
            "id": id,
            "name": "Harness",
            "description": "Harness configuration written by a pre-release build.",
            "schema": { "type": "object", "additionalProperties": true },
            "initial_value": {
                "default_max_turns": "${HARNESS_CHAT_ENTRY_TEST_MAX_TURNS:41}",
                "default_model": model,
                "folder_preload": ["coder::read-file"],
            }
        }),
    )
    .await;

    configuration::register_config(&iii, None)
        .await
        .expect("the chat settings move before the strict schema is registered");
    let raw = call(&iii, "configuration::get", json!({"id": id, "raw": true})).await;
    assert_eq!(
        raw["value"],
        json!({ "default_max_turns": "${HARNESS_CHAT_ENTRY_TEST_MAX_TURNS:41}" }),
        "only the chat settings leave the harness entry"
    );
    let chat = call(
        &iii,
        "configuration::get",
        json!({"id": chat_id, "raw": true}),
    )
    .await;
    assert_eq!(
        chat["value"],
        json!({ "default_model": model, "folder_preload": ["coder::read-file"] })
    );
    let loaded = configuration::fetch_config(&iii)
        .await
        .expect("both entries load");
    assert_eq!(loaded.default_max_turns, 41);
    assert_eq!(
        loaded.default_model.as_ref().map(|m| m.model.as_str()),
        Some("anthropic::claude-haiku-5-5")
    );
    assert_eq!(loaded.folder_preload, ["coder::read-file"]);

    configuration::register_config(&iii, None)
        .await
        .expect("a second boot is idempotent");
    assert_eq!(
        call(
            &iii,
            "configuration::get",
            json!({"id": chat_id, "raw": true})
        )
        .await["value"],
        chat["value"]
    );
    let schema = call(&iii, "configuration::schema", json!({"id": id})).await;
    assert_eq!(schema["schema"], WorkerConfig::json_schema());
    iii.shutdown_async().await;
}

/// A fresh engine: the chat entry is registered empty (its defaults) and
/// the harness entry holds no chat setting.
#[tokio::test]
async fn a_fresh_engine_gets_an_empty_chat_entry() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is not available");
        return;
    };
    let iii = register_worker(&engine.url, worker_options("configuration-fresh"));
    iii.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("test worker registers");
    configuration::register_config(&iii, None)
        .await
        .expect("registers");
    let raw = call(
        &iii,
        "configuration::get",
        json!({"id": configuration::config_id(), "raw": true}),
    )
    .await;
    assert!(raw["value"].get("default_model").is_none());
    assert!(raw["value"].get("folder_preload").is_none());
    let chat = call(
        &iii,
        "configuration::get",
        json!({"id": configuration::chat_config_id(), "raw": true}),
    )
    .await;
    assert_eq!(chat["value"], json!({}));
    let loaded = configuration::fetch_config(&iii).await.expect("loads");
    assert_eq!(loaded.default_model, None);
    assert_eq!(loaded.folder_preload.len(), 8);
    iii.shutdown_async().await;
}

/// claude-code-skip-permissions §1: what `harness::chat-settings::set`
/// writes for the global switch passes the chat entry's registered schema
/// and loads back on; turned off, the entry is as it was, and the harness
/// entry never holds it.
#[tokio::test]
async fn the_skip_permissions_switch_round_trips_through_the_chat_entry() {
    use harness::functions::chat_settings::{ChatSettings, StoredSettings, merge_patch};

    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is not available");
        return;
    };
    let iii = register_worker(
        &engine.url,
        worker_options("configuration-skip-permissions"),
    );
    iii.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("test worker registers");
    configuration::register_config(&iii, None)
        .await
        .expect("registers");
    let id = configuration::config_id();
    let chat_id = configuration::chat_config_id();
    let stored = |iii: IIIClient, id: &'static str| async move {
        call(&iii, "configuration::get", json!({"id": id, "raw": true})).await["value"].clone()
    };
    let harness_before = stored(iii.clone(), id).await;
    let chat_before = stored(iii.clone(), chat_id).await;

    let on = merge_patch(
        &StoredSettings {
            harness: harness_before.clone(),
            chat: chat_before.clone(),
        },
        &json!({ "claude_code": { "skip_permissions": true } }),
    )
    .expect("the patch merges");
    assert_eq!(on.harness, harness_before);
    call(
        &iii,
        "configuration::set",
        json!({ "id": chat_id, "value": on.chat }),
    )
    .await;
    let loaded = configuration::fetch_config(&iii).await.expect("loads");
    assert!(loaded.claude_code.skip_permissions);
    assert_eq!(
        serde_json::to_value(ChatSettings::of(&loaded)).unwrap()["claude_code"],
        json!({ "skip_permissions": true, "auto_compact": "default" })
    );
    assert!(stored(iii.clone(), id).await.get("claude_code").is_none());

    let off = merge_patch(
        &StoredSettings {
            harness: harness_before.clone(),
            chat: stored(iii.clone(), chat_id).await,
        },
        &json!({ "claude_code": { "skip_permissions": null } }),
    )
    .expect("the patch merges");
    call(
        &iii,
        "configuration::set",
        json!({ "id": chat_id, "value": off.chat }),
    )
    .await;
    assert_eq!(stored(iii.clone(), chat_id).await, chat_before);
    let loaded = configuration::fetch_config(&iii).await.expect("loads");
    assert!(!loaded.claude_code.skip_permissions);
    iii.shutdown_async().await;
}
