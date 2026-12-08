//! A file-by-file review of one user turn, including failed edit attempts.
use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::browse::PanelRow;
use crate::engine::Engine;
use crate::model::{CallStatus, CallView, Entry, Item, TailPage, build_items, role};
use crate::present::{DiffKind, edit_files, file_diff};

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

fn group_edits(items: Vec<Item>) -> Vec<PanelRow> {
    let mut files: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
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
            let mut body = format!("{} · {status}", call.function_id);
            if let Some(error) = error {
                body.push('\n');
                body.push_str(&error);
            }
            let lines = file_diff(&call.function_id, file);
            if lines.is_empty() {
                body.push('\n');
                body.push_str(&serde_json::to_string_pretty(file).unwrap_or_default());
            }
            for (kind, line) in lines {
                body.push('\n');
                body.push_str(match kind {
                    DiffKind::Add => "+ ",
                    DiffKind::Del | DiffKind::Removed(_) => "- ",
                    DiffKind::Hunk => "@ ",
                });
                body.push_str(&line);
            }
            files
                .entry(path.into())
                .or_default()
                .push((status, body, call.entry_id.clone()));
        }
    }
    files
        .into_iter()
        .map(|(path, edits)| {
            let entry = edits.first().map(|(_, _, e)| e.clone());
            let state = edits
                .iter()
                .map(|(s, _, _)| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let body = edits
                .into_iter()
                .map(|(_, b, _)| b)
                .collect::<Vec<_>>()
                .join("\n\n");
            PanelRow::detail(path, state, body, entry)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(rows[0].body.contains("+ line A"));
        assert!(!rows[0].body.contains("line B"));
        assert_eq!(rows[1].detail, "failed");
        assert!(rows[1].body.contains("already exists"));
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
            (rows.len(), rows[0].detail.as_str()),
            (1, "applied, failed")
        );
    }
}
