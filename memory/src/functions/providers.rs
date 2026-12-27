//! `memory::providers` — where extraction and embeddings send data, for the
//! live configuration or a draft of it. The settings form calls it before the
//! operator saves, so it only reads router listings: no provider is called.

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::embed_client::{backfill_error, query_error, reported_model};
use crate::error::MemoryError;
use crate::extract::{ModelPick, NoModel, PassHealth, pass_health, pick_model};
use crate::providers::{EmbedProvider, EmbedProviders, Locality, embed_providers};

const TIMEOUT_MS: u64 = 3_000;

/// A draft to look at. A field left out is read from the live configuration.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ProvidersRequest {
    #[serde(default)]
    pub local_only: Option<bool>,
    #[serde(default)]
    pub extraction_enabled: Option<bool>,
    #[serde(default)]
    pub extraction_model: Option<String>,
    #[serde(default)]
    pub embeddings_enabled: Option<bool>,
    #[serde(default)]
    pub embedding_provider: Option<String>,
    #[serde(default)]
    pub embedding_model: Option<String>,
}

impl ProvidersRequest {
    fn over(self, live: &WorkerConfig) -> WorkerConfig {
        let mut cfg = live.clone();
        if let Some(v) = self.local_only {
            cfg.local_only = v;
        }
        if let Some(v) = self.extraction_enabled {
            cfg.extraction_enabled = v;
        }
        if let Some(v) = self.extraction_model {
            cfg.extraction_model = v;
        }
        if let Some(v) = self.embeddings_enabled {
            cfg.embeddings_enabled = v;
        }
        if let Some(v) = self.embedding_provider {
            cfg.embedding_provider = v;
        }
        if let Some(v) = self.embedding_model {
            cfg.embedding_model = v;
        }
        cfg
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FeatureState {
    /// Turned off in the configuration.
    Off,
    /// The provider named here gets the calls. With `detail` the router did
    /// not say who does: take it as leaving this machine.
    Ready,
    /// Local-only mode stops every call: nothing suitable runs on this
    /// machine.
    Blocked,
    /// No provider can serve the calls now.
    Unavailable,
}

/// Why a provider is the one used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PickReason {
    /// The configuration names it.
    Pinned,
    /// The default model of the first usable provider by id.
    ProviderDefault,
    /// The first chat model a usable provider lists.
    FirstListedModel,
    /// The first configured provider that embeds: OpenAI, then by id.
    FirstEmbedder,
    /// No registered provider can embed, so an embed-only worker does.
    EmbedOnlyFallback,
}

/// Where one feature sends its calls.
#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct FeatureStatus {
    pub state: FeatureState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    /// The model called. For embeddings with no model configured, the one the
    /// provider last reported; absent until it has answered once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub locality: Locality,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<PickReason>,
    /// What is wrong, when `state` is `blocked` or `unavailable`; why nobody
    /// can tell who gets the calls, when it is `ready`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The providers that are down and get the calls, instead of the one
    /// named here if there is one, once they are back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
    /// The latest failure of the live configuration's calls, until one
    /// succeeds (an exhausted quota, say).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Embeddings only: why memories still wait for a vector. Recall matches
    /// those by words, the others as usual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backfill_error: Option<String>,
    /// Embeddings only: whether this provider has answered for this choice
    /// since the worker started. Until then nobody knows that it serves
    /// `embedding_model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<bool>,
}

/// A provider's error as the status tells it: it may quote a key it refused.
fn told(error: String) -> String {
    crate::redact::redact(&error).text
}

impl FeatureStatus {
    fn idle(state: FeatureState, detail: Option<String>) -> Self {
        Self {
            state,
            provider: None,
            provider_name: None,
            model: None,
            locality: Locality::Unknown,
            reason: None,
            detail,
            waiting: Vec::new(),
            last_error: None,
            backfill_error: None,
            confirmed: None,
        }
    }

    fn unavailable(why: String, waiting: Vec<String>) -> Self {
        Self {
            waiting,
            ..Self::idle(FeatureState::Unavailable, Some(why))
        }
    }

    /// Calls go on and nobody can tell to whom, but for a `pinned` provider.
    fn untold(pinned: Option<&str>, model: &str, why: String) -> Self {
        Self {
            provider: pinned.map(str::to_string),
            model: Some(model.to_string()).filter(|model| !model.is_empty()),
            reason: pinned.map(|_| PickReason::Pinned),
            ..Self::idle(FeatureState::Ready, Some(why))
        }
    }
}

/// Another worker that sends memories to a model, by its own settings:
/// local-only mode does not cover it.
#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct OtherSender {
    pub worker: String,
    pub state: SenderState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SenderState {
    Connected,
    /// The engine did not say whether it is connected.
    Unknown,
}

/// Its judges read memories through `router::complete`, by its `llm_model`.
const CONSOLIDATE: &str = "memory-consolidate";

/// The other senders this engine has; none is left out when it can't tell.
async fn other_senders(iii: &IIIClient) -> Vec<OtherSender> {
    let mut asked = json!({ "name": CONSOLIDATE });
    if let Some(namespace) = iii.namespace() {
        asked["namespace"] = json!(namespace);
    }
    let state = match iii
        .call(CallRequest {
            function_id: "engine::workers::info".into(),
            payload: asked,
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
    {
        Ok(_) => SenderState::Connected,
        Err(Error::Remote { code, .. }) if code == "NOT_FOUND" => return Vec::new(),
        Err(_) => SenderState::Unknown,
    };
    vec![OtherSender {
        worker: CONSOLIDATE.into(),
        state,
    }]
}

/// A provider `embedding_provider` can name.
#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct EmbeddingChoice {
    pub id: String,
    pub name: String,
    pub configured: bool,
    pub locality: Locality,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProvidersResponse {
    pub local_only: bool,
    pub extraction: FeatureStatus,
    pub embeddings: FeatureStatus,
    /// Empty when the router does not list them.
    pub embedding_choices: Vec<EmbeddingChoice>,
    /// Other workers that send memories to a model, which local-only mode
    /// does not cover.
    pub other_senders: Vec<OtherSender>,
}

pub async fn providers(
    deps: &Deps,
    req: ProvidersRequest,
) -> Result<ProvidersResponse, MemoryError> {
    let cfg = req.over(&*deps.config().await);
    let (pick, listed, other_senders) = tokio::join!(
        async {
            if !cfg.extraction_enabled {
                return None;
            }
            Some(pick_model(&deps.iii, &cfg.extraction_model, cfg.local_only, TIMEOUT_MS).await)
        },
        embed_providers(&deps.iii, cfg.local_only, TIMEOUT_MS),
        other_senders(&deps.iii),
    );
    let embedding_choices = listed.as_ref().map_or_else(
        |_| Vec::new(),
        |listed| {
            listed
                .providers
                .iter()
                .map(|p| EmbeddingChoice {
                    id: p.id.clone(),
                    name: p.display_name.clone(),
                    configured: p.configured,
                    locality: p.locality,
                })
                .collect()
        },
    );
    Ok(ProvidersResponse {
        local_only: cfg.local_only,
        extraction: extraction_status(&cfg, pick, &pass_health()),
        embeddings: embedding_status(&cfg, listed),
        embedding_choices,
        other_senders,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LocalOnlyRequest {
    /// True: the memory's text goes only to providers that run on this
    /// machine. False: any provider may get it, the ones the configuration
    /// names or, with none named, the first that can.
    pub on: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LocalOnlyResponse {
    /// The mode in force once this answers.
    pub local_only: bool,
}

/// Local-only mode by itself, for a page that shows where the text goes: every
/// other field stays as it is stored.
pub async fn set_local_only(
    deps: &Deps,
    req: LocalOnlyRequest,
) -> Result<LocalOnlyResponse, MemoryError> {
    crate::scope::human_only(super::LOCAL_ONLY_ID)?;
    crate::configuration::set_local_only(&deps.iii, &deps.config, &deps.store, req.on)
        .await
        .map_err(MemoryError::SiblingUnavailable)?;
    Ok(LocalOnlyResponse {
        local_only: deps.config().await.local_only,
    })
}

/// `None` when extraction is off.
fn extraction_status(
    cfg: &WorkerConfig,
    pick: Option<Result<ModelPick, NoModel>>,
    health: &PassHealth,
) -> FeatureStatus {
    let configured = cfg.extraction_model.as_str();
    let pick = match pick {
        None => return FeatureStatus::idle(FeatureState::Off, None),
        Some(Err(NoModel::Held(why))) => {
            return FeatureStatus::idle(FeatureState::Blocked, Some(why));
        }
        Some(Err(NoModel::Failed { why, waiting })) => {
            return FeatureStatus::unavailable(why, waiting);
        }
        // Local-only mode asks the router before each call.
        Some(Err(NoModel::Unheard(why))) if cfg.local_only => {
            return FeatureStatus::unavailable(why, Vec::new());
        }
        Some(Err(NoModel::Unheard(why))) => {
            let provider = configured.split_once("::").map(|(provider, _)| provider);
            return FeatureStatus::untold(provider, configured, why);
        }
        Some(Ok(pick)) => pick,
    };
    // A pass names its model at the end of its error: another model's failure
    // says nothing about this one. A pin is named there as it is configured,
    // with or without its provider.
    let of = |model: &str| format!("(model {model})");
    let last_error = health
        .last_error
        .clone()
        .filter(|e| {
            e.ends_with(&of(&pick.model))
                || (!configured.is_empty() && e.ends_with(&of(configured)))
        })
        .map(told);
    FeatureStatus {
        state: FeatureState::Ready,
        provider: Some(pick.provider),
        provider_name: Some(pick.provider_name),
        model: Some(pick.model),
        locality: pick.locality,
        reason: Some(pick.reason.into()),
        detail: None,
        waiting: pick.waiting,
        last_error,
        backfill_error: None,
        confirmed: None,
    }
}

fn embedding_status(cfg: &WorkerConfig, listed: Result<EmbedProviders, String>) -> FeatureStatus {
    if !cfg.embeddings_enabled {
        return FeatureStatus::idle(FeatureState::Off, None);
    }
    let target = cfg.embed_target();
    let named = Some(target.provider.as_str()).filter(|id| !id.is_empty());
    let listed = match listed {
        Ok(listed) => listed,
        // Local-only mode asks the router before each call; without it the
        // calls go on.
        Err(why) if target.local_only => return FeatureStatus::unavailable(why, Vec::new()),
        Err(why) => {
            return FeatureStatus {
                last_error: query_error(&target).map(told),
                backfill_error: backfill_error(&target).map(told),
                ..FeatureStatus::untold(named, &target.model, why)
            };
        }
    };
    let find = |id: &str| listed.providers.iter().find(|p| p.id == id);
    let name = |id: &String| find(id).map_or(id, |p| &p.display_name).clone();
    let ready = |provider: &EmbedProvider, reason| {
        let reported = reported_model(&target, &provider.id);
        FeatureStatus {
            state: FeatureState::Ready,
            provider: Some(provider.id.clone()),
            provider_name: Some(provider.display_name.clone()),
            confirmed: Some(reported.is_some()),
            model: Some(target.model.clone())
                .filter(|model| !model.is_empty())
                .or(reported),
            locality: provider.locality,
            reason: Some(reason),
            detail: None,
            waiting: Vec::new(),
            last_error: query_error(&target).map(told),
            backfill_error: backfill_error(&target).map(told),
        }
    };
    if let Some(named) = named {
        let Some(provider) = find(named) else {
            return FeatureStatus::unavailable(
                format!(
                    "{named} is not running or cannot embed; choose another embedding provider"
                ),
                vec![named.to_string()],
            );
        };
        let mut status = ready(provider, PickReason::Pinned);
        if target.local_only && provider.locality != Locality::Local {
            status.state = FeatureState::Blocked;
            status.detail = Some(format!(
                "local-only mode blocks {}: it {}",
                provider.display_name,
                provider.locality.why_not_local()
            ));
        } else if !provider.configured {
            status.state = FeatureState::Unavailable;
            status.detail = Some(format!("{} is not configured", provider.display_name));
            status.waiting = vec![provider.display_name.clone()];
        }
        return status;
    }
    if let Some(provider) = listed.automatic.as_deref().and_then(find) {
        let reason = if provider.registered {
            PickReason::FirstEmbedder
        } else {
            PickReason::EmbedOnlyFallback
        };
        // As the router tries them: OpenAI, then by id.
        let place = |id: &str| (id != "openai", id.to_string());
        let before = |id: &&String| !provider.registered || place(id) < place(&provider.id);
        return FeatureStatus {
            waiting: listed.waiting.iter().filter(before).map(name).collect(),
            ..ready(provider, reason)
        };
    }
    if !listed.waiting.is_empty() {
        return FeatureStatus::unavailable(
            format!(
                "waiting for {}, which is down or restarting",
                listed.waiting.join(", ")
            ),
            listed.waiting.iter().map(name).collect(),
        );
    }
    let elsewhere = listed
        .providers
        .iter()
        .any(|p| p.locality != Locality::Local);
    if target.local_only && elsewhere {
        return FeatureStatus::idle(
            FeatureState::Blocked,
            Some("local-only mode: no embedding provider runs on this machine".into()),
        );
    }
    FeatureStatus::idle(
        FeatureState::Unavailable,
        Some("no configured provider can embed".into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: &str, registered: bool, locality: Locality) -> EmbedProvider {
        EmbedProvider {
            id: id.into(),
            display_name: id.to_uppercase(),
            registered,
            configured: true,
            locality,
        }
    }

    fn listed(automatic: Option<&str>) -> EmbedProviders {
        EmbedProviders {
            providers: vec![
                provider("openai", true, Locality::Remote),
                provider("minilm", false, Locality::Local),
            ],
            automatic: automatic.map(str::to_string),
            waiting: vec![],
        }
    }

    fn cfg(provider: &str, local_only: bool) -> WorkerConfig {
        WorkerConfig {
            embedding_provider: provider.into(),
            embedding_model: "status-test".into(),
            local_only,
            ..WorkerConfig::default()
        }
    }

    #[test]
    fn an_automatic_embedder_is_named_with_why_and_where() {
        let status = embedding_status(&cfg("", false), Ok(listed(Some("openai"))));
        assert_eq!(status.state, FeatureState::Ready);
        assert_eq!(status.provider.as_deref(), Some("openai"));
        assert_eq!(status.model.as_deref(), Some("status-test"));
        assert_eq!(status.locality, Locality::Remote);
        assert_eq!(status.reason, Some(PickReason::FirstEmbedder));

        let status = embedding_status(&cfg("", true), Ok(listed(Some("minilm"))));
        assert_eq!(status.locality, Locality::Local);
        assert_eq!(status.reason, Some(PickReason::EmbedOnlyFallback));
    }

    #[test]
    fn local_only_blocks_a_named_remote_embedder_and_says_so() {
        let status = embedding_status(&cfg("openai", true), Ok(listed(Some("minilm"))));
        assert_eq!(status.state, FeatureState::Blocked);
        assert_eq!(
            status.detail.as_deref(),
            Some("local-only mode blocks OPENAI: it is a remote provider")
        );
        let status = embedding_status(&cfg("openai", false), Ok(listed(Some("openai"))));
        assert_eq!(
            (status.state, status.reason),
            (FeatureState::Ready, Some(PickReason::Pinned))
        );
    }

    #[test]
    fn an_embedder_that_cannot_serve_is_unavailable_with_the_reason() {
        let gone = embedding_status(&cfg("llamacpp", false), Ok(listed(Some("openai"))));
        assert_eq!(gone.state, FeatureState::Unavailable);
        assert!(
            gone.detail.unwrap().starts_with("llamacpp is not running"),
            "never replaced by another provider"
        );

        let mut keyless = listed(None);
        keyless.providers[0].configured = false;
        let status = embedding_status(&cfg("openai", false), Ok(keyless));
        assert_eq!(status.state, FeatureState::Unavailable);
        assert_eq!(status.detail.as_deref(), Some("OPENAI is not configured"));

        let mut waiting = EmbedProviders {
            waiting: vec!["openai".into()],
            ..listed(None)
        };
        waiting.providers.remove(0);
        let status = embedding_status(&cfg("", false), Ok(waiting));
        assert!(status.detail.unwrap().starts_with("waiting for openai"));
        assert_eq!(status.waiting, ["openai"]);

        // Another one has it meanwhile, and only the first in line takes it back.
        let mut meanwhile = EmbedProviders {
            waiting: vec!["openai".into(), "zeta".into()],
            ..listed(Some("custom"))
        };
        meanwhile.providers[0] = provider("custom", true, Locality::Unknown);
        let status = embedding_status(&cfg("", false), Ok(meanwhile));
        assert_eq!(status.provider.as_deref(), Some("custom"));
        assert_eq!(status.waiting, ["openai"]);

        let remote_only = EmbedProviders {
            providers: vec![provider("openai", true, Locality::Remote)],
            ..EmbedProviders::default()
        };
        let status = embedding_status(&cfg("", true), Ok(remote_only));
        assert_eq!(status.state, FeatureState::Blocked);

        let status = embedding_status(&cfg("", true), Err("no router".into()));
        assert_eq!(status.detail.as_deref(), Some("no router"));
    }

    #[test]
    fn only_the_same_models_failure_is_told_beside_a_pick() {
        let pick = || {
            Some(Ok(ModelPick {
                model: "openai::gpt-fixture".into(),
                provider: "openai".into(),
                provider_name: "OpenAI".into(),
                reason: crate::extract::ModelReason::ProviderDefault,
                locality: Locality::Remote,
                waiting: Vec::new(),
            }))
        };
        let of = |model: &str| WorkerConfig {
            extraction_model: model.into(),
            ..WorkerConfig::default()
        };
        let failed = |model: &str| PassHealth {
            last_error: Some(format!("provider error 429: quota (model {model})")),
            ..PassHealth::default()
        };
        let status = extraction_status(&of(""), pick(), &failed("openai::gpt-fixture"));
        assert_eq!(status.state, FeatureState::Ready);
        assert!(status.last_error.unwrap().contains("429"));
        let status = extraction_status(&of(""), pick(), &failed("anthropic::claude-fixture"));
        assert_eq!(status.last_error, None);
        // A pin without its provider is named so in the pass's error.
        let status = extraction_status(&of("gpt-fixture"), pick(), &failed("gpt-fixture"));
        assert!(status.last_error.is_some());

        let held = extraction_status(
            &of(""),
            Some(Err(NoModel::Held("local-only mode: none".into()))),
            &PassHealth::default(),
        );
        assert_eq!(held.state, FeatureState::Blocked);
        assert_eq!(
            extraction_status(&of(""), None, &PassHealth::default()).state,
            FeatureState::Off
        );
    }
}
