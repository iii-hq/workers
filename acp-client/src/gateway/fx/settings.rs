//! The three gateway connections in one fx profile. Preserve the order
//! within permission rules and the gateway's order of effort levels.
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read};
use std::path::PathBuf;

use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::value::{RawValue, to_raw_value};
use serde_json::{Value, json};

use super::super::{Model, Speaks, WORD};

const BYTES: usize = 64 * 1024;
const MODELS: usize = 256;
const LEVELS: usize = 16;
type Object = BTreeMap<String, Box<RawValue>>;

pub(super) fn profile(env: &BTreeMap<String, String>) -> Option<PathBuf> {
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

/// Keep the person's behavior and permission rules, including workspace
/// overrides. A lasting profile must not inherit endpoints, credentials,
/// saved routes or models, even inside a workspace.
fn preferences(mut settings: Object) -> Result<Object, String> {
    let workspaces = settings.remove("workspaces");
    let retain = |obj: &mut Object| {
        obj.retain(|name, _| {
            matches!(
                name.as_str(),
                "additional_directories"
                    | "auto_compact_percent"
                    | "auto_upgrade"
                    | "cache_warming"
                    | "collapse_tool_calls"
                    | "context"
                    | "context_limits"
                    | "disabledMcpjsonServers"
                    | "effort"
                    | "enableAllProjectMcpServers"
                    | "enabledMcpjsonServers"
                    | "env_allow"
                    | "experimental"
                    | "fast_mode"
                    | "fast_mode_model_bound"
                    | "first_call_tool_choice"
                    | "max_agent_steps"
                    | "max_tool_result_bytes"
                    | "message_background"
                    | "notifications"
                    | "permission"
                    | "permission_mode"
                    | "prompt_history"
                    | "rex_resume_rule"
                    | "rex_session_rename"
                    | "sandbox_project"
                    | "sandbox_team"
                    | "session_titles"
                    | "skill_match_fuzzy"
                    | "skill_symlink_authorities"
                    | "slash_menu_categories"
                    | "sound"
                    | "statusLine"
                    | "status_line"
                    | "theme"
                    | "tool_placement"
                    | "ultrafast_mode"
                    | "update_channel"
                    | "yolo_acknowledged"
            )
        })
    };
    retain(&mut settings);
    if let Some(raw) = workspaces {
        let mut overrides: BTreeMap<String, Object> = serde_json::from_str(raw.get())
            .map_err(|_| "fx's workspace settings are no object.")?;
        overrides.values_mut().for_each(retain);
        settings.insert(
            "workspaces".into(),
            to_raw_value(&overrides).map_err(|e| e.to_string())?,
        );
    }
    Ok(settings)
}

pub(super) fn name(speaks: Speaks) -> &'static str {
    match speaks {
        Speaks::Chat => "iii-gateway-chat",
        Speaks::Responses => "iii-gateway-responses",
        Speaks::Messages => "iii-gateway-messages",
    }
}

#[derive(serde::Serialize)]
struct Provider {
    protocol: &'static str,
    base_url: String,
    auth: Value,
    model_metadata: Object,
}

impl Provider {
    fn new(url: &str, speaks: Speaks) -> Self {
        let protocol = match speaks {
            Speaks::Chat => "openai-chat-completions",
            Speaks::Responses => "openai-responses",
            Speaks::Messages => "anthropic-messages",
        };
        Self {
            protocol,
            base_url: format!("{url}/v1"),
            auth: json!({"type":"bearer","env":WORD}),
            model_metadata: Object::new(),
        }
    }
}

pub(super) struct Profile {
    pub text: String,
    pub models: Vec<Model>,
}

/// fx switches to a configured connection only when `models` gives it a
/// starting model. Count those ids and all three connections in the one file.
pub(super) fn build(
    env: &BTreeMap<String, String>,
    url: &str,
    models: &[Model],
) -> Result<Profile, String> {
    let mut settings = preferences(read(env)?)?;
    let failed = |e: serde_json::Error| e.to_string();
    let mut providers: BTreeMap<&str, Provider> = BTreeMap::new();
    let mut defaults = BTreeMap::new();
    let mut write = |providers: &BTreeMap<&str, Provider>,
                     defaults: &BTreeMap<&str, &str>|
     -> Result<String, String> {
        settings.insert("providers".into(), to_raw_value(providers).map_err(failed)?);
        settings.insert("models".into(), to_raw_value(defaults).map_err(failed)?);
        serde_json::to_string(&settings).map_err(failed)
    };
    let mut size = write(&providers, &defaults)?.len();
    let mut candidates: Vec<_> = models.iter().collect();
    candidates.sort_by(|a, b| a.id.cmp(&b.id));
    let mut kept: Vec<Model> = Vec::new();
    for model in candidates {
        let key = name(model.speaks);
        if providers
            .get(key)
            .is_some_and(|p| p.model_metadata.len() == MODELS)
            || kept.last().is_some_and(|last| last.id == model.id)
        {
            continue;
        }
        let Some(row) = metadata(model) else { continue };
        let quoted = serde_json::to_string(&model.id).map_err(failed)?.len();
        let mut extra = quoted + 1 + row.get().len();
        let separator = usize::from(!providers.is_empty());
        let provider = match providers.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                let provider = Provider::new(url, model.speaks);
                // The same quoted name and colon in both maps, plus the two values.
                extra += 2 * (key.len() + 3 + separator)
                    + serde_json::to_vec(&provider).map_err(failed)?.len()
                    + quoted;
                if size + extra > BYTES {
                    continue;
                }
                defaults.insert(key, model.id.as_str());
                entry.insert(provider)
            }
            std::collections::btree_map::Entry::Occupied(entry) => {
                extra += 1; // comma between models
                if size + extra > BYTES {
                    continue;
                }
                entry.into_mut()
            }
        };
        provider.model_metadata.insert(model.id.clone(), row);
        size += extra;
        kept.push(model.clone());
    }
    let omitted = models.len() - kept.len();
    if omitted > 0 {
        tracing::warn!(
            omitted,
            "gateway models left out of fx: incomplete limits or more than fx takes (256 models, 64 KiB, 16 efforts)"
        );
    }
    if kept.is_empty() {
        return Err("No gateway model fits in fx's settings.".into());
    }
    let text = write(&providers, &defaults)?;
    debug_assert_eq!(text.len(), size);
    Ok(Profile { text, models: kept })
}

#[cfg(test)]
mod tests;
