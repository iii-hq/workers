//! The gateway's models as OpenCode 2 reads them, in the settings one process
//! gets through its environment.

use std::collections::BTreeMap;

use serde_json::value::{RawValue, to_raw_value};
use serde_json::{Map, Value, json};

use super::{Model, PROVIDER, Speaks, WORD};

fn package(speaks: Speaks) -> &'static str {
    match speaks {
        Speaks::Messages => "@opencode/ai/providers/anthropic-compatible",
        Speaks::Responses => "@opencode/ai/providers/openai",
        Speaks::Chat => "@opencode/ai/providers/openai-compatible",
    }
}

fn row(model: &Model) -> Value {
    let input: &[&str] = match model.sees {
        true => &["text", "image"],
        false => &["text"],
    };
    let mut limit = json!({ "context": model.window });
    if let Some(room) = model.room() {
        limit["output"] = json!(room);
    }
    let reasoning = match model.efforts.is_empty() {
        true => json!({ "supported": false }),
        false => json!({ "supported": true, "effort": model.efforts }),
    };
    let mut row = json!({
        "name": model.name,
        "package": package(model.speaks),
        "limit": limit,
        "capabilities": {
            "tools": true, "input": input, "output": ["text"], "reasoning": reasoning,
        },
    });
    // With no variant picked OpenCode names no effort, and a GPT then thinks
    // with all it has. Claude's own way has a default of its own.
    if let Some(usual) = &model.usual
        && model.speaks != Speaks::Messages
    {
        row["settings"] = json!({ "reasoningEffort": usual });
    }
    row
}

/// An object whose values stay as they were written: of the person's own rules
/// in them the last one that fits counts.
type AsWritten = BTreeMap<String, Box<RawValue>>;

/// `settings`, which a process would start with anyway, with the gateway's
/// models beside what stands there: the rules of a chat that asks, or the
/// person's own. They are asked at `url`, the relay's.
pub(crate) fn with_models(
    settings: Option<&str>,
    url: &str,
    models: &[Model],
) -> Result<String, String> {
    let rows: Map<String, Value> = models
        .iter()
        .map(|model| (model.id.clone(), row(model)))
        .collect();
    let ours = json!({
        "name": "Gateway",
        "package": package(Speaks::Chat),
        "env": [WORD],
        "settings": { "baseURL": format!("{url}/v1") },
        "models": rows,
    });
    add_provider(settings, Client::OpenCode, &ours)
}

pub(super) enum Client {
    OpenCode,
    Kilo,
}

pub(super) fn add_provider(
    settings: Option<&str>,
    client: Client,
    ours: &impl serde::Serialize,
) -> Result<String, String> {
    let (agent, field) = match client {
        Client::OpenCode => ("OpenCode", "providers"),
        Client::Kilo => ("Kilo", "provider"),
    };
    let failed = |error: serde_json::Error| error.to_string();
    let mut settings: AsWritten = match settings {
        None => AsWritten::new(),
        Some(text) => serde_json::from_str(text)
            .map_err(|_| format!("{agent}'s own settings are no plain JSON object."))?,
    };
    let mut providers: AsWritten = match settings.get(field) {
        None => AsWritten::new(),
        Some(own) => serde_json::from_str(own.get())
            .map_err(|_| format!("{agent}'s own providers are no object."))?,
    };
    if matches!(client, Client::Kilo) && providers.contains_key(PROVIDER) {
        return Err(format!("{agent} already has a provider called {PROVIDER}."));
    }
    providers.insert(PROVIDER.into(), to_raw_value(ours).map_err(failed)?);
    let providers = to_raw_value(&providers).map_err(failed)?;
    settings.insert(field.into(), providers);
    serde_json::to_string(&settings).map_err(failed)
}
