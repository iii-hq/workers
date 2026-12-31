//! `harness::hooks::list`: iii's hook points and who observes each, read
//! from the one table that defines them ([`HookPoint`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::hooks::{HookAnswer, HookBinding, HookPoint};

pub const ID: &str = "harness::hooks::list";
pub const DESC: &str = "Internal control-plane: iii's hook points in the order a turn reaches them, \
     { hooks: [{ point, function_id, answers: [\"deny\" | \"hold\" | \"mutate\"], on_error, observers: \
     [{ target, priority, on_error, static_prompt?, functions?, sessions? }] }] }. `answers` is what an observer may \
     answer besides `continue`; a point without any is watched only. `on_error` is what a failing \
     observer means unless its args say otherwise. `observers` are the ones active now, in the order \
     they run; one with `static_prompt` only adds its `inject_prompt` to the prompt, and its target is \
     never called. What a point's target is called with is its function's request_format \
     (engine::functions::info). `events` [{ moment, function_id, about, available }] are what iii and \
     its other workers announce once it has happened: a worker observes them the same way, to watch \
     only; an agent cannot observe the harness's own. \
     `available` is false when no worker here announces it.";

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct HooksListRequest {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HooksListResponse {
    pub hooks: Vec<HookRow>,
    /// Moments that are no hook points: they are announced once they have
    /// happened, some by other workers. Watched only.
    pub events: Vec<EventRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventRow {
    /// What happened (`settings_changed`).
    pub moment: String,
    /// The function to observe (`configuration::on-updated`).
    pub function_id: String,
    pub about: String,
    /// False when no connected worker has the function.
    pub available: bool,
}

/// One row per moment somebody would look for among the hooks. What an event
/// carries is its own function's contract, so it is not repeated here.
const EVENTS: [(&str, &str, &str); 20] = [
    (
        "turn_started",
        "harness::on-turn-started",
        "A turn of a conversation started.",
    ),
    (
        "turn_ended",
        "harness::on-turn-completed",
        "A turn ended: completed, failed or stopped, as its status says.",
    ),
    (
        "compacted",
        "harness::on-compaction",
        "Summarising a conversation's older messages started or ended: see `phase`, and `status` for how.",
    ),
    (
        "session_ended",
        "session::on-deleted",
        "A conversation was deleted. iii ends none by itself.",
    ),
    (
        "session_changed",
        "session::on-meta-updated",
        "A conversation's title, folder or other metadata changed.",
    ),
    (
        "asked",
        "harness::on-ask",
        "An agent asks the person something, in iii or in another harness.",
    ),
    (
        "approval_requested",
        "approval::on-pending-created",
        "A call waits for the person.",
    ),
    (
        "approval_settled",
        "approval::on-pending-resolved",
        "It was allowed or denied, or its turn ended.",
    ),
    (
        "needs_you",
        "harness::on-needs-you",
        "A conversation needs the person, or no longer does: what a notification is about.",
    ),
    (
        "notice",
        "harness::notices::on-changed",
        "The harness tells the person about a conversation, or takes that back.",
    ),
    (
        "notification_sent",
        "notifications::on-changed",
        "A notification an agent, a schedule or a worker sent was shown, changed or taken back.",
    ),
    (
        "settings_changed",
        "configuration::on-updated",
        "A worker's settings changed.",
    ),
    (
        "projects_changed",
        "harness::projects::on-changed",
        "A project was made, changed or deleted.",
    ),
    (
        "skills_changed",
        "directory::skills::on-change",
        "The skills changed.",
    ),
    (
        "agents_changed",
        "directory::agents::on-change",
        "The agent profiles changed.",
    ),
    (
        "system_prompts_changed",
        "directory::system-prompts::on-change",
        "The system prompts changed.",
    ),
    (
        "file_changed",
        "shell::on-changed",
        "Files in a folder changed, whoever wrote them. The observer's args name the folder: `path`.",
    ),
    (
        "worktree_changed",
        "shell::on-worktree-changed",
        "A git worktree of a repository was made, moved or removed, by whatever way. The observer's args name the repository: `path`.",
    ),
    (
        "worktree_created",
        "worktree::on-created",
        "The worktree worker made a worktree.",
    ),
    (
        "worktree_removed",
        "worktree::on-removed",
        "The worktree worker removed one.",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HookRow {
    /// The `point` of the hook input (`pre_turn`).
    pub point: String,
    /// The function to observe (`harness::hook::on-pre-turn`).
    pub function_id: String,
    /// What an observer may answer besides `continue`; empty when the point
    /// is watched only.
    pub answers: Vec<HookAnswer>,
    /// What a failing observer means unless its args say otherwise.
    pub on_error: OnError,
    /// The observers active now, in the order they run.
    pub observers: Vec<HookObserver>,
}

/// What an observer that fails or times out means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    /// It counts as the answer `deny`.
    FailClosed,
    /// The observer is skipped.
    FailOpen,
}

impl OnError {
    fn of(fail_closed: bool) -> Self {
        if fail_closed {
            OnError::FailClosed
        } else {
            OnError::FailOpen
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HookObserver {
    /// The function the observer calls.
    pub target: String,
    pub priority: i64,
    pub on_error: OnError,
    /// It only adds its `inject_prompt` to the system prompt (on-pre-generate):
    /// `target` is never called, so it cannot fail either.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub static_prompt: bool,
    /// The called functions it is limited to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<Vec<String>>,
    /// The sessions it is limited to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<String>>,
}

pub async fn handle(
    deps: &Deps,
    _req: HooksListRequest,
) -> Result<HooksListResponse, HarnessError> {
    let registry = deps.functions().await;
    let events = EVENTS.iter().map(|(moment, function_id, about)| EventRow {
        moment: moment.to_string(),
        function_id: function_id.to_string(),
        about: about.to_string(),
        available: !crate::discovery::known_absent(&registry, function_id),
    });
    Ok(HooksListResponse {
        hooks: HookPoint::all()
            .map(|point| row(point, deps.hooks.bindings(point)))
            .collect(),
        events: events.collect(),
    })
}

fn row(point: HookPoint, bindings: Vec<HookBinding>) -> HookRow {
    HookRow {
        point: point.input_name().to_string(),
        function_id: point.function_id().to_string(),
        answers: point.answers().to_vec(),
        on_error: OnError::of(point.default_fail_closed()),
        observers: bindings
            .into_iter()
            .map(|binding| HookObserver {
                target: binding.target,
                priority: binding.priority,
                on_error: OnError::of(binding.fail_closed),
                // Any other point ignores the text and calls the target.
                static_prompt: point == HookPoint::PreGenerate && binding.inject_prompt.is_some(),
                functions: binding.functions,
                sessions: binding.sessions,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn every_point_is_listed_with_what_it_can_answer() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let hooks = handle(&deps, HooksListRequest {}).await.unwrap().hooks;
        let listed: Vec<&str> = hooks.iter().map(|hook| hook.function_id.as_str()).collect();
        let defined: Vec<&str> = HookPoint::all().map(HookPoint::function_id).collect();
        assert_eq!(listed, defined);
        let watched = hooks.iter().find(|hook| hook.point == "post_generate");
        assert_eq!(
            serde_json::to_value(watched).unwrap(),
            json!({
                "point": "post_generate",
                "function_id": "harness::hook::on-post-generate",
                "answers": [],
                "on_error": "fail_open",
                "observers": [],
            })
        );
    }

    #[tokio::test]
    async fn events_of_other_workers_are_listed_with_whether_they_are_there() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let events = async || {
            let listed = handle(&deps, HooksListRequest {}).await.unwrap().events;
            let there = listed.iter().filter(|event| event.available);
            let there: Vec<String> = there.map(|event| event.function_id.clone()).collect();
            (listed, there)
        };
        // Nothing read from the engine yet: nothing is known to be missing.
        let (listed, there) = events().await;
        assert_eq!(there.len(), listed.len());
        let hooks: Vec<&str> = HookPoint::all().map(HookPoint::function_id).collect();
        for (at, event) in listed.iter().enumerate() {
            let id = event.function_id.as_str();
            assert!(!hooks.contains(&id), "{id} is a hook point");
            let twice = |other: &EventRow| other.function_id == id || other.moment == event.moment;
            assert!(!listed[at + 1..].iter().any(twice), "{id} twice");
        }

        let mut registry = crate::discovery::snapshot_of(vec![]);
        registry.generation = 1;
        // Event functions are private, so they are no callable ones.
        registry.internal_ids.insert("shell::on-changed".into());
        *deps.functions.write().await = std::sync::Arc::new(registry);
        assert_eq!(events().await.1, ["shell::on-changed"]);
    }

    #[test]
    fn a_row_says_who_observes_and_how_a_failure_counts_for_each() {
        let point = HookPoint::PreCall;
        let observers = [
            (
                "gate",
                "approval::gate",
                json!({ "functions": ["shell::*"], "priority": 10 }),
            ),
            (
                "log",
                "audit::log",
                json!({ "on_error": "fail_open", "priority": 20 }),
            ),
        ];
        let bindings = observers
            .iter()
            .map(|(id, target, args)| HookBinding::parse(point, id, target, args).unwrap())
            .collect();
        assert_eq!(
            serde_json::to_value(row(point, bindings)).unwrap(),
            json!({
                "point": "pre_call",
                "function_id": "harness::hook::on-pre-call",
                "answers": ["deny", "hold", "mutate"],
                "on_error": "fail_closed",
                "observers": [
                    { "target": "approval::gate", "priority": 10, "on_error": "fail_closed",
                      "functions": ["shell::*"] },
                    { "target": "audit::log", "priority": 20, "on_error": "fail_open" },
                ],
            })
        );
    }

    /// The chain skips a static text, so its row must not read as a hook that runs.
    #[test]
    fn only_an_observer_that_is_never_called_is_marked_static() {
        let marked = |point: HookPoint, prompt: &str| {
            let args = json!({ "inject_prompt": prompt });
            let binding = HookBinding::parse(point, "o", "fp::guidance", &args).unwrap();
            row(point, vec![binding]).observers[0].static_prompt
        };
        assert!(marked(HookPoint::PreGenerate, "Use fp."));
        assert!(!marked(HookPoint::PreGenerate, ""), "no text: it runs");
        assert!(!marked(HookPoint::PreCall, "Use fp."), "ignored there");
    }
}
