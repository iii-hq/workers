//! The earlier messages of a Claude Code session, read whole from its
//! transcript, for a conversation that continues it (`adopt.rs`). They are
//! drawn as the ones mirrored live (`mirror.rs`), so a session that began in
//! a terminal reads as one that began in the Chat.
//!
//! What is read is the conversation as it stands: a transcript also keeps
//! what `/rewind` left behind, on branches nothing leads to any more. Left
//! out: the API errors, the messages of other sessions, and the pictures
//! (`[image]` in a result, nothing in a prompt). Sub-agents have transcripts
//! of their own (`subagents.rs`).

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::Path;

use serde_json::{Value, json};

use crate::cli::background::timestamp_ms;
use crate::cli::chat::{
    code_block, command_text, map_assistant_blocks, plain_text, stop_reason, task_summary,
    user_text,
};
use crate::cli::config::{NS, PROVIDER};
use crate::cli::labels::LabelCtx;
use crate::cli::mirror::{
    TYPED, command_line, command_printed, compacted_line, is_command, is_command_output, is_note,
    result_content,
};

/// How long a title made of the first message may be.
const FIRST_MESSAGE_CHARS: usize = 300;
/// A command's output of one line, at most this long, is a notice (as
/// `Worker::command_output` has it).
const NOTICE_CHARS: usize = 200;

/// One thing the Chat shows of the earlier conversation.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A message, as `session::append-many` takes it.
    Message(Value),
    /// A notice's words.
    Notice(String),
    /// The words of the notice that the conversation was compacted.
    Compacted(String),
}

#[derive(Debug, Default)]
pub struct History {
    pub rows: Vec<Row>,
    /// Call id -> the function id the Chat shows, oldest first.
    pub calls: Vec<(String, String)>,
    /// Where the last whole line read ends.
    pub end: u64,
    /// The person's and Claude's messages in `rows` that have words: one that
    /// only calls functions is not counted.
    pub messages: usize,
    /// The person's first message, on one line.
    pub first_message: Option<String>,
    /// The session the terminal went on in (`/bg` gives it another id), when
    /// nothing was said in this one since.
    pub continued_in: Option<String>,
}

/// What an entry says, before the branch it is on is known.
enum Said {
    Assistant {
        message: String,
        blocks: Vec<Value>,
        calls: Vec<(String, String)>,
        stop: Option<String>,
        model: String,
    },
    /// The results of calls, by call id.
    Results(Vec<Value>),
    User(String),
    Notice(String),
    Compacted(String),
    Printed(String),
}

struct Entry {
    uuid: String,
    parent: Option<String>,
    at: u64,
    said: Option<Said>,
}

/// Reads the transcript `file`. A last line still being written is left for
/// the live reader ([`History::end`]).
pub fn read(file: &Path, ctx: &LabelCtx) -> std::io::Result<History> {
    let mut reader = std::io::BufReader::new(std::fs::File::open(file)?);
    let mut out = History::default();
    let mut entries: Vec<Entry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut line = Vec::new();
    let mut at = 0;
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        if read == 0 || line.last() != Some(&b'\n') {
            break;
        }
        out.end += read as u64;
        let Ok(entry) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if entry["isSidechain"] == true {
            continue;
        }
        let kind = entry["type"].as_str().unwrap_or_default();
        if kind == "continued-in" {
            out.continued_in = entry["continuedInSessionId"].as_str().map(str::to_string);
            continue;
        }
        if !matches!(kind, "user" | "assistant" | "system" | "attachment") {
            continue;
        }
        let Some(uuid) = entry["uuid"].as_str().map(str::to_string) else {
            continue;
        };
        // An old line written again.
        if !seen.insert(uuid.clone()) {
            continue;
        }
        if matches!(kind, "user" | "assistant") {
            out.continued_in = None;
        }
        at = entry["timestamp"]
            .as_str()
            .and_then(timestamp_ms)
            .unwrap_or(at);
        entries.push(Entry {
            uuid,
            // A compaction starts over with no parent, and names the entry
            // it came after.
            parent: entry["parentUuid"]
                .as_str()
                .or(entry["logicalParentUuid"].as_str())
                .map(str::to_string),
            at,
            said: said(kind, &entry, ctx),
        });
    }
    draw(entries, &mut out);
    Ok(out)
}

/// Whether something was said in the transcript `file`, by the person or
/// Claude.
pub fn has_messages(file: &Path) -> bool {
    let Ok(file) = std::fs::File::open(file) else {
        return false;
    };
    std::io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .any(|entry| {
            matches!(entry["type"].as_str(), Some("user" | "assistant"))
                && entry["isSidechain"] != true
        })
}

/// What the session of the transcript `file` began with: the person's first
/// words, or the command they typed before them, once Claude answered it.
pub fn first_prompt(file: &Path) -> Option<String> {
    let ctx = LabelCtx {
        cwd: None,
        home: None,
    };
    let mut command = None;
    std::io::BufReader::new(std::fs::File::open(file).ok()?)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .filter(|entry| entry["isSidechain"] != true)
        .find_map(|entry| match said(entry["type"].as_str()?, &entry, &ctx)? {
            Said::User(text) => Some(text),
            Said::Assistant { blocks, .. } if blocks.iter().any(|b| b["type"] == "text") => {
                command.take()
            }
            Said::Notice(line) => {
                if let Some(typed) = line.strip_prefix(TYPED) {
                    command = Some(typed.to_string());
                }
                None
            }
            _ => None,
        })
        .map(|text| text.chars().take(FIRST_MESSAGE_CHARS).collect())
}

/// What the Chat shows of `entry`, as `mirror.rs` reads it live.
fn said(kind: &str, entry: &Value, ctx: &LabelCtx) -> Option<Said> {
    match kind {
        "assistant" => {
            let m = &entry["message"];
            // Claude Code's own filler, and errors a turn ended on.
            if entry["isApiErrorMessage"] == true || m["model"] == "<synthetic>" {
                return None;
            }
            let (blocks, calls) = map_assistant_blocks(&m["content"], ctx);
            (!blocks.is_empty()).then(|| Said::Assistant {
                message: m["id"]
                    .as_str()
                    .or(entry["uuid"].as_str())
                    .unwrap_or_default()
                    .to_string(),
                blocks,
                calls,
                stop: m["stop_reason"].as_str().map(str::to_string),
                model: m["model"].as_str().unwrap_or("claude").to_string(),
            })
        }
        "user" => said_by_user(entry),
        "attachment" => {
            // A message the person sent while Claude worked.
            let sent = &entry["attachment"];
            let theirs = sent["type"] == "queued_command"
                && sent["commandMode"] == "prompt"
                && sent["origin"]["kind"] == "human";
            let text = user_text(&sent["prompt"]).trim().to_string();
            (theirs && !text.is_empty()).then_some(Said::User(text))
        }
        _ => {
            let text = entry["content"].as_str().unwrap_or_default().trim();
            match entry["subtype"].as_str() {
                Some("compact_boundary") => {
                    Some(Said::Compacted(compacted_line(&entry["compactMetadata"])))
                }
                Some("local_command") if text.contains("<command-name>") => {
                    command_line(text).map(Said::Notice)
                }
                Some("local_command") if text.contains("<local-command-std") => {
                    Some(Said::Printed(command_text(&command_printed(text))))
                }
                _ => None,
            }
        }
    }
}

fn said_by_user(entry: &Value) -> Option<Said> {
    if entry["isMeta"] == true
        || entry["isCompactSummary"] == true
        || entry["isVisibleInTranscriptOnly"] == true
    {
        return None;
    }
    let content = &entry["message"]["content"];
    let results: Vec<Value> = content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "tool_result")
        .cloned()
        .collect();
    if !results.is_empty() {
        return Some(Said::Results(results));
    }
    let text = user_text(content).trim().to_string();
    if text.is_empty() || text.starts_with("[Request interrupted by user") {
        return None;
    }
    // Words somebody sent that look like one of the notes below.
    if entry["origin"]["kind"] == "human" && !is_command(&text) {
        return Some(Said::User(text));
    }
    if is_command(&text) {
        return command_line(&text).map(Said::Notice);
    }
    if is_command_output(&text) {
        return Some(Said::Printed(command_text(&command_printed(&text))));
    }
    if let Some(command) = crate::cli::shell::command(&text) {
        return Some(Said::Notice(format!("Command in the terminal: !{command}")));
    }
    if let Some(printed) = crate::cli::shell::printed(&text) {
        return Some(match printed.is_empty() {
            true => Said::Notice(crate::cli::shell::NOTHING_PRINTED.into()),
            false => Said::Printed(printed),
        });
    }
    if text.starts_with("<task-notification") {
        return Some(Said::Notice(task_summary(&text)));
    }
    (!is_note(&text)).then_some(Said::User(text))
}

/// The entries the last one follows, the one before it in the file standing
/// in for a parent the file does not have.
fn branch(entries: &[Entry]) -> HashSet<usize> {
    let places: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(place, entry)| (entry.uuid.as_str(), place))
        .collect();
    let mut on = HashSet::new();
    let mut next = entries.len().checked_sub(1);
    while let Some(place) = next {
        // A cycle: nothing else leads on.
        if !on.insert(place) {
            break;
        }
        next = entries[place]
            .parent
            .as_deref()
            .and_then(|parent| match places.get(parent) {
                Some(parent) => Some(*parent),
                None => place.checked_sub(1),
            });
    }
    on
}

/// The rows of `entries`, in the file's order. A batch of calls is one line
/// a call, each result on a line that follows its own call: the last line
/// leads to one of them, so a message on the branch has all its lines, and
/// every call its result.
fn draw(entries: Vec<Entry>, out: &mut History) {
    let on = branch(&entries);
    let mut shown: HashSet<String> = HashSet::new();
    for (place, entry) in entries.iter().enumerate() {
        if on.contains(&place)
            && let Some(Said::Assistant { message, .. }) = &entry.said
        {
            shown.insert(message.clone());
        }
    }
    let mut functions: HashMap<String, String> = HashMap::new();
    let mut answered: HashSet<String> = HashSet::new();
    // Where each of Claude's messages is in `rows`.
    let mut messages: HashMap<String, usize> = HashMap::new();
    for (place, entry) in entries.into_iter().enumerate() {
        let here = on.contains(&place);
        match entry.said {
            Some(Said::Assistant {
                message,
                blocks,
                calls,
                stop,
                model,
            }) if shown.contains(&message) => {
                for (call, function) in calls {
                    functions.insert(call.clone(), function.clone());
                    out.calls.push((call, function));
                }
                let row = match messages.get(&message) {
                    Some(row) => *row,
                    None => {
                        messages.insert(message, out.rows.len());
                        out.rows.push(Row::Message(json!({
                            "role": "assistant", "content": [], "stop_reason": "end",
                            "agent": NS, "provider": PROVIDER, "model": model,
                            "timestamp": entry.at,
                        })));
                        out.rows.len() - 1
                    }
                };
                let Some(Row::Message(row)) = out.rows.get_mut(row) else {
                    continue;
                };
                if let Some(content) = row["content"].as_array_mut() {
                    content.extend(blocks);
                }
                let calls = row["content"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|b| b["type"] == "function_call"));
                // A line written before the message ended names no reason.
                let stop = stop.as_deref().or(calls.then_some("tool_use"));
                row["stop_reason"] = json!(stop_reason(stop));
            }
            Some(Said::Results(results)) => {
                for block in results {
                    let call = block["tool_use_id"].as_str().unwrap_or_default();
                    // One of a branch left behind.
                    let Some(function) = functions.get(call) else {
                        continue;
                    };
                    if !answered.insert(call.to_string()) {
                        continue;
                    }
                    out.rows.push(Row::Message(json!({
                        "role": "function_result",
                        "function_call_id": call,
                        "function_id": function,
                        "content": result_content(function, &block),
                        "is_error": block["is_error"] == true,
                        "timestamp": entry.at,
                    })));
                }
            }
            Some(Said::User(text)) if here => {
                if out.first_message.is_none() {
                    let words: Vec<&str> = text.split_whitespace().collect();
                    out.first_message =
                        Some(words.join(" ").chars().take(FIRST_MESSAGE_CHARS).collect());
                }
                out.rows.push(Row::Message(json!({
                    "role": "user",
                    "content": [{ "type": "text", "text": text }],
                    "timestamp": entry.at,
                })));
            }
            Some(Said::Notice(words)) if here => out.rows.push(Row::Notice(words)),
            Some(Said::Compacted(words)) if here => out.rows.push(Row::Compacted(words)),
            Some(Said::Printed(text)) if here => {
                let text = crate::cli::accounts::without_sign_in_words(&text).into_owned();
                if text.is_empty() {
                    continue;
                }
                if !text.contains('\n') && text.chars().count() <= NOTICE_CHARS {
                    out.rows.push(Row::Notice(plain_text(&text)));
                    continue;
                }
                out.rows.push(Row::Message(json!({
                    "role": "assistant",
                    "content": [{ "type": "text", "text": code_block(&text) }],
                    "stop_reason": "end",
                    "agent": NS, "provider": PROVIDER, "model": "claude-code",
                    "timestamp": entry.at,
                })));
            }
            _ => {}
        }
    }
    out.messages = (out.rows.iter())
        .filter(|row| match row {
            Row::Message(message) if message["role"] != "function_result" => message["content"]
                .as_array()
                .is_some_and(|content| content.iter().any(|block| block["type"] == "text")),
            _ => false,
        })
        .count();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_lines(lines: &[Value]) -> History {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t.jsonl");
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&file, text).unwrap();
        read(
            &file,
            &LabelCtx {
                cwd: None,
                home: None,
            },
        )
        .unwrap()
    }

    fn entry(kind: &str, uuid: &str, parent: Option<&str>, message: Value) -> Value {
        json!({
            "type": kind, "uuid": uuid, "parentUuid": parent, "message": message,
            "timestamp": "2026-12-31T04:34:35.191Z",
        })
    }

    fn user(uuid: &str, parent: Option<&str>, text: &str) -> Value {
        entry(
            "user",
            uuid,
            parent,
            json!({ "role": "user", "content": text }),
        )
    }

    fn assistant(uuid: &str, parent: &str, message: &str, blocks: Value) -> Value {
        entry(
            "assistant",
            uuid,
            Some(parent),
            json!({ "id": message, "model": "claude-opus-5-6", "content": blocks }),
        )
    }

    fn bash(id: &str) -> Value {
        json!({ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "ls" } })
    }

    fn result(uuid: &str, parent: &str, call: &str, text: &str) -> Value {
        entry(
            "user",
            uuid,
            Some(parent),
            json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": call, "content": text }] }),
        )
    }

    /// Each row in short: its role and what it says.
    fn short(history: &History) -> Vec<String> {
        history
            .rows
            .iter()
            .map(|row| match row {
                Row::Notice(words) => format!("notice: {words}"),
                Row::Compacted(words) => format!("compacted: {words}"),
                Row::Message(m) => {
                    let said: Vec<String> = m["content"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|b| match b["type"].as_str() {
                            Some("function_call") => {
                                b["arguments"]["function"].as_str().unwrap().to_string()
                            }
                            _ => b["text"].as_str().unwrap().to_string(),
                        })
                        .collect();
                    format!("{}: {}", m["role"].as_str().unwrap(), said.join(" + "))
                }
            })
            .collect()
    }

    // Prevents: an imported conversation that reads otherwise than one the
    // Chat began: calls without their label and function, one message a line.
    #[test]
    fn a_turn_reads_as_it_is_mirrored_live() {
        let h = read_lines(&[
            user("u1", None, "List  the\nfiles"),
            assistant(
                "a1",
                "u1",
                "m1",
                json!([{ "type": "text", "text": "Looking." }]),
            ),
            assistant("a2", "a1", "m1", json!([bash("t1")])),
            result("r1", "a2", "t1", "README.md"),
            assistant(
                "a3",
                "r1",
                "m2",
                json!([{ "type": "text", "text": "One file." }]),
            ),
        ]);
        assert_eq!(
            short(&h),
            [
                "user: List  the\nfiles",
                "assistant: Looking. + claude-code::Bash",
                "function_result: README.md",
                "assistant: One file.",
            ]
        );
        let Row::Message(call) = &h.rows[1] else {
            panic!("a message")
        };
        assert_eq!(call["stop_reason"], "function_call");
        assert_eq!(call["agent"], NS);
        assert_eq!(call["timestamp"], 1_798_691_675_191_u64);
        assert_eq!(h.calls, [("t1".into(), "claude-code::Bash".into())]);
        assert_eq!(h.messages, 3);
        assert_eq!(h.first_message.as_deref(), Some("List the files"));
    }

    // Prevents: an import that says more messages than its list did: one of
    // Claude's that only calls functions is no message to read.
    #[test]
    fn a_message_with_calls_alone_is_not_counted() {
        let h = read_lines(&[
            user("u1", None, "List the files"),
            assistant("a1", "u1", "m1", json!([bash("t1")])),
            result("r1", "a1", "t1", "README.md"),
            assistant(
                "a2",
                "r1",
                "m2",
                json!([{ "type": "text", "text": "One file." }]),
            ),
        ]);
        assert_eq!((h.rows.len(), h.messages), (4, 2));
    }

    // Prevents: a call of a parallel batch shown with no result, since the
    // last line follows only one of them.
    #[test]
    fn a_parallel_batch_keeps_every_call_and_result() {
        let h = read_lines(&[
            user("u1", None, "Both"),
            assistant("a1", "u1", "m1", json!([bash("t1")])),
            assistant("a2", "a1", "m1", json!([bash("t2")])),
            result("r1", "a1", "t1", "one"),
            result("r2", "a2", "t2", "two"),
            assistant(
                "a3",
                "r2",
                "m2",
                json!([{ "type": "text", "text": "Done." }]),
            ),
        ]);
        assert_eq!(
            short(&h),
            [
                "user: Both",
                "assistant: claude-code::Bash + claude-code::Bash",
                "function_result: one",
                "function_result: two",
                "assistant: Done.",
            ]
        );
    }

    // Prevents: what `/rewind` took back shown as part of the conversation.
    #[test]
    fn what_a_rewind_left_behind_is_not_shown() {
        let h = read_lines(&[
            user("u1", None, "First"),
            assistant(
                "a1",
                "u1",
                "m1",
                json!([{ "type": "text", "text": "Yes." }]),
            ),
            user("u2", Some("a1"), "Wrong way"),
            assistant("a2", "u2", "m2", json!([bash("t1")])),
            result("r1", "a2", "t1", "gone"),
            user("u3", Some("a1"), "Right way"),
        ]);
        assert_eq!(
            short(&h),
            ["user: First", "assistant: Yes.", "user: Right way"]
        );
    }

    // Prevents: a compacted session losing all it said before, as its
    // boundary has no parent; and one that names an entry the file lacks.
    #[test]
    fn a_compaction_does_not_cut_the_conversation() {
        for before in ["a1", "missing"] {
            let h = read_lines(&[
                user("u1", None, "First"),
                assistant(
                    "a1",
                    "u1",
                    "m1",
                    json!([{ "type": "text", "text": "Yes." }]),
                ),
                json!({
                    "type": "system", "subtype": "compact_boundary", "uuid": "c1",
                    "parentUuid": null, "logicalParentUuid": before,
                    "compactMetadata": { "trigger": "auto", "preTokens": 100_000, "postTokens": 9_000 },
                }),
                json!({
                    "type": "user", "uuid": "s1", "parentUuid": "c1", "isCompactSummary": true,
                    "message": { "role": "user", "content": "This session is being continued…" },
                }),
                user("u2", Some("s1"), "Go on"),
            ]);
            assert_eq!(
                short(&h),
                [
                    "user: First",
                    "assistant: Yes.",
                    "compacted: Claude Code compacted the conversation on its own (from 100k to 9k tokens).",
                    "user: Go on",
                ],
                "{before}"
            );
        }
    }

    // Prevents: Claude Code's own notes shown as the person's words.
    #[test]
    fn notes_are_not_the_persons_words() {
        let mut meta = user("n1", Some("u1"), "Caveat: …");
        meta["isMeta"] = json!(true);
        let mut queued = entry("attachment", "q1", Some("n6"), Value::Null);
        queued["attachment"] = json!({
            "type": "queued_command", "commandMode": "prompt", "prompt": "And the tests",
            "origin": { "kind": "human" },
        });
        let mut told = entry("attachment", "q2", Some("q1"), Value::Null);
        told["attachment"] = json!({
            "type": "queued_command", "commandMode": "task-notification", "prompt": "<task-notification>",
            "origin": { "kind": "task-notification" },
        });
        let h = read_lines(&[
            user("u1", None, "Start"),
            meta,
            user(
                "n2",
                Some("n1"),
                "<command-name>/model</command-name>\n<command-args>opus</command-args>",
            ),
            user(
                "n3",
                Some("n2"),
                "<local-command-stdout>Set model to Opus</local-command-stdout>",
            ),
            user("n4", Some("n3"), "<bash-input>git status</bash-input>"),
            user(
                "n5",
                Some("n4"),
                "<bash-stdout>clean\ntree</bash-stdout><bash-stderr></bash-stderr>",
            ),
            user("n6", Some("n5"), "[Request interrupted by user]"),
            queued,
            told,
        ]);
        assert_eq!(
            short(&h),
            [
                "user: Start",
                "notice: Command in the terminal: /model opus",
                "notice: Set model to Opus",
                "notice: Command in the terminal: !git status",
                "assistant: ```\nclean\ntree\n```",
                "user: And the tests",
            ]
        );
    }

    // Prevents: a line read half written, then never read again; and a
    // sub-agent's lines in the main conversation.
    #[test]
    fn it_ends_at_the_last_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t.jsonl");
        let mut side = user("s1", Some("u1"), "Sub-agent's");
        side["isSidechain"] = json!(true);
        let whole = format!("{}\n{side}\n", user("u1", None, "Hi"));
        std::fs::write(&file, format!("{whole}{{\"type\":\"assis")).unwrap();
        let ctx = LabelCtx {
            cwd: None,
            home: None,
        };
        let h = read(&file, &ctx).unwrap();
        assert_eq!(h.end, whole.len() as u64);
        assert_eq!(short(&h), ["user: Hi"]);
    }

    // Prevents: a session the terminal went back to (`claude --resume` after
    // a `/bg`) followed to the other one.
    #[test]
    fn a_session_gone_on_with_since_is_not_continued_elsewhere() {
        let moved = json!({ "type": "continued-in", "continuedInSessionId": "s2" });
        let h = read_lines(&[user("u1", None, "Hi"), moved.clone()]);
        assert_eq!(h.continued_in.as_deref(), Some("s2"));
        let h = read_lines(&[
            user("u1", None, "Hi"),
            moved,
            user("u2", Some("u1"), "Back"),
        ]);
        assert_eq!(h.continued_in, None);
    }
}
