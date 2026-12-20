//! The policies (ARCHITECTURE §6.5): deterministic rules the person wrote,
//! `when` something happens `do` something. No model decides anything here.
//! `notify` and `ask` raise an attention item; `pause` and `stop` go through
//! the command gateway with the actor `{type: "policy", id}`, and only for an
//! activity that is managed, able, alone (no other activity uses it), not an
//! orphan and not observed. [`validate`] refuses a rule that could never do
//! what it says, naming the rule and why.

use std::sync::Arc;

use iii_activity::{Actor, Authority, Origin, now_ms};
use rusqlite::{Connection, params};
use serde_json::json;

use crate::attention;
use crate::config::{self, KindBudget, Policy, PolicyConfig};
use crate::ctx::Ctx;
use crate::types::{Inactive, PreviewRequest};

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

/// A channel's level is `notify` or `answer`, and it receives only kinds that
/// can reach a channel (company view §1.7).
fn channel_refusal(id: &str, channel: &crate::config::ChannelSettings) -> Option<String> {
    if !matches!(channel.level.as_str(), "notify" | "answer") {
        return Some(format!(
            "`channels.{id}.level` is `notify` or `answer`, not `{}`.",
            channel.level
        ));
    }
    channel
        .kinds
        .iter()
        .find(|k| !crate::channels::KINDS.contains(&k.as_str()))
        .map(|k| {
            format!(
                "`channels.{id}.kinds` has `{k}`: a channel receives `approval`, `question`, `action_required`, `failure` or `orphan`."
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

/// What `policies::get` says is wrong or inert about the rules in force.
pub fn warnings(ctx: &Ctx, config: &PolicyConfig) -> Vec<String> {
    let providers = ctx.store.providers().unwrap_or_default();
    let can = |kind: &str, action: &str| {
        providers.iter().any(|p| {
            p.kinds.iter().any(|k| {
                k["kind"].as_str() == Some(kind)
                    && k["capabilities"]
                        .as_array()
                        .is_some_and(|c| c.iter().any(|c| c.as_str() == Some(action)))
            })
        })
    };
    let mut out = Vec::new();
    for rule in &config.policies {
        for kind in &rule.kinds {
            if matches!(rule.action.as_str(), "pause" | "stop")
                && rule.when != "pressure"
                && !can(kind, &rule.action)
            {
                out.push(format!(
                    "{}: no connected provider declares `{}` for {kind}, so it only raises an item.",
                    name(rule),
                    rule.action
                ));
            }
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

/// Activities of `kind` over the limit of `when`: `(id, name, what happened)`.
fn over_limit(
    conn: &Connection,
    when: &str,
    kind: &str,
    limit: f64,
    now: i64,
) -> rusqlite::Result<Vec<(String, String, String)>> {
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
        "idle_timeout" => (
            "SELECT id, COALESCE(name,'') FROM activities
             WHERE kind = ?1 AND observed_state IN ('running','waiting') AND COALESCE(updated_at, 0) <= ?2"
                .to_owned(),
            now - (limit * 1000.0) as i64,
            "has been idle past its limit",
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
/// every tick. Cheap when no rule has a limit to look at.
pub async fn evaluate(ctx: &Arc<Ctx>) {
    let config = config::current(&ctx.policy);
    let now = now_ms();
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
        }
    }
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
    use super::*;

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
        config.channels.get_mut("slack").unwrap().level = "all".into();
        assert!(
            validate(&config)
                .unwrap_err()
                .contains("channels.slack.level")
        );
        config.channels.get_mut("slack").unwrap().level = "answer".into();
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

    #[test]
    fn limits_find_the_activities_over_them() {
        let store = crate::store::Store::open_in_memory().unwrap();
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
        assert_eq!(ids("idle_timeout", 50.0), vec!["old"]);
        assert_eq!(ids("budget_exceeded", 2.0), vec!["new"]);
        assert!(ids("budget_exceeded", 3.0).is_empty());
    }
}
