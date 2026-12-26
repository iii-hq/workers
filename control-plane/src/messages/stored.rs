//! What was kept before the workers and this one wrote it as they do now, put
//! right as the control plane starts: Slack's own markup for who and where
//! (`<@U0ADA>`, D-52), and an answer of the agent kept as the person's (D-56).
//! On what is already right it changes nothing.

use std::collections::BTreeMap;

use rusqlite::{Connection, params};
use serde_json::Value;

use super::thread::item_prefix;
use super::{ITEM_KIND, first_line};
use crate::store::rows::next_rev;

pub fn put_right(conn: &Connection) -> rusqlite::Result<()> {
    names_of_slack(conn)?;
    answers_of_the_agent(conn)
}

/// Who an id of Slack is, and which channel, as far as the kept conversations say.
struct Names {
    people: BTreeMap<String, String>,
    channels: BTreeMap<String, String>,
}

/// The ids `text` mentions: `<@U0ADA>`, `<@U0ADA|ada>`.
fn mentioned(text: &str) -> Vec<&str> {
    let mut ids: Vec<&str> = text
        .split("<@")
        .skip(1)
        .filter_map(|rest| rest.split_once('>'))
        .map(|(inner, _)| inner.split('|').next().unwrap_or(inner))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl Names {
    fn read(conn: &Connection) -> rusqlite::Result<Self> {
        let (mut people, mut channels) = (BTreeMap::new(), BTreeMap::new());
        let mut statement = conn.prepare(
            "SELECT DISTINCT m.from_id, m.from_label, m.role FROM messages m
             JOIN message_threads t ON t.id = m.thread_id
             WHERE t.channel = 'slack' AND m.from_id != '' AND m.role IN ('contact', 'person')
             ORDER BY m.role",
        )?;
        for row in statement.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, label, role) = row?;
            let name = if role == "person" { "you" } else { &label };
            people.insert(id, name.trim_start_matches('@').to_owned());
        }
        // A conversation that arrived by a mention mentions the person: when
        // only one is mentioned, it is them.
        let mut statement = conn.prepare(
            "SELECT text FROM messages m JOIN message_threads t ON t.id = m.thread_id
             WHERE t.channel = 'slack' AND t.why = 'mention' AND m.role = 'contact'
               AND m.text LIKE '%<@%'
               AND m.seq = (SELECT MIN(seq) FROM messages f WHERE f.thread_id = m.thread_id
                              AND f.role = 'contact' AND f.text LIKE '%<@%')",
        )?;
        for text in statement.query_map([], |r| r.get::<_, String>(0))? {
            if let [only] = mentioned(&text?)[..] {
                people.entry(only.to_owned()).or_insert("you".into());
            }
        }
        // `team:channel[:thread_ts]`, and "#geral".
        let mut statement = conn.prepare(
            "SELECT DISTINCT thread_ref, json_extract(place, '$.label') FROM message_threads
             WHERE channel = 'slack' AND json_valid(place) AND json_extract(place, '$.label') LIKE '#%'",
        )?;
        for row in
            statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (thread_ref, label) = row?;
            if let Some(id) = thread_ref.split(':').nth(1) {
                channels.insert(id.to_owned(), label.trim_start_matches('#').to_owned());
            }
        }
        Ok(Self { people, channels })
    }

    /// `text` as the Slack worker writes it now: "@you", "@Bob", "#geral".
    /// Other markup stays as Slack wrote it.
    fn plain(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find('<') {
            let Some(end) = rest[start..].find('>').map(|end| start + end) else {
                break;
            };
            out.push_str(&rest[..start]);
            let inner = &rest[start + 1..end];
            let (target, label) = inner.split_once('|').unwrap_or((inner, ""));
            if let Some(id) = target.strip_prefix('@') {
                let known = self.people.get(id).map(String::as_str);
                let label = Some(label.trim_start_matches('@')).filter(|l| !l.is_empty());
                out.push('@');
                out.push_str(known.or(label).unwrap_or("someone"));
            } else if let Some(id) = target.strip_prefix('#') {
                let label = Some(label.trim_start_matches('#')).filter(|l| !l.is_empty());
                let known = self.channels.get(id).map(String::as_str);
                out.push('#');
                out.push_str(label.or(known).unwrap_or("channel"));
            } else {
                out.push_str(&rest[start..=end]);
            }
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        out
    }

    /// The texts inside a stored JSON, as [`Names::plain`].
    fn plain_in(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.plain(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.plain_in(item)),
            Value::Object(map) => map.values_mut().for_each(|item| self.plain_in(item)),
            _ => {}
        }
    }
}

/// The condition for a column that still has Slack's markup.
fn raw(column: &str) -> String {
    format!("({column} LIKE '%<@%' OR {column} LIKE '%<#%')")
}

fn names_of_slack(conn: &Connection) -> rusqlite::Result<()> {
    let slack = "thread_id IN (SELECT id FROM message_threads WHERE channel = 'slack')";
    let messages: Vec<(String, i64, String)> = conn
        .prepare(&format!(
            "SELECT thread_id, seq, text FROM messages WHERE {slack} AND {}",
            raw("text")
        ))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let threads: Vec<(String, Option<String>, Option<String>)> = conn
        .prepare(&format!(
            "SELECT id, brief, draft FROM message_threads WHERE channel = 'slack' AND ({} OR {})",
            raw("brief"),
            raw("draft")
        ))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    if messages.is_empty() && threads.is_empty() {
        return Ok(());
    }
    let names = Names::read(conn)?;
    for (thread, seq, text) in &messages {
        let text = names.plain(text);
        conn.execute(
            "UPDATE messages SET text = ?3 WHERE thread_id = ?1 AND seq = ?2",
            params![thread, seq, text],
        )?;
        // The item a message raised shows its first line.
        let rev = next_rev(conn)?;
        conn.execute(
            "UPDATE attention SET description = ?2, cp_rev = ?3 WHERE id = ?1",
            params![
                format!("{}{seq}", item_prefix(thread)),
                first_line(&text),
                rev
            ],
        )?;
    }
    for (id, brief, draft) in threads {
        let brief = brief.map(|brief| match serde_json::from_str::<Value>(&brief) {
            Ok(mut value) => {
                names.plain_in(&mut value);
                value.to_string()
            }
            Err(_) => brief,
        });
        conn.execute(
            "UPDATE message_threads SET brief = ?2, draft = ?3 WHERE id = ?1",
            params![id, brief, draft.map(|draft| names.plain(&draft))],
        )?;
    }
    Ok(())
}

/// The item of a message closes with the first answer after it; one the agent
/// wrote was kept as the answer of the person who asked for it.
fn answers_of_the_agent(conn: &Connection) -> rusqlite::Result<()> {
    let wrong: Vec<String> = conn
        .prepare(
            "SELECT t.id FROM attention t
             WHERE t.kind = ?1 AND t.source = 'control-plane' AND t.state = 'resolved'
               AND json_valid(t.resolved_by)
               AND json_extract(t.resolved_by, '$.actor.type') IN ('user', 'cloud_user')
               AND json_extract(t.resolved_by, '$.origin') != 'channel'
               AND 'agent' = (SELECT m.role FROM messages m
                              WHERE m.thread_id = t.activity_id AND m.role != 'contact'
                                AND m.seq > CAST(substr(t.id, length(t.activity_id) + ?2) AS INTEGER)
                              ORDER BY m.seq LIMIT 1)",
        )?
        .query_map(params![ITEM_KIND, item_prefix("").len() as i64 + 1], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in wrong {
        let rev = next_rev(conn)?;
        conn.execute(
            "UPDATE attention SET resolved_by = json_set(resolved_by, '$.actor.type', 'agent'), cp_rev = ?2
             WHERE id = ?1",
            params![id, rev],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn kept() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store
            .with_conn(|c| {
                c.execute_batch(
                    r##"INSERT INTO message_threads (id, channel, channel_label, thread_ref, why, place, sender_label, brief, draft, opened_at, last_at)
                    VALUES ('a:b:carla', 'slack', 'Slack', 'T1:C9:1.1', 'mention', '{"kind":"channel","label":"#geral"}', 'Carla',
                            '{"wants":"<@U0ADA> looks at it","facts":[{"text":"<@U1BOB> asked"}]}', 'Hi <@U2CAR>', 1, 1),
                           ('a:b:bob', 'slack', 'Slack', 'T1:D1', 'dm', '{"kind":"dm"}', 'Bob', NULL, NULL, 1, 1),
                           ('a:b:tg', 'telegram', 'Telegram', '300', 'bot', '{"kind":"dm"}', 'Bob', NULL, NULL, 1, 1);
                    INSERT INTO messages (thread_id, seq, from_id, from_label, role, text, at) VALUES
                      ('a:b:carla', 1, 'U2CAR', 'Carla', 'contact', '<@U0ADA> o KAN-52 está em <#C9>? <https://x.test|link>', 1),
                      ('a:b:carla', 2, '', '', 'agent', 'Yes.', 2),
                      ('a:b:carla', 3, 'U2CAR', 'Carla', 'contact', 'ask <@U1BOB>, <@U7DAN|dan> or <@U8EVE>', 3),
                      ('a:b:carla', 4, '', '', 'person', 'Will do.', 4),
                      ('a:b:bob', 1, 'U1BOB', '@Bob', 'contact', 'a < b and b > a', 1),
                      ('a:b:tg', 1, '300', 'Bob', 'contact', 'the tag <@U0ADA>', 1);
                    INSERT INTO attention (id, activity_id, source, kind, title, description, state, resolved_by, created_at) VALUES
                      ('control-plane:message:a:b:carla:1', 'a:b:carla', 'control-plane', 'message', 'Carla · Slack #geral', '<@U0ADA> o KAN-52',
                       'resolved', '{"origin":"local","actor":{"type":"user","id":"local"}}', 1),
                      ('control-plane:message:a:b:carla:3', 'a:b:carla', 'control-plane', 'message', 'Carla · Slack #geral', 'x',
                       'resolved', '{"origin":"local","actor":{"type":"user","id":"local"}}', 3);"##,
                )
            })
            .unwrap();
        (dir, store)
    }

    fn texts(store: &Store, sql: &str) -> Vec<String> {
        store
            .with_conn(|c| c.prepare(sql)?.query_map([], |r| r.get(0))?.collect())
            .unwrap()
    }

    #[test]
    fn a_kept_slack_message_reads_like_a_new_one() {
        let (_dir, store) = kept();
        // Twice: a start changes nothing on what is already right.
        for _ in 0..2 {
            store.with_tx(put_right).unwrap();
            assert_eq!(
                texts(&store, "SELECT text FROM messages ORDER BY thread_id, seq"),
                [
                    "a < b and b > a",
                    "@you o KAN-52 está em #geral? <https://x.test|link>",
                    "Yes.",
                    "ask @Bob, @dan or @someone",
                    "Will do.",
                    "the tag <@U0ADA>",
                ]
            );
        }
        assert_eq!(
            texts(&store, "SELECT description FROM attention ORDER BY id"),
            [
                "@you o KAN-52 está em #geral? <https://x.test|link>",
                "ask @Bob, @dan or @someone"
            ]
        );
        assert_eq!(
            texts(
                &store,
                "SELECT brief || draft FROM message_threads WHERE draft IS NOT NULL"
            ),
            [r#"{"facts":[{"text":"@Bob asked"}],"wants":"@you looks at it"}Hi @Carla"#]
        );
    }

    #[test]
    fn an_answer_the_agent_gave_is_kept_as_the_agents() {
        let (_dir, store) = kept();
        store.with_tx(put_right).unwrap();
        assert_eq!(
            texts(
                &store,
                "SELECT json_extract(resolved_by, '$.actor.type') || ' ' || json_extract(resolved_by, '$.actor.id')
                 FROM attention ORDER BY id"
            ),
            ["agent local", "user local"]
        );
    }
}
