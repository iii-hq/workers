//! The policies (ARCHITECTURE §6.5): deterministic rules the person wrote,
//! `when` something happens `do` something. No model decides anything here.
//! `notify` and `ask` raise an attention item; `pause` and `stop` go through
//! the command gateway with the actor `{type: "policy", id}`, and only for an
//! activity that is managed, able, alone (no other activity uses it), not an
//! orphan and not observed. [`validate`] refuses a rule that could never do
//! what it says, naming the rule and why.

use std::collections::BTreeSet;
use std::sync::Arc;

use iii_activity::{Actor, Authority, Origin, now_ms};
use rusqlite::{Connection, params};
use serde_json::json;

use crate::attention;
use crate::config::{self, KindBudget, Policy, PolicyConfig};
use crate::ctx::Ctx;
use crate::types::{Inactive, PreviewRequest, ProviderRow};

const WHENS: [&str; 6] = [
    "budget_exceeded",
    "idle_timeout",
    "max_duration",
    "failed",
    "pressure",
    "diverged",
];
const ACTIONS: [&str; 4] = ["notify", "ask", "pause", "stop"];
const FINAL: &str = "('stopped','completed','failed')";

fn name(rule: &Policy) -> String {
    format!(
        "the rule `when: {}, do: {}`{}",
        rule.when,
        rule.action,
        if rule.kinds.is_empty() {
            String::new()
        } else {
            format!(" for {}", rule.kinds.join(", "))
        }
    )
}

/// Why a rule cannot be accepted, or `None`.
fn refusal(rule: &Policy) -> Option<String> {
    let who = name(rule);
    if !WHENS.contains(&rule.when.as_str()) {
        return Some(format!(
            "{who} names an event this control plane does not know; use one of {}.",
            WHENS.join(", ")
        ));
    }
    if !ACTIONS.contains(&rule.action.as_str()) {
        return Some(format!(
            "{who} names an action this control plane does not know; use one of {}.",
            ACTIONS.join(", ")
        ));
    }
    let automatic = matches!(rule.action.as_str(), "pause" | "stop");
    match rule.when.as_str() {
        "failed" | "diverged" if automatic => Some(format!(
            "{who} would {} something that already {}; it can notify or ask.",
            rule.action,
            if rule.when == "failed" {
                "failed"
            } else {
                "did not follow a command"
            },
        )),
        "pressure" if rule.action == "stop" => Some(format!(
            "{who} would stop the person's work to relieve memory; it can notify, ask or pause background work."
        )),
        "pressure" if !matches!(rule.level.as_deref(), Some("warning" | "critical")) => {
            Some(format!(
                "{who} needs `level: warning` or `level: critical`, the levels the system reports."
            ))
        }
        "budget_exceeded" | "idle_timeout" | "max_duration" if rule.kinds.is_empty() => {
            Some(format!(
                "{who} must name the kinds it applies to: a limit is written per kind in `budgets.kinds`."
            ))
        }
        "failed" if rule.kinds.is_empty() => {
            Some(format!("{who} must name the kinds it applies to."))
        }
        _ => None,
    }
}

/// The first rule that cannot be accepted. A configuration that fails here is
/// not applied; the previous one stays in force (§6.5).
pub fn validate(config: &PolicyConfig) -> Result<(), String> {
    if let Some(why) = config
        .channels
        .iter()
        .find_map(|(id, c)| channel_refusal(id, c))
    {
        return Err(why);
    }
    config.policies.iter().find_map(refusal).map_or(Ok(()), Err)
}

/// A channel receives only kinds that can reach a channel (company view §1.7).
fn channel_refusal(id: &str, channel: &crate::config::ChannelSettings) -> Option<String> {
    channel
        .kinds
        .iter()
        .find(|k| !crate::channels::KINDS.contains(&k.as_str()))
        .map(|k| {
            format!(
                "`channels.{id}.kinds` has `{k}`: a channel receives `approval`, `question`, `failure`, `terminal_wait` or `orphan`."
            )
        })
}

fn limit_of(when: &str, budget: &KindBudget) -> Option<f64> {
    match when {
        "budget_exceeded" => budget.max_cost_usd,
        "idle_timeout" => budget.idle_timeout_s.map(|s| s as f64),
        "max_duration" => budget.max_duration_s.map(|s| s as f64),
        _ => None,
    }
}

/// The rules that watch a limit nobody set: inactive until `budgets.kinds`
/// gives the kind one. Not a warning: the defaults are in this state.
pub fn inactive(config: &PolicyConfig) -> Vec<Inactive> {
    let mut out = Vec::new();
    for rule in &config.policies {
        if !matches!(
            rule.when.as_str(),
            "budget_exceeded" | "idle_timeout" | "max_duration"
        ) {
            continue;
        }
        for kind in &rule.kinds {
            if config
                .budgets
                .kinds
                .get(kind)
                .and_then(|b| limit_of(&rule.when, b))
                .is_none()
            {
                out.push(Inactive {
                    when: rule.when.clone(),
                    action: rule.action.clone(),
                    kind: kind.clone(),
                    reason: format!("`budgets.kinds.{kind}` has no limit for it."),
                });
            }
        }
    }
    out
}

/// What `policies::get` says is wrong or inert about the rules in force, in the person's words.
pub fn warnings(ctx: &Ctx, config: &PolicyConfig) -> Vec<String> {
    cannot_run(&ctx.store.providers().unwrap_or_default(), config)
}

/// The rules that pause or stop what no provider lets be paused or stopped: they do nothing.
fn cannot_run(providers: &[ProviderRow], config: &PolicyConfig) -> Vec<String> {
    let mut out = Vec::new();
    for rule in &config.policies {
        if !matches!(rule.action.as_str(), "pause" | "stop") || rule.when == "pressure" {
            continue;
        }
        let when = match rule.when.as_str() {
            "budget_exceeded" => "passes its budget",
            "idle_timeout" => "sits idle too long",
            _ => "runs too long",
        };
        for kind in &rule.kinds {
            let declared: Vec<_> = providers
                .iter()
                .flat_map(|p| &p.kinds)
                .filter(|k| k["kind"].as_str() == Some(kind))
                .collect();
            let can = declared.iter().any(|k| {
                let can = k["capabilities"].as_array().into_iter().flatten();
                can.into_iter().any(|c| c.as_str() == Some(&rule.action))
            });
            if can {
                continue;
            }
            // Of a kind whose worker is not here only the id is known.
            let label = declared.iter().find_map(|k| k["label"].as_str());
            let label = label.map_or_else(|| kind.replace(['.', '_'], " "), str::to_lowercase);
            let a = match label.starts_with(['a', 'e', 'i', 'o', 'u']) {
                true => "an",
                false => "a",
            };
            out.push(format!(
                "When {a} {label} {when}, iii can't {} it, so this rule does nothing. Choose another action.",
                rule.action
            ));
        }
    }
    out
}

fn actor(rule: &Policy) -> Authority {
    Authority {
        origin: Origin::Local,
        actor: Actor {
            kind: "policy".into(),
            id: Some(format!("{}:{}", rule.when, rule.action)),
            session_id: None,
            activity_id: None,
            person: None,
            machine_grant: None,
        },
        via: None,
    }
}

/// An open activity that does nothing.
struct Idle {
    id: String,
    name: String,
    /// `(namespace, provider)`.
    provider: (String, String),
    since: i64,
    /// Until when that is known.
    known: i64,
}

/// What does nothing, among the open activities of `kind`. What works is never idle, however long it
/// takes; what waits is since it began to, and an agent at its prompt since it stopped.
///
/// A browser tab runs while it is open, so it is idle since its last use. Its provider says when that
/// was only when it is read: after that, the tab may have been used again.
fn idle(conn: &Connection, kind: &str, now: i64) -> rusqlite::Result<Vec<Idle>> {
    conn.prepare_cached(
        "SELECT a.id, COALESCE(a.name, ''), a.namespace, a.provider,
                COALESCE(CASE
                    WHEN a.observed_state = 'waiting' THEN COALESCE(
                        (SELECT MAX(h.at) FROM history h WHERE h.activity_id = a.id AND h.type = 'state'),
                        a.last_seen_at)
                    WHEN a.reason = 'idle' THEN a.updated_at
                    ELSE a.last_seen_at END, ?2),
                CASE WHEN a.observed_state = 'waiting' OR a.reason = 'idle' THEN ?2
                    ELSE COALESCE(p.last_snapshot_at, 0) END
         FROM activities a
         LEFT JOIN providers p ON p.namespace = a.namespace AND p.provider = a.provider
         WHERE a.kind = ?1
           AND (a.observed_state = 'waiting' OR a.observed_state = 'running'
                AND (a.reason = 'idle' OR a.kind = 'browser.session'))",
    )?
    .query_map(params![kind, now], |r| {
        Ok(Idle {
            id: r.get(0)?,
            name: r.get(1)?,
            provider: (r.get(2)?, r.get(3)?),
            since: r.get(4)?,
            known: r.get(5)?,
        })
    })?
    .collect()
}

/// The providers to read again before anybody says that something of theirs is idle.
fn to_read(
    conn: &Connection,
    kind: &str,
    limit: f64,
    now: i64,
) -> rusqlite::Result<Vec<(String, String)>> {
    let limit = (limit * 1000.0) as i64;
    let unsure = |i: &Idle| now - i.since >= limit && i.known - i.since < limit;
    let mut rows = idle(conn, kind, now)?;
    rows.retain(unsure);
    Ok(rows.into_iter().map(|i| i.provider).collect())
}

/// Activities of `kind` over the limit of `when`: `(id, name, what happened)`.
fn over_limit(
    conn: &Connection,
    when: &str,
    kind: &str,
    limit: f64,
    now: i64,
) -> rusqlite::Result<Vec<(String, String, String)>> {
    if when == "idle_timeout" {
        let mut rows = idle(conn, kind, now)?;
        rows.retain(|i| i.known - i.since >= (limit * 1000.0) as i64);
        let why = "has been idle past its limit";
        return Ok(rows
            .into_iter()
            .map(|i| (i.id, i.name, why.to_owned()))
            .collect());
    }
    let (sql, bound, why) = match when {
        "budget_exceeded" => (
            format!(
                "SELECT a.id, COALESCE(a.name,'') FROM activities a
                 WHERE a.kind = ?1 AND a.observed_state NOT IN {FINAL}
                   AND (SELECT COALESCE(SUM(cost_microusd),0) FROM usage_events u WHERE u.activity_id = a.id) >= ?2"
            ),
            (limit * 1_000_000.0) as i64,
            "went over its cost limit",
        ),
        "max_duration" => (
            format!(
                "SELECT id, COALESCE(name,'') FROM activities
                 WHERE kind = ?1 AND observed_state NOT IN {FINAL} AND started_at IS NOT NULL AND started_at <= ?2"
            ),
            now - (limit * 1000.0) as i64,
            "ran past its time limit",
        ),
        _ => return Ok(vec![]),
    };
    let mut statement = conn.prepare(&sql)?;
    statement
        .query_map(params![kind, bound], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                why.to_owned(),
            ))
        })?
        .collect()
}

/// Looks at the limits of the kinds: run after what providers send and on
/// every tick. Cheap when no rule has a limit to look at. Answers with the
/// providers, `(namespace, provider)`, that must be read again to know.
pub async fn evaluate(ctx: &Arc<Ctx>) -> BTreeSet<(String, String)> {
    let config = config::current(&ctx.policy);
    let now = now_ms();
    let mut unsure = BTreeSet::new();
    for rule in &config.policies {
        if !matches!(
            rule.when.as_str(),
            "budget_exceeded" | "idle_timeout" | "max_duration"
        ) {
            continue;
        }
        for kind in &rule.kinds {
            let Some(limit) = config
                .budgets
                .kinds
                .get(kind)
                .and_then(|b| limit_of(&rule.when, b))
            else {
                continue;
            };
            let hits = ctx
                .store
                .with_conn(|conn| over_limit(conn, &rule.when, kind, limit, now))
                .unwrap_or_default();
            for (id, label, why) in hits {
                act(ctx, rule, &id, &label, &why).await;
            }
            if rule.when == "idle_timeout" {
                let read = |conn: &Connection| to_read(conn, kind, limit, now);
                unsure.extend(ctx.store.with_conn(read).unwrap_or_default());
            }
        }
    }
    unsure
}

async fn act(ctx: &Arc<Ctx>, rule: &Policy, activity: &str, label: &str, why: &str) {
    match rule.action.as_str() {
        "pause" | "stop" => {
            let request = PreviewRequest {
                action: rule.action.clone(),
                target: json!({ "activity_id": activity }),
                include_shared: None,
                args: None,
            };
            let key = format!("policy:{}:{activity}:{}", rule.when, rule.action);
            crate::commands::run_direct(ctx, &actor(rule), &key, &request).await;
        }
        _ => {
            let ask = rule.action == "ask";
            attention::policy_item(ctx, &rule.when, activity, label, why, ask).await;
        }
    }
}

/// The machine's pressure reached `level`: the rules for it that pause.
pub async fn pressure_changed(ctx: &Arc<Ctx>, level: &str, at: i64) {
    let config = config::current(&ctx.policy);
    let reached = |rule: &Policy| match rule.level.as_deref() {
        Some("warning") => matches!(level, "warning" | "critical"),
        Some("critical") => level == "critical",
        _ => false,
    };
    for rule in config
        .policies
        .iter()
        .filter(|r| r.when == "pressure" && r.action == "pause")
    {
        if reached(rule) {
            let request = PreviewRequest {
                action: "pause".into(),
                target: json!({ "selector": "background" }),
                include_shared: None,
                args: None,
            };
            let key = format!("policy:pressure:{at}:pause");
            crate::commands::run_direct(ctx, &actor(rule), &key, &request).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use iii_activity::{ActivityRecord, ObservedState, SnapshotResponse};

    use super::*;
    use crate::ingest;
    use crate::store::{Store, rows};

    fn rule(when: &str, kinds: &[&str], level: Option<&str>, action: &str) -> Policy {
        Policy {
            when: when.into(),
            kinds: kinds.iter().map(|s| s.to_string()).collect(),
            level: level.map(str::to_owned),
            action: action.into(),
        }
    }

    fn refused(rule: Policy) -> Option<String> {
        let config = PolicyConfig {
            policies: vec![rule],
            ..PolicyConfig::default()
        };
        validate(&config).err()
    }

    #[test]
    fn a_channel_has_a_known_level_and_known_kinds() {
        let mut config = PolicyConfig::default();
        config
            .channels
            .insert("slack".into(), crate::config::ChannelSettings::default());
        assert_eq!(validate(&config), Ok(()));
        config.channels.get_mut("slack").unwrap().kinds = vec!["approval".into(), "chat".into()];
        assert!(
            validate(&config)
                .unwrap_err()
                .contains("channels.slack.kinds")
        );
    }

    #[test]
    fn the_defaults_are_accepted() {
        assert_eq!(validate(&PolicyConfig::default()), Ok(()));
    }

    #[test]
    fn a_rule_that_could_never_do_what_it_says_is_refused_with_the_rule_and_why() {
        let why = refused(rule("failed", &["workflow.run"], None, "stop")).unwrap();
        assert!(
            why.contains("`when: failed, do: stop`") && why.contains("already failed"),
            "{why}"
        );
        assert!(
            refused(rule("diverged", &["agent.session"], None, "pause"))
                .unwrap()
                .contains("did not follow")
        );
        assert!(
            refused(rule("pressure", &[], Some("critical"), "stop"))
                .unwrap()
                .contains("person's work")
        );
        assert!(
            refused(rule("pressure", &[], None, "notify"))
                .unwrap()
                .contains("level")
        );
        assert!(
            refused(rule("idle_timeout", &[], None, "stop"))
                .unwrap()
                .contains("name the kinds")
        );
        assert!(
            refused(rule("sometimes", &["x"], None, "stop"))
                .unwrap()
                .contains("does not know")
        );
        assert!(
            refused(rule("max_duration", &["x"], None, "explode"))
                .unwrap()
                .contains("action")
        );
        // What is fine stays fine.
        assert_eq!(
            refused(rule("pressure", &[], Some("warning"), "pause")),
            None
        );
        assert_eq!(
            refused(rule("max_duration", &["agent.session"], None, "stop")),
            None
        );
        assert_eq!(
            refused(rule("failed", &["workflow.run"], None, "ask")),
            None
        );
    }

    /// D-333: what the person reads of a rule that cannot run has no name of the inside.
    #[test]
    fn a_rule_that_cannot_run_says_so_in_words() {
        let provider = |kinds: serde_json::Value| ProviderRow {
            provider: "p".into(),
            namespace: "default".into(),
            version: String::new(),
            worker_id: None,
            instance_id: None,
            status: "connected".into(),
            kinds: serde_json::from_value(kinds).unwrap(),
            last_event_at: None,
            last_snapshot_at: None,
            error: None,
        };
        let providers = [
            provider(
                json!([{ "kind": "agent.session", "label": "Agent session", "capabilities": ["stop"] }]),
            ),
            provider(
                json!([{ "kind": "workflow.run", "label": "Workflow run", "capabilities": ["stop", "pause"] }]),
            ),
        ];
        let said = |rules: Vec<Policy>| {
            let config = PolicyConfig {
                policies: rules,
                ..PolicyConfig::default()
            };
            cannot_run(&providers, &config)
        };
        assert_eq!(
            said(vec![
                rule("budget_exceeded", &["agent.session"], None, "pause"),
                rule("idle_timeout", &["browser.session"], None, "stop"),
            ]),
            [
                "When an agent session passes its budget, iii can't pause it, so this rule does nothing. Choose another action.",
                "When a browser session sits idle too long, iii can't stop it, so this rule does nothing. Choose another action.",
            ]
        );
        let fine = vec![
            rule("max_duration", &["agent.session"], None, "stop"),
            rule("budget_exceeded", &["workflow.run"], None, "pause"),
            rule("budget_exceeded", &["agent.session"], None, "notify"),
            rule("pressure", &[], Some("critical"), "pause"),
        ];
        assert!(said(fine).is_empty());
    }

    #[test]
    fn limits_find_the_activities_over_them() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, state, started, updated) in [
                    ("old", "running", 1_000, 1_000),
                    ("new", "running", 99_000, 99_000),
                    ("done", "stopped", 1_000, 1_000),
                ] {
                    c.execute(
                        "INSERT INTO activities (id, kind, name, observed_state, started_at, updated_at)
                         VALUES (?1,'agent.session',?1,?2,?3,?4)",
                        params![id, state, started, updated],
                    )?;
                }
                c.execute("INSERT INTO usage_events VALUES ('new','p',1,1,1,2500000)", [])?;
                Ok(())
            })
            .unwrap();
        let ids = |when: &str, limit: f64| -> Vec<String> {
            store
                .with_conn(|c| over_limit(c, when, "agent.session", limit, 100_000))
                .unwrap()
                .into_iter()
                .map(|r| r.0)
                .collect()
        };
        assert_eq!(ids("max_duration", 50.0), vec!["old"]);
        assert_eq!(ids("budget_exceeded", 2.0), vec!["new"]);
        assert!(ids("budget_exceeded", 3.0).is_empty());
    }

    const MINUTE: i64 = 60_000;

    /// What the machine holds, with the hours of the test and none of the clock's.
    struct Read(Store, u64);

    impl Read {
        fn new() -> Self {
            let store = Store::open_in_memory().unwrap();
            let provider = ingest::provider_rec("default", "p", None, json!({}));
            store.with_tx(|c| rows::provider_put(c, &provider)).unwrap();
            Self(store, 0)
        }

        /// The provider is read at `at` and says `kind` is `state`, last used at `used`.
        fn at(&mut self, at: i64, kind: &str, state: ObservedState, used: i64) {
            self.1 += 1;
            let mut record = ActivityRecord::new("default", "p", kind, "one", "one");
            (record.observed_state, record.last_seen_at) = (state, used * MINUTE);
            let page = SnapshotResponse {
                instance_id: "i".into(),
                instance_started_at: 1,
                as_of_seq: self.1,
                activities: vec![record],
                attention: vec![],
                cursor: None,
            };
            ingest::apply_page(&self.0, "default", "p", &page, at * MINUTE).unwrap();
        }

        /// Whether it is over a limit of 25 minutes at `now`.
        fn idle(&self, now: i64, kind: &str) -> bool {
            let over = |c: &Connection| over_limit(c, "idle_timeout", kind, 1500.0, now * MINUTE);
            !self.0.with_conn(over).unwrap().is_empty()
        }

        fn unsure(&self, now: i64, kind: &str) -> bool {
            let read = |c: &Connection| to_read(c, kind, 1500.0, now * MINUTE);
            !self.0.with_conn(read).unwrap().is_empty()
        }
    }

    /// The machine reads every provider again each ten minutes, and that is not a use.
    #[test]
    fn a_tab_is_idle_since_its_last_use_however_often_it_is_read_again() {
        const TAB: &str = "browser.session";
        let mut read = Read::new();
        for at in [10, 20] {
            read.at(at, TAB, ObservedState::Running, 1);
            assert!(!read.idle(at, TAB), "at {at}");
        }
        read.at(30, TAB, ObservedState::Running, 1);
        assert!(read.idle(30, TAB));
        // In use again, on the same page: nothing told the machine since the last read.
        read.at(40, TAB, ObservedState::Running, 31);
        assert!(!read.idle(56, TAB) && read.unsure(56, TAB), "it asks first");
        read.at(56, TAB, ObservedState::Running, 55);
        assert!(!read.idle(56, TAB) && !read.unsure(56, TAB));
    }

    #[test]
    fn what_works_is_never_idle_and_what_waits_is_since_it_began_to() {
        for kind in ["agent.session", "workflow.run", "shell.job"] {
            let mut read = Read::new();
            for at in [10, 50, 90] {
                read.at(at, kind, ObservedState::Running, 1);
                assert!(!read.idle(at, kind), "{kind} works at {at}");
            }
            for at in [100, 110, 120] {
                read.at(at, kind, ObservedState::Waiting, 1);
                assert!(!read.idle(at, kind), "{kind} began to wait at 100, at {at}");
            }
            assert!(read.idle(125, kind), "{kind}");
            assert!(!read.unsure(125, kind), "{kind}: nothing to ask");
        }
    }
}
