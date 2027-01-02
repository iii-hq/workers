//! Kimi Code 2 reads model aliases and providers from its TOML file.
//! Use the wire id as the alias, including any slash.
use std::path::Path;

use serde_json::json;

use super::profile::{Env, Kind, program};
use super::{Model, Speaks, WORD, files};

pub(super) static PROFILE: Kind = Kind::isolated(
    "kimi",
    |e| program(e, "kimi") && e.args == ["acp"],
    prepare,
    launch,
);

fn launch(env: &mut Env, root: String, _: &Model, _: &str) {
    env.retain(|key, _| !key.to_ascii_uppercase().starts_with("KIMI_"));
    env.insert("KIMI_CODE_HOME".into(), root.clone());
    // The earlier CLI has the same program name but a different config.
    env.insert("KIMI_SHARE_DIR".into(), root);
    env.insert("KIMI_CODE_NO_AUTO_UPDATE".into(), "1".into());
    env.insert("KIMI_CLI_NO_AUTO_UPDATE".into(), "1".into());
}

fn prepare(home: &Path, env: &Env, url: &str, models: &[Model]) -> Result<Vec<Model>, String> {
    files::directory(home, env.get("KIMI_CODE_HOME").map(Path::new)).map_err(|e| e.to_string())?;
    let mut config = json!({"telemetry":false,"providers":{},"models":{}});
    let mut out = Vec::new();
    for mut model in models.iter().cloned() {
        let Some(room) = model.room() else { continue };
        let (provider, protocol, base) = match model.speaks {
            Speaks::Chat => ("iii-chat", "openai", format!("{url}/v1")),
            Speaks::Responses => ("iii-responses", "openai_responses", format!("{url}/v1")),
            Speaks::Messages => ("iii-messages", "anthropic", url.to_string()),
        };
        config["providers"][provider] = json!({"type":protocol,"base_url":base,"api_key_env":WORD});
        let mut caps = vec!["tool_use"];
        if model.sees {
            caps.push("image_in");
        }
        let mut row = json!({"provider":provider,"model":model.id,"display_name":model.name,
            "max_context_size":model.window,"max_input_size":model.window-room,"max_output_size":room});
        model
            .efforts
            .retain(|e| matches!(e.as_str(), "low" | "medium" | "high" | "xhigh" | "max"));
        if !model.efforts.is_empty() {
            caps.push("thinking");
            row["support_efforts"] = json!(model.efforts);
            row["default_effort"] = json!(
                model
                    .usual
                    .as_ref()
                    .filter(|e| model.efforts.contains(e))
                    .unwrap_or(&model.efforts[0])
            );
            if model.speaks == Speaks::Messages {
                row["adaptive_thinking"] = json!(true);
            }
        }
        row["capabilities"] = json!(caps);
        config["models"][&model.id] = row;
        out.push(model);
    }
    if let Some(first) = out.first() {
        config["default_model"] = json!(first.id);
        files::toml(home, &config)?;
    }
    Ok(out)
}

#[test]
fn kimi_preserves_the_alias_and_reads_the_word_at_request_time() {
    let home = tempfile::tempdir().unwrap();
    prepare(
        home.path(),
        &Env::new(),
        "http://127.0.0.1:9",
        &super::tests::all(),
    )
    .unwrap();
    let text = std::fs::read_to_string(home.path().join("config.toml")).unwrap();
    let config: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(
        config["providers"]["iii-chat"]["api_key_env"].as_str(),
        Some(WORD)
    );
    assert_eq!(
        config["models"]["made/up"]["max_context_size"].as_integer(),
        Some(64000)
    );
    assert_eq!(
        config["providers"]["iii-responses"]["type"].as_str(),
        Some("openai_responses")
    );
    assert!(!text.contains("api_key ="));
}
