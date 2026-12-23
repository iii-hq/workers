//! What the person just started, and the answer of a work that ended (company
//! view, stage 5.4): `work::started`, `work::opened`, `activities::result`.
//! The list is a table, so a reload of the page keeps it; what the agent said
//! is read from its provider when asked and never kept on disk.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_activity::{Origin, TranscriptMessage, TranscriptRequest, TranscriptResponse, now_ms};
use iii_sdk::{CallRequest, Error};
use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;
use tokio::task::JoinSet;

use crate::authority::{self, Scope};
use crate::commands::{self, Info};
use crate::ctx::Ctx;
use crate::functions::{db, remote};
use crate::messages::{cut, cut_words};
use crate::store::Store;

/// The most rows `work::started` answers.
const LISTED: u32 = 20;
/// The longest `line`, in characters.
const LINE_MAX: usize = 160;
/// The longest `text` of a result, in bytes.
const TEXT_MAX: usize = 60 * 1024;
/// How long a provider may take to say what the agent said: past it the row
/// goes without a line, and the next read asks again.
const TRANSCRIPT_TIMEOUT_MS: u64 = 5_000;
const TERMINAL: [&str; 3] = ["stopped", "completed", "failed"];

/// The first line of each answer that ended, by activity: `(cp_rev, line)`.
/// It is read again when the activity changes.
#[derive(Default)]
pub struct State(Mutex<HashMap<String, (i64, Option<String>)>>);

/// One work on the "Just started" list.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Started {
    pub activity_id: String,
    pub external_id: String,
    pub name: String,
    pub kind: String,
    pub project_id: Option<String>,
    pub observed_state: String,
    pub reason: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// The agent's last sentence while it runs, the first line of its answer
    /// when it ended: up to 160 characters, without Markdown.
    pub line: Option<String>,
    /// What the whole tree spent; null when nothing was measured.
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct StartedResponse {
    /// Up to 20, newest first.
    pub items: Vec<Started>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenedResponse {
    pub ok: bool,
}

/// The answer of an activity, read from its provider when asked and never kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct ResultResponse {
    /// The whole answer in Markdown, up to 60 KiB.
    pub text: Option<String>,
    /// When it was written (ms).
    pub at: Option<i64>,
    pub took_ms: Option<i64>,
    /// These three sum the whole tree; null when nothing was measured.
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// Puts a work the person started on the list.
pub fn record(store: &Store, activity_id: &str) {
    let written = store.with_conn(|c| {
        c.execute(
            "INSERT OR REPLACE INTO started_work (activity_id, started_at) VALUES (?1, ?2)",
            params![activity_id, now_ms()],
        )
    });
    if let Err(error) = written {
        tracing::warn!(%error, "could not list a started work");
    }
}

/// `work::opened`: the person opened the work, or dismissed it.
pub fn opened(ctx: &Ctx, activity_id: &str) -> Result<OpenedResponse, Error> {
    if authority::current_in(ctx).origin != Origin::Local {
        return Err(remote(
            "forbidden",
            "Only the person takes a work off this list.",
        ));
    }
    ctx.store
        .with_conn(|c| {
            c.execute(
                "UPDATE started_work SET opened_at = ?2 WHERE activity_id = ?1 AND opened_at IS NULL",
                params![activity_id, now_ms()],
            )
        })
        .map_err(db)?;
    Ok(OpenedResponse { ok: true })
}

/// What a tree spent, from `usage_events`.
#[derive(Debug, Default, PartialEq)]
struct Spent {
    cost_usd: Option<f64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

/// The activity and everything below it, summed. A cost nobody reported is
/// not zero: it is not known.
fn spent(conn: &Connection, activity_id: &str) -> rusqlite::Result<Spent> {
    conn.query_row(
        "WITH RECURSIVE tree(id) AS (
            SELECT ?1 UNION SELECT a.id FROM activities a JOIN tree t ON a.parent_id = t.id)
         SELECT SUM(cost_microusd), SUM(input_tokens), SUM(output_tokens)
         FROM usage_events WHERE activity_id IN (SELECT id FROM tree)",
        [activity_id],
        |r| {
            let tokens = |n: Option<i64>| n.map(|n| n.max(0) as u64);
            Ok(Spent {
                cost_usd: r
                    .get::<_, Option<i64>>(0)?
                    .map(|cost| cost as f64 / 1_000_000.0),
                input_tokens: tokens(r.get(1)?),
                output_tokens: tokens(r.get(2)?),
            })
        },
    )
}

/// The rows still on the list, newest first, with each one's `cp_rev`.
fn rows(conn: &Connection, scope: Option<&Scope>) -> rusqlite::Result<Vec<(Started, i64)>> {
    let mut statement = conn.prepare(
        "SELECT a.id, COALESCE(a.external_id, ''), COALESCE(NULLIF(a.name, ''), a.label, ''),
                COALESCE(a.kind, ''), a.project_id, COALESCE(a.observed_state, ''), a.reason,
                s.started_at, a.finished_at, COALESCE(a.cp_rev, 0)
         FROM started_work s JOIN activities a ON a.id = s.activity_id
         WHERE s.opened_at IS NULL ORDER BY s.started_at DESC, s.rowid DESC",
    )?;
    let mut listed = statement
        .query_map([], |r| {
            Ok((
                Started {
                    activity_id: r.get(0)?,
                    external_id: r.get(1)?,
                    name: r.get(2)?,
                    kind: r.get(3)?,
                    project_id: r.get(4)?,
                    observed_state: r.get(5)?,
                    reason: r.get(6)?,
                    started_at: r.get(7)?,
                    finished_at: r.get(8)?,
                    line: None,
                    cost_usd: None,
                },
                r.get::<_, i64>(9)?,
            ))
        })?
        .filter(|row| {
            row.as_ref().map_or(true, |(row, _)| {
                scope.is_none_or(|s| s.allows(row.project_id.as_deref(), &row.kind))
            })
        })
        .take(LISTED as usize)
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (row, _) in &mut listed {
        row.cost_usd = spent(conn, &row.activity_id)?.cost_usd;
    }
    Ok(listed)
}

/// `work::started`.
pub async fn started(ctx: &Arc<Ctx>, scope: Option<Scope>) -> Result<StartedResponse, Error> {
    let mut listed = ctx
        .store
        .with_conn(|c| rows(c, scope.as_ref()))
        .map_err(db)?;
    let known = |id: &str, rev: i64| {
        let lines = ctx.started.0.lock().unwrap_or_else(|e| e.into_inner());
        lines.get(id).filter(|(at, _)| *at == rev).cloned()
    };
    let mut asked = JoinSet::new();
    for (at, (row, rev)) in listed.iter_mut().enumerate() {
        let ended = TERMINAL.contains(&row.observed_state.as_str());
        if ended && let Some((_, line)) = known(&row.activity_id, *rev) {
            row.line = line;
            continue;
        }
        let (ctx, id) = (ctx.clone(), row.activity_id.clone());
        asked.spawn(async move { (at, ended, last_words(&ctx, &id).await) });
    }
    while let Some(answer) = asked.join_next().await {
        let Ok((at, ended, Ok(said))) = answer else {
            continue;
        };
        let (row, rev) = &mut listed[at];
        row.line = said.and_then(|m| {
            if ended {
                first_line(&m.text)
            } else {
                last_sentence(&m.text)
            }
        });
        if ended {
            let mut lines = ctx.started.0.lock().unwrap_or_else(|e| e.into_inner());
            lines.insert(row.activity_id.clone(), (*rev, row.line.clone()));
        }
    }
    // What left the list is not read again. A reader that sees only part of
    // it says nothing of the rest.
    if scope.is_none() {
        let mut lines = ctx.started.0.lock().unwrap_or_else(|e| e.into_inner());
        lines.retain(|id, _| listed.iter().any(|(row, _)| row.activity_id == *id));
    }
    Ok(StartedResponse {
        items: listed.into_iter().map(|(row, _)| row).collect(),
    })
}

/// `activities::result`: the answer of an activity that ended (a session
/// between turns has), with what its tree spent.
pub async fn result(
    ctx: &Ctx,
    activity_id: &str,
    scope: Option<Scope>,
) -> Result<ResultResponse, Error> {
    let found = ctx
        .store
        .with_conn(|c| {
            let times = c
                .query_row(
                    "SELECT started_at, finished_at, COALESCE(observed_state, ''), project_id, COALESCE(kind, '')
                     FROM activities WHERE id = ?1",
                    [activity_id],
                    |r| {
                        Ok((
                            r.get::<_, Option<i64>>(0)?,
                            r.get::<_, Option<i64>>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()?;
            Ok((times, spent(c, activity_id)?))
        })
        .map_err(db)?;
    let (Some((started_at, finished_at, state, project, kind)), spent) = found else {
        return Err(remote("not_found", "no such activity"));
    };
    if scope.is_some_and(|s| !s.allows(project.as_deref(), &kind)) {
        return Err(remote("not_found", "no such activity"));
    }
    let said = if TERMINAL.contains(&state.as_str()) {
        last_words(ctx, activity_id).await.ok().flatten()
    } else {
        None
    };
    Ok(ResultResponse {
        at: said.as_ref().map(|m| m.at),
        text: said.map(|m| cut(&m.text, TEXT_MAX).to_owned()),
        took_ms: started_at
            .zip(finished_at)
            .map(|(from, to)| (to - from).max(0)),
        cost_usd: spent.cost_usd,
        input_tokens: spent.input_tokens,
        output_tokens: spent.output_tokens,
    })
}

/// The agent's last message with text. `Ok(None)` when its provider has no
/// transcript, when the agent said nothing yet, and when an older provider
/// answered with the beginning of the conversation; `Err` when it did not
/// answer.
async fn last_words(ctx: &Ctx, activity_id: &str) -> Result<Option<TranscriptMessage>, ()> {
    let Some(Info {
        namespace,
        provider,
        external_id,
        ..
    }) = ctx
        .store
        .with_conn(|c| commands::info(c, activity_id))
        .map_err(|_| ())?
    else {
        return Ok(None);
    };
    let Some(function_id) = commands::manifest_function(ctx, &namespace, &provider, "transcript")
    else {
        return Ok(None);
    };
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id,
            payload: json!(TranscriptRequest {
                external_id,
                last: true,
                ..Default::default()
            }),
            action: None,
            timeout_ms: Some(TRANSCRIPT_TIMEOUT_MS),
        })
        .await
        .map_err(|_| ())?;
    let mut page: TranscriptResponse = serde_json::from_value(answer).map_err(|_| ())?;
    Ok(page
        .messages
        .pop()
        .filter(|m| page.messages.is_empty() && m.role == "agent")
        .map(|m| TranscriptMessage {
            text: iii_activity::spoken(&m.text).into_owned(),
            ..m
        })
        .filter(|m| !m.text.is_empty()))
}

/// The lines of a Markdown text that say something, without their marks.
fn plain_lines(text: &str) -> impl DoubleEndedIterator<Item = String> + '_ {
    text.lines().map(plain).filter(|line| !line.is_empty())
}

/// One line without Markdown marks; empty for a line that is only marks (a
/// fence, a rule, the header line of a table).
fn plain(line: &str) -> String {
    let line = line.trim();
    if line.starts_with("```") || line.starts_with("~~~") {
        return String::new();
    }
    let mut line = line.trim_start_matches(['#', '>', ' ']);
    for bullet in ["- [ ] ", "- [x] ", "- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            line = rest;
            break;
        }
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    // `[text](address)` and `![text](address)` say their text.
    while let Some((before, after)) = rest.split_once('[') {
        let link = after
            .split_once("](")
            .and_then(|(text, tail)| Some((text, tail.split_once(')')?.1)));
        out.push_str(link.map_or(before, |_| before.strip_suffix('!').unwrap_or(before)));
        match link {
            Some((text, tail)) => {
                out.push_str(text);
                rest = tail;
            }
            None => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    // `*` and `_` next to a word are emphasis; `2 * 3` and `snake_case` stay.
    let chars: Vec<char> = out.chars().collect();
    let edge = |c: Option<&char>| c.is_none_or(|c| !c.is_alphanumeric());
    let space = |c: Option<&char>| c.is_none_or(|c| c.is_whitespace());
    let out: String = chars
        .iter()
        .enumerate()
        .filter(|(at, c)| {
            let (before, after) = (
                at.checked_sub(1).and_then(|at| chars.get(at)),
                chars.get(at + 1),
            );
            let emphasis = (edge(before) && !space(after)) || (edge(after) && !space(before));
            **c != '`' && !(matches!(c, '*' | '_') && emphasis)
        })
        .map(|(_, c)| *c)
        .collect();
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.chars().any(char::is_alphanumeric) {
        out
    } else {
        String::new()
    }
}

/// `text` in at most [`LINE_MAX`] characters, cut after a whole word.
fn short(text: &str) -> String {
    if text.chars().count() <= LINE_MAX {
        return text.to_owned();
    }
    format!("{}…", cut_words(text, LINE_MAX - 1))
}

fn first_line(text: &str) -> Option<String> {
    plain_lines(text).next().map(|line| short(&line))
}

fn last_sentence(text: &str) -> Option<String> {
    let line = plain_lines(text).next_back()?;
    let last = line
        .char_indices()
        .zip(line.chars().skip(1))
        .filter(|((_, end), next)| matches!(end, '.' | '!' | '?') && *next == ' ')
        .map(|((at, _), _)| at + 2)
        .last()
        .unwrap_or(0);
    Some(short(line[last..].trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                c.execute_batch(
                    "INSERT INTO activities (id, kind, name, external_id, project_id, parent_id, observed_state, cp_rev) VALUES
                       ('root', 'agent.session', 'Fix it', 's1', 'p1', NULL, 'running', 1),
                       ('child', 'agent.session', 'Look', 's2', 'p1', 'root', 'completed', 2),
                       ('grandchild', 'agent.session', 'Read', 's3', 'p1', 'child', 'completed', 3),
                       ('other', 'agent.session', 'Else', 's4', 'p2', NULL, 'completed', 4);
                     INSERT INTO usage_events (activity_id, project_id, at, input_tokens, output_tokens, cost_microusd) VALUES
                       ('root', 'p1', 1, 10, 1, 100000), ('child', 'p1', 2, 20, 2, 200000),
                       ('grandchild', 'p1', 3, 30, 3, 300000), ('grandchild', 'p1', 4, 0, 4, 0);",
                )
            })
            .unwrap();
        store
    }

    #[test]
    fn a_tree_sums_what_everybody_in_it_spent_and_nothing_measured_is_not_zero() {
        let store = store();
        let of = |id: &str| store.with_conn(|c| spent(c, id)).unwrap();
        assert_eq!(
            of("root"),
            Spent {
                cost_usd: Some(0.6),
                input_tokens: Some(60),
                output_tokens: Some(10)
            }
        );
        assert_eq!(of("child").input_tokens, Some(50));
        assert_eq!(of("other"), Spent::default());
    }

    #[test]
    fn a_started_work_stays_until_it_is_opened_newest_first() {
        let store = store();
        for (id, at) in [("root", 10), ("other", 20), ("gone", 30)] {
            store
                .with_conn(|c| {
                    c.execute(
                        "INSERT INTO started_work (activity_id, started_at) VALUES (?1, ?2)",
                        params![id, at],
                    )
                })
                .unwrap();
        }
        let listed = |scope: Option<Scope>| -> Vec<String> {
            store
                .with_conn(|c| rows(c, scope.as_ref()))
                .unwrap()
                .into_iter()
                .map(|(row, _)| row.activity_id)
                .collect()
        };
        assert_eq!(listed(None), ["other", "root"]);
        assert_eq!(
            listed(Some(Scope::project(Some("p1".into())))),
            ["root"],
            "an agent sees its own project"
        );
        store
            .with_conn(|c| {
                c.execute(
                    "UPDATE started_work SET opened_at = 1 WHERE activity_id = 'other'",
                    [],
                )
            })
            .unwrap();
        assert_eq!(listed(None), ["root"]);
        // Started again (the same session): back on the list.
        record(&store, "other");
        assert_eq!(listed(None), ["other", "root"]);
    }

    #[test]
    fn a_line_has_no_markdown_and_fits() {
        assert_eq!(
            first_line("```\n\n## The **build** is `green`\nMore").as_deref(),
            Some("The build is green")
        );
        assert_eq!(
            first_line(
                "- See [the log](https://x.test/a_b) and *this*, 2 * 3 in _my_ `snake_case`"
            )
            .as_deref(),
            Some("See the log and this, 2 * 3 in my snake_case")
        );
        assert_eq!(first_line("---\n***\n"), None);
        assert_eq!(
            last_sentence("First. I read v1.2 of it. Now running the tes").as_deref(),
            Some("Now running the tes")
        );
        assert_eq!(
            last_sentence("Done.\n\n> Is it live? Yes, é isso!").as_deref(),
            Some("Yes, é isso!")
        );
        let long = first_line(&"palavra ".repeat(60)).unwrap();
        assert!(long.chars().count() <= LINE_MAX);
        assert!(long.ends_with("palavra…"), "{long}");
    }
}
