use super::{
    IIIClient, Value, call_configuration_with_retry, config_id, ensure_configuration, json,
};

const ID: &str = "console-message-bar";
const MARK: &str = "message-bar";

fn entry() -> Value {
    json!({
        "id": ID,
        "name": "Message box buttons",
        "description": "Which buttons stand in the message box, for all browsers on this engine. Only what was changed: false takes a button out, true keeps it in. The model always stays. Set in the message box or in General settings.",
        "initial_value": null,
        "metadata": { "iii_console": MARK },
        "schema": {
            "type": ["object", "null"],
            "additionalProperties": { "type": "boolean" },
            "maxProperties": 100,
            "default": null
        }
    })
}

// ensure preserves the value but replaces the schema. Don't take over a
// custom worker's registration just because it uses the same id.
fn can_register(registered: &[Value]) -> bool {
    registered
        .iter()
        .all(|entry| entry["id"] != ID || entry["metadata"]["iii_console"] == MARK)
}

pub async fn register_message_bar(iii: &IIIClient) -> Result<(), String> {
    let list = call_configuration_with_retry(iii, "configuration::list", json!({})).await?;
    let registered = list["configurations"]
        .as_array()
        .ok_or("missing configuration list")?;
    if config_id() == ID || !can_register(registered) {
        return Err(format!("configuration id {ID} is already in use"));
    }
    ensure_configuration(iii, entry()).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refreshes_only_its_own_entry() {
        assert!(can_register(&[]));
        assert!(can_register(&[entry()]));
        // The file adapter persists metadata but drops schemas on restart.
        let reloaded = json!({"id": ID, "metadata": entry()["metadata"], "schema": null});
        assert!(can_register(&[reloaded]));
        assert!(!can_register(&[json!({"id": ID, "schema": null})]));
    }

    #[test]
    fn starts_without_a_choice() {
        assert_eq!(entry()["initial_value"], Value::Null);
        assert_eq!(entry()["schema"]["type"], json!(["object", "null"]));
    }
}
