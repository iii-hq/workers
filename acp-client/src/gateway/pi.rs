//! The gateway's models as pi reads them, from an extension of ours beside the
//! person's own folder: another folder would hide their sign-ins and chats.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use tempfile::TempDir;

use super::{LEVELS, Model, PROVIDER, Speaks};

/// The extension's file, for the arguments of pi.
pub(crate) const STARTS: &str = "III_PI_GATEWAY";
/// The list's file, for the extension.
const LIST: &str = "III_PI_MODELS";

/// Registers what stands in the file `III_PI_MODELS` names.
pub(crate) const EXTENSION: &str = include_str!("models.ts");

/// Those of `models` that answer pi.
pub(crate) fn takes(models: &[Model]) -> impl Iterator<Item = &Model> {
    models.iter().filter(|model| !model.antigravity)
}

fn row(url: &str, model: &Model) -> Value {
    let input: &[&str] = match model.sees {
        true => &["text", "image"],
        false => &["text"],
    };
    let (api, base) = match model.speaks {
        // It adds `/v1` itself.
        Speaks::Messages => ("anthropic-messages", url.to_string()),
        Speaks::Responses => ("openai-responses", format!("{url}/v1")),
        Speaks::Chat => ("openai-completions", format!("{url}/v1")),
    };
    let mut row = json!({
        "id": model.id,
        "name": model.name,
        "api": api,
        "baseUrl": base,
        "input": input,
        "reasoning": !model.efforts.is_empty(),
        "contextWindow": model.window,
        "maxTokens": model.room().unwrap_or(model.window / 4),
        // pi wants numbers, and the gateway names no prices.
        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
    });
    if !model.efforts.is_empty() {
        // `null` hides a level; one left out would be offered all the same.
        let levels: Map<String, Value> = LEVELS
            .iter()
            .map(|level| {
                let takes = model.efforts.iter().any(|effort| effort == level);
                let name = if *level == "none" { "off" } else { level };
                (
                    name.to_string(),
                    if takes { json!(level) } else { Value::Null },
                )
            })
            .collect();
        row["thinkingLevelMap"] = Value::Object(levels);
    }
    row
}

/// The file the extension reads: `word` is for the relay at `url` alone.
pub(crate) fn file(url: &str, word: &str, models: &[Model]) -> String {
    let rows: Vec<Value> = models.iter().map(|model| row(url, model)).collect();
    json!({
        "provider": PROVIDER,
        "baseUrl": format!("{url}/v1"),
        "apiKey": word,
        "api": "openai-completions",
        "models": rows,
    })
    .to_string()
}

/// Writes both files and points `env` at them; they go with the folder.
pub(crate) fn prepare(env: &mut BTreeMap<String, String>, list: &str) -> std::io::Result<TempDir> {
    let folder = crate::probe::temp_folder()?;
    let (starts, listed) = (
        folder.path().join("models.ts"),
        folder.path().join("models.json"),
    );
    std::fs::write(&starts, EXTENSION)?;
    std::fs::write(&listed, list)?;
    env.insert(STARTS.into(), starts.display().to_string());
    env.insert(LIST.into(), listed.display().to_string());
    Ok(folder)
}
