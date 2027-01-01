//! The stand-in sees deliveries. Only the engine sees the worker accept
//! turns and report their ends, including repeat calls for the same turn.

use crate::chat::{Turn, text};
use anyhow::{Context, Result, ensure};
use iii_sdk::{Capture, IIIClient, ObserverHandle, RegisterFunction, Source, errors::Error};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
};
use tokio::time::{Duration, timeout};

type Rows = Arc<Mutex<Vec<Value>>>;

#[derive(Default)]
pub(super) struct Calls {
    progress: Rows,
    renders: Rows,
    turns: Rows,
    reports: Rows,
    observers: Vec<ObserverHandle>,
}

impl Calls {
    pub async fn watch_history(&mut self, client: &IIIClient) -> Result<()> {
        let renders = self.renders.clone();
        client.register_function(
            "contract::history",
            RegisterFunction::new(move |event: Value| {
                renders.lock().unwrap().push(event);
                Ok::<_, Error>(Value::Null)
            }),
        );
        let source =
            Source::function("harness::handoff::render").capture([Capture::Input, Capture::Output]);
        let observer = client.observe(source, "contract::history");
        timeout(Duration::from_secs(5), observer.ready())
            .await
            .context("waiting for the history observer")??;
        self.observers.push(observer);
        Ok(())
    }

    pub fn renders(&self, chat: &str) -> Vec<Value> {
        self.renders
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["input"]["session_id"] == chat)
            .cloned()
            .collect()
    }

    pub async fn observe(client: &IIIClient, dir: &Path, id: &str) -> Result<Self> {
        let mut calls = Self::default();
        // A process can be stopped or refuse startup before it sees a prompt.
        // Let it identify those cases by its chat, even on a fresh start.
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dir.join("turns.jsonl"))?;
        let turns = calls.turns.clone();
        let file = Mutex::new(file);
        client.register_function("contract::turn", RegisterFunction::new(move |event: Value| {
            let input = &event["input"];
            let mut row = json!({"session":input["session_id"],"turn":input["turn_id"],"text":text(input)});
            file.lock().unwrap().write_all(format!("{row}\n").as_bytes())
                .map_err(|e| Error::Handler(e.to_string()))?;
            row["accepted"] = event["output"]["accepted"].clone();
            turns.lock().unwrap().push(row);
            Ok::<_, Error>(Value::Null)
        }));
        let reports = calls.reports.clone();
        let progress = calls.progress.clone();
        client.register_function(
            "contract::report",
            RegisterFunction::new(move |event: Value| {
                let input = &event["input"];
                if input["kind"] == "completed" {
                    reports.lock().unwrap().push(input.clone());
                } else if input["kind"] == "progress" && input["context"].is_object() {
                    progress.lock().unwrap().push(input.clone());
                }
                Ok::<_, Error>(Value::Null)
            }),
        );
        for (function, target) in [
            (format!("{id}::harness::turn"), "contract::turn"),
            ("harness::turn::report".to_owned(), "contract::report"),
        ] {
            let source = Source::function(&function).capture([
                Capture::Input,
                Capture::Output,
                Capture::Error,
            ]);
            let observer = client.observe(source, target);
            timeout(Duration::from_secs(5), observer.ready())
                .await
                .with_context(|| format!("waiting to observe {function}"))??;
            calls.observers.push(observer);
        }
        Ok(calls)
    }

    fn starts(&self, t: &Turn) -> Vec<Value> {
        self.turns
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["session"] == t.session)
            .cloned()
            .collect()
    }

    pub fn readings(&self, t: &Turn) -> Vec<Value> {
        self.progress
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["session_id"] == t.session && r["turn_id"] == t.id)
            .map(|r| r["context"].clone())
            .collect()
    }

    pub fn reports(&self, t: &Turn) -> Vec<Value> {
        self.reports
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["session_id"] == t.session)
            .cloned()
            .collect()
    }

    pub fn cancelled(&self, t: &Turn, say: &str) -> Result<()> {
        let starts = self.starts(t);
        ensure!(
            starts.len() == 1 && started(&starts[0], &t.id, say),
            "expected one start for the stopped turn"
        );
        let reports = self.reports(t);
        ensure!(
            reports.len() == 1
                && reports[0]["status"] == "cancelled"
                && reports[0]["turn_id"] == t.id,
            "the worker must report cancelled exactly once"
        );
        Ok(())
    }

    pub fn pair(
        &self,
        t: &Turn,
        say: &str,
        next: &str,
        last: &str,
        receipts: &[Value],
    ) -> Result<()> {
        let starts = self.starts(t);
        let count = if last == t.id { 1 } else { 2 };
        ensure!(
            starts.len() == count && starts.iter().any(|r| started(r, &t.id, say)),
            "expected one start per turn, with the first message in the first turn"
        );
        if count == 2 {
            ensure!(
                starts.iter().any(|r| started(r, last, next)),
                "the queued message did not start the next turn"
            );
        }
        let reports = self.reports(t);
        for start in &starts {
            ensure!(
                reports.iter().any(|r| r["turn_id"] == start["turn"]
                    && (r["status"].is_null() || r["status"] == "completed")),
                "missing completion report for a message"
            );
        }
        for (message, id) in [(say, t.id.as_str()), (next, last)] {
            let mut received = receipts
                .iter()
                .filter(|v| v["event"] == "received" && v["text"] == message);
            ensure!(
                received.next().is_some_and(|r| for_turn(r, id)) && received.next().is_none(),
                "the agent did not receive each message exactly once in the right turn"
            );
        }
        Ok(())
    }

    pub fn failed_start(&self, t: &Turn, end: &Value, rows: &[Value]) -> Result<()> {
        ensure!(
            readable(&end["reason"]),
            "the failed turn ended without a reason"
        );
        let starts = self.starts(t);
        ensure!(
            starts.len() == 1 && starts[0]["turn"] == t.id,
            "expected one start for the failed turn"
        );
        let accepted = starts[0]["accepted"] == true;
        if accepted {
            ensure!(
                self.reports(t).iter().any(|r| r["turn_id"] == t.id
                    && r["status"] == "failed"
                    && readable(&r["reason"])),
                "the worker accepted the turn but did not report why it failed"
            );
        }
        visible_failure(rows, &t.id, accepted)
    }
}

fn started(row: &Value, id: &str, say: &str) -> bool {
    row["turn"] == id && row["text"] == say && row["accepted"] == true
}

pub(super) fn for_turn(row: &Value, id: &str) -> bool {
    row.get("turn").is_none_or(|turn| turn == id)
}

fn readable(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn visible_failure(rows: &[Value], turn: &str, accepted: bool) -> Result<()> {
    let mut shown = false;
    for row in rows {
        let own = row["origin"]["turn_id"] == turn;
        if row["message"]["role"] == "assistant" {
            ensure!(
                accepted
                    && own
                    && row["message"]["stop_reason"] == "error"
                    && row["message"]["streaming"] != true
                    && !text(row).trim().is_empty(),
                "a failed start produced a reply"
            );
            shown = true;
        }
        // A notice comes back without the turn it belongs to. This chat has
        // had only the one.
        let custom = &row["custom"];
        if custom["custom_type"] == "error"
            && (accepted || custom["data"]["code"] == "harness_start_failed")
            && readable(&custom["data"]["message"])
        {
            shown = true;
        }
    }
    ensure!(shown, "no readable start error was shown");
    Ok(())
}

#[cfg(test)]
mod tests;
