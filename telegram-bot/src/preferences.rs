//! Per-chat preference resolution (KV overrides merged with worker config).

use crate::config::{Verbosity, WorkerConfig};
use crate::deps::Deps;
use crate::kv;

pub async fn effective_verbosity(deps: &Deps, chat_id: i64, cfg: &WorkerConfig) -> Verbosity {
    if let Some(v) = kv::chat_verbosity_override(deps, chat_id).await {
        return v;
    }
    cfg.verbosity
}

pub fn parse_verbosity(s: &str) -> Option<Verbosity> {
    match s.to_lowercase().as_str() {
        "none" => Some(Verbosity::None),
        "minimal" => Some(Verbosity::Minimal),
        "high" => Some(Verbosity::High),
        "debug" => Some(Verbosity::Debug),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_verbosity_levels() {
        assert_eq!(parse_verbosity("none"), Some(Verbosity::None));
        assert_eq!(parse_verbosity("debug"), Some(Verbosity::Debug));
        assert!(parse_verbosity("invalid").is_none());
    }
}
