//! `response_format` → Anthropic structured outputs: `output_config.format`
//! = `{"type": "json_schema", "schema": …}`, GA on the Messages API and its
//! `count_tokens` sibling (no beta header). The reply's text is then
//! constrained to the schema.
//!
//! The API requires `additionalProperties: false` on every object schema, so
//! an object that leaves it out, or says `true`, gets `false`. Numeric and length limits the
//! API does not support (`minimum`, `maximum`, `multipleOf`, `minLength`,
//! `maxLength`, `exclusiveMinimum`, `exclusiveMaximum`, `maxItems`,
//! `minItems` above 1) move into the node's `description`, as Anthropic's
//! own SDKs do for such limits: the model still reads
//! them, and the caller, which holds the full schema, checks the reply (the
//! harness validates a JSON result against its contract and re-prompts).
//! Anything else the API does not support (`oneOf`, `not`, a schema as
//! `additionalProperties`, a recursive schema) goes as sent and comes back as
//! the API's 400, which names it.
use iii_sdk::errors::Error;
use llm_router::types::router::ResponseFormat;
use serde_json::{Map, Value, json};

use crate::errors::invalid_request;

/// Refuses a `response_format` structured outputs cannot serve, before any
/// request is built, so a JSON request never goes out unconstrained or
/// constrained to `{}`:
/// - no schema: the Messages API has no schema-less JSON mode (the harness
///   asks for a schema-less result through its `submit_result` tool instead);
/// - an object schema with no (or empty) `properties` that does not itself say
///   `additionalProperties: false` (`{"type": "object"}`, a map type): the API
///   closes every object, so it could only ever be answered with `{}`.
pub fn refuse_unsendable(format: Option<&ResponseFormat>) -> Result<(), Error> {
    let Some(format) = format else {
        return Ok(());
    };
    let Some(schema) = format.schema.as_ref() else {
        return Err(invalid_request(
            "response_format without a schema: anthropic structured outputs need a JSON schema",
        ));
    };
    match open_object(schema, "") {
        Some(path) => Err(invalid_request(format!(
            "response_format schema has an object with no properties at {}: anthropic structured outputs close every object, so it could only be answered with {{}}; give it properties, or for keys not known in advance use an array of {{key, value}} objects",
            if path.is_empty() { "/" } else { &path }
        ))),
        None => Ok(()),
    }
}

/// The JSON pointer of the first object schema in `schema` that has no
/// `properties` (or an empty `properties`, as `z.object({}).passthrough()`
/// sends) and no explicit `additionalProperties: false`.
fn open_object(schema: &Value, path: &str) -> Option<String> {
    match schema {
        Value::Object(map) => {
            let no_properties = map
                .get("properties")
                .and_then(Value::as_object)
                .is_none_or(Map::is_empty);
            if is_object_schema(map)
                && no_properties
                && map.get("additionalProperties") != Some(&Value::Bool(false))
            {
                return Some(path.to_string());
            }
            map.iter()
                .find_map(|(key, value)| match (key.as_str(), value) {
                    (k, Value::Object(named)) if NAMED_SCHEMAS.contains(&k) => named
                        .iter()
                        .find_map(|(name, sub)| open_object(sub, &format!("{path}/{k}/{name}"))),
                    (k, sub) if SUBSCHEMAS.contains(&k) => open_object(sub, &format!("{path}/{k}")),
                    _ => None,
                })
        }
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(i, item)| open_object(item, &format!("{path}/{i}"))),
        _ => None,
    }
}

/// The wire `output_config.format` for `format`; `None` when it carries no
/// schema, which [`refuse_unsendable`] refuses before a request is built.
pub fn output_format(format: &ResponseFormat) -> Option<Value> {
    let schema = format.schema.as_ref()?;
    Some(json!({ "type": "json_schema", "schema": close_objects(schema) }))
}

/// Keys whose value maps names to schemas: the names are not keywords.
const NAMED_SCHEMAS: [&str; 4] = ["properties", "$defs", "definitions", "patternProperties"];
/// Keys whose value is one schema or a list of schemas. Anything else (data
/// such as `enum`, `const`, `default`, annotations, `x-` extensions) is copied
/// as it is.
const SUBSCHEMAS: [&str; 11] = [
    "items",
    "prefixItems",
    "additionalItems",
    "anyOf",
    "allOf",
    "oneOf",
    "not",
    "if",
    "then",
    "else",
    "contains",
];

/// Limits the API refuses, moved into the description instead.
const DESCRIBED_LIMITS: [&str; 8] = [
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "minLength",
    "maxLength",
    "maxItems",
];

/// The limit keys of `map` the API refuses: [`DESCRIBED_LIMITS`], and
/// `minItems` above 1 (it takes 0 and 1).
fn refused_limits(map: &Map<String, Value>) -> Vec<String> {
    map.iter()
        .filter(|(key, value)| {
            DESCRIBED_LIMITS.contains(&key.as_str())
                || (key.as_str() == "minItems" && value.as_u64().is_none_or(|n| n > 1))
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// `additionalProperties: false` on every object schema that has none, and
/// the refused limits of every node moved into its description.
fn close_objects(schema: &Value) -> Value {
    match schema {
        Value::Object(map) => Value::Object(close_object(map)),
        Value::Array(items) => Value::Array(items.iter().map(close_objects).collect()),
        other => other.clone(),
    }
}

fn close_object(map: &Map<String, Value>) -> Map<String, Value> {
    let mut out: Map<String, Value> = map
        .iter()
        .map(|(key, value)| {
            let value = match (key.as_str(), value) {
                (k, Value::Object(named)) if NAMED_SCHEMAS.contains(&k) => Value::Object(
                    named
                        .iter()
                        .map(|(name, schema)| (name.clone(), close_objects(schema)))
                        .collect(),
                ),
                (k, schema) if SUBSCHEMAS.contains(&k) => close_objects(schema),
                (_, data) => data.clone(),
            };
            (key.clone(), value)
        })
        .collect();
    if is_object_schema(map) {
        // The API takes only `false`; `true` (zod's `.passthrough()`, pydantic's
        // `extra="allow"`) closes too, as Anthropic's SDKs close it, and the
        // caller still checks the reply against its own schema. A schema as
        // `additionalProperties` is left for the API's 400 to name.
        match out.get("additionalProperties") {
            None | Some(Value::Bool(true)) => {
                out.insert("additionalProperties".into(), Value::Bool(false));
            }
            Some(_) => {}
        }
    }
    let limits: Vec<String> = refused_limits(map)
        .into_iter()
        .filter_map(|key| out.remove(&key).map(|value| format!("{key}: {value}")))
        .collect();
    if !limits.is_empty() {
        let note = format!("({})", limits.join(", "));
        let description = match out.get("description").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => format!("{text} {note}"),
            _ => note,
        };
        out.insert("description".into(), Value::String(description));
    }
    out
}

/// `type: "object"` (alone or in a type list), or `properties` with no type.
fn is_object_schema(map: &Map<String, Value>) -> bool {
    match map.get("type") {
        Some(Value::String(t)) => t == "object",
        Some(Value::Array(types)) => types.iter().any(|t| t == "object"),
        _ => map.contains_key("properties"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(schema: Option<Value>) -> ResponseFormat {
        ResponseFormat {
            r#type: "json".into(),
            schema,
        }
    }

    #[test]
    fn a_schema_maps_to_json_schema() {
        let schema = json!({
            "type": "object",
            "properties": { "name": { "type": "string" } },
            "required": ["name"],
            "additionalProperties": false
        });
        assert_eq!(
            output_format(&format(Some(schema.clone()))),
            Some(json!({ "type": "json_schema", "schema": schema }))
        );
    }

    #[test]
    fn no_schema_maps_to_nothing() {
        assert_eq!(output_format(&format(None)), None);
    }

    fn refusal(schema: Option<Value>) -> Option<String> {
        match refuse_unsendable(Some(&format(schema))) {
            Ok(()) => None,
            Err(Error::Remote { code, message, .. }) => {
                assert_eq!(code, "provider/invalid_request");
                Some(message)
            }
            Err(other) => panic!("unexpected error {other:?}"),
        }
    }

    #[test]
    fn json_without_a_schema_is_an_invalid_request() {
        assert!(refusal(None).unwrap().contains("without a schema"));
        assert!(refuse_unsendable(None).is_ok());
    }

    #[test]
    fn an_object_with_no_properties_is_refused_naming_its_path() {
        let root = refusal(Some(json!({ "type": "object" }))).unwrap();
        assert!(root.contains("at /:"), "{root}");
        let nested = refusal(Some(json!({
            "type": "object",
            "properties": { "meta": { "type": "object", "additionalProperties": { "type": "string" } } }
        })))
        .unwrap();
        assert!(nested.contains("at /properties/meta:"), "{nested}");
        let in_list = refusal(Some(json!({
            "type": "object",
            "properties": { "rows": { "type": "array", "items": { "type": "object" } } }
        })))
        .unwrap();
        assert!(in_list.contains("/properties/rows/items"), "{in_list}");
        // empty properties and open: refused like none at all
        assert!(
            refusal(Some(
                json!({ "type": "object", "properties": {}, "additionalProperties": true })
            ))
            .is_some()
        );
        // closed on purpose, or with properties: sent
        assert_eq!(
            refusal(Some(
                json!({ "type": "object", "additionalProperties": false })
            )),
            None
        );
        assert_eq!(
            refusal(Some(
                json!({ "type": "object", "properties": { "a": { "type": "string" } } })
            )),
            None
        );
        // a property named like a keyword is a name
        assert_eq!(
            refusal(Some(
                json!({ "type": "object", "properties": { "properties": { "type": "string" } } })
            )),
            None
        );
    }

    #[test]
    fn every_object_without_additional_properties_is_closed() {
        let schema = json!({
            "type": "object",
            "properties": {
                // a property whose name is a keyword stays a name
                "properties": { "type": "object", "properties": {} },
                "tags": {
                    "type": "array",
                    "items": { "type": "object", "properties": { "k": { "type": "string" } } }
                },
                "maybe": { "anyOf": [{ "type": "object" }, { "type": "null" }] },
                "nullable": { "type": ["object", "null"] },
                "untyped": { "properties": { "x": { "type": "integer" } } },
                "ref": { "$ref": "#/$defs/Inner" },
                "text": { "type": "string" }
            },
            "$defs": { "Inner": { "type": "object", "properties": {} } }
        });
        let out = output_format(&format(Some(schema))).unwrap();
        let s = &out["schema"];
        for path in [
            "",
            "/properties/properties",
            "/properties/tags/items",
            "/properties/maybe/anyOf/0",
            "/properties/nullable",
            "/properties/untyped",
            "/$defs/Inner",
        ] {
            assert_eq!(
                s.pointer(&format!("{path}/additionalProperties")),
                Some(&Value::Bool(false)),
                "{path}: {s}"
            );
        }
        for path in [
            "/properties",
            "/properties/tags",
            "/properties/maybe",
            "/properties/ref",
            "/properties/text",
            "/properties/maybe/anyOf/1",
            "/$defs",
        ] {
            assert!(
                s.pointer(&format!("{path}/additionalProperties")).is_none(),
                "{path}: {s}"
            );
        }
    }

    #[test]
    fn literals_and_explicit_values_go_as_sent() {
        let schema = json!({
            "type": "object",
            "properties": {
                "mode": { "type": "object", "const": { "type": "object" } },
                "pick": { "enum": [{ "type": "object" }] },
                "opts": { "type": "object", "default": { "type": "object" } },
                // unsupported by the API: left for its 400 to name
                "map": { "type": "object", "additionalProperties": { "type": "string" } }
            },
            "additionalProperties": false
        });
        let out = output_format(&format(Some(schema))).unwrap();
        let p = &out["schema"]["properties"];
        assert_eq!(p["mode"]["const"], json!({ "type": "object" }));
        assert_eq!(p["pick"]["enum"], json!([{ "type": "object" }]));
        assert_eq!(p["opts"]["default"], json!({ "type": "object" }));
        assert_eq!(
            p["map"]["additionalProperties"],
            json!({ "type": "string" })
        );
    }

    #[test]
    fn limits_the_api_refuses_move_into_the_description() {
        let schema = json!({
            "type": "object",
            "properties": {
                "age": { "type": "integer", "minimum": 1, "maximum": 130 },
                "name": { "type": "string", "description": "Full name", "minLength": 1 },
                "tags": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 3 },
                "pairs": { "type": "array", "items": { "type": "string" }, "minItems": 2 },
                "minimum": { "type": "string" }
            }
        });
        let out = output_format(&format(Some(schema))).unwrap()["schema"].clone();
        let props = &out["properties"];
        assert_eq!(
            props["age"],
            json!({ "type": "integer", "description": "(maximum: 130, minimum: 1)" })
        );
        assert_eq!(
            props["name"],
            json!({ "type": "string", "description": "Full name (minLength: 1)" })
        );
        // minItems 0 or 1 is supported and stays
        assert_eq!(props["tags"]["minItems"], 1);
        assert_eq!(props["tags"]["description"], "(maxItems: 3)");
        assert!(props["pairs"].get("minItems").is_none());
        assert_eq!(props["pairs"]["description"], "(minItems: 2)");
        // a property named like a keyword is a name, not a limit
        assert_eq!(props["minimum"], json!({ "type": "string" }));
    }

    #[test]
    fn additional_properties_true_closes_like_an_absent_one() {
        let schema = json!({
            "type": "object",
            "properties": { "a": { "type": "string" } },
            "additionalProperties": true
        });
        let out = output_format(&format(Some(schema))).unwrap();
        assert_eq!(out["schema"]["additionalProperties"], false);
    }
}
