//! Gemini CLI assigns this window to unknown model names. Until its compression
//! threshold has been exercised, a smaller model stays out of the list.
use std::path::Path;

use serde_json::json;

use super::profile::{Env, Kind, program};
use super::{Model, WORD, files};

const WINDOW: u64 = 1_048_576;

pub(super) static PROFILE: Kind = Kind {
    gemini: true,
    ..Kind::isolated(
        "gemini",
        |e| program(e, "gemini") && e.args == ["--acp"],
        prepare,
        launch,
    )
};

fn launch(env: &mut Env, root: String, model: &Model, url: &str) {
    let word = env[WORD].clone();
    env.retain(|key, _| {
        let name = key.to_ascii_uppercase();
        !(name.starts_with("GEMINI_") || name.starts_with("GOOGLE_"))
    });
    env.insert("GEMINI_CLI_HOME".into(), root);
    env.insert("GEMINI_API_KEY".into(), word);
    env.insert("GEMINI_MODEL".into(), model.id.clone());
    env.insert("GOOGLE_GEMINI_BASE_URL".into(), url.into());
    env.insert("GOOGLE_GENAI_API_VERSION".into(), "v1beta".into());
}

// Sent as a path after models/. The SDK treats two prefixes as resource names.
fn resource(id: &str) -> bool {
    !id.starts_with("models/")
        && !id.starts_with("tunedModels/")
        && !id.contains("..")
        && id.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._~".contains(&c))
        })
}

fn prepare(home: &Path, env: &Env, _: &str, models: &[Model]) -> Result<Vec<Model>, String> {
    let dir = home.join(".gemini");
    files::directory(home, env.get("GEMINI_CLI_HOME").map(Path::new)).map_err(|e| e.to_string())?;
    files::directory(&dir, None).map_err(|e| e.to_string())?;
    let mut definitions = json!({});
    let mut out = Vec::new();
    for model in models
        .iter()
        .filter(|m| m.window >= WINDOW && resource(&m.id))
    {
        definitions[&model.id] = json!({"displayName":model.name,"tier":"custom","isVisible":true});
        out.push(Model {
            window: WINDOW,
            efforts: Vec::new(),
            usual: None,
            ..model.clone()
        });
    }
    if let Some(first) = out.first() {
        let settings = json!({
            "security":{"auth":{"selectedType":"gateway"}},
            "general":{"enableAutoUpdate":false,"enableAutoUpdateNotification":false},
            "privacy":{"usageStatisticsEnabled":false},"telemetry":{"enabled":false},
            "experimental":{"dynamicModelConfiguration":true},
            "model":{"name":first.id},
            "modelConfigs":{"modelDefinitions":definitions,
                "customAliases":{"chat-compression-default":{"modelConfig":{"model":first.id}}}}
        });
        files::replace(&dir, "settings.json", settings.to_string().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(out)
}

#[test]
fn gemini_lists_only_models_that_fit_its_window_and_resource_format() {
    let home = tempfile::tempdir().unwrap();
    let mut models = super::tests::all();
    models[3].window = WINDOW + 1;
    let out = prepare(home.path(), &Env::new(), "http://127.0.0.1:9", &models).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, "made/up");
    assert_eq!(out[0].window, WINDOW);
    assert!(out[0].efforts.is_empty());
    let text = std::fs::read_to_string(home.path().join(".gemini/settings.json")).unwrap();
    let settings: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        settings["modelConfigs"]["modelDefinitions"]["made/up"]["isVisible"],
        true
    );
    assert!(!resource("models/other"));
    assert!(!resource("x:y"));
}
