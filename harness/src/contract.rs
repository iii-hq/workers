//! Output-contract strategy (harness.md § Output contract). A turn declares
//! what it must produce — free text or JSON (optionally schema-validated). The
//! harness picks a strategy per turn: provider-native structured output when
//! the contract has a schema whose every object closes cleanly and the model
//! supports it, else the synthetic `submit_result` fallback.

use jsonschema::JSONSchema;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::policy;
use crate::types::model::AgentFunction;
use crate::types::output::OutputContract;
use crate::types::turn::TurnRecord;

/// The resolved delivery strategy for a turn's output contract.
#[derive(Debug, Clone, PartialEq)]
pub enum OutputStrategy {
    /// Free text — the result is the final assistant message's text.
    Text,
    /// Provider-native structured output (`response_format` with its schema).
    /// Always with a schema: a provider may have no schema-less JSON mode
    /// (Anthropic has none and refuses one), so a schema-less JSON contract
    /// takes the `submit_result` fallback instead.
    ProviderNativeJson { schema: Value },
    /// The `submit_result` fallback (a synthetic invocation schema).
    SubmitResultJson { schema: Option<Value> },
}

impl OutputStrategy {
    /// Pick the strategy: provider-native when the contract has a schema whose
    /// every object closes cleanly and `router::models::supports(model,
    /// "structured_output")`, else the `submit_result` fallback (see [`Self::json`]).
    /// A turn whose provider refused the native schema uses the fallback.
    pub async fn resolve(deps: &Deps, record: &TurnRecord) -> OutputStrategy {
        match &record.options.output {
            OutputContract::Text => OutputStrategy::Text,
            OutputContract::Json { schema } => {
                let provider = record.options.provider.clone().unwrap_or_default();
                let supports = !record.native_json_refused
                    && schema.is_some()
                    && !provider.is_empty()
                    && deps
                        .router()
                        .await
                        .models_supports(&provider, &record.options.model, "structured_output")
                        .await;
                Self::json(schema.clone(), supports)
            }
        }
    }

    /// A JSON contract's strategy: native structured output only with a schema
    /// whose objects all close cleanly, on a model that supports it, else
    /// `submit_result`, which works on any model that calls tools.
    pub fn json(schema: Option<Value>, supports_structured_output: bool) -> OutputStrategy {
        match schema {
            Some(schema) if supports_structured_output && closes_cleanly(&schema) => {
                OutputStrategy::ProviderNativeJson { schema }
            }
            schema => OutputStrategy::SubmitResultJson { schema },
        }
    }

    /// The `response_format` to send on `router::chat` (provider-native only).
    pub fn response_format(&self) -> Option<Value> {
        match self {
            OutputStrategy::ProviderNativeJson { schema } => {
                Some(json!({ "type": "json", "schema": schema }))
            }
            _ => None,
        }
    }

    /// The synthetic `submit_result` tool to attach (fallback only).
    pub fn submit_result_tool(&self) -> Option<AgentFunction> {
        match self {
            OutputStrategy::SubmitResultJson { schema } => {
                Some(policy::submit_result_schema(schema.as_ref()))
            }
            _ => None,
        }
    }

    pub fn schema(&self) -> Option<&Value> {
        match self {
            OutputStrategy::ProviderNativeJson { schema } => Some(schema),
            OutputStrategy::SubmitResultJson { schema } => schema.as_ref(),
            OutputStrategy::Text => None,
        }
    }

    pub fn is_json(&self) -> bool {
        !matches!(self, OutputStrategy::Text)
    }
}

/// Parse final assistant text as a JSON value (provider-native result path).
pub fn parse_json_text(text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    serde_json::from_str::<Value>(trimmed).map_err(|e| format!("result is not valid JSON: {e}"))
}

/// Whether every object schema in `schema` lists its properties or says
/// `additionalProperties: false`. Strict structured output closes every
/// object, so an open one (`{"type": "object"}`, a map type) could only be
/// answered with `{}`, and `provider-anthropic` refuses it. Such a contract
/// goes to `submit_result`, whose arguments are not strict.
fn closes_cleanly(schema: &Value) -> bool {
    match schema {
        Value::Object(map) => {
            let is_object = match map.get("type") {
                Some(Value::String(t)) => t == "object",
                Some(Value::Array(types)) => types.iter().any(|t| t == "object"),
                _ => map.contains_key("properties"),
            };
            let no_properties = map
                .get("properties")
                .and_then(Value::as_object)
                .is_none_or(serde_json::Map::is_empty);
            if is_object
                && no_properties
                && map.get("additionalProperties") != Some(&Value::Bool(false))
            {
                return false;
            }
            map.iter().all(|(key, value)| match (key.as_str(), value) {
                // Values are schemas by name: the names are not keywords.
                (
                    "properties" | "$defs" | "definitions" | "patternProperties",
                    Value::Object(named),
                ) => named.values().all(closes_cleanly),
                (
                    "items" | "prefixItems" | "additionalItems" | "anyOf" | "allOf" | "oneOf"
                    | "not" | "if" | "then" | "else" | "contains",
                    sub,
                ) => closes_cleanly(sub),
                _ => true,
            })
        }
        Value::Array(items) => items.iter().all(closes_cleanly),
        _ => true,
    }
}

/// Validate a JSON value against an optional schema. `Ok(())` when no schema
/// is supplied. Errors join the first few schema violations for a nudge.
pub fn validate_json(value: &Value, schema: Option<&Value>) -> Result<(), String> {
    let Some(schema) = schema else {
        return Ok(());
    };
    let compiled =
        JSONSchema::compile(schema).map_err(|e| format!("invalid output schema: {e}"))?;
    if let Err(errors) = compiled.validate(value) {
        let msgs: Vec<String> = errors.take(10).map(|e| e.to_string()).collect();
        return Err(format!(
            "result failed schema validation: {}",
            msgs.join("; ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_json_text_trims_and_parses() {
        assert_eq!(
            parse_json_text("  { \"a\": 1 } ").unwrap(),
            json!({ "a": 1 })
        );
        assert!(parse_json_text("not json").is_err());
    }

    #[test]
    fn validate_passes_without_schema() {
        assert!(validate_json(&json!({ "x": 1 }), None).is_ok());
    }

    #[test]
    fn validate_enforces_schema() {
        let schema = json!({
            "type": "object",
            "properties": { "category": { "type": "string" } },
            "required": ["category"]
        });
        assert!(validate_json(&json!({ "category": "billing" }), Some(&schema)).is_ok());
        let err = validate_json(&json!({ "category": 42 }), Some(&schema)).unwrap_err();
        assert!(err.contains("schema validation"), "got: {err}");
        assert!(validate_json(&json!({}), Some(&schema)).is_err());
    }

    #[test]
    fn response_format_only_for_provider_native() {
        let native = OutputStrategy::ProviderNativeJson {
            schema: json!({ "type": "object" }),
        };
        assert_eq!(
            native.response_format(),
            Some(json!({ "type": "json", "schema": { "type": "object" } }))
        );
        assert!(OutputStrategy::Text.response_format().is_none());
        assert!(
            OutputStrategy::SubmitResultJson { schema: None }
                .response_format()
                .is_none()
        );
    }

    #[test]
    fn schema_less_json_uses_submit_result_even_on_a_native_model() {
        assert_eq!(
            OutputStrategy::json(None, true),
            OutputStrategy::SubmitResultJson { schema: None }
        );
        let closed = json!({
            "type": "object",
            "properties": { "answer": { "type": "string" } },
            "required": ["answer"]
        });
        assert_eq!(
            OutputStrategy::json(Some(closed.clone()), true),
            OutputStrategy::ProviderNativeJson { schema: closed }
        );
    }

    #[test]
    fn a_schema_with_an_open_object_uses_submit_result_even_on_a_native_model() {
        for open in [
            json!({ "type": "object" }),
            json!({ "type": "object", "properties": {} }),
            json!({ "type": "object", "additionalProperties": { "type": "string" } }),
            json!({
                "type": "object",
                "properties": { "tags": { "type": "array", "items": { "type": "object" } } }
            }),
            json!({ "anyOf": [{ "type": "string" }, { "type": ["object", "null"] }] }),
            json!({ "$defs": { "free": { "type": "object" } }, "type": "string" }),
        ] {
            assert_eq!(
                OutputStrategy::json(Some(open.clone()), true),
                OutputStrategy::SubmitResultJson {
                    schema: Some(open.clone())
                },
                "{open}"
            );
        }
        for closed in [
            json!({ "type": "object", "additionalProperties": false }),
            json!({ "type": "string" }),
            // A property named like a keyword is a name, not a keyword.
            json!({
                "type": "object",
                "properties": { "properties": {} }
            }),
        ] {
            assert_eq!(
                OutputStrategy::json(Some(closed.clone()), true),
                OutputStrategy::ProviderNativeJson {
                    schema: closed.clone()
                },
                "{closed}"
            );
        }
    }

    #[test]
    fn submit_result_tool_only_for_fallback() {
        let fallback = OutputStrategy::SubmitResultJson { schema: None };
        assert!(fallback.submit_result_tool().is_some());
        assert!(OutputStrategy::Text.submit_result_tool().is_none());
        assert!(
            OutputStrategy::ProviderNativeJson {
                schema: json!({ "type": "object" })
            }
            .submit_result_tool()
            .is_none()
        );
    }
}
