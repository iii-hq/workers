//! Controlled function and lifecycle contracts used by the scenario probe.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlledTargetV1 {
    /// Must be prefixed by `<run_id>::` — enforced before registration.
    pub function_id: String,
    pub description: String,
    pub request_schema: serde_json::Map<String, serde_json::Value>,
    pub response: serde_json::Value,
    /// Keep the handler pending until the fault injector releases it. This
    /// makes the engine crash land after the side effect starts but before its
    /// result can close the function call.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold_response: bool,
}

/// Exact wire shape accepted by the private lifecycle sink.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LifecycleEventV1 {
    pub session_id: String,
    pub turn_id: String,
    pub status: LifecycleStatusV1,
    pub terminal: bool,
    pub timestamp: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<LifecycleParentV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reactive_depth: Option<u32>,
    /// The generation's context snapshot (categories, budget, usage) — the
    /// consumer-facing shape is pinned by the `harness::metrics` schema
    /// golden, so the lifecycle sink carries it opaquely.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
    /// The session's open or expired durable asks when the turn ended
    /// (`harness::ask`); board dispatch reads it.
    #[serde(default)]
    pub open_asks: u64,
    /// The Claude Code account a `claude-code` turn ran on (D139).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<LifecycleAccountV1>,
    /// The turn failed, and the session carries on by itself: when its usage limit
    /// is over, or once its provider is there again (`terminal: false` then).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for_limit: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for_provider: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LifecycleAccountV1 {
    pub id: String,
    /// `session`, `project` or `global`.
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleStatusV1 {
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LifecycleParentV1 {
    pub session_id: String,
    pub turn_id: String,
    pub function_call_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LifecycleAcceptedV1 {
    pub accepted: bool,
}
