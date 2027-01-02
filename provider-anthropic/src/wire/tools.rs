//! AgentFunction (iii function invocation schemas) → Anthropic `tools` array,
//! and the router's `tool_choice` → Anthropic's `tool_choice`.
use crate::errors::invalid_request;
use crate::wire::names::encode_tool_name;
use iii_sdk::errors::Error;
use llm_router::types::model::AgentFunction;
use llm_router::types::router::{ToolChoice, ToolChoiceMode};
use serde_json::{Value, json};

pub fn functions_to_wire(tools: &[AgentFunction]) -> Vec<Value> {
    tools
        .iter()
        .map(|t| {
            json!({
                "name": encode_tool_name(&t.name),
                "description": t.description,
                "input_schema": t.parameters,
                // Stream tool input incrementally instead of the default
                // server-side buffering, which goes ping-only silent for the
                // whole generation of a large input (measured: ~120s for a
                // ~4k-token input, one leading ~100B delta then a single
                // burst) — long enough to trip the router's 120s post-content
                // idle guard and kill a healthy stream. GA successor of the
                // fine-grained-tool-streaming-2025-05-14 beta header (which
                // some gateways now reject). Trade-off: the server no longer
                // buffers or validates the input, so it can arrive partial
                // (an early stop) or as invalid JSON on any stop, including a
                // normal tool_use one; degraded_arguments salvages it (marking
                // a syntax error `_invalid`) and the harness refuses to execute
                // it, telling the model what was wrong.
                "eager_input_streaming": true,
            })
        })
        .collect()
}

/// Messages API `tool_choice`: `required` is `any`, and a named function is
/// `tool` with the same encoded name its `tools` entry carries.
pub fn tool_choice_to_wire(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Mode(ToolChoiceMode::Auto) => json!({ "type": "auto" }),
        ToolChoice::Mode(ToolChoiceMode::None) => json!({ "type": "none" }),
        ToolChoice::Mode(ToolChoiceMode::Required) => json!({ "type": "any" }),
        ToolChoice::Function(function) => json!({
            "type": "tool",
            "name": encode_tool_name(&function.function_id),
        }),
    }
}

/// Refuses a forced call (`required`, a named function) on a model that
/// cannot take one, before any request is sent. Opus and Sonnet 5.5 and 5.6
/// and Fable / Mythos 5.1 and 5.2 refuse `any` and `tool` with a 400 whatever
/// the thinking setting, on the Messages API and count_tokens alike; sending
/// `auto` instead would drop the caller's forced call in silence. The
/// upstream API decides which thinking settings other models accept.
pub fn refuse_unforceable(choice: Option<&ToolChoice>, model: &str) -> Result<(), Error> {
    match choice {
        Some(choice)
            if choice.forces_call() && !crate::curated::supports_forced_tool_choice(model) =>
        {
            let asked = serde_json::to_string(choice).unwrap_or_default();
            Err(invalid_request(format!(
                "tool_choice {asked} cannot be honoured: {model} does not support forced tool use; send \"auto\" and ask for the call in the prompt"
            )))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_name_description_and_schema() {
        let tools = vec![AgentFunction {
            name: "agent::call".into(),
            description: "Invoke an iii function".into(),
            parameters: json!({ "type": "object", "properties": { "id": { "type": "string" } } }),
            label: None,
            execution_mode: None,
        }];
        let wire = functions_to_wire(&tools);
        assert_eq!(wire.len(), 1);
        assert_eq!(wire[0]["name"], "agent__call");
        assert_eq!(wire[0]["description"], "Invoke an iii function");
        assert_eq!(wire[0]["input_schema"]["type"], "object");
        // Incremental tool-input streaming: without it, large inputs are
        // server-buffered into a ping-only silence that trips the router's
        // idle guard.
        assert_eq!(wire[0]["eager_input_streaming"], true);
        assert!(
            wire[0].get("label").is_none(),
            "label/execution_mode are iii-side only"
        );
    }

    #[test]
    fn empty_input_yields_empty_array() {
        assert!(functions_to_wire(&[]).is_empty());
    }

    #[test]
    fn tool_choice_maps_onto_the_messages_api_shape() {
        assert_eq!(
            tool_choice_to_wire(&ToolChoice::AUTO),
            json!({ "type": "auto" })
        );
        assert_eq!(
            tool_choice_to_wire(&ToolChoice::NONE),
            json!({ "type": "none" })
        );
        assert_eq!(
            tool_choice_to_wire(&ToolChoice::REQUIRED),
            json!({ "type": "any" })
        );
        // the same encoded name the tools entry carries
        assert_eq!(
            tool_choice_to_wire(&ToolChoice::function("agent::call")),
            json!({ "type": "tool", "name": "agent__call" })
        );
    }

    #[test]
    fn a_forced_choice_is_refused_on_models_that_refuse_it() {
        for model in [
            "claude-opus-5-5",
            "claude-opus-5-6",
            "claude-sonnet-5-5",
            "claude-sonnet-5-6",
            "claude-fable-5-1",
            "claude-fable-5-2",
            "claude-mythos-5-1",
            "claude-mythos-5-2",
            "anthropic/claude-opus-5-5",
            // Dated snapshots and gateway forms of a refusing family.
            "claude-fable-5-2-20261201",
            "claude-opus-5-5-20260901",
            "us.anthropic.claude-sonnet-5-5-v1:0",
            "anthropic.claude-opus-5-5-20260901-v1:0",
            "claude-opus-5-5@20260901",
            "Claude-Opus-5-5",
            "claude-opus-5-6-20261201",
            "claude-sonnet-5-6@20261201",
            "global.anthropic.claude-opus-5-6",
            "us.anthropic.claude-sonnet-5-6-20261201-v1:0",
            // The dotted spelling some gateways use.
            "anthropic/claude-opus-5.5",
            "anthropic/claude-sonnet-5.5",
            "anthropic/claude-fable-5.1",
            "anthropic/claude-fable-5.2",
            "anthropic/claude-mythos-5.1",
            "anthropic/claude-mythos-5.2",
            "anthropic/claude-opus-5.6",
            "anthropic/claude-sonnet-5.6-20261201",
            "Claude-Sonnet-5.6",
        ] {
            for choice in [ToolChoice::REQUIRED, ToolChoice::function("todo::add")] {
                match refuse_unforceable(Some(&choice), model) {
                    Err(Error::Remote { code, message, .. }) => {
                        assert_eq!(code, "provider/invalid_request", "{model}");
                        assert!(message.contains(model), "{message}");
                    }
                    other => panic!("{model}: expected a refusal, got {other:?}"),
                }
            }
            // auto and none were never forced: sent as asked
            for choice in [ToolChoice::AUTO, ToolChoice::NONE] {
                assert!(refuse_unforceable(Some(&choice), model).is_ok(), "{model}");
            }
        }
        assert!(refuse_unforceable(None, "claude-opus-5-5").is_ok());
    }

    #[test]
    fn models_that_take_a_forced_choice_get_it_as_asked() {
        for model in [
            "claude-opus-5",
            "claude-sonnet-5",
            "claude-fable-5",
            "claude-haiku-5-5",
            "claude-opus-4-8",
            "claude-sonnet-4-6",
            "claude-haiku-4-5-20251001",
            // A dated Fable or Mythos 5 is not 5.2, whatever its date starts
            // with, and an unknown version is left to Anthropic.
            "claude-fable-5-20261101",
            "claude-mythos-5-20261101",
            "anthropic.claude-fable-5-20261101-v1:0",
            "claude-fable-5@20261101",
            "claude-fable-5-20",
            // A context size is not a version.
            "claude-fable-5-1m",
            "claude-mythos-5-1m",
            "claude-opus-5-55",
            "claude-opus-5-60",
            "claude-sonnet-5-60",
            "anthropic/claude-opus-5.60",
            "anthropic/claude-sonnet-5.60",
            "claude-opus-5-7",
            "claude-sonnet-5.7",
            "anthropic/claude-fable-5.20",
            "anthropic/claude-opus-4.8",
            "claude-opus-6",
            "claude-opus-5-20261201",
            "claude-sonnet-5@20261201",
            "claude-haiku-5-6",
        ] {
            for choice in [ToolChoice::REQUIRED, ToolChoice::function("todo::add")] {
                assert!(refuse_unforceable(Some(&choice), model).is_ok(), "{model}");
            }
        }
    }
}
