//! What a row of a provider's own model list says about the model, whichever of
//! the common spellings it uses. More and more lists carry a model's name,
//! limits and effort levels beside its id (DeepSeek, xAI, Kimi, OpenCode,
//! OpenRouter, Copilot). A worker's table is only for what its list leaves
//! open: [`read`] goes over it, so a new model needs no edit and no release.
use serde_json::Value;

use crate::types::model::{Model, ReasoningEffort};

const NAME: &[&str] = &["/display_name", "/name"];
const WINDOW: &[&str] = &[
    "/context_length",
    "/context_window",
    "/max_model_len",
    "/limit/context",
];
const OUTPUT: &[&str] = &[
    "/max_output_tokens",
    "/max_completion_tokens",
    "/top_provider/max_completion_tokens",
    "/limit/output",
];
const INPUT: &[&str] = &["/limit/input"];
const EFFORTS: &[&str] = &[
    "/effort/supported_levels",
    "/capabilities/reasoning_effort",
    "/capabilities/reasoning/effort",
    "/capabilities/supports/reasoning_effort",
    "/reasoning/supported_efforts",
];
const DEFAULT_EFFORT: &[&str] = &[
    "/effort/default_level",
    "/capabilities/default_reasoning_effort",
    "/capabilities/reasoning/default/value",
    "/reasoning/default_effort",
];
const REASONS: &[&str] = &["/supports_reasoning", "/capabilities/reasoning/supported"];
const TOOLS: &[&str] = &["/supports_tools", "/capabilities/tools/supported"];
const STRUCTURED: &[&str] = &["/capabilities/structured_output"];
const IMAGES: &[&str] = &["/supports_image_in", "/supports_image_input"];
const MODALITIES: &[&str] = &[
    "/input_modalities",
    "/modalities/input",
    "/architecture/input_modalities",
];

/// A reply is planned with this much where a list names (nearly) the whole
/// window as the most a model may write: the conversation needs the room.
const PLANNED_OUTPUT: u64 = 131_072;

/// The first of `paths` that `read` makes something of.
fn first<'a, T>(row: &'a Value, paths: &[&str], read: fn(&'a Value) -> Option<T>) -> Option<T> {
    paths.iter().find_map(|path| read(row.pointer(path)?))
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().filter(|number| *number > 0)
}

fn text(value: &Value) -> Option<&str> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then_some(text)
}

/// A list of levels; an empty one says that there are none.
fn levels(value: &Value) -> Option<Vec<ReasoningEffort>> {
    let level = |value: &Value| {
        let named = ["effort", "value", "id"];
        let id = text(value).or_else(|| named.iter().find_map(|key| text(value.get(key)?)))?;
        Some(ReasoningEffort {
            effort: id.to_string(),
            description: value.get("description").and_then(text).map(str::to_string),
            default: false,
        })
    };
    Some(value.as_array()?.iter().filter_map(level).collect())
}

/// The effort levels `row` lists, its default marked; `None` when it does not
/// say. They are taken as they are, also one nobody here has heard of.
pub fn efforts(row: &Value) -> Option<Vec<ReasoningEffort>> {
    let mut efforts = first(row, EFFORTS, levels)?;
    let own = first(row, DEFAULT_EFFORT, text);
    for effort in &mut efforts {
        effort.default = own == Some(effort.effort.as_str());
    }
    Some(efforts)
}

/// Writes what `row` says over `model`; what it leaves open stays.
pub fn read(model: &mut Model, row: &Value) {
    if let Some(name) = first(row, NAME, text).filter(|name| *name != model.id) {
        model.display_name = Some(name.to_string());
    }
    if let Some(window) = first(row, WINDOW, number) {
        model.context_window = window;
        if model.max_output_tokens >= window {
            model.max_output_tokens = (window / 2).max(1);
        }
    }
    if let Some(output) = first(row, OUTPUT, number) {
        let half = (model.context_window / 2).max(1);
        model.max_output_tokens = match output <= half {
            true => output,
            false => half.min(PLANNED_OUTPUT),
        };
    }
    if let Some(input) = first(row, INPUT, number) {
        model.input_limit = Some(input);
    }
    // A row that describes its reasoning and names no level has none to pick.
    let none = || {
        row.pointer("/capabilities/reasoning/supported")
            .map(|_| Vec::new())
    };
    let efforts = efforts(row).or_else(none);
    let names = efforts.as_ref().is_some_and(|efforts| !efforts.is_empty());
    if let Some(efforts) = efforts {
        let has = |name: &str| efforts.iter().any(|level| level.effort == name);
        model.supports_xhigh = Some(has("xhigh"));
        model.supports_thinking_off = Some(has("none"));
        model.reasoning_efforts = Some(efforts);
    }
    if names {
        model.supports_thinking = Some(true);
    } else if let Some(reasons) = first(row, REASONS, Value::as_bool)
        // A bare yes would offer levels the model may not take. Those that do
        // take some are in the router's model file.
        && (!reasons || model.reasoning_efforts.is_some())
    {
        model.supports_thinking = Some(reasons);
    }
    if let Some(tools) = first(row, TOOLS, Value::as_bool) {
        model.supports_tools = Some(tools);
    }
    if let Some(structured) = first(row, STRUCTURED, Value::as_bool) {
        model.supports_structured_output = Some(structured);
    }
    let takes_images = |value: &Value| {
        let kinds = value.as_array()?;
        let image = |kind: &Value| kind.as_str().is_some_and(|kind| kind.starts_with("image"));
        Some(kinds.iter().any(image))
    };
    let images = first(row, IMAGES, Value::as_bool);
    if let Some(images) = images.or_else(|| first(row, MODALITIES, takes_images)) {
        model.supports_vision = Some(images);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model() -> Model {
        serde_json::from_value(json!({
            "id": "m", "provider": "p", "display_name": "From the table",
            "context_window": 1000, "max_output_tokens": 100,
            "supports_vision": true, "reasoning_efforts": [{ "effort": "low" }],
        }))
        .unwrap()
    }

    fn after(row: Value) -> Model {
        let mut model = model();
        read(&mut model, &row);
        model
    }

    fn named(model: &Model) -> Vec<(&str, bool)> {
        let efforts = model.reasoning_efforts.iter().flatten();
        efforts.map(|e| (e.effort.as_str(), e.default)).collect()
    }

    // Prevents: a table here going over what the provider says. `warp` is a
    // level nobody knows.
    #[test]
    fn every_spelling_a_provider_uses_is_read() {
        let deepseek = json!({ "id": "m", "name": "Model M", "context_window": 1_048_576,
            "max_output_tokens": 393_216, "input_modalities": ["text", "image"],
            "effort": { "supported_levels": ["low", "warp"], "default_level": "warp" } });
        let xai = json!({ "id": "m", "context_length": 256_000, "capabilities":
            { "reasoning_effort": ["low", "warp"], "default_reasoning_effort": "warp" } });
        let opencode = json!({ "id": "m", "name": "Model M", "limit": { "context": 1_050_000, "input": 922_000, "output": 128_000 },
            "modalities": { "input": ["text", "image/png"] },
            "capabilities": { "tools": { "supported": true }, "structured_output": true, "reasoning":
                { "supported": true, "effort": ["low", "warp"], "default": { "type": "effort", "value": "warp" } } } });
        let openrouter = json!({ "id": "m", "context_length": 256_000, "reasoning":
            { "supported_efforts": ["low", "warp"], "default_effort": "warp" } });
        for row in [&deepseek, &xai, &opencode, &openrouter] {
            let model = after(row.clone());
            assert_eq!(named(&model), [("low", false), ("warp", true)], "{row}");
            assert_eq!(model.supports_thinking, Some(true), "{row}");
            assert_eq!(model.supports_thinking_off, Some(false), "{row}");
        }
        let read = after(deepseek);
        assert_eq!(read.display_name.as_deref(), Some("Model M"));
        assert_eq!(
            (read.context_window, read.max_output_tokens),
            (1_048_576, 393_216)
        );
        let read = after(opencode);
        assert_eq!(read.input_limit, Some(922_000));
        assert_eq!(read.supports_structured_output, Some(true));
        let kimi =
            after(json!({ "id": "m", "supports_image_in": false, "supports_reasoning": true }));
        assert_eq!(
            (kimi.supports_vision, kimi.supports_thinking),
            (Some(false), Some(true))
        );
        // Nobody named a level of this one.
        let mut open = Model {
            reasoning_efforts: None,
            ..model()
        };
        super::read(&mut open, &json!({ "supports_reasoning": true }));
        assert_eq!(open.supports_thinking, None);
        super::read(&mut open, &json!({ "supports_reasoning": false }));
        assert_eq!(open.supports_thinking, Some(false));
    }

    #[test]
    fn what_a_row_leaves_open_stays() {
        let bare = json!({ "id": "m", "object": "model", "name": "m", "context_length": 0 });
        assert_eq!(after(bare), model());
        // None at all is an answer too, and `none` is the switch for off.
        let none = after(json!({ "effort": { "supported_levels": [] } }));
        assert_eq!(none.reasoning_efforts, Some(Vec::new()));
        let alone = after(json!({ "capabilities": { "reasoning": { "supported": true } } }));
        assert_eq!(alone.supports_thinking, Some(true));
        assert_eq!(alone.reasoning_efforts, Some(Vec::new()));
        let off = after(json!({ "capabilities": { "reasoning_effort": ["none", "high"] } }));
        assert_eq!(off.supports_thinking_off, Some(true));
    }

    // Prevents: half a conversation cut to keep room for a reply nobody writes.
    #[test]
    fn a_list_that_names_the_whole_window_as_output_leaves_room() {
        let row = json!({ "limit": { "context": 1_048_576, "output": 1_048_576 } });
        assert_eq!(after(row).max_output_tokens, PLANNED_OUTPUT);
        let small = json!({ "context_length": 8000, "max_output_tokens": 8000 });
        assert_eq!(after(small).max_output_tokens, 4000);
        let window_alone = json!({ "max_model_len": 80 });
        assert_eq!(after(window_alone).max_output_tokens, 40);
        let roomy = json!({ "max_model_len": 200 });
        assert_eq!(after(roomy).max_output_tokens, 100);
    }
}
