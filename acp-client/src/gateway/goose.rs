//! One custom provider file per connection. Goose reads the word named in
//! api_key_env at launch and keeps its own sessions under GOOSE_PATH_ROOT.
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use serde_json::json;

use super::{Model, Speaks, WORD, files};

type Env = BTreeMap<String, String>;

pub(super) static PROFILE: super::profile::Kind = super::profile::Kind {
    name: "goose",
    matches: |entry| crate::habits::Habits::of(entry).is_goose() && entry.args == ["acp"],
    prepare,
    launch,
    acp_id: |m| m.id.clone(),
    provider: Some(provider),
    temporary_probe: true,
    check_efforts: true,
    mode_env: Some("GOOSE_MODE"),
    access: super::profile::Access::Any,
    per_chat: false,
    gemini: false,
};

fn provider(speaks: Speaks) -> &'static str {
    match speaks {
        Speaks::Chat => "custom_iii_chat",
        Speaks::Responses => "custom_iii_responses",
        Speaks::Messages => "custom_iii_messages",
    }
}

fn launch(env: &mut Env, root: String, model: &Model, _: &str) {
    let connection = provider(model.speaks);
    let id = model.id.as_str();
    env.retain(|key, _| !key.eq_ignore_ascii_case("GOOSE_ADDITIONAL_CONFIG_FILES"));
    env.entry("GOOSE_MODE".into())
        .or_insert_with(|| "approve".into());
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

fn prepare(home: &Path, env: &Env, url: &str, models: &[Model]) -> Result<Vec<Model>, String> {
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
    // A second start waits until the first has renamed its temporary files.
    static WRITER: Mutex<()> = Mutex::new(());
    let _writer = WRITER
        .lock()
        .map_err(|_| io::Error::other("Goose could not refresh its profile."))?;
    files::directory(home, own)?;
    for name in [".agents", ".config"] {
        files::remove(&home.join(name))?;
    }
    let data = home.join("data");
    files::directory(&data, None)?;
    for name in [
        "model_catalog",
        "projects",
        "apps",
        "schedule.json",
        "scheduled_recipes",
    ] {
        files::remove(&data.join(name))?;
    }
    let state = home.join("state");
    files::directory(&state, None)?;
    files::remove(&state.join("github_recipes"))?;
    let config = home.join("config");
    files::directory(&config, None)?;
    files::replace(&config, "config.yaml", b"{}\n")?;
    for entry in fs::read_dir(&config)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), "config.yaml" | "custom_providers") {
            continue;
        }
        // A running Goose saves settings and permissions beside these files.
        if (name.ends_with(".lock") || name.ends_with(".tmp") || name.starts_with(".tmp"))
            && entry.file_type()?.is_file()
        {
            continue;
        }
        files::remove(&entry.path())?;
    }
    let dir = config.join("custom_providers");
    files::directory(&dir, None)?;
    let mut providers = Vec::new();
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
            continue;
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
        providers.push(dir.join(file));
    }
    for entry in fs::read_dir(&dir)? {
        let path = entry?.path();
        if !providers.contains(&path) {
            files::remove(&path)?;
        }
    }
    Ok(())
}
