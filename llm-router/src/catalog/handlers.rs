//! The `router::models::list` / `get` / `supports` iii functions.
//!
//! Engine-backed coverage: tests/integration.rs (reconcile, restart restore).
use std::sync::Arc;

use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;

use crate::provider_scaffold::inputs::usable;
use crate::types::inputs::{InputKind, InputTransport};
use crate::types::model::Model;

use crate::types::router::{
    ModelBudgetRequest, ModelBudgetResponse, ModelGetRequest, ModelGetResponse, ModelsListRequest,
    ModelsListResponse, ModelsSupportsRequest, ModelsSupportsResponse,
};
use crate::{
    chat::output_tokens::resolve_max_output_tokens,
    config::state::{ConfigCell, snapshot},
    registry::store::RegistryStore,
};

use super::queries::{models_get, models_list, models_supports};
use super::store::CatalogStore;

pub fn make_models_list(
    catalog: Arc<CatalogStore>,
) -> impl Fn(ModelsListRequest) -> BoxFuture<'static, Result<ModelsListResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |req: ModelsListRequest| {
        let catalog = catalog.clone();
        Box::pin(async move {
            let models = models_list(
                &catalog,
                req.provider.as_deref(),
                req.capability.as_deref(),
                req.modality.unwrap_or_default(),
            )
            .await;
            Ok(ModelsListResponse { models })
        })
    }
}

pub fn make_models_get(
    catalog: Arc<CatalogStore>,
) -> impl Fn(ModelGetRequest) -> BoxFuture<'static, Result<Option<ModelGetResponse>, Error>>
+ Send
+ Sync
+ 'static {
    move |req: ModelGetRequest| {
        let catalog = catalog.clone();
        Box::pin(async move {
            // provider defaults to "" on the wire — treat empty as unset so
            // id-only lookups resolve when the id is unambiguous.
            let provider = (!req.provider.is_empty()).then_some(req.provider.as_str());
            let model = models_get(&catalog, provider, &req.id).await;
            // null when unregistered (the cold-window signal)
            Ok(model.map(|model| ModelGetResponse { model }))
        })
    }
}

pub fn make_models_budget(
    catalog: Arc<CatalogStore>,
    registry: Arc<RegistryStore>,
    config: ConfigCell,
) -> impl Fn(ModelBudgetRequest) -> BoxFuture<'static, Result<Option<ModelBudgetResponse>, Error>>
+ Send
+ Sync
+ 'static {
    move |req: ModelBudgetRequest| {
        let (catalog, registry, config) = (catalog.clone(), registry.clone(), config.clone());
        Box::pin(async move {
            let provider = (!req.provider.is_empty()).then_some(req.provider.as_str());
            let Some(model) = models_get(&catalog, provider, &req.id).await else {
                return Ok(None);
            };
            let Some(record) = registry.get(&model.provider).await else {
                return Ok(None);
            };
            let config = snapshot(&config);
            // The model is known here, so an uncapped router resolves to the
            // model's own ceiling: that is both what `router::chat` forwards
            // and what context assembly must reserve for output.
            let effective_max_output_tokens = resolve_max_output_tokens(
                req.max_output_tokens,
                config
                    .provider_slice(&model.provider)
                    .and_then(|slice| slice.get("max_tokens"))
                    .and_then(serde_json::Value::as_u64),
                Some(model.max_output_tokens),
                record
                    .declaration
                    .defaults
                    .as_ref()
                    .and_then(|defaults| defaults.max_tokens)
                    .unwrap_or(8192),
                config.settings().output_token_max,
            )
            .unwrap_or(model.max_output_tokens);
            Ok(Some(ModelBudgetResponse {
                model,
                effective_max_output_tokens,
            }))
        })
    }
}

/// The capability that asks whether a chat with this model may hold audio.
/// Unlike the flags of a catalog entry it depends on the build that serves the
/// provider now as well, so `router::models::supports` alone answers it.
pub const AUDIO_INPUT: &str = "audio_input";

/// What `router::chat` checks before it sends audio, asked ahead of time.
async fn takes_audio(iii: &IIIClient, model: &Model) -> bool {
    let stream = format!("provider::{}::stream", model.provider);
    let Ok(declared) = crate::chat::chat::serving_inputs(iii, &stream).await else {
        return false;
    };
    usable(Some(model), declared.as_deref())
        .iter()
        .any(|m| m.kind == InputKind::Audio && m.transport == InputTransport::Inline)
}

pub fn make_models_supports(
    iii: IIIClient,
    catalog: Arc<CatalogStore>,
) -> impl Fn(ModelsSupportsRequest) -> BoxFuture<'static, Result<ModelsSupportsResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |req: ModelsSupportsRequest| {
        let (iii, catalog) = (iii.clone(), catalog.clone());
        Box::pin(async move {
            // Same empty-as-unset rule as `get`/`budget`: supports must answer
            // for every id `get` resolves, or capability gates silently
            // downgrade (harness output contracts fell to `submit_result`).
            let provider = (!req.provider.is_empty()).then_some(req.provider.as_str());
            let supported = if req.capability == AUDIO_INPUT {
                match models_get(&catalog, provider, &req.id).await {
                    Some(model) => takes_audio(&iii, &model).await,
                    None => false,
                }
            } else {
                models_supports(&catalog, provider, &req.id, &req.capability).await
            };
            Ok(ModelsSupportsResponse { supported })
        })
    }
}
