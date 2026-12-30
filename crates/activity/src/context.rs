//! The Execution Context: who a call is made on behalf of (ARCHITECTURE §2).
//!
//! It travels as W3C baggage, which the SDK already injects into every call
//! made inside a handler and extracts on arrival, through the queue too. Only
//! opaque ids go in: baggage is copied into span attributes, so never a path,
//! title, argument or secret.
//!
//! Work that outlives the invocation that started it (a spawned task, a run
//! that wakes later, a job) loses the baggage unless the provider keeps it:
//! use [`spawn`] inside one process, and for the rest store the context in the
//! provider's own record when the work is created and put it back with
//! [`with_context`] whenever the provider acts on its behalf.

use iii_helpers::observability::capture_otel_context;
use iii_helpers::observability::opentelemetry::baggage::BaggageExt as _;
use iii_helpers::observability::opentelemetry::trace::FutureExt as _;
use iii_helpers::observability::opentelemetry::{Context as OtelContext, KeyValue};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::future::Future;
use tokio::task::JoinHandle;

/// The activity on whose behalf a call is made; the callee uses it as `parent_id`.
pub const BAGGAGE_ACTIVITY_ID: &str = "iii.activity.id";
/// The root of the causality tree; set by whoever creates a root, passed on by the rest.
pub const BAGGAGE_ACTIVITY_ROOT: &str = "iii.activity.root";
pub const BAGGAGE_PROJECT_ID: &str = "iii.project.id";
pub const BAGGAGE_SESSION_ID: &str = "iii.session.id";
/// The turn (a message of the session); a turn is an attribute, not an activity.
pub const BAGGAGE_TURN_ID: &str = "iii.message.id";
pub const BAGGAGE_WORKFLOW_RUN: &str = "iii.workflow.run";
pub const BAGGAGE_WORKFLOW_NODE: &str = "iii.workflow.node";
/// Where the work came from (`console`, `chat`, `terminal`, `slack`, `telegram`,
/// `email`, `whatsapp`, `kanban`, `cron`, `cloud`; free text). Set by whoever
/// creates a root, passed on by the rest.
pub const BAGGAGE_STARTED_FROM: &str = "iii.started_from";
/// An opaque id of the origin (a hash of a thread key, the id of a ticket's
/// activity, an order id): never a name, a number or an address.
pub const BAGGAGE_STARTED_FROM_REF: &str = "iii.started_from.ref";

const KEYS: [&str; 9] = [
    BAGGAGE_ACTIVITY_ID,
    BAGGAGE_ACTIVITY_ROOT,
    BAGGAGE_PROJECT_ID,
    BAGGAGE_SESSION_ID,
    BAGGAGE_TURN_ID,
    BAGGAGE_WORKFLOW_RUN,
    BAGGAGE_WORKFLOW_NODE,
    BAGGAGE_STARTED_FROM,
    BAGGAGE_STARTED_FROM_REF,
];

/// The baggage keys of §2.1 as a struct. Every field is optional; stored in
/// provider records as `activity_context`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExecutionContext {
    /// The activity making the call (`iii.activity.id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_activity_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_node_id: Option<String>,
    /// Where the work came from (`iii.started_from`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_from: Option<String>,
    /// An opaque id of the origin (`iii.started_from.ref`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_from_ref: Option<String>,
}

impl ExecutionContext {
    /// Reads the context of the current invocation from its baggage. Empty
    /// outside an invocation or when nothing was propagated.
    pub fn current() -> Self {
        Self::from_entries(iii_helpers::observability::get_all_baggage())
    }

    fn from_entries(mut entries: std::collections::HashMap<String, String>) -> Self {
        let mut take = |key: &str| entries.remove(key).filter(|value| !value.is_empty());
        Self {
            activity_id: take(BAGGAGE_ACTIVITY_ID),
            root_activity_id: take(BAGGAGE_ACTIVITY_ROOT),
            project_id: take(BAGGAGE_PROJECT_ID),
            session_id: take(BAGGAGE_SESSION_ID),
            turn_id: take(BAGGAGE_TURN_ID),
            workflow_run_id: take(BAGGAGE_WORKFLOW_RUN),
            workflow_node_id: take(BAGGAGE_WORKFLOW_NODE),
            started_from: take(BAGGAGE_STARTED_FROM),
            started_from_ref: take(BAGGAGE_STARTED_FROM_REF),
        }
    }

    fn entries(&self) -> [(&'static str, Option<&str>); 9] {
        [
            (BAGGAGE_ACTIVITY_ID, self.activity_id.as_deref()),
            (BAGGAGE_ACTIVITY_ROOT, self.root_activity_id.as_deref()),
            (BAGGAGE_PROJECT_ID, self.project_id.as_deref()),
            (BAGGAGE_SESSION_ID, self.session_id.as_deref()),
            (BAGGAGE_TURN_ID, self.turn_id.as_deref()),
            (BAGGAGE_WORKFLOW_RUN, self.workflow_run_id.as_deref()),
            (BAGGAGE_WORKFLOW_NODE, self.workflow_node_id.as_deref()),
            (BAGGAGE_STARTED_FROM, self.started_from.as_deref()),
            (BAGGAGE_STARTED_FROM_REF, self.started_from_ref.as_deref()),
        ]
    }

    /// The same context acting as `activity_id`: the callee will see that
    /// activity as its parent. `root_activity_id` is kept; when there is none
    /// yet, the previous `activity_id` becomes the root (the first link of the
    /// chain), and with neither the new activity is its own root.
    pub fn child(&self, activity_id: &str) -> Self {
        let root = self
            .root_activity_id
            .clone()
            .or_else(|| self.activity_id.clone())
            .unwrap_or_else(|| activity_id.to_owned());
        Self {
            activity_id: Some(activity_id.to_owned()),
            root_activity_id: Some(root),
            ..self.clone()
        }
    }

    /// The ids a record keeps in its `context` field.
    pub fn record_context(&self) -> crate::types::RecordContext {
        crate::types::RecordContext {
            session_id: self.session_id.clone(),
            turn_id: self.turn_id.clone(),
            project_id: self.project_id.clone(),
            workflow_run_id: self.workflow_run_id.clone(),
            workflow_node_id: self.workflow_node_id.clone(),
            started_from: self.started_from.clone(),
            started_from_ref: self.started_from_ref.clone(),
        }
    }

    /// The same context with the origin set, for whoever creates a root.
    pub fn started_from(mut self, origin: &str, reference: Option<&str>) -> Self {
        self.started_from = Some(origin.to_owned());
        self.started_from_ref = reference.map(str::to_owned);
        self
    }

    /// True when no key is set.
    pub fn is_empty(&self) -> bool {
        self.entries().iter().all(|(_, value)| value.is_none())
    }
}

/// Runs `fut` with `ctx` as the baggage of the Execution Context: every call
/// `fut` makes carries it. The nine keys are set exactly as `ctx` says (a
/// field that is `None` removes the key for the scope of `fut`); any other
/// baggage and the trace context are kept. Nothing leaks to the caller's scope.
pub async fn with_context<F: Future>(ctx: &ExecutionContext, fut: F) -> F::Output {
    let cx = OtelContext::current();
    let mut entries: Vec<KeyValue> = cx
        .baggage()
        .iter()
        .filter(|(key, _)| !KEYS.contains(&key.as_str()))
        .map(|(key, (value, _))| KeyValue::new(key.clone(), value.clone()))
        .collect();
    for (key, value) in ctx.entries() {
        if let Some(value) = value {
            entries.push(KeyValue::new(key, value.to_owned()));
        }
    }
    fut.with_context(cx.with_baggage(entries)).await
}

/// `tokio::spawn` that keeps the current invocation scope (caller, metadata)
/// and the OTel context (trace, baggage), as the harness does around its
/// detached dispatches. Use it for every task that makes calls on behalf of
/// the invocation that started it.
pub fn spawn<F>(fut: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let invocation = iii_sdk::current_invocation();
    let otel = capture_otel_context();
    tokio::spawn(iii_sdk::scope(invocation, otel.attach(fut)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> ExecutionContext {
        ExecutionContext {
            activity_id: Some("default:harness:agent.session:s_1".into()),
            root_activity_id: Some("default:harness:agent.session:s_0".into()),
            project_id: Some("prj_1".into()),
            session_id: Some("s_1".into()),
            turn_id: Some("t_1".into()),
            workflow_run_id: Some("r_1".into()),
            workflow_node_id: Some("build".into()),
            started_from: Some("slack".into()),
            started_from_ref: Some("9f86d081884c7d659a2feaa0c55ad015".into()),
        }
    }

    #[tokio::test]
    async fn a_context_round_trips_through_baggage() {
        assert!(ExecutionContext::current().is_empty());
        let seen = with_context(&full(), async { ExecutionContext::current() }).await;
        assert_eq!(seen, full());
        assert!(
            ExecutionContext::current().is_empty(),
            "nothing leaks out of the scope"
        );
    }

    #[tokio::test]
    async fn the_baggage_keys_are_the_documented_ones() {
        let entries = with_context(&full(), async {
            iii_helpers::observability::get_all_baggage()
        })
        .await;
        assert_eq!(
            entries["iii.activity.id"],
            "default:harness:agent.session:s_1"
        );
        assert_eq!(
            entries["iii.activity.root"],
            "default:harness:agent.session:s_0"
        );
        assert_eq!(entries["iii.project.id"], "prj_1");
        assert_eq!(entries["iii.session.id"], "s_1");
        assert_eq!(entries["iii.message.id"], "t_1");
        assert_eq!(entries["iii.workflow.run"], "r_1");
        assert_eq!(entries["iii.workflow.node"], "build");
        assert_eq!(entries["iii.started_from"], "slack");
        assert_eq!(
            entries["iii.started_from.ref"],
            "9f86d081884c7d659a2feaa0c55ad015"
        );
    }

    #[test]
    fn the_origin_reaches_the_record_and_a_child_keeps_it() {
        let ctx = ExecutionContext::default().started_from("kanban", Some("a:ticket"));
        let record = ctx.record_context();
        assert_eq!(record.started_from.as_deref(), Some("kanban"));
        assert_eq!(record.started_from_ref.as_deref(), Some("a:ticket"));
        let child = ctx.child("b");
        assert_eq!(child.started_from.as_deref(), Some("kanban"));
        let plain = ExecutionContext::default().started_from("console", None);
        assert_eq!(plain.started_from_ref, None);
    }

    #[tokio::test]
    async fn a_missing_field_removes_the_key_inside_the_scope() {
        let outer = ExecutionContext {
            session_id: Some("s_1".into()),
            ..Default::default()
        };
        let inner = ExecutionContext {
            project_id: Some("prj_1".into()),
            ..Default::default()
        };
        let seen = with_context(&outer, async {
            with_context(&inner, async { ExecutionContext::current() }).await
        })
        .await;
        assert_eq!(seen, inner);
    }

    #[tokio::test]
    async fn unrelated_baggage_is_kept() {
        let seen = iii_helpers::observability::run_with_baggage(&[("other.key", "x")], async {
            with_context(&full(), async {
                iii_helpers::observability::get_all_baggage()
            })
            .await
        })
        .await;
        assert_eq!(seen["other.key"], "x");
        assert_eq!(seen["iii.session.id"], "s_1");
    }

    #[test]
    fn child_replaces_the_activity_and_keeps_the_root() {
        let child = full().child("default:shell:shell.job:j1");
        assert_eq!(
            child.activity_id.as_deref(),
            Some("default:shell:shell.job:j1")
        );
        assert_eq!(child.root_activity_id, full().root_activity_id);
        assert_eq!(child.session_id, full().session_id);
    }

    #[test]
    fn child_without_a_root_takes_the_previous_activity_as_root() {
        let ctx = ExecutionContext {
            activity_id: Some("a".into()),
            ..Default::default()
        };
        assert_eq!(ctx.child("b").root_activity_id.as_deref(), Some("a"));
        let none = ExecutionContext::default().child("b");
        assert_eq!(none.root_activity_id.as_deref(), Some("b"));
        assert_eq!(none.activity_id.as_deref(), Some("b"));
    }

    #[tokio::test]
    async fn spawn_keeps_the_baggage() {
        let seen = with_context(&full(), async {
            spawn(async { ExecutionContext::current() }).await.unwrap()
        })
        .await;
        assert_eq!(seen, full());
    }

    #[test]
    fn json_omits_empty_fields_and_round_trips() {
        let ctx = ExecutionContext {
            session_id: Some("s".into()),
            ..Default::default()
        };
        let json = serde_json::to_value(&ctx).unwrap();
        assert_eq!(json, serde_json::json!({ "session_id": "s" }));
        assert_eq!(
            serde_json::from_value::<ExecutionContext>(json).unwrap(),
            ctx
        );
    }
}
