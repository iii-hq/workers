//! Vibe's generic adapters append /chat/completions, /responses or /v1/messages.
use std::path::Path;

use serde_json::json;

use super::profile::{Access, Asking, Env, Kind, program};
use super::{Model, Speaks, WORD, files};

pub(super) static PROFILE: Kind = Kind {
    access: Access::Confirm(Asking {
        mode: "ask",
        stricter: &[],
        args: &[],
        variable: Some("VIBE_DEFAULT_APPROVAL_POLICY"),
        disable: None,
    }),
    ..Kind::isolated(
        "vibe",
        |e| program(e, "vibe-acp") && e.args.is_empty(),
        prepare,
        launch,
    )
};

fn launch(env: &mut Env, root: String, _: &Model, _: &str) {
    env.retain(|key, _| !key.to_ascii_uppercase().starts_with("VIBE_"));
    env.insert("VIBE_HOME".into(), root);
}

fn prepare(home: &Path, env: &Env, url: &str, models: &[Model]) -> Result<Vec<Model>, String> {
    files::directory(home, env.get("VIBE_HOME").map(Path::new)).map_err(|e| e.to_string())?;
    let providers = ["openai", "openai-responses", "anthropic"].map(|style| {
        let base = if style == "anthropic" {
            url.to_string()
        } else {
            format!("{url}/v1")
        };
        json!({"name":format!("iii-{style}"),"backend":"generic","api_style":style,
            "api_base":base,"api_key_env_var":WORD})
    });
    let mut out = Vec::new();
    let mut rows = Vec::new();
    for mut model in models.iter().cloned() {
        let Some(room) = model.room() else { continue };
        let provider = match model.speaks {
            Speaks::Chat => "iii-openai",
            Speaks::Responses => "iii-openai-responses",
            Speaks::Messages => "iii-anthropic",
        };
        // Vibe translates minimal to low and off to the provider's own switch.
        model
            .efforts
            .retain(|e| !matches!(e.as_str(), "none" | "minimal"));
        let thinking = model
            .usual
            .as_ref()
            .filter(|e| model.efforts.contains(e))
            .or_else(|| model.efforts.first())
            .map_or("off", String::as_str);
        rows.push(
            json!({"provider":provider,"name":model.id,"alias":model.id,"display_name":model.name,
            "max_context_length":model.window,"max_output_tokens":room,"supports_images":model.sees,
            "thinking_levels":model.efforts,"thinking":thinking}),
        );
        out.push(model);
    }
    if let Some(first) = out.first() {
        files::toml(
            home,
            &json!({"providers":providers,"models":rows,"active_model":first.id,
            "enable_model_catalog":false,"enable_builtin_models":false,"enable_update_checks":false,"enable_telemetry":false}),
        )?;
    }
    Ok(out)
}

#[test]
fn vibe_has_one_version_prefix_on_each_route_and_no_background_catalog() {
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
        config["providers"][0]["api_base"].as_str(),
        Some("http://127.0.0.1:9/v1")
    );
    assert_eq!(
        config["providers"][2]["api_base"].as_str(),
        Some("http://127.0.0.1:9")
    );
    assert_eq!(config["models"][3]["alias"].as_str(), Some("made/up"));
    assert_eq!(config["enable_model_catalog"].as_bool(), Some(false));
}
