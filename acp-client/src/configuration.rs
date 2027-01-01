//! The worker's configuration entry: registered with the configuration
//! worker at boot, read raw, and reloaded on every change. Copied from
//! `mcp-client/src/configuration.rs`.

use std::sync::Arc;

use iii_config_client as config_client;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::config::RawConfig;
use crate::manager::Manager;

pub const DEFAULT_CONFIG_ID: &str = "acp-client";
pub const CONFIG_FN_ID: &str = "acp-client::on-config-change";

/// `III_CONFIG_NAME` when a supervisor set it, else the built-in name, so two
/// instances can own two entries.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_CONFIG_ID.to_string())
    })
    .as_str()
}

/// Loose on purpose: a pasted entry with unknown fields must store, and
/// `config::parse` names what is wrong with it.
pub fn entry_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "agents": {
                "type": "object",
                "additionalProperties": {
                    "type": "object",
                    "properties": {
                        "protocol": {
                            "description": "Set protocol to 2 instead of 1 so an agent that speaks ACP v2 can take a text message while it works.",
                            "examples": [1, 2]
                        }
                    }
                }
            },
            "idle_timeout_s": { "type": "integer" },
            "turn_idle_timeout_s": { "type": "integer" },
            "iii_cli": { "type": "boolean" },
            "auto_allow": { "enum": [true, false, "edits", "chat"] },
            "protocol_v2": { "type": "boolean" },
            "login_shell_path": { "type": "boolean" },
            "auto_detect": { "type": "boolean" }
        }
    })
}

pub fn default_value() -> Value {
    json!({ "agents": {} })
}

/// `form_id` becomes the entry's `metadata.ui_form`, which ties it to the
/// ADE form.
pub fn spec() -> config_client::EntrySpec {
    config_client::EntrySpec {
        id: config_id(),
        form_id: DEFAULT_CONFIG_ID,
        name: "acp-client",
        description: "Agent CLIs you can use in chat.",
        schema: entry_schema(),
        default_value: default_value(),
    }
}

/// Declares the entry and seeds the empty map only when nothing is stored.
pub async fn register_config(iii: &IIIClient) -> Result<(), String> {
    config_client::ensure(iii, &spec(), None).await
}

/// Raw, so the fingerprint covers the text the person wrote.
pub fn raw_get_request(id: &str) -> Value {
    json!({ "id": id, "raw": true })
}

fn config_from_get(result: Result<Value, Error>) -> Result<RawConfig, String> {
    match result {
        Ok(reply) => Ok(RawConfig::from_value(&reply["value"])),
        // Case-sensitive: a missing configuration worker answers lower-case
        // `function_not_found`, which is a failure, not an empty entry.
        Err(Error::Remote { code, .. }) if code == "NOT_FOUND" => Ok(RawConfig(Default::default())),
        Err(error) => Err(error.to_string()),
    }
}

/// Never `config_client::fetch`: that read expands `${VAR}`.
pub async fn fetch_config(iii: &IIIClient) -> Result<RawConfig, String> {
    config_from_get(
        iii.call(
            CallRequest {
                function_id: "configuration::get".into(),
                payload: raw_get_request(config_id()),
                action: None,
                timeout_ms: Some(5_000),
            }
            .namespace("default"),
        )
        .await,
    )
}

/// Registers `CONFIG_FN_ID` and observes the entry's updates with it. Run the
/// returned reload once after boot to close the fetch-to-observe gap.
pub fn register_config_observer(
    iii: &Arc<IIIClient>,
    manager: Arc<Manager>,
) -> config_client::Reload {
    let engine = iii.clone();
    config_client::on_change(
        iii,
        config_id(),
        CONFIG_FN_ID,
        "Internal: reload the ACP agents from the configuration entry on change.",
        move || {
            let (engine, manager) = (engine.clone(), manager.clone());
            async move { reload(&manager, fetch_config(&engine).await).await }
        },
    )
}

/// Applies what a re-read of the entry returned. A failed read keeps the
/// agents but turns `auto_allow` off: the change it missed may have been the
/// person turning that switch off.
pub async fn reload(manager: &Arc<Manager>, fetched: Result<RawConfig, String>) {
    match fetched {
        Ok(raw) => manager.apply_config(raw).await,
        Err(error) => {
            manager.turn_auto_allow_off().await;
            tracing::error!(
                %error,
                "config-change: keeping the previous agents, with auto_allow off until the entry is read again"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(code: &str) -> Error {
        Error::Remote {
            code: code.into(),
            message: "m".into(),
            stacktrace: None,
        }
    }

    #[test]
    fn the_entry_uses_the_acp_client_form() {
        assert_eq!(DEFAULT_CONFIG_ID, "acp-client");
        let spec = spec();
        assert_eq!(spec.form_id, "acp-client");
        assert_eq!(spec.id, config_id());
    }

    #[test]
    fn the_read_is_raw() {
        assert_eq!(raw_get_request("x"), json!({ "id": "x", "raw": true }));
    }

    #[test]
    fn nothing_stored_is_no_agents_and_a_missing_worker_is_an_error() {
        assert!(
            config_from_get(Err(remote("NOT_FOUND")))
                .unwrap()
                .0
                .is_empty()
        );
        assert!(
            config_from_get(Ok(json!({ "value": null })))
                .unwrap()
                .0
                .is_empty()
        );
        assert!(config_from_get(Err(remote("function_not_found"))).is_err());
        assert!(config_from_get(Err(Error::Timeout)).is_err());
    }

    #[test]
    fn the_default_is_the_empty_agents_map() {
        assert_eq!(default_value(), json!({ "agents": {} }));
    }
}
