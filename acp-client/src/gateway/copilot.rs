//! Copilot reads one providers file. apiKeyCommand resolves the word anew
//! for each request and disables automatic provider model discovery.
use std::path::Path;

use serde_json::json;

use super::profile::{Env, Kind, Pinned, program};
use super::{Model, Speaks, WORD, files};

static PROFILE: Kind = Kind {
    name: "copilot",
    matches: |entry| cfg!(unix) && program(entry, "copilot") && entry.args == ["--acp"],
    prepare,
    launch,
    provider: None,
    temporary_probe: true,
    check_efforts: true,
    mode_env: None,
    access: super::profile::Access::Full,
    per_chat: true,
    gemini: false,
    acp_id: |m| format!("{}/{}", provider(m.speaks), m.id),
};

pub(super) static START: Pinned = Pinned {
    kind: &PROFILE,
    args: |_, id| vec!["--model".into(), id.into()],
    by_mode: false,
};

fn provider(speaks: Speaks) -> &'static str {
    match speaks {
        Speaks::Chat => "iii-chat",
        Speaks::Responses => "iii-responses",
        Speaks::Messages => "iii-messages",
    }
}

fn launch(env: &mut Env, home: String, _: &Model, _: &str) {
    env.retain(|k, _| !k.starts_with("COPILOT_PROVIDER_"));
    env.insert(
        "COPILOT_PROVIDERS_CONFIG".into(),
        format!("{home}/providers.json"),
    );
    env.insert("COPILOT_HOME".into(), home);
    env.insert("COPILOT_OFFLINE".into(), "true".into());
    env.insert("OTEL_SDK_DISABLED".into(), "true".into());
}

fn prepare(home: &Path, env: &Env, url: &str, models: &[Model]) -> Result<Vec<Model>, String> {
    let mut models: Vec<_> = models
        .iter()
        .filter(|m| {
            !m.id.is_empty()
                && m.id.trim() == m.id
                && !m.id.contains(char::is_control)
                && m.window <= u64::from(u32::MAX)
                && m.room().is_some_and(|v| v > 0)
                && !m.id.starts_with('/')
                && !m.id.ends_with('/')
        })
        .cloned()
        .collect();
    // ACP lists these levels, but Copilot does not forward the selected
    // effort on the gateway's Anthropic Messages connection.
    for model in &mut models {
        if model.speaks == Speaks::Messages {
            model.efforts.clear();
            model.usual = None;
        }
    }
    let mut providers = Vec::new();
    for api in [Speaks::Chat, Speaks::Responses, Speaks::Messages] {
        if !models.iter().any(|m| m.speaks == api) {
            continue;
        }
        let mut row = json!({
            "name":provider(api), "type":"openai", "baseUrl":format!("{url}/v1"),
            "apiKeyCommand":format!("printf '%s' \"${WORD}\"")
        });
        match api {
            Speaks::Chat => row["wireApi"] = json!("completions"),
            Speaks::Responses => row["wireApi"] = json!("responses"),
            Speaks::Messages => {
                row["type"] = json!("anthropic");
                row["baseUrl"] = json!(url);
            }
        }
        providers.push(row);
    }
    let rows:Vec<_> = models.iter().map(|m| {
        let max = m.room().expect("a checked output limit");
        json!({
            "id":m.id, "wireModel":m.id, "provider":provider(m.speaks), "name":m.name,
            "maxPromptTokens":m.window-max, "maxContextWindowTokens":m.window,"maxOutputTokens":max,
            "capabilities":{"supports":{"vision":m.sees,"toolCalls":true,"streaming":true,"reasoning_effort":m.efforts}}
        })
    }).collect();
    let settings = json!({"providers":providers,"models":rows});
    let write = || -> std::io::Result<()> {
        files::directory(home, env.get("COPILOT_HOME").map(Path::new))?;
        files::replace(home, "settings.json", br#"{"autoUpdate":false}"#)?;
        files::replace(home, "providers.json", &serde_json::to_vec(&settings)?)
    };
    write().map_err(|e| e.to_string())?;
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_messages_loses_its_effort_choices() {
        let folder = tempfile::tempdir().unwrap();
        let models = [Speaks::Chat, Speaks::Responses, Speaks::Messages].map(|speaks| Model {
            id: provider(speaks).into(),
            speaks,
            ..super::super::profile::example()
        });
        let rows = prepare(folder.path(), &Env::new(), "http://127.0.0.1:9", &models).unwrap();
        assert_eq!(rows[..2], models[..2]);
        assert!(rows[2].efforts.is_empty());
        assert_eq!(rows[2].usual, None);
        let file = std::fs::read(folder.path().join("providers.json")).unwrap();
        let given: serde_json::Value = serde_json::from_slice(&file).unwrap();
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(
                given["models"][i]["capabilities"]["supports"]["reasoning_effort"],
                json!(row.efforts)
            );
        }
    }

    #[test]
    fn the_provider_reads_the_process_environment_and_uses_the_wire_id() {
        let folder = tempfile::tempdir().unwrap();
        let model = super::super::profile::example();
        let env = Env::from([(WORD.into(), "one-process-only".into())]);
        prepare(folder.path(), &env, "http://127.0.0.1:9", &[model]).unwrap();
        let file = std::fs::read_to_string(folder.path().join("providers.json")).unwrap();
        assert!(!file.contains("one-process-only"));
        let given: serde_json::Value = serde_json::from_str(&file).unwrap();
        assert_eq!(
            given["providers"][0]["apiKeyCommand"],
            "printf '%s' \"$III_GATEWAY_WORD\""
        );
        assert_eq!(given["models"][0]["wireModel"], "maker/example");
        assert_eq!(given["models"][0]["maxPromptTokens"], 120000);
        assert_eq!(
            given["models"][0]["capabilities"]["supports"]["vision"],
            true
        );
    }
}
