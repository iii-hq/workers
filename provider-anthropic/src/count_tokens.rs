//! `provider::anthropic::count_tokens` — exact prompt token counting through
//! the upstream count_tokens metering endpoint (the sibling of the configured
//! messages endpoint). The request is assembled with the SAME wire mappers
//! the stream path uses, so the count matches what a real turn would send;
//! the endpoint meters without generating, so it never runs the model and
//! costs nothing. Exposed behind `router::count_tokens`.

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::types::events::ErrorKind;
use llm_router::types::messages::AgentMessage;
use llm_router::types::model::AgentFunction;
use llm_router::types::router::{ResponseFormat, ToolChoice};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::config_from_resolve;
use crate::errors::classify_bus_error;
use crate::request::{build_headers, drop_trailing_prefill};
use crate::state;
use crate::wire::cache::build_system_field;
use crate::wire::format::output_format;
use crate::wire::messages::to_wire_messages;
use crate::wire::tools::{functions_to_wire, refuse_unforceable, tool_choice_to_wire};

/// A count is bounded and non-streaming; a tight budget keeps this inside
/// the router's 30s count_tokens bus timeout.
const COUNT_TOKENS_TIMEOUT_SECS: u64 = 20;

/// The count returned came from the provider's metering API.
const ESTIMATOR_PROVIDER: &str = "provider";

/// Counting endpoint for the configured messages `api_url`: the
/// `/count_tokens` child of the same path (`…/v1/messages` →
/// `…/v1/messages/count_tokens`), the way discovery derives its models
/// sibling. Deriving from the configured url keeps proxies and gateways on
/// the right host.
fn count_tokens_url(api_url: &str) -> String {
    format!("{}/count_tokens", api_url.trim_end_matches('/'))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CountTokensRequest {
    /// Model id the prompt targets (required by the upstream endpoint).
    pub model: String,
    /// System prompt counted as the wire `system` field when present.
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// Function invocation schemas; mapped to the wire `tools` array.
    #[serde(default)]
    pub tools: Option<Vec<AgentFunction>>,
    /// Wire agent messages, the same shape `provider::anthropic::stream`
    /// accepts. Must be non-empty.
    pub messages: Vec<AgentMessage>,
    /// The turn's tool choice: a forced call adds to the tool-use preamble
    /// Anthropic bills. A forced call this model cannot take is refused in
    /// `handle`, as the stream refuses it.
    #[serde(default)]
    pub tool_choice: Option<ToolChoice>,
    /// The turn's response format: a schema is counted as the
    /// `output_config.format` the send carries (structured outputs add a
    /// system prompt the turn bills).
    #[serde(default)]
    pub response_format: Option<ResponseFormat>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CountTokensResponse {
    pub model: String,
    /// Prompt tokens the upstream endpoint counted for the assembled request.
    pub tokens: u64,
    /// Always `provider`: the count came from the upstream metering API.
    pub estimator: String,
}

#[derive(Debug, Deserialize)]
struct WireCountResponse {
    input_tokens: u64,
}

/// Wire messages to count: the same mapping and prefill drop as the send.
/// Dumb pipe: an empty request, or one with nothing left after the drop, is
/// a caller bug (the endpoint 400s on `messages: []`), never padded into a
/// countable one with placeholder messages.
fn count_messages(messages: &[AgentMessage]) -> Result<Vec<Value>, Error> {
    let mut wire_messages = to_wire_messages(messages);
    drop_trailing_prefill(&mut wire_messages);
    if wire_messages.is_empty() {
        return Err(Error::Handler(
            "invalid_input: messages must not be empty".into(),
        ));
    }
    Ok(wire_messages)
}

/// The count body: `{model, system?, tools?, tool_choice?, messages, output_config?}` — no
/// `max_tokens`, no `stream`, and no cache markers (`cache_enabled=false`),
/// because a count must never write a cache entry. `tool_choice` rides only
/// with tools and as the stream sends it; a forced call the model cannot
/// take never gets here (`handle` refuses it first).
fn build_count_body(
    model: &str,
    system_prompt: &str,
    tools: &[AgentFunction],
    tool_choice: Option<&ToolChoice>,
    messages: Vec<Value>,
    response_format: Option<&ResponseFormat>,
) -> Value {
    let mut body = json!({
        "model": model,
        "messages": messages,
    });
    let wire_tools = functions_to_wire(tools);
    if !wire_tools.is_empty() {
        body["tools"] = Value::Array(wire_tools);
        if let Some(choice) = tool_choice {
            body["tool_choice"] = tool_choice_to_wire(choice);
        }
    }
    if let Some(system) = build_system_field(system_prompt, false) {
        body["system"] = system;
    }
    if let Some(format) = response_format.and_then(output_format) {
        body["output_config"] = json!({ "format": format });
    }
    body
}

pub async fn handle(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &ScaffoldCache,
    req: CountTokensRequest,
) -> Result<CountTokensResponse, Error> {
    llm_router::provider_scaffold::registration::check_offered_tools(
        req.tool_choice.as_ref(),
        req.tools.as_deref(),
    )?;
    let messages = count_messages(&req.messages)?;
    crate::wire::format::refuse_unsendable(req.response_format.as_ref())?;
    refuse_unforceable(req.tool_choice.as_ref(), &req.model)?;

    // Token + resolve are cached (ScaffoldCache): zero engine round trips
    // on the hot path within the TTL. An auth-classified resolve failure
    // drops the cache so the next attempt re-resolves fresh — retrying
    // stays the router's job.
    let token = cache.load_token(iii, state::STATE_SCOPE).await;
    let resolved = match cache
        .resolve(
            iii,
            crate::PROVIDER_ID,
            token.as_deref(),
            Some(crate::register::CREDENTIAL_ENV_VAR),
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            if classify_bus_error(&e) == ErrorKind::AuthExpired {
                cache.invalidate();
            }
            return Err(e);
        }
    };
    let cfg = config_from_resolve(&req.model, None, &resolved)
        .map_err(|e| Error::Handler(e.to_string()))?;

    let body = build_count_body(
        &cfg.model,
        req.system_prompt.as_deref().unwrap_or(""),
        req.tools.as_deref().unwrap_or(&[]),
        req.tool_choice.as_ref(),
        messages,
        req.response_format.as_ref(),
    );
    let mut request = http
        .post(count_tokens_url(&cfg.api_url))
        .timeout(std::time::Duration::from_secs(COUNT_TOKENS_TIMEOUT_SECS));
    for (name, value) in build_headers(&cfg, &body) {
        request = request.header(name, value);
    }
    let response = request
        .json(&body)
        .send()
        .await
        .map_err(|e| Error::Handler(format!("provider/upstream: {e}")))?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let excerpt: String = body.chars().take(300).collect();
        return Err(Error::Handler(format!(
            "provider/upstream_status: {status}: {excerpt}"
        )));
    }
    let wire: WireCountResponse = response
        .json()
        .await
        .map_err(|e| Error::Handler(format!("provider/bad_response: {e}")))?;

    Ok(CountTokensResponse {
        model: cfg.model,
        tokens: wire.input_tokens,
        estimator: ESTIMATOR_PROVIDER.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use llm_router::types::content::ContentBlock;
    use llm_router::types::messages::{UserMessage, UserRoleTag};

    fn user(text: &str) -> AgentMessage {
        AgentMessage::User(UserMessage {
            role: UserRoleTag::User,
            content: vec![ContentBlock::Text { text: text.into() }],
            timestamp: 1,
        })
    }

    /// A `response_format` structured outputs cannot serve is refused by the
    /// handler itself, before credentials are resolved or anything is sent.
    #[tokio::test]
    async fn an_unsendable_response_format_is_refused_before_any_request() {
        let iii = iii_sdk::register_worker("ws://127.0.0.1:0", iii_sdk::InitOptions::default());
        for format in [
            json!({ "type": "json" }),
            json!({ "type": "json", "schema": { "type": "object" } }),
        ] {
            let req: CountTokensRequest = serde_json::from_value(json!({
                "model": "claude-haiku-4-5",
                "messages": [user("hi")],
                "response_format": format,
            }))
            .unwrap();
            // Bounded: without the refusal the handler would go on to resolve
            // credentials against an engine that is not there.
            let answer = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                handle(&iii, &reqwest::Client::new(), &ScaffoldCache::new(), req),
            )
            .await
            .expect("refused before any request, not left waiting");
            match answer {
                Err(Error::Remote { code, .. }) => assert_eq!(code, "provider/invalid_request"),
                other => panic!("{format}: expected provider/invalid_request, got {other:?}"),
            }
        }
    }

    /// A forced call on a model that cannot take one is refused by the
    /// handler itself, before credentials are resolved or anything is sent.
    #[tokio::test]
    async fn a_forced_call_on_a_refusing_model_is_refused_before_any_request() {
        let iii = iii_sdk::register_worker("ws://127.0.0.1:0", iii_sdk::InitOptions::default());
        for model in ["claude-opus-5-5", "claude-opus-5-6", "claude-sonnet-5-6"] {
            for choice in [json!("required"), json!({ "function_id": "todo::add" })] {
                let req: CountTokensRequest = serde_json::from_value(json!({
                    "model": model,
                    "tools": [{ "name": "todo::add", "description": "d", "parameters": { "type": "object" } }],
                    "tool_choice": choice,
                    "messages": [user("hi")],
                }))
                .unwrap();
                match handle(&iii, &reqwest::Client::new(), &ScaffoldCache::new(), req).await {
                    Err(Error::Remote { code, .. }) => {
                        assert_eq!(code, "provider/invalid_request", "{model} {choice}");
                    }
                    other => panic!("{model} {choice}: expected a refusal, got {other:?}"),
                }
            }
        }
    }

    #[test]
    fn count_tokens_url_is_the_messages_sibling() {
        assert_eq!(
            count_tokens_url("https://api.anthropic.com/v1/messages"),
            "https://api.anthropic.com/v1/messages/count_tokens"
        );
        assert_eq!(
            count_tokens_url("http://127.0.0.1:9999/v1/messages/"),
            "http://127.0.0.1:9999/v1/messages/count_tokens"
        );
    }

    #[test]
    fn body_has_no_max_tokens_and_no_stream() {
        let body = build_count_body(
            "claude-sonnet-4-6",
            "be brief",
            &[],
            None,
            count_messages(&[user("hi")]).unwrap(),
            None,
        );
        assert_eq!(body["model"], "claude-sonnet-4-6");
        assert_eq!(body["system"], "be brief");
        assert_eq!(body["messages"][0]["role"], "user");
        assert!(body.get("max_tokens").is_none());
        assert!(body.get("stream").is_none());
        assert!(body.get("tools").is_none(), "empty tools array is omitted");
    }

    #[test]
    fn empty_system_prompt_omits_the_field_and_tools_map_to_wire() {
        let tools = vec![AgentFunction {
            name: "agent::call".into(),
            description: "Invoke an iii function".into(),
            parameters: json!({ "type": "object" }),
            label: None,
            execution_mode: None,
        }];
        let body = build_count_body(
            "m",
            "",
            &tools,
            None,
            count_messages(&[user("hi")]).unwrap(),
            None,
        );
        assert!(body.get("system").is_none());
        assert_eq!(body["tools"][0]["name"], "agent__call");
        assert!(body.get("output_config").is_none());
    }

    #[test]
    fn a_response_format_schema_is_counted_as_the_send_carries_it() {
        let messages = || count_messages(&[user("hi")]).unwrap();
        let with_schema = ResponseFormat {
            r#type: "json".into(),
            schema: Some(json!({ "type": "object", "properties": { "a": { "type": "string" } } })),
        };
        let body = build_count_body("m", "", &[], None, messages(), Some(&with_schema));
        assert_eq!(
            body["output_config"],
            json!({ "format": {
                "type": "json_schema",
                "schema": {
                    "type": "object",
                    "properties": { "a": { "type": "string" } },
                    "additionalProperties": false
                }
            }})
        );
        // no schema: nothing is sent, so nothing is counted
        let without = ResponseFormat {
            r#type: "json".into(),
            schema: None,
        };
        let body = build_count_body("m", "", &[], None, messages(), Some(&without));
        assert!(body.get("output_config").is_none(), "{body}");
    }

    #[test]
    fn the_request_takes_the_routers_response_format() {
        let req: CountTokensRequest = serde_json::from_value(json!({
            "model": "m",
            "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1}],
            "response_format": {"type": "json", "schema": {"type": "object"}},
        }))
        .unwrap();
        assert_eq!(
            req.response_format.and_then(|f| f.schema),
            Some(json!({"type": "object"}))
        );
    }

    #[test]
    fn the_tool_choice_is_counted_as_the_stream_sends_it() {
        let tools = vec![AgentFunction {
            name: "todo::add".into(),
            description: "d".into(),
            parameters: json!({ "type": "object" }),
            label: None,
            execution_mode: None,
        }];
        let body = |model: &str, tools: &[AgentFunction], choice: Option<&ToolChoice>| {
            build_count_body(
                model,
                "",
                tools,
                choice,
                count_messages(&[user("hi")]).unwrap(),
                None,
            )
        };
        let named = ToolChoice::function("todo::add");
        assert_eq!(
            body("claude-opus-5", &tools, Some(&named))["tool_choice"],
            json!({ "type": "tool", "name": "todo__add" })
        );
        // a model that refuses a forced call never gets here: `handle` refuses
        // it first (`wire::tools::refuse_unforceable`), as the stream does
        assert!(
            body("claude-opus-5", &tools, None)
                .get("tool_choice")
                .is_none()
        );
        assert!(
            body("claude-opus-5", &[], Some(&ToolChoice::NONE))
                .get("tool_choice")
                .is_none()
        );
    }

    fn partial(text: &str) -> AgentMessage {
        use llm_router::types::events::StopReason;
        use llm_router::types::messages::{AssistantMessage, AssistantRoleTag};
        AgentMessage::Assistant(AssistantMessage {
            role: AssistantRoleTag::Assistant,
            content: vec![ContentBlock::Text { text: text.into() }],
            stop_reason: StopReason::End,
            native_stop_reason: None,
            error_message: None,
            error_kind: None,
            error_details: None,
            warnings: None,
            usage: None,
            model: "m".into(),
            provider: "anthropic".into(),
            timestamp: 2,
        })
    }

    #[test]
    fn trailing_call_less_assistant_is_dropped_like_the_send() {
        // build_body drops the dead partial an aborted stream left behind, so
        // counting it would over-count what the next turn actually bills.
        let messages = count_messages(&[user("hi"), partial("the answer is")]).unwrap();
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert_eq!(messages[0]["role"], "user");
    }

    #[test]
    fn nothing_left_after_the_prefill_drop_is_invalid_input() {
        // The endpoint 400s on `messages: []`; fail as the caller bug it is.
        for messages in [vec![], vec![partial("a"), partial("b")]] {
            let err = count_messages(&messages).unwrap_err().to_string();
            assert!(err.contains("invalid_input"), "{err}");
        }
    }

    #[test]
    fn wire_count_response_parses_input_tokens() {
        let wire: WireCountResponse = serde_json::from_str(r#"{"input_tokens": 2095}"#).unwrap();
        assert_eq!(wire.input_tokens, 2095);
    }
}
