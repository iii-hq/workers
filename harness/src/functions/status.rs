//! `harness::status` — read the current turn status for a session
//! (harness.md § `harness::status`). Read-only; safe to expose to agents.

use schemars::JsonSchema;
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::turn::{TurnFailure, TurnRecord, TurnStatus};

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StatusRequest {
    pub session_id: String,
    /// Include the full runtime report and unmodified result.
    #[serde(default)]
    pub verbose: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChildRef {
    pub function_call_id: String,
    pub session_id: String,
    pub turn_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct StatusReport {
    pub session_id: String,
    pub turn_id: Option<String>,
    pub status: TurnStatus,
    pub step: u64,
    pub turn_count: u32,
    pub max_turns: Option<u32>,
    pub validation_retries: Option<u32>,
    pub max_validation_retries: Option<u32>,
    /// Transient resumes the turn spent in all. Verbose only.
    pub transient_resumes: Option<u32>,
    /// The resumes allowed per run of consecutive retryable failures: a
    /// successful generation starts a fresh run. Verbose only.
    pub max_transient_resumes: Option<u32>,
    pub partial_result_available: Option<bool>,
    pub depth: Option<u32>,
    pub pending_function_calls: Option<Vec<String>>,
    /// The Claude Code account the turn runs on and why (`claude-code`
    /// turns, chat-projects phase 4). Verbose only.
    #[serde(default)]
    pub account: Option<crate::accounts::AccountRef>,
    /// Whether the turn's Claude Code skips permission prompts, and which
    /// level decided (`claude-code` harness turns,
    /// claude-code-skip-permissions §3). Verbose only.
    #[serde(default)]
    pub skip_permissions: Option<crate::skip_permissions::TurnSkipPermissions>,
    pub children: Vec<ChildRef>,
    /// The session is observing: it owns an active observer that notifies it
    /// (a one-shot observer without a target, fired or not, until its
    /// notification has seeded the next turn), or its finished turn drained a
    /// queued message and is about to be reseeded: a completed turn here is
    /// NOT the run's outcome — a later turn in this session carries it.
    /// Mirrors the `terminal` flag on `harness::on-turn-completed`
    /// (`observing == !terminal`). Pollers (e.g. workflow reconcile) must
    /// treat `completed && observing` as still running. Also true while the
    /// session waits for its usage limit (`waiting_for_limit`), or its provider
    /// (`waiting_for_provider`), and carries on by itself: a `failed` turn is not the outcome then.
    ///
    /// Serialized under `observing` and, as a deprecated alias of `observing`
    /// kept for workers built before the rename, under `expects_wake` with the
    /// same value.
    #[serde(default)]
    pub observing: bool,
    #[serde(default)]
    pub open_asks: usize,
    /// WHAT the session is parked on, when `observing`: each active
    /// observer's observed function and deadline, so "parked 12m on state
    /// operation_meta/status — never written" is readable from the outside
    /// instead of the session just looking quietly done.
    ///
    /// Serialized under `observers` and, as a deprecated alias of `observers`
    /// kept for workers built before the rename, under `armed_wakes`.
    pub observers: Option<Vec<crate::bindings::ActiveObserver>>,
    /// Deprecated alias of `observing`, with the same value, kept for workers
    /// built before the rename. Declared here so the response schema still
    /// lists it; the report always serializes `observing`'s value under it.
    #[serde(default)]
    pub expects_wake: bool,
    /// Deprecated alias of `observers`, with the same value, kept for workers
    /// built before the rename. Declared here so the response schema still
    /// lists it; the report always serializes `observers`' value under it.
    #[serde(default)]
    pub armed_wakes: Option<Vec<crate::bindings::ActiveObserver>>,
    /// Messages queued while a step streams, in arrival order; they land in
    /// the transcript when the stream ends.
    pub queued: Option<Vec<crate::state::QueuedMessage>>,
    pub result: Option<Value>,
    pub result_error: Option<String>,
    /// Why a `completed` turn stopped when the model did not end it itself
    /// (`max_turns`). Present in the lean report too: a poller that reads
    /// `completed` with no error must still be able to tell an exhausted
    /// budget from a finished task.
    #[serde(default)]
    pub stop_reason: Option<String>,
    /// The chat whose agent stopped the turn, `{ kind: "session", session_id,
    /// title }`; also while the turn is still stopping. Absent when a person
    /// did, and when nobody knows who. Lean and verbose.
    #[serde(default)]
    pub stopped_by: Option<crate::calling_chat::Sender>,
    /// Why a `failed` turn failed: `code`, and `retryable` when the failure is
    /// temporary, so a later send into this session may succeed. Present in the
    /// lean report too, only on a failed turn; its `details` (a usage limit's
    /// window, reset and account) are verbose only.
    #[serde(default)]
    pub failure: Option<TurnFailure>,
    /// The failed turn hit its provider's usage limit, and the session carries
    /// on by itself: until when it waits. The turn is then not the run's
    /// outcome; without this field it is. Lean and verbose.
    #[serde(default)]
    pub waiting_for_limit: Option<crate::limit_wait::WaitingForLimit>,
    /// The same for a provider that gave no answer, or wants a new sign-in, when the
    /// send asked to be carried on (`options.carry_on`). Lean and verbose.
    #[serde(default)]
    pub waiting_for_provider: Option<crate::limit_wait::WaitingForProvider>,
    /// The last generate step's context accounting (budget, categories,
    /// provider-exact usage once it lands) — what a UI meter should show
    /// instead of re-estimating the transcript. Verbose only; absent before
    /// the first generate.
    #[serde(default)]
    pub context: Option<crate::context_snapshot::ContextSnapshotV1>,
    /// The agent's own execution list, when the session has one. Lean and
    /// verbose, so a parent watching a child sees it.
    #[serde(default)]
    pub todo: Option<crate::todo::TodoList>,
    /// What the session still waits for before its work is over: a turn, an
    /// answer to its question, something it observes once, a sub-agent or a
    /// queued message. Absent once nothing goes on by itself, which is when
    /// `harness::on-session-finished` comes.
    #[serde(default)]
    pub waits_for: Option<crate::finished::WaitsFor>,
}

const LEAN_RESULT_CHAR_LIMIT: usize = 600;
const LEAN_RESULT_TRUNCATION_SUFFIX: &str = " …(truncated; use verbose: true for the full result)";

impl StatusReport {
    fn is_verbose(&self) -> bool {
        // Verbose reports always populate this field, including with `[]`.
        self.pending_function_calls.is_some()
    }
}

impl Serialize for StatusReport {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let verbose = self.is_verbose();
        let mut report = serializer.serialize_map(None)?;
        report.serialize_entry("session_id", &self.session_id)?;
        report.serialize_entry("turn_id", &self.turn_id)?;
        report.serialize_entry("status", &self.status)?;
        report.serialize_entry("step", &self.step)?;
        report.serialize_entry("turn_count", &self.turn_count)?;

        if verbose {
            serialize_optional(&mut report, "max_turns", &self.max_turns)?;
            serialize_optional(&mut report, "validation_retries", &self.validation_retries)?;
            serialize_optional(
                &mut report,
                "max_validation_retries",
                &self.max_validation_retries,
            )?;
            serialize_optional(&mut report, "transient_resumes", &self.transient_resumes)?;
            serialize_optional(
                &mut report,
                "max_transient_resumes",
                &self.max_transient_resumes,
            )?;
            serialize_optional(
                &mut report,
                "partial_result_available",
                &self.partial_result_available,
            )?;
            serialize_optional(&mut report, "depth", &self.depth)?;
            serialize_optional(
                &mut report,
                "pending_function_calls",
                &self.pending_function_calls,
            )?;
            serialize_optional(&mut report, "account", &self.account)?;
            serialize_optional(&mut report, "skip_permissions", &self.skip_permissions)?;
        }

        report.serialize_entry("children", &self.children)?;
        report.serialize_entry("observing", &self.observing)?;
        // Deprecated alias of `observing`, kept for workers built before the rename.
        report.serialize_entry("expects_wake", &self.observing)?;
        report.serialize_entry("open_asks", &self.open_asks)?;
        serialize_optional(&mut report, "waits_for", &self.waits_for)?;
        if verbose {
            serialize_optional(&mut report, "todo", &self.todo)?;
        } else if let Some(todo) = self.todo.as_ref().filter(|todo| !todo.items.is_empty()) {
            let current = crate::todo::TodoList {
                finished: Vec::new(),
                ..todo.clone()
            };
            report.serialize_entry("todo", &current)?;
        }

        if verbose {
            serialize_non_empty(&mut report, "observers", &self.observers)?;
            // Deprecated alias of `observers`, kept for workers built before the rename.
            serialize_non_empty(&mut report, "armed_wakes", &self.observers)?;
            serialize_non_empty(&mut report, "queued", &self.queued)?;
            serialize_optional(&mut report, "context", &self.context)?;
        }

        if let Some(result) = &self.result {
            if verbose {
                report.serialize_entry("result", result)?;
            } else {
                let result = lean_result(result).map_err(serde::ser::Error::custom)?;
                report.serialize_entry("result", &result)?;
            }
        }

        if verbose {
            serialize_optional(&mut report, "result_error", &self.result_error)?;
        } else {
            report.serialize_entry("result_error", &self.result_error)?;
        }
        serialize_optional(&mut report, "stop_reason", &self.stop_reason)?;
        serialize_optional(&mut report, "stopped_by", &self.stopped_by)?;
        if verbose {
            serialize_optional(&mut report, "failure", &self.failure)?;
        } else {
            // The lean report is the model's, and stays as it was.
            let lean = self.failure.as_ref().map(|failure| TurnFailure {
                details: None,
                ..failure.clone()
            });
            serialize_optional(&mut report, "failure", &lean)?;
        }
        serialize_optional(&mut report, "waiting_for_limit", &self.waiting_for_limit)?;
        serialize_optional(
            &mut report,
            "waiting_for_provider",
            &self.waiting_for_provider,
        )?;

        report.end()
    }
}

fn serialize_optional<M, T>(
    map: &mut M,
    key: &'static str,
    value: &Option<T>,
) -> Result<(), M::Error>
where
    M: SerializeMap,
    T: Serialize,
{
    if let Some(value) = value {
        map.serialize_entry(key, value)?;
    }
    Ok(())
}

fn serialize_non_empty<M, T>(
    map: &mut M,
    key: &'static str,
    value: &Option<Vec<T>>,
) -> Result<(), M::Error>
where
    M: SerializeMap,
    T: Serialize,
{
    if let Some(value) = value.as_ref().filter(|value| !value.is_empty()) {
        map.serialize_entry(key, value)?;
    }
    Ok(())
}

fn lean_result(result: &Value) -> Result<Value, serde_json::Error> {
    // A string is cut on its own text so the preview reads as plain text, not escaped JSON.
    let compact: std::borrow::Cow<str> = match result {
        Value::String(text) => text.into(),
        other => serde_json::to_string(other)?.into(),
    };
    if compact.chars().count() <= LEAN_RESULT_CHAR_LIMIT {
        return Ok(result.clone());
    }

    let truncated = compact
        .chars()
        .take(LEAN_RESULT_CHAR_LIMIT)
        .collect::<String>();
    Ok(Value::String(format!(
        "{truncated}{LEAN_RESULT_TRUNCATION_SUFFIX}"
    )))
}

/// `harness::status`: [`handle`], and what the session still waits for.
pub async fn answer(deps: &Deps, req: StatusRequest) -> Result<Option<StatusReport>, HarnessError> {
    let session_id = req.session_id.clone();
    let Some(mut report) = handle(deps, req).await? else {
        return Ok(None);
    };
    report.waits_for = crate::finished::waits_for(deps, &session_id).await?;
    Ok(Some(report))
}

/// `null` for unknown sessions.
pub async fn handle(deps: &Deps, req: StatusRequest) -> Result<Option<StatusReport>, HarnessError> {
    // First: a foreign session has no `TurnRecord`, so the read below would
    // answer null and start the repair.
    if let Some(report) = super::ext_turn::status(deps, &req).await? {
        return Ok(Some(report));
    }
    let cfg = deps.cfg().await;
    // A read that observes a terminal or missing record re-derives the
    // session's coarse status in the background (see `session_status`).
    let Some(mut record) =
        crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
            .await?
    else {
        crate::session_status::spawn_reconcile(deps, &req.session_id);
        return Ok(None);
    };
    let end = crate::limit_wait::end_noted(
        deps,
        &record.session_id,
        &record.turn_id,
        record.status,
        record.failure.as_ref(),
        record.options.carry_on,
    )
    .await?;
    if end == crate::limit_wait::EndNoted::Since
        && let Some(again) =
            crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
                .await?
    {
        record = again;
    }
    // `None` (unreadable store) fails closed, same as `session_observing`.
    let mut active = crate::bindings::active_observers(deps, &record).await;
    // A fired observer retires only after seeding the next turn, so a newer turn here means the observers read missed it.
    let mut rereads = 0;
    while record.status.is_terminal()
        && !record.continues
        && active.as_ref().is_some_and(Vec::is_empty)
    {
        let reread =
            crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
                .await;
        let Some(newer) = (match reread {
            // A late queue drain sets `continues` on the same turn.
            Ok(newer) => newer.filter(|newer| newer.turn_id != record.turn_id || newer.continues),
            Err(error) => {
                // An unconfirmed final answer fails closed instead of failing the read.
                tracing::warn!(session_id = %req.session_id, %error, "turn re-read failed");
                active = None;
                break;
            }
        }) else {
            break;
        };
        record = newer;
        rereads += 1;
        // Fail closed on a session that keeps starting turns under the read.
        active = if rereads < 3 {
            crate::bindings::active_observers(deps, &record).await
        } else {
            None
        };
    }
    if record.status.is_terminal() {
        crate::session_status::spawn_project(deps, record.clone());
    }
    let queued = if req.verbose {
        Some(crate::state::list_queued(&deps.iii, &req.session_id, cfg.session_timeout_ms).await?)
    } else {
        None
    };
    // An explicit compaction rewrites the stored snapshot without touching
    // the record; the newer of the two is the window the next turn sends.
    let context = if req.verbose {
        let stored =
            crate::context_snapshot::get(&deps.iii, &req.session_id, cfg.session_timeout_ms)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(session_id = %req.session_id, %error, "stored context snapshot unreadable");
                    None
                });
        crate::context_snapshot::newest(record.context_snapshot.clone(), stored)
    } else {
        None
    };
    let todo = crate::todo::get(&deps.iii, &req.session_id, cfg.session_timeout_ms)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(session_id = %req.session_id, %error, "stored todo list unreadable");
            None
        });
    let children = record
        .spawned_children()
        .into_iter()
        .map(|c| ChildRef {
            function_call_id: c.function_call_id,
            session_id: c.session_id,
            turn_id: c.turn_id,
        })
        .collect();
    // A finished turn that drained a queued notification is replaced by its
    // reseeded turn moments later; until then it is not the run's outcome either.
    let observing = active
        .as_ref()
        .is_none_or(|observers| !observers.is_empty())
        || (record.status.is_terminal() && record.continues);
    let observers = req
        .verbose
        .then(|| active.unwrap_or_default())
        .filter(|observers| !observers.is_empty());
    let queued = queued.filter(|messages| !messages.is_empty());
    let waits =
        crate::limit_wait::waiting(deps, &record.session_id, &record.turn_id, record.status)
            .await?;
    let observing = observing || waits.is_some() || end == crate::limit_wait::EndNoted::NotYet;
    let (waiting_for_limit, waiting_for_provider) = crate::limit_wait::WaitsFor::fields(waits);
    Ok(Some(StatusReport {
        session_id: record.session_id.clone(),
        turn_id: Some(record.turn_id.clone()),
        status: record.status,
        step: record.step,
        turn_count: record.turn_count,
        max_turns: req.verbose.then_some(record.options.max_turns),
        validation_retries: req.verbose.then_some(record.validation_retries),
        max_validation_retries: req.verbose.then_some(record.options.max_validation_retries),
        transient_resumes: req
            .verbose
            .then_some(record.transient_resumes_total.max(record.transient_resumes)),
        max_transient_resumes: req.verbose.then_some(record.options.max_transient_resumes),
        partial_result_available: req.verbose.then_some(record.result.is_some()),
        depth: req.verbose.then_some(record.depth),
        pending_function_calls: req.verbose.then(|| record.pending_call_ids()),
        account: req
            .verbose
            .then(|| {
                record
                    .account
                    .as_ref()
                    .map(crate::accounts::TurnAccount::public)
            })
            .flatten(),
        // iii's own loop never runs the claude-code harness.
        skip_permissions: None,
        children,
        queued,
        result: record.result.clone(),
        // A turn on the Claude Code provider: its sign-in errors in words
        // that say where Claude Code's sign-ins are managed (`child_report`).
        result_error: claude_code_text(&record, record.result_error.as_deref()),
        stop_reason: claude_code_text(&record, record.stop_reason.as_deref()),
        stopped_by: record.stopped_by.clone(),
        failure: record.failure.clone(),
        waiting_for_limit,
        waiting_for_provider,
        observing,
        expects_wake: observing,
        open_asks: crate::ask_store::open_count(deps, &record.session_id).await?,
        armed_wakes: observers.clone(),
        observers,
        context,
        todo,
        waits_for: None,
    }))
}

/// `text` of `record` as `harness::status` hands it out: on the Claude Code
/// provider, without Claude Code's own sign-in words.
fn claude_code_text(record: &TurnRecord, text: Option<&str>) -> Option<String> {
    let text = text?;
    Some(match record.options.provider.as_deref() {
        Some(crate::child_report::CLAUDE_CODE) => crate::child_report::without_claude_code_sign_in(
            text,
            record.status == TurnStatus::Failed,
        ),
        _ => text.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;

    const TRUNCATION_SUFFIX: &str = " …(truncated; use verbose: true for the full result)";

    fn lean_report(result: Option<Value>) -> StatusReport {
        let mut value = json!({
            "session_id": "s_parent",
            "turn_id": "t_parent",
            "status": "completed",
            "step": 4,
            "turn_count": 3,
            "observing": false,
            "expects_wake": false,
            "open_asks": 0,
            "result_error": null,
            "children": [{
                "function_call_id": "call_child",
                "session_id": "s_child",
                "turn_id": "t_child"
            }]
        });
        if let Some(result) = result {
            value["result"] = result;
        }
        serde_json::from_value(value).expect("lean status fixture deserializes")
    }

    fn keys(value: &Value) -> BTreeSet<&str> {
        value
            .as_object()
            .expect("status serializes as an object")
            .keys()
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn omitted_verbose_request_defaults_to_false() {
        let request: StatusRequest =
            serde_json::from_value(json!({ "session_id": "s_parent" })).unwrap();

        let serialized = serde_json::to_value(request).unwrap();

        assert_eq!(serialized["verbose"], false);
    }

    #[test]
    fn lean_status_serializes_only_the_model_facing_keys() {
        let serialized = serde_json::to_value(lean_report(None)).unwrap();

        assert_eq!(
            keys(&serialized),
            BTreeSet::from([
                "children",
                "expects_wake",
                "observing",
                "open_asks",
                "result_error",
                "session_id",
                "status",
                "step",
                "turn_count",
                "turn_id",
            ])
        );
        assert!(serialized["result_error"].is_null());
        assert_eq!(
            serialized["children"],
            json!([{
                "function_call_id": "call_child",
                "session_id": "s_child",
                "turn_id": "t_child"
            }])
        );
    }

    #[test]
    fn lean_status_reports_a_stop_reason_when_the_turn_cap_ended_the_turn() {
        let mut report = lean_report(Some(json!("max_turns (6) reached; ending the turn.")));
        report.stop_reason = Some("max_turns".into());

        let serialized = serde_json::to_value(report).unwrap();

        assert_eq!(serialized["status"], "completed");
        assert!(serialized["result_error"].is_null());
        assert_eq!(serialized["stop_reason"], "max_turns");
    }

    #[test]
    fn a_usage_limit_and_the_account_show_in_the_verbose_report_only() {
        let failure = json!({
            "code": "llm.usage_limit",
            "retryable": false,
            "details": {
                "usage_limit": true,
                "window": "five_hour",
                "resets_at_ms": 1_700_000_000_000u64,
                "account": "work"
            }
        });
        let account = json!({ "id": "work", "source": "project" });
        let mut report = lean_report(None);
        report.status = TurnStatus::Failed;
        report.failure = Some(serde_json::from_value(failure.clone()).unwrap());
        report.account = Some(serde_json::from_value(account.clone()).unwrap());

        let lean = serde_json::to_value(&report).unwrap();
        assert_eq!(
            lean["failure"],
            json!({ "code": "llm.usage_limit", "retryable": false })
        );
        assert!(lean.get("account").is_none());

        report.pending_function_calls = Some(Vec::new());
        let verbose = serde_json::to_value(&report).unwrap();
        assert_eq!(verbose["failure"], failure);
        assert_eq!(verbose["account"], account);
    }

    #[test]
    fn a_todo_list_shows_in_the_lean_and_verbose_report() {
        use crate::todo::{TodoItem, TodoList, TodoStatus};
        let expected = json!({
            "items": [{ "label": "A", "status": "in_progress", "group": "G" }],
            "updated_at_ms": 5
        });
        let mut report = lean_report(None);
        report.todo = Some(TodoList {
            items: vec![TodoItem {
                label: "A".into(),
                status: TodoStatus::InProgress,
                group: Some("G".into()),
                detail: None,
            }],
            updated_at_ms: 5,
            finished: vec![],
        });
        assert_eq!(serde_json::to_value(&report).unwrap()["todo"], expected);

        report.pending_function_calls = Some(Vec::new());
        assert_eq!(serde_json::to_value(&report).unwrap()["todo"], expected);

        report.todo = None;
        assert!(serde_json::to_value(&report).unwrap().get("todo").is_none());
        report.pending_function_calls = None;
        assert!(serde_json::to_value(&report).unwrap().get("todo").is_none());
    }

    #[test]
    fn only_the_verbose_report_carries_finished_lists() {
        use crate::todo::{FinishedTodo, TodoItem, TodoList, TodoStatus};
        let item = |status| TodoItem {
            label: "A".into(),
            status,
            group: None,
            detail: None,
        };
        let finished = vec![FinishedTodo {
            items: vec![item(TodoStatus::Completed)],
            finished_at_ms: 3,
        }];
        let mut report = lean_report(None);
        report.todo = Some(TodoList {
            items: vec![item(TodoStatus::Pending)],
            updated_at_ms: 5,
            finished: finished.clone(),
        });
        assert_eq!(
            serde_json::to_value(&report).unwrap()["todo"],
            json!({ "items": [{ "label": "A", "status": "pending" }], "updated_at_ms": 5 })
        );
        report.pending_function_calls = Some(Vec::new());
        assert_eq!(
            serde_json::to_value(&report).unwrap()["todo"]["finished"],
            json!([{ "items": [{ "label": "A", "status": "completed" }], "finished_at_ms": 3 }])
        );

        // Only finished lists remain: verbose shows them, lean shows no list.
        report.todo = Some(TodoList {
            items: vec![],
            updated_at_ms: 6,
            finished,
        });
        let verbose = serde_json::to_value(&report).unwrap();
        assert_eq!(verbose["todo"]["items"], json!([]));
        assert_eq!(verbose["todo"]["finished"][0]["finished_at_ms"], 3);
        report.pending_function_calls = None;
        assert!(serde_json::to_value(&report).unwrap().get("todo").is_none());
    }

    #[test]
    fn a_failed_turn_reports_its_failure_lean_and_verbose() {
        let failure = json!({"code": "router/provider_transient", "retryable": true});
        let mut report = lean_report(None);
        report.status = TurnStatus::Failed;
        report.result_error = Some("The provider temporarily failed.".into());
        report.failure = Some(serde_json::from_value(failure.clone()).unwrap());
        assert_eq!(serde_json::to_value(&report).unwrap()["failure"], failure);

        report.pending_function_calls = Some(Vec::new());
        assert_eq!(serde_json::to_value(&report).unwrap()["failure"], failure);
    }

    #[test]
    fn lean_status_preserves_a_short_result_json_value() {
        let result = json!({ "answer": [1, true, "done"] });

        let serialized = serde_json::to_value(lean_report(Some(result.clone()))).unwrap();

        assert_eq!(serialized["result"], result);
        assert!(serialized["result"].is_object());
    }

    #[test]
    fn lean_status_preserves_a_result_at_the_600_character_boundary() {
        let result = Value::String("x".repeat(600));

        let serialized = serde_json::to_value(lean_report(Some(result.clone()))).unwrap();

        assert_eq!(serialized["result"], result);
    }

    #[test]
    fn lean_status_truncates_a_long_string_result_as_plain_text() {
        let text = "a\n\"b\" ".repeat(200);
        let expected = format!(
            "{}{}",
            text.chars().take(600).collect::<String>(),
            TRUNCATION_SUFFIX
        );

        let serialized = serde_json::to_value(lean_report(Some(Value::String(text)))).unwrap();

        let preview = serialized["result"].as_str().unwrap();
        assert_eq!(preview, expected);
        assert!(preview.starts_with("a\n\"b\""));
    }

    #[test]
    fn lean_status_truncates_a_long_result_by_unicode_scalar_count() {
        let result = json!({ "answer": "猫".repeat(700) });
        let compact_json = serde_json::to_string(&result).unwrap();
        let expected = format!(
            "{}{}",
            compact_json.chars().take(600).collect::<String>(),
            TRUNCATION_SUFFIX
        );

        let serialized = serde_json::to_value(lean_report(Some(result))).unwrap();

        assert_eq!(serialized["result"], Value::String(expected));
    }

    #[test]
    fn verbose_status_preserves_the_complete_legacy_response() {
        let full_result = json!({ "answer": "猫".repeat(700) });
        let fixture = json!({
            "session_id": "s_parent",
            "turn_id": "t_parent",
            "status": "awaiting_functions",
            "step": 4,
            "turn_count": 3,
            "max_turns": 12,
            "validation_retries": 1,
            "max_validation_retries": 2,
            "transient_resumes": 1,
            "max_transient_resumes": 3,
            "partial_result_available": true,
            "depth": 1,
            "pending_function_calls": ["call_pending"],
            "children": [{
                "function_call_id": "call_child",
                "session_id": "s_child",
                "turn_id": "t_child"
            }],
            "observing": true,
            "expects_wake": true,
            "open_asks": 0,
            "observers": [{
                "observer_id": "sub_1",
                "function_id": "state::on-changed",
                "filters": { "input.scope": { "$eq": "work" } },
                "created_at": 10,
                "expires_at": 20
            }],
            "armed_wakes": [{
                "observer_id": "sub_1",
                "function_id": "state::on-changed",
                "filters": { "input.scope": { "$eq": "work" } },
                "created_at": 10,
                "expires_at": 20
            }],
            "queued": [{
                "id": "q_1",
                "session_id": "s_parent",
                "message": {
                    "role": "user",
                    "content": [],
                    "timestamp": 11
                },
                "entry_id": "e_1",
                "queued_at": 12
            }],
            "result": full_result,
            "result_error": "contract failed"
        });
        let report: StatusReport = serde_json::from_value(fixture.clone()).unwrap();

        let serialized = serde_json::to_value(report).unwrap();

        assert_eq!(serialized, fixture);
    }

    #[test]
    fn status_serializes_observing_and_its_deprecated_aliases_with_equal_values() {
        for observing in [false, true] {
            let mut report = lean_report(None);
            report.observing = observing;
            report.pending_function_calls = Some(Vec::new());
            report.observers = Some(vec![crate::bindings::ActiveObserver {
                observer_id: "sub_1".into(),
                function_id: Some("state::on-changed".into()),
                args: None,
                filters: None,
                created_at: 10,
                expires_at: None,
            }]);

            let serialized = serde_json::to_value(report).unwrap();

            assert_eq!(serialized["observing"], json!(observing));
            assert_eq!(serialized["expects_wake"], serialized["observing"]);
            assert_eq!(serialized["observers"][0]["observer_id"], "sub_1");
            assert_eq!(serialized["armed_wakes"], serialized["observers"]);
        }
    }

    #[test]
    fn verbose_status_keeps_legacy_empty_collection_omissions() {
        let mut fixture = json!({
            "session_id": "s_parent",
            "turn_id": "t_parent",
            "status": "running",
            "step": 1,
            "turn_count": 1,
            "max_turns": 12,
            "validation_retries": 0,
            "max_validation_retries": 2,
            "transient_resumes": 0,
            "max_transient_resumes": 3,
            "partial_result_available": false,
            "depth": 0,
            "pending_function_calls": [],
            "children": [],
            "observing": false,
            "expects_wake": false,
            "open_asks": 0,
            "observers": [],
            "queued": []
        });
        let report: StatusReport = serde_json::from_value(fixture.clone()).unwrap();
        let fixture = fixture.as_object_mut().unwrap();
        fixture.remove("observers");
        fixture.remove("queued");
        let expected = Value::Object(std::mem::take(fixture));

        let serialized = serde_json::to_value(report).unwrap();

        assert_eq!(serialized, expected);
        assert_eq!(serialized["pending_function_calls"], json!([]));
        assert!(!serialized.as_object().unwrap().contains_key("result_error"));
    }
}
