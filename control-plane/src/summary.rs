//! The briefing of the company view (§1.4): what advanced, what is stuck and
//! what waits for the person, per project, counted from the local store. No
//! model and no threshold: every number is a count of rows.

use std::collections::{BTreeMap, HashMap};

use iii_sdk::Error;
use rusqlite::{Connection, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::authority::Scope;
use crate::config;
use crate::ctx::Ctx;
use crate::resources::usage;
use crate::store::rows::TERMINAL;

/// Kinds that are parts of other work, not work of their own.
const NOT_WORK: &str = "('workflow.node','worker.instance','process.listener')";
const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SummaryRequest {
    /// `24h` (default) or `7d`.
    #[serde(default)]
    pub window: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct Window {
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Advanced {
    pub total: u64,
    pub by_kind: BTreeMap<String, u64>,
}

#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Stuck {
    pub failed: u64,
    pub unknown: u64,
    pub orphan: u64,
    pub queued: u64,
}

#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq)]
pub struct WaitingOnYou {
    pub approval: u64,
    pub question: u64,
    pub action_required: u64,
    pub conflict: u64,
}

impl WaitingOnYou {
    pub fn total(&self) -> u64 {
        self.approval + self.question + self.action_required + self.conflict
    }
}

#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Spend {
    /// `null` when nothing that ran today reported a cost.
    pub cost_usd: Option<f64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// One project's counts (or the counts of the work without a project).
#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Counts {
    pub advanced: Advanced,
    pub stuck: Stuck,
    pub waiting_on_you: WaitingOnYou,
    pub running: u64,
    pub spend: Spend,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectSummary {
    pub project_id: String,
    /// The local name; never leaves the machine.
    pub name: String,
    #[serde(flatten)]
    pub counts: Counts,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct MachineSummary {
    pub running: u64,
    pub waiting_on_you: u64,
    pub cost_today_usd: Option<f64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SummaryResponse {
    pub at: i64,
    pub window: Window,
    pub projects: Vec<ProjectSummary>,
    pub other_work: Counts,
    pub machine: MachineSummary,
}

/// The window's length: 24 hours unless `7d` is asked.
pub fn window_ms(window: Option<&str>) -> Result<i64, String> {
    match window.unwrap_or("24h") {
        "24h" => Ok(DAY_MS),
        "7d" => Ok(7 * DAY_MS),
        other => Err(format!("`window` is `24h` or `7d`, not `{other}`")),
    }
}

/// What a row contributes to: its project, if the reader may see it.
type Key = Option<String>;

fn bump<'a>(
    out: &'a mut HashMap<Key, Counts>,
    scope: Option<&Scope>,
    project: Option<String>,
    kind: &str,
) -> Option<&'a mut Counts> {
    if scope.is_some_and(|s| !s.allows(project.as_deref(), kind)) {
        return None;
    }
    Some(out.entry(project).or_default())
}

/// Every count of §1.4, by project, from `from` to `to`; spend from `day_start`.
pub fn counts(
    conn: &Connection,
    scope: Option<&Scope>,
    from: i64,
    to: i64,
    day_start: i64,
) -> rusqlite::Result<HashMap<Key, Counts>> {
    let mut out: HashMap<Key, Counts> = HashMap::new();
    let pairs =
        |sql: &str, args: &[&dyn rusqlite::ToSql]| -> rusqlite::Result<Vec<(Key, String)>> {
            let mut statement = conn.prepare(sql)?;
            statement
                .query_map(args, |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    ))
                })?
                .collect()
        };
    // Advanced: distinct activities that reached `completed` in the window.
    for (project, kind) in pairs(
        &format!(
            "SELECT a.project_id, a.kind FROM activities a WHERE a.kind NOT IN {NOT_WORK} AND EXISTS (
               SELECT 1 FROM history h WHERE h.activity_id = a.id AND h.type IN ('state','created')
                 AND h.to_value = 'completed' AND h.at >= ?1 AND h.at <= ?2)"
        ),
        &[&from, &to],
    )? {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            c.advanced.total += 1;
            *c.advanced.by_kind.entry(kind).or_default() += 1;
        }
    }
    // Failed in the window and not running again.
    for (project, kind) in pairs(
        "SELECT project_id, kind FROM activities
         WHERE observed_state = 'failed' AND COALESCE(finished_at, updated_at) >= ?1",
        &[&from],
    )? {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            c.stuck.failed += 1;
        }
    }
    for (project, kind) in pairs(
        "SELECT project_id, kind FROM activities WHERE observed_state = 'unknown'",
        &[],
    )? {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            c.stuck.unknown += 1;
        }
    }
    for (project, kind) in pairs(
        "SELECT a.project_id, a.kind FROM activities a WHERE a.observed_state = 'pending'
           AND EXISTS (SELECT 1 FROM leases l WHERE l.activity_id = a.id AND l.state = 'queued')",
        &[],
    )? {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            c.stuck.queued += 1;
        }
    }
    for (project, kind) in pairs(
        &format!(
            "SELECT project_id, kind FROM activities
             WHERE observed_state NOT IN {TERMINAL} AND kind NOT IN {NOT_WORK}"
        ),
        &[],
    )? {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            c.running += 1;
        }
    }
    // Open items, by their kind; an orphan item counts as stuck.
    let mut statement = conn.prepare(
        "SELECT a.project_id, COALESCE(a.kind, ''), t.kind FROM attention t
         LEFT JOIN activities a ON a.id = t.activity_id
         WHERE t.state = 'open'
           AND t.kind IN ('orphan','approval','question','action_required','conflict')",
    )?;
    let items = statement
        .query_map([], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (project, kind, item) in items {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            match item.as_str() {
                "orphan" => c.stuck.orphan += 1,
                "approval" => c.waiting_on_you.approval += 1,
                "question" => c.waiting_on_you.question += 1,
                "action_required" => c.waiting_on_you.action_required += 1,
                _ => c.waiting_on_you.conflict += 1,
            }
        }
    }
    // Spend: today, in the machine's day.
    let mut statement = conn.prepare(
        "SELECT project_id, SUM(cost_microusd), COUNT(cost_microusd),
                COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0)
         FROM usage_events WHERE at >= ?1 GROUP BY project_id",
    )?;
    let spent = statement
        .query_map(params![day_start], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (project, cost, costed, input, output) in spent {
        if let Some(c) = bump(&mut out, scope, project, "") {
            c.spend.cost_usd = (costed > 0).then(|| cost.unwrap_or(0) as f64 / 1_000_000.0);
            c.spend.input_tokens = input.max(0) as u64;
            c.spend.output_tokens = output.max(0) as u64;
        }
    }
    Ok(out)
}

/// The machine's line: the sum of what the reader sees.
pub fn machine(counts: &HashMap<Key, Counts>) -> MachineSummary {
    let costs: Vec<f64> = counts.values().filter_map(|c| c.spend.cost_usd).collect();
    MachineSummary {
        running: counts.values().map(|c| c.running).sum(),
        waiting_on_you: counts.values().map(|c| c.waiting_on_you.total()).sum(),
        cost_today_usd: (!costs.is_empty()).then(|| costs.iter().sum()),
    }
}

/// `control-plane::summary::get`.
pub async fn get(
    ctx: &Ctx,
    request: SummaryRequest,
    scope: Option<Scope>,
) -> Result<SummaryResponse, Error> {
    let length = window_ms(request.window.as_deref())
        .map_err(|why| crate::functions::remote("invalid_request", why))?;
    let now = iii_activity::now_ms();
    let from = now - length;
    let offset = config::current(&ctx.policy).resources.day_offset_minutes;
    let day_start = usage::day_start(now, offset);
    let mut counts = ctx
        .store
        .with_conn(|conn| counts(conn, scope.as_ref(), from, now, day_start))
        .map_err(crate::functions::db)?;
    let names: HashMap<String, String> = crate::federation::known_projects(ctx)
        .await
        .into_iter()
        .collect();
    let machine = machine(&counts);
    let other_work = counts.remove(&None).unwrap_or_default();
    let mut ids: Vec<String> = counts.keys().flatten().cloned().collect();
    for id in names.keys() {
        if !ids.contains(id) && scope.as_ref().is_none_or(|s| s.allows(Some(id), "")) {
            ids.push(id.clone());
        }
    }
    let mut projects: Vec<ProjectSummary> = ids
        .into_iter()
        .map(|id| ProjectSummary {
            name: names.get(&id).cloned().unwrap_or_else(|| id.clone()),
            counts: counts.remove(&Some(id.clone())).unwrap_or_default(),
            project_id: id,
        })
        .collect();
    projects.sort_by_key(|a| a.name.to_lowercase());
    Ok(SummaryResponse {
        at: now,
        window: Window { from, to: now },
        projects,
        other_work,
        machine,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn activity(
        conn: &Connection,
        id: &str,
        project: Option<&str>,
        kind: &str,
        state: &str,
        finished: Option<i64>,
    ) {
        conn.execute(
            "INSERT INTO activities (id, kind, project_id, observed_state, finished_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1)",
            params![id, kind, project, state, finished],
        )
        .unwrap();
    }

    fn completed_at(conn: &Connection, id: &str, at: i64) {
        crate::store::rows::history(
            conn,
            id,
            at,
            "state",
            Some("running"),
            Some("completed"),
            None,
        )
        .unwrap();
    }

    fn item(conn: &Connection, id: &str, activity: Option<&str>, kind: &str, state: &str) {
        conn.execute(
            "INSERT INTO attention (id, activity_id, source, kind, severity, state, created_at)
             VALUES (?1, ?2, 'x', ?3, 'warning', ?4, 1)",
            params![id, activity, kind, state],
        )
        .unwrap();
    }

    #[test]
    fn every_rule_of_the_table_counts_rows_and_nothing_else() {
        let store = Store::open_in_memory().unwrap();
        let counted = store
            .with_conn(|c| {
                // Advanced: completed in the window, by kind; a node and one
                // completed before the window do not count.
                activity(c, "s1", Some("p"), "agent.session", "completed", Some(500));
                completed_at(c, "s1", 500);
                completed_at(c, "s1", 600); // twice: still one activity
                activity(c, "t1", Some("p"), "ticket", "completed", Some(700));
                completed_at(c, "t1", 700);
                activity(c, "n1", Some("p"), "workflow.node", "completed", Some(700));
                completed_at(c, "n1", 700);
                activity(c, "old", Some("p"), "shell.job", "completed", Some(50));
                completed_at(c, "old", 50);
                // Stuck.
                activity(c, "f1", Some("p"), "shell.job", "failed", Some(800));
                activity(c, "f0", Some("p"), "shell.job", "failed", Some(10));
                activity(c, "u1", Some("p"), "shell.job", "unknown", None);
                activity(c, "q1", Some("p"), "workflow.run", "pending", None);
                c.execute(
                    "INSERT INTO leases (id, activity_id, state, position) VALUES ('l1', 'q1', 'queued', 1)",
                    [],
                )?;
                activity(c, "q2", Some("p"), "workflow.run", "pending", None);
                // Running: active work, not infrastructure.
                activity(c, "r1", Some("p"), "agent.session", "running", None);
                activity(c, "w1", None, "worker.instance", "running", None);
                activity(c, "r2", None, "shell.job", "waiting", None);
                // Items.
                item(c, "o1", Some("r1"), "orphan", "open");
                item(c, "a1", Some("r1"), "approval", "open");
                item(c, "a2", Some("r1"), "approval", "resolved");
                item(c, "k1", Some("r2"), "question", "open");
                c.execute(
                    "INSERT INTO usage_events (activity_id, project_id, at, input_tokens, output_tokens, cost_microusd)
                     VALUES ('r1', 'p', 900, 10, 20, NULL), ('r1', 'p', 950, 1, 2, NULL)",
                    [],
                )?;
                counts(c, None, 100, 1000, 0)
            })
            .unwrap();
        let p = &counted[&Some("p".to_string())];
        assert_eq!(p.advanced.total, 2);
        assert_eq!(p.advanced.by_kind["agent.session"], 1);
        assert_eq!(p.advanced.by_kind["ticket"], 1);
        assert_eq!(
            p.stuck,
            Stuck {
                failed: 1,
                unknown: 1,
                orphan: 1,
                queued: 1
            }
        );
        assert_eq!(p.waiting_on_you.approval, 1);
        // unknown, the two pending and r1 are active work.
        assert_eq!(p.running, 4);
        assert_eq!(
            p.spend,
            Spend {
                cost_usd: None,
                input_tokens: 11,
                output_tokens: 22
            }
        );
        let other = &counted[&None];
        assert_eq!(other.running, 1, "the worker instance is not work");
        assert_eq!(other.waiting_on_you.question, 1);
        let machine = machine(&counted);
        assert_eq!(
            machine,
            MachineSummary {
                running: 5,
                waiting_on_you: 2,
                cost_today_usd: None
            }
        );
    }

    #[test]
    fn an_agent_counts_only_its_project() {
        let store = Store::open_in_memory().unwrap();
        let scope = Scope::project(Some("mine".into()));
        let counted = store
            .with_conn(|c| {
                activity(c, "a", Some("mine"), "shell.job", "running", None);
                activity(c, "b", Some("other"), "shell.job", "running", None);
                activity(c, "c", None, "shell.job", "running", None);
                counts(c, Some(&scope), 0, 10, 0)
            })
            .unwrap();
        assert_eq!(counted.len(), 1);
        assert_eq!(counted[&Some("mine".to_string())].running, 1);
    }

    #[test]
    fn the_window_is_a_day_or_a_week() {
        assert_eq!(window_ms(None), Ok(DAY_MS));
        assert_eq!(window_ms(Some("7d")), Ok(7 * DAY_MS));
        assert!(window_ms(Some("1h")).is_err());
    }
}
