//! A file-by-file review of one user turn, including failed edit attempts.
use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::browse::PanelRow;
use crate::engine::Engine;
use crate::model::{CallStatus, CallView, Entry, Item, TailPage, build_items, role};
use crate::present::{DiffKind, edit_files, file_diff, update_ops};

/// Entries asked for per `session::messages-range` page.
const RANGE_LIMIT: usize = 1000;

fn user(entry: &Entry) -> bool {
    entry.message.as_ref().is_some_and(|m| role(m) == "user")
}

pub(super) async fn load(
    engine: &Engine,
    session: &str,
    selected: Option<&str>,
    running: bool,
) -> Result<Vec<PanelRow>> {
    let mut payload = json!({"session_id":session,"limit":24,"include_image_data":false});
    if let Some(id) = selected {
        payload["until_entry_id"] = json!(id);
    }
    let mut tail: TailPage =
        serde_json::from_value(engine.call("session::messages-tail", payload).await?)?;
    let Some(last) = tail.messages.last() else {
        return Ok(Vec::new());
    };
    let anchor = selected.unwrap_or(&last.entry_id);
    let at = tail
        .messages
        .iter()
        .position(|e| e.entry_id == anchor)
        .context("Selected entry is no longer on this branch")?;
    let next = tail
        .messages
        .iter()
        .enumerate()
        .skip(at + 1)
        .find(|(_, e)| user(e))
        .map(|(i, _)| i);
    let end = tail.messages[next.unwrap_or(tail.messages.len()) - 1]
        .entry_id
        .clone();
    tail.messages.truncate(at + 1);
    let mut cursor = tail.messages[0].entry_id.clone();
    let start = loop {
        if let Some(first) = tail.messages.iter().rev().find(|e| user(e)) {
            break first.entry_id.clone();
        }
        if !tail.has_more {
            break cursor;
        }
        let payload = json!({"session_id":session,"limit":40,"before_entry_id":cursor,"include_image_data":false});
        tail = serde_json::from_value(engine.call("session::messages-tail", payload).await?)?;
        let first = tail
            .messages
            .first()
            .context("Empty history page while finding turn")?;
        ensure!(first.entry_id != cursor, "History cursor did not advance");
        cursor = first.entry_id.clone();
    };
    #[derive(Deserialize)]
    struct Page {
        messages: Vec<Entry>,
        next_cursor: Option<String>,
    }
    let mut request = range_request(session, &start, &end);
    let mut entries = Vec::new();
    loop {
        let page: Page = serde_json::from_value(
            engine
                .call("session::messages-range", request.clone())
                .await?,
        )?;
        entries.extend(page.messages);
        let Some(cursor) = page.next_cursor else {
            break;
        };
        ensure!(
            request.get("cursor").and_then(Value::as_str) != Some(&cursor),
            "Range cursor did not advance"
        );
        request["cursor"] = json!(cursor);
    }
    Ok(group_edits(build_items(
        &entries,
        running && next.is_none(),
    )))
}

/// The first page request for the turn `start..=end`. The server clamps the
/// limit to its configured maximum: asking for more than it allows reads a
/// turn in as few pages as it permits.
fn range_request(session: &str, start: &str, end: &str) -> Value {
    json!({"session_id":session,"from_entry_id":start,"to_entry_id":end,"limit":RANGE_LIMIT,"include_image_data":false})
}

/// The outcome of the `at`th file of an edit call. Coder answers a batch
/// with one result per input file, in input order: the index, not the path,
/// pairs them (a path can repeat, and results carry absolute paths).
fn result_for(call: &CallView, at: usize) -> (String, Option<String>) {
    let Some(result) = &call.result else {
        return ("running".into(), None);
    };
    let parsed: Option<Value> = serde_json::from_str(&result.text).ok();
    let rows = result
        .details
        .get("results")
        .or_else(|| parsed.as_ref()?.get("results"))
        .and_then(Value::as_array);
    let row = rows.and_then(|r| r.get(at));
    if let Some(row) = row
        && let Some(success) = row["success"].as_bool()
    {
        return (
            if success { "applied" } else { "failed" }.into(),
            row.pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_owned),
        );
    }
    if call.status() == CallStatus::Error {
        ("failed".into(), Some(result.text.clone()))
    } else {
        ("completed · file result unavailable".into(), None)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Hunk {
    pub entry: String,
    pub status: String,
    pub lines: Vec<(DiffKind, String)>,
}

impl Hunk {
    pub fn excerpt(&self, path: &str) -> String {
        let mut text = format!("Review this change in {path} ({})", self.status);
        for (kind, line) in &self.lines {
            text.push_str(match kind {
                DiffKind::Add => "\n+ ",
                DiffKind::Del | DiffKind::Removed(_) => "\n- ",
                DiffKind::Hunk => "\n@@ ",
            });
            text.push_str(line);
        }
        text
    }
}

fn group_edits(items: Vec<Item>) -> Vec<PanelRow> {
    let mut files: BTreeMap<String, Vec<Hunk>> = BTreeMap::new();
    for item in items {
        let Item::Call(call) = item else { continue };
        if !matches!(
            call.function_id.as_str(),
            "coder::create-file" | "coder::update-file"
        ) {
            continue;
        }
        let specs = edit_files(&call.arguments);
        for (at, file) in specs.iter().enumerate() {
            let Some(path) = file["path"].as_str() else {
                continue;
            };
            let (status, error) = result_for(&call, at);
            let status = error.map_or_else(|| status.clone(), |e| format!("{status} · {e}"));
            let hunks = files.entry(path.to_owned()).or_default();
            let mut add = |spec: &Value| {
                let mut lines = file_diff(&call.function_id, spec);
                if lines.is_empty() {
                    lines.push((
                        DiffKind::Hunk,
                        serde_json::to_string_pretty(spec).unwrap_or_default(),
                    ));
                }
                hunks.push(Hunk {
                    status: status.clone(),
                    entry: call.entry_id.clone(),
                    lines,
                });
            };
            // Each op on its own, grouped ones included, so a question can
            // quote just one.
            let ops = update_ops(file);
            if ops.is_empty() {
                add(file);
            }
            for op in &ops {
                add(&json!({"ops":[op]}));
            }
        }
    }
    files
        .into_iter()
        .map(|(path, hunks)| {
            let entry = hunks.first().map(|h| h.entry.clone());
            let mut states = hunks.iter().map(|h| h.status.as_str()).collect::<Vec<_>>();
            states.dedup();
            let mut row = PanelRow::detail(path, states.join(", "), String::new(), entry);
            row.hunks = hunks;
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asking_about_the_second_edit_quotes_only_that_operation() {
        let entries:Vec<Entry> = serde_json::from_value(json!([
            {"entry_id":"edit","message":{"role":"assistant","content":[{"type":"function_call","id":"c","function_id":"coder::update-file","arguments":{"files":[{"path":"lib.rs","ops":[{"op":"insert","at_line":2,"content":"first"},{"op":"insert","at_line":7,"content":"second"}]}]}}]}},
            {"entry_id":"ok","message":{"role":"function_result","function_call_id":"c","content":[{"type":"text","text":"{}"}]}}
        ])).unwrap();
        let files = group_edits(build_items(&entries, false));
        let hunk = &files[0].hunks[1];
        assert_eq!(hunk.entry, "edit");
        let excerpt = hunk.excerpt("lib.rs");
        assert!(
            excerpt.contains("lib.rs")
                && excerpt.contains("before line 7")
                && excerpt.contains("+ second")
        );
        assert!(!excerpt.contains("first"));
    }

    #[test]
    fn an_untagged_insert_and_a_grouped_replace_both_show() {
        let entries:Vec<Entry> = serde_json::from_value(json!([
            {"entry_id":"edit","message":{"role":"assistant","content":[{"type":"function_call","id":"c","function_id":"coder::update-file","arguments":{"files":[{"path":"lib.rs","ops":[{"at_line":2,"content":"first"}],"replace":[{"pattern":"old","replacement":"new"}]}]}}]}},
            {"entry_id":"ok","message":{"role":"function_result","function_call_id":"c","content":[{"type":"text","text":"{}"}]}}
        ])).unwrap();
        let files = group_edits(build_items(&entries, false));
        let excerpts: Vec<_> = files[0].hunks.iter().map(|h| h.excerpt("lib.rs")).collect();
        assert!(
            excerpts.len() == 2
                && excerpts[0].contains("before line 2")
                && excerpts[0].contains("+ first")
                && excerpts[1].contains("- old")
                && excerpts[1].contains("+ new")
        );
    }

    #[test]
    fn each_file_in_a_batch_keeps_its_own_result_and_diff() {
        let files = json!([
            {"path":"a","content":"line A"},
            {"path":"b","content":"line B"}
        ]);
        let results = json!({"results":[
            {"path":"/work/a","success":true},
            {"path":"/work/b","success":false,"error":{"message":"already exists"}}
        ]});
        let entries:Vec<Entry> = serde_json::from_value(json!([
            {"entry_id":"e1","message":{"role":"assistant","content":[{
                "type":"function_call","id":"c","function_id":"coder::create-file","arguments":{"files":files}
            }]}},
            {"entry_id":"e2","message":{"role":"function_result","function_call_id":"c","content":[
                {"type":"text","text":results.to_string()}
            ]}}
        ])).unwrap();
        let rows = group_edits(build_items(&entries, false));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].detail, "applied");
        assert!(rows[0].hunks[0].excerpt("a").contains("+ line A"));
        assert!(!rows[0].hunks[0].excerpt("a").contains("line B"));
        assert!(rows[1].detail.starts_with("failed"));
        assert!(rows[1].hunks[0].excerpt("b").contains("already exists"));
    }

    #[test]
    fn a_turn_is_read_in_pages_as_large_as_the_server_allows() {
        assert_eq!(range_request("s", "e1", "e9")["limit"], 1000);
    }

    #[test]
    fn the_same_path_created_twice_reports_each_attempt() {
        let files = json!([
            {"path":"a","content":"first","overwrite":false},
            {"path":"a","content":"second","overwrite":false}
        ]);
        let results = json!({"results":[
            {"path":"/work/a","success":true},
            {"path":"/work/a","success":false,"error":{"message":"already exists"}}
        ]});
        let entries: Vec<Entry> = serde_json::from_value(json!([
            {"entry_id":"e1","message":{"role":"assistant","content":[{
                "type":"function_call","id":"c","function_id":"coder::create-file","arguments":{"files":files}
            }]}},
            {"entry_id":"e2","message":{"role":"function_result","function_call_id":"c","content":[
                {"type":"text","text":results.to_string()}
            ]}}
        ]))
        .unwrap();
        let rows = group_edits(build_items(&entries, false));
        assert_eq!(
            (rows.len(), rows[0].detail.split(" · ").next().unwrap()),
            (1, "applied, failed")
        );
    }
}
