//! What leaves the machine (ARCHITECTURE §7.4, §7.13): two serializers of a
//! closed list. A field that is not written here cannot be in the answer, so
//! adding one to the registry shares nothing. Only projects the person chose
//! enter; descriptions, commands, paths, ports, urls and the text of an item
//! never do, and the names of the work only sealed for the person's browsers
//! ([`names`]). Of what iii cloud runs of a project, only the ids leave here ([`cloud`]).

use std::collections::{BTreeMap, HashMap};

use iii_activity::now_ms;
use rusqlite::{Connection, params_from_iter, types::Value as Sql};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Grants, SharedProject, cloud, grants, history_since, names, shared};
use crate::config;
use crate::ctx::Ctx;
use crate::resources::usage;
use crate::store::{Store, StoreError};
use crate::types::{FederationHistoryRequest, FederationHistoryResponse, Json, SharedViewResponse};

/// Finished work stays in the view this long, and this many per project.
const FINISHED_MS: i64 = 24 * 3_600_000;
const FINISHED_MAX: usize = 50;
const FINAL: &str = "('stopped','completed','failed')";
const HISTORY_MAX: u32 = 500;

pub struct Built {
    pub json: Value,
    /// The newest history entry that may leave, or 0.
    pub history_seq: i64,
    /// What the work is called, before it is sealed: never part of `json`.
    pub names: Vec<names::Part>,
}

/// Each kind in words, as its provider says it.
pub(super) fn labels(ctx: &Ctx) -> HashMap<String, String> {
    let mut labels = HashMap::new();
    for provider in ctx.store.providers().unwrap_or_default() {
        for kind in &provider.kinds {
            if let (Some(name), Some(label)) = (kind["kind"].as_str(), kind["label"].as_str()) {
                labels.insert(name.to_owned(), label.to_owned());
            }
        }
    }
    labels
}

/// A function id as a person writes it: `worker::function` characters only.
pub fn function_id(text: &str) -> bool {
    text.contains("::")
        && text.len() <= 128
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
}

fn machine(ctx: &Ctx, grants: &Grants) -> Value {
    let resources = ctx.resources.machine().map(|m| {
        json!({
            "cpu_percent": m.cpu_percent, "memory_used": m.memory_used, "memory_total": m.memory_total,
            "pressure": matches!(m.pressure.as_str(), "normal" | "warning" | "critical").then_some(m.pressure),
            "cpu_count": m.cpu_count, "sampled_at": m.sampled_at,
        })
    });
    let mut machine = json!({
        "local_id": ctx.store.machine_id().unwrap_or_default(),
        "name": super::machine_name(&ctx.store),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "iii_version": Value::Null,
        "control_plane_version": env!("CARGO_PKG_VERSION"),
        "remote_commands": match grants.remote_commands {
            super::Control::Off => "off",
            super::Control::Respond => "respond",
            super::Control::RespondAndControl => "respond_and_control",
        },
        "accept_work": grants.accept_work,
        "chat": grants.chat,
        // This machine seals the names of the work for the browsers.
        "names": true,
        "fleet_budgets": grants.fleet_budgets,
        "history_sync": grants.history_sync,
        "public_key": super::seal::public_key(&ctx.store),
        "resources": resources,
    });
    // Only a machine that says so takes work with a `fix` (§6.2.2).
    if ctx.federation.cloud.can_fix() {
        machine["fixes"] = json!(true);
    }
    machine
}

fn in_list(count: usize) -> String {
    vec!["?"; count].join(",")
}

struct Row {
    id: String,
    project: String,
    value: Value,
    finished: Option<i64>,
    /// Open and doing nothing, by the rule that counts them (5.8.4).
    idle: bool,
}

fn activities(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    labels: &HashMap<String, String>,
    now: i64,
) -> rusqlite::Result<Vec<Row>> {
    if projects.is_empty() {
        return Ok(vec![]);
    }
    let sql = format!(
        "SELECT id, kind, project_id, parent_id, root_id, owner_type, desired_state, observed_state, health,
                capabilities, started_at, finished_at, cpu_permille, rss_bytes, work_id,
                COALESCE((SELECT r.started_from FROM activities r
                          WHERE r.id = a.root_id AND r.id <> a.id), started_from),
                ({idle}) AS idle
         FROM activities a WHERE project_id IN ({})
           AND (observed_state NOT IN {FINAL} OR COALESCE(finished_at, 0) >= ? OR idle)
         ORDER BY id",
        in_list(projects.len()),
        idle = crate::summary::idle(),
    );
    // `:since`, of the rule, is the first.
    let mut args = vec![Sql::Integer(now - crate::summary::IDLE_WINDOW_MS)];
    args.extend(projects.keys().map(|p| Sql::Text(p.clone())));
    args.push(Sql::Integer(now - FINISHED_MS));
    let mut statement = conn.prepare(&sql)?;
    statement
        .query_map(params_from_iter(args), |r| {
            let kind: String = r.get(1)?;
            let capabilities: Option<String> = r.get(9)?;
            let finished: Option<i64> = r.get(11)?;
            let id: String = r.get(0)?;
            let project: String = r.get(2)?;
            let idle: bool = r.get::<_, Option<bool>>("idle")?.unwrap_or(false);
            let mut value = json!({
                    "id": id, "kind": kind,
                    "label": labels.get(&kind).cloned().unwrap_or_else(|| kind.clone()),
                    "project_id": project, "parent_id": r.get::<_, Option<String>>(3)?,
                    "root_id": r.get::<_, Option<String>>(4)?, "owner_type": r.get::<_, Option<String>>(5)?,
                    "desired_state": r.get::<_, Option<String>>(6)?,
                    "observed_state": r.get::<_, Option<String>>(7)?.unwrap_or_else(|| "unknown".into()),
                    "health": r.get::<_, Option<String>>(8)?,
                    "capabilities": capabilities.and_then(|c| serde_json::from_str::<Value>(&c).ok()).unwrap_or(json!([])),
                    "started_at": r.get::<_, Option<i64>>(10)?, "finished_at": finished,
                    "cpu_percent": r.get::<_, Option<i64>>(12)?.map(|p| p as f64 / 10.0),
                    "rss_bytes": r.get::<_, Option<i64>>(13)?, "work_id": r.get::<_, Option<String>>(14)?,
                    "started_from": r.get::<_, Option<String>>(15)?.filter(|o| STARTED_FROM.contains(&o.as_str())),
            });
            if idle {
                value["idle"] = json!(true);
            }
            Ok(Row {
                value,
                id,
                project,
                finished,
                idle,
            })
        })?
        .collect()
}

/// At most 50 finished ones per project, the newest.
fn trim_finished(rows: Vec<Row>) -> Vec<Row> {
    let mut finished: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
    for row in rows.iter().filter(|r| r.finished.is_some() && !r.idle) {
        finished
            .entry(row.project.clone())
            .or_default()
            .push((row.finished.unwrap_or(0), row.id.clone()));
    }
    let mut dropped = std::collections::HashSet::new();
    for list in finished.values_mut() {
        list.sort_by(|a, b| b.cmp(a));
        dropped.extend(list.iter().skip(FINISHED_MAX).map(|(_, id)| id.clone()));
    }
    rows.into_iter()
        .filter(|r| !dropped.contains(&r.id))
        .collect()
}

fn attention(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
) -> rusqlite::Result<Vec<Value>> {
    if projects.is_empty() {
        return Ok(vec![]);
    }
    let sql = format!(
        "SELECT t.id, t.activity_id, a.project_id, t.kind, t.severity, t.subject, t.actions, t.created_at
         FROM attention t JOIN activities a ON a.id = t.activity_id
         WHERE t.state = 'open' AND a.project_id IN ({}) ORDER BY t.created_at, t.id",
        in_list(projects.len())
    );
    let mut statement = conn.prepare(&sql)?;
    statement
        .query_map(params_from_iter(projects.keys()), |r| {
            let kind: String = r.get(3)?;
            let subject: Option<String> = r.get(5)?;
            let subject = subject
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .filter(|s| {
                    s["type"] == "function_id" && s["value"].as_str().is_some_and(function_id)
                })
                .map(|s| json!({ "type": "function_id", "value": s["value"] }));
            let actions: Option<String> = r.get(6)?;
            // A question is only "an agent is waiting": its answer is given on the machine.
            let actions: Vec<String> = if kind == "question" {
                vec![]
            } else {
                actions
                    .and_then(|a| serde_json::from_str::<Vec<Value>>(&a).ok())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|a| a["id"].as_str().map(str::to_owned))
                    .collect()
            };
            Ok(json!({
                "id": r.get::<_, String>(0)?, "activity_id": r.get::<_, Option<String>>(1)?,
                "project_id": r.get::<_, Option<String>>(2)?, "kind": kind,
                "severity": r.get::<_, Option<String>>(4)?, "subject": subject,
                "actions": actions, "created_at": r.get::<_, Option<i64>>(7)?,
            }))
        })?
        .collect()
}

/// The newest history entry that may leave, for the announcement.
fn newest_history(
    conn: &Connection,
    grants: &Grants,
    projects: &BTreeMap<String, SharedProject>,
    since: Option<i64>,
) -> rusqlite::Result<i64> {
    let (true, Some(since)) = (grants.history_sync, since) else {
        return Ok(0);
    };
    Ok(history_rows(conn, projects, since, 1, true)?
        .first()
        .map_or(0, |entry| entry["seq"].as_i64().unwrap_or(0)))
}

/// The view, without its revision (see [`revision_of`]).
pub fn build(ctx: &Ctx) -> Result<Built, StoreError> {
    let config = config::current(&ctx.policy);
    let grants = grants(&config);
    let mut chosen = if grants.sharing {
        shared(&ctx.store)
    } else {
        BTreeMap::new()
    };
    let labels = labels(ctx);
    let now = now_ms();
    let day_start = usage::day_start(now, config.resources.day_offset_minutes);
    let since = history_since(&ctx.store);
    // The names the harness gives today win over the ones kept when it was chosen.
    for project in ctx.projects_cache().unwrap_or_default() {
        if let (Some(id), Some(name)) = (project["id"].as_str(), project["name"].as_str())
            && let Some(chosen) = chosen.get_mut(id)
        {
            chosen.name = name.to_owned();
        }
    }
    let cloud = cloud::shown(ctx, &chosen);
    let (activities, items, names, usage_by_project, history_seq, active, attention_count, mut summaries, months) = ctx.store.with_conn(|conn| {
        let rows = trim_finished(activities(conn, &chosen, &labels, now)?);
        let months = usage::Months::read(conn, now)?;
        let summaries = crate::summary::counts(conn, None, now - DAY_MS, now, day_start)?;
        let items = attention(conn, &chosen)?;
        let mut usage = HashMap::new();
        if grants.fleet_budgets {
            for id in chosen.keys() {
                let cost = usage::totals(conn, Some(id), day_start)?.usd;
                let agents: i64 = conn.query_row(
                    &format!("SELECT COUNT(*) FROM activities WHERE kind = 'agent.session' AND project_id = ?1 AND observed_state NOT IN {FINAL}"),
                    [id],
                    |r| r.get(0),
                )?;
                usage.insert(id.clone(), (cost, agents));
            }
        }
        let history_seq = newest_history(conn, &grants, &chosen, since)?;
        let mut active: HashMap<String, i64> = HashMap::new();
        for row in rows.iter().filter(|r| {
            r.finished.is_none()
                && !is_final(&r.value)
                && r.value["kind"].as_str().is_some_and(crate::summary::is_work)
        }) {
            *active.entry(row.project.clone()).or_default() += 1;
        }
        let mut attention_count: HashMap<String, i64> = HashMap::new();
        // Works in the same place are told, and are in no number.
        for item in items.iter().filter(|i| i["kind"] != "conflict") {
            if let Some(project) = item["project_id"].as_str() {
                *attention_count.entry(project.to_owned()).or_default() += 1;
            }
        }
        let activities: Vec<Value> = rows.into_iter().map(|r| r.value).collect();
        // What an agent said is of its conversation, which leaves only with the chat.
        let said = grants.chat.then_some(names::Said {
            ended: &ctx.started,
            answers: &ctx.federation.decided,
        });
        let around = names::Around {
            places: &cloud.places,
            channels: ctx.channels.told.told(),
        };
        let names = names::read(conn, &chosen, &activities, &items, around, said, now)?;
        Ok((activities, items, names, usage, history_seq, active, attention_count, summaries, months))
    })?;
    let projects: Vec<Value> = chosen
        .iter()
        .map(|(id, project)| {
            let mut value = json!({
                "id": id,
                "name": project.name,
                "active": active.get(id).copied().unwrap_or(0),
                "attention": attention_count.get(id).copied().unwrap_or(0),
            });
            if let Some((cost, agents)) = usage_by_project.get(id) {
                value["usage"] = json!({ "cost_today_usd": cost, "agents_active": agents });
            }
            // Only the ids: iii cloud says which of them the person still sees.
            if let Some(ids) = cloud.ids.get(id) {
                value["cloud"] = json!(ids);
            }
            value["summary"] = summary(
                summaries.remove(&Some(id.clone())).unwrap_or_default(),
                months.of(id),
            );
            value
        })
        .collect();
    let json = json!({
        "contract": 1,
        "revision": 0,
        "generated_at": now,
        "machine": machine(ctx, &grants),
        "projects": projects,
        "activities": activities,
        "attention": items,
    });
    Ok(Built {
        json,
        history_seq,
        names,
    })
}

/// The origins that may leave, by type only (company view §1.1, §4.3).
const STARTED_FROM: [&str; 10] = [
    "console", "chat", "terminal", "slack", "telegram", "email", "whatsapp", "kanban", "cron",
    "cloud",
];
const DAY_MS: i64 = 86_400_000;
/// At most this many kinds in `advanced.by_kind`.
const KINDS_MAX: usize = 50;

/// A project's counts as they leave, with what it spent today (Q8: whenever
/// the machine is linked).
fn summary(counts: crate::summary::Counts, month: usage::Month) -> Value {
    let mut kinds: Vec<(String, u64)> = counts.advanced.by_kind.into_iter().collect();
    kinds.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    kinds.truncate(KINDS_MAX);
    let by_kind: serde_json::Map<String, Value> = kinds
        .into_iter()
        .map(|(kind, n)| (kind, json!(n)))
        .collect();
    json!({
        "advanced": { "total": counts.advanced.total, "by_kind": by_kind },
        "stuck": counts.stuck,
        "waiting_on_you": counts.waiting_on_you,
        "running": counts.running,
        "idle": counts.idle,
        "spend": {
            "cost_usd": counts.spend.cost_usd,
            "input_tokens": counts.spend.input_tokens,
            "output_tokens": counts.spend.output_tokens,
            // Together: iii cloud adds the machines up only within one month.
            "month": month.month,
            "month_usd": month.month_usd,
        },
    })
}

pub(super) fn is_final(activity: &Value) -> bool {
    matches!(
        activity["observed_state"].as_str(),
        Some("stopped" | "completed" | "failed")
    )
}

fn hash_of(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}

/// Everything but the clock and the revision itself.
fn full_hash(view: &Value) -> String {
    let mut view = view.clone();
    if let Some(map) = view.as_object_mut() {
        map.remove("generated_at");
        map.remove("revision");
    }
    hash_of(&view)
}

/// What decides that the view *changed* (an announcement): the resource
/// numbers (the machine's, each activity's, the day's usage) come and go with
/// every sample and do not count.
pub fn structural_hash(view: &Value) -> String {
    let mut view = view.clone();
    view["machine"]["resources"] = Value::Null;
    for activity in view["activities"].as_array_mut().into_iter().flatten() {
        activity["cpu_percent"] = Value::Null;
        activity["rss_bytes"] = Value::Null;
    }
    for project in view["projects"].as_array_mut().into_iter().flatten() {
        project["usage"] = Value::Null;
    }
    full_hash(&view)
}

/// The revision of the view as it is now: it advances whenever the whole
/// view, numbers included, differs from the one given last, so a keepalive that
/// reads new numbers carries a greater revision and one that reads the same
/// carries the same.
pub fn revision_of(store: &Store, view: &Value) -> Result<u64, StoreError> {
    let hash = full_hash(view);
    store.with_tx(|conn| {
        let read = |key: &str| -> rusqlite::Result<Option<String>> {
            conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
        };
        let revision = read("view_revision")?
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        if read("view_full_hash")?.as_deref() == Some(hash.as_str()) && revision > 0 {
            return Ok(revision);
        }
        let next = revision + 1;
        for (key, value) in [
            ("view_revision", next.to_string()),
            ("view_full_hash", hash.clone()),
        ] {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [key, value.as_str()],
            )?;
        }
        Ok(next)
    })
}

/// `federation::view`. The names are no part of the view: neither its revision nor its hash
/// moves with them.
pub fn view(ctx: &Ctx, request: names::ViewRequest) -> Result<SharedViewResponse, StoreError> {
    let mut built = build(ctx)?;
    let revision = revision_of(&ctx.store, &built.json)?;
    built.json["revision"] = json!(revision);
    let names = match request.names_have {
        Some(have) => {
            ctx.federation.names.refresh(built.names, now_ms());
            Some(names::missing(ctx, &have, built.json.to_string().len())?)
        }
        None => None,
    };
    let take = |key: &str| built.json[key].as_array().cloned().unwrap_or_default();
    Ok(SharedViewResponse {
        contract: 1,
        revision,
        generated_at: built.json["generated_at"].as_i64().unwrap_or(0),
        machine: Json(built.json["machine"].clone()),
        projects: take("projects").into_iter().map(Json).collect(),
        activities: take("activities").into_iter().map(Json).collect(),
        attention: take("attention").into_iter().map(Json).collect(),
        names,
    })
}

// --- history ----------------------------------------------------------------

/// Entries of shared projects after `after` (and after the turn-on of the sync
/// and of each project), as the closed list `SharedHistoryEntry`.
fn history_rows(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    after: i64,
    limit: u32,
    newest: bool,
) -> rusqlite::Result<Vec<Value>> {
    if projects.is_empty() {
        return Ok(vec![]);
    }
    let mut args: Vec<Sql> = vec![Sql::Integer(after)];
    let mut clauses = Vec::new();
    for (id, project) in projects {
        clauses.push("(a.project_id = ? AND h.seq > ?)");
        args.push(Sql::Text(id.clone()));
        args.push(Sql::Integer(project.since_seq));
    }
    args.push(Sql::Integer(i64::from(limit)));
    let sql = format!(
        "SELECT h.seq, h.at, h.activity_id, h.type, h.from_value, h.to_value, h.detail,
                a.root_id, a.kind, a.project_id, a.work_id
         FROM history h JOIN activities a ON a.id = h.activity_id
         WHERE h.seq > ? AND h.type IN ('state','command') AND ({})
         ORDER BY h.seq {} LIMIT ?",
        clauses.join(" OR "),
        if newest { "DESC" } else { "ASC" }
    );
    let mut statement = conn.prepare(&sql)?;
    let raw = statement
        .query_map(params_from_iter(args), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, Option<String>>(10)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for (seq, at, activity, kind_of, from, to, detail, root, kind, project, work) in raw {
        let command = if kind_of == "command" {
            let found = detail.as_deref().and_then(|command_id| {
                conn.query_row(
                    "SELECT action, origin, requester, status FROM commands WHERE id = ?1",
                    [command_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    },
                )
                .ok()
            });
            let Some((action, origin, requester, status)) = found else {
                continue;
            };
            let policy = requester
                .and_then(|r| serde_json::from_str::<Value>(&r).ok())
                .is_some_and(|r| r["actor"]["type"] == "policy");
            let origin = match origin.as_str() {
                _ if policy => "policy",
                // iii cloud knows no channel, and refuses a batch with one: answered there, it was done here.
                "channel" => "local",
                other => other,
            };
            Some(json!({ "action": action, "origin": origin, "status": status }))
        } else {
            None
        };
        out.push(json!({
            "seq": seq, "at": at, "activity_id": activity, "root_id": root,
            "kind": kind, "project_id": project, "type": kind_of,
            "from": if kind_of == "state" { from } else { None }, "to": if kind_of == "state" { to } else { None },
            "command": command, "work_id": work,
        }));
    }
    Ok(out)
}

/// `federation::history`: nothing unless the sync is on, and nothing from before it.
pub fn history(
    ctx: &Ctx,
    req: FederationHistoryRequest,
) -> Result<FederationHistoryResponse, StoreError> {
    let config = config::current(&ctx.policy);
    let grants = grants(&config);
    let after = req.after_seq.max(0);
    let since = history_since(&ctx.store);
    let (true, Some(since)) = (grants.history_sync, since) else {
        return Ok(FederationHistoryResponse {
            entries: vec![],
            last_seq: after,
        });
    };
    let limit = req.limit.unwrap_or(HISTORY_MAX).clamp(1, HISTORY_MAX);
    let labels = labels(ctx);
    let chosen = shared(&ctx.store);
    let mut entries = ctx
        .store
        .with_conn(|conn| history_rows(conn, &chosen, after.max(since), limit, false))?;
    for entry in &mut entries {
        let kind = entry["kind"].as_str().unwrap_or_default().to_owned();
        entry["label"] = json!(labels.get(&kind).cloned().unwrap_or(kind));
    }
    let last_seq = entries
        .last()
        .map_or(after, |e| e["seq"].as_i64().unwrap_or(after));
    Ok(FederationHistoryResponse {
        entries: entries.into_iter().map(Json).collect(),
        last_seq,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Value {
        json!({
            "contract": 1, "revision": 0, "generated_at": 1,
            "machine": { "local_id": "m", "resources": { "cpu_percent": 10.0, "memory_used": 1 } },
            "projects": [{ "id": "p", "name": "app", "active": 1, "attention": 0, "usage": { "cost_today_usd": 1.0, "agents_active": 1 } }],
            "activities": [{ "id": "a", "kind": "shell.job", "observed_state": "running", "cpu_percent": 4.0, "rss_bytes": 10 }],
            "attention": [],
        })
    }

    #[test]
    fn numbers_move_the_full_hash_but_not_the_structural_one() {
        let one = base();
        let mut other = base();
        other["generated_at"] = json!(99);
        other["machine"]["resources"]["cpu_percent"] = json!(90.0);
        other["activities"][0]["rss_bytes"] = json!(999);
        other["projects"][0]["usage"]["cost_today_usd"] = json!(5.0);
        assert_eq!(
            structural_hash(&one),
            structural_hash(&other),
            "resource numbers do not announce"
        );
        assert_ne!(
            full_hash(&one),
            full_hash(&other),
            "but they are a different view to send"
        );
        assert_eq!(
            full_hash(&one),
            full_hash(&{
                let mut same = base();
                same["generated_at"] = json!(50);
                same["revision"] = json!(7);
                same
            }),
            "the clock and the revision are not the view"
        );
        let mut moved = base();
        moved["activities"][0]["observed_state"] = json!("stopped");
        assert_ne!(
            structural_hash(&one),
            structural_hash(&moved),
            "a state change announces"
        );
    }

    #[test]
    fn the_revision_follows_the_whole_view_and_not_the_clock() {
        let store = Store::open_in_memory().unwrap();
        let first = revision_of(&store, &base()).unwrap();
        let mut later = base();
        later["generated_at"] = json!(500);
        assert_eq!(
            revision_of(&store, &later).unwrap(),
            first,
            "a keepalive that reads the same"
        );
        later["machine"]["resources"]["cpu_percent"] = json!(55.0);
        let second = revision_of(&store, &later).unwrap();
        assert!(
            second > first,
            "a keepalive that reads new numbers is a greater revision"
        );
        assert_eq!(revision_of(&store, &later).unwrap(), second);
    }

    #[test]
    fn a_function_id_is_one_and_only_that() {
        assert!(function_id("github::pr::create"));
        assert!(!function_id("plain"));
        assert!(!function_id("rm -rf /::x"));
        assert!(!function_id("a::b c"));
        assert!(!function_id(&format!("a::{}", "x".repeat(200))));
    }
}
