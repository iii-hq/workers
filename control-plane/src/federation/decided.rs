//! What was decided in the person's name, for their browsers: the last approvals and
//! questions that somebody answered and the fixes they deployed, each with what it asked,
//! as its item said it, and where the answer came from. It goes sealed, in the set of the
//! names ([`super::names`]).
//!
//! What closed with nobody's name on it was not decided, and a question put aside was not
//! answered: neither is told. Whoever is in a channel may answer there, so an answer given in
//! one goes with the name they have there, when it is a name (D-201).
//!
//! What a question was answered goes only with the chat on. It is the harness's: it is read
//! from there again after a restart, and is never on this disk.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::Notify;

use super::{SharedProject, chat, names, shared};
use crate::attention::{FIX_ITEM, asked};
use crate::ctx::Ctx;

/// The most decisions told, the newest.
const TOLD: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decision {
    /// In Unix milliseconds.
    at: i64,
    activity_id: String,
    /// The machine's own project, by name.
    project: String,
    /// `approval`, `question` or `fix`.
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    what: Option<names::Item>,
    /// `approve`, `deny`, `answer` or `deploy_fix`.
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer: Option<String>,
    by: By,
}

impl Decision {
    pub fn activity(&self) -> &str {
        &self.activity_id
    }
}

/// Where an answer came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
struct By {
    /// `cloud`, `console` (anywhere on this machine), `channel` or `agent`.
    place: &'static str,
    /// The chat key of the browser, while the person has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    key_id: Option<String>,
    /// The name of that browser, or the channel (`slack`).
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    /// Who answered in the channel, by their name there (`@Bob`).
    #[serde(skip_serializing_if = "Option::is_none")]
    who: Option<String>,
}

/// The name a channel gave of who answered. The address, the number or the id it says when it has
/// none (`U0AB12CD`) stays on this machine.
fn name_there(person: Option<&str>) -> Option<String> {
    let name = names::clip(person?)?;
    let address = name.trim_start_matches('@').contains('@');
    let id = name.contains(|c: char| c.is_ascii_digit()) && !name.contains(char::is_lowercase);
    (!address && !id).then_some(name)
}

/// What each question was answered, once the harness said it, in memory only.
#[derive(Default)]
pub struct State {
    answers: Mutex<HashMap<String, Option<String>>>,
    /// Wakes [`run`]: a question is told, and what it was answered is not known.
    look: Notify,
}

impl State {
    fn answers(&self) -> MutexGuard<'_, HashMap<String, Option<String>>> {
        self.answers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, item: &str) -> Option<String> {
        match self.answers().get(item) {
            Some(answer) => answer.clone(),
            None => {
                self.look.notify_one();
                None
            }
        }
    }
}

/// An item that somebody answered.
struct Row {
    id: String,
    activity: String,
    /// The conversation, as the harness knows it.
    session: String,
    project: String,
    kind: &'static str,
    action: &'static str,
    title: String,
    /// The fix, by its own name: "Fix #8 · production".
    fix: Option<String>,
    at: i64,
    by: Value,
}

/// When a project began to be shared: what was decided before it stays here. A version that did not
/// keep the hour is taken at the first thing that happened after it.
fn since(conn: &Connection, project: &SharedProject) -> rusqlite::Result<i64> {
    if let Some(at) = project.since_at {
        return Ok(at);
    }
    let first = conn
        .prepare_cached("SELECT at FROM history WHERE seq > ?1 ORDER BY seq LIMIT 1")?
        .query_row([project.since_seq], |r| r.get(0))
        .optional()?;
    Ok(first.unwrap_or(i64::MAX))
}

fn rows(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
) -> rusqlite::Result<Vec<Row>> {
    let mut began = HashMap::new();
    for (id, project) in projects {
        began.insert(id.as_str(), since(conn, project)?);
    }
    let mut statement = conn.prepare_cached(
        "SELECT t.id, t.activity_id, COALESCE(a.external_id, ''), COALESCE(a.project_id, ''),
                COALESCE(t.kind, ''), t.state, COALESCE(t.title, ''), t.resolved_at, t.resolved_by,
                COALESCE(t.subject, '')
         FROM attention t JOIN activities a ON a.id = t.activity_id
         WHERE t.state != 'open' AND t.resolved_at IS NOT NULL AND t.resolved_by IS NOT NULL
         ORDER BY t.resolved_at DESC, t.id",
    )?;
    let mut found = statement.query([])?;
    let mut out = Vec::new();
    while let Some(r) = found.next()? {
        if out.len() == TOLD {
            break;
        }
        let (id, project, at): (String, String, i64) = (r.get(0)?, r.get(3)?, r.get(7)?);
        if began.get(project.as_str()).is_none_or(|began| at < *began) {
            continue;
        }
        let (kind, state): (String, String) = (r.get(4)?, r.get(5)?);
        let (kind, action) = match (kind.as_str(), state.as_str()) {
            ("approval", "dismissed") => ("approval", "deny"),
            ("approval", _) => ("approval", "approve"),
            ("question", "resolved") => ("question", "answer"),
            (_, "resolved") if id.starts_with(FIX_ITEM) => ("fix", "deploy_fix"),
            _ => continue,
        };
        let by: Value = serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default();
        // One with a reason closed for it: a fix that the agent checks again was not deployed.
        let someone = matches!(
            by["actor"]["type"].as_str(),
            Some("user" | "cloud_user" | "agent")
        );
        if !someone || by["reason"].is_string() {
            continue;
        }
        out.push(Row {
            id,
            activity: r.get(1)?,
            session: r.get(2)?,
            project,
            kind,
            action,
            title: r.get(6)?,
            fix: serde_json::from_str(&r.get::<_, String>(9)?)
                .ok()
                .and_then(|subject| crate::attention::name_of(&subject)),
            at,
            by,
        });
    }
    Ok(out)
}

fn by(conn: &Connection, by: &Value) -> rusqlite::Result<By> {
    let id = by["actor"]["id"].as_str().unwrap_or_default();
    let place = match (by["origin"].as_str(), by["actor"]["type"].as_str()) {
        (_, Some("agent")) | (Some("agent"), _) => "agent",
        (Some("cloud"), _) => {
            // An answer that did not come through the chat says no browser.
            let label: Option<Option<String>> = conn
                .prepare_cached("SELECT label FROM chat_keys WHERE id = ?1")?
                .query_row([id], |r| r.get(0))
                .optional()?;
            return Ok(By {
                place: "cloud",
                key_id: label.is_some().then(|| id.to_owned()),
                label: label.flatten(),
                who: None,
            });
        }
        (Some("channel"), _) => {
            return Ok(By {
                place: "channel",
                label: Some(id.to_owned()),
                who: name_there(by["actor"]["person"].as_str()),
                ..By::default()
            });
        }
        _ => "console",
    };
    Ok(By {
        place,
        ..By::default()
    })
}

/// The last decisions, the newest first, each by its item. `answers` is `None` with the chat off.
pub(super) fn read(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    answers: Option<&State>,
) -> rusqlite::Result<Vec<(String, Decision)>> {
    let mut out = Vec::new();
    for row in rows(conn, projects)? {
        let what = match row.kind {
            // Its own name: one chat takes many fixes, and the work goes by the last one. An item of
            // before the name was kept has only its title.
            "fix" => names::clip(row.fix.as_ref().unwrap_or(&row.title)).map(names::Item::line),
            kind => names::item_of(
                conn,
                projects,
                &row.id,
                kind,
                &row.activity,
                answers.is_some(),
            )?,
        };
        let answer = answers
            .filter(|_| row.kind == "question")
            .and_then(|answers| answers.answer(&row.id));
        let decision = Decision {
            at: row.at,
            activity_id: row.activity,
            project: projects[&row.project].name.clone(),
            kind: row.kind,
            what,
            action: row.action,
            answer,
            by: by(conn, &row.by)?,
        };
        out.push((row.id, decision));
    }
    Ok(out)
}

/// Asks the harness what each question that is told was answered, once, and tells the browsers.
pub async fn run(ctx: Arc<Ctx>) {
    loop {
        ctx.federation.decided.look.notified().await;
        if let Err(error) = read_answers(&ctx).await {
            tracing::warn!(%error, "could not read which questions were answered");
        }
    }
}

async fn read_answers(ctx: &Ctx) -> Result<(), crate::store::StoreError> {
    let state = &ctx.federation.decided;
    let projects = shared(&ctx.store);
    let mut told = ctx.store.with_conn(|conn| rows(conn, &projects))?;
    told.retain(|row| row.kind == "question");
    state
        .answers()
        .retain(|id, _| told.iter().any(|row| row.id == *id));
    let mut news = false;
    for row in told {
        if state.answers().contains_key(&row.id) {
            continue;
        }
        // One it did not say is asked for again when something changes.
        let Ok(answer) = chat::settled_answer(ctx, &row.id, &row.session).await else {
            continue;
        };
        news |= answer.is_some();
        let answer = answer.map(|answer| asked::clean(&answer));
        state.answers().insert(row.id, answer);
    }
    if news {
        ctx.federation.names.renew();
        ctx.federation.kick();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use serde_json::json;

    fn projects(since_at: Option<i64>, since_seq: i64) -> BTreeMap<String, SharedProject> {
        let project = SharedProject {
            name: "app".into(),
            since_seq,
            since_at,
        };
        BTreeMap::from([("p".to_owned(), project)])
    }

    /// Two activities, one of a project that is not shared, and a browser of the person's.
    fn store() -> crate::store::Store {
        let store = crate::store::Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, project) in [("s1", "p"), ("s2", "q")] {
                    c.execute(
                        "INSERT INTO activities (id, kind, project_id, name, external_id) VALUES (?1, 'k', ?2, 'n', ?1)",
                        [id, project],
                    )?;
                }
                c.execute(
                    "INSERT INTO chat_keys (id, public_key, label, blocked_at) VALUES ('k1', 'x', 'Safari on iOS', 1)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        store
    }

    fn closed(c: &Connection, id: &str, kind: &str, state: &str, at: i64, by: Value) {
        let activity = if id.starts_with("away") { "s2" } else { "s1" };
        let subject =
            json!({ "type": "function_id", "value": "shell::fs::rm", "words": format!("Do {id}") });
        c.execute(
            "INSERT INTO attention (id, activity_id, kind, title, description, subject, actions, state, resolved_at, resolved_by)
             VALUES (?1, ?2, ?3, 'Fix ready · 2 files', 'Keep it?', ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                activity,
                kind,
                subject.to_string(),
                json!([{ "id": "answer", "input": { "options": ["Keep it", "Remove it"] } }]).to_string(),
                state,
                at,
                (!by.is_null()).then(|| by.to_string()),
            ],
        )
        .unwrap();
    }

    fn who(origin: &str, kind: &str, id: &str) -> Value {
        json!({ "origin": origin, "actor": { "type": kind, "id": id, "person": "@Bob" } })
    }

    #[test]
    fn a_decision_is_what_somebody_answered_with_where_it_came_from() {
        let store = store();
        let here = || who("local", "user", "local");
        let phone = || who("cloud", "cloud_user", "k1");
        let mut again = here();
        again["reason"] = json!("check_again");
        store
            .with_conn(|c| {
                let fix = |n: u32| format!("{FIX_ITEM}{n}");
                for (id, kind, state, at, by) in [
                    ("phone", "approval", "resolved", 90, phone()),
                    // A browser that is not on the person's list, or an answer with no browser.
                    (
                        "web",
                        "approval",
                        "resolved",
                        80,
                        who("cloud", "cloud_user", "web"),
                    ),
                    ("here", "approval", "dismissed", 70, here()),
                    (
                        "slack",
                        "question",
                        "resolved",
                        60,
                        who("channel", "user", "slack"),
                    ),
                    (&*fix(1), "action_required", "resolved", 50, phone()),
                    (
                        "other",
                        "approval",
                        "resolved",
                        40,
                        who("local", "agent", "a1"),
                    ),
                    // Nobody's: put aside, closed on its own, by a rule, or of what is not shared.
                    ("aside", "question", "dismissed", 95, here()),
                    ("alone", "approval", "resolved", 95, Value::Null),
                    (
                        "ended",
                        "approval",
                        "resolved",
                        95,
                        json!({ "type": "system" }),
                    ),
                    (
                        "system",
                        "approval",
                        "resolved",
                        95,
                        who("local", "system", "control-plane"),
                    ),
                    (
                        "rule",
                        "approval",
                        "resolved",
                        95,
                        who("local", "policy", "r1"),
                    ),
                    (&*fix(2), "action_required", "resolved", 95, again),
                    (&*fix(3), "action_required", "dismissed", 95, here()),
                    ("wait", "action_required", "resolved", 95, here()),
                    ("away", "approval", "resolved", 95, here()),
                    ("before", "approval", "resolved", 9, here()),
                ] {
                    closed(c, id, kind, state, at, by);
                }
                // Two fixes of one chat, which goes by the last one.
                c.execute("UPDATE activities SET name = 'Fix #12 · production' WHERE id = 's1'", [])?;
                let of = json!({ "environment": "e", "about": "d", "commit": "c", "name": "Fix #7 · production" });
                closed(c, &fix(4), "action_required", "resolved", 45, here());
                c.execute(
                    "UPDATE attention SET subject = ?1 WHERE id = ?2",
                    [json!({ "type": "fix", "value": of.to_string() }).to_string(), fix(4)],
                )?;
                Ok(())
            })
            .unwrap();
        let read = |answers: Option<&State>| {
            let told = store.with_conn(|c| read(c, &projects(Some(10), 0), answers));
            told.unwrap()
        };
        let state = State::default();
        let known = |answer: &str| {
            let answer = (!answer.is_empty()).then(|| answer.to_owned());
            state.answers().insert("slack".into(), answer);
        };
        known("Keep it");
        let told = read(Some(&state));
        assert_eq!(
            told.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            [
                "phone",
                "web",
                "here",
                "slack",
                "control-plane:fix:1",
                "control-plane:fix:4",
                "other"
            ],
            "the newest first"
        );
        let all: BTreeMap<_, _> = told.into_iter().collect();
        let phone = json!({ "place": "cloud", "key_id": "k1", "label": "Safari on iOS" });
        let line = |of: &str| json!({ "words": of, "undo": "unknown" });
        let of = |at: i64, kind: &str, action: &str, what: Value, by: Value| {
            json!({ "at": at, "activity_id": "s1", "project": "app", "kind": kind, "action": action,
                    "what": what, "by": by })
        };
        let question = json!({ "question": { "text": "Keep it?", "options": ["Keep it", "Remove it"], "multiple": false } });
        let mut answered = of(
            60,
            "question",
            "answer",
            question,
            json!({ "place": "channel", "label": "slack", "who": "@Bob" }),
        );
        answered["answer"] = json!("Keep it");
        assert_eq!(
            json!(all),
            json!({
                "phone": of(90, "approval", "approve", line("Do phone"), phone.clone()),
                "web": of(80, "approval", "approve", line("Do web"), json!({ "place": "cloud" })),
                "here": of(70, "approval", "deny", line("Do here"), json!({ "place": "console" })),
                "slack": answered,
                "control-plane:fix:1":
                    of(50, "fix", "deploy_fix", json!({ "words": "Fix ready · 2 files" }), phone),
                "control-plane:fix:4": of(
                    45,
                    "fix",
                    "deploy_fix",
                    json!({ "words": "Fix #7 · production" }),
                    json!({ "place": "console" }),
                ),
                "other": of(40, "approval", "approve", line("Do other"), json!({ "place": "agent" })),
            })
        );

        // With the chat off, that it was answered goes, and neither what was asked nor the answer.
        let quiet: BTreeMap<_, _> = read(None).into_iter().collect();
        for key in ["what", "answer"] {
            answered.as_object_mut().unwrap().remove(key);
        }
        assert_eq!(json!(quiet)["slack"], answered);
        assert_eq!(json!(quiet)["phone"], json!(all)["phone"]);
        // One with no words is not asked for again; one that is not known is.
        let asks = || {
            let looks = state.look.notified();
            tokio::pin!(looks);
            looks.enable()
        };
        known("");
        assert_eq!(json!(read(Some(&state))[3].1).get("answer"), None);
        assert!(!asks());
        state.answers().clear();
        assert_eq!(json!(read(Some(&state))[3].1).get("answer"), None);
        assert!(asks());
    }

    #[test]
    fn who_answered_in_a_channel_is_told_by_name_alone() {
        for (person, told) in [
            (Some("@Bob"), Some("@Bob")),
            (Some(" Ana\nLima "), Some("AnaLima")),
            (Some("ana@example.org"), None),
            (Some("+15550100"), None),
            (Some("@U0AB12CD"), None),
            (Some("T1:U0AB12CD"), None),
            (Some("  "), None),
            (None, None),
        ] {
            assert_eq!(name_there(person).as_deref(), told, "{person:?}");
        }
        let long = name_there(Some(&"é".repeat(200))).unwrap();
        assert_eq!(long.chars().count(), 120);
    }

    /// iii cloud's web opens the same decisions.
    #[test]
    fn a_decision_has_the_form_of_the_fixture() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/names-v1-details.json"))
                .unwrap();
        let store = store();
        let state = State::default();
        let mut wanted = fixture["joined"]["decided"].clone();
        let told = store.with_conn(|c| {
            c.execute(
                "UPDATE chat_keys SET id = ?1, label = 'Safari on iPhone'",
                [fixture["key_id"].as_str()],
            )?;
            for (id, one) in wanted.as_object_mut().unwrap() {
                let (kind, closed_as) = match one["action"].as_str().unwrap() {
                    "deny" => ("approval", "dismissed"),
                    "approve" => ("approval", "resolved"),
                    "answer" => ("question", "resolved"),
                    _ => ("action_required", "resolved"),
                };
                let by = match (
                    one["by"]["place"].as_str().unwrap(),
                    one["by"]["key_id"].as_str(),
                ) {
                    ("cloud", key) => who("cloud", "cloud_user", key.unwrap_or("web")),
                    // One of before the name was kept.
                    ("channel", _) => json!({ "origin": "channel",
                        "actor": { "type": "user", "id": one["by"]["label"] } }),
                    _ => who("local", "user", "local"),
                };
                closed(c, id, kind, closed_as, one["at"].as_i64().unwrap(), by);
                if let Some(answer) = one["answer"].as_str() {
                    state.answers().insert(id.clone(), Some(answer.to_owned()));
                }
                // What it asked is checked with the items (`attention::asked`).
                one.as_object_mut().unwrap().remove("what");
                one["activity_id"] = json!("s1");
                one["project"] = json!("app");
            }
            read(c, &projects(Some(0), 0), Some(&state))
        });
        let mut told = json!(told.unwrap().into_iter().collect::<BTreeMap<_, _>>());
        for (_, one) in told.as_object_mut().unwrap() {
            assert!(one.as_object_mut().unwrap().remove("what").is_some());
        }
        assert_eq!(told, wanted);
    }

    #[test]
    fn the_last_fifty_are_told_and_none_from_before_the_project_was_shared() {
        let store = store();
        store
            .with_conn(|c| {
                for at in 1..=70 {
                    let id = format!("i{at:02}");
                    closed(c, &id, "approval", "resolved", at, who("local", "user", "local"));
                }
                c.execute(
                    "INSERT INTO history (seq, activity_id, at, type) VALUES (1, 's1', 5, 'state'), (2, 's1', 65, 'state')",
                    [],
                )?;
                let count = |since_at, since_seq| -> rusqlite::Result<(usize, String)> {
                    let told = read(c, &projects(since_at, since_seq), None)?;
                    let last = told.last().map(|(id, _)| id.clone());
                    Ok((told.len(), last.unwrap_or_default()))
                };
                assert_eq!(count(Some(0), 0)?, (TOLD, "i21".into()));
                assert_eq!(count(Some(60), 0)?, (11, "i60".into()));
                // Shared by a version that kept only where its history was.
                assert_eq!(count(None, 1)?, (6, "i65".into()));
                assert_eq!(count(None, 2)?, (0, String::new()));
                Ok(())
            })
            .unwrap();
    }
}
