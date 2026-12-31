//! What a text cost.
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

/// What the router reported for a call, in its own field names, added up over
/// every answer that was read, the unusable ones included.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct Usage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

impl Usage {
    /// Add a `router::complete` answer. The router reports the attempts it
    /// repeated itself apart from the last one; they were paid too.
    pub fn add(&mut self, answer: &Value) {
        for reported in [&answer["usage"], &answer["retried_usage"]] {
            for (total, key) in [
                (&mut self.input, "input"),
                (&mut self.output, "output"),
                (&mut self.cache_read, "cache_read"),
                (&mut self.cache_write, "cache_write"),
            ] {
                if let Some(tokens) = reported[key].as_u64() {
                    *total = Some(total.unwrap_or(0).saturating_add(tokens));
                }
            }
            if let Some(cost) = reported["cost_usd"].as_f64() {
                self.cost_usd = Some(self.cost_usd.unwrap_or(0.0) + cost);
            }
        }
    }

    /// `None` when nothing was reported.
    pub fn reported(self) -> Option<Self> {
        (self != Self::default()).then_some(self)
    }
}
