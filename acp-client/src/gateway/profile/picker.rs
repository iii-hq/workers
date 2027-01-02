use super::{Access, AgentEntry, Kind, Model, PROVIDER};
use serde_json::{Value, json};

/// The connection is fixed by the model id. Don't offer another provider's
/// settings or the effort of the model in the person's ordinary session.
pub(crate) fn append(list: &mut Value, entry: &AgentEntry, models: &[Model]) {
    let Some(rows) = list["models"].as_array_mut() else {
        return;
    };
    let suffix = match Kind::of(entry).map(|kind| &kind.access) {
        Some(Access::Full) => " (Full only)",
        Some(Access::Manual) => " (Manual only)",
        _ => "",
    };
    for model in models {
        let id = format!("{PROVIDER}/{}", model.id);
        if rows.iter().any(|row| row["id"] == id) {
            continue;
        }
        let efforts: Vec<_> = model
            .efforts
            .iter()
            .map(|e| json!({"effort":e,"description":e}))
            .collect();
        let mut descriptors = Vec::new();
        if !efforts.is_empty() {
            let choices: Vec<_> = model
                .efforts
                .iter()
                .map(|e| json!({"id":e,"label":e}))
                .collect();
            descriptors.push(json!({
                "id": "effort", "label": "Reasoning Effort", "type": "select",
                "role": "reasoning", "options": choices,
            }));
        }
        rows.push(json!({
            "provider": entry.harness_id(), "id": id,
            "display_name": format!("Gateway · {}{suffix}", model.name),
            "context_window": model.window, "supports_vision": model.sees,
            "supports_thinking": !efforts.is_empty(),
            "supports_thinking_off": model.efforts.iter().any(|e| e == "none"),
            "reasoning_efforts": efforts, "option_descriptors": descriptors,
        }));
    }
}
