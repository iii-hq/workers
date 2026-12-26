//! A session as an `agent.session` activity record (ARCHITECTURE §1.1, §3.5).
//!
//! Pure: everything a record needs is in [`Facts`] (what session-manager and
//! the turn say) and [`Waiting`] (what waits on a person), so the mapping is
//! tested without an engine. What goes in a record is limited by construction
//! (§1.6): the session's title is its name, and nothing else of the
//! conversation (no prompt, message, path, argument or error text) is read.
//! Until it has a title, its name is the start of what was asked
//! ([`start_of`]).

use std::collections::BTreeMap;

use iii_activity::{ActivityRecord, DesiredState, Health, KindManifest, ObservedState, Usage};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::context::{self, KIND, PROVIDER};

/// Label of the kind: the only name that may leave the machine.
pub const LABEL: &str = "Agent session";
/// Label of a session another session started.
pub const SUBAGENT_LABEL: &str = "Subagent";
/// Attributes a record may carry (§3.2, C3).
pub const ATTRIBUTES: [&str; 5] = [
    "harness",
    "workspace_key",
    "workspace_ancestors",
    "admission",
    "lease_id",
];
/// Capabilities the kind can have.
pub const CAPABILITIES: [&str; 3] = ["stop", "inspect", "message"];
/// The longest name a record carries.
const NAME_MAX: usize = 80;
/// The nearest ancestor folders `workspace_ancestors` lists (C3).
const ANCESTORS_MAX: usize = 16;

pub fn kind_manifest() -> KindManifest {
    KindManifest::new(KIND, LABEL)
        .capabilities(CAPABILITIES)
        .attributes(ATTRIBUTES)
        .start_input(super::start::start_input())
}

/// What a session's record is built from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub title: String,
    /// The start of what was asked ([`start_of`]), read while there is no title. `None` until
    /// something was asked.
    pub asked: Option<String>,
    /// The harness that runs the session, as stored (`iii` when absent).
    pub harness: Option<String>,
    /// `working`, `done`, `error` or `idle`.
    pub status: String,
    pub status_reason: Option<String>,
    /// Up to when the status is known, on session-manager's clock: a change it
    /// made before is older than what is here.
    pub status_at: i64,
    pub metadata: Map<String, Value>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Cumulative usage of the session, when it was measured.
    pub usage: Option<Usage>,
    pub workspace: Workspace,
}

/// The two attributes C3 puts on a root session so the control plane can flag
/// two agents working in the same folder without ever storing a path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Workspace {
    /// First 16 hex characters of the SHA-256 of the canonical folder.
    pub key: Option<String>,
    /// Keys of the ancestor folders, nearest first, at most 16.
    pub ancestors: Vec<String>,
}

impl Workspace {
    /// The folder a session works in, canonicalized when it exists.
    pub async fn of(metadata: &Map<String, Value>) -> Self {
        let Some(root) = metadata
            .get(crate::types::turn::FS_SCOPE_KEY)
            .and_then(|scope| scope.get(crate::types::turn::FS_SCOPE_ROOT_KEY))
            .and_then(Value::as_str)
            .filter(|root| !root.is_empty())
        else {
            return Self::default();
        };
        let path = tokio::fs::canonicalize(root)
            .await
            .unwrap_or_else(|_| std::path::PathBuf::from(root));
        Self::from_path(&path)
    }

    pub fn from_path(path: &std::path::Path) -> Self {
        Self {
            key: Some(folder_key(path)),
            // `/` is nobody's work folder: it would be every folder's ancestor.
            ancestors: path
                .ancestors()
                .skip(1)
                .filter(|ancestor| ancestor.parent().is_some())
                .take(ANCESTORS_MAX)
                .map(folder_key)
                .collect(),
        }
    }
}

/// First 16 hex characters of the SHA-256 of `path`.
pub fn folder_key(path: &std::path::Path) -> String {
    let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
    digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What waits on the session's person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Waiting {
    /// A held call waits for approval.
    pub approval: bool,
    /// Some other card (a question, permission, trust, terminal) waits.
    pub other: bool,
    /// A live observer will notify the session (`harness::observers::waiting`):
    /// its turn ended waiting on an event it asked for, such as its job's end.
    pub wake: bool,
}

impl Waiting {
    pub fn any(self) -> bool {
        self.approval || self.other
    }
}

/// The observed state of a session and the short code that says why
/// (§3.5): `running` with a turn, `waiting` with a question or an approval
/// open, or after a turn that ended observing (`awaiting_event`: what it
/// started is still its own), `completed` when idle after a turn, `failed`
/// when the last turn failed, `stopped` when it was cancelled.
pub fn observed(
    status: &str,
    reason: Option<&str>,
    waiting: Waiting,
) -> (ObservedState, Option<&'static str>) {
    let awaiting = if waiting.approval {
        Some("awaiting_approval")
    } else {
        Some("awaiting_answer")
    };
    match (status, reason) {
        ("working", Some("stopping")) => (ObservedState::Stopping, Some("stopping")),
        ("working", _) if waiting.any() => (ObservedState::Waiting, awaiting),
        ("working", _) => (ObservedState::Running, None),
        ("error", _) => (ObservedState::Failed, Some("turn_failed")),
        ("done", Some("stopped")) => (ObservedState::Stopped, Some("stopped")),
        ("done", Some(r)) if r == crate::session_status::AWAITING_ANSWER_REASON => {
            (ObservedState::Waiting, Some("awaiting_answer"))
        }
        (_, _) if waiting.any() => (ObservedState::Waiting, awaiting),
        (_, _) if waiting.wake => (ObservedState::Waiting, Some("awaiting_event")),
        ("done", _) => (ObservedState::Completed, None),
        _ => (ObservedState::Completed, Some("idle")),
    }
}

/// The longest start of what was asked, in characters.
const START_CHARS: usize = 60;

/// The start of what was asked: its first line with words, cut between two of them. The context
/// block a client puts on top (`<iii-context …>`) was not asked. Empty when there are no words.
pub fn start_of(text: &str) -> String {
    let text = text.trim_start();
    let asked = match text.starts_with("<iii-context") {
        true => text
            .split_once("</iii-context>")
            .map_or("", |(_, rest)| rest),
        false => text,
    };
    let line = asked
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let Some((end, _)) = line.char_indices().nth(START_CHARS) else {
        return line;
    };
    let cut = &line[..end];
    // A single word longer than half of it is cut inside.
    let cut = match cut.rsplit_once(' ') {
        Some((words, _)) if words.chars().count() > START_CHARS / 2 => words,
        _ => cut,
    };
    let cut = cut.trim_end_matches(|c: char| c.is_whitespace() || ",.;:".contains(c));
    format!("{cut}…")
}

impl Facts {
    pub fn untitled(&self) -> bool {
        self.title.trim().is_empty()
    }

    /// What the session is called: its title wins as soon as it has one.
    fn name(&self) -> String {
        match &self.asked {
            Some(asked) if self.untitled() => display_name(asked),
            _ => display_name(&self.title),
        }
    }
}

/// The session's title as a name: one line, trimmed, at most [`NAME_MAX`]
/// characters; "Agent session" when it has none.
pub fn display_name(title: &str) -> String {
    let line = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return LABEL.to_owned();
    }
    if line.chars().count() <= NAME_MAX {
        return line;
    }
    let cut: String = line.chars().take(NAME_MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The record of a session. `revision` and `instance_id` are the runtime's.
pub fn build_record(session_id: &str, facts: &Facts, waiting: Waiting) -> ActivityRecord {
    let namespace = crate::clients::engine::own_namespace();
    let mut record = ActivityRecord::new(&namespace, PROVIDER, KIND, session_id, facts.name());
    let creator = context::stored(&facts.metadata);
    let lineage = context::lineage(session_id, &creator);
    // An activity id is `<namespace>:<provider>:<kind>:<external id>`.
    let under_a_session = lineage
        .parent_id
        .as_deref()
        .is_some_and(|parent| parent.split(':').nth(2) == Some(KIND));
    record.label = if under_a_session {
        SUBAGENT_LABEL
    } else {
        LABEL
    }
    .to_owned();
    record.parent_id = lineage.parent_id;
    record.root_id = Some(lineage.root_id);
    record.context = iii_activity::RecordContext {
        session_id: Some(session_id.to_owned()),
        turn_id: None,
        project_id: context::project_id(&facts.metadata),
        workflow_run_id: creator.workflow_run_id,
        workflow_node_id: creator.workflow_node_id,
        started_from: creator.started_from,
        started_from_ref: creator.started_from_ref,
    };

    let (state, reason) = observed(&facts.status, facts.status_reason.as_deref(), waiting);
    record.observed_state = state;
    record.reason = reason.map(str::to_owned);
    record.desired_state = match state {
        ObservedState::Stopping | ObservedState::Stopped => DesiredState::Stopped,
        _ => DesiredState::Running,
    };
    record.health = match state {
        ObservedState::Failed => Health::Unhealthy,
        _ => Health::Healthy,
    };
    record.capabilities = if state.is_terminal() {
        vec!["inspect".to_owned()]
    } else {
        vec!["stop".to_owned(), "inspect".to_owned()]
    };
    // A root session takes a message until it is stopped; a sub-agent is led
    // by its parent (D56).
    if !under_a_session && !matches!(state, ObservedState::Stopping | ObservedState::Stopped) {
        record.capabilities.push("message".to_owned());
    }
    record.usage = facts.usage.clone();

    let mut attributes: BTreeMap<String, Value> = BTreeMap::new();
    attributes.insert(
        "harness".into(),
        Value::String(
            facts
                .harness
                .clone()
                .filter(|harness| !harness.is_empty())
                .unwrap_or_else(|| crate::functions::harnesses::III.to_owned()),
        ),
    );
    // C3: only a root session of the harness carries the folder keys. A side
    // chat is there to talk while its conversation works in that folder: the
    // two do not get in each other's way, and a commit is the conversation's.
    let is_root = !facts.metadata.contains_key("parent_session_id")
        && crate::side_chat::side_chat_parent(&facts.metadata).is_none();
    if is_root && let Some(key) = &facts.workspace.key {
        attributes.insert("workspace_key".into(), Value::String(key.clone()));
        attributes.insert(
            "workspace_ancestors".into(),
            Value::String(facts.workspace.ancestors.join(",")),
        );
    }
    // C5: what the control plane said when the sub-agent started.
    if let Some(admission) = facts.metadata.get(super::admission::METADATA_KEY) {
        if let Some(decision) = admission.get("decision").and_then(Value::as_str) {
            attributes.insert("admission".into(), Value::String(decision.to_owned()));
        }
        if let Some(lease) = super::admission::lease_of(&facts.metadata) {
            attributes.insert("lease_id".into(), Value::String(lease));
        }
    }
    record.attributes = attributes;

    record.created_at = facts.created_at;
    record.started_at = Some(facts.created_at);
    record.last_seen_at = facts.updated_at.max(facts.created_at);
    record.finished_at = state.is_terminal().then_some(record.last_seen_at);
    record
}

/// Whether two records say the same thing: everything but what the runtime
/// stamps (`revision`, `instance_id`).
pub fn same_record(a: &ActivityRecord, b: &ActivityRecord) -> bool {
    let strip = |record: &ActivityRecord| ActivityRecord {
        revision: 0,
        instance_id: String::new(),
        ..record.clone()
    };
    strip(a) == strip(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn facts(status: &str, reason: Option<&str>) -> Facts {
        Facts {
            title: "Fix the flaky build".into(),
            status: status.into(),
            status_reason: reason.map(str::to_owned),
            created_at: 1_000,
            updated_at: 2_000,
            ..Facts::default()
        }
    }

    fn state(status: &str, reason: Option<&str>, waiting: Waiting) -> ObservedState {
        observed(status, reason, waiting).0
    }

    /// D-78: new work read "Agent session" until its first turn ended.
    #[test]
    fn until_it_has_a_title_a_session_is_called_by_the_start_of_what_was_asked() {
        for (asked, name) in [
            (
                "\n  Read the   README\nand say what it is",
                "Read the README",
            ),
            (
                "Read the README of this project and say, in three short topics, what it does",
                "Read the README of this project and say, in three short…",
            ),
            (
                "Leia o README.md deste projeto e diga, em três tópicos curtos, o que falta",
                "Leia o README.md deste projeto e diga, em três tópicos…",
            ),
            (
                "<iii-context scope=\"project\" project=\"p1\">\nRead it with x.\n</iii-context>\n\nFix the build",
                "Fix the build",
            ),
            (" \n\t", ""),
        ] {
            assert_eq!(start_of(asked), name);
        }
        // Characters, not bytes: an accent or an emoji is never cut in two.
        for one in ["x", "é", "🚢"] {
            assert_eq!(start_of(&one.repeat(80)), format!("{}…", one.repeat(60)));
            assert_eq!(start_of(&one.repeat(60)), one.repeat(60));
        }

        let name = |title: &str, asked: Option<&str>| {
            let facts = Facts {
                title: title.into(),
                asked: asked.map(str::to_owned),
                ..facts("working", None)
            };
            build_record("s_1", &facts, Waiting::default()).name
        };
        assert_eq!(name("", Some("Read the README")), "Read the README");
        assert_eq!(name(" ", Some("Read the README")), "Read the README");
        assert_eq!(
            name("README summary", Some("Read the README")),
            "README summary"
        );
        assert_eq!(name("", None), LABEL, "nothing was asked yet");
        assert_eq!(name("", Some("")), LABEL, "an image and no words");
    }

    #[test]
    fn a_turn_in_flight_is_running_and_a_waiting_one_waits() {
        let none = Waiting::default();
        assert_eq!(
            state("working", Some("waiting for model"), none),
            ObservedState::Running
        );
        assert_eq!(state("working", None, none), ObservedState::Running);
        let asked = Waiting {
            other: true,
            ..none
        };
        assert_eq!(state("working", None, asked), ObservedState::Waiting);
        let held = Waiting {
            approval: true,
            ..none
        };
        assert_eq!(
            observed("working", None, held),
            (ObservedState::Waiting, Some("awaiting_approval"))
        );
        assert_eq!(
            observed("working", Some("stopping"), held),
            (ObservedState::Stopping, Some("stopping"))
        );
    }

    #[test]
    fn a_finished_turn_is_completed_failed_stopped_or_waiting_on_an_answer() {
        let none = Waiting::default();
        assert_eq!(state("done", None, none), ObservedState::Completed);
        assert_eq!(state("idle", None, none), ObservedState::Completed);
        assert_eq!(observed("idle", None, none).1, Some("idle"));
        assert_eq!(
            observed("error", Some("some provider failure text"), none),
            (ObservedState::Failed, Some("turn_failed"))
        );
        assert_eq!(
            observed("done", Some("stopped"), none),
            (ObservedState::Stopped, Some("stopped"))
        );
        assert_eq!(
            observed(
                "done",
                Some(crate::session_status::AWAITING_ANSWER_REASON),
                none
            ),
            (ObservedState::Waiting, Some("awaiting_answer"))
        );
        let asked = Waiting {
            other: true,
            ..none
        };
        assert_eq!(state("done", None, asked), ObservedState::Waiting);
        assert_eq!(state("error", None, asked), ObservedState::Failed);
    }

    #[test]
    fn a_finished_turn_that_armed_a_wake_waits_on_its_event() {
        let none = Waiting::default();
        let wake = Waiting { wake: true, ..none };
        // The agent ended its turn waiting on what it started (its job's end):
        // it is not done with it, so the session waits instead of completing.
        assert_eq!(
            observed("done", None, wake),
            (ObservedState::Waiting, Some("awaiting_event"))
        );
        assert_eq!(
            observed("idle", None, wake),
            (ObservedState::Waiting, Some("awaiting_event"))
        );
        // A turn in flight runs; a stop, a failure, or the person outranks the wake.
        assert_eq!(state("working", None, wake), ObservedState::Running);
        assert_eq!(state("done", Some("stopped"), wake), ObservedState::Stopped);
        assert_eq!(state("error", None, wake), ObservedState::Failed);
        let held = Waiting {
            approval: true,
            ..wake
        };
        assert_eq!(observed("done", None, held).1, Some("awaiting_approval"));
    }

    #[test]
    fn the_name_is_the_title_on_one_line_and_never_empty() {
        assert_eq!(display_name("  Fix   the\nbuild "), "Fix the build");
        assert_eq!(display_name(""), "Agent session");
        let long = "x".repeat(200);
        let name = display_name(&long);
        assert_eq!(name.chars().count(), 80);
        assert!(name.ends_with('…'));
    }

    /// Prevents: what the agent says of its work leaving with the name that Claude Code or Codex gives a
    /// conversation. The name is the title, which goes only sealed; the summary stays in the session.
    #[test]
    fn the_name_the_agent_gave_is_the_name_and_its_summary_stays() {
        let mut facts = facts("working", None);
        facts.title = "Retry delays".into();
        facts.metadata = json!({
            "title_by": "agent", "agent_title": "Retry delays",
            "description_by": "agent", "agent_description": "SECRET SUMMARY",
        })
        .as_object()
        .cloned()
        .unwrap();
        let record = build_record("s_1", &facts, Waiting::default());
        assert_eq!(record.name, "Retry delays");
        let json = serde_json::to_string(&record).unwrap();
        assert!(!json.contains("SECRET SUMMARY"), "{json}");
        assert_eq!(json.matches("Retry delays").count(), 1, "{json}");
    }

    #[test]
    fn a_session_another_session_started_is_a_subagent() {
        let mut child = facts("working", None);
        child.metadata = json!({ "activity_context": {
            "activity_id": "maquina-a:harness:agent.session:s_lead",
            "root_activity_id": "maquina-a:harness:agent.session:s_lead",
        } })
        .as_object()
        .cloned()
        .unwrap();
        assert_eq!(
            build_record("s_child", &child, Waiting::default()).label,
            "Subagent"
        );
        let root = facts("working", None);
        assert_eq!(
            build_record("s_lead", &root, Waiting::default()).label,
            "Agent session"
        );
    }

    #[test]
    fn a_record_carries_state_capabilities_and_ids_but_no_prompt() {
        let mut facts = facts("working", None);
        facts.metadata = json!({
            "project_id": "prj_1",
            "agent_profile": { "prompt": "SECRET PROMPT" },
            "activity_context": {
                "activity_id": "default:workflow:workflow.node:r_1:build",
                "root_activity_id": "default:harness:agent.session:s_0",
                "workflow_run_id": "r_1",
                "workflow_node_id": "build",
            },
        })
        .as_object()
        .cloned()
        .unwrap();
        facts.usage = Some(Usage {
            input_tokens: 120,
            output_tokens: 30,
            cost_usd: Some(0.0042),
        });
        let record = build_record("s_1", &facts, Waiting::default());
        assert_eq!(record.id, "default:harness:agent.session:s_1");
        assert_eq!(record.provider, "harness");
        assert_eq!(record.kind, "agent.session");
        assert_eq!(record.external_id, "s_1");
        assert_eq!(record.label, "Agent session");
        assert_eq!(record.name, "Fix the flaky build");
        assert_eq!(record.observed_state, ObservedState::Running);
        assert_eq!(record.capabilities, vec!["stop", "inspect", "message"]);
        assert_eq!(
            record.parent_id.as_deref(),
            Some("default:workflow:workflow.node:r_1:build")
        );
        assert_eq!(
            record.root_id.as_deref(),
            Some("default:harness:agent.session:s_0")
        );
        assert_eq!(record.context.project_id.as_deref(), Some("prj_1"));
        assert_eq!(record.context.workflow_node_id.as_deref(), Some("build"));
        assert_eq!(record.usage.as_ref().unwrap().input_tokens, 120);
        let json = serde_json::to_string(&record).unwrap();
        assert!(!json.contains("SECRET PROMPT"), "{json}");
        for key in record.attributes.keys() {
            assert!(
                ATTRIBUTES.contains(&key.as_str()),
                "undeclared attribute {key}"
            );
        }
    }

    #[test]
    fn a_session_without_a_creator_is_its_own_root_and_a_finished_one_has_no_stop() {
        let record = build_record("s_1", &facts("done", None), Waiting::default());
        assert_eq!(record.parent_id, None);
        assert_eq!(
            record.root_id.as_deref(),
            Some("default:harness:agent.session:s_1")
        );
        assert_eq!(record.observed_state, ObservedState::Completed);
        assert_eq!(record.capabilities, vec!["inspect", "message"]);
        assert_eq!(record.finished_at, Some(2_000));
        let failed = build_record(
            "s_1",
            &facts("error", Some("boom with secrets")),
            Waiting::default(),
        );
        assert_eq!(failed.health, Health::Unhealthy);
        assert_eq!(failed.reason.as_deref(), Some("turn_failed"));
        assert!(!serde_json::to_string(&failed).unwrap().contains("boom"));
    }

    #[test]
    fn a_stopped_session_wants_to_be_stopped() {
        let record = build_record("s_1", &facts("done", Some("stopped")), Waiting::default());
        assert_eq!(record.observed_state, ObservedState::Stopped);
        assert_eq!(record.desired_state, DesiredState::Stopped);
        assert!(!record.capabilities.contains(&"message".to_owned()));
    }

    #[test]
    fn only_a_root_session_takes_a_message() {
        let mut child = facts("working", None);
        child.metadata = json!({ "activity_context": {
            "activity_id": "default:harness:agent.session:s_lead",
        } })
        .as_object()
        .cloned()
        .unwrap();
        let record = build_record("s_child", &child, Waiting::default());
        assert_eq!(record.capabilities, vec!["stop", "inspect"]);
        let root = build_record("s_lead", &facts("working", None), Waiting::default());
        assert!(root.capabilities.contains(&"message".to_owned()));
        let stopping = build_record(
            "s_lead",
            &facts("working", Some("stopping")),
            Waiting::default(),
        );
        assert!(!stopping.capabilities.contains(&"message".to_owned()));
    }

    #[test]
    fn a_record_publishes_where_the_session_came_from() {
        let mut slack = facts("working", None);
        slack.metadata = json!({ "activity_context": {
            "started_from": "slack",
            "started_from_ref": "9f86d081884c7d65",
        } })
        .as_object()
        .cloned()
        .unwrap();
        let record = build_record("s_1", &slack, Waiting::default());
        assert_eq!(record.context.started_from.as_deref(), Some("slack"));
        assert_eq!(
            record.context.started_from_ref.as_deref(),
            Some("9f86d081884c7d65")
        );
        // The origin alone makes no parent: the session is its own root.
        assert_eq!(record.parent_id, None);
        assert_eq!(record.label, "Agent session");
        let plain = build_record("s_2", &facts("working", None), Waiting::default());
        assert_eq!(plain.context.started_from, None);
    }

    #[test]
    fn the_folder_keys_are_hashes_of_the_folder_and_its_ancestors_never_paths() {
        let workspace = Workspace::from_path(std::path::Path::new("/home/a/work/app"));
        let key = workspace.key.clone().unwrap();
        assert_eq!(key.len(), 16);
        assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(key, folder_key(std::path::Path::new("/home/a/work/app")));
        assert_eq!(
            workspace.ancestors,
            vec![
                folder_key(std::path::Path::new("/home/a/work")),
                folder_key(std::path::Path::new("/home/a")),
                folder_key(std::path::Path::new("/home")),
            ],
            "nearest first, without `/`"
        );
        // A session in a child folder lists the parent's key: that is the match.
        let child = Workspace::from_path(std::path::Path::new("/home/a/work/app/crates/x"));
        assert!(child.ancestors.contains(&key));
    }

    #[test]
    fn only_a_root_session_carries_the_folder_attributes_and_none_carries_a_path() {
        let mut root = facts("working", None);
        root.workspace = Workspace::from_path(std::path::Path::new("/home/a/work/app"));
        root.metadata = json!({ "fs_scope": { "root": "/home/a/work/app" } })
            .as_object()
            .cloned()
            .unwrap();
        let record = build_record("s_1", &root, Waiting::default());
        assert!(record.attributes.contains_key("workspace_key"));
        assert!(record.attributes.contains_key("workspace_ancestors"));
        assert!(!serde_json::to_string(&record).unwrap().contains("/home/a"));

        let mut child = root.clone();
        child
            .metadata
            .insert("parent_session_id".into(), json!("s_0"));
        let record = build_record("s_2", &child, Waiting::default());
        assert!(!record.attributes.contains_key("workspace_key"));
        assert_eq!(record.attributes["harness"], "iii");
    }

    #[test]
    fn two_records_differ_only_by_what_they_say() {
        let a = build_record("s_1", &facts("working", None), Waiting::default());
        let mut b = a.clone();
        b.revision = 9;
        b.instance_id = "x".into();
        assert!(same_record(&a, &b));
        b.observed_state = ObservedState::Completed;
        assert!(!same_record(&a, &b));
    }
}
