//! The small model: which models to ask for a short text, in order, from what
//! the router really has.
use iii_sdk::errors::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::queries::models_list;
use crate::chat::chat::{ChatCall, ChatPipeline};
use crate::config::state::snapshot;
use crate::registry::availability::make_provider_list;
use crate::types::errors::{RouterCode, RouterError};
use crate::types::model::ModalityFilter;
use crate::types::router::{ModelsListResponse, ProviderListRequest, ProviderListResponse};

/// The `model` that stands for the small model in `router::complete`.
pub const SMALL: &str = "small";

/// The order without `small_models` in the settings. It is T3 Code's
/// (`TEXT_GENERATION_FALLBACK_DRIVERS`, see NOTICE), as far as the router has
/// a provider for it, and then whatever the person has. It is a preference:
/// only a model in the router's own catalog is ever asked.
const BUILT_IN: [&str; 8] = [
    "openai-codex::gpt-6-luna",
    "gpt-6-luna",
    "claude-code::claude-haiku-5-5",
    "claude-haiku-5-5",
    "composer-2.5",
    "big-pickle",
    "antigravity::default",
    "default",
];

pub fn built_in() -> Vec<String> {
    BUILT_IN.map(String::from).to_vec()
}

/// `small_models` of the router's entry. Not lenient like the other settings:
/// the built-in order can hold providers the person left out.
pub fn parse_order(value: Option<&Value>) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(built_in());
    };
    // Not serde's message: it quotes the value.
    Vec::deserialize(value)
        .map_err(|_| "small_models must be a list of model names, such as [\"default\"]".into())
}

/// What `router::provider::list` answers.
pub async fn providers(pipeline: &ChatPipeline) -> Result<ProviderListResponse, Error> {
    let list = make_provider_list(
        pipeline.config.clone(),
        pipeline.registry.clone(),
        pipeline.secrets.clone(),
        pipeline.catalog.clone(),
    );
    list(ProviderListRequest {}).await
}

/// What `router::models::list` answers.
pub async fn models(pipeline: &ChatPipeline) -> ModelsListResponse {
    let models = models_list(&pipeline.catalog, None, None, ModalityFilter::Chat).await;
    let manifest = pipeline.catalog.manifest();
    let models = models.into_iter().map(|m| manifest.listed(m)).collect();
    ModelsListResponse { models }
}

/// Replace the model `small` of a call without a provider by the first usable
/// one of the order. Any other call stays as it is.
pub async fn resolve(pipeline: &ChatPipeline, call: &mut ChatCall) -> Result<(), Error> {
    if call.provider.is_some() || call.model != SMALL {
        return Ok(());
    }
    let config = snapshot(&pipeline.config);
    let no_model = |why: String| RouterError::new(RouterCode::NoModel, why);
    let order = config.settings().small_models.as_ref();
    let order =
        order.map_err(|why| no_model(format!("The router's settings are invalid: {why}.")))?;
    let mut providers = rows(providers(pipeline).await?.providers);
    if call.local_only {
        providers.retain(|provider| provider["locality"] == "local");
    }
    let models = rows(models(pipeline).await.models);
    let small = candidates(None, order, &providers, &models)
        .into_iter()
        .next()
        .ok_or_else(|| {
            let which = if call.local_only { "local " } else { "" };
            no_model(format!(
                "No {which}small model is set up. Sign in to a provider, or name a model you have in small_models in the router's settings."
            ))
        })?;
    call.provider = Some(small.provider);
    call.model = small.model;
    Ok(())
}

fn rows(list: Vec<impl Serialize>) -> Vec<Value> {
    list.into_iter().map(|row| json!(row)).collect()
}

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

/// The chosen model, then the order of small models, and nobody else: a person
/// may have left a provider out so that it never gets a text. `providers` and
/// `models` are the router's own lists; a provider that is down or lacks its
/// key counts for nothing.
pub fn candidates(
    chosen: Option<&str>,
    small_models: &[String],
    providers: &[Value],
    models: &[Value],
) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = Vec::new();
    let mut add = |candidate: Candidate| {
        if !found.contains(&candidate) {
            found.push(candidate);
        }
    };
    let mut order: Vec<&str> = small_models.iter().map(|e| e.trim()).collect();
    if let Some(chosen) = chosen {
        match split(chosen) {
            (Some(provider), model) if model != "default" => {
                let ids = models
                    .iter()
                    .filter(|m| text(m, "provider") == provider)
                    .map(|m| text(m, "id"));
                let mut named: Vec<&str> = ids.filter(|id| is_named(id, model)).collect();
                // As typed when that is an id itself, and even when the lists
                // lack it or didn't come.
                if named.is_empty() || named.contains(&model) {
                    named = vec![model];
                }
                for id in named {
                    add(Candidate::new(provider, id));
                }
            }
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
pub mod testing {
    use std::sync::Arc;

    use iii_sdk::IIIClient;

    use super::*;
    use crate::catalog::store::CatalogStore;
    use crate::chat::inflight::InflightMap;
    use crate::config::state::new_config_cell;
    use crate::events::RouterEvents;
    use crate::registry::store::RegistryStore;
    use crate::secrets::testing::FakeSecrets;

    /// A pipeline without an engine. Each provider has an id, a locality, and
    /// one model, its default.
    pub async fn pipeline(entry: Value, providers: &[(&str, Value, &str)]) -> ChatPipeline {
        let iii = IIIClient::new("ws://127.0.0.1:1");
        let (registry, catalog) = (RegistryStore::in_memory(), CatalogStore::in_memory());
        for (id, locality, model) in providers {
            let declared = json!({ "id": id, "locality": locality, "default_models": [model] });
            let declared = serde_json::from_value(declared).unwrap();
            registry.upsert(declared, None, None).await.unwrap();
            let model = json!({ "id": model, "provider": id, "context_window": 1000, "max_output_tokens": 100 });
            let models = vec![serde_json::from_value(model).unwrap()];
            catalog.set_slice(id, models).await.unwrap();
        }
        ChatPipeline {
            registry: Arc::new(registry),
            catalog: Arc::new(catalog),
            inflight: Arc::new(InflightMap::default()),
            config: new_config_cell(entry),
            secrets: Arc::new(FakeSecrets::default().cache()),
            events: RouterEvents::register(&iii),
            iii,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::testing::pipeline;
    use super::*;
    use crate::config::state::apply_config;

    fn provider(id: &str, key: Option<&str>, default: &str) -> Value {
        json!({ "id": id, "available": true, "configured": true,
            "credential_env_var": key, "default_model": default })
    }

    fn model(provider: &str, id: &str) -> Value {
        json!({ "provider": provider, "id": id })
    }

    fn names(
        chosen: Option<&str>,
        order: &[&str],
        providers: &[Value],
        models: &[Value],
    ) -> Vec<String> {
        let order: Vec<String> = order.iter().map(ToString::to_string).collect();
        candidates(chosen, &order, providers, models)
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
        let all = names(None, &BUILT_IN, &providers, &models);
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
        let providers = [provider("openai", Some("KEY"), "")];
        let models = [model("openai", "gpt-6-luna")];
        assert_eq!(
            names(Some("local::tiny"), &BUILT_IN, &providers, &models),
            ["local::tiny", "openai::gpt-6-luna"]
        );
    }

    #[test]
    fn a_chosen_model_is_found_by_its_name_in_the_catalog() {
        let ask = |models: &[Value]| names(Some("codex::gpt-6-luna"), &[], &[], models);
        let vendor = model("codex", "codex/gpt-6-luna");
        let other = model("openai", "gpt-6-luna");
        assert_eq!(
            ask(&[other, vendor.clone()]),
            ["codex::codex/gpt-6-luna"],
            "only from the chosen provider"
        );
        // An id typed as it is listed is that one.
        assert_eq!(
            ask(&[vendor, model("codex", "gpt-6-luna")]),
            ["codex::gpt-6-luna"]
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
        assert_eq!(
            names(None, &BUILT_IN, &[down, no_key, embeds], &models),
            [""; 0]
        );
    }

    #[test]
    fn nobody_outside_the_order_is_asked() {
        let providers = [
            provider("local", None, "tiny"),
            provider("openai", Some("KEY"), "gpt-6.1-terra"),
        ];
        let models = [model("openai", "gpt-6-luna")];
        let tiny = Some("local::tiny");
        assert_eq!(names(tiny, &[], &providers, &models), ["local::tiny"]);
        assert_eq!(
            names(tiny, &["local::default"], &providers, &models),
            ["local::tiny"]
        );
        // The router would send a bare name it can't place to its default provider.
        assert_eq!(names(Some("tiny"), &[], &providers, &models), [""; 0]);
        let listed = [model("local", "tiny"), model("openai", "gpt-6-luna")];
        assert_eq!(
            names(Some("tiny"), &[], &providers, &listed),
            ["local::tiny"]
        );
        assert_eq!(
            names(Some("openai::default"), &[], &providers, &[]),
            ["openai::gpt-6.1-terra"]
        );
        assert_eq!(names(None, &[], &providers, &models), [""; 0]);
    }

    #[test]
    fn an_entry_can_name_a_providers_default_or_everybodys() {
        let order = ["zai::default", "default", "glm-mini"];
        let providers = [
            provider("deepseek", Some("KEY"), "deepseek-flash"),
            provider("zai", Some("KEY"), "glm"),
        ];
        assert_eq!(
            names(None, &order, &providers, &[model("zai", "glm-mini")]),
            ["zai::glm", "deepseek::deepseek-flash", "zai::glm-mini"]
        );
    }

    #[test]
    fn only_a_missing_order_means_the_built_in_one() {
        assert_eq!(parse_order(None), Ok(built_in()));
        assert_eq!(parse_order(Some(&json!([]))), Ok(vec![]));
        let own = json!(["gpt-6-luna", "zai::default"]);
        assert_eq!(json!(parse_order(Some(&own)).unwrap()), own);
        for wrong in [
            json!(null),
            json!("default"),
            json!({}),
            json!(["default", 1]),
        ] {
            let why = parse_order(Some(&wrong)).unwrap_err();
            assert!(why.contains("small_models"), "{why}");
        }
    }

    fn call(value: Value) -> ChatCall {
        let mut call = json!({ "model": "small", "messages": [] });
        for (key, value) in value.as_object().unwrap() {
            call[key] = value.clone();
        }
        serde_json::from_value(call).unwrap()
    }

    async fn resolved(pipeline: &ChatPipeline, value: Value) -> Result<String, Error> {
        let mut call = call(value);
        resolve(pipeline, &mut call).await?;
        let provider = call.provider.as_deref().unwrap_or("nobody");
        Ok(format!("{provider}::{}", call.model))
    }

    fn code(answer: Result<String, Error>) -> (String, String) {
        match answer {
            Err(Error::Remote { code, message, .. }) => (code, message),
            other => panic!("a coded error, not {other:?}"),
        }
    }

    /// `far` runs somewhere else and comes first; `near` runs on this machine.
    async fn two_providers() -> ChatPipeline {
        let order = json!({ "small_models": ["missing", "far::default", "near::default"] });
        let providers = [
            ("far", json!("remote"), "far-1"),
            ("near", json!("local"), "near-1"),
        ];
        pipeline(order, &providers).await
    }

    #[tokio::test]
    async fn small_is_the_first_usable_model_of_the_order() {
        let router = two_providers().await;
        assert_eq!(resolved(&router, json!({})).await.unwrap(), "far::far-1");
        let local = resolved(&router, json!({ "local_only": true })).await;
        assert_eq!(local.unwrap(), "near::near-1");
    }

    #[tokio::test]
    async fn without_a_usable_small_model_nobody_is_asked() {
        let router = two_providers().await;
        for (settings, local_only, says) in [
            (json!({ "small_models": [] }), false, "small_models"),
            (json!({ "small_models": ["far::default"] }), true, "local"),
        ] {
            apply_config(&router.config, settings);
            let (code, why) = code(resolved(&router, json!({ "local_only": local_only })).await);
            assert_eq!(code, "router/no_model");
            assert!(why.contains(says), "{why}");
        }
    }

    #[tokio::test]
    async fn an_invalid_order_at_start_asks_nobody() {
        let router = pipeline(
            json!({ "small_models": "far::default" }),
            &[("far", json!("remote"), "far-1")],
        )
        .await;
        let (code, why) = code(resolved(&router, json!({})).await);
        assert_eq!(code, "router/no_model");
        assert!(why.contains("small_models must be a list"), "{why}");
    }

    #[tokio::test]
    async fn small_of_a_provider_is_a_model_with_that_name() {
        let router = two_providers().await;
        for (sent, expected) in [
            (json!({ "provider": "far" }), "far::small"),
            (json!({ "model": "far::small" }), "nobody::far::small"),
            (json!({ "model": "smaller" }), "nobody::smaller"),
        ] {
            assert_eq!(resolved(&router, sent).await.unwrap(), expected);
        }
    }

    /// `router::complete` answers before it opens a channel, which this
    /// unconnected client never could.
    #[tokio::test]
    async fn router_complete_takes_small() {
        let router = std::sync::Arc::new(pipeline(json!({}), &[]).await);
        let complete = crate::chat::complete::make_complete(router.iii.clone(), router);
        let error = complete(call(json!({}))).await.unwrap_err();
        assert_eq!(error.code(), Some("router/no_model"));
    }
}
