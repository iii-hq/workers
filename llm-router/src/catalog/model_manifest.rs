//! The model file (`llm-router/model-manifest.json`): which reasoning efforts
//! a model takes, for the providers whose own model list does not say. A
//! gateway in front of a vendor often lists ids and limits only.
//!
//! It is a fallback. What a provider reports about a model always wins; the
//! file fills only what the provider left open, when the catalog is read, so
//! the stored slice stays what the provider wrote.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::Deserialize;

use crate::types::model::{Model, ReasoningEffort};
use crate::types::options::{OFF, descriptors};
use crate::types::router::ListedModel;

/// The one layout this build reads; a file with another is refused. Fields a
/// build does not know are ignored, so additions need no new version. A layout
/// that older routers cannot read belongs in a file of another name: they keep
/// downloading this one.
const VERSION: u64 = 1;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ModelManifest {
    version: u64,
    /// When the file was last edited, `2026-12-23T00:00:00Z`. A copy older than
    /// the one a router was built with is not used.
    updated_at: String,
    #[serde(default)]
    providers: HashMap<String, ProviderModels>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct ProviderModels {
    models: Vec<ManifestModel>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct ManifestModel {
    /// The vendor's id without a snapshot date.
    id: String,
    /// The efforts the model takes, least first, in the vendor's own words.
    /// Empty: it takes none. A vendor's word for off (OpenAI's `none`) is no
    /// effort but `thinking_off`: listed here, a picker would show it beside Off.
    efforts: Vec<String>,
    /// The effort the model runs at when a request names none, where the
    /// vendor documents it; `off` for one that does not reason then.
    #[serde(default)]
    default_effort: Option<String>,
    /// An older model, for a picker to fold away.
    #[serde(default)]
    legacy: bool,
    /// Whether the provider worker can ask this model to think.
    thinking: bool,
    /// Whether thinking can be switched off; absent when there is none to switch.
    #[serde(default)]
    thinking_off: Option<bool>,
}

impl ProviderModels {
    /// `bare`: the [`bare_name`] of `id`.
    fn find(&self, id: &str, bare: &str) -> Option<&ManifestModel> {
        let exact = self.models.iter().find(|m| m.id == id);
        exact.or_else(|| self.models.iter().find(|m| is_a_form_of(bare, &m.id)))
    }
}

static BUNDLED: LazyLock<Arc<ModelManifest>> = LazyLock::new(|| {
    Arc::new(
        ModelManifest::parse(include_str!("../../model-manifest.json"))
            .expect("the bundled model manifest is valid (tested)"),
    )
});

/// An effort's name: requests carry it in lower case.
static EFFORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_-]{0,31}$").expect("valid (tested)"));

/// The known names, least first.
pub(crate) const EFFORT_ORDER: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// The one way `updated_at` is written, so that two compare as text.
static TIMESTAMP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$").expect("valid (tested)")
});

impl ModelManifest {
    /// The copy built into this binary.
    pub fn bundled() -> Arc<Self> {
        BUNDLED.clone()
    }

    pub fn updated_at(&self) -> &str {
        &self.updated_at
    }

    pub fn is_older_than(&self, other: &Self) -> bool {
        self.updated_at < other.updated_at
    }

    pub fn parse(json: &str) -> Result<Self, String> {
        let manifest: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if manifest.version != VERSION {
            return Err(format!("unsupported version {}", manifest.version));
        }
        if !TIMESTAMP.is_match(&manifest.updated_at) {
            return Err(format!(
                "updated_at {:?} is not a UTC time",
                manifest.updated_at
            ));
        }
        for (provider, list) in &manifest.providers {
            let mut ids = HashSet::new();
            for model in &list.models {
                if model.id.trim().is_empty() {
                    return Err(format!("{provider}: an empty model id"));
                }
                if let Some(odd) = model.efforts.iter().find(|e| !EFFORT.is_match(e)) {
                    return Err(format!("{provider}: {} has the effort {odd:?}", model.id));
                }
                // Readers take the first for the least (`reasoning: lowest`).
                let known = |e: &String| EFFORT_ORDER.iter().position(|known| known == e);
                if !model.efforts.iter().filter_map(known).is_sorted() {
                    return Err(format!("{provider}: {} does not go least first", model.id));
                }
                if let Some(own) = &model.default_effort
                    && !model.efforts.contains(own)
                    && !(own == OFF && model.thinking_off == Some(true))
                {
                    return Err(format!("{provider}: {} has no effort {own}", model.id));
                }
                if !ids.insert(model.id.as_str()) {
                    return Err(format!("{provider}: {} is listed twice", model.id));
                }
            }
        }
        Ok(manifest)
    }

    fn find(&self, provider: &str, id: &str) -> Option<&ManifestModel> {
        self.providers.get(provider)?.find(id, &bare_name(id))
    }

    /// Whether `id` is an older model, whoever lists it: a gateway, a
    /// subscription and an agent write a vendor's model under a provider of their
    /// own. What the file says of `provider`'s own model counts first. No for a
    /// model it does not know, and for one it has as a newer one, too.
    pub fn is_older(&self, provider: Option<&str>, id: &str) -> bool {
        // The console's way to write a model: `provider::id`.
        let id = id.rsplit_once("::").map_or(id, |(_, id)| id);
        if let Some(own) = provider.and_then(|provider| self.find(provider, id)) {
            return own.legacy;
        }
        let bare = bare_name(id);
        let known = self.providers.values().filter_map(|p| p.find(id, &bare));
        let mut known = known.map(|model| model.legacy).peekable();
        known.peek().is_some() && known.all(|legacy| legacy)
    }

    /// `model`, already filled, as a picker reads it.
    pub fn listed(&self, model: Model) -> ListedModel {
        let known = self.find(&model.provider, &model.id);
        let starts_off = known.is_some_and(|k| k.default_effort.as_deref() == Some(OFF));
        ListedModel {
            option_descriptors: model
                .speech
                .is_none()
                .then(|| descriptors(&model, starts_off)),
            legacy: self.is_older(Some(&model.provider), &model.id),
            model,
        }
    }

    /// Fill what the provider did not say about `model`; never replace what it did.
    pub fn fill(&self, model: &mut Model) {
        let Some(known) = self.find(&model.provider, &model.id) else {
            return;
        };
        // A provider that says a model cannot think has answered for its efforts
        // too, unless the file knows it as one that takes them without thinking.
        if model.reasoning_efforts.is_none()
            && (model.supports_thinking != Some(false) || !known.thinking)
        {
            model.reasoning_efforts = Some(
                known
                    .efforts
                    .iter()
                    .filter(|effort| *effort != "xhigh" || model.supports_xhigh != Some(false))
                    .map(|effort| ReasoningEffort {
                        effort: effort.clone(),
                        description: None,
                        default: false,
                    })
                    .collect(),
            );
        }
        // Vendors list a model's efforts without saying which is its own.
        if let Some(efforts) = &mut model.reasoning_efforts
            && !efforts.iter().any(|e| e.default)
        {
            for effort in efforts {
                effort.default = known.default_effort.as_ref() == Some(&effort.effort);
            }
        }
        if model.supports_xhigh.is_none() {
            model.supports_xhigh = model
                .reasoning_efforts
                .as_ref()
                .map(|efforts| efforts.iter().any(|e| e.effort == "xhigh"));
        }
        if model.supports_thinking_off.is_none() && model.supports_thinking != Some(false) {
            model.supports_thinking_off = known.thinking_off;
        }
        // Only a "no" is filled in. A "yes" would make the provider ask for
        // thinking on requests that name no level, which a gateway's callers
        // never had; the levels alone are enough to offer and send one.
        if !known.thinking {
            model.supports_thinking.get_or_insert(false);
        }
    }
}

/// What a gateway or a snapshot adds after a model's name: `-20260115`,
/// `-2026-01-15`, `-latest`, `-v1`, `:0`, `@20260115`, and Claude Code's `[1m]`.
static ADDED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:-(?:latest|v\d+|\d{8}|\d{4}-\d{2}-\d{2}))*(?:[@:\[][^/]*)?$")
        .expect("valid (tested)")
});

/// `id` in lower case, without what was [`ADDED`] to the model's name.
fn bare_name(id: &str) -> String {
    ADDED.replace(&id.to_ascii_lowercase(), "").into_owned()
}

/// Whether an id, as its [`bare_name`], is a gateway's or a snapshot's way to
/// write `name`: with a prefix (`anthropic/`, `us.anthropic.`), an ending ([`ADDED`]) or dots in the
/// version (`claude-opus-5.6`). Another version or variant is another model:
/// `claude-opus-5-7` and `gpt-5-mini` are no form of `claude-opus-5` and `gpt-5`.
fn is_a_form_of(id: &str, name: &str) -> bool {
    let plain = |s: &str| s.to_ascii_lowercase().replace('.', "-");
    let Some(at) = id.len().checked_sub(name.len()) else {
        return false;
    };
    let (Some(prefix), Some(rest)) = (id.get(..at), id.get(at..)) else {
        return false;
    };
    (prefix.is_empty() || prefix.ends_with(['/', '.'])) && plain(rest) == plain(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A row as a gateway lists it: an id and limits, nothing about thinking.
    fn bare(provider: &str, id: &str) -> Model {
        serde_json::from_value(json!({
            "id": id, "provider": provider,
            "context_window": 200_000, "max_output_tokens": 64_000,
        }))
        .unwrap()
    }

    fn efforts(model: &Model) -> Vec<&str> {
        model
            .reasoning_efforts
            .iter()
            .flatten()
            .map(|e| e.effort.as_str())
            .collect()
    }

    #[test]
    fn a_bare_row_gets_the_models_own_efforts() {
        for (id, want) in [
            (
                "claude-opus-5-6",
                &["low", "medium", "high", "xhigh", "max"][..],
            ),
            ("claude-sonnet-4-6", &["low", "medium", "high", "max"]),
            (
                "claude-sonnet-4-6-20260115",
                &["low", "medium", "high", "max"],
            ),
        ] {
            let mut model = bare("anthropic", id);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(efforts(&model), want, "{id}");
            assert_eq!(model.supports_thinking, None, "{id}: not the file's to say");
            assert_eq!(model.supports_xhigh, Some(want.contains(&"xhigh")), "{id}");
        }
    }

    #[test]
    fn a_listed_row_says_its_options_and_whether_a_newer_model_took_its_place() {
        let manifest: ModelManifest = serde_json::from_value(json!({
            "version": 1, "updated_at": "2026-12-24T16:00:00Z",
            "providers": { "openai": { "models": [
                { "id": "old", "efforts": ["low", "high"], "default_effort": "off",
                  "thinking": true, "thinking_off": true, "legacy": true },
                { "id": "new", "efforts": ["low", "high"], "default_effort": "high",
                  "thinking": true },
            ] } },
        }))
        .unwrap();
        for (id, default, legacy) in [("old", "off", true), ("new", "high", false)] {
            let mut model = bare("openai", id);
            manifest.fill(&mut model);
            let row = serde_json::to_value(manifest.listed(model)).unwrap();
            assert_eq!(row["id"], id, "the model's own fields stay where they were");
            assert_eq!(row["legacy"] == true, legacy, "{row}");
            let choices = row["option_descriptors"][0]["options"].as_array().unwrap();
            let marked = choices.iter().find(|c| c["isDefault"] == true).unwrap();
            assert_eq!(marked["id"], default, "{row}");
        }
        let unknown = manifest.listed(bare("openai", "unknown"));
        assert_eq!(unknown.option_descriptors, Some(Vec::new()));
    }

    // Prevents: a subscription's or an agent's list that stays long, since the
    // file has its models under the vendor's name.
    #[test]
    fn an_older_model_is_one_whoever_lists_it() {
        let model = |id: &str, legacy: bool| json!({ "id": id, "efforts": [], "thinking": false, "legacy": legacy });
        let manifest: ModelManifest = serde_json::from_value(json!({
            "version": 1, "updated_at": "2026-12-27T00:00:00Z",
            "providers": {
                "vendor": { "models": [model("wren-4", true), model("wren-5", false), model("both", true)] },
                "other": { "models": [model("both", false)] },
            },
        }))
        .unwrap();
        for id in [
            "wren-4",
            "wren-4[1m]",
            "wren-4-20260115",
            "vendor/wren-4",
            "agent::wren-4",
        ] {
            assert!(manifest.is_older(None, id), "{id}");
            assert!(manifest.is_older(Some("agent"), id), "{id}");
            assert!(manifest.listed(bare("agent", id)).legacy, "{id}");
        }
        // Newer, unknown, another variant, or somebody's current one.
        for id in ["wren-5", "wren-6", "wren-4-mini", "wren", "both", ""] {
            assert!(!manifest.is_older(None, id), "{id}");
        }
        assert!(manifest.is_older(Some("vendor"), "both"));
        assert!(!manifest.is_older(Some("other"), "both"));
        // The rest of the file is still only for the provider it names.
        let mut row = bare("agent", "wren-4");
        manifest.fill(&mut row);
        assert_eq!(row, bare("agent", "wren-4"));
    }

    #[test]
    fn a_bare_row_learns_whether_thinking_can_be_turned_off() {
        for (id, off) in [
            ("claude-sonnet-5-5", Some(true)),
            ("claude-opus-5", Some(true)),
            ("anthropic/claude-sonnet-5-5", Some(true)),
            ("us.anthropic.claude-sonnet-5-5-v1:0", Some(true)),
            ("claude-opus-5@20260301", Some(true)),
            ("claude-opus-5-6", Some(false)),
            ("anthropic/claude-opus-5.6", Some(false)),
            ("claude-fable-5-2", Some(false)),
        ] {
            let mut model = bare("anthropic", id);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(model.supports_thinking_off, off, "{id}");
            assert_eq!(efforts(&model).last(), Some(&"max"), "{id}");
        }
    }

    /// OpenAI's `GET /v1/models` lists ids only, so all of this is the file's.
    /// developers.openai.com/api/docs/models/<id>, December 2026; for GPT-6.2
    /// the page only refuses `none`, the levels are Codex's published ones.
    #[test]
    fn an_openai_row_gets_the_documented_efforts_and_off() {
        const TO_HIGH: &[&str] = &["low", "medium", "high"];
        const TO_XHIGH: &[&str] = &["low", "medium", "high", "xhigh"];
        const TO_MAX: &[&str] = &["low", "medium", "high", "xhigh", "max"];
        const PRO: &[&str] = &["medium", "high", "xhigh"];
        const GPT_5: &[&str] = &["minimal", "low", "medium", "high"];
        let documented = [
            ("gpt-6.3-astra", TO_MAX, false),
            ("gpt-6.2-astra", TO_MAX, false),
            ("gpt-6.2-sol", TO_MAX, false),
            ("gpt-6.1-sol", TO_MAX, false),
            ("gpt-6.1-terra", TO_MAX, true),
            ("gpt-6-astra", TO_MAX, false),
            ("gpt-6-sol", TO_MAX, true),
            ("gpt-6-luna", TO_MAX, true),
            ("gpt-5.6", TO_MAX, true),
            ("gpt-5.6-sol", TO_MAX, true),
            ("gpt-5.6-terra", TO_MAX, true),
            ("gpt-5.6-luna", TO_MAX, true),
            ("gpt-5.5", TO_XHIGH, true),
            ("gpt-5.5-pro", PRO, false),
            ("gpt-5.4", TO_XHIGH, true),
            ("gpt-5.4-pro", PRO, false),
            ("gpt-5.4-mini", TO_XHIGH, true),
            ("gpt-5.4-nano", TO_XHIGH, true),
            ("gpt-5.3-codex", TO_XHIGH, false),
            ("gpt-5.2", TO_XHIGH, true),
            ("gpt-5.2-pro", PRO, false),
            ("gpt-5.2-codex", TO_XHIGH, false),
            ("gpt-5.1", TO_HIGH, true),
            ("gpt-5", GPT_5, false),
            ("gpt-5-mini", GPT_5, false),
            ("gpt-5-nano", GPT_5, false),
            ("gpt-5-pro", &["high"], false),
            ("o3", TO_HIGH, false),
        ];
        let file = ModelManifest::bundled();
        let listed = &file.providers["openai"].models;
        assert_eq!(listed.len(), documented.len(), "a model without a test row");
        for (id, want, off) in documented {
            for id in [id.to_string(), format!("{id}-2026-01-15")] {
                let mut model = bare("openai", &id);
                ModelManifest::bundled().fill(&mut model);
                assert_eq!(efforts(&model), want, "{id}");
                assert_eq!(model.supports_thinking_off, Some(off), "{id}");
                assert_eq!(model.supports_xhigh, Some(want.contains(&"xhigh")), "{id}");
            }
        }
    }

    /// A local server behind the `openai` provider names its models as it likes.
    #[test]
    fn a_name_that_only_resembles_a_gpt_model_gets_nothing() {
        for id in [
            "gpt-oss-20b",
            "openai/gpt-oss-120b",
            "gpt-5-distill",
            "gpt-5.2-abliterated-GGUF",
            "my-gpt-5.2",
            "o3-mini-finetune",
            "qwen3-coder:30b",
            "gpt-6-chat-thinking",
        ] {
            let mut model = bare("openai", id);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(model, bare("openai", id));
        }
    }

    #[test]
    fn what_the_provider_says_wins() {
        let mut model = bare("anthropic", "claude-opus-5-6");
        model.reasoning_efforts = Some(vec![ReasoningEffort {
            effort: "ultra".into(),
            description: None,
            default: false,
        }]);
        model.supports_thinking_off = Some(true);
        ModelManifest::bundled().fill(&mut model);
        assert_eq!(efforts(&model), ["ultra"]);
        assert_eq!(model.supports_thinking_off, Some(true));

        // It ruled out one level without listing the rest.
        let mut model = bare("anthropic", "claude-opus-5-6");
        model.supports_xhigh = Some(false);
        ModelManifest::bundled().fill(&mut model);
        assert_eq!(efforts(&model), ["low", "medium", "high", "max"]);
        assert_eq!(model.supports_xhigh, Some(false));

        let mut model = bare("anthropic", "claude-opus-5-6");
        model.supports_thinking = Some(false);
        ModelManifest::bundled().fill(&mut model);
        assert_eq!(model.supports_thinking, Some(false));
        assert_eq!(model.reasoning_efforts, None);
        assert_eq!(model.supports_thinking_off, None);
    }

    #[test]
    fn the_models_own_effort_is_marked_also_on_a_reported_list() {
        let own = |model: &Model| {
            let efforts = model.reasoning_efforts.iter().flatten();
            let own: Vec<&str> = efforts
                .filter(|e| e.default)
                .map(|e| e.effort.as_str())
                .collect();
            own.join(",")
        };
        let listed = |names: &[&str], default: &str| {
            let list = names.iter().map(|name| ReasoningEffort {
                effort: name.to_string(),
                description: None,
                default: *name == default,
            });
            Some(list.collect::<Vec<_>>())
        };
        for (id, reported, want) in [
            ("claude-opus-5-6", None, "medium"),
            ("claude-opus-5", None, "high"),
            ("claude-opus-5-6", listed(&["low", "medium"], ""), "medium"),
            // The provider's word wins, and a list without the level gets no mark.
            ("claude-opus-5-6", listed(&["low", "medium"], "low"), "low"),
            ("claude-opus-5-6", listed(&["low", "high"], ""), ""),
            ("claude-haiku-4-5", None, ""),
        ] {
            let mut model = bare("anthropic", id);
            model.reasoning_efforts = reported;
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(own(&model), want, "{id}");
        }
    }

    #[test]
    fn a_model_the_file_does_not_name_is_left_alone() {
        for (provider, id) in [
            ("anthropic", "claude-mystery-9"),
            ("openrouter", "claude-opus-5-6"),
        ] {
            let mut model = bare(provider, id);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(model, bare(provider, id));
        }
    }

    #[test]
    fn a_broken_file_is_refused() {
        let model = |id: &str| json!({ "id": id, "efforts": ["low"], "thinking": true });
        let file = |version: u64, models: Vec<serde_json::Value>| {
            json!({
                "version": version, "updated_at": "2026-12-23T00:00:00Z",
                "providers": { "p": { "models": models } }
            })
            .to_string()
        };
        assert!(ModelManifest::parse(&file(1, vec![model("a"), model("b")])).is_ok());
        assert!(ModelManifest::parse(&file(2, vec![model("a")])).is_err());
        assert!(ModelManifest::parse(&file(1, vec![model("a"), model("a")])).is_err());
        assert!(ModelManifest::parse(&file(1, vec![model(" ")])).is_err());
        for (efforts, good) in [
            (json!(["low", "zenith", "max"]), true),
            (json!(["max", "low"]), false),
            (json!(["Max"]), false),
            (json!([""]), false),
        ] {
            let mut one = model("a");
            one["efforts"] = efforts.clone();
            let parsed = ModelManifest::parse(&file(1, vec![one]));
            assert_eq!(parsed.is_ok(), good, "{efforts}");
        }
        assert!(ModelManifest::parse("not json").is_err());
        let mut odd = model("a");
        odd["default_effort"] = json!("high");
        assert!(ModelManifest::parse(&file(1, vec![odd])).is_err());
        // A model that starts without thinking marks no effort, where it can.
        for (thinking_off, taken) in [(json!(true), true), (json!(false), false)] {
            let mut starts_off = model("a");
            starts_off["default_effort"] = json!("off");
            starts_off["thinking_off"] = thinking_off;
            let read = ModelManifest::parse(&file(1, vec![starts_off]));
            assert_eq!(read.is_ok(), taken);
        }
        let undated = json!({ "version": 1, "updated_at": "yesterday", "providers": {} });
        assert!(ModelManifest::parse(&undated.to_string()).is_err());
    }

    #[test]
    fn a_gateways_spelling_is_the_same_model_and_another_version_is_not() {
        for (id, name) in [
            ("claude-opus-4-20250514", "claude-opus-4"),
            ("gpt-5.1-2025-11-13", "gpt-5.1"),
            ("gpt-5-1", "gpt-5.1"),
            ("anthropic/claude-opus-5.6", "claude-opus-5-6"),
            ("anthropic.claude-opus-5", "claude-opus-5"),
            ("us.anthropic.claude-sonnet-5-5-v1:0", "claude-sonnet-5-5"),
            ("anthropic/claude-opus-5:beta", "claude-opus-5"),
            ("claude-opus-5@20260301", "claude-opus-5"),
            ("Claude-Opus-5-latest", "claude-opus-5"),
            ("@cf/anthropic/claude-opus-5", "claude-opus-5"),
            (
                "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-opus-5-v1:0",
                "claude-opus-5",
            ),
        ] {
            assert!(is_a_form_of(&bare_name(id), name), "{id} is {name}");
        }
        for (id, name) in [
            ("claude-opus-5-7", "claude-opus-5"),
            ("claude-opus-5.7", "claude-opus-5"),
            ("claude-opus-5-fast", "claude-opus-5"),
            ("my-claude-opus-5", "claude-opus-5"),
            ("gpt-5-mini", "gpt-5"),
            ("gpt-5.1", "gpt-5"),
            ("opus", "claude-opus-5"),
            ("modèle-é", "gpt-5.1"),
        ] {
            assert!(!is_a_form_of(&bare_name(id), name), "{id} is not {name}");
        }
    }

    /// Opus 4.5 takes efforts and no adaptive thinking: a provider that reports
    /// only the latter has not said it takes none.
    #[test]
    fn a_model_known_to_take_efforts_without_thinking_gets_them() {
        for (id, want) in [
            ("claude-opus-4-5-20251101", &["low", "medium", "high"][..]),
            ("claude-sonnet-4-5-20250929", &[]),
        ] {
            let mut model = bare("anthropic", id);
            model.supports_thinking = Some(false);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(efforts(&model), want, "{id}");
            assert!(model.reasoning_efforts.is_some(), "{id}");
            assert_eq!(model.supports_thinking_off, None, "{id}");
        }
    }
}
