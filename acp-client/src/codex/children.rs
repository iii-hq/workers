//! Codex's sub-agents: threads of their own on the same connection, below the
//! chat's. Each is told to the worker by ACP's sub-agents capability, which
//! makes it a chat of its own (see `crate::subagents`).
//!
//! Codex has two kinds. The older names a new thread as the call that starts
//! it ends (`collabAgentToolCall`, `spawnAgent`), the newer by an item of its
//! own (`subAgentActivity`). What a thread says before it is named waits here.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};

use super::bridge::end_of;
use super::items::Items;

/// Updates, each with the session it goes to.
pub type Told = Vec<(String, Value)>;

/// What is kept of threads nobody has named yet; more is dropped.
const MAX_EARLY_THREADS: usize = 16;
const MAX_EARLY_EVENTS: usize = 500;
const NAME_CHARS: usize = 40;

struct Child {
    parent: String,
    /// Where Codex has it in the tree (`/root/a/b`); the older kind has none.
    path: String,
    name: String,
    items: Items,
    /// The turn that runs.
    turn: Option<String>,
    /// What it said last in this turn: its answer to whoever started it.
    said: Option<String>,
}

pub struct Children {
    /// The chat's own thread, which Codex calls `/root`.
    chat: String,
    known: HashMap<String, Child>,
    early: BTreeMap<String, Vec<(String, Value)>>,
}

impl Children {
    pub fn new(chat: &str) -> Self {
        Children {
            chat: chat.into(),
            known: HashMap::new(),
            early: BTreeMap::new(),
        }
    }

    /// An item on the thread `on`, which can name a sub-agent of it.
    pub fn named(&mut self, on: &str, method: &str, item: &Value) -> Told {
        let mut out = Told::new();
        match item["type"].as_str() {
            Some("subAgentActivity") => {
                let Some(thread) = item["agentThreadId"].as_str() else {
                    return out;
                };
                let path = item["agentPath"].as_str().unwrap_or_default();
                // The path's last part is the name its parent gave it.
                let (above, name) = path.rsplit_once('/').unwrap_or_default();
                let started = item["kind"] == "started";
                // One that is only heard of again shows once it works, and
                // whoever tells of it needn't be its parent.
                let parent = match started {
                    true => Some(on.to_string()),
                    false => self.at(above),
                };
                if let Some(parent) = parent {
                    let name = name.replace('_', " ");
                    out.extend(self.add(&parent, thread, path, &name, None, started));
                }
            }
            Some("collabAgentToolCall")
                if method == "item/completed" && item["status"] != "failed" =>
            {
                let started = item["tool"] == "spawnAgent";
                let task = item["prompt"].as_str().filter(|_| started);
                let threads = item["receiverThreadIds"].as_array().into_iter().flatten();
                for thread in threads.filter_map(Value::as_str) {
                    let name = task.unwrap_or_default();
                    out.extend(self.add(on, thread, "", name, task, started));
                }
            }
            _ => {}
        }
        out
    }

    /// The thread at `path` in Codex's tree.
    fn at(&self, path: &str) -> Option<String> {
        if path == "/root" {
            return Some(self.chat.clone());
        }
        let mut known = self.known.iter();
        let found = known.find(|(_, child)| !path.is_empty() && child.path == path);
        found.map(|(thread, _)| thread.clone())
    }

    fn add(
        &mut self,
        parent: &str,
        thread: &str,
        path: &str,
        name: &str,
        task: Option<&str>,
        started: bool,
    ) -> Told {
        if thread == parent || thread == self.chat || self.known.contains_key(thread) {
            return Told::new();
        }
        let child = Child {
            parent: parent.into(),
            path: path.into(),
            name: name_of(name),
            items: match started {
                true => Items::default(),
                false => Items::older(),
            },
            turn: None,
            said: None,
        };
        let mut out = Told::new();
        if started {
            let mut update = child.update(thread, json!({"state": "running"}));
            if let Some(task) = task {
                update["description"] = json!(task);
            }
            out.push((parent.into(), update));
        }
        self.known.insert(thread.into(), child);
        for (method, params) in self.early.remove(thread).unwrap_or_default() {
            out.extend(self.event(thread, &method, &params));
        }
        out
    }

    /// A notification of the thread `thread`, which isn't the chat's.
    pub fn event(&mut self, thread: &str, method: &str, params: &Value) -> Told {
        if !self.known.contains_key(thread) {
            self.keep(thread, method, params);
            return Told::new();
        }
        let item = &params["item"];
        let mut out = self.named(thread, method, item);
        let Some(child) = self.known.get_mut(thread) else {
            return out;
        };
        let parent = child.parent.clone();
        match method {
            "turn/started" => {
                child.items.event(method, params);
                child.turn = params["turn"]["id"].as_str().map(str::to_string);
                child.said = None;
                out.push((parent, child.update(thread, json!({"state": "running"}))));
            }
            "turn/completed" => {
                let turn = &params["turn"];
                let own = child.items.finish(turn["status"] != "completed");
                out.extend(own.into_iter().map(|update| (thread.to_string(), update)));
                // Before its end, which takes the reply along. What one said
                // that was stopped or failed is no answer.
                let said = child.said.take();
                if let Some(said) = said.filter(|_| turn["status"] == "completed") {
                    let id = turn["id"].as_str().or(child.turn.as_deref());
                    let id = format!("reply_{}", id.unwrap_or(thread));
                    out.push((parent.clone(), message(&id, thread, &parent, &said)));
                }
                child.turn = None;
                let mut state = end_of(turn);
                state["state"] = json!("idle");
                out.push((parent, child.update(thread, state)));
            }
            // The task it was given, by whoever runs it.
            "item/started" if item["type"] == "userMessage" => {
                let parts = item["content"].as_array().into_iter().flatten();
                let parts: Vec<&str> = parts.filter_map(|part| part["text"].as_str()).collect();
                let id = item["id"].as_str().unwrap_or(thread);
                let task = message(id, &parent, thread, &parts.join("\n"));
                out.push((thread.into(), task));
            }
            _ => {
                if method == "item/completed" && item["type"] == "agentMessage" {
                    let said = item["text"].as_str().filter(|said| !said.trim().is_empty());
                    child.said = said.map(str::to_string).or(child.said.take());
                }
                let updates = child.items.event(method, params);
                out.extend(updates.into_iter().map(|u| (thread.to_string(), u)));
            }
        }
        out
    }

    fn keep(&mut self, thread: &str, method: &str, params: &Value) {
        if !self.early.contains_key(thread) && self.early.len() == MAX_EARLY_THREADS {
            return;
        }
        let kept = self.early.entry(thread.into()).or_default();
        if kept.len() < MAX_EARLY_EVENTS {
            kept.push((method.into(), params.clone()));
        }
    }

    /// What its approvals and questions are about.
    pub fn items(&self, thread: &str) -> Option<&Items> {
        self.known.get(thread).map(|child| &child.items)
    }

    /// Who asks, for a card: every card is the chat's.
    pub fn name(&self, thread: &str) -> Option<&str> {
        self.known.get(thread).map(|child| child.name.as_str())
    }

    /// Each thread, with the turn that runs in it: one nobody has named yet
    /// works all the same.
    pub fn threads(&self) -> Vec<(String, Option<String>)> {
        let known = self.known.iter();
        let known = known.map(|(thread, child)| (thread.clone(), child.turn.clone()));
        let early = self.early.iter().map(|(thread, told)| {
            let mut told = told.iter().rev();
            let last = told
                .find(|(method, _)| matches!(method.as_str(), "turn/started" | "turn/completed"));
            let runs = last.filter(|(method, _)| method == "turn/started");
            let turn = runs.and_then(|(_, params)| params["turn"]["id"].as_str());
            (thread.clone(), turn.map(str::to_string))
        });
        known.chain(early).collect()
    }
}

impl Child {
    fn update(&self, thread: &str, state: Value) -> Value {
        json!({
            "sessionUpdate": "subagent_update",
            "sessionId": thread,
            "title": self.name,
            "state": state,
        })
    }
}

/// `said` from one session to another, on whichever of the two it is told.
fn message(id: &str, from: &str, to: &str, said: &str) -> Value {
    json!({
        "sessionUpdate": "session_message",
        "messageId": id,
        "senderSessionId": from,
        "recipientSessionId": to,
        "content": [{"type": "text", "text": said}],
    })
}

/// The name it goes by: a card has little room for it, and one that has only
/// a task goes by its start.
fn name_of(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    match line.chars().count() {
        0 => "Sub-agent".into(),
        n if n > NAME_CHARS => line.chars().take(NAME_CHARS - 1).chain(['…']).collect(),
        _ => line.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "chat";

    fn activity(kind: &str, thread: &str, path: &str) -> Value {
        json!({"type": "subAgentActivity", "id": format!("a_{thread}_{kind}"), "kind": kind,
               "agentThreadId": thread, "agentPath": path})
    }

    fn spawned(thread: &str, task: &str) -> Value {
        json!({"type": "collabAgentToolCall", "id": "c", "tool": "spawnAgent", "status": "completed",
               "receiverThreadIds": [thread], "prompt": task})
    }

    fn turn(status: &str) -> Value {
        json!({"turn": {"id": "u", "status": status, "error": {"message": "Too many requests"}}})
    }

    fn says(text: &str) -> Value {
        json!({"item": {"type": "agentMessage", "id": text, "text": text}})
    }

    /// Where each update went, and what it is.
    fn kinds(told: &Told) -> Vec<(&str, &str)> {
        let kind = |update: &'_ Value| match update["sessionUpdate"].as_str() {
            Some("subagent_update") => update["state"]["state"].as_str().map(str::to_string),
            kind => kind.map(str::to_string),
        };
        let names = ["running", "idle", "session_message", "agent_message_chunk"];
        told.iter()
            .map(|(on, update)| {
                let kind = kind(update).unwrap();
                let name = names.iter().find(|name| **name == kind);
                (on.as_str(), *name.unwrap_or(&"other"))
            })
            .collect()
    }

    #[test]
    fn a_sub_agent_works_answers_and_ends() {
        let mut children = Children::new(CHAT);
        let started = activity("started", "one", "/root/say_hello");
        let told = children.named(CHAT, "item/started", &started);
        assert_eq!(kinds(&told), [(CHAT, "running")]);
        assert_eq!(told[0].1["sessionId"], "one");
        assert_eq!(told[0].1["title"], "say hello");
        // Codex says so twice.
        assert_eq!(children.named(CHAT, "item/completed", &started), []);

        children.event("one", "turn/started", &turn("inProgress"));
        assert_eq!(children.threads(), [("one".into(), Some("u".into()))]);
        let said = children.event("one", "item/completed", &says("Hello."));
        assert_eq!(kinds(&said), [("one", "agent_message_chunk")]);
        // An empty message at the end is no answer.
        children.event("one", "item/completed", &says(""));
        let told = children.event("one", "turn/completed", &turn("completed"));
        assert_eq!(kinds(&told), [(CHAT, "session_message"), (CHAT, "idle")]);
        assert_eq!(told[0].1["senderSessionId"], "one");
        assert_eq!(told[0].1["content"][0]["text"], "Hello.");
        assert_eq!(told[1].1["state"]["stopReason"], "end_turn");
        assert_eq!(children.threads(), [("one".into(), None)]);
        let over = activity("completed", "one", "/root/say_hello");
        assert_eq!(children.named(CHAT, "item/started", &over), []);

        // Given more, it works again, and that has an answer of its own.
        children.named(
            CHAT,
            "item/started",
            &activity("interacted", "one", "/root/say_hello"),
        );
        let again = children.event("one", "turn/started", &turn("inProgress"));
        assert_eq!(kinds(&again), [(CHAT, "running")]);
        let told = children.event("one", "turn/completed", &turn("failed"));
        assert_eq!(kinds(&told), [(CHAT, "idle")]);
        assert_eq!(told[0].1["state"]["stopReason"], "error");
        assert_eq!(told[0].1["state"]["error"]["message"], "Too many requests");
    }

    #[test]
    fn the_older_kind_is_named_by_its_task_which_it_shows() {
        let mut children = Children::new(CHAT);
        let task = "Read package.json in the current workspace.\nChange nothing.";
        let mut call = spawned("one", task);
        // Only its end says which thread it is.
        call["receiverThreadIds"] = json!([]);
        assert_eq!(children.named(CHAT, "item/started", &call), []);
        let told = children.named(CHAT, "item/completed", &spawned("one", task));
        assert_eq!(
            told[0].1["title"],
            "Read package.json in the current worksp…"
        );
        assert_eq!(told[0].1["description"], task);
        let given = json!({"item": {"type": "userMessage", "id": "m",
            "content": [{"type": "text", "text": task}]}});
        let told = children.event("one", "item/started", &given);
        assert_eq!(kinds(&told), [("one", "session_message")]);
        assert_eq!(told[0].1["recipientSessionId"], "one");
        // Its end says nothing new.
        assert_eq!(children.event("one", "item/completed", &given), []);
    }

    #[test]
    fn a_sub_agents_own_sub_agent_goes_below_it() {
        let mut children = Children::new(CHAT);
        children.named(CHAT, "item/started", &activity("started", "one", "/root/a"));
        let nested = json!({"item": activity("started", "two", "/root/a/b")});
        let told = children.event("one", "item/started", &nested);
        assert_eq!(kinds(&told), [("one", "running")]);
        children.event("two", "turn/started", &turn("inProgress"));
        children.event("two", "item/completed", &says("Written."));
        let told = children.event("two", "turn/completed", &turn("completed"));
        assert_eq!(kinds(&told), [("one", "session_message"), ("one", "idle")]);
    }

    /// Prevents: a card that shows what a stopped one was about to do as its
    /// answer.
    #[test]
    fn one_that_was_stopped_has_no_answer() {
        let mut children = Children::new(CHAT);
        children.named(CHAT, "item/started", &activity("started", "one", "/root/a"));
        children.event("one", "turn/started", &turn("inProgress"));
        children.event("one", "item/completed", &says("I'll read it now."));
        let told = children.event("one", "turn/completed", &turn("interrupted"));
        assert_eq!(kinds(&told), [(CHAT, "idle")]);
        assert_eq!(told[0].1["state"]["stopReason"], "cancelled");
    }

    #[test]
    fn what_comes_before_the_name_is_not_lost() {
        let mut children = Children::new(CHAT);
        assert_eq!(
            children.event("one", "turn/started", &turn("inProgress")),
            []
        );
        assert_eq!(children.event("one", "item/completed", &says("Early.")), []);
        assert_eq!(children.name("one"), None);
        // Stop finds it all the same, whatever else its turn tells of.
        children.event("one", "turn/plan/updated", &json!({"plan": []}));
        assert_eq!(children.threads(), [("one".into(), Some("u".into()))]);
        let told = children.named(CHAT, "item/completed", &spawned("one", "Go"));
        let expected = [
            (CHAT, "running"),
            (CHAT, "running"),
            ("one", "agent_message_chunk"),
            // The plan.
            ("one", "other"),
        ];
        assert_eq!(kinds(&told), expected);
        assert_eq!(children.name("one"), Some("Go"));

        // Threads nobody ever names don't fill the memory.
        for n in 0..100 {
            children.event(&format!("x{n}"), "turn/started", &turn("inProgress"));
        }
        assert_eq!(children.early.len(), MAX_EARLY_THREADS);
        for _ in 0..2 * MAX_EARLY_EVENTS {
            children.event("x1", "item/completed", &says("more"));
        }
        assert_eq!(children.early["x1"].len(), MAX_EARLY_EVENTS);
    }

    /// Prevents: an earlier sub-agent that only gets a message and is shown at
    /// work, for good, as nothing ever ends it.
    #[test]
    fn one_from_before_shows_once_it_works() {
        let mut children = Children::new(CHAT);
        let heard = activity("interacted", "old", "/root/helper");
        assert_eq!(children.named(CHAT, "item/started", &heard), []);
        let told = children.event("old", "turn/started", &turn("inProgress"));
        assert_eq!(kinds(&told), [(CHAT, "running")]);
        assert_eq!(told[0].1["title"], "helper");

        // By its place in the tree, whoever it hears from.
        let sibling = json!({"item": activity("interacted", "next", "/root/other")});
        children.event("old", "item/started", &sibling);
        let below = json!({"item": activity("interacted", "deep", "/root/other/x")});
        children.event("old", "item/started", &below);
        let told = children.event("next", "turn/started", &turn("inProgress"));
        assert_eq!(kinds(&told), [(CHAT, "running")]);
        let told = children.event("deep", "turn/started", &turn("inProgress"));
        assert_eq!(kinds(&told), [("next", "running")]);
        // The chat itself is nobody's.
        let up = json!({"item": activity("interacted", CHAT, "/root")});
        assert_eq!(children.event("old", "item/started", &up), []);
        assert_eq!(children.name(CHAT), None);
    }

    /// Codex counts a new sub-agent from zero, also one that got the chat's
    /// whole history. Of an older one it says nothing as it opens it, and at a
    /// used-up limit or before a compaction it tells the last call again
    /// (tried with 0.156.0 and 0.180.0).
    #[test]
    fn each_call_of_a_sub_agent_is_told_once_on_its_own_session() {
        let count = |n: u64| json!({"totalTokens": n, "inputTokens": n, "outputTokens": 0});
        let usage = |total: u64, last: u64| json!({"tokenUsage": {"total": count(total), "last": count(last)}});
        let compacts = json!({"item": {"type": "contextCompaction", "id": "c"}});
        for (kind, told, calls) in [
            (
                "started",
                vec![usage(700, 700), usage(750, 50)],
                vec![700, 50],
            ),
            // Its last call again, then one it makes now.
            ("interacted", vec![usage(400, 90), usage(450, 50)], vec![50]),
            (
                "interacted",
                vec![says("Written."), usage(1100, 700), usage(1150, 50)],
                vec![700, 50],
            ),
            (
                "interacted",
                vec![compacts, usage(400, 90), usage(450, 50)],
                vec![50],
            ),
        ] {
            let mut children = Children::new(CHAT);
            children.named(CHAT, "item/started", &activity(kind, "one", "/root/a"));
            children.event("one", "turn/started", &turn("inProgress"));
            let mut seen = Vec::new();
            for event in &told {
                let method = match event["item"].is_object() {
                    true => "item/started",
                    false => "thread/tokenUsage/updated",
                };
                for (on, update) in children.event("one", method, event) {
                    if update["sessionUpdate"] == "token_usage" {
                        assert_eq!(on, "one");
                        seen.push(update["usage"]["inputTokens"].as_u64().unwrap());
                    }
                }
            }
            assert_eq!(seen, calls, "{kind} {told:?}");
        }
    }

    #[test]
    fn odd_items_name_nobody() {
        let mut children = Children::new(CHAT);
        for item in [
            Value::Null,
            json!({"type": "subAgentActivity"}),
            activity("started", CHAT, "/root"),
            activity("interacted", "x", "/root/unknown/x"),
            json!({"type": "collabAgentToolCall", "tool": "wait", "receiverThreadIds": null}),
            json!({"type": "collabAgentToolCall", "tool": "spawnAgent", "status": "failed",
                   "receiverThreadIds": ["x"], "prompt": "Go"}),
        ] {
            assert_eq!(children.named(CHAT, "item/completed", &item), []);
        }
        assert!(children.known.is_empty());
        assert_eq!(name_of(" \n"), "Sub-agent");
    }
}
