//! Full Messages API request assembly: body (messages, tools, system,
//! thinking, cache markers) + headers (auth mode, version, beta).
use crate::config::{AnthropicConfig, AuthMode};
use crate::thinking::ThinkingConfig;
use crate::wire::cache::{
    apply_messages_cache_anchor, apply_tools_cache_control, build_system_blocks,
    build_system_field, messages_ttl,
};
use crate::wire::format::output_format;
use crate::wire::messages::to_wire_messages;
use crate::wire::tools::{functions_to_wire, tool_choice_to_wire};
use llm_router::types::messages::AgentMessage;
use llm_router::types::model::AgentFunction;
use llm_router::types::router::{PromptSection, ResponseFormat, ToolChoice};
use serde_json::{Value, json};

pub const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Preserved-thinking controls: required to send `thinking.block_binding`,
/// and makes responses carry `input_transformations` (read in sse.rs).
pub const THINKING_BINDING_BETA: &str = "thinking-binding-controls-2026-08-01";

pub struct BodyArgs {
    pub model: String,
    pub max_tokens: u64,
    pub system_prompt: String,
    /// Ordered sections behind `system_prompt`; when present (and non-empty)
    /// they replace the flat string on the wire so the cache boundary lands
    /// between blocks.
    pub system_sections: Option<Vec<PromptSection>>,
    pub messages: Vec<AgentMessage>,
    pub tools: Vec<AgentFunction>,
    /// The caller's choice; `refuse_unforceable` has already refused a forced
    /// call this model cannot take. Sent only with a non-empty `tools`, since
    /// Anthropic refuses it without.
    pub tool_choice: Option<ToolChoice>,
    pub thinking: Option<ThinkingConfig>,
    /// `output_config.effort` for the adaptive-thinking generation.
    pub effort: Option<String>,
    /// The router's `response_format`, sent as `output_config.format`
    /// (structured outputs); see `wire::format`.
    pub response_format: Option<ResponseFormat>,
    /// Top-level `speed` (`"fast"`) — fast mode, GA on the models
    /// `curated::supports_fast` names; `None` sends nothing (standard).
    pub speed: Option<String>,
    /// `thinking.block_binding.prefix_mismatch_behavior` (`None` = send neither
    /// the field nor its beta); see `thinking::prefix_mismatch`.
    pub prefix_mismatch: Option<&'static str>,
    pub cache_enabled: bool,
    /// TTL for the shared-prefix markers on the sectioned path (`None` = the
    /// 5-minute default); see `wire::cache::cache_ttl`.
    pub cache_ttl: Option<&'static str>,
    /// Opt-in TTL for the per-turn messages anchor, applied only on top of a
    /// 1-hour prefix; see `wire::cache::messages_cache_ttl`.
    pub messages_cache_ttl: Option<&'static str>,
}

/// Claude 4.6+/Sonnet 5/Fable/Mythos reject any request whose final message
/// is an assistant turn — "Prefilling assistant messages is not supported
/// for this model" — with or without thinking. A trailing call-less
/// assistant here is always a dead partial from an aborted stream (a
/// tool_use turn always gets a tool_result/placeholder user flushed after
/// it), so drop it instead of failing the whole turn. The count body drops
/// it too, so the count matches what the send bills. True when it dropped.
pub fn drop_trailing_prefill(wire_messages: &mut Vec<Value>) -> bool {
    let mut dropped = false;
    while wire_messages
        .last()
        .and_then(|m| m.get("role"))
        .and_then(Value::as_str)
        == Some("assistant")
    {
        wire_messages.pop();
        dropped = true;
    }
    dropped
}

/// No `temperature`: the API default applies (required when thinking is on).
pub fn build_body(args: &BodyArgs, warnings: &mut Vec<String>) -> Value {
    let mut wire_messages = to_wire_messages(&args.messages);
    if drop_trailing_prefill(&mut wire_messages) {
        warnings.push(
            "trailing partial assistant message dropped: assistant prefill is not supported \
             (conversation must end with a user message)"
                .to_string(),
        );
    }
    let mut wire_tools = functions_to_wire(&args.tools);
    // The long TTL only makes sense when there is a shared prefix to keep warm.
    let sectioned = args
        .system_sections
        .as_deref()
        .is_some_and(|s| !s.is_empty());
    let ttl = if sectioned { args.cache_ttl } else { None };
    apply_messages_cache_anchor(
        &mut wire_messages,
        args.cache_enabled,
        messages_ttl(ttl, args.messages_cache_ttl),
    );
    apply_tools_cache_control(&mut wire_tools, args.cache_enabled, ttl);
    let tool_choice = args
        .tool_choice
        .as_ref()
        .filter(|_| !wire_tools.is_empty())
        .map(tool_choice_to_wire);

    let mut body = json!({
        "model": args.model,
        "max_tokens": args.max_tokens,
        "messages": wire_messages,
        "tools": wire_tools,
        "stream": true,
    });
    if let Some(tool_choice) = tool_choice {
        body["tool_choice"] = tool_choice;
    }
    let system = match args.system_sections.as_deref() {
        Some(sections) if !sections.is_empty() => {
            build_system_blocks(sections, args.cache_enabled, ttl)
        }
        _ => build_system_field(&args.system_prompt, args.cache_enabled),
    };
    if let Some(system) = system {
        body["system"] = system;
    }
    if let Some(t) = &args.thinking {
        body["thinking"] = serde_json::to_value(t).expect("serializable thinking config");
        // Opus 5.5 / Sonnet 5.5 / Fable 5.1 bind each thinking block to the
        // exact prefix (system, tools, earlier messages) it was produced
        // under; an edited prefix 400s on enforced accounts. Models without
        // the check accept the object, so it rides on every adaptive request
        // — only there: `between_tools` takes no other field and `disabled`
        // binds nothing, so either with it is a 400.
        if let Some(behavior) = args.prefix_mismatch.filter(|_| t.mode == "adaptive") {
            body["thinking"]["block_binding"] = json!({ "prefix_mismatch_behavior": behavior });
        }
    }
    let mut output_config = serde_json::Map::new();
    if let Some(effort) = &args.effort {
        output_config.insert("effort".into(), json!(effort));
    }
    if let Some(format) = &args.response_format {
        // A schema-less format was refused before the request was built.
        if let Some(format) = output_format(format) {
            output_config.insert("format".into(), format);
        }
    }
    if !output_config.is_empty() {
        body["output_config"] = Value::Object(output_config);
    }
    if let Some(speed) = &args.speed {
        body["speed"] = json!(speed);
    }
    body
}

/// The auth header for a given mode; streaming and discovery share it.
pub fn auth_header(auth_mode: AuthMode, credential_value: &str) -> (&'static str, String) {
    match auth_mode {
        AuthMode::ApiKey => ("x-api-key", credential_value.to_string()),
        AuthMode::OauthBearer => ("authorization", format!("Bearer {credential_value}")),
    }
}

/// The betas are derived from the assembled `body`: `THINKING_BINDING_BETA`
/// exactly when it carries `thinking.block_binding` (the field without the
/// beta is a 400), and the fast-mode preview beta when it asks for `speed` on
/// a research-preview model, so body and headers never disagree. Adaptive thinking interleaves
/// natively, and incremental tool-input streaming is the GA per-tool
/// `eager_input_streaming` flag (stamped in `wire::tools`), not the retired
/// fine-grained-tool-streaming beta header some gateways now reject.
pub fn build_headers(cfg: &AnthropicConfig, body: &Value) -> Vec<(&'static str, String)> {
    let mut headers = vec![
        auth_header(cfg.auth_mode, &cfg.credential_value),
        ("anthropic-version", ANTHROPIC_VERSION.to_string()),
        ("content-type", "application/json".to_string()),
    ];
    let mut betas = Vec::new();
    if body.pointer("/thinking/block_binding").is_some() {
        betas.push(THINKING_BINDING_BETA);
    }
    // Fast mode on a research-preview model rides behind its beta.
    if body.get("speed").is_some()
        && let Some(beta) = body
            .get("model")
            .and_then(Value::as_str)
            .and_then(crate::curated::fast_mode_beta)
    {
        betas.push(beta);
    }
    if !betas.is_empty() {
        headers.push(("anthropic-beta", betas.join(",")));
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;
    use llm_router::types::content::ContentBlock;
    use llm_router::types::messages::{UserMessage, UserRoleTag};

    fn args() -> BodyArgs {
        BodyArgs {
            model: "claude-sonnet-4-6".into(),
            max_tokens: 4096,
            system_prompt: "be brief".into(),
            system_sections: None,
            messages: vec![AgentMessage::User(UserMessage {
                role: UserRoleTag::User,
                content: vec![ContentBlock::Text { text: "hi".into() }],
                timestamp: 1,
            })],
            tools: vec![],
            tool_choice: None,
            thinking: None,
            effort: None,
            response_format: None,
            speed: None,
            prefix_mismatch: None,
            cache_enabled: false,
            cache_ttl: None,
            messages_cache_ttl: None,
        }
    }

    fn cfg(auth_mode: AuthMode) -> AnthropicConfig {
        AnthropicConfig {
            credential_value: "sk-test".into(),
            auth_mode,
            model: "claude-sonnet-4-6".into(),
            max_tokens: 4096,
            api_url: "https://api.anthropic.com/v1/messages".into(),
        }
    }

    #[test]
    fn body_has_required_fields_and_stream_true() {
        let body = build_body(&args(), &mut Vec::new());
        assert_eq!(body["model"], "claude-sonnet-4-6");
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["stream"], true);
        assert_eq!(body["system"], "be brief");
        assert_eq!(body["messages"][0]["role"], "user");
        assert!(body.get("thinking").is_none());
        assert!(body.get("temperature").is_none());
    }

    #[test]
    fn empty_system_prompt_omits_the_field() {
        let mut a = args();
        a.system_prompt = String::new();
        assert!(build_body(&a, &mut Vec::new()).get("system").is_none());
    }

    #[test]
    fn sections_render_one_block_each() {
        let mut a = args();
        a.system_sections = Some(vec![
            PromptSection {
                text: "stable".into(),
                cache_boundary: true,
            },
            PromptSection {
                text: "dynamic".into(),
                cache_boundary: false,
            },
        ]);
        a.cache_enabled = true;
        a.cache_ttl = Some("1h");
        let body = build_body(&a, &mut Vec::new());
        assert_eq!(body["system"][0]["text"], "stable");
        assert_eq!(body["system"][1]["text"], "dynamic");
        // the boundary carries the 1h ttl whatever its size (Anthropic applies
        // the token minimum itself); the tail stays bare
        assert_eq!(body["system"][0]["cache_control"]["ttl"], "1h");
        assert!(body["system"][1].get("cache_control").is_none());
        // the flat path never gets the ttl
        a.system_sections = None;
        a.system_prompt = "p".repeat(crate::wire::cache::CACHE_MIN_CHARS);
        let flat = build_body(&a, &mut Vec::new());
        assert!(flat["system"][0]["cache_control"].get("ttl").is_none());
        // an empty section list falls back to the flat string
        a.system_sections = Some(vec![]);
        a.system_prompt = "be brief".into();
        a.cache_enabled = false;
        assert_eq!(build_body(&a, &mut Vec::new())["system"], "be brief");
    }

    fn tool(name: &str) -> AgentFunction {
        AgentFunction {
            name: name.into(),
            description: "d".into(),
            parameters: json!({ "type": "object" }),
            label: None,
            execution_mode: None,
        }
    }

    #[test]
    fn tool_choice_rides_only_with_tools() {
        // absent: the body is what it was before
        let mut a = args();
        a.tools = vec![tool("todo::add")];
        assert!(build_body(&a, &mut vec![]).get("tool_choice").is_none());

        a.tool_choice = Some(ToolChoice::function("todo::add"));
        let body = build_body(&a, &mut vec![]);
        assert_eq!(
            body["tool_choice"],
            json!({ "type": "tool", "name": "todo__add" })
        );
        assert_eq!(body["tools"][0]["name"], body["tool_choice"]["name"]);

        // Anthropic refuses tool_choice without tools: none/auto stay off the wire
        let mut a = args();
        a.tool_choice = Some(ToolChoice::NONE);
        assert!(build_body(&a, &mut vec![]).get("tool_choice").is_none());
    }

    #[test]
    fn forced_calls_keep_adaptive_thinking_on_supported_models() {
        for model in ["claude-opus-4-8", "claude-sonnet-4-6"] {
            let mut a = args();
            a.model = model.into();
            a.tools = vec![tool("todo::add")];
            a.thinking = Some(crate::thinking::ADAPTIVE);
            for (choice, expected) in [
                (ToolChoice::REQUIRED, json!({"type": "any"})),
                (
                    ToolChoice::function("todo::add"),
                    json!({"type": "tool", "name": "todo__add"}),
                ),
            ] {
                a.tool_choice = Some(choice);
                let body = build_body(&a, &mut vec![]);
                assert_eq!(body["tool_choice"], expected, "{model}");
                assert_eq!(body["thinking"]["type"], "adaptive", "{model}");
            }
        }
    }

    #[test]
    fn standard_speed_sends_no_speed_field() {
        let mut w = vec![];
        let body = build_body(&args(), &mut w);
        assert!(body.get("speed").is_none());
    }

    #[test]
    fn fast_speed_is_a_top_level_field_and_strips_cleanly() {
        let mut a = args();
        a.speed = Some("fast".into());
        let mut w = vec![];
        let body = build_body(&a, &mut w);
        assert_eq!(body["speed"], "fast");
        // GA: no beta header rides with it.
        let cfg = AnthropicConfig {
            auth_mode: AuthMode::ApiKey,
            credential_value: "k".into(),
            api_url: "https://api.anthropic.com/v1/messages".into(),
            model: "claude-opus-5-5".into(),
            max_tokens: 1,
        };
        assert!(
            build_headers(&cfg, &body)
                .iter()
                .all(|(n, _)| *n != "anthropic-beta")
        );
    }

    #[test]
    fn fast_on_a_preview_model_adds_its_beta_and_ga_models_add_none() {
        let cfg = AnthropicConfig {
            auth_mode: AuthMode::ApiKey,
            credential_value: "k".into(),
            api_url: "https://api.anthropic.com/v1/messages".into(),
            model: "m".into(),
            max_tokens: 1,
        };
        let beta = |model: &str, speed: Option<&str>| {
            let mut a = args();
            a.model = model.into();
            a.speed = speed.map(String::from);
            let body = build_body(&a, &mut vec![]);
            build_headers(&cfg, &body)
                .into_iter()
                .find(|(n, _)| *n == "anthropic-beta")
                .map(|(_, v)| v)
        };
        assert_eq!(
            beta("claude-opus-5", Some("fast")).as_deref(),
            Some("fast-mode-2026-02-01")
        );
        assert_eq!(beta("claude-opus-5", None), None);
        assert_eq!(beta("claude-opus-5-5", Some("fast")), None);
    }

    #[test]
    fn adaptive_thinking_and_effort_serialize_into_body() {
        let mut a = args();
        a.thinking = Some(crate::thinking::ADAPTIVE);
        a.effort = Some("xhigh".into());
        let body = build_body(&a, &mut Vec::new());
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert_eq!(body["thinking"]["display"], "summarized");
        assert!(body["thinking"].get("budget_tokens").is_none());
        assert_eq!(body["output_config"]["effort"], "xhigh");
    }

    #[test]
    fn response_format_rides_in_output_config_beside_effort() {
        let schema = json!({
            "type": "object",
            "properties": { "answer": { "type": "string" } },
            "required": ["answer"]
        });
        let mut a = args();
        a.effort = Some("high".into());
        a.response_format = Some(ResponseFormat {
            r#type: "json".into(),
            schema: Some(schema),
        });
        let mut warnings = Vec::new();
        let body = build_body(&a, &mut warnings);
        assert_eq!(body["output_config"]["effort"], "high");
        assert_eq!(body["output_config"]["format"]["type"], "json_schema");
        assert_eq!(
            body["output_config"]["format"]["schema"]["additionalProperties"],
            false
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        // GA: no beta header rides with it.
        assert!(betas(&build_headers(&cfg(AuthMode::ApiKey), &body)).is_empty());

        // without effort, output_config carries the format alone
        a.effort = None;
        let body = build_body(&a, &mut Vec::new());
        assert_eq!(
            body["output_config"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["format"]
        );
    }

    #[test]
    fn a_schemaless_response_format_is_not_sent() {
        let mut a = args();
        a.response_format = Some(ResponseFormat {
            r#type: "json".into(),
            schema: None,
        });
        let mut warnings = Vec::new();
        let body = build_body(&a, &mut warnings);
        assert!(body.get("output_config").is_none(), "{body}");
        assert!(warnings.is_empty());
    }

    #[test]
    fn the_messages_anchor_ttl_follows_the_prefix() {
        let mut a = args();
        a.cache_enabled = true;
        a.cache_ttl = Some("1h");
        a.messages_cache_ttl = Some("1h");
        a.messages.push(assistant_msg(vec![ContentBlock::Text {
            text: "done".into(),
        }]));
        a.messages.push(AgentMessage::User(UserMessage {
            role: UserRoleTag::User,
            content: vec![ContentBlock::Text {
                text: "next".into(),
            }],
            timestamp: 3,
        }));
        a.system_sections = Some(vec![PromptSection {
            text: "s".repeat(crate::wire::cache::CACHE_MIN_CHARS),
            cache_boundary: true,
        }]);
        let anchor = |body: &serde_json::Value| {
            body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|m| m["content"].as_array().cloned().unwrap_or_default())
                .find_map(|b| b.get("cache_control").cloned())
                .expect("a messages anchor")
        };
        // a sectioned 1-hour prefix: the messages anchor takes the 1-hour TTL
        assert_eq!(anchor(&build_body(&a, &mut Vec::new()))["ttl"], "1h");
        // a flat prompt's system marker is 5 minutes, so the anchor stays at 5 minutes
        a.system_sections = None;
        a.system_prompt = "p".repeat(crate::wire::cache::CACHE_MIN_CHARS);
        assert!(
            anchor(&build_body(&a, &mut Vec::new()))
                .get("ttl")
                .is_none()
        );
        // a 5-minute prefix (PROVIDER_*_CACHE_TTL=5m) keeps it at 5 minutes too
        a.system_sections = Some(vec![PromptSection {
            text: "s".repeat(crate::wire::cache::CACHE_MIN_CHARS),
            cache_boundary: true,
        }]);
        a.cache_ttl = None;
        assert!(
            anchor(&build_body(&a, &mut Vec::new()))
                .get("ttl")
                .is_none()
        );
    }

    fn assistant_msg(content: Vec<ContentBlock>) -> AgentMessage {
        use llm_router::types::events::StopReason;
        use llm_router::types::messages::{AssistantMessage, AssistantRoleTag};
        AgentMessage::Assistant(AssistantMessage {
            role: AssistantRoleTag::Assistant,
            content,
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
    fn trailing_assistant_prefill_is_dropped_with_warning_and_thinking_kept() {
        // Claude 4.6+/Sonnet 5/Fable/Mythos 400 on assistant prefill with or
        // without thinking, so the dead partial tail (aborted-stream retry)
        // must be dropped — and thinking must survive.
        let mut a = args();
        a.thinking = Some(crate::thinking::ADAPTIVE);
        a.effort = Some("high".into());
        a.messages.push(assistant_msg(vec![ContentBlock::Text {
            text: "the answer is".into(),
        }]));
        let mut warnings = Vec::new();
        let body = build_body(&a, &mut warnings);
        assert_eq!(
            body["messages"].as_array().unwrap().last().unwrap()["role"],
            "user"
        );
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert_eq!(body["output_config"]["effort"], "high");
        assert_eq!(warnings.len(), 1, "one warning expected: {warnings:?}");
        assert!(warnings[0].contains("prefill"));
    }

    #[test]
    fn trailing_tool_use_assistant_survives_the_prefill_drop() {
        // A tool_use turn is always followed by a flushed tool_result /
        // placeholder user message, so the prefill drop never eats it and
        // signed-thinking-before-tool_use replay stays intact.
        let mut a = args();
        a.thinking = Some(crate::thinking::ADAPTIVE);
        a.messages.push(assistant_msg(vec![
            ContentBlock::Thinking {
                text: "plan".into(),
                signature: Some("sig".into()),
            },
            ContentBlock::FunctionCall {
                id: "t1".into(),
                function_id: "shell::exec".into(),
                arguments: json!({ "cmd": "ls" }),
            },
        ]));
        let mut warnings = Vec::new();
        let body = build_body(&a, &mut warnings);
        let msgs = body["messages"].as_array().unwrap();
        assert_eq!(msgs.last().unwrap()["role"], "user");
        let assistant = &msgs[msgs.len() - 2];
        assert_eq!(assistant["role"], "assistant");
        assert_eq!(assistant["content"][0]["type"], "thinking");
        assert_eq!(assistant["content"][1]["type"], "tool_use");
        assert!(warnings.is_empty(), "no warning expected: {warnings:?}");
        assert_eq!(body["thinking"]["type"], "adaptive");
    }

    #[test]
    fn block_binding_rides_inside_thinking_per_knob() {
        for behavior in ["drop_block", "error"] {
            let mut a = args();
            a.thinking = Some(crate::thinking::ADAPTIVE);
            a.prefix_mismatch = Some(behavior);
            let body = build_body(&a, &mut Vec::new());
            assert_eq!(body["thinking"]["type"], "adaptive");
            assert_eq!(
                body["thinking"]["block_binding"],
                json!({ "prefix_mismatch_behavior": behavior })
            );
        }
        // off: thinking without the field
        let mut a = args();
        a.thinking = Some(crate::thinking::ADAPTIVE);
        let body = build_body(&a, &mut Vec::new());
        assert!(body["thinking"].get("block_binding").is_none());
        // no thinking: nowhere to put it, so no `thinking` key at all
        let mut a = args();
        a.prefix_mismatch = Some("drop_block");
        assert!(build_body(&a, &mut Vec::new()).get("thinking").is_none());
    }

    #[test]
    fn block_binding_never_rides_with_thinking_off() {
        // `between_tools` (Sonnet 5.5) takes no other field and `disabled`
        // produces no blocks to bind: either with `block_binding` is a 400.
        let c = cfg(AuthMode::ApiKey);
        for off in [crate::thinking::BETWEEN_TOOLS, crate::thinking::DISABLED] {
            let mut a = args();
            a.thinking = Some(off.clone());
            a.prefix_mismatch = Some("drop_block");
            let body = build_body(&a, &mut Vec::new());
            assert_eq!(body["thinking"], json!({ "type": off.mode }));
            assert!(betas(&build_headers(&c, &body)).is_empty(), "{body}");
        }
    }

    fn betas<'a>(h: &'a [(&'static str, String)]) -> Vec<&'a str> {
        h.iter()
            .filter(|(k, _)| *k == "anthropic-beta")
            .map(|(_, v)| v.as_str())
            .collect()
    }

    #[test]
    fn binding_beta_rides_only_with_block_binding() {
        let c = cfg(AuthMode::ApiKey);
        let mut a = args();
        a.thinking = Some(crate::thinking::ADAPTIVE);
        a.prefix_mismatch = Some("drop_block");
        let h = build_headers(&c, &build_body(&a, &mut Vec::new()));
        assert_eq!(betas(&h), [THINKING_BINDING_BETA]);
        // plain body, thinking with the knob off, and the count_tokens body
        a.prefix_mismatch = None;
        for body in [
            build_body(&args(), &mut Vec::new()),
            build_body(&a, &mut Vec::new()),
            json!({}),
        ] {
            assert!(betas(&build_headers(&c, &body)).is_empty(), "{body}");
        }
    }

    #[test]
    fn headers_per_auth_mode() {
        let h = build_headers(&cfg(AuthMode::ApiKey), &json!({}));
        assert!(h.contains(&("x-api-key", "sk-test".to_string())));
        assert!(h.contains(&("anthropic-version", ANTHROPIC_VERSION.to_string())));
        // Tool-input streaming is the per-tool eager_input_streaming flag
        // (wire::tools), NOT a beta header — stale beta values get rejected
        // by some gateways.
        assert!(betas(&h).is_empty());

        let h = build_headers(&cfg(AuthMode::OauthBearer), &json!({}));
        assert!(h.contains(&("authorization", "Bearer sk-test".to_string())));
    }
}
