//! `harness::spawn` — spawn a sub-agent in a child session (harness.md §
//! Sub-agents). Returns the child's ids immediately; a spawn from a turn, or a
//! direct one naming `parent_session_id`, first creates the parent's child report
//! (`child_report`), which notifies the parent when the child ends. Designed to be
//! called by the model through `agent_call`; the dispatch layer records the
//! child linkage on a `Done` checkpoint (creation count, status, stop cascade).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::send::MessageInput;
use crate::prompt::SystemPromptStrategy;
use crate::spawn_worktree::SpawnWorktree;
use crate::types::model::ThinkingLevel;
use crate::types::output::OutputContract;
use crate::types::turn::FunctionPolicy;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubagentIcon {
    Agent,
    Code,
    Search,
    Terminal,
    Database,
    Test,
    Review,
    Docs,
    Design,
}

/// Closed palette consumed by UIs. A colour outside it (models like to say
/// `orange`) falls back to `neutral` instead of failing the whole spawn on a
/// display-only field — a rejected spawn cost a live orchestrator a step and
/// a re-dispatch (MOT-4718).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubagentColor {
    Neutral,
    Blue,
    Purple,
    Teal,
    Green,
    Amber,
    Rose,
}

impl<'de> Deserialize<'de> for SubagentColor {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // `#[serde(other)]` is only allowed on tagged enums, so the fallback
        // is spelled out: any token outside the palette is `neutral`.
        Ok(match String::deserialize(deserializer)?.as_str() {
            "blue" => Self::Blue,
            "purple" => Self::Purple,
            "teal" => Self::Teal,
            "green" => Self::Green,
            "amber" => Self::Amber,
            "rose" => Self::Rose,
            _ => Self::Neutral,
        })
    }
}

/// Display-only identity for a spawned child. The name becomes the session
/// title; icon and color are closed semantic tokens consumed by UIs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubagentDisplay {
    /// Short functional name such as `Frontend`; trimmed, and cut to its first
    /// 48 characters when longer.
    #[schemars(length(min = 1))]
    pub name: String,
    #[serde(
        default,
        deserialize_with = "lenient_icon",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<SubagentIcon>")]
    pub icon: Option<SubagentIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<SubagentColor>,
}

/// Icon is display-only like colour: an unknown token (models invent `book`)
/// is dropped rather than refusing the spawn, so the agent profile's icon or
/// the UI default applies.
fn lenient_icon<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<SubagentIcon>, D::Error> {
    Ok(Option::<String>::deserialize(d)?
        .and_then(|t| serde_json::from_value(serde_json::Value::String(t)).ok()))
}

/// Whose folder a child works in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Isolation {
    Shared,
    Worktree,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SpawnOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// How `system_prompt` combines with the built-in prompt.
    #[serde(default)]
    pub system_prompt_strategy: SystemPromptStrategy,
    /// Turn cap for the child, capped at the parent's remaining budget; omit
    /// unless required (small values strand the child).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    /// Inherits the parent's ceiling unless explicitly narrowed/overridden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    /// The child's deliverable: text / json / json+schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputContract>,
    /// Override of the child's validation-retry budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_validation_retries: Option<u32>,
    /// Dispatch policy for the child, intersected with the parent's (narrow,
    /// never escalate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<FunctionPolicy>,
    /// Exact skill ids advertised to the child; omitted or empty means all (a
    /// reused child inherits when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<String>>,
    /// Let the child spawn, send, and remove observers (still capped by the
    /// parent's policy); default false makes it a leaf.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orchestrator: Option<bool>,
    /// Fan-out guard for the child's own spawns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_children: Option<u32>,
    /// Absolute filesystem root for the child turn; omit to inherit the
    /// parent's (a reused child keeps its own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filesystem_root: Option<String>,
    /// `shared` (default): the child works in your folder. `worktree`: in a
    /// new git worktree on a branch of its own, so children never write into
    /// each other's files. It starts from the commit you have checked out;
    /// your uncommitted changes are NOT in it, so commit what the child needs
    /// first. The answer and the child's report name its branch and folder:
    /// tell the child to commit, and merge its branch. The spawn fails when no
    /// worktree can be made. From your turn only, never with
    /// `filesystem_root`; a reused child keeps the folder it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<Isolation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SpawnRequest {
    /// The child's self-contained goal, its opening user message; name every
    /// required resource selector literally (the child cannot infer them).
    pub task: MessageInput,
    /// Directory agent profile id (`directory::agents::*`) supplying the
    /// child's prompt, skills, model, and display; refused with
    /// `options.system_prompt`. Omitted, an in-turn spawn continues the
    /// parent turn's profile (name `options.system_prompt` for a child that
    /// needs a different identity).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Display-only name/icon/color for the child session; never affects ids,
    /// policy, or routing. Give one: without it the child is named by the
    /// start of its task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<SubagentDisplay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Session id to spawn into, created if absent; an in-turn spawn may reuse
    /// an existing id only for a child the caller spawned, never the caller's own session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Parent for the console tree when there is no live parent turn: the
    /// child's end notifies it with the child's final reply (see `report`); grants
    /// no policy inheritance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// The harness that runs the child, an id of `harness::harnesses::list`;
    /// omit (or `iii`) for an iii sub-agent. `claude-code` runs it in Claude
    /// Code: name a `model` from `harness::harnesses::models {"harness":
    /// "claude-code"}` (omit it for Claude Code's default). Such a child takes
    /// only `task`, `display`, `model`, `provider`, `session_id` (a child you
    /// started there) and `options.thinking_level` / `options.filesystem_root`
    /// (a folder inside yours, on its first spawn) / `options.isolation`; where
    /// the approval gate runs, the person approves each such spawn, and the
    /// task cannot start with `!`, `/`, `&` or `#`. It works in your folder (or
    /// its own worktree) with its own tools, its permission questions go to
    /// the person, never to you, and its end notifies you like any child's. From
    /// your turn only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<SpawnOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SpawnResponse {
    pub child_session_id: String,
    pub child_turn_id: String,
    /// The named session already existed and was reused — its prior transcript
    /// and parent linkage were retained (only possible with an explicit
    /// `session_id`).
    #[serde(default)]
    pub reused: bool,
    /// What the child's end tells `parent_session_id`: `all` notifies it once
    /// with the final reply; `capacity` means no report, as that session
    /// already holds 64 observers; `off` means no report, as no parent was
    /// named or it cannot take a notification (an iii session that never ran a turn, or
    /// whose last turn was stopped), or the task joined a running turn that
    /// reports to another parent.
    pub report: String,
    /// The child's own git worktree, when it has one (`options.isolation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<SpawnWorktree>,
}

/// Direct-call entry (a consumer starting a linked child). Dispatched from a
/// turn, the dispatch layer handles linkage + guards; here we start a child
/// and return its ids. Parent linkage is injected by the dispatcher, never
/// trusted from model arguments — a direct call has no parent turn, and its
/// `parent_session_id` only nests the child and takes its report.
pub async fn handle(deps: &Deps, req: SpawnRequest) -> Result<SpawnResponse, HarnessError> {
    let ids = crate::subagent::spawn_child(deps, &req, None).await?;
    Ok(SpawnResponse {
        child_session_id: ids.session_id,
        child_turn_id: ids.turn_id,
        reused: ids.reused,
        report: ids.report.as_str().into(),
        worktree: ids.worktree,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn spawn_skills_option_is_ids_only_on_the_wire() {
        let value = serde_json::to_value(SpawnOptions {
            skills: Some(vec!["review".into()]),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(value["skills"], json!(["review"]));
    }

    #[test]
    fn orchestrator_round_trips_unset_and_both_values() {
        let unset: SpawnOptions = serde_json::from_value(json!({})).unwrap();
        assert_eq!(unset.orchestrator, None);
        assert!(
            !serde_json::to_value(&unset)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("orchestrator")
        );
        for value in [true, false] {
            let opts: SpawnOptions =
                serde_json::from_value(json!({ "orchestrator": value })).unwrap();
            assert_eq!(opts.orchestrator, Some(value));
        }
    }

    #[test]
    fn display_tokens_are_closed_on_the_wire() {
        let request: SpawnRequest = serde_json::from_value(json!({
            "task": "build the interface",
            "display": { "name": "Frontend", "icon": "code", "color": "blue" }
        }))
        .unwrap();
        let display = request.display.unwrap();
        assert_eq!(display.name, "Frontend");
        assert_eq!(display.icon, Some(SubagentIcon::Code));
        assert_eq!(display.color, Some(SubagentColor::Blue));

        // Icon is display-only too: an unknown token is dropped, the spawn
        // and the name survive.
        for icon in [json!("book"), json!("<svg>"), Value::Null] {
            let request: SpawnRequest = serde_json::from_value(json!({
                "task": "x",
                "display": { "name": "Writer", "icon": icon }
            }))
            .unwrap();
            let display = request.display.unwrap();
            assert_eq!(display.name, "Writer");
            assert_eq!(display.icon, None);
        }
        // Colour is display-only: an unknown token degrades to `neutral`
        // rather than rejecting the spawn.
        let off_palette: SpawnRequest = serde_json::from_value(json!({
            "task": "x",
            "display": { "name": "Fallback", "color": "orange" }
        }))
        .unwrap();
        assert_eq!(
            off_palette.display.unwrap().color,
            Some(SubagentColor::Neutral)
        );
        let hex: SpawnRequest = serde_json::from_value(json!({
            "task": "x",
            "display": { "name": "Fallback", "color": "#ff00ff" }
        }))
        .unwrap();
        assert_eq!(hex.display.unwrap().color, Some(SubagentColor::Neutral));
    }
}
