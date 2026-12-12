//! Full Messages API request assembly: body (messages, tools, system,
//! thinking, cache markers) + headers (OAuth Bearer + version + beta).
//!
//! This provider authenticates with a Claude Pro/Max subscription OAuth token,
//! so every request carries `authorization: Bearer <token>` and the
//! `anthropic-beta: oauth-2025-04-20` header, and the first `system` block is
//! the Claude Code identity line (see `wire::cache::build_system_field`) — the
//! subscription backend only accepts OAuth tokens on requests that resemble the
//! official Claude Code CLI.
use crate::config::ClaudeCodeConfig;
use crate::thinking::ThinkingConfig;
use crate::wire::cache::{
    apply_messages_cache_anchor, apply_tools_cache_control, build_system_blocks,
    build_system_field, messages_ttl,
};
use crate::wire::messages::to_wire_messages;
use crate::wire::tools::functions_to_wire;
use llm_router::types::messages::AgentMessage;
use llm_router::types::model::AgentFunction;
use llm_router::types::router::PromptSection;
use serde_json::{Value, json};

pub const ANTHROPIC_VERSION: &str = "2023-06-01";
/// Beta flag required for subscription OAuth tokens on api.anthropic.com.
pub const OAUTH_BETA: &str = "oauth-2025-04-20";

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
    pub thinking: Option<ThinkingConfig>,
    /// `output_config.effort` for the adaptive-thinking generation.
    pub effort: Option<&'static str>,
    /// Top-level `speed` (`"fast"`); `None` sends nothing (standard).
    pub speed: Option<String>,
    pub cache_enabled: bool,
    /// TTL for the shared-prefix markers on the sectioned path (`None` = the
    /// 5-minute default); see `wire::cache::cache_ttl`.
    pub cache_ttl: Option<&'static str>,
    /// Opt-in TTL for the per-turn messages anchor, applied only on top of a
    /// 1-hour prefix; see `wire::cache::messages_cache_ttl`.
    pub messages_cache_ttl: Option<&'static str>,
}

/// No `temperature`: the API default applies (required when thinking is on).
pub fn build_body(args: &BodyArgs, warnings: &mut Vec<String>) -> Value {
    let mut wire_messages = to_wire_messages(&args.messages);
    // Claude 4.6+/Sonnet 5/Fable/Mythos reject any request whose final message
    // is an assistant turn — "Prefilling assistant messages is not supported
    // for this model" — with or without thinking. A trailing call-less
    // assistant here is always a dead partial from an aborted stream (a
    // tool_use turn always gets a tool_result/placeholder user flushed after
    // it), so drop it instead of failing the whole turn.
    let mut dropped_prefill = false;
    while wire_messages
        .last()
        .and_then(|m| m.get("role"))
        .and_then(Value::as_str)
        == Some("assistant")
    {
        wire_messages.pop();
        dropped_prefill = true;
    }
    if dropped_prefill {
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

    let mut body = json!({
        "model": args.model,
        "max_tokens": args.max_tokens,
        "messages": wire_messages,
        "tools": wire_tools,
        "stream": true,
    });
    // Always present: the first block is the Claude Code identity line.
    body["system"] = match args.system_sections.as_deref() {
        Some(sections) if !sections.is_empty() => {
            build_system_blocks(sections, args.cache_enabled, ttl)
        }
        _ => build_system_field(&args.system_prompt, args.cache_enabled),
    };
    if let Some(t) = &args.thinking {
        body["thinking"] = serde_json::to_value(t).expect("serializable thinking config");
    }
    if let Some(effort) = args.effort {
        body["output_config"] = json!({ "effort": effort });
    }
    if let Some(speed) = &args.speed {
        body["speed"] = json!(speed);
    }
    body
}

/// The OAuth Bearer auth header; streaming and discovery share it.
pub fn auth_header(credential_value: &str) -> (&'static str, String) {
    ("authorization", format!("Bearer {credential_value}"))
}

/// Request headers: OAuth Bearer, the Anthropic API version, the OAuth beta
/// flag (required for subscription tokens), and content-type.
/// Fast mode on a research-preview model adds its beta to the OAuth one.
pub fn add_fast_mode_beta(headers: &mut [(&'static str, String)], body: &Value) {
    if body.get("speed").is_none() {
        return;
    }
    let Some(beta) = body
        .get("model")
        .and_then(Value::as_str)
        .and_then(crate::curated::fast_mode_beta)
    else {
        return;
    };
    for (_, value) in headers.iter_mut().filter(|(n, _)| *n == "anthropic-beta") {
        value.push(',');
        value.push_str(beta);
    }
}

/// The headers without the fast-mode preview beta (a standard retry).
pub fn without_fast_mode_beta(headers: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            let value = if *name == "anthropic-beta" {
                value
                    .split(',')
                    .filter(|beta| *beta != crate::curated::FAST_MODE_PREVIEW_BETA)
                    .collect::<Vec<_>>()
                    .join(",")
            } else {
                value.clone()
            };
            (*name, value)
        })
        .collect()
}

pub fn build_headers(cfg: &ClaudeCodeConfig) -> Vec<(&'static str, String)> {
    vec![
        auth_header(&cfg.credential_value),
        ("anthropic-version", ANTHROPIC_VERSION.to_string()),
        ("anthropic-beta", OAUTH_BETA.to_string()),
        ("content-type", "application/json".to_string()),
    ]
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
            thinking: None,
            effort: None,
            speed: None,
            cache_enabled: false,
            cache_ttl: None,
            messages_cache_ttl: None,
        }
    }

    fn cfg() -> ClaudeCodeConfig {
        ClaudeCodeConfig {
            credential_value: "sk-ant-oat01-test".into(),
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
        assert_eq!(body["messages"][0]["role"], "user");
        assert!(body.get("thinking").is_none());
        assert!(body.get("temperature").is_none());
    }

    #[test]
    fn system_field_carries_spoof_block_first_then_prompt() {
        let body = build_body(&args(), &mut Vec::new());
        let system = body["system"].as_array().expect("system is an array");
        assert_eq!(
            system[0]["text"],
            "You are Claude Code, Anthropic's official CLI for Claude."
        );
        assert_eq!(system[1]["text"], "be brief");
    }

    #[test]
    fn sections_follow_the_spoof_block() {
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
        let body = build_body(&a, &mut Vec::new());
        let system = body["system"].as_array().expect("system is an array");
        assert_eq!(system.len(), 3);
        assert_eq!(system[1]["text"], "stable");
        assert_eq!(system[2]["text"], "dynamic");
        // a long stable section carries the 1h ttl on the sectioned path only
        a.cache_enabled = true;
        a.cache_ttl = Some("1h");
        a.system_sections = Some(vec![PromptSection {
            text: "s".repeat(crate::wire::cache::CACHE_MIN_CHARS),
            cache_boundary: true,
        }]);
        let body = build_body(&a, &mut Vec::new());
        assert_eq!(body["system"][1]["cache_control"]["ttl"], "1h");
        a.system_sections = None;
        a.system_prompt = "p".repeat(crate::wire::cache::CACHE_MIN_CHARS);
        let flat = build_body(&a, &mut Vec::new());
        assert!(flat["system"][1]["cache_control"].get("ttl").is_none());
    }

    #[test]
    fn empty_system_prompt_keeps_only_the_spoof_block() {
        let mut a = args();
        a.system_prompt = String::new();
        let body = build_body(&a, &mut Vec::new());
        let system = body["system"].as_array().expect("system is an array");
        assert_eq!(system.len(), 1);
        assert_eq!(
            system[0]["text"],
            "You are Claude Code, Anthropic's official CLI for Claude."
        );
    }

    #[test]
    fn a_preview_model_adds_the_fast_beta_to_the_oauth_one() {
        let beta_after = |model: &str, speed: Option<&str>| {
            let mut a = args();
            a.model = model.into();
            a.speed = speed.map(String::from);
            let body = build_body(&a, &mut vec![]);
            let mut headers = vec![("anthropic-beta", OAUTH_BETA.to_string())];
            add_fast_mode_beta(&mut headers, &body);
            headers[0].1.clone()
        };
        assert_eq!(
            beta_after("claude-opus-5", Some("fast")),
            "oauth-2025-04-20,fast-mode-2026-02-01"
        );
        assert_eq!(beta_after("claude-opus-5", None), OAUTH_BETA);
        assert_eq!(beta_after("claude-opus-5-5", Some("fast")), OAUTH_BETA);
        let both = vec![(
            "anthropic-beta",
            format!("{OAUTH_BETA},fast-mode-2026-02-01"),
        )];
        assert_eq!(without_fast_mode_beta(&both)[0].1, OAUTH_BETA);
    }

    #[test]
    fn speed_is_a_top_level_field_only_when_asked_for() {
        let mut w = vec![];
        assert!(build_body(&args(), &mut w).get("speed").is_none());
        let mut a = args();
        a.speed = Some("fast".into());
        assert_eq!(build_body(&a, &mut w)["speed"], "fast");
    }

    #[test]
    fn adaptive_thinking_and_effort_serialize_into_body() {
        let mut a = args();
        a.thinking = Some(crate::thinking::ADAPTIVE);
        a.effort = Some("xhigh");
        let body = build_body(&a, &mut Vec::new());
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert_eq!(body["thinking"]["display"], "summarized");
        assert!(body["thinking"].get("budget_tokens").is_none());
        assert_eq!(body["output_config"]["effort"], "xhigh");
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
            provider: "claude-code".into(),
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
        a.effort = Some("high");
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
    fn headers_carry_bearer_version_and_oauth_beta() {
        let h = build_headers(&cfg());
        assert!(h.contains(&("authorization", "Bearer sk-ant-oat01-test".to_string())));
        assert!(h.contains(&("anthropic-version", ANTHROPIC_VERSION.to_string())));
        assert!(h.contains(&("anthropic-beta", OAUTH_BETA.to_string())));
        assert!(!h.iter().any(|(k, _)| *k == "x-api-key"));
    }
}
