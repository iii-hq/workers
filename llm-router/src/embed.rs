//! `router::embed` — one front door for text embeddings, mirroring the
//! chat surface's shape: callers name a provider or let the router pick
//! one from its own provider registry. Providers implement
//! `provider::<id>::embed` (batch in, one vector per input, order
//! preserved); registered providers without the surface are skipped on a
//! function-not-found, so a new embed-capable provider needs zero router
//! changes to serve embeddings. An auto-pick also moves past a provider
//! that is not configured for good (no api key, a missing secret), but
//! never past a transient failure. When every registered provider has no
//! embed surface or is not configured for good, an auto-pick tries
//! embed-only providers last: a live `provider::<id>::embed` from a worker
//! that never declared itself (it serves no chat models, so it has no
//! place in the provider list). A registered provider whose `embed` has
//! answered before (its record's `embeds` flag) and that this router saw
//! live in the last 15 minutes blocks that fallback while its `embed` is
//! not found, whatever else of it is live: its vectors are the space
//! callers hold, and it is most likely restarting. One gone for longer
//! (removed, say) or never seen embedding does not block.

use std::future::Future;
use std::sync::Arc;

use futures::future::{BoxFuture, join_all};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::state::{ConfigCell, snapshot};
use crate::registry::resolve::{
    ensure_provider_secret, provider_locality, resolve_provider_config, unconfigured_for_good,
};
use crate::registry::store::{ProviderRecord, RegistryStore};
use crate::secrets::SecretCache;
use crate::types::errors::{is_function_not_found, is_provider_unconfigured};
use crate::types::router::ProviderLocality;

const EMBED_TIMEOUT_MS: u64 = 30_000;
/// Bound on the embed-only discovery list, so a slow engine cannot eat
/// the caller's whole budget before any provider is tried.
const LIST_TIMEOUT_MS: u64 = 5_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RouterEmbedRequest {
    /// Embedding model id; the provider's default when omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// Provider id (e.g. `openai`); the first embed-capable provider in
    /// the live registry when omitted.
    #[serde(default)]
    pub provider: Option<String>,
    /// Texts to embed, one vector returned per input, order preserved.
    pub input: Vec<String>,
    /// Only call a provider whose locality is `local`. A named provider that
    /// is not is refused, an automatic pick skips it. A router without
    /// `router::embed::providers` ignores this field.
    #[serde(default)]
    pub local_only: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct RouterEmbedResponse {
    pub provider: String,
    pub model: String,
    /// One embedding per input, in input order.
    pub embeddings: Vec<Vec<f32>>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct EmbedProvidersRequest {
    /// Pick `automatic` as a `router::embed` call with `local_only` would.
    #[serde(default)]
    pub local_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct EmbedProviderInfo {
    pub id: String,
    pub display_name: String,
    /// False for an embed-only worker, which never declares itself and is
    /// tried after every registered provider.
    pub registered: bool,
    /// Whether a registered provider has what it needs to be called. Always
    /// true for an embed-only worker: only a call can tell. With `local_only`,
    /// a provider that is not local is told from what the router already
    /// knows: its secret is not looked up.
    pub configured: bool,
    pub locality: ProviderLocality,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EmbedProvidersResponse {
    /// Providers with a live embed surface, in the order an automatic pick
    /// tries them.
    pub providers: Vec<EmbedProviderInfo>,
    /// The provider a `router::embed` call that names none reaches now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automatic: Option<String>,
    /// Providers whose embeddings callers may hold and that are down or
    /// restarting: until they return, an automatic pick fails instead of
    /// trying an embed-only worker.
    pub waiting: Vec<String>,
}

/// One provider attempt. `Ok(None)` = this provider has no embed surface
/// (function not found) — try the next.
async fn try_provider(
    iii: &IIIClient,
    provider: &str,
    model: &Option<String>,
    input: &[String],
    local_only: bool,
) -> Result<Option<RouterEmbedResponse>, Error> {
    let mut payload = json!({ "model": model, "input": input });
    if local_only {
        // The provider checks the endpoint it is about to call.
        payload["local_only"] = json!(true);
    }
    let reply = iii
        .call(CallRequest {
            function_id: format!("provider::{provider}::embed"),
            payload,
            action: None,
            timeout_ms: Some(EMBED_TIMEOUT_MS),
        })
        .await;
    let reply = match reply {
        Ok(v) => v,
        Err(e) if is_function_not_found(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let model = reply
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| {
            Error::Handler(format!(
                "router/bad_provider_response: provider::{provider}::embed returned no model"
            ))
        })?;
    let embeddings: Vec<Vec<f32>> = reply
        .get("embeddings")
        .cloned()
        .and_then(|e| serde_json::from_value(e).ok())
        .ok_or_else(|| {
            Error::Handler(format!(
                "router/bad_provider_response: provider::{provider}::embed returned no embeddings array"
            ))
        })?;
    // Callers zip vectors back onto their inputs by position; a count
    // mismatch would misattribute every vector after the gap.
    if embeddings.len() != input.len() {
        return Err(Error::Handler(format!(
            "router/bad_provider_response: provider::{provider}::embed returned {} embeddings for {} inputs",
            embeddings.len(),
            input.len()
        )));
    }
    Ok(Some(RouterEmbedResponse {
        provider: provider.to_string(),
        model,
        embeddings,
    }))
}

pub fn make_embed(
    iii: IIIClient,
    registry: Arc<RegistryStore>,
    config: ConfigCell,
    secrets: Arc<SecretCache>,
) -> impl Fn(RouterEmbedRequest) -> BoxedEmbedFuture + Send + Sync + 'static {
    move |req: RouterEmbedRequest| {
        let iii = iii.clone();
        let registry = registry.clone();
        let config = snapshot(&config);
        let secrets = secrets.clone();
        Box::pin(async move {
            if req.input.is_empty() {
                return Err(Error::Handler(
                    "router/invalid_input: input must not be empty".into(),
                ));
            }
            let explicit = req.provider.filter(|p| !p.trim().is_empty());
            let auto = explicit.is_none();
            let local_only = req.local_only;
            let records_now = in_auto_order(registry.list().await);
            let registered: Vec<String> = records_now
                .iter()
                .map(|record| record.declaration.id.clone())
                .collect();
            let candidates: Vec<String> = match explicit {
                Some(p) => {
                    if local_only {
                        let locality = match records_now.iter().find(|r| r.declaration.id == p) {
                            Some(record) => provider_locality(&config, &record.declaration),
                            None => embed_only_locality(&iii, &p).await?,
                        };
                        require_local(&p, locality, config.relay_problem(&p))?;
                    }
                    vec![p]
                }
                None => records_now
                    .iter()
                    .filter(|record| {
                        !local_only
                            || provider_locality(&config, &record.declaration)
                                == ProviderLocality::Local
                    })
                    .map(|record| record.declaration.id.clone())
                    .collect(),
            };
            let (lister, records) = (iii.clone(), registry.clone());
            let resp = first_embedding(
                candidates,
                auto,
                |provider| {
                    let (iii, model, input) = (iii.clone(), req.model.clone(), req.input.clone());
                    async move { try_provider(&iii, &provider, &model, &input, local_only).await }
                },
                |provider| {
                    let (config, secrets) = (config.clone(), secrets.clone());
                    async move { unconfigured_for_good(&config, &provider, &secrets).await }
                },
                |not_found| async move {
                    let awaited = records.awaited_embedders().await;
                    embed_only_ids(&lister, &registered, &awaited, &not_found, local_only).await
                },
            )
            .await
            .map_err(|error| match error {
                Error::Handler(message)
                    if local_only && message.starts_with("router/no_embed_provider") =>
                {
                    Error::Handler(format!(
                        "{message} (local_only: only providers that run on this machine count)"
                    ))
                }
                other => other,
            })?;
            // Off the reply path: the first answer costs one state write.
            let provider = resp.provider.clone();
            tokio::spawn(async move { registry.mark_embeds(&provider).await });
            Ok(resp)
        })
    }
}

/// Registered providers in the order an automatic pick tries them: by id, with
/// `openai` swapped to the front so the default choice is deterministic. The
/// swap is kept as it always was: another order would move callers that name
/// no provider to a different one.
fn in_auto_order(mut records: Vec<ProviderRecord>) -> Vec<ProviderRecord> {
    records.sort_by(|a, b| a.declaration.id.cmp(&b.declaration.id));
    if let Some(pos) = records.iter().position(|r| r.declaration.id == "openai") {
        records.swap(0, pos);
    }
    records
}

/// Refuses a named provider a `local_only` call may not reach.
/// `relay_problem` is what is wrong with its `relay_urls`.
pub(crate) fn require_local(
    provider: &str,
    locality: ProviderLocality,
    relay_problem: Option<String>,
) -> Result<(), Error> {
    match locality {
        ProviderLocality::Local => Ok(()),
        ProviderLocality::Remote => Err(Error::Handler(format!(
            "router/not_local: {provider} is a remote provider and the call is local_only"
        ))),
        ProviderLocality::Unknown => Err(Error::Handler(match relay_problem {
            Some(problem) => format!(
                "router/not_local: {provider} may pass requests on and the call is local_only: {problem}"
            ),
            None => format!(
                "router/not_local: {provider} does not say where it runs and the call is local_only"
            ),
        })),
    }
}

/// Every live `provider::*` function, embed surfaces included: they are
/// tagged internal (never agent-discovered), and the default list hides
/// exactly those.
pub(crate) async fn list_provider_functions(iii: &IIIClient) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: "engine::functions::list".into(),
        payload: json!({ "prefix": "provider::", "include_internal": true }),
        action: None,
        timeout_ms: Some(LIST_TIMEOUT_MS),
    })
    .await
}

/// The namespace a `provider::<id>::*` function is called in: this worker's own.
pub(crate) fn own_namespace(iii: &IIIClient) -> String {
    iii.namespace().unwrap_or_else(|| "default".into())
}

/// What an embed-only worker says about where it runs.
async fn embed_only_locality(iii: &IIIClient, id: &str) -> Result<ProviderLocality, Error> {
    let listed = list_provider_functions(iii).await?;
    Ok(listed_locality(&listed, &own_namespace(iii), id))
}

/// The `locality` in the metadata of `provider::<id>::embed`: the only word
/// of a worker that never declares itself. More than one live registration
/// counts as its least local one.
fn listed_locality(listed: &Value, namespace: &str, id: &str) -> ProviderLocality {
    let function_id = format!("provider::{id}::embed");
    let mut found = None;
    for row in rows_in(listed, namespace).filter(|row| row["function_id"] == function_id.as_str()) {
        let locality = serde_json::from_value(row["metadata"]["locality"].clone())
            .unwrap_or(ProviderLocality::Unknown);
        if found.is_none() || locality != ProviderLocality::Local {
            found = Some(locality);
        }
    }
    found.unwrap_or(ProviderLocality::Unknown)
}

/// `router::embed::providers`: what an automatic `router::embed` would do,
/// without calling a provider.
pub fn make_embed_providers(
    iii: IIIClient,
    registry: Arc<RegistryStore>,
    config: ConfigCell,
    secrets: Arc<SecretCache>,
) -> impl Fn(EmbedProvidersRequest) -> BoxFuture<'static, Result<EmbedProvidersResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |req: EmbedProvidersRequest| {
        let (iii, registry, secrets) = (iii.clone(), registry.clone(), secrets.clone());
        let config = snapshot(&config);
        Box::pin(async move {
            let listed = list_provider_functions(&iii).await?;
            let namespace = own_namespace(&iii);
            let surfaces = provider_surfaces(&listed, &namespace);
            let live = |id: &str| surfaces.contains(&(id, "embed"));
            let records = in_auto_order(registry.list().await);
            let awaited = registry.awaited_embedders().await;
            let eligible = |locality| !req.local_only || locality == ProviderLocality::Local;
            // One concurrent round for the secrets of the providers that count.
            join_all(
                records
                    .iter()
                    .map(|record| &record.declaration)
                    .filter(|d| live(&d.id) && eligible(provider_locality(&config, d)))
                    .map(|d| ensure_provider_secret(&config, &d.id, &secrets)),
            )
            .await;
            let mut providers = Vec::new();
            let mut waiting = Vec::new();
            for record in &records {
                let declaration = &record.declaration;
                let locality = provider_locality(&config, declaration);
                if !live(&declaration.id) {
                    if eligible(locality) && awaited.contains(&declaration.id) {
                        waiting.push(declaration.id.clone());
                    }
                    continue;
                }
                // As the automatic pick: only a provider that stays without a
                // credential is passed over, not one whose secret is late.
                let configured = resolve_provider_config(&config, declaration, &secrets)
                    .resolved
                    .configured
                    || (eligible(locality)
                        && !unconfigured_for_good(&config, &declaration.id, &secrets).await);
                providers.push(EmbedProviderInfo {
                    id: declaration.id.clone(),
                    display_name: declaration
                        .display_name
                        .clone()
                        .unwrap_or_else(|| declaration.id.clone()),
                    registered: true,
                    configured,
                    locality,
                });
            }
            let registered: Vec<String> =
                records.iter().map(|r| r.declaration.id.clone()).collect();
            for id in embed_only(&surfaces, &registered) {
                providers.push(EmbedProviderInfo {
                    locality: listed_locality(&listed, &namespace, &id),
                    display_name: id.clone(),
                    id,
                    registered: false,
                    configured: true,
                });
            }
            Ok(EmbedProvidersResponse {
                automatic: automatic_provider(&providers, &waiting, req.local_only),
                providers,
                waiting,
            })
        })
    }
}

/// The first provider an automatic pick may use, `providers` in its order.
fn automatic_provider(
    providers: &[EmbedProviderInfo],
    waiting: &[String],
    local_only: bool,
) -> Option<String> {
    providers
        .iter()
        .filter(|p| !local_only || p.locality == ProviderLocality::Local)
        .find(|p| p.configured && (p.registered || waiting.is_empty()))
        .map(|p| p.id.clone())
}

/// Embed-only providers: a live `provider::<id>::embed` whose id never
/// declared itself to the router. A worker that serves embeddings and no
/// chat (iii-directory's local MiniLM) stays out of `router::provider::list`
/// this way, so model pickers never show it as a provider without models.
/// Alphabetical; empty when the engine cannot list functions. An error
/// when a provider whose vectors callers may hold is not serving right
/// now (see [`fallback_ids`]).
async fn embed_only_ids(
    iii: &IIIClient,
    registered: &[String],
    awaited: &[String],
    not_found: &[String],
    local_only: bool,
) -> Result<Vec<String>, Error> {
    match list_provider_functions(iii).await {
        Ok(value) => {
            let namespace = own_namespace(iii);
            let mut ids = fallback_ids(&value, &namespace, registered, awaited, not_found)
                .map_err(Error::Handler)?;
            if local_only {
                ids.retain(|id| listed_locality(&value, &namespace, id) == ProviderLocality::Local);
            }
            Ok(ids)
        }
        Err(e) => {
            tracing::debug!(error = %e, "embed-only provider discovery failed");
            Ok(Vec::new())
        }
    }
}

/// The rows of an `engine::functions::list` reply in `namespace` (a row
/// without one is in `default`). The engine lists every namespace.
fn rows_in<'a>(listed: &'a Value, namespace: &'a str) -> impl Iterator<Item = &'a Value> + 'a {
    listed
        .get("functions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(move |row| {
            row.get("namespace")
                .and_then(Value::as_str)
                .unwrap_or("default")
                == namespace
        })
}

/// `(id, surface)` of every `provider::<id>::<surface>` row in `namespace`.
pub(crate) fn provider_surfaces<'a>(
    listed: &'a Value,
    namespace: &'a str,
) -> Vec<(&'a str, &'a str)> {
    rows_in(listed, namespace)
        .filter_map(|row| {
            row.get("function_id")?
                .as_str()?
                .strip_prefix("provider::")?
                .split_once("::")
        })
        .filter(|(id, _)| !id.is_empty())
        .collect()
}

/// After every registered candidate failed to serve: the embed-only ids to
/// try (a live `embed`, no `on_router_ready` since they never declare, not
/// registered), or a `router/provider_unavailable` message when one of
/// `not_found` is `awaited` (`ProviderRecord::awaited_embedder`): falling
/// back would switch the caller's vector space, whatever else of it is live
/// (`listed` plays no part). Callers retry later, as on any failure.
fn fallback_ids(
    listed: &Value,
    namespace: &str,
    registered: &[String],
    awaited: &[String],
    not_found: &[String],
) -> Result<Vec<String>, String> {
    let waiting: Vec<&str> = not_found
        .iter()
        .filter(|&id| awaited.contains(id))
        .map(String::as_str)
        .collect();
    if !waiting.is_empty() {
        return Err(format!(
            "router/provider_unavailable: waiting for {} (down or restarting); embed-only \
             providers are not tried meanwhile",
            waiting.join(", ")
        ));
    }
    Ok(embed_only(
        &provider_surfaces(listed, namespace),
        registered,
    ))
}

/// The ids with a live `embed`, no `on_router_ready` and no registration, by
/// id.
fn embed_only(surfaces: &[(&str, &str)], registered: &[String]) -> Vec<String> {
    let has = |id: &str, surface: &str| surfaces.contains(&(id, surface));
    let mut ids: Vec<String> = surfaces
        .iter()
        .filter(|(id, surface)| {
            *surface == "embed"
                && !has(id, "on_router_ready")
                && !registered.iter().any(|r| r == id)
        })
        .map(|(id, _)| id.to_string())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Walk the candidates in order. `Ok(None)` (no embed surface) moves on;
/// so does, on an auto-pick (`auto`), a provider that reports itself not
/// configured when the router's own state says that lasts (`for_good`).
/// Any other error is returned as is: falling back past a transient
/// failure (an upstream error, a secrets outage) would embed the same
/// caller's corpus into another model's vector space, and callers cannot
/// tell the spaces apart (they retry later instead). An auto-pick that
/// runs out asks `more` once (the embed-only providers), passing the
/// candidates whose surface was not found; its error is returned as is.
/// Never when a registered provider answered, so a working setup pays no
/// extra lookup.
async fn first_embedding<F, Fut, G, GFut, M, MFut>(
    mut candidates: Vec<String>,
    auto: bool,
    mut attempt: F,
    mut for_good: G,
    more: M,
) -> Result<RouterEmbedResponse, Error>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<Option<RouterEmbedResponse>, Error>>,
    G: FnMut(String) -> GFut,
    GFut: Future<Output = bool>,
    M: FnOnce(Vec<String>) -> MFut,
    MFut: Future<Output = Result<Vec<String>, Error>>,
{
    let mut more = auto.then_some(more);
    let mut unconfigured = Vec::new();
    let mut not_found = Vec::new();
    let mut next = 0;
    loop {
        if next == candidates.len() {
            match more.take() {
                Some(more) => candidates.extend(more(std::mem::take(&mut not_found)).await?),
                None => break,
            }
            if next == candidates.len() {
                break;
            }
        }
        let provider = candidates[next].clone();
        next += 1;
        match attempt(provider.clone()).await {
            Ok(Some(resp)) => return Ok(resp),
            Ok(None) => not_found.push(provider),
            Err(e) if auto && is_provider_unconfigured(&e) && for_good(provider.clone()).await => {
                unconfigured.push(provider)
            }
            Err(e) => return Err(e),
        }
    }
    if candidates.is_empty() {
        return Err(Error::Handler(
            "router/no_embed_provider: no providers are registered".into(),
        ));
    }
    let detail = if unconfigured.is_empty() {
        String::new()
    } else {
        format!("; not configured: {}", unconfigured.join(", "))
    };
    Err(Error::Handler(format!(
        "router/no_embed_provider: none of the providers ({}) can serve \
         provider::<id>::embed{detail}",
        candidates.join(", ")
    )))
}

type BoxedEmbedFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<RouterEmbedResponse, Error>> + Send>>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn ok(provider: &str) -> RouterEmbedResponse {
        RouterEmbedResponse {
            provider: provider.into(),
            model: format!("{provider}-model"),
            embeddings: vec![vec![1.0]],
        }
    }

    fn remote(message: &str) -> Error {
        Error::Remote {
            code: "invocation_failed".into(),
            message: format!("handler error: {message}"),
            stacktrace: None,
        }
    }

    fn candidates() -> Vec<String> {
        vec!["openai".into(), "llamacpp".into()]
    }

    async fn openai_unconfigured(p: String) -> Result<Option<RouterEmbedResponse>, Error> {
        match p.as_str() {
            "openai" => Err(remote("provider/not_configured: no api_key")),
            _ => Ok(Some(ok(&p))),
        }
    }

    async fn no_more(_: Vec<String>) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }

    async fn minilm(_: Vec<String>) -> Result<Vec<String>, Error> {
        Ok(vec!["minilm".to_string()])
    }

    #[tokio::test]
    async fn an_auto_pick_moves_past_a_provider_unconfigured_for_good() {
        let resp = first_embedding(
            candidates(),
            true,
            openai_unconfigured,
            |_| async { true },
            no_more,
        )
        .await
        .unwrap();
        assert_eq!(resp.provider, "llamacpp");
    }

    #[tokio::test]
    async fn an_unresolved_secret_is_transient_and_returned() {
        // The provider says "not configured" while its secret is still
        // resolving (or the secrets worker is down): no fallback.
        let err = first_embedding(
            candidates(),
            true,
            openai_unconfigured,
            |_| async { false },
            no_more,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("provider/not_configured"));
    }

    #[tokio::test]
    async fn a_transient_failure_is_returned_not_fallen_back_from() {
        let upstream = |p: String| async move {
            match p.as_str() {
                "openai" => Err(remote("provider/upstream_status: 503")),
                _ => Ok(Some(ok(&p))),
            }
        };
        let err = first_embedding(candidates(), true, upstream, |_| async { true }, no_more)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("provider/upstream_status: 503"));
    }

    #[tokio::test]
    async fn an_explicit_provider_is_never_substituted() {
        let asked = AtomicBool::new(false);
        let err = first_embedding(
            vec!["openai".to_string()],
            false,
            openai_unconfigured,
            |_| async { true },
            |_| async {
                asked.store(true, Ordering::SeqCst);
                Ok(vec!["minilm".to_string()])
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("provider/not_configured"));
        assert!(!asked.load(Ordering::SeqCst), "no embed-only discovery");
    }

    #[tokio::test]
    async fn none_left_names_the_unconfigured_ones() {
        let no_surface = |p: String| async move {
            match p.as_str() {
                "openai" => Err(remote("provider/not_configured: no api_key")),
                _ => Ok(None),
            }
        };
        let err = first_embedding(candidates(), true, no_surface, |_| async { true }, no_more)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("router/no_embed_provider"), "{msg}");
        assert!(msg.contains("not configured: openai"), "{msg}");
    }

    /// Only `minilm` serves; every registered provider lacks the surface.
    async fn only_minilm(p: String) -> Result<Option<RouterEmbedResponse>, Error> {
        Ok((p == "minilm").then(|| ok(&p)))
    }

    #[tokio::test]
    async fn embed_only_providers_are_tried_after_the_registered_ones() {
        let resp = first_embedding(candidates(), true, only_minilm, |_| async { true }, minilm)
            .await
            .unwrap();
        assert_eq!(resp.provider, "minilm");

        let alone = first_embedding(Vec::new(), true, only_minilm, |_| async { true }, minilm)
            .await
            .unwrap();
        assert_eq!(alone.provider, "minilm", "no provider registered at all");
    }

    #[tokio::test]
    async fn a_registered_provider_that_serves_skips_discovery() {
        let asked = AtomicBool::new(false);
        let resp = first_embedding(
            candidates(),
            true,
            |p: String| async move { Ok(Some(ok(&p))) },
            |_| async { true },
            |_| async {
                asked.store(true, Ordering::SeqCst);
                Ok(Vec::new())
            },
        )
        .await
        .unwrap();
        assert_eq!(resp.provider, "openai");
        assert!(!asked.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn an_embed_only_provider_unconfigured_is_named_too() {
        let err = first_embedding(
            Vec::new(),
            true,
            |_| async { Err(remote("provider/not_configured: MiniLM bundle missing")) },
            |_| async { true },
            minilm,
        )
        .await
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("router/no_embed_provider"), "{msg}");
        assert!(msg.contains("not configured: minilm"), "{msg}");

        let nothing = first_embedding(Vec::new(), true, only_minilm, |_| async { true }, no_more)
            .await
            .unwrap_err();
        assert!(nothing.to_string().contains("no providers are registered"));
    }

    #[tokio::test]
    async fn a_blocked_fallback_is_returned_and_nothing_else_is_tried() {
        let tried = std::sync::Mutex::new(Vec::new());
        let err = first_embedding(
            candidates(),
            true,
            |p: String| {
                tried.lock().unwrap().push(p);
                async { Ok(None) }
            },
            |_| async { true },
            |not_found| async move {
                assert_eq!(
                    not_found,
                    candidates(),
                    "every registered miss is passed on"
                );
                Err(Error::Handler(
                    "router/provider_unavailable: waiting for openai".into(),
                ))
            },
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("router/provider_unavailable"),
            "{err}"
        );
        assert_eq!(*tried.lock().unwrap(), candidates(), "minilm never tried");
    }

    fn info(id: &str, registered: bool, locality: ProviderLocality) -> EmbedProviderInfo {
        EmbedProviderInfo {
            id: id.into(),
            display_name: id.into(),
            registered,
            configured: true,
            locality,
        }
    }

    #[test]
    fn the_preview_picks_what_an_automatic_call_reaches() {
        use ProviderLocality::{Local, Remote, Unknown};
        let mut providers = vec![
            info("openai", true, Remote),
            info("custom", true, Unknown),
            info("llamacpp", true, Local),
            info("minilm", false, Local),
        ];
        let pick = |providers: &[EmbedProviderInfo], waiting: &[String], local_only| {
            automatic_provider(providers, waiting, local_only)
        };
        assert_eq!(pick(&providers, &[], false).as_deref(), Some("openai"));
        // Neither a remote provider nor one that does not say is local.
        assert_eq!(pick(&providers, &[], true).as_deref(), Some("llamacpp"));

        providers[0].configured = false;
        assert_eq!(pick(&providers, &[], false).as_deref(), Some("custom"));

        let fallback = [info("minilm", false, Local)];
        assert_eq!(pick(&fallback, &[], true).as_deref(), Some("minilm"));
        assert_eq!(pick(&fallback, &ids(&["openai"]), false), None);
        assert_eq!(pick(&providers[..2], &[], true), None);
    }

    #[test]
    fn an_embed_only_worker_is_local_only_when_it_says_so() {
        let embed = |id: &str, metadata: Value| json!({ "function_id": format!("provider::{id}::embed"), "metadata": metadata });
        let listed = json!({ "functions": [
            embed("minilm", json!({ "internal": true, "locality": "local" })),
            embed("silent", json!({ "internal": true })),
            embed("cloud", json!({ "locality": "remote" })),
            embed("odd", json!({ "locality": "lan" })),
            embed("twice", json!({ "locality": "local" })),
            embed("twice", json!({ "locality": "remote" })),
        ]});
        for (id, want) in [
            ("minilm", ProviderLocality::Local),
            ("silent", ProviderLocality::Unknown),
            ("cloud", ProviderLocality::Remote),
            ("odd", ProviderLocality::Unknown),
            ("twice", ProviderLocality::Remote),
            ("absent", ProviderLocality::Unknown),
        ] {
            assert_eq!(listed_locality(&listed, "default", id), want, "{id}");
        }
        assert_eq!(
            listed_locality(&listed, "other", "minilm"),
            ProviderLocality::Unknown
        );
    }

    #[test]
    fn the_automatic_order_swaps_openai_to_the_front() {
        let record = |id: &str| -> ProviderRecord {
            serde_json::from_value(json!({
                "declaration": { "id": id }, "token_hash": "", "worker_id": null,
                "available": true, "registered_at": 0,
            }))
            .unwrap()
        };
        let order = |list: &[&str]| -> Vec<String> {
            in_auto_order(list.iter().map(|id| record(id)).collect())
                .into_iter()
                .map(|r| r.declaration.id)
                .collect()
        };
        assert_eq!(
            order(&["xai", "openai", "llamacpp", "custom"]),
            ["openai", "llamacpp", "custom", "xai"]
        );
        assert_eq!(order(&["xai", "custom"]), ["custom", "xai"]);
    }

    #[test]
    fn a_named_provider_that_is_not_local_is_refused() {
        assert!(require_local("minilm", ProviderLocality::Local, None).is_ok());
        for locality in [ProviderLocality::Remote, ProviderLocality::Unknown] {
            let error = require_local("openai", locality, None)
                .unwrap_err()
                .to_string();
            assert!(error.contains("router/not_local: openai"), "{error}");
        }
        let problem = Some("entry 2 of relay_urls is not an address".into());
        let error = require_local("openai", ProviderLocality::Unknown, problem)
            .unwrap_err()
            .to_string();
        assert!(error.contains("router/not_local: openai"), "{error}");
        assert!(error.contains("entry 2 of relay_urls"), "{error}");
    }

    fn row(function_id: &str) -> Value {
        json!({ "function_id": function_id, "namespace": "default" })
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn embed_only_ids_are_live_embed_surfaces_nobody_declared() {
        let listed = json!({ "functions": [
            row("provider::openai::embed"),
            row("provider::openai::on_router_ready"),
            row("provider::minilm::embed"),
            row("provider::minilm::embed"),
            row("provider::anthropic::on_router_ready"),
            row("provider::anthropic::stream"),
            row("provider::a::b::embed"),
            row("provider::::embed"),
            row("directory::embed"),
            { "function_id": 7 },
            // No namespace field: the default one.
            { "function_id": "provider::local::embed" },
        ]});
        let registered = ids(&["openai", "anthropic"]);
        assert_eq!(
            fallback_ids(&listed, "default", &registered, &[], &ids(&["anthropic"])),
            Ok(ids(&["local", "minilm"])),
            "a live chat-only provider is known to have no embed surface"
        );
        assert_eq!(
            fallback_ids(&json!({}), "default", &[], &[], &[]),
            Ok(Vec::new())
        );
    }

    #[test]
    fn only_an_awaited_embedder_blocks_the_fallback_whatever_of_it_is_live() {
        let openai = ids(&["openai"]);
        let minilm = row("provider::minilm::embed");
        let liveness = [
            json!({ "functions": [minilm.clone()] }), // down
            json!({ "functions": [row("provider::openai::stream"), minilm.clone()] }), // partly back
            json!({ "functions": [row("provider::openai::embed"), minilm.clone()] }),  // back
        ];
        for listed in &liveness {
            let err = fallback_ids(listed, "default", &openai, &openai, &openai).unwrap_err();
            assert!(
                err.starts_with("router/provider_unavailable: waiting for openai"),
                "{err}"
            );
            // Not awaited (never seen embedding, or gone past the grace
            // window: removed), or not a miss (keyless): falls back.
            assert_eq!(
                fallback_ids(listed, "default", &openai, &[], &openai),
                Ok(ids(&["minilm"]))
            );
            assert_eq!(
                fallback_ids(listed, "default", &openai, &openai, &[]),
                Ok(ids(&["minilm"]))
            );
        }
    }

    #[test]
    fn a_declaring_provider_is_never_tried_as_embed_only() {
        // Registered or not (it has not re-declared yet), it is no fallback.
        let listed = json!({ "functions": [
            row("provider::openai::embed"),
            row("provider::openai::on_router_ready"),
            row("provider::minilm::embed"),
        ]});
        assert_eq!(
            fallback_ids(&listed, "default", &[], &[], &[]),
            Ok(ids(&["minilm"]))
        );
    }

    #[test]
    fn only_the_routers_own_namespace_counts() {
        let listed = json!({ "functions": [
            { "function_id": "provider::minilm::embed", "namespace": "default" },
            { "function_id": "provider::other::embed", "namespace": "my-ns" },
        ]});
        assert_eq!(
            fallback_ids(&listed, "my-ns", &[], &[], &[]),
            Ok(ids(&["other"]))
        );
        assert_eq!(
            fallback_ids(&listed, "default", &[], &[], &[]),
            Ok(ids(&["minilm"]))
        );
    }
}
