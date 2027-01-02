//! AgentFunction (iii function invocation schemas) → OpenAI `tools` array,
//! and the router's `tool_choice` → OpenAI's `tool_choice`.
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

/// Responses uses the same function definition fields without the nested
/// `function` envelope used by Chat Completions.
pub fn functions_to_responses_wire(tools: &[AgentFunction]) -> Vec<Value> {
    tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "name": encode_tool_name(&tool.name),
                "description": tool.description,
                "parameters": tool.parameters,
                // Responses may normalize an unspecified schema into strict mode. iii functions
                // accept ordinary JSON Schema, including optional arguments.
                "strict": false,
            })
        })
        .collect()
}

/// The three modes are the same strings in both APIs.
fn tool_choice_mode(mode: ToolChoiceMode) -> Value {
    json!(match mode {
        ToolChoiceMode::Auto => "auto",
        ToolChoiceMode::None => "none",
        ToolChoiceMode::Required => "required",
    })
}

/// Chat Completions `tool_choice`: a named function sits under the same
/// `function` envelope, and encoded name, as its `tools` entry.
pub fn tool_choice_to_wire(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Mode(mode) => tool_choice_mode(*mode),
        ToolChoice::Function(function) => json!({
            "type": "function",
            "function": { "name": encode_tool_name(&function.function_id) },
        }),
    }
}

/// Responses `tool_choice`: the named function is flat, as its `tools`
/// entry is.
pub fn tool_choice_to_responses_wire(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Mode(mode) => tool_choice_mode(*mode),
        ToolChoice::Function(function) => json!({
            "type": "function",
            "name": encode_tool_name(&function.function_id),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_choice_maps_onto_both_api_shapes() {
        for (choice, mode) in [
            (ToolChoice::AUTO, "auto"),
            (ToolChoice::NONE, "none"),
            (ToolChoice::REQUIRED, "required"),
        ] {
            assert_eq!(tool_choice_to_wire(&choice), json!(mode));
            assert_eq!(tool_choice_to_responses_wire(&choice), json!(mode));
        }
        let named = ToolChoice::function("agent::call");
        assert_eq!(
            tool_choice_to_wire(&named),
            json!({ "type": "function", "function": { "name": "agent__call" } })
        );
        assert_eq!(
            tool_choice_to_responses_wire(&named),
            json!({ "type": "function", "name": "agent__call" })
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
        assert!(functions_to_responses_wire(&[]).is_empty());
    }

    #[test]
    fn responses_shape_has_flat_function_fields() {
        let tools = vec![AgentFunction {
            name: "agent::call".into(),
            description: "Invoke an iii function".into(),
            parameters: json!({ "type": "object" }),
            label: None,
            execution_mode: None,
        }];
        let wire = functions_to_responses_wire(&tools);
        assert_eq!(wire[0]["type"], "function");
        assert_eq!(wire[0]["name"], "agent__call");
        assert!(wire[0].get("function").is_none());
    }
}
