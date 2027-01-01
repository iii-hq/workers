use super::{
    IIIClient, Value, call_configuration_with_retry, config_id, ensure_configuration, json,
};

/// Marks the entries below as the console's own, for its Settings.
const MARK: &str = "part";

/// The parts of the console that come in more than one look.
const PARTS: [(&str, &str); 4] = [
    ("console-style", "Style"),
    ("console-chat-list", "Chat list"),
    ("console-colors-light", "Light theme"),
    ("console-colors-dark", "Dark theme"),
];

// One entry per part, so two devices can change different ones at once. The
// looks aren't listed here: workers bring some, and come and go.
fn entries() -> Vec<Value> {
    PARTS
        .iter()
        .map(|(id, name)| {
            json!({
                "id": id,
                "name": name,
                "description": "Which look is drawn, for all browsers on this engine: ade:NAME for one of the console's own, WORKER/ID for a worker's, saved:ID for one made here, null while none was chosen. Set in General settings.",
                "initial_value": null,
                "metadata": { "iii_console": MARK },
                "schema": {
                    "type": ["string", "null"],
                    "pattern": "^(saved:[a-z0-9]|(ade:|[^\\s/:]+/)[a-z])[a-z0-9-]*$",
                    "maxLength": 200,
                    "default": null
                }
            })
        })
        .collect()
}

// ensure preserves the value but replaces the schema. Don't take over a
// custom worker's registration just because it uses the same id.
fn can_register(id: &str, mark: &str, registered: &[Value]) -> bool {
    registered
        .iter()
        .all(|entry| entry["id"] != id || entry["metadata"]["iii_console"] == mark)
}

pub async fn register_parts(iii: &IIIClient) -> Result<(), String> {
    register_own(iii, MARK, entries()).await
}

/// Registers the console's own entries that carry `mark`.
pub(super) async fn register_own(
    iii: &IIIClient,
    mark: &str,
    entries: Vec<Value>,
) -> Result<(), String> {
    let list = call_configuration_with_retry(iii, "configuration::list", json!({})).await?;
    let registered = list["configurations"]
        .as_array()
        .ok_or("missing configuration list")?;
    for entry in entries {
        let id = entry["id"].as_str().expect("entry id");
        if config_id() == id || !can_register(id, mark, registered) {
            tracing::warn!(
                id,
                "preference unavailable: configuration id already in use"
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
        let entries = entries();
        for entry in &entries {
            let id = entry["id"].as_str().unwrap();
            assert!(can_register(id, MARK, &[]));
            assert!(can_register(id, MARK, &entries));
            // The file adapter persists metadata but drops schemas on restart.
            let reloaded = json!({"id": id, "metadata": entry["metadata"], "schema": null});
            assert!(can_register(id, MARK, &[reloaded]));
            assert!(!can_register(
                id,
                MARK,
                &[json!({"id": id, "schema": null})]
            ));
        }
    }

    #[test]
    fn starts_without_a_choice() {
        for entry in entries() {
            assert_eq!(entry["initial_value"], Value::Null);
            assert_eq!(entry["schema"]["type"], json!(["string", "null"]));
        }
    }
}
