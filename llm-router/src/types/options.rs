//! What a person can choose for a model, as one list the picker draws without
//! knowing any of them: a choice (`select`) or a switch (`boolean`) each, with
//! its label, description and default.
//!
//! The shape is `ProviderOptionDescriptor` of T3 Code, spelled as there, so
//! that its picker components read it as it is.
//! Copyright (c) 2026 T3 Tools Inc., MIT License (THIRD_PARTY_NOTICES.md).
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::catalog::model_manifest::EFFORT_ORDER;
use crate::chat::speed::FAST;
use crate::types::model::{Model, ReasoningEffort};

/// The effort's id. A row that has it lists it first.
pub const EFFORT: &str = "effort";
/// One faster route beside the standard one, as a switch.
pub const FAST_MODE: &str = "fastMode";
/// Several routes, as a choice; the standard one has the id [`DEFAULT`].
pub const SERVICE_TIER: &str = "serviceTier";
/// The effort choice that turns reasoning off.
pub const OFF: &str = "off";
/// The word some vendors list for it.
const NONE: &str = "none";
/// The choice that names nothing, where nobody says what a model does then.
pub const DEFAULT: &str = "default";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum OptionRole {
    /// The reasoning control, whatever its id.
    Reasoning,
    /// An agent's own session mode, which can skip approvals.
    Mode,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OptionChoice {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_default: bool,
}

/// One option of a model. `options`, `current_value` as text and
/// `prompt_injected_values` belong to a `select`, `current_value` as a boolean
/// to a `boolean`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum OptionDescriptor {
    Select {
        id: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        options: Vec<OptionChoice>,
        #[serde(rename = "currentValue", default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        current_value: Option<String>,
        /// Choices set by a word in the prompt: shown there, never picked.
        #[serde(rename = "promptInjectedValues", default)]
        #[serde(skip_serializing_if = "Vec::is_empty")]
        prompt_injected_values: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<OptionRole>,
    },
    Boolean {
        id: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(rename = "currentValue", default)]
        #[serde(skip_serializing_if = "Option::is_none")]
        current_value: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<OptionRole>,
    },
}

/// `xhigh` → `Extra High`, `max` → `Max`.
pub fn effort_label(effort: &str) -> String {
    if effort == "xhigh" {
        return "Extra High".to_string();
    }
    let mut letters = effort.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// The levels `thinking_level` has a word for, for a model that only says it
/// can think.
const SHARED_LEVELS: [&str; 5] = ["minimal", "low", "medium", "high", "xhigh"];

fn effort_option(model: &Model, starts_off: bool) -> Option<OptionDescriptor> {
    let shared;
    let efforts = match &model.reasoning_efforts {
        Some(efforts) => efforts.as_slice(),
        None if model.supports_thinking == Some(true) => {
            shared = SHARED_LEVELS.map(|effort| ReasoningEffort {
                effort: effort.to_string(),
                description: None,
                default: false,
            });
            shared.as_slice()
        }
        None => return None,
    };
    // A vendor's own word for no reasoning is `off` here, not one more level.
    let none = efforts.iter().find(|e| e.effort == NONE);
    let can_be_off = model.supports_thinking_off.unwrap_or(none.is_some());
    let starts_off = can_be_off && (starts_off || none.is_some_and(|none| none.default));
    // Least first. A list that goes that way already keeps the model's own
    // order, so a level nobody ranks stays where the model has it; in one that
    // does not, such a level is last.
    let mut efforts: Vec<&ReasoningEffort> = efforts
        .iter()
        .filter(|e| ![NONE, OFF, DEFAULT].contains(&e.effort.as_str()))
        .filter(|e| e.effort != "xhigh" || model.supports_xhigh != Some(false))
        .collect();
    if efforts.is_empty() {
        return None;
    }
    let rank = |e: &&ReasoningEffort| EFFORT_ORDER.iter().position(|known| *known == e.effort);
    if !efforts.iter().filter_map(rank).is_sorted() {
        efforts.sort_by_key(|e| rank(e).unwrap_or(EFFORT_ORDER.len()));
    }
    let mut options = Vec::with_capacity(efforts.len() + 2);
    if !starts_off && !efforts.iter().any(|e| e.default) {
        options.push(OptionChoice {
            id: DEFAULT.into(),
            label: "Default".into(),
            description: Some("What the model does by itself".into()),
            is_default: true,
        });
    }
    if can_be_off {
        options.push(OptionChoice {
            id: OFF.into(),
            label: "Off".into(),
            description: Some("No reasoning".into()),
            is_default: starts_off,
        });
    }
    options.extend(efforts.iter().map(|e| OptionChoice {
        id: e.effort.clone(),
        label: effort_label(&e.effort),
        description: e.description.clone(),
        is_default: e.default && !starts_off,
    }));
    Some(OptionDescriptor::Select {
        id: EFFORT.into(),
        label: "Reasoning".into(),
        description: None,
        options,
        current_value: None,
        prompt_injected_values: Vec::new(),
        role: Some(OptionRole::Reasoning),
    })
}

fn speed_option(model: &Model) -> Option<OptionDescriptor> {
    let speeds = model.speeds.as_deref().unwrap_or_default();
    match speeds {
        [] => None,
        [only] if only.speed == FAST => Some(OptionDescriptor::Boolean {
            id: FAST_MODE.into(),
            label: "Fast Mode".into(),
            description: only.description.clone(),
            current_value: None,
            role: None,
        }),
        several => {
            let standard = OptionChoice {
                id: DEFAULT.into(),
                label: "Standard".into(),
                description: None,
                is_default: true,
            };
            let faster = several.iter().map(|tier| OptionChoice {
                id: tier.speed.clone(),
                label: effort_label(&tier.speed),
                description: tier.description.clone(),
                is_default: false,
            });
            Some(OptionDescriptor::Select {
                id: SERVICE_TIER.into(),
                label: "Speed".into(),
                description: None,
                options: std::iter::once(standard).chain(faster).collect(),
                current_value: None,
                prompt_injected_values: Vec::new(),
                role: None,
            })
        }
    }
}

/// The options of a chat model, from what its row says. `starts_off`: it does
/// not reason until an effort is named.
pub fn descriptors(model: &Model, starts_off: bool) -> Vec<OptionDescriptor> {
    [effort_option(model, starts_off), speed_option(model)]
        .into_iter()
        .flatten()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn options(row: Value, starts_off: bool) -> Value {
        let mut model = json!({
            "id": "m", "provider": "p", "context_window": 1, "max_output_tokens": 1,
        });
        let fields = row.as_object().unwrap().clone();
        model.as_object_mut().unwrap().extend(fields);
        let model: Model = serde_json::from_value(model).unwrap();
        serde_json::to_value(descriptors(&model, starts_off)).unwrap()
    }

    #[test]
    fn efforts_and_the_fast_route_are_spelled_as_the_picker_reads_them() {
        let row = json!({
            "supports_thinking_off": false,
            "reasoning_efforts": [{ "effort": "low" }, { "effort": "xhigh", "default": true }],
            "speeds": [{ "speed": "fast", "description": "Twice the price" }],
        });
        assert_eq!(
            options(row, false),
            json!([
                { "type": "select", "id": "effort", "label": "Reasoning", "role": "reasoning",
                  "options": [
                      { "id": "low", "label": "Low" },
                      { "id": "xhigh", "label": "Extra High", "isDefault": true }
                  ] },
                { "type": "boolean", "id": "fastMode", "label": "Fast Mode",
                  "description": "Twice the price" }
            ])
        );
    }

    #[test]
    fn exactly_one_choice_is_the_default() {
        let efforts = json!([{ "effort": "low" }, { "effort": "high" }]);
        for (off, starts_off, want) in [
            (true, false, "default"),
            (false, false, "default"),
            (true, true, "off"),
            // Nothing to start at: the model has no off.
            (false, true, "default"),
        ] {
            let row = json!({ "supports_thinking_off": off, "reasoning_efforts": efforts });
            let listed = options(row, starts_off);
            let choices = listed[0]["options"].as_array().unwrap();
            let defaults: Vec<&Value> = choices.iter().filter(|c| c["isDefault"] == true).collect();
            assert_eq!(defaults.len(), 1, "{listed}");
            assert_eq!(defaults[0]["id"], want, "{listed}");
            assert_eq!(choices.iter().any(|c| c["id"] == "off"), off, "{listed}");
        }
    }

    #[test]
    fn a_vendors_order_and_its_word_for_off_do_not_show() {
        let efforts = ["xhigh", "none", "ultra", "low", "max", "high"];
        let efforts: Vec<Value> = efforts.iter().map(|e| json!({ "effort": e })).collect();
        let row = json!({ "reasoning_efforts": efforts });
        let listed = options(row, false);
        let choices = listed[0]["options"].as_array().unwrap();
        let ids: Vec<&str> = choices.iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            ["default", "off", "low", "high", "xhigh", "max", "ultra"]
        );
    }

    // `warp` is a level nobody knows. Prevents: it being dropped, moved to the
    // end or shown without what the model says about it.
    #[test]
    fn a_level_nobody_knows_stays_where_the_model_has_it() {
        let row = json!({ "reasoning_efforts": [
            { "effort": "low", "default": true },
            { "effort": "warp", "description": "Goes on by itself" },
            { "effort": "high" },
        ] });
        assert_eq!(
            options(row, false)[0]["options"],
            json!([
                { "id": "low", "label": "Low", "isDefault": true },
                { "id": "warp", "label": "Warp", "description": "Goes on by itself" },
                { "id": "high", "label": "High" },
            ])
        );
    }

    #[test]
    fn several_speeds_are_a_choice_and_nothing_known_is_no_option() {
        let row = json!({ "speeds": [{ "speed": "fast" }, { "speed": "ultrafast" }] });
        let listed = options(row, false);
        assert_eq!(listed[0]["id"], "serviceTier");
        let ids: Vec<&Value> = listed[0]["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| &c["id"])
            .collect();
        assert_eq!(ids, ["default", "fast", "ultrafast"]);

        assert_eq!(options(json!({}), false), json!([]));
        assert_eq!(
            options(json!({ "reasoning_efforts": [] }), false),
            json!([])
        );
        // It only says it can think: the levels every provider maps.
        let listed = options(json!({ "supports_thinking": true }), false);
        assert_eq!(listed[0]["options"].as_array().unwrap().len(), 6);
        let denied = json!({ "supports_thinking": true, "supports_xhigh": false });
        assert_eq!(
            options(denied, false)[0]["options"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
    }
}
