//! What the person's conversations did (company view §3.3, `results`): one row for each
//! action a conversation took through the control plane, said in words and with where it
//! shows. The sealed chat adds the rows to the agent's message that made the calls
//! ([`for_messages`]). A read is no action and has no row, but the items that wait for the
//! person are remembered by id when the conversation lists them, so the chat shows them to answer.

use std::collections::BTreeMap;

use iii_activity::{Authority, Origin, now_ms};
use iii_sdk::Error;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::ctx::Ctx;
use crate::federation::SharedProject;
use crate::store::Store;

/// The conversation `by` acts for: an agent session that counts as the person
/// ([`crate::authority::current_in`]). The person in the Console has none.
fn conversation(by: &Authority) -> Option<&str> {
    if by.origin != Origin::Local || by.actor.session_id.is_none() {
        return None;
    }
    by.actor.activity_id.as_deref()
}

/// What one action did: whether it happened, in words, where it shows and the
/// gateway's word for it (`status`, A17), when it says one.
struct Said {
    ok: bool,
    text: String,
    status: Option<String>,
}

impl Said {
    fn new(ok: bool, text: impl Into<String>) -> Self {
        Said {
            ok,
            text: text.into(),
            status: None,
        }
    }

    /// With the gateway's word for it, when its answer has one.
    fn with_status_of(self, answer: &Value) -> Self {
        Said {
            status: answer["status"].as_str().map(str::to_owned),
            ..self
        }
    }
}

fn record(ctx: &Ctx, by: &Authority, function: &str, said: Said, target: Value) {
    let Some(conversation) = conversation(by) else {
        return;
    };
    let target = (!target.is_null()).then(|| target.to_string());
    let _ = ctx.store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO chat_results (conversation, at, function_id, ok, text, target, status) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![conversation, now_ms(), format!("control-plane::{function}"), said.ok, said.text, target, said.status],
        )
    });
}

/// What an error says to the person.
fn said(error: &Error) -> String {
    match error {
        Error::Remote { message, .. } if !message.is_empty() => message.clone(),
        _ => "It did not answer.".into(),
    }
}

/// An activity's name and project, as the result names it and links to it.
fn activity(store: &Store, id: &str) -> (String, Value) {
    let found = store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COALESCE(NULLIF(name, ''), label), project_id FROM activities WHERE id = ?1",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()
        })
        .ok()
        .flatten();
    match found {
        Some((name, project)) => (
            name,
            json!({ "type": "activity", "id": id, "project": project }),
        ),
        None => (
            "an activity".into(),
            json!({ "type": "activity", "id": id }),
        ),
    }
}

/// "A", "A and B", "A, B and 3 more".
fn some_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, more @ ..] => format!("{one}, {two} and {} more", more.len()),
    }
}

/// `commands::execute`: stop, pause, resume, restart, close, start, message, delegate.
pub fn executed(ctx: &Ctx, by: &Authority, out: &Result<Value, Error>) {
    let command = match out {
        // Nothing was done, and the agent says the list now.
        Ok(held) if held["status"] == crate::show_first::SHOW_FIRST => return,
        Ok(command) => command,
        Err(error) => {
            return record(
                ctx,
                by,
                "commands::execute",
                Said::new(false, said(error)),
                Value::Null,
            );
        }
    };
    let verb = match command["action"].as_str().unwrap_or_default() {
        "stop" => "Stopped",
        "pause" => "Paused",
        "resume" => "Resumed",
        "restart" => "Restarted",
        "close" => "Closed",
        "start" => "Started",
        "message" => "Sent the message to",
        "delegate" => "Delegated",
        _ => "Did it to",
    };
    let results = command["results"].as_array().cloned().unwrap_or_default();
    // What a start or a delegation took on is still to begin; what was told to stop is on its way.
    let begins = matches!(command["action"].as_str(), Some("start" | "delegate"));
    let done: Vec<&Value> = results
        .iter()
        .filter(|r| r["status"] == "completed" || (!begins && r["status"] == "accepted"))
        .collect();
    let (gone, kept): (Vec<&Value>, Vec<&Value>) =
        done.iter().partition(|r| r["effect"] == "deleted");
    let first = kept
        .first()
        .or(gone.first())
        .copied()
        .or(results.first())
        .and_then(|r| r["activity_id"].as_str());
    let (name, target) = match first {
        Some(id) => activity(&ctx.store, id),
        None => ("it".into(), Value::Null),
    };
    let (ok, text) = match command["status"].as_str().unwrap_or_default() {
        "awaiting_approval" => (
            false,
            "A policy asks for approval first; it waits in Attention.".to_owned(),
        ),
        // Taken on to run (a start or a delegation through its provider).
        "accepted" if done.is_empty() => (true, format!("{verb} the work.")),
        _ if done.is_empty() => {
            let why = results
                .iter()
                .find_map(|r| r["message"].as_str().or(r["reason"].as_str()))
                .or(command["reason"].as_str())
                .unwrap_or("Nothing changed.");
            (false, why.to_owned())
        }
        _ if !gone.is_empty() => {
            let schedules = match gone.len() {
                1 => "1 schedule".to_owned(),
                n => format!("{n} schedules"),
            };
            let text = match (kept.len(), gone.len()) {
                (0, 1) => format!("Deleted {name}."),
                (0, _) => format!("Deleted {schedules}."),
                (1, _) => format!("{verb} {name} · deleted {schedules}."),
                (n, _) => format!("{verb} {n} · deleted {schedules}."),
            };
            (true, text)
        }
        _ if done.len() > 1 => (true, format!("{verb} {} activities.", done.len())),
        _ => (true, format!("{verb} {name}.")),
    };
    let left: Vec<String> = results
        .iter()
        .filter(|r| !matches!(r["status"].as_str(), Some("completed" | "accepted")))
        .map(|r| activity(&ctx.store, r["activity_id"].as_str().unwrap_or_default()).0)
        .collect();
    let text = if ok && !left.is_empty() {
        format!("{text} {} could not be changed.", some_of(&left))
    } else {
        text
    };
    record(
        ctx,
        by,
        "commands::execute",
        Said::new(ok, text).with_status_of(command),
        target,
    );
}

/// `attention::respond`.
pub fn responded(
    ctx: &Ctx,
    by: &Authority,
    item_id: &str,
    action_id: &str,
    out: &Result<Value, Error>,
) {
    let (name, target) = of_item(&ctx.store, item_id);
    record(
        ctx,
        by,
        "attention::respond",
        response_said(&name, action_id, out),
        target,
    );
}

/// Who asked with an item, and where that is. A fix is told by its own name: its chat goes by the last
/// one, and the one answered may be an earlier one.
fn of_item(store: &Store, item_id: &str) -> (String, Value) {
    let (activity_id, subject) = store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT activity_id, subject FROM attention WHERE id = ?1",
                [item_id],
                |r| {
                    let subject: Option<String> = r.get(1)?;
                    Ok((r.get::<_, Option<String>>(0)?, subject))
                },
            )
            .optional()
        })
        .ok()
        .flatten()
        .unwrap_or_default();
    let (name, target) = match activity_id.as_deref() {
        Some(id) => activity(store, id),
        None => ("an activity".into(), json!({ "type": "machine" })),
    };
    let fix = subject
        .and_then(|subject| serde_json::from_str(&subject).ok())
        .and_then(|subject| crate::attention::name_of(&subject));
    (fix.unwrap_or(name), target)
}

/// What a response did, in words, with the gateway's word for it. A preview
/// only says what an action would do: nothing changed yet and nothing failed,
/// which its `status` says (D-28).
fn response_said(name: &str, action_id: &str, out: &Result<Value, Error>) -> Said {
    match out {
        Ok(answer) if answer["status"] == "preview" => {
            let what = match action_id {
                "stop" => format!("stopping {name}"),
                "pause" => format!("pausing {name}"),
                "restart" => format!("restarting {name}"),
                "pause_background" => "pausing the background work".to_owned(),
                other => format!("{other} on {name}"),
            };
            Said::new(false, format!("Previewed {what}. Nothing changed yet."))
                .with_status_of(answer)
        }
        Ok(answer) if answer["status"] == "completed" => {
            let verb = match action_id {
                "approve" => "Approved",
                "deny" => "Denied",
                "dismiss" => "Dismissed",
                _ => "Answered",
            };
            Said::new(true, format!("{verb} what {name} asked.")).with_status_of(answer)
        }
        Ok(answer) => Said::new(
            false,
            answer["message"]
                .as_str()
                .or(answer["reason"].as_str())
                .unwrap_or("Nothing changed."),
        )
        .with_status_of(answer),
        Err(error) => Said::new(false, said(error)),
    }
}

/// `work::start`: the activity it started, or the ticket's delegation.
pub fn started(
    ctx: &Ctx,
    by: &Authority,
    scheduled: bool,
    activity_id: Option<&str>,
    out: Result<(), &Error>,
) {
    let verb = if scheduled { "Scheduled" } else { "Started" };
    match (out, activity_id) {
        (Ok(()), Some(id)) => {
            let (name, target) = activity(&ctx.store, id);
            let name = if name == "an activity" {
                "the work".to_owned()
            } else {
                name
            };
            record(
                ctx,
                by,
                "work::start",
                Said::new(true, format!("{verb} {name}.")),
                target,
            );
        }
        (Ok(()), None) => record(
            ctx,
            by,
            "work::start",
            Said::new(true, format!("{verb} the work.")),
            json!({ "type": "machine" }),
        ),
        (Err(error), _) => record(
            ctx,
            by,
            "work::start",
            Said::new(false, said(error)),
            Value::Null,
        ),
    }
}

/// `federation::set`.
pub fn shared(ctx: &Ctx, by: &Authority, out: Result<(), &Error>) {
    let (ok, text) = match out {
        Ok(()) => (
            true,
            "Changed what this machine shares with iii cloud.".to_owned(),
        ),
        Err(error) => (false, said(error)),
    };
    record(
        ctx,
        by,
        "federation::set",
        Said::new(ok, text),
        json!({ "type": "machine" }),
    );
}

/// The name of a channel, or its id when it is not one of ours.
pub fn channel_name(channel: &str) -> &str {
    match channel {
        "slack" => "Slack",
        "telegram" => "Telegram",
        "whatsapp" => "WhatsApp",
        "email" => "E-mail",
        other => other,
    }
}

/// `channels::set`.
pub fn channel_set(
    ctx: &Ctx,
    by: &Authority,
    channel: &str,
    enabled: Option<bool>,
    out: Result<(), &Error>,
) {
    let name = channel_name(channel);
    let (ok, text) = match (out, enabled) {
        (Ok(()), Some(true)) => (true, format!("Turned {name} on.")),
        (Ok(()), Some(false)) => (true, format!("Turned {name} off.")),
        (Ok(()), None) => (true, format!("Changed what {name} receives.")),
        (Err(error), _) => (false, said(error)),
    };
    record(
        ctx,
        by,
        "channels::set",
        Said::new(ok, text),
        json!({ "type": "machine" }),
    );
}

const LIST_FN: &str = "control-plane::attention::list";
/// The kinds of item iii cloud's chat answers.
pub const ANSWERED: [&str; 3] = ["approval", "question", "message"];
/// The most items a message carries; the rest is a number.
const ITEMS_MAX: usize = 10;

/// `attention::list`: which items the conversation was told of. Only ids and
/// kinds are kept; the chat reads each one as it stands.
pub fn listed(ctx: &Ctx, by: &Authority, items: &[Value]) {
    let Some(conversation) = conversation(by) else {
        return;
    };
    let at = now_ms();
    let _ = ctx.store.with_conn(|conn| {
        let all = conn.unchecked_transaction()?;
        for item in items {
            let kind = item["kind"].as_str().unwrap_or_default();
            if let Some(id) = item["id"].as_str().filter(|_| ANSWERED.contains(&kind)) {
                all.execute(
                    "INSERT INTO chat_listed (conversation, at, item_id, kind) VALUES (?1, ?2, ?3, ?4)",
                    params![conversation, at, id, kind],
                )?;
            }
        }
        all.commit()
    });
}

/// Whether an item `t` of an activity `a` is of a conversation iii cloud
/// opened about the whole machine, in SQL.
pub const MACHINE_WIDE: &str =
    "EXISTS (SELECT 1 FROM chat_scopes s WHERE s.activity_id = COALESCE(a.root_id, a.id)
    AND s.created_by = 'cloud' AND s.scope = 'shared')";

/// Whether iii cloud reads an item: of a shared project, or, without a
/// project, of a conversation it opened ([`MACHINE_WIDE`]).
pub fn in_shared(
    shared: &BTreeMap<String, SharedProject>,
    project: Option<&str>,
    machine_wide: bool,
) -> bool {
    project.map_or(machine_wide, |p| shared.contains_key(p))
}

/// The items of the last list a conversation asked for in `start..end`, those
/// iii cloud reads: `(item_id, kind)`.
fn last_listed(store: &Store, conversation: &str, start: i64, end: i64) -> Vec<(String, String)> {
    let rows = store.with_conn(|conn| {
        let mut statement = conn.prepare(&format!(
            "SELECT l.item_id, l.kind, a.project_id, {MACHINE_WIDE}
             FROM chat_listed l JOIN attention t ON t.id = l.item_id
             LEFT JOIN activities a ON a.id = t.activity_id
             WHERE l.conversation = ?1 AND l.at = (SELECT MAX(at) FROM chat_listed
                 WHERE conversation = ?1 AND at >= ?2 AND at < ?3)
             ORDER BY l.rowid"
        ))?;
        statement
            .query_map(params![conversation, start, end], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
    });
    let rows = rows.unwrap_or_default();
    if rows.is_empty() {
        return Vec::new();
    }
    let shared = crate::federation::shared(store);
    rows.into_iter()
        .filter(|(_, _, project, wide)| in_shared(&shared, project.as_deref(), *wide))
        .map(|(id, kind, ..)| (id, kind))
        .collect()
}

/// Adds to the agent's messages of a conversation's transcript what their calls did:
/// `results`, and `items` (with `items_more`), what waits for the person as the message's
/// last list had it. It belongs to the message that called it, the last one at or before
/// it and before the next message. `until` is when the message after these was
/// said, for a page the conversation goes on from.
pub fn for_messages(store: &Store, conversation: &str, messages: &mut [Value], until: Option<i64>) {
    let ends: Vec<i64> = messages
        .iter()
        .skip(1)
        .map(|m| m["at"].as_i64().unwrap_or(i64::MAX))
        .chain([until.unwrap_or(i64::MAX)])
        .collect();
    for (message, end) in messages.iter_mut().zip(ends) {
        let calls: Vec<String> = message["calls"]
            .as_array()
            .map(|c| {
                c.iter()
                    .filter_map(|c| c.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if message["role"] != "agent" || calls.is_empty() {
            continue;
        }
        // A call through another function (`agent_call`, `fp::batch`) may
        // have reached the control plane: what it did in this message's time
        // is this message's.
        let through = calls.iter().any(|c| !c.starts_with("control-plane::"));
        let start = message["at"].as_i64().unwrap_or(0);
        let rows = store
            .with_conn(|conn| {
                let mut statement = conn.prepare(
                    "SELECT function_id, ok, text, target, status FROM chat_results
                     WHERE conversation = ?1 AND at >= ?2 AND at < ?3 ORDER BY at, rowid",
                )?;
                let rows = statement
                    .query_map(params![conversation, start, end], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, bool>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, Option<String>>(4)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .unwrap_or_default();
        let results: Vec<Value> = rows
            .into_iter()
            .filter(|(function_id, ..)| through || calls.contains(function_id))
            .map(|(function_id, ok, text, target, status)| {
                let target = target
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .unwrap_or(Value::Null);
                json!({
                    "function_id": function_id, "ok": ok, "text": text, "target": target,
                    "status": status,
                })
            })
            .collect();
        if !results.is_empty() {
            message["results"] = Value::Array(results);
        }
        if through || calls.iter().any(|c| c == LIST_FN) {
            let listed = last_listed(store, conversation, start, end);
            if !listed.is_empty() {
                message["items"] = listed
                    .iter()
                    .take(ITEMS_MAX)
                    .map(|(id, kind)| json!({ "item_id": id, "kind": kind }))
                    .collect();
            }
            if listed.len() > ITEMS_MAX {
                message["items_more"] = json!(listed.len() - ITEMS_MAX);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn keys(value: &Value) -> BTreeSet<String> {
        value.as_object().unwrap().keys().cloned().collect()
    }

    /// The shape iii cloud's chat reads (`ChatResult`), as the shared fixture has it.
    #[test]
    fn what_could_not_be_changed_is_named() {
        let names = |n: usize| -> Vec<String> { (1..=n).map(|i| format!("w{i}")).collect() };
        let said: Vec<String> = (0..=4).map(|n| some_of(&names(n))).collect();
        assert_eq!(
            said,
            [
                "",
                "w1",
                "w1 and w2",
                "w1, w2 and 1 more",
                "w1, w2 and 2 more"
            ]
        );
    }

    /// One chat takes many fixes and goes by the last one: what was answered is told by its own.
    #[test]
    fn a_fix_that_was_answered_is_told_by_its_own_name() {
        let store = Store::open_in_memory().unwrap();
        let of = json!({ "environment": "e", "about": "d", "commit": "c", "name": "Fix #7 · production" });
        store
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO activities (id, kind, name) VALUES ('s1', 'k', 'Fix #12 · production')",
                    [],
                )?;
                for (id, subject) in [
                    ("fix", json!({ "type": "fix", "value": of.to_string() })),
                    ("other", json!({ "type": "function_id", "value": "shell::exec" })),
                ] {
                    conn.execute(
                        "INSERT INTO attention (id, activity_id, kind, subject, state) VALUES (?1, 's1', 'action_required', ?2, 'open')",
                        [id, &subject.to_string()],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let name = |item: &str| of_item(&store, item).0;
        assert_eq!(name("fix"), "Fix #7 · production");
        assert_eq!(name("other"), "Fix #12 · production");
        assert_eq!(name("nothing"), "an activity");
    }

    #[test]
    fn a_result_has_the_keys_of_the_shared_fixture() {
        let fixture: Value =
            serde_json::from_str(include_str!("../tests/fixtures/chat-v1.json")).unwrap();
        let frame: Value =
            serde_json::from_str(fixture["frame"]["plaintext"].as_str().unwrap()).unwrap();
        let theirs = frame["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|m| m["results"].as_array().and_then(|r| r.first()).cloned())
            .expect("the fixture carries a result");
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO chat_results (conversation, at, function_id, ok, text, target, status) VALUES ('c', 10, 'control-plane::commands::execute', 1, 'Stopped it.', ?1, 'completed')",
                    [json!({ "type": "activity", "id": "a1", "project": "p1" }).to_string()],
                )
            })
            .unwrap();
        let mut messages = vec![json!({
            "id": "m1", "role": "agent", "text": "Stopped it.", "at": 5,
            "calls": ["control-plane::commands::execute"],
        })];
        for_messages(&store, "c", &mut messages, None);
        let ours = &messages[0]["results"][0];
        assert_eq!(keys(ours), keys(&theirs));
        assert_eq!(keys(&ours["target"]), keys(&theirs["target"]));
        assert_eq!(ours["target"]["type"], theirs["target"]["type"]);
        // The fixture's statuses are words the gateway says (D-28).
        let statuses: BTreeSet<&str> = frame["messages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|m| m["results"].as_array().into_iter().flatten())
            .filter_map(|r| r["status"].as_str())
            .collect();
        assert_eq!(statuses, BTreeSet::from(["completed", "preview"]));
    }

    /// D-80: a page read back from the end does not get what was done after it.
    #[test]
    fn the_last_message_of_an_older_page_has_only_what_it_did() {
        let store = Store::open_in_memory().unwrap();
        for (at, text) in [(12, "Stopped A."), (30, "Stopped B.")] {
            store
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO chat_results (conversation, at, function_id, ok, text) VALUES ('c', ?1, 'control-plane::commands::execute', 1, ?2)",
                        params![at, text],
                    )
                })
                .unwrap();
        }
        let done = |until: Option<i64>| -> Vec<Value> {
            let mut page = [json!({ "id": "m1", "role": "agent", "text": "", "at": 10,
                "calls": ["control-plane::commands::execute"] })];
            for_messages(&store, "c", &mut page, until);
            let results = page[0]["results"].as_array().unwrap().iter();
            results.map(|r| r["text"].clone()).collect()
        };
        assert_eq!(done(Some(20)), ["Stopped A."]);
        assert_eq!(done(None), ["Stopped A.", "Stopped B."]);
    }

    #[test]
    fn an_action_goes_to_the_message_that_called_it_and_never_to_another() {
        let store = Store::open_in_memory().unwrap();
        let add = |at: i64, function: &str, text: &str| {
            store
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO chat_results (conversation, at, function_id, ok, text) VALUES ('c', ?1, ?2, 1, ?3)",
                        params![at, function, text],
                    )
                })
                .unwrap();
        };
        add(12, "control-plane::commands::execute", "Stopped A.");
        add(
            13,
            "control-plane::attention::respond",
            "Approved what B asked.",
        );
        add(25, "control-plane::commands::execute", "Paused C.");
        // Another conversation's action never shows here.
        store
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO chat_results (conversation, at, function_id, ok, text) VALUES ('other', 12, 'control-plane::commands::execute', 1, 'Elsewhere.')",
                    [],
                )
            })
            .unwrap();
        let mut messages = vec![
            json!({ "id": "m1", "role": "agent", "text": "", "at": 10, "calls": ["control-plane::commands::execute"] }),
            json!({ "id": "m2", "role": "person", "text": "and pause C", "at": 20 }),
            json!({ "id": "m3", "role": "agent", "text": "", "at": 22, "calls": ["control-plane::commands::execute", "control-plane::attention::respond"] }),
            json!({ "id": "m4", "role": "agent", "text": "Only read.", "at": 30, "calls": ["control-plane::activities::list"] }),
        ];
        for_messages(&store, "c", &mut messages, None);
        let texts = |m: &Value| -> Vec<String> {
            m["results"]
                .as_array()
                .map(|r| {
                    r.iter()
                        .map(|r| r["text"].as_str().unwrap().to_owned())
                        .collect()
                })
                .unwrap_or_default()
        };
        // m1 called only execute: the answer at 13 is not its.
        assert_eq!(texts(&messages[0]), ["Stopped A."]);
        assert!(messages[1].get("results").is_none());
        assert_eq!(texts(&messages[2]), ["Paused C."]);
        assert!(messages[3].get("results").is_none(), "a read has no result");
    }

    #[test]
    fn an_action_reached_through_another_function_goes_to_the_message_that_called_it() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO chat_results (conversation, at, function_id, ok, text) VALUES
                       ('c', 12, 'control-plane::attention::respond', 1, 'Answered what B asked.'),
                       ('c', 22, 'control-plane::commands::execute', 1, 'Stopped C.')",
                    [],
                )
            })
            .unwrap();
        let mut messages = vec![
            // A transcript from before the harness named the target, and a batch.
            json!({ "id": "m1", "role": "agent", "text": "", "at": 10, "calls": ["agent_call"] }),
            json!({ "id": "m2", "role": "agent", "text": "", "at": 20, "calls": ["fp::batch"] }),
            json!({ "id": "m3", "role": "agent", "text": "Done.", "at": 30 }),
        ];
        for_messages(&store, "c", &mut messages, None);
        assert_eq!(messages[0]["results"][0]["text"], "Answered what B asked.");
        assert_eq!(messages[0]["results"].as_array().unwrap().len(), 1);
        assert_eq!(messages[1]["results"][0]["text"], "Stopped C.");
        assert!(messages[2].get("results").is_none());
    }

    fn told(said: Said) -> (bool, String, Option<String>) {
        (said.ok, said.text, said.status)
    }

    /// D-28: a stop through `attention::respond` first answers with a preview,
    /// and a command a policy holds waits for approval: neither changed
    /// anything yet, and the result says so in `status`, which iii cloud's
    /// chat draws as a neutral card, not "Nothing changed." in red.
    #[test]
    fn a_preview_or_a_held_command_says_its_status_and_is_no_failure() {
        let preview =
            Ok(json!({ "status": "preview", "preview": { "counts": { "will_apply": 1 } } }));
        assert_eq!(
            told(response_said("Job (sh)", "stop", &preview)),
            (
                false,
                "Previewed stopping Job (sh). Nothing changed yet.".to_owned(),
                Some("preview".to_owned())
            )
        );
        let answered = Ok(json!({ "status": "completed" }));
        assert_eq!(
            told(response_said("B", "approve", &answered)),
            (
                true,
                "Approved what B asked.".to_owned(),
                Some("completed".to_owned())
            )
        );
        let refused = Ok(json!({ "status": "refused", "message": "It is no longer open." }));
        assert_eq!(
            told(response_said("B", "answer", &refused)).2.as_deref(),
            Some("refused")
        );
        let lost = Err(Error::Remote {
            code: "x".into(),
            message: "It did not answer.".into(),
            stacktrace: None,
        });
        assert_eq!(told(response_said("B", "answer", &lost)).2, None);

        // What the chat shows for each, read back from the store.
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|conn| {
                conn.execute_batch(
                    "INSERT INTO chat_results (conversation, at, function_id, ok, text, target, status) VALUES
                       ('c', 10, 'control-plane::attention::respond', 0, 'Previewed stopping B. Nothing changed yet.', NULL, 'preview'),
                       ('c', 11, 'control-plane::commands::execute', 0, 'A policy asks for approval first; it waits in Attention.', NULL, 'awaiting_approval'),
                       ('c', 12, 'control-plane::federation::set', 1, 'Changed what this machine shares with iii cloud.', NULL, NULL)",
                )
            })
            .unwrap();
        let mut messages = vec![json!({
            "id": "m1", "role": "agent", "text": "…", "at": 5,
            "calls": ["control-plane::attention::respond", "control-plane::commands::execute", "control-plane::federation::set"],
        })];
        for_messages(&store, "c", &mut messages, None);
        let statuses: Vec<&Value> = messages[0]["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["status"])
            .collect();
        assert_eq!(
            statuses,
            [&json!("preview"), &json!("awaiting_approval"), &Value::Null]
        );
    }

    /// 5.7.2: the items a message listed go with it, of shared projects only, ten at most.
    #[test]
    fn what_a_message_listed_goes_with_it_when_iii_cloud_may_read_it() {
        let store = Store::open_in_memory().unwrap();
        store
            .set_setting(
                "shared_projects",
                &json!({ "p1": { "name": "App", "since_seq": 0 } }).to_string(),
            )
            .unwrap();
        store
            .with_conn(|conn| {
                conn.execute_batch(
                    "INSERT INTO activities (id, kind, project_id, root_id) VALUES
                       ('mine', 'agent.session', 'p1', NULL), ('kept', 'agent.session', 'p2', NULL),
                       ('wide', 'agent.session', NULL, NULL), ('loose', 'agent.session', NULL, NULL);
                     INSERT INTO chat_scopes (activity_id, scope, created_by, created_at) VALUES ('wide', 'shared', 'cloud', 1);
                     INSERT INTO attention (id, activity_id, kind, state) VALUES
                       ('i-mine', 'mine', 'question', 'open'), ('i-kept', 'kept', 'approval', 'open'),
                       ('i-wide', 'wide', 'approval', 'open'), ('i-loose', 'loose', 'message', 'open');
                     INSERT INTO chat_listed (conversation, at, item_id, kind) VALUES
                       ('c', 11, 'i-wide', 'approval'),
                       ('c', 12, 'i-kept', 'approval'), ('c', 12, 'i-mine', 'question'),
                       ('c', 12, 'i-loose', 'message'), ('c', 12, 'i-wide', 'approval'), ('c', 12, 'i-gone', 'question'),
                       ('other', 13, 'i-mine', 'question');",
                )?;
                for i in 0..11 {
                    conn.execute(
                        "INSERT INTO attention (id, activity_id, kind, state) VALUES (?1, 'mine', 'question', 'open')",
                        [format!("q{i}")],
                    )?;
                    conn.execute(
                        "INSERT INTO chat_listed (conversation, at, item_id, kind) VALUES ('c', 31, ?1, 'question')",
                        [format!("q{i}")],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let agent = |id: &str, at: i64, call: &str| json!({ "id": id, "role": "agent", "text": "", "at": at, "calls": [call] });
        let mut messages = vec![
            agent("m1", 10, "control-plane::attention::list"),
            agent("m2", 20, "control-plane::attention::list"),
            agent("m3", 30, "agent_call"),
        ];
        for_messages(&store, "c", &mut messages, None);
        assert_eq!(
            messages[0]["items"],
            json!([{ "item_id": "i-mine", "kind": "question" }, { "item_id": "i-wide", "kind": "approval" }]),
            "the last list of the message"
        );
        assert_eq!(messages[0].get("items_more"), None);
        assert_eq!(messages[1].get("items"), None, "it listed nothing");
        assert_eq!(messages[2]["items"].as_array().unwrap().len(), 10);
        assert_eq!(messages[2]["items_more"], 1);

        // Another function of the control plane in that time is not a list.
        let mut messages = vec![agent("m1", 10, "control-plane::activities::list")];
        for_messages(&store, "c", &mut messages, None);
        assert_eq!(messages[0].get("items"), None);
    }

    #[test]
    fn only_a_conversation_of_the_person_records() {
        let person = Authority {
            origin: Origin::Local,
            actor: iii_activity::Actor::user(),
            via: None,
        };
        assert_eq!(conversation(&person), None);
        let mut chat = person.clone();
        chat.actor.session_id = Some("s1".into());
        chat.actor.activity_id = Some("a1".into());
        assert_eq!(conversation(&chat), Some("a1"));
        let mut agent = chat.clone();
        agent.origin = Origin::Agent;
        assert_eq!(conversation(&agent), None);
    }
}
