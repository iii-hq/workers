//! What a turn used, for the harness (`usage` of `harness::turn::report`): the
//! tokens of every answer in the transcripts, sub-agents' too. No cost: Claude
//! Code writes none there.
//!
//! Every line of one answer repeats its usage, whole from the first one on
//! (2.1.358), so the first line of each message id counts. The sum stands on the
//! conversation, not on its turn: the first line of output that nobody asked
//! for comes before its turn, and a sub-agent in the background may write after
//! the turn that started it. What comes after an end goes to the next one.
//!
//! Not in the transcript, so not counted: an answer that a Stop cut off, and
//! the call that compacts the conversation.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::worker::Worker;

/// The most read at once of what was written while the worker was away: its
/// newest part.
const MOST: u64 = 64 * 1024 * 1024;
/// A model with a longer name is not named.
const MAX_MODEL: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spent {
    /// Without what was read from or written to the cache.
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    models: BTreeSet<String>,
}

impl Spent {
    fn add(&mut self, model: Option<&str>, usage: &Value) {
        let of = |field: &str| usage[field].as_u64().unwrap_or(0);
        self.input = self.input.saturating_add(of("input_tokens"));
        self.output = self.output.saturating_add(of("output_tokens"));
        self.cache_read = (self.cache_read).saturating_add(of("cache_read_input_tokens"));
        self.cache_write = (self.cache_write).saturating_add(of("cache_creation_input_tokens"));
        let model = model.filter(|model| model.len() <= MAX_MODEL);
        self.models.extend(model.map(str::to_string));
    }

    /// As the harness takes it; none when nothing was used. The model only when
    /// it was one: a sum over several is no one's.
    fn report(&self) -> Option<Value> {
        if *self == Self::default() {
            return None;
        }
        let mut usage = json!({
            "input": self.input, "output": self.output,
            "cache_read": self.cache_read, "cache_write": self.cache_write,
        });
        if self.models.len() == 1 {
            usage["model"] = json!(self.models.first());
        }
        Some(usage)
    }
}

impl Worker {
    /// Counts `entry`, a line of `id`'s transcript, for its conversation: a
    /// sub-agent's for the one that started it.
    pub(crate) fn count_spent(&self, id: &str, entry: &Value) {
        let message = &entry["message"];
        let (Some(message_id), Some(_)) = (message["id"].as_str(), message["usage"].as_object())
        else {
            return;
        };
        let filler = message["model"] == "<synthetic>" || entry["isApiErrorMessage"] == true;
        if entry["type"] != "assistant" || filler {
            return;
        }
        let fresh = self.with(id, |s| {
            let fresh = s.counted.as_deref() != Some(message_id);
            if fresh {
                s.counted = Some(message_id.to_string());
            }
            fresh
        });
        if fresh != Some(true) {
            return;
        }
        let mut root = id.to_string();
        while let Some(parent) = self.with(&root, |s| s.parent.clone()).flatten() {
            root = parent;
        }
        self.with(&root, |s| {
            s.spent.add(message["model"].as_str(), &message["usage"]);
        });
    }

    /// Counts what stands in `id`'s transcript up to `end` and was written
    /// while the worker was away: from `offset` on, and, where the file is not
    /// known from there (`newest`), newer than that.
    pub(crate) fn count_while_away(&self, id: &str, offset: u64, newest: Option<&str>, end: u64) {
        let Some(file) = self.jsonl_path(id).filter(|_| end > offset) else {
            return;
        };
        let from = offset.max(end.saturating_sub(MOST));
        let Ok(bytes) = crate::cli::mirror::read_at(&file, from, end - from) else {
            return;
        };
        // In its own transcript a sub-agent's lines all say so.
        let main = self.with(id, |s| s.parent.is_none()) == Some(true);
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines().filter(|line| line.contains("\"assistant\"")) {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let old = newest.is_some_and(|newest| {
                let at = entry["timestamp"].as_str();
                at.is_none_or(|at| at <= newest)
            });
            if !old && !(main && entry["isSidechain"] == true) {
                self.count_spent(id, &entry);
            }
        }
    }

    /// Puts what the conversation used since its last end into `report`, the
    /// end of a turn. One that never got to Claude Code used nothing. Saved
    /// before it goes out: a worker killed right after tells too little then,
    /// never the same twice.
    pub(crate) async fn report_spent(self: &Arc<Self>, id: &str, report: &mut Value) {
        if report["undelivered"] == true {
            return;
        }
        let spent = self.with(id, |s| std::mem::take(&mut s.spent));
        if let Some(usage) = spent.and_then(|spent| spent.report()) {
            report["usage"] = usage;
            let _ = self.save_now().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sess::{Sess, Turn};
    use crate::cli::worker::slug_for;
    use crate::cli::worker::tests_support::{calls, record_calls, worker};

    const CWD: &str = "/home/me/app";
    const UUID: &str = "11111111-2222-3333-4444-555555555555";

    /// A line of the answer `id`: `output` tokens, and always 10 in, 200 read
    /// from the cache and 30 written to it.
    fn answer(id: &str, at: u32, model: &str, output: u64) -> Value {
        json!({
            "type": "assistant", "uuid": format!("{id}-{at}"),
            "timestamp": format!("2026-12-29T12:00:{at:02}.000Z"),
            "message": {
                "id": id, "role": "assistant", "model": model,
                "content": [{ "type": "text", "text": "Done." }],
                "usage": {
                    "input_tokens": 10, "output_tokens": output,
                    "cache_read_input_tokens": 200, "cache_creation_input_tokens": 30,
                },
            },
        })
    }

    fn write(dir: &std::path::Path, lines: &[Value]) {
        use std::io::Write;
        let folder = dir.join("claude-config/projects").join(slug_for(CWD));
        std::fs::create_dir_all(&folder).unwrap();
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join(format!("{UUID}.jsonl")))
            .unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
    }

    fn conversation(dir: &std::path::Path) -> Arc<Worker> {
        write(dir, &[]);
        let w = worker(dir);
        let mut s = Sess::new("c1", CWD);
        s.claude_session_id = Some(UUID.into());
        s.started = true;
        w.world().sessions.insert("c1".into(), s);
        record_calls(&w);
        w
    }

    /// Reads what is new in the transcript, during a turn.
    async fn reads(w: &Arc<Worker>) {
        w.with("c1", |s| {
            let mut turn = Turn::new("t0", 1);
            turn.prompt_seen = true;
            s.turn = Some(turn);
        });
        assert!(w.poll_session("c1").await);
    }

    /// The `usage` with which the turn `turn` ends now.
    async fn ends(w: &Arc<Worker>, turn: &str) -> Value {
        w.with("c1", |s| s.turn = Some(Turn::new(turn, 1)));
        w.end_turn("c1", "completed", json!({}), false).await;
        let reports = calls(w).into_iter().filter(|(function, payload)| {
            function == "harness::turn::report" && payload["turn_id"] == turn
        });
        let reports: Vec<Value> = reports.map(|(_, payload)| payload).collect();
        assert_eq!(reports.len(), 1, "{reports:?}");
        reports[0]["usage"].clone()
    }

    fn sum(answers: u64, output: u64) -> Value {
        json!({
            "input": 10 * answers, "output": output, "cache_read": 200 * answers,
            "cache_write": 30 * answers, "model": "claude-opus-5-6",
        })
    }

    // Prevents: an answer counted once for each of its lines, and one counted
    // for two turns.
    #[tokio::test]
    async fn a_turns_end_says_what_its_answers_used_each_once() {
        let dir = tempfile::tempdir().unwrap();
        let w = conversation(dir.path());
        let model = "claude-opus-5-6";
        let mut thinks = answer("m1", 1, model, 5);
        thinks["message"]["content"] = json!([{ "type": "thinking", "thinking": "" }]);
        let mut failed = answer("m3", 5, "<synthetic>", 0);
        failed["isApiErrorMessage"] = json!(true);
        write(
            dir.path(),
            &[
                thinks,
                answer("m1", 2, model, 5),
                answer("m1", 3, model, 5),
                answer("m2", 4, model, 7),
            ],
        );
        reads(&w).await;
        assert_eq!(ends(&w, "t1").await, sum(2, 12));
        assert_eq!(ends(&w, "t2").await, Value::Null, "nothing since");

        write(
            dir.path(),
            &[failed, answer("m4", 6, "claude-haiku-5-5", 1)],
        );
        write(dir.path(), &[answer("m5", 7, model, 2)]);
        reads(&w).await;
        let mut two = sum(2, 3);
        two.as_object_mut().unwrap().remove("model");
        assert_eq!(ends(&w, "t3").await, two, "two models: none is named");
    }

    // Prevents: a sub-agent's tokens in no turn, though they are often the
    // most of it; also one that writes on after the turn that started it.
    #[tokio::test]
    async fn a_sub_agents_answers_count_for_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let w = conversation(dir.path());
        let child = w.new_child("c1", "a1", "sub-1").expect("a child");
        let model = "claude-opus-5-6";
        w.count_spent("c1", &answer("m1", 1, model, 1));
        w.count_spent(&child, &answer("s1", 2, model, 20));
        w.count_spent(&child, &answer("s1", 3, model, 20));
        w.count_spent("c1", &answer("m1", 3, model, 1));
        assert_eq!(ends(&w, "t1").await, sum(2, 21));
        w.count_spent(&child, &answer("s2", 4, model, 300));
        assert_eq!(ends(&w, "t2").await, sum(1, 300));
    }

    // Prevents: what Claude Code used while the worker was replaced in nobody's
    // count, or what was counted before it counted again.
    #[tokio::test]
    async fn a_restart_counts_what_was_written_meanwhile_once() {
        let dir = tempfile::tempdir().unwrap();
        let w = conversation(dir.path());
        let model = "claude-opus-5-6";
        write(
            dir.path(),
            &[answer("m1", 1, model, 5), answer("m2", 2, model, 7)],
        );
        reads(&w).await;
        w.save_state();
        w.flush_state().await;
        // The rest of the last answer, and a new one.
        write(
            dir.path(),
            &[answer("m2", 3, model, 7), answer("m3", 4, model, 9)],
        );
        let again = worker(dir.path());
        again.load_state().await;
        record_calls(&again);
        write(dir.path(), &[answer("m3", 5, model, 9)]);
        reads(&again).await;
        assert_eq!(ends(&again, "t1").await, sum(3, 21));
    }

    // Prevents: a sum told twice, by a worker killed right after a report, and
    // an answer lost that began a few seconds before the line saved last.
    #[tokio::test]
    async fn a_killed_worker_tells_nothing_twice_and_loses_no_answer() {
        let dir = tempfile::tempdir().unwrap();
        let w = conversation(dir.path());
        let model = "claude-opus-5-6";
        write(dir.path(), &[answer("m1", 9, model, 5)]);
        reads(&w).await;
        w.save_now().await.unwrap();
        assert_eq!(ends(&w, "t1").await, sum(1, 5));
        // No more is saved: the next worker finds the disk as it is now. The
        // line that comes next is older than the last one read.
        write(dir.path(), &[answer("m2", 6, model, 7)]);
        let next = worker(dir.path());
        next.load_state().await;
        record_calls(&next);
        assert_eq!(ends(&next, "t2").await, sum(1, 7));
        assert_eq!(ends(&next, "t3").await, Value::Null);
    }

    // Prevents: what a sub-agent used while the worker was away in no turn.
    #[tokio::test]
    async fn a_sub_agent_that_wrote_meanwhile_is_counted_once() {
        let dir = tempfile::tempdir().unwrap();
        let w = conversation(dir.path());
        let child = w.new_child("c1", "a1", "sub-1").expect("a child");
        let file = w.with(&child, |c| c.file.clone()).flatten().unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let model = "claude-opus-5-6";
        let line = |id: &str, at: u32| {
            let mut line = answer(id, at, model, 20);
            line["isSidechain"] = json!(true);
            format!("{line}\n")
        };
        std::fs::write(&file, line("s1", 1)).unwrap();
        w.with(&child, |c| c.ready = true);
        assert!(w.poll_session(&child).await);
        w.save_now().await.unwrap();
        std::fs::write(&file, line("s1", 1) + &line("s1", 2) + &line("s2", 3)).unwrap();
        let next = worker(dir.path());
        next.load_state().await;
        record_calls(&next);
        assert_eq!(ends(&next, "t1").await, sum(2, 40));
    }

    // Prevents: a message that never got to Claude Code charged for what was
    // used before it.
    #[tokio::test]
    async fn a_turn_that_never_ran_leaves_the_sum_to_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let w = conversation(dir.path());
        w.count_spent("c1", &answer("m1", 1, "claude-opus-5-6", 5));
        let mut never = json!({ "undelivered": true });
        w.report_spent("c1", &mut never).await;
        assert!(never.get("usage").is_none());
        assert_eq!(ends(&w, "t1").await, sum(1, 5));
    }
}
