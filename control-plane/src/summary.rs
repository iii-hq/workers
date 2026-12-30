//! The briefing of the company view (§1.4): what advanced, what is stuck and
//! what waits for the person, per project, counted from the local store. No
//! model and no threshold: every number is a count of rows.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use iii_sdk::Error;
use rusqlite::{Connection, named_params, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::authority::Scope;
use crate::config;
use crate::ctx::Ctx;
use crate::live::Reader;
use crate::resources::usage;
use crate::store::rows::TERMINAL;

/// Kinds that are parts of other work, not work of their own.
const NOT_WORK: &str = "('workflow.node','worker.instance','process.listener','process.outside','container','message.thread')";
/// Kinds that hold work and never do it: a ticket is worked on by its agent,
/// and a schedule starts the run that counts.
const HOLDS_WORK: &str = "('ticket','schedule')";
/// `a` has an open orphan item, so it counts as stuck and nowhere else.
const ORPHAN: &str = "EXISTS (SELECT 1 FROM attention o WHERE o.activity_id = a.id AND o.kind = 'orphan' AND o.state = 'open')";

/// The one rule of "running", over a row `a` of `activities`: work in progress
/// now. What waits, is paused, is queued or sits idle at its prompt is open
/// and does not run. The Console counts the rows of a group with the same rule
/// (`countsAsRunning`); `tests/fixtures/running.json` holds both to it.
fn running() -> String {
    format!(
        "a.kind NOT IN {NOT_WORK} AND a.kind NOT IN {HOLDS_WORK}
         AND a.observed_state IN ('starting','running','stopping')
         AND COALESCE(a.reason, '') <> 'idle' AND NOT {ORPHAN}"
    )
}

/// The one rule of "idle", over a row `a` of `activities`: an agent that is
/// open and does nothing, a root session idle since `:since` at the earliest.
/// The view of iii cloud marks each one by the same rule, so the number and the
/// list never differ.
pub fn idle() -> String {
    format!(
        "a.parent_id IS NULL AND a.kind IN ('agent.session','terminal.agent')
         AND a.reason = 'idle' AND a.updated_at >= :since AND NOT {ORPHAN}"
    )
}

/// Whether an open activity of `kind` is work, running or not (what `active`
/// counts in the view of iii cloud).
pub fn is_work(kind: &str) -> bool {
    let quoted = format!("'{kind}'");
    !NOT_WORK.contains(&quoted) && !HOLDS_WORK.contains(&quoted)
}
const DAY_MS: i64 = 86_400_000;
/// How long an agent that does nothing is worth showing.
pub const IDLE_WINDOW_MS: i64 = DAY_MS;

/// The setting where the person's last look at the briefing is kept.
pub const SEEN_AT: &str = "summary_seen_at";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SummaryRequest {
    /// `since_last_look` (default: since the person last left Activity after
    /// seeing the briefing, 24 hours without a mark), `today` (the machine's
    /// day), `7d` or `24h`.
    #[serde(default)]
    pub window: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SeenRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SeenResponse {
    pub seen_at: i64,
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

/// What is stopped now, whenever it stopped.
#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Stuck {
    /// Failures that are still open: neither run again nor dismissed.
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
    /// Always 0: two works in the same place ask nothing (D-78). It stays for who reads it.
    pub conflict: u64,
    /// Messages addressed to the person that wait for an answer.
    pub message: u64,
}

impl WaitingOnYou {
    pub fn total(&self) -> u64 {
        self.approval + self.question + self.action_required + self.message
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Spend {
    /// Zero when nothing was spent today; `null` when something ran and nothing
    /// said what it cost (not measured).
    pub cost_usd: Option<f64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// The project's daily cost budget, or the one across machines that
    /// covers it; absent without a budget.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
    /// The month so far, to read beside what iii cloud cost: absent without the `iii-cloud`
    /// worker.
    #[serde(flatten)]
    pub month: Option<usage::Month>,
}

impl Default for Spend {
    fn default() -> Self {
        Self {
            cost_usd: Some(0.0),
            input_tokens: 0,
            output_tokens: 0,
            budget_usd: None,
            month: None,
        }
    }
}

/// Tickets on the board that are work now (To do and In progress).
#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Tickets {
    pub in_progress: u64,
    /// Open tickets without an active agent session below them.
    pub no_agent: u64,
}

/// One project's counts (or the counts of the work without a project).
#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Counts {
    pub advanced: Advanced,
    pub stuck: Stuck,
    pub waiting_on_you: WaitingOnYou,
    /// Work in progress now.
    pub running: u64,
    /// Agents open and idle, for a day at most; they are in no other count.
    pub idle: u64,
    pub spend: Spend,
    /// Active schedules.
    pub scheduled: u64,
    pub tickets: Tickets,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectSummary {
    pub project_id: String,
    /// The local name; never leaves the machine.
    pub name: String,
    #[serde(flatten)]
    pub counts: Counts,
    /// What iii cloud runs of it; `null` when it is linked to nothing there. Absent without the
    /// `iii-cloud` worker, and until that worker answered once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud: Option<Option<crate::live::Linked>>,
    /// Beside a `cloud` that is `null`, why: `no_folder`, `no_git`, `no_commits`, `no_github`,
    /// `not_in_iii_cloud`, `signed_out`, `api_key` or `unreachable`; `null` when it is not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_why: Option<Option<String>>,
    /// With `not_in_iii_cloud`, the folder to put there; never leaves the machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_folder: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct MachineSummary {
    pub running: u64,
    pub waiting_on_you: u64,
    /// `null` when it is not measured, as in `spend.cost_usd`.
    pub cost_today_usd: Option<f64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SummaryResponse {
    pub at: i64,
    pub window: Window,
    pub projects: Vec<ProjectSummary>,
    pub other_work: Counts,
    pub machine: MachineSummary,
    /// The person's other machines, as iii cloud counted them; `null`
    /// without a link or without other machines.
    pub other_machines: Option<crate::federation::others::OtherMachines>,
}

/// Where the window starts. `seen_at` is the person's last look.
pub fn window_from(
    window: Option<&str>,
    now: i64,
    day_start: i64,
    seen_at: Option<i64>,
) -> Result<i64, String> {
    match window.unwrap_or("since_last_look") {
        "since_last_look" => Ok(seen_at.filter(|at| *at <= now).unwrap_or(now - DAY_MS)),
        "today" => Ok(day_start),
        "24h" => Ok(now - DAY_MS),
        "7d" => Ok(now - 7 * DAY_MS),
        other => Err(format!(
            "`window` is `since_last_look`, `today`, `24h` or `7d`, not `{other}`"
        )),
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
    // Advanced: distinct activities that reached `completed` in the window. A
    // conversation nobody asked anything yet is `completed` too, and idle.
    for (project, kind) in pairs(
        &format!(
            "SELECT a.project_id, a.kind FROM activities a WHERE a.kind NOT IN {NOT_WORK}
               AND COALESCE(a.reason, '') <> 'idle' AND EXISTS (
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
    // An agent open outside iii that nobody can see is not known to have stopped.
    for (project, kind) in pairs(
        &format!(
            "SELECT a.project_id, a.kind FROM activities a
             WHERE a.observed_state = 'unknown' AND a.kind NOT IN {NOT_WORK} AND NOT {ORPHAN}
               AND NOT (a.kind = 'terminal.agent'
                        AND COALESCE(json_extract(a.attributes, '$.where'), '') = 'outside')"
        ),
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
            "SELECT a.project_id, a.kind FROM activities a WHERE {}",
            running()
        ),
        &[],
    )? {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            c.running += 1;
        }
    }
    let mut statement = conn.prepare(&format!(
        "SELECT a.project_id, a.kind FROM activities a WHERE {}",
        idle()
    ))?;
    let idling = statement
        .query_map(named_params! { ":since": to - IDLE_WINDOW_MS }, |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (project, kind) in idling {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            c.idle += 1;
        }
    }
    for (project, kind) in pairs(
        &format!(
            "SELECT project_id, kind FROM activities WHERE kind = 'schedule' AND observed_state NOT IN {TERMINAL}"
        ),
        &[],
    )? {
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            c.scheduled += 1;
        }
    }
    // Tickets: To do is `pending`, In progress `running` (D66). An agent is a
    // live agent session anywhere below the ticket.
    let mut statement = conn.prepare(&format!(
        "SELECT t.project_id, t.observed_state, EXISTS (
            SELECT 1 FROM activities s WHERE s.kind = 'agent.session' AND s.observed_state NOT IN {TERMINAL}
              AND (s.parent_id = t.id OR s.root_id = t.id))
         FROM activities t WHERE t.kind = 'ticket' AND t.observed_state NOT IN {TERMINAL}"
    ))?;
    let tickets = statement
        .query_map([], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (project, state, has_agent) in tickets {
        if let Some(c) = bump(&mut out, scope, project, "ticket") {
            if state == "running" {
                c.tickets.in_progress += 1;
            }
            if !has_agent {
                c.tickets.no_agent += 1;
            }
        }
    }
    // Open items, by their kind. What waits for the person is `attention::waits`'s to
    // say; an orphan and a failure are stuck. A failure leaves the count when its item
    // closes: it ran again, or the person dismissed it.
    let mut statement = conn.prepare(
        "SELECT a.project_id, COALESCE(a.kind, ''), COALESCE(t.kind, '') FROM attention t
         LEFT JOIN activities a ON a.id = t.activity_id WHERE t.state = 'open'",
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
        let stuck = matches!(item.as_str(), "orphan" | "failure");
        if !stuck && !crate::attention::waits(&item, project.as_deref()) {
            continue;
        }
        if let Some(c) = bump(&mut out, scope, project, &kind) {
            match item.as_str() {
                "orphan" => c.stuck.orphan += 1,
                "failure" => c.stuck.failed += 1,
                "approval" => c.waiting_on_you.approval += 1,
                "question" => c.waiting_on_you.question += 1,
                "action_required" => c.waiting_on_you.action_required += 1,
                _ => c.waiting_on_you.message += 1,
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
            c.spend.cost_usd = usage::known(
                cost.unwrap_or(0) as f64 / 1_000_000.0,
                costed,
                input + output,
            );
            c.spend.input_tokens = input.max(0) as u64;
            c.spend.output_tokens = output.max(0) as u64;
        }
    }
    Ok(out)
}

/// Per project: `(running, waits for the person)`, the summary's own numbers
/// for the lists that show one line per project.
pub fn per_project(
    store: &crate::store::Store,
) -> Result<HashMap<String, (u32, u32)>, crate::store::StoreError> {
    let now = iii_activity::now_ms();
    let counts = store.with_conn(|conn| counts(conn, None, now, now, now))?;
    Ok(counts
        .into_iter()
        .filter_map(|(project, c)| {
            Some((
                project?,
                (c.running as u32, c.waiting_on_you.total() as u32),
            ))
        })
        .collect())
}

/// The machine's line: the sum of what the reader sees.
pub fn machine(counts: &HashMap<Key, Counts>) -> MachineSummary {
    let spent: f64 = counts.values().filter_map(|c| c.spend.cost_usd).sum();
    let measured = spent > 0.0 || counts.values().all(|c| c.spend.cost_usd.is_some());
    MachineSummary {
        running: counts.values().map(|c| c.running).sum(),
        waiting_on_you: counts.values().map(|c| c.waiting_on_you.total()).sum(),
        cost_today_usd: measured.then_some(spent),
    }
}

/// How long an answer to the person waits for what is not live to be read again.
const READ_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);

/// `control-plane::summary::get`.
pub async fn get(
    ctx: &Arc<Ctx>,
    request: SummaryRequest,
    scope: Option<Scope>,
) -> Result<SummaryResponse, Error> {
    let now = iii_activity::now_ms();
    let policy = config::current(&ctx.policy);
    let day_start = usage::day_start(now, policy.resources.day_offset_minutes);
    let seen_at = ctx
        .store
        .setting(SEEN_AT)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<i64>().ok());
    let from = window_from(request.window.as_deref(), now, day_start, seen_at)
        .map_err(|why| crate::functions::remote("invalid_request", why))?;
    let allowance = ctx
        .store
        .setting(crate::federation::ALLOWANCE)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok());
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
    let of = |id: &String| Some((id.clone(), crate::federation::cloud::of(ctx, id)?));
    let mut clouds: HashMap<String, _> = ids.iter().filter_map(of).collect();
    let linked = clouds
        .iter()
        .filter(|(_, status)| crate::live::is_linked(status));
    let linked: Vec<String> = linked.map(|(id, _)| id.clone()).collect();
    let to_the_person = !linked.is_empty() && crate::authority::answers_the_person(ctx).await;
    let mut again = match to_the_person {
        true => crate::federation::cloud::read_again(ctx, &linked, READ_AGAIN).await,
        false => HashMap::new(),
    };
    let mut projects: Vec<ProjectSummary> = ids
        .into_iter()
        .map(|id| {
            let name = names.get(&id).cloned().unwrap_or_else(|| id.clone());
            let mut counts = counts.remove(&Some(id.clone())).unwrap_or_default();
            counts.spend.budget_usd = budget(&policy, allowance.as_ref(), &id, &name);
            let (cloud, cloud_why, cloud_folder) = match clouds.remove(&id) {
                None => (None, None, None),
                Some(known) => {
                    let (status, not_read_since) = match again.remove(&id) {
                        Some(now) => (now, None),
                        None => {
                            let then = known.asked_at.and_then(|at| at.says());
                            (known, then)
                        }
                    };
                    let reader = match to_the_person {
                        true => Reader::Person { not_read_since },
                        false => Reader::Any,
                    };
                    match crate::live::line(&status, reader) {
                        Ok(linked) => (Some(Some(linked)), None, None),
                        Err(why) => (Some(None), Some(why), crate::live::unlinked(&status)),
                    }
                }
            };
            ProjectSummary {
                name,
                counts,
                cloud,
                cloud_why,
                cloud_folder,
                project_id: id,
            }
        })
        .collect();
    projects.sort_by_key(|a| a.name.to_lowercase());
    // The month is there to be read beside iii cloud's.
    if projects.iter().any(|p| p.cloud.is_some()) {
        let months = ctx
            .store
            .with_conn(|conn| usage::Months::read(conn, now))
            .map_err(crate::functions::db)?;
        for project in &mut projects {
            project.counts.spend.month = Some(months.of(&project.project_id));
        }
    }
    Ok(SummaryResponse {
        at: now,
        window: Window { from, to: now },
        projects,
        other_work,
        machine,
        other_machines: ctx.others.current(),
    })
}

/// The project's daily cost budget: its own, else the tightest across
/// machines that covers it (its name or every project).
fn budget(
    policy: &config::PolicyConfig,
    allowance: Option<&serde_json::Value>,
    id: &str,
    name: &str,
) -> Option<f64> {
    let projects = &policy.budgets.projects;
    if let Some(limit) = projects
        .get(id)
        .or_else(|| projects.get(name))
        .and_then(|b| b.daily_cost_usd)
    {
        return Some(limit);
    }
    allowance?["budgets"]
        .as_array()?
        .iter()
        .filter(|b| b["kind"] == "daily_cost_usd")
        .filter(|b| {
            let scope = b["scope"].as_str().unwrap_or_default();
            scope == "*" || scope.eq_ignore_ascii_case(name)
        })
        .filter_map(|b| b["limit"].as_f64())
        .reduce(f64::min)
}

/// `control-plane::summary::seen`: the person left Activity after seeing the
/// briefing; the next `since_last_look` starts here.
pub fn seen(ctx: &Ctx) -> Result<SeenResponse, Error> {
    if crate::authority::current_in(ctx).origin != iii_activity::Origin::Local {
        return Err(crate::functions::remote(
            "forbidden",
            "Only the person marks the briefing as seen.",
        ));
    }
    let now = iii_activity::now_ms();
    ctx.store
        .set_setting(SEEN_AT, &now.to_string())
        .map_err(crate::functions::db)?;
    Ok(SeenResponse { seen_at: now })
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
                // Stuck: a failure while its item is open, however old it is.
                activity(c, "f1", Some("p"), "workflow.run", "failed", Some(10));
                item(c, "x1", Some("f1"), "failure", "open");
                activity(c, "f0", Some("p"), "workflow.run", "failed", Some(800));
                item(c, "x0", Some("f0"), "failure", "resolved");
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
                activity(c, "r2", None, "shell.job", "running", None);
                activity(c, "j1", Some("p"), "shell.job", "running", None);
                // Items.
                item(c, "o1", Some("j1"), "orphan", "open");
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
        // r1: the unknown, the pending and the orphan do not run.
        assert_eq!(p.running, 1);
        assert_eq!(
            p.spend,
            Spend {
                cost_usd: None,
                input_tokens: 11,
                output_tokens: 22,
                budget_usd: None,
                month: None,
            }
        );
        let other = &counted[&None];
        assert_eq!(other.running, 1, "the worker instance is not work");
        assert_eq!(other.waiting_on_you.question, 1);
        let machine = machine(&counted);
        assert_eq!(
            machine,
            MachineSummary {
                running: 2,
                waiting_on_you: 2,
                cost_today_usd: None
            }
        );
    }

    #[test]
    fn running_is_work_in_progress_by_the_rule_the_console_shares() {
        #[derive(Deserialize)]
        struct Case {
            name: String,
            kind: String,
            observed_state: String,
            reason: Option<String>,
            attributes: Option<serde_json::Value>,
            #[serde(default)]
            orphan: bool,
            running: bool,
        }
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/fixtures/running.json")).unwrap();
        let store = Store::open_in_memory().unwrap();
        let counted = store
            .with_conn(|c| {
                for case in &cases {
                    activity(
                        c,
                        &case.name,
                        Some(&case.name),
                        &case.kind,
                        &case.observed_state,
                        None,
                    );
                    c.execute(
                        "UPDATE activities SET reason = ?2, attributes = ?3 WHERE id = ?1",
                        params![
                            case.name,
                            case.reason,
                            case.attributes.as_ref().map(ToString::to_string)
                        ],
                    )?;
                    if case.orphan {
                        item(c, &case.name, Some(&case.name), "orphan", "open");
                    }
                }
                counts(c, None, 0, 100, 0)
            })
            .unwrap();
        for case in &cases {
            let running = counted
                .get(&Some(case.name.clone()))
                .map_or(0, |c| c.running);
            assert_eq!(running, u64::from(case.running), "{}", case.name);
        }
    }

    /// 5.2.4: an idle agent is in `idle` and in no other count.
    #[test]
    fn an_idle_agent_counts_once_and_for_a_day() {
        let store = Store::open_in_memory().unwrap();
        let now = 2 * DAY_MS;
        let counted = store
            .with_conn(|c| {
                for (id, kind, state, since) in [
                    ("terminal", "terminal.agent", "running", now - 1_000),
                    // A session nobody asked anything yet, as the harness says it.
                    ("session", "agent.session", "completed", now - 1_000),
                    ("yesterday", "terminal.agent", "running", now - DAY_MS - 1),
                    ("child", "agent.session", "completed", now - 1_000),
                    ("orphan", "terminal.agent", "running", now - 1_000),
                ] {
                    activity(c, id, Some("p"), kind, state, None);
                    if state == "completed" {
                        completed_at(c, id, now - 1_000);
                    }
                    c.execute(
                        "UPDATE activities SET reason = 'idle', updated_at = ?2 WHERE id = ?1",
                        params![id, since],
                    )?;
                }
                c.execute(
                    "UPDATE activities SET parent_id = 'terminal' WHERE id = 'child'",
                    [],
                )?;
                item(c, "o", Some("orphan"), "orphan", "open");
                counts(c, None, 0, now, 0)
            })
            .unwrap();
        assert_eq!(
            counted[&Some("p".to_owned())],
            Counts {
                idle: 2,
                stuck: Stuck {
                    orphan: 1,
                    ..Stuck::default()
                },
                ..Counts::default()
            }
        );
    }

    #[test]
    fn stuck_is_what_is_stopped_now_and_counts_each_thing_once() {
        let store = Store::open_in_memory().unwrap();
        let counted = store
            .with_conn(|c| {
                // It failed a moment ago and the person dismissed it.
                activity(c, "f1", Some("p"), "workflow.run", "failed", Some(99));
                item(c, "x1", Some("f1"), "failure", "dismissed");
                // A command that failed inside an agent's work: the agent handles it.
                activity(c, "f2", Some("p"), "shell.job", "failed", Some(99));
                // An orphan nobody can see is one thing.
                activity(c, "o1", Some("p"), "shell.job", "unknown", None);
                item(c, "x2", Some("o1"), "orphan", "open");
                // Outside iii: not known to have stopped.
                activity(c, "t1", Some("p"), "terminal.agent", "unknown", None);
                c.execute(
                    r#"UPDATE activities SET attributes = '{"where":"outside"}' WHERE id = 't1'"#,
                    [],
                )?;
                activity(c, "l1", Some("p"), "process.listener", "unknown", None);
                counts(c, None, 0, 100, 0)
            })
            .unwrap();
        assert_eq!(
            counted[&Some("p".to_string())].stuck,
            Stuck {
                orphan: 1,
                ..Stuck::default()
            }
        );
    }

    #[test]
    fn nothing_spent_is_zero_and_a_cost_nobody_said_is_not_measured() {
        let store = Store::open_in_memory().unwrap();
        let spend = |rows: &str| {
            store
                .with_conn(|c| {
                    c.execute("DELETE FROM usage_events", [])?;
                    c.execute_batch(rows)?;
                    let counted = counts(c, None, 0, 100, 0)?;
                    let of = |p: &str| {
                        counted
                            .get(&Some(p.to_string()))
                            .cloned()
                            .unwrap_or_default()
                            .spend
                            .cost_usd
                    };
                    Ok((of("p"), of("q"), machine(&counted).cost_today_usd))
                })
                .unwrap()
        };
        assert_eq!(spend(""), (Some(0.0), Some(0.0), Some(0.0)));
        // The harness said tokens and no cost.
        let tokens = "INSERT INTO usage_events VALUES ('a','p',5,10,5,NULL);";
        assert_eq!(spend(tokens), (None, Some(0.0), None));
        let both = format!("{tokens} INSERT INTO usage_events VALUES ('b','q',5,10,5,2500000);");
        assert_eq!(spend(&both), (None, Some(2.5), Some(2.5)));
    }

    #[test]
    fn the_projects_list_says_the_summarys_numbers() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                activity(c, "a", Some("p"), "agent.session", "running", None);
                activity(c, "m", Some("p"), "message.thread", "waiting", None);
                item(c, "i1", Some("m"), "message", "open");
                activity(c, "w", Some("p"), "shell.job", "waiting", None);
                Ok(())
            })
            .unwrap();
        assert_eq!(per_project(&store).unwrap()["p"], (1, 1));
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
    fn the_window_starts_at_the_last_look_the_day_or_a_fixed_length() {
        let now = 10 * DAY_MS;
        let day = now - 3_600_000;
        assert_eq!(
            window_from(None, now, day, None),
            Ok(now - DAY_MS),
            "no mark: a day"
        );
        assert_eq!(
            window_from(None, now, day, Some(now - 60_000)),
            Ok(now - 60_000)
        );
        assert_eq!(
            window_from(Some("since_last_look"), now, day, Some(now + 5)),
            Ok(now - DAY_MS),
            "a mark ahead of the clock is ignored"
        );
        assert_eq!(window_from(Some("today"), now, day, None), Ok(day));
        assert_eq!(
            window_from(Some("24h"), now, day, Some(1)),
            Ok(now - DAY_MS)
        );
        assert_eq!(
            window_from(Some("7d"), now, day, None),
            Ok(now - 7 * DAY_MS)
        );
        assert!(window_from(Some("1h"), now, day, None).is_err());
    }

    #[test]
    fn schedules_and_tickets_are_counted_with_the_tickets_that_have_no_agent() {
        let store = Store::open_in_memory().unwrap();
        let counted = store
            .with_conn(|c| {
                activity(c, "s1", Some("p"), "schedule", "running", None);
                activity(c, "s2", Some("p"), "schedule", "stopped", Some(1));
                activity(c, "t1", Some("p"), "ticket", "pending", None);
                activity(c, "t2", Some("p"), "ticket", "running", None);
                activity(c, "t3", Some("p"), "ticket", "running", None);
                activity(c, "a3", Some("p"), "agent.session", "running", None);
                c.execute(
                    "UPDATE activities SET parent_id = 't3', root_id = 't3' WHERE id = 'a3'",
                    [],
                )?;
                counts(c, None, 0, 100, 0)
            })
            .unwrap();
        let p = &counted[&Some("p".to_string())];
        assert_eq!(p.scheduled, 1);
        assert_eq!(
            p.tickets,
            Tickets {
                in_progress: 2,
                no_agent: 2
            }
        );
    }

    #[test]
    fn a_projects_budget_is_its_own_or_the_tightest_across_machines() {
        let mut policy = config::PolicyConfig::default();
        let allowance = serde_json::json!({ "budgets": [
            { "scope": "*", "kind": "daily_cost_usd", "limit": 20.0, "used_elsewhere": 1.0 },
            { "scope": "Payments", "kind": "daily_cost_usd", "limit": 8.0, "used_elsewhere": 1.0 },
            { "scope": "*", "kind": "max_concurrent_agents", "limit": 2.0, "used_elsewhere": 0.0 },
        ]});
        assert_eq!(budget(&policy, None, "p1", "payments"), None);
        assert_eq!(
            budget(&policy, Some(&allowance), "p1", "payments"),
            Some(8.0)
        );
        assert_eq!(budget(&policy, Some(&allowance), "p2", "web"), Some(20.0));
        policy.budgets.projects.insert(
            "p1".into(),
            config::ProjectBudget {
                daily_cost_usd: Some(3.0),
                ..Default::default()
            },
        );
        assert_eq!(
            budget(&policy, Some(&allowance), "p1", "payments"),
            Some(3.0)
        );
    }
}
