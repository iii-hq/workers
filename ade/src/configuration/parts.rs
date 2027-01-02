use super::{
    IIIClient, Value, call_configuration_with_retry, config_id, ensure_configuration, json,
};

/// Marks the entries below as the console's own, for its Settings.
const MARK: &str = "part";

/// The parts of the console that come in more than one look.
const PARTS: [(&str, &str); 1] = [("console-model-picker", "Model picker")];

// One entry per part, so two devices can change different ones at once. The
// looks aren't listed here: workers bring some, and come and go.
fn looks() -> Vec<Value> {
    PARTS
        .iter()
        .map(|(id, name)| {
            json!({
                "id": id,
                "name": name,
                "description": "Which look is drawn, for all browsers on this engine: ade:NAME for one of the console's own, WORKER/ID for a worker's, null while none was chosen. Set in General settings.",
                "initial_value": null,
                "metadata": { "iii_console": MARK },
                "schema": {
                    "type": ["string", "null"],
                    "pattern": "^(ade:|[^\\s/:]+/)[a-z][a-z0-9-]*$",
                    "maxLength": 200,
                    "default": null
                }
            })
        })
        .collect()
}

// Harnesses come and go. Keep their choices together so a new harness
// needs no registration and a missing one keeps its models.
fn hidden_models() -> Value {
    json!({
        "id": "console-hidden-models",
        "name": "Hidden models",
        "description": "Models left out of the picker in each harness, on every browser on this engine.",
        "initial_value": [],
        "metadata": { "iii_console": "hidden-models" },
        "schema": {
            "type": "array",
            "maxItems": 8192,
            "uniqueItems": true,
            "items": {
                "type": "object",
                "required": ["harness", "model"],
                "additionalProperties": false,
                "properties": {
                    "harness": { "type": "string", "pattern": "\\S", "maxLength": 128 },
                    "model": { "type": "string", "pattern": "\\S", "maxLength": 512 }
                }
            }
        }
    })
}

fn effort_display() -> Value {
    json!({
        "id": "console-effort-display",
        "name": "Effort display",
        "description": "Show effort beside the model as a word or as bars in every browser on this engine. The default is a word.",
        "initial_value": null,
        "metadata": { "iii_console": "effort-display" },
        "schema": {
            "type": ["string", "null"],
            "enum": ["word", "bars", null],
            "default": null
        }
    })
}

fn entries() -> impl Iterator<Item = Value> {
    looks()
        .into_iter()
        .chain([hidden_models(), effort_display()])
}

// ensure preserves the value but replaces the schema. Don't take over a
// custom worker's registration just because it uses the same id.
fn can_register(ours: &Value, registered: &[Value]) -> bool {
    registered.iter().all(|entry| {
        entry["id"] != ours["id"]
            || entry["metadata"]["iii_console"] == ours["metadata"]["iii_console"]
    })
}

pub async fn register_parts(iii: &IIIClient) -> Result<(), String> {
    let list = call_configuration_with_retry(iii, "configuration::list", json!({})).await?;
    let registered = list["configurations"]
        .as_array()
        .ok_or("missing configuration list")?;
    for entry in entries() {
        let id = entry["id"].as_str().expect("part entry id");
        if config_id() == id || !can_register(&entry, registered) {
            tracing::warn!(
                id,
                "picker preference unavailable: configuration id already in use"
            );
            continue;
        }
        ensure_configuration(iii, entry).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refreshes_only_its_own_entries() {
        let entries: Vec<_> = entries().collect();
        for entry in &entries {
            let id = entry["id"].as_str().unwrap();
            assert!(can_register(entry, &[]));
            assert!(can_register(entry, &entries));
            // The file adapter persists metadata but drops schemas on restart.
            let reloaded = json!({"id": id, "metadata": entry["metadata"], "schema": null});
            assert!(can_register(entry, &[reloaded]));
            assert!(!can_register(entry, &[json!({"id": id, "schema": null})]));
        }
    }

    // The page saves the picker's style here, and has no way to say that it is missing.
    #[test]
    fn keeps_the_model_pickers_style() {
        assert!(PARTS.iter().any(|(id, _)| *id == "console-model-picker"));
    }

    #[test]
    fn hidden_models_start_empty_and_accept_only_a_bounded_list_of_pairs() {
        let entry = entries()
            .find(|e| e["id"] == "console-hidden-models")
            .unwrap();
        assert_eq!(entry["metadata"]["iii_console"], "hidden-models");
        assert_eq!(entry["initial_value"], json!([]));
        let schema = &entry["schema"];
        assert_eq!(schema["type"], "array");
        assert_eq!(schema["maxItems"], 8192);
        assert_eq!(schema["uniqueItems"], true);
        let item = &schema["items"];
        assert_eq!(item["required"], json!(["harness", "model"]));
        assert_eq!(item["additionalProperties"], false);
        assert_eq!(item["properties"]["harness"]["maxLength"], 128);
        assert_eq!(item["properties"]["model"]["maxLength"], 512);
        let mut other = entry.clone();
        other["metadata"]["iii_console"] = json!(MARK);
        assert!(!can_register(&entry, &[other]));
    }

    #[test]
    fn keeps_the_effort_display() {
        let entry = entries()
            .find(|e| e["id"] == "console-effort-display")
            .unwrap();
        assert_eq!(entry["metadata"]["iii_console"], "effort-display");
        assert_eq!(entry["initial_value"], Value::Null);
        assert_eq!(entry["schema"]["enum"], json!(["word", "bars", null]));
    }

    #[test]
    fn starts_without_a_choice() {
        for entry in looks() {
            assert_eq!(entry["initial_value"], Value::Null);
            assert_eq!(entry["schema"]["type"], json!(["string", "null"]));
        }
    }
}
