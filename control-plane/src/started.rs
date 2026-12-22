//! What the person just started, and the answer of a work that ended (company
//! view, stage 5.4): `work::started`, `work::opened`, `activities::result`.

use schemars::JsonSchema;
use serde::Serialize;

/// One work on the "Just started" list.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Started {
    pub activity_id: String,
    pub external_id: String,
    pub name: String,
    pub kind: String,
    pub project_id: Option<String>,
    pub observed_state: String,
    pub reason: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// The agent's last sentence while it runs, the first line of its answer
    /// when it ended: up to 160 characters, without Markdown.
    pub line: Option<String>,
    /// What the whole tree spent; null when nothing was measured.
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct StartedResponse {
    /// Up to 20, newest first.
    pub items: Vec<Started>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenedResponse {
    pub ok: bool,
}

/// The answer of an activity, read from its provider when asked and never kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct ResultResponse {
    /// The whole answer in Markdown, up to 60 KiB.
    pub text: Option<String>,
    /// When it was written (ms).
    pub at: Option<i64>,
    pub took_ms: Option<i64>,
    /// These three sum the whole tree; null when nothing was measured.
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}
