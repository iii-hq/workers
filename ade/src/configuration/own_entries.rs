use super::{
    IIIClient, Value, call_configuration_with_retry, config_id, ensure_configuration, json,
};

// ensure preserves the value but replaces the schema. Don't take over a
// custom worker's registration just because it uses the same id.
fn can_register(id: &str, mark: &str, registered: &[Value]) -> bool {
    registered
        .iter()
        .all(|entry| entry["id"] != id || entry["metadata"]["iii_console"] == mark)
}

/// Registers entries the console keeps beside its main one. `mark` is their
/// `metadata.iii_console`; an id another worker already uses is left alone.
pub(super) async fn register_own(
    iii: &IIIClient,
    mark: &str,
    entries: impl IntoIterator<Item = Value>,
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
                "console entry unavailable: configuration id already in use"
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
        let own = json!({"id": "a", "metadata": {"iii_console": "mark"}});
        assert!(can_register("a", "mark", &[]));
        assert!(can_register("a", "mark", std::slice::from_ref(&own)));
        // The file adapter persists metadata but drops schemas on restart.
        let reloaded = json!({"id": "a", "metadata": own["metadata"], "schema": null});
        assert!(can_register("a", "mark", &[reloaded]));
        assert!(!can_register("a", "other", &[own]));
        assert!(!can_register(
            "a",
            "mark",
            &[json!({"id": "a", "schema": null})]
        ));
        assert!(!can_register(
            "a",
            "mark",
            &[json!({"id": "a", "schema": {"type": "string"}})]
        ));
    }
}
