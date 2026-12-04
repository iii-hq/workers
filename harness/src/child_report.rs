//! A spawned child's report: a harness-owned once wake on the parent, armed by
//! an in-turn `harness::spawn` before the child is seeded and settled here when
//! the child's turn ends for good. Its source `harness::child-report` is no
//! registered function: nothing observes it, and agents cannot
//! (`subscriptions::is_forbidden_source`).

use crate::bindings::{Binding, BindingTarget, Lifecycle, OwnerScope, ReserveOutcome, SourceSpec};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::observer_deliver::{self, WAKE_TEXT_MAX, truncate_chars};
use crate::types::message::AgentMessage;
use crate::types::turn::{ParentLink, TurnRecord};
use serde_json::{Value, json};

pub const SOURCE_ID: &str = "harness::child-report";
pub const EXPIRY_MS: i64 = 6 * 60 * 60 * 1000;
const MODE_KEY: &str = "report";
/// A child's error is a single header field, so it stays short.
const ERROR_MAX: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    All,
    Failures,
}

/// The report's mode; `None` for any other binding.
pub fn mode(b: &Binding) -> Option<Mode> {
    let s = b.source.as_ref().filter(|s| s.function_id == SOURCE_ID)?;
    Some(match s.args.as_ref().and_then(|a| a[MODE_KEY].as_str()) {
        Some("failures") => Mode::Failures,
        _ => Mode::All,
    })
}

/// A wake the parent armed on the work itself; a deadline timer is not one.
pub(crate) fn is_own_wake(b: &Binding) -> bool {
    mode(b).is_none()
        && b.source
            .as_ref()
            .is_some_and(|s| s.function_id != crate::timer::ON_TIMER_FN)
}

/// Failures when the parent already waits, in this turn, on a wake of its own.
pub fn spawn_mode(bindings: &[Binding], parent: &TurnRecord) -> Mode {
    let own = bindings.iter().any(|b| {
        is_own_wake(b)
            && b.created_at >= parent.created_at
            && crate::bindings::parks_turn(b, parent.created_at, &parent.took_wakes)
    });
    if own { Mode::Failures } else { Mode::All }
}

/// How a child's turn ended, read from its final record.
pub struct Ending {
    turn_id: String,
    /// The terminal write: a report armed later is a re-task this turn never saw.
    ended_at: i64,
    status: &'static str,
    stop_reason: Option<String>,
    error: Option<String>,
    reply: Option<String>,
    shortened: bool,
}

impl Ending {
    pub fn of(record: &TurnRecord, status: &'static str) -> Self {
        let full = record.result.as_ref().map(|v| match v {
            Value::String(s) => s.clone(),
            other => serde_json::to_string(other).unwrap_or_default(),
        });
        Self {
            turn_id: record.turn_id.clone(),
            ended_at: record.updated_at,
            status,
            stop_reason: record.stop_reason.clone(),
            error: record
                .result_error
                .as_ref()
                .map(|e| truncate_chars(&e.replace('\n', " "), ERROR_MAX)),
            shortened: full
                .as_ref()
                .is_some_and(|r| r.chars().nth(WAKE_TEXT_MAX).is_some()),
            reply: full.map(|r| truncate_chars(&r, WAKE_TEXT_MAX)),
        }
    }

    fn cancelled(&self) -> bool {
        self.status == "cancelled"
    }

    pub fn failure(&self) -> bool {
        self.status == "failed" || self.stop_reason.as_deref() == Some("max_turns")
    }
}

/// What the parent reads when `child`'s turn ends; capped like any wake text.
pub fn text(b: &Binding, child: &str, e: &Ending) -> String {
    let args = b.source.as_ref().and_then(|s| s.args.as_ref());
    let name = args.and_then(|a| a["name"].as_str()).unwrap_or("child");
    let (t, s) = (&e.turn_id, e.status);
    let mut out = if e.failure() {
        // This opening is parsed by deepwork: keep it byte for byte.
        let mut head = format!("[notification] child ended: session {child} (turn {t}) status={s}");
        if let Some(r) = &e.stop_reason {
            head.push_str(&format!(" stop_reason={r}"));
        }
        if let Some(err) = &e.error {
            head.push_str(&format!(" error={err}"));
        }
        let why = if e.stop_reason.as_deref() == Some("max_turns") {
            "ran out of steps before finishing"
        } else {
            "did not finish its task"
        };
        format!("{head}. {name} {why}.")
    } else {
        format!("[notification] child {name} finished: session {child} (turn {t}) status={s}.")
    };
    match &e.reply {
        Some(reply) if e.failure() => out.push_str(&format!(" Its last reply:\n{reply}")),
        Some(reply) => out.push_str(&format!(" Its final reply:\n{reply}")),
        None => out.push_str(&format!(" {name} left no reply.")),
    }
    if e.failure() && mode(b) == Some(Mode::Failures) {
        out.push_str("\nIf a wake of yours watches its work, read that destination now: its result is there, or it ended without writing it.");
    }
    if e.shortened {
        out.push_str(&format!(
            "\n[shortened: this shows only the first {WAKE_TEXT_MAX} characters of the reply. Before answering anything about it, read it in full with harness::status {{\"session_id\":\"{child}\",\"verbose\":true}}.]"
        ));
    }
    out
}

/// Beside every `emit_completed`. Detached: the caller holds the child's lock, and
/// delivery takes the parent's (AB-BA, see `deferred::resolve_parent`).
pub(crate) fn on_completed(deps: &Deps, record: &TurnRecord, terminal: bool, status: &'static str) {
    use iii_helpers::observability::opentelemetry::{Context, trace::FutureExt as _};
    // A direct spawn's display parent may re-task it in-turn; its turn keeps no parent link.
    let parent = record
        .parent
        .as_ref()
        .map(|p| &p.session_id)
        .or(record.display_parent_session_id.as_ref());
    let Some(parent) = parent.filter(|_| terminal) else {
        return;
    };
    let ending = Ending::of(record, status);
    let (deps, parent, child) = (deps.clone(), parent.clone(), record.session_id.clone());
    tokio::spawn(
        async move { settle(&deps, &parent, &child, ending).await }
            .with_context(Context::current()),
    );
}

/// The parent's unfired reports on `child`'s turn that ended at `ended_at`: one that
/// reports everything first, then oldest.
async fn reports_for(
    deps: &Deps,
    owner: &str,
    child: &str,
    ended_at: i64,
) -> Result<Vec<Binding>, HarnessError> {
    let mut reports: Vec<Binding> = deps
        .bindings()
        .await
        .list_for_owner(owner)
        .await?
        .into_iter()
        .filter(|b| is_report_on(b, child) && b.created_at <= ended_at)
        .collect();
    reports.sort_by_key(|b| (mode(b) == Some(Mode::Failures), b.created_at));
    Ok(reports)
}

fn is_report_on(b: &Binding, child: &str) -> bool {
    mode(b).is_some()
        && b.fires == 0
        && b.source
            .as_ref()
            .and_then(|s| s.args.as_ref())
            .is_some_and(|a| a["session_id"] == child)
}

const RETRY_DELAYS_S: [u64; 3] = [1, 2, 4];

/// Deliver one of the parent's reports on `child`, or retire them all quietly.
pub(crate) async fn settle(deps: &Deps, parent: &str, child: &str, ending: Ending) {
    let mut found = reports_for(deps, parent, child, ending.ended_at).await;
    for delay in RETRY_DELAYS_S {
        let Err(error) = &found else { break };
        // A transient store error must not strand the parent until the 6 h deadline.
        tracing::warn!(parent, child, %error, "child report lookup failed; retrying");
        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        found = reports_for(deps, parent, child, ending.ended_at).await;
    }
    let reports = match found {
        Ok(reports) if reports.is_empty() => return,
        Ok(reports) => reports,
        Err(error) => {
            tracing::warn!(parent, child, %error, "child report lookup failed; its 6 h deadline tells the parent");
            return;
        }
    };
    // A cancelled child never speaks: nearly every cancel is a stop or a deletion.
    if ending.cancelled() {
        return retire_quietly(deps, parent, &reports).await;
    }
    if crate::bindings::expiry::stopped_turn(deps, parent)
        .await
        .is_some()
    {
        return retire_quietly(deps, parent, &reports).await;
    }
    let (first, rest) = reports.split_first().expect("non-empty");
    // Before the fire, so `first` keeps the parent parked meanwhile.
    retire(deps, rest).await;
    if mode(first) == Some(Mode::Failures)
        && (!ending.failure() || !parent_waits(deps, parent).await)
    {
        retire(deps, std::slice::from_ref(first)).await;
        return;
    }
    let event = Value::String(text(first, child, &ending));
    for delay in std::iter::once(0).chain(RETRY_DELAYS_S) {
        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        match observer_deliver::handle(
            deps,
            event.clone(),
            Some(json!({ "__binding": first.id })),
            None,
        )
        .await
        {
            Ok(r) if r.delivered => return,
            // `handle` reports a store error as a non-delivery: that one is transient.
            Ok(r) if r.gate.as_deref() != Some("store") => {
                tracing::info!(binding = %first.id, gate = ?r.gate, note = ?r.note, "child report not delivered");
                return;
            }
            Ok(r) => {
                tracing::warn!(binding = %first.id, note = ?r.note, "child report delivery hit a store error")
            }
            Err(error) => {
                tracing::warn!(binding = %first.id, %error, "child report delivery failed")
            }
        }
        // Retry only before the claim: `handle` retires a claimed report whatever its dispatch did.
        if !matches!(deps.bindings().await.get(&first.id).await, Ok(Some(b)) if b.fires == 0) {
            return;
        }
    }
}

/// A failures-only report speaks only to a parent still waiting: running, or parked on its own wake.
async fn parent_waits(deps: &Deps, parent: &str) -> bool {
    let timeout = deps.cfg().await.session_timeout_ms;
    match crate::state::get_turn_unhydrated(&deps.iii, parent, timeout).await {
        Ok(Some(p)) => {
            !p.status.is_terminal() || crate::bindings::session_expects_wake(deps, &p).await
        }
        Ok(None) => false,
        // One notice beats a stall.
        Err(_) => true,
    }
}

/// Delete with no message and no record. True when this caller deleted one.
async fn retire(deps: &Deps, reports: &[Binding]) -> bool {
    let store = deps.bindings().await;
    let mut any = false;
    for b in reports {
        match store.delete_if_unchanged(b).await {
            Ok(deleted) => any |= deleted,
            Err(error) => tracing::warn!(binding = %b.id, %error, "child report retirement failed"),
        }
    }
    any
}

/// Retire under the parent's lock, so the parent's own finalize either ran first (parked:
/// end its exchange here) or runs after (it finds no wake and ends terminal).
async fn retire_quietly(deps: &Deps, parent: &str, reports: &[Binding]) {
    let guard = deps.locks.guard(parent).await;
    let record = match read_turn(deps, parent).await {
        Ok(Some(record)) => record,
        Ok(None) => {
            retire(deps, reports).await;
            return;
        }
        // Left armed: its expiry wakes or closes the parent; retired, nothing would.
        Err(_) => return,
    };
    if !retire(deps, reports).await {
        return;
    }
    close_if_parked(deps, parent, &record, reports, guard).await;
}

/// End the exchange `record` left open when `dropped` parked it and nothing else is
/// left to end it. Takes the held session guard: the closer takes the lock itself.
async fn close_if_parked(
    deps: &Deps,
    session_id: &str,
    record: &TurnRecord,
    dropped: &[Binding],
    guard: tokio::sync::OwnedMutexGuard<()>,
) {
    // Only a report that parked the last turn leaves an exchange to end.
    let parked = dropped
        .iter()
        .any(|b| crate::bindings::parks_turn(b, record.created_at, &record.took_wakes));
    if !parked || !record.status.is_terminal() || record.exchange_finished || record.continues {
        return;
    }
    if matches!(
        crate::functions::delete_session_tree::guard_owner(deps, session_id).await,
        Ok(Some(_))
    ) {
        return;
    }
    // The closer's turn_id filter guards the gap.
    drop(guard);
    crate::turn_loop::finish_stopped_exchange(deps, session_id, &record.turn_id).await;
}

/// A stopped or deleted session waits on no child: they are cancelled with it.
/// Lock-free: `finalize_cancelled` calls it under the session lock, and `stop::handle`
/// before its cancel fan-out, where a running turn still holds the lock.
pub(crate) async fn drop_own_reports(deps: &Deps, session_id: &str) -> Vec<Binding> {
    let store = deps.bindings().await;
    let owned = match store.list_for_owner(session_id).await {
        Ok(owned) => owned,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not list a stopped session's child reports");
            return Vec::new();
        }
    };
    let mut dropped = Vec::new();
    for b in owned
        .into_iter()
        .filter(|b| mode(b).is_some() && b.fires == 0)
    {
        if matches!(store.delete_if_unchanged(&b).await, Ok(true)) {
            dropped.push(b);
        }
    }
    dropped
}

/// End the exchange of a session whose last turn `dropped` reports had parked, once no
/// other wake is left.
pub(crate) async fn close_parked(deps: &Deps, session_id: &str, dropped: &[Binding]) {
    if dropped.is_empty() {
        return;
    }
    let guard = deps.locks.guard(session_id).await;
    match read_turn(deps, session_id).await {
        Ok(Some(record)) => close_if_parked(deps, session_id, &record, dropped, guard).await,
        Ok(None) => {}
        Err(error) => {
            tracing::warn!(session_id, %error, "could not read a stopped session to end its exchange")
        }
    }
}

/// A session's turn, read again after a transient failure: a lost read strands a parked parent.
async fn read_turn(deps: &Deps, session_id: &str) -> Result<Option<TurnRecord>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut record = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    for delay in [1, 2] {
        let Err(error) = &record else { break };
        tracing::warn!(session_id, %error, "turn read failed; retrying");
        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        record = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    }
    record
}

/// A deleted child sends no completion when it was parked: release whoever waits on it.
pub(crate) async fn child_gone(deps: &Deps, child: &str) {
    let all = match deps.bindings().await.list().await {
        Ok(all) => all,
        Err(error) => {
            tracing::warn!(child, %error, "could not list a deleted child's reports");
            return;
        }
    };
    let mut by_owner: std::collections::BTreeMap<String, Vec<Binding>> = Default::default();
    for b in all.into_iter().filter(|b| is_report_on(b, child)) {
        by_owner
            .entry(b.owner.session_id.clone())
            .or_default()
            .push(b);
    }
    for (owner, reports) in by_owner {
        retire_quietly(deps, &owner, &reports).await;
    }
}

/// What a spawn's result tells the parent about its report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    /// No report: a direct spawn, or a self-target one.
    Off,
    On(Mode),
    /// The parent already holds `MAX_BINDINGS_PER_SESSION` bindings.
    Capacity,
}

pub(crate) enum Armed {
    Created(Binding),
    /// A redriven spawn found the report its first run stored.
    Standing(Binding),
    Capacity,
}

impl Armed {
    pub(crate) fn report(&self) -> Report {
        match self {
            Armed::Created(b) | Armed::Standing(b) => Report::On(mode(b).unwrap_or(Mode::All)),
            Armed::Capacity => Report::Capacity,
        }
    }
}

/// Store the parent's report on `child` before the child is seeded, so no end can miss it.
pub(crate) async fn arm(
    deps: &Deps,
    link: &ParentLink,
    parent: &TurnRecord,
    child: &str,
    name: &str,
) -> Result<Armed, HarnessError> {
    let store = deps.bindings().await;
    let report = match store.list_for_owner(&link.session_id).await {
        Ok(owned) => spawn_mode(&owned, parent),
        Err(error) => {
            // A double report costs one short turn; a lost one strands the parent.
            tracing::warn!(%error, "child report: own-wake read failed; reporting everything");
            Mode::All
        }
    };
    let now = AgentMessage::now_ms();
    let binding = Binding {
        id: crate::ids::child_report_binding_id(&link.turn_id, &link.function_call_id),
        observer_id: None,
        source: Some(SourceSpec {
            function_id: SOURCE_ID.into(),
            namespace: None,
            args: Some(json!({
                "session_id": child,
                "name": name,
                MODE_KEY: match report { Mode::All => "all", Mode::Failures => "failures" },
            })),
            filters: None,
        }),
        owner: OwnerScope {
            session_id: link.session_id.clone(),
            root_session_id: None,
        },
        target: BindingTarget {
            function_id: crate::functions::SEND_ID.into(),
            payload: Some(json!({ "session_id": link.session_id })),
            event_into: None,
        },
        conditions: vec![],
        lifecycle: Lifecycle {
            once: true,
            max_fires: None,
            expires_at: Some(now + EXPIRY_MS),
        },
        capability: None,
        // The ADE row's label and action; no duplicate probe matches a binding without an observer.
        dedup_key: Some(
            json!({ "label": format!("child {name}"), "action": format!("child {name} ends") }),
        ),
        fires: 0,
        claimed_at: None,
        created_at: now,
    };
    match store.reserve(&binding).await {
        Ok(ReserveOutcome::Reserved) => {
            crate::bindings::expiry::arm(deps, &binding);
            Ok(Armed::Created(binding))
        }
        Ok(ReserveOutcome::Capacity) => Ok(Armed::Capacity),
        // The candidate itself is expired or spent: only a broken clock does that.
        Ok(ReserveOutcome::Exhausted) => Err(HarnessError::Internal(
            "child report expired at arm time".into(),
        )),
        // A redriven step re-runs this call (a spawn is not checkpointed as dispatched).
        Err(e) => match store.get(&binding.id).await {
            Ok(Some(b)) if is_report_on(&b, child) || b.fires > 0 => Ok(Armed::Standing(b)),
            // A redriven spawn without a session id created a new child: the report follows it.
            Ok(Some(b)) => {
                let mut next = b.clone();
                if let Some(args) = next.source.as_mut().and_then(|s| s.args.as_mut()) {
                    args["session_id"] = json!(child);
                }
                match store.replace_if_unchanged(&b, &next).await {
                    Ok(true) => Ok(Armed::Standing(next)),
                    _ => Err(e),
                }
            }
            _ => Err(e),
        },
    }
}

/// An own wake armed after this turn's spawns: their reports now speak only on failure.
pub(crate) async fn report_failures_only(deps: &Deps, owner: &str, turn_created_at: i64) {
    let store = deps.bindings().await;
    // On a read error the worst case is one extra report.
    let Ok(owned) = store.list_for_owner(owner).await else {
        return;
    };
    for b in owned
        .iter()
        .filter(|b| mode(b) == Some(Mode::All) && b.fires == 0 && b.created_at >= turn_created_at)
    {
        let mut next = b.clone();
        if let Some(args) = next.source.as_mut().and_then(|s| s.args.as_mut()) {
            args[MODE_KEY] = json!("failures");
        }
        // A fire that claimed first wins.
        let _ = store.replace_if_unchanged(b, &next).await;
    }
}

/// Roll back a report whose child was never seeded.
pub(crate) async fn disarm(deps: &Deps, b: &Binding) {
    let _ = deps.bindings().await.delete_if_unchanged(b).await;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::bindings::{BindingTarget, Lifecycle, OwnerScope, SourceSpec};
    use serde_json::json;

    /// The binding an in-turn spawn arms for its parent `owner` on `child`.
    pub(crate) fn report_binding(id: &str, owner: &str, child: &str, mode: Mode) -> Binding {
        let report = match mode {
            Mode::All => "all",
            Mode::Failures => "failures",
        };
        Binding {
            id: id.into(),
            observer_id: None,
            source: Some(SourceSpec {
                function_id: SOURCE_ID.into(),
                namespace: None,
                args: Some(json!({ "session_id": child, "name": "Reader", "report": report })),
                filters: None,
            }),
            owner: OwnerScope {
                session_id: owner.into(),
                root_session_id: None,
            },
            target: BindingTarget {
                function_id: crate::functions::SEND_ID.into(),
                payload: Some(json!({ "session_id": owner })),
                event_into: None,
            },
            conditions: vec![],
            lifecycle: Lifecycle {
                once: true,
                max_fires: None,
                expires_at: Some(1000 + EXPIRY_MS),
            },
            capability: None,
            dedup_key: Some(json!({ "label": "child Reader", "action": "child Reader ends" })),
            fires: 0,
            claimed_at: None,
            created_at: 1000,
        }
    }

    /// A once wake to `harness::send` on `function_id`, created at `created_at`.
    fn wake(function_id: &str, created_at: i64) -> Binding {
        let mut b = report_binding("w_1", "p", "c", Mode::All);
        b.source = Some(SourceSpec {
            function_id: function_id.into(),
            namespace: None,
            args: None,
            filters: None,
        });
        b.dedup_key = None;
        b.created_at = created_at;
        b
    }

    fn parent() -> TurnRecord {
        let mut turn = crate::types::turn::tests::record();
        turn.created_at = 1000;
        turn
    }

    /// The child's ended turn, with its `result`, `result_error` and `stop_reason`.
    fn ended(
        result: Option<serde_json::Value>,
        error: Option<&str>,
        stop: Option<&str>,
    ) -> TurnRecord {
        let mut r = crate::types::turn::tests::record();
        r.turn_id = "t_c".into();
        r.session_id = "s_c".into();
        r.result = result;
        r.result_error = error.map(Into::into);
        r.stop_reason = stop.map(Into::into);
        r
    }

    fn all() -> Binding {
        report_binding("cr_1", "s_p", "s_c", Mode::All)
    }

    #[test]
    fn a_success_names_the_child_and_carries_its_reply() {
        let r = ended(Some(json!("42")), None, None);
        assert_eq!(
            text(&all(), "s_c", &Ending::of(&r, "completed")),
            "[notification] child Reader finished: session s_c (turn t_c) status=completed. Its final reply:\n42"
        );
    }

    #[test]
    fn a_json_result_is_compact_json() {
        let r = ended(Some(json!({ "a": 1 })), None, None);
        assert!(
            text(&all(), "s_c", &Ending::of(&r, "completed"))
                .ends_with("Its final reply:\n{\"a\":1}")
        );
    }

    #[test]
    fn no_reply_says_so() {
        let r = ended(None, None, None);
        assert!(
            text(&all(), "s_c", &Ending::of(&r, "completed"))
                .ends_with("status=completed. Reader left no reply.")
        );
    }

    #[test]
    fn a_failure_opens_with_the_line_deepwork_parses() {
        let r = ended(None, Some("boom\nline2"), None);
        let t = text(&all(), "s_c", &Ending::of(&r, "failed"));
        assert!(
            t.starts_with("[notification] child ended: session s_c (turn t_c) status=failed error=boom line2. Reader did not finish its task."),
            "{t}"
        );
        assert!(t.ends_with("Reader left no reply."), "{t}");
    }

    #[test]
    fn max_turns_is_a_failure_with_its_last_reply() {
        let r = ended(Some(json!("partial")), None, Some("max_turns"));
        let e = Ending::of(&r, "completed");
        assert!(e.failure());
        assert_eq!(
            text(&all(), "s_c", &e),
            "[notification] child ended: session s_c (turn t_c) status=completed stop_reason=max_turns. Reader ran out of steps before finishing. Its last reply:\npartial"
        );
    }

    #[test]
    fn a_failures_only_report_points_at_the_watched_destination() {
        let b = report_binding("cr_1", "s_p", "s_c", Mode::Failures);
        let r = ended(None, Some("boom"), None);
        let t = text(&b, "s_c", &Ending::of(&r, "failed"));
        assert!(
            t.ends_with("\nIf a wake of yours watches its work, read that destination now: its result is there, or it ended without writing it."),
            "{t}"
        );
    }

    #[test]
    fn an_error_is_one_line_and_capped() {
        let r = ended(None, Some(&"x\n".repeat(500)), None);
        let t = text(&all(), "s_c", &Ending::of(&r, "failed"));
        let header = t.split(". Reader").next().unwrap();
        assert!(!header.contains('\n'), "{header}");
        let error = header.split(" error=").nth(1).unwrap();
        assert!(error.ends_with(" …(truncated)"), "{error}");
        assert!(error.chars().count() <= ERROR_MAX + " …(truncated)".chars().count());
    }

    #[test]
    fn a_long_reply_is_cut_with_the_verbose_status_hint() {
        let exact = ended(Some(json!("y".repeat(8000))), None, None);
        assert!(!text(&all(), "s_c", &Ending::of(&exact, "completed")).contains("[shortened"));
        let long = ended(Some(json!("y".repeat(8001))), None, None);
        let t = text(&all(), "s_c", &Ending::of(&long, "completed"));
        assert!(t.contains(" …(truncated)"));
        assert!(
            t.ends_with("\n[shortened: this shows only the first 8000 characters of the reply. Before answering anything about it, read it in full with harness::status {\"session_id\":\"s_c\",\"verbose\":true}.]"),
            "{}",
            &t[t.len() - 300..]
        );
        assert!(t.chars().count() < 8_700);
    }

    #[test]
    fn only_the_pseudo_source_has_a_mode() {
        assert_eq!(
            mode(&report_binding("cr_a", "p", "c", Mode::All)),
            Some(Mode::All)
        );
        assert_eq!(
            mode(&report_binding("cr_f", "p", "c", Mode::Failures)),
            Some(Mode::Failures)
        );
        assert_eq!(
            mode(&wake(crate::bindings::STATE_ON_CHANGED_FN, 1000)),
            None
        );
        let mut sourceless = wake(crate::bindings::STATE_ON_CHANGED_FN, 1000);
        sourceless.source = None;
        assert_eq!(mode(&sourceless), None);
    }

    #[test]
    fn spawn_mode_counts_only_own_non_timer_wakes_of_this_turn() {
        let parent = parent();
        let state = crate::bindings::STATE_ON_CHANGED_FN;
        assert_eq!(spawn_mode(&[wake(state, 1000)], &parent), Mode::Failures);
        assert_eq!(
            spawn_mode(&[wake(state, 999)], &parent),
            Mode::All,
            "a wake from an earlier turn"
        );
        assert_eq!(
            spawn_mode(&[wake(crate::timer::ON_TIMER_FN, 1000)], &parent),
            Mode::All,
            "a deadline timer"
        );
        for m in [Mode::All, Mode::Failures] {
            assert_eq!(
                spawn_mode(&[report_binding("cr_a", "p", "c", m)], &parent),
                Mode::All,
                "another child's report"
            );
        }
        let mut claimed = wake(state, 1000);
        claimed.fires = 1;
        claimed.claimed_at = Some(2000);
        let mut took = parent.clone();
        took.took_wakes = vec![claimed.id.clone()];
        assert_eq!(spawn_mode(&[claimed], &took), Mode::All, "a taken wake");
        let mut standing = wake(state, 1000);
        standing.lifecycle.once = false;
        assert_eq!(
            spawn_mode(&[standing], &parent),
            Mode::All,
            "a standing observer"
        );
    }
}
