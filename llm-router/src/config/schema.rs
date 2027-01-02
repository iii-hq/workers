//! llm-router entry schema composition (spec § router::provider::register).
use std::collections::BTreeMap;

use crate::settings::MAX_RETRY_MAX;
use crate::small;
use crate::types::errors::{RouterCode, RouterError};
use crate::writing::WritingConfig;
use serde_json::{Value, json};

/// Shown beside the default slice's `api_key` field.
pub const API_KEY_DESCRIPTION: &str = "API key or a secret://NAME reference. \
     Empty uses the provider's environment variable.";

/// Shown beside the default slice's `max_tokens` field.
pub const MAX_TOKENS_DESCRIPTION: &str =
    "Output tokens per request. Empty uses the model's maximum.";

/// Shown beside the default slice's `relay_urls` field.
pub const RELAY_URLS_DESCRIPTION: &str = "Addresses that pass requests on to the vendor \
     unchanged, each written like the endpoint above. When the endpoint is one of them, it \
     can be sent what the vendor takes at its own address, such as recordings, and never \
     counts as local. Empty by default.";

/// An entry of `relay_urls`, so `configuration::set` refuses one without
/// `http://` or `https://`. A value stored past the schema is caught by
/// [`crate::provider_scaffold::http::relay_problem`].
const RELAY_URL_PATTERN: &str = r"^\s*https?://[^/?#\s]";

/// Shown beside the `small_models` field.
pub const SMALL_MODELS_DESCRIPTION: &str = "Small models for titles, drafts and the model `small`, \
     best first. `gpt-6-luna` is that model from any provider, `openai-codex::gpt-6-luna` from \
     this one only, `antigravity::default` a provider's default model and `default` that of every \
     provider. Models you don't have are skipped, and nobody outside the list is asked. Left out, \
     the built-in order counts; an empty list means none.";

pub fn default_provider_schema(defaults: &Value) -> Value {
    let mut api_url = json!({ "type": "string" });
    if let Some(u) = defaults.get("api_url").and_then(Value::as_str) {
        api_url["default"] = json!(u);
    }
    // No `default`, even when the provider declares one: a settings form
    // pre-fills a schema default, and a saved value caps every request below
    // the model's own maximum. The declared value stays a runtime fallback
    // only (`router::chat` with a soft cap and a model of unknown ceiling).
    let max_tokens = json!({ "type": "number", "description": MAX_TOKENS_DESCRIPTION });
    json!({
        "type": "object",
        "additionalProperties": true,
        "properties": {
            "api_key": {
                "type": "string",
                "writeOnly": true,
                "format": "password",
                "description": API_KEY_DESCRIPTION,
            },
            "api_url": api_url,
            "max_tokens": max_tokens,
            "relay_urls": {
                "type": "array",
                "items": { "type": "string", "pattern": RELAY_URL_PATTERN },
                "description": RELAY_URLS_DESCRIPTION,
            },
        }
    })
}

/// Custom schemas MUST mark secret-bearing fields write-only (spec § register).
pub fn validate_custom_schema(schema: &Value) -> Result<(), RouterError> {
    let secretish = regex::Regex::new("(?i)(key|token|secret|password)").expect("static regex");
    if let Some(Value::Object(props)) = schema.get("properties") {
        for (field, def) in props {
            if secretish.is_match(field) && def.get("writeOnly") != Some(&Value::Bool(true)) {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    format!(
                        "config_schema field \"{field}\" looks secret-bearing and must set writeOnly: true"
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Build one provider's config slice schema: its custom `config_schema` or
/// the default `{api_key, api_url, max_tokens, relay_urls}`.
pub fn provider_entry_schema(config_schema: Option<&Value>, defaults: &Value) -> Value {
    config_schema
        .cloned()
        .unwrap_or_else(|| default_provider_schema(defaults))
}

/// Router-owned fields + per-provider slices. `null` is admitted because a
/// freshly registered entry holds null until the operator first writes —
/// the engine validates the existing value against the schema on re-register.
pub fn compose_entry_schema(provider_schemas: &BTreeMap<String, Value>) -> Value {
    json!({
        "type": ["object", "null"],
        "additionalProperties": false,
        "properties": {
            "default_provider": { "type": "string" },
            "routing_heuristics": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["pattern", "provider"],
                    "properties": { "pattern": { "type": "string" }, "provider": { "type": "string" } }
                }
            },
            "settings": {
                "type": "object",
                "properties": {
                    "stream_timeout_ms": { "type": "number", "default": 1500000 },
                    "idle_timeout_ms": { "type": "number", "default": 120000 },
                    "retry_max": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": MAX_RETRY_MAX,
                        "default": 2
                    },
                    "output_token_max": {
                        "type": ["integer", "null"],
                        "minimum": 0,
                        "description": "Caps output tokens for every model. Empty means no cap."
                    }
                }
            },
            // No `default`: a form would save the built-in order, and later
            // versions of it would never arrive. The settings page shows the
            // example while nothing is saved.
            "small_models": {
                "type": "array",
                "items": { "type": "string" },
                "examples": [small::built_in()],
                "description": SMALL_MODELS_DESCRIPTION
            },
            "writing": WritingConfig::json_schema(),
            "providers": { "type": "object", "properties": provider_schemas }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_provider_schema_marks_api_key_write_only() {
        let s = default_provider_schema(&json!({ "api_url": "https://x", "max_tokens": 8192 }));
        assert_eq!(s["properties"]["api_key"]["writeOnly"], true);
        assert_eq!(s["properties"]["api_key"]["format"], "password");
        assert!(
            s["properties"]["api_key"]["description"]
                .as_str()
                .unwrap()
                .contains("secret://NAME")
        );
        assert_eq!(s["properties"]["api_url"]["default"], "https://x");
        assert_eq!(s["properties"]["relay_urls"]["type"], "array");
        assert!(s["properties"]["relay_urls"].get("default").is_none());
        let pattern = s["properties"]["relay_urls"]["items"]["pattern"]
            .as_str()
            .unwrap();
        let pattern = regex::Regex::new(pattern).unwrap();
        for (entry, taken) in [
            ("http://127.0.0.1:8317/v1/responses", true),
            (" https://gateway.example.com", true),
            ("127.0.0.1:8317/v1/responses", false),
            ("localhost:8317", false),
            ("http://", false),
            ("", false),
        ] {
            assert_eq!(pattern.is_match(entry), taken, "{entry}");
        }
    }

    /// chat-ux W1.8: a declared `max_tokens` is no schema default; empty
    /// means the model's maximum.
    #[test]
    fn provider_schema_has_no_max_tokens_default() {
        for defaults in [json!({ "max_tokens": 8192 }), json!({})] {
            let s = default_provider_schema(&defaults);
            let field = &s["properties"]["max_tokens"];
            assert!(field.get("default").is_none(), "{field}");
            assert_eq!(field["type"], "number");
            assert_eq!(
                field["description"],
                "Output tokens per request. Empty uses the model's maximum."
            );
        }
    }

    #[test]
    fn compose_nests_provider_slices_plus_router_owned_fields() {
        let mut providers = std::collections::BTreeMap::new();
        providers.insert("anthropic".to_string(), default_provider_schema(&json!({})));
        let s = compose_entry_schema(&providers);
        for key in [
            "default_provider",
            "providers",
            "routing_heuristics",
            "settings",
            "small_models",
            "writing",
        ] {
            assert!(s["properties"].get(key).is_some(), "missing {key}");
        }
        assert!(
            s["properties"]["providers"]["properties"]
                .get("anthropic")
                .is_some()
        );
    }

    /// The definitions of a nested schema would not be found: a `$ref` counts
    /// from the root.
    #[test]
    fn the_writing_block_is_strict_and_needs_no_definitions() {
        let schema = compose_entry_schema(&BTreeMap::new());
        assert!(!schema.to_string().contains("$ref"));
        // A misspelled `small_models` must not mean the built-in order.
        assert_eq!(schema["additionalProperties"], false);
        let writing = &schema["properties"]["writing"];
        let scope = &writing["properties"]["scopes"]["additionalProperties"];
        for block in [
            writing,
            &writing["properties"]["kinds"]["additionalProperties"],
            scope,
            &scope["properties"]["kinds"]["additionalProperties"],
        ] {
            assert_eq!(block["additionalProperties"], false, "{block}");
        }
    }

    /// The settings page shows both while nothing is saved.
    #[test]
    fn the_schema_says_what_counts_without_a_setting() {
        let schema = compose_entry_schema(&BTreeMap::new());
        let order = &schema["properties"]["small_models"];
        assert_eq!(order["examples"][0], json!(small::built_in()));
        assert_eq!(order.get("default"), None);
        let writing = &schema["properties"]["writing"]["properties"];
        assert_eq!(writing["thinking"]["default"], "low");
    }

    #[test]
    fn provider_entry_schema_does_not_add_a_system_prompt_field() {
        let s = provider_entry_schema(None, &json!({}));
        assert!(s["properties"].get("system_prompt").is_none());
    }

    #[test]
    fn compose_preserves_provider_schemas_without_system_prompt_fields() {
        let mut providers = std::collections::BTreeMap::new();
        providers.insert("anthropic".to_string(), default_provider_schema(&json!({})));
        providers.insert(
            "custom".to_string(),
            json!({ "type": "object", "properties": { "region": { "type": "string" } } }),
        );
        let s = compose_entry_schema(&providers);
        for id in ["anthropic", "custom"] {
            let slice = &s["properties"]["providers"]["properties"][id]["properties"];
            assert!(slice.get("system_prompt").is_none(), "{id}");
        }
        // pre-existing fields survive
        assert_eq!(
            s["properties"]["providers"]["properties"]["custom"]["properties"]["region"]["type"],
            "string"
        );
    }

    #[test]
    fn custom_schemas_must_mark_secretish_fields_write_only() {
        let bad = json!({ "type": "object", "properties": { "api_key": { "type": "string" } } });
        assert!(validate_custom_schema(&bad).is_err());
        let good = json!({ "type": "object", "properties": { "api_key": { "type": "string", "writeOnly": true } } });
        assert!(validate_custom_schema(&good).is_ok());
        assert!(validate_custom_schema(&json!({ "type": "object" })).is_ok());
    }

    #[test]
    fn retry_setting_is_an_operationally_bounded_integer() {
        let schema = compose_entry_schema(&BTreeMap::new());
        let retry = &schema["properties"]["settings"]["properties"]["retry_max"];
        assert_eq!(retry["type"], "integer");
        assert_eq!(retry["minimum"], 0);
        assert_eq!(retry["maximum"], MAX_RETRY_MAX);
    }
}
