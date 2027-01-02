//! Cline locks its provider when CLINE_PROVIDER is present. A new process
//! loads the same session with the new provider and model.
use std::path::Path;

use serde_json::json;

use super::profile::{Access, Asking, Env, Kind, program};
use super::{Model, Speaks, WORD, files};

pub(super) static PROFILE: Kind = Kind {
    access: Access::Confirm(Asking {
        mode: "act",
        stricter: &["plan"],
        args: &["--auto-approve", "false"],
        variable: None,
        disable: Some("auto_approve"),
    }),
    provider: Some(provider),
    ..Kind::isolated(
        "cline",
        |entry| program(entry, "cline") && entry.args == ["--acp"],
        prepare,
        launch,
    )
};

fn provider(speaks: Speaks) -> &'static str {
    match speaks {
        Speaks::Chat => "iii-chat",
        Speaks::Responses => "iii-responses",
        Speaks::Messages => "iii-messages",
    }
}

fn launch(env: &mut Env, root: String, model: &Model, _: &str) {
    let word = env[WORD].clone();
    env.retain(|name, _| !name.to_ascii_uppercase().starts_with("CLINE_"));
    env.insert(
        "CLINE_PROVIDER_SETTINGS_PATH".into(),
        format!("{root}/providers.json"),
    );
    env.insert("CLINE_DIR".into(), root);
    env.insert("CLINE_PROVIDER".into(), provider(model.speaks).into());
    env.insert("CLINE_API_KEY".into(), word);
    env.insert("CLINE_MODEL".into(), model.id.clone());
    env.insert("CLINE_TELEMETRY_DISABLED".into(), "1".into());
    env.insert("CLINE_NO_AUTO_UPDATE".into(), "1".into());
    env.insert("OTEL_TELEMETRY_ENABLED".into(), "false".into());
}

fn prepare(home: &Path, env: &Env, url: &str, models: &[Model]) -> Result<Vec<Model>, String> {
    for key in [
        "CLINE_DIR",
        "CLINE_DATA_DIR",
        "CLINE_PROVIDER_SETTINGS_PATH",
    ] {
        files::directory(home, env.get(key).map(Path::new)).map_err(|e| e.to_string())?;
    }
    let mut settings = json!({"version":1,"modes":{},"providers":{}});
    let mut registry = json!({"version":1,"providers":{}});
    let mut out = Vec::new();
    for model in models {
        let Some(room) = model.room() else { continue };
        let name = provider(model.speaks);
        let (protocol, client) = match model.speaks {
            Speaks::Chat => ("openai-chat", "openai-compatible"),
            Speaks::Responses => ("openai-responses", "openai"),
            Speaks::Messages => ("anthropic", "anthropic"),
        };
        if settings["providers"].get(name).is_none() {
            let base = format!("{url}/v1");
            settings["providers"][name] = json!({"updatedAt":"1970-01-01T00:00:00Z","settings":{
                "provider":name,"model":model.id,"baseUrl":base,"protocol":protocol,"client":client,
                "modelCatalog":{"loadLatestOnInit":false,"loadPrivateOnAuth":false,"includeClineCloudModels":false}
            }});
            registry["providers"][name] = json!({"provider":{
                "name":name,"defaultModelId":model.id,"baseUrl":base,"protocol":protocol,
                "client":client,"capabilities":["streaming","tools"]
            },"models":{}});
        }
        registry["providers"][name]["models"][&model.id] = json!({
            "id":model.id,"name":model.name,"contextWindow":model.window,"maxTokens":room,
            "maxInputTokens":model.window-room,"capabilities":["streaming","tools"],
            "supportsVision":false,"supportsReasoning":false
        });
        // ACP extracts just the text blocks, and thinking is a CLI flag.
        out.push(Model {
            sees: false,
            efforts: Vec::new(),
            usual: None,
            ..model.clone()
        });
    }
    for (name, data) in [("providers.json", settings), ("models.json", registry)] {
        files::replace(home, name, data.to_string().as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(out)
}
