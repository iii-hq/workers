//! What Codex does in a turn, as the ACP v2 updates the rest of the worker
//! reads: text, thinking, commands with their output, changed files with
//! their lines, tools, the plan and the context window. Pure: each event of
//! the app server gives the updates it stands for.

use std::collections::{BTreeMap, HashMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::ask::script_of;
use super::spent::Spent;
use crate::history::strip_iii;

/// The items of one chat's turn, and what its thread used.
#[derive(Debug, Default)]
pub struct Items {
    /// Messages and thoughts whose text came piece by piece.
    streamed: HashSet<String>,
    /// How much of a command's output came piece by piece, in bytes.
    printed: HashMap<String, usize>,
    /// Calls shown and not ended, by the order of their ids; Codex leaves
    /// some open when a turn ends.
    open: BTreeMap<String, bool>,
    /// Each open call to an MCP server: which, and with what.
    servers: HashMap<String, (String, Value)>,
    /// The files of a change, for the question about it.
    changes: HashMap<String, Value>,
    /// Codex reviews: what the reviewer says is a form for Codex, which then
    /// says it in words.
    reviews: bool,
    /// Calls that were closed with their turn: a command among them that ends
    /// later is no new one.
    closed: HashSet<String>,
    spent: Spent,
    /// The thread worked before this process, and Codex didn't say what it
    /// used: its next count can be its last call told again.
    older: bool,
}

fn text(text: &str) -> Value {
    json!({"type": "content", "content": {"type": "text", "text": text}})
}

fn call(id: &str, title: &str, kind: &str, input: Value) -> Value {
    json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": id,
        "title": title,
        "kind": kind,
        "status": "in_progress",
        "rawInput": input,
    })
}

fn ended(id: &str, failed: bool, content: Vec<Value>) -> Value {
    let mut update = json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": id,
        "status": if failed { "failed" } else { "completed" },
    });
    if !content.is_empty() {
        update["content"] = json!(content);
    }
    update
}

fn chunk(kind: &str, id: &str, text: &str) -> Value {
    json!({"sessionUpdate": kind, "messageId": id, "content": {"type": "text", "text": text}})
}

const SAID: &str = "agent_message_chunk";
/// The person's own message, as Codex takes it in: what it says next is an
/// answer to it, and goes below it.
const TAKEN_IN: &str = "user_message_chunk";
const THOUGHT: &str = "agent_thought_chunk";
/// Items no call of the model's made.
const NO_CALL: [&str; 3] = ["userMessage", "contextCompaction", "subAgentActivity"];

impl Items {
    /// Of a sub-agent from before this process.
    pub fn older() -> Self {
        Items {
            older: true,
            ..Items::default()
        }
    }

    /// The updates for one notification of its thread; none for
    /// one that shows nothing.
    pub fn event(&mut self, method: &str, params: &Value) -> Vec<Value> {
        let id = params["itemId"].as_str().unwrap_or_default();
        let delta = params["delta"].as_str().unwrap_or_default();
        match method {
            "item/started" => {
                let kind = params["item"]["type"].as_str().unwrap_or_default();
                if self.older && !NO_CALL.contains(&kind) {
                    self.spent.began();
                }
                self.started(&params["item"])
            }
            "item/completed" => self.completed(&params["item"]),
            "item/agentMessage/delta" if self.reviews => vec![],
            "item/agentMessage/delta" => {
                self.streamed.insert(id.into());
                vec![chunk(SAID, id, delta)]
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.streamed.insert(id.into());
                vec![chunk(THOUGHT, id, delta)]
            }
            "item/reasoning/summaryPartAdded" if params["summaryIndex"] != 0 => {
                vec![chunk(THOUGHT, id, "\n\n")]
            }
            "item/commandExecution/outputDelta" if self.open.contains_key(id) => {
                *self.printed.entry(id.into()).or_default() += delta.len();
                vec![json!({
                    "sessionUpdate": "terminal_output_chunk",
                    "terminalId": id,
                    "data": STANDARD.encode(delta),
                })]
            }
            "item/fileChange/patchUpdated" if self.open.contains_key(id) => {
                vec![self.changed(id, &params["changes"])]
            }
            "turn/plan/updated" => vec![plan(&params["plan"])],
            "turn/started" if !self.older => {
                self.spent.began();
                vec![]
            }
            "thread/tokenUsage/updated" => {
                let told = &params["tokenUsage"];
                let call = self.spent.call(told).into_iter();
                call.chain(usage(told)).collect()
            }
            "warning" | "guardianWarning" => notice(&params["message"], &Value::Null),
            "configWarning" => notice(&params["summary"], &params["details"]),
            _ => vec![],
        }
    }

    /// The tool call `id` as it was shown, for the question about it.
    pub fn call(&self, id: &str) -> Option<Value> {
        self.changes.get(id).cloned()
    }

    /// Whether the chat shows an open call of the MCP server `server` with
    /// the arguments `given`.
    pub fn calls(&self, server: &str, given: &Value) -> bool {
        let mut calls = self.servers.iter();
        calls
            .any(|(id, (name, with))| name == server && with == given && self.open.contains_key(id))
    }

    /// The turn ended: closes what Codex left open. A command that still runs
    /// then goes on in the background when the turn itself was not `cut`.
    pub fn finish(&mut self, cut: bool) -> Vec<Value> {
        let open = std::mem::take(&mut self.open);
        let mut out = Vec::new();
        for (id, is_command) in open {
            if is_command {
                out.push(terminal(&id, &Value::Null, None));
            }
            let said = match (is_command, cut) {
                (true, false) if !self.printed.contains_key(&id) => {
                    vec![text("It still runs in the background.")]
                }
                _ => vec![],
            };
            out.push(ended(&id, cut, said));
            self.closed.insert(id);
        }
        *self = Items {
            closed: std::mem::take(&mut self.closed),
            spent: std::mem::take(&mut self.spent),
            older: self.older,
            ..Items::default()
        };
        out
    }

    fn started(&mut self, item: &Value) -> Vec<Value> {
        if item["type"] == "userMessage" {
            let id = item["id"].as_str().unwrap_or_default();
            let texts = item["content"].as_array().into_iter().flatten();
            let texts: Vec<&str> = texts.filter_map(|part| part["text"].as_str()).collect();
            return vec![chunk(TAKEN_IN, id, &texts.join("\n"))];
        }
        self.reviews |= item["type"] == "enteredReviewMode";
        let Some((id, shown)) = self.shown(item) else {
            return vec![];
        };
        if let Some(server) = item["server"].as_str() {
            let call = (server.to_string(), item["arguments"].clone());
            self.servers.insert(id.clone(), call);
        }
        self.open.insert(id, item["type"] == "commandExecution");
        vec![shown]
    }

    /// One item of a stored turn, whole. A message of nothing but pictures only
    /// ends the reply before it; a call without an end stays open for `finish`.
    pub fn stored(&mut self, item: &Value) -> Vec<Value> {
        if item["type"] != "userMessage" {
            return match item["status"].as_str() {
                Some("inProgress") => self.started(item),
                _ => self.completed(item),
            };
        }
        let id = item["id"].as_str().unwrap_or_default();
        let parts = item["content"].as_array().into_iter().flatten();
        // Without what iii put beside the person's words.
        let texts = parts.clone().filter_map(|part| part["text"].as_str());
        let texts = texts.map(strip_iii).filter(|text| !text.trim().is_empty());
        let said = texts.collect::<Vec<_>>().join("\n\n");
        // A skill or a file picked without a word.
        let named: Vec<&str> = parts.clone().filter_map(|p| p["name"].as_str()).collect();
        match () {
            () if !said.is_empty() => vec![chunk(TAKEN_IN, id, &said)],
            () if !named.is_empty() => vec![chunk(TAKEN_IN, id, &named.join(", "))],
            () if parts.clone().any(|part| part["type"] != "text") => {
                vec![json!({"sessionUpdate": TAKEN_IN,
                "messageId": id, "content": {"type": "image"}})]
            }
            () => vec![],
        }
    }

    /// The call an item stands for as it begins; none for one that is no call.
    fn shown(&mut self, item: &Value) -> Option<(String, Value)> {
        let id = item["id"].as_str()?;
        let shown = match item["type"].as_str()? {
            "commandExecution" => command(id, item),
            "fileChange" => self.changed(id, &item["changes"]),
            "mcpToolCall" => {
                let (server, tool) = (&item["server"], &item["tool"]);
                let title = format!("{}: {}", plain(server), plain(tool));
                call(id, &title, "other", item["arguments"].clone())
            }
            "dynamicToolCall" => {
                let title = plain(&item["tool"]);
                call(id, &title, "other", item["arguments"].clone())
            }
            "webSearch" => {
                let title = search_title(item);
                call(id, &title, "fetch", json!({"query": item["query"]}))
            }
            "imageView" => {
                let path = plain(&item["path"]);
                let mut shown = call(id, &format!("View {path}"), "read", Value::Null);
                shown["locations"] = json!([{ "path": path }]);
                shown
            }
            "imageGeneration" => call(id, "Make a picture", "other", Value::Null),
            "sleep" => {
                let for_ms = item["durationMs"].as_u64().unwrap_or_default();
                call(
                    id,
                    &format!("Sleep for {}", lasting(for_ms)),
                    "other",
                    Value::Null,
                )
            }
            // It has a chat of its own, and a card there with it.
            "collabAgentToolCall" if item["tool"] == "spawnAgent" && item["status"] != "failed" => {
                return None;
            }
            "collabAgentToolCall" => {
                let title = match item["tool"].as_str() {
                    Some("spawnAgent") => "Start a sub-agent".to_string(),
                    Some("wait") => "Wait for its sub-agents".to_string(),
                    tool => format!("Sub-agents: {}", tool.unwrap_or("work")),
                };
                let input = json!({"prompt": item["prompt"], "model": item["model"]});
                call(id, &title, "other", input)
            }
            _ => return None,
        };
        Some((id.to_string(), shown))
    }

    /// The whole call once more at its end: a completion can be the first
    /// this chat hears of it, and says what was not known at the start.
    fn completed(&mut self, item: &Value) -> Vec<Value> {
        let Some(id) = item["id"].as_str().map(str::to_string) else {
            return vec![];
        };
        let failed = matches!(item["status"].as_str(), Some("failed" | "declined"));
        match item["type"].as_str() {
            Some("exitedReviewMode") => self.reviews = false,
            Some("agentMessage") if self.reviews => return vec![],
            Some("agentMessage" | "plan") => {
                let said = item["text"].as_str().filter(|text| !text.is_empty());
                let whole = said.filter(|_| !self.streamed.remove(&id));
                return whole
                    .map(|text| chunk(SAID, &id, text))
                    .into_iter()
                    .collect();
            }
            Some("reasoning") => {
                let parts = [&item["summary"], &item["content"]];
                let parts = parts.into_iter().flat_map(|part| part.as_array());
                let parts: Vec<&str> = parts.flatten().filter_map(Value::as_str).collect();
                let whole = !self.streamed.remove(&id) && !parts.is_empty();
                return whole
                    .then(|| chunk(THOUGHT, &id, &parts.join("\n\n")))
                    .into_iter()
                    .collect();
            }
            Some("contextCompaction") => {
                return vec![json!({"sessionUpdate": "compaction_update",
                    "compactionId": id, "status": "completed"})];
            }
            _ => {}
        }
        if self.closed.remove(&id) {
            return vec![];
        }
        let known = self.open.remove(&id).is_some();
        self.servers.remove(&id);
        let Some((_, mut shown)) = self.shown(item) else {
            return vec![];
        };
        self.changes.remove(&id);
        let mut out = Vec::new();
        if item["type"] == "commandExecution" {
            if !known {
                out.push(shown);
            }
            let whole = item["aggregatedOutput"].as_str();
            // The first of it can be missing among the pieces (tried with
            // 0.179.0). Of a very long one the end holds less than they did.
            let printed = self.printed.remove(&id).unwrap_or_default();
            let whole = whole.filter(|whole| whole.len() >= printed);
            out.push(terminal(&id, &item["exitCode"], whole));
            let declined = item["status"] == "declined";
            let said = declined.then(|| text("It was not run."));
            out.push(ended(&id, failed, said.into_iter().collect()));
            return out;
        }
        shown["status"] = json!(if failed { "failed" } else { "completed" });
        let said = results(item);
        if !said.is_empty() {
            shown["content"] = json!(said);
        }
        out.push(shown);
        out
    }

    /// A change of files: their paths, for whoever decides by them, and the
    /// lines themselves.
    fn changed(&mut self, id: &str, changes: &Value) -> Value {
        let changes: Vec<&Value> = changes.as_array().into_iter().flatten().collect();
        let mut paths = Vec::new();
        let mut content = Vec::new();
        for change in &changes {
            let kind = &change["kind"];
            let moved = kind["move_path"].as_str();
            let from = &change["path"];
            let to = moved.map_or_else(|| from.clone(), |to| json!(to));
            paths.push(json!({ "path": to }));
            let mut entry = json!({ "path": to });
            if moved.is_some() {
                paths.push(json!({ "path": from }));
                entry["oldPath"] = from.clone();
            }
            content.push(json!({"type": "diff", "changes": [entry]}));
            let lines = lines_of(change);
            if !lines.is_empty() {
                content.push(text(&lines));
            }
        }
        let title = match changes.as_slice() {
            [one] => {
                let verb = match one["kind"]["type"].as_str() {
                    Some("add") => "Create",
                    Some("delete") => "Delete",
                    _ => "Edit",
                };
                format!("{verb} {}", name_of(&one["path"]))
            }
            many => format!("Edit {} files", many.len()),
        };
        let mut shown = call(id, &title, "edit", Value::Null);
        shown["locations"] = json!(paths);
        shown["content"] = json!(content);
        let mut kept = shown.clone();
        if let Some(kept) = kept.as_object_mut() {
            kept.retain(|key, _| ["title", "locations", "content"].contains(&key.as_str()));
        }
        self.changes.insert(id.into(), kept);
        shown
    }
}

fn command(id: &str, item: &Value) -> Value {
    let script = script_of(item["command"].as_str().unwrap_or_default());
    let actions = item["commandActions"].as_array();
    let actions: Vec<&Value> = actions.into_iter().flatten().collect();
    // Only a command that does nothing else is a read or a search.
    let all = |kinds: &[&str]| {
        let kind = |action: &&Value| kinds.contains(&action["type"].as_str().unwrap_or_default());
        !actions.is_empty() && actions.iter().all(kind)
    };
    let kind = match () {
        () if all(&["read"]) => "read",
        () if all(&["read", "search", "listFiles"]) => "search",
        () => "execute",
    };
    let paths = actions.iter().filter_map(|action| action["path"].as_str());
    let paths: Vec<Value> = paths.map(|path| json!({ "path": path })).collect();
    let input = json!({"command": script, "cwd": item["cwd"]});
    let mut shown = call(id, &script, kind, input);
    if !paths.is_empty() {
        shown["locations"] = json!(paths);
    }
    shown["content"] = json!([{"type": "terminal", "terminalId": id}]);
    shown
}

/// A command's end, with its `whole` output in place of the pieces.
fn terminal(id: &str, code: &Value, whole: Option<&str>) -> Value {
    let mut update = json!({
        "sessionUpdate": "terminal_update",
        "terminalId": id,
        "exitStatus": {"exitCode": code},
    });
    if let Some(whole) = whole {
        update["output"] = json!({ "data": STANDARD.encode(whole) });
    }
    update
}

/// The changed lines as a diff shows them. Codex gives a new or a deleted
/// file as its bare text.
fn lines_of(change: &Value) -> String {
    let diff = change["diff"].as_str().unwrap_or_default();
    let marked = |mark: char| {
        let lines = diff.lines().map(|line| format!("{mark}{line}"));
        lines.collect::<Vec<_>>().join("\n")
    };
    match change["kind"]["type"].as_str() {
        Some("add") => marked('+'),
        Some("delete") => marked('-'),
        _ => {
            // The path says it already.
            let moved = change["kind"]["move_path"].as_str();
            let said = moved.map(|to| format!("\n\nMoved to: {to}"));
            let diff = said.and_then(|said| diff.strip_suffix(said.as_str()));
            let diff = diff.unwrap_or(change["diff"].as_str().unwrap_or_default());
            diff.trim_end().to_string()
        }
    }
}

/// What a tool gave back.
fn results(item: &Value) -> Vec<Value> {
    if let Some(error) = item["error"]["message"].as_str() {
        return vec![text(error)];
    }
    if let Some(data) = item["result"].as_str().filter(|data| !data.is_empty()) {
        return vec![picture("image/png", data)];
    }
    let given = [&item["result"]["content"], &item["contentItems"]];
    let given = given.into_iter().filter_map(Value::as_array).flatten();
    given
        .map(|part| match part["type"].as_str() {
            Some("text" | "inputText") => text(part["text"].as_str().unwrap_or_default()),
            Some("image") => picture(
                part["mimeType"].as_str().unwrap_or("image/png"),
                part["data"].as_str().unwrap_or_default(),
            ),
            _ => text(&part.to_string()),
        })
        .collect()
}

fn picture(mime: &str, data: &str) -> Value {
    json!({"type": "content", "content": {"type": "image", "mimeType": mime, "data": data}})
}

fn plan(steps: &Value) -> Value {
    let steps = steps.as_array().into_iter().flatten();
    let entries: Vec<Value> = steps
        .map(|step| {
            let status = match step["status"].as_str() {
                Some("inProgress") => "in_progress",
                Some("completed") => "completed",
                _ => "pending",
            };
            json!({"content": step["step"], "status": status, "priority": "medium"})
        })
        .collect();
    json!({"sessionUpdate": "plan_update", "plan": {"type": "items", "entries": entries}})
}

/// How full the context is: what the last request held, not the turn's sum.
fn usage(usage: &Value) -> Option<Value> {
    let used = usage["last"]["totalTokens"].as_u64()?;
    let size = usage["modelContextWindow"].as_u64()?;
    Some(json!({"sessionUpdate": "usage_update", "used": used, "size": size}))
}

fn notice(title: &Value, more: &Value) -> Vec<Value> {
    let Some(title) = title.as_str().filter(|title| !title.trim().is_empty()) else {
        return vec![];
    };
    let mut notice = json!({"sessionUpdate": "notice", "severity": "warning", "title": title});
    if let Some(more) = more.as_str() {
        notice["description"] = json!(more);
    }
    vec![notice]
}

fn search_title(item: &Value) -> String {
    let action = &item["action"];
    match action["url"].as_str() {
        Some(url) => format!("Open {url}"),
        None => {
            let query = (action["query"].as_str()).or(item["query"].as_str());
            match query.filter(|query| !query.is_empty()) {
                Some(query) => format!("Search the web for {query}"),
                None => "Search the web".into(),
            }
        }
    }
}

fn plain(value: &Value) -> String {
    match value.as_str() {
        Some(text) => text.to_string(),
        None => value.to_string(),
    }
}

/// The file's name without its folders.
fn name_of(path: &Value) -> String {
    let path = plain(path);
    let name = path.rsplit(['/', '\\']).next().map(str::to_string);
    name.filter(|name| !name.is_empty()).unwrap_or(path)
}

/// `90 s`, `5 min` or `2 h 30 min`.
fn lasting(ms: u64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0 | 1) => format!("{} s", ms / 1000),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A chat as Codex 0.179.0 told it, line by line: `part` begins a turn,
    /// `call` is the answer to a request of this worker's.
    pub(crate) fn recording() -> Vec<Value> {
        let lines = include_str!("../../tests/fixtures/codex/chat-0.179.0.jsonl").lines();
        lines
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// The notifications of the turn `part`.
    pub(crate) fn turn(part: &str) -> Vec<Value> {
        let lines = recording().into_iter();
        let lines = lines.skip_while(|line| line["part"] != part).skip(1);
        let lines = lines.take_while(|line| line.get("part").is_none());
        lines.filter(|line| line.get("method").is_some()).collect()
    }

    /// The params of each recorded request `method`.
    pub(crate) fn recorded_requests(method: &str) -> Vec<Value> {
        let lines = recording().into_iter();
        let asked = lines.filter(|line| line["method"] == method);
        asked.map(|line| line["params"].clone()).collect()
    }

    fn shown(part: &str) -> Vec<Value> {
        let mut items = Items::default();
        let events = turn(part);
        let updates = events.iter();
        let updates = updates.flat_map(|line| {
            let method = line["method"].as_str().unwrap();
            items.event(method, &line["params"])
        });
        // Codex warns in each turn that it doesn't know the made-up model.
        let kept = |update: &Value| {
            !["token_usage", "usage_update", "notice", TAKEN_IN]
                .contains(&update["sessionUpdate"].as_str().unwrap())
        };
        updates.filter(kept).collect()
    }

    fn said(updates: &[Value], kind: &str) -> String {
        let of_kind = updates.iter().filter(|u| u["sessionUpdate"] == kind);
        let texts = of_kind.filter_map(|u| u["content"]["text"].as_str());
        texts.collect()
    }

    #[test]
    fn text_and_thinking_come_once() {
        assert_eq!(said(&shown("think and say"), THOUGHT), "Looking around");
        assert_eq!(said(&shown("a command"), SAID), "done");
        // Never streamed: the end brings it.
        let mut items = Items::default();
        let item = json!({"type": "agentMessage", "id": "m", "text": "All of it"});
        let updates = items.event("item/completed", &json!({ "item": item }));
        assert_eq!(said(&updates, SAID), "All of it");
        let empty = json!({"type": "agentMessage", "id": "n", "text": ""});
        assert!(
            items
                .event("item/completed", &json!({ "item": empty }))
                .is_empty()
        );
    }

    #[test]
    fn a_command_shows_its_script_its_output_and_how_it_ended() {
        for (part, output, code, status) in [
            ("a command", "one\ntwo\n", 0, "completed"),
            ("a command that fails", "bad\n", 3, "failed"),
        ] {
            let updates = shown(part);
            let begun = &updates[0];
            assert!(
                begun["title"].as_str().unwrap().starts_with("echo "),
                "{begun}"
            );
            assert_eq!(
                (&begun["kind"], &begun["status"]),
                (&json!("execute"), &json!("in_progress"))
            );
            assert_eq!(begun["content"][0]["terminalId"], begun["toolCallId"]);
            let exit = updates
                .iter()
                .find(|u| u["sessionUpdate"] == "terminal_update");
            let exit = exit.unwrap();
            assert_eq!(exit["exitStatus"]["exitCode"], code);
            let printed: Vec<u8> = (updates.iter())
                .filter_map(|u| u["data"].as_str().or(u["output"]["data"].as_str()))
                .flat_map(|data| STANDARD.decode(data).unwrap())
                .collect();
            assert_eq!(String::from_utf8(printed).unwrap(), output);
            let ended = updates
                .iter()
                .rfind(|u| u["toolCallId"] == begun["toolCallId"]);
            assert_eq!(ended.unwrap()["status"], status);
        }
    }

    /// Prevents: a command whose first lines are missing for good.
    #[test]
    fn the_whole_output_at_the_end_takes_the_place_of_the_pieces() {
        let mut items = Items::default();
        let mut item = json!({"type": "commandExecution", "id": "c", "command": "count"});
        items.event("item/started", &json!({ "item": item }));
        items.event(
            "item/commandExecution/outputDelta",
            &json!({"itemId": "c", "delta": "2\n3\n"}),
        );
        for (whole, sent) in [("1\n2\n3\n", true), ("cut", false)] {
            let mut items = Items {
                printed: items.printed.clone(),
                open: items.open.clone(),
                ..Items::default()
            };
            item["aggregatedOutput"] = json!(whole);
            let updates = items.event("item/completed", &json!({ "item": item }));
            assert_eq!(updates[0].get("output").is_some(), sent, "{whole}");
        }
    }

    #[test]
    fn a_command_the_person_refused_failed_and_says_so() {
        let updates = shown("a command declined");
        let ended = updates
            .iter()
            .rfind(|u| u["sessionUpdate"] == "tool_call_update");
        let ended = ended.unwrap();
        assert_eq!(ended["status"], "failed");
        assert_eq!(ended["content"][0]["content"]["text"], "It was not run.");
    }

    #[test]
    fn a_command_is_a_read_only_when_it_does_nothing_else() {
        let kind = |types: &[&str]| {
            let actions: Vec<Value> = (types.iter())
                .map(|kind| json!({"type": kind, "path": "/w/a"}))
                .collect();
            let item = json!({"command": "x", "commandActions": actions});
            command("c", &item)["kind"].clone()
        };
        assert_eq!(kind(&["read", "read"]), "read");
        assert_eq!(kind(&["read", "search"]), "search");
        assert_eq!(kind(&["read", "unknown"]), "execute");
        assert_eq!(kind(&[]), "execute");
    }

    #[test]
    fn changed_files_come_with_every_path_and_their_lines() {
        let updates = shown("a new file");
        assert_eq!(updates[0]["title"], "Create made.txt");
        assert_eq!(updates[0]["content"][1]["content"]["text"], "+one\n+two");
        let updates = shown("a changed and moved file");
        let ended = updates
            .iter()
            .rfind(|u| u["sessionUpdate"] == "tool_call_update");
        let ended = ended.unwrap();
        assert_eq!(ended["status"], "completed");
        let paths =
            json!([{"path": "/work/project/moved.txt"}, {"path": "/work/project/made.txt"}]);
        assert_eq!(ended["locations"], paths);
        let change =
            json!({"path": "/work/project/moved.txt", "oldPath": "/work/project/made.txt"});
        assert_eq!(
            ended["content"][0],
            json!({"type": "diff", "changes": [change]})
        );
        let lines = &ended["content"][1]["content"]["text"];
        assert_eq!(*lines, "@@ -1,2 +1,2 @@\n one\n-two\n+three");
    }

    #[test]
    fn the_question_about_a_change_knows_its_files_until_it_ended() {
        let mut items = Items::default();
        for line in turn("a file that asks") {
            let method = line["method"].as_str().unwrap();
            if method == "item/fileChange/requestApproval" {
                let call = items
                    .call(line["params"]["itemId"].as_str().unwrap())
                    .unwrap();
                assert_eq!(
                    call["locations"],
                    json!([{"path": "/work/project/asked.txt"}])
                );
                assert!(call.get("status").is_none());
            }
            items.event(method, &line["params"]);
        }
        assert!(items.changes.is_empty() && items.open.is_empty());
    }

    #[test]
    fn what_codex_leaves_open_is_closed_with_the_turn() {
        let mut items = Items::default();
        for line in turn("stopped in a command") {
            items.event(line["method"].as_str().unwrap(), &line["params"]);
        }
        let closed = items.finish(true);
        assert_eq!(closed[0]["sessionUpdate"], "terminal_update");
        assert_eq!(closed[1]["status"], "failed");
        assert!(items.finish(true).is_empty());

        let item = json!({"type": "commandExecution", "id": "c", "command": "server"});
        items.event("item/started", &json!({ "item": item }));
        let closed = items.finish(false);
        assert_eq!(closed[1]["status"], "completed");
        let text = &closed[1]["content"][0]["content"]["text"];
        assert_eq!(*text, "It still runs in the background.");
        // Its later output and its end belong to no open call.
        let late = json!({"itemId": "c", "delta": "x"});
        assert!(
            items
                .event("item/commandExecution/outputDelta", &late)
                .is_empty()
        );
        let end =
            json!({"type": "commandExecution", "id": "c", "command": "server", "status": "failed"});
        let end = json!({ "item": end });
        assert_eq!(items.event("item/completed", &end), Vec::<Value>::new());
    }

    #[test]
    fn tools_searches_plans_and_warnings_are_shown() {
        let mut items = Items::default();
        let mut ended = |item: Value| items.event("item/completed", &json!({ "item": item }));
        let content = json!([{"type": "text", "text": "found"}, {"type": "image", "data": "QQ==", "mimeType": "image/gif"}]);
        let tool = ended(
            json!({"type": "mcpToolCall", "id": "t", "server": "docs", "tool": "find",
            "status": "completed", "arguments": {"q": 1}, "result": {"content": content}}),
        );
        assert_eq!(tool[0]["title"], "docs: find");
        assert_eq!(tool[0]["content"][0]["content"]["text"], "found");
        assert_eq!(tool[0]["content"][1]["content"]["mimeType"], "image/gif");
        let failed = ended(
            json!({"type": "mcpToolCall", "id": "u", "server": "docs", "tool": "find",
            "status": "failed", "error": {"message": "no such page"}}),
        );
        assert_eq!(failed[0]["status"], "failed");
        assert_eq!(failed[0]["content"][0]["content"]["text"], "no such page");
        let search = ended(json!({"type": "webSearch", "id": "s", "query": "rust",
            "action": {"type": "search", "query": "rust"}}));
        assert_eq!(search[0]["title"], "Search the web for rust");
        assert_eq!(
            ended(json!({"type": "madeUp", "id": "x"})),
            Vec::<Value>::new()
        );

        let steps =
            json!([{"step": "A", "status": "inProgress"}, {"step": "B", "status": "pending"}]);
        let plan = items.event("turn/plan/updated", &json!({ "plan": steps }));
        assert_eq!(plan[0]["plan"]["entries"][0]["status"], "in_progress");
        let warning = json!({"summary": "Odd setting", "details": "Line 3"});
        let warned = items.event("configWarning", &warning);
        assert_eq!(warned[0]["description"], "Line 3");
        assert_eq!(items.event("made/up", &json!({})), Vec::<Value>::new());
    }

    #[test]
    fn the_context_is_what_the_last_request_held() {
        let used = turn("a command").into_iter();
        let used = used.filter(|line| line["method"] == "thread/tokenUsage/updated");
        let mut items = Items::default();
        for line in used {
            let update = items.event("thread/tokenUsage/updated", &line["params"]);
            let update = update.last().unwrap();
            assert_eq!(
                (&update["used"], &update["size"]),
                (&json!(20), &json!(258_400))
            );
        }
        let unknown =
            json!({"tokenUsage": {"last": {"totalTokens": 5}, "modelContextWindow": null}});
        assert!(
            items
                .event("thread/tokenUsage/updated", &unknown)
                .is_empty()
        );
    }

    #[test]
    fn a_threads_calls_are_counted_from_turn_to_turn() {
        let of_calls = |items: &mut Items, total: u64| {
            let count = json!({"totalTokens": total, "inputTokens": total, "outputTokens": 0});
            let told = json!({"tokenUsage": {"total": count, "last": count}});
            let updates = items.event("thread/tokenUsage/updated", &told);
            // Told without a window's size too.
            let used = |update: &Value| update["usage"]["inputTokens"].as_u64();
            updates.first().and_then(used)
        };
        let mut items = Items::default();
        assert_eq!(of_calls(&mut items, 10), None);
        items.event("turn/started", &json!({}));
        assert_eq!(of_calls(&mut items, 30), Some(20));
        items.finish(false);
        assert_eq!(of_calls(&mut items, 30), None);
        assert_eq!(of_calls(&mut items, 60), Some(30));
    }

    #[test]
    fn a_sleep_says_how_long() {
        for (ms, words) in [
            (45_000, "45 s"),
            (90_000, "90 s"),
            (300_000, "5 min"),
            (7_200_000, "2 h"),
            (43_260_000, "12 h 1 min"),
        ] {
            assert_eq!(lasting(ms), words);
        }
    }
}
