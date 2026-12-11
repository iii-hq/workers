//! `router::count_tokens` — one front door for prompt token counting,
//! resolved with the SAME `decide()` the chat pipeline uses: `{model,
//! provider?}` maps to a provider, and the request is forwarded to
//! `provider::<id>::count_tokens`. Providers answer with an exact count from
//! their metering API (`estimator: "provider"`) or a local tokenizer
//! estimate (`estimator: "tiktoken"`); a provider without the surface is a
//! typed `router/no_token_counter` error so callers can fall back to their
//! own estimate. Counting never runs the model and costs nothing.

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::queries::effective_model_ref;
use crate::catalog::store::CatalogStore;
use crate::config::state::{ConfigCell, snapshot};
use crate::registry::store::RegistryStore;
use crate::routing::{DecideInput, decide};
use crate::types::errors::{RouterCode, RouterError, is_function_not_found};
use crate::types::messages::AgentMessage;
use crate::types::model::{AgentFunction, ThinkingLevel};
use crate::types::router::{ResponseFormat, ToolChoice};

/// Counting is bounded and non-streaming, like `router::embed`.
const COUNT_TOKENS_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RouterCountTokensRequest {
    /// Model id the prompt targets; routes exactly like `router::chat` and
    /// selects the provider's tokenizer. Optional only when `provider` pins
    /// the destination.
    #[serde(default)]
    pub model: Option<String>,
    /// Pin an explicit provider, bypassing heuristics (optional).
    #[serde(default)]
    pub provider: Option<String>,
    /// System prompt counted as part of the request (optional).
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// Function invocation schemas the turn would carry; their serialized
    /// schemas count toward the total (optional).
    #[serde(default)]
    pub tools: Option<Vec<AgentFunction>>,
    /// Wire agent messages, the same shape `router::chat` accepts. Must be
    /// non-empty.
    pub messages: Vec<AgentMessage>,
    /// The turn's `router::chat` thinking level (optional). Providers whose
    /// prompt template depends on it (a reasoning-effort line, a chat vs
    /// thinking transition) count the prompt that level renders.
    #[serde(default)]
    pub thinking_level: Option<ThinkingLevel>,
    /// The turn's `router::chat` response format (optional), for providers
    /// that render it into the prompt they bill.
    #[serde(default)]
    pub response_format: Option<ResponseFormat>,
    /// The turn's `router::chat` tool choice (optional), for providers whose
    /// billed prompt depends on it (Anthropic's tool-use preamble is longer
    /// for a forced call). Checked against `tools` as `router::chat` does.
    #[serde(default)]
    pub tool_choice: Option<ToolChoice>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct RouterCountTokensResponse {
    pub provider: String,
    pub model: String,
    /// Prompt tokens the provider counted for the assembled request.
    pub tokens: u64,
    /// `provider` when a provider metering API produced the count,
    /// `tiktoken` when a local tokenizer estimated it.
    pub estimator: String,
}

/// What `provider::<id>::count_tokens` answers; `provider` is stamped on by
/// the router.
#[derive(Debug, Deserialize)]
struct ProviderCountTokensReply {
    model: String,
    tokens: u64,
    estimator: String,
}

pub fn make_count_tokens(
    iii: IIIClient,
    registry: Arc<RegistryStore>,
    catalog: Arc<CatalogStore>,
    config: ConfigCell,
) -> impl Fn(RouterCountTokensRequest) -> BoxedCountTokensFuture + Send + Sync + 'static {
    move |req: RouterCountTokensRequest| {
        let (iii, registry, catalog, config) = (
            iii.clone(),
            registry.clone(),
            catalog.clone(),
            config.clone(),
        );
        Box::pin(async move {
            // Providers stay dumb pipes: the router never injects placeholder
            // messages to make an empty request countable.
            if req.messages.is_empty() {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    "messages must not be empty",
                )
                .into());
            }
            // As router::chat: no audio, video or document block reaches a
            // provider's counter, which may send it on to a counting endpoint.
            let Ok(messages) = serde_json::to_value(&req.messages) else {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    "messages could not be read for the media check",
                )
                .into());
            };
            if let Some(refusal) =
                crate::provider_scaffold::inputs::undeclared_media(&messages, &[])
            {
                return Err(
                    RouterError::new(RouterCode::InvalidRequest, refusal.to_string()).into(),
                );
            }
            let model = req.model.clone().unwrap_or_default();
            if model.is_empty() && req.provider.is_none() {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    "model or provider is required",
                )
                .into());
            }
            if let Some(problem) = tool_choice_problem(&req) {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    format!("The tool choice is invalid: {problem}."),
                )
                .into());
            }
            let config = snapshot(&config);
            let heuristics = config.settings().routing_heuristics.clone();
            let default_provider = config.settings().default_provider.clone();
            let providers = registry.list().await;
            let registered_providers: Vec<String> = providers
                .iter()
                .map(|record| record.declaration.id.clone())
                .collect();
            let available_providers: Vec<String> = providers
                .iter()
                .filter(|record| record.available)
                .map(|record| record.declaration.id.clone())
                .collect();
            let catalog_ids = catalog.model_ids().await;
            // Composite `provider::model` ids split exactly as `router::chat`'s
            // entry does, so the provider counts the same split id a chat with
            // this request would stream.
            let (provider, model) = {
                let (p, m) = effective_model_ref(req.provider.as_deref(), &model, |p| {
                    registered_providers.iter().any(|r| r == p)
                        || catalog_ids.iter().any(|(owner, _)| owner == p)
                });
                (p.map(str::to_owned), m.to_owned())
            };
            // Same inputs, same decide(), same error codes as the chat
            // pipeline's routing step.
            let candidates = decide(&DecideInput {
                model: model.clone(),
                provider,
                registered_providers,
                available_providers,
                catalog: catalog_ids,
                heuristics,
                default_provider,
            })
            .map_err(Error::from)?;
            let provider = candidates[0].clone();
            // The same refusal `router::chat` makes, so a count never accepts
            // a choice the chat with this request would refuse.
            let has_tools = req.tools.as_ref().is_some_and(|tools| !tools.is_empty());
            let problem = crate::chat::chat::tool_choice_refusal(
                req.tool_choice.as_ref(),
                has_tools,
                &providers,
                &provider,
            );
            if let Some(problem) = problem {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    format!("The tool choice is invalid: {problem}."),
                )
                .into());
            }
            // As `router::chat` binds it to the serving stream function: an
            // older counter behind the same declaration would drop the choice
            // and count a different prompt.
            let counter = format!("provider::{provider}::count_tokens");
            if crate::chat::chat::binds_to_serving_worker(
                req.tool_choice.as_ref(),
                &providers,
                &provider,
            ) && !crate::chat::chat::serving_function_takes_tool_choice(&iii, &counter).await?
            {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    format!(
                        "The tool choice is invalid: the worker now serving provider \"{provider}\"'s token counter does not take tool_choice, so it would count a different prompt; leave tool_choice out of the count."
                    ),
                )
                .into());
            }

            let reply = iii
                .call(CallRequest {
                    function_id: format!("provider::{provider}::count_tokens"),
                    payload: provider_payload(&model, &req),
                    action: None,
                    timeout_ms: Some(COUNT_TOKENS_TIMEOUT_MS),
                })
                .await
                .map_err(|e| {
                    if is_function_not_found(&e) {
                        Error::Handler(format!(
                            "router/no_token_counter: provider '{provider}' has no token counter"
                        ))
                    } else {
                        e
                    }
                })?;
            let reply: ProviderCountTokensReply = serde_json::from_value(reply).map_err(|e| {
                Error::Handler(format!(
                    "router/bad_provider_response: provider::{provider}::count_tokens \
                         returned an invalid response: {e}"
                ))
            })?;
            Ok(RouterCountTokensResponse {
                provider,
                model: reply.model,
                tokens: reply.tokens,
                estimator: reply.estimator,
            })
        })
    }
}

fn tool_choice_problem(req: &RouterCountTokensRequest) -> Option<String> {
    let names = req.tools.iter().flatten().map(|tool| tool.name.as_str());
    req.tool_choice.as_ref()?.problem(names)
}

/// What `provider::<id>::count_tokens` receives: the split model id and the
/// request's prompt fields. The turn knobs ride only when set, so a
/// provider that predates them never sees a key it does not know.
fn provider_payload(model: &str, req: &RouterCountTokensRequest) -> Value {
    let mut payload = json!({
        "model": model,
        "system_prompt": req.system_prompt,
        "tools": req.tools,
        "messages": req.messages,
    });
    if let Some(level) = req.thinking_level {
        payload["thinking_level"] = json!(level);
    }
    if let Some(format) = &req.response_format {
        payload["response_format"] = json!(format);
    }
    if let Some(choice) = &req.tool_choice {
        payload["tool_choice"] = json!(choice);
    }
    payload
}

type BoxedCountTokensFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<RouterCountTokensResponse, Error>> + Send>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn request(extra: Value) -> RouterCountTokensRequest {
        let mut req = json!({
            "model": "m",
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1}],
        });
        req.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(req).unwrap()
    }

    #[test]
    fn the_turn_knobs_reach_the_provider_only_when_set() {
        let payload = provider_payload(
            "m",
            &request(json!({
                "thinking_level": "off",
                "response_format": {"type": "json", "schema": {"type": "object"}},
            })),
        );
        assert_eq!(payload["thinking_level"], "off");
        assert_eq!(
            payload["response_format"],
            json!({"type": "json", "schema": {"type": "object"}})
        );

        let payload = provider_payload("m", &request(json!({})));
        assert!(payload.get("thinking_level").is_none(), "{payload}");
        assert!(payload.get("response_format").is_none(), "{payload}");
        assert!(payload.get("tool_choice").is_none(), "{payload}");
    }

    #[test]
    fn the_tool_choice_reaches_the_provider_verbatim_once_checked() {
        let tools = json!([{ "name": "todo::add", "description": "d", "parameters": {} }]);
        for choice in [
            json!("auto"),
            json!("none"),
            json!("required"),
            json!({ "function_id": "todo::add" }),
        ] {
            let req = request(json!({ "tools": tools, "tool_choice": choice }));
            assert_eq!(tool_choice_problem(&req), None, "{choice}");
            assert_eq!(provider_payload("m", &req)["tool_choice"], choice);
        }
        for (extra, want) in [
            (
                json!({ "tool_choice": "required" }),
                r#"tool_choice is "required" but tools is empty"#,
            ),
            (
                json!({ "tools": tools, "tool_choice": { "function_id": "todo::list" } }),
                "tool_choice names function \"todo::list\", which is not in tools",
            ),
        ] {
            assert_eq!(
                tool_choice_problem(&request(extra.clone())).as_deref(),
                Some(want),
                "{extra}"
            );
        }
    }
}
