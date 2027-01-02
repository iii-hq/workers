//! One custom provider file per connection. Goose reads the word named in
//! api_key_env at launch and keeps its own sessions under GOOSE_PATH_ROOT.
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde_json::json;

use super::{Model, Speaks, WORD, files};

type Env = BTreeMap<String, String>;

pub(super) fn provider(speaks: Speaks) -> &'static str {
    match speaks {
        Speaks::Chat => "custom_iii_chat",
        Speaks::Responses => "custom_iii_responses",
        Speaks::Messages => "custom_iii_messages",
    }
}

pub(super) fn launch(env: &mut Env, root: String, connection: &str, id: &str) {
    env.retain(|key, _| !key.eq_ignore_ascii_case("GOOSE_ADDITIONAL_CONFIG_FILES"));
    for (name, value) in [
        ("GOOSE_PATH_ROOT", root.as_str()),
        ("GOOSE_DISABLE_KEYRING", "1"),
        ("GOOSE_PROVIDER", connection),
        ("GOOSE_MODEL", id),
    ] {
        if cfg!(windows) {
            env.retain(|k, _| !k.eq_ignore_ascii_case(name));
        }
        env.insert(name.into(), value.into());
    }
}

pub(super) fn prepare(
    home: &Path,
    env: &Env,
    url: &str,
    models: &[Model],
) -> Result<Vec<Model>, String> {
    if !home.is_absolute() {
        return Err("Goose needs an absolute gateway folder.".into());
    }
    let own = env.get("GOOSE_PATH_ROOT").map(Path::new);
    let models: Vec<_> = models
        .iter()
        .filter(|m| !m.id.is_empty() && m.id.trim() == m.id && !m.id.contains(char::is_control))
        .cloned()
        .collect();
    write(home, own, url, &models).map_err(|e| e.to_string())?;
    Ok(models)
}

fn write(home: &Path, own: Option<&Path>, url: &str, models: &[Model]) -> io::Result<()> {
    files::directory(home, own)?;
    let config = home.join("config");
    files::directory(&config, None)?;
    let dir = config.join("custom_providers");
    files::directory(&dir, None)?;
    for speaks in [Speaks::Chat, Speaks::Responses, Speaks::Messages] {
        let name = provider(speaks);
        let file = format!("{name}.json");
        let rows: Vec<_> = models
            .iter()
            .filter(|m| m.speaks == speaks)
            .map(|m| {
                json!({"name":m.id,"context_limit":m.window,"supports_vision":m.sees,
                "reasoning":!m.efforts.is_empty()})
            })
            .collect();
        if rows.is_empty() {
            match fs::remove_file(dir.join(file)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => continue,
            }
        }
        // Goose treats the usual v1/chat/completions as a hint to choose
        // Responses by model name. Its versionless path always means Chat.
        let (engine, path) = match speaks {
            Speaks::Chat => ("openai", "chat/completions"),
            Speaks::Responses => ("openai", "v1/responses"),
            Speaks::Messages => ("anthropic", "v1/messages"),
        };
        let settings = json!({
            "name":name, "display_name":name, "engine":engine, "base_url":url,
            "base_path":path, "api_key_env":WORD, "dynamic_models":false,
            "skip_canonical_filtering":true, "supports_streaming":true, "models":rows
        });
        files::replace(&dir, &file, &serde_json::to_vec(&settings)?)?;
    }
    Ok(())
}
