//! (Re)register, fetch, and write the llm-router configuration entry through
//! engine's `configuration::register/get/set` iii functions. Never passes
//! initial_value, so operator-stored values survive every re-register.
use std::collections::BTreeMap;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use super::schema::compose_entry_schema;

pub const ENTRY_ID: &str = "llm-router";

/// Process-stable entry identity; the form family remains ENTRY_ID.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| ENTRY_ID.to_string())
    })
    .as_str()
}

/// Serializes entry mutations and authoritative reloads so an older reload
/// cannot overwrite the snapshot produced by a newer credential write.
pub type EntryWriteLock = std::sync::Arc<tokio::sync::Mutex<()>>;

/// Refresh router metadata and apply an optional seed only to an empty entry.
pub async fn register_entry(
    iii: &IIIClient,
    provider_schemas: &BTreeMap<String, Value>,
) -> Result<(), Error> {
    migrate_provider_system_prompts(iii).await?;
    register_schema(iii, compose_entry_schema(provider_schemas)).await
}

/// The entry at boot. The engine hands out no value its schema refuses, and an
/// invalid `small_models` or `writing` must not take the chats down with it.
pub async fn read_entry_at_boot(
    iii: &IIIClient,
    provider_schemas: &BTreeMap<String, Value>,
) -> Result<Value, Error> {
    let refused = match read_entry_value(iii).await {
        Err(error) if has_code(&error, "SCHEMA_INVALID") => error,
        read => return read,
    };
    tracing::error!(%refused, "the stored settings are invalid; reading them without the checks of small_models and writing");
    let strict = compose_entry_schema(provider_schemas);
    let mut open = strict.clone();
    // `parse_settings` refuses these two alone, by name.
    open["properties"]["small_models"] = json!({});
    open["properties"]["writing"] = json!({});
    register_schema(iii, open).await?;
    let read = read_entry_value(iii).await;
    register_schema(iii, strict).await?;
    read
}

async fn register_schema(iii: &IIIClient, schema: Value) -> Result<(), Error> {
    iii.call(
        CallRequest {
            function_id: "configuration::register".into(),
            payload: json!({
                "id": config_id(),
                "name": "LLM Router",
                "description": "Model providers, keys and routing.",
                "schema": schema,
                "metadata": { "ui_form": ENTRY_ID },
            }),
            action: None,
            timeout_ms: None,
        }
        .namespace("default"),
    )
    .await?;
    Ok(())
}

/// Fetch the authoritative, env-expanded entry value.
///
/// Registration precedes every fetch during normal operation, so a missing
/// entry or transport failure is surfaced instead of replacing the last-good
/// in-memory snapshot with `null`.
pub async fn read_entry_value(iii: &IIIClient) -> Result<Value, Error> {
    read_entry_value_with_raw(iii, false).await
}

/// Read the resolved router entry, optionally preserving environment templates for migration.
async fn read_entry_value_with_raw(iii: &IIIClient, raw: bool) -> Result<Value, Error> {
    let response: Value = iii
        .call(
            CallRequest {
                function_id: "configuration::get".into(),
                payload: json!({ "id": config_id(), "raw": raw }),
                action: None,
                timeout_ms: None,
            }
            .namespace("default"),
        )
        .await?;
    Ok(response.get("value").cloned().unwrap_or(Value::Null))
}

pub async fn write_entry_value(iii: &IIIClient, value: Value) -> Result<(), Error> {
    set_entry_value(iii, value).await?;
    Ok(())
}

/// Persist a migrated value to the same resolved entry used for registration and reads.
async fn set_entry_value(iii: &IIIClient, value: Value) -> Result<Value, Error> {
    iii.call(
        CallRequest {
            function_id: "configuration::set".into(),
            payload: json!({ "id": config_id(), "value": value }),
            action: None,
            timeout_ms: None,
        }
        .namespace("default"),
    )
    .await
}

/// `true` only when the error carries the configuration worker's standalone
/// `NOT_FOUND` entry code (read from the structured `Error::Remote` code, not the message text), so a
/// compound code or the lowercase `function_not_found` transport failure still
/// propagates instead of being mistaken for an absent entry.
fn is_not_found(error: &Error) -> bool {
    has_code(error, "NOT_FOUND")
}

fn has_code(error: &Error, code: &str) -> bool {
    error.invocation_error().is_some_and(|inv| inv.code == code)
}

/// Remove retired provider-owned prompt overrides before the final strict
/// schema is registered. The raw read/write preserves environment templates.
async fn migrate_provider_system_prompts(iii: &IIIClient) -> Result<(), Error> {
    let value = match read_entry_value_with_raw(iii, true).await {
        Ok(value) => value,
        Err(error) if is_not_found(&error) => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut migrated = value.clone();
    if !drop_provider_system_prompts(&mut migrated) {
        return Ok(());
    }
    iii.call(
        CallRequest {
            function_id: "configuration::register".into(),
            payload: json!({
                "id": config_id(),
                "name": "LLM Router",
                "description": "LLM Router configuration migration.",
                "metadata": { "ui_form": ENTRY_ID },
                "schema": {
                    "type": ["object", "null"],
                    "additionalProperties": true
                }
            }),
            action: None,
            timeout_ms: None,
        }
        .namespace("default"),
    )
    .await?;

    let mut expected = value;
    loop {
        let response = set_entry_value(iii, migrated.clone()).await?;
        let overwritten = response.get("old_value").cloned().ok_or_else(|| {
            Error::Handler(
                "configuration::set response missing old_value during llm-router migration".into(),
            )
        })?;
        let Some(rebased) = reconcile_provider_prompt_write(&mut expected, &migrated, overwritten)
        else {
            return Ok(());
        };
        tracing::warn!(
            "llm-router configuration changed during migration; preserving the intervening update"
        );
        migrated = rebased;
    }
}

fn drop_provider_system_prompts(value: &mut Value) -> bool {
    let Some(providers) = value.get_mut("providers").and_then(Value::as_object_mut) else {
        return false;
    };
    let mut changed = false;
    for provider in providers.values_mut() {
        if let Some(settings) = provider.as_object_mut() {
            changed |= settings.remove("system_prompt").is_some();
        }
    }
    changed
}

fn reconcile_provider_prompt_write(
    expected: &mut Value,
    written: &Value,
    mut overwritten: Value,
) -> Option<Value> {
    // `old_value` is atomic with the set. A mismatch means this write replaced
    // a newer snapshot, so restore that snapshot with only the retired keys gone.
    if overwritten == *expected {
        return None;
    }
    *expected = written.clone();
    drop_provider_system_prompts(&mut overwritten);
    Some(overwritten)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The classifier reads the structured `Error::Remote` code: only a real
    /// NOT_FOUND remote code is an absent entry. A different code (even when its
    /// message mentions NOT_FOUND) and non-remote transport/handler errors must
    /// propagate so migration never runs against a service failure.
    #[test]
    fn is_not_found_reads_the_structured_remote_code() {
        assert!(is_not_found(&Error::Remote {
            code: "NOT_FOUND".into(),
            message: "configuration 'llm-router' not found".into(),
            stacktrace: None,
        }));
        assert!(!is_not_found(&Error::Remote {
            code: "ADAPTER_ERROR".into(),
            message: "resource NOT_FOUND".into(),
            stacktrace: None,
        }));
        assert!(!is_not_found(&Error::Handler("NOT_FOUND".into())));
        assert!(!is_not_found(&Error::Timeout));
    }

    #[test]
    fn provider_prompt_migration_preserves_an_intervening_update() {
        let mut expected =
            json!({ "providers": { "custom": { "api_key": "old", "system_prompt": "legacy" } } });
        let first_write = json!({ "providers": { "custom": { "api_key": "old" } } });

        let rebased = reconcile_provider_prompt_write(
            &mut expected,
            &first_write,
            json!({ "providers": { "custom": { "api_key": "new", "system_prompt": "legacy" } } }),
        )
        .expect("the intervening value needs a compensating write");

        assert_eq!(
            rebased,
            json!({ "providers": { "custom": { "api_key": "new" } } })
        );
        assert!(reconcile_provider_prompt_write(&mut expected, &rebased, first_write).is_none());
    }
}
