//! Validation of work sent from iii cloud against a kind's `start_input`
//! (§7.11). The schema is a small closed subset, so no JSON Schema crate is
//! needed:
//!
//! * `{"type": "object", "properties": {...}, "required": [...], "additionalProperties": false}`
//! * a property is `{"type": "string" | "integer" | "number" | "boolean" | "object" | "array"}`
//!   with, as they apply: `maxLength`, `minLength`, `minimum`, `maximum`, `enum`.
//!
//! `object` and `array` properties are only type-checked: the provider validates
//! what is inside (a workflow definition, for example). An unknown property is
//! refused unless the schema says `"additionalProperties": true`.

use serde_json::Value;

/// `Ok` when `input` fits `schema`; otherwise one sentence that names the field.
pub fn validate_start_input(schema: &Value, input: &Value) -> Result<(), String> {
    let Some(object) = input.as_object() else {
        return Err("the input must be an object".into());
    };
    let properties = schema["properties"].as_object();
    for name in schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !object.contains_key(name) {
            return Err(format!("`{name}` is required"));
        }
    }
    let open = schema["additionalProperties"].as_bool().unwrap_or(false);
    for (name, value) in object {
        match properties.and_then(|p| p.get(name)) {
            Some(rule) => check(name, rule, value)?,
            None if open => {}
            None => return Err(format!("`{name}` is not accepted")),
        }
    }
    Ok(())
}

fn check(name: &str, rule: &Value, value: &Value) -> Result<(), String> {
    let kind = rule["type"].as_str().unwrap_or("string");
    let fits = match kind {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        other => {
            return Err(format!(
                "`{name}` has a type this machine cannot check ({other})"
            ));
        }
    };
    if !fits {
        return Err(format!("`{name}` must be a {kind}"));
    }
    if let Some(text) = value.as_str() {
        let length = text.chars().count() as u64;
        if let Some(max) = rule["maxLength"].as_u64().filter(|max| length > *max) {
            return Err(format!("`{name}` is longer than {max} characters"));
        }
        if let Some(min) = rule["minLength"].as_u64().filter(|min| length < *min) {
            return Err(format!("`{name}` is shorter than {min} characters"));
        }
    }
    if let Some(number) = value.as_f64() {
        if rule["minimum"].as_f64().is_some_and(|min| number < min) {
            return Err(format!("`{name}` is below the minimum"));
        }
        if rule["maximum"].as_f64().is_some_and(|max| number > max) {
            return Err(format!("`{name}` is above the maximum"));
        }
    }
    if let Some(options) = rule["enum"].as_array()
        && !options.contains(value)
    {
        return Err(format!("`{name}` is not one of the accepted values"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["command"],
            "properties": {
                "command": { "type": "string", "maxLength": 8, "minLength": 1 },
                "timeout_ms": { "type": "integer", "minimum": 1, "maximum": 100 },
                "mode": { "type": "string", "enum": ["fast", "slow"] },
                "definition": { "type": "object" }
            }
        })
    }

    #[test]
    fn a_fitting_input_passes() {
        assert!(
            validate_start_input(
                &schema(),
                &json!({ "command": "ls", "timeout_ms": 5, "mode": "fast", "definition": {} })
            )
            .is_ok()
        );
    }

    #[test]
    fn each_rule_names_the_field() {
        let cases = [
            (json!({}), "`command` is required"),
            (
                json!({ "command": "ls", "env": {} }),
                "`env` is not accepted",
            ),
            (json!({ "command": 3 }), "`command` must be a string"),
            (
                json!({ "command": "much too long" }),
                "`command` is longer than 8 characters",
            ),
            (
                json!({ "command": "" }),
                "`command` is shorter than 1 characters",
            ),
            (
                json!({ "command": "ls", "timeout_ms": 1.5 }),
                "`timeout_ms` must be a integer",
            ),
            (
                json!({ "command": "ls", "timeout_ms": 500 }),
                "`timeout_ms` is above the maximum",
            ),
            (
                json!({ "command": "ls", "timeout_ms": 0 }),
                "`timeout_ms` is below the minimum",
            ),
            (
                json!({ "command": "ls", "mode": "x" }),
                "`mode` is not one of the accepted values",
            ),
            (
                json!({ "command": "ls", "definition": [] }),
                "`definition` must be a object",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(
                validate_start_input(&schema(), &input).unwrap_err(),
                expected,
                "{input}"
            );
        }
        assert_eq!(
            validate_start_input(&schema(), &json!("x")).unwrap_err(),
            "the input must be an object"
        );
    }

    #[test]
    fn open_schemas_accept_extra_fields() {
        let open = json!({ "additionalProperties": true, "properties": {} });
        assert!(validate_start_input(&open, &json!({ "anything": 1 })).is_ok());
    }
}
