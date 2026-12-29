use super::{
    IIIClient, Value, call_configuration_with_retry, config_id, ensure_configuration, json,
};

const KIND: &str = "date-time";

// The engine replaces whole values. Give each choice its own entry so two
// browsers can edit different fields without overwriting each other.
fn entries() -> [Value; 2] {
    [
        ("console-date-format", "Date format", json!(["system", "dmy-dot", "dmy", "mdy", "ymd"])),
        ("console-clock-format", "Time format", json!(["system", "12h", "24h"])),
    ].map(|(id, name, choices)| json!({
        "id": id,
        "name": name,
        "description": "Display preference for all browsers on this engine. Set in General settings.",
        "initial_value": "system",
        "metadata": { "iii_console": KIND },
        "schema": {
            "type": "string",
            "enum": choices,
            "default": "system"
        }
    }))
}

// ensure preserves the value but replaces the schema. Don't take over a
// custom worker's registration just because it uses the same id.
pub(super) fn can_register(id: &str, kind: &str, registered: &[Value]) -> bool {
    registered
        .iter()
        .all(|entry| entry["id"] != id || entry["metadata"]["iii_console"] == kind)
}

pub async fn register_date_time(iii: &IIIClient) -> Result<(), String> {
    let list = call_configuration_with_retry(iii, "configuration::list", json!({})).await?;
    let registered = list["configurations"]
        .as_array()
        .ok_or("missing configuration list")?;
    for entry in entries() {
        let id = entry["id"].as_str().expect("format entry id");
        if config_id() == id || !can_register(id, KIND, registered) {
            tracing::warn!(
                id,
                "format preference unavailable: configuration id already in use"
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
            assert!(can_register(id, KIND, &[]));
            assert!(can_register(id, KIND, &entries));
            // The file adapter persists metadata but drops schemas on restart.
            let reloaded = json!({"id": id, "metadata": entry["metadata"], "schema": null});
            assert!(can_register(id, KIND, &[reloaded]));
            assert!(!can_register(
                id,
                KIND,
                &[json!({"id": id, "schema": null})]
            ));
            assert!(!can_register(
                id,
                KIND,
                &[json!({"id": id, "schema": {"type": "string"}})]
            ));
        }
    }
}
