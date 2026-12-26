//! AgentFunction (iii function invocation schemas) → xAI `tools` array,
//! and the router's `tool_choice` → xAI's `tool_choice`.
use crate::wire::names::encode_tool_name;
use llm_router::types::model::AgentFunction;
use llm_router::types::router::{ToolChoice, ToolChoiceMode};
use serde_json::{Value, json};

pub fn functions_to_wire(tools: &[AgentFunction]) -> Vec<Value> {
    tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": encode_tool_name(&t.name),
                    "description": t.description,
                    "parameters": t.parameters,
                }
            })
        })
        .collect()
}

/// Chat Completions `tool_choice`: a named function sits under the same
/// `function` envelope, and encoded name, as its `tools` entry.
pub fn tool_choice_to_wire(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Mode(ToolChoiceMode::Auto) => json!("auto"),
        ToolChoice::Mode(ToolChoiceMode::None) => json!("none"),
        ToolChoice::Mode(ToolChoiceMode::Required) => json!("required"),
        ToolChoice::Function(function) => json!({
            "type": "function",
            "function": { "name": encode_tool_name(&function.function_id) },
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_choice_maps_onto_the_chat_completions_shape() {
        assert_eq!(tool_choice_to_wire(&ToolChoice::AUTO), json!("auto"));
        assert_eq!(tool_choice_to_wire(&ToolChoice::NONE), json!("none"));
        assert_eq!(
            tool_choice_to_wire(&ToolChoice::REQUIRED),
            json!("required")
        );
        assert_eq!(
            tool_choice_to_wire(&ToolChoice::function("agent::call")),
            json!({ "type": "function", "function": { "name": "agent__call" } })
        );
    }

    #[test]
    fn maps_name_description_and_schema_under_function_envelope() {
        let tools = vec![AgentFunction {
            name: "agent::call".into(),
            description: "Invoke an iii function".into(),
            parameters: json!({ "type": "object", "properties": { "id": { "type": "string" } } }),
            label: None,
            execution_mode: None,
        }];
        let wire = functions_to_wire(&tools);
        assert_eq!(wire.len(), 1);
        assert_eq!(wire[0]["type"], "function");
        assert_eq!(wire[0]["function"]["name"], "agent__call");
        assert_eq!(wire[0]["function"]["description"], "Invoke an iii function");
        assert_eq!(wire[0]["function"]["parameters"]["type"], "object");
        assert!(
            wire[0]["function"].get("label").is_none(),
            "label/execution_mode are iii-side only"
        );
    }

    #[test]
    fn empty_input_yields_empty_array() {
        assert!(functions_to_wire(&[]).is_empty());
    }
}
