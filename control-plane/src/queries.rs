//! Reads over the stored inventory: one activity, its graph, its history and
//! its explanation (§4.3). `explain` is built only from the stored rows, the
//! `parent_id` chain and the stored relations: nothing else is consulted, and
//! the test at the bottom proves an id mentioned anywhere else adds nothing.

use std::collections::{BTreeSet, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::authority::Scope;
use crate::store::rows;
use crate::store::{SUMMARY_COLUMNS, Store, StoreError, summary_row};
use crate::types::{ActivitySummary, GraphResponse, HistoryResponse, Relation};

type Result<T> = std::result::Result<T, StoreError>;

const TERMINAL: &str = "('stopped','completed','failed')";

fn allowed(scope: Option<&Scope>, row: &Value) -> bool {
    scope.is_none_or(|scope| {
        scope.allows(
            row["project_id"].as_str(),
            row["kind"].as_str().unwrap_or_default(),
        )
    })
}

fn relation_rows(conn: &Connection, sql: &str, id: &str) -> rusqlite::Result<Vec<Relation>> {
    let mut statement = conn.prepare(sql)?;
    statement
        .query_map([id], |row| {
            Ok(Relation {
                source_id: row.get(0)?,
                target_id: row.get(1)?,
                relation: row.get(2)?,
                origin: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                created_at: row.get::<_, Option<i64>>(4)?.unwrap_or_default(),
            })
        })?
        .collect()
}

/// One activity: its row, its relations (both directions) and its open attention.
pub fn get(store: &Store, id: &str, scope: Option<&Scope>) -> Result<Option<Value>> {
    store.with_conn(|conn| {
        // A page of the console knows a conversation by its session alone.
        let of_session = "SELECT id FROM activities WHERE kind = 'agent.session' AND external_id = ?1
                          AND NOT EXISTS (SELECT 1 FROM activities WHERE id = ?1)";
        let found: Option<String> = conn
            .prepare_cached(of_session)?
            .query_row([id], |r| r.get(0))
            .optional()?;
        let id = found.as_deref().unwrap_or(id);
        let Some(mut row) = rows::activity_json(conn, id)? else {
            return Ok(None);
        };
        if !allowed(scope, &row) {
            return Ok(None);
        }
        // What the map shows of it, under the names its summary uses.
        row["cpu_percent"] = json!(row["cpu_permille"].as_f64().map(|p| p / 10.0));
        row["ports"] = row["listening_ports"].clone();
        // When a schedule runs next, at the top as the list has it (D-32).
        row["next_run_at"] = json!(row["attributes"]["next_run_at"].as_i64());
        // Where the work came from is its root's; a conversation shows its scope.
        row["started_from"] = json!(started_from(conn, id, &row));
        if let Some(object) = row.as_object_mut() {
            object.remove("started_from_ref");
        }
        // As the list says them: the chat that made a schedule (D-77), what it did not do (D-122), and that it
        // left the work undone (D-145).
        if let Some(summary) = summaries(conn, &BTreeSet::from([id.to_owned()]), None)?.pop() {
            if let Some(chat) = summary.chat {
                row["chat"] = json!(chat);
            }
            if let Some(did_not) = summary.did_not {
                row["did_not"] = json!(did_not);
            }
            if summary.unfinished == Some(true) {
                row["unfinished"] = json!(true);
            }
            // A fix goes on between two turns of its agent (D-203).
            row["observed_state"] = json!(summary.observed_state);
            row["finished_at"] = json!(summary.finished_at);
        }
        // Its agent may have ended before the deploy, with an answer that asks for it (D-220).
        if let Some(deployed) = crate::federation::fixes::deployed_as(conn, id)? {
            row["deployed_as"] = deployed;
        }
        row["chat_scope"] = json!(
            conn.query_row("SELECT scope FROM chat_scopes WHERE activity_id = ?1", [id], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
        );
        let outgoing = relation_rows(
            conn,
            "SELECT source_id, target_id, relation, origin, created_at FROM relations WHERE source_id = ?1",
            id,
        )?;
        let incoming = relation_rows(
            conn,
            "SELECT source_id, target_id, relation, origin, created_at FROM relations WHERE target_id = ?1",
            id,
        )?;
        let mut statement = conn.prepare(
            "SELECT id, kind, severity, title, state FROM attention WHERE activity_id = ?1 AND state = 'open'
             ORDER BY created_at",
        )?;
        let attention = statement
            .query_map([id], |r| {
                Ok(json!({ "id": r.get::<_, String>(0)?, "kind": r.get::<_, Option<String>>(1)?,
                           "severity": r.get::<_, Option<String>>(2)?, "title": r.get::<_, Option<String>>(3)?,
                           "state": r.get::<_, Option<String>>(4)? }))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Some(json!({
            "activity": row,
            "relations": { "outgoing": outgoing, "incoming": incoming },
            "attention": attention,
        })))
    })
}

fn summaries(
    conn: &Connection,
    ids: &BTreeSet<String>,
    scope: Option<&Scope>,
) -> rusqlite::Result<Vec<ActivitySummary>> {
    let mut out = Vec::new();
    let mut statement = conn.prepare(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM activities WHERE id = ?1"
    ))?;
    for id in ids {
        if let Some(found) = statement.query_row([id], summary_row).optional()?
            && scope.is_none_or(|s| s.allows(found.project_id.as_deref(), &found.kind))
        {
            out.push(found);
        }
    }
    Ok(out)
}

pub struct GraphQuery<'a> {
    pub activity_id: Option<&'a str>,
    pub root_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub depth: u8,
    pub relations: Option<&'a [String]>,
}

const GRAPH_CAP: usize = 2000;

/// The activities around one (breadth first over relations in both
/// directions), or a whole tree (`root_id`), or a project's active ones, with
/// the relations among them.
pub fn graph(
    store: &Store,
    query: &GraphQuery<'_>,
    scope: Option<&Scope>,
) -> Result<GraphResponse> {
    store.with_conn(|conn| {
        let mut nodes: BTreeSet<String> = BTreeSet::new();
        let wanted = |relation: &str| query.relations.is_none_or(|r| r.iter().any(|x| x == relation));
        if let Some(root) = query.root_id {
            nodes.insert(root.to_owned());
            let mut statement = conn.prepare("SELECT id FROM activities WHERE root_id = ?1 LIMIT ?2")?;
            for id in statement.query_map(params![root, GRAPH_CAP as i64], |r| r.get::<_, String>(0))? {
                nodes.insert(id?);
            }
        }
        if let Some(project) = query.project_id {
            let mut statement = conn.prepare(&format!(
                "SELECT id FROM activities WHERE project_id = ?1 AND observed_state NOT IN {TERMINAL} LIMIT ?2"
            ))?;
            for id in statement.query_map(params![project, GRAPH_CAP as i64], |r| r.get::<_, String>(0))? {
                nodes.insert(id?);
            }
        }
        if let Some(start) = query.activity_id {
            nodes.insert(start.to_owned());
            let mut frontier = vec![start.to_owned()];
            for _ in 0..query.depth.clamp(1, 16) {
                let mut next = Vec::new();
                for id in &frontier {
                    let mut statement = conn.prepare(
                        "SELECT target_id, relation FROM relations WHERE source_id = ?1
                         UNION SELECT source_id, relation FROM relations WHERE target_id = ?1",
                    )?;
                    let neighbours = statement
                        .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    for (neighbour, relation) in neighbours {
                        if wanted(&relation) && nodes.len() < GRAPH_CAP && nodes.insert(neighbour.clone()) {
                            next.push(neighbour);
                        }
                    }
                }
                if next.is_empty() {
                    break;
                }
                frontier = next;
            }
        }
        let nodes_found = summaries(conn, &nodes, scope)?;
        let visible: HashSet<&str> = nodes_found.iter().map(|n| n.id.as_str()).collect();
        let mut edges = Vec::new();
        let mut statement = conn.prepare(
            "SELECT source_id, target_id, relation, origin, created_at FROM relations WHERE source_id = ?1",
        )?;
        for node in &nodes_found {
            let rows = statement.query_map([&node.id], |row| {
                Ok(Relation {
                    source_id: row.get(0)?,
                    target_id: row.get(1)?,
                    relation: row.get(2)?,
                    origin: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    created_at: row.get::<_, Option<i64>>(4)?.unwrap_or_default(),
                })
            })?;
            for edge in rows {
                let edge = edge?;
                if visible.contains(edge.target_id.as_str()) && wanted(&edge.relation) {
                    edges.push(edge);
                }
            }
        }
        Ok(GraphResponse { nodes: nodes_found, edges })
    })
}

pub fn history(
    store: &Store,
    activity_id: Option<&str>,
    project_id: Option<&str>,
    types: Option<&[String]>,
    cursor: Option<&str>,
    limit: Option<u32>,
    scope: Option<&Scope>,
) -> Result<HistoryResponse> {
    let limit = limit.unwrap_or(100).clamp(1, 500) as usize;
    let before: i64 = cursor.and_then(|c| c.parse().ok()).unwrap_or(i64::MAX);
    let types = types.map(|types| json!(types).to_string());
    // By the activity alone, for the index of its history to be used.
    let one = match activity_id {
        Some(_) => "h.activity_id = ?2",
        None => "?2 IS NULL",
    };
    store.with_conn(|conn| {
        // Read until the page is full: what the types or the scope leave out does not count, and what is
        // older than it is never taken for the end.
        let mut statement = conn.prepare(&format!(
            "SELECT h.seq, h.activity_id, h.at, h.type, h.from_value, h.to_value, h.detail, a.project_id, a.kind
             FROM history h LEFT JOIN activities a ON a.id = h.activity_id
             WHERE h.seq < ?1 AND {one} AND (?3 IS NULL OR a.project_id = ?3)
               AND (?4 IS NULL OR h.type IN (SELECT value FROM json_each(?4)))
             ORDER BY h.seq DESC",
        ))?;
        let mut entries: Vec<Value> = Vec::new();
        let mut cursor = None;
        let mut rows = statement.query(params![before, activity_id, project_id, types])?;
        while let Some(r) = rows.next()? {
            let (project, kind): (Option<String>, Option<String>) = (r.get(7)?, r.get(8)?);
            if !scope.is_none_or(|s| s.allows(project.as_deref(), kind.as_deref().unwrap_or_default())) {
                continue;
            }
            if entries.len() == limit {
                cursor = entries.last().map(|e| e["seq"].to_string());
                break;
            }
            entries.push(json!({
                "seq": r.get::<_, i64>(0)?, "activity_id": r.get::<_, Option<String>>(1)?,
                "at": r.get::<_, Option<i64>>(2)?, "type": r.get::<_, Option<String>>(3)?,
                "from": r.get::<_, Option<String>>(4)?, "to": r.get::<_, Option<String>>(5)?,
                "detail": r.get::<_, Option<String>>(6)?,
            }));
        }
        Ok(HistoryResponse { entries, cursor })
    })
}

// --- attention -----------------------------------------------------------------

fn attention_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let parse = |text: Option<String>| text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let (kind, project) = (
        r.get::<_, Option<String>>(3)?,
        r.get::<_, Option<String>>(14)?,
    );
    let waits = crate::attention::waits(kind.as_deref().unwrap_or_default(), project.as_deref());
    let mut item = json!({
        "id": r.get::<_, String>(0)?, "activity_id": r.get::<_, Option<String>>(1)?,
        "source": r.get::<_, Option<String>>(2)?, "kind": kind, "waits": waits,
        "severity": r.get::<_, Option<String>>(4)?, "title": r.get::<_, Option<String>>(5)?,
        "description": r.get::<_, Option<String>>(6)?, "subject": parse(r.get(7)?),
        "actions": parse(r.get(8)?).unwrap_or(json!([])), "state": r.get::<_, Option<String>>(9)?,
        "created_at": r.get::<_, Option<i64>>(10)?, "resolved_at": r.get::<_, Option<i64>>(11)?,
        "resolved_by": parse(r.get(12)?), "cp_rev": r.get::<_, Option<i64>>(13)?,
        "project_id": project, "activity_kind": r.get::<_, Option<String>>(15)?,
        "activity_label": r.get::<_, Option<String>>(16)?,
    });
    // A chat goes by its last fix: a row says the one that waits.
    if let Some(name) = crate::attention::name_of(&item["subject"]) {
        item["name"] = Value::String(name);
    }
    // What a message's brief warns of, so its row says it unopened (5.6.3).
    if let Some(risk) = r.get::<_, Option<String>>(18)? {
        item["risk"] = Value::String(risk);
    }
    // What the person approves, and who asks. `attention::get` adds the arguments. An approval of
    // ours hangs on the first activity it would touch, which is not who asks.
    if item["kind"] == "approval" {
        let subject = &item["subject"];
        let text = |key: &str| item[key].as_str().unwrap_or_default();
        let (words, cut) =
            crate::attention::words_of(subject, text("title"), text("description")).unzip();
        item["call"] = json!({
            "function_id": subject["value"].as_str().filter(|_| subject["type"] == "function_id"),
            "words": words, "cut": cut.unwrap_or_default(), "arguments": null,
            "asked_by": r.get::<_, Option<String>>(17)?.filter(|_| item["source"] != "control-plane"),
        });
        if let Some(subject) = item["subject"].as_object_mut() {
            subject.retain(|key, _| key == "type" || key == "value");
        }
    }
    Ok(item)
}

/// An agent reads that its project has an approval open, and not what a call of another one does:
/// the gate keeps its held calls from every agent. The person and their conversations read it all.
fn for_reader(item: &mut Value, scope: Option<&Scope>) {
    if let (Some(_), Some(item)) = (scope, item.as_object_mut()) {
        item.remove("call");
        item.remove("asked");
    }
}

/// Why the agent asks, what the call would delete, and the question in one shape: what the names
/// tell the person's browsers (`asked`).
fn with_asked(conn: &rusqlite::Connection, item: &mut Value) -> rusqlite::Result<()> {
    let text = |key: &str| item[key].as_str().unwrap_or_default();
    if !matches!(text("kind"), "approval" | "question") {
        return Ok(());
    }
    let (id, kind, description) = (text("id"), text("kind"), text("description"));
    let asked = crate::attention::asked::of(conn, id, kind, description, &item["actions"])?;
    item["asked"] = json!(asked);
    Ok(())
}

/// What the channels did with the item (`deliveries`), and, when a channel
/// answered it, which one (`resolved_by.channel`), company view §1.7.
fn with_channels(conn: &rusqlite::Connection, item: &mut Value) -> rusqlite::Result<()> {
    let id = item["id"].as_str().unwrap_or_default().to_owned();
    let mut statement = conn.prepare(
        "SELECT channel, state, at
         FROM channel_deliveries
         WHERE item_id = ?1 AND state IN ('sent', 'failed', 'withdrawn') ORDER BY at, channel",
    )?;
    let deliveries = statement
        .query_map([&id], |r| {
            Ok(json!({ "channel": r.get::<_, String>(0)?, "state": r.get::<_, String>(1)?, "at": r.get::<_, i64>(2)? }))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    item["deliveries"] = Value::Array(deliveries);
    if item["resolved_by"]["origin"] == "channel"
        && let Some(channel) = item["resolved_by"]["actor"]["id"]
            .as_str()
            .map(str::to_owned)
    {
        // Who answered in the channel stays on this machine.
        if let Some(account) = item["resolved_by"]["actor"]["person"]
            .as_str()
            .map(str::to_owned)
        {
            item["resolved_by"]["account"] = Value::String(account);
        }
        item["resolved_by"]["channel"] = Value::String(channel);
    }
    Ok(())
}

const ATTENTION_SELECT: &str = "SELECT t.id, t.activity_id, t.source, t.kind, t.severity, t.title, t.description,
    t.subject, t.actions, t.state, t.created_at, t.resolved_at, t.resolved_by, t.cp_rev, a.project_id, a.kind,
    a.label, a.name, (SELECT json_extract(m.brief, '$.risk.kind') FROM message_threads m
              WHERE t.kind = 'message' AND m.id = t.activity_id)
    FROM attention t LEFT JOIN activities a ON a.id = t.activity_id";

pub fn attention_list(
    store: &Store,
    state: &str,
    project_id: Option<&str>,
    cursor: Option<&str>,
    limit: Option<u32>,
    scope: Option<&Scope>,
) -> Result<(Vec<Value>, u32, Option<String>)> {
    let limit = limit.unwrap_or(100).clamp(1, 500) as usize;
    let offset: usize = cursor.and_then(|c| c.parse().ok()).unwrap_or(0);
    store.with_conn(|conn| {
        let mut statement = conn.prepare(&format!(
            "{ATTENTION_SELECT} WHERE (?1 = 'all' OR t.state = ?1) AND (?2 IS NULL OR a.project_id = ?2)
             ORDER BY t.created_at DESC, t.id"
        ))?;
        let all = statement
            .query_map(params![state, project_id], attention_json)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let visible: Vec<Value> = all
            .into_iter()
            .filter(|item| {
                scope.is_none_or(|s| {
                    s.allows(item["project_id"].as_str(), item["activity_kind"].as_str().unwrap_or_default())
                })
            })
            .collect();
        let waiting = |i: &&Value| i["state"] == "open" && i["waits"] == json!(true);
        let open = visible.iter().filter(waiting).count() as u32;
        let next = (visible.len() > offset + limit).then(|| (offset + limit).to_string());
        let mut page: Vec<Value> = visible.into_iter().skip(offset).take(limit).collect();
        for item in &mut page {
            with_channels(conn, item)?;
            with_asked(conn, item)?;
            for_reader(item, scope);
        }
        Ok((page, open, next))
    })
}

pub fn attention_get(store: &Store, id: &str, scope: Option<&Scope>) -> Result<Option<Value>> {
    store.with_conn(|conn| {
        let item = conn
            .query_row(
                &format!("{ATTENTION_SELECT} WHERE t.id = ?1"),
                [id],
                attention_json,
            )
            .optional()?;
        let mut item = item.filter(|item| {
            scope.is_none_or(|s| {
                s.allows(
                    item["project_id"].as_str(),
                    item["activity_kind"].as_str().unwrap_or_default(),
                )
            })
        });
        if let Some(item) = item.as_mut() {
            with_channels(conn, item)?;
            with_asked(conn, item)?;
            for_reader(item, scope);
        }
        Ok(item)
    })
}

// --- relations ---------------------------------------------------------------

pub fn add_relation(
    store: &Store,
    source: &str,
    target: &str,
    relation: &str,
    now: i64,
) -> Result<Option<Relation>> {
    store.with_tx(|conn| {
        if !rows::exists(conn, source)? || !rows::exists(conn, target)? {
            return Ok(None);
        }
        conn.execute(
            "INSERT OR IGNORE INTO relations (source_id, target_id, relation, origin, created_at)
             VALUES (?1, ?2, ?3, 'declared', ?4)",
            params![source, target, relation, now],
        )?;
        let rev = rows::next_rev(conn)?;
        conn.execute(
            "UPDATE activities SET cp_rev = ?2 WHERE id = ?1",
            params![source, rev],
        )?;
        rows::history(
            conn,
            source,
            now,
            "relation_added",
            None,
            Some(relation),
            Some(target),
        )?;
        Ok(Some(Relation {
            source_id: source.into(),
            target_id: target.into(),
            relation: relation.into(),
            origin: "declared".into(),
            created_at: now,
        }))
    })
}

pub fn remove_relation(
    store: &Store,
    source: &str,
    target: &str,
    relation: &str,
    now: i64,
) -> Result<bool> {
    store.with_tx(|conn| {
        let removed = conn.execute(
            "DELETE FROM relations WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3 AND origin = 'declared'",
            params![source, target, relation],
        )? > 0;
        if removed {
            let rev = rows::next_rev(conn)?;
            conn.execute("UPDATE activities SET cp_rev = ?2 WHERE id = ?1", params![source, rev])?;
            rows::history(conn, source, now, "relation_removed", Some(relation), None, Some(target))?;
        }
        Ok(removed)
    })
}

// --- explain -----------------------------------------------------------------

fn name_of(conn: &Connection, id: &str) -> (String, String, String) {
    conn.query_row(
        "SELECT COALESCE(name,''), COALESCE(kind,''), COALESCE(observed_state,'') FROM activities WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap_or_default()
}

/// The active activities that `use` or `depend_on` `target`.
fn active_users(conn: &Connection, target: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare(&format!(
        "SELECT r.source_id FROM relations r JOIN activities a ON a.id = r.source_id
         WHERE r.target_id = ?1 AND r.relation IN ('depends_on','uses') AND a.observed_state NOT IN {TERMINAL}"
    ))?;
    statement
        .query_map([target], |r| r.get::<_, String>(0))?
        .collect()
}

/// The activities under `id` by `parent_id`, `id` included.
pub fn descendants(conn: &Connection, id: &str) -> rusqlite::Result<Vec<String>> {
    let mut all = vec![id.to_owned()];
    let mut index = 0;
    while index < all.len() && all.len() < 1000 {
        let mut statement = conn.prepare("SELECT id FROM activities WHERE parent_id = ?1")?;
        let children = statement
            .query_map([&all[index]], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for child in children {
            if !all.contains(&child) {
                all.push(child);
            }
        }
        index += 1;
    }
    Ok(all)
}

/// The fixed sentence of a `reason.code` (§4.3).
pub fn reason_text(code: &str, by: Option<&str>) -> String {
    match (code, by) {
        ("spawned_by", Some(name)) => format!("Started by “{name}”."),
        ("spawned_by", None) => "Started by another activity.".into(),
        ("started_by_user", _) => "Started by you.".into(),
        ("started_by_worker", Some(name)) => format!("Started by the worker “{name}”."),
        ("started_by_worker", None) => "Started by a worker.".into(),
        ("scheduled", _) => "Started by a schedule.".into(),
        ("started_from_cloud", _) => "Started from iii cloud by you.".into(),
        ("started_from", Some(origin)) => started_from_text(origin).into(),
        _ => "Started on this machine.".into(),
    }
}

/// The fixed sentence of each origin (company view §1.1); provisional until
/// the design hands its words over.
pub fn started_from_text(origin: &str) -> &'static str {
    match origin {
        "console" => "Started from the Console by you.",
        "chat" => "Started from the Chat.",
        "terminal" => "Started in a terminal.",
        "slack" => "Started from Slack by you.",
        "telegram" => "Started from Telegram by you.",
        "email" => "Started from e-mail by you.",
        "whatsapp" => "Started from WhatsApp by you.",
        "kanban" => "Started from a ticket.",
        "cron" => "Started by a schedule.",
        "cloud" => "Started from iii cloud by you.",
        _ => "Started outside iii.",
    }
}

/// Where the work came from: its root's origin, else its own.
fn started_from(conn: &rusqlite::Connection, id: &str, row: &Value) -> Option<String> {
    let root = row["root_id"].as_str().filter(|r| *r != id);
    root.and_then(|root| {
        conn.query_row(
            "SELECT started_from FROM activities WHERE id = ?1",
            [root],
            |r| r.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
    })
    .or_else(|| row["started_from"].as_str().map(str::to_owned))
}

pub fn explain(store: &Store, id: &str, scope: Option<&Scope>, now: i64) -> Result<Option<Value>> {
    store.with_conn(|conn| {
        let Some(row) = rows::activity_json(conn, id)? else {
            return Ok(None);
        };
        if !allowed(scope, &row) {
            return Ok(None);
        }
        let text = |key: &str| row[key].as_str().map(str::to_owned);
        // The chain up the stored parent_id, nearest first.
        let mut chain = Vec::new();
        let mut seen: HashSet<String> = HashSet::from([id.to_owned()]);
        let mut next = text("parent_id");
        while let Some(parent) = next {
            if !seen.insert(parent.clone()) || chain.len() >= 32 {
                break;
            }
            let (name, kind, _) = name_of(conn, &parent);
            chain.push(json!({ "activity_id": parent, "name": name, "kind": kind }));
            next = rows::parent_info(conn, &parent).and_then(|p| p.parent_id);
        }
        let owner_type = text("owner_type").unwrap_or_else(|| "user".into());
        let owner_id = text("owner_id");
        let parent_name = text("parent_id").map(|p| name_of(conn, &p).0);
        let origin = started_from(conn, id, &row);
        let code = if row["work_id"].is_string() {
            "started_from_cloud"
        } else if text("kind").as_deref() == Some("schedule.run") {
            "scheduled"
        } else if text("parent_id").is_some() {
            "spawned_by"
        } else if origin.is_some() {
            "started_from"
        } else if owner_type == "worker" {
            "started_by_worker"
        } else {
            "started_by_user"
        };
        let by = match code {
            "started_by_worker" => owner_id.as_deref().map(str::to_owned),
            "started_from" => origin.clone(),
            _ => parent_name.clone(),
        };
        let initiated_by = match (owner_type.as_str(), owner_id.as_deref()) {
            ("agent", Some(owner)) => {
                json!({ "activity_id": owner, "name": name_of(conn, owner).0, "owner_type": "agent" })
            }
            (kind, owner) => json!({ "activity_id": null, "name": owner, "owner_type": kind }),
        };
        let neighbours = |sql: &str| -> rusqlite::Result<Vec<(String, String)>> {
            let mut statement = conn.prepare(sql)?;
            statement
                .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect()
        };
        let depends_on = neighbours(
            "SELECT target_id, relation FROM relations WHERE source_id = ?1 AND relation IN ('depends_on','uses')",
        )?;
        let dependents = neighbours(&format!(
            "SELECT r.source_id, r.relation FROM relations r JOIN activities a ON a.id = r.source_id
             WHERE r.target_id = ?1 AND r.relation IN ('depends_on','uses') AND a.observed_state NOT IN {TERMINAL}"
        ))?;
        let tree: HashSet<String> = descendants(conn, id)?.into_iter().collect();
        let outside: Vec<&(String, String)> = dependents.iter().filter(|(s, _)| !tree.contains(s)).collect();
        let capabilities: Vec<String> = row["capabilities"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        let management = text("management").unwrap_or_default();
        // The plan's own rule decides what is outside iii (D75).
        let can_stop = (capabilities.iter().any(|c| c == "stop" || c == "close")
            && matches!(management.as_str(), "managed" | "adopted"))
            || crate::commands::stops_outside(
                &management,
                &text("provider").unwrap_or_default(),
                &capabilities,
                row["process"].is_object(),
            );
        let safe_to_stop = can_stop && outside.is_empty();
        let mut stop_impact = Vec::new();
        for child in tree.iter().filter(|c| c.as_str() != id) {
            let (name, _, state) = name_of(conn, child);
            if matches!(state.as_str(), "stopped" | "completed" | "failed") {
                continue;
            }
            // Shared by an active activity outside this tree: kept; else it stops with it.
            let outside_user = active_users(conn, child)?.iter().any(|user| !tree.contains(user));
            stop_impact.push(json!({
                "activity_id": child, "name": name,
                "effect": if outside_user { "kept_shared" } else { "stops_too" }
            }));
        }
        for (source, _) in &outside {
            let (name, _, _) = name_of(conn, source);
            stop_impact.push(json!({ "activity_id": source, "name": name, "effect": "loses_target" }));
        }
        let describe = |list: &[(String, String)]| -> Vec<Value> {
            list.iter()
                .map(|(other, relation)| {
                    json!({ "activity_id": other, "name": name_of(conn, other).0, "relation": relation })
                })
                .collect()
        };
        let started = row["started_at"].as_i64();
        let finished = row["finished_at"].as_i64();
        Ok(Some(json!({
            "activity": {
                "id": id, "name": row["name"], "label": row["label"], "kind": row["kind"],
                "project": { "id": row["project_id"] },
                "observed_state": row["observed_state"], "health": row["health"], "started_at": started,
                "started_from": origin,
                "running_for_ms": started.map(|s| (finished.unwrap_or(now) - s).max(0)),
            },
            "initiated_by": initiated_by,
            "reason": {
                "code": code, "activity_id": row["parent_id"],
                "text": reason_text(code, by.as_deref()),
            },
            "chain": chain,
            "resources": {
                "cpu_percent": row["cpu_permille"].as_f64().map(|p| p / 10.0), "rss_bytes": row["rss_bytes"],
                "ports": row["listening_ports"],
            },
            "depends_on": describe(&depends_on),
            "dependents": describe(&dependents),
            "safe_to_stop": safe_to_stop,
            "stop_impact": stop_impact,
            "capabilities": capabilities,
        })))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(
        store: &Store,
        id: &str,
        name: &str,
        parent: Option<&str>,
        state: &str,
        caps: &str,
        attributes: &str,
    ) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO activities (id, kind, name, parent_id, observed_state, capabilities, attributes,
                                             management, owner_type, owner_id, started_at, project_id)
                     VALUES (?1, 'shell.job', ?2, ?3, ?4, ?5, ?6, 'managed', 'user', 'local', 1000, 'prj_1')",
                    params![id, name, parent, state, caps, attributes],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    fn relate(store: &Store, source: &str, target: &str, relation: &str) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO relations VALUES (?1, ?2, ?3, 'declared', 1)",
                    params![source, target, relation],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    /// D-32: the detail read `get`, which had no `next_run_at`, and showed
    /// the schedule's age instead of its next run.
    #[test]
    fn get_says_when_a_schedule_runs_next_as_the_list_does() {
        let store = Store::open_in_memory().unwrap();
        put(
            &store,
            "nightly",
            "Resumo diário",
            None,
            "waiting",
            "[]",
            r#"{"target":"harness::send","next_run_at":1900000000000}"#,
        );
        put(&store, "job", "Job", None, "running", "[]", "{}");
        let got = get(&store, "nightly", None).unwrap().unwrap();
        assert_eq!(
            got["activity"]["next_run_at"], 1_900_000_000_000_i64,
            "{got}"
        );
        let (listed, _) = store
            .list_activities(
                &crate::types::ActivityFilter::default(),
                crate::types::ListOrder::default(),
                None,
                None,
            )
            .unwrap();
        let row = listed.iter().find(|a| a.id == "nightly").unwrap();
        assert_eq!(json!(row.next_run_at), got["activity"]["next_run_at"]);
        let job = get(&store, "job", None).unwrap().unwrap();
        assert_eq!(job["activity"]["next_run_at"], Value::Null);
    }

    /// D-77: a schedule a chat made says which chat, in the list and in the detail.
    #[test]
    fn a_schedule_of_a_chat_says_which_one() {
        let store = Store::open_in_memory().unwrap();
        for id in ["chat", "poll", "gone", "mine"] {
            put(&store, id, id, None, "waiting", r#"["stop"]"#, "{}");
        }
        store
            .with_conn(|c| {
                c.execute_batch(
                    "UPDATE activities SET kind = 'agent.session', external_id = 's1', name = 'Build orchestrator'
                       WHERE id = 'chat';
                     UPDATE activities SET kind = 'schedule' WHERE id != 'chat';
                     UPDATE activities SET session_id = 's1' WHERE id = 'poll';
                     UPDATE activities SET session_id = 's2' WHERE id = 'gone';",
                )
            })
            .unwrap();
        let (listed, _) = store
            .list_activities(
                &crate::types::ActivityFilter::default(),
                crate::types::ListOrder::default(),
                None,
                None,
            )
            .unwrap();
        let named =
            json!({ "activity_id": "chat", "session_id": "s1", "name": "Build orchestrator" });
        let gone = json!({ "activity_id": null, "session_id": "s2", "name": null });
        for (id, chat) in [
            ("poll", named),
            ("gone", gone),
            ("mine", Value::Null),
            ("chat", Value::Null),
        ] {
            let row = json!(listed.iter().find(|a| a.id == id).unwrap());
            assert_eq!(row["chat"], chat, "{id}");
            let got = get(&store, id, None).unwrap().unwrap();
            assert_eq!(got["activity"]["chat"], chat, "{id}");
        }
    }

    #[test]
    fn get_has_the_cpu_and_the_ports_the_map_shows() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "web", "Dev server", None, "running", "[]", "{}");
        store
            .with_conn(|c| {
                c.execute(
                    "UPDATE activities SET cpu_permille = 125, listening_ports = '[18101]' WHERE id = 'web'",
                    [],
                )
                .map(|_| ())
            })
            .unwrap();
        let got = get(&store, "web", None).unwrap().unwrap();
        assert_eq!(got["activity"]["cpu_percent"], 12.5, "{got}");
        assert_eq!(got["activity"]["ports"], json!([18101]), "{got}");
        let summary = store
            .with_conn(|c| {
                c.query_row(
                    &format!(
                        "SELECT {} FROM activities WHERE id = 'web'",
                        crate::store::SUMMARY_COLUMNS
                    ),
                    [],
                    crate::store::summary_row,
                )
            })
            .unwrap();
        assert_eq!(summary.cpu_percent, Some(12.5));
        assert_eq!(summary.ports, Some(vec![18101]));
    }

    #[test]
    fn explain_walks_only_the_parent_chain_and_the_stored_relations() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "root", "Release", None, "running", "[]", "{}");
        put(
            &store,
            "build",
            "Build",
            Some("root"),
            "running",
            r#"["stop"]"#,
            "{}",
        );
        // `other` is named in an attribute and in no relation or parent chain.
        put(&store, "stray", "Stray", None, "running", "[]", "{}");
        put(
            &store,
            "a",
            "A",
            Some("build"),
            "running",
            r#"["stop"]"#,
            r#"{"target":"stray","depends":"stray"}"#,
        );
        relate(&store, "viewer", "build", "uses");
        put(&store, "viewer", "Viewer", None, "running", "[]", "{}");

        let out = explain(&store, "a", None, 5000).unwrap().unwrap();
        let chain: Vec<&str> = out["chain"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["activity_id"].as_str().unwrap())
            .collect();
        assert_eq!(chain, vec!["build", "root"]);
        let text = out.to_string();
        assert!(
            !text.contains("stray"),
            "an id only mentioned in attributes is not followed: {text}"
        );
        assert!(out["depends_on"].as_array().unwrap().is_empty());
        assert_eq!(out["reason"]["code"], "spawned_by");
        assert_eq!(out["reason"]["text"], "Started by “Build”.");
        assert_eq!(out["activity"]["running_for_ms"], 4000);

        let build = explain(&store, "build", None, 5000).unwrap().unwrap();
        assert_eq!(build["dependents"][0]["activity_id"], "viewer");
        assert_eq!(
            build["safe_to_stop"], false,
            "someone outside the tree uses it"
        );
        let effects: Vec<(String, String)> = build["stop_impact"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["activity_id"].as_str().unwrap().into(),
                    e["effect"].as_str().unwrap().into(),
                )
            })
            .collect();
        assert!(effects.contains(&("a".into(), "stops_too".into())));
        assert!(effects.contains(&("viewer".into(), "loses_target".into())));
    }

    #[test]
    fn a_shared_child_is_kept_and_a_lone_activity_is_safe_to_stop() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "p", "P", None, "running", r#"["stop"]"#, "{}");
        put(&store, "c", "C", Some("p"), "running", r#"["stop"]"#, "{}");
        put(&store, "other", "Other", None, "running", "[]", "{}");
        relate(&store, "other", "c", "uses");
        let out = explain(&store, "p", None, 1).unwrap().unwrap();
        assert_eq!(out["stop_impact"][0]["effect"], "kept_shared");
        assert_eq!(out["safe_to_stop"], true);
        let alone = explain(&store, "other", None, 1).unwrap().unwrap();
        assert_eq!(alone["safe_to_stop"], false, "no stop capability");
    }

    /// D75: what is outside iii is stopped by one rule, and `explain` says
    /// the same as the plan.
    #[test]
    fn an_observed_activity_with_stop_and_a_process_can_be_stopped() {
        let store = Store::open_in_memory().unwrap();
        for (id, management, caps, process) in [
            (
                "port",
                "observed",
                r#"["stop","adopt"]"#,
                r#"{"pid":7,"start_time":1}"#,
            ),
            (
                "no-stop",
                "observed",
                r#"["adopt"]"#,
                r#"{"pid":8,"start_time":1}"#,
            ),
            ("no-process", "observed", r#"["stop"]"#, "null"),
        ] {
            put(&store, id, id, None, "running", caps, "{}");
            store
                .with_conn(|c| {
                    c.execute(
                        "UPDATE activities SET management = ?2, process = ?3 WHERE id = ?1",
                        params![id, management, process],
                    )
                    .map(|_| ())
                })
                .unwrap();
        }
        let safe =
            |id: &str| explain(&store, id, None, 1).unwrap().unwrap()["safe_to_stop"].clone();
        assert_eq!(safe("port"), true);
        assert_eq!(safe("no-stop"), false);
        assert_eq!(safe("no-process"), false);
    }

    #[test]
    fn scope_hides_what_belongs_to_another_project() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "mine", "Mine", None, "running", "[]", "{}");
        let own = Scope::project(Some("prj_1".into()));
        let other = Scope::project(Some("prj_2".into()));
        assert!(explain(&store, "mine", Some(&own), 1).unwrap().is_some());
        assert!(explain(&store, "mine", Some(&other), 1).unwrap().is_none());
        assert!(get(&store, "mine", Some(&other)).unwrap().is_none());
        let g = graph(
            &store,
            &GraphQuery {
                activity_id: Some("mine"),
                root_id: None,
                project_id: None,
                depth: 2,
                relations: None,
            },
            Some(&other),
        )
        .unwrap();
        assert!(g.nodes.is_empty());
    }

    #[test]
    fn graph_follows_relations_to_the_depth_and_history_pages() {
        let store = Store::open_in_memory().unwrap();
        for id in ["a", "b", "c"] {
            put(&store, id, id, None, "running", "[]", "{}");
        }
        relate(&store, "a", "b", "uses");
        relate(&store, "b", "c", "depends_on");
        let q = |depth| GraphQuery {
            activity_id: Some("a"),
            root_id: None,
            project_id: None,
            depth,
            relations: None,
        };
        assert_eq!(graph(&store, &q(1), None).unwrap().nodes.len(), 2);
        let full = graph(&store, &q(2), None).unwrap();
        assert_eq!((full.nodes.len(), full.edges.len()), (3, 2));
        let only = [String::from("uses")];
        let filtered = graph(
            &store,
            &GraphQuery {
                relations: Some(&only),
                ..q(3)
            },
            None,
        )
        .unwrap();
        assert_eq!(filtered.nodes.len(), 2);

        store
            .with_tx(|c| {
                for n in 0..5 {
                    rows::history(c, "a", n, "state", None, Some("x"), None)?;
                }
                Ok(())
            })
            .unwrap();
        let first = history(&store, Some("a"), None, None, None, Some(2), None).unwrap();
        assert_eq!(first.entries.len(), 2);
        let second = history(
            &store,
            Some("a"),
            None,
            None,
            first.cursor.as_deref(),
            Some(10),
            None,
        )
        .unwrap();
        assert_eq!(second.entries.len(), 3);
        assert!(second.cursor.is_none());
    }

    /// D-122: what a fix did is rare among what its activity went through, and none of it is left out.
    #[test]
    fn a_type_of_the_history_is_read_to_the_end() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_tx(|c| {
                for n in 1..=600 {
                    let kind = match n {
                        1 | 300 => "file_changed_by_the_fix",
                        2 => "sent_by_the_fix",
                        _ => "state",
                    };
                    rows::history(c, "a", n, kind, None, None, None)?;
                }
                rows::history(c, "b", 601, "sent_by_the_fix", None, None, None)
            })
            .unwrap();
        let did = [
            "file_changed_by_the_fix".to_owned(),
            "sent_by_the_fix".to_owned(),
        ];
        let read = |activity: Option<&str>, cursor: Option<&str>, limit: Option<u32>| {
            let page = history(&store, activity, None, Some(&did), cursor, limit, None).unwrap();
            let at = page.entries.iter().map(|e| e["at"].as_i64().unwrap());
            (at.collect::<Vec<_>>(), page.cursor)
        };
        assert_eq!(read(Some("a"), None, None), (vec![300, 2, 1], None));
        assert_eq!(read(None, None, None), (vec![601, 300, 2, 1], None));
        let (first, cursor) = read(Some("a"), None, Some(2));
        assert_eq!(first, [300, 2]);
        assert_eq!(read(Some("a"), cursor.as_deref(), Some(2)), (vec![1], None));
    }

    #[test]
    fn declared_relations_add_and_remove_and_only_declared_ones() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "a", "A", None, "running", "[]", "{}");
        put(&store, "b", "B", None, "running", "[]", "{}");
        assert!(
            add_relation(&store, "a", "missing", "uses", 1)
                .unwrap()
                .is_none()
        );
        assert!(add_relation(&store, "a", "b", "uses", 1).unwrap().is_some());
        assert!(!remove_relation(&store, "a", "b", "depends_on", 2).unwrap());
        assert!(remove_relation(&store, "a", "b", "uses", 2).unwrap());
    }

    #[test]
    fn a_child_shows_where_its_root_came_from() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "root", "Session", None, "running", "[]", "{}");
        put(&store, "run", "Run", Some("root"), "running", "[]", "{}");
        put(&store, "job", "Job", Some("run"), "running", "[]", "{}");
        put(&store, "alone", "Alone", None, "running", "[]", "{}");
        store
            .with_conn(|c| {
                c.execute(
                    "UPDATE activities SET started_from = 'slack', started_from_ref = 'abc' WHERE id = 'root'",
                    [],
                )?;
                // A child that carries another value keeps its root's: only the root decides.
                c.execute(
                    "UPDATE activities SET root_id = 'root', started_from = 'chat' WHERE id IN ('run','job')",
                    [],
                )
                .map(|_| ())
            })
            .unwrap();
        let job = get(&store, "job", None).unwrap().unwrap();
        assert_eq!(job["activity"]["started_from"], "slack");
        assert!(
            job["activity"].get("started_from_ref").is_none(),
            "the ref is not shown"
        );
        let listed = store
            .with_conn(|c| {
                c.query_row(
                    &format!("SELECT {SUMMARY_COLUMNS} FROM activities WHERE id = 'job'"),
                    [],
                    summary_row,
                )
            })
            .unwrap();
        assert_eq!(listed.started_from.as_deref(), Some("slack"));
        let root = explain(&store, "root", None, 2000).unwrap().unwrap();
        assert_eq!(root["reason"]["code"], "started_from");
        assert_eq!(root["reason"]["text"], "Started from Slack by you.");
        assert_eq!(root["activity"]["started_from"], "slack");
        // A child is still explained by its parent, and carries the origin.
        let run = explain(&store, "run", None, 2000).unwrap().unwrap();
        assert_eq!(run["reason"]["code"], "spawned_by");
        assert_eq!(run["activity"]["started_from"], "slack");
        let alone = explain(&store, "alone", None, 2000).unwrap().unwrap();
        assert_eq!(alone["reason"]["code"], "started_by_user");
        assert_eq!(started_from_text("something-new"), "Started outside iii.");
    }
}
