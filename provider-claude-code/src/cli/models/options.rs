//! What a person can choose for a model beside the model itself: the
//! `option_descriptors` of its row. `picks.rs` reads what a turn picked, and
//! `started.rs` hands it to Claude Code.
//!
//! Which options a model has, and what each is at when nothing is picked, is
//! what Claude Code reports for this person (`ask.rs`). It does not report
//! two things, which are as T3 Code's model file has them (MIT, `claudeAgent`
//! in `model-manifest.json`): which models come with two context windows
//! ([`BOTH_WINDOWS`]), and that `ultrathink` in a prompt is for the models
//! that decide themselves how long to think.

use llm_router::types::options::{DEFAULT, EFFORT, FAST_MODE, effort_label};
use llm_router::types::{OptionChoice, OptionDescriptor, OptionRole};
use serde_json::Value;

use super::Listed;
use super::ask::Applied;
use crate::cli::catalog;

pub(super) const ULTRACODE: &str = "ultracode";
pub(super) const THINKING: &str = "thinking";
pub(super) const CONTEXT_WINDOW: &str = "contextWindow";
/// The word in a prompt that asks for more thinking: shown, never picked.
const ULTRATHINK: &str = "ultrathink";
pub(super) const LARGE: &str = "1m";
pub(super) const SMALL: &str = "200k";
/// What `claude --model` takes after the id for the large window.
pub(super) const LARGE_SUFFIX: &str = "[1m]";

/// The models with a 200k and a 1M window. The later ones have the large one
/// only, the earlier ones the small one.
const BOTH_WINDOWS: [&str; 2] = ["claude-opus-4-6", "claude-sonnet-4-6"];

/// Whether `id`, with or without `[1m]`, has both windows.
pub(super) fn both_windows(id: &str) -> bool {
    BOTH_WINDOWS.contains(&crate::curated::base_id(catalog::bare(id)))
}

/// `id` as its row has it: the window is an option there, not another model.
pub(super) fn row_id(id: &str) -> String {
    if both_windows(id) {
        catalog::bare(id).to_string()
    } else {
        id.to_string()
    }
}

/// Whether the person's settings turn the 1M window off everywhere.
pub(super) fn large_is_off(settings: &Value) -> bool {
    let var = &settings["env"]["CLAUDE_CODE_DISABLE_1M_CONTEXT"];
    let var = var.as_str().map_or_else(|| var.to_string(), str::to_string);
    !matches!(
        var.to_ascii_lowercase().as_str(),
        "" | "null" | "0" | "false"
    )
}

/// Whether `model` starts on its 1M window when no window is picked: the
/// person's settings, or a family's route, name it with `[1m]`.
pub(super) fn starts_large(settings: &Value, model: &Listed) -> bool {
    let named = settings["model"].as_str().unwrap_or_default().trim();
    let named = named.ends_with(LARGE_SUFFIX) && row_id(named) == model.id;
    both_windows(&model.id) && !large_is_off(settings) && (model.starts_1m || named)
}

// ---------------------------------------------------------------------------
// The row

fn switch(id: &str, label: &str, description: &str, now: Option<bool>) -> OptionDescriptor {
    OptionDescriptor::Boolean {
        id: id.into(),
        label: label.into(),
        description: Some(description.into()),
        current_value: now,
        role: None,
    }
}

fn effort_option(model: &Model<'_>) -> Option<OptionDescriptor> {
    let Listed {
        efforts,
        ultrathink,
        ..
    } = model.listed;
    if efforts.is_empty() {
        return None;
    }
    let default = model
        .applied
        .and_then(|a| a.effort.as_ref())
        .filter(|effort| efforts.contains(effort));
    let mut options = Vec::with_capacity(efforts.len() + 2);
    if default.is_none() {
        options.push(OptionChoice {
            id: DEFAULT.into(),
            label: "Default".into(),
            description: Some("What Claude Code does by itself".into()),
            is_default: true,
        });
    }
    options.extend(efforts.iter().map(|effort| OptionChoice {
        id: effort.clone(),
        label: effort_label(effort),
        description: None,
        is_default: Some(effort) == default,
    }));
    let mut prompt_injected_values = Vec::new();
    if *ultrathink {
        prompt_injected_values.push(ULTRATHINK.to_string());
        options.push(OptionChoice {
            id: ULTRATHINK.into(),
            label: "Ultrathink".into(),
            description: None,
            is_default: false,
        });
    }
    Some(OptionDescriptor::Select {
        id: EFFORT.into(),
        label: "Reasoning".into(),
        description: None,
        options,
        current_value: None,
        prompt_injected_values,
        role: Some(OptionRole::Reasoning),
    })
}

/// Whether a conversation starts in fast mode by the person's settings.
/// `None` where they do not say: on Fable `fastMode` does not count in the
/// person's own `settings.json`, only in the file a conversation is started
/// with (`--settings`), which is where a pick goes (`InFile::write`; seen on
/// 2.1.357: `speed: fast` in the request with the one, not with the other).
pub(super) fn starts_fast(settings: &Value, id: &str) -> Option<bool> {
    let on = settings["fastMode"] == true && settings["fastModePerSessionOptIn"] != true;
    if on && id.contains("fable") {
        return None;
    }
    Some(on)
}

pub(super) fn starts_thinking(settings: &Value) -> bool {
    settings["alwaysThinkingEnabled"] != false
}

/// A model of the list, with what a conversation on it starts at.
pub(super) struct Model<'a> {
    pub listed: &'a Listed,
    /// `None`: Claude Code did not say (an older one).
    pub applied: Option<&'a Applied>,
}

/// The options of `model`, the effort first.
pub(super) fn descriptors(settings: &Value, model: &Model<'_>) -> Vec<OptionDescriptor> {
    let mut options: Vec<OptionDescriptor> = effort_option(model).into_iter().collect();
    if let Some(applied) = model.applied.filter(|a| a.ultracode_available) {
        options.push(switch(
            ULTRACODE,
            "Ultracode",
            "Plans large tasks as workflows of many sub-agents; uses far more tokens",
            Some(applied.ultracode),
        ));
    }
    if model.listed.fast == Some(true) {
        options.push(switch(
            FAST_MODE,
            "Fast Mode",
            "Faster answers at a higher price; a subscription pays it from usage credits",
            starts_fast(settings, &model.listed.id),
        ));
    }
    if model.listed.thinking_off == Some(true) {
        options.push(switch(
            THINKING,
            "Thinking",
            "Off: it answers without thinking first",
            Some(starts_thinking(settings)),
        ));
    }
    if both_windows(&model.listed.id) && !large_is_off(settings) {
        let large = starts_large(settings, model.listed);
        let window = |id: &str, label: &str, is_default| OptionChoice {
            id: id.into(),
            label: label.into(),
            description: None,
            is_default,
        };
        options.push(OptionDescriptor::Select {
            id: CONTEXT_WINDOW.into(),
            label: "Context Window".into(),
            description: None,
            options: vec![window(SMALL, "200k", !large), window(LARGE, "1M", large)],
            current_value: None,
            prompt_injected_values: Vec::new(),
            role: None,
        });
    }
    options
}

#[cfg(test)]
mod tests;
