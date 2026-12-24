//! `option_descriptors` of a model row: the options a person picks for one
//! model, in the shape the picker reads.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::cache::AgentCache;
use crate::config::AgentEntry;
use crate::options::{AgentOption, Kind, OptionValue};

/// The id of the effort, whatever the agent calls its own.
pub(crate) const EFFORT: &str = "effort";

/// The effort first, then the agent's other options, its modes last. The
/// current value is what a chat has where nobody picked one, never what
/// another chat picked; it is left out when it is not known.
pub(crate) fn descriptors(entry: &AgentEntry, cache: &AgentCache, model: &str) -> Vec<Value> {
    let own = cache.in_model(model);
    let mut out: Vec<Value> = Vec::new();
    if let Some(effort) = own.effort_option() {
        let current = effort.current.clone();
        out.extend(descriptor(&effort, EFFORT, Some("reasoning"), current));
    }
    let mode = cache.mode_id();
    let mut options = own.chat_options();
    options.sort_by_key(|option| option.permission);
    for option in &options {
        // The agent's own `effort` that is no thought level has no id left.
        if out.iter().any(|d| d["id"] == option.id.as_str()) {
            continue;
        }
        let by_entry = (entry.mode.clone())
            .filter(|_| Some(&option.id) == mode.as_ref())
            .map(OptionValue::Text)
            .filter(|value| option.offers(value));
        // A mode is the one a reset goes to, as the options view shows it.
        let default = || match option.permission {
            true => cache.reset_value(model, &option.id, true),
            false => cache.default_of(model, &option.id),
        };
        let current = by_entry.or_else(default);
        let role = option.permission.then_some("mode");
        out.extend(descriptor(option, &option.id, role, current));
    }
    out
}

/// The picker takes no id that is empty or has blanks around it.
fn usable(id: &str) -> bool {
    !id.is_empty() && id.trim() == id
}

/// `id` with its texts, which the picker wants without blanks around them
/// and never empty.
fn row(id: &str, name: &str, description: Option<&str>) -> Value {
    let label = Some(name.trim()).filter(|name| !name.is_empty());
    let mut row = json!({"id": id, "label": label.unwrap_or(id)});
    if let Some(text) = description.map(str::trim).filter(|text| !text.is_empty()) {
        row["description"] = json!(text);
    }
    row
}

/// None for an option the picker could not show or send back.
fn descriptor(
    option: &AgentOption,
    id: &str,
    role: Option<&str>,
    current: Option<OptionValue>,
) -> Option<Value> {
    if !usable(id) {
        return None;
    }
    let mut out = row(id, &option.name, option.description.as_deref());
    let mut current = current.filter(|value| option.offers(value));
    match &option.kind {
        Kind::Boolean => out["type"] = json!("boolean"),
        Kind::Select(choices) => {
            let mut seen = HashSet::new();
            let choices: Vec<Value> = (choices.iter())
                .filter(|c| usable(&c.value) && seen.insert(c.value.as_str()))
                .map(|c| {
                    let mut row = row(&c.value, &c.name, c.description.as_deref());
                    if current == Some(OptionValue::Text(c.value.clone())) {
                        row["isDefault"] = json!(true);
                    }
                    row
                })
                .collect();
            if choices.is_empty() {
                return None;
            }
            current = current.filter(|v| matches!(v, OptionValue::Text(text) if usable(text)));
            out["type"] = json!("select");
            out["options"] = json!(choices);
        }
    }
    if let Some(current) = current {
        out["currentValue"] = json!(current);
    }
    if let Some(role) = role {
        out["role"] = json!(role);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(mode: Option<&str>) -> AgentEntry {
        AgentEntry {
            key: "x".into(),
            name: "X".into(),
            command: "x".into(),
            args: vec![],
            env: Default::default(),
            mode: mode.map(str::to_string),
            cwd: None,
            disabled: false,
            builtin: false,
            protocol: 1,
        }
    }

    /// Codex's list: two models, of which only `big` has a fast mode.
    fn codex(model: &str, effort: &str, efforts: &[&str]) -> Value {
        let choice = |v: &str| json!({"value": v, "name": v.to_uppercase()});
        let efforts: Vec<Value> = efforts.iter().map(|v| choice(v)).collect();
        let mut options = json!([
            {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": model,
                "options": [choice("big"), choice("small"), choice("new")]},
            {"id": "reasoning_effort", "name": "Reasoning effort", "category": "thought_level", "type": "select",
                "description": " How much ", "currentValue": effort, "options": efforts},
            {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "agent",
                "options": [choice("read-only"), choice("agent")]},
        ]);
        if model == "big" {
            let fast = json!({"id": "fast-mode", "name": "Fast mode", "category": "speed", "type": "boolean", "currentValue": false});
            options.as_array_mut().unwrap().insert(2, fast);
        }
        json!({ "configOptions": options })
    }

    fn mode(default: &str) -> Value {
        let mut options =
            json!([{"id": "read-only", "label": "READ-ONLY"}, {"id": "agent", "label": "AGENT"}]);
        let at = usize::from(default == "agent");
        options[at]["isDefault"] = json!(true);
        json!({"id": "mode", "label": "Mode", "type": "select", "options": options,
            "currentValue": default, "role": "mode"})
    }

    #[test]
    fn each_row_has_what_is_known_for_its_model() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&codex("big", "low", &["low", "max"]));
        cache.absorb_config_answer(&codex("small", "low", &["low"]));
        let effort = json!({"id": "effort", "label": "Reasoning effort", "description": "How much", "type": "select",
            "options": [{"id": "low", "label": "LOW", "isDefault": true}, {"id": "max", "label": "MAX"}],
            "currentValue": "low", "role": "reasoning"});
        let fast = json!({"id": "fast-mode", "label": "Fast mode", "type": "boolean", "currentValue": false});
        assert_eq!(
            descriptors(&entry(None), &cache, "big"),
            [effort, fast, mode("agent")]
        );
        // From a chat's turn: its values are not a default.
        let small = json!({"id": "effort", "label": "Reasoning effort", "description": "How much", "type": "select",
            "options": [{"id": "low", "label": "LOW"}], "role": "reasoning"});
        assert_eq!(
            descriptors(&entry(None), &cache, "small"),
            [small, mode("agent")]
        );
        // Never opened: only what holds for any model, with the settings' mode.
        assert_eq!(
            descriptors(&entry(Some("read-only")), &cache, "new"),
            [mode("read-only")]
        );
    }

    #[test]
    fn what_the_picker_cannot_take_is_left_out() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(&json!({"configOptions": [
            {"id": "model", "category": "model", "type": "select", "currentValue": "a", "options": [{"value": "a"}]},
            {"id": "style", "name": " ", "type": "select", "currentValue": "", "options": [
                {"value": "", "name": "None"}, {"value": "x", "name": ""}, {"value": " y", "name": "Y"}]},
            {"id": " odd", "name": "Odd", "type": "boolean", "currentValue": true},
        ]}));
        assert_eq!(
            descriptors(&entry(None), &cache, "a"),
            [
                json!({"id": "style", "label": "style", "type": "select", "options": [{"id": "x", "label": "x"}]})
            ]
        );
    }

    #[test]
    fn an_agent_with_no_options_has_an_empty_list() {
        let mut cache = AgentCache::new("fp");
        cache.absorb_session(
            &json!({"models": {"availableModels": [{"modelId": "a"}], "currentModelId": "a"}}),
        );
        assert!(descriptors(&entry(None), &cache, "a").is_empty());
    }
}
