use super::date_time::can_register;
use super::{
    IIIClient, Value, call_configuration_with_retry, config_id, ensure_configuration, json,
};

const ID: &str = "console-model-picker";
const KIND: &str = "model-picker";

/// Which look draws the model picker. "default" is nobody's choice: it follows
/// what the console starts with, also when that changes.
fn entry() -> Value {
    json!({
        "id": ID,
        "name": "Model picker",
        "description": "Display preference for all browsers on this engine. Set in General settings.",
        "initial_value": "default",
        "metadata": { "iii_console": KIND },
        "schema": {
            "type": "string",
            "enum": ["default", "iii", "t3"],
            "default": "default"
        }
    })
}

pub async fn register_model_picker(iii: &IIIClient) -> Result<(), String> {
    let list = call_configuration_with_retry(iii, "configuration::list", json!({})).await?;
    let registered = list["configurations"]
        .as_array()
        .ok_or("missing configuration list")?;
    if config_id() == ID || !can_register(ID, KIND, registered) {
        tracing::warn!(
            id = ID,
            "model picker preference unavailable: configuration id already in use"
        );
        return Ok(());
    }
    ensure_configuration(iii, entry()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_as_nobodys_choice_and_leaves_another_workers_entry_alone() {
        let own = entry();
        assert_eq!(own["initial_value"], own["schema"]["default"]);
        assert!(can_register(ID, KIND, &[own]));
        assert!(!can_register(ID, KIND, &[json!({ "id": ID })]));
    }
}
