//! The in-path hook chain (harness.md § Chain, hold, and failure semantics).
//!
//! The harness calls a point's hook function with the hook input; the
//! function's deliver hook ([`deliver`]) runs the chain over the observers
//! that matched the call: in priority order, each called through its observer
//! and each seeing the input as mutated by the previous; the first
//! `deny`/`hold` short-circuits, but a `deny` at post_call withholds the
//! result and the chain goes on. Failures (an error, a timeout, a call the
//! engine refuses such as `OVERFLOW` or `OBSERVER_NOT_ACTIVE`) resolve by
//! `on_error` (fail-closed deny, fail-open skip). The merged outcome
//! ([`HookChainOutcome`]) is what the harness gets back. Mutations are
//! recorded into the written entry's `origin` via the returned annotations.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use globset::{Glob, GlobSetBuilder};
use iii_helpers::observability::opentelemetry::{Context, trace::FutureExt as _};
use iii_sdk::{Call, CallRequest, IIIClient, Observer};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::gate::GATE_AWAY;
use super::{APPROVAL_GATE_ID, HookBinding, HookPoint, HookRegistry, ordered};
use crate::clients::router::generation_capture::{AppendSource, CaptureMode, capture_mode};
use crate::clients::session::LoadedEntry;
use crate::deps::Deps;
use crate::filesystem_scope::is_scoped_function;
use crate::types::content::ContentBlock;
use crate::types::turn::{FunctionPolicy, TurnRecord, TurnStatus};

/// Bounds the harness's call of a hook function. Each target call inside the
/// chain has its own `timeout_ms`; this only catches a chain that never
/// answers.
pub(super) const CHAIN_TIMEOUT: Duration = Duration::from_secs(600);

/// Mutations a `continue` hook may return.
#[derive(Default)]
pub(super) struct HookMutations {
    system_prompt: Option<String>,
    pub(super) append_messages: Vec<Value>,
    arguments: Option<Value>,
    content: Option<Vec<ContentBlock>>,
    /// The answer has a `content` that is no list of content blocks.
    content_unreadable: bool,
    details: Option<Value>,
    is_error: Option<bool>,
    /// pre_compact: what the summary keeps.
    instructions: Option<String>,
    /// pre_message_shown: the text to show.
    text: Option<String>,
    /// pre_subagent: text added to the task.
    append_task: Option<String>,
    /// post_call_refused: what the model reads below the refusal.
    note: Option<String>,
    /// post_call: `fs_scope.root`, the session's new working directory.
    fs_scope_root: Option<String>,
    annotations: Map<String, Value>,
}

pub(super) enum HookOutcome {
    Continue(HookMutations),
    Deny(String),
    // A holding hook may mutate as it holds (approval-gate: park the call AND
    // stamp validated context onto it) — its mutations must not be dropped.
    Hold(HookMutations),
}

/// What the chain decided.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChainDecision {
    #[default]
    Continue,
    Deny,
    Hold,
}

/// The merged outcome a hook function returns to the harness.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HookChainOutcome {
    pub decision: ChainDecision,
    /// `deny`: why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// `hold`: the target function of the holding observer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
    /// on-pre-generate: the system prompt, when a hook changed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// on-post-install, on-post-folder-opened: the target was called and did
    /// not fail.
    #[serde(skip)]
    pub(crate) finished: bool,
    /// The harness's own: the hooks of the point ran out of their time together.
    #[serde(skip)]
    pub(crate) timed_out: bool,
    /// on-post-folder-opened, on-post-session-start, on-pre-generate,
    /// on-post-call-batch: messages for the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub append_messages: Vec<Value>,
    /// Capture mode only: the trusted Memory source of each appended message.
    #[serde(skip)]
    pub(crate) append_sources: Vec<Option<AppendSource>>,
    /// on-pre-call: the arguments as the chain left them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Value>,
    /// on-post-call: `{ content, details, is_error }` as the chain left it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// on-post-call: the working directory a scoped target moved the session to.
    #[serde(skip)]
    pub(crate) fs_scope_root: Option<String>,
    /// on-pre-compact: what the summary keeps, when a hook said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// on-pre-message-shown: the text to show, when a hook changed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// on-pre-subagent: what the chain added to the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append_task: Option<String>,
    /// on-post-call-refused: what the model reads below the refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// on-post-turn deny: the corrective prompt, from the validator's
    /// `retry_prompt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub annotations: Map<String, Value>,
}

impl HookChainOutcome {
    fn deny(reason: String) -> Self {
        Self {
            decision: ChainDecision::Deny,
            reason: Some(reason),
            ..Self::default()
        }
    }
}

/// Outcome of the `pre_generate` chain.
pub(crate) enum PreGenerateOutcome {
    Continue {
        system_prompt: Option<String>,
        append_messages: Vec<Value>,
        append_sources: Vec<Option<AppendSource>>,
        annotations: Map<String, Value>,
    },
    Deny(String),
}

/// Outcome of the `pre_call` chain.
#[derive(Debug)]
pub enum PreCallOutcome {
    Continue {
        arguments: Value,
        annotations: Map<String, Value>,
    },
    Deny(String),
    Hold {
        held_by: String,
        /// Arguments as mutated by the chain up to (not including) the holder,
        /// checkpointed so a release executes the mutated call (issue #506).
        arguments: Value,
        annotations: Map<String, Value>,
    },
}

pub enum PostCallOutcome {
    Result {
        result: crate::call::ResultData,
        annotations: Map<String, Value>,
        /// The session's new working directory, when a scoped target moved it.
        fs_scope_root: Option<String>,
    },
    Hold {
        held_by: String,
        annotations: Map<String, Value>,
    },
}

/// The `call` of a `pre_call` input: `description` only when the model gave one.
fn with_description(mut call: Value, description: Option<&str>) -> Value {
    if let Some(description) = description {
        call["description"] = Value::String(description.to_string());
    }
    call
}

impl HookRegistry {
    pub(super) fn envelope(&self, point: HookPoint, record: &TurnRecord, step: u64) -> Value {
        let mut v = serde_json::json!({
            "point": point.input_name(),
            "session_id": record.session_id,
            "turn_id": record.turn_id,
            "step": step,
            "depth": record.depth,
            "own_namespace": crate::clients::engine::own_namespace(),
        });
        // Only the Memory hook reads recall provenance; the query holds the
        // user's text, so the other points never carry it.
        if let Some(context) = record
            .recall_context
            .as_ref()
            .filter(|_| point == HookPoint::PreGenerate)
        {
            v["recall_context"] = context.clone();
        }
        // Memory's header must match what its turn-end does with
        // `harness::on-turn-completed`: the same fields from the same record.
        // A validator of a sub-agent's result selects by them.
        if matches!(
            point,
            HookPoint::PostSessionStart | HookPoint::PreGenerate | HookPoint::PostTurn
        ) {
            crate::events::put_parent(
                &mut v,
                record.parent.as_ref(),
                record.display_parent_session_id.as_deref(),
            );
        }
        if let Some(m) = &record.options.metadata {
            v["metadata"] = m.clone();
        }
        if let Some(agent) = &record.options.agent {
            v["agent_id"] = Value::String(agent.id.clone());
        }
        v
    }

    /// A pre/post_call hook input: the envelope plus the call, with the
    /// namespace it runs in and the one it would run in without `namespace`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn call_hook_input(
        &self,
        point: HookPoint,
        record: &TurnRecord,
        step: u64,
        call_id: &str,
        function_id: &str,
        namespace: &str,
        arguments: &Value,
    ) -> Value {
        let mut input = self.envelope(point, record, step);
        input["call"] = serde_json::json!({
            "id": call_id,
            "function_id": function_id,
            "namespace": namespace,
            "implicit_namespace": crate::clients::engine::resolve_namespace(function_id, None),
            "arguments": arguments,
        });
        input
    }

    /// What static `inject_prompt` observers are selected against for a
    /// turn's step: its pre_generate hook input, whose `generate` carries
    /// what is known before assembly (`model`, `provider`, `expose`) and not
    /// the assembled prompt, messages or tools those observers feed.
    pub fn static_injection_input(&self, record: &TurnRecord, step: u64) -> Value {
        let mut input = self.envelope(HookPoint::PreGenerate, record, step);
        input["generate"] = serde_json::json!({
            "model": record.options.model,
            "provider": record.options.provider.clone().unwrap_or_default(),
            "expose": record
                .options
                .functions
                .as_ref()
                .map(|functions| functions.expose)
                .unwrap_or_default(),
        });
        input
    }

    /// Run `point`'s chain for `input` and return the merged outcome. `None`
    /// when nobody observes the point: the chain is empty. A chain that never
    /// answers resolves by [`chain_timed_out`].
    ///
    /// The harness owns the hook functions and holds their observers, so it
    /// runs the chain here, as the functions' deliver hook does for any other
    /// caller. Calling its own function through the engine sent the whole
    /// input (on pre_generate: the prompt, every message and every tool
    /// schema) out and back once more per point per step.
    pub(super) async fn call_point(
        &self,
        point: HookPoint,
        input: Value,
    ) -> Option<HookChainOutcome> {
        let observers = self.iii.observers(point.function_id());
        self.call_point_with(point, input, observers, None, None)
            .await
    }

    /// [`Self::call_point`] over the `observers` the caller read, and for the
    /// turn loop's pre_generate call, which hands the Memory hook the
    /// transcript the step already loaded and the Memory ownership its turn
    /// already proved, and for its post_turn call, whose `deps` say what an
    /// agent's validator may do.
    async fn call_point_with(
        &self,
        point: HookPoint,
        input: Value,
        observers: Vec<Observer>,
        trusted_entries: Option<&[LoadedEntry]>,
        deps: Option<&Deps>,
    ) -> Option<HookChainOutcome> {
        let function_id = point.function_id();
        if observers.is_empty() {
            return None;
        }
        // A hook function returns its input, so the call a filter sees has
        // the input as its output too.
        let call = Call {
            function_id: function_id.to_string(),
            input: input.clone(),
            output: Some(input),
            ..Call::default()
        };
        // The span the engine used to open for the call: it groups the
        // observers' calls in the turn's waterfall.
        let trusted = trusted_entries.map(|entries| (entries, &self.memory_owner));
        let chain = iii_helpers::observability::run_in_span(function_id, None, || {
            deliver_outcome(self.iii.clone(), point, call, observers, trusted, deps)
        });
        match tokio::time::timeout(self.chain_timeout, chain).await {
            Ok(outcome) => Some(outcome),
            Err(_) => chain_timed_out(point),
        }
    }

    /// `pre_turn`: veto only. `Err(reason)` ends the turn. `prompt`: the
    /// messages it opens with ([`super::opening_prompt`]).
    pub async fn run_pre_turn(
        &self,
        record: &TurnRecord,
        step: u64,
        prompt: &[super::PromptMessage],
    ) -> Result<(), String> {
        let mut input = self.envelope(HookPoint::PreTurn, record, step);
        input["prompt"] = json!(prompt);
        self.gate(HookPoint::PreTurn, input).await
    }

    /// `pre_command`: veto only. `prior`: the conversation's latest turn, if it
    /// had one here. `agent_id`: the profile the message names.
    pub(crate) async fn run_pre_command(
        &self,
        session_id: Option<&str>,
        prior: Option<&TurnRecord>,
        agent_id: Option<&str>,
        command: &super::SlashCommand,
    ) -> Result<(), String> {
        let point = HookPoint::PreCommand;
        let mut input = match prior {
            Some(prior) => self.envelope(point, prior, prior.step),
            None => json!({
                "point": point.input_name(),
                "own_namespace": crate::clients::engine::own_namespace(),
            }),
        };
        if let Some(session_id) = session_id {
            input["session_id"] = json!(session_id);
        }
        if let Some(agent_id) = agent_id {
            input["agent_id"] = json!(agent_id);
        }
        input["command"] = json!(command);
        self.gate(point, input).await
    }

    /// `pre_model_switch`: veto only. `prior`: the conversation's last turn, or
    /// for a copy with none to name, the agent it runs as.
    pub(crate) async fn run_pre_model_switch(
        &self,
        session_id: &str,
        prior: Result<&TurnRecord, Option<&str>>,
        switch: &super::ModelSwitch,
    ) -> Result<(), String> {
        let point = HookPoint::PreModelSwitch;
        let mut input = match prior {
            Ok(prior) => self.envelope(point, prior, prior.step),
            Err(agent_id) => json!(super::HookTurn {
                point: point.input_name().into(),
                session_id: session_id.into(),
                turn_id: String::new(),
                step: 0,
                depth: 0,
                metadata: None,
                own_namespace: Some(crate::clients::engine::own_namespace()),
                agent_id: agent_id.map(str::to_string),
            }),
        };
        input["switch"] = json!(switch);
        self.gate(point, input).await
    }

    /// `point`, watched only: nothing waits for its observers.
    fn tell(&self, point: HookPoint, session_id: &str, input: impl FnOnce() -> Value) {
        if !self.judges(point, session_id) {
            return;
        }
        let (hooks, input) = (self.clone(), input());
        // Still part of the turn's trace, as every other hook call is.
        tokio::spawn(
            async move { hooks.call_point(point, input).await }.with_context(Context::current()),
        );
    }

    /// `post_turn_failed`, for a turn that failed or was stopped, with why in
    /// words.
    pub(crate) fn tell_post_turn_failed(&self, record: &TurnRecord, reason: Option<&str>) {
        let outcome = match record.status {
            TurnStatus::Failed => super::FailedOutcome::Failed,
            TurnStatus::Cancelled => super::FailedOutcome::Stopped,
            _ => return,
        };
        let point = HookPoint::PostTurnFailed;
        self.tell(point, &record.session_id, || {
            let failure = record.failure.as_ref();
            let mut input = self.envelope(point, record, record.step);
            input["failure"] = json!(super::FailedTurn {
                outcome,
                reason: reason.map(str::to_string),
                code: failure.map(|failure| failure.code.clone()),
                retryable: failure.map(|failure| failure.retryable),
                details: failure.and_then(|failure| failure.details.clone()),
                continues: record.continues,
            });
            input
        });
    }

    /// `post_call_refused`. `call`: its id, function, namespace and arguments;
    /// `result` is what the model reads in place of one, and gets what the
    /// observers have to say about it. It stays a refusal. Whoever held the call
    /// has the last word, a person most of all: the observers only hear of that.
    pub(crate) async fn run_post_call_refused(
        &self,
        deps: &crate::deps::Deps,
        record: &TurnRecord,
        (call_id, function_id, namespace, arguments): (&str, &str, &str, &Value),
        (by, held_by): (super::RefusedBy, Option<&str>),
        result: &mut crate::call::ResultData,
    ) {
        let point = HookPoint::PostCallRefused;
        if !self.judges(point, &record.session_id) {
            return;
        }
        let last_word = by == super::RefusedBy::Holder;
        let mut input = self.call_hook_input(
            point,
            record,
            record.step,
            call_id,
            function_id,
            namespace,
            arguments,
        );
        input["refusal"] = json!(super::CallRefusal {
            by,
            held_by: held_by.map(str::to_string),
            // What the model reads: a side chat's values are masked there.
            reason: ContentBlock::join_text(&crate::side_chat::consult::mask::result(
                record,
                &result.content,
            )),
        });
        if last_word {
            self.tell(point, &record.session_id, || input);
            return;
        }
        let asked = self.call_point(point, input);
        let told = crate::turn_loop::unless_stopped(deps, &record.turn_id, asked).await;
        if let Some(note) = told.flatten().and_then(|outcome| outcome.note) {
            result
                .content
                .push(ContentBlock::text(format!("\n\n{note}")));
        }
    }

    /// `post_model_switch`, watched only: nothing waits for its observers.
    pub(crate) fn tell_post_model_switch(&self, record: &TurnRecord, switch: &super::ModelSwitch) {
        let point = HookPoint::PostModelSwitch;
        self.tell(point, &record.session_id, || {
            let mut input = self.envelope(point, record, record.step);
            input["switch"] = json!(switch);
            input
        });
    }

    /// `post_file_change`, for what one check of the read ledger found.
    pub(crate) fn tell_post_file_change(
        &self,
        record: &TurnRecord,
        changes: &[crate::file_ledger::Change],
    ) {
        let point = HookPoint::PostFileChange;
        self.tell(point, &record.session_id, || {
            let changed = |change: &crate::file_ledger::Change| super::ChangedFile {
                path: change.path.clone(),
                writer: change.changed_by.as_ref().map(|by| super::FileWriter {
                    session_id: by.session_id.clone(),
                }),
                changed_at: change.mtime_ms,
            };
            let mut input = self.envelope(point, record, record.step);
            input["files"] = json!(changes.iter().map(changed).collect::<Vec<_>>());
            input
        });
    }

    /// `post_folder_change`, if the turn of `record` left the folder `from`.
    pub(crate) fn tell_post_folder_change(&self, record: &TurnRecord, from: Option<&str>) {
        let to = record.options.filesystem_root();
        if from == to {
            return;
        }
        let point = HookPoint::PostFolderChange;
        self.tell(point, &record.session_id, || {
            let mut input = self.envelope(point, record, record.step);
            input["folder"] = json!(super::FolderChange {
                from: from.map(str::to_string),
                to: to.map(str::to_string),
            });
            input
        });
    }

    /// `post_session_start`: the messages for the model. It stops nothing.
    pub(crate) async fn run_post_session_start(
        &self,
        record: &TurnRecord,
        step: u64,
    ) -> Vec<Value> {
        let point = HookPoint::PostSessionStart;
        let mut input = self.envelope(point, record, step);
        input["session"] = json!(super::SessionInput {
            model: record.options.model.clone(),
            provider: record.options.provider.clone(),
            working_directory: record.options.filesystem_root().map(str::to_string),
        });
        self.call_point(point, input)
            .await
            .map(|outcome| outcome.append_messages)
            .unwrap_or_default()
    }

    /// `post_call_batch`: `Ok` with the messages for the model and the
    /// annotations of the hooks that ran, `Err` with the reason to end the turn.
    pub(crate) async fn run_post_call_batch(
        &self,
        record: &TurnRecord,
        calls: &[super::BatchCall],
    ) -> Result<(Vec<Value>, Map<String, Value>), String> {
        let point = HookPoint::PostCallBatch;
        let mut input = self.envelope(point, record, record.step);
        input["calls"] = json!(calls);
        match self.call_point(point, input).await {
            Some(outcome) if outcome.decision == ChainDecision::Deny => Err(outcome
                .reason
                .unwrap_or_else(|| "denied by hook".to_string())),
            Some(outcome) => Ok((outcome.append_messages, outcome.annotations)),
            // Out of time, or nobody observes. A check that has to judge these
            // calls did not, so the turn must not go on as if it had passed.
            None => {
                let ran: Vec<(&str, &str)> = calls
                    .iter()
                    .map(|call| (call.namespace.as_str(), call.function_id.as_str()))
                    .collect();
                let unjudged = self.bindings(point).iter().any(|binding| {
                    binding.fail_closed
                        && sessions_match(binding, &record.session_id)
                        && concerns(binding, &ran)
                });
                if !unjudged {
                    return Ok(Default::default());
                }
                Err(format!(
                    "the hooks after a batch of calls did not finish within {} minutes together, \
                     and one of them has `on_error: fail_closed`. Make the check shorter, or set \
                     `fail_open` to go on without it",
                    CHAIN_TIMEOUT.as_secs() / 60
                ))
            }
        }
    }

    /// `pre_subagent`: `Ok` with what the chain added to the task, `Err` with
    /// the reason to start nothing. A direct spawn has no `parent` turn, at
    /// most a `parent_session_id`.
    pub(crate) async fn run_pre_subagent(
        &self,
        parent: Option<&TurnRecord>,
        parent_session_id: Option<&str>,
        subagent: &super::SubagentInput,
    ) -> Result<Option<String>, String> {
        let point = HookPoint::PreSubagent;
        let mut input = match parent {
            Some(parent) => self.envelope(point, parent, parent.step),
            None => json!({
                "point": point.input_name(),
                "own_namespace": crate::clients::engine::own_namespace(),
            }),
        };
        if let (None, Some(session_id)) = (parent, parent_session_id) {
            input["session_id"] = json!(session_id);
        }
        input["subagent"] = json!(subagent);
        match self.call_point(point, input).await {
            Some(outcome) if outcome.decision == ChainDecision::Deny => Err(outcome
                .reason
                .unwrap_or_else(|| "denied by hook".to_string())),
            Some(outcome) => Ok(outcome.append_task),
            None => Ok(None),
        }
    }

    /// `pre_task_create` or `pre_task_complete`: veto only, before the
    /// agent's list `items` is saved. `tasks`: the ones it adds or completes.
    pub(crate) async fn run_pre_task(
        &self,
        point: HookPoint,
        record: &TurnRecord,
        tasks: &[crate::todo::TodoItem],
        items: &[crate::todo::TodoItem],
    ) -> Result<(), String> {
        let mut input = self.envelope(point, record, record.step);
        input["tasks"] = json!(tasks);
        input["items"] = json!(items);
        self.gate(point, input).await
    }

    /// `pre_compact`: `Ok` with the instructions a hook set (`None`: as they
    /// were), `Err` with the reason it refused. `record`: the conversation's
    /// latest turn, if it had one.
    pub(crate) async fn run_pre_compact(
        &self,
        session_id: &str,
        record: Option<&TurnRecord>,
        compact: &super::CompactInput,
    ) -> Result<Option<String>, String> {
        let point = HookPoint::PreCompact;
        let mut input = match record {
            Some(record) => self.envelope(point, record, record.step),
            None => json!({
                "point": point.input_name(),
                "session_id": session_id,
                "own_namespace": crate::clients::engine::own_namespace(),
            }),
        };
        input["compact"] = json!(compact);
        match self.call_point(point, input).await {
            Some(outcome) if outcome.decision == ChainDecision::Deny => Err(outcome
                .reason
                .unwrap_or_else(|| "denied by hook".to_string())),
            Some(outcome) => Ok(outcome.instructions),
            None => Ok(None),
        }
    }

    /// `pre_message_shown`: `Ok` with the text to show (`None`: as it was
    /// written), `Err` with the reason to keep it back.
    pub(crate) async fn run_pre_message_shown(
        &self,
        record: &TurnRecord,
        step: u64,
        message: &super::ShownMessage,
    ) -> Result<Option<String>, String> {
        let point = HookPoint::PreMessageShown;
        let mut input = self.envelope(point, record, step);
        input["message"] = json!(message);
        match self.call_point(point, input).await {
            // Out of time as a whole: its `on_error` was not asked. With
            // another hook there, that one may have changed the text already.
            Some(outcome)
                if outcome.timed_out
                    && !self.fails_closed(point, &record.session_id)
                    && self.judges_alone(point, &record.session_id) =>
            {
                Ok(None)
            }
            Some(outcome) if outcome.decision == ChainDecision::Deny => Err(outcome
                .reason
                .unwrap_or_else(|| "denied by hook".to_string())),
            Some(outcome) => Ok(outcome.text),
            None => Ok(None),
        }
    }

    /// Run a point that can only be denied; `Err` is the reason.
    async fn gate(&self, point: HookPoint, input: Value) -> Result<(), String> {
        match self.call_point(point, input).await {
            Some(outcome) if outcome.decision == ChainDecision::Deny => Err(outcome
                .reason
                .unwrap_or_else(|| "denied by hook".to_string())),
            _ => Ok(()),
        }
    }

    /// `pre_generate`: extend the system prompt and append bounded messages, or
    /// veto. Each hook sees the prompt/messages as mutated by the previous.
    /// Observers with a static `inject_prompt` are not called: the turn loop
    /// applied them before assembly ([`with_static_prompts`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn run_pre_generate(
        &self,
        record: &TurnRecord,
        step: u64,
        base_system_prompt: Option<String>,
        base_messages: &[Value],
        functions_generation: u64,
        tools: &[crate::types::model::AgentFunction],
        entries: &[LoadedEntry],
    ) -> PreGenerateOutcome {
        let mut input = self.envelope(HookPoint::PreGenerate, record, step);
        input["generate"] = serde_json::json!({
            "system_prompt": base_system_prompt.clone().unwrap_or_default(),
            "messages": base_messages,
            "model": record.options.model,
            "provider": record.options.provider.clone().unwrap_or_default(),
            "functions_generation": functions_generation,
            "tools": tools,
            // Hooks always receive the concrete decision tools, so the
            // exposure mode is not inferable from `tools`; injectors need
            // it to phrase call instructions the model can actually follow.
            "expose": record
                .options
                .functions
                .as_ref()
                .map(|functions| functions.expose)
                .unwrap_or_default(),
        });
        let observers = self.iii.observers(HookPoint::PreGenerate.function_id());
        match self
            .call_point_with(
                HookPoint::PreGenerate,
                input,
                observers,
                Some(entries),
                None,
            )
            .await
        {
            None => PreGenerateOutcome::Continue {
                system_prompt: base_system_prompt,
                append_messages: Vec::new(),
                append_sources: Vec::new(),
                annotations: Map::new(),
            },
            Some(outcome) if outcome.decision == ChainDecision::Deny => PreGenerateOutcome::Deny(
                outcome
                    .reason
                    .unwrap_or_else(|| "denied by hook".to_string()),
            ),
            Some(outcome) => PreGenerateOutcome::Continue {
                system_prompt: outcome.system_prompt.or(base_system_prompt),
                append_messages: outcome.append_messages,
                append_sources: outcome.append_sources,
                annotations: outcome.annotations,
            },
        }
    }

    /// `post_generate`: observe only (usage accounting, safety logging).
    pub async fn run_post_generate(&self, record: &TurnRecord, step: u64, message: Value) {
        let mut input = self.envelope(HookPoint::PostGenerate, record, step);
        input["generated"] = serde_json::json!({ "message": message });
        let _ = self.call_point(HookPoint::PostGenerate, input).await;
    }

    /// `pre_call`: deny / hold / rewrite arguments. Only observers whose
    /// `functions` globs match the called function are consulted.
    /// `resume_after` is the hook-held release path (harness.md §
    /// `function::resolve`): the chain resumes AFTER the named holder (see
    /// [`chain_slice`]), over the checkpointed arguments it already mutated.
    /// `description` is the `agent_call` wrapper's display-only description,
    /// sent as `call.description` when present. A `gated` call is refused when
    /// the approval gate is not among the observers this chain runs.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn pre_call_chain(
        &self,
        record: &TurnRecord,
        step: u64,
        call_id: &str,
        function_id: &str,
        namespace: &str,
        arguments: &Value,
        description: Option<&str>,
        resume_after: Option<&str>,
        gated: bool,
    ) -> PreCallOutcome {
        let observers = self.iii.observers(HookPoint::PreCall.function_id());
        if gated && !observers.iter().any(|o| o.target() == APPROVAL_GATE_ID) {
            return PreCallOutcome::Deny(GATE_AWAY.to_string());
        }
        let mut input = self.call_hook_input(
            HookPoint::PreCall,
            record,
            step,
            call_id,
            function_id,
            namespace,
            arguments,
        );
        input["call"] = with_description(input["call"].take(), description);
        if (record.options.functions.as_ref()).is_some_and(FunctionPolicy::asks) {
            input["limited"] = Value::Bool(true);
        }
        if let Some(holder) = resume_after {
            input[RESUME_AFTER] = Value::String(holder.to_string());
        }
        let chain = self.call_point_with(HookPoint::PreCall, input, observers, None, None);
        let Some(outcome) = chain.await else {
            return PreCallOutcome::Continue {
                arguments: arguments.clone(),
                annotations: Map::new(),
            };
        };
        match outcome.decision {
            ChainDecision::Deny => PreCallOutcome::Deny(
                outcome
                    .reason
                    .unwrap_or_else(|| "denied by hook".to_string()),
            ),
            ChainDecision::Hold => PreCallOutcome::Hold {
                held_by: outcome.held_by.unwrap_or_default(),
                arguments: outcome.arguments.unwrap_or_else(|| arguments.clone()),
                annotations: outcome.annotations,
            },
            ChainDecision::Continue => PreCallOutcome::Continue {
                arguments: outcome.arguments.unwrap_or_else(|| arguments.clone()),
                annotations: outcome.annotations,
            },
        }
    }

    /// `post_call`: rewrite result content / details / is_error (redaction,
    /// truncation), or withhold the result. Returns the result as the chain
    /// left it, and the annotations.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_post_call(
        &self,
        record: &TurnRecord,
        step: u64,
        call_id: &str,
        function_id: &str,
        namespace: &str,
        arguments: &Value,
        mut result: crate::call::ResultData,
    ) -> PostCallOutcome {
        let mut input = self.call_hook_input(
            HookPoint::PostCall,
            record,
            step,
            call_id,
            function_id,
            namespace,
            arguments,
        );
        input["result"] = serde_json::json!({
            "function_call_id": call_id,
            "function_id": function_id,
            "content": result.content,
            "is_error": result.is_error,
            "details": result.details,
        });
        let Some(outcome) = self.call_point(HookPoint::PostCall, input).await else {
            return PostCallOutcome::Result {
                result,
                annotations: Map::new(),
                fs_scope_root: None,
            };
        };
        if outcome.decision == ChainDecision::Hold {
            return PostCallOutcome::Hold {
                held_by: outcome.held_by.unwrap_or_default(),
                annotations: outcome.annotations,
            };
        }
        if let Some(chained) = outcome.result {
            if let Some(content) = chained
                .get("content")
                .and_then(|c| serde_json::from_value(c.clone()).ok())
            {
                result.content = content;
            }
            if let Some(details) = chained.get("details") {
                result.details = details.clone();
            }
            if let Some(is_error) = chained.get("is_error").and_then(Value::as_bool) {
                result.is_error = is_error;
            }
        }
        PostCallOutcome::Result {
            result,
            annotations: outcome.annotations,
            fs_scope_root: outcome.fs_scope_root,
        }
    }

    /// `post_turn`: gate completion on the contract-valid result. Observers
    /// are scoped by `sessions` globs. A template observer (`payload` set)
    /// calls a plain composition function (fp::pipe) with the result injected
    /// at `result_into` and reads its receipt as the verdict; an input
    /// observer speaks the ordinary hook contract (`deny` blocks). A deny
    /// re-prompts the turn through the validation-retry budget; `prompt`
    /// (from the observer's `retry_prompt`) replaces the generic nudge
    /// verbatim.
    pub async fn run_post_turn(
        &self,
        deps: &Deps,
        record: &TurnRecord,
        step: u64,
        result: &Value,
    ) -> Result<(), PostTurnDeny> {
        let mut input = self.envelope(HookPoint::PostTurn, record, step);
        input["result"] = result.clone();
        let observers = self.iii.observers(HookPoint::PostTurn.function_id());
        let outcome = self.call_point_with(HookPoint::PostTurn, input, observers, None, Some(deps));
        match outcome.await {
            Some(outcome) if outcome.decision == ChainDecision::Deny => Err(PostTurnDeny {
                reason: outcome
                    .reason
                    .unwrap_or_else(|| "denied by hook".to_string()),
                prompt: outcome.prompt,
            }),
            _ => Ok(()),
        }
    }
}

/// What a chain that never answers comes to: the point's default `on_error`.
/// After a call the result is withheld, whatever its observers asked for: what
/// the earlier hooks took out of it is lost with the chain.
fn chain_timed_out(point: HookPoint) -> Option<HookChainOutcome> {
    let failure = format!("{} chain timed out", point.function_id());
    if point == HookPoint::PostCall {
        tracing::warn!(point = point.input_name(), %failure, "result withheld");
        let mut result = json!({});
        withhold(&mut result, point.function_id());
        Some(HookChainOutcome {
            result: Some(result),
            ..HookChainOutcome::default()
        })
    } else if point.default_fail_closed() {
        tracing::warn!(point = point.input_name(), %failure, "hook chain failed closed (deny)");
        Some(HookChainOutcome {
            timed_out: true,
            ..HookChainOutcome::deny(failure)
        })
    } else {
        tracing::warn!(point = point.input_name(), %failure, "hook chain failed open (skip)");
        None
    }
}

/// The input field carrying the holder a released `pre_call` resumes after.
/// The chain reads it and removes it before calling any target.
const RESUME_AFTER: &str = "resume_after";

/// How the chain calls one observer's target.
#[async_trait]
pub(crate) trait HookInvoker: Send + Sync {
    /// Typed private return path. Ordinary/fake JSON responses carry no authority.
    async fn invoke_with_source(
        &self,
        binding: &HookBinding,
        point: &str,
        payload: Value,
    ) -> (Result<Value, String>, Option<AppendSource>) {
        (self.invoke_value(binding, point, payload).await, None)
    }
    async fn invoke_value(
        &self,
        binding: &HookBinding,
        point: &str,
        payload: Value,
    ) -> Result<Value, String>;
}

/// The production invoker: a call through the binding's observer, bounded by
/// its `timeout_ms`.
struct ThroughObservers<'a> {
    iii: Arc<IIIClient>,
    observers: HashMap<String, Observer>,
    /// The transcript the turn loop loaded for this step, and the Memory
    /// ownership its turn proved. Set only by
    /// [`HookRegistry::run_pre_generate`], never by the public deliver hook:
    /// externally delivered hook calls can never project or record proof.
    trusted: Option<(&'a [LoadedEntry], &'a MemoryOwnership)>,
    /// The validators made through `harness::observe`, by observer id, with the
    /// session that made each: it is judged as that session's call.
    agents: HashMap<String, (&'a Deps, String)>,
    /// Registry ownership of the Memory hook, asked at most once per chain.
    memory_owned: tokio::sync::OnceCell<bool>,
}

impl<'a> ThroughObservers<'a> {
    fn new(
        iii: Arc<IIIClient>,
        observers: HashMap<String, Observer>,
        trusted: Option<(&'a [LoadedEntry], &'a MemoryOwnership)>,
        agents: HashMap<String, (&'a Deps, String)>,
    ) -> Self {
        Self {
            iii,
            observers,
            trusted,
            agents,
            memory_owned: tokio::sync::OnceCell::new(),
        }
    }

    /// The step's transcript when this call is the trusted turn's call of the
    /// Memory pre_generate hook, owned by the registered Memory worker. A target
    /// name alone does not authenticate the source of a call.
    async fn memory_call(
        &self,
        binding: &HookBinding,
        point: &str,
        payload: &Value,
    ) -> Option<&'a [LoadedEntry]> {
        let (entries, proven) = self.trusted?;
        if point != "pre_generate"
            || binding.target != MEMORY_PRE_GENERATE
            || !self.observers.contains_key(&binding.observer_id)
        {
            return None;
        }
        let owned = self
            .memory_owned
            .get_or_init(|| async {
                let turn = turn_key(payload);
                if proven.holds(&turn, &binding.observer_id) {
                    return true;
                }
                let owned = memory_target_owned(&self.iii, binding.timeout_ms).await;
                if owned {
                    proven.prove(turn, &binding.observer_id);
                }
                owned
            })
            .await;
        owned.then_some(entries)
    }
}

/// How long a turn trusts the Memory ownership it proved before asking the
/// registry again: bounds a takeover that keeps Memory's observer id.
const MEMORY_OWNER_TTL: Duration = Duration::from_secs(30);

/// Memory hook ownership the registry confirmed, per turn and observer, so a
/// turn's later steps skip the lookup. Only a confirmed answer is kept (a
/// refused or failed lookup is asked again by the next chain), and a failed
/// Memory call forgets it: a restarted or replaced Memory is asked again.
#[derive(Clone, Default)]
pub(crate) struct MemoryOwnership(Arc<Mutex<HashMap<TurnKey, (String, Instant)>>>);

/// A turn as its hook input names it: `(session_id, turn_id)`.
type TurnKey = (String, String);

impl MemoryOwnership {
    fn holds(&self, turn: &TurnKey, observer_id: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(turn)
            .is_some_and(|(id, at)| id == observer_id && at.elapsed() < MEMORY_OWNER_TTL)
    }

    fn prove(&self, turn: TurnKey, observer_id: &str) {
        let mut proven = self.0.lock().unwrap_or_else(|p| p.into_inner());
        proven.retain(|_, (_, at)| at.elapsed() < MEMORY_OWNER_TTL);
        proven.insert(turn, (observer_id.to_owned(), Instant::now()));
    }

    fn forget(&self, turn: &TurnKey) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(turn);
    }
}

fn turn_key(input: &Value) -> TurnKey {
    let field = |key: &str| input[key].as_str().unwrap_or_default().to_owned();
    (field("session_id"), field("turn_id"))
}

/// `fut` within what is left of `budget`, which is charged the time it took.
async fn spend<T>(budget: &mut Duration, fut: impl std::future::Future<Output = T>) -> Option<T> {
    let started = Instant::now();
    let out = tokio::time::timeout(*budget, fut).await.ok();
    *budget = budget.saturating_sub(started.elapsed());
    out
}

/// Make `payload` what validator `target` is called with, or say why it is not
/// called. It is judged as the session that made it, `session_id`, which is the
/// parent when a child's turn ends.
async fn as_its_sessions_call(
    deps: &Deps,
    session_id: &str,
    target: &str,
    payload: &mut Value,
) -> Result<(), String> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout)
        .await
        .map_err(|e| e.to_string())?;
    let Some(turn) = turn else {
        return Err(format!(
            "validator {target} was not called: session {session_id}, which made it, has not run \
             a turn yet, so what it may call is not known"
        ));
    };
    crate::functions::observer_deliver::as_agents_call(
        deps,
        session_id,
        Some(&turn.options),
        turn.options.functions.as_ref(),
        target,
        payload,
        crate::functions::observe::VALIDATOR_ADVICE,
    )
    .await
}

#[async_trait]
impl HookInvoker for ThroughObservers<'_> {
    async fn invoke_with_source(
        &self,
        binding: &HookBinding,
        point: &str,
        payload: Value,
    ) -> (Result<Value, String>, Option<AppendSource>) {
        let capture = capture_mode() == CaptureMode::SyntheticIsolation
            && binding.observer_id.len() <= 256
            && self.memory_call(binding, point, &payload).await.is_some();
        let receipt_input = capture.then(|| payload.clone());
        let result = self.invoke_value(binding, point, payload).await;
        let source = (capture && result.is_ok()).then(|| AppendSource {
            observer_id: binding.observer_id.clone(),
            append_ordinal: 0,
        });
        if let (Some(input), Ok(output), Some(source)) = (receipt_input, &result, &source) {
            crate::clients::router::generation_capture::emit_memory_receipt(
                &self.iii, &input, output, source,
            )
            .await;
        }
        (result, source)
    }
    async fn invoke_value(
        &self,
        binding: &HookBinding,
        point: &str,
        mut payload: Value,
    ) -> Result<Value, String> {
        let Some(observer) = self.observers.get(&binding.observer_id) else {
            return Err(format!("hook {} has no active observer", binding.target));
        };
        if let Some(context) = payload
            .get_mut("recall_context")
            .and_then(Value::as_object_mut)
        {
            context.remove("extraction_history");
        }
        // The registry lookup, the ledger read and the acknowledgement share
        // one timeout: a degraded state discards proof, never holds the step
        // for more than one timeout on top of the Memory call.
        let mut timeout_ms = binding.timeout_ms;
        let mut budget = Duration::from_millis(timeout_ms);
        if let Some((deps, session_id)) = self.agents.get(&binding.observer_id) {
            // The turn waits for this too, so the call gets the time it leaves.
            let asked = as_its_sessions_call(deps, session_id, &binding.target, &mut payload);
            spend(&mut budget, asked).await.unwrap_or_else(|| {
                Err(format!(
                    "whether validator {} may run was not known within its timeout_ms ({timeout_ms})",
                    binding.target
                ))
            })?;
            timeout_ms = u64::try_from(budget.as_millis())
                .unwrap_or(timeout_ms)
                .max(1);
        }
        let memory_entries = spend(&mut budget, self.memory_call(binding, point, &payload))
            .await
            .flatten();
        if let Some(entries) = memory_entries {
            let history = super::recall::project_extraction_history(
                &self.iii,
                &mut payload,
                entries,
                binding.timeout_ms,
            );
            spend(&mut budget, history).await;
        }
        let turn = turn_key(&payload);
        let source_input =
            memory_entries.map(|entries| (super::recall::acknowledgement_input(&payload), entries));
        let baggage = [("iii.tag.kind", "harness.hook"), ("iii.hook.point", point)];
        let request =
            CallRequest::observer(observer, payload).timeout(Duration::from_millis(timeout_ms));
        let fut = iii_helpers::observability::run_with_baggage(&baggage, self.iii.call(request));
        let bounded =
            tokio::time::timeout(Duration::from_millis(timeout_ms.saturating_add(1_000)), fut)
                .await;
        match bounded {
            Ok(Ok(value)) => {
                if let Some((input, entries)) = source_input {
                    let ack = super::recall::acknowledge_extraction(
                        &self.iii,
                        &input,
                        &value,
                        entries,
                        binding.timeout_ms,
                    );
                    match spend(&mut budget, ack).await {
                        Some(Ok(())) => {}
                        Some(Err(error)) => {
                            tracing::warn!(%error, "Memory acknowledgement provenance unavailable")
                        }
                        None => tracing::warn!("Memory acknowledgement timed out; proof discarded"),
                    }
                }
                Ok(value)
            }
            failed => {
                if let (Some(_), Some((_, proven))) = (memory_entries, self.trusted) {
                    proven.forget(&turn);
                }
                Err(match failed {
                    Ok(Err(e)) => format!("hook {} failed: {e}", binding.target),
                    _ => format!("hook {} timed out", binding.target),
                })
            }
        }
    }
}

/// Test seam: exercise the real invoker, including absent bindings, without
/// granting any JSON caller a trusted-turn capability.
#[cfg(test)]
pub(crate) async fn test_memory_invocation(
    iii: Arc<IIIClient>,
    input: Value,
    external: bool,
    absent_binding: bool,
    point: HookPoint,
) {
    let observers = iii.observers(super::ON_PRE_GENERATE_FN);
    if external {
        deliver(
            iii,
            point,
            Call {
                function_id: point.function_id().into(),
                input: input.clone(),
                output: Some(input),
                ..Default::default()
            },
            observers,
        )
        .await;
        return;
    }
    let binding = HookBinding::from_observer(point, &observers[0]).unwrap();
    let proven = MemoryOwnership::default();
    let invoker = ThroughObservers::new(
        iii,
        if absent_binding {
            HashMap::new()
        } else {
            observers
                .into_iter()
                .map(|o| (o.id().to_owned(), o))
                .collect()
        },
        Some((&[], &proven)),
        HashMap::new(),
    );
    let _ = invoker
        .invoke_with_source(&binding, point.input_name(), input)
        .await;
}

pub(super) const MEMORY_PRE_GENERATE: &str = "memory::hook::pre-generate";

/// Engine registry ownership, not a payload/metadata caller claim. The engine
/// and the registered Memory worker are trusted; this is not a human/operator ACL.
async fn memory_target_owned(iii: &IIIClient, timeout_ms: u64) -> bool {
    let Ok(value) = iii
        .call(CallRequest {
            function_id: "engine::functions::list".into(),
            // Memory registers its hook `internal`, which the default list hides.
            payload: json!({"worker":"memory", "prefix":MEMORY_PRE_GENERATE, "include_internal":true}),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
    else {
        return false;
    };
    value
        .get("functions")
        .and_then(Value::as_array)
        .is_some_and(|functions| {
            functions.iter().any(|function| {
                function
                    .get("function_id")
                    .or_else(|| function.get("id"))
                    .and_then(Value::as_str)
                    == Some(MEMORY_PRE_GENERATE)
            })
        })
}

/// The deliver hook of every hook function: run `point`'s chain over the
/// observers whose filters match the call, and return the merged outcome.
pub(crate) async fn deliver(
    iii: Arc<IIIClient>,
    point: HookPoint,
    call: Call,
    observers: Vec<Observer>,
) -> Value {
    serde_json::to_value(deliver_outcome(iii, point, call, observers, None, None).await)
        .unwrap_or(Value::Null)
}

async fn deliver_outcome(
    iii: Arc<IIIClient>,
    point: HookPoint,
    call: Call,
    observers: Vec<Observer>,
    trusted: Option<(&[LoadedEntry], &MemoryOwnership)>,
    deps: Option<&Deps>,
) -> HookChainOutcome {
    let mut agents = HashMap::new();
    let matched: Vec<Observer> = observers
        .into_iter()
        .filter(|obs| obs.matches(&call))
        .filter(|obs| {
            let id = obs.id();
            if !crate::ids::is_agents_validator(id) {
                return true;
            }
            // It runs for this harness's own turns, while its session has it:
            // one being removed is already gone from there.
            let Some(deps) = deps else { return false };
            let Some(session_id) = deps.hooks.owner_of(id) else {
                return false;
            };
            agents.insert(id.to_string(), (deps, session_id));
            true
        })
        .collect();
    let bindings = ordered(
        matched
            .iter()
            .filter_map(|obs| match HookBinding::from_observer(point, obs) {
                Ok(binding) => Some(binding),
                Err(error) => {
                    tracing::warn!(observer = %obs.id(), %error, "hook observer skipped");
                    None
                }
            })
            .collect(),
    );
    let invoker = ThroughObservers::new(
        iii,
        matched
            .into_iter()
            .map(|obs| (obs.id().to_string(), obs))
            .collect(),
        trusted,
        agents,
    );
    run_chain(point, &invoker, bindings, call.input).await
}

/// Run `point`'s chain over `bindings` (already in chain order) for `input`.
pub(crate) async fn run_chain(
    point: HookPoint,
    invoker: &dyn HookInvoker,
    bindings: Vec<HookBinding>,
    mut input: Value,
) -> HookChainOutcome {
    let session_id = input
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let bindings: Vec<HookBinding> = bindings
        .into_iter()
        .filter(|binding| sessions_match(binding, &session_id))
        .collect();
    let resume_after = input
        .as_object_mut()
        .and_then(|map| map.remove(RESUME_AFTER))
        .and_then(|holder| holder.as_str().map(str::to_string));
    match point {
        HookPoint::PreCommand
        | HookPoint::PreModelSwitch
        | HookPoint::PreTurn
        | HookPoint::PreTaskCreate
        | HookPoint::PreTaskComplete => chain_gate(invoker, &bindings, input).await,
        HookPoint::PostInstall | HookPoint::PostFolderOpened => {
            super::folder_opened::chain(point, invoker, &bindings, input).await
        }
        HookPoint::PostSessionStart => chain_post_session_start(invoker, &bindings, input).await,
        HookPoint::PreGenerate => chain_pre_generate(invoker, &bindings, input).await,
        HookPoint::PostModelSwitch
        | HookPoint::PostFileChange
        | HookPoint::PostFolderChange
        | HookPoint::PostGenerate
        | HookPoint::PostTurnFailed => {
            for binding in &bindings {
                let _ = invoke(invoker, binding, input.clone()).await;
            }
            HookChainOutcome::default()
        }
        HookPoint::PreCall => {
            chain_pre_call(invoker, bindings, input, resume_after.as_deref()).await
        }
        HookPoint::PostCall => chain_post_call(invoker, &bindings, input).await,
        HookPoint::PostCallRefused => chain_post_call_refused(invoker, &bindings, input).await,
        HookPoint::PostCallBatch => chain_post_call_batch(invoker, &bindings, input).await,
        HookPoint::PostTurn => chain_post_turn(invoker, &bindings, input).await,
        HookPoint::PreMessageShown => chain_pre_message_shown(invoker, &bindings, input).await,
        HookPoint::PreCompact => chain_pre_compact(invoker, &bindings, input).await,
        HookPoint::PreSubagent => chain_pre_subagent(invoker, &bindings, input).await,
    }
}

/// The first deny ends the chain; nothing else an observer answers counts.
async fn chain_gate(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    input: Value,
) -> HookChainOutcome {
    for binding in bindings {
        if let HookOutcome::Deny(reason) = invoke(invoker, binding, input.clone()).await {
            return HookChainOutcome::deny(reason);
        }
    }
    HookChainOutcome::default()
}

/// Whether `binding`'s `functions` globs select one of `calls`, each its
/// namespace and function id.
fn concerns(binding: &HookBinding, calls: &[(&str, &str)]) -> bool {
    calls
        .iter()
        .any(|(namespace, function_id)| functions_match(binding, namespace, function_id))
}

async fn chain_post_session_start(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    input: Value,
) -> HookChainOutcome {
    let mut outcome = HookChainOutcome::default();
    for binding in bindings {
        // The session has started: nothing to deny or hold.
        if let HookOutcome::Continue(m) = invoke(invoker, binding, input.clone()).await {
            outcome.append_messages.extend(m.append_messages);
        }
    }
    outcome
}

/// The most a hook's note on a refused call adds to what the model reads.
const NOTE_CHARS: usize = 2_000;

/// Each note under the name of its hook, so the model does not take it for the
/// refusal's own words. The call is refused already: nothing else counts.
async fn chain_post_call_refused(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    input: Value,
) -> HookChainOutcome {
    let of_call = |key: &str| input["call"][key].as_str().unwrap_or_default();
    let call = (of_call("namespace"), of_call("function_id"));
    let mut notes: Vec<String> = Vec::new();
    for binding in bindings {
        if !concerns(binding, &[call]) {
            continue;
        }
        let answer = invoke(invoker, binding, input.clone()).await;
        let HookOutcome::Continue(HookMutations {
            note: Some(note), ..
        }) = answer
        else {
            continue;
        };
        if !note.trim().is_empty() {
            let note: String = note.trim().chars().take(NOTE_CHARS).collect();
            notes.push(format!("Note from the hook `{}`: {note}", binding.target));
        }
    }
    HookChainOutcome {
        note: (!notes.is_empty()).then(|| notes.join("\n\n")),
        ..HookChainOutcome::default()
    }
}

async fn chain_post_call_batch(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    input: Value,
) -> HookChainOutcome {
    let calls: Vec<(&str, &str)> = input["calls"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|call| Some((call["namespace"].as_str()?, call["function_id"].as_str()?)))
        .collect();
    let mut outcome = HookChainOutcome::default();
    for binding in bindings {
        if !concerns(binding, &calls) {
            continue;
        }
        match invoke(invoker, binding, input.clone()).await {
            HookOutcome::Continue(m) => {
                outcome.append_messages.extend(m.append_messages);
                merge(&mut outcome.annotations, m.annotations);
            }
            HookOutcome::Deny(reason) => return HookChainOutcome::deny(reason),
            HookOutcome::Hold(_) => {} // the calls are done: nothing to hold
        }
    }
    outcome
}

async fn chain_pre_subagent(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    mut input: Value,
) -> HookChainOutcome {
    let mut added: Vec<String> = Vec::new();
    for binding in bindings {
        match invoke(invoker, binding, input.clone()).await {
            HookOutcome::Continue(m) => {
                if let Some(text) = m.append_task.filter(|text| !text.trim().is_empty()) {
                    let task = input["subagent"]["task"].as_str().unwrap_or_default();
                    input["subagent"]["task"] = json!(format!("{task}\n\n{text}"));
                    added.push(text);
                }
            }
            HookOutcome::Deny(reason) => return HookChainOutcome::deny(reason),
            HookOutcome::Hold(_) => {} // a held spawn is on-pre-call's
        }
    }
    HookChainOutcome {
        append_task: (!added.is_empty()).then(|| added.join("\n\n")),
        ..HookChainOutcome::default()
    }
}

async fn chain_pre_message_shown(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    mut input: Value,
) -> HookChainOutcome {
    let mut outcome = HookChainOutcome::default();
    for binding in bindings {
        match invoke(invoker, binding, input.clone()).await {
            HookOutcome::Continue(mutations) => {
                if let Some(text) = mutations.text {
                    input["message"]["text"] = json!(text);
                    outcome.text = Some(text);
                }
            }
            HookOutcome::Deny(reason) => return HookChainOutcome::deny(reason),
            HookOutcome::Hold(_) => {} // read as a failure before (`settle`)
        }
    }
    outcome
}

async fn chain_pre_compact(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    mut input: Value,
) -> HookChainOutcome {
    // At the model's limit nothing can stop it, so every hook is asked.
    let limit = json!(crate::compaction::Trigger::Limit);
    let needed = input["compact"]["trigger"] == limit;
    let mut instructions = None;
    for binding in bindings {
        match invoke(invoker, binding, input.clone()).await {
            HookOutcome::Continue(m) => {
                if let Some(kept) = m.instructions {
                    input["compact"]["instructions"] = Value::String(kept.clone());
                    instructions = Some(kept);
                }
            }
            HookOutcome::Deny(reason) if needed => {
                tracing::warn!(target = %binding.target, %reason, "a hook would stop a compaction at the model's limit; the turn cannot go on without it");
            }
            HookOutcome::Deny(reason) => return HookChainOutcome::deny(reason),
            HookOutcome::Hold(_) => {} // nothing waits for a compaction
        }
    }
    HookChainOutcome {
        instructions,
        ..HookChainOutcome::default()
    }
}

async fn chain_pre_generate(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    mut input: Value,
) -> HookChainOutcome {
    let base_messages: Vec<Value> = input["generate"]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut system_prompt: Option<String> = None;
    let mut appended: Vec<Value> = Vec::new();
    let mut append_sources = Vec::new();
    let capture = capture_mode() == CaptureMode::SyntheticIsolation;
    let mut annotations = Map::new();
    for binding in bindings {
        // Already in the assembled prompt (`with_static_prompts`).
        if binding.inject_prompt.is_some() {
            continue;
        }
        if let Some(prompt) = &system_prompt {
            input["generate"]["system_prompt"] = Value::String(prompt.clone());
        }
        let mut messages = base_messages.clone();
        messages.extend(appended.iter().cloned());
        input["generate"]["messages"] = Value::Array(messages);
        let projected = match &binding.input {
            Some(paths) => project(&input, paths),
            None => input.clone(),
        };
        let (result, source) = invoker
            .invoke_with_source(binding, "pre_generate", projected)
            .await;
        // Bound the authority path before cloning any descriptor; ordinary
        // hook behavior stays independent of capture eligibility.
        let source = source.filter(|_| {
            result.as_ref().ok().is_some_and(|v| {
                crate::clients::router::generation_capture::message_digest(v).is_some()
            })
        });
        match settle("pre_generate", binding, result) {
            HookOutcome::Continue(m) => {
                if m.system_prompt.is_some() {
                    system_prompt = m.system_prompt;
                }
                if capture {
                    let remaining = 2048usize.saturating_sub(append_sources.len());
                    append_sources.extend((0..m.append_messages.len().min(remaining)).map(
                        |ordinal| {
                            source.clone().map(|mut source| {
                                source.append_ordinal = ordinal;
                                source
                            })
                        },
                    ));
                }
                appended.extend(m.append_messages);
                merge(&mut annotations, m.annotations);
            }
            HookOutcome::Deny(reason) => return HookChainOutcome::deny(reason),
            HookOutcome::Hold(_) => {}
        }
    }
    HookChainOutcome {
        system_prompt,
        append_messages: appended,
        append_sources,
        annotations,
        ..HookChainOutcome::default()
    }
}

/// The namespace and id of a call hook input's call; an input without
/// `call.namespace` runs in the id's implicit namespace.
fn called(input: &Value) -> (String, String) {
    let function_id = input["call"]["function_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let namespace = match input["call"]["namespace"].as_str() {
        Some(namespace) => namespace.to_string(),
        None => crate::clients::engine::resolve_namespace(&function_id, None),
    };
    (namespace, function_id)
}

async fn chain_pre_call(
    invoker: &dyn HookInvoker,
    bindings: Vec<HookBinding>,
    mut input: Value,
    resume_after: Option<&str>,
) -> HookChainOutcome {
    let (namespace, function_id) = called(&input);
    let mut args = input["call"]["arguments"].clone();
    let mut annotations = Map::new();
    for binding in chain_slice(bindings, &namespace, &function_id, resume_after) {
        input["call"]["arguments"] = args.clone();
        match invoke(invoker, &binding, input.clone()).await {
            HookOutcome::Continue(m) => {
                if let Some(a) = m.arguments {
                    args = a;
                }
                merge(&mut annotations, m.annotations);
            }
            HookOutcome::Deny(reason) => return HookChainOutcome::deny(reason),
            HookOutcome::Hold(m) => {
                // Apply the holding hook's own rewrite before parking, so
                // the release runs with the full chain's effective args.
                if let Some(a) = m.arguments {
                    args = a;
                }
                merge(&mut annotations, m.annotations);
                return HookChainOutcome {
                    decision: ChainDecision::Hold,
                    held_by: Some(binding.target.clone()),
                    arguments: Some(args),
                    annotations,
                    ..HookChainOutcome::default()
                };
            }
        }
    }
    HookChainOutcome {
        arguments: Some(args),
        annotations,
        ..HookChainOutcome::default()
    }
}

async fn chain_post_call(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    mut input: Value,
) -> HookChainOutcome {
    let (namespace, function_id) = called(&input);
    let mut annotations = Map::new();
    let mut fs_scope_root = None;
    for binding in bindings {
        if !functions_match(binding, &namespace, &function_id) {
            continue;
        }
        let outcome = match invoke(invoker, binding, input.clone()).await {
            HookOutcome::Continue(m) if m.content_unreadable => {
                let message = "`mutations.content` is no list of content blocks".to_string();
                match on_error(binding, message) {
                    // The answer's other fields still count.
                    HookOutcome::Continue(_) => HookOutcome::Continue(m),
                    denied => denied,
                }
            }
            outcome => outcome,
        };
        match outcome {
            HookOutcome::Continue(m) => {
                // `details` is the function's whole answer: the old one still
                // says what new `content` no longer does.
                if let Some(content) = m.content.map(|content| json!(content))
                    && content != input["result"]["content"]
                {
                    input["result"]["content"] = content;
                    input["result"]["details"] = Value::Null;
                }
                if let Some(d) = m.details {
                    input["result"]["details"] = d;
                }
                if let Some(e) = m.is_error {
                    input["result"]["is_error"] = Value::Bool(e);
                }
                // A filter that keeps the scope-enforcing worker family the
                // only proposer, not authentication: any bus worker can
                // already send a session any root. A call that ran in another
                // namespace (another machine) never moves this session's root.
                if m.fs_scope_root.is_some()
                    && is_scoped_function(&function_id)
                    && is_scoped_function(&binding.target)
                    && namespace == crate::clients::engine::resolve_namespace(&function_id, None)
                {
                    fs_scope_root = m.fs_scope_root;
                }
                merge(&mut annotations, m.annotations);
            }
            HookOutcome::Deny(_) => {
                tracing::warn!(target = %binding.target, "post_call hook withheld the result");
                withhold(&mut input["result"], &binding.target);
            }
            HookOutcome::Hold(_) => {
                return HookChainOutcome {
                    decision: ChainDecision::Hold,
                    held_by: Some(binding.target.clone()),
                    annotations,
                    ..HookChainOutcome::default()
                };
            }
        }
    }
    HookChainOutcome {
        result: Some(input["result"].take()),
        fs_scope_root,
        annotations,
        ..HookChainOutcome::default()
    }
}

/// Put an error in the place of a call's `result` that `hook` did not let
/// through. It does not say why: a reason can quote the result.
fn withhold(result: &mut Value, hook: &str) {
    let error = crate::call::invocation_error_result(
        Some("result_withheld".to_string()),
        format!(
            "The call was made, but the hook `{hook}` did not let its result through. Do not \
             repeat the call to see the result."
        ),
    );
    result["content"] = json!(error.content);
    result["details"] = error.details;
    result["is_error"] = Value::Bool(error.is_error);
}

async fn chain_post_turn(
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    input: Value,
) -> HookChainOutcome {
    let result = input["result"].clone();
    for binding in bindings {
        // Template mode: no hook input, no mutations — a verdict.
        let payload = binding.payload.as_ref().map(|template| {
            crate::functions::observer_deliver::inject_at(
                template.clone(),
                binding.result_into.as_deref().unwrap_or("/value"),
                result.clone(),
            )
        });
        let given = payload.as_ref().unwrap_or(&input);
        if let Some(reason) = crate::limits::persons_only_without_folder(&binding.target, given) {
            if let HookOutcome::Deny(reason) = on_error(binding, reason) {
                return HookChainOutcome::deny(reason);
            }
            continue;
        }
        if let Some(payload) = payload {
            match invoker
                .invoke_value(binding, HookPoint::PostTurn.input_name(), payload)
                .await
            {
                Ok(response) => match validation_verdict(&response) {
                    Some(true) => {}
                    Some(false) => {
                        let reason = format!("result rejected by validator {}", binding.target);
                        return HookChainOutcome {
                            prompt: render_retry_prompt(binding, &reason, Some(&response)),
                            ..HookChainOutcome::deny(reason)
                        };
                    }
                    None => {
                        // Contract confusion, not a real verdict: keep the
                        // generic text — a task-shaped custom prompt must
                        // not mask a broken validator.
                        return HookChainOutcome::deny(format!(
                            "validator {} returned no verdict (expected `valid` or a pipe receipt)",
                            binding.target
                        ));
                    }
                },
                Err(message) => {
                    if let HookOutcome::Deny(reason) = on_error(binding, message) {
                        return HookChainOutcome::deny(reason);
                    }
                }
            }
            continue;
        }
        match invoke(invoker, binding, input.clone()).await {
            HookOutcome::Continue(_) => {}
            HookOutcome::Deny(reason) => {
                return HookChainOutcome {
                    prompt: render_retry_prompt(binding, &reason, None),
                    ..HookChainOutcome::deny(reason)
                };
            }
            HookOutcome::Hold(_) => {} // hold is not a post_turn verb
        }
    }
    HookChainOutcome::default()
}

/// Call one observer's target with the hook input, bounded by `timeout_ms`
/// and resolved by `on_error`. A redelivered step re-runs hooks — they must
/// be idempotent.
async fn invoke(invoker: &dyn HookInvoker, binding: &HookBinding, input: Value) -> HookOutcome {
    let (point, result) = call_value(invoker, binding, input).await;
    settle(&point, binding, result)
}

/// [`invoke`] for a point that has to know of a failure whatever `on_error`
/// says.
pub(super) async fn call_target(
    invoker: &dyn HookInvoker,
    binding: &HookBinding,
    input: Value,
) -> Result<HookOutcome, String> {
    let (_, result) = call_value(invoker, binding, input).await;
    result.map(parse_output)
}

async fn call_value(
    invoker: &dyn HookInvoker,
    binding: &HookBinding,
    input: Value,
) -> (String, Result<Value, String>) {
    let point = input
        .get("point")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let input = match &binding.input {
        Some(paths) => project(&input, paths),
        None => input,
    };
    let result = invoker.invoke_value(binding, &point, input).await;
    (point, result)
}

/// What an observer's `result` means at `point`. A `hold` where nothing can be
/// held is a failed hook: read as `continue` it would let pass what the
/// observer wanted to stop.
fn settle(point: &str, binding: &HookBinding, result: Result<Value, String>) -> HookOutcome {
    let can_hold = || {
        HookPoint::all()
            .any(|p| p.input_name() == point && p.answers().contains(&super::HookAnswer::Hold))
    };
    // The sub-agent would start without what the hook meant to add, and a reply
    // would be shown as it is although the hook meant to change it.
    let text = if point == HookPoint::PreSubagent.input_name() {
        Some("append_task")
    } else if point == HookPoint::PreMessageShown.input_name() {
        Some("text")
    } else if point == HookPoint::PostCallRefused.input_name() {
        Some("note")
    } else {
        None
    };
    let lost = text.filter(|text| {
        result.as_ref().is_ok_and(|answer| {
            let given = answer.get("mutations").and_then(|given| given.get(text));
            given.is_some_and(|given| !given.is_null() && !given.is_string())
        })
    });
    match result.map(parse_output) {
        Ok(HookOutcome::Hold(_)) if !can_hold() => on_error(
            binding,
            format!("{point} cannot hold: answer `deny` or `continue`"),
        ),
        Ok(HookOutcome::Continue(mutations)) => match lost {
            Some(text) => on_error(binding, format!("`mutations.{text}` must be a string")),
            None => HookOutcome::Continue(mutations),
        },
        Ok(outcome) => outcome,
        Err(message) => on_error(binding, message),
    }
}

/// Hook-input fields every target gets, whatever its `input` paths say.
const ENVELOPE: [&str; 8] = [
    "point",
    "session_id",
    "turn_id",
    "step",
    "depth",
    "metadata",
    "own_namespace",
    "agent_id",
];

/// The envelope of `input` plus the fields `paths` name ([`HookArgs::input`]).
///
/// [`HookArgs::input`]: super::HookArgs::input
fn project(input: &Value, paths: &[String]) -> Value {
    let mut out = Value::Object(Map::new());
    for key in ENVELOPE {
        if let Some(value) = input.get(key) {
            out[key] = value.clone();
        }
    }
    for path in paths {
        let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
        copy_path(input, &mut out, &segments);
    }
    out
}

/// Copy `segments` of `src` into `dst`, creating the objects and lists on the
/// way; a `name[]` segment maps the rest of the path over the list `name`.
fn copy_path(src: &Value, dst: &mut Value, segments: &[&str]) {
    let Some((first, rest)) = segments.split_first() else {
        *dst = src.clone();
        return;
    };
    let (name, each) = match first.strip_suffix("[]") {
        Some(name) => (name, true),
        None => (*first, false),
    };
    let Some(child) = src.get(name) else {
        return;
    };
    if !dst.is_object() {
        *dst = Value::Object(Map::new());
    }
    match (each, child.as_array()) {
        (true, Some(items)) => {
            let slot = &mut dst[name];
            if slot.as_array().map(Vec::len) != Some(items.len()) {
                *slot = Value::Array(vec![Value::Null; items.len()]);
            }
            for (item, out) in items.iter().zip(slot.as_array_mut().into_iter().flatten()) {
                copy_path(item, out, rest);
            }
        }
        (true, None) => {}
        (false, _) => copy_path(child, &mut dst[name], rest),
    }
}

fn on_error(binding: &HookBinding, message: String) -> HookOutcome {
    if binding.fail_closed {
        tracing::warn!(target = %binding.target, %message, "hook failed closed (deny)");
        HookOutcome::Deny(message)
    } else {
        tracing::warn!(target = %binding.target, %message, "hook failed open (skip)");
        HookOutcome::Continue(HookMutations::default())
    }
}

fn parse_output(value: Value) -> HookOutcome {
    if value.is_null() {
        return HookOutcome::Continue(HookMutations::default());
    }
    match value.get("decision").and_then(Value::as_str) {
        Some("deny") => HookOutcome::Deny(
            value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("denied by hook")
                .to_string(),
        ),
        Some("hold") => HookOutcome::Hold(parse_mutations(&value)),
        _ => HookOutcome::Continue(parse_mutations(&value)),
    }
}

/// Parse a hook's `mutations`/`annotations` — shared by the continue and hold
/// branches so a holding hook's rewrites are honored, not dropped.
fn parse_mutations(value: &Value) -> HookMutations {
    let mut muts = HookMutations::default();
    if let Some(m) = value.get("mutations") {
        muts.system_prompt = m
            .get("system_prompt")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(arr) = m.get("append_messages").and_then(Value::as_array) {
            muts.append_messages = arr.clone();
        }
        muts.instructions = m
            .get("instructions")
            .and_then(Value::as_str)
            .map(str::to_string);
        muts.text = m.get("text").and_then(Value::as_str).map(str::to_string);
        muts.append_task = m
            .get("append_task")
            .and_then(Value::as_str)
            .map(str::to_string);
        muts.note = m.get("note").and_then(Value::as_str).map(str::to_string);
        muts.arguments = m.get("arguments").cloned();
        let content = m.get("content").cloned();
        match content.map(serde_json::from_value).transpose() {
            Ok(content) => muts.content = content,
            Err(_) => muts.content_unreadable = true,
        }
        muts.details = m.get("details").cloned();
        muts.is_error = m.get("is_error").and_then(Value::as_bool);
        muts.fs_scope_root = m
            .pointer("/fs_scope/root")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    if let Some(Value::Object(ann)) = value.get("annotations") {
        muts.annotations = ann.clone();
    }
    muts
}

fn merge(into: &mut Map<String, Value>, from: Map<String, Value>) {
    for (k, v) in from {
        into.insert(k, v);
    }
}

/// The prompt with every static `inject_prompt` observer appended in chain
/// order. The turn loop applies it before `context::assemble`, so the budget,
/// the compaction gate and the request all count that text.
pub fn with_static_prompts(
    bindings: &[HookBinding],
    system_prompt: Option<String>,
) -> Option<String> {
    bindings
        .iter()
        .filter_map(|binding| binding.inject_prompt.as_deref())
        .fold(system_prompt, append_prompt)
}

fn append_prompt(base: Option<String>, injected: &str) -> Option<String> {
    Some(match base {
        Some(base) if !base.is_empty() => format!("{base}\n\n{injected}"),
        _ => injected.to_string(),
    })
}

/// The observers a `pre_call` run consults for this called function: the
/// glob-matched chain, cut down to everything AFTER `resume_after` when
/// resuming a released hold — hooks up to and including the holder already
/// ran and mutated the checkpointed arguments, so re-running them would
/// double-apply mutations (and re-hold). The chain resumes after the holder's
/// first matched binding and keeps every later binding, the holder's own
/// included: each is a hook of its own. A later `approval::gate` lets the
/// released call pass because its record is marked approved. If the
/// holder does not observe the point (any more), the safe resume point is
/// unknowable: only `approval::gate` runs, which may not have judged the call,
/// unless one of its own cards held it.
fn chain_slice(
    bindings: Vec<HookBinding>,
    namespace: &str,
    function_id: &str,
    resume_after: Option<&str>,
) -> Vec<HookBinding> {
    let mut matched: Vec<HookBinding> = bindings
        .into_iter()
        .filter(|b| functions_match(b, namespace, function_id))
        .collect();
    let Some(holder) = resume_after else {
        return matched;
    };
    match matched.iter().position(|b| b.target == holder) {
        Some(i) => matched.split_off(i + 1),
        None if super::gate::held_by_gate(holder) => Vec::new(),
        None => {
            matched.retain(|b| b.target == super::APPROVAL_GATE_ID);
            matched
        }
    }
}

/// Whether a pre/post_call observer's `functions` globs match the called
/// function in `namespace` (no `functions` filter → all calls), under either
/// id of a sandbox operation. A `<namespace>/<glob>` entry holds only in that
/// namespace; a bare glob holds in every one.
pub(super) fn functions_match(binding: &HookBinding, namespace: &str, function_id: &str) -> bool {
    let Some(globs) = binding
        .functions
        .as_deref()
        .filter(|globs| !globs.is_empty())
    else {
        return true;
    };
    let ids: Vec<String> = globs
        .iter()
        .filter_map(|glob| {
            // A stray `/` (`/shell::*`, `//shell::*`, `laptop//shell::*`) is an
            // empty qualifier, never part of an id.
            let (qualifier, id) =
                crate::policy::split_namespace_pattern(glob.trim_start_matches('/'));
            let stray_slash = glob.starts_with('/') || id.starts_with('/');
            let qualifier = if stray_slash { Some("") } else { qualifier };
            match (qualifier, id.trim_start_matches('/')) {
                // A qualifier with no id compiles to a glob that matches no id (a policy
                // rejects it); with no error path here it reads as `*` in every namespace.
                (Some(_), "") => {
                    warn_filter_once(
                        glob,
                        "names a namespace but no function id; reading it as `*`, which matches every call in every namespace",
                    );
                    Some("*".to_string())
                }
                // No error path here, so a glob or empty qualifier (approval-gate
                // rejects both) reads as bare rather than silently skipping the guard.
                (Some(qualifier), id)
                    if qualifier.is_empty() || qualifier.contains(['*', '?', '[', '{']) =>
                {
                    warn_filter_once(
                        glob,
                        "namespace qualifier must be a plain namespace; reading it as bare, which matches every namespace",
                    );
                    Some(id.to_string())
                }
                (Some(qualifier), _) if qualifier != namespace => None,
                (_, id) => Some(id.to_string()),
            }
        })
        .collect();
    // An empty list reads as "no filter" in `globs_match`.
    if ids.is_empty() {
        return false;
    }
    let ids = Some(ids.as_slice());
    if globs_match(ids, function_id)
        || crate::policy::sandbox_op_aliases(function_id)
            .iter()
            .any(|alias| globs_match(ids, alias))
    {
        return true;
    }
    let old = crate::policy::old_mesh_spellings(namespace, function_id)
        .iter()
        .any(|spelling| globs_match(ids, spelling));
    if old {
        warn_filter_once(
            &binding.target,
            "matched a call by its old mesh spelling; write <namespace>/<pattern>",
        );
    }
    old
}

/// Logs a malformed binding filter entry, once per entry.
fn warn_filter_once(glob: &str, problem: &str) {
    static WARNED: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let mut warned = WARNED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if warned.insert(glob.to_string()) {
        tracing::warn!(
            pattern = %glob,
            "hook binding filter: {problem}"
        );
    }
}

/// Whether an observer's `sessions` globs match the turn's session (no
/// filter → every session).
pub(super) fn sessions_match(binding: &HookBinding, session_id: &str) -> bool {
    globs_match(binding.sessions.as_deref(), session_id)
}

fn globs_match(globs: Option<&[String]>, candidate: &str) -> bool {
    match globs {
        // No filter, and an empty filter, both mean "every session".
        None | Some([]) => true,
        Some(globs) => {
            let mut builder = GlobSetBuilder::new();
            for g in globs {
                if let Ok(glob) = Glob::new(g) {
                    builder.add(glob);
                }
            }
            builder
                .build()
                .map(|set| set.is_match(candidate))
                .unwrap_or(false)
        }
    }
}

/// A `post_turn` denial: `reason` goes into logs and the failure record;
/// `prompt`, when the observer set `retry_prompt`, is the corrective message
/// sent to the model VERBATIM instead of the generic wrapper.
pub struct PostTurnDeny {
    pub reason: String,
    pub prompt: Option<String>,
}

/// Render an observer's `retry_prompt`: `{reason}` = the deny reason,
/// `{value}` = the validator's measured value (fp::pipe receipt
/// `value_preview`; empty when unavailable).
fn render_retry_prompt(
    binding: &HookBinding,
    reason: &str,
    response: Option<&Value>,
) -> Option<String> {
    let template = binding.retry_prompt.as_deref()?;
    let value = response
        .and_then(|r| r.get("value_preview"))
        .and_then(Value::as_str)
        .unwrap_or("");
    Some(
        template
            .replace("{reason}", reason)
            .replace("{value}", value),
    )
}

/// Template-mode verdict: `{ valid: bool }` is authoritative. An fp::pipe
/// receipt (recognised by its `steps` array) is invalid iff a failed
/// fp::when guard short-circuited it — the receipt OMITS `short_circuited`
/// on a full run (`skip_serializing_if`), so absence on a receipt = valid.
fn validation_verdict(response: &Value) -> Option<bool> {
    if let Some(b) = response.get("valid").and_then(Value::as_bool) {
        return Some(b);
    }
    if let Some(sc) = response.get("short_circuited").and_then(Value::as_bool) {
        return Some(!sc);
    }
    if response.get("steps").map(Value::is_array).unwrap_or(false) {
        return Some(true); // pipe receipt, no short-circuit flag = full run
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn null_and_missing_decision_are_continue() {
        assert!(matches!(
            parse_output(Value::Null),
            HookOutcome::Continue(_)
        ));
        assert!(matches!(
            parse_output(json!({ "mutations": { "system_prompt": "x" } })),
            HookOutcome::Continue(_)
        ));
    }

    #[test]
    fn static_prompt_injection_appends_without_a_leading_separator() {
        assert_eq!(
            append_prompt(Some("base".into()), "guidance").as_deref(),
            Some("base\n\nguidance")
        );
        assert_eq!(append_prompt(None, "guidance").as_deref(), Some("guidance"));
    }

    #[test]
    fn deny_and_hold_parse() {
        match parse_output(json!({ "decision": "deny", "reason": "nope" })) {
            HookOutcome::Deny(r) => assert_eq!(r, "nope"),
            _ => panic!("expected deny"),
        }
        match parse_output(json!({ "decision": "hold" })) {
            HookOutcome::Hold(m) => assert!(m.arguments.is_none()),
            _ => panic!("expected hold"),
        }
        // Legacy hooks may still send pending_timeout_ms; it is ignored.
        assert!(matches!(
            parse_output(json!({ "decision": "hold", "pending_timeout_ms": 1000 })),
            HookOutcome::Hold(_)
        ));
    }

    #[test]
    fn hold_keeps_mutations_and_annotations() {
        let out = parse_output(json!({
            "decision": "hold",
            "mutations": { "arguments": { "value": "expected+approved" } },
            "annotations": { "approved_by": "gate" }
        }));
        match out {
            HookOutcome::Hold(m) => {
                assert_eq!(m.arguments, Some(json!({ "value": "expected+approved" })));
                assert_eq!(m.annotations.get("approved_by"), Some(&json!("gate")));
            }
            _ => panic!("expected hold"),
        }
    }

    #[test]
    fn continue_mutations_parse() {
        let out = parse_output(json!({
            "decision": "continue",
            "mutations": {
                "arguments": { "x": 1 },
                "content": [{ "type": "text", "text": "redacted" }],
                "is_error": true
            },
            "annotations": { "approved_by": "u_1" }
        }));
        match out {
            HookOutcome::Continue(m) => {
                assert_eq!(m.arguments, Some(json!({ "x": 1 })));
                assert!(m.content.is_some());
                assert_eq!(m.is_error, Some(true));
                assert_eq!(m.annotations.get("approved_by"), Some(&json!("u_1")));
            }
            _ => panic!("expected continue"),
        }
    }

    fn binding(target: &str, priority: i64) -> HookBinding {
        HookBinding {
            observer_id: format!("obs-{target}"),
            target: target.into(),
            inject_prompt: None,
            functions: Some(vec!["shell::*".into()]),
            sessions: None,
            payload: None,
            result_into: None,
            retry_prompt: None,
            priority,
            timeout_ms: 5000,
            fail_closed: true,
            input: None,
            version: None,
        }
    }

    #[test]
    fn pre_turn_session_scope_uses_the_same_globs_as_post_turn() {
        let mut scoped = binding("snapshot", 0);
        scoped.sessions = Some(vec!["console-123".into(), "job-*".into()]);

        assert!(sessions_match(&scoped, "console-123"));
        assert!(sessions_match(&scoped, "job-9"));
        assert!(!sessions_match(&scoped, "console-456"));
    }

    fn ids(bindings: &[HookBinding]) -> Vec<&str> {
        bindings.iter().map(|b| b.target.as_str()).collect()
    }

    #[test]
    fn chain_slice_without_resume_runs_the_matched_chain() {
        let chain = vec![binding("mutate", 10), binding("gate", 20)];
        assert_eq!(
            ids(&chain_slice(chain, "default", "shell::run", None)),
            vec!["mutate", "gate"]
        );
    }

    #[test]
    fn chain_slice_resumes_after_the_holder() {
        let chain = vec![
            binding("mutate", 10),
            binding("gate", 20),
            binding("audit", 30),
        ];
        // The mutator and the holder already ran — only `audit` remains.
        assert_eq!(
            ids(&chain_slice(
                chain.clone(),
                "default",
                "shell::run",
                Some("gate")
            )),
            vec!["audit"]
        );
        // Holder last in the chain → nothing remains.
        assert!(chain_slice(chain, "default", "shell::run", Some("audit")).is_empty());
    }

    #[test]
    fn chain_slice_keeps_later_bindings_of_the_holder() {
        let chain = vec![
            binding("mutate", 10),
            binding("gate", 20),
            binding("gate", 20),
            binding("audit", 30),
        ];
        assert_eq!(
            ids(&chain_slice(chain, "default", "shell::run", Some("gate"))),
            vec!["gate", "audit"]
        );
    }

    #[test]
    fn chain_slice_resumes_after_the_first_holder_and_keeps_later_gates() {
        let mut later_gate = binding("gate", 30);
        later_gate.functions = Some(vec!["shell::run".into()]);
        let chain = vec![binding("gate", 10), binding("mutate", 20), later_gate];
        assert_eq!(
            ids(&chain_slice(chain, "default", "shell::run", Some("gate"))),
            vec!["mutate", "gate"]
        );
    }

    #[test]
    fn chain_slice_counts_only_holder_bindings_that_match_the_call() {
        let mut fs_gate = binding("gate", 20);
        fs_gate.functions = Some(vec!["fs::*".into()]);
        let chain = vec![binding("gate", 10), fs_gate, binding("audit", 30)];
        assert_eq!(
            ids(&chain_slice(chain, "default", "shell::run", Some("gate"))),
            vec!["audit"]
        );
    }

    #[test]
    fn chain_slice_runs_nothing_when_the_holder_was_unbound() {
        let chain = vec![binding("mutate", 10), binding("audit", 30)];
        assert!(chain_slice(chain, "default", "shell::run", Some("gone")).is_empty());
    }

    #[test]
    fn chain_slice_keeps_only_the_approval_gate_when_the_holder_was_unbound() {
        use crate::filesystem_scope::FILESYSTEM_ACCESS_WATCH_ID;
        use crate::hooks::APPROVAL_GATE_ID;
        let left = |holder| {
            let gate = binding(APPROVAL_GATE_ID, 20);
            let chain = vec![binding("mutate", 10), gate, binding("audit", 30)];
            chain_slice(chain, "default", "shell::run", Some(holder))
        };
        assert_eq!(ids(&left("gone")), [APPROVAL_GATE_ID]);
        // It holds a call after the run the gate let it have.
        assert!(left(FILESYSTEM_ACCESS_WATCH_ID).is_empty());
    }

    #[test]
    fn chain_slice_positions_by_the_glob_matched_chain() {
        // A holder bound to a different target never matches; the released
        // call's matched chain decides the resume point.
        let mut other = binding("gate", 20);
        other.functions = Some(vec!["fs::*".into()]);
        let chain = vec![binding("mutate", 10), other, binding("audit", 30)];
        assert!(chain_slice(chain, "default", "shell::run", Some("gate")).is_empty());
    }

    #[test]
    fn retry_prompt_renders_placeholders() {
        let mut b = binding("check", 0);
        b.retry_prompt = Some("Only {value} rows so far ({reason}). Insert more.".into());
        let receipt = json!({ "steps": [], "short_circuited": true, "value_preview": "4" });
        assert_eq!(
            render_retry_prompt(&b, "rejected", Some(&receipt)).unwrap(),
            "Only 4 rows so far (rejected). Insert more."
        );
        // Envelope mode has no receipt: {value} renders empty.
        assert_eq!(
            render_retry_prompt(&b, "rejected", None).unwrap(),
            "Only  rows so far (rejected). Insert more."
        );
        // No template → no override.
        assert!(render_retry_prompt(&binding("check", 0), "r", None).is_none());
    }

    #[test]
    fn validation_verdict_reads_valid_then_pipe_receipt() {
        // Explicit verdict is authoritative.
        assert_eq!(validation_verdict(&json!({ "valid": true })), Some(true));
        assert_eq!(validation_verdict(&json!({ "valid": false })), Some(false));
        // fp::pipe receipt: a failed fp::when guard short-circuits = invalid.
        assert_eq!(
            validation_verdict(&json!({ "short_circuited": true })),
            Some(false)
        );
        // Full-run receipt OMITS short_circuited (skip_serializing_if) —
        // the steps array alone must read as valid (live bug: a validated
        // turn looped to budget exhaustion on exactly this shape).
        assert_eq!(
            validation_verdict(
                &json!({ "steps": [{ "function": "fp::when" }], "value_preview": "18" })
            ),
            Some(true)
        );
        // `valid` wins over a receipt carrying both.
        assert_eq!(
            validation_verdict(&json!({ "valid": false, "short_circuited": false })),
            Some(false)
        );
        // No verdict at all.
        assert_eq!(validation_verdict(&json!({ "ok": 1 })), None);
        assert_eq!(validation_verdict(&Value::Null), None);
    }

    #[test]
    fn functions_filter_matches_globs() {
        let binding = binding("gate", 0);
        assert!(functions_match(&binding, "default", "shell::run"));
        assert!(!functions_match(&binding, "default", "fs::read"));

        let all = HookBinding {
            functions: None,
            ..binding
        };
        assert!(functions_match(&all, "default", "anything"));
    }

    // A guard on one id of a sandbox op must not be skipped through the other.
    #[test]
    fn functions_filter_covers_both_ids_of_a_sandbox_op() {
        let on_router = HookBinding {
            functions: Some(vec!["sandbox::exec".into()]),
            ..binding("gate", 0)
        };
        assert!(functions_match(&on_router, "default", "sandbox::exec"));
        assert!(functions_match(
            &on_router,
            "default",
            "sandbox-libkrun::exec"
        ));
        assert!(!functions_match(
            &on_router,
            "default",
            "sandbox-libkrun::fs::rm"
        ));
        assert!(!functions_match(&on_router, "default", "shell::exec"));

        let on_adapter = HookBinding {
            functions: Some(vec!["sandbox-libkrun::fs::*".into()]),
            ..binding("gate", 0)
        };
        assert!(functions_match(&on_adapter, "default", "sandbox::fs::read"));
        assert!(!functions_match(&on_adapter, "default", "sandbox::exec"));
    }

    #[test]
    fn call_hook_input_names_the_call_namespace_and_the_own_namespace() {
        use crate::clients::engine::own_namespace;
        let hooks = HookRegistry::new(Arc::new(IIIClient::new("ws://127.0.0.1:0")));
        let record = crate::types::turn::tests::record();
        let input = hooks.call_hook_input(
            HookPoint::PreCall,
            &record,
            0,
            "c_1",
            "shell::exec",
            "laptop",
            &json!({ "cmd": "ls" }),
        );
        assert_eq!(
            input["call"],
            json!({ "id": "c_1", "function_id": "shell::exec", "namespace": "laptop",
                "implicit_namespace": own_namespace(), "arguments": { "cmd": "ls" } })
        );
        let pinned = hooks.call_hook_input(
            HookPoint::PreCall,
            &record,
            0,
            "c_2",
            "configuration::get",
            "default",
            &json!({}),
        );
        assert_eq!(pinned["call"]["implicit_namespace"], "default");
        for point in HookPoint::all() {
            assert_eq!(
                project(&hooks.envelope(point, &record, 0), &[])["own_namespace"],
                json!(own_namespace()),
                "{point:?}"
            );
        }
    }

    /// Every envelope, and the input static injections are selected against,
    /// names the session's profile (`input.agent_id`), and only when it runs
    /// as one.
    #[test]
    fn the_envelope_names_the_profile_the_session_runs_as() {
        let hooks = HookRegistry::new(Arc::new(IIIClient::new("ws://127.0.0.1:0")));
        let mut record = crate::types::turn::tests::record();
        for point in HookPoint::all() {
            let envelope = project(&hooks.envelope(point, &record, 0), &[]);
            assert!(envelope.get("agent_id").is_none(), "{point:?}");
        }
        assert!(
            hooks
                .static_injection_input(&record, 0)
                .get("agent_id")
                .is_none()
        );
        record.options.agent = Some(crate::types::turn::AgentIdentity {
            id: "workflow".into(),
            name: Some("Workflow".into()),
            icon: None,
            color: None,
            functions_policy: None,
        });
        for point in HookPoint::all() {
            let envelope = project(&hooks.envelope(point, &record, 0), &[]);
            assert_eq!(envelope["agent_id"], "workflow", "{point:?}");
        }
        assert_eq!(
            hooks.static_injection_input(&record, 0)["agent_id"],
            "workflow"
        );
    }

    #[test]
    fn functions_filter_reads_the_namespace_qualifier() {
        let on_laptop = HookBinding {
            functions: Some(vec!["laptop/shell::*".into()]),
            ..binding("gate", 0)
        };
        assert!(functions_match(&on_laptop, "laptop", "shell::exec"));
        assert!(!functions_match(&on_laptop, "desk", "shell::exec"));
        assert!(functions_match(&binding("gate", 0), "desk", "shell::exec"));
    }

    #[test]
    fn an_old_mesh_spelling_still_fires_a_binding() {
        let own = crate::clients::engine::resolve_namespace("shell::exec", None);
        let gate = |glob: &str| HookBinding {
            functions: Some(vec![glob.into()]),
            ..binding("gate", 0)
        };
        let on_laptop = gate("laptop::shell::*");
        assert!(functions_match(&on_laptop, "laptop", "shell::exec"));
        assert!(!functions_match(&on_laptop, "desk", "shell::exec"));
        let on_peers = gate("peer::*");
        assert!(functions_match(&on_peers, "desk", "shell::exec"));
        assert!(!functions_match(&on_peers, "hub", "shell::exec"));
        let on_hub = gate("hub::shell::*");
        assert!(functions_match(&on_hub, "hub", "shell::exec"));
        for binding in [on_laptop, on_peers, on_hub] {
            assert!(!functions_match(&binding, &own, "shell::exec"));
        }
    }

    #[test]
    fn a_glob_or_empty_namespace_qualifier_reads_as_bare() {
        for glob in [
            "*/shell::*",
            "lap*/shell::*",
            "{a,b}/shell::*",
            "/shell::*",
            "//shell::*",
            "/laptop/shell::*",
            "laptop//shell::*",
        ] {
            let gate = HookBinding {
                functions: Some(vec![glob.into()]),
                ..binding("gate", 0)
            };
            assert!(functions_match(&gate, "desk", "shell::exec"), "{glob}");
            assert!(!functions_match(&gate, "desk", "fs::read"), "{glob}");
        }
        for glob in ["laptop/", "*/", "/", "//", "laptop//"] {
            let gate = HookBinding {
                functions: Some(vec![glob.into()]),
                ..binding("gate", 0)
            };
            assert!(functions_match(&gate, "desk", "fs::read"), "{glob}");
        }
        // A `//` inside the id part keeps its qualifier.
        let qualified = HookBinding {
            functions: Some(vec!["laptop/api::get//x".into()]),
            ..binding("gate", 0)
        };
        assert!(functions_match(&qualified, "laptop", "api::get//x"));
        assert!(!functions_match(&qualified, "desk", "api::get//x"));
    }

    /// A scripted invoker: each target answers from the map, and every call
    /// is recorded with the input it received.
    struct Scripted {
        answers: HashMap<String, Result<Value, String>>,
        calls: std::sync::Mutex<Vec<(String, Value)>>,
    }

    impl Scripted {
        fn new(answers: &[(&str, Result<Value, String>)]) -> Self {
            Self {
                answers: answers
                    .iter()
                    .map(|(target, answer)| (target.to_string(), answer.clone()))
                    .collect(),
                calls: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<(String, Value)> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl HookInvoker for Scripted {
        async fn invoke_value(
            &self,
            binding: &HookBinding,
            _point: &str,
            payload: Value,
        ) -> Result<Value, String> {
            self.calls
                .lock()
                .unwrap()
                .push((binding.target.clone(), payload));
            self.answers
                .get(&binding.target)
                .cloned()
                .unwrap_or(Ok(Value::Null))
        }
    }

    fn call_input(function_id: &str, arguments: Value) -> Value {
        json!({
            "point": "pre_call",
            "session_id": "s_1",
            "turn_id": "t_1",
            "step": 0,
            "depth": 0,
            "call": { "id": "c_1", "function_id": function_id, "arguments": arguments },
        })
    }

    #[tokio::test]
    async fn a_hold_where_nothing_can_be_held_is_a_failed_hook() {
        let invoker = Scripted::new(&[("wait", Ok(json!({ "decision": "hold" })))]);
        for point in HookPoint::all() {
            let holds = point.answers().contains(&super::super::HookAnswer::Hold);
            let denies = point.answers().contains(&super::super::HookAnswer::Deny);
            for fail_closed in [true, false] {
                let observer = HookBinding {
                    functions: None,
                    fail_closed,
                    ..binding("wait", 0)
                };
                let input = json!({
                    "point": point.input_name(), "session_id": "s_1",
                    "call": { "id": "c_1", "function_id": "shell::exec", "arguments": {} },
                    "calls": [{ "namespace": "default", "function_id": "shell::exec" }],
                });
                let outcome = run_chain(point, &invoker, vec![observer], input).await;
                let expected = match (holds, denies && fail_closed) {
                    (true, _) => ChainDecision::Hold,
                    (_, true) => ChainDecision::Deny,
                    _ => ChainDecision::Continue,
                };
                assert_eq!(outcome.decision, expected, "{point:?} {fail_closed}");
                if expected == ChainDecision::Deny {
                    let reason = outcome.reason.unwrap();
                    assert!(reason.contains("cannot hold"), "{point:?}: {reason}");
                }
            }
        }
    }

    /// `functions` globs select the batches with at least one matching call.
    #[tokio::test]
    async fn a_batch_asks_only_the_hooks_that_match_one_of_its_calls() {
        let invoker = Scripted::new(&[]);
        let on = |target: &str, functions: Option<&str>| HookBinding {
            functions: functions.map(|glob| vec![glob.to_string()]),
            ..binding(target, 0)
        };
        let observers = ordered(vec![
            on("any", None),
            on("lint", Some("coder::*")),
            on("mail", Some("email::*")),
        ]);
        let call = |id: &str| json!({ "namespace": "default", "function_id": id });
        let input = json!({ "point": "post_call_batch", "session_id": "s_1",
            "calls": [call("shell::exec"), call("coder::write"), call("coder::write")] });
        run_chain(HookPoint::PostCallBatch, &invoker, observers, input).await;
        assert_eq!(ids_of(&invoker.calls()), vec!["any", "lint"]);

        // The same choice when they run out of time: `mail` did not have to
        // judge these calls.
        let ran = [("default", "shell::exec"), ("default", "coder::write")];
        assert!(concerns(&on("lint", Some("coder::*")), &ran));
        assert!(!concerns(&on("mail", Some("email::*")), &ran));
    }

    /// Prevents: a hook's words read as the refusal's own, a hook that is not
    /// asked about this function heard, and one that fails taken for a note.
    #[tokio::test]
    async fn a_note_on_a_refused_call_stands_under_its_hooks_name() {
        let says = |note: Value| Ok(json!({ "mutations": { "note": note } }));
        let long = "x".repeat(NOTE_CHARS + 1);
        let invoker = Scripted::new(&[
            ("tips", says(json!(" Ask for a draft first. "))),
            ("empty", says(json!("  "))),
            ("odd", says(json!(7))),
            ("deny", Ok(json!({ "decision": "deny", "reason": "No." }))),
            ("broken", Err("down".into())),
            ("mail", says(json!("Not about this call."))),
            ("long", says(json!(long))),
        ]);
        let on = |target: &str, functions: Option<&str>| HookBinding {
            functions: functions.map(|glob| vec![glob.to_string()]),
            ..binding(target, 0)
        };
        let ask = |observers: Vec<HookBinding>| {
            let mut input = call_input("shell::exec", json!({}));
            input["point"] = json!("post_call_refused");
            run_chain(HookPoint::PostCallRefused, &invoker, observers, input)
        };
        let quiet = ["empty", "odd", "deny", "broken"].map(|target| on(target, None));
        assert_eq!(ask(quiet.to_vec()).await, HookChainOutcome::default());

        let mut observers = vec![on("tips", None), on("mail", Some("email::*"))];
        observers.extend(quiet);
        observers.push(on("long", Some("shell::*")));
        let outcome = ask(observers).await;
        assert_eq!(outcome.decision, ChainDecision::Continue);
        let short = "x".repeat(NOTE_CHARS);
        assert_eq!(
            outcome.note,
            Some(format!(
                "Note from the hook `tips`: Ask for a draft first.\n\nNote from the hook `long`: {short}"
            ))
        );
    }

    #[tokio::test]
    async fn delivery_chain_keeps_identical_observers() {
        let invoker = Scripted::new(&[("audit", Ok(json!({ "decision": "continue" })))]);
        let first = binding("audit", 0);
        let second = HookBinding {
            observer_id: "obs-audit-again".into(),
            ..first.clone()
        };
        let outcome = run_chain(
            HookPoint::PreCall,
            &invoker,
            ordered(vec![first, second]),
            call_input("shell::exec", json!({})),
        )
        .await;
        assert_eq!(outcome.decision, ChainDecision::Continue);
        assert_eq!(ids_of(&invoker.calls()), vec!["audit", "audit"]);
    }

    #[tokio::test]
    async fn a_pre_call_hook_on_one_namespace_skips_calls_in_another() {
        let invoker = Scripted::new(&[("gate", Ok(json!({ "decision": "deny", "reason": "no" })))]);
        let chain = || {
            vec![HookBinding {
                functions: Some(vec!["laptop/shell::*".into()]),
                ..binding("gate", 0)
            }]
        };
        let mut input = call_input("shell::exec", json!({}));
        input["call"]["namespace"] = json!("desk");
        assert_eq!(
            run_chain(HookPoint::PreCall, &invoker, chain(), input.clone())
                .await
                .decision,
            ChainDecision::Continue
        );
        input["call"]["namespace"] = json!("laptop");
        assert_eq!(
            run_chain(HookPoint::PreCall, &invoker, chain(), input)
                .await
                .decision,
            ChainDecision::Deny
        );
    }

    /// Each hook sees the arguments as the previous one left them, and the
    /// first hold returns the holder with the arguments up to and including
    /// its own rewrite.
    #[tokio::test]
    async fn pre_call_chains_mutations_and_stops_at_the_first_hold() {
        let invoker = Scripted::new(&[
            (
                "mutate",
                Ok(json!({ "mutations": { "arguments": { "x": 2 } } })),
            ),
            (
                "gate",
                Ok(json!({
                    "decision": "hold",
                    "mutations": { "arguments": { "x": 3 } },
                    "annotations": { "held": true }
                })),
            ),
            ("audit", Ok(Value::Null)),
        ]);
        let chain = vec![
            binding("mutate", 10),
            binding("gate", 20),
            binding("audit", 30),
        ];
        let outcome = run_chain(
            HookPoint::PreCall,
            &invoker,
            chain,
            call_input("shell::run", json!({ "x": 1 })),
        )
        .await;
        assert_eq!(outcome.decision, ChainDecision::Hold);
        assert_eq!(outcome.held_by.as_deref(), Some("gate"));
        assert_eq!(outcome.arguments, Some(json!({ "x": 3 })));
        assert_eq!(outcome.annotations.get("held"), Some(&json!(true)));
        let calls = invoker.calls();
        assert_eq!(calls.len(), 2, "audit never runs after the hold");
        assert_eq!(calls[1].1["call"]["arguments"], json!({ "x": 2 }));
    }

    /// The pre_call `call` carries the wrapper's description only when given.
    #[test]
    fn pre_call_call_carries_the_description_when_given() {
        let call =
            json!({ "id": "c_1", "function_id": "workflow::start", "arguments": { "x": 1 } });
        assert_eq!(
            with_description(call.clone(), Some("Writing tests")),
            json!({
                "id": "c_1",
                "function_id": "workflow::start",
                "arguments": { "x": 1 },
                "description": "Writing tests",
            })
        );
        assert!(with_description(call, None).get("description").is_none());
    }

    /// A released hold resumes after the holder, and the resume marker never
    /// reaches a target.
    #[tokio::test]
    async fn a_released_pre_call_resumes_after_its_holder() {
        let invoker = Scripted::new(&[]);
        let chain = vec![
            binding("mutate", 10),
            binding("gate", 20),
            binding("audit", 30),
        ];
        let mut input = call_input("shell::run", json!({ "x": 3 }));
        input[RESUME_AFTER] = json!("gate");
        let outcome = run_chain(HookPoint::PreCall, &invoker, chain, input).await;
        assert_eq!(outcome.decision, ChainDecision::Continue);
        let calls = invoker.calls();
        assert_eq!(ids_of(&calls), vec!["audit"]);
        assert!(calls[0].1.get(RESUME_AFTER).is_none());
    }

    /// A failing fail-closed hook denies; a failing fail-open one is skipped.
    #[tokio::test]
    async fn on_error_decides_what_a_failed_hook_means() {
        let invoker = Scripted::new(&[("broken", Err("hook broken failed: OVERFLOW".into()))]);
        let closed = run_chain(
            HookPoint::PreCall,
            &invoker,
            vec![binding("broken", 0)],
            call_input("shell::run", json!({})),
        )
        .await;
        assert_eq!(closed.decision, ChainDecision::Deny);
        assert!(closed.reason.unwrap().contains("OVERFLOW"));

        let mut open = binding("broken", 0);
        open.fail_closed = false;
        let skipped = run_chain(
            HookPoint::PreCall,
            &invoker,
            vec![open],
            call_input("shell::run", json!({})),
        )
        .await;
        assert_eq!(skipped.decision, ChainDecision::Continue);
    }

    /// Observers whose `functions` globs miss the called function, or whose
    /// `sessions` globs miss the session, are not called.
    #[tokio::test]
    async fn the_chain_consults_only_matching_observers() {
        let invoker = Scripted::new(&[]);
        let mut other_session = binding("elsewhere", 0);
        other_session.sessions = Some(vec!["s_2".into()]);
        let mut fs_only = binding("fs", 0);
        fs_only.functions = Some(vec!["fs::*".into()]);
        run_chain(
            HookPoint::PreCall,
            &invoker,
            vec![binding("shell", 0), other_session, fs_only],
            call_input("shell::run", json!({})),
        )
        .await;
        assert_eq!(ids_of(&invoker.calls()), vec!["shell"]);
    }

    /// pre_generate: each hook sees the prompt as the previous left it; a
    /// static `inject_prompt` observer is never called.
    #[tokio::test]
    async fn pre_generate_threads_the_prompt_and_skips_static_injections() {
        let invoker = Scripted::new(&[
            (
                "first",
                Ok(json!({ "mutations": { "system_prompt": "base + first",
                    "append_messages": [{ "role": "user", "content": "m1" }] } })),
            ),
            ("second", Ok(Value::Null)),
        ]);
        let mut static_one = binding("static", 0);
        static_one.inject_prompt = Some("guidance".into());
        let input = json!({
            "point": "pre_generate",
            "session_id": "s_1",
            "generate": { "system_prompt": "base", "messages": [] },
        });
        let outcome = run_chain(
            HookPoint::PreGenerate,
            &invoker,
            vec![static_one, binding("first", 1), binding("second", 2)],
            input,
        )
        .await;
        assert_eq!(outcome.system_prompt.as_deref(), Some("base + first"));
        assert_eq!(outcome.append_messages.len(), 1);
        let calls = invoker.calls();
        assert_eq!(ids_of(&calls), vec!["first", "second"]);
        assert_eq!(
            calls[1].1["generate"]["system_prompt"],
            json!("base + first")
        );
        assert_eq!(
            calls[1].1["generate"]["messages"].as_array().unwrap().len(),
            1
        );
    }

    /// A target that lists its `input` gets the envelope and those fields
    /// only; the chain still threads its mutation to the next target.
    #[tokio::test]
    async fn pre_generate_sends_a_target_only_the_input_it_lists() {
        let invoker = Scripted::new(&[(
            "guidance",
            Ok(json!({ "mutations": { "system_prompt": "base + guidance" } })),
        )]);
        let mut guidance = binding("guidance", 0);
        guidance.input = Some(vec![
            "generate.system_prompt".into(),
            "generate.tools[].name".into(),
            "generate.absent".into(),
        ]);
        let input = json!({
            "point": "pre_generate", "session_id": "s_1", "turn_id": "t_1", "step": 2, "depth": 0,
            "generate": {
                "system_prompt": "base",
                "messages": [{ "role": "user", "content": "hi" }],
                "tools": [{ "name": "a", "parameters": { "type": "object" } }, { "name": "b" }],
                "model": "m",
            },
        });
        let outcome = run_chain(
            HookPoint::PreGenerate,
            &invoker,
            vec![guidance, binding("full", 1)],
            input,
        )
        .await;
        let calls = invoker.calls();
        assert_eq!(
            calls[0].1,
            json!({
                "point": "pre_generate", "session_id": "s_1", "turn_id": "t_1", "step": 2, "depth": 0,
                "generate": { "system_prompt": "base", "tools": [{ "name": "a" }, { "name": "b" }] },
            })
        );
        assert_eq!(
            calls[1].1["generate"]["system_prompt"],
            json!("base + guidance")
        );
        assert_eq!(
            calls[1].1["generate"]["messages"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            calls[1].1["generate"]["tools"][0]["parameters"]["type"],
            json!("object")
        );
        assert_eq!(outcome.system_prompt.as_deref(), Some("base + guidance"));
    }

    /// post_turn template mode sends the template with the result injected,
    /// and a denying receipt carries the observer's retry prompt.
    #[tokio::test]
    async fn post_turn_template_validators_answer_with_a_verdict() {
        let invoker = Scripted::new(&[(
            "fp::pipe",
            Ok(json!({ "steps": [], "short_circuited": true, "value_preview": "4" })),
        )]);
        let mut validator = binding("fp::pipe", 0);
        validator.functions = None;
        validator.payload = Some(json!({ "steps": [] }));
        validator.retry_prompt = Some("Only {value} rows.".into());
        let input = json!({ "point": "post_turn", "session_id": "s_1", "result": { "rows": 4 } });
        let outcome = run_chain(HookPoint::PostTurn, &invoker, vec![validator], input).await;
        assert_eq!(outcome.decision, ChainDecision::Deny);
        assert_eq!(outcome.prompt.as_deref(), Some("Only 4 rows."));
        assert_eq!(invoker.calls()[0].1["value"], json!({ "rows": 4 }));
    }

    /// A validator is a call an observer delivers: it changes nothing that only
    /// a person changes, whether the template says it or the turn's result, and
    /// writes no file, since it carries no folder.
    #[tokio::test]
    async fn a_validator_changes_nothing_that_only_a_person_changes() {
        let gate = json!({ "id": "default-approval-gate", "value": {} });
        let file = json!({ "files": [{ "path": "a.md", "content": "x" }] });
        let (empty, pipe) = (json!({}), json!({ "through": [] }));
        let scope = json!(["approval_settings", "s_1", {}]);
        for (target, template, into, result, called) in [
            ("configuration::set", Some(&gate), "/value", &empty, 0),
            ("configuration::set", Some(&empty), "", &gate, 0),
            ("state::set", Some(&empty), "", &scope, 0),
            ("queue::replace", Some(&empty), "/changes", &json!([]), 0),
            ("queue::discard", Some(&empty), "/value", &empty, 1),
            ("session::append", None, "/value", &empty, 0),
            ("session::get", None, "/value", &empty, 1),
            ("coder::create-file", Some(&file), "/value", &empty, 0),
            ("fp::pipe", Some(&pipe), "", &json!([[]]), 0),
            ("fp::pipe", Some(&pipe), "/value", &json!([]), 1),
            // The hook input names the session and the turn: all a revert needs.
            ("shell::turns::revert", None, "/value", &empty, 0),
            ("shell::turns::get", None, "/value", &empty, 1),
        ] {
            let invoker = Scripted::new(&[]);
            let mut validator = binding(target, 0);
            validator.functions = None;
            validator.payload = template.cloned();
            validator.result_into = Some(into.into());
            let input = json!({ "point": "post_turn", "session_id": "s_1", "turn_id": "t_1", "result": result });
            let outcome = run_chain(HookPoint::PostTurn, &invoker, vec![validator], input).await;
            assert_eq!(invoker.calls().len(), called, "{target}");
            let reason = outcome.reason.unwrap_or_default();
            assert_eq!(
                reason.contains("was not called"),
                called == 0,
                "{target}: {reason}"
            );
        }
    }

    fn ids_of(calls: &[(String, Value)]) -> Vec<&str> {
        calls.iter().map(|(target, _)| target.as_str()).collect()
    }

    /// The post_call chain for a call to `function_id`, every target in
    /// `targets` observing all calls.
    async fn post_call_chain(
        invoker: &Scripted,
        function_id: &str,
        targets: &[&str],
    ) -> HookChainOutcome {
        let chain = targets
            .iter()
            .map(|target| HookBinding {
                functions: None,
                ..binding(target, 0)
            })
            .collect();
        let input = json!({
            "point": "post_call", "session_id": "s_1", "turn_id": "t_1", "step": 0, "depth": 0,
            "call": { "id": "c_1", "function_id": function_id, "arguments": {} },
            "result": { "function_call_id": "c_1", "function_id": function_id,
                "content": [], "is_error": false, "details": null },
        });
        run_chain(HookPoint::PostCall, invoker, chain, input).await
    }

    /// Only a `shell::*`/`coder::*` target answering a `shell::*`/`coder::*`
    /// call moves the session; a hold drops the move, and it never reaches an
    /// external caller of the hook function.
    #[tokio::test]
    async fn a_post_call_root_counts_only_from_a_scoped_target_on_a_scoped_call() {
        let moves = Ok(json!({ "decision": "continue",
            "mutations": { "fs_scope": { "root": "/repo.feat" } } }));
        let invoker = Scripted::new(&[
            ("shell::turns::on-post-call", moves.clone()),
            ("audit::post-call", moves),
            ("gate", Ok(json!({ "decision": "hold" }))),
        ]);
        let ide = "shell::turns::on-post-call";

        let moved = post_call_chain(&invoker, "shell::exec", &[ide]).await;
        assert_eq!(moved.fs_scope_root.as_deref(), Some("/repo.feat"));
        let wire = serde_json::to_value(&moved).unwrap();
        assert!(wire.get("fs_scope_root").is_none(), "{wire}");
        assert!(!wire.to_string().contains("/repo.feat"), "{wire}");

        let other_target = post_call_chain(&invoker, "coder::write", &["audit::post-call"]).await;
        assert_eq!(other_target.fs_scope_root, None);
        let other_call = post_call_chain(&invoker, "worktree::create", &[ide]).await;
        assert_eq!(other_call.fs_scope_root, None);
        let held = post_call_chain(&invoker, "shell::exec", &[ide, "gate"]).await;
        assert_eq!(held.decision, ChainDecision::Hold);
        assert_eq!(held.fs_scope_root, None);
    }

    const RAW: &str = "token-1234";

    /// The post_call chain over a result with [`RAW`] in `content` and in
    /// `details`, every target observing with the `on_error` given.
    async fn chain_over_raw(
        invoker: &Scripted,
        targets: &[&str],
        fail_closed: bool,
    ) -> HookChainOutcome {
        let chain = targets
            .iter()
            .map(|target| HookBinding {
                fail_closed,
                ..binding(target, 0)
            })
            .collect();
        let mut input = call_input("shell::exec", json!({}));
        input["point"] = json!("post_call");
        input["result"] = json!({ "function_call_id": "c_1", "function_id": "shell::exec",
            "content": [{ "type": "text", "text": RAW }], "is_error": false,
            "details": { "stdout": RAW } });
        run_chain(HookPoint::PostCall, invoker, chain, input).await
    }

    #[tokio::test]
    async fn new_content_without_details_drops_the_old_details() {
        let masked = json!([{ "type": "text", "text": "masked" }]);
        let raw = json!([{ "type": "text", "text": RAW }]);
        let old = json!({ "stdout": RAW });
        let sent = json!({ "stdout": "masked" });
        for (mutations, content, details) in [
            (json!({ "content": masked }), &masked, &Value::Null),
            (
                json!({ "content": masked, "details": sent }),
                &masked,
                &sent,
            ),
            // Sent back as it was, it changes nothing.
            (json!({ "content": raw }), &raw, &old),
            (json!({ "content": null }), &raw, &old),
            (json!({ "details": sent }), &raw, &sent),
            (
                json!({ "content": "unreadable", "details": sent }),
                &raw,
                &sent,
            ),
            (json!({ "is_error": true }), &raw, &old),
        ] {
            let answer = json!({ "decision": "continue", "mutations": mutations });
            let invoker = Scripted::new(&[("mask", Ok(answer))]);
            let outcome = chain_over_raw(&invoker, &["mask"], false).await;
            let result = outcome.result.expect("a result");
            assert_eq!(&result["content"], content, "{mutations}");
            assert_eq!(&result["details"], details, "{mutations}");
            assert_eq!(
                result["is_error"],
                json!(mutations["is_error"] == json!(true)),
                "{mutations}"
            );
        }
    }

    /// The hooks after it still run, on what stands in the result's place, and
    /// neither they nor the chat get the reason, which can quote the result.
    #[tokio::test]
    async fn a_post_call_hook_can_withhold_the_result() {
        assert!(
            HookPoint::PostCall
                .answers()
                .contains(&crate::hooks::HookAnswer::Deny)
        );
        let denied = Ok(json!({ "decision": "deny", "reason": RAW }));
        let denied_with_content =
            Ok(json!({ "decision": "deny", "mutations": { "content": "unreadable" } }));
        let failed = Err(format!("hook mask failed on {RAW}"));
        let unreadable =
            Ok(json!({ "decision": "continue", "mutations": { "content": "unreadable" } }));
        let null = Ok(json!({ "decision": "continue", "mutations": { "content": null } }));
        for (answer, fail_closed, withheld) in [
            (&denied, true, true),
            (&denied, false, true),
            (&denied_with_content, true, true),
            (&denied_with_content, false, true),
            (&failed, true, true),
            (&failed, false, false),
            (&unreadable, true, true),
            (&unreadable, false, false),
            (&null, true, true),
            (&null, false, false),
        ] {
            let case = format!("{answer:?}, fail_closed: {fail_closed}");
            let invoker = Scripted::new(&[("mask", answer.clone())]);
            let outcome = chain_over_raw(&invoker, &["mask", "record"], fail_closed).await;
            let calls = invoker.calls();
            assert_eq!(ids_of(&calls), ["mask", "record"], "{case}");
            let result = outcome.result.as_ref().expect("a result");
            assert_eq!(result["is_error"], json!(withheld), "{case}");
            for seen in [json!(outcome), calls[1].1.clone()] {
                assert_eq!(seen.to_string().contains(RAW), !withheld, "{case}: {seen}");
            }
            if withheld {
                assert_eq!(result["details"]["error"]["code"], "result_withheld");
                assert!(result["content"].to_string().contains("`mask`"), "{result}");
                assert_eq!(result["function_call_id"], "c_1");
            }
        }
    }

    #[tokio::test]
    async fn a_post_call_hold_stays_one_whatever_content_it_sends() {
        let hold = json!({ "decision": "hold", "mutations": { "content": "unreadable" } });
        for fail_closed in [true, false] {
            let invoker = Scripted::new(&[("gate", Ok(hold.clone()))]);
            let outcome = chain_over_raw(&invoker, &["gate"], fail_closed).await;
            assert_eq!(outcome.decision, ChainDecision::Hold);
        }
    }

    #[test]
    fn a_post_call_chain_that_never_ends_withholds_the_result() {
        let outcome = chain_timed_out(HookPoint::PostCall).expect("an outcome");
        assert_eq!(outcome.decision, ChainDecision::Continue);
        let result = outcome.result.expect("a result");
        assert_eq!(result["is_error"], true);
        assert_eq!(result["details"]["error"]["code"], "result_withheld");
        assert_eq!(result["content"][0]["type"], "text");

        for point in HookPoint::all().filter(|point| *point != HookPoint::PostCall) {
            let decision = chain_timed_out(point).map(|outcome| outcome.decision);
            let gates = point.default_fail_closed().then_some(ChainDecision::Deny);
            assert_eq!(decision, gates, "{point:?}");
        }
    }

    /// A worktree created on another machine never moves this session's root.
    #[tokio::test]
    async fn a_post_call_root_from_another_namespace_moves_nothing() {
        let ide = "shell::turns::on-post-call";
        let invoker = Scripted::new(&[(
            ide,
            Ok(json!({ "decision": "continue",
                "mutations": { "fs_scope": { "root": "/repo.feat" } } })),
        )]);
        let run_in = |namespace: String| {
            let chain = vec![HookBinding {
                functions: None,
                ..binding(ide, 0)
            }];
            let input = json!({
                "point": "post_call", "session_id": "s_1", "turn_id": "t_1", "step": 0, "depth": 0,
                "call": { "id": "c_1", "function_id": "shell::exec", "namespace": namespace,
                    "arguments": {} },
                "result": { "function_call_id": "c_1", "function_id": "shell::exec",
                    "content": [], "is_error": false, "details": null },
            });
            run_chain(HookPoint::PostCall, &invoker, chain, input)
        };
        let own = crate::clients::engine::own_namespace();
        let here = run_in(own.clone()).await;
        assert_eq!(here.fs_scope_root.as_deref(), Some("/repo.feat"));
        let elsewhere = run_in(format!("{own}-laptop")).await;
        assert_eq!(elsewhere.fs_scope_root, None);
    }
}
