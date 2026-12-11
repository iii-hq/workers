use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use crate::types::credential::Credential;
use crate::types::events::{ErrorDetails, ErrorKind, StopReason, Usage};
use crate::types::messages::{AgentMessage, AssistantMessage};
use crate::types::model::{AgentFunction, ModalityFilter, Model, ThinkingLevel};
use iii_sdk::protocol::StreamChannelRef;

// ── consumer surface ────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResponseFormat {
    pub r#type: String, // "json"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
}

/// Whether the model may, must or must not call one of the turn's `tools`:
/// `"auto"` (it decides, the default), `"none"` (no call), `"required"` (at
/// least one call) or `{"function_id": "<id>"}` (a call to that function,
/// one of `tools`). Providers map it onto their own wire field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ToolChoice {
    Mode(ToolChoiceMode),
    Function(ToolChoiceFunction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ToolChoiceMode {
    Auto,
    None,
    Required,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolChoiceFunction {
    /// The iii function id, as it appears in `tools[].name`.
    pub function_id: String,
}

/// Cursor ACP cannot enforce a per-request tool list, and xAI can run
/// Agent Tools without client tools. Refuse `none` for either provider
/// unless its worker declares support for tool choice.
pub const RUNS_TOOLS_OF_ITS_OWN: &[&str] = &["cursor", "xai"];

const TOOL_CHOICE_SHAPE: &str =
    r#"tool_choice must be "auto", "none", "required" or {"function_id": "<one of tools>"}"#;

// Hand-written so a malformed value names the field instead of serde's
// "did not match any variant of untagged enum", and so only the published
// shapes pass: serde's derives would also take `{"required": null}` for a
// mode and `["todo::add"]` for a function.
impl<'de> Deserialize<'de> for ToolChoice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let malformed = || serde::de::Error::custom(TOOL_CHOICE_SHAPE);
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::String(mode) => match mode.as_str() {
                "auto" => Ok(ToolChoice::AUTO),
                "none" => Ok(ToolChoice::NONE),
                "required" => Ok(ToolChoice::REQUIRED),
                _ => Err(malformed()),
            },
            serde_json::Value::Object(map) if map.len() == 1 => match map.get("function_id") {
                Some(serde_json::Value::String(id)) => Ok(ToolChoice::function(id.clone())),
                _ => Err(malformed()),
            },
            _ => Err(malformed()),
        }
    }
}

impl ToolChoice {
    pub const AUTO: ToolChoice = ToolChoice::Mode(ToolChoiceMode::Auto);
    pub const NONE: ToolChoice = ToolChoice::Mode(ToolChoiceMode::None);
    pub const REQUIRED: ToolChoice = ToolChoice::Mode(ToolChoiceMode::Required);

    pub fn function(function_id: impl Into<String>) -> Self {
        ToolChoice::Function(ToolChoiceFunction {
            function_id: function_id.into(),
        })
    }

    /// Why `provider` cannot be sent this choice for a turn with or without
    /// tools, if it cannot: anything but `auto` needs a provider that declares
    /// `supports_tool_choice`, so a forced or forbidden call is never dropped
    /// by one that ignores it. `none` with no tools changes nothing and
    /// passes, so a caller that always sends its framework's choice is not
    /// refused a plain generation, except to a provider that runs tools of its
    /// own ([`RUNS_TOOLS_OF_ITS_OWN`]), where it would still use them.
    pub fn unsupported_by(
        &self,
        provider: &ProviderDeclaration,
        has_tools: bool,
    ) -> Option<String> {
        let changes_nothing = self.is_no_op(has_tools)
            && !(*self == ToolChoice::NONE
                && RUNS_TOOLS_OF_ITS_OWN.contains(&provider.id.as_str()));
        if changes_nothing || provider.supports_tool_choice == Some(true) {
            return None;
        }
        let asked = serde_json::to_string(self).unwrap_or_default();
        Some(format!(
            "provider \"{}\" does not apply tool_choice, so {asked} cannot be honoured; choose a provider that does, or leave tool_choice out",
            provider.id
        ))
    }

    /// Whether sending the choice changes nothing: `auto`, or `none` for a
    /// turn with no tools. Every other choice needs a provider that applies it.
    pub fn is_no_op(&self, has_tools: bool) -> bool {
        *self == ToolChoice::AUTO || (*self == ToolChoice::NONE && !has_tools)
    }

    /// Whether the choice obliges the model to call a function.
    pub fn forces_call(&self) -> bool {
        !matches!(
            self,
            ToolChoice::Mode(ToolChoiceMode::Auto | ToolChoiceMode::None)
        )
    }

    /// Why this choice cannot apply to a turn offering functions named
    /// `tools`, if it cannot: `required` needs at least one, and a named
    /// function must be one of them, survive the tool-name codec (`::` ↔ `__`)
    /// and not share its provider tool name with another of them, so the call
    /// the provider reports names the function the caller asked for.
    pub fn problem<'a>(&self, tools: impl Iterator<Item = &'a str>) -> Option<String> {
        let names: Vec<&str> = tools.collect();
        match self {
            ToolChoice::Mode(ToolChoiceMode::Required) if names.is_empty() => {
                Some(r#"tool_choice is "required" but tools is empty"#.into())
            }
            ToolChoice::Function(ToolChoiceFunction { function_id }) => {
                if !names.contains(&function_id.as_str()) {
                    return Some(format!(
                        "tool_choice names function \"{function_id}\", which is not in tools"
                    ));
                }
                use crate::provider_scaffold::names::{decode_tool_name, encode_tool_name};
                let wire = encode_tool_name(function_id);
                if let Some(other) = names
                    .iter()
                    .find(|name| **name != function_id.as_str() && encode_tool_name(name) == wire)
                {
                    return Some(format!(
                        "tool_choice names function \"{function_id}\", which providers would see under the same tool name as \"{other}\" in tools; name a function whose tool name is its own"
                    ));
                }
                (decode_tool_name(&wire) != *function_id).then(|| {
                    format!(
                        "tool_choice names function \"{function_id}\", whose id does not survive provider tool names (`::` is sent as `__`, so a literal `__`, or `_` right before `::`, would come back as another id); name a function without them"
                    )
                })
            }
            _ => None,
        }
    }
}

/// One ordered system-prompt section. `cache_boundary` marks the end of a
/// cumulative prefix worth its own provider cache entry (the frozen
/// agent-profile surface). Adapters without a boundary concept read the
/// sections joined with "\n\n", which must equal `system_prompt` when both
/// forms are sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PromptSection {
    pub text: String,
    #[serde(default)]
    pub cache_boundary: bool,
}

/// Why a request's stable prefix is shareable across sessions:
/// `surface_digest` is the caller's content identity for the text before the
/// boundary (`sha256:<hex>`). A routing/accounting hint only — never a
/// provider cache handle, and never evidence of a cache hit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PromptCacheIntent {
    pub surface_digest: String,
}

/// Input of the `router::chat` iii function.
/// (No `PartialEq`: `iii_sdk::StreamChannelRef` doesn't implement it.)
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChatRequest {
    pub writer_ref: StreamChannelRef, // direction "write"; the caller's channel
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>, // router::abort correlation; generated when omitted
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>, // stable conversation identity for provider affinity
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// Structured form of `system_prompt`: ordered sections with cache
    /// boundaries. Sections-only flattens to the string; both must agree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_sections: Option<Vec<PromptSection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_intent: Option<PromptCacheIntent>,
    pub messages: Vec<AgentMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<AgentFunction>>, // adapter boundary (pending rename → functions)
    /// Whether the model may, must or must not call one of `tools`. Omitted
    /// leaves the choice to the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Maximum retries after the first provider attempt. Omitted uses the router's
    /// configured limit; zero disables retries. Can only reduce that limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_max: Option<u32>,
    /// See [`ProviderStreamInput::local_only`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<BTreeMap<String, Value>>, // namespaced by provider id
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorShape {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ErrorKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    /// Provider/transport diagnostics for logs and expandable UI details.
    /// `message` remains the stable, user-facing explanation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The provider's structured facts about the error, passed through from
    /// the terminal frame's `error_details`, such as an account's usage limit.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::events::lenient_error_details"
    )]
    pub error_details: Option<ErrorDetails>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChatResponse {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<StopReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// What the attempts the router retried reported, summed: spent, but not
    /// part of `usage`, which is the final attempt's alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retried_usage: Option<Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorShape>,
}

/// Output of the `router::complete` iii function (non-streaming convenience).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompleteResponse {
    pub message: AssistantMessage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// As on `ChatResponse`: what the retried attempts reported, summed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retried_usage: Option<Usage>,
    pub provider: String,
    pub model: String,
}

/// Input of the `router::abort` iii function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AbortRequest {
    pub request_id: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AbortResponse {
    pub aborted: bool,
}

/// Where a provider runs the requests it gets, as far as the router can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProviderLocality {
    /// On this machine: a loopback endpoint or an in-process model.
    Local,
    /// Somewhere else, a server on the local network included.
    Remote,
    /// The provider says nothing. Treat it as remote.
    Unknown,
}

/// One `router::provider::list` entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderInfo {
    pub id: String,
    pub display_name: String,
    /// Environment variable declared by API-key providers. `None` means the
    /// provider owns authentication (OAuth, local app login, device flow).
    pub credential_env_var: Option<String>,
    pub configured: bool,
    pub available: bool,
    pub supports_model_listing: bool,
    /// Last completed discovery, independent of configuration and availability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<DiscoveryStatus>,
    /// The provider's mark as inline SVG, copied from its declaration. Absent
    /// when the provider declared none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_svg: Option<String>,
    /// The model a consumer should start with when nothing else names one:
    /// the newest model of the best-ranked variant its declared
    /// `default_models` name (Terra, Sol, Astra, Luna for GPT providers;
    /// Sonnet, Opus, Fable, Haiku for Claude providers), else the first declared id
    /// in its catalog slice, else the closest same-family model, else absent
    /// (see
    /// `registry::availability::resolve_default_model`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// The thinking level a consumer should start with when nothing else
    /// names one; copied from the declaration. Absent means omit the level
    /// and let the provider apply its own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_thinking_level: Option<ThinkingLevel>,
    /// Provider-specific guidance a console appends to a context-overflow
    /// failure on one of this provider's models; copied from the
    /// declaration. Absent when the provider declared none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_overflow_hint: Option<String>,
    /// Where the provider runs requests, from its effective `api_url` and its
    /// declaration. Absent from an older router: read that as `unknown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locality: Option<ProviderLocality>,
    /// Where the credential comes from and why it is unusable, if it is.
    #[serde(flatten)]
    pub credential: CredentialStatus,
}
/// Input of `router::provider::list` — takes no arguments. A struct (rather
/// than `Value`) keeps the request schema concrete; unknown fields (e.g. the
/// engine-injected `_caller_worker_id`) are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderListRequest {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderListResponse {
    pub providers: Vec<ProviderInfo>,
}

// ── provider protocol ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderDefaults {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Input of the `router::provider::register` iii function — a provider
/// worker's self-declaration at attach time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderDeclaration {
    pub id: String, // also the provider::<id>::* prefix and config key
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_env_var: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defaults: Option<ProviderDefaults>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_model_listing: Option<bool>,
    /// `true` when the provider serves `provider::<id>::voices`, so
    /// `router::voices::list` asks it. Absent means it is not asked unless
    /// a caller names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_voice_listing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<Model>>, // static catalog slice; reconciled at registration
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>, // self-reported; availability mapping only, never authorization
    /// The provider's mark: one self-contained `<svg>` document, monochrome,
    /// drawn with a square `viewBox` and no fixed size. Consoles paint it as
    /// a `currentColor` mask next to the provider's models, so colour and
    /// scripts are ignored. Keep it under [`PROVIDER_ICON_SVG_MAX_BYTES`];
    /// the router drops anything larger or not starting with `<svg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_svg: Option<String>,
    /// Chat model ids the provider recommends as a starting point. The order
    /// in which the list first names each variant sets the variant rank.
    /// `router::provider::list` reports the newest catalog model of the
    /// best-ranked variant as `default_model` (see
    /// `registry::availability::resolve_default_model`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_models: Option<Vec<String>>,
    /// The thinking level to use with the default model when a caller names
    /// none. Absent means omit the level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_thinking_level: Option<ThinkingLevel>,
    /// Guidance a console shows under a context-overflow failure on one of
    /// this provider's models, for causes the console cannot fix by
    /// compacting (a self-hosted server started with a small window, say).
    /// One or two plain sentences, optionally with a link to the provider's
    /// docs. `router::provider::list` carries it verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_overflow_hint: Option<String>,
    /// `true` when the provider works without a credential (a local server
    /// started without a key): the router then reports it `configured` with
    /// no key. A key that is set is still resolved and sent. Absent means a
    /// key is required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_optional: Option<bool>,
    /// Where requests run when `api_url` cannot tell. `local`: on this machine
    /// while no `api_url` is set. `remote`: always off this machine, whatever
    /// `api_url` says (a CLI or an account service). Absent, a loopback
    /// `api_url` is local, any other is remote, and none is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locality: Option<ProviderLocality>,
    /// `true` when the provider maps `tool_choice` onto its upstream request.
    /// For a provider that does not declare it, the router refuses a
    /// `tool_choice` other than `auto` before dispatch, so a forced or
    /// forbidden call is never dropped in silence; `none` on a turn with no
    /// tools changes nothing and passes, except to a provider that runs tools
    /// of its own (Cursor or xAI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_tool_choice: Option<bool>,
}

/// Upper bound the router accepts for [`ProviderDeclaration::icon_svg`].
pub const PROVIDER_ICON_SVG_MAX_BYTES: usize = 32 * 1024;

/// `Some(svg)` when the declared mark is a plausibly renderable SVG document
/// within the size cap; `None` otherwise (the console then shows an initial).
pub fn accepted_icon_svg(icon_svg: Option<&str>) -> Option<String> {
    let svg = icon_svg?.trim();
    let starts_like_svg = svg.starts_with("<svg") || svg.starts_with("<?xml");
    (starts_like_svg && svg.ends_with("</svg>") && svg.len() <= PROVIDER_ICON_SVG_MAX_BYTES)
        .then(|| svg.to_string())
}

/// `registration_token` is the provider ownership credential; only its sha256
/// hash is persisted. Engine caller metadata is not an authorization identity
/// because worker names are self-reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderRegisterResponse {
    pub ok: bool,
    pub id: String,
    pub registration_token: String,
}

/// Where the resolved credential came from, as providers read it. A resolved
/// `secret://` or `env://` reference reports `config` (the reference lives
/// in the configuration entry); `credential_source` tells them apart.
// Kept to three values: provider builds deserialize this enum strictly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CredentialSource {
    Config,
    Env,
    None,
}

/// `credential_source`: where the precedence found the provider's credential.
/// `secret` is a `secret://NAME` or `env://NAME` reference in the slice,
/// resolved through the `secrets` worker; `configured` says whether it
/// actually yielded one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CredentialOrigin {
    Config,
    Env,
    Secret,
    None,
}

/// Credential diagnostics carried by `router::provider::list` entries and the
/// `router::provider::resolve` response. Every field is optional on the wire,
/// so older consumers and older routers interoperate. Never carries a value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CredentialStatus {
    /// Where the credential comes from: `config`, `env`, `secret` or `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_source: Option<CredentialOrigin>,
    /// The slice's `secret://NAME` or `env://NAME` reference, when it uses one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_ref: Option<String>,
    /// Why the configured credential cannot be used, in words an operator
    /// can act on (e.g. the secret is missing or this worker may not read it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_error: Option<String>,
}

/// The provider-facing part of `router::provider::resolve`'s output
/// ([`ProviderResolveOutput`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderResolveResponse {
    pub configured: bool,
    pub source: CredentialSource,
    pub credential: Option<Credential>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
}

/// Output of the `router::provider::resolve` iii function: the effective
/// credential and settings plus the credential diagnostics.
// A flattening wrapper rather than new `ProviderResolveResponse` fields: the
// provider crates build that struct as literals and deserialize it, ignoring
// the extra keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderResolveOutput {
    #[serde(flatten)]
    pub resolved: ProviderResolveResponse,
    #[serde(flatten)]
    pub status: CredentialStatus,
    /// Opaque lease returned only to a token-authenticated discovery caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_attempt: Option<String>,
}

/// Output of the `router::models::reconcile` iii function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsReconcileResponse {
    pub provider: String,
    pub count: usize,
}

/// Input of a provider worker's `provider::<id>::stream` iii function —
/// what the router forwards per attempt.
/// (No `PartialEq`: `iii_sdk::StreamChannelRef` doesn't implement it.)
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProviderStreamInput {
    pub writer_ref: StreamChannelRef, // direction "write" (router-owned in relay mode)
    /// Stable conversation identity for provider cache affinity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// Ordered sections behind `system_prompt` (always forwarded alongside the
    /// flat string, which equals the sections joined with "\n\n").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_sections: Option<Vec<PromptSection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_intent: Option<PromptCacheIntent>,
    pub model: String,
    pub messages: Vec<AgentMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<AgentFunction>>,
    /// The caller's tool choice, verbatim; the router has checked it against
    /// `tools`. Absent leaves the choice to the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>, // effective budget, resolved + clamped by the router
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<Value>, // this provider's slice, verbatim
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_meta: Option<Model>, // hint, never source of truth
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution_key: Option<String>,
    /// Send this call only to an endpoint on this machine, and fail it
    /// otherwise (`provider_scaffold::http::require_local`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_only: bool,
}

/// Output of a provider's `provider::<id>::stream` (spec § stream contract):
/// the function streams frames to `writer_ref` and returns this ack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderStreamOutput {
    pub ok: bool,
}

/// Input of a provider's `provider::<id>::refresh_models` — takes no arguments.
/// A struct (not `Value`) keeps the request schema concrete; unknown fields
/// (e.g. the engine-injected `_caller_worker_id`) are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RefreshModelsRequest {}

/// Output of `provider::<id>::refresh_models`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RefreshModelsResponse {
    pub ok: bool,
    pub count: usize,
}

/// Safe discovery categories. No upstream message, team id or URL is retained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryOutcome {
    Success,
    Empty,
    NotConfigured,
    Billing,
    Authentication,
    Permission,
    RateLimit,
    Unavailable,
    InvalidResponse,
}

impl DiscoveryOutcome {
    pub fn is_success(self) -> bool {
        matches!(self, Self::Success | Self::Empty)
    }

    pub fn preserves_catalog(self) -> bool {
        !self.is_success() && self != Self::NotConfigured
    }

    pub fn blocks_catalog(self) -> bool {
        matches!(
            self,
            Self::Billing | Self::Authentication | Self::Permission | Self::NotConfigured
        )
    }
}

/// Explicit allowlist: arbitrary error strings cannot cross the router boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DiscoveryCode {
    PermissionDenied,
    InvalidApiKey,
    InsufficientCredits,
    SpendingLimitExceeded,
    RateLimitExceeded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryReport {
    pub attempt: String,
    pub outcome: DiscoveryOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<DiscoveryCode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryStatus {
    pub outcome: DiscoveryOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<DiscoveryCode>,
    /// A transient failure left a previous catalog in place.
    pub stale: bool,
    pub checked_at_ms: i64,
}

/// Extended refresh acknowledgement. The legacy {ok,count} stays unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DiscoveryRefreshResponse {
    #[serde(flatten)]
    pub refreshed: RefreshModelsResponse,
    pub discovery: DiscoveryOutcome,
}

/// Input of a provider's `provider::<id>::abort`: actively cancel the
/// in-flight upstream stream for `request_id` (the router's `request_id`,
/// delivered to the provider as `resolution_key`) so billed generation stops
/// immediately instead of waiting for the provider to notice the closed
/// channel on its next write.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderAbortRequest {
    pub request_id: String,
}

/// Output of `provider::<id>::abort`. `aborted: false` means the request was
/// unknown — already finished, never started, or aborted before (idempotent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderAbortResponse {
    pub aborted: bool,
}

/// The router's ready event: what `router::on-ready` returns, and what a
/// provider's `provider::<id>::on_router_ready` receives. Currently `{}`;
/// unknown fields are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RouterReadyEvent {}

/// Ack returned by a provider's `provider::<id>::on_router_ready`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderReadyAck {
    pub ok: bool,
}

// ── event payloads ──────────────────────────────────────────────────────────

/// What `router::models::on-changed` returns: a provider reconciled its
/// catalog slice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsChangedEvent {
    /// The provider whose slice changed.
    pub provider: String,
    /// How many models the slice holds.
    pub count: usize,
}

/// What `router::provider::on-changed` returns: the provider registry changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderChangedEvent {
    /// The provider the change is about.
    pub provider: String,
    /// `register`, `discovery`, `available` or `unavailable`.
    pub op: String,
}

// ── typed function request/response wire types ───────────────────────────────
//
// These mirror the ad-hoc JSON each handler read/wrote before; promoting them
// to structs (with `JsonSchema`) is what lets the SDK emit real request/response
// schemas instead of the permissive `AnyValue` schema a `Value` handler yields.

/// Input of `router::models::list`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsListRequest {
    /// Filter to a single provider id (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Keep only models that support this capability flag (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<String>,
    /// Model family: `chat` (default), `stt`, `tts`, or `any`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modality: Option<ModalityFilter>,
}

/// Output of `router::models::list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsListResponse {
    pub models: Vec<Model>,
}

/// Input of `router::models::get`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelGetRequest {
    /// Provider id that owns the model.
    #[serde(default)]
    pub provider: String,
    /// Model id to look up.
    #[serde(default)]
    pub id: String,
}

/// Output of `router::models::get` (the function returns `null` when the model
/// is not registered — the cold-window signal).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelGetResponse {
    pub model: Model,
}

/// Input of `router::models::budget`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelBudgetRequest {
    /// Provider id that owns the model. Empty resolves an unambiguous model id.
    #[serde(default)]
    pub provider: String,
    /// Model id to budget.
    #[serde(default)]
    pub id: String,
    /// Optional caller-requested output budget. When absent, the same provider
    /// and router defaults used by `router::chat` apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
}

/// Effective limits `router::chat` will use for this model and request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelBudgetResponse {
    pub model: Model,
    pub effective_max_output_tokens: u64,
}

/// Input of `router::models::supports`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsSupportsRequest {
    /// Provider id that owns the model.
    #[serde(default)]
    pub provider: String,
    /// Model id to check.
    #[serde(default)]
    pub id: String,
    /// Capability flag to check (e.g. `structured_output`, `vision`).
    #[serde(default)]
    pub capability: String,
}

/// Output of `router::models::supports`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsSupportsResponse {
    pub supported: bool,
}

/// Input of `router::route` — the read-only routing preview.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RouteRequest {
    /// Model id to route.
    #[serde(default)]
    pub model: String,
    /// Pin an explicit provider, bypassing heuristics (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// Output of `router::route`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RouteResponse {
    pub provider: String,
    pub candidates: Vec<String>,
}

/// Input of `router::provider::register` — a provider worker's declaration plus
/// the optional re-registration token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderRegisterRequest {
    #[serde(flatten)]
    pub declaration: ProviderDeclaration,
    /// Registration token proving ownership on re-register (omit on first declare).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// Input of `router::provider::resolve`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderResolveRequest {
    /// Begin a latest-wins discovery attempt. Older providers omit this.
    #[serde(default)]
    pub begin_discovery: bool,
    /// Provider id to resolve credentials/config for.
    #[serde(default)]
    pub id: String,
    /// Registration token gating the resolve (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// Input of `router::provider::update_credential` (OAuth write-back).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateCredentialRequest {
    /// Provider id whose credential slice is being written.
    #[serde(default)]
    pub id: String,
    /// Registration token gating the write (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// The credential object to store (provider-specific shape).
    #[serde(default)]
    pub credential: Value,
}

/// Output of `router::provider::update_credential`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateCredentialResponse {
    pub ok: bool,
}

/// Input of `router::models::reconcile` — the only catalog write path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsReconcileRequest {
    /// Optional token-gated discovery completion. Failures preserve the slice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<DiscoveryReport>,
    /// Provider whose catalog slice is being replaced.
    #[serde(default)]
    pub provider: String,
    /// Registration token gating the write (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// The full replacement set of models for this provider.
    #[serde(default)]
    pub models: Vec<Model>,
}

/// Advisory `configuration::on-updated` event delivered to
/// `router::on_config_changed`. The handler ignores event values and re-fetches
/// the authoritative entry before replacing its in-memory snapshot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigChangedEvent {
    /// Configuration id that changed (advisory).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Advisory `engine::on-functions-changed` event delivered to
/// `router::on_functions_changed`. The engine sends
/// `{ event: "functions_changed", functions: [...] }` with the full current
/// function list; it does not say which worker or function changed. The
/// handler ignores event values (the `functions` list is not deserialized) and
/// re-fetches the authoritative registry before nudging live providers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FunctionsChangedEvent {
    /// Engine event tag, `"functions_changed"` (advisory).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
}

/// Advisory `secrets::on-changed` event: the `output` of the Observed envelope
/// `router::on_secret_changed` receives.
/// It never carries a value; the handler re-reads the reference through
/// `secrets::resolve`. Other payload fields (`fingerprint`, `updated_at`) are
/// ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SecretChangedEvent {
    /// Secret name (advisory).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The same secret as a `secret://NAME` or `env://NAME` reference; it
    /// names the store (advisory).
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// `created`, `rotated`, `deleted` or `access_changed` (advisory).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

/// What `router::on_secret_changed` receives: the `Observed` envelope of a
/// `secrets::on-changed` call, captured as output only. Other envelope fields
/// are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SecretChangedObserved {
    /// The `secrets::on-changed` event (the observed call's output).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<SecretChangedEvent>,
}

/// Generic acknowledgement returned by observer targets whose result is not
/// consumed by callers (kept typed so the response schema is concrete).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RouterAck {
    pub ok: bool,
}

#[cfg(test)]
mod tool_choice_tests {
    use super::ToolChoice;
    use serde_json::json;

    #[test]
    fn the_wire_form_round_trips() {
        for (wire, choice) in [
            (json!("auto"), ToolChoice::AUTO),
            (json!("none"), ToolChoice::NONE),
            (json!("required"), ToolChoice::REQUIRED),
            (
                json!({"function_id": "todo::add"}),
                ToolChoice::function("todo::add"),
            ),
        ] {
            assert_eq!(
                serde_json::from_value::<ToolChoice>(wire.clone()).unwrap(),
                choice
            );
            assert_eq!(serde_json::to_value(&choice).unwrap(), wire);
        }
    }

    #[test]
    fn a_malformed_choice_names_the_field() {
        for wire in [
            json!("any"),
            json!("Auto"),
            json!({"name": "todo::add"}),
            json!({"type": "function", "function": {"name": "todo::add"}}),
            json!(1),
            json!(null),
            // Shapes serde's derives would take, outside the published schema.
            json!(["todo::add"]),
            json!({"required": null}),
            json!({"none": null}),
            json!({"function_id": "todo::add", "extra": 1}),
            json!({"function_id": 1}),
        ] {
            let err = serde_json::from_value::<ToolChoice>(wire.clone())
                .unwrap_err()
                .to_string();
            assert!(err.starts_with("tool_choice must be"), "{wire}: {err}");
        }
    }

    #[test]
    fn only_a_forcing_choice_needs_tools() {
        let none: [&str; 0] = [];
        assert_eq!(ToolChoice::AUTO.problem(none.into_iter()), None);
        assert_eq!(ToolChoice::NONE.problem(none.into_iter()), None);
        assert_eq!(
            ToolChoice::REQUIRED.problem(none.into_iter()).as_deref(),
            Some(r#"tool_choice is "required" but tools is empty"#)
        );
        assert_eq!(ToolChoice::REQUIRED.problem(["a::b"].into_iter()), None);
        assert!(!ToolChoice::AUTO.forces_call() && !ToolChoice::NONE.forces_call());
        assert!(ToolChoice::REQUIRED.forces_call() && ToolChoice::function("a").forces_call());
    }

    #[test]
    fn a_named_function_must_be_one_of_tools() {
        let choice = ToolChoice::function("todo::add");
        assert_eq!(
            choice.problem(["todo::list", "todo::add"].into_iter()),
            None
        );
        for tools in [vec![], vec!["todo::list"], vec!["todo__add"]] {
            assert_eq!(
                choice.problem(tools.into_iter()).as_deref(),
                Some("tool_choice names function \"todo::add\", which is not in tools")
            );
        }
    }

    /// A listed function whose id the tool-name codec cannot carry back (a
    /// literal `__`, or `_` right before `::`) cannot be required by name:
    /// the provider would report the call under another id.
    #[test]
    fn a_named_function_must_survive_the_tool_name_codec() {
        for id in ["todo__add", "a_::b", "my__ns::tool"] {
            let problem = ToolChoice::function(id).problem([id].into_iter());
            assert!(
                problem
                    .as_deref()
                    .is_some_and(|p| p.contains("does not survive")),
                "{id}: {problem:?}"
            );
        }
        for id in ["todo::add", "web::fetch", "a_b::c-d", "a::_b", "plain"] {
            assert_eq!(
                ToolChoice::function(id).problem([id].into_iter()),
                None,
                "{id}"
            );
        }
    }

    /// A named function is refused when another offered tool has the same
    /// provider tool name, in either order: the forced call would not say
    /// which one it is.
    #[test]
    fn a_named_function_must_have_a_tool_name_of_its_own() {
        let choice = ToolChoice::function("todo::add");
        for tools in [
            vec!["todo::add", "todo__add"],
            vec!["todo__add", "todo::add"],
        ] {
            let problem = choice.problem(tools.clone().into_iter());
            assert!(
                problem
                    .as_deref()
                    .is_some_and(|p| p.contains("same tool name")),
                "{tools:?}: {problem:?}"
            );
        }
        assert_eq!(
            choice.problem(["todo::add", "todo::list"].into_iter()),
            None
        );
        // A function listed twice under its own id is the same function.
        assert_eq!(choice.problem(["todo::add", "todo::add"].into_iter()), None);
    }
}

#[cfg(test)]
mod icon_svg_tests {
    use super::{PROVIDER_ICON_SVG_MAX_BYTES, accepted_icon_svg};

    #[test]
    fn keeps_a_plain_svg_document() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path d=\"M0 0h24v24H0z\"/></svg>";
        assert_eq!(accepted_icon_svg(Some(svg)).as_deref(), Some(svg));
        assert_eq!(
            accepted_icon_svg(Some(&format!("  {svg}\n"))).as_deref(),
            Some(svg)
        );
    }

    #[test]
    fn drops_marks_that_are_not_svg_documents() {
        assert_eq!(accepted_icon_svg(None), None);
        assert_eq!(accepted_icon_svg(Some("")), None);
        assert_eq!(accepted_icon_svg(Some("<img src=x>")), None);
        assert_eq!(
            accepted_icon_svg(Some("<svg></svg><script></script>")),
            None
        );
    }

    #[test]
    fn drops_oversized_marks() {
        let big = format!("<svg>{}</svg>", "a".repeat(PROVIDER_ICON_SVG_MAX_BYTES));
        assert_eq!(accepted_icon_svg(Some(&big)), None);
    }
}
