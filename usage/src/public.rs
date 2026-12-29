//! The names that may leave in an export: of models anybody can read about, and
//! of providers iii has a worker for. What is answered is always an entry of a
//! list, never what came in.

use std::collections::BTreeMap;
use std::sync::LazyLock;

pub const OTHER_PROVIDER: &str = "other";
pub const OTHER_MODEL: &str = "other model";

/// Their ids, as the workers register them: `provider-*`, `cursor`, and the
/// agents that `acp-client` runs.
const PROVIDERS: [&str; 21] = [
    "acp-antigravity",
    "acp-codex",
    "acp-gemini",
    "acp-opencode",
    "anthropic",
    "antigravity",
    "claude-code",
    "command-code",
    "cursor",
    "deepseek",
    "gemini",
    "github-copilot",
    "kimi",
    "llamacpp",
    "openai",
    "openai-codex",
    "opencode_go",
    "openrouter",
    "sarvam",
    "xai",
    "zai",
];

/// Shared with the workers that make something to share: a model that isn't in
/// it yet is counted, and not named.
static MODELS: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let list = include_str!("../../packages/public-models/models.json");
    serde_json::from_str(list).expect("packages/public-models/models.json is a list of names")
});

pub fn provider(name: &str) -> &'static str {
    let known = PROVIDERS.iter().find(|known| **known == name);
    known.copied().unwrap_or(OTHER_PROVIDER)
}

pub fn model(name: &str) -> &'static str {
    let find = |name: &str| MODELS.get_key_value(name).map(|(id, _)| id.as_str());
    let bare = bare(name);
    // An effort at the end goes last: a model may be called that, as
    // `gpt-5.1-codex-max` was.
    let effort = || EFFORTS.iter().find_map(|effort| bare.strip_suffix(effort));
    let known = find(&bare).or_else(|| find(effort()?));
    known.unwrap_or(OTHER_MODEL)
}

const EFFORTS: [&str; 6] = ["-minimal", "-low", "-medium", "-high", "-xhigh", "-max"];

/// Without what isn't of a model's name: `packages/public-models/README.md`.
fn bare(name: &str) -> String {
    let name = name.rsplit("::").next().unwrap_or(name);
    let name = name.rsplit('/').next().unwrap_or(name);
    let name = name.split('[').next().unwrap_or(name);
    let dated = name.rsplit_once('-');
    let dated = dated.filter(|(_, end)| end.len() == 8 && end.bytes().all(|c| c.is_ascii_digit()));
    let name = dated.map_or(name, |(name, _)| name).to_ascii_lowercase();
    // Anthropic's own id has dashes, OpenRouter's and Copilot's a dot.
    if name.starts_with("claude-") {
        return name.replace('.', "-");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prevents: a name somebody chose, or of a model nobody knows of yet, in a
    /// file that is handed on.
    #[test]
    fn a_model_is_named_only_when_anybody_can_read_about_it() {
        let cases = include_str!("../../packages/public-models/cases.json");
        let cases: Vec<(String, Option<String>)> = serde_json::from_str(cases).unwrap();
        assert!(cases.len() > 25);
        for (name, id) in cases {
            assert_eq!(
                model(&name),
                id.as_deref().unwrap_or(OTHER_MODEL),
                "{name:?}"
            );
        }
    }

    #[test]
    fn a_provider_is_named_only_when_iii_has_a_worker_for_it() {
        for name in ["ana-gateway", "Anthropic", "anthropic\u{200b}", ""] {
            assert_eq!(provider(name), OTHER_PROVIDER, "{name:?}");
        }
        for name in ["claude-code", "opencode_go", "cursor"] {
            assert_eq!(provider(name), name);
        }
    }

    /// Prevents: an entry nobody can find, as one in capitals would be.
    #[test]
    fn every_entry_is_found_by_its_own_id() {
        assert!(MODELS.len() > 40);
        for id in MODELS.keys() {
            assert_eq!(model(id), id);
        }
    }
}
