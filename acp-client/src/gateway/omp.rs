//! omp reads explicit entries from models.yml. Its ACP IDs include the provider.
use std::path::Path;

use serde_json::{Value, json};

use super::profile::{Access, Env, Kind, Pinned, program};
use super::{Model, Speaks, WORD, files};

pub(super) static START: Pinned = Pinned {
    kind: &Kind {
        name: "omp",
        matches: |entry| program(entry, "omp") && entry.args == ["acp"],
        prepare,
        launch,
        provider: None,
        temporary_probe: true,
        check_efforts: true,
        mode_env: None,
        access: Access::Full,
        per_chat: true,
        gemini: false,
        acp_id: |m| format!("{}/{}", provider(m.speaks), m.id),
    },
    args: |_, id| vec!["--model".into(), id.into(), "--offline".into()],
    by_mode: false,
};

fn provider(api: Speaks) -> &'static str {
    match api {
        Speaks::Chat => "iii-chat",
        Speaks::Responses => "iii-responses",
        Speaks::Messages => "iii-messages",
    }
}

fn launch(env: &mut Env, home: String, _: &Model, _: &str) {
    env.insert("PI_CODING_AGENT_DIR".into(), home);
    // The same switch as --no-title. A zero refresh interval alone still
    // lets ACP generate the initial title on the session model.
    env.insert("PI_NO_TITLE".into(), "1".into());
    env.insert("OTEL_SDK_DISABLED".into(), "true".into());
}

// The providers in omp 19.9.2's shared models.dev refresh and its implicit
// local discovery. The gateway profile has only the three explicit providers.
const SKIP: &str =
    "abliteration aiand aimlapi alibaba-coding-plan alibaba-token-plan amazon-bedrock anthropic
    apple arkanecloud azure baseten bedrock-mantle bifrost cerebras charm-hyper chutes
    cline-pass cloudflare-ai-gateway cloudflare-workers-ai commandcode coralbricks
    coralbricks-subscription coreweave cursor deepinfra deepseek devin firepass fireworks
    fireworks-nexus github-copilot gitlab-duo-agent gmi-cloud google google-vertex groq
    helmcode huggingface inception kilo kimi-code kimi-code-global kiro liquid litellm
    llama.cpp lm-studio local meta minimax minimax-cn minimax-code minimax-code-cn mistral
    modal modular moonshot muse-code nace nanogpt neuralwatt novita nvidia ollama ollama-cloud
    openai openai-codex opencode-go opencode-zen openrouter otari qianfan qwen-portal
    refuseless sakana sambanova sarvam scaleway siliconflow siliconflow-cn singularityapi-dev
    singularityapi-tech stencil stepfun stepfun-cn stepfun-plan stepfun-plan-cn subq synthetic
    together typesafe umans venice vercel-ai-gateway verda vllm wafer-serverless web xai
    xai-oauth xiaomi xiaomi-token-plan-ams xiaomi-token-plan-cn xiaomi-token-plan-sgp
    yolo-auto zai zenmux zhipu-coding-plan";

fn row(m: &Model) -> Value {
    let input: &[&str] = if m.sees {
        &["text", "image"]
    } else {
        &["text"]
    };
    let mut row = json!({"id":m.id,"name":m.name,"contextWindow":m.window,"maxTokens":m.room(),
                       "supportsTools":true,"input":input,"reasoning":!m.efforts.is_empty()});
    if !m.efforts.is_empty() {
        // Else omp turns the level into a number of tokens for Messages.
        let mode = match m.speaks {
            Speaks::Messages => "anthropic-adaptive",
            _ => "effort",
        };
        row["thinking"] = json!({"mode":mode,"efforts":m.efforts});
    }
    if m.speaks == Speaks::Chat {
        row["compat"] =
            json!({"thinkingFormat":"openai","supportsReasoningEffort":!m.efforts.is_empty()});
    }
    row
}

fn prepare(home: &Path, env: &Env, url: &str, models: &[Model]) -> Result<Vec<Model>, String> {
    let mut rows: Vec<_> = models
        .iter()
        .filter(|m| {
            m.room().is_some_and(|v| v > 0)
                && !m.id.is_empty()
                && m.id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._/".contains(c))
        })
        .cloned()
        .collect();
    for m in &mut rows {
        let order = ["minimal", "low", "medium", "high", "xhigh", "max"];
        m.efforts = order
            .into_iter()
            .filter(|e| m.efforts.iter().any(|given| given.as_str() == *e))
            .map(str::to_owned)
            .collect();
    }
    let mut providers = json!({});
    for (kind, api) in [
        (Speaks::Chat, "openai-completions"),
        (Speaks::Responses, "openai-responses"),
        (Speaks::Messages, "anthropic-messages"),
    ] {
        let list: Vec<_> = rows.iter().filter(|m| m.speaks == kind).map(row).collect();
        if list.is_empty() {
            continue;
        }
        let base = if kind == Speaks::Messages {
            url.to_owned()
        } else {
            format!("{url}/v1")
        };
        let mut connection = json!({"api":api,"baseUrl":base,"apiKey":WORD,"models":list});
        if kind == Speaks::Chat {
            connection["type"] = json!("litellm");
        }
        providers[provider(kind)] = connection;
    }
    let config = json!({
        "disabledProviders": SKIP.split_whitespace().collect::<Vec<_>>(),
        "enabledModels": rows.iter().map(START.kind.acp_id).collect::<Vec<_>>(),
        "startup": {"checkUpdate": false},
        "update": {"auto": false},
        "telemetry": {"otlpExportEnabled": false},
        "marketplace": {"autoUpdate": "off"},
        "models": {"offline": true}
    });
    let write = || -> std::io::Result<()> {
        files::directory(home, env.get("PI_CODING_AGENT_DIR").map(Path::new))?;
        files::replace(home, "config.yml", &serde_json::to_vec(&config)?)?;
        files::replace(
            home,
            "models.yml",
            &serde_json::to_vec(&json!({"providers":providers}))?,
        )
    };
    write().map_err(|e| e.to_string())?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omp_has_explicit_limits_controls_and_no_discovery() {
        let folder = tempfile::tempdir().unwrap();
        let mut model = super::super::profile::example();
        let mut env = Env::new();
        (START.kind.launch)(&mut env, "home".into(), &model, "http://127.0.0.1:9");
        assert_eq!(env["PI_NO_TITLE"], "1");
        model.efforts.push("none".into());
        let messages = Model {
            speaks: Speaks::Messages,
            ..model.clone()
        };
        let models = [model, messages];
        let rows = prepare(folder.path(), &Env::new(), "http://127.0.0.1:9", &models).unwrap();
        assert_eq!((START.kind.acp_id)(&rows[0]), "iii-chat/maker/example");
        let file = std::fs::read(folder.path().join("models.yml")).unwrap();
        let list: Value = serde_json::from_slice(&file).unwrap();
        let chat = &list["providers"]["iii-chat"];
        assert_eq!(chat["apiKey"], WORD);
        assert!(chat.get("discovery").is_none());
        let model = &chat["models"][0];
        assert_eq!(
            model["thinking"],
            json!({"mode":"effort","efforts":["low","high"]})
        );
        let messages = &list["providers"]["iii-messages"]["models"][0];
        assert_eq!(messages["thinking"]["mode"], "anthropic-adaptive");
        assert_eq!(model["compat"]["thinkingFormat"], "openai");
        assert_eq!(model["maxTokens"], 8000);
        let config: Value =
            serde_json::from_slice(&std::fs::read(folder.path().join("config.yml")).unwrap())
                .unwrap();
        assert_eq!(
            config["enabledModels"],
            json!(["iii-chat/maker/example", "iii-messages/maker/example"])
        );
        assert!(
            config["disabledProviders"]
                .as_array()
                .unwrap()
                .contains(&json!("ollama"))
        );
        assert_eq!(config["startup"]["checkUpdate"], false);
    }
}
