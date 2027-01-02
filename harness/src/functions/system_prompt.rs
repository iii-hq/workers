//! Request-independent preview of the system prompt layers a session will use.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::prompt::{self, SystemPromptStrategy};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SelectedSystemPrompt {
    pub name: String,
    pub body: String,
    #[serde(default)]
    pub strategy: SystemPromptStrategy,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SystemPromptRequest {
    pub session_id: String,
    /// Return only the built-in default layer, without session, runtime,
    /// registry, or hook layers.
    #[serde(default)]
    pub default_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_prompt: Option<SelectedSystemPrompt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filesystem_root: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SystemPromptPartKind {
    BuiltIn,
    Selected,
    Skills,
    Runtime,
    Injected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SystemPromptPart {
    pub kind: SystemPromptPartKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SystemPromptPreview {
    pub parts: Vec<SystemPromptPart>,
}

pub async fn handle(
    deps: &Deps,
    req: SystemPromptRequest,
) -> Result<SystemPromptPreview, HarnessError> {
    if req.default_only {
        return Ok(default_only_preview(default_identity(deps).await));
    }
    let cfg = deps.cfg().await;
    let record = crate::state::get_turn(&deps.iii, &req.session_id, cfg.session_timeout_ms).await?;
    // With no caller-supplied selection, the turn record's RESOLVED prompt is
    // the session's truth: it is what the last turn ran under and — prompt
    // fields omitted — what the next send inherits. A `None` there (a
    // `disabled` turn) means no built-in layer at all. A selection previews a
    // NEW composition instead, so it rebuilds the built-in fresh.
    let frozen = match (&req.selected_prompt, record.as_ref()) {
        (None, Some(record)) => Some(record.options.system_prompt.clone()),
        _ => None,
    };
    let filesystem_root = req.filesystem_root.or_else(|| match record.as_ref() {
        Some(record) => record.options.filesystem_root().map(str::to_string),
        None => cfg.resolved_default_filesystem_root(),
    });
    let policy = match record.as_ref() {
        Some(record) => record.options.functions.as_ref(),
        None => cfg.default_functions.as_ref(),
    };
    let (built_in_name, built_in) = match frozen {
        Some(prompt) => ("session (frozen at send)".to_string(), prompt),
        None => {
            let (name, mut identity) = default_identity(deps).await;
            if name == EMBEDDED {
                let prev = record.as_ref().map(|record| &record.options);
                identity =
                    super::send::with_lines(deps, policy, prev, true, false, &identity).await;
            }
            (name, Some(identity))
        }
    };
    let seeded = record
        .as_ref()
        .and_then(|record| record.options.seeded_contracts.as_deref());
    let response_language = record
        .as_ref()
        .and_then(|record| record.options.response_language.as_ref());
    let runtime = crate::turn_loop::runtime_context_aid(
        &req.session_id,
        filesystem_root.as_deref(),
        deps.filesystem_boundary("shell::exec", record.as_ref().map(|r| &r.options))
            .await,
        response_language,
        record
            .as_ref()
            .and_then(|record| record.options.composer_args.as_deref()),
        policy,
        record
            .as_ref()
            .filter(|_| cfg.co_author)
            .map(|record| record.options.model.as_str()),
        None,
    );
    let skills = record
        .as_ref()
        .and_then(|record| record.options.skill_context.as_ref())
        .and_then(|context| context.baseline.clone());
    // The injections the session's next step selects, as the turn loop
    // selects them.
    let selection = match record.as_ref() {
        Some(record) => deps.hooks.static_injection_input(record, record.step),
        None => serde_json::json!({
            "point": crate::hooks::HookPoint::PreGenerate.input_name(),
            "session_id": req.session_id,
        }),
    };
    let injections = deps
        .hooks
        .static_injections(&selection)
        .into_iter()
        .filter_map(|binding| {
            let body = binding.inject_prompt?;
            Some(SystemPromptPart {
                kind: SystemPromptPartKind::Injected,
                name: Some(worker_name(&binding.target)),
                body,
            })
        })
        .collect();

    let mut parts = build_parts(
        built_in_name,
        built_in,
        req.selected_prompt,
        skills,
        runtime,
        injections,
    );
    // The seeded block is a cache section of its own, between the stable
    // prefix and the session context (`turn_loop::with_runtime_context`).
    if let Some(block) = seeded {
        parts.insert(parts.len() - 1, preloaded_part(block));
    }
    Ok(SystemPromptPreview { parts })
}

/// The seeded `<preloaded_functions>` block as a preview part.
fn preloaded_part(block: &str) -> SystemPromptPart {
    SystemPromptPart {
        kind: SystemPromptPartKind::Runtime,
        name: Some("preloaded functions".into()),
        body: block.to_string(),
    }
}

const EMBEDDED: &str = "embedded harness default";

/// The effective default identity and its user-facing source label. The
/// label follows the LOOKUP's source, never a body comparison — a stored
/// `system-prompts/default` entry whose text happens to equal the embedded
/// prompt is still reported as stored.
async fn default_identity(deps: &Deps) -> (String, String) {
    let effective = prompt::effective_default(deps).await;
    let name = if effective.stored {
        "stored default (system-prompts/default)"
    } else {
        EMBEDDED
    };
    (name.to_string(), effective.identity)
}

fn default_only_preview((name, identity): (String, String)) -> SystemPromptPreview {
    SystemPromptPreview {
        parts: vec![SystemPromptPart {
            kind: SystemPromptPartKind::BuiltIn,
            name: Some(name),
            body: identity,
        }],
    }
}

fn worker_name(function_id: &str) -> String {
    function_id
        .split_once("::")
        .map(|(worker, _)| worker)
        .unwrap_or(function_id)
        .to_string()
}

fn build_parts(
    built_in_name: String,
    built_in: Option<String>,
    selected: Option<SelectedSystemPrompt>,
    skills: Option<String>,
    runtime: String,
    injections: Vec<SystemPromptPart>,
) -> Vec<SystemPromptPart> {
    let selected = selected.filter(|prompt| !prompt.body.is_empty());
    let strategy = selected.as_ref().map(|prompt| prompt.strategy);
    let mut parts = Vec::new();
    if let Some(built_in) = built_in
        && !matches!(
            strategy,
            Some(SystemPromptStrategy::Override | SystemPromptStrategy::Disabled)
        )
    {
        parts.push(SystemPromptPart {
            kind: SystemPromptPartKind::BuiltIn,
            name: Some(built_in_name),
            body: built_in,
        });
    }
    if let Some(prompt) =
        selected.filter(|prompt| prompt.strategy != SystemPromptStrategy::Disabled)
    {
        parts.push(SystemPromptPart {
            kind: SystemPromptPartKind::Selected,
            name: Some(prompt.name),
            body: prompt.body,
        });
    }
    if let Some(body) = skills.filter(|body| !body.is_empty()) {
        parts.push(SystemPromptPart {
            kind: SystemPromptPartKind::Skills,
            name: None,
            body,
        });
    }
    // Hook prompts sit in the stable prefix, before the per-session context.
    parts.extend(injections);
    parts.push(SystemPromptPart {
        kind: SystemPromptPartKind::Runtime,
        name: None,
        body: runtime,
    });
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_only_preview_carries_the_effective_identity_and_source() {
        assert_eq!(
            default_only_preview((
                "embedded harness default".into(),
                prompt::DEFAULT.to_string()
            )),
            SystemPromptPreview {
                parts: vec![SystemPromptPart {
                    kind: SystemPromptPartKind::BuiltIn,
                    name: Some("embedded harness default".into()),
                    body: prompt::DEFAULT.into(),
                }],
            }
        );
        let stored = default_only_preview((
            "stored default (system-prompts/default)".into(),
            "You are CUSTOM.".into(),
        ));
        assert_eq!(stored.parts[0].body, "You are CUSTOM.");
        assert_eq!(
            stored.parts[0].name.as_deref(),
            Some("stored default (system-prompts/default)")
        );
    }

    #[test]
    fn enrich_preview_keeps_layers_separate_and_in_send_order() {
        let parts = build_parts(
            "embedded harness default".into(),
            Some("built in".into()),
            Some(SelectedSystemPrompt {
                name: "ptbr".into(),
                body: "selected".into(),
                strategy: SystemPromptStrategy::Enrich,
            }),
            Some("skill index".into()),
            "session context".into(),
            vec![SystemPromptPart {
                kind: SystemPromptPartKind::Injected,
                name: Some("fp".into()),
                body: "fp guidance".into(),
            }],
        );
        assert_eq!(
            parts.iter().map(|part| part.kind).collect::<Vec<_>>(),
            vec![
                SystemPromptPartKind::BuiltIn,
                SystemPromptPartKind::Selected,
                SystemPromptPartKind::Skills,
                SystemPromptPartKind::Injected,
                SystemPromptPartKind::Runtime,
            ]
        );
        assert_eq!(parts[3].name.as_deref(), Some("fp"));
        assert_eq!(parts[2].body, "skill index");
    }

    #[test]
    fn override_preview_omits_the_replaced_built_in_layer() {
        let parts = build_parts(
            "embedded harness default".into(),
            Some("built in".into()),
            Some(SelectedSystemPrompt {
                name: "strict".into(),
                body: "selected".into(),
                strategy: SystemPromptStrategy::Override,
            }),
            None,
            "session context".into(),
            Vec::new(),
        );
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].kind, SystemPromptPartKind::Selected);
        assert_eq!(parts[1].kind, SystemPromptPartKind::Runtime);
    }

    #[test]
    fn frozen_record_prompt_replaces_the_rebuilt_built_in() {
        // No caller selection + a turn record → the record's resolved prompt
        // IS the first part, whatever it resolved to at send time.
        let parts = build_parts(
            "session (frozen at send)".into(),
            Some("You are TESTBOT.".into()),
            None,
            None,
            "session context".into(),
            Vec::new(),
        );
        assert_eq!(parts[0].kind, SystemPromptPartKind::BuiltIn);
        assert_eq!(parts[0].name.as_deref(), Some("session (frozen at send)"));
        assert_eq!(parts[0].body, "You are TESTBOT.");

        // A prior `disabled` turn resolved to no prompt: no built-in layer.
        let parts = build_parts(
            "session (frozen at send)".into(),
            None,
            None,
            None,
            "session context".into(),
            Vec::new(),
        );
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].kind, SystemPromptPartKind::Runtime);
    }

    #[test]
    fn worker_name_uses_the_function_namespace() {
        assert_eq!(worker_name("fp::inject-guidance"), "fp");
        assert_eq!(worker_name("bare"), "bare");
    }
}
