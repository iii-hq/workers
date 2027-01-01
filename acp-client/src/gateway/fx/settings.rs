//! Native fx reads connections only from its profile. Keep the person's
//! settings in their order within each value (including their effort lists).
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read};
use std::path::PathBuf;

use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::value::{RawValue, to_raw_value};
use serde_json::{Value, json};

use super::super::{Model, PROVIDER, Speaks, WORD};

const BYTES: usize = 64 * 1024;
const MODELS: usize = 256;
const LEVELS: usize = 16;
type Object = BTreeMap<String, Box<RawValue>>;

fn profile(env: &BTreeMap<String, String>) -> Option<PathBuf> {
    if let Some(root) = env.get("FX_HOME").filter(|root| !root.is_empty()) {
        return Some(PathBuf::from(root));
    }
    let home = env
        .get("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))?;
    Some(home.join(".fx"))
}

fn read(env: &BTreeMap<String, String>) -> Result<Object, String> {
    let Some(root) = profile(env) else {
        return Ok(Object::new());
    };
    if !root.is_absolute() {
        return Err("fx needs an absolute profile folder.".into());
    }
    let path = root.join("settings.json");
    let too_long = "fx's settings must be a regular file of at most 64 KiB.";
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Object::new()),
        other => other.map_err(|e| e.to_string())?,
    };
    if !meta.is_file() || meta.len() > BYTES as u64 {
        return Err(too_long.into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() > BYTES {
        return Err(too_long.into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "fx's settings are no JSON object.".into())
}

/// fx reads levels in declaration order. A JSON Value would sort them by name.
struct Efforts<'a>(&'a Model);

impl Serialize for Efforts<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        for level in &self.0.efforts {
            let fields = match self.0.speaks {
                Speaks::Chat => json!({"reasoning_effort":level}),
                Speaks::Responses => json!({"reasoning":{"effort":level}}),
                Speaks::Messages if level == "none" => json!({"thinking":{"type":"disabled"}}),
                Speaks::Messages => {
                    json!({"thinking":{"type":"adaptive"},"output_config":{"effort":level}})
                }
            };
            map.serialize_entry(level, &fields)?;
        }
        map.end()
    }
}

fn metadata(model: &Model) -> Option<Box<RawValue>> {
    let id = &model.id;
    if id.is_empty()
        || id.len() > 1024
        || id.trim() != id
        || id.bytes().any(|b| b.is_ascii_control())
        || model.window > u64::from(u32::MAX)
        || model.efforts.len() > LEVELS
    {
        return None;
    }
    let longest = model.longest.filter(|n| *n > 0 && *n < model.window)?;
    let mut row = Object::new();
    for (name, value) in [
        ("context_window", json!(model.window)),
        ("max_output_tokens", json!(longest)),
        ("supports_tool_use", Value::Bool(true)),
        ("supports_vision", Value::Bool(model.sees)),
    ] {
        row.insert(name.into(), to_raw_value(&value).ok()?);
    }
    if !model.efforts.is_empty() {
        row.insert(
            "reasoning_efforts".into(),
            to_raw_value(&Efforts(model)).ok()?,
        );
    }
    to_raw_value(&row).ok()
}

pub(super) struct Connection {
    pub text: String,
    pub models: Vec<Model>,
}

/// One connection per process: fx lists only the selected provider's models.
pub(super) fn connection(
    env: &BTreeMap<String, String>,
    url: &str,
    models: &[Model],
    speaks: Speaks,
) -> Result<Option<Connection>, String> {
    let mut settings = read(env)?;
    let mut providers: Object = match settings.get("providers") {
        None => Object::new(),
        Some(raw) => {
            serde_json::from_str(raw.get()).map_err(|_| "fx's providers are no object.")?
        }
    };
    if providers.len() >= 32 || providers.contains_key(PROVIDER) {
        return Err("fx has no place for another provider named iii-gateway.".into());
    }
    let protocol = match speaks {
        Speaks::Chat => "openai-chat-completions",
        Speaks::Responses => "openai-responses",
        Speaks::Messages => "anthropic-messages",
    };
    let mut provider = Object::new();
    let failed = |e: serde_json::Error| e.to_string();
    for (name, value) in [
        ("protocol", json!(protocol)),
        ("base_url", json!(format!("{url}/v1"))),
        ("auth", json!({"type":"bearer","env":WORD})),
    ] {
        provider.insert(name.into(), to_raw_value(&value).map_err(failed)?);
    }
    let mut write = |rows: &Object| -> Result<String, String> {
        provider.insert("model_metadata".into(), to_raw_value(rows).map_err(failed)?);
        providers.insert(PROVIDER.into(), to_raw_value(&provider).map_err(failed)?);
        settings.insert(
            "providers".into(),
            to_raw_value(&providers).map_err(failed)?,
        );
        serde_json::to_string(&settings).map_err(failed)
    };
    let mut rows = Object::new();
    let mut size = write(&rows)?.len();
    let mut candidates: Vec<_> = models.iter().filter(|m| m.speaks == speaks).collect();
    candidates.sort_by(|a, b| a.id.cmp(&b.id));
    let mut kept = Vec::new();
    for model in &candidates {
        if rows.len() == MODELS {
            break;
        }
        let Some(row) = metadata(model) else { continue };
        // Quoted id, colon, value, and a comma after the first row.
        let extra = serde_json::to_string(&model.id).map_err(failed)?.len()
            + 1
            + row.get().len()
            + usize::from(!rows.is_empty());
        if size + extra > BYTES || rows.contains_key(&model.id) {
            continue;
        }
        rows.insert(model.id.clone(), row);
        size += extra;
        kept.push((*model).clone());
    }
    let omitted = candidates.len() - kept.len();
    if omitted > 0 {
        tracing::warn!(
            omitted,
            protocol,
            "gateway models left out of fx: incomplete limits or more than fx takes (256 models, 64 KiB, 16 efforts)"
        );
    }
    if kept.is_empty() {
        return Ok(None);
    }
    let text = write(&rows)?;
    debug_assert_eq!(text.len(), size);
    Ok(Some(Connection { text, models: kept }))
}

#[cfg(test)]
mod tests;
