//! `harness::observers::list` / `harness::observers::dispose` — the read and
//! teardown surface over the durable binding store (the console's data source,
//! and any owner's introspection).
//!
//! `engine::observers::list` cannot serve this: every agent observer targets
//! the internal delivery hop and the engine never reports its metadata, so it
//! knows neither the owner nor the delivery shape. The store is the authority
//! — these functions expose it as data: the observed function, its args and
//! filters, the delivery target (absent = notify), label/event action,
//! conditions, lifecycle, fire count. Nothing here interprets a source, which
//! is what keeps the console compatible with functions that do not exist yet.
//!
//! Teardown goes through `dispose` rather than `engine::observers::dispose`:
//! the engine-side removal alone would orphan the durable record, leaving
//! `observing` true forever on an observer that can no longer fire.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bindings::{Binding, ConditionSpec};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::subscriptions::fired;

pub const OBSERVERS_LIST_ID: &str = "harness::observers::list";
pub const OBSERVERS_LIST_DESC: &str = "List the observers a session created with harness::observe: observer id, observed \
     function with its args and filters, target (absent = notifies the owner), label, \
     conditions, lifecycle, and fire count. In-turn calls may omit `session_id` and see only \
     their own session's. Outside a turn, `function_id` without `session_id` lists every \
     session's observers of that function, each with its `session_id` and `title`.";

pub const OBSERVERS_DISPOSE_ID: &str = "harness::observers::dispose";
pub const OBSERVERS_DISPOSE_DESC: &str = "Remove one observer a session created, by observer id (the engine observer and the \
     durable record); removing an active observer that notifies its parked owner tells the owner. `session_id` must name \
     the owner; in-turn calls may omit it.";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ObserversListRequest {
    /// Owner session whose observers to list; in-turn calls may omit it (the
    /// calling session is injected).
    #[serde(default)]
    pub session_id: Option<String>,
    /// Only the observers of this function. Without `session_id`, across
    /// every session: for an app that shows them all, never for a turn.
    #[serde(default)]
    pub function_id: Option<String>,
}

/// One binding, as data. `function_id`, `args` and `filters` are what its
/// observer observes.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ObserverRow {
    pub observer_id: String,
    /// The same observer in `engine::observers::list`. Absent while the engine
    /// has none for it: a binding is stored before it observes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_observer_id: Option<String>,
    /// The session that owns it, when the list spans sessions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// That session's title, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The observed function.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    /// Where the observed function is hosted, when the observer names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filters: Option<Value>,
    /// The function a delivery calls. Absent for an observer that notifies — the delivery
    /// notifies the owner session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<ConditionSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Human-readable event text declared as `action`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    pub once: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_fires: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    pub fires: u64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ObserversListResponse {
    pub observers: Vec<ObserverRow>,
}

/// In-turn calls arrive with the caller's session injected at the dispatch
/// chokepoint; a still-absent id means an external caller that must name the
/// owner itself.
fn required_session_id(session_id: Option<&str>) -> Result<&str, HarnessError> {
    session_id.ok_or_else(|| {
        HarnessError::InvalidRequest(
            "session_id is required outside a turn — name the owning session".into(),
        )
    })
}

pub async fn list(
    deps: &Deps,
    req: ObserversListRequest,
) -> Result<ObserversListResponse, HarnessError> {
    let store = deps.bindings().await;
    let mut bindings = match (req.session_id.as_deref(), &req.function_id) {
        (None, Some(_)) => store.list().await?,
        (session_id, _) => {
            store
                .list_for_owner(required_session_id(session_id)?)
                .await?
        }
    };
    if let Some(function_id) = &req.function_id {
        bindings.retain(|b| {
            b.source
                .as_ref()
                .is_some_and(|source| source.function_id == *function_id)
        });
    }
    bindings.sort_by_key(|b| b.created_at);
    let mut observers: Vec<ObserverRow> = bindings.iter().map(row_from).collect();
    if req.session_id.is_none() {
        let titles = titles(deps, &bindings).await;
        for (row, binding) in observers.iter_mut().zip(&bindings) {
            row.title = titles.get(&binding.owner.session_id).cloned();
            row.session_id = Some(binding.owner.session_id.clone());
        }
    }
    Ok(ObserversListResponse { observers })
}

/// How many sessions' titles are read at once.
const TITLES_AT_ONCE: usize = 8;

/// How long the titles may take. Cron asks for the list with 1.5 s to answer
/// it whole, and the bindings are read before them.
const TITLES_WITHIN: Duration = Duration::from_millis(1_000);

/// The titles of the sessions that own `bindings`, as many as are read in
/// [`TITLES_WITHIN`]. One that cannot be read, or not in time, is left out: the
/// row still says whose it is.
async fn titles(deps: &Deps, bindings: &[Binding]) -> HashMap<String, String> {
    titles_within(deps, bindings, TITLES_WITHIN).await
}

async fn titles_within(
    deps: &Deps,
    bindings: &[Binding],
    within: Duration,
) -> HashMap<String, String> {
    let session = deps.session().await;
    let ids: BTreeSet<String> = bindings
        .iter()
        .map(|b| b.owner.session_id.clone())
        .collect();
    let read = ids.into_iter().map(|id| {
        let session = session.clone();
        async move {
            let summary = session.summary(&id).await.ok().flatten()?;
            (!summary.title.is_empty()).then_some((id, summary.title))
        }
    });
    let mut read = futures_util::stream::iter(read).buffer_unordered(TITLES_AT_ONCE);
    let mut titles = HashMap::new();
    let deadline = tokio::time::sleep(within);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            next = read.next() => match next {
                Some(Some((id, title))) => {
                    titles.insert(id, title);
                }
                Some(None) => {}
                None => break,
            },
            () = &mut deadline => break,
        }
    }
    titles
}

/// Project a stored binding into its wire row. Pure — the mapping IS the
/// contract the console renders from.
fn row_from(binding: &Binding) -> ObserverRow {
    let source = binding.source.as_ref();
    let target = (binding.target.function_id != crate::functions::SEND_ID)
        .then(|| binding.target.function_id.clone());
    let label = binding_label(binding).map(str::to_string);
    ObserverRow {
        observer_id: binding.id.clone(),
        engine_observer_id: binding.observer_id.clone(),
        session_id: None,
        title: None,
        function_id: source.map(|s| s.function_id.clone()),
        namespace: source.and_then(|s| s.namespace.clone()),
        args: source.and_then(|s| s.args.clone()),
        filters: source.and_then(|s| s.filters.clone()),
        target,
        conditions: binding.conditions.clone(),
        label,
        action: binding.event_action().map(str::to_string),
        once: binding.lifecycle.once,
        max_fires: binding.lifecycle.max_fires,
        expires_at: binding.lifecycle.expires_at,
        fires: binding.fires,
        created_at: binding.created_at,
    }
}

pub const OBSERVERS_WAITING_ID: &str = "harness::observers::waiting";
pub const OBSERVERS_WAITING_DESC: &str = "Every session that a live observer will notify (a notify delivery that has not \
     spent its fires), with how many and their labels. The console's chat list reads it to show \
     a finished chat as waiting on an observation rather than idle.";

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ObserversWaitingRequest {}

/// One session a live observer will notify.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct WaitingSession {
    /// The session the observer delivers into (the owner, unless the observer
    /// names another).
    pub session_id: String,
    /// How many live observers will notify it.
    pub observers: usize,
    /// Their event text (`action`), else their label, in creation order;
    /// observers with neither are only counted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ObserversWaitingResponse {
    pub sessions: Vec<WaitingSession>,
}

pub async fn waiting(
    deps: &Deps,
    _req: ObserversWaitingRequest,
) -> Result<ObserversWaitingResponse, HarnessError> {
    let bindings = deps.bindings().await.list().await?;
    Ok(ObserversWaitingResponse {
        sessions: waiting_sessions(bindings),
    })
}

/// Whether a live notifying observer among `bindings` delivers into
/// `session_id`: the rule [`waiting_sessions`] groups by, for one session.
pub(crate) fn notifies(bindings: &[Binding], session_id: &str) -> bool {
    bindings
        .iter()
        .any(|binding| live_notified_session(binding) == Some(session_id))
}

/// The session a live observer notifies; `None` for a binding that calls
/// another target or has spent its fires.
fn live_notified_session(binding: &Binding) -> Option<&str> {
    (binding.target.function_id == crate::functions::SEND_ID && !binding.is_spent())
        .then(|| crate::bindings::expiry::notified_session(binding))
}

/// Group the live notifying observers by the session they deliver into. Pure —
/// the store read is the only I/O. An observer past its deadline still counts:
/// until the expiry pass retires it, it owes its session the expiry notice,
/// which notifies it all the same (`bindings::is_active_observer`).
fn waiting_sessions(mut bindings: Vec<Binding>) -> Vec<WaitingSession> {
    bindings.sort_by_key(|b| b.created_at);
    let mut sessions: Vec<WaitingSession> = Vec::new();
    for binding in &bindings {
        let Some(session_id) = live_notified_session(binding) else {
            continue;
        };
        let label = binding
            .event_action()
            .or_else(|| binding_label(binding))
            .map(str::to_string);
        let index = match sessions.iter().position(|s| s.session_id == session_id) {
            Some(index) => index,
            None => {
                sessions.push(WaitingSession {
                    session_id: session_id.to_string(),
                    observers: 0,
                    labels: Vec::new(),
                });
                sessions.len() - 1
            }
        };
        let entry = &mut sessions[index];
        entry.observers += 1;
        if let Some(label) = label {
            entry.labels.push(label);
        }
    }
    sessions
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ObserversDisposeRequest {
    /// The observer to remove (`id` is accepted as an alias).
    // The agent's `harness::unobserve` calls this field `id` and models carry
    // that name over — a verification-run postmortem: the first teardown of
    // the run failed on a raw serde "missing field" for exactly this.
    #[serde(alias = "id")]
    pub observer_id: String,
    /// The observer's owner session; in-turn calls may omit it (the calling
    /// session is injected).
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ObserversDisposeResponse {
    /// False when no record existed (already removed) — honest, not an error.
    pub removed: bool,
}

pub async fn dispose(
    deps: &Deps,
    req: ObserversDisposeRequest,
) -> Result<ObserversDisposeResponse, HarnessError> {
    let session_id = required_session_id(req.session_id.as_deref())?;
    let store = deps.bindings().await;
    let Some(binding) = store.get(&req.observer_id).await? else {
        return Ok(ObserversDisposeResponse { removed: false });
    };
    if binding.owner.session_id != session_id {
        return Err(HarnessError::InvalidRequest(format!(
            "observer {} belongs to session {}, not {}",
            binding.id, binding.owner.session_id, session_id
        )));
    }
    let was_active_observer = crate::bindings::expiry::is_unfired_observer(&binding);
    if binding.observer_id.is_some() {
        crate::bindings::dispose_observer(deps, &binding.id).await;
    }
    store.delete(&binding.id).await?;
    // Removing an active observer from outside the owner's own turn strands
    // the parked owner silently — tell it, same as an expiry would.
    if was_active_observer {
        crate::bindings::expiry::report_observer_removed(deps, &binding, OBSERVERS_DISPOSE_ID)
            .await;
    } else {
        record_disposed(deps, &binding).await;
    }
    Ok(ObserversDisposeResponse { removed: true })
}

/// Persist the explicit removal for bindings that do not warrant notifying a
/// parked session. The active, unfired observer branch above keeps its
/// notification + custom-record pair; every other shape gets only this
/// model-invisible lifecycle record.
async fn record_disposed(deps: &Deps, binding: &Binding) {
    fired::emit(
        &deps.session().await,
        &binding.owner.session_id,
        &format!("e_obsdisposed_{}", binding.id),
        disposed_record(binding, fired::now_ms()),
    )
    .await;
}

/// Pure wire-record builder kept separate so its source/count contract can be
/// pinned without a session-manager test double.
fn disposed_record(binding: &Binding, fired_at: i64) -> fired::ObserverFired<'_> {
    fired::retirement_record(
        binding,
        fired::FireOutcome::Unregistered,
        fired::RetirementReason::Unregistered,
        Some("disposed by harness::observers::dispose"),
        fired_at,
    )
}

pub(crate) fn binding_label(binding: &Binding) -> Option<&str> {
    binding
        .dedup_key
        .as_ref()
        .and_then(|key| key.get("label"))
        .and_then(Value::as_str)
        .or_else(|| {
            binding
                .target
                .payload
                .as_ref()
                .and_then(|payload| payload.get("label"))
                .and_then(Value::as_str)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{BindingTarget, Lifecycle, OwnerScope, SourceSpec};
    use serde_json::json;

    #[test]
    fn absent_session_id_errors_with_the_external_caller_message() {
        let err = required_session_id(None).unwrap_err();
        assert!(err.to_string().contains("required outside a turn"));
        assert_eq!(required_session_id(Some("s1")).unwrap(), "s1");
    }

    fn binding(id: &str, target_fn: &str, created_at: i64) -> Binding {
        let mut target = BindingTarget::new(target_fn);
        if target_fn == crate::functions::SEND_ID {
            target.payload = Some(json!({ "session_id": "s_owner", "label": "notify-label" }));
        }
        Binding {
            id: id.into(),
            observer_id: Some(id.into()),
            source: Some(SourceSpec {
                function_id: "state::on-changed".into(),
                namespace: Some("default".into()),
                args: None,
                filters: Some(json!({
                    "input.scope": { "$eq": "run" },
                    "input.key": { "$eq": "done" },
                })),
            }),
            owner: OwnerScope {
                session_id: "s_owner".into(),
                root_session_id: None,
            },
            target,
            conditions: vec![],
            lifecycle: Lifecycle {
                once: true,
                max_fires: None,
                expires_at: Some(1_800_000_000_000),
            },
            capability: None,
            dedup_key: Some(json!({
                "function_id": "state::on-changed",
                "label": "dedup-label",
                "action": "run completion received",
            })),
            fires: 3,
            claimed_at: None,
            created_at,
        }
    }

    #[test]
    fn a_notify_row_has_no_target_and_reads_what_is_observed() {
        let row = row_from(&binding("sub_a", crate::functions::SEND_ID, 10));
        assert_eq!(row.observer_id, "sub_a");
        assert_eq!(row.function_id.as_deref(), Some("state::on-changed"));
        assert_eq!(row.namespace.as_deref(), Some("default"));
        assert_eq!(
            row.filters,
            Some(json!({ "input.scope": { "$eq": "run" }, "input.key": { "$eq": "done" } }))
        );
        assert!(row.args.is_none());
        assert!(
            row.target.is_none(),
            "an observer that notifies delivers to nobody but the owner"
        );
        assert_eq!(row.label.as_deref(), Some("dedup-label"));
        assert_eq!(row.action.as_deref(), Some("run completion received"));
        assert!(row.once);
        assert_eq!(row.expires_at, Some(1_800_000_000_000));
        assert_eq!(row.fires, 3);
    }

    #[test]
    fn a_call_row_names_its_target_and_tolerates_a_missing_dedup_key() {
        let mut b = binding("sub_b", "state::set", 20);
        b.dedup_key = None;
        let row = row_from(&b);
        assert_eq!(row.target.as_deref(), Some("state::set"));
        assert_eq!(row.function_id.as_deref(), Some("state::on-changed"));
        assert!(row.label.is_none());
        assert!(row.action.is_none());
    }

    #[test]
    fn a_notify_label_falls_back_to_the_target_payload() {
        let mut b = binding("sub_c", crate::functions::SEND_ID, 30);
        b.dedup_key = Some(json!({ "function_id": "harness::on-timer" }));
        b.source = Some(SourceSpec {
            function_id: "harness::on-timer".into(),
            namespace: None,
            args: Some(json!({ "at": 1 })),
            filters: None,
        });
        let row = row_from(&b);
        assert_eq!(row.label.as_deref(), Some("notify-label"));
        assert_eq!(row.function_id.as_deref(), Some("harness::on-timer"));
        assert_eq!(row.args, Some(json!({ "at": 1 })));
    }

    /// Two sessions' bindings of `cron::on-tick` and one of another function,
    /// listed as `request` asks.
    async fn listed(request: Value) -> Result<Vec<Value>, HarnessError> {
        let stack = crate::functions::ext_turn::tests::Stack::new().await;
        {
            let mut data = stack.data.lock().unwrap();
            for (id, owner, function_id, created_at) in [
                ("sub_b", "s_b", "cron::on-tick", 2),
                ("sub_a", "s_a", "cron::on-tick", 1),
                ("sub_c", "s_a", "state::on-changed", 3),
            ] {
                let mut row = binding(id, "state::set", created_at);
                row.owner.session_id = owner.into();
                row.source.as_mut().unwrap().function_id = function_id.into();
                row.observer_id = (id == "sub_a").then(|| "sdk:sub_a".into());
                let key = (crate::state::BINDING_SCOPE.into(), id.into());
                data.state.insert(key, serde_json::to_value(row).unwrap());
            }
            data.sessions.insert(
                "s_a".into(),
                json!({ "session_id": "s_a", "title": "Weekly report" }),
            );
            data.sessions
                .insert("s_b".into(), json!({ "session_id": "s_b" }));
        }
        let request = serde_json::from_value(request).unwrap();
        let rows = list(&stack.deps, request).await?.observers;
        Ok(rows
            .into_iter()
            .map(|row| serde_json::to_value(row).unwrap())
            .collect())
    }

    #[tokio::test]
    async fn a_function_with_no_session_lists_its_observers_across_sessions() {
        let rows = listed(json!({ "function_id": "cron::on-tick" }))
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["observer_id"], "sub_a");
        assert_eq!(rows[0]["engine_observer_id"], "sdk:sub_a");
        assert_eq!(rows[0]["session_id"], "s_a");
        assert_eq!(rows[0]["title"], "Weekly report");
        assert_eq!(rows[0]["label"], "dedup-label");
        assert_eq!(rows[1]["session_id"], "s_b");
        assert!(rows[1].get("title").is_none());
        assert!(
            rows[1].get("engine_observer_id").is_none(),
            "the engine has none for it yet"
        );
    }

    /// Cron waits a moment for the list: the titles are read a few at a time,
    /// and what is not read by then is left out.
    #[tokio::test]
    async fn titles_are_read_a_few_at_a_time_and_only_while_cron_waits() {
        let stack = crate::functions::ext_turn::tests::Stack::new().await;
        let answering: Vec<String> = (0..4).map(|n| format!("s_0{n}")).collect();
        let silent: Vec<String> = (10..22).map(|n| format!("s_{n}")).collect();
        let mut bindings = Vec::new();
        {
            let mut data = stack.data.lock().unwrap();
            for id in &answering {
                let title = format!("Report {id}");
                data.sessions
                    .insert(id.clone(), json!({ "session_id": id, "title": title }));
            }
            data.silent.extend(silent.iter().cloned());
        }
        for (n, owner) in answering.iter().chain(&silent).enumerate() {
            let mut row = binding(&format!("sub_{n}"), "state::set", 1);
            row.owner.session_id = owner.clone();
            bindings.push(row);
        }
        let started = std::time::Instant::now();
        let titles = titles_within(&stack.deps, &bindings, Duration::from_millis(300)).await;
        assert!(
            started.elapsed() < Duration::from_millis(800),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(titles.len(), answering.len());
        assert_eq!(titles["s_02"], "Report s_02");
        let data = stack.data.lock().unwrap();
        let asked = data.calls.iter();
        let asked = asked
            .filter(|(function, _)| function == "session::get")
            .count();
        assert_eq!(asked, answering.len() + TITLES_AT_ONCE);
    }

    #[tokio::test]
    async fn a_session_bounds_the_list_whatever_function_it_names() {
        let rows = listed(json!({ "session_id": "s_a", "function_id": "cron::on-tick" }))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["observer_id"], "sub_a");
        assert!(rows[0].get("session_id").is_none() && rows[0].get("title").is_none());
        let rows = listed(json!({ "session_id": "s_a" })).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert!(listed(json!({})).await.is_err());
    }

    #[test]
    fn disposing_a_recurring_call_builds_one_complete_custom_record() {
        let mut b = binding("sub_call", "state::set", 30);
        b.lifecycle.once = false;
        b.lifecycle.max_fires = Some(10);
        b.fires = 4;

        assert!(
            !crate::bindings::expiry::is_unfired_observer(&b),
            "a call must take the custom-only branch"
        );
        let record = serde_json::to_value(disposed_record(&b, 42)).unwrap();
        assert_eq!(record["observer_id"], "sub_call");
        assert_eq!(record["target"], "state::set");
        assert_eq!(record["function_id"], "state::on-changed");
        assert_eq!(record["filters"]["input.key"]["$eq"], "done");
        assert_eq!(record["action"], "run completion received");
        assert_eq!(record["fires"], 4);
        assert_eq!(record["outcome"], "unregistered");
        assert_eq!(record["retirement_reason"], "unregistered");
        assert_eq!(record["retired"], true);
        assert_eq!(record["fired_at"], 42);
        assert!(record.get("payload").is_none());
    }

    /// `id` is the field name `harness::unobserve` uses; both spellings must
    /// deserialize to the same request.
    #[test]
    fn dispose_accepts_id_alias_for_observer_id() {
        let canonical: ObserversDisposeRequest =
            serde_json::from_value(json!({ "observer_id": "sub_a" })).unwrap();
        assert_eq!(canonical.observer_id, "sub_a");
        let aliased: ObserversDisposeRequest =
            serde_json::from_value(json!({ "id": "sub_a" })).unwrap();
        assert_eq!(aliased.observer_id, "sub_a");
    }

    fn live(mut b: Binding) -> Binding {
        b.fires = 0;
        b
    }

    #[test]
    fn waiting_groups_live_observers_by_the_session_they_notify() {
        let mut other = live(binding("w_other", crate::functions::SEND_ID, 3));
        other.target.payload = Some(json!({ "session_id": "s_parent" }));
        other.dedup_key = None;
        let mut recurring = live(binding("w_cron", crate::functions::SEND_ID, 2));
        recurring.lifecycle = Lifecycle::default();
        recurring.fires = 7;
        recurring.dedup_key = Some(json!({ "label": "every hour" }));
        let sessions = waiting_sessions(vec![
            other,
            recurring,
            live(binding("w_first", crate::functions::SEND_ID, 1)),
        ]);
        assert_eq!(
            sessions,
            vec![
                WaitingSession {
                    session_id: "s_owner".into(),
                    observers: 2,
                    labels: vec!["run completion received".into(), "every hour".into()],
                },
                WaitingSession {
                    session_id: "s_parent".into(),
                    observers: 1,
                    labels: vec![],
                },
            ]
        );
    }

    #[test]
    fn waiting_skips_reactions_and_spent_observers() {
        let spent = binding("w_spent", crate::functions::SEND_ID, 1);
        assert!(spent.is_spent());
        let reaction = live(binding("r_call", "state::set", 2));
        assert!(waiting_sessions(vec![spent, reaction]).is_empty());
    }

    #[test]
    fn notifies_names_the_session_a_live_observer_delivers_into() {
        let observer = live(binding("w_job", crate::functions::SEND_ID, 1));
        assert!(notifies(std::slice::from_ref(&observer), "s_owner"));
        assert!(!notifies(std::slice::from_ref(&observer), "s_someone_else"));
        let mut elsewhere = observer.clone();
        elsewhere.target.payload = Some(json!({ "session_id": "s_parent" }));
        assert!(notifies(std::slice::from_ref(&elsewhere), "s_parent"));
        assert!(!notifies(&[elsewhere], "s_owner"));
        let spent = binding("w_spent", crate::functions::SEND_ID, 2);
        let reaction = live(binding("r_call", "state::set", 3));
        assert!(!notifies(&[spent, reaction], "s_owner"));
    }
}
