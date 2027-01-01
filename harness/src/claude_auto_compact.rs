//! Where a Claude Code conversation compacts by itself, told to its worker with
//! every turn (`auto_compact`). iii's Auto-compact setting decides as it does
//! for iii's own conversations: the conversation's, else its project's, else
//! the global one. Where none names a size, `claude_code.auto_compact` of the
//! Chat settings does. The worker starts Claude Code with it; Claude Code does
//! the compacting.

use serde::Serialize;

use crate::autocompact::{Resolution, RuleScope};
use crate::config::ClaudeAutoCompact;
use crate::deps::Deps;

/// Claude Code's own size on models with a 1M window since 2.1.334. It leaves it
/// at 1M where it can't read its feature flags (T3 Code #65230).
pub const DEFAULT_TOKENS: u64 = 400_000;

/// A turn's `auto_compact`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TurnAutoCompact {
    /// `null`: only near the model's limit.
    pub tokens: Option<u64>,
    /// Nobody chose the size: one in the person's Claude Code settings goes
    /// first, and a model with a smaller window keeps its own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

pub fn of(resolution: &Resolution, otherwise: ClaudeAutoCompact) -> TurnAutoCompact {
    let chosen = |tokens| TurnAutoCompact {
        tokens,
        default: false,
    };
    match (resolution.setting_tokens, resolution.rule.scope) {
        (Some(tokens), _) => chosen(Some(tokens)),
        // A conversation or a project that says "only at the model's limit".
        (None, RuleScope::Session | RuleScope::Project) => chosen(None),
        (None, RuleScope::Global) => match otherwise {
            ClaudeAutoCompact::ModelLimit => chosen(None),
            ClaudeAutoCompact::Default => TurnAutoCompact {
                tokens: Some(DEFAULT_TOKENS),
                default: true,
            },
        },
    }
}

/// `None` when the setting can't be read now: the turn doesn't say, and Claude
/// Code keeps what it was started with.
pub async fn resolve(deps: &Deps, session_id: &str) -> Option<TurnAutoCompact> {
    let resolution = crate::autocompact::resolve_session(deps, session_id).await?;
    Some(of(&resolution, deps.cfg().await.claude_code.auto_compact))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autocompact::Rule;

    #[test]
    fn a_size_somebody_chose_goes_before_claude_codes_own() {
        let at = |setting_tokens, rule| Resolution {
            setting_tokens,
            rule,
        };
        let json =
            |resolution, otherwise| serde_json::to_value(of(&resolution, otherwise)).unwrap();
        let (default, limit) = (ClaudeAutoCompact::Default, ClaudeAutoCompact::ModelLimit);
        let own = serde_json::json!({ "tokens": 400_000, "default": true });
        let none = serde_json::json!({ "tokens": null });
        assert_eq!(json(at(None, Rule::global()), default), own);
        assert_eq!(json(at(None, Rule::global()), limit), none);
        // Said for this conversation, whatever holds for all.
        assert_eq!(json(at(None, Rule::session()), default), none);
        for otherwise in [default, limit] {
            for rule in [Rule::global(), Rule::session()] {
                let chosen = json(at(Some(160_000), rule), otherwise);
                assert_eq!(chosen, serde_json::json!({ "tokens": 160_000 }));
            }
        }
    }
}
