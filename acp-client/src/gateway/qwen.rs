//! The ACP selector includes the effective protocol. The HTTP model id does not.
use std::path::Path;

use serde_json::json;

use super::profile::{Access, Asking, Env, Kind, program};
use super::{Model, Speaks, WORD, files};

pub(super) static PROFILE: Kind = Kind {
    access: Access::Confirm(Asking {
        mode: "default",
        stricter: &[],
        args: &["--approval-mode", "default"],
        variable: None,
        disable: None,
    }),
    acp_id: |model| format!("{}({})", model.id, protocol(model.speaks)),
    ..Kind::isolated(
        "qwen",
        |e| {
            program(e, "qwen")
                && (e.args == ["--acp"] || e.args == ["--acp", "--experimental-skills"])
        },
        prepare,
        launch,
    )
};

fn protocol(speaks: Speaks) -> &'static str {
    match speaks {
        Speaks::Chat => "openai",
        Speaks::Responses => "openai-responses",
        Speaks::Messages => "anthropic",
    }
}

fn launch(env: &mut Env, root: String, _: &Model, _: &str) {
    env.retain(|key, _| {
        let upper = key.to_ascii_uppercase();
        !["QWEN_", "OPENAI_", "ANTHROPIC_"]
            .iter()
            .any(|p| upper.starts_with(*p))
    });
    env.insert("QWEN_HOME".into(), root);
}

fn prepare(home: &Path, env: &Env, url: &str, models: &[Model]) -> Result<Vec<Model>, String> {
    files::directory(home, env.get("QWEN_HOME").map(Path::new)).map_err(|e| e.to_string())?;
    let mut openai = Vec::new();
    let mut anthropic = Vec::new();
    let mut out = Vec::new();
    for mut model in models.iter().cloned() {
        let Some(room) = model.room() else { continue };
        let mut row = json!({"id":model.id,"name":model.name,"envKey":WORD,
            "generationConfig":{"contextWindowSize":model.window,"modalities":{"image":model.sees},
            "samplingParams":{"max_tokens":room}}});
        model
            .efforts
            .retain(|e| matches!(e.as_str(), "low" | "medium" | "high" | "xhigh" | "max"));
        model.usual = model
            .usual
            .filter(|e| model.efforts.contains(e))
            .or_else(|| model.efforts.first().cloned());
        if let Some(default) = &model.usual {
            let profile = match model.speaks {
                Speaks::Chat => "openai-effort",
                Speaks::Responses => "openai-reasoning",
                Speaks::Messages => "anthropic-adaptive",
            };
            row["capabilities"] = json!({"reasoning":{"profile":profile,"efforts":model.efforts,"defaultEffort":default}});
        }
        if model.speaks == Speaks::Messages {
            row["baseUrl"] = json!(url);
            anthropic.push(row);
        } else {
            row["baseUrl"] = json!(format!("{url}/v1"));
            row["wireApi"] = json!(if model.speaks == Speaks::Chat {
                "chat-completions"
            } else {
                "responses"
            });
            openai.push(row);
        }
        out.push(model);
    }
    if let Some(first) = out.first() {
        let auth = if first.speaks == Speaks::Messages {
            "anthropic"
        } else {
            "openai"
        };
        let settings = json!({
            "general":{"enableAutoUpdate":false},"privacy":{"usageStatisticsEnabled":false},
            "telemetry":{"enabled":false},"security":{"auth":{"selectedType":auth}},
            "model":{"name":first.id,"catalogRefresh":false},
            "modelProviders":{"openai":openai,"anthropic":anthropic}
        });
        files::replace(home, "settings.json", settings.to_string().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(out)
}

#[test]
fn qwen_distinguishes_routes_but_keeps_wire_ids() {
    let home = tempfile::tempdir().unwrap();
    let out = prepare(
        home.path(),
        &Env::new(),
        "http://127.0.0.1:9",
        &super::tests::all(),
    )
    .unwrap();
    assert_eq!((PROFILE.acp_id)(&out[3]), "made/up(openai)");
    let text = std::fs::read_to_string(home.path().join("settings.json")).unwrap();
    let settings: serde_json::Value = serde_json::from_str(&text).unwrap();
    let providers = &settings["modelProviders"];
    assert_eq!(providers["openai"][0]["wireApi"], "responses");
    assert_eq!(providers["openai"][0]["envKey"], WORD);
    assert_eq!(providers["openai"][2]["id"], "made/up");
    assert_eq!(
        providers["anthropic"][0]["generationConfig"]["contextWindowSize"],
        1000000
    );
    assert_eq!(settings["model"]["catalogRefresh"], false);
}
