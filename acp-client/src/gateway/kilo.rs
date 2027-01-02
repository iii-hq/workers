//! Kilo takes a single provider with a protocol package on each model.
//! The first variant is the one ACP uses when nobody picked an effort.
use std::collections::BTreeMap;

use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::{Value, json};

use super::{Model, Speaks, WORD, opencode};

#[derive(Serialize)]
struct Provider<'a> {
    name: &'static str,
    npm: &'static str,
    options: Value,
    models: BTreeMap<&'a str, Row<'a>>,
}

#[derive(Serialize)]
struct Row<'a> {
    name: &'a str,
    provider: Value,
    limit: Value,
    tool_call: bool,
    attachment: bool,
    modalities: Value,
    reasoning: bool,
    variants: Variants<'a>,
}

struct Variants<'a>(&'a Model);

impl Serialize for Variants<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let model = self.0;
        let mut variants = serializer.serialize_map(Some(model.efforts.len()))?;
        let other = model
            .efforts
            .iter()
            .filter(|level| Some(*level) != model.usual.as_ref());
        for level in model.usual.iter().chain(other) {
            let fields = match model.speaks {
                Speaks::Messages if level == "none" => json!({"thinking":{"type":"disabled"}}),
                Speaks::Messages => json!({"thinking":{"type":"adaptive"},"effort":level}),
                Speaks::Responses => {
                    json!({"reasoningEffort":level,"include":["reasoning.encrypted_content"]})
                }
                Speaks::Chat => json!({"reasoningEffort":level}),
            };
            variants.serialize_entry(level, &fields)?;
        }
        variants.end()
    }
}

fn row(model: &Model) -> Option<(&str, Row<'_>)> {
    let package = match model.speaks {
        Speaks::Messages => "@ai-sdk/anthropic",
        Speaks::Responses => "@ai-sdk/openai",
        Speaks::Chat => "@ai-sdk/openai-compatible",
    };
    let input: &[&str] = if model.sees {
        &["text", "image"]
    } else {
        &["text"]
    };
    let output = model.room()?;
    Some((
        &model.id,
        Row {
            name: &model.name,
            provider: json!({"npm":package}),
            limit: json!({"context":model.window,"output":output}),
            tool_call: true,
            attachment: model.sees,
            modalities: json!({"input":input,"output":["text"]}),
            reasoning: !model.efforts.is_empty(),
            variants: Variants(model),
        },
    ))
}

pub(super) fn with_models(
    settings: Option<&str>,
    url: &str,
    models: &[Model],
) -> Result<String, String> {
    let ours = Provider {
        name: "Gateway",
        npm: "@ai-sdk/openai-compatible",
        options: json!({"baseURL":format!("{url}/v1"),"apiKey":format!("{{env:{WORD}}}")}),
        models: models.iter().filter_map(row).collect(),
    };
    if ours.models.is_empty() {
        return Err("The gateway lists no models with a longest answer for Kilo.".into());
    }
    opencode::add_provider(settings, opencode::Client::Kilo, &ours)
}
