//! Which models to ask, in order, from what the router really has.
use serde_json::Value;

/// One model of one provider. Always with the provider: the router would pick
/// one itself for a bare model, and that can be one the person left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub provider: String,
    pub model: String,
}

impl Candidate {
    fn new(provider: &str, model: &str) -> Self {
        Self {
            provider: provider.into(),
            model: model.into(),
        }
    }
}

impl std::fmt::Display for Candidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}::{}", self.provider, self.model)
    }
}

/// `provider::model`, or a bare model name.
fn split(entry: &str) -> (Option<&str>, &str) {
    match entry.split_once("::") {
        Some((provider, model)) if !provider.is_empty() && !model.is_empty() => {
            (Some(provider), model)
        }
        _ => (None, entry),
    }
}

/// The chosen model, then the fallback order, and nobody else: a person may
/// have left a provider out so that it never gets a text. `providers` and
/// `models` are the router's own lists; a provider that is down or lacks its
/// key counts for nothing.
pub fn candidates(
    chosen: Option<&str>,
    fallback_models: &[String],
    providers: &[Value],
    models: &[Value],
) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = Vec::new();
    let mut add = |candidate: Candidate| {
        if !found.contains(&candidate) {
            found.push(candidate);
        }
    };
    let mut order: Vec<&str> = fallback_models.iter().map(|e| e.trim()).collect();
    if let Some(chosen) = chosen {
        match split(chosen) {
            // Asked even when the lists lack it or didn't come.
            (Some(provider), model) if model != "default" => add(Candidate::new(provider, model)),
            _ => order.insert(0, chosen),
        }
    }

    let mut usable: Vec<&Value> = providers.iter().filter(|p| is_usable(p)).collect();
    // A provider with its own sign-in (a subscription) before one paid by the
    // key, then by id: the same order every time.
    usable.sort_by_key(|p| (!p["credential_env_var"].is_null(), text(p, "id")));

    for (only, wanted) in order.into_iter().map(split) {
        for provider in &usable {
            let id = text(provider, "id");
            if only.is_some_and(|only| only != id) {
                continue;
            }
            if wanted == "default" {
                if let Some(model) = default_model(provider) {
                    add(Candidate::new(id, model));
                }
                continue;
            }
            for model in models.iter().filter(|m| text(m, "provider") == id) {
                if is_named(text(model, "id"), wanted) {
                    add(Candidate::new(id, text(model, "id")));
                }
            }
        }
    }
    found
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// The rule memory's automatic model uses: running, and signed in or with a
/// sign-in of its own.
fn is_usable(provider: &Value) -> bool {
    provider["available"] == true
        && (provider["configured"] == true || provider["credential_env_var"].is_null())
}

fn default_model(provider: &Value) -> Option<&str> {
    let model = text(provider, "default_model");
    let writes = !model.contains("embed") && !model.contains("rerank");
    (!model.is_empty() && writes).then_some(model)
}

/// `codex/gpt-6-luna` is the model named `gpt-6-luna`; `claude-haiku-5.5` and
/// `claude-haiku-5-5-20260901` are the one named `claude-haiku-5-5`.
fn is_named(id: &str, name: &str) -> bool {
    let bare = id.rsplit('/').next().unwrap_or(id).replace('.', "-");
    let Some(rest) = bare.strip_prefix(&name.replace('.', "-")) else {
        return id == name;
    };
    rest.is_empty()
        || rest
            .strip_prefix('-')
            .is_some_and(|date| date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::WritingConfig;

    fn provider(id: &str, key: Option<&str>, default: &str) -> Value {
        json!({ "id": id, "available": true, "configured": true,
            "credential_env_var": key, "default_model": default })
    }

    fn model(provider: &str, id: &str) -> Value {
        json!({ "provider": provider, "id": id })
    }

    fn names(config: &WritingConfig, providers: &[Value], models: &[Value]) -> Vec<String> {
        candidates(
            config.model.as_deref(),
            &config.fallback_models,
            providers,
            models,
        )
        .iter()
        .map(ToString::to_string)
        .collect()
    }

    #[test]
    fn the_order_holds_and_only_what_the_router_has_is_asked() {
        let providers = [
            provider("anthropic", Some("KEY"), "claude-sonnet-5-5"),
            provider("claude-code", None, "claude-code/claude-sonnet-5-5"),
            provider("github-copilot", None, "copilot/gpt-6.1-terra"),
            provider("openai", Some("KEY"), "gpt-6.1-terra"),
            provider("openai-codex", None, "codex/gpt-6.1-terra"),
        ];
        let models = [
            model("anthropic", "claude-haiku-5-5-20260901"),
            model("anthropic", "claude-haiku-5-5-preview"),
            model("claude-code", "claude-code/claude-haiku-5-5"),
            model("github-copilot", "copilot/gpt-6-luna"),
            model("github-copilot", "copilot/gpt-6.1-luna"),
            model("github-copilot", "copilot/claude-haiku-5.5"),
            model("openai", "gpt-6-luna"),
            model("openai-codex", "codex/gpt-6-luna"),
        ];
        let all = names(&WritingConfig::default(), &providers, &models);
        assert_eq!(
            all[..6],
            [
                "openai-codex::codex/gpt-6-luna",
                "github-copilot::copilot/gpt-6-luna",
                "openai::gpt-6-luna",
                "claude-code::claude-code/claude-haiku-5-5",
                "github-copilot::copilot/claude-haiku-5.5",
                "anthropic::claude-haiku-5-5-20260901",
            ]
        );
        assert_eq!(all[6], "claude-code::claude-code/claude-sonnet-5-5");
    }

    #[test]
    fn the_chosen_model_comes_first_even_when_the_catalog_lacks_it() {
        let config = WritingConfig {
            model: Some("local::tiny".into()),
            ..WritingConfig::default()
        };
        let providers = [provider("openai", Some("KEY"), "")];
        let models = [model("openai", "gpt-6-luna")];
        assert_eq!(
            names(&config, &providers, &models),
            ["local::tiny", "openai::gpt-6-luna"]
        );
    }

    #[test]
    fn a_provider_that_cannot_answer_is_left_out() {
        let mut down = provider("openai-codex", None, "codex/gpt-6-luna");
        down["available"] = json!(false);
        let mut no_key = provider("openai", Some("KEY"), "gpt-6-luna");
        no_key["configured"] = json!(false);
        let embeds = provider("llamacpp", None, "nomic-embed");
        let models = [
            model("openai-codex", "codex/gpt-6-luna"),
            model("openai", "gpt-6-luna"),
        ];
        let config = WritingConfig::default();
        assert_eq!(names(&config, &[down, no_key, embeds], &models), [""; 0]);
    }

    #[test]
    fn nobody_outside_the_order_is_asked() {
        let mut config = WritingConfig {
            model: Some("local::tiny".into()),
            fallback_models: Vec::new(),
            ..WritingConfig::default()
        };
        let providers = [
            provider("local", None, "tiny"),
            provider("openai", Some("KEY"), "gpt-6.1-terra"),
        ];
        let models = [model("openai", "gpt-6-luna")];
        assert_eq!(names(&config, &providers, &models), ["local::tiny"]);
        config.fallback_models = vec!["local::default".into()];
        assert_eq!(names(&config, &providers, &models), ["local::tiny"]);
        // The router would send a bare name it can't place to its default provider.
        config.model = Some("tiny".into());
        config.fallback_models.clear();
        assert_eq!(names(&config, &providers, &models), [""; 0]);
        let listed = [model("local", "tiny"), model("openai", "gpt-6-luna")];
        assert_eq!(names(&config, &providers, &listed), ["local::tiny"]);
        config.model = Some("openai::default".into());
        assert_eq!(names(&config, &providers, &[]), ["openai::gpt-6.1-terra"]);
        config.model = None;
        assert_eq!(names(&config, &providers, &models), [""; 0]);
    }

    #[test]
    fn an_entry_can_name_a_providers_default_or_everybodys() {
        let config = WritingConfig {
            fallback_models: vec!["zai::default".into(), "default".into(), "glm-mini".into()],
            ..WritingConfig::default()
        };
        let providers = [
            provider("deepseek", Some("KEY"), "deepseek-flash"),
            provider("zai", Some("KEY"), "glm"),
        ];
        assert_eq!(
            names(&config, &providers, &[model("zai", "glm-mini")]),
            ["zai::glm", "deepseek::deepseek-flash", "zai::glm-mini"]
        );
    }
}
